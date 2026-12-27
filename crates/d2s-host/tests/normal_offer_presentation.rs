//! Contract tests for the bounded Normal offer presentation mapping.
//!
//! All controllers are built from the verified Normal runtime bundle and real
//! `d2s_sim::Game` constructors/commands; no test fabricates a hand or a published
//! frame. Frame protocol v6 / UI schema v2 carries the checked Normal offer in
//! `UiScreen::NormalOffer`; sealed-frame checks use frames actually published by
//! the controller and typed negative paths use prior/HUD/opening frames.

use d2s_client_api as api;
use d2s_client_api::normal_offer::{
    NormalOfferApplication, NormalOfferCardContent, NormalOfferCardKey, NormalOfferCardSupport,
    NormalOfferCardText, NormalOfferCardUnsupported, NormalOfferEpoch,
    NormalOfferError as DtoError, NormalOfferFrameStyle, NormalOfferIdentity,
    NormalOfferLocalizedText, NormalOfferPassiveKey, NormalOfferPosition, NormalOfferRarity,
    NormalOfferSelectionError, NormalOfferSelectionIntent, NormalOfferSkillKey,
    NormalOfferSkipAvailability, NormalOfferTextRole, NormalOfferUnsupportedEffect,
    NormalOfferVisualKey,
};
use d2s_content::normal_runtime::normal_static_content;
use d2s_host::normal_offer_presentation::*;
use d2s_host::{
    NormalCommandAction, NormalCommandInput, NormalController, NormalInputOutcome,
    NormalInputRejectReason, NormalLiveInputReceiver, NormalOpeningOfferFacts,
    publish_normal_presentation,
};
use d2s_sim::game::{Game, LevelUpOffer, NormalGameInit, NormalStagedFixture, PlayState};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::normal_offers::{
    OfferCardApplication, OfferCardKey, OfferCardUnsupported, OfferCreationKind, OfferEpoch,
    OfferHand,
};
use d2s_sim::normal_upgrades::{CardEffect, CardKey, ComputedRatio, ExactRatio};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{WorldFacing, WorldPosition};
use d2s_sim::skill_casts::SkillRank;
use d2s_sim::{ClientCommand, CommandId, Tick, TickOutcome as SimTickOutcome};

const SESSION: u64 = 42;
const GENERATION: u32 = 0;
const SEED: u32 = 0x1234_5678;

fn sim_session() -> d2s_sim::SessionId {
    d2s_sim::SessionId::new(SESSION).expect("safe session")
}

fn sim_tick(raw: u64) -> Tick {
    Tick::new(raw).expect("safe tick")
}

fn api_tick(raw: u64) -> api::Tick {
    api::Tick::new(raw)
}

fn content() -> d2s_content::normal_runtime::ValidatedNormalContentBundle {
    normal_static_content().expect("verified normal runtime bundle")
}

fn staged_controller(seed: u32, fixture: NormalStagedFixture) -> NormalController {
    let content = content();
    let game = Game::new_normal_staged(
        NormalGameInit::new(
            sim_session(),
            d2s_sim::GenerationId::new(GENERATION),
            d2s_sim::RunSeed::new(seed),
        ),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game");
    NormalController::from_game(game).expect("fresh staged Normal host")
}

fn natural_five_spawns() -> Vec<d2s_sim::normal_world::StagedSpawnRequest> {
    vec![
        (1u32, 45, -6),
        (2, 45, 6),
        (3, 52, -3),
        (4, 52, 3),
        (5, 60, 0),
    ]
    .into_iter()
    .map(|(id, x, y)| {
        d2s_sim::normal_world::StagedSpawnRequest::new(
            MonsterId::new(id),
            MonsterKind::Fallen1,
            WorldPosition::from_units(x, y).expect("bounded spawn"),
            WorldFacing::WEST,
        )
    })
    .collect()
}

fn far_fallen() -> Vec<d2s_sim::normal_world::StagedSpawnRequest> {
    vec![d2s_sim::normal_world::StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 1000).expect("bounded far spawn"),
        WorldFacing::EAST,
    )]
}

fn five_fallen_fire_host() -> NormalController {
    staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_five_spawns()),
    )
}

fn pinned_far_host() -> NormalController {
    staged_controller(
        SEED,
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, far_fallen()),
    )
}

fn canonical_opening_host() -> NormalController {
    staged_controller(
        SEED,
        NormalStagedFixture::canonical_first_hand(far_fallen()),
    )
}

fn step_once(host: &mut NormalController) -> d2s_sim::StepReport {
    match host.step_tick().expect("tick") {
        SimTickOutcome::Stepped(report) => report,
        SimTickOutcome::NoAdvance(other) => panic!("unexpected no-advance: {other:?}"),
    }
}

fn drive_to_normal_offer(host: &mut NormalController) -> OfferHand {
    for _ in 0..220 {
        match host.step_tick().expect("tick") {
            SimTickOutcome::Stepped(report) => match &report.post_state {
                PlayState::LevelUp(level) => {
                    assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
                    return host.view().offer_hand().expect("normal hand").clone();
                }
                PlayState::Playing => {}
                other => panic!("unexpected state {other:?}"),
            },
            SimTickOutcome::NoAdvance(other) => panic!("unexpected no-advance: {other:?}"),
        }
    }
    panic!("normal level-2 offer was not reached");
}

fn view_identity(host: &NormalController) -> NormalOfferIdentity {
    let view = host.view();
    let seq = host
        .publisher()
        .next_sequence()
        .expect("publisher next sequence available");
    NormalOfferIdentity::new(
        api::SnapshotId::new(
            api::SessionId::new(view.session_id().get()),
            api::GenerationId::new(view.generation_id().get()),
            seq,
        ),
        api_tick(view.tick().get()),
        view.ui_revision().get(),
    )
    .expect("checked presentation identity from real view metadata")
}

fn presentation_for(host: &NormalController) -> NormalOfferPresentation {
    let identity = view_identity(host);
    let view = host.view();
    match map_normal_offer_presentation(identity, &view).expect("mapping") {
        NormalOfferPresentationOutcome::Presentation(presentation) => *presentation,
        NormalOfferPresentationOutcome::NotNormalOffer(reason) => {
            panic!("expected normal offer presentation, got {reason:?}")
        }
    }
}

fn dto_key(key: OfferCardKey) -> NormalOfferCardKey {
    normal_offer_card_key_from_authority(key)
}

fn supported_index(host: &NormalController) -> u8 {
    (0..3u8)
        .find(|index| {
            matches!(
                host.view().normal_offer_card_application(*index),
                Ok(OfferCardApplication::SupportedHeldSkillLevelTwo { .. })
            )
        })
        .expect("one supported held skill card")
}

fn unsupported_index(host: &NormalController) -> u8 {
    (0..3u8)
        .find(|index| {
            matches!(
                host.view().normal_offer_card_application(*index),
                Ok(OfferCardApplication::Unsupported(_))
            )
        })
        .expect("one unsupported offered card")
}

fn source_text_roles(
    host: &NormalController,
    card: &d2s_sim::normal_offers::OfferHand,
    index: usize,
) -> NormalOfferSourceTextRoles {
    let key = dto_key(card.offered_card_keys[index]);
    let target = match host
        .view()
        .normal_offer_card_application(index as u8)
        .unwrap()
    {
        OfferCardApplication::SupportedHeldSkillLevelTwo { to_rank, .. } => {
            u16::from(to_rank.get())
        }
        OfferCardApplication::Unsupported(_) => {
            // Held level-2 cards target rank 2; all other pool cards target rank 1.
            if key == normal_offer_opener_from_authority(card.opener.unwrap()).card_key() {
                2
            } else {
                1
            }
        }
    };
    normal_offer_source_text_roles(key, target, NORMAL_OFFER_SOURCE_LOCALE).expect("source roles")
}

