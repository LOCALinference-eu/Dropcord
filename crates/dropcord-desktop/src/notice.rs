//! Oznámení systému. Klepnutí na něj otevře okno. V macOS to udělá systém sám, když je
//! aplikace na popředí.
//!
//! Neúspěch se nehlásí: totéž je vidět v okně i na ikoně v liště.

use std::path::Path;

use tauri::AppHandle;

/// Zobrazí oznámení na pozadí. Do složky `dir` si Windows uloží ikonu.
pub fn show(app: &AppHandle, dir: &Path, title: &str, text: &str) {
    let (app, dir) = (app.clone(), dir.to_owned());
    let (title, text) = (title.to_owned(), text.to_owned());
    // Čeká na odpověď systému, v Linuxu i na klepnutí.
    std::thread::spawn(move || send(&app, &dir, &title, &text));
}

#[cfg(windows)]
fn send(app: &AppHandle, dir: &Path, title: &str, text: &str) -> Option<()> {
    use tauri_winrt_notification::Toast;

    // Bez zápisu v registru by oznámení neslo cizí název, nebo se neukázalo vůbec. Instalátor
    // ho při odinstalaci smaže.
    let id = &app.config().identifier;
    let icon = dir.join("icon.png");
    std::fs::write(&icon, include_bytes!("../icons/icon.png")).ok()?;
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    let key = windows_registry::CURRENT_USER.create(key).ok()?;
    key.set_string("DisplayName", "Dropcord").ok()?;
    key.set_string("IconUri", icon.to_string_lossy()).ok()?;

    let app = app.clone();
    let clicked = move |_| {
        crate::open_window(&app);
        Ok(())
    };
    Toast::new(id).title(title).text1(text).on_activated(clicked).show().ok()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn send(app: &AppHandle, _: &Path, title: &str, text: &str) -> Option<()> {
    // Prostředí text zobrazuje jako HTML a jsou v něm názvy od druhé strany.
    let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let sent = notify_rust::Notification::new()
        .appname("Dropcord")
        .icon("dropcord-desktop")
        .summary(title)
        .body(&text)
        .action("default", "Open Dropcord")
        .show()
        .ok()?;
    sent.wait_for_action(|action| {
        if action == "default" {
            crate::open_window(app);
        }
    });
    Some(())
}

#[cfg(target_os = "macos")]
fn send(app: &AppHandle, _: &Path, title: &str, text: &str) -> Option<()> {
    // Podruhé vrátí chybu, že už je nastavená.
    let _ = notify_rust::set_application(&app.config().identifier);
    notify_rust::Notification::new().summary(title).body(text).show().ok()?;
    Some(())
}
