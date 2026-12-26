//! Napojení kódovacích agentů na místní adresu klienta.
//!
//! Každé napojení je jeden vlastní soubor, takže agent může používat modely od víc
//! poskytovatelů vedle sebe a připojení dalšího nic nepřepíše. Nastavení uživatele zůstává beze
//! změny a vrácení je smazání toho souboru. OpenCode soubory načítá samo a údaje o modelu čte
//! průběžně, Codex a Claude Code je použijí, jen když se jimi spustí, a délku kontextu v nich
//! obnovuje [`AgentSettings::keep_current`].

use std::{
    io::ErrorKind,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result, ServedModel, models::UNKNOWN_CONTEXT};

const MARK: &str = "Created by Dropcord, do not edit. ";

/// Označení prvního napojení. Další mají navíc název poskytovatele, například `dropcord-office`.
const FIRST: &str = "dropcord";

/// Jak se agentům představí společná adresa víc poskytovatelů.
pub const SWITCHING: &str = "Automatic switching";

/// Co se o modelu ví naposledy. Agent to ukazuje, i když poskytovatel zrovna není dostupný.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastModel {
    /// Skutečný název. Společná adresa ho nemá, pokaždé může odpovědět někdo jiný.
    pub name: Option<String>,
    /// Délka kontextu v tokenech.
    pub context: Option<u64>,
}

impl From<&ServedModel> for LastModel {
    fn from(model: &ServedModel) -> Self {
        Self { name: Some(model.name.clone()), context: model.context }
    }
}

impl From<Option<u64>> for LastModel {
    fn from(context: Option<u64>) -> Self {
        Self { name: None, context }
    }
}

/// Agent, kterého umíme napojit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    OpenCode,
    Codex,
    ClaudeCode,
}

impl Agent {
    pub const ALL: [Self; 3] = [Self::OpenCode, Self::Codex, Self::ClaudeCode];

    /// Označení pro příkazy.
    pub fn id(self) -> &'static str {
        match self {
            Self::OpenCode => "opencode",
            Self::Codex => "codex",
            Self::ClaudeCode => "claude",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OpenCode => "OpenCode",
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
        }
    }

    /// Čím vlastní soubor začíná. Hned za tím je kontrolní součet.
    fn header(self) -> String {
        match self {
            Self::OpenCode => format!("// {MARK}"),
            Self::Codex => format!("# {MARK}"),
            Self::ClaudeCode => format!("{{\n  \"dropcord\": \"{MARK}"),
        }
    }

    /// Jak se jmenuje soubor napojení s označením `id`.
    fn file(self, id: &str) -> String {
        match self {
            Self::OpenCode => format!("{id}.js"),
            Self::Codex => format!("{id}.config.toml"),
            Self::ClaudeCode => format!("{id}.json"),
        }
    }

    /// Označení napojení podle názvu souboru. `None`, když podle názvu není náš.
    fn id_of(self, file: &str) -> Option<&str> {
        let id = file.strip_suffix(&self.file(""))?;
        (id == FIRST || id.strip_prefix(FIRST)?.starts_with('-')).then_some(id)
    }

    fn write(self, id: &str, name: &str, addr: SocketAddr, last: &LastModel) -> String {
        let context = last.context.unwrap_or(UNKNOWN_CONTEXT);
        let base = format!("http://{addr}/v1");
        let content = match self {
            Self::OpenCode => {
                // Názvy určuje poskytovatel, proto se vkládají až nakonec, jako JSON a tak, aby
                // jeden nemohl změnit místo pro druhý.
                let last = serde_json::to_string(last).expect("jednoduché údaje jdou zapsat");
                let name = serde_json::Value::from(name).to_string();
                let file = include_str!("agents/opencode.js")
                    .replace("BASE_URL", &base)
                    .replace("PROVIDER_ID", id)
                    .replace("\"LAST_MODEL\"", &last)
                    .replacen("\"PROVIDER_NAME\"", &name, 1);
                format!("{addr}\n{file}")
            }
            Self::Codex => {
                let file = include_str!("agents/codex.toml")
                    .replace("BASE_URL", &base)
                    .replace("PROFILE", id)
                    .replace("\"PROVIDER_NAME\"", &shown(name).to_string())
                    .replace("CONTEXT", &context.to_string());
                format!("{addr}\n{file}")
            }
            Self::ClaudeCode => {
                // Bez délky by počítal s milionem tokenů. Na odpověď si nechává 32 000, což by
                // u malého modelu zabralo většinu místa.
                let file = include_str!("agents/claude.json")
                    .replace("ROOT_URL", &format!("http://{addr}"))
                    .replace("\"CONTEXT\"", &format!("\"{context}\""))
                    .replace("\"PROVIDER_NAME\"", &shown(name).to_string())
                    .replace("\"OUTPUT\"", &format!("\"{}\"", (context / 4).min(32_000)));
                format!("{addr}\",\n{file}")
            }
        };
        format!("{}{} {content}", self.header(), checksum(&content))
    }

    /// Co je o modelu zapsané v souboru.
    fn last(self, content: &str) -> LastModel {
        if self == Self::OpenCode {
            let line = content.lines().find_map(|line| line.strip_prefix("const last = "));
            return line.and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
        }
        self.context(content).into()
    }

    fn context(self, content: &str) -> Option<u64> {
        let (_, rest) = content.split_once(match self {
            Self::OpenCode => return None,
            Self::Codex => "\nmodel_context_window = ",
            Self::ClaudeCode => "\"CLAUDE_CODE_MAX_CONTEXT_TOKENS\": \"",
        })?;
        rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
    }

    /// Adresa ze souboru, pokud je přesně takový, jak ho zapsala některá verze Dropcordu.
    fn read(self, file: &str) -> Option<SocketAddr> {
        let rest = file.strip_prefix(&self.header())?;
        let (sum, content) = rest.split_once(' ')?;
        let addr = content.split(['\n', '"']).next()?;
        (sum == checksum(content)).then(|| addr.parse().ok())?
    }
}

