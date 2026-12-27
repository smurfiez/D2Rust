//! Bounded tests for the renderer-local Classic native HUD foundation.
//!
//! No real media bytes are committed or embedded. Most tests use a small
//! in-memory synthetic pack with the exact pinned ten-page dimensions and an
//! intentionally non-binary alpha pattern; the `real_*_opt_in` tests do
//! nothing unless `D2S_CLASSIC_ASSETS_ROOT` (and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`) is set, then read the selected local
//! snapshot read-only. Headless tests prove Bevy assets/components, crops,
//! geometry, text layout and lifecycle; they do not claim a GPU/native window
//! or complete HUD acceptance.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::OnceLock;

use bevy::image::ImageSampler;
use bevy::mesh::{Mesh, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::sprite::SpriteAlphaMode;
use bevy::sprite_render::{AlphaMode2d, ColorMaterial, MeshMaterial2d};
use d2s_bevy::classic::hud::{
    CLASSIC_HUD_CARD_BACKGROUND_RGBA, CLASSIC_HUD_OPENING_HEADING,
    CLASSIC_HUD_OPENING_NEW_SKILL_BRIEF, CLASSIC_HUD_OVERLAY_DIM_RGBA, CLASSIC_HUD_SHUTTER_RGBA,
    CLASSIC_HUD_TEXT_GOLD, CLASSIC_HUD_TEXT_MAGIC, CLASSIC_HUD_TEXT_WHITE,
    CLASSIC_HUD_XP_FILL_BOTTOM_RGBA, CLASSIC_HUD_XP_FILL_TOP_RGBA, ClassicHudAcceptedFrame,
    ClassicHudCooldown, ClassicHudError, ClassicHudFrameMeta, ClassicHudInbox,
    ClassicHudKnownSkill, ClassicHudLayer, ClassicHudLife, ClassicHudLifeFillPlan, ClassicHudMana,
    ClassicHudMarker, ClassicHudOpeningChoice, ClassicHudOpeningOffer, ClassicHudOpeningSkill,
    ClassicHudOverlayAnchor, ClassicHudPageDescriptor, ClassicHudPageSet, ClassicHudPaintKind,
    ClassicHudPart, ClassicHudPlugin, ClassicHudProgress, ClassicHudRoot, ClassicHudRuntime,
    ClassicHudScreenKind, ClassicHudSkillStatus, ClassicHudSpriteInfo, ClassicHudStatus,
    ClassicHudTextKind, ClassicHudTextPass, ClassicHudTint, MAX_CLASSIC_HUD_PAINT_ITEMS,
    MAX_CLASSIC_HUD_PENDING_FRAMES, PreparedClassicHud, apply_classic_hud_frame,
    classic_hud_local_translation, classic_hud_world_translation, clear_classic_hud,
    prepare_classic_hud, prepare_classic_hud_page_images, reset_classic_hud,
    set_classic_hud_overlay_anchor, validate_classic_hud_crop,
};
use d2s_bevy::classic::scene::ClassicSpriteInfo;
use d2s_bevy::presentation::{
    CardOfferView, GenerationId, HudUiView, PresentationEntityRef, SessionId, SnapshotId, Tick,
    UiScreenSemanticView, UiScreenView, UiSnapshotView, UiTextIdView, VisualIdView,
};
use d2s_classic_assets::ui::{
    CLASSIC_UI_SKILL_ICON_SIZE, ClassicUiAssetId, ClassicUiAssets, ClassicUiFontKind,
    ClassicUiLayout, ClassicUiRgba, ClassicUiSkillIconId, UI_MANIFEST_PATH,
};
use d2s_classic_assets::{AssetRelPath, MemoryClassicPack, PixelSize, URect, sha256_bytes, to_hex};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Synthetic bounded pack (no source bytes; exact pinned page dimensions)
// ---------------------------------------------------------------------------

fn rel(path: &str) -> AssetRelPath {
    AssetRelPath::parse(path).unwrap()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = if crc & 1 != 0 { 0xedb8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(65_535).peekable();
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    } else {
        while let Some(chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            out.push(if last { 1 } else { 0 });
            let len = u16::try_from(chunk.len()).unwrap();
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn push_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// Synthetic 4-bit indexed PNG with a four-entry palette and non-binary tRNS
/// alpha 0/64/128/255. Every width in the UI subset is even.
fn encode_indexed4_test_png(width: u32, height: u32, tag: u8) -> Vec<u8> {
    let stride = width.div_ceil(2) as usize;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for y in 0..height {
        raw.push(0); // filter: none
        let mut row = vec![0u8; stride];
        for x in 0..width {
            let index = u8::try_from((x / 3 + y * 2 + u32::from(tag)) % 4).unwrap();
            let byte = (x / 2) as usize;
            if x % 2 == 0 {
                row[byte] |= index << 4;
            } else {
                row[byte] |= index;
            }
        }
        raw.extend_from_slice(&row);
    }
    let palette: [u8; 12] = [
        24, 36, 48, // index 0: alpha 0
        72, 96, 120, // index 1: alpha 64
        160, 140, 100, // index 2: alpha 128
        236, 228, 200, // index 3: alpha 255
    ];
    let trns: [u8; 4] = [0, 64, 128, 255];
    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(4); // bit depth
    ihdr.push(3); // indexed colour
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    push_png_chunk(&mut out, b"IHDR", &ihdr);
    push_png_chunk(&mut out, b"PLTE", &palette);
    push_png_chunk(&mut out, b"tRNS", &trns);
    push_png_chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    push_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn advance_table(base: i32, space: i32, colon: i32, slash: i32) -> Vec<i32> {
    let mut table = vec![base; 256];
    table[usize::from(b' ')] = space;
    table[usize::from(b':')] = colon;
    table[usize::from(b'/')] = slash;
    table
}

fn synthetic_manifest() -> Value {
    let font8 = json!({
        "file": ClassicUiAssetId::Font8.path(),
        "cellWidth": 15,
        "cellHeight": 14,
        "top": 0,
        "height": 14,
        "peak": 196,
        "advance": advance_table(8, 4, 4, 4),
    });
    let font16 = json!({
        "file": ClassicUiAssetId::Font16.path(),
        "cellWidth": 14,
        "cellHeight": 16,
        "top": 0,
        "height": 16,
        "peak": 196,
        "advance": advance_table(12, 8, 5, 9),
    });
    let font42 = json!({
        "file": ClassicUiAssetId::Font42.path(),
        "cellWidth": 39,
        "cellHeight": 41,
        "top": 0,
        "height": 41,
        "peak": 244,
        "advance": advance_table(30, 21, 10, 21),
    });
    json!({
        "controlPanel": ClassicUiAssetId::ControlPanel.path(),
        "life": ClassicUiAssetId::Life.path(),
        "lifeGlass": ClassicUiAssetId::LifeGlass.path(),
        "mana": ClassicUiAssetId::Mana.path(),
        "manaGlass": ClassicUiAssetId::ManaGlass.path(),
        "exocet": null,
        "fonts": {
            "font8": font8,
            "font6": {"file": "ui/font-font6.png"},
            "font16": font16,
            "font42": font42,
        },
        "skillIcons": {
            "size": CLASSIC_UI_SKILL_ICON_SIZE,
            "sheets": {
                "sor": {
                    "file": ClassicUiAssetId::SkillIconsSor.path(),
                    "columns": 10,
                    "count": 60,
                },
                "generic": {
                    "file": ClassicUiAssetId::SkillIconsGeneric.path(),
                    "columns": 10,
                    "count": 24,
                },
            },
            "skills": {
                "Attack": {"sheet": "generic", "frame": 2, "page": 0, "row": 0, "column": 0},
                "Fire Bolt": {"sheet": "sor", "frame": 0, "page": 1, "row": 1, "column": 2},
                "Charged Bolt": {"sheet": "sor", "frame": 4, "page": 2, "row": 1, "column": 2},
                "Ice Bolt": {"sheet": "sor", "frame": 6, "page": 3, "row": 1, "column": 2},
            },
        },
        "textColors": {
            "white": [255, 255, 255],
            "gold": [199, 179, 119],
            "blue": [105, 105, 255],
            "black": [0, 0, 0],
        },
    })
}

fn synthetic_pngs() -> &'static std::collections::BTreeMap<ClassicUiAssetId, Vec<u8>> {
    static PNGS: OnceLock<std::collections::BTreeMap<ClassicUiAssetId, Vec<u8>>> = OnceLock::new();
    PNGS.get_or_init(|| {
        let mut map = std::collections::BTreeMap::new();
        for (index, id) in ClassicUiAssetId::ALL.iter().enumerate() {
            let size = id.expected_size();
            let tag = u8::try_from(index + 1).unwrap();
            map.insert(*id, encode_indexed4_test_png(size.width, size.height, tag));
        }
        map
    })
}

fn synthetic_provenance(manifest_bytes: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "probe": "Synthetic bounded Classic HUD fixture (not source media)",
        "build_pin": {"build": "test-build"},
        "run_status": {"exitCode": 0, "error": null},
        "checks": {
            "all_selected_manifests_present_and_valid_json": true,
            "all_selected_pinned_manifest_names_match": true
        },
        "parts": [{
            "part": "Synthetic HUD fixture (not source media)",
            "manifests": [{
                "path": UI_MANIFEST_PATH,
                "bytes": manifest_bytes.len() as u64,
                "sha256": to_hex(&sha256_bytes(manifest_bytes)),
            }],
            "media": [{"path": "ui", "files": 10, "tree_sha256": "00".repeat(32)}],
        }]
    }))
    .unwrap()
}

fn synthetic_ui_assets() -> ClassicUiAssets {
    static ASSETS: OnceLock<ClassicUiAssets> = OnceLock::new();
    ASSETS
        .get_or_init(|| {
            let manifest_bytes = serde_json::to_vec(&synthetic_manifest()).unwrap();
            let provenance = synthetic_provenance(&manifest_bytes);
            let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
            let manifest_rel = rel(UI_MANIFEST_PATH);
            pack.require_manifest(&manifest_rel).unwrap();
            for id in ClassicUiAssetId::ALL {
                pack.require_retained_file(&rel(id.path())).unwrap();
            }
            pack.stage_file(&manifest_rel, &manifest_bytes).unwrap();
            for id in ClassicUiAssetId::ALL {
                let bytes = synthetic_pngs().get(&id).unwrap();
                pack.stage_file(&rel(id.path()), bytes).unwrap();
            }
            pack.seal().unwrap();
            ClassicUiAssets::from_reader_default(&pack).expect("synthetic UI pack loads")
        })
        .clone()
}

// ---------------------------------------------------------------------------
// Shared frame/status helpers
// ---------------------------------------------------------------------------

fn meta(seq: u64, ui_revision: u64) -> ClassicHudFrameMeta {
    ClassicHudFrameMeta::new(
        SnapshotId::new(SessionId(1), GenerationId(1), seq),
        Tick(seq),
        ui_revision,
    )
    .unwrap()
}

fn meta_in(
    session: u64,
    generation: u32,
    seq: u64,
    tick: u64,
    ui_revision: u64,
) -> ClassicHudFrameMeta {
    ClassicHudFrameMeta::new(
        SnapshotId::new(SessionId(session), GenerationId(generation), seq),
        Tick(tick),
        ui_revision,
    )
    .unwrap()
}

fn status_full_unlearned() -> ClassicHudStatus {
    ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 0, 0, 0).unwrap(),
        0,
        ClassicHudSkillStatus::NotLearned,
    )
}

fn status_with_xp_two() -> ClassicHudStatus {
    ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        0,
        ClassicHudSkillStatus::NotLearned,
    )
}

fn hud_view_from_status(status: ClassicHudStatus, experience_to_next: u64) -> HudUiView {
    let life = status.life();
    let mana = status.mana();
    let progress = status.progress();
    HudUiView {
        life: life.shown_current(),
        max_life: life.shown_max(),
        mana: mana.current(),
        max_mana: mana.max(),
        level: progress.level(),
        experience: progress.xp_into_level(),
        experience_to_next,
        gold: 0,
        kills: status.kills(),
        elapsed_ticks: 0,
    }
}

fn playing_frame(
    meta: ClassicHudFrameMeta,
    status: ClassicHudStatus,
    hud: HudUiView,
) -> ClassicHudAcceptedFrame {
    let ui = UiSnapshotView::from_semantic(meta.ui_revision(), UiScreenSemanticView::Hud(hud));
    ClassicHudAcceptedFrame::new(meta, status, ui, ClassicHudOpeningOffer::NotDisplayed)
}

fn canonical_choices() -> Vec<ClassicHudOpeningChoice> {
    vec![
        ClassicHudOpeningChoice::new(0, ClassicHudOpeningSkill::FireBolt, 1),
        ClassicHudOpeningChoice::new(1, ClassicHudOpeningSkill::ChargedBolt, 1),
        ClassicHudOpeningChoice::new(2, ClassicHudOpeningSkill::IceBolt, 1),
    ]
}

fn canonical_offers() -> Vec<CardOfferView> {
    canonical_choices()
        .iter()
        .map(|choice| CardOfferView {
            visual: VisualIdView(choice.skill().expected_visual_id()),
            variant: u16::from(choice.level()),
            title: UiTextIdView(choice.skill().expected_title_text_id()),
            description: UiTextIdView(choice.skill().expected_description_text_id()),
        })
        .collect()
}

fn opening_ui(meta: ClassicHudFrameMeta, offers: Vec<CardOfferView>) -> UiSnapshotView {
    UiSnapshotView::from_semantic(meta.ui_revision(), UiScreenSemanticView::LevelUp { offers })
}

fn opening_frame(
    meta: ClassicHudFrameMeta,
    status: ClassicHudStatus,
    offers: Vec<CardOfferView>,
    choices: Vec<ClassicHudOpeningChoice>,
) -> ClassicHudAcceptedFrame {
    ClassicHudAcceptedFrame::new(
        meta,
        status,
        opening_ui(meta, offers),
        ClassicHudOpeningOffer::OpeningFirstPick(choices),
    )
}

fn hud_app(assets: ClassicUiAssets, anchor: ClassicHudOverlayAnchor) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(ClassicHudPlugin::new(assets, anchor));
    app.update();
    app
}

/// Headless HUD app with Bevy's real `TransformPlugin` so parent/child
/// `GlobalTransform` propagation actually runs after spawns and anchor moves.
fn hud_app_with_transform_propagation(
    assets: ClassicUiAssets,
    anchor: ClassicHudOverlayAnchor,
) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(ClassicHudPlugin::new(assets, anchor));
    app.update();
    app
}

fn hud_entity_globals(app: &mut App) -> Vec<(ClassicHudPart, [f32; 3], [f32; 3])> {
    let world = app.world_mut();
    let mut query = world.query::<(&ClassicHudSpriteInfo, &GlobalTransform)>();
    let mut out: Vec<_> = query
        .iter(world)
        .map(|(info, global)| {
            (
                info.paint.part,
                global.translation().to_array(),
                global.scale().to_array(),
            )
        })
        .collect();
    out.sort_by_key(|(part, _, _)| *part);
    out
}

fn collect_nodes(
    app: &mut App,
) -> Vec<(
    Entity,
    ClassicHudSpriteInfo,
    Transform,
    GlobalTransform,
    Option<Sprite>,
    bool,
)> {
    let world = app.world_mut();
    let mut query = world.query::<(
        Entity,
        &ClassicHudSpriteInfo,
        &Transform,
        &GlobalTransform,
        Option<&Sprite>,
        Option<&Mesh2d>,
    )>();
    let mut out: Vec<_> = query
        .iter(world)
        .map(|(entity, info, transform, global, sprite, mesh)| {
            (
                entity,
                info.clone(),
                *transform,
                *global,
                sprite.cloned(),
                mesh.is_some(),
            )
        })
        .collect();
    out.sort_by_key(|(_, info, _, _, _, _)| info.paint.paint_index);
    out
}

fn collect_sprites(
    app: &mut App,
) -> Vec<(
    Entity,
    ClassicHudSpriteInfo,
    Transform,
    GlobalTransform,
    Sprite,
)> {
    collect_nodes(app)
        .into_iter()
        .filter_map(|(entity, info, transform, global, sprite, _)| {
            sprite.map(|sprite| (entity, info, transform, global, sprite))
        })
        .collect()
}

fn sprite_count(app: &mut App) -> usize {
    collect_sprites(app).len()
}

fn raw_query_paint_order(app: &mut App) -> Vec<u32> {
    let world = app.world_mut();
    let mut query = world.query::<&ClassicHudSpriteInfo>();
    query
        .iter(world)
        .map(|info| info.paint.paint_index)
        .collect()
}

fn hud_entity_count(app: &mut App) -> usize {
    let world = app.world_mut();
    let mut query = world.query_filtered::<Entity, With<ClassicHudMarker>>();
    query.iter(world).count()
}

fn assert_hud_cleared(app: &mut App, expected_images: usize) {
    {
        let world = app.world();
        assert!(
            world
                .resource::<ClassicHudRuntime>()
                .current_plan()
                .is_none()
        );
        assert!(
            world
                .resource::<ClassicHudRuntime>()
                .root_entity()
                .is_none()
        );
        assert_eq!(
            world.resource::<Assets<Image>>().len(),
            expected_images,
            "no image assets may be added or leaked by a rejected frame"
        );
    }
    assert_eq!(
        hud_entity_count(app),
        0,
        "no HUD marker entities may remain"
    );
}

