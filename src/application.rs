//! Shared runtime orchestration. Only an admitted, ordered tick mutates material state.

use std::time::Duration;

use crate::clock::{
    AdvanceError, Clock, ExecutionMode, MAX_EXPLICIT_STEPS, Pacer, PacingObservation,
};
use crate::simulation::{
    Command, CommandError, Intent, Observation, OperationOutcome, OperationPhase, Phase,
    ScheduledOperation, Simulation, TickObservation, TickReport, Work,
};
use bevy::prelude::*;

#[derive(Debug, Clone, Copy)]
pub struct RuntimeConfig {
    pub initial_balance: u64,
    pub initial_reserve: u64,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            initial_balance: 10,
            initial_reserve: 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootError {
    InvalidInitialState,
    InvalidSchedule,
    InvalidSeed,
    InvalidContent,
}

#[derive(Debug)]
pub enum ContentBootError {
    Content(crate::content::ContentError),
    Runtime(BootError),
}

#[derive(Resource)]
pub struct Runtime {
    simulation: Simulation,
    fixture: crate::fixture::Fixture,
    phase: Phase,
    mode: ExecutionMode,
    clock: Clock,
    pacer: Pacer,
    counter: u64,
    intents: Vec<Intent>,
    scheduled: Vec<ScheduledOperation>,
    #[cfg(test)]
    fail_on_tick: Option<u64>,
}

impl Runtime {
    pub fn new(config: RuntimeConfig) -> Result<Self, BootError> {
        Self::new_with_schedule(config, Vec::new())
    }

    pub fn new_with_schedule(
        config: RuntimeConfig,
        scheduled: Vec<ScheduledOperation>,
    ) -> Result<Self, BootError> {
        Self::new_seeded(config, crate::randomness::SeedConfig::fixture(), scheduled)
    }

    pub fn new_seeded(
        config: RuntimeConfig,
        seed: crate::randomness::SeedConfig,
        scheduled: Vec<ScheduledOperation>,
    ) -> Result<Self, BootError> {
        let catalog = crate::content::Catalog::decode(
            "built-in fixture",
            include_bytes!("../content/fixture.json"),
        )
        .map_err(|_| BootError::InvalidContent)?;
        Self::new_with_catalog(config, seed, scheduled, catalog, true)
    }

    /// External catalogs start with an empty instance registry. Activation is all-or-nothing.
    pub fn new_from_content_bytes(
        config: RuntimeConfig,
        source: &str,
        bytes: &[u8],
    ) -> Result<Self, ContentBootError> {
        let catalog =
            crate::content::Catalog::decode(source, bytes).map_err(ContentBootError::Content)?;
        Self::new_with_catalog(
            config,
            crate::randomness::SeedConfig::fixture(),
            Vec::new(),
            catalog,
            false,
        )
        .map_err(ContentBootError::Runtime)
    }

    pub fn new_from_content_file(
        config: RuntimeConfig,
        path: impl AsRef<std::path::Path>,
    ) -> Result<Self, ContentBootError> {
        let catalog = crate::content::Catalog::load(path).map_err(ContentBootError::Content)?;
        Self::new_with_catalog(
            config,
            crate::randomness::SeedConfig::fixture(),
            Vec::new(),
            catalog,
            false,
        )
        .map_err(ContentBootError::Runtime)
    }

