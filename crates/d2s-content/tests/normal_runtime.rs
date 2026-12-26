#![allow(dead_code)]
//! Always-on tests for the compiled-in `d2rust.normal-runtime/1` bundle.
//!
//! Path-includes the same source module the integration parent registers as
//! `pub mod normal_runtime;`; every manifest/manifest-type path remains the
//! canonical `d2s_content` crate type (no parallel manifest reimplementation).
//! The optional real-reference comparison runs only when the explicit
//! `D2S_REFERENCE_ROOT` (and `D2RUST_ENCOUNTER_SNAPSHOT_DIR`) opt-in is set.

#[path = "../src/normal_runtime.rs"]
mod normal_runtime;

use serde_json::{Value, json};

use d2s_content::encounter::{MONSTER_FALLEN1, MONSTER_ZOMBIE1};
use d2s_content::manifest::{CONTENT_SCHEMA, ContentManifest, Source};
use d2s_content::records::{RecordData, RecordFact};
use d2s_content::sorceress::{ManaGlobeBehavior, OpeningSkillId};
use d2s_content::{
    ClassId, ContentError, InputBytes, ReferencePin, canonical_json, parse_strict_json,
};

use normal_runtime::{
    MAX_NORMAL_RUNTIME_BYTES, NORMAL_RUNTIME_BASE_RECORD_IDS, NORMAL_RUNTIME_BASE_RECORD_TYPES,
    NORMAL_RUNTIME_FIXTURE_PATH, NORMAL_RUNTIME_MONSTER_KEYS, NORMAL_RUNTIME_OPENING_RECORD_IDS,
    NORMAL_RUNTIME_OPENING_RECORD_TYPES, NORMAL_RUNTIME_SCHEMA, NormalRuntimeError,
    ValidatedNormalContentBundle, normal_runtime_bytes, normal_runtime_bytes_sha256,
    normal_static_content,
};

const BASE_HASH: &str = "30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893";
const OPENING_HASH: &str = "f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738";
const ENCOUNTER_HASH: &str = "cba947c1c9299ca839cdf888438cd57b9ed02ecc2ad2687aea37a79bbc0d0a63";
const ENCOUNTER_RECORD_HASH: &str =
    "22a18790940df446175a46008cd9e292f8725ca59c6436f9e063f4ced18582ae";
const BASE_RECORD_HASHES: [(&str, &str); 4] = [
    (
        "run.first_hand",
        "2ed17623d7736312f91f7105c5c94baeebcd5dff88035dc2e08d2ae3cfb46302",
    ),
    (
        "run.initial_skills",
        "f330804f631e5430713c60fa7977374a05e7aa2e96b10856ce562d86ca4a1ea0",
    ),
    (
        "sorceress.base_attributes",
        "0edfb24ab2b08354377b5019cd27b71942c4870310c61030390c9a0db81f7b11",
    ),
    (
        "sorceress.starting_life",
        "f408a7f2aea4813281b1589a08dbcbad0f3561fda13e9736b131973a6fa03841",
    ),
];
const OPENING_RECORD_HASHES: [(&str, &str); 2] = [
    (
        "sorceress.initial_mana",
        "e6c699c80a98704dad593161ec97653db4155d8056401d429a63f4f202c5a7c7",
    ),
    (
        "sorceress.opening_skills",
        "68b7d0b973b28b521318ea1e61f948ed27c649f56d45111dce2df789cb85d6f1",
    ),
];
const FIXTURE_SHA256: &str = "092b99d499adf1455651a7081ed33a1de2a5d6d39af83fa30eca2aa3f895b4de";

const BASE_INPUT: &str = include_str!("../../../fixtures/content/sorceress-fresh-start.input.json");
const OPENING_INPUT: &str = include_str!("../../../fixtures/content/sorceress-opening.input.json");
const ENCOUNTER_INPUT: &str =
    include_str!("../../../fixtures/content/normal-act1-opening.input.json");
const REAL_KIT_JSON: &str =
    "{\n  \"build\": \"20261224.1\",\n  \"commit\": \"b9cdbd537\",\n  \"modules\": 473\n}\n";

