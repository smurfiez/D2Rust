#![cfg(not(target_arch = "wasm32"))]

//! Importer boundary tests: synthetic pinned-layout evidence, failure codes,
//! path containment, output boundary and optional real-reference integration.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use d2s_content::{
    CLI_USAGE, CliOutcome, ContentError, ContentManifest, ImportOptions, ImportedContent,
    InputBytesProvider, MAX_SOURCE_BYTES, MemoryInputProvider, NativeFsProvider,
    REFERENCE_APP_RELEASE, REFERENCE_BUILD, REFERENCE_COMMIT, REFERENCE_KIT_ID,
    REFERENCE_KIT_SHA256, REFERENCE_PRODUCT, SourceKind, SourceReport, canonical_json,
    import_content_text, parse_cli_args, parse_content_input, parse_strict_json,
    read_input_spec_file, read_input_spec_text, resolve_artifact_output_path, run_native_cli,
    sha256_hex, write_canonical_output,
};

const WIKI_ATTRIBUTES: &str =
    "d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html";
const WIKI_SKILL_SYSTEMS: &str =
    "d2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html";
const WIKI_A_RUN: &str = "d2-survivors-web/extracted/desktop/dist/web/wiki/a-run/index.html";

const BARBARIAN_INPUT: &str =
    include_str!("../../../fixtures/content/barbarian-fresh-start.input.json");
const SORCERESS_INPUT: &str =
    include_str!("../../../fixtures/content/sorceress-fresh-start.input.json");
const EXPECTED_BARBARIAN_HASH: &str =
    "e406c6ca4d02184802e4895c6439dbace1af39886cbf88e66fbadf9e260ce8d6";
const EXPECTED_BARBARIAN_CANONICAL_SHA256: &str =
    "a1fc13d36b3ba535def87d0d83bd8d65aaa57501a626d972098e5d7135f2e281";
const EXPECTED_SORCERESS_HASH: &str =
    "30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893";
const EXPECTED_SORCERESS_CANONICAL_SHA256: &str =
    "68da21100b3da4485caa13d2861e8b8c832f9e5cf2711de8d6bf05c20a828143";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "d2rust-importer-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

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
<section id="classes">
<div><table><thead><tr>
<th><span data-in="en">Class</span><span data-in="ko" lang="ko">직업</span></th>
<th><span data-in="en">Strength</span><span data-in="ko" lang="ko">힘</span></th>
<th><span data-in="en">Dexterity</span><span data-in="ko" lang="ko">민첩</span></th>
<th><span data-in="en">Vitality</span><span data-in="ko" lang="ko">활력</span></th>
<th><span data-in="en">Energy</span><span data-in="ko" lang="ko">에너지</span></th>
<th><span data-in="en">AUTO STATS at first</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Amazon</span><span data-in="ko" lang="ko">아마존</span></td><td>20</td><td>25</td><td>20</td><td>15</td><td><span data-in="en">Dexterity</span></td></tr>
<tr><td><span data-in="en">Barbarian</span><span data-in="ko" lang="ko">야만용사</span></td><td>30</td><td>20</td><td>25</td><td>10</td><td><span data-in="en">Strength</span><span data-in="ko" lang="ko">힘</span></td></tr>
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
<tr><td><span data-in="en">Amazon</span></td><td>100</td><td>4</td><td>6</td><td>15</td><td>1.5</td><td>1.5</td></tr>
<tr><td><span data-in="en">Barbarian</span></td><td>110</td><td>4</td><td>8</td><td>10</td><td>1</td><td>1</td></tr>
</tbody></table></div>
</section>
{}
</article></body></html>"#,
        build_footer(build, commit)
    )
}

fn synthetic_skill_systems(build: &str, commit: &str) -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="first-card">
<h2><span data-in="en">The first card</span><span data-in="ko" lang="ko">첫 카드</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new run starts with no skill, as a Diablo II character starts with no skill point spent. Its first card comes at once: one card for each of your class’s three trees.</span><span data-in="ko" lang="ko">새 판은 기술 없이 시작합니다.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
        build_footer(build, commit)
    )
}

fn synthetic_a_run(build: &str, commit: &str) -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="level-ups">
<h2><span data-in="en">Level-ups and cards</span><span data-in="ko" lang="ko">레벨 업과 카드</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new hero’s first run starts at level 1 with no skill, only Diablo II’s Attack with your class’s starting weapon, which takes no slot. Your first card comes at once: one first skill of each tree.</span><span data-in="ko" lang="ko">새 영웅의 첫 판은 1레벨에 기술 없이 시작합니다.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
        build_footer(build, commit)
    )
}

#[derive(Clone)]
struct SourceFile {
    id: &'static str,
    uri: &'static str,
    bytes: Vec<u8>,
}

