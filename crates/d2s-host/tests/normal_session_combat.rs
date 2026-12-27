//! Contract tests for the opt-in bounded combat-status Normal session
//! presentation path.
//!
//! Every session is built from the compiled-in verified Normal runtime bundle
//! through real public `NormalSession` constructors and driven only through
//! the session's typed surface. No test fabricates a sealed frame, forges a
//! status, mutates canonical content, injects a synthetic game, depends on a
//! wall clock or relies on Bevy.

use d2s_client_api as api;
use d2s_content::normal_runtime::normal_static_content;
use d2s_host::{
    NORMAL_MANA_GLOBE_INFO_LABEL, NormalCombatPresentationError, NormalCombatPresentationStep,
    NormalCommandAction, NormalCommandInput, NormalController, NormalInputOutcome, NormalMoveInput,
    NormalPresentationStep, NormalSession, NormalSessionCombatAdvance, NormalSessionError,
    NormalSkillStatus, NormalStatusError, normal_combat_status, publish_normal_presentation,
};
use d2s_sim as sim;
use d2s_sim::game::{Game, NormalGameInit, NormalStagedFixture, PlayState, TickOutcome};
use d2s_sim::host::TICK_SECONDS;
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::movement::MotionStage;
use d2s_sim::normal_world::StagedSpawnRequest;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition};
use d2s_sim::skill_casts::SkillKind;
use d2s_sim::{CommandId, SessionId, Tick, UiRevision};

const SESSION: u64 = 42;
const SEED: u32 = 0x1234_5678;

fn session_id() -> SessionId {
    SessionId::new(SESSION).expect("safe session id")
}

fn command_id(raw: u64) -> CommandId {
    CommandId::new(raw).expect("safe command id")
}

fn sim_tick(raw: u64) -> Tick {
    Tick::new(raw).expect("safe tick")
}

fn close_fallen() -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 30).expect("bounded close spawn"),
        WorldFacing::WEST,
    )
}

fn far_fallen() -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 1000).expect("bounded far spawn"),
        WorldFacing::EAST,
    )
}

fn canonical_fixture_room(spawn: StagedSpawnRequest) -> NormalStagedFixture {
    NormalStagedFixture::canonical_first_hand(vec![spawn])
}

fn pinned_far_fixture() -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, vec![far_fallen()])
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

