//! Headless real-source tests for the immutable Normal-offer Sprite scene.
//!
//! Until the integration parent registers `classic::normal_offer_ui`, these
//! paths mirror the actual completed public modules and compile this scene by
//! path. They are re-exports, not mock DTOs or replacement assets.

mod classic {
    pub mod hud {
        pub use d2s_bevy::classic::hud::*;
    }
    pub mod normal_offer {
        pub use d2s_bevy::classic::normal_offer::*;
    }
    pub mod normal_offer_assets {
        pub use d2s_bevy::classic::normal_offer_assets::*;
    }
    pub mod normal_offer_pixels {
        pub use d2s_bevy::classic::normal_offer_pixels::*;
    }
    pub mod normal_offer_text {
        pub use d2s_bevy::classic::normal_offer_text::*;
    }
    pub mod scene {
        pub use d2s_bevy::classic::scene::*;
    }
}

#[path = "../src/classic/normal_offer_ui.rs"]
mod normal_offer_ui;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use bevy::asset::AssetPlugin;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use d2s_bevy::classic::hud::{
    ClassicHudOverlayAnchor, ClassicHudRect, classic_hud_world_translation,
    prepare_classic_hud_page_images,
};
use d2s_bevy::classic::normal_offer::{
    NormalOfferPageCursor, NormalOfferPageCursorError, NormalOfferPreparationError,
    PreparedNormalOffer, normal_offered_opened_tick, prepare_normal_offer,
};
use d2s_bevy::classic::normal_offer_pixels::rasterize_normal_offer_icon;
use d2s_classic_assets::LocalClassicPack;
use d2s_classic_assets::ui::normal_card_assets::NormalCardAssets;
use d2s_classic_assets::ui::{ClassicUiAssetId, ClassicUiAssets, ClassicUiFontKind};
use d2s_client_api::normal_offer::*;
use d2s_client_api::{GenerationId, SessionId, SnapshotId, Tick};
use normal_offer_ui::*;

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
                ClassicUiAssets::from_reader_default(&pack).expect("real Classic UI source");
            let cards = NormalCardAssets::from_reader(&opening, &pack)
                .expect("real optional Normal-card source");
            Some(RealAssets { opening, cards })
        })
        .as_ref()
}

fn require_assets() -> Option<&'static RealAssets> {
    let assets = real_assets();
    if assets.is_none() {
        eprintln!("skipped real Normal-offer UI test: D2S_CLASSIC_ASSETS_ROOT is not set");
    }
    assets
}

fn fire() -> NormalOfferCardKey {
    NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt)
}

fn armor() -> NormalOfferCardKey {
    NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor)
}

fn frw() -> NormalOfferCardKey {
    NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk)
}

fn localized(
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    rank: u16,
    value: impl Into<String>,
) -> NormalOfferLocalizedText {
    NormalOfferLocalizedText::new(
        key,
        role,
        rank,
        "en-US",
        format!("ui/{}/{rank}/{role:?}", key.canonical()),
        value,
    )
    .unwrap()
}

fn card_text(key: NormalOfferCardKey, rank: u16, description: &str) -> NormalOfferCardText {
    NormalOfferCardText::new(
        key,
        rank,
        localized(
            key,
            NormalOfferTextRole::Title,
            rank,
            format!("{}  title", key.canonical()),
        ),
        localized(
            key,
            NormalOfferTextRole::Subtitle,
            rank,
            format!("Rank {rank}"),
        ),
        localized(
            key,
            NormalOfferTextRole::Brief,
            rank,
            "Brief  retains two spaces ",
        ),
        localized(key, NormalOfferTextRole::Description, rank, description),
        NormalOfferCardDetail::Provided(localized(
            key,
            NormalOfferTextRole::Detail,
            rank,
            "Optional detail retained",
        )),
    )
    .unwrap()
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
    let rank = NormalOfferRankTransition::new(
        if held { 1 } else { 0 },
        if held { 2 } else { 1 },
        key.expected_max_rank(),
    )
    .unwrap();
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
    NormalOfferCard::new(
        NormalOfferPosition::try_new(index as u8).unwrap(),
        key,
        rank,
        application,
        support,
        NormalOfferCardVisual::new(
            key.visual_key(),
            if support.selectable() {
                NormalOfferFrameStyle::Base
            } else {
                NormalOfferFrameStyle::Dim
            },
            if key.kind() == NormalOfferCardKind::Passive {
                NormalOfferRarity::Rare
            } else {
                NormalOfferRarity::Magic
            },
        ),
        content,
    )
    .unwrap()
}

