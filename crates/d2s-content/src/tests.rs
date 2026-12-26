//! Comprehensive unit tests for the Gate 1 typed content foundation.

use crate::*;

const BARBARIAN_INPUT: &str =
    include_str!("../../../fixtures/content/barbarian-fresh-start.input.json");
const LOCAL_STOCK_INPUT: &str =
    include_str!("../../../fixtures/content/local-stock-probe.input.json");

const EXPECTED_CONTENT_HASH: &str =
    "e406c6ca4d02184802e4895c6439dbace1af39886cbf88e66fbadf9e260ce8d6";

const EXPECTED_BASE_ATTRIBUTES_HASH: &str =
    "1eb59720f2de7f8363f3335512af237ddc10b4e7e99bf5ac975645d68cac9f6d";
const EXPECTED_STARTING_LIFE_HASH: &str =
    "437ff182d3f48c439ca2587da1a258cab2089e0ad143a05e10cbb4e281bcf675";
const EXPECTED_FIRST_HAND_HASH: &str =
    "2ed17623d7736312f91f7105c5c94baeebcd5dff88035dc2e08d2ae3cfb46302";
const EXPECTED_INITIAL_SKILLS_HASH: &str =
    "f330804f631e5430713c60fa7977374a05e7aa2e96b10856ce562d86ca4a1ea0";
// SHA-256 of the Node normalizer's canonical output file (including the
// trailing newline) for the same four records and pinned sources.
const EXPECTED_CANONICAL_MANIFEST_SHA256: &str =
    "a1fc13d36b3ba535def87d0d83bd8d65aaa57501a626d972098e5d7135f2e281";

fn pinned_build() -> SourceBuild {
    SourceBuild::from_game_build(REFERENCE_BUILD, REFERENCE_COMMIT).unwrap()
}

fn fixture_sources(input: &ContentInput) -> Vec<Source> {
    input
        .sources()
        .iter()
        .map(|spec| {
            Source::new(
                spec.id().clone(),
                spec.kind(),
                spec.uri().clone(),
                spec.sha256().clone(),
                spec.bytes(),
                pinned_build(),
            )
            .unwrap()
        })
        .collect()
}

fn fixture_facts(input: &ContentInput) -> Vec<RecordFact> {
    let barbarian = ClassId::parse("barbarian").unwrap();
    let base = input
        .record_spec(&RecordId::parse("barbarian.base_attributes").unwrap())
        .unwrap()
        .build_fact(RecordData::ClassBaseAttributes {
            class_id: barbarian.clone(),
            strength: 30,
            dexterity: 20,
            vitality: 25,
            energy: 10,
        })
        .unwrap();
    let life = input
        .record_spec(&RecordId::parse("barbarian.starting_life").unwrap())
        .unwrap()
        .build_fact(RecordData::ClassStartingLife {
            class_id: barbarian,
            max_life: 110,
        })
        .unwrap();
    let first_hand = input
        .record_spec(&RecordId::parse("run.first_hand").unwrap())
        .unwrap()
        .build_fact(RecordData::RunFirstHand {
            hand_size: 3,
            one_per_tree: true,
            tree_count: 3,
        })
        .unwrap();
    let initial = input
        .record_spec(&RecordId::parse("run.initial_skills").unwrap())
        .unwrap()
        .build_fact(RecordData::RunInitialSkills {
            learned_skill_count: 0,
        })
        .unwrap();
    vec![base, life, first_hand, initial]
}

fn expected_manifest() -> ContentManifest {
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    ContentManifest::assemble(
        input.reference().clone(),
        fixture_sources(&input),
        fixture_facts(&input),
    )
    .unwrap()
}

fn parse_manifest_value(mutate: impl FnOnce(&mut serde_json::Value)) -> ContentError {
    let manifest = expected_manifest();
    let mut value = manifest.to_json_value();
    mutate(&mut value);
    ContentManifest::from_json_value(&value).unwrap_err_or_else_ok()
}

trait UnwrapErrOrOk {
    fn unwrap_err_or_else_ok(self) -> ContentError;
}

impl UnwrapErrOrOk for Result<ContentManifest, ContentError> {
    fn unwrap_err_or_else_ok(self) -> ContentError {
        match self {
            Ok(_) => panic!("expected validation to fail"),
            Err(error) => error,
        }
    }
}

fn manifest_json_without_hash(value: &serde_json::Value) -> String {
    serde_json::to_string(value).unwrap()
}

#[test]
fn crate_schema_version_is_gate1_foundation() {
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(CONTENT_SCHEMA, "d2rust.content/1");
    assert_eq!(INPUT_SCHEMA, "d2rust.content-input/1");
    assert_eq!(SOURCE_REPORT_SCHEMA, "d2rust.source-report/1");
}

