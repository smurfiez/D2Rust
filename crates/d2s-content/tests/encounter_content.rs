#![cfg(not(target_arch = "wasm32"))]
// Path-included until the integration parent registers `pub mod encounter;`;
// some public accessors are intentionally exercised only by host crates.
#![allow(dead_code)]

//! Typed Normal Act I opening encounter slice tests.
//!
//! Always-on coverage uses a memory provider with synthetic snapshot-shaped
//! JSON (no external files). The committed fixture pins the real provenance
//! digests and byte counts without embedding catalog/media bytes. Native
//! real-snapshot verification is opt-in via `D2RUST_ENCOUNTER_SNAPSHOT_DIR`
//! and `D2RUST_ENCOUNTER_KIT_JSON`.

#[path = "../src/encounter.rs"]
mod encounter;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use d2s_content::canonical::canonical_json;
use d2s_content::error::ContentError;
use d2s_content::pin::ReferencePin;
use d2s_content::sha256_hex;

use encounter::{
    ENCOUNTER_EXTRACTOR, ENCOUNTER_INPUT_SCHEMA, ENCOUNTER_MANIFEST_SCHEMA, ENCOUNTER_RECORD_ID,
    ENCOUNTER_RECORD_TYPE, ENCOUNTER_SCOPE, EncounterSliceManifest, ExactRational,
    MemoryEncounterProvider, MonsterOpeningRow, NormalOpeningEncounterData, SOURCE_HEROES,
    SOURCE_KIT_DESCRIPTOR, SOURCE_MONSTER_CATALOG, SOURCE_TIMINGS, TimingMode, URI_HEROES,
    URI_KIT_DESCRIPTOR, URI_MONSTER_CATALOG, URI_TIMINGS, UnsupportedMechanism, derive_chase_speed,
    derive_radius, derive_walk_speed, import_normal_opening_encounter_text, parse_encounter_input,
};

const COMMITTED_FIXTURE: &str =
    include_str!("../../../fixtures/content/normal-act1-opening.input.json");
const REAL_KIT_JSON: &str =
    "{\n  \"build\": \"20261224.1\",\n  \"commit\": \"b9cdbd537\",\n  \"modules\": 473\n}\n";
const REAL_KIT_SHA256: &str = "310e4febd399bd93f40be89e16d868d3042114190356a5c2653178010852e3a6";

fn reference_json() -> Value {
    json!({
        "product": "D2 Survivors",
        "build": "20261224.1",
        "commit": "b9cdbd537",
        "kit_id": "20261224.1-b9cdbd537-2cb7169d4143",
        "kit_sha256": "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98",
    })
}

#[allow(clippy::too_many_arguments)]
fn monster_row(
    key: &str,
    ai: &str,
    hp: [u32; 2],
    damage_a1: [u32; 2],
    damage_a2: [u32; 2],
    exp: u32,
    speed: [u32; 2],
    group: [u32; 2],
    party: Option<[u32; 2]>,
    size: u32,
    aip: [u32; 8],
    cold_effect: i32,
    poison_resist: Option<u32>,
    minions: Vec<&str>,
) -> Value {
    let (token, flags, sprite) = if key == "fallen1" {
        ("FA", json!(["melee", "demon"]), "fallen1")
    } else {
        ("ZM", json!(["melee", "undead"]), "zombie1")
    };
    let mut value = json!({
        "name": if key == "fallen1" { "Fallen" } else { "Zombie" },
        "base": key,
        "type": if key == "fallen1" { "fallen" } else { "zombie" },
        "token": token,
        "weaponClass": "HTH",
        "level": [1, 36, 67],
        "ai": ai,
        "aip": aip.to_vec(),
        "drain": 100,
        "coldEffect": cold_effect,
        "flags": flags,
        "hp": hp.to_vec(),
        "damage": {
            "A1": damage_a1.to_vec(),
            "A2": damage_a2.to_vec(),
        },
        "exp": exp,
        "speed": speed.to_vec(),
        "group": group.to_vec(),
        "size": size,
        "knock": if key == "fallen1" { "small" } else { "medium" },
        "skills": [],
        "missiles": {},
        "minions": minions,
        "sound": if key == "fallen1" { "fallen" } else { "zombie" },
        "uniqueSound": if key == "fallen1" { "fallen" } else { "zombieunique" },
        "bleed": 1,
        "height": if key == "fallen1" { 1 } else { 3 },
        "sprite": sprite,
    });
    if let Some(party) = party {
        value["party"] = json!(party.to_vec());
    }
    if let Some(poison) = poison_resist {
        value["resist"] = json!({ "poison": poison });
    }
    if key == "zombie1" {
        value["greenBlood"] = json!(true);
    }
    value
}

fn default_catalog() -> Value {
    json!({
        "acts": [],
        "superUniques": {},
        "sounds": {},
        "monsters": {
            "fallen1": monster_row(
                "fallen1",
                "Fallen",
                [1, 4],
                [1, 2],
                [1, 2],
                18,
                [5, 5],
                [2, 3],
                Some([2, 3]),
                2,
                [30, 10, 50, 20, 0, 0, 0, 0],
                -50,
                None,
                vec!["fallen1"],
            ),
            "zombie1": monster_row(
                "zombie1",
                "Zombie",
                [7, 12],
                [1, 3],
                [2, 3],
                33,
                [1, 3],
                [1, 2],
                None,
                2,
                [30, 10, 0, 20, 0, 0, 0, 0],
                -50,
                Some(50),
                vec![],
            ),
        },
    })
}

fn default_timings() -> Value {
    json!({
        "version": 1,
        "looks": {
            "fallen1": {
                "NU": { "framesPerDirection": 20, "fps": 25 },
                "WL": { "framesPerDirection": 10, "fps": 25 },
                "A1": { "framesPerDirection": 10, "fps": 25, "events": { "7": 1 } },
                "A2": { "framesPerDirection": 15, "fps": 25, "events": { "8": 1 } },
                "S1": { "framesPerDirection": 24, "fps": 25 },
                "S2": { "framesPerDirection": 18, "fps": 25 },
                "GH": { "framesPerDirection": 7, "fps": 25 },
                "DT": { "framesPerDirection": 20, "fps": 25 },
                "DD": { "framesPerDirection": 1, "fps": 25 },
            },
            "zombie1": {
                "NU": { "framesPerDirection": 8, "fps": 7.8125 },
                "WL": { "framesPerDirection": 12, "fps": 10.15625 },
                "RN": { "framesPerDirection": 8, "fps": 12.5 },
                "A1": { "framesPerDirection": 16, "fps": 25, "events": { "9": 1 } },
                "A2": { "framesPerDirection": 16, "fps": 25, "events": { "9": 1 } },
                "S1": { "framesPerDirection": 16, "fps": 7.8125 },
                "GH": { "framesPerDirection": 5, "fps": 14.84375 },
                "DT": { "framesPerDirection": 19, "fps": 20.3125 },
                "DD": { "framesPerDirection": 1, "fps": 20.3125 },
            },
        },
    })
}

fn default_classes() -> Value {
    let mode = |frames: u32, width: u32, height: u32, ox: u32, oy: u32, fps: f64| {
        json!({
            "file": "dummy.png",
            "directions": 16,
            "framesPerDirection": frames,
            "frameWidth": width,
            "frameHeight": height,
            "originX": ox,
            "originY": oy,
            "fps": fps,
        })
    };
    json!({
        "sorceress": {
            "NU": mode(8, 88, 91, 44, 84, 12.5),
            "WL": mode(8, 81, 96, 40, 87, 25.0),
            "RN": mode(8, 83, 94, 42, 84, 25.0),
            "GH": mode(8, 88, 96, 44, 89, 25.0),
            "A1": mode(18, 177, 116, 89, 84, 25.0),
            "A2": mode(18, 187, 148, 93, 114, 25.0),
            "SC": mode(14, 106, 114, 53, 107, 25.0),
            "DT": mode(24, 92, 88, 46, 66, 25.0),
        },
    })
}

fn default_kit() -> Value {
    json!({
        "build": "20261224.1",
        "commit": "b9cdbd537",
        "modules": 473,
    })
}

struct Synthetic {
    catalog: Value,
    timings: Value,
    classes: Value,
    kit: Value,
    kit_override_bytes: Option<Vec<u8>>,
    source_mutations: BTreeMap<&'static str, Vec<u8>>,
}

