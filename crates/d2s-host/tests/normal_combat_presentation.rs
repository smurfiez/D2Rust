//! Contract tests for the bounded Normal presentation + combat-status
//! companion factory.
//!
//! Every controller is built from the compiled-in verified Normal runtime
//! bundle and driven only through real public `d2s_sim::Game` constructors,
//! commands and the existing read-only helpers. No test fabricates a sealed
//! frame, forges a status value, mutates canonical content or relies on Bevy,
//! wall clock or extra RNG.

use std::sync::OnceLock;

use d2s_client_api as api;
use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_host::{
    NORMAL_MANA_GLOBE_INFO_LABEL, NormalCombatPresentationError, NormalCombatPresentationStep,
    NormalCombatStatus, NormalController, NormalOpeningOfferFacts, NormalSkillStatus,
    NormalStatusError, normal_combat_status, publish_normal_presentation,
    publish_normal_presentation_with_combat_status,
};
use d2s_sim as sim;
use d2s_sim::game::{
    Game, GameModeKind, LevelUpOffer, NormalFixtureOpening, NormalGameInit, NormalStagedFixture,
    PlayState, TickOutcome,
};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::movement::MotionStage;
use d2s_sim::normal_world::{NormalWorldScenarioKind, StagedSpawnRequest};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition};
use d2s_sim::skill_casts::SkillKind;
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, CommandId, SessionId, SimEvent, StepReport, Tick,
};

const SESSION: u64 = 42;
const SEED: u32 = 0x1234_5678;

fn content() -> &'static ValidatedNormalContentBundle {
    static CONTENT: OnceLock<ValidatedNormalContentBundle> = OnceLock::new();
    CONTENT.get_or_init(|| {
        normal_static_content().expect("compiled-in verified normal-runtime bundle")
    })
}

fn session_id() -> SessionId {
    SessionId::new(SESSION).expect("safe session id")
}

fn sim_tick(raw: u64) -> Tick {
    Tick::new(raw).expect("safe tick")
}

fn api_tick(raw: u64) -> api::Tick {
    api::Tick::new(raw)
}

fn close_fallen() -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 30).expect("bounded close spawn"),
        WorldFacing::WEST,
    )
}

