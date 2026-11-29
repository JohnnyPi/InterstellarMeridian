use interstellar_meridian::{
    application::{Runtime, RuntimeConfig},
    content::{Catalog, ContentErrorKind, DefinitionId},
    fixture::FixtureCommand,
    identity::Id,
    simulation::{Intent, Work},
};
use std::path::Path;

const VALID: &str = include_str!("fixtures/content/valid.json");
const ALPHA: &str = "core:fixture.alpha";
const BETA: &str = "core:fixture.beta";
fn id(s: &str) -> DefinitionId {
    DefinitionId::parse(s).unwrap()
}
fn decode(s: &str) -> Result<Catalog, interstellar_meridian::content::ContentError> {
    Catalog::decode("test.json", s.as_bytes())
}
fn record(id: &str, kind: &str, value: &str, extra: &str) -> String {
    format!(
        r#"{{"id":"{id}","kind":"{kind}","display_name":"Example","initial_value":{value}{extra}}}"#
    )
}
fn envelope(records: &str) -> String {
    format!(r#"{{"schema_version":1,"definitions":[{records}]}}"#)
}
fn step(
    runtime: &mut Runtime,
    command: FixtureCommand,
) -> Result<(), interstellar_meridian::simulation::CommandError> {
    runtime
        .submit_batch(&[Intent {
            sequence: 0,
            work: Work::Fixture(command),
        }])
        .unwrap();
    runtime.advance(1).unwrap()[0].outcomes[0].result
}
#[test]
fn c01_c02_c12_c17_canonical_catalog_and_forward_references() {
    let catalog = decode(VALID).unwrap();
    assert_eq!(
        catalog
            .definitions()
            .map(|d| d.id.as_str())
            .collect::<Vec<_>>(),
        [ALPHA, BETA]
    );
    assert_eq!(catalog.get(id(ALPHA)).unwrap().prerequisite, None);
    assert_eq!(catalog.get(id(BETA)).unwrap().prerequisite, Some(id(ALPHA)));
    let reversed = include_str!("fixtures/content/reversed.json");
    assert_eq!(decode(reversed).unwrap(), catalog);
    assert_eq!(catalog.schema_version(), 1);
}
#[test]
fn c03_c04_c05_version_required_and_numeric_types() {
    assert_eq!(
        decode(&VALID.replace("\"schema_version\": 1", "\"schema_version\": 2"))
            .unwrap_err()
            .kind,
        ContentErrorKind::Version
    );
    for field in ["id", "initial_value"] {
        let s = if field == "id" {
            r#"{"kind":"fixture","display_name":"A","initial_value":10}"#
        } else {
            r#"{"id":"core:fixture.alpha","kind":"fixture","display_name":"A"}"#
        };
        let err = decode(&envelope(s)).unwrap_err();
        assert!(err.message.contains(field), "{err:?}");
    }
    for value in ["\"10\"", "-1", "18446744073709551616", "10.0", "1e1"] {
        let err = decode(&envelope(&record(ALPHA, "fixture", value, ""))).unwrap_err();
        assert_eq!(err.kind, ContentErrorKind::Decode);
        assert!(err.message.contains("initial_value") && err.message.contains("definitions[0]"));
    }
}
#[test]
fn c06_c07_c09_ranges_and_ids() {
    assert_eq!(
        decode(&envelope(&record(ALPHA, "fixture", "101", "")))
            .unwrap_err()
            .kind,
        ContentErrorKind::Field
    );
    for bad in [
        "Core:fixture.alpha",
        "core:fixture.alpha ",
        "core/fixture.alpha",
        "core:fixture..alpha",
        "core:fixture.1alpha",
        "mod:fixture.alpha",
        "core:ship.alpha",
    ] {
        assert_eq!(
            decode(&envelope(&record(bad, "fixture", "10", "")))
                .unwrap_err()
                .kind,
            ContentErrorKind::Field
        );
    }
    assert!(decode(&envelope(&record(ALPHA, "ship", "10", ""))).is_err());
    assert!(decode(&VALID.replace("Alpha", "   ")).is_err());
}
#[test]
fn c08_duplicate_reports_both_origins() {
    let r = record(ALPHA, "fixture", "10", "");
    let err = decode(&envelope(&format!("{r},{r}"))).unwrap_err();
    assert_eq!(err.kind, ContentErrorKind::Duplicate);
    assert!(err.message.contains(ALPHA));
    assert!(err.message.contains("0") && err.message.contains("1"));
}
#[test]
fn c10_c11_missing_and_cyclic_prerequisites() {
    let a = record(
        ALPHA,
        "fixture",
        "10",
        r#", "prerequisite":"core:fixture.beta""#,
    );
    let b = record(
        BETA,
        "fixture",
        "20",
        r#", "prerequisite":"core:fixture.alpha""#,
    );
    let missing = decode(&envelope(&b)).unwrap_err();
    assert_eq!(missing.kind, ContentErrorKind::Reference);
    assert!(missing.message.contains(ALPHA));
    assert!(decode(&envelope(&format!("{a},{b}"))).unwrap_err().kind == ContentErrorKind::Cycle);
    let self_ref = record(
        ALPHA,
        "fixture",
        "10",
        r#", "prerequisite":"core:fixture.alpha""#,
    );
    assert_eq!(
        decode(&envelope(&self_ref)).unwrap_err().kind,
        ContentErrorKind::Cycle
    );
}
#[test]
fn c13_c20_strict_decoder_and_real_files() {
    for extra in [
        r#", "unknown":0"#,
        r#", "initial_value":10"#,
        r#", "prerequisite":null"#,
        r#", "prerequisite":"core:fixture.alpha", "prerequisite":"core:fixture.alpha""#,
    ] {
        assert_eq!(
            decode(&envelope(&record(ALPHA, "fixture", "10", extra)))
                .unwrap_err()
                .kind,
            ContentErrorKind::Decode
        );
    }
    assert!(
        decode(&VALID.replace(
            "\"schema_version\": 1",
            "\"schema_version\": 1, \"schema_version\": 1"
        ))
        .is_err()
    );
    assert!(decode(&format!("{VALID} trailing")).is_err());
    assert!(decode("[1, []]").is_err());
    assert!(
        decode(
            r#"{"schema_version":1,"definitions":[["core:fixture.alpha","fixture","Alpha",10]]}"#
        )
        .is_err()
    );
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/content");
    assert_eq!(
        Catalog::load(base.join("valid.json")).unwrap(),
        decode(VALID).unwrap()
    );
    let error = Catalog::load(base.join("malformed.json")).unwrap_err();
    assert_eq!(error.kind, ContentErrorKind::Decode);
    assert!(error.line.is_some() && error.column.is_some());
    assert!(Catalog::decode("bad utf8", &[0xff]).is_err());
}
#[test]
fn input_budgets_reject_before_activation() {
    assert_eq!(
        Catalog::decode("large", &vec![b' '; 65537])
            .unwrap_err()
            .kind,
        ContentErrorKind::Limit
    );
    let records = (0..257)
        .map(|i| record(&format!("core:fixture.a{i}"), "fixture", "0", ""))
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(
        decode(&envelope(&records)).unwrap_err().kind,
        ContentErrorKind::Limit
    );
    assert!(DefinitionId::parse(&format!("core:fixture.{}", "a".repeat(129))).is_none());
    assert!(decode(&VALID.replace("Alpha", &"é".repeat(129))).is_err());
}
#[test]
fn c14_c18_invalid_candidate_never_replaces_live_session() {
    let runtime = Runtime::new(RuntimeConfig::default()).unwrap();
    let before = runtime.fixture_observation().unwrap();
    let invalid = VALID.replace("\"initial_value\": 20", "\"initial_value\": 101");
    assert!(
        Runtime::new_from_content_bytes(
            RuntimeConfig::default(),
            "invalid.json",
            invalid.as_bytes()
        )
        .is_err()
    );
    assert_eq!(runtime.fixture_observation().unwrap(), before);
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/content");
    assert!(
        interstellar_meridian::application::build_headless_from_content_file(
            RuntimeConfig::default(),
            base.join("malformed.json")
        )
        .is_err()
    );
    assert!(
        interstellar_meridian::application::build_headless_from_content_file(
            RuntimeConfig::default(),
            base.join("valid.json")
        )
        .is_ok()
    );
}
#[test]
fn c15_c16_bound_instances_are_independent_and_rejection_is_atomic() {
    let mut runtime =
        Runtime::new_from_content_bytes(RuntimeConfig::default(), "valid.json", VALID.as_bytes())
            .unwrap();
    assert_eq!(
        runtime.fixture_observation().unwrap().registry.high_water(),
        0
    );
    for _ in 0..2 {
        step(&mut runtime, FixtureCommand::CreateDefined(id(ALPHA))).unwrap();
    }
    let one = Id::new(1).unwrap();
    let two = Id::new(2).unwrap();
    step(
        &mut runtime,
        FixtureCommand::SetDefinedValue { id: one, value: 15 },
    )
    .unwrap();
    let before = runtime.fixture_observation().unwrap();
    assert_eq!(before.registry.high_water(), 2);
    assert_eq!(before.registry.get(one).unwrap().facts.value, 15);
    assert_eq!(before.registry.get(two).unwrap().facts.value, 10);
    assert_eq!(before.bindings.get(&one), Some(&id(ALPHA)));
    assert_eq!(before.bindings.get(&two), Some(&id(ALPHA)));
    assert_eq!(before.catalog.get(id(ALPHA)).unwrap().initial_value, 10);
    assert!(
        step(
            &mut runtime,
            FixtureCommand::CreateDefined(id("core:fixture.missing"))
        )
        .is_err()
    );
    assert!(
        step(
            &mut runtime,
            FixtureCommand::SetDefinedValue {
                id: one,
                value: 101
            }
        )
        .is_err()
    );
    assert_eq!(runtime.fixture_observation().unwrap(), before);
    step(&mut runtime, FixtureCommand::Retire(one)).unwrap();
    let retired = runtime.fixture_observation().unwrap();
    assert!(!retired.bindings.contains_key(&one));
    assert_eq!(retired.registry.high_water(), 2);
}
