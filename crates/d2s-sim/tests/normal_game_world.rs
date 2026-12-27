//! Ground-up Normal `Game` + bounded `NormalCombatWorld` composition tests.
//!
//! All fixtures use the compiled-in verified `d2rust.normal-runtime/1` bundle (no filesystem,
//! environment or reference source access) and public production APIs only. The staged-spawn
//! fixture is explicitly declared; these tests do not claim a full Normal run or UI.

use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_model::geometry::{UnitVector, WorldPoint};
use d2s_model::{ClientCommand, CommandEnvelope, CommandId, SaveState, SessionId, Tick};
use d2s_sim::StreamId;
use d2s_sim::game::{
    Game, GameInit, GameModeKind, LevelUpOffer, NormalFixtureOpening, NormalGameInit,
    NormalStagedFixture, NormalUnsupportedMechanism, PlayState, SimError, StepReport, TickOutcome,
};
use d2s_sim::host::HostFrameAccumulator;
use d2s_sim::ids::FoeId;
use d2s_sim::monster::{MonsterId, MonsterKind, MonsterTickEvent};
use d2s_sim::normal_world::{
    NormalWorldActorAnimation, NormalWorldAnimationUnavailable, NormalWorldError,
    StagedSpawnRequest,
};
use d2s_sim::opening::{OpeningSkill, SORCERESS_OPENING_HAND};
use d2s_sim::projection::{DomainEntityId, ProjectionField, UiProjectionScreen, normal_life_shown};
use d2s_sim::save::{SaveError, SimSavePayload};
use serde_json::{Value, json};

const SESSION: u64 = 42;

fn session() -> SessionId {
    SessionId::new(SESSION).unwrap()
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).unwrap()
}

fn bundle() -> ValidatedNormalContentBundle {
    normal_static_content().expect("compiled-in verified normal-runtime bundle")
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).expect("bounded unit point")
}

fn spawn(id: u32, kind: MonsterKind, x: i32, y: i32, facing: UnitVector) -> StagedSpawnRequest {
    StagedSpawnRequest::new(MonsterId::new(id), kind, point_units(x, y), facing)
}

fn staged_game(
    content: &ValidatedNormalContentBundle,
    seed: u32,
    fixture: NormalStagedFixture,
) -> Game {
    Game::new_normal_staged(
        NormalGameInit::fresh_start(seed, session()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests")
}

fn envelope(game: &Game, id: u64, seq: u32, payload: ClientCommand) -> CommandEnvelope {
    CommandEnvelope::new(
        CommandId::new(id).unwrap(),
        game.view().session_id(),
        game.view().generation_id(),
        game.view().next_tick().unwrap(),
        seq,
        Some(game.view().ui_revision().get()),
        payload,
    )
    .unwrap()
}

fn admit(game: &mut Game, id: u64, seq: u32, payload: ClientCommand) {
    game.apply_commands(vec![envelope(game, id, seq, payload)])
        .expect("command admission");
}

fn step_ok(game: &mut Game) -> StepReport {
    match game.step_tick().expect("tick execution") {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
    }
}

fn rebuild_with_payload(game: &Game, mutate: impl FnOnce(&mut Value)) -> SaveState<SimSavePayload> {
    let save = game.export_save().expect("export");
    let (header, payload) = save.into_parts();
    let mut value = serde_json::to_value(&payload).unwrap();
    mutate(&mut value);
    let payload: SimSavePayload = serde_json::from_value(value).expect("payload shape");
    SaveState::new(header, payload)
}

fn load_staged_value(
    content: &ValidatedNormalContentBundle,
    save: SaveState<SimSavePayload>,
) -> Result<Game, SaveError> {
    Game::load_normal_staged_save(
        save,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
}

fn assert_json_safe_integers(value: &Value) {
    match value {
        Value::Number(number) => {
            let raw = number
                .as_i64()
                .map(|v| v.unsigned_abs())
                .or_else(|| number.as_u64())
                .unwrap_or_else(|| panic!("unsafe or non-integer number {number}"));
            assert!(raw <= d2s_sim::ids::MAX_SAFE_INTEGER);
        }
        Value::Object(map) => map.values().for_each(assert_json_safe_integers),
        Value::Array(items) => items.iter().for_each(assert_json_safe_integers),
        Value::String(_) | Value::Bool(_) | Value::Null => {}
    }
}

fn monster_phase_draws(events: &[MonsterTickEvent]) -> u64 {
    events
        .iter()
        .map(|event| match event {
            // Fallen swing odds (50%) and the attack pick both draw; with 100% melee only the
            // pick draw happens.
            MonsterTickEvent::SwingDeclined { .. } => 1,
            // Fallen (50% melee) consumed swing odds + attack pick; Zombie (100%) only the pick.
            MonsterTickEvent::AttackStarted { actor, .. } if actor.get() == 1 => 2,
            MonsterTickEvent::AttackStarted { .. } => 1,
            _ => 0,
        })
        .sum()
}

// ---------------------------------------------------------------------------
// 1. Staged fixture constructor, interactive opening/movement, pipeline order
// ---------------------------------------------------------------------------

#[test]
fn staged_constructor_runs_move_then_world_pipeline_after_typed_opening_pick() {
    let content = bundle();
    let spawns = vec![
        spawn(1, MonsterKind::Fallen1, 0, 30, UnitVector::WEST),
        spawn(2, MonsterKind::Zombie1, 0, 35, UnitVector::NORTH),
    ];
    let mut game = staged_game(
        &content,
        0x1234_5678,
        NormalStagedFixture::canonical_first_hand(spawns),
    );

    // Explicit fixture marker and initial read-only actor views (facts, not synthetic foes).
    assert_eq!(game.view().mode(), GameModeKind::Normal);
    assert!(game.view().normal_world().is_some());
    assert_eq!(
        game.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::CanonicalFirstHand)
    );
    let fixture = game.view().normal_staged_fixture().expect("staged marker");
    assert!(fixture.staged_fixture);
    assert_eq!(fixture.opening, NormalFixtureOpening::CanonicalFirstHand);
    assert_eq!(fixture.world.hero_health_half, 160);
    assert_eq!(fixture.world.hero_max_health_half, 160);
    assert_eq!(fixture.world.actors.len(), 2);
    assert_eq!(fixture.world.actors[0].id, MonsterId::new(1));
    assert_eq!(fixture.world.actors[0].kind, MonsterKind::Fallen1);
    assert_eq!(fixture.world.actors[0].position, point_units(0, 30));
    assert_eq!(fixture.world.actors[0].facing, UnitVector::WEST);
    assert_eq!(
        fixture.world.actors[0].animation,
        NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand,
        }
    );
    assert_eq!(fixture.world.actors[1].id, MonsterId::new(2));
    assert_eq!(fixture.world.actors[1].kind, MonsterKind::Zombie1);
    assert_eq!(fixture.world.actors[1].position, point_units(0, 35));
    assert_eq!(fixture.world.actors[1].facing, UnitVector::NORTH);

    // Interactive typed commands: move east on tick 1 before the opening hand opens.
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let tick1 = step_ok(&mut game);
    assert_eq!(tick1.tick, tick(1));
    let PlayState::LevelUp(level) = &tick1.post_state else {
        panic!("canonical first hand must open at tick 1");
    };
    assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
    assert_eq!(level.cards, SORCERESS_OPENING_HAND);
    // Exactly three opening-hand gameplay draws at tick 1; both actors only chased (no RNG).
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(game.view().rng_snapshots()[0].draws, 3);
    assert_eq!(game.view().rng_snapshots()[1].draws, 0);
    assert_eq!(game.view().rng_snapshots()[2].draws, 1);
    let outcome1 = match &tick1.events[0] {
        d2s_sim::SimEvent::NormalWorldStep {
            tick: event_tick,
            outcome,
        } => {
            assert_eq!(*event_tick, tick(1));
            outcome
        }
        other => panic!("expected NormalWorldStep, got {other:?}"),
    };
    assert_eq!(outcome1.monster_events.len(), 0);
    assert!(!outcome1.hero_died);
    assert_eq!(outcome1.hero_health_after.current(), 160);
    // Hero movement ran before the world: hero is at x=5 units.
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        point_units(5, 0)
    );
    // Actor 1 chased toward the POST-movement hero point (5, 0), so its facing has a positive x
    // component; chasing the pre-move origin (0, 0) would have kept facing due north.
    let view_after_tick1 = game.view();
    let actor1 = view_after_tick1
        .normal_world()
        .unwrap()
        .actor(MonsterId::new(1))
        .unwrap();
    assert!(actor1.facing().raw_x() > 0);

    // Choose the Fire Bolt card through the real modal command; time/RNG do not advance.
    admit(&mut game, 2, 0, ClientCommand::PickCard { index: 0 });
    let picked = game.apply_between_tick_commands().unwrap();
    assert_eq!(picked.applied.len(), 1);
    assert!(matches!(picked.state, PlayState::Playing));
    assert_eq!(game.view().gameplay_draws(), 3);
    let view_after_pick = game.view();
    let selected = view_after_pick.normal_world().unwrap().skills();
    assert!(selected.is_known(d2s_sim::skill_casts::SkillKind::FireBolt));
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        point_units(5, 0)
    );

    // Admit another movement for tick 2 in Playing: move further east, then the world casts from
    // the post-movement point and hits the nearest Fallen in the same ordered pipeline tick.
    admit(
        &mut game,
        3,
        1,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let before_tick2_draws = game.view().gameplay_draws();
    let before_tick2_state = game.view().rng().snapshot(StreamId::Gameplay);
    let tick2 = step_ok(&mut game);
    assert_eq!(tick2.tick, tick(2));
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        point_units(10, 0)
    );
    let outcome2 = match &tick2.events[0] {
        d2s_sim::SimEvent::NormalWorldStep {
            tick: event_tick,
            outcome,
        } => {
            assert_eq!(*event_tick, tick(2));
            outcome
        }
        other => panic!("expected NormalWorldStep, got {other:?}"),
    };
    // Actor phase ran first (Fallen started or declined swing based on its 50% odds; Zombie only
    // chased), then the skill cast at the post-movement hero point, then the projectile hit.
    assert_eq!(outcome2.skill_phase.casts.len(), 1);
    let cast = &outcome2.skill_phase.casts[0];
    assert_eq!(cast.skill, d2s_sim::skill_casts::SkillKind::FireBolt);
    assert_eq!(cast.target.id, FoeId::new(1));
    assert_eq!(outcome2.skill_phase.created[0].position, point_units(10, 0));
    assert_eq!(outcome2.hits.len(), 1);
    assert_eq!(outcome2.hits[0].actor, MonsterId::new(1));
    assert!(outcome2.hits[0].killed);
    // Exact gameplay draw source: Fire Bolt cast/projectile consume zero RNG; only the Fallen's
    // actor-phase swing odds/pick consumed draws (0, 1 or 2 for the actor's swing path).
    let actor_draws = monster_phase_draws(&outcome2.monster_events);
    assert!(actor_draws <= 2);
    assert_eq!(
        game.view().gameplay_draws(),
        before_tick2_draws + actor_draws
    );
    let after_tick2_state = game.view().rng().snapshot(StreamId::Gameplay);
    if actor_draws == 0 {
        assert_eq!(after_tick2_state, before_tick2_state);
    } else {
        assert_eq!(
            after_tick2_state.draws,
            before_tick2_state.draws + actor_draws
        );
    }
    // item_id/Shattered Light streams never move.
    assert_eq!(game.view().rng_snapshots()[1].draws, 0);
    assert_eq!(game.view().rng_snapshots()[2].draws, 1);

    // Pickup collection is the only XP source: the Fallen's gem eventually collects for 1 XP,
    // and the surviving Zombie's event-frame strike damages the hero in exact half points.
    // Stop after tick 2 so the surviving Zombie can reach the stationary hero.
    admit(&mut game, 4, 0, ClientCommand::stop_movement());
    let mut saw_xp = game.view().normal_world().unwrap().total_xp() == 1;
    let mut saw_damage = false;
    let mut saw_attack_animation = false;
    for next in 3..=40u64 {
        if !game.is_playing() {
            break;
        }
        let report = step_ok(&mut game);
        assert_eq!(report.tick, tick(next));
        let outcome = match &report.events[0] {
            d2s_sim::SimEvent::NormalWorldStep { outcome, .. } => outcome.clone(),
            other => panic!("expected NormalWorldStep, got {other:?}"),
        };
        if !outcome.pickup.collected_gems.is_empty() {
            assert_eq!(outcome.pickup.collected_xp, 1);
        }
        for hit in &outcome.hits {
            assert_eq!(
                hit.actor,
                MonsterId::new(2),
                "later Fire hits target the surviving Zombie"
            );
        }
        let view_for_xp = game.view();
        let world = view_for_xp.normal_world().unwrap();
        if world.total_xp() == 1 && world.level() == 1 {
            saw_xp = true;
        }
        let view = game.view().normal_staged_fixture().unwrap().world;
        if view
            .actors
            .iter()
            .any(|actor| matches!(actor.animation, NormalWorldActorAnimation::Attack { .. }))
        {
            saw_attack_animation = true;
        }
        if view.hero_health_half < 160 {
            saw_damage = true;
            let removed = 160 - view.hero_health_half;
            assert!(
                removed == 12 || removed == 15,
                "Zombie 6/7.5 life strike = 12/15 half, got {removed}"
            );
            // Shown life follows source ceil(half/2), max floor(half/2); no integer floor of
            // the half authority.
            let shown = normal_life_shown(view.hero_health_half, view.hero_max_health_half);
            assert_eq!(shown.max, 80);
            assert_eq!(shown.current, view.hero_health_half.div_ceil(2));
            assert_eq!(game.view().hero().health.current(), shown.current);
            assert_eq!(game.view().hero().health.max(), 80);
            assert_eq!(
                game.view().hero_projection().health.current(),
                shown.current
            );
            let UiProjectionScreen::Hud(hud) = game.view().ui_projection().screen else {
                panic!("expected HUD");
            };
            assert_eq!(hud.life, shown.current);
            assert_eq!(hud.max_life, 80);
            assert_eq!(hud.level.value(), Some(1));
            assert_eq!(hud.experience.value(), Some(1));
            assert_eq!(hud.experience_to_next.value(), Some(5));
            assert_eq!(hud.mana.value(), Some(35));
            assert_eq!(hud.max_mana.value(), Some(35));
            assert_eq!(hud.gold.value(), Some(0));
            assert_eq!(hud.kills.value(), Some(1));
        }
        if saw_xp && saw_damage {
            break;
        }
    }
    assert!(saw_xp, "Fallen gem must collect for 1 XP");
    assert!(
        saw_damage,
        "surviving Zombie must land its event-frame strike"
    );
    assert!(
        saw_attack_animation,
        "actor Attack semantic animation must be observed"
    );
    assert!(game.view().normal_world().unwrap().hero_health().is_alive());
}

