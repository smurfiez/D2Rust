//! Contract tests for the bounded Bevy-free Normal session driver.
//!
//! Every session is built from the compiled-in verified Normal runtime bundle
//! through the real public `NormalSession` constructors; commands, transitions
//! and windows only use the session's explicit typed surface. No test drives a
//! private controller, injects a synthetic game, fabricates a UI revision or
//! depends on Bevy.

use d2s_client_api as api;
use d2s_content::normal_runtime::normal_static_content;
use d2s_host::normal_offer_presentation::NormalOfferPresentation;
use d2s_host::{
    MAX_PENDING_NORMAL_INPUT_EVENTS, NormalCommandAction, NormalCommandInput, NormalController,
    NormalHostError, NormalInputError, NormalInputOutcome, NormalInputRejectReason,
    NormalMoveInput, NormalOpeningOfferFacts, NormalPresentationStep, NormalSession,
    NormalSessionAction, NormalSessionActionOutcome, NormalSessionAdvance, NormalSessionError,
    capture_normal_level_up_offer, hero_appearance, normal_actor_appearance,
    publish_normal_presentation,
};
use d2s_sim as sim;
use d2s_sim::game::{Game, LevelUpOffer, NormalGameInit, NormalStagedFixture, PlayState, SimError};
use d2s_sim::host::{FrameTimeError, MAX_TICKS_PER_FRAME, TICK_SECONDS};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::movement::{HERO_SPEED_PER_TICK_RAW, MotionStage, MovementError};
use d2s_sim::normal_world::{
    NormalWorldActorAnimation, NormalWorldScenarioKind, StagedSpawnRequest,
};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition};
use d2s_sim::skill_casts::SkillKind;
use d2s_sim::{CommandId, CommandRejectKind, SessionId, SimEvent, Tick, UiRevision};

const SESSION: u64 = 42;
const SEED: u32 = 0x1234_5678;

fn session_id() -> SessionId {
    SessionId::new(SESSION).expect("safe session id")
}

fn sim_tick(raw: u64) -> Tick {
    Tick::new(raw).expect("safe tick")
}

fn command_id(raw: u64) -> CommandId {
    CommandId::new(raw).expect("safe command id")
}

fn fallen_far() -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 1000).expect("bounded far spawn"),
        WorldFacing::EAST,
    )
}

fn pinned_far_fixture() -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, vec![fallen_far()])
}

fn canonical_first_hand_fixture() -> NormalStagedFixture {
    NormalStagedFixture::canonical_first_hand(vec![fallen_far()])
}

