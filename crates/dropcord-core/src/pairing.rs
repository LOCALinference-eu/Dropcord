//! Párovací odkaz a jeho uplatnění.
//!
//! Odkaz nese vše, co klient potřebuje k prvnímu spojení, a jednorázové tajemství. To se
//! posílá až uvnitř šifrovaného tunelu a hostitel za něj zapíše `EndpointId` klienta.

use std::{
    fmt,
    net::SocketAddr,
    str::FromStr,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use data_encoding::BASE64URL_NOPAD;
use iroh::{EndpointAddr, EndpointId, RelayUrl, SecretKey, endpoint::Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::time::timeout;

use crate::{
    ClientConfig, Error, Network, NetworkOptions, Relay, RelayState, Result,
    network::{PAIR_ALPN, follow_relay},
};

const PREFIX: &str = "dropcord://pair#1.";
const PAIR_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) const ACCEPTED: u8 = 1;
pub(crate) const REFUSED: u8 = 0;
pub(crate) const FAILED: u8 = 2;

/// Jednorázové tajemství. 128 náhodných bitů nejde uhodnout ani bez omezení pokusů.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret(pub(crate) [u8; 16]);

impl Secret {
    pub(crate) fn generate() -> Self {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).expect("systém musí umět náhodná čísla");
        Self(bytes)
    }
}

/// Hostitel si ukládá jen otisk, takže z jeho nastavení odkaz sestavit nejde.
pub(crate) fn fingerprint(secret: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(secret))
}

/// Pozvánka pro jedno zařízení. Jako text je to odkaz, který se pošle druhé straně.
#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    /// Název, pod kterým se hostitel představuje.
    pub name: String,
    pub host: EndpointId,
    pub relay: Relay,
    pub(crate) secret: Secret,
}

impl Invite {
    /// Připojení bez ukládání, pro sandbox. Klíč zařízení vychází z odkazu, takže další
    /// sandbox se stejným odkazem je pro hostitele totéž zařízení.
    ///
    /// Odkaz tím přestává být jednorázový: dokud hostitel zařízení neodebere, má ten, kdo
    /// odkaz zná, jeho přístup. U běžného párování je klíč náhodný a použitý odkaz k ničemu.
    pub async fn temporary(
        &self,
        listen: SocketAddr,
        options: &NetworkOptions,
    ) -> Result<ClientConfig> {
        if !listen.ip().is_loopback() {
            return Err(Error::NotLoopback(listen));
        }
        let key = self.device_key();
        let network = options.network(&self.relay, false);
        redeem(self, key.clone(), &network).await?;
        Ok(ClientConfig { key, network, host: self.host, listen, store: None })
    }

    fn device_key(&self) -> SecretKey {
        let mut hash = Sha256::new();
        hash.update(b"dropcord sandbox key 1");
        hash.update(self.host.as_bytes());
        hash.update(self.secret.0);
        SecretKey::from_bytes(&hash.finalize().into())
    }
}

/// Krátké názvy, aby byl odkaz co nejkratší.
#[derive(Serialize, Deserialize)]
struct Payload {
    n: String,
    h: String,
    r: RelayUrl,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t: Option<String>,
    /// Označení relaye v nabídce a název vlastního relaye.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    i: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    l: Option<String>,
    s: String,
}

impl fmt::Display for Invite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (url, token, id, label) = self.relay.parts();
        let payload = Payload {
            n: self.name.clone(),
            h: BASE64URL_NOPAD.encode(self.host.as_bytes()),
            r: url.clone(),
            t: token.cloned(),
            i: id.cloned(),
            l: label.cloned(),
            s: BASE64URL_NOPAD.encode(&self.secret.0),
        };
        let json = serde_json::to_vec(&payload).map_err(|_| fmt::Error)?;
        write!(f, "{PREFIX}{}", BASE64URL_NOPAD.encode(&json))
    }
}

/// Bez tajemství, aby se nedostalo do výpisů.
impl fmt::Debug for Invite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invite").field("name", &self.name).field("host", &self.host).finish()
    }
}