fn movement_only_session() -> NormalSession {
    let content = normal_static_content().expect("verified normal runtime bundle");
    NormalSession::new(
        NormalGameInit::fresh_start(SEED, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("fresh movement-only Normal session")
}

fn direction_input(id: u64, revision: UiRevision, x: i32, y: i32) -> NormalCommandInput {
    NormalCommandInput::new(
        command_id(id),
        Some(revision),
        NormalCommandAction::Move(
            NormalMoveInput::direction(x, y).expect("canonical full-deflection direction"),
        ),
    )
}

fn stop_input(id: u64, revision: UiRevision) -> NormalCommandInput {
    NormalCommandInput::new(
        command_id(id),
        Some(revision),
        NormalCommandAction::Move(NormalMoveInput::stop()),
    )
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

fn skill_kind(skill: OpeningSkill) -> SkillKind {
    match skill {
        OpeningSkill::FireBolt => SkillKind::FireBolt,
        OpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
        OpeningSkill::IceBolt => SkillKind::IceBolt,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct AuthorityFingerprint {
    tick: Tick,
    ui_revision: UiRevision,
    state: PlayState,
    level: u32,
    gold: u64,
    rng: [sim::StreamSnapshot; 3],
    draws: u64,
    position: (i32, i32),
    action: Option<sim::ActionState>,
    pending_commands: usize,
    ledger: sim::CommandLedger,
    seen_ids: Vec<CommandId>,
    next_seq: Option<u32>,
}

fn fingerprint(session: &NormalSession) -> AuthorityFingerprint {
    let view = session.view();
    let position = view.normal().expect("normal state").movement.position();
    let ledger = view.command_ledger().clone();
    let seen_ids = ledger
        .snapshot()
        .expect("canonical ledger snapshot")
        .seen_ids()
        .to_vec();
    AuthorityFingerprint {
        tick: view.tick(),
        ui_revision: view.ui_revision(),
        state: view.state().clone(),
        level: view.normal().expect("normal state").level,
        gold: view.normal().expect("normal state").run_gold,
        rng: view.rng_snapshots(),
        draws: view.gameplay_draws(),
        position: (position.x.raw(), position.y.raw()),
        action: view.hero().action.clone(),
        pending_commands: view.pending_command_count(),
        ledger,
        seen_ids,
        next_seq: view.next_expected_seq(),
    }
}

/// Prove the companion belongs to the exact current authoritative view and
/// sealed frame at the publication tick.
fn assert_companion_matches_view(
    session: &NormalSession,
    companion: &NormalCombatPresentationStep,
) {
    let view = session.view();
    let meta = session.frame_meta().expect("controller frame metadata");
    let header = companion.frame().header();

    assert_eq!(companion.tick(), api::Tick::new(view.tick().get()));
    assert_eq!(companion.tick(), meta.tick);
    assert_eq!(header.tick, companion.tick());
    assert_eq!(
        header.tick_duration,
        api::CANONICAL_TICK_DURATION,
        "tick duration remains the canonical integer 1/30 rational"
    );
    assert_eq!(header.tick_duration, meta.tick_duration);
    assert_eq!(
        companion.session(),
        api::SessionId::new(view.session_id().get())
    );
    assert_eq!(
        companion.generation(),
        api::GenerationId::new(view.generation_id().get())
    );
    assert_eq!(companion.session(), meta.session);
    assert_eq!(companion.generation(), meta.generation);
    assert!(companion.snapshot_seq() > 0);
    assert_eq!(header.snapshot, companion.snapshot());
    assert_eq!(header.snapshot.seq, companion.snapshot_seq());
    assert_eq!(header.snapshot.session, companion.session());
    assert_eq!(header.snapshot.generation, companion.generation());
    companion
        .validate_expected_identity(companion.snapshot(), companion.tick())
        .expect("companion identity matches sealed frame snapshot/tick");
    assert_eq!(
        companion.hero_motion().stage(),
        view.normal().expect("normal state").movement.stage()
    );
    match (view.normal_staged_fixture(), companion.fixture()) {
        (Some(projection), Some(facts)) => {
            assert_eq!(facts.scenario(), projection.scenario);
            assert_eq!(facts.staged_fixture(), projection.staged_fixture);
            assert_eq!(facts.opening(), projection.opening);
        }
        (None, None) => {}
        (projection, facts) => {
            panic!("fixture marker must match authoritative view: {projection:?} vs {facts:?}")
        }
    }
    let authoritative = normal_combat_status(&view).expect("validated bounded status");
    assert_eq!(
        companion.status(),
        &authoritative,
        "paired status must equal authoritative validated status at publication tick"
    );
}

fn assert_opening_default_status(companion: &NormalCombatPresentationStep) {
    let status = companion.status();
    assert_eq!(status.skill(), &NormalSkillStatus::NotLearned);
    assert_eq!(status.skill().known_skill(), None);
    assert_eq!(status.skill().cooldown(), None);
    assert!(!status.skill().is_learned());
    assert_eq!(status.life().current_half(), 160);
    assert_eq!(status.life().max_half(), 160);
    assert_eq!(status.life().current_shown(), 80);
    assert_eq!(status.life().max_shown(), 80);
    assert!(status.life().is_alive());
    assert_eq!(status.mana().current(), 35);
    assert_eq!(status.mana().max(), 35);
    assert!(status.mana().is_full_globe_not_consumed());
    assert_eq!(status.mana_info_label(), NORMAL_MANA_GLOBE_INFO_LABEL);
    assert_eq!(status.kills(), 0);
    assert_eq!(status.gold(), 0);
    assert_eq!(status.progress().level(), 1);
    assert_eq!(status.progress().total_xp(), 0);
    assert_eq!(status.progress().xp_into_level(), 0);
    assert_eq!(status.progress().pending_level_ups(), 0);
}

fn assert_bounded_window_matches_cursor(
    cursor: &mut api::FrameCursor,
    window: &NormalSessionCombatAdvance,
    expected_seq: u64,
) -> NormalCombatPresentationStep {
    let companion = window
        .combat_presentation()
        .expect("changed window publishes bounded companion")
        .clone();
    assert_eq!(companion.snapshot_seq(), expected_seq);
    assert_eq!(
        window.presentation().map(|step| step.snapshot()),
        Some(companion.snapshot())
    );
    let receipt = apply_step(cursor, companion.presentation());
    assert!(matches!(
        receipt.outcome,
        api::ApplyOutcome::KeyframeApplied | api::ApplyOutcome::DeltaApplied
    ));
    companion
}

#[test]
fn opt_in_first_windows_pair_opening_defaults_and_match_legacy_frames() {
    let fixture = canonical_fixture_room(close_fallen());
    let mut session = staged_session(SEED, fixture.clone());
    let mut cursor = api::FrameCursor::new();
    assert!(!session.bounded_combat_status_presentation_enabled());
    assert!(session.latest_combat_presentation().is_none());

    let before_enable = fingerprint(&session);
    session
        .enable_bounded_combat_status_presentation()
        .expect("staged bounded world has validated status");
    assert!(session.bounded_combat_status_presentation_enabled());
    assert!(session.latest_combat_presentation().is_none());
    assert_eq!(
        fingerprint(&session),
        before_enable,
        "opt-in enable is read-only for authority/clock/history"
    );

    let before_first = fingerprint(&session);
    let first = session
        .advance_window_bounded(0.0)
        .expect("first bounded window");
    assert_eq!(first.input(), &NormalInputOutcome::Idle);
    assert!(first.between_tick().is_none());
    let frame = first.frame();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, sim_tick(0));
    assert_eq!(frame.state, PlayState::Playing);
    assert!(frame.events.is_empty());
    assert_eq!(fingerprint(&session), before_first);

    let tick0 = assert_bounded_window_matches_cursor(&mut cursor, &first, 1);
    assert_eq!(tick0.tick(), api::Tick::new(0));
    assert!(tick0.frame().is_keyframe());
    assert!(tick0.opening_choices().is_none());
    assert_eq!(
        tick0.fixture().expect("staged fixture marker").opening(),
        sim::game::NormalFixtureOpening::CanonicalFirstHand
    );
    assert_opening_default_status(&tick0);
    assert_companion_matches_view(&session, &tick0);
    let cursor_ui = cursor.ui().expect("cursor UI");
    assert_eq!(cursor_ui.revision, UiRevision::INITIAL.get());
    let api::UiScreen::Hud(hud) = &cursor_ui.screen else {
        panic!("fresh bounded Normal run displays HUD");
    };
    assert_eq!(hud.life, 80);
    assert_eq!(hud.max_life, 80);
    assert_eq!(hud.elapsed_ticks, 0);

    // Equivalent fresh same-seeded legacy controller publishes the exact same
    // sealed frame bytes at tick 0 (finite same-state comparison, not a replay
    // equivalence claim).
    let mut legacy = staged_controller(SEED, fixture.clone());
    let legacy_tick0 = publish_normal_presentation(&mut legacy).expect("legacy tick0 frame");
    assert_eq!(tick0.frame().digest(), legacy_tick0.frame().digest());
    assert_eq!(tick0.frame().header(), legacy_tick0.frame().header());
    assert_eq!(tick0.frame().body(), legacy_tick0.frame().body());
    assert_eq!(tick0.snapshot(), legacy_tick0.snapshot());
    assert_eq!(tick0.tick(), legacy_tick0.tick());

    // Real tick 1 opens the canonical three-card hand; the bounded window
    // pairs its sealed frame with same-view status still explicit NotLearned.
    let before_opening_tick = fingerprint(&session);
    let opening_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("opening tick bounded window");
    assert_eq!(opening_window.frame().planned_ticks, 1);
    assert_eq!(opening_window.frame().ticks_executed, 1);
    assert_eq!(opening_window.frame().tick, sim_tick(1));
    assert!(opening_window.frame().interrupted);
    assert!(matches!(
        opening_window.frame().state,
        PlayState::LevelUp(_)
    ));
    // The real opening tick ran its authoritative draw, but presentation
    // injected no command/ledger entry and no extra RNG stream.
    assert_eq!(fingerprint(&session).ledger, before_opening_tick.ledger);

    let opening = assert_bounded_window_matches_cursor(&mut cursor, &opening_window, 2);
    assert_eq!(opening.tick(), api::Tick::new(1));
    assert_opening_default_status(&opening);
    assert_companion_matches_view(&session, &opening);

    let actual_cards = match session.view().state() {
        PlayState::LevelUp(level) => level.cards.clone(),
        other => panic!("expected OpeningFirstPick level-up, got {other:?}"),
    };
    assert_eq!(actual_cards.len(), 3);
    let choices = opening
        .opening_choices()
        .expect("actual displayed opening choices");
    assert_eq!(choices.len(), actual_cards.len());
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

    let ui = cursor.ui().expect("displayed opening UI");
    assert_eq!(ui.revision, session.view().ui_revision().get());
    let api::UiScreen::LevelUp(level_ui) = &ui.screen else {
        panic!("opening tick must display LevelUp screen");
    };
    assert_eq!(level_ui.offers.len(), 3);

    // Same finite comparison at the opening tick: step the legacy controller
    // through the same real authoritative tick and publish its legacy frame.
    let stepped = match legacy.step_tick().expect("legacy tick step") {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no_advance) => panic!("expected step, got {no_advance:?}"),
    };
    assert_eq!(stepped.tick, sim_tick(1));
    // Exact same seeded authoritative tick1 RNG state: presentation added no
    // extra draw beyond the genuine opening tick's own authoritative draws.
    assert_eq!(
        session.view().rng_snapshots(),
        legacy.view().rng_snapshots()
    );
    assert_eq!(
        session.view().gameplay_draws(),
        legacy.view().gameplay_draws()
    );
    let legacy_tick1 = publish_normal_presentation(&mut legacy).expect("legacy tick1 frame");
    assert_eq!(opening.frame().digest(), legacy_tick1.frame().digest());
    assert_eq!(opening.frame().header(), legacy_tick1.frame().header());
    assert_eq!(opening.frame().body(), legacy_tick1.frame().body());
    assert_eq!(opening.snapshot(), legacy_tick1.snapshot());

    // Quiet window after the hand opened publishes nothing and returns no
    // status for this window; the last published companion stays paired to
    // the last sealed frame.
    let quiet = session
        .advance_window_bounded(0.0)
        .expect("quiet bounded window");
    assert_eq!(quiet.input(), &NormalInputOutcome::Idle);
    assert!(quiet.between_tick().is_none());
    assert_eq!(quiet.frame().planned_ticks, 0);
    assert_eq!(quiet.frame().ticks_executed, 0);
    assert!(quiet.combat_presentation().is_none());
    assert!(quiet.presentation().is_none());
    let latest = session
        .latest_combat_presentation()
        .expect("last published companion retained");
    assert_eq!(latest.snapshot(), opening.snapshot());
    assert_eq!(latest.tick(), opening.tick());
    assert_eq!(latest.status(), opening.status());
    assert_eq!(latest.frame().digest(), opening.frame().digest());
}

#[test]
fn opt_in_pick_and_play_tick_status_matches_authoritative_real_cooldown() {
    let fixture = canonical_fixture_room(close_fallen());
    let mut session = staged_session(SEED, fixture);
    let mut cursor = api::FrameCursor::new();
    session
        .enable_bounded_combat_status_presentation()
        .expect("verified bounded status available");

    let first = session.advance_window_bounded(0.0).expect("initial window");
    assert_bounded_window_matches_cursor(&mut cursor, &first, 1);
    let opening_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("opening tick window");
    let opening = assert_bounded_window_matches_cursor(&mut cursor, &opening_window, 2);
    let choices = opening
        .opening_choices()
        .expect("actual opening choices")
        .clone();
    let chosen = *choices.choices().first().expect("first offered card");
    let opening_revision = cursor_ui_revision(&cursor);

    // Genuine offered-card pick through the session's canonical input queue.
    let before_pick = fingerprint(&session);
    session
        .enqueue_input(pick_input(100, opening_revision, chosen.skill()))
        .expect("bounded enqueue has capacity");
    let pick_window = session
        .advance_window_bounded(0.0)
        .expect("pick resolution window");
    let NormalInputOutcome::Commands(receipt) = pick_window.input() else {
        panic!("pick admission expected");
    };
    assert_eq!(receipt.admitted, vec![command_id(100)]);
    assert_eq!(receipt.target_tick, sim_tick(2));
    let between = pick_window
        .between_tick()
        .expect("between-tick pick resolved");
    assert_eq!(between.tick, sim_tick(1));
    assert_eq!(between.applied, vec![command_id(100)]);
    assert_eq!(between.state, PlayState::Playing);
    assert_eq!(pick_window.frame().planned_ticks, 0);
    assert_eq!(pick_window.frame().ticks_executed, 0);
    assert_eq!(pick_window.frame().tick, sim_tick(1));
    assert_eq!(pick_window.frame().state, PlayState::Playing);
    // Pick consumes no time/RNG and selects the actual offered skill without a
    // cast, extra UI growth, kills or XP.
    assert_eq!(session.view().tick(), before_pick.tick);
    assert_eq!(session.view().rng_snapshots(), before_pick.rng);
    assert_eq!(session.view().gameplay_draws(), before_pick.draws);
    assert_eq!(
        session.view().hero().action.as_ref().map(|a| a.skill),
        Some(chosen.skill())
    );
    assert!(
        session
            .view()
            .normal_world_view()
            .expect("staged world")
            .projectiles
            .is_empty()
    );
    let picked = assert_bounded_window_matches_cursor(&mut cursor, &pick_window, 3);
    assert_eq!(picked.tick(), api::Tick::new(1));
    assert_companion_matches_view(&session, &picked);
    let NormalSkillStatus::Known(known) = picked.status().skill() else {
        panic!("picked genuine card must make exactly that skill known");
    };
    assert_eq!(known.skill(), chosen.skill());
    assert_eq!(known.display_name(), chosen.skill().name());
    let kind = skill_kind(chosen.skill());
    let view = session.view();
    let world = view.normal_world().expect("active bounded world");
    let expected_recharge = world.rules().skill(kind).recharge_units();
    assert!(expected_recharge > 0);
    let cooldown = known.cooldown();
    assert_eq!(cooldown.recharge_units(), expected_recharge);
    assert_eq!(cooldown.remaining_units(), 0);
    assert!(cooldown.ready());
    assert_eq!(cooldown.remaining_ticks_ceiling(), 0);
    assert_eq!(cooldown.time_units_per_second(), 30_000);
    assert_eq!(picked.status().kills(), 0);
    assert_eq!(picked.status().gold(), 0);
    assert_eq!(picked.status().progress().level(), 1);
    assert_eq!(picked.status().progress().total_xp(), 0);
    assert_eq!(picked.status().progress().xp_into_level(), 0);
    assert_eq!(picked.status().progress().pending_level_ups(), 0);
    assert_eq!(picked.status().life().current_half(), 160);
    assert_eq!(picked.status().mana().current(), 35);
    assert_eq!(picked.status().mana().max(), 35);
    assert_eq!(
        cursor.ui().expect("post-pick HUD").revision,
        between.ui_revision.get()
    );

    // Quiet window publishes nothing / returns no new status and consumes no
    // time or RNG.
    let quiet_before = fingerprint(&session);
    let quiet = session
        .advance_window_bounded(0.0)
        .expect("quiet bounded window");
    assert_eq!(quiet.input(), &NormalInputOutcome::Idle);
    assert!(quiet.between_tick().is_none());
    assert_eq!(quiet.frame().planned_ticks, 0);
    assert_eq!(quiet.frame().ticks_executed, 0);
    assert!(quiet.combat_presentation().is_none());
    assert_eq!(fingerprint(&session), quiet_before);

    // Real play tick auto-casts the selected skill via the authoritative skills
    // phase and resets its cooldown through the real world tick. The bounded
    // companion at that publication tick must match the live validated status
    // getter and raw world cooldown exactly.
    let cast_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("play tick bounded window");
    assert_eq!(cast_window.frame().planned_ticks, 1);
    assert_eq!(cast_window.frame().ticks_executed, 1);
    assert_eq!(cast_window.frame().tick, sim_tick(2));
    let cast_skills: Vec<SkillKind> = cast_window
        .frame()
        .events
        .iter()
        .filter_map(|event| match event {
            sim::SimEvent::NormalWorldStep { outcome, .. } => Some(
                outcome
                    .skill_phase
                    .casts
                    .iter()
                    .map(|cast| cast.skill)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(cast_skills, vec![kind]);
    let cast = assert_bounded_window_matches_cursor(&mut cursor, &cast_window, 4);
    assert_eq!(cast.tick(), api::Tick::new(2));
    assert_companion_matches_view(&session, &cast);
    let NormalSkillStatus::Known(cast_known) = cast.status().skill() else {
        panic!("known skill persists after cast");
    };
    assert_eq!(cast_known.skill(), chosen.skill());
    let cast_cooldown = cast_known.cooldown();
    assert_eq!(cast_cooldown.recharge_units(), expected_recharge);
    assert_eq!(cast_cooldown.remaining_units(), expected_recharge - 1_000);
    assert!(cast_cooldown.remaining_units() > 0);
    assert!(!cast_cooldown.ready());
    assert_eq!(
        cast_cooldown.remaining_ticks_ceiling(),
        u64::try_from(cast_cooldown.remaining_units())
            .expect("positive remaining units")
            .div_ceil(1_000)
    );
    assert!(cast_cooldown.remaining_ticks_ceiling() > 0);

    let live_view = session.view();
    let live_world = live_view.normal_world().expect("active bounded world");
    assert_eq!(
        cast_cooldown.remaining_units(),
        live_world.skills().cooldown(kind).remaining_units(),
        "cooldown equals the raw authoritative world remainder"
    );
    // Every reported metric equals the authoritative world/Normal substate at
    // the publication tick; status awards/creates nothing extra.
    let status = cast.status();
    assert_eq!(status.progress().level(), live_world.level());
    assert_eq!(status.progress().level(), live_view.normal().unwrap().level);
    assert_eq!(status.progress().total_xp(), live_world.total_xp());
    assert_eq!(
        status.progress().xp_into_level(),
        live_world.xp_into_level()
    );
    assert_eq!(
        status.progress().pending_level_ups(),
        live_world.pending_level_ups()
    );
    let dead_actors = live_world
        .actors()
        .iter()
        .filter(|actor| !actor.health().is_alive())
        .count();
    assert_eq!(
        status.kills(),
        u32::try_from(dead_actors).expect("bounded kill count")
    );
    assert_eq!(status.kills(), live_view.normal().unwrap().kills);
    assert_eq!(status.gold(), live_view.normal().unwrap().run_gold);
    assert_eq!(
        status.life().current_half(),
        live_world.hero_health().current()
    );
    assert_eq!(status.life().max_half(), live_world.hero_health().max());
    assert_eq!(status.mana().current(), 35);
    assert_eq!(status.mana().max(), 35);
    assert!(status.mana().is_full_globe_not_consumed());

    let latest = session
        .latest_combat_presentation()
        .expect("latest companion retained");
    assert_eq!(latest.snapshot(), cast.snapshot());
    assert_eq!(latest.status(), cast.status());
    assert_eq!(latest.frame().digest(), cast.frame().digest());
}

#[test]
fn opt_in_pause_resume_and_movement_keep_core_semantics_and_paired_status() {
    let mut session = staged_session(SEED, pinned_far_fixture());
    let mut cursor = api::FrameCursor::new();
    session
        .enable_bounded_combat_status_presentation()
        .expect("pinned staged bounded status available");

    let first_window = session.advance_window_bounded(0.0).expect("initial window");
    let first = assert_bounded_window_matches_cursor(&mut cursor, &first_window, 1);
    assert_eq!(first.tick(), api::Tick::new(0));
    assert_companion_matches_view(&session, &first);
    let NormalSkillStatus::Known(initial_known) = first.status().skill() else {
        panic!("pinned opening fixture makes Fire Bolt known");
    };
    assert_eq!(initial_known.skill(), OpeningSkill::FireBolt);
    assert_eq!(first.status().life().current_shown(), 80);
    assert_eq!(first.status().mana().current(), 35);

    // Real movement through the canonical input/admission path; bounded status
    // stays on the same publication view.
    let revision = cursor_ui_revision(&cursor);
    session
        .enqueue_input(direction_input(1, revision, 65_536, 0))
        .expect("bounded enqueue");
    let move_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("movement window");
    assert_eq!(move_window.frame().planned_ticks, 1);
    assert_eq!(move_window.frame().ticks_executed, 1);
    assert_eq!(move_window.frame().tick, sim_tick(1));
    let expected_motion = session.view().normal().expect("normal").movement.stage();
    assert!(matches!(expected_motion, MotionStage::Direction(_)));
    let moved = assert_bounded_window_matches_cursor(&mut cursor, &move_window, 2);
    assert_eq!(moved.tick(), api::Tick::new(1));
    assert_eq!(moved.hero_motion().stage(), expected_motion);
    assert_companion_matches_view(&session, &moved);

    let move_revision = cursor_ui_revision(&cursor);
    session
        .enqueue_input(stop_input(2, move_revision))
        .expect("stop enqueue");
    let stop_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("stop movement window");
    assert_eq!(stop_window.frame().ticks_executed, 1);
    assert_eq!(stop_window.frame().tick, sim_tick(2));
    let stopped = assert_bounded_window_matches_cursor(&mut cursor, &stop_window, 3);
    assert_eq!(stopped.tick(), api::Tick::new(2));
    assert_eq!(
        stopped.hero_motion().stage(),
        session.view().normal().expect("normal").movement.stage()
    );
    assert_companion_matches_view(&session, &stopped);

    // Real Pause transition: same tick, UI revision bump, no time/RNG change.
    let before_pause = fingerprint(&session);
    let paused = session.pause().expect("receiver pause transition");
    assert_eq!(paused.tick, sim_tick(2));
    assert!(matches!(paused.state, PlayState::Paused));
    assert!(paused.ui_revision.get() > before_pause.ui_revision.get());
    assert_eq!(session.view().tick(), before_pause.tick);
    assert_eq!(session.view().rng_snapshots(), before_pause.rng);
    assert_eq!(session.view().gameplay_draws(), before_pause.draws);
    assert_eq!(
        session.view().command_ledger(),
        &before_pause.ledger,
        "pause transition adds no command"
    );

    let paused_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("paused window accepts canonical non-playing behavior");
    assert_eq!(paused_window.frame().planned_ticks, 0);
    assert_eq!(paused_window.frame().ticks_executed, 0);
    assert_eq!(paused_window.frame().tick, sim_tick(2));
    assert_eq!(paused_window.frame().state, PlayState::Paused);
    assert_eq!(session.clock().carry_seconds(), 0.0);
    let paused_companion = assert_bounded_window_matches_cursor(&mut cursor, &paused_window, 4);
    assert_eq!(paused_companion.tick(), api::Tick::new(2));
    assert_companion_matches_view(&session, &paused_companion);
    let NormalSkillStatus::Known(paused_known) = paused_companion.status().skill() else {
        panic!("known skill status remains available while paused");
    };
    assert_eq!(paused_known.skill(), OpeningSkill::FireBolt);
    assert_eq!(paused_companion.status().life().current_shown(), 80);
    assert_eq!(paused_companion.status().mana().current(), 35);
    assert_eq!(paused_companion.status().kills(), 0);
    assert_eq!(paused_companion.status().progress().level(), 1);
    let api::UiScreen::Pause = cursor.ui().expect("paused cursor UI").screen else {
        panic!("paused bounded presentation must keep the observed Pause screen");
    };
    let paused_fingerprint = fingerprint(&session);
    assert_eq!(paused_fingerprint.tick, before_pause.tick);
    assert_eq!(paused_fingerprint.rng, before_pause.rng);

    // Real Resume transition and same-tick HUD publication; no time advanced by
    // the transition itself.
    let resumed = session.resume().expect("receiver resume transition");
    assert_eq!(resumed.tick, sim_tick(2));
    assert!(matches!(resumed.state, PlayState::Playing));
    assert!(resumed.ui_revision.get() > paused.ui_revision.get());
    assert_eq!(fingerprint(&session).tick, before_pause.tick);
    assert_eq!(fingerprint(&session).rng, before_pause.rng);
    let resumed_window = session
        .advance_window_bounded(0.0)
        .expect("resume HUD window");
    assert_eq!(resumed_window.frame().planned_ticks, 0);
    assert_eq!(resumed_window.frame().ticks_executed, 0);
    assert_eq!(resumed_window.frame().tick, sim_tick(2));
    let resumed_companion = assert_bounded_window_matches_cursor(&mut cursor, &resumed_window, 5);
    assert_eq!(resumed_companion.tick(), api::Tick::new(2));
    assert_companion_matches_view(&session, &resumed_companion);
    assert!(matches!(
        cursor.ui().expect("resumed cursor UI").screen,
        api::UiScreen::Hud(_)
    ));

    // Existing default producer path after opt-in: advance_window publishes
    // through the bounded companion and keeps it retrievable for the sealed
    // step, with no extra frame on a quiet 0-second window.
    let quiet = session.advance_window(0.0).expect("quiet legacy producer");
    assert!(quiet.presentation.is_none());
    assert_eq!(
        session
            .latest_combat_presentation()
            .expect("latest")
            .snapshot(),
        resumed_companion.snapshot()
    );
    let advanced = session
        .advance_window(TICK_SECONDS)
        .expect("opted-in legacy producer window");
    assert_eq!(advanced.frame.planned_ticks, 1);
    assert_eq!(advanced.frame.ticks_executed, 1);
    assert_eq!(advanced.frame.tick, sim_tick(3));
    let step = advanced
        .presentation
        .as_ref()
        .expect("changed tick publishes via opted-in producer");
    let latest = session
        .latest_combat_presentation()
        .expect("optioned companion retained");
    assert_eq!(latest.snapshot(), step.snapshot());
    assert_eq!(latest.tick(), step.tick());
    assert_eq!(latest.frame().digest(), step.frame().digest());
    assert_eq!(latest.tick(), api::Tick::new(3));
    assert_companion_matches_view(&session, latest);
    assert_eq!(
        latest.frame().header().tick_duration,
        api::CANONICAL_TICK_DURATION
    );
}

#[test]
fn movement_only_opt_in_fails_typed_without_state_change_and_legacy_default_works() {
    let mut session = movement_only_session();
    let before = fingerprint(&session);
    assert_eq!(
        normal_combat_status(&session.view()),
        Err(NormalStatusError::NoActiveBoundedWorld)
    );

    // Explicit opt-in fails typed with exact bounded status error and leaves
    // opt-in flag, controller, clock, history and latest companion unchanged.
    let error = session
        .enable_bounded_combat_status_presentation()
        .expect_err("movement-only Normal has no active bounded combat world");
    assert_eq!(error, NormalStatusError::NoActiveBoundedWorld);
    assert!(!session.bounded_combat_status_presentation_enabled());
    assert!(session.latest_combat_presentation().is_none());
    assert_eq!(fingerprint(&session), before);
    assert_eq!(session.clock().carry_seconds(), 0.0);

    // Bounded window method itself fails before any window stage: distinct
    // wrapper preserves the typed bounded presentation/status error, no
    // controller/clock/ledger/input/tick mutation, no frame.
    let error = session
        .advance_window_bounded(0.5)
        .expect_err("bounded window cannot run without active bounded status");
    assert!(matches!(
        error,
        NormalSessionError::BoundedPresentation(ref boxed)
            if matches!(
                boxed.as_ref(),
                NormalCombatPresentationError::Status(NormalStatusError::NoActiveBoundedWorld)
            )
    ));
    assert!(error.to_string().contains("bounded presentation"));
    assert!(std::error::Error::source(&error).is_some());
    assert!(!session.bounded_combat_status_presentation_enabled());
    assert!(session.latest_combat_presentation().is_none());
    assert_eq!(fingerprint(&session), before);
    assert_eq!(session.clock().carry_seconds(), 0.0);
    assert_eq!(session.pending_input_count(), 0);

    // Default legacy session remains usable and publishes its legacy frames
    // without requiring bounded status.
    let mut cursor = api::FrameCursor::new();
    let mut first = session.advance_window(0.0).expect("legacy first window");
    let first_step = first
        .presentation
        .take()
        .expect("legacy first window publishes");
    assert_eq!(first_step.snapshot_seq(), 1);
    assert_eq!(first_step.tick(), api::Tick::new(0));
    assert!(first_step.fixture().is_none());
    assert_eq!(first_step.hero_motion().stage(), MotionStage::Idle);
    assert_eq!(fingerprint(&session), before);
    apply_step(&mut cursor, &first_step);
    assert!(!session.bounded_combat_status_presentation_enabled());
    assert!(session.latest_combat_presentation().is_none());

    let opening_window = session
        .advance_window(TICK_SECONDS)
        .expect("legacy movement-only opening tick window");
    assert_eq!(opening_window.frame.planned_ticks, 1);
    assert_eq!(opening_window.frame.ticks_executed, 1);
    assert_eq!(opening_window.frame.tick, sim_tick(1));
    let opening_step = opening_window
        .presentation
        .as_ref()
        .expect("legacy opening tick publishes");
    assert_eq!(opening_step.snapshot_seq(), 2);
    assert!(opening_step.fixture().is_none());
    let choices = opening_step
        .opening_choices()
        .expect("movement-only opening offer remains explicit");
    assert_eq!(choices.len(), 3);
    apply_step(&mut cursor, opening_step);
    assert!(!session.bounded_combat_status_presentation_enabled());
    assert!(session.latest_combat_presentation().is_none());
}

#[test]
fn opt_in_adopted_already_published_controller_preserves_sequence_and_no_duplicate_command() {
    let fixture = pinned_far_fixture();
    let mut controller = staged_controller(SEED, fixture);
    let prior = publish_normal_presentation(&mut controller).expect("prior host publication");
    assert_eq!(prior.snapshot_seq(), 1);
    assert!(prior.frame().is_keyframe());
    assert_eq!(prior.tick(), api::Tick::new(0));
    let legacy_controller_state = {
        let view = controller.view();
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

    let mut session = NormalSession::from_controller(controller)
        .expect("already-published fresh boundary controller adoptable");
    let before_enable = fingerprint(&session);
    assert_eq!(session.presentation_epoch(), 1);
    assert!(session.keyframe_requested());
    session
        .enable_bounded_combat_status_presentation()
        .expect("adopted staged bounded world status available");
    assert_eq!(
        fingerprint(&session),
        before_enable,
        "opt-in after adoption changes no authority or pending command"
    );

    let mut cursor = api::FrameCursor::new();
    // Existing producer path after opt-in: first adopted window must still
    // publish the requested complete keyframe at preserved sequence 2, with
    // the paired companion retrievable for that exact sealed frame.
    let mut adopted_first = session
        .advance_window(0.0)
        .expect("adopted opted-in first window publishes");
    assert_eq!(adopted_first.frame.planned_ticks, 0);
    assert_eq!(adopted_first.frame.ticks_executed, 0);
    assert_eq!(adopted_first.frame.tick, sim_tick(0));
    let step = adopted_first
        .presentation
        .take()
        .expect("adopted first window publishes");
    assert_eq!(step.snapshot_seq(), 2);
    assert!(step.frame().is_keyframe());
    assert_eq!(step.frame().header().base, None);
    assert_eq!(step.session(), prior.session());
    assert_eq!(step.generation(), prior.generation());
    assert_eq!(step.tick(), api::Tick::new(0));
    let latest = session
        .latest_combat_presentation()
        .expect("opted-in adopted publication paired status");
    assert_eq!(latest.snapshot(), step.snapshot());
    assert_eq!(latest.frame().digest(), step.frame().digest());
    assert_companion_matches_view(&session, latest);
    let receipt = apply_step(&mut cursor, &step);
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(
        (
            session.view().tick(),
            session.view().ui_revision(),
            session.view().rng_snapshots(),
            session.view().gameplay_draws(),
            {
                let pos = session.view().normal().expect("normal").movement.position();
                (pos.x.raw(), pos.y.raw())
            },
            session.view().hero().action.clone(),
            session.view().pending_command_count(),
            session.view().command_ledger().clone(),
        ),
        legacy_controller_state,
        "adoption + opt-in + bounded publication change no authority/history beyond presentation keyframe"
    );

    // A genuine admitted command executes exactly once; the bounded window
    // preserves single simulation step and never duplicates the command id.
    let revision = cursor_ui_revision(&cursor);
    session
        .enqueue_input(direction_input(77, revision, 65_536, 0))
        .expect("bounded enqueue");
    let move_window = session
        .advance_window_bounded(TICK_SECONDS)
        .expect("command window");
    let NormalInputOutcome::Commands(receipt) = move_window.input() else {
        panic!("movement command admission expected");
    };
    assert_eq!(receipt.admitted, vec![command_id(77)]);
    assert_eq!(receipt.target_tick, sim_tick(1));
    assert!(move_window.between_tick().is_none());
    assert_eq!(move_window.frame().planned_ticks, 1);
    assert_eq!(move_window.frame().ticks_executed, 1);
    assert_eq!(move_window.frame().tick, sim_tick(1));
    assert_eq!(session.view().pending_command_count(), 0);
    let view_after_move = session.view();
    let ledger = view_after_move.command_ledger();
    assert!(ledger.contains_command_id(command_id(77)));
    assert_eq!(
        ledger
            .snapshot()
            .expect("canonical ledger snapshot")
            .seen_ids()
            .iter()
            .filter(|&&id| id == command_id(77))
            .count(),
        1,
        "presentation must never duplicate an admitted command"
    );
    let moved = assert_bounded_window_matches_cursor(&mut cursor, &move_window, 3);
    assert_eq!(moved.tick(), api::Tick::new(1));
    assert_companion_matches_view(&session, &moved);
    assert_eq!(
        moved.hero_motion().stage(),
        session.view().normal().expect("normal").movement.stage()
    );
}