    fn new_with_catalog(
        config: RuntimeConfig,
        seed: crate::randomness::SeedConfig,
        mut scheduled: Vec<ScheduledOperation>,
        catalog: crate::content::Catalog,
        populate: bool,
    ) -> Result<Self, BootError> {
        let fixture = crate::fixture::Fixture::new(seed, catalog, populate)
            .map_err(|_| BootError::InvalidSeed)?;
        let simulation = Simulation::new(config.initial_balance, config.initial_reserve)
            .ok_or(BootError::InvalidInitialState)?;
        scheduled.sort_by_key(|operation| (operation.tick, operation.sequence));
        if scheduled.iter().any(|operation| operation.tick == 0)
            || scheduled
                .windows(2)
                .any(|pair| (pair[0].tick, pair[0].sequence) == (pair[1].tick, pair[1].sequence))
        {
            return Err(BootError::InvalidSchedule);
        }
        Ok(Self {
            simulation,
            fixture,
            phase: Phase::Ready,
            mode: ExecutionMode::Paused,
            clock: Clock::default(),
            pacer: Pacer::default(),
            counter: 0,
            intents: Vec::new(),
            scheduled,
            #[cfg(test)]
            fail_on_tick: None,
        })
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn mode(&self) -> ExecutionMode {
        self.mode
    }
    pub fn pacing(&self) -> PacingObservation {
        self.pacer.observe()
    }
    /// Historical committed tick, including after a fatal failure. Not a valid snapshot.
    pub fn last_committed_tick(&self) -> u64 {
        self.clock.tick()
    }

    pub fn observe(&self) -> Result<Observation, CommandError> {
        if self.phase == Phase::Failed {
            return Err(CommandError::IntegrityFailure);
        }
        Ok(self.simulation.observe())
    }

    pub fn fixture_observation(&self) -> Result<crate::fixture::FixtureObservation, CommandError> {
        self.observe()?;
        Ok(self.fixture.observe())
    }

    pub fn tick_observation(&self) -> Result<TickObservation, CommandError> {
        Ok(TickObservation {
            tick: self.clock.tick(),
            duration_ns: self.clock.duration_ns(),
            counter: self.counter,
            material: self.observe()?,
            pending_operations: self.scheduled.len(),
        })
    }

    fn check_command_admission(&self) -> Result<(), CommandError> {
        match self.phase {
            Phase::Failed => Err(CommandError::IntegrityFailure),
            Phase::Stopped => Err(CommandError::NotRunning),
            Phase::Ready | Phase::Running => Ok(()),
        }
    }

    fn check_advance_admission(&self) -> Result<(), AdvanceError> {
        match self.phase {
            Phase::Failed => Err(AdvanceError::IntegrityFailure),
            Phase::Stopped => Err(AdvanceError::NotRunning),
            Phase::Ready | Phase::Running => Ok(()),
        }
    }

    /// Admit one next-tick command in explicit caller order. Acceptance is not commitment.
    pub fn submit(&mut self, command: Command) -> Result<(), CommandError> {
        self.check_command_admission()?;
        let sequence = match self.intents.last() {
            Some(last) => last
                .sequence
                .checked_add(1)
                .ok_or(CommandError::InvalidOrdering)?,
            None => 0,
        };
        self.submit_batch(&[Intent {
            sequence,
            work: Work::Transfer(command),
        }])
    }

    /// Validate complete ordering keys before admitting any member of the batch.
    pub fn submit_batch(&mut self, batch: &[Intent]) -> Result<(), CommandError> {
        self.check_command_admission()?;
        if !batch.is_empty() && self.clock.target(1).is_err() {
            return Err(CommandError::InvalidOrdering);
        }
        let mut candidate = self.intents.clone();
        candidate.extend_from_slice(batch);
        candidate.sort_by_key(|intent| intent.sequence);
        if candidate
            .windows(2)
            .any(|pair| pair[0].sequence == pair[1].sequence)
        {
            return Err(CommandError::InvalidOrdering);
        }
        self.intents = candidate;
        Ok(())
    }

    pub fn run(&mut self) -> Result<(), AdvanceError> {
        self.check_advance_admission()?;
        if self.mode == ExecutionMode::Paused {
            self.pacer.clear_debt();
            self.mode = ExecutionMode::Running;
            self.phase = Phase::Running;
        }
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), AdvanceError> {
        self.check_advance_admission()?;
        self.mode = ExecutionMode::Paused;
        self.pacer.clear_debt();
        Ok(())
    }

    /// Explicit, synchronous paused advancement; wall time is irrelevant.
    pub fn advance(&mut self, steps: u64) -> Result<Vec<TickReport>, AdvanceError> {
        self.check_advance_admission()?;
        if self.mode != ExecutionMode::Paused {
            return Err(AdvanceError::NotPaused);
        }
        self.clock.target(steps)?;
        if steps > MAX_EXPLICIT_STEPS {
            return Err(AdvanceError::TooManySteps);
        }
        self.advance_admitted(steps, false)
    }

    pub fn service_wall(&mut self, elapsed: Duration) -> Result<Vec<TickReport>, AdvanceError> {
        self.service_wall_sample(Some(elapsed))
    }

    /// None denotes a rejected/invalid monotonic elapsed sample from the driver.
    pub fn service_wall_sample(
        &mut self,
        sample: Option<Duration>,
    ) -> Result<Vec<TickReport>, AdvanceError> {
        self.check_advance_admission()?;
        if self.mode == ExecutionMode::Paused {
            return Ok(Vec::new());
        }
        let Some(elapsed) = sample else {
            self.pacer.reject_sample();
            return Err(AdvanceError::InvalidElapsed);
        };
        // A target overflow must reject without material advancement. The pacing
        // state is transient; do not accept a wall sample if the target cannot fit.
        let mut candidate = self.pacer.observe();
        candidate.remainder_ns = candidate.remainder_ns.saturating_add(elapsed.as_nanos());
        let possible_steps = (candidate.remainder_ns / crate::clock::QUANTUM_NS)
            .min(u128::from(crate::clock::MAX_CATCH_UP_STEPS)) as u64;
        self.clock.target(possible_steps)?;
        let steps = self.pacer.offer(elapsed);
        self.advance_admitted(steps, true)
    }

    fn advance_admitted(
        &mut self,
        steps: u64,
        paced: bool,
    ) -> Result<Vec<TickReport>, AdvanceError> {
        let mut committed = Vec::new();
        for _ in 0..steps {
            match self.step_admitted() {
                Ok(report) => {
                    if paced {
                        self.pacer.consume_tick();
                    }
                    committed.push(report);
                }
                Err(_) => {
                    self.phase = Phase::Failed;
                    self.mode = ExecutionMode::Paused;
                    self.pacer.clear_debt();
                    return Err(AdvanceError::Fatal { committed });
                }
            }
        }
        Ok(committed)
    }

    /// The single authoritative tick entry. There is no public direct mutation path.
    fn step_admitted(&mut self) -> Result<TickReport, CommandError> {
        let target = self
            .clock
            .target(1)
            .map_err(|_| CommandError::IntegrityFailure)?;
        self.simulation.validate()?;
        if self.counter != self.clock.tick() || self.scheduled.iter().any(|op| op.tick < target) {
            return Err(CommandError::IntegrityFailure);
        }
        // Freeze the eligible work before executing any command. Follow-ups are
        // inserted into the future queue, not the already-frozen due batch.
        let intents = std::mem::take(&mut self.intents);
        let due_count = self.scheduled.partition_point(|op| op.tick == target);
        let due: Vec<_> = self.scheduled.drain(..due_count).collect();
        let mut outcomes = Vec::new();
        for intent in intents {
            let result = match intent.work {
                Work::Fixture(command) => self.fixture.apply(command),
                Work::Transfer(command) => self.simulation.apply(command).map(|_| ()),
                Work::ScheduleNext { sequence, command } => {
                    self.schedule_followup(target, sequence, command)
                }
            };
            if result == Err(CommandError::IntegrityFailure) {
                return Err(CommandError::IntegrityFailure);
            }
            outcomes.push(OperationOutcome {
                phase: OperationPhase::Command,
                sequence: intent.sequence,
                result,
            });
        }
        #[cfg(test)]
        if self.fail_on_tick == Some(target) {
            self.simulation.corrupt_for_test();
        }
        for operation in due {
            let result = self.simulation.apply(operation.command).map(|_| ());
            if result == Err(CommandError::IntegrityFailure) {
                return Err(CommandError::IntegrityFailure);
            }
            outcomes.push(OperationOutcome {
                phase: OperationPhase::Scheduled,
                sequence: operation.sequence,
                result,
            });
        }
        // Bounded autonomous fixture phase, independent of player requests.
        let next_counter = self
            .counter
            .checked_add(1)
            .ok_or(CommandError::IntegrityFailure)?;
        self.simulation.validate()?;
        self.counter = next_counter;
        self.clock.commit(target);
        self.phase = Phase::Running;
        Ok(TickReport {
            observation: self.tick_observation()?,
            outcomes,
        })
    }

    fn schedule_followup(
        &mut self,
        target: u64,
        sequence: u64,
        command: Command,
    ) -> Result<(), CommandError> {
        let tick = target.checked_add(1).ok_or(CommandError::InvalidOrdering)?;
        let index = self
            .scheduled
            .binary_search_by_key(&(tick, sequence), |op| (op.tick, op.sequence));
        match index {
            Ok(_) => Err(CommandError::InvalidOrdering),
            Err(index) => {
                self.scheduled.insert(
                    index,
                    ScheduledOperation {
                        tick,
                        sequence,
                        command,
                    },
                );
                Ok(())
            }
        }
    }

    pub fn stop(&mut self) {
        self.mode = ExecutionMode::Paused;
        self.pacer.clear_debt();
        if self.phase != Phase::Failed {
            self.phase = Phase::Stopped;
        }
    }
}

pub fn build_headless(config: RuntimeConfig) -> Result<App, BootError> {
    let runtime = Runtime::new(config)?;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins).insert_resource(runtime);
    Ok(app)
}

pub fn build_headless_from_content_file(
    config: RuntimeConfig,
    path: impl AsRef<std::path::Path>,
) -> Result<App, ContentBootError> {
    let runtime = Runtime::new_from_content_file(config, path)?;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins).insert_resource(runtime);
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f13_sampler_exhaustion_quarantines_runtime() {
        let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
        runtime.fixture.exhaust_next_attempt_for_test();
        runtime
            .submit_batch(&[Intent {
                sequence: 0,
                work: Work::Fixture(crate::fixture::FixtureCommand::Attempt {
                    domain: 2,
                    bound: 10,
                    reject: false,
                }),
            }])
            .unwrap();
        assert!(matches!(
            runtime.advance(1),
            Err(AdvanceError::Fatal { .. })
        ));
        assert_eq!(runtime.phase(), Phase::Failed);
        assert_eq!(runtime.last_committed_tick(), 0);
        assert_eq!(
            runtime.fixture_observation(),
            Err(CommandError::IntegrityFailure)
        );
        assert_eq!(runtime.advance(1), Err(AdvanceError::IntegrityFailure));
    }

