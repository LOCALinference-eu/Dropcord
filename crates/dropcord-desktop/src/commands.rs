//! Příkazy, které volá okno. Chyba je text pro uživatele.

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use dropcord_core::{
    Agent, AgentSettings, Device, Engine, EngineModel, Error, HostSettings, Invite, Models,
    NetworkOptions, OWN_RELAY, Policy, RELAY_HOSTING, RELAY_TERMS, Relay, RelayLoad, Release,
    SWITCHING, Schedule, changelog, measured_relays, offered_relays, report_address,
};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{
    app::{App, Snapshot, UsageView},
    startup,
    update::{self, By},
};

type Answer<T = ()> = Result<T, String>;

/// Nejdelší platnost odkazu v minutách, 30 dní.
const MAX_INVITE: u32 = 30 * 24 * 60;

fn text(err: impl std::fmt::Display) -> String {
    err.to_string()
}

#[tauri::command]
pub async fn snapshot(core: State<'_, &'static App>) -> Answer<Snapshot> {
    Ok(core.snapshot().await)
}

#[derive(Serialize)]
pub struct EngineView {
    /// `None`, když engine nepoznáme.
    engine: Option<&'static str>,
    models: Vec<ModelView>,
}

#[derive(Serialize)]
struct ModelView {
    name: String,
    loaded: Option<bool>,
    context: Option<u64>,
}

impl EngineView {
    async fn read(engine: Engine) -> Answer<Self> {
        Ok(Self::new(engine.models().await.map_err(text)?))
    }

    fn new(models: Vec<EngineModel>) -> Self {
        let owner = models.iter().find_map(|model| model.owner.as_deref());
        Self {
            engine: owner.and_then(engine_name),
            models: models
                .into_iter()
                .map(|EngineModel { name, loaded, context, .. }| ModelView {
                    name,
                    loaded,
                    context,
                })
                .collect(),
        }
    }
}

/// Název enginu podle toho, koho uvádí jako vlastníka modelů.
fn engine_name(owner: &str) -> Option<&'static str> {
    Some(match owner {
        "basalt" => "Basalt",
        "omlx" => "oMLX",
        "llamacpp" => "llama.cpp",
        "vllm" => "vLLM",
        "library" => "Ollama",
        _ => return None,
    })
}

/// Modely enginu. Dotaz žádný model nenačte.
#[tauri::command]
pub async fn engine_models(core: State<'_, &'static App>) -> Answer<EngineView> {
    let settings = core.host.load().map_err(text)?.ok_or("sharing is not set up yet")?;
    EngineView::read(settings.engine()).await
}

/// Co běží na adrese, ještě před uložením nastavení.
#[tauri::command]
pub async fn probe_engine(addr: SocketAddr, key: String) -> Answer<EngineView> {
    let api_key = Some(key).filter(|key| !key.is_empty());
    EngineView::read(Engine { addr, api_key, parallel: 1, model: None }).await
}

/// Vytížení a odezva serverů z nabídky podle jejich označení. Chybí ty, které neodpověděly.
#[tauri::command]
pub async fn relay_loads() -> BTreeMap<&'static str, RelayLoad> {
    let relays = measured_relays().await.into_iter();
    relays.filter_map(|(relay, load)| Some((relay.id.as_str(), load?))).collect()
}

/// Spotřeba za posledních `days` dní, dnešek je jeden.
#[tauri::command]
pub fn usage(core: State<'_, &'static App>, days: u64) -> Answer<UsageView> {
    core.usage(days).map_err(text)
}

#[derive(Serialize)]
pub struct FoundEngine {
    addr: SocketAddr,
    #[serde(flatten)]
    view: EngineView,
}

/// Enginy s modely na tomto počítači, první jsou ty s načteným.
#[tauri::command]
pub async fn find_engines() -> Vec<FoundEngine> {
    let found = Engine::find().await.into_iter();
    found.map(|(addr, models)| FoundEngine { addr, view: EngineView::new(models) }).collect()
}

