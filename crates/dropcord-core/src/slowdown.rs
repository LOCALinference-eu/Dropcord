//! Co říct uživateli, když relay zpomaluje jeho nebo druhou stranu.

use std::{collections::BTreeMap, fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    Allowance, HostSettings, Live, Relay, Result, Route, Slowed, file::JsonFile, limits::seconds,
};

/// Nejčastěji jednou za den. Omezení může během dne několikrát skončit a zase začít.
const REPEAT: u64 = 24 * 60 * 60;

/// Jedno omezení, které se právě uplatňuje.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Slowdown {
    /// Název serveru.
    pub relay: String,
    /// Čí připojení je zpomalené, když ne tohoto počítače.
    pub who: Option<String>,
    pub cause: Slowed,
}

impl Slowdown {
    /// Omezení na straně poskytovatele: jeho vlastní a zařízení, která to o sobě hlásí.
    pub fn of_host(settings: &HostSettings, live: &Live) -> Vec<Self> {
        let relayed =
            |(id, _): &(&iroh::EndpointId, _)| live.connected.get(*id) == Some(&Route::Relay);
        let devices: Vec<_> = settings.devices.iter().filter(relayed).collect();
        let own = live.slowed.filter(|_| !devices.is_empty()).map(|cause| (None, cause));
        let theirs = devices.into_iter().filter_map(|(id, device)| {
            Some((Some(device.name.as_str()), live.slowed_devices.get(id).copied()?))
        });
        Self::list(&settings.relay, own.into_iter().chain(theirs))
    }

    /// Omezení na straně klienta. `own` je vlastní údaj, limity posílá poskytovatel.
    pub fn of_client(
        provider: &str,
        relay: &Relay,
        own: Option<Slowed>,
        allowance: Option<&Allowance>,
    ) -> Vec<Self> {
        let own = own.or(allowance.and_then(|allowance| allowance.device_slowed));
        let theirs = allowance.and_then(|allowance| allowance.provider_slowed);
        let both = [own.map(|cause| (None, cause)), theirs.map(|cause| (Some(provider), cause))];
        Self::list(relay, both.into_iter().flatten())
    }

    /// Měsíční strop zpomaluje všechny, komu z nich konkrétně už pak nic neříká.
    fn list<'a>(
        relay: &Relay,
        found: impl Iterator<Item = (Option<&'a str>, Slowed)>,
    ) -> Vec<Self> {
        let new = |(who, cause): (Option<&str>, Slowed)| Self {
            relay: relay.short_name(),
            who: who.map(ToOwned::to_owned),
            cause,
        };
        let found: Vec<_> = found.collect();
        match found.iter().any(|(_, cause)| *cause == Slowed::Server) {
            true => vec![new((None, Slowed::Server))],
            false => found.into_iter().map(new).collect(),
        }
    }
}

impl fmt::Display for Slowdown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { relay, who, cause } = self;
        match (cause, who) {
            (Slowed::Server, _) => write!(
                f,
                "The relay server {relay} used up its data for this month, so it is slow for \
                 everyone until the next one starts."
            ),
            (Slowed::Address, None) => write!(
                f,
                "The relay server {relay} slowed down your connection, because a lot of data went \
                 through it in the last 24 hours. It gets fast again by itself within a day."
            ),
            (Slowed::Address, Some(who)) => write!(
                f,
                "The relay server {relay} slowed down the connection of {who}, because a lot of \
                 data went through it in the last 24 hours. It gets fast again by itself within a \
                 day."
            ),
        }
    }
}

/// Oznámení systému a jejich vypínač. Je v `notices.json`.
#[derive(Clone)]
pub struct Notices {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    /// O čem a kdy naposledy, v sekundách od roku 1970.
    #[serde(default)]
    told: BTreeMap<String, u64>,
}

impl Default for Saved {
    fn default() -> Self {
        Self { enabled: true, told: BTreeMap::new() }
    }
}

