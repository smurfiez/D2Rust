use std::num::NonZeroU8;

use d2s_client_api::normal_offer::*;
use d2s_client_api::{GenerationId, SessionId, SnapshotId, Tick};

const PERMUTATIONS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn identity_at(
    session: u64,
    generation: u32,
    seq: u64,
    tick: u64,
    revision: u64,
) -> NormalOfferIdentity {
    NormalOfferIdentity::new(
        SnapshotId::new(SessionId::new(session), GenerationId::new(generation), seq),
        Tick::new(tick),
        revision,
    )
    .unwrap()
}

fn identity() -> NormalOfferIdentity {
    identity_at(11, 2, 9, 30, 4)
}

fn localized(
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    rank: u16,
    value: impl Into<String>,
) -> NormalOfferLocalizedText {
    NormalOfferLocalizedText::new(
        key,
        role,
        rank,
        "en-US",
        format!("normal/{}/{rank}/{role:?}", key.canonical()),
        value,
    )
    .unwrap()
}

fn text_for(key: NormalOfferCardKey, rank: u16) -> NormalOfferCardText {
    NormalOfferCardText::new(
        key,
        rank,
        localized(
            key,
            NormalOfferTextRole::Title,
            rank,
            format!("Title {}", key.canonical()),
        ),
        localized(
            key,
            NormalOfferTextRole::Subtitle,
            rank,
            format!("Subtitle {rank}"),
        ),
        localized(
            key,
            NormalOfferTextRole::Brief,
            rank,
            "Brief retained independently",
        ),
        localized(
            key,
            NormalOfferTextRole::Description,
            rank,
            format!("Description for {}", key.canonical()),
        ),
        NormalOfferCardDetail::NotProvided,
    )
    .unwrap()
}

fn content(key: NormalOfferCardKey, rank: u16) -> NormalOfferCardContent {
    NormalOfferCardContent::SourceBacked(Box::new(text_for(key, rank)))
}

fn text_for_locale(key: NormalOfferCardKey, rank: u16, locale: &str) -> NormalOfferCardText {
    let text = |role| {
        NormalOfferLocalizedText::new(
            key,
            role,
            rank,
            locale,
            format!("normal/{locale}/{}/{rank}/{role:?}", key.canonical()),
            format!("{role:?} {}", key.canonical()),
        )
        .unwrap()
    };
    NormalOfferCardText::new(
        key,
        rank,
        text(NormalOfferTextRole::Title),
        text(NormalOfferTextRole::Subtitle),
        text(NormalOfferTextRole::Brief),
        text(NormalOfferTextRole::Description),
        NormalOfferCardDetail::NotProvided,
    )
    .unwrap()
}

fn content_for_locale(key: NormalOfferCardKey, rank: u16, locale: &str) -> NormalOfferCardContent {
    NormalOfferCardContent::SourceBacked(Box::new(text_for_locale(key, rank, locale)))
}

fn replace_ascii_occurrence(
    bytes: &mut [u8],
    needle: &[u8],
    replacement: &[u8],
    occurrence: usize,
) {
    assert_eq!(needle.len(), replacement.len());
    assert!(!needle.is_empty());
    let mut found = 0;
    for start in 0..=bytes.len() - needle.len() {
        if bytes[start..].starts_with(needle) {
            if found == occurrence {
                bytes[start..start + needle.len()].copy_from_slice(replacement);
                return;
            }
            found += 1;
        }
    }
    panic!("ASCII occurrence {occurrence} not found in canonical bytes");
}

fn blank_ascii_occurrence(bytes: &mut [u8], needle: &[u8], occurrence: usize) {
    let spaces = vec![b' '; needle.len()];
    replace_ascii_occurrence(bytes, needle, &spaces, occurrence);
}

fn expected_application(
    opener: NormalOfferOpenerSkill,
    key: NormalOfferCardKey,
) -> NormalOfferApplication {
    if key == opener.card_key() {
        match opener {
            NormalOfferOpenerSkill::FireBolt | NormalOfferOpenerSkill::IceBolt => {
                NormalOfferApplication::SupportedHeldSkillLevelTwo { skill: opener }
            }
            NormalOfferOpenerSkill::ChargedBolt => NormalOfferApplication::Unsupported(
                NormalOfferCardUnsupported::Catalog(
                    NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
                ),
            ),
        }
    } else {
        let effect = match key {
            NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor) => {
                NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented
            }
            NormalOfferCardKey::Skill(_) => {
                NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled
            }
            NormalOfferCardKey::Passive(passive) => {
                NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented { passive }
            }
        };
        NormalOfferApplication::Unsupported(NormalOfferCardUnsupported::Catalog(effect))
    }
}

fn card_at(
    index: usize,
    opener: NormalOfferOpenerSkill,
    key: NormalOfferCardKey,
) -> NormalOfferCard {
    card_with(
        index,
        opener,
        key,
        expected_application(opener, key),
        NormalOfferCardContent::Unsupported(NormalOfferContentUnsupported::SourceTextNotMapped),
    )
}

fn card_with(
    index: usize,
    opener: NormalOfferOpenerSkill,
    key: NormalOfferCardKey,
    application: NormalOfferApplication,
    supplied_content: NormalOfferCardContent,
) -> NormalOfferCard {
    let held = key == opener.card_key();
    let (current, target) = if held { (1, 2) } else { (0, 1) };
    let ranks = NormalOfferRankTransition::new(current, target, key.expected_max_rank()).unwrap();
    let support = match application {
        NormalOfferApplication::SupportedHeldSkillLevelTwo { .. } => {
            NormalOfferCardSupport::Selectable
        }
        NormalOfferApplication::Unsupported(reason) => NormalOfferCardSupport::Unsupported(reason),
    };
    let content = match supplied_content {
        NormalOfferCardContent::Unsupported(NormalOfferContentUnsupported::SourceTextNotMapped) => {
            content(key, target)
        }
        other => other,
    };
    NormalOfferCard::new(
        NormalOfferPosition::try_new(index as u8).unwrap(),
        key,
        ranks,
        application,
        support,
        NormalOfferCardVisual::new(
            key.visual_key(),
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        content,
    )
    .unwrap()
}

fn controls_with_skip(skip: u8) -> NormalOfferControls {
    NormalOfferControls::new(
        skip,
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Skill, 1, 6).unwrap(),
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Passive, 0, 6).unwrap(),
    )
    .unwrap()
}