fn offer(description: &str, skip: u8) -> Arc<NormalOfferFrame> {
    let controls = NormalOfferControls::new(
        skip,
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Skill, 1, 6).unwrap(),
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Passive, 0, 6).unwrap(),
    )
    .unwrap();
    Arc::new(
        NormalOfferFrame::new(
            NormalOfferIdentity::new(
                SnapshotId::new(SessionId::new(0), GenerationId::new(0), 9),
                Tick::new(30),
                4,
            )
            .unwrap(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(25),
            NormalOfferOpenerSkill::FireBolt,
            vec![
                card_with_content(
                    0,
                    fire(),
                    NormalOfferCardContent::SourceBacked(Box::new(card_text(
                        fire(),
                        2,
                        description,
                    ))),
                ),
                card_with_content(
                    1,
                    armor(),
                    NormalOfferCardContent::SourceBacked(Box::new(card_text(
                        armor(),
                        1,
                        description,
                    ))),
                ),
                card_with_content(
                    2,
                    frw(),
                    NormalOfferCardContent::SourceBacked(Box::new(card_text(
                        frw(),
                        1,
                        description,
                    ))),
                ),
            ],
            controls,
        )
        .unwrap(),
    )
}

fn prepared(description: &str, skip: u8) -> Arc<PreparedNormalOffer> {
    let assets = real_assets().expect("real-asset test setup checked");
    Arc::new(
        prepare_normal_offer(offer(description, skip), &assets.opening, &assets.cards).unwrap(),
    )
}

fn headless_app(with_images: bool) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    if with_images {
        app.init_resource::<Assets<Image>>();
    }
    app
}

fn source_string(frame: &NormalOfferFrame, position: usize, role: NormalOfferTextRole) -> &str {
    let NormalOfferCardContent::SourceBacked(text) = frame.offers()[position].content() else {
        panic!("source fixture");
    };
    match role {
        NormalOfferTextRole::Title => text.title().text(),
        NormalOfferTextRole::Subtitle => text.subtitle().text(),
        NormalOfferTextRole::Brief => text.brief().text(),
        NormalOfferTextRole::Description => text.description().text(),
        NormalOfferTextRole::Detail => match text.detail() {
            NormalOfferCardDetail::Provided(text) => text.text(),
            _ => panic!("fixture supplies detail"),
        },
    }
}

