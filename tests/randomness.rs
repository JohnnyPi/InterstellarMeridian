use interstellar_meridian::application::{BootError, Runtime, RuntimeConfig};
use interstellar_meridian::fixture::FixtureCommand;
use interstellar_meridian::randomness::{SeedConfig, Stream, StreamKey, generation_tokens};
use interstellar_meridian::simulation::{Intent, Work};

fn key(domain: u64, context: u64) -> StreamKey {
    StreamKey { domain, context }
}
fn queue(runtime: &mut Runtime, command: FixtureCommand) {
    runtime
        .submit_batch(&[Intent {
            sequence: 0,
            work: Work::Fixture(command),
        }])
        .unwrap();
}
#[test]
fn f01_f14_f15_raw_vectors_continuation_and_wrap() {
    let mut stream = Stream::from_state(0);
    let expected = [
        0xe220a8397b1dcdaf,
        0x6e789e6aa1b965f4,
        0x06c45d188009454f,
        0xf88bb8a8724c81ec,
    ];
    for word in &expected[..2] {
        assert_eq!(stream.next_word(), *word);
    }
    assert_eq!(stream.state(), 0x3c6ef372fe94f82a);
    let mut restored = Stream::from_state(stream.state());
    for word in &expected[2..] {
        assert_eq!(stream.next_word(), *word);
        assert_eq!(restored.next_word(), *word);
    }
    assert_eq!(stream.state(), 0x78dde6e5fd29f054);
    let mut wrapped = Stream::from_state(u64::MAX);
    wrapped.next_word();
    assert_eq!(wrapped.state(), 0x9e3779b97f4a7c14);
}
#[test]
fn f02_f03_f04_f05_g01_g02_g03_derivation_and_isolation() {
    let config = SeedConfig::fixture();
    for (domain, context, state, word) in [
        (1, 0, 0xd96d5b15f3607cff, 0xdee0f95f4fb3c83c),
        (1, 1, 0x6f0e6b56b926705c, 0xa2634125300c15f7),
        (2, 0, 0x370aa4f810b2633f, 0x3a67b6b626cdf82a),
        (3, 0, 0x7f7006a8480d8cdb, 0xbe6f836c3f72f265),
    ] {
        let mut a = Stream::derive(config, key(domain, context)).unwrap();
        let mut b = Stream::derive(config, key(domain, context)).unwrap();
        assert_eq!(a.state(), state);
        assert_eq!(a.next_word(), word);
        assert_eq!(b.next_word(), word);
    }
    let mut a = Stream::derive(config, key(2, 0)).unwrap();
    let mut control = a;
    let mut b = Stream::derive(config, key(3, 0)).unwrap();
    let tokens = generation_tokens(config, &[0, 1]).unwrap();
    for _ in 0..20 {
        b.next_word();
    }
    assert_eq!(a.next_word(), control.next_word());
    assert_eq!(a, control);
    assert_eq!(tokens, generation_tokens(config, &[1, 0]).unwrap());
    assert_eq!(tokens[&0], 0xdee0f95f4fb3c83c);
}
#[test]
fn f06_trivial_bounds_do_not_draw() {
    let mut stream = Stream::from_state(42);
    let before = stream;
    assert!(stream.sample(0).is_err());
    assert_eq!(stream, before);
    assert_eq!(stream.sample(1), Ok(0));
    assert_eq!(stream, before);
}
#[test]
fn f09_f10_g05_speculative_rejection_and_committed_failed_attempt() {
    let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
    let before = runtime.fixture_observation().unwrap();
    queue(
        &mut runtime,
        FixtureCommand::Attempt {
            domain: 2,
            bound: 10,
            reject: true,
        },
    );
    assert!(runtime.advance(1).unwrap()[0].outcomes[0].result.is_err());
    assert_eq!(runtime.fixture_observation().unwrap(), before);
    queue(
        &mut runtime,
        FixtureCommand::Attempt {
            domain: 2,
            bound: 10,
            reject: false,
        },
    );
    assert!(runtime.advance(1).unwrap()[0].outcomes[0].result.is_ok());
    let after = runtime.fixture_observation().unwrap();
    assert_ne!(after.streams[&key(2, 0)], before.streams[&key(2, 0)]);
    assert_eq!(after.streams[&key(3, 0)], before.streams[&key(3, 0)]);
    assert_eq!(after.attempts, 1);
    assert_eq!(after.successes, 0);
    assert_eq!(after.tokens, before.tokens);
    assert_ne!(after.value, before.value);
    assert_eq!(runtime.fixture_observation().unwrap(), after);
}
#[test]
fn f11_equal_explicit_and_wall_paced_fixture() {
    use std::time::Duration;
    let mut a = Runtime::new(RuntimeConfig::default()).unwrap();
    let mut b = Runtime::new(RuntimeConfig::default()).unwrap();
    let cmd = FixtureCommand::Attempt {
        domain: 2,
        bound: 10,
        reject: false,
    };
    queue(&mut a, cmd);
    queue(&mut b, cmd);
    let reports = a.advance(3).unwrap();
    b.run().unwrap();
    let mut cosmetic = Stream::from_state(123);
    for _ in 0..100 {
        cosmetic.next_word();
    }
    let mut paced = b.service_wall(Duration::from_millis(40)).unwrap();
    paced.extend(b.service_wall(Duration::from_millis(260)).unwrap());
    assert_eq!(reports, paced);
    assert_eq!(a.fixture_observation(), b.fixture_observation());
}
#[test]
fn f12_g04_unsupported_versions_and_duplicate_keys_rejected() {
    let mut config = SeedConfig::fixture();
    config.rng_version = 2;
    assert!(matches!(
        Runtime::new_seeded(RuntimeConfig::default(), config, vec![]),
        Err(BootError::InvalidSeed)
    ));
    config = SeedConfig::fixture();
    config.recipe_version = 2;
    assert!(matches!(
        Runtime::new_seeded(RuntimeConfig::default(), config, vec![]),
        Err(BootError::InvalidSeed)
    ));
    assert!(generation_tokens(SeedConfig::fixture(), &[0, 0]).is_err());
}