fn staged_session(seed: u32, fixture: NormalStagedFixture) -> NormalSession {
    let content = normal_static_content().expect("verified normal runtime bundle");
    NormalSession::new_staged(
        NormalGameInit::fresh_start(seed, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("fresh staged Normal session")
}

fn pinned_far_session() -> NormalSession {
    staged_session(SEED, pinned_far_fixture())
}

fn canonical_first_hand_session() -> NormalSession {
    staged_session(SEED, canonical_first_hand_fixture())
}

fn movement_only_session() -> NormalSession {
    let content = normal_static_content().expect("verified normal runtime bundle");
    NormalSession::new(
        NormalGameInit::fresh_start(SEED, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("fresh movement-only Normal session")
}

fn staged_controller(seed: u32, fixture: NormalStagedFixture) -> NormalController {
    let content = normal_static_content().expect("verified normal runtime bundle");
    let game = Game::new_normal_staged(
        NormalGameInit::fresh_start(seed, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests");
    NormalController::from_game(game).expect("fresh staged Normal host")
}

fn move_input(id: u64, revision: UiRevision, movement: NormalMoveInput) -> NormalCommandInput {
    NormalCommandInput::new(
        command_id(id),
        Some(revision),
        NormalCommandAction::Move(movement),
    )
}

fn direction_input(id: u64, revision: UiRevision, x: i32, y: i32) -> NormalCommandInput {
    move_input(
        id,
        revision,
        NormalMoveInput::direction(x, y).expect("canonical full-deflection direction"),
    )
}

fn stop_input(id: u64, revision: UiRevision) -> NormalCommandInput {
    move_input(id, revision, NormalMoveInput::stop())
}

fn pick_input(id: u64, revision: UiRevision, skill: OpeningSkill) -> NormalCommandInput {
    NormalCommandInput::with_ui_revision(
        command_id(id),
        revision,
        NormalCommandAction::PickOpeningCard { skill },
    )
}

fn cursor_ui_revision(cursor: &api::FrameCursor) -> UiRevision {
    let revision = cursor.ui().expect("accepted displayed UI").revision;
    UiRevision::new(revision).expect("bounded displayed UI revision")
}

fn apply_step(cursor: &mut api::FrameCursor, step: &NormalPresentationStep) -> api::ApplyReceipt {
    cursor
        .apply(step.frame().clone())
        .expect("paired sealed frame applies to the consumer cursor")
}

fn apply_advance_step(
    cursor: &mut api::FrameCursor,
    advance: &NormalSessionAdvance,
) -> api::ApplyReceipt {
    let step = advance
        .presentation
        .as_ref()
        .expect("window must publish the paired step");
    let receipt = apply_step(cursor, step);
    assert!(matches!(
        receipt.outcome,
        api::ApplyOutcome::KeyframeApplied | api::ApplyOutcome::DeltaApplied
    ));
    receipt
}

fn expected_snapshot(session: &NormalSession, seq: u64) -> api::SnapshotId {
    let meta = session.frame_meta().expect("controller frame metadata");
    api::SnapshotId::new(meta.session, meta.generation, seq)
}

fn position_raw(session: &NormalSession) -> (i32, i32) {
    let position = session
        .view()
        .normal()
        .expect("normal state")
        .movement
        .position();
    (position.x.raw(), position.y.raw())
}

#[derive(Clone, Debug, PartialEq)]
struct AuthorityFingerprint {
    tick: Tick,
    ui_revision: UiRevision,
    state: PlayState,
    offer_hand: Option<sim::normal_offers::OfferHand>,
    offer_runtime: Option<sim::normal_offers::NormalOfferRuntime>,
    rng: [sim::StreamSnapshot; 3],
    draws: u64,
    position: (i32, i32),
    action: Option<sim::ActionState>,
    pending_commands: usize,
    ledger: sim::CommandLedger,
}

fn authority_fingerprint(view: &sim::GameView<'_>) -> AuthorityFingerprint {
    let position = view.normal().expect("normal state").movement.position();
    AuthorityFingerprint {
        tick: view.tick(),
        ui_revision: view.ui_revision(),
        state: view.state().clone(),
        offer_hand: view.offer_hand().cloned(),
        offer_runtime: view.normal_offer_runtime().cloned(),
        rng: view.rng_snapshots(),
        draws: view.gameplay_draws(),
        position: (position.x.raw(), position.y.raw()),
        action: view.hero().action.clone(),
        pending_commands: view.pending_command_count(),
        ledger: view.command_ledger().clone(),
    }
}

fn fingerprint(session: &NormalSession) -> AuthorityFingerprint {
    authority_fingerprint(&session.view())
}

fn controller_fingerprint(controller: &NormalController) -> AuthorityFingerprint {
    authority_fingerprint(&controller.view())
}

// ---------------------------------------------------------------------------
// 1. Fresh staged/legacy sessions: first paired frame, no automatic action.
// ---------------------------------------------------------------------------

#[test]
fn fresh_staged_fixture_first_window_publishes_idle_hud_without_auto_actions() {
    let mut session = canonical_first_hand_session();
    let mut cursor = api::FrameCursor::new();
    let before = fingerprint(&session);
    assert_eq!(before.tick, sim_tick(0));
    assert_eq!(before.ui_revision, UiRevision::INITIAL);
    assert!(before.action.is_none(), "no card may be auto-picked");
    assert_eq!(before.position, (0, 0));
    assert_eq!(before.draws, 0);
    assert_eq!(before.pending_commands, 0);

    let mut advance = session.advance_window(0.0).expect("first window");
    assert_eq!(advance.input, NormalInputOutcome::Idle);
    assert!(advance.between_tick.is_none());
    assert_eq!(advance.frame.planned_ticks, 0);
    assert_eq!(advance.frame.ticks_executed, 0);
    assert_eq!(advance.frame.tick, sim_tick(0));
    assert_eq!(advance.frame.state, PlayState::Playing);
    assert!(advance.frame.events.is_empty());

    let step = advance
        .presentation
        .take()
        .expect("first window always publishes");
    assert_eq!(step.snapshot_seq(), 1);
    assert_eq!(step.tick(), api::Tick::new(0));
    assert_eq!(step.session(), api::SessionId::new(SESSION));
    assert_eq!(step.generation(), api::GenerationId::new(0));
    assert!(step.frame().is_keyframe());
    assert_eq!(step.frame().header().tick, api::Tick::new(0));
    step.validate_expected_identity(step.snapshot(), step.tick())
        .expect("step identity is self-consistent");
    assert_eq!(step.hero_motion().stage(), MotionStage::Idle);
    let fixture = step.fixture().expect("actual staged fixture marker");
    assert_eq!(fixture.scenario(), NormalWorldScenarioKind::StagedFixture);
    assert!(fixture.staged_fixture());
    assert_eq!(
        fixture.opening(),
        sim::game::NormalFixtureOpening::CanonicalFirstHand
    );
    assert!(step.opening_choices().is_none());

    // Controller frame metadata agrees with the sealed paired identity.
    let meta = session.frame_meta().expect("controller frame metadata");
    assert_eq!(meta.session, step.session());
    assert_eq!(meta.generation, step.generation());
    assert_eq!(meta.tick, step.tick());
    assert_eq!(step.frame().header().tick_duration, meta.tick_duration);

    let receipt = apply_step(&mut cursor, &step);
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    let ui = cursor.ui().expect("accepted displayed UI");
    assert_eq!(ui.revision, UiRevision::INITIAL.get());
    let api::UiScreen::Hud(hud) = &ui.screen else {
        panic!("fresh Normal run displays the HUD, got {:?}", ui.screen);
    };
    assert_eq!(hud.life, 80);
    assert_eq!(hud.max_life, 80);
    assert_eq!(hud.elapsed_ticks, 0);
    let hero = cursor.entities().next().expect("keyframe carries the hero");
    assert_eq!(
        hero.animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
    // Hero animation facts are never fabricated for the staged actor either.
    assert!(
        cursor
            .entities()
            .all(|entity| !matches!(entity.animation, api::ClientAnimation::Known(_)))
    );

    // No authoritative movement, pick, cast or RNG draw happened before caller input.
    assert_eq!(fingerprint(&session), before);

    // Pinned staged fixture preserves its explicit fixture opening marker; the
    // pinned skill is fixture setup, not an auto-pick or cast.
    let mut pinned = pinned_far_session();
    let pinned_before = fingerprint(&pinned);
    assert_eq!(
        pinned_before.action.as_ref().map(|action| action.skill),
        Some(OpeningSkill::FireBolt)
    );
    let mut pinned_cursor = api::FrameCursor::new();
    let mut pinned_advance = pinned.advance_window(0.0).expect("pinned first window");
    let pinned_step = pinned_advance.presentation.take().expect("first publishes");
    assert_eq!(pinned_step.snapshot_seq(), 1);
    assert_eq!(pinned_step.hero_motion().stage(), MotionStage::Idle);
    let pinned_fixture = pinned_step.fixture().expect("staged fixture marker");
    assert_eq!(
        pinned_fixture.opening(),
        sim::game::NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );
    assert!(pinned_step.opening_choices().is_none());
    apply_step(&mut pinned_cursor, &pinned_step);
    let api::UiScreen::Hud(pinned_hud) = &pinned_cursor.ui().expect("pinned HUD").screen else {
        panic!("pinned run displays the HUD");
    };
    assert_eq!(pinned_hud.life, 80);
    assert_eq!(pinned_hud.max_life, 80);
    // No tick executed: nothing cast or moved yet.
    assert_eq!(pinned_advance.frame.planned_ticks, 0);
    assert_eq!(fingerprint(&pinned), pinned_before);

    // Legacy movement-only Normal keeps no staged fixture marker and still
    // reports the real opening hand only at tick 1, never before.
    let mut legacy = movement_only_session();
    let mut legacy_cursor = api::FrameCursor::new();
    let mut legacy_advance = legacy.advance_window(0.0).expect("legacy first window");
    let legacy_step = legacy_advance.presentation.take().expect("first publishes");
    assert!(legacy_step.fixture().is_none());
    assert!(legacy_step.opening_choices().is_none());
    assert_eq!(legacy_step.hero_motion().stage(), MotionStage::Idle);
    apply_step(&mut legacy_cursor, &legacy_step);
    assert!(matches!(
        legacy_cursor.ui().expect("legacy HUD").screen,
        api::UiScreen::Hud(_)
    ));
    assert!(legacy.view().hero().action.is_none());
}

// ---------------------------------------------------------------------------
// 2. Ordered logical commands, canonical movement, exact frames and publication.
// ---------------------------------------------------------------------------

#[test]
fn directional_inputs_apply_in_order_and_exact_frames_progress_canonically() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();

    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    assert_eq!(first_step.snapshot_seq(), 1);
    apply_step(&mut cursor, &first_step);
    let initial_revision = cursor_ui_revision(&cursor);
    assert_eq!(initial_revision, UiRevision::INITIAL);

    // Two typed inputs in one ordered cohort: east then north. Both are admitted
    // with contiguous sequence positions in order; the later per-tick intent
    // replaces the earlier one exactly like the canonical controller contract.
    session
        .enqueue_input(direction_input(1, initial_revision, 65_536, 0))
        .expect("bounded enqueue");
    session
        .enqueue_input(direction_input(2, initial_revision, 0, 65_536))
        .expect("bounded enqueue");
    let advance = session
        .advance_window(TICK_SECONDS)
        .expect("input window advances one tick");
    let NormalInputOutcome::Commands(receipt) = &advance.input else {
        panic!("expected admitted command receipt, got {:?}", advance.input);
    };
    assert_eq!(receipt.admitted, vec![command_id(1), command_id(2)]);
    assert_eq!(receipt.target_tick, sim_tick(1));
    assert_eq!(receipt.next_seq, Some(2));
    assert!(advance.between_tick.is_none());
    assert_eq!(advance.frame.planned_ticks, 1);
    assert_eq!(advance.frame.ticks_executed, 1);
    assert_eq!(advance.frame.tick, sim_tick(1));
    assert_eq!(
        position_raw(&session),
        (0, HERO_SPEED_PER_TICK_RAW),
        "later north intent replaces earlier east intent in order"
    );
    assert_eq!(session.view().pending_command_count(), 0);
    assert_eq!(session.pending_input_count(), 0);
    assert_eq!(advance.frame.state, PlayState::Playing);
    let step = advance
        .presentation
        .as_ref()
        .expect("changed tick publishes");
    assert_eq!(step.tick(), api::Tick::new(1));
    assert!(matches!(
        step.hero_motion().stage(),
        MotionStage::Direction(_)
    ));
    assert_eq!(
        step.hero_motion().stage(),
        session.view().normal().expect("normal").movement.stage()
    );
    let receipt = apply_advance_step(&mut cursor, &advance);
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);

    // Exact 1 second total: 30 frames of 1/30 s produce exactly 30 ticks and
    // canonical per-tick movement (5 units = 327680 raw per tick), publishing
    // one delta step per changed tick and never more than one per window.
    let mut last_seq = step.snapshot_seq();
    for _ in 0..29 {
        let advance = session.advance_window(TICK_SECONDS).expect("frame window");
        assert_eq!(advance.frame.planned_ticks, 1);
        assert_eq!(advance.frame.ticks_executed, 1);
        let step = advance
            .presentation
            .as_ref()
            .expect("changed tick publishes");
        assert_eq!(step.snapshot_seq(), last_seq + 1);
        assert_eq!(
            step.frame().header().base.map(|base| base.seq),
            Some(last_seq),
            "each changed-tick frame is the exact delta successor of the previous sealed frame"
        );
        last_seq = step.snapshot_seq();
        apply_advance_step(&mut cursor, &advance);
    }
    assert_eq!(session.view().tick(), sim_tick(30));
    assert_eq!(
        position_raw(&session),
        (0, HERO_SPEED_PER_TICK_RAW * 30),
        "one authoritative second of 1/30 frames moves 30 canonical ticks"
    );
    let ui = cursor.ui().expect("displayed HUD");
    assert_eq!(ui.revision, session.view().ui_revision().get());
    let api::UiScreen::Hud(hud) = &ui.screen else {
        panic!("playing Normal run displays the HUD");
    };
    assert_eq!(hud.elapsed_ticks, 30);

    // A zero-elapsed window with an unchanged tick/UI is not published and does
    // not advance or duplicate anything (renderer cadence never drives ticks).
    let before_idle = fingerprint(&session);
    let idle = session.advance_window(0.0).expect("zero-elapsed window");
    assert_eq!(idle.input, NormalInputOutcome::Idle);
    assert!(idle.between_tick.is_none());
    assert_eq!(idle.frame.planned_ticks, 0);
    assert_eq!(idle.frame.ticks_executed, 0);
    assert!(idle.presentation.is_none());
    assert_eq!(fingerprint(&session), before_idle);
    assert_eq!(
        cursor.snapshot(),
        Some(expected_snapshot(&session, last_seq))
    );

    // Stop returns to the authoritative Idle stage without moving position.
    let stop_revision = cursor_ui_revision(&cursor);
    session
        .enqueue_input(stop_input(3, stop_revision))
        .expect("bounded enqueue");
    let stopped = session.advance_window(TICK_SECONDS).expect("stop window");
    let NormalInputOutcome::Commands(stop_receipt) = &stopped.input else {
        panic!("stop admission expected");
    };
    assert_eq!(stop_receipt.admitted, vec![command_id(3)]);
    assert_eq!(stop_receipt.target_tick, sim_tick(31));
    assert_eq!(stop_receipt.next_seq, Some(1));
    assert_eq!(stopped.frame.ticks_executed, 1);
    assert_eq!(stopped.frame.tick, sim_tick(31));
    assert_eq!(position_raw(&session), (0, HERO_SPEED_PER_TICK_RAW * 30));
    let stop_step = stopped.presentation.as_ref().expect("stop tick publishes");
    assert_eq!(stop_step.hero_motion().stage(), MotionStage::Idle);
    assert_eq!(stop_step.snapshot_seq(), last_seq + 1);
    apply_advance_step(&mut cursor, &stopped);

    // A repeated command id is rejected by the canonical ledger (never
    // duplicated); the queue is retained for explicit handling.
    session
        .enqueue_input(stop_input(3, cursor_ui_revision(&cursor)))
        .expect("bounded enqueue");
    let before_reject = fingerprint(&session);
    let error = session
        .advance_window(0.0)
        .expect_err("duplicate command id must be rejected");
    assert!(matches!(
        error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if rejection.command_ids == vec![command_id(3)]
                && matches!(rejection.reasons[0].kind, CommandRejectKind::DuplicateCommandId)
    ));
    assert_eq!(fingerprint(&session), before_reject);
    assert_eq!(session.pending_input_count(), 1);
    assert_eq!(session.clear_pending_inputs().len(), 1);
}

// ---------------------------------------------------------------------------
// 3. Opening tick: real displayed cards, guarded pick, between-tick resolution.
// ---------------------------------------------------------------------------

#[test]
fn opening_tick_exposes_displayed_cards_and_pick_resolves_between_ticks_without_aging() {
    let mut session = canonical_first_hand_session();
    let mut cursor = api::FrameCursor::new();

    let mut initial = session.advance_window(0.0).expect("initial window");
    let initial_step = initial.presentation.take().expect("initial publication");
    apply_step(&mut cursor, &initial_step);

    // Advance the canonical opening tick: the three-card opening offer opens at
    // the end of tick 1 and catch-up stops immediately.
    let opening_window = session
        .advance_window(TICK_SECONDS)
        .expect("opening tick window");
    assert_eq!(opening_window.frame.planned_ticks, 1);
    assert_eq!(opening_window.frame.ticks_executed, 1);
    assert_eq!(opening_window.frame.tick, sim_tick(1));
    assert!(opening_window.frame.interrupted);
    assert!(matches!(opening_window.frame.state, PlayState::LevelUp(_)));
    assert!(opening_window.frame.events.iter().any(|event| matches!(
        event,
        SimEvent::OfferOpened {
            offer: LevelUpOffer::OpeningFirstPick,
            ..
        }
    )));
    let actual_cards = match session.view().state() {
        PlayState::LevelUp(level) => {
            assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
            level.cards.clone()
        }
        other => panic!("expected opening level-up state, got {other:?}"),
    };
    assert_eq!(actual_cards.len(), 3);
    let opening_step = opening_window
        .presentation
        .as_ref()
        .expect("offer tick publishes the real cards");
    assert_eq!(opening_step.snapshot_seq(), 2);
    assert_eq!(opening_step.tick(), api::Tick::new(1));
    assert!(opening_step.opening_choices().is_some());
    let choices = opening_step
        .opening_choices()
        .expect("actual displayed opening hand");
    assert_eq!(choices.len(), 3);
    for (position, (choice, card)) in choices
        .choices()
        .iter()
        .zip(actual_cards.iter())
        .enumerate()
    {
        assert_eq!(choice.index(), position as u8);
        assert_eq!(choice.skill(), card.skill);
        assert_eq!(choice.level(), card.level);
    }
    apply_advance_step(&mut cursor, &opening_window);
    let opening_ui = cursor.ui().expect("displayed opening UI");
    assert_eq!(opening_ui.revision, session.view().ui_revision().get());
    let api::UiScreen::LevelUp(level_ui) = &opening_ui.screen else {
        panic!("opening offer must display the LevelUp screen");
    };
    assert_eq!(level_ui.offers.len(), 3);

    // Pick an actually displayed card using the UI revision of the displayed
    // frame at the actual UI event (not a wall-clock stamp).
    let chosen = *choices.choices().get(1).expect("middle displayed card");
    assert_eq!(chosen.index(), 1);
    let opening_revision = cursor_ui_revision(&cursor);
    let other_offered = choices
        .choices()
        .iter()
        .find(|choice| choice.index() != chosen.index())
        .expect("another displayed card");

    // Two picks in one cohort are atomically rejected by canonical admission
    // (one tick intent); nothing is admitted, the queue is retained, and the
    // window neither advances the clock nor publishes.
    session
        .enqueue_input(pick_input(99, opening_revision, chosen.skill()))
        .expect("bounded enqueue");
    session
        .enqueue_input(pick_input(98, opening_revision, other_offered.skill()))
        .expect("bounded enqueue");
    let before_duplicate_pick = fingerprint(&session);
    let clock_before_duplicate_pick = session.clock().clone();
    let duplicate_pick_error = session
        .advance_window(0.0)
        .expect_err("duplicate pick intent for one tick is rejected atomically");
    assert!(matches!(
        duplicate_pick_error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if rejection.command_ids == vec![command_id(99), command_id(98)]
                && rejection.reasons[0].kind == CommandRejectKind::DuplicatePickForTick
    ));
    assert_eq!(fingerprint(&session), before_duplicate_pick);
    assert_eq!(session.clock(), &clock_before_duplicate_pick);
    assert_eq!(session.pending_input_count(), 2);
    assert!(matches!(session.view().state(), PlayState::LevelUp(_)));
    assert!(
        !session
            .view()
            .command_ledger()
            .contains_command_id(command_id(99))
    );
    assert_eq!(session.clear_pending_inputs().len(), 2);

    let before_pick = fingerprint(&session);
    let before_draws = session.view().gameplay_draws();
    session
        .enqueue_input(pick_input(100, opening_revision, chosen.skill()))
        .expect("bounded enqueue");

    let pick_window = session.advance_window(0.0).expect("pick resolution window");
    let NormalInputOutcome::Commands(pick_receipt) = &pick_window.input else {
        panic!("pick admission expected, got {:?}", pick_window.input);
    };
    assert_eq!(pick_receipt.admitted, vec![command_id(100)]);
    assert_eq!(pick_receipt.target_tick, sim_tick(2));
    assert_eq!(pick_receipt.next_seq, Some(1));
    let between = pick_window
        .between_tick
        .as_ref()
        .expect("between-tick resolution applied the admitted pick");
    assert_eq!(between.tick, sim_tick(1));
    assert_eq!(between.applied, vec![command_id(100)]);
    assert_eq!(between.state, PlayState::Playing);
    assert!(between.ui_revision.get() > opening_revision.get());
    assert!(between.events.iter().any(|event| matches!(
        event,
        SimEvent::CardPicked { card, index }
            if card.skill == chosen.skill() && *index == chosen.index()
    )));
    // No clock aging and no RNG aging: the pick resolves at the same tick.
    assert_eq!(pick_window.frame.planned_ticks, 0);
    assert_eq!(pick_window.frame.ticks_executed, 0);
    assert_eq!(pick_window.frame.tick, sim_tick(1));
    assert_eq!(pick_window.frame.state, PlayState::Playing);
    assert_eq!(session.view().tick(), before_pick.tick);
    assert_eq!(session.view().rng_snapshots(), before_pick.rng);
    assert_eq!(session.view().gameplay_draws(), before_draws);
    let after_pick = fingerprint(&session);
    assert_eq!(
        after_pick.action.as_ref().map(|a| a.skill),
        Some(chosen.skill())
    );
    assert_eq!(after_pick.ui_revision, between.ui_revision);
    assert_eq!(after_pick.pending_commands, 0);
    assert!(
        session
            .view()
            .normal_world_view()
            .expect("staged world")
            .projectiles
            .is_empty(),
        "card selection never becomes a cast"
    );
    let after_step = pick_window
        .presentation
        .as_ref()
        .expect("UI revision change publishes the HUD");
    assert_eq!(after_step.snapshot_seq(), 3);
    assert_eq!(after_step.tick(), api::Tick::new(1));
    assert!(after_step.opening_choices().is_none());
    assert_eq!(
        after_step.fixture().expect("fixture marker").opening(),
        sim::game::NormalFixtureOpening::CanonicalFirstHand
    );
    apply_advance_step(&mut cursor, &pick_window);
    let hud_ui = cursor.ui().expect("post-pick HUD");
    assert_eq!(hud_ui.revision, between.ui_revision.get());
    let api::UiScreen::Hud(hud) = &hud_ui.screen else {
        panic!("picked opening card returns the UI to HUD");
    };
    assert_eq!(hud.elapsed_ticks, 1);

    // Repeated pick attempt (same command id/guard) is retained and rejected
    // typed with no second grant, no time or RNG change, no publish: the
    // canonical bridge resolves the pick against the now-Playing state.
    session
        .enqueue_input(pick_input(100, opening_revision, chosen.skill()))
        .expect("bounded enqueue");
    let before_repeat = fingerprint(&session);
    let clock_before = session.clock().clone();
    let error = session
        .advance_window(0.0)
        .expect_err("repeated pick must be rejected");
    assert_eq!(
        error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NoOpeningCardOffer { state: "playing" },
        })
    );
    assert_eq!(fingerprint(&session), before_repeat);
    assert_eq!(session.clock(), &clock_before);
    assert_eq!(session.pending_input_count(), 1);
    let cleared = session.clear_pending_inputs();
    assert_eq!(cleared.len(), 1);
    assert_eq!(cleared[0].command_id, command_id(100));
    // No hidden publication of the stale attempt.
    let quiet = session.advance_window(0.0).expect("quiet window");
    assert!(quiet.presentation.is_none());

    // Typed UI revision guard stays canonical: a fresh movement command with
    // the stale opening revision is admitted-stage rejected atomically.
    let stale = previous_revision(session.view().ui_revision());
    session
        .enqueue_input(direction_input(101, stale, 65_536, 0))
        .expect("bounded enqueue");
    let before_guard = fingerprint(&session);
    let guard_error = session
        .advance_window(0.0)
        .expect_err("stale UI revision must be rejected");
    let current = session.view().ui_revision().get();
    assert!(matches!(
        guard_error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StaleUiRevision { expected, found }
                    if expected == current && found == stale.get()
            )
    ));
    assert_eq!(fingerprint(&session), before_guard);
    assert_eq!(session.pending_input_count(), 1);
    assert_eq!(session.clear_pending_inputs().len(), 1);
}

fn previous_revision(current: UiRevision) -> UiRevision {
    assert!(current.get() > 1, "current revision has a predecessor");
    UiRevision::new(current.get() - 1).expect("bounded prior revision")
}

// ---------------------------------------------------------------------------
// 4. Pause/resume transitions and canonical accumulator behavior.
// ---------------------------------------------------------------------------

#[test]
fn pause_resume_use_receiver_transitions_and_canonical_clock_without_burst() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();
    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    apply_step(&mut cursor, &first_step);

    // Build canonical play carry with real playing frames.
    let played = session.advance_window(TICK_SECONDS).expect("playing frame");
    assert_eq!(played.frame.ticks_executed, 1);
    apply_advance_step(&mut cursor, &played);
    let partial = session.advance_window(0.01).expect("partial frame");
    assert_eq!(partial.frame.planned_ticks, 0);
    assert_eq!(partial.frame.ticks_executed, 0);
    assert!(partial.presentation.is_none());
    let carry_before_pause = session.clock().carry_seconds();
    assert!(carry_before_pause > 0.0);

    // Pause is a real receiver transition: same tick, UI revision bump, no RNG.
    let before_pause = fingerprint(&session);
    let transition = match session
        .apply_action(NormalSessionAction::Pause)
        .expect("host pause accepted")
    {
        NormalSessionActionOutcome::Transition(transition) => transition,
        other => panic!("pause must produce a transition, got {other:?}"),
    };
    assert_eq!(transition.tick, sim_tick(1));
    assert_eq!(transition.state, PlayState::Paused);
    assert!(transition.ui_revision.get() > before_pause.ui_revision.get());
    let after_pause = fingerprint(&session);
    assert_eq!(after_pause.tick, before_pause.tick);
    assert_eq!(after_pause.rng, before_pause.rng);
    assert_eq!(after_pause.position, before_pause.position);

    // A stale movement event held while paused fails typed at admission; the
    // controller, queue, and clock are untouched and nothing is published.
    session
        .enqueue_input(direction_input(500, transition.ui_revision, 65_536, 0))
        .expect("bounded enqueue");
    let clock_before_reject = session.clock().clone();
    let error = session
        .advance_window(0.2)
        .expect_err("movement while paused is rejected atomically");
    assert!(matches!(
        error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StateInconsistent {
                    command: "move_direction",
                    state: "paused"
                }
            )
    ));
    assert_eq!(fingerprint(&session), after_pause);
    assert_eq!(session.clock(), &clock_before_reject);
    assert_eq!(session.pending_input_count(), 1);
    assert!(
        !session
            .view()
            .command_ledger()
            .contains_command_id(command_id(500))
    );

    // Order stays explicit: Resume is refused while the receiver queue is not
    // empty; the app clears it by explicit method and retries (no deadlock, no
    // silent drop).
    let blocked_resume = session
        .apply_action(NormalSessionAction::Resume)
        .expect_err("pending inputs block resume");
    assert_eq!(
        blocked_resume,
        NormalInputError::PendingInputsNotCommitted { pending: 1 }
    );
    assert!(matches!(session.view().state(), PlayState::Paused));
    let discarded = session.clear_pending_inputs();
    assert_eq!(discarded.len(), 1);
    assert_eq!(discarded[0].command_id, command_id(500));

    // Now the canonical clock observes the non-playing paused frame: zero ticks,
    // zero carry, interpolation reset, Pause screen published at the same tick.
    let paused_frame = session
        .advance_window(0.2)
        .expect("paused window delivers non-playing frame");
    assert_eq!(paused_frame.frame.planned_ticks, 0);
    assert_eq!(paused_frame.frame.ticks_executed, 0);
    assert_eq!(paused_frame.frame.tick, sim_tick(1));
    assert_eq!(paused_frame.frame.state, PlayState::Paused);
    assert_eq!(session.clock().carry_seconds(), 0.0);
    assert!(paused_frame.frame.interpolation.reset_this_frame);
    let paused_step = paused_frame
        .presentation
        .as_ref()
        .expect("pause UI change publishes at the same tick");
    assert_eq!(paused_step.tick(), api::Tick::new(1));
    assert!(paused_step.opening_choices().is_none());
    apply_advance_step(&mut cursor, &paused_frame);
    let paused_ui = cursor.ui().expect("displayed pause UI");
    assert_eq!(paused_ui.revision, transition.ui_revision.get());
    assert!(matches!(paused_ui.screen, api::UiScreen::Pause));
    let epoch_after_pause = session.clock().interpolation().epoch;

    // Repeated paused frames emit zero ticks, keep carry zero and do not
    // republish unchanged presentation.
    let still_paused = session.advance_window(0.2).expect("still paused");
    assert_eq!(still_paused.frame.planned_ticks, 0);
    assert_eq!(still_paused.frame.ticks_executed, 0);
    assert_eq!(session.clock().carry_seconds(), 0.0);
    assert_eq!(session.clock().interpolation().epoch, epoch_after_pause);
    assert!(!session.clock().interpolation().reset_this_frame);
    assert!(still_paused.presentation.is_none());

    // Resume: receiver transition, same tick, new UI revision, no RNG draw.
    let resume = match session
        .apply_action(NormalSessionAction::Resume)
        .expect("host resume accepted")
    {
        NormalSessionActionOutcome::Transition(transition) => transition,
        other => panic!("resume must produce a transition, got {other:?}"),
    };
    assert_eq!(resume.tick, sim_tick(1));
    assert_eq!(resume.state, PlayState::Playing);
    assert!(resume.ui_revision.get() > transition.ui_revision.get());
    assert_eq!(session.view().rng_snapshots(), after_pause.rng);

    // Resume carries no stale time: a 0.02 s frame starts from zero carry and
    // emits zero ticks (not a burst or 7-tick catch-up); the next 0.015 s frame
    // completes exactly one canonical tick.
    let resumed = session
        .advance_window(0.02)
        .expect("resume frame from zero carry");
    assert_eq!(resumed.frame.planned_ticks, 0);
    assert_eq!(resumed.frame.ticks_executed, 0);
    assert_eq!(resumed.frame.tick, sim_tick(1));
    assert!(resumed.frame.interpolation.reset_this_frame);
    assert!((session.clock().carry_seconds() - 0.02).abs() < 1e-12);
    let resumed_step = resumed
        .presentation
        .as_ref()
        .expect("resume UI change publishes at the same tick");
    assert_eq!(resumed_step.tick(), api::Tick::new(1));
    apply_advance_step(&mut cursor, &resumed);
    assert_eq!(
        cursor.ui().expect("post-resume HUD").revision,
        resume.ui_revision.get()
    );
    let next = session.advance_window(0.015).expect("next playing frame");
    assert_eq!(next.frame.planned_ticks, 1);
    assert_eq!(next.frame.ticks_executed, 1);
    assert_eq!(next.frame.tick, sim_tick(2));
    assert!(session.clock().carry_seconds() < TICK_SECONDS);

    // Large elapsed while playing is bounded by the canonical MAX_FRAME clamp
    // (0.2 s = 6 ticks from zero carry), never a 7-tick catch-up burst; after a
    // pause/resume cycle there is still no stale carry.
    let pause_again = match session
        .apply_action(NormalSessionAction::Pause)
        .expect("second pause")
    {
        NormalSessionActionOutcome::Transition(transition) => transition,
        other => panic!("pause transition expected, got {other:?}"),
    };
    assert_eq!(pause_again.tick, sim_tick(2));
    let paused_again = session.advance_window(0.2).expect("paused frame");
    assert_eq!(paused_again.frame.ticks_executed, 0);
    assert_eq!(session.clock().carry_seconds(), 0.0);
    session
        .apply_action(NormalSessionAction::Resume)
        .expect("second resume");
    let big = session.advance_window(5.0).expect("bounded big frame");
    assert_eq!(big.frame.planned_ticks, 6);
    assert_eq!(big.frame.ticks_executed, 6);
    assert!(
        big.frame.planned_ticks <= MAX_TICKS_PER_FRAME,
        "planned ticks stay within the canonical per-frame bound"
    );
    assert!(session.clock().carry_seconds() < TICK_SECONDS);
}

