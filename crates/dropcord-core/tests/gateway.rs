//! Co gateway pustí k enginu, limity, fronta a počítání tokenů. Vše přes skutečný tunel.

mod common;

use std::{net::SocketAddr, time::Duration};

use common::*;
use dropcord_core::*;
use tokio::time::{sleep, timeout};

struct Setup {
    engine: FakeEngine,
    host: Host,
    client: Client,
    device: SecretKey,
    host_key: SecretKey,
    relay: TestRelay,
}

impl Setup {
    async fn new(policy: Policy) -> Self {
        Self::with_engine(policy, |engine| engine).await
    }

    async fn with_engine(policy: Policy, change: impl FnOnce(Engine) -> Engine) -> Self {
        let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
        let (host_key, device) = (key(), key());
        let host = relay.host(&host_key, change(engine.engine()), &[(&device, policy)]).await;
        let client = relay.client(&device, &host_key).await;
        Self { engine, host, client, device, host_key, relay }
    }

    fn addr(&self) -> SocketAddr {
        self.client.local_addr()
    }

    async fn wait_idle(&self) -> Usage {
        let id = self.device.public();
        let idle = |s: &HostStatus| s.devices[&id].active == 0;
        reach(self.host.status(), "dokončené požadavky", idle).await;
        self.host.status().borrow().devices[&id].usage
    }
}

fn only(model: &str) -> Policy {
    Policy::new(Models::Only([model.to_owned()].into()))
}

