use bevy::prelude::*;
use interstellar_meridian::application::{Runtime, RuntimeConfig};
use interstellar_meridian::fixture::FixtureCommand;
use interstellar_meridian::identity::{
    Draft, Id, Kind, Record, Reference, Registry, ViewIdentity, resolve_view,
};
use interstellar_meridian::simulation::{Intent, Work};
fn id(n: u64) -> Id {
    Id::new(n).unwrap()
}
fn draft() -> Draft {
    Draft {
        kind: Kind::Object,
        value: 10,
        required: None,
    }
}
#[test]
fn i01_i02_i03_i05_i06_ordered_creation_exhaustion_no_reuse() {
    let mut a = Registry::default();
    let mut b = Registry::default();
    assert_eq!(a.create(&[draft(), draft()]).unwrap(), vec![id(1), id(2)]);
    b.create(&[draft(), draft()]).unwrap();
    assert_eq!(a, b);
    let before = a.clone();
    assert!(a.create(&[]).is_err());
    assert_eq!(a, before);
    a.retire(id(2)).unwrap();
    assert!(a.get(id(2)).is_none());
    assert_eq!(a.create(&[draft()]).unwrap(), vec![id(3)]);
    assert_eq!(a.high_water(), 3);
    let mut exhausted = Registry::from_records(u64::MAX - 1, &[]).unwrap();
    let before = exhausted.clone();
    assert!(exhausted.create(&[draft(), draft()]).is_err());
    assert_eq!(exhausted, before);
    assert_eq!(exhausted.create(&[draft()]).unwrap(), vec![id(u64::MAX)]);
    assert!(exhausted.create(&[draft()]).is_err());
}
#[test]
fn i04_i07_i08_duplicate_and_required_reference_validation() {
    assert!(Id::new(0).is_none());
    let record = Record {
        id: id(1),
        facts: draft(),
    };
    assert!(Registry::from_records(1, &[record, record]).is_err());
    let mut a = Registry::default();
    let reference = Reference {
        id: id(2),
        kind: Kind::Object,
    };
    let dependent = Draft {
        required: Some(reference),
        ..draft()
    };
    assert!(a.create(&[dependent]).is_err());
    assert_eq!(a.high_water(), 0);
    a.create(&[dependent, draft()]).unwrap();
    let before = a.clone();
    assert!(a.retire(id(2)).is_err());
    assert_eq!(a, before);
    let wrong = Draft {
        required: Some(Reference {
            id: id(2),
            kind: Kind::System,
        }),
        ..draft()
    };
    assert!(a.create(&[wrong]).is_err());
    assert_eq!(a, before);
    a.clear_reference(id(1)).unwrap();
    a.retire(id(2)).unwrap();
    assert_eq!(a.high_water(), 2);
}
#[test]
fn i09_i14_i18_views_are_disposable_and_stale_handles_fail() {
    let mut registry = Registry::default();
    registry.create(&[draft(), draft()]).unwrap();
    let before = registry.clone();
    let mut world = World::new();
    let old = world.spawn(ViewIdentity(id(1))).id();
    assert_eq!(
        resolve_view(&world, &registry, old, id(1))
            .unwrap()
            .facts
            .value,
        10
    );
    let _ = world.despawn(old);
    let _other = world.spawn(ViewIdentity(id(2))).id();
    let new = world.spawn(ViewIdentity(id(1))).id();
    assert!(resolve_view(&world, &registry, old, id(1)).is_none());
    assert!(resolve_view(&world, &registry, new, id(2)).is_none());
    assert_eq!(
        resolve_view(&world, &registry, new, id(1))
            .unwrap()
            .facts
            .value,
        10
    );
    assert_eq!(registry, before);
}
#[test]
fn identity_changes_only_on_admitted_tick() {
    let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
    let before = runtime.fixture_observation().unwrap();
    runtime
        .submit_batch(&[Intent {
            sequence: 0,
            work: Work::Fixture(FixtureCommand::Create(draft())),
        }])
        .unwrap();
    assert_eq!(runtime.fixture_observation().unwrap(), before);
    assert!(runtime.advance(1).unwrap()[0].outcomes[0].result.is_ok());
    let after = runtime.fixture_observation().unwrap();
    assert_eq!(
        after.registry.high_water(),
        before.registry.high_water() + 1
    );
}
