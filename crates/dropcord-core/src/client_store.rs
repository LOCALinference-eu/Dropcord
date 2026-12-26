//! Uložení hostitelé na straně klienta.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
};

use data_encoding::HEXLOWER;
use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};

use crate::{
    AgentSettings, ClientConfig, Error, History, Invite, NetworkOptions, Relay, Result,
    file::JsonFile,
    history::Days,
    pairing::{check_name, redeem},
};

const FIRST_PORT: u16 = 11435;

/// Spárovaný hostitel, jak je uložený v `client.json`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedHost {
    pub host: EndpointId,
    pub relay: Relay,
    #[serde(default)]
    pub relay_only: bool,
    /// Místní adresa pro aplikace.
    pub listen: SocketAddr,
    /// Každý hostitel má vlastní klíč klienta. Hostitelé tak nepoznají, že jde o stejný
    /// počítač, a klienti pro různé hostitele mohou běžet současně.
    key: String,
}

impl SavedHost {
    fn is(&self, host: EndpointId, key: &SecretKey) -> bool {
        self.host == host && self.key == HEXLOWER.encode(&key.to_bytes())
    }

    fn config(&self, store: ClientStore, options: &NetworkOptions) -> Result<ClientConfig> {
        self.relay.check()?;
        let key = HEXLOWER.decode(self.key.as_bytes()).ok();
        let key: [u8; 32] =
            key.and_then(|key| key.try_into().ok()).ok_or(Error::Invite("has a damaged key"))?;
        Ok(ClientConfig {
            key: SecretKey::from_bytes(&key),
            network: options.network(&self.relay, self.relay_only),
            host: self.host,
            listen: self.listen,
            store: Some(store),
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientSettings {
    hosts: BTreeMap<String, SavedHost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backup: Option<SavedBackup>,
}

/// Společná adresa pro víc poskytovatelů.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedBackup {
    /// Místní adresa pro aplikace.
    pub listen: SocketAddr,
    /// Názvy poskytovatelů, od prvního. Jsou tu jen ti, které uživatel výslovně povolil.
    pub order: Vec<String>,
}

/// Složka s nastavením klienta.
#[derive(Clone)]
pub struct ClientStore {
    dir: PathBuf,
}

impl ClientStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn hosts(&self) -> Result<BTreeMap<String, SavedHost>> {
        Ok(self.settings().load()?.unwrap_or_default().hosts)
    }

    pub fn backup(&self) -> Result<Option<SavedBackup>> {
        Ok(self.settings().load()?.unwrap_or_default().backup)
    }

    /// Určí, kdo se smí navzájem zastoupit a v jakém pořadí. Prázdné pořadí zálohu vypne.
    pub fn set_backup(&self, order: Vec<String>) -> Result<Option<SavedBackup>> {
        self.settings().update(|settings| {
            let settings = settings.get_or_insert_default();
            if let Some(name) = order.iter().find(|name| !settings.hosts.contains_key(*name)) {
                return Err(Error::UnknownName(name.clone()));
            }
            let different: BTreeSet<_> = order.iter().collect();
            if !order.is_empty() && (different.len() < 2 || different.len() != order.len()) {
                return Err(Error::BackupOrder);
            }
            settings.backup = (!order.is_empty()).then(|| SavedBackup {
                listen: settings
                    .backup
                    .as_ref()
                    .map_or_else(|| free_address(settings), |b| b.listen),
                order,
            });
            Ok(settings.backup.clone())
        })
    }

    /// [`ClientStore::set_backup`], které navíc upraví agenty: po zapnutí jim k zapojeným
    /// poskytovatelům přidá společnou adresu, po vypnutí ji zase odebere. `context` je délka
    /// kontextu na nové adrese.
    pub fn change_backup(&self, order: Vec<String>, context: Option<u64>) -> Result<()> {
        let before = self.backup()?;
        self.set_backup(order)?;
        self.reconnect_agents(before, context)
    }

    /// [`ClientStore::remove`], které agenty ze zrušené společné adresy nechá u toho, kdo zbyl.
    pub fn forget(&self, name: &str) -> Result<()> {
        let before = self.backup()?;
        self.remove(name)?;
        self.reconnect_agents(before, None)
    }

    fn reconnect_agents(&self, before: Option<SavedBackup>, context: Option<u64>) -> Result<()> {
        let hosts = self.hosts()?;
        let address = |name: &String| hosts.get(name).map(|saved| saved.listen);
        if let Some(after) = self.backup()? {
            // Při změně pořadí už rozhodl uživatel, komu ji nechá.
            if before.is_some() {
                return Ok(());
            }
            let providers: Vec<_> = after.order.iter().filter_map(address).collect();
            AgentSettings::add_common(&providers, after.listen, context)
        } else if let Some(before) = before {
            let left = |name: String| Some((address(&name)?, name));
            let providers: Vec<_> = before.order.into_iter().filter_map(left).collect();
            AgentSettings::remove_common(before.listen, &providers, context)
        } else {
            Ok(())
        }
    }

    /// Nastavení pro spojení s uloženým hostitelem.
    pub fn config(&self, saved: &SavedHost, options: &NetworkOptions) -> Result<ClientConfig> {
        saved.config(self.clone(), options)
    }

    /// Kolik čeho tento počítač od koho čerpal za posledních 90 dní, podle údajů hostitelů.
    pub fn history(&self) -> Result<History> {
        Ok(self.history_file().load()?.unwrap_or_default())
    }

    /// Relay uložený u hostitele. Tentýž hostitel může být uložený vícekrát, pokaždé s jiným klíčem.
    pub(crate) fn relay(&self, host: EndpointId, key: &SecretKey) -> Result<Option<Relay>> {
        let hosts = self.hosts()?.into_values();
        Ok(hosts.into_iter().find(|saved| saved.is(host, key)).map(|saved| saved.relay))
    }

    pub(crate) fn save_relay(
        &self,
        host: EndpointId,
        key: &SecretKey,
        relay: &Relay,
    ) -> Result<()> {
        self.settings().update(|settings| {
            let hosts = settings.get_or_insert_default().hosts.values_mut();
            for saved in hosts.filter(|saved| saved.is(host, key)) {
                saved.relay = relay.clone();
            }
            Ok(())
        })
    }

    pub(crate) fn save_spent(&self, host: EndpointId, days: Days) -> Result<()> {
        let mut history = self.history()?;
        let before = history.clone();
        history.replace(host, days.clone());
        if history == before {
            return Ok(());
        }
        // Zapisovat může víc spojení najednou, proto se změna provede znovu pod zámkem.
        self.history_file().update(|saved| {
            saved.get_or_insert_default().replace(host, days);
            Ok(())
        })
    }

    fn history_file(&self) -> JsonFile<History> {
        JsonFile::new(self.dir.join("used.json"))
    }

    /// Uplatní pozvánku a uloží hostitele. Vrátí název, pod kterým ho uložil.
    ///
    /// Bez `name` se použije název od hostitele, bez `listen` první volný port od 11435.
    pub async fn pair(
        &self,
        invite: &Invite,
        name: Option<String>,
        listen: Option<SocketAddr>,
        options: &NetworkOptions,
    ) -> Result<String> {
        // Vše, co může selhat, předem: pozvánku jde použít jen jednou.
        let hosts = self.hosts()?;
        if let Some(name) = &name {
            check_name(name)?;
            if hosts.contains_key(name) {
                return Err(Error::NameTaken(name.clone()));
            }
        }
        if let Some(listen) = listen.filter(|listen| !listen.ip().is_loopback()) {
            return Err(Error::NotLoopback(listen));
        }
        self.settings().update(|settings| {
            settings.get_or_insert_default();
            Ok(())
        })?;

        let key = SecretKey::generate();
        let network = options.network(&invite.relay, false);
        redeem(invite, key.clone(), &network).await?;
        self.settings().update(|settings| {
            let settings = settings.get_or_insert_default();
            let name = free_name(&settings.hosts, name.as_deref().unwrap_or(&invite.name));
            let saved = SavedHost {
                host: invite.host,
                relay: invite.relay.clone(),
                relay_only: options.relay_only,
                listen: listen.unwrap_or_else(|| free_address(settings)),
                key: HEXLOWER.encode(&key.to_bytes()),
            };
            settings.hosts.insert(name.clone(), saved);
            Ok(name)
        })
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.settings().update(|settings| {
            let settings = settings.get_or_insert_default();
            let removed = settings.hosts.remove(name);
            removed.ok_or_else(|| Error::UnknownName(name.to_owned()))?;
            if let Some(backup) = &mut settings.backup {
                backup.order.retain(|other| other != name);
            }
            // Jediný poskytovatel nemá koho zastoupit.
            settings.backup.take_if(|backup| backup.order.len() < 2);
            Ok(())
        })
    }

    fn settings(&self) -> JsonFile<ClientSettings> {
        JsonFile::new(self.dir.join("client.json"))
    }
}

fn free_name(hosts: &BTreeMap<String, SavedHost>, wanted: &str) -> String {
    let numbered = (2..).map(|number| format!("{wanted} {number}"));
    let mut names = std::iter::once(wanted.to_owned()).chain(numbered);
    names.find(|name| !hosts.contains_key(name)).expect("číslování nekončí")
}

fn free_address(settings: &ClientSettings) -> SocketAddr {
    let addresses = || {
        let hosts = settings.hosts.values().map(|host| host.listen);
        hosts.chain(settings.backup.as_ref().map(|backup| backup.listen))
    };
    let used = |port: &u16| addresses().any(|address| address.port() == *port);
    let port = (FIRST_PORT..).find(|port| !used(port)).unwrap_or(0);
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}
