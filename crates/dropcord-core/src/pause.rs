//! Kdy poskytovatel právě nesdílí. Jeho počítač a model mají vždy přednost.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{HostSettings, limits::seconds};

/// Pozastavení, které poskytovatel zapnul sám.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pause {
    /// Konec v sekundách od roku 1970, `None` znamená do odvolání.
    pub until: Option<u64>,
}

/// Proč se právě nesdílí. Zařízení se důvod nedozví.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "reason")]
pub enum Paused {
    Manual {
        until: Option<u64>,
    },
    /// Mimo povolený čas. `until` je začátek dalšího sdílení.
    Schedule {
        until: u64,
    },
    Battery,
}

impl HostSettings {
    /// Pozastaví sdílení všem, bez `duration` do odvolání.
    pub fn pause(&mut self, duration: Option<Duration>) {
        self.pause =
            Some(Pause { until: duration.map(|time| seconds().saturating_add(time.as_secs())) });
    }

    /// Zruší ruční pozastavení. Rozvrh a baterie platí dál.
    pub fn resume(&mut self) {
        self.pause = None;
    }

    /// Důvody platí současně, takže připojení napájení nezruší ruční pozastavení.
    pub fn paused(&self, on_battery: bool) -> Option<Paused> {
        let now = seconds();
        let manual = self.pause.filter(|pause| pause.until.is_none_or(|until| until > now));
        // Když ruční pozastavení skončí mimo povolený čas, sdílení začne až potom.
        let resumes = |until| self.schedule.opens(until).unwrap_or(until);
        let schedule = self.schedule.opens(now).map(|until| Paused::Schedule { until });
        let battery = (on_battery && !self.share_on_battery).then_some(Paused::Battery);
        let manual = manual.map(|pause| Paused::Manual { until: pause.until.map(resumes) });
        manual.or(schedule).or(battery)
    }
}

/// Zda počítač běží na baterii. Když to nejde zjistit, tak ne.
pub fn on_battery() -> bool {
    system::on_battery().unwrap_or(false)
}

#[cfg(windows)]
mod system {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    pub(super) fn on_battery() -> Option<bool> {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: funkce jen vyplní předanou strukturu.
        let known = unsafe { GetSystemPowerStatus(&mut status) } != 0;
        // 0 je baterie, 1 síť a 255 neznámý stav.
        known.then_some(status.ACLineStatus == 0)
    }
}

#[cfg(target_os = "macos")]
mod system {
    pub(super) fn on_battery() -> Option<bool> {
        let output = std::process::Command::new("/usr/bin/pmset").args(["-g", "ps"]).output();
        Some(String::from_utf8_lossy(&output.ok()?.stdout).contains("'Battery Power'"))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::path::Path;

    pub(super) fn on_battery() -> Option<bool> {
        read(Path::new("/sys/class/power_supply"))
    }

    /// Na baterii je počítač, který se z ní vybíjí a nemá připojený žádný zdroj. Baterie
    /// bezdrátové myši a podobně se nepočítají, mají rozsah `Device`.
    pub(super) fn read(dir: &Path) -> Option<bool> {
        let mut discharging = false;
        for supply in std::fs::read_dir(dir).ok()?.flatten() {
            let value = |name: &str| {
                let text = std::fs::read_to_string(supply.path().join(name)).unwrap_or_default();
                text.trim().to_owned()
            };
            match value("type").as_str() {
                "Battery" if value("scope") != "Device" => {
                    discharging |= value("status") == "Discharging";
                }
                "Battery" => {}
                _ if value("online") == "1" => return Some(false),
                _ => {}
            }
        }
        Some(discharging)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Relay;

    fn settings() -> HostSettings {
        let relay = Relay::new("https://relay.example.org").unwrap();
        HostSettings::new("host".into(), relay, "127.0.0.1:1".parse().unwrap())
    }

    #[test]
    fn battery_pauses_unless_allowed() {
        let mut settings = settings();
        assert_eq!(settings.paused(false), None);
        assert_eq!(settings.paused(true), Some(Paused::Battery));
        settings.share_on_battery = true;
        assert_eq!(settings.paused(true), None);
    }

    #[test]
    fn manual_pause_ends_by_itself_or_by_hand() {
        let mut settings = settings();
        settings.pause(Some(Duration::ZERO));
        assert_eq!(settings.paused(false), None);
        assert_eq!(settings.paused(true), Some(Paused::Battery));
        settings.pause(Some(Duration::from_secs(60)));
        assert!(matches!(settings.paused(false), Some(Paused::Manual { until: Some(_) })));
        settings.pause(None);
        // Připojení napájení ruční pozastavení nezruší.
        assert_eq!(settings.paused(true), Some(Paused::Manual { until: None }));
        assert_eq!(settings.paused(false), Some(Paused::Manual { until: None }));
        settings.resume();
        assert_eq!(settings.paused(false), None);
    }

    #[test]
    fn schedule_applies_together_with_other_reasons() {
        let mut settings = settings();
        // Čas, který začíná za hodinu a trvá hodinu, teď určitě neplatí.
        let hour = |hours| (chrono::Local::now() + chrono::TimeDelta::hours(hours)).format("%H:%M");
        settings.schedule.set_hours(&format!("{}-{}", hour(1), hour(2))).unwrap();
        let Some(Paused::Schedule { until }) = settings.paused(false) else { panic!("sdílí se") };
        assert!(until > seconds());
        assert_eq!(settings.paused(true), Some(Paused::Schedule { until }));
        settings.pause(None);
        assert_eq!(settings.paused(false), Some(Paused::Manual { until: None }));
        settings.pause(Some(Duration::from_secs(60)));
        assert_eq!(settings.paused(false), Some(Paused::Manual { until: Some(until) }));
        settings.resume();
        settings.schedule.set_hours("").unwrap();
        assert_eq!(settings.paused(false), None);
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn linux_power_supplies_are_understood() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, values: &[(&str, &str)]| {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
            for (key, value) in values {
                std::fs::write(dir.path().join(name).join(key), format!("{value}\n")).unwrap();
            }
        };
        assert_eq!(system::read(dir.path()), Some(false));
        let mouse = [("type", "Battery"), ("scope", "Device"), ("status", "Discharging")];
        add("mouse", &mouse);
        assert_eq!(system::read(dir.path()), Some(false));
        add("BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        add("AC", &[("type", "Mains"), ("online", "0")]);
        assert_eq!(system::read(dir.path()), Some(true));
        add("AC", &[("online", "1")]);
        assert_eq!(system::read(dir.path()), Some(false));
    }
}
