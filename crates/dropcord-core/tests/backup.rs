//! Záloha: víc poskytovatelů za jednou adresou.

mod common;

use std::time::{Duration, Instant};

use common::*;
use dropcord_core::*;
use tokio::{
    io::{AsyncReadExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};

struct Provider {
    engine: FakeEngine,
    key: SecretKey,
    device: SecretKey,
    host: Host,
    client: Client,
}

impl Provider {
    async fn start(relay: &TestRelay, model: &'static str) -> Self {
        Self::through(relay, &relay.network, model).await
    }

    /// Hostitel používá síť `network`, klient vždy přímo `relay`.
    async fn through(relay: &TestRelay, network: &Network, model: &'static str) -> Self {
        let engine = FakeEngine::start().await;
        *engine.models.lock().unwrap() = vec![(model, "loaded")];
        let (key, device) = (key(), key());
        let config = HostConfig {
            key: key.clone(),
            network: network.clone(),
            engine: engine.engine(),
            devices: [(device.public(), everything())].into(),
        };
        let host = Host::start(config).await.unwrap();
        let client = relay.client(&device, &key).await;
        Self { engine, key, device, host, client }
    }

    async fn ready(&self) {
        reach(self.client.status(), "nabídka", |s| matches!(s.offer, Offer::Model(_))).await;
    }

    fn limit(&self, change: impl FnOnce(&mut Policy)) {
        let mut policy = everything();
        change(&mut policy);
        self.host.allow(self.device.public(), policy);
    }
}

async fn backup(providers: &[(&str, &Provider)]) -> Backup {
    let backup = Backup::start(LOCAL).await.unwrap();
    for (_, provider) in providers {
        provider.ready().await;
    }
    backup.set_sources(providers.iter().map(|(name, p)| p.client.source(*name)).collect());
    let first = providers.first().map(|(name, _)| (*name).to_owned());
    reach(backup.status(), "záloha připravená", |s| s.now == first).await;
    backup
}

#[tokio::test]
async fn next_provider_answers_when_the_first_cannot() {
    let relay = TestRelay::start().await;
    let (office, home) =
        (Provider::start(&relay, "velky").await, Provider::start(&relay, "maly").await);
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let addr = backup.local_addr();

    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!((office.engine.count(), home.engine.count()), (1, 0));

    // Vyčerpaný limit pozná až z odpovědi. Požadavek mezitím aplikaci neselže.
    office.limit(|policy| policy.tokens_per_day = Some(1));
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!((office.engine.count(), home.engine.count()), (1, 1));
    reach(backup.status(), "přepnuto", |s| {
        s.now.as_deref() == Some("Home")
            && s.skipped == [("Office".to_owned(), "the daily token limit is used up".to_owned())]
    })
    .await;

    // Neodpoví nikdo: aplikace se dozví důvod u každého.
    home.engine.models.lock().unwrap().clear();
    let answer = chat(addr, "auto").await;
    assert_eq!(answer.status, 503);
    for part in ["no_provider_available", "Office: the daily token limit", "Home: the provider has"]
    {
        assert!(answer.text.contains(part), "{part}: {}", answer.text);
    }

    // Po společném výpadku se začíná zase od prvního.
    office.limit(|policy| policy.paused = true);
    assert_eq!(chat(addr, "auto").await.status, 503);
    office.limit(|_| {});
    home.engine.models.lock().unwrap().push(("maly", "loaded"));
    reach(home.client.status(), "druhý zase nabízí", |s| matches!(s.offer, Offer::Model(_))).await;
    reach(backup.status(), "první má přednost", |s| {
        s.now.is_some() && s.skipped.iter().all(|(_, reason)| !reason.starts_with("available"))
    })
    .await;
}

#[tokio::test]
async fn conversation_stays_where_it_moved() {
    let relay = TestRelay::start().await;
    let (office, home) =
        (Provider::start(&relay, "velky").await, Provider::start(&relay, "maly").await);
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let addr = backup.local_addr();

    office.limit(|policy| policy.paused = true);
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!(home.engine.count(), 1);
    office.limit(|_| {});
    reach(backup.status(), "první zase může", |s| {
        s.skipped.first().is_some_and(|(_, reason)| reason.starts_with("available again"))
    })
    .await;
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!((office.engine.count(), home.engine.count()), (0, 2));
}

#[tokio::test]
async fn overflow_does_not_move_the_conversation() {
    let relay = TestRelay::start().await;
    let (office, home) =
        (Provider::start(&relay, "velky").await, Provider::start(&relay, "maly").await);
    office.engine.models.lock().unwrap().push(("nekonecny", "loaded"));
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let addr = backup.local_addr();

    office.limit(|policy| policy.max_concurrent = 1);
    let running = open(addr, "nekonecny").await;
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!((office.engine.count(), home.engine.count()), (1, 1));
    drop(running);
    let mut engine = office.engine;
    engine.wait_abandoned().await;
    sleep(Duration::from_millis(500)).await;
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!((engine.count(), home.engine.count()), (2, 1));
}

#[tokio::test]
async fn mistakes_and_broken_answers_do_not_move_elsewhere() {
    let relay = TestRelay::start().await;
    let (office, home) =
        (Provider::start(&relay, "chyba").await, Provider::start(&relay, "maly").await);
    office.engine.models.lock().unwrap().push(("nekonecny", "loaded"));
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let addr = backup.local_addr();

    // Chyba enginu i chybný požadavek jsou odpověď.
    assert_eq!(chat(addr, "auto").await.status, 500);
    assert_eq!(post(addr, "/v1/chat/completions", "{").await.status, 400);
    assert_eq!(get(addr, "/v1/neznama").await.status, 404);
    let page = format!("GET /v1/models HTTP/1.1\r\nhost: {addr}\r\norigin: https://zla.example");
    assert_eq!(raw(addr, &page, b"").await.status, 403);

    // Rozepsaná odpověď skončí chybou, další požadavek už jde jinam.
    let mut running = open(addr, "nekonecny").await;
    office.host.shutdown().await;
    let mut rest = Vec::new();
    timeout(Duration::from_secs(20), running.read_to_end(&mut rest)).await.unwrap().ok();
    assert!(!rest.ends_with(b"0\r\n\r\n"), "přerušená odpověď nesmí vypadat celá");
    assert_eq!(home.engine.count(), 0);
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!(home.engine.count(), 1);
}

#[tokio::test]
async fn list_promises_only_what_everyone_can_do() {
    let relay = TestRelay::start().await;
    let (office, home) =
        (Provider::start(&relay, "velky").await, Provider::start(&relay, "maly").await);
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let list = get(backup.local_addr(), "/v1/models").await;
    assert!(list.text.contains(r#""root":"velky""#), "{}", list.text);
    assert_eq!(list.text.matches(r#""id":"#).count(), 1, "{}", list.text);
    // Dotaz na seznam není konverzace.
    assert_eq!(backup.status().borrow().now.as_deref(), Some("Office"));
}

#[tokio::test]
async fn removed_provider_gets_nothing_more() {
    let relay = TestRelay::start().await;
    let (office, home) =
        (Provider::start(&relay, "velky").await, Provider::start(&relay, "maly").await);
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let addr = backup.local_addr();
    backup.set_sources(vec![home.client.source("Home")]);
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert_eq!((office.engine.count(), home.engine.count()), (0, 1));

    // Spojení otevřené před vypnutím zálohy už nikam nevede.
    let mut open = TcpStream::connect(addr).await.unwrap();
    sleep(Duration::from_millis(200)).await;
    drop(backup);
    let request = format!(
        "GET /v1/models HTTP/1.1\r\nhost: {addr}\r\nconnection: close\r\ncontent-length: 0\r\n\r\n"
    );
    tokio::io::AsyncWriteExt::write_all(&mut open, request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    open.read_to_string(&mut answer).await.unwrap();
    assert!(answer.contains("no_provider_available"), "{answer}");
}

/// Uzavřený notebook: data přestanou téct, ale spojení nikdo neukončí.
#[tokio::test]
async fn vanished_provider_is_replaced_within_seconds() {
    let relay = TestRelay::start().await;
    let (frozen, network) = freezable(&relay).await;
    let office = Provider::through(&relay, &network, "mlci").await;
    let home = Provider::start(&relay, "maly").await;
    let backup = backup(&[("Office", &office), ("Home", &home)]).await;
    let addr = backup.local_addr();

    let start = Instant::now();
    let waiting = tokio::spawn(async move { chat(addr, "auto").await });
    // Office přijal požadavek a přemýšlí. Samotné mlčení enginu není výpadek.
    sleep(Duration::from_secs(7)).await;
    assert_eq!((office.engine.count(), home.engine.count()), (1, 0));
    assert!(!waiting.is_finished());
    frozen.send_replace(true);
    let answer = timeout(Duration::from_secs(10), waiting).await.expect("nepřepnul").unwrap();
    assert_eq!((answer.status, home.engine.count()), (200, 1), "za {:?}", start.elapsed());
    drop(office.key);
}

/// Přístup k relayi, který jde zmrazit.
async fn freezable(relay: &TestRelay) -> (watch::Sender<bool>, Network) {
    let listener = TcpListener::bind(LOCAL).await.unwrap();
    let mut url = (*relay.network.relay.url).clone();
    let target = format!("127.0.0.1:{}", url.port().unwrap());
    url.set_port(Some(listener.local_addr().unwrap().port())).unwrap();
    let (frozen, state) = watch::channel(false);
    tokio::spawn(async move {
        while let Ok((mut near, _)) = listener.accept().await {
            let (target, mut state) = (target.clone(), state.clone());
            tokio::spawn(async move {
                let mut far = TcpStream::connect(target).await.unwrap();
                tokio::select! {
                    _ = copy_bidirectional(&mut near, &mut far) => return,
                    _ = state.wait_for(|frozen| *frozen) => {}
                }
                // Obě spojení zůstanou otevřená, jen jimi nic neprojde.
                std::future::pending::<()>().await;
            });
        }
    });
    let mut network = relay.network.clone();
    network.relay = RelayConfig::new(url.into(), None).with_auth_token(TOKEN);
    (frozen, network)
}
