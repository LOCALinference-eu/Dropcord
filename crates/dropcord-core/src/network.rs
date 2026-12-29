use std::{net::SocketAddr, path::Path, time::Duration};

use iroh::{
    Endpoint, RelayConfig, RelayMap, RelayMode, RelayUrl, SecretKey, Watcher,
    endpoint::{Connection, QuicTransportConfig, RelayStatus, VarInt, presets},
    tls::CaTlsConfig,
};
use rustls_pki_types::{CertificateDer, pem::PemObject};
use serde::{Deserialize, Serialize};
use tokio::time::{Instant, sleep};
use tokio_stream::StreamExt;

use crate::{Error, Relay, Result, relay::is_offered, served::ask_usage};

pub(crate) const ALPN: &[u8] = b"dropcord/tunnel/1";
pub(crate) const PAIR_ALPN: &[u8] = b"dropcord/pair/1";

/// Kód, kterým hostitel zavře spojení zařízení bez oprávnění.
pub(crate) const NOT_ALLOWED: VarInt = VarInt::from_u32(1);

/// Za jak dlouho se mlčící protistrana považuje za odpojenou. Výchozích 30 s v iroh
/// znamenalo půl minuty čekání po pádu hostitele. iroh udržuje spojení každých 5 s.
const IDLE_TIMEOUT: Duration = Duration::from_secs(15);

/// Kolik požadavků naráz smí protistrana otevřít v jednom spojení a kolik dat smí poslat,
/// než je druhá strana přečte. Bez stropu by šlo zaplnit paměť.
const MAX_STREAMS: u32 = 64;
const MAX_UNREAD: u32 = 16 << 20;

/// Po jakém tichu se požadavek, na který ještě nepřišla odpověď, pošle jinému poskytovateli.
const SILENCE: Duration = Duration::from_secs(5);

const PING_INTERVAL: Duration = Duration::from_secs(5);

/// Jak se zařízení připojuje k síti.
#[derive(Clone)]
pub struct Network {
    /// Relay i s tokenem. Obě strany musí mít nastavený stejný.
    pub relay: RelayConfig,
    /// Vlastní certifikační autority relaye. Prázdný seznam znamená běžné veřejné autority.
    pub relay_roots: Vec<CertificateDer<'static>>,
    pub transport: Transport,
    /// Adresa a port, kde se relaye dá zeptat, zda zpomaluje. Hlásí to jen servery z nabídky.
    pub status: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    /// Přímo, když to jde, jinak přes relay.
    #[default]
    Auto,
    /// Vždy přes relay.
    RelayOnly,
    /// Jako `Auto`, ale přímé spojení jen z této místní UDP adresy.
    Bind(SocketAddr),
}

/// Volby jednoho spuštění, které doplní uložené nastavení.
#[derive(Clone, Default)]
pub struct NetworkOptions {
    pub relay_roots: Vec<CertificateDer<'static>>,
    pub relay_only: bool,
    /// Místní UDP adresa pro přímé spojení.
    pub bind: Option<SocketAddr>,
}

impl NetworkOptions {
    pub(crate) fn network(&self, server: &Relay, relay_only: bool) -> Network {
        let transport = match self.bind {
            _ if relay_only || self.relay_only => Transport::RelayOnly,
            Some(addr) => Transport::Bind(addr),
            None => Transport::Auto,
        };
        Network {
            relay: server.config(),
            relay_roots: self.relay_roots.clone(),
            transport,
            status: server.status(),
        }
    }
}

/// Spojení s relayem.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayState {
    #[default]
    Connecting,
    Connected,
    /// Vlastní relay odmítl token.
    Denied,
    /// Server z nabídky potřebuje novější verzi aplikace.
    Outdated,
    Unreachable(String),
}

/// Kudy tečou data k druhé straně.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Direct,
    Relay,
}

/// Načte certifikáty ve formátu PEM.
pub fn read_certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    CertificateDer::pem_file_iter(path)
        .and_then(Iterator::collect)
        .map_err(|err| Error::Certificate { path: path.to_owned(), reason: err.to_string() })
}