fn controls() -> NormalOfferControls {
    controls_with_skip(2)
}

fn keys_for(opener: NormalOfferOpenerSkill) -> [NormalOfferCardKey; 3] {
    match opener {
        NormalOfferOpenerSkill::FireBolt => [
            NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
            NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
        ],
        NormalOfferOpenerSkill::IceBolt => [
            NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
            NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
        ],
        NormalOfferOpenerSkill::ChargedBolt => [
            NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
            NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
        ],
    }
}

fn frame_with(
    frame_identity: NormalOfferIdentity,
    epoch: u32,
    opened_tick: u64,
    opener: NormalOfferOpenerSkill,
    keys: [NormalOfferCardKey; 3],
) -> NormalOfferFrame {
    let cards = keys
        .into_iter()
        .enumerate()
        .map(|(index, key)| card_at(index, opener, key))
        .collect();
    NormalOfferFrame::new(
        frame_identity,
        NormalOfferEpoch::try_new(epoch).unwrap(),
        Tick::new(opened_tick),
        opener,
        cards,
        controls(),
    )
    .unwrap()
}

fn frame(opener: NormalOfferOpenerSkill, keys: [NormalOfferCardKey; 3]) -> NormalOfferFrame {
    frame_with(identity(), 7, 25, opener, keys)
}

#[test]
fn all_openers_and_order_permutations_preserve_issued_roll_order() {
    for opener in NormalOfferOpenerSkill::ALL {
        let base = keys_for(opener);
        for permutation in PERMUTATIONS {
            let expected = permutation.map(|index| base[index]);
            let frame = frame(opener, expected);
            assert_eq!(frame.creation(), NormalOfferCreationKind::NormalLevelUp);
            assert_eq!(frame.opener(), opener);
            for (index, card) in frame.offers().iter().enumerate() {
                assert_eq!(card.position().index(), index);
                assert_eq!(card.key(), expected[index]);
                assert_eq!(card.kind(), expected[index].kind());
                let NormalOfferCardContent::SourceBacked(text) = card.content() else {
                    panic!("source-backed fixture expected");
                };
                for role in [
                    text.title(),
                    text.subtitle(),
                    text.brief(),
                    text.description(),
                ] {
                    assert_eq!(role.card_key(), expected[index]);
                    assert_eq!(role.target_rank(), card.ranks().target());
                }
            }
        }
    }
}

#[test]
fn wrong_hand_counts_are_rejected_without_padding_or_truncation() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let cards: Vec<_> = keys_for(opener)
        .into_iter()
        .enumerate()
        .map(|(index, key)| card_at(index, opener, key))
        .collect();
    for count in 0..=2 {
        let error = NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(25),
            opener,
            cards[..count].to_vec(),
            controls(),
        )
        .unwrap_err();
        assert_eq!(error, NormalOfferError::InvalidHandCount { found: count });
    }
    let mut four = cards;
    four.push(four[0].clone());
    assert_eq!(
        NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(25),
            opener,
            four,
            controls(),
        )
        .unwrap_err(),
        NormalOfferError::InvalidHandCount { found: 4 }
    );
}

#[test]
fn duplicate_keys_positions_and_misindexed_positions_are_rejected() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    let armor = NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor);
    let vitality = NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality);
    let duplicate_keys = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        opener,
        vec![
            card_at(0, opener, fire),
            card_at(1, opener, armor),
            card_at(2, opener, fire),
        ],
        controls(),
    )
    .unwrap_err();
    assert_eq!(
        duplicate_keys,
        NormalOfferError::DuplicateCardKey {
            first: 0,
            second: 2,
            key: fire,
        }
    );

    let duplicate_positions = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        opener,
        vec![
            card_at(0, opener, fire),
            card_at(0, opener, armor),
            card_at(1, opener, vitality),
        ],
        controls(),
    )
    .unwrap_err();
    assert_eq!(
        duplicate_positions,
        NormalOfferError::DuplicatePosition {
            position: NormalOfferPosition::FIRST,
        }
    );

    let wrong_order = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        opener,
        vec![
            card_at(0, opener, fire),
            card_at(2, opener, armor),
            card_at(1, opener, vitality),
        ],
        controls(),
    )
    .unwrap_err();
    assert_eq!(
        wrong_order,
        NormalOfferError::PositionMismatch {
            slot: 1,
            found: NormalOfferPosition::THIRD,
        }
    );
}

#[test]
fn duplicate_and_non_monotonic_epochs_fail_at_ordered_frame_validation() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(opener);
    let seven = frame(opener, keys);
    assert_eq!(
        NormalOfferFrame::validate_epoch_order(&[seven.clone(), seven.clone()]),
        Err(NormalOfferError::DuplicateEpoch {
            epoch: NormalOfferEpoch::try_new(7).unwrap(),
        })
    );
    let eight = frame_with(identity(), 8, 26, opener, keys);
    assert_eq!(
        NormalOfferFrame::validate_epoch_order(&[eight, seven]),
        Err(NormalOfferError::NonIncreasingEpoch {
            previous: NormalOfferEpoch::try_new(8).unwrap(),
            found: NormalOfferEpoch::try_new(7).unwrap(),
        })
    );
    let other_session = frame_with(identity_at(12, 2, 10, 31, 5), 8, 26, opener, keys);
    assert!(matches!(
        NormalOfferFrame::validate_epoch_order(&[frame(opener, keys), other_session]),
        Err(NormalOfferError::EpochLifecycleMismatch { .. })
    ));
}

