//! Sealed Normal-offer lifecycle tests through the real client mapper and HUD.
//!
//! These are headless presentation checks, not GPU/renderer/device acceptance.
//! Actual pinned PNG pages are always required when `D2S_CLASSIC_ASSETS_ROOT`
//! is supplied by the validation command. No source PNG is copied or changed.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use d2s_bevy::classic::hud::*;
use d2s_bevy::classic::normal_offer::prepare_normal_offer;
use d2s_bevy::classic::normal_offer_ui::*;
use d2s_bevy::presentation::{
    ClientFrameAdapter, GenerationId as ViewGeneration, HudUiView, PresentationFrameCursor,
    PresentationFrameView, PresentationPayloadView, SessionId as ViewSessionId,
    SnapshotId as ViewSnapshotId, Tick as ViewTick, UiScreenSemanticView, UiSnapshotView,
    client_adapter::SealedFrameSource,
};
use d2s_classic_assets::ui::normal_card_assets::NormalCardAssets;
use d2s_classic_assets::ui::{ClassicUiAssetId, ClassicUiAssets, ClassicUiFontKind};
use d2s_classic_assets::{LocalClassicPack, RgbaImage};
use d2s_client_api::normal_offer::*;
use d2s_client_api::*;

#[derive(Clone)]
struct RealAssets {
    opening: Arc<ClassicUiAssets>,
    cards: Arc<NormalCardAssets>,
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
            let pack = LocalClassicPack::open(&root, &provenance).expect("actual Classic pack");
            let opening = ClassicUiAssets::from_reader_default(&pack).expect("actual Classic UI");
            let cards =
                NormalCardAssets::from_reader(&opening, &pack).expect("actual card sources");
            Some(RealAssets {
                opening: Arc::new(opening),
                cards: Arc::new(cards),
            })
        })
        .as_ref()
}

fn require_assets() -> Option<&'static RealAssets> {
    let assets = real_assets();
    if assets.is_none() {
        eprintln!("BLOCKED: real Normal-offer lifecycle test requires D2S_CLASSIC_ASSETS_ROOT");
    }
    assets
}

fn keys() -> [NormalOfferCardKey; 3] {
    [
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
    ]
}

fn localized(
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    rank: u16,
    text: &str,
) -> NormalOfferLocalizedText {
    NormalOfferLocalizedText::new(
        key,
        role,
        rank,
        "en-US",
        format!("hud/runtime/{}/{rank}/{role:?}", key.canonical()),
        text,
    )
    .unwrap()
}

