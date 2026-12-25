//! Ikona a nabídka v liště.

use std::sync::Mutex;

use tauri::{
    AppHandle, Manager, Wry,
    image::Image,
    include_image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::{
    app::{App, Snapshot},
    commands::{pause_sharing, resume_sharing},
    open_window,
};

const ON: Image<'_> = include_image!("icons/tray-on.png");
const PAUSED: Image<'_> = include_image!("icons/tray-paused.png");
const OFF: Image<'_> = include_image!("icons/tray-off.png");

struct Items {
    status: MenuItem<Wry>,
    pause_hour: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    resume: MenuItem<Wry>,
    /// Co lišta právě ukazuje, aby se nepřekreslovala zbytečně.
    shown: Mutex<Option<Look>>,
}

pub fn create(app: &AppHandle, core: &'static App) -> tauri::Result<()> {
    let item =
        |id: &str, text: &str, enabled| MenuItem::with_id(app, id, text, enabled, None::<&str>);
    let items = Items {
        status: item("status", "Starting", false)?,
        pause_hour: item("pause-hour", "Pause for 1 hour", false)?,
        pause: item("pause", "Pause until I resume", false)?,
        resume: item("resume", "Resume sharing", false)?,
        shown: Mutex::default(),
    };
    let menu = Menu::with_items(
        app,
        &[
            &items.status,
            &PredefinedMenuItem::separator(app)?,
            &item("open", "Open Dropcord", true)?,
            &items.pause_hour,
            &items.pause,
            &items.resume,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit and disconnect", true)?,
        ],
    )?;
    app.manage(items);
    TrayIconBuilder::with_id("main")
        .icon(OFF)
        .tooltip("Dropcord")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| {
            // Chybu uvidí uživatel v okně, pozastavení se v liště neprojeví.
            let _ = match event.id().as_ref() {
                "open" => {
                    open_window(app);
                    Ok(())
                }
                "pause-hour" => pause_sharing(core, Some(60)),
                "pause" => pause_sharing(core, None),
                "resume" => resume_sharing(core),
                "quit" => {
                    app.exit(0);
                    Ok(())
                }
                _ => Ok(()),
            };
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[derive(Clone, PartialEq)]
struct Look {
    icon: Icon,
    text: String,
    /// Některý relay zpomaluje tuto nebo druhou stranu.
    slow: bool,
    can_pause: bool,
    can_resume: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    On,
    Paused,
    Off,
}

fn look(snapshot: &Snapshot) -> Look {
    use dropcord_core::Paused;

    let connected = snapshot.clients.iter().filter(|c| matches!(c.link, "direct" | "relay"));
    let connected = connected.count();
    let host = snapshot.host.as_ref();
    let paused = host.and_then(|host| host.paused);
    let (icon, sharing) = match (host, paused) {
        (None, _) => (Icon::Off, None),
        (Some(_), Some(Paused::Battery)) => (Icon::Paused, Some("Paused while on battery")),
        (Some(_), Some(Paused::Schedule { .. })) => (Icon::Paused, Some("Paused by the schedule")),
        (Some(_), Some(_)) => (Icon::Paused, Some("Sharing is paused")),
        (Some(host), None) if host.running => (Icon::On, Some("Sharing is on")),
        (Some(_), None) => (Icon::Off, Some("Sharing is not running")),
    };
    let mut parts: Vec<String> = sharing.into_iter().map(ToOwned::to_owned).collect();
    let devices = host.map_or(0, |host| host.devices.iter().filter(|d| d.route.is_some()).count());
    if devices > 0 {
        parts.push(format!("devices connected: {devices}"));
    }
    if connected > 0 {
        parts.push(format!("shared models in use: {connected}"));
    }
    let slow = !snapshot.slowed.is_empty();
    if slow {
        parts.push("the relay server is slow".to_owned());
    }
    Look {
        icon: if icon == Icon::Off && connected > 0 { Icon::On } else { icon },
        text: if parts.is_empty() { "Nothing is running".to_owned() } else { parts.join(", ") },
        slow,
        can_pause: host.is_some() && !matches!(paused, Some(Paused::Manual { .. })),
        can_resume: matches!(paused, Some(Paused::Manual { .. })),
    }
}

/// Oranžová tečka v pravém dolním rohu, s mezerou kolem, aby byla vidět na každém pozadí.
fn with_dot(icon: &Image<'_>) -> Image<'static> {
    const ORANGE: [u8; 4] = [0xff, 0x8a, 0x00, 0xff];
    let (width, height) = (icon.width(), icon.height());
    let radius = f64::from(width.min(height)) * 0.27;
    let center = (f64::from(width) - radius, f64::from(height) - radius);
    let mut rgba = icon.rgba().to_vec();
    let positions = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    for (pixel, (x, y)) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(positions) {
        let distance = (f64::from(x) + 0.5 - center.0).hypot(f64::from(y) + 0.5 - center.1);
        if distance <= radius {
            *pixel = ORANGE;
        } else if distance <= radius * 1.25 {
            pixel.fill(0);
        }
    }
    Image::new_owned(rgba, width, height)
}

pub fn show(app: &AppHandle, snapshot: &Snapshot) {
    let (items, look) = (app.state::<Items>(), look(snapshot));
    let mut shown = items.shown.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if shown.as_ref() == Some(&look) {
        return;
    }
    // Neúspěch lišty nesmí zastavit sdílení.
    let _ = items.status.set_text(&look.text);
    let _ = items.pause_hour.set_enabled(look.can_pause);
    let _ = items.pause.set_enabled(look.can_pause);
    let _ = items.resume.set_enabled(look.can_resume);
    if let Some(tray) = app.tray_by_id("main") {
        let icon = match look.icon {
            Icon::On => ON,
            Icon::Paused => PAUSED,
            Icon::Off => OFF,
        };
        let _ = tray.set_icon(Some(if look.slow { with_dot(&icon) } else { icon }));
        let _ = tray.set_tooltip(Some(format!("Dropcord: {}", look.text)));
    }
    *shown = Some(look);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_covers_only_the_corner() {
        let dotted = with_dot(&ON);
        assert_eq!((dotted.width(), dotted.height()), (ON.width(), ON.height()));
        let pixel = |image: &Image<'_>, x: u32, y: u32| {
            let start = ((y * image.width() + x) * 4) as usize;
            image.rgba()[start..start + 4].to_vec()
        };
        let (last, middle) = (ON.width() - 1, ON.width() / 4);
        assert_eq!(pixel(&dotted, last - middle, last - middle), [0xff, 0x8a, 0, 0xff]);
        assert_eq!(pixel(&dotted, middle, middle), pixel(&ON, middle, middle));
    }
}
