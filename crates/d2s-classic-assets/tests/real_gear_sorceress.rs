//! Bounded real-media opt-in for Sorceress gear composition and the gear
//! correction regressions (unloaded SH, shield/bow, blend/shadow metadata,
//! real dual-wield, Necromancer S3 rejection).
//!
//! No real media is embedded or committed. Set `D2S_CLASSIC_ASSETS_ROOT` to
//! the explicit validated Classic snapshot directory (for example the local
//! import snapshot, not an alternate worktree path) and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`. Without the environment variable this
//! test does nothing and passes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;

use d2s_classic_assets::{
    AssetRelPath, EquippedGearItem, GearBinLimits, GearClassManifest, GearClassProfile,
    GearComponent, GearComposeLimits, GearComposedFrame, GearCompositionPass, GearEquipment,
    GearMetadata, GearUnloadedReason, LocalClassicPack, ResolvedGearAnimation,
    SLICE_MAX_FILE_BYTES, compose_resolved_gear_frame, load_resolved_gear_sheets_with_stats,
    resolve_idle_gear_animation, sha256_bytes, to_hex,
};

const EXPECTED_GEAR_JSON_BYTES: usize = 133_296;
const EXPECTED_GEAR_JSON_SHA: &str =
    "efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead";
const EXPECTED_SORCERESS_JSON_BYTES: usize = 190_596;
const EXPECTED_SORCERESS_JSON_SHA: &str =
    "4dec08435b7e661d154b2922aa223ecd92a758f43c9053351e976b466ec5279f";
const EXPECTED_OUTPUT_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";
const EXPECTED_EAGLE_NO_SHIELD_SHA: &str =
    "baee28e135e9e8c7697ab5b26de6e5334403b97a0f1ebc00a9c368946a0ff973";
const EXPECTED_EAGLE_BUCKLER_SHA: &str =
    "498ef8e0aa2e4a9911b190b47da2c3871c14ab69bec0e2ab2773af4d10090596";