#[tauri::command]
pub fn computer_name() -> String {
    dropcord_core::computer_name()
}

/// Ne každý systém má lištu s ikonou, proto jde program ukončit i z okna.
#[tauri::command]
pub fn quit(app: tauri::AppHandle) {
    app.exit(0);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostForm {
    name: String,
    relay: String,
    relay_name: String,
    /// Prázdný nechá uložený token být.
    token: String,
    relay_only: bool,
    engine: SocketAddr,
    engine_key: String,
    parallel: usize,
}

/// Uloží nastavení hostitele a znovu ho spustí. O změně relaye se dosavadní zařízení dozví sama.
#[tauri::command]
pub async fn save_host(
    app: tauri::AppHandle,
    core: State<'_, &'static App>,
    form: HostForm,
) -> Answer {
    let relay = Relay::new(form.relay.trim()).map_err(text)?;
    let is_first_use = startup::is_first_use(&core.host, &core.clients);
    let saved = core.host.update_or_create(|saved| {
        let settings = saved.get_or_insert_with(|| {
            HostSettings::new(form.name.clone(), relay.clone(), form.engine)
        });
        // Token starého relaye se novému neposílá.
        if relay.url() != settings.relay.url() {
            settings.change_relay(relay);
        }
        let own_name = Some(form.relay_name.trim().to_owned()).filter(|name| !name.is_empty());
        settings.relay.set_name(own_name)?;
        if !form.token.is_empty() {
            settings.relay.token = Some(form.token);
        }
        settings.change_engine(form.engine);
        if !form.engine_key.is_empty() {
            settings.engine_key = Some(form.engine_key);
        }
        settings.name = form.name;
        settings.relay_only = form.relay_only;
        settings.parallel = form.parallel.max(1);
        Ok(())
    });
    saved.map_err(text)?;
    if is_first_use {
        startup::turn_on_once(&app);
    }
    core.restart_host().await;
    Ok(())
}

/// Přestane čekat na ty, kdo ještě neznají nový relay.
#[tauri::command]
pub async fn forget_old_relay(core: State<'_, &'static App>) -> Answer {
    change(&core, |settings| {
        settings.old_relays.clear();
        Ok(())
    })
}

/// Změny, které běžící hostitel převezme sám.
fn change(core: &App, change: impl FnOnce(&mut HostSettings) -> Result<(), Error>) -> Answer {
    core.host.update(change).map_err(text)?;
    core.changed.notify_one();
    Ok(())
}

#[tauri::command]
pub async fn choose_model(core: State<'_, &'static App>, model: Option<String>) -> Answer {
    change(&core, |settings| {
        settings.model = model;
        Ok(())
    })
}

/// Nechá engine načíst jiný model a sdílí ho všem místo dosavadního. Skončí, až je připravený.
#[tauri::command]
pub async fn switch_model(core: State<'_, &'static App>, model: String) -> Answer {
    let switched = core.host.switch_model(&model).await.map_err(text);
    core.changed.notify_one();
    switched
}

#[tauri::command]
pub async fn share_on_battery(core: State<'_, &'static App>, allowed: bool) -> Answer {
    change(&core, |settings| {
        settings.share_on_battery = allowed;
        Ok(())
    })
}

#[tauri::command]
pub async fn owner_first(core: State<'_, &'static App>, enabled: bool) -> Answer {
    change(&core, |settings| {
        settings.owner_first = enabled;
        Ok(())
    })
}

/// Zda engine hlásí, co právě dělá. Bez toho se přednost vlastních požadavků nepozná.
#[tauri::command]
pub async fn engine_reports_activity(core: State<'_, &'static App>) -> Answer<bool> {
    let settings = core.host.load().map_err(text)?.ok_or("sharing is not set up yet")?;
    Ok(settings.engine().running().await.is_some())
}

/// Kdy se smí sdílet. Časy jako `18:00-08:00` a dny jako `mon,tue`, prázdné neomezují.
#[tauri::command]
pub async fn set_schedule(core: State<'_, &'static App>, hours: String, days: String) -> Answer {
    change(&core, |settings| {
        let mut schedule = Schedule::default();
        schedule.set_hours(&hours)?;
        schedule.set_days(&days)?;
        settings.schedule = schedule;
        Ok(())
    })
}

#[tauri::command]
pub async fn pause(core: State<'_, &'static App>, minutes: Option<u32>) -> Answer {
    pause_sharing(&core, minutes)
}

pub fn pause_sharing(core: &App, minutes: Option<u32>) -> Answer {
    let time = minutes.map(|minutes| Duration::from_secs(u64::from(minutes) * 60));
    change(core, |settings| {
        settings.pause(time);
        Ok(())
    })
}

#[tauri::command]
pub async fn resume(core: State<'_, &'static App>) -> Answer {
    resume_sharing(&core)
}

pub fn resume_sharing(core: &App) -> Answer {
    change(core, |settings| {
        settings.resume();
        Ok(())
    })
}

/// Limity z okna. Modely se v něm nevybírají, platí právě načtený.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    requests_per_minute: Option<u32>,
    tokens_per_day: Option<u64>,
    max_output_tokens: Option<u64>,
    max_concurrent: u32,
    /// Poslední den přístupu, prázdný ho neomezí. Bez něj platí dál dosavadní konec.
    ends: Option<String>,
}