fn solid_color_of(paint: &d2s_bevy::classic::hud::ClassicHudPaint) -> Option<ClassicUiRgba> {
    match &paint.kind {
        ClassicHudPaintKind::SolidColor { color } => Some(*color),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Playing HUD tests
// ---------------------------------------------------------------------------

#[test]
fn playing_hud_prepares_ten_source_page_images_and_real_bevy_entities() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);

    let status = status_full_unlearned();
    let hud = hud_view_from_status(status, 5);
    let frame = playing_frame(meta(1, 1), status, hud);
    let report = apply_classic_hud_frame(app.world_mut(), frame).expect("valid playing HUD");

    assert_eq!(report.screen, ClassicHudScreenKind::PlayingHud);
    assert_eq!(report.page_image_count, 10);
    assert_eq!(report.paint_count, report.sprite_count);
    assert!(report.sprite_count > 0);

    // Exactly ten page images (one per source page), source RGBA preserved
    // verbatim, pinned nearest/sRGB profile, explicit path/handle mapping.
    {
        let world = app.world();
        let images = world.resource::<Assets<Image>>();
        assert_eq!(images.len(), 10);
        let runtime = world.resource::<ClassicHudRuntime>();
        let pages = runtime.page_assets().expect("page handles installed");
        assert_eq!(pages.len(), 10);
        let mut asset_ids = BTreeSet::new();
        for id in ClassicUiAssetId::ALL {
            let handle = pages.image(id).expect("page handle present");
            asset_ids.insert(handle.id());
            let page = pages.get(id).unwrap();
            assert_eq!(page.id(), id);
            assert_eq!(page.path(), id.path());
            assert_eq!(page.size(), id.expected_size());
            let texture = assets.texture(id);
            assert_eq!(page.source_byte_len(), texture.source_byte_len());
            assert_eq!(page.source_sha256(), texture.source_sha256());
            let image = images.get(handle).expect("image asset present");
            let expected = id.expected_size();
            assert_eq!(image.size(), UVec2::new(expected.width, expected.height));
            assert_eq!(
                image.texture_descriptor.format,
                TextureFormat::Rgba8UnormSrgb
            );
            match &image.sampler {
                ImageSampler::Descriptor(descriptor) => {
                    assert_eq!(*descriptor, bevy::image::ImageSamplerDescriptor::nearest());
                }
                other => panic!("unexpected sampler {other:?}"),
            }
            let data = image.data.as_ref().expect("decoded RGBA data");
            assert_eq!(data.as_slice(), texture.image().pixels());
        }
        assert_eq!(asset_ids.len(), 10, "all ten handles are distinct");
    }

    // The plugin never spawns a Camera2d.
    {
        let mut camera_query = app.world_mut().query::<&Camera2d>();
        assert_eq!(camera_query.iter(app.world()).count(), 0);
    }

    // Root marker and explicit GlobalTransform.
    let root = report.root.expect("non-empty HUD has an overlay root");
    {
        let world = app.world();
        assert!(world.get::<ClassicHudRoot>(root).is_some());
        assert!(world.get::<ClassicHudMarker>(root).is_some());
        assert!(
            world.get::<ChildOf>(root).is_none(),
            "the isolated HUD root is never parented under a hero or actor"
        );
        let transform = world.get::<Transform>(root).unwrap();
        let global = world.get::<GlobalTransform>(root).unwrap();
        assert_eq!(transform.translation, Vec3::new(0.0, 0.0, 0.0));
        assert_eq!(global.translation(), Vec3::new(0.0, 0.0, 0.0));
    }

    let sprites = collect_sprites(&mut app);
    assert_eq!(sprites.len(), report.sprite_count);
    let mut root_children = 0usize;
    for (entity, info, transform, global, sprite) in &sprites {
        let world = app.world();
        assert!(world.get::<ClassicHudMarker>(*entity).is_some());
        assert!(world.get::<ClassicSpriteInfo>(*entity).is_none());
        assert!(world.get::<PresentationEntityRef>(*entity).is_none());
        let child_of = world.get::<ChildOf>(*entity).expect("child of HUD root");
        assert_eq!(child_of.parent(), root);
        root_children += 1;
        assert_eq!(sprite.alpha_mode, SpriteAlphaMode::Blend);
        assert_eq!(
            global.translation(),
            transform.translation,
            "explicit GlobalTransform must match Transform immediately"
        );
        let expected_local = classic_hud_local_translation(info.paint.rect, info.paint.z).unwrap();
        assert_eq!(transform.translation.to_array(), expected_local);
        let expected_world = classic_hud_world_translation(
            ClassicHudOverlayAnchor::CALIBRATION,
            info.paint.rect,
            info.paint.z,
        )
        .unwrap();
        assert_eq!(transform.translation.to_array(), expected_world);
        match &info.paint.kind {
            ClassicHudPaintKind::SourceSprite { asset, source, .. } => {
                assert_eq!(
                    sprite.custom_size,
                    Some(Vec2::new(
                        info.paint.rect.width as f32,
                        info.paint.rect.height as f32
                    ))
                );
                assert_eq!(
                    sprite.rect,
                    Some(Rect::new(
                        source.x as f32,
                        source.y as f32,
                        (source.x + source.width) as f32,
                        (source.y + source.height) as f32,
                    ))
                );
                let page_handle = app
                    .world()
                    .resource::<ClassicHudRuntime>()
                    .page_assets()
                    .unwrap()
                    .image(*asset)
                    .unwrap()
                    .clone();
                assert_eq!(sprite.image, page_handle);
            }
            ClassicHudPaintKind::SolidColor { .. }
            | ClassicHudPaintKind::VerticalGradient { .. } => {}
        }
    }
    assert_eq!(root_children, report.sprite_count);

    // Key HUD parts and exact source crops.
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(plan.meta, meta(1, 1));
    assert_eq!(plan.screen, ClassicHudScreenKind::PlayingHud);
    let panel = plan.paint_by_part(ClassicHudPart::ControlPanel).unwrap();
    assert_eq!(
        panel.rect,
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(ClassicUiLayout::CONTROL_PANEL_RECT)
    );
    assert_eq!(
        panel.source_crop().unwrap(),
        d2s_bevy::classic::hud::ClassicHudSourceCrop {
            asset: ClassicUiAssetId::ControlPanel,
            source: URect::new(0, 0, 800, 104),
        }
    );
    let life_fill = plan.paint_by_part(ClassicHudPart::LifeFill).unwrap();
    assert_eq!(life_fill.rect.width, ClassicUiLayout::LIFE_FILL_RECT.width);
    assert_eq!(life_fill.rect.height, 80);
    assert_eq!(
        life_fill.source_crop().unwrap().source,
        URect::new(0, 0, 80, 80)
    );
    let life_glass = plan.paint_by_part(ClassicHudPart::LifeGlass).unwrap();
    assert_eq!(
        life_glass.rect,
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(ClassicUiLayout::LIFE_GLASS_RECT)
    );
    assert_eq!(
        life_glass.source_crop().unwrap().source,
        URect::new(0, 0, 82, 88)
    );
    let mana_fill = plan.paint_by_part(ClassicHudPart::ManaFill).unwrap();
    assert_eq!(
        mana_fill.rect,
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(ClassicUiLayout::MANA_FILL_RECT)
    );
    assert_eq!(
        mana_fill.source_crop().unwrap().source,
        URect::new(0, 0, 80, 80)
    );
    let mana_glass = plan.paint_by_part(ClassicHudPart::ManaGlass).unwrap();
    assert_eq!(
        mana_glass.rect,
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(ClassicUiLayout::MANA_GLASS_RECT)
    );

    // Before an opening pick, both skill buttons show the real generic Attack icon.
    let left = plan.paint_by_part(ClassicHudPart::SkillLeftIcon).unwrap();
    let right = plan.paint_by_part(ClassicHudPart::SkillRightIcon).unwrap();
    let attack_icon = assets.skill_icon(ClassicUiSkillIconId::GenericAttack);
    assert_eq!(attack_icon.source(), URect::new(96, 0, 48, 48));
    assert_eq!(
        left.source_crop().unwrap(),
        d2s_bevy::classic::hud::ClassicHudSourceCrop {
            asset: ClassicUiAssetId::SkillIconsGeneric,
            source: URect::new(96, 0, 48, 48),
        }
    );
    assert_eq!(right.source_crop().unwrap(), left.source_crop().unwrap());
    assert_eq!(
        left.rect,
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(ClassicUiLayout::SKILL_LEFT_BUTTON_RECT)
    );
    assert_eq!(
        right.rect,
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(
            ClassicUiLayout::SKILL_RIGHT_BUTTON_RECT
        )
    );
    assert!(
        plan.paint_by_part(ClassicHudPart::SkillRightShutter)
            .is_none()
    );
    assert!(plan.paint_by_part(ClassicHudPart::XpFill).is_none());
    assert!(plan.cooldown.is_none());

    // Text runs: life/mana labels + kills, white font16/font8, black shadow.
    assert_eq!(plan.text_runs.len(), 3);
    let life_run = &plan.text_runs[0];
    assert_eq!(life_run.kind, ClassicHudTextKind::LifeLabel);
    assert_eq!(life_run.text, "Life: 80 / 80");
    assert_eq!(life_run.font, ClassicUiFontKind::Font16);
    assert_eq!(life_run.canvas.x, ClassicUiLayout::LIFE_LABEL_LEFT);
    assert_eq!(life_run.canvas.y, ClassicUiLayout::LIFE_LABEL_TOP);
    assert_eq!(
        life_run.color,
        ClassicHudTint::Palette(assets.text_color(CLASSIC_HUD_TEXT_WHITE).unwrap())
    );
    assert!(life_run.shadow);
    let mana_run = &plan.text_runs[1];
    assert_eq!(mana_run.kind, ClassicHudTextKind::ManaLabel);
    assert_eq!(mana_run.text, "Mana: 35 / 35");
    assert_eq!(
        mana_run.canvas.right().unwrap(),
        ClassicUiLayout::LOGICAL_WIDTH - ClassicUiLayout::MANA_LABEL_RIGHT_INSET
    );
    assert_eq!(mana_run.canvas.y, ClassicUiLayout::MANA_LABEL_TOP);
    let kills_run = &plan.text_runs[2];
    assert_eq!(kills_run.kind, ClassicHudTextKind::Kills);
    assert_eq!(kills_run.text, "0 kills");
    assert_eq!(kills_run.font, ClassicUiFontKind::Font8);
    assert_eq!(kills_run.canvas.y, ClassicUiLayout::RUN_INFO_TOP_INSET);
    assert_eq!(
        kills_run.canvas.right().unwrap(),
        ClassicUiLayout::LOGICAL_WIDTH - ClassicUiLayout::RUN_INFO_RIGHT_INSET
    );
    for run in &plan.text_runs {
        let layout = assets.layout_text(run.font, &run.text).unwrap();
        assert_eq!(run.total_advance, layout.total_advance);
        assert_eq!(run.placements.len(), layout.placements.len());
        for (prepared, source) in run.placements.iter().zip(layout.placements.iter()) {
            assert_eq!(prepared.code, source.code);
            assert_eq!(prepared.pen_x, source.pen_x);
            assert_eq!(prepared.advance, source.advance);
            assert_eq!(prepared.cell_source, source.source);
        }
        assert_eq!(
            run.canvas.width,
            u32::try_from(layout.total_advance).unwrap() + 1,
            "source shadow canvas adds the (+1,+1) pass column"
        );
        assert_eq!(run.canvas.height, assets.font(run.font).height() + 1);
    }

    // Deterministic paint order: non-decreasing layers, unique increasing
    // paint_index/z, bounded z above actors and inside the camera clip.
    for (index, paint) in plan.paint.iter().enumerate() {
        assert_eq!(paint.paint_index, u32::try_from(index).unwrap());
        assert!((paint.z - (500.0 + index as f32 * 0.001)).abs() < f32::EPSILON);
        assert!(paint.z > 50.0);
        assert!(paint.z < 1000.0);
        if index > 0 {
            assert!(paint.layer.order() >= plan.paint[index - 1].layer.order());
        }
    }
    assert!(plan.paint.len() <= MAX_CLASSIC_HUD_PAINT_ITEMS);

    // No mesh/material assets are created when the XP fill width is zero.
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 0);
    assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 0);
}

#[test]
fn playing_hud_selected_skills_life_half_precision_xp_and_unit_cooldowns() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);

    // 152/160 half life -> floor(80 * 152 / 160) = 76 px fill while displayed
    // life is 76 / 80; XP 2/5 -> floor(120 * 2 / 5) = 48 px; kills 7.
    let status = ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        7,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::FireBolt,
            ClassicHudCooldown::new(24_500, 25_500, false).unwrap(),
        )),
    );
    let hud = hud_view_from_status(status, 5);
    let report = apply_classic_hud_frame(app.world_mut(), playing_frame(meta(1, 1), status, hud))
        .expect("valid selected Fire Bolt HUD");
    assert_eq!(report.sprite_count, report.paint_count);
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();

    let life_fill = plan.life_fill.unwrap();
    assert_eq!(life_fill.current_half, 152);
    assert_eq!(life_fill.max_half, 160);
    assert_eq!(life_fill.height_px, 76);
    assert_eq!(
        life_fill.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(30, 507 + 4, 80, 76)
    );
    assert_eq!(life_fill.source, URect::new(0, 4, 80, 76));
    let life_paint = plan.paint_by_part(ClassicHudPart::LifeFill).unwrap();
    assert_eq!(life_paint.rect, life_fill.rect);
    assert_eq!(life_paint.source_crop().unwrap().source, life_fill.source);

    let mana_fill = plan.mana_fill.unwrap();
    assert_eq!(mana_fill.height_px, 80);
    assert_eq!(
        mana_fill.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(690, 508, 80, 80)
    );

    let xp = plan.xp_fill.unwrap();
    assert_eq!(xp.experience, 2);
    assert_eq!(xp.experience_to_next, 5);
    assert_eq!(xp.width_px, 48);
    assert_eq!(
        xp.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(256, 560, 48, 4)
    );
    assert_eq!(xp.top, CLASSIC_HUD_XP_FILL_TOP_RGBA);
    assert_eq!(xp.bottom, CLASSIC_HUD_XP_FILL_BOTTOM_RGBA);
    let xp_paint = plan.paint_by_part(ClassicHudPart::XpFill).unwrap();
    assert_eq!(xp_paint.rect, xp.rect);
    assert_eq!(
        xp_paint.kind,
        ClassicHudPaintKind::VerticalGradient {
            top: CLASSIC_HUD_XP_FILL_TOP_RGBA,
            bottom: CLASSIC_HUD_XP_FILL_BOTTOM_RGBA,
        }
    );

    let left = plan.paint_by_part(ClassicHudPart::SkillLeftIcon).unwrap();
    let right = plan.paint_by_part(ClassicHudPart::SkillRightIcon).unwrap();
    assert_eq!(
        left.source_crop().unwrap(),
        d2s_bevy::classic::hud::ClassicHudSourceCrop {
            asset: ClassicUiAssetId::SkillIconsGeneric,
            source: URect::new(96, 0, 48, 48),
        }
    );
    assert_eq!(
        right.source_crop().unwrap(),
        d2s_bevy::classic::hud::ClassicHudSourceCrop {
            asset: ClassicUiAssetId::SkillIconsSor,
            source: URect::new(0, 0, 48, 48),
        }
    );

    // Exact unit fraction: floor(48 * 24500 / 25500) = 46 px, top-anchored.
    let cooldown = plan.cooldown.unwrap();
    assert_eq!(cooldown.skill, ClassicHudOpeningSkill::FireBolt);
    assert_eq!(cooldown.remaining_units, 24_500);
    assert_eq!(cooldown.recharge_units, 25_500);
    assert!(!cooldown.ready);
    assert_eq!(cooldown.shutter_height_px, 46);
    assert_eq!(
        cooldown.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(635, 552, 48, 46)
    );
    let shutter = plan
        .paint_by_part(ClassicHudPart::SkillRightShutter)
        .unwrap();
    assert_eq!(shutter.rect, cooldown.rect);
    assert_eq!(solid_color_of(shutter), Some(CLASSIC_HUD_SHUTTER_RGBA));

    let run_text = |plan: &PreparedClassicHud, kind: ClassicHudTextKind| {
        plan.text_runs
            .iter()
            .find(|run| run.kind == kind)
            .map(|run| run.text.clone())
            .unwrap()
    };
    assert_eq!(
        run_text(&plan, ClassicHudTextKind::LifeLabel),
        "Life: 76 / 80"
    );
    assert_eq!(
        run_text(&plan, ClassicHudTextKind::ManaLabel),
        "Mana: 35 / 35"
    );
    assert_eq!(run_text(&plan, ClassicHudTextKind::Kills), "7 kills");

    // Switch to Charged Bolt (real frame 4 = (192,0,48,48); 47 px shutter).
    let charged = ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        7,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::ChargedBolt,
            ClassicHudCooldown::new(40_000, 40_800, false).unwrap(),
        )),
    );
    let hud = hud_view_from_status(charged, 5);
    apply_classic_hud_frame(app.world_mut(), playing_frame(meta(2, 2), charged, hud)).unwrap();
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(
        plan.paint_by_part(ClassicHudPart::SkillRightIcon)
            .unwrap()
            .source_crop()
            .unwrap(),
        d2s_bevy::classic::hud::ClassicHudSourceCrop {
            asset: ClassicUiAssetId::SkillIconsSor,
            source: URect::new(192, 0, 48, 48),
        }
    );
    assert_eq!(plan.cooldown.unwrap().shutter_height_px, 47);

    // Ice Bolt frame 6 = (288,0,48,48), ready (0 units) -> no shutter paint.
    let ice = ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        7,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::IceBolt,
            ClassicHudCooldown::new(0, 36_000, true).unwrap(),
        )),
    );
    let hud = hud_view_from_status(ice, 5);
    apply_classic_hud_frame(app.world_mut(), playing_frame(meta(3, 3), ice, hud)).unwrap();
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(
        plan.paint_by_part(ClassicHudPart::SkillRightIcon)
            .unwrap()
            .source_crop()
            .unwrap(),
        d2s_bevy::classic::hud::ClassicHudSourceCrop {
            asset: ClassicUiAssetId::SkillIconsSor,
            source: URect::new(288, 0, 48, 48),
        }
    );
    assert_eq!(plan.cooldown.unwrap().shutter_height_px, 0);
    assert!(plan.cooldown.unwrap().ready);
    assert!(
        plan.paint_by_part(ClassicHudPart::SkillRightShutter)
            .is_none()
    );

    // One remaining unit / 25500 units -> floor(48/25500) = 0 px. The host
    // ceiling tick count (1 tick) is never used as a shutter fraction.
    let nearly_ready = ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        7,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::FireBolt,
            ClassicHudCooldown::new(1, 25_500, false).unwrap(),
        )),
    );
    let hud = hud_view_from_status(nearly_ready, 5);
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(4, 4), nearly_ready, hud),
    )
    .unwrap();
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    let cooldown = plan.cooldown.unwrap();
    assert_eq!(cooldown.remaining_units, 1);
    assert_eq!(cooldown.recharge_units, 25_500);
    assert_eq!(cooldown.shutter_height_px, 0);
    assert!(
        plan.paint_by_part(ClassicHudPart::SkillRightShutter)
            .is_none()
    );

    // Negative ready remaining (host MIN_COOLDOWN_UNITS domain) clamps to 0 px.
    let ready_negative = ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        7,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::FireBolt,
            ClassicHudCooldown::new(-2_000, 25_500, true).unwrap(),
        )),
    );
    let hud = hud_view_from_status(ready_negative, 5);
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(5, 5), ready_negative, hud),
    )
    .unwrap();
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    let cooldown = plan.cooldown.unwrap();
    assert_eq!(cooldown.remaining_units, -2_000);
    assert!(cooldown.ready);
    assert_eq!(cooldown.shutter_height_px, 0);

    // Every apply repainted exactly one root and one sprite set (no stale rows).
    let mut root_query = app.world_mut().query::<&ClassicHudRoot>();
    assert_eq!(root_query.iter(app.world()).count(), 1);
}

