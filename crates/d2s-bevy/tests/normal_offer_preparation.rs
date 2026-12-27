//! Pure Normal-offer preparation against the actual public DTO and real PNGs.
//!
//! No game media is embedded. Tests are portable opt-ins like the existing
//! Classic suites: set `D2S_CLASSIC_ASSETS_ROOT` (and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`) to exercise the real validated snapshot.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use d2s_bevy::classic::hud::ClassicHudRect;
use d2s_bevy::classic::normal_offer::*;
use d2s_bevy::classic::normal_offer_assets::*;
use d2s_bevy::classic::normal_offer_text::*;
use d2s_classic_assets::ui::normal_card_assets::{
    NormalCardAssets, NormalCardFit, NormalCardSampling, NormalCardScale,
};
use d2s_classic_assets::ui::{
    ClassicUiAssets, ClassicUiFontKind, ClassicUiRgba, ClassicUiSkillIconId,
};
use d2s_classic_assets::{LocalClassicPack, URect};
use d2s_client_api::normal_offer::*;
use d2s_client_api::{GenerationId, SessionId, SnapshotId, Tick};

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
                ClassicUiAssets::from_reader_default(&pack).expect("resolve real Classic UI PNGs");
            let cards = NormalCardAssets::from_reader(&opening, &pack)
                .expect("resolve real Normal-card PNGs");
            Some(RealAssets { opening, cards })
        })
        .as_ref()
}

fn require_assets() -> Option<&'static RealAssets> {
    let assets = real_assets();
    if assets.is_none() {
        eprintln!("skipped real Normal-offer preparation test: D2S_CLASSIC_ASSETS_ROOT is not set");
    }
    assets
}

fn identity_at(epoch: u32) -> NormalOfferIdentity {
    NormalOfferIdentity::new(
        SnapshotId::new(SessionId::new(0), GenerationId::new(0), epoch as u64 + 2),
        Tick::new(30 + epoch as u64),
        epoch as u64 + 1,
    )
    .unwrap()
}

fn localized(
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    rank: u16,
    text: impl Into<String>,
) -> NormalOfferLocalizedText {
    NormalOfferLocalizedText::new(
        key,
        role,
        rank,
        "en-US",
        format!("test/{}/{rank}/{role:?}", key.canonical()),
        text,
    )
    .unwrap()
}

fn source_text_with(
    key: NormalOfferCardKey,
    rank: u16,
    title: String,
    subtitle: String,
    brief: String,
    description: String,
    detail: NormalOfferCardDetail,
) -> NormalOfferCardText {
    NormalOfferCardText::new(
        key,
        rank,
        localized(key, NormalOfferTextRole::Title, rank, title),
        localized(key, NormalOfferTextRole::Subtitle, rank, subtitle),
        localized(key, NormalOfferTextRole::Brief, rank, brief),
        localized(key, NormalOfferTextRole::Description, rank, description),
        detail,
    )
    .unwrap()
}

fn source_text(key: NormalOfferCardKey, rank: u16, description: String) -> NormalOfferCardText {
    source_text_with(
        key,
        rank,
        format!("{} title", key.canonical()),
        format!("Rank transition to {rank}"),
        "Brief  with two spaces ".to_string(),
        description,
        NormalOfferCardDetail::Provided(localized(
            key,
            NormalOfferTextRole::Detail,
            rank,
            "Detail is retained",
        )),
    )
}

fn expected_unsupported(key: NormalOfferCardKey) -> NormalOfferCardUnsupported {
    let effect = match key {
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor) => {
            NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented
        }
        NormalOfferCardKey::Skill(_) => {
            NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled
        }
        NormalOfferCardKey::Passive(passive) => {
            NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented { passive }
        }
    };
    NormalOfferCardUnsupported::Catalog(effect)
}

