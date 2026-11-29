//! Shared runtime orchestration. Only an admitted, ordered tick mutates material state.

use std::{collections::BTreeSet, time::Duration};

use crate::clock::{
    AdvanceError, Clock, ExecutionMode, MAX_EXPLICIT_STEPS, Pacer, PacingObservation, QUANTUM_NS,
};
use crate::content::Catalog;
use crate::fixture::{Fixture, FixtureCommand};
use crate::simulation::{
    Command, CommandError, Intent, Observation, OperationOutcome, OperationPhase, Phase,
    ScheduledOperation, Simulation, TickObservation, TickReport, Work,
};
use crate::snapshot::{
    PendingKind, PendingOperation, SNAPSHOT_SCHEMA_VERSION, Snapshot, SnapshotError, invalid,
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
    scheduled: Vec<PendingOperation>,
    scheduled_high_water: u64,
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
        scheduled: Vec<ScheduledOperation>,
        catalog: crate::content::Catalog,
        populate: bool,
    ) -> Result<Self, BootError> {
        let fixture = crate::fixture::Fixture::new(seed, catalog, populate)
            .map_err(|_| BootError::InvalidSeed)?;
        let simulation = Simulation::new(config.initial_balance, config.initial_reserve)
            .ok_or(BootError::InvalidInitialState)?;
        // Translate the original transfer-only boot fixture to the shared queue.
        let mut scheduled: Vec<_> = scheduled
            .into_iter()
            .map(|operation| PendingOperation {
                tick: operation.tick,
                sequence: operation.sequence,
                kind: PendingKind::Transfer(operation.command),
            })
            .collect();
        let scheduled_high_water = scheduled.iter().map(|op| op.sequence).max().unwrap_or(0);
        Self::validate_queue(&fixture, 0, scheduled_high_water, &scheduled)
            .map_err(|_| BootError::InvalidSchedule)?;
        scheduled.sort_by_key(|operation| (operation.tick, operation.sequence));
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
            scheduled_high_water,
            #[cfg(test)]
            fail_on_tick: None,
        })
    }

    /// Synchronous capture at a committed boundary. Accepted next-tick intents
    /// must be resolved first: v1 persists scheduled effects, not an input buffer.
    pub fn capture_snapshot(&self) -> Result<Snapshot, SnapshotError> {
        if matches!(self.phase, Phase::Failed | Phase::Stopped) {
            return Err(SnapshotError::Unavailable);
        }
        if !self.intents.is_empty() {
            return Err(SnapshotError::PendingIntents);
        }
        self.simulation
            .validate()
            .map_err(|_| invalid("material", "balance/reserve invariant"))?;
        let tick = self.clock.tick();
        if self.counter != tick {
            return Err(invalid("counter", "counter must equal committed tick"));
        }
        Self::validate_queue(
            &self.fixture,
            tick,
            self.scheduled_high_water,
            &self.scheduled,
        )?;
        let fixture = self.fixture.snapshot()?;
        Ok(Snapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            content_schema_version: fixture.catalog.schema_version(),
            quantum_ns: QUANTUM_NS,
            tick,
            counter: self.counter,
            material: self.simulation.observe(),
            fixture,
            scheduled_high_water: self.scheduled_high_water,
            pending: self.scheduled.clone(),
        })
    }

    /// Validate and reconstruct an isolated candidate; no boot allocations,
    /// material draws, admitted ticks, or presentation state are restored.
    pub fn from_snapshot(snapshot: &Snapshot, catalog: &Catalog) -> Result<Self, SnapshotError> {
        if snapshot.schema_version != SNAPSHOT_SCHEMA_VERSION {
            return Err(SnapshotError::Incompatible("snapshot schema"));
        }
        if snapshot.content_schema_version != 1
            || snapshot.content_schema_version != catalog.schema_version()
        {
            return Err(SnapshotError::Incompatible("content schema"));
        }
        if snapshot.quantum_ns != QUANTUM_NS {
            return Err(SnapshotError::Incompatible("quantum"));
        }
        if snapshot.fixture.seed.rng_version != 1 {
            return Err(SnapshotError::Incompatible("rng version"));
        }
        if snapshot.fixture.seed.recipe_version != 1 {
            return Err(SnapshotError::Incompatible("generation recipe"));
        }
        if snapshot.fixture.seed.material_version != 1 {
            return Err(SnapshotError::Incompatible("material rules"));
        }
        if snapshot.counter != snapshot.tick {
            return Err(invalid("counter", "counter must equal committed tick"));
        }
        let fixture = Fixture::restore(&snapshot.fixture, catalog)?;
        let simulation = Simulation::new(snapshot.material.balance, snapshot.material.reserve)
            .ok_or_else(|| invalid("material", "balance/reserve invariant"))?;
        Self::validate_queue(
            &fixture,
            snapshot.tick,
            snapshot.scheduled_high_water,
            &snapshot.pending,
        )?;
        let mut scheduled = snapshot.pending.clone();
        scheduled.sort_by_key(|operation| (operation.tick, operation.sequence));
        let candidate = Self {
            simulation,
            fixture,
            phase: if snapshot.tick == 0 {
                Phase::Ready
            } else {
                Phase::Running
            },
            mode: ExecutionMode::Paused,
            clock: Clock::from_committed(snapshot.tick),
            pacer: Pacer::default(),
            counter: snapshot.counter,
            intents: Vec::new(),
            scheduled,
            scheduled_high_water: snapshot.scheduled_high_water,
            #[cfg(test)]
            fail_on_tick: None,
        };
        if candidate.capture_snapshot()? != snapshot.canonicalized() {
            return Err(invalid(
                "canonical state",
                "restored projection differs from validated candidate",
            ));
        }
        Ok(candidate)
    }

    /// Publish only a fully validated candidate. Failure cannot affect the old runtime.
    pub fn replace_from_snapshot(
        &mut self,
        snapshot: &Snapshot,
        catalog: &Catalog,
    ) -> Result<(), SnapshotError> {
        if self.mode != ExecutionMode::Paused {
            return Err(SnapshotError::NotPaused);
        }
        if !self.intents.is_empty() {
            return Err(SnapshotError::PendingIntents);
        }
        let candidate = Self::from_snapshot(snapshot, catalog)?;
        *self = candidate;
        Ok(())
    }

    fn validate_queue(
        fixture: &Fixture,
        tick: u64,
        high_water: u64,
        queue: &[PendingOperation],
    ) -> Result<(), SnapshotError> {
        let mut sequences = BTreeSet::new();
        for op in queue {
            if op.tick <= tick {
                return Err(invalid(
                    "pending.tick",
                    format!(
                        "sequence {} due at {} not after {tick}",
                        op.sequence, op.tick
                    ),
                ));
            }
            if op.sequence == 0 || op.sequence > high_water || !sequences.insert(op.sequence) {
                return Err(invalid(
                    "pending.sequence",
                    format!(
                        "invalid or duplicate sequence {} with high-water {high_water}",
                        op.sequence
                    ),
                ));
            }
            fixture.validate_pending(op.kind)?;
        }
        Ok(())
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
        self.fixture
            .validate()
            .map_err(|_| CommandError::IntegrityFailure)?;
        Self::validate_queue(
            &self.fixture,
            self.clock.tick(),
            self.scheduled_high_water,
            &self.scheduled,
        )
        .map_err(|_| CommandError::IntegrityFailure)?;
        if self.counter != self.clock.tick()
            || self
                .scheduled
                .windows(2)
                .any(|pair| (pair[0].tick, pair[0].sequence) >= (pair[1].tick, pair[1].sequence))
        {
            return Err(CommandError::IntegrityFailure);
        }
        // Freeze the eligible work before executing any command. Follow-ups are
        // inserted into the future queue, not the already-frozen due batch.
        let intents = std::mem::take(&mut self.intents);
        let due_count = self.scheduled.partition_point(|op| op.tick == target);
        // Preserve frozen due work while allowing a retirement to cancel it,
        // as well as future work, during the same authoritative transition.
        let mut due: Vec<_> = self
            .scheduled
            .drain(..due_count)
            .map(|op| (op, false))
            .collect();
        let mut canceled = Vec::new();
        let mut outcomes = Vec::new();
        for intent in intents {
            let resolved = match intent.work {
                Work::Fixture(command) => self.fixture.apply(command),
                Work::Transfer(command) => self.simulation.apply(command).map(|_| None),
                Work::ScheduleNext { sequence, command } => self
                    .schedule_followup(target, sequence, command)
                    .map(|_| None),
                Work::ScheduleIncrement { tick, id, amount } => self
                    .schedule_effect(target, tick, PendingKind::Increment { id, amount }, None)
                    .map(|_| None),
            };
            let (result, raw_word) = match resolved {
                Ok(raw) => (Ok(()), raw),
                Err(CommandError::IntegrityFailure) => return Err(CommandError::IntegrityFailure),
                Err(error) => (Err(error), None),
            };
            if result.is_ok()
                && let Work::Fixture(FixtureCommand::Retire(id)) = intent.work
            {
                for (op, canceled) in &mut due {
                    if op.kind.target() == Some(id) {
                        *canceled = true;
                    }
                }
                self.scheduled.retain(|op| {
                    if op.kind.target() == Some(id) {
                        canceled.push((*op, true));
                        false
                    } else {
                        true
                    }
                });
            }
            outcomes.push(OperationOutcome {
                phase: OperationPhase::Command,
                sequence: intent.sequence,
                result,
                raw_word,
            });
        }
        #[cfg(test)]
        if self.fail_on_tick == Some(target) {
            self.simulation.corrupt_for_test();
        }
        due.extend(canceled);
        // Cancellation is reported in the scheduled phase in original key order.
        due.sort_by_key(|(op, _)| (op.tick, op.sequence));
        for (operation, canceled) in due {
            let result = if canceled {
                Err(CommandError::Canceled)
            } else {
                match operation.kind {
                    PendingKind::Transfer(command) => self.simulation.apply(command).map(|_| ()),
                    PendingKind::Increment { id, amount } => self.fixture.increment(id, amount),
                }
            };
            if result == Err(CommandError::IntegrityFailure) {
                return Err(CommandError::IntegrityFailure);
            }
            outcomes.push(OperationOutcome {
                phase: OperationPhase::Scheduled,
                sequence: operation.sequence,
                result,
                raw_word: None,
            });
        }
        // Bounded autonomous fixture phase, independent of player requests.
        let next_counter = self
            .counter
            .checked_add(1)
            .ok_or(CommandError::IntegrityFailure)?;
        self.simulation.validate()?;
        self.fixture
            .validate()
            .map_err(|_| CommandError::IntegrityFailure)?;
        Self::validate_queue(
            &self.fixture,
            target,
            self.scheduled_high_water,
            &self.scheduled,
        )
        .map_err(|_| CommandError::IntegrityFailure)?;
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
        // The old fixture field is now an explicit expectation of S+1, not
        // a caller-selected sequence. Actual allocation is always here.
        self.schedule_effect(target, tick, PendingKind::Transfer(command), Some(sequence))
    }

    fn schedule_effect(
        &mut self,
        current_tick: u64,
        tick: u64,
        kind: PendingKind,
        expected: Option<u64>,
    ) -> Result<(), CommandError> {
        let sequence = self
            .scheduled_high_water
            .checked_add(1)
            .ok_or(CommandError::InvalidOrdering)?;
        if tick <= current_tick || expected.is_some_and(|expected| expected != sequence) {
            return Err(CommandError::InvalidOrdering);
        }
        self.fixture
            .validate_pending(kind)
            .map_err(|_| CommandError::InvalidFixture)?;
        let index = match self
            .scheduled
            .binary_search_by_key(&(tick, sequence), |op| (op.tick, op.sequence))
        {
            Ok(_) => return Err(CommandError::IntegrityFailure),
            Err(index) => index,
        };
        self.scheduled.insert(
            index,
            PendingOperation {
                tick,
                sequence,
                kind,
            },
        );
        self.scheduled_high_water = sequence;
        Ok(())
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
    fn i19_p02_handoff_failure_after_switch_quarantines() {
        use crate::{
            content::DefinitionId,
            identity::{Draft, Id, Kind},
            snapshot::Representation,
            spatial::Location,
        };
        let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
        let system = Id::new(3).unwrap();
        let object = Id::new(4).unwrap();
        runtime
            .submit_batch(&[Intent {
                sequence: 0,
                work: Work::Fixture(FixtureCommand::Create(Draft {
                    kind: Kind::System,
                    value: 0,
                    required: None,
                })),
            }])
            .unwrap();
        runtime.advance(1).unwrap();
        let topology = runtime.fixture_observation().unwrap().topology;
        let location =
            Location::new(&topology, system, [1e13, 0.0, 0.0], [0.125, 0.0, 0.0]).unwrap();
        runtime
            .submit_batch(&[Intent {
                sequence: 0,
                work: Work::Fixture(FixtureCommand::CreatePlaced {
                    definition: DefinitionId::parse("core:fixture.alpha").unwrap(),
                    location,
                    draw_from: None,
                }),
            }])
            .unwrap();
        runtime.advance(1).unwrap();
        let writer = runtime.fixture_observation().unwrap().placements[&object].writer(object);
        runtime.fixture.fail_after_handoff_for_test();
        runtime
            .submit_batch(&[Intent {
                sequence: 0,
                work: Work::Fixture(FixtureCommand::Handoff {
                    writer,
                    target: Representation::Active,
                    location,
                }),
            }])
            .unwrap();
        assert!(
            matches!(runtime.advance(1), Err(AdvanceError::Fatal { committed }) if committed.is_empty())
        );
        assert_eq!(runtime.last_committed_tick(), 2);
        assert_eq!(runtime.phase(), Phase::Failed);
        assert_eq!(runtime.capture_snapshot(), Err(SnapshotError::Unavailable));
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
