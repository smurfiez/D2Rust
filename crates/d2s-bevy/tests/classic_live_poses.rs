//! Bounded live Classic pose/frame resolution tests.
//!
//! Synthetic tests use in-memory packs and synthetic PNG/manifest bytes only:
//! no real media is embedded or committed and no files are written. The
//! `real_*_opt_in` test does nothing unless `D2S_CLASSIC_ASSETS_ROOT` (and
//! optionally `D2S_CLASSIC_ASSETS_PROVENANCE`) is set; it then validates the
//! live Sorceress `NU`/`RN` and Fallen1 `NU`/`A1`/`A2` frame resolution from
//! the real snapshot through both the native and sealed-memory readers.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use d2s_bevy::classic::placement::packed_frame_center;
use d2s_bevy::classic::visual::{
    CLASSIC_LIVE_POSE_MAP_VERSION, CLASSIC_PROBE_VISUAL_MAP_VERSION, ClassicFallen1Mode,
    ClassicHeroMode, ClassicLiveAnimationMetadata, ClassicLiveClipClock, ClassicLiveFrameKey,
    ClassicLiveProfile, ClassicResolvedSurface, ClassicSceneError, MAX_LIVE_ANIMATION_FPS,
    classic_live_clip_frame_index, validate_classic_live_fps,
};
use d2s_bevy::{
    CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FRAME, CLASSIC_PROBE_VARIANT,
    CLASSIC_PROBE_VISUAL_FALLEN1, CLASSIC_PROBE_VISUAL_SORCERESS, ClassicFrameKey,
    ClassicFrameResolver, ClassicVisualProfile, MAX_CACHED_FRAMES, MAX_CACHED_PAGES,
};
use d2s_classic_assets::manifest::ExactSourceFps;
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, DirectionLut, FrameBox, FrameEvents, GearBinLimits,
    GearBinSheet, GearClassManifest, GearClassProfile, GearComposeError, GearComposeLimits,
    GearCompositionPass, GearEquipment, GearFacing, GearMetadata, GeometryError, LocalClassicPack,
    MemoryClassicPack, PackRequestKind, PackedSheet, PngDecodeLimits, SLICE_MAX_FILE_BYTES,
    TimingsDocument, URect, compose_resolved_gear_frame, decode_png_rgba8, gear_bin_asset_path,
    load_resolved_gear_sheets_with_stats, resolve_gear_animation, sha256_bytes, to_hex,
};

const EXPECTED_SORCERESS_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

/// Synthetic 4x4 RGBA PNG (distinct per-cell colors, generated for this test).
const TEST_PNG_4X4: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0,
    0, 0, 169, 241, 158, 126, 0, 0, 0, 43, 73, 68, 65, 84, 120, 218, 21, 200, 49, 1, 0, 48, 12,
    195, 176, 0, 43, 48, 159, 5, 21, 126, 155, 123, 232, 81, 146, 125, 35, 84, 37, 99, 8, 117, 46,
    48, 132, 202, 69, 13, 161, 234, 3, 57, 200, 35, 49, 9, 3, 12, 7, 0, 0, 0, 0, 73, 69, 78, 68,
    174, 66, 96, 130,
];

fn opt_in_paths() -> Option<(PathBuf, PathBuf)> {
    let root = std::env::var("D2S_CLASSIC_ASSETS_ROOT").ok()?;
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
    Some((root, provenance))
}

fn provenance_bytes(manifests: &[(&str, &[u8])], media: &[(&str, u64)]) -> Vec<u8> {
    let manifest_json = manifests
        .iter()
        .map(|(path, bytes)| {
            format!(
                r#"{{"path": "{path}", "bytes": {}, "sha256": "{}"}}"#,
                bytes.len(),
                to_hex(&sha256_bytes(bytes))
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let media_json = media
        .iter()
        .map(|(path, files)| format!(r#"{{"path": "{path}", "files": {files}}}"#))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"{{
            "probe": "Matching player-owned CLASSIC-install bounded test fixture",
            "build_pin": {{"build": "test-build"}},
            "run_status": {{"exitCode": 0, "error": null}},
            "checks": {{
                "all_selected_manifests_present_and_valid_json": true,
                "all_selected_pinned_manifest_names_match": true
            }},
            "parts": [{{
                "part": "Bounded live poses",
                "manifests": [{manifest_json}],
                "media": [{media_json}]
            }}]
        }}"#
    )
    .into_bytes()
}

#[test]
fn live_pose_modes_are_closed_and_reject_unknown_without_fallback() {
    assert_eq!(CLASSIC_LIVE_POSE_MAP_VERSION, 1);
    assert_eq!(CLASSIC_PROBE_VISUAL_MAP_VERSION, 1);
    assert_eq!(
        ClassicVisualProfile::resolve_probe_visual(1, 0).unwrap(),
        ClassicVisualProfile::SorceressEmptyIdle
    );
    assert_eq!(
        ClassicVisualProfile::resolve_probe_visual(2, 0).unwrap(),
        ClassicVisualProfile::Fallen1Idle
    );
    assert_eq!(
        ClassicVisualProfile::SorceressEmptyIdle.profile_name(),
        "sorceress-stf-nu-empty-idle"
    );
    assert_eq!(
        ClassicVisualProfile::Fallen1Idle.profile_name(),
        "fallen1-nu-idle"
    );

    assert_eq!(
        ClassicHeroMode::ALL,
        [ClassicHeroMode::Neutral, ClassicHeroMode::Run]
    );
    assert_eq!(
        ClassicHeroMode::from_mode_code("NU").unwrap(),
        ClassicHeroMode::Neutral
    );
    assert_eq!(
        ClassicHeroMode::from_mode_code("RN").unwrap(),
        ClassicHeroMode::Run
    );
    for unknown in [
        "", "nu", "rn", "SC", "A1", "WL", "RN ", " RN", "DEAD", "IDLE",
    ] {
        let error = ClassicHeroMode::from_mode_code(unknown).unwrap_err();
        assert!(
            matches!(error, ClassicSceneError::UnsupportedLivePose { .. }),
            "hero mode {unknown:?} must fail closed, got {error:?}"
        );
    }

    assert_eq!(
        ClassicFallen1Mode::ALL,
        [
            ClassicFallen1Mode::Nu,
            ClassicFallen1Mode::Attack1,
            ClassicFallen1Mode::Attack2
        ]
    );
    assert_eq!(
        ClassicFallen1Mode::from_mode_code("NU").unwrap(),
        ClassicFallen1Mode::Nu
    );
    assert_eq!(
        ClassicFallen1Mode::from_mode_code("A1").unwrap(),
        ClassicFallen1Mode::Attack1
    );
    assert_eq!(
        ClassicFallen1Mode::from_mode_code("A2").unwrap(),
        ClassicFallen1Mode::Attack2
    );
    for unknown in ["", "nu", "a1", "A3", "WL", "S1", "DD", "A1 ", " A1"] {
        let error = ClassicFallen1Mode::from_mode_code(unknown).unwrap_err();
        assert!(
            matches!(error, ClassicSceneError::UnsupportedLivePose { .. }),
            "fallen1 mode {unknown:?} must fail closed, got {error:?}"
        );
    }

    let hero_nu = ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral);
    let hero_rn = ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run);
    let fallen_nu = ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu);
    let fallen_a1 = ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1);
    assert_eq!(hero_nu.animation_key(), "STF-NU");
    assert_eq!(hero_rn.animation_key(), "STF-RN");
    assert_eq!(fallen_nu.animation_key(), "fallen1-NU");
    assert_eq!(fallen_a1.animation_key(), "fallen1-A1");
    assert_eq!(hero_nu.mode_code(), "NU");
    assert_eq!(hero_rn.mode_code(), "RN");
    assert_eq!(fallen_a1.mode_code(), "A1");
    assert_eq!(hero_rn.hero_mode(), Some(ClassicHeroMode::Run));
    assert_eq!(hero_rn.fallen1_mode(), None);
    assert_eq!(fallen_a1.hero_mode(), None);
    assert_eq!(fallen_a1.fallen1_mode(), Some(ClassicFallen1Mode::Attack1));
    // Full profile identity (class + mode) is in the frame key, so equal
    // direction/frame values under different modes are distinct keys.
    let key_nu = ClassicLiveFrameKey::new(hero_nu, 4, 0);
    let key_rn = ClassicLiveFrameKey::new(hero_rn, 4, 0);
    let key_fallen_nu = ClassicLiveFrameKey::new(fallen_nu, 4, 0);
    let key_fallen_a1 = ClassicLiveFrameKey::new(fallen_a1, 4, 0);
    assert_ne!(key_nu, key_rn);
    assert_ne!(key_fallen_nu, key_fallen_a1);
    assert_eq!(key_nu.direction, 4);
    assert_eq!(key_rn.frame, 0);
}