fn text_for(key: NormalOfferCardKey, rank: u16, description: &str) -> NormalOfferCardText {
    NormalOfferCardText::new(
        key,
        rank,
        localized(
            key,
            NormalOfferTextRole::Title,
            rank,
            &format!("{} title", key.canonical()),
        ),
        localized(
            key,
            NormalOfferTextRole::Subtitle,
            rank,
            &format!("Rank {rank}"),
        ),
        localized(key, NormalOfferTextRole::Brief, rank, "Brief  retained "),
        localized(key, NormalOfferTextRole::Description, rank, description),
        NormalOfferCardDetail::Provided(localized(
            key,
            NormalOfferTextRole::Detail,
            rank,
            "Detail retained",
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

fn card_at(index: usize, key: NormalOfferCardKey, description: &str) -> NormalOfferCard {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let held = key == opener.card_key();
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
    let rank = NormalOfferRankTransition::new(
        if held { 1 } else { 0 },
        if held { 2 } else { 1 },
        key.expected_max_rank(),
    )
    .unwrap();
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
        NormalOfferCardContent::SourceBacked(Box::new(text_for(key, rank.target(), description))),
    )
    .unwrap()
}

fn make_hand(epoch: u64, third: NormalOfferCardKey) -> Arc<NormalOfferFrame> {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let mut keys = keys();
    keys[2] = third;
    let controls = NormalOfferControls::new(
        2,
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Skill, 1, 6).unwrap(),
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Passive, 0, 6).unwrap(),
    )
    .unwrap();
    Arc::new(
        NormalOfferFrame::new(
            NormalOfferIdentity::new(
                SnapshotId::new(SessionId::new(0), GenerationId::new(0), epoch - 6),
                Tick::new(epoch + 20),
                epoch,
            )
            .unwrap(),
            NormalOfferEpoch::try_new(epoch as u32).unwrap(),
            Tick::new(epoch + 15),
            opener,
            keys.into_iter()
                .enumerate()
                .map(|(index, key)| {
                    card_at(
                        index,
                        key,
                        "Source description for an actual sealed HUD frame",
                    )
                })
                .collect(),
            controls,
        )
        .unwrap(),
    )
}

fn sealed_hand_at_sequence(
    publisher: &mut FramePublisher,
    epoch: u64,
    snapshot_seq: u64,
    third: NormalOfferCardKey,
) -> (Arc<PublishedFrame>, Arc<NormalOfferFrame>) {
    sealed_hand_at_sequence_and_revision(publisher, epoch, snapshot_seq, epoch, third)
}

fn sealed_hand_at_sequence_and_revision(
    publisher: &mut FramePublisher,
    epoch: u64,
    snapshot_seq: u64,
    ui_revision: u64,
    third: NormalOfferCardKey,
) -> (Arc<PublishedFrame>, Arc<NormalOfferFrame>) {
    let initial = make_hand(epoch, third);
    let frame = Arc::new(
        NormalOfferFrame::new(
            NormalOfferIdentity::new(
                SnapshotId::new(SessionId::new(0), GenerationId::new(0), snapshot_seq),
                initial.identity().tick(),
                ui_revision,
            )
            .unwrap(),
            initial.epoch(),
            initial.opened_tick(),
            initial.opener(),
            initial.offers().to_vec(),
            initial.controls(),
        )
        .unwrap(),
    );
    let ui = UiSnapshot::new(ui_revision, UiScreen::NormalOffer(frame.clone()));
    (
        publisher
            .publish_keyframe(Tick::new(epoch + 20), Keyframe::new(vec![], ui))
            .expect("sealed Normal frame"),
        frame,
    )
}

fn sealed_hand(
    publisher: &mut FramePublisher,
    epoch: u64,
    third: NormalOfferCardKey,
) -> (Arc<PublishedFrame>, Arc<NormalOfferFrame>) {
    let snapshot_seq = publisher
        .next_sequence()
        .expect("next canonical snapshot sequence");
    sealed_hand_at_sequence(publisher, epoch, snapshot_seq, third)
}

fn map_normal(view: PresentationFrameView, status: ClassicHudStatus) -> ClassicHudAcceptedFrame {
    let PresentationPayloadView::Keyframe(keyframe) = view.payload else {
        panic!("fixture is always a complete keyframe");
    };
    let meta = ClassicHudFrameMeta::new(
        ViewSnapshotId::new(
            view.header.snapshot.session,
            view.header.snapshot.generation,
            view.header.snapshot.seq,
        ),
        ViewTick(view.header.tick.0),
        keyframe.ui.revision,
    )
    .unwrap();
    let Some(UiScreenSemanticView::NormalOffer(offer)) = keyframe.ui.semantic else {
        panic!("sealed mapper must retain the immutable Normal view")
    };
    ClassicHudAcceptedFrame::from_normal_offer(meta, status, offer).expect("checked HUD adapter")
}

fn map_next(
    adapter: &mut ClientFrameAdapter,
    frames: &SharedFrames,
    frame: Arc<PublishedFrame>,
    status: ClassicHudStatus,
) -> ClassicHudAcceptedFrame {
    frames.push(frame);
    let mapped = adapter
        .next_validated_frame()
        .expect("accepted mapped frame");
    map_normal(mapped, status)
}

fn status() -> ClassicHudStatus {
    ClassicHudStatus::new(
        ClassicHudLife::new(152, 160).unwrap(),
        ClassicHudMana::new(35, 35).unwrap(),
        ClassicHudProgress::new(2, 2, 2, 0).unwrap(),
        0,
        ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
            ClassicHudOpeningSkill::FireBolt,
            ClassicHudCooldown::new(0, 30_000, true).unwrap(),
        )),
    )
}