#[test]
fn life_fill_uses_exact_half_floor_and_mana_stays_full_globe() {
    let assets = synthetic_ui_assets();
    let cases: [(u32, u32, u32, u32, u32, &str); 6] = [
        // current_half, max_half, fill height, shown current, shown max, label
        (160, 160, 80, 80, 80, "Life: 80 / 80"),
        (152, 160, 76, 76, 80, "Life: 76 / 80"),
        (151, 160, 75, 76, 80, "Life: 76 / 80"),
        (1, 160, 0, 1, 80, "Life: 1 / 80"),
        (0, 160, 0, 0, 80, "Life: 0 / 80"),
        (2, 3, 53, 1, 1, "Life: 1 / 1"),
    ];
    for (index, (current_half, max_half, height, shown_current, shown_max, label)) in
        cases.into_iter().enumerate()
    {
        let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
        let life = ClassicHudLife::new(current_half, max_half).unwrap();
        assert_eq!(life.shown_current(), shown_current);
        assert_eq!(life.shown_max(), shown_max);
        let status = ClassicHudStatus::new(
            life,
            ClassicHudMana::new(35, 35).unwrap(),
            ClassicHudProgress::new(1, 0, 0, 0).unwrap(),
            0,
            ClassicHudSkillStatus::NotLearned,
        );
        let hud = hud_view_from_status(status, 5);
        apply_classic_hud_frame(
            app.world_mut(),
            playing_frame(meta(1 + index as u64, 1), status, hud),
        )
        .unwrap();
        let plan = app
            .world()
            .resource::<ClassicHudRuntime>()
            .current_plan()
            .unwrap()
            .clone();
        let fill: ClassicHudLifeFillPlan = plan.life_fill.unwrap();
        assert_eq!(fill.current_half, current_half);
        assert_eq!(fill.max_half, max_half);
        assert_eq!(fill.height_px, height, "case {index}");
        let expected_y = ClassicUiLayout::LIFE_FILL_RECT.y + 80 - height;
        assert_eq!(fill.rect.y, expected_y);
        assert_eq!(fill.rect.height, height);
        assert_eq!(fill.rect.width, 80);
        assert_eq!(fill.source.y, 80 - height);
        assert_eq!(fill.source.height, height);
        if height == 0 {
            assert!(plan.paint_by_part(ClassicHudPart::LifeFill).is_none());
        } else {
            assert!(plan.paint_by_part(ClassicHudPart::LifeFill).is_some());
        }
        let life_run = plan
            .text_runs
            .iter()
            .find(|run| run.kind == ClassicHudTextKind::LifeLabel)
            .unwrap();
        assert_eq!(life_run.text, label, "case {index}");

        // Validated full ordinary mana globe is always 80 px / 100%, never
        // empty or zero.
        let mana_fill = plan.mana_fill.unwrap();
        assert_eq!(mana_fill.current, 35);
        assert_eq!(mana_fill.max, 35);
        assert_eq!(mana_fill.height_px, 80);
        assert_eq!(
            mana_fill.rect,
            d2s_bevy::classic::hud::ClassicHudRect::new(690, 508, 80, 80)
        );
        assert_eq!(mana_fill.source, URect::new(0, 0, 80, 80));
        let mana_run = plan
            .text_runs
            .iter()
            .find(|run| run.kind == ClassicHudTextKind::ManaLabel)
            .unwrap();
        assert_eq!(mana_run.text, "Mana: 35 / 35");
    }
}

// ---------------------------------------------------------------------------
// Opening hand tests
// ---------------------------------------------------------------------------

#[test]
fn opening_first_hand_modal_geometry_glyphs_icons_and_opaque_description() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = status_full_unlearned();
    let frame = opening_frame(meta(1, 1), status, canonical_offers(), canonical_choices());
    let report = apply_classic_hud_frame(app.world_mut(), frame).expect("canonical first hand");
    assert_eq!(report.screen, ClassicHudScreenKind::OpeningFirstHand);
    assert_eq!(report.opening_card_count, 3);
    assert!(report.sprite_count > 0);

    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(plan.cards.len(), 3);
    assert_eq!(plan.opening_modal_height, Some(222));
    assert!(plan.opening_modal_height.unwrap() <= ClassicUiLayout::OPENING_MODAL_MAX_HEIGHT);
    assert!(plan.xp_fill.is_none());
    assert!(plan.kills.is_none());
    assert!(plan.experience_to_next.is_none());
    // Panel + orbs + Attack skill buttons stay visible under/above the
    // overlay; globe labels/kills/XP fill are hidden/omitted on this screen.
    assert!(plan.paint_by_part(ClassicHudPart::ControlPanel).is_some());
    assert!(plan.paint_by_part(ClassicHudPart::LifeFill).is_some());
    assert!(plan.paint_by_part(ClassicHudPart::ManaFill).is_some());
    assert!(plan.paint_by_part(ClassicHudPart::SkillLeftIcon).is_some());
    assert!(plan.paint_by_part(ClassicHudPart::SkillRightIcon).is_some());
    assert!(plan.paint_by_part(ClassicHudPart::XpFill).is_none());
    for run in &plan.text_runs {
        assert!(
            !matches!(
                run.kind,
                ClassicHudTextKind::LifeLabel
                    | ClassicHudTextKind::ManaLabel
                    | ClassicHudTextKind::Kills
            ),
            "covered HUD labels/kills must not render in the opening overlay"
        );
    }

    // Full-screen dim + card background colours from the source CSS.
    let dim = plan.paint_by_part(ClassicHudPart::OverlayDim).unwrap();
    assert_eq!(
        dim.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(0, 0, 800, 600)
    );
    assert_eq!(solid_color_of(dim), Some(CLASSIC_HUD_OVERLAY_DIM_RGBA));
    assert!(dim.layer == ClassicHudLayer::OverlayDim);

    // Heading "Level Up" in font42 with source pixels and (+1,+1) shadow.
    let heading = plan
        .text_runs
        .iter()
        .find(|run| run.kind == ClassicHudTextKind::OpeningHeading)
        .unwrap();
    assert_eq!(heading.text, CLASSIC_HUD_OPENING_HEADING);
    assert_eq!(heading.font, ClassicUiFontKind::Font42);
    assert!(heading.shadow);
    assert_eq!(heading.color, ClassicHudTint::Source);
    let heading_layout = assets
        .font(ClassicUiFontKind::Font42)
        .layout_ascii("Level Up")
        .unwrap();
    assert_eq!(heading.total_advance, heading_layout.total_advance);
    assert_eq!(
        heading.canvas.width,
        u32::try_from(heading_layout.total_advance).unwrap() + 1
    );
    assert_eq!(heading.canvas.height, 41 + 1);
    assert_eq!(heading.canvas.y, ClassicUiLayout::OPENING_MODAL_Y);
    let expected_heading_x = ClassicUiLayout::OPENING_MODAL_X
        + (ClassicUiLayout::OPENING_MODAL_WIDTH - heading.canvas.width) / 2;
    assert_eq!(heading.canvas.x, expected_heading_x);

    let gold = assets.text_color(CLASSIC_HUD_TEXT_GOLD).unwrap();
    let magic = assets.text_color(CLASSIC_HUD_TEXT_MAGIC).unwrap();
    assert_eq!(gold, ClassicUiRgba::rgb(199, 179, 119));
    assert_eq!(magic, ClassicUiRgba::rgb(105, 105, 255), "magic is #6969ff");
    let white = assets.text_color(CLASSIC_HUD_TEXT_WHITE).unwrap();
    assert_eq!(white, ClassicUiRgba::rgb(255, 255, 255));

    let expected_icons = [
        (
            ClassicHudOpeningSkill::FireBolt,
            URect::new(0, 0, 48, 48),
            0x0201u16,
        ),
        (
            ClassicHudOpeningSkill::ChargedBolt,
            URect::new(192, 0, 48, 48),
            0x0202,
        ),
        (
            ClassicHudOpeningSkill::IceBolt,
            URect::new(288, 0, 48, 48),
            0x0203,
        ),
    ];
    for (index, card) in plan.cards.iter().enumerate() {
        let expected_y = 60 + index as u32 * (56 + 4);
        assert_eq!(card.index, index as u8);
        assert_eq!(card.rect.x, ClassicUiLayout::OPENING_MODAL_X);
        assert_eq!(card.rect.y, expected_y);
        assert_eq!(card.rect.width, ClassicUiLayout::OPENING_MODAL_WIDTH);
        assert_eq!(card.rect.height, 56);
        assert_eq!(card.level, 1);
        assert_eq!(
            card.key_origin,
            (16 + 1 + 8, expected_y + 4 + (48 - 16) / 2)
        );
        assert_eq!(
            card.icon_rect,
            d2s_bevy::classic::hud::ClassicHudRect::new(16 + 9 + 10 + 8, expected_y + 4, 48, 48)
        );
        assert_eq!(
            card.lines_rect,
            d2s_bevy::classic::hud::ClassicHudRect::new(
                16 + 9 + 10 + 8 + 48 + 8,
                expected_y + 11,
                280,
                34
            )
        );
        assert_eq!(card.skill, expected_icons[index].0);
        assert_eq!(card.icon_source, ClassicUiAssetId::SkillIconsSor);
        assert_eq!(card.icon_crop, expected_icons[index].1);
        assert_eq!(card.description_text_id, expected_icons[index].2);
        assert!(
            !card.description_rendered,
            "opaque description text stays unrendered"
        );

        let background = plan
            .paint_by_part(ClassicHudPart::OpeningCardBackground(index as u8))
            .unwrap();
        assert_eq!(background.rect, card.rect);
        assert_eq!(
            solid_color_of(background),
            Some(CLASSIC_HUD_CARD_BACKGROUND_RGBA)
        );
        let icon = plan
            .paint_by_part(ClassicHudPart::OpeningCardIcon(index as u8))
            .unwrap();
        assert_eq!(icon.rect, card.icon_rect);
        assert_eq!(
            icon.source_crop().unwrap(),
            d2s_bevy::classic::hud::ClassicHudSourceCrop {
                asset: ClassicUiAssetId::SkillIconsSor,
                source: expected_icons[index].1,
            }
        );

        let key_run = &plan.text_runs[usize::from(card.key_run)];
        assert_eq!(
            key_run.kind,
            ClassicHudTextKind::OpeningCardKey(index as u8)
        );
        assert_eq!(key_run.text, (index + 1).to_string());
        assert_eq!(key_run.font, ClassicUiFontKind::Font16);
        assert_eq!(key_run.color, ClassicHudTint::Palette(gold));
        assert!(!key_run.shadow);
        assert_eq!((key_run.canvas.x, key_run.canvas.y), card.key_origin);

        let title_run = &plan.text_runs[usize::from(card.title_run)];
        assert_eq!(
            title_run.kind,
            ClassicHudTextKind::OpeningCardTitle(index as u8)
        );
        assert_eq!(title_run.text, expected_icons[index].0.name());
        assert_eq!(title_run.font, ClassicUiFontKind::Font16);
        assert_eq!(title_run.color, ClassicHudTint::Palette(magic));
        assert!(!title_run.shadow);
        assert_eq!(title_run.canvas.y, card.lines_rect.y);
        let title_layout = assets
            .font(ClassicUiFontKind::Font16)
            .layout_ascii(title_run.text.as_str())
            .unwrap();
        assert_eq!(
            title_run.canvas.x,
            card.lines_rect.x
                + (card.lines_rect.width - u32::try_from(title_layout.total_advance).unwrap()) / 2
        );

        let brief_run = &plan.text_runs[usize::from(card.brief_run)];
        assert_eq!(
            brief_run.kind,
            ClassicHudTextKind::OpeningCardBrief(index as u8)
        );
        assert_eq!(brief_run.text, CLASSIC_HUD_OPENING_NEW_SKILL_BRIEF);
        assert_eq!(brief_run.font, ClassicUiFontKind::Font16);
        assert_eq!(brief_run.color, ClassicHudTint::Palette(white));
        assert!(!brief_run.shadow);
        assert_eq!(brief_run.canvas.y, card.lines_rect.y + 16 + 2);
    }
    assert_eq!(plan.cards[2].rect.bottom().unwrap(), 236);
    assert!(
        plan.cards[2].rect.bottom().unwrap()
            <= ClassicUiLayout::OPENING_MODAL_Y + ClassicUiLayout::OPENING_MODAL_MAX_HEIGHT
    );
    assert!(plan.cards[2].rect.bottom().unwrap() <= ClassicUiLayout::CONTROL_PANEL_RECT.y);

    // Only the heading carries a black shadow pass; card text has none, and
    // no description/synergy/action text exists anywhere in the plan.
    let shadow_paints: Vec<_> = plan
        .paint
        .iter()
        .filter(|paint| {
            matches!(
                paint.part,
                ClassicHudPart::TextGlyph {
                    pass: ClassicHudTextPass::Shadow,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(shadow_paints.len(), heading.placements.len());
    for paint in &shadow_paints {
        assert_eq!(paint.layer, ClassicHudLayer::OpeningTextShadow);
        assert_eq!(
            match &paint.kind {
                ClassicHudPaintKind::SourceSprite { tint, .. } => *tint,
                _ => panic!("glyph shadow must be a source sprite"),
            },
            ClassicHudTint::Palette(ClassicUiRgba::new(0, 0, 0, 255))
        );
    }
    let heading_main: Vec<_> = plan
        .paint
        .iter()
        .filter(|paint| matches!(paint.part, ClassicHudPart::TextGlyph { run, pass: ClassicHudTextPass::Main, .. } if run == 0))
        .collect();
    assert_eq!(heading_main.len(), heading.placements.len());
    for paint in heading_main {
        assert_eq!(paint.layer, ClassicHudLayer::OpeningText);
        assert_eq!(
            match &paint.kind {
                ClassicHudPaintKind::SourceSprite { tint, .. } => *tint,
                _ => panic!("glyph main must be a source sprite"),
            },
            ClassicHudTint::Source
        );
    }
    let mut texts: Vec<String> = plan.text_runs.iter().map(|run| run.text.clone()).collect();
    texts.sort();
    let mut expected_texts = vec![
        "Level Up".to_string(),
        "1".to_string(),
        "2".to_string(),
        "3".to_string(),
        "Fire Bolt".to_string(),
        "Charged Bolt".to_string(),
        "Ice Bolt".to_string(),
        "New skill".to_string(),
        "New skill".to_string(),
        "New skill".to_string(),
    ];
    expected_texts.sort();
    assert_eq!(texts, expected_texts);
    assert!(
        plan.text_runs
            .iter()
            .all(|run| !run.text.contains("Fire Bolt -")
                && !run.text.contains("synergy")
                && !run.text.contains("Reroll")),
        "no invented card description/synergy/action text"
    );

    // Layer ordering: dim < card backgrounds < icons < opening shadow/text <
    // control panel above the dashed overlay layer.
    for pair in plan.paint.windows(2) {
        assert!(pair[1].layer.order() >= pair[0].layer.order());
    }
    let dim_index = dim.paint_index;
    let panel_index = plan
        .paint_by_part(ClassicHudPart::ControlPanel)
        .unwrap()
        .paint_index;
    assert!(panel_index > dim_index);
    // No state-changing button parts exist.
    assert!(!plan.paint.iter().any(|paint| matches!(
        paint.kind,
        ClassicHudPaintKind::SolidColor { .. }
    ) && paint.part != ClassicHudPart::OverlayDim
        && !matches!(paint.part, ClassicHudPart::OpeningCardBackground(_))));
}

#[test]
fn opening_hand_and_view_mismatches_fail_closed_without_stale_entities() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = status_full_unlearned();
    let hud = hud_view_from_status(status, 5);
    apply_classic_hud_frame(app.world_mut(), playing_frame(meta(1, 1), status, hud)).unwrap();
    let images_before = app.world().resource::<Assets<Image>>().len();
    assert_eq!(images_before, 10);

    let check_err = |app: &mut App,
                     frame: ClassicHudAcceptedFrame,
                     predicate: fn(&ClassicHudError) -> bool| {
        let error = apply_classic_hud_frame(app.world_mut(), frame).expect_err("frame must fail");
        assert!(predicate(&error), "unexpected error: {error}");
        assert_hud_cleared(app, images_before);
        assert!(
            app.world()
                .resource::<ClassicHudRuntime>()
                .last_error()
                .is_some()
        );
    };

    // Explicit unsupported non-opening level-up offer is never mapped to the
    // opening hand.
    let m = meta(2, 2);
    check_err(
        &mut app,
        ClassicHudAcceptedFrame::new(
            m,
            status,
            opening_ui(m, Vec::new()),
            ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp,
        ),
        |error| matches!(error, ClassicHudError::UnsupportedNonOpeningLevelUp),
    );
    // LevelUp screen without paired facts is never guessed from offers.
    check_err(
        &mut app,
        ClassicHudAcceptedFrame::new(
            meta(3, 3),
            status,
            opening_ui(meta(3, 3), canonical_offers()),
            ClassicHudOpeningOffer::NotDisplayed,
        ),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningOfferMismatch {
                    screen: "level_up",
                    offer: "not_displayed"
                }
            )
        },
    );
    // A HUD playing screen cannot carry opening first-pick facts.
    let m = meta(4, 4);
    let hud_frame = playing_frame(m, status, hud_view_from_status(status, 5));
    let hud_ui = hud_frame.ui().clone();
    check_err(
        &mut app,
        ClassicHudAcceptedFrame::new(
            m,
            status,
            hud_ui,
            ClassicHudOpeningOffer::OpeningFirstPick(canonical_choices()),
        ),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningOfferMismatch {
                    screen: "hud",
                    offer: "opening_first_pick"
                }
            )
        },
    );

    // Reordered card choices.
    let swapped = vec![
        ClassicHudOpeningChoice::new(0, ClassicHudOpeningSkill::ChargedBolt, 1),
        ClassicHudOpeningChoice::new(1, ClassicHudOpeningSkill::FireBolt, 1),
        ClassicHudOpeningChoice::new(2, ClassicHudOpeningSkill::IceBolt, 1),
    ];
    check_err(
        &mut app,
        opening_frame(meta(5, 5), status, canonical_offers(), swapped),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningChoiceSkill {
                    position: 0,
                    expected: "Fire Bolt",
                    found: "Charged Bolt"
                }
            )
        },
    );
    // Wrong card index.
    let wrong_index = vec![
        ClassicHudOpeningChoice::new(1, ClassicHudOpeningSkill::FireBolt, 1),
        ClassicHudOpeningChoice::new(0, ClassicHudOpeningSkill::ChargedBolt, 1),
        ClassicHudOpeningChoice::new(2, ClassicHudOpeningSkill::IceBolt, 1),
    ];
    check_err(
        &mut app,
        opening_frame(meta(6, 6), status, canonical_offers(), wrong_index),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningChoiceIndex {
                    position: 0,
                    index: 1
                }
            )
        },
    );
    // Non-level-1 opening choice (never canonical first hand).
    let wrong_level = vec![
        ClassicHudOpeningChoice::new(0, ClassicHudOpeningSkill::FireBolt, 2),
        ClassicHudOpeningChoice::new(1, ClassicHudOpeningSkill::ChargedBolt, 1),
        ClassicHudOpeningChoice::new(2, ClassicHudOpeningSkill::IceBolt, 1),
    ];
    check_err(
        &mut app,
        opening_frame(meta(7, 7), status, canonical_offers(), wrong_level),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningChoiceLevel {
                    position: 0,
                    level: 2
                }
            )
        },
    );
    // Duplicate/missing card count.
    let short_choices = vec![
        ClassicHudOpeningChoice::new(0, ClassicHudOpeningSkill::FireBolt, 1),
        ClassicHudOpeningChoice::new(1, ClassicHudOpeningSkill::ChargedBolt, 1),
    ];
    let short_offers = canonical_offers()[..2].to_vec();
    check_err(
        &mut app,
        opening_frame(meta(8, 8), status, short_offers, short_choices),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningHandLength {
                    found: 2,
                    expected: 3
                }
            )
        },
    );
    // Offers/choices count mismatch.
    check_err(
        &mut app,
        opening_frame(
            meta(9, 9),
            status,
            canonical_offers()[..2].to_vec(),
            canonical_choices(),
        ),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningOffersLength {
                    found: 2,
                    expected: 3
                }
            )
        },
    );

    // Accepted semantic offer fields must agree with the canonical host
    // mapping (unknown/zero visual id is never reused as a default skill).
    let mut bug_visual = canonical_offers();
    bug_visual[0].visual = VisualIdView(0);
    check_err(
        &mut app,
        opening_frame(meta(10, 10), status, bug_visual, canonical_choices()),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningViewMismatch {
                    card: 0,
                    field: "visual"
                }
            )
        },
    );
    let mut bug_variant = canonical_offers();
    bug_variant[1].variant = 0;
    check_err(
        &mut app,
        opening_frame(meta(11, 11), status, bug_variant, canonical_choices()),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningViewMismatch {
                    card: 1,
                    field: "variant"
                }
            )
        },
    );
    let mut bug_title = canonical_offers();
    bug_title[2].title = UiTextIdView(0x0101);
    check_err(
        &mut app,
        opening_frame(meta(12, 12), status, bug_title, canonical_choices()),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningViewMismatch {
                    card: 2,
                    field: "title"
                }
            )
        },
    );
    let mut bug_description = canonical_offers();
    bug_description[0].description = UiTextIdView(0);
    check_err(
        &mut app,
        opening_frame(meta(13, 13), status, bug_description, canonical_choices()),
        |error| {
            matches!(
                error,
                ClassicHudError::OpeningViewMismatch {
                    card: 0,
                    field: "description"
                }
            )
        },
    );

    // Canonical first hand paired with an already-known skill or pending
    // level-up is contradictory.
    let known = ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 0, 0, 0).unwrap(),
        0,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::FireBolt,
            ClassicHudCooldown::new(0, 25_500, true).unwrap(),
        )),
    );
    check_err(
        &mut app,
        opening_frame(meta(14, 14), known, canonical_offers(), canonical_choices()),
        |error| matches!(error, ClassicHudError::InconsistentOpeningHand { .. }),
    );
    let pending = ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(2, 5, 0, 1).unwrap(),
        0,
        ClassicHudSkillStatus::NotLearned,
    );
    check_err(
        &mut app,
        opening_frame(
            meta(15, 15),
            pending,
            canonical_offers(),
            canonical_choices(),
        ),
        |error| matches!(error, ClassicHudError::InconsistentOpeningHand { .. }),
    );

    // A newer valid frame recovers after all of these rejections.
    let recover = opening_frame(
        meta(16, 16),
        status,
        canonical_offers(),
        canonical_choices(),
    );
    let report = apply_classic_hud_frame(app.world_mut(), recover).expect("valid recovery frame");
    assert_eq!(report.screen, ClassicHudScreenKind::OpeningFirstHand);
    assert_eq!(
        app.world().resource::<ClassicHudRuntime>().last_error(),
        None
    );
    assert!(sprite_count(&mut app) > 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), images_before);
}

