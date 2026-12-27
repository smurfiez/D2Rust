//! Staged Normal save / presentation-checkpoint / resume host tests.
//!
//! Every test uses the compiled-in verified `d2rust.normal-runtime/1` content
//! bundle and public production APIs only (no ambient filesystem or private
//! reference installs). Staged fixtures are explicitly declared spawn plans.

use std::sync::OnceLock;

use d2s_client_api as api;
use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_host::{
    NormalActorBoundary, NormalAnimationFacts, NormalController, NormalHostError, NormalSaveBundle,
    hero_appearance, normal_actor_appearance, opening_skill_visual_id,
};
use d2s_sim as sim;
use d2s_sim::game::{GameModeKind, NormalGameInit, NormalStagedFixture, PlayState, TickOutcome};
use d2s_sim::movement::HERO_SPEED_PER_TICK_RAW;
use d2s_sim::normal_world::StagedSpawnRequest;
use d2s_sim::projection::WorldFacing;

const SESSION: u64 = 42;

fn content() -> &'static ValidatedNormalContentBundle {
    static CONTENT: OnceLock<ValidatedNormalContentBundle> = OnceLock::new();
    CONTENT.get_or_init(|| {
        normal_static_content().expect("compiled-in verified normal-runtime bundle")
    })
}

fn session() -> sim::SessionId {
    sim::SessionId::new(SESSION).unwrap()
}

fn client_session(raw: u64) -> api::SessionId {
    api::SessionId::new(raw)
}

fn client_generation(raw: u32) -> api::GenerationId {
    api::GenerationId::new(raw)
}

fn spawn(
    id: u32,
    kind: sim::monster::MonsterKind,
    x: i32,
    y: i32,
    facing: WorldFacing,
) -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        sim::monster::MonsterId::new(id),
        kind,
        sim::projection::WorldPosition::from_units(x, y).expect("bounded staged point"),
        facing,
    )
}