// ---------------------------------------------------------------------------
// 5. Invalid frame seconds: stage-scoped typed Game errors.
// ---------------------------------------------------------------------------

#[test]
fn invalid_frame_seconds_are_typed_and_preserve_stage_boundaries() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();
    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    apply_step(&mut cursor, &first_step);

    // Empty pending queue: invalid frame seconds are typed Game errors and
    // nothing before stage 3 changed anything.
    let before = fingerprint(&session);
    let clock_before = session.clock().clone();
    let snapshot_before = cursor.snapshot();
    for (seconds, expected) in [
        (f64::NAN, FrameTimeError::NonFinite),
        (f64::INFINITY, FrameTimeError::NonFinite),
        (f64::NEG_INFINITY, FrameTimeError::NonFinite),
        (-0.001, FrameTimeError::Negative),
    ] {
        let error = session
            .advance_window(seconds)
            .expect_err("invalid frame seconds must fail typed");
        assert_eq!(
            error,
            NormalSessionError::Advance(SimError::FrameTime(expected)),
            "the controller's public frame-time validation owns the error"
        );
        assert_eq!(fingerprint(&session), before);
        assert_eq!(session.clock(), &clock_before);
    }

    // An invalid frame did not publish or move the cursor; a valid unchanged
    // window still has nothing new to publish.
    let quiet = session.advance_window(0.0).expect("valid no-op window");
    assert!(quiet.presentation.is_none());
    assert_eq!(fingerprint(&session), before);
    assert_eq!(cursor.snapshot(), snapshot_before);

    // Input admitted before NaN: the stage 3 frame-time failure applies only to
    // the clock/tick/host-frame outcome and does NOT roll back the earlier
    // input admission of the same window. The receiver queue is drained into
    // the canonical ledger/queue, while tick, position, RNG and accumulator are
    // untouched and nothing is published.
    let revision = cursor_ui_revision(&cursor);
    let before_input = fingerprint(&session);
    let clock_before_input = session.clock().clone();
    session
        .enqueue_input(direction_input(55, revision, 65_536, 0))
        .expect("bounded enqueue");
    assert_eq!(session.pending_input_count(), 1);
    let nan_error = session
        .advance_window(f64::NAN)
        .expect_err("NaN frame time fails typed after admission");
    assert_eq!(
        nan_error,
        NormalSessionError::Advance(SimError::FrameTime(FrameTimeError::NonFinite))
    );
    assert_eq!(
        session.pending_input_count(),
        0,
        "receiver queue committed and drained before the frame-time call"
    );
    let after_reject = fingerprint(&session);
    assert_eq!(after_reject.tick, before_input.tick);
    assert_eq!(after_reject.tick, sim_tick(0));
    assert_eq!(after_reject.ui_revision, before_input.ui_revision);
    assert_eq!(after_reject.rng, before_input.rng);
    assert_eq!(after_reject.draws, before_input.draws);
    assert_eq!(after_reject.position, before_input.position);
    assert_eq!(after_reject.action, before_input.action);
    assert_eq!(after_reject.pending_commands, 1);
    assert!(
        after_reject.ledger.contains_command_id(command_id(55)),
        "admitted command id is in the canonical ledger"
    );
    {
        let view = session.view();
        let pending = view
            .pending_commands()
            .next()
            .expect("admitted command retained in the controller queue");
        assert_eq!(pending.id(), command_id(55));
        assert_eq!(pending.target_tick(), sim_tick(1));
        assert_eq!(pending.seq(), 0);
        assert_eq!(pending.expected_ui_revision(), Some(revision.get()));
    }
    assert_eq!(
        session.clock(),
        &clock_before_input,
        "the rejected advance did not touch the accumulator"
    );
    assert_eq!(cursor.snapshot(), snapshot_before);

    // Other invalid frame times keep the already-admitted command pending and
    // still do not advance tick, RNG, UI or accumulator.
    let after_load = fingerprint(&session);
    for (seconds, expected) in [
        (f64::INFINITY, FrameTimeError::NonFinite),
        (f64::NEG_INFINITY, FrameTimeError::NonFinite),
        (-0.001, FrameTimeError::Negative),
    ] {
        let error = session
            .advance_window(seconds)
            .expect_err("invalid frame time keeps failing typed");
        assert_eq!(
            error,
            NormalSessionError::Advance(SimError::FrameTime(expected))
        );
        assert_eq!(fingerprint(&session), after_load);
        assert_eq!(session.clock(), &clock_before_input);
    }

    // Reference sibling: same session/fresh controller and input, advanced once
    // with a valid frame and no rejected attempt. A single valid retry here
    // must produce identical authority and sealed frame (input executed once,
    // not duplicated or reprocessed).
    let mut sibling = pinned_far_session();
    let mut sibling_cursor = api::FrameCursor::new();
    let mut sibling_first = sibling.advance_window(0.0).expect("sibling initial window");
    let sibling_first_step = sibling_first
        .presentation
        .take()
        .expect("sibling initial publication");
    apply_step(&mut sibling_cursor, &sibling_first_step);
    sibling
        .enqueue_input(direction_input(
            55,
            cursor_ui_revision(&sibling_cursor),
            65_536,
            0,
        ))
        .expect("sibling bounded enqueue");
    let sibling_valid = sibling
        .advance_window(TICK_SECONDS)
        .expect("sibling valid frame");
    let sibling_digest = sibling_valid
        .presentation
        .as_ref()
        .expect("sibling tick publishes")
        .frame()
        .digest();

    let valid = session
        .advance_window(TICK_SECONDS)
        .expect("valid retry executes the already-admitted input once");
    // Admission already happened in the failed window, so the retry's input
    // stage is Idle: the command is neither re-admitted nor duplicated.
    assert_eq!(valid.input, NormalInputOutcome::Idle);
    assert_eq!(session.pending_input_count(), 0);
    assert_eq!(
        session.view().next_expected_seq_for_tick(sim_tick(1)),
        Some(1),
        "exactly one sequence slot was consumed by the single admission"
    );
    assert_eq!(valid.frame.ticks_executed, 1);
    assert_eq!(valid.frame.tick, sim_tick(1));
    assert_eq!(position_raw(&session), (HERO_SPEED_PER_TICK_RAW, 0));
    assert_eq!(session.view().pending_command_count(), 0);
    assert_eq!(session.pending_input_count(), 0);
    assert_eq!(
        fingerprint(&session),
        fingerprint(&sibling),
        "one valid retry matches the uninterrupted sibling exactly"
    );
    let step = valid
        .presentation
        .as_ref()
        .expect("valid retry publishes at the next sequence");
    assert_eq!(
        step.snapshot_seq(),
        2,
        "no sequence consumed by rejected advance"
    );
    assert_eq!(step.tick(), api::Tick::new(1));
    assert_eq!(step.frame().digest(), sibling_digest);
    apply_advance_step(&mut cursor, &valid);
    let api::UiScreen::Hud(hud) = &cursor.ui().expect("HUD").screen else {
        panic!("playing Normal run displays the HUD");
    };
    assert_eq!(hud.elapsed_ticks, 1);

    // The direction then continues canonically one tick at a time with no
    // duplicate command application.
    let next = session
        .advance_window(TICK_SECONDS)
        .expect("next canonical tick");
    assert_eq!(next.frame.ticks_executed, 1);
    assert_eq!(next.frame.tick, sim_tick(2));
    assert_eq!(position_raw(&session), (HERO_SPEED_PER_TICK_RAW * 2, 0));
    apply_advance_step(&mut cursor, &next);

    // Large elapsed seconds remain clamped by the canonical Game/accumulator
    // policy: 5.0 s simulates only 0.2 s (6 ticks from near-zero carry), never
    // 150 or a 7-tick catch-up burst.
    let large = session.advance_window(5.0).expect("large elapsed bounded");
    assert_eq!(large.frame.planned_ticks, 6);
    assert_eq!(large.frame.ticks_executed, 6);
    assert_eq!(large.frame.tick, sim_tick(8));
    assert!(large.frame.planned_ticks <= MAX_TICKS_PER_FRAME);
    assert!(session.clock().carry_seconds() < TICK_SECONDS);
    let step = large
        .presentation
        .as_ref()
        .expect("tick change publishes bounded result");
    assert_eq!(step.tick(), api::Tick::new(8));
    apply_advance_step(&mut cursor, &large);
    let api::UiScreen::Hud(hud) = &cursor.ui().expect("HUD").screen else {
        panic!("playing Normal run displays the HUD");
    };
    assert_eq!(hud.elapsed_ticks, 8);

    // Between-tick opening-pick resolution already committed in stage 2 is
    // likewise preserved when stage 3 rejects NaN: the retry re-runs neither
    // admission nor the between-tick resolution and advances zero ticks.
    let mut offer_session = canonical_first_hand_session();
    let mut offer_cursor = api::FrameCursor::new();
    let mut offer_first = offer_session.advance_window(0.0).expect("offer initial");
    let offer_first_step = offer_first
        .presentation
        .take()
        .expect("offer initial publication");
    apply_step(&mut offer_cursor, &offer_first_step);
    let opening = offer_session
        .advance_window(TICK_SECONDS)
        .expect("opening tick window");
    let chosen = *opening
        .presentation
        .as_ref()
        .expect("opening offer publishes")
        .opening_choices()
        .expect("actual opening choices")
        .choices()
        .first()
        .expect("first displayed card");
    apply_advance_step(&mut offer_cursor, &opening);
    let offer_revision = cursor_ui_revision(&offer_cursor);
    assert!(offer_revision.get() > 1);
    let rng_before_pick = offer_session.view().rng_snapshots();
    let draws_before_pick = offer_session.view().gameplay_draws();
    offer_session
        .enqueue_input(pick_input(77, offer_revision, chosen.skill()))
        .expect("bounded enqueue");
    let pick_nan_error = offer_session
        .advance_window(f64::NAN)
        .expect_err("NaN after between-tick pick is stage-3 typed");
    assert_eq!(
        pick_nan_error,
        NormalSessionError::Advance(SimError::FrameTime(FrameTimeError::NonFinite))
    );
    assert_eq!(offer_session.pending_input_count(), 0);
    assert_eq!(offer_session.view().pending_command_count(), 0);
    assert_eq!(offer_session.view().state(), &PlayState::Playing);
    assert_eq!(offer_session.view().tick(), sim_tick(1));
    assert_eq!(offer_session.view().rng_snapshots(), rng_before_pick);
    assert_eq!(offer_session.view().gameplay_draws(), draws_before_pick);
    assert!(
        offer_session
            .view()
            .command_ledger()
            .contains_command_id(command_id(77))
    );
    assert_eq!(
        offer_session
            .view()
            .hero()
            .action
            .as_ref()
            .map(|action| action.skill),
        Some(chosen.skill())
    );
    let pick_retry = offer_session
        .advance_window(0.0)
        .expect("valid retry after pick+NaN");
    assert_eq!(pick_retry.input, NormalInputOutcome::Idle);
    assert!(pick_retry.between_tick.is_none());
    assert_eq!(pick_retry.frame.planned_ticks, 0);
    assert_eq!(pick_retry.frame.tick, sim_tick(1));
    let pick_retry_step = pick_retry
        .presentation
        .as_ref()
        .expect("HUD revision change still publishes once");
    assert_eq!(pick_retry_step.snapshot_seq(), 3);
    assert_eq!(pick_retry_step.tick(), api::Tick::new(1));
    assert!(pick_retry_step.opening_choices().is_none());
    apply_advance_step(&mut offer_cursor, &pick_retry);
    let api::UiScreen::Hud(hud) = &offer_cursor.ui().expect("post-pick HUD").screen else {
        panic!("picked opening card returns the UI to HUD");
    };
    assert_eq!(hud.elapsed_ticks, 1);
}