#[test]
fn invalid_identity_epoch_and_tick_facts_are_rejected() {
    assert_eq!(
        NormalOfferIdentity::new(
            SnapshotId::new(SessionId::new(11), GenerationId::new(2), 0),
            Tick::new(30),
            4,
        ),
        Err(NormalOfferError::ZeroIdentity { field: "snapshot" })
    );
    assert_eq!(
        NormalOfferIdentity::new(identity().snapshot(), Tick::new(0), 4),
        Err(NormalOfferError::ZeroIdentity { field: "tick" })
    );
    assert_eq!(
        NormalOfferIdentity::new(identity().snapshot(), Tick::new(30), 0),
        Err(NormalOfferError::ZeroIdentity {
            field: "ui_revision"
        })
    );
    assert_eq!(
        NormalOfferEpoch::try_new(0),
        Err(NormalOfferError::ZeroIdentity { field: "epoch" })
    );
    assert_eq!(
        NormalOfferEpoch::try_from_u64(u64::from(u32::MAX) + 1),
        Err(NormalOfferError::EpochOutOfBounds {
            found: u64::from(u32::MAX) + 1,
        })
    );
    let opener = NormalOfferOpenerSkill::FireBolt;
    assert_eq!(
        NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(0),
            opener,
            keys_for(opener)
                .into_iter()
                .enumerate()
                .map(|(index, key)| card_at(index, opener, key))
                .collect(),
            controls(),
        )
        .unwrap_err(),
        NormalOfferError::ZeroIdentity {
            field: "opened_tick"
        }
    );
    assert!(matches!(
        NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(31),
            opener,
            keys_for(opener)
                .into_iter()
                .enumerate()
                .map(|(index, key)| card_at(index, opener, key))
                .collect(),
            controls(),
        ),
        Err(NormalOfferError::OpenedAfterSnapshot {
            opened: 31,
            snapshot: 30,
        })
    ));
}

#[test]
fn canonical_zero_session_and_generation_roundtrip_without_integer_remapping() {
    let canonical = identity_at(0, 0, 9, 30, 4);
    assert_eq!(canonical.session().get(), 0);
    assert_eq!(canonical.generation().get(), 0);
    assert_eq!(canonical.snapshot().seq, 9);
    assert_eq!(canonical.tick().get(), 30);
    assert_eq!(canonical.ui_revision(), 4);

    let opener = NormalOfferOpenerSkill::FireBolt;
    let frame = frame_with(canonical, 7, 25, opener, keys_for(opener));
    assert_eq!(frame.identity().session().get(), 0);
    assert_eq!(frame.identity().generation().get(), 0);
    let decoded = NormalOfferFrame::decode_canonical(&frame.to_canonical_bytes()).unwrap();
    assert_eq!(decoded, frame);
    assert_eq!(decoded.identity().session().get(), 0);
    assert_eq!(decoded.identity().generation().get(), 0);

    // The fresh-generation exception does not weaken zero-snapshot validity.
    assert_eq!(
        NormalOfferIdentity::new(
            SnapshotId::new(SessionId::new(0), GenerationId::new(0), 0),
            Tick::new(30),
            4,
        ),
        Err(NormalOfferError::ZeroIdentity { field: "snapshot" })
    );
}

#[test]
fn rank_transitions_validate_general_and_card_specific_bounds() {
    assert!(NormalOfferRankTransition::new(1, 1, 8).is_err());
    assert!(NormalOfferRankTransition::new(2, 1, 8).is_err());
    assert!(NormalOfferRankTransition::new(0, 9, 8).is_err());
    assert!(NormalOfferRankTransition::new(0, 1, 0).is_err());

    let opener = NormalOfferOpenerSkill::FireBolt;
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    let misrank_content = content(fire, 2);
    let support_error = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        fire,
        NormalOfferRankTransition::new(0, 2, 8).unwrap(),
        NormalOfferApplication::SupportedHeldSkillLevelTwo { skill: opener },
        NormalOfferCardSupport::Selectable,
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        content(fire, 2),
    );
    assert!(matches!(
        support_error,
        Err(NormalOfferError::InvalidOfferedRank { key, .. }) if key == fire
    ));
    assert!(matches!(
        NormalOfferCard::new(
            NormalOfferPosition::SECOND,
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
            NormalOfferRankTransition::new(0, 1, 8).unwrap(),
            expected_application(
                NormalOfferOpenerSkill::ChargedBolt,
                NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
            ),
            NormalOfferCardSupport::Unsupported(NormalOfferCardUnsupported::Catalog(
                NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented {
                    passive: NormalOfferPassiveKey::Vitality,
                },
            )),
            NormalOfferCardVisual::new(
                NormalOfferVisualKey::SmallCharm,
                NormalOfferFrameStyle::Base,
                NormalOfferRarity::Magic,
            ),
            misrank_content,
        ),
        Err(NormalOfferError::InvalidMaxRank {
            key: NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
            found: 8,
            expected: 5,
        })
    ));
}

#[test]
fn support_and_application_disagreement_is_not_silently_repaired() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    let error = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        fire,
        NormalOfferRankTransition::new(1, 2, 8).unwrap(),
        NormalOfferApplication::SupportedHeldSkillLevelTwo { skill: opener },
        NormalOfferCardSupport::Unsupported(NormalOfferCardUnsupported::Catalog(
            NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
        )),
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Dim,
            NormalOfferRarity::Rare,
        ),
        content(fire, 2),
    )
    .unwrap_err();
    assert_eq!(
        error,
        NormalOfferError::SupportApplicationMismatch { key: fire }
    );
}

