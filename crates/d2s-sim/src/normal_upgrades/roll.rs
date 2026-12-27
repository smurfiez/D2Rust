//! Pure deterministic weighted roll-order foundation for Normal level-2 upgrade cards.
//!
//! # Source behavior (pinned build 20261224.1, commit b9cdbd537)
//!
//! `upgrades.ts` `shuffle(list, weight)` draws one `simRandom()` value for every candidate in pool
//! order, computes a key `pow(u, 1 / weight(item))`, then sorts descending and takes the first
//! `count = 3` without replacement. `simRandom()` is mulberry32 producing an exact raw `u32`
//! (`u = raw / 2^32`). This module consumes caller-supplied raw draws; it never reads an RNG
//! stream, seed state or clock independently.
//!
//! # Exact-real integer key comparison (deliberate D2Rust numeric policy)
//!
//! This ordering is a **deliberate D2Rust numeric policy**. It is not a bitwise emulation of the
//! source's JavaScript `f64` `SimMath.pow` keys and is not claimed to reproduce the source's
//! floating-point order in every case. The pinned source
//! `/src/game/upgrades.ts` `shuffle(list, weight)` (lines 1801-1804) computes one key per
//! candidate as `SimMath.pow(simRandom(), 1 / weight(item))` (deterministic fdlibm `pow`) and
//! sorts by the resulting f64 keys descending. Floating-point rounding can perturb or split
//! mathematically equal keys unevenly, so the source can order them differently.
//!
//! D2Rust instead compares the exact-real weighted keys with exact integer arithmetic. Weighted
//! keys use only weights `1`, `2` and `4` for this pool (`offerWeight` default 1,
//! `EVOLVES_WEIGHT = 2`, `CATALYST_WEIGHT = 4`). Raising every key to the common power 4 and
//! scaling to the common denominator `2^128` gives the exact integer sort score:
//!
//! - weight 1: `raw^4`
//! - weight 2: `raw^2 << 64`
//! - weight 4: `raw << 96`
//!
//! For `raw <= 2^32 - 1` each score fits in `u128` (maximum `(2^32 - 1)^4 < 2^128` for weight 1;
//! shifted terms stay strictly below `2^128`). No floating point, `pow`, logarithm, or
//! approximation is used. Equal scores are exact-real mathematical ties (for example weight-1
//! `raw = 2^24`, weight-2 `raw = 2^16` and weight-4 `raw = 1` all score `2^96`); ties preserve the
//! original pool order by an explicit original-index tiebreak. Ordering is `O(n log n)` with a
//! bounded constant-time score computation per candidate, never quadratic/exponential recursion.
//!
//! Concrete divergence (frozen test fixture): Fire pool weights `[2,1,1,1,1,1,1,1,1,4]` with raw
//! draws `[65536, 0, 0, 16777216, 0, 0, 0, 0, 0, 1]` gives exact score `2^96` for indices 0, 3 and
//! 9, so the exact-real stable order offers `[0, 3, 9]`. Pinned source-key evidence for the same
//! draws places the three f64 keys at `0.003906250000000001` (index 0), `0.00390625` (index 3)
//! and `0.003906250000000001` (index 9), whose stable descending order is `[0, 9, 3]`. This is an
//! expected, documented numeric-policy exception under `docs/DETERMINISM.md`, not a legacy bug
//! fix and not a legacy JS replay compatibility claim; the test keeps the source-side ordering
//! as a literal fixture and executes no JavaScript or floating-point `pow` in authority.
//!
//! # RNG boundary
//!
//! A level-up roll consumes exactly one gameplay raw draw per pool candidate, in pool order
//! (source evaluation order of `list.map(...)`), so the level-2 pool consumes `10` draws. Picking
//! a card consumes `0` gameplay draws in the source (`applyChoice` has no `simRandom` call), and
//! this foundation does not perform that choice or mutate any pending/offer lifecycle state.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

use crate::ids::RunSeed;
use crate::opening::OpeningSkill;