#[test]
fn frame_time_validation_preserves_existing_accumulator_carry_and_interpolation() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();
    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    apply_step(&mut cursor, &first_step);

    // Build real playing carry/interpolation state before invalid frame-time
    // validation; the accumulator validation error must not interrupt it.
    let partial = session.advance_window(0.01).expect("partial playing frame");
    assert_eq!(partial.frame.planned_ticks, 0);
    assert_eq!(partial.frame.ticks_executed, 0);
    assert!(partial.presentation.is_none());
    let clock_before = session.clock().clone();
    let carry = clock_before.carry_seconds();
    assert!((carry - 0.01).abs() < 1e-12);
    let interpolation = clock_before.interpolation();
    assert!(interpolation.active);
    assert!(!interpolation.reset_this_frame);
    let epoch = interpolation.epoch;
    assert!(epoch > 0);

    let before = fingerprint(&session);
    let snapshot_before = cursor.snapshot();
    for (seconds, expected) in [
        (f64::NAN, FrameTimeError::NonFinite),
        (f64::INFINITY, FrameTimeError::NonFinite),
        (f64::NEG_INFINITY, FrameTimeError::NonFinite),
        (-0.001, FrameTimeError::Negative),
    ] {
        let error = session
            .advance_window(seconds)
            .expect_err("frame-time validation fails typed before ticking");
        assert_eq!(
            error,
            NormalSessionError::Advance(SimError::FrameTime(expected))
        );
        assert_eq!(
            session.clock(),
            &clock_before,
            "FrameTime validation keeps the accumulator bytes, carry and interpolation unchanged"
        );
        assert!((session.clock().carry_seconds() - carry).abs() < 1e-12);
        assert_eq!(session.clock().interpolation().epoch, epoch);
        assert!(session.clock().interpolation().active);
        assert!(!session.clock().interpolation().reset_this_frame);
        assert_eq!(fingerprint(&session), before);
        assert_eq!(cursor.snapshot(), snapshot_before);
    }

    // The preserved carry participates exactly once in the next valid frame:
    // 0.01 s carry + 0.03 s frame completes one canonical tick.
    let valid = session.advance_window(0.03).expect("next valid frame");
    assert_eq!(valid.frame.planned_ticks, 1);
    assert_eq!(valid.frame.ticks_executed, 1);
    assert_eq!(valid.frame.tick, sim_tick(1));
    assert!(session.clock().carry_seconds() < TICK_SECONDS);
    apply_advance_step(&mut cursor, &valid);
}

// ---------------------------------------------------------------------------
// 6. Explicit unsupported non-opening offer freezes without opening/grant.
// ---------------------------------------------------------------------------