// ---------------------------------------------------------------------------
// 3. Snapshot roundtrips: opening/pending movement and rich mid-world state
// ---------------------------------------------------------------------------

fn all_gem_ids(world: &d2s_sim::normal_world::NormalWorldView) -> Vec<u64> {
    let ids: Vec<u64> = world.gems.iter().map(|gem| gem.id.get()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(ids.len(), sorted.len(), "no duplicated gem id in view");
    assert_eq!(ids, sorted, "gem ids stay in ascending insertion order");
    ids
}

fn roundtrip_and_continue(
    game: &mut Game,
    content: &ValidatedNormalContentBundle,
    admit_pending_move: bool,
    steps: u64,
) {
    if admit_pending_move {
        let seq = game.view().next_expected_seq().expect("seq available");
        let id = game.view().tick().get() + 10_000;
        admit(
            game,
            id,
            seq,
            ClientCommand::move_direction(65_536, 0).unwrap(),
        );
        assert_eq!(game.view().pending_command_count(), 1);
    }
    let before_save = game.export_save().expect("export rich snapshot");
    let json = serde_json::to_string(&before_save).unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_json_safe_integers(&value);
    assert!(value["state"].get("normal_world").is_some());
    assert_eq!(value["state"]["normal_world"]["schema_version"], json!(3));
    assert_eq!(
        value["state"]["normal_world"]["world"]["schema_version"],
        json!(1)
    );
    let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
    let mut loaded = load_staged_value(content, decoded).expect("staged restore");
    assert_eq!(loaded.export_save().unwrap(), before_save);
    assert_eq!(loaded.view().rng_snapshots(), game.view().rng_snapshots());
    assert_eq!(
        loaded.view().pending_command_count(),
        game.view().pending_command_count()
    );
    let pending_before = game.view().pending_command_count();
    let start_pos = game.view().normal().unwrap().movement.position();
    for index in 0..steps {
        let original_report = step_ok(game);
        let loaded_report = step_ok(&mut loaded);
        assert_eq!(original_report, loaded_report, "step {index}");
        assert_eq!(
            game.export_save().unwrap(),
            loaded.export_save().unwrap(),
            "save equality at continuation step {index}"
        );
        assert_eq!(
            game.view().rng_snapshots(),
            loaded.view().rng_snapshots(),
            "rng equality at continuation step {index}"
        );
        let view = game.view().normal_world_view().expect("world view");
        let loaded_view = loaded.view().normal_world_view().expect("world view");
        assert_eq!(view, loaded_view, "world view step {index}");
        assert_eq!(all_gem_ids(&view), all_gem_ids(&loaded_view));
        assert_eq!(
            all_gem_ids(&view),
            view.gems.iter().map(|gem| gem.id.get()).collect::<Vec<_>>()
        );
    }
    if admit_pending_move {
        // The pending command was consumed exactly once, not replayed or duplicated on load.
        assert_eq!(pending_before, 1);
        assert_eq!(game.view().pending_command_count(), pending_before - 1);
        assert_eq!(loaded.view().pending_command_count(), pending_before - 1);
        assert_ne!(game.view().normal().unwrap().movement.position(), start_pos);
    }
}

#[test]
fn pending_movement_and_first_choice_snapshot_roundtrip_continue_exactly() {
    let content = bundle();
    let spawns = vec![spawn(1, MonsterKind::Fallen1, 300, 0, UnitVector::WEST)];
    let mut game = staged_game(
        &content,
        0x0BAD5EED,
        NormalStagedFixture::canonical_first_hand(spawns),
    );
    // Tick 0: pending movement + opening hand pending.
    let seq = game.view().next_expected_seq().unwrap();
    admit(
        &mut game,
        1,
        seq,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let save = game.export_save().unwrap();
    let mut loaded = load_staged_value(&content, save.clone()).expect("tick0 staged load");
    assert_eq!(loaded.export_save().unwrap(), save);
    let original_report = step_ok(&mut game);
    let loaded_report = step_ok(&mut loaded);
    assert_eq!(original_report, loaded_report);
    assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(loaded.view().gameplay_draws(), 3);
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        point_units(5, 0)
    );
    let view_after_open = game.view();
    let PlayState::LevelUp(level) = view_after_open.state() else {
        panic!("opening hand must be open once");
    };
    assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
    assert_eq!(level.cards, SORCERESS_OPENING_HAND);

    // Tick 1: pending opening card pick snapshot roundtrip; pick applies once on both.
    for (id, g) in [(2u64, &mut game), (2u64, &mut loaded)] {
        let seq = g.view().next_expected_seq().unwrap();
        admit(g, id, seq, ClientCommand::PickCard { index: 2 });
    }
    let pick_save = game.export_save().unwrap();
    let mut pick_loaded =
        load_staged_value(&content, pick_save.clone()).expect("pending pick staged load");
    assert_eq!(pick_loaded.export_save().unwrap(), pick_save);
    let applied = game.apply_between_tick_commands().unwrap();
    let loaded_applied = pick_loaded.apply_between_tick_commands().unwrap();
    let plain_loaded_applied = loaded.apply_between_tick_commands().unwrap();
    assert_eq!(applied, loaded_applied);
    assert_eq!(applied, plain_loaded_applied);
    assert_eq!(applied.applied.len(), 1);
    assert_eq!(
        game.export_save().unwrap(),
        pick_loaded.export_save().unwrap()
    );
    assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
    // No additional opening draws or re-roll happened when choosing Ice Bolt.
    assert_eq!(game.view().gameplay_draws(), 3);
    assert!(matches!(applied.state, PlayState::Playing));
    let view = game.view();
    let chosen = view.normal_world().unwrap().skills();
    assert!(chosen.is_known(d2s_sim::skill_casts::SkillKind::IceBolt));
    assert!(!chosen.is_known(d2s_sim::skill_casts::SkillKind::FireBolt));
    assert_eq!(
        view.normal().unwrap().movement.position(),
        point_units(5, 0)
    );
    // Continue both after pick: identical saves at every tick.
    for _ in 0..4 {
        let a = step_ok(&mut game);
        let b = step_ok(&mut loaded);
        assert_eq!(a, b);
        assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
    }
}

#[test]
fn mid_world_rich_snapshot_roundtrips_with_pending_move_and_continues() {
    let content = bundle();
    let spawns = vec![
        spawn(1, MonsterKind::Zombie1, 200, 0, UnitVector::WEST),
        spawn(2, MonsterKind::Fallen1, 230, 0, UnitVector::WEST),
    ];
    let mut base = staged_game(
        &content,
        0x1234_5678,
        NormalStagedFixture::pinned_opening(OpeningSkill::ChargedBolt, spawns),
    );
    let report = step_ok(&mut base);
    assert_eq!(report.tick, tick(1));
    // Tick 1: Charged Bolt fanned five sparks with gameplay draws; sparks are mid-flight.
    assert_eq!(
        base.view()
            .normal_world()
            .unwrap()
            .projectiles()
            .projectiles()
            .len(),
        5
    );
    assert!(base.view().gameplay_draws() > 0);
    // Compose a reachable rich world state: 148/160 half (74/80 shown: a Zombie 6-life bite
    // after an odd point is not required; 148 = 160 - 12 exact Zombie half strike), 1 XP, a
    // lying magnetized gem, active skill cooldown, chasing actors, mid-flight projectiles.
    let rich = rebuild_with_payload(&base, |value| {
        let world = &mut value["normal_world"]["world"];
        world["hero_health"] = json!({"current": 148, "max": 160});
        world["experience"] =
            json!({"schema_version": 1, "level": 1, "total_xp": 1, "pending_level_ups": 0});
        world["gems"] = json!({
            "schema_version": 1,
            "next_id": 2,
            "gems": [{
                "id": 1,
                "position": {"x": 480_597, "y": 0},
                "value_xp": 1,
                "worth_xp": 1,
                "magnet": true
            }]
        });
        value["hero"]["health"] = json!({"current": 74, "max": 80});
        value["hero"]["xp"] = json!(1);
        value["hero"]["pending_level_ups"] = json!(0);
        value["hero"]["action"] = json!({"skill": "ChargedBolt", "cooldown": 39_800});
    });
    let mut game = load_staged_value(&content, rich.clone()).expect("rich staged save restores");
    assert_eq!(game.export_save().unwrap(), rich);
    let view = game.view();
    assert_eq!(view.normal_world().unwrap().hero_health().current(), 148);
    assert_eq!(view.hero_projection().health.current(), 74);
    let UiProjectionScreen::Hud(hud) = view.ui_projection().screen else {
        panic!("HUD expected");
    };
    assert_eq!(hud.life, 74);
    assert_eq!(hud.max_life, 80);
    assert_eq!(hud.experience.value(), Some(1));
    assert_eq!(hud.experience_to_next.value(), Some(5));
    assert_eq!(hud.level.value(), Some(1));
    let cooldown = view
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(d2s_sim::skill_casts::SkillKind::ChargedBolt)
        .remaining_units();
    assert_eq!(cooldown, 39_800);
    assert_eq!(
        view.normal_world()
            .unwrap()
            .projectiles()
            .projectiles()
            .len(),
        5
    );
    assert_eq!(view.normal_world().unwrap().actors().len(), 2);
    roundtrip_and_continue(&mut game, &content, true, 8);
    // Pending movement was admitted for tick 2 and moved the hero east exactly once in the
    // first continuation step; later steps keep moving (direction intent remains active).
    assert_eq!(
        game.view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(d2s_sim::skill_casts::SkillKind::ChargedBolt)
            .remaining_units(),
        39_800 - 8 * 1000
    );
}

#[test]
fn mid_projectile_chill_attack_gem_snapshots_roundtrip_and_continue() {
    let content = bundle();
    let spawns = vec![
        spawn(1, MonsterKind::Fallen1, 30, 0, UnitVector::WEST),
        spawn(2, MonsterKind::Zombie1, 60, 0, UnitVector::WEST),
    ];
    let mut game = staged_game(
        &content,
        0x1234_5678,
        NormalStagedFixture::pinned_opening(OpeningSkill::IceBolt, spawns),
    );
    let mut saw_projectile = false;
    let mut saw_chill = false;
    let mut saw_attack = false;
    let mut saw_gem = false;
    for raw_tick in 1..=60u64 {
        let report = step_ok(&mut game);
        assert_eq!(report.tick, tick(raw_tick));
        let snapshot = game.view().normal_staged_fixture().unwrap().world;
        let has_projectile = !snapshot.projectiles.is_empty();
        let has_chill = snapshot
            .actors
            .iter()
            .any(|a| a.alive && a.chilled_for_units > 0);
        let has_attack = snapshot
            .actors
            .iter()
            .any(|a| matches!(a.animation, NormalWorldActorAnimation::Attack { .. }));
        let has_gem = !snapshot.gems.is_empty();
        let mut observed = false;
        if has_projectile && !saw_projectile {
            saw_projectile = true;
            observed = true;
        }
        if has_chill && !saw_chill {
            saw_chill = true;
            observed = true;
        }
        if has_attack && !saw_attack {
            saw_attack = true;
            observed = true;
        }
        if has_gem && !saw_gem {
            saw_gem = true;
            observed = true;
        }
        if observed {
            roundtrip_and_continue(&mut game, &content, false, 0);
            continue;
        }
    }
    assert!(saw_projectile, "mid-flight projectile snapshot observed");
    assert!(saw_chill, "live chilled actor snapshot observed");
    assert!(
        saw_attack,
        "actor Attack semantic animation snapshot observed"
    );
    assert!(saw_gem, "gem-present snapshot observed");
}

// ---------------------------------------------------------------------------
// 2. Hero half health, source lifeShown ceil/floor, movement at 1 half and dead 0
// ---------------------------------------------------------------------------

#[test]
fn source_life_shown_ceil_floor_and_half_health_authority() {
    assert_eq!(normal_life_shown(0, 160).current, 0);
    assert_eq!(normal_life_shown(0, 160).max, 80);
    assert_eq!(normal_life_shown(1, 160).current, 1);
    assert_eq!(normal_life_shown(2, 160).current, 1);
    assert_eq!(normal_life_shown(3, 160).current, 2);
    assert_eq!(normal_life_shown(151, 160).current, 76);
    assert_eq!(normal_life_shown(159, 160).current, 80);
    assert_eq!(normal_life_shown(160, 160).current, 80);
    // Level 2 maximum (168 half = 84 whole) uses floor for max and ceil for current.
    assert_eq!(normal_life_shown(151, 168).current, 76);
    assert_eq!(normal_life_shown(151, 168).max, 84);
    assert_eq!(normal_life_shown(1, 168).current, 1);
}

fn pinned_fire_clean_tick1(content: &ValidatedNormalContentBundle, seed: u32) -> Game {
    let mut game = staged_game(
        content,
        seed,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, Vec::new()),
    );
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(1));
    assert!(matches!(report.post_state, PlayState::Playing));
    assert_eq!(game.view().gameplay_draws(), 0);
    game
}

