//! Upozornění na novou verzi. Z webu se přečte jen její číslo, nic se nestahuje ani
//! neinstaluje. Když se to nepovede, program mlčí.

use std::{path::PathBuf, time::Duration};

use iroh::tls::default_provider;
use reqwest::{Client, Proxy, StatusCode, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use tokio::time::sleep;

use crate::{
    Result,
    file::JsonFile,
    network::{authorities, env, proxy},
};

const ADDRESS: &str = "https://dropcord.localinference.eu/version.json";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_ANSWER: usize = 4096;

/// O tolik nejvýš zdrží příkaz `status`, když web neodpovídá.
const TIMEOUT: Duration = Duration::from_secs(2);
/// Na kontrolu na pozadí nikdo nečeká.
const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(20);

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Web nebyl dostupný, například hned po přihlášení ještě nejede Wi-Fi.
const RETRY: Duration = Duration::from_secs(60 * 60);

/// Verze novější než tato.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Update {
    pub version: String,
    /// Stránka s popisem změn, vždy na našem webu nebo v našem repozitáři.
    pub notes: String,
    /// V této verzi je bezpečnostní chyba.
    pub safety: bool,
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
            *settings = Some(AppSettings { check_updates });
            Ok(())
        })
    }

    /// Zeptá se hned. `None` znamená i vypnutou kontrolu nebo nedostupný web.
    pub async fn check(&self) -> Option<Update> {
        if !self.enabled() {
            return None;
        }
        ask(ADDRESS, TIMEOUT).await.ok().flatten()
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
    let url = Url::parse(address)?;
    let mut client = Client::builder()
        .timeout(timeout)
        .redirect(Policy::none())
        .tls_backend_preconfigured(authorities().client_config(default_provider())?)
        .no_proxy();
    if let Some(proxy) = url.host_str().and_then(|host| proxy(host, env)) {
        client = client.proxy(Proxy::all(proxy.as_str())?);
    }
    let mut response = client.build()?.get(url).send().await?;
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
    Ok(newer(&body, CURRENT))
}

#[derive(Deserialize)]
struct Newest {
    version: String,
    notes: String,
    /// Starší verze než tato mají bezpečnostní chybu.
    oldest_safe: String,
}

fn newer(answer: &[u8], current: &str) -> Option<Update> {
    let Newest { version, notes, oldest_safe } = serde_json::from_slice(answer).ok()?;
    let current = numbers(current)?;
    let safety = current < numbers(&oldest_safe)?;
    let notes = our_page(&notes)?;
    (numbers(&version)? > current).then_some(Update { version, notes, safety })
}

/// Přesně tři čísla oddělená tečkou, nic jiného nevydáváme.
fn numbers(version: &str) -> Option<[u32; 3]> {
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
