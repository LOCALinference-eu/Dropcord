//! Spouštění po přihlášení do systému.
//!
//! Zapne se samo, když na počítači začne sdílení nebo se připojí první cizí model, protože
//! bez něj by po restartu přestal model fungovat a nikdo by nevěděl proč. Jen jednou: kdo ho
//! vypne, tomu už se samo nezapne. Instalacím, které vznikly dřív, se nic nemění.

use std::path::Path;

use dropcord_core::{ClientStore, HostStore};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::{DataDir, OWN_DATA_DIR};

/// Prázdný soubor ve složce s nastavením: o spouštění už je rozhodnuto.
const DECIDED: &str = "autostart-decided";

pub fn is_enabled(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// Volba uživatele v nastavení.
pub fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let launch = app.autolaunch();
    if enabled { launch.enable() } else { launch.disable() }.map_err(|err| err.to_string())?;
    decide(&app.state::<DataDir>().0);
    Ok(())
}

/// Na tomto počítači zatím nikdo nesdílí ani nepoužívá cizí model.
pub fn is_first_use(host: &HostStore, clients: &ClientStore) -> bool {
    matches!(host.load(), Ok(None)) && clients.hosts().is_ok_and(|hosts| hosts.is_empty())
}

/// Zavolá se po prvním nastavení. Neúspěch nevadí, v nastavení je vidět, že je vypnuto.
pub fn turn_on_once(app: &AppHandle) {
    let dir = &app.state::<DataDir>().0;
    // S vlastní složkou by se po přihlášení spustila aplikace s jiným nastavením.
    let own_folder = std::env::var_os(OWN_DATA_DIR).is_some();
    let stays = std::env::current_exe().is_ok_and(|exe| is_lasting(&exe));
    if own_folder || !stays || dir.join(DECIDED).exists() {
        return;
    }
    if let Err(err) = set(app, true) {
        eprintln!("cannot start after signing in: {err}");
    }
}

fn decide(dir: &Path) {
    let saved = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(dir.join(DECIDED), ""));
    if let Err(err) = saved {
        eprintln!("cannot remember the choice: {err}");
    }
}

/// Viz [`stays`], s dočasnou složkou tohoto systému.
pub fn is_lasting(exe: &Path) -> bool {
    stays(exe, &std::env::temp_dir())
}

/// Bude program na stejném místě i po restartu? Ne, když běží přímo z archivu, z připojeného
/// obrazu disku, nebo z náhodné složky, kam macOS přesouvá stažené aplikace.
fn stays(exe: &Path, temp: &Path) -> bool {
    let translocated = exe.components().any(|part| part.as_os_str() == "AppTranslocation");
    !(translocated || exe.starts_with(temp) || exe.starts_with("/Volumes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lasting_place_starts_after_sign_in() {
        let temp = Path::new("/tmp/uzivatel");
        let stays = |path: &str| stays(Path::new(path), temp);
        assert!(stays("/usr/bin/dropcord-desktop"));
        assert!(stays("/Applications/Dropcord.app/Contents/MacOS/dropcord-desktop"));
        assert!(!stays("/Volumes/Dropcord/Dropcord.app/Contents/MacOS/dropcord-desktop"));
        assert!(!stays("/private/var/folders/a/b/T/AppTranslocation/c/d/Dropcord.app"));
        assert!(!stays("/tmp/uzivatel/Temp1_Dropcord.zip/dropcord-desktop.exe"));
    }

    #[test]
    fn first_use_ends_with_the_first_setting() {
        let dir = tempfile::tempdir().unwrap();
        let (host, clients) = (HostStore::new(dir.path()), ClientStore::new(dir.path()));
        assert!(is_first_use(&host, &clients));
        let relay = dropcord_core::Relay::new("https://relay.example.org").unwrap();
        let settings = dropcord_core::HostSettings::new(
            "Pokus".to_owned(),
            relay,
            "127.0.0.1:8080".parse().unwrap(),
        );
        let save = |saved: &mut Option<_>| {
            *saved = Some(settings);
            Ok(())
        };
        host.update_or_create(save).unwrap();
        assert!(!is_first_use(&host, &clients));
    }

    #[test]
    fn the_choice_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        decide(&data);
        assert!(data.join(DECIDED).exists());
    }
}
