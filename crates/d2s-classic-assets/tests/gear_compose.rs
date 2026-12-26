//! Bounded synthetic tests for strict gear metadata, loadout resolution and
//! multi-layer composition. No real media is committed or embedded.

use std::io::Write;

use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, EquippedGearItem, GearBinLimits, GearBinSheet,
    GearClassManifest, GearClassProfile, GearComposeError, GearComposeLimits, GearCompositionPass,
    GearEquipment, GearItemTint, GearMetadata, GearMetadataError, PixelSize,
    compose_resolved_gear_frame, gear_bin_asset_path, load_gear_bin_sheet, resolve_gear_animation,
    resolve_idle_gear_animation,
};
use serde_json::{Map, Value, json};

const TRANSPARENT: [u8; 4] = [0, 0, 0, 0];

fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[usize::from(b0 >> 2)] as char);
        out.push(ALPHABET[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[usize::from(b2 & 0x3f)] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base_palette() -> Vec<u8> {
    let mut palette = vec![0u8; 768];
    for index in 1..256usize {
        let value = index as u8;
        palette[index * 3] = value;
        palette[index * 3 + 1] = 255u8.wrapping_sub(value);
        palette[index * 3 + 2] = value.wrapping_mul(3);
    }
    palette
}

fn color_map_values() -> Vec<u8> {
    let mut map = vec![0u8; 21 * 256];
    for color_index in 0..21 {
        for source in 0..256usize {
            map[color_index * 256 + source] = source as u8;
        }
    }
    // Color index 1 remaps a few nonzero source indices to other nonzero
    // palette indices so tint replacement is observable.
    map[256 + 1] = 5;
    map[256 + 2] = 6;
    map[256 + 5] = 7;
    map
}

fn base_metadata_value() -> Value {
    let mut maps = Map::new();
    for name in [
        "grey",
        "grey2",
        "gold",
        "brown",
        "greybrown",
        "invgrey",
        "invgrey2",
        "invgreybrown",
    ] {
        maps.insert(
            name.to_string(),
            Value::String(encode_base64(&color_map_values())),
        );
    }
    let colors: Vec<String> = (0..21).map(|index| format!("c{index:02}")).collect();
    json!({
        "classes": ["sorceress", "amazon"],
        "palette": encode_base64(&base_palette()),
        "colors": colors,
        "colorMaps": Value::Object(maps),
        "items": {
            "Test Helm": {"layers": {"HD": "CAP"}, "transform": "grey"},
            "Test Armor": {
                "layers": {"TR": "MED", "RA": "T1"},
                "transform": "grey"
            },
            "Test Armor Fallback": {
                "layers": {"TR": "ALT", "RA": "ALT"},
                "transform": "grey"
            },
            "Test Body NoTransform": {"layers": {"TR": "LIT"}},
            "Test Sword": {
                "layers": {"RH": "SWD"},
                "weaponClass": "1HS",
                "transform": "grey"
            },
            "Test TwoHand": {
                "layers": {"RH": "2HD"},
                "weaponClass": "1HS",
                "twoHandedClass": "2HS",
                "transform": "grey"
            },
            "Test Off": {
                "layers": {"RH": "OFF"},
                "weaponClass": "1HT",
                "transform": "grey"
            },
            "Test Shield": {"layers": {"SH": "SHL"}, "transform": "grey"},
            "Test Bow": {
                "layers": {"LH": "BOW"},
                "weaponClass": "BOW",
                "transform": "grey"
            },
            "Test NoTransform Shield": {"layers": {"SH": "NOT"}}
        },
        "uniques": {"gnasher": "c01", "thetest": "c02"},
        "affixes": {"Saintly": "c02"}
    })
}

fn parse_metadata(value: &Value) -> GearMetadata {
    GearMetadata::from_value(value).expect("synthetic metadata")
}

fn parse_manifest(value: &Value) -> GearClassManifest {
    GearClassManifest::from_value(value).expect("synthetic class manifest")
}

fn layer(component: &str, weapon_class: &str) -> Value {
    json!({"component": component, "weaponClass": weapon_class, "shadow": 1})
}

fn animation(
    directions: u32,
    frames: u32,
    layers: Vec<Value>,
    overrides: &[(u8, Vec<u8>)],
) -> Value {
    let layer_count = layers.len();
    let default: Vec<u8> = (0..layer_count as u8).collect();
    let mut order = Vec::new();
    for q in 0..directions {
        let chunk = overrides
            .iter()
            .find(|(key, _)| u32::from(*key) == q)
            .map(|(_, chunk)| chunk.as_slice())
            .unwrap_or(&default);
        for _ in 0..frames {
            order.extend_from_slice(chunk);
        }
    }
    let order_text: String = order
        .iter()
        .map(|index| char::from_digit(u32::from(*index), 16).unwrap())
        .collect();
    json!({
        "directions": directions,
        "frames": frames,
        "fps": 25,
        "layers": layers,
        "order": order_text
    })
}

fn manifest_value(
    token: &str,
    loadouts: Vec<Value>,
    anims: Value,
    sheets: Value,
    bare_hands: bool,
) -> Value {
    let mut object = Map::new();
    object.insert("token".to_string(), json!(token));
    object.insert("loadouts".to_string(), Value::Array(loadouts));
    object.insert("anims".to_string(), anims);
    object.insert("sheets".to_string(), sheets);
    if bare_hands {
        object.insert("bareHands".to_string(), json!(true));
    }
    Value::Object(object)
}

fn decompressed_bin(
    directions: u8,
    frames_per_direction: u16,
    page_width: u16,
    page_height: u16,
    records: &[(u8, u16, u16, u16, u16, i16, i16)],
    payload: &[u8],
) -> Vec<u8> {
    assert_eq!(
        records.len(),
        usize::from(directions) * usize::from(frames_per_direction)
    );
    assert_eq!(
        usize::from(page_width) * usize::from(page_height),
        payload.len()
    );
    let mut out = vec![directions, 0, 0, 1];
    out[1..3].copy_from_slice(&frames_per_direction.to_le_bytes());
    out.extend_from_slice(&page_width.to_le_bytes());
    out.extend_from_slice(&page_height.to_le_bytes());
    for &(page, x, y, width, height, offset_x, offset_y) in records {
        out.push(page);
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&offset_x.to_le_bytes());
        out.extend_from_slice(&offset_y.to_le_bytes());
    }
    out.extend_from_slice(payload);
    out
}

fn empty_record() -> (u8, u16, u16, u16, u16, i16, i16) {
    (0, 0, 0, 0, 0, 0, 0)
}

fn parsed_sheet(bytes: &[u8]) -> GearBinSheet {
    GearBinSheet::parse_decompressed(bytes, GearBinLimits::default()).expect("synthetic bin")
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn palette_rgba(metadata: &GearMetadata, index: u8) -> [u8; 4] {
    let rgb = metadata.palette_rgb()[usize::from(index)];
    [rgb[0], rgb[1], rgb[2], 255]
}

fn profile(default_weapon_class: &str) -> GearClassProfile {
    GearClassProfile::new("sorceress", "SO", default_weapon_class, "NU").unwrap()
}

fn two_layer_sheets() -> (
    GearMetadata,
    GearClassManifest,
    d2s_classic_assets::ResolvedGearAnimation,
    Vec<GearBinSheet>,
) {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(
                8,
                1,
                vec![layer("RA", "HTH"), layer("HD", "HTH")],
                &[(0, vec![0, 1]), (2, vec![1, 0])]
            )
        }),
        json!({
            "RA-LIT-NU-HTH": "RA-LIT-NU-HTH",
            "HD-LIT-NU-HTH": "HD-LIT-NU-HTH"
        }),
        false,
    ));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("HTH"), &GearEquipment::new())
            .unwrap();
    let ra_records = vec![(0, 0, 0, 3, 1, 0, 0); 8];
    let ra_bin = decompressed_bin(8, 1, 4, 1, &ra_records, &[1, 2, 0, 9]);
    let hd_records = vec![(0, 1, 0, 1, 2, 1, 0); 8];
    let hd_bin = decompressed_bin(8, 1, 2, 2, &hd_records, &[0, 3, 0, 4]);
    let sheets = vec![parsed_sheet(&ra_bin), parsed_sheet(&hd_bin)];
    (metadata, manifest, resolved, sheets)
}

