//! Opt-in real-media validation. No real media is committed or embedded.
//!
//! Set `D2S_CLASSIC_ASSETS_ROOT` to a local classic snapshot directory (the
//! directory containing `monsters.json`). Provenance defaults to
//! `<root>/../provenance.json` or `<root>/provenance.json`, or override with
//! `D2S_CLASSIC_ASSETS_PROVENANCE`. Without the environment variable this test
//! does nothing and passes.

use std::path::PathBuf;

use d2s_classic_assets::{LocalClassicPack, PngDecodeLimits, validate_slice};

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
    assert!(report.verified_manifests.len() >= 3);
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
        d2s_classic_assets::PngInputEncoding::Indexed8 { has_trns: true }
    );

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
}