#[test]
fn natural_five_fallen_offer_maps_checked_frame_source_facts_and_same_view_status() {
    let mut host = five_fallen_fire_host();
    let initial = publish_normal_presentation(&mut host).expect("initial tick-0 HUD publishes");
    assert_eq!(initial.tick(), api_tick(0));
    let hand = drive_to_normal_offer(&mut host);
    assert_eq!(host.view().tick(), sim_tick(103));
    assert_eq!(hand.offer_epoch.get(), 1);
    assert_eq!(hand.opened_tick, sim_tick(103));
    assert_eq!(hand.opener, Some(OpeningSkill::FireBolt));
    assert_eq!(hand.creation, OfferCreationKind::NormalLevelUp);
    assert_eq!(hand.offered_card_keys.len(), 3);

    let before_save = host.export_save().expect("save");
    let before_rng = host.view().rng_snapshots();
    let before_draws = host.view().gameplay_draws();
    let before_tick = host.view().tick();
    let before_ui = host.view().ui_revision();
    let before_pending = host
        .view()
        .normal_world()
        .expect("active world")
        .pending_level_ups();
    assert_eq!(before_pending, 0, "pending was consumed at display");

    let identity = view_identity(&host);
    assert_eq!(identity.generation().get(), 0, "canonical generation zero");
    let view = host.view();
    let capture = capture_normal_offer_authority(&view).expect("capture");
    let facts = match capture {
        NormalOfferAuthorityCapture::NormalOffer(facts) => *facts,
        NormalOfferAuthorityCapture::NotNormalOffer(reason) => panic!("not normal: {reason:?}"),
    };
    assert_eq!(facts.session_id().get(), SESSION);
    assert_eq!(facts.generation_id().get(), GENERATION);
    assert_eq!(facts.authority_tick(), sim_tick(103));
    assert_eq!(facts.ui_revision().get(), view.ui_revision().get());
    assert_eq!(facts.offer_epoch(), hand.offer_epoch);
    assert_eq!(facts.creation(), OfferCreationKind::NormalLevelUp);
    assert_eq!(facts.opened_tick(), sim_tick(103));
    assert_eq!(facts.opener(), OpeningSkill::FireBolt);
    assert_eq!(
        facts.opener_skill(),
        api::normal_offer::NormalOfferOpenerSkill::FireBolt
    );
    assert_eq!(facts.held_rank(), SkillRank::LEVEL_ONE);
    assert_eq!(facts.skip_remaining(), 2);
    assert_eq!(
        facts.controls().skip_availability(),
        NormalOfferSkipAvailability::Available {
            remaining: std::num::NonZeroU8::new(2).unwrap()
        }
    );
    assert_eq!(
        facts.controls().reroll(),
        api::normal_offer::RerollUnavailable::CommandUnsupported
    );
    assert_eq!(
        facts.controls().banish(),
        api::normal_offer::BanishUnavailable::CommandUnsupported
    );
    assert_eq!(facts.skill_slots().held(), 1);
    assert_eq!(facts.skill_slots().capacity(), 6);
    assert_eq!(facts.passive_slots().held(), 0);
    assert_eq!(facts.passive_slots().capacity(), 6);
    assert_eq!(facts.reference_pin().build, "20261224.1");
    assert_eq!(facts.reference_pin().commit, "b9cdbd537");
    assert_eq!(
        facts.status(),
        &d2s_host::NormalCombatStatus::from_view(&view).expect("same-view status")
    );
    assert_eq!(facts.status().progress().level(), 2);
    assert_eq!(facts.status().progress().total_xp(), 5);
    assert_eq!(facts.status().progress().pending_level_ups(), 0);
    assert_eq!(facts.cards().len(), 3);
    for (index, card) in facts.cards().iter().enumerate() {
        assert_eq!(card.position().index(), index);
        assert_eq!(card.authority_key(), hand.offered_card_keys[index]);
        assert_eq!(card.key(), dto_key(hand.offered_card_keys[index]));
        assert_eq!(card.max_rank(), card.max_rank_from_catalog());
        assert_eq!(card.max_rank(), u16::from(card.catalog().max_level));
        assert_eq!(card.position().get(), index as u8);
        assert_eq!(card.provenance(), card.catalog().provenance);
        assert_eq!(card.visual().key(), card.key().visual_key());
        assert_eq!(card.visual().frame(), NormalOfferFrameStyle::Base);
        let expected_rarity = match card.key() {
            NormalOfferCardKey::Skill(_) => NormalOfferRarity::Magic,
            NormalOfferCardKey::Passive(_) => NormalOfferRarity::Rare,
        };
        assert_eq!(card.visual().rarity(), expected_rarity);
        let NormalOfferCardContent::SourceBacked(text) = card.content() else {
            panic!("expected source-backed text");
        };
        let roles = source_text_roles(&host, &hand, index);
        assert_eq!(text.title().text(), roles.title());
        assert_eq!(text.subtitle().text(), roles.subtitle());
        assert_eq!(text.brief().text(), roles.brief());
        assert_eq!(text.description().text(), roles.description());
        for role in [
            (text.title(), NormalOfferTextRole::Title),
            (text.subtitle(), NormalOfferTextRole::Subtitle),
            (text.brief(), NormalOfferTextRole::Brief),
            (text.description(), NormalOfferTextRole::Description),
        ] {
            assert_eq!(role.0.card_key(), card.key());
            assert_eq!(role.0.role(), role.1);
            assert_eq!(role.0.target_rank(), card.target_rank());
            assert_eq!(role.0.locale(), NORMAL_OFFER_SOURCE_LOCALE);
            assert_eq!(
                role.0.source_key(),
                normal_offer_source_key(card.provenance(), role.1)
            );
            assert!(role.0.source_key().starts_with(card.provenance().rule_id));
        }
        assert_eq!(
            text.detail(),
            &api::normal_offer::NormalOfferCardDetail::NotProvided
        );
    }

    let frame = normal_offer_frame(identity, &facts).expect("checked frame");
    frame.validate().expect("frame validates");
    assert_eq!(frame.identity(), identity);
    assert_eq!(frame.epoch().get(), 1);
    assert_eq!(frame.opened_tick(), api_tick(103));
    assert_eq!(
        frame.opener(),
        api::normal_offer::NormalOfferOpenerSkill::FireBolt
    );
    assert_eq!(frame.offers().len(), 3);
    assert_eq!(frame.controls(), facts.controls());
    assert_eq!(frame.offers()[0].key(), facts.cards()[0].key());
    for (frame_card, fact_card) in frame.offers().iter().zip(facts.cards()) {
        assert_eq!(frame_card.key(), fact_card.key());
        assert_eq!(frame_card.ranks(), fact_card.ranks());
        assert_eq!(frame_card.application(), fact_card.application());
        assert_eq!(frame_card.support(), fact_card.support());
        assert_eq!(frame_card.content(), fact_card.content());
    }
    // Checked identity mismatch against same-view facts is rejected typed, never remapped.
    let mut wrong_generation_snapshot = identity.snapshot();
    wrong_generation_snapshot.generation = api::GenerationId::new(1);
    let wrong_generation = NormalOfferIdentity::new(
        wrong_generation_snapshot,
        identity.tick(),
        identity.ui_revision(),
    )
    .unwrap();
    assert_eq!(
        normal_offer_frame(wrong_generation, &facts).unwrap_err(),
        NormalOfferPresentationError::IdentityViewMismatch {
            field: "generation"
        }
    );
    assert_eq!(
        normal_offer_frame(
            NormalOfferIdentity::new(identity.snapshot(), api_tick(102), identity.ui_revision())
                .unwrap(),
            &facts
        )
        .unwrap_err(),
        NormalOfferPresentationError::IdentityViewMismatch { field: "tick" }
    );
    assert_eq!(
        normal_offer_frame(
            NormalOfferIdentity::new(
                identity.snapshot(),
                identity.tick(),
                identity.ui_revision() + 1
            )
            .unwrap(),
            &facts
        )
        .unwrap_err(),
        NormalOfferPresentationError::IdentityViewMismatch {
            field: "ui_revision"
        }
    );
    let outcome = map_normal_offer_presentation(identity, &view).expect("same-view mapping");
    match outcome {
        NormalOfferPresentationOutcome::Presentation(presentation) => {
            assert_eq!(presentation.frame(), &frame);
            assert_eq!(presentation.facts(), &facts);
        }
        NormalOfferPresentationOutcome::NotNormalOffer(reason) => panic!("not normal: {reason:?}"),
    }

    // Capture/map are read-only: no pending consume/refund, no RNG/time/UI/ledger change.
    assert_eq!(host.export_save().unwrap(), before_save);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().ui_revision(), before_ui);
    assert_eq!(
        host.view().normal_world().unwrap().pending_level_ups(),
        before_pending
    );
    // Modal freeze: direct step, pause and resume do not advance or mutate.
    let frozen = host.export_save().unwrap();
    let SimTickOutcome::NoAdvance(no_advance) = host.step_tick().expect("frozen step") else {
        panic!("modal step must not advance");
    };
    assert_eq!(no_advance.tick, before_tick);
    assert!(matches!(no_advance.state, PlayState::LevelUp(_)));
    assert!(host.pause().is_err());
    assert!(host.resume().is_err());
    assert_eq!(host.export_save().unwrap(), frozen);
    assert_eq!(host.view().tick(), before_tick);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().gameplay_draws(), before_draws);
}