// ---------------------------------------------------------------------------
// Status domain / view consistency tests
// ---------------------------------------------------------------------------

#[test]
fn status_constructors_and_hud_view_consistency_fail_closed() {
    assert!(matches!(
        ClassicHudLife::new(161, 160),
        Err(ClassicHudError::InvalidLife { .. })
    ));
    assert!(matches!(
        ClassicHudLife::new(0, 0),
        Err(ClassicHudError::InvalidLife { .. })
    ));
    assert!(matches!(
        ClassicHudLife::new(1, 1),
        Err(ClassicHudError::InvalidLife { .. })
    ));
    let odd = ClassicHudLife::new(3, 3).unwrap();
    assert_eq!((odd.shown_current(), odd.shown_max()), (1, 1));

    assert!(matches!(
        ClassicHudMana::new(34, 35),
        Err(ClassicHudError::ManaNotFull {
            current: 34,
            max: 35
        })
    ));
    assert!(matches!(
        ClassicHudMana::new(0, 0),
        Err(ClassicHudError::InvalidMana { .. })
    ));
    assert!(ClassicHudMana::new(35, 35).is_ok());

    assert!(matches!(
        ClassicHudProgress::new(0, 0, 0, 0),
        Err(ClassicHudError::InvalidProgress { .. })
    ));
    assert!(matches!(
        ClassicHudProgress::new(1, 0, 1, 0),
        Err(ClassicHudError::InvalidProgress { .. })
    ));
    assert!(matches!(
        ClassicHudProgress::new(1, 1, 0, 1),
        Err(ClassicHudError::InvalidProgress { .. })
    ));
    assert!(ClassicHudProgress::new(2, 5, 2, 1).is_ok());

    assert!(matches!(
        ClassicHudCooldown::new(0, 0, true),
        Err(ClassicHudError::InvalidRecharge { recharge_units: 0 })
    ));
    assert!(matches!(
        ClassicHudCooldown::new(-1, 0, true),
        Err(ClassicHudError::InvalidRecharge { .. })
    ));
    assert!(matches!(
        ClassicHudCooldown::new(30_000, 25_500, false),
        Err(ClassicHudError::InvalidCooldown { .. })
    ));
    assert!(matches!(
        ClassicHudCooldown::new(0, 1_000, false),
        Err(ClassicHudError::InconsistentReadyFlag {
            remaining_units: 0,
            ready: false
        })
    ));
    assert!(matches!(
        ClassicHudCooldown::new(1, 1_000, true),
        Err(ClassicHudError::InconsistentReadyFlag {
            remaining_units: 1,
            ready: true
        })
    ));
    assert!(ClassicHudCooldown::new(-5, 1_000, true).unwrap().ready());
    assert_eq!(
        ClassicHudCooldown::new(-5, 1_000, true)
            .unwrap()
            .shutter_height_px(),
        0
    );
    assert_eq!(
        ClassicHudCooldown::new(500, 1_000, false)
            .unwrap()
            .shutter_height_px(),
        24
    );

    // A missing/invalid frame meta or revision mismatch is rejected before
    // any asset mutation.
    assert!(matches!(
        ClassicHudFrameMeta::new(
            SnapshotId::new(SessionId(1), GenerationId(1), 0),
            Tick(0),
            0
        ),
        Err(ClassicHudError::InvalidFrameMeta { .. })
    ));
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = status_full_unlearned();
    let mismatched = ClassicHudAcceptedFrame::new(
        meta(1, 5),
        status,
        UiSnapshotView::from_semantic(
            4,
            UiScreenSemanticView::Hud(hud_view_from_status(status, 5)),
        ),
        ClassicHudOpeningOffer::NotDisplayed,
    );
    let error =
        apply_classic_hud_frame(app.world_mut(), mismatched).expect_err("revision mismatch");
    assert!(matches!(
        error,
        ClassicHudError::UiRevisionMismatch { meta: 5, ui: 4 }
    ));
    assert_hud_cleared(&mut app, 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);

    // Valid frame, then every HudUiView field inconsistency clears the HUD.
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(1, 1), status, hud_view_from_status(status, 5)),
    )
    .unwrap();
    let images_before = app.world().resource::<Assets<Image>>().len();
    assert_eq!(images_before, 10);

    let variants: Vec<(&'static str, HudUiView)> = vec![
        (
            "kills",
            HudUiView {
                kills: 1,
                ..hud_view_from_status(status, 5)
            },
        ),
        (
            "level",
            HudUiView {
                level: 2,
                ..hud_view_from_status(status, 5)
            },
        ),
        (
            "experience",
            HudUiView {
                experience: 1,
                ..hud_view_from_status(status, 5)
            },
        ),
        (
            "life",
            HudUiView {
                life: 79,
                ..hud_view_from_status(status, 5)
            },
        ),
        (
            "max_life",
            HudUiView {
                max_life: 81,
                ..hud_view_from_status(status, 5)
            },
        ),
        (
            "mana",
            HudUiView {
                mana: 34,
                ..hud_view_from_status(status, 5)
            },
        ),
        (
            "max_mana",
            HudUiView {
                max_mana: 34,
                ..hud_view_from_status(status, 5)
            },
        ),
    ];
    for (index, (field, hud)) in variants.into_iter().enumerate() {
        let seq = 2 + index as u64;
        check_hud_view_failure(
            &mut app,
            meta(seq, seq),
            status,
            hud,
            images_before,
            |error| matches!(error, ClassicHudError::HudViewMismatch { field: f } if *f == field),
        );
    }
    // Zero / unevidenced experience threshold and experience > threshold.
    check_hud_view_failure(
        &mut app,
        meta(20, 20),
        status,
        HudUiView {
            experience_to_next: 0,
            ..hud_view_from_status(status, 5)
        },
        images_before,
        |error| {
            matches!(
                error,
                ClassicHudError::UnsupportedExperienceToNext { value: 0 }
            )
        },
    );
    let status_with_xp = ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 6, 6, 0).unwrap(),
        0,
        ClassicHudSkillStatus::NotLearned,
    );
    check_hud_view_failure(
        &mut app,
        meta(21, 21),
        status_with_xp,
        HudUiView {
            experience_to_next: 5,
            ..hud_view_from_status(status_with_xp, 5)
        },
        images_before,
        |error| {
            matches!(
                error,
                ClassicHudError::HudViewMismatch {
                    field: "experience_to_next"
                }
            )
        },
    );
    // Pending level-up presented as HUD playing: rejected, never replaced by 0.
    let pending = ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(2, 5, 0, 1).unwrap(),
        0,
        ClassicHudSkillStatus::NotLearned,
    );
    let pending_hud = HudUiView {
        level: 2,
        ..hud_view_from_status(pending, 5)
    };
    check_hud_view_failure(
        &mut app,
        meta(22, 22),
        pending,
        pending_hud,
        images_before,
        |error| matches!(error, ClassicHudError::PendingLevelUpOnHud { pending: 1 }),
    );

    // Recovery after all rejections with a valid newer frame.
    let report = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(23, 23), status, hud_view_from_status(status, 5)),
    )
    .expect("valid recovery frame");
    assert_eq!(report.screen, ClassicHudScreenKind::PlayingHud);
    assert!(sprite_count(&mut app) > 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), images_before);
    assert_eq!(
        app.world().resource::<ClassicHudRuntime>().last_error(),
        None
    );
}

fn check_hud_view_failure(
    app: &mut App,
    meta: ClassicHudFrameMeta,
    status: ClassicHudStatus,
    hud: HudUiView,
    images_before: usize,
    predicate: impl FnOnce(&ClassicHudError) -> bool,
) {
    let error = apply_classic_hud_frame(app.world_mut(), playing_frame(meta, status, hud))
        .expect_err("inconsistent HUD view must fail");
    assert!(predicate(&error), "unexpected error: {error}");
    assert_hud_cleared(app, images_before);
    assert!(
        app.world()
            .resource::<ClassicHudRuntime>()
            .last_error()
            .is_some()
    );
}

// ---------------------------------------------------------------------------
// Identity / lifecycle / asset tests
// ---------------------------------------------------------------------------

#[test]
fn stale_frames_ui_revisions_and_reset_recovery() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = status_with_xp_two();
    let hud = hud_view_from_status(status, 5); // XP width 48 creates gradient assets

    let first = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta_in(1, 1, 2, 2, 2), status, hud),
    )
    .unwrap();
    assert_eq!(first.screen, ClassicHudScreenKind::PlayingHud);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
    assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 1);

    // Older sequence, tick and UI revision all fail typed and clear stale HUD.
    let stale_seq = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta_in(1, 1, 1, 1, 1), status, hud),
    )
    .expect_err("older sequence");
    assert!(matches!(stale_seq, ClassicHudError::StaleFrame { .. }));
    assert_hud_cleared(&mut app, 10);

    // Same sequence with a different tick or UI revision is inconsistent.
    let same_seq = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta_in(1, 1, 2, 4, 2), status, hud),
    )
    .expect_err("same seq different tick");
    assert!(matches!(
        same_seq,
        ClassicHudError::InconsistentFrameIdentity { .. }
    ));
    assert_hud_cleared(&mut app, 10);

    // Newer sequence with a regressed tick or UI revision fails.
    let tick_regress = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(1, 1, 3, 1, 3),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .expect_err("tick regression");
    assert!(matches!(tick_regress, ClassicHudError::StaleFrame { .. }));
    let rev_regress = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(1, 1, 4, 4, 1),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .expect_err("UI revision regression");
    assert!(matches!(
        rev_regress,
        ClassicHudError::StaleUiRevision {
            accepted: 2,
            found: 1
        }
    ));
    assert_hud_cleared(&mut app, 10);

    // Identical identity is accepted idempotently (same layout, same assets).
    let idempotent = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta_in(1, 1, 2, 2, 2), status, hud),
    )
    .expect("idempotent apply");
    assert_eq!(idempotent.paint_count, first.paint_count);
    assert_eq!(idempotent.sprite_count, first.sprite_count);
    assert_eq!(collect_nodes(&mut app).len(), idempotent.sprite_count);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
    assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 1);

    // Newer accepted frame, then new generation resets per-generation seq;
    // generation regression is stale.
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(1, 1, 3, 3, 3),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .unwrap();
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(1, 2, 1, 1, 1),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .unwrap();
    let gen_regress = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(1, 1, 9, 9, 9),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .expect_err("generation regression");
    assert!(matches!(gen_regress, ClassicHudError::StaleFrame { .. }));
    assert_hud_cleared(&mut app, 10);

    // A new session is a fresh stream and is accepted.
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(2, 1, 1, 0, 0),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .unwrap();

    // clear keeps cached page images but removes entities.
    let clear = clear_classic_hud(app.world_mut()).unwrap();
    assert!(clear.despawned_entities > 0);
    assert_eq!(sprite_count(&mut app), 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
    assert!(
        app.world()
            .resource::<ClassicHudRuntime>()
            .page_assets()
            .is_some()
    );
    let reused = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(2, 1, 2, 1, 1),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .unwrap();
    assert_eq!(reused.page_image_count, 10);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);

    // Full reset releases every image/mesh/material asset and clears identity;
    // an old sequence number is accepted again on the fresh stream.
    let reset = reset_classic_hud(app.world_mut()).unwrap();
    assert!(reset.despawned_entities > 0);
    assert_eq!(reset.removed_images, 10);
    assert_eq!(reset.removed_meshes, 1);
    assert_eq!(reset.removed_materials, 1);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 0);
    assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 0);
    assert!(
        app.world()
            .resource::<ClassicHudRuntime>()
            .page_assets()
            .is_none()
    );
    assert_eq!(
        app.world().resource::<ClassicHudRuntime>().last_accepted(),
        None
    );
    assert_eq!(hud_entity_count(&mut app), 0);
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(
            meta_in(1, 1, 1, 1, 1),
            status,
            hud_view_from_status(status, 5),
        ),
    )
    .unwrap();
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
}

#[test]
fn asset_bindings_duplicates_missing_invalid_and_crop_bounds() {
    let assets = synthetic_ui_assets();

    // Descriptors reject wrong dimensions/RGBA length before any image.
    let texture = assets.texture(ClassicUiAssetId::Life);
    let valid = ClassicHudPageDescriptor::from_texture(texture).unwrap();
    assert_eq!(valid.id(), ClassicUiAssetId::Life);
    assert_eq!(valid.size(), PixelSize::new(80, 80));
    assert_eq!(valid.rgba_len(), 80 * 80 * 4);
    assert_eq!(valid.path(), ClassicUiAssetId::Life.path());
    assert_eq!(valid.source_sha256(), texture.source_sha256());
    assert_eq!(valid.source_sha256_hex(), texture.source_sha256_hex());
    assert!(matches!(
        ClassicHudPageDescriptor::new(ClassicUiAssetId::Life, 79, 80, 80 * 80 * 4, 1, [0; 32]),
        Err(ClassicHudError::AssetDimensionMismatch { .. })
    ));
    assert!(matches!(
        ClassicHudPageDescriptor::new(ClassicUiAssetId::Life, 80, 80, 80 * 80 * 4 - 1, 1, [0; 32]),
        Err(ClassicHudError::AssetBufferMismatch { .. })
    ));
    assert!(matches!(
        ClassicHudPageDescriptor::new(ClassicUiAssetId::Life, 80, 80, 80 * 80 * 4, 0, [0; 32]),
        Err(ClassicHudError::InvalidAsset { .. })
    ));

    let all_descriptors: Vec<_> = ClassicUiAssetId::ALL
        .iter()
        .map(|id| ClassicHudPageDescriptor::from_texture(assets.texture(*id)).unwrap())
        .collect();
    let set = ClassicHudPageSet::from_descriptors(all_descriptors.clone()).unwrap();
    assert_eq!(set.len(), 10);
    assert!(!set.is_empty());
    for id in ClassicUiAssetId::ALL {
        assert_eq!(set.page(id).unwrap().id(), id);
    }

    // Duplicate id is explicit.
    let mut duplicate = all_descriptors.clone();
    duplicate.push(valid.clone());
    assert!(matches!(
        ClassicHudPageSet::from_descriptors(duplicate),
        Err(ClassicHudError::DuplicateAsset {
            id: ClassicUiAssetId::Life
        })
    ));
    // Missing asset id is explicit.
    let mut missing = all_descriptors.clone();
    missing.retain(|descriptor| descriptor.id() != ClassicUiAssetId::Font42);
    assert!(matches!(
        ClassicHudPageSet::from_descriptors(missing),
        Err(ClassicHudError::MissingAsset {
            id: ClassicUiAssetId::Font42
        })
    ));

    // Out-of-bounds sheet/font crops fail typed (zero dimension too).
    let font_page = ClassicUiAssetId::Font16.expected_size();
    validate_classic_hud_crop(
        ClassicUiAssetId::Font16,
        URect::new(210, 0, 14, 16),
        font_page,
    )
    .unwrap();
    assert!(matches!(
        validate_classic_hud_crop(
            ClassicUiAssetId::Font16,
            URect::new(211, 0, 14, 16),
            font_page
        ),
        Err(ClassicHudError::CropOutOfBounds { .. })
    ));
    assert!(matches!(
        validate_classic_hud_crop(
            ClassicUiAssetId::Font16,
            URect::new(0, 241, 14, 16),
            font_page
        ),
        Err(ClassicHudError::CropOutOfBounds { .. })
    ));
    let sor_page = ClassicUiAssetId::SkillIconsSor.expected_size();
    assert!(matches!(
        validate_classic_hud_crop(
            ClassicUiAssetId::SkillIconsSor,
            URect::new(480, 0, 48, 48),
            sor_page
        ),
        Err(ClassicHudError::CropOutOfBounds { .. })
    ));
    let generic_page = ClassicUiAssetId::SkillIconsGeneric.expected_size();
    assert!(matches!(
        validate_classic_hud_crop(
            ClassicUiAssetId::SkillIconsGeneric,
            URect::new(432, 97, 48, 48),
            generic_page
        ),
        Err(ClassicHudError::CropOutOfBounds { .. })
    ));
    assert!(matches!(
        validate_classic_hud_crop(
            ClassicUiAssetId::SkillIconsGeneric,
            URect::new(0, 0, 48, 0),
            generic_page
        ),
        Err(ClassicHudError::CropOutOfBounds { .. })
    ));

    // The image preparation function adds exactly ten images and release
    // removes all of them (no orphan assets).
    let mut images = Assets::<Image>::default();
    let handles = prepare_classic_hud_page_images(&assets, &mut images).unwrap();
    assert_eq!(handles.len(), 10);
    assert_eq!(images.len(), 10);
    for id in ClassicUiAssetId::ALL {
        let handle = handles.image(id).unwrap();
        let image = images.get(handle).unwrap();
        let texture = assets.texture(id);
        assert_eq!(
            image.data.as_ref().unwrap().as_slice(),
            texture.image().pixels()
        );
    }
    assert_eq!(handles.release(&mut images), 10);
    assert_eq!(images.len(), 0);

    // A world without the plugin rejects the lifecycle calls typed.
    let mut bare = World::new();
    let status = status_full_unlearned();
    let frame = playing_frame(meta(1, 1), status, hud_view_from_status(status, 5));
    assert!(matches!(
        apply_classic_hud_frame(&mut bare, frame),
        Err(ClassicHudError::NotInstalled { .. })
    ));
    assert!(matches!(
        clear_classic_hud(&mut bare),
        Err(ClassicHudError::NotInstalled { .. })
    ));
    assert!(matches!(
        reset_classic_hud(&mut bare),
        Err(ClassicHudError::NotInstalled { .. })
    ));
}

