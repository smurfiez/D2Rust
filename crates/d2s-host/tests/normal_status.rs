//! Contract tests for the bounded read-only Normal opening combat status API.
//!
//! Every controller is constructed from the compiled-in verified Normal
//! runtime bundle and driven only through real authoritative public
//! `d2s_sim::Game` APIs. No test mutates canonical content, fabricates a
//! cooldown or world state, injects a synthetic game into Normal status,
//! steps a private pipeline or relies on Bevy/assets/time.

use std::sync::OnceLock;

use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_host::{
    NORMAL_MANA_GLOBE_INFO_LABEL, NORMAL_STATUS_TIME_UNITS_PER_SECOND, NormalCombatStatus,
    NormalController, NormalManaGlobeMeaning, NormalManaStatus, NormalSkillStatus,
    NormalStatusError, normal_combat_status,
};
use d2s_sim as sim;
use d2s_sim::game::{
    Game, GameInit, GameModeKind, LevelUpOffer, NormalGameInit, NormalStagedFixture, PlayState,
};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::normal_world::StagedSpawnRequest;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition, normal_life_shown};
use d2s_sim::skill_casts::SkillKind;
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, CommandEnvelope, CommandId, SessionId, SimEvent, StepReport,
    TickOutcome,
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

fn spawn(id: u32, kind: MonsterKind, x: i32, y: i32, facing: WorldFacing) -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(id),
        kind,
        WorldPosition::from_units(x, y).expect("bounded staged point"),
        facing,
    )
}