impl Synthetic {
    fn new() -> Self {
        Self {
            catalog: default_catalog(),
            timings: default_timings(),
            classes: default_classes(),
            kit: default_kit(),
            kit_override_bytes: None,
            source_mutations: BTreeMap::new(),
        }
    }

    fn source_bytes(&self) -> BTreeMap<&'static str, Vec<u8>> {
        let mut map = BTreeMap::new();
        map.insert(
            SOURCE_MONSTER_CATALOG,
            self.source_mutations
                .get(SOURCE_MONSTER_CATALOG)
                .cloned()
                .unwrap_or_else(|| self.catalog.to_string().into_bytes()),
        );
        map.insert(
            SOURCE_TIMINGS,
            self.source_mutations
                .get(SOURCE_TIMINGS)
                .cloned()
                .unwrap_or_else(|| self.timings.to_string().into_bytes()),
        );
        map.insert(
            SOURCE_HEROES,
            self.source_mutations
                .get(SOURCE_HEROES)
                .cloned()
                .unwrap_or_else(|| self.classes.to_string().into_bytes()),
        );
        map.insert(
            SOURCE_KIT_DESCRIPTOR,
            self.source_mutations
                .get(SOURCE_KIT_DESCRIPTOR)
                .cloned()
                .unwrap_or_else(|| {
                    self.kit_override_bytes
                        .clone()
                        .unwrap_or_else(|| self.kit.to_string().into_bytes())
                }),
        );
        map
    }

    fn input_value(&self) -> Value {
        let bytes = self.source_bytes();
        let source_entry = |id: &str, kind: &str, uri: &str, part: &str| {
            let data = &bytes[id];
            json!({
                "id": id,
                "kind": kind,
                "uri": uri,
                "sha256": sha256_hex(data),
                "bytes": data.len(),
                "provenance_part": part,
            })
        };
        json!({
            "schema": ENCOUNTER_INPUT_SCHEMA,
            "mode": "normalize",
            "description": "Synthetic memory-provider test opening slice",
            "reference": reference_json(),
            "require_build_match": true,
            "sources": [
                source_entry(SOURCE_MONSTER_CATALOG, "reference-json", URI_MONSTER_CATALOG, "Monsters"),
                source_entry(SOURCE_TIMINGS, "reference-json", URI_TIMINGS, "Units"),
                source_entry(SOURCE_HEROES, "reference-json", URI_HEROES, "Heroes"),
                source_entry(SOURCE_KIT_DESCRIPTOR, "kit-descriptor", URI_KIT_DESCRIPTOR, "build_pin"),
            ],
            "records": [
                {
                    "id": ENCOUNTER_RECORD_ID,
                    "type": ENCOUNTER_RECORD_TYPE,
                    "extractor": ENCOUNTER_EXTRACTOR,
                    "sources": [
                        SOURCE_KIT_DESCRIPTOR,
                        SOURCE_HEROES,
                        SOURCE_MONSTER_CATALOG,
                        SOURCE_TIMINGS,
                    ],
                    "args": {
                        "class_id": "sorceress",
                        "monster_keys": ["fallen1", "zombie1"],
                        "scope": ENCOUNTER_SCOPE,
                    },
                }
            ],
        })
    }

    fn import_with(
        &self,
        mutate: impl FnOnce(&mut Value),
    ) -> Result<EncounterSliceManifest, ContentError> {
        let bytes = self.source_bytes();
        let mut input = self.input_value();
        mutate(&mut input);
        let text = input.to_string();
        let mut provider = MemoryEncounterProvider::new();
        provider.insert_reference_json(URI_MONSTER_CATALOG, bytes[SOURCE_MONSTER_CATALOG].clone());
        provider.insert_reference_json(URI_TIMINGS, bytes[SOURCE_TIMINGS].clone());
        provider.insert_reference_json(URI_HEROES, bytes[SOURCE_HEROES].clone());
        provider.insert_kit_descriptor(URI_KIT_DESCRIPTOR, bytes[SOURCE_KIT_DESCRIPTOR].clone());
        import_normal_opening_encounter_text(&text, &provider)
    }

    fn import(&self) -> Result<EncounterSliceManifest, ContentError> {
        self.import_with(|_| {})
    }
}

fn error_code(result: Result<EncounterSliceManifest, ContentError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected failure, import succeeded"),
        Err(error) => error.code(),
    }
}

fn sample_row<'a>(data: &'a NormalOpeningEncounterData, key: &str) -> &'a MonsterOpeningRow {
    data.monsters
        .iter()
        .find(|row| row.logical_key == key)
        .expect("expected monster row")
}

#[test]
fn committed_fixture_pins_real_snapshot_provenance_without_external_paths() {
    let input = parse_encounter_input(COMMITTED_FIXTURE).expect("fixture must parse");
    assert_eq!(input.reference(), &ReferencePin::pinned());
    assert_eq!(input.reference().build(), "20261224.1");
    assert!(input.require_build_match());
    assert_eq!(input.sources().len(), 4);
    let expected = [
        (
            SOURCE_MONSTER_CATALOG,
            "reference-json",
            URI_MONSTER_CATALOG,
            "08115ef44c636c395b7b98c602afd1c23734cb6114ce6e1aa0516d3e51ae81ea",
            1_373_770u64,
            "Monsters",
        ),
        (
            SOURCE_TIMINGS,
            "reference-json",
            URI_TIMINGS,
            "c70e05609781bab14c7dd6b4355c65b63a4478d41e9b7c54e3fa90a48bac51ba",
            240_876u64,
            "Units",
        ),
        (
            SOURCE_HEROES,
            "reference-json",
            URI_HEROES,
            "0a588a7bdcf69889334b808a8719b7c906acf3831fb51d9c46dd9592a406a617",
            176_858u64,
            "Heroes",
        ),
        (
            SOURCE_KIT_DESCRIPTOR,
            "kit-descriptor",
            URI_KIT_DESCRIPTOR,
            REAL_KIT_SHA256,
            71u64,
            "build_pin",
        ),
    ];
    for (index, (id, kind, uri, sha, bytes, part)) in expected.iter().enumerate() {
        let source = &input.sources()[index];
        assert_eq!(source.id().as_str(), *id);
        assert_eq!(source.kind().as_str(), *kind);
        assert_eq!(source.uri().as_str(), *uri);
        assert_eq!(source.sha256().as_str(), *sha);
        assert_eq!(source.bytes(), *bytes);
        assert_eq!(source.provenance_part(), *part);
    }
    let record = input.record();
    assert_eq!(record.id().as_str(), ENCOUNTER_RECORD_ID);
    assert_eq!(record.record_type(), ENCOUNTER_RECORD_TYPE);
    assert_eq!(record.extractor(), ENCOUNTER_EXTRACTOR);
    assert_eq!(record.class_id().as_str(), "sorceress");
    assert_eq!(record.monster_keys(), ["fallen1", "zombie1"]);
    assert_eq!(record.scope(), ENCOUNTER_SCOPE);
    for forbidden in [
        "/Users/",
        "/Applications",
        "file://",
        "Library/Application Support",
        ".gz",
        ".png",
        "modules.json",
    ] {
        assert!(
            !COMMITTED_FIXTURE.contains(forbidden),
            "committed fixture must not contain {forbidden:?}"
        );
    }
    // The 71-byte kit descriptor literal matches the pinned snapshot
    // provenance build_pin.kit_sha256 and the fixture's declared digest.
    assert_eq!(sha256_hex(REAL_KIT_JSON.as_bytes()), REAL_KIT_SHA256);
    assert_eq!(REAL_KIT_JSON.len(), 71);
}