#[tokio::test]
async fn engine_management_is_out_of_reach() {
    let setup = Setup::new(everything()).await;
    for path in [
        "/",
        "/api/tags",
        "/api/generate",
        "/v1/../api/tags",
        "/v1/models/../../api/tags",
        "//api/tags",
        "/v1/models/",
        "/v1/models/maly",
        "/v1/%6dodels",
        "http://127.0.0.1/api/tags",
    ] {
        assert_eq!(get(setup.addr(), path).await.status, 404, "GET {path}");
        assert_eq!(
            post(setup.addr(), path, r#"{"model":"maly"}"#).await.status,
            404,
            "POST {path}"
        );
    }
    let head = format!("DELETE /v1/models HTTP/1.1\r\nhost: {}", setup.addr());
    assert_eq!(raw(setup.addr(), &head, b"").await.status, 404);
    assert_eq!(get(setup.addr(), "/v1/chat/completions").await.status, 404);
    assert_eq!(setup.engine.count(), 0);
}

#[tokio::test]
async fn only_offered_models_are_visible_and_usable() {
    let setup = Setup::new(only("maly")).await;
    let list = get(setup.addr(), "/v1/models").await.text;
    assert!(list.contains("maly") && !list.contains("velky"), "{list}");
    let before = setup.engine.count();
    let refused = chat(setup.addr(), "velky").await;
    assert_eq!(refused.status, 404);
    assert!(refused.text.contains("model_not_found"));
    assert_eq!(setup.engine.count(), before);
    assert_eq!(chat(setup.addr(), "maly").await.status, 200);
}

#[tokio::test]
async fn provider_changes_the_model_and_clients_do_nothing() {
    let setup = Setup::new(Policy::new(Models::auto())).await;
    let load = |models: &[(&'static str, &'static str)]| {
        *setup.engine.models.lock().unwrap() = models.to_vec();
    };
    let asked = || setup.engine.seen.lock().unwrap().last().unwrap().1.clone();

    load(&[("maly", "loaded"), ("velky", "unloaded")]);
    assert_eq!(chat(setup.addr(), "auto").await.status, 200);
    assert!(asked().contains(r#""model":"maly""#), "{}", asked());
    load(&[("maly", "unloaded"), ("velky", "loaded")]);
    assert_eq!(chat(setup.addr(), "auto").await.status, 200);
    assert!(asked().contains(r#""model":"velky""#), "{}", asked());
    assert_eq!(chat(setup.addr(), "velky").await.status, 404);

    // Když není načtené nic, engine se o požadavku vůbec nedozví.
    load(&[("maly", "unloaded"), ("velky", "loading")]);
    let count = setup.engine.count();
    let refused = chat(setup.addr(), "auto").await;
    assert_eq!(refused.status, 503);
    assert!(refused.text.contains("model_not_loaded"), "{}", refused.text);
    let list = get(setup.addr(), "/v1/models").await;
    assert!(list.status == 200 && list.text.contains(r#""data":[]"#), "{}", list.text);
    assert_eq!(setup.engine.count(), count);
    assert_eq!(setup.wait_idle().await.requests, 2);
}

#[tokio::test]
async fn path_to_the_model_stays_with_the_provider() {
    let path = "/home/petr/maly.gguf";
    let setup = Setup::new(Policy::new(Models::Only([path.to_owned()].into()))).await;
    *setup.engine.models.lock().unwrap() = vec![(path, "loaded")];
    let list = get(setup.addr(), "/v1/models").await.text;
    assert!(list.contains(r#""id":"maly.gguf""#) && !list.contains("petr"), "{list}");
    assert!(list.contains("x-content-type-options: nosniff"), "{list}");
    assert_eq!(chat(setup.addr(), "maly.gguf").await.status, 200);
    let asked = setup.engine.seen.lock().unwrap()[0].1.clone();
    assert!(asked.contains(r#""model":"/home/petr/maly.gguf""#), "{asked}");
}

#[tokio::test]
async fn omlx_shares_only_what_it_has_loaded() {
    let setup = Setup::new(Policy::new(Models::auto())).await;
    let load = |models: &[(&'static str, &'static str)]| {
        *setup.engine.models.lock().unwrap() = models.to_vec();
    };
    let asked = || setup.engine.seen.lock().unwrap().last().unwrap().1.clone();

    load(&[("maly", "omlx-unloaded"), ("velky", "omlx-loaded")]);
    assert_eq!(chat(setup.addr(), "auto").await.status, 200);
    assert!(asked().contains(r#""model":"velky""#), "{}", asked());

    let count = setup.engine.count();
    load(&[("maly", "omlx-unloaded"), ("velky", "omlx-unloaded")]);
    assert_eq!(chat(setup.addr(), "auto").await.status, 503);
    load(&[("maly", "omlx-stary"), ("velky", "omlx-stary")]);
    assert_eq!(chat(setup.addr(), "auto").await.status, 503);
    assert_eq!(setup.engine.count(), count);
}

#[tokio::test]
async fn model_replaced_while_waiting_is_not_loaded_back() {
    let setup = Setup::with_engine(everything(), |mut engine| {
        engine.parallel = 1;
        engine
    })
    .await;
    let running = open(setup.addr(), "nekonecny").await;
    let addr = setup.addr();
    let waiting = tokio::spawn(async move { chat(addr, "maly").await });
    let id = setup.device.public();
    reach(setup.host.status(), "čekání ve frontě", |s| s.devices[&id].active == 2).await;
    *setup.engine.models.lock().unwrap() = vec![("maly", "unloaded"), ("velky", "loaded")];
    drop(running);
    let refused = timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
    assert!(refused.status == 503 && refused.text.contains("maly"), "{}", refused.text);
    assert_eq!(setup.engine.count(), 1);
}

#[tokio::test]
async fn web_pages_cannot_use_the_local_port() {
    let setup = Setup::new(everything()).await;
    let (addr, body) = (setup.addr(), br#"{"model":"maly","messages":[]}"#);
    let line = "POST /v1/chat/completions HTTP/1.1";
    let json = "content-type: application/json";
    for (head, status) in [
        (format!("{line}\r\nhost: {addr}\r\n{json}\r\norigin: https://zla.example"), 403),
        (format!("{line}\r\nhost: zla.example\r\n{json}"), 403),
        (format!("{line}\r\nhost: 127.0.0.1.zla.example:{}\r\n{json}", addr.port()), 403),
        (format!("{line}\r\nhost: {addr}\r\ncontent-type: text/plain"), 415),
        (format!("{line}\r\nhost: {addr}"), 415),
    ] {
        assert_eq!(raw(addr, &head, body).await.status, status, "{head}");
    }
    // Obrázek na cizí stránce, `Origin` v něm není.
    for (site, status) in
        [("cross-site", 403), ("same-site", 403), ("none", 200), ("same-origin", 200)]
    {
        let head = format!("GET /v1/models HTTP/1.1\r\nhost: {addr}\r\nsec-fetch-site: {site}");
        assert_eq!(raw(addr, &head, b"").await.status, status, "{site}");
    }
    let count = setup.engine.count();
    let localhost = format!("{line}\r\nhost: localhost:{}\r\n{json}; charset=utf-8", addr.port());
    assert_eq!(raw(addr, &localhost, body).await.status, 200);
    assert_eq!(setup.engine.count(), count + 1);
}

#[tokio::test]
async fn onlyoffice_is_the_only_page_let_in() {
    let setup = Setup::new(everything()).await;
    let (addr, body) = (setup.addr(), br#"{"model":"maly","messages":[]}"#);
    let post = "POST /v1/chat/completions HTTP/1.1";
    let ask = "OPTIONS /v1/chat/completions HTTP/1.1";
    let json = "content-type: application/json\r\nsec-fetch-site: cross-site";
    let allowed = "access-control-allow-origin: onlyoffice://plugin\r\n";

    let head = format!("{ask}\r\nhost: {addr}\r\norigin: onlyoffice://plugin");
    let permission = raw(addr, &head, b"").await;
    assert_eq!(permission.status, 204);
    assert!(permission.text.contains(allowed), "{}", permission.text);
    assert!(permission.text.contains("access-control-allow-headers: Authorization, Content-Type"));
    let head = format!("{post}\r\nhost: {addr}\r\n{json}\r\norigin: onlyoffice://plugin");
    let answer = raw(addr, &head, body).await;
    assert!(answer.status == 200 && answer.text.contains(allowed), "{}", answer.text);
    // Aby OnlyOffice mohlo ukázat i důvod odmítnutí.
    let refused = raw(addr, &head, b"{").await;
    assert!(refused.status == 400 && refused.text.contains(allowed), "{}", refused.text);

    let count = setup.engine.count();
    for origin in [
        "https://zla.example",
        "null",
        "onlyoffice://plugin.zla.example",
        "onlyoffice://plugin/",
        "http://127.0.0.1",
    ] {
        for line in [ask, post] {
            let head = format!("{line}\r\nhost: {addr}\r\n{json}\r\norigin: {origin}");
            let answer = raw(addr, &head, body).await;
            assert_eq!(answer.status, 403, "{origin}");
            assert!(!answer.text.contains("access-control"), "{}", answer.text);
        }
    }
    // Podvržené DNS neprojde ani s tímto původem.
    for line in [ask, post] {
        let head = format!("{line}\r\nhost: zla.example\r\n{json}\r\norigin: onlyoffice://plugin");
        assert_eq!(raw(addr, &head, body).await.status, 403);
    }
    assert_eq!(setup.engine.count(), count);
}

#[tokio::test]
async fn headers_do_not_leak_in_either_direction() {
    let setup = Setup::with_engine(everything(), |mut engine| {
        engine.api_key = Some("klic-enginu".into());
        engine
    })
    .await;
    let head = format!(
        "POST /v1/chat/completions?x=1 HTTP/1.1\r\nhost: {}\r\ncontent-type: application/json\r\n\
         authorization: Bearer klic-klienta\r\nx-forwarded-for: 1.2.3.4",
        setup.addr()
    );
    let answer = raw(setup.addr(), &head, br#"{"model":"maly"}"#).await;
    assert_eq!(answer.status, 200);
    assert!(!answer.text.contains("x-secret"));
    let seen = setup.engine.seen.lock().unwrap()[0].0.clone();
    assert!(seen.starts_with("POST /v1/chat/completions HTTP/1.1"), "{seen}");
    assert!(seen.contains("Bearer klic-enginu"), "{seen}");
    assert!(!seen.contains("klic-klienta") && !seen.contains("1.2.3.4"), "{seen}");
}

#[tokio::test]
async fn tokens_are_counted_for_streams_and_plain_answers() {
    let setup = Setup::new(everything()).await;
    let body = r#"{"model":"maly","stream":true,"messages":[]}"#;
    let stream = post(setup.addr(), "/v1/chat/completions", body).await.text;
    assert!(stream.contains("ahoj") && stream.contains("[DONE]"), "{stream}");
    assert!(!stream.contains("usage"), "{stream}");
    let usage = setup.wait_idle().await;
    assert_eq!(usage, Usage { requests: 1, input_tokens: 7, output_tokens: 2 });

    chat(setup.addr(), "maly").await;
    let usage = setup.wait_idle().await;
    assert_eq!(usage, Usage { requests: 2, input_tokens: 17, output_tokens: 7 });
}

#[tokio::test]
async fn daily_limit_survives_removing_the_device() {
    let policy = Policy { tokens_per_day: Some(15), ..everything() };
    let setup = Setup::new(policy.clone()).await;
    assert_eq!(chat(setup.addr(), "maly").await.status, 200);
    let refused = chat(setup.addr(), "maly").await;
    assert_eq!(refused.status, 429);
    assert!(refused.text.contains("retry-after:"), "{}", refused.text);

    setup.host.revoke(setup.device.public());
    reach(setup.client.status(), "odebrané zařízení", |s| s.host == HostLink::Denied).await;
    setup.host.allow(setup.device.public(), policy);
    let shown = setup.host.status().borrow().devices[&setup.device.public()].usage;
    assert_eq!(shown.tokens(), 15);
    assert_eq!(chat(setup.addr(), "maly").await.status, 429);

    setup.host.allow(setup.device.public(), everything());
    assert_eq!(chat(setup.addr(), "maly").await.status, 200);
}

#[tokio::test]
async fn request_rate_and_concurrency_are_limited() {
    let limited = Policy { requests_per_minute: Some(2), ..everything() };
    let setup = Setup::new(limited).await;
    assert_eq!(chat(setup.addr(), "maly").await.status, 200);
    assert_eq!(chat(setup.addr(), "maly").await.status, 200);
    assert_eq!(chat(setup.addr(), "maly").await.status, 429);
    assert_eq!(get(setup.addr(), "/v1/models").await.status, 200);

    let single = Policy { max_concurrent: 1, ..everything() };
    setup.host.allow(setup.device.public(), single);
    let running = open(setup.addr(), "nekonecny").await;
    assert_eq!(chat(setup.addr(), "maly").await.status, 429);
    drop(running);
    setup.wait_idle().await;
    assert_eq!(chat(setup.addr(), "maly").await.status, 200);
}

#[tokio::test]
async fn abandoned_answers_stop_the_engine_and_are_counted() {
    let mut setup = Setup::new(everything()).await;
    let running = open(setup.addr(), "nekonecny").await;
    drop(running);
    setup.engine.wait_abandoned().await;
    let usage = setup.wait_idle().await;
    assert_eq!(usage.requests, 1);
    assert!(usage.input_tokens > 0 && usage.output_tokens > 0, "{usage:?}");

    // Totéž, když engine ještě neposlal ani hlavičky.
    let waiting = open(setup.addr(), "mlci").await;
    while setup.engine.count() < 2 {
        sleep(Duration::from_millis(10)).await;
    }
    drop(waiting);
    setup.engine.wait_abandoned().await;
    assert_eq!(setup.wait_idle().await.requests, 2);
}

#[tokio::test]
async fn devices_wait_in_the_queue() {
    let setup = Setup::with_engine(everything(), |mut engine| {
        engine.parallel = 1;
        engine
    })
    .await;
    let friend = key();
    setup.host.allow(friend.public(), everything());
    let friend = setup.relay.client(&friend, &setup.host_key).await;

    let running = open(setup.addr(), "nekonecny").await;
    let addr = friend.local_addr();
    let mut queued = tokio::spawn(async move { chat(addr, "maly").await.status });
    assert!(timeout(Duration::from_millis(500), &mut queued).await.is_err(), "fronta nečekala");
    assert_eq!(setup.engine.count(), 1);
    drop(running);
    let status = timeout(Duration::from_secs(5), queued).await.expect("fronta se nepohnula");
    assert_eq!(status.unwrap(), 200);
}

#[tokio::test]
async fn engine_failures_are_reported_and_free() {
    let setup = Setup::new(everything()).await;
    let failed = chat(setup.addr(), "chyba").await;
    assert_eq!(failed.status, 500);
    // Chyba enginu může popisovat počítač poskytovatele.
    assert!(failed.text.contains("engine_error"), "{}", failed.text);
    assert!(!failed.text.contains("vadny model"), "{}", failed.text);
    assert_eq!(setup.wait_idle().await, Usage::default());

    let nobody: SocketAddr = {
        let free = std::net::TcpListener::bind(LOCAL).unwrap();
        free.local_addr().unwrap()
    };
    let setup = Setup::with_engine(everything(), |engine| Engine { addr: nobody, ..engine }).await;
    assert_eq!(chat(setup.addr(), "maly").await.status, 502);
    assert_eq!(get(setup.addr(), "/v1/models").await.status, 502);
    assert_eq!(setup.wait_idle().await, Usage::default());
}

#[tokio::test]
async fn oversized_request_gets_an_explanation() {
    let setup = Setup::new(everything()).await;
    let body = "x".repeat(33 << 20);
    let answer = post(setup.addr(), "/v1/chat/completions", &body).await;
    assert_eq!(answer.status, 413);
    assert!(answer.text.contains("body_too_large"));
    assert_eq!(setup.engine.count(), 0);
}
