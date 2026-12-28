//! Jak je server z nabídky vytížený a jak daleko je.

use std::{
    cmp::Reverse,
    future::pending,
    time::{Duration, Instant},
};

use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, body::Bytes, header::HOST};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use tokio::{
    net::TcpStream,
    task::JoinSet,
    time::{sleep, timeout},
};

use crate::{OfferedRelay, network::milliseconds, offered_relays};

const TIMEOUT: Duration = Duration::from_secs(4);
const MAX_ANSWER: usize = 4096;

/// Údaje o serveru. Jdou bez šifrování, neobsahují nic o uživateli a slouží jen k výběru.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RelayLoad {
    /// Cesta tam a zpět mezi tímto počítačem a serverem.
    pub ping: u32,
    /// Vytížení v procentech.
    pub load: u8,
    /// Server vyčerpal měsíční objem dat a přeposílá pomaleji.
    pub slowed: bool,
    /// Zpomaluje jen adresu, ze které se tento počítač ptal, protože překročila denní objem.
    pub limited: bool,
}

/// Co relay zpomaluje.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slowed {
    /// Jednu adresu, která za den přenesla moc dat.
    Address,
    /// Všechny, server vyčerpal měsíční objem.
    Server,
}

impl Slowed {
    /// Hodnota pro dotaz, viz [`crate::served::ask_allowance`].
    pub(crate) fn name(slowed: Option<Self>) -> &'static str {
        match slowed {
            None => "no",
            Some(Self::Address) => "address",
            Some(Self::Server) => "server",
        }
    }

    /// Vnější `None` znamená, že to není žádná ze známých hodnot.
    pub(crate) fn from_name(name: &str) -> Option<Option<Self>> {
        let known = [None, Some(Self::Address), Some(Self::Server)];
        known.into_iter().find(|slowed| Self::name(*slowed) == name)
    }
}

impl RelayLoad {
    pub fn slowdown(self) -> Option<Slowed> {
        match self {
            Self { slowed: true, .. } => Some(Slowed::Server),
            Self { limited: true, .. } => Some(Slowed::Address),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct Answer {
    load: u8,
    slowed: bool,
    /// Starší verze skriptu na serveru to nehlásí.
    #[serde(default)]
    limited: bool,
}

impl OfferedRelay {
    /// `None`, když server své vytížení nehlásí nebo zrovna neodpovídá.
    pub async fn load(&self) -> Option<RelayLoad> {
        timeout(TIMEOUT, ask(self.status.as_deref()?)).await.ok()?
    }
}

/// Servery z nabídky od nejbližšího k tomuto počítači. Na konci jsou ty, které neodpověděly.
pub async fn measured_relays() -> Vec<(&'static OfferedRelay, Option<RelayLoad>)> {
    let mut asked = JoinSet::new();
    for (place, relay) in offered_relays().iter().enumerate() {
        asked.spawn(async move { (place, relay, relay.load().await) });
    }
    let mut relays = asked.join_all().await;
    relays.sort_by_key(|(place, _, load)| (distance(*load), *place));
    relays.into_iter().map(|(_, relay, load)| (relay, load)).collect()
}

fn distance(load: Option<RelayLoad>) -> impl Ord {
    (Reverse(load.is_some()), load.map(|load| load.ping))
}

/// Jak často se zjišťuje, zda relay zpomaluje.
const SLOWDOWN_INTERVAL: Duration = Duration::from_secs(60);
/// Jak často se zjišťuje, zda data vůbec tečou přes relay.
const ROUTE_INTERVAL: Duration = Duration::from_secs(3);

/// Hlásí, zda relay zpomaluje tento počítač. Ptá se, jen když přes něj data tečou, přímého
/// spojení se omezení netýká. Samo neskončí.
pub(crate) async fn follow_slowdown(
    status: Option<&str>,
    relayed: impl Fn() -> bool,
    report: impl Fn(Option<Slowed>),
) {
    let Some(status) = status else { return pending().await };
    loop {
        // Nejdřív chvíle na navázání přímého spojení, to začíná vždy přes relay.
        sleep(ROUTE_INTERVAL).await;
        if !relayed() {
            report(None);
            continue;
        }
        // Bez odpovědi zatím platí předchozí údaj.
        if let Ok(Some(load)) = timeout(TIMEOUT, ask(status)).await {
            report(load.slowdown());
        }
        sleep(SLOWDOWN_INTERVAL).await;
    }
}

async fn ask(status: &str) -> Option<RelayLoad> {
    // Překlad jména do odezvy nepatří.
    let addr = tokio::net::lookup_host(status).await.ok()?.find(|addr| addr.is_ipv4())?;
    let start = Instant::now();
    let stream = TcpStream::connect(addr).await.ok()?;
    let ping = milliseconds(start.elapsed());
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.ok()?;
    let exchange = async {
        let request = Request::get("/").header(HOST, status).body(Empty::<Bytes>::new()).ok()?;
        let response = sender.send_request(request).await.ok()?;
        let body = Limited::new(response.into_body(), MAX_ANSWER).collect().await.ok()?;
        serde_json::from_slice::<Answer>(&body.to_bytes()).ok()
    };
    let mut exchange = std::pin::pin!(exchange);
    let answer = tokio::select! {
        answer = &mut exchange => answer,
        _ = connection => exchange.await,
    }?;
    Some(RelayLoad {
        ping,
        load: answer.load.min(100),
        slowed: answer.slowed,
        limited: answer.limited,
    })
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    async fn answered(body: &'static str) -> Option<RelayLoad> {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = server.local_addr().unwrap().to_string();
        let serve = async {
            let (mut stream, _) = server.accept().await.unwrap();
            let _ = stream.read(&mut [0; 1024]).await;
            let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            stream.write_all(answer.as_bytes()).await.unwrap();
        };
        tokio::join!(ask(&addr), serve).0
    }

    #[test]
    fn closest_server_is_first_and_silent_one_last() {
        let at = |ping| Some(RelayLoad { ping, load: 0, slowed: false, limited: false });
        let mut loads = [None, at(131), at(14), at(23)];
        loads.sort_by_key(|load| distance(*load));
        assert_eq!(loads, [at(14), at(23), at(131), None]);
    }

    #[tokio::test]
    async fn load_is_read_and_nonsense_is_ignored() {
        let load = answered(r#"{"load": 42, "slowed": true, "new": 1}"#).await.unwrap();
        assert_eq!((load.load, load.slowed, load.limited), (42, true, false));
        assert_eq!(load.slowdown(), Some(Slowed::Server));
        let load = answered(r#"{"load": 1, "slowed": false, "limited": true}"#).await.unwrap();
        assert_eq!(load.slowdown(), Some(Slowed::Address));
        assert_eq!(answered(r#"{"load": null, "slowed": false}"#).await, None);
        assert_eq!(answered("<html>").await, None);
    }
}