#[test]
fn pinned_reference_and_namespace_mapping_match_docs() {
    assert_eq!(REFERENCE_PRODUCT, "D2 Survivors");
    assert_eq!(REFERENCE_BUILD, "20261224.1");
    assert_eq!(REFERENCE_COMMIT, "b9cdbd537");
    assert_eq!(REFERENCE_KIT_ID, "20261224.1-b9cdbd537-2cb7169d4143");
    assert_eq!(
        REFERENCE_KIT_SHA256,
        "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98"
    );
    assert_eq!(REFERENCE_APP_RELEASE, "2026.1224.1");
    assert_eq!(
        game_build_to_app_release(REFERENCE_BUILD).as_deref(),
        Some(REFERENCE_APP_RELEASE)
    );
    assert_eq!(
        app_release_to_game_build(REFERENCE_APP_RELEASE).as_deref(),
        Some(REFERENCE_BUILD)
    );
    assert_eq!(game_build_to_app_release("20261224.1x"), None);
    assert_eq!(app_release_to_game_build("20261224.1"), None);
    assert!(GameBuild::parse("20261224.1").is_ok());
    assert!(AppRelease::parse("2026.1224.1").is_ok());
    // Malformed multi-byte strings fail explicitly instead of panicking.
    assert!(matches!(
        GameBuild::parse("2026é24.1"),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    assert!(matches!(
        AppRelease::parse("2026.é224.1"),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    // Wrong namespaces are rejected, never compared raw.
    let wrong = AppRelease::parse("20261224.1").unwrap_err();
    assert!(matches!(wrong, ContentError::ProvenanceMismatch { .. }));
    let wrong = GameBuild::parse("2026.1224.1").unwrap_err();
    assert!(matches!(wrong, ContentError::ProvenanceMismatch { .. }));
    // Stale/other releases map to a different game build and fail content pinning.
    let stale = AppRelease::parse("2026.1217.1").unwrap();
    assert_eq!(stale.to_game_build().as_str(), "20261217.1");
    assert!(matches!(
        stale.ensure_pinned(),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    let other = AppRelease::parse("2026.1224.2").unwrap();
    assert_eq!(other.to_game_build().as_str(), "20261224.2");
    assert!(matches!(
        other.ensure_pinned(),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    assert!(matches!(
        SourceBuild::from_game_build("2026.1224.1", REFERENCE_COMMIT),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    assert!(matches!(
        SourceBuild::from_app_release("20261224.1"),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    let stale_game = SourceBuild::from_game_build("20261217.1", "deadbee").unwrap();
    assert!(!stale_game.matches_pinned());
    assert!(matches!(
        stale_game.validate_for_content("build"),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    assert!(matches!(
        SourceBuild::missing_game_build().validate_for_content("build"),
        Err(ContentError::UnverifiedContent { .. })
    ));
    assert_eq!(
        SourceBuild::from_app_release("2026.1217.1")
            .unwrap()
            .game_build(),
        Some("20261217.1")
    );
    assert!(
        !SourceBuild::from_app_release("2026.1217.1")
            .unwrap()
            .matches_pinned()
    );
    assert!(
        !SourceBuild::from_app_release("2026.1224.2")
            .unwrap()
            .matches_pinned()
    );
    assert!(
        SourceBuild::from_app_release("2026.1224.1")
            .unwrap()
            .matches_pinned()
    );
    let pinned = ReferencePin::pinned();
    pinned.validate_pinned().unwrap();
    let mismatched = pinned.clone();
    // Build a mismatched reference via JSON round-trip.
    let mut value = mismatched.to_json_value();
    value["build"] = serde_json::Value::String("20261217.1".to_owned());
    let parsed = ReferencePin::from_json_value(&value, "reference").unwrap();
    assert!(matches!(
        parsed.validate_pinned(),
        Err(ContentError::ProvenanceMismatch { .. })
    ));
    mismatched.validate_pinned().unwrap();
}

#[test]
fn canonical_json_sorts_utf16_keys_preserves_arrays_and_normalizes_numbers() {
    let a = serde_json::json!({
        "b": 1,
        "a": [3, 2, 1],
        "nested": {"z": "x", "y": true},
    });
    let b = serde_json::json!({
        "nested": {"y": true, "z": "x"},
        "a": [3, 2, 1],
        "b": 1,
    });
    assert_eq!(
        canonical_json(&a).unwrap(),
        r#"{"a":[3,2,1],"b":1,"nested":{"y":true,"z":"x"}}"#
    );
    assert_eq!(canonical_json(&a).unwrap(), canonical_json(&b).unwrap());
    assert_eq!(hash_canonical(&a).unwrap(), hash_canonical(&b).unwrap());
    let escaped = serde_json::json!({"v": -0.0, "s": "a\"b\n"});
    assert_eq!(canonical_json(&escaped).unwrap(), r#"{"s":"a\"b\n","v":0}"#);
    let values = serde_json::json!([null, true, false, 1.5]);
    assert_eq!(canonical_json(&values).unwrap(), "[null,true,false,1.5]");
    // UTF-16 code-unit order: U+10000 has high surrogate 0xD800, which sorts
    // before BMP U+E000 (Rust's UTF-8/scalar order would reverse these).
    let unicode = serde_json::json!({"\u{E000}": 2, "\u{10000}": 1});
    assert_eq!(
        canonical_json(&unicode).unwrap(),
        "{\"\u{10000}\":1,\"\u{E000}\":2}"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn strict_json_rejects_duplicate_object_fields_and_trailing_text() {
    let error = parse_strict_json(r#"{"a": 1, "a": 2}"#).unwrap_err();
    assert!(matches!(error, ContentError::Duplicate { .. }));
    let error = parse_strict_json("{} trailing").unwrap_err();
    assert!(matches!(error, ContentError::Json { .. }));
    let error = parse_strict_json("{").unwrap_err();
    assert!(matches!(error, ContentError::Json { .. }));
    let value = parse_strict_json(r#"{"a": [1, null, {"b": true}]}"#).unwrap();
    assert_eq!(
        canonical_json(&value).unwrap(),
        r#"{"a":[1,null,{"b":true}]}"#
    );
}

#[test]
fn barbarian_input_fixture_parses_with_class_scoped_and_generic_records() {
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    assert_eq!(input.mode(), InputMode::Normalize);
    assert!(input.require_build_match());
    assert_eq!(input.reference().build(), REFERENCE_BUILD);
    assert_eq!(input.sources().len(), 3);
    assert_eq!(input.records().len(), 4);
    let ids: Vec<&str> = input.records().iter().map(|r| r.id().as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "barbarian.base_attributes",
            "barbarian.starting_life",
            "run.first_hand",
            "run.initial_skills",
        ]
    );
    let base = input
        .record_spec(&RecordId::parse("barbarian.base_attributes").unwrap())
        .unwrap();
    assert_eq!(base.record_type(), RecordType::ClassBaseAttributes);
    assert_eq!(base.extractor(), Extractor::WikiClassTableAttributes);
    assert_eq!(base.class_id().unwrap().as_str(), "barbarian");
    assert_eq!(base.sources().len(), 1);
    let life = input
        .record_spec(&RecordId::parse("barbarian.starting_life").unwrap())
        .unwrap();
    assert_eq!(life.record_type(), RecordType::ClassStartingLife);
    assert_eq!(life.class_id().unwrap().as_str(), "barbarian");
    for id in ["run.first_hand", "run.initial_skills"] {
        let spec = input.record_spec(&RecordId::parse(id).unwrap()).unwrap();
        assert!(!spec.record_type().is_class_scoped());
        assert_eq!(spec.class_id(), None);
        assert_eq!(spec.sources().len(), 2);
    }
    assert_eq!(
        input
            .record_spec(&RecordId::parse("run.first_hand").unwrap())
            .unwrap()
            .sources()
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>(),
        vec!["wiki.skill-systems", "wiki.a-run"]
    );
}

#[test]
fn local_stock_probe_input_parses_as_report_only_stock_source() {
    let input = parse_content_input(LOCAL_STOCK_INPUT).unwrap();
    assert_eq!(input.mode(), InputMode::SourceReport);
    assert!(!input.require_build_match());
    assert!(input.records().is_empty());
    assert_eq!(input.sources().len(), 1);
    let source = &input.sources()[0];
    assert_eq!(source.id().as_str(), "stock.local");
    assert_eq!(source.kind(), SourceKind::StockTable);
    assert_eq!(source.uri().as_str(), "desktop-stamp.json");
    assert_eq!(source.bytes(), 1757);
    // stock-table metadata other than desktop-stamp.json is refused.
    let text = LOCAL_STOCK_INPUT.replace("desktop-stamp.json", "itemstats.json");
    let error = parse_content_input(&text).unwrap_err();
    assert!(matches!(
        error,
        ContentError::Unsupported {
            code: "UNAPPROVED_STOCK_METADATA",
            ..
        }
    ));
    let text = LOCAL_STOCK_INPUT.replace("desktop-stamp.json", "skill-stamp.json");
    let error = parse_content_input(&text).unwrap_err();
    assert!(matches!(
        error,
        ContentError::Unsupported {
            code: "UNAPPROVED_STOCK_METADATA",
            ..
        }
    ));
}

#[test]
fn barbarian_expected_facts_match_pinned_wiki_hashes_and_content_hash() {
    let manifest = expected_manifest();
    assert_eq!(manifest.content_hash().as_str(), EXPECTED_CONTENT_HASH);
    assert_eq!(
        manifest
            .record("barbarian.base_attributes")
            .unwrap()
            .record_hash()
            .as_str(),
        EXPECTED_BASE_ATTRIBUTES_HASH
    );
    assert_eq!(
        manifest
            .record("barbarian.starting_life")
            .unwrap()
            .record_hash()
            .as_str(),
        EXPECTED_STARTING_LIFE_HASH
    );
    assert_eq!(
        manifest
            .record("run.first_hand")
            .unwrap()
            .record_hash()
            .as_str(),
        EXPECTED_FIRST_HAND_HASH
    );
    assert_eq!(
        manifest
            .record("run.initial_skills")
            .unwrap()
            .record_hash()
            .as_str(),
        EXPECTED_INITIAL_SKILLS_HASH
    );
    manifest.validate().unwrap();
    manifest.require_verified().unwrap();
    // The canonical JSON serializes deterministically with trailing newline
    // support and parses back to an identical manifest/hash.
    let canonical = manifest.to_canonical_json().unwrap();
    assert!(!canonical.ends_with('\n'));
    assert_eq!(
        manifest.to_canonical_json_line().unwrap(),
        format!("{canonical}\n")
    );
    assert_eq!(
        sha256_hex(manifest.to_canonical_json_line().unwrap().as_bytes()),
        EXPECTED_CANONICAL_MANIFEST_SHA256
    );
    let parsed = ContentManifest::parse_json(&canonical).unwrap();
    assert_eq!(parsed, manifest);
    assert_eq!(parsed.content_hash().as_str(), EXPECTED_CONTENT_HASH);
    // The four facts are exactly the pinned wiki values.
    match manifest.record("barbarian.base_attributes").unwrap().data() {
        RecordData::ClassBaseAttributes {
            class_id,
            strength,
            dexterity,
            vitality,
            energy,
        } => {
            assert_eq!(class_id.as_str(), "barbarian");
            assert_eq!(
                (*strength, *dexterity, *vitality, *energy),
                (30, 20, 25, 10)
            );
        }
        other => panic!("unexpected record data {other:?}"),
    }
    match manifest.record("barbarian.starting_life").unwrap().data() {
        RecordData::ClassStartingLife { class_id, max_life } => {
            assert_eq!(class_id.as_str(), "barbarian");
            assert_eq!(*max_life, 110);
        }
        other => panic!("unexpected record data {other:?}"),
    }
    match manifest.record("run.first_hand").unwrap().data() {
        RecordData::RunFirstHand {
            hand_size,
            one_per_tree,
            tree_count,
        } => {
            assert_eq!((*hand_size, *one_per_tree, *tree_count), (3, true, 3));
        }
        other => panic!("unexpected record data {other:?}"),
    }
    match manifest.record("run.initial_skills").unwrap().data() {
        RecordData::RunInitialSkills {
            learned_skill_count,
        } => {
            assert_eq!(*learned_skill_count, 0);
        }
        other => panic!("unexpected record data {other:?}"),
    }
    assert!(matches!(
        manifest.record("missing.record").unwrap_err(),
        ContentError::MissingContent { .. }
    ));
}

#[test]
fn generic_and_class_scoped_record_rules_are_enforced() {
    // Generic run records reject class_id args.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    let records = value["records"].as_array_mut().unwrap();
    for record in records.iter_mut() {
        if record["id"] == "run.first_hand" || record["id"] == "run.initial_skills" {
            record["args"] = serde_json::json!({"class_id": "barbarian"});
        }
    }
    let json = manifest_json_without_hash(&value);
    let error = parse_content_input(&json).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    assert!(error.to_string().contains("class-generic"));

    // Class-scoped records require class_id args.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    let records = value["records"].as_array_mut().unwrap();
    records[0].as_object_mut().unwrap().remove("args");
    let json = manifest_json_without_hash(&value);
    let error = parse_content_input(&json).unwrap_err();
    assert!(matches!(error, ContentError::ClassContextInvalid { .. }));

    // Invalid class_id arg.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["args"]["class_id"] = serde_json::json!("Barbarian");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::ClassContextInvalid { .. }));

    // Unknown args field.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["args"]["extra"] = serde_json::json!(1);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::UnknownField { .. }));

    // Extracted data class_id must equal the validated input class context.
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    let base_spec = input
        .record_spec(&RecordId::parse("barbarian.base_attributes").unwrap())
        .unwrap();
    let wrong_class = RecordData::ClassBaseAttributes {
        class_id: ClassId::parse("amazon").unwrap(),
        strength: 20,
        dexterity: 25,
        vitality: 20,
        energy: 15,
    };
    let error = base_spec.validate_data(&wrong_class).unwrap_err();
    assert!(matches!(error, ContentError::ClassContextInvalid { .. }));
    let wrong_type = RecordData::ClassStartingLife {
        class_id: ClassId::parse("barbarian").unwrap(),
        max_life: 110,
    };
    let error = base_spec.validate_data(&wrong_type).unwrap_err();
    assert!(matches!(error, ContentError::RecordTypeMismatch { .. }));
    // Generic run record data cannot carry class_id in JSON.
    let error = RecordData::from_json_value(
        RecordType::RunFirstHand,
        &serde_json::json!({
            "class_id": "barbarian",
            "hand_size": 3,
            "one_per_tree": true,
            "tree_count": 3
        }),
        "run.first_hand",
        "records[2].data",
    )
    .unwrap_err();
    assert!(matches!(
        error,
        ContentError::ClassGenericFieldForbidden { .. }
    ));
    // Class-scoped data requires a valid class_id.
    let error = RecordData::from_json_value(
        RecordType::ClassBaseAttributes,
        &serde_json::json!({
            "strength": 30, "dexterity": 20, "vitality": 25, "energy": 10
        }),
        "barbarian.base_attributes",
        "records[0].data",
    )
    .unwrap_err();
    assert!(matches!(error, ContentError::ClassContextInvalid { .. }));
}

#[test]
fn input_schema_version_fields_and_duplicates_are_rejected() {
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["schema"] = serde_json::json!("d2rust.content-input/2");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::SchemaUnsupported { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["mode"] = serde_json::json!("guess");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::ModeInvalid { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["unexpected_field"] = serde_json::json!(true);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::UnknownField { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["reference"]["build"] = serde_json::json!("20261217.1");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"].as_array_mut().unwrap()[1]["id"] = serde_json::json!("wiki.attributes");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::Duplicate { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"].as_array_mut().unwrap()[1]["id"] =
        serde_json::json!("barbarian.base_attributes");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::Duplicate { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["unexpected"] = serde_json::json!(1);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::UnknownField { .. }));

    // Duplicate record field key in JSON text is detected by strict parsing.
    let duplicate_json = BARBARIAN_INPUT.replacen(
        "\"type\": \"class.base_attributes\",",
        "\"type\": \"class.base_attributes\", \"type\": \"class.base_attributes\",",
        1,
    );
    let error = parse_content_input(&duplicate_json).unwrap_err();
    assert!(matches!(error, ContentError::Duplicate { .. }));

    // Unknown record type / type-extractor mismatch / unsupported extractor.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["type"] = serde_json::json!("class.mana");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::RecordTypeUnsupported { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["type"] = serde_json::json!("class.starting_life");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::RecordTypeMismatch { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["extractor"] = serde_json::json!("wiki.class_table.mana");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::ExtractorUnsupported { .. }));

    // Missing source reference / duplicate ref / unused source.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["sources"] = serde_json::json!(["wiki.missing"]);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::RecordSourceMissing { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"][0]["sources"] = serde_json::json!(["wiki.attributes", "wiki.attributes"]);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::RecordSourcesInvalid { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"] = serde_json::json!([]);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::MissingContent { .. }));

    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"] = serde_json::json!([]);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::MissingContent { .. }));

    // Removing the run records leaves wiki.skill-systems/wiki.a-run unused.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["records"].as_array_mut().unwrap().truncate(2);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::Unsupported {
            code: "SOURCE_UNUSED",
            ..
        }
    ));

    // normalize mode cannot derive from stock-table sources.
    let mut value = parse_strict_json(LOCAL_STOCK_INPUT).unwrap();
    value["mode"] = serde_json::json!("normalize");
    value["records"] = serde_json::json!([{
        "id": "run.first_hand",
        "type": "run.first_hand",
        "extractor": "wiki.run.first_hand",
        "sources": ["stock.local", "stock.local"]
    }]);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(
        matches!(error, ContentError::RecordSourcesInvalid { .. })
            || matches!(error, ContentError::SourceNotAuthoritative { .. })
    );
    // Source report mode refuses records.
    let mut value = parse_strict_json(LOCAL_STOCK_INPUT).unwrap();
    value["records"] = serde_json::json!([{}]);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
}

#[test]
fn source_kind_binding_and_stock_metadata_checks() {
    // Wiki source must be html/htm and not media/absolute/traversal.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["uri"] = serde_json::json!("/Users/example/attributes.html");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::ForbiddenContent {
            code: "MACHINE_SPECIFIC_PATH",
            ..
        } | ContentError::PathPolicy {
            code: "MACHINE_SPECIFIC_PATH",
            ..
        }
    ));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["uri"] = serde_json::json!("wiki/attributes/index.txt");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::PathPolicy {
            code: "PATH_EXTENSION_REJECTED",
            ..
        }
    ));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["uri"] = serde_json::json!("wiki/../sprites/barbarian.html");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::PathPolicy { .. }));

    // source byte counts require exact safe integers.
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["bytes"] = serde_json::json!(9_007_199_254_740_992u64);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["bytes"] = serde_json::json!(-1);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["bytes"] = serde_json::json!(1.5);
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["sources"][0]["sha256"] = serde_json::json!("A".repeat(64));
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));

    // Input scan rejects media metadata, base64 data URIs, machine paths,
    // legacy world-hash fields and unapproved bytes fields.
    for (field, value_json) in [
        ("media", serde_json::json!("x")),
        ("raw_bytes", serde_json::json!(4)),
        ("local_path", serde_json::json!("x")),
        ("world_hash", serde_json::json!("x")),
    ] {
        let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
        value[field] = value_json;
        let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
        assert!(
            matches!(error, ContentError::ForbiddenContent { .. })
                || matches!(error, ContentError::UnknownField { .. }),
            "{field}: {error:?}"
        );
    }
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["description"] = serde_json::json!("see /Users/smurf/games/secret");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::ForbiddenContent {
            code: "MACHINE_SPECIFIC_PATH",
            ..
        }
    ));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["description"] = serde_json::json!("asset sprites/hero.png");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::ForbiddenContent {
            code: "MEDIA_METADATA_REJECTED",
            ..
        }
    ));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["description"] =
        serde_json::json!("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB");
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::ForbiddenContent {
            code: "EMBEDDED_MEDIA_REJECTED",
            ..
        }
    ));
    let mut value = parse_strict_json(BARBARIAN_INPUT).unwrap();
    value["description"] = serde_json::json!("a".repeat(300));
    let error = parse_content_input(&manifest_json_without_hash(&value)).unwrap_err();
    assert!(matches!(
        error,
        ContentError::ForbiddenContent {
            code: "EMBEDDED_BINARY_REJECTED",
            ..
        }
    ));

    // Direct portable relative URI policy checks.
    for (uri, code) in [
        ("/absolute/path.html", "MACHINE_SPECIFIC_PATH"),
        ("C:/Users/example/index.html", "MACHINE_SPECIFIC_PATH"),
        ("C:\\Users\\example\\index.html", "PATH_INVALID"),
        ("file:///tmp/index.html", "MACHINE_SPECIFIC_PATH"),
        ("wiki/../index.html", "PATH_INVALID"),
        ("wiki//index.html", "PATH_INVALID"),
        ("wiki/.local/index.html", "UNAPPROVED_LOCAL_PATH"),
        ("wiki/assets/index.html", "UNAPPROVED_LOCAL_PATH"),
        ("wiki/sprites/index.html", "MEDIA_PATH_REJECTED"),
        ("wiki/hero.png", "MEDIA_PATH_REJECTED"),
        ("wiki/index.txt", "PATH_EXTENSION_REJECTED"),
        ("", "PATH_INVALID"),
    ] {
        let error = PortableRelativeUri::parse(uri, "test uri", &[".html", ".htm"]).unwrap_err();
        assert!(
            matches!(error, ContentError::PathPolicy { code: actual, .. } if actual == code),
            "{uri:?}: expected {code}, got {error:?}"
        );
    }
    assert!(
        PortableRelativeUri::parse("wiki/attributes/index.html", "test uri", &[".html", ".htm"])
            .is_ok()
    );
}

#[test]
fn source_byte_and_hash_binding_is_verified_against_actual_bytes() {
    let spec = parse_content_input(BARBARIAN_INPUT).unwrap().sources()[0].clone();
    // Bind synthetic bytes with matching declaration.
    let bytes = b"<html>synthetic semantic test bytes</html>";
    let synthesized = match &spec {
        SourceSpec::WikiHtml { id, uri, .. } => SourceSpec::WikiHtml {
            id: id.clone(),
            uri: uri.clone(),
            sha256: Sha256Hex::parse(&sha256_hex(bytes)).unwrap(),
            bytes: bytes.len() as u64,
        },
        _ => unreachable!(),
    };
    let source = synthesized
        .bind_verified_source(bytes, pinned_build())
        .unwrap();
    assert_eq!(source.bytes(), bytes.len() as u64);
    assert!(source.build_match());
    // Byte-size and hash mismatches are explicit provenance mismatches.
    let error = synthesized
        .bind_verified_source(b"short", pinned_build())
        .unwrap_err();
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));
    let error = synthesized
        .bind_verified_source(b"<html>tampered synthetic bytes</html>", pinned_build())
        .unwrap_err();
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));
}

