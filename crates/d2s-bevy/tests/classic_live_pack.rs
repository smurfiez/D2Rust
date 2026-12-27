//! Bounded live-scene browser pack plan and preparation tests.
//!
//! Synthetic tests use in-memory provenance/manifest bytes only: no real media
//! is embedded or committed and no files are written. The `*_opt_in` test does
//! nothing unless `D2S_CLASSIC_ASSETS_ROOT` (and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`) is set; it then fills the live memory plan
//! from the native `LocalClassicPack` via the actual snapshot files (read-only)
//! and verifies preflight, sealing, floor/metadata and provider equality with
//! the native/from-pack preparation paths.

#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;

use d2s_bevy::classic::visual::{
    ClassicFallen1Mode, ClassicHeroMode, ClassicLiveProfile, ClassicResolvedSurface,
};
use d2s_bevy::{
    ClassicBrowserPackPlan, ClassicBrowserPackScope, ClassicFrameResolver, ClassicLiveSceneError,
    ClassicSceneError, MemoryPackLimits, PackRequestKind, prepare_classic_live_scene,
    prepare_classic_live_scene_from_pack,
};
use d2s_classic_assets::{
    AssetRelPath, LocalClassicPack, SLICE_MAX_FILE_BYTES, sha256_bytes, to_hex,
};

const EXPECTED_SORCERESS_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

const TOP_MANIFESTS: [&str; 5] = [
    "gear.json",
    "missiles.json",
    "monsters.json",
    "tiles.json",
    "timings.json",
];
const LIVE_TOTAL_REQUESTS: usize = 30;
const LIVE_TOTAL_BYTES: u64 = 1_881_064;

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
                "part": "Bounded live pack plan",
                "manifests": [{manifest_json}],
                "media": [{media_json}]
            }}]
        }}"#
    )
    .into_bytes()
}

fn valid_shape_provenance() -> Vec<u8> {
    provenance_bytes(
        &[
            ("gear.json", b"{}"),
            ("missiles.json", b"{}"),
            ("monsters.json", b"{}"),
            ("tiles.json", b"{}"),
            ("timings.json", b"{}"),
        ],
        &[("gear", 7), ("sprites/monsters", 1), ("tiles", 1)],
    )
}

