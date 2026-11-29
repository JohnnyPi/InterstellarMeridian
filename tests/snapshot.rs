//! D9 §8.6 and D4 §§9–10 synthetic continuation fixture (no fictional canon).
use std::time::Duration;

use interstellar_meridian::{
    application::{Runtime, RuntimeConfig},
    clock::ExecutionMode,
    content::{Catalog, DefinitionId},
    fixture::FixtureCommand,
    identity::{Draft, Id, Kind, Reference, Registry},
    randomness::{Stream, StreamKey},
    simulation::{Command, CommandError, Intent, OperationPhase, TickReport, Work},
    snapshot::{
        PendingKind, PendingOperation, PlacementSnapshot, Representation, Snapshot, SnapshotError,
        StreamOwner, StreamSnapshot,
    },
};

const CONTENT: &[u8] = include_bytes!("../content/fixture.json");
const INITIAL_STATE: u64 = 0x767c4027ac6a1dd8;
const FIRST_STATE: u64 = 0x14b3b9e12bb499ed;
const FIRST_WORD: u64 = 0x86681709316ed434;
const SECOND_STATE: u64 = 0xb2eb339aaaff1602;
const SECOND_WORD: u64 = 0x71923aa7a6720a6c;

fn id(n: u64) -> Id {
    Id::new(n).unwrap()
}

fn alpha() -> DefinitionId {
    DefinitionId::parse("core:fixture.alpha").unwrap()
}

fn key() -> StreamKey {
    StreamKey {
        domain: 2,
        context: 3,
    }
}

fn initial() -> (Snapshot, Catalog) {
    let catalog = Catalog::decode("fixture", CONTENT).unwrap();
    let empty =
        Runtime::new_from_content_bytes(RuntimeConfig::default(), "fixture", CONTENT).unwrap();
    let mut snapshot = empty.capture_snapshot().unwrap();
    // Explicit initialization in stable order. ID 4 is allocated and retired,
    // rather than treating a missing record as proof of retirement.
    let mut registry = Registry::default();
    let system = Draft {
        kind: Kind::System,
        value: 0,
        required: None,
    };
    let object = Draft {
        kind: Kind::Object,
        value: 10,
        required: None,
    };
    assert_eq!(
        registry.create(&[system, system, object, object]).unwrap(),
        vec![id(1), id(2), id(3), id(4)]
    );
    registry.retire(id(4)).unwrap();
    snapshot.fixture.high_water = registry.high_water();
    snapshot.fixture.records = registry.records().copied().collect();
    snapshot.fixture.bindings = vec![(id(3), alpha())];
    snapshot.fixture.systems = vec![id(1), id(2)];
    snapshot.fixture.links = vec![(id(1), id(2))];
    snapshot.fixture.placements = vec![PlacementSnapshot {
        id: id(3),
        system: id(1),
        anchor_bits: [1e13_f64.to_bits(), 0, 0],
        offset_bits: [0.125_f64.to_bits(), 0, 0],
        detail: Representation::Remote,
        generation: 1,
    }];
    let state = Stream::derive(snapshot.fixture.seed, key())
        .unwrap()
        .state();
    assert_eq!(state, INITIAL_STATE);
    snapshot.fixture.streams.push(StreamSnapshot {
        key: key(),
        owner: StreamOwner::Object(id(3)),
        state,
    });
    snapshot.scheduled_high_water = 1;
    snapshot.pending = vec![PendingOperation {
        tick: 3,
        sequence: 1,
        kind: PendingKind::Increment {
            id: id(3),
            amount: 2,
        },
    }];
    (snapshot, catalog)
}

fn runtime() -> Runtime {
    let (candidate, catalog) = initial();
    Runtime::from_snapshot(&candidate, &catalog).unwrap()
}

fn step(r: &mut Runtime, work: Work) -> TickReport {
    r.submit_batch(&[Intent { sequence: 0, work }]).unwrap();
    r.advance(1).unwrap().remove(0)
}

fn value(r: &Runtime, object: Id) -> u64 {
    r.fixture_observation()
        .unwrap()
        .registry
        .get(object)
        .unwrap()
        .facts
        .value
}

