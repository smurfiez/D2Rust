//! Bounded synthetic tests for the pure memory pack staging/sealing contract,
//! plus an opt-in real-media comparison against `LocalClassicPack`.
//!
//! No real media is embedded or committed. The real-media test does nothing
//! unless `D2S_CLASSIC_ASSETS_ROOT` is set (and provenance from
//! `D2S_CLASSIC_ASSETS_PROVENANCE` or the existing sibling/root defaults).

use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, ClassicPackReader, FrameBox, FrameEvents, GearBinError,
    GearBinLimits, GearClassManifest, GearClassProfile, GearComposeLimits, GearCompositionPass,
    GearEquipment, GearMetadata, GearMetadataError, GridSheet, MemoryClassicPack, MemoryPackLimits,
    PackRequest, PackRequestKind, PackedFrame, PackedSheet, PixelSize, PngDecodeLimits,
    PngInputEncoding, SLICE_MAX_FILE_BYTES, URect, compose_resolved_gear_frame,
    decode_grid_sheet_page, decode_packed_page, decode_png_rgba8, gear_bin_asset_path,
    load_gear_bin_sheet, load_resolved_gear_sheets_with_stats, read_png_dimensions,
    resolve_idle_gear_animation, sha256_bytes, to_hex,
};

fn fixture_provenance(manifests: &[(&str, &[u8])], media: &[&str]) -> Vec<u8> {
    let manifest_entries: Vec<_> = manifests
        .iter()
        .map(|(path, bytes)| {
            serde_json::json!({
                "path": path,
                "bytes": bytes.len() as u64,
                "sha256": to_hex(&sha256_bytes(bytes)),
            })
        })
        .collect();
    let media_entries: Vec<_> = media
        .iter()
        .map(|path| {
            serde_json::json!({
                "path": path,
                "files": 1,
                "tree_sha256": "00".repeat(32),
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "probe": "Matching player-owned CLASSIC-install bounded reference snapshot",
        "build_pin": {"build": "20261224.1"},
        "run_status": {"exitCode": 0, "error": null},
        "checks": {
            "all_selected_manifests_present_and_valid_json": true,
            "all_selected_pinned_manifest_names_match": true
        },
        "parts": [{
            "part": "Fixture",
            "manifests": manifest_entries,
            "media": media_entries
        }]
    }))
    .unwrap()
}

fn rel(path: &str) -> AssetRelPath {
    AssetRelPath::parse(path).unwrap()
}

fn manifest_request(path: &str) -> PackRequest {
    PackRequest {
        kind: PackRequestKind::Manifest,
        path: rel(path),
    }
}

fn retained_request(path: &str) -> PackRequest {
    PackRequest {
        kind: PackRequestKind::Retained,
        path: rel(path),
    }
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn minimal_compressed_bin() -> Vec<u8> {
    // Header matching the evidenced v1 layout: directions, frames per
    // direction (u16 LE), layout version 1, one 1x1 page, eight 13-byte
    // records and one palette-index payload byte.
    let mut out = vec![8u8, 1, 0, 1, 1, 0, 1, 0];
    for _ in 0..8 {
        out.push(0); // page 0
        out.extend_from_slice(&0u16.to_le_bytes()); // x
        out.extend_from_slice(&0u16.to_le_bytes()); // y
        out.extend_from_slice(&1u16.to_le_bytes()); // width
        out.extend_from_slice(&1u16.to_le_bytes()); // height
        out.extend_from_slice(&0i16.to_le_bytes()); // offset x
        out.extend_from_slice(&0i16.to_le_bytes()); // offset y
    }
    out.push(5);
    zlib(&out)
}

fn encode_rgba(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
    }
    out
}

#[test]
fn provenance_parsing_retains_no_absolute_host_paths() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_provenance(
        &[("gear.json", b"{}")],
        &["sprites/gear"],
    ))
    .unwrap();
    value["scope"] = serde_json::json!("/Users/private/example-import");
    value["output_dir"] = serde_json::json!("/Users/private/example-import/snapshot");
    value["source_install"] = serde_json::json!({"path": "/Users/private/install"});
    let bytes = serde_json::to_vec(&value).unwrap();
    let pack = MemoryClassicPack::from_provenance_bytes(&bytes).unwrap();
    let provenance_debug = format!("{:?}", pack.provenance());
    assert!(!provenance_debug.contains("/Users/private"));
    assert!(!provenance_debug.contains("example-import"));
    assert!(
        pack.provenance()
            .media_roots()
            .iter()
            .all(|root| !root.as_str().starts_with('/'))
    );
    assert!(pack.provenance().manifest_digest(&rel("gear.json")).is_ok());
}

