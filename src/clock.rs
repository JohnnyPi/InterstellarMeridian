//! Integer simulation clock and transient wall-time pacing for the T4 fixture.

use std::time::Duration;

use crate::simulation::TickReport;

pub const QUANTUM_NS: u128 = 100_000_000;
pub const MAX_CATCH_UP_STEPS: u64 = 4;
const MAX_DEBT_NS: u128 = QUANTUM_NS * MAX_CATCH_UP_STEPS as u128;
/// Local fixture bound on a synchronous request and its returned report vector.
pub const MAX_EXPLICIT_STEPS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionMode {
    #[default]
    Paused,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvanceError {
    NotPaused,
    NotRunning,
    TooManySteps,
    TickOverflow,
    InvalidElapsed,
    IntegrityFailure,
    /// Earlier ticks in the request committed; the failing tick did not.
    Fatal {
        committed: Vec<TickReport>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PacingObservation {
    pub remainder_ns: u128,
    pub discarded_ns: u128,
    pub invalid_samples: u64,
}

#[derive(Default)]
pub(crate) struct Clock {
    tick: u64,
}

impl Clock {
    /// Construct only inside validated snapshot restoration.
    pub(crate) fn from_committed(tick: u64) -> Self {
        Self { tick }
    }

    pub(crate) fn tick(&self) -> u64 {
        self.tick
    }

    pub(crate) fn duration_ns(&self) -> u128 {
        // u64 * the fixed quantum always fits u128.
        u128::from(self.tick) * QUANTUM_NS
    }

    pub(crate) fn target(&self, steps: u64) -> Result<u64, AdvanceError> {
        self.tick
            .checked_add(steps)
            .ok_or(AdvanceError::TickOverflow)
    }

    pub(crate) fn commit(&mut self, target: u64) {
        debug_assert_eq!(self.tick.checked_add(1), Some(target));
        self.tick = target;
    }

    #[cfg(test)]
    pub(crate) fn set_for_test(&mut self, tick: u64) {
        self.tick = tick;
    }
}

#[derive(Default)]
pub(crate) struct Pacer {
    state: PacingObservation,
}

impl Pacer {
    pub(crate) fn observe(&self) -> PacingObservation {
        self.state
    }

    pub(crate) fn clear_debt(&mut self) {
        self.state.remainder_ns = 0;
    }

    pub(crate) fn reject_sample(&mut self) {
        self.state.invalid_samples = self.state.invalid_samples.saturating_add(1);
    }

    pub(crate) fn offer(&mut self, elapsed: Duration) -> u64 {
        let total = self.state.remainder_ns.saturating_add(elapsed.as_nanos());
        let accepted = total.min(MAX_DEBT_NS);
        self.state.discarded_ns = self.state.discarded_ns.saturating_add(total - accepted);
        self.state.remainder_ns = accepted;
        // By construction this quotient is at most MAX_CATCH_UP_STEPS.
        (accepted / QUANTUM_NS) as u64
    }

    pub(crate) fn consume_tick(&mut self) {
        self.state.remainder_ns -= QUANTUM_NS;
    }
}
