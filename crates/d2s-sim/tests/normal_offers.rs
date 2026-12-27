//! Authoritative Normal level-2 upgrade offer tests through public controller paths.
//!
//! All fixtures use the compiled-in verified `d2rust.normal-runtime/1` bundle. Normal offers
//! are generated from the authoritative world-owned pending level-up after a completed tick;
//! the only supported card effect in this increment is the held Fire/Ice rank 1 -> 2 upgrade.
//! Other cards stay in the immutable hand and fail explicitly or can be skipped with the
//! bounded per-run skip counter.

use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_model::geometry::{UnitVector, WorldPoint};
use d2s_model::{ClientCommand, CommandEnvelope, CommandId, SaveState, SessionId, Tick};
use d2s_sim::game::{
    Game, LevelUpOffer, NormalGameInit, NormalProfileIdentity, NormalStagedFixture, PlayState,
    SimError, StepReport, TickOutcome,
};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::normal_offers::{
    NORMAL_OFFER_SKIP_LIMIT, NormalOfferError, NormalOfferRuntime, OfferCardApplication,
    OfferCardKey, OfferCardUnsupported, OfferCreationKind, OfferEpoch, OfferHand, card_application,
    roll_normal_level_two_offer,
};
use d2s_sim::normal_upgrades::{CardKey, UnsupportedCardEffect, level_two_pool};
use d2s_sim::normal_world::{
    NormalCombatWorld, NormalWorldError, OpeningSkillSelection, StagedSpawnRequest,
};
use d2s_sim::opening::{OpeningSkill, SORCERESS_OPENING_HAND};
use d2s_sim::pickups::PickupError;
use d2s_sim::projection::UiProjectionScreen;
use d2s_sim::rng::RngError;
use d2s_sim::save::{SaveError, SimSavePayload};
use d2s_sim::skill_casts::{SkillCastError, SkillCastState, SkillKind, SkillRank, SkillRules};
use serde_json::{Value, json};

const SESSION: u64 = 4242;

fn bundle() -> ValidatedNormalContentBundle {
    normal_static_content().expect("compiled-in verified normal-runtime bundle")
}

fn session() -> SessionId {
    SessionId::new(SESSION).unwrap()
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).unwrap()
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).expect("bounded unit point")
}

fn spawn(id: u32, kind: MonsterKind, x: i32, y: i32) -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(id),
        kind,
        point_units(x, y),
        UnitVector::EAST,
    )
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
    .expect("staged Normal game constructs")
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

fn load_staged(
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

fn load_staged_ok(content: &ValidatedNormalContentBundle, save: SaveState<SimSavePayload>) -> Game {
    load_staged(content, save).expect("staged save loads")
}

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

/// Tick-1 pinned-opening fixture with 4 XP already collected and one collectible gem at the
/// hero point. Tick 2's normal world pickup step then crosses the authoritative 5-XP level-2
/// threshold (gem value 1) or the 14-XP level-3 threshold with two pending levels (value 10).
fn prep_tick1_game(
    content: &ValidatedNormalContentBundle,
    seed: u32,
    opener: OpeningSkill,
    spawns: Vec<StagedSpawnRequest>,
    gem_value: u64,
) -> Game {
    let mut game = staged_game(
        content,
        seed,
        NormalStagedFixture::pinned_opening(opener, spawns),
    );
    step_ok(&mut game);
    let save = rebuild_with_payload(&game, |value| {
        let world = &mut value["normal_world"]["world"];
        world["experience"] =
            json!({"schema_version": 1, "level": 1, "total_xp": 4, "pending_level_ups": 0});
        world["gems"] = json!({
            "schema_version": 1,
            "next_id": 2,
            "gems": [{
                "id": 1,
                "position": {"x": 0, "y": 0},
                "value_xp": gem_value,
                "worth_xp": gem_value,
                "magnet": false
            }]
        });
        value["hero"]["xp"] = json!(4);
        value["hero"]["pending_level_ups"] = json!(0);
        value["normal"]["level"] = json!(1);
    });
    load_staged_ok(content, save)
}

fn open_normal_offer(
    content: &ValidatedNormalContentBundle,
    seed: u32,
    opener: OpeningSkill,
    spawns: Vec<StagedSpawnRequest>,
    gem_value: u64,
) -> (Game, StepReport) {
    let mut game = prep_tick1_game(content, seed, opener, spawns, gem_value);
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(2));
    assert!(matches!(
        &report.post_state,
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::NormalLevelUp && level.hand.is_some()
    ));
    (game, report)
}

fn open_offer_with_key(
    content: &ValidatedNormalContentBundle,
    opener: OpeningSkill,
    target_key: &str,
    spawns: Vec<StagedSpawnRequest>,
    gem_value: u64,
) -> (Game, StepReport, OfferHand, u8) {
    for seed in 0..512u32 {
        let mut game = prep_tick1_game(content, seed, opener, spawns.clone(), gem_value);
        let report = step_ok(&mut game);
        let found = match &report.post_state {
            PlayState::LevelUp(level) => level.hand.as_ref().and_then(|hand| {
                hand.offered_card_keys
                    .iter()
                    .position(|key| key.canonical() == target_key)
                    .map(|index| (hand.clone(), index as u8))
            }),
            _ => None,
        };
        if let Some((hand, index)) = found {
            return (game, report, hand, index);
        }
    }
    panic!("no seed opened a hand containing {target_key}");
}

fn offer_hand(game: &Game) -> OfferHand {
    game.view()
        .offer_hand()
        .expect("offer hand identity")
        .clone()
}

fn assert_save_rejected_reason(
    content: &ValidatedNormalContentBundle,
    save: SaveState<SimSavePayload>,
    expected_reason: &str,
) {
    match load_staged(content, save) {
        Err(SaveError::InvalidPayload { reason }) => assert_eq!(reason, expected_reason),
        other => panic!("expected InvalidPayload({expected_reason}), got {other:?}"),
    }
}

fn decode_save(value: Value) -> SaveState<SimSavePayload> {
    serde_json::from_value(value).expect("strict save decode")
}

// ---------------------------------------------------------------------------
// 1. Offer generation, immutable identity, ten canonical draws, opening unchanged
// ---------------------------------------------------------------------------

#[test]
fn normal_level_two_offer_uses_ten_gameplay_draws_and_full_pool_for_each_opener() {
    let content = bundle();
    for opener in [
        OpeningSkill::FireBolt,
        OpeningSkill::ChargedBolt,
        OpeningSkill::IceBolt,
    ] {
        let mut before = prep_tick1_game(&content, 0x1234_5678, opener, Vec::new(), 1);
        let draws_before = before.view().gameplay_draws();
        let rng_before = before.view().rng_snapshots();
        let report = step_ok(&mut before);
        assert_eq!(report.tick, tick(2));
        let PlayState::LevelUp(level) = &report.post_state else {
            panic!("normal level-up offer expected");
        };
        assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
        assert_eq!(level.offer_tick, tick(2));
        assert!(level.cards.is_empty());
        let hand = level.hand.as_ref().expect("immutable hand identity");
        assert_eq!(hand.schema_version, 1);
        assert_eq!(hand.creation, OfferCreationKind::NormalLevelUp);
        assert_eq!(hand.opened_tick, tick(2));
        assert_eq!(hand.opener, Some(opener));
        assert_eq!(
            hand.offer_epoch.get(),
            1,
            "pinned fixture has no opening epoch"
        );
        assert_eq!(hand.roll_raw_draws.len(), 10);
        assert_eq!(hand.offered_card_keys.len(), 3);
        hand.validate_structure()
            .expect("hand recomputes exact roll");

        // The hand is drawn from the complete preserved source pool, without filtering
        // unsupported cards: all keys are distinct members of the canonical pool order.
        let pool = level_two_pool(opener);
        for key in hand.offered_card_keys {
            assert!(pool.iter().any(|card| card.key == key.card_key()));
        }
        let mut unique: Vec<&str> = hand
            .offered_card_keys
            .iter()
            .map(|key| key.canonical())
            .collect();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 3);

        // Exact ten gameplay draws were consumed on the canonical named stream; no hidden
        // items/shattered/clock draws.
        let rng_after = before.view().rng_snapshots();
        assert_eq!(rng_after[0].draws, draws_before + 10);
        assert_eq!(rng_after[1], rng_before[1]);
        assert_eq!(rng_after[2], rng_before[2]);
        let recomputed = roll_normal_level_two_offer(
            opener,
            &hand.roll_raw_draws.as_slice().try_into().unwrap(),
            Some(d2s_sim::ids::RunSeed::new(0x1234_5678)),
        )
        .unwrap();
        let recomputed_keys: Vec<&str> = recomputed
            .offered
            .iter()
            .map(|offer| offer.card_key.canonical())
            .collect();
        assert_eq!(
            recomputed_keys,
            hand.offered_card_keys
                .iter()
                .map(|key| key.canonical())
                .collect::<Vec<_>>()
        );

        // World-owned pending was consumed at display/roll, not at pick; XP/life were already
        // applied by the pickup phase and are unchanged by the offer.
        let view = before.view();
        let world = view.normal_world().unwrap();
        assert_eq!(world.level(), 2);
        assert_eq!(world.total_xp(), 5);
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(world.hero_health().current(), 168);
        assert_eq!(world.hero_health().max(), 168);
        assert_eq!(before.view().hero().pending_level_ups, 0);
        assert_eq!(
            before
                .view()
                .normal_offer_runtime()
                .unwrap()
                .next_offer_epoch
                .get(),
            2
        );
        assert_eq!(
            before.view().normal_offer_runtime().unwrap().skip_remaining,
            NORMAL_OFFER_SKIP_LIMIT
        );
        assert!(report.events.iter().any(|event| matches!(
            event,
            d2s_sim::SimEvent::OfferOpened {
                offer: LevelUpOffer::NormalLevelUp,
                cards,
                hand: Some(opened),
                offer_tick,
            } if cards.is_empty() && opened == hand && *offer_tick == tick(2)
        )));

        // Projection is explicit about the new offer kind and never misreports it as opening.
        let UiProjectionScreen::LevelUp(level_ui) = before.view().ui_projection().screen else {
            panic!("level-up screen expected");
        };
        assert_eq!(level_ui.offer, LevelUpOffer::NormalLevelUp);
        assert!(!level_ui.unsupported_non_opening);
        assert!(level_ui.offers.is_empty());

        // Immutable hand/epoch/runtime/ranks survive save/load byte-exactly.
        let save = before.export_save().unwrap();
        let loaded = load_staged_ok(&content, save.clone());
        assert_eq!(loaded.export_save().unwrap(), save);
        assert_eq!(loaded.view().offer_hand(), Some(hand));
        assert_eq!(
            loaded.view().normal_offer_runtime(),
            before.view().normal_offer_runtime()
        );
        assert!(matches!(
            loaded.view().state(),
            PlayState::LevelUp(level)
                if level.offer == LevelUpOffer::NormalLevelUp
                    && level.hand.as_ref() == Some(hand)
        ));
    }
}