#[test]
fn directional_order_overdraw_union_bounds_and_crop_offset_are_exact() {
    let (metadata, _manifest, resolved, sheets) = two_layer_sheets();
    assert_eq!(resolved.layers().len(), 2);
    assert_eq!(resolved.layers()[0].sheet_stem(), "RA-LIT-NU-HTH");
    assert_eq!(resolved.layers()[1].sheet_stem(), "HD-LIT-NU-HTH");
    // Sprite direction 4 (down) has inverse LUT index 0 -> chunk [0,1]
    // (RA then HD); sprite direction 5 has inverse index 2 -> [1,0].
    assert_eq!(resolved.draw_order(4, 0).unwrap(), &[0, 1]);
    assert_eq!(resolved.draw_order(5, 0).unwrap(), &[1, 0]);

    let down = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &sheets,
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .unwrap();
    assert_eq!(
        down.bounds(),
        d2s_classic_assets::GearBounds {
            x: 0,
            y: 0,
            width: 3,
            height: 2
        }
    );
    assert_eq!(down.opaque_pixels(), 3);
    let image = down.image();
    assert_eq!(image.size(), PixelSize::new(3, 2));
    // q0: RA draws (0,0)=1,(1,0)=2,(2,0)=0; HD is cropped from page x=1 and
    // draws (1,0)=3 overwriting RA's 2, then (1,1)=4.
    assert_eq!(image.pixel(0, 0), Some(palette_rgba(&metadata, 1)));
    assert_eq!(image.pixel(1, 0), Some(palette_rgba(&metadata, 3)));
    assert_eq!(image.pixel(2, 0), Some(TRANSPARENT));
    assert_eq!(image.pixel(0, 1), Some(TRANSPARENT));
    assert_eq!(image.pixel(1, 1), Some(palette_rgba(&metadata, 4)));
    assert_eq!(image.pixel(2, 1), Some(TRANSPARENT));

    let left = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &sheets,
        5,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .unwrap();
    assert_eq!(left.bounds(), down.bounds());
    assert_eq!(left.opaque_pixels(), 3);
    let image = left.image();
    // q2: HD draws first, then RA's opaque 2 overwrites (1,0); RA's zero at
    // (2,0) is skipped and HD's (1,1)=4 remains.
    assert_eq!(image.pixel(0, 0), Some(palette_rgba(&metadata, 1)));
    assert_eq!(image.pixel(1, 0), Some(palette_rgba(&metadata, 2)));
    assert_eq!(image.pixel(2, 0), Some(TRANSPARENT));
    assert_eq!(image.pixel(0, 1), Some(TRANSPARENT));
    assert_eq!(image.pixel(1, 1), Some(palette_rgba(&metadata, 4)));
    assert_eq!(image.pixel(2, 1), Some(TRANSPARENT));
}

#[test]
fn zero_palette_index_is_skipped_and_does_not_erase_previous_layer() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(
                8,
                1,
                vec![layer("RA", "HTH"), layer("HD", "HTH")],
                &[]
            )
        }),
        json!({
            "RA-LIT-NU-HTH": "RA-LIT-NU-HTH",
            "HD-LIT-NU-HTH": "HD-LIT-NU-HTH"
        }),
        false,
    ));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("HTH"), &GearEquipment::new())
            .unwrap();
    let ra = parsed_sheet(&decompressed_bin(
        8,
        1,
        2,
        1,
        &[(0, 0, 0, 2, 1, 0, 0); 8],
        &[1, 2],
    ));
    let hd = parsed_sheet(&decompressed_bin(
        8,
        1,
        2,
        1,
        &[(0, 0, 0, 2, 1, 0, 0); 8],
        &[0, 0],
    ));
    let frame = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &[ra, hd],
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .unwrap();
    assert_eq!(frame.bounds().width, 2);
    assert_eq!(frame.bounds().height, 1);
    assert_eq!(frame.opaque_pixels(), 2);
    assert_eq!(frame.image().pixel(0, 0), Some(palette_rgba(&metadata, 1)));
    assert_eq!(frame.image().pixel(1, 0), Some(palette_rgba(&metadata, 2)));
}