#[test]
fn synthetic_memory_import_matches_required_opening_slice() {
    let synthetic = Synthetic::new();
    let manifest = synthetic.import().expect("synthetic import must succeed");
    manifest.require_verified().expect("manifest validates");
    assert_eq!(manifest.reference(), &ReferencePin::pinned());
    assert_eq!(manifest.sources().len(), 4);
    assert_eq!(manifest.records().len(), 1);
    let record = manifest.record(ENCOUNTER_RECORD_ID).expect("record exists");
    assert_eq!(record.id().as_str(), ENCOUNTER_RECORD_ID);
    assert_eq!(record.record_type(), ENCOUNTER_RECORD_TYPE);
    assert_eq!(record.compute_hash().unwrap(), *record.record_hash());
    let synthetic_bytes = synthetic.source_bytes();
    for (source, (id, bytes)) in manifest.sources().iter().zip([
        (
            SOURCE_KIT_DESCRIPTOR,
            synthetic_bytes[SOURCE_KIT_DESCRIPTOR].as_slice(),
        ),
        (SOURCE_HEROES, synthetic_bytes[SOURCE_HEROES].as_slice()),
        (
            SOURCE_MONSTER_CATALOG,
            synthetic_bytes[SOURCE_MONSTER_CATALOG].as_slice(),
        ),
        (SOURCE_TIMINGS, synthetic_bytes[SOURCE_TIMINGS].as_slice()),
    ]) {
        assert_eq!(source.id().as_str(), id);
        source.verify_bytes(bytes).expect("source bytes verify");
    }
    assert_eq!(
        record
            .source_refs()
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        [
            SOURCE_KIT_DESCRIPTOR,
            SOURCE_HEROES,
            SOURCE_MONSTER_CATALOG,
            SOURCE_TIMINGS
        ]
    );
    let data = record.data();
    assert_eq!(data.scope, ENCOUNTER_SCOPE);
    assert_eq!(data.class_id.as_str(), "sorceress");
    assert_eq!(data.kit_modules, 473);
    assert_eq!(
        data.unsupported,
        UnsupportedMechanism::ALL.to_vec(),
        "director/spawn and excluded mechanisms must stay explicitly typed unsupported"
    );
    assert!(data.unsupported.contains(&UnsupportedMechanism::Director));
    assert!(
        data.unsupported
            .contains(&UnsupportedMechanism::SpawnArtifact)
    );
    assert!(
        data.unsupported
            .contains(&UnsupportedMechanism::HitMissFormula)
    );

    let hero = &data.hero;
    assert_eq!(hero.facing_directions, 16);
    assert_eq!(hero.initial_facing, [1, 0]);
    assert_eq!(hero.base_speed, 150);
    assert_eq!(hero.body_radius, 12);
    assert_eq!(hero.pickup_radius, 70);
    assert_eq!(hero.mana_display_baseline, 35);
    assert!(!hero.mana_cast_spend);
    assert_eq!(hero.xp_thresholds.len(), 2);
    assert_eq!(hero.xp_thresholds[0].level, 1);
    assert_eq!(hero.xp_thresholds[0].xp_to_next, 5);
    assert_eq!(hero.xp_thresholds[1].level, 2);
    assert_eq!(hero.xp_thresholds[1].xp_to_next, 9);
    assert_eq!(hero.run_stride.as_str(), "12.7");
    assert_eq!(hero.run_stride.fraction_string(), "127/10");
    assert_eq!(hero.cast_time_seconds.as_str(), "0.4");
    assert_eq!(hero.cast_time_seconds.fraction_string(), "2/5");
    assert_eq!(hero.mode_bindings.idle, "NU");
    assert_eq!(hero.mode_bindings.run, "RN");
    assert_eq!(hero.mode_bindings.cast, "SC");
    assert_eq!(hero.mode_bindings.death, "DT");
    assert!(hero.unavailable_animation_metadata.is_empty());
    let hero_mode = |name: &str| {
        hero.modes
            .iter()
            .find(|mode| mode.mode == name)
            .unwrap_or_else(|| panic!("missing hero mode {name}"))
    };
    for mode in hero.modes.iter() {
        assert_eq!(mode.directions, 16);
        assert!(mode.fps.is_positive());
    }
    assert_eq!(hero_mode("NU").frames_per_direction, 8);
    assert_eq!(hero_mode("NU").fps.as_str(), "12.5");
    assert_eq!(hero_mode("RN").frames_per_direction, 8);
    assert_eq!(hero_mode("RN").fps.as_str(), "25");
    assert_eq!(hero_mode("SC").frames_per_direction, 14);
    assert_eq!(hero_mode("SC").fps.as_str(), "25");

    let fallen = sample_row(data, "fallen1");
    assert_eq!(fallen.ai_name, "Fallen");
    assert_eq!(fallen.level_normal, 1);
    assert_eq!(fallen.hp_raw, [1, 4]);
    assert_eq!(fallen.life, 10);
    assert_eq!(fallen.radius.as_str(), "11");
    assert_eq!(fallen.radius.fraction_string(), "11");
    assert_eq!(fallen.size, 2);
    assert!(!fallen.stationary);
    assert_eq!(fallen.exp_raw, 18);
    assert_eq!(fallen.xp, 1);
    assert_eq!(fallen.cold_effect_percent, -50);
    assert_eq!(fallen.poison_resist_percent, 0);
    assert_eq!(fallen.aip, [30, 10, 50, 20, 0, 0, 0, 0]);
    assert_eq!(fallen.melee_aip_index, Some(3));
    assert_eq!(fallen.melee_chance_percent, 50);
    assert_eq!(fallen.speed_raw, [5, 5]);
    assert_eq!(fallen.walk_speed, 90);
    assert_eq!(fallen.chase_speed, 90);
    assert_eq!(fallen.damage_raw.a1, [1, 2]);
    assert_eq!(fallen.damage_raw.a2, [1, 2]);
    assert_eq!(fallen.damage_units.a1.as_str(), "4.5");
    assert_eq!(fallen.damage_units.a1.fraction_string(), "9/2");
    assert_eq!(fallen.damage_units.a2.as_str(), "4.5");
    assert_eq!(fallen.raw_group, [2, 3]);
    assert_eq!(fallen.group, [1, 1]);
    assert_eq!(fallen.party, [2, 3]);
    assert!(fallen.group_lone_override);
    assert_eq!(fallen.timings.unavailable_modes, ["RN"]);
    assert!(fallen.timings.rn.is_none());
    for (name, mode) in [
        ("NU", TimingMode::Nu),
        ("WL", TimingMode::Wl),
        ("GH", TimingMode::Gh),
        ("DT", TimingMode::Dt),
    ] {
        let timing = match mode {
            TimingMode::Nu => fallen.timings.nu.as_ref(),
            TimingMode::Wl => fallen.timings.wl.as_ref(),
            TimingMode::Gh => fallen.timings.gh.as_ref(),
            TimingMode::Dt => fallen.timings.dt.as_ref(),
            _ => unreachable!(),
        }
        .unwrap_or_else(|| panic!("missing fallen mode {name}"));
        assert!(timing.events.is_empty());
    }
    assert_eq!(fallen.timings.nu.as_ref().unwrap().frames_per_direction, 20);
    assert_eq!(fallen.timings.nu.as_ref().unwrap().fps.as_str(), "25");
    assert_eq!(fallen.timings.wl.as_ref().unwrap().frames_per_direction, 10);
    assert_eq!(fallen.timings.gh.as_ref().unwrap().frames_per_direction, 7);
    assert_eq!(fallen.timings.dt.as_ref().unwrap().frames_per_direction, 20);
    let fallen_a1 = fallen.timings.a1.as_ref().unwrap();
    assert_eq!(fallen_a1.frames_per_direction, 10);
    assert_eq!(fallen_a1.fps.as_str(), "25");
    assert_eq!(fallen_a1.events.len(), 1);
    assert_eq!(fallen_a1.events[0].frame, 7);
    assert_eq!(fallen_a1.events[0].count, 1);
    let fallen_a2 = fallen.timings.a2.as_ref().unwrap();
    assert_eq!(fallen_a2.frames_per_direction, 15);
    assert_eq!(fallen_a2.fps.as_str(), "25");
    assert_eq!(fallen_a2.events.len(), 1);
    assert_eq!(fallen_a2.events[0].frame, 8);

    let zombie = sample_row(data, "zombie1");
    assert_eq!(zombie.ai_name, "Zombie");
    assert_eq!(zombie.level_normal, 1);
    assert_eq!(zombie.hp_raw, [7, 12]);
    assert_eq!(zombie.life, 38);
    assert_eq!(zombie.radius.as_str(), "11");
    assert_eq!(zombie.size, 2);
    assert!(!zombie.stationary);
    assert_eq!(zombie.exp_raw, 33);
    assert_eq!(zombie.xp, 2);
    assert_eq!(zombie.cold_effect_percent, -50);
    assert_eq!(zombie.poison_resist_percent, 50);
    assert_eq!(zombie.aip, [30, 10, 0, 20, 0, 0, 0, 0]);
    assert_eq!(zombie.melee_aip_index, None);
    assert_eq!(zombie.melee_chance_percent, 100);
    assert_eq!(zombie.speed_raw, [1, 3]);
    assert_eq!(zombie.walk_speed, 34);
    assert_eq!(zombie.chase_speed, 62);
    assert_eq!(zombie.damage_raw.a1, [1, 3]);
    assert_eq!(zombie.damage_raw.a2, [2, 3]);
    assert_eq!(zombie.damage_units.a1.as_str(), "6");
    assert_eq!(zombie.damage_units.a1.fraction_string(), "6");
    assert_eq!(zombie.damage_units.a2.as_str(), "7.5");
    assert_eq!(zombie.damage_units.a2.fraction_string(), "15/2");
    assert_eq!(zombie.raw_group, [1, 2]);
    assert_eq!(zombie.group, [1, 2]);
    assert_eq!(zombie.party, [0, 0]);
    assert!(!zombie.group_lone_override);
    assert!(zombie.timings.unavailable_modes.is_empty());
    let zombie_nu = zombie.timings.nu.as_ref().unwrap();
    assert_eq!(zombie_nu.frames_per_direction, 8);
    assert_eq!(zombie_nu.fps.as_str(), "7.8125");
    assert_eq!(zombie_nu.fps.fraction_string(), "125/16");
    let zombie_wl = zombie.timings.wl.as_ref().unwrap();
    assert_eq!(zombie_wl.frames_per_direction, 12);
    assert_eq!(zombie_wl.fps.as_str(), "10.15625");
    assert_eq!(zombie_wl.fps.fraction_string(), "325/32");
    let zombie_rn = zombie.timings.rn.as_ref().unwrap();
    assert_eq!(zombie_rn.frames_per_direction, 8);
    assert_eq!(zombie_rn.fps.as_str(), "12.5");
    let zombie_gh = zombie.timings.gh.as_ref().unwrap();
    assert_eq!(zombie_gh.frames_per_direction, 5);
    assert_eq!(zombie_gh.fps.as_str(), "14.84375");
    assert_eq!(zombie_gh.fps.fraction_string(), "475/32");
    let zombie_dt = zombie.timings.dt.as_ref().unwrap();
    assert_eq!(zombie_dt.frames_per_direction, 19);
    assert_eq!(zombie_dt.fps.as_str(), "20.3125");
    assert_eq!(zombie_dt.fps.fraction_string(), "325/16");
    for timing in [
        zombie.timings.a1.as_ref().unwrap(),
        zombie.timings.a2.as_ref().unwrap(),
    ] {
        assert_eq!(timing.frames_per_direction, 16);
        assert_eq!(timing.fps.as_str(), "25");
        assert_eq!(timing.events.len(), 1);
        assert_eq!(timing.events[0].frame, 9);
        assert_eq!(timing.events[0].count, 1);
    }

    // Manifest canonical JSON hashes use the shared canonicalizer and the
    // documented portable content hash shape (source URIs excluded).
    let canonical = manifest.to_canonical_json().expect("canonical JSON");
    let expected_canonical = canonical_json(&manifest.to_json_value()).unwrap();
    assert_eq!(canonical, expected_canonical);
    assert_eq!(
        manifest.content_hash().as_str(),
        manifest.recompute_content_hash().unwrap().as_str()
    );
    let mut hash_input = serde_json::Map::new();
    hash_input.insert("reference".to_owned(), manifest.reference().to_json_value());
    let source_values = manifest
        .sources()
        .iter()
        .map(|source| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".to_owned(), json!(source.id().as_str()));
            obj.insert("kind".to_owned(), json!(source.kind().as_str()));
            obj.insert("sha256".to_owned(), json!(source.sha256().as_str()));
            obj.insert("bytes".to_owned(), json!(source.bytes()));
            obj.insert(
                "provenance_part".to_owned(),
                json!(source.provenance_part()),
            );
            Value::Object(obj)
        })
        .collect();
    hash_input.insert("sources".to_owned(), Value::Array(source_values));
    hash_input.insert(
        "records".to_owned(),
        json!(manifest.to_json_value()["records"].clone()),
    );
    let independent = sha256_hex(
        canonical_json(&Value::Object(hash_input))
            .unwrap()
            .as_bytes(),
    );
    assert_eq!(manifest.content_hash().as_str(), independent);

    // Manifest JSON round trip (strict duplicate key rejection included).
    let reparsed = EncounterSliceManifest::parse_json(&manifest.to_canonical_json_line().unwrap())
        .expect("manifest round trip");
    assert_eq!(reparsed, manifest);
    assert_eq!(
        reparsed.to_json_value()["schema"],
        Value::String(ENCOUNTER_MANIFEST_SCHEMA.to_owned())
    );
}

