//! Co smí které zařízení a kolik už spotřebovalo.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    History, HostStatus, Result, Route, Slowed,
    activity::{Activity, Busy},
    disclosure::shown_name,
    gateway::Refusal,
    host::replace,
    schedule::read_end,
};

const MINUTE: Duration = Duration::from_secs(60);
const DAY: u64 = 24 * 60 * 60;

/// Oprávnění a limity jednoho zařízení. `None` znamená bez limitu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub models: Models,
    /// Požadavky na model za posledních 60 sekund.
    pub requests_per_minute: Option<u32>,
    /// Vstupní i výstupní tokeny od půlnoci UTC. Kontroluje se před požadavkem, takže
    /// rozběhnuté požadavky mohou limit překročit.
    pub tokens_per_day: Option<u64>,
    /// Nejvyšší délka jedné odpovědi. Vyšší hodnota v požadavku se sníží.
    pub max_output_tokens: Option<u64>,
    /// Současně běžící a čekající požadavky.
    pub max_concurrent: u32,
    /// Dočasně zastavené zařízení zůstane připojené, ale nic nedostane.
    #[serde(default)]
    pub paused: bool,
    /// Kdy přístup skončí, v sekundách od roku 1970. Bez konce se neukládá, aby soubor přečetla
    /// i starší verze.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<u64>,
}

impl Policy {
    pub fn new(models: Models) -> Self {
        Self {
            models,
            requests_per_minute: None,
            tokens_per_day: None,
            max_output_tokens: None,
            max_concurrent: 2,
            paused: false,
            ends: None,
        }
    }

    /// Kdy přístup skončí: za dobu jako `30d`, po dni jako `2027-01-31`, nebo `never`.
    pub fn set_end(&mut self, text: &str) -> Result<()> {
        self.ends = read_end(text)?;
        Ok(())
    }

    pub fn has_ended(&self) -> bool {
        self.ends.is_some_and(|end| end <= seconds())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Models {
    /// Všechny modely, které má engine právě načtené, i ty, které přibudou později.
    All,
    /// Přesné názvy, jak je engine uvádí ve `/v1/models`, nebo [`Models::AUTO`].
    Only(BTreeSet<String>),
}

impl Models {
    /// Stálý název pro model, který má poskytovatel právě načtený. Aplikace klienta se na něj
    /// nastaví jednou a výměna modelu se jí netýká.
    pub const AUTO: &str = "auto";

    /// Jen právě načtený model, ať je to kterýkoli.
    pub fn auto() -> Self {
        Self::Only([Self::AUTO.to_owned()].into())
    }

    pub fn allows(&self, model: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(models) => {
                models.iter().any(|name| name == model || shown_name(name) == model)
            }
        }
    }
}

/// Dnešní spotřeba zařízení, počítá se od půlnoci UTC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl Usage {
    pub fn tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.requests = self.requests.saturating_add(other.requests);
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
    }
}

/// Limity jednoho zařízení a jeho dnešní spotřeba, jak mu je hlásí hostitel. Strany mohou mít
/// různé verze, proto co chybí, není známé, a co je navíc, se přeskočí.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Allowance {
    pub tokens_per_day: Option<u64>,
    pub requests_per_minute: Option<u32>,
    pub max_output_tokens: Option<u64>,
    pub max_concurrent: Option<u32>,
    pub today: Usage,
    /// Kdy přístup skončí, v sekundách od roku 1970.
    pub ends: Option<u64>,
    /// Relay zpomaluje poskytovatele, a tedy i jeho odpovědi.
    pub provider_slowed: Option<Slowed>,
    /// Relay zpomaluje toto zařízení, jak to samo naposledy uvedlo.
    pub device_slowed: Option<Slowed>,
}

/// Počet dní od roku 1970.
pub(crate) fn today() -> u64 {
    seconds() / DAY
}

pub(crate) fn seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[derive(Default)]
struct Counter {
    /// Časy přijetí za poslední minutu.
    recent: VecDeque<Instant>,
    active: u32,
    day: u64,
    usage: Usage,
}

pub(crate) struct Limiter {
    status: Arc<watch::Sender<HostStatus>>,
    /// Zůstává i po odebrání zařízení, aby se limit nedal vynulovat novým povolením.
    counters: Mutex<HashMap<EndpointId, Counter>>,
    history: Mutex<History>,
    pub(crate) activity: Activity,
    /// Program se chystá skončit: co běží, doběhne, ale nic nového se nepřijme.
    closing: AtomicBool,
}

impl Limiter {
    pub(crate) fn new(status: Arc<watch::Sender<HostStatus>>, history: History) -> Self {
        let restored = history
            .today()
            .into_iter()
            .map(|(device, usage)| (device, Counter { day: today(), usage, ..Counter::default() }));
        let counters = Mutex::new(restored.collect());
        let limiter = Self {
            status,
            counters,
            history: Mutex::new(history),
            activity: Activity::default(),
            closing: AtomicBool::default(),
        };
        for (device, counter) in limiter.counters().iter() {
            limiter.publish(*device, counter);
        }
        limiter
    }

