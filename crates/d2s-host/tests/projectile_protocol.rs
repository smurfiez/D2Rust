//! Authoritative Normal projectile presentation protocol v5 integration tests.
//!
//! Every projectile value here is produced by casting through the public
//! automatic Normal APIs (staged pinned opening + `step_tick` / session window),
//! then read back from the authoritative `GameView`/`NormalCombatWorld::view()`
//! and compared with the published presentation protocol entities.

use std::sync::OnceLock;

use d2s_client_api as api;
use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_host::{
    FALLEN1_ACTOR_VISUAL_ID, HERO_VISUAL_ID, NormalActorBoundary, NormalAnimationFacts,
    NormalController, NormalHostError, NormalSaveBundle, NormalSession, NormalStagedActorBoundary,
};
use d2s_sim as sim;
use d2s_sim::game::{Game, NormalGameInit, NormalStagedFixture};
use d2s_sim::ids::{FoeId, GenerationId, RunSeed, SessionId, Tick};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::normal_world::StagedSpawnRequest;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projectiles::{ExpiryReason, ProjectileEvent, ProjectileId};
use d2s_sim::projection::{
    DomainEntityId, DomainEntityKey, WorldDirection, WorldFacing, WorldPosition,
};
use d2s_sim::skill_casts::{SkillKind, SkillRules};

const SESSION: u64 = 42;
const SEED: u32 = 0x1234_5678;

fn runtime() -> &'static ValidatedNormalContentBundle {
    static RUNTIME: OnceLock<ValidatedNormalContentBundle> = OnceLock::new();
    RUNTIME.get_or_init(|| normal_static_content().expect("compiled-in normal runtime"))
}

fn sim_session() -> SessionId {
    SessionId::new(SESSION).expect("valid session")
}

fn spawn(id: u32, kind: MonsterKind, x: i32, y: i32, facing: WorldFacing) -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(id),
        kind,
        WorldPosition::from_units(x, y).expect("bounded staged point"),
        facing,
    )
}

fn firebolt_fixture(x: i32) -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(
        OpeningSkill::FireBolt,
        vec![spawn(1, MonsterKind::Fallen1, x, 0, WorldFacing::WEST)],
    )
}

fn firebolt_two_targets() -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(
        OpeningSkill::FireBolt,
        vec![
            spawn(1, MonsterKind::Fallen1, 100, 0, WorldFacing::WEST),
            spawn(2, MonsterKind::Fallen1, 300, 0, WorldFacing::WEST),
        ],
    )
}

fn charged_fixture(x: i32) -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(
        OpeningSkill::ChargedBolt,
        vec![spawn(1, MonsterKind::Fallen1, x, 0, WorldFacing::WEST)],
    )
}

fn ice_fixture() -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(
        OpeningSkill::IceBolt,
        vec![
            spawn(1, MonsterKind::Fallen1, 440, 0, WorldFacing::WEST),
            spawn(2, MonsterKind::Fallen1, 430, 100, WorldFacing::WEST),
        ],
    )
}

