#![cfg(not(target_arch = "wasm32"))]

//! Dedicated Sorceress opening-evidence tests: synthetic positive imports,
//! negative NUL/binary/duplicate/unknown/stale/class-scope/wrong-number/
//! machine-path/stock-root cases and an opt-in real-wiki integration test.
//! The legacy `importer.rs` suite and its old four-record fixtures are not
//! modified.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use d2s_content::{
    ContentError, ContentManifest, ImportOptions, ImportedContent, MemoryInputProvider,
    OpeningSkillId, REFERENCE_BUILD, REFERENCE_COMMIT, REFERENCE_KIT_ID, REFERENCE_KIT_SHA256,
    REFERENCE_PRODUCT, RecordData, RecordType, SkillTree, canonical_json, import_content_text,
    parse_content_input, sha256_hex,
};

const NEW_FIXTURE: &str = include_str!("../../../fixtures/content/sorceress-opening.input.json");
const EXPECTED_CONTENT_HASH: &str =
    "f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738";
const EXPECTED_CANONICAL_SHA256: &str =
    "bc277c10f5a2cbbb7b97f76488ccb8fea07c2f9785ef9f361e89e96dde8bd9ae";
const EXPECTED_MANA_RECORD_HASH: &str =
    "e6c699c80a98704dad593161ec97653db4155d8056401d429a63f4f202c5a7c7";
const EXPECTED_SKILLS_RECORD_HASH: &str =
    "68b7d0b973b28b521318ea1e61f948ed27c649f56d45111dce2df789cb85d6f1";

const FIRE_L1: &str = "Fires 1 bolt at the nearest monsters for 21 damage.";
const CHARGED_L1: &str = "Fires 5 sparks of lightning for 11 damage each.";
const ICE_L1: &str = "Fires 1 bolt of ice that pierces 1 and chills, for 18 damage.";

const FIRE_NOTE: &str = "Each bolt bursts on the first monster it hits.";
const CHARGED_NOTES: [&str; 3] = [
    "Its sparks fan out toward the nearest monster and wander as they fly. It casts only with a monster in reach.",
    "Each spark stops at the first monster it hits, so a monster in front of you can take several sparks of one cast.",
    "A spark flies at 60% of a Fire Bolt’s speed, for 1.96 times as long, as Diablo II’s does.",
];
const ICE_NOTE: &str = "Each bolt passes through the monsters it pierces, hitting and chilling each once, and stops at the next.";

const ATTR_URI: &str = "test/wiki/attributes/index.html";
const STATS_URI: &str = "test/wiki/stats/index.html";
const INDEX_URI: &str = "test/wiki/skills/sorceress/index.html";
const FIRE_URI: &str = "test/wiki/skills/sorceress/fire-bolt/index.html";
const CHARGED_URI: &str = "test/wiki/skills/sorceress/charged-bolt/index.html";
const ICE_URI: &str = "test/wiki/skills/sorceress/ice-bolt/index.html";

fn reference_value() -> Value {
    json!({
        "product": REFERENCE_PRODUCT,
        "build": REFERENCE_BUILD,
        "commit": REFERENCE_COMMIT,
        "kit_id": REFERENCE_KIT_ID,
        "kit_sha256": REFERENCE_KIT_SHA256,
    })
}

fn build_footer(build: &str, commit: &str) -> String {
    format!(
        "<p class=\"wiki-build quiet\"><span data-in=\"en\">From the game’s code as of build</span> {build} ·{commit}.</p>"
    )
}

fn synthetic_attributes(build: &str, commit: &str) -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="attributes">
<ul class="wiki-rules">
<li><span data-in="en">Unlike Diablo II, Energy doesn’t power your skills with mana: no skill uses mana here.</span><span data-in="ko" lang="ko">이 게임의 기술은 마나를 쓰지 않습니다.</span></li>
</ul>
</section>
<section id="classes">
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Strength</span></th>
<th><span data-in="en">Dexterity</span></th>
<th><span data-in="en">Vitality</span></th>
<th><span data-in="en">Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Barbarian</span></td><td>30</td><td>20</td><td>25</td><td>10</td></tr>
<tr><td><span data-in="en">Sorceress</span></td><td>10</td><td>25</td><td>10</td><td>35</td></tr>
</tbody></table></div>
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Life at level 1</span></th>
<th><span data-in="en">Life a level</span></th>
<th><span data-in="en">Life a point of Vitality</span></th>
<th><span data-in="en">Mana at level 1</span></th>
<th><span data-in="en">Mana a level</span></th>
<th><span data-in="en">Mana a point of Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Barbarian</span></td><td>110</td><td>4</td><td>8</td><td>10</td><td>1</td><td>1</td></tr>
<tr><td><span data-in="en">Sorceress</span></td><td>80</td><td>4</td><td>6</td><td>35</td><td>2</td><td>2</td></tr>
</tbody></table></div>
</section>
{}
</article></body></html>"#,
        build_footer(build, commit)
    )
}

fn synthetic_stats(build: &str, commit: &str) -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="life-and-mana">
<ul class="wiki-rules">
<li><span data-in="en"><b>Mana</b>: no skill uses mana here, so the globe stays full. Its number is the mana a Diablo II hero of your class, level, Energy and items would have.</span><span data-in="ko" lang="ko">마나 구슬은 항상 가득 차 있습니다.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
        build_footer(build, commit)
    )
}

struct SkillPageSpec<'a> {
    name: &'a str,
    tree_label: &'a str,
    element_label: &'a str,
    level_one: &'a str,
    recharge: &'a str,
    notes: &'a [&'a str],
    build: &'a str,
    commit: &'a str,
}

fn synthetic_skill_page(spec: &SkillPageSpec<'_>) -> String {
    let notes: String = spec
        .notes
        .iter()
        .map(|claim| {
            format!(
                "<li><span data-in=\"en\">{claim}</span><span data-in=\"ko\" lang=\"ko\">ko</span></li>"
            )
        })
        .collect();
    format!(
        r#"<!doctype html><html><body><article>
<div class="wiki-hero"><span class="wiki-icon wiki-icon-l" data-icon="{name}" data-el="{tree}"><span>{initial}</span></span><div><dl class="wiki-facts">
<div><dt><span data-in="en">Skill</span></dt><dd><span data-in="en">Sorceress</span> · <span data-in="en">{tree_label}</span></dd></div>
<div><dt><span data-in="en">Element</span></dt><dd><span data-in="en">{element_label}</span></dd></div>
<div><dt><span data-in="en">Required level</span></dt><dd>1</dd></div>
<div><dt><span data-in="en">Max level</span></dt><dd>8</dd></div>
</dl></div></div>
<section id="what"><h2><span data-in="en">What it does</span></h2><dl class="wiki-facts">
<div><dt><span data-in="en">At level 1</span></dt><dd><span data-in="en">{level_one}</span><span data-in="ko" lang="ko">ko</span></dd></div>
<div><dt><span data-in="en">At max level</span></dt><dd><span data-in="en">Fires more bolts.</span></dd></div>
</dl></section>
<section id="notes"><h2><span data-in="en">In this game</span></h2><ul class="wiki-rules">{notes}</ul></section>
<section id="levels"><h2><span data-in="en">Every level</span></h2><div><table class="wiki-table"><thead><tr>
<th><span data-in="en">Level</span></th><th><span data-in="en">What it does</span></th><th><span data-in="en">Recharge</span></th>
</tr></thead><tbody>
<tr><td>1</td><td><span data-in="en">{level_one}</span><span data-in="ko" lang="ko">ko</span></td><td>{recharge}<span data-in="en">s</span><span data-in="ko" lang="ko">초</span></td></tr>
</tbody></table></div></section>
<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> {build} ·{commit}.</p>
</article></body></html>"#,
        name = spec.name,
        tree = spec.tree_label,
        initial = spec.name.chars().next().unwrap_or('?'),
        tree_label = spec.tree_label,
        element_label = spec.element_label,
        level_one = spec.level_one,
        notes = notes,
        recharge = spec.recharge,
        build = spec.build,
        commit = spec.commit,
    )
}

fn synthetic_index(build: &str, commit: &str) -> String {
    format!(
        r#"<!doctype html><html><body><article>
<div class="wiki-trees">
<div class="wiki-tree"><h3><span data-in="en">Fire Skills</span></h3><ul class="wiki-list">
<li><a class="wiki-row" href="../../../wiki/skills/sorceress/fire-bolt/"><span class="wiki-icon wiki-icon-m" data-icon="Fire Bolt" data-el="fire"><span>F</span></span><span class="wiki-row-name"><span data-in="en">Fire Bolt</span><span data-in="ko" lang="ko">화염탄</span></span><span class="wiki-row-meta">1 · 8</span></a></li>
</ul></div>
<div class="wiki-tree"><h3><span data-in="en">Lightning Skills</span></h3><ul class="wiki-list">
<li><a class="wiki-row" href="../../../wiki/skills/sorceress/charged-bolt/"><span class="wiki-icon wiki-icon-m" data-icon="Charged Bolt" data-el="lightning"><span>C</span></span><span class="wiki-row-name"><span data-in="en">Charged Bolt</span><span data-in="ko" lang="ko">번개 줄기</span></span><span class="wiki-row-meta">1 · 8</span></a></li>
</ul></div>
<div class="wiki-tree"><h3><span data-in="en">Cold Skills</span></h3><ul class="wiki-list">
<li><a class="wiki-row" href="../../../wiki/skills/sorceress/ice-bolt/"><span class="wiki-icon wiki-icon-m" data-icon="Ice Bolt" data-el="cold"><span>I</span></span><span class="wiki-row-name"><span data-in="en">Ice Bolt</span><span data-in="ko" lang="ko">얼음살</span></span><span class="wiki-row-meta">1 · 8</span></a></li>
</ul></div>
</div>
{}
</article></body></html>"#,
        build_footer(build, commit)
    )
}

struct SyntheticFixture {
    attributes: String,
    stats: String,
    index: String,
    fire: String,
    charged: String,
    ice: String,
}

impl SyntheticFixture {
    fn new() -> Self {
        Self::with_build(REFERENCE_BUILD, REFERENCE_COMMIT)
    }

    fn with_build(build: &str, commit: &str) -> Self {
        let page = |name, tree_label, element_label, level_one, recharge, notes| {
            synthetic_skill_page(&SkillPageSpec {
                name,
                tree_label,
                element_label,
                level_one,
                recharge,
                notes,
                build,
                commit,
            })
        };
        Self {
            attributes: synthetic_attributes(build, commit),
            stats: synthetic_stats(build, commit),
            index: synthetic_index(build, commit),
            fire: page(
                "Fire Bolt",
                "Fire Skills",
                "Fire",
                FIRE_L1,
                "0.85",
                &[FIRE_NOTE],
            ),
            charged: page(
                "Charged Bolt",
                "Lightning Skills",
                "Lightning",
                CHARGED_L1,
                "1.36",
                &CHARGED_NOTES,
            ),
            ice: page(
                "Ice Bolt",
                "Cold Skills",
                "Cold",
                ICE_L1,
                "1.2",
                &[ICE_NOTE],
            ),
        }
    }

    fn sources(&self) -> Vec<SynthSource> {
        vec![
            SynthSource::new("wiki.attributes", ATTR_URI, self.attributes.as_bytes()),
            SynthSource::new("wiki.stats", STATS_URI, self.stats.as_bytes()),
            SynthSource::new("wiki.sorceress-skills", INDEX_URI, self.index.as_bytes()),
            SynthSource::new("wiki.fire-bolt", FIRE_URI, self.fire.as_bytes()),
            SynthSource::new("wiki.charged-bolt", CHARGED_URI, self.charged.as_bytes()),
            SynthSource::new("wiki.ice-bolt", ICE_URI, self.ice.as_bytes()),
        ]
    }

    fn input(&self) -> String {
        make_input(&self.sources(), default_records(), true)
    }
}

#[derive(Clone)]
struct SynthSource {
    id: &'static str,
    uri: &'static str,
    bytes: Vec<u8>,
}

impl SynthSource {
    fn new(id: &'static str, uri: &'static str, bytes: &[u8]) -> Self {
        Self {
            id,
            uri,
            bytes: bytes.to_vec(),
        }
    }

    fn spec(&self) -> Value {
        json!({
            "id": self.id,
            "kind": "wiki-html",
            "uri": self.uri,
            "sha256": sha256_hex(&self.bytes),
            "bytes": self.bytes.len(),
        })
    }
}

fn default_records() -> Value {
    json!([
        {
            "id": "sorceress.initial_mana",
            "type": "class.initial_mana",
            "extractor": "wiki.class_table.initial_mana",
            "sources": ["wiki.attributes", "wiki.stats"],
            "args": { "class_id": "sorceress" }
        },
        {
            "id": "sorceress.opening_skills",
            "type": "class.opening_skills",
            "extractor": "wiki.skill_pages.opening_skills",
            "sources": ["wiki.sorceress-skills", "wiki.fire-bolt", "wiki.charged-bolt", "wiki.ice-bolt"],
            "args": { "class_id": "sorceress" }
        }
    ])
}

fn make_input(sources: &[SynthSource], records: Value, require_build_match: bool) -> String {
    json!({
        "schema": "d2rust.content-input/1",
        "mode": "normalize",
        "description": "Synthetic Sorceress opening-evidence test input.",
        "reference": reference_value(),
        "require_build_match": require_build_match,
        "sources": sources.iter().map(SynthSource::spec).collect::<Vec<_>>(),
        "records": records,
    })
    .to_string()
}

fn provider_for(sources: &[SynthSource]) -> MemoryInputProvider {
    let mut provider = MemoryInputProvider::new();
    for source in sources {
        provider.insert_wiki_html(source.uri, source.bytes.clone());
    }
    provider
}

fn import_with(
    sources: &[SynthSource],
    input: &str,
    require_build_match: bool,
) -> Result<ImportedContent, ContentError> {
    let provider = provider_for(sources);
    import_content_text(
        input,
        &provider,
        ImportOptions {
            require_build_match,
        },
    )
}

fn import_fixture(fixture: &SyntheticFixture) -> Result<ImportedContent, ContentError> {
    let sources = fixture.sources();
    import_with(&sources, &fixture.input(), true)
}

fn expect_code(result: Result<ImportedContent, ContentError>, expected: &str) -> ContentError {
    match result {
        Ok(imported) => panic!(
            "expected failure {expected}, got success summary {}",
            imported.summary()
        ),
        Err(error) => {
            assert_eq!(error.code(), expected, "unexpected error: {error:?}");
            error
        }
    }
}