#[test]
fn stale_wrong_namespace_and_unverified_sources_are_rejected() {
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    let spec = &input.sources()[0];

    // Stale game-build source is a provenance mismatch.
    let stale_build = SourceBuild::from_game_build("20261217.1", "deadbee").unwrap();
    let stale_source = Source::new(
        spec.id().clone(),
        spec.kind(),
        spec.uri().clone(),
        spec.sha256().clone(),
        spec.bytes(),
        stale_build,
    )
    .unwrap();
    let error = stale_source.validate_for_content("sources[0]").unwrap_err();
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));

    // Missing build stamp is explicitly unverified content.
    let missing_build = SourceBuild::missing_game_build();
    let missing_source = Source::new(
        spec.id().clone(),
        spec.kind(),
        spec.uri().clone(),
        spec.sha256().clone(),
        spec.bytes(),
        missing_build,
    )
    .unwrap();
    let error = missing_source
        .validate_for_content("sources[0]")
        .unwrap_err();
    assert!(matches!(error, ContentError::UnverifiedContent { .. }));

    // App release namespace is wrong for normalized content even if mapped
    // to the pinned game build.
    let app_build = SourceBuild::from_app_release("2026.1224.1").unwrap();
    let app_source = Source::new(
        spec.id().clone(),
        spec.kind(),
        spec.uri().clone(),
        spec.sha256().clone(),
        spec.bytes(),
        app_build,
    )
    .unwrap();
    let error = app_source.validate_for_content("sources[0]").unwrap_err();
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));

    // Manifest JSON with build.match=false on pinned metadata is explicit
    // unverified content.
    let error = parse_manifest_value(|value| {
        value["sources"][0]["build"]["match"] = serde_json::json!(false);
    });
    assert!(matches!(error, ContentError::UnverifiedContent { .. }));

    // Manifest JSON with stale source build is a provenance mismatch.
    let error = parse_manifest_value(|value| {
        value["sources"][0]["build"] = serde_json::json!({
            "namespace": "game_build",
            "version": "20261217.1",
            "game_build": "20261217.1",
            "commit": "deadbee",
            "match": false
        });
    });
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));

    // Manifest JSON with app_release namespace is rejected.
    let error = parse_manifest_value(|value| {
        value["sources"][0]["build"] = serde_json::json!({
            "namespace": "app_release",
            "version": "2026.1224.1",
            "game_build": "20261224.1",
            "commit": null,
            "match": true
        });
    });
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));

    // Manifest JSON with build_match=false on pinned build is unverified.
    let error = parse_manifest_value(|value| {
        value["sources"][0]["build_match"] = serde_json::json!(false);
    });
    assert!(matches!(error, ContentError::UnverifiedContent { .. }));
}

