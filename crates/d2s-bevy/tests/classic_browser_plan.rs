//! Dual-target Classic browser asset-plan contract tests.
//!
//! Synthetic tests use in-memory provenance/manifest bytes only: no real media
//! is embedded or committed and no files are written. The `*_opt_in` test does
//! nothing unless `D2S_CLASSIC_ASSETS_ROOT` (and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`) is set; it then fills the memory plan from
//! the native `LocalClassicPack` via the actual snapshot files (read-only) and
//! verifies the same golden scene as the native resolver.

use std::path::PathBuf;

use d2s_bevy::classic::{
    CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FRAME, ClassicBrowserPackPhase,
    ClassicBrowserPackPlan, ClassicFrameResolver, ClassicImageKey, ClassicSceneError,
    ClassicSpriteRole, FLOOR_Z,
};
use d2s_bevy::{
    CLASSIC_PROBE_VISUAL_FALLEN1, CLASSIC_PROBE_VISUAL_SORCERESS, PreparedClassicScene,
    prepare_classic_probe_scene, prepare_classic_probe_scene_from_pack,
};
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, MemoryClassicPack, MemoryPackLimits, PackRequest,
    PackRequestKind, SLICE_MAX_FILE_BYTES, sha256_bytes, to_hex,
};

const EXPECTED_SORCERESS_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

const TOP_MANIFESTS: [&str; 4] = ["gear.json", "monsters.json", "tiles.json", "timings.json"];

fn provenance_bytes(manifests: &[(&str, &[u8])], media: &[(&str, u64)]) -> Vec<u8> {
    provenance_bytes_with_build(manifests, media, "test-build")
}

fn provenance_bytes_with_build(
    manifests: &[(&str, &[u8])],
    media: &[(&str, u64)],
    build: &str,
) -> Vec<u8> {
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
            "build_pin": {{"build": "{build}"}},
            "run_status": {{"exitCode": 0, "error": null}},
            "checks": {{
                "all_selected_manifests_present_and_valid_json": true,
                "all_selected_pinned_manifest_names_match": true
            }},
            "parts": [{{
                "part": "Bounded probe",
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
            ("monsters.json", b"{}"),
            ("tiles.json", b"{}"),
            ("timings.json", b"{}"),
        ],
        &[("gear", 7), ("sprites/monsters", 1), ("tiles", 1)],
    )
}

fn manifest_request(path: &str) -> PackRequest {
    PackRequest {
        kind: PackRequestKind::Manifest,
        path: AssetRelPath::parse(path).unwrap(),
    }
}

#[test]
fn plan_drives_sorted_manifests_and_preserves_state_on_stage_failures() {
    let prov = valid_shape_provenance();
    let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&prov)
        .expect("provenance with all four manifest digests initializes");
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
    assert!(!plan.is_sealed());
    assert_eq!(plan.limits(), MemoryPackLimits::default());
    assert_eq!(plan.staged_total_bytes(), 0);

    let expected: Vec<PackRequest> = TOP_MANIFESTS
        .iter()
        .map(|path| manifest_request(path))
        .collect();
    let first = plan.pending_requests().expect("initial manifest requests");
    assert_eq!(first, expected);
    assert_eq!(plan.pending_requests().unwrap(), first);
    assert_eq!(plan.requests(), first);

    // A path Rust never requested is a typed hard failure, never staged.
    let unexpected = AssetRelPath::parse("gear/sorceress.json").unwrap();
    match plan.stage_file(&unexpected, b"{}").unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::UnexpectedSource { path }) => {
            assert_eq!(path, unexpected);
        }
        other => panic!("expected UnexpectedSource, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), first);
    assert_eq!(plan.staged_total_bytes(), 0);

    // Wrong bytes/magic/HTML for a hashed manifest fail typed and atomically.
    match plan
        .stage_file(&first[0].path, b"<!doctype html>")
        .unwrap_err()
    {
        ClassicSceneError::Asset(ClassicAssetError::HashMismatch { path, .. }) => {
            assert_eq!(path, first[0].path);
        }
        other => panic!("expected HashMismatch, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), first);
    assert_eq!(plan.staged_total_bytes(), 0);
    assert!(!plan.is_sealed());

    // Correct bytes stage once; a duplicate is a typed hard failure.
    plan.stage_file(&first[0].path, b"{}").unwrap();
    match plan.stage_file(&first[0].path, b"{}").unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::DuplicateSource { path }) => {
            assert_eq!(path, first[0].path);
        }
        other => panic!("expected DuplicateSource, got {other:?}"),
    }
    let remaining = plan.pending_requests().unwrap();
    assert_eq!(remaining.len(), 3);
    assert!(
        remaining
            .iter()
            .all(|request| request.path != first[0].path)
    );

    // finish before every request is staged refuses typed and stays resumable.
    match plan.finish().unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::MissingRequiredContent { path }) => {
            assert_eq!(path, remaining[0].path);
        }
        other => panic!("expected pending-file MissingRequiredContent, got {other:?}"),
    }
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), 2);
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
    assert_eq!(plan.pending_requests().unwrap(), remaining);

    // With every hash-correct manifest staged, strict parsing runs in Rust and
    // rejects malformed content typed without sealing.
    for request in &remaining {
        plan.stage_file(&request.path, b"{}").unwrap();
    }
    let error = plan.pending_requests().unwrap_err();
    assert!(matches!(
        error,
        ClassicSceneError::Asset(ClassicAssetError::GearMetadata(_))
    ));
    let message = error.to_string();
    assert!(!message.contains("/Users/"));
    assert!(!message.contains("/tmp/"));
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
    assert_eq!(plan.staged_total_bytes(), 8);
}