#[test]
fn p01_p02_capture_is_read_only_and_refuses_unresolved_intents() {
    let mut r = runtime();
    let before = r.capture_snapshot().unwrap();
    assert_eq!(r.capture_snapshot().unwrap(), before);
    assert_eq!(r.last_committed_tick(), 0);
    assert_eq!(before.fixture.high_water, 4);
    r.submit(Command::TransferToBalance(1)).unwrap();
    assert_eq!(r.capture_snapshot(), Err(SnapshotError::PendingIntents));
    r.advance(1).unwrap();
    assert_eq!(r.capture_snapshot().unwrap().material.balance, 11);
}

#[test]
fn p03_p04_p05_p06_p16_p18_s16_exact_continuation() {
    let mut uninterrupted = runtime();
    let placement = uninterrupted.fixture_observation().unwrap().placements[&id(3)];
    let first = step(
        &mut uninterrupted,
        Work::Fixture(FixtureCommand::UpdatePlaced {
            writer: placement.writer(id(3)),
            value: 15,
        }),
    );
    assert_eq!(first.outcomes[0].result, Ok(()));
    assert_eq!(first.outcomes[0].raw_word, Some(FIRST_WORD));
    uninterrupted.advance(1).unwrap();
    let captured = uninterrupted.capture_snapshot().unwrap();
    assert_eq!(
        (
            captured.tick,
            captured.fixture.high_water,
            captured.scheduled_high_water
        ),
        (2, 4, 1)
    );
    assert_eq!(value(&uninterrupted, id(3)), 15);
    assert_eq!(captured.pending.len(), 1);
    assert_eq!(
        uninterrupted.fixture_observation().unwrap().streams[&key()],
        FIRST_STATE
    );
    let supplied_catalog = Catalog::decode("restore fixture", CONTENT).unwrap();
    let mut restored = Runtime::from_snapshot(&captured, &supplied_catalog).unwrap();
    assert_eq!(restored.capture_snapshot().unwrap(), captured);
    assert_eq!(restored.mode(), ExecutionMode::Paused);
    assert_eq!(restored.pacing().remainder_ns, 0);
    assert!(
        restored
            .service_wall(Duration::from_secs(5000))
            .unwrap()
            .is_empty()
    );
    assert_eq!(restored.capture_snapshot().unwrap(), captured);
    let expected = uninterrupted.advance(1).unwrap();
    let actual = restored.advance(1).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(actual[0].observation.tick, 3);
    assert_eq!(actual[0].outcomes[0].phase, OperationPhase::Scheduled);
    assert_eq!(actual[0].outcomes[0].sequence, 1);
    assert_eq!(actual[0].outcomes[0].result, Ok(()));
    assert_eq!(value(&restored, id(3)), 17);
    assert_eq!(
        restored.capture_snapshot().unwrap(),
        uninterrupted.capture_snapshot().unwrap()
    );
    let create = Work::Fixture(FixtureCommand::CreatePlaced {
        definition: alpha(),
        location: placement.location,
        draw_from: Some(placement.writer(id(3))),
    });
    let a = step(&mut uninterrupted, create);
    let b = step(&mut restored, create);
    assert_eq!(a, b);
    assert_eq!(b.outcomes.len(), 1);
    assert_eq!(b.outcomes[0].raw_word, Some(SECOND_WORD));
    let final_state = restored.capture_snapshot().unwrap();
    assert_eq!(final_state, uninterrupted.capture_snapshot().unwrap());
    assert_eq!(
        (
            final_state.tick,
            final_state.fixture.high_water,
            final_state.scheduled_high_water
        ),
        (4, 5, 1)
    );
    assert!(final_state.pending.is_empty());
    assert_eq!(value(&restored, id(3)), 17);
    assert_eq!(value(&restored, id(5)), 10);
    let view = restored.fixture_observation().unwrap();
    assert_eq!(view.streams[&key()], SECOND_STATE);
    assert_eq!(view.placements[&id(3)].location, placement.location);
    assert_eq!(view.placements[&id(5)].location, placement.location);
}