#[test]
fn real_world_hierarchy_actions_text_and_icon_assets_are_exact() {
    if require_assets().is_none() {
        return;
    }
    let description =
        "description with source words that wrap across pages while spaces remain exact "
            .repeat(24);
    let prepared = prepared(&description, 2);
    let mut app = headless_app(true);
    let before = app.world().entities().len();
    let spawned =
        spawn_normal_offer_ui(app.world_mut(), &prepared, &real_assets().unwrap().opening)
            .expect("real scene");
    assert_eq!(spawned.focus(), None);
    assert!(Arc::ptr_eq(
        spawned.prepared().frame_arc(),
        prepared.frame_arc()
    ));
    assert_eq!(normal_offered_opened_tick(prepared.frame()), Tick::new(25));
    assert!(app.world().entities().len() > before);
    app.update();

    let world = app.world_mut();
    let roots = world
        .query_filtered::<Entity, With<NormalOfferUiRoot>>()
        .iter(world)
        .collect::<Vec<_>>();
    assert_eq!(roots, vec![spawned.root()]);
    let root = world.get::<NormalOfferUiRoot>(spawned.root()).unwrap();
    assert_eq!(root.frame(), prepared.frame());
    assert_eq!(root.identity(), prepared.frame().identity());
    assert_eq!(root.epoch(), prepared.frame().epoch());

    let mut roots_with_cards = world.query::<(&NormalOfferCardRoot, &ChildOf)>();
    let mut cards = roots_with_cards
        .iter(world)
        .map(|(card, parent)| {
            assert_eq!(parent.parent(), spawned.root());
            card.clone()
        })
        .collect::<Vec<_>>();
    cards.sort_by_key(|card| card.position());
    assert_eq!(cards.len(), 3);
    assert_eq!(spawned.cards().len(), 3);
    for (index, card) in cards.iter().enumerate() {
        let position = NormalOfferPosition::try_new(index as u8).unwrap();
        let expected = &prepared.cards()[index];
        let facts = card.facts();
        assert_eq!(card.position(), position);
        assert_eq!(card.key(), expected.key());
        assert_eq!(card.application(), expected.facts().application());
        assert_eq!(card.visual(), expected.visual());
        assert_eq!(card.support(), expected.facts().support());
        assert_eq!(card.selectable(), expected.facts().selectable());
        assert_eq!(facts.ranks(), expected.facts().ranks());
        assert_eq!(
            facts.expected_ui_revision(),
            prepared.frame().identity().ui_revision()
        );
        assert_eq!(card.rect(), expected.rect());
        assert_eq!(
            card.rect(),
            ClassicHudRect::new(16, 60 + index as u32 * 60, 372, 56)
        );
        assert_eq!(card.page_cursor(), spawned.page_cursors()[index]);
        let button = world
            .get::<NormalOfferCardButton>(spawned.cards()[index])
            .unwrap();
        let NormalOfferUiAction::FocusCard {
            identity,
            epoch,
            position: action_position,
            key,
            interaction,
        } = button.action()
        else {
            panic!("card action must be focus");
        };
        assert_eq!(identity, &prepared.frame().identity());
        assert_eq!(epoch, &prepared.frame().epoch());
        assert_eq!(action_position, &position);
        assert_eq!(key, &expected.key());
        assert_eq!(
            interaction,
            if index == 0 {
                &NormalOfferCardInteraction::Selectable
            } else {
                &NormalOfferCardInteraction::InspectOnly
            }
        );
    }

    let skips = world
        .query::<&NormalOfferSkipButton>()
        .iter(world)
        .collect::<Vec<_>>();
    assert_eq!(skips.len(), 1);
    let NormalOfferUiAction::Skip {
        identity,
        epoch,
        remaining,
    } = skips[0].action()
    else {
        panic!("available skip must remain a typed skip fact");
    };
    assert_eq!(identity, &prepared.frame().identity());
    assert_eq!(epoch, &prepared.frame().epoch());
    assert_eq!(remaining.get(), 2);

    let root_children = world.get::<Children>(spawned.root()).unwrap();
    assert_eq!(root_children.len(), 6); // Backdrop, heading, three cards, available skip.
    for (index, entity) in spawned.cards().iter().enumerate() {
        assert_eq!(root_children[index + 2], *entity);
    }

    let mut labels = world.query::<&NormalOfferHotkeyLabel>();
    let mut labels = labels.iter(world).collect::<Vec<_>>();
    labels.sort_by_key(|label| label.position());
    assert_eq!(labels.len(), 3);
    for (index, label) in labels.iter().enumerate() {
        assert_eq!(label.text(), (index + 1).to_string());
        assert_eq!(label.position().index(), index);
        assert_eq!(label.key(), cards[index].key());
    }

    let mut icons = world.query::<(&NormalOfferUiIcon, &Sprite, &Transform)>();
    let mut icon_records = icons.iter(world).collect::<Vec<_>>();
    icon_records.sort_by_key(|(icon, _, _)| icon.position());
    assert_eq!(icon_records.len(), 3);
    let image_assets = world.resource::<Assets<Image>>();
    assert_eq!(image_assets.len(), 5); // Two real font pages + three full 48x48 icons.
    for (index, (icon, sprite, transform)) in icon_records.iter().enumerate() {
        let card = &prepared.cards()[index];
        assert_eq!(icon.image(), &spawned.icon_images()[index]);
        assert_eq!(icon.page(), card.icon().page().id());
        assert_eq!(icon.rect(), card.icon_box());
        assert_eq!(sprite.custom_size, Some(Vec2::new(48.0, 48.0)));
        let expected_transform = Transform::from_xyz(
            card.icon_box().x as f32 + 24.0 - 400.0,
            300.0 - (card.icon_box().y as f32 + 24.0),
            transform.translation.z,
        );
        assert_eq!(transform.translation.x, expected_transform.translation.x);
        assert_eq!(transform.translation.y, expected_transform.translation.y);
        let image = image_assets.get(icon.image()).expect("actual icon handle");
        assert_eq!(image.size(), UVec2::new(48, 48));
        let pixels = image.data.as_ref().expect("CPU source bytes");
        assert_eq!(
            pixels.as_slice(),
            rasterize_normal_offer_icon(card.icon()).unwrap().rgba8()
        );
        assert_eq!(icon.key(), card.key());
    }
    for kind in [ClassicUiFontKind::Font16, ClassicUiFontKind::Font42] {
        let handle = spawned.font_page(kind).unwrap();
        let actual = image_assets.get(handle).unwrap();
        let source = real_assets().unwrap().opening.texture(kind.asset());
        assert_eq!(
            actual.size(),
            UVec2::new(source.size().width, source.size().height)
        );
        assert_eq!(
            actual.data.as_ref().unwrap().as_slice(),
            source.image().pixels()
        );
        assert!(
            matches!(&actual.sampler, ImageSampler::Descriptor(descriptor) if *descriptor == bevy::image::ImageSamplerDescriptor::nearest())
        );
    }

    let mut solids = world.query::<(&NormalOfferUiSolid, &NormalOfferScreenRect)>();
    let backdrop_count = solids
        .iter(world)
        .filter(|(solid, _)| solid.0 == NormalOfferSolidKind::Backdrop)
        .count();
    assert_eq!(backdrop_count, 1);
    let mut card_backgrounds = solids
        .iter(world)
        .filter_map(|(solid, rect)| match solid.0 {
            NormalOfferSolidKind::CardBackground(position) => Some((position, *rect)),
            _ => None,
        })
        .collect::<Vec<_>>();
    card_backgrounds.sort_by_key(|(position, _)| position.index());
    assert_eq!(card_backgrounds.len(), 3);
    for (index, (_, rect)) in card_backgrounds.iter().enumerate() {
        assert_eq!(rect.rect, prepared.cards()[index].rect());
    }

    let mut text_lines = world.query::<&NormalOfferUiTextLine>();
    let mut lines = text_lines.iter(world).cloned().collect::<Vec<_>>();
    lines.sort_by(|a, b| {
        (a.position(), a.page_index(), a.role() as u8).cmp(&(
            b.position(),
            b.page_index(),
            b.role() as u8,
        ))
    });
    assert_eq!(lines.len(), 6);
    for line in &lines {
        let cursor = spawned.page_cursors()[line.position().index()];
        let page = prepared.page(&cursor).unwrap();
        let expected = page
            .lines()
            .iter()
            .zip(page.viewport_lines())
            .find(|(candidate, _)| {
                candidate.role() == line.role() && candidate.source_range() == line.source_range()
            })
            .expect("same mapped line");
        assert_eq!(line.text(), expected.0.text());
        assert_eq!(line.color(), expected.0.color());
        assert_eq!(line.rect(), expected.1.rect());
        assert_eq!(line.source_range(), expected.0.source_range());
        assert_eq!(line.break_kind(), expected.0.break_kind());
        assert_eq!(line.key(), prepared.cards()[line.position().index()].key());
        assert_eq!(line.page_index(), cursor.page_index());
    }
    let first_title = lines.iter().find(|line| {
        line.position() == NormalOfferPosition::FIRST && line.role() == NormalOfferTextRole::Title
    });
    if let Some(title) = first_title {
        assert_eq!(
            title.text(),
            source_string(prepared.frame(), 0, NormalOfferTextRole::Title)
        );
    }

    let glyphs = world
        .query::<(&NormalOfferUiGlyph, &Sprite)>()
        .iter(world)
        .count();
    assert!(glyphs > 3);
    for (glyph, sprite) in world.query::<(&NormalOfferUiGlyph, &Sprite)>().iter(world) {
        let cell = real_assets()
            .unwrap()
            .opening
            .font(glyph.font())
            .glyph(glyph.code())
            .expect("glyph code exists in its real source font");
        assert_eq!(glyph.source().y, cell.source.y);
        assert_eq!(glyph.source().height, cell.source.height);
        assert!(glyph.source().x >= cell.source.x);
        assert!(glyph.source().x + glyph.source().width <= cell.source.x + cell.source.width);
        if glyph.shadow() {
            assert_eq!(
                sprite.color,
                Color::srgba_u8(0, 0, 0, 255),
                "heading shadow uses the actual black shadow pass"
            );
        }
        let page = real_assets().unwrap().opening.texture(glyph.font().asset());
        assert!(glyph.source().is_within(page.size()));
        let crop = sprite.rect.expect("real bitmap glyph crop");
        assert_eq!(
            crop.min,
            Vec2::new(glyph.source().x as f32, glyph.source().y as f32)
        );
        assert_eq!(
            crop.max,
            Vec2::new(
                (glyph.source().x + glyph.source().width) as f32,
                (glyph.source().y + glyph.source().height) as f32,
            )
        );
        assert_eq!(
            sprite.custom_size,
            Some(Vec2::new(
                glyph.rect().width as f32,
                glyph.rect().height as f32,
            ))
        );
    }
    assert_eq!(
        world
            .query_filtered::<Entity, With<NormalOfferHeading>>()
            .iter(world)
            .count(),
        1
    );
}

