//! Contract tests for the paired Normal live-presentation factory.
//!
//! Every controller is built from the compiled-in verified Normal runtime
//! bundle and real public `d2s_sim::Game` constructors/commands; no synthetic
//! controller is converted into Normal, no test fabricates sealed frames or
//! mutates a UI revision to mimic an opening pick, and no test relies on Bevy.

use d2s_client_api as api;
use d2s_content::normal_runtime::normal_static_content;
use d2s_host::normal_offer_presentation::{
    NORMAL_OFFER_SOURCE_LOCALE, normal_offer_card_key_from_authority, normal_offer_source_key,
    normal_offer_source_text_roles,
};
use d2s_host::{
    NormalActorAttackBoundary, NormalAnimationFacts, NormalCommandAction, NormalCommandInput,
    NormalController, NormalHostError, NormalInputError, NormalInputRejectReason,
    NormalLiveInputReceiver, NormalOpeningOfferFacts, NormalPresentationStep,
    NormalStagedFixtureFacts, capture_normal_level_up_offer, hero_appearance,
    normal_actor_appearance, normal_combat_status, opening_skill_description_text_id,
    opening_skill_title_text_id, opening_skill_visual_id, publish_normal_presentation,
    publish_normal_presentation_with_combat_status,
};
use d2s_sim as sim;
use d2s_sim::game::{
    Game, GameInit, GameModeKind, LevelUpOffer, NormalFixtureOpening, NormalGameInit,
    NormalStagedFixture, PlayState, SimError, TickOutcome,
};
use d2s_sim::monster::{MonsterId, MonsterKind, MonsterMode};
use d2s_sim::movement::{AnalogMagnitude, MotionStage};
use d2s_sim::normal_world::{
    NormalWorldActorAnimation, NormalWorldScenarioKind, StagedSpawnRequest,
};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition};
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, CommandId, CommandRejectKind, SimEvent, StepReport,
};

const SESSION: u64 = 42;
const GENERATION: u32 = 0;
const SEED: u32 = 0x1234_5678;

fn sim_session() -> sim::SessionId {
    sim::SessionId::new(SESSION).expect("safe session id")
}

fn sim_generation(raw: u32) -> sim::GenerationId {
    sim::GenerationId::new(raw)
}

fn sim_tick(raw: u64) -> sim::Tick {
    sim::Tick::new(raw).expect("safe tick")
}

fn api_tick(raw: u64) -> api::Tick {
    api::Tick::new(raw)
}

fn fallen_far() -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 1000).expect("bounded far spawn"),
        WorldFacing::EAST,
    )
}

fn staged_controller(
    session: u64,
    generation: u32,
    seed: u32,
    fixture: NormalStagedFixture,
) -> NormalController {
    let content = normal_static_content().expect("verified normal runtime bundle");
    let init = NormalGameInit::new(
        sim::SessionId::new(session).expect("safe session id"),
        sim_generation(generation),
        sim::RunSeed::new(seed),
    );
    let game = Game::new_normal_staged(
        init,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests");
    NormalController::from_game(game).expect("fresh staged Normal host")
}

fn pinned_far_host() -> NormalController {
    staged_controller(
        SESSION,
        GENERATION,
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, vec![fallen_far()]),
    )
}

fn canonical_first_hand_host() -> NormalController {
    staged_controller(
        SESSION,
        GENERATION,
        SEED,
        NormalStagedFixture::canonical_first_hand(vec![fallen_far()]),
    )
}

fn attack_host() -> NormalController {
    let spawn = StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Zombie1,
        WorldPosition::from_units(0, 25).expect("bounded melee contact spawn"),
        WorldFacing::NORTH,
    );
    staged_controller(
        SESSION,
        GENERATION,
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, vec![spawn]),
    )
}

fn step_once(host: &mut NormalController) -> StepReport {
    match host.step_tick().expect("tick execution") {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no_advance) => {
            panic!("expected Stepped, got {no_advance:?}");
        }
    }
}

fn admit_command(host: &mut NormalController, id_raw: u64, payload: ClientCommand) {
    let seq = host
        .view()
        .next_expected_seq()
        .expect("next sequence available");
    let expected = Some(host.view().ui_revision().get());
    let envelope = host
        .command_envelope(
            CommandId::new(id_raw).expect("safe command id"),
            seq,
            expected,
            payload,
        )
        .expect("command envelope");
    host.apply_commands(vec![envelope])
        .expect("command admission");
}

fn admit_pick_actual(host: &mut NormalController, id_raw: u64, index: u8) -> BetweenTickOutcome {
    let seq = host
        .view()
        .next_expected_seq()
        .expect("next sequence available");
    let expected = Some(host.view().ui_revision().get());
    let envelope = host
        .command_envelope(
            CommandId::new(id_raw).expect("safe command id"),
            seq,
            expected,
            ClientCommand::PickCard { index },
        )
        .expect("pick envelope");
    host.apply_commands(vec![envelope]).expect("pick admission");
    host.apply_between_tick_commands()
        .expect("between-tick pick application")
}

fn assert_no_known_animation(cursor: &api::FrameCursor) {
    for entity in cursor.entities() {
        assert!(
            !matches!(entity.animation, api::ClientAnimation::Known(_)),
            "empty animation facts must never publish Known animation for entity {:?}",
            entity.id
        );
    }
}