#[test]
fn i10_i11_i12_s14_handoff_preserves_facts_and_rejects_stale_writers() {
    let (mut candidate, catalog) = initial();
    candidate.fixture.records[2].facts.required = Some(Reference {
        id: id(2),
        kind: Kind::System,
    });
    let mut r = Runtime::from_snapshot(&candidate, &catalog).unwrap();
    let before = r.capture_snapshot().unwrap();
    let remote = r.fixture_observation().unwrap().placements[&id(3)];
    let request = |writer, target| {
        Work::Fixture(FixtureCommand::Handoff {
            writer,
            target,
            location: remote.location,
        })
    };
    let rejected = step(
        &mut r,
        request(remote.writer(id(3)), Representation::Remote),
    );
    assert_eq!(
        rejected.outcomes[0].result,
        Err(CommandError::InvalidFixture)
    );
    let after = r.capture_snapshot().unwrap();
    assert_eq!(after.fixture, before.fixture);
    assert_eq!(after.pending, before.pending);
    let promoted = step(
        &mut r,
        request(remote.writer(id(3)), Representation::Active),
    );
    assert_eq!(promoted.outcomes[0].result, Ok(()));
    let active = r.fixture_observation().unwrap().placements[&id(3)];
    assert_eq!(active.detail, Representation::Active);
    assert_eq!(active.location, remote.location);
    assert_eq!(value(&r, id(3)), 10);
    let promoted_snapshot = r.capture_snapshot().unwrap();
    assert_eq!(promoted_snapshot.pending, before.pending);
    assert_eq!(promoted_snapshot.fixture.records, before.fixture.records);
    assert_eq!(promoted_snapshot.fixture.streams, before.fixture.streams);
    assert_eq!(promoted_snapshot.fixture.high_water, 4);
    let stale = step(
        &mut r,
        Work::Fixture(FixtureCommand::UpdatePlaced {
            writer: remote.writer(id(3)),
            value: 99,
        }),
    );
    assert_eq!(stale.outcomes[0].result, Err(CommandError::InvalidFixture));
    // Due work at tick 3 resolves against the current authoritative record.
    assert_eq!(value(&r, id(3)), 12);
    assert_eq!(
        step(
            &mut r,
            request(active.writer(id(3)), Representation::Remote)
        )
        .outcomes[0]
            .result,
        Ok(())
    );
    let current = r.fixture_observation().unwrap().placements[&id(3)];
    assert_eq!(
        step(
            &mut r,
            request(current.writer(id(3)), Representation::Active)
        )
        .outcomes[0]
            .result,
        Ok(())
    );
    let reentered = r.fixture_observation().unwrap().placements[&id(3)];
    assert_ne!(reentered.writer(id(3)), active.writer(id(3)));
    assert_eq!(reentered.location, remote.location);
    assert_eq!(value(&r, id(3)), 12);
    let stale = step(
        &mut r,
        Work::Fixture(FixtureCommand::UpdatePlaced {
            writer: active.writer(id(3)),
            value: 99,
        }),
    );
    assert_eq!(stale.outcomes[0].result, Err(CommandError::InvalidFixture));
    assert_eq!(
        r.fixture_observation().unwrap().streams[&key()],
        INITIAL_STATE
    );
    assert_eq!(r.fixture_observation().unwrap().registry.high_water(), 4);
    let bypass = step(
        &mut r,
        Work::Fixture(FixtureCommand::SetDefinedValue {
            id: id(3),
            value: 99,
        }),
    );
    assert_eq!(bypass.outcomes[0].result, Err(CommandError::InvalidFixture));
    assert_eq!(value(&r, id(3)), 12);
    assert_eq!(
        r.fixture_observation()
            .unwrap()
            .registry
            .get(id(3))
            .unwrap()
            .facts
            .required,
        Some(Reference {
            id: id(2),
            kind: Kind::System
        })
    );
}