#[test]
fn synthetic_sorceress_opening_imports_two_records_and_round_trips() {
    let fixture = SyntheticFixture::new();
    let imported = import_fixture(&fixture).expect("synthetic import");
    let manifest = imported.content_manifest().expect("content manifest");
    assert_eq!(manifest.records().len(), 2);
    assert_eq!(manifest.sources().len(), 6);
    assert_eq!(
        manifest.record("sorceress.initial_mana").unwrap().data(),
        &RecordData::ClassMana(
            RecordData::from_json_value(
                RecordType::ClassMana,
                &json!({
                    "class_id": "sorceress",
                    "mana_at_level_1": 35,
                    "mana_per_level": 2,
                    "mana_per_energy_past_start": 2,
                    "starting_energy": 35,
                    "regular_cast_mana_cost": 0,
                    "globe_behavior": "stays_full"
                }),
                "sorceress.initial_mana",
                "records[0].data"
            )
            .unwrap()
            .into_class_mana_for_test()
        )
    );

    // Typed public accessors usable by a later verified Game constructor.
    let opening = manifest.sorceress_opening().expect("verified opening");
    assert_eq!(opening.mana().mana_at_level_1(), 35);
    assert_eq!(opening.mana().mana_per_level(), 2);
    assert_eq!(opening.mana().mana_per_energy_past_start(), 2);
    assert_eq!(opening.mana().starting_energy(), 35);
    assert_eq!(opening.mana().regular_cast_mana_cost(), 0);
    assert_eq!(opening.mana().globe_behavior().as_str(), "stays_full");
    assert_eq!(opening.opening_skills().target_range_units(), 450);
    assert_eq!(
        opening.opening_skills().target_range_comparison().as_str(),
        "strictly_less_than"
    );
    assert!(opening.opening_skills().cast_requires_target());
    assert_eq!(
        opening.opening_skills().collision_rule().as_str(),
        "less_or_equal_sum_radii"
    );
    let fire = opening.fire_bolt();
    assert_eq!(fire.skill(), OpeningSkillId::FireBolt);
    assert_eq!(fire.name(), "Fire Bolt");
    assert_eq!(fire.tree(), SkillTree::Fire);
    assert_eq!(fire.damage_per_projectile_at_level_1(), 21);
    assert_eq!(fire.projectile_count_at_level_1(), 1);
    assert_eq!(fire.speed_units_per_second(), 420);
    assert_eq!(fire.radius_units(), 5);
    assert_eq!(fire.lifetime_seconds().decimal(), "1.4");
    assert!(
        fire.lifetime_seconds()
            .source_double_matches_shortest_decimal()
    );
    assert_eq!(fire.pierce_count(), 0);
    assert!(fire.chill_seconds().is_none());
    assert_eq!(fire.recharge_seconds().decimal(), "0.85");
    assert!(
        fire.recharge_seconds()
            .source_double_matches_shortest_decimal()
    );
    assert_eq!(fire.cast_rng(), &d2s_content::CastRng::None);

    let charged = opening.charged_bolt();
    assert_eq!(charged.name(), "Charged Bolt");
    assert_eq!(charged.tree(), SkillTree::Lightning);
    assert_eq!(charged.damage_per_projectile_at_level_1(), 11);
    assert_eq!(charged.projectile_count_at_level_1(), 5);
    assert_eq!(charged.speed_units_per_second(), 252);
    assert_eq!(charged.radius_units(), 4);
    assert_eq!(charged.lifetime_seconds().decimal(), "2.744");
    assert_eq!(
        charged.lifetime_seconds().evidence().as_str(),
        "source_ratio_expression"
    );
    assert!(
        !charged
            .lifetime_seconds()
            .source_double_matches_shortest_decimal()
    );
    assert_eq!(charged.pierce_count(), 0);
    assert!(charged.chill_seconds().is_none());
    assert_eq!(charged.recharge_seconds().decimal(), "1.36");
    assert!(
        !charged
            .recharge_seconds()
            .source_double_matches_shortest_decimal()
    );
    match charged.cast_rng() {
        d2s_content::CastRng::ChargedBoltFanAndJitter(rng) => {
            assert_eq!(rng.stream().as_str(), "sim.world");
            assert_eq!(rng.fan_draws_per_spark(), 1);
            assert_eq!(rng.fan_draws_at_level_1(), 5);
            assert_eq!(rng.fan_half_angle_radians().decimal(), "0.6");
            assert_eq!(rng.flight_draws_per_live_spark(), 1);
            assert_eq!(rng.flight_initial_draws_same_tick_at_level_1(), 5);
            assert_eq!(rng.flight_timer_reset_seconds().decimal(), "0.08");
            assert_eq!(rng.flight_veer_half_angle_radians().decimal(), "0.5");
            assert_eq!(rng.flight_approx_ticks_between_draws_at_30hz(), 3);
        }
        other => panic!("unexpected charged rng {other:?}"),
    }

    let ice = opening.ice_bolt();
    assert_eq!(ice.name(), "Ice Bolt");
    assert_eq!(ice.tree(), SkillTree::Cold);
    assert_eq!(ice.damage_per_projectile_at_level_1(), 18);
    assert_eq!(ice.projectile_count_at_level_1(), 1);
    assert_eq!(ice.speed_units_per_second(), 320);
    assert_eq!(ice.radius_units(), 5);
    assert_eq!(ice.lifetime_seconds().decimal(), "1.4");
    assert_eq!(ice.pierce_count(), 1);
    assert_eq!(
        ice.chill_seconds()
            .map(d2s_content::SourcedDecimal::decimal),
        Some("1.2")
    );
    assert_eq!(ice.recharge_seconds().decimal(), "1.2");
    assert_eq!(ice.cast_rng(), &d2s_content::CastRng::None);

    // Deterministic canonical output and manifest round-trip.
    let canonical = imported.to_canonical_json_line().unwrap();
    let canonical_again = import_fixture(&fixture)
        .unwrap()
        .to_canonical_json_line()
        .unwrap();
    assert_eq!(canonical, canonical_again);
    let parsed = ContentManifest::parse_json(&canonical).unwrap();
    assert_eq!(&parsed, manifest);
    assert!(!canonical.contains("/Users/"));
    assert!(!canonical.contains('\\'));
    assert!(
        manifest
            .record("sorceress.initial_mana")
            .unwrap()
            .compute_hash()
            .unwrap()
            == *manifest
                .record("sorceress.initial_mana")
                .unwrap()
                .record_hash()
    );
    assert!(
        manifest
            .record("sorceress.opening_skills")
            .unwrap()
            .compute_hash()
            .unwrap()
            == *manifest
                .record("sorceress.opening_skills")
                .unwrap()
                .record_hash()
    );
    assert!(manifest.class_mana("barbarian").is_err());
    assert!(manifest.opening_skills("barbarian").is_err());
    assert!(manifest.sorceress_opening().is_ok());
}

trait IntoClassManaForTest {
    fn into_class_mana_for_test(self) -> d2s_content::ClassManaData;
}

impl IntoClassManaForTest for RecordData {
    fn into_class_mana_for_test(self) -> d2s_content::ClassManaData {
        match self {
            RecordData::ClassMana(data) => data,
            other => panic!("unexpected data {other:?}"),
        }
    }
}

#[test]
fn reordering_sources_records_and_source_refs_keeps_output_identical() {
    let fixture = SyntheticFixture::new();
    let mut sources = fixture.sources();
    sources.reverse();
    let records = json!([
        {
            "id": "sorceress.opening_skills",
            "type": "class.opening_skills",
            "extractor": "wiki.skill_pages.opening_skills",
            "sources": ["wiki.ice-bolt", "wiki.charged-bolt", "wiki.fire-bolt", "wiki.sorceress-skills"],
            "args": { "class_id": "sorceress" }
        },
        {
            "id": "sorceress.initial_mana",
            "type": "class.initial_mana",
            "extractor": "wiki.class_table.initial_mana",
            "sources": ["wiki.stats", "wiki.attributes"],
            "args": { "class_id": "sorceress" }
        }
    ]);
    let input = make_input(&sources, records, true);
    let reordered = import_with(&sources, &input, true).expect("reordered import");
    let baseline = import_fixture(&fixture).expect("baseline import");
    assert_eq!(
        reordered.to_canonical_json_line().unwrap(),
        baseline.to_canonical_json_line().unwrap()
    );
    assert_eq!(
        sha256_hex(reordered.to_canonical_json_line().unwrap().as_bytes()),
        sha256_hex(baseline.to_canonical_json_line().unwrap().as_bytes())
    );
}

#[test]
fn source_bytes_reject_nul_binary_and_non_utf8_before_extraction() {
    let fixture = SyntheticFixture::new();
    let mut sources = fixture.sources();
    sources[2].bytes.insert(0, 0);
    let input = make_input(&sources, default_records(), true);
    expect_code(
        import_with(&sources, &input, true),
        "BINARY_SOURCE_REJECTED",
    );

    let mut sources = fixture.sources();
    sources[3].bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
    let input = make_input(&sources, default_records(), true);
    expect_code(
        import_with(&sources, &input, true),
        "BINARY_SOURCE_REJECTED",
    );

    let mut sources = fixture.sources();
    sources[4].bytes = vec![0xff, 0xfe, 0xfd];
    let input = make_input(&sources, default_records(), true);
    expect_code(
        import_with(&sources, &input, true),
        "NON_TEXT_SOURCE_REJECTED",
    );

    let mut nul_input = fixture.input();
    nul_input.insert(0, '\0');
    let provider = provider_for(&fixture.sources());
    let error = import_content_text(&nul_input, &provider, ImportOptions::default())
        .expect_err("NUL in input text");
    assert_eq!(error.code(), "BINARY_SOURCE_REJECTED");
}

#[test]
fn duplicate_headers_sections_rows_and_json_keys_fail_explicitly() {
    let mut fixture = SyntheticFixture::new();
    // Duplicate level-1 claim in #what.
    fixture.fire = fixture.fire.replace(
        "<dt><span data-in=\"en\">At level 1</span></dt>",
        "<dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span></dd></div><div><dt><span data-in=\"en\">At level 1</span></dt>",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_AMBIGUOUS");
    assert!(error.to_string().contains("At level 1"));

    // Duplicate section heading in a skill page.
    let mut fixture = SyntheticFixture::new();
    fixture.charged.push_str("<section id=\"what\"></section>");
    expect_code(import_fixture(&fixture), "WIKI_SECTION_AMBIGUOUS");

    // Duplicate level tables with the expected header.
    let mut fixture = SyntheticFixture::new();
    let table_start = fixture.ice.find("<table class=\"wiki-table\">").unwrap();
    let table_end = fixture.ice.find("</table>").unwrap() + "</table>".len();
    let table = fixture.ice[table_start..table_end].to_owned();
    fixture.ice.insert_str(table_end, &table);
    expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");

    // Duplicate table header column (extra Recharge header cell).
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replace(
        "<th><span data-in=\"en\">Recharge</span></th>",
        "<th><span data-in=\"en\">Recharge</span></th><th><span data-in=\"en\">Recharge</span></th>",
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_ROW_NOT_FOUND");

    // Duplicate hero header fact label.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replace(
        "<div><dt><span data-in=\"en\">Element</span></dt>",
        "<div><dt><span data-in=\"en\">Element</span></dt><dd><span data-in=\"en\">Fire</span></dd></div><div><dt><span data-in=\"en\">Element</span></dt>",
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");

    // Duplicate skill row in the index page.
    let mut fixture = SyntheticFixture::new();
    let row_start = fixture.index.find("<li><a class=\"wiki-row\"").unwrap();
    let row_end = fixture.index[row_start..].find("</li>").unwrap() + row_start + "</li>".len();
    let row = fixture.index[row_start..row_end].to_owned();
    fixture.index.insert_str(row_end, &row);
    expect_code(import_fixture(&fixture), "EXTRACTOR_ROW_AMBIGUOUS");

    // Duplicate JSON object keys in the input spec text.
    let duplicate_input = NEW_FIXTURE.replacen(
        "\"schema\": \"d2rust.content-input/1\",",
        "\"schema\": \"d2rust.content-input/1\", \"schema\": \"d2rust.content-input/1\",",
        1,
    );
    assert_eq!(
        parse_content_input(&duplicate_input).unwrap_err().code(),
        "DUPLICATE"
    );

    // Duplicate JSON object keys in a manifest text.
    let fixture = SyntheticFixture::new();
    let imported = import_fixture(&fixture).unwrap();
    let canonical = imported.to_canonical_json_line().unwrap();
    let duplicate_manifest = canonical.replacen(
        "\"mana_at_level_1\":35,",
        "\"mana_at_level_1\":35,\"mana_at_level_1\":35,",
        1,
    );
    assert_eq!(
        ContentManifest::parse_json(&duplicate_manifest)
            .unwrap_err()
            .code(),
        "DUPLICATE"
    );
}

#[test]
fn unknown_fields_at_every_new_layer_fail_explicitly() {
    let fixture = SyntheticFixture::new();
    let sources = fixture.sources();
    let baseline_records = default_records();

    // Unknown top-level input field.
    let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
    value["unexpected"] = json!(true);
    let error = parse_content_input(&value.to_string()).unwrap_err();
    assert_eq!(error.code(), "UNKNOWN_FIELD");

    // Unknown record field.
    let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
    value["records"][0]["unexpected"] = json!(1);
    assert_eq!(
        parse_content_input(&value.to_string()).unwrap_err().code(),
        "UNKNOWN_FIELD"
    );

    // Unknown extractor args key.
    let mut records = baseline_records.clone();
    records[0]["args"]["unexpected"] = json!(1);
    let input = make_input(&sources, records, true);
    assert_eq!(
        parse_content_input(&input).unwrap_err().code(),
        "UNKNOWN_FIELD"
    );

    // Unknown field in the emitted manifest record data.
    let imported = import_fixture(&fixture).unwrap();
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][0]["data"]["unexpected"] = json!(1);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "UNKNOWN_FIELD"
    );

    // Unknown field inside the nested Charged Bolt cast RNG object.
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][1]["data"]["skills"][1]["cast_rng"]["unexpected"] = json!(1);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "UNKNOWN_FIELD"
    );

    // Unknown field inside a nested sourced-decimal object.
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][1]["data"]["skills"][1]["lifetime_seconds"]["unexpected"] = json!(1);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "UNKNOWN_FIELD"
    );

    // Unknown field on a manifest source/record wrapper.
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["sources"][0]["unexpected"] = json!(1);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "UNKNOWN_FIELD"
    );
}

#[test]
fn stale_missing_and_wrong_commit_build_stamps_fail_explicitly() {
    // Stale build in a skill page footer.
    let mut fixture = SyntheticFixture::with_build("20261224.1", REFERENCE_COMMIT);
    fixture.fire = fixture
        .fire
        .replace("20261224.1 ·b9cdbd537", "20261217.1 ·b9cdbd537");
    let sources = fixture.sources();
    let input = make_input(&sources, default_records(), true);
    expect_code(import_with(&sources, &input, true), "BUILD_MISMATCH");

    // Wrong commit in the stats page footer.
    let mut fixture = SyntheticFixture::new();
    fixture.stats = fixture
        .stats
        .replace("20261224.1 ·b9cdbd537", "20261224.1 ·0000000");
    let sources = fixture.sources();
    let input = make_input(&sources, default_records(), true);
    expect_code(import_with(&sources, &input, true), "BUILD_MISMATCH");

    // Missing footer on the skills index page.
    let mut fixture = SyntheticFixture::new();
    fixture.index = fixture.index.replace(
        "<p class=\"wiki-build quiet\"><span data-in=\"en\">From the game’s code as of build</span> 20261224.1 ·b9cdbd537.</p>",
        "",
    );
    assert!(!fixture.index.contains("wiki-build"));
    let sources = fixture.sources();
    let input = make_input(&sources, default_records(), true);
    expect_code(import_with(&sources, &input, true), "BUILD_MISMATCH");
    // Without --require-build-match the record extractor still refuses a
    // non-build-identical source (no stale fallback).
    let input = make_input(&sources, default_records(), false);
    expect_code(import_with(&sources, &input, false), "BUILD_MISMATCH");

    // Reference build pin mismatch in the input spec itself.
    let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
    value["reference"]["build"] = json!("20261217.1");
    assert_eq!(
        parse_content_input(&value.to_string()).unwrap_err().code(),
        "PROVENANCE_MISMATCH"
    );
}

#[test]
fn class_scope_and_class_generic_rules_are_enforced() {
    let fixture = SyntheticFixture::new();
    let sources = fixture.sources();

    // Non-Sorceress class_id for the mana extractor.
    let mut records = default_records();
    records[0]["args"]["class_id"] = json!("amazon");
    records[0]["id"] = json!("amazon.initial_mana");
    let input = make_input(&sources, records, true);
    expect_code(
        import_with(&sources, &input, true),
        "EXTRACTOR_CLASS_UNSUPPORTED",
    );

    // Non-Sorceress class_id for the opening-skills extractor.
    let mut records = default_records();
    records[1]["args"]["class_id"] = json!("barbarian");
    records[1]["id"] = json!("barbarian.opening_skills");
    let input = make_input(&sources, records, true);
    expect_code(
        import_with(&sources, &input, true),
        "EXTRACTOR_CLASS_UNSUPPORTED",
    );

    // Class-scoped record id must bind to the validated class_id.
    let mut records = default_records();
    records[1]["id"] = json!("barbarian.opening_skills");
    let input = make_input(&sources, records, true);
    expect_code(import_with(&sources, &input, true), "CLASS_CONTEXT_INVALID");

    let mut records = default_records();
    records[0]["id"] = json!("amazon.initial_mana");
    let input = make_input(&sources, records, true);
    expect_code(import_with(&sources, &input, true), "CLASS_CONTEXT_INVALID");

    // Missing class_id args.
    let mut records = default_records();
    records[1].as_object_mut().unwrap().remove("args");
    let input = make_input(&sources, records, true);
    expect_code(import_with(&sources, &input, true), "CLASS_CONTEXT_INVALID");

    // Class-generic run.first_hand stays class-generic: args are rejected.
    let mut records = default_records();
    records[0] = json!({
        "id": "run.first_hand",
        "type": "run.first_hand",
        "extractor": "wiki.run.first_hand",
        "sources": ["wiki.attributes", "wiki.stats"],
        "args": { "class_id": "sorceress" }
    });
    let input = make_input(&sources, records, true);
    expect_code(import_with(&sources, &input, true), "FIELD_INVALID");

    // Tampered manifest data class_id/value cannot pass validation (even
    // before hash checks).
    let imported = import_fixture(&fixture).unwrap();
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][0]["data"]["class_id"] = json!("barbarian");
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "CLASS_CONTEXT_INVALID"
    );
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][0]["data"]["mana_at_level_1"] = json!(70);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "FIELD_INVALID"
    );
}