impl FromStr for Invite {
    type Err = Error;

    fn from_str(link: &str) -> Result<Self> {
        // Při kopírování ze zprávy se odkaz může zalomit.
        let link: String = link.split_whitespace().collect();
        let invalid = || Error::Invite("is incomplete or damaged");
        let payload = link.strip_prefix(PREFIX).ok_or_else(|| {
            match link.starts_with("dropcord://pair#") {
                true => Error::Invite("was made by a different version of Dropcord"),
                false => invalid(),
            }
        })?;
        let json = BASE64URL_NOPAD.decode(payload.as_bytes()).map_err(|_| invalid())?;
        let payload: Payload = serde_json::from_slice(&json).map_err(|_| invalid())?;
        let bytes = |text: String| BASE64URL_NOPAD.decode(text.as_bytes()).map_err(|_| invalid());
        let host: [u8; 32] = bytes(payload.h)?.try_into().map_err(|_| invalid())?;
        check_name(&payload.n)?;
        Ok(Self {
            name: payload.n,
            host: EndpointId::from_bytes(&host).map_err(|_| invalid())?,
            relay: Relay::from_parts(payload.r, payload.t, payload.i, payload.l)?,
            secret: Secret(bytes(payload.s)?.try_into().map_err(|_| invalid())?),
        })
    }
}

/// Znak, který v názvu nemá co dělat: řídicí znaky ovládají terminál, znaky pro směr psaní umí
/// text na obrazovce zpřeházet a neviditelnými by se někdo mohl vydávat za jiného.
/// Kategorie `Cf` podle Unicode a prázdné znaky mimo ni.
pub(crate) fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{AD}' | '\u{34F}' | '\u{600}'..='\u{605}' | '\u{61C}' | '\u{6DD}' | '\u{70F}'
            | '\u{890}'..='\u{891}' | '\u{8E2}' | '\u{115F}'..='\u{1160}' | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}')
}

/// Neviditelný znak, který je na svém místě: spojuje obrázky nebo písmena, která se bez něj
/// zapsat nedají, například v perštině. Mezi latinkou, azbukou ani řečtinou smysl nemá.
fn joins(before: Option<char>, c: char, after: Option<char>) -> bool {
    match c {
        '\u{FE0F}' => before.is_some_and(|before| before >= '\u{2000}'),
        '\u{200C}' | '\u{200D}' => {
            [before, after].into_iter().all(|near| near.is_some_and(|near| near >= '\u{600}'))
        }
        _ => false,
    }
}

/// Název se vypisuje do terminálu a do okna, proto v něm nesmí být klamavé znaky.
pub(crate) fn check_name(name: &str) -> Result<()> {
    let chars: Vec<char> = name.chars().collect();
    let deceptive = chars.iter().enumerate().any(|(i, &c)| {
        let before = i.checked_sub(1).map(|i| chars[i]);
        is_deceptive(c) && !joins(before, c, chars.get(i + 1).copied())
    });
    let valid = !name.trim().is_empty() && name.trim() == name && chars.len() <= 64 && !deceptive;
    if valid { Ok(()) } else { Err(Error::Name(name.to_owned())) }
}

