//! Aktualizace jedním klepnutím. Stažený soubor ověřilo jádro, tady se jen nainstaluje stejnou
//! cestou, jakou se aplikace na počítač dostala, a znovu spustí.
//!
//! Když to uživatel dovolí, udělá totéž aplikace sama ve chvíli, kdy ji nikdo nepoužívá.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use dropcord_core::{can_check_updates, download_update};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::{DataDir, HIDDEN, OWN_DATA_DIR, WINDOW, app::App, startup};

/// Jak dlouho se čeká na dokončení rozpracovaných odpovědí.
const FINISH: Duration = Duration::from_secs(3 * 60);
/// Jak dlouho nesmí nikdo model použít, než se aplikace aktualizuje sama. Agent mezi kroky
/// mlčí i několik minut, třeba když spouští testy.
const QUIET: Duration = Duration::from_secs(10 * 60);
/// Jak často se hledá vhodná chvíle.
const TICK: Duration = Duration::from_secs(60);
/// Po nedostupném webu.
const HOUR: Duration = Duration::from_secs(60 * 60);
/// Po neúspěchu, aby se velký soubor nestahoval pořád dokola.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const LINUX_PROGRAM: &str = "/usr/bin/dropcord-desktop";

/// Co aktualizace právě dělá.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "step")]
pub enum Step {
    Downloading {
        percent: u8,
    },
    /// Čeká se na rozpracované odpovědi.
    Finishing,
    /// V Linuxu se systém nejdřív zeptá na heslo.
    Installing,
    Failed {
        reason: String,
    },
}

/// Kdo aktualizaci spustil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    User,
    /// Aplikace sama. Spustí se zase bez okna a neúspěch stahování nehlásí.
    Itself,
}

/// Jak je aplikace nainstalovaná.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Package {
    /// Instalátor pro Windows a složka, kde je program.
    Setup(PathBuf),
    /// Cesta k `Dropcord.app`.
    MacApp(PathBuf),
    /// Balíček a příkaz, který ho nainstaluje. Cesta k souboru se přidá na konec.
    Linux(Format, &'static [&'static str]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Deb,
    Rpm,
}

impl Package {
    /// `None`, když se program aktualizuje jinak, například rozbalený ze ZIP.
    fn find() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        if std::env::var_os(OWN_DATA_DIR).is_some() || !startup::is_lasting(&exe) {
            return None;
        }
        let dir = exe.parent()?;
        if cfg!(windows) {
            return dir.join("uninstall.exe").is_file().then(|| Self::Setup(dir.to_owned()));
        }
        if cfg!(target_os = "macos") {
            let app = exe.ancestors().find(|path| path.extension().is_some_and(|e| e == "app"))?;
            return Some(Self::MacApp(app.to_owned()));
        }
        let runs = |program: &str, args: &[&str]| {
            let command = Command::new(program).args(args).stdin(Stdio::null()).output();
            command.is_ok_and(|output| output.status.success())
        };
        if exe != Path::new(LINUX_PROGRAM) || !runs("pkexec", &["--version"]) {
            return None;
        }
        if runs("dpkg-query", &["-S", LINUX_PROGRAM]) {
            return Some(Self::Linux(Format::Deb, &["apt-get", "install", "-y"]));
        }
        if !runs("rpm", &["-qf", LINUX_PROGRAM]) {
            return None;
        }
        let zypper: &[&str] = &["zypper", "--non-interactive", "install", "--allow-unsigned-rpm"];
        let install = if runs("dnf", &["--version"]) { &["dnf", "install", "-y"] } else { zypper };
        Some(Self::Linux(Format::Rpm, install))
    }

    /// Název souboru ve vydání.
    fn file(&self, version: &str, arch: &str) -> String {
        let arm = arch == "aarch64";
        match self {
            Self::Setup(_) => {
                format!(
                    "Dropcord-{version}-windows-{}-setup.exe",
                    if arm { "arm64" } else { "x64" }
                )
            }
            Self::MacApp(_) => format!("Dropcord-{version}-macos.dmg"),
            Self::Linux(Format::Deb, _) => {
                format!("dropcord_{version}_{}.deb", if arm { "arm64" } else { "amd64" })
            }
            Self::Linux(Format::Rpm, _) => format!("dropcord-{version}.{arch}.rpm"),
        }
    }
}

/// Zda jde tuto instalaci aktualizovat jedním klepnutím. Zjišťuje se jen jednou.
pub fn is_possible() -> bool {
    can_check_updates() && package().is_some()
}