fn staged_game(seed: u32, fixture: NormalStagedFixture) -> Game {
    let content = content();
    Game::new_normal_staged(
        NormalGameInit::fresh_start(seed, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests")
}

fn step(game: &mut Game) -> StepReport {
    match game.step_tick().expect("tick execution") {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no_advance) => {
            panic!("expected Stepped, got {no_advance:?}")
        }
    }
}

fn offered_index(game: &Game, skill: OpeningSkill) -> u8 {
    match game.view().state() {
        PlayState::LevelUp(level) => {
            assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
            let index = level
                .cards
                .iter()
                .position(|card| card.skill == skill)
                .unwrap_or_else(|| panic!("opening hand must offer {skill:?}"));
            u8::try_from(index).expect("bounded card index")
        }
        other => panic!("expected OpeningFirstPick level-up state, got {other:?}"),
    }
}

fn admit_pick(game: &mut Game, id: u64, index: u8) -> BetweenTickOutcome {
    let next_tick = game.view().next_tick().expect("next tick");
    let seq = game.view().next_expected_seq().expect("next sequence");
    let expected_ui_revision = Some(game.view().ui_revision().get());
    let envelope = CommandEnvelope::new(
        CommandId::new(id).expect("safe command id"),
        game.view().session_id(),
        game.view().generation_id(),
        next_tick,
        seq,
        expected_ui_revision,
        ClientCommand::PickCard { index },
    )
    .expect("valid pick envelope");
    game.apply_commands(vec![envelope])
        .expect("pick command admitted");
    game.apply_between_tick_commands()
        .expect("between-tick pick applied")
}

fn status(game: &Game) -> NormalCombatStatus {
    normal_combat_status(&game.view()).expect("bounded Normal combat status")
}

fn assert_status_read_only(game: &Game, expected: NormalCombatStatus) {
    let save_before = game.export_save().expect("save export");
    let rng_before = game.view().rng_snapshots();
    let draws_before = game.view().gameplay_draws();
    let tick_before = game.view().tick();
    let revision_before = game.view().ui_revision();
    for _ in 0..3 {
        assert_eq!(status(game), expected);
        assert_eq!(
            NormalCombatStatus::from_view(&game.view()).expect("from_view status"),
            expected
        );
    }
    assert_eq!(game.export_save().expect("save export"), save_before);
    assert_eq!(game.view().rng_snapshots(), rng_before);
    assert_eq!(game.view().gameplay_draws(), draws_before);
    assert_eq!(game.view().tick(), tick_before);
    assert_eq!(game.view().ui_revision(), revision_before);
}

fn assert_cooldown_matches_world(game: &Game, status: &NormalCombatStatus) {
    let NormalSkillStatus::Known(known) = status.skill() else {
        panic!("expected known opening skill");
    };
    let kind = match known.skill() {
        OpeningSkill::FireBolt => SkillKind::FireBolt,
        OpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
        OpeningSkill::IceBolt => SkillKind::IceBolt,
    };
    let view = game.view();
    let world = view.normal_world().expect("active bounded world");
    let cooldown = known.cooldown();
    let raw = world.skills().cooldown(kind).remaining_units();
    assert_eq!(cooldown.remaining_units(), raw);
    assert_eq!(cooldown.ready(), raw <= 0);
    assert_eq!(
        cooldown.recharge_units(),
        world.rules().skill(kind).recharge_units()
    );
    let expected_ticks = if raw <= 0 {
        0
    } else {
        u64::try_from(raw)
            .expect("positive raw units")
            .div_ceil(1000)
    };
    assert_eq!(cooldown.remaining_ticks_ceiling(), expected_ticks);
    assert_eq!(cooldown.time_units_per_second(), 30_000);
    assert_eq!(NORMAL_STATUS_TIME_UNITS_PER_SECOND, 30_000);
    assert!(world.skills().is_known(kind));
    for other in SkillKind::ALL {
        if other != kind {
            assert!(!world.skills().is_known(other));
            assert_eq!(world.skills().cooldown(other).remaining_units(), 0);
        }
    }
    // No source mana spend or uncosted D2 skill bar is introduced: only the
    // authoritative display numbers and the full-globe meaning are exposed.
    assert_eq!(status.mana().current(), 35);
    assert_eq!(status.mana().max(), 35);
    assert_eq!(
        status.mana_globe_meaning(),
        NormalManaGlobeMeaning::FullManaGlobeNotConsumed
    );
    assert_eq!(
        status.mana().globe_meaning(),
        NormalManaGlobeMeaning::FullManaGlobeNotConsumed
    );
    assert_eq!(status.mana_info_label(), NORMAL_MANA_GLOBE_INFO_LABEL);
    assert!(status.mana().is_full_globe_not_consumed());
    assert_eq!(
        status.mana().is_full_globe_not_consumed(),
        status.mana().current() == status.mana().max()
    );
    assert_eq!(view.normal().expect("normal state").mana_current, 35);
    assert_eq!(view.normal().expect("normal state").mana_max, 35);
    assert_eq!(
        view.normal()
            .expect("normal state")
            .profile
            .regular_cast_mana_cost,
        0
    );
}

#[test]
fn public_mana_status_boundary_exposes_only_validated_full_globe_and_short_label() {
    let mut game = staged_game(SEED, NormalStagedFixture::canonical_first_hand(Vec::new()));
    assert_eq!(status(&game).mana().current(), 35);
    assert_eq!(status(&game).mana().max(), 35);

    // Tick 1 offers cards, pick Fire Bolt and cast once; the displayed full
    // globe remains the same validated authority value throughout.
    step(&mut game);
    let index = offered_index(&game, OpeningSkill::FireBolt);
    admit_pick(&mut game, 41, index);
    step(&mut game);

    let current = status(&game);
    let mana: NormalManaStatus = current.mana();
    assert_eq!(mana.current(), 35);
    assert_eq!(mana.max(), 35);
    assert_eq!(mana.current(), mana.max());
    assert!(mana.is_full_globe_not_consumed());
    assert_eq!(
        mana.is_full_globe_not_consumed(),
        mana.current() == mana.max()
    );
    assert_eq!(
        mana.globe_meaning(),
        NormalManaGlobeMeaning::FullManaGlobeNotConsumed
    );
    assert_eq!(current.mana_globe_meaning(), mana.globe_meaning());
    assert_eq!(current.mana_info_label(), mana.info_label());

    // The info label is a bounded short ASCII byte string, not an MP-bar
    // numeric/percentage format.
    let label = mana.info_label();
    assert_eq!(label, NORMAL_MANA_GLOBE_INFO_LABEL);
    assert_eq!(label, "Full mana; no automatic spend");
    assert!(label.len() <= 31);
    assert_eq!(label.len(), 29);
    assert!(label.is_ascii());
    assert_eq!(label.chars().count(), label.len());
    assert_eq!(
        std::str::from_utf8(label.as_bytes()).expect("label is UTF-8"),
        label
    );
    assert!(!label.chars().any(char::is_control));
    assert_eq!(label.trim(), label);
    assert!(!label.contains('%'));
    assert!(!label.contains('/'));
    assert!(!label.contains("MP"));

    // Read-only queries still preserve the exact authoritative status,
    // including the same validated mana value.
    assert_status_read_only(&game, current);
}

#[test]
fn initial_unlearned_status_is_bounded_read_only_and_consistent_across_views() {
    let fixture = NormalStagedFixture::canonical_first_hand(vec![spawn(
        1,
        MonsterKind::Fallen1,
        0,
        1000,
        WorldFacing::WEST,
    )]);
    let mut game = staged_game(SEED, fixture);

    let save_before = game.export_save().expect("save export");
    let rng_before = game.view().rng_snapshots();
    let draws_before = game.view().gameplay_draws();
    let revision_before = game.view().ui_revision();

    let initial = status(&game);
    assert_eq!(
        initial.skill(),
        &NormalSkillStatus::NotLearned,
        "no opening card picked yet: no selected skill may be inferred"
    );
    assert_eq!(initial.skill().known_skill(), None);
    assert_eq!(initial.skill().cooldown(), None);
    assert!(!initial.skill().is_learned());

    assert_eq!(initial.life().current_half(), 160);
    assert_eq!(initial.life().max_half(), 160);
    assert_eq!(initial.life().current_shown(), 80);
    assert_eq!(initial.life().max_shown(), 80);
    assert!(initial.life().is_alive());
    assert_eq!(initial.kills(), 0);
    assert_eq!(initial.gold(), 0);
    assert_eq!(initial.progress().level(), 1);
    assert_eq!(initial.progress().total_xp(), 0);
    assert_eq!(initial.progress().xp_into_level(), 0);
    assert_eq!(initial.progress().pending_level_ups(), 0);
    assert_eq!(initial.mana().current(), 35);
    assert_eq!(initial.mana().max(), 35);
    assert!(initial.mana().is_full_globe_not_consumed());
    assert_eq!(
        initial.mana_globe_meaning(),
        NormalManaGlobeMeaning::FullManaGlobeNotConsumed
    );
    assert_eq!(initial.mana_info_label(), NORMAL_MANA_GLOBE_INFO_LABEL);
    assert_eq!(initial.mana().info_label(), NORMAL_MANA_GLOBE_INFO_LABEL);
    assert!(!initial.mana().info_label().contains("35"));
    assert!(!initial.mana().info_label().contains("MP"));

    assert_status_read_only(&game, initial);
    assert_eq!(game.export_save().expect("save export"), save_before);
    assert_eq!(game.view().rng_snapshots(), rng_before);
    assert_eq!(game.view().gameplay_draws(), draws_before);
    assert_eq!(game.view().ui_revision(), revision_before);

    // The controller host view consumes the same read-only status without
    // constructing or mutating presentation state.
    let host = NormalController::from_game(game.clone()).expect("fresh host");
    assert_eq!(status(&game), initial);
    assert_eq!(
        normal_combat_status(&host.view()).expect("host view status"),
        initial
    );
    assert_eq!(host.export_save().expect("host save"), save_before);
    assert_eq!(host.view().rng_snapshots(), rng_before);

    // Tick 1 opens the authoritative three-card hand. Status still reports
    // explicit NotLearned before any typed pick; querying mutates nothing.
    step(&mut game);
    let view = game.view();
    let PlayState::LevelUp(level) = view.state() else {
        panic!("tick 1 must open the canonical first hand");
    };
    assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
    assert_eq!(
        level
            .cards
            .iter()
            .map(|card| card.skill)
            .collect::<Vec<_>>(),
        vec![
            OpeningSkill::FireBolt,
            OpeningSkill::ChargedBolt,
            OpeningSkill::IceBolt
        ]
    );
    let offer_status = status(&game);
    assert_eq!(offer_status.skill(), &NormalSkillStatus::NotLearned);
    assert_eq!(offer_status.life(), initial.life());
    assert_eq!(offer_status.mana(), initial.mana());
    assert_eq!(offer_status.kills(), 0);
    assert_eq!(offer_status.progress().total_xp(), 0);
    assert_status_read_only(&game, offer_status);
}

#[test]
fn each_actual_opening_skill_pick_and_auto_cast_reports_exact_real_cooldown() {
    let fixture = || {
        NormalStagedFixture::canonical_first_hand(vec![spawn(
            1,
            MonsterKind::Fallen1,
            0,
            30,
            WorldFacing::WEST,
        )])
    };
    let cases = [
        (OpeningSkill::FireBolt, 25_500_i64, 24_500_i64),
        (OpeningSkill::ChargedBolt, 40_800_i64, 39_800_i64),
        (OpeningSkill::IceBolt, 36_000_i64, 35_000_i64),
    ];
    assert_ne!(cases[0].1, cases[1].1);
    assert_ne!(cases[1].1, cases[2].1);
    assert_ne!(cases[0].1, cases[2].1);

    for (index, (skill, recharge, expected_after_cast)) in cases.iter().enumerate() {
        let mut game = staged_game(SEED, fixture());
        assert_eq!(status(&game).skill(), &NormalSkillStatus::NotLearned);

        // Tick 1 opens the real hand; pick the actual offered card for this
        // closed opening skill (no hardcoded index assumption).
        step(&mut game);
        let card_index = offered_index(&game, *skill);
        let before_pick = status(&game);
        assert_eq!(before_pick.skill(), &NormalSkillStatus::NotLearned);
        let between = admit_pick(&mut game, 100 + index as u64, card_index);
        assert_eq!(between.state, PlayState::Playing);

        let after_pick = status(&game);
        let NormalSkillStatus::Known(known) = after_pick.skill() else {
            panic!("expected known skill after pick");
        };
        assert_eq!(known.skill(), *skill);
        assert_eq!(known.display_name(), skill.name());
        let cooldown = known.cooldown();
        assert_eq!(cooldown.remaining_units(), 0);
        assert_eq!(cooldown.recharge_units(), *recharge);
        assert!(cooldown.ready());
        assert_eq!(cooldown.remaining_ticks_ceiling(), 0);
        assert_cooldown_matches_world(&game, &after_pick);
        assert_eq!(after_pick.life(), before_pick.life());
        assert_eq!(after_pick.mana(), before_pick.mana());
        assert_eq!(after_pick.kills(), 0);
        assert_eq!(after_pick.progress(), before_pick.progress());
        assert_eq!(
            game.view()
                .normal_world()
                .expect("world")
                .projectiles()
                .projectiles()
                .len(),
            0,
            "card selection itself is not a cast"
        );
        assert_status_read_only(&game, after_pick);

        // One authoritative world tick auto-casts the known ready skill and
        // resets its cooldown through the real skills phase. Status mirrors
        // that exact raw remainder without simulating or decrementing again.
        let report = step(&mut game);
        let cast_skills: Vec<SkillKind> = report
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
        let expected_kind = match *skill {
            OpeningSkill::FireBolt => SkillKind::FireBolt,
            OpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
            OpeningSkill::IceBolt => SkillKind::IceBolt,
        };
        assert_eq!(
            cast_skills,
            vec![expected_kind],
            "the automatic cast actually ran through the authoritative skills phase"
        );
        let after_cast = status(&game);
        let NormalSkillStatus::Known(known) = after_cast.skill() else {
            panic!("expected known skill after auto-cast");
        };
        assert_eq!(known.skill(), *skill);
        let cooldown = known.cooldown();
        assert_eq!(cooldown.remaining_units(), *expected_after_cast);
        assert_eq!(
            *expected_after_cast,
            *recharge - sim::TIME_UNITS_PER_TICK,
            "first successful cast carries one tick of overshoot"
        );
        assert_eq!(cooldown.recharge_units(), *recharge);
        assert!(!cooldown.ready());
        assert_eq!(
            cooldown.remaining_ticks_ceiling(),
            u64::try_from(*expected_after_cast).unwrap().div_ceil(1000)
        );
        assert_cooldown_matches_world(&game, &after_cast);
        assert_eq!(after_cast.life(), after_pick.life());
        assert_eq!(after_cast.mana(), after_pick.mana());
        assert_status_read_only(&game, after_cast);
    }
}

#[test]
fn pause_preserves_status_and_resume_does_not_advance_cooldown() {
    let fixture = NormalStagedFixture::pinned_opening(
        OpeningSkill::IceBolt,
        vec![spawn(1, MonsterKind::Fallen1, 0, 30, WorldFacing::WEST)],
    );
    let mut game = staged_game(SEED, fixture);
    // Tick 1 auto-casts the pinned known Ice Bolt once.
    step(&mut game);
    let cast_status = status(&game);
    let NormalSkillStatus::Known(known) = cast_status.skill() else {
        panic!("pinned opening skill must be known");
    };
    assert_eq!(known.skill(), OpeningSkill::IceBolt);
    assert_eq!(known.cooldown().remaining_units(), 35_000);
    assert_cooldown_matches_world(&game, &cast_status);

    let transition = game.pause().expect("pause transition");
    assert_eq!(transition.state, PlayState::Paused);
    assert_eq!(
        status(&game),
        cast_status,
        "pause must not decrement, reset or hide status"
    );
    assert_status_read_only(&game, cast_status);

    game.resume().expect("resume transition");
    assert_eq!(
        status(&game),
        cast_status,
        "resume itself must not decrement or cast"
    );
    assert_status_read_only(&game, cast_status);

    // Only a real authoritative world tick decrements the remaining units.
    step(&mut game);
    let after_tick = status(&game);
    let NormalSkillStatus::Known(known) = after_tick.skill() else {
        panic!("known skill remains");
    };
    assert_eq!(known.cooldown().remaining_units(), 34_000);
    assert!(!known.cooldown().ready());
    assert_cooldown_matches_world(&game, &after_tick);
    assert_eq!(after_tick.mana(), cast_status.mana());
    assert_status_read_only(&game, after_tick);
}

#[test]
fn no_target_miss_keeps_raw_negative_ready_cooldown_read_only() {
    let mut game = staged_game(SEED, NormalStagedFixture::canonical_first_hand(Vec::new()));

    // Tick 1 rolls/offers the canonical hand with no actors at all.
    step(&mut game);
    let index = offered_index(&game, OpeningSkill::FireBolt);
    admit_pick(&mut game, 7, index);
    let picked = status(&game);
    let NormalSkillStatus::Known(known) = picked.skill() else {
        panic!("expected known Fire Bolt");
    };
    assert_eq!(known.cooldown().remaining_units(), 0);
    assert!(known.cooldown().ready());
    assert_eq!(known.cooldown().remaining_ticks_ceiling(), 0);
    assert_cooldown_matches_world(&game, &picked);

    // No target means the ready skill misses: the authoritative cooldown
    // decrements below zero and stays there (never reset to recharge, never
    // clamped to zero, never treated as infinite). Status reads it unchanged.
    let draws_before_miss = game.view().gameplay_draws();
    step(&mut game);
    let missed_once = status(&game);
    let NormalSkillStatus::Known(known) = missed_once.skill() else {
        panic!("known skill remains");
    };
    assert_eq!(known.cooldown().remaining_units(), -1_000);
    assert!(known.cooldown().ready());
    assert_eq!(known.cooldown().remaining_ticks_ceiling(), 0);
    assert_cooldown_matches_world(&game, &missed_once);
    assert_eq!(
        game.view().gameplay_draws(),
        draws_before_miss,
        "a miss consumes no RNG"
    );
    assert_eq!(missed_once.kills(), 0);
    assert_eq!(missed_once.progress().total_xp(), 0);
    assert_status_read_only(&game, missed_once);

    step(&mut game);
    let missed_twice = status(&game);
    let NormalSkillStatus::Known(known) = missed_twice.skill() else {
        panic!("known skill remains");
    };
    assert_eq!(known.cooldown().remaining_units(), -2_000);
    assert!(known.cooldown().ready());
    assert_cooldown_matches_world(&game, &missed_twice);
    assert_eq!(game.view().gameplay_draws(), draws_before_miss);
    assert_status_read_only(&game, missed_twice);
}

#[test]
fn kill_xp_and_progress_status_matches_authoritative_world_and_awards_nothing() {
    let fixture = NormalStagedFixture::canonical_first_hand(vec![spawn(
        1,
        MonsterKind::Fallen1,
        0,
        30,
        WorldFacing::WEST,
    )]);
    let mut game = staged_game(SEED, fixture);
    step(&mut game);
    let index = offered_index(&game, OpeningSkill::FireBolt);
    admit_pick(&mut game, 9, index);

    let mut seen_kill = None;
    for _ in 0..10 {
        step(&mut game);
        let current = status(&game);
        let view = game.view();
        let world = view.normal_world().expect("active bounded world");
        let dead_actors = world
            .actors()
            .iter()
            .filter(|actor| !actor.health().is_alive())
            .count() as u32;
        assert_eq!(current.kills(), dead_actors);
        assert_eq!(current.kills(), view.normal().expect("normal").kills);
        assert_eq!(current.progress().level(), world.level());
        assert_eq!(current.progress().total_xp(), world.total_xp());
        assert_eq!(current.progress().xp_into_level(), world.xp_into_level());
        assert_eq!(
            current.progress().pending_level_ups(),
            world.pending_level_ups()
        );
        assert_eq!(current.gold(), 0);
        assert_eq!(view.normal().expect("normal").run_gold, 0);
        assert_cooldown_matches_world(&game, &current);
        if current.kills() == 1 && current.progress().total_xp() > 0 {
            seen_kill = Some(current);
            break;
        }
    }
    let after_kill = seen_kill.expect("close Fallen is killed and its gem collected");
    assert_eq!(after_kill.kills(), 1);
    assert_eq!(after_kill.progress().level(), 1);
    assert_eq!(after_kill.progress().total_xp(), 1);
    assert_eq!(after_kill.progress().xp_into_level(), 1);
    assert_eq!(after_kill.progress().pending_level_ups(), 0);
    assert_eq!(game.view().state(), &PlayState::Playing);
    assert_eq!(
        after_kill.life().current_half(),
        160,
        "the far-enough Fallen never reached contact in this bounded scenario"
    );
    assert_status_read_only(&game, after_kill);
}

#[test]
fn life_status_tracks_authoritative_half_damage_with_exact_display_rounding() {
    let fixture = NormalStagedFixture::pinned_opening(
        OpeningSkill::IceBolt,
        vec![
            spawn(1, MonsterKind::Zombie1, 0, 20, WorldFacing::NORTH),
            spawn(2, MonsterKind::Zombie1, 20, 0, WorldFacing::WEST),
        ],
    );
    let mut game = staged_game(SEED, fixture);

    let mut damaged = None;
    for _ in 0..80 {
        step(&mut game);
        let current = status(&game);
        let health = game
            .view()
            .normal_world()
            .expect("active bounded world")
            .hero_health();
        assert_eq!(current.life().current_half(), health.current());
        assert_eq!(current.life().max_half(), health.max());
        assert_eq!(
            current.life().shown(),
            normal_life_shown(health.current(), health.max())
        );
        let expected_current =
            u32::try_from(u64::from(health.current()).div_ceil(2)).expect("bounded half life");
        assert_eq!(
            current.life().current_shown(),
            expected_current.min(current.life().max_shown())
        );
        assert_eq!(current.life().max_shown(), health.max() / 2);
        assert_eq!(current.life().is_alive(), health.current() > 0);
        assert_cooldown_matches_world(&game, &current);
        if health.current() < health.max() {
            damaged = Some((current, health));
            break;
        }
    }
    let (after_damage, health) =
        damaged.expect("contact Zombie deals real half damage within the bounded window");
    assert!(health.current() < 160);
    assert!(after_damage.life().is_alive());
    assert_eq!(after_damage.life().current_half(), health.current());
    assert_eq!(after_damage.life().max_half(), health.max());
    assert_eq!(
        after_damage.life().current_shown(),
        health.current().div_ceil(2)
    );
    assert_eq!(after_damage.life().max_shown(), 80);
    assert!(
        after_damage.life().current_shown() * 2 >= health.current(),
        "displayed life uses ceil(current_half / 2), never a whole-health floor"
    );
    assert_eq!(after_damage.kills(), 0);
    assert_eq!(after_damage.mana().current(), 35);
    assert_eq!(after_damage.mana().max(), 35);
    assert!(after_damage.mana().is_full_globe_not_consumed());
    assert_status_read_only(&game, after_damage);
}

#[test]
fn wrong_mode_and_missing_combat_world_fail_typed_without_state_change() {
    let synthetic = Game::new(GameInit::synthetic(SEED, session_id())).expect("synthetic game");
    let synthetic_save = synthetic.export_save().expect("synthetic save");
    let synthetic_rng = synthetic.view().rng_snapshots();
    let error = normal_combat_status(&synthetic.view()).expect_err("synthetic is unsupported");
    assert_eq!(
        error,
        NormalStatusError::WrongMode {
            found: GameModeKind::Synthetic
        }
    );
    assert_eq!(
        synthetic.export_save().expect("synthetic save"),
        synthetic_save
    );
    assert_eq!(synthetic.view().rng_snapshots(), synthetic_rng);

    let content = content();
    let movement_only = Game::new_normal(
        NormalGameInit::fresh_start(SEED, session_id()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("verified movement-only Normal game");
    let movement_save = movement_only.export_save().expect("normal save");
    let movement_rng = movement_only.view().rng_snapshots();
    let error = normal_combat_status(&movement_only.view()).expect_err("no active bounded world");
    assert_eq!(error, NormalStatusError::NoActiveBoundedWorld);
    assert_eq!(
        movement_only.export_save().expect("normal save"),
        movement_save
    );
    assert_eq!(movement_only.view().rng_snapshots(), movement_rng);
}
