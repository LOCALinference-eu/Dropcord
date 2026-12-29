//! Příkazová řádka nad `dropcord-core`: přečte volby, zavolá jádro a vypisuje jeho stav.

use std::{
    collections::BTreeMap, net::SocketAddr, path::PathBuf, process::ExitCode, time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use dropcord_core::{
    Agent, AgentSettings, Allowance, Backup, BackupStatus, Change, Client, ClientStatus,
    ClientStore, Device, DeviceStatus, EndpointId, Engine, EngineModel, History, HostLink,
    HostSettings, HostStore, Invite, Live, Models, NetworkOptions, OWN_RELAY, Offer, Paused,
    Policy, RELAY_HOSTING, Relay, RelayState, Release, Route, SWITCHING, SavedBackup, SavedHost,
    Slowdown, Spending, Update, Updates, Usage, changelog, computer_name, end_text, local_offer,
    measured_relays, on_battery, read_certificates,
};
use serde_json::{Value, json};
use tokio::sync::watch;

mod report;
mod sandbox;

use report::Report;

/// Share local AI models over an end-to-end encrypted relay.
#[derive(Parser)]
#[command(
    name = "dropcord",
    version,
    after_help = "Complete help: https://dropcord.localinference.eu/help/\n\
        Report a problem: https://github.com/LOCALinference-eu/Dropcord/issues\n\
        AI agents: read `dropcord guide` first."
)]
struct Cli {
    /// Folder with keys and settings. Defaults to the user data folder.
    #[arg(long, env = "DROPCORD_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    /// Print one JSON object instead of text, for scripts and AI agents.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Provider: save the settings and print them. Changes only the given options.
    Setup(SetupArgs),
    /// Provider: start sharing with the saved settings.
    Serve {
        #[command(flatten)]
        network: NetworkArgs,
    },
    /// Provider: create a one-time invite link for a new device.
    Pair {
        /// Name of the device, for example "Work laptop".
        name: String,
        #[command(flatten)]
        policy: PolicyArgs,
        /// How long the link works, for example 30m, 24h or 7d, at most 30d.
        #[arg(long, value_name = "TIME", default_value = "1d", value_parser = validity)]
        valid_for: Duration,
    },
    /// Say whether sharing and the models shared with you work, and if not, what to do about it.
    Status,
    /// Say whether there is a new version, or turn the daily check on or off.
    Updates {
        /// Ask the website once a day. On by default.
        #[arg(long, value_name = "true|false")]
        check: Option<bool>,
        /// Also print what is new in this version and in the previous ones.
        #[arg(long)]
        notes: bool,
    },
    /// Print instructions for an AI agent that sets up and manages sharing.
    Guide,
    /// Provider: list and manage paired devices.
    Devices {
        #[command(subcommand)]
        action: Option<DeviceAction>,
    },
    /// Provider: pause sharing for everyone, for example when you need the model yourself.
    Pause {
        /// Resume automatically after this many minutes. Without it, use the resume command.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        minutes: Option<u64>,
    },
    /// Provider: resume paused sharing.
    Resume,
    /// Provider: change the model you share. Everyone you invited gets the new one, their links
    /// and limits stay. Without a name, show what the engine has.
    Model {
        /// Name of the model, exactly as the engine lists it. The engine loads it now.
        name: Option<String>,
    },
    /// Provider: list the offered relays you can use instead of your own.
    Relays,
    /// Client: connect to a provider. The first time with an invite link, then without it.
    Connect {
        /// Invite link, or the name of a saved provider when there are several. Without it, the
        /// link from the variable DROPCORD_LINK, which other users cannot see in the process
        /// list, or all providers from the backup order, if it is set.
        target: Option<String>,
        /// Name to save the new provider under.
        #[arg(long)]
        name: Option<String>,
        /// Local address for your apps. Saved when pairing, otherwise used for this run only.
        #[arg(long)]
        listen: Option<SocketAddr>,
        #[command(flatten)]
        network: NetworkArgs,
    },
    /// Client for a sandbox or container: connect, wait for the model and run a command. Saves
    /// nothing, so the same link works again in a fresh sandbox, one sandbox at a time.
    Sandbox(sandbox::SandboxArgs),
    /// Client: list saved providers.
    Hosts {
        /// Forget the provider with this name.
        #[arg(long, value_name = "NAME")]
        remove: Option<String>,
        /// Rename a saved provider at any time. The new name also shows in your apps.
        #[arg(long, num_args = 2, value_names = ["NAME", "NEW"], conflicts_with = "remove")]
        rename: Option<Vec<String>>,
    },
    /// Client: let providers stand in for each other. Without names, show the current order.
    ///
    /// Apps get one address. A request goes to the first provider in the order that can answer.
    /// Whoever answers can read it, so name only those you trust with everything your apps send.
    Backup {
        /// Names of at least two saved providers, the preferred one first.
        #[arg(num_args = 2..)]
        order: Vec<String>,
        /// Turn switching off. Connected apps keep the single providers.
        #[arg(long, conflicts_with = "order")]
        off: bool,
    },
    /// Client: connect an app to a provider. The app's own settings stay unchanged.
    Configure {
        /// opencode, codex or claude.
        #[arg(value_parser = parse_agent)]
        app: Agent,
        /// Name of the saved provider when there are several. Without it, the common address of
        /// the backup order, if it is set. Other connected providers stay in the app.
        host: Option<String>,
    },
    /// Show how many tokens of which model were used, by device and by provider.
    Usage {
        /// How many days back, including today.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=90))]
        days: u64,
    },
    /// Client: undo configure.
    Unconfigure {
        /// opencode, codex or claude.
        #[arg(value_parser = parse_agent)]
        app: Agent,
        /// Name of the provider to remove from the app. Without it, all of them.
        host: Option<String>,
    },
}

/// Agenti, které umíme napojit.
fn parse_agent(id: &str) -> Result<Agent, String> {
    let known = || Agent::ALL.map(Agent::id).join(", ");
    let agent = Agent::ALL.into_iter().find(|agent| agent.id() == id);
    agent.ok_or_else(|| format!("choose one of: {}", known()))
}

#[derive(Subcommand)]
enum DeviceAction {
    /// Change models and limits. Changes only the given options.
    Set {
        name: String,
        #[command(flatten)]
        policy: PolicyArgs,
    },
    /// Pause access. The device stays paired.
    Pause { name: String },
    /// Resume paused access.
    Resume { name: String },
    /// Remove the device, or cancel its unused link.
    Remove { name: String },
}

#[derive(Args)]
struct SetupArgs {
    /// Address of your own relay, or the id of an offered server (see the relays command).
    #[arg(long, env = "DROPCORD_RELAY")]
    relay: Option<String>,
    /// Stop using the previous relay now. Normally it stays in use until every paired device
    /// has learned the new one. Those that have not will need a new link. Applies immediately.
    #[arg(long)]
    forget_old_relay: bool,
    /// Name of your own relay shown to paired devices, for example your company name.
    #[arg(long)]
    relay_name: Option<String>,
    /// Relay token. Use the variable, the command line is visible in the process list.
    #[arg(long, env = "RELAY_TOKEN", hide_env_values = true)]
    relay_token: Option<String>,
    /// Send everything through the relay, so devices do not see your IP address.
    #[arg(long, value_name = "true|false")]
    relay_only: Option<bool>,
    /// Your local engine. Found automatically the first time.
    #[arg(long)]
    engine: Option<SocketAddr>,
    /// API key of the engine, if it needs one. Devices never see it.
    #[arg(long, env = "ENGINE_API_KEY", hide_env_values = true)]
    engine_key: Option<String>,
    /// Model you share. Needed only when the engine does not report what is loaded. Applies
    /// immediately. An empty value clears the choice.
    #[arg(long)]
    model: Option<String>,
    /// Share while on battery. Off by default. Applies immediately.
    #[arg(long, value_name = "true|false")]
    share_on_battery: Option<bool>,
    /// Let your own use of the model go first: requests from others wait while the engine works
    /// for you. Needs an engine that reports what it is doing. Off by default. Applies
    /// immediately.
    #[arg(long, value_name = "true|false")]
    owner_first: Option<bool>,
    /// Share only at this time of day, by the clock of this computer, for example 18:00-08:00.
    /// Applies immediately. An empty value means all day.
    #[arg(long, value_name = "FROM-TO")]
    share_hours: Option<String>,
    /// Share only on these days, for example mon,tue. A range over midnight belongs to the day
    /// it starts. Applies immediately. An empty value means every day.
    #[arg(long, value_name = "DAYS")]
    share_days: Option<String>,
    /// How many requests the engine handles at once, 4 by default. Others wait in a queue.
    #[arg(long)]
    parallel: Option<usize>,
    /// Name shown to paired devices. Defaults to the computer name.
    #[arg(long)]
    name: Option<String>,
}