#[test]
fn source_report_maps_app_release_and_marks_stale_unverified() {
    // Current app release maps to pinned game build: build_match=true, but a
    // stock-table report is still report-only/unverified for content import.
    let current_build = SourceBuild::from_app_release("2026.1224.1").unwrap();
    let uri = PortableRelativeUri::parse("desktop-stamp.json", "stamp_uri", &[".json"]).unwrap();
    let current_source = Source::new(
        SourceId::parse("stock.local").unwrap(),
        SourceKind::StockTable,
        uri.clone(),
        Sha256Hex::parse(&"a".repeat(64)).unwrap(),
        1757,
        current_build,
    )
    .unwrap();
    let report = SourceReport::assemble(ReferencePin::pinned(), vec![current_source]).unwrap();
    assert!(!report.any_build_mismatch());
    assert!(matches!(
        report.require_verified_content(),
        Err(ContentError::UnverifiedContent { .. })
    ));
    let canonical = report.to_canonical_json().unwrap();
    assert!(canonical.contains("\"namespace\":\"app_release\""));
    assert!(canonical.contains("\"game_build\":\"20261224.1\""));
    assert!(!canonical.contains("installDir"));
    assert!(!canonical.contains("2026-12-17"));
    let parsed = SourceReport::parse_json(&canonical).unwrap();
    assert_eq!(parsed, report);

    // Stale app release reports build_match=false and is unverified.
    let stale_build = SourceBuild::from_app_release("2026.1217.1").unwrap();
    let stale_source = Source::new(
        SourceId::parse("stock.local").unwrap(),
        SourceKind::StockTable,
        uri.clone(),
        Sha256Hex::parse(&"a".repeat(64)).unwrap(),
        1757,
        stale_build,
    )
    .unwrap();
    let report = SourceReport::assemble(ReferencePin::pinned(), vec![stale_source]).unwrap();
    assert!(report.any_build_mismatch());
    assert_eq!(report.sources()[0].build().game_build(), Some("20261217.1"));
    assert_eq!(
        report.sources()[0].build().namespace(),
        BuildNamespace::AppRelease
    );
    let error = report.require_verified_content().unwrap_err();
    assert!(matches!(error, ContentError::UnverifiedContent { .. }));
    let json = report.to_json_value();
    assert_eq!(json["sources"][0]["build"]["namespace"], "app_release");
    assert_eq!(json["sources"][0]["build"]["match"], false);

    // Other patch release remains false.
    let other_build = SourceBuild::from_app_release("2026.1224.2").unwrap();
    assert_eq!(other_build.game_build(), Some("20261224.2"));
    assert!(!other_build.matches_pinned());

    // Wiki source report with mismatched embedded pin is stale/unverified.
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    let wiki_spec = &input.sources()[0];
    let wiki_stale = Source::new(
        wiki_spec.id().clone(),
        wiki_spec.kind(),
        wiki_spec.uri().clone(),
        wiki_spec.sha256().clone(),
        wiki_spec.bytes(),
        SourceBuild::from_game_build("20261217.1", "deadbee").unwrap(),
    )
    .unwrap();
    let report = SourceReport::assemble(ReferencePin::pinned(), vec![wiki_stale]).unwrap();
    assert!(report.any_build_mismatch());
    assert!(matches!(
        report.require_verified_content(),
        Err(ContentError::UnverifiedContent { .. })
    ));
    // A verified wiki report is still not a content manifest; but the report
    // itself checks as build-matching.
    let wiki_ok = Source::new(
        wiki_spec.id().clone(),
        wiki_spec.kind(),
        wiki_spec.uri().clone(),
        wiki_spec.sha256().clone(),
        wiki_spec.bytes(),
        pinned_build(),
    )
    .unwrap();
    let report = SourceReport::assemble(ReferencePin::pinned(), vec![wiki_ok]).unwrap();
    report.require_verified_content().unwrap();
}

