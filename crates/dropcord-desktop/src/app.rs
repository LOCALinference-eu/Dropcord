//! Jádro běžící uvnitř aplikace: hostitel, připojení k poskytovatelům a jejich společný stav.
//!
//! Zdrojem pravdy jsou uložená nastavení, stejná jako u příkazové řádky. Okno jen čte
//! [`Snapshot`] a volá příkazy, takže může kdykoli zmizet.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Mutex as StdMutex,
    time::{Duration, Instant},
};

use dropcord_core::{
    Agent, AgentSettings, Allowance, Backup, Client, ClientStatus, ClientStore, Connection, Device,
    EndpointId, Error, History, HostLink, HostSettings, HostStatus, HostStore, LastModel, Live,
    Moving, NetworkOptions, News, Notices, Offer, OfferedRelay, Paused, PendingInvite, Policy,
    Relay, RelayState, Result, Route, SWITCHING, SavedBackup, SavedHost, Schedule, ServedModel,
    Slowdown, StoredHost, Update, Updates, Usage, offered_relays, on_battery,
};
use serde::Serialize;
use tokio::sync::{Mutex, Notify, watch};

use crate::{
    startup,
    update::{self, Step},
};

/// Jak často se zkouší spustit to, co spustit nešlo, například kvůli obsazenému portu.
const RETRY: Duration = Duration::from_secs(5);
/// Jak dlouho po dotazu na novou verzi se otevření okna už znovu neptá.
const ASK_AGAIN: Duration = Duration::from_secs(5 * 60);

pub struct App {
    pub host: HostStore,
    pub clients: ClientStore,
    pub notices: Notices,
    pub updates: Updates,
    update: StdMutex<Option<Update>>,
    updating: StdMutex<Option<Step>>,
    /// Kdy se okno naposledy zeptalo na novou verzi.
    asked: StdMutex<Instant>,
    news: StdMutex<News>,
    running: Mutex<Running>,
    /// Probudí toho, kdo zveřejňuje stav.
    pub changed: Notify,
}

#[derive(Default)]
struct Running {
    host: Option<StoredHost>,
    host_error: Option<String>,
    clients: BTreeMap<String, Client>,
    client_errors: BTreeMap<String, String>,
    backup: Option<Backup>,
    backup_error: Option<String>,
}

impl Running {
    /// Spojení si po přejmenování poskytovatele nechá, i když ho přejmenovala příkazová řádka.
    /// Vrátí, zda se něco změnilo.
    fn follow_names(&mut self, hosts: &BTreeMap<String, SavedHost>) -> bool {
        let current = |client: &Client| {
            let id = Some(client.id());
            hosts.iter().find(|(_, saved)| saved.device() == id).map(|(name, _)| name.clone())
        };
        let mut changed = false;
        let clients = std::mem::take(&mut self.clients).into_iter().map(|(name, client)| {
            let new = current(&client).unwrap_or_else(|| name.clone());
            changed |= new != name;
            (new, client)
        });
        self.clients = clients.collect();
        self.client_errors.retain(|name, _| hosts.contains_key(name));
        changed
    }
}

impl Running {
    /// Jak dlouho už nikdo model nepoužil. `None`, když nic neběží.
    fn quiet(&self) -> Option<Duration> {
        let host = self.host.iter().map(StoredHost::quiet);
        host.chain(self.clients.values().map(Client::quiet)).min()
    }

    /// Některý relay už tuto verzi nepřijme, takže čekáním není co ztratit.
    fn is_outdated(&self) -> bool {
        let host = self.host.iter().map(|host| host.status().borrow().relay.clone());
        let clients = self.clients.values().map(|client| client.status().borrow().relay.clone());
        host.chain(clients).any(|relay| relay == RelayState::Outdated)
    }
}

impl App {
    pub fn new(dir: PathBuf) -> Self {
        let (host, clients, updates) =
            (HostStore::new(&dir), ClientStore::new(&dir), Updates::new(&dir));
        Self {
            host,
            clients,
            notices: Notices::new(&dir),
            updates,
            update: StdMutex::default(),
            updating: StdMutex::default(),
            // Po spuštění se ptá `follow_updates`.
            asked: StdMutex::new(Instant::now()),
            news: StdMutex::default(),
            running: Mutex::default(),
            changed: Notify::new(),
        }
    }

