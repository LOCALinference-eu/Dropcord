//! Uložené nastavení hostitele a hostitel, který podle něj běží.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::File,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use iroh::{EndpointId, RelayUrl};
use serde::{Deserialize, Serialize};
use tokio::{task::JoinHandle, time::interval};

use crate::{
    Engine, Error, History, Host, HostConfig, HostStatus, Invite, NetworkOptions, Pause, Policy,
    Relay, RelayState, Result, Route, Schedule, Slowed, Usage, end_text,
    file::{JsonFile, create_private_dir, open_private},
    host::{Shared, Stored, replace},
    load_or_create_key,
    pairing::{Secret, check_name, fingerprint},
    pause::on_battery,
    switch::Switching,
};

/// Jak rychle běžící hostitel převezme změnu souboru.
const SYNC_INTERVAL: Duration = Duration::from_secs(1);
/// Jak dlouho je vidět pozvánka, kterou nikdo nestihl použít, v sekundách.
const SHOW_EXPIRED: u64 = 7 * 24 * 60 * 60;
/// Jak dlouho se nejvýš čeká na předchozím relayi, v sekundách.
const KEEP_OLD_RELAY: u64 = 90 * 24 * 60 * 60;

/// Nastavení hostitele, jak je uložené v `host.json`. Neznámé položky jsou chyba, aby se
/// překlep v názvu limitu neprojevil jako chybějící limit.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostSettings {
    /// Název, který uvidí spárovaná zařízení.
    pub name: String,
    pub relay: Relay,
    /// Předchozí relaye, dokud na nich čeká někdo, kdo se o novém ještě nedozvěděl. Bez nich se
    /// neukládá, aby soubor přečetla i starší verze.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub old_relays: Vec<OldRelay>,
    /// Nepoužívat přímé spojení, takže zařízení neuvidí IP adresu hostitele.
    #[serde(default)]
    pub relay_only: bool,
    pub engine: SocketAddr,
    #[serde(default)]
    pub engine_key: Option<String>,
    /// Kolik požadavků engine počítá současně.
    pub parallel: usize,
    /// Model vybraný ručně, viz [`Engine::model`].
    #[serde(default)]
    pub model: Option<String>,
    /// Právě probíhající výměna modelu. Jindy se neukládá, aby soubor přečetla i starší verze.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switching: Option<Switching>,
    /// Ruční pozastavení, viz [`HostSettings::pause`].
    #[serde(default)]
    pub pause: Option<Pause>,
    /// Sdílet i při běhu na baterii.
    #[serde(default)]
    pub share_on_battery: bool,
    /// Dokud poskytovatel model používá sám, ostatní počkají. Vypnuté se neukládá, aby soubor
    /// přečetla i starší verze.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owner_first: bool,
    /// Kdy se smí sdílet. Bez omezení se neukládá, aby soubor přečetla i starší verze.
    #[serde(default, skip_serializing_if = "Schedule::is_any_time")]
    pub schedule: Schedule,
    #[serde(default)]
    pub devices: BTreeMap<EndpointId, Device>,
    #[serde(default)]
    pub invites: Vec<PendingInvite>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub name: String,
    pub policy: Policy,
}

/// Vydaná a dosud nepoužitá pozvánka, platná nebo nedávno prošlá.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingInvite {
    pub device: Device,
    /// Konec platnosti v sekundách od roku 1970.
    pub expires: u64,
    secret_sha256: String,
}

/// Předchozí relay. Hostitel je dostupný i přes něj, dokud se všichni nepřesunou.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OldRelay {
    pub relay: Relay,
    /// Kdy se s ním přestane počítat v každém případě, v sekundách od roku 1970.
    pub until: u64,
    /// Zařízení, která se přes nový relay ještě neozvala.
    pub devices: BTreeSet<EndpointId>,
    /// Otisky nepoužitých pozvánek, ve kterých je ještě tento relay.
    links: BTreeSet<String>,
}

