//! Kolik tokenů kterého modelu kdo spotřeboval, po dnech. Jen počty, nikdy obsah.

use std::collections::BTreeMap;

use iroh::EndpointId;
use serde::{Deserialize, Serialize};

use crate::{Usage, disclosure::shown_name, limits::today, pairing::is_deceptive};

/// Kolik dní zpět se spotřeba uchovává, včetně dneška.
const KEPT_DAYS: u64 = 90;
/// Kolik modelů za den klient od poskytovatele přijme.
const MAX_MODELS: usize = 100;

/// Spotřeba podle dne (od roku 1970, UTC) a skutečného názvu modelu.
pub(crate) type Days = BTreeMap<u64, BTreeMap<String, Usage>>;

/// U hostitele spotřeba jednotlivých zařízení, u klienta to, co čerpal od hostitelů.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct History(BTreeMap<EndpointId, Days>);

/// Spotřeba jednoho modelu jedním zařízením, nebo od jednoho hostitele.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spending {
    pub who: EndpointId,
    pub model: String,
    pub usage: Usage,
}

impl History {
    /// Součty za posledních `days` dní včetně dneška, od největší spotřeby.
    pub fn last(&self, days: u64) -> Vec<Spending> {
        let first = (today() + 1).saturating_sub(days);
        let mut sums: BTreeMap<(EndpointId, &String), Usage> = BTreeMap::new();
        for (who, days) in &self.0 {
            for (model, usage) in days.range(first..).flat_map(|(_, models)| models) {
                sums.entry((*who, model)).or_default().add(*usage);
            }
        }
        let rows = sums.into_iter();
        let mut rows: Vec<_> = rows
            .map(|((who, model), usage)| Spending { who, model: model.clone(), usage })
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.usage.tokens()));
        rows
    }

    /// Dnešní součet za každé zařízení.
    pub(crate) fn today(&self) -> BTreeMap<EndpointId, Usage> {
        let mut sums: BTreeMap<EndpointId, Usage> = BTreeMap::new();
        for row in self.last(1) {
            sums.entry(row.who).or_default().add(row.usage);
        }
        sums
    }

    pub(crate) fn add(&mut self, day: u64, who: EndpointId, model: &str, usage: Usage) {
        let models = self.0.entry(who).or_default().entry(day).or_default();
        models.entry(model.to_owned()).or_default().add(usage);
        self.forget_old();
    }

    /// Spotřeba zařízení, jak ji samo uvidí, tedy bez cest k souborům.
    pub(crate) fn of(&self, who: EndpointId, since: u64) -> Days {
        let mut shown = Days::new();
        for (day, models) in self.0.get(&who).into_iter().flat_map(|days| days.range(since..)) {
            for (model, usage) in models {
                let models = shown.entry(*day).or_default();
                models.entry(shown_name(model).to_owned()).or_default().add(*usage);
            }
        }
        shown
    }

    /// Od kterého dne se má klient hostitele zeptat. Poslední známý den ještě nemusel skončit.
    pub(crate) fn known_until(&self, who: EndpointId) -> u64 {
        self.0.get(&who).and_then(|days| days.keys().next_back()).copied().unwrap_or(0)
    }

    /// Převezme dny od hostitele. Údaje nejde ověřit, proto aspoň nesmí zaplnit disk.
    pub(crate) fn replace(&mut self, who: EndpointId, received: Days) {
        for (day, models) in received.into_iter().filter(|(day, _)| *day <= today() + 1) {
            let models = models.into_iter().take(MAX_MODELS).map(|(model, usage)| {
                (model.chars().filter(|c| !is_deceptive(*c)).take(200).collect(), usage)
            });
            self.0.entry(who).or_default().insert(day, models.collect());
        }
        self.forget_old();
    }

    fn forget_old(&mut self) {
        let first = (today() + 1).saturating_sub(KEPT_DAYS);
        for days in self.0.values_mut() {
            days.retain(|day, _| *day >= first);
        }
        self.0.retain(|_, days| !days.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    const ONE: Usage = Usage { requests: 1, input_tokens: 10, output_tokens: 5 };

    fn device() -> EndpointId {
        SecretKey::generate().public()
    }

    #[test]
    fn sums_follow_the_period_model_and_device() {
        let (petr, jana) = (device(), device());
        let mut history = History::default();
        history.add(today(), petr, "maly", ONE);
        history.add(today() - 6, petr, "maly", ONE);
        history.add(today() - 7, petr, "maly", ONE);
        history.add(today(), jana, "velky", ONE);
        let rows = |days| -> Vec<_> {
            let rows = history.last(days).into_iter();
            rows.map(|row| (row.who, row.model, row.usage.requests)).collect()
        };
        assert_eq!(rows(1).len(), 2);
        assert_eq!(rows(7)[0], (petr, "maly".to_owned(), 2));
        assert_eq!(rows(30)[0], (petr, "maly".to_owned(), 3));
        assert_eq!(history.today()[&petr], ONE);
    }

    #[test]
    fn old_days_disappear_and_saved_form_is_readable() {
        let petr = device();
        let mut history = History::default();
        history.add(today() - KEPT_DAYS, petr, "maly", ONE);
        assert_eq!(history, History::default());
        history.add(today() + 1 - KEPT_DAYS, petr, "maly", ONE);
        let saved = serde_json::to_string(&history).unwrap();
        assert_eq!(serde_json::from_str::<History>(&saved).unwrap(), history);
    }

    #[test]
    fn device_does_not_see_where_the_model_is_stored() {
        let petr = device();
        let mut history = History::default();
        for model in ["/home/petr/maly.gguf", "/data/maly.gguf"] {
            history.add(today(), petr, model, ONE);
        }
        let twice = Usage { requests: 2, input_tokens: 20, output_tokens: 10 };
        let expected = Days::from([(today(), [("maly.gguf".to_owned(), twice)].into())]);
        assert_eq!(history.of(petr, 0), expected);
    }

    #[test]
    fn received_days_replace_known_ones_and_nonsense_is_dropped() {
        let host = device();
        let mut history = History::default();
        history.add(today(), host, "maly", ONE);
        let received = |day, model: &str| Days::from([(day, [(model.to_owned(), ONE)].into())]);
        history.replace(host, received(today(), "velky\u{1b}"));
        history.replace(host, received(today() + 500, "maly"));
        assert_eq!(history.of(host, 0), received(today(), "velky"));
        assert_eq!(history.known_until(host), today());
    }
}