#[test]
fn all_ten_pool_cards_map_source_text_ranks_visuals_numeric_facts_and_unsupported_reasons() {
    let registry = normal_offer_source_text_registry().expect("source registry");
    assert_eq!(registry.len(), 13);
    for entry in &registry {
        assert_eq!(entry.locale(), "en-US");
        assert!(!entry.roles().title().is_empty());
        assert!(!entry.roles().subtitle().is_empty());
        assert!(!entry.roles().brief().is_empty());
        assert!(!entry.roles().description().is_empty());
        assert!(entry.roles().title().len() <= 1024 * 1024);
    }
    for key in NormalOfferCardKey::ALL {
        assert!(registry.iter().any(|entry| entry.key() == key));
    }

    let openers = [
        OpeningSkill::FireBolt,
        OpeningSkill::IceBolt,
        OpeningSkill::ChargedBolt,
    ];
    let mut all_keys = std::collections::BTreeSet::new();
    for opener in openers {
        let pool = d2s_sim::normal_upgrades::level_two_pool(opener);
        assert_eq!(pool.len(), 10);
        for (index, catalog) in pool.iter().enumerate() {
            let authority_key = OfferCardKey::new(catalog.key);
            let key = dto_key(authority_key);
            all_keys.insert(key);
            let presentation_position = NormalOfferPosition::try_new((index % 3) as u8).unwrap();
            let facts = normal_offer_card_facts_for_pool_card(
                opener,
                presentation_position,
                authority_key,
                Some(SkillRank::LEVEL_ONE),
            )
            .expect("catalog card maps");
            assert_eq!(facts.position().index(), index % 3);
            assert_eq!(facts.key(), key);
            assert_eq!(facts.authority_key(), authority_key);
            assert_eq!(facts.catalog(), catalog);
            assert_eq!(facts.max_rank(), u16::from(catalog.max_level));
            assert_eq!(facts.max_rank_from_catalog(), u16::from(catalog.max_level));
            assert_eq!(facts.max_rank(), key.expected_max_rank());
            assert_eq!(facts.target_rank(), u16::from(catalog.level));
            assert_eq!(facts.visual().key(), key.visual_key());
            assert_eq!(facts.visual().frame(), NormalOfferFrameStyle::Base);
            match key {
                NormalOfferCardKey::Skill(_) => {
                    assert_eq!(facts.visual().rarity(), NormalOfferRarity::Magic)
                }
                NormalOfferCardKey::Passive(_) => {
                    assert_eq!(facts.visual().rarity(), NormalOfferRarity::Rare)
                }
            }
            let authority_app = d2s_sim::normal_offers::card_application(
                opener,
                authority_key,
                Some(SkillRank::LEVEL_ONE),
            )
            .expect("authority application");
            assert_eq!(facts.authority_application(), authority_app);
            let held =
                authority_key.card_key() == d2s_sim::normal_upgrades::held_upgrade_key(opener);
            let supported =
                held && matches!(opener, OpeningSkill::FireBolt | OpeningSkill::IceBolt);
            assert_eq!(facts.selectable(), supported);
            if supported {
                assert_eq!(
                    facts.application(),
                    NormalOfferApplication::SupportedHeldSkillLevelTwo {
                        skill: normal_offer_opener_from_authority(opener)
                    }
                );
                assert_eq!(facts.support(), NormalOfferCardSupport::Selectable);
                assert_eq!(facts.current_rank(), 1);
                assert_eq!(facts.target_rank(), 2);
            } else {
                assert_eq!(facts.current_rank(), if held { 1 } else { 0 });
                assert_eq!(facts.target_rank(), if held { 2 } else { 1 });
                let NormalOfferApplication::Unsupported(reason) = facts.application() else {
                    panic!("unsupported card cannot be selectable");
                };
                assert_eq!(facts.support(), NormalOfferCardSupport::Unsupported(reason));
                match authority_app {
                    OfferCardApplication::Unsupported(OfferCardUnsupported::Catalog(effect)) => {
                        let expected_reason = match effect {
                            d2s_sim::normal_upgrades::UnsupportedCardEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented => {
                                NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented
                            }
                            d2s_sim::normal_upgrades::UnsupportedCardEffect::PassiveEffectApplicationNotImplemented { passive } => {
                                NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented {
                                    passive: match passive {
                                        d2s_sim::normal_upgrades::PassiveId::Vitality => NormalOfferPassiveKey::Vitality,
                                        d2s_sim::normal_upgrades::PassiveId::FasterCastRate => NormalOfferPassiveKey::FasterCastRate,
                                        d2s_sim::normal_upgrades::PassiveId::FasterRunWalk => NormalOfferPassiveKey::FasterRunWalk,
                                        d2s_sim::normal_upgrades::PassiveId::ReplenishLife => NormalOfferPassiveKey::ReplenishLife,
                                        d2s_sim::normal_upgrades::PassiveId::Telekinesis => NormalOfferPassiveKey::Telekinesis,
                                        d2s_sim::normal_upgrades::PassiveId::Warmth => NormalOfferPassiveKey::Warmth,
                                    },
                                }
                            }
                            d2s_sim::normal_upgrades::UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits => {
                                NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                            }
                            d2s_sim::normal_upgrades::UnsupportedCardEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled => {
                                NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled
                            }
                            d2s_sim::normal_upgrades::UnsupportedCardEffect::TelekinesisReachRequiresTranscendentalPower => {
                                panic!("Telekinesis application reason must remain passive-not-implemented")
                            }
                        };
                        assert_eq!(reason, NormalOfferCardUnsupported::Catalog(expected_reason));
                    }
                    OfferCardApplication::Unsupported(
                        OfferCardUnsupported::HeldSkillNotAtLevelOne { .. },
                    ) => {
                        panic!("rank-one held card cannot report HeldSkillNotAtLevelOne")
                    }
                    OfferCardApplication::SupportedHeldSkillLevelTwo { .. } => unreachable!(),
                }
            }
            let registry_entry = registry
                .iter()
                .find(|entry| entry.key() == key && entry.target_rank() == facts.target_rank())
                .expect("registry covers offered card/rank");
            assert_eq!(registry_entry.provenance(), catalog.provenance);
            let NormalOfferCardContent::SourceBacked(text) = facts.content() else {
                panic!("source-backed text expected for all ten pool cards");
            };
            assert_eq!(text.title().text(), registry_entry.roles().title());
            assert_eq!(text.subtitle().text(), registry_entry.roles().subtitle());
            assert_eq!(text.brief().text(), registry_entry.roles().brief());
            assert_eq!(
                text.description().text(),
                registry_entry.roles().description()
            );
        }
    }
    assert_eq!(
        all_keys.len(),
        10,
        "all ten keys covered across opener pools"
    );

    // Exact source texts for all ten identities at their offered ranks.
    let text = |key: NormalOfferCardKey, rank: u16, role: NormalOfferTextRole| {
        match normal_offer_source_text(key, rank, role, "en-US") {
            NormalOfferSourceTextResolution::Literal(value) => value,
            other => panic!("expected literal text, got {other:?}"),
        }
    };
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    let ice = NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt);
    let charged = NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt);
    let armor = NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor);
    let vitality = NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality);
    let fcr = NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate);
    let frw = NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk);
    let replenish = NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife);
    let telekinesis = NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis);
    let warmth = NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth);
    assert_eq!(text(fire, 1, NormalOfferTextRole::Title), "Fire Bolt");
    assert_eq!(
        text(fire, 1, NormalOfferTextRole::Subtitle),
        "New skill 2/6"
    );
    assert_eq!(text(fire, 1, NormalOfferTextRole::Brief), "New skill");
    assert_eq!(
        text(fire, 1, NormalOfferTextRole::Description),
        "Fires 1 bolt at the nearest monsters for 21 damage."
    );
    assert_eq!(text(fire, 2, NormalOfferTextRole::Subtitle), "Level 1 to 2");
    assert_eq!(text(fire, 2, NormalOfferTextRole::Brief), "Level 2");
    assert_eq!(
        text(fire, 2, NormalOfferTextRole::Description),
        "Fires 1 bolt at the nearest monsters for 25 damage."
    );
    assert_eq!(
        text(ice, 1, NormalOfferTextRole::Description),
        "Fires 1 bolt of ice that pierces 1 and chills, for 18 damage."
    );
    assert_eq!(
        text(ice, 2, NormalOfferTextRole::Description),
        "Fires 1 bolt of ice that pierces 1 and chills, for 21 damage."
    );
    assert_eq!(
        text(charged, 1, NormalOfferTextRole::Description),
        "Fires 5 sparks of lightning for 11 damage each."
    );
    assert_eq!(
        text(charged, 2, NormalOfferTextRole::Description),
        "Fires 7 sparks of lightning for 12 damage each."
    );
    assert_eq!(text(armor, 1, NormalOfferTextRole::Title), "Frozen Armor");
    assert_eq!(
        text(armor, 1, NormalOfferTextRole::Subtitle),
        "New skill 2/6"
    );
    assert_eq!(
        text(armor, 1, NormalOfferTextRole::Description),
        "For 9s, melee attackers freeze for 1.4s, and 4% of blows and missiles miss you."
    );
    assert_eq!(text(vitality, 1, NormalOfferTextRole::Title), "Vitality");
    assert_eq!(
        text(vitality, 1, NormalOfferTextRole::Subtitle),
        "New passive 1/6"
    );
    assert_eq!(text(vitality, 1, NormalOfferTextRole::Brief), "New passive");
    assert_eq!(
        text(vitality, 1, NormalOfferTextRole::Description),
        "+20 maximum life and +3% maximum life"
    );
    assert_eq!(text(fcr, 1, NormalOfferTextRole::Title), "Faster Cast Rate");
    assert_eq!(
        text(fcr, 1, NormalOfferTextRole::Description),
        "+10% Faster Cast Rate: skills recharge 11% faster for you now"
    );
    assert_eq!(
        text(frw, 1, NormalOfferTextRole::Description),
        "+10% Faster Run/Walk"
    );
    assert_eq!(
        text(replenish, 1, NormalOfferTextRole::Title),
        "Replenish Life"
    );
    assert_eq!(
        text(replenish, 1, NormalOfferTextRole::Description),
        "Regenerate 0.5 life and 0.2% of maximum life per second"
    );
    assert_eq!(
        text(telekinesis, 1, NormalOfferTextRole::Title),
        "Telekinesis"
    );
    assert_eq!(
        text(telekinesis, 1, NormalOfferTextRole::Description),
        "Pick things up from 22% farther away"
    );
    assert_eq!(text(warmth, 1, NormalOfferTextRole::Title), "Warmth");
    assert_eq!(
        text(warmth, 1, NormalOfferTextRole::Description),
        "Skills recharge 15% faster"
    );

    // Visual mapping expected by the source table.
    assert_eq!(fcr.visual_key(), NormalOfferVisualKey::Amulet);
    assert_eq!(replenish.visual_key(), NormalOfferVisualKey::Ring);
    assert_eq!(vitality.visual_key(), NormalOfferVisualKey::SmallCharm);
    assert_eq!(frw.visual_key(), NormalOfferVisualKey::Boots);
    assert_eq!(telekinesis.visual_key(), NormalOfferVisualKey::Telekinesis);
    assert_eq!(warmth.visual_key(), NormalOfferVisualKey::Warmth);
    assert_eq!(armor.visual_key(), NormalOfferVisualKey::FrozenArmor);

    // Numeric catalog facts stay distinct from display strings and never implement extra mechanics.
    let fire_l2 = normal_offer_card_facts_for_pool_card(
        OpeningSkill::FireBolt,
        NormalOfferPosition::FIRST,
        OfferCardKey::new(CardKey::Skill(
            d2s_sim::normal_upgrades::UpgradeSkillId::FireBolt,
        )),
        Some(SkillRank::LEVEL_ONE),
    )
    .unwrap();
    match fire_l2.numeric_effect() {
        CardEffect::ProjectileSkill(effect) => {
            assert_eq!(effect.damage_per_projectile, 25);
            assert_eq!(effect.projectile_count, 1);
            assert_eq!(
                effect.recharge,
                d2s_sim::normal_upgrades::RechargeEffect::ExactUnits(23_460)
            );
            assert_eq!(effect.pierce_count, 0);
        }
        other => panic!("unexpected fire effect {other:?}"),
    }
    let ice_l2 = normal_offer_card_facts_for_pool_card(
        OpeningSkill::IceBolt,
        NormalOfferPosition::FIRST,
        OfferCardKey::new(CardKey::Skill(
            d2s_sim::normal_upgrades::UpgradeSkillId::IceBolt,
        )),
        Some(SkillRank::LEVEL_ONE),
    )
    .unwrap();
    match ice_l2.numeric_effect() {
        CardEffect::ProjectileSkill(effect) => {
            assert_eq!(effect.damage_per_projectile, 21);
            assert_eq!(effect.projectile_count, 1);
            assert_eq!(
                effect.recharge,
                d2s_sim::normal_upgrades::RechargeEffect::ExactUnits(33_480)
            );
            assert_eq!(effect.pierce_count, 1);
            assert_eq!(effect.chill_units, Some(36_000));
        }
        other => panic!("unexpected ice effect {other:?}"),
    }
    let charged_l2 = normal_offer_card_facts_for_pool_card(
        OpeningSkill::ChargedBolt,
        NormalOfferPosition::FIRST,
        OfferCardKey::new(CardKey::Skill(
            d2s_sim::normal_upgrades::UpgradeSkillId::ChargedBolt,
        )),
        Some(SkillRank::LEVEL_ONE),
    )
    .unwrap();
    assert!(!charged_l2.selectable());
    match charged_l2.numeric_effect() {
        CardEffect::ProjectileSkill(effect) => {
            assert_eq!(effect.damage_per_projectile, 12);
            assert_eq!(effect.projectile_count, 7);
            match effect.recharge {
                d2s_sim::normal_upgrades::RechargeEffect::UnsupportedExactFormula(formula) => {
                    assert_eq!(formula.root_degree, 7);
                    assert_eq!(
                        formula.reason,
                        d2s_sim::normal_upgrades::UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                    );
                }
                other => panic!("charged L2 recharge must stay unsupported, got {other:?}"),
            }
        }
        other => panic!("unexpected charged effect {other:?}"),
    }
    let armor_facts = normal_offer_card_facts_for_pool_card(
        OpeningSkill::FireBolt,
        NormalOfferPosition::THIRD,
        OfferCardKey::new(CardKey::Skill(
            d2s_sim::normal_upgrades::UpgradeSkillId::FrozenArmor,
        )),
        Some(SkillRank::LEVEL_ONE),
    )
    .unwrap();
    assert!(!armor_facts.selectable());
    match armor_facts.numeric_effect() {
        CardEffect::FrozenArmor(effect) => {
            assert_eq!(effect.duration_units, 270_000);
            assert_eq!(effect.cooldown_units, 390_000);
            assert_eq!(effect.freeze_units, 43_200);
            assert_ne!(effect.freeze_units, 42_000);
            assert_eq!(effect.miss_chance, ExactRatio::new(4, 100));
        }
        other => panic!("unexpected armor effect {other:?}"),
    }
    // Telekinesis numeric fact remains explicitly transcendental; the source
    // display literal is not an exact gameplay percentage.
    let tele_facts = normal_offer_card_facts_for_pool_card(
        OpeningSkill::FireBolt,
        NormalOfferPosition::THIRD,
        OfferCardKey::new(CardKey::Passive(
            d2s_sim::normal_upgrades::PassiveId::Telekinesis,
        )),
        Some(SkillRank::LEVEL_ONE),
    )
    .unwrap();
    match tele_facts.numeric_effect() {
        CardEffect::Passive(d2s_sim::normal_upgrades::PassiveEffect::Telekinesis {
            level_one_reach_ratio,
            ..
        }) => assert_eq!(
            level_one_reach_ratio,
            ComputedRatio::UnsupportedExact(
                d2s_sim::normal_upgrades::UnsupportedCardEffect::TelekinesisReachRequiresTranscendentalPower
            )
        ),
        other => panic!("unexpected telekinesis effect {other:?}"),
    }

    // Held-not-level-one is preserved as a typed unsupported error, not coerced
    // into a rank-2 selectable/representable card.
    let held_fire = OfferCardKey::new(CardKey::Skill(
        d2s_sim::normal_upgrades::UpgradeSkillId::FireBolt,
    ));
    assert_eq!(
        normal_offer_card_facts_for_pool_card(
            OpeningSkill::FireBolt,
            NormalOfferPosition::FIRST,
            held_fire,
            Some(SkillRank::LEVEL_TWO)
        )
        .unwrap_err(),
        NormalOfferPresentationError::HeldSkillNotAtLevelOneOfferUnsupported {
            skill: OpeningSkill::FireBolt,
            rank: 2,
            card_key: held_fire,
        }
    );
    assert_eq!(
        normal_offer_card_facts_for_pool_card(
            OpeningSkill::FireBolt,
            NormalOfferPosition::FIRST,
            held_fire,
            None
        )
        .unwrap_err(),
        NormalOfferPresentationError::HeldSkillNotAtLevelOneOfferUnsupported {
            skill: OpeningSkill::FireBolt,
            rank: 0,
            card_key: held_fire,
        }
    );
}