#[test]
fn i17_retirement_cancels_frozen_due_and_future_work() {
    let (mut candidate, catalog) = initial();
    candidate.scheduled_high_water = 2;
    candidate.pending.push(PendingOperation {
        tick: 4,
        sequence: 2,
        kind: PendingKind::Increment {
            id: id(3),
            amount: 1,
        },
    });
    let mut r = Runtime::from_snapshot(&candidate, &catalog).unwrap();
    r.advance(2).unwrap();
    let report = step(&mut r, Work::Fixture(FixtureCommand::Retire(id(3))));
    assert_eq!(report.outcomes.len(), 3);
    assert_eq!(report.outcomes[0].result, Ok(()));
    for (outcome, sequence) in report.outcomes[1..].iter().zip([1, 2]) {
        assert_eq!(outcome.phase, OperationPhase::Scheduled);
        assert_eq!(outcome.sequence, sequence);
        assert_eq!(outcome.result, Err(CommandError::Canceled));
    }
    let state = r.capture_snapshot().unwrap();
    assert!(state.pending.is_empty());
    assert_eq!(state.scheduled_high_water, 2);
    assert_eq!(state.fixture.high_water, 4);
    assert!(
        r.fixture_observation()
            .unwrap()
            .registry
            .get(id(3))
            .is_none()
    );
    assert!(r.advance(1).unwrap()[0].outcomes.is_empty());
    let created = step(
        &mut r,
        Work::Fixture(FixtureCommand::CreateDefined(alpha())),
    );
    assert_eq!(created.outcomes[0].result, Ok(()));
    assert_eq!(value(&r, id(5)), 10);
}

#[test]
fn i17_rejected_retirement_does_not_cancel_pending_work() {
    let (mut candidate, catalog) = initial();
    candidate.fixture.records[0].facts.required = Some(Reference {
        id: id(3),
        kind: Kind::Object,
    });
    let mut r = Runtime::from_snapshot(&candidate, &catalog).unwrap();
    let result = step(&mut r, Work::Fixture(FixtureCommand::Retire(id(3))));
    assert_eq!(result.outcomes[0].result, Err(CommandError::InvalidFixture));
    assert_eq!(r.capture_snapshot().unwrap().pending, candidate.pending);
    r.advance(2).unwrap();
    assert_eq!(value(&r, id(3)), 12);
}

#[test]
fn p07_p20_reject_invalid_pending_candidates() {
    let (valid, catalog) = initial();
    for (tick, sequence, target, amount) in [
        (0, 1, 3, 2),
        (3, 0, 3, 2),
        (3, 2, 3, 2),
        (3, 1, 4, 2),
        (3, 1, 3, 0),
        (3, 1, 3, 101),
    ] {
        let mut bad = valid.clone();
        bad.pending[0] = PendingOperation {
            tick,
            sequence,
            kind: PendingKind::Increment {
                id: id(target),
                amount,
            },
        };
        assert!(Runtime::from_snapshot(&bad, &catalog).is_err());
    }
    let mut bad = valid.clone();
    let mut duplicate = bad.pending[0];
    duplicate.tick = 4;
    bad.pending.push(duplicate);
    assert!(Runtime::from_snapshot(&bad, &catalog).is_err());
}

#[test]
fn p08_p21_scheduler_history_survives_empty_queue_and_exhaustion_is_atomic() {
    let mut r = runtime();
    r.advance(3).unwrap();
    let snapshot = r.capture_snapshot().unwrap();
    assert_eq!(snapshot.scheduled_high_water, 1);
    assert!(snapshot.pending.is_empty());
    let mut restored = Runtime::from_snapshot(&snapshot, &snapshot.fixture.catalog).unwrap();
    let result = step(
        &mut restored,
        Work::ScheduleIncrement {
            tick: 5,
            id: id(3),
            amount: 1,
        },
    );
    assert_eq!(result.outcomes[0].result, Ok(()));
    let snapshot = restored.capture_snapshot().unwrap();
    assert_eq!(snapshot.pending[0].sequence, 2);
    assert_eq!(snapshot.scheduled_high_water, 2);
    let mut exhausted = snapshot.clone();
    exhausted.scheduled_high_water = u64::MAX;
    let mut r = Runtime::from_snapshot(&exhausted, &snapshot.fixture.catalog).unwrap();
    let result = step(
        &mut r,
        Work::ScheduleIncrement {
            tick: 6,
            id: id(3),
            amount: 1,
        },
    );
    assert_eq!(
        result.outcomes[0].result,
        Err(CommandError::InvalidOrdering)
    );
    // The previously due operation can still resolve normally at tick 5.
    assert_eq!(value(&r, id(3)), 13);
    assert_eq!(r.capture_snapshot().unwrap().scheduled_high_water, u64::MAX);
    let before = r.capture_snapshot().unwrap();
    let result = step(
        &mut r,
        Work::ScheduleIncrement {
            tick: 7,
            id: id(3),
            amount: 1,
        },
    );
    assert_eq!(
        result.outcomes[0].result,
        Err(CommandError::InvalidOrdering)
    );
    let after = r.capture_snapshot().unwrap();
    assert_eq!(after.fixture, before.fixture);
    assert_eq!(after.pending, before.pending);
    assert_eq!(after.scheduled_high_water, before.scheduled_high_water);
}