fn hud_app(with_cards: bool) -> App {
    let assets = real_assets().expect("real source fixture required");
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    let plugin = ClassicHudPlugin::new(
        (*assets.opening).clone(),
        ClassicHudOverlayAnchor::CALIBRATION,
    );
    if with_cards {
        app.add_plugins(plugin.with_normal_card_assets(assets.cards.clone()));
    } else {
        app.add_plugins(plugin);
    }
    app.add_plugins(bevy::transform::TransformPlugin);
    app.update();
    app
}

#[derive(Clone, Default)]
struct SharedFrames(Arc<Mutex<VecDeque<Arc<PublishedFrame>>>>);

impl SharedFrames {
    fn push(&self, frame: Arc<PublishedFrame>) {
        self.0.lock().unwrap().push_back(frame);
    }
}

impl SealedFrameSource for SharedFrames {
    fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>> {
        self.0.lock().unwrap().pop_front()
    }
}

fn new_adapter() -> (ClientFrameAdapter, SharedFrames) {
    let frames = SharedFrames::default();
    (ClientFrameAdapter::new(frames.clone()), frames)
}

fn root_count(world: &mut World) -> usize {
    world
        .query_filtered::<Entity, With<NormalOfferUiRoot>>()
        .iter(world)
        .count()
}

fn card_count(world: &mut World) -> usize {
    world.query::<&NormalOfferCardRoot>().iter(world).count()
}

fn assert_images_equal(image: &Image, expected: &RgbaImage) {
    assert_eq!(image.width(), expected.width());
    assert_eq!(image.height(), expected.height());
    assert_eq!(image.data.as_deref(), Some(expected.pixels()));
}

#[test]
fn sealed_offer_applies_idempotently_with_exact_cards_text_and_shared_fonts() {
    if require_assets().is_none() {
        return;
    }
    let mut app = hud_app(true);
    let mut publisher = FramePublisher::new(SessionId::new(0), GenerationId::new(0));
    let (mut adapter, frames) = new_adapter();
    let assets = real_assets().unwrap();
    let source_before = assets
        .opening
        .texture(ClassicUiAssetId::Font16)
        .image()
        .pixels()
        .to_vec();
    let (sealed, expected_hand) = sealed_hand(
        &mut publisher,
        7,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
    );
    let accepted = map_next(&mut adapter, &frames, sealed, status());
    let report = apply_classic_hud_frame(app.world_mut(), accepted.clone()).expect("apply Normal");
    assert_eq!(report.screen, ClassicHudScreenKind::NormalOffer);
    assert_eq!(report.normal_card_count, 3);
    assert_eq!(report.opening_card_count, 0);
    assert_eq!(report.normal_line_count, 6);
    assert_eq!(report.normal_image_count, 3);
    assert_eq!(report.paint_count, 0);
    assert_eq!(report.page_image_count, 10);
    assert!(report.sprite_count > 6);
    let root = report.root.expect("actual Normal root");
    assert_eq!(root_count(app.world_mut()), 1);
    assert_eq!(card_count(app.world_mut()), 3);
    assert!(app.world().get::<NormalOfferUiRoot>(root).is_some());
    assert!(app.world().get::<ClassicHudRoot>(root).is_none());
    assert_eq!(report.min_z, NORMAL_OFFER_UI_Z_BASE);
    assert!(report.max_z > report.min_z);
    let expected_max_z =
        (1..report.sprite_count).fold(report.min_z, |z, _| z + NORMAL_OFFER_UI_Z_STEP);
    assert_eq!(report.max_z, expected_max_z);

    let runtime = app.world().resource::<ClassicHudRuntime>();
    assert_eq!(runtime.root_entity(), Some(root));
    assert_eq!(
        runtime.current_plan().unwrap().screen,
        ClassicHudScreenKind::NormalOffer
    );
    assert_eq!(runtime.apply_count(), 1);
    let scene = runtime.normal_offer_scene().unwrap();
    assert!(Arc::ptr_eq(scene.prepared().frame_arc(), &expected_hand));
    assert!(source_equal(
        &source_before,
        app.world().resource::<Assets<Image>>(),
        scene
    ));
    let old_root = root;
    let first_report = report;
    let image_count = app.world().resource::<Assets<Image>>().len();
    assert_eq!(image_count, 13); // Ten shared Classic pages + three icons.

    let repeated = apply_classic_hud_frame(app.world_mut(), accepted).expect("idempotent replay");
    assert_eq!(repeated.root, Some(old_root));
    assert_eq!(repeated.sprite_count, first_report.sprite_count);
    assert_eq!(repeated.normal_card_count, 3);
    assert_eq!(repeated.normal_line_count, 6);
    assert_eq!(repeated.normal_image_count, 3);
    assert_eq!(app.world().resource::<ClassicHudRuntime>().apply_count(), 1);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), image_count);
    assert_eq!(root_count(app.world_mut()), 1);
    assert!(source_equal(
        &source_before,
        app.world().resource::<Assets<Image>>(),
        app.world()
            .resource::<ClassicHudRuntime>()
            .normal_offer_scene()
            .unwrap()
    ));
}