#[test]
fn live_clip_clock_is_fractional_bounded_forward_only_and_resets_on_mode_change() {
    let events_a1: FrameEvents = BTreeMap::from([(7, 1)]);
    let nu = ClassicLiveAnimationMetadata::new(
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
        "STF-NU".to_string(),
        16,
        8,
        12.5,
        FrameEvents::new(),
    )
    .unwrap();
    let rn = ClassicLiveAnimationMetadata::new(
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run),
        "STF-RN".to_string(),
        16,
        8,
        25.0,
        FrameEvents::new(),
    )
    .unwrap();
    let a1 = ClassicLiveAnimationMetadata::new(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        "fallen1-A1".to_string(),
        8,
        10,
        25.0,
        events_a1.clone(),
    )
    .unwrap();

    // Grounded event facts are exposed only where source metadata declares them.
    assert!(nu.events().is_empty());
    assert_eq!(nu.expected_event(0), None);
    assert_eq!(a1.events(), &events_a1);
    assert_eq!(a1.expected_event(7), Some(1));
    assert_eq!(a1.expected_event(0), None);
    assert_eq!(a1.expected_event(10), None);
    assert_eq!(nu.frame_rate(), 12.5);
    assert_eq!(nu.mode_code(), "NU");
    assert_eq!(a1.animation_key(), "fallen1-A1");
    assert_eq!(a1.directions(), 8);

    // Fractional 12.5 fps positions are floored, never rounded to a tick:
    // 1.5 frames -> frame 1 (rounding would yield 2).
    assert_eq!(classic_live_clip_frame_index(12.5, 8, 0.0).unwrap(), 0);
    assert_eq!(classic_live_clip_frame_index(12.5, 8, 0.02).unwrap(), 0);
    assert_eq!(
        classic_live_clip_frame_index(12.5, 8, 1.5 / 12.5).unwrap(),
        1
    );
    assert_eq!(
        classic_live_clip_frame_index(12.5, 8, 3.5 / 12.5).unwrap(),
        3
    );
    assert_eq!(
        classic_live_clip_frame_index(12.5, 8, 5.25 / 12.5).unwrap(),
        5
    );
    // Modulo frame count wraps 9.75 source frames to 1.75 -> frame 1.
    assert_eq!(
        classic_live_clip_frame_index(12.5, 8, 9.75 / 12.5).unwrap(),
        1
    );
    assert_eq!(
        classic_live_clip_frame_index(12.5, 8, 8.0 / 12.5).unwrap(),
        0
    );
    // 25 fps source timing uses exact elapsed ticks.
    assert_eq!(classic_live_clip_frame_index(25.0, 8, 0.12).unwrap(), 3);
    assert_eq!(classic_live_clip_frame_index(25.0, 8, 0.04).unwrap(), 1);
    assert_eq!(
        classic_live_clip_frame_index(25.0, 8, 8.0 / 25.0).unwrap(),
        0
    );

    let mut clock = nu.clock().unwrap();
    assert_eq!(clock.profile(), nu.profile);
    assert_eq!(clock.playhead_frames(), 0.0);
    assert_eq!(clock.advance_by(0.12).unwrap(), 1); // 1.5 frames -> 1
    assert!((clock.playhead_frames() - 1.5).abs() < 1e-12);
    assert_eq!(clock.advance_by(0.08).unwrap(), 2); // 2.5 frames -> 2
    assert_eq!(clock.advance_by(0.42).unwrap(), 7); // 7.75 -> 7
    assert_eq!(clock.frame_at_elapsed(0.0).unwrap(), 7); // peek, no advance
    assert_eq!(clock.advance_by(0.16).unwrap(), 1); // 9.75 wraps to 1.75 -> 1
    assert_eq!(clock.playhead_frames(), 1.75);

    // Mode change resets playhead and adopts new source fps.
    clock.select(&rn).unwrap();
    assert_eq!(clock.profile(), rn.profile);
    assert_eq!(clock.fps(), 25.0);
    assert_eq!(clock.playhead_frames(), 0.0);
    assert_eq!(clock.advance_by(0.12).unwrap(), 3);
    assert_eq!(clock.playhead_frames(), 3.0);
    // Re-selecting the identical metadata identity preserves the playhead.
    clock.select(&rn).unwrap();
    assert_eq!(clock.playhead_frames(), 3.0);
    assert_eq!(clock.advance_by(0.08).unwrap(), 5);
    // Switching to Fallen1 A1 resets again and never continues hero run.
    clock.select(&a1).unwrap();
    assert_eq!(clock.profile(), a1.profile);
    assert_eq!(clock.playhead_frames(), 0.0);
    assert_eq!(clock.advance_by(0.12).unwrap(), 3);
    clock.reset();
    assert_eq!(clock.playhead_frames(), 0.0);
    assert_eq!(clock.advance_by(0.5).unwrap(), 2); // 12.5 frames on 10-frame clip -> 2

    // Invalid fps/frame-count/elapsed inputs fail typed, never divide by zero
    // or return NaN.
    assert!(validate_classic_live_fps(12.5).is_ok());
    assert!(validate_classic_live_fps(MAX_LIVE_ANIMATION_FPS).is_ok());
    for bad_fps in [
        0.0,
        -0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        MAX_LIVE_ANIMATION_FPS + 0.1,
    ] {
        assert!(matches!(
            validate_classic_live_fps(bad_fps),
            Err(ClassicSceneError::InvalidLiveAnimation { .. })
        ));
        assert!(matches!(
            classic_live_clip_frame_index(bad_fps, 8, 0.1),
            Err(ClassicSceneError::InvalidLiveAnimation { .. })
        ));
    }
    assert!(matches!(
        classic_live_clip_frame_index(12.5, 0, 0.1),
        Err(ClassicSceneError::InvalidLiveAnimation { .. })
    ));
    for bad_elapsed in [-0.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(
            classic_live_clip_frame_index(12.5, 8, bad_elapsed),
            Err(ClassicSceneError::InvalidLiveClockInput { .. })
        ));
        assert!(matches!(
            clock.advance_by(bad_elapsed),
            Err(ClassicSceneError::InvalidLiveClockInput { .. })
        ));
    }
    // A huge but finite elapsed time still reduces into a bounded frame.
    let huge = classic_live_clip_frame_index(12.5, 8, 1.0e15).unwrap();
    assert!(huge < 8);
    assert!(classic_live_clip_frame_index(12.5, 8, f64::MAX).unwrap() < 8);

    // Metadata identity/geometry/fps/events validation fails typed.
    for bad in [
        ClassicLiveAnimationMetadata {
            profile: nu.profile,
            animation_key: "STF-RN".to_string(),
            mode_code: "NU",
            directions: 16,
            frames_per_direction: 8,
            fps: 12.5,
            fps_exact: None,
            events: FrameEvents::new(),
        },
        ClassicLiveAnimationMetadata {
            profile: nu.profile,
            animation_key: "STF-NU".to_string(),
            mode_code: "RN",
            directions: 16,
            frames_per_direction: 8,
            fps: 12.5,
            fps_exact: None,
            events: FrameEvents::new(),
        },
        ClassicLiveAnimationMetadata {
            profile: nu.profile,
            animation_key: "STF-NU".to_string(),
            mode_code: "NU",
            directions: 16,
            frames_per_direction: 0,
            fps: 12.5,
            fps_exact: None,
            events: FrameEvents::new(),
        },
        ClassicLiveAnimationMetadata {
            profile: nu.profile,
            animation_key: "STF-NU".to_string(),
            mode_code: "NU",
            directions: 16,
            frames_per_direction: 8,
            fps: 0.0,
            fps_exact: None,
            events: FrameEvents::new(),
        },
        ClassicLiveAnimationMetadata {
            profile: nu.profile,
            animation_key: "STF-NU".to_string(),
            mode_code: "NU",
            directions: 16,
            frames_per_direction: 8,
            fps: 12.5,
            fps_exact: None,
            events: BTreeMap::from([(8, 1)]),
        },
        ClassicLiveAnimationMetadata {
            profile: nu.profile,
            animation_key: "STF-NU".to_string(),
            mode_code: "NU",
            directions: 16,
            frames_per_direction: 8,
            fps: 12.5,
            fps_exact: None,
            events: BTreeMap::from([(0, 0)]),
        },
    ] {
        assert!(matches!(
            bad.validate(),
            Err(ClassicSceneError::InvalidLiveAnimation { .. })
        ));
        assert!(matches!(
            ClassicLiveClipClock::new(&bad),
            Err(ClassicSceneError::InvalidLiveAnimation { .. })
        ));
    }
}

