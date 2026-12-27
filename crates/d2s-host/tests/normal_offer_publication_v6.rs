//! Host publication tests for frame protocol v6 / UI schema v2 Normal offers.
//!
//! Every offer state is reached by real `d2s_sim::Game` ticks from the verified
//! Normal runtime bundle (no fabricated hand/published frame). These tests are
//! protocol/host presentation acceptance only; they do not claim renderer,
//! native GPU or platform acceptance.

use d2s_client_api as api;
use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_host::normal_offer_presentation::{
    NORMAL_OFFER_SOURCE_LOCALE, NormalOfferAuthorityCapture, NormalOfferNotPresentReason,
    NormalOfferPresentation, NormalOfferPresentationOutcome, NormalOfferSelectionRejection,
    SealedNormalOfferPresentation, bind_sealed_normal_offer, capture_normal_offer_authority,
    map_normal_offer_presentation, normal_offer_card_key_from_authority, normal_offer_source_key,
    normal_offer_source_text_roles, validate_normal_offer_selection_intent,
};
use d2s_host::{
    NormalAnimationFacts, NormalCommandAction, NormalCommandInput, NormalController,
    NormalInputOutcome, NormalInputRejectReason, NormalLiveInputReceiver, NormalOpeningOfferFacts,
    capture_normal_level_up_offer, normal_combat_status, publish_normal_presentation,
    publish_normal_presentation_with_combat_status,
};
use d2s_sim as sim;
use d2s_sim::game::{Game, LevelUpOffer, NormalGameInit, NormalStagedFixture, PlayState};
use d2s_sim::monster::{HealthHalf, MonsterId, MonsterKind};
use d2s_sim::normal_offers::{OfferCardApplication, OfferCardKey, OfferHand};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition};
use d2s_sim::skill_casts::{SkillKind, SkillRank};
use d2s_sim::{
    ClientCommand, CommandId, Health, SaveState, SessionId, SimEvent, Tick,
    TickOutcome as SimTickOutcome, UiRevision,
};

const SESSION: u64 = 42;
const GENERATION: u32 = 0;
const SEED: u32 = 0x1234_5678;

fn sim_session() -> SessionId {
    SessionId::new(SESSION).expect("safe session")
}

fn api_tick(raw: u64) -> api::Tick {
    api::Tick::new(raw)
}

fn content() -> ValidatedNormalContentBundle {
    normal_static_content().expect("verified normal runtime bundle")
}

fn staged_controller(seed: u32, fixture: NormalStagedFixture) -> NormalController {
    let content = content();
    let game = Game::new_normal_staged(
        NormalGameInit::new(
            sim_session(),
            sim::GenerationId::new(GENERATION),
            sim::RunSeed::new(seed),
        ),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game");
    NormalController::from_game(game).expect("fresh staged Normal host")
}

fn natural_five_spawns() -> Vec<d2s_sim::normal_world::StagedSpawnRequest> {
    vec![
        (1u32, 45, -6),
        (2, 45, 6),
        (3, 52, -3),
        (4, 52, 3),
        (5, 60, 0),
    ]
    .into_iter()
    .map(|(id, x, y)| {
        d2s_sim::normal_world::StagedSpawnRequest::new(
            MonsterId::new(id),
            MonsterKind::Fallen1,
            WorldPosition::from_units(x, y).expect("bounded spawn"),
            WorldFacing::WEST,
        )
    })
    .collect()
}

fn far_spawns() -> Vec<d2s_sim::normal_world::StagedSpawnRequest> {
    vec![d2s_sim::normal_world::StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 1000).expect("bounded far spawn"),
        WorldFacing::EAST,
    )]
}

fn spaced_fourteen_spawns() -> Vec<d2s_sim::normal_world::StagedSpawnRequest> {
    (1..=14u64)
        .map(|id| {
            let x = 60 + 76 * (id as i32 - 1);
            d2s_sim::normal_world::StagedSpawnRequest::new(
                MonsterId::new(id as u32),
                MonsterKind::Fallen1,
                WorldPosition::from_units(x, 0).expect("bounded spaced spawn"),
                WorldFacing::EAST,
            )
        })
        .collect()
}

fn step_to_normal_offer(host: &mut NormalController) -> OfferHand {
    for _ in 0..500 {
        match host.step_tick().expect("tick") {
            SimTickOutcome::Stepped(report) => match &report.post_state {
                PlayState::LevelUp(level) => {
                    assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
                    return host.view().offer_hand().expect("normal hand").clone();
                }
                PlayState::Playing => {}
                other => panic!("unexpected state {other:?}"),
            },
            SimTickOutcome::NoAdvance(other) => panic!("unexpected no-advance: {other:?}"),
        }
    }
    panic!("normal level-2 offer was not reached");
}

fn published_ui(frame: &api::PublishedFrame) -> Option<&api::UiSnapshot> {
    match frame.body() {
        api::FrameBody::Keyframe(keyframe) => Some(&keyframe.ui),
        api::FrameBody::Delta(delta) => delta.ui.as_ref(),
    }
}

fn ui_offer(ui: &api::UiSnapshot) -> &api::normal_offer::NormalOfferFrame {
    ui.normal_offer()
        .expect("checked UI")
        .expect("embedded NormalOffer")
}