impl Network {
    /// Totéž připojení přes jiný relay.
    pub(crate) fn through(&self, server: &Relay) -> Self {
        Self { relay: server.config(), status: server.status(), ..self.clone() }
    }

    pub(crate) async fn bind(&self, key: SecretKey) -> Result<Endpoint> {
        let network_error = |err: &dyn std::fmt::Display| Error::Network(err.to_string());
        let transport = QuicTransportConfig::builder()
            .max_concurrent_bidi_streams(MAX_STREAMS.into())
            .max_concurrent_uni_streams(4u32.into())
            .receive_window(MAX_UNREAD.into())
            .max_idle_timeout(Some(IDLE_TIMEOUT.try_into().expect("limit se do QUIC vejde")))
            .build();
        // `Minimal` na rozdíl od `N0` nepoužívá veřejné relaye ani adresář n0.
        let mut builder = Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .alpns(vec![ALPN.to_vec(), PAIR_ALPN.to_vec()])
            .transport_config(transport)
            .relay_mode(RelayMode::Custom(RelayMap::from(self.relay.clone())));
        if !self.relay_roots.is_empty() {
            builder = builder.ca_tls_config(CaTlsConfig::custom_roots(self.relay_roots.clone()));
        } else {
            builder = builder.ca_tls_config(authorities());
        }
        if let Some(proxy) = self.relay.url.host_str().and_then(|host| proxy(host, env)) {
            builder = builder.proxy_url(proxy.into());
        }
        match self.transport {
            Transport::Auto => {}
            Transport::RelayOnly => builder = builder.clear_ip_transports(),
            Transport::Bind(addr) => {
                builder = builder
                    .clear_ip_transports()
                    .bind_addr(addr)
                    .map_err(|err| network_error(&err))?;
            }
        }
        builder.bind().await.map_err(|err| network_error(&err))
    }
}

/// Běžné veřejné autority. Proxy, která HTTPS rozbaluje, má vlastní, obsah tunelu nepřečte.
pub(crate) fn authorities() -> CaTlsConfig {
    let own = env("SSL_CERT_FILE").and_then(|path| read_certificates(Path::new(&path)).ok());
    CaTlsConfig::embedded().with_extra_roots(own.unwrap_or_default())
}

pub(crate) fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

/// Proxy pro relay a náš web podle obvyklých proměnných. Bez ní se z mnoha firem a sandboxů
/// ven nedá.
pub(crate) fn proxy(host: &str, env: impl Fn(&str) -> Option<String>) -> Option<RelayUrl> {
    let find = |names: [&str; 2]| names.into_iter().find_map(&env);
    let host = host.trim_matches(['[', ']']);
    let loopback = host.parse().is_ok_and(|ip: std::net::IpAddr| ip.is_loopback());
    let skipped = find(["no_proxy", "NO_PROXY"]).unwrap_or_default().split(',').any(|skip| {
        if skip.trim() == "*" {
            return true;
        }
        let skip = skip.trim().trim_start_matches('*').trim_start_matches('.');
        let parent = || host.strip_suffix(skip).is_some_and(|rest| rest.ends_with('.'));
        !skip.is_empty() && (host == skip || parent())
    });
    if loopback || host == "localhost" || skipped {
        return None;
    }
    let proxy =
        find(["https_proxy", "HTTPS_PROXY"]).or_else(|| find(["all_proxy", "ALL_PROXY"]))?;
    let proxy = if proxy.contains("://") { proxy } else { format!("http://{proxy}") };
    let proxy: RelayUrl = proxy.parse().ok()?;
    matches!(proxy.scheme(), "http" | "https").then_some(proxy)
}

/// Hlásí stav relaye, dokud endpoint existuje.
pub(crate) async fn follow_relay(endpoint: Endpoint, report: impl Fn(RelayState)) {
    let mut watcher = endpoint.home_relay_status();
    let mut statuses = watcher.get();
    loop {
        report(relay_state(&statuses));
        match watcher.updated().await {
            Ok(updated) => statuses = updated,
            Err(_) => return,
        }
    }
}

