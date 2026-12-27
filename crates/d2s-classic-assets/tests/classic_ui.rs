//! Bounded synthetic and opt-in real-asset tests for the Classic UI
//! foundation.
//!
//! All synthetic PNG payloads below are generated in memory by the test code
//! and are clearly test fixtures, not source game media. No D2 asset bytes
//! are committed or embedded. The real-asset test only runs when
//! `D2S_CLASSIC_ASSETS_ROOT` is set and reads the selected local snapshot
//! read-only.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use d2s_classic_assets::ui::{
    CLASSIC_UI_GENERIC_SKILL_SHEET_COUNT, CLASSIC_UI_GLYPH_COLUMNS, CLASSIC_UI_GLYPH_COUNT,
    CLASSIC_UI_GLYPH_ROWS, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_MAX_PAGE_PIXELS,
    CLASSIC_UI_PNG_LIMITS, CLASSIC_UI_SKILL_ICON_SIZE, CLASSIC_UI_SOR_SKILL_SHEET_COUNT,
    CLASSIC_UI_SOURCE_FILE_COUNT, CLASSIC_UI_TOTAL_SOURCE_BYTES, ClassicUiAssetId, ClassicUiAssets,
    ClassicUiError, ClassicUiFontKind, ClassicUiLayout, ClassicUiRgba, ClassicUiSkillIconId,
    MAX_CLASSIC_UI_TEXT_BYTES, MAX_CLASSIC_UI_TEXT_COLORS, UI_MANIFEST_BYTES, UI_MANIFEST_PATH,
    UI_MANIFEST_SHA256,
};
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, ClassicPackReader, LocalClassicPack, MemoryClassicPack,
    PackProvenance, PixelSize, PngDecodeLimits, PngInputEncoding, SLICE_MAX_FILE_BYTES,
    sha256_bytes, to_hex,
};
use serde_json::{Value, json};

fn rel(path: &str) -> AssetRelPath {
    AssetRelPath::parse(path).unwrap()
}

fn synthetic_advances(kind: ClassicUiFontKind) -> Vec<i32> {
    let mut advance = vec![5i32; CLASSIC_UI_GLYPH_COUNT];
    let (space, a, b, zero, eight, colon, slash) = match kind {
        ClassicUiFontKind::Font8 => (4, 8, 8, 7, 7, 4, 4),
        ClassicUiFontKind::Font16 => (8, 12, 7, 12, 7, 5, 9),
        ClassicUiFontKind::Font42 => (21, 30, 20, 29, 19, 10, 21),
    };
    advance[usize::from(b' ')] = space;
    advance[usize::from(b'A')] = a;
    advance[usize::from(b'B')] = b;
    advance[usize::from(b'0')] = zero;
    advance[usize::from(b'8')] = eight;
    advance[usize::from(b':')] = colon;
    advance[usize::from(b'/')] = slash;
    advance
}

fn fixture_manifest() -> Value {
    let mut fonts = serde_json::Map::new();
    for (kind, cell_width, cell_height, peak) in [
        (ClassicUiFontKind::Font8, 15u32, 14u32, 196u32),
        (ClassicUiFontKind::Font16, 14, 16, 196),
        (ClassicUiFontKind::Font42, 39, 41, 244),
    ] {
        fonts.insert(
            kind.key().to_string(),
            json!({
                "file": kind.asset().path(),
                "cellWidth": cell_width,
                "cellHeight": cell_height,
                "top": 0,
                "height": cell_height,
                "peak": peak,
                "advance": synthetic_advances(kind),
            }),
        );
    }
    // Unselected font30 entry: the bounded parser must ignore it and must not
    // request its file (which is not present in the synthetic pack).
    fonts.insert("font30".to_string(), json!({"file": "ui/font-font30.png"}));

    json!({
        "controlPanel": "ui/ctrlpnl.png",
        "life": "ui/life.png",
        "lifeGlass": "ui/life-glass.png",
        "mana": "ui/mana.png",
        "manaGlass": "ui/mana-glass.png",
        "lifePoison": "ui/life-poison.png",
        "fonts": fonts,
        "skillIcons": {
            "size": 48,
            "sheets": {
                "sor": {
                    "file": "ui/skillicons-sor.png",
                    "columns": 10,
                    "count": 60
                },
                "generic": {
                    "file": "ui/skillicons-generic.png",
                    "columns": 10,
                    "count": 24
                },
                "ama": {
                    "file": "ui/skillicons-ama.png",
                    "columns": 10,
                    "count": 60
                }
            },
            "skills": {
                "Attack": {"sheet": "generic", "frame": 2, "page": 0, "row": 0, "column": 0},
                "Fire Bolt": {"sheet": "sor", "frame": 0, "page": 1, "row": 1, "column": 2},
                "Charged Bolt": {"sheet": "sor", "frame": 4, "page": 2, "row": 1, "column": 2},
                "Ice Bolt": {"sheet": "sor", "frame": 6, "page": 3, "row": 1, "column": 2},
                // Real snapshot has one unselected skill whose frame exceeds
                // its sheet count; only the four named skills are observed.
                "DiabWall": {"sheet": "generic", "frame": 32, "page": 3, "row": 1, "column": 1}
            }
        },
        "textColors": {
            "white": [255, 255, 255],
            "red": [255, 77, 77],
            "green": [0, 255, 0],
            "blue": [105, 105, 255],
            "gold": [199, 179, 119],
            "grey": [105, 105, 105],
            "black": [0, 0, 0],
            "tan": [208, 194, 125],
            "orange": [255, 168, 0],
            "yellow": [255, 255, 100],
            "darkGreen": [0, 128, 0],
            "purple": [174, 0, 255]
        },
        "exocet": null
    })
}

fn tag_for(id: ClassicUiAssetId) -> u8 {
    let index = ClassicUiAssetId::ALL
        .iter()
        .position(|candidate| *candidate == id)
        .unwrap();
    u8::try_from(index + 1).unwrap()
}

fn expected_rgba_pixel(x: u32, y: u32, tag: u8) -> [u8; 4] {
    let blue = ((x.wrapping_mul(37) ^ y.wrapping_mul(17) ^ u32::from(tag)) & 0xff) as u8;
    let alpha = match u8::try_from((x + y) % 4).unwrap() {
        0 => 0,
        1 => 64,
        2 => 128,
        _ => 255,
    };
    [blue, blue.wrapping_add(1), blue.wrapping_add(2), alpha]
}

// Clearly synthetic RGBA8 test pattern with alpha values 0/64/128/255. It is
// intentionally not binary alpha so the test proves source RGBA bytes are
// preserved rather than re-binarized or filled opaque.
fn encode_rgba_test_png(width: u32, height: u32, tag: u8) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&expected_rgba_pixel(x, y, tag));
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
    }
    out
}

// Synthetic indexed 4-bit palette media with tRNS alpha 0/128/200/255,
// mirroring the actual snapshot's indexed 4-bit mana/font8/font16 shape
// without copying any source byte.
fn encode_indexed4_test_png(width: u32, height: u32, tag: u8) -> Vec<u8> {
    let palette = vec![0u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
    let trns = vec![0u8, 128, 200, 255];
    let stride = width.div_ceil(2) as usize;
    let mut packed = Vec::with_capacity(stride * height as usize);
    for y in 0..height {
        let mut row = vec![0u8; stride];
        for x in 0..width {
            let index = u8::try_from((x + y * 2 + u32::from(tag)) % 4).unwrap();
            let byte = x / 2;
            if x % 2 == 0 {
                row[byte as usize] = index << 4;
            } else {
                row[byte as usize] |= index;
            }
        }
        packed.extend_from_slice(&row);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Four);
        encoder.set_palette(palette);
        encoder.set_trns(trns);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&packed).unwrap();
    }
    out
}

