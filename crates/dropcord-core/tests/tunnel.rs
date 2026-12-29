//! Tunel, oprávnění zařízení a obnova spojení.

mod common;

use std::time::Duration;

use common::*;
use dropcord_core::*;
use iroh::{Endpoint, EndpointAddr, RelayMap, RelayMode, endpoint::presets, tls::CaTlsConfig};
use tokio::{io::AsyncReadExt, time::timeout};

#[tokio::test]
async fn data_flow_through_the_relay() {
    let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    let (host_key, device) = (key(), key());
    let host = relay.host(&host_key, engine.engine(), &[(&device, everything())]).await;
    let client = relay.client(&device, &host_key).await;

    assert_eq!(get(client.local_addr(), "/v1/models").await.status, 200);
    let route = HostLink::Connected(Route::Relay);
    reach(client.status(), "klient přes relay", |s| s.host == route).await;
    reach(host.status(), "hostitel vidí zařízení", |s| {
        s.relay == RelayState::Connected && s.devices[&device.public()].route == Some(Route::Relay)
    })
    .await;

    // Obě strany změří odezvu a po odpojení ji zapomenou.
    reach(client.status(), "odezva u klienta", |s| s.ping.is_some()).await;
    reach(host.status(), "odezva u hostitele", |s| s.devices[&device.public()].ping.is_some())
        .await;

    client.shutdown().await;
    let offline = |s: &HostStatus| {
        let device = &s.devices[&device.public()];
        device.route.is_none() && device.ping.is_none()
    };
    reach(host.status(), "zařízení odpojeno", offline).await;
}