fn staged_controller(seed: u32, fixture: NormalStagedFixture) -> NormalController {
    let content = content();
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

fn canonical_host_with_close_fallen() -> NormalController {
    staged_controller(
        SEED,
        NormalStagedFixture::canonical_first_hand(vec![close_fallen()]),
    )
}

fn movement_only_host() -> NormalController {
    let content = content();
    NormalController::new(
        NormalGameInit::fresh_start(SEED, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("verified movement-only Normal host")
}

fn step_once(host: &mut NormalController) -> StepReport {
    match host.step_tick().expect("tick execution") {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no_advance) => {
            panic!("expected Stepped, got {no_advance:?}");
        }
    }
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

fn offered_cards(host: &NormalController) -> Vec<sim::opening::Card> {
    match host.view().state() {
        PlayState::LevelUp(level) => {
            assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
            level.cards.clone()
        }
        other => panic!("expected OpeningFirstPick level-up state, got {other:?}"),
    }
}

fn skill_kind(skill: OpeningSkill) -> SkillKind {
    match skill {
        OpeningSkill::FireBolt => SkillKind::FireBolt,
        OpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
        OpeningSkill::IceBolt => SkillKind::IceBolt,
    }
}

/// Prove this companion was built from the view's exact current state: sealed
/// header, snapshot/tick identity, sidecar facts and validated status all match
/// the one authoritative view at the publication tick.
fn assert_companion_matches_current_view(
    host: &NormalController,
    step: &NormalCombatPresentationStep,
) {
    let view = host.view();
    let meta = host.frame_meta().expect("controller frame metadata");
    let header = step.frame().header();

    assert_eq!(step.tick(), api_tick(view.tick().get()));
    assert_eq!(step.tick(), meta.tick);
    assert_eq!(header.tick, step.tick());
    assert_eq!(header.tick_duration, meta.tick_duration);
    assert_eq!(step.session(), api::SessionId::new(view.session_id().get()));
    assert_eq!(
        step.generation(),
        api::GenerationId::new(view.generation_id().get())
    );
    assert_eq!(step.session(), meta.session);
    assert_eq!(step.generation(), meta.generation);
    assert!(step.snapshot_seq() > 0);
    assert_eq!(header.snapshot, step.snapshot());
    assert_eq!(step.snapshot().seq, step.snapshot_seq());
    assert_eq!(step.snapshot().session, step.session());
    assert_eq!(step.snapshot().generation, step.generation());
    step.validate_expected_identity(step.snapshot(), step.tick())
        .expect("sealed identity matches expected companion snapshot/tick");

    assert_eq!(
        step.hero_motion().stage(),
        view.normal().expect("normal state").movement.stage()
    );
    match (view.normal_staged_fixture(), step.fixture()) {
        (Some(projection), Some(facts)) => {
            assert_eq!(facts.scenario(), projection.scenario);
            assert_eq!(facts.staged_fixture(), projection.staged_fixture);
            assert_eq!(facts.opening(), projection.opening);
        }
        (None, None) => {}
        (projection, facts) => panic!(
            "fixture marker must match the one authoritative view: view {projection:?} vs step {facts:?}"
        ),
    }

    let latest = host.latest_frame().expect("published frame retained");
    assert_eq!(latest.header(), header);
    assert_eq!(latest.frame(), step.frame().frame());
    assert_eq!(latest.digest(), step.frame().digest());

    let authoritative = normal_combat_status(&view).expect("validated bounded status");
    assert_eq!(step.status(), &authoritative);
    assert_eq!(
        NormalCombatStatus::from_view(&view).expect("validated from_view status"),
        authoritative
    );
}

/// Publish one bounded companion while proving the call itself changes no
/// authoritative state, RNG, ledger key set, UI revision, pending command or
/// save bytes. Only the presentation stream advances through publication.
fn publish_companion_read_only(host: &mut NormalController) -> NormalCombatPresentationStep {
    let before_save = host.export_save().expect("save export");
    let before_tick = host.view().tick();
    let before_level = host.view().normal().expect("normal state").level;
    let before_gold = host.view().normal().expect("normal state").run_gold;
    let before_rng = host.view().rng_snapshots();
    let before_draws = host.view().gameplay_draws();
    let before_ledger = host.view().command_ledger().clone();
    let before_seen_ids = before_ledger
        .snapshot()
        .expect("canonical ledger snapshot")
        .seen_ids()
        .to_vec();
    let before_next_seq = host.view().next_expected_seq();
    let before_ui_revision = host.view().ui_revision();
    let before_state = host.view().state().clone();
    let before_pending: Vec<CommandId> = host
        .view()
        .pending_commands()
        .map(|envelope| envelope.id())
        .collect();
    let before_sequence = host
        .publisher()
        .checkpoint()
        .map(|checkpoint| checkpoint.snapshot.seq);

    let step = publish_normal_presentation_with_combat_status(host)
        .expect("bounded companion publication");

    assert_eq!(host.export_save().expect("save export"), before_save);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(
        host.view().normal().expect("normal state").level,
        before_level
    );
    assert_eq!(
        host.view().normal().expect("normal state").run_gold,
        before_gold
    );
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().command_ledger(), &before_ledger);
    assert_eq!(
        host.view()
            .command_ledger()
            .snapshot()
            .expect("canonical ledger snapshot")
            .seen_ids(),
        before_seen_ids.as_slice(),
        "the admitted command-id key set must be unchanged by presentation"
    );
    assert_eq!(host.view().next_expected_seq(), before_next_seq);
    assert_eq!(host.view().ui_revision(), before_ui_revision);
    assert_eq!(host.view().state(), &before_state);
    assert_eq!(
        host.view()
            .pending_commands()
            .map(|envelope| envelope.id())
            .collect::<Vec<_>>(),
        before_pending
    );
    // Publication advances only the presentation stream: expected next
    // sequence is either unchanged (no prior frame) or prior seq + 1, and the
    // captured tick is the unchanged authoritative tick.
    let after_sequence = host
        .publisher()
        .checkpoint()
        .expect("published checkpoint exists")
        .snapshot
        .seq;
    assert_eq!(after_sequence, before_sequence.unwrap_or(0) + 1);
    assert_eq!(step.tick(), api_tick(before_tick.get()));
    assert_eq!(step.frame().header().tick, step.tick());

    assert_companion_matches_current_view(host, &step);
    step
}

#[test]
fn bounded_companion_reports_stage_zero_defaults_pick_and_real_positive_cooldown() {
    let mut host = canonical_host_with_close_fallen();

    // Tick 0 genuine authoritative defaults: explicit NotLearned skill, full
    // 160/160 half life (80/80 displayed) and full 35/35 mana globe as read
    // from the real bounded world/Normal state; nothing is synthesized.
    let initial_status = {
        let view = host.view();
        let status = normal_combat_status(&view).expect("validated bounded status");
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
        assert_eq!(status.mana().info_label(), NORMAL_MANA_GLOBE_INFO_LABEL);
        assert_eq!(status.progress().level(), 1);
        assert_eq!(status.progress().total_xp(), 0);
        assert_eq!(status.kills(), 0);
        assert_eq!(status.gold(), 0);
        status
    };

    let tick0 = publish_companion_read_only(&mut host);
    assert_eq!(tick0.tick(), api_tick(0));
    assert_eq!(tick0.snapshot_seq(), 1);
    assert_eq!(tick0.status(), &initial_status);
    assert_eq!(
        tick0.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert!(tick0.opening_choices().is_none());
    let fixture = tick0.fixture().expect("staged fixture marker");
    assert_eq!(fixture.scenario(), NormalWorldScenarioKind::StagedFixture);
    assert!(fixture.staged_fixture());
    assert_eq!(fixture.opening(), NormalFixtureOpening::CanonicalFirstHand);

    // Real tick 1 opens the canonical three-card opening hand. Before picking,
    // the companion still reports explicit NotLearned and actual open cards.
    assert_eq!(step_once(&mut host).tick, sim_tick(1));
    let offered = offered_cards(&host);
    assert_eq!(offered.len(), 3);
    let offer_step = publish_companion_read_only(&mut host);
    assert_eq!(offer_step.tick(), api_tick(1));
    assert_eq!(
        offer_step.status().skill(),
        &NormalSkillStatus::NotLearned,
        "displaying the opening hand does not grant or infer a known skill"
    );
    let choices = offer_step
        .opening_choices()
        .expect("actual displayed opening choices");
    assert_eq!(choices.len(), offered.len());
    for (position, (choice, card)) in choices.choices().iter().zip(offered.iter()).enumerate() {
        assert_eq!(choice.index(), position as u8);
        assert_eq!(choice.skill(), card.skill);
        assert_eq!(choice.level(), card.level);
    }

    // Pick a genuine offered card through the existing public command and
    // between-tick path; no cast, tick advance or RNG draw occurs.
    let chosen = *choices.choices().first().expect("first offered card");
    let chosen_kind = skill_kind(chosen.skill());
    let before_pick_rng = host.view().rng_snapshots();
    let before_pick_tick = host.view().tick();
    let outcome = admit_pick_actual(&mut host, 100, chosen.index());
    assert_eq!(outcome.tick, sim_tick(1));
    assert_eq!(outcome.applied.len(), 1);
    assert_eq!(host.view().tick(), before_pick_tick);
    assert_eq!(host.view().rng_snapshots(), before_pick_rng);
    assert_eq!(host.view().state(), &PlayState::Playing);
    assert_eq!(
        host.view()
            .hero()
            .action
            .as_ref()
            .map(|action| action.skill),
        Some(chosen.skill())
    );

    // The companion published at the same tick as the pick reports the actual
    // known skill, its verified recharge and its real (ready, uncast) cooldown.
    let picked_step = publish_companion_read_only(&mut host);
    assert_eq!(picked_step.tick(), api_tick(1));
    let NormalSkillStatus::Known(picked_known) = picked_step.status().skill() else {
        panic!("picked opening card must be known");
    };
    assert_eq!(picked_known.skill(), chosen.skill());
    assert_eq!(picked_known.display_name(), chosen.skill().name());
    let view = host.view();
    let world = view.normal_world().expect("active bounded world");
    let expected_recharge = world.rules().skill(chosen_kind).recharge_units();
    assert!(expected_recharge > 0);
    assert_eq!(picked_known.cooldown().recharge_units(), expected_recharge);
    assert_eq!(picked_known.cooldown().remaining_units(), 0);
    assert!(picked_known.cooldown().ready());
    assert_eq!(picked_known.cooldown().remaining_ticks_ceiling(), 0);

    // One real authoritative tick auto-casts the chosen skill, resets its
    // cooldown and leaves a positive remaining remainder. Publish the bounded
    // companion at that publication tick and match the authoritative status.
    let cast_report = step_once(&mut host);
    assert_eq!(cast_report.tick, sim_tick(2));
    let cast_skills: Vec<SkillKind> = cast_report
        .events
        .iter()
        .filter_map(|event| match event {
            SimEvent::NormalWorldStep { outcome, .. } => Some(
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
    assert_eq!(
        cast_skills,
        vec![chosen_kind],
        "the actual picked opening skill cast through the authoritative skills phase"
    );

    let cast_step = publish_companion_read_only(&mut host);
    assert_eq!(cast_step.tick(), api_tick(2));
    let authoritative = normal_combat_status(&host.view()).expect("validated status");
    assert_eq!(cast_step.status(), &authoritative);
    let NormalSkillStatus::Known(cast_known) = cast_step.status().skill() else {
        panic!("known opening skill persists after the cast");
    };
    assert_eq!(cast_known.skill(), chosen.skill());
    let cooldown = cast_known.cooldown();
    assert_eq!(cooldown.recharge_units(), expected_recharge);
    assert!(cooldown.recharge_units() > 0);
    assert!(cooldown.remaining_units() > 0);
    assert!(!cooldown.ready());
    assert!(cooldown.remaining_ticks_ceiling() > 0);
    assert_eq!(
        cooldown.remaining_ticks_ceiling(),
        u64::try_from(cooldown.remaining_units())
            .expect("positive remaining units")
            .div_ceil(1_000)
    );
    assert_eq!(cooldown.remaining_units(), expected_recharge - 1_000);

    // Status level/kills/XP/gold/life/mana all equal the authoritative world
    // and validated Normal status at the publication tick.
    let status = cast_step.status();
    let view = host.view();
    let normal = view.normal().expect("normal state");
    let world = view.normal_world().expect("active bounded world");
    assert_eq!(
        cooldown.remaining_units(),
        world.skills().cooldown(chosen_kind).remaining_units(),
        "cooldown is the raw authoritative remainder"
    );
    assert_eq!(status.progress().level(), world.level());
    assert_eq!(status.progress().level(), normal.level);
    assert_eq!(status.progress().total_xp(), world.total_xp());
    assert_eq!(status.progress().xp_into_level(), world.xp_into_level());
    assert_eq!(
        status.progress().pending_level_ups(),
        world.pending_level_ups()
    );
    let dead_actors = world
        .actors()
        .iter()
        .filter(|actor| !actor.health().is_alive())
        .count();
    assert_eq!(
        status.kills(),
        u32::try_from(dead_actors).expect("bounded kills")
    );
    assert_eq!(status.kills(), normal.kills);
    assert_eq!(status.gold(), normal.run_gold);
    assert_eq!(status.gold(), 0);
    assert_eq!(status.life().current_half(), world.hero_health().current());
    assert_eq!(status.life().max_half(), world.hero_health().max());
    assert_eq!(status.life().max_shown(), 80);
    assert_eq!(status.mana().current(), normal.mana_current);
    assert_eq!(status.mana().max(), normal.mana_max);
    assert_eq!(status.mana().current(), 35);
    assert_eq!(status.mana().max(), 35);
    assert!(status.mana().is_full_globe_not_consumed());

    // Read-only parts preserve the same immutable step/status pair.
    let (presentation, part_status) = cast_step.into_parts();
    assert_eq!(part_status, authoritative);
    assert_eq!(presentation.tick(), api_tick(2));
    assert_eq!(presentation.snapshot().seq, 4);
}

#[test]
fn movement_only_legacy_presentation_stays_legal_while_bounded_status_fails_before_publication() {
    let mut host = movement_only_host();
    assert_eq!(host.view().mode(), GameModeKind::Normal);
    assert_eq!(
        normal_combat_status(&host.view()),
        Err(NormalStatusError::NoActiveBoundedWorld)
    );

    let before_save = host.export_save().expect("save export");
    let before_tick = host.view().tick();
    let before_rng = host.view().rng_snapshots();
    let before_draws = host.view().gameplay_draws();
    let before_ledger = host.view().command_ledger().clone();
    let before_seen_ids = before_ledger
        .snapshot()
        .expect("canonical ledger snapshot")
        .seen_ids()
        .to_vec();
    let before_next_seq = host.view().next_expected_seq();
    let before_ui_revision = host.view().ui_revision();

    // Bounded status failure is typed, distinct and occurs before any frame is
    // published: no frame, no checkpoint, unchanged controller/Game view.
    let error = publish_normal_presentation_with_combat_status(&mut host)
        .expect_err("movement-only Normal has no active bounded combat world");
    assert_eq!(
        error,
        NormalCombatPresentationError::Status(NormalStatusError::NoActiveBoundedWorld)
    );
    assert!(matches!(
        error,
        NormalCombatPresentationError::Status(NormalStatusError::NoActiveBoundedWorld)
    ));
    assert!(error.to_string().contains("combat status"));
    assert!(std::error::Error::source(&error).is_some());
    assert!(host.latest_frame().is_none());
    assert!(host.publisher().checkpoint().is_none());
    assert_eq!(host.export_save().expect("save export"), before_save);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().command_ledger(), &before_ledger);
    assert_eq!(
        host.view()
            .command_ledger()
            .snapshot()
            .expect("canonical ledger snapshot")
            .seen_ids(),
        before_seen_ids.as_slice()
    );
    assert_eq!(host.view().next_expected_seq(), before_next_seq);
    assert_eq!(host.view().ui_revision(), before_ui_revision);

    // Existing legacy factory remains legal for this same original baseline.
    let legacy = publish_normal_presentation(&mut host).expect("legacy movement-only presentation");
    assert_eq!(legacy.tick(), api_tick(0));
    assert_eq!(legacy.snapshot_seq(), 1);
    assert_eq!(legacy.hero_motion().stage(), MotionStage::Idle);
    assert!(legacy.fixture().is_none());
    assert_eq!(
        legacy.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed
    );
    assert!(legacy.opening_choices().is_none());
    let legacy_frame = legacy.frame().clone();
    let mut cursor = api::FrameCursor::new();
    cursor
        .apply(legacy_frame.clone())
        .expect("legacy sealed frame applies");
    assert_eq!(cursor.snapshot(), Some(legacy.snapshot()));
    assert_eq!(
        cursor.ui().expect("cursor UI").revision,
        before_ui_revision.get()
    );
    assert_eq!(host.export_save().expect("save export"), before_save);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().command_ledger(), &before_ledger);
    let checkpoint_before = host
        .publisher()
        .checkpoint()
        .expect("legacy publication created checkpoint");

    // A second bounded attempt after a successful legacy publication still
    // fails typed without touching the last sealed frame, publisher state,
    // next command or Game view.
    let error = publish_normal_presentation_with_combat_status(&mut host)
        .expect_err("bounded status remains unavailable");
    assert_eq!(
        error,
        NormalCombatPresentationError::Status(NormalStatusError::NoActiveBoundedWorld)
    );
    let latest = host.latest_frame().expect("last sealed frame preserved");
    assert_eq!(latest.header(), legacy_frame.header());
    assert_eq!(latest.frame(), legacy_frame.frame());
    assert_eq!(latest.digest(), legacy_frame.digest());
    assert_eq!(
        host.publisher().checkpoint().expect("checkpoint"),
        checkpoint_before
    );
    assert_eq!(host.export_save().expect("save export"), before_save);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().command_ledger(), &before_ledger);
    assert_eq!(host.view().next_expected_seq(), before_next_seq);
    assert_eq!(host.view().ui_revision(), before_ui_revision);
}

#[test]
fn bounded_companion_captures_same_view_tick_and_is_authority_read_only() {
    let mut host = canonical_host_with_close_fallen();
    let mut cursor = api::FrameCursor::new();

    // Advance to a nontrivial authoritative state with a real known skill and
    // positive cooldown, then also publish one legacy frame at that tick so the
    // presentation stream has prior history before the companion call.
    assert_eq!(step_once(&mut host).tick, sim_tick(1));
    let offered = offered_cards(&host);
    let chosen_index = offered
        .iter()
        .position(|card| card.skill == OpeningSkill::FireBolt)
        .expect("canonical hand offers Fire Bolt");
    admit_pick_actual(
        &mut host,
        31,
        u8::try_from(chosen_index).expect("bounded index"),
    );
    assert_eq!(step_once(&mut host).tick, sim_tick(2));
    let legacy = publish_normal_presentation(&mut host).expect("legacy presentation");
    assert_eq!(legacy.tick(), api_tick(2));
    assert_eq!(legacy.snapshot_seq(), 1);
    cursor
        .apply(legacy.frame().clone())
        .expect("legacy frame applies");
    let last_before = host.latest_frame().expect("legacy frame retained");
    let checkpoint_before = host
        .publisher()
        .checkpoint()
        .expect("legacy checkpoint exists");
    let status_before = normal_combat_status(&host.view()).expect("validated status");
    assert!(status_before.skill().is_learned());
    assert!(
        status_before
            .skill()
            .cooldown()
            .expect("known skill cooldown")
            .remaining_units()
            > 0
    );

    // The companion captures exactly one immutable view at the current tick;
    // explicit before/after assertions prove no later tick or authority change
    // is read, and all presentation facts/status come from that same state.
    let step = publish_companion_read_only(&mut host);
    assert_eq!(step.tick(), api_tick(2));
    assert_eq!(step.presentation().tick(), api_tick(2));
    assert_eq!(step.snapshot_seq(), 2);
    assert_eq!(step.status(), &status_before);
    assert_eq!(step.frame().header().tick, api_tick(2));
    assert_eq!(
        step.frame().header().snapshot,
        api::SnapshotId::new(step.session(), step.generation(), 2)
    );
    step.validate_expected_identity(step.snapshot(), api_tick(2))
        .expect("companion identity matches the sealed frame");
    assert_eq!(
        step.opening_offer(),
        &NormalOpeningOfferFacts::NotDisplayed,
        "post-pick same tick UI is HUD, not the opening offer"
    );
    assert!(step.opening_choices().is_none());
    let fixture = step.fixture().expect("staged fixture remains active");
    assert_eq!(fixture.opening(), NormalFixtureOpening::CanonicalFirstHand);
    assert_eq!(
        host.view()
            .normal_staged_fixture()
            .expect("view fixture")
            .opening,
        fixture.opening()
    );
    assert_eq!(
        step.hero_motion().stage(),
        host.view().normal().expect("normal state").movement.stage()
    );
    // Sealed frame is a real delta/update advancing only presentation
    // sequence at the unchanged authoritative tick.
    assert_eq!(host.latest_frame().expect("latest").snapshot().seq, 2);
    assert_eq!(checkpoint_before.snapshot.seq, 1);
    assert_eq!(last_before.snapshot().seq, 1);
    assert_eq!(last_before.header().tick, step.frame().header().tick);
    cursor
        .apply(step.frame().clone())
        .expect("companion sealed frame applies");
    assert_eq!(cursor.snapshot(), Some(step.snapshot()));
    assert_eq!(
        cursor.ui().expect("cursor UI").revision,
        host.view().ui_revision().get()
    );

    // Companion status and copy getter are read-only and identical.
    assert_eq!(step.status(), &status_before);
    assert_eq!(*step.status(), status_before);
}

#[test]
fn legacy_and_bounded_factories_publish_identical_frame_for_same_seeded_state() {
    // Two fresh identical seeded controllers driven through the same real
    // tick/pick commands. This compares one bounded presentation publication
    // from identical authoritative state, not whole replay equivalence.
    let mut legacy_host = canonical_host_with_close_fallen();
    let mut bounded_host = canonical_host_with_close_fallen();

    assert_eq!(step_once(&mut legacy_host).tick, sim_tick(1));
    assert_eq!(step_once(&mut bounded_host).tick, sim_tick(1));
    let legacy_offered = offered_cards(&legacy_host);
    let bounded_offered = offered_cards(&bounded_host);
    assert_eq!(legacy_offered, bounded_offered);
    assert_eq!(legacy_offered.len(), 3);
    let chosen_index = legacy_offered
        .iter()
        .position(|card| card.skill == OpeningSkill::FireBolt)
        .expect("canonical hand offers Fire Bolt");
    let chosen_index = u8::try_from(chosen_index).expect("bounded card index");
    admit_pick_actual(&mut legacy_host, 55, chosen_index);
    admit_pick_actual(&mut bounded_host, 55, chosen_index);
    assert_eq!(legacy_host.view().tick(), sim_tick(1));
    assert_eq!(bounded_host.view().tick(), legacy_host.view().tick());
    assert_eq!(legacy_host.view().state(), bounded_host.view().state());
    assert_eq!(
        legacy_host.export_save().expect("legacy save"),
        bounded_host.export_save().expect("bounded save"),
        "controllers share the exact same seeded authoritative state before publication"
    );
    assert_eq!(
        legacy_host.view().rng_snapshots(),
        bounded_host.view().rng_snapshots()
    );
    assert_eq!(
        legacy_host.view().command_ledger(),
        bounded_host.view().command_ledger()
    );

    let legacy_step =
        publish_normal_presentation(&mut legacy_host).expect("legacy presentation at tick 1");
    let bounded_step = bounded_host
        .publish_presentation_step_with_combat_status()
        .expect("bounded companion presentation at tick 1");

    // The opt-in status computation adds no frame bytes, metadata, facts or RNG
    // effects: sealed header/body/digest and sidecar facts are exactly equal.
    assert_eq!(legacy_step.tick(), api_tick(1));
    assert_eq!(bounded_step.tick(), legacy_step.tick());
    assert_eq!(bounded_step.snapshot_seq(), legacy_step.snapshot_seq());
    assert_eq!(bounded_step.snapshot(), legacy_step.snapshot());
    assert_eq!(bounded_step.frame().header(), legacy_step.frame().header());
    assert_eq!(bounded_step.frame().body(), legacy_step.frame().body());
    assert_eq!(bounded_step.frame().frame(), legacy_step.frame().frame());
    assert_eq!(bounded_step.frame().digest(), legacy_step.frame().digest());
    let presentation = bounded_step.presentation();
    assert_eq!(presentation.session(), legacy_step.session());
    assert_eq!(presentation.generation(), legacy_step.generation());
    assert_eq!(presentation.snapshot_seq(), legacy_step.snapshot_seq());
    assert_eq!(presentation.tick(), legacy_step.tick());
    assert_eq!(presentation.hero_motion(), legacy_step.hero_motion());
    assert_eq!(presentation.fixture(), legacy_step.fixture());
    assert_eq!(presentation.opening_offer(), legacy_step.opening_offer());
    assert_eq!(
        presentation.validate_expected_identity(legacy_step.snapshot(), legacy_step.tick()),
        Ok(())
    );

    // Same-call companion status equals the validated authoritative status at
    // the publication tick; the selected skill is actually known with positive
    // verified recharge.
    let authoritative = normal_combat_status(&bounded_host.view()).expect("validated status");
    assert_eq!(bounded_step.status(), &authoritative);
    let NormalSkillStatus::Known(known) = bounded_step.status().skill() else {
        panic!("picked opening skill must be known");
    };
    assert_eq!(known.skill(), OpeningSkill::FireBolt);
    assert!(known.cooldown().recharge_units() > 0);
    assert_eq!(known.cooldown().remaining_units(), 0);

    // Both controllers remain in the same authoritative state, including
    // command-id key set and next command sequence after presentation.
    assert_eq!(
        legacy_host.export_save().expect("legacy save"),
        bounded_host.export_save().expect("bounded save")
    );
    assert_eq!(legacy_host.view().tick(), bounded_host.view().tick());
    assert_eq!(
        legacy_host.view().rng_snapshots(),
        bounded_host.view().rng_snapshots()
    );
    assert_eq!(
        legacy_host.view().command_ledger(),
        bounded_host.view().command_ledger()
    );
    assert_eq!(
        legacy_host.view().next_expected_seq(),
        bounded_host.view().next_expected_seq()
    );
    assert_eq!(
        legacy_host.view().ui_revision(),
        bounded_host.view().ui_revision()
    );

    let mut legacy_cursor = api::FrameCursor::new();
    let mut bounded_cursor = api::FrameCursor::new();
    legacy_cursor
        .apply(legacy_step.frame().clone())
        .expect("legacy frame applies");
    bounded_cursor
        .apply(bounded_step.frame().clone())
        .expect("bounded frame applies");
    assert_eq!(legacy_cursor.snapshot(), bounded_cursor.snapshot());
    assert_eq!(legacy_cursor.ui(), bounded_cursor.ui());
    assert_eq!(
        legacy_cursor.entities().collect::<Vec<_>>(),
        bounded_cursor.entities().collect::<Vec<_>>()
    );
}