#[test]
fn local_pages_skip_and_focus_are_read_only_typed_facts() {
    if require_assets().is_none() {
        return;
    }
    let prepared = prepared(&"next page retains  all  source  spaces ".repeat(20), 0);
    let mut app = headless_app(true);
    let spawned =
        spawn_normal_offer_ui(app.world_mut(), &prepared, &real_assets().unwrap().opening).unwrap();
    assert_eq!(spawned.focus(), None);
    assert_eq!(spawned.page_cursors().len(), 3);
    let world = app.world_mut();
    assert_eq!(
        world.query::<&NormalOfferSkipButton>().iter(world).count(),
        0
    );

    let mut next_actions = 0usize;
    for button in world.query::<&NormalOfferPageButton>().iter(world) {
        match button.action() {
            NormalOfferUiAction::NextPage { cursor, key } => {
                next_actions += 1;
                let current = &spawned.page_cursors()[cursor.position().index()];
                assert_eq!(cursor.position(), current.position());
                assert_eq!(cursor.snapshot(), current.snapshot());
                assert_eq!(cursor.epoch(), current.epoch());
                assert_eq!(cursor.ui_revision(), current.ui_revision());
                assert_eq!(cursor.page_index(), current.page_index() + 1);
                assert_eq!(key, &prepared.cards()[cursor.position().index()].key());
                let page = prepared.page(cursor).expect("fenced page fact validates");
                for line in page.lines() {
                    let original = prepared.cards()[cursor.position().index()]
                        .text()
                        .lines()
                        .iter()
                        .find(|candidate| {
                            candidate.role() == line.role()
                                && candidate.source_range() == line.source_range()
                        })
                        .expect("complete paginated source line");
                    assert_eq!(line.text(), original.text());
                }
            }
            NormalOfferUiAction::PreviousPage { .. } => {
                assert!(
                    spawned
                        .page_cursors()
                        .iter()
                        .any(|cursor| cursor.page_index() > 0)
                );
            }
            other => panic!("unexpected local button action: {other:?}"),
        }
    }
    let other_frame = NormalOfferFrame::new(
        NormalOfferIdentity::new(
            SnapshotId::new(SessionId::new(0), GenerationId::new(0), 10),
            Tick::new(31),
            5,
        )
        .unwrap(),
        NormalOfferEpoch::try_new(8).unwrap(),
        prepared.frame().opened_tick(),
        prepared.frame().opener(),
        prepared.frame().offers().to_vec(),
        prepared.frame().controls(),
    )
    .unwrap();
    let stale = NormalOfferPageCursor::first(&other_frame, NormalOfferPosition::FIRST);
    assert!(matches!(
        prepared.page(&stale),
        Err(NormalOfferPageCursorError::FrameMismatch { .. })
    ));
    assert_eq!(spawned.focus(), None);
    assert!(prepared.page(&spawned.page_cursors()[0]).is_ok());

    assert_eq!(next_actions, 3);
    assert_eq!(spawned.focus(), None);
}