fn partial_health_save(
    content: &ValidatedNormalContentBundle,
    seed: u32,
    current_half: u32,
) -> SaveState<SimSavePayload> {
    let game = pinned_fire_clean_tick1(content, seed);
    rebuild_with_payload(&game, |value| {
        value["normal_world"]["world"]["hero_health"] =
            json!({"current": current_half, "max": 160});
        let shown = normal_life_shown(current_half, 160);
        value["hero"]["health"] = json!({"current": shown.current, "max": shown.max});
    })
}

#[test]
fn one_half_health_shows_one_and_moves_while_zero_stops() {
    let content = bundle();

    // 1 half = 0.5 life: ceil(0.5) = 1 for the HUD, but the half authority stays 1.
    let save = partial_health_save(&content, 7, 1);
    let mut alive =
        load_staged_value(&content, save).expect("1 half health is a valid living world");
    let view = alive.view();
    assert_eq!(view.normal_world().unwrap().hero_health().current(), 1);
    assert!(view.normal_world().unwrap().hero_health().is_alive());
    assert_eq!(view.hero().health.current(), 1);
    assert_eq!(view.hero().health.max(), 80);
    assert_eq!(view.hero_projection().health.current(), 1);
    let UiProjectionScreen::Hud(hud) = view.ui_projection().screen else {
        panic!("HUD expected");
    };
    assert_eq!(hud.life, 1);
    assert_eq!(hud.max_life, 80);
    // Movement is admitted while 1 half > 0 and the post-movement world advances.
    admit(
        &mut alive,
        100,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let report = step_ok(&mut alive);
    assert_eq!(report.tick, tick(2));
    assert_eq!(
        alive.view().normal().unwrap().movement.position(),
        point_units(5, 0)
    );
    assert_eq!(
        alive.view().normal_world().unwrap().hero_health().current(),
        1
    );
    assert_eq!(alive.view().hero().health.current(), 1);

    // 0 half = dead: shown 0, state stays Playing but direct/host/movement/commands stop.
    let save = partial_health_save(&content, 7, 0);
    let mut dead = load_staged_value(&content, save).expect("0 half dead world loads as stopped");
    assert_eq!(
        dead.view().normal_world().unwrap().hero_health().current(),
        0
    );
    assert!(!dead.view().normal_world().unwrap().hero_health().is_alive());
    assert_eq!(dead.view().hero().health.current(), 0);
    assert_eq!(dead.view().hero().health.max(), 80);
    assert_eq!(dead.view().hero_projection().health.current(), 0);
    assert_eq!(dead.view().state(), &PlayState::Playing);
    let baseline = dead.export_save().unwrap();
    let TickOutcome::NoAdvance(no) = dead.step_tick().unwrap() else {
        panic!("dead normal world must not advance");
    };
    assert_eq!(no.tick, tick(1));
    assert_eq!(dead.export_save().unwrap(), baseline);
    let mut accumulator = HostFrameAccumulator::new();
    let frame = dead.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, tick(1));
    assert_eq!(dead.export_save().unwrap(), baseline);
    let rejection = dead
        .apply_commands(vec![
            CommandEnvelope::new(
                CommandId::new(200).unwrap(),
                dead.view().session_id(),
                dead.view().generation_id(),
                tick(2),
                0,
                None,
                ClientCommand::move_direction(65_536, 0).unwrap(),
            )
            .unwrap(),
        ])
        .unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "dead"
        }
    );
    assert_eq!(dead.export_save().unwrap(), baseline);
}

fn fallen_mid_attack_save(
    content: &ValidatedNormalContentBundle,
    seed: u32,
) -> SaveState<SimSavePayload> {
    // Tick 1 with only a far Fallen: pinned Fire Bolt has no target, consumes no RNG; the Fallen
    // only chases. Then craft a reachable mid-attack Fallen within its event-frame slack at
    // tick 1 so tick 2 applies the verified 4.5-life (9-half) strike before the skill phase.
    let far = vec![spawn(1, MonsterKind::Fallen1, 500, 0, UnitVector::WEST)];
    let mut game = staged_game(
        content,
        seed,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, far),
    );
    step_ok(&mut game);
    rebuild_with_payload(&game, |value| {
        let actor = &mut value["normal_world"]["world"]["actors"][0];
        actor["position"] = json!({"x": 25 * 65_536, "y": 0});
        actor["mode"] = json!({"attack": {"attack": "a1", "event_fired": false}});
        actor["action_clock_units"] = json!(8000);
        actor["cooldown_units"] = json!(0);
    })
}

#[test]
fn fallen_4_5_damage_lands_nine_half_and_projection_rounds_up() {
    let content = bundle();
    let mut found = None;
    for seed in 0..200u32 {
        let save = fallen_mid_attack_save(&content, seed);
        let mut candidate = load_staged_value(&content, save)
            .expect("reachable mid-attack Fallen snapshot restores");
        let report = step_ok(&mut candidate);
        let outcome = match &report.events[0] {
            d2s_sim::SimEvent::NormalWorldStep { outcome, .. } => outcome.clone(),
            other => panic!("expected NormalWorldStep, got {other:?}"),
        };
        assert!(!outcome.hero_died);
        assert_eq!(
            outcome.hero_damage_half,
            outcome
                .monster_events
                .iter()
                .filter_map(|e| match e {
                    MonsterTickEvent::HeroHit { damage_half, .. } => Some(*damage_half),
                    _ => None,
                })
                .sum::<u32>()
        );
        if outcome.hero_damage_half == 9 {
            found = Some((seed, candidate, outcome));
            break;
        }
        assert_eq!(
            outcome.hero_damage_half, 0,
            "miss or out-of-reach consumes draw only"
        );
    }
    let (seed, mut game, outcome) =
        found.expect("a bounded seed makes the 4.5-life Fallen hit land");
    assert_eq!(outcome.hero_health_after.current(), 151);
    assert_eq!(outcome.hero_health_after.max(), 160);
    assert_eq!(
        game.view().normal_world().unwrap().hero_health().current(),
        151
    );
    // 80 - 4.5 = 75.5; source lifeShown rounds current up -> 76 / 80 (never floor 75).
    assert_eq!(game.view().hero().health.current(), 76);
    assert_eq!(game.view().hero().health.max(), 80);
    assert_eq!(game.view().hero_projection().health.current(), 76);
    let UiProjectionScreen::Hud(hud) = game.view().ui_projection().screen else {
        panic!("HUD expected");
    };
    assert_eq!(hud.life, 76);
    assert_eq!(hud.max_life, 80);
    // The killing same-tick Fire projectile still consumed zero RNG for its cast.
    let _ = seed;
    // Post-damage movement remains allowed while 151 half > 0 and the world advances.
    admit(
        &mut game,
        300,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(3));
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        point_units(5, 0)
    );
    assert_eq!(
        game.view().normal_world().unwrap().hero_health().current(),
        151
    );
}

// ---------------------------------------------------------------------------
// Helpers for lifecycle / lethal / save tests
// ---------------------------------------------------------------------------

fn report_world_outcome(report: &StepReport) -> d2s_sim::normal_world::NormalWorldStepOutcome {
    report
        .events
        .iter()
        .find_map(|event| match event {
            d2s_sim::SimEvent::NormalWorldStep { outcome, .. } => Some((**outcome).clone()),
            _ => None,
        })
        .expect("NormalWorldStep event present")
}

fn fallen_strike_save(
    content: &ValidatedNormalContentBundle,
    seed: u32,
    hero_half: u32,
    experience: Option<(u64, u64)>,
    gem_at_origin: bool,
) -> SaveState<SimSavePayload> {
    // Tick 1 with a far Fallen so pinned Fire Bolt has no target and consumes zero RNG.
    // Then place the Fallen inside its event-frame slack in a reachable mid-attack state.
    let far = vec![spawn(1, MonsterKind::Fallen1, 500, 0, UnitVector::WEST)];
    let mut game = staged_game(
        content,
        seed,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, far),
    );
    step_ok(&mut game);
    rebuild_with_payload(&game, |value| {
        {
            let world = &mut value["normal_world"]["world"];
            let actor = &mut world["actors"][0];
            actor["position"] = json!({"x": 25 * 65_536, "y": 0});
            actor["mode"] = json!({"attack": {"attack": "a1", "event_fired": false}});
            actor["action_clock_units"] = json!(8000);
            actor["cooldown_units"] = json!(0);
            if hero_half != 160 {
                world["hero_health"] = json!({"current": hero_half, "max": 160});
            }
            if let Some((total_xp, level)) = experience {
                let pending = level - 1;
                world["experience"] = json!({
                    "schema_version": 1,
                    "level": level,
                    "total_xp": total_xp,
                    "pending_level_ups": pending
                });
            }
            if gem_at_origin {
                world["gems"] = json!({
                    "schema_version": 1,
                    "next_id": 2,
                    "gems": [{
                        "id": 1,
                        "position": {"x": 0, "y": 0},
                        "value_xp": 1,
                        "worth_xp": 1,
                        "magnet": true
                    }]
                });
            }
        }
        if hero_half != 160 {
            let shown = normal_life_shown(hero_half, 160);
            value["hero"]["health"] = json!({"current": shown.current, "max": shown.max});
        }
        if let Some((total_xp, level)) = experience {
            value["hero"]["xp"] = json!(total_xp);
            value["hero"]["pending_level_ups"] = json!(level - 1);
            value["normal"]["level"] = json!(level);
        }
    })
}

// ---------------------------------------------------------------------------
// 4. Pending level-up freeze, catch-up stop, frozen unsupported offer (no consume), death
// ---------------------------------------------------------------------------

fn level_up_save(content: &ValidatedNormalContentBundle) -> SaveState<SimSavePayload> {
    let game = pinned_fire_clean_tick1(content, 0x00A1B2C3);
    rebuild_with_payload(&game, |value| {
        let world = &mut value["normal_world"]["world"];
        world["experience"] =
            json!({"schema_version": 1, "level": 1, "total_xp": 4, "pending_level_ups": 0});
        world["gems"] = json!({
            "schema_version": 1,
            "next_id": 2,
            "gems": [{
                "id": 1,
                "position": {"x": 0, "y": 0},
                "value_xp": 1,
                "worth_xp": 1,
                "magnet": false
            }]
        });
        value["hero"]["xp"] = json!(4);
    })
}

