//! Upozornění na novou verzi. Z webu se přečte jen její číslo, nic se nestahuje ani
//! neinstaluje. Když se to nepovede, program mlčí.

use std::{path::PathBuf, time::Duration};

use chrono::{NaiveDate, Utc};
use iroh::tls::default_provider;
use reqwest::{Client, ClientBuilder, Proxy, StatusCode, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use tokio::time::sleep;

use crate::{
    Error, Release, Result, changelog,
    file::JsonFile,
    network::{authorities, env, proxy},
};

const ADDRESS: &str = "https://dropcord.localinference.eu/version.json";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_ANSWER: usize = 4096;

/// O tolik nejvýš zdrží příkaz `status`, když web neodpovídá.
const TIMEOUT: Duration = Duration::from_secs(2);
/// Na výsledek se uživatel dívá, ale chce ho.
const ASKED_TIMEOUT: Duration = Duration::from_secs(10);
/// Na kontrolu na pozadí nikdo nečeká.
const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(20);

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Web nebyl dostupný, například hned po přihlášení ještě nejede Wi-Fi.
const RETRY: Duration = Duration::from_secs(60 * 60);
/// Kolik dní po vydání si aplikace verzi sama nenainstaluje, aby šla chybná včas stáhnout.
const SETTLING: i64 = 2;

/// Verze novější než tato.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Update {
    pub version: String,
    /// Stránka s popisem změn, vždy na našem webu nebo v našem repozitáři.
    pub notes: String,
    /// V této verzi je bezpečnostní chyba.
    pub safety: bool,
    /// Den vydání, když mu rozumíme.
    #[serde(skip)]
    pub date: Option<NaiveDate>,
}

impl Update {
    /// Vydání už je dost staré. Oprava bezpečnosti nečeká.
    fn is_settled(&self, today: NaiveDate) -> bool {
        self.safety || self.date.is_some_and(|date| (today - date).num_days() >= SETTLING)
    }
}

/// Kontrola nových verzí a její vypínač, společný pro okno i příkazovou řádku.
#[derive(Clone)]
pub struct Updates {
    dir: PathBuf,
}

/// Nastavení, které platí i na počítači, který nic nesdílí. Je v `app.json`.
#[derive(Serialize, Deserialize)]
struct AppSettings {
    check_updates: bool,
    /// Verze, jejíž novinky už uživatel viděl. Verze 0.1.0 ji nezapisovala.
    #[serde(default)]
    seen: Option<String>,
    /// Verze, na kterou se právě aktualizuje.
    #[serde(default)]
    installing: Option<String>,
    /// Zda se smí aplikace aktualizovat sama. `None`, dokud se uživatel nerozhodl.
    #[serde(default)]
    automatic: Option<bool>,
    /// Verze, jejíž instalace selhala. Sama ji aplikace znovu nezkouší.
    #[serde(default)]
    given_up: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self { check_updates: true, seen: None, installing: None, automatic: None, given_up: None }
    }
}

/// Co říct po spuštění jiné verze než minule.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct News {
    /// Verze, jejichž novinky uživatel ještě neviděl, nejnovější první.
    pub releases: Vec<Release>,
    /// Verze, jejíž instalace se nepovedla.
    pub failed: Option<String>,
}

impl Updates {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Zapnuto, dokud to uživatel nevypne. S poškozeným souborem se na web raději neptá.
    pub fn enabled(&self) -> bool {
        let settings = self.settings().load();
        settings.is_ok_and(|settings| settings.is_none_or(|settings| settings.check_updates))
    }

    pub fn set_enabled(&self, check_updates: bool) -> Result<()> {
        self.settings().update(|settings| {
            settings.get_or_insert_default().check_updates = check_updates;
            Ok(())
        })
    }

    /// Zda se smí aplikace aktualizovat sama. `None`, dokud se uživatel nerozhodl.
    pub fn automatic(&self) -> Option<bool> {
        self.settings().load().ok()??.automatic
    }

    pub fn set_automatic(&self, automatic: bool) -> Result<()> {
        self.settings().update(|settings| {
            settings.get_or_insert_default().automatic = Some(automatic);
            Ok(())
        })
    }