#[test]
fn opening_first_hand_identity_unchanged_and_epoch_advances_for_next_offer() {
    let content = bundle();
    let mut game = staged_game(
        &content,
        0x0BAD_5EED,
        NormalStagedFixture::canonical_first_hand(Vec::new()),
    );
    let tick1 = step_ok(&mut game);
    assert_eq!(tick1.tick, tick(1));
    let PlayState::LevelUp(level) = &tick1.post_state else {
        panic!("opening first pick expected");
    };
    assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
    assert_eq!(level.cards, SORCERESS_OPENING_HAND);
    let hand = level.hand.as_ref().expect("opening immutable identity");
    assert_eq!(hand.creation, OfferCreationKind::OpeningFirstPick);
    assert_eq!(hand.offer_epoch.get(), 1);
    assert_eq!(hand.opened_tick, tick(1));
    assert_eq!(
        hand.offered_card_keys,
        d2s_sim::normal_offers::OPENING_HAND_CARD_KEYS
    );
    assert!(hand.roll_raw_draws.is_empty());
    assert_eq!(hand.opener, None);
    hand.validate_structure().unwrap();
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(
        game.view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        2
    );
    // Picking the opening card consumes no RNG/time and does not reuse the opening epoch.
    admit(&mut game, 1, 0, ClientCommand::PickCard { index: 0 });
    let picked = game.apply_between_tick_commands().unwrap();
    assert!(matches!(picked.state, PlayState::Playing));
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(game.view().tick(), tick(1));
    assert_eq!(
        game.view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        2
    );

    // Continue to tick 2, then stage the 4 XP + 1 XP gem state at tick 2 and step tick 3 to
    // open the first normal offer: its epoch must be 2 (opening epoch 1 was not reused).
    step_ok(&mut game);
    assert_eq!(game.view().tick(), tick(2));
    let save = rebuild_with_payload(&game, |value| {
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
        value["hero"]["pending_level_ups"] = json!(0);
        value["normal"]["level"] = json!(1);
    });
    let mut game = load_staged_ok(&content, save);
    let tick3 = step_ok(&mut game);
    assert_eq!(tick3.tick, tick(3));
    let PlayState::LevelUp(level) = &tick3.post_state else {
        panic!("normal offer expected at tick 3");
    };
    assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
    let hand = level.hand.as_ref().unwrap();
    assert_eq!(hand.offer_epoch.get(), 2);
    assert_eq!(hand.opened_tick, tick(3));
    assert_eq!(
        game.view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        3
    );
    assert_eq!(hand.creation, OfferCreationKind::NormalLevelUp);
}

// ---------------------------------------------------------------------------
// 2. Supported held Fire/Ice rank 1 -> 2 effect through real controller flow
// ---------------------------------------------------------------------------

#[test]
fn fire_level_two_pick_preserves_cooldown_and_next_auto_cast_uses_upgraded_damage() {
    let content = bundle();
    let spawns = vec![spawn(1, MonsterKind::Zombie1, 120, 0)];
    let (mut game, _report, hand, index) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        spawns,
        1,
    );
    let view = game.view();
    let world = view.normal_world().unwrap();
    assert_eq!(
        world.skills().rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    // Tick 1 cast reset Fire's level-1 recharge to 24_500; tick 2 decremented once to 23_500.
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        23_500
    );
    assert_eq!(world.projectiles().projectiles().len(), 1);
    assert_eq!(world.projectiles().projectiles()[0].damage(), 21);
    assert_eq!(game.view().normal_world().unwrap().level(), 2);
    assert_eq!(game.view().normal_world().unwrap().pending_level_ups(), 0);
    let draws_before_pick = game.view().gameplay_draws();
    let rng_before_pick = game.view().rng_snapshots();
    let save_before_pick = game.export_save().unwrap();

    // Typed view validation: supported card accepts the exact epoch/index/key, rejects stale
    // epoch/key mismatch without mutation.
    assert_eq!(
        game.view()
            .validate_normal_offer_pick(
                hand.offer_epoch,
                index,
                hand.offered_card_keys[usize::from(index)]
            )
            .unwrap(),
        hand.offered_card_keys[usize::from(index)]
    );
    let wrong_epoch = OfferEpoch::try_new(hand.offer_epoch.get() + 1).unwrap();
    assert!(matches!(
        game.view().validate_normal_offer_pick(
            wrong_epoch,
            index,
            hand.offered_card_keys[usize::from(index)]
        ),
        Err(NormalOfferError::StaleOffer { .. })
    ));
    let wrong_key = if hand.offered_card_keys[usize::from(index)].canonical() == "skill:fireBolt" {
        OfferCardKey::parse("passive:vitality").unwrap()
    } else {
        OfferCardKey::parse("skill:fireBolt").unwrap()
    };
    assert!(matches!(
        game.view()
            .validate_normal_offer_pick(hand.offer_epoch, index, wrong_key),
        Err(NormalOfferError::CardKeyMismatch { .. })
    ));
    assert_eq!(game.export_save().unwrap(), save_before_pick);

    admit(&mut game, 10, 0, ClientCommand::PickCard { index });
    let picked = game.apply_between_tick_commands().unwrap();
    assert_eq!(picked.tick, tick(2));
    assert_eq!(picked.applied.len(), 1);
    assert!(matches!(picked.state, PlayState::Playing));
    assert!(picked.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::CardPicked { card, index: picked_index }
            if *picked_index == index
                && card.skill == OpeningSkill::FireBolt
                && card.level == 2
    )));

    // Picking consumes no RNG/time; only rank changes; existing cooldown is preserved exactly.
    let after_pick = game.view();
    assert_eq!(after_pick.tick(), tick(2));
    assert_eq!(after_pick.gameplay_draws(), draws_before_pick);
    assert_eq!(after_pick.rng_snapshots(), rng_before_pick);
    let world = after_pick.normal_world().unwrap();
    assert_eq!(
        world.skills().rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        23_500,
        "rank upgrade must not reset/preserve-clamp the existing cooldown"
    );
    assert_eq!(
        after_pick
            .hero()
            .action
            .as_ref()
            .unwrap()
            .cooldown
            .remaining_units(),
        23_500
    );
    assert_eq!(
        after_pick.hero().action.as_ref().unwrap().skill,
        OpeningSkill::FireBolt
    );
    assert_eq!(world.level(), 2);
    assert_eq!(world.pending_level_ups(), 0);
    assert_eq!(world.total_xp(), 5);
    assert_eq!(world.hero_health().current(), 168);
    assert_eq!(world.projectiles().projectiles().len(), 1);
    assert_eq!(world.projectiles().projectiles()[0].damage(), 21);
    assert_eq!(
        after_pick
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        2
    );
    assert!(after_pick.offer_hand().is_none());

    // Save/load restores rank+role-bound state and the preserved cooldown (which is a rank-1
    // reachable value above no new recharge clamp), then resumes identically.
    let save_after_pick = game.export_save().unwrap();
    let json = serde_json::to_value(&save_after_pick).unwrap();
    assert_eq!(
        json["state"]["normal_world"]["world"]["skills"]["schema_version"],
        json!(2)
    );
    assert_eq!(
        json["state"]["normal_world"]["world"]["skills"]["ranks"],
        json!([2, 0, 0])
    );
    let mut loaded = load_staged_ok(&content, save_after_pick.clone());
    assert_eq!(loaded.export_save().unwrap(), save_after_pick);
    assert_eq!(
        loaded
            .view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    assert_eq!(
        loaded
            .view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        23_500
    );

    // Continue both identically: old in-flight projectile hits for level-1 damage 21 (42 half;
    // Zombie 76 -> 34 half); next auto-cast at tick 26 uses rank-2 damage 25 and recharge
    // 23,460 (with 500-unit overshoot carry => 22,960 remaining), then kills the Zombie.
    let mut saw_rank1_hit = false;
    let mut saw_rank2_cast = false;
    let mut saw_rank2_hit = false;
    let mut tick_of_rank2_cast = None;
    for raw_tick in 3..=60u64 {
        let original = step_ok(&mut game);
        let restored = step_ok(&mut loaded);
        assert_eq!(original, restored);
        assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
        let outcome = report_world_outcome(&original);
        for cast in &outcome.skill_phase.casts {
            assert_eq!(cast.skill, SkillKind::FireBolt);
        }
        for created in &outcome.skill_phase.created {
            if created.skill == SkillKind::FireBolt && created.damage == 25 {
                assert_eq!(
                    raw_tick, 26,
                    "rank-2 recharge 23_460 takes effect on next cast"
                );
                assert_eq!(
                    outcome.skill_phase.casts[0].cooldown_remaining_units,
                    22_960
                );
                tick_of_rank2_cast = Some(raw_tick);
                saw_rank2_cast = true;
            }
        }
        for hit in &outcome.hits {
            match hit.damage.damage.amount() {
                21 => {
                    assert_eq!(hit.damage.skill, SkillKind::FireBolt);
                    assert_eq!(hit.applied_half, 42);
                    assert!(!hit.killed);
                    assert_eq!(hit.actor_health_after.current(), 34);
                    saw_rank1_hit = true;
                }
                25 => {
                    assert_eq!(hit.damage.skill, SkillKind::FireBolt);
                    assert!(hit.killed);
                    assert_eq!(hit.actor_health_after.current(), 0);
                    saw_rank2_hit = true;
                }
                other => panic!("unexpected Fire damage amount {other}"),
            }
        }
        assert_eq!(
            game.view()
                .normal_world()
                .unwrap()
                .skills()
                .rank_of_skill(SkillKind::FireBolt),
            Some(SkillRank::LEVEL_TWO)
        );
    }
    assert!(
        saw_rank1_hit,
        "in-flight level-1 projectile keeps damage 21"
    );
    assert!(
        saw_rank2_cast,
        "next auto cast uses rank-2 damage 25/recharge 23_460"
    );
    assert!(saw_rank2_hit, "rank-2 hit kills the remaining Zombie");
    assert_eq!(tick_of_rank2_cast, Some(26));
    assert!(game.view().normal_world().unwrap().hero_health().is_alive());
}

#[test]
fn ice_level_two_pick_preserves_cooldown_and_next_auto_cast_uses_21_damage_33480_recharge() {
    let content = bundle();
    let spawns = vec![spawn(1, MonsterKind::Zombie1, 120, 0)];
    let (mut game, _report, hand, index) =
        open_offer_with_key(&content, OpeningSkill::IceBolt, "skill:iceBolt", spawns, 1);
    let view = game.view();
    let world = view.normal_world().unwrap();
    assert_eq!(
        world.skills().rank_of_skill(SkillKind::IceBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    // Tick 1 cast reset Ice's level-1 recharge to 35_000; tick 2 decremented once to 34_000.
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::IceBolt)
            .remaining_units(),
        34_000
    );
    let draws_before_pick = game.view().gameplay_draws();
    let rng_before_pick = game.view().rng_snapshots();
    let epoch = hand.offer_epoch;

    admit(&mut game, 11, 0, ClientCommand::PickCard { index });
    let picked = game.apply_between_tick_commands().unwrap();
    assert_eq!(picked.applied.len(), 1);
    assert!(matches!(picked.state, PlayState::Playing));
    assert_eq!(game.view().gameplay_draws(), draws_before_pick);
    assert_eq!(game.view().rng_snapshots(), rng_before_pick);
    {
        let view = game.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world.skills().rank_of_skill(SkillKind::IceBolt),
            Some(SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(SkillKind::IceBolt)
                .remaining_units(),
            34_000
        );
    }
    assert_eq!(
        game.view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        epoch.get() + 1
    );

    let save = game.export_save().unwrap();
    let mut loaded = load_staged_ok(&content, save.clone());
    assert_eq!(loaded.export_save().unwrap(), save);

    let mut saw_rank1_hit = false;
    let mut saw_rank2_cast = false;
    let mut saw_rank2_hit = false;
    for raw_tick in 3..=70u64 {
        let original = step_ok(&mut game);
        let restored = step_ok(&mut loaded);
        assert_eq!(original, restored);
        assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
        let outcome = report_world_outcome(&original);
        for created in &outcome.skill_phase.created {
            if created.skill == SkillKind::IceBolt && created.damage == 21 {
                assert_eq!(raw_tick, 36, "34_000 cooldown decrements ready at tick 36");
                let cast = &outcome.skill_phase.casts[0];
                assert_eq!(cast.skill, SkillKind::IceBolt);
                assert_eq!(cast.cooldown_remaining_units, 33_480);
                assert_eq!(
                    created.hits_remaining, 2,
                    "Ice Bolt level-2 keeps pierce count 1"
                );
                saw_rank2_cast = true;
            }
        }
        for hit in &outcome.hits {
            match hit.damage.damage.amount() {
                18 => {
                    assert_eq!(hit.damage.skill, SkillKind::IceBolt);
                    assert_eq!(hit.applied_half, 36);
                    assert!(!hit.killed);
                    assert_eq!(hit.actor_health_after.current(), 40);
                    saw_rank1_hit = true;
                }
                21 => {
                    assert_eq!(hit.damage.skill, SkillKind::IceBolt);
                    assert!(hit.killed);
                    assert_eq!(hit.actor_health_after.current(), 0);
                    saw_rank2_hit = true;
                }
                other => panic!("unexpected Ice damage amount {other}"),
            }
        }
    }
    assert!(saw_rank1_hit);
    assert!(
        saw_rank2_cast,
        "rank-2 cast uses damage 21 and recharge 33_480"
    );
    assert!(saw_rank2_hit);
}