#[test]
fn explicit_limits_apply_to_plan_staging() {
    let prov = valid_shape_provenance();
    let limits = MemoryPackLimits {
        max_file_bytes: 1,
        max_total_bytes: 1024,
    };
    let mut plan = ClassicBrowserPackPlan::from_provenance_bytes_with_limits(&prov, limits)
        .expect("explicit limits apply");
    assert_eq!(plan.limits(), limits);
    let pending = plan.pending_requests().unwrap();
    match plan.stage_file(&pending[0].path, b"{}").unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::LimitExceeded {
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
    assert_eq!(plan.staged_total_bytes(), 0);
    assert_eq!(plan.pending_requests().unwrap(), pending);
    assert!(!plan.is_sealed());
}

#[test]
fn missing_manifest_digest_is_typed_at_construction() {
    let prov = provenance_bytes(
        &[
            ("gear.json", b"{}"),
            ("monsters.json", b"{}"),
            ("tiles.json", b"{}"),
        ],
        &[("gear", 1)],
    );
    match ClassicBrowserPackPlan::from_provenance_bytes(&prov) {
        Err(ClassicSceneError::Asset(ClassicAssetError::MissingHash { path })) => {
            assert_eq!(path.as_str(), "timings.json");
        }
        Ok(_) => panic!("expected typed MissingHash for timings.json, got Ok(plan)"),
        Err(other) => panic!("expected typed MissingHash for timings.json, got {other:?}"),
    }
}

#[test]
fn malformed_manifest_shapes_fail_typed_without_sealing() {
    let contents: [&[u8]; 8] = [
        b"",
        b"not json",
        b"[]",
        b"{}",
        br#"{"gear.json": null}"#,
        br#"{"a":1,"a":2}"#,
        b"{\"unexpected\": true}",
        b"\xff\xfe\x00",
    ];
    for bytes in contents {
        let prov = provenance_bytes(
            &[
                ("gear.json", bytes),
                ("monsters.json", b"{}"),
                ("tiles.json", b"{}"),
                ("timings.json", b"{}"),
            ],
            &[("gear", 1)],
        );
        let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&prov)
            .expect("hash-valid malformed content still initializes");
        for request in plan.pending_requests().unwrap() {
            let payload = if request.path.as_str() == "gear.json" {
                bytes
            } else {
                b"{}".as_slice()
            };
            plan.stage_file(&request.path, payload).unwrap();
        }
        let error = plan.pending_requests().unwrap_err();
        assert!(
            matches!(error, ClassicSceneError::Asset(_)),
            "expected typed asset failure for {bytes:?}, got {error:?}"
        );
        assert!(!plan.is_sealed());
    }
}

#[test]
fn provenance_shape_probing_is_total_and_typed() {
    let valid = valid_shape_provenance();
    let shapes: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"{}".to_vec(),
        b"not json".to_vec(),
        br#"{"probe":"not a classic probe","build_pin":{"build":"x"},"run_status":{"exitCode":0,"error":null},"checks":{},"parts":[]}"#.to_vec(),
        br#"{"probe":"classic","build_pin":{"build":"x"},"run_status":{"exitCode":1,"error":null},"checks":{"all_selected_manifests_present_and_valid_json":true,"all_selected_pinned_manifest_names_match":true},"parts":[]}"#.to_vec(),
    ];
    for shape in shapes {
        assert!(
            matches!(
                ClassicBrowserPackPlan::from_provenance_bytes(&shape),
                Err(ClassicSceneError::Asset(
                    ClassicAssetError::UnverifiedPack { .. }
                ))
            ),
            "expected typed UnverifiedPack for {:?}",
            String::from_utf8_lossy(&shape)
        );
    }
    // Deterministic pseudo-random shape probing: mutations may happen to stay
    // valid, but construction must always be total and typed, never panic.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut mutated = valid.clone();
        let index = (state as usize) % mutated.len();
        mutated[index] = (state >> 32) as u8;
        match ClassicBrowserPackPlan::from_provenance_bytes(&mutated) {
            Ok(mut plan) => {
                assert_eq!(plan.pending_requests().unwrap().len(), 4);
                assert!(!plan.is_sealed());
            }
            Err(error) => {
                assert!(!error.to_string().is_empty());
            }
        }
    }
}

