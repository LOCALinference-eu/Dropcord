//! Napojení kódovacích agentů na místní adresu klienta.
//!
//! Každému agentovi se zapisuje jediný vlastní soubor. Nastavení uživatele zůstává beze změny
//! a vrácení je smazání toho souboru. OpenCode ho načítá samo a údaje o modelu čte průběžně,
//! Codex a Claude Code ho použijí, jen když se jím spustí, a délku kontextu v něm obnovuje
//! [`AgentSettings::keep_current`].

use std::{
    io::ErrorKind,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use data_encoding::HEXLOWER;
use sha2::{Digest, Sha256};

use crate::{Error, Result, models::UNKNOWN_CONTEXT};

const MARK: &str = "Created by Dropcord, do not edit. ";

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

    fn write(self, addr: SocketAddr, context: Option<u64>) -> String {
        let context = context.unwrap_or(UNKNOWN_CONTEXT);
        let base = format!("http://{addr}/v1");
        let content = match self {
            Self::OpenCode => {
                format!("{addr}\n{}", include_str!("agents/opencode.js").replace("BASE_URL", &base))
            }
            Self::Codex => {
                let file = include_str!("agents/codex.toml").replace("BASE_URL", &base);
                format!("{addr}\n{}", file.replace("CONTEXT", &context.to_string()))
            }
            Self::ClaudeCode => {
                // Bez délky by počítal s milionem tokenů. Na odpověď si nechává 32 000, což by
                // u malého modelu zabralo většinu místa.
                let file = include_str!("agents/claude.json")
                    .replace("ROOT_URL", &format!("http://{addr}"))
                    .replace("\"CONTEXT\"", &format!("\"{context}\""))
                    .replace("\"OUTPUT\"", &format!("\"{}\"", (context / 4).min(32_000)));
                format!("{addr}\",\n{file}")
            }
        };
        format!("{}{} {content}", self.header(), checksum(&content))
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

    /// Soubor, který Dropcord spravuje.
    pub fn file(&self) -> PathBuf {
        self.dir.join(match self.agent {
            Agent::OpenCode => "plugins/dropcord.js",
            Agent::Codex => "dropcord.config.toml",
            Agent::ClaudeCode => "dropcord.json",
        })
    }

    /// Příkaz, kterým se agent spustí se sdíleným modelem.
    pub fn command(&self) -> String {
        match self.agent {
            Agent::OpenCode => "opencode".to_owned(),
            Agent::Codex => "codex --profile dropcord".to_owned(),
            Agent::ClaudeCode => format!("claude --settings \"{}\"", self.file().display()),
        }
    }

    /// Adresa, na kterou je agent napojený. Soubor, který Dropcord nevytvořil nebo který
    /// někdo upravil, je chyba.
    pub fn configured(&self) -> Result<Option<SocketAddr>> {
        Ok(self.current()?.map(|(addr, _)| addr))
    }

    fn current(&self) -> Result<Option<(SocketAddr, String)>> {
        let path = self.file();
        match std::fs::read_to_string(&path) {
            Ok(content) => match self.agent.read(&content) {
                Some(addr) => Ok(Some((addr, content))),
                None => Err(Error::ForeignFile(path)),
            },
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) if err.kind() == ErrorKind::InvalidData => Err(Error::ForeignFile(path)),
            Err(err) => Err(failed(&path, &err)),
        }
    }

    /// Napojí agenta na `addr`. `context` je délka kontextu modelu, pokud je známá.
    pub fn configure(&self, addr: SocketAddr, context: Option<u64>) -> Result<()> {
        self.configured()?;
        // Verze 1 by s naším souborem přestala fungovat celá, i s ostatními modely.
        if self.agent == Agent::OpenCode
            && let Some(old) = opencode_version().filter(|version| is_old(version))
        {
            return Err(Error::OldOpenCode(old));
        }
        self.write(&self.agent.write(addr, context))
    }

    /// Po výměně modelu upraví agentům napojeným na `addr` délku kontextu.
    pub fn keep_current(addr: SocketAddr, context: Option<u64>) -> Result<()> {
        for settings in Agent::ALL.into_iter().filter_map(Self::find) {
            // Cizí nebo upravený soubor není naše věc.
            let Ok(Some((configured, content))) = settings.current() else { continue };
            let new = settings.agent.write(addr, context);
            if configured == addr && content != new {
                settings.write(&new)?;
            }
        }
        Ok(())
    }

    /// Přepojí agenty z některé z adres `from` na `to`.
    pub fn reconnect(from: &[SocketAddr], to: SocketAddr, context: Option<u64>) -> Result<()> {
        for settings in Agent::ALL.into_iter().filter_map(Self::find) {
            if let Ok(Some(addr)) = settings.configured()
                && addr != to
                && from.contains(&addr)
            {
                settings.write(&settings.agent.write(to, context))?;
            }
        }
        Ok(())
    }

    fn write(&self, content: &str) -> Result<()> {
        let path = self.file();
        // Přejmenování zaručí, že agent nenačte napůl zapsaný soubor.
        let new = path.with_extension("new");
        let write = || {
            std::fs::create_dir_all(path.parent().unwrap_or(&self.dir))?;
            std::fs::write(&new, content)?;
            std::fs::rename(&new, &path)
        };
        write().map_err(|err| failed(&path, &err))
    }

    /// Vrátí agenta do původního stavu. `false`, když napojený nebyl.
    pub fn unconfigure(&self) -> Result<bool> {
        if self.configured()?.is_none() {
            return Ok(false);
        }
        let path = self.file();
        std::fs::remove_file(&path).map_err(|err| failed(&path, &err))?;
        if self.agent == Agent::OpenCode {
            // Složka mohla vzniknout jen kvůli nám. Neprázdnou systém smazat nedovolí.
            let _ = std::fs::remove_dir(self.dir.join("plugins"));
        }
        Ok(true)
    }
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
            assert_eq!(settings.configured().unwrap(), None);
            assert!(!settings.unconfigure().unwrap());

            settings.configure(addr(11435), None).unwrap();
            settings.configure(addr(11436), Some(65_536)).unwrap();
            assert_eq!(settings.configured().unwrap(), Some(addr(11436)));
            let content = std::fs::read_to_string(settings.file()).unwrap();
            assert!(content.contains("\"http://127.0.0.1:11436"), "{content}");
            assert!(!content.contains("11435"), "{content}");
            assert_eq!(files(settings.file().parent().unwrap()), 1);

            assert!(settings.unconfigure().unwrap());
            assert_eq!(files(dir.path()), 0);
        }
    }

    #[test]
    fn claude_code_gets_valid_settings() {
        let read = |context| -> serde_json::Value {
            serde_json::from_str(&Agent::ClaudeCode.write(addr(11435), context)).unwrap()
        };
        let env = &read(Some(262_144))["env"];
        // Cestu `/v1` si doplňuje sám.
        assert_eq!(env["ANTHROPIC_BASE_URL"], "http://127.0.0.1:11435");
        assert_eq!(env["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "262144");
        assert_eq!(env["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "32000");
        assert_eq!(read(None)["env"]["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "8192");
    }

    #[test]
    fn codex_gets_the_context_length() {
        let file = Agent::Codex.write(addr(11435), Some(262_144));
        assert!(file.contains("\nmodel_context_window = 262144\n"), "{file}");
        assert!(file.contains("\nbase_url = \"http://127.0.0.1:11435/v1\"\n"), "{file}");
    }

    #[test]
    fn foreign_and_edited_files_are_kept() {
        for agent in Agent::ALL {
            let dir = tempfile::tempdir().unwrap();
            let settings = AgentSettings::new(agent, dir.path());
            settings.configure(addr(11435), None).unwrap();
            let edited = std::fs::read_to_string(settings.file()).unwrap() + " ";
            for content in [edited.as_str(), "{}", ""] {
                std::fs::write(settings.file(), content).unwrap();
                assert!(matches!(settings.configure(addr(1), None), Err(Error::ForeignFile(_))));
                assert!(matches!(settings.unconfigure(), Err(Error::ForeignFile(_))));
                assert_eq!(std::fs::read_to_string(settings.file()).unwrap(), content);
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
        settings.configure(addr(11435), None).unwrap();
        assert!(settings.unconfigure().unwrap());
        assert!(other.exists());
    }
}