/// Kdo ještě chodí přes předchozí relay, pro uživatele.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Moving {
    /// Název předchozího relaye a nového.
    pub from: String,
    pub to: String,
    pub devices: Vec<String>,
    pub unused_links: usize,
    /// Kdy se na ně přestane čekat, v sekundách od roku 1970.
    pub until: u64,
}

impl fmt::Display for Moving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { from, to, devices, unused_links, until } = self;
        let links = match unused_links {
            0 => None,
            1 => Some("1 unused invite link".to_owned()),
            links => Some(format!("{links} unused invite links")),
        };
        let who = devices.iter().cloned().chain(links).collect::<Vec<_>>().join(", ");
        write!(
            f,
            "Still on the previous relay server {from}: {who}. Each moves to {to} by itself the \
             next time it connects. Until then {from} has to keep running, {} at the latest.",
            end_text(*until)
        )
    }
}

/// Co běžící hostitel hlásí ostatním programům, například příkazu `status`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    pub relay: RelayState,
    /// Právě připojená zařízení.
    pub connected: BTreeMap<EndpointId, Route>,
    /// Zda relay zpomaluje tento počítač a která zařízení to hlásí o sobě.
    #[serde(default)]
    pub slowed: Option<Slowed>,
    #[serde(default)]
    pub slowed_devices: BTreeMap<EndpointId, Slowed>,
    /// Proč neplatí poslední změna nastavení.
    pub problem: Option<String>,
}

impl From<&HostStatus> for Live {
    fn from(status: &HostStatus) -> Self {
        let devices = || status.devices.iter();
        Self {
            relay: status.relay.clone(),
            connected: devices().filter_map(|(id, d)| Some((*id, d.route?))).collect(),
            slowed: status.slowed,
            slowed_devices: devices().filter_map(|(id, d)| Some((*id, d.slowed?))).collect(),
            problem: status.problem.clone(),
        }
    }
}

impl HostSettings {
    pub fn new(name: String, relay: Relay, engine: SocketAddr) -> Self {
        Self {
            name,
            relay,
            old_relays: Vec::new(),
            relay_only: false,
            engine,
            engine_key: None,
            parallel: 4,
            model: None,
            switching: None,
            pause: None,
            share_on_battery: false,
            owner_first: false,
            schedule: Schedule::default(),
            devices: BTreeMap::new(),
            invites: Vec::new(),
        }
    }

    pub fn engine(&self) -> Engine {
        Engine {
            addr: self.engine,
            api_key: self.engine_key.clone(),
            parallel: self.parallel,
            model: self.model.clone(),
        }
    }

    /// Model, na který se právě přechází.
    pub fn switching_to(&self) -> Option<&str> {
        let switching = self.switching.as_ref().filter(|switching| switching.until > now());
        switching.map(|switching| switching.model.as_str())
    }

    /// Změní relay. Kdo zná jen ten dosavadní, najde hostitele ještě nějakou dobu i tam a nový
    /// se dozví sám.
    pub fn change_relay(&mut self, relay: Relay) {
        let old = std::mem::replace(&mut self.relay, relay);
        if old.url() != self.relay.url() {
            // Každý se hledá jen tam, kde se naposledy ohlásil.
            let elsewhere =
                |id: &EndpointId| self.old_relays.iter().any(|o| o.devices.contains(id));
            let devices = self.devices.keys().filter(|id| !elsewhere(id)).copied().collect();
            let sent = |link: &String| self.old_relays.iter().any(|old| old.links.contains(link));
            let links = self.waiting_invites().map(|invite| &invite.secret_sha256);
            let links = links.filter(|link| !sent(link)).cloned().collect();
            let until = now() + KEEP_OLD_RELAY;
            self.old_relays.push(OldRelay { relay: old, until, devices, links });
        }
        // Návrat k předchozímu: kdo na něm čekal, je zase na místě.
        self.old_relays.retain(|known| known.relay.url() != self.relay.url());
        self.tidy_old_relays();
    }

