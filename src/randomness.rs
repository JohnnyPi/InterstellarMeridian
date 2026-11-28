//! D4 §8 SplitMix64 v1, implemented from the accepted mathematical contract.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedConfig {
    pub master_seed: u64,
    pub rng_version: u64,
    pub recipe_version: u64,
    pub material_version: u64,
}
impl SeedConfig {
    pub const fn fixture() -> Self {
        Self {
            master_seed: 42,
            rng_version: 1,
            recipe_version: 1,
            material_version: 1,
        }
    }
    pub fn validate(self) -> Result<(), RandomError> {
        if self.rng_version == 1 && self.recipe_version == 1 && self.material_version == 1 {
            Ok(())
        } else {
            Err(RandomError::UnsupportedVersion)
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StreamKey {
    pub domain: u64,
    pub context: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RandomError {
    UnsupportedVersion,
    InvalidDomain,
    DuplicateKey,
    InvalidBound,
    Exhausted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    state: u64,
}
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
impl Stream {
    pub const fn from_state(state: u64) -> Self {
        Self { state }
    }
    pub const fn state(self) -> u64 {
        self.state
    }
    pub fn derive(config: SeedConfig, key: StreamKey) -> Result<Self, RandomError> {
        config.validate()?;
        let scope = match key.domain {
            1 => config.recipe_version,
            2 | 3 => config.material_version,
            _ => return Err(RandomError::InvalidDomain),
        };
        let mut s = mix(config.master_seed ^ 0x494d524e47563100);
        for field in [config.rng_version, scope, key.domain, key.context] {
            s = mix(s ^ field);
        }
        Ok(Self::from_state(s))
    }
    pub fn next_word(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e3779b97f4a7c15);
        mix(self.state)
    }
    pub fn sample(&mut self, bound: u64) -> Result<u64, RandomError> {
        let mut candidate = *self;
        let value = sample_with(bound, || candidate.next_word())?;
        *self = candidate;
        Ok(value)
    }
}
pub(crate) fn sample_with(bound: u64, mut next: impl FnMut() -> u64) -> Result<u64, RandomError> {
    if bound == 0 {
        return Err(RandomError::InvalidBound);
    }
    if bound == 1 {
        return Ok(0);
    }
    let threshold = 0u64.wrapping_sub(bound) % bound;
    for _ in 0..128 {
        let raw = next();
        if raw >= threshold {
            return Ok(raw % bound);
        }
    }
    Err(RandomError::Exhausted)
}
pub fn generation_tokens(
    config: SeedConfig,
    contexts: &[u64],
) -> Result<BTreeMap<u64, u64>, RandomError> {
    config.validate()?;
    let mut tokens = BTreeMap::new();
    for &context in contexts {
        let token = Stream::derive(config, StreamKey { domain: 1, context })?.next_word();
        if tokens.insert(context, token).is_some() {
            return Err(RandomError::DuplicateKey);
        }
    }
    Ok(tokens)
}
pub(crate) fn material_streams(
    config: SeedConfig,
    keys: &[StreamKey],
) -> Result<BTreeMap<StreamKey, Stream>, RandomError> {
    config.validate()?;
    let mut streams = BTreeMap::new();
    for &key in keys {
        if !matches!(key.domain, 2 | 3) {
            return Err(RandomError::InvalidDomain);
        }
        if streams.insert(key, Stream::derive(config, key)?).is_some() {
            return Err(RandomError::DuplicateKey);
        }
    }
    Ok(streams)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn f07_f08_f13_sampler_vectors_and_cap() {
        let mut calls = 0;
        let mut words = [5, 16].into_iter();
        assert_eq!(
            sample_with(10, || {
                calls += 1;
                words.next().unwrap()
            }),
            Ok(6)
        );
        assert_eq!(calls, 2);
        let mut words = [0, u64::MAX].into_iter();
        assert_eq!(sample_with(u64::MAX, || words.next().unwrap()), Ok(0));
        assert_eq!(words.next(), None);
        calls = 0;
        assert_eq!(
            sample_with(10, || {
                calls += 1;
                0
            }),
            Err(RandomError::Exhausted)
        );
        assert_eq!(calls, 128);
    }
    #[test]
    fn f12_duplicate_material_stream_keys_rejected() {
        let key = StreamKey {
            domain: 2,
            context: 0,
        };
        assert_eq!(
            material_streams(SeedConfig::fixture(), &[key, key]),
            Err(RandomError::DuplicateKey)
        );
    }
}