#[test]
fn explicit_memory_and_native_reader_factory_signatures_compile() {
    use d2s_classic_assets::LocalClassicPack;

    let prov = valid_shape_provenance();
    let memory_owned = MemoryClassicPack::from_provenance_bytes(&prov).unwrap();
    let owned_resolver: ClassicFrameResolver<MemoryClassicPack> =
        ClassicFrameResolver::from_pack(memory_owned);
    let _: &MemoryClassicPack = owned_resolver.pack();
    let _: fn(MemoryClassicPack) -> ClassicFrameResolver<MemoryClassicPack> =
        ClassicFrameResolver::<MemoryClassicPack>::from_pack;
    let _: fn(&ClassicFrameResolver<MemoryClassicPack>) -> &MemoryClassicPack =
        ClassicFrameResolver::<MemoryClassicPack>::pack;

    let memory_borrowed = MemoryClassicPack::from_provenance_bytes(&prov).unwrap();
    let borrowed_resolver: ClassicFrameResolver<&MemoryClassicPack> =
        ClassicFrameResolver::from_pack(&memory_borrowed);
    let _: &&MemoryClassicPack = borrowed_resolver.pack();
    let _: Result<PreparedClassicScene, ClassicSceneError> =
        prepare_classic_probe_scene_from_pack::<&MemoryClassicPack>(&memory_borrowed);
    drop(borrowed_resolver);
    let _: Result<PreparedClassicScene, ClassicSceneError> =
        prepare_classic_probe_scene_from_pack::<MemoryClassicPack>(memory_borrowed);

    let _: fn(LocalClassicPack) -> Result<PreparedClassicScene, ClassicSceneError> =
        prepare_classic_probe_scene_from_pack::<LocalClassicPack>;
    let _: fn(LocalClassicPack) -> ClassicFrameResolver = ClassicFrameResolver::from_pack;
    let _: fn(&ClassicFrameResolver) -> &LocalClassicPack = ClassicFrameResolver::pack;
}