// ---------------------------------------------------------------------------
// Font layout/shadow pixel proof
// ---------------------------------------------------------------------------

fn tint_pixel(source: [u8; 4], tint: ClassicHudTint) -> [u8; 4] {
    match tint {
        ClassicHudTint::Source => source,
        ClassicHudTint::Palette(color) => [
            u8::try_from(u32::from(source[0]) * u32::from(color.r) / 255).unwrap(),
            u8::try_from(u32::from(source[1]) * u32::from(color.g) / 255).unwrap(),
            u8::try_from(u32::from(source[2]) * u32::from(color.b) / 255).unwrap(),
            u8::try_from(u32::from(source[3]) * u32::from(color.a) / 255).unwrap(),
        ],
    }
}

/// Minimal CPU alpha-over composite of the prepared source/solid paint list,
/// used only to prove exact glyph advances, `(+1,+1)` shadow placement,
/// transparent-pixel non-overwrite and source alpha preservation in tests.
fn blend_straight_over(dst: &mut [u8; 4], src: [u8; 4]) {
    let sa = u32::from(src[3]);
    if sa == 0 {
        return;
    }
    let da = u32::from(dst[3]);
    if sa == 255 || da == 0 {
        *dst = src;
        return;
    }
    let out_a = sa + da * (255 - sa) / 255;
    if out_a == 0 {
        *dst = [0, 0, 0, 0];
        return;
    }
    let denominator = out_a * 255;
    let mut out = [0u8; 4];
    for channel in 0..3 {
        let numerator =
            u32::from(src[channel]) * sa * 255 + u32::from(dst[channel]) * da * (255 - sa);
        out[channel] = u8::try_from((numerator / denominator).min(255)).unwrap();
    }
    out[3] = u8::try_from(out_a.min(255)).unwrap();
    *dst = out;
}

fn composite_hud_screen(assets: &ClassicUiAssets, plan: &PreparedClassicHud) -> Vec<[u8; 4]> {
    let width = ClassicUiLayout::LOGICAL_WIDTH as usize;
    let height = ClassicUiLayout::LOGICAL_HEIGHT as usize;
    let mut canvas = vec![[0u8; 4]; width * height];
    for paint in &plan.paint {
        match &paint.kind {
            ClassicHudPaintKind::SourceSprite {
                asset,
                source,
                tint,
            } => {
                let page = assets.texture(*asset).image();
                for dy in 0..paint.rect.height {
                    for dx in 0..paint.rect.width {
                        let Some(src) = page.pixel(source.x + dx, source.y + dy) else {
                            continue;
                        };
                        let tinted = tint_pixel(src, *tint);
                        if tinted[3] == 0 {
                            continue;
                        }
                        let x = paint.rect.x + dx;
                        let y = paint.rect.y + dy;
                        if x >= ClassicUiLayout::LOGICAL_WIDTH
                            || y >= ClassicUiLayout::LOGICAL_HEIGHT
                        {
                            continue;
                        }
                        let slot = &mut canvas[(y as usize) * width + (x as usize)];
                        blend_straight_over(slot, tinted);
                    }
                }
            }
            ClassicHudPaintKind::SolidColor { color } => {
                if color.a == 0 {
                    continue;
                }
                for dy in 0..paint.rect.height {
                    for dx in 0..paint.rect.width {
                        let x = paint.rect.x + dx;
                        let y = paint.rect.y + dy;
                        if x >= ClassicUiLayout::LOGICAL_WIDTH
                            || y >= ClassicUiLayout::LOGICAL_HEIGHT
                        {
                            continue;
                        }
                        let slot = &mut canvas[(y as usize) * width + (x as usize)];
                        blend_straight_over(slot, [color.r, color.g, color.b, color.a]);
                    }
                }
            }
            ClassicHudPaintKind::VerticalGradient { .. } => {}
        }
    }
    canvas
}

fn pixel_at(plan: &PreparedClassicHud, pixels: &[[u8; 4]], x: u32, y: u32) -> [u8; 4] {
    let _ = plan;
    pixels[(y as usize) * (ClassicUiLayout::LOGICAL_WIDTH as usize) + (x as usize)]
}

#[test]
fn font_glyph_advance_shadow_offset_and_transparent_pixel_alpha_proof() {
    let assets = synthetic_ui_assets();
    let status = ClassicHudStatus::new(
        ClassicHudLife::new(160, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        12,
        ClassicHudSkillStatus::NotLearned,
    );
    let hud = hud_view_from_status(status, 5);
    let frame = playing_frame(meta(1, 1), status, hud);
    let plan = prepare_classic_hud(&assets, &frame).unwrap();

    let life_run_index = plan
        .text_runs
        .iter()
        .position(|run| run.kind == ClassicHudTextKind::LifeLabel)
        .unwrap();
    let life_run = &plan.text_runs[life_run_index];
    let layout = assets
        .font(ClassicUiFontKind::Font16)
        .layout_ascii(&life_run.text)
        .unwrap();
    assert_eq!(life_run.placements.len(), layout.placements.len());
    for (prepared, source) in life_run.placements.iter().zip(layout.placements.iter()) {
        assert_eq!(prepared.code, source.code);
        assert_eq!(prepared.pen_x, source.pen_x);
        assert_eq!(prepared.advance, source.advance);
        assert_eq!(prepared.cell_source, source.source);
    }

    // Collect the shadow/main paint rects for the first run's glyphs.
    let mut shadow_rects = BTreeSet::new();
    let mut main_rects = BTreeSet::new();
    for paint in &plan.paint {
        if let ClassicHudPart::TextGlyph { run, glyph, pass } = paint.part
            && usize::from(run) == life_run_index
        {
            match pass {
                ClassicHudTextPass::Shadow => {
                    shadow_rects.insert((glyph, paint.rect));
                    assert_eq!(paint.layer, ClassicHudLayer::HudLabelShadow);
                    assert_eq!(
                        match &paint.kind {
                            ClassicHudPaintKind::SourceSprite { tint, .. } => *tint,
                            _ => panic!("glyph shadow must be source sprite"),
                        },
                        ClassicHudTint::Palette(ClassicUiRgba::new(0, 0, 0, 255))
                    );
                }
                ClassicHudTextPass::Main => {
                    main_rects.insert((glyph, paint.rect));
                    assert_eq!(paint.layer, ClassicHudLayer::HudLabelText);
                    assert_eq!(
                        match &paint.kind {
                            ClassicHudPaintKind::SourceSprite { tint, .. } => *tint,
                            _ => panic!("glyph main must be source sprite"),
                        },
                        ClassicHudTint::Palette(assets.text_color(CLASSIC_HUD_TEXT_WHITE).unwrap())
                    );
                }
            }
        }
    }
    assert!(!shadow_rects.is_empty());
    assert_eq!(shadow_rects.len(), main_rects.len());

    // Exact advance: consecutive main glyph x offsets equal the previous
    // advance while the cells stay fully visible (interior glyphs).
    let main_by_glyph: std::collections::BTreeMap<u16, d2s_bevy::classic::hud::ClassicHudRect> =
        main_rects
            .iter()
            .map(|(glyph, rect)| (*glyph, *rect))
            .collect();
    let shadow_by_glyph: std::collections::BTreeMap<u16, d2s_bevy::classic::hud::ClassicHudRect> =
        shadow_rects
            .iter()
            .map(|(glyph, rect)| (*glyph, *rect))
            .collect();
    let mut checked_advance = false;
    let mut checked_shadow = false;
    for glyph_index in 0..life_run.placements.len() {
        let placement = life_run.placements[glyph_index];
        let glyph = u16::try_from(glyph_index).unwrap();
        let Some(main) = main_by_glyph.get(&glyph) else {
            continue;
        };
        let Some(shadow) = shadow_by_glyph.get(&glyph) else {
            continue;
        };
        if main.width == placement.cell_source.width && shadow.width == placement.cell_source.width
        {
            assert_eq!(shadow.x, main.x + 1, "shadow is offset (+1, +1) in x");
            assert_eq!(shadow.y, main.y + 1, "shadow is offset (+1, +1) in y");
            assert_eq!(shadow.width, main.width);
            assert_eq!(shadow.height, main.height);
            checked_shadow = true;
        }
        if glyph_index + 1 < life_run.placements.len() {
            let next = life_run.placements[glyph_index + 1];
            let next_glyph = u16::try_from(glyph_index + 1).unwrap();
            if let Some(next_main) = main_by_glyph.get(&next_glyph)
                && main.width == placement.cell_source.width
                && next_main.width == next.cell_source.width
            {
                assert_eq!(
                    i64::from(next_main.x) - i64::from(main.x),
                    i64::from(placement.advance),
                    "glyph x advance must equal the source advance table"
                );
                assert_eq!(next.pen_x - placement.pen_x, placement.advance);
                checked_advance = true;
            }
        }
    }
    assert!(
        checked_shadow,
        "at least one full shadow/main pair is visible"
    );
    assert!(
        checked_advance,
        "at least one exact advance pair is visible"
    );

    // Pixel-level proof: compose the full screen and find a dest pixel where
    // the main glyph pixel is transparent (alpha 0) while the shadow pixel at
    // the same dest has non-zero (and non-255 partial synthetic) alpha. The
    // shadow must survive; transparent glyph pixels never overwrite it.
    let pixels = composite_hud_screen(&assets, &plan);
    let page = assets.texture(ClassicUiAssetId::Font16).image();
    let mut found_transparent_over_partial_shadow = false;
    for (glyph_index, placement) in life_run.placements.iter().enumerate() {
        let glyph = u16::try_from(glyph_index).unwrap();
        let (Some(main), Some(shadow)) = (main_by_glyph.get(&glyph), shadow_by_glyph.get(&glyph))
        else {
            continue;
        };
        for dy in 0..main.height {
            for dx in 0..main.width {
                // At dest (main.x + dx, main.y + dy) the main crop samples
                // (dx,dy); the shadow crop at the same dest samples
                // (dx - 1, dy - 1) because the shadow rect is shifted (+1,+1).
                if dx == 0 || dy == 0 {
                    continue;
                }
                // Recover source coordinates through placement crops.
                let main_src_x = placement.main.unwrap().source.x + dx;
                let main_src_y = placement.main.unwrap().source.y + dy;
                let shadow_src_x = placement.shadow.unwrap().source.x + dx - 1;
                let shadow_src_y = placement.shadow.unwrap().source.y + dy - 1;
                let main_src = page.pixel(main_src_x, main_src_y).unwrap();
                let shadow_src = page.pixel(shadow_src_x, shadow_src_y).unwrap();
                let shadow_alpha = u32::from(shadow_src[3]);
                if main_src[3] != 0 || shadow_alpha == 0 || shadow_alpha == 255 {
                    continue;
                }
                let dest_x = main.x + dx;
                let dest_y = main.y + dy;
                // Only trust this pixel when no later glyph overlaps it; check
                // by comparing to an independent single-glyph composite later
                // only if needed. The HUD glyph cells for this label begin at
                // x=12 and this candidate is inside the first glyph's advance
                // prefix (see guard below).
                let _ = shadow;
                if dest_x
                    >= life_run.canvas.x + u32::try_from(life_run.placements[0].advance).unwrap()
                {
                    continue;
                }
                let composed = pixel_at(&plan, &pixels, dest_x, dest_y);
                // Shadow tint multiplies RGB by black -> 0, alpha preserves
                // the source alpha (not binarized to 255).
                assert_eq!(&composed[..3], &[0, 0, 0]);
                assert_eq!(u32::from(composed[3]), shadow_alpha);
                found_transparent_over_partial_shadow = true;
            }
        }
        let _ = glyph;
    }
    assert!(
        found_transparent_over_partial_shadow,
        "synthetic glyph pattern must exercise transparent main over partial shadow"
    );

    // White tint preserves source RGB exactly for an opaque synthetic pixel.
    let kills_run_index = plan
        .text_runs
        .iter()
        .position(|run| run.kind == ClassicHudTextKind::Kills)
        .unwrap();
    let kills_run = &plan.text_runs[kills_run_index];
    let kills_layout = assets
        .font(ClassicUiFontKind::Font8)
        .layout_ascii(&kills_run.text)
        .unwrap();
    assert_eq!(kills_run.total_advance, kills_layout.total_advance);

    // Mana/kills right alignment and heading centering are explicit.
    let mana_run = plan
        .text_runs
        .iter()
        .find(|run| run.kind == ClassicHudTextKind::ManaLabel)
        .unwrap();
    assert_eq!(
        mana_run.canvas.right().unwrap(),
        ClassicUiLayout::LOGICAL_WIDTH - ClassicUiLayout::MANA_LABEL_RIGHT_INSET
    );
    assert_eq!(
        kills_run.canvas.right().unwrap(),
        ClassicUiLayout::LOGICAL_WIDTH - ClassicUiLayout::RUN_INFO_RIGHT_INSET
    );
    assert!(kills_run.shadow);
    let kills_shadow_parts = plan
        .paint
        .iter()
        .filter(|paint| {
            matches!(
                paint.part,
                ClassicHudPart::TextGlyph {
                    run,
                    pass: ClassicHudTextPass::Shadow,
                    ..
                } if usize::from(run) == kills_run_index
            )
        })
        .count();
    assert_eq!(kills_shadow_parts, kills_run.placements.len());
}

// ---------------------------------------------------------------------------
// Determinism, gradient mesh and pause/empty/unsupported screens
// ---------------------------------------------------------------------------

#[test]
fn deterministic_reapply_query_order_gradient_mesh_and_bounds() {
    let assets = synthetic_ui_assets();
    let status = status_with_xp_two();
    let hud = hud_view_from_status(status, 5);
    let frame = playing_frame(meta(1, 1), status, hud);

    let build = || {
        let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
        let report = apply_classic_hud_frame(app.world_mut(), frame.clone()).unwrap();
        let nodes = collect_nodes(&mut app);
        let layout: Vec<_> = nodes
            .iter()
            .map(|(_, info, transform, global, sprite, is_mesh)| {
                let sprite_fields = sprite.as_ref().map(|sprite| {
                    (
                        sprite.custom_size,
                        sprite.rect,
                        sprite.color,
                        sprite.alpha_mode,
                        sprite.image.clone(),
                        sprite.texture_atlas.clone(),
                    )
                });
                (
                    info.paint.part,
                    info.paint.layer,
                    info.paint.paint_index,
                    info.paint.rect,
                    info.paint.kind.clone(),
                    transform.translation.to_array(),
                    global.translation().to_array(),
                    sprite_fields,
                    *is_mesh,
                )
            })
            .collect();
        let raw_order = raw_query_paint_order(&mut app);
        (app, report, layout, raw_order)
    };
    let (mut app_a, report_a, layout_a, order_a) = build();
    let (_app_b, _report_b, layout_b, order_b) = build();
    assert_eq!(
        layout_a, layout_b,
        "same input must produce identical entity layout/order"
    );
    assert_eq!(
        order_a, order_b,
        "same input must produce identical raw query iteration order"
    );
    let plan = app_a
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(layout_a.len(), plan.paint.len());
    for (entry, paint) in layout_a.iter().zip(plan.paint.iter()) {
        assert_eq!(entry.0, paint.part);
        assert_eq!(entry.1, paint.layer);
        assert_eq!(entry.2, paint.paint_index);
        assert_eq!(entry.3, paint.rect);
        assert_eq!(entry.4, paint.kind);
        assert_eq!(
            entry.8,
            matches!(paint.kind, ClassicHudPaintKind::VerticalGradient { .. })
        );
    }

    // XP gradient is one real Mesh2d + ColorMaterial quad (no extra Image).
    let xp_paint = plan.paint_by_part(ClassicHudPart::XpFill).unwrap();
    let xp_entity = app_a
        .world_mut()
        .query::<(Entity, &ClassicHudSpriteInfo)>()
        .iter(app_a.world())
        .find(|(_, info)| info.paint.part == ClassicHudPart::XpFill)
        .map(|(entity, _)| entity)
        .unwrap();
    {
        let world = app_a.world();
        assert!(world.get::<Mesh2d>(xp_entity).is_some());
        let material_handle = world
            .get::<MeshMaterial2d<ColorMaterial>>(xp_entity)
            .expect("MeshMaterial2d<ColorMaterial>");
        let materials = world.resource::<Assets<ColorMaterial>>();
        let material = materials.get(&material_handle.0).unwrap();
        assert_eq!(material.color, Color::WHITE);
        assert_eq!(material.alpha_mode, AlphaMode2d::Blend);
        let mesh_handle = world.get::<Mesh2d>(xp_entity).unwrap().0.clone();
        let meshes = world.resource::<Assets<Mesh>>();
        let mesh = meshes.get(&mesh_handle).unwrap();
        let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
            VertexAttributeValues::Float32x3(values) => values.clone(),
            other => panic!("unexpected positions {other:?}"),
        };
        assert_eq!(positions.len(), 4);
        assert_eq!(positions[0], [-0.5, -0.5, 0.0]);
        assert_eq!(positions[3], [0.5, 0.5, 0.0]);
        let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap() {
            VertexAttributeValues::Float32x4(values) => values.clone(),
            other => panic!("unexpected colors {other:?}"),
        };
        let expected_top = Color::srgba_u8(
            CLASSIC_HUD_XP_FILL_TOP_RGBA.r,
            CLASSIC_HUD_XP_FILL_TOP_RGBA.g,
            CLASSIC_HUD_XP_FILL_TOP_RGBA.b,
            CLASSIC_HUD_XP_FILL_TOP_RGBA.a,
        )
        .to_linear();
        let expected_bottom = Color::srgba_u8(
            CLASSIC_HUD_XP_FILL_BOTTOM_RGBA.r,
            CLASSIC_HUD_XP_FILL_BOTTOM_RGBA.g,
            CLASSIC_HUD_XP_FILL_BOTTOM_RGBA.b,
            CLASSIC_HUD_XP_FILL_BOTTOM_RGBA.a,
        )
        .to_linear();
        assert_eq!(
            colors[0],
            [
                expected_bottom.red,
                expected_bottom.green,
                expected_bottom.blue,
                expected_bottom.alpha
            ]
        );
        assert_eq!(
            colors[3],
            [
                expected_top.red,
                expected_top.green,
                expected_top.blue,
                expected_top.alpha
            ]
        );
        let transform = world.get::<Transform>(xp_entity).unwrap();
        assert_eq!(
            transform.scale,
            Vec3::new(xp_paint.rect.width as f32, 4.0, 1.0)
        );
        let global = world.get::<GlobalTransform>(xp_entity).unwrap();
        assert_eq!(global.scale(), transform.scale);
        assert_eq!(global.translation(), transform.translation);
    }

    // Idempotent re-apply reuses the same mesh/material/image assets.
    apply_classic_hud_frame(app_a.world_mut(), frame.clone()).unwrap();
    assert_eq!(app_a.world().resource::<Assets<Image>>().len(), 10);
    assert_eq!(app_a.world().resource::<Assets<Mesh>>().len(), 1);
    assert_eq!(app_a.world().resource::<Assets<ColorMaterial>>().len(), 1);
    assert_eq!(report_a.paint_count, plan.paint.len());
    assert_eq!(report_a.sprite_count, layout_a.len());
}