fn fixture_value() -> Value {
    let text = std::str::from_utf8(normal_runtime_bytes()).expect("fixture is UTF-8");
    parse_strict_json(text).expect("fixture is strict JSON")
}

fn bundle_from_value(value: &Value) -> Result<ValidatedNormalContentBundle, NormalRuntimeError> {
    let text = serde_json::to_string(value).expect("serialize tampered bundle");
    ValidatedNormalContentBundle::from_text(&text)
}

fn expect_code(result: Result<ValidatedNormalContentBundle, NormalRuntimeError>, code: &str) {
    match result {
        Ok(_) => panic!("tampered bundle unexpectedly validated (expected {code})"),
        Err(error) => assert_eq!(error.code(), code, "unexpected error: {error}"),
    }
}

#[test]
fn static_bundle_parses_and_pins_verified_hashes() {
    let bundle = normal_static_content().expect("compiled-in bundle must validate");
    let reference = bundle.reference();
    assert_eq!(reference.product(), "D2 Survivors");
    assert_eq!(reference.build(), "20261224.1");
    assert_eq!(reference.commit(), "b9cdbd537");
    assert_eq!(reference.kit_id(), "20261224.1-b9cdbd537-2cb7169d4143");
    assert_eq!(
        reference.kit_sha256(),
        "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98"
    );
    assert_eq!(bundle.identity().reference(), reference);

    assert_eq!(bundle.identity().base().content_hash().as_str(), BASE_HASH);
    assert_eq!(
        bundle.identity().opening().content_hash().as_str(),
        OPENING_HASH
    );
    assert_eq!(
        bundle.identity().encounter().content_hash().as_str(),
        ENCOUNTER_HASH
    );
    assert_eq!(bundle.base_manifest().content_hash().as_str(), BASE_HASH);
    assert_eq!(
        bundle.opening_manifest().content_hash().as_str(),
        OPENING_HASH
    );
    assert_eq!(
        bundle.encounter_manifest().content_hash().as_str(),
        ENCOUNTER_HASH
    );

    assert_eq!(bundle.base_manifest().records().len(), 4);
    assert_eq!(bundle.base_manifest().sources().len(), 3);
    assert_eq!(bundle.opening_manifest().records().len(), 2);
    assert_eq!(bundle.opening_manifest().sources().len(), 6);
    assert_eq!(bundle.encounter_manifest().records().len(), 1);
    assert_eq!(bundle.encounter_manifest().sources().len(), 4);

    for (((declared, record), (expected_id, expected_hash)), expected_type) in bundle
        .identity()
        .base()
        .records()
        .iter()
        .zip(bundle.base_manifest().records().iter())
        .zip(BASE_RECORD_HASHES)
        .zip(NORMAL_RUNTIME_BASE_RECORD_TYPES)
    {
        assert_eq!(declared.id().as_str(), expected_id);
        assert_eq!(record.id().as_str(), expected_id);
        assert_eq!(record.record_type(), expected_type);
        assert_eq!(declared.record_type(), expected_type.as_str());
        assert_eq!(declared.record_hash().as_str(), expected_hash);
        assert_eq!(record.record_hash().as_str(), expected_hash);
    }

    let base_ids: Vec<&str> = bundle
        .base_manifest()
        .records()
        .iter()
        .map(|record| record.id().as_str())
        .collect();
    assert_eq!(
        base_ids.as_slice(),
        NORMAL_RUNTIME_BASE_RECORD_IDS.as_slice()
    );
    for (record, (_, expected_hash)) in bundle
        .base_manifest()
        .records()
        .iter()
        .zip(BASE_RECORD_HASHES)
    {
        assert_eq!(record.record_hash().as_str(), expected_hash);
    }
    let opening_ids: Vec<&str> = bundle
        .opening_manifest()
        .records()
        .iter()
        .map(|record| record.id().as_str())
        .collect();
    assert_eq!(
        opening_ids.as_slice(),
        NORMAL_RUNTIME_OPENING_RECORD_IDS.as_slice()
    );
    for ((record, (_, expected_hash)), expected_type) in bundle
        .opening_manifest()
        .records()
        .iter()
        .zip(OPENING_RECORD_HASHES)
        .zip(NORMAL_RUNTIME_OPENING_RECORD_TYPES)
    {
        assert_eq!(record.record_hash().as_str(), expected_hash);
        assert_eq!(record.record_type(), expected_type);
    }
    assert_eq!(
        bundle.encounter_record().record_hash().as_str(),
        ENCOUNTER_RECORD_HASH
    );
    assert_eq!(
        bundle.identity().encounter().records()[0]
            .record_hash()
            .as_str(),
        ENCOUNTER_RECORD_HASH
    );
    assert_eq!(bundle.identity().encounter().scope(), "normal_act1_level1");
    assert_eq!(bundle.identity().encounter().class_id(), "sorceress");
    assert_eq!(
        bundle.identity().encounter().monster_keys(),
        NORMAL_RUNTIME_MONSTER_KEYS
    );

    // Public fixture bytes are deterministic and the explicit-byte entry
    // points resolve the same parsed bundle without filesystem or env reads.
    assert_eq!(
        NORMAL_RUNTIME_FIXTURE_PATH,
        "fixtures/content/normal-runtime/v1.json"
    );
    assert_eq!(normal_runtime_bytes_sha256(), FIXTURE_SHA256);
    assert_eq!(
        d2s_content::sha256_hex(normal_runtime_bytes()),
        FIXTURE_SHA256
    );
    assert_eq!(normal_runtime_bytes().len(), 18_592);
    let from_bytes =
        ValidatedNormalContentBundle::from_bytes(normal_runtime_bytes()).expect("from bytes");
    assert_eq!(from_bytes, bundle);
    let from_text = ValidatedNormalContentBundle::from_text(
        std::str::from_utf8(normal_runtime_bytes()).unwrap(),
    )
    .expect("from text");
    assert_eq!(from_text, bundle);
    let from_input = ValidatedNormalContentBundle::from_input_bytes(&InputBytes::from_slice(
        normal_runtime_bytes(),
    ))
    .expect("from typed InputBytes");
    assert_eq!(from_input, bundle);

    // Canonical fixture form is stable and contains no machine paths.
    let fixture_text = std::str::from_utf8(normal_runtime_bytes()).unwrap();
    let canonical = canonical_json(&fixture_value()).unwrap();
    assert_eq!(format!("{canonical}\n"), fixture_text);
    for forbidden in [
        "/Users/",
        "file://",
        "http://",
        "https://",
        "data:image",
        "base64",
        ".png",
        "<!doctype",
        "<html",
        "Library/Application Support",
    ] {
        assert!(
            !fixture_text.contains(forbidden),
            "fixture must not contain {forbidden:?}"
        );
    }
}