fn seal_published(
    host: &NormalController,
    frame: &std::sync::Arc<api::PublishedFrame>,
) -> SealedNormalOfferPresentation {
    let view = host.view();
    let identity = api::normal_offer::NormalOfferIdentity::new(
        frame.snapshot(),
        frame.header().tick,
        view.ui_revision().get(),
    )
    .expect("identity from sealed frame/view");
    let presentation = match map_normal_offer_presentation(identity, &view)
        .expect("same-view mapping for sealed frame")
    {
        NormalOfferPresentationOutcome::Presentation(presentation) => *presentation,
        NormalOfferPresentationOutcome::NotNormalOffer(reason) => {
            panic!("expected normal offer presentation, got {reason:?}")
        }
    };
    bind_sealed_normal_offer(frame.clone(), presentation).expect("sealed frame binds checked offer")
}

fn supported_index(host: &NormalController) -> u8 {
    (0..3u8)
        .find(|index| {
            matches!(
                host.view().normal_offer_card_application(*index),
                Ok(OfferCardApplication::SupportedHeldSkillLevelTwo { .. })
            )
        })
        .expect("one supported held skill card")
}

fn unsupported_index(host: &NormalController) -> u8 {
    (0..3u8)
        .find(|index| {
            matches!(
                host.view().normal_offer_card_application(*index),
                Ok(OfferCardApplication::Unsupported(_))
            )
        })
        .expect("one unsupported offered card")
}

fn verify_offer_frame_and_source_text(
    host: &NormalController,
    offer: &api::normal_offer::NormalOfferFrame,
    presentation: &NormalOfferPresentation,
    hand: &OfferHand,
    opener: OpeningSkill,
    expected_held_description: &str,
) {
    let facts = presentation.facts();
    let frame = presentation.frame();
    assert_eq!(frame, offer);
    assert_eq!(offer.identity().session(), api::SessionId::new(SESSION));
    assert_eq!(
        offer.identity().generation(),
        api::GenerationId::new(GENERATION)
    );
    assert_eq!(
        offer.identity().tick(),
        api::Tick::new(host.view().tick().get())
    );
    assert_eq!(
        offer.identity().ui_revision(),
        host.view().ui_revision().get()
    );
    assert_eq!(offer.epoch().get(), hand.offer_epoch.get());
    assert_eq!(offer.opened_tick(), api_tick(hand.opened_tick.get()));
    assert_eq!(offer.offers().len(), 3);
    assert_eq!(offer.controls().skip_remaining(), 2);
    assert_eq!(offer.controls().skill_slots().held(), 1);
    assert_eq!(offer.controls().skill_slots().capacity(), 6);
    assert_eq!(offer.controls().passive_slots().held(), 0);
    assert_eq!(offer.controls().passive_slots().capacity(), 6);
    assert_eq!(
        offer.controls().reroll(),
        api::normal_offer::RerollUnavailable::CommandUnsupported
    );
    assert_eq!(
        offer.controls().banish(),
        api::normal_offer::BanishUnavailable::CommandUnsupported
    );
    assert_eq!(facts.session_id(), host.view().session_id());
    assert_eq!(facts.generation_id(), host.view().generation_id());
    assert_eq!(facts.authority_tick(), host.view().tick());
    assert_eq!(facts.ui_revision(), host.view().ui_revision());
    assert_eq!(facts.offer_epoch(), hand.offer_epoch);
    assert_eq!(facts.opened_tick(), hand.opened_tick);
    assert_eq!(facts.opener(), opener);
    assert_eq!(
        facts.status(),
        &normal_combat_status(&host.view()).expect("same-view bounded status")
    );
    assert_eq!(facts.status().progress().level(), 2);
    assert_eq!(facts.status().progress().total_xp(), 5);
    assert_eq!(facts.status().progress().pending_level_ups(), 0);

    let held_authority_key = OfferCardKey::parse(match opener {
        OpeningSkill::FireBolt => "skill:fireBolt",
        OpeningSkill::IceBolt => "skill:iceBolt",
        OpeningSkill::ChargedBolt => "skill:chargedBolt",
    })
    .expect("held key");
    let held_index = hand
        .offered_card_keys
        .iter()
        .position(|key| *key == held_authority_key)
        .expect("held opener card is offered");
    let mut selectable_count = 0usize;
    for (position, card) in offer.offers().iter().enumerate() {
        let authority_key = hand.offered_card_keys[position];
        let dto_key = normal_offer_card_key_from_authority(authority_key);
        let facts_card = &facts.cards()[position];
        assert_eq!(card.position().get(), position as u8);
        assert_eq!(card.key(), dto_key);
        assert_eq!(facts_card.position(), card.position());
        assert_eq!(facts_card.key(), dto_key);
        assert_eq!(facts_card.authority_key(), authority_key);
        assert_eq!(
            facts_card.authority_application(),
            host.view()
                .normal_offer_card_application(position as u8)
                .unwrap()
        );
        assert_eq!(card.application(), facts_card.application());
        assert_eq!(card.support(), facts_card.support());
        let source = match card.content() {
            api::normal_offer::NormalOfferCardContent::SourceBacked(text) => text,
            other => panic!("expected source-backed content, got {other:?}"),
        };
        let expected = normal_offer_source_text_roles(
            dto_key,
            card.ranks().target(),
            NORMAL_OFFER_SOURCE_LOCALE,
        )
        .expect("source roles");
        assert_eq!(source.title().text(), expected.title());
        assert_eq!(source.subtitle().text(), expected.subtitle());
        assert_eq!(source.brief().text(), expected.brief());
        assert_eq!(source.description().text(), expected.description());
        for (text, role) in [
            (
                source.title(),
                api::normal_offer::NormalOfferTextRole::Title,
            ),
            (
                source.subtitle(),
                api::normal_offer::NormalOfferTextRole::Subtitle,
            ),
            (
                source.brief(),
                api::normal_offer::NormalOfferTextRole::Brief,
            ),
            (
                source.description(),
                api::normal_offer::NormalOfferTextRole::Description,
            ),
        ] {
            assert_eq!(text.card_key(), dto_key);
            assert_eq!(text.role(), role);
            assert_eq!(text.target_rank(), card.ranks().target());
            assert_eq!(text.locale(), NORMAL_OFFER_SOURCE_LOCALE);
            assert_eq!(
                text.source_key(),
                normal_offer_source_key(facts_card.provenance(), role)
            );
        }
        if position == held_index {
            assert_eq!(card.ranks().current(), 1);
            assert_eq!(card.ranks().target(), 2);
            assert_eq!(card.ranks().max(), 8);
            assert_eq!(source.subtitle().text(), "Level 1 to 2");
            assert_eq!(source.brief().text(), "Level 2");
            if opener == OpeningSkill::ChargedBolt {
                assert_eq!(
                    card.support(),
                    api::normal_offer::NormalOfferCardSupport::Unsupported(
                        api::normal_offer::NormalOfferCardUnsupported::Catalog(
                            api::normal_offer::NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                        )
                    )
                );
                assert!(matches!(
                    card.application(),
                    api::normal_offer::NormalOfferApplication::Unsupported(_)
                ));
                assert!(!card.selectable());
            } else {
                selectable_count += 1;
                assert_eq!(
                    card.support(),
                    api::normal_offer::NormalOfferCardSupport::Selectable
                );
                assert!(matches!(
                    card.application(),
                    api::normal_offer::NormalOfferApplication::SupportedHeldSkillLevelTwo { .. }
                ));
                assert_eq!(source.description().text(), expected_held_description);
            }
        } else {
            assert_eq!(card.ranks().current(), 0);
            assert_eq!(card.ranks().target(), 1);
            assert_eq!(card.ranks().max(), dto_key.expected_max_rank());
            assert!(!card.selectable());
            assert!(matches!(
                card.application(),
                api::normal_offer::NormalOfferApplication::Unsupported(_)
            ));
        }
    }
    if opener == OpeningSkill::ChargedBolt {
        assert_eq!(
            selectable_count, 0,
            "Charged Bolt has no selectable held upgrade"
        );
    } else {
        assert_eq!(
            selectable_count, 1,
            "exactly one selectable held Fire/Ice card"
        );
    }
    // Legacy read-only facts agree with the same-view authoritative hand.
    let legacy = capture_normal_level_up_offer(&host.view())
        .expect("legacy capture")
        .expect("offer displayed");
    assert_eq!(legacy.offer_epoch(), hand.offer_epoch);
    assert_eq!(legacy.opened_tick(), hand.opened_tick);
    assert_eq!(legacy.opener(), opener);
    assert_eq!(legacy.skip_remaining(), 2);
    assert_eq!(legacy.len(), 3);
}