impl SourceFile {
    fn wiki(id: &'static str, uri: &'static str, html: &str) -> Self {
        Self {
            id,
            uri,
            bytes: html.as_bytes().to_vec(),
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

    fn write_under(&self, root: &Path) {
        write_under(root, self.uri, &self.bytes);
    }
}

fn stock_source(stamp_bytes: &[u8]) -> Value {
    json!({
        "id": "stock.local",
        "kind": "stock-table",
        "stamp_uri": "desktop-stamp.json",
        "sha256": sha256_hex(stamp_bytes),
        "bytes": stamp_bytes.len(),
    })
}

fn write_under(root: &Path, relative: &str, bytes: &[u8]) {
    let mut path = root.to_path_buf();
    for segment in relative.split('/') {
        path.push(segment);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, bytes).expect("write test file");
}

fn default_records() -> Value {
    json!([
        {
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        },
        {
            "id": "barbarian.starting_life",
            "type": "class.starting_life",
            "extractor": "wiki.class_table.starting_life",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        },
        {
            "id": "run.first_hand",
            "type": "run.first_hand",
            "extractor": "wiki.run.first_hand",
            "sources": ["wiki.skill-systems", "wiki.a-run"]
        },
        {
            "id": "run.initial_skills",
            "type": "run.initial_skills",
            "extractor": "wiki.run.initial_skills",
            "sources": ["wiki.skill-systems", "wiki.a-run"]
        }
    ])
}

fn make_input(
    mode: &str,
    sources: &[SourceFile],
    records: Value,
    require_build_match: bool,
) -> String {
    json!({
        "schema": "d2rust.content-input/1",
        "mode": mode,
        "description": "Synthetic importer test input spec.",
        "reference": reference_value(),
        "require_build_match": require_build_match,
        "sources": sources.iter().map(SourceFile::spec).collect::<Vec<_>>(),
        "records": records,
    })
    .to_string()
}

fn make_stock_input(stamp_bytes: &[u8], require_build_match: bool) -> String {
    json!({
        "schema": "d2rust.content-input/1",
        "mode": "source-report",
        "description": "Synthetic stock build-stamp probe.",
        "reference": reference_value(),
        "require_build_match": require_build_match,
        "sources": [stock_source(stamp_bytes)],
        "records": [],
    })
    .to_string()
}

struct ReferenceFixture {
    root: TempDir,
    attributes: SourceFile,
    skill_systems: SourceFile,
    a_run: SourceFile,
}

impl ReferenceFixture {
    fn new() -> Self {
        Self::with_pages(
            &synthetic_attributes(REFERENCE_BUILD, REFERENCE_COMMIT),
            &synthetic_skill_systems(REFERENCE_BUILD, REFERENCE_COMMIT),
            &synthetic_a_run(REFERENCE_BUILD, REFERENCE_COMMIT),
        )
    }

    fn with_pages(attributes: &str, skill_systems: &str, a_run: &str) -> Self {
        let root = TempDir::new("ref");
        let attributes = SourceFile::wiki("wiki.attributes", WIKI_ATTRIBUTES, attributes);
        let skill_systems =
            SourceFile::wiki("wiki.skill-systems", WIKI_SKILL_SYSTEMS, skill_systems);
        let a_run = SourceFile::wiki("wiki.a-run", WIKI_A_RUN, a_run);
        attributes.write_under(root.path());
        skill_systems.write_under(root.path());
        a_run.write_under(root.path());
        Self {
            root,
            attributes,
            skill_systems,
            a_run,
        }
    }

    fn all_sources(&self) -> Vec<SourceFile> {
        vec![
            self.attributes.clone(),
            self.skill_systems.clone(),
            self.a_run.clone(),
        ]
    }

    fn standard_input(&self) -> String {
        make_input("normalize", &self.all_sources(), default_records(), true)
    }
}

fn make_provider(root: Option<&Path>, stock: Option<&Path>) -> NativeFsProvider {
    NativeFsProvider::new(root, stock).expect("native provider roots")
}

fn import_err(
    input: &str,
    root: Option<&Path>,
    stock: Option<&Path>,
    options: ImportOptions,
) -> ContentError {
    let provider = make_provider(root, stock);
    import_content_text(input, &provider, options).expect_err("expected import failure")
}

fn assert_code(error: &ContentError, expected: &str) {
    assert_eq!(error.code(), expected, "unexpected error: {error:?}");
}

#[test]
fn synthetic_reference_imports_all_four_records_and_canonical_output() {
    let fixture = ReferenceFixture::new();
    let provider = make_provider(Some(fixture.root.path()), None);
    let input = fixture.standard_input();
    let imported = import_content_text(&input, &provider, ImportOptions::default()).unwrap();
    let manifest = imported.content_manifest().expect("content manifest");
    assert_eq!(
        manifest.to_json_value()["schema"],
        json!("d2rust.content/1")
    );
    assert_eq!(
        manifest
            .sources()
            .iter()
            .map(|source| source.id().as_str())
            .collect::<Vec<_>>(),
        vec!["wiki.a-run", "wiki.attributes", "wiki.skill-systems"]
    );
    for source in manifest.sources() {
        assert_eq!(source.kind().as_str(), "wiki-html");
        assert!(source.build_match());
        assert!(source.uri().as_str().starts_with("d2-survivors-web/"));
        assert!(!source.uri().as_str().contains("/Users/"));
        assert!(!source.uri().as_str().contains("importer-ref"));
    }
    let base = manifest.record("barbarian.base_attributes").unwrap();
    assert_eq!(
        base.data(),
        &d2s_content::RecordData::ClassBaseAttributes {
            class_id: d2s_content::ClassId::parse("barbarian").unwrap(),
            strength: 30,
            dexterity: 20,
            vitality: 25,
            energy: 10,
        }
    );
    let life = manifest.record("barbarian.starting_life").unwrap();
    assert_eq!(
        life.data(),
        &d2s_content::RecordData::ClassStartingLife {
            class_id: d2s_content::ClassId::parse("barbarian").unwrap(),
            max_life: 110,
        }
    );
    let first_hand = manifest.record("run.first_hand").unwrap();
    assert_eq!(
        first_hand.data(),
        &d2s_content::RecordData::RunFirstHand {
            hand_size: 3,
            one_per_tree: true,
            tree_count: 3,
        }
    );
    let initial = manifest.record("run.initial_skills").unwrap();
    assert_eq!(
        initial.data(),
        &d2s_content::RecordData::RunInitialSkills {
            learned_skill_count: 0,
        }
    );
    for id in ["run.first_hand", "run.initial_skills"] {
        let value = manifest.record(id).unwrap().data().to_json_value();
        assert!(!value.as_object().unwrap().contains_key("class_id"));
    }
    let canonical = imported.to_canonical_json_line().unwrap();
    assert!(canonical.ends_with('\n'));
    assert!(!canonical.contains("importer-ref"));
    assert!(!canonical.contains("/Users/"));
    assert!(!canonical.contains("generated_at"));
    let reparsed = ContentManifest::parse_json(&canonical).unwrap();
    assert_eq!(&reparsed, manifest);
    // Deterministic canonical serialization and manifest hash.
    assert_eq!(
        canonical,
        format!("{}\n", canonical_json(&manifest.to_json_value()).unwrap())
    );
    assert_eq!(
        imported.summary(),
        format!(
            "records=4 content_hash={}",
            manifest.content_hash().as_str()
        )
    );

    // Output writer writes only inside the explicit artifacts boundary.
    let repo = TempDir::new("repo");
    let out_path =
        write_canonical_output(repo.path(), "artifacts/content/synthetic.json", &imported).unwrap();
    assert_eq!(
        out_path,
        fs::canonicalize(repo.path())
            .unwrap()
            .join("artifacts/content/synthetic.json")
    );
    assert_eq!(fs::read_to_string(out_path).unwrap(), canonical);
}

#[test]
fn reordering_input_sources_records_and_refs_keeps_canonical_output_stable() {
    let fixture = ReferenceFixture::new();
    let mut sources = fixture.all_sources();
    sources.reverse();
    let mut records = default_records();
    for record in records.as_array_mut().unwrap() {
        if record["id"] == "run.first_hand" || record["id"] == "run.initial_skills" {
            let refs = record["sources"].as_array_mut().unwrap();
            refs.reverse();
        }
    }
    records.as_array_mut().unwrap().reverse();
    let input = make_input("normalize", &sources, records, true);
    let provider_a = make_provider(Some(fixture.root.path()), None);
    let import_a = import_content_text(
        &fixture.standard_input(),
        &provider_a,
        ImportOptions::default(),
    )
    .unwrap();
    let provider_b = make_provider(Some(fixture.root.path()), None);
    let import_b = import_content_text(&input, &provider_b, ImportOptions::default()).unwrap();
    assert_eq!(
        import_a.to_canonical_json_line().unwrap(),
        import_b.to_canonical_json_line().unwrap()
    );
}

#[test]
fn class_tables_reject_missing_malformed_and_ambiguous_layouts() {
    let fixture = ReferenceFixture::new();
    let root = fixture.root.path();
    let base_record = json!([{
        "id": "barbarian.base_attributes",
        "type": "class.base_attributes",
        "extractor": "wiki.class_table.attributes",
        "sources": ["wiki.attributes"],
        "args": { "class_id": "barbarian" }
    }]);
    let life_record = json!([{
        "id": "barbarian.starting_life",
        "type": "class.starting_life",
        "extractor": "wiki.class_table.starting_life",
        "sources": ["wiki.attributes"],
        "args": { "class_id": "barbarian" }
    }]);
    let normal = synthetic_attributes(REFERENCE_BUILD, REFERENCE_COMMIT);

    let cases: Vec<(&str, String, Value, &str)> = vec![
        (
            "missing section",
            normal.replace("id=\"classes\"", "id=\"other\""),
            base_record.clone(),
            "WIKI_SECTION_NOT_FOUND",
        ),
        (
            "duplicate section",
            normal.replace(
                "<section id=\"classes\">",
                "<section id=\"classes\"></section><section id=\"classes\">",
            ),
            base_record.clone(),
            "WIKI_SECTION_AMBIGUOUS",
        ),
        (
            "no tables",
            normal.replace("<table", "<div").replace("</table>", "</div>"),
            base_record.clone(),
            "WIKI_TABLE_NOT_FOUND",
        ),
        (
            "wrong header",
            normal.replace(">Strength<", ">Power<"),
            base_record.clone(),
            "EXTRACTOR_ROW_NOT_FOUND",
        ),
        (
            "missing class row",
            normal.replace("<span data-in=\"en\">Barbarian</span>", "<span data-in=\"en\">Druid</span>"),
            base_record.clone(),
            "EXTRACTOR_ROW_NOT_FOUND",
        ),
        (
            "duplicate class row same table",
            normal.replace(
                "<tr><td><span data-in=\"en\">Amazon</span><span data-in=\"ko\" lang=\"ko\">아마존</span></td><td>20</td><td>25</td><td>20</td><td>15</td><td><span data-in=\"en\">Dexterity</span></td></tr>",
                "<tr><td><span data-in=\"en\">Amazon</span><span data-in=\"ko\" lang=\"ko\">아마존</span></td><td>20</td><td>25</td><td>20</td><td>15</td><td><span data-in=\"en\">Dexterity</span></td></tr><tr><td><span data-in=\"en\">Barbarian</span></td><td>30</td><td>20</td><td>25</td><td>10</td><td>x</td></tr>",
            ),
            base_record.clone(),
            "EXTRACTOR_ROW_AMBIGUOUS",
        ),
        (
            "duplicate matching table",
            normal.replace(
                "</section>",
                "<div><table><thead><tr><th>Class</th><th>Strength</th><th>Dexterity</th><th>Vitality</th><th>Energy</th></tr></thead><tbody><tr><td>Barbarian</td><td>30</td><td>20</td><td>25</td><td>10</td></tr></tbody></table></div></section>",
            ),
            base_record.clone(),
            "EXTRACTOR_ROW_AMBIGUOUS",
        ),
        (
            "short row",
            normal.replace(
                "<tr><td><span data-in=\"en\">Barbarian</span><span data-in=\"ko\" lang=\"ko\">야만용사</span></td><td>30</td><td>20</td><td>25</td><td>10</td><td><span data-in=\"en\">Strength</span><span data-in=\"ko\" lang=\"ko\">힘</span></td></tr>",
                "<tr><td><span data-in=\"en\">Barbarian</span></td><td>30</td></tr>",
            ),
            base_record.clone(),
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
        ),
        (
            "non integer cell",
            normal.replace(">30<", ">N/A<"),
            base_record.clone(),
            "EXTRACTOR_VALUE_NOT_INTEGER",
        ),
        (
            "out of range cell",
            normal.replace(">30<", ">999999999999999999999999999999<"),
            base_record.clone(),
            "EXTRACTOR_VALUE_OUT_OF_RANGE",
        ),
        (
            "missing life header",
            normal.replace("Life at level 1", "Life at level 2"),
            life_record.clone(),
            "EXTRACTOR_ROW_NOT_FOUND",
        ),
        (
            "short life row",
            normal.replace(
                "<tr><td><span data-in=\"en\">Barbarian</span></td><td>110</td><td>4</td><td>8</td><td>10</td><td>1</td><td>1</td></tr>",
                "<tr><td><span data-in=\"en\">Barbarian</span></td></tr>",
            ),
            life_record.clone(),
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
        ),
        (
            "non integer life",
            normal.replace(">110<", ">N/A<"),
            life_record.clone(),
            "EXTRACTOR_VALUE_NOT_INTEGER",
        ),
    ];
    for (name, html, records, expected_code) in cases {
        let source = SourceFile::wiki("wiki.attributes", WIKI_ATTRIBUTES, &html);
        source.write_under(root);
        let input = make_input("normalize", &[source], records, true);
        let error = import_err(&input, Some(root), None, ImportOptions::default());
        assert_eq!(error.code(), expected_code, "case {name}: {error:?}");
    }

    // Missing class row and malformed short row behaviour is asserted directly
    // with a row that still parses cells but has fewer than five cells.
    let short_header = normal.replace(
        "<th><span data-in=\"en\">Energy</span><span data-in=\"ko\" lang=\"ko\">에너지</span></th>",
        "",
    );
    let source = SourceFile::wiki("wiki.attributes", WIKI_ATTRIBUTES, &short_header);
    source.write_under(root);
    let input = make_input("normalize", &[source], base_record, true);
    let error = import_err(&input, Some(root), None, ImportOptions::default());
    assert_eq!(error.code(), "EXTRACTOR_ROW_NOT_FOUND");
}

#[test]
fn run_sentences_and_class_generic_records_fail_explicitly() {
    let attributes = synthetic_attributes(REFERENCE_BUILD, REFERENCE_COMMIT);
    let skill_systems = synthetic_skill_systems(REFERENCE_BUILD, REFERENCE_COMMIT);
    let a_run = synthetic_a_run(REFERENCE_BUILD, REFERENCE_COMMIT);
    let first_hand = json!([{
        "id": "run.first_hand",
        "type": "run.first_hand",
        "extractor": "wiki.run.first_hand",
        "sources": ["wiki.skill-systems", "wiki.a-run"]
    }]);
    let initial = json!([{
        "id": "run.initial_skills",
        "type": "run.initial_skills",
        "extractor": "wiki.run.initial_skills",
        "sources": ["wiki.skill-systems", "wiki.a-run"]
    }]);

    let run_case = |skill: &str, a_run: &str, records: Value| -> String {
        let fixture = ReferenceFixture::with_pages(&attributes, skill, a_run);
        let input = make_input(
            "normalize",
            &[fixture.skill_systems.clone(), fixture.a_run.clone()],
            records,
            true,
        );
        let error = import_err(
            &input,
            Some(fixture.root.path()),
            None,
            ImportOptions::default(),
        );
        error.code().to_owned()
    };

    // Missing rule sentences fail explicitly.
    let missing_run = skill_systems.replace(
        "A new run starts with no skill, as a Diablo II character starts with no skill point spent. ",
        "",
    );
    assert_eq!(
        run_case(&missing_run, &a_run, first_hand.clone()),
        "EXTRACTOR_CLAIM_NOT_FOUND"
    );
    assert_eq!(
        run_case(&missing_run, &a_run, initial.clone()),
        "EXTRACTOR_CLAIM_NOT_FOUND"
    );
    let missing_a_run_first_card = a_run.replace(
        " Your first card comes at once: one first skill of each tree.",
        "",
    );
    assert_eq!(
        run_case(
            &skill_systems,
            &missing_a_run_first_card,
            first_hand.clone()
        ),
        "EXTRACTOR_CLAIM_NOT_FOUND"
    );
    let missing_level1 = a_run.replace("starts at level 1 with no skill", "starts at level 2");
    assert_eq!(
        run_case(&skill_systems, &missing_level1, initial.clone()),
        "EXTRACTOR_CLAIM_NOT_FOUND"
    );

    // Ambiguous sentences (duplicate, even with the same value) are explicit errors.
    let duplicate_no_skill = format!("{skill_systems}<p>A new run starts with no skill</p>");
    assert_eq!(
        run_case(&duplicate_no_skill, &a_run, first_hand.clone()),
        "EXTRACTOR_CLAIM_AMBIGUOUS"
    );
    assert_eq!(
        run_case(&duplicate_no_skill, &a_run, initial.clone()),
        "EXTRACTOR_CLAIM_AMBIGUOUS"
    );
    let duplicate_tree_sentence = format!(
        "{skill_systems}<li><span data-in=\"en\">one card for each of your class’s two trees</span></li>"
    );
    assert_eq!(
        run_case(&duplicate_tree_sentence, &a_run, first_hand.clone()),
        "EXTRACTOR_CLAIM_AMBIGUOUS"
    );
    let duplicate_first_card =
        format!("{a_run}<p>Your first card comes at once: one first skill of each tree.</p>");
    assert_eq!(
        run_case(&skill_systems, &duplicate_first_card, first_hand.clone()),
        "EXTRACTOR_CLAIM_AMBIGUOUS"
    );

    // Tree count is parsed from the sentence rather than hardcoded.
    let two_trees = skill_systems.replace("three trees", "two trees");
    let fixture = ReferenceFixture::with_pages(&attributes, &two_trees, &a_run);
    let input = make_input(
        "normalize",
        &[fixture.skill_systems.clone(), fixture.a_run.clone()],
        first_hand,
        true,
    );
    let provider = make_provider(Some(fixture.root.path()), None);
    let imported = import_content_text(&input, &provider, ImportOptions::default()).unwrap();
    let manifest = imported.content_manifest().unwrap();
    assert_eq!(
        manifest.record("run.first_hand").unwrap().data(),
        &d2s_content::RecordData::RunFirstHand {
            hand_size: 2,
            one_per_tree: true,
            tree_count: 2,
        }
    );

    // Unsupported counts fail rather than being guessed.
    let zero_trees = skill_systems.replace("three trees", "0 trees");
    assert_eq!(
        run_case(
            &zero_trees,
            &a_run,
            json!([{
                "id": "run.first_hand",
                "type": "run.first_hand",
                "extractor": "wiki.run.first_hand",
                "sources": ["wiki.skill-systems", "wiki.a-run"]
            }])
        ),
        "EXTRACTOR_VALUE_UNSUPPORTED"
    );
    let eleven_trees = skill_systems.replace("three trees", "eleven trees");
    assert_eq!(
        run_case(
            &eleven_trees,
            &a_run,
            json!([{
                "id": "run.first_hand",
                "type": "run.first_hand",
                "extractor": "wiki.run.first_hand",
                "sources": ["wiki.skill-systems", "wiki.a-run"]
            }])
        ),
        "EXTRACTOR_CLAIM_NOT_FOUND"
    );

    // A class-generic run record rejects class-scoped args and never emits class_id.
    let fixture = ReferenceFixture::new();
    let bad_input = make_input(
        "normalize",
        &[fixture.skill_systems.clone(), fixture.a_run.clone()],
        json!([{
            "id": "run.first_hand",
            "type": "run.first_hand",
            "extractor": "wiki.run.first_hand",
            "sources": ["wiki.skill-systems", "wiki.a-run"],
            "args": { "class_id": "barbarian" }
        }]),
        true,
    );
    let error = import_err(
        &bad_input,
        Some(fixture.root.path()),
        None,
        ImportOptions::default(),
    );
    assert_eq!(error.code(), "FIELD_INVALID");
    assert!(error.to_string().contains("class-generic"));
    let standard_input = fixture.standard_input();
    let imported = import_content_text(
        &standard_input,
        &make_provider(Some(fixture.root.path()), None),
        ImportOptions::default(),
    )
    .unwrap();
    let canonical = imported.to_canonical_json_line().unwrap();
    let value = parse_strict_json(&canonical).unwrap();
    for record in value["records"].as_array().unwrap() {
        if record["id"] == "run.first_hand" || record["id"] == "run.initial_skills" {
            assert!(!record["data"].as_object().unwrap().contains_key("class_id"));
        }
    }
}

#[test]
fn build_stamp_mismatch_ambiguity_and_namespace_failures() {
    let attributes = synthetic_attributes(REFERENCE_BUILD, REFERENCE_COMMIT);
    let skill_systems = synthetic_skill_systems(REFERENCE_BUILD, REFERENCE_COMMIT);
    let a_run = synthetic_a_run(REFERENCE_BUILD, REFERENCE_COMMIT);
    let base_record = json!([{
        "id": "barbarian.base_attributes",
        "type": "class.base_attributes",
        "extractor": "wiki.class_table.attributes",
        "sources": ["wiki.attributes"],
        "args": { "class_id": "barbarian" }
    }]);

    // Missing stamp: normalize fails BUILD_MISMATCH; source-report records unverified build metadata.
    let no_footer = attributes.replace(&build_footer(REFERENCE_BUILD, REFERENCE_COMMIT), "");
    let fixture = ReferenceFixture::with_pages(&no_footer, &skill_systems, &a_run);
    let input = make_input(
        "normalize",
        std::slice::from_ref(&fixture.attributes),
        base_record.clone(),
        true,
    );
    let error = import_err(
        &input,
        Some(fixture.root.path()),
        None,
        ImportOptions::default(),
    );
    assert_eq!(error.code(), "BUILD_MISMATCH");
    assert!(error.to_string().contains("unknown version"));
    let report_input = make_input(
        "source-report",
        std::slice::from_ref(&fixture.attributes),
        json!([]),
        false,
    );
    let imported = import_content_text(
        &report_input,
        &make_provider(Some(fixture.root.path()), None),
        ImportOptions::default(),
    )
    .unwrap();
    let report = imported.source_report().unwrap();
    assert!(report.any_build_mismatch());
    assert_eq!(report.sources()[0].build().version(), None);
    assert_eq!(report.sources()[0].build().commit(), None);
    assert!(report.require_verified_content().is_err());

    // Conflicting or repeated stamps fail explicitly.
    let conflicting = attributes.replace(
        &build_footer(REFERENCE_BUILD, REFERENCE_COMMIT),
        &format!(
            "{} {}",
            build_footer(REFERENCE_BUILD, REFERENCE_COMMIT),
            build_footer("20261217.1", "deadbee")
        ),
    );
    let fixture = ReferenceFixture::with_pages(&conflicting, &skill_systems, &a_run);
    let input = make_input(
        "normalize",
        std::slice::from_ref(&fixture.attributes),
        base_record.clone(),
        true,
    );
    let error = import_err(
        &input,
        Some(fixture.root.path()),
        None,
        ImportOptions::default(),
    );
    assert_eq!(error.code(), "WIKI_BUILD_PIN_AMBIGUOUS");
    let repeated = attributes.replace(
        &build_footer(REFERENCE_BUILD, REFERENCE_COMMIT),
        &format!(
            "{} {}",
            build_footer(REFERENCE_BUILD, REFERENCE_COMMIT),
            build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
        ),
    );
    let fixture = ReferenceFixture::with_pages(&repeated, &skill_systems, &a_run);
    let input = make_input(
        "normalize",
        std::slice::from_ref(&fixture.attributes),
        base_record.clone(),
        true,
    );
    let error = import_err(
        &input,
        Some(fixture.root.path()),
        None,
        ImportOptions::default(),
    );
    assert_eq!(error.code(), "WIKI_BUILD_PIN_AMBIGUOUS");

    // Wrong commit and stale build stay unverified and fail normalize.
    for (build, commit) in [
        (REFERENCE_BUILD, "deadbee"),
        ("20261217.1", REFERENCE_COMMIT),
        ("2026.1224.1", REFERENCE_COMMIT),
    ] {
        let page = attributes.replace(
            &build_footer(REFERENCE_BUILD, REFERENCE_COMMIT),
            &build_footer(build, commit),
        );
        let fixture = ReferenceFixture::with_pages(&page, &skill_systems, &a_run);
        let report_input = make_input(
            "source-report",
            std::slice::from_ref(&fixture.attributes),
            json!([]),
            false,
        );
        let imported = import_content_text(
            &report_input,
            &make_provider(Some(fixture.root.path()), None),
            ImportOptions::default(),
        )
        .unwrap();
        let report = imported.source_report().unwrap();
        assert!(report.any_build_mismatch(), "build {build} commit {commit}");
        assert!(!report.sources()[0].build_match());
        let input = make_input(
            "normalize",
            std::slice::from_ref(&fixture.attributes),
            base_record.clone(),
            false,
        );
        let error = import_err(
            &input,
            Some(fixture.root.path()),
            None,
            ImportOptions::default(),
        );
        assert_eq!(error.code(), "BUILD_MISMATCH");
    }
}

#[test]
fn stock_probe_namespace_mapping_is_report_only_and_never_copies_metadata() {
    let stock_root = TempDir::new("stock");
    let make_stamp = |app: &str| {
        let stamp = json!({
            "app": app,
            "installDir": "/Users/example/private/install",
            "at": "2026-12-17T00:00:00Z"
        });
        serde_json::to_vec(&stamp).unwrap()
    };
    let write_stamp = |bytes: &[u8]| {
        write_under(stock_root.path(), "desktop-stamp.json", bytes);
    };

    // Stale app release reports build_match=false and never copies extras.
    let stale = make_stamp("2026.1217.1");
    write_stamp(&stale);
    let input = make_stock_input(&stale, false);
    let provider = make_provider(None, Some(stock_root.path()));
    let imported = import_content_text(&input, &provider, ImportOptions::default()).unwrap();
    let report = imported.source_report().unwrap();
    assert_eq!(report.reference_app_release(), REFERENCE_APP_RELEASE);
    assert!(report.any_build_mismatch());
    assert_eq!(report.sources()[0].kind(), SourceKind::StockTable);
    assert_eq!(report.sources()[0].uri().as_str(), "desktop-stamp.json");
    assert!(!report.sources()[0].build_match());
    assert_eq!(
        report.sources()[0].build().namespace().as_str(),
        "app_release"
    );
    assert_eq!(report.sources()[0].build().version(), Some("2026.1217.1"));
    assert_eq!(report.sources()[0].build().game_build(), Some("20261217.1"));
    assert_eq!(report.sources()[0].build().commit(), None);
    let canonical = imported.to_canonical_json_line().unwrap();
    assert!(!canonical.contains("installDir"));
    assert!(!canonical.contains("/Users/example"));
    assert!(!canonical.contains("2026-12-17"));

    // Requiring build match refuses stale stock and imports no numbers.
    let provider = make_provider(None, Some(stock_root.path()));
    let error = import_content_text(
        &input,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), "BUILD_MISMATCH");
    assert!(error.to_string().contains("build-identical input required"));
    assert!(error.to_string().contains("app release 2026.1217.1"));
    assert!(error.to_string().contains("maps to game build 20261217.1"));

    // Current app release maps to the pinned build.
    let current = make_stamp("2026.1224.1");
    write_stamp(&current);
    let input = make_stock_input(&current, true);
    let provider = make_provider(None, Some(stock_root.path()));
    let imported = import_content_text(&input, &provider, ImportOptions::default()).unwrap();
    let report = imported.source_report().unwrap();
    assert!(!report.any_build_mismatch());
    assert!(report.sources()[0].build_match());
    assert_eq!(
        report.sources()[0].build().game_build(),
        Some(REFERENCE_BUILD)
    );

    // Another patch release stays mismatched.
    let other_patch = make_stamp("2026.1224.2");
    write_stamp(&other_patch);
    let input = make_stock_input(&other_patch, false);
    let provider = make_provider(None, Some(stock_root.path()));
    let imported = import_content_text(&input, &provider, ImportOptions::default()).unwrap();
    let report = imported.source_report().unwrap();
    assert!(report.any_build_mismatch());
    assert_eq!(report.sources()[0].build().game_build(), Some("20261224.2"));

    // Wrong namespace and malformed stamps fail STAMP_INVALID.
    let wrong_namespace = make_stamp("20261224.1");
    write_stamp(&wrong_namespace);
    let input = make_stock_input(&wrong_namespace, false);
    let error = import_err(
        &input,
        None,
        Some(stock_root.path()),
        ImportOptions::default(),
    );
    assert_code(&error, "STAMP_INVALID");
    for bad_stamp in [
        serde_json::to_vec(&json!({"app": ""})).unwrap(),
        serde_json::to_vec(&json!({"app": 42})).unwrap(),
        serde_json::to_vec(&json!([])).unwrap(),
        b"not json".to_vec(),
    ] {
        write_stamp(&bad_stamp);
        let input = make_stock_input(&bad_stamp, false);
        let error = import_err(
            &input,
            None,
            Some(stock_root.path()),
            ImportOptions::default(),
        );
        if bad_stamp.as_slice() == b"not json" {
            assert_code(&error, "SOURCE_JSON_INVALID");
        } else {
            assert_code(&error, "STAMP_INVALID");
        }
    }

    // Unapproved stock metadata and stock-derived records are refused before reading.
    let itemstats_input =
        make_stock_input(&current, false).replace("desktop-stamp.json", "itemstats.json");
    let provider = make_provider(None, Some(stock_root.path()));
    let error =
        import_content_text(&itemstats_input, &provider, ImportOptions::default()).unwrap_err();
    assert_code(&error, "UNAPPROVED_STOCK_METADATA");
    let normalize_with_stock = json!({
        "schema": "d2rust.content-input/1",
        "mode": "normalize",
        "description": "Synthetic invalid stock normalize input.",
        "reference": reference_value(),
        "require_build_match": false,
        "sources": [stock_source(&current)],
        "records": [{
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["stock.local"],
            "args": { "class_id": "barbarian" }
        }]
    })
    .to_string();
    let provider = make_provider(None, Some(stock_root.path()));
    let error = import_content_text(&normalize_with_stock, &provider, ImportOptions::default())
        .unwrap_err();
    assert_code(&error, "SOURCE_NOT_AUTHORITATIVE");
}

#[test]
fn missing_roots_and_bad_roots_fail_explicitly() {
    let fixture = ReferenceFixture::new();
    let input = fixture.standard_input();
    let provider = make_provider(None, None);
    let error = import_content_text(&input, &provider, ImportOptions::default()).unwrap_err();
    assert_code(&error, "REFERENCE_ROOT_MISSING");

    let missing = TempDir::new("missing");
    let missing_path = missing.path().join("does-not-exist");
    let error = match NativeFsProvider::new(Some(&missing_path), None) {
        Ok(_) => panic!("missing root must fail"),
        Err(error) => error,
    };
    assert_code(&error, "ROOT_NOT_FOUND");
    let file_root = missing.path().join("root-file");
    fs::write(&file_root, b"x").unwrap();
    let error = match NativeFsProvider::new(Some(&file_root), None) {
        Ok(_) => panic!("file root must fail"),
        Err(error) => error,
    };
    assert_code(&error, "ROOT_NOT_DIRECTORY");

    let stock_root = TempDir::new("stock-missing-root");
    let stamp = br#"{"app":"2026.1224.1"}"#;
    write_under(stock_root.path(), "desktop-stamp.json", stamp);
    let stock_input = make_stock_input(stamp, false);
    let provider = make_provider(None, None);
    let error = import_content_text(&stock_input, &provider, ImportOptions::default()).unwrap_err();
    assert_code(&error, "STOCK_ROOT_MISSING");
}

#[test]
fn source_hash_length_text_policy_and_size_limits_fail_before_extraction() {
    let fixture = ReferenceFixture::new();
    let root = fixture.root.path();
    let base_record = json!([{
        "id": "barbarian.base_attributes",
        "type": "class.base_attributes",
        "extractor": "wiki.class_table.attributes",
        "sources": ["wiki.attributes"],
        "args": { "class_id": "barbarian" }
    }]);
    let good_source = fixture.attributes.clone();

    // Declared hash mismatch.
    let mut bad_hash = good_source.spec();
    bad_hash["sha256"] = json!("0".repeat(64));
    let mut input_value = parse_strict_json(&make_input(
        "normalize",
        std::slice::from_ref(&good_source),
        base_record.clone(),
        true,
    ))
    .unwrap();
    input_value["sources"][0] = bad_hash;
    let error = import_err(
        &input_value.to_string(),
        Some(root),
        None,
        ImportOptions::default(),
    );
    assert_code(&error, "SOURCE_HASH_MISMATCH");

    // Declared byte count mismatch.
    let mut bad_bytes = good_source.spec();
    bad_bytes["bytes"] = json!(good_source.bytes.len() + 1);
    input_value["sources"][0] = bad_bytes;
    let error = import_err(
        &input_value.to_string(),
        Some(root),
        None,
        ImportOptions::default(),
    );
    assert_code(&error, "SOURCE_SIZE_MISMATCH");

    // Actual file bytes changed after the input spec was created.
    let changed = good_source
        .bytes
        .iter()
        .copied()
        .map(|byte| if byte == b'3' { b'4' } else { byte })
        .collect::<Vec<_>>();
    write_under(root, WIKI_ATTRIBUTES, &changed);
    let input = make_input(
        "normalize",
        std::slice::from_ref(&good_source),
        base_record.clone(),
        true,
    );
    let error = import_err(&input, Some(root), None, ImportOptions::default());
    assert_code(&error, "SOURCE_HASH_MISMATCH");

    // Bad UTF-8, NUL and binary signatures are rejected even with matching hash/bytes.
    for (bytes, expected) in [
        (vec![0xff, 0xfe, 0xfd], "NON_TEXT_SOURCE_REJECTED"),
        (b"<html>\0</html>".to_vec(), "BINARY_SOURCE_REJECTED"),
        (
            vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a],
            "BINARY_SOURCE_REJECTED",
        ),
        (b"%PDF-1.7".to_vec(), "BINARY_SOURCE_REJECTED"),
    ] {
        let source = SourceFile {
            id: "wiki.attributes",
            uri: WIKI_ATTRIBUTES,
            bytes: bytes.clone(),
        };
        source.write_under(root);
        let input = make_input("normalize", &[source], base_record.clone(), true);
        let error = import_err(&input, Some(root), None, ImportOptions::default());
        assert_code(&error, expected);
    }