#[test]
fn p09_p10_versions_and_quantum_are_independent() {
    let (valid, catalog) = initial();
    for field in 0..6 {
        let mut bad = valid.clone();
        match field {
            0 => bad.schema_version += 1,
            1 => bad.content_schema_version += 1,
            2 => bad.quantum_ns += 1,
            3 => bad.fixture.seed.rng_version += 1,
            4 => bad.fixture.seed.recipe_version += 1,
            _ => bad.fixture.seed.material_version += 1,
        }
        assert!(Runtime::from_snapshot(&bad, &catalog).is_err());
    }
}

#[test]
fn c19_p11_p17_content_mismatch_and_failed_replacement_preserve_session() {
    let mut r = runtime();
    r.advance(2).unwrap();
    let before = r.capture_snapshot().unwrap();
    let changed = std::str::from_utf8(CONTENT)
        .unwrap()
        .replace("\"initial_value\": 10", "\"initial_value\": 11");
    let changed = Catalog::decode("changed", changed.as_bytes()).unwrap();
    assert_ne!(changed, before.fixture.catalog);
    assert_eq!(
        r.replace_from_snapshot(&before, &changed),
        Err(SnapshotError::Incompatible("catalog"))
    );
    assert_eq!(r.capture_snapshot().unwrap(), before);
    let mut bad = before.clone();
    bad.material.balance = 99;
    assert!(
        r.replace_from_snapshot(&bad, &before.fixture.catalog)
            .is_err()
    );
    assert_eq!(r.capture_snapshot().unwrap(), before);
    r.run().unwrap();
    r.service_wall(Duration::from_millis(50)).unwrap();
    assert_eq!(
        r.replace_from_snapshot(&before, &before.fixture.catalog),
        Err(SnapshotError::NotPaused)
    );
    r.pause().unwrap();
    r.replace_from_snapshot(&before, &before.fixture.catalog)
        .unwrap();
    assert_eq!(r.capture_snapshot().unwrap(), before);
    assert_eq!(r.pacing().remainder_ns, 0);
}

