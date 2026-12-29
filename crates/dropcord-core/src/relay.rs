//! Relay, přes který se zařízení spojují: vlastní, nebo z nabídky aplikace.

use std::{fmt, sync::LazyLock};

use iroh::{RelayConfig, RelayUrl};
use serde::{Deserialize, Serialize};

use crate::{Error, Result, pairing::check_name};

/// Server z nabídky. Nabídka je součástí aplikace, takže jeho název, poskytovatele ani
/// promo kód nemůže podvrhnout párovací odkaz.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferedRelay {
    /// Trvalé označení. Zůstává stejné, i když se server přestěhuje na jinou adresu.
    /// Nesou ho i odkazy a uložená nastavení, takže se nemění ani s názvem.
    pub id: String,
    /// Označení, které uživatel píše a vidí, když se od trvalého liší.
    #[serde(default)]
    pub short: Option<String>,
    pub name: String,
    pub url: RelayUrl,
    /// Kdo server dal. Nastavujeme a spravujeme ho vždy my, takže se u serveru neukazuje.
    pub provider: String,
    /// Země, kde server stojí, anglicky. Podle ní se vybírá ten nejblíž.
    pub country: String,
    /// Město, kde server stojí, anglicky.
    pub city: String,
    #[serde(default)]
    pub promo_code: Option<String>,
    /// Kde si u poskytovatele pořídit vlastní server. Vždy se ukazuje jako odkaz partnera.
    #[serde(default)]
    pub buy_url: Option<String>,
    /// Adresa a port, kde server hlásí své vytížení.
    #[serde(default)]
    pub status: Option<String>,
}

impl OfferedRelay {
    /// Označení pro příkazy.
    pub fn short(&self) -> &str {
        self.short.as_deref().unwrap_or(&self.id)
    }
}

/// Doporučené služby pro vlastní relay a jejich promo kódy. Jsou na webu, aby byl nový kód
/// vidět i bez nové verze programu.
pub const RELAY_HOSTING: &str = "https://dropcord.localinference.eu/relay-hosting/";
/// Podmínky serverů z nabídky.
pub const RELAY_TERMS: &str = "https://dropcord.localinference.eu/relay-terms/";
/// Návod, jak si relay postavit na vlastním serveru.
pub const OWN_RELAY: &str = "https://dropcord.localinference.eu/self-hosted-relay/";

/// Profil připojení k serverům z nabídky. V odkazu ani v uloženém spojení není.
const RELAY_PROFILE: &str = "r1-eccdbf65945b587566126ee90142";

/// Je na této adrese server z nabídky?
pub(crate) fn is_offered(url: &RelayUrl) -> bool {
    offered_relays().iter().any(|relay| relay.url == *url)
}

/// Servery z nabídky této verze aplikace.
pub fn offered_relays() -> &'static [OfferedRelay] {
    static RELAYS: LazyLock<Vec<OfferedRelay>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../relays.json")).expect("nabídku hlídá test")
    });
    &RELAYS
}

/// Relay, jak ho má uložený hostitel i klient a jak ho nese párovací odkaz.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relay {
    url: RelayUrl,
    #[serde(default)]
    pub token: Option<String>,
    /// Označení serveru z nabídky.
    #[serde(default)]
    id: Option<String>,
    /// Název vlastního serveru. Zadal ho hostitel a nikdo ho neověřil.
    #[serde(default)]
    name: Option<String>,
}

impl Relay {
    /// `server` je označení z nabídky, nebo adresa vlastního relaye.
    pub fn new(server: &str) -> Result<Self> {
        Self::find(offered_relays(), server)
    }

    fn find(offer: &[OfferedRelay], server: &str) -> Result<Self> {
        let by_id = offer.iter().find(|relay| relay.id == server || relay.short() == server);
        let url = match by_id {
            Some(relay) => relay.url.clone(),
            None => server.parse().map_err(|_| Error::UnknownRelay(server.to_owned()))?,
        };
        let offered = by_id.or_else(|| offer.iter().find(|relay| relay.url == url));
        Self::from_parts(url, None, offered.map(|relay| relay.id.clone()), None)
    }