fn card_with_content(
    index: usize,
    key: NormalOfferCardKey,
    content: NormalOfferCardContent,
) -> NormalOfferCard {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let held = key == opener.card_key();
    let (current, target) = if held { (1, 2) } else { (0, 1) };
    let application = if held {
        NormalOfferApplication::SupportedHeldSkillLevelTwo { skill: opener }
    } else {
        NormalOfferApplication::Unsupported(expected_unsupported(key))
    };
    let support = match application {
        NormalOfferApplication::SupportedHeldSkillLevelTwo { .. } => {
            NormalOfferCardSupport::Selectable
        }
        NormalOfferApplication::Unsupported(reason) => NormalOfferCardSupport::Unsupported(reason),
    };
    let rarity = if key.kind() == NormalOfferCardKind::Passive {
        NormalOfferRarity::Rare
    } else {
        NormalOfferRarity::Magic
    };
    NormalOfferCard::new(
        NormalOfferPosition::try_new(index as u8).unwrap(),
        key,
        NormalOfferRankTransition::new(current, target, key.expected_max_rank()).unwrap(),
        application,
        support,
        NormalOfferCardVisual::new(
            key.visual_key(),
            if support.selectable() {
                NormalOfferFrameStyle::Base
            } else {
                NormalOfferFrameStyle::Dim
            },
            rarity,
        ),
        content,
    )
    .unwrap()
}

fn card(index: usize, key: NormalOfferCardKey, description: String) -> NormalOfferCard {
    let target = if index == 0 && key == NormalOfferOpenerSkill::FireBolt.card_key() {
        2
    } else {
        1
    };
    card_with_content(
        index,
        key,
        NormalOfferCardContent::SourceBacked(Box::new(source_text(key, target, description))),
    )
}

fn controls() -> NormalOfferControls {
    NormalOfferControls::new(
        2,
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Skill, 1, 6).unwrap(),
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Passive, 0, 6).unwrap(),
    )
    .unwrap()
}

fn frame_from_cards(epoch: u32, cards: Vec<NormalOfferCard>) -> Arc<NormalOfferFrame> {
    Arc::new(
        NormalOfferFrame::new(
            identity_at(epoch),
            NormalOfferEpoch::try_new(epoch).unwrap(),
            Tick::new(20 + epoch as u64),
            NormalOfferOpenerSkill::FireBolt,
            cards,
            controls(),
        )
        .unwrap(),
    )
}

fn frame_at(epoch: u32, keys: [NormalOfferCardKey; 3], description: &str) -> Arc<NormalOfferFrame> {
    frame_from_cards(
        epoch,
        keys.into_iter()
            .enumerate()
            .map(|(index, key)| card(index, key, description.to_string()))
            .collect(),
    )
}

fn fire() -> NormalOfferCardKey {
    NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt)
}

fn charged() -> NormalOfferCardKey {
    NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt)
}

fn armor() -> NormalOfferCardKey {
    NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor)
}

fn passive(key: NormalOfferPassiveKey) -> NormalOfferCardKey {
    NormalOfferCardKey::Passive(key)
}

fn default_keys() -> [NormalOfferCardKey; 3] {
    [fire(), armor(), passive(NormalOfferPassiveKey::Vitality)]
}

fn prepare(
    frame: Arc<NormalOfferFrame>,
) -> Result<PreparedNormalOffer, NormalOfferPreparationError> {
    let assets = real_assets().expect("test caller checked real asset configuration");
    prepare_normal_offer(frame, &assets.opening, &assets.cards)
}