#[test]
fn every_held_card_rejects_missing_or_non_rank_one_input_without_relabelling() {
    for opener in [
        OpeningSkill::FireBolt,
        OpeningSkill::IceBolt,
        OpeningSkill::ChargedBolt,
    ] {
        let card_key = OfferCardKey::new(d2s_sim::normal_upgrades::held_upgrade_key(opener));
        for held_rank in [None, Some(SkillRank::LEVEL_TWO)] {
            assert_eq!(
                normal_offer_card_facts_for_pool_card(
                    opener,
                    NormalOfferPosition::FIRST,
                    card_key,
                    held_rank,
                )
                .unwrap_err(),
                NormalOfferPresentationError::HeldSkillNotAtLevelOneOfferUnsupported {
                    skill: opener,
                    rank: held_rank.map_or(0, |rank| rank.get()),
                    card_key,
                },
                "out-of-domain held rank must not be replaced with rank one"
            );
        }
    }

    let charged = OfferCardKey::new(CardKey::Skill(
        d2s_sim::normal_upgrades::UpgradeSkillId::ChargedBolt,
    ));
    let facts = normal_offer_card_facts_for_pool_card(
        OpeningSkill::ChargedBolt,
        NormalOfferPosition::FIRST,
        charged,
        Some(SkillRank::LEVEL_ONE),
    )
    .expect("a valid Charged rank-one card retains its exact catalog refusal");
    assert_eq!(facts.current_rank(), 1);
    assert_eq!(facts.target_rank(), 2);
    assert_eq!(
        facts.authority_application(),
        OfferCardApplication::Unsupported(OfferCardUnsupported::Catalog(
            d2s_sim::normal_upgrades::UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
        ))
    );
}