#[test]
fn missing_asset_resource_leaves_world_and_assets_unmodified() {
    if require_assets().is_none() {
        return;
    }
    let prepared = prepared("valid source content", 1);
    let mut app = headless_app(false);
    let entities = app.world().entities().len();
    assert!(!app.world().contains_resource::<Assets<Image>>());
    let error = spawn_normal_offer_ui(app.world_mut(), &prepared, &real_assets().unwrap().opening)
        .unwrap_err();
    assert!(matches!(error, NormalOfferUiError::MissingImageAssets));
    assert_eq!(app.world().entities().len(), entities);
    let world = app.world_mut();
    assert_eq!(
        world
            .query_filtered::<Entity, With<NormalOfferUiRoot>>()
            .iter(world)
            .count(),
        0
    );
    assert!(!world.contains_resource::<Assets<Image>>());
}

#[test]
fn duplicate_root_is_rejected_without_new_entities_or_images() {
    if require_assets().is_none() {
        return;
    }
    let prepared = prepared("valid source content", 1);
    let mut app = headless_app(true);
    let spawned =
        spawn_normal_offer_ui(app.world_mut(), &prepared, &real_assets().unwrap().opening).unwrap();
    let entities = app.world().entities().len();
    let images = app.world().resource::<Assets<Image>>().len();
    let error = spawn_normal_offer_ui(app.world_mut(), &prepared, &real_assets().unwrap().opening)
        .unwrap_err();
    assert!(matches!(
        error,
        NormalOfferUiError::RootAlreadyInstalled { root } if root == spawned.root()
    ));
    assert_eq!(app.world().entities().len(), entities);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), images);
    let world = app.world_mut();
    assert_eq!(
        world
            .query_filtered::<Entity, With<NormalOfferUiRoot>>()
            .iter(world)
            .count(),
        1
    );
}