fn staged_host(seed: u32, generation: u32, fixture: NormalStagedFixture) -> NormalController {
    let content = content();
    let game = sim::Game::new_normal_staged(
        NormalGameInit::new(
            session(),
            sim::GenerationId::new(generation),
            sim::RunSeed::new(seed),
        ),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests");
    NormalController::from_game(game).expect("fresh staged Normal host")
}

fn direct_staged_game(seed: u32, generation: u32, fixture: NormalStagedFixture) -> sim::Game {
    let content = content();
    sim::Game::new_normal_staged(
        NormalGameInit::new(
            session(),
            sim::GenerationId::new(generation),
            sim::RunSeed::new(seed),
        ),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("direct staged game")
}

fn step(host: &mut NormalController) -> sim::StepReport {
    match host.step_tick().unwrap() {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
    }
}

fn step_game(game: &mut sim::Game) -> sim::StepReport {
    match game.step_tick().unwrap() {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
    }
}

fn admit_move(host: &mut NormalController, id: u64, dx: i32, dy: i32) {
    let seq = host.view().next_expected_seq().unwrap();
    let expected = Some(host.view().ui_revision().get());
    let envelope = host
        .command_envelope(
            sim::CommandId::new(id).unwrap(),
            seq,
            expected,
            sim::ClientCommand::move_direction(dx, dy).unwrap(),
        )
        .unwrap();
    host.apply_commands(vec![envelope]).unwrap();
}

fn admit_move_game(game: &mut sim::Game, id: u64, dx: i32, dy: i32) {
    let seq = game.view().next_expected_seq().unwrap();
    let expected = Some(game.view().ui_revision().get());
    let envelope = sim::CommandEnvelope::new(
        sim::CommandId::new(id).unwrap(),
        game.view().session_id(),
        game.view().generation_id(),
        game.view().next_tick().unwrap(),
        seq,
        expected,
        sim::ClientCommand::move_direction(dx, dy).unwrap(),
    )
    .unwrap();
    game.apply_commands(vec![envelope]).unwrap();
}

fn admit_pick(host: &mut NormalController, id: u64, index: u8) -> sim::BetweenTickOutcome {
    let seq = host.view().next_expected_seq().unwrap();
    let expected = Some(host.view().ui_revision().get());
    let envelope = host
        .command_envelope(
            sim::CommandId::new(id).unwrap(),
            seq,
            expected,
            sim::ClientCommand::PickCard { index },
        )
        .unwrap();
    host.apply_commands(vec![envelope]).unwrap();
    host.apply_between_tick_commands().unwrap()
}

fn assert_same_save(
    a: &sim::SaveState<sim::SimSavePayload>,
    b: &sim::SaveState<sim::SimSavePayload>,
) {
    assert_eq!(a.header(), b.header());
    assert_eq!(a.state(), b.state());
}

fn assert_hosts_authority_equal(a: &NormalController, b: &NormalController) {
    assert_same_save(&a.export_save().unwrap(), &b.export_save().unwrap());
    assert_eq!(
        a.view().rng_snapshots(),
        b.view().rng_snapshots(),
        "presentation/resume must never alter authoritative RNG"
    );
    assert_eq!(a.view().gameplay_draws(), b.view().gameplay_draws());
}

fn assert_host_matches_game(host: &NormalController, game: &sim::Game) {
    assert_same_save(&host.export_save().unwrap(), &game.export_save().unwrap());
    assert_eq!(
        host.view().rng_snapshots(),
        game.view().rng_snapshots(),
        "presentation/resume must never alter authoritative RNG"
    );
    assert_eq!(host.view().gameplay_draws(), game.view().gameplay_draws());
}

#[derive(Debug, PartialEq, Eq)]
struct CursorSnapshot {
    active_session: Option<api::SessionId>,
    fence_snapshot: Option<api::SnapshotId>,
    snapshot: Option<api::SnapshotId>,
    digest: Option<api::PayloadDigest>,
    ui: Option<api::UiSnapshot>,
    needs_keyframe: bool,
    entities: Vec<api::PresentationEntity>,
}

fn snapshot_cursor(cursor: &api::FrameCursor) -> CursorSnapshot {
    CursorSnapshot {
        active_session: cursor.active_session(),
        fence_snapshot: cursor.fence_snapshot(),
        snapshot: cursor.snapshot(),
        digest: cursor.digest(),
        ui: cursor.ui().cloned(),
        needs_keyframe: cursor.needs_keyframe(),
        entities: cursor.entities().cloned().collect(),
    }
}

fn foe_key(generation: u32, id: u32) -> sim::DomainEntityKey {
    sim::DomainEntityKey::new(
        sim::GenerationId::new(generation),
        sim::DomainEntityId::Foe(sim::FoeId::new(id)),
    )
}

fn hero_key(generation: u32) -> sim::DomainEntityKey {
    sim::DomainEntityKey::new(
        sim::GenerationId::new(generation),
        sim::DomainEntityId::Hero,
    )
}

fn two_actor_fixture() -> NormalStagedFixture {
    NormalStagedFixture::pinned_opening(
        sim::OpeningSkill::FireBolt,
        vec![
            spawn(
                1,
                sim::monster::MonsterKind::Fallen1,
                100,
                0,
                WorldFacing::WEST,
            ),
            spawn(
                2,
                sim::monster::MonsterKind::Zombie1,
                0,
                150,
                WorldFacing::NORTH,
            ),
        ],
    )
}

// ---------------------------------------------------------------------------
// 1. Live bounded actors: checkpoint/save/resume roundtrip + continuation
// ---------------------------------------------------------------------------

#[test]
fn staged_live_actor_binding_roundtrips_save_and_resume_with_continuation() {
    let content = content();
    let fixture = two_actor_fixture();
    let mut source = staged_host(0x1234_5678, 0, fixture.clone());
    let empty = NormalAnimationFacts::new();
    let key1 = source.view().monster_key(sim::monster::MonsterId::new(1));
    let key2 = source.view().monster_key(sim::monster::MonsterId::new(2));
    let hkey = source.view().hero_key();
    assert_eq!(hkey, hero_key(0));
    assert_eq!(key1, foe_key(0, 1));
    assert_eq!(key2, foe_key(0, 2));

    // First publication: hero + both live bounded actors are real presentation
    // entities; the checkpoint binds them to their authoritative keys.
    let first = source.publish_frame(&empty).unwrap();
    assert!(first.is_keyframe());
    assert_eq!(first.snapshot().seq, 1);
    let api::FrameBody::Keyframe(first_kf) = first.body() else {
        panic!("expected initial keyframe");
    };
    assert_eq!(first_kf.entities.len(), 3);
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    let fallen_id = api::PresentationEntityId::new(1, client_generation(0));
    let zombie_id = api::PresentationEntityId::new(2, client_generation(0));
    assert_eq!(first_kf.entities[0].id, hero_id);
    assert_eq!(first_kf.entities[1].id, fallen_id);
    assert_eq!(first_kf.entities[2].id, zombie_id);
    assert_eq!(
        first_kf.entities[1].appearance,
        api::Appearance::new(
            d2s_host::FALLEN1_ACTOR_VISUAL_ID,
            d2s_host::NORMAL_ACTOR_VARIANT,
        )
    );
    assert_eq!(
        first_kf.entities[2].appearance,
        api::Appearance::new(
            d2s_host::ZOMBIE1_ACTOR_VISUAL_ID,
            d2s_host::NORMAL_ACTOR_VARIANT,
        )
    );

    let save = source.export_save().unwrap();
    // The host save is the exact direct authoritative Game export (raw sim
    // bytes, unchanged by presentation state).
    let direct = direct_staged_game(0x1234_5678, 0, fixture.clone());
    assert_same_save(&save, &direct.export_save().unwrap());

    let bundle = source.export_save_bundle().unwrap();
    assert_same_save(bundle.save(), &save);
    let checkpoint = bundle.presentation();
    assert_eq!(
        checkpoint.projection.live,
        vec![(hkey, hero_id), (key1, fallen_id), (key2, zombie_id),],
        "live bindings include hero + both live bounded actors in authoritative key order"
    );
    assert_eq!(checkpoint.publisher.used_slots, vec![0, 1, 2]);
    assert_eq!(checkpoint.publisher.max_used_slot, Some(2));
    assert_eq!(checkpoint.projection.next_slot, 3);
    assert_eq!(bundle.validate(), Ok(()));

    // Legacy hero-only loader rejects staged save bytes typed (no silent
    // NoActiveWorld downgrade) and leaves the consumer cursor untouched.
    let mut untouched = api::FrameCursor::new();
    let untouched_state = snapshot_cursor(&untouched);
    let legacy_error = NormalController::load_normal_save(
        bundle.clone(),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap_err();
    assert_eq!(
        legacy_error,
        NormalHostError::Save(Box::new(sim::SaveError::InvalidPayload {
            reason: "normal world save requires load_normal_staged_save with the verified encounter manifest"
        }))
    );
    assert_eq!(snapshot_cursor(&untouched), untouched_state);
    let legacy_cursor_error = NormalController::load_normal_save_resuming_cursor(
        bundle.clone(),
        &mut untouched,
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap_err();
    assert_eq!(legacy_cursor_error, legacy_error);
    assert_eq!(snapshot_cursor(&untouched), untouched_state);

    let rng_before = source.view().rng_snapshots();
    let draws_before = source.view().gameplay_draws();
    let mut cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_staged_save_resuming_cursor(
        bundle.clone(),
        &mut cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("staged live-actor save resumes with verified encounter manifest");
    assert_eq!(cursor.active_session(), Some(client_session(SESSION)));
    assert_eq!(
        cursor.fence_snapshot().unwrap().seq,
        1,
        "resumed boundary is the saved publication sequence"
    );
    assert!(cursor.needs_keyframe());
    assert!(cursor.snapshot().is_none());
    assert!(cursor.ui().is_none());
    assert_eq!(loaded.publisher().next_sequence().unwrap(), 2);
    assert!(loaded.publisher().requires_keyframe());
    assert!(loaded.latest_frame().is_none());
    assert_same_save(&loaded.export_save().unwrap(), &save);
    assert_eq!(loaded.view().rng_snapshots(), rng_before);
    assert_eq!(loaded.view().gameplay_draws(), draws_before);
    assert_eq!(loaded.inspect().unwrap(), source.inspect().unwrap());
    assert_eq!(
        loaded.publisher().session(),
        client_session(SESSION),
        "session preserved"
    );
    assert_eq!(
        loaded.publisher().generation(),
        client_generation(0),
        "generation preserved"
    );

    // Stale pre-save frame is rejected against the resumed fence without
    // mutating the latched cursor or creating state.
    let stale = cursor.apply(first.clone()).unwrap_err();
    assert!(matches!(
        stale,
        api::CursorError::StaleFrame { .. }
            | api::CursorError::ConflictingReplay { .. }
            | api::CursorError::NeedsKeyframe
    ));
    assert!(cursor.needs_keyframe());
    assert!(cursor.snapshot().is_none());
    assert!(cursor.ui().is_none());

    // Restored stream forces a fresh keyframe at saved seq + 1 with the saved
    // live presentation ids (no slot renumbering).
    let resumed_kf = loaded.publish_frame(&empty).unwrap();
    assert!(resumed_kf.is_keyframe());
    assert_eq!(resumed_kf.snapshot().seq, 2);
    assert_eq!(resumed_kf.header().base, None);
    let api::FrameBody::Keyframe(resumed_body) = resumed_kf.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(resumed_body.entities.len(), 3);
    assert_eq!(resumed_body.entities[0].id, hero_id);
    assert_eq!(resumed_body.entities[1].id, fallen_id);
    assert_eq!(resumed_body.entities[2].id, zombie_id);
    let receipt = cursor.apply(resumed_kf).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 2);
    assert_eq!(cursor.entity_count(), 3);
    assert_same_save(&loaded.export_save().unwrap(), &save);
    assert_eq!(loaded.view().rng_snapshots(), rng_before);

    // Continue actual authoritative simulation in lockstep with the source.
    // Movement/tick/kill and presentation publication never diverge authority
    // or RNG, and every emitted frame accounts monotonically.
    admit_move(&mut source, 1, 65_536, 0);
    admit_move(&mut loaded, 1, 65_536, 0);
    let source_report = step(&mut source);
    let loaded_report = step(&mut loaded);
    assert_eq!(source_report, loaded_report);
    assert_eq!(source_report.tick, sim::Tick::new(1).unwrap());
    assert_eq!(
        loaded.view().normal().unwrap().movement.position().x.raw(),
        HERO_SPEED_PER_TICK_RAW
    );
    assert_hosts_authority_equal(&loaded, &source);
    let delta = loaded.publish_frame(&empty).unwrap();
    assert!(!delta.is_keyframe());
    assert_eq!(delta.header().base.unwrap().seq, 2);
    assert_eq!(delta.snapshot().seq, 3);
    let api::FrameBody::Delta(delta_body) = delta.body() else {
        panic!("expected movement delta");
    };
    assert_eq!(
        api::validate_delta_shape(delta.header(), delta_body),
        Ok(())
    );
    // The authoritative pinned Fire Bolt cast during tick 1 is projected as a
    // typed TimedProjectile spawn in the same delta (alongside hero motion).
    let projectile_entity = delta_body
        .spawns
        .iter()
        .find(|entity| entity.appearance.visual == api::VisualId::new(0x0301))
        .unwrap_or_else(|| {
            panic!(
                "expected Fire Bolt projectile spawn, got {:?}",
                delta_body.spawns
            )
        });
    let projectile_slot = projectile_entity.id;
    let receipt = cursor.apply(delta).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 3);

    // Step until the Fallen dies from the pinned Fire Bolt (the Zombie stays
    // far away in plain Normal mode, so the projection stays supported).
    let mut dead_tick = None;
    for _ in 0..60 {
        let source_report = step(&mut source);
        let loaded_report = step(&mut loaded);
        assert_eq!(source_report, loaded_report);
        let fixture = loaded.view().normal_staged_fixture().expect("active world");
        if !fixture.world.actors[0].alive {
            dead_tick = Some(source_report.tick);
            break;
        }
        assert!(
            matches!(
                fixture.world.actors[0].mode,
                sim::monster::MonsterMode::Normal
            ),
            "Fallen must stay in plain Normal mode (no attack frame boundary)"
        );
    }
    let death_tick = dead_tick.expect("pinned Fire Bolt must kill the Fallen");
    assert_hosts_authority_equal(&loaded, &source);
    let inspection = loaded.inspect().unwrap();
    let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged actor boundary expected");
    };
    assert!(!staged.actors[0].alive, "dead actor stays in boundary");
    assert_eq!(staged.actors[0].key, key1);
    assert!(staged.actors[1].alive, "Zombie remains live");
    assert_eq!(staged.world_gem_count, 1);
    // Next publication retires exactly the dead actor and emits a monotonic
    // delta from the previous accepted sequence.
    let retirement = loaded.publish_frame(&empty).unwrap();
    assert!(!retirement.is_keyframe());
    assert_eq!(retirement.snapshot().seq, 4);
    assert_eq!(retirement.header().base.unwrap().seq, 3);
    let api::FrameBody::Delta(retire_body) = retirement.body() else {
        panic!("expected retirement delta");
    };
    assert_eq!(
        api::validate_delta_shape(retirement.header(), retire_body),
        Ok(())
    );
    assert!(retire_body.spawns.is_empty());
    assert_eq!(retire_body.retired, vec![fallen_id, projectile_slot]);
    assert!(
        retire_body
            .updates
            .iter()
            .all(|update| update.id != fallen_id)
    );
    let receipt = cursor.apply(retirement).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 4);
    assert_eq!(cursor.entity_count(), 2);
    assert!(cursor.entity(fallen_id).is_none());
    assert!(cursor.entity(hero_id).is_some());
    assert!(cursor.entity(zombie_id).is_some());
    assert_same_save(
        &loaded.export_save().unwrap(),
        &source.export_save().unwrap(),
    );
    assert_eq!(loaded.view().rng_snapshots(), source.view().rng_snapshots());

    // One more tick: presentation never re-retires the dead NPC and never
    // duplicates death/RNG; tombstone and high-water are preserved.
    let source_report = step(&mut source);
    let loaded_report = step(&mut loaded);
    assert_eq!(source_report, loaded_report);
    assert_eq!(source_report.tick.get(), death_tick.get() + 1);
    assert_hosts_authority_equal(&loaded, &source);
    let after_death = loaded.publish_frame(&empty).unwrap();
    assert!(!after_death.is_keyframe());
    assert_eq!(after_death.snapshot().seq, 5);
    let api::FrameBody::Delta(after_death_body) = after_death.body() else {
        panic!("expected post-death delta");
    };
    assert!(
        after_death_body.retired.is_empty(),
        "no double death retirement"
    );
    let receipt = cursor.apply(after_death).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 5);

    let after_checkpoint = loaded.export_presentation_checkpoint().unwrap();
    assert_eq!(
        after_checkpoint.projection.live,
        vec![(hkey, hero_id), (key2, zombie_id)],
        "dead actor is no longer live; live zombie keeps its slot"
    );
    // Slot 3 was the retired live projectile (tombstoned, never reused).
    assert_eq!(after_checkpoint.publisher.used_slots, vec![0, 1, 2, 3]);
    assert_eq!(after_checkpoint.publisher.max_used_slot, Some(3));
    assert_eq!(after_checkpoint.projection.next_slot, 4);
    assert_eq!(after_checkpoint.publisher.snapshot.seq, 5);
    assert_eq!(loaded.view().rng_snapshots(), source.view().rng_snapshots());

    // Roundtrip the post-death bundle again: tombstones/high-water survive,
    // the next keyframe never resurrects the dead slot or reuses it.
    let saved_after = source.export_save().unwrap();
    let second_bundle = loaded.export_save_bundle().unwrap();
    assert_same_save(second_bundle.save(), &saved_after);
    assert_eq!(
        second_bundle.presentation().publisher.used_slots,
        vec![0, 1, 2, 3]
    );
    assert_eq!(
        second_bundle.presentation().publisher.max_used_slot,
        Some(3)
    );
    assert_eq!(second_bundle.presentation().projection.next_slot, 4);
    let mut cursor2 = api::FrameCursor::new();
    let mut loaded2 = NormalController::load_normal_staged_save_resuming_cursor(
        second_bundle,
        &mut cursor2,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    assert_eq!(cursor2.fence_snapshot().unwrap().seq, 5);
    let kf2 = loaded2.publish_frame(&empty).unwrap();
    assert!(kf2.is_keyframe());
    assert_eq!(kf2.snapshot().seq, 6);
    let api::FrameBody::Keyframe(kf2_body) = kf2.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(kf2_body.entities.len(), 2);
    assert_eq!(kf2_body.entities[0].id, hero_id);
    assert_eq!(kf2_body.entities[1].id, zombie_id);
    assert!(
        kf2_body
            .entities
            .iter()
            .all(|entity| entity.id != fallen_id),
        "dead tombstoned slot is never resurrected"
    );
    let receipt = cursor2.apply(kf2).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor2.entity_count(), 2);
    let checkpoint2 = loaded2.export_presentation_checkpoint().unwrap();
    assert_eq!(checkpoint2.publisher.used_slots, vec![0, 1, 2, 3]);
    assert_eq!(checkpoint2.publisher.max_used_slot, Some(3));
    assert_eq!(checkpoint2.projection.next_slot, 4);
    assert_same_save(&loaded2.export_save().unwrap(), &saved_after);
}