#[test]
fn source_text_formatter_maps_explicit_unavailable_locale_roles_and_dto_text_field_checks() {
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    assert_eq!(
        normal_offer_source_text(fire, 2, NormalOfferTextRole::Description, "ko-KR"),
        NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::UnsupportedLocale
        )
    );
    assert_eq!(
        normal_offer_source_text(fire, 2, NormalOfferTextRole::Detail, "en-US"),
        NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole
        )
    );
    assert_eq!(
        normal_offer_source_text(
            NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
            2,
            NormalOfferTextRole::Description,
            "en-US"
        ),
        NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole
        )
    );
    assert_eq!(
        normal_offer_source_text(fire, 3, NormalOfferTextRole::Description, "en-US"),
        NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole
        )
    );
    assert_eq!(
        normal_offer_source_text_roles(fire, 2, "ko-KR").unwrap_err(),
        NormalOfferTextUnavailable::UnsupportedLocale
    );
    // New-skill/new-passive counts are explicit inputs, never blindly defaulted.
    let new_one = normal_offer_source_text_roles_with_counts(
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        1,
        "en-US",
        1,
        0,
    )
    .unwrap();
    assert_eq!(new_one.subtitle(), "New skill 2/6");
    let new_zero = normal_offer_source_text_roles_with_counts(
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        1,
        "en-US",
        0,
        0,
    )
    .unwrap();
    assert_eq!(new_zero.subtitle(), "New skill 1/6");
    let passive_one = normal_offer_source_text_roles_with_counts(
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
        1,
        "en-US",
        1,
        0,
    )
    .unwrap();
    assert_eq!(passive_one.subtitle(), "New passive 1/6");
    let catalog_fire_l2 = d2s_sim::normal_upgrades::level_two_pool(OpeningSkill::FireBolt)
        .iter()
        .find(|card| card.key == CardKey::Skill(d2s_sim::normal_upgrades::UpgradeSkillId::FireBolt))
        .unwrap();
    assert_eq!(
        normal_offer_source_description_from_catalog(
            catalog_fire_l2,
            2,
            NORMAL_OFFER_SOURCE_LOCALE
        ),
        NormalOfferSourceTextResolution::Literal(
            "Fires 1 bolt at the nearest monsters for 25 damage.".to_owned()
        )
    );

    // Checked DTO text constructor rejects wrong role, locale, subject or rank;
    // the mapper can never silently repair such mismatches.
    let roles = normal_offer_source_text_roles(fire, 2, "en-US").unwrap();
    let localized = |role, text: &str, locale: &str, key, rank| {
        NormalOfferLocalizedText::new(key, role, rank, locale, "src", text).unwrap()
    };
    let title = localized(NormalOfferTextRole::Title, roles.title(), "en-US", fire, 2);
    let subtitle = localized(
        NormalOfferTextRole::Subtitle,
        roles.subtitle(),
        "en-US",
        fire,
        2,
    );
    let brief = localized(NormalOfferTextRole::Brief, roles.brief(), "en-US", fire, 2);
    let description = localized(
        NormalOfferTextRole::Description,
        roles.description(),
        "en-US",
        fire,
        2,
    );
    let detail = api::normal_offer::NormalOfferCardDetail::NotProvided;
    let text = NormalOfferCardText::new(
        fire,
        2,
        title.clone(),
        subtitle.clone(),
        brief.clone(),
        description.clone(),
        detail.clone(),
    )
    .unwrap();
    assert_eq!(text.title().text(), roles.title());

    let swapped = NormalOfferCardText::new(
        fire,
        2,
        title.clone(),
        subtitle.clone(),
        subtitle.clone(),
        description.clone(),
        detail.clone(),
    )
    .unwrap_err();
    assert_eq!(
        swapped,
        DtoError::TextRoleMismatch {
            expected: NormalOfferTextRole::Brief,
            found: NormalOfferTextRole::Subtitle,
        }
    );
    let wrong_locale_subtitle = localized(
        NormalOfferTextRole::Subtitle,
        roles.subtitle(),
        "ko-KR",
        fire,
        2,
    );
    assert_eq!(
        NormalOfferCardText::new(
            fire,
            2,
            title.clone(),
            wrong_locale_subtitle,
            brief.clone(),
            description.clone(),
            detail.clone(),
        )
        .unwrap_err(),
        DtoError::LocaleMismatch {
            key: fire,
            expected: "en-US".to_owned(),
            found: "ko-KR".to_owned(),
        }
    );
    let ice = NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt);
    let wrong_subject = localized(
        NormalOfferTextRole::Subtitle,
        roles.subtitle(),
        "en-US",
        ice,
        2,
    );
    assert_eq!(
        NormalOfferCardText::new(
            fire,
            2,
            title.clone(),
            wrong_subject,
            brief.clone(),
            description.clone(),
            detail.clone(),
        )
        .unwrap_err(),
        DtoError::TextSubjectMismatch {
            expected: fire,
            found: ice,
        }
    );
    let wrong_rank = localized(NormalOfferTextRole::Brief, roles.brief(), "en-US", fire, 1);
    assert_eq!(
        NormalOfferCardText::new(fire, 2, title, subtitle, wrong_rank, description, detail,)
            .unwrap_err(),
        DtoError::TextRankMismatch {
            expected: 2,
            found: 1,
        }
    );
}