use super::catalog::{CardChange, CardKey, LEVEL_TWO_POOL_CARD_COUNT, UpgradeCard, level_two_pool};
use super::provenance::{RuleProvenance, WEIGHTED_SHUFFLE_RULE};

/// Number of cards offered by a source level-up roll (`rollChoices(build, count = 3, ...)`).
pub const LEVEL_UP_ROLL_COUNT: usize = 3;

/// Source selection of a card from an offer consumes no gameplay RNG draws.
pub const CARD_CHOICE_RNG_DRAW_COUNT: usize = 0;

/// Supported source offer weights for the level-2 weighted shuffle.
pub const MAX_OFFER_WEIGHT: u8 = 4;

/// One of the source `offerWeight` values: 1, 2 (EVOLVES_WEIGHT) or 4 (CATALYST_WEIGHT).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OfferWeight(u8);

impl OfferWeight {
    pub const ONE: OfferWeight = OfferWeight(1);
    pub const TWO: OfferWeight = OfferWeight(2);
    pub const FOUR: OfferWeight = OfferWeight(4);

    /// Construct a supported weight. Any value outside `{1, 2, 4}` is a typed error; no weight is
    /// silently clamped or rounded.
    pub fn try_new(weight: u8) -> Result<OfferWeight, RollError> {
        match weight {
            1 | 2 | 4 => Ok(OfferWeight(weight)),
            other => Err(RollError::InvalidOfferWeight(other)),
        }
    }

    pub const fn get(self) -> u8 {
        self.0
    }
}

/// One exact raw gameplay RNG sample in `[0, 2^32)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RawDraw(u32);

impl RawDraw {
    pub const ZERO: RawDraw = RawDraw(0);
    pub const MAX: RawDraw = RawDraw(u32::MAX);

    pub const fn from_raw(raw: u32) -> RawDraw {
        RawDraw(raw)
    }

    /// Bounded conversion for external caller inputs; values outside the canonical `u32` raw
    /// range fail typed instead of truncating.
    pub fn try_from_i128(value: i128) -> Result<RawDraw, RollError> {
        if value < 0 || value > u128::from(u32::MAX) as i128 {
            Err(RollError::RawOutOfBounds(value))
        } else {
            Ok(RawDraw(value as u32))
        }
    }

    pub fn try_from_u64(value: u64) -> Result<RawDraw, RollError> {
        RawDraw::try_from_i128(i128::from(value))
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// One gameplay RNG draw purpose recorded in the roll outcome.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RollDrawPurpose {
    /// One weighted-shuffle key draw for the candidate at `pool_index`, in source pool
    /// evaluation order; D2Rust feeds it into the exact-real integer score below.
    LevelUpWeightedShuffleKey,
}

/// Typed errors for weight/raw inputs, pool validity and the exact scoring representation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RollError {
    InvalidOfferWeight(u8),
    RawOutOfBounds(i128),
    EmptyPool,
    DuplicateCardKey(CardKey),
    InsufficientPool { available: usize, required: usize },
    DrawCountMismatch { expected: usize, provided: usize },
    ScoreOverflow { raw: u32, weight: u8 },
}

impl fmt::Display for RollError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RollError::InvalidOfferWeight(weight) => {
                write!(
                    f,
                    "unsupported offer weight {weight}; expected one of 1, 2, 4"
                )
            }
            RollError::RawOutOfBounds(value) => {
                write!(f, "raw draw {value} is outside the canonical u32 range")
            }
            RollError::EmptyPool => f.write_str("upgrade pool is empty"),
            RollError::DuplicateCardKey(key) => {
                write!(
                    f,
                    "upgrade pool contains duplicate card key {}",
                    key.canonical()
                )
            }
            RollError::InsufficientPool {
                available,
                required,
            } => write!(
                f,
                "upgrade pool has {available} cards; an offer needs at least {required}"
            ),
            RollError::DrawCountMismatch { expected, provided } => write!(
                f,
                "roll needs one raw draw per pool candidate: expected {expected}, got {provided}"
            ),
            RollError::ScoreOverflow { raw, weight } => write!(
                f,
                "exact weighted score overflowed u128 for raw {raw} and weight {weight}"
            ),
        }
    }
}

