//! Public API and opt-in real-snapshot proof for bounded Classic missile
//! asset metadata and the typed additive material-profile preparation.
//!
//! No real media is embedded or committed. The real opt-in test does nothing
//! unless `D2S_CLASSIC_ASSETS_ROOT` (and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`) is set; it opens the validated
//! `LocalClassicPack`, reads the provenance-verified `missiles.json` and the
//! retained missile pages, and checks the exact real metadata/profile
//! classification.

use bevy::render::render_resource::{
    BlendFactor, BlendOperation, BlendState, ColorWrites, TextureFormat,
};
use bevy::sprite_render::{AlphaMode2d, ColorMaterial, Material2d};
use d2s_bevy::classic::missiles::{
    CLASSIC_PROJECTILE_VISUAL_PROFILE_VERSION, ClassicProjectileMaterialRuntime,
    ClassicProjectileSourceAlphaUpload, ClassicProjectileSourceColorSpace,
    UnsupportedProjectileVisual, additive_color_target_state,
    build_classic_projectile_material_profile,
    build_classic_projectile_material_profile_from_manifest, source_additive_blend_state,
    source_alpha_upload_requirement, unsupported_projectile_visuals,
};
use d2s_classic_assets::missiles::{
    ClassicProjectileProfile, MISSILES_MANIFEST_PATH, MissileManifest, ProjectileAssetError,
    ProjectileBlend, ProjectileEventPolicy, ProjectileLoopRange, ProjectileSourceFps,
    load_classic_projectile_asset,
};
use d2s_classic_assets::{
    LocalClassicPack, PngDecodeLimits, SLICE_MAX_FILE_BYTES, sha256_bytes, to_hex,
};

#[test]
fn bevy_0_20_material_types_prove_exact_additive_profile_has_no_color_material_fallback() {
    let state = source_additive_blend_state();
    assert_eq!(state, BlendState::ADDITIVE);
    for component in [state.color, state.alpha] {
        assert_eq!(component.src_factor, BlendFactor::One);
        assert_eq!(component.dst_factor, BlendFactor::One);
        assert_eq!(component.operation, BlendOperation::Add);
    }
    assert_ne!(state, BlendState::ALPHA_BLENDING);
    let target = additive_color_target_state(TextureFormat::Rgba8UnormSrgb);
    assert_eq!(target.blend, Some(state));
    assert_eq!(target.write_mask, ColorWrites::ALL);
    assert_eq!(
        source_alpha_upload_requirement(),
        ClassicProjectileSourceAlphaUpload::PremultipliedOnUpload
    );

    // Bevy 0.20 ColorMaterial exposes only AlphaMode2d::{Opaque, Mask, Blend};
    // its Blend mode is standard alpha, not source additive. It is therefore
    // not used as a fallback for the exact additive profile above.
    let color_material = ColorMaterial::default();
    assert_eq!(color_material.alpha_mode, AlphaMode2d::Blend);
    assert_eq!(color_material.alpha_mode(), AlphaMode2d::Blend);
    for mode in [
        AlphaMode2d::Opaque,
        AlphaMode2d::Mask(0.5),
        AlphaMode2d::Blend,
    ] {
        let _is_standard_alpha_mode = matches!(
            mode,
            AlphaMode2d::Opaque | AlphaMode2d::Mask(_) | AlphaMode2d::Blend
        );
    }
}

fn sheet_value(token: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut base = serde_json::json!({
        "file": format!("sprites/missiles/{token}.png"),
        "directions": 16,
        "framesPerDirection": 5,
        "frameWidth": 116,
        "frameHeight": 66,
        "originX": 58,
        "originY": 76,
        "fps": 25,
        "blend": "add",
        "loopStart": 0,
        "loopEnd": 4
    });
    if let (Some(base_obj), serde_json::Value::Object(extra_obj)) = (base.as_object_mut(), extra) {
        for (key, value) in extra_obj {
            base_obj.insert(key, value);
        }
    }
    base
}