#[test]
fn tint_replacement_uses_normalized_unique_color_and_sheet_map_value() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![layer("TR", "HTH"), layer("RA", "HTH")], &[])
        }),
        json!({
            "TR-MED-NU-HTH": "TR-MED-STEMM",
            "RA-T1-NU-HTH": "ALIAS-RA"
        }),
        false,
    ));
    let equipment = GearEquipment::new().with_body(EquippedGearItem::with_tint(
        "Test Armor",
        GearItemTint::Unique {
            name: "The Gnasher".to_string(),
        },
    ));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("HTH"), &equipment).unwrap();
    assert_eq!(resolved.layers().len(), 2);
    assert_eq!(resolved.layers()[0].component().code(), "TR");
    assert_eq!(resolved.layers()[0].sheet_stem(), "TR-MED-STEMM");
    assert_eq!(resolved.layers()[1].component().code(), "RA");
    // Alias key RA-T1-NU-HTH resolves through its map value ALIAS-RA.
    assert_eq!(resolved.layers()[1].sheet_stem(), "ALIAS-RA");
    assert_eq!(resolved.layers()[1].sheet_key().as_string(), "RA-T1-NU-HTH");
    for resolved_layer in resolved.layers() {
        let tint = resolved_layer.tint().expect("unique tint applied");
        assert_eq!(tint.transform(), "grey");
        assert_eq!(tint.color_index(), 1);
    }
    let tr_bin = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[1],
    ));
    let ra_bin = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 1, 0); 8],
        &[1],
    ));
    let frame = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &[tr_bin, ra_bin],
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .unwrap();
    assert_eq!(frame.bounds().x, 0);
    assert_eq!(frame.bounds().width, 2);
    assert_eq!(frame.bounds().height, 1);
    assert_eq!(frame.opaque_pixels(), 2);
    // Row color index 1 maps source index 1 -> 5; palette[1] differs.
    assert_ne!(palette_rgba(&metadata, 5), palette_rgba(&metadata, 1));
    assert_eq!(frame.image().pixel(0, 0), Some(palette_rgba(&metadata, 5)));
    assert_eq!(frame.image().pixel(1, 0), Some(palette_rgba(&metadata, 5)));
    assert_eq!(
        gear_bin_asset_path("sorceress", resolved.layers()[1].sheet_stem())
            .unwrap()
            .as_str(),
        "sprites/gear/sorceress/ALIAS-RA.bin"
    );
}

#[test]
fn head_and_body_maps_and_lit_fallback_rules() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(
                8,
                1,
                vec![layer("HD", "HTH"), layer("TR", "HTH"), layer("RA", "HTH")],
                &[]
            )
        }),
        json!({
            "HD-CAP-NU-HTH": "HELM-STEMM",
            "TR-LIT-NU-HTH": "TORSO-LIT",
            "RA-LIT-NU-HTH": "ARM-LIT"
        }),
        false,
    ));
    let equipment = GearEquipment::new()
        .with_head(EquippedGearItem::with_tint(
            "Test Helm",
            GearItemTint::Unique {
                name: "Gnasher".to_string(),
            },
        ))
        .with_body(EquippedGearItem::new("Test Armor Fallback"));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("HTH"), &equipment).unwrap();
    assert_eq!(resolved.layers()[0].component().code(), "HD");
    assert_eq!(resolved.layers()[0].sheet_stem(), "HELM-STEMM");
    assert_eq!(resolved.layers()[0].tint().unwrap().color_index(), 1);
    // Body item requests variant ALT with a tint, but no ALT sheet exists:
    // armor components fall back to literal LIT and drop the tint.
    for layer in &resolved.layers()[1..] {
        assert_eq!(layer.sheet_key().variant(), "LIT");
        assert!(layer.tint().is_none());
    }
    assert_eq!(resolved.layers()[1].sheet_stem(), "TORSO-LIT");
    assert_eq!(resolved.layers()[2].sheet_stem(), "ARM-LIT");

    // Without a LIT sheet for an armor component the resolver fails closed.
    let broken_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![layer("RA", "HTH")], &[])
        }),
        json!({"HD-LIT-NU-HTH": "UNRELATED"}),
        false,
    ));
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &broken_manifest,
            &profile("HTH"),
            &GearEquipment::new()
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::MissingLayerVariant { .. }
        ))
    ));
}

#[test]
fn class_defaults_sort_loadouts_stably_and_select_matching_weapon_class() {
    let metadata = parse_metadata(&base_metadata_value());
    for loadouts in [
        vec![
            json!({"weaponClass": "HTH", "layers": {}}),
            json!({"weaponClass": "STF", "layers": {"RH": "BST"}}),
        ],
        vec![
            json!({"weaponClass": "STF", "layers": {"RH": "BST"}}),
            json!({"weaponClass": "HTH", "layers": {}}),
        ],
    ] {
        let manifest = parse_manifest(&manifest_value(
            "SO",
            loadouts,
            json!({
                "STF-NU": animation(8, 1, vec![layer("RH", "STF")], &[]),
                "HTH-NU": animation(8, 1, vec![layer("RA", "HTH")], &[])
            }),
            json!({
                "RH-BST-NU-STF": "RH-BST-NU-STF",
                "RA-LIT-NU-HTH": "RA-LIT-NU-HTH"
            }),
            false,
        ));
        let resolved = resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile("STF"),
            &GearEquipment::new(),
        )
        .unwrap();
        assert_eq!(resolved.weapon_class(), "STF");
        assert_eq!(resolved.animation_key(), "STF-NU");
        assert_eq!(resolved.layers().len(), 1);
        assert_eq!(resolved.layers()[0].component().code(), "RH");
        assert_eq!(resolved.layers()[0].sheet_key().variant(), "BST");
        assert_eq!(resolved.layers()[0].sheet_stem(), "RH-BST-NU-STF");

        // A profile whose default weapon class matches no loadout keeps
        // manifest order (stable sort), so the first entry is selected.
        let unmatched = resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile("XYZ"),
            &GearEquipment::new(),
        )
        .unwrap();
        let first_manifest_class = manifest.loadouts()[0].weapon_class();
        assert_eq!(unmatched.weapon_class(), first_manifest_class);
    }
}