fn assert_hero_unavailable(cursor: &api::FrameCursor) {
    let hero = cursor.entities().next().expect("keyframe contains hero");
    assert_eq!(hero.appearance, hero_appearance());
    assert_eq!(
        hero.animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
}

fn assert_actor_unavailable(cursor: &api::FrameCursor, kind: MonsterKind) {
    let expected = normal_actor_appearance(kind).expect("bounded actor appearance");
    let actor = cursor
        .entities()
        .find(|entity| entity.appearance == expected)
        .expect("keyframe contains staged actor");
    assert_eq!(
        actor.animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
}

/// Publish one paired step, prove the factory did not mutate authoritative
/// state/RNG/save/UI/ledger, prove all paired identities correspond to the
/// sealed frame and controller metadata, apply the frame to `cursor`, and
/// verify the cursor UI revision and animation availability remain truthful.
fn paired_step(
    host: &mut NormalController,
    cursor: &mut api::FrameCursor,
    expected_seq: u64,
) -> NormalPresentationStep {
    let before_save = host.export_save().expect("save export");
    let before_rng = host.view().rng_snapshots();
    let before_draws = host.view().gameplay_draws();
    let before_tick = host.view().tick();
    let before_ui = host.view().ui_revision();
    let before_seq = host.view().next_expected_seq();

    let step = publish_normal_presentation(host).expect("paired normal presentation");
    assert_eq!(
        host.export_save().expect("save export"),
        before_save,
        "factory must not mutate authoritative save/ledger"
    );
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().ui_revision(), before_ui);
    assert_eq!(host.view().next_expected_seq(), before_seq);

    let frame = step.frame();
    assert_eq!(step.snapshot_seq(), expected_seq);
    assert!(step.snapshot_seq() > 0);
    assert_eq!(frame.header().snapshot.seq, expected_seq);
    assert_eq!(frame.header().snapshot, step.snapshot());
    assert_eq!(frame.header().tick, step.tick());
    assert_eq!(step.tick().get(), before_tick.get());
    assert_eq!(
        step.session(),
        api::SessionId::new(host.view().session_id().get())
    );
    assert_eq!(
        step.generation(),
        api::GenerationId::new(host.view().generation_id().get())
    );
    let meta = host.frame_meta().expect("controller frame metadata");
    assert_eq!(step.session(), meta.session);
    assert_eq!(step.generation(), meta.generation);
    assert_eq!(step.tick(), meta.tick);
    assert_eq!(frame.header().tick.get(), meta.tick.get());
    assert_eq!(frame.header().tick_duration, meta.tick_duration);
    let view_stage = host.view().normal().expect("normal state").movement.stage();
    assert_eq!(step.hero_motion().stage(), view_stage);
    step.validate_expected_identity(
        api::SnapshotId::new(step.session(), step.generation(), expected_seq),
        step.tick(),
    )
    .expect("expected identity matches");

    let previous_snapshot = cursor.snapshot();
    let receipt = cursor.apply(frame.clone()).expect("sealed frame applies");
    assert!(matches!(
        receipt.outcome,
        api::ApplyOutcome::KeyframeApplied | api::ApplyOutcome::DeltaApplied
    ));
    assert_eq!(cursor.snapshot(), Some(step.snapshot()));
    assert_ne!(cursor.snapshot(), previous_snapshot);
    assert_eq!(
        cursor.ui().expect("cursor UI").revision,
        host.view().ui_revision().get(),
        "published UI revision must match the authoritative view"
    );
    assert_no_known_animation(cursor);
    step
}

#[test]
fn canonical_first_hand_pair_tracks_opening_and_pick_without_time_or_rng() {
    let mut host = canonical_first_hand_host();
    let mut cursor = api::FrameCursor::new();

    // Tick 0: real canonical first-hand fixture with one far/safe Fallen, idle
    // motion, no opening offer yet (HUD), sealed keyframe hero/actor animation
    // stays explicitly unavailable.
    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert_eq!(initial.hero_motion().stage(), MotionStage::Idle);
    let fixture = initial.fixture().expect("actual staged fixture marker");
    assert_eq!(fixture.scenario(), NormalWorldScenarioKind::StagedFixture);
    assert!(fixture.staged_fixture());
    assert_eq!(fixture.opening(), NormalFixtureOpening::CanonicalFirstHand);
    assert_eq!(fixture.opening().pinned_skill(), None);
    assert!(initial.opening_choices().is_none());
    assert_eq!(
        initial.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert!(initial.frame().is_keyframe());
    assert_hero_unavailable(&cursor);
    assert_actor_unavailable(&cursor, MonsterKind::Fallen1);

    // First opening tick is exactly tick 1: the authoritative state opens the
    // canonical three-card OpeningFirstPick hand.
    let report = step_once(&mut host);
    assert_eq!(report.tick, sim_tick(1));
    let actual_cards = match host.view().state() {
        PlayState::LevelUp(level) => {
            assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
            level.cards.clone()
        }
        other => panic!("expected opening level-up state, got {other:?}"),
    };
    assert_eq!(actual_cards.len(), 3);

    let opening = paired_step(&mut host, &mut cursor, 2);
    assert_eq!(opening.tick(), api_tick(1));
    assert_eq!(opening.hero_motion().stage(), MotionStage::Idle);
    let fixture = opening.fixture().expect("staged fixture remains active");
    assert_eq!(fixture.opening(), NormalFixtureOpening::CanonicalFirstHand);
    let choices = opening
        .opening_choices()
        .expect("actual displayed opening choices");
    assert_eq!(
        opening.opening_offer(),
        &NormalOpeningOfferFacts::OpeningFirstPick(choices.clone())
    );
    assert_eq!(choices.len(), actual_cards.len());
    assert!(!choices.is_empty());

    // Sidecar opening cards correspond exactly to the authoritative cards and
    // actual displayed frame UI offers (actual skills, levels, order/indices).
    let ui = cursor.ui().expect("cursor UI");
    let api::UiScreen::LevelUp(level_ui) = &ui.screen else {
        panic!("expected displayed level-up screen, got {:?}", ui.screen);
    };
    assert_eq!(level_ui.offers.len(), choices.len());
    for (position, ((choice, card), offer)) in choices
        .choices()
        .iter()
        .zip(actual_cards.iter())
        .zip(level_ui.offers.iter())
        .enumerate()
    {
        assert_eq!(choice.index(), position as u8);
        assert_eq!(choice.skill(), card.skill);
        assert_eq!(choice.level(), card.level);
        assert_eq!(offer.visual, opening_skill_visual_id(card.skill));
        assert_eq!(offer.variant, u16::from(card.level));
        assert_eq!(offer.title, opening_skill_title_text_id(card.skill));
        assert_eq!(
            offer.description,
            opening_skill_description_text_id(card.skill)
        );
    }

    // Pick an actual received sidecar card index through the real public
    // command/admission path (guarded by the authoritative UI revision) and
    // resolve it between ticks. No time, RNG draw, cast/projectile or UI
    // revision mutation helper is fabricated.
    let chosen = *choices.choices().get(1).expect("middle offered card");
    assert_eq!(chosen.index(), 1);
    let before_pick_rng = host.view().rng_snapshots();
    let before_pick_draws = host.view().gameplay_draws();
    let before_pick_tick = host.view().tick();
    let before_pick_ui = host.view().ui_revision();
    let outcome = admit_pick_actual(&mut host, 100, chosen.index());
    assert_eq!(outcome.tick, sim_tick(1));
    assert_eq!(outcome.applied.len(), 1);
    assert!(outcome.ui_revision.get() > before_pick_ui.get());
    assert_eq!(host.view().tick(), before_pick_tick);
    assert_eq!(host.view().rng_snapshots(), before_pick_rng);
    assert_eq!(host.view().gameplay_draws(), before_pick_draws);
    assert_eq!(host.view().state(), &PlayState::Playing);
    assert_eq!(
        host.view()
            .hero()
            .action
            .as_ref()
            .map(|action| action.skill),
        Some(chosen.skill()),
        "the actual offered card became the selected skill without a cast"
    );
    assert!(
        host.view()
            .normal_world_view()
            .expect("active staged world")
            .projectiles
            .is_empty(),
        "level-up selection must not turn into a skill cast"
    );

    // Next paired step is still tick 1, now HUD, no opening choices, and the
    // cursor UI revision follows the authoritative HUD revision.
    let after_pick = paired_step(&mut host, &mut cursor, 3);
    assert_eq!(after_pick.tick(), api_tick(1));
    assert_eq!(after_pick.hero_motion().stage(), MotionStage::Idle);
    assert!(after_pick.opening_choices().is_none());
    assert_eq!(
        after_pick.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert_eq!(
        after_pick
            .fixture()
            .expect("fixture marker preserved")
            .opening(),
        NormalFixtureOpening::CanonicalFirstHand
    );
    let api::UiScreen::Hud(hud) = &cursor.ui().expect("cursor UI").screen else {
        panic!("pick must return the displayed UI to HUD");
    };
    assert_eq!(hud.elapsed_ticks, 1);
}

#[test]
fn paired_motion_stages_follow_real_controller_movement() {
    let mut host = pinned_far_host();
    let mut cursor = api::FrameCursor::new();

    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert_eq!(initial.hero_motion().stage(), MotionStage::Idle);
    let fixture = initial.fixture().expect("actual staged fixture marker");
    assert_eq!(fixture.scenario(), NormalWorldScenarioKind::StagedFixture);
    assert!(fixture.staged_fixture());
    assert_eq!(
        fixture.opening(),
        NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );
    assert!(initial.opening_choices().is_none());
    assert_eq!(
        initial.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert_hero_unavailable(&cursor);
    assert_actor_unavailable(&cursor, MonsterKind::Fallen1);

    // Direction stage.
    admit_command(
        &mut host,
        1,
        ClientCommand::move_direction(65_536, 0).expect("canonical east direction"),
    );
    assert_eq!(step_once(&mut host).tick, sim_tick(1));
    let direction = paired_step(&mut host, &mut cursor, 2);
    assert_eq!(direction.tick(), api_tick(1));
    assert_eq!(
        direction.hero_motion().stage(),
        MotionStage::Direction(WorldFacing::EAST)
    );
    assert_eq!(
        host.view()
            .normal()
            .expect("normal state")
            .movement
            .keyboard_direction(),
        Some(WorldFacing::EAST)
    );

    // Analog stage with preserved half-deflection magnitude.
    admit_command(
        &mut host,
        2,
        ClientCommand::move_analog(32_768, 0).expect("canonical half analog"),
    );
    assert_eq!(step_once(&mut host).tick, sim_tick(2));
    let analog = paired_step(&mut host, &mut cursor, 3);
    assert_eq!(analog.tick(), api_tick(2));
    assert_eq!(
        analog.hero_motion().stage(),
        MotionStage::Analog {
            direction: WorldFacing::EAST,
            magnitude: AnalogMagnitude::from_raw(32_768).expect("bounded half magnitude"),
        }
    );
    let (analog_direction, analog_magnitude) = host
        .view()
        .normal()
        .expect("normal state")
        .movement
        .analog()
        .expect("authoritative analog stage");
    assert_eq!(analog_direction, WorldFacing::EAST);
    assert_eq!(analog_magnitude.raw(), 32_768);

    // WalkTo stage with far canonical click target, persistent on the next
    // authoritative tick.
    let target = WorldPosition::from_units(1000, 0).expect("bounded far walk target");
    admit_command(
        &mut host,
        3,
        ClientCommand::walk_to(65_536_000, 0).expect("canonical far walk target"),
    );
    assert_eq!(step_once(&mut host).tick, sim_tick(3));
    let walk = paired_step(&mut host, &mut cursor, 4);
    assert_eq!(walk.tick(), api_tick(3));
    assert_eq!(walk.hero_motion().stage(), MotionStage::WalkTo(target));
    assert_eq!(step_once(&mut host).tick, sim_tick(4));
    let walk_persisted = paired_step(&mut host, &mut cursor, 5);
    assert_eq!(walk_persisted.tick(), api_tick(4));
    assert_eq!(
        walk_persisted.hero_motion().stage(),
        MotionStage::WalkTo(target),
        "the authoritative WalkTo stage persists across a KeepCurrent tick"
    );

    // Stop returns the hero stage to Idle; the paired facts follow it.
    admit_command(&mut host, 4, ClientCommand::StopMovement);
    assert_eq!(step_once(&mut host).tick, sim_tick(5));
    let idle = paired_step(&mut host, &mut cursor, 6);
    assert_eq!(idle.tick(), api_tick(5));
    assert_eq!(idle.hero_motion().stage(), MotionStage::Idle);
    assert_eq!(
        idle.fixture()
            .expect("fixture marker stays paired")
            .opening(),
        NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );
    assert!(idle.opening_choices().is_none());
    assert_eq!(idle.opening_offer(), &NormalOpeningOfferFacts::NotDisplayed);

    // Every cursor state still carries only explicit typed unavailability and
    // never a fabricated Known animation/fps/duration.
    assert_no_known_animation(&cursor);
    assert_hero_unavailable(&cursor);
}

#[test]
fn pause_resume_ui_revision_and_steps_stay_paired_without_auto_progress() {
    let mut host = pinned_far_host();
    let mut cursor = api::FrameCursor::new();
    let mut receiver = NormalLiveInputReceiver::new();

    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    let initial_ui = host.view().ui_revision();
    assert!(matches!(
        cursor.ui().expect("cursor UI").screen,
        api::UiScreen::Hud(_)
    ));
    let initial_health = host.view().hero().health.current();
    let initial_max_health = host.view().hero().health.max();

    // Pause bumps the authoritative UI revision without advancing time; the
    // paired frame carries that Pause screen/revision at the same tick.
    let paused = receiver.pause(&mut host).expect("host pause");
    assert_eq!(paused.tick, sim_tick(0));
    assert!(matches!(paused.state, PlayState::Paused));
    assert!(paused.ui_revision.get() > initial_ui.get());
    let paused_revision = paused.ui_revision;
    let paused_save = host.export_save().expect("paused save");
    let paused_step = paired_step(&mut host, &mut cursor, 2);
    assert_eq!(paused_step.tick(), api_tick(0));
    assert_eq!(paused_step.hero_motion().stage(), MotionStage::Idle);
    assert!(
        pause_step_fixture_is_pinned(&paused_step),
        "fixture marker must remain the actual pinned opening"
    );
    assert!(paused_step.opening_choices().is_none());
    assert_eq!(
        paused_step.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    let paused_ui = cursor.ui().expect("cursor UI");
    assert_eq!(paused_ui.revision, paused_revision.get());
    assert!(matches!(paused_ui.screen, api::UiScreen::Pause));

    // Direct step while paused is an accepted NoAdvance; repeated publication
    // stays at tick 0 with the same Pause UI revision and untouched save.
    let TickOutcome::NoAdvance(no_advance) = host.step_tick().expect("paused step") else {
        panic!("paused controller must not advance");
    };
    assert_eq!(no_advance.tick, sim_tick(0));
    assert_eq!(no_advance.ui_revision, paused_revision);
    assert_eq!(host.export_save().expect("paused save"), paused_save);
    let still_paused = paired_step(&mut host, &mut cursor, 3);
    assert_eq!(still_paused.tick(), api_tick(0));
    assert_eq!(
        cursor.ui().expect("cursor UI").revision,
        paused_revision.get()
    );
    assert!(matches!(
        cursor.ui().expect("cursor UI").screen,
        api::UiScreen::Pause
    ));
    assert_eq!(still_paused.hero_motion().stage(), MotionStage::Idle);

    // Resume bumps the UI revision back to HUD at the same tick; no time is
    // manufactured by the transition.
    let resumed = receiver.resume(&mut host).expect("host resume");
    assert_eq!(resumed.tick, sim_tick(0));
    assert!(matches!(resumed.state, PlayState::Playing));
    assert!(resumed.ui_revision.get() > paused_revision.get());
    let resumed_revision = resumed.ui_revision;
    let resumed_step = paired_step(&mut host, &mut cursor, 4);
    assert_eq!(resumed_step.tick(), api_tick(0));
    let resumed_ui = cursor.ui().expect("cursor UI");
    assert_eq!(resumed_ui.revision, resumed_revision.get());
    assert!(matches!(resumed_ui.screen, api::UiScreen::Hud(_)));
    assert!(pause_step_fixture_is_pinned(&resumed_step));

    // One explicit step advances time/tick by exactly one and pairs the HUD
    // revision/elapsed ticks with the header/sidecar tick; no automatic damage
    // or other lifecycle progress is invented.
    assert_eq!(step_once(&mut host).tick, sim_tick(1));
    let stepped = paired_step(&mut host, &mut cursor, 5);
    assert_eq!(stepped.tick(), api_tick(1));
    assert_eq!(stepped.frame().header().tick, api_tick(1));
    let ui = cursor.ui().expect("cursor UI");
    let api::UiScreen::Hud(hud) = &ui.screen else {
        panic!("resumed step must present HUD");
    };
    assert_eq!(hud.elapsed_ticks, 1);
    assert_eq!(hud.life, initial_health);
    assert_eq!(hud.max_life, initial_max_health);
    assert_eq!(host.view().hero().health.current(), initial_health);
    assert_eq!(host.view().hero().health.max(), initial_max_health);
    assert!(stepped.opening_choices().is_none());
    assert_eq!(
        stepped.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
}

fn pause_step_fixture_is_pinned(step: &NormalPresentationStep) -> bool {
    let fixture: NormalStagedFixtureFacts = step.fixture().expect("actual fixture marker");
    fixture.scenario() == NormalWorldScenarioKind::StagedFixture
        && fixture.staged_fixture()
        && fixture.opening() == NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
}

#[test]
fn movement_only_normal_has_no_staged_fixture_marker() {
    let content = normal_static_content().expect("verified normal runtime bundle");
    let mut host = NormalController::new(
        NormalGameInit::fresh_start(SEED, sim_session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("verified movement-only Normal host");
    let mut cursor = api::FrameCursor::new();

    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert!(initial.fixture().is_none());
    assert_eq!(initial.hero_motion().stage(), MotionStage::Idle);
    assert!(initial.opening_choices().is_none());
    assert_eq!(
        initial.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert_hero_unavailable(&cursor);

    // Movement-only Normal also opens the canonical first hand on tick 1; the
    // sidecar reports actual cards while still honestly reporting no staged
    // world fixture marker.
    assert_eq!(step_once(&mut host).tick, sim_tick(1));
    let opening = paired_step(&mut host, &mut cursor, 2);
    assert!(opening.fixture().is_none());
    let choices = opening
        .opening_choices()
        .expect("movement-only opening first pick");
    assert_eq!(choices.len(), 3);
    for (position, choice) in choices.choices().iter().enumerate() {
        assert_eq!(choice.index(), position as u8);
        assert_eq!(choice.level(), 1);
    }
    assert_eq!(
        opening.opening_offer(),
        &NormalOpeningOfferFacts::OpeningFirstPick(choices.clone())
    );
}

#[test]
fn opening_choice_indices_zero_and_two_pick_actual_sidecar_cards() {
    for (picked_index, expected_skill) in [
        (0usize, OpeningSkill::FireBolt),
        (2usize, OpeningSkill::IceBolt),
    ] {
        let mut host = canonical_first_hand_host();
        let mut cursor = api::FrameCursor::new();
        let _ = paired_step(&mut host, &mut cursor, 1);
        assert_eq!(step_once(&mut host).tick, sim_tick(1));
        let opening = paired_step(&mut host, &mut cursor, 2);
        let choices = opening
            .opening_choices()
            .expect("actual displayed opening choices");
        let chosen = choices.choices().get(picked_index).expect("offered index");
        assert_eq!(chosen.index(), picked_index as u8);
        assert_eq!(chosen.skill(), expected_skill);
        assert_eq!(chosen.level(), 1);
        let before_rng = host.view().rng_snapshots();
        let before_draws = host.view().gameplay_draws();
        let before_tick = host.view().tick();
        let before_ui = host.view().ui_revision();
        let outcome = admit_pick_actual(&mut host, 200 + picked_index as u64, chosen.index());
        assert_eq!(outcome.tick, sim_tick(1));
        assert_eq!(outcome.applied.len(), 1);
        assert!(outcome.ui_revision.get() > before_ui.get());
        assert_eq!(host.view().tick(), before_tick);
        assert_eq!(host.view().rng_snapshots(), before_rng);
        assert_eq!(host.view().gameplay_draws(), before_draws);
        assert_eq!(host.view().state(), &PlayState::Playing);
        assert_eq!(
            host.view()
                .hero()
                .action
                .as_ref()
                .map(|action| action.skill),
            Some(chosen.skill())
        );
        assert!(
            host.view()
                .normal_world_view()
                .expect("active staged world")
                .projectiles
                .is_empty()
        );
        let after = paired_step(&mut host, &mut cursor, 3);
        assert_eq!(
            after.opening_offer(),
            &NormalOpeningOfferFacts::NotDisplayed
        );
        assert!(after.opening_choices().is_none());
    }
}

fn natural_five_spawns() -> Vec<StagedSpawnRequest> {
    vec![
        StagedSpawnRequest::new(
            MonsterId::new(1),
            MonsterKind::Fallen1,
            WorldPosition::from_units(45, -6).expect("bounded spawn"),
            WorldFacing::WEST,
        ),
        StagedSpawnRequest::new(
            MonsterId::new(2),
            MonsterKind::Fallen1,
            WorldPosition::from_units(45, 6).expect("bounded spawn"),
            WorldFacing::WEST,
        ),
        StagedSpawnRequest::new(
            MonsterId::new(3),
            MonsterKind::Fallen1,
            WorldPosition::from_units(52, -3).expect("bounded spawn"),
            WorldFacing::WEST,
        ),
        StagedSpawnRequest::new(
            MonsterId::new(4),
            MonsterKind::Fallen1,
            WorldPosition::from_units(52, 3).expect("bounded spawn"),
            WorldFacing::WEST,
        ),
        StagedSpawnRequest::new(
            MonsterId::new(5),
            MonsterKind::Fallen1,
            WorldPosition::from_units(60, 0).expect("bounded spawn"),
            WorldFacing::WEST,
        ),
    ]
}

fn spaced_fourteen_spawns() -> Vec<StagedSpawnRequest> {
    (1..=14u64)
        .map(|id| {
            let x = 60 + 76 * (id as i32 - 1);
            StagedSpawnRequest::new(
                MonsterId::new(id as u32),
                MonsterKind::Fallen1,
                WorldPosition::from_units(x, 0).expect("bounded spaced spawn"),
                WorldFacing::EAST,
            )
        })
        .collect()
}

#[test]
fn normal_level_two_offer_publishes_checked_normal_offer_with_same_view_facts() {
    // Test-only staged fixture: five nearby Fallen give 5 XP via real pickup
    // collection (no XP on kill); pinned Fire Bolt reaches level 2 at tick 103 and
    // the bounded Normal level-2 offer opens with epoch 1, three canonical cards in
    // roll order and the world-owned pending level consumed at display.
    let content = normal_static_content().expect("verified normal runtime bundle");
    let mut host = staged_controller(
        SESSION,
        GENERATION,
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    );
    let mut cursor = api::FrameCursor::new();
    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert_eq!(
        initial.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert!(initial.opening_choices().is_none());
    assert!(matches!(cursor.ui().unwrap().screen, api::UiScreen::Hud(_)));

    let mut reached = None;
    for _ in 0..200 {
        assert!(matches!(host.view().state(), PlayState::Playing));
        let draws_before = host.view().gameplay_draws();
        let report = step_once(&mut host);
        if matches!(host.view().state(), PlayState::LevelUp(_)) {
            reached = Some((report, draws_before));
            break;
        }
    }
    let (report, draws_before) = reached.expect("normal level-2 offer reached");
    assert_eq!(report.tick, sim_tick(103));
    assert_eq!(host.view().tick(), sim_tick(103));
    assert_eq!(
        host.view().gameplay_draws(),
        draws_before + 10,
        "offer display consumes exactly ten canonical gameplay draws"
    );
    let hand = host.view().offer_hand().expect("immutable hand").clone();
    assert!(report.events.iter().any(|event| matches!(
        event,
        SimEvent::OfferOpened {
            offer: LevelUpOffer::NormalLevelUp,
            offer_tick,
            cards,
            hand: Some(opened),
        } if *offer_tick == sim_tick(103) && cards.is_empty() && *opened == hand
    )));
    {
        let view = host.view();
        let PlayState::LevelUp(level) = view.state() else {
            panic!("normal level-up state expected");
        };
        assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
        assert_eq!(level.offer_tick, sim_tick(103));
        assert!(level.cards.is_empty());
    }
    assert_eq!(
        hand.creation,
        sim::normal_offers::OfferCreationKind::NormalLevelUp
    );
    assert_eq!(hand.offer_epoch.get(), 1);
    assert_eq!(hand.opened_tick, sim_tick(103));
    assert_eq!(hand.opener, Some(OpeningSkill::FireBolt));
    assert_eq!(hand.roll_raw_draws.len(), 10);
    {
        let view = host.view();
        let world = view.normal_world().unwrap();
        assert_eq!(world.level(), 2);
        assert_eq!(world.total_xp(), 5);
        assert_eq!(world.pending_level_ups(), 0, "pending consumed at display");
        assert_eq!(world.hero_health().max(), 168);
        assert!(world.hero_health().is_alive());
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
    }

    // Pre-publish authority/publication baseline.
    let before_save = host.export_save().expect("save export");
    let before_rng = host.view().rng_snapshots();
    let before_draws = host.view().gameplay_draws();
    let before_tick = host.view().tick();
    let before_ui = host.view().ui_revision();
    let before_seq = host.view().next_expected_seq();
    let before_frame = host.latest_frame().expect("initial frame retained");

    // Frame v6 / UI v2 publishes the real checked `UiScreen::NormalOffer` at the
    // publisher's next sequence, bound from the same-view mapping with the
    // canonical metadata tick and actual UI revision.
    let step = publish_normal_presentation(&mut host)
        .expect("normal level-2 offer publishes sealed v6 frame");
    assert_eq!(step.tick(), api_tick(103));
    assert_eq!(step.snapshot_seq(), 2);
    assert_eq!(step.session(), api::SessionId::new(SESSION));
    assert_eq!(step.generation(), api::GenerationId::new(GENERATION));
    assert_eq!(
        step.opening_offer(),
        &NormalOpeningOfferFacts::NormalLevelUp
    );
    assert!(step.opening_choices().is_none());
    let sealed = step
        .sealed_normal_offer()
        .expect("current-bound sealed normal offer presentation");
    assert_eq!(sealed.snapshot(), step.snapshot());
    assert_eq!(sealed.tick(), step.tick());
    assert_eq!(sealed.ui_revision(), before_ui.get());
    let presentation = sealed.presentation();
    assert_eq!(step.normal_offer(), Some(presentation));
    let frame = presentation.frame();
    assert_eq!(sealed.offer(), frame);
    let carried_ui = match step.frame().body() {
        api::FrameBody::Keyframe(keyframe) => Some(&keyframe.ui),
        api::FrameBody::Delta(delta) => delta.ui.as_ref(),
    }
    .expect("first normal offer publication carries UI");
    assert_eq!(carried_ui.revision, before_ui.get());
    assert_eq!(
        carried_ui
            .normal_offer()
            .expect("checked complete UI")
            .expect("embedded normal offer"),
        frame
    );
    let api::UiScreen::NormalOffer(embedded) = &carried_ui.screen else {
        panic!("sealed normal offer frame displays UiScreen::NormalOffer");
    };
    assert_eq!(embedded.as_ref(), frame);

    // Exact same-view immutable identity, hand order, application and source text.
    assert_eq!(frame.identity().tick(), api_tick(103));
    assert_eq!(frame.identity().session(), api::SessionId::new(SESSION));
    assert_eq!(
        frame.identity().generation(),
        api::GenerationId::new(GENERATION)
    );
    assert_eq!(frame.identity().ui_revision(), before_ui.get());
    let facts = presentation.facts();
    assert_eq!(facts.session_id(), host.view().session_id());
    assert_eq!(facts.generation_id(), host.view().generation_id());
    assert_eq!(facts.authority_tick(), host.view().tick());
    assert_eq!(facts.ui_revision(), before_ui);
    assert_eq!(
        facts.creation(),
        sim::normal_offers::OfferCreationKind::NormalLevelUp
    );
    assert_eq!(frame.epoch().get(), 1);
    assert_eq!(frame.opened_tick(), api_tick(103));
    assert_eq!(facts.opened_tick(), sim_tick(103));
    assert_eq!(facts.opener(), OpeningSkill::FireBolt);
    assert_eq!(
        frame.opener().card_key(),
        normal_offer_card_key_from_authority(hand.offered_card_keys[0])
    );
    assert_eq!(frame.controls().skip_remaining(), 2);
    assert_eq!(facts.skip_remaining(), 2);
    assert_eq!(facts.controls(), frame.controls());
    assert_eq!(frame.offers().len(), 3);
    assert_eq!(facts.cards().len(), 3);
    assert_eq!(
        facts.status(),
        &normal_combat_status(&host.view()).expect("same-view bounded status")
    );
    assert_eq!(facts.status().progress().level(), 2);
    assert_eq!(facts.status().progress().total_xp(), 5);
    assert_eq!(facts.status().progress().pending_level_ups(), 0);
    for (position, card) in frame.offers().iter().enumerate() {
        let index = position as u8;
        let authority_key = hand.offered_card_keys[position];
        let dto_key = normal_offer_card_key_from_authority(authority_key);
        let facts_card = &facts.cards()[position];
        assert_eq!(card.position().get(), index);
        assert_eq!(card.key(), dto_key);
        assert_eq!(facts_card.position(), card.position());
        assert_eq!(facts_card.key(), dto_key);
        assert_eq!(facts_card.authority_key(), authority_key);
        assert_eq!(card.application(), facts_card.application());
        assert_eq!(card.support(), facts_card.support());
        assert_eq!(
            facts_card.authority_application(),
            host.view().normal_offer_card_application(index).unwrap()
        );
        if position == 0 {
            assert_eq!(
                dto_key,
                normal_offer_card_key_from_authority(hand.offered_card_keys[0])
            );
            assert_eq!(card.ranks().current(), 1);
            assert_eq!(card.ranks().target(), 2);
            assert_eq!(card.ranks().max(), 8);
            assert_eq!(
                card.support(),
                api::normal_offer::NormalOfferCardSupport::Selectable
            );
            assert!(matches!(
                card.application(),
                api::normal_offer::NormalOfferApplication::SupportedHeldSkillLevelTwo { .. }
            ));
        } else {
            assert_eq!(card.ranks().current(), 0);
            assert_eq!(card.ranks().target(), 1);
            assert_eq!(card.ranks().max(), dto_key.expected_max_rank());
            assert!(!card.selectable());
            assert!(matches!(
                card.application(),
                api::normal_offer::NormalOfferApplication::Unsupported(_)
            ));
            assert_eq!(
                card.support(),
                api::normal_offer::NormalOfferCardSupport::Unsupported(match card.application() {
                    api::normal_offer::NormalOfferApplication::Unsupported(reason) => reason,
                    _ => unreachable!(),
                })
            );
        }
        let api::normal_offer::NormalOfferCardContent::SourceBacked(text) = card.content() else {
            panic!("all offered cards have source-backed content");
        };
        let expected = normal_offer_source_text_roles(
            dto_key,
            card.ranks().target(),
            NORMAL_OFFER_SOURCE_LOCALE,
        )
        .expect("exact source roles");
        assert_eq!(text.title().text(), expected.title());
        assert_eq!(text.subtitle().text(), expected.subtitle());
        assert_eq!(text.brief().text(), expected.brief());
        assert_eq!(text.description().text(), expected.description());
        assert_eq!(text.title().locale(), NORMAL_OFFER_SOURCE_LOCALE);
        assert_eq!(
            text.title().source_key(),
            normal_offer_source_key(
                facts_card.provenance(),
                api::normal_offer::NormalOfferTextRole::Title
            )
        );
    }
    // First card is the supported held Fire rank 1 -> 2 upgrade with exact source text.
    assert_eq!(hand.offered_card_keys[0].canonical(), "skill:fireBolt");
    let api::normal_offer::NormalOfferCardContent::SourceBacked(fire_text) =
        frame.offers()[0].content()
    else {
        panic!("Fire source text");
    };
    assert_eq!(fire_text.title().text(), "Fire Bolt");
    assert_eq!(fire_text.subtitle().text(), "Level 1 to 2");
    assert_eq!(fire_text.brief().text(), "Level 2");
    assert_eq!(
        fire_text.description().text(),
        "Fires 1 bolt at the nearest monsters for 25 damage."
    );
    // The legacy read-only same-view capture still reports identical hand facts.
    let captured = capture_normal_level_up_offer(&host.view())
        .expect("same-view capture")
        .expect("normal offer displayed");
    assert_eq!(captured.offer_epoch().get(), frame.epoch().get());
    assert_eq!(captured.opened_tick(), facts.opened_tick());
    assert_eq!(captured.opener(), facts.opener());
    assert_eq!(captured.skip_remaining(), frame.controls().skip_remaining());
    assert_eq!(captured.len(), frame.offers().len());
    assert_eq!(captured.cards().len(), facts.cards().len());

    // Publication never mutates authority, save bytes, RNG, draws, tick, UI
    // revision or command sequence; only the presentation stream advances.
    assert_eq!(host.export_save().expect("save export"), before_save);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().ui_revision(), before_ui);
    assert_eq!(host.view().next_expected_seq(), before_seq);
    let latest = host.latest_frame().expect("published offer frame retained");
    assert_eq!(latest.header().tick, api_tick(103));
    assert_eq!(latest.header().snapshot.seq, 2);
    assert_ne!(latest.digest(), before_frame.digest());

    // Compatible cursor applies the sealed NormalOffer frame.
    let receipt = cursor
        .apply(step.frame().clone())
        .expect("compatible cursor applies sealed normal offer frame");
    assert!(matches!(
        receipt.outcome,
        api::ApplyOutcome::KeyframeApplied | api::ApplyOutcome::DeltaApplied
    ));
    assert_eq!(cursor.snapshot(), Some(step.snapshot()));
    assert_eq!(cursor.ui(), Some(carried_ui));
    assert_eq!(cursor.ui().unwrap().revision, before_ui.get());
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
        2
    );

    // Re-publishing the unchanged hand at the same tick/UI revision emits a
    // delta with `ui: None`, preserving the exact accepted NormalOffer UI and
    // fabricating no new identity, epoch or UI revision.
    let repeat = publish_normal_presentation(&mut host)
        .expect("unchanged hand republishes without fabricating revision/epoch");
    assert_eq!(repeat.snapshot_seq(), 3);
    assert_eq!(repeat.tick(), api_tick(103));
    assert_eq!(
        repeat.opening_offer(),
        &NormalOpeningOfferFacts::NormalLevelUp
    );
    assert!(repeat.sealed_normal_offer().is_none());
    assert!(repeat.normal_offer().is_none());
    let api::FrameBody::Delta(repeat_delta) = repeat.frame().body() else {
        panic!("unchanged hand publishes delta with inherited UI");
    };
    assert!(repeat_delta.ui.is_none());
    let repeat_receipt = cursor
        .apply(repeat.frame().clone())
        .expect("delta.ui None applies to compatible cursor");
    assert_eq!(repeat_receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.ui(), Some(carried_ui));
    assert_eq!(cursor.ui().unwrap().revision, before_ui.get());
    let accepted_offer = cursor.ui().unwrap().normal_offer().unwrap().unwrap();
    assert_eq!(accepted_offer.epoch().get(), 1);
    assert_eq!(accepted_offer.identity().snapshot().seq, 2);
    assert_eq!(accepted_offer.identity().tick(), api_tick(103));
    assert_eq!(host.export_save().expect("save export"), before_save);

    // Forced keyframe recovery carries the exact same hand at the same revision
    // bound current to the new keyframe sequence; epoch stays 1, revision 2.
    host.request_keyframe();
    let forced = publish_normal_presentation(&mut host)
        .expect("forced keyframe recovery publishes current-bound NormalOffer");
    assert!(forced.frame().is_keyframe());
    assert_eq!(forced.snapshot_seq(), 4);
    assert_eq!(forced.tick(), api_tick(103));
    let forced_sealed = forced
        .sealed_normal_offer()
        .expect("forced keyframe embeds current-bound sealed NormalOffer");
    assert_eq!(forced_sealed.ui_revision(), before_ui.get());
    assert_eq!(forced_sealed.offer().epoch().get(), 1);
    assert_eq!(forced_sealed.offer().identity().snapshot().seq, 4);
    assert_eq!(forced_sealed.offer().identity().tick(), api_tick(103));
    assert!(d2s_client_api::normal_offer_hand_eq(
        forced_sealed.offer(),
        frame
    ));
    let forced_receipt = cursor
        .apply(forced.frame().clone())
        .expect("forced recovery keyframe applies");
    assert_eq!(forced_receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.ui().unwrap().revision, before_ui.get());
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
        4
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

    // Read-only inspection and actor boundary now present the same NormalOffer
    // using the real publisher's next sequence; bundle export remains available
    // at the published boundary and does not alter authority/save bytes.
    let inspection = host.inspect().expect("inspection supports v6 NormalOffer");
    assert_eq!(inspection.ui.revision, before_ui.get());
    let api::UiScreen::NormalOffer(inspected_offer) = &inspection.ui.screen else {
        panic!("inspection UI is NormalOffer");
    };
    assert_eq!(inspected_offer.epoch().get(), 1);
    assert_eq!(inspected_offer.identity().snapshot().seq, 5);
    assert!(d2s_client_api::normal_offer_hand_eq(
        inspected_offer.as_ref(),
        frame
    ));
    let _ = host
        .actor_boundary()
        .expect("actor boundary supports NormalOffer");
    let bundle = host
        .export_save_bundle()
        .expect("save bundle exports at published NormalOffer boundary");
    assert_eq!(bundle.save(), &host.export_save().expect("save export"));
    assert_eq!(host.export_save().expect("save export"), before_save);

    // Bounded companion factory publishes the same sealed offer with the
    // same-view validated status on a fresh host at the offer tick.
    let mut companion_host = staged_controller(
        SESSION,
        GENERATION,
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    );
    let mut companion_cursor = api::FrameCursor::new();
    let companion_initial = paired_step(&mut companion_host, &mut companion_cursor, 1);
    let _ = companion_initial;
    for _ in 0..200 {
        step_once(&mut companion_host);
        if matches!(companion_host.view().state(), PlayState::LevelUp(_)) {
            break;
        }
    }
    assert_eq!(companion_host.view().tick(), sim_tick(103));
    let companion = publish_normal_presentation_with_combat_status(&mut companion_host)
        .expect("bounded companion publishes sealed NormalOffer with same-view status");
    assert_eq!(
        companion.presentation().opening_offer(),
        &NormalOpeningOfferFacts::NormalLevelUp
    );
    assert_eq!(
        companion.status(),
        &normal_combat_status(&companion_host.view()).expect("same-view bounded status")
    );
    let companion_sealed = companion
        .sealed_normal_offer()
        .expect("companion frame embeds current-bound sealed NormalOffer");
    assert_eq!(
        companion.status(),
        companion_sealed.presentation().facts().status()
    );
    assert_eq!(companion_sealed.offer().epoch().get(), 1);
    assert_eq!(companion_sealed.offer().offers().len(), 3);
    assert_eq!(companion_sealed.ui_revision(), before_ui.get());
    companion_cursor
        .apply(companion.frame().clone())
        .expect("companion sealed frame applies to compatible cursor");
    assert!(matches!(
        companion_cursor.ui().unwrap().screen,
        api::UiScreen::NormalOffer(_)
    ));

    // Modal state is frozen: direct ticks do not advance, pause/resume are typed
    // invalid transitions and no card is auto-picked by publication attempts.
    let before_modal_save = host.export_save().expect("save export");
    let TickOutcome::NoAdvance(no_advance) = host.step_tick().expect("frozen direct step") else {
        panic!("normal offer must freeze direct ticks");
    };
    assert_eq!(no_advance.tick, sim_tick(103));
    assert_eq!(no_advance.ui_revision, before_ui);
    assert_eq!(host.export_save().expect("save export"), before_modal_save);
    assert_eq!(
        host.pause().unwrap_err(),
        SimError::InvalidStateTransition {
            from: "level_up_normal",
            action: "pause",
        }
    );
    assert_eq!(
        host.resume().unwrap_err(),
        SimError::InvalidStateTransition {
            from: "level_up_normal",
            action: "resume",
        }
    );
    assert_eq!(host.export_save().expect("save export"), before_modal_save);

    // Direct authority roundtrip at the host boundary: the v3/v2 save with immutable hand,
    // runtime, ranks and pending restores exactly; export remains identical.
    let save = host.export_save().expect("direct authoritative save");
    let mut sim_loaded = Game::load_normal_staged_save(
        save.clone(),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("v3/v2 normal offer save roundtrips at the authority boundary");
    assert_eq!(sim_loaded.export_save().unwrap(), save);
    assert_eq!(sim_loaded.view().state(), host.view().state());
    assert_eq!(sim_loaded.view().offer_hand(), host.view().offer_hand());
    assert_eq!(
        sim_loaded.view().normal_offer_runtime(),
        host.view().normal_offer_runtime()
    );
    assert_eq!(
        sim_loaded
            .view()
            .normal_world()
            .unwrap()
            .pending_level_ups(),
        0
    );
    let reloaded_hand = sim_loaded
        .view()
        .offer_hand()
        .expect("restored hand")
        .clone();
    assert_eq!(reloaded_hand.offer_epoch.get(), 1);
    assert_eq!(reloaded_hand.opened_tick, sim_tick(103));
    assert_eq!(reloaded_hand.roll_raw_draws.len(), 10);
    assert_eq!(reloaded_hand.offered_card_keys, hand.offered_card_keys);
    let restored_capture = capture_normal_level_up_offer(&sim_loaded.view())
        .expect("restored capture")
        .expect("restored offer displayed");
    assert_eq!(&restored_capture, &captured);
    let _ = &mut sim_loaded;
}

#[test]
fn legacy_unsupported_after_rank_two_pick_is_explicit_and_never_consumed_by_skip_or_pick() {
    let content = normal_static_content().expect("verified normal runtime bundle");
    let mut host = staged_controller(
        SESSION,
        GENERATION,
        3,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, spaced_fourteen_spawns()),
    );
    let mut cursor = api::FrameCursor::new();
    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert_eq!(
        initial.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );

    // First normal level-2 offer at tick 107 (5 collected XP).
    for _ in 0..300 {
        step_once(&mut host);
        if matches!(host.view().state(), PlayState::LevelUp(_)) {
            break;
        }
    }
    assert_eq!(host.view().tick(), sim_tick(107));
    let first_step = paired_step(&mut host, &mut cursor, 2);
    assert_eq!(
        first_step.opening_offer(),
        &NormalOpeningOfferFacts::NormalLevelUp
    );
    let first_presentation = first_step
        .sealed_normal_offer()
        .expect("first normal offer publishes current-bound sealed offer")
        .presentation();
    let first_frame = first_presentation.frame();
    assert_eq!(first_frame.epoch().get(), 1);
    assert_eq!(first_frame.opened_tick(), api_tick(107));
    assert_eq!(
        first_presentation.facts().cards()[1].key().canonical(),
        "skill:fireBolt"
    );
    assert!(matches!(
        first_presentation.facts().cards()[1].authority_application(),
        sim::normal_offers::OfferCardApplication::SupportedHeldSkillLevelTwo { .. }
    ));
    let cooldown_before_pick = host
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(sim::skill_casts::SkillKind::FireBolt)
        .remaining_units();
    let draws_before_pick = host.view().gameplay_draws();
    let between = admit_pick_actual(&mut host, 2, 1);
    assert_eq!(between.tick, sim_tick(107));
    assert!(matches!(between.state, PlayState::Playing));
    assert!(between.events.iter().any(|event| matches!(
        event,
        SimEvent::CardPicked { card, index: 1 } if card.level == 2
    )));
    assert_eq!(host.view().gameplay_draws(), draws_before_pick);
    {
        let view = host.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(sim::skill_casts::SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(sim::skill_casts::SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before_pick
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
    }

    // Continue: kill the remaining Fallen, walk east once to collect all 14 XP, and
    // reach level 3 with a pending level while the held skill is rank 2. The level-3
    // pool is unsupported, so the explicit legacy unsupported branch freezes without
    // consuming pending.
    let mut moved = false;
    for _ in 0..600 {
        if matches!(host.view().state(), PlayState::Playing) && !moved {
            let all_dead = host
                .view()
                .normal_world()
                .is_some_and(|world| world.actors().iter().all(|a| !a.health().is_alive()));
            if all_dead {
                admit_command(
                    &mut host,
                    3,
                    ClientCommand::move_direction(65_536, 0).expect("canonical east"),
                );
                moved = true;
            }
        }
        step_once(&mut host);
        if matches!(
            host.view().state(),
            PlayState::LevelUp(level)
                if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
        ) {
            break;
        }
    }
    assert!(
        moved,
        "collecting remaining gems required real hero movement"
    );
    let legacy_tick = host.view().tick();
    assert!(legacy_tick.get() > 107);
    {
        let view = host.view();
        let PlayState::LevelUp(legacy_level) = view.state() else {
            panic!("legacy unsupported level-up expected");
        };
        assert_eq!(
            legacy_level.offer,
            LevelUpOffer::UnsupportedNonOpeningLevelUp
        );
        assert_eq!(legacy_level.offer_tick, legacy_tick);
        assert!(legacy_level.cards.is_empty());
        assert!(legacy_level.hand.is_none());
        assert!(view.offer_hand().is_none());
    }
    {
        let view = host.view();
        let world = view.normal_world().unwrap();
        assert_eq!(world.level(), 3);
        assert_eq!(world.total_xp(), 14);
        assert_eq!(world.pending_level_ups(), 1);
        assert_eq!(
            world
                .skills()
                .rank_of_skill(sim::skill_casts::SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
    }

    // The legacy unsupported branch still publishes its explicit sidecar fact and
    // the protocol's empty LevelUp offers list (never an opening hand, never normal).
    let legacy_step = paired_step(&mut host, &mut cursor, 3);
    assert_eq!(legacy_step.tick(), api_tick(legacy_tick.get()));
    assert_eq!(
        legacy_step.opening_offer(),
        &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
    );
    assert!(legacy_step.opening_choices().is_none());
    let legacy_ui = cursor.ui().expect("displayed legacy UI");
    assert_eq!(legacy_ui.revision, host.view().ui_revision().get());
    let api::UiScreen::LevelUp(level_ui) = &legacy_ui.screen else {
        panic!("legacy branch displays LevelUp");
    };
    assert!(level_ui.offers.is_empty());
    let repeated = paired_step(&mut host, &mut cursor, 4);
    assert_eq!(repeated.tick(), api_tick(legacy_tick.get()));
    assert_eq!(
        repeated.opening_offer(),
        &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
    );
    assert!(repeated.opening_choices().is_none());

    // Frozen direct step and save: pending preserved, no consume.
    let baseline = host.export_save().expect("legacy save");
    let baseline_rng = host.view().rng_snapshots();
    let TickOutcome::NoAdvance(no_advance) = host.step_tick().expect("frozen direct step") else {
        panic!("legacy unsupported offer must freeze direct ticks");
    };
    assert_eq!(no_advance.tick, legacy_tick);
    assert_eq!(host.export_save().expect("save"), baseline);
    assert_eq!(
        host.pause().unwrap_err(),
        SimError::InvalidStateTransition {
            from: "level_up_unsupported",
            action: "pause",
        }
    );

    // Direct canonical admission rejects skip and pick typed without mutation.
    let next_seq = host.view().next_expected_seq().expect("seq");
    let skip_env = host
        .command_envelope(
            CommandId::new(20).expect("safe id"),
            next_seq,
            Some(host.view().ui_revision().get()),
            ClientCommand::SkipCards,
        )
        .expect("envelope");
    let skip_rejection = host.apply_commands(vec![skip_env]).unwrap_err();
    assert_eq!(
        skip_rejection.reasons[0].kind,
        CommandRejectKind::UnsupportedCommand {
            command: "skip_cards"
        }
    );
    assert_eq!(host.export_save().expect("save"), baseline);
    let pick_env = host
        .command_envelope(
            CommandId::new(21).expect("safe id"),
            next_seq,
            Some(host.view().ui_revision().get()),
            ClientCommand::PickCard { index: 0 },
        )
        .expect("envelope");
    let pick_rejection = host.apply_commands(vec![pick_env]).unwrap_err();
    assert_eq!(
        pick_rejection.reasons[0].kind,
        CommandRejectKind::StateInconsistent {
            command: "pick_card",
            state: "level_up_unsupported"
        }
    );
    assert_eq!(host.export_save().expect("save"), baseline);
    assert_eq!(host.view().pending_command_count(), 0);
    assert_eq!(host.view().rng_snapshots(), baseline_rng);

    // Input bridge rejects opening, skip and normal-hand actions typed without mutation.
    let ui_revision = d2s_sim::UiRevision::new(host.view().ui_revision().get()).expect("rev");
    let mut receiver = NormalLiveInputReceiver::new();
    for (id, action, expected_reason) in [
        (
            30u64,
            NormalCommandAction::PickOpeningCard {
                skill: OpeningSkill::ChargedBolt,
            },
            NormalInputRejectReason::UnsupportedNonOpeningOffer,
        ),
        (
            31,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
            },
            NormalInputRejectReason::UnsupportedNonOpeningOffer,
        ),
        (
            32,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
                index: 0,
                expected_card_key: sim::normal_offers::OfferCardKey::parse("skill:fireBolt")
                    .unwrap(),
            },
            NormalInputRejectReason::NormalOfferRejected {
                reason: sim::normal_offers::NormalOfferError::OfferIsNotNormalLevelTwo,
            },
        ),
    ] {
        receiver
            .try_enqueue(NormalCommandInput::with_ui_revision(
                CommandId::new(id).expect("safe id"),
                ui_revision,
                action,
            ))
            .expect("queue capacity");
        assert_eq!(
            receiver.commit(&mut host).unwrap_err(),
            NormalInputError::Rejected {
                index: 0,
                reason: expected_reason,
            }
        );
        assert_eq!(receiver.len(), 1, "rejected input stays queued");
        assert_eq!(receiver.clear_pending().len(), 1);
        assert_eq!(host.export_save().expect("save"), baseline);
        assert_eq!(host.view().rng_snapshots(), baseline_rng);
        assert_eq!(
            host.view().normal_world().unwrap().pending_level_ups(),
            1,
            "legacy unsupported pending is never consumed"
        );
    }

    // Legacy unsupported v3 save roundtrips through the direct authority loader and
    // preserves the explicit state, rank 2, runtime epoch/skip and pending count.
    let loaded = Game::load_normal_staged_save(
        baseline.clone(),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("legacy unsupported v3 save loads");
    assert_eq!(loaded.export_save().unwrap(), baseline);
    assert_eq!(loaded.view().state(), host.view().state());
    {
        let view = loaded.view();
        let PlayState::LevelUp(loaded_level) = view.state() else {
            panic!("legacy unsupported state restored");
        };
        assert_eq!(
            loaded_level.offer,
            LevelUpOffer::UnsupportedNonOpeningLevelUp
        );
        assert!(loaded_level.hand.is_none());
        assert!(loaded_level.cards.is_empty());
    }
    {
        let loaded_view = loaded.view();
        let world = loaded_view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(sim::skill_casts::SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(world.pending_level_ups(), 1);
        assert_eq!(
            loaded_view
                .normal_offer_runtime()
                .unwrap()
                .next_offer_epoch
                .get(),
            2
        );
        assert_eq!(
            loaded_view.normal_offer_runtime().unwrap().skip_remaining,
            2
        );
    }
}

#[test]
fn synthetic_game_is_rejected_typed_before_any_factory_call() {
    let synthetic_game = Game::new_synthetic(GameInit::synthetic(SEED, sim_session()))
        .expect("synthetic game constructor");
    assert_eq!(synthetic_game.view().mode(), GameModeKind::Synthetic);
    let before_save = synthetic_game.export_save().expect("synthetic save");

    // There is no synthetic NormalController wrapper: host construction fails
    // with the existing typed WrongMode error and leaves the game unchanged.
    let error = NormalController::from_game(synthetic_game.clone())
        .expect_err("synthetic mode must not become a Normal controller");
    assert_eq!(
        error,
        NormalHostError::WrongMode {
            found: GameModeKind::Synthetic
        }
    );
    assert_eq!(synthetic_game.view().mode(), GameModeKind::Synthetic);
    assert_eq!(
        synthetic_game.export_save().expect("synthetic save"),
        before_save
    );
}

#[test]
fn staged_actor_attack_mid_swing_pause_keyframe_and_resume_preserve_timed_state() {
    let mut host = attack_host();
    let mut cursor = api::FrameCursor::new();
    let mut receiver = NormalLiveInputReceiver::new();

    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert_actor_unavailable(&cursor, MonsterKind::Zombie1);

    let mut mid_swing = None;
    for _ in 0..20 {
        step_once(&mut host);
        let fixture = host
            .view()
            .normal_staged_fixture()
            .expect("active staged world");
        let actor = fixture.world.actors[0].clone();
        if let NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired,
        } = &actor.animation
            && *frame >= 1
            && !*event_fired
        {
            mid_swing = Some((*attack, *frame, *frames_per_direction, *event_fired, actor));
            break;
        }
    }
    let (attack, frame, frames_per_direction, event_fired, actor) =
        mid_swing.expect("Zombie reaches a non-event mid-swing attack frame");
    assert!(actor.action_clock_units > 0);
    assert_eq!(
        actor.mode,
        MonsterMode::Attack {
            attack,
            event_fired
        }
    );
    let timing = host
        .view()
        .normal_world()
        .unwrap()
        .actor(MonsterId::new(1))
        .unwrap()
        .definition()
        .attack_timing(attack);
    assert_eq!(timing.frames_per_direction(), frames_per_direction);
    let mode = match attack {
        sim::monster::AttackMode::A1 => api::TimedAttackMode::A1,
        sim::monster::AttackMode::A2 => api::TimedAttackMode::A2,
    };
    let expected = api::ClientTimedAttackState::new(
        mode,
        api::TimedAttackFrameRate::new(25, 1).unwrap(),
        timing.frames_per_direction(),
        timing.event_frame(),
        actor.action_clock_units,
    )
    .unwrap();
    assert_eq!(expected.frame, frame);
    assert!(!expected.event_fired);
    assert_eq!(expected.validate(), Ok(()));
    let expected_boundary = NormalActorAttackBoundary {
        attack,
        frame,
        frames_per_direction,
        event_fired,
        fps_numerator: timing.fps_numerator(),
        fps_denominator: timing.fps_denominator(),
        event_frame: timing.event_frame(),
        action_clock_units: actor.action_clock_units,
    };
    let inspection = host.inspect().unwrap();
    let d2s_host::NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged boundary");
    };
    assert_eq!(staged.actors[0].attack, Some(expected_boundary));
    assert_eq!(
        staged.actors[0].animation,
        api::ClientAnimation::TimedAttack(expected)
    );

    let actor_appearance = normal_actor_appearance(MonsterKind::Zombie1).unwrap();
    let timed_actor_animation = |cursor: &api::FrameCursor| {
        cursor
            .entities()
            .find(|entity| entity.appearance == actor_appearance)
            .expect("staged actor entity")
            .animation
    };

    // Mid-swing publication carries the exact source-timed attack; the paired
    // factory preserves authority, RNG, tick and sealed-frame metadata.
    let mid_step = paired_step(&mut host, &mut cursor, 2);
    assert_eq!(mid_step.snapshot_seq(), 2);
    assert_eq!(
        timed_actor_animation(&cursor),
        api::ClientAnimation::TimedAttack(expected)
    );

    // Pause is a real authoritative transition at the same tick. A forced
    // keyframe mid-swing preserves the exact absolute frame/clock state (no
    // invented attack serial, no interpolation, no reset).
    let paused = receiver.pause(&mut host).expect("host pause");
    assert_eq!(paused.tick, host.view().tick());
    assert!(matches!(paused.state, PlayState::Paused));
    let paused_save = host.export_save().expect("paused save");
    let paused_rng = host.view().rng_snapshots();
    let paused_draws = host.view().gameplay_draws();
    let paused_tick = host.view().tick();
    let paused_seq = host.view().next_expected_seq();
    host.request_keyframe();
    let paused_step = paired_step(&mut host, &mut cursor, 3);
    assert_eq!(paused_step.snapshot_seq(), 3);
    assert!(paused_step.frame().is_keyframe());
    assert_eq!(paused_step.tick(), api_tick(paused_tick.get()));
    assert_eq!(
        timed_actor_animation(&cursor),
        api::ClientAnimation::TimedAttack(expected)
    );
    let paused_ui = cursor.ui().expect("cursor UI");
    assert_eq!(paused_ui.revision, paused.ui_revision.get());
    assert!(matches!(paused_ui.screen, api::UiScreen::Pause));
    assert_eq!(host.export_save().unwrap(), paused_save);
    assert_eq!(host.view().rng_snapshots(), paused_rng);
    assert_eq!(host.view().gameplay_draws(), paused_draws);
    assert_eq!(host.view().tick(), paused_tick);
    assert_eq!(host.view().next_expected_seq(), paused_seq);

    // Paused steps do not advance the source clock or frozen timed state.
    for _ in 0..2 {
        let outcome = host.step_tick().expect("paused step");
        assert!(matches!(outcome, TickOutcome::NoAdvance(_)));
    }
    assert_eq!(host.export_save().unwrap(), paused_save);
    let still_paused = paired_step(&mut host, &mut cursor, 4);
    assert_eq!(still_paused.tick(), api_tick(paused_tick.get()));
    assert_eq!(
        timed_actor_animation(&cursor),
        api::ClientAnimation::TimedAttack(expected)
    );

    // Resume does not manufacture time; the next real tick advances the source
    // action clock by exactly one 1000-unit uncooled step and publishes the
    // matching derived frame/event state.
    let resumed = receiver.resume(&mut host).expect("host resume");
    assert_eq!(resumed.tick, paused_tick);
    assert!(matches!(resumed.state, PlayState::Playing));
    let resumed_step = paired_step(&mut host, &mut cursor, 5);
    assert_eq!(resumed_step.tick(), api_tick(paused_tick.get()));
    assert_eq!(
        timed_actor_animation(&cursor),
        api::ClientAnimation::TimedAttack(expected)
    );

    step_once(&mut host);
    let fixture = host
        .view()
        .normal_staged_fixture()
        .expect("active staged world");
    let next_actor = fixture.world.actors[0].clone();
    let NormalWorldActorAnimation::Attack {
        attack: next_attack,
        frame: next_frame,
        frames_per_direction: next_frames,
        event_fired: next_event,
    } = next_actor.animation
    else {
        panic!("attack must remain active on the next tick");
    };
    assert_eq!(next_attack, attack);
    assert_eq!(next_frames, frames_per_direction);
    assert_eq!(
        next_actor.action_clock_units,
        expected.action_clock_units + 1_000
    );
    let next_expected = api::ClientTimedAttackState::new(
        mode,
        api::TimedAttackFrameRate::new(25, 1).unwrap(),
        next_frames,
        timing.event_frame(),
        next_actor.action_clock_units,
    )
    .unwrap();
    assert_eq!(next_expected.frame, next_frame);
    assert_eq!(next_expected.event_fired, next_event);
    assert_ne!(next_expected, expected);
    let before_next_publish = host.export_save().unwrap();
    let next_step = paired_step(&mut host, &mut cursor, 6);
    assert_eq!(next_step.snapshot_seq(), 6);
    assert_eq!(
        timed_actor_animation(&cursor),
        api::ClientAnimation::TimedAttack(next_expected)
    );
    assert_eq!(host.export_save().unwrap(), before_next_publish);
}

#[test]
fn session_and_generation_identity_pair_without_mismatched_snapshot_meta() {
    // Genuine independent fixture with non-default session 43 / generation 7.
    let mut host = staged_controller(
        43,
        7,
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, vec![fallen_far()]),
    );
    let before_save = host.export_save().expect("save export");
    let meta = host.frame_meta().expect("controller frame metadata");
    assert_eq!(meta.session, api::SessionId::new(43));
    assert_eq!(meta.generation, api::GenerationId::new(7));
    assert_eq!(meta.tick, api_tick(0));
    assert_eq!(host.view().hero_key().generation().get(), 7);

    // Cover the equivalent inherent factory method.
    let step = host
        .publish_presentation_step()
        .expect("paired normal presentation step");
    assert_eq!(host.export_save().expect("save export"), before_save);
    assert_eq!(step.session(), api::SessionId::new(43));
    assert_eq!(step.generation(), api::GenerationId::new(7));
    assert_eq!(step.snapshot_seq(), 1);
    assert_eq!(
        step.snapshot(),
        api::SnapshotId::new(api::SessionId::new(43), api::GenerationId::new(7), 1)
    );
    assert_eq!(step.tick(), api_tick(0));
    assert_eq!(step.frame().header().snapshot, step.snapshot());
    assert_eq!(step.frame().header().tick, step.tick());
    assert_eq!(step.hero_motion().stage(), MotionStage::Idle);
    let fixture = step.fixture().expect("actual staged fixture marker");
    assert_eq!(fixture.scenario(), NormalWorldScenarioKind::StagedFixture);
    assert!(fixture.staged_fixture());
    assert_eq!(
        fixture.opening(),
        NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );

    // Expected identity validation accepts the exact pair and rejects every
    // mismatched session/generation/sequence/tick with a typed error.
    let expected_snapshot =
        api::SnapshotId::new(api::SessionId::new(43), api::GenerationId::new(7), 1);
    step.validate_expected_identity(expected_snapshot, api_tick(0))
        .expect("exact identity");
    for (bad_snapshot, bad_tick) in [
        (
            api::SnapshotId::new(api::SessionId::new(42), api::GenerationId::new(7), 1),
            api_tick(0),
        ),
        (
            api::SnapshotId::new(api::SessionId::new(43), api::GenerationId::new(0), 1),
            api_tick(0),
        ),
        (expected_snapshot, api_tick(1)),
        (
            api::SnapshotId::new(api::SessionId::new(43), api::GenerationId::new(7), 2),
            api_tick(0),
        ),
    ] {
        assert!(matches!(
            step.validate_expected_identity(bad_snapshot, bad_tick),
            Err(NormalHostError::MetaMismatch { .. })
        ));
    }

    let mut cursor = api::FrameCursor::new();
    let receipt = cursor
        .apply(step.frame().clone())
        .expect("sealed frame applies");
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(step.snapshot()));
    assert_hero_unavailable(&cursor);

    // A separate independent controller keeps its own session/generation
    // identity pair, proving neither step identity is hardcoded or shared.
    let mut other = pinned_far_host();
    let other_step = publish_normal_presentation(&mut other).expect("independent paired step");
    assert_eq!(other_step.session(), api::SessionId::new(SESSION));
    assert_eq!(other_step.generation(), api::GenerationId::new(GENERATION));
    assert_ne!(other_step.snapshot(), step.snapshot());
    assert_ne!(other_step.frame().digest(), step.frame().digest());
    // A sealed frame carrying another session/snapshot identity is rejected by
    // the bound cursor without changing its accepted snapshot.
    let cross_error = cursor
        .apply(other_step.frame().clone())
        .expect_err("cross-session frame must be rejected");
    assert!(matches!(
        cross_error,
        api::CursorError::WrongSession { snapshot, active_session }
            if snapshot == other_step.snapshot() && active_session == step.session()
    ));
    assert_eq!(cursor.snapshot(), Some(step.snapshot()));

    // The paired animation facts remain empty/unavailable on the independent
    // stream as well; no Known AnimState/duration was forged.
    let empty = NormalAnimationFacts::new();
    assert!(empty.is_empty());
    assert_no_known_animation(&cursor);
}