// ---------------------------------------------------------------------------
// 2. Canonical first hand: UI screen/card counts + two resume hops + kill
// ---------------------------------------------------------------------------

#[test]
fn canonical_first_hand_staged_resume_restores_ui_cards_and_kill_continuation() {
    let content = content();
    // Fallen at (0,30): after the tick-1 move east and the opening pick, the
    // tick-2 Fire Bolt kills it exactly as in the sim staged constructor test.
    let fixture = NormalStagedFixture::canonical_first_hand(vec![spawn(
        1,
        sim::monster::MonsterKind::Fallen1,
        0,
        30,
        WorldFacing::WEST,
    )]);
    let mut source = staged_host(0x1234_5678, 0, fixture.clone());
    let empty = NormalAnimationFacts::new();
    let fkey = source.view().monster_key(sim::monster::MonsterId::new(1));
    assert_eq!(
        source.view().normal_fixture_opening(),
        Some(sim::game::NormalFixtureOpening::CanonicalFirstHand)
    );

    let first = source.publish_frame(&empty).unwrap();
    assert!(first.is_keyframe());
    let api::FrameBody::Keyframe(first_kf) = first.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(first_kf.entities.len(), 2);
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    let fallen_id = api::PresentationEntityId::new(1, client_generation(0));
    assert_eq!(first_kf.entities[0].id, hero_id);
    assert_eq!(first_kf.entities[1].id, fallen_id);
    let save_tick0 = source.export_save().unwrap();
    let direct = direct_staged_game(0x1234_5678, 0, fixture.clone());
    assert_same_save(&save_tick0, &direct.export_save().unwrap());

    let bundle_tick0 = source.export_save_bundle().unwrap();
    assert_eq!(bundle_tick0.presentation().projection.live.len(), 2);
    assert_eq!(bundle_tick0.presentation().publisher.snapshot.seq, 1);

    let mut cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_staged_save_resuming_cursor(
        bundle_tick0,
        &mut cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    assert_eq!(cursor.fence_snapshot().unwrap().seq, 1);
    let resumed = loaded.publish_frame(&empty).unwrap();
    assert!(resumed.is_keyframe());
    assert_eq!(resumed.snapshot().seq, 2);
    cursor.apply(resumed).unwrap();
    assert_eq!(cursor.entity_count(), 2);
    assert_same_save(&loaded.export_save().unwrap(), &save_tick0);
    assert_eq!(loaded.view().rng_snapshots(), source.view().rng_snapshots());

    // Tick 1: move east before the opening hand opens.
    admit_move(&mut source, 1, 65_536, 0);
    admit_move(&mut loaded, 1, 65_536, 0);
    let source_report = step(&mut source);
    let loaded_report = step(&mut loaded);
    assert_eq!(source_report, loaded_report);
    assert_eq!(source_report.tick, sim::Tick::new(1).unwrap());
    let PlayState::LevelUp(level) = &source_report.post_state else {
        panic!("canonical first hand opens at tick 1");
    };
    assert_eq!(level.offer, sim::game::LevelUpOffer::OpeningFirstPick);
    assert_eq!(level.cards.len(), 3);
    assert_eq!(source.view().gameplay_draws(), 3);
    assert_hosts_authority_equal(&loaded, &source);
    assert_eq!(
        loaded.view().normal().unwrap().movement.position().x.raw(),
        HERO_SPEED_PER_TICK_RAW
    );

    // Publish LevelUp delta from the resumed stream.
    let level_frame = loaded.publish_frame(&empty).unwrap();
    assert!(!level_frame.is_keyframe());
    assert_eq!(level_frame.snapshot().seq, 3);
    assert_eq!(level_frame.header().base.unwrap().seq, 2);
    let api::FrameBody::Delta(level_delta) = level_frame.body() else {
        panic!("expected LevelUp delta");
    };
    assert_eq!(
        api::validate_delta_shape(level_frame.header(), level_delta),
        Ok(())
    );
    let level_ui = level_delta.ui.as_ref().expect("UI delta on LevelUp");
    assert_eq!(level_ui.revision, source.view().ui_revision().get());
    let api::UiScreen::LevelUp(ui_level) = &level_ui.screen else {
        panic!("expected LevelUp UI screen");
    };
    assert_eq!(ui_level.offers.len(), 3);
    assert_eq!(
        ui_level.offers[0].visual,
        opening_skill_visual_id(sim::OpeningSkill::FireBolt)
    );
    let receipt = cursor.apply(level_frame.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 3);
    let api::UiScreen::LevelUp(cursor_level) = &cursor.ui().unwrap().screen else {
        panic!("cursor restored LevelUp screen");
    };
    assert_eq!(cursor_level.offers.len(), 3);
    assert_eq!(cursor.entity_count(), 2);

    // Second resume hop from the LevelUp boundary (saved tick/UI == checkpoint).
    let bundle_level = loaded.export_save_bundle().unwrap();
    assert_same_save(bundle_level.save(), &source.export_save().unwrap());
    let saved_level_ui = source.inspect().unwrap().ui.clone();
    assert_eq!(
        bundle_level.presentation().publisher.tick,
        api::Tick::new(1)
    );
    assert_eq!(
        bundle_level.presentation().publisher.ui.revision,
        saved_level_ui.revision
    );
    let mut cursor2 = api::FrameCursor::new();
    let mut loaded2 = NormalController::load_normal_staged_save_resuming_cursor(
        bundle_level,
        &mut cursor2,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    assert_eq!(cursor2.fence_snapshot().unwrap().seq, 3);
    assert!(cursor2.needs_keyframe());
    // Old stream frames are rejected before applying the fresh keyframe.
    for stale in [first.clone(), level_frame.clone()] {
        let error = cursor2.apply(stale).unwrap_err();
        assert!(matches!(
            error,
            api::CursorError::StaleFrame { .. }
                | api::CursorError::ConflictingReplay { .. }
                | api::CursorError::NeedsKeyframe
        ));
        assert!(cursor2.needs_keyframe());
        assert!(cursor2.snapshot().is_none());
    }
    let loaded2_inspection = loaded2.inspect().unwrap();
    assert_eq!(loaded2_inspection.ui, saved_level_ui);
    let api::UiScreen::LevelUp(level2_ui) = &loaded2_inspection.ui.screen else {
        panic!("restored LevelUp screen");
    };
    assert_eq!(level2_ui.offers.len(), 3);
    assert_eq!(loaded2_inspection.actors, source.inspect().unwrap().actors);
    assert_same_save(
        &loaded2.export_save().unwrap(),
        &source.export_save().unwrap(),
    );

    let kf_level = loaded2.publish_frame(&empty).unwrap();
    assert!(kf_level.is_keyframe());
    assert_eq!(kf_level.snapshot().seq, 4);
    assert_eq!(kf_level.header().base, None);
    let api::FrameBody::Keyframe(kf_level_body) = kf_level.body() else {
        panic!("expected LevelUp keyframe");
    };
    assert_eq!(kf_level_body.entities.len(), 2);
    assert_eq!(kf_level_body.entities[0].id, hero_id);
    assert_eq!(kf_level_body.entities[1].id, fallen_id);
    let api::UiScreen::LevelUp(kf_level_ui) = &kf_level_body.ui.screen else {
        panic!("keyframe carries LevelUp screen");
    };
    assert_eq!(kf_level_ui.offers.len(), 3);
    let receipt = cursor2.apply(kf_level).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor2.snapshot().unwrap().seq, 4);
    assert_eq!(cursor2.entity_count(), 2);

    // Pick Fire Bolt (index 0) through the real modal command on both
    // authorities; UI returns to HUD with a newer revision.
    let source_pick = admit_pick(&mut source, 2, 0);
    let loaded_pick = admit_pick(&mut loaded2, 2, 0);
    assert_eq!(source_pick, loaded_pick);
    assert!(matches!(source_pick.state, PlayState::Playing));
    assert_eq!(source.view().ui_revision().get(), 3);
    assert_eq!(loaded2.view().ui_revision().get(), 3);
    assert_hosts_authority_equal(&loaded2, &source);
    let picked_frame = loaded2.publish_frame(&empty).unwrap();
    assert!(!picked_frame.is_keyframe());
    assert_eq!(picked_frame.snapshot().seq, 5);
    let api::FrameBody::Delta(picked_delta) = picked_frame.body() else {
        panic!("expected HUD delta");
    };
    assert_eq!(
        api::validate_delta_shape(picked_frame.header(), picked_delta),
        Ok(())
    );
    assert_eq!(
        picked_delta.ui.as_ref().unwrap().revision,
        source.view().ui_revision().get()
    );
    assert!(matches!(
        picked_delta.ui.as_ref().unwrap().screen,
        api::UiScreen::Hud(_)
    ));
    let receipt = cursor2.apply(picked_frame).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor2.snapshot().unwrap().seq, 5);
    assert!(matches!(
        cursor2.ui().unwrap().screen,
        api::UiScreen::Hud(_)
    ));

    // Tick 2: admit movement for the next tick, step, and verify the Fire Bolt
    // kills the Fallen; publish retirement once.
    admit_move(&mut source, 3, 65_536, 0);
    admit_move(&mut loaded2, 3, 65_536, 0);
    let source_report = step(&mut source);
    let loaded_report = step(&mut loaded2);
    assert_eq!(source_report, loaded_report);
    assert_hosts_authority_equal(&loaded2, &source);
    let fixture_after = loaded2.view().normal_staged_fixture().expect("world");
    let death_report_state = fixture_after.world.actors[0].alive;
    // Step further if needed (the Fallen may survive one cast depending on
    // movement), staying in plain Normal mode.
    let mut dead = !death_report_state;
    if !dead {
        let mut guard = 0;
        while guard < 8 {
            guard += 1;
            let source_report = step(&mut source);
            let loaded_report = step(&mut loaded2);
            assert_eq!(source_report, loaded_report);
            assert_hosts_authority_equal(&loaded2, &source);
            let fixture = loaded2.view().normal_staged_fixture().expect("world");
            assert!(matches!(
                fixture.world.actors[0].mode,
                sim::monster::MonsterMode::Normal
            ));
            if !fixture.world.actors[0].alive {
                dead = true;
                break;
            }
        }
    }
    assert!(dead, "Fire Bolt must kill the Fallen");
    let inspection = loaded2.inspect().unwrap();
    let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged actor boundary expected");
    };
    assert_eq!(staged.actors.len(), 1);
    assert_eq!(staged.actors[0].key, fkey);
    assert!(!staged.actors[0].alive);
    let death_frame = loaded2.publish_frame(&empty).unwrap();
    assert!(!death_frame.is_keyframe());
    assert_eq!(death_frame.snapshot().seq, 6);
    let api::FrameBody::Delta(death_delta) = death_frame.body() else {
        panic!("expected retirement delta");
    };
    assert!(death_delta.spawns.is_empty());
    assert_eq!(death_delta.retired, vec![fallen_id]);
    let receipt = cursor2.apply(death_frame).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor2.snapshot().unwrap().seq, 6);
    assert_eq!(cursor2.entity_count(), 1);
    assert!(cursor2.entity(fallen_id).is_none());

    // Continue ticking with another movement command after the kill; authority
    // stays in lockstep and frames remain monotonic with no repeated retirement.
    let next_tick = loaded2.view().tick().get();
    admit_move(&mut source, 4, 65_536, 0);
    admit_move(&mut loaded2, 4, 65_536, 0);
    let source_report = step(&mut source);
    let loaded_report = step(&mut loaded2);
    assert_eq!(source_report, loaded_report);
    assert_eq!(source_report.tick.get(), next_tick + 1);
    assert_hosts_authority_equal(&loaded2, &source);
    let post_frame = loaded2.publish_frame(&empty).unwrap();
    assert!(!post_frame.is_keyframe());
    assert_eq!(post_frame.snapshot().seq, 7);
    let api::FrameBody::Delta(post_delta) = post_frame.body() else {
        panic!("expected post-kill delta");
    };
    assert!(
        post_delta.retired.is_empty(),
        "dead actor must retire exactly once"
    );
    assert!(post_delta.updates.iter().all(|u| u.id == hero_id));
    let receipt = cursor2.apply(post_frame).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor2.snapshot().unwrap().seq, 7);
    assert_eq!(cursor2.entity_count(), 1);
    assert_same_save(
        &loaded2.export_save().unwrap(),
        &source.export_save().unwrap(),
    );
    assert_eq!(
        loaded2.view().rng_snapshots(),
        source.view().rng_snapshots()
    );
}