    /// Zjistí, co se změnilo od minula. Jen v programu, který poběží dál: druhé spuštění a
    /// `--quit` skončí hned a rozdělanou aktualizaci by si vyložily jako nepovedenou.
    pub fn begin(&self, dir: &Path) {
        // Složka po dřívější aktualizaci. Instalátor ve Windows může ještě chvíli běžet.
        let _ = std::fs::remove_dir_all(dir.join("update"));
        let news = self.updates.start(!startup::is_first_use(&self.host, &self.clients));
        *self.news.lock().expect("zámek nikdo neopustí v chybě") = news.unwrap_or_default();
    }

    /// Hlídá, jestli nevyšla nová verze. Samo neskončí.
    pub async fn follow_updates(&self) {
        self.updates.follow(|update| self.set_update(update)).await;
    }

    pub async fn check_updates(&self, enabled: bool) -> Result<()> {
        self.updates.set_enabled(enabled)?;
        self.set_update(self.updates.check().await);
        Ok(())
    }

    /// Uživatel se ptá tlačítkem, i když má pravidelnou kontrolu vypnutou.
    pub async fn check_now(&self) -> Result<Option<Update>> {
        *self.asked.lock().expect("zámek nikdo neopustí v chybě") = Instant::now();
        let update = self.updates.check_now().await?;
        self.set_update(update.clone());
        Ok(update)
    }

    /// Uživatel otevřel okno, a tak je dobré vědět o nové verzi hned. Při častém otevírání se
    /// web zbytečně neptá.
    pub async fn check_on_open(&self) {
        let recent = self.asked.lock().expect("zámek nikdo neopustí v chybě").elapsed();
        if self.updates.enabled() && recent >= ASK_AGAIN {
            // Nedostupný web nic nemění, platí poslední známý stav.
            let _ = self.check_now().await;
        }
    }

    fn set_update(&self, update: Option<Update>) {
        *self.update.lock().expect("zámek nikdo neopustí v chybě") = update;
        self.changed.notify_one();
    }

    /// Známá novější verze. Vypnutí kontroly ji zapomene, dokud se uživatel nezeptá sám.
    pub fn update(&self) -> Option<Update> {
        self.update.lock().expect("zámek nikdo neopustí v chybě").clone()
    }

    /// Verze, kterou si má aplikace nainstalovat sama, až bude vhodná chvíle.
    pub async fn own_update(&self) -> Option<Update> {
        let update = self.update()?;
        let urgent = self.running.lock().await.is_outdated();
        self.updates.installs_itself(&update, urgent).then_some(update)
    }

    pub fn set_automatic(&self, automatic: bool) -> Result<()> {
        self.updates.set_automatic(automatic)?;
        self.changed.notify_one();
        Ok(())
    }

    /// Už `quiet` přes tento počítač nikdo model nepoužil a ani se nemění.
    pub async fn is_unused(&self, quiet: Duration) -> bool {
        let settings = self.host.load();
        let switching = settings.is_ok_and(|s| s.is_some_and(|s| s.switching_to().is_some()));
        !switching && self.running.lock().await.quiet().is_none_or(|time| time >= quiet)
    }

    /// `false`, když aktualizace už běží.
    pub fn begin_update(&self) -> bool {
        let mut updating = self.updating.lock().expect("zámek nikdo neopustí v chybě");
        let idle = matches!(*updating, None | Some(Step::Failed { .. }));
        if idle {
            *updating = Some(Step::Downloading { percent: 0 });
            self.changed.notify_one();
        }
        idle
    }

    pub fn set_step(&self, step: Step) {
        let mut updating = self.updating.lock().expect("zámek nikdo neopustí v chybě");
        if updating.as_ref() != Some(&step) {
            *updating = Some(step);
            self.changed.notify_one();
        }
    }

    /// Aplikace si aktualizaci rozmyslela, uživatel o ní nemusí vědět.
    pub fn end_update(&self) {
        *self.updating.lock().expect("zámek nikdo neopustí v chybě") = None;
        self.changed.notify_one();
    }

    /// Nechá doběhnout odpovědi pro ostatní a nové požadavky nepřijme.
    pub async fn finish(&self, longest: Duration) {
        // Zámek se hned pustí, potřebuje ho i okno.
        let wait = self.running.lock().await.host.as_ref().map(|host| host.finish(longest));
        if let Some(wait) = wait {
            wait.await;
        }
    }

    pub async fn reopen(&self) {
        if let Some(host) = &self.running.lock().await.host {
            host.reopen();
        }
    }

