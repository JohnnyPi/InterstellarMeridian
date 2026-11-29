//! D4 §9 world-local fixture identity registry; no ECS handle is durable.
use bevy::prelude::{Component, Entity, World};
use std::{collections::BTreeMap, num::NonZeroU64};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(NonZeroU64);
impl Id {
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Object,
    System,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    pub id: Id,
    pub kind: Kind,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draft {
    pub kind: Kind,
    pub value: u64,
    pub required: Option<Reference>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub id: Id,
    pub facts: Draft,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityError {
    EmptyBatch,
    Exhausted,
    Duplicate,
    AboveHighWater,
    Unresolved,
    WrongKind,
    RequiredReference,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    high_water: u64,
    live: BTreeMap<Id, Record>,
}
impl Registry {
    pub fn high_water(&self) -> u64 {
        self.high_water
    }
    pub fn get(&self, id: Id) -> Option<&Record> {
        self.live.get(&id)
    }
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.live.values()
    }
    pub fn from_records(high_water: u64, records: &[Record]) -> Result<Self, IdentityError> {
        let mut candidate = Self {
            high_water,
            live: BTreeMap::new(),
        };
        for &record in records {
            if record.id.get() > high_water {
                return Err(IdentityError::AboveHighWater);
            }
            if candidate.live.insert(record.id, record).is_some() {
                return Err(IdentityError::Duplicate);
            }
        }
        candidate.validate()?;
        Ok(candidate)
    }
    fn validate(&self) -> Result<(), IdentityError> {
        for record in self.live.values() {
            if let Some(reference) = record.facts.required {
                let target = self.get(reference.id).ok_or(IdentityError::Unresolved)?;
                if target.facts.kind != reference.kind {
                    return Err(IdentityError::WrongKind);
                }
            }
        }
        Ok(())
    }
    pub fn create(&mut self, drafts: &[Draft]) -> Result<Vec<Id>, IdentityError> {
        if drafts.is_empty() {
            return Err(IdentityError::EmptyBatch);
        }
        let count = u64::try_from(drafts.len()).map_err(|_| IdentityError::Exhausted)?;
        let high = self
            .high_water
            .checked_add(count)
            .ok_or(IdentityError::Exhausted)?;
        let mut candidate = self.clone();
        let mut ids = Vec::new();
        for (raw, &facts) in (self.high_water + 1..=high).zip(drafts) {
            let id = Id::new(raw).ok_or(IdentityError::Exhausted)?;
            if candidate.live.insert(id, Record { id, facts }).is_some() {
                return Err(IdentityError::Duplicate);
            }
            ids.push(id);
        }
        candidate.high_water = high;
        candidate.validate()?;
        *self = candidate;
        Ok(ids)
    }
    pub(crate) fn set_value(&mut self, id: Id, value: u64) -> Result<(), IdentityError> {
        self.live
            .get_mut(&id)
            .ok_or(IdentityError::Unresolved)?
            .facts
            .value = value;
        Ok(())
    }
    pub fn clear_reference(&mut self, id: Id) -> Result<(), IdentityError> {
        self.live
            .get_mut(&id)
            .ok_or(IdentityError::Unresolved)?
            .facts
            .required = None;
        Ok(())
    }
    pub fn retire(&mut self, id: Id) -> Result<(), IdentityError> {
        if !self.live.contains_key(&id) {
            return Err(IdentityError::Unresolved);
        }
        if self
            .live
            .values()
            .any(|r| r.id != id && r.facts.required.is_some_and(|reference| reference.id == id))
        {
            return Err(IdentityError::RequiredReference);
        }
        self.live.remove(&id);
        Ok(())
    }
}
/// Disposable presentation binding. Resolve against the committed registry on use.
#[derive(Component)]
pub struct ViewIdentity(pub Id);
pub fn resolve_view<'a>(
    world: &World,
    registry: &'a Registry,
    entity: Entity,
    expected: Id,
) -> Option<&'a Record> {
    let view = world.get::<ViewIdentity>(entity)?;
    if view.0 != expected {
        return None;
    }
    registry.get(expected)
}