// Oprávnění a limity zařízení. U limitů znamená 0 bez omezení.
#[derive(Args)]
struct PolicyArgs {
    /// Allow the device to use only this model, exactly as the engine names it. Can be repeated.
    /// Defaults to auto, whatever you share at the moment.
    #[arg(long = "model")]
    models: Vec<String>,
    /// Allow whatever you share, also under its real name.
    #[arg(long, conflicts_with = "models")]
    all_models: bool,
    /// Requests per minute, 0 for no limit.
    #[arg(long)]
    requests_per_minute: Option<u32>,
    /// Input and output tokens per day (UTC), 0 for no limit.
    #[arg(long)]
    tokens_per_day: Option<u64>,
    /// Longest single answer in tokens, 0 for no limit.
    #[arg(long)]
    max_output_tokens: Option<u64>,
    /// Requests at the same time, 2 by default.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    max_concurrent: Option<u32>,
    /// When the access ends by itself: after a time like 30d or 12h, after a day like
    /// 2027-01-31, or never. Without it, it does not end.
    #[arg(long, value_name = "WHEN", value_parser = end)]
    ends: Option<End>,
}

/// Konec přístupu, `None` znamená nikdy.
#[derive(Clone, Copy)]
struct End(Option<u64>);

fn end(text: &str) -> Result<End, String> {
    let mut policy = Policy::new(Models::auto());
    policy.set_end(text).map_err(|err| err.to_string())?;
    Ok(End(policy.ends))
}

impl PolicyArgs {
    fn models(&self) -> Option<Models> {
        match self.all_models {
            true => Some(Models::All),
            false if self.models.is_empty() => None,
            false => Some(Models::Only(self.models.iter().cloned().collect())),
        }
    }

    fn apply(&self, policy: &mut Policy) {
        if let Some(models) = self.models() {
            policy.models = models;
        }
        if let Some(limit) = self.requests_per_minute {
            policy.requests_per_minute = Some(limit).filter(|limit| *limit > 0);
        }
        if let Some(limit) = self.tokens_per_day {
            policy.tokens_per_day = Some(limit).filter(|limit| *limit > 0);
        }
        if let Some(limit) = self.max_output_tokens {
            policy.max_output_tokens = Some(limit).filter(|limit| *limit > 0);
        }
        if let Some(limit) = self.max_concurrent {
            policy.max_concurrent = limit;
        }
        if let Some(End(end)) = self.ends {
            policy.ends = end;
        }
    }
}

#[derive(Args)]
struct NetworkArgs {
    /// Never connect directly, send everything through the relay. Saved when pairing.
    #[arg(long, conflicts_with = "bind")]
    relay_only: bool,
    /// Custom certificate authority of the relay (PEM), for testing.
    #[arg(long)]
    relay_ca: Option<PathBuf>,
    /// Local UDP address for direct connections. Defaults to all interfaces.
    #[arg(long)]
    bind: Option<SocketAddr>,
}

impl NetworkArgs {
    fn options(self) -> Result<NetworkOptions> {
        Ok(NetworkOptions {
            relay_roots: match self.relay_ca {
                Some(path) => read_certificates(&path)?,
                None => Vec::new(),
            },
            relay_only: self.relay_only,
            bind: self.bind,
        })
    }
}

/// Platnost odkazu, například `30m`, `24h` nebo `7d`.
fn validity(text: &str) -> Result<Duration, String> {
    let unit = text.chars().last().unwrap_or_default();
    let minutes = match unit {
        'm' => 1,
        'h' => 60,
        'd' => DAY_MINUTES,
        _ => return Err("use minutes, hours or days, for example 30m, 24h or 7d".to_owned()),
    };
    let count: u64 = text[..text.len() - 1].parse().map_err(|_| "not a whole number".to_owned())?;
    match count.checked_mul(minutes) {
        Some(total @ 1..=MAX_VALIDITY) => Ok(Duration::from_secs(total * 60)),
        _ => Err("the shortest is 1m and the longest 30d".to_owned()),
    }
}

const DAY_MINUTES: u64 = 24 * 60;
const MAX_VALIDITY: u64 = 30 * DAY_MINUTES;