/// Nastavení agenta u tohoto uživatele.
#[derive(Clone, Debug)]
pub struct AgentSettings {
    agent: Agent,
    dir: PathBuf,
}

impl AgentSettings {
    /// Najde nastavení agenta. `None`, když ho uživatel nemá.
    pub fn find(agent: Agent) -> Option<Self> {
        Self::expected(agent).filter(|settings| settings.dir.is_dir())
    }

    /// Kde nastavení bude, i když agent ještě neběžel.
    pub fn expected(agent: Agent) -> Option<Self> {
        let set = |name| std::env::var_os(name).filter(|dir| !dir.is_empty()).map(PathBuf::from);
        let home = |dir| Some(std::env::home_dir()?.join(dir));
        let dir = match agent {
            Agent::OpenCode => set("XDG_CONFIG_HOME").or_else(|| home(".config"))?.join("opencode"),
            Agent::Codex => set("CODEX_HOME").or_else(|| home(".codex"))?,
            Agent::ClaudeCode => set("CLAUDE_CONFIG_DIR").or_else(|| home(".claude"))?,
        };
        Some(Self::new(agent, dir))
    }

    /// Použije zadanou složku s nastavením agenta.
    pub fn new(agent: Agent, dir: impl Into<PathBuf>) -> Self {
        Self { agent, dir: dir.into() }
    }

    /// Složka se soubory napojení.
    fn folder(&self) -> PathBuf {
        match self.agent {
            Agent::OpenCode => self.dir.join("plugins"),
            Agent::Codex | Agent::ClaudeCode => self.dir.clone(),
        }
    }

    /// Všechna napojení. Soubor, který se jmenuje jako náš, ale Dropcord ho nevytvořil nebo ho
    /// někdo upravil, je chyba.
    pub fn connections(&self) -> Result<Vec<Connection>> {
        self.read()?
            .into_iter()
            .map(|(path, found)| found.ok_or(Error::ForeignFile(path)))
            .collect()
    }

    /// Napojení na `addr`.
    pub fn connected(&self, addr: SocketAddr) -> Result<Option<Connection>> {
        Ok(self.connections()?.into_iter().find(|connection| connection.addr == addr))
    }