#[test]
fn manifest_hash_excludes_uris_and_is_stable_across_input_order() {
    let manifest = expected_manifest();
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    // Reversing sources, records, and record source_refs still assembles the
    // exact same canonical manifest and hashes.
    let mut sources = fixture_sources(&input);
    sources.reverse();
    let mut facts = fixture_facts(&input);
    facts.reverse();
    for fact in &mut facts {
        fact.source_refs.reverse();
    }
    let reordered = ContentManifest::assemble(input.reference().clone(), sources, facts).unwrap();
    assert_eq!(reordered, manifest);
    assert_eq!(reordered.content_hash(), manifest.content_hash());
    assert_eq!(
        reordered.to_canonical_json().unwrap(),
        manifest.to_canonical_json().unwrap()
    );
    for record in manifest.records() {
        let reversed = manifest
            .records()
            .iter()
            .find(|r| r.id() == record.id())
            .unwrap();
        assert_eq!(record.record_hash(), reversed.record_hash());
    }

    // Relocating the reference root changes only relative URIs, never the
    // portable content hash or record hashes.
    let recorded_uris: Vec<String> = manifest
        .sources()
        .iter()
        .map(|s| s.uri().as_str().to_owned())
        .collect();
    let relocated_sources: Vec<Source> = input
        .sources()
        .iter()
        .map(|spec| {
            let relocated_uri = PortableRelativeUri::parse(
                &format!("relocated-reference/{}", spec.uri().as_str()),
                "source uri",
                &[".html", ".htm"],
            )
            .unwrap();
            Source::new(
                spec.id().clone(),
                spec.kind(),
                relocated_uri,
                spec.sha256().clone(),
                spec.bytes(),
                pinned_build(),
            )
            .unwrap()
        })
        .collect();
    let relocated = ContentManifest::assemble(
        input.reference().clone(),
        relocated_sources,
        fixture_facts(&input),
    )
    .unwrap();
    assert_eq!(relocated.content_hash(), manifest.content_hash());
    assert_eq!(relocated.content_hash().as_str(), EXPECTED_CONTENT_HASH);
    assert_ne!(
        relocated.sources()[0].uri().as_str(),
        manifest.sources()[0].uri().as_str()
    );
    assert_eq!(recorded_uris.len(), 3);
    assert_ne!(
        relocated.to_canonical_json().unwrap(),
        manifest.to_canonical_json().unwrap()
    );
    // Per-record hashes do not depend on source URI either.
    for record in manifest.records() {
        let other = relocated
            .records()
            .iter()
            .find(|r| r.id() == record.id())
            .unwrap();
        assert_eq!(record.record_hash(), other.record_hash());
    }

    // Unsorted manifest arrays in JSON are rejected as non-canonical.
    let mut value = manifest.to_json_value();
    value["sources"].as_array_mut().unwrap().reverse();
    let error = ContentManifest::from_json_value(&value).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let mut value = manifest.to_json_value();
    value["records"].as_array_mut().unwrap().reverse();
    let error = ContentManifest::from_json_value(&value).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let mut value = manifest.to_json_value();
    value["records"][2]["source_refs"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let error = ContentManifest::from_json_value(&value).unwrap_err();
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
}

#[test]
fn manifest_strict_schema_pin_unknown_tamper_and_hash_checks() {
    let manifest = expected_manifest();

    // Wrong schema.
    let error = parse_manifest_value(|value| {
        value["schema"] = serde_json::json!("d2rust.content/2");
    });
    assert!(matches!(error, ContentError::SchemaUnsupported { .. }));

    // Unknown top-level fields and missing top-level fields.
    let error = parse_manifest_value(|value| {
        value["extra"] = serde_json::json!(1);
    });
    assert!(matches!(error, ContentError::UnknownField { .. }));
    let error = parse_manifest_value(|value| {
        value.as_object_mut().unwrap().remove("content_hash");
    });
    assert!(matches!(error, ContentError::MissingContent { .. }));
    let error = parse_manifest_value(|value| {
        value.as_object_mut().unwrap().remove("records");
    });
    assert!(matches!(error, ContentError::MissingContent { .. }));
    let error = parse_manifest_value(|value| {
        value.as_object_mut().unwrap().remove("sources");
    });
    assert!(matches!(error, ContentError::MissingContent { .. }));

    // Unknown record/source/data fields are rejected.
    let error = parse_manifest_value(|value| {
        value["records"][0]["unexpected"] = serde_json::json!(1);
    });
    assert!(matches!(error, ContentError::UnknownField { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["extra"] = serde_json::json!(1);
    });
    assert!(matches!(error, ContentError::UnknownField { .. }));
    let error = parse_manifest_value(|value| {
        value["sources"][0]["unexpected"] = serde_json::json!(1);
    });
    assert!(matches!(error, ContentError::UnknownField { .. }));
    let error = parse_manifest_value(|value| {
        value["sources"][0]["build"]["unexpected"] = serde_json::json!(1);
    });
    assert!(matches!(error, ContentError::UnknownField { .. }));

    // Duplicate id / source refs / unused source / unknown source ref.
    let error = parse_manifest_value(|value| {
        value["records"][1]["id"] = serde_json::json!("barbarian.base_attributes");
    });
    assert!(matches!(error, ContentError::Duplicate { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["source_refs"] = serde_json::json!(["wiki.a-run"]);
    });
    // barbarian.base_attributes expects 1 source; a valid source but refs
    // count check later; hash mismatch follows. It remains a rejection.
    assert!(matches!(error, ContentError::RecordHashMismatch { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][2]["source_refs"] = serde_json::json!(["wiki.a-run", "wiki.a-run"]);
    });
    assert!(matches!(error, ContentError::RecordSourcesInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][2]["source_refs"] = serde_json::json!(["wiki.a-run", "wiki.missing"]);
    });
    assert!(matches!(error, ContentError::RecordSourceMissing { .. }));
    // Removing a record leaves its sources unused.
    let error = parse_manifest_value(|value| {
        value["records"].as_array_mut().unwrap().truncate(2);
    });
    assert!(matches!(
        error,
        ContentError::Unsupported {
            code: "SOURCE_UNUSED",
            ..
        }
    ));
    // Removing a source leaves a record ref missing.
    let error = parse_manifest_value(|value| {
        value["sources"].as_array_mut().unwrap().pop();
    });
    assert!(matches!(error, ContentError::RecordSourceMissing { .. }));

    // Tampered record hash and content hash.
    let error = parse_manifest_value(|value| {
        value["records"][0]["record_hash"] = serde_json::json!("0".repeat(64));
    });
    assert!(matches!(error, ContentError::RecordHashMismatch { .. }));
    let error = parse_manifest_value(|value| {
        value["content_hash"] = serde_json::json!("0".repeat(64));
    });
    assert!(matches!(error, ContentError::ContentHashMismatch { .. }));

    // Typed data constraints: first_hand one_per_tree must be true, counts
    // >=1, initial learned count must be 0, generic run data cannot carry
    // class_id, class-scoped data requires class_id.
    let error = parse_manifest_value(|value| {
        value["records"][2]["data"]["one_per_tree"] = serde_json::json!(false);
    });
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][2]["data"]["hand_size"] = serde_json::json!(0);
    });
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][3]["data"]["learned_skill_count"] = serde_json::json!(1);
    });
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][2]["data"]["class_id"] = serde_json::json!("barbarian");
    });
    assert!(matches!(
        error,
        ContentError::ClassGenericFieldForbidden { .. }
    ));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]
            .as_object_mut()
            .unwrap()
            .remove("class_id");
    });
    assert!(matches!(error, ContentError::ClassContextInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]
            .as_object_mut()
            .unwrap()
            .remove("strength");
    });
    assert!(matches!(error, ContentError::MissingContent { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["type"] = serde_json::json!("class.mana");
    });
    assert!(matches!(error, ContentError::RecordTypeUnsupported { .. }));
    let error = parse_manifest_value(|value| {
        value["sources"][0]["kind"] = serde_json::json!("stock-table");
        value["sources"][0]["uri"] = serde_json::json!("desktop-stamp.json");
    });
    assert!(matches!(error, ContentError::SourceKindUnsupported { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["bytes"] = serde_json::json!(4);
    });
    assert!(matches!(
        error,
        ContentError::ForbiddenContent { .. } | ContentError::UnknownField { .. }
    ));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["class_id"] = serde_json::json!("Barbarian");
    });
    assert!(matches!(error, ContentError::ClassContextInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["strength"] = serde_json::json!(9_007_199_254_740_992u64);
    });
    assert!(matches!(error, ContentError::FieldInvalid { .. }));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["strength"] = serde_json::json!(-1);
    });
    assert!(matches!(error, ContentError::FieldInvalid { .. }));

    // Manifest forbids media paths, absolute paths, base64, legacy hashes,
    // embedded source bytes in records and unapproved bytes fields.
    let error = parse_manifest_value(|value| {
        value["sources"][0]["uri"] =
            serde_json::json!("/Users/smurf/games/d2-survivors-web/wiki/index.html");
    });
    assert!(matches!(
        error,
        ContentError::ForbiddenContent {
            code: "MACHINE_SPECIFIC_PATH",
            ..
        } | ContentError::PathPolicy {
            code: "MACHINE_SPECIFIC_PATH",
            ..
        }
    ));
    let error = parse_manifest_value(|value| {
        value["sources"][0]["uri"] = serde_json::json!("wiki/sprites/index.html");
    });
    assert!(matches!(
        error,
        ContentError::PathPolicy {
            code: "MEDIA_PATH_REJECTED",
            ..
        }
    ));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["media"] = serde_json::json!("x");
    });
    assert!(matches!(
        error,
        ContentError::ForbiddenContent { .. } | ContentError::UnknownField { .. }
    ));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["raw_bytes"] = serde_json::json!(4);
    });
    assert!(matches!(
        error,
        ContentError::ForbiddenContent { .. } | ContentError::UnknownField { .. }
    ));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["world_hash"] = serde_json::json!("x");
    });
    assert!(matches!(
        error,
        ContentError::ForbiddenContent { .. } | ContentError::UnknownField { .. }
    ));
    let error = parse_manifest_value(|value| {
        value["records"][0]["data"]["class_id"] =
            serde_json::json!("data:text/plain;base64,SGVsbG8=");
    });
    assert!(
        matches!(error, ContentError::ForbiddenContent { .. })
            || matches!(error, ContentError::ClassContextInvalid { .. })
    );
    let error = parse_manifest_value(|value| {
        value["sources"][1]["bytes"] = serde_json::json!(9_007_199_254_740_992u64);
    });
    assert!(
        matches!(error, ContentError::FieldInvalid { .. })
            || matches!(error, ContentError::ForbiddenContent { .. })
    );

    // Duplicate JSON object key in a manifest text is rejected.
    let text = manifest.to_canonical_json().unwrap();
    let dupe = text.replacen(
        "\"schema\":\"d2rust.content/1\"",
        "\"schema\":\"d2rust.content/1\",\"schema\":\"d2rust.content/1\"",
        1,
    );
    let error = ContentManifest::parse_json(&dupe).unwrap_err();
    assert!(matches!(error, ContentError::Duplicate { .. }));

    // Missing content/record lookup is MissingContent.
    let error = manifest.record("not.present").unwrap_err();
    assert!(matches!(error, ContentError::MissingContent { .. }));
    let error = manifest.record("Bad_Id").unwrap_err();
    assert!(matches!(error, ContentError::InvalidId { .. }));
}