fn source_equal(
    source_before: &[u8],
    images: &Assets<Image>,
    scene: &SpawnedNormalOfferUi,
) -> bool {
    scene
        .font_page(ClassicUiFontKind::Font16)
        .and_then(|handle| images.get(handle.id()))
        .is_some_and(|image| image.data.as_deref() == Some(source_before))
}

#[test]
fn replacement_pause_none_playing_and_reset_release_actual_scene_and_icons() {
    if require_assets().is_none() {
        return;
    }
    let mut app = hud_app(true);
    let mut publisher = FramePublisher::new(SessionId::new(0), GenerationId::new(0));
    let (mut adapter, frames) = new_adapter();
    let (first, _) = sealed_hand(
        &mut publisher,
        7,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
    );
    let first_report = apply_classic_hud_frame(
        app.world_mut(),
        map_next(&mut adapter, &frames, first, status()),
    )
    .unwrap();
    let first_root = first_report.root.unwrap();
    let first_sprite_count = first_report.sprite_count;
    assert!(first_sprite_count > 0);

    let (second, _) = sealed_hand(
        &mut publisher,
        8,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
    );
    let second_report = apply_classic_hud_frame(
        app.world_mut(),
        map_next(&mut adapter, &frames, second, status()),
    )
    .unwrap();
    let second_root = second_report.root.unwrap();
    assert_ne!(first_root, second_root);
    assert!(app.world().get_entity(first_root).is_err());
    assert_eq!(root_count(app.world_mut()), 1);
    assert_eq!(card_count(app.world_mut()), 3);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 13);

    let meta = ClassicHudFrameMeta::new(
        ViewSnapshotId::new(ViewSessionId(0), ViewGeneration(0), 3),
        ViewTick(33),
        9,
    )
    .unwrap();
    let pause = ClassicHudAcceptedFrame::new(
        meta,
        status(),
        UiSnapshotView::from_semantic(9, UiScreenSemanticView::Pause),
        ClassicHudOpeningOffer::NotDisplayed,
    );
    let paused = apply_classic_hud_frame(app.world_mut(), pause).unwrap();
    assert_eq!(paused.screen, ClassicHudScreenKind::PausedEmpty);
    assert_eq!(paused.root, None);
    assert_eq!(root_count(app.world_mut()), 0);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 10);

    let none_meta = ClassicHudFrameMeta::new(
        ViewSnapshotId::new(ViewSessionId(0), ViewGeneration(0), 4),
        ViewTick(34),
        10,
    )
    .unwrap();
    let none = ClassicHudAcceptedFrame::new(
        none_meta,
        status(),
        UiSnapshotView::from_semantic(none_meta.ui_revision(), UiScreenSemanticView::None),
        ClassicHudOpeningOffer::NotDisplayed,
    );
    assert_eq!(
        apply_classic_hud_frame(app.world_mut(), none).unwrap().root,
        None
    );
    assert_eq!(root_count(app.world_mut()), 0);

    let hud_meta = ClassicHudFrameMeta::new(
        ViewSnapshotId::new(ViewSessionId(0), ViewGeneration(0), 5),
        ViewTick(35),
        11,
    )
    .unwrap();
    let hud_status = status();
    let hud = ClassicHudAcceptedFrame::new(
        hud_meta,
        status(),
        UiSnapshotView::from_semantic(
            hud_meta.ui_revision(),
            UiScreenSemanticView::Hud(HudUiView {
                life: hud_status.life().shown_current(),
                max_life: hud_status.life().shown_max(),
                mana: hud_status.mana().current(),
                max_mana: hud_status.mana().max(),
                level: hud_status.progress().level(),
                experience: hud_status.progress().xp_into_level(),
                experience_to_next: 5,
                gold: 0,
                kills: hud_status.kills(),
                elapsed_ticks: 35,
            }),
        ),
        ClassicHudOpeningOffer::NotDisplayed,
    );
    let playing = apply_classic_hud_frame(app.world_mut(), hud).unwrap();
    assert_eq!(playing.screen, ClassicHudScreenKind::PlayingHud);
    assert_eq!(root_count(app.world_mut()), 0);
    assert!(
        app.world()
            .resource::<ClassicHudRuntime>()
            .normal_offer_scene()
            .is_none()
    );
    assert!(playing.root.is_some());
    let playing_root = playing.root.unwrap();
    assert!(app.world().get::<ClassicHudRoot>(playing_root).is_some());
    let reset = reset_classic_hud(app.world_mut()).unwrap();
    assert_eq!(reset.removed_images, 10);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
    assert_eq!(
        app.world().resource::<ClassicHudRuntime>().root_entity(),
        None
    );
}