// ---------------------------------------------------------------------------
// 3. Earlier checkpoint with a now-dead actor: historical binding + tombstones
// ---------------------------------------------------------------------------

#[test]
fn historical_dead_actor_checkpoint_resumes_once_preserving_tombstone_highwater_and_rng() {
    let content = content();
    let fixture = NormalStagedFixture::pinned_opening(
        sim::OpeningSkill::FireBolt,
        vec![spawn(
            1,
            sim::monster::MonsterKind::Fallen1,
            100,
            0,
            WorldFacing::WEST,
        )],
    );
    let mut source = staged_host(0x1234_5678, 0, fixture.clone());
    let empty = NormalAnimationFacts::new();
    let hkey = source.view().hero_key();
    let fkey = source.view().monster_key(sim::monster::MonsterId::new(1));
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    let fallen_id = api::PresentationEntityId::new(1, client_generation(0));

    // Checkpoint at tick 0 while the Fallen is alive.
    let first = source.publish_frame(&empty).unwrap();
    assert!(first.is_keyframe());
    assert_eq!(first.snapshot().seq, 1);
    let api::FrameBody::Keyframe(first_kf) = first.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(first_kf.entities.len(), 2);
    assert_eq!(first_kf.entities[1].id, fallen_id);
    let checkpoint_tick0 = source.export_presentation_checkpoint().unwrap();
    assert_eq!(
        checkpoint_tick0.projection.live,
        vec![(hkey, hero_id), (fkey, fallen_id)]
    );

    // Advance the authoritative source without publishing: the Fallen dies.
    let mut dead = false;
    for _ in 0..60 {
        let _ = step(&mut source);
        let actor = source
            .view()
            .normal_staged_fixture()
            .expect("world")
            .world
            .actors[0]
            .clone();
        assert_eq!(actor.mode, sim::monster::MonsterMode::Normal);
        if !actor.alive {
            dead = true;
            assert!(source.view().tick().get() > 0);
            break;
        }
    }
    assert!(dead, "Fire Bolt must kill the Fallen");
    assert!(
        source
            .view()
            .normal_world()
            .unwrap()
            .hero_health()
            .is_alive()
    );
    let dead_tick = source.view().tick();
    assert!(dead_tick.get() > 0);

    // Pause gives this historical-resume test a clear boundary: the
    // authoritative tick is now later than the checkpoint tick and its UI
    // screen is newer. This is one valid ordering, not the only such ordering.
    let checkpoint_ui_revision = source.view().ui_revision();
    let pause = source.pause().unwrap();
    assert!(matches!(pause.state, PlayState::Paused));
    assert!(pause.ui_revision.get() > checkpoint_ui_revision.get());
    let save_at_pause = source.export_save().unwrap();
    let rng_at_save = source.view().rng_snapshots();
    let draws_at_save = source.view().gameplay_draws();

    // Exporting a bundle from an earlier checkpoint with a now-dead actor is
    // legitimate historical death: the dead boundary actor is permitted in the
    // checkpoint live map but is not required as live.
    let bundle = source.export_save_bundle().unwrap();
    assert_same_save(bundle.save(), &save_at_pause);
    assert_eq!(bundle.presentation().publisher.tick, api::Tick::new(0));
    assert_eq!(bundle.presentation().publisher.snapshot.seq, 1);
    assert_eq!(bundle.presentation().publisher.ui.revision, 1);
    assert!(matches!(
        bundle.presentation().publisher.ui.screen,
        api::UiScreen::Hud(_)
    ));
    assert_eq!(
        bundle.presentation().projection.live,
        vec![(hkey, hero_id), (fkey, fallen_id)],
        "earlier checkpoint still carries the historically-live actor mapping"
    );
    assert_eq!(bundle.presentation().publisher.used_slots, vec![0, 1]);
    assert_eq!(bundle.presentation().publisher.max_used_slot, Some(1));
    assert_eq!(bundle.presentation().projection.next_slot, 2);
    assert_eq!(bundle.validate(), Ok(()));
    let inspected_save = source.inspect().unwrap();
    assert!(matches!(inspected_save.ui.screen, api::UiScreen::Pause));
    let NormalActorBoundary::StagedFixture(staged) = &inspected_save.actors else {
        panic!("staged boundary");
    };
    assert!(!staged.actors[0].alive);
    assert_eq!(staged.actors[0].key, fkey);

    // Let the original stream continue after the save: its stale retirement
    // delta and resumed HUD delta must never be accepted by the resumed cursor.
    let old_retire = source.publish_frame(&empty).unwrap();
    assert!(!old_retire.is_keyframe());
    assert_eq!(old_retire.snapshot().seq, 2);
    let api::FrameBody::Delta(old_retire_body) = old_retire.body() else {
        panic!("expected old retirement delta");
    };
    assert_eq!(old_retire_body.retired, vec![fallen_id]);
    source.resume().unwrap();
    let old_resume = source.publish_frame(&empty).unwrap();
    assert!(!old_resume.is_keyframe());
    assert_eq!(old_resume.snapshot().seq, 3);

    let mut cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_staged_save_resuming_cursor(
        bundle.clone(),
        &mut cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("historical dead-actor staged bundle resumes");
    assert_eq!(cursor.active_session(), Some(client_session(SESSION)));
    assert_eq!(cursor.fence_snapshot().unwrap(), first.snapshot());
    assert!(cursor.needs_keyframe());
    assert!(cursor.snapshot().is_none());
    assert!(cursor.ui().is_none());
    assert_eq!(loaded.view().tick(), dead_tick);
    assert!(matches!(loaded.view().state(), PlayState::Paused));
    assert_eq!(loaded.view().ui_revision(), pause.ui_revision);
    assert_same_save(&loaded.export_save().unwrap(), &save_at_pause);
    assert_eq!(loaded.view().rng_snapshots(), rng_at_save);
    assert_eq!(loaded.view().gameplay_draws(), draws_at_save);
    assert_eq!(loaded.inspect().unwrap(), inspected_save);
    assert_eq!(loaded.publisher().next_sequence().unwrap(), 2);
    assert!(loaded.publisher().requires_keyframe());

    // Before the first resumed publication the saved ledger/high-water and
    // historical live map are preserved exactly (no side effects on load).
    let restored_pair = loaded.export_presentation_checkpoint().unwrap();
    assert_eq!(restored_pair.projection.live.len(), 2);
    assert_eq!(restored_pair.publisher.used_slots, vec![0, 1]);
    assert_eq!(restored_pair.publisher.max_used_slot, Some(1));
    assert_eq!(restored_pair.projection.next_slot, 2);
    assert_eq!(&restored_pair.publisher, &checkpoint_tick0.publisher);
    assert_same_save(&loaded.export_save().unwrap(), &save_at_pause);
    assert_eq!(loaded.view().rng_snapshots(), rng_at_save);

    // Stale old-stream frames are rejected by the latched cursor; loaded UI is
    // still absent (not the old Pause/HUD revisions).
    for stale in [old_retire.clone(), old_resume.clone(), first.clone()] {
        let error = cursor.apply(stale).unwrap_err();
        assert!(matches!(
            error,
            api::CursorError::NeedsKeyframe
                | api::CursorError::StaleFrame { .. }
                | api::CursorError::ConflictingReplay { .. }
        ));
        assert!(cursor.needs_keyframe());
        assert!(cursor.snapshot().is_none());
        assert!(cursor.ui().is_none());
    }

    // First resumed publication is a fresh keyframe at saved seq + 1 carrying
    // the loaded Paused UI and only the hero; the dead NPC is retired exactly
    // once (never resurrected, no death animation, no RNG draw).
    let resumed_kf = loaded.publish_frame(&empty).unwrap();
    assert!(resumed_kf.is_keyframe());
    assert_eq!(resumed_kf.snapshot().seq, 2);
    let api::FrameBody::Keyframe(resumed_kf_body) = resumed_kf.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(resumed_kf_body.entities.len(), 1);
    assert_eq!(resumed_kf_body.entities[0].id, hero_id);
    assert_eq!(resumed_kf_body.ui.revision, pause.ui_revision.get());
    assert!(matches!(resumed_kf_body.ui.screen, api::UiScreen::Pause));
    let receipt = cursor.apply(resumed_kf).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 2);
    assert_eq!(cursor.entity_count(), 1);
    assert!(cursor.entity(fallen_id).is_none());
    assert_same_save(&loaded.export_save().unwrap(), &save_at_pause);
    assert_eq!(loaded.view().rng_snapshots(), rng_at_save);
    assert_eq!(loaded.view().gameplay_draws(), draws_at_save);
    let after_kf = loaded.export_presentation_checkpoint().unwrap();
    assert_eq!(after_kf.projection.live, vec![(hkey, hero_id)]);
    assert_eq!(after_kf.publisher.used_slots, vec![0, 1]);
    assert_eq!(after_kf.publisher.max_used_slot, Some(1));
    assert_eq!(after_kf.projection.next_slot, 2);

    // Resume authoritative play: HUD delta (no repeated retirement, no RNG
    // change), then movement/tick continuation in lockstep with a direct Game
    // restored from the same raw save bytes.
    loaded.resume().unwrap();
    let hud_rev = loaded.view().ui_revision();
    let hud_frame = loaded.publish_frame(&empty).unwrap();
    assert!(!hud_frame.is_keyframe());
    assert_eq!(hud_frame.snapshot().seq, 3);
    let api::FrameBody::Delta(hud_delta) = hud_frame.body() else {
        panic!("expected HUD delta");
    };
    assert!(
        hud_delta.retired.is_empty(),
        "a published dead NPC retires once, not twice"
    );
    assert_eq!(hud_delta.ui.as_ref().unwrap().revision, hud_rev.get());
    assert!(matches!(
        hud_delta.ui.as_ref().unwrap().screen,
        api::UiScreen::Hud(_)
    ));
    let receipt = cursor.apply(hud_frame).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 3);
    assert_eq!(cursor.entity_count(), 1);
    assert_eq!(cursor.ui().unwrap().revision, hud_rev.get());
    assert_eq!(loaded.view().rng_snapshots(), rng_at_save);
    assert_eq!(loaded.view().gameplay_draws(), draws_at_save);

    let mut direct = sim::Game::load_normal_staged_save(
        save_at_pause.clone(),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    direct.resume().unwrap();
    admit_move(&mut loaded, 1, 65_536, 0);
    admit_move_game(&mut direct, 1, 65_536, 0);
    let loaded_report = step(&mut loaded);
    let direct_report = step_game(&mut direct);
    assert_eq!(loaded_report, direct_report);
    assert_eq!(
        loaded_report.tick,
        sim::Tick::new(dead_tick.get() + 1).unwrap()
    );
    assert_eq!(
        loaded.view().normal().unwrap().movement.position().x.raw(),
        HERO_SPEED_PER_TICK_RAW
    );
    assert_host_matches_game(&loaded, &direct);
    let move_frame = loaded.publish_frame(&empty).unwrap();
    assert!(!move_frame.is_keyframe());
    assert_eq!(move_frame.snapshot().seq, 4);
    let api::FrameBody::Delta(move_delta) = move_frame.body() else {
        panic!("expected move delta");
    };
    assert_eq!(
        api::validate_delta_shape(move_frame.header(), move_delta),
        Ok(())
    );
    assert!(move_delta.retired.is_empty());
    let receipt = cursor.apply(move_frame).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 4);
    assert_eq!(cursor.entity_count(), 1);

    // Roundtrip again: the retired dead actor's slot stays tombstoned and the
    // high-water mark is preserved; no entity slot is reused.
    let second_bundle = loaded.export_save_bundle().unwrap();
    assert_same_save(second_bundle.save(), &loaded.export_save().unwrap());
    assert_eq!(
        second_bundle.presentation().publisher.used_slots,
        vec![0, 1]
    );
    assert_eq!(
        second_bundle.presentation().publisher.max_used_slot,
        Some(1)
    );
    assert_eq!(second_bundle.presentation().projection.next_slot, 2);
    let mut cursor2 = api::FrameCursor::new();
    let mut loaded2 = NormalController::load_normal_staged_save_resuming_cursor(
        second_bundle,
        &mut cursor2,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    assert_eq!(cursor2.fence_snapshot().unwrap().seq, 4);
    let kf2 = loaded2.publish_frame(&empty).unwrap();
    assert!(kf2.is_keyframe());
    assert_eq!(kf2.snapshot().seq, 5);
    let api::FrameBody::Keyframe(kf2_body) = kf2.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(kf2_body.entities.len(), 1);
    assert_eq!(kf2_body.entities[0].id, hero_id);
    let receipt = cursor2.apply(kf2).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor2.entity_count(), 1);
    let roundtrip_pair = loaded2.export_presentation_checkpoint().unwrap();
    assert_eq!(roundtrip_pair.publisher.used_slots, vec![0, 1]);
    assert_eq!(roundtrip_pair.publisher.max_used_slot, Some(1));
    assert_eq!(roundtrip_pair.projection.next_slot, 2);
}