#[test]
fn all_ten_real_visuals_have_exact_page_crop_fit_and_kernel() {
    let Some(assets) = require_assets() else {
        return;
    };
    let cases = [
        (
            NormalOfferVisualKey::FireBolt,
            NormalOfferImagePageId::SharedSorceress,
            URect::new(0, 0, 48, 48),
        ),
        (
            NormalOfferVisualKey::ChargedBolt,
            NormalOfferImagePageId::SharedSorceress,
            URect::new(192, 0, 48, 48),
        ),
        (
            NormalOfferVisualKey::IceBolt,
            NormalOfferImagePageId::SharedSorceress,
            URect::new(288, 0, 48, 48),
        ),
        (
            NormalOfferVisualKey::FrozenArmor,
            NormalOfferImagePageId::SharedSorceress,
            URect::new(384, 0, 48, 48),
        ),
        (
            NormalOfferVisualKey::Warmth,
            NormalOfferImagePageId::SharedSorceress,
            URect::new(96, 0, 48, 48),
        ),
        (
            NormalOfferVisualKey::Telekinesis,
            NormalOfferImagePageId::SharedSorceress,
            URect::new(192, 48, 48, 48),
        ),
        (
            NormalOfferVisualKey::SmallCharm,
            NormalOfferImagePageId::Charm,
            URect::new(0, 0, 28, 28),
        ),
        (
            NormalOfferVisualKey::Amulet,
            NormalOfferImagePageId::Amulet,
            URect::new(0, 0, 28, 28),
        ),
        (
            NormalOfferVisualKey::Boots,
            NormalOfferImagePageId::Boots,
            URect::new(0, 0, 56, 56),
        ),
        (
            NormalOfferVisualKey::Ring,
            NormalOfferImagePageId::Ring,
            URect::new(0, 0, 28, 28),
        ),
    ];
    assert_eq!(cases.len(), NormalOfferCardKey::ALL.len());
    for (key, expected_page, expected_crop) in cases {
        let icon = prepare_normal_offer_icon(&assets.opening, &assets.cards, key).unwrap();
        assert_eq!(icon.key(), key);
        assert_eq!(icon.page().id(), expected_page, "{key:?}");
        assert_eq!(icon.source_rect(), expected_crop, "{key:?}");
        assert_eq!(
            icon.page().source_sha256_hex(),
            expected_page.source_id().expected_sha256()
        );
        assert!(expected_crop.is_within(icon.page().size()));
        assert!(!icon.page().rgba().pixels().is_empty());
        if matches!(
            key,
            NormalOfferVisualKey::SmallCharm
                | NormalOfferVisualKey::Amulet
                | NormalOfferVisualKey::Ring
        ) {
            assert_eq!(icon.destination_within_box(), URect::new(10, 10, 28, 28));
            assert_eq!(icon.fit(), NormalCardFit::NativeItemCentered);
            assert_eq!(icon.sampling(), NormalCardSampling::Nearest);
            assert_eq!(icon.scale(), NormalCardScale::Native);
        } else if key == NormalOfferVisualKey::Boots {
            assert_eq!(icon.destination_within_box(), URect::new(0, 0, 48, 48));
            assert_eq!(icon.fit(), NormalCardFit::LargeItemContain);
            assert_eq!(icon.sampling(), NormalCardSampling::Bilinear);
            assert_eq!(
                icon.scale(),
                NormalCardScale::Contain {
                    numerator: 6,
                    denominator: 7
                }
            );
            assert_eq!(icon.rgba_domain(), NormalOfferRgbaDomain::StraightRgba8);
            let first = icon.bilinear_kernel(0, 0).unwrap();
            assert_eq!((first.left, first.top), (0, 0));
            assert_eq!((first.right, first.bottom), (1, 1));
            assert_eq!(first.x_weight.numerator * 12, first.x_weight.denominator);
            let last = icon.bilinear_kernel(47, 47).unwrap();
            assert_eq!((last.right, last.bottom), (55, 55));
            for y in 0..48 {
                for x in 0..48 {
                    let kernel = icon.bilinear_kernel(x, y).unwrap();
                    assert!(kernel.left <= kernel.right && kernel.right < 56);
                    assert!(kernel.top <= kernel.bottom && kernel.bottom < 56);
                    assert_ne!(kernel.x_weight.denominator, 0);
                    assert_ne!(kernel.y_weight.denominator, 0);
                }
            }
        } else {
            assert_eq!(icon.destination_within_box(), URect::new(0, 0, 48, 48));
            assert_eq!(icon.fit(), NormalCardFit::SkillFrame);
            assert_eq!(icon.sampling(), NormalCardSampling::Nearest);
            assert!(icon.bilinear_kernel(0, 0).is_none());
        }
    }

    let tele = prepare_normal_offer_icon(
        &assets.opening,
        &assets.cards,
        NormalOfferVisualKey::Telekinesis,
    )
    .unwrap();
    assert_eq!(tele.source_rect(), URect::new(192, 48, 48, 48));
    let amulet =
        prepare_normal_offer_icon(&assets.opening, &assets.cards, NormalOfferVisualKey::Amulet)
            .unwrap();
    let ring =
        prepare_normal_offer_icon(&assets.opening, &assets.cards, NormalOfferVisualKey::Ring)
            .unwrap();
    assert_eq!(amulet.page().id(), NormalOfferImagePageId::Amulet);
    assert_eq!(ring.page().id(), NormalOfferImagePageId::Ring);
    assert_ne!(amulet.page().source_sha256(), ring.page().source_sha256());
    assert!(Arc::ptr_eq(
        tele.page().rgba(),
        assets.opening.skill_icons_sor().image_arc()
    ));
    assert_eq!(ClassicUiSkillIconId::FireBolt.expected_frame(), 0);
    assert_eq!(ClassicUiSkillIconId::ChargedBolt.expected_frame(), 4);
    assert_eq!(ClassicUiSkillIconId::IceBolt.expected_frame(), 6);
}

