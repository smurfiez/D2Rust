//! Opt-in real-media validation. No real media is committed or embedded.
//!
//! Set `D2S_CLASSIC_ASSETS_ROOT` to a local classic snapshot directory (the
//! directory containing `monsters.json`). Provenance defaults to
//! `<root>/../provenance.json` or `<root>/provenance.json`, or override with
//! `D2S_CLASSIC_ASSETS_PROVENANCE`. Without the environment variable this test
//! does nothing and passes.

use std::path::PathBuf;

use d2s_classic_assets::{
    AssetRelPath, LocalClassicPack, PngDecodeLimits, PngInputEncoding, decode_png_rgba8,
    validate_slice,
};

#[test]
fn real_snapshot_opt_in() {
    let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
        eprintln!("skipped real_snapshot_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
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
    let pack = LocalClassicPack::open(&root, &provenance).expect("open local classic pack");
    let report = validate_slice(&pack, PngDecodeLimits::default()).expect("validate slice");
    assert_eq!(report.verified_manifests.len(), 4);
    assert_eq!(report.build, pack.provenance().build());

    // fallen1 early sample: 8 directions, all modes cross-indexed.
    let nu = report
        .looks
        .iter()
        .find(|look| look.mode == "NU")
        .expect("fallen1 NU");
    assert_eq!(nu.token, "fallen1");
    assert_eq!(nu.pages, 1);
    assert_eq!(nu.frames, 8 * 20);
    assert_eq!(nu.declared_bytes, 610 * 645 * 4);
    assert_eq!(
        nu.page_sizes,
        vec![d2s_classic_assets::PixelSize::new(610, 645)]
    );
    let a1 = report
        .looks
        .iter()
        .find(|look| look.mode == "A1")
        .expect("fallen1 A1");
    assert_eq!(a1.frames, 8 * 10);
    assert_eq!(a1.declared_bytes, 459 * 486 * 4);
    let dd = report
        .looks
        .iter()
        .find(|look| look.mode == "DD")
        .expect("fallen1 DD");
    assert_eq!(dd.frames, 8);
    assert_eq!(dd.declared_bytes, 166 * 275 * 4);

    // Sorceress grid slice: 16 directions x 8 frames, 88x91 cells.
    let sorceress = report
        .decoded_pages
        .iter()
        .find(|page| page.path.as_str() == "sprites/classes/sorceress-STF-NU.png")
        .expect("sorceress NU decoded page");
    assert_eq!(
        sorceress.size,
        d2s_classic_assets::PixelSize::new(704, 1456)
    );
    assert_eq!(
        sorceress.encoding,
        PngInputEncoding::Indexed {
            bit_depth: 8,
            has_trns: true
        }
    );

    // Flat missiles manifest (token -> sheet) is parsed boundedly and the
    // firebolt page header is checked without decoding all missile pages.
    assert_eq!(report.flat_sheet_tokens, 306);
    assert_eq!(report.flat_sheets.len(), 1);
    let firebolt = &report.flat_sheets[0];
    assert_eq!(firebolt.token, "firebolt");
    assert_eq!(firebolt.path.as_str(), "sprites/missiles/firebolt.png");
    assert_eq!(
        firebolt.page_size,
        d2s_classic_assets::PixelSize::new(580, 1056)
    );
    assert_eq!(firebolt.directions, 16);
    assert_eq!(firebolt.frames_per_direction, 5);

    // fallen1 NU decoded page should be present and palette-expanded to RGBA8.
    let fallen_nu = report
        .decoded_pages
        .iter()
        .find(|page| page.path.as_str() == "sprites/monsters/fallen1-NU.png")
        .expect("fallen1 NU decoded page");
    assert_eq!(fallen_nu.size, d2s_classic_assets::PixelSize::new(610, 645));
    assert_eq!(fallen_nu.decoded_bytes, 610 * 645 * 4);
    assert_eq!(report.decoded_pages.len(), 4);
    assert!(report.decoded_bytes() < 16 * 1024 * 1024);

    // Local benign sub-byte indexed pages (1/2/4-bit) expand through the same
    // bounded decoder; these are small retained snapshot files.
    let samples = [
        ("sprites/classes/valkyrie-HTH-NU.png", 1u8, (2u32, 2u32)),
        ("sprites/classes/chargeBoltSentry-HTH-DD.png", 2, (152, 64)),
        ("sprites/missiles/blade_shield_missile.png", 4, (100, 11)),
    ];
    for (path, bit_depth, (width, height)) in samples {
        let rel = AssetRelPath::parse(path).unwrap();
        let bytes = pack
            .read_retained_file(&rel, d2s_classic_assets::SLICE_MAX_FILE_BYTES)
            .unwrap();
        let decoded = decode_png_rgba8(&bytes, PngDecodeLimits::default()).unwrap();
        assert_eq!(
            decoded.image.size(),
            d2s_classic_assets::PixelSize::new(width, height)
        );
        assert!(matches!(
            decoded.encoding,
            PngInputEncoding::Indexed { bit_depth: found, .. } if found == bit_depth
        ));
        assert_eq!(decoded.image.pixels().len(), (width * height * 4) as usize);
    }
}