impl Limits {
    fn apply(self, policy: &mut Policy) -> Result<(), Error> {
        policy.requests_per_minute = self.requests_per_minute.filter(|limit| *limit > 0);
        policy.tokens_per_day = self.tokens_per_day.filter(|limit| *limit > 0);
        policy.max_output_tokens = self.max_output_tokens.filter(|limit| *limit > 0);
        policy.max_concurrent = self.max_concurrent.max(1);
        self.ends.map_or(Ok(()), |end| policy.set_end(&end))
    }
}

#[derive(Serialize)]
pub struct InviteView {
    link: String,
    /// Konec platnosti v sekundách od roku 1970.
    expires: Option<u64>,
}

#[tauri::command]
pub async fn invite(
    core: State<'_, &'static App>,
    name: String,
    minutes: u32,
    limits: Limits,
) -> Answer<InviteView> {
    let name = name.trim().to_owned();
    // Nový odkaz místo prošlého nabídne stejné modely, i když je v okně nejde vybrat.
    let settings = core.host.load().map_err(text)?;
    let mut expired = settings.iter().flat_map(|settings| settings.expired_invites());
    let expired = expired.find(|invite| invite.device.name == name);
    let mut policy =
        expired.map_or_else(|| Policy::new(Models::auto()), |invite| invite.device.policy.clone());
    limits.apply(&mut policy).map_err(text)?;
    let validity = Duration::from_secs(u64::from(minutes.clamp(1, MAX_INVITE)) * 60);
    let device = Device { name: name.clone(), policy };
    let link = core.host.invite(device, validity).map_err(text)?.to_string();
    core.changed.notify_one();
    let settings = core.host.load().map_err(text)?;
    let waiting = settings.iter().flat_map(|settings| settings.waiting_invites());
    let expires = waiting.filter(|invite| invite.device.name == name).map(|i| i.expires).next();
    Ok(InviteView { link, expires })
}

#[tauri::command]
pub async fn set_limits(core: State<'_, &'static App>, name: String, limits: Limits) -> Answer {
    change(&core, |settings| limits.apply(&mut settings.device_mut(&name)?.policy))
}

#[tauri::command]
pub async fn pause_device(core: State<'_, &'static App>, name: String, paused: bool) -> Answer {
    change(&core, |settings| {
        settings.device_mut(&name)?.policy.paused = paused;
        Ok(())
    })
}

/// Odebere zařízení, nebo zruší jeho nepoužitý odkaz.
#[tauri::command]
pub async fn remove_device(core: State<'_, &'static App>, name: String) -> Answer {
    change(&core, |settings| settings.remove_device(&name))
}

