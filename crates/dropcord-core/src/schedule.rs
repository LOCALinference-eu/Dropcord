//! Kdy se smí sdílet podle hodin tohoto počítače.

use std::fmt;

use chrono::{Datelike, Days, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Weekday};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Jeden čas od-do ve vybraných dnech. Výchozí je kdykoli.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    from: NaiveTime,
    /// Konec, který není po začátku, je až další den. Stejné časy tak znamenají 24 hodin.
    to: NaiveTime,
    /// Dny, kdy sdílení začíná. Prázdný seznam znamená každý den.
    days: Vec<Weekday>,
}

impl Schedule {
    /// Čas jako `18:00-08:00`, prázdný text znamená celý den.
    pub fn set_hours(&mut self, text: &str) -> Result<()> {
        let hours = match text.trim() {
            "" => Some(Default::default()),
            text => text
                .split_once('-')
                .and_then(|(from, to)| Some((from.parse().ok()?, to.parse().ok()?))),
        };
        (self.from, self.to) =
            hours.ok_or(Error::Schedule("enter the hours like this: 18:00-08:00"))?;
        Ok(())
    }

    /// Dny jako `mon,tue`, prázdný text znamená každý den.
    pub fn set_days(&mut self, text: &str) -> Result<()> {
        let days = text.split(',').map(str::trim).filter(|day| !day.is_empty());
        let days: Result<Vec<Weekday>, _> = days.map(str::parse).collect();
        self.days = days.map_err(|_| Error::Schedule("enter the days like this: mon,tue,sat"))?;
        self.days.sort_by_key(Weekday::num_days_from_monday);
        self.days.dedup();
        Ok(())
    }

    pub(crate) fn is_any_time(&self) -> bool {
        *self == Self::default()
    }

    fn starts_on(&self, day: Weekday) -> bool {
        self.days.is_empty() || self.days.contains(&day)
    }

    /// Porovnává jen údaj na hodinách, proto mu změna letního času nevadí.
    fn is_open(&self, now: NaiveDateTime) -> bool {
        let (day, time) = (now.weekday(), now.time());
        if self.from < self.to {
            return self.starts_on(day) && self.from <= time && time < self.to;
        }
        (self.starts_on(day) && self.from <= time) || (self.starts_on(day.pred()) && time < self.to)
    }

    /// Kdy sdílení začne. `None`, když je v tu chvíli povolené.
    fn next_start(&self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        if self.is_open(now) {
            return None;
        }
        let starts = (0..=7).map(|days| (now.date() + Days::new(days)).and_time(self.from));
        starts.filter(|start| self.starts_on(start.weekday())).find(|start| *start > now)
    }

    /// Jako [`Self::next_start`], jen v sekundách od roku 1970.
    pub(crate) fn opens(&self, at: u64) -> Option<u64> {
        let at = chrono::DateTime::from_timestamp(at.try_into().ok()?, 0)?;
        self.next_start(at.with_timezone(&Local).naive_local()).and_then(seconds)
    }
}

/// Při posunu na letní čas hodina na hodinách chybí, začne se tedy o hodinu později.
fn seconds(local: NaiveDateTime) -> Option<u64> {
    let times = [local, local + TimeDelta::hours(1)];
    let time = times.iter().find_map(|time| time.and_local_timezone(Local).latest())?;
    time.timestamp().try_into().ok()
}

/// Přečte konec přístupu: doba od teď jako `30d` nebo `12h`, den jako `2027-01-31`, který ještě
/// celý platí, nebo `never`. Prázdný text znamená totéž co `never`.
pub(crate) fn read_end(text: &str) -> Result<Option<u64>> {
    let text = text.trim();
    if text.is_empty() || text == "never" {
        return Ok(None);
    }
    let now = Local::now().timestamp().try_into().unwrap_or_default();
    let end = match text.parse::<NaiveDate>() {
        Ok(day) => day.succ_opt().and_then(|day| seconds(day.and_time(NaiveTime::MIN))),
        Err(_) => duration(text).and_then(|length| u64::checked_add(now, length)),
    };
    // Vzdálenější konec by už nešel převést na datum.
    let end = end.filter(|end| *end < MAX_END);
    let end = end.ok_or(Error::End("use for example 30d, 2027-01-31 or never"))?;
    if end <= now { Err(Error::End("it must be in the future")) } else { Ok(Some(end)) }
}

/// Začátek roku 9999.
const MAX_END: u64 = 253_370_764_800;

fn duration(text: &str) -> Option<u64> {
    let unit = match text.chars().last()? {
        'm' => 60,
        'h' => 60 * 60,
        'd' => 24 * 60 * 60,
        _ => return None,
    };
    let count = &text[..text.len() - 1];
    let digits = count.bytes().all(|byte| byte.is_ascii_digit());
    count.parse::<u64>().ok().filter(|count| digits && *count > 0)?.checked_mul(unit)
}