    // > 8 MiB sparse file is rejected from metadata without reading it.
    let oversize_path = root.join(WIKI_ATTRIBUTES);
    if let Some(parent) = oversize_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    {
        let file = File::create(&oversize_path).unwrap();
        file.set_len(MAX_SOURCE_BYTES as u64 + 1).unwrap();
    }
    let oversize_source = SourceFile {
        id: "wiki.attributes",
        uri: WIKI_ATTRIBUTES,
        bytes: b"placeholder".to_vec(),
    };
    let mut spec = oversize_source.spec();
    spec["bytes"] = json!(MAX_SOURCE_BYTES + 1);
    spec["sha256"] = json!("0".repeat(64));
    let mut input_value = parse_strict_json(&make_input(
        "normalize",
        &[oversize_source],
        base_record,
        true,
    ))
    .unwrap();
    input_value["sources"][0] = spec;
    let input_text = input_value.to_string();
    let parsed = parse_content_input(&input_text).unwrap();
    let source_spec = parsed.sources()[0].clone();
    let native_provider = make_provider(Some(root), None);
    let error = native_provider.read_input_bytes(&source_spec).unwrap_err();
    assert_code(&error, "SOURCE_TOO_LARGE");
    assert_eq!(native_provider.read_count(), 0);
    let error = import_err(&input_text, Some(root), None, ImportOptions::default());
    assert_code(&error, "SOURCE_TOO_LARGE");