fn fallen_sheet_value(
    page: &str,
    frames_per_direction: u32,
    fps: f64,
    events: Option<serde_json::Value>,
    empty_index: Option<usize>,
) -> serde_json::Value {
    let mut frames = Vec::new();
    for index in 0..(8 * frames_per_direction as usize) {
        if Some(index) == empty_index {
            frames.extend([0u64, 0, 0, 1, 1, 0, 0]);
        } else {
            frames.extend([0u64, 0, 0, 4, 4, 0, 0]);
        }
    }
    let mut sheet = serde_json::json!({
        "pages": [page],
        "directions": 8,
        "framesPerDirection": frames_per_direction,
        "frameWidth": 4,
        "frameHeight": 4,
        "originX": 2,
        "originY": 2,
        "frames": frames,
        "fps": fps,
    });
    if let Some(events) = events {
        sheet["events"] = events;
    }
    sheet
}

fn memory_pack_from_staged(
    manifests: &[(&str, &[u8])],
    media: &[(&str, u64)],
    manifest_paths: &[&str],
    retained: &[(&str, &[u8])],
) -> MemoryClassicPack {
    let provenance = provenance_bytes(manifests, media);
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    for path in manifest_paths {
        pack.require_manifest(&AssetRelPath::parse(path).unwrap())
            .unwrap();
    }
    for (path, _) in retained {
        pack.require_retained_file(&AssetRelPath::parse(path).unwrap())
            .unwrap();
    }
    for request in pack.pending_requests() {
        let bytes = match request.kind {
            PackRequestKind::Manifest => manifests
                .iter()
                .find(|(path, _)| *path == request.path.as_str())
                .map(|(_, bytes)| *bytes)
                .unwrap_or_else(|| panic!("missing staged manifest {}", request.path)),
            PackRequestKind::Retained => retained
                .iter()
                .find(|(path, _)| *path == request.path.as_str())
                .map(|(_, bytes)| *bytes)
                .unwrap_or_else(|| panic!("missing staged retained {}", request.path)),
        };
        pack.stage_file(&request.path, bytes).unwrap();
    }
    assert!(pack.pending_requests().is_empty());
    pack.seal().unwrap();
    pack
}

fn synthetic_fallen_pack(
    fallen_manifest: &[u8],
    monsters_manifest: &[u8],
    timings_manifest: &[u8],
    page_paths: &[(&str, &[u8])],
) -> MemoryClassicPack {
    let mut retained: Vec<(&str, &[u8])> = vec![("sprites/monsters/fallen1.json", fallen_manifest)];
    retained.extend(page_paths.iter().copied());
    let mut media_roots = vec![("sprites/monsters", (page_paths.len() + 1) as u64)];
    if media_roots[0].1 == 0 {
        media_roots.clear();
    }
    memory_pack_from_staged(
        &[
            ("monsters.json", monsters_manifest),
            ("timings.json", timings_manifest),
        ],
        &media_roots,
        &["monsters.json", "timings.json"],
        &retained,
    )
}

#[test]
fn synthetic_fallen_live_modes_cache_independently_and_never_fallback_to_nu() {
    let nu_page = "sprites/monsters/fallen1-NU.png";
    let a1_page = "sprites/monsters/fallen1-A1.png";
    let nu_sheet = fallen_sheet_value(nu_page, 2, 25.0, None, Some(2));
    let a1_events = serde_json::json!({"1": 1});
    let a1_sheet = fallen_sheet_value(a1_page, 2, 25.0, Some(a1_events.clone()), None);
    let fallen_manifest = serde_json::to_vec(&serde_json::json!({
        "NU": nu_sheet,
        "A1": a1_sheet,
    }))
    .unwrap();
    let monsters = serde_json::to_vec(&serde_json::json!({
        "fallen1": {"NU": 64, "A1": 64}
    }))
    .unwrap();
    let timings = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "looks": {"fallen1": {
            "NU": {"framesPerDirection": 2, "fps": 25},
            "A1": {"framesPerDirection": 2, "fps": 25, "events": a1_events},
        }}
    }))
    .unwrap();
    let pack = synthetic_fallen_pack(
        &fallen_manifest,
        &monsters,
        &timings,
        &[(nu_page, TEST_PNG_4X4), (a1_page, TEST_PNG_4X4)],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);

    let nu = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
        .unwrap();
    assert_eq!(
        nu.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu)
    );
    assert_eq!(nu.key, ClassicLiveFrameKey::new(nu.profile, 0, 0));
    assert_eq!(nu.fps, 25.0);
    assert_eq!(nu.animation.animation_key(), "fallen1-NU");
    assert_eq!(nu.animation.mode_code(), "NU");
    assert_eq!(nu.animation.directions(), 8);
    assert_eq!(nu.animation.frames_per_direction(), 2);
    assert_eq!(nu.animation.events(), &FrameEvents::new());
    assert_eq!(nu.expected_event(0), None);
    assert_eq!((nu.width, nu.height), (4, 4));
    match &nu.surface {
        ClassicResolvedSurface::PageRegion { page, source } => {
            assert_eq!(page.path.as_str(), nu_page);
            assert_eq!(page.rgba8.len(), 4 * 4 * 4);
            assert_eq!(
                (source.x, source.y, source.width, source.height),
                (0, 0, 4, 4)
            );
        }
        other => panic!("fallen live frame must be a page region, got {other:?}"),
    }
    let lut = DirectionLut::from_directions(8).unwrap();
    assert_eq!(nu.direction_order_index, lut.order_index(0).unwrap());
    let expected_center =
        packed_frame_center(URect::new(0, 0, 4, 4), FrameBox::new(4, 4, 2, 2).unwrap()).unwrap();
    assert_eq!(nu.center_offset, expected_center);

    let nu_again = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
        .unwrap();
    assert!(Arc::ptr_eq(&nu, &nu_again));

    let a1 = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0)
        .unwrap();
    assert_eq!(
        a1.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1)
    );
    assert_eq!(a1.animation.animation_key(), "fallen1-A1");
    assert_eq!(a1.animation.fps, 25.0);
    assert_eq!(a1.animation.events(), &FrameEvents::from([(1, 1)]));
    assert_eq!(
        a1.animation.exact_frame_rate(),
        Some(ExactSourceFps::new(25, 1).unwrap())
    );
    assert_eq!(a1.expected_event(1), Some(1));
    assert_eq!(a1.expected_event(0), None);
    assert_eq!(a1.expected_event(2), None);
    assert_eq!(
        a1.page_region().map(|(page, _)| page.path.as_str()),
        Some(a1_page)
    );
    assert!(!Arc::ptr_eq(&nu, &a1));
    assert_ne!(nu.key, a1.key);
    assert_ne!(nu.profile, a1.profile);

    let a1_again = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0)
        .unwrap();
    assert!(Arc::ptr_eq(&a1, &a1_again));

    // Different frame under the same mode misses frames but hits the page.
    let a1_next = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 1)
        .unwrap();
    assert!(!Arc::ptr_eq(&a1, &a1_next));
    assert_eq!(a1_next.key.frame, 1);
    assert_eq!(a1_next.fps, 25.0);
    let stats = resolver.stats();
    assert_eq!(stats.frame_misses, 3);
    assert_eq!(stats.frame_hits, 2);
    assert_eq!(stats.page_misses, 2);
    assert_eq!(stats.page_hits, 1);
    assert!(stats.frame_cache_len <= MAX_CACHED_FRAMES);
    assert!(stats.page_cache_len <= MAX_CACHED_PAGES);
    assert_eq!(resolver.stats().frame_cache_len, 3);

    // Out-of-range direction/frame reject typed and never populate the cache.
    let cache_len = resolver.stats().frame_cache_len;
    let misses = resolver.stats().frame_misses;
    assert!(matches!(
        resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 8, 0),
        Err(ClassicSceneError::Geometry(
            GeometryError::DirectionOutOfBounds {
                direction: 8,
                directions: 8
            }
        ))
    ));
    assert!(matches!(
        resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 2),
        Err(ClassicSceneError::Geometry(
            GeometryError::FrameOutOfBounds {
                frame: 2,
                frames_per_direction: 2
            }
        ))
    ));
    // Explicit source empty frame stays a typed EmptyFrame, not NU fallback.
    match resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 1, 0) {
        Err(ClassicSceneError::EmptyFrame {
            subject,
            direction,
            frame,
        }) => {
            assert_eq!(subject, "fallen1 NU");
            assert_eq!(direction, 1);
            assert_eq!(frame, 0);
        }
        other => panic!("expected typed EmptyFrame, got {other:?}"),
    }
    assert_eq!(resolver.stats().frame_cache_len, cache_len);
    assert_eq!(resolver.stats().frame_misses, misses + 3);

    // A2 is genuinely absent from this synthetic manifest: typed missing
    // content, no silent fallback to NU, and repeated attempts fail the same.
    for _ in 0..2 {
        match resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack2, 0, 0) {
            Err(ClassicSceneError::MissingRequiredContent { subject }) => {
                assert_eq!(subject, "sprites/monsters/fallen1.json mode A2");
            }
            other => panic!("expected typed missing A2 mode, got {other:?}"),
        }
    }
    assert_eq!(resolver.stats().frame_cache_len, cache_len);
    match resolver.live_animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2))
    {
        Err(ClassicSceneError::MissingRequiredContent { subject }) => {
            assert_eq!(subject, "sprites/monsters/fallen1.json mode A2");
        }
        other => panic!("expected typed missing A2 metadata, got {other:?}"),
    }
    let a1_meta = resolver
        .live_animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
        .unwrap();
    assert_eq!(a1_meta, a1.animation);
}

