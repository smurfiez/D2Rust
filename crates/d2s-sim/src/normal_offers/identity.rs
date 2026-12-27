//! Immutable Normal offer hand identity, monotonic epoch ledger and gameplay raw roll binding.

use std::fmt;

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{RunSeed, Tick};
use crate::normal_upgrades::{
    CardKey, LEVEL_TWO_POOL_CARD_COUNT, RollInputs, RollOutcome, UpgradeSkillId, level_two_pool,
    roll_level_two_cards,
};
use crate::opening::{Card, OpeningSkill};
use crate::rng::{RngStreams, StreamId};

use super::error::NormalOfferError;

/// Schema version of the serialized immutable [`OfferHand`] record.
pub const NORMAL_OFFER_SCHEMA_VERSION: u32 = 1;

/// Schema version of the serialized per-run [`NormalOfferRuntime`] ledger.
pub const NORMAL_OFFER_RUNTIME_SCHEMA_VERSION: u32 = 1;

/// One offered hand always contains the roll's `count = 3` top-ranked cards.
pub const NORMAL_OFFER_HAND_CARD_COUNT: usize = 3;

/// One Normal level-2 roll consumes exactly one gameplay raw draw per candidate in the complete
/// ten-card source pool.
pub const NORMAL_OFFER_ROLL_DRAW_COUNT: usize = LEVEL_TWO_POOL_CARD_COUNT;

/// Source per-run skip counter (`skipCards: 2`); reroll/banish remain unsupported.
pub const NORMAL_OFFER_SKIP_LIMIT: u8 = 2;

/// Canonical Sorceress Normal opening-hand card identities in source tree order.
pub const OPENING_HAND_CARD_KEYS: [OfferCardKey; NORMAL_OFFER_HAND_CARD_COUNT] = [
    OfferCardKey::new(CardKey::Skill(UpgradeSkillId::FireBolt)),
    OfferCardKey::new(CardKey::Skill(UpgradeSkillId::ChargedBolt)),
    OfferCardKey::new(CardKey::Skill(UpgradeSkillId::IceBolt)),
];

/// Monotonic non-zero offer epoch/identifier. A new hand allocation always consumes the next
/// epoch; the value is never reused or regenerated on presentation re-renders.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OfferEpoch(u32);

impl OfferEpoch {
    pub fn try_new(raw: u32) -> Result<Self, NormalOfferError> {
        if raw == 0 {
            Err(NormalOfferError::InvalidEpoch(raw))
        } else {
            Ok(Self(raw))
        }
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for OfferEpoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for OfferEpoch {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u32(self.0)
    }
}

impl<'de> Deserialize<'de> for OfferEpoch {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = u32::deserialize(deserializer)?;
        OfferEpoch::try_new(raw).map_err(D::Error::custom)
    }
}

/// Canonical card identity bound to the published [`CardKey`] catalog. Serialized as the exact
/// canonical source choice key string (`skill:fireBolt`, `passive:warmth`, ...); deserialization
/// accepts only the ten published identities and never invents a key or sorts by decoration.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OfferCardKey(CardKey);

impl OfferCardKey {
    pub const fn new(key: CardKey) -> Self {
        Self(key)
    }

    pub const fn card_key(self) -> CardKey {
        self.0
    }

    pub const fn canonical(self) -> &'static str {
        self.0.canonical()
    }

    /// Parse one exact canonical catalog key string.
    pub fn parse(raw: &str) -> Result<Self, NormalOfferError> {
        for opener in crate::normal_upgrades::OPENING_VARIANTS {
            for card in level_two_pool(opener) {
                if card.key.canonical() == raw {
                    return Ok(Self(card.key));
                }
            }
        }
        // The ten unique identities are fully covered by the union of the three pools above;
        // this loop is explicit evidence that no identity is guessed from string splitting.
        Err(NormalOfferError::InvalidCardKey {
            raw: raw.to_owned(),
        })
    }
}

impl fmt::Display for OfferCardKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.canonical())
    }
}