#[test]
fn exactly_three_cards_preserve_issued_order_mixed_support_and_full_frame() {
    if require_assets().is_none() {
        return;
    }
    let keys = [
        fire(),
        passive(NormalOfferPassiveKey::FasterCastRate),
        charged(),
    ];
    let frame = frame_at(7, keys, "Source description");
    let prepared = prepare(Arc::clone(&frame)).unwrap();
    assert!(Arc::ptr_eq(prepared.frame_arc(), &frame));
    assert_eq!(prepared.cards().len(), 3);
    assert_eq!(prepared.frame().controls(), controls());
    assert_eq!(prepared.frame().identity().generation().get(), 0);
    assert_eq!(prepared.frame().identity().session().get(), 0);
    for (index, card) in prepared.cards().iter().enumerate() {
        let source = &frame.offers()[index];
        assert_eq!(card.position(), source.position());
        assert_eq!(card.position().index(), index);
        assert_eq!(card.key(), keys[index]);
        assert_eq!(card.facts().ranks(), source.ranks());
        assert_eq!(card.facts().application(), source.application());
        assert_eq!(card.facts().support(), source.support());
        assert_eq!(card.facts().selectable(), source.selectable());
        assert_eq!(card.facts().epoch(), frame.epoch());
        assert_eq!(card.facts().snapshot(), frame.identity().snapshot());
        assert_eq!(
            card.facts().expected_ui_revision(),
            frame.identity().ui_revision()
        );
        assert_eq!(card.key_line().text(), (index + 1).to_string());
        assert_eq!(card.visual(), source.visual());
    }
    assert!(prepared.cards()[0].facts().selectable());
    assert!(!prepared.cards()[1].facts().selectable());
    assert!(!prepared.cards()[2].facts().selectable());
    assert_eq!(prepared.images().pages().len(), 2);
    assert_eq!(prepared.images().source_build(), "20261224.1");
}

#[test]
fn fixed_geometry_palette_and_atomic_image_metadata_match_original_grid() {
    if require_assets().is_none() {
        return;
    }
    let frame = frame_at(8, default_keys(), "Short source copy");
    let prepared = prepare(frame).unwrap();
    assert_eq!(prepared.heading(), "Level Up");
    assert_eq!(prepared.heading_rect().y, 14);
    assert_eq!(prepared.heading_rect().height, 42);
    assert_eq!(prepared.modal_height(), 222);
    assert!(prepared.modal_height() <= NORMAL_OFFER_MODAL_MAX_HEIGHT);
    assert_eq!(prepared.overlay_rect(), ClassicHudRect::new(0, 0, 800, 600));
    assert_eq!(
        prepared.root(),
        NormalOfferRootDestination::ExistingClassicHudRoot {
            viewport: ClassicHudRect::new(0, 0, 800, 600)
        }
    );
    for (index, card) in prepared.cards().iter().enumerate() {
        let y = 60 + index as u32 * 60;
        assert_eq!(card.rect(), ClassicHudRect::new(16, y, 372, 56));
        assert_eq!(card.icon_box(), ClassicHudRect::new(43, y + 4, 48, 48));
        assert_eq!(card.lines_rect(), ClassicHudRect::new(99, y + 11, 280, 34));
        assert_eq!(card.key_line().rect().x, 25);
        assert_eq!(card.key_line().rect().y, y + 20);
        assert_eq!(card.key_line().font(), ClassicUiFontKind::Font16);
        assert_eq!(card.key_line().color(), ClassicUiRgba::rgb(199, 179, 119));
        let title = card
            .text()
            .lines()
            .iter()
            .find(|line| line.role() == NormalOfferTextRole::Title)
            .unwrap();
        let expected = if card.key().kind() == NormalOfferCardKind::Passive {
            ClassicUiRgba::rgb(255, 255, 100)
        } else {
            ClassicUiRgba::rgb(105, 105, 255)
        };
        assert_eq!(title.color(), expected);
        assert!(
            card.text()
                .lines()
                .iter()
                .all(|line| line.total_advance() <= 280)
        );
    }
    assert_eq!(
        prepared.cards()[2].icon_destination_rect(),
        ClassicHudRect::new(53, 194, 28, 28)
    );
}