#[test]
fn base_and_opening_records_are_the_verified_sorceress_slice() {
    let bundle = normal_static_content().expect("bundle");
    let base = bundle.base_manifest();
    let opening = bundle.opening_manifest();
    base.require_verified().expect("base verified");
    opening.require_verified().expect("opening verified");
    assert_eq!(base.reference(), opening.reference());
    assert_eq!(opening.reference(), bundle.encounter_manifest().reference());
    assert_ne!(base.content_hash(), opening.content_hash());

    let base_record = base.record("sorceress.base_attributes").unwrap();
    assert_eq!(
        base_record.data(),
        &RecordData::ClassBaseAttributes {
            class_id: ClassId::parse("sorceress").unwrap(),
            strength: 10,
            dexterity: 25,
            vitality: 10,
            energy: 35,
        }
    );
    assert_eq!(
        base.record("sorceress.starting_life").unwrap().data(),
        &RecordData::ClassStartingLife {
            class_id: ClassId::parse("sorceress").unwrap(),
            max_life: 80,
        }
    );
    assert_eq!(
        base.record("run.first_hand").unwrap().data(),
        &RecordData::RunFirstHand {
            hand_size: 3,
            one_per_tree: true,
            tree_count: 3,
        }
    );
    assert_eq!(
        base.record("run.initial_skills").unwrap().data(),
        &RecordData::RunInitialSkills {
            learned_skill_count: 0,
        }
    );

    let content = bundle.sorceress_opening().expect("typed opening content");
    let mana = content.mana();
    assert_eq!(mana.class_id().as_str(), "sorceress");
    assert_eq!(mana.mana_at_level_1(), 35);
    assert_eq!(mana.mana_per_level(), 2);
    assert_eq!(mana.mana_per_energy_past_start(), 2);
    assert_eq!(mana.starting_energy(), 35);
    assert_eq!(mana.regular_cast_mana_cost(), 0);
    assert_eq!(mana.globe_behavior(), ManaGlobeBehavior::StaysFull);

    let opening_skills = content.opening_skills();
    assert_eq!(opening_skills.class_id().as_str(), "sorceress");
    assert_eq!(opening_skills.target_range_units(), 450);
    assert!(opening_skills.cast_requires_target());

    let fire = content.fire_bolt();
    assert_eq!(fire.skill(), OpeningSkillId::FireBolt);
    assert_eq!(fire.name(), "Fire Bolt");
    assert_eq!(fire.damage_per_projectile_at_level_1(), 21);
    assert_eq!(fire.projectile_count_at_level_1(), 1);
    assert_eq!(fire.pierce_count(), 0);
    assert_eq!(fire.speed_units_per_second(), 420);
    assert_eq!(fire.recharge_seconds().decimal(), "0.85");
    assert_eq!(fire.lifetime_seconds().decimal(), "1.4");
    assert!(fire.chill_seconds().is_none());

    let charged = content.charged_bolt();
    assert_eq!(charged.skill(), OpeningSkillId::ChargedBolt);
    assert_eq!(charged.name(), "Charged Bolt");
    assert_eq!(charged.damage_per_projectile_at_level_1(), 11);
    assert_eq!(charged.projectile_count_at_level_1(), 5);
    assert_eq!(charged.pierce_count(), 0);
    assert_eq!(charged.speed_units_per_second(), 252);
    assert_eq!(charged.recharge_seconds().decimal(), "1.36");
    assert_eq!(charged.lifetime_seconds().decimal(), "2.744");
    assert!(charged.chill_seconds().is_none());

    let ice = content.ice_bolt();
    assert_eq!(ice.skill(), OpeningSkillId::IceBolt);
    assert_eq!(ice.name(), "Ice Bolt");
    assert_eq!(ice.damage_per_projectile_at_level_1(), 18);
    assert_eq!(ice.projectile_count_at_level_1(), 1);
    assert_eq!(ice.pierce_count(), 1);
    assert_eq!(ice.speed_units_per_second(), 320);
    assert_eq!(ice.recharge_seconds().decimal(), "1.2");
    assert_eq!(ice.lifetime_seconds().decimal(), "1.4");
    assert_eq!(ice.chill_seconds().unwrap().decimal(), "1.2");
}