fn package() -> Option<&'static Package> {
    static PACKAGE: OnceLock<Option<Package>> = OnceLock::new();
    PACKAGE.get_or_init(Package::find).as_ref()
}

/// Zda to jde i bez uživatele. V Linuxu se systém ptá na heslo.
pub fn is_silent() -> bool {
    cfg!(not(target_os = "linux")) && is_possible()
}

/// Počká na vhodnou chvíli a aplikaci aktualizuje, pokud to uživatel dovolil. Samo neskončí.
pub async fn keep_current(app: AppHandle, core: &'static App) {
    if !is_silent() {
        return;
    }
    let mut next = Instant::now() + QUIET;
    loop {
        let before = Instant::now();
        tokio::time::sleep(TICK).await;
        // Po probuzení ze spánku si k počítači nejspíš právě někdo sedá.
        if before.elapsed() > 2 * TICK {
            next = next.max(Instant::now() + QUIET);
        }
        if Instant::now() < next || !is_free(&app, core).await || core.own_update().await.is_none()
        {
            continue;
        }
        // Od posledního dotazu mohl uplynout den a chybné vydání už být stažené.
        if core.check_now().await.is_err() {
            next = Instant::now() + HOUR;
        } else if core.own_update().await.is_some() {
            install(app.clone(), core, By::Itself).await;
            if is_free(&app, core).await {
                next = Instant::now() + DAY;
            }
        }
    }
}

/// Aplikaci teď nikdo nepoužívá, ani se nedívá do okna.
async fn is_free(app: &AppHandle, core: &App) -> bool {
    app.get_webview_window(WINDOW).is_none() && core.is_unused(QUIET).await
}

/// Nainstaluje verzi, o které okno ví. Když se to povede, tento program skončí a spustí se nový.
pub async fn install(app: AppHandle, core: &'static App, by: By) {
    let Some(version) = core.update().map(|update| update.version) else { return };
    if !core.begin_update() {
        return;
    }
    let result = run(&app, core, &version, by).await;
    if let Err(reason) = result {
        let begun = core.updates.stop_installing().unwrap_or(true);
        core.reopen().await;
        match by {
            By::Itself if !begun => core.end_update(),
            _ => core.set_step(Step::Failed { reason }),
        }
    }
}

async fn run(app: &AppHandle, core: &'static App, version: &str, by: By) -> Result<(), String> {
    let package = package().ok_or("this copy of Dropcord cannot update itself")?;
    if let Package::Setup(dir) = package
        && std::fs::OpenOptions::new().append(true).open(dir.join("dropcord.exe")).is_err()
    {
        return Err("the dropcord command is running in a terminal. Stop it there first".into());
    }
    let dir = app.state::<DataDir>().0.join("update");
    let file = package.file(version, std::env::consts::ARCH);
    let progress = |percent| core.set_step(Step::Downloading { percent });
    let downloaded = download_update(version, &file, &dir, progress).await;
    let path = downloaded.map_err(|err| err.to_string())?.path;
    if by == By::Itself && !is_free(app, core).await {
        return Err("somebody started to use the model".into());
    }

    match package {
        Package::Setup(_) => {
            finish(core, version).await?;
            // Instalátor tento program sám ukončí a po výměně spustí nový.
            let args: &[&str] = match by {
                By::User => &["/S", "/UPDATE"],
                By::Itself => &["/S", "/UPDATE", "/HIDDEN"],
            };
            let status = wait(Command::new(&path).args(args)).await?;
            Err(format!("the installer ended with {status}"))
        }
        Package::MacApp(current) => {
            core.set_step(Step::Installing);
            let new = unpack(&path, &dir, current).await?;
            finish(core, version).await?;
            swap(current, &new)?;
            let open = OsStr::new("/usr/bin/open");
            match by {
                By::User => restart(app, &[open, current.as_os_str()]),
                By::Itself => {
                    let [args, hidden] = ["--args", HIDDEN].map(OsStr::new);
                    restart(app, &[open, "-g".as_ref(), current.as_os_str(), args, hidden])
                }
            }
        }
        Package::Linux(_, install) => {
            core.set_step(Step::Installing);
            let status = wait(Command::new("pkexec").args(*install).arg(&path)).await?;
            match status.code() {
                Some(0) => {}
                Some(126 | 127) => return Err("the system did not allow the installation".into()),
                _ => return Err(format!("the installation ended with {status}")),
            }
            finish(core, version).await?;
            restart(app, &[LINUX_PROGRAM.as_ref()])
        }
    }
}

/// Nechá doběhnout rozpracované odpovědi, nové už nepřijme.
async fn finish(core: &'static App, version: &str) -> Result<(), String> {
    core.set_step(Step::Finishing);
    core.finish(FINISH).await;
    core.set_step(Step::Installing);
    core.updates.set_installing(version).map_err(|err| err.to_string())
}