#[test]
fn synthetic_import_derives_formulas_from_changed_raw_rows() {
    let mut synthetic = Synthetic::new();
    let catalog = synthetic.catalog.as_object_mut().unwrap();
    let monsters = catalog
        .get_mut("monsters")
        .unwrap()
        .as_object_mut()
        .unwrap();
    monsters.insert(
        "fallen1".to_owned(),
        monster_row(
            "fallen1",
            "Fallen",
            [2, 5], // life = 4 * 3.5 = 14
            [2, 4], // damage = 3 * 3 = 9
            [1, 1], // damage = 3 * 1 = 3
            27,     // xp = round(27/18) = round(1.5) = 2
            [2, 5], // walk 20+28=48, chase 20+70=90
            [3, 4], // lone override still [1,1]
            Some([1, 1]),
            3, // radius = max(8, 3 * 5.5) = 16.5 = 33/2 (exact, no rounding)
            [30, 10, 75, 20, 0, 0, 0, 0],
            -40,
            None,
            vec![],
        ),
    );
    monsters.insert(
        "zombie1".to_owned(),
        monster_row(
            "zombie1",
            "Zombie",
            [1, 3], // life = 8
            [2, 2], // damage = 6
            [3, 4], // damage = 10.5
            45,     // xp = round(2.5) = 3
            [0, 4], // walk 20, chase 76
            [0, 0], // raw group zero falls back to [1,1]
            None,
            4, // radius = 22
            [0, 0, 0, 0, 0, 0, 0, 0],
            -50,
            Some(25),
            vec![],
        ),
    );
    let manifest = synthetic.import().expect("changed raw rows must derive");
    let data = manifest.records()[0].data();
    let fallen = sample_row(data, "fallen1");
    assert_eq!(fallen.hp_raw, [2, 5]);
    assert_eq!(fallen.life, 14);
    assert_eq!(fallen.damage_units.a1.as_str(), "9");
    assert_eq!(fallen.damage_units.a1.fraction_string(), "9");
    assert_eq!(fallen.damage_units.a2.as_str(), "3");
    assert_eq!(fallen.xp, 2);
    assert_eq!(fallen.walk_speed, 48);
    assert_eq!(fallen.chase_speed, 90);
    assert_eq!(fallen.radius.as_str(), "16.5");
    assert_eq!(fallen.radius.fraction_string(), "33/2");
    assert_eq!(fallen.radius.numerator(), 33);
    assert_eq!(fallen.radius.denominator(), 2);
    assert_eq!(fallen.melee_chance_percent, 75);
    assert_eq!(fallen.cold_effect_percent, -40);
    assert_eq!(fallen.group, [1, 1]);
    assert_eq!(fallen.raw_group, [3, 4]);
    let zombie = sample_row(data, "zombie1");
    assert_eq!(zombie.life, 8);
    assert_eq!(zombie.damage_units.a1.as_str(), "6");
    assert_eq!(zombie.damage_units.a2.as_str(), "10.5");
    assert_eq!(zombie.damage_units.a2.fraction_string(), "21/2");
    assert_eq!(zombie.xp, 3);
    assert_eq!(zombie.walk_speed, 20);
    assert_eq!(zombie.chase_speed, 76);
    assert_eq!(zombie.radius.as_str(), "22");
    assert_eq!(zombie.radius.fraction_string(), "22");
    assert_eq!(zombie.poison_resist_percent, 25);
    assert_eq!(zombie.group, [1, 1]);
    assert_eq!(zombie.raw_group, [0, 0]);
    assert_eq!(zombie.melee_chance_percent, 100);

    // Odd-size rational radius codec: canonical JSON writes the exact
    // rational string and parses/reverses without rounding.
    let canonical = manifest.to_canonical_json_line().unwrap();
    let reparsed = EncounterSliceManifest::parse_json(&canonical).unwrap();
    assert_eq!(reparsed, manifest);
    let value = manifest.to_json_value();
    assert_eq!(
        value["records"][0]["data"]["monsters"][0]["radius"],
        Value::String("16.5".to_owned())
    );
    assert_eq!(
        EncounterSliceManifest::from_json_value(&value).unwrap(),
        manifest
    );

    let mut malformed_radius = value.clone();
    malformed_radius["records"][0]["data"]["monsters"][0]["radius"] =
        Value::String("17".to_owned());
    let error = EncounterSliceManifest::from_json_value(&malformed_radius).unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");
    let mut numeric_radius = value;
    numeric_radius["records"][0]["data"]["monsters"][0]["radius"] = json!(16.5);
    let error = EncounterSliceManifest::from_json_value(&numeric_radius).unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");
}