#[test]
fn slot_bounds_and_visual_mapping_are_checked() {
    for kind in [NormalOfferCardKind::Skill, NormalOfferCardKind::Passive] {
        assert!(matches!(
            NormalOfferSlotOccupancy::new(kind, 0, 7),
            Err(NormalOfferError::SlotCapacity { capacity: 7, .. })
        ));
        assert!(matches!(
            NormalOfferSlotOccupancy::new(kind, 7, 6),
            Err(NormalOfferError::SlotHeldExceedsCapacity {
                held: 7,
                capacity: 6,
                ..
            })
        ));
        assert!(NormalOfferSlotOccupancy::new(kind, 6, 6).is_ok());
    }

    let opener = NormalOfferOpenerSkill::ChargedBolt;
    let armor = NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor);
    let application = expected_application(opener, armor);
    let error = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        armor,
        NormalOfferRankTransition::new(0, 1, 8).unwrap(),
        application,
        NormalOfferCardSupport::Unsupported(NormalOfferCardUnsupported::Catalog(
            NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
        )),
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        content(armor, 1),
    )
    .unwrap_err();
    assert_eq!(
        error,
        NormalOfferError::VisualKeyMismatch {
            key: armor,
            found: NormalOfferVisualKey::FireBolt,
            expected: NormalOfferVisualKey::FrozenArmor,
        }
    );
}

#[test]
fn canonical_visual_associations_are_exact_and_old_item_swap_is_rejected() {
    use NormalOfferCardKey as Card;
    use NormalOfferPassiveKey as Passive;
    use NormalOfferSkillKey as Skill;
    use NormalOfferVisualKey as Visual;

    // Independent fixture matching the source-backed optional asset descriptors,
    // rather than deriving its expectation through visual_key() itself.
    let expected = [
        (Card::Skill(Skill::FireBolt), Visual::FireBolt),
        (Card::Skill(Skill::IceBolt), Visual::IceBolt),
        (Card::Skill(Skill::ChargedBolt), Visual::ChargedBolt),
        (Card::Skill(Skill::FrozenArmor), Visual::FrozenArmor),
        (Card::Passive(Passive::Vitality), Visual::SmallCharm),
        (Card::Passive(Passive::FasterCastRate), Visual::Amulet),
        (Card::Passive(Passive::FasterRunWalk), Visual::Boots),
        (Card::Passive(Passive::ReplenishLife), Visual::Ring),
        (Card::Passive(Passive::Telekinesis), Visual::Telekinesis),
        (Card::Passive(Passive::Warmth), Visual::Warmth),
    ];
    for (key, visual) in expected {
        assert_eq!(key.visual_key(), visual);
    }

    let opener = NormalOfferOpenerSkill::ChargedBolt;
    for (key, correct, formerly_wrong) in [
        (
            Card::Passive(Passive::FasterCastRate),
            Visual::Amulet,
            Visual::Ring,
        ),
        (
            Card::Passive(Passive::ReplenishLife),
            Visual::Ring,
            Visual::Amulet,
        ),
    ] {
        let application = expected_application(opener, key);
        let NormalOfferApplication::Unsupported(reason) = application else {
            panic!("non-held passive must be explicitly unsupported");
        };
        let error = NormalOfferCard::new(
            NormalOfferPosition::FIRST,
            key,
            NormalOfferRankTransition::new(0, 1, 5).unwrap(),
            application,
            NormalOfferCardSupport::Unsupported(reason),
            NormalOfferCardVisual::new(
                formerly_wrong,
                NormalOfferFrameStyle::Base,
                NormalOfferRarity::Magic,
            ),
            content(key, 1),
        )
        .unwrap_err();
        assert_eq!(
            error,
            NormalOfferError::VisualKeyMismatch {
                key,
                found: formerly_wrong,
                expected: correct,
            }
        );
    }
}

#[test]
fn all_ten_keys_remain_present_with_exact_unsupported_content_and_visuals() {
    let opener = NormalOfferOpenerSkill::ChargedBolt;
    for key in NormalOfferCardKey::ALL {
        let companions: Vec<_> = NormalOfferCardKey::ALL
            .into_iter()
            .filter(|candidate| *candidate != key)
            .take(2)
            .collect();
        let keys = [key, companions[0], companions[1]];
        let frame = frame(opener, keys);
        for (index, offered) in frame.offers().iter().enumerate() {
            assert!(!offered.selectable());
            assert!(matches!(
                offered.support(),
                NormalOfferCardSupport::Unsupported(_)
            ));
            assert_eq!(offered.visual().key(), offered.key().visual_key());
            assert_eq!(offered.key(), keys[index]);
            let NormalOfferCardContent::SourceBacked(text) = offered.content() else {
                panic!("full card content should survive unsupported application");
            };
            assert_eq!(text.title().card_key(), offered.key());
            assert!(
                text.description()
                    .text()
                    .contains(offered.key().canonical())
            );
        }
    }
}

