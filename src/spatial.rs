//! T4 spatial value primitives (D3 §4, D4 §10). No rendering or travel authority.
use crate::identity::Id;
use std::collections::BTreeSet;

pub const ANCHOR_LIMIT: f64 = 1e13;
pub const OFFSET_LIMIT: f64 = 1e6;
pub const PROJECTION_LIMIT: f64 = 100_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialError {
    UnknownSystem,
    DuplicateSystem,
    DuplicateLink,
    SelfLink,
    NonFinite,
    OutsideEnvelope,
    DifferentSystem,
    InvalidAnchorShift,
}

/// Validated directed topology. IDs must be supplied by the universe authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topology {
    systems: BTreeSet<Id>,
    links: BTreeSet<(Id, Id)>,
}
impl Topology {
    pub fn new(systems: &[Id], links: &[(Id, Id)]) -> Result<Self, SpatialError> {
        let system_set: BTreeSet<_> = systems.iter().copied().collect();
        if system_set.len() != systems.len() {
            return Err(SpatialError::DuplicateSystem);
        }
        let mut link_set = BTreeSet::new();
        for &(source, destination) in links {
            if !system_set.contains(&source) || !system_set.contains(&destination) {
                return Err(SpatialError::UnknownSystem);
            }
            if source == destination {
                return Err(SpatialError::SelfLink);
            }
            if !link_set.insert((source, destination)) {
                return Err(SpatialError::DuplicateLink);
            }
        }
        Ok(Self {
            systems: system_set,
            links: link_set,
        })
    }
    pub fn contains(&self, id: Id) -> bool {
        self.systems.contains(&id)
    }
    pub fn systems(&self) -> impl Iterator<Item = Id> + '_ {
        self.systems.iter().copied()
    }
    pub fn links(&self) -> impl Iterator<Item = (Id, Id)> + '_ {
        self.links.iter().copied()
    }
    pub fn destinations(&self, source: Id) -> impl Iterator<Item = Id> + '_ {
        self.links
            .iter()
            .filter_map(move |&(a, b)| (a == source).then_some(b))
    }
}

fn normalized(mut v: [f64; 3], limit: f64) -> Result<[f64; 3], SpatialError> {
    for x in &mut v {
        if !x.is_finite() {
            return Err(SpatialError::NonFinite);
        }
        if x.abs() > limit {
            return Err(SpatialError::OutsideEnvelope);
        }
        if *x == 0.0 {
            *x = 0.0;
        }
    }
    Ok(v)
}

/// Validated value, not an independently writable material object.
#[derive(Debug, Clone, Copy)]
pub struct Location {
    system: Id,
    anchor: [f64; 3],
    offset: [f64; 3],
}
impl PartialEq for Location {
    fn eq(&self, other: &Self) -> bool {
        self.system == other.system
            && self.anchor.map(f64::to_bits) == other.anchor.map(f64::to_bits)
            && self.offset.map(f64::to_bits) == other.offset.map(f64::to_bits)
    }
}
impl Eq for Location {}
impl Location {
    pub fn new(
        topology: &Topology,
        system: Id,
        anchor: [f64; 3],
        offset: [f64; 3],
    ) -> Result<Self, SpatialError> {
        if !topology.contains(system) {
            return Err(SpatialError::UnknownSystem);
        }
        Ok(Self {
            system,
            anchor: normalized(anchor, ANCHOR_LIMIT)?,
            offset: normalized(offset, OFFSET_LIMIT)?,
        })
    }
    pub fn system(self) -> Id {
        self.system
    }
    pub fn anchor(self) -> [f64; 3] {
        self.anchor
    }
    pub fn offset(self) -> [f64; 3] {
        self.offset
    }
    pub fn relative_to(self, reference: Self) -> Result<[f64; 3], SpatialError> {
        if self.system != reference.system {
            return Err(SpatialError::DifferentSystem);
        }
        normalized(
            std::array::from_fn(|i| {
                (self.anchor[i] - reference.anchor[i]) + (self.offset[i] - reference.offset[i])
            }),
            f64::MAX,
        )
    }
    pub fn translated(self, topology: &Topology, delta: [f64; 3]) -> Result<Self, SpatialError> {
        Self::new(
            topology,
            self.system,
            self.anchor,
            std::array::from_fn(|i| self.offset[i] + delta[i]),
        )
    }
    pub fn reanchored(self, topology: &Topology, anchor: [f64; 3]) -> Result<Self, SpatialError> {
        let anchor = normalized(anchor, ANCHOR_LIMIT)?;
        let shift: [f64; 3] = std::array::from_fn(|i| self.anchor[i] - anchor[i]);
        if shift
            .iter()
            .any(|x| x.abs() > OFFSET_LIMIT || x.fract() != 0.0)
        {
            return Err(SpatialError::InvalidAnchorShift);
        }
        Self::new(
            topology,
            self.system,
            anchor,
            std::array::from_fn(|i| shift[i] + self.offset[i]),
        )
    }
    pub fn project(self, camera: Self) -> Result<[f32; 3], SpatialError> {
        Ok(normalized(self.relative_to(camera)?, PROJECTION_LIMIT)?.map(|x| x as f32))
    }
}