#[test]
fn synthetic_corrupt_fallen_modes_fail_typed_not_fallback_to_nu() {
    let nu_page = "sprites/monsters/fallen1-NU.png";
    let a1_page = "sprites/monsters/fallen1-A1.png";
    let nu_sheet = serde_json::to_vec(&fallen_sheet_value(nu_page, 2, 25.0, None, None)).unwrap();
    let nu_value: serde_json::Value = serde_json::from_slice(&nu_sheet).unwrap();
    let a1_events = serde_json::json!({"1": 1});
    let a1_value = fallen_sheet_value(a1_page, 2, 25.0, Some(a1_events.clone()), None);
    let monsters = serde_json::to_vec(&serde_json::json!({
        "fallen1": {"NU": 64, "A1": 64}
    }))
    .unwrap();

    // 1) Timings fps mismatch fails before mode state mutation; NU still works.
    let fallen_manifest = serde_json::to_vec(&serde_json::json!({
        "NU": nu_value,
        "A1": a1_value,
    }))
    .unwrap();
    let bad_timings = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "looks": {"fallen1": {
            "NU": {"framesPerDirection": 2, "fps": 25},
            "A1": {"framesPerDirection": 2, "fps": 12.5, "events": a1_events},
        }}
    }))
    .unwrap();
    let pack = synthetic_fallen_pack(
        &fallen_manifest,
        &monsters,
        &bad_timings,
        &[(nu_page, TEST_PNG_4X4), (a1_page, TEST_PNG_4X4)],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    match resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0) {
        Err(ClassicSceneError::Asset(ClassicAssetError::Geometry(
            GeometryError::TimingFpsMismatch { sheet, timing },
        ))) => {
            assert_eq!(sheet, Some(25.0));
            assert_eq!(timing, 12.5);
        }
        other => panic!("expected typed timing fps mismatch, got {other:?}"),
    }
    assert_eq!(resolver.stats().frame_cache_len, 0);
    // Failed A1 load must not poison/alias NU.
    let nu = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
        .unwrap();
    assert_eq!(nu.animation.animation_key(), "fallen1-NU");
    assert_eq!(resolver.stats().frame_cache_len, 1);

    // 2) Missing timings mode fails typed (not NU fallback).
    let ok_timings_nu_only = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "looks": {"fallen1": {"NU": {"framesPerDirection": 2, "fps": 25}}}
    }))
    .unwrap();
    let pack = synthetic_fallen_pack(
        &fallen_manifest,
        &monsters,
        &ok_timings_nu_only,
        &[(nu_page, TEST_PNG_4X4), (a1_page, TEST_PNG_4X4)],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    match resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0) {
        Err(ClassicSceneError::MissingRequiredContent { subject }) => {
            assert_eq!(subject, "timings.json fallen1.A1");
        }
        other => panic!("expected typed missing A1 timing, got {other:?}"),
    }
    assert!(
        resolver
            .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
            .is_ok()
    );

    // 3) Corrupt A1 sheet record fails typed.
    let corrupt_manifest = serde_json::to_vec(&serde_json::json!({
        "NU": nu_value,
        "A1": "not a sheet",
    }))
    .unwrap();
    let good_timings = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "looks": {"fallen1": {
            "NU": {"framesPerDirection": 2, "fps": 25},
            "A1": {"framesPerDirection": 2, "fps": 25, "events": a1_events},
        }}
    }))
    .unwrap();
    let pack = synthetic_fallen_pack(
        &corrupt_manifest,
        &monsters,
        &good_timings,
        &[(nu_page, TEST_PNG_4X4), (a1_page, TEST_PNG_4X4)],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    match resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0) {
        Err(ClassicSceneError::Asset(ClassicAssetError::Manifest(_))) => {}
        other => panic!("expected typed manifest error, got {other:?}"),
    }
    assert!(
        resolver
            .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
            .is_ok()
    );

    // 4) Corrupt A1 page PNG fails before mode state mutation; NU still works.
    let pack = synthetic_fallen_pack(
        &fallen_manifest,
        &monsters,
        &good_timings,
        &[(nu_page, TEST_PNG_4X4), (a1_page, b"not a png")],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    match resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0) {
        Err(ClassicSceneError::Asset(ClassicAssetError::PngDecode { .. })) => {}
        other => panic!("expected typed png decode error, got {other:?}"),
    }
    assert!(
        resolver
            .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
            .is_ok()
    );
    // A1 still fails typed (state was never cached from the failed load).
    assert!(matches!(
        resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0),
        Err(ClassicSceneError::Asset(
            ClassicAssetError::PngDecode { .. }
        ))
    ));

    // 5) Zero fps in timings is a typed parse error, never a divide by zero.
    let zero_fps_timings = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "looks": {"fallen1": {
            "NU": {"framesPerDirection": 2, "fps": 0},
        }}
    }))
    .unwrap();
    let pack = synthetic_fallen_pack(
        &fallen_manifest,
        &monsters,
        &zero_fps_timings,
        &[(nu_page, TEST_PNG_4X4), (a1_page, TEST_PNG_4X4)],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    assert!(matches!(
        resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0),
        Err(ClassicSceneError::Asset(ClassicAssetError::Manifest(_)))
    ));

    // 6) Out-of-bound source timing fps (> MAX_LIVE_ANIMATION_FPS) fails typed
    // before mode state insertion and never falls back to NU.
    let high_fps = MAX_LIVE_ANIMATION_FPS + 1.0;
    let high_fps_a1 = serde_json::to_vec(&fallen_sheet_value(
        a1_page,
        2,
        high_fps,
        Some(a1_events.clone()),
        None,
    ))
    .unwrap();
    let high_fps_a1_value: serde_json::Value = serde_json::from_slice(&high_fps_a1).unwrap();
    let high_fps_manifest = serde_json::to_vec(&serde_json::json!({
        "NU": nu_value,
        "A1": high_fps_a1_value,
    }))
    .unwrap();
    let high_fps_timings = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "looks": {"fallen1": {
            "NU": {"framesPerDirection": 2, "fps": 25},
            "A1": {"framesPerDirection": 2, "fps": high_fps, "events": a1_events},
        }}
    }))
    .unwrap();
    let pack = synthetic_fallen_pack(
        &high_fps_manifest,
        &monsters,
        &high_fps_timings,
        &[(nu_page, TEST_PNG_4X4), (a1_page, TEST_PNG_4X4)],
    );
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    assert!(matches!(
        resolver.resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 0, 0),
        Err(ClassicSceneError::InvalidLiveAnimation { .. })
    ));
    assert_eq!(resolver.stats().frame_cache_len, 0);
    assert!(
        resolver
            .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 0, 0)
            .is_ok()
    );
}