    // Input spec files themselves are also bounded.
    let big_input = root.join("big-input.json");
    {
        let file = File::create(&big_input).unwrap();
        file.set_len(MAX_SOURCE_BYTES as u64 + 1).unwrap();
    }
    let error = read_input_spec_file(&big_input).unwrap_err();
    assert_code(&error, "SOURCE_TOO_LARGE");
    let error = read_input_spec_text(&big_input).unwrap_err();
    assert_code(&error, "SOURCE_TOO_LARGE");

    // Forbidden source paths are rejected by portable URI policy.
    for (uri, expected) in [
        ("/Users/example/attributes.html", "MACHINE_SPECIFIC_PATH"),
        ("../escape.html", "PATH_INVALID"),
        ("wiki/../sprites/index.html", "PATH_INVALID"),
        ("wiki/sprites/index.html", "MEDIA_PATH_REJECTED"),
        ("wiki/hero.png", "MEDIA_METADATA_REJECTED"),
        ("wiki/.local/index.html", "UNAPPROVED_LOCAL_PATH"),
        ("wiki/assets/index.html", "UNAPPROVED_LOCAL_PATH"),
        ("wiki/index.txt", "PATH_EXTENSION_REJECTED"),
    ] {
        let mut source = good_source.spec();
        source["uri"] = json!(uri);
        let mut input_value = parse_strict_json(&make_input(
            "normalize",
            std::slice::from_ref(&good_source),
            json!([{
                "id": "barbarian.base_attributes",
                "type": "class.base_attributes",
                "extractor": "wiki.class_table.attributes",
                "sources": ["wiki.attributes"],
                "args": { "class_id": "barbarian" }
            }]),
            true,
        ))
        .unwrap();
        input_value["sources"][0] = source;
        let error = parse_content_input(&input_value.to_string()).unwrap_err();
        assert_code(&error, expected);
    }
}