    #[test]
    fn e13_overflow_target_is_rejected_before_any_step() {
        let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
        runtime.clock.set_for_test(u64::MAX - 1);
        runtime.counter = u64::MAX - 1;
        let before = runtime.tick_observation().unwrap();
        assert_eq!(runtime.advance(2), Err(AdvanceError::TickOverflow));
        assert_eq!(runtime.tick_observation().unwrap(), before);
        assert_eq!(runtime.advance(1).unwrap()[0].observation.tick, u64::MAX);
        assert_eq!(runtime.advance(1), Err(AdvanceError::TickOverflow));
        runtime.run().unwrap();
        let pacing = runtime.pacing();
        assert_eq!(
            runtime.service_wall(Duration::from_millis(100)),
            Err(AdvanceError::TickOverflow)
        );
        assert_eq!(runtime.pacing(), pacing);
    }

    #[test]
    fn e15_fatal_integrity_failure_quarantines_runtime_and_keeps_earlier_reports() {
        let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
        runtime.submit(Command::TransferToBalance(1)).unwrap();
        runtime.fail_on_tick = Some(2);
        let Err(AdvanceError::Fatal { committed }) = runtime.advance(3) else {
            panic!("fatal tick must fail-stop")
        };
        assert_eq!(committed.len(), 1);
        assert_eq!(committed[0].observation.tick, 1);
        assert_eq!(runtime.last_committed_tick(), 1);
        assert_eq!(runtime.phase(), Phase::Failed);
        assert_eq!(runtime.observe(), Err(CommandError::IntegrityFailure));
        assert_eq!(
            runtime.tick_observation(),
            Err(CommandError::IntegrityFailure)
        );
        assert_eq!(
            runtime.submit(Command::TransferToReserve(1)),
            Err(CommandError::IntegrityFailure)
        );
        assert_eq!(runtime.advance(1), Err(AdvanceError::IntegrityFailure));
        assert_eq!(runtime.run(), Err(AdvanceError::IntegrityFailure));
        runtime.stop();
        assert_eq!(runtime.phase(), Phase::Failed);
    }
}