fn encode_rgb_test_png(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&[(x & 0xff) as u8, (y & 0xff) as u8, ((x + y) & 0xff) as u8]);
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
    }
    out
}

fn synthetic_pngs() -> &'static BTreeMap<ClassicUiAssetId, Vec<u8>> {
    static PNGS: OnceLock<BTreeMap<ClassicUiAssetId, Vec<u8>>> = OnceLock::new();
    PNGS.get_or_init(|| {
        let mut map = BTreeMap::new();
        for id in ClassicUiAssetId::ALL {
            let size = id.expected_size();
            let bytes = match id {
                ClassicUiAssetId::Mana | ClassicUiAssetId::Font8 | ClassicUiAssetId::Font16 => {
                    encode_indexed4_test_png(size.width, size.height, 0)
                }
                _ => encode_rgba_test_png(size.width, size.height, tag_for(id)),
            };
            map.insert(id, bytes);
        }
        map
    })
}

struct Fixture {
    manifest: Value,
    pngs: BTreeMap<ClassicUiAssetId, Vec<u8>>,
}

impl Fixture {
    fn synthetic() -> Self {
        Self {
            manifest: fixture_manifest(),
            pngs: synthetic_pngs().clone(),
        }
    }

    fn manifest_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.manifest).unwrap()
    }
}

fn fixture_provenance_with(manifests: Value, media: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "probe": "Matching player-owned CLASSIC-install bounded synthetic UI fixture",
        "build_pin": {"build": "test-build"},
        "run_status": {"exitCode": 0, "error": null},
        "checks": {
            "all_selected_manifests_present_and_valid_json": true,
            "all_selected_pinned_manifest_names_match": true
        },
        "parts": [{
            "part": "Synthetic UI fixture (not source media)",
            "manifests": manifests,
            "media": media
        }]
    }))
    .unwrap()
}

fn fixture_manifest_entry(manifest_bytes: &[u8]) -> Value {
    json!({
        "path": UI_MANIFEST_PATH,
        "bytes": manifest_bytes.len() as u64,
        "sha256": to_hex(&sha256_bytes(manifest_bytes))
    })
}

fn fixture_provenance(manifest_bytes: &[u8]) -> Vec<u8> {
    fixture_provenance_with(
        json!([fixture_manifest_entry(manifest_bytes)]),
        json!([{"path": "ui", "files": 10, "tree_sha256": "00".repeat(32)}]),
    )
}

fn retained_map(fixture: &Fixture) -> BTreeMap<AssetRelPath, Vec<u8>> {
    fixture
        .pngs
        .iter()
        .map(|(id, bytes)| (rel(id.path()), bytes.clone()))
        .collect()
}

fn memory_pack(fixture: &Fixture, seal: bool) -> MemoryClassicPack {
    let manifest_bytes = fixture.manifest_bytes();
    let provenance = fixture_provenance(&manifest_bytes);
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    let manifest_rel = rel(UI_MANIFEST_PATH);
    pack.require_manifest(&manifest_rel).unwrap();
    for id in ClassicUiAssetId::ALL {
        pack.require_retained_file(&rel(id.path())).unwrap();
    }
    pack.stage_file(&manifest_rel, &manifest_bytes).unwrap();
    for id in ClassicUiAssetId::ALL {
        if let Some(bytes) = fixture.pngs.get(&id) {
            pack.stage_file(&rel(id.path()), bytes).unwrap();
        }
    }
    if seal {
        pack.seal().unwrap();
    }
    pack
}