#[test]
fn reset_is_atomic_rejects_mismatched_or_invalid_provenance_and_clears_state() {
    let prov = valid_shape_provenance();
    let limits = MemoryPackLimits {
        max_file_bytes: 64,
        max_total_bytes: 128,
    };
    let mut plan =
        ClassicBrowserPackPlan::from_provenance_bytes_with_limits(&prov, limits).unwrap();
    let initial = plan.pending_requests().unwrap();
    plan.stage_file(&initial[0].path, b"{}").unwrap();
    let after_one = plan.pending_requests().unwrap();
    assert_eq!(after_one.len(), 3);
    assert_eq!(plan.staged_total_bytes(), 2);
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);

    // Different build identity is rejected and leaves the active plan intact.
    let different = provenance_bytes_with_build(
        &[
            ("gear.json", b"{}"),
            ("monsters.json", b"{}"),
            ("tiles.json", b"{}"),
            ("timings.json", b"{}"),
        ],
        &[("gear", 7), ("sprites/monsters", 1), ("tiles", 1)],
        "different-build",
    );
    match plan.reset(&different).unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::UnverifiedPack { reason }) => {
            assert!(reason.contains("provenance"));
        }
        other => panic!("expected provenance mismatch rejection, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), after_one);
    assert_eq!(plan.staged_total_bytes(), 2);

    // Different manifest content/digests under the same build identity are
    // also rejected as a pack switch attempt and leave the plan untouched.
    let changed_content = provenance_bytes(
        &[
            ("gear.json", br#"{"changed":true}"#),
            ("monsters.json", b"{}"),
            ("tiles.json", b"{}"),
            ("timings.json", b"{}"),
        ],
        &[("gear", 7), ("sprites/monsters", 1), ("tiles", 1)],
    );
    match plan.reset(&changed_content).unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::UnverifiedPack { reason }) => {
            assert!(reason.contains("provenance"));
        }
        other => panic!("expected content mismatch rejection, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), after_one);
    assert_eq!(plan.staged_total_bytes(), 2);

    // Malformed and incomplete provenance errors are atomic too.
    match plan.reset(b"not json").unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::UnverifiedPack { .. }) => {}
        other => panic!("expected invalid provenance rejection, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), after_one);
    assert_eq!(plan.staged_total_bytes(), 2);

    let missing_hash = provenance_bytes(
        &[
            ("gear.json", b"{}"),
            ("monsters.json", b"{}"),
            ("tiles.json", b"{}"),
        ],
        &[("gear", 1)],
    );
    match plan.reset(&missing_hash).unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::MissingHash { path }) => {
            assert_eq!(path.as_str(), "timings.json");
        }
        other => panic!("expected MissingHash rejection, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), after_one);
    assert_eq!(plan.staged_total_bytes(), 2);

    // Same provenance: full state reset, existing limits retained, idempotent.
    plan.reset(&prov).expect("valid reset");
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), 0);
    assert_eq!(plan.limits(), limits);
    assert_eq!(plan.pending_requests().unwrap(), initial);
    assert_eq!(plan.requests(), initial);

    // Digests from the original provenance still guard staged bytes.
    match plan
        .stage_file(&initial[0].path, b"<html>wrong manifest</html>")
        .unwrap_err()
    {
        ClassicSceneError::Asset(ClassicAssetError::HashMismatch { path, .. }) => {
            assert_eq!(path, initial[0].path);
        }
        other => panic!("expected HashMismatch after reset, got {other:?}"),
    }
    assert_eq!(plan.pending_requests().unwrap(), initial);
    assert_eq!(plan.staged_total_bytes(), 0);

    // Previously retained media path cannot be staged before rediscovery.
    let retained_rel = AssetRelPath::parse("tiles/blood-moor.png").unwrap();
    match plan.stage_file(&retained_rel, b"x").unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::UnexpectedSource { path }) => {
            assert_eq!(path, retained_rel);
        }
        other => panic!("expected UnexpectedSource after reset, got {other:?}"),
    }
    plan.reset(&prov).expect("idempotent reset");
    assert_eq!(plan.pending_requests().unwrap(), initial);
    assert_eq!(plan.staged_total_bytes(), 0);
    assert_eq!(plan.limits(), limits);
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
fn real_browser_pack_plan_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!("skipped real_browser_pack_plan_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let local = d2s_classic_assets::LocalClassicPack::open(&root, &provenance_path)
        .expect("open validated native pack");
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&provenance_bytes)
        .expect("initialize browser plan from provenance");
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
    assert_eq!(plan.limits(), MemoryPackLimits::default());

    let mut manifests: Vec<AssetRelPath> = Vec::new();
    let mut retained: Vec<AssetRelPath> = Vec::new();
    let mut batches: Vec<Vec<AssetRelPath>> = Vec::new();
    let mut supplied_bytes_total = 0u64;

    loop {
        let pending = plan.pending_requests().expect("derive next requests");
        if pending.is_empty() {
            break;
        }
        // Idempotent while a phase has pending requests.
        assert_eq!(plan.pending_requests().unwrap(), pending);
        batches.push(pending.iter().map(|request| request.path.clone()).collect());

        if batches.len() == 1 {
            // Phase 1: the four hashed top-level manifests, sorted by path.
            assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
            assert_eq!(pending.len(), 4);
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

            // Failure paths on the real plan preserve the pending state.
            let unexpected = AssetRelPath::parse("gear/sorceress.json").unwrap();
            match plan.stage_file(&unexpected, b"x").unwrap_err() {
                ClassicSceneError::Asset(ClassicAssetError::UnexpectedSource { path }) => {
                    assert_eq!(path, unexpected);
                }
                other => panic!("expected UnexpectedSource, got {other:?}"),
            }
            match plan
                .stage_file(&pending[0].path, b"<html>not a manifest</html>")
                .unwrap_err()
            {
                ClassicSceneError::Asset(ClassicAssetError::HashMismatch { path, .. }) => {
                    assert_eq!(path, pending[0].path);
                }
                other => panic!("expected HashMismatch, got {other:?}"),
            }
            match plan.finish().unwrap_err() {
                ClassicSceneError::Asset(ClassicAssetError::MissingRequiredContent { path }) => {
                    assert_eq!(path, pending[0].path);
                }
                other => panic!("expected pending MissingRequiredContent, got {other:?}"),
            }
            assert!(!plan.is_sealed());
            assert_eq!(plan.staged_total_bytes(), 0);
            assert_eq!(plan.pending_requests().unwrap(), pending);
        }
        if batches.len() == 2 {
            assert_eq!(plan.phase(), ClassicBrowserPackPhase::RootRetained);
            assert_eq!(pending.len(), 3);
        }
        if batches.len() == 3 {
            assert_eq!(plan.phase(), ClassicBrowserPackPhase::LeafRetained);
            assert_eq!(pending.len(), 9);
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
            supplied_bytes_total += bytes.len() as u64;
            if request.kind == PackRequestKind::Manifest {
                manifests.push(request.path.clone());
                if manifests.len() == 1 {
                    match plan.stage_file(&request.path, &bytes).unwrap_err() {
                        ClassicSceneError::Asset(ClassicAssetError::DuplicateSource { path }) => {
                            assert_eq!(path, request.path);
                        }
                        other => panic!("expected DuplicateSource, got {other:?}"),
                    }
                }
            } else {
                retained.push(request.path.clone());
            }
        }
    }

    assert_eq!(batches.len(), 3);
    assert_eq!(manifests.len(), 4);
    assert_eq!(retained.len(), 12);
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), supplied_bytes_total);
    assert!(plan.staged_total_bytes() <= d2s_classic_assets::DEFAULT_MEMORY_MAX_TOTAL_BYTES);
    assert!(!plan.is_sealed());
    assert!(plan.pending_requests().unwrap().is_empty());

    // Retained set: two retained manifests, one fallen page, one tile atlas and
    // the eight Rust-derived gear `.bin` sheets (no other tree enumeration).
    let retained_strs: Vec<&str> = retained.iter().map(|path| path.as_str()).collect();
    assert!(retained_strs.contains(&"gear/sorceress.json"));
    assert!(retained_strs.contains(&"sprites/monsters/fallen1.json"));
    assert!(retained_strs.contains(&"sprites/monsters/fallen1-NU.png"));
    assert!(retained_strs.contains(&"tiles/blood-moor.png"));
    let gear_bins: Vec<&str> = retained_strs
        .iter()
        .copied()
        .filter(|path| path.starts_with("sprites/gear/sorceress/") && path.ends_with(".bin"))
        .collect();
    assert_eq!(gear_bins.len(), 8);
    let mut unique = retained_strs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 12);

    let scene = plan.finish().expect("seal and build browser probe scene");
    assert!(plan.is_sealed());
    assert_eq!(scene.report.image_count, 3);
    assert_eq!(scene.images.len(), 3);
    assert_eq!(scene.report.atlas_count, 2);
    assert_eq!(scene.atlases.len(), 2);
    assert_eq!(scene.report.sprite_count, 291);
    assert_eq!(scene.sprites.len(), 291);
    assert_eq!(scene.report.floor.cell_count, 289);
    assert_eq!(scene.report.floor.grid_radius, 8);
    assert_eq!(
        scene
            .sprites
            .iter()
            .filter(|sprite| matches!(sprite.role, ClassicSpriteRole::FloorTile { .. }))
            .count(),
        289
    );
    assert_eq!(
        scene
            .sprites
            .iter()
            .filter(|sprite| matches!(sprite.role, ClassicSpriteRole::Actor(_)))
            .count(),
        2
    );
    assert!(
        scene
            .sprites
            .iter()
            .filter(|sprite| matches!(sprite.role, ClassicSpriteRole::FloorTile { .. }))
            .all(|sprite| sprite.z == FLOOR_Z)
    );
    assert_eq!(scene.report.sorceress.sha256, EXPECTED_SORCERESS_SHA);
    assert_eq!(
        (scene.report.sorceress.width, scene.report.sorceress.height),
        (54, 72)
    );
    assert_eq!(scene.report.sorceress.bounds_xy, Some((-40, -68)));
    assert_eq!(scene.report.sorceress.opaque_pixels, Some(1_132));
    assert_eq!(
        (scene.report.fallen1.width, scene.report.fallen1.height),
        (34, 55)
    );
    assert_eq!(
        scene
            .report
            .fallen1
            .source_rect
            .map(|rect| (rect.x, rect.y, rect.width, rect.height)),
        Some((81, 534, 34, 55))
    );
    assert_eq!(scene.report.fallen1.frame_box, Some((54, 62, 27, 57)));
    assert!(
        scene
            .images
            .iter()
            .any(|image| matches!(image.key, ClassicImageKey::ActorImage { .. }))
    );

    // Identical to the native pack path and from_pack factory.
    let native_pack =
        prepare_classic_probe_scene_from_pack(local.clone()).expect("native from_pack scene");
    let native_path =
        prepare_classic_probe_scene(&root, &provenance_path).expect("native open scene");
    assert_eq!(scene, native_pack);
    assert_eq!(scene, native_path);

    // Generic resolver over an owned/borrowed sealed MemoryClassicPack too.
    let mut memory = MemoryClassicPack::from_provenance_bytes(&provenance_bytes)
        .expect("construct second memory pack");
    for request in plan.requests() {
        match request.kind {
            PackRequestKind::Manifest => memory.require_manifest(&request.path).unwrap(),
            PackRequestKind::Retained => memory.require_retained_file(&request.path).unwrap(),
        }
    }
    for request in memory.pending_requests() {
        let bytes = match request.kind {
            PackRequestKind::Manifest => local
                .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
                .unwrap(),
            PackRequestKind::Retained => local
                .read_retained_file(&request.path, SLICE_MAX_FILE_BYTES)
                .unwrap(),
        };
        memory.stage_file(&request.path, &bytes).unwrap();
    }
    assert!(memory.pending_requests().is_empty());
    memory.seal().expect("seal manual memory pack");
    let generic_scene = prepare_classic_probe_scene_from_pack(&memory)
        .expect("generic resolver over &MemoryClassicPack");
    assert_eq!(generic_scene, scene);
    let mut resolver = ClassicFrameResolver::from_pack(&memory);
    let sorceress = resolver
        .resolve_frame(
            CLASSIC_PROBE_VISUAL_SORCERESS,
            0,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )
        .expect("generic memory resolver frame");
    assert_eq!(
        to_hex(&sha256_bytes(match &sorceress.surface {
            d2s_bevy::classic::ClassicResolvedSurface::TightImage { rgba8, .. } => rgba8,
            _ => panic!("sorceress frame must be a tight gear image"),
        })),
        EXPECTED_SORCERESS_SHA
    );
    let fallen = resolver
        .resolve_frame(
            CLASSIC_PROBE_VISUAL_FALLEN1,
            0,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )
        .expect("generic memory resolver fallen frame");
    assert_eq!((fallen.width, fallen.height), (34, 55));
    assert_eq!(resolver.build_probe_scene().unwrap(), scene);

    // Post-seal supply of already-staged or new paths is a typed
    // SourceAfterSeal failure with no root filesystem fields; the good scene
    // state stays intact and finish remains idempotent.
    let staged_path = AssetRelPath::parse("tiles/blood-moor.png").unwrap();
    let error = plan.stage_file(&staged_path, b"x").unwrap_err();
    let message = error.to_string();
    let root_text = root.to_string_lossy().into_owned();
    assert!(!message.contains(&root_text));
    match error {
        ClassicSceneError::Asset(ClassicAssetError::SourceAfterSeal { path }) => {
            assert_eq!(path, staged_path);
        }
        other => panic!("expected SourceAfterSeal, got {other:?}"),
    }
    let new_path = AssetRelPath::parse("tiles/newly-needed.png").unwrap();
    let error = plan.stage_file(&new_path, b"x").unwrap_err();
    assert!(!error.to_string().contains(&root_text));
    match error {
        ClassicSceneError::Asset(ClassicAssetError::SourceAfterSeal { path }) => {
            assert_eq!(path, new_path);
        }
        other => panic!("expected SourceAfterSeal for new path, got {other:?}"),
    }
    assert!(plan.is_sealed());
    assert!(plan.pending_requests().unwrap().is_empty());
    let again = plan.finish().expect("finish after failed post-seal supply");
    assert_eq!(again, scene);

    // Report concise evidence without printing asset bytes.
    let summary = ClassicSceneSummary::from(&scene);
    eprintln!(
        "browser pack plan verified: manifests={} retained={} requests={} staged_bytes={} images={} atlases={} sprites={} floor={} sorceress_sha={} fallen={}x{}",
        manifests.len(),
        retained.len(),
        plan.requests().len(),
        supplied_bytes_total,
        summary.image_count,
        summary.atlas_count,
        summary.sprite_count,
        summary.floor_sprites,
        EXPECTED_SORCERESS_SHA,
        scene.report.fallen1.width,
        scene.report.fallen1.height,
    );
}