    /// Má si aplikace tuto verzi nainstalovat sama? `urgent` znamená, že s tou současnou už
    /// nejde pracovat, a tak se nečeká.
    pub fn installs_itself(&self, update: &Update, urgent: bool) -> bool {
        let Ok(Some(settings)) = self.settings().load() else { return false };
        settings.check_updates
            && settings.automatic == Some(true)
            && settings.given_up.as_ref() != Some(&update.version)
            && (urgent || update.is_settled(Utc::now().date_naive()))
    }

    /// Zjistí po spuštění, co je nového od minula. `used` říká, že nastavení už nějaké je,
    /// takže jde o aktualizaci, a ne o první spuštění.
    pub fn start(&self, used: bool) -> Result<News> {
        self.start_as(CURRENT, used)
    }

    fn start_as(&self, current: &str, used: bool) -> Result<News> {
        self.settings().update(|settings| {
            let settings = settings.get_or_insert_default();
            let current_numbers = numbers(current);
            let failed = settings.installing.take();
            let failed = failed.filter(|version| numbers(version) > current_numbers);
            if failed.is_some() {
                settings.given_up.clone_from(&failed);
            }
            let seen = settings
                .seen
                .get_or_insert_with(|| if used { "0.1.0" } else { current }.to_owned());
            let (seen, mut releases) = (numbers(seen), changelog());
            releases.retain(|release| {
                let version = numbers(release.version);
                version > seen && version <= current_numbers
            });
            Ok(News { releases, failed })
        })
    }

    /// Uživatel novinky této verze viděl.
    pub fn set_seen(&self) -> Result<()> {
        self.settings().update(|settings| {
            settings.get_or_insert_default().seen = Some(CURRENT.to_owned());
            Ok(())
        })
    }

    /// Zapamatuje si, na jakou verzi se přechází, aby se po spuštění poznal neúspěch.
    pub fn set_installing(&self, version: &str) -> Result<()> {
        self.settings().update(|settings| {
            settings.get_or_insert_default().installing = Some(version.to_owned());
            Ok(())
        })
    }

    /// Aktualizace se nepovedla. Vrátí, zda už instalace začala, taková se sama neopakuje.
    pub fn stop_installing(&self) -> Result<bool> {
        self.settings().update(|settings| {
            let settings = settings.get_or_insert_default();
            let failed = settings.installing.take();
            let begun = failed.is_some();
            settings.given_up = failed.or(settings.given_up.take());
            Ok(begun)
        })
    }

    /// Zeptá se hned. `None` znamená i vypnutou kontrolu nebo nedostupný web.
    pub async fn check(&self) -> Option<Update> {
        if !self.enabled() {
            return None;
        }
        ask(ADDRESS, TIMEOUT).await.ok().flatten()
    }

    /// Zeptá se na přání uživatele, i když je pravidelná kontrola vypnutá. Na rozdíl od
    /// [`Updates::check`] rozliší, že novější verze není a že se to nepodařilo zjistit.
    pub async fn check_now(&self) -> Result<Option<Update>> {
        let answer = fetch(ADDRESS, ASKED_TIMEOUT).await.ok().flatten();
        answer.and_then(|answer| compare(&answer, CURRENT)).ok_or(Error::NoAnswerFromWeb)
    }

    /// Ptá se po spuštění a potom jednou denně. Samo neskončí.
    pub async fn follow(&self, report: impl Fn(Option<Update>)) {
        loop {
            let answer = match self.enabled() {
                true => ask(ADDRESS, BACKGROUND_TIMEOUT).await,
                false => Ok(None),
            };
            let wait = if answer.is_ok() { DAY } else { RETRY };
            if let Ok(update) = answer {
                report(update);
            }
            sleep(wait).await;
        }
    }

    fn settings(&self) -> JsonFile<AppSettings> {
        JsonFile::new(self.dir.join("app.json"))
    }
}