    /// Změní engine. Klíč dosavadního enginu se novému neposílá a ručně vybraný model u něj být
    /// nemusí.
    pub fn change_engine(&mut self, engine: SocketAddr) {
        if engine != self.engine {
            self.engine = engine;
            self.engine_key = None;
            self.model = None;
        }
    }

    /// Na koho se ještě čeká na předchozích relayích.
    pub fn moving(&self) -> Vec<Moving> {
        let mut settings = self.clone();
        settings.tidy_old_relays();
        let name = |id: &EndpointId| Some(self.devices.get(id)?.name.clone());
        let old = settings.old_relays.iter();
        let moving = old.map(|old| Moving {
            from: old.relay.short_name(),
            to: self.relay.short_name(),
            devices: old.devices.iter().filter_map(name).collect(),
            unused_links: old.links.len(),
            until: old.until,
        });
        moving.collect()
    }

    /// Vynechá předchozí relaye, na kterých už není na koho čekat.
    fn tidy_old_relays(&mut self) {
        let now = now();
        let waiting = |invites: &[PendingInvite], link: &String| {
            invites.iter().any(|i| i.secret_sha256 == *link && i.expires > now)
        };
        for old in &mut self.old_relays {
            old.devices.retain(|id| self.devices.contains_key(id));
            old.links.retain(|link| waiting(&self.invites, link));
        }
        let needed = |old: &OldRelay| !old.devices.is_empty() || !old.links.is_empty();
        self.old_relays.retain(|old| old.until > now && needed(old));
    }

    pub fn device_mut(&mut self, name: &str) -> Result<&mut Device> {
        let device = self.devices.values_mut().find(|device| device.name == name);
        device.ok_or_else(|| Error::UnknownName(name.to_owned()))
    }

    /// Pozvánky, které ještě jdou použít.
    pub fn waiting_invites(&self) -> impl Iterator<Item = &PendingInvite> {
        let now = now();
        self.invites.iter().filter(move |invite| invite.expires > now)
    }

    /// Pozvánky, které nikdo včas nepoužil. Po týdnu zmizí.
    pub fn expired_invites(&self) -> impl Iterator<Item = &PendingInvite> {
        let now = now();
        let recent = move |expires| expires <= now && now - expires < SHOW_EXPIRED;
        self.invites.iter().filter(move |invite| recent(invite.expires))
    }

    /// Odebere zařízení, nebo zruší jeho dosud nepoužitou pozvánku.
    pub fn remove_device(&mut self, name: &str) -> Result<()> {
        let before = self.devices.len() + self.invites.len();
        self.devices.retain(|_, device| device.name != name);
        self.invites.retain(|invite| invite.device.name != name);
        match self.devices.len() + self.invites.len() == before {
            true => Err(Error::UnknownName(name.to_owned())),
            false => Ok(()),
        }
    }
}

/// Složka s nastavením hostitele. Smí ji používat víc programů najednou.
#[derive(Clone)]
pub struct HostStore {
    dir: PathBuf,
}