struct ClassicSceneSummary {
    image_count: usize,
    atlas_count: usize,
    sprite_count: usize,
    floor_sprites: usize,
}

impl From<&PreparedClassicScene> for ClassicSceneSummary {
    fn from(scene: &PreparedClassicScene) -> Self {
        Self {
            image_count: scene.images.len(),
            atlas_count: scene.atlases.len(),
            sprite_count: scene.sprites.len(),
            floor_sprites: scene
                .sprites
                .iter()
                .filter(|sprite| matches!(sprite.role, ClassicSpriteRole::FloorTile { .. }))
                .count(),
        }
    }
}

fn local_request_bytes(
    local: &d2s_classic_assets::LocalClassicPack,
    request: &PackRequest,
) -> Vec<u8> {
    match request.kind {
        PackRequestKind::Manifest => local
            .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
            .expect("read actual manifest bytes"),
        PackRequestKind::Retained => local
            .read_retained_file(&request.path, SLICE_MAX_FILE_BYTES)
            .expect("read actual retained bytes"),
    }
}

fn supply_actual_plan_bytes<F>(
    plan: &mut ClassicBrowserPackPlan,
    local: &d2s_classic_assets::LocalClassicPack,
    mut substitute: F,
) -> (Vec<AssetRelPath>, u64)
where
    F: FnMut(&AssetRelPath) -> Option<Vec<u8>>,
{
    let mut retained = Vec::new();
    let mut total = 0u64;
    loop {
        let pending = plan.pending_requests().expect("derive next requests");
        if pending.is_empty() {
            break;
        }
        for request in pending {
            let bytes = match substitute(&request.path) {
                Some(bytes) => bytes,
                None => local_request_bytes(local, &request),
            };
            plan.stage_file(&request.path, &bytes)
                .expect("stage source bytes");
            total += bytes.len() as u64;
            if request.kind == PackRequestKind::Retained {
                retained.push(request.path);
            }
        }
    }
    (retained, total)
}