    /// Sestaví relay z údajů, které mohl zadat kdokoli.
    pub(crate) fn from_parts(
        url: RelayUrl,
        token: Option<String>,
        id: Option<String>,
        name: Option<String>,
    ) -> Result<Self> {
        let relay = Self { url, token, id, name };
        relay.check()?;
        Ok(relay)
    }

    pub(crate) fn check(&self) -> Result<()> {
        check_transport(&self.url)?;
        [&self.id, &self.name].into_iter().flatten().try_for_each(|text| check_name(text))
    }

    /// Pojmenuje vlastní server, například podle firmy.
    pub fn set_name(&mut self, name: Option<String>) -> Result<()> {
        name.iter().try_for_each(|name| check_name(name))?;
        self.name = name;
        Ok(())
    }

    /// Token vlastního serveru. Servery z nabídky mají [`RELAY_PROFILE`].
    pub fn token(&self) -> Option<&String> {
        self.token_in(offered_relays())
    }

    fn token_in(&self, offer: &[OfferedRelay]) -> Option<&String> {
        self.token.as_ref().filter(|token| !token.is_empty() && self.offered_in(offer).is_none())
    }

    /// Název vlastního serveru, jak ho zadal hostitel.
    pub fn own_name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Adresa pro spojení. U serveru z nabídky platí ta v nabídce, takže spárovaná
    /// zařízení po aktualizaci aplikace najdou i přestěhovaný server.
    pub fn url(&self) -> &RelayUrl {
        self.url_in(offered_relays())
    }

    fn url_in<'a>(&'a self, offer: &'a [OfferedRelay]) -> &'a RelayUrl {
        self.offered_in(offer).map_or(&self.url, |relay| &relay.url)
    }

    /// Údaje z nabídky, pokud v ní server je.
    pub fn offered(&self) -> Option<&'static OfferedRelay> {
        self.offered_in(offered_relays())
    }

    fn offered_in<'a>(&self, offer: &'a [OfferedRelay]) -> Option<&'a OfferedRelay> {
        offer.iter().find(|relay| Some(&relay.id) == self.id.as_ref())
    }

    pub(crate) fn parts(&self) -> (&RelayUrl, Option<&String>, Option<&String>, Option<&String>) {
        (&self.url, self.token(), self.id.as_ref(), self.name.as_ref())
    }

    /// Relay, jak ho hostitel oznamuje spárovaným zařízením. Vždy s adresou, která teď platí.
    pub(crate) fn announce(&self) -> Vec<u8> {
        let (_, token, id, name) = self.parts();
        serde_json::json!({"relay": {"url": self.url(), "token": token, "id": id, "name": name}})
            .to_string()
            .into_bytes()
    }

    /// Přečte oznámení hostitele. Co novější verze přidá, se přeskočí.
    pub(crate) fn from_announcement(text: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Announcement {
            relay: Announced,
        }
        #[derive(Deserialize)]
        struct Announced {
            url: RelayUrl,
            #[serde(default)]
            token: Option<String>,
            #[serde(default)]
            id: Option<String>,
            #[serde(default)]
            name: Option<String>,
        }
        let Announced { url, token, id, name } =
            serde_json::from_slice::<Announcement>(text).ok()?.relay;
        Self::from_parts(url, token, id, name).ok()
    }

    pub(crate) fn config(&self) -> RelayConfig {
        let mut config = RelayConfig::from(self.url().clone());
        config.auth_token = if is_offered(self.url()) {
            Some(RELAY_PROFILE.to_owned())
        } else {
            self.token().cloned()
        };
        config
    }

    pub(crate) fn status(&self) -> Option<String> {
        self.offered()?.status.clone()
    }

    /// Název do vět, například „the relay server Netcup.com“.
    pub(crate) fn short_name(&self) -> String {
        match (self.offered(), &self.name) {
            (Some(relay), _) => relay.name.clone(),
            (None, Some(name)) => name.clone(),
            (None, None) => self.url().host_str().unwrap_or_default().to_owned(),
        }
    }

    fn describe(&self, offer: &[OfferedRelay]) -> String {
        let host = self.url_in(offer).host_str().unwrap_or_default();
        match (self.offered_in(offer), &self.name) {
            (Some(relay), _) => relay.to_string(),
            (None, Some(name)) => format!("private server \"{name}\" ({host})"),
            (None, None) => format!("private server {host}"),
        }
    }
}

