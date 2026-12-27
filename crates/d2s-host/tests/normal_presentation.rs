//! Contract tests for the paired Normal live-presentation factory.
//!
//! Every controller is built from the compiled-in verified Normal runtime
//! bundle and real public `d2s_sim::Game` constructors/commands; no synthetic
//! controller is converted into Normal, no test fabricates sealed frames or
//! mutates a UI revision to mimic an opening pick, and no test relies on Bevy.

use d2s_client_api as api;
use d2s_content::normal_runtime::normal_static_content;
use d2s_host::{
    NormalActorAttackBoundary, NormalAnimationFacts, NormalCommandAction, NormalCommandInput,
    NormalController, NormalHostError, NormalInputError, NormalInputRejectReason,
    NormalLiveInputReceiver, NormalOpeningOfferFacts, NormalPresentationStep,
    NormalStagedFixtureFacts, hero_appearance, normal_actor_appearance,
    opening_skill_description_text_id, opening_skill_title_text_id, opening_skill_visual_id,
    publish_normal_presentation,
};
use d2s_sim as sim;
use d2s_sim::game::{
    Game, GameInit, GameModeKind, LevelUpOffer, NormalFixtureOpening, NormalGameInit,
    NormalStagedFixture, PlayState, TickOutcome,
};
use d2s_sim::monster::{MonsterId, MonsterKind, MonsterMode};
use d2s_sim::movement::{AnalogMagnitude, MotionStage};
use d2s_sim::normal_world::{
    NormalWorldActorAnimation, NormalWorldScenarioKind, StagedSpawnRequest,
};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{UiProjectionScreen, WorldFacing, WorldPosition};
use d2s_sim::{BetweenTickOutcome, ClientCommand, CommandId, StepReport};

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

fn level_two_fallen_spawns() -> Vec<StagedSpawnRequest> {
    (1..=5)
        .map(|id| {
            StagedSpawnRequest::new(
                MonsterId::new(id),
                MonsterKind::Fallen1,
                WorldPosition::from_units(440, 0).expect("bounded far spawn"),
                WorldFacing::WEST,
            )
        })
        .collect()
}

fn known_opening_skills(host: &NormalController) -> [bool; 3] {
    let view = host.view();
    let world = view.normal_world().expect("active bounded Normal world");
    [
        world
            .skills()
            .is_known(sim::skill_casts::SkillKind::FireBolt),
        world
            .skills()
            .is_known(sim::skill_casts::SkillKind::ChargedBolt),
        world
            .skills()
            .is_known(sim::skill_casts::SkillKind::IceBolt),
    ]
}