fn assert_initial_manifest_state(plan: &mut ClassicBrowserPackPlan, initial: &[PackRequest]) {
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::TopLevelManifests);
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), 0);
    assert_eq!(plan.requests(), initial);
    assert_eq!(plan.pending_requests().unwrap(), initial);
    assert_eq!(initial.len(), 4);
    assert!(
        initial
            .iter()
            .all(|request| request.kind == PackRequestKind::Manifest)
    );
}

fn verify_reset_and_valid_refetch(
    plan: &mut ClassicBrowserPackPlan,
    local: &d2s_classic_assets::LocalClassicPack,
    provenance_bytes: &[u8],
    initial: &[PackRequest],
    root: &std::path::Path,
    provenance_path: &std::path::Path,
    corrupted_path: &AssetRelPath,
) -> PreparedClassicScene {
    // Explicit full reset clears staged bytes/metadata and returns to the
    // initial four manifest requests; retained-only paths cannot be staged yet.
    plan.reset(provenance_bytes)
        .expect("reset with identical provenance");
    assert_initial_manifest_state(plan, initial);
    plan.reset(provenance_bytes).expect("idempotent reset");
    assert_initial_manifest_state(plan, initial);

    let old_bytes = local
        .read_retained_file(corrupted_path, SLICE_MAX_FILE_BYTES)
        .expect("read correct source bytes");
    match plan.stage_file(corrupted_path, &old_bytes).unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::UnexpectedSource { path }) => {
            assert_eq!(&path, corrupted_path);
        }
        other => panic!("expected UnexpectedSource after reset, got {other:?}"),
    }
    assert_initial_manifest_state(plan, initial);

    // Normal full fetch 4 -> 3 -> 9 then finish yields the same native scene.
    let (retained, valid_total) = supply_actual_plan_bytes(plan, local, |_| None);
    assert_eq!(retained.len(), 12);
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), valid_total);
    assert!(!plan.is_sealed());
    let all_requests = plan.requests();
    assert_eq!(all_requests.len(), 16);
    let expected_total: u64 = all_requests
        .iter()
        .map(|request| local_request_bytes(local, request).len() as u64)
        .sum();
    assert_eq!(valid_total, expected_total);

    let scene = plan.finish().expect("seal and build from valid bytes");
    assert!(plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), expected_total);
    let native = prepare_classic_probe_scene(root, provenance_path).expect("native scene");
    assert_eq!(scene, native);
    assert_eq!(scene.report.sorceress.sha256, EXPECTED_SORCERESS_SHA);
    assert_eq!(
        (scene.report.sorceress.width, scene.report.sorceress.height),
        (54, 72)
    );
    assert_eq!(scene.report.image_count, 3);
    assert_eq!(scene.report.atlas_count, 2);
    assert_eq!(scene.report.sprite_count, 291);
    assert_eq!(scene.report.floor.cell_count, 289);

    // Repeated successful finish is idempotent and returns the same scene.
    assert_eq!(plan.finish().expect("repeat finish"), scene);

    // Reset from the sealed state also discards everything and refetches cleanly.
    plan.reset(provenance_bytes)
        .expect("reset after successful seal");
    assert_initial_manifest_state(plan, initial);
    let (retained, refetched_total) = supply_actual_plan_bytes(plan, local, |_| None);
    assert_eq!(retained.len(), 12);
    assert_eq!(refetched_total, expected_total);
    assert_eq!(plan.finish().expect("refetch finish"), scene);
    assert!(plan.is_sealed());
    scene
}