    /// Soubory s naším názvem, první napojení první. `None` je soubor, který není náš.
    fn read(&self) -> Result<Vec<(PathBuf, Option<Connection>)>> {
        let folder = self.folder();
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(failed(&folder, &err)),
        };
        let mut files = Vec::new();
        for entry in entries {
            let path = entry.map_err(|err| failed(&folder, &err))?.path();
            let file = path.file_name().and_then(|file| file.to_str());
            let Some(id) = file.and_then(|file| self.agent.id_of(file)).map(str::to_owned) else {
                continue;
            };
            let content = match std::fs::read_to_string(&path) {
                Ok(content) => content,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) if err.kind() == ErrorKind::InvalidData => String::new(),
                Err(err) => return Err(failed(&path, &err)),
            };
            let found = self.agent.read(&content).map(|addr| Connection {
                agent: self.agent,
                id,
                addr,
                file: path.clone(),
                content,
            });
            files.push((path, found));
        }
        files.sort_by_key(|(path, _)| path.with_extension("").with_extension(""));
        Ok(files)
    }

    /// Napojí agenta na `addr`, ostatní napojení nechá. `name` je název poskytovatele pro
    /// člověka, `last` jeho model, pokud je známý, nebo aspoň délka kontextu.
    pub fn configure(
        &self,
        addr: SocketAddr,
        name: &str,
        last: impl Into<LastModel>,
    ) -> Result<Connection> {
        self.check_version()?;
        self.add(addr, name, last)
    }

    /// Napojí agenta pod označením `dropcord`, i kdyby pod ním už byl někdo jiný. Pro sandbox,
    /// kde příkaz agenta vzniká dřív než napojení.
    pub fn configure_first(
        &self,
        addr: SocketAddr,
        name: &str,
        last: impl Into<LastModel>,
    ) -> Result<Connection> {
        self.check_version()?;
        self.connections()?;
        self.save(FIRST.to_owned(), addr, name, &last.into())
    }

    /// Verze 1 by s naším souborem přestala fungovat celá, i s ostatními modely.
    fn check_version(&self) -> Result<()> {
        if self.agent == Agent::OpenCode
            && let Some(old) = opencode_version().filter(|version| is_old(version))
        {
            return Err(Error::OldOpenCode(old));
        }
        Ok(())
    }

    fn add(&self, addr: SocketAddr, name: &str, last: impl Into<LastModel>) -> Result<Connection> {
        let existing = self.connections()?;
        let id = match existing.iter().find(|connection| connection.addr == addr) {
            Some(connection) => connection.id.clone(),
            None if existing.is_empty() => FIRST.to_owned(),
            None => {
                // Uvolněné `dropcord` další nedostane. Kdo ho má v agentovi vybrané, posílal by
                // jinému poskytovateli, a nevěděl by o tom.
                let id = format!("{FIRST}-{}", short(name).unwrap_or(addr.port().to_string()));
                let numbered = (2..).map(|number| format!("{id}-{number}"));
                let mut ids = std::iter::once(id.clone()).chain(numbered);
                let free = |id: &String| existing.iter().all(|connection| connection.id != *id);
                ids.find(free).expect("číslování nekončí")
            }
        };
        self.save(id, addr, name, &last.into())
    }

    fn save(
        &self,
        id: String,
        addr: SocketAddr,
        name: &str,
        last: &LastModel,
    ) -> Result<Connection> {
        let file = self.folder().join(self.agent.file(&id));
        let content = self.agent.write(&id, name, addr, last);
        let connection = Connection { agent: self.agent, id, addr, file, content };
        connection.save()?;
        Ok(connection)
    }

    /// Po výměně modelu upraví agentům napojeným na `addr` údaje o něm a název poskytovatele.
    pub fn keep_current(addr: SocketAddr, name: &str, last: impl Into<LastModel>) -> Result<()> {
        let last = last.into();
        Self::refresh(addr, name, |_| last.clone())
    }

    /// Ukáže agentům nový název poskytovatele. Označení a tím i výběr zůstává.
    pub(crate) fn rename(addr: SocketAddr, name: &str) -> Result<()> {
        Self::refresh(addr, name, |connection| connection.agent.last(&connection.content))
    }

    fn refresh(
        addr: SocketAddr,
        name: &str,
        last: impl Fn(&Connection) -> LastModel,
    ) -> Result<()> {
        for settings in Agent::ALL.into_iter().filter_map(Self::find) {
            // Cizí nebo upravený soubor není naše věc.
            for (_, found) in settings.read().unwrap_or_default() {
                let Some(connection) = found.filter(|found| found.addr == addr) else { continue };
                let new = settings.agent.write(&connection.id, name, addr, &last(&connection));
                if connection.content != new {
                    Connection { content: new, ..connection }.save()?;
                }
            }
        }
        Ok(())
    }

    /// Agentům napojeným na některou z adres `providers` přidá společnou adresu `common`.
    pub(crate) fn add_common(
        providers: &[SocketAddr],
        common: SocketAddr,
        context: Option<u64>,
    ) -> Result<()> {
        for settings in Agent::ALL.into_iter().filter_map(Self::find) {
            if let Ok(connections) = settings.connections()
                && connections.iter().any(|connection| providers.contains(&connection.addr))
            {
                settings.add(common, SWITCHING, context)?;
            }
        }
        Ok(())
    }

    /// Zruší napojení na společnou adresu `common`. Agent, kterému by nezbyl nikdo z `providers`,
    /// zůstane u prvního z nich.
    pub(crate) fn remove_common(
        common: SocketAddr,
        providers: &[(SocketAddr, String)],
        context: Option<u64>,
    ) -> Result<()> {
        for settings in Agent::ALL.into_iter().filter_map(Self::find) {
            if !settings.unconfigure(Some(common)).unwrap_or(false) {
                continue;
            }
            let left = settings.connections()?;
            let has = |(addr, _): &(SocketAddr, String)| left.iter().any(|one| one.addr == *addr);
            if let Some((first, name)) = providers.first().filter(|_| !providers.iter().any(has)) {
                settings.add(*first, name, context)?;
            }
        }
        Ok(())
    }

    /// Zruší napojení na `addr`, bez adresy všechna. `false`, když žádné takové nebylo.
    pub fn unconfigure(&self, addr: Option<SocketAddr>) -> Result<bool> {
        let mut connections = self.connections()?;
        connections.retain(|connection| addr.is_none_or(|addr| connection.addr == addr));
        for Connection { file, .. } in &connections {
            std::fs::remove_file(file).map_err(|err| failed(file, &err))?;
        }
        if self.agent == Agent::OpenCode && !connections.is_empty() {
            // Složka mohla vzniknout jen kvůli nám. Neprázdnou systém smazat nedovolí.
            let _ = std::fs::remove_dir(self.folder());
        }
        Ok(!connections.is_empty())
    }
}

