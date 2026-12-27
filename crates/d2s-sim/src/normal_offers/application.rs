//! Typed application status for each offered card: one supported held-skill rank upgrade and
//! explicit unsupported status for every other card.

use crate::normal_upgrades::{
    CardApplication, CardChange, UnsupportedCardEffect, held_upgrade_key, is_held_upgrade,
    level_two_pool,
};
use crate::opening::OpeningSkill;
use crate::skill_casts::{SkillKind, SkillRank};

use super::error::NormalOfferError;
use super::identity::OfferCardKey;

/// Canonical opening skill kind for the held opener.
pub const fn opening_skill_kind(opener: OpeningSkill) -> SkillKind {
    match opener {
        OpeningSkill::FireBolt => SkillKind::FireBolt,
        OpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
        OpeningSkill::IceBolt => SkillKind::IceBolt,
    }
}

/// Why a hand card is not applied by this bounded authority increment.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OfferCardUnsupported {
    /// The published catalog explicitly marks this card's effect unsupported (new skill
    /// acquisition/multi-known order, Frozen Armor, passives, Charged Bolt's seventh-root
    /// recharge).
    Catalog(UnsupportedCardEffect),
    /// The held upgrade card only applies while the held skill is known at bounded rank 1.
    HeldSkillNotAtLevelOne { skill: OpeningSkill, rank: u8 },
}

/// Typed application status of one offered card against the current authoritative skill state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OfferCardApplication {
    /// The single supported effect: upgrade the matching held Fire/Ice opening bolt from level 1
    /// to level 2. Exact numeric values come from the published catalog/projectile effect.
    SupportedHeldSkillLevelTwo {
        opener: OpeningSkill,
        skill: SkillKind,
        from_rank: SkillRank,
        to_rank: SkillRank,
    },
    /// Explicitly unsupported card application; never a silent no-op or auto-pick.
    Unsupported(OfferCardUnsupported),
}

/// Resolve the typed application status of `card_key` within the held opener's complete pool.
/// `held_rank` is the authoritative `rank_of_skill` of the opener's skill, or `None` when
/// unknown. Every non-held card keeps its catalog unsupported reason; only the held Fire/Ice
/// level-2 upgrade at held rank 1 is supported.
pub fn card_application(
    opener: OpeningSkill,
    card_key: OfferCardKey,
    held_rank: Option<SkillRank>,
) -> Result<OfferCardApplication, NormalOfferError> {
    let key = card_key.card_key();
    let pool = level_two_pool(opener);
    let Some(card) = pool.iter().find(|card| card.key == key) else {
        return Err(NormalOfferError::CardNotInOpenerPool { opener, card_key });
    };
    let is_held = is_held_upgrade(opener, card)
        && key == held_upgrade_key(opener)
        && matches!(
            card.change,
            CardChange::Upgrade {
                from_level: 1,
                to_level: 2
            }
        );
    if is_held {
        if let CardApplication::Unsupported(reason) = card.application {
            return Ok(OfferCardApplication::Unsupported(
                OfferCardUnsupported::Catalog(reason),
            ));
        }
        // Fire/Ice held upgrades are FoundationDataOnly in the catalog foundation; the bounded
        // authority applies them only for the Fire/Ice bolts at held rank 1.
        let skill_kind = opening_skill_kind(opener);
        let supported_kind = matches!(skill_kind, SkillKind::FireBolt | SkillKind::IceBolt);
        if !supported_kind {
            return Err(NormalOfferError::UnexpectedFoundationDataOnly { card_key });
        }
        return match held_rank {
            Some(SkillRank::LEVEL_ONE) => Ok(OfferCardApplication::SupportedHeldSkillLevelTwo {
                opener,
                skill: skill_kind,
                from_rank: SkillRank::LEVEL_ONE,
                to_rank: SkillRank::LEVEL_TWO,
            }),
            Some(rank) => Ok(OfferCardApplication::Unsupported(
                OfferCardUnsupported::HeldSkillNotAtLevelOne {
                    skill: opener,
                    rank: rank.get(),
                },
            )),
            None => Ok(OfferCardApplication::Unsupported(
                OfferCardUnsupported::HeldSkillNotAtLevelOne {
                    skill: opener,
                    rank: 0,
                },
            )),
        };
    }
    match card.application {
        CardApplication::Unsupported(reason) => Ok(OfferCardApplication::Unsupported(
            OfferCardUnsupported::Catalog(reason),
        )),
        CardApplication::FoundationDataOnly => {
            // Only the held Fire/Ice level-2 cards are foundation-data-only in the published
            // catalog; any other key reaching this branch is an explicit catalog mismatch.
            Err(NormalOfferError::UnexpectedFoundationDataOnly { card_key })
        }
    }
}