#[test]
fn encounter_manifest_carries_the_two_real_normal_rows() {
    let bundle = normal_static_content().expect("bundle");
    let encounter = bundle.encounter_manifest();
    encounter.require_verified().expect("encounter verified");
    assert_eq!(encounter.records().len(), 1);
    assert_eq!(encounter.sources().len(), 4);
    let source_roles: Vec<(&str, &str)> = encounter
        .sources()
        .iter()
        .map(|source| (source.id().as_str(), source.provenance_part()))
        .collect();
    assert_eq!(
        source_roles,
        vec![
            ("kit.descriptor", "build_pin"),
            ("snapshot.heroes", "Heroes"),
            ("snapshot.monster-catalog", "Monsters"),
            ("snapshot.timings", "Units"),
        ]
    );
    let record = bundle.encounter_record();
    assert_eq!(record.id().as_str(), "run.normal_opening_encounter");
    assert_eq!(record.record_type(), "run.normal_opening_encounter");
    assert_eq!(
        record
            .source_refs()
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        vec![
            "kit.descriptor",
            "snapshot.heroes",
            "snapshot.monster-catalog",
            "snapshot.timings"
        ]
    );

    let data = bundle.encounter_data();
    assert_eq!(data.scope, "normal_act1_level1");
    assert_eq!(data.class_id.as_str(), "sorceress");
    assert_eq!(data.kit_modules, 473);
    assert_eq!(data.hero.modes.len(), 38);
    assert_eq!(data.monsters.len(), 2);
    let keys: Vec<&str> = data
        .monsters
        .iter()
        .map(|row| row.logical_key.as_str())
        .collect();
    assert_eq!(keys, [MONSTER_FALLEN1, MONSTER_ZOMBIE1]);

    let fallen = &data.monsters[0];
    assert_eq!(fallen.ai_name, "Fallen");
    assert_eq!(fallen.hp_raw, [1, 4]);
    assert_eq!(fallen.life, 10);
    assert_eq!(fallen.radius.as_str(), "11");
    assert_eq!(fallen.size, 2);
    assert!(!fallen.stationary);
    assert_eq!(fallen.exp_raw, 18);
    assert_eq!(fallen.xp, 1);
    assert_eq!(fallen.walk_speed, 90);
    assert_eq!(fallen.chase_speed, 90);
    assert_eq!(fallen.damage_units.a1.as_str(), "4.5");
    assert_eq!(fallen.damage_units.a2.as_str(), "4.5");
    assert_eq!(fallen.raw_group, [2, 3]);
    assert_eq!(fallen.party, [2, 3]);
    assert_eq!(fallen.group, [1, 1]);
    assert_eq!(fallen.melee_chance_percent, 50);
    let fallen_a1 = fallen.timings.a1.as_ref().expect("fallen A1 timings");
    assert_eq!(fallen_a1.frames_per_direction, 10);
    assert_eq!(fallen_a1.fps.as_str(), "25");

    let zombie = &data.monsters[1];
    assert_eq!(zombie.ai_name, "Zombie");
    assert_eq!(zombie.hp_raw, [7, 12]);
    assert_eq!(zombie.life, 38);
    assert_eq!(zombie.radius.as_str(), "11");
    assert!(!zombie.stationary);
    assert_eq!(zombie.xp, 2);
    assert_eq!(zombie.walk_speed, 34);
    assert_eq!(zombie.chase_speed, 62);
    assert_eq!(zombie.damage_units.a1.as_str(), "6");
    assert_eq!(zombie.damage_units.a2.as_str(), "7.5");
    assert_eq!(zombie.poison_resist_percent, 50);
    assert_eq!(zombie.melee_chance_percent, 100);
    assert_eq!(zombie.raw_group, [1, 2]);
    assert_eq!(zombie.group, [1, 2]);
    let zombie_nu = zombie.timings.nu.as_ref().expect("zombie NU timings");
    assert_eq!(zombie_nu.frames_per_direction, 8);
    assert_eq!(zombie_nu.fps.as_str(), "7.8125");
    let zombie_a1 = zombie.timings.a1.as_ref().expect("zombie A1 timings");
    assert_eq!(zombie_a1.frames_per_direction, 16);
    assert_eq!(zombie_a1.fps.as_str(), "25");
}

