//! Non-canonical generated facts and material random/identity transitions.
use crate::{
    content::{Catalog, DefinitionId},
    identity::{Draft, Id, Kind, Registry},
    randomness::{RandomError, SeedConfig, Stream, StreamKey, generation_tokens, material_streams},
    simulation::CommandError,
};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureCommand {
    Attempt {
        domain: u64,
        bound: u64,
        reject: bool,
    },
    Create(Draft),
    CreateDefined(DefinitionId),
    SetDefinedValue {
        id: Id,
        value: u64,
    },
    Retire(Id),
    ClearReference(Id),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureObservation {
    pub seed: SeedConfig,
    pub tokens: BTreeMap<u64, u64>,
    pub streams: BTreeMap<StreamKey, u64>,
    pub registry: Registry,
    pub catalog: Catalog,
    pub bindings: BTreeMap<Id, DefinitionId>,
    pub attempts: u64,
    pub successes: u64,
    pub value: u64,
}
pub(crate) struct Fixture {
    seed: SeedConfig,
    tokens: BTreeMap<u64, u64>,
    streams: BTreeMap<StreamKey, Stream>,
    registry: Registry,
    catalog: Catalog,
    bindings: BTreeMap<Id, DefinitionId>,
    attempts: u64,
    successes: u64,
    value: u64,
    #[cfg(test)]
    force_exhaustion: bool,
}
impl Fixture {
    pub(crate) fn new(
        seed: SeedConfig,
        catalog: Catalog,
        populate: bool,
    ) -> Result<Self, RandomError> {
        let tokens = generation_tokens(seed, &[0, 1])?;
        let streams = material_streams(
            seed,
            &[
                StreamKey {
                    domain: 2,
                    context: 0,
                },
                StreamKey {
                    domain: 3,
                    context: 0,
                },
            ],
        )?;
        let mut registry = Registry::default();
        let mut bindings = BTreeMap::new();
        if populate {
            // Preserve the T4.4 seeded regression fixture, using immutable definitions.
            let alpha = DefinitionId::parse("core:fixture.alpha").ok_or(RandomError::Exhausted)?;
            let definition = catalog.get(alpha).ok_or(RandomError::Exhausted)?;
            let ids = registry
                .create(
                    &[Draft {
                        kind: Kind::Object,
                        value: definition.initial_value,
                        required: None,
                    }; 2],
                )
                .map_err(|_| RandomError::Exhausted)?;
            bindings.extend(ids.into_iter().map(|id| (id, alpha)));
        }
        Ok(Self {
            seed,
            tokens,
            streams,
            registry,
            catalog,
            bindings,
            attempts: 0,
            successes: 0,
            value: 10,
            #[cfg(test)]
            force_exhaustion: false,
        })
    }
    pub(crate) fn observe(&self) -> FixtureObservation {
        FixtureObservation {
            seed: self.seed,
            tokens: self.tokens.clone(),
            streams: self
                .streams
                .iter()
                .map(|(&key, stream)| (key, stream.state()))
                .collect(),
            registry: self.registry.clone(),
            catalog: self.catalog.clone(),
            bindings: self.bindings.clone(),
            attempts: self.attempts,
            successes: self.successes,
            value: self.value,
        }
    }
    #[cfg(test)]
    pub(crate) fn exhaust_next_attempt_for_test(&mut self) {
        self.force_exhaustion = true;
    }
    pub(crate) fn apply(&mut self, command: FixtureCommand) -> Result<(), CommandError> {
        match command {
            FixtureCommand::Attempt {
                domain,
                bound,
                reject,
            } => {
                let key = StreamKey { domain, context: 0 };
                let stream = self
                    .streams
                    .get_mut(&key)
                    .ok_or(CommandError::InvalidFixture)?;
                let mut candidate = *stream;
                #[cfg(test)]
                let sampled = if self.force_exhaustion {
                    crate::randomness::sample_with(bound, || 0)
                } else {
                    candidate.sample(bound)
                };
                #[cfg(not(test))]
                let sampled = candidate.sample(bound);
                let value = sampled.map_err(|err| {
                    if err == RandomError::Exhausted {
                        CommandError::IntegrityFailure
                    } else {
                        CommandError::InvalidFixture
                    }
                })?;
                if reject {
                    return Err(CommandError::InvalidFixture);
                }
                let attempts = self
                    .attempts
                    .checked_add(1)
                    .ok_or(CommandError::IntegrityFailure)?;
                let successes = self
                    .successes
                    .checked_add(if value == 0 { 1 } else { 0 })
                    .ok_or(CommandError::IntegrityFailure)?;
                let next = self
                    .value
                    .checked_add(1)
                    .ok_or(CommandError::IntegrityFailure)?;
                *stream = candidate;
                self.attempts = attempts;
                self.successes = successes;
                self.value = next;
                Ok(())
            }
            FixtureCommand::Create(draft) => self
                .registry
                .create(&[draft])
                .map(|_| ())
                .map_err(|_| CommandError::InvalidFixture),
            FixtureCommand::CreateDefined(definition_id) => {
                let definition = self
                    .catalog
                    .get(definition_id)
                    .ok_or(CommandError::InvalidFixture)?;
                let ids = self
                    .registry
                    .create(&[Draft {
                        kind: Kind::Object,
                        value: definition.initial_value,
                        required: None,
                    }])
                    .map_err(|_| CommandError::InvalidFixture)?;
                if self.bindings.insert(ids[0], definition_id).is_some() {
                    return Err(CommandError::IntegrityFailure);
                }
                Ok(())
            }
            FixtureCommand::SetDefinedValue { id, value } => {
                if value > 100 || !self.bindings.contains_key(&id) {
                    return Err(CommandError::InvalidFixture);
                }
                self.registry
                    .set_value(id, value)
                    .map_err(|_| CommandError::IntegrityFailure)
            }
            FixtureCommand::Retire(id) => {
                self.registry
                    .retire(id)
                    .map_err(|_| CommandError::InvalidFixture)?;
                self.bindings.remove(&id);
                Ok(())
            }
            FixtureCommand::ClearReference(id) => self
                .registry
                .clear_reference(id)
                .map_err(|_| CommandError::InvalidFixture),
        }
    }
}