#[test]
fn selection_intent_guards_revalidate_current_view_and_emit_canonical_host_actions() {
    let mut host = five_fallen_fire_host();
    let hand = drive_to_normal_offer(&mut host);
    let presentation = presentation_for(&host);
    let frame = presentation.frame();
    let revision = frame.identity().ui_revision();
    let supported = supported_index(&host);
    let supported_key = dto_key(hand.offered_card_keys[usize::from(supported)]);
    let unsupported = unsupported_index(&host);
    let _ = dto_key(hand.offered_card_keys[usize::from(unsupported)]);
    let _ = frame.epoch();

    // Valid pick intent through DTO frame checked selection + current view revalidation.
    let pick_intent = frame
        .selection_intent_at(supported, supported_key)
        .expect("selectable intent");
    let before_save = host.export_save().unwrap();
    let before_rng = host.view().rng_snapshots();
    let before_draws = host.view().gameplay_draws();
    let before_tick = host.view().tick();
    let before_cooldown = host
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
        .remaining_units();
    let request = validate_normal_offer_selection_intent(&presentation, &pick_intent, &host.view())
        .expect("valid pick request");
    assert_eq!(request.expected_offer_epoch(), hand.offer_epoch);
    assert_eq!(request.index(), supported);
    assert_eq!(
        request.expected_card_key(),
        hand.offered_card_keys[usize::from(supported)]
    );
    assert_eq!(request.expected_ui_revision().get(), revision);
    assert_eq!(
        request.command_action(),
        NormalCommandAction::PickNormalLevelUpCard {
            expected_offer_epoch: hand.offer_epoch,
            index: supported,
            expected_card_key: hand.offered_card_keys[usize::from(supported)],
        }
    );
    // Guards are read-only and do not mutate authority.
    assert_eq!(host.export_save().unwrap(), before_save);

    let mut receiver = NormalLiveInputReceiver::new();
    receiver
        .try_enqueue(request.to_command_input(CommandId::new(700).unwrap()))
        .unwrap();
    let planned = receiver.build_command_batch(&host).unwrap();
    assert_eq!(planned.len(), 1);
    assert_eq!(
        planned[0].payload(),
        &ClientCommand::PickCard { index: supported }
    );
    assert_eq!(planned[0].expected_ui_revision(), Some(revision));
    let NormalInputOutcome::Commands(receipt) = receiver.commit(&mut host).unwrap() else {
        panic!("pick admitted");
    };
    assert_eq!(receipt.admitted, vec![CommandId::new(700).unwrap()]);
    assert_eq!(host.view().pending_command_count(), 1);
    assert!(matches!(
        host.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
    ));
    assert_eq!(
        host.view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().tick(), before_tick);
    // Between-tick resolution applies the upgraded rank and preserves cooldown;
    // the pick/skip window consumes no RNG and advances no tick.
    let between = host.apply_between_tick_commands().unwrap();
    assert_eq!(between.applied, vec![CommandId::new(700).unwrap()]);
    assert_eq!(between.tick, before_tick);
    assert!(matches!(between.state, PlayState::Playing));
    assert_eq!(host.view().gameplay_draws(), before_draws);
    assert_eq!(host.view().rng_snapshots(), before_rng);
    assert_eq!(host.view().tick(), before_tick);
    assert!(host.view().offer_hand().is_none());
    {
        let view = host.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
                .remaining_units(),
            before_cooldown
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
    }
    // Replaying the stale displayed intent after closure fails typed with no mutation.
    let after_pick_save = host.export_save().unwrap();
    let replay = validate_normal_offer_selection_intent(&presentation, &pick_intent, &host.view())
        .unwrap_err();
    assert!(matches!(
        replay,
        NormalOfferSelectionRejection::NotNormalOffer(
            NormalOfferNotPresentReason::Playing
                | NormalOfferNotPresentReason::WorldlessNoNormalOffer
        ) | NormalOfferSelectionRejection::StaleUiRevision { .. }
    ));
    assert_eq!(host.export_save().unwrap(), after_pick_save);

    // Negative pick guards on a fresh offer: stale UI revision, wrong epoch, wrong
    // key, reordered index/key, unsupported card and out-of-range index all reject
    // typed with no authority/RNG/tick mutation.
    let mut host2 = five_fallen_fire_host();
    let hand2 = drive_to_normal_offer(&mut host2);
    let presentation2 = presentation_for(&host2);
    let frame2 = presentation2.frame();
    let supported2 = supported_index(&host2);
    let supported_key2 = dto_key(hand2.offered_card_keys[usize::from(supported2)]);
    let unsupported2 = unsupported_index(&host2);
    let unsupported_key2 = dto_key(hand2.offered_card_keys[usize::from(unsupported2)]);
    let baseline = host2.export_save().unwrap();
    let baseline_rng = host2.view().rng_snapshots();
    let baseline_tick = host2.view().tick();
    let revision2 = frame2.identity().ui_revision();
    let epoch2 = frame2.epoch();

    let stale_intent = NormalOfferSelectionIntent::new(
        epoch2,
        NormalOfferPosition::try_new(supported2).unwrap(),
        supported_key2,
        revision2 - 1,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_selection_intent(&presentation2, &stale_intent, &host2.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::UiRevisionMismatch {
            expected: revision2 - 1,
            displayed: revision2,
        })
    );
    assert_eq!(host2.export_save().unwrap(), baseline);

    let wrong_epoch_intent = NormalOfferSelectionIntent::new(
        NormalOfferEpoch::try_new(epoch2.get() + 1).unwrap(),
        NormalOfferPosition::try_new(supported2).unwrap(),
        supported_key2,
        revision2,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_selection_intent(&presentation2, &wrong_epoch_intent, &host2.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::StaleEpoch {
            expected: NormalOfferEpoch::try_new(epoch2.get() + 1).unwrap(),
            displayed: epoch2,
        })
    );
    assert_eq!(host2.export_save().unwrap(), baseline);

    assert_eq!(
        frame2
            .selection_intent_at(supported2, unsupported_key2)
            .unwrap_err(),
        NormalOfferSelectionError::CardKeyMismatch {
            position: NormalOfferPosition::try_new(supported2).unwrap(),
            expected: unsupported_key2,
            displayed: supported_key2,
        }
    );
    let wrong_key_intent = NormalOfferSelectionIntent::new(
        epoch2,
        NormalOfferPosition::try_new(supported2).unwrap(),
        unsupported_key2,
        revision2,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_selection_intent(&presentation2, &wrong_key_intent, &host2.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::CardKeyMismatch {
            position: NormalOfferPosition::try_new(supported2).unwrap(),
            expected: unsupported_key2,
            displayed: supported_key2,
        })
    );
    assert_eq!(
        frame2
            .selection_intent_at(unsupported2, unsupported_key2)
            .unwrap_err(),
        NormalOfferSelectionError::CardNotSelectable {
            position: NormalOfferPosition::try_new(unsupported2).unwrap(),
            key: unsupported_key2,
        }
    );
    let unsupported_intent = NormalOfferSelectionIntent::new(
        epoch2,
        NormalOfferPosition::try_new(unsupported2).unwrap(),
        unsupported_key2,
        revision2,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_selection_intent(&presentation2, &unsupported_intent, &host2.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::CardNotSelectable {
            position: NormalOfferPosition::try_new(unsupported2).unwrap(),
            key: unsupported_key2,
        })
    );
    // Reordered index/key (supported key at the other card's index).
    let other_index = (0..3u8)
        .find(|index| {
            *index != supported2
                && hand2.offered_card_keys[usize::from(*index)]
                    == hand2.offered_card_keys[usize::from(supported2)]
        })
        .unwrap_or(unsupported2);
    let reordered = NormalOfferSelectionIntent::new(
        epoch2,
        NormalOfferPosition::try_new(other_index).unwrap(),
        supported_key2,
        revision2,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_selection_intent(&presentation2, &reordered, &host2.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::CardKeyMismatch {
            position: NormalOfferPosition::try_new(other_index).unwrap(),
            expected: supported_key2,
            displayed: dto_key(hand2.offered_card_keys[usize::from(other_index)]),
        })
    );
    assert_eq!(
        frame2.selection_intent_at(3, supported_key2).unwrap_err(),
        NormalOfferSelectionError::IndexOutOfBounds { found: 3 }
    );
    assert_eq!(host2.export_save().unwrap(), baseline);
    assert_eq!(host2.view().rng_snapshots(), baseline_rng);
    assert_eq!(host2.view().tick(), baseline_tick);

    // Valid skip intent via explicit DTO controls + authoritative runtime and host action.
    let skip_intent = NormalOfferSkipIntent::new(epoch2, revision2).unwrap();
    let skip_request =
        validate_normal_offer_skip_intent(&presentation2, &skip_intent, &host2.view())
            .expect("valid skip request");
    assert_eq!(skip_request.expected_offer_epoch(), hand2.offer_epoch);
    assert_eq!(skip_request.expected_ui_revision().get(), revision2);
    assert_eq!(skip_request.skip_remaining(), 2);
    assert_eq!(
        skip_request.command_action(),
        NormalCommandAction::SkipNormalLevelUp {
            expected_offer_epoch: hand2.offer_epoch,
        }
    );
    assert_eq!(host2.export_save().unwrap(), baseline);
    let mut skip_receiver = NormalLiveInputReceiver::new();
    skip_receiver
        .try_enqueue(skip_request.to_command_input(CommandId::new(710).unwrap()))
        .unwrap();
    let NormalInputOutcome::Commands(receipt) = skip_receiver.commit(&mut host2).unwrap() else {
        panic!("skip admitted");
    };
    assert_eq!(receipt.admitted, vec![CommandId::new(710).unwrap()]);
    let skipped = host2.apply_between_tick_commands().unwrap();
    assert_eq!(skipped.tick, baseline_tick);
    assert!(matches!(skipped.state, PlayState::Playing));
    assert_eq!(host2.view().gameplay_draws(), before_draws);
    assert_eq!(host2.view().rng_snapshots(), baseline_rng);
    assert_eq!(host2.view().tick(), baseline_tick);
    assert!(host2.view().offer_hand().is_none());
    assert_eq!(
        host2.view().normal_offer_runtime().unwrap().skip_remaining,
        1
    );
    assert_eq!(host2.view().normal_world().unwrap().pending_level_ups(), 0);
    assert_eq!(host2.view().normal_world().unwrap().level(), 2);
    // Old skip/pick intents and stale UI revision cannot apply after closure.
    let after_skip = host2.export_save().unwrap();
    assert!(matches!(
        validate_normal_offer_skip_intent(&presentation2, &skip_intent, &host2.view()).unwrap_err(),
        NormalOfferSelectionRejection::NotNormalOffer(NormalOfferNotPresentReason::Playing)
            | NormalOfferSelectionRejection::StaleUiRevision { .. }
    ));
    assert_eq!(host2.export_save().unwrap(), after_skip);

    // Invalid skip intents: zero revision, wrong epoch, wrong revision, authority
    // opening-pick / normal-offer input confusion.
    assert_eq!(
        NormalOfferSkipIntent::new(epoch2, 0).unwrap_err(),
        NormalOfferSelectionError::ZeroUiRevision
    );
    let wrong_skip_epoch = NormalOfferSkipIntent::new(
        NormalOfferEpoch::try_new(epoch2.get() + 1).unwrap(),
        revision2,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_skip_intent(&presentation2, &wrong_skip_epoch, &host2.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::StaleEpoch {
            expected: NormalOfferEpoch::try_new(epoch2.get() + 1).unwrap(),
            displayed: epoch2,
        })
    );
    let mut host3 = five_fallen_fire_host();
    let _ = drive_to_normal_offer(&mut host3);
    let presentation3 = presentation_for(&host3);
    let wrong_skip_revision = NormalOfferSkipIntent::new(
        presentation3.frame().epoch(),
        presentation3.frame().identity().ui_revision() + 1,
    )
    .unwrap();
    assert_eq!(
        validate_normal_offer_skip_intent(&presentation3, &wrong_skip_revision, &host3.view())
            .unwrap_err(),
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::UiRevisionMismatch {
            expected: presentation3.frame().identity().ui_revision() + 1,
            displayed: presentation3.frame().identity().ui_revision(),
        })
    );
    let baseline3 = host3.export_save().unwrap();
    let mut receiver3 = NormalLiveInputReceiver::new();
    receiver3
        .try_enqueue(NormalCommandInput::new(
            CommandId::new(720).unwrap(),
            None,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: OfferEpoch::try_new(presentation3.frame().epoch().get())
                    .unwrap(),
                index: supported_index(&host3),
                expected_card_key: hand3_key(&host3),
            },
        ))
        .unwrap();
    assert!(matches!(
        receiver3.commit(&mut host3).unwrap_err(),
        d2s_host::NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRequiresUiRevision
        }
    ));
    assert_eq!(host3.export_save().unwrap(), baseline3);
}