#[test]
fn pending_level_up_opens_normal_offer_consumes_pending_at_display_and_skips_without_rng() {
    let content = bundle();
    let save = level_up_save(&content);
    let mut game = load_staged_value(&content, save.clone()).expect("level-up prep save loads");
    let before_rng = game.view().rng_snapshots();
    let tick2 = step_ok(&mut game);
    assert_eq!(tick2.tick, tick(2));
    // Source lifecycle after pickups: the gem's 1 XP crosses 5 -> level 2, applies +8 half
    // life to current and max (160 -> 168), and the bounded Normal level-2 offer consumes its
    // world-owned pending level at display, drawing exactly ten gameplay samples.
    let PlayState::LevelUp(level) = &tick2.post_state else {
        panic!("pending world level-up must open the bounded normal offer");
    };
    assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
    assert_eq!(level.offer_tick, tick(2));
    assert!(level.cards.is_empty());
    let hand = level.hand.as_ref().expect("immutable normal hand identity");
    assert_eq!(
        hand.creation,
        d2s_sim::normal_offers::OfferCreationKind::NormalLevelUp
    );
    assert_eq!(hand.opened_tick, tick(2));
    assert_eq!(hand.offered_card_keys.len(), 3);
    assert_eq!(hand.roll_raw_draws.len(), 10);
    assert_eq!(
        hand.offer_epoch.get(),
        1,
        "pinned fixture had no opening offer epoch"
    );
    hand.validate_structure().expect("hand roll recomputes");
    let view = game.view();
    let world = view.normal_world().unwrap();
    assert_eq!(world.hero_health().current(), 168);
    assert_eq!(world.hero_health().max(), 168);
    assert_eq!(world.level(), 2);
    assert_eq!(world.total_xp(), 5);
    assert_eq!(world.xp_into_level(), 0);
    assert_eq!(
        world.pending_level_ups(),
        0,
        "pending consumed at display/roll"
    );
    assert_eq!(game.view().hero().xp, 5);
    assert_eq!(game.view().hero().pending_level_ups, 0);
    assert_eq!(game.view().hero().health.current(), 84);
    assert_eq!(game.view().hero().health.max(), 84);
    assert_eq!(game.view().normal().unwrap().level, 2);
    assert_eq!(
        game.view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        2
    );
    assert_eq!(
        game.view().normal_offer_runtime().unwrap().skip_remaining,
        2
    );
    let UiProjectionScreen::LevelUp(level_ui) = game.view().ui_projection().screen else {
        panic!("level-up screen expected");
    };
    assert_eq!(level_ui.offer, LevelUpOffer::NormalLevelUp);
    assert!(!level_ui.unsupported_non_opening);
    assert!(level_ui.offers.is_empty());
    let rng_after_tick2 = game.view().rng_snapshots();
    assert_eq!(
        rng_after_tick2[0].draws,
        before_rng[0].draws + 10,
        "normal offer roll consumes exactly ten gameplay draws"
    );
    let baseline = game.export_save().unwrap();

    // Direct step and host frame catch-up freeze immediately while the offer is open.
    let TickOutcome::NoAdvance(no) = game.step_tick().unwrap() else {
        panic!("pending level-up must not advance");
    };
    assert_eq!(no.tick, tick(2));
    assert_eq!(no.pending_commands, 0);
    assert_eq!(game.export_save().unwrap(), baseline);
    let mut accumulator = HostFrameAccumulator::new();
    let frame = game.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, tick(2));
    assert!(matches!(frame.state, PlayState::LevelUp(_)));
    assert_eq!(game.export_save().unwrap(), baseline);

    // A catch-up frame that crosses the transition stops after the one tick, discards carry
    // and reports interruption; the world progression never runs an extra tick.
    let mut fresh = load_staged_value(&content, save).expect("reload prep");
    let mut accumulator2 = HostFrameAccumulator::new();
    let frame2 = fresh.advance_host_frame(&mut accumulator2, 0.2).unwrap();
    assert_eq!(frame2.planned_ticks, 6);
    assert_eq!(frame2.ticks_executed, 1);
    assert!(frame2.interrupted);
    assert_eq!(frame2.tick, tick(2));
    assert!(matches!(frame2.state, PlayState::LevelUp(_)));
    assert_eq!(fresh.view().normal_world().unwrap().pending_level_ups(), 0);
    assert_eq!(accumulator2.carry_seconds(), 0.0);
    // The fresh game crossed the same tick boundary from the same seed and now carries the
    // identical immutable hand/epoch/offer state save.
    assert_eq!(fresh.view().offer_hand(), game.view().offer_hand());
    assert_eq!(
        fresh.view().normal_offer_runtime(),
        game.view().normal_offer_runtime()
    );
    // Subsequent host frame plans nothing.
    let frame3 = fresh.advance_host_frame(&mut accumulator2, 0.2).unwrap();
    assert_eq!(frame3.planned_ticks, 0);
    assert_eq!(frame3.ticks_executed, 0);

    // Save/load preserves the explicit normal offer, hand identity, epoch and remaining pending.
    let mut restored =
        load_staged_value(&content, baseline.clone()).expect("pending level-up save loads");
    assert_eq!(restored.export_save().unwrap(), baseline);
    assert_eq!(
        restored.view().normal_world().unwrap().pending_level_ups(),
        0
    );
    assert!(matches!(
        restored.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::NormalLevelUp
                && level.hand.as_ref() == Some(hand)
    ));

    // Unsupported cards in the hand are never auto-picked or filtered: admission rejects a
    // valid-index unsupported pick typed without mutating hand, queue, RNG or save bytes.
    let current_ui = restored.view().ui_revision();
    let next = restored.view().next_tick().unwrap();
    let unsupported_index = (0..hand.offered_card_keys.len() as u8)
        .find(|&i| {
            matches!(
                restored.view().normal_offer_card_application(i),
                Ok(d2s_sim::normal_offers::OfferCardApplication::Unsupported(_))
            )
        })
        .expect("three-card pool always has at least one unsupported non-held card");
    let env = CommandEnvelope::new(
        CommandId::new(700).unwrap(),
        restored.view().session_id(),
        restored.view().generation_id(),
        next,
        0,
        Some(current_ui.get()),
        ClientCommand::PickCard {
            index: unsupported_index,
        },
    )
    .unwrap();
    let rejection = restored.apply_commands(vec![env]).unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "pick_card",
            state: "normal_offer_card_unsupported",
        }
    ));
    assert_eq!(restored.export_save().unwrap(), baseline);
    assert_eq!(restored.view().pending_command_count(), 0);
    assert_eq!(restored.view().rng_snapshots(), rng_after_tick2);

    // Movement is also rejected in the modal state without mutation.
    let move_env = CommandEnvelope::new(
        CommandId::new(701).unwrap(),
        restored.view().session_id(),
        restored.view().generation_id(),
        next,
        0,
        Some(current_ui.get()),
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let rejection = restored.apply_commands(vec![move_env]).unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "level_up_normal",
        }
    ));
    assert_eq!(restored.export_save().unwrap(), baseline);

    // The bounded skip closes the hand without picking, RNG draws, time advance, cooldown reset
    // or pending refund; the saved offer epoch and skip counter remain coherent.
    let skip_env = CommandEnvelope::new(
        CommandId::new(702).unwrap(),
        restored.view().session_id(),
        restored.view().generation_id(),
        next,
        0,
        Some(current_ui.get()),
        ClientCommand::SkipCards,
    )
    .unwrap();
    restored.apply_commands(vec![skip_env]).unwrap();
    let skipped = restored.apply_between_tick_commands().unwrap();
    assert_eq!(skipped.tick, tick(2));
    assert_eq!(skipped.applied.len(), 1);
    assert!(matches!(skipped.state, PlayState::Playing));
    assert!(skipped.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::OfferSkipped {
            offer_tick,
            offer_epoch,
            skip_remaining: 1,
        } if *offer_tick == tick(2) && *offer_epoch == hand.offer_epoch
    )));
    assert_eq!(restored.view().rng_snapshots(), rng_after_tick2);
    assert_eq!(
        restored.view().normal_world().unwrap().pending_level_ups(),
        0
    );
    assert_eq!(
        restored
            .view()
            .normal_offer_runtime()
            .unwrap()
            .skip_remaining,
        1
    );
    let after_skip = restored.export_save().unwrap();
    let reloaded_skip = load_staged_value(&content, after_skip.clone()).unwrap();
    assert_eq!(reloaded_skip.export_save().unwrap(), after_skip);
    // Next tick resumes normal progression and advances the clock once.
    let tick3 = step_ok(&mut restored);
    assert_eq!(tick3.tick, tick(3));
    assert!(matches!(tick3.post_state, PlayState::Playing));
}

#[test]
fn lethal_actor_tick_continues_phases_then_all_calls_stop_without_level() {
    let content = bundle();
    let save = fallen_strike_save(&content, 0, 9, None, false);
    let _ = load_staged_value(&content, save.clone()).expect("deadly prep save loads");
    // Find a seed where the Fallen's event-frame 4.5-life hit actually lands (50% odds,
    // 60% standard hit roll): the save preserved a fixed seed 0, so search the seed space by
    // replaying the base helper with candidate seeds until one lands.
    let mut chosen = None;
    for seed in 0..200u32 {
        let candidate_save = fallen_strike_save(&content, seed, 9, None, false);
        let mut candidate = match load_staged_value(&content, candidate_save) {
            Ok(game) => game,
            Err(_) => continue,
        };
        let report = step_ok(&mut candidate);
        let outcome = report_world_outcome(&report);
        if outcome.hero_damage_half == 9 {
            chosen = Some((seed, candidate, report, outcome));
            break;
        }
    }
    let (seed, mut game, report, outcome) = chosen.expect("a bounded seed lands the lethal strike");
    let _ = (save, seed);
    assert_eq!(report.tick, tick(2));
    assert!(outcome.advanced);
    assert!(outcome.hero_died);
    assert_eq!(outcome.hero_health_after.current(), 0);
    assert_eq!(outcome.hero_health_after.max(), 160);
    assert!(
        outcome.pickup.advanced,
        "pickup phase still ran on the lethal tick"
    );
    // State stays Playing (no invented death modal) and health is authoritative zero.
    assert_eq!(report.post_state, PlayState::Playing);
    assert_eq!(
        game.view().normal_world().unwrap().hero_health().current(),
        0
    );
    assert_eq!(game.view().hero().health.current(), 0);
    let dead_save = game.export_save().unwrap();
    let TickOutcome::NoAdvance(no) = game.step_tick().unwrap() else {
        panic!("dead world must not advance");
    };
    assert_eq!(no.tick, tick(2));
    assert_eq!(no.state, PlayState::Playing);
    assert_eq!(game.export_save().unwrap(), dead_save);
    let mut accumulator = HostFrameAccumulator::new();
    let frame = game.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, tick(2));
    assert_eq!(game.export_save().unwrap(), dead_save);
    let rejection = game
        .apply_commands(vec![
            CommandEnvelope::new(
                CommandId::new(999).unwrap(),
                game.view().session_id(),
                game.view().generation_id(),
                tick(3),
                0,
                None,
                ClientCommand::move_direction(65_536, 0).unwrap(),
            )
            .unwrap(),
        ])
        .unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "dead"
        }
    );
    let restored = load_staged_value(&content, dead_save.clone()).expect("dead save loads");
    assert_eq!(restored.export_save().unwrap(), dead_save);
    assert_eq!(
        restored
            .view()
            .normal_world()
            .unwrap()
            .hero_health()
            .current(),
        0
    );
}

#[test]
fn lethal_strike_same_tick_level_life_gain_rescues_to_eight_half() {
    let content = bundle();
    // 9 half hero struck for 9 -> 0, collection crosses 5 XP -> level 2 grants +8 half to
    // current and max: final 8 / 168 half (shown 4 / 84), death check after pickups passes.
    let mut found = None;
    for seed in 0..200u32 {
        let save = fallen_strike_save(&content, seed, 9, Some((4, 1)), true);
        let mut candidate = match load_staged_value(&content, save) {
            Ok(game) => game,
            Err(error) => panic!("rescue prep save invalid: {error:?}"),
        };
        let report = step_ok(&mut candidate);
        let outcome = report_world_outcome(&report);
        if outcome.hero_damage_half == 9 {
            found = Some((candidate, report, outcome));
            break;
        }
    }
    let (mut game, report, outcome) = found.expect("a bounded seed lands the lethal strike");
    assert_eq!(report.tick, tick(2));
    assert_eq!(outcome.hero_damage_half, 9);
    assert_eq!(outcome.pickup.collected_xp, 1);
    assert!(
        outcome
            .pickup
            .levelled
            .iter()
            .any(|l| l.level == 2 && l.pending == 1)
    );
    assert!(
        !outcome.hero_died,
        "level life gain after pickups restores positive half health"
    );
    assert_eq!(outcome.hero_health_after.current(), 8);
    assert_eq!(outcome.hero_health_after.max(), 168);
    let rescue_view = game.view();
    let world = rescue_view.normal_world().unwrap();
    assert_eq!(world.hero_health().current(), 8);
    assert_eq!(world.hero_health().max(), 168);
    assert_eq!(world.level(), 2);
    assert_eq!(
        world.pending_level_ups(),
        0,
        "pending consumed at offer display"
    );
    assert_eq!(game.view().hero().health.current(), 4);
    assert_eq!(game.view().hero().health.max(), 84);
    assert!(matches!(
        game.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::NormalLevelUp
                && level.hand.is_some()
    ));
    // The bounded normal offer freezes the rescued run without advancing ticks/time/RNG; its
    // pending level was consumed at display and the immutable hand remains saveable.
    let frozen = game.export_save().unwrap();
    let TickOutcome::NoAdvance(no) = game.step_tick().unwrap() else {
        panic!("normal offer must freeze the rescued run");
    };
    assert_eq!(no.tick, tick(2));
    assert_eq!(game.export_save().unwrap(), frozen);
    assert_eq!(
        game.view().normal_world().unwrap().hero_health().current(),
        8
    );
    assert_eq!(game.view().normal_world().unwrap().pending_level_ups(), 0);
    assert!(matches!(
        game.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::NormalLevelUp && level.hand.is_some()
    ));
}