#[tokio::test]
async fn connection_moves_to_the_direct_route() {
    let (mut relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    relay.network.transport = Transport::Bind(LOCAL);
    let (host_key, device) = (key(), key());
    let _host = relay.host(&host_key, engine.engine(), &[(&device, everything())]).await;
    let client = relay.client(&device, &host_key).await;

    reach(client.status(), "přímé spojení", |s| s.host == HostLink::Connected(Route::Direct)).await;
    assert_eq!(get(client.local_addr(), "/v1/models").await.status, 200);
}

/// Podle klidu se aplikace sama aktualizuje, nesmí proto začít uprostřed odpovědi.
#[tokio::test]
async fn both_sides_know_when_the_model_is_used() {
    let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    let (host_key, device) = (key(), key());
    let host = relay.host(&host_key, engine.engine(), &[(&device, everything())]).await;
    let client = relay.client(&device, &host_key).await;
    let quiet = || (host.quiet(), client.quiet());

    // Některé aplikace se na seznam modelů ptají pořád.
    let start = std::time::Instant::now();
    assert_eq!(get(client.local_addr(), "/v1/models").await.status, 200);
    assert!(quiet().0 >= start.elapsed() / 2 && quiet().1 >= start.elapsed() / 2);

    let answer = open(client.local_addr(), "nekonecny").await;
    assert_eq!(quiet(), (Duration::ZERO, Duration::ZERO));
    drop(answer);
    let over = async {
        while quiet().0.is_zero() || quiet().1.is_zero() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(10), over).await.expect("odpověď se počítá i po přerušení");
}

#[tokio::test]
async fn wrong_relay_token_is_reported() {
    let (mut relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    relay.network.relay.auth_token = Some("spatny".into());
    let host = relay.host(&key(), engine.engine(), &[]).await;
    reach(host.status(), "odmítnutý token", |s| s.relay == RelayState::Denied).await;
}

#[tokio::test]
async fn permission_changes_apply_immediately() {
    let (relay, mut engine) = (TestRelay::start().await, FakeEngine::start().await);
    let (host_key, device) = (key(), key());
    let host = relay.host(&host_key, engine.engine(), &[]).await;
    let client = relay.client(&device, &host_key).await;
    reach(client.status(), "odmítnuté zařízení", |s| s.host == HostLink::Denied).await;
    assert!(host.status().borrow().devices.is_empty());

    host.allow(device.public(), everything());
    assert_eq!(get(client.local_addr(), "/v1/models").await.status, 200);

    // Odebrání musí ukončit i rozpracovanou odpověď.
    let mut running = open(client.local_addr(), "nekonecny").await;
    host.revoke(device.public());
    engine.wait_abandoned().await;
    let mut rest = Vec::new();
    let end = timeout(Duration::from_secs(3), running.read_to_end(&mut rest)).await;
    assert!(end.is_ok(), "klientovi zůstalo otevřené spojení");
    reach(client.status(), "odebrané zařízení", |s| s.host == HostLink::Denied).await;
    assert!(host.status().borrow().devices.is_empty());
}

#[tokio::test]
async fn client_survives_a_missing_and_restarted_host() {
    let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    let (host_key, device) = (key(), key());
    let client = relay.client(&device, &host_key).await;
    reach(client.status(), "chybějící hostitel", |s| s.host == HostLink::Unreachable).await;
    // Aplikace dostane vysvětlení a webová stránka neprojde ani bez hostitele.
    let addr = client.local_addr();
    let page = format!("GET /v1/models HTTP/1.1\r\nhost: {addr}\r\norigin: https://zla.example");
    assert_eq!(raw(addr, &page, b"").await.status, 403);
    let answer = get(addr, "/v1/models").await;
    assert!(answer.status == 502 && answer.text.contains("provider_unreachable"));

    for _ in 0..2 {
        let host = relay.host(&host_key, engine.engine(), &[(&device, everything())]).await;
        reach(client.status(), "připojení", |s| matches!(s.host, HostLink::Connected(_))).await;
        assert_eq!(get(client.local_addr(), "/v1/models").await.status, 200);
        host.shutdown().await;
        reach(client.status(), "odpojení", |s| !matches!(s.host, HostLink::Connected(_))).await;
    }
}

#[tokio::test]
async fn device_cannot_pile_up_connections() {
    let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    let (host_key, device) = (key(), key());
    let host = relay.host(&host_key, engine.engine(), &[(&device, everything())]).await;
    reach(host.status(), "hostitel na relayi", |s| s.relay == RelayState::Connected).await;

    let server = relay.network.relay.clone();
    let address = EndpointAddr::new(host_key.public()).with_relay_url(server.url.clone());
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(device)
        .relay_mode(RelayMode::Custom(RelayMap::from(server)))
        .ca_tls_config(CaTlsConfig::custom_roots(relay.network.relay_roots.clone()))
        .clear_ip_transports()
        .bind()
        .await
        .unwrap();
    let mut open = Vec::new();
    for _ in 0..6 {
        let conn = endpoint.connect(address.clone(), b"dropcord/tunnel/1").await.unwrap();
        conn.accept_uni().await.expect("hostitel spojení nepotvrdil");
        open.push(conn);
    }
    for old in &open[..2] {
        timeout(Duration::from_secs(5), old.closed()).await.expect("staré spojení zůstalo");
    }
    assert!(open[2..].iter().all(|conn| conn.close_reason().is_none()));
}

#[tokio::test]
async fn client_listens_only_on_loopback() {
    let relay = TestRelay::start().await;
    let result = Client::start(ClientConfig {
        key: key(),
        network: relay.network.clone(),
        host: key().public(),
        listen: "0.0.0.0:0".parse().unwrap(),
        store: None,
    })
    .await;
    assert!(matches!(result, Err(Error::NotLoopback(_))));
}

#[tokio::test]
async fn both_sides_learn_whose_connection_the_relay_slows_down() {
    let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
    let (host_key, client_key) = (key(), key());
    let network = async |answer| Network {
        status: Some(status_server(answer).await),
        ..relay.network.clone()
    };
    let slow = r#"{"load": 1, "slowed": false, "limited": true}"#;
    let normal = r#"{"load": 1, "slowed": false, "limited": false}"#;
    for (host_answer, client_answer) in [(slow, normal), (normal, slow)] {
        let own = |answer| (answer == slow).then_some(Slowed::Address);
        let host = Host::start(HostConfig {
            key: host_key.clone(),
            network: network(host_answer).await,
            engine: engine.engine(),
            devices: [(client_key.public(), everything())].into(),
        });
        let host = host.await.unwrap();
        // Bez připojeného zařízení se omezení nezjišťuje.
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        assert_eq!(host.status().borrow().slowed, None);
        let client = Client::start(ClientConfig {
            key: client_key.clone(),
            network: network(client_answer).await,
            host: host_key.public(),
            listen: LOCAL,
            store: Some(ClientStore::new(tempfile::tempdir().unwrap().path())),
        });
        let client = client.await.unwrap();
        reach(client.status(), "údaje u klienta", |s| {
            s.slowed == own(client_answer)
                && s.allowance.is_some_and(|allowance| {
                    allowance.provider_slowed == own(host_answer)
                        && allowance.device_slowed == own(client_answer)
                })
        })
        .await;
        let device = |s: &HostStatus| s.devices[&client_key.public()].slowed;
        reach(host.status(), "údaje u hostitele", |s| {
            s.slowed == own(host_answer) && device(s) == own(client_answer)
        })
        .await;
        client.shutdown().await;
        host.shutdown().await;
    }
}
