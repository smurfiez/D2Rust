//! Bounded real-media opt-in for the empty Sorceress gear composition.
//!
//! No real media is embedded or committed. Set `D2S_CLASSIC_ASSETS_ROOT` to
//! the explicit validated Classic snapshot directory (for example the local
//! import snapshot, not an alternate worktree path) and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`. Without the environment variable this
//! test does nothing and passes.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use d2s_classic_assets::{
    AssetRelPath, GearBinLimits, GearClassManifest, GearClassProfile, GearComposeLimits,
    GearCompositionPass, GearEquipment, GearMetadata, LocalClassicPack, SLICE_MAX_FILE_BYTES,
    compose_resolved_gear_frame, load_resolved_gear_sheets_with_stats, resolve_idle_gear_animation,
    sha256_bytes, to_hex,
};

const EXPECTED_GEAR_JSON_BYTES: usize = 133_296;
const EXPECTED_GEAR_JSON_SHA: &str =
    "efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead";
const EXPECTED_SORCERESS_JSON_BYTES: usize = 190_596;
const EXPECTED_SORCERESS_JSON_SHA: &str =
    "4dec08435b7e661d154b2922aa223ecd92a758f43c9053351e976b466ec5279f";
const EXPECTED_OUTPUT_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

#[test]
fn real_gear_sorceress_opt_in() {
    let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
        eprintln!("skipped real_gear_sorceress_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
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
    let pack = LocalClassicPack::open(&root, &provenance).expect("open validated local pack");

    // Verify the local manifests used by this bounded real case.
    let gear_rel = AssetRelPath::parse("gear.json").unwrap();
    let gear_bytes = pack
        .read_verified_manifest(&gear_rel, SLICE_MAX_FILE_BYTES)
        .expect("verified gear.json manifest");
    assert_eq!(gear_bytes.len(), EXPECTED_GEAR_JSON_BYTES);
    let gear_sha = to_hex(&sha256_bytes(&gear_bytes));
    assert_eq!(gear_sha, EXPECTED_GEAR_JSON_SHA);

    let sorceress_rel = AssetRelPath::parse("gear/sorceress.json").unwrap();
    let sorceress_bytes = pack
        .read_retained_file(&sorceress_rel, SLICE_MAX_FILE_BYTES)
        .expect("retained gear/sorceress.json manifest");
    assert_eq!(sorceress_bytes.len(), EXPECTED_SORCERESS_JSON_BYTES);
    let sorceress_sha = to_hex(&sha256_bytes(&sorceress_bytes));
    assert_eq!(sorceress_sha, EXPECTED_SORCERESS_JSON_SHA);

    let metadata = GearMetadata::from_json_bytes(&gear_bytes).expect("parse gear.json");
    assert_eq!(metadata.palette_rgb().len(), 256);
    assert_eq!(metadata.colors().len(), 21);
    assert_eq!(metadata.color_maps().len(), 8);
    assert_eq!(metadata.items().len(), 448);
    assert_eq!(metadata.uniques().len(), 336);
    assert_eq!(metadata.affixes().len(), 235);
    assert!(metadata.classes().iter().any(|class| class == "sorceress"));

    let manifest =
        GearClassManifest::from_json_bytes(&sorceress_bytes).expect("parse gear/sorceress.json");
    assert_eq!(manifest.token(), "SO");
    assert_eq!(manifest.loadouts().len(), 2);
    assert_eq!(manifest.loadouts()[0].weapon_class(), "STF");
    assert_eq!(
        manifest.loadouts()[0]
            .layers()
            .get(&d2s_classic_assets::GearComponent::Rh)
            .map(String::as_str),
        Some("BST")
    );
    assert_eq!(manifest.sheets().len(), 1_289);
    let unique_stems: BTreeSet<&str> = manifest.sheets().values().map(String::as_str).collect();
    assert_eq!(unique_stems.len(), 1_256);
    let alias_count = manifest
        .sheets()
        .iter()
        .filter(|(key, stem)| key.as_string() != **stem)
        .count();
    assert_eq!(alias_count, 33);
    assert_eq!(manifest.anims().len(), 69);

    let profile = GearClassProfile::sorceress_evidenced();
    let equipment = GearEquipment::new();
    let started_load = Instant::now();
    let resolved = resolve_idle_gear_animation(&metadata, &manifest, &profile, &equipment)
        .expect("resolve empty Sorceress STF/NU loadout");
    assert_eq!(resolved.weapon_class(), "STF");
    assert_eq!(resolved.mode(), "NU");
    assert_eq!(resolved.animation_key(), "STF-NU");
    assert_eq!(resolved.fps(), 12.5);
    assert_eq!(resolved.directions(), 16);
    assert_eq!(resolved.frames(), 8);
    assert_eq!(resolved.layers().len(), 8);
    let component_order: Vec<&str> = resolved
        .layers()
        .iter()
        .map(|layer| layer.component().code())
        .collect();
    assert_eq!(
        component_order,
        vec!["RA", "LG", "TR", "LA", "S1", "S2", "HD", "RH"]
    );
    for layer in resolved.layers() {
        assert_eq!(layer.shadow(), 1);
        assert_eq!(layer.blend(), None);
        assert!(layer.tint().is_none());
        assert_eq!(layer.sheet_key().variant(), {
            if layer.component() == d2s_classic_assets::GearComponent::Rh {
                "BST"
            } else {
                "LIT"
            }
        });
    }
    assert_eq!(
        resolved
            .draw_order(4, 0)
            .unwrap()
            .iter()
            .map(|&index| resolved.layers()[usize::from(index)].component().code())
            .collect::<Vec<_>>(),
        vec!["RA", "LG", "TR", "S1", "HD", "RH", "LA", "S2"]
    );

    let loaded = load_resolved_gear_sheets_with_stats(
        &pack,
        profile.class_id(),
        &resolved,
        GearBinLimits::default(),
    )
    .expect("load 8 actual gear pages through retained pack reads");
    assert_eq!(loaded.len(), 8);
    for page in &loaded {
        assert_eq!(page.sheet().directions, 16);
        assert_eq!(page.sheet().frames_per_direction, 8);
        assert_eq!(page.sheet().layout_version, 1);
    }
    let compressed_bytes: usize = loaded.iter().map(|page| page.compressed_bytes()).sum();
    let decompressed_bytes: usize = loaded.iter().map(|page| page.decompressed_bytes()).sum();
    let payload_bytes: usize = loaded
        .iter()
        .map(|page| page.sheet().pixel_payload_len())
        .sum();
    let sheets: Vec<_> = loaded
        .into_iter()
        .map(|page| page.sheet().clone())
        .collect();
    let load_ms = started_load.elapsed().as_secs_f64() * 1000.0;

    let started_compose = Instant::now();
    let composed = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &sheets,
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .expect("compose empty Sorceress STF-NU direction 4 frame 0");
    let compose_ms = started_compose.elapsed().as_secs_f64() * 1000.0;
    let bounds = composed.bounds();
    let output_sha = to_hex(&sha256_bytes(composed.image().pixels()));
    eprintln!(
        "real gear Sorceress STF-NU d=4 f=0: manifests gear.json={gear_sha} ({EXPECTED_GEAR_JSON_BYTES} B), gear/sorceress.json={sorceress_sha} ({EXPECTED_SORCERESS_JSON_BYTES} B); layers={} loaded compressed={compressed_bytes} B decompressed={decompressed_bytes} B payload={payload_bytes} B; bounds x={} y={} {}x{}; opaque={}; rgba={} B; sha256={}; load+resolve {:.2} ms, compose {:.2} ms (one bounded sample, not a large-run FPS claim)",
        resolved.layers().len(),
        bounds.x,
        bounds.y,
        bounds.width,
        bounds.height,
        composed.opaque_pixels(),
        composed.image().pixels().len(),
        output_sha,
        load_ms,
        compose_ms
    );
    assert_eq!((bounds.x, bounds.y), (-40, -68));
    assert_eq!((bounds.width, bounds.height), (54, 72));
    assert_eq!(composed.opaque_pixels(), 1_132);
    assert_eq!(composed.image().pixels().len(), 54 * 72 * 4);
    assert_eq!(output_sha, EXPECTED_OUTPUT_SHA);
}