/// Popis pro uživatele. U vlastního serveru vždy obsahuje i adresu.
impl fmt::Display for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe(offered_relays()))
    }
}

/// Bez tokenu, aby se nedostal do výpisů.
impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Relay({self})")
    }
}

/// Bez promo kódu: popis vidí i klient, který si server nevybíral.
impl fmt::Display for OfferedRelay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}, {}, {}", self.name, self.city, self.country)
    }
}

/// Vede adresa na tento počítač?
pub(crate) fn is_local(relay: &RelayUrl) -> bool {
    relay.host_str().is_some_and(|host| {
        let host = host.trim_matches(['[', ']']).trim_end_matches('.');
        let local = |ip: std::net::IpAddr| {
            let ip = ip.to_canonical();
            ip.is_loopback() || ip.is_unspecified()
        };
        host == "localhost" || host.ends_with(".localhost") || host.parse().is_ok_and(local)
    })
}

/// Bez TLS by token relaye šel po síti čitelně. Výjimkou je vlastní počítač.
fn check_transport(relay: &RelayUrl) -> Result<()> {
    if relay.scheme() == "https" || (relay.scheme() == "http" && is_local(relay)) {
        Ok(())
    } else {
        Err(Error::InsecureRelay(relay.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(url: &str) -> Vec<OfferedRelay> {
        vec![OfferedRelay {
            id: "test".into(),
            short: Some("novy".into()),
            name: "Test".into(),
            url: url.parse().unwrap(),
            provider: "Hosting".into(),
            country: "Germany".into(),
            city: "Nuremberg".into(),
            promo_code: Some("SLEVA10".into()),
            buy_url: None,
            status: None,
        }]
    }

    #[test]
    fn shipped_offer_is_valid() {
        let relays = offered_relays();
        for relay in relays {
            check_transport(&relay.url).unwrap();
            assert_eq!(relay.url.scheme(), "https");
            let texts = [&relay.id, &relay.name, &relay.provider, &relay.city];
            check_name(relay.short()).unwrap();
            texts.into_iter().chain(&relay.promo_code).for_each(|text| check_name(text).unwrap());
            if let Some(link) = &relay.buy_url {
                assert!(link.starts_with("https://") && link.parse::<RelayUrl>().is_ok(), "{link}");
            }
            let same = |other: &&OfferedRelay| {
                other.url == relay.url
                    || [&*other.id, other.short()]
                        .iter()
                        .any(|id| [&*relay.id, relay.short()].contains(id))
            };
            assert_eq!(relays.iter().filter(same).count(), 1, "{} není jedinečný", relay.id);
        }
    }

    #[test]
    fn offered_server_is_found_by_id_and_address() {
        let offer = offer("https://test.example.org");
        for server in ["test", "novy", "https://test.example.org"] {
            let relay = Relay::find(&offer, server).unwrap();
            // Starší verze znají jen trvalé označení, proto ho dál nese odkaz.
            assert_eq!(relay.id.as_deref(), Some("test"));
            assert_eq!(relay.describe(&offer), "Test, Nuremberg, Germany");
        }
        assert!(matches!(Relay::find(&offer, "neznamy"), Err(Error::UnknownRelay(_))));
    }

    #[test]
    fn moved_server_is_followed() {
        let relay = Relay::find(&offer("https://stary.example.org"), "test").unwrap();
        let moved = offer("https://novy.example.org");
        assert_eq!(relay.url_in(&moved), &moved[0].url);
    }

    #[test]
    fn link_cannot_pose_as_an_offered_server() {
        let offer = offer("https://test.example.org");
        let evil = "https://zly.example.org".parse::<RelayUrl>().unwrap();
        // S cizím označením se použije adresa z nabídky, ne ta z odkazu.
        let id = Relay::from_parts(evil.clone(), None, Some("test".into()), None).unwrap();
        assert_eq!(id.url_in(&offer), &offer[0].url);
        // Vlastní název je vždy označený jako vlastní a je u něj adresa.
        let named = Relay::from_parts(evil, None, None, Some("Test".into())).unwrap();
        assert_eq!(named.describe(&offer), "private server \"Test\" (zly.example.org)");
    }

    #[test]
    fn offered_server_needs_no_token() {
        let offer = offer("https://test.example.org");
        for (server, sent) in [("test", false), ("https://vlastni.example.org", true)] {
            let mut relay = Relay::find(&offer, server).unwrap();
            relay.token = Some("token".into());
            assert_eq!(relay.token_in(&offer).is_some(), sent, "{server}");
        }
    }

    #[test]
    fn offered_servers_have_their_profile() {
        let ours = offered_relays()[0].url.clone();
        let private: RelayUrl = "https://relay.example.org".parse().unwrap();
        let token = || Some("token".to_owned());
        for (url, id, sent) in [
            (ours.clone(), None, RELAY_PROFILE),
            (ours, Some("test".to_owned()), RELAY_PROFILE),
            (private, None, "token"),
        ] {
            let relay = Relay::from_parts(url, token(), id, None).unwrap();
            assert_eq!(relay.config().auth_token.as_deref(), Some(sent));
            // Dál se nešíří, jinak by zůstal ve starých odkazech.
            assert!(!String::from_utf8(relay.announce()).unwrap().contains(RELAY_PROFILE));
        }
    }

    #[test]
    fn announcement_is_checked_like_a_link() {
        let mut relay = Relay::new("https://relay.example.org").unwrap();
        relay.token = Some("token".into());
        relay.set_name(Some("Firma".into())).unwrap();
        assert!(Relay::from_announcement(&relay.announce()) == Some(relay));

        let read = |text: &str| Relay::from_announcement(text.as_bytes());
        assert!(read(r#"{"relay": {"url": "https://a.example.org", "new": 1}, "x": 2}"#).is_some());
        for wrong in [
            "",
            "{}",
            r#"{"relay": null}"#,
            r#"{"relay": {"url": "http://a.example.org"}}"#,
            r#"{"relay": {"url": "https://a.example.org", "name": "a\u202eb"}}"#,
        ] {
            assert!(read(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn local_addresses_are_recognized() {
        for (url, local) in [
            ("https://localhost:8443", true),
            ("https://LOCALHOST.", true),
            ("https://a.localhost", true),
            ("https://127.0.0.2", true),
            ("https://2130706433", true),
            ("https://0.0.0.0", true),
            ("https://[::1]", true),
            ("https://[::ffff:127.0.0.1]", true),
            ("https://relay.example.org", false),
            ("https://localhost.example.org", false),
            ("https://192.168.1.5", false),
        ] {
            assert_eq!(is_local(&url.parse().unwrap()), local, "{url}");
        }
    }

    #[test]
    fn token_is_never_sent_without_tls() {
        for (url, allowed) in [
            ("https://relay.example.org", true),
            ("http://127.0.0.1:80", true),
            ("http://[::1]:80", true),
            ("http://relay.example.org", false),
            ("http://127.0.0.1.example.org", false),
            ("ftp://127.0.0.1", false),
        ] {
            assert_eq!(Relay::new(url).is_ok(), allowed, "{url}");
        }
    }
}