#[test]
fn missing_card_assets_and_duplicate_roots_never_leave_partial_scenes() {
    if require_assets().is_none() {
        return;
    }
    let mut app = hud_app(false);
    let mut publisher = FramePublisher::new(SessionId::new(0), GenerationId::new(0));
    let (mut adapter, frames) = new_adapter();
    let (sealed, _) = sealed_hand(&mut publisher, 7, keys()[2]);
    let before_entities = app.world().entities().len();
    let error = apply_classic_hud_frame(
        app.world_mut(),
        map_next(&mut adapter, &frames, sealed, status()),
    )
    .expect_err("missing extension must fail typed");
    assert!(matches!(error, ClassicHudError::MissingNormalCardAssets));
    assert_eq!(app.world().entities().len(), before_entities);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
    assert_eq!(root_count(app.world_mut()), 0);

    let mut app = hud_app(true);
    let mut publisher = FramePublisher::new(SessionId::new(0), GenerationId::new(0));
    let (mut adapter, frames) = new_adapter();
    let (sealed, _) = sealed_hand(&mut publisher, 7, keys()[2]);
    let accepted = map_next(&mut adapter, &frames, sealed, status());
    let before = apply_classic_hud_frame(app.world_mut(), accepted.clone()).unwrap();
    let images = app.world().resource::<Assets<Image>>().len();
    let entities = app.world().entities().len();
    let prepared = prepare_normal_offer(
        accepted.normal_offer_frame().unwrap().clone(),
        &real_assets().unwrap().opening,
        &real_assets().unwrap().cards,
    )
    .unwrap();
    let duplicate =
        spawn_normal_offer_ui(app.world_mut(), &prepared, &real_assets().unwrap().opening)
            .expect_err("the already-installed root cannot be duplicated");
    assert!(matches!(
        duplicate,
        NormalOfferUiError::RootAlreadyInstalled { .. }
    ));
    assert_eq!(
        before.root,
        Some(
            app.world()
                .resource::<ClassicHudRuntime>()
                .root_entity()
                .unwrap()
        )
    );
    assert_eq!(app.world().entities().len(), entities);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), images);
}