#[derive(Serialize)]
pub struct LinkPreview {
    name: String,
    relay: String,
}

/// Co odkaz říká, ještě před jeho použitím.
#[tauri::command]
pub fn read_link(link: String) -> Answer<LinkPreview> {
    let invite: Invite = link.trim().parse().map_err(text)?;
    Ok(LinkPreview { name: invite.name.clone(), relay: invite.relay.to_string() })
}

#[tauri::command]
pub async fn connect(
    app: tauri::AppHandle,
    core: State<'_, &'static App>,
    link: String,
) -> Answer<String> {
    let invite: Invite = link.trim().parse().map_err(text)?;
    let is_first_use = startup::is_first_use(&core.host, &core.clients);
    let options = NetworkOptions::default();
    let name = core.clients.pair(&invite, None, None, &options).await.map_err(text)?;
    if is_first_use {
        startup::turn_on_once(&app);
    }
    core.start_missing().await;
    core.changed.notify_one();
    Ok(name)
}

#[tauri::command]
pub async fn forget(core: State<'_, &'static App>, name: String) -> Answer {
    core.forget_client(&name).await.map_err(text)
}

#[tauri::command]
pub async fn rename(core: State<'_, &'static App>, name: String, new: String) -> Answer {
    core.rename_client(&name, new.trim()).await.map_err(text)
}

#[tauri::command]
pub async fn set_backup(core: State<'_, &'static App>, order: Vec<String>) -> Answer {
    core.set_backup(order).await.map_err(text)
}

/// Napojí agenta na poskytovatele, bez názvu na společnou adresu zálohy, nebo toto jedno
/// napojení zruší. Ostatních se to netýká.
#[tauri::command]
pub async fn connect_agent(
    core: State<'_, &'static App>,
    agent: String,
    connect: bool,
    name: Option<String>,
) -> Answer {
    let agent = Agent::ALL.into_iter().find(|known| known.id() == agent).ok_or("unknown app")?;
    let app = AgentSettings::find(agent)
        .ok_or_else(|| format!("{} is not on this computer", agent.name()))?;
    let (address, name, last) = match name {
        Some(name) => {
            let hosts = core.clients.hosts().map_err(text)?;
            let saved = hosts.get(&name).ok_or("this provider is no longer saved")?;
            (saved.listen, name.clone(), core.last_model(&name).await)
        }
        None => {
            let backup = core.backup_address().await.ok_or("automatic switching is off")?;
            (backup.0, SWITCHING.to_owned(), backup.1.into())
        }
    };
    if connect {
        app.configure(address, &name, last).map_err(text)?;
    } else {
        app.unconfigure(Some(address)).map_err(text)?;
    }
    core.changed.notify_one();
    Ok(())
}

/// Podrobná nápověda na webu. Okno určuje jen téma, nikdy ne adresu.
const HELP: &str = "https://dropcord.localinference.eu/help/";

/// Část za `#` prohlížeč na server neposílá a měření návštěvnosti ji vynechává, takže web
/// nepozná, co uživatel hledal.
fn help_address(topic: Option<&str>) -> Option<String> {
    let known = |topic: &str| topic.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    match topic {
        None => Some(HELP.to_owned()),
        Some(topic) => known(topic).then(|| format!("{HELP}#{topic}")),
    }
}

#[tauri::command]
pub fn open_help(topic: Option<String>) -> Answer {
    let address = help_address(topic.as_deref()).ok_or("there is no such help topic")?;
    tauri_plugin_opener::open_url(address, None::<&str>).map_err(text)
}

/// Formulář pro nahlášení chyby. Předvyplní jen verzi a systém, odešle ho až uživatel.
#[tauri::command]
pub fn open_report() -> Answer {
    tauri_plugin_opener::open_url(report_address(), None::<&str>).map_err(text)
}

