//! Real-source, memory-only rasterization checks for all ten prepared icons.
//!
//! No source media is embedded or written. Set `D2S_CLASSIC_ASSETS_ROOT` to a
//! validated local snapshot; otherwise these opt-in real-source tests skip in
//! the same manner as the other Classic integration suites.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use d2s_bevy::classic::normal_offer_assets::{
    NormalOfferImagePageId, NormalOfferRgbaDomain, prepare_normal_offer_icon,
};
use d2s_bevy::classic::normal_offer_pixels::{
    NORMAL_OFFER_PIXEL_HEIGHT, NORMAL_OFFER_PIXEL_RGBA_BYTES, NORMAL_OFFER_PIXEL_WIDTH,
    rasterize_normal_offer_icon,
};
use d2s_classic_assets::ui::ClassicUiAssets;
use d2s_classic_assets::ui::normal_card_assets::{
    NormalCardAssets, NormalCardSampling, NormalCardSourceId,
};
use d2s_classic_assets::{LocalClassicPack, RgbaImage};
use d2s_client_api::normal_offer::{NormalOfferCardKey, NormalOfferVisualKey};

struct RealAssets {
    opening: ClassicUiAssets,
    cards: NormalCardAssets,
}

static REAL_ASSETS: OnceLock<Option<RealAssets>> = OnceLock::new();

fn real_assets() -> Option<&'static RealAssets> {
    REAL_ASSETS
        .get_or_init(|| {
            let root = PathBuf::from(std::env::var_os("D2S_CLASSIC_ASSETS_ROOT")?);
            let provenance = match std::env::var_os("D2S_CLASSIC_ASSETS_PROVENANCE") {
                Some(path) => PathBuf::from(path),
                None => {
                    let sibling = root.join("../provenance.json");
                    if sibling.is_file() {
                        sibling
                    } else {
                        root.join("provenance.json")
                    }
                }
            };
            let pack = LocalClassicPack::open(&root, &provenance).expect("open real Classic pack");
            let opening =
                ClassicUiAssets::from_reader_default(&pack).expect("load opening Classic PNGs");
            let cards = NormalCardAssets::from_reader(&opening, &pack)
                .expect("load Normal-card PNGs through the actual resolver");
            Some(RealAssets { opening, cards })
        })
        .as_ref()
}

fn require_assets() -> Option<&'static RealAssets> {
    let assets = real_assets();
    if assets.is_none() {
        eprintln!("skipped real Normal-offer pixel tests: D2S_CLASSIC_ASSETS_ROOT is not set");
    }
    assets
}

fn expected_page(key: NormalOfferVisualKey) -> NormalOfferImagePageId {
    match key {
        NormalOfferVisualKey::FireBolt
        | NormalOfferVisualKey::ChargedBolt
        | NormalOfferVisualKey::IceBolt
        | NormalOfferVisualKey::FrozenArmor
        | NormalOfferVisualKey::Warmth
        | NormalOfferVisualKey::Telekinesis => NormalOfferImagePageId::SharedSorceress,
        NormalOfferVisualKey::SmallCharm => NormalOfferImagePageId::Charm,
        NormalOfferVisualKey::Amulet => NormalOfferImagePageId::Amulet,
        NormalOfferVisualKey::Boots => NormalOfferImagePageId::Boots,
        NormalOfferVisualKey::Ring => NormalOfferImagePageId::Ring,
    }
}

fn assert_source_arc(
    assets: &RealAssets,
    icon: &d2s_bevy::classic::normal_offer_assets::PreparedNormalOfferIcon,
) {
    let expected = expected_page(icon.key());
    assert_eq!(icon.page().id(), expected);
    let source = if expected == NormalOfferImagePageId::SharedSorceress {
        assert!(Arc::ptr_eq(
            icon.page().rgba(),
            assets.opening.skill_icons_sor().image_arc()
        ));
        assets.cards.image(NormalCardSourceId::SkillIconsSor)
    } else {
        assets.cards.image(expected.source_id())
    }
    .expect("actual source page");
    assert!(Arc::ptr_eq(icon.page().rgba(), source.image_arc()));
    assert_eq!(icon.page().path(), source.path().as_str());
    assert_eq!(icon.page().source_byte_len(), source.source_byte_len());
    assert_eq!(icon.page().source_sha256(), source.source_sha256());
}

fn assert_transparent_outside_destination(
    output: &d2s_bevy::classic::normal_offer_pixels::RasterizedNormalOfferIcon,
    destination: d2s_classic_assets::URect,
) {
    for y in 0..NORMAL_OFFER_PIXEL_HEIGHT {
        for x in 0..NORMAL_OFFER_PIXEL_WIDTH {
            let inside = x >= destination.x
                && y >= destination.y
                && x < destination.x + destination.width
                && y < destination.y + destination.height;
            if !inside {
                assert_eq!(output.pixel(x, y), Some([0, 0, 0, 0]), "border {x},{y}");
            }
        }
    }
    assert_eq!(output.pixel(48, 0), None);
    assert_eq!(output.pixel(0, 48), None);
}

