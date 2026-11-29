//! Strict, immutable session definitions (D9 §§1–6). No material IDs or RNG on decode.
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::File,
    io::Read,
    marker::PhantomData,
    path::Path,
};

pub const MAX_BYTES: usize = 64 * 1024;
pub const MAX_DEFINITIONS: usize = 256;
pub const MAX_ID_BYTES: usize = 128;
pub const MAX_NAME_BYTES: usize = 256;

/// Copyable, exact ASCII key. Zero padding is not part of the logical identifier.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefinitionId([u8; MAX_ID_BYTES]);
impl DefinitionId {
    pub fn parse(value: &str) -> Option<Self> {
        if value.len() > MAX_ID_BYTES {
            return None;
        }
        let name = value.strip_prefix("core:fixture.")?;
        if !name.split('.').all(valid_segment) {
            return None;
        }
        let mut bytes = [0; MAX_ID_BYTES];
        bytes[..value.len()].copy_from_slice(value.as_bytes());
        Some(Self(bytes))
    }
    pub fn as_str(&self) -> &str {
        let len = self.0.iter().position(|&b| b == 0).unwrap_or(MAX_ID_BYTES);
        std::str::from_utf8(&self.0[..len]).expect("validated ASCII ID")
    }
}
fn valid_segment(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
impl fmt::Debug for DefinitionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentErrorKind {
    Io,
    Limit,
    Decode,
    Version,
    Field,
    Duplicate,
    Reference,
    Cycle,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentError {
    pub kind: ContentErrorKind,
    pub source: String,
    pub record: Option<usize>,
    pub field: Option<&'static str>,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub message: String,
}
impl ContentError {
    fn new(
        source: &str,
        kind: ContentErrorKind,
        record: Option<usize>,
        field: Option<&'static str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            source: source.into(),
            record,
            field,
            line: None,
            column: None,
            message: message.into(),
        }
    }
}
impl fmt::Display for ContentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {:?}", self.source, self.kind)?;
        if let Some(i) = self.record {
            write!(f, " record {i}")?;
        }
        if let Some(field) = self.field {
            write!(f, " field {field}")?;
        }
        if let (Some(line), Some(column)) = (self.line, self.column) {
            write!(f, " at {line}:{column}")?;
        }
        write!(f, ": {}", self.message)
    }
}
impl std::error::Error for ContentError {}