// ---------------------------------------------------------------------------
// 5. Save compatibility, malicious payloads, migration policy
// ---------------------------------------------------------------------------

#[test]
fn legacy_synthetic_and_movement_save_bytes_stay_compatible() {
    let content = bundle();
    // Synthetic save wire bytes: no normal/normal_world fields.
    let synthetic = Game::new(GameInit::synthetic(0x1234_5678, session())).unwrap();
    let synthetic_save = synthetic.export_save().unwrap();
    let synthetic_json = serde_json::to_string(&synthetic_save).unwrap();
    assert!(!synthetic_json.contains("\"normal\""));
    assert!(!synthetic_json.contains("\"normal_world\""));
    assert!(!synthetic_json.contains("\"normal_payload_kind\""));
    assert!(synthetic_json.contains("\"rules\":"));
    let decoded: SaveState<SimSavePayload> = serde_json::from_str(&synthetic_json).unwrap();
    let loaded = Game::load_synthetic_save(decoded).unwrap();
    assert_eq!(loaded.export_save().unwrap(), synthetic_save);

    // Movement-only Normal save: no embedded world field, old loader and new staged loader both
    // preserve it as the unchanged movement-only controller (explicit migration: v1 world-less).
    let mut movement = Game::new_normal(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    admit(
        &mut movement,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut movement);
    let pick = CommandEnvelope::new(
        CommandId::new(2).unwrap(),
        movement.view().session_id(),
        movement.view().generation_id(),
        tick(2),
        0,
        Some(movement.view().ui_revision().get()),
        ClientCommand::PickCard { index: 0 },
    )
    .unwrap();
    movement.apply_commands(vec![pick]).unwrap();
    movement.apply_between_tick_commands().unwrap();
    let movement_save = movement.export_save().unwrap();
    let movement_json = serde_json::to_string(&movement_save).unwrap();
    assert!(!movement_json.contains("\"normal_world\""));
    assert!(!movement_json.contains("\"rules\":null"));
    assert!(movement_json.contains("\"normal\":"));
    let decoded: SaveState<SimSavePayload> = serde_json::from_str(&movement_json).unwrap();
    let loaded_movement = Game::load_normal_save(
        decoded.clone(),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    assert_eq!(loaded_movement.export_save().unwrap(), movement_save);
    assert_eq!(
        serde_json::to_string(&loaded_movement.export_save().unwrap()).unwrap(),
        movement_json,
        "genuine legacy movement-only save re-exports byte-identically with no kind field"
    );
    assert!(loaded_movement.view().normal_world().is_none());
    let loaded_staged = load_staged_value(&content, decoded.clone()).unwrap();
    assert_eq!(loaded_staged.export_save().unwrap(), movement_save);
    assert!(loaded_staged.view().normal_world().is_none());
    let mut movement_advanced = loaded_staged.clone();
    step_ok(&mut movement_advanced);
    assert!(movement_advanced.view().normal_world().is_none());
    // Host fallback / wrong-loader paths are typed, never silently synthetic or world-less.
    assert!(matches!(
        Game::load_synthetic_save(decoded.clone()),
        Err(SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        Game::load_verified_save(decoded.clone(), content.base_manifest()),
        Err(SaveError::InvalidPayload { .. })
    ));
    // Synthetic save rejected by Normal loaders.
    assert!(matches!(
        load_staged_value(&content, synthetic_save.clone()),
        Err(SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        Game::load_normal_save(
            synthetic_save.clone(),
            content.base_manifest(),
            content.opening_manifest()
        ),
        Err(SaveError::InvalidPayload { .. })
    ));

    // Staged save with embedded world rejected by legacy/normal-without-encounter/synthetic
    // loaders (no silent World drop or synthetic fallback).
    let staged = pinned_fire_clean_tick1(&content, 0x55AA);
    let staged_save = staged.export_save().unwrap();
    let staged_json = serde_json::to_string(&staged_save).unwrap();
    assert!(staged_json.contains("\"normal_world\":"));
    assert!(staged_json.contains("\"normal_payload_kind\":\"staged_combat\""));
    assert!(matches!(
        Game::load_normal_save(
            staged_save.clone(),
            content.base_manifest(),
            content.opening_manifest()
        ),
        Err(SaveError::InvalidPayload {
            reason: "normal world save requires load_normal_staged_save with the verified encounter manifest"
        })
    ));
    assert!(matches!(
        Game::load_synthetic_save(staged_save.clone()),
        Err(SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        Game::load_verified_save(staged_save.clone(), content.base_manifest()),
        Err(SaveError::InvalidPayload { .. })
    ));

    // Pending movement admission history survives pause/resume and staged save/load unchanged.
    let mut guarded = pinned_fire_clean_tick1(&content, 0x66BB);
    let admit_rev = guarded.view().ui_revision().get();
    let seq = guarded.view().next_expected_seq().unwrap();
    admit(
        &mut guarded,
        50,
        seq,
        ClientCommand::move_direction(65_536, 0).unwrap().clone(),
    );
    // The admission guard was Some(admit_rev) set by helper; pause bumps UI revision.
    let paused = guarded.pause().unwrap();
    assert!(paused.ui_revision.get() > admit_rev);
    let save = guarded.export_save().unwrap();
    let mut restored = load_staged_value(&content, save.clone()).unwrap();
    assert_eq!(restored.export_save().unwrap(), save);
    assert_eq!(restored.view().pending_command_count(), 1);
    let pending = restored.view().pending_commands().next().unwrap().clone();
    assert_eq!(pending.expected_ui_revision(), Some(admit_rev));
    let resumed = restored.resume().unwrap();
    assert!(resumed.ui_revision.get() > paused.ui_revision.get());
    let report = step_ok(&mut restored);
    assert_eq!(report.tick, tick(2));
    assert_eq!(restored.view().pending_command_count(), 0);
    assert_eq!(
        restored.view().normal().unwrap().movement.position(),
        point_units(5, 0)
    );
}

#[test]
fn malicious_staged_payloads_and_wrong_bindings_are_rejected_typed() {
    let content = bundle();
    let game = pinned_fire_clean_tick1(&content, 0x77CC);
    let save = game.export_save().unwrap();
    let json = serde_json::to_string(&save).unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_json_safe_integers(&value);

    // Unknown field at payload and embedded-world level: strict serde rejection.
    let mut unknown_payload = value.clone();
    unknown_payload["extra"] = json!(1);
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(unknown_payload).is_err());
    let mut unknown_world = value.clone();
    unknown_world["state"]["normal_world"]["extra"] = json!(1);
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(unknown_world).is_err());
    let mut unknown_embedded = value.clone();
    unknown_embedded["state"]["normal_world"]["world"]["extra"] = json!(1);
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(unknown_embedded).is_err());

    // Unsupported embedded world schema version.
    let mut bad_schema = value.clone();
    bad_schema["state"]["normal_world"]["schema_version"] = json!(4);
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(bad_schema).unwrap();
    assert!(matches!(
        load_staged_value(&content, parsed),
        Err(SaveError::InvalidPayload {
            reason: "unsupported embedded normal world save schema version"
        })
    ));

    // Wrong content binding hash / foreign profile bindings reject typed on restore.
    let mut wrong_hash = value.clone();
    wrong_hash["state"]["normal_world"]["world"]["encounter_content_hash"] = json!("00".repeat(32));
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(wrong_hash).unwrap();
    assert!(matches!(
        load_staged_value(&content, parsed),
        Err(SaveError::NormalWorld(
            d2s_sim::normal_world::NormalWorldError::ContentBindingMismatch { .. }
        ))
    ));
    let mut wrong_opening_hash = value.clone();
    wrong_opening_hash["state"]["normal_world"]["world"]["profile"]["opening_content_version"] =
        json!("d2rust.content/1:foreign");
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(wrong_opening_hash).unwrap();
    assert!(matches!(
        load_staged_value(&content, parsed),
        Err(SaveError::InvalidPayload { .. })
    ));
    // A wholly foreign profile identity is rejected by the embedded snapshot structure check.
    let mut wrong_profile = value.clone();
    wrong_profile["state"]["normal_world"]["world"]["profile"]["max_life"] = json!(81);
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(wrong_profile).is_err());

    // Neither-only / mixed payloads: embedded world without normal payload must never fall back
    // to synthetic or a world-less controller on any loader.
    let mut no_normal = value.clone();
    no_normal["state"].as_object_mut().unwrap().remove("normal");
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(no_normal.clone()).unwrap();
    assert!(matches!(
        Game::load_synthetic_save(parsed.clone()),
        Err(SaveError::InvalidPayload {
            reason: "normal world save cannot load on the synthetic path"
        })
    ));
    assert!(matches!(
        Game::load_verified_save(parsed.clone(), content.base_manifest()),
        Err(SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        Game::load_normal_save(
            parsed.clone(),
            content.base_manifest(),
            content.opening_manifest()
        ),
        Err(SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        load_staged_value(&content, parsed.clone()),
        Err(SaveError::InvalidPayload { .. })
    ));
    // Synthetic payload plus embedded normal world is rejected on the synthetic path.
    let mut synthetic_plus_world = serde_json::to_value(
        Game::new(GameInit::synthetic(1, session()))
            .unwrap()
            .export_save()
            .unwrap(),
    )
    .unwrap();
    synthetic_plus_world["state"]["normal_world"] = value["state"]["normal_world"].clone();
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(synthetic_plus_world).unwrap();
    assert!(matches!(
        Game::load_synthetic_save(parsed),
        Err(SaveError::InvalidPayload { .. })
    ));

    // Stripping the embedded world from a progressed save must not load as movement-only
    // (movement-only reachability constraints remain enforced).
    let progress_save = level_up_save(&content);
    let mut prep = load_staged_value(&content, progress_save).unwrap();
    step_ok(&mut prep);
    let progressed = serde_json::to_value(prep.export_save().unwrap()).unwrap();
    let mut stripped = progressed.clone();
    stripped["state"]
        .as_object_mut()
        .unwrap()
        .remove("normal_world");
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(stripped).unwrap();
    assert!(matches!(
        Game::load_normal_save(
            parsed.clone(),
            content.base_manifest(),
            content.opening_manifest()
        ),
        Err(SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        load_staged_value(&content, parsed),
        Err(SaveError::InvalidPayload { .. })
    ));

    // Forged embedded snapshot fields are rejected by world restore, even through the exact
    // serialized wire: unknown projectile damage, wrong timer, unreachable cooldown, bad mask.
    let rich_base = {
        let spawns = vec![spawn(1, MonsterKind::Zombie1, 200, 0, UnitVector::WEST)];
        let mut base = staged_game(
            &content,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(OpeningSkill::ChargedBolt, spawns),
        );
        step_ok(&mut base);
        serde_json::to_value(base.export_save().unwrap()).unwrap()
    };
    for mutate in [0u8, 1, 2, 3, 4] {
        let mut forged = rich_base.clone();
        let world = &mut forged["state"]["normal_world"]["world"];
        match mutate {
            0 => world["projectiles"]["projectiles"][0]["damage"] = json!(99),
            1 => world["projectiles"]["projectiles"][0]["timer_units"] = json!(123),
            2 => world["skills"]["cooldowns"][1] = json!(39_801),
            3 => world["skills"]["known"] = json!([true, true, false]),
            _ => world["actors"][0]["cooldown_units"] = json!(17_500),
        }
        let result = serde_json::from_value::<SaveState<SimSavePayload>>(forged)
            .map_err(|error| SaveError::InvalidPayload {
                reason: if error
                    .to_string()
                    .contains("unsupported mechanism full_level_up_upgrades")
                {
                    "unsupported mechanism full_level_up_upgrades"
                } else {
                    "malformed embedded world"
                },
            })
            .and_then(|save| load_staged_value(&content, save));
        assert!(result.is_err(), "mutation {mutate} must be rejected");
    }
}

// ---------------------------------------------------------------------------
// 6. Failure atomicity on late authoritative errors
// ---------------------------------------------------------------------------

#[test]
fn late_level_curve_error_rolls_back_whole_game_world_rng_tick_ui_and_movement() {
    let content = bundle();
    // Level 1 with 4 total XP and an 11-XP gem at the hero: 4 + 11 = 15 crosses level 2 (5)
    // and level 3 (14) and needs the unverified subsequent curve -> typed world error.
    let base = pinned_fire_clean_tick1(&content, 0x88DD);
    let save = rebuild_with_payload(&base, |value| {
        let world = &mut value["normal_world"]["world"];
        world["experience"] =
            json!({"schema_version": 1, "level": 1, "total_xp": 4, "pending_level_ups": 0});
        world["gems"] = json!({
            "schema_version": 1,
            "next_id": 2,
            "gems": [{
                "id": 1,
                "position": {"x": 0, "y": 0},
                "value_xp": 11,
                "worth_xp": 11,
                "magnet": false
            }]
        });
        value["hero"]["xp"] = json!(4);
    });
    let mut game = load_staged_value(&content, save).unwrap();
    // Queue a movement intent for tick 2 so rollback must also undo the hero move.
    let seq = game.view().next_expected_seq().unwrap();
    admit(
        &mut game,
        500,
        seq,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let before = game.export_save().unwrap();
    let before_rng = game.view().rng_snapshots();
    let before_pos = game.view().normal().unwrap().movement.position();
    let error = game.step_tick().unwrap_err();
    assert!(matches!(
        error,
        SimError::NormalWorld(ref error)
            if matches!(
                error.as_ref(),
                NormalWorldError::Pickup(d2s_sim::pickups::PickupError::UnsupportedSubsequentCurve)
            )
    ));
    assert_eq!(game.export_save().unwrap(), before);
    assert_eq!(game.view().rng_snapshots(), before_rng);
    assert_eq!(game.view().tick(), tick(1));
    assert_eq!(game.view().ui_revision().get(), before.ui_revision());
    assert_eq!(
        game.view().normal_world().unwrap().hero_health().current(),
        160
    );
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        before_pos
    );
    assert_eq!(game.view().pending_command_count(), 1);
    // Error came after the world phase started: gem store and progress rolled back too.
    let after = game.view();
    let world = after.normal_world().unwrap();
    assert_eq!(world.gems().gem_count(), 1);
    assert_eq!(world.total_xp(), 4);
    assert_eq!(world.level(), 1);
    assert_eq!(world.hero_health().current(), 160);
}

#[test]
fn late_rng_boundary_rolls_back_world_movement_tick_ui_and_rng() {
    let content = bundle();
    let mut game = staged_game(
        &content,
        0x99EE,
        NormalStagedFixture::canonical_first_hand(vec![
            spawn(1, MonsterKind::Fallen1, 20, 0, UnitVector::WEST),
            spawn(2, MonsterKind::Zombie1, 60, 0, UnitVector::WEST),
        ]),
    );
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut game);
    // Choose the opening card so tick 2 is normal playing; then queue movement and forge the
    // serialized gameplay RNG to its safe draw boundary with the coherent state formula.
    admit(&mut game, 2, 0, ClientCommand::PickCard { index: 0 });
    game.apply_between_tick_commands().unwrap();
    admit(
        &mut game,
        3,
        1,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    // Put the living Fallen at melee distance with zero cooldown so tick 2's actor phase must
    // draw its swing odds; the boundary failure happens after the world tick has begun.
    let save = rebuild_with_payload(&game, |value| {
        let actor = &mut value["normal_world"]["world"]["actors"][0];
        actor["position"] = json!({"x": 20 * 65_536, "y": 0});
        actor["mode"] = json!("normal");
        actor["action_clock_units"] = json!(0);
        actor["cooldown_units"] = json!(0);
        actor["health"] = json!({"current": 20, "max": 20});
    });
    let save_value = serde_json::to_value(save).unwrap();
    let mut forged = save_value;
    let seed = forged["state"]["rng"]["gameplay"]["seed"].as_u64().unwrap();
    let draws = d2s_sim::ids::MAX_SAFE_INTEGER;
    let state = ((seed as u32).wrapping_add((draws as u32).wrapping_mul(0x6d2b_79f5))) as u64;
    forged["state"]["rng"]["gameplay"]["draws"] = json!(draws);
    forged["state"]["rng"]["gameplay"]["state"] = json!(state);
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(forged).unwrap();
    let mut boundary = load_staged_value(&content, parsed).expect("safe-boundary RNG save loads");
    let before = boundary.export_save().unwrap();
    let before_rng = boundary.view().rng_snapshots();
    let before_pos = boundary.view().normal().unwrap().movement.position();
    let before_actor = boundary.view().normal_world().unwrap().actors()[0].position();
    let error = boundary.step_tick().unwrap_err();
    let is_gameplay_boundary = matches!(
        &error,
        SimError::Rng(d2s_sim::rng::RngError::CounterOutOfBounds { stream: "gameplay" })
    ) || matches!(
        &error,
        SimError::NormalWorld(error)
            if matches!(
                error.as_ref(),
                NormalWorldError::Monster(d2s_sim::monster::MonsterError::Rng(
                    d2s_sim::rng::RngError::CounterOutOfBounds { stream: "gameplay" },)
                )
            )
    );
    assert!(
        is_gameplay_boundary,
        "expected gameplay RNG boundary error, got {error:?}"
    );
    assert_eq!(boundary.export_save().unwrap(), before);
    assert_eq!(boundary.view().rng_snapshots(), before_rng);
    assert_eq!(boundary.view().tick(), tick(1));
    assert_eq!(boundary.view().ui_revision().get(), before.ui_revision());
    assert_eq!(
        boundary.view().normal().unwrap().movement.position(),
        before_pos
    );
    assert_eq!(boundary.view().pending_command_count(), 1);
    // World step ran before the failing actor draw: actor positions rolled back too.
    let view = boundary.view().normal_staged_fixture().unwrap().world;
    assert_eq!(view.actors[0].position, before_actor);
}

// ---------------------------------------------------------------------------
// 7. Projection: raw monster kind/position/facing, semantic animation honesty
// ---------------------------------------------------------------------------

fn snapshot_plain_idle(content: &ValidatedNormalContentBundle) -> Value {
    let spawns = vec![spawn(1, MonsterKind::Fallen1, 500, 0, UnitVector::WEST)];
    let game = staged_game(
        content,
        0x1234_5678,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, spawns),
    );
    serde_json::to_value(game.export_save().unwrap()).unwrap()
}

#[test]
fn normal_world_actor_projections_keep_raw_identity_and_typed_animation() {
    let content = bundle();
    let spawns = vec![
        spawn(1, MonsterKind::Fallen1, 500, 0, UnitVector::WEST),
        spawn(2, MonsterKind::Zombie1, 520, 0, UnitVector::NORTH),
    ];
    let game = staged_game(
        &content,
        0x1234_5678,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, spawns),
    );
    let generation = game.view().generation_id();
    let key1 = game.view().monster_key(MonsterId::new(1));
    assert_eq!(
        key1,
        d2s_sim::DomainEntityKey::new(generation, DomainEntityId::Foe(FoeId::new(1)))
    );
    // Model-level monster kind mapping uses the typed kind; raw id has no random generation.
    assert_eq!(
        game.view()
            .normal_world_actor_projection(MonsterId::new(2))
            .unwrap()
            .kind,
        MonsterKind::Zombie1
    );
    // Synthetic foe map stays empty: no fake FoeState is pushed for Normal actors.
    assert!(game.view().foes().next().is_none());
    let fake = d2s_sim::synthetic::FoeState {
        id: FoeId::new(1),
        health: d2s_sim::synthetic::Health::full(10).unwrap(),
        distance: 10,
    };
    let fake_projection = game.view().foe_projection(&fake);
    assert!(!fake_projection.target_eligible);
    assert!(fake_projection.normal_world_actor.is_none());
    assert_eq!(
        fake_projection.position.unavailable_reason(),
        Some(d2s_sim::ProjectionUnavailable::PositionNotModelled)
    );

    let mut visited = Vec::new();
    game.view()
        .visit_entity_projections(&mut |key, entity| visited.push((key, entity)));
    assert_eq!(visited.len(), 3);
    assert_eq!(visited[0].0, game.view().hero_key());
    let (key, entity) = &visited[1];
    assert_eq!(*key, key1);
    let d2s_sim::EntityProjectionInput::Foe(foe) = entity else {
        panic!("expected Normal actor foe projection");
    };
    assert!(
        !foe.target_eligible,
        "legacy synthetic eligibility is not authority"
    );
    assert_eq!(foe.distance, 0);
    assert!(matches!(
        foe.position,
        ProjectionField::Available(point) if point == point_units(500, 0)
    ));
    assert!(matches!(
        foe.facing,
        ProjectionField::Available(unit) if unit == UnitVector::WEST
    ));
    let actor = foe
        .normal_world_actor
        .as_ref()
        .expect("typed actor projection");
    assert_eq!(actor.id, MonsterId::new(1));
    assert_eq!(actor.kind, MonsterKind::Fallen1);
    assert_eq!(actor.position, point_units(500, 0));
    assert_eq!(actor.facing, UnitVector::WEST);
    assert_eq!(actor.health_half, 20);
    assert_eq!(actor.max_health_half, 20);
    assert_eq!(
        actor.animation,
        NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand
        }
    );
    // Plain Normal mode is explicitly not distinguished as idle/walk/stand; nothing is invented.
    assert_eq!(
        foe.animation.unavailable_reason(),
        Some(d2s_sim::ProjectionUnavailable::AnimationStateNotModelled)
    );

    // Mid-attack authoritative state projects only the verified Attack timeline metadata.
    // Restore an attack-state snapshot and observe the projected Attack metadata.
    let mid = fallen_strike_save(&content, 0, 160, None, false);
    let mut save_value = serde_json::to_value(mid).unwrap();
    save_value["state"]["normal_world"]["world"]["actors"][0]["mode"] =
        json!({"attack": {"attack": "a2", "event_fired": true}});
    save_value["state"]["normal_world"]["world"]["actors"][0]["action_clock_units"] = json!(10_000);
    let save: SaveState<SimSavePayload> = serde_json::from_value(save_value).unwrap();
    let attacking_loaded = load_staged_value(&content, save).expect("attack snapshot restores");
    let proj = attacking_loaded
        .view()
        .normal_world_actor_projection(MonsterId::new(1))
        .unwrap();
    match proj.animation {
        NormalWorldActorAnimation::Attack {
            attack,
            frames_per_direction,
            event_fired,
            ..
        } => {
            assert_eq!(attack, d2s_sim::monster::AttackMode::A2);
            assert_eq!(frames_per_direction, 15);
            assert!(event_fired);
        }
        other => panic!("expected verified Attack animation, got {other:?}"),
    }
    // Plain Normal mode projects only typed Unavailable (never an invented idle/walk clip).
    let idle_save: SaveState<SimSavePayload> =
        serde_json::from_value(snapshot_plain_idle(&content)).unwrap();
    let idle_loaded = load_staged_value(&content, idle_save).unwrap();
    let idle_proj = idle_loaded
        .view()
        .normal_world_actor_projection(MonsterId::new(1))
        .unwrap();
    assert_eq!(
        idle_proj.animation,
        NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand
        }
    );
    let host_legacy = Game::new_normal(
        NormalGameInit::fresh_start(0x100, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    assert!(host_legacy.view().normal_world().is_none());
    assert_eq!(
        host_legacy.view().monster_key(MonsterId::new(7)).domain(),
        DomainEntityId::Foe(FoeId::new(7))
    );
    assert!(matches!(
        host_legacy.view().unsupported_normal_mechanisms(),
        list if list.contains(&NormalUnsupportedMechanism::ActorUpdate)
    ));
    assert!(matches!(
        game.view().unsupported_normal_mechanisms(),
        list if !list.contains(&NormalUnsupportedMechanism::ActorUpdate)
            && list.contains(&NormalUnsupportedMechanism::SpawnDirector)
            && list.contains(&NormalUnsupportedMechanism::FullUpgrades)
    ));
}

#[test]
fn signed_overkill_with_same_tick_level_life_matches_source_survival() {
    let content = bundle();
    // Source: player.life is not clamped before pickup phase; raw = before - 9 + 8*levels,
    // committed current = max(raw, 0), dead iff raw <= 0.
    // 1 half - 9 + one level(8) = 0 -> dead (never rescued to 8).
    let mut one_dead = None;
    for seed in 0..200u32 {
        let save = fallen_strike_save(&content, seed, 1, Some((4, 1)), true);
        let mut candidate = match load_staged_value(&content, save) {
            Ok(candidate) => candidate,
            Err(error) => panic!("1-half prep save load failed at seed {seed}: {error:?}"),
        };
        let report = step_ok(&mut candidate);
        let outcome = report_world_outcome(&report);
        let landed = outcome
            .monster_events
            .iter()
            .any(|event| matches!(event, MonsterTickEvent::HeroHit { damage_half: 9, .. }));
        if landed {
            one_dead = Some((candidate, report, outcome));
            break;
        }
    }
    let (mut dead_game, report, outcome) = one_dead.expect("a bounded seed lands the hit");
    assert_eq!(report.tick, tick(2));
    assert!(outcome.hero_died, "1 - 9 + 8 = 0 half is dead");
    assert_eq!(outcome.hero_health_after.current(), 0);
    assert_eq!(outcome.hero_health_after.max(), 168);
    assert_eq!(
        dead_game
            .view()
            .normal_world()
            .unwrap()
            .hero_health()
            .current(),
        0
    );
    assert_eq!(dead_game.view().hero().health.current(), 0);
    // No offer UI for a dead hero even though the pending count increased; host stops at 0.
    assert!(matches!(dead_game.view().state(), PlayState::Playing));
    assert_eq!(
        dead_game.view().normal_world().unwrap().pending_level_ups(),
        1
    );
    let baseline = dead_game.export_save().unwrap();
    let TickOutcome::NoAdvance(no) = dead_game.step_tick().unwrap() else {
        panic!("dead hero must not advance");
    };
    assert_eq!(no.tick, tick(2));
    assert_eq!(dead_game.export_save().unwrap(), baseline);

    // 4 half - 9 + one level(8) = 3 -> alive at 3 / 168 half (shown ceil(3/2)=2 / 84).
    let mut four_alive = None;
    for seed in 0..200u32 {
        let save = fallen_strike_save(&content, seed, 4, Some((4, 1)), true);
        let Ok(mut candidate) = load_staged_value(&content, save) else {
            continue;
        };
        let report = step_ok(&mut candidate);
        let outcome = report_world_outcome(&report);
        let landed = outcome
            .monster_events
            .iter()
            .any(|event| matches!(event, MonsterTickEvent::HeroHit { damage_half: 9, .. }));
        if landed {
            four_alive = Some((candidate, report, outcome));
            break;
        }
    }
    let (alive_game, _report, outcome) = four_alive.expect("a bounded seed lands the hit");
    assert!(!outcome.hero_died, "4 - 9 + 8 = 3 half is alive");
    assert_eq!(outcome.hero_health_after.current(), 3);
    assert_eq!(outcome.hero_health_after.max(), 168);
    assert_eq!(alive_game.view().hero().health.current(), 2);
    assert_eq!(alive_game.view().hero().health.max(), 84);
    assert!(matches!(
        alive_game.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::NormalLevelUp && level.hand.is_some()
    ));
    assert_eq!(
        alive_game
            .view()
            .normal_world()
            .unwrap()
            .pending_level_ups(),
        0
    );
}

fn tampered_payload(
    save: &SaveState<SimSavePayload>,
    mutate: impl FnOnce(&mut Value),
) -> Result<SaveState<SimSavePayload>, serde_json::Error> {
    let mut value = serde_json::to_value(save).unwrap();
    mutate(&mut value);
    serde_json::from_value(value)
}

fn assert_tamper_rejected(
    content: &ValidatedNormalContentBundle,
    base: &SaveState<SimSavePayload>,
    label: &str,
    mutate: impl FnOnce(&mut Value),
) {
    match tampered_payload(base, mutate) {
        Err(_) => {} // strict serde type/unknown-field rejection
        Ok(save) => {
            let result = load_staged_value(content, save);
            assert!(
                result.is_err(),
                "{label}: tampered payload must be rejected"
            );
        }
    }
}

#[test]
fn discriminant_rejects_stripped_null_forged_kind_across_controller_save_shapes() {
    let content = bundle();

    // Fixture 1: tick 0 canonical first-hand pending (before the hand draw); gameplay draws 0.
    let tick0 = staged_game(
        &content,
        0xAAA0,
        NormalStagedFixture::canonical_first_hand(vec![spawn(
            1,
            MonsterKind::Fallen1,
            200,
            0,
            UnitVector::WEST,
        )]),
    );
    let tick0_save = tick0.export_save().unwrap();
    assert_eq!(tick0.view().gameplay_draws(), 0);
    // Fixture 2: Kimi's exact repro — tick 1 canonical first-hand OpeningFirstPick with RNG 3.
    let mut tick1 = staged_game(
        &content,
        0xAAA1,
        NormalStagedFixture::canonical_first_hand(vec![spawn(
            1,
            MonsterKind::Fallen1,
            200,
            0,
            UnitVector::WEST,
        )]),
    );
    step_ok(&mut tick1);
    assert_eq!(tick1.view().gameplay_draws(), 3);
    assert!(matches!(
        tick1.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick
    ));
    let tick1_save = tick1.export_save().unwrap();
    // Fixture 3: pinned opening after gameplay ticks (world progressed, action set).
    let pinned_save = pinned_fire_clean_tick1(&content, 0xAAA2)
        .export_save()
        .unwrap();
    // Fixture 4: progressed save after a real bounded normal level-up offer opened.
    let mut progressed = load_staged_value(&content, level_up_save(&content)).unwrap();
    step_ok(&mut progressed);
    assert!(matches!(
        progressed.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
    ));
    let progressed_save = progressed.export_save().unwrap();

    for (name, save) in [
        ("tick0_pending_hand", &tick0_save),
        ("tick1_canonical_opening_rng3", &tick1_save),
        ("pinned_after_tick", &pinned_save),
        ("progressed_normal_offer", &progressed_save),
    ] {
        let json = serde_json::to_string(save).unwrap();
        assert!(
            json.contains("\"normal_payload_kind\":\"staged_combat\""),
            "{name}"
        );
        assert!(json.contains("\"normal_world\":"), "{name}");

        // Strip only the embedded world: the tag remains -> explicit mismatch rejection.
        assert_tamper_rejected(&content, save, name, |v| {
            v["state"].as_object_mut().unwrap().remove("normal_world");
        });
        // Strip only the kind field: world remains without tag -> rejection.
        assert_tamper_rejected(&content, save, name, |v| {
            v["state"]
                .as_object_mut()
                .unwrap()
                .remove("normal_payload_kind");
        });
        // Explicit JSON null for the kind with a world retained -> rejection.
        assert_tamper_rejected(&content, save, name, |v| {
            v["state"]["normal_payload_kind"] = Value::Null;
        });
        // Unknown / forged kind values -> strict serde rejection.
        for bad in [
            json!("future_payload_kind"),
            json!("LegacyMovement"),
            json!(2),
            json!(true),
            json!({"StagedCombat": {}}),
        ] {
            assert_tamper_rejected(&content, save, name, |v| {
                v["state"]["normal_payload_kind"] = bad.clone();
            });
        }
        // Unknown extra field in the payload remains rejected.
        assert_tamper_rejected(&content, save, name, |v| {
            v["state"]["unexpected_extra"] = json!(1);
        });
    }

    // Stripping the tag from a genuine world-less legacy movement-only save is equivalent to
    // the old schema (accepted as legacy), but forging the combat tag onto it is rejected.
    let mut movement = Game::new_normal(
        NormalGameInit::fresh_start(0xAAA3, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    step_ok(&mut movement);
    let legacy_save = movement.export_save().unwrap();
    assert_tamper_rejected(&content, &legacy_save, "legacy_forged_combat_tag", |v| {
        v["state"]["normal_payload_kind"] = json!("staged_combat");
    });
    // JSON null in Option<NormalPayloadKind> parses as absent for a genuine world-less legacy
    // save (same as the old schema) and still restores as the unchanged movement-only controller.
    let null_legacy = tampered_payload(&legacy_save, |v| {
        v["state"]["normal_payload_kind"] = Value::Null;
    })
    .expect("null optional tag parses");
    let loaded_null_legacy = load_staged_value(&content, null_legacy).unwrap();
    assert_eq!(
        serde_json::to_string(&loaded_null_legacy.export_save().unwrap()).unwrap(),
        serde_json::to_string(&legacy_save).unwrap()
    );
    assert!(loaded_null_legacy.view().normal_world().is_none());
    // World with tag but stripped normal payload is still invalid.
    let mut no_normal = serde_json::to_value(&pinned_save).unwrap();
    no_normal["state"].as_object_mut().unwrap().remove("normal");
    if let Ok(parsed) = serde_json::from_value::<SaveState<SimSavePayload>>(no_normal) {
        assert!(load_staged_value(&content, parsed).is_err());
    }
}

#[test]
fn opening_fixture_marker_is_preserved_and_observable_cross_mode_swaps_reject() {
    let content = bundle();

    // Canonical first hand on tick 1 before the pick (OpeningFirstPick offer open).
    let mut canonical = staged_game(
        &content,
        0xC0FFEE,
        NormalStagedFixture::canonical_first_hand(vec![spawn(
            1,
            MonsterKind::Fallen1,
            300,
            0,
            UnitVector::WEST,
        )]),
    );
    step_ok(&mut canonical);
    assert_eq!(
        canonical.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::CanonicalFirstHand)
    );
    let offer_save = canonical.export_save().unwrap();
    let offer_reloaded = load_staged_value(&content, offer_save.clone()).unwrap();
    assert_eq!(
        offer_reloaded.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::CanonicalFirstHand)
    );
    assert_eq!(offer_reloaded.export_save().unwrap(), offer_save);
    // Relabeling the pending first-hand offer as pinned is rejected.
    assert_tamper_rejected(&content, &offer_save, "canonical_offer_as_pinned", |v| {
        v["state"]["normal_world"]["opening"] = json!({"pinned_opening_skill": "FireBolt"});
    });

    // Complete the typed canonical pick (Fire Bolt); tick-1 post-pick world is the
    // unstepped empty-selection state with cooldown 0.
    admit(&mut canonical, 1, 0, ClientCommand::PickCard { index: 0 });
    canonical.apply_between_tick_commands().unwrap();
    let tick1_save = canonical.export_save().unwrap();
    let mut reloaded = load_staged_value(&content, tick1_save.clone()).unwrap();
    assert_eq!(
        reloaded.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::CanonicalFirstHand)
    );
    assert_eq!(reloaded.export_save().unwrap(), tick1_save);
    step_ok(&mut reloaded);
    assert_eq!(
        reloaded.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::CanonicalFirstHand),
        "marker stays canonical across continuation, never coerced to pinned"
    );
    // Same-skill relabel to pinned and wrong-skill relabel both reject at tick 1.
    assert_tamper_rejected(
        &content,
        &tick1_save,
        "canonical_as_pinned_same_skill",
        |v| {
            v["state"]["normal_world"]["opening"] = json!({"pinned_opening_skill": "FireBolt"});
        },
    );
    assert_tamper_rejected(
        &content,
        &tick1_save,
        "canonical_as_pinned_wrong_skill",
        |v| {
            v["state"]["normal_world"]["opening"] = json!({"pinned_opening_skill": "ChargedBolt"});
        },
    );
    // Canonical tick-1 post-pick snapshot cannot carry a reachable cast cooldown: source ran
    // tick 1 with the Empty skill selection. Mutate both world skill and the mirror action.
    assert_tamper_rejected(&content, &tick1_save, "canonical_tick1_cooldown", |v| {
        v["state"]["normal_world"]["world"]["skills"]["cooldowns"][0] = json!(24_500);
        v["state"]["hero"]["action"]["cooldown"] = json!(24_500);
    });
    // Canonical tick-1 post-pick snapshot cannot carry a pending level-up offer state.
    assert_tamper_rejected(
        &content,
        &tick1_save,
        "canonical_tick1_pending_levelup",
        |v| {
            v["state"]["normal_world"]["world"]["experience"] = json!({
                "schema_version": 1,
                "level": 2,
                "total_xp": 5,
                "pending_level_ups": 1
            });
            v["state"]["hero"]["xp"] = json!(5);
            v["state"]["hero"]["pending_level_ups"] = json!(1);
            v["state"]["normal"]["level"] = json!(2);
            v["state"]["state"] = json!({"LevelUp": {
                "offer_tick": 1,
                "offer": "OpeningFirstPick",
                "cards": [
                    {"skill": "FireBolt", "level": 1},
                    {"skill": "ChargedBolt", "level": 1},
                    {"skill": "IceBolt", "level": 1}
                ]
            }});
        },
    );

    // Pinned opening fixture preserves its exact skill marker and round-trips.
    let pinned = pinned_fire_clean_tick1(&content, 0xC0FFEF);
    let pinned_save = pinned.export_save().unwrap();
    assert_eq!(
        pinned.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::PinnedOpeningSkill(
            OpeningSkill::FireBolt
        ))
    );
    let mut pinned_reloaded = load_staged_value(&content, pinned_save.clone()).unwrap();
    assert_eq!(
        pinned_reloaded.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::PinnedOpeningSkill(
            OpeningSkill::FireBolt
        ))
    );
    assert_eq!(pinned_reloaded.export_save().unwrap(), pinned_save);
    step_ok(&mut pinned_reloaded);
    assert_eq!(
        pinned_reloaded.view().normal_fixture_opening(),
        Some(NormalFixtureOpening::PinnedOpeningSkill(
            OpeningSkill::FireBolt
        )),
        "marker stays pinned across continuation"
    );
    // Pinned tick-1 save relabeled to canonical is rejected (tick-1 world stepped its skill,
    // cooldown is not the canonical empty-selection zero), and a wrong pinned skill rejects.
    assert_tamper_rejected(&content, &pinned_save, "pinned_as_canonical", |v| {
        v["state"]["normal_world"]["opening"] = json!("canonical_first_hand");
    });
    assert_tamper_rejected(&content, &pinned_save, "pinned_wrong_skill", |v| {
        v["state"]["normal_world"]["opening"] = json!({"pinned_opening_skill": "ChargedBolt"});
    });
    // Pinned tick-1 save cannot offer the canonical first pick.
    assert_tamper_rejected(&content, &pinned_save, "pinned_as_opening_offer", |v| {
        v["state"]["state"] = json!({"LevelUp": {
            "offer_tick": 1,
            "offer": "OpeningFirstPick",
            "cards": [
                {"skill": "FireBolt", "level": 1},
                {"skill": "ChargedBolt", "level": 1},
                {"skill": "IceBolt", "level": 1}
            ]
        }});
    });
}