#[test]
fn charged_catalog_refusal_precedes_held_rank_and_fire_ice_keep_rank_refusal() {
    fn held_card(
        opener: NormalOfferOpenerSkill,
        current_rank: u16,
        application: NormalOfferApplication,
    ) -> NormalOfferCard {
        let key = opener.card_key();
        let NormalOfferApplication::Unsupported(reason) = application else {
            panic!("regression helper expects an unsupported application");
        };
        NormalOfferCard::new(
            NormalOfferPosition::FIRST,
            key,
            NormalOfferRankTransition::new(current_rank, 2, 8).unwrap(),
            application,
            NormalOfferCardSupport::Unsupported(reason),
            NormalOfferCardVisual::new(
                key.visual_key(),
                NormalOfferFrameStyle::Base,
                NormalOfferRarity::Magic,
            ),
            content(key, 2),
        )
        .unwrap()
    }

    let charged = NormalOfferOpenerSkill::ChargedBolt;
    let catalog = NormalOfferApplication::Unsupported(NormalOfferCardUnsupported::Catalog(
        NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
    ));
    for current_rank in [0, 1] {
        let frame = NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(25),
            charged,
            vec![
                held_card(charged, current_rank, catalog),
                card_at(
                    1,
                    charged,
                    NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
                ),
                card_at(
                    2,
                    charged,
                    NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
                ),
            ],
            controls(),
        )
        .unwrap();
        assert!(!frame.offers()[0].selectable());
        assert_eq!(frame.offers()[0].application(), catalog);
        assert_eq!(
            NormalOfferFrame::decode_canonical(&frame.to_canonical_bytes()).unwrap(),
            frame
        );
    }

    let wrong_held_rank_reason =
        NormalOfferApplication::Unsupported(NormalOfferCardUnsupported::HeldSkillNotAtLevelOne {
            skill: charged,
            rank: 0,
        });
    let error = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        charged,
        vec![
            held_card(charged, 0, wrong_held_rank_reason),
            card_at(
                1,
                charged,
                NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
            ),
            card_at(
                2,
                charged,
                NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
            ),
        ],
        controls(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NormalOfferError::ApplicationNotCoherent {
            key: NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
            ..
        }
    ));

    for opener in [
        NormalOfferOpenerSkill::FireBolt,
        NormalOfferOpenerSkill::IceBolt,
    ] {
        let application = NormalOfferApplication::Unsupported(
            NormalOfferCardUnsupported::HeldSkillNotAtLevelOne {
                skill: opener,
                rank: 0,
            },
        );
        let frame = NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(25),
            opener,
            vec![
                held_card(opener, 0, application),
                card_at(
                    1,
                    opener,
                    NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
                ),
                card_at(
                    2,
                    opener,
                    NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
                ),
            ],
            controls(),
        )
        .unwrap();
        assert!(!frame.offers()[0].selectable());
        assert_eq!(frame.offers()[0].application(), application);
        assert_eq!(
            NormalOfferFrame::decode_canonical(&frame.to_canonical_bytes()).unwrap(),
            frame
        );
    }
}

#[test]
fn fire_and_ice_rank_up_is_only_a_protocol_possibility() {
    for opener in [
        NormalOfferOpenerSkill::FireBolt,
        NormalOfferOpenerSkill::IceBolt,
    ] {
        let frame = frame(opener, keys_for(opener));
        let held = &frame.offers()[0];
        assert!(held.selectable());
        assert_eq!(held.ranks().current(), 1);
        assert_eq!(held.ranks().target(), 2);
        assert_eq!(
            held.application(),
            NormalOfferApplication::SupportedHeldSkillLevelTwo { skill: opener }
        );
        let intent = frame.selection_intent_at(0, opener.card_key()).unwrap();
        frame.validate_selection_intent(&intent).unwrap();
        assert_eq!(intent.epoch(), frame.epoch());
        assert_eq!(
            intent.expected_ui_revision(),
            frame.identity().ui_revision()
        );
        // This validates only portable presentation facts, not authority or UI integration.
    }
}

#[test]
fn selection_intents_reject_stale_reordered_unknown_and_unsupported_facts() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let frame = frame(opener, keys_for(opener));
    let fire = opener.card_key();
    let armor = NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor);
    let valid = frame.selection_intent_at(0, fire).unwrap();

    let wrong_key = NormalOfferSelectionIntent::new(
        frame.epoch(),
        NormalOfferPosition::FIRST,
        armor,
        frame.identity().ui_revision(),
    )
    .unwrap();
    assert!(matches!(
        frame.validate_selection_intent(&wrong_key),
        Err(NormalOfferSelectionError::CardKeyMismatch {
            position: NormalOfferPosition::FIRST,
            ..
        })
    ));
    let reordered = NormalOfferSelectionIntent::new(
        frame.epoch(),
        NormalOfferPosition::SECOND,
        fire,
        frame.identity().ui_revision(),
    )
    .unwrap();
    assert!(matches!(
        frame.validate_selection_intent(&reordered),
        Err(NormalOfferSelectionError::CardKeyMismatch {
            position: NormalOfferPosition::SECOND,
            ..
        })
    ));
    let stale = NormalOfferSelectionIntent::new(
        NormalOfferEpoch::try_new(8).unwrap(),
        NormalOfferPosition::FIRST,
        fire,
        frame.identity().ui_revision(),
    )
    .unwrap();
    assert!(matches!(
        frame.validate_selection_intent(&stale),
        Err(NormalOfferSelectionError::StaleEpoch { .. })
    ));
    let stale_revision = NormalOfferSelectionIntent::new(
        frame.epoch(),
        NormalOfferPosition::FIRST,
        fire,
        frame.identity().ui_revision() - 1,
    )
    .unwrap();
    assert!(matches!(
        frame.validate_selection_intent(&stale_revision),
        Err(NormalOfferSelectionError::UiRevisionMismatch { .. })
    ));
    assert_eq!(
        frame.selection_intent_at(1, armor),
        Err(NormalOfferSelectionError::CardNotSelectable {
            position: NormalOfferPosition::SECOND,
            key: armor,
        })
    );
    assert_eq!(
        frame.selection_intent_at(3, fire),
        Err(NormalOfferSelectionError::IndexOutOfBounds { found: 3 })
    );
    assert_eq!(
        NormalOfferSelectionIntent::new(frame.epoch(), NormalOfferPosition::FIRST, fire, 0,),
        Err(NormalOfferSelectionError::ZeroUiRevision)
    );
    frame.validate_selection_intent(&valid).unwrap();

    let decoded =
        NormalOfferSelectionIntent::decode_canonical(&valid.to_canonical_bytes()).unwrap();
    assert_eq!(decoded, valid);
    frame.validate_selection_intent(&decoded).unwrap();
}