#[test]
fn shared_font_anchor_reset_preserve_source_pixels_and_free_only_icons() {
    if require_assets().is_none() {
        return;
    }
    let mut app = hud_app(true);
    let mut publisher = FramePublisher::new(SessionId::new(0), GenerationId::new(0));
    let (mut adapter, frames) = new_adapter();
    let (sealed, _) = sealed_hand(&mut publisher, 7, keys()[2]);
    apply_classic_hud_frame(
        app.world_mut(),
        map_next(&mut adapter, &frames, sealed, status()),
    )
    .unwrap();
    let old_images = app.world().resource::<Assets<Image>>().len();
    let font = app
        .world()
        .resource::<ClassicHudRuntime>()
        .page_assets()
        .unwrap()
        .image(ClassicUiAssetId::Font16)
        .unwrap()
        .clone();
    let source = real_assets()
        .unwrap()
        .opening
        .texture(ClassicUiAssetId::Font16)
        .image()
        .clone();
    let previous_root = app
        .world()
        .resource::<ClassicHudRuntime>()
        .root_entity()
        .unwrap();
    let new_anchor = ClassicHudOverlayAnchor::from_camera_translation([19.0, -7.0, 0.0]).unwrap();
    let result = set_classic_hud_overlay_anchor(app.world_mut(), new_anchor).unwrap();
    assert!(result.respawned);
    assert_eq!(root_count(app.world_mut()), 1);
    assert_eq!(card_count(app.world_mut()), 3);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), old_images);
    let pages = app
        .world()
        .resource::<ClassicHudRuntime>()
        .page_assets()
        .unwrap()
        .clone();
    let after = pages.image(ClassicUiAssetId::Font16).unwrap();
    assert_eq!(font.id(), after.id());
    let actual = app
        .world()
        .resource::<Assets<Image>>()
        .get(after.id())
        .unwrap();
    assert_images_equal(actual, &source);
    assert_normal_anchor_positions(&mut app, new_anchor);
    assert!(app.world().get_entity(previous_root).is_err());
    let reset = reset_classic_hud(app.world_mut()).unwrap();
    assert_eq!(reset.removed_images, 13);
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
}