#[test]
fn live_plan_scope_initial_requests_reset_and_probe_scope_mismatch() {
    let prov = valid_shape_provenance();
    let mut plan = ClassicBrowserPackPlan::from_live_provenance_bytes(&prov)
        .expect("live plan initializes from provenance with all five manifest digests");
    assert_eq!(plan.scope(), ClassicBrowserPackScope::Live);
    assert_eq!(plan.limits(), MemoryPackLimits::default());
    assert_eq!(plan.staged_total_bytes(), 0);
    assert!(!plan.is_sealed());
    let pending = plan.pending_requests().expect("initial manifest requests");
    assert_eq!(
        pending
            .iter()
            .map(|request| request.path.as_str())
            .collect::<Vec<_>>(),
        TOP_MANIFESTS
    );
    assert!(
        pending
            .iter()
            .all(|request| request.kind == PackRequestKind::Manifest)
    );
    assert_eq!(plan.pending_requests().unwrap(), pending);

    // Reset preserves the live scope and restarts from the five manifests.
    plan.reset(&prov).expect("valid provenance reset");
    assert_eq!(plan.scope(), ClassicBrowserPackScope::Live);
    assert_eq!(
        plan.phase(),
        d2s_bevy::ClassicBrowserPackPhase::TopLevelManifests
    );
    assert_eq!(plan.staged_total_bytes(), 0);
    assert_eq!(plan.pending_requests().unwrap(), pending);

    // Probe-scoped plans refuse finish_live typed (no silent probe/live mix).
    let probe =
        ClassicBrowserPackPlan::from_provenance_bytes(&prov).expect("probe plan initializes");
    assert_eq!(probe.scope(), ClassicBrowserPackScope::Probe);
    match probe.finish_live().unwrap_err() {
        ClassicLiveSceneError::Classic(ClassicSceneError::InvalidPreparedScene { reason }) => {
            assert!(
                reason.contains("live-scoped"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected probe-scope finish_live rejection, got {other:?}"),
    }

    // Pending live plan refuses finish_live typed with the first missing path.
    let live = ClassicBrowserPackPlan::from_live_provenance_bytes(&prov)
        .expect("second live plan initializes");
    match live.finish_live().unwrap_err() {
        ClassicLiveSceneError::Classic(ClassicSceneError::Asset(
            d2s_classic_assets::ClassicAssetError::MissingRequiredContent { path },
        )) => assert_eq!(path.as_str(), "gear.json"),
        other => panic!("expected pending-file live failure, got {other:?}"),
    }
}

#[test]
fn live_plan_rejects_malformed_manifests_without_advancing_or_sealing() {
    let prov = valid_shape_provenance();
    let mut plan =
        ClassicBrowserPackPlan::from_live_provenance_bytes(&prov).expect("live plan initializes");
    let pending = plan.pending_requests().unwrap();
    for request in &pending {
        plan.stage_file(&request.path, b"{}").unwrap();
    }
    let error = plan.pending_requests().unwrap_err();
    assert!(matches!(
        error,
        ClassicSceneError::Asset(d2s_classic_assets::ClassicAssetError::GearMetadata(_))
    ));
    assert_eq!(plan.scope(), ClassicBrowserPackScope::Live);
    assert_eq!(
        plan.phase(),
        d2s_bevy::ClassicBrowserPackPhase::TopLevelManifests
    );
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), 10);
    assert!(plan.pending_requests().is_err());

    // Explicit staging limits apply to the live plan exactly as the probe plan.
    let limits = MemoryPackLimits {
        max_file_bytes: 1,
        max_total_bytes: 1024,
    };
    let mut limited = ClassicBrowserPackPlan::from_live_provenance_bytes_with_limits(&prov, limits)
        .expect("live plan with explicit limits");
    assert_eq!(limited.limits(), limits);
    let pending = limited.pending_requests().unwrap();
    match limited.stage_file(&pending[0].path, b"{}").unwrap_err() {
        ClassicSceneError::Asset(d2s_classic_assets::ClassicAssetError::LimitExceeded {
            subject,
            limit,
            actual,
        }) => {
            assert_eq!(subject, pending[0].path.as_str());
            assert_eq!(limit, 1);
            assert_eq!(actual, 2);
        }
        other => panic!("expected LimitExceeded, got {other:?}"),
    }
    assert_eq!(limited.staged_total_bytes(), 0);
}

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

#[test]
fn real_classic_live_pack_plan_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!("skipped real_classic_live_pack_plan_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let local = LocalClassicPack::open(&root, &provenance_path)
        .expect("open validated native classic pack");
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let mut plan = ClassicBrowserPackPlan::from_live_provenance_bytes(&provenance_bytes)
        .expect("initialize live-scoped browser plan from provenance");
    assert_eq!(plan.scope(), ClassicBrowserPackScope::Live);
    assert_eq!(plan.limits(), MemoryPackLimits::default());
    assert!(!plan.is_sealed());

    let mut manifests: Vec<AssetRelPath> = Vec::new();
    let mut retained: Vec<AssetRelPath> = Vec::new();
    let mut batches: Vec<Vec<AssetRelPath>> = Vec::new();
    let mut supplied_bytes_total = 0u64;
    loop {
        let pending = plan.pending_requests().expect("derive next live requests");
        if pending.is_empty() {
            break;
        }
        assert_eq!(plan.pending_requests().unwrap(), pending);
        batches.push(pending.iter().map(|request| request.path.clone()).collect());
        if batches.len() == 1 {
            assert_eq!(
                plan.phase(),
                d2s_bevy::ClassicBrowserPackPhase::TopLevelManifests
            );
            assert_eq!(pending.len(), 5);
            assert_eq!(
                pending
                    .iter()
                    .map(|request| request.path.as_str())
                    .collect::<Vec<_>>(),
                TOP_MANIFESTS
            );
            assert!(
                pending
                    .iter()
                    .all(|request| request.kind == PackRequestKind::Manifest)
            );
        }
        if batches.len() == 2 {
            assert_eq!(
                plan.phase(),
                d2s_bevy::ClassicBrowserPackPhase::RootRetained
            );
            assert_eq!(pending.len(), 3);
        }
        if batches.len() == 3 {
            assert_eq!(
                plan.phase(),
                d2s_bevy::ClassicBrowserPackPhase::LeafRetained
            );
            assert!(
                pending
                    .iter()
                    .all(|request| request.kind == PackRequestKind::Retained)
            );
        }
        assert!(
            batches.len() <= 3,
            "live plan must derive in bounded phases"
        );
        for request in pending {
            let bytes = match request.kind {
                PackRequestKind::Manifest => local
                    .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
                    .expect("read actual manifest bytes"),
                PackRequestKind::Retained => local
                    .read_retained_file(&request.path, SLICE_MAX_FILE_BYTES)
                    .expect("read actual retained bytes"),
            };
            plan.stage_file(&request.path, &bytes)
                .expect("stage actual source bytes");
            supplied_bytes_total += bytes.len() as u64;
            if request.kind == PackRequestKind::Manifest {
                manifests.push(request.path.clone());
            } else {
                retained.push(request.path.clone());
            }
        }
    }
    assert_eq!(batches.len(), 3);
    assert_eq!(manifests.len(), 5);
    assert_eq!(retained.len(), 25);
    assert_eq!(
        manifests.len() + retained.len(),
        LIVE_TOTAL_REQUESTS,
        "live plan requests exactly the five manifests plus 25 retained files"
    );
    assert_eq!(
        supplied_bytes_total, LIVE_TOTAL_BYTES,
        "live plan stages the exact pinned source bytes for 30 requests"
    );
    assert_eq!(plan.phase(), d2s_bevy::ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), supplied_bytes_total);
    assert!(
        plan.staged_total_bytes() <= MemoryPackLimits::default().max_total_bytes,
        "bounded live staging total {} exceeds default MemoryPackLimits",
        plan.staged_total_bytes()
    );
    assert!(!plan.is_sealed());
    assert!(plan.pending_requests().unwrap().is_empty());

    // Live-scoped derivation must request STF-RN gear layers and Fallen1
    // A1/A2 pages in addition to the legacy probe NU subset.
    let retained_strs: Vec<&str> = retained.iter().map(|path| path.as_str()).collect();
    assert!(retained_strs.contains(&"gear/sorceress.json"));
    assert!(retained_strs.contains(&"sprites/monsters/fallen1.json"));
    assert!(retained_strs.contains(&"sprites/monsters/fallen1-NU.png"));
    assert!(retained_strs.contains(&"sprites/monsters/fallen1-A1.png"));
    assert!(retained_strs.contains(&"sprites/monsters/fallen1-A2.png"));
    assert!(retained_strs.contains(&"tiles/blood-moor.png"));
    assert!(retained_strs.contains(&"sprites/missiles/firebolt.png"));
    assert!(retained_strs.contains(&"sprites/missiles/chargedbolt.png"));
    assert!(retained_strs.contains(&"sprites/missiles/icebolt.png"));
    assert!(
        retained_strs
            .iter()
            .any(|path| path.starts_with("sprites/gear/sorceress/") && path.ends_with(".bin"))
    );
    let gear_bins = retained_strs
        .iter()
        .filter(|path| path.starts_with("sprites/gear/sorceress/") && path.ends_with(".bin"))
        .count();
    assert!(
        gear_bins >= 8,
        "expected at least the source STF layer sheets"
    );
    let mut unique = retained_strs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), retained_strs.len());

    // Eagerly preflights every accepted profile/page/frame before sealing,
    // consumes the plan and moves the sealed pack into the owned provider.
    let prepared = plan
        .finish_live()
        .expect("live plan preflights, seals and constructs prepared scene");
    assert_eq!(prepared.floor().sprites.len(), 289);
    assert_eq!(prepared.floor().report.area, "blood-moor");
    assert_eq!(
        prepared.floor().report.atlas_path.as_str(),
        "tiles/blood-moor.png"
    );
    assert_eq!(prepared.floor().report.grid_radius, 8);
    assert_eq!(prepared.floor().report.cell_count, 289);
    assert_eq!(
        (prepared.floor().image.width, prepared.floor().image.height),
        (1296, 738)
    );

    let metadata = prepared.metadata();
    assert_eq!(metadata.len(), 5);
    assert!(prepared.has_projectile_capability());
    for profile in d2s_classic_assets::missiles::ClassicProjectileProfile::ALL {
        let prepared_projectile = prepared
            .projectile_profile(profile)
            .expect("real live scene carries validated projectile metadata");
        assert_eq!(prepared_projectile.profile, profile);
        assert_eq!(
            prepared_projectile.timing.asset_path.as_str(),
            profile.asset_path()
        );
    }
    let hero_nu = prepared
        .animation_metadata(ClassicLiveProfile::sorceress_empty(
            ClassicHeroMode::Neutral,
        ))
        .expect("hero NU metadata");
    let hero_rn = prepared
        .animation_metadata(ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run))
        .expect("hero RN metadata");
    let fallen_nu = prepared
        .animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu))
        .expect("fallen NU metadata");
    let fallen_a1 = prepared
        .animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
        .expect("fallen A1 metadata");
    let fallen_a2 = prepared
        .animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2))
        .expect("fallen A2 metadata");
    assert_eq!(
        (
            hero_nu.directions(),
            hero_nu.frames_per_direction(),
            hero_nu.fps
        ),
        (16, 8, 12.5)
    );
    assert_eq!(
        (
            hero_rn.directions(),
            hero_rn.frames_per_direction(),
            hero_rn.fps
        ),
        (16, 8, 25.0)
    );
    assert_eq!(
        (
            fallen_nu.directions(),
            fallen_nu.frames_per_direction(),
            fallen_nu.fps
        ),
        (8, 20, 25.0)
    );
    assert_eq!(
        (
            fallen_a1.directions(),
            fallen_a1.frames_per_direction(),
            fallen_a1.fps
        ),
        (8, 10, 25.0)
    );
    assert_eq!(
        (
            fallen_a2.directions(),
            fallen_a2.frames_per_direction(),
            fallen_a2.fps
        ),
        (8, 15, 25.0)
    );

    // Native path and from-pack path produce identical floor and metadata.
    let native = prepare_classic_live_scene(&root, &provenance_path)
        .expect("native prepare_classic_live_scene");
    let from_pack = prepare_classic_live_scene_from_pack(local.clone())
        .expect("prepare_classic_live_scene_from_pack");
    assert_eq!(prepared.floor(), native.floor());
    assert_eq!(prepared.floor(), from_pack.floor());
    assert_eq!(prepared.metadata(), native.metadata());
    assert_eq!(prepared.metadata(), from_pack.metadata());
    assert_eq!(prepared.projectile_metadata(), native.projectile_metadata());
    assert_eq!(
        prepared.projectile_metadata(),
        from_pack.projectile_metadata()
    );
    let expected_png_sha = [
        (
            d2s_classic_assets::missiles::ClassicProjectileProfile::FireBolt,
            "7a4278903fefe528452454986b3c4479d6f923159b3fcd6037bf1fa31b57d449",
            "d8c02aa43279ffb087ec40089a72aff1043ab11fa75528b97f2039068f07f16b",
            580u32,
            1056u32,
        ),
        (
            d2s_classic_assets::missiles::ClassicProjectileProfile::ChargedBolt,
            "e3d33cb3c847a2f7a556d8c14b38fbc0dd2002e80394b26dfb8f5c49a3401eab",
            "93ec4738f0c14728ae47dfc2052d2aa019b67a3f669225186e3fb5d2a7667ea5",
            850,
            1248,
        ),
        (
            d2s_classic_assets::missiles::ClassicProjectileProfile::IceBolt,
            "12327143b716fd8643a3188272b79425335f34c262e65bcd82a97ee69c2b19a1",
            "8dc00f0de1346f4bef5ef08a5b15627c0325506c7ddfb223ac4d37713b131491",
            552,
            880,
        ),
    ];
    for (profile, png_sha, rgba_sha, width, height) in expected_png_sha {
        let prepared_projectile = prepared.projectile_profile(profile).expect("prepared");
        assert_eq!(prepared_projectile.page_key.width, width);
        assert_eq!(prepared_projectile.page_key.height, height);
        assert_eq!(to_hex(&prepared_projectile.page_key.png_sha256), png_sha);
        assert_eq!(to_hex(&prepared_projectile.page_key.rgba8_sha256), rgba_sha);
    }
    let mut native_resolver_for_projectiles =
        ClassicFrameResolver::open(&root, &provenance_path).expect("open projectile resolver");
    for profile in d2s_classic_assets::missiles::ClassicProjectileProfile::ALL {
        for (direction, frame) in [(0u8, 0u32), (4, 2), (15, 4)] {
            let sealed_frame = prepared
                .resolve_projectile_frame(profile, direction, frame)
                .expect("sealed provider resolves projectile frame");
            let native_frame = native_resolver_for_projectiles
                .resolve_projectile_frame(profile, direction, frame)
                .expect("native resolver resolves projectile frame");
            assert_eq!(*sealed_frame, *native_frame);
            assert_eq!(sealed_frame.profile, profile);
            assert_eq!(sealed_frame.direction, direction);
            assert_eq!(sealed_frame.frame, frame);
        }
    }

    // Owned sealed-memory provider resolves identical frames to the native
    // resolver; real pixels match known source geometry.
    let mut native_resolver =
        ClassicFrameResolver::open(&root, &provenance_path).expect("open native live resolver");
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
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2),
            4,
            0,
        ),
    ];
    for (profile, direction, frame) in live_cases {
        let sealed_frame = prepared
            .resolve_live_frame(profile, direction, frame)
            .expect("sealed memory provider resolves");
        let native_frame = native_resolver
            .resolve_live_frame(profile, direction, frame)
            .expect("native provider resolves");
        assert_eq!(*sealed_frame, *native_frame);
        assert_eq!(sealed_frame.key, native_frame.key);
        assert_eq!(sealed_frame.profile, profile);
    }
    let hero_frame = prepared
        .resolve_live_frame(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            4,
            0,
        )
        .expect("hero golden frame");
    assert_eq!((hero_frame.width, hero_frame.height), (54, 72));
    assert_eq!(
        (hero_frame.center_offset.x, hero_frame.center_offset.y),
        (-13.0, -32.0)
    );
    match &hero_frame.surface {
        ClassicResolvedSurface::TightImage { rgba8, .. } => {
            assert_eq!(to_hex(&sha256_bytes(rgba8)), EXPECTED_SORCERESS_SHA);
        }
        other => panic!("expected hero tight image, got {other:?}"),
    }
    let fallen_frame = prepared
        .resolve_live_frame(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu), 4, 0)
        .expect("fallen NU frame");
    assert_eq!((fallen_frame.width, fallen_frame.height), (34, 55));
    assert_eq!(
        (fallen_frame.center_offset.x, fallen_frame.center_offset.y),
        (-1.0, -23.5)
    );

    // Sealed memory provider fails typed for an unknown/unprepared source
    // rather than reading ambient files.
    let missing = prepared.resolve_live_frame(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        4,
        999,
    );
    assert!(matches!(
        missing,
        Err(ClassicLiveSceneError::Provider { .. })
    ));

    eprintln!(
        "real classic live pack plan verified: batches=3 manifests=5 retained={} staged_bytes={} gear_bins={} floor_cells=289 profiles=5 projectiles=3",
        retained_strs.len(),
        supplied_bytes_total,
        gear_bins
    );
}