#[test]
fn skip_is_bounded_and_does_not_imply_reroll_or_banish() {
    let two = controls_with_skip(2);
    assert_eq!(two.skip_remaining(), 2);
    assert_eq!(
        two.skip_availability(),
        NormalOfferSkipAvailability::Available {
            remaining: NonZeroU8::new(2).unwrap(),
        }
    );
    assert_eq!(two.reroll(), RerollUnavailable::CommandUnsupported);
    assert_eq!(two.banish(), BanishUnavailable::CommandUnsupported);
    let zero = controls_with_skip(0);
    assert_eq!(
        zero.skip_availability(),
        NormalOfferSkipAvailability::Exhausted
    );
    assert_eq!(
        NormalOfferControls::new(
            3,
            NormalOfferSlotOccupancy::new(NormalOfferCardKind::Skill, 1, 6).unwrap(),
            NormalOfferSlotOccupancy::new(NormalOfferCardKind::Passive, 0, 6).unwrap(),
        ),
        Err(NormalOfferError::SkipOutOfBounds { found: 3, max: 2 })
    );
}

#[test]
fn localized_roles_reject_blanks_and_mismatches_but_retain_long_unicode_copy() {
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    assert!(
        NormalOfferLocalizedText::new(fire, NormalOfferTextRole::Title, 2, "en-US", "title", "",)
            .is_err()
    );
    assert!(
        NormalOfferLocalizedText::new(
            fire,
            NormalOfferTextRole::Title,
            2,
            "not a locale",
            "title",
            "Fire Bolt",
        )
        .is_err()
    );
    assert!(
        NormalOfferLocalizedText::new(
            fire,
            NormalOfferTextRole::Title,
            2,
            "en-US",
            "title",
            "x".repeat(NORMAL_OFFER_TEXT_MAX_BYTES + 1),
        )
        .is_err()
    );
    let wrong_role = localized(fire, NormalOfferTextRole::Brief, 2, "wrong role");
    assert!(
        NormalOfferCardText::new(
            fire,
            2,
            wrong_role,
            localized(fire, NormalOfferTextRole::Subtitle, 2, "subtitle"),
            localized(fire, NormalOfferTextRole::Brief, 2, "brief"),
            localized(fire, NormalOfferTextRole::Description, 2, "description"),
            NormalOfferCardDetail::NotProvided,
        )
        .is_err()
    );

    let opener = NormalOfferOpenerSkill::FireBolt;
    let long_copy = "🔥完整说明🔥".repeat(8_000);
    let long_text = NormalOfferCardText::new(
        fire,
        2,
        localized(fire, NormalOfferTextRole::Title, 2, "Fire Bolt"),
        localized(fire, NormalOfferTextRole::Subtitle, 2, "Rank 2"),
        localized(fire, NormalOfferTextRole::Brief, 2, "Brief"),
        localized(fire, NormalOfferTextRole::Description, 2, long_copy.clone()),
        NormalOfferCardDetail::Provided(localized(
            fire,
            NormalOfferTextRole::Detail,
            2,
            "Optional source detail",
        )),
    )
    .unwrap();
    let long_card = card_with(
        0,
        opener,
        fire,
        expected_application(opener, fire),
        NormalOfferCardContent::SourceBacked(Box::new(long_text)),
    );
    let frame = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        opener,
        vec![
            long_card,
            card_at(
                1,
                opener,
                NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
            ),
            card_at(
                2,
                opener,
                NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
            ),
        ],
        controls(),
    )
    .unwrap();
    let decoded = NormalOfferFrame::decode_canonical(&frame.to_canonical_bytes()).unwrap();
    assert_eq!(decoded, frame);
    let NormalOfferCardContent::SourceBacked(decoded_text) = decoded.offers()[0].content() else {
        panic!("source-backed long copy expected");
    };
    assert_eq!(decoded_text.description().text(), long_copy);
    assert_eq!(decoded_text.brief().text(), "Brief");
    assert!(decoded_text.description().text().len() > 64 * 1024);
}

#[test]
fn locale_is_per_card_and_exactly_matches_optional_detail() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(opener);
    let locales = ["en-US", "fr-FR", "en-GB"];
    let cards: Vec<_> = keys
        .into_iter()
        .zip(locales)
        .enumerate()
        .map(|(index, (key, locale))| {
            let application = expected_application(opener, key);
            let rank = if key == opener.card_key() { 2 } else { 1 };
            card_with(
                index,
                opener,
                key,
                application,
                content_for_locale(key, rank, locale),
            )
        })
        .collect();
    let frame = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        opener,
        cards,
        controls(),
    )
    .unwrap();
    let decoded = NormalOfferFrame::decode_canonical(&frame.to_canonical_bytes()).unwrap();
    assert_eq!(decoded, frame);
    for (card, expected_locale) in decoded.offers().iter().zip(locales) {
        let NormalOfferCardContent::SourceBacked(text) = card.content() else {
            panic!("source-backed localized card expected");
        };
        for role in [
            text.title(),
            text.subtitle(),
            text.brief(),
            text.description(),
        ] {
            assert_eq!(role.locale(), expected_locale);
        }
        assert!(matches!(text.detail(), NormalOfferCardDetail::NotProvided));
    }

    let fire = opener.card_key();
    let error = NormalOfferCardText::new(
        fire,
        2,
        localized(fire, NormalOfferTextRole::Title, 2, "Fire Bolt"),
        localized(fire, NormalOfferTextRole::Subtitle, 2, "Level 1 to 2"),
        localized(fire, NormalOfferTextRole::Brief, 2, "Level 2"),
        localized(
            fire,
            NormalOfferTextRole::Description,
            2,
            "Exact description",
        ),
        NormalOfferCardDetail::Provided(
            NormalOfferLocalizedText::new(
                fire,
                NormalOfferTextRole::Detail,
                2,
                "en-us",
                "detail.key",
                "Detail with deliberately different locale case",
            )
            .unwrap(),
        ),
    )
    .unwrap_err();
    assert_eq!(
        error,
        NormalOfferError::LocaleMismatch {
            key: fire,
            expected: "en-US".to_owned(),
            found: "en-us".to_owned(),
        }
    );

    // Typed absence has no locale and never invents a frame-wide language.
    NormalOfferCardText::new(
        fire,
        2,
        localized(fire, NormalOfferTextRole::Title, 2, "Fire Bolt"),
        localized(fire, NormalOfferTextRole::Subtitle, 2, "Level 1 to 2"),
        localized(fire, NormalOfferTextRole::Brief, 2, "Level 2"),
        localized(
            fire,
            NormalOfferTextRole::Description,
            2,
            "Exact description",
        ),
        NormalOfferCardDetail::Unsupported(
            NormalOfferDetailUnsupported::FutureEffectNotRepresentable,
        ),
    )
    .unwrap();
}