fn assert_no_authority_drift(
    host: &NormalController,
    save: &SaveState<d2s_sim::SimSavePayload>,
    rng: &[sim::StreamSnapshot; 3],
    draws: u64,
    tick: Tick,
    revision: UiRevision,
) {
    assert_eq!(host.export_save().expect("save export"), *save);
    assert_eq!(host.view().rng_snapshots(), *rng);
    assert_eq!(host.view().gameplay_draws(), draws);
    assert_eq!(host.view().tick(), tick);
    assert_eq!(host.view().ui_revision(), revision);
}

#[test]
fn fire_and_ice_offers_publish_normal_offer_and_supported_pick_preserves_history() {
    for opener in [OpeningSkill::FireBolt, OpeningSkill::IceBolt] {
        let mut host = staged_controller(
            SEED,
            NormalStagedFixture::pinned_opening(opener, natural_five_spawns()),
        );
        let hand = step_to_normal_offer(&mut host);
        assert_eq!(
            hand.creation,
            sim::normal_offers::OfferCreationKind::NormalLevelUp
        );
        assert_eq!(hand.offer_epoch.get(), 1);
        assert_eq!(hand.opener, Some(opener));
        assert_eq!(
            host.view().normal_world().unwrap().pending_level_ups(),
            0,
            "pending is consumed at authoritative display, not at publication"
        );

        let save = host.export_save().expect("save before publish");
        let rng = host.view().rng_snapshots();
        let draws = host.view().gameplay_draws();
        let tick = host.view().tick();
        let revision = host.view().ui_revision();

        // Direct `publish_frame` path emits the sealed canonical NormalOffer.
        let frame = host
            .publish_frame(&NormalAnimationFacts::new())
            .expect("direct publish_frame emits NormalOffer");
        let header = frame.header();
        assert_eq!(header.schema, api::FRAME_SCHEMA_VERSION);
        assert_eq!(header.schema, 6);
        assert_eq!(header.snapshot.session, api::SessionId::new(SESSION));
        assert_eq!(
            header.snapshot.generation,
            api::GenerationId::new(GENERATION)
        );
        assert_eq!(header.snapshot.seq, 1);
        assert_eq!(header.tick, api_tick(tick.get()));
        assert_eq!(header.tick_duration, api::CANONICAL_TICK_DURATION);
        assert!(frame.is_keyframe());
        let ui = published_ui(&frame).expect("keyframe carries complete UI");
        assert_eq!(ui.schema, api::UI_SCHEMA_VERSION);
        assert_eq!(ui.schema, 2);
        assert_eq!(ui.revision, revision.get());
        assert_eq!(ui_offer(ui).identity().snapshot().seq, 1);
        assert_eq!(ui_offer(ui).identity().tick(), api_tick(tick.get()));
        assert_eq!(ui_offer(ui).identity().ui_revision(), revision.get());
        assert_eq!(ui_offer(ui).epoch().get(), 1);
        assert_eq!(ui_offer(ui).offers().len(), 3);

        let sealed = seal_published(&host, &frame);
        assert_eq!(sealed.snapshot(), frame.snapshot());
        assert_eq!(sealed.tick(), frame.header().tick);
        assert_eq!(sealed.ui_revision(), revision.get());
        assert_eq!(sealed.offer(), ui_offer(ui));
        let expected_held_description = match opener {
            OpeningSkill::FireBolt => "Fires 1 bolt at the nearest monsters for 25 damage.",
            OpeningSkill::IceBolt => {
                "Fires 1 bolt of ice that pierces 1 and chills, for 21 damage."
            }
            OpeningSkill::ChargedBolt => unreachable!(),
        };
        verify_offer_frame_and_source_text(
            &host,
            ui_offer(ui),
            sealed.presentation(),
            &hand,
            opener,
            expected_held_description,
        );
        assert_no_authority_drift(&host, &save, &rng, draws, tick, revision);
        assert_eq!(host.view().normal_world().unwrap().pending_level_ups(), 0);
        assert!(host.view().offer_hand().is_some());
        assert!(matches!(host.view().state(), PlayState::LevelUp(_)));

        // Cold compatible cursor reads the keyframe directly and sees NormalOffer.
        let mut cursor = api::FrameCursor::new();
        let receipt = cursor
            .apply(frame.clone())
            .expect("cold cursor applies keyframe");
        assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
        assert_eq!(cursor.snapshot(), Some(frame.snapshot()));
        assert_eq!(cursor.ui(), Some(ui));
        assert_eq!(
            cursor.ui().unwrap().normal_offer().unwrap().unwrap(),
            ui_offer(ui)
        );
        let cursor_offer = cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .clone();

        // Re-publishing the unchanged hand emits delta.ui None and preserves the
        // exact accepted UI (no identity/epoch/revision fabrication).
        let repeat = host
            .publish_frame(&NormalAnimationFacts::new())
            .expect("unchanged hand republishes without fabricating identity");
        assert_eq!(repeat.header().snapshot.seq, 2);
        assert_eq!(repeat.header().tick, api_tick(tick.get()));
        assert!(!repeat.is_keyframe());
        let api::FrameBody::Delta(repeat_delta) = repeat.body() else {
            panic!("expected delta for unchanged hand");
        };
        assert!(repeat_delta.ui.is_none());
        let repeat_receipt = cursor
            .apply(repeat.clone())
            .expect("delta.ui None applies to compatible cursor");
        assert_eq!(repeat_receipt.outcome, api::ApplyOutcome::DeltaApplied);
        assert_eq!(cursor.ui(), Some(ui));
        assert_eq!(cursor.ui().unwrap().revision, revision.get());
        assert_eq!(
            cursor.ui().unwrap().normal_offer().unwrap().unwrap(),
            &cursor_offer
        );
        assert_no_authority_drift(&host, &save, &rng, draws, tick, revision);

        // Forced keyframe recovery carries the exact same hand bound current to
        // the new keyframe sequence at the same revision and epoch.
        host.request_keyframe();
        let forced = host
            .publish_frame(&NormalAnimationFacts::new())
            .expect("forced keyframe recovery publishes");
        assert!(forced.is_keyframe());
        assert_eq!(forced.header().snapshot.seq, 3);
        assert_eq!(forced.header().tick, api_tick(tick.get()));
        let forced_ui = published_ui(&forced).expect("forced keyframe UI");
        let forced_offer = ui_offer(forced_ui);
        assert_eq!(forced_offer.identity().snapshot().seq, 3);
        assert_eq!(forced_offer.identity().tick(), api_tick(tick.get()));
        assert_eq!(forced_offer.identity().ui_revision(), revision.get());
        assert_eq!(forced_ui.revision, revision.get());
        assert_eq!(forced_offer.epoch().get(), 1);
        assert!(api::normal_offer::normal_offer_hand_eq(
            forced_offer,
            &cursor_offer
        ));
        let forced_sealed = seal_published(&host, &forced);
        assert_eq!(forced_sealed.offer(), forced_offer);
        let forced_receipt = cursor
            .apply(forced.clone())
            .expect("forced keyframe applies to compatible cursor");
        assert_eq!(forced_receipt.outcome, api::ApplyOutcome::KeyframeApplied);
        assert_eq!(cursor.ui(), Some(forced_ui));
        assert_eq!(cursor.ui().unwrap().revision, revision.get());
        assert_eq!(
            cursor
                .ui()
                .unwrap()
                .normal_offer()
                .unwrap()
                .unwrap()
                .identity()
                .snapshot()
                .seq,
            3
        );
        assert_eq!(
            cursor
                .ui()
                .unwrap()
                .normal_offer()
                .unwrap()
                .unwrap()
                .epoch()
                .get(),
            1
        );
        assert_no_authority_drift(&host, &save, &rng, draws, tick, revision);

        // Intent guards over the sealed presentation: supported held Fire/Ice
        // card produces the canonical host action; unsupported card is never
        // selectable and typed rejection mutates nothing.
        let supported = supported_index(&host);
        let supported_key =
            normal_offer_card_key_from_authority(hand.offered_card_keys[usize::from(supported)]);
        let unsupported = unsupported_index(&host);
        let unsupported_key =
            normal_offer_card_key_from_authority(hand.offered_card_keys[usize::from(unsupported)]);
        let unsupported_intent = api::normal_offer::NormalOfferSelectionIntent::new(
            forced_sealed.offer().epoch(),
            api::normal_offer::NormalOfferPosition::try_new(unsupported).unwrap(),
            unsupported_key,
            revision.get(),
        )
        .expect("intent shape");
        assert_eq!(
            forced_sealed
                .offer()
                .selection_intent_at(unsupported, unsupported_key)
                .unwrap_err(),
            api::normal_offer::NormalOfferSelectionError::CardNotSelectable {
                position: api::normal_offer::NormalOfferPosition::try_new(unsupported).unwrap(),
                key: unsupported_key,
            }
        );
        assert_eq!(
            validate_normal_offer_selection_intent(
                forced_sealed.presentation(),
                &unsupported_intent,
                &host.view(),
            )
            .unwrap_err(),
            NormalOfferSelectionRejection::Selection(
                api::normal_offer::NormalOfferSelectionError::CardNotSelectable {
                    position: api::normal_offer::NormalOfferPosition::try_new(unsupported).unwrap(),
                    key: unsupported_key,
                }
            )
        );
        assert_no_authority_drift(&host, &save, &rng, draws, tick, revision);

        let pick_intent = forced_sealed
            .offer()
            .selection_intent_at(supported, supported_key)
            .expect("supported card selectable");
        let request = validate_normal_offer_selection_intent(
            forced_sealed.presentation(),
            &pick_intent,
            &host.view(),
        )
        .expect("valid pick request against current view");
        assert_eq!(
            request.command_action(),
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: hand.offer_epoch,
                index: supported,
                expected_card_key: hand.offered_card_keys[usize::from(supported)],
            }
        );
        let cooldown_before = host
            .view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(match opener {
                OpeningSkill::FireBolt => SkillKind::FireBolt,
                OpeningSkill::IceBolt => SkillKind::IceBolt,
                OpeningSkill::ChargedBolt => unreachable!(),
            })
            .remaining_units();
        let mut receiver = NormalLiveInputReceiver::new();
        receiver
            .try_enqueue(request.to_command_input(CommandId::new(900).unwrap()))
            .expect("queue pick");
        let NormalInputOutcome::Commands(receipt) = receiver.commit(&mut host).expect("admit pick")
        else {
            panic!("pick admitted");
        };
        assert_eq!(receipt.admitted, vec![CommandId::new(900).unwrap()]);
        assert_eq!(host.view().pending_command_count(), 1);
        let between = host
            .apply_between_tick_commands()
            .expect("between-tick supported pick applies");
        assert_eq!(between.tick, tick);
        assert!(matches!(between.state, PlayState::Playing));
        assert!(between.events.iter().any(|event| matches!(
            event,
            SimEvent::CardPicked { card, index }
                if *index == supported && card.skill == opener && card.level == 2
        )));
        // Supported rank upgrade preserves the existing raw cooldown, consumes
        // no RNG/draw/tick and closes the immutable hand.
        {
            let view = host.view();
            let world = view.normal_world().unwrap();
            let kind = match opener {
                OpeningSkill::FireBolt => SkillKind::FireBolt,
                OpeningSkill::IceBolt => SkillKind::IceBolt,
                OpeningSkill::ChargedBolt => unreachable!(),
            };
            assert_eq!(
                world.skills().rank_of_skill(kind),
                Some(SkillRank::LEVEL_TWO)
            );
            assert_eq!(
                world.skills().cooldown(kind).remaining_units(),
                cooldown_before
            );
            assert_eq!(world.pending_level_ups(), 0);
            assert!(view.offer_hand().is_none());
            assert_eq!(
                view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
                2
            );
            assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
            assert_eq!(view.state(), &PlayState::Playing);
        }
        // The supported pick preserves RNG/draw/tick (authority changes only the
        // selected rank/cooldown-preserving card and command ledger).
        assert_eq!(host.view().rng_snapshots(), rng);
        assert_eq!(host.view().gameplay_draws(), draws);
        assert_eq!(host.view().tick(), tick);

        // Old sealed offer intent is stale after closure; new HUD frame publishes.
        assert!(matches!(
            validate_normal_offer_selection_intent(
                forced_sealed.presentation(),
                &pick_intent,
                &host.view(),
            )
            .unwrap_err(),
            NormalOfferSelectionRejection::NotNormalOffer(NormalOfferNotPresentReason::Playing)
                | NormalOfferSelectionRejection::StaleUiRevision { .. }
        ));
        let hud_step = publish_normal_presentation(&mut host)
            .expect("post-pick HUD publishes through paired factory");
        assert_eq!(
            hud_step.opening_offer(),
            &NormalOpeningOfferFacts::NotDisplayed
        );
        assert!(hud_step.opening_choices().is_none());
        assert!(hud_step.sealed_normal_offer().is_none());
        let hud_ui = published_ui(hud_step.frame()).expect("post-pick frame UI");
        assert!(matches!(hud_ui.screen, api::UiScreen::Hud(_)));
        assert_eq!(hud_ui.revision, host.view().ui_revision().get());
        cursor
            .apply(hud_step.frame().clone())
            .expect("HUD frame applies to compatible cursor");
        assert!(matches!(cursor.ui().unwrap().screen, api::UiScreen::Hud(_)));
        assert_eq!(host.view().tick(), tick);
    }
}