#[test]
fn pause_empty_and_unsupported_screens_clear_hud() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = status_full_unlearned();

    // Seed a visible HUD.
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(1, 1), status, hud_view_from_status(status, 5)),
    )
    .unwrap();
    assert!(sprite_count(&mut app) > 0);
    let images = app.world().resource::<Assets<Image>>().len();
    assert_eq!(images, 10);

    // Pause is a bounded explicit-empty state (pause menu is unsupported):
    // it clears the HUD instead of leaving a stale playing panel.
    let pause_meta = meta(2, 2);
    let pause = ClassicHudAcceptedFrame::new(
        pause_meta,
        status,
        UiSnapshotView::from_semantic(pause_meta.ui_revision(), UiScreenSemanticView::Pause),
        ClassicHudOpeningOffer::NotDisplayed,
    );
    let report = apply_classic_hud_frame(app.world_mut(), pause).unwrap();
    assert_eq!(report.screen, ClassicHudScreenKind::PausedEmpty);
    assert_eq!(report.sprite_count, 0);
    assert_eq!(sprite_count(&mut app), 0);
    assert_eq!(hud_entity_count(&mut app), 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), images);

    // Pause paired with opening facts is inconsistent.
    let pause_offer = ClassicHudAcceptedFrame::new(
        meta(3, 3),
        status,
        UiSnapshotView::from_semantic(3, UiScreenSemanticView::Pause),
        ClassicHudOpeningOffer::OpeningFirstPick(canonical_choices()),
    );
    let error = apply_classic_hud_frame(app.world_mut(), pause_offer).expect_err("pause + offer");
    assert!(matches!(
        error,
        ClassicHudError::OpeningOfferMismatch {
            screen: "pause",
            offer: "opening_first_pick"
        }
    ));
    assert_hud_cleared(&mut app, images);

    // Explicit empty None screen is a supported empty HUD.
    let none_meta = meta(4, 4);
    let none_frame = ClassicHudAcceptedFrame::new(
        none_meta,
        status,
        UiSnapshotView::from_semantic(none_meta.ui_revision(), UiScreenSemanticView::None),
        ClassicHudOpeningOffer::NotDisplayed,
    );
    let report = apply_classic_hud_frame(app.world_mut(), none_frame).unwrap();
    assert_eq!(report.screen, ClassicHudScreenKind::HiddenEmpty);
    assert_eq!(report.sprite_count, 0);

    // Main menu / death are not modelled.
    for (index, (semantic, name)) in [
        (UiScreenSemanticView::MainMenu, "main_menu"),
        (UiScreenSemanticView::Death, "death"),
    ]
    .into_iter()
    .enumerate()
    {
        let m = meta(5 + index as u64, 5 + index as u64);
        let frame = ClassicHudAcceptedFrame::new(
            m,
            status,
            UiSnapshotView::from_semantic(m.ui_revision(), semantic),
            ClassicHudOpeningOffer::NotDisplayed,
        );
        let error =
            apply_classic_hud_frame(app.world_mut(), frame).expect_err("unsupported screen");
        assert!(matches!(
            error,
            ClassicHudError::UnsupportedScreen { screen } if screen == name
        ));
        assert_hud_cleared(&mut app, images);
    }

    // Unknown present screen id and opaque screen without semantic data fail
    // typed (never treated as empty/None).
    let unknown = UiSnapshotView {
        revision: 9,
        screen: UiScreenView::Present { screen_id: 99 },
        semantic: None,
    };
    let error = apply_classic_hud_frame(
        app.world_mut(),
        ClassicHudAcceptedFrame::new(
            meta(9, 9),
            status,
            unknown,
            ClassicHudOpeningOffer::NotDisplayed,
        ),
    )
    .expect_err("unknown screen");
    assert!(matches!(
        error,
        ClassicHudError::UnknownUiScreenId { screen_id: 99 }
    ));
    let opaque = UiSnapshotView {
        revision: 10,
        screen: UiScreenView::Present { screen_id: 2 },
        semantic: None,
    };
    let error = apply_classic_hud_frame(
        app.world_mut(),
        ClassicHudAcceptedFrame::new(
            meta(10, 10),
            status,
            opaque,
            ClassicHudOpeningOffer::NotDisplayed,
        ),
    )
    .expect_err("opaque screen");
    assert!(matches!(
        error,
        ClassicHudError::UnsupportedOpaqueUiScreen { screen_id: 2 }
    ));

    // Semantic/screen class mismatch fails typed.
    let mismatch = UiSnapshotView {
        revision: 11,
        screen: UiScreenView::Present { screen_id: 4 },
        semantic: Some(UiScreenSemanticView::Hud(hud_view_from_status(status, 5))),
    };
    let error = apply_classic_hud_frame(
        app.world_mut(),
        ClassicHudAcceptedFrame::new(
            meta(11, 11),
            status,
            mismatch,
            ClassicHudOpeningOffer::NotDisplayed,
        ),
    )
    .expect_err("class mismatch");
    assert!(matches!(
        error,
        ClassicHudError::UiScreenMismatch {
            semantic: d2s_bevy::presentation::UiScreenClass::Hud
        }
    ));
    // Empty None screen with opening facts is inconsistent.
    let none_offer = ClassicHudAcceptedFrame::new(
        meta(12, 12),
        status,
        UiSnapshotView::from_semantic(12, UiScreenSemanticView::None),
        ClassicHudOpeningOffer::OpeningFirstPick(canonical_choices()),
    );
    let error = apply_classic_hud_frame(app.world_mut(), none_offer).expect_err("none + offer");
    assert!(matches!(
        error,
        ClassicHudError::OpeningOfferMismatch { screen: "none", .. }
    ));
    assert_hud_cleared(&mut app, images);

    // A fresh app applying an explicit empty/Pause screen creates neither a
    // root entity nor page image assets.
    for (index, screen) in [
        ClassicHudScreenKind::PausedEmpty,
        ClassicHudScreenKind::HiddenEmpty,
    ]
    .into_iter()
    .enumerate()
    {
        let mut fresh = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
        let m = meta(1 + index as u64, 1 + index as u64);
        let semantic = if screen == ClassicHudScreenKind::PausedEmpty {
            UiScreenSemanticView::Pause
        } else {
            UiScreenSemanticView::None
        };
        let frame = ClassicHudAcceptedFrame::new(
            m,
            status,
            UiSnapshotView::from_semantic(m.ui_revision(), semantic),
            ClassicHudOpeningOffer::NotDisplayed,
        );
        let report = apply_classic_hud_frame(fresh.world_mut(), frame).unwrap();
        assert_eq!(report.screen, screen);
        assert!(report.root.is_none());
        assert_eq!(report.sprite_count, 0);
        assert_eq!(fresh.world().resource::<Assets<Image>>().len(), 0);
        assert_eq!(hud_entity_count(&mut fresh), 0);
    }
}

#[test]
fn inbox_is_bounded_and_drained_deterministically() {
    let assets = synthetic_ui_assets();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = status_full_unlearned();
    let mut inbox = ClassicHudInbox::new();
    assert!(inbox.is_empty());
    for seq in 1..=MAX_CLASSIC_HUD_PENDING_FRAMES as u64 {
        inbox
            .push(playing_frame(
                meta(seq, seq),
                status,
                hud_view_from_status(status, 5),
            ))
            .unwrap();
    }
    assert_eq!(inbox.len(), MAX_CLASSIC_HUD_PENDING_FRAMES);
    let overflow = inbox
        .push(playing_frame(
            meta(99, 99),
            status,
            hud_view_from_status(status, 5),
        ))
        .expect_err("bounded inbox overflow");
    assert!(matches!(overflow, ClassicHudError::InboxFull { .. }));
    // Install the bounded queue into the app and let the plugin drain it.
    app.world_mut().insert_resource(inbox);
    app.update();
    assert!(app.world().resource::<ClassicHudInbox>().is_empty());
    {
        let runtime = app.world().resource::<ClassicHudRuntime>();
        assert_eq!(
            runtime.last_accepted().unwrap().snapshot().seq,
            MAX_CLASSIC_HUD_PENDING_FRAMES as u64
        );
        assert_eq!(runtime.last_error(), None);
    }
    assert!(sprite_count(&mut app) > 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
}

// ---------------------------------------------------------------------------
// Camera / anchor coordinate tests
// ---------------------------------------------------------------------------

#[test]
fn camera_anchor_translation_single_camera_sync_and_no_new_camera() {
    assert!(ClassicHudOverlayAnchor::CALIBRATION.root_translation() == [0.0, 0.0, 0.0]);
    let anchor = ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 7.0]).unwrap();
    assert_eq!(anchor.camera_translation(), [25.0, -10.0, 7.0]);
    assert_eq!(anchor.root_translation(), [25.0, -10.0, 0.0]);
    assert!(matches!(
        ClassicHudOverlayAnchor::from_camera_translation([f32::NAN, 0.0, 0.0]),
        Err(ClassicHudError::InvalidFrameMeta { .. })
    ));
    let panel_rect =
        d2s_bevy::classic::hud::ClassicHudRect::from_urect(ClassicUiLayout::CONTROL_PANEL_RECT);
    let world = classic_hud_world_translation(anchor, panel_rect, 500.0).unwrap();
    assert_eq!(world, [25.0, -258.0, 500.0]);

    // Plugin never spawns a Camera2d: with zero cameras the explicit anchor
    // is used as-is.
    let assets = synthetic_ui_assets();
    let status = status_full_unlearned();
    let mut app = hud_app(
        assets.clone(),
        ClassicHudOverlayAnchor::from_camera_translation([5.0, 5.0, 0.0]).unwrap(),
    );
    {
        let mut query = app.world_mut().query::<&Camera2d>();
        assert_eq!(query.iter(app.world()).count(), 0);
    }
    let report = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(1, 1), status, hud_view_from_status(status, 5)),
    )
    .unwrap();
    {
        let world = app.world();
        let root = report.root.expect("non-empty HUD root");
        let root_transform = world.get::<Transform>(root).unwrap();
        assert_eq!(root_transform.translation, Vec3::new(5.0, 5.0, 0.0));
        let root_global = world.get::<GlobalTransform>(root).unwrap();
        assert_eq!(root_global.translation(), Vec3::new(5.0, 5.0, 0.0));
    }
    {
        let mut camera_query = app.world_mut().query::<&Camera2d>();
        assert_eq!(camera_query.iter(app.world()).count(), 0);
    }

    // With exactly one existing Camera2d the plugin syncs the anchor from its
    // transform and respawns the current HUD at the new offset; no camera is
    // ever added.
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let camera_entity = app
        .world_mut()
        .spawn((Camera2d, Transform::from_xyz(25.0, -10.0, 0.0)))
        .id();
    app.update();
    assert_eq!(
        *app.world().resource::<ClassicHudOverlayAnchor>(),
        ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 0.0]).unwrap()
    );
    let report = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(1, 1), status, hud_view_from_status(status, 5)),
    )
    .unwrap();
    {
        let world = app.world();
        let root = report.root.expect("non-empty HUD root");
        assert_eq!(
            world.get::<Transform>(root).unwrap().translation,
            Vec3::new(25.0, -10.0, 0.0)
        );
        let plan = app
            .world()
            .resource::<ClassicHudRuntime>()
            .current_plan()
            .unwrap()
            .clone();
        let sprites = {
            let mut query = app
                .world_mut()
                .query::<(&ClassicHudSpriteInfo, &Transform, &GlobalTransform)>();
            let mut out = Vec::new();
            for (info, transform, global) in query.iter(app.world()) {
                out.push((
                    info.paint.paint_index,
                    transform.translation.to_array(),
                    global.translation().to_array(),
                ));
            }
            out.sort_by_key(|(index, _, _)| *index);
            out
        };
        let anchor = ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 0.0]).unwrap();
        for (index, local, world_translation) in &sprites {
            let paint = &plan.paint[*index as usize];
            let expected_local = classic_hud_local_translation(paint.rect, paint.z).unwrap();
            let expected_world =
                classic_hud_world_translation(anchor, paint.rect, paint.z).unwrap();
            assert_eq!(*local, expected_local);
            assert_eq!(*world_translation, expected_world);
        }
    }
    let mut camera_query = app.world_mut().query::<&Camera2d>();
    assert_eq!(camera_query.iter(app.world()).count(), 1);

    // Moving the single camera updates the anchor and respawns entities with
    // identical paint layout.
    app.world_mut()
        .get_mut::<Transform>(camera_entity)
        .unwrap()
        .translation = Vec3::new(40.0, 5.0, 0.0);
    app.update();
    let moved = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(moved.paint.len(), report.paint_count);
    let root_entity = app
        .world()
        .resource::<ClassicHudRuntime>()
        .root_entity()
        .unwrap();
    assert_eq!(
        app.world()
            .get::<Transform>(root_entity)
            .unwrap()
            .translation,
        Vec3::new(40.0, 5.0, 0.0)
    );
    assert_eq!(
        *app.world().resource::<ClassicHudOverlayAnchor>(),
        ClassicHudOverlayAnchor::from_camera_translation([40.0, 5.0, 0.0]).unwrap()
    );
    // Explicit anchor setter also respawns without asset reallocation.
    let before_images = app.world().resource::<Assets<Image>>().len();
    let anchor_report = set_classic_hud_overlay_anchor(
        app.world_mut(),
        ClassicHudOverlayAnchor::from_camera_translation([-7.0, 3.0, 0.0]).unwrap(),
    )
    .unwrap();
    assert!(anchor_report.respawned);
    assert_eq!(anchor_report.sprite_count, report.sprite_count);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), before_images);
    let root_entity = app
        .world()
        .resource::<ClassicHudRuntime>()
        .root_entity()
        .unwrap();
    assert_eq!(
        app.world()
            .get::<Transform>(root_entity)
            .unwrap()
            .translation,
        Vec3::new(-7.0, 3.0, 0.0)
    );

    // With two cameras (violating the single-camera constraint) the sync does
    // not panic or guess; the explicit anchor remains authoritative.
    app.world_mut()
        .spawn((Camera2d, Transform::from_xyz(999.0, 999.0, 0.0)));
    app.update();
    assert_eq!(
        *app.world().resource::<ClassicHudOverlayAnchor>(),
        ClassicHudOverlayAnchor::from_camera_translation([-7.0, 3.0, 0.0]).unwrap()
    );
    let mut camera_query = app.world_mut().query::<&Camera2d>();
    assert_eq!(camera_query.iter(app.world()).count(), 2);
}

// ---------------------------------------------------------------------------
// Anchor/transform propagation regressions (XP gradient double-anchor, empty
// Pause/None anchor updates)
// ---------------------------------------------------------------------------

fn status_with_life_and_xp(current_half: u32, max_half: u32, xp_into: u64) -> ClassicHudStatus {
    ClassicHudStatus::new(
        ClassicHudLife::new(current_half, max_half).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, xp_into, xp_into, 0).unwrap(),
        0,
        ClassicHudSkillStatus::NotLearned,
    )
}

fn xp_gradient_entity(app: &mut App) -> Option<Entity> {
    let world = app.world_mut();
    let mut query = world.query::<(Entity, &ClassicHudSpriteInfo)>();
    query
        .iter(world)
        .find(|(_, info)| info.paint.part == ClassicHudPart::XpFill)
        .map(|(entity, _)| entity)
}

