//! Sorceress opening card offer: one card per tree, with the reference's per-tree draw.
//!
//! Evidence: `/src/game/upgrades.ts` `firstChoices` loops pages `[1, 2, 3]`. For each tree it
//! resolves `firstCandidates`; when the tree has damaging tier-1 skills it picks
//! `list[Math.floor(simRandom() * list.length)]`. The Sorceress's tier-1 (required level 1)
//! candidates on Normal are one per tree in the kit (`/src/game/classes/sorceress.ts`,
//! `/src/game/classes/reqLevels.ts`):
//!
//! - Fire tree (page 1): Fire Bolt (`fireBolt`, tree 1, req level 1)
//! - Lightning tree (page 2): Charged Bolt (`chargedBolt`, tree 2, req level 1)
//! - Cold tree (page 3): Ice Bolt (`iceBolt`, tree 3, req level 1)
//!
//! Even though each candidate list has length 1, the reference evaluates `simRandom()` once per
//! tree (`any` is called regardless of list length). This module deliberately consumes three
//! gameplay draws for those three one-element candidate lists; skipping the draws would shift the
//! RNG stream relative to the reference.

use serde::{Deserialize, Serialize};

use crate::ids::TICKS_PER_SECOND;
use crate::rng::SimRandom;

/// Number of Sorceress skill trees in the reference skill panel order.
pub const SORCERESS_TREE_COUNT: usize = 3;

/// The three tier-1 Sorceress skills offered by the opening first pick (Normal).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum OpeningSkill {
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl OpeningSkill {
    pub const fn name(self) -> &'static str {
        match self {
            OpeningSkill::FireBolt => "Fire Bolt",
            OpeningSkill::ChargedBolt => "Charged Bolt",
            OpeningSkill::IceBolt => "Ice Bolt",
        }
    }

    /// Reference skill panel tree number (1 = Fire, 2 = Lightning, 3 = Cold).
    pub const fn tree(self) -> u8 {
        match self {
            OpeningSkill::FireBolt => 1,
            OpeningSkill::ChargedBolt => 2,
            OpeningSkill::IceBolt => 3,
        }
    }
}

/// One tree's opening candidate list. The vector is a fixed slice because the reference's first
/// candidates for the Sorceress on Normal are one skill each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningTreeCandidates {
    pub tree: u8,
    pub skills: &'static [OpeningSkill],
}

/// The documented Gate 1 Sorceress Normal opening table (tree order 1, 2, 3).
pub const SORCERESS_OPENING_CANDIDATES: [OpeningTreeCandidates; SORCERESS_TREE_COUNT] = [
    OpeningTreeCandidates {
        tree: 1,
        skills: &[OpeningSkill::FireBolt],
    },
    OpeningTreeCandidates {
        tree: 2,
        skills: &[OpeningSkill::ChargedBolt],
    },
    OpeningTreeCandidates {
        tree: 3,
        skills: &[OpeningSkill::IceBolt],
    },
];

/// A card in the opening hand. Level 1 matches `{ type: 'skill', id, level: 1 }` in the reference.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub skill: OpeningSkill,
    pub level: u8,
}

impl Card {
    pub const fn new(skill: OpeningSkill) -> Card {
        Card { skill, level: 1 }
    }

    pub const fn name(self) -> &'static str {
        self.skill.name()
    }

    pub const fn tree(self) -> u8 {
        self.skill.tree()
    }
}

/// Canonical Sorceress Normal opening hand in reference tree order: one level-1 skill card per
/// tree — Fire Bolt (Fire), Charged Bolt (Lightning), Ice Bolt (Cold). Every reachable opening
/// offer must carry exactly these cards in this order; duplicate, reordered or wrong-skill hands
/// are unreachable and rejected by save validation.
pub const SORCERESS_OPENING_HAND: [Card; SORCERESS_TREE_COUNT] = [
    Card::new(OpeningSkill::FireBolt),
    Card::new(OpeningSkill::ChargedBolt),
    Card::new(OpeningSkill::IceBolt),
];

/// Whether `skill` is one of the Sorceress opening hand's skills (the only first-pick actions in
/// this prototype).
pub fn is_sorceress_opening_skill(skill: OpeningSkill) -> bool {
    SORCERESS_OPENING_HAND
        .iter()
        .any(|card| card.skill == skill)
}