impl HostStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `None`, když hostitel ještě není nastavený.
    pub fn load(&self) -> Result<Option<HostSettings>> {
        self.settings().load()
    }

    /// Změní nastavení. Zařízení, pozvánky, limity, vybraný model a pozastavení běžící
    /// hostitel převezme do sekundy, ostatní změny platí po jeho novém spuštění.
    pub fn update<R>(&self, change: impl FnOnce(&mut HostSettings) -> Result<R>) -> Result<R> {
        self.update_or_create(|settings| change(settings.as_mut().ok_or(Error::NotConfigured)?))
    }

    /// Jako [`Self::update`], ale nastavení může i vytvořit.
    pub fn update_or_create<R>(
        &self,
        change: impl FnOnce(&mut Option<HostSettings>) -> Result<R>,
    ) -> Result<R> {
        self.settings().update(|settings| {
            let before = settings.as_ref().map(|settings| settings.name.clone());
            let result = change(settings)?;
            if let Some(settings) = settings {
                // Dříve uložený název, který by dnes neprošel, nesmí bránit jiným změnám.
                if before.as_ref() != Some(&settings.name) {
                    check_name(&settings.name)?;
                }
                settings.relay.check()?;
                let now = now();
                settings.invites.retain(|invite| invite.expires + SHOW_EXPIRED > now);
                // Prošlá se nesmí dát použít, ani kdyby se hodiny vrátily.
                for invite in settings.invites.iter_mut().filter(|invite| invite.expires <= now) {
                    invite.secret_sha256.clear();
                }
                settings.tidy_old_relays();
            }
            Ok(result)
        })
    }

    /// Vydá jednorázovou pozvánku pro nové zařízení.
    pub fn invite(&self, device: Device, validity: Duration) -> Result<Invite> {
        check_name(&device.name)?;
        let host = load_or_create_key(&self.dir.join("host.key"))?.public();
        self.update(|settings| {
            let waiting = settings.waiting_invites().map(|invite| &invite.device);
            let mut names = waiting.chain(settings.devices.values()).map(|device| &device.name);
            let taken = names.any(|name| *name == device.name);
            drop(names);
            if taken {
                return Err(Error::NameTaken(device.name));
            }
            // Zbýt mohla jen prošlá, nová ji nahradí.
            settings.invites.retain(|invite| invite.device.name != device.name);
            let secret = Secret::generate();
            settings.invites.push(PendingInvite {
                device,
                expires: now() + validity.as_secs(),
                secret_sha256: fingerprint(&secret.0),
            });
            Ok(Invite { name: settings.name.clone(), host, relay: settings.relay.clone(), secret })
        })
    }

    /// Vymění platnou pozvánku za povolené zařízení. Vrátí `false`, když pozvánka neplatí.
    pub(crate) fn redeem(&self, secret: &[u8], id: EndpointId) -> Result<bool> {
        let fingerprint = fingerprint(secret);
        let find = |settings: &HostSettings| {
            let now = now();
            settings
                .invites
                .iter()
                .position(|invite| invite.secret_sha256 == fingerprint && invite.expires > now)
        };
        // Neplatný pokus může poslat kdokoli, a nesmí proto způsobit zápis na disk.
        let settings = self.load()?;
        if settings.as_ref().and_then(find).is_none() {
            // Zařízení se může ptát znovu: sandbox po každém spuštění, ostatní po ztracené
            // odpovědi. Povolené už je, takže tím nic nezíská.
            return Ok(settings.is_some_and(|settings| settings.devices.contains_key(&id)));
        }
        self.update(|settings| {
            let Some(found) = find(settings) else { return Ok(false) };
            let invite = settings.invites.remove(found);
            // Zařízení si uložilo relay z odkazu, takže se na něj čeká tam.
            for old in &mut settings.old_relays {
                if old.links.remove(&invite.secret_sha256) {
                    old.devices.insert(id);
                }
            }
            settings.devices.insert(id, invite.device);
            Ok(true)
        })
    }

    /// Zapíše, že zařízení přišlo přes `relay`. Platí to jen pro ten, který je teď nastavený:
    /// příkaz `setup` ho mohl změnit a hostitel přitom ještě běží na předchozím.
    pub(crate) fn note_moved(&self, id: EndpointId, relay: &RelayUrl) -> Result<()> {
        let waits = |settings: &HostSettings| {
            settings.relay.url() == relay
                && settings.old_relays.iter().any(|old| old.devices.contains(&id))
        };
        if !self.load()?.as_ref().is_some_and(waits) {
            return Ok(());
        }
        self.update(|settings| {
            if waits(settings) {
                settings.old_relays.iter_mut().for_each(|old| {
                    old.devices.remove(&id);
                });
            }
            Ok(())
        })
    }

    /// Dnešní spotřeba zařízení. U běžícího hostitele je nejvýš sekundu stará.
    pub fn usage(&self) -> Result<BTreeMap<EndpointId, Usage>> {
        Ok(self.history()?.today())
    }

    /// Kolik které zařízení čerpalo kterého modelu za posledních 90 dní.
    pub fn history(&self) -> Result<History> {
        Ok(self.history_file().load()?.unwrap_or_default())
    }

    pub fn is_running(&self) -> bool {
        matches!(self.claim(), Err(Error::AlreadyRunning))
    }

    /// Stav běžícího hostitele, nejvýš asi sekundu starý. `None`, když žádný neběží.
    pub fn live(&self) -> Result<Option<Live>> {
        match self.is_running() {
            true => Ok(Some(self.live_file().load()?.unwrap_or_default())),
            false => Ok(None),
        }
    }

    /// Spustí hostitele podle uloženého nastavení. V jedné složce smí běžet jen jeden.
    pub async fn start(&self, options: NetworkOptions) -> Result<StoredHost> {
        let settings = self.load()?.ok_or(Error::NotConfigured)?;
        settings.relay.check()?;
        let claim = self.claim_patiently().await?;
        // Stav po předchozím běhu už neplatí.
        let _ = std::fs::remove_file(self.dir.join("status.json"));
        let mut previous = settings.clone();
        previous.tidy_old_relays();
        // Pevná místní adresa jde použít jen jednou, a tu má hlavní spojení.
        let relay_only = settings.relay_only || options.bind.is_some();
        let old = previous.old_relays.iter().map(|old| options.network(&old.relay, relay_only));
        let stored = Stored {
            store: self.clone(),
            history: self.history()?,
            relay: settings.relay.clone(),
            old: old.collect(),
        };
        let config = HostConfig {
            key: load_or_create_key(&self.dir.join("host.key"))?,
            network: options.network(&settings.relay, settings.relay_only),
            engine: settings.engine(),
            devices: policies(settings),
        };
        let host = Host::start_stored(config, stored).await?;
        let shared = host.shared.clone();
        let status = host.status();
        let store = self.clone();
        let keeper = tokio::spawn(async move {
            let mut ticks = interval(SYNC_INTERVAL);
            let mut saved = shared.history();
            let mut told = None;
            loop {
                ticks.tick().await;
                shared.sync();
                let history = shared.history();
                if history != saved && store.save_history(&history).is_ok() {
                    saved = history;
                }
                let live = Some(Live::from(&*status.borrow()));
                if live != told && store.save_live(&live).is_ok() {
                    told = live;
                }
            }
        });
        Ok(StoredHost { host, store: self.clone(), keeper, _claim: claim })
    }

    /// Zjištění, zda hostitel běží, drží zámek jen okamžik. Kvůli němu se spuštění nevzdá.
    async fn claim_patiently(&self) -> Result<File> {
        for _ in 0..10 {
            match self.claim() {
                Err(Error::AlreadyRunning) => tokio::time::sleep(Duration::from_millis(30)).await,
                result => return result,
            }
        }
        self.claim()
    }

    /// Zámek platí, dokud je soubor otevřený, takže ho uvolní i pád programu.
    fn claim(&self) -> Result<File> {
        let path = self.dir.join("host.running");
        let error = |err: &dyn std::fmt::Display| Error::Settings {
            path: path.clone(),
            reason: err.to_string(),
        };
        create_private_dir(&self.dir).map_err(|err| error(&err))?;
        let file = open_private(&path).map_err(|err| error(&err))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => Err(Error::AlreadyRunning),
            Err(std::fs::TryLockError::Error(err)) => Err(error(&err)),
        }
    }

    fn save_history(&self, history: &History) -> Result<()> {
        self.history_file().update(|saved| {
            *saved = Some(history.clone());
            Ok(())
        })
    }

    fn save_live(&self, live: &Option<Live>) -> Result<()> {
        self.live_file().update(|saved| {
            saved.clone_from(live);
            Ok(())
        })
    }

    fn live_file(&self) -> JsonFile<Live> {
        JsonFile::new(self.dir.join("status.json"))
    }

    fn settings(&self) -> JsonFile<HostSettings> {
        JsonFile::new(self.dir.join("host.json"))
    }

    fn history_file(&self) -> JsonFile<History> {
        JsonFile::new(self.dir.join("shared.json"))
    }
}