#[test]
fn normal_level_two_offer_publishes_checked_normal_offer_with_same_view_facts() {
    // Test-only staged fixture: five Fallen close to the hero so pinned Fire Bolt
    // kills them and the pickup phase collects exactly 5 XP (level 2). The offer
    // opens at tick 103 with immutable epoch 1, offered cards in roll order and the
    // world-owned pending level consumed at display.
    let mut session = staged_session(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    );
    let mut cursor = api::FrameCursor::new();
    let arrival = drive_to_normal_offer(&mut session, &mut cursor);
    let presentation = &arrival.presentation;
    assert_eq!(arrival.window_start_tick, sim_tick(102));
    assert_eq!(session.view().tick(), sim_tick(103));
    assert_eq!(arrival.last_published_tick, api::Tick::new(103));
    assert_eq!(arrival.last_published_seq, cursor.snapshot().unwrap().seq);
    let api::UiScreen::NormalOffer(cursor_offer) = &cursor.ui().unwrap().screen else {
        panic!("offer arrival publishes UiScreen::NormalOffer into the cursor");
    };
    let frame = presentation.frame();
    let facts = presentation.facts();
    assert_eq!(frame, cursor_offer.as_ref());
    assert_eq!(frame.identity().tick(), api::Tick::new(103));
    assert_eq!(frame.identity().session(), api::SessionId::new(SESSION));
    assert_eq!(frame.identity().generation(), api::GenerationId::new(0));
    assert_eq!(
        frame.identity().ui_revision(),
        session.view().ui_revision().get()
    );
    assert_eq!(
        presentation.frame().identity().ui_revision(),
        presentation.facts().ui_revision().get()
    );
    assert_eq!(facts.session_id(), session.view().session_id());
    assert_eq!(facts.generation_id(), session.view().generation_id());
    assert_eq!(facts.authority_tick(), session.view().tick());
    assert_eq!(facts.ui_revision(), session.view().ui_revision());
    assert_eq!(
        facts.creation(),
        sim::normal_offers::OfferCreationKind::NormalLevelUp
    );
    assert_eq!(frame.epoch().get(), 1);
    assert_eq!(frame.opened_tick(), api::Tick::new(103));
    assert_eq!(facts.opened_tick(), sim_tick(103));
    assert_eq!(facts.opener(), OpeningSkill::FireBolt);
    assert_eq!(frame.controls().skip_remaining(), 2);
    assert_eq!(facts.skip_remaining(), 2);
    assert_eq!(facts.controls(), frame.controls());
    assert_eq!(frame.offers().len(), 3);
    assert_eq!(facts.cards().len(), 3);
    assert_eq!(
        facts.status(),
        &d2s_host::normal_combat_status(&session.view()).expect("same-view status")
    );
    let hand = session.view().offer_hand().expect("immutable hand").clone();
    assert_eq!(
        hand.creation,
        sim::normal_offers::OfferCreationKind::NormalLevelUp
    );
    assert_eq!(hand.offer_epoch.get(), frame.epoch().get());
    assert_eq!(hand.opened_tick, facts.opened_tick());
    for (position, facts_card) in facts.cards().iter().enumerate() {
        let index = position as u8;
        assert_eq!(
            facts_card.position(),
            api::normal_offer::NormalOfferPosition::try_new(index).unwrap()
        );
        assert_eq!(facts_card.authority_key(), hand.offered_card_keys[position]);
        assert_eq!(
            facts_card.authority_application(),
            session.view().normal_offer_card_application(index).unwrap()
        );
        assert_eq!(frame.offers()[position].key(), facts_card.key());
        assert_eq!(
            frame.offers()[position].application(),
            facts_card.application()
        );
    }
    assert_eq!(hand.offered_card_keys[0].canonical(), "skill:fireBolt");
    assert!(matches!(
        session.view().normal_offer_card_application(0).unwrap(),
        sim::normal_offers::OfferCardApplication::SupportedHeldSkillLevelTwo { .. }
    ));
    assert!(facts.cards()[1..].iter().all(|card| matches!(
        card.authority_application(),
        sim::normal_offers::OfferCardApplication::Unsupported(_)
    )));
    // The legacy read-only same-view capture still reports the identical hand facts.
    let legacy_offer = capture_normal_level_up_offer(&session.view())
        .unwrap()
        .expect("same-view legacy capture");
    assert_eq!(legacy_offer.offer_epoch().get(), frame.epoch().get());
    assert_eq!(legacy_offer.opened_tick(), facts.opened_tick());
    assert_eq!(legacy_offer.opener(), facts.opener());
    assert_eq!(
        legacy_offer.skip_remaining(),
        frame.controls().skip_remaining()
    );
    assert_eq!(legacy_offer.len(), frame.offers().len());

    // World-owned pending consumed at display, pickup XP/life already applied, and the
    // tick's only gameplay draws are the ten canonical offer samples.
    {
        let view = session.view();
        let world = view.normal_world().unwrap();
        assert_eq!(world.level(), 2);
        assert_eq!(world.total_xp(), 5);
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(world.hero_health().max(), 168);
        assert!(world.hero_health().current() > 0);
        assert!(world.hero_health().is_alive());
        assert!(
            world
                .actors()
                .iter()
                .all(|actor| !actor.health().is_alive())
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
        assert!(view.offer_hand().is_some());
        assert!(view.hero().action.is_some());
    }
    assert_eq!(
        session.view().gameplay_draws(),
        arrival.draws_before_window + 10,
        "normal offer display consumes exactly ten gameplay draws (no actors left)"
    );

    // Frozen modal windows: repeated windows execute no tick, publish no new
    // frame, and leave the accepted NormalOffer UI (epoch, identity, revision)
    // and authority/RNG/clock unchanged. No revision/epoch is fabricated.
    let frozen = fingerprint(&session);
    let frozen_save_state = session.view().state().clone();
    for seconds in [0.2, 0.0] {
        let repeated = session
            .advance_window(seconds)
            .expect("frozen modal window succeeds without publication");
        assert_eq!(repeated.frame.planned_ticks, 0);
        assert_eq!(repeated.frame.ticks_executed, 0);
        assert_eq!(repeated.frame.tick, sim_tick(103));
        assert!(repeated.presentation.is_none());
        assert_eq!(fingerprint(&session), frozen);
        assert_eq!(session.view().state(), &frozen_save_state);
        assert_eq!(session.clock().carry_seconds(), 0.0);
        assert_eq!(
            cursor.snapshot().unwrap().seq,
            arrival.last_published_seq,
            "an unchanged hand must not publish a fabricated revision/epoch frame"
        );
        assert!(matches!(
            cursor.ui().unwrap().screen,
            api::UiScreen::NormalOffer(_)
        ));
    }

    // Opening-only skill picks are explicitly refused with a typed reason and no
    // mutation; the whole queue is retained for explicit inspection/clear.
    let displayed_revision =
        UiRevision::new(session.view().ui_revision().get()).expect("bounded displayed revision");
    session
        .enqueue_input(pick_input(700, displayed_revision, OpeningSkill::FireBolt))
        .expect("bounded enqueue");
    let pick_error = session.advance_window(0.2).unwrap_err();
    assert_eq!(
        pick_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalLevelUpRequiresEpochAndCardKey,
        })
    );
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.pending_input_count(), 1);
    assert_eq!(session.clear_pending_inputs().len(), 1);
    // A stale/mismatched immutable-hand selection is refused before admission.
    let offer_epoch = sim::normal_offers::OfferEpoch::try_new(frame.epoch().get()).unwrap();
    let stale_epoch = sim::normal_offers::OfferEpoch::try_new(frame.epoch().get() + 1).unwrap();
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(702),
            displayed_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: stale_epoch,
                index: 0,
                expected_card_key: hand.offered_card_keys[0],
            },
        ))
        .expect("bounded enqueue");
    let stale_error = session.advance_window(0.0).unwrap_err();
    assert_eq!(
        stale_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: sim::normal_offers::NormalOfferError::StaleOffer {
                    expected: stale_epoch,
                    found: offer_epoch,
                },
            },
        })
    );
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.clear_pending_inputs().len(), 1);

    // A supported held Fire rank 1 -> 2 pick resolves between ticks at the same tick;
    // publication then succeeds with the HUD frame, without RNG or clock advance.
    let (cooldown_before, award_rng, award_draws) = {
        let view = session.view();
        (
            view.normal_world()
                .unwrap()
                .skills()
                .cooldown(SkillKind::FireBolt)
                .remaining_units(),
            view.rng_snapshots(),
            view.gameplay_draws(),
        )
    };
    assert!(cooldown_before > 0);
    let supported_index = 0u8;
    let supported_key = hand.offered_card_keys[0];
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(703),
            displayed_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: offer_epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ))
        .expect("bounded enqueue");
    let pick_window = session
        .advance_window(0.0)
        .expect("supported pick resolves and publishes HUD");
    let NormalInputOutcome::Commands(receipt) = &pick_window.input else {
        panic!("expected canonical pick admission");
    };
    assert_eq!(receipt.admitted, vec![command_id(703)]);
    let between = pick_window
        .between_tick
        .as_ref()
        .expect("between-tick normal pick applied");
    assert_eq!(between.tick, sim_tick(103));
    assert_eq!(between.applied, vec![command_id(703)]);
    assert!(matches!(between.state, PlayState::Playing));
    assert!(between.events.iter().any(|event| matches!(
        event,
        SimEvent::CardPicked { card, index }
            if *index == supported_index
                && card.skill == OpeningSkill::FireBolt
                && card.level == 2
    )));
    assert_eq!(pick_window.frame.planned_ticks, 0);
    assert_eq!(pick_window.frame.ticks_executed, 0);
    assert_eq!(pick_window.frame.tick, sim_tick(103));
    assert!(matches!(pick_window.frame.state, PlayState::Playing));
    let hud_step = pick_window
        .presentation
        .as_ref()
        .expect("HUD publishes after the modal pick");
    assert_eq!(hud_step.snapshot_seq(), arrival.last_published_seq + 1);
    assert_eq!(hud_step.tick(), api::Tick::new(103));
    assert_eq!(
        hud_step.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert!(hud_step.opening_choices().is_none());
    apply_step(&mut cursor, hud_step);
    assert!(matches!(cursor.ui().unwrap().screen, api::UiScreen::Hud(_)));

    assert_eq!(session.view().tick(), sim_tick(103));
    assert_eq!(session.view().rng_snapshots(), award_rng);
    assert_eq!(session.view().gameplay_draws(), award_draws);
    {
        let view = session.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world.skills().rank_of_skill(SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before,
            "the supported upgrade preserves the existing cooldown exactly"
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(world.total_xp(), 5);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
        assert!(view.offer_hand().is_none());
        assert_eq!(view.state(), &PlayState::Playing);
    }
    // Duplicate pick/level selection after resolution is refused locally and the
    // canonical tick still advances normally afterwards.
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(704),
            displayed_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: offer_epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ))
        .expect("bounded enqueue");
    let after_pick_error = session.advance_window(0.0).unwrap_err();
    assert_eq!(
        after_pick_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: sim::normal_offers::NormalOfferError::NoOpenNormalOffer,
            },
        })
    );
    assert_eq!(session.clear_pending_inputs().len(), 1);
    let after = session
        .advance_window(TICK_SECONDS)
        .expect("next canonical tick");
    assert_eq!(after.frame.ticks_executed, 1);
    assert_eq!(after.frame.tick, sim_tick(104));
    assert!(matches!(after.frame.state, PlayState::Playing));
    assert!(after.presentation.is_some());
}

#[test]
fn normal_level_two_offer_skip_uses_authoritative_counter_without_rng_clock_or_cooldown_change() {
    let mut session = staged_session(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    );
    let mut cursor = api::FrameCursor::new();
    let arrival = drive_to_normal_offer(&mut session, &mut cursor);
    let offer_epoch =
        sim::normal_offers::OfferEpoch::try_new(arrival.presentation.frame().epoch().get())
            .expect("bounded offer epoch");
    let epoch = offer_epoch;
    let displayed_revision = UiRevision::new(arrival.presentation.facts().ui_revision().get())
        .expect("bounded displayed revision");
    let frozen = fingerprint(&session);
    let cooldown_before = session
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(SkillKind::FireBolt)
        .remaining_units();

    // Stale epoch is refused locally before admission with no mutation; queue retained.
    let stale = sim::normal_offers::OfferEpoch::try_new(epoch.get() + 1).unwrap();
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(710),
            displayed_revision,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: stale,
            },
        ))
        .expect("bounded enqueue");
    assert_eq!(
        session.advance_window(0.0).unwrap_err(),
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: sim::normal_offers::NormalOfferError::StaleOffer {
                    expected: stale,
                    found: epoch,
                },
            },
        })
    );
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.pending_input_count(), 1);
    assert_eq!(session.clear_pending_inputs().len(), 1);

    // Valid skip resolves between ticks at tick 103: no tick/RNG advance, no cooldown
    // reset, no pending refund and the per-run skip counter decrements from world runtime.
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(711),
            displayed_revision,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: epoch,
            },
        ))
        .expect("bounded enqueue");
    let skip_window = session
        .advance_window(0.0)
        .expect("skip resolves and publishes HUD");
    let NormalInputOutcome::Commands(receipt) = &skip_window.input else {
        panic!("expected canonical skip admission");
    };
    assert_eq!(receipt.admitted, vec![command_id(711)]);
    let between = skip_window.between_tick.as_ref().expect("skip applied");
    assert_eq!(between.tick, sim_tick(103));
    assert_eq!(between.applied, vec![command_id(711)]);
    assert!(matches!(between.state, PlayState::Playing));
    assert!(between.events.iter().any(|event| matches!(
        event,
        SimEvent::OfferSkipped {
            offer_tick,
            offer_epoch,
            skip_remaining: 1,
        } if *offer_tick == sim_tick(103) && *offer_epoch == epoch
    )));
    assert_eq!(skip_window.frame.planned_ticks, 0);
    assert_eq!(skip_window.frame.ticks_executed, 0);
    assert_eq!(skip_window.frame.tick, sim_tick(103));
    let hud_step = skip_window
        .presentation
        .as_ref()
        .expect("HUD publishes after skip");
    assert_eq!(hud_step.tick(), api::Tick::new(103));
    assert_eq!(
        hud_step.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    apply_step(&mut cursor, hud_step);
    let after_skip = fingerprint(&session);
    assert_eq!(session.view().tick(), sim_tick(103));
    assert_eq!(session.view().rng_snapshots(), frozen.rng);
    assert_eq!(session.view().gameplay_draws(), frozen.draws);
    {
        let view = session.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world.skills().rank_of_skill(SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_ONE)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(world.total_xp(), 5);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 1);
        assert!(view.offer_hand().is_none());
    }
    // A second skip while Playing is a typed local rejection with no mutation.
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(712),
            UiRevision::new(after_skip.ui_revision.get()).unwrap(),
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: epoch,
            },
        ))
        .expect("bounded enqueue");
    assert_eq!(
        session.advance_window(0.0).unwrap_err(),
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: sim::normal_offers::NormalOfferError::OfferIsNotNormalLevelTwo,
            },
        })
    );
    assert_eq!(fingerprint(&session), after_skip);
    assert_eq!(session.clear_pending_inputs().len(), 1);
    // The clock resumes normally.
    let next = session
        .advance_window(TICK_SECONDS)
        .expect("next canonical tick");
    assert_eq!(next.frame.ticks_executed, 1);
    assert_eq!(next.frame.tick, sim_tick(104));
    assert!(matches!(next.frame.state, PlayState::Playing));
}

#[test]
fn bounded_companion_pairs_published_normal_offer_with_same_view_status() {
    let mut session = staged_session(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    );
    let mut arrival_companion = None;
    for _ in 0..300 {
        let advance = session
            .advance_window_bounded(0.2)
            .expect("bounded window succeeds");
        if let Some(companion) = advance.combat_presentation() {
            if matches!(
                session.view().state(),
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
            ) {
                arrival_companion = Some(companion.clone());
                break;
            }
            assert!(matches!(
                companion.presentation().opening_offer(),
                NormalOpeningOfferFacts::NotDisplayed
            ));
        }
    }
    let companion = arrival_companion.expect("bounded normal offer companion");
    assert_eq!(
        companion.presentation().opening_offer(),
        &NormalOpeningOfferFacts::NormalLevelUp
    );
    assert!(companion.presentation().opening_choices().is_none());
    let sealed = companion
        .sealed_normal_offer()
        .expect("current-bound sealed normal offer presentation");
    assert_eq!(sealed.snapshot(), companion.snapshot());
    assert_eq!(sealed.tick(), companion.tick());
    assert_eq!(sealed.ui_revision(), session.view().ui_revision().get());
    let presentation = sealed.presentation();
    assert_eq!(companion.normal_offer(), Some(presentation));
    assert_eq!(presentation.frame().identity().tick(), api::Tick::new(103));
    assert_eq!(presentation.frame().epoch().get(), 1);
    assert_eq!(presentation.frame().opened_tick(), api::Tick::new(103));
    assert_eq!(presentation.frame().offers().len(), 3);
    assert_eq!(presentation.frame().controls().skip_remaining(), 2);
    assert_eq!(presentation.facts().skip_remaining(), 2);
    let status = companion.status();
    assert_eq!(status.progress().level(), 2);
    assert_eq!(status.progress().total_xp(), 5);
    assert_eq!(status.progress().pending_level_ups(), 0);
    assert_eq!(
        *status,
        *presentation.facts().status(),
        "companion status equals sealed offer same-view status"
    );
    assert_eq!(
        *status,
        d2s_host::normal_combat_status(&session.view()).expect("same-view status"),
        "paired status matches the same authoritative view state"
    );
    assert!(matches!(
        session.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
    ));
    let frozen = fingerprint(&session);
    let repeat = session
        .advance_window_bounded(0.0)
        .expect("frozen bounded window succeeds without publication");
    assert!(repeat.combat_presentation().is_none());
    assert!(repeat.presentation().is_none());
    assert_eq!(fingerprint(&session), frozen);
}