#[test]
fn charged_offer_is_visible_unsupported_and_companion_publishes_same_view_status() {
    let mut host = staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::ChargedBolt, natural_five_spawns()),
    );
    let hand = step_to_normal_offer(&mut host);
    assert_eq!(hand.opener, Some(OpeningSkill::ChargedBolt));
    assert_eq!(host.view().normal_world().unwrap().pending_level_ups(), 0);
    let save = host.export_save().expect("save");
    let rng = host.view().rng_snapshots();
    let draws = host.view().gameplay_draws();
    let tick = host.view().tick();
    let revision = host.view().ui_revision();

    let companion = publish_normal_presentation_with_combat_status(&mut host)
        .expect("bounded companion publishes sealed NormalOffer with same-view status");
    assert_eq!(companion.tick(), api_tick(tick.get()));
    assert_eq!(
        companion.presentation().opening_offer(),
        &NormalOpeningOfferFacts::NormalLevelUp
    );
    let sealed = companion
        .sealed_normal_offer()
        .expect("companion embeds current-bound sealed NormalOffer");
    let presentation = sealed.presentation();
    assert_eq!(companion.normal_offer(), Some(presentation));
    assert_eq!(
        companion.status(),
        &normal_combat_status(&host.view()).expect("same-view status")
    );
    assert_eq!(companion.status(), presentation.facts().status());
    let ui = published_ui(companion.frame()).expect("companion frame carries UI");
    let offer = ui_offer(ui);
    assert_eq!(offer, sealed.offer());
    assert_eq!(sealed.offer().epoch().get(), 1);
    assert_eq!(sealed.offer().offers().len(), 3);

    // Charged Bolt held card stays visible, targets rank 2 but is explicitly
    // unsupported (non-integer recharge) and never selectable; exact source text
    // contains no guessed recharge seconds/percentage.
    let held_index = hand
        .offered_card_keys
        .iter()
        .position(|key| key.canonical() == "skill:chargedBolt")
        .expect("charged held card");
    let held_card = &offer.offers()[held_index];
    assert_eq!(held_card.ranks().current(), 1);
    assert_eq!(held_card.ranks().target(), 2);
    assert_eq!(held_card.ranks().max(), 8);
    assert!(!held_card.selectable());
    assert_eq!(
        held_card.support(),
        api::normal_offer::NormalOfferCardSupport::Unsupported(
            api::normal_offer::NormalOfferCardUnsupported::Catalog(
                api::normal_offer::NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
            )
        )
    );
    let api::normal_offer::NormalOfferCardContent::SourceBacked(text) = held_card.content() else {
        panic!("source text");
    };
    assert_eq!(
        text.description().text(),
        "Fires 7 sparks of lightning for 12 damage each."
    );
    assert_eq!(text.subtitle().text(), "Level 1 to 2");
    assert_eq!(text.brief().text(), "Level 2");
    assert!(!text.description().text().contains("recharge"));
    assert_eq!(
        offer
            .selection_intent_at(held_index as u8, held_card.key())
            .unwrap_err(),
        api::normal_offer::NormalOfferSelectionError::CardNotSelectable {
            position: api::normal_offer::NormalOfferPosition::try_new(held_index as u8).unwrap(),
            key: held_card.key(),
        }
    );
    verify_offer_frame_and_source_text(
        &host,
        offer,
        presentation,
        &hand,
        OpeningSkill::ChargedBolt,
        "",
    );
    assert_no_authority_drift(&host, &save, &rng, draws, tick, revision);
    assert!(host.view().offer_hand().is_some());
    assert!(matches!(host.view().state(), PlayState::LevelUp(_)));
}