/// Hostitel běžící podle uloženého nastavení.
pub struct StoredHost {
    host: Host,
    store: HostStore,
    keeper: JoinHandle<()>,
    _claim: File,
}

impl StoredHost {
    pub fn id(&self) -> EndpointId {
        self.host.id()
    }

    pub fn status(&self) -> tokio::sync::watch::Receiver<HostStatus> {
        self.host.status()
    }

    /// Viz [`Host::finish`].
    pub fn finish(&self, longest: Duration) -> impl Future<Output = ()> + use<> {
        self.host.finish(longest)
    }

    pub fn reopen(&self) {
        self.host.reopen();
    }

    /// Viz [`Host::quiet`].
    pub fn quiet(&self) -> Duration {
        self.host.quiet()
    }

    pub async fn shutdown(self) -> Result<()> {
        self.keeper.abort();
        let shared = self.host.shared.clone();
        self.host.shutdown().await;
        self.store.save_history(&shared.history())
    }
}

impl Shared {
    /// Převezme uložená zařízení a limity. Zámek drží i čtení souboru, takže starší obsah
    /// nemůže přepsat novější.
    pub(crate) fn sync(&self) {
        let Some(store) = &self.store else { return };
        let _order = self.syncing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let problem = match store.load() {
            Ok(Some(mut settings)) => {
                settings.tidy_old_relays();
                let waiting = settings.old_relays.iter().map(|old| old.relay.url().clone());
                let waiting = waiting.collect();
                self.waiting.send_if_modified(|known| replace(known, waiting));
                self.choose_model(settings.model.clone());
                self.set_switching(settings.switching_to().is_some());
                self.set_owner_first(settings.owner_first);
                self.set_paused(settings.paused(on_battery()));
                self.set_devices(policies(settings));
                None
            }
            Ok(None) => Some(Error::NotConfigured.to_string()),
            Err(err) => Some(err.to_string()),
        };
        self.report_problem(problem);
    }