/// Spustí příkaz a počká na konec, aniž by zdržel zbytek aplikace.
async fn wait(command: &mut Command) -> Result<ExitStatus, String> {
    let child = command.stdin(Stdio::null()).stdout(Stdio::null()).spawn();
    let mut child = child.map_err(|err| format!("the installation did not start: {err}"))?;
    let ended = tokio::task::spawn_blocking(move || child.wait()).await;
    ended.map_err(|err| err.to_string())?.map_err(|err| err.to_string())
}

/// Připraví novou aplikaci pro Mac vedle té současné, aby výměna byla jen přejmenování.
async fn unpack(image: &Path, dir: &Path, current: &Path) -> Result<PathBuf, String> {
    let mounted = dir.join("mounted");
    let new = current.with_file_name(".Dropcord-new.app");
    let _ = std::fs::remove_dir_all(&new);
    let attach = ["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"];
    let mut command = Command::new("/usr/bin/hdiutil");
    if !wait(command.args(attach).arg(&mounted).arg(image)).await?.success() {
        return Err("the downloaded image cannot be opened".into());
    }
    let mut copy = Command::new("/usr/bin/ditto");
    let copied = wait(copy.arg(mounted.join("Dropcord.app")).arg(&new)).await;
    let detach = ["detach", "-force", "-quiet"];
    let _ = wait(Command::new("/usr/bin/hdiutil").args(detach).arg(&mounted)).await;
    match copied?.success() {
        true => Ok(new),
        false => {
            let _ = std::fs::remove_dir_all(&new);
            Err("the folder with Dropcord cannot be changed".into())
        }
    }
}

/// Vymění aplikaci. Když se to nepovede, vrátí původní na její místo.
fn swap(current: &Path, new: &Path) -> Result<(), String> {
    let old = current.with_file_name(".Dropcord-old.app");
    let _ = std::fs::remove_dir_all(&old);
    let failed = |err: std::io::Error| format!("Dropcord cannot be replaced: {err}");
    std::fs::rename(current, &old).map_err(failed)?;
    if let Err(err) = std::fs::rename(new, current) {
        let _ = std::fs::rename(&old, current);
        return Err(failed(err));
    }
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

/// Ukončí tento program a po jeho konci spustí nový.
fn restart(app: &AppHandle, command: &[&OsStr]) -> Result<(), String> {
    // Nový program by se starým splynul, dokud starý běží. Déle než 20 sekund se nečeká.
    let script = r#"pid=$1; shift; i=0
while [ $i -lt 100 ] && kill -0 "$pid" 2>/dev/null; do i=$((i + 1)); sleep 0.2; done
exec "$@""#;
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", script, "sh", &std::process::id().to_string()]).args(command);
    shell.current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    shell.spawn().map_err(|err| format!("the new version did not start: {err}"))?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Názvy musí být stejné, jaké vznikají při sestavení, viz deploy/github/notes.md.
    #[test]
    fn files_have_the_names_of_the_release() {
        let names = |package: Package| ["x86_64", "aarch64"].map(|cpu| package.file("1.2.3", cpu));
        assert_eq!(
            names(Package::Setup(PathBuf::new())),
            ["Dropcord-1.2.3-windows-x64-setup.exe", "Dropcord-1.2.3-windows-arm64-setup.exe"]
        );
        assert_eq!(names(Package::MacApp(PathBuf::new())), ["Dropcord-1.2.3-macos.dmg"; 2]);
        assert_eq!(
            names(Package::Linux(Format::Deb, &[])),
            ["dropcord_1.2.3_amd64.deb", "dropcord_1.2.3_arm64.deb"]
        );
        assert_eq!(
            names(Package::Linux(Format::Rpm, &[])),
            ["dropcord-1.2.3.x86_64.rpm", "dropcord-1.2.3.aarch64.rpm"]
        );
    }

    #[test]
    fn mac_app_is_replaced_or_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (current, new) = (dir.path().join("Dropcord.app"), dir.path().join(".new.app"));
        let write = |app: &Path, text: &str| {
            std::fs::create_dir_all(app).unwrap();
            std::fs::write(app.join("verze"), text).unwrap();
        };
        let read = || std::fs::read_to_string(current.join("verze")).unwrap();
        write(&current, "1");
        assert!(swap(&current, &new).is_err());
        assert_eq!(read(), "1");
        write(&new, "2");
        swap(&current, &new).unwrap();
        assert_eq!(read(), "2");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