fn frame_ui_revision(frame: &api::PublishedFrame) -> u64 {
    match frame.body() {
        api::FrameBody::Keyframe(keyframe) => keyframe.ui.revision,
        api::FrameBody::Delta(delta) => delta.ui.as_ref().expect("delta UI").revision,
    }
}

fn hand3_key(host: &NormalController) -> OfferCardKey {
    host.view().normal_world().unwrap();
    let key_index = supported_index(host);
    host.view().offer_hand().unwrap().offered_card_keys[usize::from(key_index)]
}

#[test]
fn non_normal_states_are_explicit_and_sealed_binding_requires_real_frame_identity() {
    // World-less Normal movement slice has no bounded offer/world.
    let content = content();
    let movement = NormalController::new(
        NormalGameInit::fresh_start(SEED, sim_session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("movement-only host");
    match capture_normal_offer_authority(&movement.view()).unwrap() {
        NormalOfferAuthorityCapture::NotNormalOffer(reason) => {
            assert_eq!(reason, NormalOfferNotPresentReason::WorldlessNoNormalOffer)
        }
        _ => panic!("world-less Normal slice must not map a normal offer"),
    }

    // Active bounded world at Playing and Paused (no offer).
    let mut far = pinned_far_host();
    match capture_normal_offer_authority(&far.view()).unwrap() {
        NormalOfferAuthorityCapture::NotNormalOffer(reason) => {
            assert_eq!(reason, NormalOfferNotPresentReason::Playing)
        }
        _ => panic!("playing state has no offer"),
    }
    let paused = far.pause().expect("pause");
    assert!(matches!(paused.state, PlayState::Paused));
    match capture_normal_offer_authority(&far.view()).unwrap() {
        NormalOfferAuthorityCapture::NotNormalOffer(reason) => {
            assert_eq!(reason, NormalOfferNotPresentReason::Paused)
        }
        _ => panic!("paused state has no offer"),
    }
    let _ = far.resume().expect("resume");

    // Canonical opening first hand stays a separate preserved path, never a normal offer.
    let mut opening_host = canonical_opening_host();
    let report = step_once(&mut opening_host);
    assert_eq!(report.tick, sim_tick(1));
    assert!(matches!(
        opening_host.view().state(),
        PlayState::LevelUp(level)
            if level.offer == LevelUpOffer::OpeningFirstPick
    ));
    match capture_normal_offer_authority(&opening_host.view()).unwrap() {
        NormalOfferAuthorityCapture::NotNormalOffer(reason) => {
            assert_eq!(
                reason,
                NormalOfferNotPresentReason::OpeningFirstPickPreserved
            )
        }
        _ => panic!("opening first pick must not map as normal offer"),
    }
    let opening_step =
        publish_normal_presentation(&mut opening_host).expect("opening frame publishes");
    assert!(matches!(
        opening_step.opening_offer(),
        NormalOpeningOfferFacts::OpeningFirstPick(_)
    ));
    let opening_identity = NormalOfferIdentity::new(
        opening_step.frame().snapshot(),
        opening_step.frame().header().tick,
        frame_ui_revision(opening_step.frame()),
    )
    .unwrap();
    let opening_outcome =
        map_normal_offer_presentation(opening_identity, &opening_host.view()).expect("outcome");
    assert!(matches!(
        opening_outcome,
        NormalOfferPresentationOutcome::NotNormalOffer(
            NormalOfferNotPresentReason::OpeningFirstPickPreserved
        )
    ));

    // Real publisher-sealed frame identity verification (tick 1 HUD frame;
    // NormalOfferIdentity requires a post-tick nonzero tick).
    let _ = step_once(&mut far);
    let step = publish_normal_presentation(&mut far).expect("tick-1 HUD frame publishes");
    assert_eq!(step.frame().header().tick, api_tick(1));
    let real_frame = step.frame().clone();
    let frame_ui_revision = frame_ui_revision(&real_frame);
    let matching_identity = NormalOfferIdentity::new(
        real_frame.header().snapshot,
        real_frame.header().tick,
        frame_ui_revision,
    )
    .unwrap();
    let verified = verify_published_frame_identity(&real_frame, matching_identity)
        .expect("real frame identity matches exactly");
    assert_eq!(verified.snapshot(), real_frame.header().snapshot);
    assert_eq!(verified.tick(), real_frame.header().tick);
    assert_eq!(verified.ui_revision(), frame_ui_revision);
    assert_eq!(
        verify_published_frame_identity(
            &real_frame,
            NormalOfferIdentity::new(
                api::SnapshotId::new(
                    real_frame.header().snapshot.session,
                    real_frame.header().snapshot.generation,
                    real_frame.header().snapshot.seq + 1,
                ),
                real_frame.header().tick,
                frame_ui_revision,
            )
            .unwrap()
        )
        .unwrap_err(),
        NormalOfferPresentationError::PublishedFrameSnapshotMismatch {
            expected: api::SnapshotId::new(
                real_frame.header().snapshot.session,
                real_frame.header().snapshot.generation,
                real_frame.header().snapshot.seq + 1,
            ),
            found: real_frame.header().snapshot,
        }
    );
    assert_eq!(
        verify_published_frame_identity(
            &real_frame,
            NormalOfferIdentity::new(
                real_frame.header().snapshot,
                api_tick(real_frame.header().tick.get() + 1),
                frame_ui_revision,
            )
            .unwrap()
        )
        .unwrap_err(),
        NormalOfferPresentationError::PublishedFrameTickMismatch {
            expected: api_tick(real_frame.header().tick.get() + 1),
            found: real_frame.header().tick,
        }
    );
    assert_eq!(
        verify_published_frame_identity(
            &real_frame,
            NormalOfferIdentity::new(
                real_frame.header().snapshot,
                real_frame.header().tick,
                frame_ui_revision + 1,
            )
            .unwrap()
        )
        .unwrap_err(),
        NormalOfferPresentationError::PublishedFrameUiRevisionMismatch {
            expected: frame_ui_revision + 1,
            found: frame_ui_revision,
        }
    );

    // A prior real HUD frame cannot bind to the normal offer presentation at tick 103:
    // no matching published frame exists in the current protocol, and no frame is
    // fabricated. The typed mismatch is returned and authority stays unchanged.
    let mut offer_host = five_fallen_fire_host();
    let _initial = publish_normal_presentation(&mut offer_host).expect("initial frame");
    let _hand = drive_to_normal_offer(&mut offer_host);
    let prior_frame = offer_host
        .latest_frame()
        .expect("prior published frame retained");
    assert_eq!(prior_frame.header().tick, api_tick(0));
    let presentation = presentation_for(&offer_host);
    let frozen_save = offer_host.export_save().unwrap();
    let frozen_rng = offer_host.view().rng_snapshots();
    let bind_error = match bind_sealed_normal_offer(prior_frame, presentation.clone()) {
        Ok(_) => panic!("prior HUD frame must never bind as a normal offer frame"),
        Err(error) => error,
    };
    assert!(matches!(
        bind_error,
        NormalOfferPresentationError::PublishedFrameSnapshotMismatch { .. }
            | NormalOfferPresentationError::PublishedFrameTickMismatch { .. }
    ));
    assert_eq!(offer_host.export_save().unwrap(), frozen_save);
    assert_eq!(offer_host.view().rng_snapshots(), frozen_rng);
    assert_eq!(offer_host.view().tick(), sim_tick(103));
    // The mapping's own identity check against a real frame also rejects stale metadata.
    let verified_error = presentation
        .verify_published_frame_identity(&offer_host.latest_frame().unwrap())
        .unwrap_err();
    assert!(matches!(
        verified_error,
        NormalOfferPresentationError::PublishedFrameSnapshotMismatch { .. }
            | NormalOfferPresentationError::PublishedFrameTickMismatch { .. }
    ));

    // UI protocol prerequisite: even a matching real frame with an opening/empty/
    // HUD screen is never accepted as a normal offer frame.
    let opening_frame = opening_step.frame().clone();
    assert!(matches!(
        bind_sealed_normal_offer(opening_frame, presentation_for(&offer_host)),
        Err(NormalOfferPresentationError::PublishedFrameSnapshotMismatch { .. })
            | Err(NormalOfferPresentationError::PublishedFrameTickMismatch { .. })
    ));
    // Frame protocol v6 / UI schema v2 publishes the real checked
    // `UiScreen::NormalOffer` at the publisher's next sequence; the sealed frame
    // binds exactly to the same-publication mapping and matches the pre-computed
    // presentation identity (same sequence/tick/UI revision and immutable hand).
    let save_before_publish = offer_host.export_save().expect("save before publish");
    let rng_before_publish = offer_host.view().rng_snapshots();
    let tick_before_publish = offer_host.view().tick();
    let step = publish_normal_presentation(&mut offer_host)
        .expect("normal level-2 offer publishes sealed v6 frame");
    assert_eq!(step.tick(), api_tick(103));
    assert_eq!(step.snapshot().seq, 2);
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
    assert_eq!(sealed.ui_revision(), offer_host.view().ui_revision().get());
    assert_eq!(sealed.presentation(), &presentation);
    assert_eq!(step.normal_offer(), Some(&presentation));
    assert_eq!(sealed.offer(), presentation.frame());
    let ui = published_ui(step.frame()).expect("normal offer delta carries UI");
    assert_eq!(ui.revision, offer_host.view().ui_revision().get());
    let api::UiScreen::NormalOffer(embedded) = &ui.screen else {
        panic!("sealed frame UI must be UiScreen::NormalOffer");
    };
    assert_eq!(embedded.as_ref(), presentation.frame());
    // Publication never mutates authority, save bytes, RNG or tick.
    assert_eq!(offer_host.export_save().unwrap(), save_before_publish);
    assert_eq!(offer_host.view().rng_snapshots(), rng_before_publish);
    assert_eq!(offer_host.view().tick(), tick_before_publish);
    // A compatible cursor that accepted the prior HUD keyframe applies the
    // sealed NormalOffer delta and exposes the checked offer UI.
    let mut cold = api::FrameCursor::new();
    cold.apply(_initial.frame().clone())
        .expect("prior HUD keyframe applies");
    cold.apply(step.frame().clone())
        .expect("compatible cursor applies NormalOffer delta");
    assert_eq!(cold.ui(), Some(ui));
    assert_eq!(
        cold.ui()
            .unwrap()
            .normal_offer()
            .expect("checked UI")
            .expect("normal offer")
            .epoch()
            .get(),
        1
    );
}

fn published_ui(frame: &api::PublishedFrame) -> Option<&d2s_client_api::UiSnapshot> {
    match frame.body() {
        api::FrameBody::Keyframe(keyframe) => Some(&keyframe.ui),
        api::FrameBody::Delta(delta) => delta.ui.as_ref(),
    }
}