#[test]
fn primary_weapon_shield_and_dual_wield_hand_resolution() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![
            json!({"weaponClass": "1HS", "layers": {"RH": "SWD", "SH": "SHL"}}),
            json!({"weaponClass": "1SS", "layers": {"RH": "SWD", "LH": "SWD"}}),
        ],
        json!({
            "1HS-NU": animation(
                8,
                1,
                vec![layer("RH", "1HS"), layer("SH", "1HS")],
                &[]
            ),
            "1SS-NU": animation(
                8,
                1,
                vec![layer("RH", "1SS"), layer("LH", "1SS")],
                &[]
            ),
            "1HT-NU": animation(
                8,
                1,
                vec![layer("LH", "1HT")],
                &[]
            ),
            "BOW-NU": animation(
                8,
                1,
                vec![layer("LH", "BOW")],
                &[]
            )
        }),
        json!({
            "RH-SWD-NU-1HS": "SWORD-STEMM",
            "SH-SHL-NU-1HS": "SHIELD-STEMM",
            "RH-SWD-NU-1SS": "DUAL-MAIN",
            "LH-SWD-NU-1SS": "DUAL-OFF",
            "LH-OFF-NU-1SS": "DUAL-OFF",
            "LH-LIT-NU-1SS": "DUAL-LOADOUT-CHECK",
            "LH-BOW-NU-BOW": "BOW-LH"
        }),
        false,
    ));

    // Primary weapon + shield: RH and SH sheets resolve for 1HS.
    let sword_shield = GearEquipment::new()
        .with_weapon(EquippedGearItem::new("Test Sword"))
        .with_shield(EquippedGearItem::new("Test Shield"));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("STF"), &sword_shield).unwrap();
    assert_eq!(resolved.weapon_class(), "1HS");
    assert_eq!(resolved.layers().len(), 2);
    assert_eq!(resolved.layers()[0].sheet_stem(), "SWORD-STEMM");
    assert_eq!(resolved.layers()[1].sheet_stem(), "SHIELD-STEMM");

    // Two weapons resolve the dual-wield loadout and both hand sheets.
    let dual = GearEquipment::new()
        .with_weapon(EquippedGearItem::new("Test Sword"))
        .with_off_hand_weapon(EquippedGearItem::new("Test Off"));
    let resolved =
        resolve_gear_animation(&metadata, &manifest, &profile("STF"), &dual, "NU").unwrap();
    assert_eq!(resolved.weapon_class(), "1SS");
    assert_eq!(resolved.layers()[0].sheet_stem(), "DUAL-MAIN");
    assert_eq!(resolved.layers()[1].sheet_stem(), "DUAL-OFF");

    // Shield without a weapon selects the first loadout with an SH layer;
    // here the 1HS loadout has SH and is chosen over the earlier... wait the
    // manifest order is 1HS first, so use a dedicated loadout order check.
    let shielded_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![
            json!({"weaponClass": "HTH", "layers": {}}),
            json!({"weaponClass": "1HS", "layers": {"SH": "SHL"}}),
        ],
        json!({
            "1HS-NU": animation(
                8,
                1,
                vec![layer("SH", "1HS")],
                &[]
            )
        }),
        json!({"SH-SHL-NU-1HS": "SHIELD-ONLY"}),
        false,
    ));
    let shield_only = GearEquipment::new().with_shield(EquippedGearItem::new("Test Shield"));
    let resolved =
        resolve_idle_gear_animation(&metadata, &shielded_manifest, &profile("HTH"), &shield_only)
            .unwrap();
    assert_eq!(resolved.weapon_class(), "1HS");
    assert_eq!(resolved.layers()[0].sheet_stem(), "SHIELD-ONLY");

    // Secondary hand as the primary weapon's layer (bows draw on LH) resolves
    // through the weapon item's own RH/LH layer data.
    let bow = GearEquipment::new().with_weapon(EquippedGearItem::new("Test Bow"));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("STF"), &bow).unwrap();
    assert_eq!(resolved.weapon_class(), "BOW");
    assert_eq!(resolved.layers().len(), 1);
    assert_eq!(resolved.layers()[0].component().code(), "LH");
    assert_eq!(resolved.layers()[0].sheet_stem(), "BOW-LH");

    // A class without a dual loadout fails closed instead of dropping a hand.
    let single_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "1HS", "layers": {"RH": "SWD"}})],
        json!({
            "1HS-NU": animation(8, 1, vec![layer("RH", "1HS")], &[])
        }),
        json!({"RH-SWD-NU-1HS": "SWORD-STEMM"}),
        false,
    ));
    assert!(matches!(
        resolve_gear_animation(&metadata, &single_manifest, &profile("STF"), &dual, "NU"),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidEquipment { .. }
        ))
    ));
}

#[test]
fn two_handed_class_suppresses_shield_and_rejects_offhand_weapon() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "2HS-NU": animation(8, 1, vec![layer("RH", "2HS")], &[]),
            "1HS-NU": animation(
                8,
                1,
                vec![layer("RH", "1HS"), layer("SH", "1HS")],
                &[]
            )
        }),
        json!({
            "RH-2HD-NU-2HS": "TWOHAND-STEM",
            "RH-2HD-NU-1HS": "WRONG-SINGLE",
            "SH-SHL-NU-1HS": "SHIELD-SHL"
        }),
        false,
    ));
    // Equipped shield is suppressed by the two-handed class; the twoHandedClass
    // candidate wins over the single-hand weaponClass when both exist.
    let equipment = GearEquipment::new()
        .with_weapon(EquippedGearItem::new("Test TwoHand"))
        .with_shield(EquippedGearItem::new("Test Shield"));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("STF"), &equipment).unwrap();
    assert_eq!(resolved.weapon_class(), "2HS");
    assert_eq!(resolved.layers().len(), 1);
    assert_eq!(resolved.layers()[0].component().code(), "RH");
    assert_eq!(resolved.layers()[0].sheet_stem(), "TWOHAND-STEM");

    // Two-handed main plus off-hand weapon is an invalid state, not a silent
    // fallback.
    let invalid = GearEquipment::new()
        .with_weapon(EquippedGearItem::new("Test TwoHand"))
        .with_off_hand_weapon(EquippedGearItem::new("Test Off"));
    assert!(matches!(
        resolve_idle_gear_animation(&metadata, &manifest, &profile("STF"), &invalid),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidEquipment { .. }
        ))
    ));
}