#[test]
fn radius_formula_preserves_fraction_without_rounding() {
    let one = derive_radius(1).unwrap();
    assert_eq!(one.as_str(), "8");
    assert_eq!(one.fraction_string(), "8");
    let two = derive_radius(2).unwrap();
    assert_eq!(two.as_str(), "11");
    assert_eq!(two.fraction_string(), "11");
    let three = derive_radius(3).unwrap();
    assert_eq!(three.as_str(), "16.5");
    assert_eq!(three.fraction_string(), "33/2");
    assert_eq!(three.numerator(), 33);
    assert_eq!(three.denominator(), 2);
    // A later Q16 conversion can represent the half exactly.
    let q16 = three.numerator() * (1_i64 << 16);
    assert_eq!(q16 % three.denominator() as i64, 0);
    assert_eq!(q16 / three.denominator() as i64, 1_081_344);
    assert_eq!(derive_radius(4).unwrap().as_str(), "22");
    assert_eq!(derive_radius(32).unwrap().as_str(), "176");
    assert!(derive_radius(0).is_err());
}

#[test]
fn stationary_flag_normalizes_both_speeds_without_changing_other_facts() {
    let baseline = Synthetic::new().import().unwrap();
    let baseline_data = baseline.records()[0].data();
    let baseline_fallen = sample_row(baseline_data, "fallen1");
    let baseline_zombie = sample_row(baseline_data, "zombie1");
    assert!(!baseline_fallen.stationary);
    assert!(!baseline_zombie.stationary);

    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]["fallen1"]["flags"] = json!(["melee", "demon", "stationary"]);
    synthetic.catalog["monsters"]["zombie1"]["flags"] = json!(["melee", "undead", "stationary"]);
    let manifest = synthetic.import().unwrap();
    let data = manifest.records()[0].data();
    for (key, baseline) in [("fallen1", baseline_fallen), ("zombie1", baseline_zombie)] {
        let row = sample_row(data, key);
        assert!(row.stationary);
        assert_eq!(row.walk_speed, 0);
        assert_eq!(row.chase_speed, 0);
        assert_eq!(row.speed_raw, baseline.speed_raw);
        assert_eq!(row.hp_raw, baseline.hp_raw);
        assert_eq!(row.life, baseline.life);
        assert_eq!(row.radius, baseline.radius);
        assert_eq!(row.size, baseline.size);
        assert_eq!(row.exp_raw, baseline.exp_raw);
        assert_eq!(row.xp, baseline.xp);
        assert_eq!(row.cold_effect_percent, baseline.cold_effect_percent);
        assert_eq!(row.poison_resist_percent, baseline.poison_resist_percent);
        assert_eq!(row.aip, baseline.aip);
        assert_eq!(row.melee_aip_index, baseline.melee_aip_index);
        assert_eq!(row.melee_chance_percent, baseline.melee_chance_percent);
        assert_eq!(row.damage_raw, baseline.damage_raw);
        assert_eq!(row.damage_units, baseline.damage_units);
        assert_eq!(row.raw_group, baseline.raw_group);
        assert_eq!(row.group, baseline.group);
        assert_eq!(row.party, baseline.party);
        assert_eq!(row.group_lone_override, baseline.group_lone_override);
        assert_eq!(row.timings, baseline.timings);
    }
    assert_eq!(derive_walk_speed(true, 5).unwrap(), 0);
    assert_eq!(derive_chase_speed(true, 1, 3).unwrap(), 0);
    assert_eq!(derive_walk_speed(false, 5).unwrap(), 90);
    assert_eq!(derive_chase_speed(false, 1, 3).unwrap(), 62);
}

#[test]
fn fps_bounds_compare_without_i64_overflow_and_preserve_exact_decimals() {
    let mut high = Synthetic::new();
    high.timings["looks"]["fallen1"]["NU"]["fps"] = json!(0.1234567890123457);
    high.timings["looks"]["fallen1"]["S1"]["fps"] = json!(0.1234567890123457);
    let manifest = high.import().unwrap();
    let fallen = sample_row(manifest.records()[0].data(), "fallen1");
    let fps = &fallen.timings.nu.as_ref().unwrap().fps;
    assert_eq!(fps.as_str(), "0.1234567890123457");
    assert_eq!(fps.fraction_string(), "1234567890123457/10000000000000000");

    let mut invalid = Synthetic::new();
    invalid.timings["looks"]["zombie1"]["NU"]["fps"] = json!(1000.0000000000001);
    let error = invalid.import().unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");

    let mut invalid_extra = Synthetic::new();
    invalid_extra.timings["looks"]["fallen1"]["S1"]["fps"] = json!(1000.0000000000001);
    let error = invalid_extra.import().unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");
}

#[test]
fn rejects_nested_nightmare_duplicate_and_malformed_source_json() {
    let mut synthetic = Synthetic::new();
    let catalog_text = synthetic.catalog.to_string();
    let nested = catalog_text.replacen(
        "\"sprite\":\"zombie1\"",
        "\"sprite\":\"zombie1\",\"nightmare\":{\"hp\":[1,2],\"hp\":[3,4]}",
        1,
    );
    assert_ne!(nested, catalog_text);
    synthetic
        .source_mutations
        .insert(SOURCE_MONSTER_CATALOG, nested.into_bytes());
    assert_eq!(error_code(synthetic.import()), "DUPLICATE");

    let mut malformed = Synthetic::new();
    malformed
        .source_mutations
        .insert(SOURCE_MONSTER_CATALOG, b"{\"acts\":[".to_vec());
    assert_eq!(error_code(malformed.import()), "SOURCE_JSON_INVALID");
}

#[test]
fn exact_rational_reduces_i64_min_and_adjacent_extremes_without_sign_wrap() {
    // Regression: common factor 2^63 used to wrap negative and turn
    // i64::MIN / 2^63 into positive 1 instead of exact -1.
    let min_over_two63 = ExactRational::from_ratio(i64::MIN, 1u64 << 63).unwrap();
    assert_eq!(min_over_two63.numerator(), -1);
    assert_eq!(min_over_two63.denominator(), 1);
    assert_eq!(min_over_two63.as_str(), "-1");
    assert_eq!(min_over_two63.fraction_string(), "-1");

    // Adjacent minimum and maximum signs/values with small common factors.
    let min_over_two62 = ExactRational::from_ratio(i64::MIN, 1u64 << 62).unwrap();
    assert_eq!(min_over_two62.as_str(), "-2");
    assert_eq!(min_over_two62.fraction_string(), "-2");
    let min_over_two = ExactRational::from_ratio(i64::MIN, 2).unwrap();
    assert_eq!(min_over_two.as_str(), "-4611686018427387904");
    assert_eq!(min_over_two.fraction_string(), "-4611686018427387904");
    let min_plus_one = ExactRational::from_ratio(i64::MIN + 1, 1).unwrap();
    assert_eq!(min_plus_one.as_str(), "-9223372036854775807");
    let min_plus_one_over_two = ExactRational::from_ratio(i64::MIN + 1, 2).unwrap();
    assert_eq!(min_plus_one_over_two.as_str(), "-4611686018427387903.5");
    assert_eq!(
        min_plus_one_over_two.fraction_string(),
        "-9223372036854775807/2"
    );
    let max_over_two = ExactRational::from_ratio(i64::MAX, 2).unwrap();
    assert_eq!(max_over_two.as_str(), "4611686018427387903.5");
    assert_eq!(max_over_two.fraction_string(), "9223372036854775807/2");

    // Exact rational ordering remains sign-correct at the reduced minimum.
    let negative_two = ExactRational::from_ratio(-2, 1).unwrap();
    let negative_one = min_over_two63;
    let zero = ExactRational::from_ratio(0, 1).unwrap();
    let positive_half = ExactRational::from_ratio(1, 2).unwrap();
    assert!(negative_two < negative_one);
    assert!(negative_one < zero);
    assert!(zero < positive_half);
    assert!(min_over_two < negative_one);
    assert!(min_over_two < positive_half);
    assert_eq!(negative_one, ExactRational::from_ratio(-1, 1).unwrap());
}