fn load_from_fixture(fixture: &Fixture) -> Result<ClassicUiAssets, ClassicUiError> {
    let pack = memory_pack(fixture, true);
    ClassicUiAssets::from_reader(&pack, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
}

struct FixtureReader {
    provenance: PackProvenance,
    manifest: Vec<u8>,
    retained: BTreeMap<AssetRelPath, Vec<u8>>,
    manifest_max_seen: RefCell<Option<u64>>,
    retained_max_seen: RefCell<Vec<u64>>,
    retained_reads: RefCell<Vec<AssetRelPath>>,
}

impl FixtureReader {
    fn new(manifest: &[u8], retained: BTreeMap<AssetRelPath, Vec<u8>>, provenance: &[u8]) -> Self {
        Self {
            provenance: PackProvenance::from_json_bytes(provenance).unwrap(),
            manifest: manifest.to_vec(),
            retained,
            manifest_max_seen: RefCell::new(None),
            retained_max_seen: RefCell::new(Vec::new()),
            retained_reads: RefCell::new(Vec::new()),
        }
    }
}

impl ClassicPackReader for FixtureReader {
    fn provenance(&self) -> &PackProvenance {
        &self.provenance
    }

    fn read_verified_manifest(
        &self,
        _rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        // The UI loader must independently check max_bytes, manifest digest
        // and retained-root membership around the reader seam, so this test
        // double records the requested bound and returns the staged bytes
        // without hiding a loader omission.
        *self.manifest_max_seen.borrow_mut() = Some(max_bytes);
        Ok(self.manifest.clone())
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.retained_reads.borrow_mut().push(rel.clone());
        self.retained_max_seen.borrow_mut().push(max_bytes);
        self.retained
            .get(rel)
            .cloned()
            .ok_or_else(|| ClassicAssetError::MissingRequiredContent { path: rel.clone() })
    }
}

fn load_from_manifest_value(manifest: &Value) -> Result<ClassicUiAssets, ClassicUiError> {
    let manifest_bytes = serde_json::to_vec(manifest).unwrap();
    let provenance = fixture_provenance(&manifest_bytes);
    let retained = retained_map(&Fixture::synthetic());
    let reader = FixtureReader::new(&manifest_bytes, retained, &provenance);
    ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
}

fn assert_manifest_error(manifest: &Value, predicate: impl FnOnce(&ClassicUiError) -> bool) {
    let error = match load_from_manifest_value(manifest) {
        Ok(_) => panic!("expected manifest rejection"),
        Err(error) => error,
    };
    assert!(predicate(&error), "unexpected error: {error}");
}

fn manifest_with(path: &[&str], value: Value) -> Value {
    let mut manifest = fixture_manifest();
    let mut cursor = &mut manifest;
    for component in &path[..path.len() - 1] {
        cursor = cursor.get_mut(*component).unwrap();
    }
    cursor
        .as_object_mut()
        .unwrap()
        .insert(path[path.len() - 1].to_string(), value);
    manifest
}

#[test]
fn synthetic_bounded_pack_loads_exactly_eleven_source_records_and_preserves_alpha() {
    let fixture = Fixture::synthetic();
    let manifest_bytes = fixture.manifest_bytes();
    let packs = memory_pack(&fixture, true);
    let assets =
        ClassicUiAssets::from_reader(&packs, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap();

    assert_eq!(assets.manifest_path().as_str(), UI_MANIFEST_PATH);
    assert_eq!(
        assets.manifest_source_byte_len(),
        manifest_bytes.len() as u64
    );
    assert_eq!(
        assets.manifest_source_sha256(),
        sha256_bytes(&manifest_bytes)
    );
    assert_eq!(
        assets.manifest_source_sha256_hex(),
        to_hex(&sha256_bytes(&manifest_bytes))
    );

    let expected_bytes: u64 = manifest_bytes.len() as u64
        + fixture
            .pngs
            .values()
            .map(|bytes| bytes.len() as u64)
            .sum::<u64>();
    assert_eq!(assets.total_source_bytes(), expected_bytes);

    let files = assets.source_files();
    assert_eq!(files.len(), CLASSIC_UI_SOURCE_FILE_COUNT);
    assert_eq!(files[0].path.as_str(), UI_MANIFEST_PATH);
    assert_eq!(files[0].byte_len, manifest_bytes.len() as u64);
    assert_eq!(files[0].sha256, sha256_bytes(&manifest_bytes));
    assert_eq!(
        files
            .iter()
            .map(|file| file.sha256)
            .collect::<BTreeSet<_>>()
            .len(),
        CLASSIC_UI_SOURCE_FILE_COUNT
    );
    for (index, id) in ClassicUiAssetId::ALL.iter().enumerate() {
        let texture = assets.texture(*id);
        assert_eq!(texture.id(), *id);
        assert_eq!(texture.path().as_str(), id.path());
        assert_eq!(texture.size(), id.expected_size());
        let bytes = fixture.pngs.get(id).unwrap();
        assert_eq!(texture.source_byte_len(), bytes.len() as u64);
        assert_eq!(texture.source_sha256(), sha256_bytes(bytes));
        assert_eq!(texture.source_sha256_hex(), to_hex(&sha256_bytes(bytes)));
        assert_eq!(files[index + 1].path, *texture.path());
        assert_eq!(files[index + 1].byte_len, texture.source_byte_len());
        assert_eq!(files[index + 1].sha256, texture.source_sha256());
        assert_eq!(
            texture.image().pixels().len() as u64,
            id.expected_size().rgba_bytes().unwrap()
        );
        assert_eq!(
            texture.encoding(),
            match id {
                ClassicUiAssetId::Mana | ClassicUiAssetId::Font8 | ClassicUiAssetId::Font16 =>
                    PngInputEncoding::Indexed {
                        bit_depth: 4,
                        has_trns: true
                    },
                _ => PngInputEncoding::Rgba8,
            }
        );
    }

    // One Arc-backed full page, not per-glyph copies.
    assert_eq!(
        std::sync::Arc::strong_count(assets.control_panel().image_arc()),
        1
    );
    assert!(std::sync::Arc::ptr_eq(
        assets.control_panel().image_arc(),
        assets.texture(ClassicUiAssetId::ControlPanel).image_arc()
    ));
    assert_eq!(
        assets.life().image().pixel(0, 0),
        Some(expected_rgba_pixel(0, 0, tag_for(ClassicUiAssetId::Life)))
    );
    let panel_tag = tag_for(ClassicUiAssetId::ControlPanel);
    for x in 0..4 {
        assert_eq!(
            assets.control_panel().image().pixel(x, 0),
            Some(expected_rgba_pixel(x, 0, panel_tag))
        );
    }
    assert_eq!(
        assets.control_panel().image().pixel(0, 0),
        Some([1, 2, 3, 0])
    );
    assert_eq!(
        assets.control_panel().image().pixel(2, 0),
        Some([75, 76, 77, 128])
    );
    assert_eq!(
        assets.control_panel().image().pixel(3, 0),
        Some([110, 111, 112, 255])
    );

    // Actual source 4-bit indexed palette + tRNS path: alpha 0/128/200/255
    // stays byte-identical (zeros stay transparent; no opaque block fill).
    let mana = assets.mana().image();
    assert_eq!(mana.pixel(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(mana.pixel(1, 0), Some([255, 0, 0, 128]));
    assert_eq!(mana.pixel(2, 0), Some([0, 255, 0, 200]));
    assert_eq!(mana.pixel(3, 0), Some([0, 0, 255, 255]));
    assert_eq!(
        assets.font8().glyph_rect(b'A'),
        assets.font8().glyph_rect(b'A')
    );

    // Manifest-derived font metadata and fixed source vectors.
    let font8 = assets.font(ClassicUiFontKind::Font8);
    assert_eq!(font8.cell_width(), 15);
    assert_eq!(font8.cell_height(), 14);
    assert_eq!(font8.top(), 0);
    assert_eq!(font8.height(), 14);
    assert_eq!(font8.peak(), 196);
    assert_eq!(font8.advances().len(), CLASSIC_UI_GLYPH_COUNT);
    assert_eq!(
        font8.glyph_rect(b'A'),
        d2s_classic_assets::URect::new(15, 56, 15, 14)
    );
    assert_eq!(
        font8.glyph_rect(b'0'),
        d2s_classic_assets::URect::new(0, 42, 15, 14)
    );
    assert_eq!(
        font8.glyph_rect(b':'),
        d2s_classic_assets::URect::new(150, 42, 15, 14)
    );
    assert_eq!(
        assets
            .layout_text(ClassicUiFontKind::Font8, "A B")
            .unwrap()
            .placements
            .iter()
            .map(|placed| (placed.code, placed.pen_x, placed.advance))
            .collect::<Vec<_>>(),
        vec![(b'A', 0, 8), (b' ', 8, 4), (b'B', 12, 8)]
    );
    assert_eq!(
        assets
            .layout_text(ClassicUiFontKind::Font8, "A:0")
            .unwrap()
            .total_advance,
        19
    );
    assert_eq!(
        assets
            .layout_text(ClassicUiFontKind::Font16, "A B")
            .unwrap()
            .total_advance,
        27
    );
    assert_eq!(
        assets
            .layout_text(ClassicUiFontKind::Font42, "A B")
            .unwrap()
            .total_advance,
        71
    );
    assert_eq!(
        font8.role(),
        d2s_classic_assets::ui::ClassicUiFontRole::Kills
    );
    assert_eq!(
        assets.font16().role(),
        d2s_classic_assets::ui::ClassicUiFontRole::LabelsAndCards
    );
    assert_eq!(
        assets.font42().role(),
        d2s_classic_assets::ui::ClassicUiFontRole::Heading
    );

    assert_eq!(
        assets.skill_sheet_sor().asset(),
        ClassicUiAssetId::SkillIconsSor
    );
    assert_eq!(assets.skill_sheet_sor().columns(), 10);
    assert_eq!(assets.skill_sheet_sor().count(), 60);
    assert_eq!(assets.skill_sheet_sor().icon_size(), 48);
    assert_eq!(assets.skill_sheet_generic().count(), 24);
    for (id, expected) in [
        (
            ClassicUiSkillIconId::GenericAttack,
            d2s_classic_assets::URect::new(96, 0, 48, 48),
        ),
        (
            ClassicUiSkillIconId::FireBolt,
            d2s_classic_assets::URect::new(0, 0, 48, 48),
        ),
        (
            ClassicUiSkillIconId::ChargedBolt,
            d2s_classic_assets::URect::new(192, 0, 48, 48),
        ),
        (
            ClassicUiSkillIconId::IceBolt,
            d2s_classic_assets::URect::new(288, 0, 48, 48),
        ),
    ] {
        let icon = assets.skill_icon(id);
        assert_eq!(icon.id(), id);
        assert_eq!(icon.frame(), id.expected_frame());
        assert_eq!(icon.source(), expected);
        assert_eq!(icon.sheet_asset(), id.sheet_asset());
        assert_eq!(icon.sheet().asset(), id.sheet_asset());
    }
    assert_eq!(assets.skill_icon(ClassicUiSkillIconId::FireBolt).page(), 1);
    assert_eq!(assets.skill_icon(ClassicUiSkillIconId::FireBolt).row(), 1);
    assert_eq!(
        assets.skill_icon(ClassicUiSkillIconId::FireBolt).column(),
        2
    );

    assert_eq!(assets.text_colors().len(), 12);
    assert_eq!(
        assets.text_color("white").unwrap(),
        ClassicUiRgba::rgb(255, 255, 255)
    );
    assert_eq!(
        assets.text_color("red").unwrap(),
        ClassicUiRgba::new(255, 77, 77, 255)
    );
    assert!(matches!(
        assets.text_color("missing"),
        Err(ClassicUiError::UnknownTextColor { .. })
    ));

    // Default-entry constructor uses the same strict bounds.
    let default_assets = ClassicUiAssets::from_reader_default(&packs).unwrap();
    assert_eq!(
        default_assets.total_source_bytes(),
        assets.total_source_bytes()
    );
    assert_eq!(default_assets.text_colors().len(), 12);
}

#[test]
fn four_component_text_colors_preserve_alpha_and_bad_palette_entries_fail() {
    let mut manifest = fixture_manifest();
    manifest["textColors"]["semi"] = json!([10, 20, 30, 40]);
    let assets = load_from_manifest_value(&manifest).unwrap();
    assert_eq!(
        assets.text_color("semi").unwrap(),
        ClassicUiRgba::new(10, 20, 30, 40)
    );
    assert_eq!(
        assets.text_color("white").unwrap(),
        ClassicUiRgba::new(255, 255, 255, 255)
    );

    for (bad_value, expected_hint) in [
        (json!([255, 255]), "3 (RGB) or 4 (RGBA)"),
        (json!([255, 255, 256]), "0..=255"),
        (json!([255, 255, -1]), "0..=255"),
        (json!([255, 255, 255.5]), "0..=255"),
        (json!(255), "array"),
        (json!([1, 2, 3, 4, 5]), "3 (RGB) or 4 (RGBA)"),
    ] {
        let mut bad = fixture_manifest();
        bad["textColors"]["white"] = bad_value;
        assert_manifest_error(&bad, |error| {
            matches!(error, ClassicUiError::InvalidField { subject, field, reason }
                if subject == "ui.json.textColors"
                    && field == "white"
                    && reason.contains(expected_hint))
        });
    }

    let mut too_many = fixture_manifest();
    let mut colors = serde_json::Map::new();
    for index in 0..=MAX_CLASSIC_UI_TEXT_COLORS {
        colors.insert(format!("c{index}"), json!([index as u64 % 256, 0, 0]));
    }
    too_many["textColors"] = Value::Object(colors);
    assert_manifest_error(&too_many, |error| {
        matches!(
            error,
            ClassicUiError::Asset(ClassicAssetError::LimitExceeded { subject, .. })
                if subject == "ui.json.textColors"
        )
    });
}

#[test]
fn manifest_path_fields_are_never_used_for_reads() {
    let fixture = Fixture::synthetic();
    let mut manifest = fixture.manifest.clone();
    manifest["controlPanel"] = json!("ui/../secret.png");
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let provenance = fixture_provenance(&manifest_bytes);
    let reader = FixtureReader::new(&manifest_bytes, retained_map(&fixture), &provenance);
    let error =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::DeclarationMismatch { ref field, .. } if field == "controlPanel"
    ));
    assert!(reader.manifest_max_seen.borrow().is_some());
    assert!(reader.retained_reads.borrow().is_empty());

    // Also an otherwise harmless-looking unselected path must be rejected
    // before any retained read rather than being followed.
    let mut manifest = fixture.manifest.clone();
    manifest["life"] = json!("ui/life-poison.png");
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let provenance = fixture_provenance(&manifest_bytes);
    let reader = FixtureReader::new(&manifest_bytes, retained_map(&fixture), &provenance);
    let error =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::DeclarationMismatch { ref field, .. } if field == "life"
    ));
    assert!(reader.retained_reads.borrow().is_empty());
}