#[test]
fn frame_clamping_empty_frames_and_direction_mismatch_are_typed() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 2, vec![layer("RA", "HTH")], &[])
        }),
        json!({"RA-LIT-NU-HTH": "RA-LIT-NU-HTH"}),
        false,
    ));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("HTH"), &GearEquipment::new())
            .unwrap();
    // Bin has one frame per direction while the animation has two: frame 1
    // clamps to bin frame 0.
    let sheet = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[2],
    ));
    let frame = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        std::slice::from_ref(&sheet),
        4,
        1,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .unwrap();
    assert_eq!(frame.opaque_pixels(), 1);
    assert_eq!(frame.image().pixel(0, 0), Some(palette_rgba(&metadata, 2)));

    // Empty bin frame sentinel draws nothing; all-empty layers are an error.
    let empty_sheet = parsed_sheet(&decompressed_bin(8, 1, 1, 1, &[empty_record(); 8], &[0]));
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            std::slice::from_ref(&empty_sheet),
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::EmptyComposition
        ))
    ));

    // Empty frame for one layer only: bounds come from the remaining layer.
    let two_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(
                8,
                1,
                vec![layer("RA", "HTH"), layer("HD", "HTH")],
                &[]
            )
        }),
        json!({
            "RA-LIT-NU-HTH": "RA-LIT-NU-HTH",
            "HD-LIT-NU-HTH": "HD-LIT-NU-HTH"
        }),
        false,
    ));
    let two_resolved = resolve_idle_gear_animation(
        &metadata,
        &two_manifest,
        &profile("HTH"),
        &GearEquipment::new(),
    )
    .unwrap();
    let ra = parsed_sheet(&decompressed_bin(
        8,
        1,
        3,
        1,
        &[(0, 0, 0, 3, 1, 0, 0); 8],
        &[1, 2, 0],
    ));
    let empty_hd = parsed_sheet(&decompressed_bin(8, 1, 1, 1, &[empty_record(); 8], &[0]));
    let frame = compose_resolved_gear_frame(
        &metadata,
        &two_resolved,
        &[ra, empty_hd],
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .unwrap();
    assert_eq!(
        frame.bounds(),
        d2s_classic_assets::GearBounds {
            x: 0,
            y: 0,
            width: 3,
            height: 1
        }
    );
    assert_eq!(frame.opaque_pixels(), 2);

    // Bin direction count differs from the animation: fail explicitly.
    let wrong_directions = parsed_sheet(&decompressed_bin(
        16,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 16],
        &[1],
    ));
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &[wrong_directions],
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::BinDirectionMismatch { .. }
        ))
    ));

    // Malformed rectangles/page indices and bad payload offsets from a
    // mutated public sheet structure are validated before output allocation.
    let mut bad_page_sheet = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[1],
    ));
    bad_page_sheet
        .frames
        .iter_mut()
        .flatten()
        .for_each(|frame| frame.page = 3);
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &[bad_page_sheet],
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidFrame { .. }
        ))
    ));
    let mut bad_rect_sheet = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[1],
    ));
    bad_rect_sheet
        .frames
        .iter_mut()
        .flatten()
        .for_each(|frame| frame.source.width = 100);
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &[bad_rect_sheet],
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidFrame { .. }
        ))
    ));
    let mut bad_payload_sheet = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[1],
    ));
    bad_payload_sheet.pages[0].payload_offset = usize::MAX;
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &[bad_payload_sheet],
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidFrame { .. }
        ))
    ));

    // Direction/frame bounds are checked before composition.
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &[sheet],
            8,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::DirectionOutOfBounds { .. }
        ))
    ));
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &[parsed_sheet(&decompressed_bin(
                8,
                1,
                1,
                1,
                &[(0, 0, 0, 1, 1, 0, 0); 8],
                &[1]
            ))],
            4,
            2,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::FrameOutOfBounds { .. }
        ))
    ));
}

#[test]
fn shadow_pass_and_nonzero_blend_are_explicitly_unsupported() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![layer("RA", "HTH")], &[])
        }),
        json!({"RA-LIT-NU-HTH": "RA-LIT-NU-HTH"}),
        false,
    ));
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile("HTH"), &GearEquipment::new())
            .unwrap();
    assert_eq!(resolved.layers()[0].shadow(), 1);
    assert_eq!(resolved.layers()[0].blend(), None);
    let sheet = parsed_sheet(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[1],
    ));
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            std::slice::from_ref(&sheet),
            4,
            0,
            GearCompositionPass::Shadow,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::UnsupportedGearBin { .. })
    ));
    let mut blend_layer = layer("RA", "HTH");
    blend_layer["blend"] = json!(2);
    let blend_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![blend_layer], &[])
        }),
        json!({"RA-LIT-NU-HTH": "RA-LIT-NU-HTH"}),
        false,
    ));
    let blend_resolved = resolve_idle_gear_animation(
        &metadata,
        &blend_manifest,
        &profile("HTH"),
        &GearEquipment::new(),
    )
    .unwrap();
    assert_eq!(blend_resolved.layers()[0].blend(), Some(2));
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &blend_resolved,
            &[sheet],
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::UnsupportedBlend { blend: 2, .. }
        ))
    ));
}

