//! Bounded Normal level-2 upgrade offer authority: immutable hand identity, epoch ledger,
//! canonical gameplay-RNG roll binding, skip counters and the single supported card effect.
//!
//! # Scope
//!
//! This module opens the next coherent authority piece after `normal_upgrades`: one bounded
//! Normal-mode level-2 card offer bound to the authoritative [`crate::normal_world::NormalCombatWorld`]
//! pending level-up owned by `ExperienceProgress`. It reuses the published ten-card pool and
//! caller-supplied-raw-sample roll (`normal_upgrades::roll_level_two_cards`) unchanged; this
//! module never re-implements a float/filtering roll and never drops unsupported cards from the
//! offered hand.
//!
//! The only supported card application in this increment is upgrading the currently held
//! opening Fire Bolt or Ice Bolt from level 1 to level 2 (matching `skill:<held>` card at
//! `CardChange::Upgrade { from_level: 1, to_level: 2 }` when the held skill is known at rank 1):
//!
//! - Fire Bolt: damage `21 -> 25`, recharge `0.85 -> 0.782 s = 23_460` integer units;
//! - Ice Bolt: damage `18 -> 21`, recharge `1.2 -> 1.116 s = 33_480` integer units, pierce 1.
//!
//! Every other card (new opening bolts, Frozen Armor, the six passives, Charged Bolt's level-2
//! recharge with its seventh-root source formula) remains an explicit typed unsupported card
//! application. Such cards stay in the immutable hand and can be skipped with the bounded
//! per-run skip counter; they are never auto-picked, filtered out or silently applied.
//!
//! # Source evidence (pinned build `20261224.1`, commit `b9cdbd537`)
//!
//! - `Game.ts` `offerLevelUp`: a pending level is consumed when the offer is displayed/rolled,
//!   not when a card is picked; one hand is offered at the end of a completed tick with pending
//!   levels, and a full tick separates multiple pending offers. Picking a card consumes no
//!   gameplay RNG draw and does not advance time.
//! - `upgrades.ts` `rollChoices`/`shuffle`: one `simRandom()` draw per pool candidate in pool
//!   order (10 for the complete level-2 pool) and the first three ranked cards form the hand.
//! - Source reroll/skip/banish counters are `2/2/2` per run. This bounded increment implements
//!   only **skip** (`SkipCards`): it closes the current normal offer without picking, consumes
//!   no RNG, does not advance the clock, does not reset cooldowns/status and does not refund the
//!   pending level consumed at display. Reroll and banish remain explicit typed unsupported
//!   commands.
//!
//! All records here are new D2Rust typed schemas (never legacy JS/OPFS compatibility claims).
//! The immutable hand record carries an explicit schema version, epoch, creation kind, opened
//! tick, offered canonical `CardKey`s in roll order, opener (normal offers), and the exact ten
//! gameplay raw samples so resume can recompute and reject any reordered/tampered hand.

mod application;
mod error;
mod identity;

pub use application::{
    OfferCardApplication, OfferCardUnsupported, card_application, opening_skill_kind,
};
pub use error::NormalOfferError;
pub use identity::{
    NORMAL_OFFER_HAND_CARD_COUNT, NORMAL_OFFER_ROLL_DRAW_COUNT,
    NORMAL_OFFER_RUNTIME_SCHEMA_VERSION, NORMAL_OFFER_SCHEMA_VERSION, NORMAL_OFFER_SKIP_LIMIT,
    NormalOfferRuntime, OPENING_HAND_CARD_KEYS, OfferCardKey, OfferCreationKind, OfferEpoch,
    OfferHand, draw_level_two_roll_samples, roll_normal_level_two_offer,
};