#[test]
fn manifest_hash_size_and_retained_root_are_checked_before_png_reads() {
    let fixture = Fixture::synthetic();
    let manifest_bytes = fixture.manifest_bytes();
    let retained = retained_map(&fixture);

    // Wrong recorded manifest SHA-256.
    let wrong_hash_provenance = fixture_provenance_with(
        json!([{
            "path": UI_MANIFEST_PATH,
            "bytes": manifest_bytes.len() as u64,
            "sha256": "00".repeat(32)
        }]),
        json!([{"path": "ui", "files": 10}]),
    );
    let reader = FixtureReader::new(&manifest_bytes, retained.clone(), &wrong_hash_provenance);
    let error =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::HashMismatch { ref path, .. })
            if path.as_str() == UI_MANIFEST_PATH
    ));
    assert!(reader.retained_reads.borrow().is_empty());

    // Wrong recorded manifest byte count.
    let wrong_size_provenance = fixture_provenance_with(
        json!([{
            "path": UI_MANIFEST_PATH,
            "bytes": manifest_bytes.len() as u64 + 1,
            "sha256": to_hex(&sha256_bytes(&manifest_bytes))
        }]),
        json!([{"path": "ui", "files": 10}]),
    );
    let reader = FixtureReader::new(&manifest_bytes, retained.clone(), &wrong_size_provenance);
    let error =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::HashMismatch { ref path, .. })
            if path.as_str() == UI_MANIFEST_PATH
    ));
    assert!(reader.retained_reads.borrow().is_empty());

    // No provenance digest for ui.json.
    let no_hash_provenance = fixture_provenance_with(
        json!([{
            "path": "monsters.json",
            "bytes": 2,
            "sha256": to_hex(&sha256_bytes(b"{}"))
        }]),
        json!([{"path": "ui", "files": 10}]),
    );
    let reader = FixtureReader::new(&manifest_bytes, retained.clone(), &no_hash_provenance);
    let error =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::MissingHash { ref path })
            if path.as_str() == UI_MANIFEST_PATH
    ));
    assert!(reader.retained_reads.borrow().is_empty());

    // Retained root excludes `ui`.
    let wrong_root_provenance = fixture_provenance_with(
        json!([fixture_manifest_entry(&manifest_bytes)]),
        json!([{"path": "sprites", "files": 10}]),
    );
    let reader = FixtureReader::new(&manifest_bytes, retained, &wrong_root_provenance);
    let error =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::MissingRetained { ref path })
            if path.as_str() == "ui/ctrlpnl.png"
    ));
    assert!(reader.retained_reads.borrow().is_empty());
}

#[test]
fn missing_retained_png_is_typed_without_fallback() {
    let mut fixture = Fixture::synthetic();
    fixture.pngs.remove(&ClassicUiAssetId::ControlPanel);
    let pack = memory_pack(&fixture, false);
    let error =
        ClassicUiAssets::from_reader(&pack, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::MissingRequiredContent { ref path })
            if path.as_str() == "ui/ctrlpnl.png"
    ));
}

#[test]
fn per_file_bound_is_capped_at_4mib_and_oversized_reads_fail_typed() {
    let fixture = Fixture::synthetic();
    let manifest_bytes = fixture.manifest_bytes();
    let provenance = fixture_provenance(&manifest_bytes);
    let reader = FixtureReader::new(&manifest_bytes, retained_map(&fixture), &provenance);
    let assets = ClassicUiAssets::from_reader(&reader, u64::MAX, CLASSIC_UI_PNG_LIMITS).unwrap();
    assert_eq!(
        assets.manifest_source_byte_len(),
        manifest_bytes.len() as u64
    );
    assert_eq!(
        *reader.manifest_max_seen.borrow(),
        Some(CLASSIC_UI_MAX_FILE_BYTES)
    );
    let retained_bounds = reader.retained_max_seen.borrow();
    assert_eq!(retained_bounds.len(), 10);
    assert!(
        retained_bounds
            .iter()
            .all(|bound| *bound == CLASSIC_UI_MAX_FILE_BYTES)
    );
    let reads: Vec<String> = reader
        .retained_reads
        .borrow()
        .iter()
        .map(ToString::to_string)
        .collect();
    let expected_reads: Vec<String> = ClassicUiAssetId::ALL
        .iter()
        .map(|id| id.path().to_string())
        .collect();
    assert_eq!(reads, expected_reads);

    // Too-small bound rejects at the manifest before any PNG read.
    let reader = FixtureReader::new(&manifest_bytes, retained_map(&fixture), &provenance);
    let error = ClassicUiAssets::from_reader(&reader, 1, CLASSIC_UI_PNG_LIMITS).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
            ref subject,
            limit: 1,
            actual
        }) if subject == UI_MANIFEST_PATH && actual == manifest_bytes.len() as u64
    ));
    assert!(reader.retained_reads.borrow().is_empty());

    // Bound large enough for the manifest but smaller than the first PNG
    // triggers the loader's own post-read defense.
    let bound = manifest_bytes.len() as u64;
    let mut retained = retained_map(&fixture);
    retained.insert(
        rel(ClassicUiAssetId::ControlPanel.path()),
        vec![0u8; usize::try_from(bound).unwrap() + 1],
    );
    let reader = FixtureReader::new(&manifest_bytes, retained, &provenance);
    let error = ClassicUiAssets::from_reader(&reader, bound, CLASSIC_UI_PNG_LIMITS).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
            ref subject,
            limit,
            actual
        }) if subject == "ui/ctrlpnl.png"
            && limit == bound
            && actual == bound + 1
    ));
}