#[test]
fn exact_rational_roundtrips_reduced_large_halves_and_min_cases() {
    // The producer's canonical decimal can have an unreduced numerator
    // beyond i64 (e.g. 2 * i64::MIN+1 over 2 -> 10x numerator); parsing
    // must reduce in widened arithmetic first, then downcast exactly.
    let min_plus_one_over_two = ExactRational::from_ratio(i64::MIN + 1, 2).unwrap();
    assert_eq!(min_plus_one_over_two.as_str(), "-4611686018427387903.5");
    assert_eq!(
        min_plus_one_over_two.fraction_string(),
        "-9223372036854775807/2"
    );
    let parsed_min_plus_one =
        ExactRational::parse_decimal_str("-4611686018427387903.5", "rational")
            .expect("canonical reduced minimum half must parse");
    assert_eq!(parsed_min_plus_one, min_plus_one_over_two);

    let max_over_two = ExactRational::from_ratio(i64::MAX, 2).unwrap();
    assert_eq!(max_over_two.as_str(), "4611686018427387903.5");
    assert_eq!(max_over_two.fraction_string(), "9223372036854775807/2");
    let parsed_max = ExactRational::parse_decimal_str("4611686018427387903.5", "rational")
        .expect("canonical reduced maximum half must parse");
    assert_eq!(parsed_max, max_over_two);

    // Large odd numerators with denominators that require pre-reduction.
    for numerator in [
        127i64,
        255,
        (1i64 << 32) + 1,
        (1i64 << 62) + 1,
        i64::MAX,
        -127,
        -((1i64 << 32) + 1),
        -((1i64 << 62) + 1),
        i64::MIN + 1,
    ] {
        for denominator in [1u64, 2, 10, 128, 2u64.pow(62), 1u64 << 63] {
            let Ok(value) = ExactRational::from_ratio(numerator, denominator) else {
                // Extreme denominator scales that exceed the formatter's
                // bounded integer are rejected by the constructor itself.
                continue;
            };
            let parsed = ExactRational::parse_decimal_str(value.as_str(), "rational")
                .unwrap_or_else(|error| {
                    panic!(
                        "canonical value {value:?} (from {numerator}/{denominator}) must parse: {error}"
                    )
                });
            assert_eq!(
                parsed, value,
                "roundtrip mismatch for {numerator}/{denominator}"
            );
            assert_eq!(parsed.as_str(), value.as_str());
            assert_eq!(parsed.fraction_string(), value.fraction_string());
        }
    }

    // Minimum and maximum integer/half boundaries, including all powers of
    // two and ten denominators that stay canonical.
    for numerator in [
        i64::MIN,
        i64::MIN + 1,
        i64::MIN + 2,
        -(1i64 << 62) - 1,
        -(1i64 << 62),
        -1,
        1,
        2,
        1i64 << 62,
        (1i64 << 62) + 1,
        i64::MAX - 1,
        i64::MAX,
    ] {
        for denominator in [1u64, 2, 4, 5, 10, 16, 2u64.pow(62), 1u64 << 63] {
            let Ok(value) = ExactRational::from_ratio(numerator, denominator) else {
                continue;
            };
            let parsed = ExactRational::parse_decimal_str(value.as_str(), "rational")
                .unwrap_or_else(|error| panic!("canonical {value:?} must parse: {error}"));
            assert_eq!(
                parsed, value,
                "boundary roundtrip {numerator}/{denominator}"
            );
        }
    }

    // Reduced values that genuinely do not fit i64 stay typed failures (no
    // panic, no downcast wraparound), and non-canonical grammar stays strict.
    for text in [
        "9223372036854775808",
        "-9223372036854775808.5",
        "9223372036854775807.5",
        "99999999999999999999999999999999",
        "-99999999999999999999999999999999",
    ] {
        assert!(
            ExactRational::parse_decimal_str(text, "rational").is_err(),
            "out-of-range value {text} must fail typed"
        );
    }
    for text in [
        "+1", ".5", "5.", "1..2", "00", "-0", "-0.0", "1e2", "1E2", " 1", "1 ", "--1",
    ] {
        assert!(
            ExactRational::parse_decimal_str(text, "rational").is_err(),
            "non-canonical grammar {text:?} must be rejected"
        );
    }
    assert_eq!(
        ExactRational::parse_decimal_str("-9223372036854775808", "rational")
            .unwrap()
            .as_str(),
        "-9223372036854775808"
    );
    assert_eq!(
        ExactRational::from_ratio(i64::MIN, 1).unwrap().as_str(),
        "-9223372036854775808"
    );
}

#[test]
fn exact_rational_parsing_and_rejections() {
    assert_eq!(ExactRational::from_ratio(9, 2).unwrap().as_str(), "4.5");
    assert_eq!(
        ExactRational::parse_decimal_str("7.8125", "fps")
            .unwrap()
            .fraction_string(),
        "125/16"
    );
    assert_eq!(
        ExactRational::parse_decimal_str("25", "fps")
            .unwrap()
            .as_str(),
        "25"
    );
    assert!(ExactRational::from_ratio(1, 3).is_err());
    assert!(ExactRational::parse_decimal_str("07.5", "fps").is_err());
    assert!(ExactRational::parse_decimal_str("7.50", "fps").is_err());
    assert!(ExactRational::parse_decimal_str("7.5e0", "fps").is_err());
    assert!(ExactRational::parse_decimal_str("4.5", "fps").is_ok());
}

#[test]
fn rejects_duplicate_keys_in_input_and_sources() {
    let synthetic = Synthetic::new();
    // Duplicate JSON object key in input spec text.
    let mut input_text = synthetic.input_value().to_string();
    input_text = input_text.replacen(
        "\"require_build_match\":true",
        "\"require_build_match\":true,\"require_build_match\":true",
        1,
    );
    let bytes = synthetic.source_bytes();
    let mut provider = MemoryEncounterProvider::new();
    provider.insert_reference_json(URI_MONSTER_CATALOG, bytes[SOURCE_MONSTER_CATALOG].clone());
    provider.insert_reference_json(URI_TIMINGS, bytes[SOURCE_TIMINGS].clone());
    provider.insert_reference_json(URI_HEROES, bytes[SOURCE_HEROES].clone());
    provider.insert_kit_descriptor(URI_KIT_DESCRIPTOR, bytes[SOURCE_KIT_DESCRIPTOR].clone());
    let error = import_normal_opening_encounter_text(&input_text, &provider).unwrap_err();
    assert_eq!(error.code(), "DUPLICATE");

    // Duplicate JSON key in a source document.
    let mut duplicate_source = Synthetic::new();
    let raw = br#"{"acts":[],"superUniques":{},"sounds":{},"monsters":{"fallen1":{},"fallen1":{},"zombie1":{}}}"#;
    duplicate_source
        .source_mutations
        .insert(SOURCE_MONSTER_CATALOG, raw.to_vec());
    let error = error_code(duplicate_source.import());
    assert_eq!(error, "DUPLICATE");
}

#[test]
fn rejects_source_hash_size_missing_and_binary_failures() {
    let synthetic = Synthetic::new();
    let bytes = synthetic.source_bytes();
    let input = synthetic.input_value().to_string();
    let mut provider = MemoryEncounterProvider::new();
    // Declared hash is for the default catalog, but a same-length different
    // byte sequence is supplied for that source URI.
    let mut same_len_different = bytes[SOURCE_MONSTER_CATALOG].clone();
    same_len_different[0] = b' ';
    provider.insert_reference_json(URI_MONSTER_CATALOG, same_len_different);
    provider.insert_reference_json(URI_TIMINGS, bytes[SOURCE_TIMINGS].clone());
    provider.insert_reference_json(URI_HEROES, bytes[SOURCE_HEROES].clone());
    provider.insert_kit_descriptor(URI_KIT_DESCRIPTOR, bytes[SOURCE_KIT_DESCRIPTOR].clone());
    let error = import_normal_opening_encounter_text(&input, &provider).unwrap_err();
    assert_eq!(error.code(), "SOURCE_HASH_MISMATCH");

    // Declared size changed to mismatch actual bytes.
    let error = synthetic
        .import_with(|value| {
            value["sources"][0]["bytes"] = json!(1);
        })
        .unwrap_err();
    assert_eq!(error.code(), "SOURCE_SIZE_MISMATCH");

    // Missing provider entry.
    let synthetic = Synthetic::new();
    let input = synthetic.input_value().to_string();
    let provider = MemoryEncounterProvider::new();
    let error = import_normal_opening_encounter_text(&input, &provider).unwrap_err();
    assert_eq!(error.code(), "SOURCE_NOT_FOUND");

    // Binary/NUL source bytes fail decoding after hash/size verification.
    let mut synthetic = Synthetic::new();
    let nul_source = b"{\"a\":1}\0".to_vec();
    synthetic
        .source_mutations
        .insert(SOURCE_MONSTER_CATALOG, nul_source);
    let error = error_code(synthetic.import());
    assert_eq!(error, "BINARY_SOURCE_REJECTED");
}

