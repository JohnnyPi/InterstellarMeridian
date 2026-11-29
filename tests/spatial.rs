use interstellar_meridian::identity::Id;
use interstellar_meridian::spatial::{Location, SpatialError, Topology};

fn id(n: u64) -> Id {
    Id::new(n).unwrap()
}
fn topology() -> Topology {
    Topology::new(&[id(1), id(2)], &[(id(1), id(2))]).unwrap()
}
fn point(t: &Topology, system: u64, anchor: f64, offset: f64) -> Location {
    Location::new(t, id(system), [anchor, 0.0, 0.0], [offset, 0.0, 0.0]).unwrap()
}

#[test]
fn d3_s01_s02_s03_s04_directed_topology() {
    let t = topology();
    assert_eq!(t.destinations(id(1)).collect::<Vec<_>>(), vec![id(2)]);
    assert_eq!(t.destinations(id(2)).count(), 0);
    assert_eq!(
        t,
        Topology::new(&[id(2), id(1)], &[(id(1), id(2))]).unwrap()
    );
    for links in [
        vec![(id(1), id(3))],
        vec![(id(1), id(1))],
        vec![(id(1), id(2)); 2],
    ] {
        assert!(Topology::new(&[id(1), id(2)], &links).is_err());
    }
    assert!(Topology::new(&[id(1), id(1)], &[]).is_err());
}

#[test]
fn s01_s02_s03_s04_location_admission() {
    let t = topology();
    let p = Location::new(&t, id(1), [-0.0, -1.0, 0.0], [0.0, -0.0, -1.0]).unwrap();
    assert_eq!(p.anchor()[0].to_bits(), 0);
    assert_eq!(p.offset()[1].to_bits(), 0);
    for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(Location::new(&t, id(1), [x, 0.0, 0.0], [0.0; 3]).is_err());
        assert!(Location::new(&t, id(1), [0.0; 3], [x, 0.0, 0.0]).is_err());
    }
    assert!(Location::new(&t, id(1), [1e13 + 1.0, 0.0, 0.0], [0.0; 3]).is_err());
    assert!(Location::new(&t, id(1), [0.0; 3], [1e6 + 1.0, 0.0, 0.0]).is_err());
    assert_eq!(
        Location::new(&t, id(3), [0.0; 3], [0.0; 3]),
        Err(SpatialError::UnknownSystem)
    );
}

#[test]
fn d3_s05_d4_s05_s06_s07_relative_precision() {
    let t = topology();
    let p = point(&t, 1, 1e13, 0.125);
    let q = point(&t, 1, 1e13, 0.124);
    assert!((p.relative_to(q).unwrap()[0] - 0.001).abs() <= 1e-12);
    let moved = p.translated(&t, [0.001, 0.0, 0.0]).unwrap();
    assert!((moved.relative_to(p).unwrap()[0] - 0.001).abs() <= 1e-12);
    assert_eq!(
        p.relative_to(point(&t, 2, 1e13, 0.125)),
        Err(SpatialError::DifferentSystem)
    );
}

#[test]
fn s08_s09_reanchor_preserves_relative_position_and_rejects_invalid_target() {
    let t = topology();
    let p = point(&t, 1, 1e13, 0.125);
    let q = point(&t, 1, 1e13, 0.124);
    let moved = p.reanchored(&t, [1e13 - 1000.0, 0.0, 0.0]).unwrap();
    let back = moved.reanchored(&t, p.anchor()).unwrap();
    for candidate in [moved, back] {
        assert!(
            (candidate.relative_to(q).unwrap()[0] - p.relative_to(q).unwrap()[0]).abs() <= 1e-6
        );
    }
    assert!(p.reanchored(&t, [1e13 - 1e6, 0.0, 0.0]).is_err());
    assert!(p.reanchored(&t, [1e13 - 0.5, 0.0, 0.0]).is_err());
    assert_eq!(p.offset()[0], 0.125);
}

#[test]
fn s10_s11_s12_s13_projection_is_read_only() {
    let t = topology();
    let camera = point(&t, 1, 0.0, 0.0);
    let p = Location::new(&t, id(1), [0.0; 3], [0.125, -0.25, 1.5]).unwrap();
    assert_eq!(p.project(camera).unwrap(), [0.125, -0.25, 1.5]);
    let edge = point(&t, 1, 0.0, 99999.997);
    assert!((f64::from(edge.project(camera).unwrap()[0]) - 99999.997).abs() <= 0.004);
    assert!(point(&t, 1, 0.0, 100001.0).project(camera).is_err());
    let shifted = point(&t, 1, 0.0, 100.0);
    assert_eq!(p.project(shifted).unwrap()[0], -99.875);
    assert_eq!(p.offset(), [0.125, -0.25, 1.5]);
}