impl Serialize for OfferCardKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.canonical())
    }
}

impl<'de> Deserialize<'de> for OfferCardKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        OfferCardKey::parse(&raw).map_err(D::Error::custom)
    }
}

/// Which bounded authority flow created the immutable hand.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferCreationKind {
    /// The run's canonical first pick at tick 1 (three one-per-tree cards, opening draws).
    OpeningFirstPick,
    /// A bounded Normal level-up offer over the complete ten-card level-2 pool (ten draws).
    NormalLevelUp,
}

/// Immutable authoritative hand identity. Stored verbatim in `LevelUpState`, checked on every
/// pick/load and restored exactly; presentation re-renders never allocate a new epoch or hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OfferHand {
    pub schema_version: u32,
    pub offer_epoch: OfferEpoch,
    pub creation: OfferCreationKind,
    pub opened_tick: Tick,
    /// Exact offered card identities in roll/display order (rank 0, 1, 2).
    pub offered_card_keys: [OfferCardKey; NORMAL_OFFER_HAND_CARD_COUNT],
    /// Held opening skill whose level-2 pool produced a normal offer; `None` for the opening
    /// first pick (no skill is held before that pick).
    pub opener: Option<OpeningSkill>,
    /// Exact caller-supplied raw `u32` gameplay samples for a normal level-2 roll (`10`); empty
    /// for the canonical opening first pick. Stored so resume can recompute and reject a
    /// reordered or tampered hand using the published pure roll.
    pub roll_raw_draws: Vec<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOfferHand {
    schema_version: u32,
    offer_epoch: OfferEpoch,
    creation: OfferCreationKind,
    opened_tick: Tick,
    offered_card_keys: [OfferCardKey; NORMAL_OFFER_HAND_CARD_COUNT],
    opener: Option<OpeningSkill>,
    roll_raw_draws: Vec<u32>,
}

impl<'de> Deserialize<'de> for OfferHand {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawOfferHand::deserialize(deserializer)?;
        let hand = OfferHand {
            schema_version: raw.schema_version,
            offer_epoch: raw.offer_epoch,
            creation: raw.creation,
            opened_tick: raw.opened_tick,
            offered_card_keys: raw.offered_card_keys,
            opener: raw.opener,
            roll_raw_draws: raw.roll_raw_draws,
        };
        hand.validate_structure().map_err(D::Error::custom)?;
        Ok(hand)
    }
}

impl OfferHand {
    /// Construct the immutable identity for the canonical opening first pick. Opening cards
    /// remain the canonical tree-ordered Sorceress hand; no normal level-2 samples are recorded.
    pub fn opening_first_pick(
        offer_epoch: OfferEpoch,
        opened_tick: Tick,
        cards: [Card; NORMAL_OFFER_HAND_CARD_COUNT],
    ) -> Result<Self, NormalOfferError> {
        let offered_card_keys = cards.map(|card| {
            OfferCardKey::new(CardKey::Skill(UpgradeSkillId::from_opening(card.skill)))
        });
        let hand = Self {
            schema_version: NORMAL_OFFER_SCHEMA_VERSION,
            offer_epoch,
            creation: OfferCreationKind::OpeningFirstPick,
            opened_tick,
            offered_card_keys,
            opener: None,
            roll_raw_draws: Vec::new(),
        };
        hand.validate_structure()?;
        Ok(hand)
    }

