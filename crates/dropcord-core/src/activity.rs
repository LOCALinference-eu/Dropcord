//! Kdy naposledy někdo používal model. Podle toho aplikace pozná vhodnou chvíli na vlastní
//! aktualizaci. Dotaz na seznam modelů se nepočítá, některé aplikace se ptají pořád.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Activity(Arc<Mutex<State>>);

struct State {
    active: usize,
    /// Konec posledního požadavku, na začátku okamžik spuštění.
    last: Instant,
}

/// Jeden požadavek od přijetí do konce odpovědi.
pub(crate) struct Busy(Activity);

impl Default for Activity {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(State { active: 0, last: Instant::now() })))
    }
}

impl Activity {
    pub(crate) fn begin(&self) -> Busy {
        self.state().active += 1;
        Busy(self.clone())
    }

    /// Jak dlouho už neběží žádný požadavek.
    pub(crate) fn quiet(&self) -> Duration {
        let state = self.state();
        if state.active > 0 { Duration::ZERO } else { state.last.elapsed() }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.active -= 1;
        state.last = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_starts_with_the_end_of_the_last_request() {
        const MOMENT: Duration = Duration::from_millis(20);
        let activity = Activity::default();
        std::thread::sleep(MOMENT);
        assert!(activity.quiet() >= MOMENT);
        let (first, second) = (activity.begin(), activity.begin());
        drop(first);
        std::thread::sleep(MOMENT);
        assert_eq!(activity.quiet(), Duration::ZERO);
        drop(second);
        assert!(activity.quiet() < MOMENT);
    }
}
