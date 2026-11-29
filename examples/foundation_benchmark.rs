//! T3.10 §6 synthetic foundation measurements. Run only on the reference workstation.
use std::time::{Duration, Instant};

use interstellar_meridian::{
    application::{Runtime, RuntimeConfig},
    content::{Catalog, DefinitionId},
    identity::{Draft, Id, Kind, Registry},
    snapshot::{PendingKind, PendingOperation, Snapshot},
};

fn id(n: u64) -> Id {
    Id::new(n).unwrap()
}

fn fixture() -> (Snapshot, Catalog) {
    let bytes = include_bytes!("../content/fixture.json");
    let catalog = Catalog::decode("benchmark", bytes).unwrap();
    let mut snapshot =
        Runtime::new_from_content_bytes(RuntimeConfig::default(), "benchmark", bytes)
            .unwrap()
            .capture_snapshot()
            .unwrap();
    let mut registry = Registry::default();
    registry
        .create(
            &[Draft {
                kind: Kind::System,
                value: 0,
                required: None,
            }; 2],
        )
        .unwrap();
    let ids = registry
        .create(
            &[Draft {
                kind: Kind::Object,
                value: 10,
                required: None,
            }; 100],
        )
        .unwrap();
    let alpha = DefinitionId::parse("core:fixture.alpha").unwrap();
    snapshot.fixture.high_water = registry.high_water();
    snapshot.fixture.records = registry.records().copied().collect();
    snapshot.fixture.bindings = ids.iter().map(|&id| (id, alpha)).collect();
    snapshot.fixture.systems = vec![id(1), id(2)];
    snapshot.fixture.links = vec![(id(1), id(2))];
    snapshot.pending = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| PendingOperation {
            tick: i as u64 + 1,
            sequence: i as u64 + 1,
            kind: PendingKind::Increment { id, amount: 2 },
        })
        .collect();
    snapshot.scheduled_high_water = 100;
    assert_eq!(snapshot.fixture.streams.len(), 2);
    (snapshot, catalog)
}

fn advance_checked(runtime: &mut Runtime, ticks: u64) {
    for tick in 1..=ticks {
        let reports = runtime.advance(1).unwrap();
        assert_eq!(reports[0].observation.tick, tick);
        assert_eq!(reports[0].outcomes.len(), usize::from(tick <= 100));
        for outcome in &reports[0].outcomes {
            assert_eq!(outcome.result, Ok(()));
        }
        let view = runtime.fixture_observation().unwrap();
        let mut count = 0;
        for record in view.registry.records() {
            if record.facts.kind == Kind::Object {
                count += 1;
                assert_eq!(record.id.get(), count + 2);
                assert_eq!(record.facts.value, if count <= tick { 12 } else { 10 });
            }
        }
        assert_eq!(count, 100);
    }
}

fn summary(label: &str, samples: &[Duration], median_limit: Duration, max_limit: Duration) -> bool {
    let raw_ms: Vec<_> = samples.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    println!("{label} raw_ms={raw_ms:?}");
    let mut ordered = samples.to_vec();
    ordered.sort_unstable();
    let n = ordered.len();
    let median = if n.is_multiple_of(2) {
        (ordered[n / 2 - 1] + ordered[n / 2]) / 2
    } else {
        ordered[n / 2]
    };
    let max = ordered[n - 1];
    let passed = median <= median_limit && max <= max_limit;
    println!(
        "{label} median_ms={} max_ms={} passed={passed}",
        median.as_secs_f64() * 1000.0,
        max.as_secs_f64() * 1000.0
    );
    passed
}

fn main() {
    let (initial, catalog) = fixture();
    let mut warm = Runtime::from_snapshot(&initial, &catalog).unwrap();
    advance_checked(&mut warm, 1000);
    let mut ticks = Vec::new();
    let mut expected = None;
    for _ in 0..5 {
        let mut runtime = Runtime::from_snapshot(&initial, &catalog).unwrap();
        let start = Instant::now();
        advance_checked(&mut runtime, 10_000);
        ticks.push(start.elapsed());
        let state = runtime.capture_snapshot().unwrap();
        assert!(state.pending.is_empty());
        assert_eq!(state.tick, 10_000);
        assert_eq!(state.fixture.streams, initial.fixture.streams);
        if let Some(previous) = &expected {
            assert_eq!(&state, previous);
        } else {
            expected = Some(state);
        }
    }
    let mut runtime = Runtime::from_snapshot(&initial, &catalog).unwrap();
    advance_checked(&mut runtime, 50);
    let expected = runtime.capture_snapshot().unwrap();
    assert_eq!(expected.pending.len(), 50);
    let warm = Runtime::from_snapshot(&expected, &catalog).unwrap();
    assert_eq!(warm.capture_snapshot().unwrap(), expected);
    let mut captures = Vec::new();
    let mut restores = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        let captured = runtime.capture_snapshot().unwrap();
        captures.push(start.elapsed());
        assert_eq!(captured, expected);
        let start = Instant::now();
        let restored = Runtime::from_snapshot(&captured, &catalog).unwrap();
        restores.push(start.elapsed());
        assert_eq!(restored.capture_snapshot().unwrap(), expected);
    }
    let tick_ok = summary(
        "ticks_10000",
        &ticks,
        Duration::from_secs(10),
        Duration::from_secs(20),
    );
    let capture_ok = summary(
        "capture",
        &captures,
        Duration::from_millis(10),
        Duration::from_millis(50),
    );
    let restore_ok = summary(
        "restore",
        &restores,
        Duration::from_millis(10),
        Duration::from_millis(50),
    );
    assert!(
        tick_ok && capture_ok && restore_ok,
        "T3.10 foundation budget exceeded"
    );
}