    /// Construct the immutable identity for one normal level-2 offer from the published roll
    /// outcome and the exact ten gameplay raw samples that produced it.
    pub fn normal_level_up(
        offer_epoch: OfferEpoch,
        opened_tick: Tick,
        opener: OpeningSkill,
        outcome: &RollOutcome,
        raw_draws: [u32; NORMAL_OFFER_ROLL_DRAW_COUNT],
    ) -> Result<Self, NormalOfferError> {
        if outcome.offered.len() != NORMAL_OFFER_HAND_CARD_COUNT {
            return Err(NormalOfferError::HandCardCountMismatch {
                expected: NORMAL_OFFER_HAND_CARD_COUNT,
                found: outcome.offered.len(),
            });
        }
        let offered_card_keys = [
            OfferCardKey::new(outcome.offered[0].card_key),
            OfferCardKey::new(outcome.offered[1].card_key),
            OfferCardKey::new(outcome.offered[2].card_key),
        ];
        let hand = Self {
            schema_version: NORMAL_OFFER_SCHEMA_VERSION,
            offer_epoch,
            creation: OfferCreationKind::NormalLevelUp,
            opened_tick,
            offered_card_keys,
            opener: Some(opener),
            roll_raw_draws: raw_draws.to_vec(),
        };
        hand.validate_structure()?;
        Ok(hand)
    }

    /// Validate the complete immutable record without external world state: schema, creation
    /// kind/opener consistency, canonical opening keys or exact recomputation of the normal
    /// level-2 roll from its stored raw samples using the published pure roll.
    pub fn validate_structure(&self) -> Result<(), NormalOfferError> {
        if self.schema_version != NORMAL_OFFER_SCHEMA_VERSION {
            return Err(NormalOfferError::Schema {
                expected: NORMAL_OFFER_SCHEMA_VERSION,
                found: self.schema_version,
            });
        }
        if self.opened_tick.get() == 0 {
            return Err(NormalOfferError::InvalidOpenedTick(self.opened_tick));
        }
        match self.creation {
            OfferCreationKind::OpeningFirstPick => {
                if self.opener.is_some() {
                    return Err(NormalOfferError::OpeningHandHasOpener);
                }
                if !self.roll_raw_draws.is_empty() {
                    return Err(NormalOfferError::OpeningHandHasRollDraws);
                }
                for (index, (found, expected)) in self
                    .offered_card_keys
                    .iter()
                    .zip(OPENING_HAND_CARD_KEYS.iter())
                    .enumerate()
                {
                    if found != expected {
                        return Err(NormalOfferError::OpeningHandKeysMismatch { index });
                    }
                }
                Ok(())
            }
            OfferCreationKind::NormalLevelUp => {
                let Some(opener) = self.opener else {
                    return Err(NormalOfferError::NormalOfferMissingOpener);
                };
                if self.roll_raw_draws.len() != NORMAL_OFFER_ROLL_DRAW_COUNT {
                    return Err(NormalOfferError::NormalOfferDrawCountMismatch {
                        expected: NORMAL_OFFER_ROLL_DRAW_COUNT,
                        provided: self.roll_raw_draws.len(),
                    });
                }
                let samples: [u32; NORMAL_OFFER_ROLL_DRAW_COUNT] =
                    self.roll_raw_draws.as_slice().try_into().map_err(|_| {
                        NormalOfferError::NormalOfferDrawCountMismatch {
                            expected: NORMAL_OFFER_ROLL_DRAW_COUNT,
                            provided: self.roll_raw_draws.len(),
                        }
                    })?;
                let outcome = roll_normal_level_two_offer(opener, &samples, None)?;
                if outcome.offered.len() != NORMAL_OFFER_HAND_CARD_COUNT {
                    return Err(NormalOfferError::HandCardCountMismatch {
                        expected: NORMAL_OFFER_HAND_CARD_COUNT,
                        found: outcome.offered.len(),
                    });
                }
                for index in 0..NORMAL_OFFER_HAND_CARD_COUNT {
                    let expected = OfferCardKey::new(outcome.offered[index].card_key);
                    let found = self.offered_card_keys[index];
                    if found != expected {
                        return Err(NormalOfferError::RolledHandMismatch {
                            index,
                            expected,
                            found,
                        });
                    }
                }
                Ok(())
            }
        }
    }