    /// Uživatel si přečetl, co je nového.
    pub fn close_news(&self) -> Result<()> {
        *self.news.lock().expect("zámek nikdo neopustí v chybě") = News::default();
        self.changed.notify_one();
        self.updates.set_seen()
    }

    /// Drží v běhu vše, co je uložené. Samo neskončí.
    pub async fn keep_running(&'static self) {
        loop {
            self.start_missing().await;
            tokio::time::sleep(RETRY).await;
        }
    }

    pub async fn start_missing(&'static self) {
        let mut running = self.running.lock().await;
        let mut changed = false;
        if running.host.is_none() && matches!(self.host.load(), Ok(Some(_)) | Err(_)) {
            let error = match self.host.start(NetworkOptions::default()).await {
                Ok(host) => {
                    self.watch(host.status());
                    running.host = Some(host);
                    changed = true;
                    None
                }
                Err(Error::AlreadyRunning) => {
                    Some("sharing is already running in another program".to_owned())
                }
                Err(err) => Some(err.to_string()),
            };
            changed |= running.host_error != error;
            running.host_error = error;
        }
        let hosts = self.clients.hosts().unwrap_or_default();
        changed |= running.follow_names(&hosts);
        for (name, saved) in hosts {
            if running.clients.contains_key(&name) {
                continue;
            }
            let error = match self.start_client(&saved).await {
                Ok(client) => {
                    self.watch(client.status());
                    let addr = client.local_addr();
                    keep_agents_current(
                        addr,
                        move || self.clients.name_at(addr).ok()?,
                        client.status(),
                        |status| match &status.offer {
                            Offer::Model(model) => Some(model.into()),
                            _ => None,
                        },
                    );
                    running.clients.insert(name.clone(), client);
                    None
                }
                Err(err) => Some(err.to_string()),
            };
            changed |= running.clients.contains_key(&name)
                || running.client_errors.get(&name) != error.as_ref();
            match error {
                Some(error) => running.client_errors.insert(name, error),
                None => running.client_errors.remove(&name),
            };
        }
        changed |= self.update_backup(&mut running).await;
        if changed {
            self.changed.notify_one();
        }
    }

    /// Uvede společnou adresu do souladu s nastavením. Vrátí, zda se změnilo, co okno ukazuje.
    async fn update_backup(&'static self, running: &mut Running) -> bool {
        let saved = self.clients.backup().unwrap_or_default();
        let listen = saved.as_ref().map(|saved| saved.listen);
        let mut changed = false;
        if running.backup.as_ref().map(Backup::local_addr) != listen {
            running.backup = None;
            let started = match listen {
                Some(listen) => Backup::start(listen).await.map(Some),
                None => Ok(None),
            };
            let error = started.as_ref().err().map(ToString::to_string);
            running.backup = started.unwrap_or_default();
            changed = running.backup.is_some() || running.backup_error != error;
            running.backup_error = error;
            if let Some(backup) = &running.backup {
                self.watch(backup.status());
                keep_agents_current(
                    backup.local_addr(),
                    || Some(SWITCHING.to_owned()),
                    backup.status(),
                    |status| status.model.as_ref().map(|model| model.context.into()),
                );
            }
        }
        if let (Some(backup), Some(saved)) = (&running.backup, saved) {
            let source = |name: &String| Some(running.clients.get(name)?.source(name));
            backup.set_sources(saved.order.iter().filter_map(source).collect());
        }
        changed
    }

    /// Určí, kdo koho zastoupí. Prázdné pořadí zálohu vypne.
    pub async fn set_backup(&'static self, order: Vec<String>) -> Result<()> {
        // Napojení agenti dostanou známou délku hned, společnou pak doplní běžící záloha.
        let first = match order.first() {
            Some(name) => Some(name.clone()),
            None => self.clients.backup()?.and_then(|backup| backup.order.into_iter().next()),
        };
        let context = match first {
            Some(name) => self.last_model(&name).await.context,
            None => None,
        };
        self.clients.change_backup(order, context)?;
        self.start_missing().await;
        self.changed.notify_one();
        Ok(())
    }

    async fn start_client(&self, saved: &SavedHost) -> Result<Client> {
        Client::start(self.clients.config(saved, &NetworkOptions::default())?).await
    }

    /// Uplatní změny, které běžící hostitel sám nepřevezme.
    pub async fn restart_host(&'static self) {
        let host = self.running.lock().await.host.take();
        if let Some(host) = host {
            let _ = host.shutdown().await;
        }
        self.start_missing().await;
        self.changed.notify_one();
    }

