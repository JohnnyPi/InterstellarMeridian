//! Exact material comparison must reject a known mismatch, with diagnostic context.
use interstellar_meridian::{
    application::{Runtime, RuntimeConfig},
    simulation::Command,
    snapshot::Snapshot,
};

fn compare(expected: &Snapshot, actual: &Snapshot) {
    assert_eq!(expected.tick, actual.tick, "committed tick mismatch");
    assert_eq!(
        expected.material.balance, actual.material.balance,
        "material.balance at tick {}",
        expected.tick
    );
    assert_eq!(
        expected, actual,
        "canonical snapshot at tick {}",
        expected.tick
    );
}

#[test]
fn v06_known_canonical_mismatch_is_detected() {
    let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
    let mut other = Runtime::new(RuntimeConfig::default()).unwrap();
    runtime.advance(1).unwrap();
    other.submit(Command::TransferToBalance(1)).unwrap();
    other.advance(1).unwrap();
    let expected = runtime.capture_snapshot().unwrap();
    let actual = other.capture_snapshot().unwrap();
    compare(&expected, &expected);
    let failure = std::panic::catch_unwind(|| compare(&expected, &actual)).unwrap_err();
    let message = failure
        .downcast_ref::<String>()
        .expect("assertion diagnostic");
    assert!(message.contains("material.balance at tick 1"), "{message}");
}