#[test]
fn published_rank_two_rules_match_catalog_and_charged_remains_unsupported() {
    let content = bundle();
    let rules = SkillRules::from_manifest(content.opening_manifest()).unwrap();
    let fire1 = rules
        .rule_for_rank(SkillKind::FireBolt, SkillRank::LEVEL_ONE)
        .unwrap();
    let fire2 = rules
        .rule_for_rank(SkillKind::FireBolt, SkillRank::LEVEL_TWO)
        .unwrap();
    assert_eq!(fire1.damage(), 21);
    assert_eq!(fire1.recharge_units(), 25_500);
    assert_eq!(fire2.damage(), 25);
    assert_eq!(fire2.recharge_units(), 23_460);
    assert_eq!(fire2.projectile_count(), 1);
    assert_eq!(fire2.pierce_count(), 0);
    assert_eq!(fire2.speed_units_per_second(), 420);
    assert_eq!(fire2.radius(), fire1.radius());
    assert_eq!(fire2.lifetime_units(), fire1.lifetime_units());
    assert_eq!(fire2.chill_units(), None);

    let ice1 = rules
        .rule_for_rank(SkillKind::IceBolt, SkillRank::LEVEL_ONE)
        .unwrap();
    let ice2 = rules
        .rule_for_rank(SkillKind::IceBolt, SkillRank::LEVEL_TWO)
        .unwrap();
    assert_eq!(ice1.damage(), 18);
    assert_eq!(ice1.recharge_units(), 36_000);
    assert_eq!(ice2.damage(), 21);
    assert_eq!(ice2.recharge_units(), 33_480);
    assert_eq!(ice2.pierce_count(), 1);
    assert_eq!(ice2.chill_units(), Some(36_000));
    assert_eq!(ice2.speed_units_per_second(), 320);
    assert_eq!(ice2.radius(), ice1.radius());
    assert_eq!(ice2.lifetime_units(), ice1.lifetime_units());

    assert_eq!(
        rules.rule_for_rank(SkillKind::ChargedBolt, SkillRank::LEVEL_TWO),
        Err(SkillCastError::UnsupportedSkillRank {
            kind: SkillKind::ChargedBolt,
            rank: 2,
        })
    );
    assert!(SkillRank::try_new(0).is_err());
    assert!(SkillRank::try_new(3).is_err());
    let mut charged = SkillCastState::new([false, true, false]);
    let before = charged.clone();
    assert!(matches!(
        charged.upgrade_level_one_to_two(SkillKind::ChargedBolt),
        Err(SkillCastError::UnsupportedSkillRank { .. })
    ));
    assert_eq!(charged, before);
    let mut fire = SkillCastState::new([true, false, false]);
    assert_eq!(
        fire.upgrade_level_one_to_two(SkillKind::FireBolt),
        Ok(SkillRank::LEVEL_TWO)
    );
    assert!(matches!(
        fire.upgrade_level_one_to_two(SkillKind::FireBolt),
        Err(SkillCastError::SkillRankNotLevelOne { found: 2, .. })
    ));
    let mut empty = SkillCastState::new([false, false, false]);
    assert!(matches!(
        empty.upgrade_level_one_to_two(SkillKind::IceBolt),
        Err(SkillCastError::SkillNotKnown { .. })
    ));
}

// ---------------------------------------------------------------------------
// 3. Unsupported cards remain explicit and never no-op/auto-pick
// ---------------------------------------------------------------------------

#[test]
fn unsupported_cards_stay_in_hand_fail_typed_and_preserve_state() {
    let content = bundle();
    let (mut game, _report) = open_normal_offer(&content, 0, OpeningSkill::FireBolt, Vec::new(), 1);
    let hand = offer_hand(&game);
    let pool = level_two_pool(OpeningSkill::FireBolt);
    let mut unsupported = None;
    for (index, key) in hand.offered_card_keys.iter().enumerate() {
        let application = game
            .view()
            .normal_offer_card_application(index as u8)
            .unwrap();
        let pool_card = pool
            .iter()
            .find(|card| card.key == key.card_key())
            .expect("offered key belongs to pool");
        if key.canonical() == "skill:fireBolt" {
            assert_eq!(
                application,
                OfferCardApplication::SupportedHeldSkillLevelTwo {
                    opener: OpeningSkill::FireBolt,
                    skill: SkillKind::FireBolt,
                    from_rank: SkillRank::LEVEL_ONE,
                    to_rank: SkillRank::LEVEL_TWO,
                }
            );
        } else {
            match pool_card.application {
                d2s_sim::normal_upgrades::CardApplication::Unsupported(reason) => {
                    assert_eq!(
                        application,
                        OfferCardApplication::Unsupported(OfferCardUnsupported::Catalog(reason))
                    );
                }
                d2s_sim::normal_upgrades::CardApplication::FoundationDataOnly => {
                    panic!("non-held card unexpectedly foundation-data-only");
                }
            }
            unsupported.get_or_insert(index as u8);
        }
    }
    let unsupported_index = unsupported.expect("at least one non-held offered card");

    // Pure application resolution preserves explicit catalog reasons for every other pool card.
    let held_rank = Some(SkillRank::LEVEL_ONE);
    let expect_catalog = |key: &str, reason: UnsupportedCardEffect| {
        assert_eq!(
            card_application(
                OpeningSkill::FireBolt,
                OfferCardKey::parse(key).unwrap(),
                held_rank
            ),
            Ok(OfferCardApplication::Unsupported(
                OfferCardUnsupported::Catalog(reason)
            ))
        );
    };
    expect_catalog(
        "skill:iceBolt",
        UnsupportedCardEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
    );
    expect_catalog(
        "skill:frozenArmor",
        UnsupportedCardEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
    );
    expect_catalog(
        "passive:vitality",
        UnsupportedCardEffect::PassiveEffectApplicationNotImplemented {
            passive: d2s_sim::normal_upgrades::PassiveId::Vitality,
        },
    );
    expect_catalog(
        "passive:warmth",
        UnsupportedCardEffect::PassiveEffectApplicationNotImplemented {
            passive: d2s_sim::normal_upgrades::PassiveId::Warmth,
        },
    );
    assert_eq!(
        card_application(
            OpeningSkill::FireBolt,
            OfferCardKey::parse("skill:fireBolt").unwrap(),
            Some(SkillRank::LEVEL_TWO)
        ),
        Ok(OfferCardApplication::Unsupported(
            OfferCardUnsupported::HeldSkillNotAtLevelOne {
                skill: OpeningSkill::FireBolt,
                rank: 2,
            }
        ))
    );

    let baseline = game.export_save().unwrap();
    let rng_before = game.view().rng_snapshots();
    let key_at_index = hand.offered_card_keys[usize::from(unsupported_index)];
    assert!(matches!(
        game.view()
            .validate_normal_offer_pick(hand.offer_epoch, unsupported_index, key_at_index),
        Err(NormalOfferError::CardUnsupported { .. })
    ));
    assert!(matches!(
        game.view().validate_normal_offer_pick(
            OfferEpoch::try_new(hand.offer_epoch.get() + 1).unwrap(),
            unsupported_index,
            key_at_index
        ),
        Err(NormalOfferError::StaleOffer { .. })
    ));
    let mismatch_key = if key_at_index.canonical() == "passive:vitality" {
        OfferCardKey::parse("skill:frozenArmor").unwrap()
    } else {
        OfferCardKey::parse("passive:vitality").unwrap()
    };
    assert!(matches!(
        game.view()
            .validate_normal_offer_pick(hand.offer_epoch, unsupported_index, mismatch_key),
        Err(NormalOfferError::CardKeyMismatch { .. })
    ));
    assert!(matches!(
        game.view()
            .validate_normal_offer_pick(hand.offer_epoch, 9, hand.offered_card_keys[0]),
        Err(NormalOfferError::HandIndexOutOfRange { .. })
    ));
    assert_eq!(game.export_save().unwrap(), baseline);

    // A valid-index unsupported pick is rejected typed at admission; hand, epoch, queue,
    // pending count, RNG and world stay untouched (no auto-discard/refund/no-op).
    let rejection = game
        .apply_commands(vec![envelope(
            &game,
            500,
            0,
            ClientCommand::PickCard {
                index: unsupported_index,
            },
        )])
        .unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "pick_card",
            state: "normal_offer_card_unsupported",
        }
    ));
    assert_eq!(game.export_save().unwrap(), baseline);
    assert_eq!(game.view().pending_command_count(), 0);
    assert_eq!(game.view().rng_snapshots(), rng_before);
    assert_eq!(game.view().offer_hand(), Some(&hand));
    assert_eq!(game.view().normal_world().unwrap().pending_level_ups(), 0);
    // Direct step remains NoAdvance while the hand is open; nothing silently resolves.
    assert!(matches!(
        game.step_tick().unwrap(),
        TickOutcome::NoAdvance(_)
    ));
    assert_eq!(game.export_save().unwrap(), baseline);
}