    /// Number of offered cards in this immutable hand.
    pub fn len(&self) -> usize {
        self.offered_card_keys.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn card_key_at(&self, index: u8) -> Result<OfferCardKey, NormalOfferError> {
        self.offered_card_keys
            .get(usize::from(index))
            .copied()
            .ok_or(NormalOfferError::HandIndexOutOfRange {
                index,
                offered: self.offered_card_keys.len(),
            })
    }

    /// Validate a caller-provided epoch and card identity against this immutable hand. An index
    /// is only accepted when the expected canonical key matches the exact offered card there.
    pub fn validate_choice(
        &self,
        expected_epoch: OfferEpoch,
        index: u8,
        expected_card_key: OfferCardKey,
    ) -> Result<OfferCardKey, NormalOfferError> {
        if expected_epoch != self.offer_epoch {
            return Err(NormalOfferError::StaleOffer {
                expected: expected_epoch,
                found: self.offer_epoch,
            });
        }
        let found = self.card_key_at(index)?;
        if found != expected_card_key {
            return Err(NormalOfferError::CardKeyMismatch {
                index,
                expected: expected_card_key,
                found,
            });
        }
        Ok(found)
    }

    /// Validate that this persisted normal level-up hand's raw samples are exactly the
    /// canonical trailing ten gameplay draws of `rng` at its saved position. The opening
    /// first pick has no raw samples and is not bound here (its canonical three-draw role is
    /// validated by the enclosing save). Read-only: never mutates the streams.
    pub fn validate_gameplay_stream_binding(
        &self,
        rng: &RngStreams,
    ) -> Result<(), NormalOfferError> {
        if self.creation != OfferCreationKind::NormalLevelUp {
            return Ok(());
        }
        let derived = rng
            .gameplay()
            .trailing_raw_draws(NORMAL_OFFER_ROLL_DRAW_COUNT)
            .map_err(NormalOfferError::Rng)?;
        if derived.as_slice() != self.roll_raw_draws.as_slice() {
            return Err(NormalOfferError::RollDrawsNotBoundToGameplayStream);
        }
        Ok(())
    }

    /// Validate that the opened tick matches the enclosing level-up state's offer tick.
    pub fn validate_opened_tick(&self, offer_tick: Tick) -> Result<(), NormalOfferError> {
        if self.opened_tick != offer_tick {
            return Err(NormalOfferError::OpenedTickMismatch {
                expected: offer_tick,
                found: self.opened_tick,
            });
        }
        Ok(())
    }
}

/// Per-run Normal offer ledger persisted in the Normal controller substate: monotonic epoch
/// allocation (no reuse) and the bounded per-run skip counter. `reroll`/`banish` counters are
/// intentionally absent because those commands remain explicit typed unsupported behavior.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalOfferRuntime {
    pub schema_version: u32,
    pub next_offer_epoch: OfferEpoch,
    pub skip_remaining: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNormalOfferRuntime {
    schema_version: u32,
    next_offer_epoch: OfferEpoch,
    skip_remaining: u8,
}

impl<'de> Deserialize<'de> for NormalOfferRuntime {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawNormalOfferRuntime::deserialize(deserializer)?;
        let runtime = NormalOfferRuntime {
            schema_version: raw.schema_version,
            next_offer_epoch: raw.next_offer_epoch,
            skip_remaining: raw.skip_remaining,
        };
        runtime.validate().map_err(D::Error::custom)?;
        Ok(runtime)
    }
}

impl NormalOfferRuntime {
    /// Fresh per-run ledger: epoch allocation starts at 1 and the bounded skip counter is 2.
    pub fn initial() -> Self {
        Self {
            schema_version: NORMAL_OFFER_RUNTIME_SCHEMA_VERSION,
            next_offer_epoch: OfferEpoch(1),
            skip_remaining: NORMAL_OFFER_SKIP_LIMIT,
        }
    }

    /// Explicit migration ledger for a legacy normal-world save that carried no runtime record.
    /// The caller supplies the exact next epoch derived from that save's known opening history.
    pub fn migrated_legacy(next_epoch: u32) -> Result<Self, NormalOfferError> {
        let runtime = Self {
            schema_version: NORMAL_OFFER_RUNTIME_SCHEMA_VERSION,
            next_offer_epoch: OfferEpoch::try_new(next_epoch)?,
            skip_remaining: NORMAL_OFFER_SKIP_LIMIT,
        };
        runtime.validate()?;
        Ok(runtime)
    }

