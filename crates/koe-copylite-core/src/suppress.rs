use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_SUPPRESSION_COOLDOWN: Duration = Duration::from_millis(350);

type ClockFn = Arc<dyn Fn() -> Instant + Send + Sync>;

struct SuppressState {
    active_guards: usize,
    suppressed_until: Option<Instant>,
}

#[derive(Clone)]
pub struct ClipboardSuppressor {
    inner: Arc<Mutex<SuppressState>>,
    clock: ClockFn,
}

impl std::fmt::Debug for ClipboardSuppressor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardSuppressor")
            .field("suppressed", &self.is_suppressed())
            .finish()
    }
}

impl Default for ClipboardSuppressor {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardSuppressor {
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Instant::now))
    }

    pub fn with_clock(clock: Arc<dyn Fn() -> Instant + Send + Sync>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SuppressState {
                active_guards: 0,
                suppressed_until: None,
            })),
            clock,
        }
    }

    pub fn suppress_for(&self, duration: Duration) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = (self.clock)() + duration;
        state.suppressed_until = Some(match state.suppressed_until {
            Some(existing) => existing.max(deadline),
            None => deadline,
        });
    }

    pub fn begin_suppression(&self, cooldown: Duration) -> SuppressionGuard {
        {
            let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            state.active_guards += 1;
        }
        SuppressionGuard {
            suppressor: self.clone(),
            cooldown,
        }
    }

    pub fn is_suppressed(&self) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if state.active_guards > 0 {
            return true;
        }
        match state.suppressed_until {
            Some(until) => (self.clock)() < until,
            None => false,
        }
    }
}

pub struct SuppressionGuard {
    suppressor: ClipboardSuppressor,
    cooldown: Duration,
}

impl Drop for SuppressionGuard {
    fn drop(&mut self) {
        let mut state = self
            .suppressor
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.active_guards = state.active_guards.saturating_sub(1);
        let deadline = (self.suppressor.clock)() + self.cooldown;
        state.suppressed_until = Some(match state.suppressed_until {
            Some(existing) => existing.max(deadline),
            None => deadline,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeClock {
        base: Instant,
        elapsed: Mutex<Duration>,
    }

    impl FakeClock {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                base: Instant::now(),
                elapsed: Mutex::new(Duration::ZERO),
            })
        }

        fn advance(&self, delta: Duration) {
            *self.elapsed.lock().unwrap() += delta;
        }

        fn clock_fn(self: &Arc<Self>) -> ClockFn {
            let this = Arc::clone(self);
            Arc::new(move || this.base + *this.elapsed.lock().unwrap())
        }
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn suppressor_and_guard_are_send_and_sync() {
        assert_send_sync::<ClipboardSuppressor>();
        assert_send_sync::<SuppressionGuard>();
    }

    #[test]
    fn suppresses_during_guard_and_350ms_cooldown_after_drop() {
        let clock = FakeClock::new();
        let suppressor = ClipboardSuppressor::with_clock(clock.clock_fn());

        assert!(!suppressor.is_suppressed());

        let guard = suppressor.begin_suppression(DEFAULT_SUPPRESSION_COOLDOWN);
        assert!(suppressor.is_suppressed());

        clock.advance(Duration::from_secs(2));
        assert!(suppressor.is_suppressed());

        drop(guard);
        assert!(suppressor.is_suppressed());

        clock.advance(Duration::from_millis(349));
        assert!(suppressor.is_suppressed());

        clock.advance(Duration::from_millis(1));
        assert!(!suppressor.is_suppressed());
    }

    #[test]
    fn suppress_for_extends_monotonically_without_shrinking() {
        let clock = FakeClock::new();
        let suppressor = ClipboardSuppressor::with_clock(clock.clock_fn());

        suppressor.suppress_for(Duration::from_millis(500));
        suppressor.suppress_for(Duration::from_millis(100));

        clock.advance(Duration::from_millis(499));
        assert!(suppressor.is_suppressed());

        clock.advance(Duration::from_millis(1));
        assert!(!suppressor.is_suppressed());
    }

    #[test]
    fn nested_guards_stay_suppressed_until_all_dropped_plus_cooldown() {
        let clock = FakeClock::new();
        let suppressor = ClipboardSuppressor::with_clock(clock.clock_fn());

        let g1 = suppressor.begin_suppression(Duration::from_millis(100));
        let g2 = suppressor.begin_suppression(DEFAULT_SUPPRESSION_COOLDOWN);

        drop(g1);
        clock.advance(Duration::from_millis(500));
        assert!(suppressor.is_suppressed());

        drop(g2);
        clock.advance(Duration::from_millis(349));
        assert!(suppressor.is_suppressed());

        clock.advance(Duration::from_millis(1));
        assert!(!suppressor.is_suppressed());
    }
}