impl std::error::Error for RollError {}

/// Exact common-scaled score for `u = raw / 2^32` and source weight `w`:
/// `(u^(1/w))^4 * 2^128`, evaluated exactly as a `u128` for weights `{1, 2, 4}` and any `u32`
/// raw draw.
///
/// This is the deliberate D2Rust exact-real comparison key (see module docs). It orders the
/// exact real values correctly, but it is **not** the source's fdlibm `f64` `SimMath.pow` key and
/// is not equivalent to source floating-point ordering for exact ties or near-equal keys. Equal
/// scores are exact-real ties; callers order them by original pool order.
///
/// Returns a typed `ScoreOverflow` defensively if an arithmetic check fails; for the bounded
/// domain the checked arithmetic is proven to fit (`(2^32 - 1)^4 < 2^128`).
pub fn weighted_sort_score(raw: RawDraw, weight: OfferWeight) -> Result<u128, RollError> {
    let raw_u128 = u128::from(raw.get());
    let overflow = || RollError::ScoreOverflow {
        raw: raw.get(),
        weight: weight.get(),
    };
    match weight.get() {
        1 => {
            // raw^4: == raw^2 * raw^2; max (2^32-1)^4 < 2^128.
            let squared = raw_u128.checked_mul(raw_u128).ok_or_else(overflow)?;
            squared.checked_mul(squared).ok_or_else(overflow)
        }
        2 => {
            // raw^2 << 64; max (2^32-1)^2 * 2^64 < 2^128.
            let squared = raw_u128.checked_mul(raw_u128).ok_or_else(overflow)?;
            squared.checked_shl(64).ok_or_else(overflow)
        }
        4 => {
            // raw << 96; max (2^32-1) * 2^96 < 2^128.
            raw_u128.checked_shl(96).ok_or_else(overflow)
        }
        other => Err(RollError::InvalidOfferWeight(other)),
    }
}

/// Caller-owned roll inputs: exact raw draws in pool order plus an optional caller run seed
/// recorded verbatim for provenance. The seed is never used to generate or alter draws here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollInputs<'a> {
    pub raw_draws: &'a [RawDraw],
    pub caller_run_seed: Option<RunSeed>,
}

impl<'a> RollInputs<'a> {
    pub const fn new(raw_draws: &'a [RawDraw], caller_run_seed: Option<RunSeed>) -> RollInputs<'a> {
        RollInputs {
            raw_draws,
            caller_run_seed,
        }
    }
}

/// One recorded gameplay draw: purpose, pool position, card identity, weight, raw sample and its
/// exact common-scaled score.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RecordedDraw {
    pub purpose: RollDrawPurpose,
    pub pool_index: usize,
    pub card_key: CardKey,
    pub weight: OfferWeight,
    pub raw: RawDraw,
    pub sort_score: u128,
}

/// One offered card (the first three ranked cards).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct OfferedCard {
    pub rank: usize,
    pub pool_index: usize,
    pub card_key: CardKey,
    pub level: u8,
    pub change: CardChange,
    pub weight: OfferWeight,
}

/// One full ranked pool entry.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RankedCard {
    pub rank: usize,
    pub pool_index: usize,
    pub card_key: CardKey,
    pub sort_score: u128,
}

/// Complete pure roll result with typed draw-purpose metadata and provenance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollOutcome {
    pub offered: Vec<OfferedCard>,
    pub ranked: Vec<RankedCard>,
    pub draws: Vec<RecordedDraw>,
    pub draw_count: usize,
    pub draw_purpose: RollDrawPurpose,
    pub caller_run_seed: Option<RunSeed>,
    pub rule_provenance: RuleProvenance,
}

fn validate_pool(pool: &[UpgradeCard]) -> Result<(), RollError> {
    if pool.is_empty() {
        return Err(RollError::EmptyPool);
    }
    let mut seen = BTreeSet::new();
    for card in pool {
        if !seen.insert(card.key) {
            return Err(RollError::DuplicateCardKey(card.key));
        }
    }
    if pool.len() < LEVEL_UP_ROLL_COUNT {
        return Err(RollError::InsufficientPool {
            available: pool.len(),
            required: LEVEL_UP_ROLL_COUNT,
        });
    }
    Ok(())
}