fn validity_text(validity: Duration) -> String {
    let minutes = validity.as_secs() / 60;
    let (count, unit) = match minutes {
        _ if minutes.is_multiple_of(DAY_MINUTES) => (minutes / DAY_MINUTES, "day"),
        _ if minutes.is_multiple_of(60) => (minutes / 60, "hour"),
        _ => (minutes, "minute"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    let runtime = tokio::runtime::Runtime::new().expect("cannot start the program");
    let result = runtime.block_on(run(cli));
    // Bez sítě může překlad jména webu trvat dlouho i poté, co na něj nikdo nečeká.
    runtime.shutdown_background();
    match result {
        Ok(report) => {
            report.print(json);
            ExitCode::SUCCESS
        }
        Err(err) => {
            match json {
                true => eprintln!("{}", json!({ "error": format!("{err:#}") })),
                false => eprintln!("Error: {err:#}"),
            }
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<Report> {
    if cli.json
        && matches!(
            cli.command,
            Command::Serve { .. } | Command::Connect { .. } | Command::Sandbox(_)
        )
    {
        bail!("this command keeps running and has no --json, use: dropcord status --json");
    }
    // Sandbox nemusí mít ani domovskou složku.
    if let Command::Sandbox(args) = cli.command {
        if let Some(code) = sandbox::run(args).await? {
            std::process::exit(code);
        }
        return Ok(Report::default());
    }
    let data_dir = match cli.data_dir {
        Some(dir) => dir,
        None => dirs::data_local_dir()
            .context("cannot find the data folder, use --data-dir")?
            .join("dropcord"),
    };
    let host = HostStore::new(&data_dir);
    let client = ClientStore::new(&data_dir);
    let updates = Updates::new(&data_dir);
    let mut report = Report::default();
    let out = &mut report;
    match cli.command {
        Command::Guide => {
            out.line(include_str!("guide.md").trim_end());
            out.set("guide", include_str!("guide.md"));
        }
        Command::Status => {
            // Nedostupný web nesmí zdržet zbytek, proto se obojí zjišťuje zároveň.
            let (shown, update) = tokio::join!(show_status(&host, &client, out), updates.check());
            shown?;
            show_update(update.as_ref(), out);
        }
        Command::Updates { check, notes } => {
            if let Some(check) = check {
                updates.set_enabled(check)?;
            }
            let enabled = updates.enabled();
            out.line(format!("version: {}", env!("CARGO_PKG_VERSION")));
            out.line(format!("check for new versions: {}", if enabled { "yes" } else { "no" }));
            out.set("version", env!("CARGO_PKG_VERSION"));
            out.set("check", enabled);
            let answer = match enabled {
                true => updates.check_now().await.map(Some),
                false => Ok(None),
            };
            show_update(answer.as_ref().ok().and_then(|found| found.as_ref()?.as_ref()), out);
            match answer {
                Ok(Some(None)) => out.line("this is the newest version"),
                Ok(_) => {}
                Err(err) => out.warn(err.to_string()),
            }
            if notes {
                show_notes(out);
            }
        }
        Command::Setup(args) => setup(&host, args, out).await?,
        Command::Serve { network } => serve(&host, updates, network.options()?).await?,
        Command::Pair { name, policy, valid_for } => {
            pair(&host, name, policy, valid_for, out).await?;
        }
        Command::Devices { action: None } => list_devices(&host, out)?,
        Command::Devices { action: Some(action) } => change_device(&host, action, out).await?,
        Command::Pause { minutes } => {
            let time = minutes.map(|minutes| Duration::from_secs(minutes.saturating_mul(60)));
            let paused = host.update(|settings| {
                settings.pause(time);
                Ok(settings.paused(false))
            });
            out.set("paused", paused.map_err(explain_setup)?);
            out.line(match minutes {
                Some(minutes) => {
                    format!("sharing paused, it resumes automatically in {minutes} minutes")
                }
                None => "sharing paused, resume it with: dropcord resume".to_owned(),
            });
            out.line("Answers in progress will finish.");
        }
        Command::Resume => {
            let settings = host.update(|settings| {
                settings.resume();
                Ok(settings.clone())
            });
            let paused = settings.map_err(explain_setup)?.paused(on_battery());
            out.line(paused.map_or("sharing resumed", paused_text));
            out.set("paused", paused);
        }
        Command::Model { name } => {
            let configured = || explain_setup(dropcord_core::Error::NotConfigured);
            if let Some(name) = &name {
                host.switch_model(name).await.map_err(explain_setup)?;
            }
            let settings = host.load()?.ok_or_else(configured)?;
            print_models(&settings.engine().models().await?, settings.model.as_deref(), out);
            if let Some(name) = &name {
                let kept = |policy: &Policy| {
                    !policy.models.allows(Models::AUTO) && !policy.models.allows(name)
                };
                for device in settings.devices.values().filter(|device| kept(&device.policy)) {
                    out.warn(format!(
                        "{} may only use other models, change it with: dropcord devices set",
                        device.name
                    ));
                }
            }
        }
        Command::Relays => {
            let relays = measured_relays().await;
            for (relay, load) in &relays {
                let distance = load.map_or("not responding".into(), |load| {
                    format!("{} ms away, {}% load", load.ping, load.load)
                });
                out.line(format!("{}: {relay}, {distance}", relay.short()));
                if let Some(code) = &relay.promo_code {
                    out.line(format!("  promo code from this partner: {code}"));
                }
                if let Some(link) = &relay.buy_url {
                    out.line(format!("  your own server from this partner: {link}"));
                }
            }
            if relays.is_empty() {
                out.line("no relays are offered yet, use your own");
            }
            let relays = relays.iter().map(|(relay, load)| {
                json!({ "id": relay.short(), "name": relay.name, "country": relay.country, "city": relay.city,
                    "provider": relay.provider, "address": relay.url,
                    "promo_code": relay.promo_code, "buy_url": relay.buy_url,
                    "ping": load.map(|load| load.ping), "load": load.map(|load| load.load) })
            });
            out.set("relays", relays.collect::<Vec<_>>());
            out.line(format!("services for your own relay: {RELAY_HOSTING}"));
            out.set("relay_hosting", RELAY_HOSTING);
        }
        Command::Connect { target, name, listen, network } => {
            connect(&client, target, name, listen, network.options()?).await?;
        }
        Command::Sandbox(_) => unreachable!("vyřízeno výše"),
        Command::Hosts { rename: Some(names), .. } => {
            let [name, new] = names.as_slice() else { unreachable!("clap hlídá počet") };
            client.rename(name, new)?;
            out.line(format!("{name} is now {new}"));
            out.set("name", new);
        }
        Command::Hosts { remove: Some(name), .. } => {
            let listen = client.hosts()?.get(&name).map(|saved| saved.listen);
            client.forget(&name)?;
            out.line(format!("forgot {name}"));
            out.set("removed", name);
            // Napojení na adresu, za kterou už nic není, by u agentů jen překáželo.
            for agent in Agent::ALL {
                let Some(app) = AgentSettings::find(agent).filter(|_| listen.is_some()) else {
                    continue;
                };
                match app.unconfigure(listen) {
                    Ok(true) => out.line(format!("{} no longer uses it", agent.name())),
                    Ok(false) => {}
                    Err(err) => out.warn(err.to_string()),
                }
            }
        }
        Command::Hosts { remove: None, .. } => {
            let mut hosts = Vec::new();
            for provider in ask_providers(&client).await? {
                out.line(format!(
                    "{}: {}, {}",
                    provider.name,
                    provider.address(),
                    provider.saved.relay
                ));
                out.lines(provider.limits_text().map(|limits| format!("  {limits}")));
                hosts.push(provider.data());
            }
            out.set("hosts", hosts);
            show_backup(&client, out)?;
        }
        Command::Backup { order, off } => {
            if off || !order.is_empty() {
                client.change_backup(order, None)?;
            }
            show_backup(&client, out)?;
            if off {
                out.line("switching is off, each provider has only its own address");
            } else if client.backup()?.is_none() {
                out.line("switching is off, set the order with: dropcord backup \"<first>\" \"<second>\"");
            }
        }
        Command::Usage { days } => show_usage(&host, &client, days, out)?,
        Command::Configure { app, host } => configure(&client, app, host, out)?,
        Command::Unconfigure { app, host } => {
            let from = host.clone().unwrap_or_else(|| "Dropcord".to_owned());
            let address = host.map(|host| saved_host(&client, Some(host))).transpose()?;
            let removed =
                agent_settings(app)?.unconfigure(address.map(|(_, saved)| saved.listen))?;
            out.set("removed", removed);
            out.line(match removed {
                true => format!("{} no longer uses {from}", app.name()),
                false => format!("{} was not connected", app.name()),
            });
        }
    }
    Ok(report)
}

/// Kde sdílení stojí a co s tím. Každý problém má návod, co udělat dál.
async fn show_status(store: &HostStore, client: &ClientStore, out: &mut Report) -> Result<()> {
    let mut problems = Vec::new();
    let mut problem = |what: String, fix: &str| problems.push((what, fix.to_owned()));
    let settings = store.load()?;
    let live = store.live()?;
    let providers = ask_providers(client).await?;
    let paused = settings.as_ref().and_then(|settings| settings.paused(on_battery()));
    out.set("configured", settings.is_some());
    out.set("running", live.is_some());
    out.set("paused", paused);

    if let Some(settings) = &settings {
        out.line(match (paused, &live) {
            (_, None) => "sharing: not running",
            (Some(paused), _) => paused_text(paused),
            (None, _) => "sharing: on",
        });
        let relay = live.as_ref().map(|live| &live.relay);
        let state = match relay {
            None => "not used",
            Some(RelayState::Connecting) => "connecting",
            Some(RelayState::Connected) => "connected",
            Some(RelayState::Unreachable(_)) => "not reachable",
            Some(RelayState::Denied) => "token rejected",
            Some(RelayState::Outdated) => "needs a newer Dropcord",
        };
        out.line(format!("relay: {}, {state}", settings.relay));
        show_moving(settings, out);
        out.set(
            "relay",
            json!({ "name": settings.relay.to_string(), "address": settings.relay.url(), "state": relay }),
        );
        match relay {
            Some(RelayState::Unreachable(reason)) => problem(
                format!("the relay is not reachable ({reason})"),
                "check the internet connection, Dropcord keeps trying",
            ),
            Some(RelayState::Denied) => problem(
                "the relay rejected the token".to_owned(),
                "set RELAY_TOKEN, run: dropcord setup, then restart: dropcord serve",
            ),
            Some(RelayState::Outdated) => problem(
                "this version of Dropcord is too old for the relay server".to_owned(),
                "update Dropcord, then restart: dropcord serve",
            ),
            Some(RelayState::Connecting) => problem(
                "the relay is not connected yet".to_owned(),
                "wait a few seconds and check again",
            ),
            _ => {}
        }

        let models = settings.engine().models().await;
        let shared =
            shared_models(models.as_deref().unwrap_or_default(), settings.model.as_deref());
        out.line(format!(
            "engine: {}, {}",
            settings.engine,
            if models.is_ok() { "responding" } else { "not responding" }
        ));
        if !shared.is_empty() {
            out.line(format!("shared model: {}", shared.join(", ")));
        }
        out.set("engine", json!({ "address": settings.engine, "responding": models.is_ok() }));
        out.set("shared_models", &shared);
        match &models {
            Err(err) => problem(
                err.to_string(),
                "start the engine, or give its address: dropcord setup --engine <ip:port>",
            ),
            Ok(models) if shared.is_empty() => match models.iter().any(|m| m.loaded.is_some()) {
                true => problem(
                    "no model is loaded".to_owned(),
                    "load a model in the engine, or run: dropcord model <name>",
                ),
                false => problem(
                    format!(
                        "the engine does not say which model is loaded, it knows: {}",
                        model_names(models, None).join(", ")
                    ),
                    "choose the loaded one: dropcord setup --model <name>",
                ),
            },
            Ok(_) => {}
        }

        let connected = live.as_ref().map_or(0, |live| live.connected.len());
        let waiting = settings.waiting_invites().count();
        out.line(format!(
            "devices: {}, {connected} connected, {waiting} unused links",
            settings.devices.len()
        ));
        out.set(
            "devices",
            json!({ "paired": settings.devices.len(), "connected": connected, "unused_links": waiting }),
        );
        if let Some(reason) = live.as_ref().and_then(|live| live.problem.clone()) {
            problem(reason, "fix the settings, the previous ones still apply");
        }
        match paused {
            Some(Paused::Manual { .. }) => {
                problem("sharing is paused".to_owned(), "run: dropcord resume");
            }
            Some(Paused::Schedule { .. }) => problem(
                format!("sharing is allowed only {}", settings.schedule),
                "wait, or allow it any time: dropcord setup --share-hours \"\" --share-days \"\"",
            ),
            Some(Paused::Battery) => problem(
                "the computer is on battery".to_owned(),
                "plug it in, or run: dropcord setup --share-on-battery true",
            ),
            None => {}
        }
        if live.is_none() {
            problem("sharing is not running".to_owned(), "keep this running: dropcord serve");
        }
    } else if !providers.is_empty() {
        // Počítač, který jen používá cizí modely, je připravený, když aspoň jeden funguje.
        let broken: Option<Vec<_>> = providers.iter().map(Provider::problem).collect();
        for (provider, (what, fix)) in providers.iter().zip(broken.unwrap_or_default()) {
            problem(format!("{}: {what}", provider.name), &fix);
        }
    } else {
        problem(
            "sharing is not set up".to_owned(),
            "choose a server with: dropcord relays, then run: dropcord setup --relay <id>",
        );
    }

    for provider in &providers {
        let state = match (&provider.offer, provider.problem()) {
            (Some(Offer::Model(model)), _) => model.name.clone(),
            (_, problem) => problem.map(|(what, _)| what).unwrap_or_default(),
        };
        out.line(format!("shared with you, {}: {}, {state}", provider.name, provider.address()));
        out.lines(provider.limits_text().map(|limits| format!("  {limits}")));
    }
    show_slowdowns(settings.as_ref(), live.as_ref(), &providers, out);
    out.set("providers", providers.iter().map(Provider::data).collect::<Vec<_>>());

    let ready = problems.is_empty();
    out.set("ready", ready);
    out.line(format!("ready: {}", if ready { "yes" } else { "no" }));
    for (what, fix) in &problems {
        out.line(format!("problem: {what}"));
        out.line(format!("  {fix}"));
    }
    let problems = problems.iter().map(|(what, fix)| json!({ "problem": what, "fix": fix }));
    out.set("problems", problems.collect::<Vec<_>>());
    Ok(())
}

/// Kdo ještě nezná nový relay.
fn show_moving(settings: &HostSettings, out: &mut Report) {
    let moving = settings.moving();
    out.lines(moving.iter().map(ToString::to_string));
    out.set("moving_from", moving);
}

/// Omezení na relayi, vlastní i druhé strany.
fn show_slowdowns(
    settings: Option<&HostSettings>,
    live: Option<&Live>,
    providers: &[Provider],
    out: &mut Report,
) {
    let host = settings.zip(live).map(|(settings, live)| Slowdown::of_host(settings, live));
    let mut slowdowns = host.unwrap_or_default();
    slowdowns.extend(providers.iter().flat_map(|provider| {
        let Provider { name, saved, allowance, .. } = provider;
        Slowdown::of_client(name, &saved.relay, None, allowance.as_ref())
    }));
    for (i, slowdown) in slowdowns.iter().enumerate() {
        // Sdílející počítač může být přes týž relay zároveň klientem.
        if !slowdowns[..i].contains(slowdown) {
            out.warn(slowdown_text(slowdown));
        }
    }
    out.set("relay_slowed", slowdowns);
}

fn slowdown_text(slowdown: &Slowdown) -> String {
    format!(
        "{slowdown} Your own relay server has no such limit: {OWN_RELAY} Where to rent a server for it: {RELAY_HOSTING}"
    )
}

fn show_update(update: Option<&Update>, out: &mut Report) {
    out.set("update", update);
    if let Some(update) = update {
        out.line(update_text(update));
    }
}

/// Novinky po tuto verzi, nejnovější první.
fn show_notes(out: &mut Report) {
    let mut releases = changelog();
    let current = releases.iter().position(|r| r.version == env!("CARGO_PKG_VERSION"));
    releases.drain(..current.unwrap_or(0));
    for Release { version, date, changes } in &releases {
        out.line(String::new());
        out.line(date.map_or(format!("{version}:"), |date| format!("{version}, {date}:")));
        for Change { title, text } in changes {
            out.line(title.map_or(format!("- {text}"), |title| format!("- {title}. {text}")));
        }
    }
    out.set("releases", releases);
}

fn update_text(Update { version, notes, safety, .. }: &Update) -> String {
    match safety {
        true => format!(
            "update: IMPORTANT, version {version} fixes a security problem, install it soon: {notes}"
        ),
        false => format!("update: version {version} is available: {notes}"),
    }
}

/// Uložený poskytovatel a co právě nabízí jeho místní adresa.
struct Provider {
    name: String,
    saved: SavedHost,
    /// `None`, když adresu nikdo neobsluhuje.
    offer: Option<Offer>,
    allowance: Option<Allowance>,
}

/// Zeptá se místních adres všech poskytovatelů. Samo žádné spojení s nimi nenavazuje.
async fn ask_providers(store: &ClientStore) -> Result<Vec<Provider>> {
    let hosts = store.hosts()?.into_iter();
    let asked: Vec<_> =
        hosts.map(|(name, saved)| (name, tokio::spawn(local_offer(saved.listen)), saved)).collect();
    let mut providers = Vec::new();
    for (name, answer, saved) in asked {
        let (offer, allowance) = answer.await?.unzip();
        providers.push(Provider { name, saved, offer, allowance: allowance.flatten() });
    }
    Ok(providers)
}

impl Provider {
    fn address(&self) -> String {
        format!("http://{}/v1", self.saved.listen)
    }

    /// Proč jeho model teď nejde použít a co s tím.
    fn problem(&self) -> Option<(String, String)> {
        let (what, fix) = match &self.offer {
            Some(Offer::Model(_)) => return None,
            None => (
                "not connected, nothing is running at its address".to_owned(),
                format!(
                    "open the Dropcord window, or keep this running: dropcord connect \"{}\"",
                    self.name
                ),
            ),
            Some(Offer::Unknown) => (
                "the provider does not answer".to_owned(),
                "sharing must be running on their computer, Dropcord keeps trying".to_owned(),
            ),
            Some(Offer::Nothing) => (
                "the provider has no model loaded".to_owned(),
                "wait until they load one".to_owned(),
            ),
            Some(Offer::Refused(reason)) => {
                (reason.clone(), "try again later, or ask the provider".to_owned())
            }
        };
        Some((what, fix))
    }

    /// Limity, které poskytovatel tomuto počítači nastavil.
    fn limits_text(&self) -> Option<String> {
        let allowance = self.allowance?;
        let tokens = |limit| {
            format!("{} of {} tokens today", grouped(allowance.today.tokens()), grouped(limit))
        };
        let limits = [
            allowance.tokens_per_day.map(tokens),
            allowance.requests_per_minute.map(|limit| format!("{limit} requests per minute")),
            allowance
                .max_output_tokens
                .map(|limit| format!("{} tokens per answer", grouped(limit))),
            allowance.ends.map(|end| format!("access until {}", end_text(end))),
        ];
        let limits: Vec<_> = limits.into_iter().flatten().collect();
        (!limits.is_empty()).then(|| format!("your limits: {}", limits.join(", ")))
    }

    fn data(&self) -> Value {
        let model = match &self.offer {
            Some(Offer::Model(model)) => Some(model),
            _ => None,
        };
        let (problem, fix) = self.problem().unzip();
        json!({
            "name": self.name,
            "address": self.address(),
            "relay": self.saved.relay.to_string(),
            "serving": self.offer.is_some(),
            "model": model.map(|model| &model.name),
            "context_length": model.and_then(|model| model.context),
            "problem": problem,
            "fix": fix,
            "limits": self.allowance.map(|allowance| json!({
                "tokens_per_day": allowance.tokens_per_day,
                "requests_per_minute": allowance.requests_per_minute,
                "max_output_tokens": allowance.max_output_tokens,
                "max_concurrent": allowance.max_concurrent,
                "ends": allowance.ends,
            })),
            "today": self.allowance.map(|allowance| allowance.today),
        })
    }
}

/// Názvy modelů v daném stavu načtení.
fn model_names(models: &[EngineModel], loaded: Option<bool>) -> Vec<&str> {
    models.iter().filter(|m| m.loaded == loaded).map(|m| m.name.as_str()).collect()
}

/// Nejvýš jeden, v seznamu zůstává kvůli tvaru výpisu.
fn shared_models<'a>(models: &'a [EngineModel], chosen: Option<&str>) -> Vec<&'a str> {
    EngineModel::shared(models, chosen).map(|model| model.name.as_str()).into_iter().collect()
}

async fn setup(store: &HostStore, mut args: SetupArgs, out: &mut Report) -> Result<()> {
    let first = store.load()?.is_none();
    if first && args.relay.is_none() {
        bail!(
            "the first time, give --relay, the server your devices connect through; list the free ones with: dropcord relays"
        );
    }
    if first && args.engine.is_none() {
        args.engine = Some(find_engine().await?);
    }
    let changes = args.relay.is_some()
        || args.relay_name.is_some()
        || args.relay_token.is_some()
        || args.relay_only.is_some()
        || args.engine.is_some()
        || args.engine_key.is_some()
        || args.parallel.is_some()
        || args.name.is_some();
    let relay = args.relay.as_deref().map(Relay::new).transpose()?;
    let settings = store.update_or_create(|saved| {
        let settings = match (saved.take(), &relay, args.engine) {
            (Some(settings), ..) => saved.insert(settings),
            (None, Some(relay), Some(engine)) => {
                saved.insert(HostSettings::new(computer_name(), relay.clone(), engine))
            }
            (None, ..) => return Err(dropcord_core::Error::NotConfigured),
        };
        // Token starého relaye se novému neposílá, musí se zadat znovu.
        if let Some(relay) = relay.filter(|relay| relay.url() != settings.relay.url()) {
            settings.change_relay(relay);
        }
        if args.forget_old_relay {
            settings.old_relays.clear();
        }
        if let Some(name) = args.relay_name {
            settings.relay.set_name(Some(name).filter(|name| !name.is_empty()))?;
        }
        if let Some(engine) = args.engine {
            settings.change_engine(engine);
        }
        if let Some(token) = args.relay_token {
            settings.relay.token = Some(token).filter(|token| !token.is_empty());
        }
        if let Some(model) = args.model {
            settings.model = Some(model).filter(|model| !model.is_empty());
        }
        if let Some(key) = args.engine_key {
            settings.engine_key = Some(key).filter(|key| !key.is_empty());
        }
        settings.share_on_battery = args.share_on_battery.unwrap_or(settings.share_on_battery);
        settings.owner_first = args.owner_first.unwrap_or(settings.owner_first);
        if let Some(hours) = args.share_hours {
            settings.schedule.set_hours(&hours)?;
        }
        if let Some(days) = args.share_days {
            settings.schedule.set_days(&days)?;
        }
        settings.relay_only = args.relay_only.unwrap_or(settings.relay_only);
        settings.parallel = args.parallel.unwrap_or(settings.parallel).max(1);
        settings.name = args.name.unwrap_or_else(|| settings.name.clone());
        Ok(settings.clone())
    })?;

    let yes_no = |value| if value { "yes" } else { "no" };
    out.line(format!("name: {}", settings.name));
    let has_token = settings.relay.token().is_some();
    out.line(match settings.relay.offered() {
        Some(_) => format!("relay: {}, no token needed", settings.relay),
        None => format!("relay: {}, token {}", settings.relay, yes_no(has_token)),
    });
    out.line(format!("relay only: {}", yes_no(settings.relay_only)));
    out.line(format!("share on battery: {}", yes_no(settings.share_on_battery)));
    out.line(format!("own use goes first: {}", yes_no(settings.owner_first)));
    out.line(format!("sharing allowed: {}", settings.schedule));
    out.line(format!("engine: {}, {} requests at once", settings.engine, settings.parallel));
    out.set("name", &settings.name);
    out.set(
        "relay",
        json!({ "name": settings.relay.to_string(), "address": settings.relay.url(), "has_token": has_token }),
    );
    out.set("relay_only", settings.relay_only);
    out.set("share_on_battery", settings.share_on_battery);
    out.set("owner_first", settings.owner_first);
    out.set("schedule", &settings.schedule);
    out.set("engine", settings.engine);
    out.set("parallel", settings.parallel);
    match settings.engine().models().await {
        Ok(models) => print_models(&models, settings.model.as_deref(), out),
        Err(err) => out.warn(err.to_string()),
    }
    if settings.owner_first && settings.engine().running().await.is_none() {
        out.warn("the engine does not report what it is doing, so your own use cannot go first");
    }
    show_moving(&settings, out);
    if !has_token && settings.relay.offered().is_none() {
        out.warn(
            "no relay token set, give it in RELAY_TOKEN if the relay needs one; without one, anyone can use the relay",
        );
    }
    let restart = changes && store.is_running();
    out.set("restart_needed", restart);
    if restart {
        out.line("The changes apply after you restart serve.");
    }
    Ok(())
}

async fn find_engine() -> Result<SocketAddr> {
    match Engine::find().await.as_slice() {
        [(engine, _)] => Ok(*engine),
        [] => bail!(
            "no engine with a model was found on this computer, start it and load a model, or use --engine"
        ),
        several => {
            let several = several.iter().map(|(addr, models)| {
                let loaded = model_names(models, Some(true));
                let loaded =
                    if loaded.is_empty() { "nothing".into() } else { loaded.join(" and ") };
                format!("{addr} with {loaded} loaded")
            });
            let several: Vec<_> = several.collect();
            bail!(
                "several engines are running here, choose one with --engine: {}",
                several.join(", ")
            )
        }
    }
}

fn print_models(models: &[EngineModel], chosen: Option<&str>, out: &mut Report) {
    let shared = shared_models(models, chosen);
    let idle = model_names(models, Some(false));
    let mut spare = model_names(models, Some(true));
    spare.retain(|name| !shared.contains(name));
    out.set("shared_models", &shared);
    out.set("other_models", [&spare[..], &idle, &model_names(models, None)].concat());
    if !shared.is_empty() {
        out.line(format!("shared model: {}", shared.join(", ")));
    } else if models.iter().any(|model| model.loaded.is_some()) {
        out.warn("no model is loaded, so nothing is shared yet");
    } else {
        out.warn("the engine does not say what is loaded, so nothing is shared");
        out.line("Choose a model: dropcord setup --model <name>");
        out.line(format!("Available: {}", model_names(models, None).join(", ")));
    }
    if !idle.is_empty() {
        out.line(format!("not loaded, so not shared: {}", idle.join(", ")));
    }
    if !spare.is_empty() {
        out.line(format!("loaded, but not shared: {}", spare.join(", ")));
    }
    if !spare.is_empty() || !idle.is_empty() {
        out.line("Share a different one: dropcord model <name>");
    }
}

async fn serve(store: &HostStore, updates: Updates, options: NetworkOptions) -> Result<()> {
    let host = store.start(options).await.map_err(explain_setup)?;
    println!("provider {}", host.id());
    // Skončí s programem.
    tokio::spawn(async move {
        let show = |update: Option<Update>| {
            if let Some(update) = update {
                println!("{}", update_text(&update));
            }
        };
        updates.follow(show).await;
    });
    let mut names = BTreeMap::new();
    let mut slowdowns = Vec::new();
    let mut paused = false;
    let result = print_changes(host.status(), |status| {
        if let Ok(Some(settings)) = store.load() {
            slowdowns = Slowdown::of_host(&settings, &Live::from(status));
            names.extend(settings.devices.into_iter().map(|(id, device)| (id, device.name)));
        }
        let mut lines = vec![relay_line(&status.relay)?];
        // Obnovení je zpráva jen po předchozím pozastavení.
        paused |= status.paused.is_some();
        match status.paused {
            Some(reason) => lines.push(paused_text(reason).to_owned()),
            None if paused => lines.push("sharing: on".to_owned()),
            None => {}
        }
        lines.extend(
            status
                .problem
                .iter()
                .map(|problem| format!("warning: {problem}. The previous settings still apply.")),
        );
        lines.extend(slowdowns.iter().map(slowdown_text));
        for (id, device) in &status.devices {
            let name = names.get(id).cloned().unwrap_or_else(|| short(id));
            lines.extend(device_lines(&name, device));
        }
        Ok(lines)
    })
    .await;
    host.shutdown().await?;
    result
}

async fn pair(
    store: &HostStore,
    name: String,
    args: PolicyArgs,
    valid_for: Duration,
    out: &mut Report,
) -> Result<()> {
    let settings = store.load()?.ok_or(dropcord_core::Error::NotConfigured);
    let settings = settings.map_err(explain_setup)?;
    let models = args.models().unwrap_or_else(Models::auto);
    warn_unknown_models(&settings, &models, out).await;
    let mut policy = Policy::new(models);
    args.apply(&mut policy);
    let link = store.invite(Device { name: name.clone(), policy }, valid_for)?.to_string();

    out.line(format!(
        "The link works for {} and for one device only. Send it privately:\n",
        validity_text(valid_for)
    ));
    out.line(format!("{link}\n"));
    out.line("The other side runs: dropcord connect \"<link>\"");
    out.set("name", &name);
    out.set("link", link);
    let settings = store.load()?.unwrap_or(settings);
    let expires = settings.waiting_invites().find(|invite| invite.device.name == name);
    out.set("expires_at", expires.map(|invite| invite.expires));
    out.set("valid_seconds", valid_for.as_secs());
    if !store.is_running() {
        out.warn("sharing is not running, start it with: dropcord serve");
    }
    Ok(())
}

fn list_devices(store: &HostStore, out: &mut Report) -> Result<()> {
    let settings = store.load()?.ok_or(dropcord_core::Error::NotConfigured);
    let settings = settings.map_err(explain_setup)?;
    let usage = store.usage()?;
    let live = store.live()?.unwrap_or_default();
    let mut devices = Vec::new();
    for (id, device) in &settings.devices {
        let spent = usage.get(id).copied().unwrap_or_default();
        let route = live.connected.get(id);
        out.line(format!("{} ({})", device.name, short(id)));
        if let Some(route) = route {
            out.line(format!("  connected {}", route_text(*route)));
        }
        out.line(format!("  {}", policy_text(&device.policy)));
        out.line(format!("  {}", usage_text(spent)));
        devices.push(json!({ "name": device.name, "connected": route,
            "access": policy_data(&device.policy), "today": spent }));
    }
    let mut invites = Vec::new();
    for invite in settings.waiting_invites() {
        out.line(format!("{} (link not used yet)", invite.device.name));
        out.line(format!("  {}", policy_text(&invite.device.policy)));
        invites.push(json!({ "name": invite.device.name, "expires_at": invite.expires,
            "access": policy_data(&invite.device.policy) }));
    }
    let mut expired = Vec::new();
    for invite in settings.expired_invites() {
        out.line(format!("{} (link expired, nobody used it)", invite.device.name));
        expired.push(json!({ "name": invite.device.name, "expired_at": invite.expires,
            "access": policy_data(&invite.device.policy) }));
    }
    if devices.is_empty() && invites.is_empty() {
        out.line("no devices, add one with: dropcord pair");
    }
    out.set("devices", devices);
    out.set("invites", invites);
    out.set("expired_invites", expired);
    Ok(())
}

fn show_usage(host: &HostStore, client: &ClientStore, days: u64, out: &mut Report) -> Result<()> {
    let devices = host.load()?.map(|settings| settings.devices).unwrap_or_default();
    let devices = devices.into_iter().map(|(id, device)| (id, device.name)).collect();
    let hosts = client.hosts()?.into_iter().map(|(name, saved)| (saved.host, name)).collect();
    let mut show = |title: &str, key, history: History, names: BTreeMap<EndpointId, String>| {
        out.line(format!("{title}, last {days} days:"));
        let mut rows = Vec::new();
        for Spending { who, model, usage } in &history.last(days) {
            let name = names.get(who);
            let Usage { requests, input_tokens, output_tokens } = usage;
            out.line(format!(
                "  {model}, {}: {requests} requests, {input_tokens} input and {output_tokens} output tokens",
                name.map_or("removed", String::as_str)
            ));
            rows.push(json!({ "name": name, "model": model, "requests": requests,
                "input_tokens": input_tokens, "output_tokens": output_tokens }));
        }
        if rows.is_empty() {
            out.line("  nothing");
        }
        out.set(key, rows);
    };
    show("used by your devices", "by_your_devices", host.history()?, devices);
    show("used from others", "from_others", client.history()?, hosts);
    out.set("days", days);
    Ok(())
}

async fn change_device(store: &HostStore, action: DeviceAction, out: &mut Report) -> Result<()> {
    if let DeviceAction::Set { policy, .. } = &action
        && let (Some(models), Some(settings)) = (policy.models(), store.load()?)
    {
        warn_unknown_models(&settings, &models, out).await;
    }
    let changed = store.update(|settings| {
        let mut device = |name: &str, change: &dyn Fn(&mut Policy)| {
            let device = settings.device_mut(name)?;
            change(&mut device.policy);
            Ok(Some(device.policy.clone()))
        };
        Ok(match action {
            DeviceAction::Set { name, policy } => {
                let policy = device(&name, &|saved| policy.apply(saved))?;
                let text = policy.as_ref().map(policy_text).unwrap_or_default();
                (name, text, policy)
            }
            DeviceAction::Pause { name } => {
                let policy = device(&name, &|saved| saved.paused = true)?;
                (name, "access paused".to_owned(), policy)
            }
            DeviceAction::Resume { name } => {
                let policy = device(&name, &|saved| saved.paused = false)?;
                (name, "access resumed".to_owned(), policy)
            }
            DeviceAction::Remove { name } => {
                settings.remove_device(&name)?;
                (name, "removed".to_owned(), None)
            }
        })
    });
    let (name, text, policy) = changed.map_err(explain_setup)?;
    out.line(format!("{name}: {text}"));
    out.set("name", name);
    out.set("removed", policy.is_none());
    out.set("access", policy.as_ref().map(policy_data));
    Ok(())
}

/// Odkaz z proměnné, kterou na rozdíl od příkazové řádky nevidí ostatní uživatelé počítače.
fn target_from_variable(store: &ClientStore, new: bool) -> Result<Option<String>> {
    let Some(link) = std::env::var("DROPCORD_LINK").ok().filter(|link| !link.trim().is_empty())
    else {
        return Ok(None);
    };
    let hosts = store.hosts()?.into_iter().map(|(name, saved)| (name, saved.host));
    let hosts = hosts.filter(|_| !new);
    let known = known_provider(&link, hosts).context("the variable DROPCORD_LINK")?;
    Ok(Some(known.map_or(link, |name| {
        println!("the provider from DROPCORD_LINK is already saved as {name}");
        name
    })))
}

/// Odkaz jde použít jen jednou, proto se po spárování vrací uložený název a stejný příkaz
/// funguje i po restartu.
fn known_provider(
    link: &str,
    mut hosts: impl Iterator<Item = (String, EndpointId)>,
) -> Result<Option<String>> {
    let invite: Invite = link.parse()?;
    Ok(hosts.find(|(_, host)| *host == invite.host).map(|(name, _)| name))
}

async fn connect(
    store: &ClientStore,
    target: Option<String>,
    name: Option<String>,
    listen: Option<SocketAddr>,
    options: NetworkOptions,
) -> Result<()> {
    let target = match target {
        None => target_from_variable(store, name.is_some())?,
        target => target,
    };
    let name = match target {
        Some(link) if link.trim_start().starts_with("dropcord:") => {
            let invite: Invite = link.parse()?;
            println!("pairing with {} through {}", invite.name, invite.relay);
            let name = store.pair(&invite, name, listen, &options).await?;
            println!("paired, saved as {name}");
            println!(
                "Whoever runs the model can read what you send, and a coding agent acts on its answers."
            );
            Some(name)
        }
        _ if name.is_some() => bail!("--name can only be used with an invite link"),
        name => name,
    };
    let backup = store.backup()?.filter(|_| name.is_none());
    if let Some(backup) = backup {
        return connect_backup(store, &backup, listen, &options).await;
    }
    let (name, saved) = saved_host(store, name)?;
    let mut config = store.config(&saved, &options)?;
    config.listen = listen.unwrap_or(config.listen);

    let client = Client::start(config).await?;
    println!("client {}", client.id());
    println!("local address http://{}/v1", client.local_addr());
    let addr = client.local_addr();
    offer_agents(addr, Some(&name));
    let result = print_changes(client.status(), |status| {
        // Název i relay se za běhu mohou změnit.
        let name = store.name_at(saved.listen).ok().flatten().unwrap_or_else(|| name.clone());
        let current = store.hosts().ok().and_then(|mut hosts| hosts.remove(&name));
        if let Offer::Model(model) = &status.offer {
            AgentSettings::keep_current(addr, &name, model)?;
        }
        client_lines(&name, current.as_ref().map_or(&saved.relay, |saved| &saved.relay), status)
    });
    let result = result.await;
    client.shutdown().await;
    result
}

/// Nabídne napojení agentů, kteří tuto adresu ještě nemají. Bez názvu jde o společnou.
fn offer_agents(addr: SocketAddr, name: Option<&str>) {
    let name = name.map(|name| format!(" \"{name}\"")).unwrap_or_default();
    for agent in Agent::ALL {
        if AgentSettings::find(agent).is_some_and(|app| matches!(app.connected(addr), Ok(None))) {
            println!(
                "To use it in {}, run in another window: dropcord configure {}{name}",
                agent.name(),
                agent.id()
            );
        }
    }
}

/// Připojí všechny poskytovatele ze zálohy a otevře jejich společnou adresu.
async fn connect_backup(
    store: &ClientStore,
    saved: &SavedBackup,
    listen: Option<SocketAddr>,
    options: &NetworkOptions,
) -> Result<()> {
    let hosts = store.hosts()?;
    let mut clients = Vec::new();
    for name in &saved.order {
        let host = hosts.get(name).ok_or(dropcord_core::Error::UnknownName(name.clone()))?;
        let client = Client::start(store.config(host, options)?).await?;
        println!("{name} only: http://{}/v1", client.local_addr());
        clients.push((name, client));
    }
    let backup = Backup::start(listen.unwrap_or(saved.listen)).await?;
    backup.set_sources(clients.iter().map(|(name, client)| client.source(*name)).collect());
    let addr = backup.local_addr();
    println!("local address http://{addr}/v1");
    offer_agents(addr, None);
    let result = print_changes(backup.status(), |status| {
        if let Some(model) = &status.model {
            AgentSettings::keep_current(addr, SWITCHING, model.context)?;
        }
        Ok(backup_lines(status))
    });
    let result = result.await;
    drop(backup);
    for (_, client) in clients {
        client.shutdown().await;
    }
    result
}

fn backup_lines(status: &BackupStatus) -> Vec<String> {
    let skipped = status.skipped.iter().map(|(name, reason)| format!("skipped {name}: {reason}"));
    let mut lines: Vec<_> = skipped.collect();
    match (&status.now, &status.model) {
        (Some(name), Some(model)) => {
            lines.push(format!("requests go to {name}"));
            lines.extend(offer_lines(&Offer::Model(model.clone())));
        }
        _ => lines.push("no provider can answer right now".to_owned()),
    }
    lines
}

fn show_backup(store: &ClientStore, out: &mut Report) -> Result<()> {
    let backup = store.backup()?;
    if let Some(backup) = &backup {
        let address = format!("http://{}/v1", backup.listen);
        out.line(format!("backup order: {address}, {}", backup.order.join(", then ")));
        out.set("backup", json!({ "address": address, "order": backup.order }));
    } else {
        out.set("backup", Value::Null);
    }
    Ok(())
}

fn client_lines(provider: &str, relay: &Relay, status: &ClientStatus) -> Result<Vec<String>> {
    let link = match status.host {
        HostLink::Connecting => "connecting".to_owned(),
        HostLink::Connected(route) => format!("connected {}", route_text(route)),
        HostLink::Denied => "this device is not allowed".to_owned(),
        HostLink::Unreachable => "not reachable, still trying".to_owned(),
    };
    let mut lines = vec![relay_line(&status.relay)?, format!("provider: {link}")];
    lines.extend(offer_lines(&status.offer));
    let ClientStatus { slowed, allowance, .. } = status;
    let slowdowns = Slowdown::of_client(provider, relay, *slowed, allowance.as_ref());
    lines.extend(slowdowns.iter().map(slowdown_text));
    if let Some(end) = allowance.and_then(|allowance| allowance.ends) {
        lines.push(format!("access until {}", end_text(end)));
    }
    Ok(lines)
}

/// Uložený hostitel. Bez názvu ten jediný.
fn saved_host(store: &ClientStore, name: Option<String>) -> Result<(String, SavedHost)> {
    let mut hosts = store.hosts()?;
    let name = match name {
        Some(name) => name,
        None => match hosts.keys().collect::<Vec<_>>().as_slice() {
            [name] => (*name).clone(),
            [] => bail!("no saved provider, run: dropcord connect \"<link>\""),
            _ => {
                let names: Vec<_> = hosts.into_keys().collect();
                bail!("choose a provider: {}", names.join(", "))
            }
        },
    };
    let saved = hosts.remove(&name).ok_or(dropcord_core::Error::UnknownName(name.clone()))?;
    Ok((name, saved))
}

fn agent_settings(agent: Agent) -> Result<AgentSettings> {
    let missing = || format!("{} has no settings folder here, start it once first", agent.name());
    AgentSettings::find(agent).with_context(missing)
}

fn configure(
    store: &ClientStore,
    agent: Agent,
    host: Option<String>,
    out: &mut Report,
) -> Result<()> {
    let settings = agent_settings(agent)?;
    let (name, listen) = match store.backup()?.filter(|_| host.is_none()) {
        Some(backup) => (SWITCHING.to_owned(), backup.listen),
        None => {
            let (name, saved) = saved_host(store, host.clone())?;
            (name, saved.listen)
        }
    };
    // Délku kontextu doplní běžící `connect` nebo okno, tady model neznáme.
    let connection = settings.configure(listen, &name, None)?;
    out.line(format!("{} is connected to {name}, http://{listen}/v1", agent.name()));
    let (command, model) = (connection.command(), connection.model());
    match agent {
        Agent::OpenCode => {
            let shown = match name == SWITCHING {
                true => name.clone(),
                false => format!("the model with ({name}) after it"),
            };
            out.line(format!("In OpenCode, run /models and choose {shown},"));
            out.line(format!("or run: opencode run -m {model} \"<task>\""));
        }
        Agent::Codex | Agent::ClaudeCode => {
            out.line(format!("Start it with: {command}"));
            out.line("Started without that option, it works as before.");
            out.line(
                "The context length is filled in once dropcord connect or the window is running.",
            );
        }
    }
    if agent == Agent::ClaudeCode {
        out.warn(CLAUDE_CODE_UNSUPPORTED);
    }
    let undo = host.map(|host| format!(" \"{host}\"")).unwrap_or_default();
    out.line(format!("To undo: dropcord unconfigure {}{undo}", agent.id()));
    out.line(format!("Added file: {}", connection.file().display()));
    out.set("provider", name);
    out.set("address", format!("http://{listen}/v1"));
    out.set("model", model);
    out.set("command", command);
    out.set("added_file", connection.file());
    Ok(())
}

const CLAUDE_CODE_UNSUPPORTED: &str = "Anthropic does not support Claude Code with other models, \
    so an update may break this. The cost it shows is made up, nobody bills it";

/// Překlep v názvu modelu by se jinak projevil až u druhé strany.
async fn warn_unknown_models(settings: &HostSettings, models: &Models, out: &mut Report) {
    let Models::Only(models) = models else { return };
    match settings.engine().models().await {
        Ok(offered) => {
            let offered: Vec<_> = offered.iter().map(|model| model.name.as_str()).collect();
            let known = |model: &str| model == Models::AUTO || offered.contains(&model);
            for model in models.iter().filter(|model| !known(model)) {
                out.warn(format!(
                    "the engine has no model {model}, it knows: {}",
                    offered.join(", ")
                ));
            }
        }
        Err(err) => out.warn(format!("cannot check the model names, {err}")),
    }
}

fn explain_setup(err: dropcord_core::Error) -> anyhow::Error {
    match err {
        dropcord_core::Error::NotConfigured => {
            anyhow::anyhow!("{err}, start with: dropcord setup")
        }
        err => err.into(),
    }
}

/// Do Ctrl+C vypisuje řádky stavu, které se od minula změnily.
async fn print_changes<T>(
    mut status: watch::Receiver<T>,
    mut describe: impl FnMut(&T) -> Result<Vec<String>>,
) -> Result<()> {
    let mut shown = Vec::new();
    // Čeká se na něj po celou dobu, aby se ukončení mezi dvěma změnami neztratilo.
    let mut stopped = std::pin::pin!(stopped());
    loop {
        let lines = describe(&status.borrow_and_update())?;
        for line in lines.iter().filter(|line| !shown.contains(*line)) {
            println!("{line}");
        }
        shown = lines;
        tokio::select! {
            changed = status.changed() => if changed.is_err() { return Ok(()) },
            () = &mut stopped => return Ok(()),
        }
    }
}

/// Počká na Ctrl+C, v Linuxu a macOS i na ukončení správcem služeb.
async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Odmítnutý token se sám nespraví, proto program ukončí.
fn relay_line(relay: &RelayState) -> Result<String> {
    Ok(match relay {
        RelayState::Connecting => "relay: connecting".to_owned(),
        RelayState::Connected => "relay: connected".to_owned(),
        RelayState::Unreachable(reason) => format!("relay: not reachable ({reason})"),
        RelayState::Denied => bail!("the relay rejected the token"),
        RelayState::Outdated => {
            bail!("this version of Dropcord is too old for the relay server, update Dropcord")
        }
    })
}

fn offer_lines(offer: &Offer) -> Vec<String> {
    let model = match offer {
        Offer::Unknown => return Vec::new(),
        Offer::Nothing => {
            return vec!["model: none, the provider has nothing loaded right now".to_owned()];
        }
        Offer::Refused(reason) => return vec![format!("model: not available, {reason}")],
        Offer::Model(model) => model,
    };
    let mut line = format!("model: {}", model.name);
    if let Some(context) = model.context {
        line += &format!(", context {}", grouped(context));
    }
    if let Some(effort) = &model.default_effort {
        line += &format!(", default effort {effort}");
        if !model.efforts.is_empty() {
            line += &format!(" (supports {})", model.efforts.join(", "));
        }
    }
    vec![line, format!("model name for your apps: {}", model.id)]
}

/// Číslo s čárkami po třech číslicích.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let groups: Vec<_> = digits.as_bytes().rchunks(3).rev().map(String::from_utf8_lossy).collect();
    groups.join(",")
}

fn paused_text(paused: Paused) -> &'static str {
    match paused {
        Paused::Manual { until: Some(_) } => "sharing: paused for a while",
        Paused::Manual { until: None } => "sharing: paused until you resume it",
        Paused::Schedule { .. } => "sharing: paused by the schedule",
        Paused::Battery => "sharing: paused, the computer is on battery",
    }
}

fn device_lines(name: &str, device: &DeviceStatus) -> Vec<String> {
    let mut lines = vec![match device.route {
        Some(route) => format!("{name}: connected {}", route_text(route)),
        None => format!("{name}: disconnected"),
    }];
    if device.usage != Usage::default() {
        lines.push(format!("{name}: {}", usage_text(device.usage)));
    }
    lines
}

fn policy_text(policy: &Policy) -> String {
    let mut parts = vec![match &policy.models {
        Models::All => "all loaded models".to_owned(),
        models if *models == Models::auto() => "the loaded model (auto)".to_owned(),
        Models::Only(models) => {
            format!("models {}", models.iter().cloned().collect::<Vec<_>>().join(", "))
        }
    }];
    let limits = [
        (policy.requests_per_minute.map(u64::from), "requests per minute"),
        (policy.tokens_per_day, "tokens per day"),
        (policy.max_output_tokens, "tokens per answer"),
        (Some(policy.max_concurrent.into()), "at once"),
    ];
    parts.extend(
        limits.iter().filter_map(|(limit, what)| limit.map(|limit| format!("{limit} {what}"))),
    );
    if let Some(end) = policy.ends {
        let ends = if policy.has_ended() { "ENDED" } else { "until" };
        parts.push(format!("{ends} {}", end_text(end)));
    }
    if policy.paused {
        parts.push("PAUSED".to_owned());
    }
    parts.join(" | ")
}

fn policy_data(policy: &Policy) -> Value {
    json!({
        "models": match &policy.models {
            Models::All => json!("all"),
            Models::Only(models) => json!(models),
        },
        "requests_per_minute": policy.requests_per_minute,
        "tokens_per_day": policy.tokens_per_day,
        "max_output_tokens": policy.max_output_tokens,
        "max_concurrent": policy.max_concurrent,
        "paused": policy.paused,
        "ends": policy.ends,
        "ended": policy.has_ended(),
    })
}

fn usage_text(usage: Usage) -> String {
    format!(
        "today: {} requests, {} input and {} output tokens",
        usage.requests, usage.input_tokens, usage.output_tokens
    )
}

fn short(id: &EndpointId) -> String {
    id.to_string().chars().take(10).collect()
}

fn route_text(route: Route) -> &'static str {
    match route {
        Route::Direct => "directly",
        Route::Relay => "through the relay",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validity_is_read_and_bounded() {
        let text = |text| validity(text).map(validity_text);
        assert_eq!(text("30m").unwrap(), "30 minutes");
        assert_eq!(text("1h").unwrap(), "1 hour");
        assert_eq!(text("48h").unwrap(), "2 days");
        assert_eq!(text("30d").unwrap(), "30 days");
        for wrong in ["", "10", "0m", "31d", "-1h", "1 d", "h", "7dní", "99999999999999999999d"] {
            assert!(text(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn link_in_a_variable_pairs_only_once() {
        // Vymyšlený odkaz, tajemství je řada čísel.
        let link = "dropcord://pair#1.eyJuIjoiVGVzdCIsImgiOiIxMXFZQVlLeENyZlZTXzdUeVdRSE9nN2hjdlBhcG\
            lNbHJ3SWFhUGNIVVJvIiwiciI6Imh0dHBzOi8vcmVsYXkuZXhhbXBsZS5vcmcvIiwicyI6IkFBRUNBd1FGQmdjSUNRb0xEQTBPRHcifQ";
        let host = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        let host: EndpointId = host.parse().unwrap();
        let saved = |host| [("Kancelář".to_owned(), host)].into_iter();
        let known = known_provider(link, saved(host)).unwrap();
        assert_eq!(known.as_deref(), Some("Kancelář"));
        assert_eq!(known_provider(link, std::iter::empty()).unwrap(), None);
        assert!(known_provider("Kancelář", saved(host)).is_err());
    }
}