#[test]
fn real_corrupted_tile_page_finish_fails_before_seal_and_reset_recovers_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!(
            "skipped real_corrupted_tile_page_finish_fails_before_seal_and_reset_recovers_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let local = d2s_classic_assets::LocalClassicPack::open(&root, &provenance_path)
        .expect("open validated native pack");
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&provenance_bytes)
        .expect("initialize browser plan from provenance");
    let initial = plan.pending_requests().unwrap();
    assert_eq!(initial.len(), 4);

    let tile_rel = AssetRelPath::parse("tiles/blood-moor.png").unwrap();
    let mut corrupted_seen = false;
    let (retained, total) = supply_actual_plan_bytes(&mut plan, &local, |path| {
        if path == &tile_rel {
            corrupted_seen = true;
            Some(b"not a PNG".to_vec())
        } else {
            None
        }
    });
    assert!(corrupted_seen);
    assert_eq!(retained.len(), 12);
    assert!(plan.pending_requests().unwrap().is_empty());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), total);
    assert_eq!(plan.requests().len(), 16);

    // finish validates the build before sealing: the corrupt retained PNG
    // surfaces as the original typed decode error, no scene/pixels, unsealed.
    let first_error = plan.finish().unwrap_err();
    assert!(
        matches!(
            first_error,
            ClassicSceneError::Asset(ClassicAssetError::PngDecode { .. })
        ),
        "expected typed PNG decode error, got {first_error:?}"
    );
    let first_message = first_error.to_string();
    assert!(!first_message.contains("/Users/"));
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), total);
    assert!(plan.pending_requests().unwrap().is_empty());

    // Direct corrected file resupply at the failed plan remains DuplicateSource
    // and never mutates immutable staged bytes.
    let correct_tile = local
        .read_retained_file(&tile_rel, SLICE_MAX_FILE_BYTES)
        .expect("read correct tile bytes");
    match plan.stage_file(&tile_rel, &correct_tile).unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::DuplicateSource { path }) => {
            assert_eq!(path, tile_rel);
        }
        other => panic!("expected DuplicateSource, got {other:?}"),
    }
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), total);

    // Repeated finish is the same typed failure with unchanged state.
    let second_error = plan.finish().unwrap_err();
    assert_eq!(second_error.to_string(), first_message);
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), total);

    let scene = verify_reset_and_valid_refetch(
        &mut plan,
        &local,
        &provenance_bytes,
        &initial,
        &root,
        &provenance_path,
        &tile_rel,
    );
    eprintln!(
        "corrupted tile PNG verified: total={} unsealed_after_failure=true duplicate_rejected=true reset_initial_requests=4 refetch=16 golden_sha={}",
        total, scene.report.sorceress.sha256
    );
}