/// Chyba znamená, že web vůbec neodpověděl. Požadavek neobsahuje nic o uživateli ani o verzi.
async fn ask(
    address: &str,
    timeout: Duration,
) -> Result<Option<Update>, Box<dyn std::error::Error + Send + Sync>> {
    Ok(fetch(address, timeout).await?.and_then(|answer| newer(&answer, CURRENT)))
}

/// Obsah souboru s číslem nejnovější verze. `None`, když web místo něj poslal něco jiného.
async fn fetch(
    address: &str,
    timeout: Duration,
) -> Result<Option<Vec<u8>>, Box<dyn std::error::Error + Send + Sync>> {
    let url = Url::parse(address)?;
    let client = web_client(&url, Policy::none())?.timeout(timeout).build()?;
    let mut response = client.get(url).send().await?;
    if response.status() != StatusCode::OK {
        return Ok(None);
    }
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await? {
        body.extend_from_slice(&part);
        if body.len() > MAX_ANSWER {
            return Ok(None);
        }
    }
    Ok(Some(body))
}

/// Připojení k webu se stejnými pravidly pro proxy a certifikáty, jaká má zbytek programu.
pub(crate) fn web_client(
    url: &Url,
    redirect: Policy,
) -> Result<ClientBuilder, Box<dyn std::error::Error + Send + Sync>> {
    let client = Client::builder()
        .redirect(redirect)
        .tls_backend_preconfigured(authorities().client_config(default_provider())?)
        .no_proxy();
    Ok(match url.host_str().and_then(|host| proxy(host, env)) {
        Some(proxy) => client.proxy(Proxy::all(proxy.as_str())?),
        None => client,
    })
}

#[derive(Deserialize)]
struct Newest {
    version: String,
    notes: String,
    /// Starší verze než tato mají bezpečnostní chybu.
    oldest_safe: String,
    #[serde(default)]
    date: String,
}

fn newer(answer: &[u8], current: &str) -> Option<Update> {
    compare(answer, current).flatten()
}

/// Vnější `None` znamená, že odpovědi nerozumíme, vnitřní, že novější verze není.
fn compare(answer: &[u8], current: &str) -> Option<Option<Update>> {
    let Newest { version, notes, oldest_safe, date } = serde_json::from_slice(answer).ok()?;
    let current = numbers(current)?;
    let safety = current < numbers(&oldest_safe)?;
    let notes = our_page(&notes)?;
    let date = date.parse().ok();
    Some((numbers(&version)? > current).then_some(Update { version, notes, safety, date }))
}