/// Roll the opening hand: one card per tree in tree order, consuming one gameplay RNG draw per
/// non-empty tree candidate list (three draws total for this table, even though each list has one
/// element). Uses `floor(draw * len)` exactly like the reference `any` helper. For the documented
/// one-candidate table the result always equals [`SORCERESS_OPENING_HAND`].
pub fn roll_opening_cards(rng: &mut SimRandom) -> [Card; SORCERESS_TREE_COUNT] {
    let mut cards = SORCERESS_OPENING_HAND;
    for (idx, tree) in SORCERESS_OPENING_CANDIDATES.iter().enumerate() {
        if tree.skills.is_empty() {
            continue;
        }
        // The reference draws even for a single candidate; keep that behavior explicit.
        let draw = rng.next_f64();
        let len = tree.skills.len();
        let raw_index = (draw * len as f64).floor() as usize;
        let index = raw_index.min(len - 1);
        cards[idx] = Card::new(tree.skills[index]);
    }
    cards
}

/// Opening metadata used only in tests/evidence: the first tick's boundary is 1/30 s.
pub const OPENING_TICK_SECONDS: f64 = 1.0 / TICKS_PER_SECOND as f64;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SimRandom;

    #[test]
    fn opening_roll_produces_one_card_per_tree_in_order() {
        let mut rng = SimRandom::new(0x1234_5678);
        let cards = roll_opening_cards(&mut rng);
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].name(), "Fire Bolt");
        assert_eq!(cards[0].tree(), 1);
        assert_eq!(cards[1].name(), "Charged Bolt");
        assert_eq!(cards[1].tree(), 2);
        assert_eq!(cards[2].name(), "Ice Bolt");
        assert_eq!(cards[2].tree(), 3);
        assert!(cards.iter().all(|card| card.level == 1));
        // One gameplay draw per tree, even for one-element candidate lists.
        assert_eq!(rng.draw_count(), 3);
    }

    #[test]
    fn opening_consumes_draws_for_single_candidate_lists_and_matches_three_draws() {
        let mut opened = SimRandom::new(0);
        let _ = roll_opening_cards(&mut opened);
        let mut reference = SimRandom::new(0);
        for _ in 0..3 {
            let _ = reference.next_f64();
        }
        assert_eq!(opened.state(), reference.state());
        assert_eq!(opened.draw_count(), reference.draw_count());
        assert_eq!(opened.draw_count(), 3);
    }

    #[test]
    fn opening_candidates_are_tree_ordered_and_all_damaging_tier_one_entries() {
        let trees: Vec<u8> = SORCERESS_OPENING_CANDIDATES
            .iter()
            .map(|candidate| candidate.tree)
            .collect();
        assert_eq!(trees, vec![1, 2, 3]);
        assert!(
            SORCERESS_OPENING_CANDIDATES
                .iter()
                .all(|c| c.skills.len() == 1)
        );
    }

    #[test]
    fn canonical_opening_hand_is_fixed_tree_order_fire_charged_ice() {
        let names: Vec<&str> = SORCERESS_OPENING_HAND.iter().map(|c| c.name()).collect();
        assert_eq!(names, vec!["Fire Bolt", "Charged Bolt", "Ice Bolt"]);
        let trees: Vec<u8> = SORCERESS_OPENING_HAND.iter().map(|c| c.tree()).collect();
        assert_eq!(trees, vec![1, 2, 3]);
        assert!(SORCERESS_OPENING_HAND.iter().all(|c| c.level == 1));
        for skill in [
            OpeningSkill::FireBolt,
            OpeningSkill::ChargedBolt,
            OpeningSkill::IceBolt,
        ] {
            assert!(is_sorceress_opening_skill(skill));
        }
        // Every roll for representative seeds matches the canonical fixed hand, still consuming
        // exactly three draws.
        for seed in [0u32, 1, 0x1234_5678, u32::MAX] {
            let mut rng = SimRandom::new(seed);
            assert_eq!(roll_opening_cards(&mut rng), SORCERESS_OPENING_HAND);
            assert_eq!(rng.draw_count(), 3);
        }
    }
}