/// Napojení agenta na jednu místní adresu, tedy jeden náš soubor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    agent: Agent,
    /// Poskytovatel v OpenCode, profil v Codexu.
    id: String,
    addr: SocketAddr,
    file: PathBuf,
    content: String,
}

impl Connection {
    pub fn agent(&self) -> Agent {
        self.agent
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Jak se model jmenuje v nastavení a příkazech agenta.
    pub fn model(&self) -> String {
        match self.agent {
            Agent::OpenCode => format!("{}/auto", self.id),
            Agent::Codex | Agent::ClaudeCode => "auto".to_owned(),
        }
    }

    /// Příkaz, kterým se agent spustí se sdíleným modelem.
    pub fn command(&self) -> String {
        match self.agent {
            Agent::OpenCode => "opencode".to_owned(),
            Agent::Codex => format!("codex --profile {}", self.id),
            Agent::ClaudeCode => format!("claude --settings \"{}\"", self.file.display()),
        }
    }

    fn save(&self) -> Result<()> {
        // Přejmenování zaručí, že agent nenačte napůl zapsaný soubor.
        let new = self.file.with_extension("new");
        let write = || {
            std::fs::create_dir_all(self.file.parent().unwrap_or(&self.file))?;
            std::fs::write(&new, &self.content)?;
            std::fs::rename(&new, &self.file)
        };
        write().map_err(|err| failed(&self.file, &err))
    }
}

/// Jak se poskytovatel jmenuje v agentovi, který neumí ukázat název modelu.
fn shown(name: &str) -> serde_json::Value {
    format!("Dropcord ({name})").into()
}

/// Název poskytovatele zkrácený na znaky, které jdou do názvu souboru i do příkazu.
fn short(name: &str) -> Option<String> {
    let known = |c: char| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { ' ' };
    let plain: String = name.chars().map(known).collect();
    let mut short = plain.split_whitespace().collect::<Vec<_>>().join("-");
    short.truncate(40);
    Some(short.trim_end_matches('-').to_owned()).filter(|short| !short.is_empty())
}

fn failed(path: &Path, err: &std::io::Error) -> Error {
    Error::Settings { path: path.to_owned(), reason: err.to_string() }
}

/// Verze OpenCode v PATH. `None`, když ji zjistit nejde, například u desktopové aplikace.
fn opencode_version() -> Option<String> {
    // Z npm je ve Windows spouštěčem dávka.
    let names: &[&str] = if cfg!(windows) { &["opencode", "opencode.cmd"] } else { &["opencode"] };
    names.iter().find_map(|name| {
        let mut command = std::process::Command::new(name);
        command.arg("--version").stdin(std::process::Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        let output = command.output().ok().filter(|output| output.status.success())?;
        Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
    })
}

/// Bez něj by u aplikace s oknem problikl příkazový řádek.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Výpis je `1.19.6`, nebo `opencode v2.3.0`. Čemu nerozumíme, tomu nebráníme.
fn is_old(version: &str) -> bool {
    let number = version.rsplit(' ').next().unwrap_or_default().trim_start_matches('v');
    matches!(number.split('.').next().and_then(|major| major.parse::<u32>().ok()), Some(0 | 1))
}

fn checksum(content: &str) -> String {
    HEXLOWER.encode(&Sha256::digest(content)[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    fn ids(settings: &AgentSettings) -> Vec<(String, u16)> {
        let connections = settings.connections().unwrap().into_iter();
        connections.map(|connection| (connection.id, connection.addr.port())).collect()
    }

    #[test]
    fn old_versions_are_recognized() {
        for (version, old) in
            [("1.19.6", true), ("opencode v2.3.0", false), ("v10.0.0", false), ("dev", false)]
        {
            assert_eq!(is_old(version), old, "{version}");
        }
    }

    #[test]
    fn configures_and_reverts() {
        for agent in Agent::ALL {
            let dir = tempfile::tempdir().unwrap();
            let settings = AgentSettings::new(agent, dir.path());
            assert_eq!(settings.connections().unwrap(), []);
            assert!(!settings.unconfigure(None).unwrap());

            let connection = settings.add(addr(11435), "Office", None).unwrap();
            let again = settings.add(addr(11435), "Office", Some(65_536)).unwrap();
            assert_eq!(connection.file, again.file);
            assert_eq!(settings.connected(addr(11435)).unwrap(), Some(again));
            assert_eq!(files(connection.file.parent().unwrap()), 1);

            assert!(settings.unconfigure(None).unwrap());
            assert_eq!(files(dir.path()), 0);
        }
    }

    /// Připojení dalšího poskytovatele nesmí nahradit předchozího.
    #[test]
    fn providers_are_kept_side_by_side() {
        for agent in Agent::ALL {
            let dir = tempfile::tempdir().unwrap();
            let settings = AgentSettings::new(agent, dir.path());
            settings.add(addr(11435), "Tom", None).unwrap();
            settings.add(addr(11436), "Office PC", None).unwrap();
            settings.add(addr(11437), "office-pc", None).unwrap();
            settings.add(addr(11438), "東京", None).unwrap();
            let id = |id: &str, port| (id.to_owned(), port);
            let others = [
                id("dropcord-11438", 11438),
                id("dropcord-office-pc", 11436),
                id("dropcord-office-pc-2", 11437),
            ];
            assert_eq!(ids(&settings), [&[id("dropcord", 11435)], &others[..]].concat());
            for connection in settings.connections().unwrap() {
                let address = format!("\"http://{}", connection.addr);
                assert_eq!(connection.content.matches("\"http://").count(), 1);
                assert!(connection.content.contains(&address), "{}", connection.content);
            }

            // Odpojení se týká jen jednoho a jeho označení nedostane nikdo jiný.
            assert!(settings.unconfigure(Some(addr(11435))).unwrap());
            assert!(!settings.unconfigure(Some(addr(11435))).unwrap());
            assert_eq!(ids(&settings), others);
            let anna = settings.add(addr(11435), "Anna", None).unwrap();
            assert_eq!(anna.id, "dropcord-anna");
        }
    }

    #[test]
    fn every_connection_has_its_own_command() {
        let dir = tempfile::tempdir().unwrap();
        let second = |agent| {
            let settings = AgentSettings::new(agent, dir.path());
            settings.add(addr(11435), "Tom", None).unwrap();
            settings.add(addr(11436), "Office", None).unwrap()
        };
        assert_eq!(second(Agent::OpenCode).model(), "dropcord-office/auto");
        assert_eq!(second(Agent::Codex).command(), "codex --profile dropcord-office");
        assert!(second(Agent::ClaudeCode).command().ends_with("dropcord-office.json\""));
    }

    #[test]
    fn name_cannot_change_the_plugin() {
        let name = "\"; process.exit() //\\ PROVIDER_ID BASE_URL";
        let file = Agent::OpenCode.write(FIRST, name, addr(11435), &None.into());
        let line = file.lines().find(|line| line.starts_with("const owner = ")).unwrap();
        let value: String =
            serde_json::from_str(line.strip_prefix("const owner = ").unwrap()).unwrap();
        assert_eq!(value, name);
    }

    #[test]
    fn opencode_remembers_the_last_model() {
        // Názvy od poskytovatele se nesmí navzájem dostat na cizí místo.
        for name in ["qwen \"4\"", "PROVIDER_NAME", "LAST_MODEL"] {
            let last = LastModel { name: Some(name.to_owned()), context: Some(1_048_576) };
            let file = Agent::OpenCode.write(FIRST, "LAST_MODEL", addr(11435), &last);
            assert!(file.contains("\nconst owner = \"LAST_MODEL\"\n"), "{file}");
            assert_eq!(Agent::OpenCode.last(&file), last);
        }
        assert!(include_str!("agents/opencode.js").contains(&format!("\"{SWITCHING}\"")));
    }

    #[test]
    fn sandbox_always_uses_the_first_id() {
        let dir = tempfile::tempdir().unwrap();
        let settings = AgentSettings::new(Agent::Codex, dir.path());
        settings.add(addr(11435), "Tom", None).unwrap();
        settings.configure_first(addr(11500), "Office", None).unwrap();
        assert_eq!(ids(&settings), [("dropcord".to_owned(), 11500)]);
    }

    #[test]
    fn claude_code_gets_valid_settings() {
        let read = |context: Option<u64>| -> serde_json::Value {
            serde_json::from_str(&Agent::ClaudeCode.write(
                FIRST,
                "Tom",
                addr(11435),
                &context.into(),
            ))
            .unwrap()
        };
        let env = &read(Some(262_144))["env"];
        // Cestu `/v1` si doplňuje sám.
        assert_eq!(env["ANTHROPIC_BASE_URL"], "http://127.0.0.1:11435");
        assert_eq!(env["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "262144");
        assert_eq!(env["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "32000");
        assert_eq!(read(None)["env"]["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "8192");
    }

    #[test]
    fn source_is_named_and_the_context_can_be_read_back() {
        for agent in [Agent::Codex, Agent::ClaudeCode] {
            let file = agent.write(FIRST, "Tom \"T\"", addr(11435), &Some(262_144).into());
            assert!(file.contains("\"Dropcord (Tom \\\"T\\\")\""), "{file}");
            assert_eq!(agent.last(&file), Some(262_144).into());
        }
    }

    #[test]
    fn codex_gets_the_context_length() {
        let file = Agent::Codex.write(FIRST, "Tom", addr(11435), &Some(262_144).into());
        assert!(file.contains("\nmodel_context_window = 262144\n"), "{file}");
        assert!(file.contains("\nbase_url = \"http://127.0.0.1:11435/v1\"\n"), "{file}");
    }

    #[test]
    fn foreign_and_edited_files_are_kept() {
        for agent in Agent::ALL {
            let dir = tempfile::tempdir().unwrap();
            let settings = AgentSettings::new(agent, dir.path());
            let file = settings.add(addr(11435), "Tom", None).unwrap().file;
            let edited = std::fs::read_to_string(&file).unwrap() + " ";
            for content in [edited.as_str(), "{}", ""] {
                std::fs::write(&file, content).unwrap();
                assert!(matches!(settings.add(addr(1), "Tom", None), Err(Error::ForeignFile(_))));
                assert!(matches!(settings.unconfigure(None), Err(Error::ForeignFile(_))));
                assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
            }
        }
    }

    #[test]
    fn other_plugins_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("plugins").join("jiny.js");
        std::fs::create_dir(dir.path().join("plugins")).unwrap();
        std::fs::write(&other, "export default {}").unwrap();
        let settings = AgentSettings::new(Agent::OpenCode, dir.path());
        settings.add(addr(11435), "Tom", None).unwrap();
        assert!(settings.unconfigure(None).unwrap());
        assert!(other.exists());
    }
}