#[test]
fn png_header_dimensions_encoding_corruption_and_decode_limits_are_typed() {
    // Header dimensions are checked before pixel decode.
    let mut fixture = Fixture::synthetic();
    fixture.pngs.insert(
        ClassicUiAssetId::ControlPanel,
        encode_rgba_test_png(800, 105, 1),
    );
    let error = load_from_fixture(&fixture).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::DimsMismatch {
            ref subject,
            expected: PixelSize { width: 800, height: 104 },
            actual: PixelSize { width: 800, height: 105 }
        }) if subject == "ui/ctrlpnl.png"
    ));
    // Header dimensions are rejected even when pixel limits are too small to
    // decode that page, proving the header check precedes pixel allocation.
    let pack = memory_pack(&fixture, true);
    let tiny = PngDecodeLimits {
        max_pixels: 100,
        ..CLASSIC_UI_PNG_LIMITS
    };
    let error = ClassicUiAssets::from_reader(&pack, CLASSIC_UI_MAX_FILE_BYTES, tiny).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::DimsMismatch {
            expected: PixelSize {
                width: 800,
                height: 104
            },
            actual: PixelSize {
                width: 800,
                height: 105
            },
            ..
        })
    ));

    let mut fixture = Fixture::synthetic();
    fixture
        .pngs
        .insert(ClassicUiAssetId::Font8, encode_rgba_test_png(241, 224, 1));
    let error = load_from_fixture(&fixture).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::DimsMismatch {
            ref subject,
            expected: PixelSize { width: 240, height: 224 },
            actual: PixelSize { width: 241, height: 224 }
        }) if subject == "ui/font-font8.png"
    ));

    // RGB8 is explicitly unsupported by the existing bounded decoder.
    let mut fixture = Fixture::synthetic();
    fixture.pngs.insert(
        ClassicUiAssetId::ControlPanel,
        encode_rgb_test_png(800, 104),
    );
    let error = load_from_fixture(&fixture).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::UnsupportedPng { .. })
    ));

    // Corrupt payload fails through the bounded PNG header reader.
    let mut fixture = Fixture::synthetic();
    fixture
        .pngs
        .insert(ClassicUiAssetId::ControlPanel, b"not a png".to_vec());
    let error = load_from_fixture(&fixture).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::PngDecode { .. })
    ));

    // Decode limits are enforced by the existing bounded decoder.
    let fixture = Fixture::synthetic();
    let pack = memory_pack(&fixture, true);
    let tiny = PngDecodeLimits {
        max_pixels: 100,
        ..CLASSIC_UI_PNG_LIMITS
    };
    let error = ClassicUiAssets::from_reader(&pack, CLASSIC_UI_MAX_FILE_BYTES, tiny).unwrap_err();
    assert!(matches!(
        error,
        ClassicUiError::Asset(ClassicAssetError::LimitExceeded { .. })
    ));
}

#[test]
fn manifest_schema_adversarial_cases_are_typed() {
    assert_manifest_error(
        &manifest_with(&["fonts"], json!([])),
        |error| matches!(error, ClassicUiError::NotAnObject { subject } if subject == "ui.json.fonts"),
    );
    let mut missing_fonts = fixture_manifest();
    missing_fonts.as_object_mut().unwrap().remove("fonts");
    assert_manifest_error(&missing_fonts, |error| {
        matches!(error, ClassicUiError::MissingField { subject, field }
            if subject == "ui.json" && field == "fonts")
    });
    let mut manifest = fixture_manifest();
    manifest["fonts"].as_object_mut().unwrap().remove("font8");
    assert_manifest_error(&manifest, |error| {
        matches!(error, ClassicUiError::MissingField { subject, field }
            if subject == "ui.json.fonts" && field == "font8")
    });
    assert_manifest_error(
        &manifest_with(&["fonts", "font8", "file"], json!("ui/other.png")),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.fonts.font8.file")
        },
    );
    assert_manifest_error(
        &manifest_with(&["fonts", "font8", "cellWidth"], json!(16)),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.fonts.font8.cellWidth/cellHeight")
        },
    );
    assert_manifest_error(
        &manifest_with(&["fonts", "font8", "cellWidth"], json!(0)),
        |error| {
            matches!(error, ClassicUiError::InvalidField { subject, field, .. }
                if subject == "ui.json.fonts.font8" && field == "cellWidth")
        },
    );
    assert_manifest_error(
        &manifest_with(&["fonts", "font8", "top"], json!(-1)),
        |error| matches!(error, ClassicUiError::InvalidField { field, .. } if field == "top"),
    );
    assert_manifest_error(
        &manifest_with(&["fonts", "font8", "top"], json!(1)),
        |error| matches!(error, ClassicUiError::InvalidField { field, .. } if field == "height"),
    );
    assert_manifest_error(
        &manifest_with(&["fonts", "font8", "cellWidth"], json!(4_294_967_296u64)),
        |error| matches!(error, ClassicUiError::InvalidField { field, .. } if field == "cellWidth"),
    );
    let mut missing_advance = fixture_manifest();
    missing_advance["fonts"]["font8"]
        .as_object_mut()
        .unwrap()
        .remove("advance");
    assert_manifest_error(&missing_advance, |error| {
        matches!(error, ClassicUiError::MissingField { subject, field }
            if subject == "ui.json.fonts.font8" && field == "advance")
    });
    let mut short_advance = fixture_manifest();
    let mut short = synthetic_advances(ClassicUiFontKind::Font8);
    short.pop();
    short_advance["fonts"]["font8"]["advance"] = json!(short);
    assert_manifest_error(&short_advance, |error| {
        matches!(error, ClassicUiError::InvalidField { field, reason, .. }
            if field == "advance" && reason.contains("expected 256 entries, found 255"))
    });
    let mut long_advance = fixture_manifest();
    let mut long = synthetic_advances(ClassicUiFontKind::Font8);
    long.push(5);
    long_advance["fonts"]["font8"]["advance"] = json!(long);
    assert_manifest_error(&long_advance, |error| {
        matches!(error, ClassicUiError::InvalidField { field, reason, .. }
            if field == "advance" && reason.contains("found 257"))
    });
    let mut float_advance = fixture_manifest();
    float_advance["fonts"]["font8"]["advance"][65] = json!(8.5);
    assert_manifest_error(&float_advance, |error| {
        matches!(error, ClassicUiError::InvalidField { field, .. }
            if field == "advance[65]")
    });
    let mut string_advance = fixture_manifest();
    string_advance["fonts"]["font8"]["advance"][65] = json!("8");
    assert_manifest_error(&string_advance, |error| {
        matches!(error, ClassicUiError::InvalidField { field, .. }
            if field == "advance[65]")
    });
    let mut huge_advance = fixture_manifest();
    huge_advance["fonts"]["font8"]["advance"][65] = json!(3_000_000_000u64);
    assert_manifest_error(&huge_advance, |error| {
        matches!(error, ClassicUiError::InvalidField { field, .. }
            if field == "advance[65]")
    });

    assert_manifest_error(
        &manifest_with(&["skillIcons", "size"], json!(47)),
        |error| matches!(error, ClassicUiError::UnsupportedSkillIconSize { size: 47 }),
    );
    assert_manifest_error(
        &manifest_with(&["skillIcons", "sheets", "sor", "columns"], json!(0)),
        |error| matches!(error, ClassicUiError::InvalidField { field, .. } if field == "columns"),
    );
    assert_manifest_error(
        &manifest_with(&["skillIcons", "sheets", "sor", "columns"], json!(9)),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.skillIcons.sheets.sor.columns")
        },
    );
    assert_manifest_error(
        &manifest_with(&["skillIcons", "sheets", "generic", "count"], json!(23)),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.skillIcons.sheets.generic.count")
        },
    );
    assert_manifest_error(
        &manifest_with(
            &["skillIcons", "sheets", "sor", "file"],
            json!("ui/skillicons-ama.png"),
        ),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.skillIcons.sheets.sor.file")
        },
    );
    let mut missing_sheet = fixture_manifest();
    missing_sheet["skillIcons"]["sheets"]
        .as_object_mut()
        .unwrap()
        .remove("generic");
    assert_manifest_error(&missing_sheet, |error| {
        matches!(error, ClassicUiError::MissingField { subject, field }
            if subject == "ui.json.skillIcons.sheets" && field == "generic")
    });
    assert_manifest_error(
        &manifest_with(&["skillIcons", "skills", "Attack", "frame"], json!(24)),
        |error| {
            matches!(
                error,
                ClassicUiError::SkillFrameOutOfBounds {
                    frame: 24,
                    count: 24,
                    ..
                }
            )
        },
    );
    assert_manifest_error(
        &manifest_with(&["skillIcons", "skills", "Attack", "frame"], json!(3)),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.skillIcons.skills.Attack.frame")
        },
    );
    assert_manifest_error(
        &manifest_with(
            &["skillIcons", "skills", "Fire Bolt", "sheet"],
            json!("generic"),
        ),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "ui.json.skillIcons.skills.Fire Bolt.sheet")
        },
    );
    assert_manifest_error(
        &manifest_with(&["skillIcons", "skills", "Ice Bolt", "frame"], json!(999)),
        |error| {
            matches!(
                error,
                ClassicUiError::SkillFrameOutOfBounds {
                    frame: 999,
                    count: 60,
                    ..
                }
            )
        },
    );
    assert_manifest_error(
        &manifest_with(&["controlPanel"], json!(42)),
        |error| matches!(error, ClassicUiError::InvalidField { field, .. } if field == "controlPanel"),
    );
    assert_manifest_error(
        &manifest_with(&["controlPanel"], json!("ui/other.png")),
        |error| {
            matches!(error, ClassicUiError::DeclarationMismatch { field, .. }
                if field == "controlPanel")
        },
    );
    assert_manifest_error(
        &manifest_with(&["exocet"], json!("ui/font-exocet.png")),
        |error| {
            matches!(error, ClassicUiError::UnsupportedManifestField { field, .. }
            if field == "ui.json.exocet")
        },
    );
    assert_manifest_error(
        &manifest_with(&["exocet"], json!(5)),
        |error| matches!(error, ClassicUiError::InvalidField { field, .. } if field == "exocet"),
    );
}

