//! Non-canonical generated facts and material random/identity transitions.
use crate::{
    content::{Catalog, DefinitionId},
    identity::{Draft, Id, Kind, Registry},
    randomness::{RandomError, SeedConfig, Stream, StreamKey, generation_tokens, material_streams},
    simulation::{Command, CommandError},
    snapshot::{
        FixtureSnapshot, PendingKind, Placement, PlacementSnapshot, Representation, SnapshotError,
        StreamSnapshot, Writer, invalid, stream_owner, unique,
    },
    spatial::{Location, Topology},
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
    /// Prepare a representation switch without changing canonical coordinates.
    Handoff {
        writer: Writer,
        target: Representation,
        location: Location,
    },
    /// Authorized scalar write with one raw draw from the object's registered stream.
    UpdatePlaced {
        writer: Writer,
        value: u64,
    },
    /// Create a definition-bound object at a validated location; optionally consume
    /// one word from a currently authorized existing object stream.
    CreatePlaced {
        definition: DefinitionId,
        location: Location,
        draw_from: Option<Writer>,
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
    pub topology: Topology,
    pub placements: BTreeMap<Id, Placement>,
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
    topology: Topology,
    placements: BTreeMap<Id, Placement>,
    attempts: u64,
    successes: u64,
    value: u64,
    #[cfg(test)]
    force_exhaustion: bool,
    #[cfg(test)]
    fail_after_handoff: bool,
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
            topology: Topology::new(&[], &[]).map_err(|_| RandomError::Exhausted)?,
            placements: BTreeMap::new(),
            attempts: 0,
            successes: 0,
            value: 10,
            #[cfg(test)]
            force_exhaustion: false,
            #[cfg(test)]
            fail_after_handoff: false,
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
            topology: self.topology.clone(),
            placements: self.placements.clone(),
            attempts: self.attempts,
            successes: self.successes,
            value: self.value,
        }
    }
    /// Validate the relationships that cross identity, content, spatial state
    /// and randomness. Registry methods separately maintain required references.
    pub(crate) fn validate(&self) -> Result<(), SnapshotError> {
        self.seed
            .validate()
            .map_err(|_| SnapshotError::Incompatible("seed versions"))?;
        if !self.tokens.keys().copied().eq([0, 1]) {
            return Err(invalid("tokens", "expected generation contexts 0 and 1"));
        }
        if self.successes > self.attempts || 10u64.checked_add(self.attempts) != Some(self.value) {
            return Err(invalid(
                "fixture counters",
                "inconsistent attempt, success or value totals",
            ));
        }
        let systems = self
            .registry
            .records()
            .filter_map(|record| (record.facts.kind == Kind::System).then_some(record.id));
        if !self.topology.systems().eq(systems) {
            return Err(invalid(
                "systems",
                "topology and live system registry disagree",
            ));
        }
        for (&id, &definition) in &self.bindings {
            let record = self.registry.get(id).ok_or_else(|| {
                invalid("bindings.id", format!("missing live object {}", id.get()))
            })?;
            if record.facts.kind != Kind::Object || record.facts.value > 100 {
                return Err(invalid(
                    "bindings.value",
                    format!("invalid bound object {}", id.get()),
                ));
            }
            if self.catalog.get(definition).is_none() {
                return Err(invalid(
                    "bindings.definition",
                    format!(
                        "object {} references missing definition {}",
                        id.get(),
                        definition.as_str()
                    ),
                ));
            }
        }
        for (&id, &placement) in &self.placements {
            if !self.bindings.contains_key(&id) {
                return Err(invalid(
                    "placements.id",
                    format!("object {} has no live definition binding", id.get()),
                ));
            }
            // Reuse the exact numerical admission rules on the authoritative topology.
            let restored = PlacementSnapshot::capture(id, placement).validate(&self.topology)?;
            if restored != placement {
                return Err(invalid(
                    "placements.location",
                    format!("noncanonical object {}", id.get()),
                ));
            }
        }
        // The old RNG fixture retains its two domain streams. Every placed
        // object has exactly one additional domain-2 stream with context = ID.
        let expected: std::collections::BTreeSet<_> = [
            StreamKey {
                domain: 2,
                context: 0,
            },
            StreamKey {
                domain: 3,
                context: 0,
            },
        ]
        .into_iter()
        .chain(self.placements.keys().map(|id| StreamKey {
            domain: 2,
            context: id.get(),
        }))
        .collect();
        if !self.streams.keys().copied().eq(expected.iter().copied()) {
            return Err(invalid(
                "streams.keys",
                format!(
                    "expected {expected:?}, got {:?}",
                    self.streams.keys().collect::<Vec<_>>()
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn snapshot(&self) -> Result<FixtureSnapshot, SnapshotError> {
        self.validate()?;
        let streams = self
            .streams
            .iter()
            .map(|(&key, stream)| {
                Ok(StreamSnapshot {
                    key,
                    owner: stream_owner(key)
                        .ok_or_else(|| invalid("streams.owner", format!("unregistered {key:?}")))?,
                    state: stream.state(),
                })
            })
            .collect::<Result<Vec<_>, SnapshotError>>()?;
        Ok(FixtureSnapshot {
            seed: self.seed,
            tokens: self
                .tokens
                .iter()
                .map(|(&key, &value)| (key, value))
                .collect(),
            streams,
            high_water: self.registry.high_water(),
            records: self.registry.records().copied().collect(),
            catalog: self.catalog.clone(),
            bindings: self
                .bindings
                .iter()
                .map(|(&id, &definition)| (id, definition))
                .collect(),
            systems: self.topology.systems().collect(),
            links: self.topology.links().collect(),
            placements: self
                .placements
                .iter()
                .map(|(&id, &placement)| PlacementSnapshot::capture(id, placement))
                .collect(),
            attempts: self.attempts,
            successes: self.successes,
            value: self.value,
        })
    }

    /// Rebuild indexes from a candidate without boot allocation, generation or
    /// material draws. A malformed candidate never becomes a live Fixture.
    pub(crate) fn restore(
        snapshot: &FixtureSnapshot,
        catalog: &Catalog,
    ) -> Result<Self, SnapshotError> {
        snapshot
            .seed
            .validate()
            .map_err(|_| SnapshotError::Incompatible("seed versions"))?;
        if &snapshot.catalog != catalog {
            return Err(SnapshotError::Incompatible("catalog"));
        }
        let records = unique(
            "records.id",
            snapshot.records.iter().map(|record| (record.id, *record)),
        )?;
        for record in records.values() {
            if record.id.get() > snapshot.high_water {
                return Err(invalid(
                    "records.id",
                    format!(
                        "ID {} above high-water {}",
                        record.id.get(),
                        snapshot.high_water
                    ),
                ));
            }
            if let Some(reference) = record.facts.required {
                let target = records.get(&reference.id).ok_or_else(|| {
                    invalid(
                        "records.required",
                        format!(
                            "ID {} requires missing ID {}",
                            record.id.get(),
                            reference.id.get()
                        ),
                    )
                })?;
                if target.facts.kind != reference.kind {
                    return Err(invalid(
                        "records.required.kind",
                        format!(
                            "ID {} references wrong kind at {}",
                            record.id.get(),
                            reference.id.get()
                        ),
                    ));
                }
            }
        }
        let registry = Registry::from_records(snapshot.high_water, &snapshot.records)
            .map_err(|error| invalid("records", format!("{error:?}")))?;
        let topology = Topology::new(&snapshot.systems, &snapshot.links).map_err(|error| {
            invalid(
                "topology",
                format!(
                    "{error:?}; systems {:?}, links {:?}",
                    snapshot.systems, snapshot.links
                ),
            )
        })?;
        let raw_placements = unique(
            "placements.id",
            snapshot
                .placements
                .iter()
                .map(|record| (record.id, *record)),
        )?;
        let placements = raw_placements
            .into_iter()
            .map(|(id, placement)| placement.validate(&topology).map(|value| (id, value)))
            .collect::<Result<BTreeMap<_, _>, SnapshotError>>()?;
        let raw_streams = unique(
            "streams.key",
            snapshot.streams.iter().map(|stream| (stream.key, *stream)),
        )?;
        let streams = raw_streams
            .into_iter()
            .map(|(key, stream)| {
                if stream_owner(key) != Some(stream.owner) {
                    return Err(invalid(
                        "streams.owner",
                        format!("invalid owner {:?} for {key:?}", stream.owner),
                    ));
                }
                Ok((key, Stream::from_state(stream.state)))
            })
            .collect::<Result<BTreeMap<_, _>, SnapshotError>>()?;
        let candidate = Self {
            seed: snapshot.seed,
            tokens: unique("tokens.context", snapshot.tokens.iter().copied())?,
            streams,
            registry,
            catalog: catalog.clone(),
            bindings: unique("bindings.id", snapshot.bindings.iter().copied())?,
            topology,
            placements,
            attempts: snapshot.attempts,
            successes: snapshot.successes,
            value: snapshot.value,
            #[cfg(test)]
            force_exhaustion: false,
            #[cfg(test)]
            fail_after_handoff: false,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub(crate) fn validate_pending(&self, kind: PendingKind) -> Result<(), SnapshotError> {
        match kind {
            PendingKind::Transfer(
                Command::TransferToBalance(amount) | Command::TransferToReserve(amount),
            ) => {
                if amount == 0 {
                    return Err(invalid("pending.amount", "zero transfer"));
                }
            }
            PendingKind::Increment { id, amount } => {
                if !self.bindings.contains_key(&id) || self.registry.get(id).is_none() {
                    return Err(invalid(
                        "pending.target",
                        format!("missing live bound object {}", id.get()),
                    ));
                }
                if !(1..=100).contains(&amount) {
                    return Err(invalid(
                        "pending.amount",
                        format!("invalid increment {amount} for {}", id.get()),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Scheduled domain work resolves against the single current record, not a
    /// captured active/remote writer. Admission and retirement maintain its live target.
    pub(crate) fn increment(&mut self, id: Id, amount: u64) -> Result<(), CommandError> {
        self.validate_pending(PendingKind::Increment { id, amount })
            .map_err(|_| CommandError::IntegrityFailure)?;
        let record = self
            .registry
            .get(id)
            .ok_or(CommandError::IntegrityFailure)?;
        let next = record
            .facts
            .value
            .checked_add(amount)
            .filter(|value| *value <= 100)
            .ok_or(CommandError::InvalidFixture)?;
        self.registry
            .set_value(id, next)
            .map_err(|_| CommandError::IntegrityFailure)
    }

    fn writer_key(&self, writer: Writer) -> Result<StreamKey, CommandError> {
        let placement = self
            .placements
            .get(&writer.id)
            .ok_or(CommandError::InvalidFixture)?;
        if placement.writer(writer.id) != writer {
            return Err(CommandError::InvalidFixture);
        }
        let key = StreamKey {
            domain: 2,
            context: writer.id.get(),
        };
        if !self.streams.contains_key(&key) {
            return Err(CommandError::IntegrityFailure);
        }
        Ok(key)
    }

    fn handoff(
        &mut self,
        writer: Writer,
        target: Representation,
        location: Location,
    ) -> Result<(), CommandError> {
        self.writer_key(writer)?;
        let source = *self
            .placements
            .get(&writer.id)
            .ok_or(CommandError::IntegrityFailure)?;
        // Prepare: no mutation, no allocation, no RNG use; exact canonical pair.
        if source.detail == target
            || source.location != location
            || !self.topology.contains(location.system())
        {
            return Err(CommandError::InvalidFixture);
        }
        let generation = source
            .generation
            .checked_add(1)
            .ok_or(CommandError::InvalidFixture)?;
        // Commit a single authority switch. The registry's material record is
        // never copied into a second active writer.
        *self
            .placements
            .get_mut(&writer.id)
            .ok_or(CommandError::IntegrityFailure)? = Placement {
            location,
            detail: target,
            generation,
        };
        #[cfg(test)]
        if self.fail_after_handoff {
            return Err(CommandError::IntegrityFailure);
        }
        Ok(())
    }

    fn update_placed(&mut self, writer: Writer, value: u64) -> Result<Option<u64>, CommandError> {
        let key = self.writer_key(writer)?;
        if value > 100 {
            return Err(CommandError::InvalidFixture);
        }
        let mut candidate = *self
            .streams
            .get(&key)
            .ok_or(CommandError::IntegrityFailure)?;
        let raw = candidate.next_word();
        self.registry
            .set_value(writer.id, value)
            .map_err(|_| CommandError::IntegrityFailure)?;
        *self
            .streams
            .get_mut(&key)
            .ok_or(CommandError::IntegrityFailure)? = candidate;
        Ok(Some(raw))
    }

    fn create_placed(
        &mut self,
        definition: DefinitionId,
        location: Location,
        draw_from: Option<Writer>,
    ) -> Result<Option<u64>, CommandError> {
        let value = self
            .catalog
            .get(definition)
            .ok_or(CommandError::InvalidFixture)?
            .initial_value;
        let location = Location::new(
            &self.topology,
            location.system(),
            location.anchor(),
            location.offset(),
        )
        .map_err(|_| CommandError::InvalidFixture)?;
        let source = draw_from
            .map(|writer| self.writer_key(writer))
            .transpose()?;
        let mut registry = self.registry.clone();
        let ids = registry
            .create(&[Draft {
                kind: Kind::Object,
                value,
                required: None,
            }])
            .map_err(|_| CommandError::InvalidFixture)?;
        let id = ids[0];
        let key = StreamKey {
            domain: 2,
            context: id.get(),
        };
        if self.streams.contains_key(&key)
            || self.placements.contains_key(&id)
            || self.bindings.contains_key(&id)
        {
            return Err(CommandError::IntegrityFailure);
        }
        let new_stream =
            Stream::derive(self.seed, key).map_err(|_| CommandError::IntegrityFailure)?;
        let mut source_candidate = source
            .map(|key| {
                self.streams
                    .get(&key)
                    .copied()
                    .map(|stream| (key, stream))
                    .ok_or(CommandError::IntegrityFailure)
            })
            .transpose()?;
        let raw = source_candidate
            .as_mut()
            .map(|(_, stream)| stream.next_word());
        // All ordinary rejection points precede the material commit.
        self.registry = registry;
        self.bindings.insert(id, definition);
        self.placements.insert(
            id,
            Placement {
                location,
                detail: Representation::Remote,
                generation: 1,
            },
        );
        self.streams.insert(key, new_stream);
        if let Some((source_key, stream)) = source_candidate {
            *self
                .streams
                .get_mut(&source_key)
                .ok_or(CommandError::IntegrityFailure)? = stream;
        }
        Ok(raw)
    }

    fn create_draft(&mut self, draft: Draft) -> Result<(), CommandError> {
        if draft.kind != Kind::System {
            return self
                .registry
                .create(&[draft])
                .map(|_| ())
                .map_err(|_| CommandError::InvalidFixture);
        }
        let mut registry = self.registry.clone();
        let ids = registry
            .create(&[draft])
            .map_err(|_| CommandError::InvalidFixture)?;
        let mut systems: Vec<_> = self.topology.systems().collect();
        systems.push(ids[0]);
        let links: Vec<_> = self.topology.links().collect();
        let topology =
            Topology::new(&systems, &links).map_err(|_| CommandError::IntegrityFailure)?;
        self.registry = registry;
        self.topology = topology;
        Ok(())
    }

    fn retire(&mut self, id: Id) -> Result<(), CommandError> {
        let topology = if self.topology.contains(id) {
            if self.placements.values().any(|p| p.location.system() == id)
                || self.topology.links().any(|(a, b)| a == id || b == id)
            {
                return Err(CommandError::InvalidFixture);
            }
            let systems: Vec<_> = self
                .topology
                .systems()
                .filter(|system| *system != id)
                .collect();
            let links: Vec<_> = self.topology.links().collect();
            Some(Topology::new(&systems, &links).map_err(|_| CommandError::IntegrityFailure)?)
        } else {
            None
        };
        self.registry
            .retire(id)
            .map_err(|_| CommandError::InvalidFixture)?;
        self.bindings.remove(&id);
        if let Some(topology) = topology {
            self.topology = topology;
        }
        if self.placements.remove(&id).is_some() {
            let key = StreamKey {
                domain: 2,
                context: id.get(),
            };
            self.streams
                .remove(&key)
                .ok_or(CommandError::IntegrityFailure)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn fail_after_handoff_for_test(&mut self) {
        self.fail_after_handoff = true;
    }

    #[cfg(test)]
    pub(crate) fn exhaust_next_attempt_for_test(&mut self) {
        self.force_exhaustion = true;
    }
    pub(crate) fn apply(&mut self, command: FixtureCommand) -> Result<Option<u64>, CommandError> {
        match command {
            FixtureCommand::Handoff {
                writer,
                target,
                location,
            } => self.handoff(writer, target, location).map(|_| None),
            FixtureCommand::UpdatePlaced { writer, value } => self.update_placed(writer, value),
            FixtureCommand::CreatePlaced {
                definition,
                location,
                draw_from,
            } => self.create_placed(definition, location, draw_from),
            other => self.apply_legacy(other).map(|_| None),
        }
    }

    fn apply_legacy(&mut self, command: FixtureCommand) -> Result<(), CommandError> {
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
            FixtureCommand::Create(draft) => self.create_draft(draft),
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
                // A placed object must use a current authority-qualified write.
                if value > 100
                    || !self.bindings.contains_key(&id)
                    || self.placements.contains_key(&id)
                {
                    return Err(CommandError::InvalidFixture);
                }
                self.registry
                    .set_value(id, value)
                    .map_err(|_| CommandError::IntegrityFailure)
            }
            FixtureCommand::Retire(id) => self.retire(id),
            FixtureCommand::ClearReference(id) => self
                .registry
                .clear_reference(id)
                .map_err(|_| CommandError::InvalidFixture),
            FixtureCommand::Handoff { .. }
            | FixtureCommand::UpdatePlaced { .. }
            | FixtureCommand::CreatePlaced { .. } => Err(CommandError::IntegrityFailure),
        }
    }
}
