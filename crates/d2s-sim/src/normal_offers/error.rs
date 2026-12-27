//! Typed authority errors for Normal level-2 offer identity, roll binding and application.

use std::fmt;

use crate::ids::Tick;
use crate::normal_upgrades::RollError;
use crate::opening::OpeningSkill;
use crate::rng::RngError;

use super::application::OfferCardUnsupported;
use super::identity::{OfferCardKey, OfferCreationKind, OfferEpoch};

/// Typed failure for Normal offer identity, validation, roll and card application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferError {
    /// A persisted offer record carried an unsupported schema version.
    Schema { expected: u32, found: u32 },
    /// An epoch value was zero or otherwise outside the bounded non-zero domain.
    InvalidEpoch(u32),
    /// Allocating the next monotonic offer epoch overflowed `u32` before mutation.
    EpochOverflow,
    /// A canonical card key string did not name one of the ten published catalog cards.
    InvalidCardKey { raw: String },
    /// An immutable hand did not contain exactly three offered cards.
    HandCardCountMismatch { expected: usize, found: usize },
    /// An opening-first-pick hand carried keys that do not match the canonical opening hand.
    OpeningHandKeysMismatch { index: usize },
    /// An opening-first-pick hand must not record a level-2 pool opener.
    OpeningHandHasOpener,
    /// An opening-first-pick hand must not record normal level-2 roll samples.
    OpeningHandHasRollDraws,
    /// A normal level-up hand must record its held opening skill pool opener.
    NormalOfferMissingOpener,
    /// A normal level-2 hand must carry exactly one gameplay sample per pool candidate.
    NormalOfferDrawCountMismatch { expected: usize, provided: usize },
    /// The published pure roll rejected the caller-supplied raw samples/weights.
    Roll(RollError),
    /// The recorded offered keys do not match the pure roll recomputed from the saved samples.
    RolledHandMismatch {
        index: usize,
        expected: OfferCardKey,
        found: OfferCardKey,
    },
    /// A requested card index is outside the immutable offered hand.
    HandIndexOutOfRange { index: u8, offered: usize },
    /// A typed pick expectation did not match the immutable offered card at that index.
    CardKeyMismatch {
        index: u8,
        expected: OfferCardKey,
        found: OfferCardKey,
    },
    /// A typed pick expectation named a stale/different offer epoch.
    StaleOffer {
        expected: OfferEpoch,
        found: OfferEpoch,
    },
    /// No normal offer is currently open.
    NoOpenNormalOffer,
    /// The current open offer is not the bounded normal level-2 offer.
    OfferIsNotNormalLevelTwo,
    /// The immutable hand's epoch does not equal the runtime ledger's current allocation.
    EpochLedgerMismatch {
        hand_epoch: OfferEpoch,
        next_epoch: OfferEpoch,
    },
    /// The per-run skip counter is exhausted; no skip action was applied.
    SkipLimitExhausted,
    /// A persisted skip counter exceeded the source per-run limit.
    SkipOutOfBounds(u8),
    /// A persisted normal-offer hand is missing required hand identity.
    MissingHandIdentity,
    /// A hand record's creation kind disagrees with the enclosing offer variant.
    CreationMismatch {
        expected: OfferCreationKind,
        found: OfferCreationKind,
    },
    /// The hand's opened tick disagrees with the enclosing offer's offer tick.
    OpenedTickMismatch { expected: Tick, found: Tick },
    /// An offer hand cannot have been opened at the pre-tick-1 initial boundary.
    InvalidOpenedTick(Tick),
    /// An unsupported/non-offer state must not carry a hand identity.
    UnexpectedHandIdentity,
    /// The hand's held opener disagrees with the authoritative world held skill.
    OpenerMismatch {
        hand_opener: Option<OpeningSkill>,
        world_opener: OpeningSkill,
    },
    /// A dead hero cannot open, skip or pick a level-up offer.
    HeroDead,
    /// A card key is not a member of the held opener's published level-2 pool.
    CardNotInOpenerPool {
        opener: OpeningSkill,
        card_key: OfferCardKey,
    },
    /// The catalog declared only foundation data for an otherwise ineligible card key.
    UnexpectedFoundationDataOnly { card_key: OfferCardKey },
    /// The world has no held opening skill from which to build a normal offer.
    NoHeldOpeningSkill,
    /// The world declared more than one held opening skill (outside the bounded world).
    MultipleHeldOpeningSkills,
    /// The held skill is at a rank beyond the bounded level-2 offer flow.
    HeldSkillRankUnsupported { skill: OpeningSkill, rank: u8 },
    /// The offered card is an explicit unsupported application in this increment.
    CardUnsupported {
        card_key: OfferCardKey,
        reason: OfferCardUnsupported,
    },
    /// A gameplay raw draw failed its named-stream counter boundary.
    Rng(RngError),
    /// Persisted raw roll samples do not equal the canonical trailing gameplay draws at the
    /// saved stream position.
    RollDrawsNotBoundToGameplayStream,
}