fn base64_standard(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(b0 >> 2) as usize] as char);
        out.push(ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(b2 & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn synthetic_gear_metadata_bytes() -> Vec<u8> {
    let palette = base64_standard(&vec![0u8; 256 * 3]);
    let color_maps = (0..8)
        .map(|index| {
            format!(
                r#""t{index}":"{}""#,
                base64_standard(&vec![0xffu8; 21 * 256])
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let colors = (0..21)
        .map(|index| format!(r#""c{index}""#))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"classes":["sorceress"],"palette":"{palette}","colors":[{colors}],"colorMaps":{{{color_maps}}},"items":{{}},"uniques":{{}},"affixes":{{}}}}"#
    )
    .into_bytes()
}

fn synthetic_stf_nu_anim() -> serde_json::Value {
    serde_json::json!({
        "directions": 16,
        "frames": 8,
        "fps": 12.5,
        "layers": [{"component": "RH", "weaponClass": "STF"}],
        "order": "0".repeat(16 * 8),
    })
}

fn synthetic_gear_pack(manifest_bytes: &[u8], metadata_bytes: &[u8]) -> MemoryClassicPack {
    memory_pack_from_staged(
        &[("gear.json", metadata_bytes)],
        &[("gear", 1), ("sprites/gear", 1)],
        &["gear.json"],
        &[("gear/sorceress.json", manifest_bytes)],
    )
}

#[test]
fn synthetic_missing_or_corrupt_hero_rn_fails_typed_not_fallback_to_nu() {
    let metadata_bytes = synthetic_gear_metadata_bytes();
    let metadata =
        GearMetadata::from_json_bytes(&metadata_bytes).expect("synthetic gear metadata must parse");
    assert_eq!(metadata.classes(), ["sorceress"]);

    // Missing STF-RN animation: typed UnknownAnimation, no fallback to NU.
    let missing_rn = serde_json::to_vec(&serde_json::json!({
        "token": "SO",
        "loadouts": [{"weaponClass": "STF", "layers": {"RH": "BST"}}],
        "anims": {"STF-NU": synthetic_stf_nu_anim()},
        "sheets": {"RH-BST-NU-STF": "RH-BST-NU-STF"},
    }))
    .unwrap();
    let pack = synthetic_gear_pack(&missing_rn, &metadata_bytes);
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    for attempt in 0..2 {
        match resolver.resolve_live_hero_frame(ClassicHeroMode::Run, 4, 0) {
            Err(ClassicSceneError::Asset(ClassicAssetError::GearCompose(
                GearComposeError::UnknownAnimation { key },
            ))) => assert_eq!(key, "STF-RN"),
            other => panic!("expected typed missing STF-RN, got {other:?}"),
        }
        assert_eq!(resolver.stats().frame_cache_len, 0);
        assert_eq!(resolver.stats().frame_misses, attempt + 1);
    }
    assert!(matches!(
        resolver.live_animation_metadata(ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)),
        Err(ClassicSceneError::Asset(ClassicAssetError::GearCompose(
            GearComposeError::UnknownAnimation { .. }
        )))
    ));

    // Corrupt STF-RN timing (fps 0): typed manifest error, no fallback.
    let corrupt_rn = serde_json::to_vec(&serde_json::json!({
        "token": "SO",
        "loadouts": [{"weaponClass": "STF", "layers": {"RH": "BST"}}],
        "anims": {
            "STF-NU": synthetic_stf_nu_anim(),
            "STF-RN": {
                "directions": 16,
                "frames": 8,
                "fps": 0,
                "layers": [{"component": "RH", "weaponClass": "STF"}],
                "order": "0".repeat(16 * 8),
            },
        },
        "sheets": {"RH-BST-NU-STF": "RH-BST-NU-STF"},
    }))
    .unwrap();
    let pack = synthetic_gear_pack(&corrupt_rn, &metadata_bytes);
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    match resolver.resolve_live_hero_frame(ClassicHeroMode::Run, 4, 0) {
        Err(ClassicSceneError::Asset(ClassicAssetError::GearMetadata(
            d2s_classic_assets::GearMetadataError::InvalidField { field, .. },
        ))) => assert!(field.contains("anims.STF-RN.fps")),
        other => panic!("expected typed corrupt STF-RN metadata error, got {other:?}"),
    }
    assert_eq!(resolver.stats().frame_cache_len, 0);

    // Unsupported directions in STF-RN also fail typed at metadata parse.
    let bad_dirs_rn = serde_json::to_vec(&serde_json::json!({
        "token": "SO",
        "loadouts": [{"weaponClass": "STF", "layers": {"RH": "BST"}}],
        "anims": {
            "STF-NU": synthetic_stf_nu_anim(),
            "STF-RN": {
                "directions": 7,
                "frames": 8,
                "fps": 25,
                "layers": [{"component": "RH", "weaponClass": "STF"}],
                "order": "0".repeat(16 * 8),
            },
        },
        "sheets": {"RH-BST-NU-STF": "RH-BST-NU-STF"},
    }))
    .unwrap();
    let pack = synthetic_gear_pack(&bad_dirs_rn, &metadata_bytes);
    let mut resolver = ClassicFrameResolver::from_pack(&pack);
    assert!(matches!(
        resolver.resolve_live_hero_frame(ClassicHeroMode::Run, 4, 0),
        Err(ClassicSceneError::Asset(ClassicAssetError::GearMetadata(_)))
    ));
}

#[test]
fn real_classic_live_poses_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!("skipped real_classic_live_poses_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let pack =
        LocalClassicPack::open(&root, &provenance_path).expect("open validated classic pack");
    let mut resolver =
        ClassicFrameResolver::open(&root, &provenance_path).expect("open live resolver");

    // Independently parsed source metadata/timings from the verified pack.
    let gear_metadata = GearMetadata::from_json_bytes(
        &pack
            .read_verified_manifest(
                &AssetRelPath::parse("gear.json").unwrap(),
                SLICE_MAX_FILE_BYTES,
            )
            .unwrap(),
    )
    .expect("gear.json parses");
    let sorceress_manifest = GearClassManifest::from_json_bytes(
        &pack
            .read_retained_file(
                &AssetRelPath::parse("gear/sorceress.json").unwrap(),
                SLICE_MAX_FILE_BYTES,
            )
            .unwrap(),
    )
    .expect("sorceress manifest parses");
    let timings = TimingsDocument::from_json_bytes(
        &pack
            .read_verified_manifest(
                &AssetRelPath::parse("timings.json").unwrap(),
                SLICE_MAX_FILE_BYTES,
            )
            .unwrap(),
    )
    .expect("timings parses");
    let fallen_manifest_bytes = pack
        .read_retained_file(
            &AssetRelPath::parse("sprites/monsters/fallen1.json").unwrap(),
            SLICE_MAX_FILE_BYTES,
        )
        .unwrap();
    let fallen_value = d2s_classic_assets::terrain::parse_strict_json_bytes(
        &fallen_manifest_bytes,
        "sprites/monsters/fallen1.json",
    )
    .unwrap();
    let fallen_modes = fallen_value.as_object().expect("fallen1 manifest mode map");

    // ---- Hero empty STF NU (neutral) ----
    let hero_nu = resolver
        .resolve_live_hero_frame(ClassicHeroMode::Neutral, CLASSIC_PROBE_DOWN_DIRECTION, 0)
        .unwrap();
    assert_eq!(
        hero_nu.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
    );
    assert_eq!(
        hero_nu.key,
        ClassicLiveFrameKey::new(hero_nu.profile, CLASSIC_PROBE_DOWN_DIRECTION, 0)
    );
    assert_eq!((hero_nu.width, hero_nu.height), (54, 72));
    assert_eq!(
        (hero_nu.center_offset.x, hero_nu.center_offset.y),
        (-13.0, -32.0)
    );
    assert_eq!(hero_nu.fps, 12.5);
    assert_eq!(hero_nu.animation.animation_key(), "STF-NU");
    assert_eq!(hero_nu.animation.mode_code(), "NU");
    assert_eq!(hero_nu.animation.directions(), 16);
    assert_eq!(hero_nu.animation.frames_per_direction(), 8);
    assert_eq!(hero_nu.animation.fps, 12.5);
    assert_eq!(hero_nu.animation.frame_rate(), hero_nu.fps);
    assert!(hero_nu.events().is_empty());
    let stf_nu = sorceress_manifest
        .anims()
        .get("STF-NU")
        .expect("STF-NU animation");
    assert_eq!(
        (stf_nu.directions(), stf_nu.frames(), stf_nu.fps()),
        (16, 8, 12.5)
    );
    assert_eq!(hero_nu.animation.events(), stf_nu.events());
    let hero_nu_rgba = match &hero_nu.surface {
        ClassicResolvedSurface::TightImage {
            width,
            height,
            rgba8,
        } => {
            assert_eq!((*width, *height), (54, 72));
            assert_eq!(rgba8.len(), 54 * 72 * 4);
            assert_eq!(to_hex(&sha256_bytes(rgba8)), EXPECTED_SORCERESS_SHA);
            rgba8.clone()
        }
        other => panic!("hero live frame must be a tight composed image, got {other:?}"),
    };
    match &hero_nu.diagnostics {
        d2s_bevy::classic::visual::ClassicFrameDiagnostics::Gear {
            bounds,
            opaque_pixels,
        } => {
            assert_eq!((bounds.x, bounds.y), (-40, -68));
            assert_eq!(*opaque_pixels, 1_132);
        }
        other => panic!("expected gear diagnostics, got {other:?}"),
    }

    // Original static probe map v1 and its golden initial NU frame are unchanged.
    assert_eq!(CLASSIC_PROBE_VISUAL_MAP_VERSION, 1);
    assert_eq!(
        ClassicVisualProfile::resolve_probe_visual(1, 0).unwrap(),
        ClassicVisualProfile::SorceressEmptyIdle
    );
    assert_eq!(
        ClassicVisualProfile::resolve_probe_visual(2, 0).unwrap(),
        ClassicVisualProfile::Fallen1Idle
    );
    let probe_sorceress = resolver
        .resolve_frame(
            CLASSIC_PROBE_VISUAL_SORCERESS,
            CLASSIC_PROBE_VARIANT,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )
        .unwrap();
    assert_eq!(
        probe_sorceress.profile,
        ClassicVisualProfile::SorceressEmptyIdle
    );
    assert_eq!(
        probe_sorceress.key,
        ClassicFrameKey::new(
            CLASSIC_PROBE_VISUAL_SORCERESS,
            CLASSIC_PROBE_VARIANT,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )
    );
    assert_eq!(probe_sorceress.fps, Some(12.5));
    assert_eq!((probe_sorceress.width, probe_sorceress.height), (54, 72));
    assert_eq!(
        (
            probe_sorceress.center_offset.x,
            probe_sorceress.center_offset.y
        ),
        (-13.0, -32.0)
    );
    match &probe_sorceress.surface {
        ClassicResolvedSurface::TightImage { rgba8, .. } => {
            assert_eq!(rgba8, &hero_nu_rgba);
            assert_eq!(to_hex(&sha256_bytes(rgba8)), EXPECTED_SORCERESS_SHA);
        }
        other => panic!("probe sorceress must stay a tight image, got {other:?}"),
    }

    // ---- Hero empty STF RN (run) ----
    let hero_rn = resolver
        .resolve_live_hero_frame(ClassicHeroMode::Run, CLASSIC_PROBE_DOWN_DIRECTION, 0)
        .unwrap();
    assert_eq!(
        hero_rn.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    assert_eq!(
        hero_rn.key,
        ClassicLiveFrameKey::new(hero_rn.profile, CLASSIC_PROBE_DOWN_DIRECTION, 0)
    );
    assert_eq!(hero_rn.fps, 25.0);
    assert_eq!(hero_rn.animation.animation_key(), "STF-RN");
    assert_eq!(hero_rn.animation.mode_code(), "RN");
    assert_eq!(hero_rn.animation.directions(), 16);
    assert_eq!(hero_rn.animation.frames_per_direction(), 8);
    assert_eq!(hero_rn.animation.fps, 25.0);
    let stf_rn = sorceress_manifest
        .anims()
        .get("STF-RN")
        .expect("STF-RN animation");
    assert_eq!(
        (stf_rn.directions(), stf_rn.frames(), stf_rn.fps()),
        (16, 8, 25.0)
    );
    assert_eq!(hero_rn.animation.events(), stf_rn.events());
    let hero_rn_rgba = match &hero_rn.surface {
        ClassicResolvedSurface::TightImage { rgba8, .. } => rgba8.clone(),
        other => panic!("hero RN frame must be a tight image, got {other:?}"),
    };
    assert_ne!(hero_rn_rgba, hero_nu_rgba);
    assert_ne!(hero_rn.animation, hero_nu.animation);
    assert_ne!(hero_rn.profile, hero_nu.profile);
    assert_ne!(hero_rn.key, hero_nu.key);

    // Independent gear composition through the validated public asset helpers
    // matches the resolver's exact RN bytes, bounds, facing and source fps.
    let profile = GearClassProfile::sorceress_evidenced();
    let resolved_rn = resolve_gear_animation(
        &gear_metadata,
        &sorceress_manifest,
        &profile,
        &GearEquipment::new(),
        "RN",
    )
    .expect("resolve STF-RN");
    assert_eq!(resolved_rn.animation_key(), "STF-RN");
    assert_eq!(resolved_rn.mode(), "RN");
    assert_eq!(
        (
            resolved_rn.directions(),
            resolved_rn.frames(),
            resolved_rn.fps()
        ),
        (16, 8, 25.0)
    );
    let loaded_sheets = load_resolved_gear_sheets_with_stats(
        &pack,
        profile.class_id(),
        &resolved_rn,
        GearBinLimits::default(),
    )
    .unwrap();
    let rn_sheets: Vec<Option<GearBinSheet>> = loaded_sheets
        .into_iter()
        .map(|slot| slot.map(|page| page.sheet().clone()))
        .collect();
    let verify_gear_frame = |resolved: &d2s_classic_assets::ResolvedGearAnimation,
                             sheets: &[Option<GearBinSheet>],
                             live: &d2s_bevy::classic::visual::ClassicLiveResolvedFrame,
                             direction: u32,
                             frame: u32| {
        let composed = compose_resolved_gear_frame(
            &gear_metadata,
            resolved,
            sheets,
            direction,
            frame,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        )
        .unwrap();
        let facing = GearFacing::from_sprite_direction(resolved.directions(), direction).unwrap();
        assert_eq!(live.direction_order_index, facing.order_index);
        assert_eq!(live.width, composed.image().width());
        assert_eq!(live.height, composed.image().height());
        match &live.surface {
            ClassicResolvedSurface::TightImage { rgba8, .. } => {
                assert_eq!(rgba8.as_slice(), composed.image().pixels());
            }
            other => panic!("expected tight gear image, got {other:?}"),
        }
        match &live.diagnostics {
            d2s_bevy::classic::visual::ClassicFrameDiagnostics::Gear {
                bounds,
                opaque_pixels,
            } => {
                assert_eq!(*bounds, composed.bounds());
                assert_eq!(*opaque_pixels, composed.opaque_pixels());
            }
            other => panic!("expected gear diagnostics, got {other:?}"),
        }
        let center = d2s_bevy::classic::placement::gear_frame_center(composed.bounds()).unwrap();
        assert_eq!(live.center_offset, center);
    };
    verify_gear_frame(&resolved_rn, &rn_sheets, &hero_rn, 4, 0);
    let hero_rn_other = resolver
        .resolve_live_hero_frame(ClassicHeroMode::Run, 0, 3)
        .unwrap();
    assert_eq!(
        hero_rn_other.key,
        ClassicLiveFrameKey::new(hero_rn.profile, 0, 3)
    );
    assert_ne!(hero_rn_other.key, hero_rn.key);
    assert_eq!(hero_rn_other.fps, 25.0);
    verify_gear_frame(&resolved_rn, &rn_sheets, &hero_rn_other, 0, 3);

    // Cache independence: each profile keeps its own exact frame; no NU/RN alias.
    let hero_nu_again = resolver
        .resolve_live_hero_frame(ClassicHeroMode::Neutral, CLASSIC_PROBE_DOWN_DIRECTION, 0)
        .unwrap();
    assert!(Arc::ptr_eq(&hero_nu, &hero_nu_again));
    let hero_rn_again = resolver
        .resolve_live_hero_frame(ClassicHeroMode::Run, CLASSIC_PROBE_DOWN_DIRECTION, 0)
        .unwrap();
    assert!(Arc::ptr_eq(&hero_rn, &hero_rn_again));
    assert!(!Arc::ptr_eq(&hero_nu, &hero_rn));
    assert!(!Arc::ptr_eq(&hero_rn, &hero_rn_other));
    let hero_cache_len = resolver.stats().frame_cache_len;
    let hero_misses = resolver.stats().frame_misses;
    // Out-of-range live hero direction/frame reject typed and do not cache.
    assert!(matches!(
        resolver.resolve_live_hero_frame(ClassicHeroMode::Run, 16, 0),
        Err(ClassicSceneError::Asset(ClassicAssetError::GearCompose(
            GearComposeError::DirectionOutOfBounds {
                direction: 16,
                directions: 16
            }
        )))
    ));
    assert!(matches!(
        resolver.resolve_live_hero_frame(ClassicHeroMode::Run, 0, 8),
        Err(ClassicSceneError::Asset(ClassicAssetError::GearCompose(
            GearComposeError::FrameOutOfBounds {
                frame: 8,
                frames: 8
            }
        )))
    ));
    assert_eq!(resolver.stats().frame_cache_len, hero_cache_len);
    assert_eq!(resolver.stats().frame_misses, hero_misses + 2);

    // ---- Fallen1 live NU / A1 / A2 ----
    let verify_fallen_frame = |live: &d2s_bevy::classic::visual::ClassicLiveResolvedFrame,
                               mode_code: &str,
                               direction: u32,
                               frame: u32,
                               expect_fps: f64,
                               expect_frames: u32| {
        let sheet_value = fallen_modes
            .get(mode_code)
            .expect("mode present in raw manifest");
        let sheet = PackedSheet::from_manifest_value(sheet_value).unwrap();
        assert_eq!(sheet.directions(), 8);
        assert_eq!(sheet.frames_per_direction(), expect_frames);
        assert_eq!(sheet.fps(), Some(expect_fps));
        let timing = timings
            .timing("fallen1", mode_code)
            .expect("timing present");
        assert_eq!(timing.frames_per_direction, expect_frames);
        assert_eq!(timing.fps, expect_fps);
        assert_eq!(sheet.events(), &timing.events);
        assert_eq!(live.fps, timing.fps);
        assert_eq!(
            live.animation.animation_key(),
            format!("fallen1-{mode_code}")
        );
        assert_eq!(live.animation.mode_code(), mode_code);
        assert_eq!(live.animation.directions(), 8);
        assert_eq!(live.animation.frames_per_direction(), expect_frames);
        assert_eq!(live.animation.events(), &timing.events);
        for event_frame in 0..expect_frames {
            assert_eq!(
                live.expected_event(event_frame),
                timing.events.get(&event_frame).copied()
            );
        }
        assert_eq!(live.expected_event(expect_frames), None);
        let source = match sheet.index_of(direction, frame).unwrap() {
            d2s_classic_assets::SheetFrame::Drawable(source) => source,
            d2s_classic_assets::SheetFrame::Empty => panic!("expected drawable frame"),
        };
        assert_eq!(
            (live.width, live.height),
            (source.source.width, source.source.height)
        );
        assert_eq!(
            live.center_offset,
            packed_frame_center(source.trim, source.frame_box).unwrap()
        );
        let order_index = DirectionLut::from_directions(8)
            .unwrap()
            .order_index(direction)
            .unwrap();
        assert_eq!(live.direction_order_index, order_index);
        match &live.diagnostics {
            d2s_bevy::classic::visual::ClassicFrameDiagnostics::Packed {
                source_rect,
                trim,
                frame_box,
                page_size,
            } => {
                assert_eq!(*source_rect, source.source);
                assert_eq!(*trim, source.trim);
                assert_eq!(*frame_box, source.frame_box);
                assert!(page_size.0 > 0 && page_size.1 > 0);
            }
            other => panic!("expected packed diagnostics, got {other:?}"),
        }
        let (page, region) = live.page_region().expect("packed frame region");
        assert_eq!(region, source.source);
        let expected_page_path = sheet.pages().get(source.page as usize).unwrap();
        assert_eq!(&page.path, expected_page_path);
        let raw_png = pack
            .read_retained_file(expected_page_path, SLICE_MAX_FILE_BYTES)
            .unwrap();
        let decoded = decode_png_rgba8(&raw_png, PngDecodeLimits::default()).unwrap();
        let size = decoded.image.size();
        assert_eq!((page.width, page.height), (size.width, size.height));
        assert_eq!(page.rgba8.as_slice(), decoded.image.pixels());
    };

    let fallen_nu = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, CLASSIC_PROBE_DOWN_DIRECTION, 0)
        .unwrap();
    assert_eq!(
        fallen_nu.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu)
    );
    assert_eq!((fallen_nu.width, fallen_nu.height), (34, 55));
    assert_eq!(
        (fallen_nu.center_offset.x, fallen_nu.center_offset.y),
        (-1.0, -23.5)
    );
    assert_eq!(fallen_nu.fps, 25.0);
    assert_eq!(fallen_nu.animation.animation_key(), "fallen1-NU");
    assert_eq!(fallen_nu.animation.directions(), 8);
    assert_eq!(fallen_nu.animation.frames_per_direction(), 20);
    assert!(fallen_nu.events().is_empty());
    match &fallen_nu.diagnostics {
        d2s_bevy::classic::visual::ClassicFrameDiagnostics::Packed {
            source_rect,
            trim,
            frame_box,
            page_size,
        } => {
            assert_eq!(
                (
                    source_rect.x,
                    source_rect.y,
                    source_rect.width,
                    source_rect.height
                ),
                (81, 534, 34, 55)
            );
            assert_eq!((trim.x, trim.y, trim.width, trim.height), (9, 6, 34, 55));
            assert_eq!(
                (
                    frame_box.width,
                    frame_box.height,
                    frame_box.origin_x,
                    frame_box.origin_y
                ),
                (54, 62, 27, 57)
            );
            assert_eq!(*page_size, (610, 645));
        }
        other => panic!("expected packed diagnostics, got {other:?}"),
    }
    verify_fallen_frame(&fallen_nu, "NU", 4, 0, 25.0, 20);

    // Probe Fallen1 NU frame remains the exact same old geometry/fps/profile.
    let probe_fallen = resolver
        .resolve_frame(
            CLASSIC_PROBE_VISUAL_FALLEN1,
            CLASSIC_PROBE_VARIANT,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )
        .unwrap();
    assert_eq!(probe_fallen.profile, ClassicVisualProfile::Fallen1Idle);
    assert_eq!(probe_fallen.key, ClassicFrameKey::new(2, 0, 4, 0));
    assert_eq!(probe_fallen.fps, Some(25.0));
    assert_eq!((probe_fallen.width, probe_fallen.height), (34, 55));
    assert_eq!(probe_fallen.center_offset, fallen_nu.center_offset);
    assert_eq!(probe_fallen.diagnostics, fallen_nu.diagnostics);
    assert_eq!(
        probe_fallen.direction_order_index,
        fallen_nu.direction_order_index
    );

    let fallen_a1 = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 4, 0)
        .unwrap();
    assert_eq!(
        fallen_a1.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1)
    );
    assert_eq!(fallen_a1.animation.animation_key(), "fallen1-A1");
    assert_eq!(fallen_a1.animation.frames_per_direction(), 10);
    assert_eq!(fallen_a1.fps, 25.0);
    assert_eq!(
        fallen_a1.animation.exact_frame_rate(),
        Some(ExactSourceFps::new(25, 1).unwrap())
    );
    assert_eq!(
        timings.timing("fallen1", "A1").unwrap().fps_exact,
        ExactSourceFps::new(25, 1).unwrap()
    );
    assert_eq!(fallen_a1.expected_event(7), Some(1));
    assert_eq!(fallen_a1.expected_event(0), None);
    assert_eq!(
        fallen_a1.events(),
        &timings.timing("fallen1", "A1").unwrap().events
    );
    assert_eq!(
        fallen_a1.page_region().map(|(page, _)| page.path.as_str()),
        Some("sprites/monsters/fallen1-A1.png")
    );
    verify_fallen_frame(&fallen_a1, "A1", 4, 0, 25.0, 10);
    let fallen_a1_again = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 4, 0)
        .unwrap();
    assert!(Arc::ptr_eq(&fallen_a1, &fallen_a1_again));
    let page_hits_before = resolver.stats().page_hits;
    let fallen_a1_other = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack1, 2, 4)
        .unwrap();
    assert!(!Arc::ptr_eq(&fallen_a1, &fallen_a1_other));
    assert_eq!(
        fallen_a1_other.key,
        ClassicLiveFrameKey::new(fallen_a1.profile, 2, 4)
    );
    assert_eq!(fallen_a1_other.fps, 25.0);
    assert!(resolver.stats().page_hits > page_hits_before);
    verify_fallen_frame(&fallen_a1_other, "A1", 2, 4, 25.0, 10);
    assert_ne!(fallen_nu.key, fallen_a1.key);
    assert_ne!(fallen_nu.profile, fallen_a1.profile);
    assert!(!Arc::ptr_eq(&fallen_nu, &fallen_a1));

    // A2 is genuinely present in both fallen1.json and timings.json.
    let fallen_a2 = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack2, 4, 0)
        .unwrap();
    assert_eq!(
        fallen_a2.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2)
    );
    assert_eq!(fallen_a2.animation.animation_key(), "fallen1-A2");
    assert_eq!(fallen_a2.animation.frames_per_direction(), 15);
    assert_eq!(fallen_a2.fps, 25.0);
    assert_eq!(
        fallen_a2.animation.exact_frame_rate(),
        Some(ExactSourceFps::new(25, 1).unwrap())
    );
    assert_eq!(
        timings.timing("fallen1", "A2").unwrap().fps_exact,
        ExactSourceFps::new(25, 1).unwrap()
    );
    assert_eq!(fallen_a2.expected_event(8), Some(1));
    assert_eq!(fallen_a2.expected_event(7), None);
    assert_eq!(
        fallen_a2.page_region().map(|(page, _)| page.path.as_str()),
        Some("sprites/monsters/fallen1-A2.png")
    );
    verify_fallen_frame(&fallen_a2, "A2", 4, 0, 25.0, 15);
    let fallen_a2_other = resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Attack2, 0, 3)
        .unwrap();
    assert!(!Arc::ptr_eq(&fallen_a2, &fallen_a2_other));
    assert_eq!(
        fallen_a2_other.key,
        ClassicLiveFrameKey::new(fallen_a2.profile, 0, 3)
    );
    verify_fallen_frame(&fallen_a2_other, "A2", 0, 3, 25.0, 15);

    // Bounded caches after all live resolutions.
    let stats = resolver.stats();
    assert!(stats.frame_cache_len <= MAX_CACHED_FRAMES);
    assert!(stats.page_cache_len <= MAX_CACHED_PAGES);
    assert_eq!(stats.frame_cache_capacity, MAX_CACHED_FRAMES);
    assert_eq!(stats.page_cache_capacity, MAX_CACHED_PAGES);
    assert!(stats.frame_hits > 0);
    assert!(stats.page_hits > 0);

    // Live source metadata feeds the pure presentation clock correctly.
    let hero_nu_meta = resolver
        .live_animation_metadata(ClassicLiveProfile::sorceress_empty(
            ClassicHeroMode::Neutral,
        ))
        .unwrap();
    let hero_rn_meta = resolver
        .live_animation_metadata(ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run))
        .unwrap();
    let fallen_a1_meta = resolver
        .live_animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
        .unwrap();
    assert_eq!(hero_nu_meta.fps, 12.5);
    assert_eq!(hero_rn_meta.fps, 25.0);
    assert_eq!(fallen_a1_meta.fps, 25.0);
    assert_eq!(fallen_a1_meta.events(), &FrameEvents::from([(7, 1)]));
    let mut clock = ClassicLiveClipClock::new(&hero_nu_meta).unwrap();
    assert_eq!(clock.advance_by(0.12).unwrap(), 1); // 12.5fps * 0.12 = 1.5 -> 1
    assert_eq!(clock.advance_by(0.08).unwrap(), 2); // 2.5 -> 2 (not rounded)
    clock.select(&hero_rn_meta).unwrap();
    assert_eq!(clock.playhead_frames(), 0.0);
    assert_eq!(clock.advance_by(0.12).unwrap(), 3); // 25fps * 0.12 = 3
    assert_eq!(clock.advance_by(0.08).unwrap(), 5);
    clock.select(&fallen_a1_meta).unwrap();
    assert_eq!(clock.playhead_frames(), 0.0);
    assert_eq!(clock.advance_by(0.12).unwrap(), 3);
    assert_eq!(fallen_a1_meta.expected_event(7), Some(1));

    // Sealed MemoryClassicPack path produces identical live frames to native.
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let mut memory = MemoryClassicPack::from_provenance_bytes(&provenance_bytes)
        .expect("construct memory pack from live subset provenance");
    for path in ["gear.json", "monsters.json", "timings.json"] {
        memory
            .require_manifest(&AssetRelPath::parse(path).unwrap())
            .unwrap();
    }
    let mut retained: Vec<AssetRelPath> = vec![
        AssetRelPath::parse("gear/sorceress.json").unwrap(),
        AssetRelPath::parse("sprites/monsters/fallen1.json").unwrap(),
    ];
    for mode in ["NU", "RN"] {
        let resolved = resolve_gear_animation(
            &gear_metadata,
            &sorceress_manifest,
            &profile,
            &GearEquipment::new(),
            mode,
        )
        .unwrap();
        for layer in resolved.layers() {
            if let Some(stem) = layer.sheet_stem() {
                retained.push(gear_bin_asset_path(profile.class_id(), stem).unwrap());
            }
        }
    }
    for mode in ["NU", "A1", "A2"] {
        let sheet = PackedSheet::from_manifest_value(&fallen_modes[mode]).unwrap();
        for page in sheet.pages() {
            retained.push(page.clone());
        }
    }
    retained.sort();
    retained.dedup();
    for path in &retained {
        memory.require_retained_file(path).unwrap();
    }
    for request in memory.pending_requests() {
        let bytes = match request.kind {
            PackRequestKind::Manifest => pack
                .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
                .unwrap(),
            PackRequestKind::Retained => pack
                .read_retained_file(&request.path, SLICE_MAX_FILE_BYTES)
                .unwrap(),
        };
        memory.stage_file(&request.path, &bytes).unwrap();
    }
    assert!(memory.pending_requests().is_empty());
    memory.seal().expect("seal live subset memory pack");
    let mut memory_resolver = ClassicFrameResolver::from_pack(&memory);
    let live_cases = [
        (
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            4,
            0,
        ),
        (
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run),
            4,
            0,
        ),
        (
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run),
            0,
            3,
        ),
        (ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu), 4, 0),
        (
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            4,
            0,
        ),
        (
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            2,
            4,
        ),
        (
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2),
            4,
            0,
        ),
    ];
    for (live_profile, direction, frame) in live_cases {
        let native = resolver
            .resolve_live_frame(live_profile, direction, frame)
            .unwrap();
        let memo = memory_resolver
            .resolve_live_frame(live_profile, direction, frame)
            .unwrap();
        assert_eq!(*native, *memo);
        assert_eq!(native.fps, memo.fps);
        assert_eq!(native.key, memo.key);
        assert_eq!(native.surface, memo.surface);
    }
    assert_eq!(memory_resolver.stats().page_cache_len, 3);

    // Original probe scene build remains golden and includes all 289 floor cells.
    let scene = resolver.build_probe_scene().unwrap();
    assert_eq!(scene.report.map_version, CLASSIC_PROBE_VISUAL_MAP_VERSION);
    assert_eq!(scene.report.sorceress.sha256, EXPECTED_SORCERESS_SHA);
    assert_eq!(
        (scene.report.sorceress.width, scene.report.sorceress.height),
        (54, 72)
    );
    assert_eq!(scene.report.sorceress.bounds_xy, Some((-40, -68)));
    assert_eq!(scene.report.sorceress.opaque_pixels, Some(1_132));
    assert_eq!(scene.report.fallen1.fps, 25.0);
    assert_eq!(
        (scene.report.fallen1.width, scene.report.fallen1.height),
        (34, 55)
    );
    assert_eq!(scene.report.floor.cell_count, 289);
    scene.validate().unwrap();

    eprintln!(
        "real classic live poses verified: hero NU 54x72 fps=12.5 sha={} opaque=1132; hero RN fps=25 bytes={}; fallen1 NU/A1/A2 fps=25 pages=3; native==sealed-memory; probe scene golden cells=289",
        EXPECTED_SORCERESS_SHA,
        hero_rn.width * hero_rn.height * 4,
    );
}