#[test]
fn bundle_rejects_schema_duplicate_unknown_and_bytes_tampering() {
    // Bundle schema version tamper.
    let mut value = fixture_value();
    value["schema"] = json!("d2rust.normal-runtime/0");
    match bundle_from_value(&value) {
        Err(NormalRuntimeError::SchemaUnsupported { expected, found }) => {
            assert_eq!(expected, NORMAL_RUNTIME_SCHEMA);
            assert_eq!(found, "d2rust.normal-runtime/0");
        }
        other => panic!("expected schema rejection, got {other:?}"),
    }

    // Old embedded content manifest schema is refused by the existing parser.
    let mut value = fixture_value();
    value["manifests"]["base"]["schema"] = json!("d2rust.content/0");
    match bundle_from_value(&value) {
        Err(NormalRuntimeError::Content(ContentError::SchemaUnsupported { expected, found })) => {
            assert_eq!(expected, CONTENT_SCHEMA);
            assert_eq!(found, "d2rust.content/0");
        }
        other => panic!("expected embedded schema rejection, got {other:?}"),
    }

    // Duplicate JSON object field in the bundle text.
    let text = std::str::from_utf8(normal_runtime_bytes()).unwrap();
    let duplicated = text.replacen(
        "\"schema\":\"d2rust.normal-runtime/1\"",
        "\"schema\":\"d2rust.normal-runtime/1\",\"schema\":\"d2rust.normal-runtime/1\"",
        1,
    );
    assert_ne!(duplicated, text);
    expect_code(
        ValidatedNormalContentBundle::from_text(&duplicated),
        "DUPLICATE",
    );

    // Unknown top-level and embedded manifest fields.
    let mut value = fixture_value();
    value["extra"] = json!(true);
    expect_code(bundle_from_value(&value), "UNKNOWN_FIELD");
    let mut value = fixture_value();
    value["manifests"]["base"]["extra"] = json!(true);
    expect_code(bundle_from_value(&value), "UNKNOWN_FIELD");
    let mut value = fixture_value();
    value["identity"]["extra"] = json!(true);
    expect_code(bundle_from_value(&value), "UNKNOWN_FIELD");

    // Duplicate record id inside an embedded manifest.
    let mut value = fixture_value();
    let duplicate_record = value["manifests"]["base"]["records"][0].clone();
    value["manifests"]["base"]["records"]
        .as_array_mut()
        .unwrap()
        .push(duplicate_record);
    expect_code(bundle_from_value(&value), "DUPLICATE");

    // Bytes: oversized, NUL and invalid UTF-8 fail as typed byte errors.
    let oversized = vec![b' '; MAX_NORMAL_RUNTIME_BYTES + 1];
    match ValidatedNormalContentBundle::from_bytes(&oversized) {
        Err(NormalRuntimeError::BytesInvalid { .. }) => {}
        other => panic!("expected oversized byte rejection, got {other:?}"),
    }
    let with_nul = b"{\"schema\":\"d2rust.normal-runtime/1\"}\0";
    match ValidatedNormalContentBundle::from_bytes(with_nul) {
        Err(NormalRuntimeError::BytesInvalid { .. }) => {}
        other => panic!("expected NUL byte rejection, got {other:?}"),
    }
    match ValidatedNormalContentBundle::from_bytes(&[0xff, 0xfe, 0xfd]) {
        Err(NormalRuntimeError::BytesInvalid { .. }) => {}
        other => panic!("expected UTF-8 rejection, got {other:?}"),
    }

    // Build pin and identity tampering fail as typed build/hash errors.
    let mut value = fixture_value();
    value["identity"]["reference"]["build"] = json!("20261225.1");
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_BUILD_PIN_MISMATCH",
    );
    let mut value = fixture_value();
    value["identity"]["reference"]["kit_sha256"] = json!("0".repeat(64));
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_BUILD_PIN_MISMATCH",
    );
    let mut value = fixture_value();
    value["manifests"]["base"]["reference"]["build"] = json!("20261225.1");
    expect_code(bundle_from_value(&value), "PROVENANCE_MISMATCH");
    let mut value = fixture_value();
    value["manifests"]["base"]["records"][0]["record_hash"] = json!("0".repeat(64));
    expect_code(bundle_from_value(&value), "RECORD_HASH_MISMATCH");

    let mut value = fixture_value();
    value["identity"]["parts"]["base"]["content_hash"] = json!(OPENING_HASH);
    match bundle_from_value(&value) {
        Err(NormalRuntimeError::HashMismatch { part, field, .. }) => {
            assert_eq!(part, "base");
            assert_eq!(field, "content_hash");
        }
        other => panic!("expected content hash mismatch, got {other:?}"),
    }
    let mut value = fixture_value();
    value["identity"]["parts"]["opening"]["records"][1]["record_hash"] = json!("0".repeat(64));
    match bundle_from_value(&value) {
        Err(NormalRuntimeError::HashMismatch { part, field, .. }) => {
            assert_eq!(part, "opening");
            assert_eq!(field, "record_hash[sorceress.opening_skills]");
        }
        other => panic!("expected record hash mismatch, got {other:?}"),
    }
    let mut value = fixture_value();
    value["identity"]["parts"]["base"]["record_count"] = json!(3);
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_IDENTITY_MISMATCH",
    );

    // Wrong identity qualifier/actor declarations.
    let mut value = fixture_value();
    value["identity"]["parts"]["encounter"]["monster_keys"] = json!(["fallen1"]);
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_SLICE_UNSUPPORTED",
    );
    let mut value = fixture_value();
    value["identity"]["parts"]["encounter"]["scope"] = json!("normal_act2");
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_SLICE_UNSUPPORTED",
    );
    let mut value = fixture_value();
    value["identity"]["parts"]["encounter"]["class_id"] = json!("barbarian");
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_SLICE_UNSUPPORTED",
    );

    // Foreign source provenance part in the encounter manifest.
    let mut value = fixture_value();
    let sources = value["manifests"]["encounter"]["sources"]
        .as_array_mut()
        .unwrap();
    let catalog = sources
        .iter_mut()
        .find(|source| source["id"] == "snapshot.monster-catalog")
        .expect("catalog source");
    catalog["provenance_part"] = json!("Units");
    expect_code(bundle_from_value(&value), "ENCOUNTER_SOURCE_ROLE_INVALID");

    // Wrong encounter class qualifier inside the manifest data.
    let mut value = fixture_value();
    value["manifests"]["encounter"]["records"][0]["data"]["class_id"] = json!("barbarian");
    expect_code(bundle_from_value(&value), "ENCOUNTER_CLASS_UNSUPPORTED");
}

