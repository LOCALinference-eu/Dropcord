//! Dropcord v liště systému.
//!
//! Na pozadí běží jen jádro. Okno vzniká až při otevření a při zavření i minimalizaci
//! zaniká, takže jeho paměť se platí, jen když je vidět.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod commands;
mod notice;
mod startup;
mod tray;
mod update;

use std::{path::PathBuf, time::Duration};

use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

use crate::app::App;

/// Spuštění bez okna, například po přihlášení do systému.
const HIDDEN: &str = "--hidden";
/// Ukončí běžící aplikaci, například před její aktualizací.
const QUIT: &str = "--quit";
const WINDOW: &str = "main";
/// Proměnná s jinou složkou pro nastavení, například na zkoušku.
const OWN_DATA_DIR: &str = "DROPCORD_DATA_DIR";
/// Rychlé změny, například počítadla tokenů, se zveřejní najednou.
const PUBLISH_INTERVAL: Duration = Duration::from_millis(250);

fn main() {
    let dir = std::env::var_os(OWN_DATA_DIR).map(PathBuf::from);
    let dir = dir.or_else(|| Some(dirs::data_local_dir()?.join("dropcord")));
    let dir = dir.expect("cannot find the data folder");
    // Jádro žije stejně dlouho jako program.
    let core: &'static App = Box::leak(Box::new(App::new(dir.clone())));

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if args.iter().any(|arg| arg == QUIT) { app.exit(0) } else { open_window(app) }
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![HIDDEN])))
        .manage(core)
        .manage(DataDir(dir))
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::usage,
            commands::relay_loads,
            commands::engine_models,
            commands::probe_engine,
            commands::find_engines,
            commands::computer_name,
            commands::save_host,
            commands::choose_model,
            commands::switch_model,
            commands::share_on_battery,
            commands::owner_first,
            commands::engine_reports_activity,
            commands::set_schedule,
            commands::pause,
            commands::resume,
            commands::invite,
            commands::set_limits,
            commands::pause_device,
            commands::remove_device,
            commands::read_link,
            commands::connect,
            commands::forget,
            commands::rename,
            commands::set_backup,
            commands::forget_old_relay,
            commands::connect_agent,
            commands::open_help,
            commands::open_report,
            commands::open_partner,
            commands::open_terms,
            commands::open_own_relay,
            commands::open_notes,
            commands::check_updates,
            commands::check_now,
            commands::set_automatic,
            commands::set_notices,
            commands::install_update,
            commands::whats_new,
            commands::close_news,
            commands::autostart,
            commands::set_autostart,
            commands::quit,
        ])
        .setup(move |app| {
            if std::env::args().any(|arg| arg == QUIT) {
                app.handle().exit(0);
                return Ok(());
            }
            core.begin(&app.state::<DataDir>().0);
            show_in_dock(app.handle(), false);
            tray::create(app.handle(), core)?;
            startup::follow_program(app.handle());
            tauri::async_runtime::spawn(core.keep_running());
            tauri::async_runtime::spawn(core.follow_updates());
            tauri::async_runtime::spawn(update::keep_current(app.handle().clone(), core));
            tauri::async_runtime::spawn(publish(app.handle().clone(), core));
            if !std::env::args().any(|arg| arg == HIDDEN) {
                open_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Skryté okno by drželo prohlížeč v paměti, proto se i při minimalizaci zruší.
            match event {
                WindowEvent::Resized(_) if window.is_minimized().unwrap_or(false) => {
                    let _ = window.destroy();
                }
                WindowEvent::Destroyed => show_in_dock(window.app_handle(), false),
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("cannot start the application")
        .run(move |_app, event| match event {
            // Bez okna program běží dál v liště. Ukončení z nabídky má kód.
            RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
            // V macOS se běžící aplikace podruhé nespustí, systém jí jen řekne, že ji někdo otevřel.
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => open_window(_app),
            RunEvent::Exit => tauri::async_runtime::block_on(core.shutdown()),
            _ => {}
        });
}

struct DataDir(PathBuf);

/// V macOS je aplikace v Docku a mezi okny, jen když má otevřené okno. Jinak je pouze v liště.
fn show_in_dock(_app: &AppHandle, _visible: bool) {
    #[cfg(target_os = "macos")]
    let _ = _app.set_activation_policy(match _visible {
        true => tauri::ActivationPolicy::Regular,
        false => tauri::ActivationPolicy::Accessory,
    });
}

pub fn open_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.set_focus();
        return;
    }
    let app = app.clone();
    // Ve Windows by vytvoření okna přímo v obsluze události program zablokovalo.
    tauri::async_runtime::spawn(async move {
        let opened = WebviewWindowBuilder::new(&app, WINDOW, WebviewUrl::default())
            .title("Dropcord")
            .inner_size(620.0, 640.0)
            .min_inner_size(440.0, 420.0)
            .data_directory(app.state::<DataDir>().0.join("webview"))
            .build();
        match opened {
            Ok(window) => {
                show_in_dock(&app, true);
                let _ = window.set_focus();
                app.state::<&'static App>().check_on_open().await;
            }
            Err(err) => eprintln!("cannot open the window: {err}"),
        }
    });
}

/// Posílá změny stavu do lišty a otevřenému oknu. O důležitých dá vědět i systémovým oznámením.
async fn publish(app: AppHandle, core: &'static App) {
    let mut before = None;
    loop {
        let snapshot = core.snapshot().await;
        tray::show(&app, &snapshot);
        if app.get_webview_window(WINDOW).is_some() {
            let _ = app.emit("state", &snapshot);
        }
        for slowed in &snapshot.slowed {
            // O jednom serveru jednou, i když zpomaluje obě strany.
            if core.notices.is_due(&slowed.slowdown.relay) {
                let dir = &app.state::<DataDir>().0;
                notice::show(&app, dir, "The relay server is slow", &slowed.text);
            }
        }
        // Kdo se na okno dívá, vidí změnu tam.
        let window = app.get_webview_window(WINDOW);
        let is_watched = window.is_some_and(|window| window.is_focused().unwrap_or(false));
        for event in before.as_ref().map(|before| snapshot.events(before)).unwrap_or_default() {
            let is_due = match &event.about {
                Some(about) => core.notices.is_due(about),
                None => core.notices.enabled(),
            };
            if is_due && !is_watched {
                notice::show(&app, &app.state::<DataDir>().0, event.title, &event.text);
            }
        }
        before = Some(snapshot);
        tokio::time::sleep(PUBLISH_INTERVAL).await;
        core.changed.notified().await;
    }
}
