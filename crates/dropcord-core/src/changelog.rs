//! Co je ve kterých verzích nového. Text je přímo v programu, takže ho jde ukázat hned po
//! aktualizaci a bez internetu. Ze stejného souboru je i stránka na webu a popis vydání.

use serde::Serialize;

const TEXT: &str = include_str!("../../../CHANGELOG.md");

/// Novinky jedné verze.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Release {
    pub version: &'static str,
    /// Den vydání, například `2026-12-25`. Chybí, dokud verze nevyšla.
    pub date: Option<&'static str>,
    pub changes: Vec<Change>,
}

/// Jedna novinka. Důležité změny mají krátký nadpis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub title: Option<&'static str>,
    pub text: &'static str,
}

/// Novinky všech verzí, nejnovější první.
pub fn changelog() -> Vec<Release> {
    read(TEXT)
}

/// Verze je `## 1.2.3 (2026-12-25)` a pod ní řádky `- **Nadpis.** Text` nebo `- Text`.
fn read(text: &'static str) -> Vec<Release> {
    let mut releases: Vec<Release> = Vec::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let (version, date) = match heading.split_once(" (") {
                Some((version, date)) => (version, Some(date.trim_end_matches(')'))),
                None => (heading, None),
            };
            releases.push(Release { version, date, changes: Vec::new() });
        } else if let (Some(item), Some(release)) = (line.strip_prefix("- "), releases.last_mut()) {
            let titled = item.strip_prefix("**").and_then(|item| item.split_once(".** "));
            release.changes.push(match titled {
                Some((title, text)) => Change { title: Some(title), text },
                None => Change { title: None, text: item },
            });
        }
    }
    releases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::numbers;

    /// Vydání se bez popisu novinek nepovede.
    #[test]
    fn every_version_is_described() {
        let releases = changelog();
        let versions: Vec<_> = releases.iter().map(|r| numbers(r.version).unwrap()).collect();
        assert!(versions.is_sorted_by(|newer, older| newer > older), "{versions:?}");
        assert!(releases.iter().any(|release| release.version == env!("CARGO_PKG_VERSION")));
        for release in &releases {
            assert!(!release.changes.is_empty(), "{} nemá novinky", release.version);
            let is_day = |day: &str| day.parse::<chrono::NaiveDate>().is_ok();
            assert!(release.date.is_none_or(is_day), "{:?}", release.date);
            for Change { title, text } in &release.changes {
                assert!(!text.contains("**") && !title.is_some_and(|t| t.contains('*')), "{text}");
            }
        }
        // Datum smí chybět jen verzi, která se teprve připravuje.
        assert!(releases.iter().skip(1).all(|release| release.date.is_some()));
        let described = releases.iter().map(|release| 2 + release.changes.len()).sum::<usize>();
        let written = TEXT.lines().skip(1).filter(|line| !line.is_empty()).count();
        assert_eq!(described - releases.len(), written, "některý řádek se nepřečetl");
    }

    #[test]
    fn headings_and_titles_are_optional_parts() {
        let read = read(
            "# X\n\n## 1.2.0\n\n- **Rychlejší.** Hodně.\n- Jen text\n\n## 1.1.9 (2027-01-31)\n\n- A\n",
        );
        assert_eq!(read[0].version, "1.2.0");
        assert_eq!(read[0].changes[0], Change { title: Some("Rychlejší"), text: "Hodně." });
        assert_eq!(read[0].changes[1], Change { title: None, text: "Jen text" });
        assert_eq!((read[1].version, read[1].date), ("1.1.9", Some("2027-01-31")));
    }
}