#[test]
fn reused_source_file_is_read_once_without_duplicate_output() {
    let root = TempDir::new("reuse");
    let html = synthetic_attributes(REFERENCE_BUILD, REFERENCE_COMMIT);
    let source_a = SourceFile::wiki("wiki.attributes", WIKI_ATTRIBUTES, &html);
    let mut source_b = source_a.clone();
    source_b.id = "wiki.attributes2";
    source_a.write_under(root.path());
    let records = json!([
        {
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        },
        {
            "id": "barbarian.starting_life",
            "type": "class.starting_life",
            "extractor": "wiki.class_table.starting_life",
            "sources": ["wiki.attributes2"],
            "args": { "class_id": "barbarian" }
        }
    ]);
    let input = make_input("normalize", &[source_a, source_b], records, true);
    let native_provider = make_provider(Some(root.path()), None);
    let imported = import_content_text(&input, &native_provider, ImportOptions::default()).unwrap();
    assert_eq!(native_provider.read_count(), 1);
    let manifest = imported.content_manifest().unwrap();
    assert_eq!(manifest.sources().len(), 2);
    assert_eq!(manifest.sources()[0].uri(), manifest.sources()[1].uri());
    let canonical = imported.to_canonical_json_line().unwrap();
    assert_eq!(canonical.matches("\"kind\":\"wiki-html\"").count(), 2);
    assert_eq!(canonical.matches("barbarian.base_attributes").count(), 1);
    assert_eq!(canonical.matches("barbarian.starting_life").count(), 1);
}

#[test]
fn memory_provider_supplies_host_bytes_and_checks_policy() {
    let fixture = ReferenceFixture::new();
    let mut memory = MemoryInputProvider::new();
    memory.insert_wiki_html(WIKI_ATTRIBUTES, fixture.attributes.bytes.clone());
    memory.insert_wiki_html(WIKI_SKILL_SYSTEMS, fixture.skill_systems.bytes.clone());
    memory.insert_wiki_html(WIKI_A_RUN, fixture.a_run.bytes.clone());
    let input = fixture.standard_input();
    let imported = import_content_text(&input, &memory, ImportOptions::default()).unwrap();
    assert_eq!(memory.read_count(), 3);
    assert!(imported.content_manifest().is_some());

    let mut missing = MemoryInputProvider::new();
    missing.insert_wiki_html(WIKI_ATTRIBUTES, fixture.attributes.bytes.clone());
    let error = import_content_text(&input, &missing, ImportOptions::default()).unwrap_err();
    assert_code(&error, "SOURCE_NOT_FOUND");
}

#[cfg(unix)]
#[test]
fn symlink_escapes_are_rejected_and_inside_symlinks_are_contained() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new("outside");
    let outside_html = synthetic_attributes(REFERENCE_BUILD, REFERENCE_COMMIT);
    let outside_path = outside.path().join("index.html");
    fs::write(&outside_path, &outside_html).unwrap();
    let outside_bytes = outside_html.as_bytes().to_vec();

    // File symlink pointing outside the canonical reference root.
    let root = TempDir::new("symlink-root");
    let linked_path = root.path().join(WIKI_ATTRIBUTES);
    fs::create_dir_all(linked_path.parent().unwrap()).unwrap();
    symlink(&outside_path, &linked_path).unwrap();
    let source = SourceFile {
        id: "wiki.attributes",
        uri: WIKI_ATTRIBUTES,
        bytes: outside_bytes.clone(),
    };
    let input = make_input(
        "normalize",
        &[source],
        json!([{
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        }]),
        true,
    );
    let error = import_err(&input, Some(root.path()), None, ImportOptions::default());
    assert_code(&error, "PATH_ESCAPES_ROOT");

    // Directory symlink component pointing outside.
    let root2 = TempDir::new("symlink-dir-root");
    let outside_dir = outside.path().join("wiki-dir");
    fs::create_dir_all(&outside_dir).unwrap();
    fs::write(outside_dir.join("index.html"), &outside_html).unwrap();
    symlink(&outside_dir, root2.path().join("d2-survivors-web")).unwrap();
    let uri = "d2-survivors-web/index.html";
    let source2 = SourceFile {
        id: "wiki.attributes",
        uri,
        bytes: outside_bytes.clone(),
    };
    let input2 = make_input(
        "normalize",
        &[source2],
        json!([{
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        }]),
        true,
    );
    let error = import_err(&input2, Some(root2.path()), None, ImportOptions::default());
    assert_code(&error, "PATH_ESCAPES_ROOT");

    // A symlink that resolves to a regular file inside the root is allowed by
    // realpath containment (the provider returns its bytes).
    let root3 = TempDir::new("symlink-inside-root");
    let real_uri = "d2-survivors-web/real/index.html";
    write_under(root3.path(), real_uri, &outside_bytes);
    let link_uri = "d2-survivors-web/alias.html";
    let link_path = root3.path().join(link_uri);
    fs::create_dir_all(link_path.parent().unwrap()).unwrap();
    symlink(root3.path().join(real_uri), &link_path).unwrap();
    let source3 = SourceFile {
        id: "wiki.attributes",
        uri: link_uri,
        bytes: outside_bytes.clone(),
    };
    let parsed_input = make_input(
        "normalize",
        &[source3],
        json!([{
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        }]),
        true,
    );
    let parsed = parse_content_input(&parsed_input).unwrap();
    let native_provider = make_provider(Some(root3.path()), None);
    let bytes = native_provider
        .read_input_bytes(&parsed.sources()[0])
        .unwrap();
    assert_eq!(bytes.as_slice(), outside_bytes.as_slice());

    // Broken symlink is reported as missing.
    let root4 = TempDir::new("broken-symlink-root");
    let broken = root4.path().join(WIKI_ATTRIBUTES);
    fs::create_dir_all(broken.parent().unwrap()).unwrap();
    symlink(outside.path().join("missing.html"), &broken).unwrap();
    let source4 = SourceFile {
        id: "wiki.attributes",
        uri: WIKI_ATTRIBUTES,
        bytes: outside_bytes,
    };
    let input4 = make_input(
        "normalize",
        &[source4],
        json!([{
            "id": "barbarian.base_attributes",
            "type": "class.base_attributes",
            "extractor": "wiki.class_table.attributes",
            "sources": ["wiki.attributes"],
            "args": { "class_id": "barbarian" }
        }]),
        true,
    );
    let error = import_err(&input4, Some(root4.path()), None, ImportOptions::default());
    assert_code(&error, "SOURCE_NOT_FOUND");
}