#[test]
fn charged_bolt_level_two_card_is_explicitly_unsupported_and_skip_resumes() {
    let content = bundle();
    let (mut game, _report, hand, index) = open_offer_with_key(
        &content,
        OpeningSkill::ChargedBolt,
        "skill:chargedBolt",
        Vec::new(),
        1,
    );
    assert_eq!(
        game.view().normal_offer_card_application(index).unwrap(),
        OfferCardApplication::Unsupported(OfferCardUnsupported::Catalog(
            UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
        ))
    );
    // Every card in a Charged-held pool is unsupported in this increment.
    for card_index in 0..hand.len() as u8 {
        assert!(matches!(
            game.view().normal_offer_card_application(card_index),
            Ok(OfferCardApplication::Unsupported(_))
        ));
    }
    let baseline = game.export_save().unwrap();
    let rejection = game
        .apply_commands(vec![envelope(
            &game,
            600,
            0,
            ClientCommand::PickCard { index },
        )])
        .unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "pick_card",
            state: "normal_offer_card_unsupported",
        }
    ));
    assert_eq!(game.export_save().unwrap(), baseline);
    assert_eq!(
        game.view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::ChargedBolt),
        Some(SkillRank::LEVEL_ONE)
    );

    // Skip closes the hand with no rank change/RNG/time/cooldown reset and permits resume.
    admit(&mut game, 601, 0, ClientCommand::SkipCards);
    let skipped = game.apply_between_tick_commands().unwrap();
    assert_eq!(skipped.tick, tick(2));
    assert!(matches!(skipped.state, PlayState::Playing));
    assert_eq!(
        game.view().normal_offer_runtime().unwrap().skip_remaining,
        1
    );
    assert_eq!(
        game.view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::ChargedBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    assert_eq!(game.view().normal_world().unwrap().pending_level_ups(), 0);
    let tick3 = step_ok(&mut game);
    assert_eq!(tick3.tick, tick(3));
    assert!(matches!(tick3.post_state, PlayState::Playing));
}

// ---------------------------------------------------------------------------
// 4. Skip counters and multi-pending epochs
// ---------------------------------------------------------------------------

#[test]
fn skip_closes_hand_preserves_clock_rng_cooldown_and_persists_counters_across_two_offers() {
    let content = bundle();
    // Gem value 10 takes total XP 4 -> 14 (level 3) with two pending world level-ups; tick 2
    // opens offer 1 and consumes one pending, leaving one for a tick-3 offer.
    let spawns = vec![spawn(1, MonsterKind::Zombie1, 120, 0)];
    let (mut game, report) = open_normal_offer(
        &content,
        find_seed_for_key(
            &content,
            OpeningSkill::FireBolt,
            "skill:fireBolt",
            spawns.clone(),
            10,
        ),
        OpeningSkill::FireBolt,
        spawns,
        10,
    );
    let view = game.view();
    let world = view.normal_world().unwrap();
    assert_eq!(world.level(), 3);
    assert_eq!(world.total_xp(), 14);
    assert_eq!(world.hero_health().max(), 176);
    assert_eq!(world.pending_level_ups(), 1);
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        23_500
    );
    let first_hand = offer_hand(&game);
    assert_eq!(first_hand.offer_epoch.get(), 1);
    assert_eq!(first_hand.opened_tick, tick(2));
    let draws_after_offer1 = game.view().gameplay_draws();
    let rng_after_offer1 = game.view().rng_snapshots();
    let health_after_offer1 = world.hero_health();
    let cooldown_after_offer1 = world
        .skills()
        .cooldown(SkillKind::FireBolt)
        .remaining_units();
    let ui = game.view().ui_revision();
    assert!(report.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::OfferOpened {
            offer: LevelUpOffer::NormalLevelUp,
            ..
        }
    )));

    admit(&mut game, 810, 0, ClientCommand::SkipCards);
    let skipped1 = game.apply_between_tick_commands().unwrap();
    assert_eq!(skipped1.tick, tick(2));
    assert_eq!(skipped1.applied.len(), 1);
    assert!(matches!(skipped1.state, PlayState::Playing));
    assert!(skipped1.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::OfferSkipped {
            offer_tick,
            offer_epoch,
            skip_remaining: 1,
        } if *offer_tick == tick(2) && *offer_epoch == first_hand.offer_epoch
    )));
    let after_skip1 = game.view();
    assert_eq!(after_skip1.tick(), tick(2));
    assert_eq!(after_skip1.ui_revision().get(), ui.get() + 1);
    assert_eq!(after_skip1.gameplay_draws(), draws_after_offer1);
    assert_eq!(after_skip1.rng_snapshots(), rng_after_offer1);
    let world = after_skip1.normal_world().unwrap();
    assert_eq!(world.pending_level_ups(), 1);
    assert_eq!(world.hero_health(), health_after_offer1);
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        cooldown_after_offer1,
        "skip neither resets nor ticks cooldown"
    );
    assert_eq!(
        after_skip1.normal_offer_runtime().unwrap().skip_remaining,
        1
    );
    assert_eq!(
        after_skip1
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        2
    );
    assert!(after_skip1.offer_hand().is_none());

    // Save/load after skip preserves the counter and remaining pending level.
    let save_after_skip1 = game.export_save().unwrap();
    let mut reloaded = load_staged_ok(&content, save_after_skip1.clone());
    assert_eq!(reloaded.export_save().unwrap(), save_after_skip1);
    assert_eq!(
        reloaded
            .view()
            .normal_offer_runtime()
            .unwrap()
            .skip_remaining,
        1
    );
    assert_eq!(
        reloaded.view().normal_world().unwrap().pending_level_ups(),
        1
    );

    // Tick 3 opens the second offer at the next epoch with the second pending consumed.
    let tick3 = step_ok(&mut reloaded);
    assert_eq!(tick3.tick, tick(3));
    assert_eq!(game.view().gameplay_draws(), draws_after_offer1);
    let PlayState::LevelUp(level2) = &tick3.post_state else {
        panic!("second normal offer expected at tick 3");
    };
    assert_eq!(level2.offer, LevelUpOffer::NormalLevelUp);
    let second_hand = level2.hand.as_ref().expect("second hand");
    assert_eq!(second_hand.offer_epoch.get(), 2);
    assert_eq!(second_hand.opened_tick, tick(3));
    assert_ne!(
        second_hand.offer_epoch, first_hand.offer_epoch,
        "epoch not reused"
    );
    second_hand.validate_structure().unwrap();
    assert_eq!(reloaded.view().gameplay_draws(), draws_after_offer1 + 10);
    assert_eq!(
        reloaded.view().normal_world().unwrap().pending_level_ups(),
        0
    );
    assert_eq!(
        reloaded
            .view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        3
    );
    let draws_after_offer2 = reloaded.view().gameplay_draws();
    let rng_after_offer2 = reloaded.view().rng_snapshots();

    admit(&mut reloaded, 811, 0, ClientCommand::SkipCards);
    let skipped2 = reloaded.apply_between_tick_commands().unwrap();
    assert_eq!(skipped2.tick, tick(3));
    assert!(matches!(skipped2.state, PlayState::Playing));
    assert!(skipped2.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::OfferSkipped {
            offer_tick,
            offer_epoch,
            skip_remaining: 0,
        } if *offer_tick == tick(3) && *offer_epoch == second_hand.offer_epoch
    )));
    assert_eq!(reloaded.view().gameplay_draws(), draws_after_offer2);
    assert_eq!(reloaded.view().rng_snapshots(), rng_after_offer2);
    assert_eq!(
        reloaded
            .view()
            .normal_offer_runtime()
            .unwrap()
            .skip_remaining,
        0
    );
    let save_after_skip2 = reloaded.export_save().unwrap();
    let mut resumed = load_staged_ok(&content, save_after_skip2.clone());
    assert_eq!(resumed.export_save().unwrap(), save_after_skip2);
    assert_eq!(
        resumed
            .view()
            .normal_offer_runtime()
            .unwrap()
            .skip_remaining,
        0
    );
    // tick 4 advances normally with no pending/offer.
    let tick4 = step_ok(&mut resumed);
    assert_eq!(tick4.tick, tick(4));
    assert!(matches!(tick4.post_state, PlayState::Playing));
    assert!(resumed.view().offer_hand().is_none());
    let rejection = resumed
        .apply_commands(vec![envelope(&resumed, 812, 0, ClientCommand::SkipCards)])
        .unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::UnsupportedCommand {
            command: "skip_cards"
        }
    ));
}

fn find_seed_for_key(
    content: &ValidatedNormalContentBundle,
    opener: OpeningSkill,
    target_key: &str,
    spawns: Vec<StagedSpawnRequest>,
    gem_value: u64,
) -> u32 {
    for seed in 0..512u32 {
        let mut game = prep_tick1_game(content, seed, opener, spawns.clone(), gem_value);
        let report = step_ok(&mut game);
        let PlayState::LevelUp(level) = &report.post_state else {
            continue;
        };
        let Some(hand) = level.hand.as_ref() else {
            continue;
        };
        if hand
            .offered_card_keys
            .iter()
            .any(|key| key.canonical() == target_key)
        {
            return seed;
        }
    }
    panic!("no seed opened a hand containing {target_key}");
}