#[test]
fn i13_i16_p12_p13_reject_conflicting_and_dangling_records() {
    let (valid, catalog) = initial();
    assert!(Id::new(0).is_none());
    for case in 0..7 {
        let mut bad = valid.clone();
        match case {
            0 => bad.fixture.records.push(bad.fixture.records[2]),
            1 => bad.fixture.high_water = 2,
            2 => bad.fixture.placements.push(bad.fixture.placements[0]),
            3 => {
                bad.fixture.records[2].facts.required = Some(Reference {
                    id: id(4),
                    kind: Kind::Object,
                })
            }
            4 => bad.fixture.bindings[0].1 = DefinitionId::parse("core:fixture.missing").unwrap(),
            5 => bad.fixture.systems[1] = id(4),
            _ => {
                bad.fixture.records[2].facts.required = Some(Reference {
                    id: id(1),
                    kind: Kind::Object,
                })
            }
        }
        assert!(
            Runtime::from_snapshot(&bad, &catalog).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn p14_reject_duplicate_unregistered_and_misowned_streams() {
    let (valid, catalog) = initial();
    for case in 0..5 {
        let mut bad = valid.clone();
        let index = bad.fixture.streams.len() - 1;
        match case {
            0 => bad.fixture.streams.push(bad.fixture.streams[index]),
            1 => bad.fixture.streams[index].key.domain = 99,
            2 => bad.fixture.streams[index].owner = StreamOwner::Object(id(4)),
            3 => {
                bad.fixture.streams.pop();
            }
            _ => bad.fixture.streams[index].key.context = 4,
        }
        assert!(
            Runtime::from_snapshot(&bad, &catalog).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn s15_p15_invalid_coordinates_rejected_and_zero_normalized() {
    let (valid, catalog) = initial();
    for bits in [
        f64::NAN.to_bits(),
        f64::INFINITY.to_bits(),
        (1e13_f64 + 1.0).to_bits(),
    ] {
        let mut bad = valid.clone();
        bad.fixture.placements[0].anchor_bits[0] = bits;
        assert!(Runtime::from_snapshot(&bad, &catalog).is_err());
    }
    let mut bad = valid.clone();
    bad.fixture.placements[0].system = id(4);
    assert!(Runtime::from_snapshot(&bad, &catalog).is_err());
    let mut negative_zero = valid.clone();
    negative_zero.fixture.placements[0].offset_bits[1] = (-0.0_f64).to_bits();
    let normalized = Runtime::from_snapshot(&negative_zero, &catalog)
        .unwrap()
        .capture_snapshot()
        .unwrap();
    assert_eq!(normalized.fixture.placements[0].offset_bits[1], 0);
}

#[test]
fn p19_reordered_candidates_produce_canonical_equality() {
    let (mut valid, catalog) = initial();
    valid.scheduled_high_water = 2;
    valid.pending.push(PendingOperation {
        tick: 4,
        sequence: 2,
        kind: PendingKind::Transfer(Command::TransferToBalance(1)),
    });
    let canonical = Runtime::from_snapshot(&valid, &catalog)
        .unwrap()
        .capture_snapshot()
        .unwrap();
    let mut reversed = valid;
    reversed.fixture.records.reverse();
    reversed.fixture.tokens.reverse();
    reversed.fixture.streams.reverse();
    reversed.fixture.systems.reverse();
    reversed.pending.reverse();
    assert_eq!(
        Runtime::from_snapshot(&reversed, &catalog)
            .unwrap()
            .capture_snapshot()
            .unwrap(),
        canonical
    );
}

#[test]
fn schedule_and_placement_rejections_do_not_consume_ids_or_sequences() {
    let mut r = runtime();
    let before = r.capture_snapshot().unwrap();
    let invalid = [
        Intent {
            sequence: 0,
            work: Work::ScheduleIncrement {
                tick: 1,
                id: id(3),
                amount: 1,
            },
        },
        Intent {
            sequence: 1,
            work: Work::ScheduleIncrement {
                tick: 5,
                id: id(4),
                amount: 1,
            },
        },
        Intent {
            sequence: 2,
            work: Work::ScheduleIncrement {
                tick: 5,
                id: id(3),
                amount: 0,
            },
        },
        Intent {
            sequence: 3,
            work: Work::ScheduleNext {
                sequence: 1,
                command: Command::TransferToBalance(1),
            },
        },
    ];
    r.submit_batch(&invalid).unwrap();
    assert!(
        r.advance(1).unwrap()[0]
            .outcomes
            .iter()
            .all(|outcome| outcome.result.is_err())
    );
    let after = r.capture_snapshot().unwrap();
    assert_eq!(after.fixture, before.fixture);
    assert_eq!(after.pending, before.pending);
    assert_eq!(after.scheduled_high_water, before.scheduled_high_water);
    let foreign_topology = interstellar_meridian::spatial::Topology::new(&[id(99)], &[]).unwrap();
    let location = interstellar_meridian::spatial::Location::new(
        &foreign_topology,
        id(99),
        [0.0; 3],
        [0.0; 3],
    )
    .unwrap();
    let placement = r.fixture_observation().unwrap().placements[&id(3)];
    let result = step(
        &mut r,
        Work::Fixture(FixtureCommand::CreatePlaced {
            definition: alpha(),
            location,
            draw_from: Some(placement.writer(id(3))),
        }),
    );
    assert_eq!(result.outcomes[0].result, Err(CommandError::InvalidFixture));
    assert_eq!(r.capture_snapshot().unwrap().fixture, before.fixture);
}