#[test]
fn wrong_skill_numbers_and_swapped_claim_pages_fail_explicitly() {
    // Wrong Fire Bolt damage on both #what and #levels.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replace("for 21 damage.", "for 22 damage.");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Wrong Charged Bolt spark count.
    let mut fixture = SyntheticFixture::new();
    fixture.charged = fixture
        .charged
        .replace("Fires 5 sparks of lightning", "Fires 4 sparks of lightning");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Wrong Charged Bolt damage.
    let mut fixture = SyntheticFixture::new();
    fixture.charged = fixture
        .charged
        .replace("for 11 damage each.", "for 12 damage each.");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Wrong Ice Bolt pierce count.
    let mut fixture = SyntheticFixture::new();
    fixture.ice = fixture
        .ice
        .replace("pierces 1 and chills", "pierces 2 and chills");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Wrong Ice Bolt damage.
    let mut fixture = SyntheticFixture::new();
    fixture.ice = fixture.ice.replace("for 18 damage.", "for 19 damage.");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Wrong recharge decimal in the levels table row.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replace("<td>0.85<span", "<td>0.84<span");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Wrong skill row levels in the index page.
    let mut fixture = SyntheticFixture::new();
    fixture.index = fixture
        .index
        .replace("Fire Bolt</span><span data-in=\"ko\" lang=\"ko\">화염탄</span></span><span class=\"wiki-row-meta\">1 · 8</span>",
                 "Fire Bolt</span><span data-in=\"ko\" lang=\"ko\">화염탄</span></span><span class=\"wiki-row-meta\">2 · 8</span>");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Skill page swapped with another skill's identity: Fire Bolt page with
    // Charged Bolt hero icon (duplicate skill page role).
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture
        .fire
        .replace("data-icon=\"Fire Bolt\"", "data-icon=\"Charged Bolt\"");
    expect_code(import_fixture(&fixture), "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS");

    // Skill page whose level-1 row states another skill's numbers while the
    // hero still claims Fire Bolt.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replace("for 21 damage.", "for 18 damage.");
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Missing expected caption claim.
    let mut fixture = SyntheticFixture::new();
    fixture.charged = fixture.charged.replace(CHARGED_NOTES[2], "A spark flies.");
    expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");

    // Wrong mana table value.
    let mut fixture = SyntheticFixture::new();
    fixture.attributes = fixture.attributes.replace(
        "<td>35</td><td>2</td><td>2</td>",
        "<td>36</td><td>2</td><td>2</td>",
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // Mana globe claim missing from the stats page.
    let mut fixture = SyntheticFixture::new();
    fixture.stats = fixture.stats.replace(
        "no skill uses mana here, so the globe stays full.",
        "mana is spent.",
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");

    // Wrong manifest typed numbers are rejected before hashes.
    let fixture = SyntheticFixture::new();
    let imported = import_fixture(&fixture).unwrap();
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][1]["data"]["skills"][0]["damage_per_projectile_at_level_1"] =
        json!(22);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "FIELD_INVALID"
    );
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][1]["data"]["skills"][1]["cast_rng"]["fan_draws_at_level_1"] =
        json!(4);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "FIELD_INVALID"
    );
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][1]["data"]["skills"][2]["pierce_count"] = json!(0);
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "FIELD_INVALID"
    );
    let mut manifest_value = imported.content_manifest().unwrap().to_json_value();
    manifest_value["records"][1]["data"]["skills"][1]["recharge_seconds"]["decimal"] =
        json!("1.35");
    assert_eq!(
        ContentManifest::from_json_value(&manifest_value)
            .unwrap_err()
            .code(),
        "FIELD_INVALID"
    );
}

#[test]
fn machine_paths_portable_uri_policy_and_stock_roots_fail_explicitly() {
    let fixture = SyntheticFixture::new();
    let sources = fixture.sources();

    // Absolute machine path as a source URI.
    let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
    value["sources"][0]["uri"] = json!(
        "/Users/smurf/games/d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"
    );
    assert_eq!(
        parse_content_input(&value.to_string()).unwrap_err().code(),
        "MACHINE_SPECIFIC_PATH"
    );

    // Machine path in the description text.
    let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
    value["description"] = json!("read from /Users/smurf/games reference");
    assert_eq!(
        parse_content_input(&value.to_string()).unwrap_err().code(),
        "MACHINE_SPECIFIC_PATH"
    );

    // Traversal / backslash / drive URIs.
    for bad_uri in [
        "test/wiki/../secret/index.html",
        "test\\wiki\\attributes\\index.html",
        "C:/wiki/attributes/index.html",
        "test/wiki/audio/index.html",
    ] {
        let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
        value["sources"][0]["uri"] = json!(bad_uri);
        let error = parse_content_input(&value.to_string()).unwrap_err();
        assert!(
            matches!(
                error.code(),
                "MACHINE_SPECIFIC_PATH"
                    | "PATH_INVALID"
                    | "MEDIA_PATH_REJECTED"
                    | "PATH_EXTENSION_REJECTED"
            ),
            "unexpected error for {bad_uri}: {error:?}"
        );
    }

    // URI extension outside the wiki-html allow-list.
    let mut value = serde_json::from_str::<Value>(&fixture.input()).unwrap();
    value["sources"][0]["uri"] = json!("test/wiki/attributes/index.json");
    assert_eq!(
        parse_content_input(&value.to_string()).unwrap_err().code(),
        "PATH_EXTENSION_REJECTED"
    );

    // Stock-table sources may never feed the new semantic extractors.
    let stamp_bytes = b"{\"app\":\"2026.1224.1\"}";
    let input = json!({
        "schema": "d2rust.content-input/1",
        "mode": "normalize",
        "description": "Stock sources must be refused for Sorceress opening records.",
        "reference": reference_value(),
        "require_build_match": true,
        "sources": [
            {
                "id": "stock.one",
                "kind": "stock-table",
                "stamp_uri": "desktop-stamp.json",
                "sha256": sha256_hex(stamp_bytes),
                "bytes": stamp_bytes.len(),
            },
            {
                "id": "stock.two",
                "kind": "stock-table",
                "stamp_uri": "desktop-stamp.json",
                "sha256": sha256_hex(stamp_bytes),
                "bytes": stamp_bytes.len(),
            }
        ],
        "records": [
            {
                "id": "sorceress.initial_mana",
                "type": "class.initial_mana",
                "extractor": "wiki.class_table.initial_mana",
                "sources": ["stock.one", "stock.two"],
                "args": { "class_id": "sorceress" }
            }
        ]
    })
    .to_string();
    assert_eq!(
        parse_content_input(&input).unwrap_err().code(),
        "SOURCE_NOT_AUTHORITATIVE"
    );

    // The new fixture has no stock root fallback: without a reference root
    // the native provider refuses to resolve its wiki sources.
    let provider = d2s_content::NativeFsProvider::new(None, None).unwrap();
    let error = import_content_text(NEW_FIXTURE, &provider, ImportOptions::default())
        .expect_err("missing reference root");
    assert_eq!(error.code(), "REFERENCE_ROOT_MISSING");

    // A stock root alone does not satisfy wiki-html source resolution.
    let stock_root = temp_dir("stock-root");
    fs::write(stock_root.path().join("desktop-stamp.json"), stamp_bytes).unwrap();
    let provider = d2s_content::NativeFsProvider::new(None, Some(stock_root.path())).unwrap();
    let error = import_content_text(NEW_FIXTURE, &provider, ImportOptions::default())
        .expect_err("stock root only");
    assert_eq!(error.code(), "REFERENCE_ROOT_MISSING");

    let _ = sources;
}

#[test]
fn synthetic_native_provider_import_matches_memory_provider() {
    let fixture = SyntheticFixture::new();
    let root = temp_dir("synthetic-native");
    let sources = fixture.sources();
    for source in &sources {
        write_under(root.path(), source.uri, &source.bytes);
    }
    let provider =
        d2s_content::NativeFsProvider::new(Some(root.path()), None).expect("native provider");
    let input = make_input(&sources, default_records(), true);
    let native = import_content_text(&input, &provider, ImportOptions::default()).unwrap();
    let memory = import_with(&sources, &input, true).unwrap();
    assert_eq!(
        native.to_canonical_json_line().unwrap(),
        memory.to_canonical_json_line().unwrap()
    );
    assert_eq!(provider.read_count(), 6);
}

#[test]
fn record_type_and_extractor_metadata_reflect_new_types() {
    assert_eq!(
        RecordType::parse("class.initial_mana"),
        Some(RecordType::ClassMana)
    );
    assert_eq!(
        RecordType::parse("class.opening_skills"),
        Some(RecordType::ClassOpeningSkills)
    );
    assert_eq!(RecordType::ClassMana.as_str(), "class.initial_mana");
    assert_eq!(
        RecordType::ClassOpeningSkills.as_str(),
        "class.opening_skills"
    );
    assert!(RecordType::ClassMana.is_class_scoped());
    assert!(RecordType::ClassOpeningSkills.is_class_scoped());
    assert_eq!(RecordType::ClassMana.required_source_count(), 2);
    assert_eq!(RecordType::ClassOpeningSkills.required_source_count(), 4);
    assert_eq!(
        RecordType::ClassOpeningSkills.class_scoped_id_suffix(),
        Some("opening_skills")
    );
    assert_eq!(RecordType::RunFirstHand.class_scoped_id_suffix(), None);
    assert_eq!(RecordType::RunInitialSkills.class_scoped_id_suffix(), None);
    assert_eq!(
        OpeningSkillId::parse("fire_bolt"),
        Some(OpeningSkillId::FireBolt)
    );
    assert_eq!(
        OpeningSkillId::parse("charged_bolt"),
        Some(OpeningSkillId::ChargedBolt)
    );
    assert_eq!(
        OpeningSkillId::parse("ice_bolt"),
        Some(OpeningSkillId::IceBolt)
    );
    assert_eq!(OpeningSkillId::parse("inferno"), None);
    assert_eq!(SkillTree::parse("lightning"), Some(SkillTree::Lightning));
}

// ——— Temp directory helper for native-provider tests ———

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn temp_dir(prefix: &str) -> TempDir {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "d2rust-sorceress-opening-{prefix}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temp dir");
    TempDir { path }
}

fn write_under(root: &Path, relative: &str, bytes: &[u8]) {
    let mut path = root.to_path_buf();
    for segment in relative.split('/') {
        path.push(segment);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, bytes).expect("write file");
}

// ——— Opt-in real-wiki integration (no synthetic fallback) ———