#[test]
fn every_role_and_space_survives_measured_wrap_and_pagination() {
    if require_assets().is_none() {
        return;
    }
    let description = "  Leading  spaces and a deliberately long description that wraps across many measured lines without changing source bytes.\nA new paragraph keeps  double spaces, trailing spaces  , punctuation, and an explicit newline.\nThe last paragraph ends with spaces   ".to_string();
    let frame = frame_at(9, default_keys(), &description);
    let prepared = prepare(frame).unwrap();
    for (index, card) in prepared.cards().iter().enumerate() {
        let source = &prepared.frame().offers()[index];
        let NormalOfferCardContent::SourceBacked(source_text) = source.content() else {
            panic!("source fixture");
        };
        for role in [
            NormalOfferTextRole::Title,
            NormalOfferTextRole::Subtitle,
            NormalOfferTextRole::Brief,
            NormalOfferTextRole::Description,
            NormalOfferTextRole::Detail,
        ] {
            assert_eq!(
                card.text().reconstruct_role(role).as_deref(),
                supplied_role_text(source_text, role),
                "role {role:?} on {index} must reconstruct byte-for-byte"
            );
        }
        assert_eq!(
            card.text().whitespace_policy(),
            NormalOfferWhitespacePolicy::PreserveEverySourceByte
        );
        assert!(card.text().pages().len() > 2);
        for page in card.text().pages() {
            let lines = card.text().page_lines(*page);
            assert!((1..=2).contains(&lines.len()));
            for line in lines {
                assert!(line.total_advance() <= 280);
                if line.role() == NormalOfferTextRole::Description {
                    let expected = &source_text.description().text()[line.source_range()];
                    let expected = if line.break_kind() == NormalOfferTextBreak::ExplicitNewline {
                        &expected[..expected.len() - 1]
                    } else {
                        expected
                    };
                    assert_eq!(line.text(), expected);
                    let expected_break =
                        if line.source_range().end == source_text.description().text().len() {
                            NormalOfferTextBreak::RoleEnd
                        } else if source_text.description().text().as_bytes()
                            [line.source_range().end - 1]
                            == b'\n'
                        {
                            NormalOfferTextBreak::ExplicitNewline
                        } else {
                            NormalOfferTextBreak::Wrap
                        };
                    assert_eq!(line.break_kind(), expected_break);
                }
            }
        }
    }
}

#[test]
fn local_page_cursor_is_fenced_and_offer_changes_do_not_reuse_pages() {
    if require_assets().is_none() {
        return;
    }
    let description = "many measured words keep flowing through local presentation pages without asking authority for a tick or choice ".repeat(30);
    let first_frame = frame_at(10, default_keys(), &description);
    let prepared = prepare(Arc::clone(&first_frame)).unwrap();
    assert!(prepared.cards()[1].text().pages().len() > 2);
    let mut cursor = NormalOfferPageCursor::first(&first_frame, NormalOfferPosition::SECOND);
    assert_eq!(prepared.page(&cursor).unwrap().page().index(), 0);
    cursor = cursor.next(&prepared).unwrap();
    assert_eq!(cursor.page_index(), 1);
    assert_eq!(prepared.page(&cursor).unwrap().page().index(), 1);
    assert_eq!(
        NormalOfferPageCursor::first(&first_frame, NormalOfferPosition::THIRD).page_index(),
        0
    );
    assert_eq!(first_frame.epoch().get(), 10);
    assert_eq!(first_frame.controls().skip_remaining(), 2);
    let previous = cursor.previous(&prepared).unwrap();
    assert_eq!(previous.page_index(), 0);
    assert!(matches!(
        previous.previous(&prepared),
        Err(NormalOfferPageCursorError::FirstPage { .. })
    ));
    let too_far = previous.with_page(prepared.cards()[1].text().pages().len());
    assert!(matches!(
        prepared.page(&too_far),
        Err(NormalOfferPageCursorError::PageOutOfBounds { .. })
    ));
    let last = previous.with_page(prepared.cards()[1].text().pages().len() - 1);
    assert!(matches!(
        last.next(&prepared),
        Err(NormalOfferPageCursorError::LastPage { .. })
    ));

    let new_frame = frame_at(11, default_keys(), &description);
    assert_eq!(
        NormalOfferPageCursor::first(&new_frame, NormalOfferPosition::SECOND).page_index(),
        0
    );
    assert!(matches!(
        prepared.page(&NormalOfferPageCursor::first(
            &new_frame,
            NormalOfferPosition::SECOND
        )),
        Err(NormalOfferPageCursorError::FrameMismatch { .. })
    ));
    let new_prepared = prepare(new_frame).unwrap();
    assert!(matches!(
        new_prepared.page(&cursor),
        Err(NormalOfferPageCursorError::FrameMismatch { .. })
    ));
}