#[test]
fn pending_requests_are_stable_manifests_first_and_derived_from_typed_paths() {
    let units = b"{\"fallen\":{}}";
    let gear = b"{}";
    let bin = minimal_compressed_bin();
    let png = encode_rgba(2, 2, &[1u8, 2, 3, 255].repeat(4));
    let provenance = fixture_provenance(
        &[("units.json", units), ("gear.json", gear)],
        &["sprites/gear", "sprites/units"],
    );
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    assert_eq!(pack.limits(), MemoryPackLimits::default());
    assert_eq!(pack.limits().max_file_bytes, SLICE_MAX_FILE_BYTES);
    assert_eq!(pack.limits().max_total_bytes, 16 * 1024 * 1024);
    assert!(!pack.is_sealed());
    assert!(pack.pending_requests().is_empty());

    // Require in deliberately mixed order; requests are still stably sorted.
    pack.require_retained_file(&rel("sprites/units/fallen-WL.png"))
        .unwrap();
    pack.require_manifest(&rel("units.json")).unwrap();
    pack.require_retained_file(&rel("sprites/gear/sorceress/ACTUAL.bin"))
        .unwrap();
    pack.require_manifest(&rel("gear.json")).unwrap();
    // Re-requiring the same path is idempotent.
    pack.require_manifest(&rel("gear.json")).unwrap();
    pack.require_retained_file(&rel("sprites/units/fallen-WL.png"))
        .unwrap();

    let expected = vec![
        manifest_request("gear.json"),
        manifest_request("units.json"),
        retained_request("sprites/gear/sorceress/ACTUAL.bin"),
        retained_request("sprites/units/fallen-WL.png"),
    ];
    assert_eq!(pack.pending_requests(), expected);
    assert_eq!(pack.pending_requests(), expected);
    assert_eq!(pack.requests(), expected);
    for request in &expected {
        assert_eq!(
            match request.kind {
                PackRequestKind::Manifest => "manifest",
                PackRequestKind::Retained => "retained",
            },
            request.kind.as_str()
        );
        assert_eq!(request.kind.to_string(), request.kind.as_str());
    }

    // Stage manifest bytes first; pending shrinks without reordering.
    pack.stage_file(&rel("gear.json"), gear).unwrap();
    assert_eq!(
        pack.pending_requests(),
        vec![
            manifest_request("units.json"),
            retained_request("sprites/gear/sorceress/ACTUAL.bin"),
            retained_request("sprites/units/fallen-WL.png"),
        ]
    );
    assert_eq!(pack.pending_requests()[0], manifest_request("units.json"));

    // Reads may verify staged manifests before seal so Rust can derive the
    // next retained requests; the digest shape matches provenance.
    let gear_bytes = pack
        .read_verified_manifest(&rel("gear.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(gear_bytes, gear);
    let digest = pack
        .provenance()
        .manifest_digest(&rel("gear.json"))
        .unwrap();
    assert_eq!(digest.bytes, gear.len() as u64);
    assert_eq!(digest.sha256, sha256_bytes(gear));
    assert_eq!(digest.sha256_hex(), to_hex(&sha256_bytes(gear)));
    assert_eq!(digest.sha256_hex().len(), 64);

    pack.stage_file(&rel("units.json"), units).unwrap();
    pack.stage_file(&rel("sprites/gear/sorceress/ACTUAL.bin"), &bin)
        .unwrap();
    pack.stage_file(&rel("sprites/units/fallen-WL.png"), &png)
        .unwrap();
    assert!(pack.pending_requests().is_empty());
    assert_eq!(pack.requests(), expected);
    pack.seal().unwrap();
    assert!(pack.is_sealed());

    // Typed reader trait object works too.
    let reader: &dyn ClassicPackReader = &pack;
    assert_eq!(reader.provenance(), pack.provenance());
    assert_eq!(
        reader
            .read_verified_manifest(&rel("units.json"), SLICE_MAX_FILE_BYTES)
            .unwrap(),
        units
    );
    assert_eq!(
        reader
            .read_retained_file(&rel("sprites/units/fallen-WL.png"), SLICE_MAX_FILE_BYTES)
            .unwrap(),
        png
    );
}

#[test]
fn missing_declared_manifest_rejects_before_seal_without_any_fallback() {
    let body = b"{\"ok\":true}";
    let provenance = fixture_provenance(&[("gear.json", body)], &["sprites/gear"]);
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    pack.require_manifest(&rel("gear.json")).unwrap();
    pack.require_retained_file(&rel("sprites/gear/only.bin"))
        .unwrap();

    let missing_manifest = pack
        .read_verified_manifest(&rel("gear.json"), SLICE_MAX_FILE_BYTES)
        .unwrap_err();
    assert!(matches!(
        missing_manifest,
        ClassicAssetError::MissingRequiredContent { path } if path.as_str() == "gear.json"
    ));
    let missing_retained = pack
        .read_retained_file(&rel("sprites/gear/only.bin"), SLICE_MAX_FILE_BYTES)
        .unwrap_err();
    assert!(matches!(
        missing_retained,
        ClassicAssetError::MissingRequiredContent { path } if path.as_str() == "sprites/gear/only.bin"
    ));

    // Seal rejects missing requested manifests before any parser/host can
    // receive an unresolved or substituted source.
    let seal_error = pack.seal().unwrap_err();
    assert!(matches!(
        seal_error,
        ClassicAssetError::MissingRequiredContent { path } if path.as_str() == "gear.json"
    ));
    assert!(!pack.is_sealed());

    // The failure is resumable: supply the missing bytes and retry.
    pack.stage_file(&rel("gear.json"), body).unwrap();
    let seal_error = pack.seal().unwrap_err();
    assert!(matches!(
        seal_error,
        ClassicAssetError::MissingRequiredContent { path } if path.as_str() == "sprites/gear/only.bin"
    ));
    assert!(!pack.is_sealed());
    pack.stage_file(&rel("sprites/gear/only.bin"), b"bin")
        .unwrap();
    pack.seal().unwrap();
    assert!(pack.is_sealed());
}

#[test]
fn manifest_hash_length_and_bad_source_flavors_are_typed() {
    let good = b"{\"valid\":1}";
    let provenance = fixture_provenance(&[("gear.json", good)], &["sprites/gear"]);
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    pack.require_manifest(&rel("gear.json")).unwrap();

    // Same-length different bytes, short bytes, and extra bytes all fail
    // visibly and atomically as HashMismatch.
    let cases: &[&[u8]] = &[b"{\"valid\":2}", b"{\"val", b"{\"valid\":1}extra"];
    for bad in cases {
        let error = pack
            .stage_file(&rel("gear.json"), bad)
            .expect_err("manifest mismatch must fail");
        assert!(
            matches!(error, ClassicAssetError::HashMismatch { ref path, .. } if path.as_str() == "gear.json"),
            "unexpected error: {error:?}"
        );
        assert!(!pack.is_staged(&rel("gear.json")));
        assert_eq!(pack.staged_total_bytes(), 0);
        assert_eq!(pack.pending_requests(), vec![manifest_request("gear.json")]);
    }
    pack.stage_file(&rel("gear.json"), good).unwrap();
    pack.seal().unwrap();

    // Non-UTF provenance/JSON bytes are rejected by the exact provenance
    // validator, not treated as an empty document.
    assert!(matches!(
        MemoryClassicPack::from_provenance_bytes(&[0xff, 0xfe, 0x00]),
        Err(ClassicAssetError::UnverifiedPack { .. })
    ));

    // HTML bytes served under a manifest path are never fed to a parser as a
    // fallback: when the provenance hash matches them, strict typed metadata
    // parsing rejects them explicitly.
    let html = b"<!doctype html><html><body>not a manifest</body></html>";
    let html_provenance = fixture_provenance(&[("gear.json", html)], &["sprites/gear"]);
    let mut html_pack = MemoryClassicPack::from_provenance_bytes(&html_provenance).unwrap();
    html_pack.require_manifest(&rel("gear.json")).unwrap();
    html_pack.stage_file(&rel("gear.json"), html).unwrap();
    html_pack.seal().unwrap();
    let html_bytes = html_pack
        .read_verified_manifest(&rel("gear.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(html_bytes, html);
    let parse_error = GearMetadata::from_json_bytes(&html_bytes).unwrap_err();
    assert!(matches!(
        parse_error,
        GearMetadataError::Json { .. } | GearMetadataError::Schema { .. }
    ));

    // Non-UTF manifest bytes with a valid matching digest stage as exact bytes
    // and still fail strict JSON parsing with a typed error.
    let non_utf = [0xffu8, 0xfe, 0xfd];
    let non_utf_provenance = fixture_provenance(&[("gear.json", &non_utf[..])], &["sprites/gear"]);
    let mut non_utf_pack = MemoryClassicPack::from_provenance_bytes(&non_utf_provenance).unwrap();
    non_utf_pack.require_manifest(&rel("gear.json")).unwrap();
    non_utf_pack
        .stage_file(&rel("gear.json"), &non_utf)
        .unwrap();
    non_utf_pack.seal().unwrap();
    let bytes = non_utf_pack
        .read_verified_manifest(&rel("gear.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(bytes, non_utf);
    assert!(matches!(
        GearMetadata::from_json_bytes(&bytes),
        Err(GearMetadataError::Json { .. })
    ));
}

#[test]
fn retained_membership_duplicates_unexpected_and_path_guards_are_typed() {
    let manifest = b"{}";
    let provenance = fixture_provenance(&[("gear.json", manifest)], &["sprites/gear"]);
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();

    // Existing AssetRelPath guards reject non-root-relative/traversal/percent
    // forms before any request or stage API can be called.
    for bad in [
        "/absolute",
        "../parent",
        "sprites/../escape",
        "sprites/./file",
        "sprites//file",
        "sprites/%2e%2e/file",
        "sprites/file#frag",
        "C:/sprites/file",
        "http://example.invalid/file",
        "sprites\\file",
        "sprites/file\u{0}.png",
        "sprites/file?x",
        "sprites/file.",
    ] {
        assert!(
            AssetRelPath::parse(bad).is_err(),
            "{bad:?} must be rejected by the path guard"
        );
    }

    // Retained membership is component-wise, never a textual prefix match.
    for lookalike in [
        "sprites/gear-extra/file.bin",
        "sprites/gearish/file.bin",
        "sprites/gear2/file.bin",
    ] {
        assert!(matches!(
            pack.require_retained_file(&rel(lookalike)),
            Err(ClassicAssetError::MissingRetained { .. })
        ));
    }
    // A declared top-level manifest path is not automatically retained.
    assert!(matches!(
        pack.require_retained_file(&rel("gear.json")),
        Err(ClassicAssetError::MissingRetained { .. })
    ));
    // Requiring an un-hashed manifest path is a typed MissingHash.
    assert!(matches!(
        pack.require_manifest(&rel("units.json")),
        Err(ClassicAssetError::MissingHash { .. })
    ));

    // Unexpected supply (valid retained path but not requested) fails without
    // storing bytes.
    let unexpected_error = pack
        .stage_file(&rel("sprites/gear/unrequested.bin"), b"x")
        .unwrap_err();
    assert!(matches!(
        unexpected_error,
        ClassicAssetError::UnexpectedSource { ref path } if path.as_str() == "sprites/gear/unrequested.bin"
    ));
    assert_eq!(pack.staged_total_bytes(), 0);

    pack.require_manifest(&rel("gear.json")).unwrap();
    pack.require_retained_file(&rel("sprites/gear/only.bin"))
        .unwrap();
    pack.stage_file(&rel("gear.json"), manifest).unwrap();
    pack.stage_file(&rel("sprites/gear/only.bin"), b"first")
        .unwrap();

    // One-shot supply: duplicate fails even with identical bytes and never
    // overwrites the stored bytes.
    let duplicate = pack
        .stage_file(&rel("sprites/gear/only.bin"), b"first")
        .unwrap_err();
    assert!(matches!(
        duplicate,
        ClassicAssetError::DuplicateSource { ref path } if path.as_str() == "sprites/gear/only.bin"
    ));
    let duplicate_manifest = pack.stage_file(&rel("gear.json"), manifest).unwrap_err();
    assert!(matches!(
        duplicate_manifest,
        ClassicAssetError::DuplicateSource { .. }
    ));
    pack.seal().unwrap();
    assert_eq!(
        pack.read_retained_file(&rel("sprites/gear/only.bin"), 1024)
            .unwrap(),
        b"first"
    );
}

#[test]
fn per_file_and_total_budgets_are_configurable_and_typed() {
    let manifest = b"abcd";
    let provenance = fixture_provenance(&[("gear.json", manifest)], &["sprites/gear"]);

    // Per-file cap is enforced atomically and leaves no partial state.
    let mut per_file = MemoryClassicPack::from_provenance_bytes_with_limits(
        &provenance,
        MemoryPackLimits {
            max_file_bytes: 8,
            max_total_bytes: 64,
        },
    )
    .unwrap();
    per_file.require_manifest(&rel("gear.json")).unwrap();
    per_file
        .require_retained_file(&rel("sprites/gear/big.bin"))
        .unwrap();
    let oversized = per_file
        .stage_file(&rel("sprites/gear/big.bin"), &[0u8; 9])
        .unwrap_err();
    assert!(matches!(
        oversized,
        ClassicAssetError::LimitExceeded {
            limit: 8,
            actual: 9,
            ..
        }
    ));
    assert!(!per_file.is_staged(&rel("sprites/gear/big.bin")));
    assert_eq!(per_file.staged_total_bytes(), 0);

    // Manifest declared longer than the per-file cap also fails through the
    // same typed cap (the cap precedes digest verification).
    let mut tiny = MemoryClassicPack::from_provenance_bytes_with_limits(
        &provenance,
        MemoryPackLimits {
            max_file_bytes: 2,
            max_total_bytes: 64,
        },
    )
    .unwrap();
    tiny.require_manifest(&rel("gear.json")).unwrap();
    assert!(matches!(
        tiny.stage_file(&rel("gear.json"), manifest),
        Err(ClassicAssetError::LimitExceeded {
            limit: 2,
            actual: 4,
            ..
        })
    ));

    // Total cap is enforced across files; failed supplies do not consume it.
    let mut total = MemoryClassicPack::from_provenance_bytes_with_limits(
        &provenance,
        MemoryPackLimits {
            max_file_bytes: 16,
            max_total_bytes: 10,
        },
    )
    .unwrap();
    total.require_manifest(&rel("gear.json")).unwrap();
    total
        .require_retained_file(&rel("sprites/gear/a.bin"))
        .unwrap();
    total
        .require_retained_file(&rel("sprites/gear/b.bin"))
        .unwrap();
    total.stage_file(&rel("gear.json"), manifest).unwrap();
    assert_eq!(total.staged_total_bytes(), 4);
    let total_error = total
        .stage_file(&rel("sprites/gear/a.bin"), &[0u8; 7])
        .unwrap_err();
    assert!(matches!(
        total_error,
        ClassicAssetError::LimitExceeded {
            limit: 10,
            actual: 11,
            ..
        }
    ));
    assert_eq!(total.staged_total_bytes(), 4);
    assert!(!total.is_staged(&rel("sprites/gear/a.bin")));
    total
        .stage_file(&rel("sprites/gear/a.bin"), &[0u8; 6])
        .unwrap();
    assert_eq!(total.staged_total_bytes(), 10);
    // Exactly at the total cap is allowed; one more byte is not.
    assert!(matches!(
        total.stage_file(&rel("sprites/gear/b.bin"), b"x"),
        Err(ClassicAssetError::LimitExceeded { .. })
    ));
}

#[test]
fn read_max_bounds_missing_paths_and_manifest_digested_retained_files() {
    let hashed_file = b"hashed-retained";
    let plain_file = b"plain-retained";
    let provenance = fixture_provenance(
        &[
            ("gear.json", b"{}"),
            ("sprites/gear/hashed.bin", hashed_file),
        ],
        &["sprites/gear"],
    );
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    pack.require_manifest(&rel("gear.json")).unwrap();
    pack.require_retained_file(&rel("sprites/gear/hashed.bin"))
        .unwrap();
    pack.require_retained_file(&rel("sprites/gear/plain.bin"))
        .unwrap();

    // Wrong expected max bytes fail with typed LimitExceeded.
    pack.stage_file(&rel("gear.json"), b"{}").unwrap();
    assert!(matches!(
        pack.read_verified_manifest(&rel("gear.json"), 1),
        Err(ClassicAssetError::LimitExceeded {
            limit: 1,
            actual: 2,
            ..
        })
    ));
    // A declared-but-unstaged manifest fails with MissingRequiredContent
    // before its bytes can reach any parser.
    assert!(matches!(
        pack.read_verified_manifest(&rel("sprites/gear/hashed.bin"), 1024),
        Err(ClassicAssetError::MissingRequiredContent { .. })
    ));

    // A retained path that is also provenance-hashed is verified on stage and
    // every read, but its retained file flavor stays retained and rooted.
    assert!(matches!(
        pack.stage_file(&rel("sprites/gear/hashed.bin"), b"wrong-hash"),
        Err(ClassicAssetError::HashMismatch { .. })
    ));
    pack.stage_file(&rel("sprites/gear/hashed.bin"), hashed_file)
        .unwrap();
    pack.stage_file(&rel("sprites/gear/plain.bin"), plain_file)
        .unwrap();
    pack.seal().unwrap();

    assert_eq!(
        pack.read_verified_manifest(&rel("gear.json"), 2).unwrap(),
        b"{}"
    );
    assert!(matches!(
        pack.read_retained_file(&rel("sprites/gear/plain.bin"), 5),
        Err(ClassicAssetError::LimitExceeded {
            limit: 5,
            actual: 14,
            ..
        })
    ));
    assert_eq!(
        pack.read_retained_file(&rel("sprites/gear/plain.bin"), plain_file.len() as u64)
            .unwrap(),
        plain_file
    );
    assert_eq!(
        pack.read_retained_file(&rel("sprites/gear/hashed.bin"), SLICE_MAX_FILE_BYTES)
            .unwrap(),
        hashed_file
    );
    assert_eq!(
        pack.read_verified_manifest(&rel("sprites/gear/hashed.bin"), SLICE_MAX_FILE_BYTES)
            .unwrap(),
        hashed_file
    );

    // Undeclared manifests are MissingHash; unretained paths are
    // MissingRetained; declared-but-unstaged paths are MissingRequiredContent.
    assert!(matches!(
        pack.read_verified_manifest(&rel("units.json"), SLICE_MAX_FILE_BYTES),
        Err(ClassicAssetError::MissingHash { .. })
    ));
    assert!(matches!(
        pack.read_retained_file(&rel("sounds/title.wav"), SLICE_MAX_FILE_BYTES),
        Err(ClassicAssetError::MissingRetained { .. })
    ));
    assert!(matches!(
        pack.read_retained_file(&rel("sprites/gear/missing.bin"), SLICE_MAX_FILE_BYTES),
        Err(ClassicAssetError::MissingRequiredContent { .. })
    ));
}

#[test]
fn provenance_conflicting_duplicate_manifest_hash_is_rejected() {
    let value = serde_json::json!({
        "probe": "Matching player-owned CLASSIC-install bounded reference snapshot",
        "build_pin": {"build": "20261224.1"},
        "run_status": {"exitCode": 0, "error": null},
        "checks": {
            "all_selected_manifests_present_and_valid_json": true,
            "all_selected_pinned_manifest_names_match": true
        },
        "parts": [{
            "part": "Fixture",
            "manifests": [
                {"path": "gear.json", "bytes": 2, "sha256": "00".repeat(32)},
                {"path": "gear.json", "bytes": 2, "sha256": "11".repeat(32)}
            ],
            "media": [{"path": "sprites/gear", "files": 1, "tree_sha256": "00".repeat(32)}]
        }]
    });
    let bytes = serde_json::to_vec(&value).unwrap();
    assert!(matches!(
        MemoryClassicPack::from_provenance_bytes(&bytes),
        Err(ClassicAssetError::UnverifiedPack { .. })
    ));
    // Manifest paths are deduplicated into one staged slot; supplying the
    // same content twice is still rejected as DuplicateSource, never treated
    // as two positional files.
    let good = b"{}";
    let provenance = fixture_provenance(&[("gear.json", good)], &["sprites/gear"]);
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    pack.require_manifest(&rel("gear.json")).unwrap();
    pack.stage_file(&rel("gear.json"), good).unwrap();
    assert!(matches!(
        pack.stage_file(&rel("gear.json"), good),
        Err(ClassicAssetError::DuplicateSource { .. })
    ));
    pack.seal().unwrap();
    assert_eq!(
        pack.read_verified_manifest(&rel("gear.json"), 1024)
            .unwrap(),
        good
    );
}

#[test]
fn seal_is_atomic_resumable_idempotent_and_frozen() {
    let first = b"{\"a\":1}";
    let second = b"{\"b\":2}";
    let retained = b"retained-bytes";
    let provenance = fixture_provenance(
        &[("first.json", first), ("second.json", second)],
        &["sprites/gear"],
    );
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    pack.require_manifest(&rel("first.json")).unwrap();
    pack.require_manifest(&rel("second.json")).unwrap();
    pack.require_retained_file(&rel("sprites/gear/item.bin"))
        .unwrap();
    pack.stage_file(&rel("first.json"), first).unwrap();
    pack.stage_file(&rel("sprites/gear/item.bin"), retained)
        .unwrap();

    // Failed seal leaves the pack unchanged and resumable.
    let error = pack.seal().unwrap_err();
    assert!(matches!(
        error,
        ClassicAssetError::MissingRequiredContent { path } if path.as_str() == "second.json"
    ));
    assert!(!pack.is_sealed());
    assert_eq!(
        pack.staged_total_bytes(),
        (first.len() + retained.len()) as u64
    );
    pack.stage_file(&rel("second.json"), second).unwrap();
    pack.seal().unwrap();
    assert!(pack.is_sealed());
    let first_before = pack
        .read_verified_manifest(&rel("first.json"), 1024)
        .unwrap();
    let second_before = pack
        .read_verified_manifest(&rel("second.json"), 1024)
        .unwrap();
    let retained_before = pack
        .read_retained_file(&rel("sprites/gear/item.bin"), 1024)
        .unwrap();

    // Idempotent retry and frozen bytes: repeated seal and reads are stable,
    // and post-seal writes/requests fail with typed SourceAfterSeal.
    pack.seal().unwrap();
    let first_again = pack
        .read_verified_manifest(&rel("first.json"), 1024)
        .unwrap();
    let second_again = pack
        .read_verified_manifest(&rel("second.json"), 1024)
        .unwrap();
    let retained_again = pack
        .read_retained_file(&rel("sprites/gear/item.bin"), 1024)
        .unwrap();
    assert_eq!(first_again, first_before);
    assert_eq!(second_again, second_before);
    assert_eq!(retained_again, retained_before);

    match pack.stage_file(&rel("first.json"), b"different") {
        Err(ClassicAssetError::SourceAfterSeal { path }) => {
            assert_eq!(path.as_str(), "first.json");
        }
        other => panic!("expected SourceAfterSeal, got {other:?}"),
    }
    match pack.stage_file(&rel("sprites/gear/new.bin"), b"new") {
        Err(ClassicAssetError::SourceAfterSeal { path }) => {
            assert_eq!(path.as_str(), "sprites/gear/new.bin");
        }
        other => panic!("expected SourceAfterSeal, got {other:?}"),
    }
    assert!(matches!(
        pack.require_retained_file(&rel("sprites/gear/new.bin")),
        Err(ClassicAssetError::SourceAfterSeal { .. })
    ));
    assert_eq!(
        pack.read_verified_manifest(&rel("first.json"), 1024)
            .unwrap(),
        first_before
    );
    assert_eq!(
        pack.read_retained_file(&rel("sprites/gear/item.bin"), 1024)
            .unwrap(),
        retained_before
    );
    assert_eq!(pack.requests().len(), 3);
    assert!(pack.pending_requests().is_empty());
}

#[test]
fn memory_pack_loads_gear_alias_values_and_strict_png_helpers() {
    let bin = minimal_compressed_bin();
    let png = encode_rgba(4, 3, &[7u8, 8, 9, 255].repeat(4 * 3));
    let provenance = fixture_provenance(
        &[("gear.json", b"{}")],
        &["sprites/gear", "sprites/classes"],
    );
    let mut pack = MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
    pack.require_manifest(&rel("gear.json")).unwrap();
    pack.require_retained_file(&rel("sprites/gear/sorceress/ACTUAL.bin"))
        .unwrap();
    pack.require_retained_file(&rel("sprites/classes/sheet.png"))
        .unwrap();
    pack.stage_file(&rel("gear.json"), b"{}").unwrap();
    pack.stage_file(&rel("sprites/gear/sorceress/ACTUAL.bin"), &bin)
        .unwrap();
    pack.stage_file(&rel("sprites/classes/sheet.png"), &png)
        .unwrap();
    pack.seal().unwrap();

    // The resolved sheet map value (`ACTUAL`) is what the loader reads; the
    // alias key itself has no path and is missing, never guessed.
    let sheet = load_gear_bin_sheet(&pack, "sorceress", "ACTUAL", GearBinLimits::default())
        .expect("staged gear bin loads through memory reader");
    assert_eq!(sheet.directions, 8);
    let reader: &dyn ClassicPackReader = &pack;
    assert_eq!(
        load_gear_bin_sheet(reader, "sorceress", "ACTUAL", GearBinLimits::default()).unwrap(),
        sheet
    );
    assert!(matches!(
        load_gear_bin_sheet(&pack, "sorceress", "ALIAS-KEY", GearBinLimits::default()),
        Err(ClassicAssetError::MissingRequiredContent { .. })
    ));
    assert!(matches!(
        gear_bin_asset_path("sorceress", "../ACTUAL"),
        Err(ClassicAssetError::UnsupportedGearBin { .. })
    ));

    // Trailing bytes in a staged retained bin (no provenance hash for it) are
    // not silently dropped: the strict zlib parser returns a typed error.
    let mut trailing = bin.clone();
    trailing.extend_from_slice(b"junk");
    let trailing_provenance = fixture_provenance(&[("gear.json", b"{}")], &["sprites/gear"]);
    let mut trailing_pack = MemoryClassicPack::from_provenance_bytes(&trailing_provenance).unwrap();
    trailing_pack.require_manifest(&rel("gear.json")).unwrap();
    trailing_pack
        .require_retained_file(&rel("sprites/gear/sorceress/ACTUAL.bin"))
        .unwrap();
    trailing_pack.stage_file(&rel("gear.json"), b"{}").unwrap();
    trailing_pack
        .stage_file(&rel("sprites/gear/sorceress/ACTUAL.bin"), &trailing)
        .unwrap();
    trailing_pack.seal().unwrap();
    assert!(matches!(
        load_gear_bin_sheet(
            &trailing_pack,
            "sorceress",
            "ACTUAL",
            GearBinLimits::default()
        ),
        Err(ClassicAssetError::GearBin(
            GearBinError::TrailingCompressedBytes { .. }
        ))
    ));

    // The bounded PNG helpers work unchanged over the memory reader trait.
    let grid_sheet = GridSheet::new(
        rel("sprites/classes/sheet.png"),
        1,
        1,
        FrameBox::new(4, 3, 0, 0).unwrap(),
        Some(25.0),
        FrameEvents::default(),
        None,
    )
    .unwrap();
    let decoded =
        decode_grid_sheet_page(&pack, &grid_sheet, 4096, PngDecodeLimits::default()).unwrap();
    assert_eq!(decoded.image.size(), PixelSize::new(4, 3));
    assert_eq!(decoded.encoding, PngInputEncoding::Rgba8);
    assert_eq!(decoded.image.pixel(0, 0), Some([7, 8, 9, 255]));

    let packed_sheet = PackedSheet::new(
        vec![rel("sprites/classes/sheet.png")],
        1,
        1,
        FrameBox::new(4, 3, 0, 0).unwrap(),
        vec![PackedFrame::Drawable {
            page: 0,
            source: URect::new(0, 0, 4, 3),
            trim_offset: (0, 0),
        }],
        Some(25.0),
        FrameEvents::default(),
    )
    .unwrap();
    let packed = decode_packed_page(
        &pack,
        &packed_sheet,
        0,
        Some(PixelSize::new(4, 3)),
        4096,
        PngDecodeLimits::default(),
    )
    .unwrap();
    assert_eq!(packed.image.pixels(), decoded.image.pixels());
    assert_eq!(
        read_png_dimensions(&png, PngDecodeLimits::default().max_internal_bytes).unwrap(),
        PixelSize::new(4, 3)
    );
}

#[test]
fn real_memory_pack_opt_in() {
    let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
        eprintln!("skipped real_memory_pack_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let root = PathBuf::from(root);
    let provenance_path = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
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
    let local = d2s_classic_assets::LocalClassicPack::open(&root, &provenance_path)
        .expect("open validated local pack");
    let provenance_bytes = std::fs::read(&provenance_path).expect("read provenance bytes");
    let mut memory =
        MemoryClassicPack::from_provenance_bytes(&provenance_bytes).expect("construct memory pack");
    assert_eq!(memory.provenance(), local.provenance());

    // The bounded scene's four provenance-hashed top-level manifests.
    let manifest_paths = ["gear.json", "monsters.json", "tiles.json", "timings.json"];
    for path in manifest_paths {
        memory.require_manifest(&rel(path)).unwrap();
    }
    let initial_requests = memory.pending_requests();
    assert_eq!(
        initial_requests,
        vec![
            manifest_request("gear.json"),
            manifest_request("monsters.json"),
            manifest_request("tiles.json"),
            manifest_request("timings.json"),
        ]
    );
    assert_eq!(memory.pending_requests(), initial_requests);

    let mut compared_files: Vec<(AssetRelPath, Vec<u8>)> = Vec::new();
    for request in manifest_paths.map(manifest_request) {
        let local_bytes = local
            .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
            .expect("local verified manifest");
        let digest = memory
            .provenance()
            .manifest_digest(&request.path)
            .expect("provenance digest");
        assert_eq!(digest.bytes, local_bytes.len() as u64);
        assert_eq!(digest.sha256, sha256_bytes(&local_bytes));
        assert_eq!(digest.sha256_hex().len(), 64);
        memory
            .stage_file(&request.path, &local_bytes)
            .expect("stage verified manifest");
        let memory_bytes = memory
            .read_verified_manifest(&request.path, SLICE_MAX_FILE_BYTES)
            .expect("memory verified manifest");
        assert_eq!(memory_bytes, local_bytes);
        compared_files.push((request.path.clone(), memory_bytes));
    }

    // Parse verified manifests through the memory reader only (no fs reader).
    let gear_bytes = memory
        .read_verified_manifest(&rel("gear.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();
    let metadata = GearMetadata::from_json_bytes(&gear_bytes).expect("parse gear.json");
    let monsters_bytes = memory
        .read_verified_manifest(&rel("monsters.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();
    let _monster_totals =
        d2s_classic_assets::MonsterByteTotals::from_json_bytes(&monsters_bytes).expect("monsters");
    let timings_bytes = memory
        .read_verified_manifest(&rel("timings.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();
    let _timings =
        d2s_classic_assets::TimingsDocument::from_json_bytes(&timings_bytes).expect("timings");
    let tiles_bytes = memory
        .read_verified_manifest(&rel("tiles.json"), SLICE_MAX_FILE_BYTES)
        .unwrap();

    // Derive the retained class manifest path from Rust, stage/read it.
    let sorceress_rel = rel("gear/sorceress.json");
    memory.require_retained_file(&sorceress_rel).unwrap();
    let sorceress_local = local
        .read_retained_file(&sorceress_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    memory.stage_file(&sorceress_rel, &sorceress_local).unwrap();
    let sorceress_memory = memory
        .read_retained_file(&sorceress_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(sorceress_memory, sorceress_local);
    compared_files.push((sorceress_rel.clone(), sorceress_memory));
    let manifest =
        GearClassManifest::from_json_bytes(&sorceress_local).expect("parse gear/sorceress.json");

    // Resolve the golden empty Sorceress loadout and derive the actual eight
    // bin paths through Rust `gear_bin_asset_path` (not browser path strings).
    let profile = GearClassProfile::sorceress_evidenced();
    let resolved =
        resolve_idle_gear_animation(&metadata, &manifest, &profile, &GearEquipment::new())
            .expect("resolve Sorceress STF-NU");
    let mut gear_paths = Vec::new();
    for layer in resolved.layers() {
        let Some(stem) = layer.sheet_stem() else {
            continue;
        };
        let path = gear_bin_asset_path(profile.class_id(), stem)
            .expect("validated gear bin path from Rust");
        memory.require_retained_file(&path).unwrap();
        gear_paths.push(path);
    }
    assert_eq!(gear_paths.len(), 8);
    for path in &gear_paths {
        let local_bytes = local
            .read_retained_file(path, SLICE_MAX_FILE_BYTES)
            .unwrap();
        memory.stage_file(path, &local_bytes).unwrap();
        let memory_bytes = memory
            .read_retained_file(path, SLICE_MAX_FILE_BYTES)
            .unwrap();
        assert_eq!(memory_bytes, local_bytes);
        compared_files.push((path.clone(), memory_bytes));
    }

    // Derive Fallen1 NU page path from the retained monster look manifest.
    let fallen_rel = rel("sprites/monsters/fallen1.json");
    memory.require_retained_file(&fallen_rel).unwrap();
    let fallen_local = local
        .read_retained_file(&fallen_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    memory.stage_file(&fallen_rel, &fallen_local).unwrap();
    let fallen_memory = memory
        .read_retained_file(&fallen_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(fallen_memory, fallen_local);
    compared_files.push((fallen_rel.clone(), fallen_memory));
    let fallen_value: serde_json::Value =
        serde_json::from_slice(&fallen_local).expect("parse fallen1 manifest");
    let fallen_nu = PackedSheet::from_manifest_value(&fallen_value["NU"])
        .expect("parse fallen1 NU packed sheet");
    let mut fallen_pages = Vec::new();
    for page in fallen_nu.pages() {
        memory.require_retained_file(page).unwrap();
        let page_local = local
            .read_retained_file(page, SLICE_MAX_FILE_BYTES)
            .unwrap();
        memory.stage_file(page, &page_local).unwrap();
        let page_memory = memory
            .read_retained_file(page, SLICE_MAX_FILE_BYTES)
            .unwrap();
        assert_eq!(page_memory, page_local);
        compared_files.push((page.clone(), page_memory));
        fallen_pages.push(page.clone());
    }

    // Derive the Blood Moor atlas path from tiles.json parsed via memory.
    let terrain = d2s_classic_assets::TerrainManifest::from_json_bytes(&tiles_bytes)
        .expect("parse tiles.json via memory");
    let area = terrain.require_area("blood-moor").expect("blood-moor area");
    let atlas_rel = area.file.clone();
    memory.require_retained_file(&atlas_rel).unwrap();
    let atlas_local = local
        .read_retained_file(&atlas_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    memory.stage_file(&atlas_rel, &atlas_local).unwrap();
    let atlas_memory = memory
        .read_retained_file(&atlas_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(atlas_memory, atlas_local);
    compared_files.push((atlas_rel.clone(), atlas_memory));

    // Pending list is now empty (all requests are staged) and retains are
    // sorted by path; seal commits the exact staged set.
    assert!(memory.pending_requests().is_empty());
    let mut expected_retained: Vec<_> = compared_files[4..]
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    expected_retained.sort();
    let retained_requests: Vec<_> = memory
        .requests()
        .into_iter()
        .filter(|request| request.kind == PackRequestKind::Retained)
        .map(|request| request.path)
        .collect();
    assert_eq!(retained_requests, expected_retained);
    assert_eq!(compared_files.len(), 4 + 12);
    memory.seal().expect("seal complete bounded scene");
    assert!(memory.is_sealed());

    // Compare every staged source byte with the native pack read.
    for (path, memory_bytes) in &compared_files {
        let local_bytes = if path.as_str().ends_with(".json")
            && memory.provenance().manifest_digest(path).is_ok()
        {
            local
                .read_verified_manifest(path, SLICE_MAX_FILE_BYTES)
                .unwrap()
        } else {
            local
                .read_retained_file(path, SLICE_MAX_FILE_BYTES)
                .unwrap()
        };
        assert_eq!(memory_bytes, &local_bytes, "source bytes for {path}");
        if let Ok(digest) = memory.provenance().manifest_digest(path) {
            assert_eq!(digest.sha256, sha256_bytes(memory_bytes));
            assert_eq!(digest.bytes, memory_bytes.len() as u64);
        }
    }

    // Bounded decoded PNG helpers over both packs match byte-for-byte.
    let fallen_png = memory
        .read_retained_file(&fallen_pages[0], SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(
        decode_png_rgba8(&fallen_png, PngDecodeLimits::default())
            .unwrap()
            .image
            .pixels(),
        decode_png_rgba8(
            &local
                .read_retained_file(&fallen_pages[0], SLICE_MAX_FILE_BYTES)
                .unwrap(),
            PngDecodeLimits::default()
        )
        .unwrap()
        .image
        .pixels()
    );
    let atlas_png = memory
        .read_retained_file(&atlas_rel, SLICE_MAX_FILE_BYTES)
        .unwrap();
    assert_eq!(
        decode_png_rgba8(&atlas_png, PngDecodeLimits::default())
            .unwrap()
            .image
            .size(),
        PixelSize::new(1296, 738)
    );

    // Golden Sorceress composition via local vs sealed memory reader: exact
    // bounds, opaque count, RGBA bytes and SHA-256 must be identical.
    let started_local = Instant::now();
    let local_loaded = load_resolved_gear_sheets_with_stats(
        &local,
        profile.class_id(),
        &resolved,
        GearBinLimits::default(),
    )
    .expect("load local gear sheets");
    let local_load_ms = started_local.elapsed().as_secs_f64() * 1000.0;
    let started_memory = Instant::now();
    let memory_loaded = load_resolved_gear_sheets_with_stats(
        &memory,
        profile.class_id(),
        &resolved,
        GearBinLimits::default(),
    )
    .expect("load memory gear sheets");
    let memory_load_ms = started_memory.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(memory_loaded.len(), local_loaded.len());
    let mut local_compressed = 0usize;
    let mut local_decompressed = 0usize;
    let mut local_payload = 0usize;
    let mut memory_compressed = 0usize;
    let mut memory_decompressed = 0usize;
    let mut memory_payload = 0usize;
    for (local_slot, memory_slot) in local_loaded.iter().zip(&memory_loaded) {
        match (local_slot, memory_slot) {
            (Some(local_sheet), Some(memory_sheet)) => {
                assert_eq!(memory_sheet.path(), local_sheet.path());
                assert_eq!(
                    memory_sheet.compressed_bytes(),
                    local_sheet.compressed_bytes()
                );
                assert_eq!(
                    memory_sheet.decompressed_bytes(),
                    local_sheet.decompressed_bytes()
                );
                assert_eq!(memory_sheet.sheet(), local_sheet.sheet());
                local_compressed += local_sheet.compressed_bytes();
                local_decompressed += local_sheet.decompressed_bytes();
                local_payload += local_sheet.sheet().pixel_payload_len();
                memory_compressed += memory_sheet.compressed_bytes();
                memory_decompressed += memory_sheet.decompressed_bytes();
                memory_payload += memory_sheet.sheet().pixel_payload_len();
            }
            (None, None) => {}
            other => panic!("loaded slot mismatch: {other:?}"),
        }
    }
    assert_eq!(memory_compressed, local_compressed);
    assert_eq!(memory_decompressed, local_decompressed);
    assert_eq!(memory_payload, local_payload);

    let local_sheets: Vec<_> = local_loaded
        .iter()
        .map(|slot| slot.as_ref().map(|loaded| loaded.sheet().clone()))
        .collect();
    let memory_sheets: Vec<_> = memory_loaded
        .iter()
        .map(|slot| slot.as_ref().map(|loaded| loaded.sheet().clone()))
        .collect();
    let local_composed = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &local_sheets,
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .expect("compose local golden frame");
    let memory_composed = compose_resolved_gear_frame(
        &metadata,
        &resolved,
        &memory_sheets,
        4,
        0,
        GearCompositionPass::Normal,
        GearComposeLimits::default(),
    )
    .expect("compose memory golden frame");
    assert_eq!(memory_composed, local_composed);
    let bounds = memory_composed.bounds();
    assert_eq!((bounds.x, bounds.y), (-40, -68));
    assert_eq!((bounds.width, bounds.height), (54, 72));
    assert_eq!(memory_composed.opaque_pixels(), 1_132);
    assert_eq!(memory_composed.image().pixels().len(), 54 * 72 * 4);
    let sha = to_hex(&sha256_bytes(memory_composed.image().pixels()));
    assert_eq!(
        sha,
        "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c"
    );
    eprintln!(
        "memory pack real scene: staged files={} bytes={}; manifests=4 hashed sha checked; retained=12 subset-rooted; gear compressed={} B decompressed={} B payload={} B (local==memory); golden bounds=({},{}) {}x{} opaque={} sha={}; load local {:.2} ms, memory {:.2} ms (single bounded sample, not an FPS claim)",
        compared_files.len(),
        memory.staged_total_bytes(),
        memory_compressed,
        memory_decompressed,
        memory_payload,
        bounds.x,
        bounds.y,
        bounds.width,
        bounds.height,
        memory_composed.opaque_pixels(),
        sha,
        local_load_ms,
        memory_load_ms
    );
}