#[test]
fn rejects_provenance_and_input_scope_failures() {
    let synthetic = Synthetic::new();
    // Stale/wrong reference build.
    let error = synthetic
        .import_with(|value| {
            value["reference"]["build"] = json!("20260101.1");
        })
        .unwrap_err();
    assert_eq!(error.code(), "PROVENANCE_MISMATCH");

    // require_build_match must be true.
    let error = synthetic
        .import_with(|value| {
            value["require_build_match"] = json!(false);
        })
        .unwrap_err();
    assert_eq!(error.code(), "ENCOUNTER_BUILD_MATCH_REQUIRED");

    // Unknown source kind.
    let error = synthetic
        .import_with(|value| {
            value["sources"][0]["kind"] = json!("wiki-html");
        })
        .unwrap_err();
    assert_eq!(error.code(), "SOURCE_KIND_UNSUPPORTED");

    // Machine/absolute URI rejected by portable path policy.
    let error = synthetic
        .import_with(|value| {
            value["sources"][0]["uri"] = json!("/Users/example/monster-catalog.json");
        })
        .unwrap_err();
    assert_eq!(error.code(), "MACHINE_SPECIFIC_PATH");

    // Wrong extractor / record type.
    let error = synthetic
        .import_with(|value| {
            value["records"][0]["type"] = json!("class.base_attributes");
        })
        .unwrap_err();
    assert_eq!(error.code(), "RECORD_TYPE_UNSUPPORTED");
    let error = synthetic
        .import_with(|value| {
            value["records"][0]["extractor"] = json!("wiki.class_table.attributes");
        })
        .unwrap_err();
    assert_eq!(error.code(), "EXTRACTOR_UNSUPPORTED");

    // Unknown/boss actor row in args.
    let error = synthetic
        .import_with(|value| {
            value["records"][0]["args"]["monster_keys"] = json!(["andariel", "zombie1"]);
        })
        .unwrap_err();
    assert_eq!(error.code(), "ENCOUNTER_UNSUPPORTED_ACTOR");

    // Nightmare scope rejected explicitly.
    let error = synthetic
        .import_with(|value| {
            value["records"][0]["args"]["scope"] = json!("nightmare_act1_level1");
        })
        .unwrap_err();
    assert_eq!(error.code(), "ENCOUNTER_SCOPE_UNSUPPORTED");

    // Wrong class rejected explicitly.
    let error = synthetic
        .import_with(|value| {
            value["records"][0]["args"]["class_id"] = json!("barbarian");
        })
        .unwrap_err();
    assert_eq!(error.code(), "ENCOUNTER_CLASS_UNSUPPORTED");

    // Kit descriptor build mismatch.
    let mut stale_kit = Synthetic::new();
    stale_kit.kit["build"] = json!("20260101.1");
    let error = error_code(stale_kit.import());
    assert_eq!(error, "PROVENANCE_MISMATCH");
}

#[test]
fn rejects_missing_unexpected_and_unsupported_source_rows() {
    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]
        .as_object_mut()
        .unwrap()
        .remove("fallen1");
    assert_eq!(error_code(synthetic.import()), "ENCOUNTER_ACTOR_MISSING");

    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]["fallen1"]["skills"] = json!([{ "skill": "fireBolt" }]);
    assert_eq!(
        error_code(synthetic.import()),
        "ENCOUNTER_SPELLS_UNSUPPORTED"
    );

    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]["zombie1"]["missiles"] = json!({ "A1": "bone" });
    assert_eq!(
        error_code(synthetic.import()),
        "ENCOUNTER_SPELLS_UNSUPPORTED"
    );

    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]["zombie1"]["flags"] = json!(["melee", "boss"]);
    assert_eq!(error_code(synthetic.import()), "ENCOUNTER_BOSS_UNSUPPORTED");

    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]["fallen1"]["ai"] = json!("Andariel");
    assert_eq!(error_code(synthetic.import()), "ENCOUNTER_AI_UNSUPPORTED");

    let mut synthetic = Synthetic::new();
    synthetic.catalog["monsters"]["fallen1"]["unexpected"] = json!(1);
    let error = synthetic.import().unwrap_err();
    assert_eq!(error.code(), "UNKNOWN_FIELD");

    let mut synthetic = Synthetic::new();
    synthetic.timings["looks"]["fallen1"]["ZZ"] = json!({"framesPerDirection": 1, "fps": 25});
    assert_eq!(
        error_code(synthetic.import()),
        "ENCOUNTER_UNEXPECTED_TIMING_MODE"
    );

    let mut synthetic = Synthetic::new();
    synthetic.timings["looks"]["fallen1"]["A1"]["events"] = json!({ "10": 1 });
    let error = synthetic.import().unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");

    let mut synthetic = Synthetic::new();
    synthetic.timings["looks"]["zombie1"]["NU"]["loop"] = json!(true);
    let error = synthetic.import().unwrap_err();
    assert_eq!(error.code(), "UNKNOWN_FIELD");

    let mut synthetic = Synthetic::new();
    synthetic.timings["looks"]["fallen1"]["A1"]
        .as_object_mut()
        .unwrap()
        .remove("events");
    assert_eq!(
        error_code(synthetic.import()),
        "ENCOUNTER_TIMING_EVENT_INVALID"
    );

    let mut synthetic = Synthetic::new();
    synthetic.classes["sorceress"]["NU"]["directions"] = json!(8);
    assert_eq!(
        error_code(synthetic.import()),
        "ENCOUNTER_HERO_DIRECTIONS_UNSUPPORTED"
    );

    let mut synthetic = Synthetic::new();
    synthetic.classes["sorceress"]
        .as_object_mut()
        .unwrap()
        .remove("SC");
    assert_eq!(
        error_code(synthetic.import()),
        "ENCOUNTER_HERO_MODE_MISSING"
    );

    let mut synthetic = Synthetic::new();
    synthetic.timings["looks"]
        .as_object_mut()
        .unwrap()
        .insert("unexpectedLook".to_owned(), json!({}));
    // Extra unused look rows are bounded but not read as content; the real
    // snapshot has hundreds of rows, so this stays valid.
    assert!(synthetic.import().is_ok());
}

#[test]
fn rejects_malformed_manifest_and_tampered_hashes() {
    let synthetic = Synthetic::new();
    let manifest = synthetic.import().unwrap();
    let canonical = manifest.to_canonical_json().unwrap();

    let mut value: Value = serde_json::from_str(&canonical).unwrap();
    value["content_hash"] = json!("0".repeat(64));
    let error = EncounterSliceManifest::from_json_value(&value).unwrap_err();
    assert_eq!(error.code(), "CONTENT_HASH_MISMATCH");

    let mut value: Value = serde_json::from_str(&canonical).unwrap();
    value["records"][0]["record_hash"] = json!("0".repeat(64));
    let error = EncounterSliceManifest::from_json_value(&value).unwrap_err();
    assert_eq!(error.code(), "RECORD_HASH_MISMATCH");

    let mut value: Value = serde_json::from_str(&canonical).unwrap();
    value["records"][0]["data"]["monsters"][0]["life"] = json!(999);
    let error = EncounterSliceManifest::from_json_value(&value).unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");

    let mut value: Value = serde_json::from_str(&canonical).unwrap();
    value["records"][0]["data"]["unsupported"] = json!(["director"]);
    let error = EncounterSliceManifest::from_json_value(&value).unwrap_err();
    assert_eq!(error.code(), "FIELD_INVALID");

    // Duplicate keys in manifest text.
    let duplicate = canonical.replacen("\"schema\":", "\"schema\":\"dupe\",\"schema\":", 1);
    let error = EncounterSliceManifest::parse_json(&duplicate).unwrap_err();
    assert_eq!(error.code(), "DUPLICATE");
}