#[test]
fn long_descriptor_and_all_numeric_bounds_fail_closed_without_truncation() {
    if require_assets().is_none() {
        return;
    }
    let long = "X".repeat(12_000);
    let prepared = prepare(frame_at(12, default_keys(), &long)).unwrap();
    let source = &prepared.frame().offers()[2];
    let NormalOfferCardContent::SourceBacked(text) = source.content() else {
        panic!("source fixture");
    };
    assert_eq!(
        prepared.cards()[2]
            .text()
            .reconstruct_role(NormalOfferTextRole::Description)
            .as_deref(),
        Some(long.as_str())
    );
    assert!(
        prepared.cards()[2]
            .text()
            .lines()
            .iter()
            .all(|line| line.total_advance() <= 280)
    );
    assert!(text.description().text().len() <= NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD);

    let glyph_overflow = frame_at(
        13,
        default_keys(),
        &"A".repeat(NORMAL_OFFER_TEXT_MAX_GLYPHS_PER_CARD + 1),
    );
    assert!(matches!(
        prepare(glyph_overflow),
        Err(NormalOfferPreparationError::Text(
            NormalOfferTextError::GlyphLimitExceeded { .. }
        ))
    ));

    let page_overflow = frame_at(
        14,
        default_keys(),
        &"A\n".repeat(2 * NORMAL_OFFER_TEXT_MAX_PAGES_PER_CARD + 1),
    );
    assert!(matches!(
        prepare(page_overflow),
        Err(NormalOfferPreparationError::Text(
            NormalOfferTextError::PageLimitExceeded { .. }
        ))
    ));

    let too_many_bytes = frame_from_cards(
        15,
        vec![
            card_with_content(
                0,
                fire(),
                NormalOfferCardContent::SourceBacked(Box::new(source_text_with(
                    fire(),
                    2,
                    "A".repeat(NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD),
                    "B".to_string(),
                    "brief".to_string(),
                    "description".to_string(),
                    NormalOfferCardDetail::NotProvided,
                ))),
            ),
            card(1, armor(), "valid".to_string()),
            card(
                2,
                passive(NormalOfferPassiveKey::Vitality),
                "valid".to_string(),
            ),
        ],
    );
    assert!(matches!(
        prepare(too_many_bytes),
        Err(NormalOfferPreparationError::Text(
            NormalOfferTextError::BytesExceeded { .. }
        ))
    ));
}

#[test]
fn unsupported_unicode_is_typed_with_role_and_byte_offset() {
    if require_assets().is_none() {
        return;
    }
    let frame = frame_from_cards(
        16,
        vec![
            card_with_content(
                0,
                fire(),
                NormalOfferCardContent::SourceBacked(Box::new(source_text_with(
                    fire(),
                    2,
                    "Fire é mage".to_string(),
                    "subtitle".to_string(),
                    "brief".to_string(),
                    "description".to_string(),
                    NormalOfferCardDetail::NotProvided,
                ))),
            ),
            card(1, armor(), "valid".to_string()),
            card(
                2,
                passive(NormalOfferPassiveKey::Vitality),
                "valid".to_string(),
            ),
        ],
    );
    let error = prepare(frame).unwrap_err();
    assert!(matches!(
        error,
        NormalOfferPreparationError::Text(NormalOfferTextError::UnsupportedCharacter {
            position: NormalOfferPosition::FIRST,
            role: NormalOfferTextRole::Title,
            character: 'é',
            byte_offset: 5,
        })
    ));
}

