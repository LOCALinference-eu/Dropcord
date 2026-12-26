//! Klient pro jednorázové prostředí, například sandbox kódovacího agenta.
//!
//! Nic neukládá. Vše, co potřebuje, je v odkazu, takže stejný odkaz funguje i v dalším
//! čerstvém sandboxu. Vlastní výpisy jdou na chybový výstup, standardní patří agentovi.

use std::{net::SocketAddr, process::ExitStatus, time::Duration};

use anyhow::{Context, Result, bail};
use clap::Args;
use dropcord_core::{
    Agent, AgentSettings, Client, ClientStatus, HostLink, Invite, LastModel, Offer, RelayState,
};
use tokio::{process::Command, time::timeout};

use crate::{NetworkArgs, client_lines, parse_agent, print_changes};

#[derive(Args)]
pub struct SandboxArgs {
    /// Invite link. Use the variable, the command line is visible in the process list.
    #[arg(env = "DROPCORD_LINK", hide_env_values = true)]
    link: String,
    /// Local address for the agent.
    #[arg(long, default_value = "127.0.0.1:11435")]
    listen: SocketAddr,
    /// Connect an agent in this sandbox to the model: opencode, codex or claude.
    /// Can be repeated.
    #[arg(long = "app", value_name = "APP", value_parser = parse_agent)]
    apps: Vec<Agent>,
    /// How many seconds to wait for the model.
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..))]
    wait: u64,
    #[command(flatten)]
    network: NetworkArgs,
    /// Command to run once the model is ready, for example: -- opencode run "<task>".
    /// Without it, the connection stays open until stopped.
    #[arg(last = true)]
    command: Vec<String>,
}

/// Vrátí návratový kód spuštěného příkazu.
pub async fn run(args: SandboxArgs) -> Result<Option<i32>> {
    let invite: Invite = args.link.parse()?;
    eprintln!("connecting to {} through {}", invite.name, invite.relay);
    let client = Client::start(invite.temporary(args.listen, &args.network.options()?).await?);
    let client = client.await?;
    let result = serve(&client, &invite, &args.apps, args.wait, &args.command).await;
    client.shutdown().await;
    result
}

async fn serve(
    client: &Client,
    invite: &Invite,
    apps: &[Agent],
    wait: u64,
    command: &[String],
) -> Result<Option<i32>> {
    let base = format!("http://{}/v1", client.local_addr());
    let mut status = client.status();
    let ready = status.wait_for(|status| matches!(status.offer, Offer::Model(_)));
    let (model, last) = match timeout(Duration::from_secs(wait), ready).await {
        Ok(Ok(status)) => match &status.offer {
            Offer::Model(model) => (
                format!("{}, name for your apps: {}", model.name, model.id),
                LastModel::from(model),
            ),
            _ => unreachable!("čeká se na model"),
        },
        _ => bail!("{} after {wait} seconds", missing(&client.status().borrow())),
    };
    eprintln!("ready: {model}, address {base}");
    for &agent in apps {
        let name = agent.name();
        let settings = AgentSettings::expected(agent)
            .with_context(|| format!("cannot find the home folder for {name}"))?;
        let connection =
            settings.configure_first(client.local_addr(), &invite.name, last.clone())?;
        match agent {
            Agent::OpenCode => eprintln!("OpenCode can use the model {}", connection.model()),
            _ => eprintln!("{name} uses the model when started with: {}", connection.command()),
        }
    }
    let [program, arguments @ ..] = command else {
        print_changes(client.status(), |status| client_lines(&invite.name, &invite.relay, status))
            .await?;
        return Ok(None);
    };

    let mut child = Command::new(program);
    child.args(arguments).env_remove("DROPCORD_LINK");
    child.env("OPENAI_BASE_URL", &base).env("OPENAI_API_KEY", "dropcord");
    // S proxy v prostředí by agent hledal i místní adresu přes ni.
    for name in ["NO_PROXY", "no_proxy"] {
        let own = std::env::var(name).ok().filter(|hosts| !hosts.is_empty());
        let hosts = own.into_iter().chain(["127.0.0.1".to_owned(), "localhost".to_owned()]);
        child.env(name, hosts.collect::<Vec<_>>().join(","));
    }
    let mut child = child.spawn().with_context(|| format!("cannot run {program}"))?;
    let status = tokio::select! {
        status = child.wait() => status?,
        () = terminated() => {
            child.kill().await?;
            child.wait().await?
        }
    };
    Ok(Some(exit_code(status)))
}

/// Proč model není. Agent podle toho pozná, co má opravit.
fn missing(status: &ClientStatus) -> String {
    match (&status.host, &status.offer) {
        (HostLink::Denied, _) => "the provider removed this device, ask for a new link".into(),
        (HostLink::Connected(_), Offer::Refused(reason)) => {
            format!("the model is not available, {reason},")
        }
        (HostLink::Connected(_), _) => "the provider still has no model loaded".into(),
        _ if status.relay != RelayState::Connected => {
            "the relay server is still not reachable".into()
        }
        _ => {
            "the provider is still not reachable, sharing must be running on their computer,".into()
        }
    }
}

/// Ctrl+C dostane i spuštěný příkaz a rozhodne sám. Ukončení správcem se musí předat.
async fn terminated() {
    #[cfg(unix)]
    let mut terminate =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    loop {
        #[cfg(unix)]
        if let Some(terminate) = &mut terminate {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => continue,
                _ = terminate.recv() => return,
            }
        }
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}