#[test]
fn localized_whitespace_is_rejected_but_valid_text_is_verbatim() {
    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    for (locale, source_key, text, field) in [
        (" ", "source.key", "Fire Bolt", "locale"),
        ("en-US", " \t\n", "Fire Bolt", "source_key"),
        ("en-US", "source.key", "\u{2003}", "text"),
    ] {
        assert_eq!(
            NormalOfferLocalizedText::new(
                fire,
                NormalOfferTextRole::Title,
                2,
                locale,
                source_key,
                text,
            ),
            Err(NormalOfferError::WhitespaceOnlyText { field })
        );
    }
    assert_eq!(
        NormalOfferLocalizedText::new(
            fire,
            NormalOfferTextRole::Title,
            2,
            "en_US",
            "source.key",
            "Fire Bolt",
        ),
        Err(NormalOfferError::InvalidText { field: "locale" })
    );

    let valid = NormalOfferLocalizedText::new(
        fire,
        NormalOfferTextRole::Title,
        2,
        "en-US",
        " source.key ",
        " Fire Bolt ",
    )
    .unwrap();
    assert_eq!(valid.locale(), "en-US");
    assert_eq!(valid.source_key(), " source.key ");
    assert_eq!(valid.text(), " Fire Bolt ");
}

#[test]
fn codec_rejects_mixed_locale_including_detail() {
    fn detailed_frame() -> NormalOfferFrame {
        let opener = NormalOfferOpenerSkill::FireBolt;
        let fire = opener.card_key();
        let text = NormalOfferCardText::new(
            fire,
            2,
            localized(fire, NormalOfferTextRole::Title, 2, "Fire Bolt"),
            localized(fire, NormalOfferTextRole::Subtitle, 2, "Level 1 to 2"),
            localized(fire, NormalOfferTextRole::Brief, 2, "Level 2"),
            localized(fire, NormalOfferTextRole::Description, 2, "Description"),
            NormalOfferCardDetail::Provided(localized(
                fire,
                NormalOfferTextRole::Detail,
                2,
                "Optional detail",
            )),
        )
        .unwrap();
        NormalOfferFrame::new(
            identity(),
            NormalOfferEpoch::try_new(7).unwrap(),
            Tick::new(25),
            opener,
            vec![
                card_with(
                    0,
                    opener,
                    fire,
                    expected_application(opener, fire),
                    NormalOfferCardContent::SourceBacked(Box::new(text)),
                ),
                card_at(
                    1,
                    opener,
                    NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
                ),
                card_at(
                    2,
                    opener,
                    NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
                ),
            ],
            controls(),
        )
        .unwrap()
    }

    let fire = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    for (occurrence, expected_locale, found_locale) in
        [(0, "fr-FR", "en-US"), (4, "en-US", "fr-FR")]
    {
        let mut bytes = detailed_frame().to_canonical_bytes();
        replace_ascii_occurrence(&mut bytes, b"en-US", b"fr-FR", occurrence);
        assert_eq!(
            NormalOfferFrame::decode_canonical(&bytes),
            Err(NormalOfferCodecError::Invalid(
                NormalOfferError::LocaleMismatch {
                    key: fire,
                    expected: expected_locale.to_owned(),
                    found: found_locale.to_owned(),
                }
            ))
        );
    }
}

#[test]
fn codec_rejects_whitespace_text_and_source_key() {
    let frame = frame(
        NormalOfferOpenerSkill::FireBolt,
        keys_for(NormalOfferOpenerSkill::FireBolt),
    );

    let mut text = frame.to_canonical_bytes();
    blank_ascii_occurrence(&mut text, b"Title skill:fireBolt", 0);
    assert_eq!(
        NormalOfferFrame::decode_canonical(&text),
        Err(NormalOfferCodecError::Invalid(
            NormalOfferError::WhitespaceOnlyText { field: "text" }
        ))
    );

    let mut source_key = frame.to_canonical_bytes();
    blank_ascii_occurrence(&mut source_key, b"normal/skill:fireBolt/2/Title", 0);
    assert_eq!(
        NormalOfferFrame::decode_canonical(&source_key),
        Err(NormalOfferCodecError::Invalid(
            NormalOfferError::WhitespaceOnlyText {
                field: "source_key"
            }
        ))
    );
}

#[test]
fn unsupported_generated_content_remains_explicit_through_roundtrip() {
    let opener = NormalOfferOpenerSkill::ChargedBolt;
    let charged = NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt);
    let unsupported = card_with(
        0,
        opener,
        charged,
        expected_application(opener, charged),
        NormalOfferCardContent::Unsupported(
            NormalOfferContentUnsupported::BulkGeneratedTextNotAccepted,
        ),
    );
    let frame = NormalOfferFrame::new(
        identity(),
        NormalOfferEpoch::try_new(7).unwrap(),
        Tick::new(25),
        opener,
        vec![
            unsupported,
            card_at(
                1,
                opener,
                NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
            ),
            card_at(
                2,
                opener,
                NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
            ),
        ],
        controls(),
    )
    .unwrap();
    assert!(matches!(
        frame.offers()[0].content(),
        NormalOfferCardContent::Unsupported(
            NormalOfferContentUnsupported::BulkGeneratedTextNotAccepted
        )
    ));
    let decoded = NormalOfferFrame::decode_canonical(&frame.to_canonical_bytes()).unwrap();
    assert_eq!(decoded, frame);
    assert_eq!(
        decoded.offers()[0].visual().key(),
        NormalOfferVisualKey::ChargedBolt
    );
}