    /// Přejmenuje poskytovatele bez přerušení spojení.
    pub async fn rename_client(&'static self, name: &str, new: &str) -> Result<()> {
        self.clients.rename(name, new)?;
        self.start_missing().await;
        self.changed.notify_one();
        Ok(())
    }

    pub async fn forget_client(&'static self, name: &str) -> Result<()> {
        let address = self.clients.hosts()?.get(name).map(|saved| saved.listen);
        self.clients.forget(name)?;
        let client = self.running.lock().await.clients.remove(name);
        if let Some(client) = client {
            client.shutdown().await;
        }
        // Napojení na adresu, za kterou už nic není, by u agentů jen překáželo.
        for app in Agent::ALL.into_iter().filter_map(AgentSettings::find) {
            // Upravený soubor zapomenutí nezastaví, okno na něj upozorní u agenta.
            if address.is_some() && app.connections().is_ok() {
                app.unconfigure(address)?;
            }
        }
        self.start_missing().await;
        self.changed.notify_one();
        Ok(())
    }

    pub async fn shutdown(&self) {
        let running = std::mem::take(&mut *self.running.lock().await);
        if let Some(host) = running.host {
            let _ = host.shutdown().await;
        }
        drop(running.backup);
        for client in running.clients.into_values() {
            client.shutdown().await;
        }
    }

    /// Každá změna stavu probudí zveřejnění. Skončí s tím, co sleduje.
    fn watch<T: Send + Sync + 'static>(&'static self, mut status: watch::Receiver<T>) {
        tokio::spawn(async move {
            while status.changed().await.is_ok() {
                self.changed.notify_one();
            }
        });
    }

    /// Adresa zálohy a délka kontextu na ní.
    pub async fn backup_address(&self) -> Option<(SocketAddr, Option<u64>)> {
        let running = self.running.lock().await;
        let backup = running.backup.as_ref()?;
        let context = backup.status().borrow().context;
        Some((backup.local_addr(), context))
    }

    /// Co se ví o modelu od poskytovatele, prázdné, když není připojený.
    pub async fn last_model(&self, name: &str) -> LastModel {
        let running = self.running.lock().await;
        let status = running.clients.get(name).map(|client| client.status());
        match status.as_ref().map(|status| status.borrow()).as_deref() {
            Some(ClientStatus { offer: Offer::Model(model), .. }) => model.into(),
            _ => LastModel::default(),
        }
    }

    pub fn usage(&self, days: u64) -> Result<UsageView> {
        let devices = self.host.load()?.map(|settings| settings.devices).unwrap_or_default();
        let devices = devices.into_iter().map(|(id, device)| (id, device.name)).collect();
        let hosts = self.clients.hosts()?.into_iter().map(|(name, saved)| (saved.host, name));
        Ok(UsageView {
            shared: UsageView::rows(&self.host.history()?, days, &devices),
            used: UsageView::rows(&self.clients.history()?, days, &hosts.collect()),
        })
    }

    pub async fn snapshot(&self) -> Snapshot {
        let running = self.running.lock().await;
        let status = running.host.as_ref().map(|host| host.status().borrow().clone());
        let mut slowdowns = Vec::new();
        let (host, host_error) = match self.host.load() {
            Ok(settings) => (
                settings.map(|settings| {
                    if let Some(status) = &status {
                        slowdowns.extend(Slowdown::of_host(&settings, &Live::from(status)));
                    }
                    let usage = self.host.usage().unwrap_or_default();
                    HostView::new(settings, status, &usage, running.host_error.clone())
                }),
                None,
            ),
            Err(err) => (None, Some(err.to_string())),
        };
        let (saved, clients_error) = match self.clients.hosts() {
            Ok(saved) => (saved, None),
            Err(err) => (BTreeMap::new(), Some(err.to_string())),
        };
        let clients = saved.into_iter().map(|(name, saved)| {
            let status = running.clients.get(&name).map(|client| client.status().borrow().clone());
            let error = running.client_errors.get(&name).cloned();
            if let Some(ClientStatus { slowed, allowance, .. }) = &status {
                let relay = &saved.relay;
                slowdowns.extend(Slowdown::of_client(&name, relay, *slowed, allowance.as_ref()));
            }
            ClientView::new(name, &saved, status, error)
        });
        let clients = clients.collect();
        let backup = self.clients.backup().unwrap_or_default();
        let backup = backup.map(|saved| BackupView::new(saved, &running));
        let mut slowed: Vec<SlowdownView> = Vec::new();
        for slowdown in slowdowns {
            // Sdílející počítač může být přes týž relay zároveň klientem.
            if slowed.iter().all(|known| known.slowdown != slowdown) {
                slowed.push(SlowdownView { text: slowdown.to_string(), slowdown });
            }
        }
        Snapshot {
            slowed,
            notices: self.notices.enabled(),
            backup,
            version: env!("CARGO_PKG_VERSION"),
            check_updates: self.updates.enabled(),
            can_update: self.update().is_some() && update::is_possible(),
            can_automate: update::is_silent(),
            automatic: self.updates.automatic(),
            update: self.update(),
            updating: self.updating.lock().expect("zámek nikdo neopustí v chybě").clone(),
            news: self.news.lock().expect("zámek nikdo neopustí v chybě").clone(),
            host,
            host_error,
            clients,
            clients_error,
            agents: Agent::ALL.into_iter().map(AgentView::read).collect(),
            offered_relays: offered_relays(),
        }
    }
}