#[test]
fn sparse_fourteen_fallen_fixture_picks_fire_rank_two_then_legacy_unsupported_stays_explicit() {
    // Spaced 14-Fallen test fixture (each 1 XP, total 14): first normal offer at tick
    // 107 after collecting 5 XP; picking held Fire rank 2 preserves cooldown; continued
    // kills/collection reach 14 XP (level 3) with a new pending level while the held
    // skill is rank 2, so the world enters the explicit unsupported non-opening branch
    // (level-3 pool unsupported) and keeps pending=1 without consuming it.
    let mut session = staged_session(
        3,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, spaced_fourteen_spawns()),
    );
    let mut cursor = api::FrameCursor::new();
    let arrival = drive_to_normal_offer(&mut session, &mut cursor);
    assert_eq!(session.view().tick(), sim_tick(107));
    let offer_frame = arrival.presentation.frame();
    let offer_facts = arrival.presentation.facts();
    assert_eq!(offer_frame.epoch().get(), 1);
    assert_eq!(offer_frame.opened_tick(), api::Tick::new(107));
    assert_eq!(offer_facts.cards()[1].key().canonical(), "skill:fireBolt");
    assert!(matches!(
        offer_facts.cards()[1].authority_application(),
        sim::normal_offers::OfferCardApplication::SupportedHeldSkillLevelTwo { .. }
    ));
    let offer_epoch = sim::normal_offers::OfferEpoch::try_new(offer_frame.epoch().get())
        .expect("bounded offer epoch");
    let offer_key = offer_facts.cards()[1].authority_key();
    let displayed_revision =
        UiRevision::new(offer_facts.ui_revision().get()).expect("bounded revision");
    let cooldown_before = session
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(SkillKind::FireBolt)
        .remaining_units();
    let draws_before_pick = session.view().gameplay_draws();
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(800),
            displayed_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: offer_epoch,
                index: 1,
                expected_card_key: offer_key,
            },
        ))
        .expect("bounded enqueue");
    let pick_window = session.advance_window(0.0).expect("fire upgrade pick");
    let NormalInputOutcome::Commands(receipt) = &pick_window.input else {
        panic!("pick admission expected");
    };
    assert_eq!(receipt.admitted, vec![command_id(800)]);
    assert!(pick_window.between_tick.is_some());
    assert!(pick_window.presentation.is_some());
    apply_advance_step(&mut cursor, &pick_window);
    assert_eq!(session.view().gameplay_draws(), draws_before_pick);
    {
        let view = session.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world.skills().rank_of_skill(SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
    }

    // Continue until all Fallen are dead, then walk east once to collect every gem.
    let mut moved = false;
    let mut legacy_step: Option<NormalSessionAdvance> = None;
    for _ in 0..800 {
        if matches!(session.view().state(), PlayState::Playing) && !moved {
            let all_dead = session
                .view()
                .normal_world()
                .is_some_and(|world| world.actors().iter().all(|a| !a.health().is_alive()));
            if all_dead {
                let revision = UiRevision::new(session.view().ui_revision().get()).expect("rev");
                session
                    .enqueue_input(direction_input(801, revision, 65_536, 0))
                    .expect("bounded movement enqueue");
                moved = true;
            }
        }
        let advance = session
            .advance_window(0.2)
            .expect("no normal-offer presentation failure after the pick");
        if let Some(step) = advance.presentation.as_ref() {
            assert!(matches!(
                step.opening_offer(),
                NormalOpeningOfferFacts::NotDisplayed
                    | NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
            ));
            apply_step(&mut cursor, step);
        }
        if matches!(
            session.view().state(),
            PlayState::LevelUp(level)
                if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
        ) {
            legacy_step = Some(advance);
            break;
        }
    }
    let advance = legacy_step.expect("held rank 2 reaches explicit unsupported branch");
    assert!(
        moved,
        "collecting the remaining gems required real movement"
    );
    assert_eq!(session.view().tick(), sim_tick(330));
    let legacy = session.view().state().clone();
    let PlayState::LevelUp(level) = &legacy else {
        panic!("expected explicit unsupported level-up state");
    };
    assert_eq!(level.offer, LevelUpOffer::UnsupportedNonOpeningLevelUp);
    assert_eq!(level.offer_tick, sim_tick(330));
    assert!(level.cards.is_empty());
    assert!(level.hand.is_none());
    {
        let view = session.view();
        let world = view.normal_world().unwrap();
        assert_eq!(world.level(), 3);
        assert_eq!(world.total_xp(), 14);
        assert_eq!(
            world.pending_level_ups(),
            1,
            "legacy branch never consumes pending"
        );
        assert_eq!(
            world.skills().rank_of_skill(SkillKind::FireBolt),
            Some(sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
        assert!(view.offer_hand().is_none());
    }
    let published = advance
        .presentation
        .as_ref()
        .expect("legacy unsupported branch still publishes its explicit sidecar fact");
    assert_eq!(published.tick(), api::Tick::new(330));
    assert_eq!(
        published.opening_offer(),
        &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
    );
    assert!(published.opening_choices().is_none());
    let ui = cursor.ui().expect("displayed UI");
    assert_eq!(ui.revision, session.view().ui_revision().get());
    let api::UiScreen::LevelUp(level_ui) = &ui.screen else {
        panic!("legacy unsupported branch displays LevelUp");
    };
    assert!(level_ui.offers.is_empty());
    assert!(moved);

    // Legacy unsupported state is frozen; no pick, skip or movement can resolve or consume it.
    let frozen = fingerprint(&session);
    let frozen_ui_revision = UiRevision::new(session.view().ui_revision().get()).unwrap();
    for _ in 0..3 {
        let idle = session.advance_window(0.2).expect("frozen legacy window");
        assert_eq!(idle.frame.planned_ticks, 0);
        assert_eq!(idle.frame.ticks_executed, 0);
        assert_eq!(idle.frame.tick, sim_tick(330));
        assert!(idle.presentation.is_none());
    }
    assert_eq!(fingerprint(&session), frozen);
    // Opening pick is explicitly rejected as unsupported non-opening.
    session
        .enqueue_input(pick_input(
            810,
            frozen_ui_revision,
            OpeningSkill::ChargedBolt,
        ))
        .expect("bounded enqueue");
    let pick_error = session.advance_window(0.2).unwrap_err();
    assert_eq!(
        pick_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::UnsupportedNonOpeningOffer,
        })
    );
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.clear_pending_inputs().len(), 1);
    // Normal-hand skip/pick are rejected typed (never mapped to the legacy branch).
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(811),
            frozen_ui_revision,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
            },
        ))
        .expect("bounded enqueue");
    let skip_error = session.advance_window(0.2).unwrap_err();
    assert_eq!(
        skip_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::UnsupportedNonOpeningOffer,
        })
    );
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.clear_pending_inputs().len(), 1);
    session
        .enqueue_input(NormalCommandInput::with_ui_revision(
            command_id(812),
            frozen_ui_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
                index: 0,
                expected_card_key: sim::normal_offers::OfferCardKey::parse("skill:fireBolt")
                    .unwrap(),
            },
        ))
        .expect("bounded enqueue");
    let normal_pick_error = session.advance_window(0.2).unwrap_err();
    assert_eq!(
        normal_pick_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: sim::normal_offers::NormalOfferError::OfferIsNotNormalLevelTwo,
            },
        })
    );
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.clear_pending_inputs().len(), 1);
    // Movement in the legacy unsupported state is admission-rejected typed.
    session
        .enqueue_input(direction_input(813, frozen_ui_revision, 65_536, 0))
        .expect("bounded enqueue");
    let move_error = session.advance_window(0.2).unwrap_err();
    assert!(matches!(
        move_error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StateInconsistent {
                    command: "move_direction",
                    state: "level_up_unsupported"
                }
            )
    ));
    assert_eq!(fingerprint(&session), frozen);
    assert_eq!(session.clear_pending_inputs().len(), 1);
    assert_eq!(
        session.view().normal_world().unwrap().pending_level_ups(),
        1,
        "the legacy unsupported reward is never consumed by skip/pick/commands"
    );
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

struct NormalOfferArrival {
    presentation: NormalOfferPresentation,
    last_published_seq: u64,
    last_published_tick: api::Tick,
    window_start_tick: sim::Tick,
    draws_before_window: u64,
}

fn drive_to_normal_offer(
    session: &mut NormalSession,
    cursor: &mut api::FrameCursor,
) -> NormalOfferArrival {
    let mut last_seq = 0u64;
    let mut last_tick = api::Tick::new(0);
    for _ in 0..400 {
        let window_start_tick = session.view().tick();
        let draws_before_window = session.view().gameplay_draws();
        let advance = session
            .advance_window(0.2)
            .expect("window succeeds before and at the normal offer");
        if let Some(step) = advance.presentation.as_ref() {
            assert_eq!(step.snapshot_seq(), last_seq + 1);
            assert_eq!(step.tick().0, session.view().tick().get());
            last_seq = step.snapshot_seq();
            last_tick = step.tick();
            apply_step(cursor, step);
        }
        if matches!(
            session.view().state(),
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
        ) {
            let step = advance
                .presentation
                .as_ref()
                .expect("normal offer arrival publishes sealed frame");
            let sealed = step
                .sealed_normal_offer()
                .expect("arrival frame embeds current-bound NormalOffer");
            assert_eq!(
                step.opening_offer(),
                &NormalOpeningOfferFacts::NormalLevelUp
            );
            assert_eq!(step.normal_offer(), Some(sealed.presentation()));
            return NormalOfferArrival {
                presentation: sealed.presentation().clone(),
                last_published_seq: last_seq,
                last_published_tick: last_tick,
                window_start_tick,
                draws_before_window,
            };
        }
        assert!(
            matches!(session.view().state(), PlayState::Playing),
            "only Playing frames publish before the normal offer"
        );
    }
    panic!("normal level-two offer was not reached");
}

// ---------------------------------------------------------------------------
// 7. Actor attack presentation publishes exact timed state and recovers.
// ---------------------------------------------------------------------------

fn attack_session() -> NormalSession {
    let spawn = StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Zombie1,
        WorldPosition::from_units(0, 25).expect("bounded melee contact spawn"),
        WorldFacing::NORTH,
    );
    staged_session(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, vec![spawn]),
    )
}

#[test]
fn actor_attack_presentation_publishes_exact_timed_state_and_returns_to_unavailable() {
    let mut session = attack_session();
    let mut cursor = api::FrameCursor::new();

    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    assert_eq!(first_step.snapshot_seq(), 1);
    apply_step(&mut cursor, &first_step);
    let mut last_sequence = 1u64;
    let mut published_steps = 1u64;

    let mut timed_steps = 0usize;
    let mut saw_attack = false;
    let mut saw_return_to_unavailable = false;
    let mut timed_mode = None;
    for _ in 0..40 {
        let advance = session
            .advance_window(TICK_SECONDS)
            .expect("verified Attack frames publish without stale/failed steps");
        let step = advance
            .presentation
            .as_ref()
            .expect("tick change publishes one paired step");
        assert_eq!(step.snapshot_seq(), last_sequence + 1);
        assert_eq!(step.tick().get(), session.view().tick().get());
        last_sequence = step.snapshot_seq();
        published_steps += 1;
        apply_step(&mut cursor, step);

        let view = session.view();
        let fixture = view.normal_staged_fixture().expect("active staged world");
        let actor = fixture.world.actors[0].clone();
        let actor_appearance = normal_actor_appearance(MonsterKind::Zombie1).unwrap();
        let cursor_animation = cursor
            .entities()
            .find(|entity| entity.appearance == actor_appearance)
            .expect("cursor holds staged actor")
            .animation;
        match actor.animation {
            NormalWorldActorAnimation::Attack {
                attack,
                frame,
                frames_per_direction,
                event_fired,
            } => {
                saw_attack = true;
                timed_steps += 1;
                timed_mode = Some(attack);
                let timing = view
                    .normal_world()
                    .unwrap()
                    .actor(MonsterId::new(1))
                    .unwrap()
                    .definition()
                    .attack_timing(attack);
                assert_eq!(timing.fps_numerator(), 25);
                assert_eq!(timing.fps_denominator(), 1);
                assert_eq!(timing.frames_per_direction(), frames_per_direction);
                let expected = api::ClientTimedAttackState::new(
                    match attack {
                        sim::monster::AttackMode::A1 => api::TimedAttackMode::A1,
                        sim::monster::AttackMode::A2 => api::TimedAttackMode::A2,
                    },
                    api::TimedAttackFrameRate::new(25, 1).unwrap(),
                    timing.frames_per_direction(),
                    timing.event_frame(),
                    actor.action_clock_units,
                )
                .unwrap();
                assert_eq!(expected.validate(), Ok(()));
                assert_eq!(expected.frame, frame);
                assert_eq!(expected.event_fired, event_fired);
                assert_eq!(
                    cursor_animation,
                    api::ClientAnimation::TimedAttack(expected)
                );
            }
            NormalWorldActorAnimation::Unavailable { .. } => {
                if saw_attack {
                    saw_return_to_unavailable = true;
                    assert_eq!(
                        cursor_animation,
                        api::ClientAnimation::Unavailable(
                            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
                        )
                    );
                    break;
                }
                assert_actor_unavailable_for_session(&cursor, actor_appearance);
            }
        }
    }
    assert!(saw_attack, "verified Attack mode was published");
    assert!(
        timed_steps >= 2,
        "multiple source-timed attack ticks observed"
    );
    assert!(
        saw_return_to_unavailable,
        "Attack mode ends back in typed Normal-mode unavailability"
    );
    assert!(timed_mode.is_some());
    assert_eq!(last_sequence, published_steps);
    assert_eq!(
        cursor.snapshot().unwrap().seq,
        session.view().tick().get() + 1,
        "one contiguous snapshot per authoritative tick, no sequence skipped"
    );
}