/// Uplatní pozvánku. Po úspěchu hostitel zařízení s tímto klíčem zná.
pub(crate) async fn redeem(invite: &Invite, key: SecretKey, network: &Network) -> Result<()> {
    let endpoint = network.bind(key).await?;
    let host = EndpointAddr::new(invite.host).with_relay_url(invite.relay.url().clone());
    let exchange = async {
        let conn = endpoint.connect(host, PAIR_ALPN).await.map_err(|_| Error::HostUnreachable)?;
        let answer = ask(&conn, &invite.secret).await;
        conn.close(0u32.into(), b"");
        match answer {
            Some(ACCEPTED) => Ok(()),
            Some(REFUSED) => Err(Error::InviteRefused),
            _ => Err(Error::PairingFailed),
        }
    };
    let (denied, was_denied) = tokio::sync::oneshot::channel();
    let denied = std::sync::Mutex::new(Some(denied));
    let reached = AtomicBool::new(false);
    let watch_relay = follow_relay(endpoint.clone(), |relay| {
        if relay == RelayState::Connected {
            reached.store(true, Ordering::Relaxed);
        }
        let refused = match relay {
            RelayState::Denied => Error::RelayDenied,
            RelayState::Outdated => Error::Outdated(invite.relay.short_name()),
            _ => return,
        };
        if let Some(denied) = denied.lock().ok().and_then(|mut denied| denied.take()) {
            let _ = denied.send(refused);
        }
    });
    let result = tokio::select! {
        result = timeout(PAIR_TIMEOUT, exchange) => result.unwrap_or(Err(Error::HostUnreachable)),
        Ok(refused) = was_denied => Err(refused),
        () = watch_relay => Err(Error::HostUnreachable),
    };
    endpoint.close().await;
    match result {
        Err(Error::HostUnreachable) if !reached.load(Ordering::Relaxed) => {
            let server = invite.relay.url().host_str().unwrap_or_default();
            Err(Error::RelayUnreachable(server.to_owned()))
        }
        result => result,
    }
}

async fn ask(conn: &Connection, secret: &Secret) -> Option<u8> {
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    send.write_all(&secret.0).await.ok()?;
    send.finish().ok()?;
    recv.read_to_end(1).await.ok()?.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite() -> Invite {
        let mut relay = Relay::new("https://relay.example.org").unwrap();
        relay.token = Some("token".to_owned());
        relay.set_name(Some("Firma".to_owned())).unwrap();
        Invite {
            name: "Herní počítač".to_owned(),
            host: SecretKey::generate().public(),
            relay,
            secret: Secret::generate(),
        }
    }

    #[test]
    fn link_survives_copying() {
        let invite = invite();
        let link = invite.to_string();
        assert!(link.parse::<Invite>().unwrap() == invite);
        let (start, end) = link.split_at(60);
        assert!(format!(" {start}\r\n{end}\n").parse::<Invite>().unwrap() == invite);
    }

    #[test]
    fn sandbox_key_belongs_to_one_link() {
        let (first, second) = (invite(), invite());
        let copy: Invite = first.to_string().parse().unwrap();
        assert_eq!(first.device_key().public(), copy.device_key().public());
        assert_ne!(first.device_key().public(), second.device_key().public());
    }

    #[test]
    fn damaged_links_are_refused() {
        let link = invite().to_string();
        for broken in
            ["", "https://example.org", &link[..link.len() - 5], &link.replace("#1.", "#2.")]
        {
            assert!(matches!(broken.parse::<Invite>(), Err(Error::Invite(_))), "{broken}");
        }
    }

    #[test]
    fn names_cannot_control_the_terminal() {
        assert!(check_name("Petrův notebook").is_ok());
        for name in ["", " ", " a", "a\nb", "\u{1b}[2J", "a\u{202e}b", &"x".repeat(65)] {
            assert!(check_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn invisible_characters_cannot_imitate_another_name() {
        let error = check_name("To\u{200b}m").unwrap_err().to_string();
        assert!(error.contains(r#""To\u{200b}m""#), "{error}");
        for c in [
            '\u{ad}',
            '\u{61c}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{200e}',
            '\u{2060}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{e0041}',
        ] {
            for name in [format!("To{c}m"), format!("Tom{c}"), format!("{c}Tom")] {
                assert!(check_name(&name).is_err(), "{name:?}");
            }
        }
        // Obrázky složené z více znaků a perské slovo se spojkou v názvu být smí.
        for name in
            ["❤\u{fe0f} Tom", "👨\u{200d}👩\u{200d}👧", "می\u{200c}خواهم", "Žižkův počítač", "東京"]
        {
            assert!(check_name(name).is_ok(), "{name:?}");
        }
    }

    #[test]
    fn secret_stays_out_of_debug_output() {
        let invite = invite();
        let debug = format!("{invite:?}");
        assert!(!debug.contains("token") && !debug.contains("secret"), "{debug}");
    }
}