fn rebuilt_sources(manifests: &[&ContentManifest]) -> Vec<Source> {
    let mut by_id = std::collections::BTreeMap::new();
    for source in manifests
        .iter()
        .flat_map(|manifest| manifest.sources().iter())
    {
        by_id.entry(source.id().clone()).or_insert_with(|| {
            Source::new(
                source.id().clone(),
                source.kind(),
                source.uri().clone(),
                source.sha256().clone(),
                source.bytes(),
                source.build().clone(),
            )
            .expect("valid source")
        });
    }
    by_id.into_values().collect()
}

fn rebuilt_facts(manifest: &ContentManifest) -> Vec<RecordFact> {
    manifest
        .records()
        .iter()
        .map(|record| {
            RecordFact::new(
                record.id().clone(),
                record.source_refs().to_vec(),
                record.data().clone(),
            )
            .expect("valid fact")
        })
        .collect()
}

fn replace_base_manifest(value: &mut Value, manifest: &ContentManifest) {
    value["manifests"]["base"] = manifest.to_json_value();
    let records: Vec<Value> = manifest
        .records()
        .iter()
        .map(|record| {
            json!({
                "id": record.id().as_str(),
                "type": record.record_type().as_str(),
                "record_hash": record.record_hash().as_str(),
            })
        })
        .collect();
    value["identity"]["parts"]["base"] = json!({
        "content_hash": manifest.content_hash().as_str(),
        "record_count": manifest.records().len(),
        "source_count": manifest.sources().len(),
        "records": records,
    });
}