#[test]
fn limits_fail_before_output_allocation_and_facing_uses_direction_luts() {
    let (metadata, _manifest, resolved, sheets) = two_layer_sheets();
    let limits = GearComposeLimits {
        max_canvas_pixels: 5, // union 3x2 = 6 pixels
        ..GearComposeLimits::default()
    };
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &sheets,
            4,
            0,
            GearCompositionPass::Normal,
            limits,
        ),
        Err(ClassicAssetError::LimitExceeded { .. })
    ));
    let byte_limits = GearComposeLimits {
        max_output_bytes: 23, // 6 pixels * 4 = 24
        ..GearComposeLimits::default()
    };
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &sheets,
            4,
            0,
            GearCompositionPass::Normal,
            byte_limits,
        ),
        Err(ClassicAssetError::LimitExceeded { .. })
    ));
    let layer_limits = GearComposeLimits {
        max_layer_pixels: 2, // RA source is 3 pixels
        ..GearComposeLimits::default()
    };
    assert!(matches!(
        compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &sheets,
            4,
            0,
            GearCompositionPass::Normal,
            layer_limits,
        ),
        Err(ClassicAssetError::LimitExceeded { .. })
    ));

    use d2s_classic_assets::GearFacing;
    assert_eq!(
        GearFacing::from_vector(16, 0.0, 1.0).unwrap(),
        GearFacing {
            sprite_direction: 4,
            order_index: 0
        }
    );
    assert_eq!(
        GearFacing::from_vector(16, 1.0, 0.0).unwrap(),
        GearFacing {
            sprite_direction: 7,
            order_index: 12
        }
    );
    assert_eq!(
        GearFacing::from_vector(16, 0.0, -1.0).unwrap(),
        GearFacing {
            sprite_direction: 6,
            order_index: 8
        }
    );
    assert_eq!(
        GearFacing::from_vector(16, -1.0, 0.0).unwrap(),
        GearFacing {
            sprite_direction: 5,
            order_index: 4
        }
    );
    assert_eq!(
        GearFacing::from_sprite_direction(16, 4)
            .unwrap()
            .order_index,
        0
    );
    assert_eq!(
        GearFacing::from_sprite_direction(8, 4).unwrap().order_index,
        0
    );
    assert!(matches!(
        GearFacing::from_vector(16, 0.0, 0.0),
        Err(GearComposeError::InvalidFacing { .. })
    ));
    assert!(matches!(
        GearFacing::from_vector(16, f64::NAN, 1.0),
        Err(GearComposeError::InvalidFacing { .. })
    ));
    assert!(matches!(
        GearFacing::from_sprite_direction(16, 16),
        Err(GearComposeError::DirectionOutOfBounds { .. })
    ));
}

#[test]
fn invalid_equipment_color_source_and_unique_states_fail_closed() {
    let metadata = parse_metadata(&base_metadata_value());
    let manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![layer("TR", "HTH")], &[])
        }),
        json!({"TR-LIT-NU-HTH": "TR-LIT-NU-HTH"}),
        false,
    ));
    let profile = profile("HTH");
    let empty = GearEquipment::new();
    // Unknown item.
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty.clone().with_head(EquippedGearItem::new("Nope")),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::UnknownItem { .. }
        ))
    ));
    // Wrong slot item: weapon as head, helm as weapon, body as shield.
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty.clone().with_head(EquippedGearItem::new("Test Sword")),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidEquipment { .. }
        ))
    ));
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty
                .clone()
                .with_weapon(EquippedGearItem::new("Test Helm")),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidEquipment { .. }
        ))
    ));
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty
                .clone()
                .with_shield(EquippedGearItem::new("Test Armor")),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidEquipment { .. }
        ))
    ));
    // Off-hand weapon without main hand.
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty
                .clone()
                .with_off_hand_weapon(EquippedGearItem::new("Test Off")),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidEquipment { .. }
        ))
    ));
    // Requested unique: unknown name, missing transform.
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty.clone().with_body(EquippedGearItem::with_tint(
                "Test Armor",
                GearItemTint::Unique {
                    name: "missing".to_string()
                }
            )),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::UnknownUnique { .. }
        ))
    ));
    assert!(matches!(
        resolve_idle_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &empty.clone().with_body(EquippedGearItem::with_tint(
                "Test Body NoTransform",
                GearItemTint::Unique {
                    name: "gnasher".to_string()
                }
            )),
        ),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::MissingItemTransform { .. }
        ))
    ));
    // Affix/set color resolution is explicitly unsupported, not guessed.
    for tint in [
        GearItemTint::Affix {
            name: "Saintly".to_string(),
        },
        GearItemTint::Set {
            name: "Any Set".to_string(),
        },
    ] {
        assert!(matches!(
            resolve_idle_gear_animation(
                &metadata,
                &manifest,
                &profile,
                &empty
                    .clone()
                    .with_body(EquippedGearItem::with_tint("Test Armor", tint)),
            ),
            Err(ClassicAssetError::UnsupportedGearBin { .. })
        ));
    }
    // Profile token mismatch and unknown animation mode.
    let wrong_token = GearClassProfile::new("sorceress", "AM", "HTH", "NU").unwrap();
    assert!(matches!(
        resolve_idle_gear_animation(&metadata, &manifest, &wrong_token, &empty),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::ProfileMismatch { .. }
        ))
    ));
    assert!(matches!(
        resolve_gear_animation(&metadata, &manifest, &profile, &empty, "nu"),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::InvalidMode { .. }
        ))
    ));
    assert!(matches!(
        resolve_gear_animation(&metadata, &manifest, &profile, &empty, "RN"),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::UnknownAnimation { .. }
        ))
    ));
    // Missing hand variant fails closed (no bareHands fallback on this class).
    let hand_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![layer("RH", "HTH")], &[])
        }),
        json!({"RH-BST-NU-HTH": "RH-BST-NU-HTH"}),
        false,
    ));
    assert!(matches!(
        resolve_idle_gear_animation(&metadata, &hand_manifest, &profile, &empty),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::MissingLayerVariant { .. }
        ))
    ));
    // bareHands class uses literal LIT for absent RH/LH, but never SH.
    let bare_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(
                8,
                1,
                vec![layer("RH", "HTH"), layer("LH", "HTH")],
                &[]
            )
        }),
        json!({
            "RH-LIT-NU-HTH": "RH-LIT-NU-HTH",
            "LH-LIT-NU-HTH": "LH-LIT-NU-HTH"
        }),
        true,
    ));
    let resolved =
        resolve_idle_gear_animation(&metadata, &bare_manifest, &profile, &empty).unwrap();
    assert_eq!(resolved.layers()[0].sheet_key().variant(), "LIT");
    assert_eq!(resolved.layers()[1].sheet_key().variant(), "LIT");

    // A bareHands class still fails closed for a missing SH sheet.
    let bare_with_shield_manifest = parse_manifest(&manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(
                8,
                1,
                vec![layer("RH", "HTH"), layer("LH", "HTH"), layer("SH", "HTH")],
                &[]
            )
        }),
        json!({
            "RH-LIT-NU-HTH": "RH-LIT-NU-HTH",
            "LH-LIT-NU-HTH": "LH-LIT-NU-HTH"
        }),
        true,
    ));
    assert!(matches!(
        resolve_idle_gear_animation(&metadata, &bare_with_shield_manifest, &profile, &empty),
        Err(ClassicAssetError::GearCompose(
            GearComposeError::MissingLayerVariant { .. }
        ))
    ));
}