/// Pure weighted roll over an explicit pool and caller-supplied raw draws.
///
/// The input slice is borrowed and never reordered or mutated. Exactly one raw draw per pool
/// candidate is required, consumed in pool order. The returned ranking is stable descending by
/// exact weighted score, with original pool order preserving true ties. No clock, global RNG,
/// seed state or HashMap iteration is read.
pub fn roll_cards(pool: &[UpgradeCard], inputs: RollInputs<'_>) -> Result<RollOutcome, RollError> {
    validate_pool(pool)?;
    if inputs.raw_draws.len() != pool.len() {
        return Err(RollError::DrawCountMismatch {
            expected: pool.len(),
            provided: inputs.raw_draws.len(),
        });
    }

    let mut draws = Vec::with_capacity(pool.len());
    let mut scores = Vec::with_capacity(pool.len());
    for (index, (card, raw)) in pool.iter().zip(inputs.raw_draws.iter()).enumerate() {
        let sort_score = weighted_sort_score(*raw, card.weight)?;
        draws.push(RecordedDraw {
            purpose: RollDrawPurpose::LevelUpWeightedShuffleKey,
            pool_index: index,
            card_key: card.key,
            weight: card.weight,
            raw: *raw,
            sort_score,
        });
        scores.push(sort_score);
    }

    let mut indices: Vec<usize> = (0..pool.len()).collect();
    // Stable descending sort, with the explicit original-index tiebreak making the original pool
    // order the exact tie target. Never sorts the input pool itself.
    indices.sort_by(|&a, &b| match scores[b].cmp(&scores[a]) {
        Ordering::Equal => a.cmp(&b),
        other => other,
    });

    let ranked: Vec<RankedCard> = indices
        .iter()
        .enumerate()
        .map(|(rank, &pool_index)| RankedCard {
            rank,
            pool_index,
            card_key: pool[pool_index].key,
            sort_score: scores[pool_index],
        })
        .collect();

    let offered: Vec<OfferedCard> = ranked
        .iter()
        .take(LEVEL_UP_ROLL_COUNT)
        .map(|entry| {
            let card = &pool[entry.pool_index];
            OfferedCard {
                rank: entry.rank,
                pool_index: entry.pool_index,
                card_key: card.key,
                level: card.level,
                change: card.change,
                weight: card.weight,
            }
        })
        .collect();

    Ok(RollOutcome {
        offered,
        ranked,
        draws,
        draw_count: inputs.raw_draws.len(),
        draw_purpose: RollDrawPurpose::LevelUpWeightedShuffleKey,
        caller_run_seed: inputs.caller_run_seed,
        rule_provenance: WEIGHTED_SHUFFLE_RULE,
    })
}

/// Convenience entry point for the complete Normal level-2 pool of a held opening skill.
/// Requires exactly one raw draw per pool card (`10` for the preserved complete pool).
pub fn roll_level_two_cards(
    opener: OpeningSkill,
    inputs: RollInputs<'_>,
) -> Result<RollOutcome, RollError> {
    let pool = level_two_pool(opener);
    debug_assert_eq!(pool.len(), LEVEL_TWO_POOL_CARD_COUNT);
    roll_cards(pool, inputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximum_boundary_scores_fit_u128() {
        assert_eq!(
            weighted_sort_score(RawDraw::MAX, OfferWeight::FOUR),
            Ok(u128::from(u32::MAX) << 96)
        );
        assert_eq!(
            weighted_sort_score(RawDraw::MAX, OfferWeight::TWO),
            Ok(u128::from(u32::MAX).pow(2) << 64)
        );
        assert_eq!(
            weighted_sort_score(RawDraw::MAX, OfferWeight::ONE),
            Ok(u128::from(u32::MAX).pow(4))
        );
    }
}