impl Notices {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Zapnuto, dokud to uživatel nevypne. S poškozeným souborem se raději mlčí.
    pub fn enabled(&self) -> bool {
        self.file().load().is_ok_and(|saved| saved.unwrap_or_default().enabled)
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<()> {
        self.file().update(|saved| {
            saved.get_or_insert_default().enabled = enabled;
            Ok(())
        })
    }

    /// Má se teď oznámit? O tomtéž nejvýš jednou za den, i po novém spuštění programu.
    pub fn is_due(&self, about: &str) -> bool {
        let now = seconds();
        let due = |saved: &Saved| {
            let told = saved.told.get(about);
            saved.enabled && told.is_none_or(|told| now.abs_diff(*told) >= REPEAT)
        };
        if !self.file().load().is_ok_and(|saved| due(&saved.unwrap_or_default())) {
            return false;
        }
        let noted = self.file().update(|saved| {
            let saved = saved.get_or_insert_default();
            let is_due = due(saved);
            if is_due {
                saved.told.retain(|_, told| now.abs_diff(*told) < REPEAT);
                saved.told.insert(about.to_owned(), now);
            }
            Ok(is_due)
        });
        noted.unwrap_or(false)
    }

    fn file(&self) -> JsonFile<Saved> {
        JsonFile::new(self.dir.join("notices.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Device, Models, Policy, SecretKey};

    #[test]
    fn monthly_cap_replaces_the_rest_and_direct_devices_are_left_out() {
        let relay = Relay::new("https://relay.example.org").unwrap();
        let mut settings = HostSettings::new("a".into(), relay, "127.0.0.1:1".parse().unwrap());
        let ids: Vec<_> = (0..3).map(|_| SecretKey::generate().public()).collect();
        for (id, name) in ids.iter().zip(["relayed", "direct", "offline"]) {
            let device = Device { name: name.into(), policy: Policy::new(Models::All) };
            settings.devices.insert(*id, device);
        }
        let mut live = Live {
            connected: [(ids[0], Route::Relay), (ids[1], Route::Direct)].into(),
            slowed_devices: ids.iter().map(|id| (*id, Slowed::Address)).collect(),
            ..Live::default()
        };
        let who = |live: &Live| -> Vec<_> {
            Slowdown::of_host(&settings, live).into_iter().map(|s| (s.who, s.cause)).collect()
        };
        assert_eq!(who(&live), [(Some("relayed".to_owned()), Slowed::Address)]);
        live.slowed = Some(Slowed::Server);
        assert_eq!(who(&live), [(None, Slowed::Server)]);
        // Bez zařízení připojeného přes relay omezení nikomu nevadí.
        live.connected.remove(&ids[0]);
        assert_eq!(who(&live), []);
    }

    #[test]
    fn client_learns_whose_connection_is_slow() {
        let relay = Relay::new("https://relay.example.org").unwrap();
        let allowance = |provider_slowed, device_slowed| Allowance {
            provider_slowed,
            device_slowed,
            ..Allowance::default()
        };
        let who = |own, allowance: Option<Allowance>| -> Vec<_> {
            let found = Slowdown::of_client("Jana", &relay, own, allowance.as_ref());
            found.into_iter().map(|slowdown| slowdown.who).collect()
        };
        let slow = Some(Slowed::Address);
        assert_eq!(who(None, None), []);
        assert_eq!(who(slow, None), [None]);
        assert_eq!(who(None, Some(allowance(None, slow))), [None]);
        assert_eq!(who(slow, Some(allowance(slow, slow))), [None, Some("Jana".to_owned())]);
    }

    #[test]
    fn same_thing_is_told_once_a_day_and_never_when_off() {
        let dir = tempfile::tempdir().unwrap();
        let notices = Notices::new(dir.path());
        assert!(notices.enabled());
        assert!(notices.is_due("a"));
        assert!(!Notices::new(dir.path()).is_due("a"));
        assert!(notices.is_due("b"));

        let path = dir.path().join("notices.json");
        let told = seconds() - REPEAT;
        std::fs::write(&path, format!(r#"{{"enabled": true, "told": {{"a": {told}}}}}"#)).unwrap();
        assert!(notices.is_due("a"));

        notices.set_enabled(false).unwrap();
        assert!(!notices.enabled() && !notices.is_due("c"));
        std::fs::write(&path, "{").unwrap();
        assert!(!notices.is_due("c"));
    }
}