#[test]
fn output_boundary_rejects_traversal_drive_and_symlink_escapes() {
    let repo = TempDir::new("output-repo");
    let allowed = resolve_artifact_output_path(repo.path(), "artifacts/content/x.json").unwrap();
    assert_eq!(
        allowed,
        fs::canonicalize(repo.path())
            .unwrap()
            .join("artifacts/content/x.json")
    );
    let allowed_backslash =
        resolve_artifact_output_path(repo.path(), "artifacts\\content\\x.json").unwrap();
    assert_eq!(allowed_backslash, allowed);
    let allowed_absolute = allowed.to_string_lossy().to_string();
    assert_eq!(
        resolve_artifact_output_path(repo.path(), &allowed_absolute).unwrap(),
        allowed
    );

    let bad_outputs = [
        "fixtures/out.json",
        "artifacts/../outside.json",
        "artifacts\\..\\outside.json",
        "..\\artifacts\\x.json",
        "./artifacts/x.json",
        "artifacts//x.json",
        "artifacts/./x.json",
        "artifacts/content/../x.json",
        "artifacts\\content\\..\\x.json",
        "artifacts\\content\\..\\..\\outside.json",
        "foo/artifacts/x.json",
        "C:\\artifacts\\x.json",
        "\\\\server\\share\\x.json",
        "file:///tmp/artifacts/x.json",
        "file:///Users/example/artifacts/x.json",
        "~/artifacts/x.json",
        "artifacts/../../artifacts/x.json",
    ];
    for bad in bad_outputs {
        let error = resolve_artifact_output_path(repo.path(), bad).unwrap_err();
        assert_eq!(error.code(), "OUTPUT_OUTSIDE_ARTIFACTS", "{bad}");
    }
    let outside_absolute = repo
        .path()
        .join("outside.json")
        .to_string_lossy()
        .to_string();
    let error = resolve_artifact_output_path(repo.path(), &outside_absolute).unwrap_err();
    assert_code(&error, "OUTPUT_OUTSIDE_ARTIFACTS");
    let error = resolve_artifact_output_path(repo.path(), "").unwrap_err();
    assert_code(&error, "OUTPUT_PATH_REQUIRED");
    let nul = "artifacts/content/x.json\0";
    let error = resolve_artifact_output_path(repo.path(), nul).unwrap_err();
    assert_code(&error, "OUTPUT_OUTSIDE_ARTIFACTS");
    let error = resolve_artifact_output_path(repo.path(), "artifacts/content/x.txt").unwrap_err();
    assert_code(&error, "OUTPUT_EXTENSION");
    let error = resolve_artifact_output_path(repo.path(), "artifacts/.local/x.json").unwrap_err();
    assert_code(&error, "UNAPPROVED_LOCAL_PATH");
    let error = resolve_artifact_output_path(repo.path(), "artifacts/sprites/x.json").unwrap_err();
    assert_code(&error, "MEDIA_PATH_REJECTED");

    // Writing valid output uses canonical JSON and never leaves a file outside.
    let fixture = ReferenceFixture::new();
    let imported = import_content_text(
        &fixture.standard_input(),
        &make_provider(Some(fixture.root.path()), None),
        ImportOptions::default(),
    )
    .unwrap();
    let written =
        write_canonical_output(repo.path(), "artifacts/content/x.json", &imported).unwrap();
    assert!(written.starts_with(fs::canonicalize(repo.path()).unwrap().join("artifacts")));
    assert_eq!(
        fs::read_to_string(&written).unwrap(),
        imported.to_canonical_json_line().unwrap()
    );
    let error = write_canonical_output(repo.path(), "fixtures/out.json", &imported).unwrap_err();
    assert_code(&error, "OUTPUT_OUTSIDE_ARTIFACTS");
    assert!(!repo.path().join("fixtures/out.json").exists());
}

#[cfg(unix)]
#[test]
fn output_boundary_rejects_artifacts_and_parent_symlink_escapes() {
    use std::os::unix::fs::symlink;

    let fixture = ReferenceFixture::new();
    let imported = import_content_text(
        &fixture.standard_input(),
        &make_provider(Some(fixture.root.path()), None),
        ImportOptions::default(),
    )
    .unwrap();

    // artifacts/ itself is a symlink to an outside directory.
    let repo = TempDir::new("output-symlink-repo");
    let outside = TempDir::new("output-symlink-outside");
    symlink(outside.path(), repo.path().join("artifacts")).unwrap();
    let error =
        write_canonical_output(repo.path(), "artifacts/content/x.json", &imported).unwrap_err();
    assert_code(&error, "OUTPUT_OUTSIDE_ARTIFACTS");
    assert!(!outside.path().join("content/x.json").exists());

    // A parent directory inside artifacts is a symlink outside.
    let repo2 = TempDir::new("output-parent-symlink-repo");
    let outside2 = TempDir::new("output-parent-symlink-outside");
    fs::create_dir_all(repo2.path().join("artifacts")).unwrap();
    symlink(outside2.path(), repo2.path().join("artifacts/content")).unwrap();
    let error =
        write_canonical_output(repo2.path(), "artifacts/content/x.json", &imported).unwrap_err();
    assert_code(&error, "OUTPUT_OUTSIDE_ARTIFACTS");
    assert!(!outside2.path().join("x.json").exists());
}

fn imported_manifest_fixture() -> (ReferenceFixture, ImportedContent) {
    let fixture = ReferenceFixture::new();
    let imported = import_content_text(
        &fixture.standard_input(),
        &make_provider(Some(fixture.root.path()), None),
        ImportOptions::default(),
    )
    .unwrap();
    (fixture, imported)
}

fn temp_collision_path(destination: &Path) -> PathBuf {
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .expect("destination file name");
    destination.with_file_name(format!("{file_name}.{}.tmp", std::process::id()))
}

#[test]
fn output_temporary_path_file_and_directory_collisions_are_typed_and_untouched() {
    let (fixture, imported) = imported_manifest_fixture();
    let original_source_bytes = fs::read(
        fixture
            .root
            .path()
            .join("d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"),
    )
    .unwrap();
    let repo = TempDir::new("output-collision-repo");
    let content_dir = repo.path().join("artifacts/content");
    fs::create_dir_all(&content_dir).unwrap();
    let destination = content_dir.join("x.json");
    let temp_path = temp_collision_path(&destination);

    // Pre-existing regular file at the temporary path: typed collision,
    // never truncated, clobbered or removed; no destination is created.
    fs::write(&temp_path, b"existing temp file content").unwrap();
    let error = write_canonical_output(repo.path(), "artifacts/content/x.json", &imported)
        .expect_err("temp collision must fail");
    assert!(
        matches!(&error, ContentError::TemporaryFileExists { path, detail }
            if path.ends_with(&format!("x.json.{}.tmp", std::process::id()))
                && detail.contains("already exists")),
        "unexpected error: {error:?}"
    );
    assert_eq!(error.code(), "TEMPORARY_FILE_EXISTS");
    assert_eq!(fs::read(&temp_path).unwrap(), b"existing temp file content");
    assert!(!destination.exists());
    fs::remove_file(&temp_path).unwrap();

    // Pre-existing directory at the temporary path: typed collision, the
    // directory and its contents are not removed, and no destination appears.
    fs::create_dir(&temp_path).unwrap();
    let marker = temp_path.join("keep.txt");
    fs::write(&marker, b"keep directory marker").unwrap();
    let error = write_canonical_output(repo.path(), "artifacts/content/x.json", &imported)
        .expect_err("directory collision must fail");
    assert!(matches!(error, ContentError::TemporaryFileExists { .. }));
    assert_eq!(error.code(), "TEMPORARY_FILE_EXISTS");
    assert!(temp_path.is_dir());
    assert_eq!(fs::read(&marker).unwrap(), b"keep directory marker");
    assert!(!destination.exists());
    fs::remove_file(&marker).unwrap();
    fs::remove_dir(&temp_path).unwrap();

    // Source/reference bytes and the original fixture remain read-only.
    assert_eq!(
        fs::read(
            fixture
                .root
                .path()
                .join("d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html")
        )
        .unwrap(),
        original_source_bytes
    );
    assert!(!fixture.root.path().join("artifacts").exists());
}