#[test]
fn strict_metadata_parser_rejects_malformed_base64_schema_and_orders() {
    let base = base_metadata_value();
    let metadata_ok = parse_metadata(&base);
    assert_eq!(metadata_ok.colors().len(), 21);
    assert_eq!(metadata_ok.color_maps().len(), 8);
    assert_eq!(metadata_ok.palette_rgb().len(), 256);
    assert_eq!(
        d2s_classic_assets::normalize_unique_name("The Gnasher!"),
        "gnasher"
    );

    // Missing field, wrong palette length, invalid base64, wrong color count,
    // wrong color-map count/size, nonnormalized unique, unknown field.
    let mut missing = base.clone();
    missing.as_object_mut().unwrap().remove("palette");
    assert!(matches!(
        GearMetadata::from_value(&missing),
        Err(GearMetadataError::MissingField { .. })
    ));

    let mut short_palette = base.clone();
    short_palette["palette"] = json!(encode_base64(&[0u8; 767]));
    assert!(matches!(
        GearMetadata::from_value(&short_palette),
        Err(GearMetadataError::WrongByteLength {
            expected: 768,
            actual: 767,
            ..
        })
    ));

    let mut bad_b64 = base.clone();
    bad_b64["palette"] = json!("!!!!");
    assert!(matches!(
        GearMetadata::from_value(&bad_b64),
        Err(GearMetadataError::InvalidBase64 { .. })
    ));
    let mut padded_b64 = base.clone();
    let mut palette_text = padded_b64["palette"].as_str().unwrap().to_string();
    palette_text.push('\n');
    padded_b64["palette"] = json!(palette_text);
    assert!(matches!(
        GearMetadata::from_value(&padded_b64),
        Err(GearMetadataError::InvalidBase64 { .. })
    ));

    let mut bad_colors = base.clone();
    bad_colors["colors"] = json!(["c00", "c01"]);
    assert!(matches!(
        GearMetadata::from_value(&bad_colors),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut bad_map_size = base.clone();
    bad_map_size["colorMaps"]["grey"] = json!(encode_base64(&[1u8; 5375]));
    assert!(matches!(
        GearMetadata::from_value(&bad_map_size),
        Err(GearMetadataError::WrongByteLength { .. })
    ));

    let mut bad_map_count = base.clone();
    bad_map_count["colorMaps"]
        .as_object_mut()
        .unwrap()
        .remove("grey");
    assert!(matches!(
        GearMetadata::from_value(&bad_map_count),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut zero_remap = base.clone();
    let mut values = color_map_values();
    values[256 + 3] = 0; // color row 1 maps nonzero source 3 to transparent
    zero_remap["colorMaps"]["grey"] = json!(encode_base64(&values));
    assert!(matches!(
        GearMetadata::from_value(&zero_remap),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut bad_unique = base.clone();
    bad_unique["uniques"] = json!({"Not Normalized": "c01"});
    assert!(matches!(
        GearMetadata::from_value(&bad_unique),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut unknown_field = base.clone();
    unknown_field["extra"] = json!(1);
    assert!(matches!(
        GearMetadata::from_value(&unknown_field),
        Err(GearMetadataError::Schema { .. })
    ));

    // Duplicate JSON keys are rejected before serde_json's map overwrite.
    let duplicate = b"{\"classes\":[\"sorceress\"],\"classes\":[\"sorceress\"]}";
    assert!(matches!(
        GearMetadata::from_json_bytes(duplicate),
        Err(GearMetadataError::DuplicateJsonKey { .. })
    ));

    // Class manifest: malformed order lengths/chars/indices, malformed sheet
    // key/stem, unknown animation/layer fields.
    let valid_manifest = manifest_value(
        "SO",
        vec![json!({"weaponClass": "HTH", "layers": {}})],
        json!({
            "HTH-NU": animation(8, 1, vec![layer("RA", "HTH"), layer("HD", "HTH")], &[])
        }),
        json!({
            "RA-LIT-NU-HTH": "RA-LIT-NU-HTH",
            "HD-LIT-NU-HTH": "HD-LIT-NU-HTH"
        }),
        false,
    );
    parse_manifest(&valid_manifest);

    let mut short_order = valid_manifest.clone();
    short_order["anims"]["HTH-NU"]["order"] = json!("0");
    assert!(matches!(
        GearClassManifest::from_value(&short_order),
        Err(GearMetadataError::OrderLengthMismatch { .. })
    ));

    let mut long_order = valid_manifest.clone();
    let current = long_order["anims"]["HTH-NU"]["order"]
        .as_str()
        .unwrap()
        .to_string();
    long_order["anims"]["HTH-NU"]["order"] = json!(format!("{current}0"));
    assert!(matches!(
        GearClassManifest::from_value(&long_order),
        Err(GearMetadataError::OrderLengthMismatch { .. })
    ));

    let mut bad_char = valid_manifest.clone();
    bad_char["anims"]["HTH-NU"]["order"] = json!(format!("g{}", "0".repeat(15)));
    assert!(matches!(
        GearClassManifest::from_value(&bad_char),
        Err(GearMetadataError::InvalidOrderToken { token: 'g', .. })
    ));

    let mut bad_index = valid_manifest.clone();
    bad_index["anims"]["HTH-NU"]["order"] = json!(format!("2{}", "0".repeat(15)));
    assert!(matches!(
        GearClassManifest::from_value(&bad_index),
        Err(GearMetadataError::OrderIndexOutOfBounds {
            index: 2,
            layers: 2,
            ..
        })
    ));

    let mut bad_key = valid_manifest.clone();
    bad_key["sheets"] = json!({"RA-lit-NU-HTH": "RA-LIT-NU-HTH"});
    assert!(matches!(
        GearClassManifest::from_value(&bad_key),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut bad_stem = valid_manifest.clone();
    bad_stem["sheets"]["RA-LIT-NU-HTH"] = json!("../escape");
    assert!(matches!(
        GearClassManifest::from_value(&bad_stem),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut negative_shadow = valid_manifest.clone();
    negative_shadow["anims"]["HTH-NU"]["layers"][0]["shadow"] = json!(-1);
    assert!(matches!(
        GearClassManifest::from_value(&negative_shadow),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut unknown_anim_field = valid_manifest;
    unknown_anim_field["anims"]["HTH-NU"]["extra"] = json!(true);
    assert!(matches!(
        GearClassManifest::from_value(&unknown_anim_field),
        Err(GearMetadataError::InvalidField { .. })
    ));

    let mut negative_frames = unknown_anim_field.clone();
    negative_frames["anims"]["HTH-NU"]["extra"] = json!(null);
    negative_frames["anims"]["HTH-NU"]
        .as_object_mut()
        .unwrap()
        .remove("extra");
    negative_frames["anims"]["HTH-NU"]["frames"] = json!(-1);
    assert!(matches!(
        GearClassManifest::from_value(&negative_frames),
        Err(GearMetadataError::InvalidField { .. })
    ));
    let mut invalid_directions = negative_frames.clone();
    invalid_directions["anims"]["HTH-NU"]["frames"] = json!(1);
    invalid_directions["anims"]["HTH-NU"]["directions"] = json!(7);
    assert!(matches!(
        GearClassManifest::from_value(&invalid_directions),
        Err(GearMetadataError::InvalidField { .. })
    ));
}

#[test]
fn truncated_compressed_structs_and_out_of_bounds_bins_fail_typed() {
    // Valid layout compressed: truncating the compressed stream is a typed
    // decompression error; trailing bytes are rejected too.
    let valid_bin = decompressed_bin(
        1,
        2,
        4,
        3,
        &[(0, 1, 1, 2, 1, -2, 5), empty_record()],
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    );
    let compressed = zlib(&valid_bin);
    let sheet =
        d2s_classic_assets::parse_gear_bin_file(&compressed, GearBinLimits::default()).unwrap();
    assert_eq!(sheet.directions, 1);
    let truncated = &compressed[..compressed.len() - 5];
    assert!(matches!(
        d2s_classic_assets::parse_gear_bin_file(truncated, GearBinLimits::default()),
        Err(ClassicAssetError::GearBin(
            d2s_classic_assets::GearBinError::Decompress { .. }
        ))
    ));

    // Valid zlib containing a truncated decompressed record table.
    let compressed_truncated_layout = zlib(&valid_bin[..valid_bin.len() - 20]);
    assert!(matches!(
        d2s_classic_assets::parse_gear_bin_file(
            &compressed_truncated_layout,
            GearBinLimits::default()
        ),
        Err(ClassicAssetError::GearBin(
            d2s_classic_assets::GearBinError::TruncatedRecord { .. }
                | d2s_classic_assets::GearBinError::PayloadSizeMismatch { .. }
        ))
    ));

    // Record rectangle and page index bounds from decompressed layout.
    let mut bad_page = valid_bin.clone();
    bad_page[8] = 4;
    assert!(matches!(
        GearBinSheet::parse_decompressed(&bad_page, GearBinLimits::default()),
        Err(ClassicAssetError::GearBin(
            d2s_classic_assets::GearBinError::PageOutOfBounds { .. }
        ))
    ));
    let mut bad_rect = valid_bin;
    bad_rect[8 + 5] = 9;
    assert!(matches!(
        GearBinSheet::parse_decompressed(&bad_rect, GearBinLimits::default()),
        Err(ClassicAssetError::GearBin(
            d2s_classic_assets::GearBinError::SourceOutOfBounds { .. }
        ))
    ));
}

#[test]
fn pack_loader_uses_retained_containment_and_map_value_not_alias_key() {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let temp = TempDir(std::env::temp_dir().join(format!(
        "d2s-classic-assets-gear-pack-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = temp.0.join("snapshot");
    fs::create_dir_all(root.join("sprites/gear/sorceress")).unwrap();
    let bin = zlib(&decompressed_bin(
        8,
        1,
        1,
        1,
        &[(0, 0, 0, 1, 1, 0, 0); 8],
        &[5],
    ));
    fs::write(root.join("sprites/gear/sorceress/ACTUAL.bin"), &bin).unwrap();
    let provenance = serde_json::to_vec(&json!({
        "probe": "Matching player-owned CLASSIC-install bounded reference snapshot",
        "build_pin": {"build": "20261224.1"},
        "run_status": {"exitCode": 0, "error": null},
        "checks": {
            "all_selected_manifests_present_and_valid_json": true,
            "all_selected_pinned_manifest_names_match": true
        },
        "parts": [{
            "part": "Gear",
            "manifests": [{"path": "gear.json", "bytes": 1, "sha256": "00".repeat(32)}],
            "media": [{"path": "sprites/gear", "files": 1, "tree_sha256": "00"}]
        }]
    }))
    .unwrap();
    let pack =
        d2s_classic_assets::LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();

    let loaded = load_gear_bin_sheet(&pack, "sorceress", "ACTUAL", GearBinLimits::default())
        .expect("retained gear bin loads through pack containment");
    assert_eq!(loaded.directions, 8);
    // The alias key itself has no file; resolved layers use the map value.
    assert!(matches!(
        load_gear_bin_sheet(&pack, "sorceress", "ALIAS-KEY", GearBinLimits::default()),
        Err(ClassicAssetError::MissingRequiredContent { .. })
    ));
    assert!(matches!(
        gear_bin_asset_path("../escape", "ACTUAL"),
        Err(ClassicAssetError::UnsupportedGearBin { .. })
    ));
    assert!(matches!(
        gear_bin_asset_path("sorceress", "../ACTUAL"),
        Err(ClassicAssetError::UnsupportedGearBin { .. })
    ));
    assert!(matches!(
        gear_bin_asset_path("sorceress", "ACTUAL.bin"),
        Err(ClassicAssetError::UnsupportedGearBin { .. })
    ));
    // Ensure the constructed path is under the retained root string shape.
    assert_eq!(
        AssetRelPath::parse("sprites/gear/sorceress/ACTUAL.bin")
            .unwrap()
            .as_str(),
        "sprites/gear/sorceress/ACTUAL.bin"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(
            root.join("sprites/gear/sorceress/ACTUAL.bin"),
            root.join("sprites/gear/sorceress/LINK.bin"),
        )
        .unwrap();
        assert!(matches!(
            load_gear_bin_sheet(&pack, "sorceress", "LINK", GearBinLimits::default()),
            Err(ClassicAssetError::SymlinkNotAllowed { .. })
        ));
    }
}