#[test]
fn optional_real_wiki_sorceress_opening_matches_expected_hashes() {
    let Some(root) = std::env::var_os("D2S_REFERENCE_ROOT") else {
        eprintln!(
            "D2S_REFERENCE_ROOT is not set; skipping real-wiki Sorceress opening integration test"
        );
        return;
    };
    assert!(
        !root.is_empty(),
        "D2S_REFERENCE_ROOT must not be empty when set"
    );
    let root_path = PathBuf::from(&root);
    assert!(
        root_path.is_dir(),
        "D2S_REFERENCE_ROOT must point to an existing directory: {}",
        root_path.display()
    );
    let provider = d2s_content::NativeFsProvider::new(Some(&root_path), None).unwrap();
    let imported = import_content_text(
        NEW_FIXTURE,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .unwrap_or_else(|error| panic!("real wiki Sorceress opening import failed: {error:?}"));
    let manifest = imported.content_manifest().unwrap();
    let canonical = imported.to_canonical_json_line().unwrap();
    let actual_content_hash = manifest.content_hash().as_str().to_owned();
    let actual_canonical_sha = sha256_hex(canonical.as_bytes());
    println!(
        "real-wiki Sorceress opening: content_hash={actual_content_hash} canonical_sha256={actual_canonical_sha}"
    );
    assert_eq!(actual_content_hash, EXPECTED_CONTENT_HASH);
    assert_eq!(actual_canonical_sha, EXPECTED_CANONICAL_SHA256);
    assert_eq!(manifest.records().len(), 2);
    assert_eq!(manifest.sources().len(), 6);
    assert_eq!(
        manifest
            .record("sorceress.initial_mana")
            .unwrap()
            .record_hash()
            .as_str(),
        EXPECTED_MANA_RECORD_HASH
    );
    assert_eq!(
        manifest
            .record("sorceress.opening_skills")
            .unwrap()
            .record_hash()
            .as_str(),
        EXPECTED_SKILLS_RECORD_HASH
    );
    assert!(!canonical.contains("/Users/"));
    assert!(!canonical.contains(&root_path.to_string_lossy().to_string()));

    // Round-trip equals the imported manifest.
    let parsed = ContentManifest::parse_json(&canonical).unwrap();
    assert_eq!(&parsed, manifest);

    // Typed accessors on the real manifest.
    let opening = manifest.sorceress_opening().unwrap();
    assert_eq!(opening.mana().mana_at_level_1(), 35);
    assert_eq!(opening.mana().mana_per_level(), 2);
    assert_eq!(opening.mana().mana_per_energy_past_start(), 2);
    assert_eq!(opening.mana().regular_cast_mana_cost(), 0);
    assert_eq!(opening.mana().globe_behavior().as_str(), "stays_full");
    assert_eq!(opening.fire_bolt().damage_per_projectile_at_level_1(), 21);
    assert_eq!(opening.fire_bolt().speed_units_per_second(), 420);
    assert_eq!(
        opening.charged_bolt().damage_per_projectile_at_level_1(),
        11
    );
    assert_eq!(opening.charged_bolt().projectile_count_at_level_1(), 5);
    assert_eq!(opening.charged_bolt().speed_units_per_second(), 252);
    assert_eq!(opening.charged_bolt().lifetime_seconds().decimal(), "2.744");
    assert_eq!(opening.charged_bolt().recharge_seconds().decimal(), "1.36");
    assert_eq!(opening.ice_bolt().damage_per_projectile_at_level_1(), 18);
    assert_eq!(opening.ice_bolt().pierce_count(), 1);
    assert_eq!(
        opening
            .ice_bolt()
            .chill_seconds()
            .map(d2s_content::SourcedDecimal::decimal),
        Some("1.2")
    );
    assert_eq!(opening.ice_bolt().recharge_seconds().decimal(), "1.2");
    assert_eq!(
        opening.opening_skills().target_range_units(),
        d2s_content::TARGET_RANGE_UNITS
    );

    // CLI wrapper with the real reference root writes only to a temporary
    // ignored artifacts path and matches directly.
    let repo = temp_dir("real-cli");
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/content/sorceress-opening.input.json");
    let root_string = root.to_string_lossy().to_string();
    let outcome = d2s_content::run_native_cli(
        &[
            "--input".to_owned(),
            fixture_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/content/sorceress-opening.content.json".to_owned(),
        ],
        repo.path(),
        Some(root_string.as_str()),
        None,
    )
    .unwrap();
    let d2s_content::CliOutcome::Written {
        out_path, summary, ..
    } = outcome
    else {
        panic!("expected written output");
    };
    assert!(summary.contains(EXPECTED_CONTENT_HASH));
    assert_eq!(
        sha256_hex(&fs::read_to_string(out_path).unwrap().into_bytes()),
        EXPECTED_CANONICAL_SHA256
    );
}

#[test]
fn old_four_record_fixtures_and_manifest_schemas_are_untouched_by_new_fixture() {
    // The new fixture is self-contained; the old Sorceress four-record input
    // still parses to its original shape and the new fixture never carries a
    // generic run record.
    let new_value = serde_json::from_str::<Value>(NEW_FIXTURE).unwrap();
    let record_ids: Vec<&str> = new_value["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        record_ids,
        vec!["sorceress.initial_mana", "sorceress.opening_skills"]
    );
    assert!(
        new_value["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|record| !record["id"].as_str().unwrap().starts_with("run."))
    );
    // Canonical JSON helper stays consistent with the checked-in fixture.
    let value = serde_json::from_str::<Value>(NEW_FIXTURE).unwrap();
    assert!(canonical_json(&value).is_ok());
}

// ——— Corrigendum: duplicated scoped selectors must be ambiguous, not "first wins" ———

const HERO_COLD_LIST: &str = "<dl class=\"wiki-facts\"><div><dt><span data-in=\"en\">Skill</span></dt><dd><span data-in=\"en\">Sorceress</span> · <span data-in=\"en\">Cold Skills</span></dd></div><div><dt><span data-in=\"en\">Element</span></dt><dd><span data-in=\"en\">Cold</span></dd></div></dl>";
const WHAT_22_LIST: &str = "<dl class=\"wiki-facts\"><div><dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span></dd></div></dl>";
const WHAT_22_INNER: &str = "<div><dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span></dd></div>";
const WHAT_22_SINGLE_DL: &str = "<dl class='wiki-facts'><div><dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span></dd></div></dl>";

#[test]
fn duplicate_hero_fact_list_fails_explicitly_not_first_wins() {
    let baseline = import_fixture(&SyntheticFixture::new()).expect("baseline synthetic import");
    assert_eq!(
        baseline.content_manifest().unwrap().records()[0].data(),
        &RecordData::ClassMana(
            RecordData::from_json_value(
                RecordType::ClassMana,
                &json!({
                    "class_id": "sorceress",
                    "mana_at_level_1": 35,
                    "mana_per_level": 2,
                    "mana_per_energy_past_start": 2,
                    "starting_energy": 35,
                    "regular_cast_mana_cost": 0,
                    "globe_behavior": "stays_full"
                }),
                "sorceress.initial_mana",
                "records[0].data"
            )
            .unwrap()
            .into_class_mana_for_test()
        )
    );

    // Second contradictory Cold Skills hero facts list inside the same
    // div.wiki-hero (after the existing inner div): the first-wins `.find`
    // selector used to certify the Fire Bolt page silently.
    let mut fixture = SyntheticFixture::new();
    let needle = "</dl></div></div>\n<section id=\"what\">";
    assert_eq!(fixture.fire.matches(needle).count(), 1);
    fixture.fire = fixture.fire.replacen(
        needle,
        &format!("</dl></div>{HERO_COLD_LIST}</div>\n<section id=\"what\">"),
        1,
    );
    // Declared source sha256/bytes are recomputed from the mutated page by
    // fixture.sources(), so verification passes and extraction is reached.
    let sources = fixture.sources();
    let fire_source = sources
        .iter()
        .find(|source| source.id == "wiki.fire-bolt")
        .unwrap();
    assert_eq!(
        fire_source.spec()["sha256"].as_str().unwrap(),
        sha256_hex(fire_source.bytes.as_slice())
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    let message = error.to_string();
    assert!(
        message.contains("expected exactly one dl.wiki-facts list inside div.wiki-hero, found 2"),
        "unexpected message: {message}"
    );
    assert!(
        message.contains("wiki.fire-bolt"),
        "unexpected message: {message}"
    );

    // The same contradiction inside the inner wrapper div (still hero scope).
    let mut fixture = SyntheticFixture::new();
    let inner_needle = "</dl></div></div>\n<section id=\"what\">";
    fixture.fire = fixture.fire.replacen(
        inner_needle,
        &format!("</dl>{HERO_COLD_LIST}</div></div>\n<section id=\"what\">"),
        1,
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");

    // A second div.wiki-hero container is ambiguous too.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replace(
        "</article></body></html>",
        "<div class=\"wiki-hero\"></div></article></body></html>",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected exactly one div.wiki-hero block, found 2"),
        "unexpected message: {error}"
    );

    // Missing hero facts list is explicit.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture
        .fire
        .replacen("<div><dl class=\"wiki-facts\">", "<div><dl>", 1);
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected one dl.wiki-facts list inside div.wiki-hero was not found"),
        "unexpected message: {error}"
    );
}

#[test]
fn duplicate_what_fact_list_fails_explicitly_not_first_wins() {
    // Second #what facts list with contradictory 22-damage Fire Bolt: the
    // first-wins `.find` selector used to certify the 21-damage list.
    let mut fixture = SyntheticFixture::new();
    let needle = "</dl></section>\n<section id=\"notes\">";
    assert_eq!(fixture.fire.matches(needle).count(), 1);
    fixture.fire = fixture.fire.replacen(
        needle,
        &format!("</dl>{WHAT_22_LIST}</section>\n<section id=\"notes\">"),
        1,
    );
    let sources = fixture.sources();
    let fire_source = sources
        .iter()
        .find(|source| source.id == "wiki.fire-bolt")
        .unwrap();
    assert_eq!(
        fire_source.spec()["sha256"].as_str().unwrap(),
        sha256_hex(fire_source.bytes.as_slice())
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    let message = error.to_string();
    assert!(
        message.contains("expected exactly one dl.wiki-facts list inside section#what, found 2"),
        "unexpected message: {message}"
    );
    assert!(
        message.contains("wiki.fire-bolt"),
        "unexpected message: {message}"
    );

    // Second #what list placed before the valid one is also ambiguous.
    let mut fixture = SyntheticFixture::new();
    let start = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2>";
    assert_eq!(fixture.fire.matches(start).count(), 1);
    fixture.fire = fixture
        .fire
        .replacen(start, &format!("{start}{WHAT_22_LIST}"), 1);
    expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");

    // Missing #what facts list is explicit.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = fixture.fire.replacen(
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\">",
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl>",
        1,
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected one dl.wiki-facts list inside section#what was not found"),
        "unexpected message: {error}"
    );
}

#[test]
fn duplicate_skill_tree_heading_and_missing_heading_fail_explicitly() {
    // Second Cold Skills h3 inside the Fire tree: the first-wins `.first()`
    // heading selector used to certify the Fire tree silently.
    let mut fixture = SyntheticFixture::new();
    let fire_heading = "<div class=\"wiki-tree\"><h3><span data-in=\"en\">Fire Skills</span></h3>";
    assert_eq!(fixture.index.matches(fire_heading).count(), 1);
    fixture.index = fixture.index.replacen(
        fire_heading,
        "<div class=\"wiki-tree\"><h3><span data-in=\"en\">Fire Skills</span></h3><h3><span data-in=\"en\">Cold Skills</span></h3>",
        1,
    );
    let sources = fixture.sources();
    let index_source = sources
        .iter()
        .find(|source| source.id == "wiki.sorceress-skills")
        .unwrap();
    assert_eq!(
        index_source.spec()["sha256"].as_str().unwrap(),
        sha256_hex(index_source.bytes.as_slice())
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    let message = error.to_string();
    assert!(
        message.contains("expected exactly one h3 heading inside wiki-tree block, found 2"),
        "unexpected message: {message}"
    );
    assert!(
        message.contains("wiki.sorceress-skills"),
        "unexpected message: {message}"
    );

    // Second identical Fire Skills h3 in the Fire tree is ambiguous too.
    let mut fixture = SyntheticFixture::new();
    fixture.index = fixture.index.replacen(
        fire_heading,
        "<div class=\"wiki-tree\"><h3><span data-in=\"en\">Fire Skills</span></h3><h3><span data-in=\"en\">Fire Skills</span></h3>",
        1,
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");

    // Missing heading in a tree block is explicit.
    let mut fixture = SyntheticFixture::new();
    fixture.index = fixture
        .index
        .replacen(fire_heading, "<div class=\"wiki-tree\">", 1);
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected one h3 heading inside wiki-tree block was not found"),
        "unexpected message: {error}"
    );
}

#[test]
fn unrelated_duplicate_content_outside_scopes_is_not_rejected() {
    let baseline = import_fixture(&SyntheticFixture::new()).unwrap();
    let baseline_manifest = baseline.content_manifest().unwrap();

    let mut fixture = SyntheticFixture::new();
    // Extra facts list after #levels: outside div.wiki-hero and section#what.
    assert_eq!(fixture.fire.matches("</article></body></html>").count(), 1);
    fixture.fire = fixture.fire.replacen(
        "</article></body></html>",
        &format!("{HERO_COLD_LIST}</article></body></html>"),
        1,
    );
    // Extra h3 outside the wiki-tree blocks in the skills index.
    fixture.index = fixture.index.replacen(
        "</article></body></html>",
        "<h3><span data-in=\"en\">Cold Skills</span></h3></article></body></html>",
        1,
    );
    let imported = import_fixture(&fixture)
        .expect("unrelated duplicates outside selected scopes must not reject");
    let manifest = imported.content_manifest().unwrap();
    assert_eq!(manifest.records().len(), 2);
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            manifest.record(id).unwrap().data(),
            baseline_manifest.record(id).unwrap().data()
        );
        assert_eq!(
            manifest.record(id).unwrap().record_hash(),
            baseline_manifest.record(id).unwrap().record_hash()
        );
    }
    assert_ne!(
        manifest.content_hash(),
        baseline_manifest.content_hash(),
        "source bytes changed, so the content hash changes while records stay identical"
    );
    let parsed = ContentManifest::parse_json(&imported.to_canonical_json_line().unwrap()).unwrap();
    assert_eq!(&parsed, manifest);
    assert_eq!(
        manifest
            .sorceress_opening()
            .unwrap()
            .fire_bolt()
            .damage_per_projectile_at_level_1(),
        21
    );
}

fn replace_exactly_one(html: &str, needle: &str, replacement: &str, name: &str) -> String {
    let count = html.matches(needle).count();
    assert_eq!(
        count, 1,
        "{name}: expected mutation needle to occur exactly once, found {count}"
    );
    html.replacen(needle, replacement, 1)
}

fn real_wiki_corrigendum_attacks(root_path: &Path) {
    // Load the actual pinned wiki pages read-only and verify their pinned
    // sha256/bytes before altering anything.
    let fixture_value: Value = serde_json::from_str(NEW_FIXTURE).unwrap();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for spec in fixture_value["sources"].as_array().unwrap() {
        let uri = spec["uri"].as_str().unwrap().to_owned();
        let declared_sha = spec["sha256"].as_str().unwrap().to_owned();
        let declared_len = spec["bytes"].as_u64().unwrap();
        let bytes = fs::read(root_path.join(&uri))
            .unwrap_or_else(|error| panic!("cannot read pinned source {uri}: {error}"));
        assert_eq!(sha256_hex(&bytes), declared_sha, "pinned source hash {uri}");
        assert_eq!(
            bytes.len() as u64,
            declared_len,
            "pinned source bytes {uri}"
        );
        files.push((uri, bytes));
    }

    // Positive control: unaltered pinned pages still import to the exact
    // accepted hashes.
    let mut baseline_provider = MemoryInputProvider::new();
    for (uri, bytes) in &files {
        baseline_provider.insert_wiki_html(uri, bytes.clone());
    }
    let baseline = import_content_text(
        NEW_FIXTURE,
        &baseline_provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .unwrap_or_else(|error| panic!("unaltered pinned import failed: {error:?}"));
    let baseline_manifest = baseline.content_manifest().unwrap();
    assert_eq!(
        baseline_manifest.content_hash().as_str(),
        EXPECTED_CONTENT_HASH
    );
    assert_eq!(
        sha256_hex(baseline.to_canonical_json_line().unwrap().as_bytes()),
        EXPECTED_CANONICAL_SHA256
    );

    let bytes_for = |suffix: &str| -> Vec<u8> {
        files
            .iter()
            .find(|(uri, _)| uri.ends_with(suffix))
            .unwrap_or_else(|| panic!("missing source ending with {suffix}"))
            .1
            .clone()
    };
    let uri_for = |suffix: &str| -> String {
        files
            .iter()
            .find(|(uri, _)| uri.ends_with(suffix))
            .unwrap_or_else(|| panic!("missing source ending with {suffix}"))
            .0
            .clone()
    };
    let fire_uri = uri_for("skills/sorceress/fire-bolt/index.html");
    let index_uri = uri_for("skills/sorceress/index.html");
    let attributes_uri = uri_for("wiki/attributes/index.html");

    let mutated_input =
        |mutated_uri: &str, mutated_bytes: &[u8]| -> (String, MemoryInputProvider) {
            let mut provider = MemoryInputProvider::new();
            for (uri, bytes) in &files {
                if uri == mutated_uri {
                    provider.insert_wiki_html(uri, mutated_bytes.to_vec());
                } else {
                    provider.insert_wiki_html(uri, bytes.clone());
                }
            }
            let mut value = fixture_value.clone();
            for spec in value["sources"].as_array_mut().unwrap() {
                if spec["uri"].as_str().unwrap() == mutated_uri {
                    // Update the declared length/sha256 so source verification
                    // passes and the extractor (not hash prevalidation) rejects
                    // the conflicting structure.
                    spec["sha256"] = json!(sha256_hex(mutated_bytes));
                    spec["bytes"] = json!(mutated_bytes.len());
                }
            }
            (serde_json::to_string(&value).unwrap(), provider)
        };

    let run_attack_code = |name: &str,
                           mutated_uri: &str,
                           mutated_bytes: Vec<u8>,
                           expected_codes: &[&str],
                           expected_phrase: Option<&str>,
                           expected_label: &str| {
        let mutated_sha = sha256_hex(&mutated_bytes);
        let mutated_len = mutated_bytes.len();
        let (input_text, provider) = mutated_input(mutated_uri, &mutated_bytes);
        let error = match import_content_text(
            &input_text,
            &provider,
            ImportOptions {
                require_build_match: true,
            },
        ) {
            Ok(imported) => panic!(
                "{name}: conflicting pinned page was certified ({})",
                imported.summary()
            ),
            Err(error) => error,
        };
        assert!(
            expected_codes.contains(&error.code()),
            "{name}: expected one of {expected_codes:?}, got {} ({error:?})",
            error.code()
        );
        let message = error.to_string();
        if let Some(phrase) = expected_phrase {
            assert!(
                message.contains(phrase),
                "{name}: missing phrase {phrase:?}: {message}"
            );
        }
        assert!(
            message.contains(expected_label) || message.contains(mutated_uri),
            "{name}: missing source label {expected_label:?} or URI {mutated_uri:?}: {message}"
        );
        for forbidden in [
            "SOURCE_HASH_MISMATCH",
            "SOURCE_SIZE_MISMATCH",
            "NON_TEXT_SOURCE_REJECTED",
            "BINARY_SOURCE_REJECTED",
        ] {
            assert_ne!(error.code(), forbidden, "{name}: wrong rejection stage");
        }
        // No manifest exists, so no verified accessor can certify the result.
        assert!(
            import_content_text(
                &input_text,
                &provider,
                ImportOptions {
                    require_build_match: true,
                },
            )
            .is_err()
        );
        println!(
            "real-wiki Sorceress attack {name}: uri={mutated_uri} mutated_bytes={mutated_len} mutated_sha256={mutated_sha} rejected code={} detail={message}",
            error.code()
        );
    };
    let run_attack = |name: &str,
                      mutated_uri: &str,
                      mutated_bytes: Vec<u8>,
                      expected_phrase: &str,
                      expected_label: &str| {
        run_attack_code(
            name,
            mutated_uri,
            mutated_bytes,
            &["EXTRACTOR_LAYOUT_UNSUPPORTED"],
            Some(expected_phrase),
            expected_label,
        );
    };

    // Positive mutation: comments containing closing-tag text are ignored like
    // the DOM, and nested formatting (<b>) plus extra spaces inside an English
    // cell keep the same complete English value. Records must stay identical.
    let run_positive = |name: &str, mutated_uri: &str, mutated_bytes: Vec<u8>| {
        let mutated_sha = sha256_hex(&mutated_bytes);
        let mutated_len = mutated_bytes.len();
        let (input_text, provider) = mutated_input(mutated_uri, &mutated_bytes);
        let imported = import_content_text(
            &input_text,
            &provider,
            ImportOptions {
                require_build_match: true,
            },
        )
        .unwrap_or_else(|error| panic!("{name}: expected accepted pinned mutation: {error:?}"));
        let manifest = imported.content_manifest().unwrap();
        for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
            assert_eq!(
                manifest.record(id).unwrap().data(),
                baseline_manifest.record(id).unwrap().data(),
                "{name}: record data changed"
            );
            assert_eq!(
                manifest.record(id).unwrap().record_hash(),
                baseline_manifest.record(id).unwrap().record_hash(),
                "{name}: record hash changed"
            );
        }
        assert_ne!(
            manifest.content_hash(),
            baseline_manifest.content_hash(),
            "{name}: source bytes changed so content hash must change"
        );
        let parsed = ContentManifest::parse_json(&imported.to_canonical_json_line().unwrap())
            .expect("round-trip accepted manifest");
        assert_eq!(&parsed, manifest);
        println!(
            "real-wiki Sorceress accepted mutation {name}: uri={mutated_uri} mutated_bytes={mutated_len} mutated_sha256={mutated_sha} content_hash={} records=identical",
            manifest.content_hash()
        );
    };

    let fire_html = String::from_utf8(bytes_for("skills/sorceress/fire-bolt/index.html")).unwrap();
    let index_html = String::from_utf8(bytes_for("skills/sorceress/index.html")).unwrap();
    let attributes_html = String::from_utf8(bytes_for("wiki/attributes/index.html")).unwrap();

    // ——— Earlier balanced-hierarchy attacks (must keep rejecting) ———
    let hero_attack = replace_exactly_one(
        &fire_html,
        "</dl></div></div><section id=\"what\">",
        &format!("</dl></div>{HERO_COLD_LIST}</div><section id=\"what\">"),
        "hero attack",
    );
    run_attack(
        "hero-second-cold-facts-list",
        &fire_uri,
        hero_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside div.wiki-hero",
        "wiki.fire-bolt",
    );
    let what_attack = replace_exactly_one(
        &fire_html,
        "</dl></section><section id=\"notes\">",
        &format!("</dl>{WHAT_22_LIST}</section><section id=\"notes\">"),
        "what attack",
    );
    run_attack(
        "what-second-22-damage-list",
        &fire_uri,
        what_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what",
        "wiki.fire-bolt",
    );
    let anchor = "<div class=\"wiki-tree\"><h3><span data-in=\"en\">Fire Skills</span>";
    assert_eq!(index_html.matches(anchor).count(), 1, "fire tree anchor");
    let anchor_pos = index_html.find(anchor).unwrap();
    let h3_close_start = index_html[anchor_pos..]
        .find("</h3>")
        .expect("fire heading close")
        + anchor_pos;
    let mut sibling_heading = index_html.clone();
    sibling_heading.insert_str(
        h3_close_start + "</h3>".len(),
        "<h3><span data-in=\"en\">Cold Skills</span></h3>",
    );
    run_attack(
        "fire-tree-second-cold-heading",
        &index_uri,
        sibling_heading.into_bytes(),
        "expected exactly one h3 heading inside wiki-tree block",
        "wiki.sorceress-skills",
    );

    // ——— DeepSeek scope-truncation attacks ———
    // 1) #what containing a nested <section> around the old list, then a
    // second contradictory list before the outer close.
    let what_head = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\">";
    let nested_head = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><section><dl class=\"wiki-facts\">";
    let stage1 = replace_exactly_one(&fire_html, what_head, nested_head, "nested what head");
    let nested_section_attack = replace_exactly_one(
        &stage1,
        "</dl></section><section id=\"notes\">",
        &format!("</dl></section>{WHAT_22_LIST}</section><section id=\"notes\">"),
        "nested what tail",
    );
    run_attack(
        "what-nested-section-second-22-list",
        &fire_uri,
        nested_section_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what",
        "wiki.fire-bolt",
    );
    // 2) comment `<!-- </section> -->` must not close #what early.
    let comment_section_attack = replace_exactly_one(
        &fire_html,
        "</dl></section><section id=\"notes\">",
        &format!("</dl><!-- </section> -->{WHAT_22_LIST}</section><section id=\"notes\">"),
        "comment what close",
    );
    run_attack(
        "what-comment-close-second-22-list",
        &fire_uri,
        comment_section_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what",
        "wiki.fire-bolt",
    );
    // 3) comment `<!-- </div> -->` must not close hero early.
    let hero_comment_attack = replace_exactly_one(
        &fire_html,
        "</dl></div></div><section id=\"what\">",
        &format!("</dl></div><!-- </div> -->{HERO_COLD_LIST}</div><section id=\"what\">"),
        "comment hero close",
    );
    run_attack(
        "hero-comment-close-second-cold-list",
        &fire_uri,
        hero_comment_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside div.wiki-hero",
        "wiki.fire-bolt",
    );
    // 4) nested <h3> inside the Fire tree heading.
    let mut nested_heading = index_html.clone();
    nested_heading.insert_str(
        h3_close_start,
        "<h3><span data-in=\"en\">Cold Skills</span></h3>",
    );
    run_attack(
        "fire-tree-nested-h3",
        &index_uri,
        nested_heading.into_bytes(),
        "expected exactly one h3 heading inside wiki-tree block",
        "wiki.sorceress-skills",
    );

    // ——— English first-match cell attacks ———
    // 5) duplicate contradictory English damage sentence at row[1].
    let row1_damage_attack = replace_exactly_one(
        &fire_html,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span>",
        "row1 duplicate damage",
    );
    run_attack(
        "row1-duplicate-english-damage",
        &fire_uri,
        row1_damage_attack.into_bytes(),
        "must contain exactly one English value",
        "wiki.fire-bolt",
    );
    // 6a) duplicate level number: bare 1 plus an English 2.
    let level_attack = replace_exactly_one(
        &fire_html,
        "<tr><td>1</td><td><span data-in=\"en\">Fires 1 bolt",
        "<tr><td>1<span data-in=\"en\">2</span></td><td><span data-in=\"en\">Fires 1 bolt",
        "row level bare plus english",
    );
    run_attack(
        "level-cell-bare-plus-english-number",
        &fire_uri,
        level_attack.into_bytes(),
        "has text outside its English value",
        "wiki.fire-bolt",
    );
    // 6b) duplicate level number: two English numbers in the level cell.
    let level_two_attack = replace_exactly_one(
        &fire_html,
        "<tr><td>1</td><td><span data-in=\"en\">Fires 1 bolt",
        "<tr><td><span data-in=\"en\">1</span><span data-in=\"en\">2</span></td><td><span data-in=\"en\">Fires 1 bolt",
        "row level two english",
    );
    run_attack(
        "level-cell-two-english-numbers",
        &fire_uri,
        level_two_attack.into_bytes(),
        "must contain exactly one numeric value",
        "wiki.fire-bolt",
    );
    // 7) duplicate Recharge header label.
    let recharge_header_attack = replace_exactly_one(
        &fire_html,
        "<th><span data-in=\"en\">Recharge</span><span data-in=\"ko\" lang=\"ko\">재사용 대기</span></th>",
        "<th><span data-in=\"en\">Recharge</span><span data-in=\"en\">Recharge</span><span data-in=\"ko\" lang=\"ko\">재사용 대기</span></th>",
        "recharge header duplicate",
    );
    run_attack(
        "recharge-header-duplicate-english-label",
        &fire_uri,
        recharge_header_attack.into_bytes(),
        "must contain exactly one English label",
        "wiki.fire-bolt",
    );
    // 8) duplicate English unit span in the Recharge cell.
    let recharge_cell_attack = replace_exactly_one(
        &fire_html,
        "<td>0.85<span data-in=\"en\">s</span><span data-in=\"ko\" lang=\"ko\">초</span></td>",
        "<td>0.85<span data-in=\"en\">s</span><span data-in=\"en\">s</span><span data-in=\"ko\" lang=\"ko\">초</span></td>",
        "recharge cell duplicate unit",
    );
    run_attack(
        "recharge-cell-duplicate-english-unit",
        &fire_uri,
        recharge_cell_attack.into_bytes(),
        "recharge cell English unit span must be",
        "wiki.fire-bolt",
    );
    // 9) duplicate English values in the class attributes energy cell (the
    // class.initial_mana record's own English-cell extraction path).
    let attribute_energy_attack = replace_exactly_one(
        &attributes_html,
        "<tr><td><span data-in=\"en\">Sorceress</span><span data-in=\"ko\" lang=\"ko\">원소술사</span></td><td>10</td><td>25</td><td>10</td><td>35</td>",
        "<tr><td><span data-in=\"en\">Sorceress</span><span data-in=\"ko\" lang=\"ko\">원소술사</span></td><td>10</td><td>25</td><td>10</td><td><span data-in=\"en\">35</span><span data-in=\"en\">36</span></td>",
        "attributes energy duplicate",
    );
    run_attack(
        "class-attributes-duplicate-english-energy",
        &attributes_uri,
        attribute_energy_attack.into_bytes(),
        "must contain exactly one numeric value",
        "wiki.attributes",
    );

    // ——— DeepSeek adversarial set: attributes, raw-text, comments,
    // template, script/style inert, list auto-closing ———
    const WHAT_TAIL: &str = "</dl></section><section id=\"notes\">";
    let what_22_single = "<dl class='wiki-facts'><div><dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span></dd></div></dl>";
    let what_single = format!("</dl>{what_22_single}</section><section id=\"notes\">");
    let what_unquoted = "</dl><dl class=wiki-facts><div><dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span></dd></div></dl></section><section id=\"notes\">";
    let what_spaced = "</dl><dl class = \"wiki-facts\"><div><dt><span data-in=\"en\">At level 1</span></dt><dd><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span></dd></div></dl></section><section id=\"notes\">";
    let single_quote_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &what_single,
        "single-quoted extra facts",
    );
    run_attack(
        "what-second-list-single-quoted-class",
        &fire_uri,
        single_quote_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let unquoted_attack =
        replace_exactly_one(&fire_html, WHAT_TAIL, what_unquoted, "unquoted extra facts");
    run_attack(
        "what-second-list-unquoted-class",
        &fire_uri,
        unquoted_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let spaced_attack =
        replace_exactly_one(&fire_html, WHAT_TAIL, what_spaced, "spaced extra facts");
    run_attack(
        "what-second-list-spaced-attr",
        &fire_uri,
        spaced_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let extra_section_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!(
            "</dl></section><section id='what'>{WHAT_22_LIST}</section><section id=\"notes\">"
        ),
        "extra single-quoted section",
    );
    run_attack_code(
        "extra-active-single-quoted-what-section",
        &fire_uri,
        extra_section_attack.into_bytes(),
        &["WIKI_SECTION_AMBIGUOUS", "EXTRACTOR_LAYOUT_UNSUPPORTED"],
        Some("duplicate section #what"),
        "wiki.fire-bolt",
    );
    let duplicate_class_attr = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!(
            "</dl><dl class=\"wiki-facts\" class=\"wiki-facts\">{WHAT_22_INNER}</dl></section><section id=\"notes\">"
        ),
        "duplicate class attribute",
    );
    run_attack(
        "duplicate-class-attribute-on-dl",
        &fire_uri,
        duplicate_class_attr.into_bytes(),
        "duplicate attribute on <dl> (attributes: [\"class\"])",
        "wiki.fire-bolt",
    );
    let duplicate_id_attr = replace_exactly_one(
        &fire_html,
        "<section id=\"what\">",
        "<section id=\"what\" id=\"not-what\">",
        "duplicate id attribute",
    );
    run_attack(
        "duplicate-id-attribute-on-section",
        &fire_uri,
        duplicate_id_attr.into_bytes(),
        "duplicate attribute on <section> (attributes: [\"id\"])",
        "wiki.fire-bolt",
    );

    // Raw-text closing variants: `</script foo>` and `</style/>` close the
    // raw element in browsers, exposing the second active facts list.
    let script_foo_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!(
            "</dl><script>x</script foo>{WHAT_22_LIST}<script>y</script></section><section id=\"notes\">"
        ),
        "script foo close",
    );
    run_attack(
        "what-script-close-with-attr-hides-second-list",
        &fire_uri,
        script_foo_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let style_slash_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!(
            "</dl><style>x</style/>{WHAT_22_LIST}<style>y</style></section><section id=\"notes\">"
        ),
        "style slash close",
    );
    run_attack(
        "what-style-slash-close-hides-second-list",
        &fire_uri,
        style_slash_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );

    // Comment aliases and bogus declarations.
    let comment_bang_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!("</dl><!-- x --!>{WHAT_22_LIST}<!-- y --></section><section id=\"notes\">"),
        "comment --!>",
    );
    run_attack(
        "what-comment-bang-end-second-list",
        &fire_uri,
        comment_bang_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let comment_empty_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!("</dl><!-->{WHAT_22_LIST}<!-- --></section><section id=\"notes\">"),
        "comment <!-->",
    );
    run_attack(
        "what-abrupt-empty-comment-second-list",
        &fire_uri,
        comment_empty_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let comment_dash_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!("</dl><!--->{WHAT_22_LIST}<!-- --></section><section id=\"notes\">"),
        "comment <!--->",
    );
    run_attack(
        "what-abrupt-dash-comment-second-list",
        &fire_uri,
        comment_dash_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );
    let bogus_decl_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!("</dl><!x \">{what_22_single} \"></section><section id=\"notes\">"),
        "bogus declaration",
    );
    run_attack(
        "what-bogus-declaration-quote-hides-second-list",
        &fire_uri,
        bogus_decl_attack.into_bytes(),
        "expected exactly one dl.wiki-facts list inside section#what, found 2",
        "wiki.fire-bolt",
    );

    // Inert template / raw script / raw style content never satisfies evidence.
    let template_wrap_attack = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\">",
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><template><dl class=\"wiki-facts\">",
            "template wrap open",
        ),
        WHAT_TAIL,
        "</dl></template></section><section id=\"notes\">",
        "template wrap close",
    );
    run_attack(
        "what-facts-inside-template-rejected",
        &fire_uri,
        template_wrap_attack.into_bytes(),
        "inert <template> content is unsupported",
        "wiki.fire-bolt",
    );
    let template_mana_attack = replace_exactly_one(
        &attributes_html,
        "no skill uses mana here.",
        "<template>no skill uses mana here.</template>",
        "template mana claim",
    );
    run_attack(
        "mana-claim-inside-template-rejected",
        &attributes_uri,
        template_mana_attack.into_bytes(),
        "inert <template> content is unsupported",
        "wiki.attributes",
    );
    let script_mana_attack = replace_exactly_one(
        &attributes_html,
        "no skill uses mana here.",
        "<script>no skill uses mana here.</script>",
        "script mana claim",
    );
    run_attack_code(
        "mana-claim-inside-script-not-evidence",
        &attributes_uri,
        script_mana_attack.into_bytes(),
        &["EXTRACTOR_CLAIM_NOT_FOUND", "EXTRACTOR_LAYOUT_UNSUPPORTED"],
        Some("expected evidence sentence not found"),
        "wiki.attributes",
    );
    let style_mana_attack = replace_exactly_one(
        &attributes_html,
        "no skill uses mana here.",
        "<style>no skill uses mana here.</style>",
        "style mana claim",
    );
    run_attack_code(
        "mana-claim-inside-style-not-evidence",
        &attributes_uri,
        style_mana_attack.into_bytes(),
        &["EXTRACTOR_CLAIM_NOT_FOUND", "EXTRACTOR_LAYOUT_UNSUPPORTED"],
        Some("expected evidence sentence not found"),
        "wiki.attributes",
    );
    // `<script/>` in HTML5 starts raw text that consumes the rest of the page;
    // the required #what evidence is therefore absent (browser-faithful).
    let script_slash_attack = replace_exactly_one(
        &fire_html,
        "<section id=\"what\"><h2>",
        "<script/><section id=\"what\"><h2>",
        "script self-close before what",
    );
    run_attack_code(
        "script-self-close-consumes-what-evidence",
        &fire_uri,
        script_slash_attack.into_bytes(),
        &[
            "WIKI_SECTION_NOT_FOUND",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_CLAIM_NOT_FOUND",
            "BUILD_MISMATCH",
        ],
        None,
        "wiki.fire-bolt",
    );
    let style_slash_before_what = replace_exactly_one(
        &fire_html,
        "<section id=\"what\"><h2>",
        "<style/><section id=\"what\"><h2>",
        "style self-close before what",
    );
    run_attack_code(
        "style-self-close-consumes-what-evidence",
        &fire_uri,
        style_slash_before_what.into_bytes(),
        &[
            "WIKI_SECTION_NOT_FOUND",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_CLAIM_NOT_FOUND",
            "BUILD_MISMATCH",
        ],
        None,
        "wiki.fire-bolt",
    );
    // HTML5 list auto-closing: nested <li> splits the note sentence across
    // two list items, so no item has the complete required claim.
    let nested_li_attack = replace_exactly_one(
        &fire_html,
        "<li><span data-in=\"en\">Each bolt bursts on the first monster it hits.</span>",
        "<li><span data-in=\"en\">Each bolt bursts<li> on the first monster it hits.</span>",
        "nested li note",
    );
    run_attack_code(
        "nested-li-splits-note-sentence",
        &fire_uri,
        nested_li_attack.into_bytes(),
        &["EXTRACTOR_CLAIM_NOT_FOUND", "EXTRACTOR_LAYOUT_UNSUPPORTED"],
        None,
        "wiki.fire-bolt",
    );

    // ——— Kimi hidden-comment provenance attacks ———
    let hidden_stamp_attack = replace_exactly_one(
        &fire_html,
        "20261224.1 ·b9cdbd537",
        "<!-- </section> 20261224.1 · b9cdbd537 -->",
        "hidden build stamp comment",
    );
    run_attack_code(
        "hidden-comment-build-stamp-not-verified",
        &fire_uri,
        hidden_stamp_attack.into_bytes(),
        &["BUILD_MISMATCH", "EXTRACTOR_LAYOUT_UNSUPPORTED"],
        None,
        "wiki.fire-bolt",
    );
    let hidden_mana_attack = replace_exactly_one(
        &attributes_html,
        "no skill uses mana here.",
        "<!-- </section> no skill uses mana here. -->",
        "hidden mana claim comment",
    );
    run_attack_code(
        "hidden-comment-mana-claim-not-evidence",
        &attributes_uri,
        hidden_mana_attack.into_bytes(),
        &["EXTRACTOR_CLAIM_NOT_FOUND", "EXTRACTOR_LAYOUT_UNSUPPORTED"],
        Some("expected evidence sentence not found"),
        "wiki.attributes",
    );

    // ——— Kimi quoted raw end-tag + duplicate-class bypass ———
    const FIRE_BODY_TAG: &str = "<body class=\"site doc-page wiki\" data-title-en=\"Fire Bolt · Wiki · D2 Survivors\" data-title-ko=\"화염탄 · 위키 · D2 Survivors\">";
    const FIRE_WHAT_HEAD: &str = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\">";
    let quoted_raw_close_attack = replace_exactly_one(
        &fire_html,
        WHAT_TAIL,
        &format!(
            "</dl><script>x</script foo=\"><style>\"><dl class='not-facts' class='wiki-facts'>{WHAT_22_INNER}</dl></section><section id=\"notes\">"
        ),
        "quoted raw close duplicate class",
    );
    run_attack(
        "quoted-raw-close-foo-with-second-duplicate-class",
        &fire_uri,
        quoted_raw_close_attack.into_bytes(),
        "duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported",
        "wiki.fire-bolt",
    );

    // ——— DeepSeek SVG / foreign-content / noscript duplicate-attribute bypasses ———
    let svg_title_selfclose = replace_exactly_one(
        &fire_html,
        FIRE_BODY_TAG,
        &format!("{FIRE_BODY_TAG}<svg><title/></svg>"),
        "svg self-closed title insert",
    );
    let svg_title_selfclose_dup = replace_exactly_one(
        &svg_title_selfclose,
        FIRE_WHAT_HEAD,
        "<section id=\"what\" id=\"evil\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\" class=\"evil\">",
        "svg title duplicate attributes",
    );
    run_attack(
        "svg-title-selfclose-duplicate-id-class",
        &fire_uri,
        svg_title_selfclose_dup.into_bytes(),
        "duplicate attribute on <section> (attributes: [\"id\"]) is unsupported",
        "wiki.fire-bolt",
    );
    let svg_title_wrap = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            FIRE_WHAT_HEAD,
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><svg><title><dl class=\"wiki-facts\" class=\"evil\">",
            "svg title facts wrap open",
        ),
        WHAT_TAIL,
        "</dl></title></svg></section><section id=\"notes\">",
        "svg title facts wrap close",
    );
    run_attack(
        "svg-title-wrap-duplicate-class-facts-list",
        &fire_uri,
        svg_title_wrap.into_bytes(),
        "duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported",
        "wiki.fire-bolt",
    );
    let svg_textarea_wrap = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            FIRE_WHAT_HEAD,
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><svg><textarea><dl class=\"wiki-facts\" class=\"evil\">",
            "svg textarea facts wrap open",
        ),
        WHAT_TAIL,
        "</dl></textarea></svg></section><section id=\"notes\">",
        "svg textarea facts wrap close",
    );
    run_attack(
        "svg-textarea-wrap-duplicate-class-facts-list",
        &fire_uri,
        svg_textarea_wrap.into_bytes(),
        "duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported",
        "wiki.fire-bolt",
    );
    let svg_script_selfclose = replace_exactly_one(
        &fire_html,
        FIRE_BODY_TAG,
        &format!("{FIRE_BODY_TAG}<svg><script/></svg>"),
        "svg self-closed script insert",
    );
    let svg_script_selfclose_dup = replace_exactly_one(
        &svg_script_selfclose,
        FIRE_WHAT_HEAD,
        "<section id=\"what\" id=\"evil\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\" class=\"evil\">",
        "svg script duplicate attributes",
    );
    run_attack(
        "svg-script-selfclose-duplicate-id-class",
        &fire_uri,
        svg_script_selfclose_dup.into_bytes(),
        "duplicate attribute on <section> (attributes: [\"id\"]) is unsupported",
        "wiki.fire-bolt",
    );
    let noscript_script_insert = replace_exactly_one(
        &fire_html,
        FIRE_BODY_TAG,
        &format!("{FIRE_BODY_TAG}<noscript><script></noscript>"),
        "noscript script insert",
    );
    let noscript_script_attack = replace_exactly_one(
        &noscript_script_insert,
        FIRE_WHAT_HEAD,
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\" class=\"evil\">",
        "noscript duplicate class facts",
    );
    run_attack(
        "noscript-script-then-duplicate-class-facts",
        &fire_uri,
        noscript_script_attack.into_bytes(),
        "duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported",
        "wiki.fire-bolt",
    );

    // ——— Visibility: hidden raw-text/RCDATA elements cannot forge build or
    // mana provenance ———
    let fire_stamp = format!("{REFERENCE_BUILD} ·{REFERENCE_COMMIT}");
    const MANA_SENTENCE: &str = "no skill uses mana here.";
    for tag in ["title", "textarea", "iframe"] {
        let hidden_stamp = replace_exactly_one(
            &fire_html,
            &fire_stamp,
            &format!("<{tag}>{fire_stamp}</{tag}>"),
            "hidden build stamp tag",
        );
        run_attack_code(
            &format!("hidden-build-stamp-in-{tag}"),
            &fire_uri,
            hidden_stamp.into_bytes(),
            &["BUILD_MISMATCH"],
            Some("unknown version"),
            "wiki.fire-bolt",
        );
        let hidden_mana = replace_exactly_one(
            &attributes_html,
            MANA_SENTENCE,
            &format!("<{tag}>{MANA_SENTENCE}</{tag}>"),
            "hidden mana sentence tag",
        );
        run_attack_code(
            &format!("mana-claim-inside-{tag}-not-evidence"),
            &attributes_uri,
            hidden_mana.into_bytes(),
            &["EXTRACTOR_CLAIM_NOT_FOUND"],
            Some("expected evidence sentence not found"),
            "wiki.attributes",
        );
    }

    // ——— SVG integration-point title wraps: structural anchors and cells
    // inside hidden raw-text/RCDATA ancestors are not evidence ———
    let fire_what_wrapped = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            "<section id=\"what\">",
            "<svg><title><section id=\"what\">",
            "wrap what open",
        ),
        "</dl></section><section id=\"notes\">",
        "</dl></section></title></svg><section id=\"notes\">",
        "wrap what close",
    );
    run_attack_code(
        "svg-title-wrapped-what-section",
        &fire_uri,
        fire_what_wrapped.into_bytes(),
        &[
            "WIKI_SECTION_NOT_FOUND",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS",
        ],
        None,
        "wiki.fire-bolt",
    );
    let fire_what_facts_wrapped = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            FIRE_WHAT_HEAD,
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><svg><title><dl class=\"wiki-facts\">",
            "wrap what facts open",
        ),
        WHAT_TAIL,
        "</dl></title></svg></section><section id=\"notes\">",
        "wrap what facts close",
    );
    run_attack_code(
        "svg-title-wrapped-what-facts-list",
        &fire_uri,
        fire_what_facts_wrapped.into_bytes(),
        &[
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_CLAIM_NOT_FOUND",
            "EXTRACTOR_ROW_NOT_FOUND",
        ],
        Some("expected one dl.wiki-facts list inside section#what was not found"),
        "wiki.fire-bolt",
    );
    let fire_levels_wrapped = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            "<div class=\"wiki-scroll\"><table class=\"wiki-table wiki-levels\">",
            "<div class=\"wiki-scroll\"><svg><title><table class=\"wiki-table wiki-levels\">",
            "wrap levels table open",
        ),
        "</table></div><p class=\"quiet\"><span data-in=\"en\">Recharge is before Faster Cast Rate.</span>",
        "</table></title></svg></div><p class=\"quiet\"><span data-in=\"en\">Recharge is before Faster Cast Rate.</span>",
        "wrap levels table close",
    );
    run_attack_code(
        "svg-title-wrapped-levels-table",
        &fire_uri,
        fire_levels_wrapped.into_bytes(),
        &[
            "EXTRACTOR_ROW_NOT_FOUND",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_CLAIM_NOT_FOUND",
        ],
        Some("no level table with header [Level, What it does, Recharge] was found"),
        "wiki.fire-bolt",
    );
    let fire_notes_wrapped = replace_exactly_one(
        &replace_exactly_one(
            &fire_html,
            "<h2><span data-in=\"en\">In this game</span><span data-in=\"ko\" lang=\"ko\">이 게임에서는</span></h2><ul class=\"wiki-rules\">",
            "<h2><span data-in=\"en\">In this game</span><span data-in=\"ko\" lang=\"ko\">이 게임에서는</span></h2><svg><title><ul class=\"wiki-rules\">",
            "wrap notes ul open",
        ),
        "</ul></section><section id=\"evolution\">",
        "</ul></title></svg></section><section id=\"evolution\">",
        "wrap notes ul close",
    );
    run_attack_code(
        "svg-title-wrapped-notes-list",
        &fire_uri,
        fire_notes_wrapped.into_bytes(),
        &[
            "EXTRACTOR_CLAIM_NOT_FOUND",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_ROW_NOT_FOUND",
        ],
        Some("expected Fire Bolt evidence sentence not found"),
        "wiki.fire-bolt",
    );
    let damage_in_svg_title = replace_exactly_one(
        &fire_html,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><svg><title><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span></title></svg>",
        "damage statement inside svg title",
    );
    run_attack_code(
        "svg-title-span-in-english-damage-cell",
        &fire_uri,
        damage_in_svg_title.into_bytes(),
        &[
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_VALUE_MISMATCH",
            "EXTRACTOR_CLAIM_NOT_FOUND",
        ],
        None,
        "wiki.fire-bolt",
    );

    // ——— Positive mutations: comments ignored, formatting highlights/spaces
    // still match the same complete English grammar ———
    let comment_only_fire = replace_exactly_one(
        &fire_html,
        "</dl></div></div><section id=\"what\">",
        "</dl></div><!-- </div> --></div><section id=\"what\">",
        "positive hero comment",
    );
    let comment_only_fire = replace_exactly_one(
        &comment_only_fire,
        "</dl></section><section id=\"notes\">",
        "</dl><!-- </section> --></section><section id=\"notes\">",
        "positive what comment",
    );
    run_positive(
        "comments-with-closing-tags-are-ignored",
        &fire_uri,
        comment_only_fire.into_bytes(),
    );
    let highlight_fire = replace_exactly_one(
        &fire_html,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for  <b>21</b>   damage.</span>",
        "positive formatting highlight",
    );
    run_positive(
        "english-cell-formatting-highlight-and-spaces",
        &fire_uri,
        highlight_fire.into_bytes(),
    );
    // Alternate HTML-valid attribute quoting on the real #what facts list is
    // recognized exactly like the double-quoted original.
    let what_dl_needle = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=\"wiki-facts\">";
    for (name, replacement) in [
        (
            "what-single-quoted-class-accepted",
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class='wiki-facts'>",
        ),
        (
            "what-unquoted-class-accepted",
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class=wiki-facts>",
        ),
        (
            "what-spaced-class-accepted",
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span><span data-in=\"ko\" lang=\"ko\">효과</span></h2><dl class = \"wiki-facts\">",
        ),
    ] {
        let quoted = replace_exactly_one(&fire_html, what_dl_needle, replacement, name);
        run_positive(name, &fire_uri, quoted.into_bytes());
    }
    let void_inline_fire = replace_exactly_one(
        &fire_html,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span class=\"hl\"><img src=\"x\" alt=\"\"><span data-in=\"en\">Fires 1 bolt at the nearest monsters for <b>21</b> damage.</span><br><unknown-inline></unknown-inline></span>",
        "void and unknown inline in cell",
    );
    run_positive(
        "void-and-unknown-inline-cell-accepted",
        &fire_uri,
        void_inline_fire.into_bytes(),
    );
}