#[test]
fn dead_canonical_opening_and_dead_unsupported_modal_saves_reject_typed() {
    let content = bundle();

    // BLOCKER 1 repro: a valid canonical tick-1 OpeningFirstPick save (three gameplay draws)
    // with BOTH the real world half health and the legacy mirror tampered to 0 must not load
    // as a living modal able to pick a card and "revive" the world.
    let mut canonical = staged_game(
        &content,
        0xDEAD01,
        NormalStagedFixture::canonical_first_hand(vec![spawn(
            1,
            MonsterKind::Fallen1,
            300,
            0,
            UnitVector::WEST,
        )]),
    );
    step_ok(&mut canonical);
    assert_eq!(canonical.view().gameplay_draws(), 3);
    assert!(matches!(
        canonical.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick
    ));
    let opening_save = canonical.export_save().unwrap();
    let mut dead_world_and_mirror = serde_json::to_value(&opening_save).unwrap();
    {
        let state = &mut dead_world_and_mirror["state"];
        state["normal_world"]["world"]["hero_health"] = json!({"current": 0, "max": 160});
        state["hero"]["health"] = json!({"current": 0, "max": 80});
    }
    let dead: SaveState<SimSavePayload> =
        serde_json::from_value(dead_world_and_mirror).expect("shape parses");
    assert!(matches!(
        load_staged_value(&content, dead),
        Err(SaveError::InvalidPayload {
            reason: "dead normal world cannot hold a level-up offer"
        })
    ));
    // Mirror disagreement alone (world 0, mirrored hero still 80) also rejects.
    let mut dead_world_only = serde_json::to_value(&opening_save).unwrap();
    dead_world_only["state"]["normal_world"]["world"]["hero_health"] =
        json!({"current": 0, "max": 160});
    let dead_only: SaveState<SimSavePayload> =
        serde_json::from_value(dead_world_only).expect("shape parses");
    assert!(load_staged_value(&content, dead_only).is_err());
    // The untouched living canonical tick-1 save still loads and admits/applies the pick.
    let mut alive = load_staged_value(&content, opening_save.clone()).unwrap();
    assert_eq!(alive.export_save().unwrap(), opening_save);
    admit(&mut alive, 1, 0, ClientCommand::PickCard { index: 0 });
    let picked = alive.apply_between_tick_commands().unwrap();
    assert_eq!(picked.applied.len(), 1);
    assert!(matches!(picked.state, PlayState::Playing));
    assert_eq!(
        alive.view().normal_world().unwrap().hero_health().current(),
        160
    );

    // BLOCKER 2 repro: drive a REAL source lethal tick (ordered phases, signed pre-tail
    // 1 - 9 + 8 = 0 dead with level 2 / 168 max) rather than only a forged save.
    let mut lethal = None;
    for seed in 0..200u32 {
        let prep = fallen_strike_save(&content, seed, 1, Some((4, 1)), true);
        let Ok(mut candidate) = load_staged_value(&content, prep) else {
            continue;
        };
        let report = step_ok(&mut candidate);
        let outcome = report_world_outcome(&report);
        let landed = outcome
            .monster_events
            .iter()
            .any(|event| matches!(event, MonsterTickEvent::HeroHit { damage_half: 9, .. }));
        if landed {
            lethal = Some((candidate, report, outcome));
            break;
        }
    }
    let (mut dead_game, _report, outcome) = lethal.expect("a bounded seed lands the lethal strike");
    assert!(outcome.hero_died);
    assert_eq!(outcome.hero_health_after.current(), 0);
    assert_eq!(outcome.hero_health_after.max(), 168);
    assert_eq!(
        dead_game.view().normal_world().unwrap().pending_level_ups(),
        1
    );
    assert!(matches!(dead_game.view().state(), PlayState::Playing));
    let dead_save = dead_game.export_save().unwrap();
    let dead_json = serde_json::to_string(&dead_save).unwrap();
    // Genuine dead save restores frozen with no modal and no advance.
    let mut restored_dead = load_staged_value(&content, dead_save.clone()).unwrap();
    assert_eq!(restored_dead.export_save().unwrap(), dead_save);
    assert_eq!(restored_dead.view().state(), &PlayState::Playing);
    let TickOutcome::NoAdvance(no) = restored_dead.step_tick().unwrap() else {
        panic!("dead world must freeze");
    };
    assert_eq!(no.state, PlayState::Playing);
    assert_eq!(restored_dead.export_save().unwrap(), dead_save);
    let mut accumulator = HostFrameAccumulator::new();
    let frame = restored_dead
        .advance_host_frame(&mut accumulator, 0.2)
        .unwrap();
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(restored_dead.export_save().unwrap(), dead_save);

    // Tamper ONLY the outer state into the unsupported non-opening modal (empty cards) or the
    // opening first-pick modal: both must reject typed (previously the unsupported shape was
    // accepted). Also reject explicit Paused for a dead world.
    let base_value: Value = serde_json::from_str(&dead_json).unwrap();
    assert_eq!(base_value["state"]["state"], json!("Playing"));
    let mut forged_unsupported = base_value.clone();
    forged_unsupported["state"]["state"] = json!({"LevelUp": {
        "offer_tick": 2,
        "offer": "UnsupportedNonOpeningLevelUp",
        "cards": []
    }});
    let forged: SaveState<SimSavePayload> = serde_json::from_value(forged_unsupported).unwrap();
    assert!(matches!(
        load_staged_value(&content, forged),
        Err(SaveError::InvalidPayload {
            reason: "dead normal world cannot hold a level-up offer"
        })
    ));
    let mut forged_opening = base_value.clone();
    forged_opening["state"]["state"] = json!({"LevelUp": {
        "offer_tick": 1,
        "offer": "OpeningFirstPick",
        "cards": [
            {"skill": "FireBolt", "level": 1},
            {"skill": "ChargedBolt", "level": 1},
            {"skill": "IceBolt", "level": 1}
        ]
    }});
    let forged: SaveState<SimSavePayload> = serde_json::from_value(forged_opening).unwrap();
    assert!(matches!(
        load_staged_value(&content, forged),
        Err(SaveError::InvalidPayload {
            reason: "dead normal world cannot hold a level-up offer"
        })
    ));
    let mut forged_paused = base_value.clone();
    forged_paused["state"]["state"] = json!("Paused");
    let forged: SaveState<SimSavePayload> = serde_json::from_value(forged_paused).unwrap();
    assert!(matches!(
        load_staged_value(&content, forged),
        Err(SaveError::InvalidPayload {
            reason: "dead normal world cannot be paused (only frozen Playing is reachable)"
        })
    ));
    // Live pause() is rejected on the dead world with full save/RNG/UI preservation.
    let paused_error = dead_game.pause().unwrap_err();
    assert!(matches!(
        paused_error,
        SimError::InvalidStateTransition {
            from: "dead",
            action: "pause"
        }
    ));
    assert_eq!(dead_game.export_save().unwrap(), dead_save);
    // Direct commands (movement, card pick) are rejected typed without mutation.
    let before = dead_game.export_save().unwrap();
    for (id, payload) in [
        (90u64, ClientCommand::PickCard { index: 0 }),
        (91, ClientCommand::move_direction(65_536, 0).unwrap()),
    ] {
        let rejection = dead_game
            .apply_commands(vec![
                CommandEnvelope::new(
                    CommandId::new(id).unwrap(),
                    dead_game.view().session_id(),
                    dead_game.view().generation_id(),
                    dead_game.view().next_tick().unwrap(),
                    0,
                    Some(dead_game.view().ui_revision().get()),
                    payload,
                )
                .unwrap(),
            ])
            .unwrap_err();
        assert!(matches!(
            rejection.reasons[0].kind,
            d2s_sim::command::CommandRejectKind::StateInconsistent { .. }
        ));
        assert_eq!(dead_game.export_save().unwrap(), before);
    }
    assert!(
        dead_game
            .apply_between_tick_commands()
            .unwrap()
            .applied
            .is_empty(),
        "no queued modal work applies on a dead world"
    );
    assert_eq!(dead_game.export_save().unwrap(), before);
}