fn assert_actor_unavailable_for_session(
    cursor: &api::FrameCursor,
    actor_appearance: api::Appearance,
) {
    assert_eq!(
        cursor
            .entities()
            .find(|entity| entity.appearance == actor_appearance)
            .expect("cursor holds staged actor")
            .animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
}

// ---------------------------------------------------------------------------
// 8. Duplicate ids, atomic rejection, stale UI guard, bounded full queue.
// ---------------------------------------------------------------------------

#[test]
fn duplicate_ids_atomic_cohorts_queue_bound_and_ui_guard_are_typed() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();
    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    apply_step(&mut cursor, &first_step);
    let initial_revision = cursor_ui_revision(&cursor);

    // Duplicate command ids inside one cohort: nothing admitted, queue retained.
    let before_dup = fingerprint(&session);
    let queued = session
        .apply_action(NormalSessionAction::Command(direction_input(
            9,
            initial_revision,
            65_536,
            0,
        )))
        .expect("bounded action enqueue");
    assert_eq!(queued, NormalSessionActionOutcome::Queued { pending: 1 });
    session
        .enqueue_input(direction_input(9, initial_revision, 0, 65_536))
        .expect("bounded enqueue");
    let duplicate_error = session
        .advance_window(0.0)
        .expect_err("duplicate ids rejected atomically");
    assert!(matches!(
        duplicate_error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if rejection.command_ids == vec![command_id(9), command_id(9)]
                && rejection.reasons.len() == 1
                && rejection.reasons[0].kind == CommandRejectKind::DuplicateCommandId
    ));
    assert_eq!(fingerprint(&session), before_dup);
    assert_eq!(session.pending_input_count(), 2);
    assert!(
        !session
            .view()
            .command_ledger()
            .contains_command_id(command_id(9))
    );
    assert_eq!(session.clear_pending_inputs().len(), 2);

    // Mixed cohort: a valid movement followed by an invalid local direction
    // rejects the whole cohort at translation (index 1) with nothing applied.
    session
        .enqueue_input(direction_input(10, initial_revision, 65_536, 0))
        .expect("bounded enqueue");
    session
        .enqueue_input(NormalCommandInput::new(
            command_id(11),
            Some(initial_revision),
            NormalCommandAction::Move(NormalMoveInput::Direction { x: 0, y: 0 }),
        ))
        .expect("bounded enqueue");
    let mixed_error = session
        .advance_window(0.0)
        .expect_err("invalid cohort member rejects the whole cohort");
    assert_eq!(
        mixed_error,
        NormalSessionError::Input(NormalInputError::Rejected {
            index: 1,
            reason: NormalInputRejectReason::InvalidMovement {
                command: "move_direction",
                error: MovementError::ZeroDirection,
            },
        })
    );
    assert_eq!(fingerprint(&session), before_dup);
    assert_eq!(session.pending_input_count(), 2);
    assert!(
        !session
            .view()
            .command_ledger()
            .contains_command_id(command_id(10))
    );
    assert_eq!(session.clear_pending_inputs().len(), 2);

    // Correct retry once: the single valid command is admitted once and applied
    // once on the next canonical tick.
    session
        .enqueue_input(direction_input(12, initial_revision, 65_536, 0))
        .expect("bounded enqueue");
    let applied = session
        .advance_window(TICK_SECONDS)
        .expect("valid cohort applies");
    let NormalInputOutcome::Commands(receipt) = &applied.input else {
        panic!("expected receipts");
    };
    assert_eq!(receipt.admitted, vec![command_id(12)]);
    assert_eq!(receipt.target_tick, sim_tick(1));
    assert_eq!(receipt.next_seq, Some(1));
    assert_eq!(applied.frame.ticks_executed, 1);
    assert_eq!(position_raw(&session), (HERO_SPEED_PER_TICK_RAW, 0));
    apply_advance_step(&mut cursor, &applied);
    assert_eq!(session.pending_input_count(), 0);
    assert_eq!(session.view().pending_command_count(), 0);
    assert!(
        session
            .view()
            .command_ledger()
            .contains_command_id(command_id(12))
    );
    // Repeating the same id after backpressure (drained queue) is retained and
    // rejected canonically; never applied twice.
    let after_apply = fingerprint(&session);
    session
        .enqueue_input(direction_input(12, cursor_ui_revision(&cursor), 65_536, 0))
        .expect("bounded enqueue");
    let repeat_error = session
        .advance_window(0.0)
        .expect_err("repeated id rejected");
    assert!(matches!(
        repeat_error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if rejection.reasons[0].kind == CommandRejectKind::DuplicateCommandId
    ));
    assert_eq!(fingerprint(&session), after_apply);
    assert_eq!(session.pending_input_count(), 1);
    assert_eq!(session.clear_pending_inputs().len(), 1);

    // Pre-admission UI guard: a fresh id with a stale UI revision is rejected
    // atomically with the actual canonical rejection payload.
    let live_revision = session.view().ui_revision();
    let stale = previous_revision(live_revision);
    session
        .enqueue_input(direction_input(13, stale, 65_536, 0))
        .expect("bounded enqueue");
    let guard_error = session
        .advance_window(0.0)
        .expect_err("stale revision rejected");
    assert!(matches!(
        guard_error,
        NormalSessionError::Input(NormalInputError::AdmissionRejected(ref rejection))
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StaleUiRevision { expected, found }
                    if expected == live_revision.get() && found == stale.get()
            )
    ));
    assert_eq!(fingerprint(&session), after_apply);
    assert_eq!(session.clear_pending_inputs().len(), 1);

    // Bounded receiver queue: capacity 256, overflow typed, nothing dropped or
    // overwritten and no unbounded allocation in the session.
    let capacity = session.pending_input_count();
    assert_eq!(capacity, 0);
    for offset in 0..MAX_PENDING_NORMAL_INPUT_EVENTS {
        let id = 2000 + offset as u64;
        session
            .enqueue_input(direction_input(id, live_revision, 65_536, 0))
            .expect("within bounded capacity");
    }
    assert_eq!(
        session.pending_input_count(),
        MAX_PENDING_NORMAL_INPUT_EVENTS
    );
    assert_eq!(MAX_PENDING_NORMAL_INPUT_EVENTS, 256);
    let overflow = session
        .enqueue_input(direction_input(9999, live_revision, 65_536, 0))
        .expect_err("queue full is typed");
    assert_eq!(overflow, NormalInputError::QueueFull { capacity: 256 });
    let action_overflow = session
        .apply_action(NormalSessionAction::Command(direction_input(
            9998,
            live_revision,
            65_536,
            0,
        )))
        .expect_err("action queue full is typed");
    assert_eq!(
        action_overflow,
        NormalInputError::QueueFull { capacity: 256 }
    );
    assert_eq!(
        session.pending_input_count(),
        MAX_PENDING_NORMAL_INPUT_EVENTS
    );
    assert_eq!(fingerprint(&session), after_apply);
    let cleared = session.clear_pending_inputs();
    assert_eq!(cleared.len(), MAX_PENDING_NORMAL_INPUT_EVENTS);
    assert_eq!(cleared[0].command_id, command_id(2000));
    assert_eq!(
        cleared[MAX_PENDING_NORMAL_INPUT_EVENTS - 1].command_id,
        command_id(2000 + MAX_PENDING_NORMAL_INPUT_EVENTS as u64 - 1)
    );
    assert_eq!(session.pending_input_count(), 0);
}

// ---------------------------------------------------------------------------
// 9. Explicit diagonal logical movement: canonical geometry, no session math.
// ---------------------------------------------------------------------------

#[test]
fn explicit_diagonal_and_stop_movement_matches_authoritative_stage() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();
    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    assert_eq!(first_step.hero_motion().stage(), MotionStage::Idle);
    apply_step(&mut cursor, &first_step);
    let initial_revision = cursor_ui_revision(&cursor);

    // Full-deflection diagonal logical direction: the session performs no raw
    // coordinate conversion; the canonical controller normalizes and moves.
    session
        .enqueue_input(direction_input(1, initial_revision, 65_536, 65_536))
        .expect("bounded enqueue");
    let diagonal = session
        .advance_window(TICK_SECONDS)
        .expect("diagonal tick window");
    assert_eq!(diagonal.frame.ticks_executed, 1);
    assert_eq!(diagonal.frame.tick, sim_tick(1));
    assert_eq!(
        position_raw(&session),
        (231_704, 231_704),
        "canonical normalized diagonal per tick"
    );
    let step = diagonal
        .presentation
        .as_ref()
        .expect("tick change publishes");
    let authoritative_stage = session
        .view()
        .normal()
        .expect("normal state")
        .movement
        .stage();
    assert!(matches!(authoritative_stage, MotionStage::Direction(_)));
    assert_eq!(step.hero_motion().stage(), authoritative_stage);
    apply_advance_step(&mut cursor, &diagonal);
    assert_eq!(
        cursor.ui().expect("displayed HUD").revision,
        session.view().ui_revision().get()
    );

    // The direction persists across KeepCurrent ticks with the same canonical
    // authoritative stage and exact step progression.
    let continued = session
        .advance_window(TICK_SECONDS)
        .expect("continued diagonal window");
    assert_eq!(continued.frame.ticks_executed, 1);
    assert_eq!(continued.frame.tick, sim_tick(2));
    assert_eq!(position_raw(&session), (463_408, 463_408));
    let continued_stage = session
        .view()
        .normal()
        .expect("normal state")
        .movement
        .stage();
    assert_eq!(
        continued
            .presentation
            .as_ref()
            .expect("publish")
            .hero_motion()
            .stage(),
        continued_stage
    );
    assert_eq!(continued_stage, authoritative_stage);
    apply_advance_step(&mut cursor, &continued);

    // Stop returns to Idle without moving; stage facts stay paired.
    session
        .enqueue_input(stop_input(2, cursor_ui_revision(&cursor)))
        .expect("bounded enqueue");
    let stopped = session.advance_window(TICK_SECONDS).expect("stop window");
    assert_eq!(stopped.frame.ticks_executed, 1);
    assert_eq!(stopped.frame.tick, sim_tick(3));
    assert_eq!(position_raw(&session), (463_408, 463_408));
    assert_eq!(
        stopped
            .presentation
            .as_ref()
            .expect("publish")
            .hero_motion()
            .stage(),
        MotionStage::Idle
    );
    apply_advance_step(&mut cursor, &stopped);

    // Legacy movement-only Normal also accepts the same explicit diagonal
    // logical command with canonical geometry (no fixture marker, no cast).
    let mut legacy = movement_only_session();
    let mut legacy_cursor = api::FrameCursor::new();
    let mut legacy_first = legacy.advance_window(0.0).expect("legacy first window");
    let legacy_step = legacy_first.presentation.take().expect("first publishes");
    apply_step(&mut legacy_cursor, &legacy_step);
    legacy
        .enqueue_input(direction_input(
            1,
            cursor_ui_revision(&legacy_cursor),
            65_536,
            65_536,
        ))
        .expect("bounded enqueue");
    let legacy_move = legacy
        .advance_window(TICK_SECONDS)
        .expect("legacy diagonal window");
    assert_eq!(position_raw(&legacy), (231_704, 231_704));
    let legacy_presented = legacy_move
        .presentation
        .as_ref()
        .expect("tick change publishes");
    assert_eq!(
        legacy_presented.hero_motion().stage(),
        legacy
            .view()
            .normal()
            .expect("normal state")
            .movement
            .stage()
    );
    assert!(matches!(
        legacy_presented.hero_motion().stage(),
        MotionStage::Direction(_)
    ));
    // The legacy Normal opening hand also opens at tick 1; the paired sidecar
    // reports its real cards while showing the authoritative still-moving hero.
    assert!(legacy_presented.opening_choices().is_some());
}

// ---------------------------------------------------------------------------
// 10. Render-only keyframe request: no authority change, matches own host.
// ---------------------------------------------------------------------------