/// Zpráva pro uživatele, když se něco změnilo a okno nemusí být otevřené.
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    pub title: &'static str,
    pub text: String,
    /// O čem je, když se má totéž říct nejvýš jednou za den.
    pub about: Option<String>,
}

impl Snapshot {
    /// Co se stalo od předchozího stavu.
    pub fn events(&self, before: &Self) -> Vec<Event> {
        let mut events: Vec<Event> = self.new_version(before).into_iter().collect();
        let (Some(host), Some(old)) = (&self.host, &before.host) else { return events };
        for device in &host.devices {
            let name = &device.name;
            let Some(old) = old.devices.iter().find(|old| old.name == *name) else {
                let text = format!("{name} used your invite link and can use your model now.");
                events.push(Event { title: "A new device connected", text, about: None });
                continue;
            };
            let is_over = |device: &DeviceView| {
                device.policy.tokens_per_day.is_some_and(|limit| device.usage.tokens() >= limit)
            };
            if is_over(device) && !is_over(old) {
                let text = format!(
                    "{name} used up its tokens for today and has to wait until midnight UTC. You \
                     can raise the limit in Dropcord."
                );
                let day = chrono::Utc::now().date_naive();
                let about = Some(format!("limit {day} {name}"));
                events.push(Event { title: "A device reached its limit", text, about });
            }
        }
        if host.paused == Some(Paused::Battery) && old.paused.is_none() {
            let text = "This computer runs on battery. Sharing resumes when you plug it in.";
            let about = Some("battery".to_owned());
            events.push(Event { title: "Sharing is paused", text: text.to_owned(), about });
        }
        events
    }
}

impl Snapshot {
    /// Nová verze, kterou musí nainstalovat uživatel. Okno na ní mít otevřené nemusí celé měsíce.
    fn new_version(&self, before: &Self) -> Option<Event> {
        let update = self.update.as_ref().filter(|_| self.can_update && before.update.is_none())?;
        if self.can_automate && self.check_updates && self.automatic == Some(true) {
            return None;
        }
        let title = match update.safety {
            true => "An update fixes a security problem",
            false => "A new version of Dropcord is out",
        };
        let text = format!("Open Dropcord and click Update now to get {}.", update.version);
        Some(Event { title, text, about: Some(format!("version {}", update.version)) })
    }
}

/// Spotřeba podle modelu a protějšku, od největší.
#[derive(Serialize)]
pub struct UsageView {
    /// Co čerpala zařízení od tohoto počítače.
    shared: Vec<SpendingView>,
    /// Co tento počítač čerpal od jiných.
    used: Vec<SpendingView>,
}

#[derive(Serialize)]
struct SpendingView {
    model: String,
    /// `None` u odebraného zařízení nebo zapomenutého poskytovatele, jméno se s ním smazalo.
    who: Option<String>,
    #[serde(flatten)]
    usage: Usage,
}

impl UsageView {
    fn rows(
        history: &History,
        days: u64,
        names: &BTreeMap<EndpointId, String>,
    ) -> Vec<SpendingView> {
        let rows = history.last(days).into_iter();
        rows.map(|row| SpendingView {
            model: row.model,
            who: names.get(&row.who).cloned(),
            usage: row.usage,
        })
        .collect()
    }
}