#[test]
fn optional_real_wiki_duplicate_scoped_attacks_fail_at_extraction() {
    let Some(root) = std::env::var_os("D2S_REFERENCE_ROOT") else {
        eprintln!("D2S_REFERENCE_ROOT is not set; skipping real-wiki duplicate-scope attack test");
        return;
    };
    assert!(
        !root.is_empty(),
        "D2S_REFERENCE_ROOT must not be empty when set"
    );
    let root_path = PathBuf::from(&root);
    assert!(
        root_path.is_dir(),
        "D2S_REFERENCE_ROOT must point to an existing directory: {}",
        root_path.display()
    );
    real_wiki_corrigendum_attacks(&root_path);
}

// ——— Consolidated corrigendum: strict English-cell grammar and bounded
// structural tree regressions (synthetic) ———

const SYNTH_WHAT_HEAD: &str = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\">";
const SYNTH_WHAT_END: &str = "</dl></section>\n<section id=\"notes\">";
const SYNTH_HERO_END: &str = "</dl></div></div>\n<section id=\"what\">";
const SYNTH_FIRE_HEADING: &str =
    "<div class=\"wiki-tree\"><h3><span data-in=\"en\">Fire Skills</span></h3>";

#[test]
fn duplicate_english_cell_values_fail_explicitly() {
    let fixture = SyntheticFixture::new();
    let baseline = import_fixture(&fixture).expect("baseline synthetic import");
    assert_eq!(
        baseline.content_manifest().unwrap().records().len(),
        2,
        "baseline must be valid"
    );

    // 1. Duplicate contradictory English damage sentence at row[1] (added as
    // a second English span after the valid one).
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 22 damage.</span>",
        "synthetic row1 duplicate damage span",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("level 1 damage statement cell must contain exactly one English value, found 2 English values"),
        "unexpected message: {error}"
    );

    // 2. Duplicate contradictory bare English text after the statement span.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span> Fires 1 bolt at the nearest monsters for 22 damage.",
        "synthetic row1 bare contradictory text",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("level 1 damage statement cell has text outside its English value"),
        "unexpected message: {error}"
    );

    // 3. Duplicate contradictory text inside the same English span.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage. Fires 1 bolt at the nearest monsters for 22 damage.</span>",
        "synthetic row1 same-span duplicate text",
    );
    expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");

    // 4a. Duplicate level number: bare 1 plus an English 2.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<tr><td>1</td><td><span data-in=\"en\">Fires 1 bolt",
        "<tr><td>1<span data-in=\"en\">2</span></td><td><span data-in=\"en\">Fires 1 bolt",
        "synthetic level bare plus english",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("level number cell has text outside its English value"),
        "unexpected message: {error}"
    );

    // 4b. Duplicate level number: two English numbers in the level cell.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<tr><td>1</td><td><span data-in=\"en\">Fires 1 bolt",
        "<tr><td><span data-in=\"en\">1</span><span data-in=\"en\">2</span></td><td><span data-in=\"en\">Fires 1 bolt",
        "synthetic level two english",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error.to_string().contains(
            "level number cell must contain exactly one numeric value, found 2 English values"
        ),
        "unexpected message: {error}"
    );

    // 5. Duplicate Recharge header label inside the same header cell.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<th><span data-in=\"en\">Recharge</span></th>",
        "<th><span data-in=\"en\">Recharge</span><span data-in=\"en\">Recharge</span></th>",
        "synthetic duplicate Reacharge header label",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("level table header cell 2 (recharge) must contain exactly one English label, found 2 English values"),
        "unexpected message: {error}"
    );

    // 6. Duplicate English unit span in the Recharge cell.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td>0.85<span data-in=\"en\">s</span><span data-in=\"ko\" lang=\"ko\">초</span></td>",
        "<td>0.85<span data-in=\"en\">s</span><span data-in=\"en\">s</span><span data-in=\"ko\" lang=\"ko\">초</span></td>",
        "synthetic duplicate recharge unit",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("recharge cell English unit span must be [\"s\"], got [\"s\", \"s\"]"),
        "unexpected message: {error}"
    );

    // 7. Duplicate English energy value in the class attributes row
    // (class.initial_mana English-cell path).
    let mut fixture = SyntheticFixture::new();
    fixture.attributes = replace_exactly_one(
        &fixture.attributes,
        "<tr><td><span data-in=\"en\">Sorceress</span></td><td>10</td><td>25</td><td>10</td><td>35</td></tr>",
        "<tr><td><span data-in=\"en\">Sorceress</span></td><td>10</td><td>25</td><td>10</td><td><span data-in=\"en\">35</span><span data-in=\"en\">36</span></td></tr>",
        "synthetic attributes duplicate energy",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("energy cell must contain exactly one numeric value, found 2 English values"),
        "unexpected message: {error}"
    );

    // 8. Duplicate English class name in a class row cell.
    let mut fixture = SyntheticFixture::new();
    fixture.attributes = replace_exactly_one(
        &fixture.attributes,
        "<tr><td><span data-in=\"en\">Sorceress</span></td><td>10</td>",
        "<tr><td><span data-in=\"en\">Sorceress</span><span data-in=\"en\">Amazon</span></td><td>10</td>",
        "synthetic attributes duplicate class name",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error.to_string().contains(
            "class name cell must contain exactly one English value, found 2 English values"
        ),
        "unexpected message: {error}"
    );
}

