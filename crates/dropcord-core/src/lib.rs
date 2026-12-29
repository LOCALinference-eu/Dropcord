//! Jádro Dropcordu, společné pro příkazovou řádku i desktopovou aplikaci.
//!
//! [`Host`] zpřístupní inferenční engine povoleným zařízením v mezích jejich [`Policy`],
//! [`Client`] otevře místní port, který k němu vede. Obě strany běží na pozadí a svůj stav
//! hlásí přes [`tokio::sync::watch`], takže uživatelské rozhraní jen čte stav a volá metody.
//!
//! [`HostStore`] a [`ClientStore`] k tomu přidávají uložené nastavení a párování přes
//! [`Invite`]. Knihovna sama nic nevypisuje.

mod activity;
mod agents;
mod backup;
mod changelog;
mod client;
mod client_store;
mod disclosure;
mod effort;
mod file;
mod forward;
mod gateway;
mod history;
mod host;
mod host_store;
mod key;
mod limits;
mod models;
mod network;
mod pairing;
mod pause;
mod relay;
mod relay_load;
mod request;
mod schedule;
mod served;
mod slowdown;
mod switch;
mod update_file;
mod updates;
mod usage;

use std::path::PathBuf;

pub use agents::{Agent, AgentSettings, Connection, LastModel, SWITCHING};
pub use backup::{Backup, BackupStatus, Source};
pub use changelog::{Change, Release, changelog};
pub use client::{Client, ClientConfig, ClientStatus, HostLink};
pub use client_store::{ClientStore, SavedBackup, SavedHost};
pub use gateway::Engine;
pub use history::{History, Spending};
pub use host::{DeviceStatus, Host, HostConfig, HostStatus};
pub use host_store::{
    Device, HostSettings, HostStore, Live, Moving, OldRelay, PendingInvite, StoredHost,
    computer_name,
};
pub use iroh::{EndpointId, RelayConfig, RelayUrl, SecretKey};
pub use key::load_or_create_key;
pub use limits::{Allowance, Models, Policy, Usage};
pub use models::EngineModel;
pub use network::{Network, NetworkOptions, RelayState, Route, Transport, read_certificates};
pub use pairing::Invite;
pub use pause::{Pause, Paused, on_battery};
pub use relay::{OWN_RELAY, OfferedRelay, RELAY_HOSTING, RELAY_TERMS, Relay, offered_relays};
pub use relay_load::{RelayLoad, Slowed, measured_relays};
pub use schedule::{Schedule, end_text};
pub use served::{Offer, ServedModel, local_offer};
pub use slowdown::{Notices, Slowdown};
pub use switch::Switching;
pub use update_file::{DownloadedUpdate, can_check_updates, download_update};
pub use updates::{News, Update, Updates, report_address};

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("cannot use key {}: {source}", path.display())]
    Key { path: PathBuf, source: std::io::Error },
    #[error("cannot load certificate {}: {reason}", path.display())]
    Certificate { path: PathBuf, reason: String },
    #[error("cannot open a network connection: {0}")]
    Network(String),
    #[error("local address {0} is not on the loopback interface")]
    NotLoopback(std::net::SocketAddr),
    #[error("cannot listen on {addr}: {source}")]
    Listen { addr: std::net::SocketAddr, source: std::io::Error },
    #[error("cannot use settings in {}: {reason}", path.display())]
    Settings { path: PathBuf, reason: String },
    #[error("{} was not created by Dropcord or was edited, so it was left unchanged", .0.display())]
    ForeignFile(PathBuf),
    #[error("sharing is not set up yet")]
    NotConfigured,
    #[error("sharing with these settings is already running")]
    AlreadyRunning,
    #[error("cannot use the name {0:?}, it must have 1 to 64 characters and no hidden characters")]
    Name(String),
    #[error("our website did not answer, check your internet connection and try again")]
    NoAnswerFromWeb,
    #[error("the name {0:?} is already used")]
    NameTaken(String),
    #[error("there is nothing named {0:?}")]
    UnknownName(String),
    #[error("a backup needs at least two different providers")]
    BackupOrder,
    #[error("relay {0} must use https, otherwise its token would be readable on the network")]
    InsecureRelay(RelayUrl),
    #[error("relay {0:?} is neither an offered server nor an address starting with https://")]
    UnknownRelay(String),
    #[error("cannot read the schedule, {0}")]
    Schedule(&'static str),
    #[error("cannot read the end of access, {0}")]
    End(&'static str),
    #[error("the invite link {0}")]
    Invite(&'static str),
    #[error("the invite link is no longer valid, ask for a new one")]
    InviteRefused,
    #[error("the provider is not reachable, sharing must be running on their computer")]
    HostUnreachable,
    #[error(
        "cannot reach the relay server {0}. Check the internet connection. A firewall must allow \
         HTTPS to this server, and if the network uses a proxy, set HTTPS_PROXY"
    )]
    RelayUnreachable(String),
    #[error("this needs OpenCode 2, you have version {0}. Update OpenCode first")]
    OldOpenCode(String),
    #[error("the relay rejected the token")]
    RelayDenied,
    #[error("this version of Dropcord is too old for the relay server {0}, update Dropcord")]
    Outdated(String),
    #[error("the provider could not finish pairing")]
    PairingFailed,
    #[error("cannot download the update, {0}")]
    Update(&'static str),
    #[error("the engine at {0} is not responding correctly")]
    Engine(std::net::SocketAddr),
    #[error("this engine does not load models on request. Load the model in the engine itself")]
    CannotLoad,
    #[error("the engine did not load the model: {0}")]
    ModelNotLoaded(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