#[test]
fn unsupported_non_opening_level_up_offer_is_explicit_and_never_an_opening_hand() {
    // Real pinned staged fixture with five far Fallen (each worth 1 XP). Pinned
    // Fire Bolt kills at most one Fallen per recharge from strict range 450
    // while they walk 3 units/tick, so none reaches attack contact before
    // dying. Once all five are dead, walking east collects the five gems for 5
    // total XP: level 2 opens the explicit unsupported non-opening level-up
    // offer with pending > 0. Everything is driven through public controller
    // commands/steps; no save is forged and no private state is touched.
    let mut host = staged_controller(
        SESSION,
        GENERATION,
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, level_two_fallen_spawns()),
    );
    let mut cursor = api::FrameCursor::new();
    let initial = paired_step(&mut host, &mut cursor, 1);
    assert_eq!(initial.tick(), api_tick(0));
    assert_eq!(
        initial.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert!(initial.opening_choices().is_none());
    assert_eq!(
        initial.fixture().expect("actual fixture marker").opening(),
        NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );

    let mut moved_east = false;
    let mut reached = None;
    for _ in 0..400 {
        if !matches!(host.view().state(), PlayState::Playing) {
            break;
        }
        if !moved_east {
            let all_dead = host
                .view()
                .normal_staged_fixture()
                .expect("active staged world")
                .world
                .actors
                .iter()
                .all(|actor| !actor.alive);
            if all_dead {
                admit_command(
                    &mut host,
                    1,
                    ClientCommand::move_direction(65_536, 0).expect("canonical east"),
                );
                moved_east = true;
            }
        }
        let report = step_once(&mut host);
        if let PlayState::LevelUp(level) = host.view().state()
            && level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
        {
            reached = Some(report.tick);
            break;
        }
    }
    let reached_tick = reached.expect("real XP progression reaches the level-2 unsupported offer");
    assert!(moved_east, "collecting gems required real hero movement");
    assert_eq!(host.view().normal_world().unwrap().total_xp(), 5);
    assert_eq!(host.view().normal_world().unwrap().level(), 2);
    assert!(host.view().normal_world().unwrap().pending_level_ups() > 0);
    assert!(
        host.view()
            .normal_staged_fixture()
            .expect("active staged world")
            .world
            .actors
            .iter()
            .all(|actor| !actor.alive)
    );
    assert!(
        host.view().normal_world().unwrap().hero_health().current() > 0,
        "hero must be alive; no Fallen attack contact was published"
    );
    let level_ui_revision = {
        let view = host.view();
        let PlayState::LevelUp(level_state) = view.state() else {
            panic!("expected explicit unsupported level-up state");
        };
        assert_eq!(
            level_state.offer,
            LevelUpOffer::UnsupportedNonOpeningLevelUp
        );
        assert!(level_state.cards.is_empty());
        assert_eq!(level_state.offer_tick, reached_tick);
        let UiProjectionScreen::LevelUp(level_ui) = view.ui_projection().screen else {
            panic!("authoritative UI projection must be the level-up screen");
        };
        assert_eq!(level_ui.offer, LevelUpOffer::UnsupportedNonOpeningLevelUp);
        assert!(level_ui.unsupported_non_opening);
        assert!(level_ui.offers.is_empty());
        view.ui_revision()
    };
    let known_before = known_opening_skills(&host);
    assert_eq!(
        known_before,
        [true, false, false],
        "only the pinned fixture Fire Bolt is known before the unsupported offer"
    );

    // The paired sidecar states the explicit closed offer fact. The sealed
    // client-api frame preserves its actual `UiScreen::LevelUp` with the empty
    // `offers` list because that UI protocol cannot encode the offer kind; the
    // sidecar is the explicit truth so future runtime cannot confuse this with
    // "no opening offer displayed".
    let level_step = paired_step(&mut host, &mut cursor, 2);
    assert_eq!(level_step.tick(), api_tick(reached_tick.get()));
    assert_eq!(
        level_step.opening_offer(),
        &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
    );
    assert!(level_step.opening_choices().is_none());
    assert_eq!(
        level_step.hero_motion().stage(),
        MotionStage::Direction(WorldFacing::EAST)
    );
    assert_eq!(
        level_step
            .fixture()
            .expect("actual fixture marker")
            .opening(),
        NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );
    let cursor_ui = cursor.ui().expect("cursor UI");
    assert_eq!(cursor_ui.revision, level_ui_revision.get());
    let api::UiScreen::LevelUp(frame_level_ui) = &cursor_ui.screen else {
        panic!("published frame must carry the authoritative level-up screen");
    };
    assert!(frame_level_ui.offers.is_empty());
    assert_no_known_animation(&cursor);
    assert_hero_unavailable(&cursor);

    // Frozen unsupported offer: real offered skills must be rejected typed by
    // NormalLiveInputReceiver without generating/coercing a known opening card,
    // consuming pending level-ups, advancing time/RNG or mutating save/ledger.
    let frozen_save = host.export_save().expect("frozen save");
    let frozen_rng = host.view().rng_snapshots();
    let frozen_draws = host.view().gameplay_draws();
    let pending_before = host.view().normal_world().unwrap().pending_level_ups();
    let action_before = host.view().hero().action.clone();
    let mut receiver = NormalLiveInputReceiver::new();
    for (offset, skill) in [
        OpeningSkill::FireBolt,
        OpeningSkill::ChargedBolt,
        OpeningSkill::IceBolt,
    ]
    .into_iter()
    .enumerate()
    {
        let command_id = CommandId::new(900 + offset as u64).expect("safe command id");
        receiver
            .try_enqueue(NormalCommandInput::with_ui_revision(
                command_id,
                level_ui_revision,
                NormalCommandAction::PickOpeningCard { skill },
            ))
            .expect("queue has capacity");
        let error = receiver
            .commit(&mut host)
            .expect_err("unsupported non-opening offer must reject any card pick typed");
        assert_eq!(
            error,
            NormalInputError::Rejected {
                index: 0,
                reason: NormalInputRejectReason::UnsupportedNonOpeningOffer,
            }
        );
        assert_eq!(
            receiver.len(),
            1,
            "rejected input stays queued, never dropped"
        );
        let cleared = receiver.clear_pending();
        assert_eq!(cleared.len(), 1);
        assert_eq!(
            cleared[0].action,
            NormalCommandAction::PickOpeningCard { skill }
        );
        assert_eq!(host.export_save().expect("save"), frozen_save);
        assert_eq!(host.view().rng_snapshots(), frozen_rng);
        assert_eq!(host.view().gameplay_draws(), frozen_draws);
        assert_eq!(host.view().ui_revision(), level_ui_revision);
        assert_eq!(host.view().pending_command_count(), 0);
        assert!(!host.view().command_ledger().contains_command_id(command_id));
        assert_eq!(known_opening_skills(&host), known_before);
        assert_eq!(host.view().hero().action, action_before);
        assert_eq!(
            host.view().normal_world().unwrap().pending_level_ups(),
            pending_before
        );
        assert_eq!(host.view().normal_world().unwrap().total_xp(), 5);
    }

    // The unsupported offer remains frozen across direct steps and repeated
    // paired publication; both keep stating the explicit offer fact and the
    // frame's actual empty offers list.
    let TickOutcome::NoAdvance(no_advance) = host.step_tick().expect("frozen direct step") else {
        panic!("unsupported non-opening offer must freeze direct ticks");
    };
    assert_eq!(no_advance.tick, reached_tick);
    assert_eq!(no_advance.ui_revision, level_ui_revision);
    assert_eq!(host.export_save().expect("save"), frozen_save);
    let repeated = paired_step(&mut host, &mut cursor, 3);
    assert_eq!(repeated.tick(), api_tick(reached_tick.get()));
    assert_eq!(
        repeated.opening_offer(),
        &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
    );
    assert!(repeated.opening_choices().is_none());
    let repeated_ui = cursor.ui().expect("cursor UI");
    assert_eq!(repeated_ui.revision, level_ui_revision.get());
    let api::UiScreen::LevelUp(repeated_level_ui) = &repeated_ui.screen else {
        panic!("repeated frame must keep the level-up screen");
    };
    assert!(repeated_level_ui.offers.is_empty());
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