#[test]
fn render_only_keyframe_request_leaves_authority_unchanged_and_matches_host() {
    let mut session = pinned_far_session();
    let mut cursor = api::FrameCursor::new();

    let mut first = session.advance_window(0.0).expect("initial window");
    let first_step = first.presentation.take().expect("initial publication");
    assert_eq!(first_step.snapshot_seq(), 1);
    assert!(first_step.frame().is_keyframe());
    apply_step(&mut cursor, &first_step);

    let baseline = fingerprint(&session);
    // Adoption already requested a keyframe (presentation-only recovery hint,
    // epoch starts at 1); the first window satisfied it.
    assert_eq!(session.presentation_epoch(), 1);
    assert!(!session.keyframe_requested());

    // Request another keyframe: presentation-only hint, no authoritative change.
    session.request_keyframe();
    assert_eq!(session.presentation_epoch(), 2);
    assert!(session.keyframe_requested());
    assert_eq!(fingerprint(&session), baseline);

    // Next zero-elapsed window publishes a fresh complete keyframe at the same
    // tick even though tick/UI are unchanged; authority is untouched.
    let mut keyframe_window = session.advance_window(0.0).expect("keyframe window");
    assert_eq!(keyframe_window.frame.planned_ticks, 0);
    assert_eq!(keyframe_window.frame.ticks_executed, 0);
    assert_eq!(keyframe_window.frame.tick, sim_tick(0));
    assert_eq!(fingerprint(&session), baseline);
    assert_eq!(session.presentation_epoch(), 2);
    assert!(!session.keyframe_requested());
    let keyframe_step = keyframe_window
        .presentation
        .take()
        .expect("requested keyframe publishes");
    assert_eq!(keyframe_step.snapshot_seq(), 2);
    assert_eq!(keyframe_step.tick(), api::Tick::new(0));
    assert!(keyframe_step.frame().is_keyframe());
    assert!(keyframe_step.opening_choices().is_none());
    assert_eq!(
        keyframe_step.fixture().expect("fixture marker").opening(),
        sim::game::NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );
    let applied = apply_step(&mut cursor, &keyframe_step);
    assert_eq!(applied.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(
        cursor.ui().expect("keyframe UI").revision,
        baseline.ui_revision.get()
    );
    assert_eq!(fingerprint(&session), baseline);

    // The hint is satisfied: another unchanged window publishes nothing.
    let quiet = session.advance_window(0.0).expect("quiet window");
    assert!(quiet.presentation.is_none());

    // Matches the equivalent direct host stream driven identically: initial
    // paired step, host `request_keyframe`, next paired step has the same
    // sealed payload digest, snapshot identity and tick.
    let mut sibling = staged_controller(SEED, pinned_far_fixture());
    let sibling_first = publish_normal_presentation(&mut sibling).expect("sibling first step");
    assert_eq!(sibling_first.snapshot_seq(), 1);
    let sibling_baseline = {
        let view = sibling.view();
        let position = view.normal().expect("normal").movement.position();
        (
            view.tick(),
            view.ui_revision(),
            view.rng_snapshots(),
            view.gameplay_draws(),
            (position.x.raw(), position.y.raw()),
            view.hero().action.clone(),
            view.pending_command_count(),
            view.command_ledger().clone(),
        )
    };
    sibling.request_keyframe();
    assert_eq!(sibling.presentation_epoch(), 1);
    let sibling_second = publish_normal_presentation(&mut sibling).expect("sibling keyframe step");
    assert_eq!(sibling_second.snapshot_seq(), 2);
    assert!(sibling_second.frame().is_keyframe());
    assert_eq!(
        sibling_second.frame().digest(),
        keyframe_step.frame().digest()
    );
    assert_eq!(sibling_second.snapshot(), keyframe_step.snapshot());
    assert_eq!(sibling_second.tick(), keyframe_step.tick());
    assert_eq!(
        sibling_second.hero_motion().stage(),
        keyframe_step.hero_motion().stage()
    );
    assert_eq!(
        sibling_second.fixture().map(|f| f.opening()),
        keyframe_step.fixture().map(|f| f.opening())
    );
    // The session and sibling share identical authority after the render-only
    // keyframe request (neither mutated by publication/keyframe hint).
    let (
        sibling_tick,
        sibling_ui,
        sibling_rng,
        sibling_draws,
        sibling_position,
        sibling_action,
        sibling_pending,
        sibling_ledger,
    ) = sibling_baseline;
    let session_after = fingerprint(&session);
    assert_eq!(session_after.tick, sibling_tick);
    assert_eq!(session_after.ui_revision, sibling_ui);
    assert_eq!(session_after.rng, sibling_rng);
    assert_eq!(session_after.draws, sibling_draws);
    assert_eq!(session_after.position, sibling_position);
    assert_eq!(session_after.action, sibling_action);
    assert_eq!(session_after.pending_commands, sibling_pending);
    assert_eq!(session_after.ledger, sibling_ledger);
    // The sibling host itself also did not advance away from its initial state.
    assert_eq!(sibling.view().tick(), sim_tick(0));
    assert_eq!(sibling_first.tick(), sibling_second.tick());
    let sibling_ui_now = sibling.view().ui_revision();
    assert_eq!(session_after.ui_revision, sibling_ui_now);
}

// ---------------------------------------------------------------------------
// 12. Adoption of an already-published same-authority controller.
// ---------------------------------------------------------------------------

#[test]
fn adoption_of_already_published_controller_publishes_complete_first_keyframe() {
    // Host published once before adoption (seq 1 keyframe at the fresh tick 0 /
    // UI revision 1 boundary). Adoption must keep that stream/session/slots
    // and authority unchanged, yet the session's first window must publish a
    // complete keyframe at the next sequence (2) accepted by a fresh cursor.
    let mut controller = staged_controller(SEED, pinned_far_fixture());
    let prior = publish_normal_presentation(&mut controller).expect("prior host publication");
    assert_eq!(prior.snapshot_seq(), 1);
    assert!(prior.frame().is_keyframe());
    assert_eq!(prior.tick(), api::Tick::new(0));
    let prior_digest = prior.frame().digest();
    let prior_snapshot = prior.snapshot();
    let before_adopt = controller_fingerprint(&controller);
    assert_eq!(before_adopt.tick, sim_tick(0));
    assert_eq!(before_adopt.ui_revision, UiRevision::INITIAL);

    let mut session = NormalSession::from_controller(controller)
        .expect("already-published fresh-authority controller is adoptable");
    assert_eq!(
        fingerprint(&session),
        before_adopt,
        "adoption requests only a presentation keyframe hint"
    );
    assert_eq!(session.presentation_epoch(), 1);
    assert!(
        session.keyframe_requested(),
        "adoption guarantees the first publication is a complete keyframe"
    );
    assert_eq!(session.pending_input_count(), 0);

    let mut cursor = api::FrameCursor::new();
    let mut first = session
        .advance_window(0.0)
        .expect("first adopted window publishes");
    assert_eq!(first.frame.planned_ticks, 0);
    assert_eq!(first.frame.ticks_executed, 0);
    assert_eq!(first.frame.tick, sim_tick(0));
    assert_eq!(fingerprint(&session), before_adopt);
    assert_eq!(session.presentation_epoch(), 1);
    assert!(!session.keyframe_requested());
    let step = first
        .presentation
        .take()
        .expect("first window always publishes");
    assert_eq!(
        step.snapshot_seq(),
        2,
        "adopted publisher history is preserved; no sequence reset"
    );
    assert_eq!(step.session(), prior.session(), "same session is preserved");
    assert_eq!(
        step.generation(),
        prior.generation(),
        "same generation/slot identity is preserved"
    );
    assert!(
        step.validate_expected_identity(step.snapshot(), step.tick())
            .is_ok()
    );
    assert!(
        step.frame().is_keyframe(),
        "already-published adoption must publish a complete keyframe, not a delta"
    );
    assert_eq!(step.frame().header().base, None);
    assert_ne!(step.frame().digest(), prior_digest);
    assert_eq!(step.tick(), api::Tick::new(0));
    assert_eq!(step.hero_motion().stage(), MotionStage::Idle);
    assert_eq!(
        step.fixture().expect("staged fixture marker").opening(),
        sim::game::NormalFixtureOpening::PinnedOpeningSkill(OpeningSkill::FireBolt)
    );
    let receipt = cursor
        .apply(step.frame().clone())
        .expect("fresh FrameCursor accepts the adopted complete keyframe");
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(step.snapshot()));
    let ui = cursor.ui().expect("keyframe carries complete UI");
    assert_eq!(ui.revision, before_adopt.ui_revision.get());
    let api::UiScreen::Hud(hud) = &ui.screen else {
        panic!("adopted keyframe must carry the real HUD");
    };
    assert_eq!(hud.life, 80);
    assert_eq!(hud.max_life, 80);
    assert_eq!(hud.elapsed_ticks, 0);
    let entities: Vec<&api::PresentationEntity> = cursor.entities().collect();
    assert_eq!(entities.len(), 2, "complete bounded hero + Fallen keyframe");
    assert!(
        entities
            .iter()
            .any(|entity| entity.appearance == hero_appearance())
    );
    let fallen = normal_actor_appearance(MonsterKind::Fallen1).expect("bounded Fallen appearance");
    assert!(entities.iter().any(|entity| entity.appearance == fallen));
    assert!(
        entities
            .iter()
            .all(|entity| !matches!(entity.animation, api::ClientAnimation::Known(_)))
    );
    for entity in &entities {
        entity
            .validate()
            .expect("validated sealed keyframe entities");
    }

    // The hint is satisfied: another unchanged window publishes nothing and
    // cannot present the old sequence-1 frame as new.
    let quiet = session.advance_window(0.0).expect("quiet window");
    assert!(quiet.presentation.is_none());
    assert_eq!(cursor.snapshot(), Some(expected_snapshot(&session, 2)));
    assert_ne!(cursor.snapshot(), Some(prior_snapshot));
    assert_eq!(fingerprint(&session), before_adopt);

    // A controller that already published twice at the same fresh boundary
    // (seq 1 and seq 2 history) still yields a complete keyframe at the next
    // sequence (seq 3), accepted by a fresh cursor.
    let mut controller = staged_controller(SEED, pinned_far_fixture());
    let p1 = publish_normal_presentation(&mut controller).expect("first prior publication");
    let p2 = publish_normal_presentation(&mut controller).expect("second prior publication");
    assert_eq!(p1.snapshot_seq(), 1);
    assert_eq!(p2.snapshot_seq(), 2);
    assert_eq!(p2.session(), p1.session());
    let before_second_adopt = controller_fingerprint(&controller);
    let mut session = NormalSession::from_controller(controller)
        .expect("fresh-authority controller with publication history is adoptable");
    assert_eq!(fingerprint(&session), before_second_adopt);
    let mut first = session.advance_window(0.0).expect("second adopted window");
    let step = first
        .presentation
        .take()
        .expect("first window always publishes");
    assert_eq!(
        step.snapshot_seq(),
        3,
        "next sequence continues the adopted history"
    );
    assert!(step.frame().is_keyframe());
    assert_eq!(step.frame().header().base, None);
    assert_eq!(step.session(), p1.session());
    assert_eq!(step.generation(), p1.generation());
    let mut cursor = api::FrameCursor::new();
    let receipt = cursor
        .apply(step.frame().clone())
        .expect("fresh cursor accepts seq>1 complete adopted keyframe");
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(expected_snapshot(&session, 3)));
    assert_eq!(
        cursor.ui().expect("complete UI").revision,
        UiRevision::INITIAL.get()
    );
    let entities: Vec<&api::PresentationEntity> = cursor.entities().collect();
    assert_eq!(entities.len(), 2);
    assert!(
        entities
            .iter()
            .any(|entity| entity.appearance == hero_appearance())
    );
    assert!(entities.iter().any(|entity| entity.appearance == fallen));
    assert_eq!(fingerprint(&session), before_second_adopt);
}

// ---------------------------------------------------------------------------
// 11. Constructor validation: synthetic and non-fresh controllers rejected.
// ---------------------------------------------------------------------------

#[test]
fn constructor_rejects_synthetic_and_non_fresh_controllers_typed() {
    // The synthetic prototype is rejected by the existing host loader path
    // before any Normal session can exist; the synthetic game is unchanged.
    let synthetic = Game::new_synthetic(sim::GameInit::synthetic(SEED, session_id()))
        .expect("synthetic game constructor");
    assert_eq!(synthetic.view().mode(), sim::game::GameModeKind::Synthetic);
    let before = synthetic.view().rng_snapshots();
    let error = NormalController::from_game(synthetic.clone())
        .expect_err("synthetic mode must never become a Normal host or session");
    assert_eq!(
        error,
        NormalHostError::WrongMode {
            found: sim::game::GameModeKind::Synthetic
        }
    );
    assert_eq!(synthetic.view().mode(), sim::game::GameModeKind::Synthetic);
    assert_eq!(synthetic.view().rng_snapshots(), before);

    // A progressed controller is no longer a fresh session boundary: adoption
    // fails typed with the existing host freshness error (no reset/resume).
    let mut controller = staged_controller(SEED, pinned_far_fixture());
    match controller.step_tick().expect("first canonical tick") {
        sim::TickOutcome::Stepped(report) => assert_eq!(report.tick, sim_tick(1)),
        sim::TickOutcome::NoAdvance(no_advance) => panic!("unexpected NoAdvance {no_advance:?}"),
    }
    let meta = controller.frame_meta().expect("normal metadata");
    let ui_revision = controller.view().ui_revision();
    let error = NormalSession::from_controller(controller)
        .expect_err("progressed controller is not a fresh session boundary");
    assert_eq!(
        error,
        NormalHostError::NotFreshController {
            tick: meta.tick.get(),
            ui_revision: ui_revision.get(),
        }
    );
}