/// Konec přístupu do věty, podle hodin tohoto počítače. O půlnoci končí předchozí den.
pub fn end_text(end: u64) -> String {
    let time = i64::try_from(end).ok().and_then(|end| chrono::DateTime::from_timestamp(end, 0));
    let Some(time) = time.map(|time| time.with_timezone(&Local).naive_local()) else {
        return "unknown".to_owned();
    };
    match (time.time() == NaiveTime::MIN, time.date().pred_opt()) {
        (true, Some(last)) => last.to_string(),
        _ => time.format("%Y-%m-%d %H:%M").to_string(),
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.from == self.to && self.from == NaiveTime::MIN {
            true => write!(f, "any time")?,
            false => write!(f, "{} to {}", self.from.format("%H:%M"), self.to.format("%H:%M"))?,
        }
        if !self.days.is_empty() {
            let days: Vec<_> = self.days.iter().map(ToString::to_string).collect();
            write!(f, " on {}", days.join(", "))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schedule(hours: &str, days: &str) -> Schedule {
        let mut schedule = Schedule::default();
        schedule.set_hours(hours).unwrap();
        schedule.set_days(days).unwrap();
        schedule
    }

    /// Den v týdnu od 5. 1. 2026, což je pondělí.
    fn at(day: u32, time: &str) -> NaiveDateTime {
        let monday = chrono::NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        (monday + Days::new(day.into())).and_time(time.parse().unwrap())
    }

    #[test]
    fn default_never_closes() {
        for hour in 0..24 * 7 {
            let time = at(0, "00:00") + TimeDelta::hours(hour);
            assert_eq!(Schedule::default().next_start(time), None);
        }
        assert_eq!(Schedule::default().to_string(), "any time");
    }

    #[test]
    fn day_range_includes_the_start_and_not_the_end() {
        let day = schedule("08:00-16:30", "");
        assert_eq!(day.next_start(at(0, "07:59")), Some(at(0, "08:00")));
        assert_eq!(day.next_start(at(0, "08:00")), None);
        assert_eq!(day.next_start(at(0, "16:29")), None);
        assert_eq!(day.next_start(at(0, "16:30")), Some(at(1, "08:00")));
    }

    #[test]
    fn night_belongs_to_the_day_it_starts() {
        let friday = schedule("18:00-08:00", "fri");
        assert_eq!(friday.next_start(at(4, "07:00")), Some(at(4, "18:00")));
        assert_eq!(friday.next_start(at(4, "18:00")), None);
        assert_eq!(friday.next_start(at(5, "07:59")), None);
        // V sobotu večer už ne, další pátek je za týden.
        assert_eq!(friday.next_start(at(5, "08:00")), Some(at(11, "18:00")));
        assert_eq!(friday.next_start(at(5, "19:00")), Some(at(11, "18:00")));
        assert_eq!(friday.to_string(), "18:00 to 08:00 on Fri");
    }

    #[test]
    fn whole_weekend_has_no_gap() {
        let weekend = schedule("", "sun, Saturday,sun");
        assert_eq!(weekend.next_start(at(4, "23:59")), Some(at(5, "00:00")));
        for hour in 0..48 {
            assert_eq!(weekend.next_start(at(5, "00:00") + TimeDelta::hours(hour)), None);
        }
        assert_eq!(weekend.next_start(at(7, "00:00")), Some(at(12, "00:00")));
        assert_eq!(weekend.to_string(), "any time on Sat, Sun");
    }

    /// Na počítači s letním časem projde i hodina, která chybí, a ta, která je dvakrát.
    #[test]
    fn every_local_time_of_the_year_has_an_instant() {
        let mut last = 0;
        for quarter in 0..365 * 24 * 4 {
            let now = seconds(at(0, "00:00") + TimeDelta::minutes(quarter * 15)).unwrap();
            assert!(now + 3600 >= last, "{quarter}");
            last = now;
        }
    }

    #[test]
    fn end_of_access_is_read_and_shown() {
        let now = u64::try_from(Local::now().timestamp()).unwrap();
        assert_eq!(read_end("").unwrap(), None);
        assert_eq!(read_end("never").unwrap(), None);
        for (text, length) in [("5m", 300), ("12h", 43_200), ("30d", 2_592_000)] {
            let end = read_end(text).unwrap().unwrap();
            assert!((now + length..=now + length + 5).contains(&end), "{text}");
        }
        // Zadaný den ještě platí celý.
        let end = read_end("2999-12-31").unwrap().unwrap();
        assert_eq!(end_text(end), "2999-12-31");
        assert_eq!(end_text(end - 60), "2999-12-31 23:59");
        let today = Local::now().date_naive();
        assert!(read_end(&today.to_string()).unwrap().unwrap() > now);
        assert!(read_end(&today.pred_opt().unwrap().to_string()).is_err());

        for wrong in
            ["30", "0d", "-1d", "+1d", "d", "1w", "2026-02-30", "31.1.2027", "5€", "9999-01-01"]
        {
            assert!(read_end(wrong).is_err(), "{wrong}");
        }
        assert!(read_end(&format!("{}d", u64::MAX)).is_err());
        assert_eq!(end_text(u64::MAX), "unknown");
    }

    #[test]
    fn saved_form_is_readable_and_mistakes_are_errors() {
        let saved = r#"{"from":"18:00","to":"08:00","days":["mon"]}"#;
        let read: Schedule = serde_json::from_str(saved).unwrap();
        assert_eq!(read, schedule("18:00-08:00", "mon"));
        let written = serde_json::to_string(&read).unwrap();
        assert_eq!(written, r#"{"from":"18:00:00","to":"08:00:00","days":["Mon"]}"#);

        for wrong in ["18:00", "18-08", "25:00-08:00", "18:00-", "x"] {
            assert!(Schedule::default().set_hours(wrong).is_err(), "{wrong}");
        }
        assert!(Schedule::default().set_days("mon,xyz").is_err());
    }
}