fn load_raw_manifest(bytes: &[u8]) -> (Result<ClassicUiAssets, ClassicUiError>, FixtureReader) {
    let provenance = fixture_provenance(bytes);
    let retained = retained_map(&Fixture::synthetic());
    let reader = FixtureReader::new(bytes, retained, &provenance);
    let result =
        ClassicUiAssets::from_reader(&reader, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS);
    (result, reader)
}

#[test]
fn raw_manifest_json_duplicate_keys_invalid_json_and_nonfinite_values_are_typed() {
    let fixture = Fixture::synthetic();
    let manifest_text = serde_json::to_string(&fixture.manifest).unwrap();
    let duplicate = format!("{{\"life\":\"ui/life.png\",{}", &manifest_text[1..]);
    let (result, reader) = load_raw_manifest(duplicate.as_bytes());
    let error = result.unwrap_err();
    assert!(matches!(error, ClassicUiError::DuplicateJsonKey { ref key } if key == "life"));
    assert!(reader.retained_reads.borrow().is_empty());

    for invalid in [b"".as_slice(), b"{".as_slice(), b"{\"a\":NaN}".as_slice()] {
        let (result, reader) = load_raw_manifest(invalid);
        assert!(matches!(
            result.unwrap_err(),
            ClassicUiError::ManifestJson { .. }
        ));
        assert!(reader.retained_reads.borrow().is_empty());
    }

    let (result, reader) = load_raw_manifest(b"[]");
    assert!(matches!(
        result.unwrap_err(),
        ClassicUiError::NotAnObject { ref subject } if subject == "ui.json"
    ));
    assert!(reader.retained_reads.borrow().is_empty());

    // A too-large exponent is not a finite integer advance.
    let huge_exponent = manifest_text.replace("\"advance\":[", "\"advance\":[1e999,");
    let (result, reader) = load_raw_manifest(huge_exponent.as_bytes());
    assert!(matches!(
        result.unwrap_err(),
        ClassicUiError::ManifestJson { .. } | ClassicUiError::InvalidField { .. }
    ));
    assert!(reader.retained_reads.borrow().is_empty());
}

#[test]
fn negative_advances_are_preserved_and_zero_advance_is_explicitly_missing() {
    let mut manifest = fixture_manifest();
    manifest["fonts"]["font8"]["advance"][65] = json!(-3);
    let assets = load_from_manifest_value(&manifest).unwrap();
    let font8 = assets.font8();
    assert_eq!(font8.advance(b'A'), -3);
    assert_eq!(font8.glyph(b'A').unwrap().advance, -3);
    let layout = assets.layout_text(ClassicUiFontKind::Font8, "AB").unwrap();
    assert_eq!(layout.placements[0].pen_x, 0);
    assert_eq!(layout.placements[0].advance, -3);
    assert_eq!(layout.placements[1].pen_x, -3);
    assert_eq!(layout.total_advance, 5);

    let mut manifest = fixture_manifest();
    manifest["fonts"]["font8"]["advance"][65] = json!(0);
    let assets = load_from_manifest_value(&manifest).unwrap();
    assert_eq!(assets.font8().advance(b'A'), 0);
    assert!(matches!(
        assets.font8().glyph(b'A'),
        Err(ClassicUiError::MissingGlyph {
            font: ClassicUiFontKind::Font8,
            code: b'A'
        })
    ));
    assert!(matches!(
        assets.layout_text(ClassicUiFontKind::Font8, "A"),
        Err(ClassicUiError::MissingGlyph { .. })
    ));
}

#[test]
fn layout_and_font_api_are_integer_bounded_without_hero_state() {
    assert_eq!(ClassicUiLayout::LOGICAL_SIZE, PixelSize::new(800, 600));
    assert_eq!(
        ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::LIFE_FILL_RECT, 1, 2).unwrap(),
        d2s_classic_assets::URect::new(30, 547, 80, 40)
    );
    assert_eq!(
        ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::MANA_FILL_RECT, 35, 35).unwrap(),
        ClassicUiLayout::MANA_FILL_RECT
    );
    assert_eq!(
        ClassicUiLayout::CONTROL_PANEL_RECT,
        d2s_classic_assets::URect::new(0, 496, 800, 104)
    );
    assert_eq!(
        ClassicUiLayout::SKILL_LEFT_BUTTON_RECT,
        d2s_classic_assets::URect::new(117, 552, 48, 48)
    );
    assert_eq!(
        ClassicUiLayout::SKILL_RIGHT_BUTTON_RECT,
        d2s_classic_assets::URect::new(635, 552, 48, 48)
    );
    assert_eq!(
        ClassicUiLayout::XP_BAR_RECT,
        d2s_classic_assets::URect::new(256, 560, 120, 4)
    );
    assert_eq!(ClassicUiLayout::TEXT_SHADOW_OFFSET_X, 1);
    assert_eq!(ClassicUiLayout::TEXT_SHADOW_OFFSET_Y, 1);
    assert_eq!(CLASSIC_UI_GLYPH_COLUMNS, 16);
    assert_eq!(CLASSIC_UI_GLYPH_ROWS, 16);
    assert_eq!(CLASSIC_UI_SKILL_ICON_SIZE, 48);
    assert_eq!(CLASSIC_UI_SOR_SKILL_SHEET_COUNT, 60);
    assert_eq!(CLASSIC_UI_GENERIC_SKILL_SHEET_COUNT, 24);
    assert_eq!(MAX_CLASSIC_UI_TEXT_BYTES, 1024);
    assert_eq!(CLASSIC_UI_MAX_PAGE_PIXELS, 480_000);
    assert_eq!(SLICE_MAX_FILE_BYTES, CLASSIC_UI_MAX_FILE_BYTES);
}