#[test]
fn nested_section_comment_and_nested_h3_attacks_fail_explicitly_without_manifest() {
    // 1. #what with a nested <section> around the old list, then a second
    // contradictory 22-damage list before the outer </section>.
    let mut fixture = SyntheticFixture::new();
    let stage1 = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><section><dl class=\"wiki-facts\">",
        "synthetic nested what head",
    );
    fixture.fire = replace_exactly_one(
        &stage1,
        SYNTH_WHAT_END,
        &format!("</dl></section>{WHAT_22_LIST}</section>\n<section id=\"notes\">"),
        "synthetic nested what tail",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected exactly one dl.wiki-facts list inside section#what, found 2"),
        "unexpected message: {error}"
    );

    // 2. Comment `<!-- </section> -->` must not close #what early and hide a
    // second contradictory facts list.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_END,
        &format!("</dl><!-- </section> -->{WHAT_22_LIST}</section>\n<section id=\"notes\">"),
        "synthetic comment what close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected exactly one dl.wiki-facts list inside section#what, found 2"),
        "unexpected message: {error}"
    );

    // 3. Comment `<!-- </div> -->` must not close hero early and hide a
    // second Cold Skills facts list.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_HERO_END,
        &format!("</dl></div><!-- </div> -->{HERO_COLD_LIST}</div>\n<section id=\"what\">"),
        "synthetic comment hero close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected exactly one dl.wiki-facts list inside div.wiki-hero, found 2"),
        "unexpected message: {error}"
    );

    // 4. Nested <h3> heading inside the Fire tree heading.
    let mut fixture = SyntheticFixture::new();
    fixture.index = replace_exactly_one(
        &fixture.index,
        SYNTH_FIRE_HEADING,
        "<div class=\"wiki-tree\"><h3><span data-in=\"en\">Fire Skills</span><h3><span data-in=\"en\">Cold Skills</span></h3></h3>",
        "synthetic nested h3",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected exactly one h3 heading inside wiki-tree block, found 2"),
        "unexpected message: {error}"
    );

    // 5. HTML5 parser recovery is browser-faithful: unclosed sections,
    //    mismatched/stray closing tags and unterminated comments do not
    //    fabricate or hide active evidence; the same visible records still
    //    validate. An unterminated attribute quote becomes a different DOM
    //    where the required wiki-facts list is absent, rejected explicitly.
    let baseline_fixture = SyntheticFixture::new();
    let baseline = import_fixture(&baseline_fixture).unwrap();
    let baseline_manifest = baseline.content_manifest().unwrap();

    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_END,
        "</dl>\n<section id=\"notes\">",
        "synthetic unclosed section",
    );
    let imported = import_fixture(&fixture).expect("HTML5 auto-closed section is browser-faithful");
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            imported
                .content_manifest()
                .unwrap()
                .record(id)
                .unwrap()
                .data(),
            baseline_manifest.record(id).unwrap().data()
        );
    }

    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_END,
        "</dl></div>\n<section id=\"notes\">",
        "synthetic mismatched close",
    );
    let imported = import_fixture(&fixture).expect("HTML5 ignores stray end tag");
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            imported
                .content_manifest()
                .unwrap()
                .record(id)
                .unwrap()
                .data(),
            baseline_manifest.record(id).unwrap().data()
        );
    }

    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "</article></body></html>",
        "<!-- unterminated comment</article></body></html>",
        "synthetic unterminated comment",
    );
    let imported = import_fixture(&fixture).expect("HTML5 comment-to-EOF before close");
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            imported
                .content_manifest()
                .unwrap()
                .record(id)
                .unwrap()
                .data(),
            baseline_manifest.record(id).unwrap().data()
        );
    }

    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_HERO_END,
        "</dl></div></div></div>\n<section id=\"what\">",
        "synthetic stray close",
    );
    let imported = import_fixture(&fixture).expect("HTML5 ignores extra stray end tag");
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            imported
                .content_manifest()
                .unwrap()
                .record(id)
                .unwrap()
                .data(),
            baseline_manifest.record(id).unwrap().data()
        );
    }

    // Unterminated attribute quote: HTML5 consumes until a later quote, so
    // the #what facts list no longer has class wiki-facts.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts>",
        "synthetic unterminated quote",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected one dl.wiki-facts list inside section#what was not found"),
        "unexpected message: {error}"
    );
}