#[test]
fn unsupported_content_detail_and_selectable_dim_styling_never_substitute() {
    let Some(assets) = require_assets() else {
        return;
    };
    let unsupported = frame_from_cards(
        17,
        vec![
            card(0, fire(), "valid".to_string()),
            card_with_content(
                1,
                armor(),
                NormalOfferCardContent::Unsupported(
                    NormalOfferContentUnsupported::SourceTextNotMapped,
                ),
            ),
            card(
                2,
                passive(NormalOfferPassiveKey::Vitality),
                "valid".to_string(),
            ),
        ],
    );
    assert!(matches!(
        prepare(unsupported),
        Err(NormalOfferPreparationError::UnsupportedContent {
            position: NormalOfferPosition::SECOND,
            key,
            reason: NormalOfferContentUnsupported::SourceTextNotMapped,
        }) if key == armor()
    ));

    let direct_card = card_with_content(
        1,
        armor(),
        NormalOfferCardContent::Unsupported(NormalOfferContentUnsupported::SourceTextNotMapped),
    );
    assert!(matches!(
        prepare_normal_offer_text(
            &direct_card,
            assets.opening.font(ClassicUiFontKind::Font16),
            ClassicUiRgba::rgb(105, 105, 255),
            ClassicUiRgba::rgb(255, 255, 255),
            280,
        ),
        Err(NormalOfferTextError::UnsupportedContent { .. })
    ));

    let unsupported_detail = frame_from_cards(
        18,
        vec![
            card(0, fire(), "valid".to_string()),
            card_with_content(
                1,
                armor(),
                NormalOfferCardContent::SourceBacked(Box::new(source_text_with(
                    armor(),
                    1,
                    "Frozen Armor".to_string(),
                    "subtitle".to_string(),
                    "brief".to_string(),
                    "full description".to_string(),
                    NormalOfferCardDetail::Unsupported(
                        NormalOfferDetailUnsupported::FutureEffectNotRepresentable,
                    ),
                ))),
            ),
            card(
                2,
                passive(NormalOfferPassiveKey::Vitality),
                "valid".to_string(),
            ),
        ],
    );
    assert!(matches!(
        prepare(unsupported_detail),
        Err(NormalOfferPreparationError::UnsupportedDetail { .. })
    ));

    let mut selectable_dim = (*frame_at(19, default_keys(), "valid")).clone();
    let replacement = {
        let source = &selectable_dim.offers()[0];
        NormalOfferCard::new(
            source.position(),
            source.key(),
            source.ranks(),
            source.application(),
            source.support(),
            NormalOfferCardVisual::new(
                source.visual().key(),
                NormalOfferFrameStyle::Dim,
                source.visual().rarity(),
            ),
            source.content().clone(),
        )
        .unwrap()
    };
    let mut cards = selectable_dim.offers().to_vec();
    cards[0] = replacement;
    selectable_dim = NormalOfferFrame::new(
        selectable_dim.identity(),
        selectable_dim.epoch(),
        selectable_dim.opened_tick(),
        selectable_dim.opener(),
        cards,
        selectable_dim.controls(),
    )
    .unwrap();
    assert!(matches!(
        prepare(Arc::new(selectable_dim)),
        Err(NormalOfferPreparationError::SelectableDimFrame { .. })
    ));
}

#[test]
fn viewport_lines_stay_in_old_two_row_shape() {
    if require_assets().is_none() {
        return;
    }
    let frame = frame_at(20, default_keys(), &"long measured body copy ".repeat(50));
    let prepared = prepare(Arc::clone(&frame)).unwrap();
    let count = prepared.cards()[0].text().pages().len();
    for page_index in 0..count {
        let cursor =
            NormalOfferPageCursor::first(&frame, NormalOfferPosition::FIRST).with_page(page_index);
        let page = prepared.page(&cursor).unwrap();
        let lines = page.viewport_lines();
        assert!((1..=2).contains(&lines.len()));
        for (row, line) in lines.iter().enumerate() {
            assert!(line.rect().width <= 280);
            assert!(line.rect().x >= 99);
            assert!(line.rect().x + line.rect().width <= 379);
            let expected_y = 71 + row as u32 * 18;
            assert_eq!(line.rect().y, expected_y);
            assert_eq!(line.rect().height, 16);
            assert_eq!(line.line().font(), ClassicUiFontKind::Font16);
        }
    }
}