const EXPECTED_SHORT_BOW_SHA: &str =
    "e897e579a8d36a944ffaaeb6ac98a4e25025ad6b3874ff75c8835007719b92e1";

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
        assert_eq!(layer.sheet_key().unwrap().variant(), {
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
    assert!(loaded.iter().all(Option::is_some));
    for page in loaded.iter().flatten() {
        assert_eq!(page.sheet().directions, 16);
        assert_eq!(page.sheet().frames_per_direction, 8);
        assert_eq!(page.sheet().layout_version, 1);
    }
    let compressed_bytes: usize = loaded
        .iter()
        .flatten()
        .map(|page| page.compressed_bytes())
        .sum();
    let decompressed_bytes: usize = loaded
        .iter()
        .flatten()
        .map(|page| page.decompressed_bytes())
        .sum();
    let payload_bytes: usize = loaded
        .iter()
        .flatten()
        .map(|page| page.sheet().pixel_payload_len())
        .sum();
    let sheets: Vec<Option<_>> = loaded
        .into_iter()
        .map(|slot| slot.map(|page| page.sheet().clone()))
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

    // --- Correction regressions against real retained metadata/pages ---

    // 1. Sorceress Eagle Orb (RH:OB1 / 1HS) without a shield: SH is a
    // genuinely unloaded hand layer (null frames in reference), not an error;
    // weapon and armor layers still compose nonempty supported pixels.
    let eagle_only = GearEquipment::new().with_weapon(EquippedGearItem::new("Eagle Orb"));
    let eagle_resolved = resolve_idle_gear_animation(&metadata, &manifest, &profile, &eagle_only)
        .expect("one-handed Eagle Orb with no shield resolves with unloaded SH");
    assert_eq!(eagle_resolved.weapon_class(), "1HS");
    assert_eq!(eagle_resolved.layers().len(), 9);
    assert_eq!(eagle_resolved.loaded_layer_count(), 8);
    let eagle_sh = &eagle_resolved.layers()[7];
    assert_eq!(eagle_sh.component(), GearComponent::Sh);
    assert!(eagle_sh.is_unloaded());
    assert_eq!(
        eagle_sh.unloaded_reason(),
        Some(GearUnloadedReason::HandEquipmentAbsent)
    );
    assert_eq!(eagle_sh.sheet_key(), None);
    assert_eq!(eagle_sh.sheet_stem(), None);
    assert_eq!(eagle_sh.tint(), None);
    assert_eq!(
        eagle_resolved.draw_order(4, 0).unwrap(),
        &[8, 0, 1, 2, 3, 4, 6, 5, 7]
    );
    let (eagle_composed, eagle_slots, _, _) =
        compose_real_case(&pack, profile.class_id(), &metadata, &eagle_resolved);
    assert_eq!(eagle_slots.len(), 9);
    assert!(!eagle_slots[7]);
    assert!(eagle_slots[..7].iter().all(|&loaded| loaded));
    assert!(eagle_slots[8]);
    let eagle_bounds = eagle_composed.bounds();
    let eagle_sha = to_hex(&sha256_bytes(eagle_composed.image().pixels()));
    assert_eq!((eagle_bounds.x, eagle_bounds.y), (-27, -64));
    assert_eq!((eagle_bounds.width, eagle_bounds.height), (41, 68));
    assert_eq!(eagle_composed.opaque_pixels(), 1_135);
    assert_eq!(eagle_sha, EXPECTED_EAGLE_NO_SHIELD_SHA);
    assert!(eagle_composed.opaque_pixels() > 0);

    // Same Eagle Orb + Buckler: SH resolves to the actual SH-BUC-NU-HTH sheet
    // via the SH layer's HTH weaponClass, loads and contributes visible pixels.
    let eagle_buckler = eagle_only
        .clone()
        .with_shield(EquippedGearItem::new("Buckler"));
    let buckler_resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile, &eagle_buckler)
            .expect("Eagle Orb with Buckler resolves SH");
    assert_eq!(buckler_resolved.weapon_class(), "1HS");
    assert_eq!(buckler_resolved.layers().len(), 9);
    assert_eq!(buckler_resolved.loaded_layer_count(), 9);
    let buckler_sh = &buckler_resolved.layers()[7];
    assert_eq!(buckler_sh.component(), GearComponent::Sh);
    assert!(!buckler_sh.is_unloaded());
    assert_eq!(buckler_sh.sheet_key().unwrap().as_string(), "SH-BUC-NU-HTH");
    assert_eq!(buckler_sh.sheet_stem(), Some("SH-BUC-NU-HTH"));
    assert_eq!(buckler_sh.sheet_key().unwrap().variant(), "BUC");
    assert_eq!(buckler_sh.sheet_key().unwrap().weapon_class(), "HTH");
    let (buckler_composed, buckler_slots, _, _) =
        compose_real_case(&pack, profile.class_id(), &metadata, &buckler_resolved);
    assert_eq!(buckler_slots.len(), 9);
    assert!(buckler_slots.iter().all(|&loaded| loaded));
    let buckler_bounds = buckler_composed.bounds();
    let buckler_sha = to_hex(&sha256_bytes(buckler_composed.image().pixels()));
    assert_eq!((buckler_bounds.x, buckler_bounds.y), (-27, -64));
    assert_eq!((buckler_bounds.width, buckler_bounds.height), (46, 68));
    assert_eq!(buckler_composed.opaque_pixels(), 1_224);
    assert_eq!(buckler_sha, EXPECTED_EAGLE_BUCKLER_SHA);
    assert_ne!(buckler_sha, eagle_sha);
    // The SH layer draws last in q0 and changes visible pixels vs no shield;
    // exact composition proves the actual SH frame was used.
    assert!(buckler_composed.opaque_pixels() > eagle_composed.opaque_pixels());

    // Short Bow (BOW / LH:SBW): all layers loaded and compose nonempty.
    let bow_only = GearEquipment::new().with_weapon(EquippedGearItem::new("Short Bow"));
    let bow_resolved = resolve_idle_gear_animation(&metadata, &manifest, &profile, &bow_only)
        .expect("Short Bow resolves BOW animation");
    assert_eq!(bow_resolved.weapon_class(), "BOW");
    assert_eq!(bow_resolved.layers().len(), 8);
    assert_eq!(bow_resolved.loaded_layer_count(), 8);
    assert!(
        bow_resolved
            .layers()
            .iter()
            .all(|layer| !layer.is_unloaded())
    );
    let bow_lh = bow_resolved
        .layers()
        .iter()
        .find(|layer| layer.component() == GearComponent::Lh)
        .unwrap();
    assert_eq!(bow_lh.sheet_key().unwrap().as_string(), "LH-SBW-NU-BOW");
    assert_eq!(bow_lh.sheet_stem(), Some("LH-SBW-NU-BOW"));
    let (bow_composed, bow_slots, _, _) =
        compose_real_case(&pack, profile.class_id(), &metadata, &bow_resolved);
    assert!(bow_slots.iter().all(|&loaded| loaded));
    let bow_bounds = bow_composed.bounds();
    let bow_sha = to_hex(&sha256_bytes(bow_composed.image().pixels()));
    assert_eq!((bow_bounds.x, bow_bounds.y), (-14, -64));
    assert_eq!((bow_bounds.width, bow_bounds.height), (32, 68));
    assert_eq!(bow_composed.opaque_pixels(), 1_025);
    assert_eq!(bow_sha, EXPECTED_SHORT_BOW_SHA);
    assert!(bow_composed.opaque_pixels() > 0);

    // Parse all seven real class manifests structurally. Only the Sorceress
    // profile is curated here; this is structural evidence, not full catalog
    // loadout support.
    let mut class_manifests = BTreeMap::new();
    for (class_id, token) in [
        ("amazon", "AM"),
        ("assassin", "AI"),
        ("barbarian", "BA"),
        ("druid", "DZ"),
        ("necromancer", "NE"),
        ("paladin", "PA"),
        ("sorceress", "SO"),
    ] {
        let bytes = pack
            .read_retained_file(
                &AssetRelPath::parse(&format!("gear/{class_id}.json")).unwrap(),
                SLICE_MAX_FILE_BYTES,
            )
            .unwrap_or_else(|error| panic!("read gear/{class_id}.json: {error}"));
        let parsed = GearClassManifest::from_json_bytes(&bytes)
            .unwrap_or_else(|error| panic!("parse gear/{class_id}.json: {error}"));
        assert_eq!(parsed.token(), token, "token for {class_id}");
        class_manifests.insert(class_id, parsed);
    }
    // Sorceress manifest in the map is equivalent to the earlier parse.
    assert_eq!(class_manifests["sorceress"].token(), manifest.token());

    // 3. Real Amazon blend metadata: 1HS-BL LA has blend=0 (reference alpha
    // 0.75), preserved for explicit UnsupportedBlend composition.
    let amazon = &class_manifests["amazon"];
    let amazon_bl = amazon.animation("1HS", "BL").expect("Amazon 1HS-BL");
    let amazon_la = amazon_bl
        .layers()
        .iter()
        .find(|layer| layer.component() == GearComponent::La)
        .unwrap();
    assert_eq!(amazon_la.shadow(), 1);
    assert_eq!(amazon_la.blend(), Some(0));
    let amazon_blend_count = amazon_bl
        .layers()
        .iter()
        .filter(|layer| layer.blend().is_some())
        .count();
    assert_eq!(amazon_blend_count, 1);

    // 4. Real Barbarian missing-shadow layers default to source false/0 (15
    // layers) and the manifest parses structurally.
    let barbarian = &class_manifests["barbarian"];
    let barbarian_zero_shadow_layers: usize = barbarian
        .anims()
        .values()
        .map(|animation| {
            animation
                .layers()
                .iter()
                .filter(|layer| layer.shadow() == 0)
                .count()
        })
        .sum();
    assert_eq!(barbarian_zero_shadow_layers, 15);
    let barbarian_1hs_th = barbarian.animation("1HS", "TH").unwrap();
    assert_eq!(
        barbarian_1hs_th
            .layers()
            .iter()
            .find(|layer| layer.component() == GearComponent::La)
            .unwrap()
            .shadow(),
        0
    );
    assert_eq!(
        barbarian_1hs_th
            .layers()
            .iter()
            .filter(|layer| layer.component() != GearComponent::La)
            .map(|layer| layer.shadow())
            .collect::<Vec<_>>(),
        vec![1, 1, 1, 1, 1, 1, 1, 1]
    );

    // 2. Real dual-wield: Assassin HT2 (Katar+Katar) and Barbarian 1SS
    // (Hand Axe+Hand Axe) resolve their actual loadout LH variants without a
    // synthetic LH-LIT-NU-* sheet (those do not exist in the real manifests).
    assert!(
        class_manifests["assassin"]
            .sheets()
            .keys()
            .all(|key| key.as_string() != "LH-LIT-NU-HT2")
    );
    assert!(
        class_manifests["barbarian"]
            .sheets()
            .keys()
            .all(|key| key.as_string() != "LH-LIT-NU-1SS")
    );
    let assassin_profile = GearClassProfile::new("assassin", "AI", "HT1", "NU").unwrap();
    let two_katars = GearEquipment::new()
        .with_weapon(EquippedGearItem::new("Katar"))
        .with_off_hand_weapon(EquippedGearItem::new("Katar"));
    let assassin_resolved = resolve_idle_gear_animation(
        &metadata,
        &class_manifests["assassin"],
        &assassin_profile,
        &two_katars,
    )
    .expect("real Assassin HT2 dual-wield resolves without LH-LIT sheet");
    assert_eq!(assassin_resolved.weapon_class(), "HT2");
    assert_eq!(assassin_resolved.layers().len(), 9);
    assert_eq!(assassin_resolved.loaded_layer_count(), 9);
    assert!(
        assassin_resolved
            .layers()
            .iter()
            .all(|layer| !layer.is_unloaded())
    );
    let assassin_lh = assassin_resolved
        .layers()
        .iter()
        .find(|layer| layer.component() == GearComponent::Lh)
        .unwrap();
    assert_eq!(assassin_lh.sheet_key().unwrap().variant(), "KTR");
    assert_eq!(assassin_lh.sheet_key().unwrap().weapon_class(), "HT2");
    assert_eq!(assassin_lh.sheet_stem(), Some("LH-KTR-NU-HT2"));
    let assassin_rh = assassin_resolved
        .layers()
        .iter()
        .find(|layer| layer.component() == GearComponent::Rh)
        .unwrap();
    assert_eq!(assassin_rh.sheet_key().unwrap().variant(), "KTR");
    assert_eq!(assassin_rh.sheet_stem(), Some("RH-KTR-NU-HT1"));

    let barbarian_profile = GearClassProfile::new("barbarian", "BA", "1SS", "NU").unwrap();
    let two_axes = GearEquipment::new()
        .with_weapon(EquippedGearItem::new("Hand Axe"))
        .with_off_hand_weapon(EquippedGearItem::new("Hand Axe"));
    let barbarian_resolved = resolve_idle_gear_animation(
        &metadata,
        &class_manifests["barbarian"],
        &barbarian_profile,
        &two_axes,
    )
    .expect("real Barbarian 1SS dual-wield resolves without LH-LIT sheet");
    assert_eq!(barbarian_resolved.weapon_class(), "1SS");
    assert_eq!(barbarian_resolved.layers().len(), 9);
    assert_eq!(barbarian_resolved.loaded_layer_count(), 9);
    assert!(
        barbarian_resolved
            .layers()
            .iter()
            .all(|layer| !layer.is_unloaded())
    );
    let barbarian_lh = barbarian_resolved
        .layers()
        .iter()
        .find(|layer| layer.component() == GearComponent::Lh)
        .unwrap();
    assert_eq!(barbarian_lh.sheet_key().unwrap().variant(), "HAX");
    assert_eq!(barbarian_lh.sheet_stem(), Some("LH-HAX-NU-1SS"));
    let barbarian_rh = barbarian_resolved
        .layers()
        .iter()
        .find(|layer| layer.component() == GearComponent::Rh)
        .unwrap();
    assert_eq!(barbarian_rh.sheet_key().unwrap().variant(), "HAX");
    assert_eq!(barbarian_rh.sheet_stem(), Some("RH-HAX-NU-1HS"));

    // 4b. Real Necromancer S3 remains typed UnsupportedGearBin, not unloaded
    // or fabricated as empty SH; its manifest still parses structurally.
    let necromancer = &class_manifests["necromancer"];
    assert_eq!(
        necromancer
            .sheets()
            .keys()
            .filter(|key| key.component() == GearComponent::S3)
            .count(),
        39
    );
    let necromancer_profile = GearClassProfile::new("necromancer", "NE", "1HS", "NU").unwrap();
    let necro_error = resolve_idle_gear_animation(
        &metadata,
        necromancer,
        &necromancer_profile,
        &GearEquipment::new(),
    )
    .expect_err("Necromancer S3 must remain explicitly unsupported");
    let d2s_classic_assets::ClassicAssetError::UnsupportedGearBin { reason } = necro_error else {
        panic!("expected typed UnsupportedGearBin, got {necro_error:?}");
    };
    assert!(reason.contains("S3"), "reason: {reason}");
    let necro_head_eq = GearEquipment::new().with_shield(EquippedGearItem::new("Preserved Head"));
    let necro_item_error =
        resolve_idle_gear_animation(&metadata, necromancer, &necromancer_profile, &necro_head_eq)
            .expect_err("Necromancer S3 item must remain explicitly unsupported");
    assert!(matches!(
        necro_item_error,
        d2s_classic_assets::ClassicAssetError::UnsupportedGearBin { .. }
    ));
}

fn compose_real_case(
    pack: &LocalClassicPack,
    class_id: &str,
    metadata: &GearMetadata,
    resolved: &ResolvedGearAnimation,
) -> (GearComposedFrame, Vec<bool>, usize, usize) {
    let loaded =
        load_resolved_gear_sheets_with_stats(pack, class_id, resolved, GearBinLimits::default())
            .expect("load resolved real gear sheets");
    let slots: Vec<bool> = loaded.iter().map(Option::is_some).collect();
    let compressed_bytes = loaded
        .iter()
        .flatten()
        .map(|page| page.compressed_bytes())
        .sum();
    let decompressed_bytes = loaded
        .iter()
        .flatten()
        .map(|page| page.decompressed_bytes())
        .sum();
    let sheets: Vec<Option<_>> = loaded
        .into_iter()
        .map(|slot| slot.map(|page| page.sheet().clone()))
        .collect();
    let composed = compose_resolved_gear_frame(
        metadata,
        resolved,
        &sheets,
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .expect("compose real gear frame");
    (composed, slots, compressed_bytes, decompressed_bytes)
}