#[test]
fn public_profile_builder_is_bounded_typed_and_never_alpha_or_0to9_fallback() {
    let manifest_value = serde_json::json!({
        "firebolt": sheet_value("firebolt", serde_json::json!({
            "explosion": "fireexplode",
            "light": {"radius": 7, "color": 16757312}
        })),
        "icebolt": sheet_value("icebolt", serde_json::json!({
            "framesPerDirection": 6,
            "frameWidth": 92,
            "frameHeight": 55,
            "originX": 46,
            "originY": 71,
            "loopEnd": 5,
            "explosion": "iceexplode",
            "light": {"radius": 7, "color": 5329407}
        })),
        "chargedbolt": sheet_value("chargedbolt", serde_json::json!({
            "framesPerDirection": 10,
            "frameWidth": 85,
            "frameHeight": 78,
            "originX": 41,
            "originY": 42,
            "loopStart": 2,
            "loopEnd": 8,
            "overlay": "lightning",
            "light": {"radius": 3, "color": 16777215, "flicker": 4}
        }))
    });
    let manifest = MissileManifest::from_value(&manifest_value).unwrap();

    for (profile, explosion, light_color) in [
        (
            ClassicProjectileProfile::FireBolt,
            "fireexplode",
            16_757_312u32,
        ),
        (
            ClassicProjectileProfile::IceBolt,
            "iceexplode",
            5_329_407u32,
        ),
    ] {
        let material = build_classic_projectile_material_profile_from_manifest(profile, &manifest)
            .expect("additive Fire/Ice body profile");
        assert_eq!(material.version, CLASSIC_PROJECTILE_VISUAL_PROFILE_VERSION);
        assert_eq!(material.profile, profile);
        assert_eq!(material.asset_path.as_str(), profile.asset_path());
        assert_eq!(material.blend_state, BlendState::ADDITIVE);
        assert_eq!(
            material.source_alpha_upload,
            ClassicProjectileSourceAlphaUpload::PremultipliedOnUpload
        );
        assert_eq!(
            material.source_color_space,
            ClassicProjectileSourceColorSpace::UnresolvedNotModeled
        );
        assert_eq!(
            material.material_runtime(),
            ClassicProjectileMaterialRuntime::TypedAbsent
        );
        assert_eq!(
            material.material_runtime().as_str(),
            "typed-absent-not-integrated"
        );
        assert_eq!(
            material.deferred_effects,
            vec![
                UnsupportedProjectileVisual::Explosion {
                    explosion: explosion.to_string()
                },
                UnsupportedProjectileVisual::Light {
                    radius: 7,
                    color: light_color,
                    flicker: None
                }
            ]
        );
        // Origin above frameHeight is preserved, not clamped.
        assert!(material.frame_box.origin().1 > material.frame_box.height as i32);
        assert_eq!(material.timing.fps.numerator(), 25);
        assert_eq!(material.timing.fps.denominator(), 1);
        let frame0 = material.resolve_frame(16384, 0).unwrap();
        assert_eq!(frame0.direction, 4);
        assert_eq!(frame0.frame, 0);
    }

    let charged = manifest.sheet("chargedbolt").unwrap();
    assert_eq!(
        unsupported_projectile_visuals(ClassicProjectileProfile::ChargedBolt, charged),
        vec![
            UnsupportedProjectileVisual::UnsupportedLoopMetadata {
                profile: ClassicProjectileProfile::ChargedBolt,
                loop_range: Some(ProjectileLoopRange { start: 2, end: 8 }),
                frames_per_direction: 10,
            },
            UnsupportedProjectileVisual::Overlay {
                overlay: "lightning".to_string()
            },
            UnsupportedProjectileVisual::Light {
                radius: 3,
                color: 16_777_215,
                flicker: Some(4)
            },
        ]
    );
    assert!(matches!(
        build_classic_projectile_material_profile(ClassicProjectileProfile::ChargedBolt, charged),
        Err(UnsupportedProjectileVisual::UnsupportedLoopMetadata {
            profile: ClassicProjectileProfile::ChargedBolt,
            loop_range: Some(ProjectileLoopRange { start: 2, end: 8 }),
            frames_per_direction: 10,
        })
    ));
    assert!(matches!(
        charged.resolve_playback_frame(ClassicProjectileProfile::ChargedBolt, 16384, 0),
        Err(ProjectileAssetError::UnsupportedProjectilePlayback { .. })
    ));

    // Non-additive blend is a typed blocker, never alpha fallback.
    let normal = serde_json::json!({
        "firebolt": sheet_value("firebolt", serde_json::json!({"blend": "normal"}))
    });
    let normal_manifest = MissileManifest::from_value(&normal).unwrap();
    assert_eq!(
        *normal_manifest.sheet("firebolt").unwrap().blend(),
        ProjectileBlend::Normal
    );
    assert!(matches!(
        build_classic_projectile_material_profile_from_manifest(
            ClassicProjectileProfile::FireBolt,
            &normal_manifest
        ),
        Err(UnsupportedProjectileVisual::NonAdditiveBlend { blend }) if blend == "normal"
    ));

    // Events and non-integer fps are explicit blockers.
    let events = serde_json::json!({
        "firebolt": sheet_value("firebolt", serde_json::json!({"events": {"4": 1}}))
    });
    let events_manifest = MissileManifest::from_value(&events).unwrap();
    assert_eq!(
        events_manifest
            .sheet("firebolt")
            .unwrap()
            .events()
            .event_count(),
        1
    );
    assert!(matches!(
        build_classic_projectile_material_profile_from_manifest(
            ClassicProjectileProfile::FireBolt,
            &events_manifest
        ),
        Err(UnsupportedProjectileVisual::UnsupportedEvents { event_count: 1 })
    ));
    let non_integer = serde_json::json!({
        "firebolt": sheet_value("firebolt", serde_json::json!({"fps": 12.5}))
    });
    let non_integer_manifest = MissileManifest::from_value(&non_integer).unwrap();
    assert_eq!(
        non_integer_manifest.sheet("firebolt").unwrap().fps(),
        ProjectileSourceFps::UnsupportedNonInteger { raw: 12.5 }
    );
    assert!(matches!(
        build_classic_projectile_material_profile_from_manifest(
            ClassicProjectileProfile::FireBolt,
            &non_integer_manifest
        ),
        Err(UnsupportedProjectileVisual::UnsupportedSourceFps { .. })
    ));
    assert_eq!(
        *non_integer_manifest.sheet("firebolt").unwrap().events(),
        ProjectileEventPolicy::Absent
    );
}