// Serde struct derives can accept positional sequences; this wrapper admits maps only.
struct MapOnly<T>(T);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for MapOnly<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct MapVisitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for MapVisitor<T> {
            type Value = MapOnly<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(MapOnly)
            }
        }
        d.deserialize_map(MapVisitor(PhantomData))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    schema_version: u64,
    #[serde(rename = "definitions")]
    _definitions: IgnoredAny,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema_version: u64,
    #[serde(deserialize_with = "definitions_list")]
    definitions: Vec<MapOnly<RawDefinition>>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDefinition {
    #[serde(deserialize_with = "read_id")]
    id: String,
    #[serde(deserialize_with = "read_kind")]
    kind: String,
    #[serde(deserialize_with = "read_name")]
    display_name: String,
    #[serde(deserialize_with = "read_initial")]
    initial_value: u64,
    #[serde(default, deserialize_with = "present_string")]
    prerequisite: Option<String>,
}
fn read_id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map_err(|e| D::Error::custom(format!("id: {e}")))
}
fn read_kind<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map_err(|e| D::Error::custom(format!("kind: {e}")))
}
fn read_name<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map_err(|e| D::Error::custom(format!("display_name: {e}")))
}
fn read_initial<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    u64::deserialize(d).map_err(|e| D::Error::custom(format!("initial_value: {e}")))
}
fn present_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d)
        .map(Some)
        .map_err(|e| D::Error::custom(format!("prerequisite: {e}")))
}
fn definitions_list<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<MapOnly<RawDefinition>>, D::Error> {
    struct DefinitionsVisitor;
    impl<'de> Visitor<'de> for DefinitionsVisitor {
        type Value = Vec<MapOnly<RawDefinition>>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an array of definition objects")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut records = Vec::new();
            while let Some(record) = seq
                .next_element()
                .map_err(|e| A::Error::custom(format!("definitions[{}]: {e}", records.len())))?
            {
                records.push(record);
            }
            Ok(records)
        }
    }
    d.deserialize_seq(DefinitionsVisitor)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub id: DefinitionId,
    pub display_name: String,
    pub initial_value: u64,
    pub prerequisite: Option<DefinitionId>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    definitions: BTreeMap<DefinitionId, Definition>,
}
impl Catalog {
    pub const fn schema_version(&self) -> u64 {
        1
    }
    pub fn get(&self, id: DefinitionId) -> Option<&Definition> {
        self.definitions.get(&id)
    }
    pub fn definitions(&self) -> impl Iterator<Item = &Definition> {
        self.definitions.values()
    }
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ContentError> {
        let path = path.as_ref();
        let source = path.display().to_string();
        let io_error = |e: std::io::Error| {
            ContentError::new(&source, ContentErrorKind::Io, None, None, e.to_string())
        };
        let file = File::open(path).map_err(io_error)?;
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        Self::decode(&source, &bytes)
    }
    pub fn decode(source: &str, bytes: &[u8]) -> Result<Self, ContentError> {
        use ContentErrorKind::*;
        let error = |kind, record, field, message: String| {
            ContentError::new(source, kind, record, field, message)
        };
        if bytes.len() > MAX_BYTES {
            return Err(error(Limit, None, None, "file exceeds 64 KiB".into()));
        }
        let decode_error = |e: serde_json::Error| {
            let mut err = error(Decode, None, None, e.to_string());
            err.line = Some(e.line());
            err.column = Some(e.column());
            err
        };
        let MapOnly(header): MapOnly<Header> =
            serde_json::from_slice(bytes).map_err(decode_error)?;
        if header.schema_version != 1 {
            return Err(error(
                Version,
                None,
                Some("schema_version"),
                format!("received {}, supported 1", header.schema_version),
            ));
        }
        let MapOnly(envelope): MapOnly<Envelope> =
            serde_json::from_slice(bytes).map_err(decode_error)?;
        debug_assert_eq!(envelope.schema_version, 1);
        if envelope.definitions.len() > MAX_DEFINITIONS {
            return Err(error(
                Limit,
                None,
                Some("definitions"),
                "more than 256 definitions".into(),
            ));
        }
        let mut raw: Vec<_> = envelope
            .definitions
            .into_iter()
            .map(|MapOnly(d)| d)
            .enumerate()
            .collect();
        raw.sort_by(|(ai, a), (bi, b)| a.id.cmp(&b.id).then(ai.cmp(bi)));
        let mut definitions = BTreeMap::new();
        let mut origins = BTreeMap::new();
        for (index, r) in raw {
            let field = |name, reason: String| {
                error(
                    Field,
                    Some(index),
                    Some(name),
                    format!("{}: {reason}", r.id),
                )
            };
            let id = DefinitionId::parse(&r.id).ok_or_else(|| {
                field(
                    "id",
                    "expected core:fixture.<name> ASCII ID, at most 128 bytes".into(),
                )
            })?;
            if r.kind != "fixture" {
                return Err(field("kind", "expected fixture".into()));
            }
            if r.display_name.trim().is_empty() || r.display_name.len() > MAX_NAME_BYTES {
                return Err(field(
                    "display_name",
                    "must be nonblank and at most 256 UTF-8 bytes".into(),
                ));
            }
            if r.initial_value > 100 {
                return Err(field("initial_value", "expected 0–100".into()));
            }
            let prerequisite = r
                .prerequisite
                .as_deref()
                .map(|p| {
                    DefinitionId::parse(p)
                        .ok_or_else(|| field("prerequisite", format!("invalid fixture ID {p}")))
                })
                .transpose()?;
            if let Some(previous) = origins.insert(id, index) {
                return Err(error(
                    Duplicate,
                    Some(index),
                    Some("id"),
                    format!("{} occurs at records {previous} and {index}", id.as_str()),
                ));
            }
            definitions.insert(
                id,
                Definition {
                    id,
                    display_name: r.display_name,
                    initial_value: r.initial_value,
                    prerequisite,
                },
            );
        }
        for (id, d) in &definitions {
            if let Some(target) = d.prerequisite
                && !definitions.contains_key(&target)
            {
                return Err(error(
                    Reference,
                    Some(origins[id]),
                    Some("prerequisite"),
                    format!(
                        "{} references missing fixture {}",
                        id.as_str(),
                        target.as_str()
                    ),
                ));
            }
        }
        for &start in definitions.keys() {
            let mut seen = BTreeSet::new();
            let mut next = Some(start);
            while let Some(id) = next {
                if !seen.insert(id) {
                    return Err(error(
                        Cycle,
                        Some(origins[&id]),
                        Some("prerequisite"),
                        format!(
                            "cycle from {} repeats {} via {seen:?}",
                            start.as_str(),
                            id.as_str()
                        ),
                    ));
                }
                next = definitions[&id].prerequisite;
            }
        }
        Ok(Self { definitions })
    }
}
