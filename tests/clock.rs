use std::time::Duration;

use interstellar_meridian::application::{BootError, Runtime, RuntimeConfig, build_headless};
use interstellar_meridian::clock::{AdvanceError, ExecutionMode, MAX_EXPLICIT_STEPS};
use interstellar_meridian::simulation::{
    Command, CommandError, Intent, OperationPhase, ScheduledOperation, Work,
};

fn runtime() -> Runtime {
    Runtime::new(RuntimeConfig::default()).unwrap()
}

fn scheduled(tick: u64, sequence: u64, amount: u64) -> ScheduledOperation {
    ScheduledOperation {
        tick,
        sequence,
        command: Command::TransferToBalance(amount),
    }
}

fn elapsed(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[test]
fn e01_boot_starts_at_zero() {
    let r = runtime();
    let view = r.tick_observation().unwrap();
    assert_eq!(
        (
            view.tick,
            view.duration_ns,
            view.counter,
            view.material.balance
        ),
        (0, 0, 0, 10)
    );
    assert_eq!(r.mode(), ExecutionMode::Paused);
}

#[test]
fn e02_paused_wall_time_and_render_do_not_advance() {
    let mut app = build_headless(RuntimeConfig::default()).unwrap();
    let before = app
        .world()
        .resource::<Runtime>()
        .tick_observation()
        .unwrap();
    assert!(
        app.world_mut()
            .resource_mut::<Runtime>()
            .service_wall(elapsed(5000))
            .unwrap()
            .is_empty()
    );
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(
        app.world()
            .resource::<Runtime>()
            .tick_observation()
            .unwrap(),
        before
    );
}

#[test]
fn e03_single_step_stays_paused() {
    let mut r = runtime();
    let report = r.advance(1).unwrap();
    assert_eq!(report.len(), 1);
    let view = report[0].observation;
    assert_eq!(
        (view.tick, view.counter, view.duration_ns),
        (1, 1, 100_000_000)
    );
    assert_eq!(r.mode(), ExecutionMode::Paused);
}

#[test]
fn e04_batch_equals_single_steps() {
    let mut a = runtime();
    let mut b = runtime();
    a.submit(Command::TransferToBalance(2)).unwrap();
    b.submit(Command::TransferToBalance(2)).unwrap();
    let many = a.advance(5).unwrap();
    let mut singles = Vec::new();
    for _ in 0..5 {
        singles.extend(b.advance(1).unwrap());
    }
    assert_eq!(many, singles);
    let v = a.tick_observation().unwrap();
    assert_eq!(
        (v.tick, v.counter, v.duration_ns, v.material.balance),
        (5, 5, 500_000_000, 12)
    );
}

#[test]
fn e05_commands_validate_against_earlier_commits() {
    let mut r = runtime();
    r.submit(Command::TransferToBalance(8)).unwrap();
    r.submit(Command::TransferToBalance(5)).unwrap();
    assert_eq!(r.observe().unwrap().balance, 10);
    let reports = r.advance(1).unwrap();
    let report = &reports[0];
    assert_eq!(report.outcomes[0].result, Ok(()));
    assert_eq!(
        report.outcomes[1].result,
        Err(CommandError::InsufficientBalance)
    );
    assert_eq!(
        (
            report.observation.material.balance,
            report.observation.counter,
            report.observation.tick
        ),
        (18, 1, 1)
    );
}

#[test]
fn e06_explicit_sequence_not_vector_order_determines_result() {
    let mut r = runtime();
    r.submit_batch(&[
        Intent {
            sequence: 2,
            work: Work::Transfer(Command::TransferToBalance(8)),
        },
        Intent {
            sequence: 1,
            work: Work::Transfer(Command::TransferToBalance(5)),
        },
    ])
    .unwrap();
    let reports = r.advance(1).unwrap();
    assert_eq!(reports[0].observation.material.balance, 15);
    assert_eq!(reports[0].outcomes[0].sequence, 1);
    assert_eq!(
        reports[0].outcomes[1].result,
        Err(CommandError::InsufficientBalance)
    );
}

#[test]
fn e07_command_precedes_due_work_and_rejection_resolves_once() {
    let mut r =
        Runtime::new_with_schedule(RuntimeConfig::default(), vec![scheduled(1, 1, 5)]).unwrap();
    r.submit(Command::TransferToBalance(8)).unwrap();
    let reports = r.advance(1).unwrap();
    let report = &reports[0];
    assert_eq!(report.outcomes[0].phase, OperationPhase::Command);
    assert_eq!(report.outcomes[1].phase, OperationPhase::Scheduled);
    assert_eq!(
        report.outcomes[1].result,
        Err(CommandError::InsufficientBalance)
    );
    assert_eq!(report.observation.material.balance, 18);
    assert_eq!(report.observation.pending_operations, 0);
    r.submit(Command::TransferToReserve(8)).unwrap();
    let next = r.advance(1).unwrap();
    assert_eq!(next[0].outcomes.len(), 1);
    assert_eq!(next[0].observation.material.balance, 10);
}

#[test]
fn e08_scheduled_work_waits_until_due_and_executes_once() {
    let mut r =
        Runtime::new_with_schedule(RuntimeConfig::default(), vec![scheduled(3, 1, 2)]).unwrap();
    assert_eq!(r.advance(2).unwrap()[1].observation.material.balance, 10);
    let due = r.advance(1).unwrap();
    assert_eq!(due[0].observation.material.balance, 12);
    assert_eq!(due[0].observation.pending_operations, 0);
    assert!(r.advance(1).unwrap()[0].outcomes.is_empty());
    assert_eq!(r.observe().unwrap().balance, 12);
}

#[test]
fn e09_autonomous_progress_without_commands() {
    let mut r = runtime();
    r.advance(3).unwrap();
    let v = r.tick_observation().unwrap();
    assert_eq!((v.tick, v.counter, v.material.balance), (3, 3, 10));
}

#[test]
fn e10_pacing_retains_subquantum_remainder() {
    let mut r = runtime();
    r.run().unwrap();
    for (ms, tick) in [(40, 0), (60, 1), (250, 3)] {
        r.service_wall(elapsed(ms)).unwrap();
        assert_eq!(r.tick_observation().unwrap().tick, tick);
    }
    assert_eq!(r.pacing().remainder_ns, 50_000_000);
    assert_eq!(r.tick_observation().unwrap().duration_ns, 300_000_000);
}

#[test]
fn e11_stall_caps_steps_and_reports_discarded_time() {
    let mut r = runtime();
    r.run().unwrap();
    assert_eq!(r.service_wall(elapsed(1000)).unwrap().len(), 4);
    assert_eq!(r.tick_observation().unwrap().tick, 4);
    assert_eq!(r.tick_observation().unwrap().counter, 4);
    assert_eq!(r.pacing().remainder_ns, 0);
    assert_eq!(r.pacing().discarded_ns, 600_000_000);
}

#[test]
fn e12_pause_and_resume_discard_old_debt() {
    let mut r = runtime();
    r.run().unwrap();
    r.service_wall(elapsed(50)).unwrap();
    r.pause().unwrap();
    r.service_wall(elapsed(5000)).unwrap();
    r.run().unwrap();
    r.service_wall(elapsed(50)).unwrap();
    assert_eq!(r.tick_observation().unwrap().tick, 0);
    assert_eq!(r.pacing().remainder_ns, 50_000_000);
}

#[test]
fn e13_invalid_advancement_and_elapsed_sample_do_not_mutate() {
    let mut r = runtime();
    let before = r.tick_observation().unwrap();
    assert!(r.advance(0).unwrap().is_empty());
    assert_eq!(
        r.advance(MAX_EXPLICIT_STEPS + 1),
        Err(AdvanceError::TooManySteps)
    );
    assert_eq!(r.tick_observation().unwrap(), before);
    r.run().unwrap();
    assert_eq!(r.advance(1), Err(AdvanceError::NotPaused));
    assert_eq!(
        r.service_wall_sample(None),
        Err(AdvanceError::InvalidElapsed)
    );
    assert_eq!(r.pacing().invalid_samples, 1);
    assert_eq!(r.tick_observation().unwrap(), before);
}

#[test]
fn e14_duplicate_keys_and_past_due_startup_are_rejected_atomically() {
    for schedule in [
        vec![scheduled(0, 1, 1)],
        vec![scheduled(2, 0, 1)],
        vec![scheduled(2, 1, 1), scheduled(3, 1, 2)],
        vec![scheduled(2, 1, 1), scheduled(2, 1, 2)],
    ] {
        assert!(matches!(
            Runtime::new_with_schedule(RuntimeConfig::default(), schedule),
            Err(BootError::InvalidSchedule)
        ));
    }
    let mut r = runtime();
    let work = Work::Transfer(Command::TransferToBalance(2));
    assert_eq!(
        r.submit_batch(&[Intent { sequence: 0, work }, Intent { sequence: 0, work }]),
        Err(CommandError::InvalidOrdering)
    );
    assert_eq!(r.submit_batch(&[Intent { sequence: 5, work }]), Ok(()));
    assert_eq!(
        r.submit_batch(&[Intent { sequence: 6, work }, Intent { sequence: 5, work }]),
        Err(CommandError::InvalidOrdering)
    );
    let reports = r.advance(1).unwrap();
    assert_eq!(reports[0].outcomes.len(), 1);
    assert_eq!(reports[0].observation.material.balance, 12);
}

#[test]
fn e16_render_cadence_and_wall_pacing_match_explicit_steps() {
    let mut app = build_headless(RuntimeConfig::default()).unwrap();
    let mut paced =
        Runtime::new_with_schedule(RuntimeConfig::default(), vec![scheduled(2, 1, 2)]).unwrap();
    let explicit =
        Runtime::new_with_schedule(RuntimeConfig::default(), vec![scheduled(2, 1, 2)]).unwrap();
    // Drive one runtime through the real Bevy headless App and the other directly.
    app.world_mut().insert_resource(explicit);
    app.world_mut()
        .resource_mut::<Runtime>()
        .submit(Command::TransferToBalance(3))
        .unwrap();
    paced.submit(Command::TransferToBalance(3)).unwrap();
    let mut expected = Vec::new();
    for _ in 0..3 {
        app.update();
        app.update();
        expected.extend(
            app.world_mut()
                .resource_mut::<Runtime>()
                .advance(1)
                .unwrap(),
        );
    }
    paced.run().unwrap();
    let mut actual = Vec::new();
    for ms in [40, 60, 200] {
        actual.extend(paced.service_wall(elapsed(ms)).unwrap());
    }
    assert_eq!(actual, expected);
    assert_eq!(
        paced.tick_observation().unwrap(),
        app.world()
            .resource::<Runtime>()
            .tick_observation()
            .unwrap()
    );
}

#[test]
fn e17_followup_created_in_tick_cannot_execute_until_next_tick() {
    let mut r = runtime();
    r.submit_batch(&[Intent {
        sequence: 0,
        work: Work::ScheduleNext {
            sequence: 1,
            command: Command::TransferToBalance(2),
        },
    }])
    .unwrap();
    let first = r.advance(1).unwrap();
    assert_eq!(first[0].observation.material.balance, 10);
    assert_eq!(first[0].observation.pending_operations, 1);
    let second = r.advance(1).unwrap();
    assert_eq!(second[0].observation.material.balance, 12);
    assert_eq!(second[0].observation.pending_operations, 0);
    assert!(r.advance(1).unwrap()[0].outcomes.is_empty());
}

#[test]
fn e18_stopped_runtime_cannot_advance() {
    let mut r = runtime();
    r.advance(1).unwrap();
    r.stop();
    let before = r.tick_observation().unwrap();
    assert_eq!(r.advance(1), Err(AdvanceError::NotRunning));
    assert_eq!(r.run(), Err(AdvanceError::NotRunning));
    assert_eq!(r.service_wall(elapsed(1000)), Err(AdvanceError::NotRunning));
    assert_eq!(r.tick_observation().unwrap(), before);
}