/// Přesně tři čísla oddělená tečkou, nic jiného nevydáváme.
pub(crate) fn numbers(version: &str) -> Option<[u32; 3]> {
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let mut parts = version.split('.').map(|part| part.parse().ok().filter(|_| digits(part)));
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

/// Adresa se otevírá v prohlížeči, proto smí vést jen k nám.
fn our_page(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    let ours = match url.host_str()? {
        "dropcord.localinference.eu" => true,
        "github.com" => url.path().starts_with("/LOCALinference-eu/"),
        _ => false,
    };
    let plain = url.port().is_none() && url.username().is_empty() && url.password().is_none();
    (ours && plain && url.scheme() == "https").then(|| url.into())
}

/// Formulář na GitHubu pro nahlášení chyby, s vyplněnou verzí a systémem.
pub fn report_address() -> String {
    format!(
        "https://github.com/LOCALinference-eu/Dropcord/issues/new?template=bug.yml&version={},%20{}%20{}",
        CURRENT,
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    const NOTES: &str = "https://github.com/LOCALinference-eu/Dropcord/releases";

    fn answer(version: &str, notes: &str, oldest_safe: &str) -> String {
        format!(
            r#"{{"version": "{version}", "date": "2026-12-25", "notes": "{notes}",
                "oldest_safe": "{oldest_safe}"}}"#
        )
    }

    #[test]
    fn only_a_newer_version_is_reported() {
        let found = |current, version, oldest_safe| {
            let update = newer(answer(version, NOTES, oldest_safe).as_bytes(), current)?;
            assert_eq!((update.version.as_str(), update.notes.as_str()), (version, NOTES));
            Some(update.safety)
        };
        assert_eq!(found("0.9.0", "0.10.0", "0.1.0"), Some(false));
        assert_eq!(found("0.9.9", "1.0.0", "0.9.9"), Some(false));
        assert_eq!(found("0.9.0", "0.10.0", "0.9.1"), Some(true));
        assert_eq!(found("0.10.0", "0.10.0", "0.1.0"), None);
        assert_eq!(found("0.10.0", "0.9.9", "0.1.0"), None);
        assert!(numbers(CURRENT).is_some(), "tuto verzi by nešlo porovnat");
    }

    #[test]
    fn nonsense_is_ignored() {
        for version in
            ["", "1", "1.0", "1.0.0.0", "v1.0.0", "1.0.0-beta", "+1.0.0", "1..0", " 1.0.0"]
        {
            assert_eq!(numbers(version), None, "{version}");
            assert_eq!(newer(answer(version, NOTES, "0.1.0").as_bytes(), "0.1.0"), None);
            assert_eq!(newer(answer("9.0.0", NOTES, version).as_bytes(), "0.1.0"), None);
        }
        assert_eq!(newer(b"<html>", "0.1.0"), None);
        // Kdo se ptá tlačítkem, má poznat neúspěch od toho, že novější verze není.
        assert_eq!(compare(b"<html>", "0.1.0"), None);
        assert_eq!(compare(answer("0.1.0", NOTES, "0.1.0").as_bytes(), "0.1.0"), Some(None));
        assert_eq!(newer(br#"{"version": null}"#, "0.1.0"), None);
    }

    #[test]
    fn notes_lead_only_to_us() {
        assert!(our_page(NOTES).is_some());
        assert!(our_page("https://dropcord.localinference.eu/docs/files/#updating").is_some());
        for wrong in [
            "http://dropcord.localinference.eu/",
            "https://dropcord.localinference.eu.example.org/",
            "https://dropcord.localinference.eu@example.org/",
            "https://user@dropcord.localinference.eu/",
            "https://dropcord.localinference.eu:8443/",
            "https://github.com/someone/Dropcord",
            "https://github.com/LOCALinference-eu/../someone",
            "https://github.com/LOCALinference-eu-other/x",
            "file:///C:/Windows/System32/calc.exe",
            "calc.exe",
        ] {
            assert_eq!(our_page(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn check_is_on_until_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let updates = Updates::new(dir.path());
        assert!(updates.enabled());
        updates.set_enabled(false).unwrap();
        assert!(!Updates::new(dir.path()).enabled());
        updates.set_enabled(true).unwrap();
        assert!(updates.enabled());
        std::fs::write(dir.path().join("app.json"), "{").unwrap();
        assert!(!updates.enabled());
    }

    #[test]
    fn news_wait_until_seen() {
        let dir = tempfile::tempdir().unwrap();
        let updates = Updates::new(dir.path());
        let versions = |news: News| news.releases.iter().map(|r| r.version).collect::<Vec<_>>();
        // Po první instalaci není co oznamovat, po aktualizaci z 0.1.0 ano.
        assert_eq!(updates.start_as("0.2.0", false).unwrap(), News::default());
        std::fs::remove_file(dir.path().join("app.json")).unwrap();
        std::fs::write(dir.path().join("app.json"), r#"{"check_updates": false}"#).unwrap();
        assert_eq!(versions(updates.start_as("0.2.0", true).unwrap()), ["0.2.0"]);
        assert_eq!(versions(updates.start_as("0.2.0", true).unwrap()), ["0.2.0"]);
        assert!(!updates.enabled());
        // Verze, která se teprve chystá, se neukáže.
        assert!(versions(updates.start_as("0.1.0", true).unwrap()).is_empty());
        updates.set_seen().unwrap();
        assert!(updates.start(true).unwrap().releases.is_empty());
    }

    #[test]
    fn failed_installation_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let updates = Updates::new(dir.path());
        updates.set_installing("999.0.0").unwrap();
        updates.set_automatic(true).unwrap();
        assert_eq!(updates.start(false).unwrap().failed.as_deref(), Some("999.0.0"));
        let newest = answer("999.0.0", NOTES, "998.0.0");
        assert!(!updates.installs_itself(&newer(newest.as_bytes(), CURRENT).unwrap(), true));
        assert_eq!(updates.start(false).unwrap().failed, None);
        updates.set_installing(CURRENT).unwrap();
        assert_eq!(updates.start(false).unwrap().failed, None);
    }

    #[test]
    fn installs_itself_only_when_allowed_and_settled() {
        let dir = tempfile::tempdir().unwrap();
        let updates = Updates::new(dir.path());
        let released = |days: i64, oldest_safe| {
            let day = (Utc::now() - chrono::Duration::days(days)).date_naive().to_string();
            let answer = answer("999.0.0", NOTES, oldest_safe).replace("2026-12-25", &day);
            newer(answer.as_bytes(), CURRENT).unwrap()
        };
        let (fresh, settled) = (released(1, "0.1.0"), released(3, "0.1.0"));
        // Bez rozhodnutí uživatele nic, ani naléhavé.
        assert_eq!(updates.automatic(), None);
        assert!(!updates.installs_itself(&settled, true));
        updates.set_automatic(true).unwrap();
        assert!(updates.installs_itself(&settled, false));
        assert!(!updates.installs_itself(&fresh, false));
        assert!(updates.installs_itself(&fresh, true));
        assert!(updates.installs_itself(&released(0, "998.0.0"), false));
        assert!(!updates.installs_itself(&Update { date: None, ..settled.clone() }, false));
        // Kdo nechce ani kontrolu, nechce ani instalaci.
        updates.set_enabled(false).unwrap();
        assert!(!updates.installs_itself(&settled, true));
        updates.set_enabled(true).unwrap();

        // Nestažený soubor se smí zkusit znovu, nepovedená instalace ne.
        assert!(!updates.stop_installing().unwrap());
        assert!(updates.installs_itself(&settled, false));
        updates.set_installing("999.0.0").unwrap();
        assert!(updates.stop_installing().unwrap());
        assert!(!updates.installs_itself(&settled, true));
        assert!(!updates.stop_installing().unwrap());
        assert!(!updates.installs_itself(&settled, true));
        assert!(updates.installs_itself(&Update { version: "999.0.1".into(), ..settled }, false));
        updates.set_automatic(false).unwrap();
        assert_eq!(updates.automatic(), Some(false));
    }

    /// Odpověď místního serveru a požadavek, který dostal.
    async fn asked(status: &str, body: &str) -> (Option<Update>, String) {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/version.json", server.local_addr().unwrap());
        let serve = async {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = [0; 1024];
            let length = stream.read(&mut request).await.unwrap();
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", body.len());
            // Klient smí spojení zavřít dřív, než dočte příliš dlouhou odpověď.
            let _ = stream.write_all((head + body).as_bytes()).await;
            String::from_utf8_lossy(&request[..length]).into_owned()
        };
        let (update, request) = tokio::join!(ask(&address, TIMEOUT), serve);
        (update.unwrap(), request)
    }

    #[tokio::test]
    async fn newest_version_is_read_from_the_web() {
        let newest = answer("999.0.0", NOTES, "998.0.0");
        let (update, request) = asked("200 OK", &newest).await;
        let update = update.unwrap();
        assert_eq!((update.version.as_str(), update.safety), ("999.0.0", true));
        assert!(request.starts_with("GET /version.json HTTP/1.1\r\n"));
        // O uživateli ani o jeho verzi web nic nedostane.
        assert!(!request.to_lowercase().contains("user-agent") && !request.contains(CURRENT));

        assert_eq!(asked("404 Not Found", &newest).await.0, None);
        assert_eq!(asked("302 Found\r\nLocation: https://example.org/", &newest).await.0, None);
        assert_eq!(asked("200 OK", &(newest + &" ".repeat(MAX_ANSWER))).await.0, None);
    }

    #[tokio::test]
    async fn silent_web_is_an_error_within_the_limit() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", server.local_addr().unwrap());
        assert!(ask(&address, Duration::from_millis(100)).await.is_err());
    }
}