fn admit_pick(host: &mut NormalController, id_raw: u64, index: u8) {
    let seq = host
        .view()
        .next_expected_seq()
        .expect("next expected sequence");
    let envelope = host
        .command_envelope(
            CommandId::new(id_raw).unwrap(),
            seq,
            Some(host.view().ui_revision().get()),
            ClientCommand::PickCard { index },
        )
        .expect("pick envelope");
    host.apply_commands(vec![envelope]).expect("pick admission");
    host.apply_between_tick_commands()
        .expect("between-tick pick applies");
}

#[test]
fn worldless_opening_paused_legacy_and_dead_offer_refusals_are_explicit() {
    let content = content();
    // World-less Normal movement slice has no bounded offer and publishes no
    // NormalOffer UI.
    let mut worldless = NormalController::new(
        NormalGameInit::fresh_start(SEED, sim_session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("movement-only host");
    assert!(matches!(
        capture_normal_offer_authority(&worldless.view()).unwrap(),
        NormalOfferAuthorityCapture::NotNormalOffer(
            NormalOfferNotPresentReason::WorldlessNoNormalOffer
        )
    ));
    let worldless_step =
        publish_normal_presentation(&mut worldless).expect("world-less HUD publishes");
    assert!(worldless_step.sealed_normal_offer().is_none());
    assert!(matches!(
        published_ui(worldless_step.frame()).unwrap().screen,
        api::UiScreen::Hud(_)
    ));
    assert_eq!(
        capture_normal_level_up_offer(&worldless.view()).unwrap(),
        None
    );
    assert_eq!(worldless.view().offer_hand(), None);

    // Paused Playing state publishes its Pause screen, never NormalOffer.
    let mut paused = staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, far_spawns()),
    );
    assert!(matches!(
        capture_normal_offer_authority(&paused.view()).unwrap(),
        NormalOfferAuthorityCapture::NotNormalOffer(NormalOfferNotPresentReason::Playing)
    ));
    let _ = paused.pause().expect("pause playing state");
    assert!(matches!(
        capture_normal_offer_authority(&paused.view()).unwrap(),
        NormalOfferAuthorityCapture::NotNormalOffer(NormalOfferNotPresentReason::Paused)
    ));
    let paused_step = publish_normal_presentation(&mut paused).expect("Pause publishes");
    assert!(paused_step.sealed_normal_offer().is_none());
    assert!(matches!(
        paused_step.opening_offer(),
        NormalOpeningOfferFacts::NotDisplayed
    ));
    assert_eq!(
        published_ui(paused_step.frame()).unwrap().screen,
        api::UiScreen::Pause
    );

    // Canonical opening first-pick keeps its exact UiScreen::LevelUp cards and
    // is never mapped or bound as a normal offer.
    let mut opening = staged_controller(
        SEED,
        NormalStagedFixture::canonical_first_hand(far_spawns()),
    );
    loop {
        match opening.step_tick().expect("tick") {
            SimTickOutcome::Stepped(report) => match &report.post_state {
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick => break,
                PlayState::Playing => {}
                other => panic!("unexpected opening state {other:?}"),
            },
            SimTickOutcome::NoAdvance(other) => panic!("unexpected no-advance {other:?}"),
        }
    }
    assert!(matches!(
        capture_normal_offer_authority(&opening.view()).unwrap(),
        NormalOfferAuthorityCapture::NotNormalOffer(
            NormalOfferNotPresentReason::OpeningFirstPickPreserved
        )
    ));
    let opening_published = publish_normal_presentation(&mut opening).expect("opening publishes");
    assert!(opening_published.sealed_normal_offer().is_none());
    assert!(opening_published.normal_offer().is_none());
    assert!(matches!(
        opening_published.opening_offer(),
        NormalOpeningOfferFacts::OpeningFirstPick(_)
    ));
    let opening_ui = published_ui(opening_published.frame()).expect("opening UI");
    assert!(
        opening_ui
            .normal_offer()
            .expect("checked opening")
            .is_none()
    );
    let api::UiScreen::LevelUp(level_ui) = &opening_ui.screen else {
        panic!("opening first pick remains UiScreen::LevelUp");
    };
    assert!(!level_ui.offers.is_empty());

    // Legacy UnsupportedNonOpeningLevelUp: after the supported rank-2 pick and
    // level-3 pending, publication keeps its explicit empty LevelUp screen and
    // legacy sidecar; pending is never consumed and skip/pick stay rejected.
    let mut legacy_host = staged_controller(
        3,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, spaced_fourteen_spawns()),
    );
    let _first_hand = step_to_normal_offer(&mut legacy_host);
    let _first_step = publish_normal_presentation(&mut legacy_host)
        .expect("first normal offer publishes before legacy branch");
    let first_index = supported_index(&legacy_host);
    admit_pick(&mut legacy_host, 2, first_index);
    let mut moved = false;
    for _ in 0..600 {
        if matches!(legacy_host.view().state(), PlayState::Playing) && !moved {
            let all_dead = legacy_host.view().normal_world().is_some_and(|world| {
                world
                    .actors()
                    .iter()
                    .all(|actor| !actor.health().is_alive())
            });
            if all_dead {
                let seq = legacy_host
                    .view()
                    .next_expected_seq()
                    .expect("next expected sequence");
                let move_envelope = legacy_host
                    .command_envelope(
                        CommandId::new(3).unwrap(),
                        seq,
                        Some(legacy_host.view().ui_revision().get()),
                        ClientCommand::move_direction(65_536, 0).expect("east"),
                    )
                    .expect("move envelope");
                legacy_host
                    .apply_commands(vec![move_envelope])
                    .expect("move admission");
                moved = true;
            }
        }
        legacy_host.step_tick().expect("legacy tick");
        if matches!(
            legacy_host.view().state(),
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
        ) {
            break;
        }
    }
    assert!(moved, "legacy branch required real movement to collect XP");
    assert!(matches!(
        legacy_host.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
    ));
    assert!(matches!(
        capture_normal_offer_authority(&legacy_host.view()).unwrap(),
        NormalOfferAuthorityCapture::NotNormalOffer(
            NormalOfferNotPresentReason::LegacyUnsupportedNonOpeningLevelUp
        )
    ));
    let legacy_save = legacy_host.export_save().expect("legacy save");
    let legacy_rng = legacy_host.view().rng_snapshots();
    let legacy_step = publish_normal_presentation(&mut legacy_host)
        .expect("legacy unsupported screen still publishes explicitly");
    assert!(legacy_step.sealed_normal_offer().is_none());
    assert!(legacy_step.normal_offer().is_none());
    assert_eq!(
        legacy_step.opening_offer(),
        &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
    );
    let legacy_ui = published_ui(legacy_step.frame()).expect("legacy frame UI");
    let api::UiScreen::LevelUp(legacy_level_up) = &legacy_ui.screen else {
        panic!("legacy branch displays UiScreen::LevelUp");
    };
    assert!(legacy_level_up.offers.is_empty());
    assert_eq!(legacy_host.export_save().expect("legacy save"), legacy_save);
    assert_eq!(legacy_host.view().rng_snapshots(), legacy_rng);
    assert_eq!(
        legacy_host
            .view()
            .normal_world()
            .unwrap()
            .pending_level_ups(),
        1,
        "legacy pending is never consumed"
    );
    assert_eq!(
        legacy_host
            .view()
            .normal_offer_runtime()
            .unwrap()
            .skip_remaining,
        2
    );
    let mut legacy_receiver = NormalLiveInputReceiver::new();
    let rev = UiRevision::new(legacy_host.view().ui_revision().get()).unwrap();
    legacy_receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            CommandId::new(30).unwrap(),
            rev,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
            },
        ))
        .unwrap();
    assert_eq!(
        legacy_receiver.commit(&mut legacy_host).unwrap_err(),
        d2s_host::NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::UnsupportedNonOpeningOffer,
        }
    );
    assert_eq!(legacy_host.export_save().expect("legacy save"), legacy_save);
    assert_eq!(
        legacy_host
            .view()
            .normal_world()
            .unwrap()
            .pending_level_ups(),
        1
    );

    // A dead bounded-world Normal save cannot hold a level-up offer: the
    // authority loader rejects that impossible dead+offer shape explicitly, so
    // no dead-hero offer state can reach host publication. A valid dead bounded
    // world (movement/play state) is mapped as NotNormalOffer(HeroDead) and never
    // becomes a NormalOffer frame.
    let mut offer_host = staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    );
    let _dead_hand = step_to_normal_offer(&mut offer_host);
    let (header, mut payload) = offer_host.export_save().expect("offer save").into_parts();
    let max_half = payload
        .normal_world
        .as_ref()
        .expect("staged world save")
        .world
        .hero_health
        .max();
    payload
        .normal_world
        .as_mut()
        .expect("staged world save")
        .world
        .hero_health = HealthHalf::from_parts(0, max_half).expect("dead world health shape");
    let max_shown = max_half / 2;
    let mut dead_health = Health::full(max_shown).unwrap();
    dead_health.apply_damage(max_shown);
    assert_eq!(dead_health.current(), 0);
    payload.hero.health = dead_health;
    let dead_offer_save = SaveState::new(header, payload);
    assert_eq!(
        Game::load_normal_staged_save(
            dead_offer_save,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
        .unwrap_err(),
        sim::SaveError::InvalidPayload {
            reason: "dead normal world cannot hold a level-up offer",
        }
    );

    // Reach a valid dead bounded world (Playing, dead hero) through a real staged
    // save and verify the same-view mapping refuses a normal offer with HeroDead.
    let mut playing_host = staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, far_spawns()),
    );
    let step = playing_host.step_tick().expect("one playing tick");
    assert!(matches!(step, SimTickOutcome::Stepped(_)));
    assert!(matches!(playing_host.view().state(), PlayState::Playing));
    let (header, mut payload) = playing_host
        .export_save()
        .expect("playing save")
        .into_parts();
    let max_half = payload
        .normal_world
        .as_ref()
        .expect("staged world save")
        .world
        .hero_health
        .max();
    payload
        .normal_world
        .as_mut()
        .expect("staged world save")
        .world
        .hero_health = HealthHalf::from_parts(0, max_half).expect("dead world health shape");
    let max_shown = max_half / 2;
    let mut dead_health = Health::full(max_shown).unwrap();
    dead_health.apply_damage(max_shown);
    payload.hero.health = dead_health;
    let dead_playing_save = SaveState::new(header, payload);
    let dead_playing_game = Game::load_normal_staged_save(
        dead_playing_save,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("dead Playing world save decodes");
    assert!(
        !dead_playing_game
            .view()
            .normal_world()
            .unwrap()
            .hero_health()
            .is_alive()
    );
    match map_normal_offer_presentation(
        api::normal_offer::NormalOfferIdentity::new(
            api::SnapshotId::new(
                api::SessionId::new(SESSION),
                api::GenerationId::new(GENERATION),
                1,
            ),
            api::Tick::new(dead_playing_game.view().tick().get()),
            dead_playing_game.view().ui_revision().get(),
        )
        .unwrap(),
        &dead_playing_game.view(),
    )
    .unwrap()
    {
        NormalOfferPresentationOutcome::NotNormalOffer(reason) => {
            assert_eq!(reason, NormalOfferNotPresentReason::HeroDead)
        }
        NormalOfferPresentationOutcome::Presentation(_) => {
            panic!("dead bounded world must not map a normal offer")
        }
    }
    // A host at a dead Playing world publishes a truthful zero-life HUD, never
    // NormalOffer; the mapper guard rejects any stale offer attempt on that view.
    let mut dead_checkpoint_host = staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, far_spawns()),
    );
    let _ = dead_checkpoint_host
        .publish_frame(&NormalAnimationFacts::new())
        .expect("tick-0 HUD checkpoint frame");
    let checkpoint = dead_checkpoint_host
        .export_presentation_checkpoint()
        .expect("pre-save checkpoint");
    let dead_playing_save = dead_playing_game.export_save().expect("dead playing save");
    let dead_bundle =
        d2s_host::NormalSaveBundle::new(dead_playing_save, checkpoint).expect("structural pairing");
    let mut dead_cursor = api::FrameCursor::new();
    let mut dead_host = NormalController::load_normal_staged_save_resuming_cursor(
        dead_bundle,
        &mut dead_cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("valid dead Playing world loads");
    let dead_step = publish_normal_presentation(&mut dead_host)
        .expect("dead Playing world publishes truthful HUD");
    assert!(dead_step.sealed_normal_offer().is_none());
    assert!(matches!(
        dead_step.opening_offer(),
        NormalOpeningOfferFacts::NotDisplayed
    ));
    let dead_ui = published_ui(dead_step.frame()).expect("dead HUD UI");
    let api::UiScreen::Hud(dead_hud) = &dead_ui.screen else {
        panic!("dead Playing world publishes HUD");
    };
    assert_eq!(dead_hud.life, 0);
    assert!(dead_ui.normal_offer().expect("checked UI").is_none());
    dead_cursor
        .apply(dead_step.frame().clone())
        .expect("dead HUD frame applies to resumed cursor");
    assert!(matches!(
        dead_cursor.ui().unwrap().screen,
        api::UiScreen::Hud(_)
    ));
}