#[test]
fn nine_real_nearest_icons_match_every_explicit_source_pixel_and_border() {
    let Some(assets) = require_assets() else {
        return;
    };
    let mut count = 0usize;
    for card in NormalOfferCardKey::ALL {
        let key = card.visual_key();
        if key == NormalOfferVisualKey::Boots {
            continue;
        }
        count += 1;
        let icon = prepare_normal_offer_icon(&assets.opening, &assets.cards, key).unwrap();
        assert_source_arc(assets, &icon);
        assert_eq!(icon.sampling(), NormalCardSampling::Nearest);
        let source_before = icon.page().rgba().pixels().to_vec();
        let output = rasterize_normal_offer_icon(&icon).unwrap();
        assert_eq!(icon.page().rgba().pixels(), source_before.as_slice());
        assert_eq!(output.key(), key);
        assert_eq!(output.page_id(), expected_page(key));
        assert_eq!(output.rgba_domain(), NormalOfferRgbaDomain::StraightRgba8);
        assert_eq!(output.rgba8().len(), NORMAL_OFFER_PIXEL_RGBA_BYTES);
        assert_transparent_outside_destination(&output, icon.destination_within_box());

        let layout = icon.layout();
        for y in 0..NORMAL_OFFER_PIXEL_HEIGHT {
            for x in 0..NORMAL_OFFER_PIXEL_WIDTH {
                let inside = x >= layout.destination.x
                    && y >= layout.destination.y
                    && x < layout.destination.x + layout.destination.width
                    && y < layout.destination.y + layout.destination.height;
                if inside {
                    let source = icon
                        .page()
                        .rgba()
                        .pixel(
                            layout.source.x + x - layout.destination.x,
                            layout.source.y + y - layout.destination.y,
                        )
                        .expect("validated nearest crop");
                    assert_eq!(output.pixel(x, y), Some(source), "{key:?} at {x},{y}");
                }
            }
        }
    }
    assert_eq!(count, 9);
}

fn blend_reference(
    source: &RgbaImage,
    kernel: d2s_classic_assets::ui::normal_card_assets::NormalCardBilinearKernel,
) -> [u8; 4] {
    let top_left = source.pixel(kernel.left, kernel.top).unwrap();
    let top_right = source.pixel(kernel.right, kernel.top).unwrap();
    let bottom_left = source.pixel(kernel.left, kernel.bottom).unwrap();
    let bottom_right = source.pixel(kernel.right, kernel.bottom).unwrap();
    let xd = u128::from(kernel.x_weight.denominator);
    let yd = u128::from(kernel.y_weight.denominator);
    assert_ne!(xd, 0);
    assert_ne!(yd, 0);
    let xw = u128::from(kernel.x_weight.numerator);
    let yw = u128::from(kernel.y_weight.numerator);
    assert!(xw <= xd && yw <= yd);
    (0..4)
        .map(|channel| {
            let top =
                u128::from(top_left[channel]) * (xd - xw) + u128::from(top_right[channel]) * xw;
            let bottom = u128::from(bottom_left[channel]) * (xd - xw)
                + u128::from(bottom_right[channel]) * xw;
            let numerator = top * (yd - yw) + bottom * yw;
            u8::try_from((numerator + xd * yd / 2) / (xd * yd)).unwrap()
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

#[test]
fn real_boots_all_2304_pixels_match_existing_kernel_and_preserve_source() {
    let Some(assets) = require_assets() else {
        return;
    };
    let key = NormalOfferVisualKey::Boots;
    let icon = prepare_normal_offer_icon(&assets.opening, &assets.cards, key).unwrap();
    assert_source_arc(assets, &icon);
    assert_eq!(icon.sampling(), NormalCardSampling::Bilinear);
    let source_before = icon.page().rgba().pixels().to_vec();
    let first = rasterize_normal_offer_icon(&icon).unwrap();
    let second = rasterize_normal_offer_icon(&icon).unwrap();
    assert_eq!(first, second);
    assert_eq!(icon.page().rgba().pixels(), source_before.as_slice());
    assert_eq!(first.rgba8().len(), NORMAL_OFFER_PIXEL_RGBA_BYTES);
    assert_eq!(first.rgba8(), second.rgba8());
    assert_eq!(
        first.clone().into_rgba8().len(),
        NORMAL_OFFER_PIXEL_RGBA_BYTES
    );
    assert_eq!(first.page_id(), NormalOfferImagePageId::Boots);

    for y in 0..48u32 {
        for x in 0..48u32 {
            let kernel = icon
                .bilinear_kernel(x, y)
                .expect("every boots destination pixel has a kernel");
            assert!(kernel.left >= icon.source_rect().x);
            assert!(kernel.top >= icon.source_rect().y);
            assert!(kernel.right < icon.source_rect().x + icon.source_rect().width);
            assert!(kernel.bottom < icon.source_rect().y + icon.source_rect().height);
            assert_ne!(kernel.x_weight.denominator, 0);
            assert_ne!(kernel.y_weight.denominator, 0);
            let expected = blend_reference(icon.page().rgba(), kernel);
            assert_eq!(first.pixel(x, y), Some(expected), "boots at {x},{y}");
        }
    }
}