fn staged_game(generation: u32, fixture: NormalStagedFixture) -> Game {
    let content = runtime();
    Game::new_normal_staged(
        NormalGameInit::new(
            sim_session(),
            GenerationId::new(generation),
            RunSeed::new(SEED),
        ),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests")
}

fn staged_controller(generation: u32, fixture: NormalStagedFixture) -> NormalController {
    NormalController::from_game(staged_game(generation, fixture)).expect("fresh staged host")
}

fn step_host(host: &mut NormalController) -> sim::StepReport {
    match host.step_tick().expect("tick execution") {
        sim::TickOutcome::Stepped(report) => report,
        sim::TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
    }
}

fn staged_boundary(host: &NormalController) -> NormalStagedActorBoundary {
    match host.actor_boundary().expect("actor boundary") {
        NormalActorBoundary::StagedFixture(staged) => staged,
        NormalActorBoundary::NoActiveWorld => panic!("expected staged fixture boundary"),
    }
}

fn rules_for(host: &NormalController) -> SkillRules {
    host.view()
        .normal_world()
        .expect("active staged world")
        .rules()
        .clone()
}

fn expected_facing(direction: WorldDirection) -> api::Facing {
    let (x_raw, y_raw) = WorldFacing::from_turn(direction).raw_components();
    api::Facing::from_fixed(
        api::FixedCoord::from_raw(x_raw),
        api::FixedCoord::from_raw(y_raw),
    )
    .expect("authoritative turn yields bounded facing")
}

fn expected_timed_state(
    skill: SkillKind,
    direction: WorldDirection,
    tick: u64,
    lifetime: i64,
    elapsed: i64,
) -> api::ClientTimedProjectileState {
    let skill = match skill {
        SkillKind::FireBolt => api::TimedProjectileSkill::FireBolt,
        SkillKind::ChargedBolt => api::TimedProjectileSkill::ChargedBolt,
        SkillKind::IceBolt => api::TimedProjectileSkill::IceBolt,
    };
    let clock = i64::try_from(tick)
        .expect("tick fits i64")
        .checked_mul(sim::TIME_UNITS_PER_TICK)
        .expect("clock multiplication fits");
    api::ClientTimedProjectileState::new(skill, direction.raw(), clock, lifetime, elapsed)
        .expect("valid authoritative timed projectile state")
}

fn expected_appearance(skill: SkillKind) -> api::Appearance {
    let visual = match skill {
        SkillKind::FireBolt => api::VisualId::new(0x0301),
        SkillKind::ChargedBolt => api::VisualId::new(0x0302),
        SkillKind::IceBolt => api::VisualId::new(0x0303),
    };
    api::Appearance::new(visual, 1)
}

fn delta_body(frame: &api::PublishedFrame) -> &api::Delta {
    match frame.body() {
        api::FrameBody::Delta(delta) => delta,
        api::FrameBody::Keyframe(_) => panic!("expected delta frame"),
    }
}

fn keyframe_body(frame: &api::PublishedFrame) -> &api::Keyframe {
    match frame.body() {
        api::FrameBody::Keyframe(keyframe) => keyframe,
        api::FrameBody::Delta(_) => panic!("expected keyframe frame"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RawProjectileFact {
    id: ProjectileId,
    key: DomainEntityKey,
    skill: SkillKind,
    position: api::Position,
    facing: api::Facing,
    direction_turn: u16,
    lifetime_units: i64,
    elapsed_units: i64,
    life_units: i64,
    timer_units: i64,
    hits_remaining: u32,
    hit_ids: Vec<FoeId>,
    chill_units: i64,
    residual_x: u16,
    residual_y: u16,
    speed: u32,
    damage: u32,
    radius: sim::projection::WorldRadius,
}

fn raw_projectile_facts_from_view(view: &sim::GameView<'_>) -> Vec<RawProjectileFact> {
    let world = view.normal_world().expect("active world");
    let rules = world.rules();
    let world_view = view.normal_world_view().expect("world view");
    let mut out = Vec::new();
    for raw in world_view.projectiles {
        let key = view
            .projectile_key(raw.id)
            .expect("valid authoritative projectile key");
        let rule = rules.skill(raw.skill);
        let lifetime = rule.lifetime_units();
        assert!(lifetime > 0);
        assert!(raw.life_units > 0 && raw.life_units <= lifetime);
        let elapsed = lifetime - raw.life_units;
        assert_eq!(elapsed % sim::TIME_UNITS_PER_TICK, 0);
        assert!(elapsed > 0, "post-tick live projectile is never age zero");
        assert!(raw.hit_ids.windows(2).all(|pair| pair[0] < pair[1]));
        out.push(RawProjectileFact {
            id: raw.id,
            key,
            skill: raw.skill,
            position: api::Position::from_raw(raw.position.x.raw(), raw.position.y.raw()),
            facing: expected_facing(raw.direction),
            direction_turn: raw.direction.raw(),
            lifetime_units: lifetime,
            elapsed_units: elapsed,
            life_units: raw.life_units,
            timer_units: raw.timer_units,
            hits_remaining: raw.hits_remaining,
            hit_ids: raw.hit_ids,
            chill_units: raw.chill_units,
            residual_x: raw.residual_x,
            residual_y: raw.residual_y,
            speed: raw.speed_units_per_second,
            damage: raw.damage,
            radius: raw.radius,
        });
    }
    out
}

fn raw_projectile_facts(host: &NormalController) -> Vec<RawProjectileFact> {
    raw_projectile_facts_from_view(&host.view())
}

fn assert_entity_matches_raw(entity: &api::PresentationEntity, raw: &RawProjectileFact, tick: u64) {
    assert_eq!(entity.appearance, expected_appearance(raw.skill));
    assert_ne!(entity.appearance.visual, HERO_VISUAL_ID);
    assert_ne!(entity.appearance.visual, FALLEN1_ACTOR_VISUAL_ID);
    assert_eq!(entity.position, raw.position);
    assert_eq!(entity.facing, raw.facing);
    let expected = expected_timed_state(
        raw.skill,
        WorldDirection::from_raw(raw.direction_turn),
        tick,
        raw.lifetime_units,
        raw.elapsed_units,
    );
    assert_eq!(
        entity.animation,
        api::ClientAnimation::TimedProjectile(expected)
    );
    let api::ClientAnimation::TimedProjectile(state) = entity.animation else {
        panic!("projectile entity must carry TimedProjectile");
    };
    assert_eq!(
        state.remaining_units().unwrap() + state.elapsed_units,
        state.lifetime_units
    );
    assert_eq!(state.remaining_units().unwrap(), raw.life_units);
    assert_eq!(
        i128::from(state.lifetime_units),
        i128::from(raw.elapsed_units) + i128::from(raw.life_units)
    );
}

fn merged_entity(
    previous: &api::PresentationEntity,
    update: &api::EntityUpdate,
) -> api::PresentationEntity {
    let mut entity = previous.clone();
    if let Some(position) = update.position {
        entity.position = position;
    }
    if let Some(facing) = update.facing {
        entity.facing = facing;
    }
    if let Some(animation) = update.animation {
        entity.animation = animation;
    }
    if let Some(appearance) = update.appearance {
        entity.appearance = appearance;
    }
    entity
}

fn expired_events(report: &sim::StepReport) -> Vec<(ProjectileId, ExpiryReason)> {
    let mut out = Vec::new();
    for event in &report.events {
        if let sim::SimEvent::NormalWorldStep { outcome, .. } = event {
            for projectile_event in &outcome.projectile_events {
                if let ProjectileEvent::Expired(expired) = projectile_event {
                    out.push((expired.projectile_id, expired.reason));
                }
            }
        }
    }
    out
}

#[test]
fn firebolt_automatic_cast_exact_age_position_facing_and_hit_retire() {
    let mut host = staged_controller(3, firebolt_two_targets());
    let empty = NormalAnimationFacts::new();
    let rules = rules_for(&host);
    let lifetime = rules.fire_bolt().lifetime_units();
    let mut cursor = api::FrameCursor::new();

    // Tick 0 keyframe: hero + two actors only; publication/authority unchanged.
    let save0 = host.export_save().unwrap();
    let rng0 = host.view().rng_snapshots();
    let draws0 = host.view().gameplay_draws();
    let k0 = host.publish_frame(&empty).unwrap();
    assert!(k0.is_keyframe());
    assert_eq!(keyframe_body(&k0).entities.len(), 3);
    assert_eq!(host.export_save().unwrap(), save0);
    assert_eq!(host.view().rng_snapshots(), rng0);
    assert_eq!(host.view().gameplay_draws(), draws0);
    cursor.apply(k0).unwrap();

    // Tick 1: authoritative automatic Fire Bolt cast + post-spawn-tick update.
    let _report1 = step_host(&mut host);
    assert_eq!(host.view().tick(), Tick::new(1).unwrap());
    let raw1 = raw_projectile_facts(&host);
    assert_eq!(raw1.len(), 1, "one Fire Bolt live after spawn tick");
    let fire1 = raw1[0].clone();
    assert_eq!(fire1.skill, SkillKind::FireBolt);
    assert_eq!(fire1.life_units, lifetime - 1_000);
    assert_eq!(fire1.elapsed_units, 1_000, "completed spawn-tick phase");
    assert_eq!(fire1.hits_remaining, 1);
    assert!(fire1.hit_ids.is_empty());
    assert_eq!(fire1.chill_units, 0);
    assert_eq!(fire1.timer_units, -1_000);
    assert_eq!(fire1.key.domain(), DomainEntityId::Projectile(fire1.id));
    assert_ne!(
        fire1.key,
        host.view().foe_key(FoeId::new(1)),
        "Projectile(1) never aliases Foe(1)"
    );
    assert_eq!(
        fire1.facing,
        expected_facing(WorldDirection::from_raw(fire1.direction_turn))
    );

    let boundary = staged_boundary(&host);
    assert_eq!(boundary.projectiles.len(), 1);
    assert_eq!(boundary.world_projectile_count, 1);
    let item = &boundary.projectiles[0];
    assert_eq!(item.key, fire1.key);
    assert_eq!(item.id, fire1.id);
    assert_eq!(item.age_units, 1_000);
    assert_eq!(item.static_lifetime_units, lifetime);
    assert_eq!(item.life_units, fire1.life_units);
    assert_eq!(item.timer_units, fire1.timer_units);
    assert_eq!(item.hits_remaining, fire1.hits_remaining);
    assert_eq!(item.hit_ids, fire1.hit_ids);
    assert_eq!(item.chill_units, fire1.chill_units);
    assert_eq!(item.residual_x, fire1.residual_x);
    assert_eq!(item.residual_y, fire1.residual_y);
    assert_eq!(item.speed_units_per_second, fire1.speed);
    assert_eq!(item.damage, fire1.damage);
    assert_eq!(item.radius, fire1.radius);
    assert_eq!(item.position, fire1.position);
    assert_eq!(item.facing, fire1.facing);

    let save_before_publish = host.export_save().unwrap();
    let rng_before_publish = host.view().rng_snapshots();
    let f1 = host.publish_frame(&empty).unwrap();
    assert!(!f1.is_keyframe());
    assert_eq!(f1.header().schema, api::FRAME_SCHEMA_VERSION);
    let d1 = delta_body(&f1);
    assert_eq!(api::validate_delta_shape(f1.header(), d1), Ok(()));
    let spawn = d1
        .spawns
        .iter()
        .find(|entity| {
            entity.appearance.visual.get() == d2s_host::FIRE_BOLT_PROJECTILE_VISUAL_ID.get()
        })
        .expect("Fire Bolt spawn entity");
    assert_entity_matches_raw(spawn, &fire1, 1);
    let projectile_slot = spawn.id;
    assert_ne!(
        projectile_slot,
        api::PresentationEntityId::new(0, api::GenerationId::new(3))
    );
    assert!(projectile_slot.slot >= 2);
    assert_eq!(host.export_save().unwrap(), save_before_publish);
    assert_eq!(host.view().rng_snapshots(), rng_before_publish);
    cursor.apply(f1).unwrap();

    // Later live frames update exact position/facing/clock/elapsed, then the
    // hit retires the exact slot and never resurrects it.
    let mut saw_live_update = false;
    let mut retired = false;
    for _ in 2..=60 {
        let _ = step_host(&mut host);
        let save_after_step = host.export_save().unwrap();
        let tick = host.view().tick().get();
        let raw_now = raw_projectile_facts(&host);
        let frame = host.publish_frame(&empty).unwrap();
        assert_eq!(host.export_save().unwrap(), save_after_step);
        let delta = delta_body(&frame);
        assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
        if let Some(raw) = raw_now.first() {
            let update = delta
                .updates
                .iter()
                .find(|update| update.id == projectile_slot)
                .expect("live projectile update");
            let previous = cursor
                .entity(projectile_slot)
                .expect("cursor has projectile");
            let merged = merged_entity(previous, update);
            assert_entity_matches_raw(&merged, raw, tick);
            assert!(!delta.retired.contains(&projectile_slot));
            if raw.elapsed_units > 1_000 {
                saw_live_update = true;
            }
            cursor.apply(frame).unwrap();
        } else {
            assert!(delta.retired.contains(&projectile_slot));
            assert!(
                delta
                    .updates
                    .iter()
                    .all(|update| update.id != projectile_slot)
            );
            cursor.apply(frame).unwrap();
            assert!(cursor.entity(projectile_slot).is_none());
            retired = true;
            break;
        }
    }
    assert!(
        saw_live_update,
        "live projectile frames update age/position"
    );
    assert!(retired, "Fire Bolt hit retires the projectile");

    // After retraction the precise slot stays tombstoned: later authoritative
    // casts allocate fresh monotonic ids/slots and never reuse it.
    let mut next_proj_slot = None;
    let previous_max_id = fire1.id;
    for _ in 0..140 {
        let _ = step_host(&mut host);
        let tick = host.view().tick().get();
        let raw_now = raw_projectile_facts(&host);
        let frame = host.publish_frame(&empty).unwrap();
        let delta = delta_body(&frame);
        assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
        assert!(delta.spawns.iter().all(|e| e.id != projectile_slot));
        assert!(delta.updates.iter().all(|u| u.id != projectile_slot));
        assert!(!delta.retired.contains(&projectile_slot));
        for spawn_entity in &delta.spawns {
            if spawn_entity.appearance.visual.get()
                == d2s_host::FIRE_BOLT_PROJECTILE_VISUAL_ID.get()
            {
                assert_ne!(spawn_entity.id, projectile_slot);
                assert!(spawn_entity.id.slot > projectile_slot.slot);
                let raw = raw_now
                    .iter()
                    .find(|candidate| candidate.id > previous_max_id)
                    .expect("new cast has a fresh authoritative projectile id");
                assert!(raw.id > previous_max_id);
                assert_ne!(raw.key, fire1.key);
                assert_entity_matches_raw(spawn_entity, raw, tick);
                next_proj_slot = Some(spawn_entity.id);
            }
        }
        cursor.apply(frame).unwrap();
        if next_proj_slot.is_some() {
            break;
        }
    }
    let next_slot = next_proj_slot.expect("Fire Bolt recasts after recharge with a new slot");
    assert!(next_slot.slot > projectile_slot.slot);
}

#[test]
fn firebolt_close_target_spawn_step_hits_without_fabricated_live_frame() {
    // Find a target distance where the automatic cast resolves in its spawn
    // tick (already in collision range) so the authoritative view has no live
    // projectile and publication must not fabricate one.
    let empty = NormalAnimationFacts::new();
    let mut saw_immediate_hit = false;
    for distance in [1, 5, 10, 20, 30, 40, 50] {
        let mut host = staged_controller(3, firebolt_fixture(distance));
        let k0 = host.publish_frame(&empty).unwrap();
        let mut cursor = api::FrameCursor::new();
        cursor.apply(k0).unwrap();
        let report = step_host(&mut host);
        let world_outcome = report
            .events
            .iter()
            .find_map(|event| match event {
                sim::SimEvent::NormalWorldStep { outcome, .. } => Some((**outcome).clone()),
                _ => None,
            })
            .expect("world outcome");
        let raw = raw_projectile_facts(&host);
        if raw.is_empty() && !world_outcome.hits.is_empty() {
            let frame = host.publish_frame(&empty).unwrap();
            let delta = delta_body(&frame);
            assert!(
                delta
                    .spawns
                    .iter()
                    .all(|entity| entity.appearance.visual.get() != 0x0301),
                "no fabricated live projectile frame after same-tick hit"
            );
            assert!(
                delta
                    .updates
                    .iter()
                    .all(|update| cursor.entity(update.id).is_none()
                        || cursor.entity(update.id).unwrap().appearance.visual.get() != 0x0301)
            );
            assert_eq!(
                world_outcome
                    .hits
                    .iter()
                    .filter(|hit| hit.damage.skill == SkillKind::FireBolt)
                    .count(),
                1
            );
            assert!(
                cursor
                    .entities()
                    .all(|entity| entity.appearance.visual.get() != 0x0301)
            );
            saw_immediate_hit = true;
            break;
        }
    }
    assert!(
        saw_immediate_hit,
        "expected a close target consumed in the spawn tick"
    );
}

#[test]
fn charged_first_phase_five_distinct_projectiles_jitter_directions_and_hit_retire() {
    let mut host = staged_controller(4, charged_fixture(300));
    let empty = NormalAnimationFacts::new();
    let rules = rules_for(&host);
    let lifetime = rules.charged_bolt().lifetime_units();
    let mut cursor = api::FrameCursor::new();
    cursor.apply(host.publish_frame(&empty).unwrap()).unwrap();

    let report1 = step_host(&mut host);
    let outcome1 = report1
        .events
        .iter()
        .find_map(|event| match event {
            sim::SimEvent::NormalWorldStep { outcome, .. } => Some((**outcome).clone()),
            _ => None,
        })
        .expect("world outcome");
    let raw1 = raw_projectile_facts(&host);
    assert_eq!(raw1.len(), 5, "Charged Bolt first phase spawns five sparks");
    assert_eq!(outcome1.skill_phase.created.len(), 5);
    assert!(
        raw1.windows(2)
            .all(|pair| pair[0].id < pair[1].id && pair[0].key < pair[1].key)
    );
    let tick1_directions: Vec<u16> = raw1.iter().map(|raw| raw.direction_turn).collect();
    for (index, raw) in raw1.iter().enumerate() {
        assert_eq!(raw.skill, SkillKind::ChargedBolt);
        assert_eq!(raw.id, ProjectileId::new(index as u64 + 1));
        assert_eq!(raw.lifetime_units, lifetime);
        assert_eq!(raw.elapsed_units, 1_000);
        assert_eq!(raw.hits_remaining, 1);
        assert_eq!(raw.chill_units, 0);
        let jitter = outcome1
            .projectile_events
            .iter()
            .find_map(|event| match event {
                ProjectileEvent::Jitter(j) if j.projectile_id == raw.id => Some(j),
                _ => None,
            })
            .expect("spark jittered in spawn tick");
        assert_eq!(raw.direction_turn, jitter.direction.raw());
    }
    let boundary = staged_boundary(&host);
    assert_eq!(boundary.projectiles.len(), 5);
    assert_eq!(boundary.world_projectile_count, 5);
    let boundary_items = boundary.projectiles.clone();
    for (item, raw) in boundary_items.iter().zip(raw1.iter()) {
        assert_eq!(item.key, raw.key);
        assert_eq!(item.age_units, raw.elapsed_units);
        assert_eq!(item.life_units, raw.life_units);
        assert_eq!(item.timer_units, raw.timer_units);
        assert_eq!(item.direction.raw(), raw.direction_turn);
        assert_eq!(item.facing, raw.facing);
        assert_eq!(item.speed_units_per_second, raw.speed);
        assert_eq!(item.damage, raw.damage);
        assert_eq!(item.radius, raw.radius);
        assert_eq!(item.residual_x, raw.residual_x);
        assert_eq!(item.residual_y, raw.residual_y);
        assert_eq!(item.chill_units, raw.chill_units);
    }

    let f1 = host.publish_frame(&empty).unwrap();
    let d1 = delta_body(&f1);
    assert_eq!(api::validate_delta_shape(f1.header(), d1), Ok(()));
    let mut sorted_spawns: Vec<_> = d1
        .spawns
        .iter()
        .filter(|entity| {
            entity.appearance.visual.get() == d2s_host::CHARGED_BOLT_PROJECTILE_VISUAL_ID.get()
        })
        .cloned()
        .collect();
    sorted_spawns.sort_by_key(|entity| entity.id.slot);
    assert_eq!(sorted_spawns.len(), 5);
    for (entity, raw) in sorted_spawns.iter().zip(raw1.iter()) {
        assert_entity_matches_raw(entity, raw, 1);
    }
    assert!(
        sorted_spawns
            .windows(2)
            .all(|pair| pair[0].id.slot < pair[1].id.slot),
        "ascending ProjectileId keys allocate ascending presentation slots"
    );
    let projectile_slots: Vec<api::PresentationEntityId> =
        sorted_spawns.iter().map(|entity| entity.id).collect();
    cursor.apply(f1).unwrap();

    // Advance to tick 4: timer 2400 -> 1400 -> 400 -> reset 2400 jitter tick.
    let mut report4 = None;
    for tick in 2..=4 {
        let report = step_host(&mut host);
        if tick == 4 {
            report4 = Some(report);
        }
    }
    let outcome4 = report4
        .as_ref()
        .expect("tick 4 report")
        .events
        .iter()
        .find_map(|event| match event {
            sim::SimEvent::NormalWorldStep { outcome, .. } => Some((**outcome).clone()),
            _ => None,
        })
        .expect("tick 4 world outcome");
    let tick4 = host.view().tick().get();
    assert_eq!(tick4, 4);
    let raw4 = raw_projectile_facts(&host);
    assert_eq!(raw4.len(), 5);
    for raw in &raw4 {
        let jitter = outcome4
            .projectile_events
            .iter()
            .find_map(|event| match event {
                ProjectileEvent::Jitter(j) if j.projectile_id == raw.id => Some(j),
                _ => None,
            })
            .expect("spark jittered at tick 4");
        assert_eq!(
            raw.direction_turn,
            jitter.direction.raw(),
            "tick 4 raw direction is the authoritative jitter result"
        );
    }
    assert_ne!(
        raw4.iter()
            .map(|raw| raw.direction_turn)
            .collect::<Vec<_>>(),
        tick1_directions,
        "Charged jitter changed authoritative directions"
    );
    for (item, raw) in boundary_items.iter().zip(raw4.iter()) {
        assert_eq!(item.id, raw.id);
        assert_eq!(
            item.timer_units, raw.timer_units,
            "timer preserved at tick 4"
        );
        assert_eq!(item.timer_units, 2_400, "jitter timer reset at tick 4");
    }
    let f4 = host.publish_frame(&empty).unwrap();
    let d4 = delta_body(&f4);
    assert_eq!(api::validate_delta_shape(f4.header(), d4), Ok(()));
    assert!(d4.spawns.is_empty());
    assert!(d4.retired.is_empty());
    for (slot, raw) in projectile_slots.iter().zip(raw4.iter()) {
        let update = d4
            .updates
            .iter()
            .find(|update| update.id == *slot)
            .expect("tick 4 spark update");
        let previous = cursor.entity(*slot).expect("previous spark state");
        let merged = merged_entity(previous, update);
        assert_entity_matches_raw(&merged, raw, tick4);
        assert!(
            update.animation.is_some(),
            "elapsed age always changes per tick for TimedProjectile"
        );
    }
    cursor.apply(f4).unwrap();

    // Close target: observe hit-consumed expiry and exact slot retirement.
    let mut close = staged_controller(4, charged_fixture(20));
    let empty = NormalAnimationFacts::new();
    let mut close_cursor = api::FrameCursor::new();
    close_cursor
        .apply(close.publish_frame(&empty).unwrap())
        .unwrap();
    let mut hit_retired = false;
    let mut expired_ids = std::collections::BTreeSet::new();
    for _ in 1..=60 {
        let report = step_host(&mut close);
        let raw_now = raw_projectile_facts(&close);
        let tick = close.view().tick().get();
        let frame = close.publish_frame(&empty).unwrap();
        let delta = delta_body(&frame);
        assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
        let retired_now: Vec<_> = delta.retired.clone();
        for retired in &retired_now {
            assert!(
                expired_ids.insert(retired.slot),
                "retired projectile slot never retires twice"
            );
            assert!(close_cursor.entity(*retired).is_some());
        }
        for spawn_entity in &delta.spawns {
            assert!(close_cursor.entity(spawn_entity.id).is_none());
            assert!(!expired_ids.contains(&spawn_entity.id.slot));
        }
        for update in &delta.updates {
            if let Some(raw) = raw_now.iter().find(|raw| {
                let previous = close_cursor.entity(update.id);
                previous.is_some_and(|previous| {
                    let merged = merged_entity(previous, update);
                    merged.animation
                        == api::ClientAnimation::TimedProjectile(expected_timed_state(
                            raw.skill,
                            WorldDirection::from_raw(raw.direction_turn),
                            tick,
                            raw.lifetime_units,
                            raw.elapsed_units,
                        ))
                })
            }) {
                let previous = close_cursor.entity(update.id).expect("previous");
                let merged = merged_entity(previous, update);
                assert_entity_matches_raw(&merged, raw, tick);
            }
        }
        close_cursor.apply(frame).unwrap();
        if expired_events(&report)
            .iter()
            .any(|(_, reason)| *reason == ExpiryReason::HitConsumed)
        {
            hit_retired = true;
            break;
        }
    }
    assert!(hit_retired, "Charged hit consumes a spark");

    // Far target: a spark may miss and expire by lifetime, proving the
    // remaining-life/elapsed cross invariant holds for lifetime expiry too.
    let mut far = staged_controller(4, charged_fixture(550));
    let empty = NormalAnimationFacts::new();
    let mut far_cursor = api::FrameCursor::new();
    far_cursor
        .apply(far.publish_frame(&empty).unwrap())
        .unwrap();
    let mut saw_lifetime_expiry = false;
    let mut far_retired_slots = std::collections::BTreeSet::new();
    for _ in 1..=120 {
        let report = step_host(&mut far);
        let raw = raw_projectile_facts(&far);
        for item in &raw {
            assert_eq!(item.life_units + item.elapsed_units, item.lifetime_units);
            assert!(item.life_units > 0);
            assert_eq!(item.elapsed_units % sim::TIME_UNITS_PER_TICK, 0);
        }
        for (pid, reason) in expired_events(&report) {
            if reason == ExpiryReason::Lifetime {
                saw_lifetime_expiry = true;
                let _ = pid;
            }
        }
        let frame = far.publish_frame(&empty).unwrap();
        let delta = delta_body(&frame);
        assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
        for retired in &delta.retired {
            assert!(far_retired_slots.insert(retired.slot));
            assert!(far_cursor.entity(*retired).is_some());
        }
        for spawn_entity in &delta.spawns {
            assert!(!far_retired_slots.contains(&spawn_entity.id.slot));
        }
        far_cursor.apply(frame).unwrap();
        if saw_lifetime_expiry && raw.len() < 5 {
            break;
        }
    }
    assert!(
        saw_lifetime_expiry,
        "a far Charged spark expires by its authoritative lifetime"
    );
}

#[test]
fn ice_pierce_history_hits_remaining_and_expiry_cross_invariant() {
    let mut host = staged_controller(5, ice_fixture());
    let empty = NormalAnimationFacts::new();
    let rules = rules_for(&host);
    let lifetime = rules.ice_bolt().lifetime_units();
    let mut cursor = api::FrameCursor::new();
    cursor.apply(host.publish_frame(&empty).unwrap()).unwrap();

    let _ = step_host(&mut host);
    let raw1 = raw_projectile_facts(&host);
    assert_eq!(raw1.len(), 1);
    let first = raw1[0].clone();
    assert_eq!(first.skill, SkillKind::IceBolt);
    assert_eq!(first.lifetime_units, lifetime);
    assert_eq!(first.hits_remaining, 2);
    assert!(first.hit_ids.is_empty());
    assert_eq!(first.chill_units, 36_000);
    assert_eq!(first.elapsed_units, 1_000);
    let boundary = staged_boundary(&host);
    assert_eq!(boundary.projectiles.len(), 1);
    assert_eq!(boundary.projectiles[0].hits_remaining, 2);
    assert_eq!(boundary.projectiles[0].chill_units, 36_000);
    assert_eq!(boundary.projectiles[0].jitter, None);

    let f1 = host.publish_frame(&empty).unwrap();
    let d1 = delta_body(&f1);
    let spawn = d1
        .spawns
        .iter()
        .find(|entity| {
            entity.appearance.visual.get() == d2s_host::ICE_BOLT_PROJECTILE_VISUAL_ID.get()
        })
        .expect("Ice Bolt spawn");
    assert_entity_matches_raw(spawn, &first, 1);
    let ice_slot = spawn.id;
    cursor.apply(f1).unwrap();

    let mut saw_first_pierce = false;
    let mut saw_first_expiry = false;
    let mut first_retired_slot = false;
    let mut saw_second_cast = false;
    let mut saw_second_expiry = false;
    let mut expired_ids = std::collections::BTreeSet::new();
    let mut second_slot: Option<api::PresentationEntityId> = None;
    let mut second_id: Option<ProjectileId> = None;
    for _ in 2..=180 {
        let report = step_host(&mut host);
        let raw = raw_projectile_facts(&host);
        let tick = host.view().tick().get();
        for item in &raw {
            assert_eq!(item.life_units + item.elapsed_units, item.lifetime_units);
            assert_eq!(item.lifetime_units, lifetime);
            assert!(item.life_units > 0);
            assert!(item.elapsed_units > 0);
        }
        if let Some(item) = raw.iter().find(|item| item.id == first.id)
            && !item.hit_ids.is_empty()
        {
            assert_eq!(item.hits_remaining, 1);
            assert_eq!(item.hit_ids, vec![FoeId::new(1)]);
            saw_first_pierce = true;
            let boundary = staged_boundary(&host);
            let host_item = boundary
                .projectiles
                .iter()
                .find(|candidate| candidate.id == first.id)
                .expect("pierced Ice Bolt still live");
            assert_eq!(host_item.hits_remaining, 1);
            assert_eq!(host_item.hit_ids, vec![FoeId::new(1)]);
            assert_eq!(host_item.chill_units, 36_000);
        }
        for (pid, reason) in expired_events(&report) {
            if pid == first.id {
                assert!(
                    expired_ids.insert(pid),
                    "projectile id expires at most once"
                );
                saw_first_expiry = true;
                assert!(matches!(
                    reason,
                    ExpiryReason::HitConsumed | ExpiryReason::Lifetime
                ));
            }
            if Some(pid) == second_id {
                assert!(expired_ids.insert(pid));
                saw_second_expiry = true;
            }
        }
        let frame = host.publish_frame(&empty).unwrap();
        let delta = delta_body(&frame);
        assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
        if let Some(item) = raw.iter().find(|item| item.id == first.id) {
            let update = delta
                .updates
                .iter()
                .find(|update| update.id == ice_slot)
                .expect("ice update");
            let previous = cursor.entity(ice_slot).expect("previous ice state");
            let merged = merged_entity(previous, update);
            assert_entity_matches_raw(&merged, item, tick);
            assert!(!delta.retired.contains(&ice_slot));
        } else if !first_retired_slot {
            assert!(
                delta.retired.contains(&ice_slot),
                "expired Ice Bolt retires its slot"
            );
            first_retired_slot = true;
        }
        for spawn_entity in &delta.spawns {
            if spawn_entity.appearance.visual.get() == d2s_host::ICE_BOLT_PROJECTILE_VISUAL_ID.get()
            {
                assert_ne!(spawn_entity.id, ice_slot);
                assert!(spawn_entity.id.slot > ice_slot.slot);
                let raw_spawn = raw
                    .iter()
                    .find(|item| item.id != first.id)
                    .expect("second Ice Bolt live");
                assert_entity_matches_raw(spawn_entity, raw_spawn, tick);
                if second_slot.is_none() {
                    saw_second_cast = true;
                    second_slot = Some(spawn_entity.id);
                    second_id = Some(raw_spawn.id);
                    assert!(raw_spawn.id > first.id);
                    assert_ne!(raw_spawn.key, first.key);
                }
            }
        }
        if let Some(item) = raw.iter().find(|item| item.id != first.id) {
            if second_id.is_none() {
                saw_second_cast = true;
                second_id = Some(item.id);
            } else {
                assert_eq!(Some(item.id), second_id);
            }
        }
        cursor.apply(frame).unwrap();
        if saw_first_pierce
            && saw_first_expiry
            && first_retired_slot
            && saw_second_cast
            && saw_second_expiry
            && raw.is_empty()
            && let Some(slot) = second_slot
        {
            assert!(cursor.entity(slot).is_none());
            break;
        }
    }
    assert!(saw_first_pierce, "Ice Bolt pierced first target once");
    assert!(saw_first_expiry, "first Ice Bolt expired");
    assert!(saw_second_cast, "Ice Bolt recast after recharge");
    assert!(saw_second_expiry, "second Ice Bolt expired");
    let second_slot = second_slot.expect("second slot observed");
    assert_ne!(second_slot, ice_slot);
}

#[test]
fn paused_charged_save_resume_preserves_age_slots_and_first_keyframe_identity() {
    let mut host = staged_controller(6, charged_fixture(300));
    let empty = NormalAnimationFacts::new();
    let mut cursor = api::FrameCursor::new();
    cursor.apply(host.publish_frame(&empty).unwrap()).unwrap();
    let _ = step_host(&mut host);
    let raw_before = raw_projectile_facts(&host);
    assert_eq!(raw_before.len(), 5);
    let k1 = host.publish_frame(&empty).unwrap();
    let d1 = delta_body(&k1);
    let mut live_slots: Vec<api::PresentationEntityId> = d1
        .spawns
        .iter()
        .filter(|entity| entity.appearance.visual.get() == 0x0302)
        .map(|entity| entity.id)
        .collect();
    live_slots.sort_by_key(|id| id.slot);
    assert_eq!(live_slots.len(), 5);
    cursor.apply(k1).unwrap();

    // Pause mid-flight: authoritative tick/age must not advance or reset.
    host.pause().unwrap();
    match host.step_tick().unwrap() {
        sim::TickOutcome::NoAdvance(_) => {}
        other => panic!("paused controller advanced: {other:?}"),
    }
    let raw_paused = raw_projectile_facts(&host);
    assert_eq!(raw_paused, raw_before, "pause preserves exact flight state");
    let paused_before_publish = host.export_save().unwrap();
    let rng_paused = host.view().rng_snapshots();
    let paused_frame = host.publish_frame(&empty).unwrap();
    let paused_delta = delta_body(&paused_frame);
    assert_eq!(
        api::validate_delta_shape(paused_frame.header(), paused_delta),
        Ok(())
    );
    assert!(
        paused_delta
            .updates
            .iter()
            .all(|update| !live_slots.contains(&update.id) || update.animation.is_none())
    );
    assert!(
        paused_delta
            .spawns
            .iter()
            .all(|entity| entity.appearance.visual.get() != 0x0302)
    );
    cursor.apply(paused_frame).unwrap();
    for (slot, raw) in live_slots.iter().zip(raw_paused.iter()) {
        let entity = cursor
            .entity(*slot)
            .expect("projectile still live in cursor");
        assert_eq!(
            entity.animation,
            api::ClientAnimation::TimedProjectile(expected_timed_state(
                raw.skill,
                WorldDirection::from_raw(raw.direction_turn),
                1,
                raw.lifetime_units,
                raw.elapsed_units,
            ))
        );
    }
    assert_eq!(host.export_save().unwrap(), paused_before_publish);
    assert_eq!(host.view().rng_snapshots(), rng_paused);

    // Export + resume while paused: live projectile mappings, next-slot nonce,
    // positions and elapsed lifetime travel exactly; saved+1 first keyframe is
    // identical and requires no missing-projectile substitution.
    let bundle = host.export_save_bundle().unwrap();
    let saved_pair = bundle.presentation().clone();
    let saved_live = saved_pair.projection.live.clone();
    assert_eq!(
        saved_live
            .iter()
            .filter(|(key, _)| matches!(key.domain(), DomainEntityId::Projectile(_)))
            .count(),
        5
    );
    let saved_next_slot = saved_pair.projection.next_slot;
    let saved_seq = saved_pair.publisher.snapshot.seq;
    // Direct resumed model load (no cursor) accepts the same consistent staged
    // save without missing-projectile substitution.
    let direct_bundle = host.export_save_bundle().unwrap();
    let loaded_direct = NormalController::load_normal_staged_save(
        direct_bundle,
        runtime().base_manifest(),
        runtime().opening_manifest(),
        runtime().encounter_manifest(),
    )
    .expect("direct staged resume accepts consistent live projectiles");
    assert_eq!(loaded_direct.inspect().unwrap(), host.inspect().unwrap());
    let mut resumed_cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_staged_save_resuming_cursor(
        bundle,
        &mut resumed_cursor,
        runtime().base_manifest(),
        runtime().opening_manifest(),
        runtime().encounter_manifest(),
    )
    .unwrap();
    assert!(resumed_cursor.needs_keyframe());
    assert_eq!(resumed_cursor.fence_snapshot().unwrap().seq, saved_seq);
    assert_eq!(
        loaded.inspect().unwrap(),
        host.inspect().unwrap(),
        "resumed authority/world view matches source exactly"
    );
    assert_eq!(
        loaded
            .view()
            .normal_world()
            .unwrap()
            .projectiles()
            .next_id(),
        host.view().normal_world().unwrap().projectiles().next_id(),
        "next authoritative projectile id nonce is preserved across resume"
    );
    let resumed_kf = loaded.publish_frame(&empty).unwrap();
    assert!(resumed_kf.is_keyframe());
    assert_eq!(resumed_kf.snapshot().seq, saved_seq + 1);
    assert_eq!(resumed_kf.header().schema, api::FRAME_SCHEMA_VERSION);
    assert_eq!(loaded.publisher().next_sequence().unwrap(), saved_seq + 2);
    let kf = keyframe_body(&resumed_kf).clone();
    let resumed_slots: Vec<api::PresentationEntityId> =
        kf.entities.iter().map(|entity| entity.id).collect();
    let saved_publisher_slots: Vec<api::PresentationEntityId> =
        saved_pair.publisher.entities.iter().map(|e| e.id).collect();
    assert_eq!(resumed_slots, saved_publisher_slots);
    let loaded_checkpoint = loaded.export_presentation_checkpoint().unwrap();
    assert_eq!(loaded_checkpoint.projection.next_slot, saved_next_slot);
    assert_eq!(loaded_checkpoint.projection.live, saved_live);
    assert_eq!(
        loaded_checkpoint.publisher.entities,
        saved_pair.publisher.entities
    );
    assert_eq!(
        loaded_checkpoint.publisher.used_slots,
        saved_pair.publisher.used_slots
    );
    assert_eq!(resumed_kf.snapshot().seq, saved_seq + 1);
    for (slot, raw) in live_slots.iter().zip(raw_paused.iter()) {
        let entity = kf
            .entities
            .iter()
            .find(|entity| entity.id == *slot)
            .expect("resumed keyframe keeps projectile id/slot");
        assert_entity_matches_raw(entity, raw, 1);
    }
    let receipt = resumed_cursor.apply(resumed_kf).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(resumed_cursor.entity_count(), kf.entities.len());

    // Resume both hosts in lockstep; age advances by exactly one tick's 1,000
    // units from the paused age (never reset to zero) and deltas update the
    // same projectile slots.
    host.resume().unwrap();
    let source_report = step_host(&mut host);
    loaded.resume().unwrap();
    let loaded_report = step_host(&mut loaded);
    assert_eq!(source_report, loaded_report);
    assert_eq!(host.export_save().unwrap(), loaded.export_save().unwrap());
    let raw_after = raw_projectile_facts(&host);
    assert_eq!(raw_after.len(), 5);
    for (before, after) in raw_paused.iter().zip(raw_after.iter()) {
        assert_eq!(after.id, before.id);
        assert_eq!(after.elapsed_units, before.elapsed_units + 1_000);
        assert_eq!(after.life_units, before.life_units - 1_000);
    }
    let next_source = host.publish_frame(&empty).unwrap();
    let next_loaded = loaded.publish_frame(&empty).unwrap();
    // Sequence numbers legitimately differ (+1 forced fresh keyframe on the
    // resumed stream versus a plain delta on the source); the authoritative
    // delta content must be identical.
    let next_source_delta = delta_body(&next_source);
    let next_delta = delta_body(&next_loaded);
    assert_eq!(
        api::validate_delta_shape(next_loaded.header(), next_delta),
        Ok(())
    );
    assert_eq!(next_source_delta.spawns, next_delta.spawns);
    assert_eq!(next_source_delta.retired, next_delta.retired);
    assert_eq!(next_source_delta.updates, next_delta.updates);
    assert_eq!(next_loaded.snapshot().seq, saved_seq + 2);
    for (slot, raw) in live_slots.iter().zip(raw_after.iter()) {
        let update = next_delta
            .updates
            .iter()
            .find(|update| update.id == *slot)
            .expect("resumed delta updates live projectile");
        let previous = resumed_cursor
            .entity(*slot)
            .expect("cursor has projectile before update");
        let merged = merged_entity(previous, update);
        assert_entity_matches_raw(&merged, raw, 2);
        assert!(update.animation.is_some());
    }
    resumed_cursor.apply(next_loaded).unwrap();
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, saved_seq + 2);
}

#[test]
fn forged_missing_and_bad_projectile_bindings_reject_atomically_before_mutation() {
    let mut host = staged_controller(7, firebolt_fixture(300));
    let empty = NormalAnimationFacts::new();
    let mut cursor = api::FrameCursor::new();
    let k0 = host.publish_frame(&empty).unwrap();
    let _ = step_host(&mut host);
    let tick = host.view().tick().get();
    let k1 = host.publish_frame(&empty).unwrap();
    let spawn = delta_body(&k1)
        .spawns
        .iter()
        .find(|entity| entity.appearance.visual.get() == 0x0301)
        .expect("firebolt spawn")
        .clone();
    let projectile_slot = spawn.id;
    let raw = raw_projectile_facts(&host);
    assert_eq!(raw.len(), 1);
    assert_entity_matches_raw(&spawn, &raw[0], tick);
    let projectile_key = raw[0].key;
    let hero_key = host.view().hero_key();
    let actor_key = host.view().monster_key(MonsterId::new(1));
    cursor.apply(k0).unwrap();
    cursor.apply(k1).unwrap();
    let good_bundle = host.export_save_bundle().unwrap();
    let good_pair = good_bundle.presentation().clone();
    let good_save = good_bundle.save().clone();
    let good_live = good_pair.projection.live.clone();

    // A genuine consistent bundle restores successfully.
    let mut probe_cursor = api::FrameCursor::new();
    let probe_loaded = NormalController::load_normal_staged_save_resuming_cursor(
        good_bundle,
        &mut probe_cursor,
        runtime().base_manifest(),
        runtime().opening_manifest(),
        runtime().encounter_manifest(),
    )
    .unwrap();
    assert_eq!(probe_loaded.inspect().unwrap(), host.inspect().unwrap());

    let cursor_state = snapshot_cursor(&cursor);

    // (a) Missing currently-live projectile mapping (old-style snapshot).
    let mut pub_missing = good_pair.publisher.clone();
    let mut proj_missing = good_pair.projection.clone();
    pub_missing
        .entities
        .retain(|entity| entity.id != projectile_slot);
    proj_missing
        .presentation
        .retain(|entity| entity.id != projectile_slot);
    proj_missing.live.retain(|(key, _)| *key != projectile_key);
    assert!(proj_missing.live.iter().any(|(key, _)| *key == actor_key));
    let missing_pair = api::PresentationResumeCheckpoint::new(pub_missing, proj_missing).unwrap();
    let missing_bundle = d2s_host::NormalSaveBundle::new(good_save.clone(), missing_pair).unwrap();
    let expected_missing = NormalHostError::LiveProjectileMissing {
        expected: projectile_key,
    };
    assert_eq!(
        NormalController::load_normal_staged_save(
            missing_bundle.clone(),
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_missing
    );
    assert_eq!(
        NormalController::load_normal_staged_save_resuming_cursor(
            missing_bundle,
            &mut cursor,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_missing
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // (b) Forged unknown projectile key.
    let forged_key = host.view().projectile_key(ProjectileId::new(99)).unwrap();
    let mut proj_forged = good_pair.projection.clone();
    for (key, _) in &mut proj_forged.live {
        if *key == projectile_key {
            *key = forged_key;
        }
    }
    proj_forged.live.sort_by_key(|(key, _)| *key);
    let forged_pair =
        api::PresentationResumeCheckpoint::new(good_pair.publisher.clone(), proj_forged).unwrap();
    let forged_bundle = d2s_host::NormalSaveBundle::new(good_save.clone(), forged_pair).unwrap();
    let expected_unknown = NormalHostError::UnknownLiveProjectile { found: forged_key };
    assert_eq!(
        NormalController::load_normal_staged_save(
            forged_bundle.clone(),
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_unknown
    );
    assert_eq!(
        NormalController::load_normal_staged_save_resuming_cursor(
            forged_bundle,
            &mut cursor,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_unknown
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // (c) Wrong-kind appearance: projectile key mapped to actor appearance.
    let mut pub_wrong = good_pair.publisher.clone();
    let mut proj_wrong = good_pair.projection.clone();
    for entity in &mut pub_wrong.entities {
        if entity.id == projectile_slot {
            entity.appearance = api::Appearance::new(FALLEN1_ACTOR_VISUAL_ID, 1);
        }
    }
    for entity in &mut proj_wrong.presentation {
        if entity.id == projectile_slot {
            entity.appearance = api::Appearance::new(FALLEN1_ACTOR_VISUAL_ID, 1);
        }
    }
    let wrong_pair = api::PresentationResumeCheckpoint::new(pub_wrong, proj_wrong).unwrap();
    let wrong_bundle = d2s_host::NormalSaveBundle::new(good_save.clone(), wrong_pair).unwrap();
    let expected_identity = NormalHostError::LiveEntityIdentityMismatch {
        key: projectile_key,
        expected: expected_appearance(SkillKind::FireBolt),
        found: api::Appearance::new(FALLEN1_ACTOR_VISUAL_ID, 1),
    };
    assert_eq!(
        NormalController::load_normal_staged_save(
            wrong_bundle.clone(),
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_identity
    );
    assert_eq!(
        NormalController::load_normal_staged_save_resuming_cursor(
            wrong_bundle,
            &mut cursor,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_identity
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // (d) Forged but canonically valid timing (clock off by one tick).
    let raw0 = raw[0].clone();
    let tampered = api::ClientAnimation::TimedProjectile(
        api::ClientTimedProjectileState::new(
            api::TimedProjectileSkill::FireBolt,
            raw0.direction_turn,
            2_000,
            raw0.lifetime_units,
            raw0.elapsed_units,
        )
        .unwrap(),
    );
    let mut pub_time = good_pair.publisher.clone();
    let mut proj_time = good_pair.projection.clone();
    for entity in &mut pub_time.entities {
        if entity.id == projectile_slot {
            entity.animation = tampered;
        }
    }
    for entity in &mut proj_time.presentation {
        if entity.id == projectile_slot {
            entity.animation = tampered;
        }
    }
    let time_pair = api::PresentationResumeCheckpoint::new(pub_time, proj_time).unwrap();
    let time_bundle = d2s_host::NormalSaveBundle::new(good_save.clone(), time_pair).unwrap();
    let time_error = NormalController::load_normal_staged_save(
        time_bundle,
        runtime().base_manifest(),
        runtime().opening_manifest(),
        runtime().encounter_manifest(),
    )
    .unwrap_err();
    assert!(
        matches!(
            time_error,
            NormalHostError::LiveProjectileTimingMismatch { key, .. } if key == projectile_key
        ),
        "expected typed projectile timing mismatch, got {time_error:?}"
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // (e) Wrong generation projectile key -> unknown live projectile.
    let wrong_generation_key =
        DomainEntityKey::new(GenerationId::new(70), DomainEntityId::Projectile(raw0.id));
    let mut proj_gen = good_pair.projection.clone();
    for (key, _) in &mut proj_gen.live {
        if *key == projectile_key {
            *key = wrong_generation_key;
        }
    }
    proj_gen.live.sort_by_key(|(key, _)| *key);
    let gen_pair =
        api::PresentationResumeCheckpoint::new(good_pair.publisher.clone(), proj_gen).unwrap();
    let gen_bundle = d2s_host::NormalSaveBundle::new(good_save, gen_pair).unwrap();
    assert_eq!(
        NormalController::load_normal_staged_save(
            gen_bundle,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        NormalHostError::AdditionalLiveKey {
            expected: hero_key,
            found: wrong_generation_key
        }
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);
    assert_eq!(
        good_live
            .iter()
            .find(|(key, _)| *key == projectile_key)
            .map(|(_, id)| *id),
        Some(projectile_slot)
    );
}

fn edit_live_projectile_in_both_halves(
    pair: &api::PresentationResumeCheckpoint<DomainEntityKey>,
    slot: api::PresentationEntityId,
    edit: impl Fn(&mut api::PresentationEntity),
) -> api::PresentationResumeCheckpoint<DomainEntityKey> {
    let mut publisher = pair.publisher.clone();
    let mut projection = pair.projection.clone();
    let mut edited = 0;
    for entity in &mut publisher.entities {
        if entity.id == slot {
            edit(entity);
            edited += 1;
        }
    }
    for entity in &mut projection.presentation {
        if entity.id == slot {
            edit(entity);
            edited += 1;
        }
    }
    assert_eq!(edited, 2, "both checkpoint halves name the live projectile");
    api::PresentationResumeCheckpoint::new(publisher, projection)
        .expect("forged pair stays structurally valid")
}

#[test]
fn older_live_projectile_checkpoint_is_typed_unsupported_for_forged_and_genuine_state() {
    // Public regression: publish the automatic Fire Bolt at tick 1, advance the
    // authoritative Game to tick 2 WITHOUT another publication, then compare
    // an older live-projectile presentation checkpoint against the unchanged
    // tick-2 save. The older branch previously reconstructed age and checked
    // only facing self-consistency, so a forged position self-consistent in
    // both checkpoint halves loaded successfully. The corrected boundary has no
    // authenticated historical position/direction evidence and must fail
    // closed typed for forged and genuine older checkpoints alike.
    let mut host = staged_controller(9, firebolt_fixture(300));
    let empty = NormalAnimationFacts::new();
    let mut cursor = api::FrameCursor::new();
    let k0 = host.publish_frame(&empty).unwrap();
    cursor.apply(k0).unwrap();
    let _ = step_host(&mut host); // tick 1: automatic Fire Bolt cast
    let raw1 = raw_projectile_facts(&host);
    assert_eq!(raw1.len(), 1);
    let tick1_position = raw1[0].position;
    assert_eq!(tick1_position, api::Position::from_raw(917_504, 0));
    let tick1_direction = raw1[0].direction_turn;
    let k1 = host.publish_frame(&empty).unwrap();
    let spawn = delta_body(&k1)
        .spawns
        .iter()
        .find(|entity| entity.appearance.visual.get() == 0x0301)
        .expect("tick-1 Fire Bolt spawn")
        .clone();
    let projectile_slot = spawn.id;
    assert_entity_matches_raw(&spawn, &raw1[0], 1);
    cursor.apply(k1).unwrap();
    let tick1_bundle = host.export_save_bundle().unwrap();
    let tick1_pair = tick1_bundle.presentation().clone();
    assert_eq!(tick1_pair.publisher.tick, api::Tick::new(1));
    let tick1_save = tick1_bundle.save().clone();
    let cursor_state = snapshot_cursor(&cursor);

    // Advance authority to tick 2 without publishing presentation.
    let _ = step_host(&mut host);
    assert_eq!(host.view().tick(), sim::Tick::new(2).unwrap());
    assert_eq!(
        host.publisher().checkpoint().unwrap().tick.get(),
        1,
        "presentation was last published at tick 1"
    );
    let tick2_save = host.export_save().unwrap();
    assert_ne!(tick2_save, tick1_save);
    let expected_stale = NormalHostError::StaleLiveProjectileCheckpoint {
        publisher_tick: 1,
        game_tick: 2,
    };

    // The controller's own stale export must fail typed instead of returning a
    // bundle whose live projectile picture is not authenticatable.
    assert_eq!(
        host.export_presentation_checkpoint().unwrap_err(),
        expected_stale
    );
    assert_eq!(host.export_save_bundle().unwrap_err(), expected_stale);
    assert_eq!(host.export_save().unwrap(), tick2_save);

    // (a) A completely genuine unchanged older live-projectile checkpoint is
    // also typed unsupported (no generic older reconstruction acceptance).
    let genuine_older = NormalSaveBundle::new(tick2_save.clone(), tick1_pair.clone()).unwrap();
    assert_eq!(
        NormalController::load_normal_staged_save(
            genuine_older.clone(),
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(
        NormalController::load_normal_staged_save_resuming_cursor(
            genuine_older,
            &mut cursor,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // (b) Exact Kimi public repro: forge the older projectile position in both
    // checkpoint halves to an arbitrary raw coordinate. The forged pair is
    // structurally valid and metadata-compatible with the unchanged tick-2
    // save, but load must reject typed before any controller or cursor change.
    let forged_position_pair =
        edit_live_projectile_in_both_halves(&tick1_pair, projectile_slot, |entity| {
            entity.position = api::Position::from_raw(123_456_789, -98_765_432);
        });
    let forged_position_bundle =
        NormalSaveBundle::new(tick2_save.clone(), forged_position_pair.clone()).unwrap();
    assert_eq!(
        forged_position_bundle.validate(),
        Ok(()),
        "structural bundle validation remains deliberately shallow"
    );
    assert_eq!(
        NormalController::load_normal_staged_save(
            forged_position_bundle.clone(),
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(
        NormalController::load_normal_staged_save_resuming_cursor(
            forged_position_bundle,
            &mut cursor,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);
    assert_eq!(host.export_save().unwrap(), tick2_save);

    // (c) Forged older turn AND matching self-consistent facing/timing: even a
    // canonically valid different raw direction cannot be authenticated from
    // an older checkpoint, so it fails with the same typed unsupported error.
    let forged_turn = tick1_direction.wrapping_add(4_096);
    let forged_state = api::ClientTimedProjectileState::new(
        api::TimedProjectileSkill::FireBolt,
        forged_turn,
        1_000,
        raw1[0].lifetime_units,
        1_000,
    )
    .expect("canonically valid forged older turn state");
    let forged_facing = expected_facing(WorldDirection::from_raw(forged_turn));
    let forged_turn_pair =
        edit_live_projectile_in_both_halves(&tick1_pair, projectile_slot, |entity| {
            entity.facing = forged_facing;
            entity.animation = api::ClientAnimation::TimedProjectile(forged_state);
        });
    let forged_turn_bundle = NormalSaveBundle::new(tick2_save.clone(), forged_turn_pair).unwrap();
    assert_eq!(
        NormalController::load_normal_staged_save(
            forged_turn_bundle.clone(),
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(
        NormalController::load_normal_staged_save_resuming_cursor(
            forged_turn_bundle,
            &mut cursor,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // (d) Facing-only forgery in both halves is equally rejected typed.
    let facing_only_pair =
        edit_live_projectile_in_both_halves(&tick1_pair, projectile_slot, |entity| {
            entity.facing = expected_facing(WorldDirection::from_raw(
                tick1_direction.wrapping_add(16_384),
            ));
        });
    let facing_only_bundle = NormalSaveBundle::new(tick2_save.clone(), facing_only_pair).unwrap();
    assert_eq!(
        NormalController::load_normal_staged_save(
            facing_only_bundle,
            runtime().base_manifest(),
            runtime().opening_manifest(),
            runtime().encounter_manifest(),
        )
        .unwrap_err(),
        expected_stale
    );
    assert_eq!(snapshot_cursor(&cursor), cursor_state);

    // Publishing presentation at the current authoritative tick (tick 2) makes
    // the save consistent without stepping the Game, changing authority/UI,
    // consuming RNG or changing the authoritative save bytes.
    let rng_before = host.view().rng_snapshots();
    let draws_before = host.view().gameplay_draws();
    let tick_before = host.view().tick();
    let ui_before = host.view().ui_revision();
    let save_before_publish = host.export_save().unwrap();
    let tick2_frame = host.publish_frame(&empty).unwrap();
    assert!(!tick2_frame.is_keyframe());
    assert_eq!(host.view().tick(), tick_before);
    assert_eq!(host.view().ui_revision(), ui_before);
    assert_eq!(host.view().rng_snapshots(), rng_before);
    assert_eq!(host.view().gameplay_draws(), draws_before);
    assert_eq!(host.export_save().unwrap(), save_before_publish);
    let tick2_bundle = host.export_save_bundle().unwrap();
    assert_eq!(tick2_bundle.presentation().publisher.tick.get(), 2);
    assert_eq!(tick2_bundle.save(), &tick2_save);
    let tick2_saved_seq = tick2_bundle.presentation().publisher.snapshot.seq;

    let mut resumed_cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_staged_save_resuming_cursor(
        tick2_bundle,
        &mut resumed_cursor,
        runtime().base_manifest(),
        runtime().opening_manifest(),
        runtime().encounter_manifest(),
    )
    .unwrap();
    assert_eq!(loaded.inspect().unwrap(), host.inspect().unwrap());
    assert_eq!(
        loaded
            .view()
            .normal_world()
            .unwrap()
            .projectiles()
            .next_id(),
        host.view().normal_world().unwrap().projectiles().next_id(),
        "authoritative next ProjectileId nonce is preserved and not publisher-swizzled"
    );
    let resumed_kf = loaded.publish_frame(&empty).unwrap();
    assert!(resumed_kf.is_keyframe());
    assert_eq!(resumed_kf.snapshot().seq, tick2_saved_seq + 1);
    let kf = keyframe_body(&resumed_kf).clone();
    let raw2 = raw_projectile_facts(&host);
    let resumed_entity = kf
        .entities
        .iter()
        .find(|entity| entity.appearance.visual.get() == 0x0301)
        .expect("resumed keyframe keeps the live projectile");
    assert_entity_matches_raw(resumed_entity, &raw2[0], 2);
    assert_eq!(
        resumed_entity.position, raw2[0].position,
        "same-tick current publication preserves exact authoritative position"
    );
    assert_eq!(raw2[0].elapsed_units, 2_000);
    let receipt = resumed_cursor.apply(resumed_kf).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
}

fn snapshot_cursor(cursor: &api::FrameCursor) -> String {
    format!(
        "{:?}",
        (
            cursor.active_session(),
            cursor.fence_snapshot(),
            cursor.snapshot(),
            cursor.digest(),
            cursor.needs_keyframe(),
            cursor.ui(),
            cursor.entities().cloned().collect::<Vec<_>>(),
        )
    )
}

#[test]
fn normal_session_window_publication_and_rendering_end_never_change_authority() {
    let fixture = charged_fixture(300);
    let session = NormalSession::from_controller(staged_controller(8, fixture.clone()))
        .expect("fresh session");
    let mut session = session;
    let mut twin = staged_controller(8, fixture);
    let mut cursor = api::FrameCursor::new();

    for _ in 0..4 {
        let window = session.advance_window(1.0 / 30.0).expect("session window");
        let step = window.presentation.expect("changed tick publishes");
        assert_eq!(step.frame().header().schema, api::FRAME_SCHEMA_VERSION);
        let before_apply = session.view().rng_snapshots();
        let receipt = cursor.apply(step.into_frame()).unwrap();
        assert!(matches!(
            receipt.outcome,
            api::ApplyOutcome::KeyframeApplied | api::ApplyOutcome::DeltaApplied
        ));
        let _ = cursor.entities().count() + usize::from(cursor.ui().is_some());
        assert_eq!(session.view().rng_snapshots(), before_apply);
        let _ = step_host(&mut twin);
        assert_eq!(
            session.view().normal_world_view(),
            twin.view().normal_world_view(),
            "session window presentation never alters authoritative world"
        );
        assert_eq!(
            d2s_host::inspect_view(&session.view()).unwrap(),
            d2s_host::inspect_view(&twin.view()).unwrap(),
            "inspect/world/UI state match lockstep twin"
        );
        assert_eq!(session.view().rng_snapshots(), twin.view().rng_snapshots());
        assert_eq!(
            session.view().gameplay_draws(),
            twin.view().gameplay_draws()
        );
    }
    let raw = raw_projectile_facts_from_view(&twin.view());
    assert!(!raw.is_empty());
    let projectile_entities: Vec<_> = cursor
        .entities()
        .filter(|entity| matches!(entity.animation, api::ClientAnimation::TimedProjectile(_)))
        .collect();
    assert_eq!(projectile_entities.len(), raw.len());
    for entity in projectile_entities {
        let api::ClientAnimation::TimedProjectile(state) = entity.animation else {
            unreachable!()
        };
        assert!(state.elapsed_units >= 1_000);
        assert_eq!(
            state.remaining_units().unwrap() + state.elapsed_units,
            state.lifetime_units
        );
    }

    // Pause mid-flight through the real session receiver: no age advance/reset.
    let before_pause = raw_projectile_facts_from_view(&session.view());
    session.pause().expect("pause transition");
    let paused_tick = session.view().tick();
    let window = session.advance_window(1.0 / 30.0).expect("paused window");
    assert_eq!(session.view().tick(), paused_tick);
    let after_pause = raw_projectile_facts_from_view(&session.view());
    assert_eq!(after_pause, before_pause);
    if let Some(step) = window.presentation {
        let before_apply = session.view().rng_snapshots();
        cursor.apply(step.into_frame()).unwrap();
        assert_eq!(session.view().rng_snapshots(), before_apply);
    }
    for entity in cursor.entities() {
        if let api::ClientAnimation::TimedProjectile(state) = entity.animation {
            let known = before_pause.iter().any(|candidate| {
                candidate.direction_turn == state.direction_turn
                    && candidate.elapsed_units == state.elapsed_units
                    && candidate.lifetime_units == state.lifetime_units
            });
            assert!(known, "pause does not reset or advance age");
        }
    }
}

#[test]
fn projectile_keys_and_projection_preserve_generation_boundaries() {
    for generation in [0u32, 1, 2, 7, 0xFFFF] {
        let mut host = staged_controller(generation, firebolt_fixture(300));
        let empty = NormalAnimationFacts::new();
        let _ = step_host(&mut host);
        let raw = raw_projectile_facts(&host);
        assert_eq!(raw.len(), 1, "generation {generation} live Fire Bolt");
        assert_eq!(raw[0].key.generation(), GenerationId::new(generation));
        assert_eq!(raw[0].key.domain(), DomainEntityId::Projectile(raw[0].id));
        let foe_key = host.view().foe_key(FoeId::new(1));
        assert_ne!(raw[0].key, foe_key);
        assert!(
            raw[0].key > foe_key,
            "Projectile domain sorts after Foe in the same generation without aliasing"
        );
        let tick = host.view().tick().get();
        let frame = host.publish_frame(&empty).unwrap();
        assert!(frame.is_keyframe());
        let kf = keyframe_body(&frame).clone();
        assert_eq!(
            frame.snapshot().generation,
            api::GenerationId::new(generation)
        );
        let entity = kf
            .entities
            .iter()
            .find(|entity| {
                entity.appearance.visual.get() == d2s_host::FIRE_BOLT_PROJECTILE_VISUAL_ID.get()
            })
            .expect("projectile keyframe entity");
        assert_eq!(entity.id.generation, api::GenerationId::new(generation));
        assert_entity_matches_raw(entity, &raw[0], tick);
        let mut cursor = api::FrameCursor::new();
        cursor.apply(frame).unwrap();
        assert_eq!(
            cursor.snapshot().unwrap().generation,
            api::GenerationId::new(generation)
        );
        assert_eq!(cursor.entity_count(), kf.entities.len());
        assert!(
            cursor
                .entities()
                .all(|cursor_entity| cursor_entity.id.generation
                    == api::GenerationId::new(generation))
        );
    }
}