#[test]
fn unsupported_content_fails_before_spawn_or_image_insertion() {
    if require_assets().is_none() {
        return;
    }
    let mut app = headless_app(true);
    let entities = app.world().entities().len();
    let frame = offer("valid", 0);
    let cards = vec![
        card_with_content(
            0,
            fire(),
            NormalOfferCardContent::SourceBacked(Box::new(card_text(fire(), 2, "valid"))),
        ),
        card_with_content(
            1,
            armor(),
            NormalOfferCardContent::Unsupported(NormalOfferContentUnsupported::SourceTextNotMapped),
        ),
        card_with_content(
            2,
            frw(),
            NormalOfferCardContent::SourceBacked(Box::new(card_text(frw(), 1, "valid"))),
        ),
    ];
    let replaced = NormalOfferFrame::new(
        frame.identity(),
        frame.epoch(),
        frame.opened_tick(),
        frame.opener(),
        cards,
        frame.controls(),
    )
    .unwrap();
    let error = prepare_normal_offer(
        Arc::new(replaced),
        &real_assets().unwrap().opening,
        &real_assets().unwrap().cards,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NormalOfferPreparationError::UnsupportedContent {
            position: NormalOfferPosition::SECOND,
            reason: NormalOfferContentUnsupported::SourceTextNotMapped,
            ..
        }
    ));
    let world = app.world_mut();
    assert_eq!(world.entities().len(), entities);
    assert_eq!(world.resource::<Assets<Image>>().len(), 0);
    assert_eq!(
        world
            .query_filtered::<Entity, With<NormalOfferUiRoot>>()
            .iter(world)
            .count(),
        0
    );
}