    /// Uplatní pozvánku a hned povolí zařízení.
    pub(crate) async fn redeem(self: Arc<Self>, secret: Vec<u8>, id: EndpointId) -> Result<bool> {
        let task = tokio::task::spawn_blocking(move || {
            let Some(store) = &self.store else { return Ok(false) };
            let accepted = store.redeem(&secret, id)?;
            if accepted {
                self.sync();
            }
            Ok(accepted)
        });
        task.await.unwrap_or(Err(Error::PairingFailed))
    }
}

fn policies(settings: HostSettings) -> BTreeMap<EndpointId, Policy> {
    settings.devices.into_iter().map(|(id, device)| (id, device.policy)).collect()
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Výchozí název. Nepoužitelný název počítače, například prázdný, nahradí obecný.
pub fn computer_name() -> String {
    let name = ["COMPUTERNAME", "HOSTNAME"].iter().find_map(|name| std::env::var(name).ok());
    // V Linuxu a macOS proměnnou nastavuje jen shell a programům ji nepředává.
    let name = name.or_else(system_name).unwrap_or_default();
    let name = name.trim();
    if name.is_empty() { "My computer" } else { name }.to_owned()
}

fn system_name() -> Option<String> {
    if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("/usr/sbin/scutil");
        return String::from_utf8(command.args(["--get", "ComputerName"]).output().ok()?.stdout)
            .ok();
    }
    std::fs::read_to_string("/etc/hostname").ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Models, SecretKey};

    const MINUTE: Duration = Duration::from_secs(60);

    fn store() -> (tempfile::TempDir, HostStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = HostStore::new(dir.path());
        let relay = Relay::new("https://relay.example.org").unwrap();
        let settings = HostSettings::new("host".into(), relay, "127.0.0.1:1".parse().unwrap());
        store.update_or_create(|saved| Ok(saved.insert(settings).parallel)).unwrap();
        (dir, store)
    }

    fn device(name: &str) -> Device {
        Device { name: name.to_owned(), policy: Policy::new(Models::All) }
    }

    fn id() -> EndpointId {
        SecretKey::generate().public()
    }

    #[test]
    fn invite_works_once() {
        let (_dir, store) = store();
        let invite = store.invite(device("petr"), MINUTE).unwrap();
        let first = id();
        assert!(!store.redeem(&[0; 16], first).unwrap());
        assert!(store.redeem(&invite.secret.0, first).unwrap());
        assert!(!store.redeem(&invite.secret.0, id()).unwrap());
        let settings = store.load().unwrap().unwrap();
        assert_eq!(settings.devices.into_iter().collect::<Vec<_>>(), [(first, device("petr"))]);
        assert!(settings.invites.is_empty());
    }

    #[test]
    fn expired_and_cancelled_invites_are_refused() {
        let (_dir, store) = store();
        let expired = store.invite(device("petr"), Duration::ZERO).unwrap();
        assert!(!store.redeem(&expired.secret.0, id()).unwrap());
        let cancelled = store.invite(device("petr"), MINUTE).unwrap();
        store.update(|settings| settings.remove_device("petr")).unwrap();
        assert!(!store.redeem(&cancelled.secret.0, id()).unwrap());
    }

    #[test]
    fn expired_invite_is_shown_for_a_week_and_frees_its_name() {
        let (_dir, store) = store();
        let names = |invites: &mut dyn Iterator<Item = &PendingInvite>| -> Vec<_> {
            invites.map(|invite| invite.device.name.clone()).collect()
        };
        let shown = || {
            let settings = store.load().unwrap().unwrap();
            (names(&mut settings.waiting_invites()), names(&mut settings.expired_invites()))
        };
        let move_end = |expires| {
            let change = |settings: &mut HostSettings| {
                settings.invites[0].expires = expires;
                Ok(())
            };
            store.update(change).unwrap();
        };
        let expired = store.invite(device("petr"), Duration::ZERO).unwrap();
        assert_eq!(shown(), (vec![], vec!["petr".to_owned()]));

        // Ani hodiny vrácené zpět prošlou pozvánku neoživí.
        store.update(|_| Ok(())).unwrap();
        move_end(now() + 60);
        assert!(!store.redeem(&expired.secret.0, id()).unwrap());
        move_end(now());

        let new = store.invite(device("petr"), MINUTE).unwrap();
        assert_eq!(shown(), (vec!["petr".to_owned()], vec![]));
        assert!(!store.redeem(&expired.secret.0, id()).unwrap());
        assert!(store.redeem(&new.secret.0, id()).unwrap());

        store.invite(device("jana"), Duration::ZERO).unwrap();
        move_end(now() - SHOW_EXPIRED);
        assert_eq!(shown(), (vec![], vec![]));
        store.update(|_| Ok(())).unwrap();
        assert!(store.load().unwrap().unwrap().invites.is_empty());
    }

    #[test]
    fn key_of_the_previous_engine_is_forgotten() {
        let (_dir, store) = store();
        let mut settings = store.load().unwrap().unwrap();
        let engine = settings.engine;
        settings.engine_key = Some("tajný".to_owned());
        settings.model = Some("model".to_owned());
        settings.change_engine(engine);
        assert!(settings.engine_key.is_some() && settings.model.is_some());
        settings.change_engine("127.0.0.1:2".parse().unwrap());
        assert_eq!((settings.engine_key, settings.model), (None, None));
    }

    #[test]
    fn old_relay_is_kept_until_everyone_moves() {
        let (_dir, store) = store();
        let change = |url: &str| {
            let relay = Relay::new(url).unwrap();
            store
                .update(|settings| {
                    settings.change_relay(relay);
                    Ok(())
                })
                .unwrap();
        };
        let waiting = || -> Vec<_> {
            let old = store.load().unwrap().unwrap().old_relays.into_iter();
            let host = |old: &OldRelay| old.relay.url().host_str().unwrap().to_owned();
            old.map(|old| (host(&old), old.devices.len(), old.links.len())).collect()
        };
        let url = |name: &str| format!("https://{name}.example.org");
        let at = |name: &str, devices, links| (format!("{name}.example.org"), devices, links);
        let moved = |id, name: &str| store.note_moved(id, &url(name).parse().unwrap()).unwrap();

        // Kdo nikoho nemá, na nikoho nečeká.
        change(&url("a"));
        assert_eq!(waiting(), []);

        let (first, second) = (id(), id());
        let add = |name, id| {
            let invite = store.invite(device(name), MINUTE).unwrap();
            assert!(store.redeem(&invite.secret.0, id).unwrap());
        };
        add("first", first);
        let link = store.invite(device("second"), MINUTE).unwrap();
        change(&url("b"));
        assert_eq!(waiting(), [at("a", 1, 1)]);
        // Odkaz vede na starý relay, zařízení z něj ho má tedy uložený.
        assert!(store.redeem(&link.secret.0, second).unwrap());
        assert_eq!(waiting(), [at("a", 2, 0)]);
        moved(first, "b");
        assert_eq!(waiting(), [at("a", 1, 0)]);

        let moving = store.load().unwrap().unwrap().moving();
        assert_eq!(
            (&moving[0].devices[..], moving[0].unused_links),
            (&["second".to_owned()][..], 0)
        );
        assert!(
            moving[0].to_string().contains("a.example.org: second. Each moves to b.example.org")
        );

        // Další změna: první je na „b“, druhé ještě pořád na „a“.
        change(&url("c"));
        assert_eq!(waiting(), [at("a", 1, 0), at("b", 1, 0)]);
        // Hostitel, který ještě běží na „b“, o přechodu na „c“ nic neví.
        moved(first, "b");
        assert_eq!(waiting().len(), 2);
        // Návrat: kdo čekal na „b“, je na místě.
        change(&url("b"));
        assert_eq!(waiting(), [at("a", 1, 0),]);
        store.update(|settings| settings.remove_device("second")).unwrap();
        assert_eq!(waiting(), []);
    }

    #[test]
    fn old_relay_is_given_up_after_a_while() {
        let (_dir, store) = store();
        let invite = store.invite(device("petr"), MINUTE).unwrap();
        store.redeem(&invite.secret.0, id()).unwrap();
        let relay = Relay::new("https://new.example.org").unwrap();
        store
            .update(|settings| {
                settings.change_relay(relay);
                Ok(())
            })
            .unwrap();
        let expire = |settings: &mut HostSettings| {
            settings.old_relays[0].until = now();
            Ok(())
        };
        store.update(expire).unwrap();
        assert_eq!(store.load().unwrap().unwrap().old_relays, []);
    }

    #[test]
    fn strangers_cannot_cause_writes() {
        let (dir, store) = store();
        let lock = dir.path().join("host.lock");
        std::fs::remove_file(&lock).unwrap();
        assert!(!store.redeem(&[0; 16], id()).unwrap());
        assert!(!lock.exists());
    }

    #[test]
    fn names_are_unique() {
        let (_dir, store) = store();
        let invite = store.invite(device("petr"), MINUTE).unwrap();
        let taken = |store: &HostStore| {
            matches!(store.invite(device("petr"), MINUTE), Err(Error::NameTaken(_)))
        };
        assert!(taken(&store));
        store.redeem(&invite.secret.0, id()).unwrap();
        assert!(taken(&store));
    }

    #[test]
    fn saved_file_has_no_usable_secret() {
        let (dir, store) = store();
        let invite = store.invite(device("petr"), MINUTE).unwrap();
        let saved = std::fs::read_to_string(dir.path().join("host.json")).unwrap();
        assert!(!saved.contains(&data_encoding::HEXLOWER.encode(&invite.secret.0)));
        assert!(!saved.contains(&data_encoding::BASE64URL_NOPAD.encode(&invite.secret.0)));
    }

    #[test]
    fn misspelled_limit_is_an_error() {
        let (dir, store) = store();
        let invite = store.invite(device("petr"), MINUTE).unwrap();
        store.redeem(&invite.secret.0, id()).unwrap();
        let path = dir.path().join("host.json");
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, saved.replace("tokens_per_day", "token_per_day")).unwrap();
        assert!(store.load().is_err());
    }
}