/// Co je nového v nové verzi. Adresu zná a ověřilo jádro, okno ji neposílá.
#[tauri::command]
pub fn open_notes(core: State<'_, &'static App>) -> Answer {
    let update = core.update().ok_or("there is no new version")?;
    tauri_plugin_opener::open_url(update.notes, None::<&str>).map_err(text)
}

#[tauri::command]
pub async fn check_updates(core: State<'_, &'static App>, enabled: bool) -> Answer {
    core.check_updates(enabled).await.map_err(text)
}

/// Zda se smí aplikace aktualizovat sama.
#[tauri::command]
pub async fn set_automatic(core: State<'_, &'static App>, automatic: bool) -> Answer {
    core.set_automatic(automatic).map_err(text)
}

/// Vrátí číslo novější verze, nebo `None`, když je tato nejnovější.
#[tauri::command]
pub async fn check_now(core: State<'_, &'static App>) -> Answer<Option<String>> {
    Ok(core.check_now().await.map_err(text)?.map(|update| update.version))
}

#[tauri::command]
pub async fn set_notices(core: State<'_, &'static App>, enabled: bool) -> Answer {
    core.notices.set_enabled(enabled).map_err(text)?;
    core.changed.notify_one();
    Ok(())
}

/// Stáhne a nainstaluje novou verzi. Průběh i neúspěch ukazuje stav.
#[tauri::command]
pub fn install_update(app: tauri::AppHandle, core: State<'_, &'static App>) {
    tauri::async_runtime::spawn(update::install(app, *core, By::User));
}

/// Novinky všech verzí až po tuto.
#[tauri::command]
pub fn whats_new() -> Vec<Release> {
    let mut releases = changelog();
    let current = releases.iter().position(|r| r.version == env!("CARGO_PKG_VERSION"));
    releases.drain(..current.unwrap_or(0));
    releases
}

#[tauri::command]
pub async fn close_news(core: State<'_, &'static App>) -> Answer {
    core.close_news().map_err(text)
}

/// Návod na webu, jak si postavit vlastní relay.
#[tauri::command]
pub fn open_own_relay() -> Answer {
    tauri_plugin_opener::open_url(OWN_RELAY, None::<&str>).map_err(text)
}

/// Kde si u partnera pořídit vlastní server, bez výběru doporučené služby a promo kódy na webu.
/// Okno určuje jen server z nabídky, nikdy ne adresu.
#[tauri::command]
pub fn open_partner(id: Option<String>) -> Answer {
    let address = match id {
        None => RELAY_HOSTING,
        Some(id) => {
            let relay = offered_relays().iter().find(|relay| relay.id == id);
            relay.and_then(|relay| relay.buy_url.as_deref()).ok_or("there is no such link")?
        }
    };
    tauri_plugin_opener::open_url(address, None::<&str>).map_err(text)
}

/// Podmínky serverů z nabídky, vede z nich i odkaz na ochranu údajů.
#[tauri::command]
pub fn open_terms() -> Answer {
    tauri_plugin_opener::open_url(RELAY_TERMS, None::<&str>).map_err(text)
}

#[tauri::command]
pub fn autostart(app: tauri::AppHandle) -> bool {
    startup::is_enabled(&app)
}

#[tauri::command]
pub fn set_autostart(app: tauri::AppHandle, enabled: bool) -> Answer {
    startup::set(&app, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Název země je v okně jen jako vlajka.
    #[test]
    fn every_offered_server_has_a_flag() {
        for relay in offered_relays() {
            let flag = format!("{}/ui/flags/{}.svg", env!("CARGO_MANIFEST_DIR"), relay.country);
            assert!(std::path::Path::new(&flag).is_file(), "chybí {flag}");
        }
    }

    #[test]
    fn help_opens_only_our_page() {
        assert_eq!(help_address(None).unwrap(), HELP);
        assert_eq!(help_address(Some("relay_only")).unwrap(), format!("{HELP}#relay_only"));
        for wrong in ["../x", "a b", "x\"&calc", "https://example.org"] {
            assert_eq!(help_address(Some(wrong)), None, "{wrong}");
        }
    }
}