#[test]
fn rejects_collection_limits() {
    let mut synthetic = Synthetic::new();
    let mut looks = serde_json::Map::new();
    for index in 0..=1024 {
        looks.insert(format!("look{index}"), json!({}));
    }
    synthetic.timings["looks"] = Value::Object(looks);
    assert_eq!(error_code(synthetic.import()), "ENCOUNTER_COLLECTION_LIMIT");

    let mut synthetic = Synthetic::new();
    let mut monsters = serde_json::Map::new();
    for index in 0..=1024 {
        monsters.insert(format!("m{index}"), json!({}));
    }
    synthetic.catalog["monsters"] = Value::Object(monsters);
    assert_eq!(error_code(synthetic.import()), "ENCOUNTER_COLLECTION_LIMIT");
}

#[test]
fn rejects_input_too_large_and_bad_schema() {
    let oversized = " ".repeat(8 * 1024 * 1024 + 1);
    let error = parse_encounter_input(&oversized).unwrap_err();
    assert_eq!(error.code(), "SOURCE_TOO_LARGE");

    let synthetic = Synthetic::new();
    let error = synthetic
        .import_with(|value| {
            value["schema"] = json!("d2rust.encounter-input/999");
        })
        .unwrap_err();
    assert_eq!(error.code(), "SCHEMA_UNSUPPORTED");

    let error = synthetic
        .import_with(|value| {
            value["mode"] = json!("source-report");
        })
        .unwrap_err();
    assert_eq!(error.code(), "MODE_INVALID");
}

/// Opt-in real snapshot test. Set `D2RUST_ENCOUNTER_SNAPSHOT_DIR` to the
/// pinned snapshot directory (containing monster-catalog.json, timings.json
/// and classes.json). `D2RUST_ENCOUNTER_KIT_JSON` optionally points at the
/// real replay-kit kit.json; otherwise the exact pinned 71-byte descriptor
/// literal above is used. No machine path is stored in this test file.
#[test]
fn opt_in_real_snapshot_matches_committed_fixture() {
    let Ok(snapshot_dir) = std::env::var("D2RUST_ENCOUNTER_SNAPSHOT_DIR") else {
        return;
    };
    let snapshot_dir = PathBuf::from(snapshot_dir);
    let kit_bytes = match std::env::var("D2RUST_ENCOUNTER_KIT_JSON") {
        Ok(path) => fs::read(&path).expect("kit descriptor path must be readable"),
        Err(_) => REAL_KIT_JSON.as_bytes().to_vec(),
    };
    let catalog_bytes =
        fs::read(snapshot_dir.join("monster-catalog.json")).expect("read monster-catalog.json");
    let timings_bytes = fs::read(snapshot_dir.join("timings.json")).expect("read timings.json");
    let classes_bytes = fs::read(snapshot_dir.join("classes.json")).expect("read classes.json");

    let mut provider = MemoryEncounterProvider::new();
    provider.insert_reference_json(URI_MONSTER_CATALOG, catalog_bytes.clone());
    provider.insert_reference_json(URI_TIMINGS, timings_bytes.clone());
    provider.insert_reference_json(URI_HEROES, classes_bytes.clone());
    provider.insert_kit_descriptor(URI_KIT_DESCRIPTOR, kit_bytes.clone());
    let manifest = import_normal_opening_encounter_text(COMMITTED_FIXTURE, &provider)
        .expect("real pinned snapshot import must verify every source and extract");
    let data = manifest.records()[0].data();
    let fallen = sample_row(data, "fallen1");
    assert_eq!(fallen.life, 10);
    assert_eq!(fallen.radius.as_str(), "11");
    assert_eq!(fallen.radius.fraction_string(), "11");
    assert!(!fallen.stationary);
    assert_eq!(fallen.xp, 1);
    assert_eq!(fallen.walk_speed, 90);
    assert_eq!(fallen.damage_units.a1.as_str(), "4.5");
    assert_eq!(fallen.damage_units.a2.as_str(), "4.5");
    assert_eq!(fallen.melee_chance_percent, 50);
    assert_eq!(fallen.raw_group, [2, 3]);
    assert_eq!(fallen.party, [2, 3]);
    assert_eq!(fallen.group, [1, 1]);
    assert_eq!(fallen.timings.unavailable_modes, ["RN"]);
    let fallen_a1 = fallen.timings.a1.as_ref().unwrap();
    assert_eq!(
        (fallen_a1.frames_per_direction, fallen_a1.fps.as_str()),
        (10, "25")
    );
    assert_eq!(fallen_a1.events[0].frame, 7);
    let fallen_a2 = fallen.timings.a2.as_ref().unwrap();
    assert_eq!(
        (fallen_a2.frames_per_direction, fallen_a2.fps.as_str()),
        (15, "25")
    );
    assert_eq!(fallen_a2.events[0].frame, 8);

    let zombie = sample_row(data, "zombie1");
    assert_eq!(zombie.life, 38);
    assert_eq!(zombie.radius.as_str(), "11");
    assert_eq!(zombie.radius.fraction_string(), "11");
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
    let zombie_nu = zombie.timings.nu.as_ref().unwrap();
    assert_eq!(
        (zombie_nu.frames_per_direction, zombie_nu.fps.as_str()),
        (8, "7.8125")
    );
    for timing in [
        zombie.timings.a1.as_ref().unwrap(),
        zombie.timings.a2.as_ref().unwrap(),
    ] {
        assert_eq!(
            (timing.frames_per_direction, timing.fps.as_str()),
            (16, "25")
        );
        assert_eq!(timing.events[0].frame, 9);
    }
    let hero = &data.hero;
    assert_eq!(
        hero.modes.len(),
        38,
        "all Sorceress snapshot modes are typed"
    );
    assert_eq!(data.kit_modules, 473);
    assert_eq!(
        hero.modes
            .iter()
            .filter(|mode| mode.directions == 16)
            .count(),
        38
    );
    assert_eq!(
        manifest.content_hash().as_str(),
        "cba947c1c9299ca839cdf888438cd57b9ed02ecc2ad2687aea37a79bbc0d0a63"
    );
    assert_eq!(
        manifest.records()[0].record_hash().as_str(),
        "22a18790940df446175a46008cd9e292f8725ca59c6436f9e063f4ced18582ae"
    );

    // If the sibling provenance.json exists, verify the declared parts and
    // build pin directly against the real snapshot metadata.
    if let Some(parent) = snapshot_dir.parent() {
        let provenance_path = parent.join("provenance.json");
        if let Ok(provenance_text) = fs::read_to_string(&provenance_path) {
            let provenance: Value = serde_json::from_str(&provenance_text).unwrap();
            let build_pin = &provenance["build_pin"];
            assert_eq!(build_pin["product"], "D2 Survivors");
            assert_eq!(build_pin["build"], "20261224.1");
            assert_eq!(build_pin["reference_commit"], "b9cdbd537");
            assert_eq!(build_pin["kit_sha256"], REAL_KIT_SHA256);
            assert_eq!(sha256_hex(&kit_bytes), REAL_KIT_SHA256);
            assert_eq!(kit_bytes, REAL_KIT_JSON.as_bytes());
            let parts = provenance["parts"].as_array().unwrap();
            let mut declared: BTreeMap<String, (u64, String, String)> = BTreeMap::new();
            for part in parts {
                let part_name = part["part"].as_str().unwrap().to_owned();
                for manifest in part["manifests"].as_array().unwrap() {
                    declared.insert(
                        manifest["path"].as_str().unwrap().to_owned(),
                        (
                            manifest["bytes"].as_u64().unwrap(),
                            manifest["sha256"].as_str().unwrap().to_owned(),
                            part_name.clone(),
                        ),
                    );
                }
            }
            let expected_parts = [
                ("monster-catalog.json", &catalog_bytes, "Monsters"),
                ("timings.json", &timings_bytes, "Units"),
                ("classes.json", &classes_bytes, "Heroes"),
            ];
            for (name, actual, part_name) in expected_parts {
                let (bytes, sha, declared_part) = declared
                    .get(name)
                    .unwrap_or_else(|| panic!("provenance must declare {name}"));
                assert_eq!(actual.len() as u64, *bytes, "provenance bytes for {name}");
                assert_eq!(sha256_hex(actual), *sha, "provenance sha for {name}");
                assert_eq!(declared_part, part_name, "provenance part for {name}");
            }
        }
    }
}