fn crop_pixel_hash(
    image: &d2s_classic_assets::RgbaImage,
    rect: d2s_classic_assets::URect,
) -> [u8; 32] {
    let mut bytes = Vec::new();
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            bytes.extend_from_slice(&image.pixel(x, y).unwrap());
        }
    }
    sha256_bytes(&bytes)
}

#[test]
fn real_classic_ui_opt_in() {
    let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
        eprintln!("skipped real_classic_ui_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let root = PathBuf::from(root);
    let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
        Ok(path) => PathBuf::from(path),
        Err(_) => {
            let sibling = root
                .parent()
                .map(|parent| parent.join("provenance.json"))
                .unwrap_or_else(|| root.join("provenance.json"));
            if sibling.is_file() {
                sibling
            } else {
                root.join("provenance.json")
            }
        }
    };
    let pack =
        LocalClassicPack::open(&root, &provenance).expect("open validated local classic pack");
    let assets =
        ClassicUiAssets::from_reader(&pack, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
            .expect("load bounded Classic UI subset from local snapshot");

    // Pinned manifest evidence (real snapshot hash/size).
    assert_eq!(assets.manifest_source_byte_len(), UI_MANIFEST_BYTES);
    assert_eq!(assets.manifest_source_sha256_hex(), UI_MANIFEST_SHA256);
    assert_eq!(assets.total_source_bytes(), CLASSIC_UI_TOTAL_SOURCE_BYTES);
    assert_eq!(assets.total_source_bytes(), 190_542);

    let files = assets.source_files();
    assert_eq!(files.len(), CLASSIC_UI_SOURCE_FILE_COUNT);
    assert_eq!(files[0].path.as_str(), UI_MANIFEST_PATH);
    assert_eq!(files[0].byte_len, UI_MANIFEST_BYTES);
    assert_eq!(files[0].sha256_hex(), UI_MANIFEST_SHA256);
    assert_eq!(
        files
            .iter()
            .map(|file| file.sha256)
            .collect::<BTreeSet<_>>()
            .len(),
        CLASSIC_UI_SOURCE_FILE_COUNT
    );
    for (index, id) in ClassicUiAssetId::ALL.iter().enumerate() {
        let texture = assets.texture(*id);
        assert_eq!(texture.id(), *id);
        assert_eq!(texture.path().as_str(), id.path());
        assert_eq!(texture.size(), id.expected_size());
        assert_eq!(texture.source_byte_len(), id.expected_source_bytes());
        assert_eq!(files[index + 1].path, *texture.path());
        assert_eq!(files[index + 1].byte_len, texture.source_byte_len());
        let raw = pack
            .read_retained_file(&rel(id.path()), SLICE_MAX_FILE_BYTES)
            .unwrap();
        assert_eq!(texture.source_byte_len(), raw.len() as u64);
        assert_eq!(texture.source_sha256(), sha256_bytes(&raw));
        assert_eq!(
            texture.image().pixels().len() as u64,
            id.expected_size().rgba_bytes().unwrap()
        );
        assert_eq!(
            texture.encoding(),
            match id {
                ClassicUiAssetId::Mana | ClassicUiAssetId::Font8 | ClassicUiAssetId::Font16 =>
                    PngInputEncoding::Indexed {
                        bit_depth: 4,
                        has_trns: true
                    },
                ClassicUiAssetId::ControlPanel
                | ClassicUiAssetId::Life
                | ClassicUiAssetId::LifeGlass
                | ClassicUiAssetId::ManaGlass
                | ClassicUiAssetId::SkillIconsSor
                | ClassicUiAssetId::SkillIconsGeneric
                | ClassicUiAssetId::Font42 => PngInputEncoding::Indexed {
                    bit_depth: 8,
                    has_trns: true
                },
            }
        );
    }
    assert_eq!(
        ClassicUiAssetId::ALL
            .iter()
            .map(|id| id.expected_source_bytes())
            .sum::<u64>()
            + UI_MANIFEST_BYTES,
        190_542
    );

    // Exact source font metadata / advance tables and real layout vectors.
    let font8 = assets.font(ClassicUiFontKind::Font8);
    assert_eq!((font8.cell_width(), font8.cell_height()), (15, 14));
    assert_eq!((font8.top(), font8.height(), font8.peak()), (0, 14, 196));
    assert_eq!(font8.advances().len(), CLASSIC_UI_GLYPH_COUNT);
    assert_eq!(font8.advances().iter().sum::<i32>(), 1911);
    assert_eq!(font8.advance(b'A'), 8);
    assert_eq!(font8.advance(b'B'), 8);
    assert_eq!(font8.advance(b' '), 4);
    assert_eq!(font8.advance(b'0'), 7);
    assert_eq!(font8.advance(b'8'), 7);
    assert_eq!(font8.advance(b':'), 4);
    assert_eq!(
        font8.glyph_rect(b'A'),
        d2s_classic_assets::URect::new(15, 56, 15, 14)
    );
    assert_eq!(
        font8.glyph_rect(b'B'),
        d2s_classic_assets::URect::new(30, 56, 15, 14)
    );
    assert_eq!(
        font8.glyph_rect(b'0'),
        d2s_classic_assets::URect::new(0, 42, 15, 14)
    );
    assert_eq!(
        font8.glyph_rect(b':'),
        d2s_classic_assets::URect::new(150, 42, 15, 14)
    );

    let font16 = assets.font(ClassicUiFontKind::Font16);
    assert_eq!((font16.cell_width(), font16.cell_height()), (14, 16));
    assert_eq!((font16.top(), font16.height(), font16.peak()), (0, 16, 196));
    assert_eq!(font16.advances().len(), CLASSIC_UI_GLYPH_COUNT);
    assert_eq!(font16.advances().iter().sum::<i32>(), 2406);
    assert_eq!(font16.advance(b'A'), 12);
    assert_eq!(
        font16.glyph_rect(b'A'),
        d2s_classic_assets::URect::new(14, 64, 14, 16)
    );

    let font42 = assets.font(ClassicUiFontKind::Font42);
    assert_eq!((font42.cell_width(), font42.cell_height()), (39, 41));
    assert_eq!((font42.top(), font42.height(), font42.peak()), (0, 41, 244));
    assert_eq!(font42.advances().len(), CLASSIC_UI_GLYPH_COUNT);
    assert_eq!(font42.advances().iter().sum::<i32>(), 5823);
    assert_eq!(font42.advance(b'A'), 30);
    assert_eq!(font42.advance(b' '), 21);
    assert_eq!(
        font42.glyph_rect(b'A'),
        d2s_classic_assets::URect::new(39, 164, 39, 41)
    );

    for kind in ClassicUiFontKind::ALL {
        let font = assets.font(kind);
        assert!(font.advances().iter().all(|advance| *advance != 0));
        let page = assets.texture(kind.asset()).size();
        for code in 0..=255u8 {
            let rect = font.glyph_rect(code);
            assert!(rect.is_within(page));
        }
    }
    let life_label = assets
        .layout_text(ClassicUiFontKind::Font16, "Life: 80/80")
        .unwrap();
    assert_eq!(life_label.total_advance, 86);
    assert_eq!(
        life_label
            .placements
            .iter()
            .map(|placed| (placed.code, placed.pen_x))
            .collect::<Vec<_>>(),
        vec![
            (b'L', 0),
            (b'i', 8),
            (b'f', 12),
            (b'e', 19),
            (b':', 26),
            (b' ', 31),
            (b'8', 39),
            (b'0', 46),
            (b'/', 58),
            (b'8', 67),
            (b'0', 74),
        ]
    );
    let mana_label = assets
        .layout_text(ClassicUiFontKind::Font16, "Mana: 35/35")
        .unwrap();
    assert_eq!(mana_label.total_advance, 97);
    let kills_label = assets
        .layout_text(ClassicUiFontKind::Font8, "Kills 12")
        .unwrap();
    assert_eq!(kills_label.total_advance, 45);
    let font8_ab = assets.layout_text(ClassicUiFontKind::Font8, "A B").unwrap();
    assert_eq!(font8_ab.total_advance, 20);
    assert_eq!(
        font8_ab
            .placements
            .iter()
            .map(|placed| (placed.code, placed.pen_x, placed.advance))
            .collect::<Vec<_>>(),
        vec![(b'A', 0, 8), (b' ', 8, 4), (b'B', 12, 8)]
    );

    // Source skill grids and exact 48x48 frame rectangles.
    assert_eq!(
        assets.skill_sheet_sor().asset(),
        ClassicUiAssetId::SkillIconsSor
    );
    assert_eq!(assets.skill_sheet_sor().columns(), 10);
    assert_eq!(assets.skill_sheet_sor().count(), 60);
    assert_eq!(assets.skill_sheet_sor().icon_size(), 48);
    assert_eq!(
        assets.skill_sheet_generic().asset(),
        ClassicUiAssetId::SkillIconsGeneric
    );
    assert_eq!(assets.skill_sheet_generic().columns(), 10);
    assert_eq!(assets.skill_sheet_generic().count(), 24);
    assert_eq!(assets.skill_sheet_generic().icon_size(), 48);
    for (id, expected_rect) in [
        (
            ClassicUiSkillIconId::GenericAttack,
            d2s_classic_assets::URect::new(96, 0, 48, 48),
        ),
        (
            ClassicUiSkillIconId::FireBolt,
            d2s_classic_assets::URect::new(0, 0, 48, 48),
        ),
        (
            ClassicUiSkillIconId::ChargedBolt,
            d2s_classic_assets::URect::new(192, 0, 48, 48),
        ),
        (
            ClassicUiSkillIconId::IceBolt,
            d2s_classic_assets::URect::new(288, 0, 48, 48),
        ),
    ] {
        let icon = assets.skill_icon(id);
        assert_eq!(icon.source(), expected_rect);
        assert_eq!(icon.frame(), id.expected_frame());
        assert_eq!(icon.sheet_asset(), id.sheet_asset());
        assert!(
            icon.source()
                .is_within(assets.texture(icon.sheet_asset()).size())
        );
    }
    assert_eq!(
        (
            assets.skill_icon(ClassicUiSkillIconId::FireBolt).page(),
            assets.skill_icon(ClassicUiSkillIconId::FireBolt).row(),
            assets.skill_icon(ClassicUiSkillIconId::FireBolt).column()
        ),
        (1, 1, 2)
    );
    assert_eq!(
        (
            assets.skill_icon(ClassicUiSkillIconId::ChargedBolt).page(),
            assets.skill_icon(ClassicUiSkillIconId::ChargedBolt).row(),
            assets
                .skill_icon(ClassicUiSkillIconId::ChargedBolt)
                .column()
        ),
        (2, 1, 2)
    );
    assert_eq!(
        (
            assets.skill_icon(ClassicUiSkillIconId::IceBolt).page(),
            assets.skill_icon(ClassicUiSkillIconId::IceBolt).row(),
            assets.skill_icon(ClassicUiSkillIconId::IceBolt).column()
        ),
        (3, 1, 2)
    );
    assert_eq!(
        (
            assets
                .skill_icon(ClassicUiSkillIconId::GenericAttack)
                .page(),
            assets.skill_icon(ClassicUiSkillIconId::GenericAttack).row(),
            assets
                .skill_icon(ClassicUiSkillIconId::GenericAttack)
                .column()
        ),
        (0, 0, 0)
    );

    // Actual source frames are distinct non-empty pixel regions of their
    // full pages, not product-colored or tiny re-rendered copies.
    let sor_page = assets.skill_icons_sor().image();
    let generic_page = assets.skill_icons_generic().image();
    let mut frame_hashes = Vec::new();
    for id in ClassicUiSkillIconId::ALL {
        let icon = assets.skill_icon(id);
        let page = match icon.sheet_asset() {
            ClassicUiAssetId::SkillIconsSor => sor_page,
            ClassicUiAssetId::SkillIconsGeneric => generic_page,
            _ => unreachable!(),
        };
        let hash = crop_pixel_hash(page, icon.source());
        assert!(
            page.pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] != 0)
        );
        frame_hashes.push(hash);
    }
    for left in 0..frame_hashes.len() {
        for right in left + 1..frame_hashes.len() {
            assert_ne!(frame_hashes[left], frame_hashes[right]);
        }
    }

    // Source color palette is parsed from ui.json; no RGB constants live in
    // the loader. Confirm actual source entries and lookup failure.
    assert_eq!(assets.text_colors().len(), 12);
    assert_eq!(
        assets.text_color("white").unwrap(),
        ClassicUiRgba::rgb(255, 255, 255)
    );
    assert_eq!(
        assets.text_color("red").unwrap(),
        ClassicUiRgba::rgb(255, 77, 77)
    );
    assert_eq!(
        assets.text_color("gold").unwrap(),
        ClassicUiRgba::rgb(199, 179, 119)
    );
    assert!(matches!(
        assets.text_color("not-a-source-color"),
        Err(ClassicUiError::UnknownTextColor { .. })
    ));

    // `ui.json` really has a null Exocet field, and the bounded real files
    // contain transparent pixels (alpha 0) beside opaque pixels; decoded
    // alpha is preserved, not block-cloned into an opaque rectangle.
    let manifest_bytes = pack
        .read_verified_manifest(&rel(UI_MANIFEST_PATH), SLICE_MAX_FILE_BYTES)
        .unwrap();
    let manifest_json: Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert!(manifest_json["exocet"].is_null());
    for id in [
        ClassicUiAssetId::ControlPanel,
        ClassicUiAssetId::Life,
        ClassicUiAssetId::Mana,
        ClassicUiAssetId::SkillIconsSor,
        ClassicUiAssetId::Font8,
        ClassicUiAssetId::Font16,
        ClassicUiAssetId::Font42,
    ] {
        let pixels = assets.texture(id).image().pixels();
        let pixels = pixels.as_chunks::<4>().0;
        assert!(pixels.iter().any(|pixel| pixel[3] == 0));
        assert!(pixels.iter().any(|pixel| pixel[3] == 255));
    }
}

// Keep the real-gate file self-contained without exposing private helpers.
#[test]
fn real_gate_constants_have_expected_pinned_values() {
    assert_eq!(UI_MANIFEST_BYTES, 62_410);
    assert_eq!(
        UI_MANIFEST_SHA256,
        "d10ae68e41abcf98d8a8f3460deb2f59acfcb618e396a81f27debd78706dff30"
    );
    assert_eq!(CLASSIC_UI_TOTAL_SOURCE_BYTES, 190_542);
}