#[test]
fn comments_and_formatting_highlights_keep_valid_cells_unchanged() {
    let baseline = import_fixture(&SyntheticFixture::new()).unwrap();
    let baseline_manifest = baseline.content_manifest().unwrap();

    // Comments containing closing-tag text are ignored like the DOM; with no
    // extra conflicting facts list the import still succeeds with identical
    // record data and record hashes.
    let mut fixture = SyntheticFixture::new();
    let stage1 = replace_exactly_one(
        &fixture.fire,
        SYNTH_HERO_END,
        "</dl></div><!-- </div> --></div>\n<section id=\"what\">",
        "positive hero comment",
    );
    fixture.fire = replace_exactly_one(
        &stage1,
        SYNTH_WHAT_END,
        "</dl><!-- </section> --></section>\n<section id=\"notes\">",
        "positive what comment",
    );
    let imported = import_fixture(&fixture).expect("comment-only mutation must be accepted");
    let manifest = imported.content_manifest().unwrap();
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            manifest.record(id).unwrap().data(),
            baseline_manifest.record(id).unwrap().data()
        );
        assert_eq!(
            manifest.record(id).unwrap().record_hash(),
            baseline_manifest.record(id).unwrap().record_hash()
        );
    }
    assert_ne!(manifest.content_hash(), baseline_manifest.content_hash());
    assert_eq!(
        &ContentManifest::parse_json(&imported.to_canonical_json_line().unwrap()).unwrap(),
        manifest
    );

    // Nested formatting tags and extra spaces inside an English cell keep
    // the same complete normalized English value.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for   <b>21</b>   damage.</span>",
        "positive formatting highlight",
    );
    let imported = import_fixture(&fixture).expect("formatting highlight must be accepted");
    let manifest = imported.content_manifest().unwrap();
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            manifest.record(id).unwrap().data(),
            baseline_manifest.record(id).unwrap().data()
        );
        assert_eq!(
            manifest.record(id).unwrap().record_hash(),
            baseline_manifest.record(id).unwrap().record_hash()
        );
    }

    // A plain wrapper span around the English value keeps one English value.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span class=\"hl\"><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span></span>",
        "positive wrapper span",
    );
    let imported = import_fixture(&fixture).expect("plain wrapper span must be accepted");
    assert_eq!(
        imported.content_manifest().unwrap().records()[1]
            .data()
            .record_type(),
        RecordType::ClassOpeningSkills
    );
}

// ——— Maintained HTML5 parser regression suite (scraper integration) ———

#[test]
fn html5_attribute_quoting_and_duplicate_attributes() {
    let baseline = import_fixture(&SyntheticFixture::new()).unwrap();
    let baseline_manifest = baseline.content_manifest().unwrap();

    // Single-quoted, unquoted and spaced attributes on the existing valid
    // #what facts list are recognized exactly like double-quoted originals.
    let original_head = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\">";
    for (name, replacement) in [
        (
            "single-quoted",
            "<section id='what'><h2><span data-in=\"en\">What it does</span></h2><dl class='wiki-facts'>",
        ),
        (
            "unquoted",
            "<section id=what><h2><span data-in=\"en\">What it does</span></h2><dl class=wiki-facts>",
        ),
        (
            "spaced",
            "<section id = \"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class = \"wiki-facts\">",
        ),
    ] {
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(&fixture.fire, original_head, replacement, name);
        let imported = import_fixture(&fixture)
            .unwrap_or_else(|error| panic!("{name}: accepted attribute form failed: {error:?}"));
        let manifest = imported.content_manifest().unwrap();
        for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
            assert_eq!(
                manifest.record(id).unwrap().data(),
                baseline_manifest.record(id).unwrap().data(),
                "{name}: record data changed"
            );
            assert_eq!(
                manifest.record(id).unwrap().record_hash(),
                baseline_manifest.record(id).unwrap().record_hash(),
                "{name}: record hash changed"
            );
        }
    }

    // Extra active facts lists written with single-quoted, unquoted or spaced
    // attributes are all seen by the DOM and rejected as ambiguous.
    for (name, extra_dl) in [
        (
            "single-quoted",
            format!("<dl class='wiki-facts'>{WHAT_22_INNER}</dl>"),
        ),
        (
            "unquoted",
            format!("<dl class=wiki-facts>{WHAT_22_INNER}</dl>"),
        ),
        (
            "spaced",
            format!("<dl class = \"wiki-facts\">{WHAT_22_INNER}</dl>"),
        ),
    ] {
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(
            &fixture.fire,
            SYNTH_WHAT_END,
            &format!("</dl>{extra_dl}</section>\n<section id=\"notes\">"),
            name,
        );
        let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
        assert!(
            error
                .to_string()
                .contains("expected exactly one dl.wiki-facts list inside section#what, found 2"),
            "{name}: unexpected message: {error}"
        );
    }

    // Extra section with single-quoted id=what is ambiguous.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_END,
        &format!(
            "</dl></section><section id='what'>{WHAT_22_LIST}</section>\n<section id=\"notes\">"
        ),
        "single-quoted extra section",
    );
    let error = expect_code(import_fixture(&fixture), "WIKI_SECTION_AMBIGUOUS");
    assert!(error.to_string().contains("duplicate section #what"));

    // Duplicate attribute names on one start tag are rejected explicitly
    // instead of letting HTML5 silently keep the first attribute.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\" class=\"other\">",
        "duplicate class attr",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported"),
        "unexpected message: {error}"
    );

    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<section id=\"what\">",
        "<section id=\"what\" id=\"other\">",
        "duplicate id attr",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("duplicate attribute on <section> (attributes: [\"id\"]) is unsupported"),
        "unexpected message: {error}"
    );

    // The same typed rejection reaches the legacy normalized-text/build path
    // (stats page used by claim text; error carries its source label).
    let mut fixture = SyntheticFixture::new();
    fixture.stats = replace_exactly_one(
        &fixture.stats,
        "<section id=\"life-and-mana\">",
        "<section id=\"life-and-mana\" class=\"a\" class=\"b\">",
        "duplicate stats attr",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    let message = error.to_string();
    assert!(
        message.contains("test/wiki/stats/index.html")
            && message.contains(
                "duplicate attribute on <section> (attributes: [\"id\", \"class\"]) is unsupported"
            ),
        "unexpected message: {message}"
    );
}