fn assert_gradient_immediate_and_propagated(
    app: &mut App,
    anchor: ClassicHudOverlayAnchor,
    plan: &PreparedClassicHud,
) {
    let xp_paint = plan.paint_by_part(ClassicHudPart::XpFill).unwrap();
    let xp_entity = xp_gradient_entity(app).expect("XP gradient Mesh2d entity");
    let expected_local = classic_hud_local_translation(xp_paint.rect, xp_paint.z).unwrap();
    let expected_world = classic_hud_world_translation(anchor, xp_paint.rect, xp_paint.z).unwrap();
    let expected_scale = [xp_paint.rect.width as f32, xp_paint.rect.height as f32, 1.0];

    // Immediate component state before any propagation pass: child Transform
    // is root-local, GlobalTransform is the anchor-composed world transform.
    {
        let world = app.world();
        let transform = world
            .get::<Transform>(xp_entity)
            .expect("gradient Transform");
        let global = world
            .get::<GlobalTransform>(xp_entity)
            .expect("gradient GlobalTransform");
        assert_eq!(transform.translation.to_array(), expected_local);
        assert_eq!(transform.scale.to_array(), expected_scale);
        assert_eq!(global.translation().to_array(), expected_world);
        assert_eq!(global.scale().to_array(), expected_scale);
    }
    let immediate_globals = hud_entity_globals(app);

    // Propagate through Bevy's real parent/child transform system, then prove
    // the gradient does not shift by the anchor a second time and every HUD
    // entity's global transform is stable across propagation.
    app.update();
    {
        let world = app.world();
        let transform = world
            .get::<Transform>(xp_entity)
            .expect("gradient Transform");
        let global = world
            .get::<GlobalTransform>(xp_entity)
            .expect("gradient GlobalTransform");
        assert_eq!(transform.translation.to_array(), expected_local);
        assert_eq!(transform.scale.to_array(), expected_scale);
        assert_eq!(
            global.translation().to_array(),
            expected_world,
            "propagated gradient global must equal anchor + local, never anchor twice"
        );
        assert_eq!(global.scale().to_array(), expected_scale);
    }
    assert_eq!(
        hud_entity_globals(app),
        immediate_globals,
        "transform propagation must not move any HUD paint entity"
    );
    assert_eq!(*app.world().resource::<ClassicHudOverlayAnchor>(), anchor);
}

#[test]
fn nonzero_anchor_xp_gradient_immediate_and_propagated_globals_match_layout() {
    let assets = synthetic_ui_assets();
    let anchor = ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 0.0]).unwrap();
    let mut app = hud_app_with_transform_propagation(assets.clone(), anchor);

    // 152/160 half life (76 px fill) + 2/5 XP (48 px fill) under a nonzero
    // anchor: the gradient quad must stay at the source XP rectangle.
    let status = status_with_life_and_xp(152, 160, 2);
    let hud = hud_view_from_status(status, 5);
    let report = apply_classic_hud_frame(app.world_mut(), playing_frame(meta(1, 1), status, hud))
        .expect("valid HUD at nonzero anchor");
    let root = report.root.expect("playing HUD root");
    {
        let world = app.world();
        assert_eq!(
            world.get::<Transform>(root).unwrap().translation,
            Vec3::new(25.0, -10.0, 0.0)
        );
        assert_eq!(
            world.get::<GlobalTransform>(root).unwrap().translation(),
            Vec3::new(25.0, -10.0, 0.0)
        );
    }
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(plan.xp_fill.unwrap().width_px, 48);
    assert_eq!(plan.life_fill.unwrap().height_px, 76);
    // XP rect (256,560,48,4): local center (-120,-262), anchor world (-95,-272).
    let xp_rect = plan.paint_by_part(ClassicHudPart::XpFill).unwrap().rect;
    assert_eq!(
        xp_rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(256, 560, 48, 4)
    );
    assert_eq!(
        classic_hud_local_translation(
            xp_rect,
            plan.paint_by_part(ClassicHudPart::XpFill).unwrap().z
        )
        .unwrap(),
        [
            -120.0,
            -262.0,
            plan.paint_by_part(ClassicHudPart::XpFill).unwrap().z
        ]
    );
    assert_eq!(
        classic_hud_world_translation(
            anchor,
            xp_rect,
            plan.paint_by_part(ClassicHudPart::XpFill).unwrap().z
        )
        .unwrap(),
        [
            -95.0,
            -272.0,
            plan.paint_by_part(ClassicHudPart::XpFill).unwrap().z
        ]
    );
    assert_gradient_immediate_and_propagated(&mut app, anchor, &plan);

    // A second propagation pass is idempotent (no accumulated drift).
    let after_first = hud_entity_globals(&mut app);
    app.update();
    assert_eq!(hud_entity_globals(&mut app), after_first);

    // Camera sync moves the root; the gradient's local transform is unchanged
    // and its propagated global follows the new anchor exactly once.
    let camera = app
        .world_mut()
        .spawn((Camera2d, Transform::from_xyz(40.0, 5.0, 0.0)))
        .id();
    app.update();
    let moved_anchor = ClassicHudOverlayAnchor::from_camera_translation([40.0, 5.0, 0.0]).unwrap();
    assert_eq!(
        *app.world().resource::<ClassicHudOverlayAnchor>(),
        moved_anchor
    );
    assert_eq!(
        app.world().resource::<ClassicHudRuntime>().last_error(),
        None
    );
    {
        let world = app.world();
        let root = world
            .resource::<ClassicHudRuntime>()
            .root_entity()
            .expect("respawned root");
        assert_eq!(
            world.get::<GlobalTransform>(root).unwrap().translation(),
            Vec3::new(40.0, 5.0, 0.0)
        );
    }
    assert_gradient_immediate_and_propagated(&mut app, moved_anchor, &plan);
    let xp_entity = xp_gradient_entity(&mut app).expect("gradient survives camera anchor sync");
    let xp_global = app
        .world()
        .get::<GlobalTransform>(xp_entity)
        .unwrap()
        .translation();
    assert_eq!(xp_global, Vec3::new(-80.0, -257.0, xp_global.z));

    // Moving the camera far again keeps the source layout (local unchanged)
    // and propagation stable.
    app.world_mut()
        .get_mut::<Transform>(camera)
        .unwrap()
        .translation = Vec3::new(-7.0, 3.0, 0.0);
    app.update();
    let final_anchor = ClassicHudOverlayAnchor::from_camera_translation([-7.0, 3.0, 0.0]).unwrap();
    assert_gradient_immediate_and_propagated(&mut app, final_anchor, &plan);
    let xp_entity = xp_gradient_entity(&mut app).unwrap();
    let xp_global = app
        .world()
        .get::<GlobalTransform>(xp_entity)
        .unwrap()
        .translation();
    assert_eq!(xp_global, Vec3::new(-127.0, -259.0, xp_global.z));
    let mut camera_query = app.world_mut().query::<&Camera2d>();
    assert_eq!(camera_query.iter(app.world()).count(), 1);
}

#[test]
fn xp_gradient_zero_fill_and_full_bound_are_exact_at_nonzero_anchor() {
    let assets = synthetic_ui_assets();
    let anchor = ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 0.0]).unwrap();
    let mut app = hud_app_with_transform_propagation(assets.clone(), anchor);

    // Zero XP fill: width 0 -> no gradient paint/entity and no gradient mesh
    // or material asset is created (no accidental 1px/partial fill).
    let zero_status = status_with_life_and_xp(160, 160, 0);
    let zero_hud = hud_view_from_status(zero_status, 5);
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(1, 1), zero_status, zero_hud),
    )
    .unwrap();
    let zero_plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    let zero_xp = zero_plan.xp_fill.unwrap();
    assert_eq!(zero_xp.experience, 0);
    assert_eq!(zero_xp.experience_to_next, 5);
    assert_eq!(zero_xp.width_px, 0);
    assert_eq!(
        zero_xp.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(256, 560, 0, 4)
    );
    assert!(zero_plan.paint_by_part(ClassicHudPart::XpFill).is_none());
    assert!(xp_gradient_entity(&mut app).is_none());
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 0);
    assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 0);
    let zero_immediate = hud_entity_globals(&mut app);
    app.update();
    assert_eq!(hud_entity_globals(&mut app), zero_immediate);

    // Full XP (5/5) at the bound draws the complete 120 px bar; fractional
    // 1/3 uses exact floor(120/3)=40 px without clamping to full/empty.
    let full_status = status_with_life_and_xp(160, 160, 5);
    let full_hud = hud_view_from_status(full_status, 5);
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(2, 2), full_status, full_hud),
    )
    .unwrap();
    let full_plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(full_plan.xp_fill.unwrap().width_px, 120);
    let full_paint = full_plan.paint_by_part(ClassicHudPart::XpFill).unwrap();
    assert_eq!(
        full_paint.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(256, 560, 120, 4)
    );
    assert_gradient_immediate_and_propagated(&mut app, anchor, &full_plan);
    let xp_entity = xp_gradient_entity(&mut app).unwrap();
    let xp_transform = app.world().get::<Transform>(xp_entity).unwrap();
    assert_eq!(xp_transform.translation.to_array()[0], -84.0);
    assert_eq!(xp_transform.scale.to_array(), [120.0, 4.0, 1.0]);

    let third_status = status_with_life_and_xp(160, 160, 1);
    let third_hud = hud_view_from_status(third_status, 3);
    apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(3, 3), third_status, third_hud),
    )
    .unwrap();
    let third_plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(third_plan.xp_fill.unwrap().width_px, 40);
    assert_eq!(
        third_plan
            .paint_by_part(ClassicHudPart::XpFill)
            .unwrap()
            .rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(256, 560, 40, 4)
    );
    assert_gradient_immediate_and_propagated(&mut app, anchor, &third_plan);
}

#[test]
fn empty_pause_and_none_anchor_updates_retain_accepted_state() {
    let assets = synthetic_ui_assets();

    // Fresh Pause / None (no page cache exists) through direct setter and
    // single-camera world sync.
    for (case_index, paused) in [true, false].into_iter().enumerate() {
        let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
        let m = meta(1, 1);
        let semantic = if paused {
            UiScreenSemanticView::Pause
        } else {
            UiScreenSemanticView::None
        };
        let expected_screen = if paused {
            ClassicHudScreenKind::PausedEmpty
        } else {
            ClassicHudScreenKind::HiddenEmpty
        };
        let frame = ClassicHudAcceptedFrame::new(
            m,
            status_full_unlearned(),
            UiSnapshotView::from_semantic(m.ui_revision(), semantic),
            ClassicHudOpeningOffer::NotDisplayed,
        );
        let report = apply_classic_hud_frame(app.world_mut(), frame).expect("empty screen");
        assert_eq!(report.screen, expected_screen);
        assert!(report.root.is_none());
        assert_eq!(report.sprite_count, 0);
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
        assert_eq!(hud_entity_count(&mut app), 0);
        let before_plan = app
            .world()
            .resource::<ClassicHudRuntime>()
            .current_plan()
            .unwrap()
            .clone();
        assert_eq!(before_plan.screen, expected_screen);
        assert_eq!(before_plan.meta, m);

        // Direct setter: updates the anchor, retains the accepted snapshot,
        // requires no page assets, returns typed success with no respawn.
        let new_anchor =
            ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 0.0]).unwrap();
        let anchor_report = set_classic_hud_overlay_anchor(app.world_mut(), new_anchor)
            .unwrap_or_else(|error| {
                panic!("case {case_index} empty anchor update failed: {error}")
            });
        assert!(!anchor_report.respawned);
        assert_eq!(anchor_report.sprite_count, 0);
        assert_eq!(
            *app.world().resource::<ClassicHudOverlayAnchor>(),
            new_anchor
        );
        {
            let world = app.world();
            let runtime = world.resource::<ClassicHudRuntime>();
            assert_eq!(runtime.last_error(), None);
            assert_eq!(runtime.last_accepted(), Some(m));
            assert!(runtime.root_entity().is_none());
            let plan = runtime
                .current_plan()
                .expect("accepted empty plan retained");
            assert_eq!(plan.screen, expected_screen);
            assert_eq!(plan.meta, m);
            assert!(plan.paint.is_empty());
            assert!(world.resource::<Assets<Image>>().is_empty());
            assert_eq!(world.resource::<Assets<Mesh>>().len(), 0);
            assert_eq!(world.resource::<Assets<ColorMaterial>>().len(), 0);
        }
        assert_eq!(hud_entity_count(&mut app), 0);

        // Single-camera world sync after the camera moves: anchor follows the
        // camera while the accepted empty snapshot stays intact, with no
        // logged/latched error and no asset creation.
        let camera = app
            .world_mut()
            .spawn((Camera2d, Transform::from_xyz(40.0, 5.0, 0.0)))
            .id();
        app.update();
        let camera_anchor =
            ClassicHudOverlayAnchor::from_camera_translation([40.0, 5.0, 0.0]).unwrap();
        assert_eq!(
            *app.world().resource::<ClassicHudOverlayAnchor>(),
            camera_anchor
        );
        {
            let world = app.world();
            let runtime = world.resource::<ClassicHudRuntime>();
            assert_eq!(runtime.last_error(), None);
            assert_eq!(runtime.last_accepted(), Some(m));
            assert!(runtime.root_entity().is_none());
            let plan = runtime
                .current_plan()
                .expect("empty plan retained after camera sync");
            assert_eq!(plan.screen, expected_screen);
            assert_eq!(plan.meta, m);
            assert!(world.resource::<Assets<Image>>().is_empty());
        }
        assert_eq!(hud_entity_count(&mut app), 0);

        app.world_mut()
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation = Vec3::new(-7.0, 3.0, 0.0);
        app.update();
        assert_eq!(
            *app.world().resource::<ClassicHudOverlayAnchor>(),
            ClassicHudOverlayAnchor::from_camera_translation([-7.0, 3.0, 0.0]).unwrap()
        );
        let runtime = app.world().resource::<ClassicHudRuntime>();
        assert_eq!(runtime.last_error(), None);
        assert_eq!(runtime.last_accepted(), Some(m));
        assert_eq!(runtime.current_plan().unwrap().screen, expected_screen);
        let mut camera_query = app.world_mut().query::<&Camera2d>();
        assert_eq!(camera_query.iter(app.world()).count(), 1);
    }

    // Reset then Pause/None: after `reset_classic_hud` releases the page cache
    // and identity, applying an empty screen then updating the anchor (direct
    // and via camera sync) still succeeds and retains the accepted snapshot.
    for paused in [true, false] {
        let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
        let xp_status = status_with_life_and_xp(160, 160, 2);
        apply_classic_hud_frame(
            app.world_mut(),
            playing_frame(meta(1, 1), xp_status, hud_view_from_status(xp_status, 5)),
        )
        .unwrap();
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
        let reset = reset_classic_hud(app.world_mut()).unwrap();
        assert_eq!(reset.removed_images, 10);
        assert_eq!(reset.removed_meshes, 1);
        assert_eq!(reset.removed_materials, 1);
        assert_eq!(hud_entity_count(&mut app), 0);

        let m = meta(1, 1);
        let semantic = if paused {
            UiScreenSemanticView::Pause
        } else {
            UiScreenSemanticView::None
        };
        let expected_screen = if paused {
            ClassicHudScreenKind::PausedEmpty
        } else {
            ClassicHudScreenKind::HiddenEmpty
        };
        let frame = ClassicHudAcceptedFrame::new(
            m,
            status_full_unlearned(),
            UiSnapshotView::from_semantic(m.ui_revision(), semantic),
            ClassicHudOpeningOffer::NotDisplayed,
        );
        let report = apply_classic_hud_frame(app.world_mut(), frame).expect("empty after reset");
        assert_eq!(report.screen, expected_screen);
        assert!(report.root.is_none());
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);

        let new_anchor =
            ClassicHudOverlayAnchor::from_camera_translation([25.0, -10.0, 0.0]).unwrap();
        let anchor_report = set_classic_hud_overlay_anchor(app.world_mut(), new_anchor)
            .expect("post-reset empty anchor update");
        assert!(!anchor_report.respawned);
        assert_eq!(anchor_report.sprite_count, 0);
        {
            let runtime = app.world().resource::<ClassicHudRuntime>();
            assert_eq!(runtime.last_error(), None);
            assert_eq!(runtime.last_accepted(), Some(m));
            let plan = runtime
                .current_plan()
                .expect("post-reset empty plan retained");
            assert_eq!(plan.screen, expected_screen);
            assert_eq!(plan.meta, m);
        }
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
        assert_eq!(hud_entity_count(&mut app), 0);

        app.world_mut()
            .spawn((Camera2d, Transform::from_xyz(40.0, 5.0, 0.0)));
        app.update();
        let runtime = app.world().resource::<ClassicHudRuntime>();
        assert_eq!(runtime.last_error(), None);
        assert_eq!(runtime.last_accepted(), Some(m));
        assert_eq!(runtime.current_plan().unwrap().screen, expected_screen);
        assert_eq!(
            *app.world().resource::<ClassicHudOverlayAnchor>(),
            ClassicHudOverlayAnchor::from_camera_translation([40.0, 5.0, 0.0]).unwrap()
        );
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
    }
}

// ---------------------------------------------------------------------------
// Real propagated hierarchy / visibility regressions
// ---------------------------------------------------------------------------