#[test]
fn shared_font_cleanup_preserves_cache_and_releases_only_icons() {
    let Some(assets) = require_assets() else {
        return;
    };
    let prepared = prepared("shared cleanup  exact source text", 0);
    let mut app = headless_app(true);
    let pages = {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        prepare_classic_hud_page_images(&assets.opening, &mut images).unwrap()
    };
    let shared = NormalOfferSharedFontPages::new(
        pages.image(ClassicUiAssetId::Font16).unwrap().clone(),
        pages.image(ClassicUiAssetId::Font42).unwrap().clone(),
    );
    let original_font_bytes = assets
        .opening
        .texture(ClassicUiAssetId::Font16)
        .image()
        .pixels()
        .to_vec();
    let spawned =
        spawn_normal_offer_ui_with_font_pages(app.world_mut(), &prepared, &assets.opening, &shared)
            .unwrap();
    assert!(!spawned.owns_font_images());
    assert!(spawned.sprite_count() > 3);
    let world = app.world_mut();
    let actual_sprites = world.query::<&NormalOfferScreenRect>().iter(world).count();
    assert_eq!(actual_sprites, spawned.sprite_count());
    assert_eq!(world.resource::<Assets<Image>>().len(), 13);
    assert_eq!(spawned.cards().len(), 3);

    let cleaned = despawn_normal_offer_ui(world, &spawned).unwrap();
    assert_eq!(cleaned.root, spawned.root());
    assert!(cleaned.despawned_entities > spawned.sprite_count());
    assert!(world.get::<NormalOfferUiRoot>(spawned.root()).is_none());
    assert!(
        world
            .get::<NormalOfferCardRoot>(spawned.cards()[0])
            .is_none()
    );
    let missing = despawn_normal_offer_ui(world, &spawned).unwrap_err();
    assert!(matches!(
        missing,
        NormalOfferUiError::MissingRoot { root } if root == spawned.root()
    ));
    assert_eq!(release_normal_offer_ui_images(world, &spawned).unwrap(), 3);
    assert_eq!(world.resource::<Assets<Image>>().len(), 10);
    let remaining = world
        .resource::<Assets<Image>>()
        .get(spawned.font_page(ClassicUiFontKind::Font16).unwrap().id())
        .expect("shared font cache survives root cleanup");
    assert_eq!(
        remaining.data.as_deref(),
        Some(original_font_bytes.as_slice())
    );
}

#[test]
fn anchor_wrapper_composes_one_root_and_preserves_local_child_geometry() {
    let Some(assets) = require_assets() else {
        return;
    };
    let prepared = prepared("anchored shared-font scene", 0);
    let mut app = headless_app(true);
    if !app.is_plugin_added::<bevy::transform::TransformPlugin>() {
        app.add_plugins(bevy::transform::TransformPlugin);
    }
    let pages = {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        prepare_classic_hud_page_images(&assets.opening, &mut images).unwrap()
    };
    let shared = NormalOfferSharedFontPages::new(
        pages.image(ClassicUiAssetId::Font16).unwrap().clone(),
        pages.image(ClassicUiAssetId::Font42).unwrap().clone(),
    );
    let anchor = ClassicHudOverlayAnchor::from_camera_translation([19.0, -7.0, 0.0]).unwrap();
    let spawned = spawn_normal_offer_ui_with_font_pages_and_anchor(
        app.world_mut(),
        &prepared,
        &assets.opening,
        &shared,
        anchor,
    )
    .unwrap();
    let root_global = app.world().get::<GlobalTransform>(spawned.root()).unwrap();
    assert_eq!(root_global.translation().to_array(), [19.0, -7.0, 0.0]);
    assert_eq!(root_global.compute_transform().scale, Vec3::ONE);
    app.update();
    let root_global = app.world().get::<GlobalTransform>(spawned.root()).unwrap();
    assert_eq!(root_global.translation().to_array(), [19.0, -7.0, 0.0]);
    assert_eq!(root_global.compute_transform().scale, Vec3::ONE);
    let world = app.world_mut();
    for (icon, local, global) in world
        .query::<(&NormalOfferUiIcon, &Transform, &GlobalTransform)>()
        .iter(world)
    {
        assert_eq!(
            global.translation().to_array(),
            classic_hud_world_translation(anchor, icon.rect(), local.translation.z).unwrap()
        );
        assert_eq!(local.scale, Vec3::ONE);
    }
    let _ = despawn_normal_offer_ui(app.world_mut(), &spawned).unwrap();
    assert_eq!(
        release_normal_offer_ui_images(app.world_mut(), &spawned).unwrap(),
        3
    );
}