/// Vše, co okno ukazuje.
#[derive(Clone, Serialize)]
pub struct Snapshot {
    version: &'static str,
    check_updates: bool,
    update: Option<Update>,
    /// Zda ji jde nainstalovat jedním klepnutím.
    can_update: bool,
    /// Zda to jde i bez uživatele.
    can_automate: bool,
    /// `None`, dokud se uživatel nerozhodl.
    automatic: Option<bool>,
    updating: Option<Step>,
    news: News,
    /// Zda se smí ukazovat oznámení systému.
    notices: bool,
    /// Co a koho relaye právě zpomalují.
    pub slowed: Vec<SlowdownView>,
    /// `None`, když uživatel nesdílí.
    pub host: Option<HostView>,
    host_error: Option<String>,
    pub clients: Vec<ClientView>,
    clients_error: Option<String>,
    backup: Option<BackupView>,
    agents: Vec<AgentView>,
    offered_relays: &'static [OfferedRelay],
}

#[derive(Clone, Serialize)]
pub struct SlowdownView {
    pub text: String,
    #[serde(flatten)]
    pub slowdown: Slowdown,
}

#[derive(Clone, Serialize)]
struct MovingView {
    text: String,
    #[serde(flatten)]
    moving: Moving,
}

#[derive(Clone, Serialize)]
pub struct HostView {
    name: String,
    relay: String,
    relay_address: String,
    relay_name: Option<String>,
    has_token: bool,
    /// Kdo ještě chodí přes předchozí relay.
    moving: Vec<MovingView>,
    relay_only: bool,
    engine: SocketAddr,
    has_engine_key: bool,
    parallel: usize,
    model: Option<String>,
    /// Model, na který se právě přechází.
    switching: Option<String>,
    share_on_battery: bool,
    owner_first: bool,
    schedule: Schedule,
    pub running: bool,
    pub error: Option<String>,
    relay_state: LinkView,
    pub paused: Option<Paused>,
    pub devices: Vec<DeviceView>,
    invites: Vec<InviteView>,
}

#[derive(Clone, Serialize)]
pub struct DeviceView {
    name: String,
    policy: Policy,
    /// `direct`, `relay`, nebo nic, když není připojené.
    pub route: Option<&'static str>,
    ping: Option<u32>,
    active: u32,
    usage: Usage,
}

#[derive(Clone, Serialize)]
struct InviteView {
    name: String,
    expires: u64,
    /// Nikdo ji včas nepoužil.
    expired: bool,
    policy: Policy,
}

impl InviteView {
    fn new(invite: &PendingInvite, expired: bool) -> Self {
        let Device { name, policy } = invite.device.clone();
        Self { name, expires: invite.expires, expired, policy }
    }
}

/// Stav spojení s relayem. Text je důvod od knihovny.
#[derive(Clone, Default, Serialize)]
struct LinkView {
    state: &'static str,
    reason: Option<String>,
}

impl HostView {
    fn new(
        settings: HostSettings,
        status: Option<HostStatus>,
        saved_usage: &BTreeMap<EndpointId, Usage>,
        error: Option<String>,
    ) -> Self {
        let paused = settings.paused(on_battery());
        let running = status.is_some();
        let status = status.unwrap_or_default();
        let devices = settings.devices.iter().map(|(id, device)| {
            let live = status.devices.get(id);
            DeviceView {
                name: device.name.clone(),
                policy: device.policy.clone(),
                route: live.and_then(|live| live.route).map(route),
                ping: live.and_then(|live| live.ping),
                active: live.map_or(0, |live| live.active),
                usage: live.map(|l| l.usage).or(saved_usage.get(id).copied()).unwrap_or_default(),
            }
        });
        let waiting = settings.waiting_invites().map(|invite| InviteView::new(invite, false));
        let moving = settings.moving().into_iter();
        let moving = moving.map(|moving| MovingView { text: moving.to_string(), moving });
        let expired = settings.expired_invites().map(|invite| InviteView::new(invite, true));
        Self {
            devices: devices.collect(),
            moving: moving.collect(),
            invites: waiting.chain(expired).collect(),
            relay: settings.relay.to_string(),
            relay_address: address(&settings.relay),
            relay_name: settings.relay.own_name().map(ToOwned::to_owned),
            has_token: settings.relay.token().is_some(),
            relay_only: settings.relay_only,
            engine: settings.engine,
            has_engine_key: settings.engine_key.is_some(),
            parallel: settings.parallel,
            switching: settings.switching_to().map(ToOwned::to_owned),
            model: settings.model,
            share_on_battery: settings.share_on_battery,
            owner_first: settings.owner_first,
            schedule: settings.schedule,
            name: settings.name,
            running,
            error: error.or(status.problem),
            relay_state: LinkView::relay(&status.relay),
            paused,
        }
    }
}