#[test]
fn manifest_assembly_requires_sources_and_facts() {
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    let error =
        ContentManifest::assemble(input.reference().clone(), Vec::new(), fixture_facts(&input))
            .unwrap_err();
    assert!(matches!(error, ContentError::MissingContent { .. }));
    let error = ContentManifest::assemble(
        input.reference().clone(),
        fixture_sources(&input),
        Vec::new(),
    )
    .unwrap_err();
    assert!(matches!(error, ContentError::MissingContent { .. }));
    // Record referencing an undeclared source fails.
    let mut facts = fixture_facts(&input);
    facts[0].source_refs = vec![SourceId::parse("wiki.missing").unwrap()];
    let error =
        ContentManifest::assemble(input.reference().clone(), fixture_sources(&input), facts)
            .unwrap_err();
    assert!(matches!(error, ContentError::RecordSourceMissing { .. }));
    // Wrong reference pin fails.
    let mut reference_value = input.reference().to_json_value();
    reference_value["commit"] = serde_json::json!("0000000");
    let bad_reference = ReferencePin::from_json_value(&reference_value, "reference").unwrap();
    let error = ContentManifest::assemble(
        bad_reference,
        fixture_sources(&input),
        fixture_facts(&input),
    )
    .unwrap_err();
    assert!(matches!(error, ContentError::ProvenanceMismatch { .. }));
}