#[cfg(unix)]
#[test]
fn output_temporary_symlink_collisions_never_follow_or_clobber_outside_sentinel() {
    use std::os::unix::fs::symlink;

    let (fixture, imported) = imported_manifest_fixture();
    let repo = TempDir::new("output-temp-symlink-repo");
    let outside = TempDir::new("output-temp-symlink-outside");
    let content_dir = repo.path().join("artifacts/content");
    fs::create_dir_all(&content_dir).unwrap();
    let destination = content_dir.join("x.json");
    let temp_path = temp_collision_path(&destination);
    let source_path = fixture
        .root
        .path()
        .join("d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html");
    let original_source_bytes = fs::read(&source_path).unwrap();

    // Planted symlink from the deterministic temp path to an outside sentinel.
    let sentinel = outside.path().join("sentinel.txt");
    let sentinel_bytes = b"outside sentinel must stay unchanged";
    fs::write(&sentinel, sentinel_bytes).unwrap();
    symlink(&sentinel, &temp_path).unwrap();
    let error = write_canonical_output(repo.path(), "artifacts/content/x.json", &imported)
        .expect_err("symlink temp collision must fail");
    assert!(matches!(error, ContentError::TemporaryFileExists { .. }));
    assert_eq!(error.code(), "TEMPORARY_FILE_EXISTS");
    assert_eq!(fs::read(&sentinel).unwrap(), sentinel_bytes);
    assert!(
        fs::symlink_metadata(&temp_path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_link(&temp_path).unwrap(), sentinel);
    assert!(!destination.exists());
    assert_eq!(fs::read(&source_path).unwrap(), original_source_bytes);
    fs::remove_file(&temp_path).unwrap();

    // Dangling symlink to a non-existent outside path: still typed collision,
    // no outside file is created and the dangling link is not removed.
    let dangling_target = outside.path().join("never-created.json");
    assert!(!dangling_target.exists());
    symlink(&dangling_target, &temp_path).unwrap();
    let error = write_canonical_output(repo.path(), "artifacts/content/x.json", &imported)
        .expect_err("dangling symlink temp collision must fail");
    assert!(matches!(error, ContentError::TemporaryFileExists { .. }));
    assert_eq!(error.code(), "TEMPORARY_FILE_EXISTS");
    assert!(!dangling_target.exists());
    assert!(
        fs::symlink_metadata(&temp_path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!destination.exists());
    assert_eq!(fs::read(&source_path).unwrap(), original_source_bytes);
    fs::remove_file(&temp_path).unwrap();
}

#[cfg(unix)]
#[test]
fn output_final_target_symlink_is_rejected_without_touching_outside_sentinel() {
    use std::os::unix::fs::symlink;

    let (_fixture, imported) = imported_manifest_fixture();
    let repo = TempDir::new("output-target-symlink-repo");
    let outside = TempDir::new("output-target-symlink-outside");
    let content_dir = repo.path().join("artifacts/content");
    fs::create_dir_all(&content_dir).unwrap();
    let destination = content_dir.join("x.json");
    let temp_path = temp_collision_path(&destination);
    let sentinel = outside.path().join("target-sentinel.txt");
    let sentinel_bytes = b"final target sentinel unchanged";
    fs::write(&sentinel, sentinel_bytes).unwrap();
    symlink(&sentinel, &destination).unwrap();

    let error = write_canonical_output(repo.path(), "artifacts/content/x.json", &imported)
        .expect_err("final target symlink must be rejected");
    assert_code(&error, "OUTPUT_OUTSIDE_ARTIFACTS");
    assert_eq!(fs::read(&sentinel).unwrap(), sentinel_bytes);
    assert!(
        fs::symlink_metadata(&destination)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    // The exclusively created temp file was cleaned up safely; the planted
    // final symlink and outside sentinel are untouched.
    assert!(!temp_path.exists());
    assert!(fs::symlink_metadata(&temp_path).is_err());
}

#[test]
fn output_valid_exclusive_temp_and_atomic_rename_overwrites_regular_file() {
    let (_fixture, imported) = imported_manifest_fixture();
    let repo = TempDir::new("output-valid-repo");
    let expected = imported.to_canonical_json_line().unwrap();
    let first = write_canonical_output(repo.path(), "artifacts/content/x.json", &imported).unwrap();
    assert_eq!(fs::read_to_string(&first).unwrap(), expected);
    let temp_path = temp_collision_path(&first);
    assert!(fs::symlink_metadata(&temp_path).is_err());
    assert_eq!(
        fs::read_dir(first.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>(),
        vec![std::ffi::OsString::from("x.json")]
    );

    // A normal rerun overwrites the validated regular file through the same
    // exclusive temp + atomic rename path and leaves no temp behind.
    let second =
        write_canonical_output(repo.path(), "artifacts/content/x.json", &imported).unwrap();
    assert_eq!(second, first);
    assert_eq!(fs::read_to_string(&second).unwrap(), expected);
    assert!(fs::symlink_metadata(&temp_path).is_err());
}

#[test]
fn cli_help_rejects_unsupported_modes_and_runs_with_explicit_roots() {
    let help = parse_cli_args(["--help"]).unwrap();
    assert!(help.help);
    let repo = TempDir::new("cli-repo");
    let outcome = run_native_cli(&["--help".to_owned()], repo.path(), None, None).unwrap();
    match outcome {
        CliOutcome::Help(text) => {
            assert_eq!(text, CLI_USAGE);
            assert!(text.contains("--out artifacts"));
            assert!(text.contains("--reference-root"));
        }
        other => panic!("unexpected outcome {other:?}"),
    }
    let bad_args: [&[&str]; 3] = [&["--gui"], &["--unknown-flag"], &["--help", "--bogus"]];
    for bad in bad_args {
        let args: Vec<String> = bad.iter().map(|value| value.to_string()).collect();
        let error = parse_cli_args(&args).unwrap_err();
        assert!(error.contains("unknown argument"), "{bad:?}: {error}");
    }
    let failure = run_native_cli(&["--gui".to_owned()], repo.path(), None, None).unwrap_err();
    assert_eq!(failure.code, "ERROR");
    assert!(failure.message.contains("unknown argument"));
    let failure = run_native_cli(&[], repo.path(), None, None).unwrap_err();
    assert!(failure.message.contains("--input"));
    let failure = run_native_cli(&["--input".to_owned()], repo.path(), None, None).unwrap_err();
    assert!(failure.message.contains("--input"));
    assert_eq!(failure.code, "ERROR");
    let failure = run_native_cli(
        &["--input".to_owned(), "input.json".to_owned()],
        repo.path(),
        None,
        None,
    )
    .unwrap_err();
    assert!(failure.message.contains("--out"));
    assert_eq!(failure.code, "ERROR");
    let failure = parse_cli_args(["--input", "a", "--input", "b"]).unwrap_err();
    assert!(failure.contains("more than once"));

    let fixture = ReferenceFixture::new();
    let input_dir = TempDir::new("cli-input");
    let input_path = input_dir.path().join("input.json");
    fs::write(&input_path, fixture.standard_input()).unwrap();
    let env_root = fixture.root.path().to_string_lossy().to_string();
    let written = run_native_cli(
        &[
            "--input".to_owned(),
            input_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/cli/content.json".to_owned(),
        ],
        repo.path(),
        Some(&env_root),
        None,
    )
    .unwrap();
    let CliOutcome::Written {
        out_path, summary, ..
    } = written
    else {
        panic!("expected written outcome");
    };
    assert!(out_path.starts_with(fs::canonicalize(repo.path()).unwrap().join("artifacts")));
    assert_eq!(summary.split_whitespace().next(), Some("records=4"));
    let content = fs::read_to_string(&out_path).unwrap();
    assert!(content.ends_with('\n'));
    assert!(ContentManifest::parse_json(&content).is_ok());

    // Output validation happens before reading a missing input path.
    let failure = run_native_cli(
        &[
            "--input".to_owned(),
            "does-not-exist.json".to_owned(),
            "--out".to_owned(),
            "fixtures/out.json".to_owned(),
        ],
        repo.path(),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(failure.code, "OUTPUT_OUTSIDE_ARTIFACTS");

    // Explicit empty root stays missing even if an env root was provided;
    // explicit flags take precedence over the environment option.
    let failure = run_native_cli(
        &[
            "--input".to_owned(),
            input_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/cli/empty-root.json".to_owned(),
            "--reference-root".to_owned(),
            String::new(),
        ],
        repo.path(),
        Some(&env_root),
        None,
    )
    .unwrap_err();
    assert_eq!(failure.code, "REFERENCE_ROOT_MISSING");
    assert!(!repo.path().join("artifacts/cli/empty-root.json").exists());

    // Bad explicit roots fail explicitly and write nothing.
    let failure = run_native_cli(
        &[
            "--input".to_owned(),
            input_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/cli/bad-root.json".to_owned(),
            "--reference-root".to_owned(),
            repo.path()
                .join("missing-root")
                .to_string_lossy()
                .to_string(),
        ],
        repo.path(),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(failure.code, "ROOT_NOT_FOUND");
    assert!(!repo.path().join("artifacts/cli/bad-root.json").exists());
}

#[test]
fn cli_requires_build_match_for_stale_stock_and_writes_no_output() {
    let repo = TempDir::new("cli-stale-repo");
    let stock_root = TempDir::new("cli-stale-stock");
    let input_dir = TempDir::new("cli-stale-input");
    let stamp = serde_json::to_vec(&json!({"app": "2026.1217.1"})).unwrap();
    write_under(stock_root.path(), "desktop-stamp.json", &stamp);
    let input = make_stock_input(&stamp, false);
    let input_path = input_dir.path().join("probe.json");
    fs::write(&input_path, input).unwrap();
    let out = repo.path().join("artifacts/probe.json");
    let failure = run_native_cli(
        &[
            "--input".to_owned(),
            input_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/probe.json".to_owned(),
            "--stock-root".to_owned(),
            stock_root.path().to_string_lossy().to_string(),
            "--require-build-match".to_owned(),
        ],
        repo.path(),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(failure.code, "BUILD_MISMATCH");
    assert!(!out.exists());

    // Without the requirement the read-only source report writes exactly one
    // output under artifacts and does not copy machine-local stamp fields.
    let written = run_native_cli(
        &[
            "--input".to_owned(),
            input_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/probe.json".to_owned(),
            "--stock-root".to_owned(),
            stock_root.path().to_string_lossy().to_string(),
        ],
        repo.path(),
        None,
        None,
    )
    .unwrap();
    assert!(matches!(written, CliOutcome::Written { .. }));
    let content = fs::read_to_string(&out).unwrap();
    assert!(content.contains("d2rust.source-report/1"));
    assert!(content.contains("\"any_build_mismatch\":true"));
    assert!(!content.contains("installDir"));
}

#[test]
fn input_schema_policy_and_source_map_violations_fail_explicitly() {
    let fixture = ReferenceFixture::new();
    let root = fixture.root.path();
    let good = fixture.standard_input();
    let value = parse_strict_json(&good).unwrap();

    // Duplicate JSON keys are rejected by the strict text entry point.
    let duplicated = good.replacen(
        "\"mode\":\"normalize\"",
        "\"mode\":\"normalize\",\"mode\":\"normalize\"",
        1,
    );
    let error = parse_content_input(&duplicated).unwrap_err();
    assert_code(&error, "DUPLICATE");

    // Unexpected objects/fields are rejected, not silently ignored.
    let mut extra_top = value.clone();
    extra_top["extra"] = json!(true);
    let error = parse_content_input(&extra_top.to_string()).unwrap_err();
    assert_code(&error, "UNKNOWN_FIELD");
    let mut extra_record = value.clone();
    extra_record["records"][0]["unexpected"] = json!({"nested": 1});
    let error = parse_content_input(&extra_record.to_string()).unwrap_err();
    assert_code(&error, "UNKNOWN_FIELD");
    let mut extra_args = value.clone();
    extra_args["records"][0]["args"]["extra"] = json!(1);
    let error = parse_content_input(&extra_args.to_string()).unwrap_err();
    assert_code(&error, "UNKNOWN_FIELD");
    let mut extra_source = value.clone();
    extra_source["sources"][0]["extra"] = json!(1);
    let error = parse_content_input(&extra_source.to_string()).unwrap_err();
    assert_code(&error, "UNKNOWN_FIELD");

    // Forbidden media/legacy/machine-path metadata in input strings.
    for (path, expected) in [
        (
            "/description",
            "Synthetic input from /Users/example/private/content",
        ),
        ("/description", "audio/soundtrack.m4a"),
        ("/description", "data:image/png;base64,AAAA"),
    ] {
        let mut bad = value.clone();
        bad["description"] = json!(expected);
        let error = parse_content_input(&bad.to_string()).unwrap_err();
        let code = error.code();
        assert!(
            [
                "MACHINE_SPECIFIC_PATH",
                "MEDIA_METADATA_REJECTED",
                "EMBEDDED_MEDIA_REJECTED"
            ]
            .contains(&code),
            "{path}: {error:?}"
        );
    }
    let mut legacy = value.clone();
    legacy["sources"][0]["world_hash"] = json!("deadbeef");
    let error = parse_content_input(&legacy.to_string()).unwrap_err();
    assert_code(&error, "LEGACY_WORLD_HASH_FORBIDDEN");

    // Source-map violations.
    let mut duplicate_source = value.clone();
    let first_source = duplicate_source["sources"][0].clone();
    duplicate_source["sources"]
        .as_array_mut()
        .unwrap()
        .push(first_source);
    let error = parse_content_input(&duplicate_source.to_string()).unwrap_err();
    assert_code(&error, "DUPLICATE");
    let mut duplicate_record = value.clone();
    duplicate_record["records"][3]["id"] = json!("run.first_hand");
    let error = parse_content_input(&duplicate_record.to_string()).unwrap_err();
    assert_code(&error, "DUPLICATE");
    let mut missing_source = value.clone();
    missing_source["records"][0]["sources"] = json!(["wiki.missing"]);
    let error = parse_content_input(&missing_source.to_string()).unwrap_err();
    assert_code(&error, "RECORD_SOURCE_MISSING");
    let mut wrong_count = value.clone();
    wrong_count["records"][0]["sources"] = json!(["wiki.attributes", "wiki.a-run"]);
    let error = parse_content_input(&wrong_count.to_string()).unwrap_err();
    assert_code(&error, "RECORD_SOURCES_INVALID");
    let mut unused = value.clone();
    unused["records"].as_array_mut().unwrap().truncate(2);
    let error = parse_content_input(&unused.to_string()).unwrap_err();
    assert_code(&error, "SOURCE_UNUSED");
    let mut wrong_kind = value.clone();
    wrong_kind["sources"][0]["kind"] = json!("asset-bundle");
    let error = parse_content_input(&wrong_kind.to_string()).unwrap_err();
    assert_code(&error, "SOURCE_KIND_UNSUPPORTED");
    let mut type_mismatch = value.clone();
    type_mismatch["records"][0]["type"] = json!("run.first_hand");
    let error = parse_content_input(&type_mismatch.to_string()).unwrap_err();
    assert_code(&error, "RECORD_TYPE_MISMATCH");
    let mut bad_extractor = value.clone();
    bad_extractor["records"][0]["extractor"] = json!("wiki.unknown");
    let error = parse_content_input(&bad_extractor.to_string()).unwrap_err();
    assert_code(&error, "EXTRACTOR_UNSUPPORTED");
    let mut bad_class = value.clone();
    bad_class["records"][0]["id"] = json!("amazon.base_attributes");
    let error = parse_content_input(&bad_class.to_string()).unwrap_err();
    assert_code(&error, "CLASS_CONTEXT_INVALID");
    let mut bad_class_id = value.clone();
    bad_class_id["records"][0]["args"]["class_id"] = json!("*");
    let error = parse_content_input(&bad_class_id.to_string()).unwrap_err();
    assert_code(&error, "CLASS_CONTEXT_INVALID");

    // A valid spec from the fixture imports successfully; the same manifest
    // is never derived from an unexpected source map.
    let imported = import_content_text(
        &good,
        &make_provider(Some(root), None),
        ImportOptions::default(),
    )
    .unwrap();
    assert!(imported.content_manifest().is_some());
}

#[test]
fn optional_real_reference_integration_matches_accepted_hashes() {
    let Some(root) = std::env::var_os("D2S_REFERENCE_ROOT") else {
        eprintln!("D2S_REFERENCE_ROOT is not set; skipping real-reference integration test");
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

    let provider = NativeFsProvider::new(Some(&root_path), None).unwrap();
    let imported = import_content_text(
        BARBARIAN_INPUT,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .unwrap();
    let manifest = imported.content_manifest().unwrap();
    assert_eq!(manifest.content_hash().as_str(), EXPECTED_BARBARIAN_HASH);
    let canonical = imported.to_canonical_json_line().unwrap();
    assert_eq!(
        sha256_hex(canonical.as_bytes()),
        EXPECTED_BARBARIAN_CANONICAL_SHA256
    );
    assert!(!canonical.contains("/Users/"));
    assert!(!canonical.contains(&root_path.to_string_lossy().to_string()));
    let source_report = ContentManifest::parse_json(&canonical).unwrap();
    assert_eq!(source_report, *manifest);

    let provider = NativeFsProvider::new(Some(&root_path), None).unwrap();
    let imported = import_content_text(
        SORCERESS_INPUT,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .unwrap();
    let manifest = imported.content_manifest().unwrap();
    assert_eq!(manifest.content_hash().as_str(), EXPECTED_SORCERESS_HASH);
    let canonical = imported.to_canonical_json_line().unwrap();
    assert_eq!(
        sha256_hex(canonical.as_bytes()),
        EXPECTED_SORCERESS_CANONICAL_SHA256
    );
    let base = manifest.record("sorceress.base_attributes").unwrap();
    assert_eq!(
        base.data(),
        &d2s_content::RecordData::ClassBaseAttributes {
            class_id: d2s_content::ClassId::parse("sorceress").unwrap(),
            strength: 10,
            dexterity: 25,
            vitality: 10,
            energy: 35,
        }
    );
    assert_eq!(
        manifest.record("sorceress.starting_life").unwrap().data(),
        &d2s_content::RecordData::ClassStartingLife {
            class_id: d2s_content::ClassId::parse("sorceress").unwrap(),
            max_life: 80,
        }
    );

    // CLI wrapper with real explicit reference root writes only under a
    // temporary repository artifacts directory and matches directly.
    let repo = TempDir::new("real-cli-repo");
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/content/barbarian-fresh-start.input.json");
    let root_string = root.to_string_lossy().to_string();
    let outcome = run_native_cli(
        &[
            "--input".to_owned(),
            fixture_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/content/barbarian.json".to_owned(),
        ],
        repo.path(),
        Some(root_string.as_str()),
        None,
    )
    .unwrap();
    let CliOutcome::Written {
        out_path, summary, ..
    } = outcome
    else {
        panic!("expected written output");
    };
    assert!(summary.contains(EXPECTED_BARBARIAN_HASH));
    assert_eq!(
        sha256_hex(&fs::read_to_string(out_path).unwrap().into_bytes()),
        EXPECTED_BARBARIAN_CANONICAL_SHA256
    );
}

#[test]
fn malformed_import_errors_never_write_output_and_source_report_round_trips() {
    let fixture = ReferenceFixture::new();
    let repo = TempDir::new("error-repo");
    let input_dir = TempDir::new("error-input");
    let input_path = input_dir.path().join("bad.json");
    let mut bad_value = parse_strict_json(&fixture.standard_input()).unwrap();
    for source in bad_value["sources"].as_array_mut().unwrap() {
        if source["id"] == "wiki.attributes" {
            source["sha256"] = json!("0".repeat(64));
        }
    }
    fs::write(&input_path, bad_value.to_string()).unwrap();
    let env_root = fixture.root.path().to_string_lossy().to_string();
    let failure = run_native_cli(
        &[
            "--input".to_owned(),
            input_path.to_string_lossy().to_string(),
            "--out".to_owned(),
            "artifacts/bad.json".to_owned(),
        ],
        repo.path(),
        Some(env_root.as_str()),
        None,
    )
    .unwrap_err();
    assert_eq!(failure.code, "SOURCE_HASH_MISMATCH");
    assert!(!repo.path().join("artifacts/bad.json").exists());

    let report = SourceReport::assemble(
        d2s_content::ReferencePin::pinned(),
        vec![
            d2s_content::Source::new(
                d2s_content::SourceId::parse("wiki.attributes").unwrap(),
                SourceKind::WikiHtml,
                d2s_content::PortableRelativeUri::parse(
                    WIKI_ATTRIBUTES,
                    "source uri",
                    &[".html", ".htm"],
                )
                .unwrap(),
                d2s_content::Sha256Hex::parse(&sha256_hex(&fixture.attributes.bytes)).unwrap(),
                fixture.attributes.bytes.len() as u64,
                d2s_content::SourceBuild::from_game_build(REFERENCE_BUILD, REFERENCE_COMMIT)
                    .unwrap(),
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let text = report.to_canonical_json_line().unwrap();
    let parsed = SourceReport::parse_json(&text).unwrap();
    assert_eq!(parsed, report);
    assert!(matches!(
        ContentError::Unsupported {
            code: "X",
            detail: String::new()
        },
        ContentError::Unsupported { code: "X", .. }
    ));
}
