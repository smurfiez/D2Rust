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