#[test]
fn exact_typed_record_hash_values_match_node_contract() {
    let input = parse_content_input(BARBARIAN_INPUT).unwrap();
    let facts = fixture_facts(&input);
    let mut hashes = std::collections::BTreeMap::new();
    for fact in facts {
        let id = fact.id.to_string();
        let record = ContentRecord::from_fact(fact).unwrap();
        hashes.insert(id, record.record_hash().to_string());
    }
    assert_eq!(
        hashes.get("barbarian.base_attributes").unwrap(),
        EXPECTED_BASE_ATTRIBUTES_HASH
    );
    assert_eq!(
        hashes.get("barbarian.starting_life").unwrap(),
        EXPECTED_STARTING_LIFE_HASH
    );
    assert_eq!(
        hashes.get("run.first_hand").unwrap(),
        EXPECTED_FIRST_HAND_HASH
    );
    assert_eq!(
        hashes.get("run.initial_skills").unwrap(),
        EXPECTED_INITIAL_SKILLS_HASH
    );
    let recomputed = compute_record_hash(
        "run.first_hand",
        RecordType::RunFirstHand,
        &[
            SourceId::parse("wiki.skill-systems").unwrap(),
            SourceId::parse("wiki.a-run").unwrap(),
        ],
        &RecordData::RunFirstHand {
            hand_size: 3,
            one_per_tree: true,
            tree_count: 3,
        },
    )
    .unwrap();
    assert_eq!(recomputed.as_str(), EXPECTED_FIRST_HAND_HASH);
    // compute_content_hash excludes source URI: construct from manifest and
    // compare recomputation.
    let manifest = expected_manifest();
    assert_eq!(
        compute_content_hash(manifest.reference(), manifest.sources(), manifest.records()).unwrap(),
        *manifest.content_hash()
    );
}