    pub(crate) fn history(&self) -> MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn policy(&self, device: EndpointId) -> Result<Policy, Refusal> {
        let status = self.status.borrow();
        let device = status.devices.get(&device).ok_or_else(Refusal::device)?;
        if device.policy.has_ended() {
            return Err(Refusal::ended());
        }
        if status.paused.is_some() || self.closing.load(Ordering::Relaxed) {
            return Err(Refusal::sharing_paused());
        }
        if device.policy.paused {
            return Err(Refusal::paused());
        }
        Ok(device.policy.clone())
    }

    pub(crate) fn set_closing(&self, closing: bool) {
        self.closing.store(closing, Ordering::Relaxed);
    }

    /// Co zařízení smí a kolik dnes spotřebovalo. Odpovídá i pozastavenému.
    pub(crate) fn allowance(&self, device: EndpointId) -> Option<Allowance> {
        let today = self.history().today().remove(&device).unwrap_or_default();
        let status = self.status.borrow();
        let shown = status.devices.get(&device)?;
        let policy = &shown.policy;
        // Přímého spojení se zpomalení relaye netýká.
        let relayed = shown.route == Some(Route::Relay);
        Some(Allowance {
            tokens_per_day: policy.tokens_per_day,
            requests_per_minute: policy.requests_per_minute,
            max_output_tokens: policy.max_output_tokens,
            max_concurrent: Some(policy.max_concurrent),
            today,
            ends: policy.ends,
            provider_slowed: status.slowed.filter(|_| relayed),
            device_slowed: shown.slowed.filter(|_| relayed),
        })
    }

    /// Zapíše, co o svém zpomalení hlásí zařízení.
    pub(crate) fn report_slowed(&self, device: EndpointId, slowed: Option<Slowed>) {
        self.status.send_if_modified(|status| {
            let device = status.devices.get_mut(&device);
            device.is_some_and(|device| replace(&mut device.slowed, slowed))
        });
    }

    /// Přijme požadavek na model, nebo řekne, který limit mu brání.
    pub(crate) fn admit(self: &Arc<Self>, device: EndpointId) -> Result<Meter, Refusal> {
        let policy = self.policy(device)?;
        let mut counters = self.counters();
        let counter = counters.entry(device).or_default();
        let now = Instant::now();
        let seconds = seconds();
        if counter.day != seconds / DAY {
            counter.day = seconds / DAY;
            counter.usage = Usage::default();
        }
        while counter.recent.front().is_some_and(|at| now.duration_since(*at) >= MINUTE) {
            counter.recent.pop_front();
        }

        if policy.tokens_per_day.is_some_and(|limit| counter.usage.tokens() >= limit) {
            let midnight = Duration::from_secs(DAY - seconds % DAY);
            return Err(Refusal::limit("the daily token limit is used up", midnight));
        }
        if policy.requests_per_minute.is_some_and(|limit| counter.recent.len() >= limit as usize) {
            let oldest = counter.recent.front().map_or(MINUTE, |at| MINUTE - (now - *at));
            return Err(Refusal::limit("too many requests per minute", oldest));
        }
        if counter.active >= policy.max_concurrent {
            let soon = Duration::from_secs(1);
            return Err(Refusal::limit("too many requests at the same time", soon));
        }
        if policy.requests_per_minute.is_some() {
            counter.recent.push_back(now);
        }
        counter.active += 1;
        self.publish(device, counter);
        Ok(Meter { limiter: self.clone(), device, spent: None, _busy: self.activity.begin() })
    }

    fn counters(&self) -> MutexGuard<'_, HashMap<EndpointId, Counter>> {
        self.counters.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Doplní do stavu dosavadní spotřebu, například po novém povolení zařízení.
    pub(crate) fn refresh(&self, device: EndpointId) {
        if let Some(counter) = self.counters().get(&device) {
            self.publish(device, counter);
        }
    }

    fn publish(&self, device: EndpointId, counter: &Counter) {
        self.status.send_if_modified(|status| {
            let Some(shown) = status.devices.get_mut(&device) else { return false };
            let changed = (shown.active, shown.usage) != (counter.active, counter.usage);
            (shown.active, shown.usage) = (counter.active, counter.usage);
            changed
        });
    }
}

/// Jeden přijatý požadavek. Při zahození uvolní místo a zapíše spotřebu, takže se
/// započítá i odpověď, kterou klient přerušil.
pub(crate) struct Meter {
    limiter: Arc<Limiter>,
    device: EndpointId,
    /// `None`, dokud engine nezačal pracovat.
    pub(crate) spent: Option<Spent>,
    _busy: Busy,
}

/// Spotřeba podle enginu. Dokud ji neohlásí, platí odhad.
#[derive(Default)]
pub(crate) struct Spent {
    /// Skutečný název modelu.
    pub(crate) model: String,
    pub(crate) input_estimate: u64,
    pub(crate) output_estimate: u64,
    pub(crate) input: Option<u64>,
    pub(crate) output: Option<u64>,
}

impl Drop for Meter {
    fn drop(&mut self) {
        let mut counters = self.limiter.counters();
        let Some(counter) = counters.get_mut(&self.device) else { return };
        counter.active -= 1;
        if let Some(spent) = &self.spent {
            let usage = Usage {
                requests: 1,
                input_tokens: spent.input.unwrap_or(spent.input_estimate),
                output_tokens: spent.output.unwrap_or(spent.output_estimate),
            };
            counter.usage.add(usage);
            self.limiter.history().add(counter.day, self.device, &spent.model, usage);
        }
        self.limiter.publish(self.device, counter);
    }
}