#[test]
fn bundle_refuses_six_record_substitution_and_wrong_qualifier() {
    let bundle = normal_static_content().expect("bundle");
    let base = bundle.base_manifest();
    let opening = bundle.opening_manifest();
    let sources = rebuilt_sources(&[base, opening]);
    let mut facts = rebuilt_facts(base);
    facts.extend(rebuilt_facts(opening));
    let six_record =
        ContentManifest::assemble(ReferencePin::pinned(), sources.clone(), facts).expect("six");
    assert_eq!(six_record.records().len(), 6);
    assert_eq!(six_record.sources().len(), 8);
    let mut value = fixture_value();
    replace_base_manifest(&mut value, &six_record);
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_SLICE_UNSUPPORTED",
    );

    // A valid manifest with a non-Sorceress qualifier is still refused.
    let mut qualifier_facts = rebuilt_facts(base);
    let base_attributes = qualifier_facts
        .iter_mut()
        .find(|fact| fact.id.as_str() == "sorceress.base_attributes")
        .expect("base attributes fact");
    base_attributes.id = d2s_content::RecordId::parse("barbarian.base_attributes").unwrap();
    base_attributes.data = RecordData::ClassBaseAttributes {
        class_id: ClassId::parse("barbarian").unwrap(),
        strength: 30,
        dexterity: 20,
        vitality: 25,
        energy: 10,
    };
    let barbarian = ContentManifest::assemble(
        ReferencePin::pinned(),
        rebuilt_sources(&[base]),
        qualifier_facts,
    )
    .expect("barbarian manifest");
    assert_ne!(barbarian.content_hash().as_str(), BASE_HASH);
    let mut value = fixture_value();
    replace_base_manifest(&mut value, &barbarian);
    expect_code(
        bundle_from_value(&value),
        "NORMAL_RUNTIME_SLICE_UNSUPPORTED",
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn optional_real_reference_reconstructs_committed_bundle() {
    use std::path::PathBuf;

    use d2s_content::encounter::{
        MemoryEncounterProvider, URI_HEROES, URI_KIT_DESCRIPTOR, URI_MONSTER_CATALOG, URI_TIMINGS,
        import_normal_opening_encounter_text,
    };
    use d2s_content::{ImportOptions, NativeFsProvider, import_content_text};

    let Some(reference_root) = std::env::var_os("D2S_REFERENCE_ROOT") else {
        eprintln!(
            "D2S_REFERENCE_ROOT is not set; skipping real-reference normal-runtime comparison test"
        );
        return;
    };
    assert!(
        !reference_root.is_empty(),
        "D2S_REFERENCE_ROOT must not be empty when set"
    );
    let root_path = PathBuf::from(&reference_root);
    assert!(
        root_path.is_dir(),
        "D2S_REFERENCE_ROOT must point to an existing directory: {}",
        root_path.display()
    );
    let snapshot_dir = std::env::var_os("D2RUST_ENCOUNTER_SNAPSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            panic!(
                "D2RUST_ENCOUNTER_SNAPSHOT_DIR must be set together with D2S_REFERENCE_ROOT for the real-reference comparison"
            )
        });
    let kit_bytes = match std::env::var_os("D2RUST_ENCOUNTER_KIT_JSON") {
        Some(path) => std::fs::read(PathBuf::from(path)).expect("read kit descriptor"),
        None => REAL_KIT_JSON.as_bytes().to_vec(),
    };

    let bundle = normal_static_content().expect("bundle");
    let provider = NativeFsProvider::new(Some(&root_path), None).expect("fs provider");
    let base = import_content_text(
        BASE_INPUT,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .expect("real base import")
    .content_manifest()
    .expect("base manifest")
    .clone();
    let provider = NativeFsProvider::new(Some(&root_path), None).expect("fs provider");
    let opening = import_content_text(
        OPENING_INPUT,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .expect("real opening import")
    .content_manifest()
    .expect("opening manifest")
    .clone();

    let mut encounter_provider = MemoryEncounterProvider::new();
    encounter_provider.insert_reference_json(
        URI_MONSTER_CATALOG,
        std::fs::read(snapshot_dir.join("monster-catalog.json"))
            .expect("read monster-catalog.json"),
    );
    encounter_provider.insert_reference_json(
        URI_TIMINGS,
        std::fs::read(snapshot_dir.join("timings.json")).expect("read timings.json"),
    );
    encounter_provider.insert_reference_json(
        URI_HEROES,
        std::fs::read(snapshot_dir.join("classes.json")).expect("read classes.json"),
    );
    encounter_provider.insert_kit_descriptor(URI_KIT_DESCRIPTOR, kit_bytes);
    let encounter = import_normal_opening_encounter_text(ENCOUNTER_INPUT, &encounter_provider)
        .expect("real encounter import");

    assert_eq!(base.content_hash().as_str(), BASE_HASH);
    assert_eq!(opening.content_hash().as_str(), OPENING_HASH);
    assert_eq!(encounter.content_hash().as_str(), ENCOUNTER_HASH);
    assert_eq!(
        base.to_canonical_json().unwrap(),
        bundle.base_manifest().to_canonical_json().unwrap()
    );
    assert_eq!(
        opening.to_canonical_json().unwrap(),
        bundle.opening_manifest().to_canonical_json().unwrap()
    );
    assert_eq!(
        encounter.to_canonical_json().unwrap(),
        bundle.encounter_manifest().to_canonical_json().unwrap()
    );
    assert_eq!(
        encounter.records()[0].record_hash().as_str(),
        ENCOUNTER_RECORD_HASH
    );
    assert_eq!(base.reference(), bundle.reference());
    assert_eq!(opening.reference(), bundle.reference());
    assert_eq!(encounter.reference(), bundle.reference());
}