    pub fn validate(&self) -> Result<(), NormalOfferError> {
        if self.schema_version != NORMAL_OFFER_RUNTIME_SCHEMA_VERSION {
            return Err(NormalOfferError::Schema {
                expected: NORMAL_OFFER_RUNTIME_SCHEMA_VERSION,
                found: self.schema_version,
            });
        }
        if self.next_offer_epoch.get() == 0 {
            return Err(NormalOfferError::InvalidEpoch(0));
        }
        if self.skip_remaining > NORMAL_OFFER_SKIP_LIMIT {
            return Err(NormalOfferError::SkipOutOfBounds(self.skip_remaining));
        }
        Ok(())
    }

    /// Allocate and return the next monotonic offer epoch. Overflow fails typed before mutating.
    pub fn allocate_epoch(&mut self) -> Result<OfferEpoch, NormalOfferError> {
        self.validate()?;
        let epoch = self.next_offer_epoch;
        let next = epoch
            .get()
            .checked_add(1)
            .ok_or(NormalOfferError::EpochOverflow)?;
        self.next_offer_epoch = OfferEpoch(next);
        Ok(epoch)
    }

    /// Consume one bounded per-run skip; zero fails typed without mutation.
    pub fn consume_skip(&mut self) -> Result<u8, NormalOfferError> {
        self.validate()?;
        if self.skip_remaining == 0 {
            return Err(NormalOfferError::SkipLimitExhausted);
        }
        self.skip_remaining -= 1;
        Ok(self.skip_remaining)
    }

    /// The currently open immutable hand must be the epoch most recently allocated by this
    /// ledger (`next_offer_epoch == hand.offer_epoch + 1`).
    pub fn validate_open_hand(&self, hand: &OfferHand) -> Result<(), NormalOfferError> {
        self.validate()?;
        let expected_next = hand
            .offer_epoch
            .get()
            .checked_add(1)
            .ok_or(NormalOfferError::EpochOverflow)?;
        if self.next_offer_epoch.get() != expected_next {
            return Err(NormalOfferError::EpochLedgerMismatch {
                hand_epoch: hand.offer_epoch,
                next_epoch: self.next_offer_epoch,
            });
        }
        Ok(())
    }
}

/// Draw exactly ten raw `u32` gameplay samples from the canonical named gameplay stream in the
/// published pool-candidate order. Atomic: all draws stage on a clone and commit only after the
/// tenth succeeds; a safe-integer counter boundary leaves the caller's streams unchanged.
pub fn draw_level_two_roll_samples(
    rng: &mut RngStreams,
) -> Result<[u32; NORMAL_OFFER_ROLL_DRAW_COUNT], NormalOfferError> {
    let mut staged = rng.clone();
    let mut samples = [0_u32; NORMAL_OFFER_ROLL_DRAW_COUNT];
    for slot in &mut samples {
        *slot = staged
            .gameplay_mut()
            .next_raw_named(StreamId::Gameplay.name())?;
    }
    *rng = staged;
    Ok(samples)
}

/// Reuse the published complete-pool roll with caller-supplied raw samples. No other RNG or
/// floating-point ordering function is implemented here.
pub fn roll_normal_level_two_offer(
    opener: OpeningSkill,
    raw_draws: &[u32; NORMAL_OFFER_ROLL_DRAW_COUNT],
    caller_run_seed: Option<RunSeed>,
) -> Result<RollOutcome, NormalOfferError> {
    let draws: [crate::normal_upgrades::RawDraw; NORMAL_OFFER_ROLL_DRAW_COUNT] =
        raw_draws.map(crate::normal_upgrades::RawDraw::from_raw);
    roll_level_two_cards(opener, RollInputs::new(&draws, caller_run_seed))
        .map_err(NormalOfferError::Roll)
}