fn relay_state(statuses: &[RelayStatus]) -> RelayState {
    if statuses.iter().any(|s| s.is_connected()) {
        RelayState::Connected
    } else if let Some(denied) = statuses.iter().find(|s| s.auth_denied_reason().is_some()) {
        if is_offered(denied.url()) { RelayState::Outdated } else { RelayState::Denied }
    } else if let Some(err) = statuses.iter().find_map(|s| s.last_error()) {
        RelayState::Unreachable(format!("{err:#}"))
    } else {
        RelayState::Connecting
    }
}

/// Hlásí cestu spojení při každé změně. Skončí s koncem spojení.
pub(crate) async fn follow_route(conn: &Connection, report: impl Fn(Route)) {
    let mut paths = conn.paths_stream();
    while let Some(list) = paths.next().await {
        if let Some(path) = list.iter().find(|path| path.is_selected()) {
            report(if path.is_relay() { Route::Relay } else { Route::Direct });
        }
    }
}

/// Hlásí, jak dlouho trvá cesta k druhé straně a zpět, v milisekundách. Samo neskončí.
pub(crate) async fn follow_ping(conn: &Connection, report: impl Fn(u32)) {
    loop {
        let ping = conn.paths().iter().find(|path| path.is_selected()).map(|path| path.rtt());
        if let Some(ping) = ping {
            report(milliseconds(ping));
        }
        // Čerstvé spojení ještě nemá co říct.
        sleep(if ping.is_some() { PING_INTERVAL } else { Duration::from_millis(200) }).await;
    }
}

/// Skončí, když od druhé strany delší dobu nic nepřišlo. Sama se průběžně ptá, takže ticho
/// znamená ztracené spojení, ne nečinnost.
pub(crate) async fn silence(conn: &Connection) {
    let asking = async {
        loop {
            let _ = ask_usage(conn, u64::from(u32::MAX)).await;
            sleep(Duration::from_secs(2)).await;
        }
    };
    let watching = async {
        let received = || conn.stats().udp_rx.datagrams;
        let (mut last, mut since) = (received(), Instant::now());
        while since.elapsed() < SILENCE {
            sleep(Duration::from_millis(500)).await;
            if last != received() {
                (last, since) = (received(), Instant::now());
            }
        }
    };
    tokio::select! {
        () = asking => {}
        () = watching => {}
    }
}

/// Zaokrouhlí nahoru, takže i spojení v jedné síti ukáže aspoň 1 ms.
pub(crate) fn milliseconds(time: Duration) -> u32 {
    u32::try_from(time.as_micros().div_ceil(1000)).unwrap_or(u32::MAX).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_follows_the_usual_variables() {
        let found = |vars: &[(&str, &str)]| {
            let env = |name: &str| {
                vars.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
            };
            proxy("relay.example.org", env).map(|url| url.to_string())
        };
        let through = Some("http://proxy:3128/".to_owned());
        assert_eq!(found(&[]), None);
        assert_eq!(found(&[("HTTPS_PROXY", "http://proxy:3128")]), through);
        assert_eq!(found(&[("https_proxy", "proxy:3128")]), through);
        assert_eq!(found(&[("ALL_PROXY", "http://proxy:3128")]), through);
        // SOCKS neumíme, obyčejné HTTP se relaye netýká.
        assert_eq!(found(&[("ALL_PROXY", "socks5://proxy:1080")]), None);
        assert_eq!(found(&[("HTTP_PROXY", "http://proxy:3128")]), None);
        for (skip, used) in [
            ("relay.example.org", false),
            ("localhost, .example.org", false),
            ("*.example.org", false),
            ("*", false),
            ("ample.org", true),
            ("127.0.0.1,localhost", true),
        ] {
            let vars = [("HTTPS_PROXY", "http://proxy:3128"), ("NO_PROXY", skip)];
            assert_eq!(found(&vars).is_some(), used, "{skip}");
        }
        let any = |_: &str| Some("http://proxy:3128".to_owned());
        assert_eq!(proxy("127.0.0.1", any), None);
    }
}