// ---------------------------------------------------------------------------
// 4. Forged live bindings, wrong identities, foreign content, legacy reject
// ---------------------------------------------------------------------------

fn rebuild_forged_bundle(
    save: &sim::SaveState<sim::SimSavePayload>,
    publisher: api::PublisherCheckpoint,
    projection: api::ProjectionCheckpoint<sim::DomainEntityKey>,
) -> NormalSaveBundle {
    let pair = api::PresentationResumeCheckpoint::new(publisher, projection)
        .expect("structurally valid forged checkpoint pair");
    NormalSaveBundle::new(save.clone(), pair).expect("metadata-compatible forged bundle")
}

#[test]
fn forged_staged_live_bindings_and_foreign_content_are_rejected_before_cursor_mutation() {
    let content = content();
    let fixture = two_actor_fixture();
    let mut source = staged_host(0x1234_5678, 0, fixture.clone());
    let empty = NormalAnimationFacts::new();
    let hkey = source.view().hero_key();
    let key1 = source.view().monster_key(sim::monster::MonsterId::new(1));
    assert_eq!(key1, foe_key(0, 1));
    assert_eq!(
        source.view().monster_key(sim::monster::MonsterId::new(2)),
        foe_key(0, 2)
    );
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    let fallen_id = api::PresentationEntityId::new(1, client_generation(0));
    let zombie_id = api::PresentationEntityId::new(2, client_generation(0));

    let first = source.publish_frame(&empty).unwrap();
    assert!(first.is_keyframe());
    let save = source.export_save().unwrap();
    let valid_bundle = source.export_save_bundle().unwrap();
    assert_same_save(valid_bundle.save(), &save);
    let valid_pair = valid_bundle.presentation().clone();
    assert_eq!(valid_pair.validate(), Ok(()));

    // A consumed consumer cursor represents accepted presentation state that
    // must stay byte/state-identical on every rejected load.
    let mut cursor = api::FrameCursor::new();
    cursor.apply(first.clone()).unwrap();
    let consumed_state = snapshot_cursor(&cursor);
    assert_eq!(consumed_state.snapshot.unwrap().seq, 1);

    let source_rng = source.view().rng_snapshots();
    let source_draws = source.view().gameplay_draws();
    let source_snapshot = source.publisher().checkpoint().unwrap();
    let source_history = source.publisher().history_len();
    let source_next_seq = source.publisher().next_sequence().unwrap();
    let source_digest = first.digest();

    let load_staged = |bundle: NormalSaveBundle, cursor: &mut api::FrameCursor| {
        NormalController::load_normal_staged_save_resuming_cursor(
            bundle,
            cursor,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
    };
    let check_unchanged = |cursor: &api::FrameCursor,
                           source: &NormalController,
                           save: &sim::SaveState<sim::SimSavePayload>| {
        assert_eq!(snapshot_cursor(cursor), consumed_state);
        assert_same_save(&source.export_save().unwrap(), save);
        assert_eq!(source.view().rng_snapshots(), source_rng);
        assert_eq!(source.view().gameplay_draws(), source_draws);
        assert_eq!(
            source.publisher().checkpoint().unwrap(),
            source_snapshot,
            "failed loads never publish or mutate source presentation"
        );
        assert_eq!(source.publisher().history_len(), source_history);
        assert_eq!(source.publisher().next_sequence().unwrap(), source_next_seq);
        assert_eq!(source.latest_frame().unwrap().digest(), source_digest);
    };

    // A. Forged unknown Foe id of the right generation: structural validate
    // passes (cannot authenticate actor existence without decode); the staged
    // load rejects typed AdditionalLiveKey before cursor mutation.
    let mut projection = valid_pair.projection.clone();
    let unknown_foe = foe_key(0, 99);
    for (key, _) in &mut projection.live {
        if *key == key1 {
            *key = unknown_foe;
        }
    }
    projection.live.sort_by_key(|(key, _)| *key);
    assert_eq!(projection.live.len(), 3);
    let unknown_bundle = rebuild_forged_bundle(&save, valid_pair.publisher.clone(), projection);
    assert_eq!(unknown_bundle.validate(), Ok(()));
    let unknown_error = load_staged(unknown_bundle.clone(), &mut cursor).unwrap_err();
    assert_eq!(
        unknown_error,
        NormalHostError::AdditionalLiveKey {
            expected: hkey,
            found: unknown_foe
        }
    );
    assert_eq!(
        NormalController::load_normal_staged_save(
            unknown_bundle,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
        .unwrap_err(),
        unknown_error
    );
    check_unchanged(&cursor, &source, &save);

    // B. Forged Foe key of the wrong generation: structural validate types it
    // immediately (no stale-generation live binding survives).
    let wrong_gen_foe = foe_key(9, 1);
    let mut projection = valid_pair.projection.clone();
    for (key, _) in &mut projection.live {
        if *key == key1 {
            *key = wrong_gen_foe;
        }
    }
    projection.live.sort_by_key(|(key, _)| *key);
    let wrong_gen_bundle = rebuild_forged_bundle(&save, valid_pair.publisher.clone(), projection);
    let wrong_gen_error = wrong_gen_bundle.validate().unwrap_err();
    assert_eq!(
        wrong_gen_error,
        NormalHostError::AdditionalLiveKey {
            expected: hkey,
            found: wrong_gen_foe
        }
    );
    assert_eq!(
        load_staged(wrong_gen_bundle, &mut cursor).unwrap_err(),
        wrong_gen_error
    );
    check_unchanged(&cursor, &source, &save);

    // C. Forged hero key of the wrong generation: typed hero mismatch on both
    // hero-only and staged forms, no host and no cursor mutation.
    let wrong_gen_hero = hero_key(9);
    let mut projection = valid_pair.projection.clone();
    for (key, _) in &mut projection.live {
        if *key == hkey {
            *key = wrong_gen_hero;
        }
    }
    projection.live.sort_by_key(|(key, _)| *key);
    let first_other = projection.live[0].0;
    let wrong_hero_bundle = rebuild_forged_bundle(&save, valid_pair.publisher.clone(), projection);
    let wrong_hero_error = wrong_hero_bundle.validate().unwrap_err();
    assert_eq!(
        wrong_hero_error,
        NormalHostError::LiveHeroKeyMismatch {
            expected: hkey,
            found: first_other
        }
    );
    assert_eq!(
        load_staged(wrong_hero_bundle, &mut cursor).unwrap_err(),
        wrong_hero_error
    );
    check_unchanged(&cursor, &source, &save);

    // D. Forged missing hero mapping (structurally valid tombstone ledger).
    let mut publisher = valid_pair.publisher.clone();
    let mut projection = valid_pair.projection.clone();
    publisher.entities.retain(|entity| entity.id != hero_id);
    projection
        .presentation
        .retain(|entity| entity.id != hero_id);
    projection.live.retain(|(key, _)| *key != hkey);
    let missing_hero_bundle = rebuild_forged_bundle(&save, publisher, projection);
    let missing_hero_error = missing_hero_bundle.validate().unwrap_err();
    assert_eq!(
        missing_hero_error,
        NormalHostError::LiveHeroKeyMismatch {
            expected: hkey,
            found: key1
        }
    );
    assert_eq!(
        load_staged(missing_hero_bundle, &mut cursor).unwrap_err(),
        missing_hero_error
    );
    check_unchanged(&cursor, &source, &save);

    // E. Forged missing live actor mapping: structurally valid (slot 1 is a
    // tombstone in both loops) and passes bare validate, but the decoded view
    // proves the Fallen is alive, so the staged load rejects LiveActorMissing.
    let mut publisher = valid_pair.publisher.clone();
    let mut projection = valid_pair.projection.clone();
    publisher.entities.retain(|entity| entity.id != fallen_id);
    projection
        .presentation
        .retain(|entity| entity.id != fallen_id);
    projection.live.retain(|(key, _)| *key != key1);
    let missing_actor_bundle = rebuild_forged_bundle(&save, publisher, projection);
    assert_eq!(missing_actor_bundle.validate(), Ok(()));
    let missing_actor_error = load_staged(missing_actor_bundle.clone(), &mut cursor).unwrap_err();
    assert_eq!(
        missing_actor_error,
        NormalHostError::LiveActorMissing { expected: key1 }
    );
    assert_eq!(
        NormalController::load_normal_staged_save(
            missing_actor_bundle,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
        .unwrap_err(),
        missing_actor_error
    );
    check_unchanged(&cursor, &source, &save);

    // F. Forged wrong monster type identity: Fallen key mapped to the Zombie
    // semantic appearance (generic pair validation accepts it; host rejects).
    let fallen_appearance = normal_actor_appearance(sim::monster::MonsterKind::Fallen1).unwrap();
    let zombie_appearance = normal_actor_appearance(sim::monster::MonsterKind::Zombie1).unwrap();
    let mut publisher = valid_pair.publisher.clone();
    let mut projection = valid_pair.projection.clone();
    for entity in &mut publisher.entities {
        if entity.id == fallen_id {
            entity.appearance = zombie_appearance;
        }
    }
    for entity in &mut projection.presentation {
        if entity.id == fallen_id {
            entity.appearance = zombie_appearance;
        }
    }
    let wrong_type_bundle = rebuild_forged_bundle(&save, publisher, projection);
    assert_eq!(wrong_type_bundle.validate(), Ok(()));
    let wrong_type_error = load_staged(wrong_type_bundle, &mut cursor).unwrap_err();
    assert_eq!(
        wrong_type_error,
        NormalHostError::LiveEntityIdentityMismatch {
            key: key1,
            expected: fallen_appearance,
            found: zombie_appearance
        }
    );
    check_unchanged(&cursor, &source, &save);

    // G. Forged swapped live ids between hero and Fallen (publisher/projection
    // agree, generic validation accepts); authoritative appearance identity
    // exposes the swapped binding.
    let mut projection = valid_pair.projection.clone();
    for (key, id) in &mut projection.live {
        if *key == hkey {
            *id = fallen_id;
        } else if *key == key1 {
            *id = hero_id;
        }
    }
    let swapped_bundle = rebuild_forged_bundle(&save, valid_pair.publisher.clone(), projection);
    assert_eq!(swapped_bundle.validate(), Ok(()));
    let swapped_error = load_staged(swapped_bundle, &mut cursor).unwrap_err();
    assert_eq!(
        swapped_error,
        NormalHostError::LiveEntityIdentityMismatch {
            key: hkey,
            expected: hero_appearance(),
            found: fallen_appearance
        }
    );
    check_unchanged(&cursor, &source, &save);

    // H. Session mismatch is rejected at bundle construction (early metadata
    // validation) for the staged payload too.
    let mut wrong_session = valid_pair.clone();
    wrong_session.publisher.session = client_session(SESSION + 1);
    wrong_session.publisher.snapshot.session = client_session(SESSION + 1);
    assert_eq!(wrong_session.validate(), Ok(()));
    assert_eq!(
        NormalSaveBundle::new(save.clone(), wrong_session).unwrap_err(),
        NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint session does not match save session"
        }
    );

    // I. Generation mismatch: a genuine pair from a generation-9 stream cannot
    // pair with the generation-0 save.
    let mut other_host = staged_host(0x1234_5678, 9, fixture.clone());
    other_host.publish_frame(&empty).unwrap();
    let other_pair = other_host.export_presentation_checkpoint().unwrap();
    assert_eq!(
        NormalSaveBundle::new(save.clone(), other_pair).unwrap_err(),
        NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint generation does not match save generation"
        }
    );

    // J. Foreign encounter content bound into the saved world propagates the
    // authoritative SaveError before any cursor mutation.
    let (header, mut state) = save.clone().into_parts();
    state
        .normal_world
        .as_mut()
        .unwrap()
        .world
        .encounter_content_hash = "00".repeat(32);
    let foreign_save = sim::SaveState::new(header, state);
    let foreign_bundle = NormalSaveBundle::new(foreign_save, valid_pair.clone()).unwrap();
    assert_eq!(foreign_bundle.validate(), Ok(()));
    let foreign_error = load_staged(foreign_bundle, &mut cursor).unwrap_err();
    assert!(
        matches!(
            foreign_error,
            NormalHostError::Save(ref error)
                if matches!(
                    error.as_ref(),
                    sim::SaveError::NormalWorld(
                        sim::normal_world::NormalWorldError::ContentBindingMismatch { .. }
                    )
                )
        ),
        "unexpected foreign content error: {foreign_error:?}"
    );
    check_unchanged(&cursor, &source, &save);

    // K. Mismatched save shape (world marker stripped / world absent) is
    // propagated as typed SaveError before cursor mutation.
    let (header, mut state) = save.clone().into_parts();
    state.normal_payload_kind = None;
    let shape_save = sim::SaveState::new(header, state);
    let shape_bundle = NormalSaveBundle::new(shape_save, valid_pair.clone()).unwrap();
    let shape_error = load_staged(shape_bundle, &mut cursor).unwrap_err();
    assert_eq!(
        shape_error,
        NormalHostError::Save(Box::new(sim::SaveError::InvalidPayload {
            reason: "embedded normal world payload requires explicit normal_payload_kind staged_combat"
        }))
    );
    check_unchanged(&cursor, &source, &save);

    let (header, mut state) = save.clone().into_parts();
    state.normal_world = None;
    let stripped_save = sim::SaveState::new(header, state);
    let stripped_bundle = NormalSaveBundle::new(stripped_save, valid_pair.clone()).unwrap();
    let stripped_error = load_staged(stripped_bundle, &mut cursor).unwrap_err();
    assert_eq!(
        stripped_error,
        NormalHostError::Save(Box::new(sim::SaveError::InvalidPayload {
            reason: "normal_payload_kind staged_combat requires an embedded normal world payload"
        }))
    );
    check_unchanged(&cursor, &source, &save);

    // L. Staged bundle stays rejected through the hero-only loader with its
    // typed SaveError and unchanged cursor.
    let legacy_error = NormalController::load_normal_save_resuming_cursor(
        valid_bundle.clone(),
        &mut cursor,
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap_err();
    assert_eq!(
        legacy_error,
        NormalHostError::Save(Box::new(sim::SaveError::InvalidPayload {
            reason: "normal world save requires load_normal_staged_save with the verified encounter manifest"
        }))
    );
    check_unchanged(&cursor, &source, &save);

    // Valid staged bundle still resumes the consumed cursor from saved seq + 1.
    let mut resumed = load_staged(valid_bundle, &mut cursor).unwrap();
    assert_eq!(cursor.fence_snapshot().unwrap(), first.snapshot());
    assert!(cursor.needs_keyframe());
    let kf = resumed.publish_frame(&empty).unwrap();
    assert!(kf.is_keyframe());
    assert_eq!(kf.snapshot().seq, 2);
    let api::FrameBody::Keyframe(kf_body) = kf.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(kf_body.entities.len(), 3);
    assert_eq!(kf_body.entities[0].id, hero_id);
    assert_eq!(kf_body.entities[1].id, fallen_id);
    assert_eq!(kf_body.entities[2].id, zombie_id);
    let receipt = cursor.apply(kf).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 2);
}

// ---------------------------------------------------------------------------
// 5. Attacking actor projection, checkpoint and staged resume keep exact timing
// ---------------------------------------------------------------------------

#[test]
fn attacking_actor_projection_maps_timed_state_and_resumes_from_save_bundle() {
    let content = content();
    // Zombie 25 units away enters verified Attack mode without any idle/walk
    // guess, exactly as in the accepted projection tests.
    let fixture = NormalStagedFixture::pinned_opening(
        sim::OpeningSkill::FireBolt,
        vec![spawn(
            1,
            sim::monster::MonsterKind::Zombie1,
            0,
            25,
            WorldFacing::NORTH,
        )],
    );
    let mut host = staged_host(0x1234_5678, 0, fixture);
    let empty = NormalAnimationFacts::new();

    let mut attacking = None;
    for _ in 0..30 {
        step(&mut host);
        assert!(
            host.view().normal_world().unwrap().hero_health().is_alive(),
            "hero must survive until the attacking projection boundary"
        );
        let fixture = host.view().normal_staged_fixture().unwrap();
        let actor = fixture.world.actors[0].clone();
        if let sim::normal_world::NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired,
        } = &actor.animation
            && *frame >= 1
        {
            attacking = Some((*attack, *frame, *frames_per_direction, *event_fired, actor));
            break;
        }
    }
    let (attack, frame, frames_per_direction, event_fired, world_actor) =
        attacking.expect("Zombie enters verified Attack mode with a non-zero frame");

    let key = host.view().monster_key(sim::monster::MonsterId::new(1));
    let timing = host
        .view()
        .normal_world()
        .unwrap()
        .actor(sim::monster::MonsterId::new(1))
        .unwrap()
        .definition()
        .attack_timing(attack);
    assert_eq!(timing.fps_numerator(), 25);
    assert_eq!(timing.fps_denominator(), 1);
    assert_eq!(timing.frames_per_direction(), frames_per_direction);
    let mode = match attack {
        sim::monster::AttackMode::A1 => api::TimedAttackMode::A1,
        sim::monster::AttackMode::A2 => api::TimedAttackMode::A2,
    };
    let expected_state = api::ClientTimedAttackState::new(
        mode,
        api::TimedAttackFrameRate::new(25, 1).unwrap(),
        timing.frames_per_direction(),
        timing.event_frame(),
        world_actor.action_clock_units,
    )
    .expect("valid exact source attack state");
    assert_eq!(expected_state.frame, frame);
    assert_eq!(expected_state.event_fired, event_fired);
    assert_eq!(expected_state.validate(), Ok(()));

    let save_before = host.export_save().unwrap();
    let rng_before = host.view().rng_snapshots();
    let draws_before = host.view().gameplay_draws();
    let tick_before = host.view().tick();
    let ui_before = host.view().ui_revision();
    let next_seq_before = host.view().next_expected_seq();

    let inspection = host
        .inspect()
        .expect("attacking actor inspection maps to timed protocol state");
    let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged boundary");
    };
    let boundary_actor = &staged.actors[0];
    assert_eq!(boundary_actor.key, key);
    assert_eq!(
        boundary_actor.animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    assert_eq!(
        boundary_actor.source_animation,
        sim::normal_world::NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired
        }
    );
    assert_same_save(&host.export_save().unwrap(), &save_before);
    assert_eq!(host.view().rng_snapshots(), rng_before);
    assert_eq!(host.view().gameplay_draws(), draws_before);
    assert_eq!(host.view().tick(), tick_before);
    assert_eq!(host.view().ui_revision(), ui_before);
    assert_eq!(host.view().next_expected_seq(), next_seq_before);

    // Publication exports a sealed frame carrying the exact timed state; no
    // projection path mutates authoritative save, RNG, tick, UI or commands.
    let published = host.publish_frame(&empty).unwrap();
    assert_eq!(published.header().schema, api::FRAME_SCHEMA_VERSION);
    assert_eq!(published.header().schema, 5);
    assert!(published.is_keyframe());
    let api::FrameBody::Keyframe(keyframe) = published.body() else {
        panic!("first staged publication is a keyframe");
    };
    api::validate_keyframe_shape(published.header(), keyframe).unwrap();
    let actor_entity = keyframe
        .entities
        .iter()
        .find(|entity| {
            entity.appearance
                == normal_actor_appearance(sim::monster::MonsterKind::Zombie1).unwrap()
        })
        .expect("attacking actor published");
    let actor_id = actor_entity.id;
    assert_eq!(
        actor_entity.animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    let mut cursor = api::FrameCursor::new();
    let receipt = cursor.apply(published.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(
        cursor.entity(actor_id).unwrap().animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    assert_same_save(&host.export_save().unwrap(), &save_before);
    assert_eq!(host.view().rng_snapshots(), rng_before);
    assert_eq!(host.view().gameplay_draws(), draws_before);
    assert_eq!(host.view().tick(), tick_before);
    assert_eq!(host.view().ui_revision(), ui_before);

    // Presentation checkpoint and resumable save bundle carry the timed attack
    // state for both publisher and projection halves.
    let checkpoint = host
        .export_presentation_checkpoint()
        .expect("attack checkpoint exports");
    checkpoint.validate().unwrap();
    let bundle = host
        .export_save_bundle()
        .expect("attack save bundle exports");
    bundle.validate().unwrap();
    assert_same_save(bundle.save(), &save_before);
    let published_actor = bundle
        .presentation()
        .publisher
        .entities
        .iter()
        .find(|entity| entity.id == actor_id)
        .expect("published publisher checkpoint carries actor");
    assert_eq!(
        published_actor.animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    let projected_actor = bundle
        .presentation()
        .projection
        .presentation
        .iter()
        .find(|entity| entity.id == actor_id)
        .expect("projection checkpoint carries actor");
    assert_eq!(
        projected_actor.animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );

    // Authoritative staged restore and host+cursor resume both preserve exact
    // source-timed attack state and continue at saved sequence + 1 with a
    // required fresh keyframe.
    let restored_direct = sim::Game::load_normal_staged_save(
        save_before.clone(),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("authoritative restore at attack frame succeeds");
    let restored_inspection = d2s_host::inspect_view(&restored_direct.view())
        .expect("restored attacking actor still maps losslessly");
    assert_eq!(restored_inspection.actors, inspection.actors);

    let mut resumed_cursor = api::FrameCursor::new();
    let mut resumed = NormalController::load_normal_staged_save_resuming_cursor(
        bundle,
        &mut resumed_cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("staged attack save bundle resumes");
    assert_eq!(
        resumed_cursor.fence_snapshot().unwrap().seq,
        published.snapshot().seq
    );
    assert!(resumed_cursor.needs_keyframe());
    let resumed_keyframe = resumed
        .publish_frame(&empty)
        .expect("resumed host publishes required fresh keyframe");
    assert!(resumed_keyframe.is_keyframe());
    assert_eq!(
        resumed_keyframe.snapshot().seq,
        published.snapshot().seq + 1
    );
    let api::FrameBody::Keyframe(resumed_keyframe_body) = resumed_keyframe.body() else {
        panic!("resumed publication is a keyframe");
    };
    assert_eq!(
        resumed_keyframe_body
            .entities
            .iter()
            .find(|entity| entity.id == actor_id)
            .expect("resumed keyframe contains attacking actor")
            .animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    resumed_cursor.apply(resumed_keyframe).unwrap();
    assert_eq!(
        resumed_cursor.entity(actor_id).unwrap().animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    assert_same_save(&resumed.export_save().unwrap(), &save_before);
    assert_eq!(resumed.view().rng_snapshots(), rng_before);
    assert_eq!(resumed.view().gameplay_draws(), draws_before);
    assert_eq!(resumed.view().tick(), tick_before);
    assert_eq!(resumed.view().ui_revision(), ui_before);

    // The existing typed incompatibilities remain explicit for non-timed
    // actor projection shapes (synthetic Foe / unknown kind are still refused).
}

// ---------------------------------------------------------------------------
// 6. World-less (hero-only) bundle validation remains exactly hero-bound
// ---------------------------------------------------------------------------

#[test]
fn hero_only_bundle_validation_remains_exact_and_legacy_load_accepts() {
    let content = content();
    let mut host = NormalController::new(
        NormalGameInit::fresh_start(0, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    let empty = NormalAnimationFacts::new();
    let first = host.publish_frame(&empty).unwrap();
    assert!(first.is_keyframe());
    let save = host.export_save().unwrap();

    // Direct authoritative Game export bytes match the host save exactly.
    let direct = sim::Game::new_normal(
        NormalGameInit::fresh_start(0, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    assert_same_save(&save, &direct.export_save().unwrap());

    let bundle = host.export_save_bundle().unwrap();
    assert_same_save(bundle.save(), &save);
    assert_eq!(bundle.validate(), Ok(()));
    let hkey = host.view().hero_key();
    assert_eq!(
        bundle.presentation().projection.live,
        vec![(
            hkey,
            api::PresentationEntityId::new(0, client_generation(0))
        )]
    );

    // Forged extra Foe live key on a world-less save is still rejected by the
    // bare structural validate and by both legacy loads, cursor untouched.
    let mut publisher = bundle.presentation().publisher.clone();
    let mut projection = bundle.presentation().projection.clone();
    let mut extra_entity = publisher.entities[0].clone();
    extra_entity.id = api::PresentationEntityId::new(1, client_generation(0));
    publisher.entities.push(extra_entity.clone());
    publisher.used_slots.push(1);
    publisher.max_used_slot = Some(1);
    projection.next_slot = 2;
    projection.presentation.push(extra_entity);
    let foreign = foe_key(0, 1);
    projection.live.push((
        foreign,
        api::PresentationEntityId::new(1, client_generation(0)),
    ));
    let leaked_bundle = rebuild_forged_bundle(&save, publisher, projection);
    let expected = NormalHostError::AdditionalLiveKey {
        expected: hkey,
        found: foreign,
    };
    assert_eq!(leaked_bundle.validate().unwrap_err(), expected);
    let mut cursor = api::FrameCursor::new();
    cursor.apply(first).unwrap();
    let before = snapshot_cursor(&cursor);
    assert_eq!(
        NormalController::load_normal_save_resuming_cursor(
            leaked_bundle.clone(),
            &mut cursor,
            content.base_manifest(),
            content.opening_manifest(),
        )
        .unwrap_err(),
        expected
    );
    assert_eq!(snapshot_cursor(&cursor), before);
    assert_eq!(
        NormalController::load_normal_save(
            leaked_bundle,
            content.base_manifest(),
            content.opening_manifest()
        )
        .unwrap_err(),
        expected
    );

    // Valid world-less bundle still loads and resumes at saved seq + 1.
    let mut loaded = NormalController::load_normal_save_resuming_cursor(
        bundle.clone(),
        &mut cursor,
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    assert_eq!(cursor.fence_snapshot().unwrap().seq, 1);
    assert!(cursor.needs_keyframe());
    let kf = loaded.publish_frame(&empty).unwrap();
    assert!(kf.is_keyframe());
    assert_eq!(kf.snapshot().seq, 2);
    let api::FrameBody::Keyframe(kf_body) = kf.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(kf_body.entities.len(), 1);
    assert_eq!(
        kf_body.entities[0].id,
        api::PresentationEntityId::new(0, client_generation(0))
    );
    let receipt = cursor.apply(kf).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.entity_count(), 1);
    assert_same_save(&loaded.export_save().unwrap(), &save);
    assert_eq!(loaded.view().mode(), GameModeKind::Normal);
    assert!(matches!(
        loaded.inspect().unwrap().actors,
        NormalActorBoundary::NoActiveWorld
    ));

    // The encounter-aware route handles a genuine world-less legacy bundle too,
    // without promoting it to a combat fixture or changing authoritative bytes.
    // A fresh cursor must still require and accept a complete restored keyframe.
    let mut legacy_cursor = api::FrameCursor::new();
    let mut staged_compatible = NormalController::load_normal_staged_save_resuming_cursor(
        bundle,
        &mut legacy_cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    assert!(legacy_cursor.needs_keyframe());
    assert!(legacy_cursor.snapshot().is_none());
    assert!(legacy_cursor.ui().is_none());
    assert_eq!(legacy_cursor.fence_snapshot().unwrap().seq, 1);
    assert_eq!(legacy_cursor.entity_count(), 0);
    assert_same_save(&staged_compatible.export_save().unwrap(), &save);
    assert!(matches!(
        staged_compatible.inspect().unwrap().actors,
        NormalActorBoundary::NoActiveWorld
    ));
    let staged_kf = staged_compatible.publish_frame(&empty).unwrap();
    assert!(staged_kf.is_keyframe());
    assert_eq!(staged_kf.snapshot().seq, 2);
    assert_eq!(
        legacy_cursor.apply(staged_kf).unwrap().outcome,
        api::ApplyOutcome::KeyframeApplied
    );
    assert_eq!(legacy_cursor.entity_count(), 1);
}