#[test]
fn real_classic_missile_material_opt_in() {
    let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
        eprintln!(
            "skipped real_classic_missile_material_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let root = std::path::PathBuf::from(root);
    let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
        Ok(path) => std::path::PathBuf::from(path),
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
    let pack = LocalClassicPack::open(&root, &provenance).expect("validated local classic pack");
    let manifest_rel = d2s_classic_assets::AssetRelPath::parse(MISSILES_MANIFEST_PATH).unwrap();
    let manifest_bytes = pack
        .read_verified_manifest(&manifest_rel, SLICE_MAX_FILE_BYTES)
        .expect("provenance-verified missiles.json");
    assert_eq!(
        to_hex(&sha256_bytes(&manifest_bytes)),
        "b35b176e831f3a2068b9fdfa7cbe933f65897adf303e69ee877aedc09bfddce4"
    );
    let manifest = MissileManifest::from_json_bytes(&manifest_bytes).unwrap();
    assert_eq!(manifest.sheets().len(), 306);

    let expected_supported = [
        (
            ClassicProjectileProfile::FireBolt,
            5u32,
            116u32,
            66u32,
            (58i32, 76i32),
            580u32,
            1056u32,
            "fireexplode",
            16_757_312u32,
            None::<u32>,
        ),
        (
            ClassicProjectileProfile::IceBolt,
            6,
            92,
            55,
            (46, 71),
            552,
            880,
            "iceexplode",
            5_329_407,
            None,
        ),
    ];
    for (
        profile,
        frames,
        frame_width,
        frame_height,
        origin,
        page_width,
        page_height,
        explosion,
        light_color,
        flicker,
    ) in expected_supported
    {
        let loaded = load_classic_projectile_asset(
            &pack,
            profile,
            SLICE_MAX_FILE_BYTES,
            PngDecodeLimits::default(),
        )
        .unwrap_or_else(|error| panic!("load {profile:?}: {error}"));
        assert_eq!(
            loaded.page_size(),
            d2s_classic_assets::PixelSize::new(page_width, page_height)
        );
        assert_eq!(loaded.sheet.directions(), 16);
        assert_eq!(loaded.sheet.frames_per_direction(), frames);
        assert_eq!(loaded.sheet.frame_box().width, frame_width);
        assert_eq!(loaded.sheet.frame_box().height, frame_height);
        assert_eq!(loaded.sheet.frame_box().origin(), origin);
        assert_eq!(loaded.timing.fps.numerator(), 25);
        assert_eq!(loaded.timing.fps.denominator(), 1);
        assert_eq!(*loaded.sheet.events(), ProjectileEventPolicy::Absent);
        assert_eq!(
            loaded.sheet.loop_range(),
            Some(ProjectileLoopRange {
                start: 0,
                end: frames - 1
            })
        );
        assert_eq!(loaded.sheet.overlay(), None);

        let material = build_classic_projectile_material_profile(profile, &loaded.sheet)
            .expect("real Fire/Ice additive profile");
        assert_eq!(material.version, CLASSIC_PROJECTILE_VISUAL_PROFILE_VERSION);
        assert_eq!(material.profile, profile);
        assert_eq!(material.asset_path.as_str(), profile.asset_path());
        assert_eq!(material.frame_box.origin(), origin);
        assert_eq!(material.blend_state, BlendState::ADDITIVE);
        assert_eq!(
            material.source_alpha_upload,
            ClassicProjectileSourceAlphaUpload::PremultipliedOnUpload
        );
        assert_eq!(
            material.source_color_space,
            ClassicProjectileSourceColorSpace::UnresolvedNotModeled
        );
        assert_eq!(
            material.material_runtime(),
            ClassicProjectileMaterialRuntime::TypedAbsent
        );
        assert_eq!(
            material.deferred_effects,
            vec![
                UnsupportedProjectileVisual::Explosion {
                    explosion: explosion.to_string()
                },
                UnsupportedProjectileVisual::Light {
                    radius: 7,
                    color: light_color,
                    flicker,
                }
            ]
        );
        let period = u64::from(frames) * 1200;
        for (turn, direction) in [(0u16, 7u8), (16384, 4), (32768, 5), (49152, 6)] {
            let epoch = material.resolve_frame(turn, 0).unwrap();
            assert_eq!(epoch.direction, direction);
            assert_eq!(epoch.frame, 0);
            assert_eq!(material.resolve_frame(turn, 1199).unwrap().frame, 0);
            assert_eq!(material.resolve_frame(turn, 1200).unwrap().frame, 1);
            assert_eq!(material.resolve_frame(turn, period).unwrap().frame, 0);
            assert_eq!(
                material.resolve_frame(turn, period + 1200).unwrap().frame,
                1
            );
            let crop = loaded.crop_frame_rgba8(&epoch).unwrap();
            assert_eq!(crop.len() as u32, frame_width * frame_height * 4);
        }
    }

    // Charged Bolt: blocked loop 2..8 plus overlay/light, never 0..9/idle.
    let charged = load_classic_projectile_asset(
        &pack,
        ClassicProjectileProfile::ChargedBolt,
        SLICE_MAX_FILE_BYTES,
        PngDecodeLimits::default(),
    )
    .expect("load Charged Bolt metadata/page for explicit typed evidence");
    assert_eq!(
        charged.page_size(),
        d2s_classic_assets::PixelSize::new(850, 1248)
    );
    assert_eq!(charged.sheet.directions(), 16);
    assert_eq!(charged.sheet.frames_per_direction(), 10);
    assert_eq!(charged.sheet.frame_box().width, 85);
    assert_eq!(charged.sheet.frame_box().height, 78);
    assert_eq!(charged.sheet.frame_box().origin(), (41, 42));
    assert_eq!(
        charged.sheet.loop_range(),
        Some(ProjectileLoopRange { start: 2, end: 8 })
    );
    assert_eq!(charged.sheet.overlay(), Some("lightning"));
    assert_eq!(charged.sheet.explosion(), None);
    assert_eq!(*charged.sheet.blend(), ProjectileBlend::Add);
    let charged_light = charged.sheet.light().unwrap();
    assert_eq!(charged_light.radius, 3);
    assert_eq!(charged_light.color, 16_777_215);
    assert_eq!(charged_light.flicker, Some(4));
    assert_eq!(
        unsupported_projectile_visuals(ClassicProjectileProfile::ChargedBolt, &charged.sheet),
        vec![
            UnsupportedProjectileVisual::UnsupportedLoopMetadata {
                profile: ClassicProjectileProfile::ChargedBolt,
                loop_range: Some(ProjectileLoopRange { start: 2, end: 8 }),
                frames_per_direction: 10,
            },
            UnsupportedProjectileVisual::Overlay {
                overlay: "lightning".to_string()
            },
            UnsupportedProjectileVisual::Light {
                radius: 3,
                color: 16_777_215,
                flicker: Some(4),
            },
        ]
    );
    assert!(matches!(
        build_classic_projectile_material_profile(
            ClassicProjectileProfile::ChargedBolt,
            &charged.sheet
        ),
        Err(UnsupportedProjectileVisual::UnsupportedLoopMetadata {
            profile: ClassicProjectileProfile::ChargedBolt,
            loop_range: Some(ProjectileLoopRange { start: 2, end: 8 }),
            frames_per_direction: 10,
        })
    ));
    assert!(matches!(
        charged.resolve_playback_frame(16384, 0),
        Err(ProjectileAssetError::UnsupportedProjectilePlayback { .. })
    ));

    // Parsed real manifest entries also preserve unsupported non-integer fps.
    assert!(matches!(
        manifest.sheet("shout").unwrap().fps(),
        ProjectileSourceFps::UnsupportedNonInteger { raw } if raw == 12.5
    ));
}