#[test]
fn real_live_plan_missile_manifest_hash_and_missing_page_root_fail_typed_preseal_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!(
            "skipped real_live_plan_missile_manifest_hash_and_missing_page_root_fail_typed_preseal_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let local = LocalClassicPack::open(&root, &provenance_path).expect("open validated pack");
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let provenance_value: serde_json::Value =
        serde_json::from_slice(&provenance_bytes).expect("provenance JSON");

    let stage_until_error =
        |mut plan: ClassicBrowserPackPlan| -> (ClassicBrowserPackPlan, ClassicSceneError) {
            for _batch in 0..8 {
                let pending = match plan.pending_requests() {
                    Ok(pending) => pending,
                    Err(error) => return (plan, error),
                };
                if pending.is_empty() {
                    panic!("plan unexpectedly derived all requests without failing");
                }
                for request in pending {
                    let bytes = match request.kind {
                        PackRequestKind::Manifest => local
                            .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
                            .expect("read actual manifest bytes"),
                        PackRequestKind::Retained => local
                            .read_retained_file(&request.path, SLICE_MAX_FILE_BYTES)
                            .expect("read actual retained bytes"),
                    };
                    plan.stage_file(&request.path, &bytes)
                        .expect("stage actual source bytes");
                }
            }
            panic!("plan did not fail within bounded derivation batches");
        };

    // 1. Provenance-declared `missiles.json` digest mismatch: staging the real
    // bytes succeeds, root retained derivation succeeds, leaf derivation fails
    // typed HashMismatch while unsealed with staged state preserved.
    let mut bad_hash = provenance_value.clone();
    let mut replaced = 0usize;
    for part in bad_hash["parts"].as_array_mut().expect("parts") {
        for manifest in part["manifests"].as_array_mut().expect("manifests") {
            if manifest["path"] == "missiles.json" {
                manifest["sha256"] = serde_json::json!(
                    "0000000000000000000000000000000000000000000000000000000000000000"
                );
                replaced += 1;
            }
        }
    }
    assert_eq!(
        replaced, 1,
        "provenance has one missiles.json manifest entry"
    );
    let mut plan = ClassicBrowserPackPlan::from_live_provenance_bytes(
        &serde_json::to_vec(&bad_hash).expect("bad hash provenance bytes"),
    )
    .expect("provenance hash mismatch is validated against staged bytes");
    let pending = plan.pending_requests().expect("initial manifests");
    assert_eq!(pending.len(), 5);
    let mut staged_before_missiles = 0u64;
    let mut hash_error = None;
    for request in pending {
        let bytes = local
            .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
            .expect("read actual manifest bytes");
        match plan.stage_file(&request.path, &bytes) {
            Ok(()) => staged_before_missiles += bytes.len() as u64,
            Err(error) => {
                hash_error = Some(error);
                break;
            }
        }
    }
    match hash_error.expect("missiles manifest hash mismatch rejected at stage") {
        ClassicSceneError::Asset(d2s_classic_assets::ClassicAssetError::HashMismatch {
            path,
            ..
        }) => assert_eq!(path.as_str(), "missiles.json"),
        other => panic!("expected typed missiles.json HashMismatch, got {other:?}"),
    }
    assert_eq!(
        plan.phase(),
        d2s_bevy::ClassicBrowserPackPhase::TopLevelManifests
    );
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), staged_before_missiles);
    assert!(
        plan.requests()
            .iter()
            .all(|request| request.path.as_str() != "sprites/missiles/firebolt.png"),
        "leaf requests are not derived after a manifest hash failure"
    );

    // 2. Provenance lacks the `sprites/missiles` retained media root: leaf
    // derivation fails typed MissingRetained before any missile page request
    // exists and before seal.
    let mut missing_root = provenance_value.clone();
    let mut removed = 0usize;
    for part in missing_root["parts"].as_array_mut().expect("parts") {
        let media = part["media"].as_array_mut().expect("media");
        let before = media.len();
        media.retain(|entry| entry["path"] != "sprites/missiles");
        if media.len() != before {
            removed += 1;
        }
    }
    assert_eq!(removed, 1, "provenance has one sprites/missiles media root");
    let plan = ClassicBrowserPackPlan::from_live_provenance_bytes(
        &serde_json::to_vec(&missing_root).expect("missing root provenance bytes"),
    )
    .expect("plan initializes without sprites/missiles media root");
    let (plan, error) = stage_until_error(plan);
    match &error {
        ClassicSceneError::Asset(d2s_classic_assets::ClassicAssetError::MissingRetained {
            path,
        }) => assert_eq!(path.as_str(), "sprites/missiles/chargedbolt.png"),
        other => panic!("expected typed MissingRetained for missile page, got {other:?}"),
    }
    assert_eq!(
        plan.phase(),
        d2s_bevy::ClassicBrowserPackPhase::RootRetained
    );
    assert!(!plan.is_sealed());
    assert!(plan.staged_total_bytes() > 0);
    assert!(plan.requests().iter().all(|request| {
        !request.path.as_str().starts_with("sprites/missiles/")
            && request.path.as_str() != "missiles.json"
            || request.kind == PackRequestKind::Manifest
    }));
}