#[test]
fn real_corrupted_gear_bin_finish_fails_before_seal_and_reset_recovers_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!(
            "skipped real_corrupted_gear_bin_finish_fails_before_seal_and_reset_recovers_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let local = d2s_classic_assets::LocalClassicPack::open(&root, &provenance_path)
        .expect("open validated native pack");
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&provenance_bytes)
        .expect("initialize browser plan from provenance");
    let initial = plan.pending_requests().unwrap();
    assert_eq!(initial.len(), 4);

    let mut bin_path: Option<AssetRelPath> = None;
    let (retained, total) = supply_actual_plan_bytes(&mut plan, &local, |path| {
        if bin_path.is_none()
            && path.as_str().starts_with("sprites/gear/sorceress/")
            && path.as_str().ends_with(".bin")
        {
            bin_path = Some(path.clone());
            Some(b"not a zlib gear bin".to_vec())
        } else {
            None
        }
    });
    let bin_path = bin_path.expect("derived sorceress gear bin request");
    assert_eq!(retained.len(), 12);
    assert!(retained.contains(&bin_path));
    assert!(plan.pending_requests().unwrap().is_empty());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert!(!plan.is_sealed());
    assert_eq!(plan.staged_total_bytes(), total);
    assert_eq!(plan.requests().len(), 16);

    let first_error = plan.finish().unwrap_err();
    assert!(
        matches!(
            first_error,
            ClassicSceneError::Asset(ClassicAssetError::GearBin(_))
        ),
        "expected typed gear bin decode error, got {first_error:?}"
    );
    let first_message = first_error.to_string();
    assert!(!first_message.contains("/Users/"));
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), total);
    assert!(plan.pending_requests().unwrap().is_empty());

    let correct_bin = local
        .read_retained_file(&bin_path, SLICE_MAX_FILE_BYTES)
        .expect("read correct gear bin bytes");
    match plan.stage_file(&bin_path, &correct_bin).unwrap_err() {
        ClassicSceneError::Asset(ClassicAssetError::DuplicateSource { path }) => {
            assert_eq!(path, bin_path);
        }
        other => panic!("expected DuplicateSource, got {other:?}"),
    }
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), total);

    let second_error = plan.finish().unwrap_err();
    assert_eq!(second_error.to_string(), first_message);
    assert!(!plan.is_sealed());
    assert_eq!(plan.phase(), ClassicBrowserPackPhase::Ready);
    assert_eq!(plan.staged_total_bytes(), total);

    let scene = verify_reset_and_valid_refetch(
        &mut plan,
        &local,
        &provenance_bytes,
        &initial,
        &root,
        &provenance_path,
        &bin_path,
    );
    eprintln!(
        "corrupted gear bin verified: path={} total={} unsealed_after_failure=true duplicate_rejected=true reset_initial_requests=4 refetch=16 golden_sha={}",
        bin_path, total, scene.report.sorceress.sha256
    );
}