#[test]
fn html5_raw_text_comment_aliases_template_and_list_recovery() {
    // Raw-text closing variants: browser closes on `</script foo>` and
    // `</style/>`, exposing the second active contradictory facts list.
    for (name, replacement) in [
        (
            "script-foo-close",
            format!(
                "</dl><script>x</script foo>{WHAT_22_LIST}<script>y</script></section>\n<section id=\"notes\">"
            ),
        ),
        (
            "style-slash-close",
            format!(
                "</dl><style>x</style/>{WHAT_22_LIST}<style>y</style></section>\n<section id=\"notes\">"
            ),
        ),
        (
            "comment-bang-end",
            format!("</dl><!-- x --!>{WHAT_22_LIST}<!-- y --></section>\n<section id=\"notes\">"),
        ),
        (
            "comment-abrupt-empty",
            format!("</dl><!-->{WHAT_22_LIST}<!-- --></section>\n<section id=\"notes\">"),
        ),
        (
            "comment-abrupt-dash",
            format!("</dl><!--->{WHAT_22_LIST}<!-- --></section>\n<section id=\"notes\">"),
        ),
        (
            "bogus-declaration",
            format!(
                "</dl><!x \">{} \"></section>\n<section id=\"notes\">",
                WHAT_22_SINGLE_DL
            ),
        ),
    ] {
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(&fixture.fire, SYNTH_WHAT_END, &replacement, name);
        let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
        assert!(
            error
                .to_string()
                .contains("expected exactly one dl.wiki-facts list inside section#what, found 2"),
            "{name}: unexpected message: {error}"
        );
    }

    // Inert template content is rejected for evidence documents.
    let mut fixture = SyntheticFixture::new();
    let stage = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><template><dl class=\"wiki-facts\">",
        "template open",
    );
    fixture.fire = replace_exactly_one(
        &stage,
        SYNTH_WHAT_END,
        "</dl></template></section>\n<section id=\"notes\">",
        "template close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("inert <template> content is unsupported in evidence documents"),
        "unexpected message: {error}"
    );

    // Hidden comment / raw script / style text cannot satisfy the mana
    // mantra; the templates case is rejected earlier as inert.
    let mut fixture = SyntheticFixture::new();
    fixture.attributes = replace_exactly_one(
        &fixture.attributes,
        "no skill uses mana here.",
        "<!-- </section> no skill uses mana here. -->",
        "hidden mana comment",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");
    assert!(
        error
            .to_string()
            .contains("expected evidence sentence not found")
    );

    let mut fixture = SyntheticFixture::new();
    fixture.attributes = replace_exactly_one(
        &fixture.attributes,
        "no skill uses mana here.",
        "<script>no skill uses mana here.</script>",
        "hidden mana script",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");
    assert!(
        error
            .to_string()
            .contains("expected evidence sentence not found")
    );

    let mut fixture = SyntheticFixture::new();
    fixture.attributes = replace_exactly_one(
        &fixture.attributes,
        "no skill uses mana here.",
        "<style>no skill uses mana here.</style>",
        "hidden mana style",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");
    assert!(
        error
            .to_string()
            .contains("expected evidence sentence not found")
    );

    // Hidden comment build stamp does not verify.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        &format!("{0} ·{1}", REFERENCE_BUILD, REFERENCE_COMMIT),
        &format!(
            "<!-- </section> {0} · {1} -->",
            REFERENCE_BUILD, REFERENCE_COMMIT
        ),
        "hidden build stamp",
    );
    let error = expect_code(import_fixture(&fixture), "BUILD_MISMATCH");
    assert!(error.to_string().contains("unknown version"));

    // `<script/>` / `<style/>` in HTML5 start raw text and consume the rest
    // of the page; required evidence (and footer) is absent browser-faithfully.
    for (name, replacement) in [
        ("script self-close", "<script/>"),
        ("style self-close", "<style/>"),
    ] {
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(
            &fixture.fire,
            "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2>",
            &format!(
                "{replacement}<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2>"
            ),
            name,
        );
        let error = expect_code(import_fixture(&fixture), "BUILD_MISMATCH");
        assert!(
            error.to_string().contains("unknown version"),
            "{name}: {error}"
        );
    }

    // Nested <li> auto-closes into two list items; neither holds the complete
    // required note sentence.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        &format!("<li><span data-in=\"en\">{FIRE_NOTE}</span>"),
        "<li><span data-in=\"en\">Each bolt bursts<li> on the first monster it hits.</span>",
        "nested li note",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");
    assert!(
        error
            .to_string()
            .contains("expected Fire Bolt evidence sentence not found"),
        "unexpected message: {error}"
    );
}

#[test]
fn explicit_dom_depth_node_count_and_large_raw_text_bounds() {
    // 300 nested elements exceed the explicit DOM depth bound.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<article>",
        &format!("<article>{}", "<div>".repeat(300)),
        "deep nesting",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("DOM element depth exceeds the explicit bound"),
        "unexpected message: {error}"
    );

    // Excessive node count exceeds the explicit DOM node bound. Use a source
    // that has valid build/claims apart from the bound check.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "</article></body></html>",
        &format!("{}</article></body></html>", "<br>".repeat(50_001)),
        "node count flood",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("DOM node count exceeds the explicit bound"),
        "unexpected message: {error}"
    );

    // Large raw-text bodies with many non-closing `</style x` candidates are
    // tokenized linearly by html5ever (no hand quadratic scan); the page stays
    // valid and active records are unchanged.
    let baseline = import_fixture(&SyntheticFixture::new()).unwrap();
    let baseline_manifest = baseline.content_manifest().unwrap();
    let mut fixture = SyntheticFixture::new();
    let raw_block = format!("<style>{}</style>", "</stylex ".repeat(16_000));
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<section id=\"what\">",
        &format!("{raw_block}<section id=\"what\">"),
        "large raw text",
    );
    let imported = import_fixture(&fixture).expect("linear raw text parser accepts valid page");
    let manifest = imported.content_manifest().unwrap();
    for id in ["sorceress.initial_mana", "sorceress.opening_skills"] {
        assert_eq!(
            manifest.record(id).unwrap().data(),
            baseline_manifest.record(id).unwrap().data()
        );
    }
}

// ——— Maintained html5ever tokenizer duplicate detection and visibility hardening ———

#[test]
fn maintained_tokenizer_rejects_duplicates_across_svg_noscript_and_quoted_raw_close() {
    // Kimi quoted raw end-tag bypass: `</script foo="><style>">` closes the
    // raw script and exposes an active duplicate `class` on the following dl.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_END,
        &format!(
            "</dl><script>x</script foo=\"><style>\"><dl class='not-facts' class='wiki-facts'>{WHAT_22_INNER}</dl></section>\n<section id=\"notes\">"
        ),
        "quoted raw close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported"),
        "unexpected message: {error}"
    );

    // DeepSeek foreign-content/SVG and noscript cases.
    let dup_section_open = "<section id=\"what\" id=\"evil\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\" class=\"evil\">";
    let dup_dl_what_head = "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\" class=\"evil\">";
    for (name, body_prefix) in [
        ("svg-title-selfclose", "<svg><title/></svg>"),
        ("svg-script-selfclose", "<svg><script/></svg>"),
    ] {
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(
            &fixture.fire,
            "<body><article>",
            &format!("<body>{body_prefix}<article>"),
            name,
        );
        fixture.fire = replace_exactly_one(&fixture.fire, SYNTH_WHAT_HEAD, dup_section_open, name);
        let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
        assert!(
            error
                .to_string()
                .contains("duplicate attribute on <section> (attributes: [\"id\"]) is unsupported"),
            "{name}: unexpected message: {error}"
        );
    }
    for (name, svg_open, close_tags) in [
        (
            "svg-title-wrap",
            "<svg><title><dl class=\"wiki-facts\" class=\"evil\">",
            "</dl></title></svg></section>",
        ),
        (
            "svg-textarea-wrap",
            "<svg><textarea><dl class=\"wiki-facts\" class=\"evil\">",
            "</dl></textarea></svg></section>",
        ),
    ] {
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(
            &fixture.fire,
            SYNTH_WHAT_HEAD,
            &format!(
                "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2>{svg_open}"
            ),
            name,
        );
        fixture.fire = replace_exactly_one(
            &fixture.fire,
            SYNTH_WHAT_END,
            &format!("{close_tags}\n<section id=\"notes\">"),
            name,
        );
        let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
        assert!(
            error
                .to_string()
                .contains("duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported"),
            "{name}: unexpected message: {error}"
        );
    }
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<body><article>",
        "<body><noscript><script></noscript><article>",
        "noscript script",
    );
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        dup_dl_what_head,
        "noscript dup class",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("duplicate attribute on <dl> (attributes: [\"class\"]) is unsupported"),
        "unexpected message: {error}"
    );
}

#[test]
fn non_visible_raw_text_elements_cannot_forge_build_or_mana_evidence() {
    let stamp = format!("{REFERENCE_BUILD} ·{REFERENCE_COMMIT}");
    for tag in ["title", "textarea", "iframe", "xmp", "noembed", "noframes"] {
        // Build stamp moved only into a non-visible raw-text/RCDATA element.
        let mut fixture = SyntheticFixture::new();
        fixture.fire = replace_exactly_one(
            &fixture.fire,
            &stamp,
            &format!("<{tag}>{stamp}</{tag}>"),
            "hidden build stamp",
        );
        let error = expect_code(import_fixture(&fixture), "BUILD_MISMATCH");
        assert!(
            error.to_string().contains("unknown version"),
            "{tag}: unexpected message: {error}"
        );

        // Mana claim sentence moved only into a non-visible element.
        let mut fixture = SyntheticFixture::new();
        fixture.attributes = replace_exactly_one(
            &fixture.attributes,
            "no skill uses mana here.",
            &format!("<{tag}>no skill uses mana here.</{tag}>"),
            "hidden mana claim",
        );
        let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");
        assert!(
            error
                .to_string()
                .contains("expected evidence sentence not found"),
            "{tag}: unexpected message: {error}"
        );
    }

    // Hidden element text inside an English cell cannot satisfy the damage
    // statement grammar either.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><span data-in=\"en\"><title>Fires 1 bolt at the nearest monsters for 21 damage.</title></span>",
        "hidden damage statement in title",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_VALUE_MISMATCH");
    assert!(
        error.to_string().contains("level 1 table sentence"),
        "unexpected message: {error}"
    );
}

// ——— Visibility predicate: hidden SVG-title/raw/RCDATA ancestors are never
// evidence anchors, cells or legacy attribute values ———

fn legacy_attributes_input(
    fixture: &SyntheticFixture,
    records: Value,
) -> (Vec<SynthSource>, String) {
    let source = SynthSource::new("wiki.attributes", ATTR_URI, fixture.attributes.as_bytes());
    let input = make_input(std::slice::from_ref(&source), records, true);
    (vec![source], input)
}

#[test]
fn hidden_svg_title_attribute_cells_do_not_import_barbarian_or_sorceress_stats() {
    let hidden = |value: &str| {
        format!("<td><svg><title><span data-in=\"en\">{value}</span></title></svg></td>")
    };
    let cases: [(&str, &str, &str, &str, &str, &str); 2] = [
        (
            "barbarian",
            "<tr><td><span data-in=\"en\">Barbarian</span></td><td>30</td><td>20</td><td>25</td><td>10</td></tr>",
            "30",
            "<tr><td><span data-in=\"en\">Barbarian</span></td><td>110</td><td>4</td><td>8</td><td>10</td><td>1</td><td>1</td></tr>",
            "110",
            "barbarian",
        ),
        (
            "sorceress",
            "<tr><td><span data-in=\"en\">Sorceress</span></td><td>10</td><td>25</td><td>10</td><td>35</td></tr>",
            "10",
            "<tr><td><span data-in=\"en\">Sorceress</span></td><td>80</td><td>4</td><td>6</td><td>35</td><td>2</td><td>2</td></tr>",
            "80",
            "sorceress",
        ),
    ];
    for (name, strength_row, strength, life_row, life, class_id) in cases {
        // Hide the strength cell (legacy class.base_attributes extractor).
        let hidden_strength_row =
            strength_row.replacen(&format!("<td>{strength}</td>"), &hidden(strength), 1);
        let mut fixture = SyntheticFixture::new();
        fixture.attributes = replace_exactly_one(
            &fixture.attributes,
            strength_row,
            &hidden_strength_row,
            name,
        );
        let records = json!([{
            "id": format!("{class_id}.base_attributes"),
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": class_id }
        }]);
        let (sources, input) = legacy_attributes_input(&fixture, records);
        let error = match import_with(&sources, &input, true) {
            Ok(imported) => panic!("{name} hidden strength imported: {}", imported.summary()),
            Err(error) => error,
        };
        assert!(
            matches!(
                error.code(),
                "EXTRACTOR_VALUE_NOT_INTEGER" | "EXTRACTOR_VALUE_OUT_OF_RANGE"
            ),
            "{name} hidden strength unexpected error: {error:?}"
        );

        // Hide the life-at-level-1 cell (legacy class.starting_life extractor).
        let hidden_life_row = life_row.replacen(&format!("<td>{life}</td>"), &hidden(life), 1);
        let mut fixture = SyntheticFixture::new();
        fixture.attributes =
            replace_exactly_one(&fixture.attributes, life_row, &hidden_life_row, name);
        let records = json!([{
            "id": format!("{class_id}.starting_life"),
            "type": "class.starting_life",
            "extractor": "wiki.class_table.starting_life",
            "sources": ["wiki.attributes"],
            "args": { "class_id": class_id }
        }]);
        let (sources, input) = legacy_attributes_input(&fixture, records);
        let error = match import_with(&sources, &input, true) {
            Ok(imported) => panic!("{name} hidden life imported: {}", imported.summary()),
            Err(error) => error,
        };
        assert!(
            matches!(
                error.code(),
                "EXTRACTOR_VALUE_NOT_INTEGER" | "EXTRACTOR_VALUE_OUT_OF_RANGE"
            ),
            "{name} hidden life unexpected error: {error:?}"
        );
    }
}

#[test]
fn hidden_svg_title_anchors_and_cells_cannot_certify_sorceress_facts() {
    // Visible #what section with its facts list moved into hidden svg title.
    let mut fixture = SyntheticFixture::new();
    let stage = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        "<section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><svg><title><dl class=\"wiki-facts\">",
        "hidden what facts open",
    );
    fixture.fire = replace_exactly_one(
        &stage,
        SYNTH_WHAT_END,
        "</dl></title></svg></section>\n<section id=\"notes\">",
        "hidden what facts close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected one dl.wiki-facts list inside section#what was not found"),
        "unexpected message: {error}"
    );

    // Entire #what section moved inside hidden svg title.
    let mut fixture = SyntheticFixture::new();
    let stage = replace_exactly_one(
        &fixture.fire,
        SYNTH_WHAT_HEAD,
        "<svg><title><section id=\"what\"><h2><span data-in=\"en\">What it does</span></h2><dl class=\"wiki-facts\">",
        "hidden what section open",
    );
    fixture.fire = replace_exactly_one(
        &stage,
        SYNTH_WHAT_END,
        "</dl></section></title></svg>\n<section id=\"notes\">",
        "hidden what section close",
    );
    let error = import_fixture(&fixture).expect_err("hidden #what must not import");
    assert!(
        matches!(
            error.code(),
            "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS"
                | "WIKI_SECTION_NOT_FOUND"
                | "EXTRACTOR_LAYOUT_UNSUPPORTED"
        ),
        "unexpected error: {error:?}"
    );

    // Visible #levels section with its table wrapped in hidden svg title.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<div><table class=\"wiki-table\">",
        "<div><svg><title><table class=\"wiki-table\">",
        "hidden levels table open",
    );
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "</table></div></section>\n<p class=\"wiki-build quiet\">",
        "</table></title></svg></div></section>\n<p class=\"wiki-build quiet\">",
        "hidden levels table close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_ROW_NOT_FOUND");
    assert!(
        error.to_string().contains("no level table with header"),
        "unexpected message: {error}"
    );

    // Visible #notes section with its list wrapped in hidden svg title.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<section id=\"notes\"><h2><span data-in=\"en\">In this game</span></h2><ul class=\"wiki-rules\">",
        "<section id=\"notes\"><h2><span data-in=\"en\">In this game</span></h2><svg><title><ul class=\"wiki-rules\">",
        "hidden notes list open",
    );
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "</ul></section>\n<section id=\"levels\">",
        "</ul></title></svg></section>\n<section id=\"levels\">",
        "hidden notes list close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_CLAIM_NOT_FOUND");
    assert!(
        error
            .to_string()
            .contains("expected Fire Bolt evidence sentence not found"),
        "unexpected message: {error}"
    );

    // English damage statement span wrapped in SVG integration-point title.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<td><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span>",
        "<td><svg><title><span data-in=\"en\">Fires 1 bolt at the nearest monsters for 21 damage.</span></title></svg>",
        "hidden damage span",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("level 1 damage statement cell must contain exactly one English value, found 0 English values"),
        "unexpected message: {error}"
    );

    // Hero section/facts list wrapped in hidden svg title is not used either.
    let mut fixture = SyntheticFixture::new();
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "<div class=\"wiki-hero\">",
        "<svg><title><div class=\"wiki-hero\">",
        "hidden hero open",
    );
    fixture.fire = replace_exactly_one(
        &fixture.fire,
        "</dl></div></div>\n<section id=\"what\">",
        "</dl></div></div></title></svg>\n<section id=\"what\">",
        "hidden hero close",
    );
    let error = expect_code(import_fixture(&fixture), "EXTRACTOR_LAYOUT_UNSUPPORTED");
    assert!(
        error
            .to_string()
            .contains("expected one hero icon span (wiki-icon-l) was not found"),
        "unexpected message: {error}"
    );
}