impl fmt::Display for NormalOfferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NormalOfferError::Schema { expected, found } => write!(
                f,
                "unsupported normal offer schema version {found} (expected {expected})"
            ),
            NormalOfferError::InvalidEpoch(value) => {
                write!(f, "normal offer epoch {value} must be non-zero")
            }
            NormalOfferError::EpochOverflow => {
                f.write_str("normal offer epoch allocation overflowed before mutation")
            }
            NormalOfferError::InvalidCardKey { raw } => {
                write!(f, "unknown canonical normal offer card key {raw:?}")
            }
            NormalOfferError::HandCardCountMismatch { expected, found } => write!(
                f,
                "normal offer hand carries {found} cards; expected {expected}"
            ),
            NormalOfferError::OpeningHandKeysMismatch { index } => write!(
                f,
                "opening offer hand key at index {index} differs from the canonical Sorceress opening hand"
            ),
            NormalOfferError::OpeningHandHasOpener => {
                f.write_str("opening offer hand must not carry a level-2 pool opener")
            }
            NormalOfferError::OpeningHandHasRollDraws => {
                f.write_str("opening offer hand must not carry normal level-2 roll samples")
            }
            NormalOfferError::NormalOfferMissingOpener => {
                f.write_str("normal level-up hand is missing its held opening skill opener")
            }
            NormalOfferError::NormalOfferDrawCountMismatch { expected, provided } => write!(
                f,
                "normal level-up hand carries {provided} raw roll samples; expected {expected}"
            ),
            NormalOfferError::Roll(error) => write!(f, "normal offer roll error: {error}"),
            NormalOfferError::RolledHandMismatch {
                index,
                expected,
                found,
            } => write!(
                f,
                "normal offer hand key {} at index {index} differs from the exact roll result {}",
                found.canonical(),
                expected.canonical()
            ),
            NormalOfferError::HandIndexOutOfRange { index, offered } => write!(
                f,
                "card index {index} is outside the immutable hand of {offered} offered cards"
            ),
            NormalOfferError::CardKeyMismatch {
                index,
                expected,
                found,
            } => write!(
                f,
                "card index {index} expects {} but the immutable hand offers {}",
                expected.canonical(),
                found.canonical()
            ),
            NormalOfferError::StaleOffer { expected, found } => write!(
                f,
                "stale normal offer epoch {expected:?}; current immutable hand epoch is {found:?}"
            ),
            NormalOfferError::NoOpenNormalOffer => {
                f.write_str("no normal level-two offer is currently open")
            }
            NormalOfferError::OfferIsNotNormalLevelTwo => {
                f.write_str("the current level-up offer is not a normal level-two offer")
            }
            NormalOfferError::EpochLedgerMismatch {
                hand_epoch,
                next_epoch,
            } => write!(
                f,
                "normal offer hand epoch {:?} does not match the runtime ledger next epoch {:?}",
                hand_epoch, next_epoch
            ),
            NormalOfferError::SkipLimitExhausted => {
                f.write_str("normal offer skip limit is exhausted")
            }
            NormalOfferError::SkipOutOfBounds(found) => write!(
                f,
                "normal offer skip counter {found} exceeds the bounded limit"
            ),
            NormalOfferError::MissingHandIdentity => {
                f.write_str("normal level-up offer is missing immutable hand identity")
            }
            NormalOfferError::CreationMismatch { expected, found } => write!(
                f,
                "offer hand creation kind {found:?} disagrees with the enclosing offer kind {expected:?}"
            ),
            NormalOfferError::OpenedTickMismatch { expected, found } => write!(
                f,
                "offer hand opened tick {found:?} disagrees with the offer tick {expected:?}"
            ),
            NormalOfferError::InvalidOpenedTick(found) => write!(
                f,
                "offer hand opened tick {found:?} must be tick 1 or later"
            ),
            NormalOfferError::UnexpectedHandIdentity => {
                f.write_str("unsupported non-offer state must not carry an immutable hand identity")
            }
            NormalOfferError::OpenerMismatch {
                hand_opener,
                world_opener,
            } => write!(
                f,
                "offer hand opener {hand_opener:?} disagrees with the authoritative held opener {world_opener:?}"
            ),
            NormalOfferError::HeroDead => {
                f.write_str("a dead hero cannot hold or resolve a level-up offer")
            }
            NormalOfferError::CardNotInOpenerPool { opener, card_key } => write!(
                f,
                "card {} is not in the published level-two pool for {:?}",
                card_key.canonical(),
                opener
            ),
            NormalOfferError::UnexpectedFoundationDataOnly { card_key } => write!(
                f,
                "card {} is foundation-data-only but not the supported held level-two upgrade",
                card_key.canonical()
            ),
            NormalOfferError::NoHeldOpeningSkill => {
                f.write_str("normal offer requires exactly one held opening skill")
            }
            NormalOfferError::MultipleHeldOpeningSkills => {
                f.write_str("normal offer requires exactly one held opening skill; found several")
            }
            NormalOfferError::HeldSkillRankUnsupported { skill, rank } => write!(
                f,
                "held opening skill {skill:?} rank {rank} is outside the bounded level-one held flow"
            ),
            NormalOfferError::CardUnsupported { card_key, reason } => write!(
                f,
                "card {} is explicitly unsupported: {reason:?}",
                card_key.canonical()
            ),
            NormalOfferError::Rng(error) => write!(f, "normal offer RNG error: {error}"),
            NormalOfferError::RollDrawsNotBoundToGameplayStream => f.write_str(
                "normal level-up offer raw roll samples do not match the canonical gameplay stream position",
            ),
        }
    }
}

impl std::error::Error for NormalOfferError {}

impl From<RollError> for NormalOfferError {
    fn from(error: RollError) -> Self {
        NormalOfferError::Roll(error)
    }
}

impl From<RngError> for NormalOfferError {
    fn from(error: RngError) -> Self {
        NormalOfferError::Rng(error)
    }
}
