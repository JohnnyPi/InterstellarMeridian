//! Typed in-memory committed snapshots (D9 §8). No disk encoding or ECS handles.
use std::collections::BTreeMap;
use std::fmt::Debug;

use crate::{
    content::{Catalog, DefinitionId},
    identity::{Id, Record},
    randomness::{SeedConfig, StreamKey},
    simulation::{Command, Observation},
    spatial::{Location, Topology},
};

pub const SNAPSHOT_SCHEMA_VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    Unavailable,
    PendingIntents,
    NotPaused,
    Incompatible(&'static str),
    Invalid { field: &'static str, detail: String },
}

pub(crate) fn invalid(field: &'static str, detail: impl Into<String>) -> SnapshotError {
    SnapshotError::Invalid {
        field,
        detail: detail.into(),
    }
}

/// Detect duplicates before constructing any canonical index.
pub(crate) fn unique<K: Ord + Debug, V>(
    field: &'static str,
    entries: impl IntoIterator<Item = (K, V)>,
) -> Result<BTreeMap<K, V>, SnapshotError> {
    use std::collections::btree_map::Entry;
    let mut result = BTreeMap::new();
    for (key, value) in entries {
        match result.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(value);
            }
            Entry::Occupied(entry) => {
                return Err(invalid(field, format!("duplicate key {:?}", entry.key())));
            }
        }
    }
    Ok(result)
}

/// The synthetic record remains the only material copy. This discriminator
/// controls which representation may propose a write to that record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Representation {
    Remote,
    Active,
}

/// An expected authority generation, not an ECS entity or independently
/// writable capability. Every use is revalidated at the admitted tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Writer {
    pub id: Id,
    pub detail: Representation,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub location: Location,
    pub detail: Representation,
    pub generation: u64,
}

impl Placement {
    pub fn writer(self, id: Id) -> Writer {
        Writer {
            id,
            detail: self.detail,
            generation: self.generation,
        }
    }
}

/// Raw coordinate bits permit malformed restore fixtures to be tested.
/// Only validated and zero-normalized Location values enter live state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementSnapshot {
    pub id: Id,
    pub system: Id,
    pub anchor_bits: [u64; 3],
    pub offset_bits: [u64; 3],
    pub detail: Representation,
    pub generation: u64,
}

impl PlacementSnapshot {
    pub(crate) fn capture(id: Id, placement: Placement) -> Self {
        Self {
            id,
            system: placement.location.system(),
            anchor_bits: placement.location.anchor().map(f64::to_bits),
            offset_bits: placement.location.offset().map(f64::to_bits),
            detail: placement.detail,
            generation: placement.generation,
        }
    }

    pub(crate) fn validate(self, topology: &Topology) -> Result<Placement, SnapshotError> {
        if self.generation == 0 {
            return Err(invalid(
                "placements.generation",
                format!("ID {} has zero authority generation", self.id.get()),
            ));
        }
        let location = Location::new(
            topology,
            self.system,
            self.anchor_bits.map(f64::from_bits),
            self.offset_bits.map(f64::from_bits),
        )
        .map_err(|error| {
            invalid(
                "placements.location",
                format!(
                    "ID {} system {}: {error:?}",
                    self.id.get(),
                    self.system.get()
                ),
            )
        })?;
        Ok(Placement {
            location,
            detail: self.detail,
            generation: self.generation,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOwner {
    Domain(u64),
    Object(Id),
}

/// Registered stream scope versions are carried by FixtureSnapshot.seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSnapshot {
    pub key: StreamKey,
    pub owner: StreamOwner,
    pub state: u64,
}

pub(crate) fn stream_owner(key: StreamKey) -> Option<StreamOwner> {
    match (key.domain, key.context) {
        (2 | 3, 0) => Some(StreamOwner::Domain(key.domain)),
        (2, context) => Id::new(context).map(StreamOwner::Object),
        _ => None,
    }
}

/// All admitted pending effects share one sequence allocator and Scheduled phase.
/// Unsupported operation kinds are unrepresentable in the typed v1 contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    Transfer(Command),
    Increment { id: Id, amount: u64 },
}

impl PendingKind {
    pub(crate) fn target(self) -> Option<Id> {
        match self {
            Self::Transfer(_) => None,
            Self::Increment { id, .. } => Some(id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingOperation {
    pub tick: u64,
    pub sequence: u64,
    pub kind: PendingKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureSnapshot {
    pub seed: SeedConfig,
    pub tokens: Vec<(u64, u64)>,
    pub streams: Vec<StreamSnapshot>,
    pub high_water: u64,
    pub records: Vec<Record>,
    pub catalog: Catalog,
    pub bindings: Vec<(Id, DefinitionId)>,
    pub systems: Vec<Id>,
    pub links: Vec<(Id, Id)>,
    pub placements: Vec<PlacementSnapshot>,
    pub attempts: u64,
    pub successes: u64,
    pub value: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub schema_version: u64,
    pub content_schema_version: u64,
    pub quantum_ns: u128,
    pub tick: u64,
    pub counter: u64,
    pub material: Observation,
    pub fixture: FixtureSnapshot,
    pub scheduled_high_water: u64,
    pub pending: Vec<PendingOperation>,
}

impl Snapshot {
    /// Normalize ordering and coordinate zero only after structural validation.
    /// Restoration must reproduce this projection exactly, including RNG bits,
    /// allocator history and every pending effect.
    pub(crate) fn canonicalized(&self) -> Self {
        let mut snapshot = self.clone();
        let fixture = &mut snapshot.fixture;
        fixture.tokens.sort_by_key(|(key, _)| *key);
        fixture.streams.sort_by_key(|stream| stream.key);
        fixture.records.sort_by_key(|record| record.id);
        fixture.bindings.sort_by_key(|(id, _)| *id);
        fixture.systems.sort();
        fixture.links.sort();
        fixture.placements.sort_by_key(|placement| placement.id);
        for placement in &mut fixture.placements {
            for bits in placement
                .anchor_bits
                .iter_mut()
                .chain(placement.offset_bits.iter_mut())
            {
                if f64::from_bits(*bits) == 0.0 {
                    *bits = 0;
                }
            }
        }
        snapshot.pending.sort_by_key(|op| (op.tick, op.sequence));
        snapshot
    }
}