fn assert_propagated_hud_graph(
    app: &mut App,
    anchor: ClassicHudOverlayAnchor,
    root: Entity,
    expected_children: usize,
) -> BTreeSet<Entity> {
    let world = app.world();
    assert_eq!(world.get::<Visibility>(root), Some(&Visibility::Inherited));
    assert!(world.get::<InheritedVisibility>(root).is_some());
    assert!(world.get::<ViewVisibility>(root).is_some());
    let children = world
        .get::<Children>(root)
        .expect("HUD root has a real Children relationship");
    let children_set: BTreeSet<Entity> = children.iter().collect();
    assert_eq!(children.len(), expected_children);
    assert_eq!(children_set.len(), expected_children);
    let runtime = world.resource::<ClassicHudRuntime>();
    assert_eq!(
        children_set,
        runtime
            .sprite_entities()
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(runtime.root_entity(), Some(root));
    let plan = runtime.current_plan().expect("nonempty HUD plan");
    assert!(plan.text_runs.iter().any(|run| run.shadow));
    if plan.screen == ClassicHudScreenKind::PlayingHud {
        assert!(
            plan.paint.iter().any(|paint| {
                matches!(paint.kind, ClassicHudPaintKind::VerticalGradient { .. })
            })
        );
    }
    assert_eq!(
        world.get::<GlobalTransform>(root).unwrap().translation(),
        world.get::<Transform>(root).unwrap().translation
    );

    for entity in children_set.iter().copied() {
        assert_eq!(world.get::<ChildOf>(entity).unwrap().parent(), root);
        assert_eq!(
            world.get::<Visibility>(entity),
            Some(&Visibility::Inherited)
        );
        assert!(world.get::<InheritedVisibility>(entity).unwrap().get());
        assert!(world.get::<ViewVisibility>(entity).is_some());
        let info = world.get::<ClassicHudSpriteInfo>(entity).unwrap();
        let local = world.get::<Transform>(entity).unwrap();
        let expected_local = classic_hud_local_translation(info.paint.rect, info.paint.z).unwrap();
        let expected_world =
            classic_hud_world_translation(anchor, info.paint.rect, info.paint.z).unwrap();
        assert_eq!(local.translation.to_array(), expected_local);
        assert_eq!(
            world
                .get::<GlobalTransform>(entity)
                .unwrap()
                .translation()
                .to_array(),
            expected_world,
            "root camera anchor is applied exactly once"
        );
    }
    children_set
}

fn assert_retired_hud_entities_are_gone(app: &mut App, retired: &BTreeSet<Entity>) {
    let world = app.world();
    for entity in retired {
        assert!(
            world.get_entity(*entity).is_err(),
            "retired HUD entity survived its accepted empty/replacement screen: {entity:?}"
        );
    }
}

#[test]
fn hud_root_visibility_propagates_and_empty_transitions_do_not_orphan_children() {
    enum Phase {
        Playing,
        Opening,
        Paused,
        None,
    }

    let anchor = ClassicHudOverlayAnchor::from_camera_translation([37.0, -19.0, 0.0]).unwrap();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    // Real LogPlugin preserves the B0004 warning as observable test evidence;
    // this regression must never depend on suppressing it.
    app.add_plugins(bevy::log::LogPlugin::default());
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::camera::visibility::VisibilityPlugin);
    app.add_plugins(ClassicHudPlugin::new(synthetic_ui_assets(), anchor));
    // VisibilityPlugin's installed bounds system also reads this 3D asset
    // collection. Supply exactly the resource its real system needs without
    // introducing a renderer or substituting a stub visibility pass.
    app.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
    app.update();

    let status = status_with_life_and_xp(160, 160, 2);
    let first = apply_classic_hud_frame(
        app.world_mut(),
        playing_frame(meta(1, 1), status, hud_view_from_status(status, 5)),
    )
    .unwrap();
    // This update runs the actual Bevy Transform/Visibility propagation and
    // Last-schedule parent-component validator used by the native app.
    app.update();
    let mut retired = assert_propagated_hud_graph(
        &mut app,
        anchor,
        first.root.expect("visible HUD root"),
        first.sprite_count,
    );
    retired.insert(first.root.unwrap());
    println!(
        "[hud-visibility] initial root={:?} children={} paint={} text_runs={}",
        first.root, first.sprite_count, first.paint_count, first.text_run_count
    );

    for (index, phase) in [
        Phase::Paused,
        Phase::Playing,
        Phase::None,
        Phase::Opening,
        Phase::Paused,
        Phase::Playing,
    ]
    .into_iter()
    .enumerate()
    {
        let m = meta(index as u64 + 2, index as u64 + 2);
        let result = match phase {
            Phase::Playing => apply_classic_hud_frame(
                app.world_mut(),
                playing_frame(m, status, hud_view_from_status(status, 5)),
            ),
            Phase::Opening => apply_classic_hud_frame(
                app.world_mut(),
                opening_frame(m, status, canonical_offers(), canonical_choices()),
            ),
            Phase::Paused => apply_classic_hud_frame(
                app.world_mut(),
                ClassicHudAcceptedFrame::new(
                    m,
                    status,
                    UiSnapshotView::from_semantic(m.ui_revision(), UiScreenSemanticView::Pause),
                    ClassicHudOpeningOffer::NotDisplayed,
                ),
            ),
            Phase::None => apply_classic_hud_frame(
                app.world_mut(),
                ClassicHudAcceptedFrame::new(
                    m,
                    status,
                    UiSnapshotView::from_semantic(m.ui_revision(), UiScreenSemanticView::None),
                    ClassicHudOpeningOffer::NotDisplayed,
                ),
            ),
        };
        let report = result.unwrap();
        app.update();
        assert_retired_hud_entities_are_gone(&mut app, &retired);
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
        assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 1);
        if report.root.is_none() {
            assert_eq!(report.sprite_count, 0);
            assert_eq!(hud_entity_count(&mut app), 0);
            continue;
        }
        retired = assert_propagated_hud_graph(
            &mut app,
            anchor,
            report.root.unwrap(),
            report.sprite_count,
        );
        retired.insert(report.root.unwrap());
    }

    let reset = reset_classic_hud(app.world_mut()).unwrap();
    assert_eq!(reset.removed_images, 10);
    assert_eq!(reset.removed_meshes, 1);
    assert_eq!(reset.removed_materials, 1);
    app.update();
    assert_retired_hud_entities_are_gone(&mut app, &retired);
    assert_eq!(hud_entity_count(&mut app), 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 0);
    assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 0);
    println!(
        "[hud-visibility] reset retired_entities={} live_markers={} images={} meshes={} materials={}",
        retired.len(),
        hud_entity_count(&mut app),
        app.world().resource::<Assets<Image>>().len(),
        app.world().resource::<Assets<Mesh>>().len(),
        app.world().resource::<Assets<ColorMaterial>>().len()
    );
}

// ---------------------------------------------------------------------------
// Real-asset opt-in tests (read-only local snapshot)
// ---------------------------------------------------------------------------

fn real_ui_assets() -> Option<ClassicUiAssets> {
    let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
        return None;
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
    let pack = d2s_classic_assets::LocalClassicPack::open(&root, &provenance)
        .expect("open validated local classic pack");
    Some(ClassicUiAssets::from_reader_default(&pack).expect("load real bounded Classic UI subset"))
}

fn crop_opaque_count(assets: &ClassicUiAssets, asset: ClassicUiAssetId, rect: URect) -> usize {
    let image = assets.texture(asset).image();
    let mut count = 0usize;
    for y in 0..rect.height {
        for x in 0..rect.width {
            if let Some(pixel) = image.pixel(rect.x + x, rect.y + y)
                && pixel[3] > 0
            {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn real_classic_hud_assets_and_playing_frame_opt_in() {
    let Some(assets) = real_ui_assets() else {
        eprintln!(
            "skipped real_classic_hud_assets_and_playing_frame_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    assert_eq!(
        assets.manifest_source_byte_len(),
        d2s_classic_assets::ui::UI_MANIFEST_BYTES
    );
    assert_eq!(
        assets.manifest_source_sha256_hex(),
        d2s_classic_assets::ui::UI_MANIFEST_SHA256
    );
    assert_eq!(
        assets.text_color("blue").unwrap(),
        ClassicUiRgba::rgb(105, 105, 255)
    );
    assert_eq!(
        assets.text_color("gold").unwrap(),
        ClassicUiRgba::rgb(199, 179, 119)
    );

    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let status = ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(1, 2, 2, 0).unwrap(),
        1234,
        ClassicHudSkillStatus::NotLearned,
    );
    let hud = hud_view_from_status(status, 5);
    let report = apply_classic_hud_frame(app.world_mut(), playing_frame(meta(1, 1), status, hud))
        .expect("real playing HUD");
    assert_eq!(report.screen, ClassicHudScreenKind::PlayingHud);
    assert_eq!(report.page_image_count, 10);

    // Real source page images registered once each with source bytes intact.
    {
        let world = app.world();
        let images = world.resource::<Assets<Image>>();
        assert_eq!(images.len(), 10);
        let pages = world
            .resource::<ClassicHudRuntime>()
            .page_assets()
            .expect("page handles");
        for id in ClassicUiAssetId::ALL {
            let texture = assets.texture(id);
            let page = pages.get(id).unwrap();
            let image = images.get(pages.image(id).unwrap()).unwrap();
            assert_eq!(
                image.size(),
                UVec2::new(texture.size().width, texture.size().height)
            );
            assert_eq!(
                image.texture_descriptor.format,
                TextureFormat::Rgba8UnormSrgb
            );
            assert!(matches!(
                &image.sampler,
                ImageSampler::Descriptor(descriptor)
                    if *descriptor == bevy::image::ImageSamplerDescriptor::nearest()
            ));
            assert_eq!(
                image.data.as_ref().unwrap().as_slice(),
                texture.image().pixels()
            );
            assert_eq!(page.source_sha256(), texture.source_sha256());
            assert_eq!(page.source_byte_len(), texture.source_byte_len());
        }
    }

    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    let life_fill = plan.life_fill.unwrap();
    assert_eq!(life_fill.height_px, 76);
    assert_eq!(
        life_fill.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(30, 511, 80, 76)
    );
    assert_eq!(life_fill.source, URect::new(0, 4, 80, 76));
    assert!(crop_opaque_count(&assets, ClassicUiAssetId::Life, life_fill.source) > 0);
    let glass = plan.paint_by_part(ClassicHudPart::LifeGlass).unwrap();
    assert!(
        crop_opaque_count(
            &assets,
            ClassicUiAssetId::LifeGlass,
            glass.source_crop().unwrap().source
        ) > 0
    );
    let mana_fill = plan.mana_fill.unwrap();
    assert_eq!(mana_fill.height_px, 80);
    assert!(crop_opaque_count(&assets, ClassicUiAssetId::Mana, mana_fill.source) > 0);
    let panel = plan.paint_by_part(ClassicHudPart::ControlPanel).unwrap();
    assert_eq!(
        panel.source_crop().unwrap().source,
        URect::new(0, 0, 800, 104)
    );
    assert!(
        crop_opaque_count(
            &assets,
            ClassicUiAssetId::ControlPanel,
            panel.source_crop().unwrap().source
        ) > 0
    );
    let right = plan.paint_by_part(ClassicHudPart::SkillRightIcon).unwrap();
    let left = plan.paint_by_part(ClassicHudPart::SkillLeftIcon).unwrap();
    assert_eq!(
        left.source_crop().unwrap().source,
        URect::new(96, 0, 48, 48)
    );
    assert_eq!(
        right.source_crop().unwrap().source,
        URect::new(96, 0, 48, 48)
    );
    assert!(
        crop_opaque_count(
            &assets,
            ClassicUiAssetId::SkillIconsGeneric,
            URect::new(96, 0, 48, 48)
        ) > 0
    );

    let run_text = |kind: ClassicHudTextKind| {
        plan.text_runs
            .iter()
            .find(|run| run.kind == kind)
            .unwrap()
            .text
            .clone()
    };
    assert_eq!(run_text(ClassicHudTextKind::LifeLabel), "Life: 76 / 80");
    assert_eq!(run_text(ClassicHudTextKind::ManaLabel), "Mana: 35 / 35");
    assert_eq!(run_text(ClassicHudTextKind::Kills), "1,234 kills");
    let xp = plan.xp_fill.unwrap();
    assert_eq!(xp.width_px, 48);
    assert_eq!(
        xp.rect,
        d2s_bevy::classic::hud::ClassicHudRect::new(256, 560, 48, 4)
    );

    // Real glyph cell crops and (+1,+1) shadow placements inside real pages.
    for run in &plan.text_runs {
        let layout = assets.layout_text(run.font, &run.text).unwrap();
        assert_eq!(run.placements.len(), layout.placements.len());
        for (prepared, source) in run.placements.iter().zip(layout.placements.iter()) {
            assert_eq!(prepared.cell_source, source.source);
            assert_eq!(prepared.advance, source.advance);
            assert_eq!(prepared.pen_x, source.pen_x);
            if let Some(main) = prepared.main {
                validate_classic_hud_crop(run.asset, main.source, run.asset.expected_size())
                    .unwrap();
            }
            if let Some(shadow) = prepared.shadow {
                validate_classic_hud_crop(run.asset, shadow.source, run.asset.expected_size())
                    .unwrap();
                let main = prepared.main.unwrap();
                assert_eq!(shadow.rect.x, main.rect.x + 1);
                assert_eq!(shadow.rect.y, main.rect.y + 1);
            }
        }
    }
    assert!(crop_opaque_count(&assets, ClassicUiAssetId::Font16, URect::new(0, 0, 14, 16)) > 0);

    // CPU pixel sanity on real glyphs: the composed Life label is non-empty,
    // white-tinted glyph pixels preserve source RGB and the black shadow is
    // visible under transparent glyph pixels.
    let composed = composite_hud_screen(&assets, &plan);
    let mut opaque = 0usize;
    let mut shadow_only = 0usize;
    let mut white_matches_source = 0usize;
    let life_run = plan
        .text_runs
        .iter()
        .find(|run| run.kind == ClassicHudTextKind::LifeLabel)
        .unwrap();
    let font16 = assets.texture(ClassicUiAssetId::Font16).image();
    for y in life_run.canvas.y..life_run.canvas.y + life_run.canvas.height {
        for x in life_run.canvas.x..life_run.canvas.x + life_run.canvas.width {
            let pixel = pixel_at(&plan, &composed, x, y);
            if pixel[3] == 255 {
                opaque += 1;
            }
            if pixel == [0, 0, 0, 255] {
                shadow_only += 1;
            }
        }
    }
    // Find one first-glyph pixel with nonzero main alpha and check the white
    // tint preserves the decoded source RGB at that exact screen position.
    if let Some(first) = life_run.placements.first()
        && let Some(main) = first.main
    {
        let first_advance =
            life_run.canvas.x + u32::try_from(life_run.placements[0].advance).unwrap();
        for dy in 0..main.rect.height {
            for dx in 0..main.rect.width {
                let x = main.rect.x + dx;
                let y = main.rect.y + dy;
                if x >= first_advance {
                    break;
                }
                let source_pixel = font16
                    .pixel(main.source.x + dx, main.source.y + dy)
                    .unwrap();
                if source_pixel[3] == 255 {
                    let composed_pixel = pixel_at(&plan, &composed, x, y);
                    assert_eq!(&composed_pixel[..3], &source_pixel[..3]);
                    assert_eq!(composed_pixel[3], 255);
                    white_matches_source += 1;
                }
            }
        }
    }
    assert!(opaque > 0, "real glyph pixels compose opaque");
    assert!(shadow_only > 0, "real black shadow pixels remain visible");
    assert!(
        white_matches_source > 0,
        "white tint preserves source glyph pixels"
    );
}

#[test]
fn real_classic_hud_opening_hand_and_selected_icons_opt_in() {
    let Some(assets) = real_ui_assets() else {
        eprintln!(
            "skipped real_classic_hud_opening_hand_and_selected_icons_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let status = status_full_unlearned();
    let mut app = hud_app(assets.clone(), ClassicHudOverlayAnchor::CALIBRATION);
    let frame = opening_frame(meta(1, 1), status, canonical_offers(), canonical_choices());
    let report = apply_classic_hud_frame(app.world_mut(), frame).expect("real opening hand");
    assert_eq!(report.screen, ClassicHudScreenKind::OpeningFirstHand);
    let plan = app
        .world()
        .resource::<ClassicHudRuntime>()
        .current_plan()
        .unwrap()
        .clone();
    assert_eq!(plan.cards.len(), 3);
    assert_eq!(plan.opening_modal_height, Some(222));
    let expected_icons: [(ClassicHudOpeningSkill, URect, u32); 3] = [
        (
            ClassicHudOpeningSkill::FireBolt,
            URect::new(0, 0, 48, 48),
            0,
        ),
        (
            ClassicHudOpeningSkill::ChargedBolt,
            URect::new(192, 0, 48, 48),
            4,
        ),
        (
            ClassicHudOpeningSkill::IceBolt,
            URect::new(288, 0, 48, 48),
            6,
        ),
    ];
    for (index, card) in plan.cards.iter().enumerate() {
        let (skill, rect, frame_index) = expected_icons[index];
        assert_eq!(card.skill, skill);
        assert_eq!(card.icon_crop, rect);
        assert_eq!(card.icon_source, ClassicUiAssetId::SkillIconsSor);
        let icon = assets.skill_icon(skill.icon_id());
        assert_eq!(icon.frame(), frame_index, "source sheet frame index");
        assert_eq!(icon.source(), rect);
        assert!(crop_opaque_count(&assets, ClassicUiAssetId::SkillIconsSor, rect) > 0);
        let title_run = &plan.text_runs[usize::from(card.title_run)];
        assert_eq!(title_run.text, skill.name());
        let brief_run = &plan.text_runs[usize::from(card.brief_run)];
        assert_eq!(brief_run.text, "New skill");
        let key_run = &plan.text_runs[usize::from(card.key_run)];
        assert_eq!(key_run.text, (index + 1).to_string());
        assert!(!card.description_rendered);
        assert_eq!(
            card.description_text_id,
            skill.expected_description_text_id()
        );
    }
    let heading = plan
        .text_runs
        .iter()
        .find(|run| run.kind == ClassicHudTextKind::OpeningHeading)
        .unwrap();
    assert_eq!(heading.text, "Level Up");
    assert_eq!(
        heading.total_advance,
        assets
            .font(ClassicUiFontKind::Font42)
            .layout_ascii("Level Up")
            .unwrap()
            .total_advance
    );

    // Selected opening skill icons and exact unit shutters from real assets.
    for (seq, (skill, rect, remaining, recharge, ready, expected_height)) in [
        (
            ClassicHudOpeningSkill::FireBolt,
            URect::new(0, 0, 48, 48),
            24_500i64,
            25_500i64,
            false,
            46u32,
        ),
        (
            ClassicHudOpeningSkill::ChargedBolt,
            URect::new(192, 0, 48, 48),
            40_000,
            40_800,
            false,
            47,
        ),
        (
            ClassicHudOpeningSkill::IceBolt,
            URect::new(288, 0, 48, 48),
            0,
            36_000,
            true,
            0,
        ),
        (
            ClassicHudOpeningSkill::FireBolt,
            URect::new(0, 0, 48, 48),
            1,
            25_500,
            false,
            0,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = u64::try_from(seq + 2).unwrap();
        let status = ClassicHudStatus::new(
            ClassicHudLife::new(160, 160).unwrap(),
            ClassicHudMana::new(35, 35).unwrap(),
            ClassicHudProgress::new(1, 0, 0, 0).unwrap(),
            0,
            ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
                skill,
                ClassicHudCooldown::new(remaining, recharge, ready).unwrap(),
            )),
        );
        let hud = hud_view_from_status(status, 5);
        apply_classic_hud_frame(app.world_mut(), playing_frame(meta(seq, seq), status, hud))
            .expect("real selected skill frame");
        let plan = app
            .world()
            .resource::<ClassicHudRuntime>()
            .current_plan()
            .unwrap()
            .clone();
        let left = plan.paint_by_part(ClassicHudPart::SkillLeftIcon).unwrap();
        assert_eq!(
            left.source_crop().unwrap().source,
            URect::new(96, 0, 48, 48)
        );
        let right = plan.paint_by_part(ClassicHudPart::SkillRightIcon).unwrap();
        assert_eq!(right.source_crop().unwrap().source, rect);
        let cooldown = plan.cooldown.unwrap();
        assert_eq!(cooldown.skill, skill);
        assert_eq!(cooldown.remaining_units, remaining);
        assert_eq!(cooldown.recharge_units, recharge);
        assert_eq!(cooldown.ready, ready);
        assert_eq!(cooldown.shutter_height_px, expected_height);
        if expected_height > 0 {
            let shutter = plan
                .paint_by_part(ClassicHudPart::SkillRightShutter)
                .unwrap();
            assert_eq!(
                shutter.rect,
                d2s_bevy::classic::hud::ClassicHudRect::new(635, 552, 48, expected_height)
            );
            assert_eq!(solid_color_of(shutter), Some(CLASSIC_HUD_SHUTTER_RGBA));
        } else {
            assert!(
                plan.paint_by_part(ClassicHudPart::SkillRightShutter)
                    .is_none()
            );
        }
    }
}