#[test]
fn normal_identity_and_epoch_lineage_distinguishes_rebind_from_changed_hand() {
    if require_assets().is_none() {
        return;
    }
    let mut app = hud_app(true);
    let mut publisher = FramePublisher::new(SessionId::new(0), GenerationId::new(0));
    let (mut adapter, frames) = new_adapter();
    let (sealed, _) = sealed_hand(&mut publisher, 7, keys()[2]);
    let accepted = map_next(&mut adapter, &frames, sealed, status());
    let applied = apply_classic_hud_frame(app.world_mut(), accepted.clone()).unwrap();
    let old_root = applied.root.unwrap();

    let semantic = accepted.ui().clone();
    let bad_meta = ClassicHudFrameMeta::new(
        ViewSnapshotId::new(ViewSessionId(0), ViewGeneration(0), 2),
        ViewTick(99),
        accepted.meta().ui_revision(),
    )
    .unwrap();
    let bad = ClassicHudAcceptedFrame::new(
        bad_meta,
        status(),
        semantic,
        ClassicHudOpeningOffer::NotDisplayed,
    );
    let error =
        apply_classic_hud_frame(app.world_mut(), bad).expect_err("strict card/header fence");
    assert!(matches!(
        error,
        ClassicHudError::NormalOfferIdentity { field: "snapshot" }
    ));
    assert_eq!(root_count(app.world_mut()), 0);
    assert!(app.world().get_entity(old_root).is_err());

    let (seed, rebound_hand) = sealed_hand(&mut publisher, 7, keys()[2]);
    let initial_report = apply_classic_hud_frame(
        app.world_mut(),
        map_next(&mut adapter, &frames, seed, status()),
    )
    .expect("Normal root for publication recovery");
    let rebind_snapshot_seq = publisher.next_sequence().unwrap();
    let sealed_rebind = sealed_hand_at_sequence_and_revision(
        &mut publisher,
        rebound_hand.epoch().get() as u64,
        rebind_snapshot_seq,
        rebound_hand.identity().ui_revision(),
        keys()[2],
    )
    .0;
    let recovered = apply_classic_hud_frame(
        app.world_mut(),
        map_next(&mut adapter, &frames, sealed_rebind, status()),
    )
    .expect("valid same-hand publication rebind installs rather than faulting");
    assert!(recovered.meta.snapshot().seq > initial_report.meta.snapshot().seq);
    let scene = app
        .world()
        .resource::<ClassicHudRuntime>()
        .normal_offer_scene()
        .expect("recovered Normal scene remains installed");
    assert_eq!(
        scene.prepared().frame().identity().snapshot().seq,
        recovered.meta.snapshot().seq
    );
    assert_eq!(
        scene.prepared().frame().identity().tick().get(),
        recovered.meta.tick().0
    );
    assert_eq!(
        scene.prepared().frame().identity().ui_revision(),
        recovered.meta.ui_revision()
    );
    assert_eq!(scene.prepared().frame().epoch(), rebound_hand.epoch());
    assert!(d2s_client_api::normal_offer_hand_eq(
        scene.prepared().frame(),
        rebound_hand.as_ref(),
    ));
    assert_eq!(root_count(app.world_mut()), 1);
    assert_eq!(card_count(app.world_mut()), 3);
    assert!(
        app.world()
            .resource::<ClassicHudRuntime>()
            .last_error()
            .is_none()
    );
    assert_eq!(app.world().resource::<Assets<Image>>().len(), 13);

    let changed_third = NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth);
    let snapshot_seq = publisher.next_sequence().unwrap();
    let (changed_hand, _) =
        sealed_hand_at_sequence_and_revision(&mut publisher, 7, snapshot_seq, 8, changed_third);
    let changed = map_next(&mut adapter, &frames, changed_hand, status());
    let err = apply_classic_hud_frame(app.world_mut(), changed)
        .expect_err("reusing an epoch with a different hand is rejected");
    assert!(matches!(err, ClassicHudError::StaleNormalOfferEpoch { .. }));
    assert_eq!(root_count(app.world_mut()), 0);
}

fn assert_normal_anchor_positions(app: &mut App, anchor: ClassicHudOverlayAnchor) {
    // This is the ordinary Bevy world Transforms pipeline, not a GPU claim.
    app.update();
    let root = app
        .world()
        .resource::<ClassicHudRuntime>()
        .root_entity()
        .unwrap();
    let global = app.world().get::<GlobalTransform>(root).unwrap();
    assert_eq!(global.translation().to_array(), anchor.root_translation());
    assert_eq!(global.compute_transform().scale, Vec3::ONE);
    let world = app.world_mut();
    let mut icon_count = 0;
    for (icon, local, global) in world
        .query::<(&NormalOfferUiIcon, &Transform, &GlobalTransform)>()
        .iter(world)
    {
        let expected =
            classic_hud_world_translation(anchor, icon.rect(), local.translation.z).unwrap();
        assert_eq!(global.translation().to_array(), expected);
        assert_eq!(local.scale, Vec3::ONE);
        assert_eq!(global.compute_transform().scale, Vec3::ONE);
        // Local coordinates stay rect-derived. Applying x=19 again here would
        // be a double translation and cannot satisfy `expected`.
        assert_eq!(
            local.translation.x,
            expected[0] - anchor.root_translation()[0]
        );
        icon_count += 1;
    }
    assert_eq!(icon_count, 3);
}