/// U serveru z nabídky jeho označení, jinak adresa. Obojí přijme [`Relay::new`].
fn address(relay: &Relay) -> String {
    let url = || relay.url().to_string().trim_end_matches('/').to_owned();
    relay.offered().map_or_else(url, |offered| offered.id.clone())
}

fn route(route: Route) -> &'static str {
    match route {
        Route::Direct => "direct",
        Route::Relay => "relay",
    }
}

impl LinkView {
    fn relay(relay: &RelayState) -> Self {
        let (state, reason) = match relay {
            RelayState::Connecting => ("connecting", None),
            RelayState::Connected => ("connected", None),
            RelayState::Unreachable(reason) => ("unreachable", Some(reason.clone())),
            RelayState::Denied => ("denied", None),
            RelayState::Outdated => ("outdated", None),
        };
        Self { state, reason }
    }
}

#[derive(Clone, Serialize)]
pub struct ClientView {
    pub name: String,
    address: String,
    relay: String,
    error: Option<String>,
    relay_state: LinkView,
    /// `connecting`, `direct`, `relay`, `denied` nebo `unreachable`.
    pub link: &'static str,
    ping: Option<u32>,
    /// Vlastní limity a dnešní spotřeba podle poskytovatele.
    allowance: Option<Allowance>,
    /// Označení serveru z nabídky, přes který je spojení domluvené.
    relay_id: Option<String>,
    /// `unknown`, `nothing`, `refused` nebo `model`.
    offer: &'static str,
    refused: Option<String>,
    model: Option<ModelView>,
    /// Agenti, kteří jsou na poskytovatele napojení.
    agents: Vec<UseView>,
}

#[derive(Clone, Serialize)]
struct ModelView {
    id: String,
    name: String,
    context: Option<u64>,
    default_effort: Option<String>,
}

impl From<ServedModel> for ModelView {
    fn from(model: ServedModel) -> Self {
        Self {
            id: model.id,
            name: model.name,
            context: model.context,
            default_effort: model.default_effort,
        }
    }
}

/// Agent napojený na jednoho poskytovatele.
#[derive(Clone, Serialize)]
struct UseView {
    id: &'static str,
    /// Příkaz, kterým se agent spustí s modelem právě od něj.
    command: String,
}

/// Agenti napojení na tuto adresu.
fn agents_at(address: SocketAddr) -> Vec<UseView> {
    let find = |agent| AgentSettings::find(agent)?.connected(address).ok()?;
    let view = |used: Connection| UseView { id: used.agent().id(), command: used.command() };
    Agent::ALL.into_iter().filter_map(find).map(view).collect()
}

/// Společná adresa poskytovatelů, kteří se navzájem zastoupí.
#[derive(Clone, Serialize)]
struct BackupView {
    address: String,
    order: Vec<String>,
    error: Option<String>,
    /// Komu by šel další požadavek.
    now: Option<String>,
    /// Názvy přeskočených a důvody.
    skipped: Vec<(String, String)>,
    model: Option<ModelView>,
    agents: Vec<UseView>,
}

impl BackupView {
    fn new(saved: SavedBackup, running: &Running) -> Self {
        let status = running.backup.as_ref().map(|backup| backup.status().borrow().clone());
        let status = status.unwrap_or_default();
        Self {
            address: format!("http://{}/v1", saved.listen),
            order: saved.order,
            error: running.backup_error.clone(),
            now: status.now,
            skipped: status.skipped,
            model: status.model.map(ModelView::from),
            agents: agents_at(saved.listen),
        }
    }
}

impl ClientView {
    fn new(
        name: String,
        saved: &SavedHost,
        status: Option<ClientStatus>,
        error: Option<String>,
    ) -> Self {
        let status = status.unwrap_or_default();
        let (offer, refused, model) = match status.offer {
            Offer::Unknown => ("unknown", None, None),
            Offer::Nothing => ("nothing", None, None),
            Offer::Refused(reason) => ("refused", Some(reason), None),
            Offer::Model(model) => ("model", None, Some(ModelView::from(model))),
        };
        Self {
            name,
            address: format!("http://{}/v1", saved.listen),
            relay: saved.relay.to_string(),
            relay_id: saved.relay.offered().map(|relay| relay.id.clone()),
            ping: status.ping,
            allowance: status.allowance,
            error,
            relay_state: LinkView::relay(&status.relay),
            link: match status.host {
                HostLink::Connecting => "connecting",
                HostLink::Connected(kind) => route(kind),
                HostLink::Denied => "denied",
                HostLink::Unreachable => "unreachable",
            },
            offer,
            refused,
            model,
            agents: agents_at(saved.listen),
        }
    }
}