#[test]
fn skip_limit_and_epoch_ledger_are_bounded_typed_and_strict() {
    let mut runtime = NormalOfferRuntime::initial();
    assert_eq!(runtime.skip_remaining, 2);
    assert_eq!(runtime.consume_skip(), Ok(1));
    assert_eq!(runtime.consume_skip(), Ok(0));
    let before = runtime.clone();
    assert_eq!(
        runtime.consume_skip(),
        Err(NormalOfferError::SkipLimitExhausted)
    );
    assert_eq!(runtime, before);
    assert_eq!(runtime.allocate_epoch().unwrap().get(), 1);
    assert_eq!(runtime.allocate_epoch().unwrap().get(), 2);
    assert_eq!(runtime.next_offer_epoch.get(), 3);

    let mut maxed: NormalOfferRuntime = serde_json::from_value(json!({
        "schema_version": 1,
        "next_offer_epoch": u32::MAX,
        "skip_remaining": 2,
    }))
    .unwrap();
    let snapshot = maxed.clone();
    assert_eq!(maxed.allocate_epoch(), Err(NormalOfferError::EpochOverflow));
    assert_eq!(maxed, snapshot);
    assert!(
        serde_json::from_value::<NormalOfferRuntime>(json!({
            "schema_version": 1,
            "next_offer_epoch": 0,
            "skip_remaining": 2,
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<NormalOfferRuntime>(json!({
            "schema_version": 1,
            "next_offer_epoch": 1,
            "skip_remaining": 3,
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<NormalOfferRuntime>(json!({
            "schema_version": 2,
            "next_offer_epoch": 1,
            "skip_remaining": 2,
        }))
        .is_err()
    );
    assert!(OfferEpoch::try_new(0).is_err());
    assert!(matches!(
        OfferCardKey::parse("skill:notARealSkill"),
        Err(NormalOfferError::InvalidCardKey { .. })
    ));
}

// ---------------------------------------------------------------------------
// 5. Held rank-2 pending level stays explicit unsupported (no level-3 pool reuse)
// ---------------------------------------------------------------------------

#[test]
fn held_rank_two_pending_level_freezes_as_explicit_unsupported_without_consuming_pending() {
    let content = bundle();
    let spawns = Vec::new();
    let seed = find_seed_for_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        spawns.clone(),
        10,
    );
    let (mut game, _report, hand, index) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        spawns,
        10,
    );
    let _ = seed;
    admit(&mut game, 900, 0, ClientCommand::PickCard { index });
    game.apply_between_tick_commands().unwrap();
    assert_eq!(
        game.view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    assert_eq!(game.view().normal_world().unwrap().pending_level_ups(), 1);
    let runtime_after_pick = game.view().normal_offer_runtime().unwrap().clone();
    assert_eq!(runtime_after_pick.next_offer_epoch.get(), 2);
    let draws_after_pick = game.view().gameplay_draws();
    let cooldown_after_pick = game
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(SkillKind::FireBolt)
        .remaining_units();

    // Tick 3 has one remaining pending level, but the held skill is already rank 2: the level-3
    // card pool is not supported, so the run freezes in the explicit unsupported offer without
    // consuming pending or reusing the level-2 pool.
    let tick3 = step_ok(&mut game);
    assert_eq!(tick3.tick, tick(3));
    let PlayState::LevelUp(level) = &tick3.post_state else {
        panic!("explicit unsupported offer expected");
    };
    assert_eq!(level.offer, LevelUpOffer::UnsupportedNonOpeningLevelUp);
    assert!(level.cards.is_empty());
    assert!(level.hand.is_none());
    assert_eq!(level.offer_tick, tick(3));
    assert_eq!(game.view().normal_world().unwrap().pending_level_ups(), 1);
    assert_eq!(game.view().gameplay_draws(), draws_after_pick);
    assert_eq!(
        game.view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        cooldown_after_pick - 1_000
    );
    assert_eq!(
        game.view().normal_offer_runtime(),
        Some(&runtime_after_pick)
    );
    assert_eq!(game.view().offer_hand(), None);
    assert!(tick3.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::OfferOpened {
            offer: LevelUpOffer::UnsupportedNonOpeningLevelUp,
            cards,
            hand: None,
            ..
        } if cards.is_empty()
    )));

    let frozen = game.export_save().unwrap();
    let mut restored = load_staged_ok(&content, frozen.clone());
    assert_eq!(restored.export_save().unwrap(), frozen);
    assert!(matches!(
        restored.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
                && level.hand.is_none()
    ));
    assert_eq!(
        restored.view().normal_world().unwrap().pending_level_ups(),
        1
    );
    assert!(matches!(
        restored.step_tick().unwrap(),
        TickOutcome::NoAdvance(_)
    ));
    assert_eq!(restored.export_save().unwrap(), frozen);

    let rejection = restored
        .apply_commands(vec![envelope(
            &restored,
            901,
            0,
            ClientCommand::PickCard { index: 0 },
        )])
        .unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StateInconsistent {
            command: "pick_card",
            state: "level_up_unsupported",
        }
    ));
    assert_eq!(restored.export_save().unwrap(), frozen);
    let skip_rejection = restored
        .apply_commands(vec![envelope(&restored, 902, 0, ClientCommand::SkipCards)])
        .unwrap_err();
    assert!(matches!(
        skip_rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::UnsupportedCommand {
            command: "skip_cards"
        }
    ));
    assert_eq!(restored.export_save().unwrap(), frozen);
    assert!(matches!(
        restored
            .apply_between_tick_commands()
            .unwrap()
            .applied
            .as_slice(),
        []
    ));
    assert_eq!(restored.export_save().unwrap(), frozen);
    let _ = hand;
}

// ---------------------------------------------------------------------------
// 6. Atomic rollback on RNG boundary at offer display
// ---------------------------------------------------------------------------

#[test]
fn rng_boundary_during_offer_roll_rolls_back_pending_rng_runtime_hand_movement_and_history() {
    let content = bundle();
    let mut prep = prep_tick1_game(&content, 0x99EE, OpeningSkill::FireBolt, Vec::new(), 1);
    admit(
        &mut prep,
        20,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let save = rebuild_with_payload(&prep, |value| {
        let seed = value["rng"]["gameplay"]["seed"].as_u64().unwrap();
        let draws = d2s_sim::ids::MAX_SAFE_INTEGER - 5;
        let state = (seed as u32).wrapping_add((draws as u32).wrapping_mul(0x6d2b_79f5)) as u64;
        value["rng"]["gameplay"]["draws"] = json!(draws);
        value["rng"]["gameplay"]["state"] = json!(state);
    });
    let mut game = load_staged_ok(&content, save);
    let before = game.export_save().unwrap();
    let rng_before = game.view().rng_snapshots();
    let pos_before = game.view().normal().unwrap().movement.position();
    let runtime_before = game.view().normal_offer_runtime().unwrap().clone();

    let error = game.step_tick().unwrap_err();
    assert_eq!(
        error,
        SimError::NormalOffer(NormalOfferError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    // Complete transaction rollback: world pending/XP/gem/life, RNG state/draws, runtime
    // epoch/skip, immutable hand, movement, tick, UI revision, pending command queue and ledger.
    assert_eq!(game.export_save().unwrap(), before);
    assert_eq!(game.view().rng_snapshots(), rng_before);
    assert_eq!(game.view().tick(), tick(1));
    assert_eq!(
        game.view().normal().unwrap().movement.position(),
        pos_before
    );
    assert_eq!(game.view().pending_command_count(), 1);
    assert_eq!(
        game.view().pending_command_count(),
        before.pending_commands().len()
    );
    assert_eq!(game.view().normal_offer_runtime(), Some(&runtime_before));
    assert!(game.view().offer_hand().is_none());
    assert_eq!(game.view().state(), &PlayState::Playing);
    let view = game.view();
    let world = view.normal_world().unwrap();
    assert_eq!(world.level(), 1);
    assert_eq!(world.total_xp(), 4);
    assert_eq!(world.pending_level_ups(), 0);
    assert_eq!(world.gems().gem_count(), 1);
    assert_eq!(world.hero_health().current(), 160);
    assert_eq!(game.view().hero().xp, 4);
    assert_eq!(game.view().hero().pending_level_ups, 0);
}

// ---------------------------------------------------------------------------
// 7. Persistence, migration, hostile decode and pending command validation
// ---------------------------------------------------------------------------

#[test]
fn normal_offer_save_load_preserves_pending_supported_pick_and_continues_identically() {
    let content = bundle();
    let spawns = vec![spawn(1, MonsterKind::Zombie1, 120, 0)];
    let (mut game, _report, hand, index) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        spawns,
        1,
    );
    admit(&mut game, 950, 0, ClientCommand::PickCard { index });
    let before_pick_save = game.export_save().unwrap();
    assert_eq!(before_pick_save.pending_commands().len(), 1);
    let mut loaded = load_staged_ok(&content, before_pick_save.clone());
    assert_eq!(loaded.export_save().unwrap(), before_pick_save);
    assert!(matches!(
        loaded.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::NormalLevelUp
                && level.hand.as_ref() == Some(&hand)
    ));
    let original_outcome = game.apply_between_tick_commands().unwrap();
    let loaded_outcome = loaded.apply_between_tick_commands().unwrap();
    assert_eq!(original_outcome, loaded_outcome);
    assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
    for _ in 0..10 {
        let a = step_ok(&mut game);
        let b = step_ok(&mut loaded);
        assert_eq!(a, b);
        assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
    }

    // Pending movement/other commands are rejected in the modal state; duplicate modal
    // commands and stale UI revisions are typed rejections with no mutation.
    let (mut offer_game, _) =
        open_normal_offer(&content, 0x55, OpeningSkill::FireBolt, Vec::new(), 1);
    let hand = offer_hand(&offer_game);
    let unsupported_index = (0..3u8)
        .find(|i| {
            matches!(
                offer_game.view().normal_offer_card_application(*i),
                Ok(OfferCardApplication::Unsupported(_))
            )
        })
        .unwrap();
    let revision = offer_game.view().ui_revision();
    let stale = CommandEnvelope::new(
        CommandId::new(960).unwrap(),
        offer_game.view().session_id(),
        offer_game.view().generation_id(),
        offer_game.view().next_tick().unwrap(),
        0,
        Some(revision.get() - 1),
        ClientCommand::SkipCards,
    )
    .unwrap();
    let stale_rejection = offer_game.apply_commands(vec![stale]).unwrap_err();
    assert!(matches!(
        stale_rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::StaleUiRevision { .. }
    ));
    let baseline = offer_game.export_save().unwrap();
    // Duplicate skip commands for the same target tick are rejected as one modal intent.
    offer_game
        .apply_commands(vec![envelope(
            &offer_game,
            961,
            0,
            ClientCommand::SkipCards,
        )])
        .unwrap();
    let duplicate = offer_game
        .apply_commands(vec![envelope(
            &offer_game,
            962,
            1,
            ClientCommand::SkipCards,
        )])
        .unwrap_err();
    assert!(matches!(
        duplicate.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::DuplicatePickForTick
    ));
    assert_eq!(offer_game.view().pending_command_count(), 1);
    // Applying the admitted skip still works; baseline save had no modal pending command yet.
    let outcome = offer_game.apply_between_tick_commands().unwrap();
    assert_eq!(outcome.applied.len(), 1);
    assert_eq!(offer_game.view().pending_command_count(), 0);
    let _ = (baseline, unsupported_index, hand);
}

#[test]
fn legacy_v2_normal_world_save_migrates_explicitly_and_rejects_half_mixed_state() {
    let content = bundle();
    // Legacy v2 tick-1 pinned save with a v1 skill record and no offer_runtime migrates to the
    // current schema with epoch allocation starting at 1 and the full per-run skip counter.
    let mut pinned = staged_game(
        &content,
        0x1234_5678,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, Vec::new()),
    );
    step_ok(&mut pinned);
    let pinned_save = pinned.export_save().unwrap();
    let mut legacy = serde_json::to_value(&pinned_save).unwrap();
    legacy["state"]["normal_world"]["schema_version"] = json!(2);
    legacy["state"]["normal"]
        .as_object_mut()
        .unwrap()
        .remove("offer_runtime");
    let skills = &legacy["state"]["normal_world"]["world"]["skills"];
    let known = skills["known"].clone();
    let cooldowns = skills["cooldowns"].clone();
    legacy["state"]["normal_world"]["world"]["skills"] = json!({
        "schema_version": 1,
        "known": known,
        "cooldowns": cooldowns,
    });
    let legacy_save = decode_save(legacy);
    let migrated = load_staged_ok(&content, legacy_save);
    {
        let view = migrated.view();
        let runtime = view.normal_offer_runtime().unwrap();
        assert_eq!(runtime.next_offer_epoch.get(), 1);
        assert_eq!(runtime.skip_remaining, NORMAL_OFFER_SKIP_LIMIT);
    }
    assert_eq!(
        migrated
            .view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    let reexport = serde_json::to_value(migrated.export_save().unwrap()).unwrap();
    assert_eq!(
        reexport["state"]["normal_world"]["schema_version"],
        json!(3)
    );
    assert_eq!(
        reexport["state"]["normal_world"]["world"]["skills"]["schema_version"],
        json!(2)
    );
    assert!(reexport["state"]["normal"].get("offer_runtime").is_some());

    // Legacy canonical tick-1 opening offer without hand identity/runtime migrates only for
    // the canonical opening cards; its epoch becomes 1 with next epoch 2.
    let mut canonical = staged_game(
        &content,
        0xABCD,
        NormalStagedFixture::canonical_first_hand(Vec::new()),
    );
    step_ok(&mut canonical);
    let canonical_save = canonical.export_save().unwrap();
    let mut legacy_opening = serde_json::to_value(&canonical_save).unwrap();
    legacy_opening["state"]["normal_world"]["schema_version"] = json!(2);
    legacy_opening["state"]["normal"]
        .as_object_mut()
        .unwrap()
        .remove("offer_runtime");
    legacy_opening["state"]["state"]["LevelUp"]
        .as_object_mut()
        .unwrap()
        .remove("hand");
    let migrated_opening = load_staged_ok(&content, decode_save(legacy_opening));
    {
        let view = migrated_opening.view();
        let opening_hand = view.offer_hand().unwrap();
        assert_eq!(opening_hand.offer_epoch.get(), 1);
        assert_eq!(opening_hand.creation, OfferCreationKind::OpeningFirstPick);
        assert_eq!(
            opening_hand.offered_card_keys,
            d2s_sim::normal_offers::OPENING_HAND_CARD_KEYS
        );
    }
    assert_eq!(
        migrated_opening
            .view()
            .normal_offer_runtime()
            .unwrap()
            .next_offer_epoch
            .get(),
        2
    );
    // Picking the migrated opening offer works with the canonical command path.
    let mut migrated_opening = migrated_opening;
    admit(
        &mut migrated_opening,
        1,
        0,
        ClientCommand::PickCard { index: 1 },
    );
    assert!(matches!(
        migrated_opening
            .apply_between_tick_commands()
            .unwrap()
            .state,
        PlayState::Playing
    ));

    // Legacy v2 wrong opening cards are never converted into an opening identity.
    let mut wrong_cards = serde_json::to_value(&canonical_save).unwrap();
    wrong_cards["state"]["normal_world"]["schema_version"] = json!(2);
    wrong_cards["state"]["normal"]
        .as_object_mut()
        .unwrap()
        .remove("offer_runtime");
    wrong_cards["state"]["state"]["LevelUp"]
        .as_object_mut()
        .unwrap()
        .remove("hand");
    wrong_cards["state"]["state"]["LevelUp"]["cards"] = json!([
        {"skill": "ChargedBolt", "level": 1},
        {"skill": "FireBolt", "level": 1},
        {"skill": "IceBolt", "level": 1},
    ]);
    let wrong_save = decode_save(wrong_cards);
    assert_save_rejected_reason(
        &content,
        wrong_save,
        "opening level-up cards must be the canonical ordered Sorceress hand",
    );

    // Legacy v2 state cannot contain a bounded normal level-up offer, rank-2 skills or the new
    // offer runtime field (no half-migrated acceptance).
    let (offer_game, _, hand, index) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        Vec::new(),
        1,
    );
    let offer_save = offer_game.export_save().unwrap();
    let mut legacy_offer = serde_json::to_value(&offer_save).unwrap();
    legacy_offer["state"]["normal_world"]["schema_version"] = json!(2);
    legacy_offer["state"]["normal"]
        .as_object_mut()
        .unwrap()
        .remove("offer_runtime");
    assert_save_rejected_reason(
        &content,
        decode_save(legacy_offer),
        "legacy normal world save cannot contain a normal level-up offer",
    );
    let mut legacy_with_runtime = serde_json::to_value(&offer_save).unwrap();
    legacy_with_runtime["state"]["normal_world"]["schema_version"] = json!(2);
    assert_save_rejected_reason(
        &content,
        decode_save(legacy_with_runtime),
        "legacy normal world save must not carry offer runtime",
    );
    let mut rank2 = offer_game;
    admit(&mut rank2, 70, 0, ClientCommand::PickCard { index });
    rank2.apply_between_tick_commands().unwrap();
    let rank2_save = rank2.export_save().unwrap();
    let mut legacy_rank2 = serde_json::to_value(&rank2_save).unwrap();
    legacy_rank2["state"]["normal_world"]["schema_version"] = json!(2);
    legacy_rank2["state"]["normal"]
        .as_object_mut()
        .unwrap()
        .remove("offer_runtime");
    assert_save_rejected_reason(
        &content,
        decode_save(legacy_rank2),
        "legacy normal world save cannot contain level-two skill ranks",
    );
    let _ = hand;

    // Legacy schema-2 explicit unsupported non-opening state (pending preserved, empty hand)
    // loads as the same explicit unsupported state, never converted into an opening or bounded
    // normal offer; its migrated runtime starts at epoch 1 for the pinned fixture.
    let mut legacy_unsupported_game = staged_game(
        &content,
        0xBEEF,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, Vec::new()),
    );
    step_ok(&mut legacy_unsupported_game);
    let mut raw = serde_json::to_value(legacy_unsupported_game.export_save().unwrap()).unwrap();
    raw["state"]["normal_world"]["schema_version"] = json!(2);
    raw["state"]["normal"]
        .as_object_mut()
        .unwrap()
        .remove("offer_runtime");
    raw["state"]["state"] = json!({
        "LevelUp": {
            "offer_tick": 1,
            "offer": "UnsupportedNonOpeningLevelUp",
            "cards": []
        }
    });
    raw["state"]["normal_world"]["world"]["experience"] =
        json!({"schema_version": 1, "level": 2, "total_xp": 5, "pending_level_ups": 1});
    raw["state"]["normal_world"]["world"]["hero_health"] = json!({"current": 168, "max": 168});
    raw["state"]["hero"]["health"] = json!({"current": 84, "max": 84});
    raw["state"]["hero"]["xp"] = json!(5);
    raw["state"]["hero"]["pending_level_ups"] = json!(1);
    raw["state"]["normal"]["level"] = json!(2);
    let migrated_unsupported = load_staged_ok(&content, decode_save(raw));
    assert!(matches!(
        migrated_unsupported.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
                && level.hand.is_none()
                && level.cards.is_empty()
    ));
    assert_eq!(
        migrated_unsupported
            .view()
            .normal_world()
            .unwrap()
            .pending_level_ups(),
        1
    );
    assert_eq!(
        migrated_unsupported
            .view()
            .normal_offer_runtime()
            .unwrap()
            .skip_remaining,
        2
    );
}

#[test]
fn hostile_hand_epoch_runtime_and_pending_tampering_are_rejected_without_mutation() {
    let content = bundle();
    let (offer_game, _, hand, supported_index) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        Vec::new(),
        1,
    );
    let offer_save = offer_game.export_save().unwrap();
    let baseline = serde_json::to_value(&offer_save).unwrap();

    // Reordered offered keys (without also forging a matching roll) reject at strict decode.
    let mut swapped = baseline.clone();
    let keys = [
        swapped["state"]["state"]["LevelUp"]["hand"]["offered_card_keys"][0].clone(),
        swapped["state"]["state"]["LevelUp"]["hand"]["offered_card_keys"][1].clone(),
    ];
    swapped["state"]["state"]["LevelUp"]["hand"]["offered_card_keys"][0] = keys[1].clone();
    swapped["state"]["state"]["LevelUp"]["hand"]["offered_card_keys"][1] = keys[0].clone();
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(swapped).is_err());

    // Mutated roll samples (still structurally 10 u32s) that recompute to a different hand
    // must be rejected against the stored offered keys.
    let original_keys: Vec<CardKey> = hand
        .offered_card_keys
        .iter()
        .map(|k| k.card_key())
        .collect();
    let tampered_samples = [[0_u32; 10], [u32::MAX; 10]]
        .into_iter()
        .find(|candidate| {
            let outcome =
                roll_normal_level_two_offer(OpeningSkill::FireBolt, candidate, None).unwrap();
            outcome
                .offered
                .iter()
                .map(|offer| offer.card_key)
                .collect::<Vec<_>>()
                != original_keys
        })
        .expect("at least one sample set changes the offered hand");
    let mut bad_sample = baseline.clone();
    bad_sample["state"]["state"]["LevelUp"]["hand"]["roll_raw_draws"] =
        json!(tampered_samples.to_vec());
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(bad_sample).is_err());

    // Wrong hand opened tick / runtime epoch mismatch reject at load validation.
    let mut wrong_tick = baseline.clone();
    wrong_tick["state"]["state"]["LevelUp"]["hand"]["opened_tick"] = json!(99);
    assert_save_rejected_reason(
        &content,
        decode_save(wrong_tick),
        "normal level-up offer hand opened tick mismatch",
    );
    let mut wrong_offer_tick = baseline.clone();
    wrong_offer_tick["state"]["state"]["LevelUp"]["offer_tick"] = json!(99);
    assert_save_rejected_reason(
        &content,
        decode_save(wrong_offer_tick),
        "non-opening level-up offer tick must match saved tick",
    );
    let mut wrong_epoch = baseline.clone();
    wrong_epoch["state"]["normal"]["offer_runtime"]["next_offer_epoch"] = json!(99);
    assert_save_rejected_reason(
        &content,
        decode_save(wrong_epoch),
        "normal level-up offer hand epoch does not match offer ledger",
    );

    // Missing hand identity on a NormalLevelUp offer rejects typed.
    let mut missing_hand = baseline.clone();
    missing_hand["state"]["state"]["LevelUp"]
        .as_object_mut()
        .unwrap()
        .remove("hand");
    assert_save_rejected_reason(
        &content,
        decode_save(missing_hand),
        "normal level-up offer is missing immutable hand identity",
    );

    // Wrong opener relative to world (hand opener mismatch) rejects.
    let mut wrong_opener = baseline.clone();
    wrong_opener["state"]["state"]["LevelUp"]["hand"]["opener"] = json!("IceBolt");
    assert!(
        serde_json::from_value::<SaveState<SimSavePayload>>(wrong_opener.clone()).is_err()
            || load_staged(&content, decode_save(wrong_opener)).is_err()
    );

    // Offer variant / creation-kind mismatches reject (never converted to an opening hand).
    let mut wrong_kind = baseline.clone();
    wrong_kind["state"]["state"]["LevelUp"]["offer"] = json!("OpeningFirstPick");
    assert!(
        serde_json::from_value::<SaveState<SimSavePayload>>(wrong_kind.clone()).is_err()
            || load_staged(&content, decode_save(wrong_kind)).is_err()
    );

    // Pending supported pick is valid and survives save/load; a pending pick for an
    // unsupported/out-of-range index is rejected at save validation.
    let mut with_supported_pick = offer_game;
    admit(
        &mut with_supported_pick,
        71,
        0,
        ClientCommand::PickCard {
            index: supported_index,
        },
    );
    let pick_save = with_supported_pick.export_save().unwrap();
    let pick_loaded = load_staged_ok(&content, pick_save);
    assert_eq!(pick_loaded.view().pending_command_count(), 1);

    // Pending pick out of range rejects at admission; duplicate/stale/sequence errors are
    // typed with no queue or save mutation.
    let hand_index = supported_index;
    let mut range_game = load_staged_ok(&content, offer_save.clone());
    let bad_rejection = range_game
        .apply_commands(vec![envelope(
            &range_game,
            72,
            0,
            ClientCommand::PickCard { index: 9 },
        )])
        .unwrap_err();
    assert!(matches!(
        bad_rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::InvalidCardIndex { index: 9, .. }
    ));
    let dup = range_game
        .apply_commands(vec![
            envelope(
                &range_game,
                73,
                0,
                ClientCommand::PickCard { index: hand_index },
            ),
            envelope(&range_game, 74, 1, ClientCommand::SkipCards),
        ])
        .unwrap_err();
    assert!(matches!(
        dup.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::DuplicatePickForTick
    ));
    assert_eq!(range_game.view().pending_command_count(), 0);
    let bad_seq = CommandEnvelope::new(
        CommandId::new(76).unwrap(),
        range_game.view().session_id(),
        range_game.view().generation_id(),
        range_game.view().next_tick().unwrap(),
        5,
        Some(range_game.view().ui_revision().get()),
        ClientCommand::PickCard { index: hand_index },
    )
    .unwrap();
    let seq_rejection = range_game.apply_commands(vec![bad_seq]).unwrap_err();
    assert!(matches!(
        seq_rejection.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::SequenceOrder {
            expected: 0,
            found: 5
        }
    ));
    assert_eq!(range_game.export_save().unwrap(), offer_save);

    // Duplicate modal pick for the same target tick is rejected at admission.
    let mut duplicate_game = load_staged_ok(&content, offer_save.clone());
    duplicate_game
        .apply_commands(vec![envelope(
            &duplicate_game,
            77,
            0,
            ClientCommand::PickCard {
                index: supported_index,
            },
        )])
        .unwrap();
    let duplicate_same_tick = duplicate_game
        .apply_commands(vec![envelope(
            &duplicate_game,
            78,
            1,
            ClientCommand::PickCard {
                index: supported_index,
            },
        )])
        .unwrap_err();
    assert!(matches!(
        duplicate_same_tick.reasons[0].kind,
        d2s_sim::command::CommandRejectKind::DuplicatePickForTick
    ));
    assert_eq!(duplicate_game.view().pending_command_count(), 1);

    // Pending pick for an unsupported card (same valid envelope/ledger identity) rejects at
    // save validation: the hand is immutable and unsupported application is never queued.
    let admitted_pick_save = duplicate_game.export_save().unwrap();
    let unsupported_pick_index = (0..3u8)
        .find(|candidate| {
            *candidate != supported_index
                && matches!(
                    duplicate_game
                        .view()
                        .normal_offer_card_application(*candidate),
                    Ok(OfferCardApplication::Unsupported(_))
                )
        })
        .expect("non-held offered card");
    {
        let (header, payload) = admitted_pick_save.clone().into_parts();
        let pending = header.pending_commands();
        assert_eq!(pending.len(), 1);
        let original = &pending[0];
        let replaced = CommandEnvelope::new(
            original.id(),
            original.session(),
            original.generation(),
            original.target_tick(),
            original.seq(),
            original.expected_ui_revision(),
            ClientCommand::PickCard {
                index: unsupported_pick_index,
            },
        )
        .unwrap();
        let new_header = d2s_sim::SaveStateHeader::new(
            header.schema_version(),
            header.content_version().clone(),
            header.identity(),
            header.resume_support(),
            vec![replaced],
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .unwrap();
        assert_save_rejected_reason(
            &content,
            SaveState::new(new_header, payload),
            "pending pick targets an unsupported normal offer card",
        );
    }

    // Pending skip with an exhausted counter rejects at save validation.
    {
        let (header, payload) = admitted_pick_save.clone().into_parts();
        let pending = header.pending_commands();
        let original = &pending[0];
        let replaced_skip = CommandEnvelope::new(
            original.id(),
            original.session(),
            original.generation(),
            original.target_tick(),
            original.seq(),
            original.expected_ui_revision(),
            ClientCommand::SkipCards,
        )
        .unwrap();
        let new_header = d2s_sim::SaveStateHeader::new(
            header.schema_version(),
            header.content_version().clone(),
            header.identity(),
            header.resume_support(),
            vec![replaced_skip],
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .unwrap();
        let mut payload_value = serde_json::to_value(&payload).unwrap();
        payload_value["normal"]["offer_runtime"]["skip_remaining"] = json!(0);
        let exhausted_payload: SimSavePayload = serde_json::from_value(payload_value).unwrap();
        assert_save_rejected_reason(
            &content,
            SaveState::new(new_header, exhausted_payload),
            "pending skip with exhausted normal offer skip counter",
        );
    }

    // Explicit legacy unsupported non-opening state is preserved as unsupported, never
    // converted into an opening/normal hand.
    // Rebuild a tick-2 header with pending world level 2, pending=1 and chosen skill.
    let mut game_for_legacy = prep_tick1_game(&content, 0, OpeningSkill::FireBolt, Vec::new(), 1);
    let report = step_ok(&mut game_for_legacy);
    assert_eq!(report.tick, tick(2));
    let mut raw = serde_json::to_value(game_for_legacy.export_save().unwrap()).unwrap();
    raw["state"]["state"] = json!({
        "LevelUp": {
            "offer_tick": 2,
            "offer": "UnsupportedNonOpeningLevelUp",
            "cards": []
        }
    });
    raw["state"]["normal_world"]["world"]["experience"] =
        json!({"schema_version": 1, "level": 2, "total_xp": 5, "pending_level_ups": 1});
    raw["state"]["hero"]["xp"] = json!(5);
    raw["state"]["hero"]["pending_level_ups"] = json!(1);
    raw["state"]["normal"]["level"] = json!(2);
    let raw_save = decode_save(raw);
    let loaded = load_staged_ok(&content, raw_save.clone());
    assert_eq!(loaded.export_save().unwrap(), raw_save);
    assert!(matches!(
        loaded.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
                && level.hand.is_none()
    ));
    assert_eq!(loaded.view().normal_world().unwrap().pending_level_ups(), 1);
    assert!(!loaded.view().normal_world().unwrap().is_hero_dead());
}

// ---------------------------------------------------------------------------
// 8. Direct atomic world/experience offer operation and rank preconditions
// ---------------------------------------------------------------------------

#[test]
fn world_pending_consume_and_rank_upgrade_operations_are_atomic_and_bounded() {
    let content = bundle();
    let profile =
        NormalProfileIdentity::from_content(content.base_manifest(), content.opening_manifest())
            .unwrap();
    let world = NormalCombatWorld::new(
        &profile,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[],
    )
    .unwrap();
    let mut world = world;
    let before = world.snapshot();
    assert!(matches!(
        world.consume_pending_level_up_for_level_two_offer(),
        Err(NormalWorldError::Pickup(PickupError::NoPendingLevelUp))
    ));
    assert_eq!(world.snapshot(), before);

    // Rank upgrade preserves exact cooldown (zero here), changes only the rank, rejects a
    // second rank-2 request and never touches world/RNG-adjacent state on failure.
    let upgraded = world
        .apply_level_two_rank_upgrade(SkillKind::FireBolt)
        .unwrap();
    assert_eq!(upgraded, SkillRank::LEVEL_TWO);
    assert_eq!(
        world.skills().rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        0
    );
    let after_upgrade = world.snapshot();
    assert!(matches!(
        world.apply_level_two_rank_upgrade(SkillKind::FireBolt),
        Err(NormalWorldError::SkillCast(
            SkillCastError::SkillRankNotLevelOne { found: 2, .. }
        ))
    ));
    assert_eq!(world.snapshot(), after_upgrade);
    assert!(matches!(
        world.apply_level_two_rank_upgrade(SkillKind::IceBolt),
        Err(NormalWorldError::SkillCast(
            SkillCastError::SkillNotKnown { .. }
        ))
    ));
    assert_eq!(world.snapshot(), after_upgrade);

    // Charged rank 2 is typed unsupported and atomic.
    let mut charged = NormalCombatWorld::new(
        &profile,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[],
    )
    .unwrap();
    let charged_before = charged.snapshot();
    assert!(matches!(
        charged.apply_level_two_rank_upgrade(SkillKind::ChargedBolt),
        Err(NormalWorldError::SkillCast(
            SkillCastError::UnsupportedSkillRank { rank: 2, .. }
        ))
    ));
    assert_eq!(charged.snapshot(), charged_before);

    // World pending consume succeeds atomically for a rank-1 held skill with pending > 0.
    // `world` is now rank 2; use a fresh Fire world snapshot for the consume test.
    let fresh = NormalCombatWorld::new(
        &profile,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[],
    )
    .unwrap();
    let snapshot = fresh.snapshot();
    let mut value = serde_json::to_value(&snapshot).unwrap();
    value["experience"] =
        json!({"schema_version": 1, "level": 2, "total_xp": 5, "pending_level_ups": 1});
    value["hero_health"] = json!({"current": 168, "max": 168});
    let snapshot: d2s_sim::normal_world::NormalWorldSnapshot =
        serde_json::from_value(value).unwrap();
    let mut pending_world = NormalCombatWorld::restore(
        snapshot,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .unwrap();
    assert_eq!(pending_world.pending_level_ups(), 1);
    assert_eq!(
        pending_world.consume_pending_level_up_for_level_two_offer(),
        Ok(OpeningSkill::FireBolt)
    );
    assert_eq!(pending_world.pending_level_ups(), 0);
    let after_consume = pending_world.snapshot();
    assert!(matches!(
        pending_world.consume_pending_level_up_for_level_two_offer(),
        Err(NormalWorldError::Pickup(PickupError::NoPendingLevelUp))
    ));
    assert_eq!(pending_world.snapshot(), after_consume);

    // Empty opening selection cannot consume/offer.
    let mut empty = NormalCombatWorld::new(
        &profile,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        OpeningSkillSelection::Empty,
        &[],
    )
    .unwrap();
    let empty_before = empty.snapshot();
    assert!(matches!(
        empty.consume_pending_level_up_for_level_two_offer(),
        Err(NormalWorldError::Offer(
            NormalOfferError::NoHeldOpeningSkill
        ))
    ));
    assert_eq!(empty.snapshot(), empty_before);
}

// ---------------------------------------------------------------------------
// 9. Natural five-Fallen staged fixture: authoritative pickup/XP/card flow only
// ---------------------------------------------------------------------------

#[test]
fn natural_five_fallen_fixture_reaches_level_two_offer_and_upgrades_held_fire() {
    let content = bundle();
    // Five staged Fallen in a test-only fixture (never added to a production curated scene).
    // Standing at the origin, Fire Bolt kills one per cast; each gem contributes its source
    // 1 XP through the pickup phase, accumulating exactly the 5-XP level-2 threshold.
    let spawns = vec![
        spawn(1, MonsterKind::Fallen1, 45, -6),
        spawn(2, MonsterKind::Fallen1, 45, 6),
        spawn(3, MonsterKind::Fallen1, 52, -3),
        spawn(4, MonsterKind::Fallen1, 52, 3),
        spawn(5, MonsterKind::Fallen1, 60, 0),
    ];
    let mut game = staged_game(
        &content,
        3,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, spawns),
    );
    let mut opened: Option<(Tick, OfferHand)> = None;
    for _ in 0..200 {
        let draws_before = game.view().gameplay_draws();
        let report = step_ok(&mut game);
        if let PlayState::LevelUp(level) = &report.post_state {
            assert_eq!(report.tick, tick(103));
            assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
            assert!(level.cards.is_empty());
            let hand = level.hand.clone().expect("immutable hand");
            assert_eq!(hand.creation, OfferCreationKind::NormalLevelUp);
            assert_eq!(hand.opened_tick, report.tick);
            assert_eq!(hand.offer_epoch.get(), 1);
            hand.validate_structure().unwrap();
            assert!(
                hand.offered_card_keys
                    .iter()
                    .any(|key| key.canonical() == "skill:fireBolt"),
                "seed 3 hand contains the held Fire upgrade"
            );
            assert_eq!(
                game.view().gameplay_draws(),
                draws_before + 10,
                "no actors are left; the only tick-103 gameplay draws are the ten offer keys"
            );
            opened = Some((report.tick, hand));
            break;
        }
        assert!(
            !game.view().normal_world().unwrap().is_hero_dead(),
            "hero must survive the bounded five-Fallen fixture"
        );
    }
    let (offer_tick, hand) = opened.expect("five kills/collections open the level-2 offer");
    let (cooldown_before_pick, rng_before_pick) = {
        let view = game.view();
        let world = view.normal_world().unwrap();
        assert_eq!(world.level(), 2);
        assert_eq!(world.total_xp(), 5);
        assert_eq!(
            world.pending_level_ups(),
            0,
            "pending consumed at display/roll"
        );
        assert_eq!(world.hero_health().max(), 168);
        assert!(world.hero_health().is_alive());
        assert!(
            world
                .actors()
                .iter()
                .all(|actor| !actor.health().is_alive())
        );
        assert_eq!(view.normal().unwrap().kills, 5);
        (
            world
                .skills()
                .cooldown(SkillKind::FireBolt)
                .remaining_units(),
            view.rng_snapshots(),
        )
    };

    let supported_index = hand
        .offered_card_keys
        .iter()
        .position(|key| key.canonical() == "skill:fireBolt")
        .unwrap() as u8;
    assert!(matches!(
        game.view()
            .normal_offer_card_application(supported_index)
            .unwrap(),
        OfferCardApplication::SupportedHeldSkillLevelTwo { .. }
    ));
    admit(
        &mut game,
        1200,
        0,
        ClientCommand::PickCard {
            index: supported_index,
        },
    );
    let picked = game.apply_between_tick_commands().unwrap();
    assert_eq!(picked.tick, offer_tick);
    assert!(matches!(picked.state, PlayState::Playing));
    assert_eq!(game.view().rng_snapshots(), rng_before_pick);
    assert_eq!(game.view().tick(), offer_tick);
    {
        let view = game.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world.skills().rank_of_skill(SkillKind::FireBolt),
            Some(SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before_pick
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert!(view.offer_hand().is_none());
    }
    let next = step_ok(&mut game);
    assert_eq!(next.tick, offer_tick.checked_next().unwrap());
    assert!(matches!(next.post_state, PlayState::Playing));
}

// ---------------------------------------------------------------------------
// 8. Save envelope / stream cross-field authority regressions
// ---------------------------------------------------------------------------

#[test]
fn world_schema_3_rejects_mixed_nested_skill_schema_1_for_rank_one_and_rank_two() {
    let content = bundle();
    // Rank-1 saved normal offer (natural tick-2 offer after pickup XP).
    let (offer_game, _, hand, supported_index) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        Vec::new(),
        1,
    );
    let rank1_save = offer_game.export_save().unwrap();
    let mut rank1_value = serde_json::to_value(&rank1_save).unwrap();
    assert_eq!(
        rank1_value["state"]["normal_world"]["schema_version"],
        json!(3)
    );
    let skills = &rank1_value["state"]["normal_world"]["world"]["skills"];
    assert_eq!(skills["schema_version"], json!(2));
    let known = skills["known"].clone();
    let cooldowns = skills["cooldowns"].clone();
    rank1_value["state"]["normal_world"]["world"]["skills"] = json!({
        "schema_version": 1,
        "known": known,
        "cooldowns": cooldowns,
    });
    // Strict decode succeeds (the standalone SkillCastState v1 reader migrates known -> rank 1),
    // but the current outer world save schema must reject the mixed nested legacy record.
    let mixed_rank1 = decode_save(rank1_value);
    assert_save_rejected_reason(
        &content,
        mixed_rank1,
        "normal world save schema 3 requires nested skill schema 2",
    );

    // Rank-2 state after the supported Fire level-2 pick (same saved gameplay history).
    let mut rank2_game = offer_game;
    admit(
        &mut rank2_game,
        61,
        0,
        ClientCommand::PickCard {
            index: supported_index,
        },
    );
    rank2_game.apply_between_tick_commands().unwrap();
    assert_eq!(
        rank2_game
            .view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    let rank2_save = rank2_game.export_save().unwrap();
    let mut rank2_value = serde_json::to_value(&rank2_save).unwrap();
    assert_eq!(
        rank2_value["state"]["normal_world"]["world"]["skills"]["ranks"],
        json!([2, 0, 0])
    );
    let known = rank2_value["state"]["normal_world"]["world"]["skills"]["known"].clone();
    let cooldowns = rank2_value["state"]["normal_world"]["world"]["skills"]["cooldowns"].clone();
    rank2_value["state"]["normal_world"]["world"]["skills"] = json!({
        "schema_version": 1,
        "known": known,
        "cooldowns": cooldowns,
    });
    let mixed_rank2 = decode_save(rank2_value);
    assert_save_rejected_reason(
        &content,
        mixed_rank2,
        "normal world save schema 3 requires nested skill schema 2",
    );

    // Correct current handshake (outer v3 + nested v2) still roundtrips exactly.
    let loaded = load_staged_ok(&content, rank2_save);
    assert_eq!(
        loaded
            .view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    let _ = hand;
}

#[test]
fn persisted_normal_offer_raw_samples_are_bound_to_saved_gameplay_stream() {
    let content = bundle();
    let (offer_game, _, hand, _) = open_offer_with_key(
        &content,
        OpeningSkill::FireBolt,
        "skill:fireBolt",
        Vec::new(),
        1,
    );
    let baseline_save = offer_game.export_save().unwrap();
    let baseline_value = serde_json::to_value(&baseline_save).unwrap();
    // Baseline roundtrips: the actual trailing ten gameplay draws equal the recorded samples.
    let loaded = load_staged_ok(&content, baseline_save.clone());
    assert_eq!(loaded.export_save().unwrap(), baseline_save);
    assert_eq!(
        loaded.view().offer_hand().unwrap().roll_raw_draws,
        hand.roll_raw_draws
    );

    // Find a forged sample set that still recomputes to a valid, *different* immutable hand
    // (so hand structure alone accepts it) and change both samples and card keys together.
    let original_keys: Vec<String> = hand
        .offered_card_keys
        .iter()
        .map(|key| key.canonical().to_owned())
        .collect();
    let (forged_samples, forged_keys) = [[0u32; 10], [1u32; 10], [u32::MAX; 10]]
        .into_iter()
        .find_map(|samples| {
            let outcome =
                roll_normal_level_two_offer(OpeningSkill::FireBolt, &samples, None).ok()?;
            let keys: Vec<String> = outcome
                .offered
                .iter()
                .map(|offer| offer.card_key.canonical().to_owned())
                .collect();
            (keys != original_keys).then_some((samples, keys))
        })
        .expect("a forged coherent roll differing from the real hand exists");
    let mut forged = baseline_value.clone();
    forged["state"]["state"]["LevelUp"]["hand"]["roll_raw_draws"] = json!(forged_samples.to_vec());
    forged["state"]["state"]["LevelUp"]["hand"]["offered_card_keys"] = json!(forged_keys);
    // Strict decode accepts the self-consistent forged record; the loader must reject it
    // because the samples are not the saved gameplay stream's trailing ten draws.
    let forged_save = decode_save(forged);
    assert_save_rejected_reason(
        &content,
        forged_save,
        "normal level-up offer hand raw samples do not match the saved gameplay RNG stream",
    );

    // Changing the saved gameplay RNG stream state cannot make the forged history pass
    // either: state/draw coherence and the hand binding both reject typed before mutation.
    let mut forged_rng = baseline_value.clone();
    forged_rng["state"]["rng"]["gameplay"]["draws"] = json!(7);
    forged_rng["state"]["rng"]["gameplay"]["state"] = json!(0);
    assert!(load_staged(&content, decode_save(forged_rng)).is_err());

    // Opening first-pick hand has empty raw samples and remains valid (not forced to ten).
    let mut opening_game = staged_game(
        &content,
        0xABCD,
        NormalStagedFixture::canonical_first_hand(Vec::new()),
    );
    step_ok(&mut opening_game);
    let opening_save = opening_game.export_save().unwrap();
    let opening_loaded = load_staged_ok(&content, opening_save.clone());
    {
        let view = opening_loaded.view();
        let opening_hand = view.offer_hand().unwrap();
        assert_eq!(opening_hand.creation, OfferCreationKind::OpeningFirstPick);
        assert!(opening_hand.roll_raw_draws.is_empty());
    }
    assert_eq!(opening_loaded.export_save().unwrap(), opening_save);
}

#[test]
fn worldless_normal_save_rejects_injected_offer_runtime_and_legacy_opening_stays_epoch_one() {
    let content = bundle();
    let worldless_save = |game: &Game| game.export_save().expect("worldless normal save");
    let load_worldless = |save: SaveState<SimSavePayload>| {
        Game::load_normal_save(save, content.base_manifest(), content.opening_manifest())
    };
    let load_worldless_staged = |save: SaveState<SimSavePayload>| {
        Game::load_normal_staged_save(
            save,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
    };

    // Tick 0 worldless save: no runtime field; accepted load remains exportable and opens
    // the canonical tick-1 opening with epoch 1.
    let fresh = Game::new_normal(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    let tick0_save = worldless_save(&fresh);
    let tick0_value = serde_json::to_value(&tick0_save).unwrap();
    assert!(
        tick0_value["state"]["normal"]
            .get("offer_runtime")
            .is_none()
    );
    assert!(tick0_value["state"].get("normal_world").is_none());
    // Injecting an offer runtime into the world-less save is rejected by both loaders.
    let mut injected0 = tick0_value.clone();
    injected0["state"]["normal"]["offer_runtime"] = json!({
        "schema_version": 1,
        "next_offer_epoch": 7,
        "skip_remaining": 2
    });
    let injected0_save = decode_save(injected0);
    for result in [
        load_worldless(injected0_save.clone()),
        load_worldless_staged(injected0_save),
    ] {
        match result {
            Err(SaveError::InvalidPayload { reason }) => assert_eq!(
                reason,
                "worldless normal save must not carry an offer runtime ledger"
            ),
            other => panic!("expected worldless runtime rejection, got {other:?}"),
        }
    }
    // Accepted tick-0 load steps to the canonical opening and exports validly.
    let mut resumed0 = load_worldless(decode_save(tick0_value.clone())).unwrap();
    let report = step_ok(&mut resumed0);
    assert_eq!(report.tick, tick(1));
    {
        let view = resumed0.view();
        let PlayState::LevelUp(level) = view.state() else {
            panic!("canonical opening offer expected");
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        let opening_hand = view.offer_hand().unwrap();
        assert_eq!(opening_hand.offer_epoch.get(), 1);
        assert_eq!(
            opening_hand.offered_card_keys,
            d2s_sim::normal_offers::OPENING_HAND_CARD_KEYS
        );
        assert!(view.normal_offer_runtime().is_none());
    }
    let step1_save = resumed0.export_save().unwrap();
    let mut step1_value = serde_json::to_value(&step1_save).unwrap();
    assert!(
        step1_value["state"]["normal"]
            .get("offer_runtime")
            .is_none()
    );
    // Tick 1 open opening hand also loads with no injected runtime and exports validly,
    // including after resolving the canonical pick.
    let mut resumed1 = load_worldless(step1_save.clone()).unwrap();
    assert_eq!(resumed1.export_save().unwrap(), step1_save);
    // Tick-1 injected runtime is rejected by both loaders before any mutation.
    step1_value["state"]["normal"]["offer_runtime"] = json!({
        "schema_version": 1,
        "next_offer_epoch": 7,
        "skip_remaining": 2
    });
    let injected1_save = decode_save(step1_value);
    for result in [
        load_worldless(injected1_save.clone()),
        load_worldless_staged(injected1_save),
    ] {
        match result {
            Err(SaveError::InvalidPayload { reason }) => assert_eq!(
                reason,
                "worldless normal save must not carry an offer runtime ledger"
            ),
            other => panic!("expected worldless runtime rejection, got {other:?}"),
        }
    }
    admit(&mut resumed1, 1, 0, ClientCommand::PickCard { index: 1 });
    let resolved = resumed1.apply_between_tick_commands().unwrap();
    assert!(matches!(resolved.state, PlayState::Playing));
    let after_pick = resumed1.export_save().unwrap();
    assert_eq!(
        load_worldless(after_pick.clone())
            .unwrap()
            .export_save()
            .unwrap(),
        after_pick
    );
}