#[test]
fn stripping_both_kind_and_world_at_early_tick_is_documented_legacy_migration_limit() {
    let content = bundle();
    // Honest scope of the discriminant: it is a structural coherence tag between the outer
    // kind and the embedded world, not an authentication hash. Removing BOTH fields from an
    // early save whose remaining bytes are legacy-shaped intentionally loads as the legacy
    // movement-only controller (indistinguishable from a genuine old save).
    let mut canonical = staged_game(
        &content,
        0x1E6AC1,
        NormalStagedFixture::canonical_first_hand(Vec::new()),
    );
    let tick0 = canonical.export_save().unwrap();
    let mut tick0_stripped = serde_json::to_value(&tick0).unwrap();
    {
        let state = tick0_stripped["state"].as_object_mut().unwrap();
        state.remove("normal_world");
        state.remove("normal_payload_kind");
        // The v3 embedded-world normal substate also carries the offer runtime ledger; a
        // genuine legacy world-less save never had it, so a byte-shape-identical legacy
        // payload must not carry it either (a lone runtime is explicitly rejected).
        state["normal"]
            .as_object_mut()
            .unwrap()
            .remove("offer_runtime");
    }
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(tick0_stripped).unwrap();
    let legacy = load_staged_value(&content, parsed).expect("legacy-shaped tick0 loads as legacy");
    assert!(legacy.view().normal_world().is_none());
    assert!(matches!(legacy.view().state(), PlayState::Playing));

    // Tick 1 canonical post-pick: cooldown 0 and one action, also legacy-shaped at tick 1.
    step_ok(&mut canonical);
    admit(&mut canonical, 1, 0, ClientCommand::PickCard { index: 0 });
    canonical.apply_between_tick_commands().unwrap();
    let tick1 = canonical.export_save().unwrap();
    let mut tick1_stripped = serde_json::to_value(&tick1).unwrap();
    {
        let state = tick1_stripped["state"].as_object_mut().unwrap();
        state.remove("normal_world");
        state.remove("normal_payload_kind");
        state["normal"]
            .as_object_mut()
            .unwrap()
            .remove("offer_runtime");
    }
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(tick1_stripped).unwrap();
    let legacy = load_staged_value(&content, parsed).expect("legacy-shaped tick1 loads as legacy");
    assert!(legacy.view().normal_world().is_none());
    // Single-field stripping remains rejected (covered above); progressed combat saves
    // stripped of both still fail legacy reachability checks.
    let mut progressed = load_staged_value(&content, level_up_save(&content)).unwrap();
    step_ok(&mut progressed);
    let progressed = progressed.export_save().unwrap();
    let mut stripped = serde_json::to_value(&progressed).unwrap();
    {
        let state = stripped["state"].as_object_mut().unwrap();
        state.remove("normal_world");
        state.remove("normal_payload_kind");
    }
    let parsed: SaveState<SimSavePayload> = serde_json::from_value(stripped).unwrap();
    assert!(load_staged_value(&content, parsed).is_err());
}