#[test]
fn frame_codec_roundtrips_and_rejects_schema_reserved_counts_and_unknown_tags() {
    let frame = frame(
        NormalOfferOpenerSkill::FireBolt,
        keys_for(NormalOfferOpenerSkill::FireBolt),
    );
    let encoded = frame.to_canonical_bytes();
    assert_eq!(NormalOfferFrame::decode_canonical(&encoded).unwrap(), frame);

    let mut schema = encoded.clone();
    schema[0] = NORMAL_OFFER_SCHEMA_VERSION as u8 + 1;
    assert!(matches!(
        NormalOfferFrame::decode_canonical(&schema),
        Err(NormalOfferCodecError::Invalid(NormalOfferError::Schema {
            found: 2,
            expected: 1,
        }))
    ));
    let mut reserved = encoded.clone();
    reserved[2] = 1;
    assert_eq!(
        NormalOfferFrame::decode_canonical(&reserved),
        Err(NormalOfferCodecError::NonzeroReserved {
            offset: 2,
            found: 1
        })
    );
    let mut creation = encoded.clone();
    creation[43] = 1;
    assert!(matches!(
        NormalOfferFrame::decode_canonical(&creation),
        Err(NormalOfferCodecError::UnknownTag {
            field: "creation",
            found: 1,
        })
    ));
    let mut count = encoded.clone();
    count[60] = 2;
    assert_eq!(
        NormalOfferFrame::decode_canonical(&count),
        Err(NormalOfferCodecError::Invalid(
            NormalOfferError::InvalidHandCount { found: 2 }
        ))
    );
    let mut kind = encoded.clone();
    kind[62] = 9;
    assert!(matches!(
        NormalOfferFrame::decode_canonical(&kind),
        Err(NormalOfferCodecError::UnknownTag {
            field: "card.kind",
            found: 9,
        })
    ));
    let mut key = encoded.clone();
    key[63] = 10;
    assert!(matches!(
        NormalOfferFrame::decode_canonical(&key),
        Err(NormalOfferCodecError::UnknownTag {
            field: "card.key",
            found: 10,
        })
    ));
    let mut reroll = encoded.clone();
    reroll[58] = 1;
    assert!(matches!(
        NormalOfferFrame::decode_canonical(&reroll),
        Err(NormalOfferCodecError::UnknownTag {
            field: "controls.reroll",
            found: 1,
        })
    ));

    // An unknown appended field is indistinguishable from arbitrary extension
    // bytes in this closed schema and is refused, never ignored.
    let mut unknown_field = encoded.clone();
    unknown_field.extend_from_slice(&[0x7f, 0, 0, 0]);
    assert_eq!(
        NormalOfferFrame::decode_canonical(&unknown_field),
        Err(NormalOfferCodecError::TrailingBytes { remaining: 4 })
    );
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert_eq!(
        NormalOfferFrame::decode_canonical(&trailing),
        Err(NormalOfferCodecError::TrailingBytes { remaining: 1 })
    );
    for length in 0..encoded.len() {
        assert!(NormalOfferFrame::decode_canonical(&encoded[..length]).is_err());
    }
}

#[test]
fn codec_rejects_invalid_utf8_and_intent_unknown_or_trailing_data() {
    let frame = frame(
        NormalOfferOpenerSkill::FireBolt,
        keys_for(NormalOfferOpenerSkill::FireBolt),
    );
    let mut encoded = frame.to_canonical_bytes();
    let marker = b"Description for skill:fireBolt";
    let offset = encoded
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("owned source description in canonical bytes");
    encoded[offset] = 0xff;
    assert_eq!(
        NormalOfferFrame::decode_canonical(&encoded),
        Err(NormalOfferCodecError::InvalidUtf8 { field: "text" })
    );

    let intent = frame
        .selection_intent_at(0, NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt))
        .unwrap();
    let mut unknown = intent.to_canonical_bytes();
    unknown[8] = 99;
    assert!(matches!(
        NormalOfferSelectionIntent::decode_canonical(&unknown),
        Err(NormalOfferCodecError::UnknownTag {
            field: "card.key",
            found: 99,
        })
    ));
    let mut trailing = intent.to_canonical_bytes();
    trailing.extend_from_slice(&[1, 2]);
    assert_eq!(
        NormalOfferSelectionIntent::decode_canonical(&trailing),
        Err(NormalOfferCodecError::TrailingBytes { remaining: 2 })
    );
}

#[test]
fn frame_style_and_rarity_are_not_rank_or_rng_weight() {
    let opener = NormalOfferOpenerSkill::FireBolt;
    let fire = opener.card_key();
    let application = expected_application(opener, fire);
    for (style, rarity) in [
        (NormalOfferFrameStyle::Base, NormalOfferRarity::Rare),
        (NormalOfferFrameStyle::Dim, NormalOfferRarity::Magic),
    ] {
        let card = NormalOfferCard::new(
            NormalOfferPosition::FIRST,
            fire,
            NormalOfferRankTransition::new(1, 2, 8).unwrap(),
            application,
            NormalOfferCardSupport::Selectable,
            NormalOfferCardVisual::new(NormalOfferVisualKey::FireBolt, style, rarity),
            content(fire, 2),
        )
        .unwrap();
        assert_eq!(card.visual().frame(), style);
        assert_eq!(card.visual().rarity(), rarity);
        assert_eq!(
            card.ranks(),
            NormalOfferRankTransition::new(1, 2, 8).unwrap()
        );
        assert!(card.selectable());
    }
}