#[derive(Clone, Serialize)]
struct AgentView {
    id: &'static str,
    name: &'static str,
    installed: bool,
    error: Option<String>,
}

impl AgentView {
    fn read(agent: Agent) -> Self {
        let app = AgentSettings::find(agent);
        let error = app.as_ref().and_then(|app| app.connections().err());
        Self {
            id: agent.id(),
            name: agent.name(),
            installed: app.is_some(),
            error: error.map(|err| err.to_string()),
        }
    }
}

/// Po výměně modelu upraví agentům napojeným na `addr` údaje o něm a název. Ten se může
/// za běhu změnit. `last` je přečte ze stavu, `None` znamená, že model teď není.
fn keep_agents_current<T: Send + Sync + 'static>(
    addr: SocketAddr,
    name: impl Fn() -> Option<String> + Send + 'static,
    mut status: watch::Receiver<T>,
    last: fn(&T) -> Option<LastModel>,
) {
    tokio::spawn(async move {
        loop {
            let known = last(&status.borrow_and_update());
            if let Some(last) = known {
                // Nejde-li soubor zapsat, zůstanou v něm poslední známé údaje.
                let _ = name().map(|name| AgentSettings::keep_current(addr, &name, last));
            }
            if status.changed().await.is_err() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use dropcord_core::{SecretKey, Usage};

    use super::*;

    #[tokio::test]
    async fn only_changes_are_announced() {
        let dir = tempfile::tempdir().unwrap();
        let core = App::new(dir.path().to_owned());
        let relay = Relay::new("https://relay.example.org").unwrap();
        let mut settings =
            HostSettings::new("Pokus".to_owned(), relay, "127.0.0.1:8080".parse().unwrap());
        let snapshot = async |settings: &HostSettings, used, paused| {
            let ids = settings.devices.keys();
            let usage = Usage { input_tokens: used, ..Usage::default() };
            let usage = ids.map(|id| (*id, usage)).collect();
            let mut host = HostView::new(settings.clone(), None, &usage, None);
            host.paused = paused;
            Snapshot { host: Some(host), ..core.snapshot().await }
        };
        let titles = |now: &Snapshot, before: &Snapshot| {
            now.events(before).into_iter().map(|event| event.title).collect::<Vec<_>>()
        };
        let empty = snapshot(&settings, 0, None).await;
        let mut policy = Policy::new(dropcord_core::Models::auto());
        policy.tokens_per_day = Some(100);
        let device = Device { name: "Notebook".to_owned(), policy };
        settings.devices.insert(SecretKey::generate().public(), device);
        let paired = snapshot(&settings, 99, None).await;
        let over = snapshot(&settings, 100, None).await;
        assert_eq!(titles(&paired, &empty), ["A new device connected"]);
        assert_eq!(titles(&over, &paired), ["A device reached its limit"]);
        assert!(titles(&over, &over).is_empty() && titles(&paired, &over).is_empty());

        let battery = snapshot(&settings, 100, Some(Paused::Battery)).await;
        let manual = snapshot(&settings, 100, Some(Paused::Manual { until: None })).await;
        assert_eq!(titles(&battery, &over), ["Sharing is paused"]);
        assert!(titles(&manual, &over).is_empty() && titles(&battery, &manual).is_empty());
        // Po spuštění se nehlásí, co už bylo nastavené.
        assert!(titles(&over, &core.snapshot().await).is_empty());

        let update = Update {
            version: "999.0.0".to_owned(),
            notes: String::new(),
            safety: false,
            date: None,
        };
        let found = Snapshot { update: Some(update), can_update: true, ..over.clone() };
        assert_eq!(titles(&found, &over), ["A new version of Dropcord is out"]);
        assert!(titles(&found, &found).is_empty());
        // Co si aplikace nainstaluje sama, o tom se nepíše.
        let own = Snapshot { can_automate: true, automatic: Some(true), ..found.clone() };
        assert!(titles(&own, &over).is_empty());
        let by_hand = Snapshot { can_update: false, ..found };
        assert!(titles(&by_hand, &over).is_empty());
    }
}
