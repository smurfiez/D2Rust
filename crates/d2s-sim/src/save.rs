//! Controller save/load using the canonical `d2s-model` save envelope/header.
//!
//! `Game::export_save` produces a real `SaveState<SimSavePayload>` whose `SaveStateHeader`
//! carries:
//! - save schema version and the bound content version token (verified
//!   `d2rust.content/1:<hash>` or the explicit synthetic prototype test token);
//! - preserved `SessionId`/`GenerationId`, post-step `Tick` and typed controller
//!   `ui_revision` in `SaveIdentity`;
//! - admitted-but-not-yet-executed canonical `CommandEnvelope`s in emission order;
//! - the canonical session-scoped `CommandLedger` snapshot (global seen `CommandId` history and
//!   per-target-tick `seq` cursors, including executed history);
//! - the generation-scoped `PresentationSlotAllocator` (high-water allocation limit and
//!   tombstone slots).
//!
//! An exhausted per-tick sequence cursor is an explicit unsupported save boundary:
//! `CommandLedger::snapshot()` returns `UnsupportedExhaustedSequence` and we propagate it as
//! [`SaveError::UnsupportedExhaustedSequence`] rather than pretending a reset tick-zero/cursor.
//! Loading an exhausted ledger snapshot is likewise rejected by the canonical model validators.
//! Canonical ledger accounting is stricter than the old synthetic mirror: a synthetic save that
//! omitted seen command history / had an inconsistent `seen_ids` count or a `u32::MAX` cursor
//! with a tiny seen-id list can no longer be constructed or restored; that is intentional and
//! tested as a typed failure without weakening the model validators.
//!
//! Pending envelopes are already covered by the saved ledger. Resuming preserves them directly
//! from the header and never re-records them; their session/generation identities stay valid.
//! Load validation keeps controller semantics beyond model structure: pending target must be the
//! next tick, pending `seq`s must be the exact contiguous suffix below the ledger cursor, pending
//! payloads/UI revisions must be valid for the saved state, and reachable opening/action/RNG
//! shapes are checked. The payload owns phase, rules, hero/foes, pickups, timers, named RNG
//! streams, the immutable offer hand/epoch/skip runtime and bounded skill ranks; the header owns
//! identities, ledger, slots, UI revision and pending commands. Embedded world payloads use
//! schema v3 (v2 migrates explicitly), skill state uses schema v2 (v1 `known` maps migrate to
//! rank 1) and immutable hands / offer runtime carry their own versioned record schemas.
//!
//! Scope honesty: this is a resumable save for the synthetic/verified prototype encounter. The
//! verified slice only fixes initial Sorceress/Act I facts; it does not claim complete Act I or
//! world-replay resumption from the synthetic fixture hero/enemy.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use d2s_content::encounter::EncounterSliceManifest;
use d2s_content::{ContentError, ContentManifest};
use d2s_model::{
    CommandEnvelope, CommandLedger, CommandLedgerSnapshotError, CommandSequenceError,
    ContentVersion, NumericError, PresentationSlotAllocator, SaveIdentity, SaveState,
    SaveStateError, SaveStateHeader, Tick,
};
pub use d2s_model::{ResumeSupport, SaveSchemaVersion};
use serde::{Deserialize, Serialize};

use crate::command::ClientCommand;
use crate::content::{HeroAttributes, VerifiedContent};
use crate::cooldown::Cooldown;
use crate::game::{
    ActionState, Game, GameMode, HeroState, LevelUpOffer, LevelUpState, NORMAL_MODE_SCHEMA_VERSION,
    NORMAL_WORLD_SAVE_SCHEMA_VERSION, NormalFixtureOpening, NormalGameContent, NormalModeState,
    NormalProfileIdentity, PlayState, movement_intent_from_command, normal_action_from_skills,
};
use crate::movement::HeroMovement;
use crate::normal_offers::{
    NormalOfferRuntime, OfferCardApplication, OfferCreationKind, card_application,
    opening_skill_kind,
};
use crate::normal_world::{
    NormalCombatWorld, NormalWorldError, NormalWorldSnapshot, OpeningSkillSelection,
    skill_kind_for_opening,
};
use crate::opening::{
    OpeningSkill, SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT, is_sorceress_opening_skill,
};
use crate::projection::UiRevision;
use crate::projection::normal_life_shown;
use crate::rng::{RngError, RngStreams};
use crate::skill_casts::{SkillKind, SkillRank};
use crate::synthetic::{FoeState, GameTimer, ScenarioError, SyntheticPickup, SyntheticRules};
use crate::timers::TimerQueue;

/// Current canonical save schema version.
pub const SAVE_SCHEMA_VERSION: SaveSchemaVersion = SaveSchemaVersion::CURRENT;

/// Explicit synthetic content version token for the test-mode prototype.
///
/// This token is never a verified build/content identity. It is only accepted by the explicitly
/// synthetic `Game::new`/`Game::load_synthetic_save` path with synthetic data; verified saves use
/// `d2rust.content/1:<manifest content hash>` from `d2s-content`.
pub const SYNTHETIC_CONTENT_VERSION: &str = "d2s-sim-synthetic-prototype/1";

/// Content identity carried by a live controller and exported into the save header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContentIdentity {
    /// Explicitly synthetic prototype test content token.
    SyntheticTestOnly { version: ContentVersion },
    /// Verified `d2s-content` token bound to a manifest content hash plus the initial hero facts
    /// needed to keep export/load symmetric without re-reading the manifest at export time.
    Verified {
        version: ContentVersion,
        attributes: HeroAttributes,
        max_life: u32,
    },
}

impl ContentIdentity {
    pub(crate) fn synthetic_test_only() -> Self {
        Self::SyntheticTestOnly {
            version: ContentVersion::new(SYNTHETIC_CONTENT_VERSION)
                .expect("synthetic content token is non-empty"),
        }
    }

    pub(crate) fn verified(
        version: ContentVersion,
        attributes: HeroAttributes,
        max_life: u32,
    ) -> Self {
        Self::Verified {
            version,
            attributes,
            max_life,
        }
    }

    pub(crate) fn version(&self) -> &ContentVersion {
        match self {
            Self::SyntheticTestOnly { version } | Self::Verified { version, .. } => version,
        }
    }

    pub(crate) fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. })
    }

    pub(crate) fn verified_facts(&self) -> Option<(HeroAttributes, u32)> {
        match self {
            Self::SyntheticTestOnly { .. } => None,
            Self::Verified {
                attributes,
                max_life,
                ..
            } => Some((*attributes, *max_life)),
        }
    }
}

/// Authoritative payload preserved by the prototype save.
///
/// Policy/ledger identity, pending commands, ledger snapshot, slot allocator and UI revision are
/// owned by the canonical `SaveStateHeader`, not duplicated here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimSavePayload {
    pub state: PlayState,
    /// Synthetic prototype rules. Present for synthetic saves (including old v1
    /// saves/round-trips unchanged); `None` for Normal mode, which never
    /// fabricates synthetic combat/cooldown/XP defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<SyntheticRules>,
    pub hero: HeroState,
    pub foes: Vec<FoeState>,
    pub pickups: Vec<SyntheticPickup>,
    pub timers: TimerQueue<GameTimer>,
    pub rng: RngStreams,
    pub opening_pick_pending: bool,
    /// Normal-mode substate (movement pose/facing/stage, verified profile
    /// identity, mana/level/gold/kills). Absent (`None`, omitted from JSON) for
    /// synthetic saves so old payloads stay unchanged; a Normal save carries
    /// no synthetic rules/foes/pickups/timers and serializes typed-unsupported
    /// status/modifiers never as fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<NormalModeState>,
    /// Explicit embedded bounded Normal combat world (v2). Absent for synthetic saves and
    /// legacy movement-only Normal saves so their wire bytes stay identical; present for a
    /// controller with an active [`NormalCombatWorld`]. The snapshot carries the world's
    /// authoritative actors, projectiles, gems, half health, skill state and experience;
    /// controller RNG remains owned once by this payload's `rng`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_world: Option<NormalWorldSave>,
    /// Explicit outer Normal controller payload kind. Emitted (`staged_combat`) for EVERY save
    /// with an active embedded world — including tick 0 and the pending first-hand tick — and
    /// omitted (`None`) for synthetic and genuine legacy movement-only Normal saves so their
    /// wire bytes stay identical. Load validation requires an exact active-world ↔ tag match:
    /// a tag without a world and a world without the tag are both rejected typed, so stripping
    /// `normal_world` alone (or the tag alone, or a forged/unknown tag) cannot silently
    /// downgrade a combat save to the legacy movement-only controller. This is a structural
    /// coherence check between two payload fields, not authentication: removing BOTH the tag
    /// and the world leaves a tick-0/tick-1 saved payload shape that is intentionally
    /// indistinguishable from a genuine legacy movement-only save and is loaded as such.
    /// No new authentication hash exists, so such complete-field stripping is a documented
    /// migration/forensic limit rather than a detected tamper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_payload_kind: Option<NormalPayloadKind>,
}

/// Typed Normal controller payload discriminant (outer controller kind proof, separate from
/// the embedded world's own `schema_version`). Only `StagedCombat` exists today; the enum is
/// versioned by name so future payload kinds are explicit and auditable.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NormalPayloadKind {
    /// Controller owns a bounded staged-fixture Normal combat world (`normal_world` must be
    /// present with schema version 2 and the verified manifest bindings).
    StagedCombat,
}

/// Explicit versioned embedded Normal world payload.
///
/// Current schema version is 3: the embedded world snapshot carries bounded skill ranks and
/// the Normal controller substate carries the versioned offer runtime ledger. Legacy schema 2
/// payloads are migrated in memory during load only when they contain no level-2 ranks, no
/// bounded normal level-up offer and no injected runtime record; the legacy skill `known` map
/// becomes rank 1 through `SkillCastState`'s v1 reader. Other versions fail explicitly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalWorldSave {
    pub schema_version: u32,
    /// Fixture opening plan metadata recorded by the staged constructor. This is
    /// **non-authoritative fixture provenance**, not simulation authority and not a tamper-proof
    /// credential: the world snapshot's skill mask, cooldowns, actors, half health, gems and
    /// progress remain authoritative. Load validation enforces every source-observable
    /// constraint (tick-0 pristine state, tick-1 empty-selection world before/at the opening
    /// hand, canonical three-draw floor, pinned single-skill match, no pending offer for a
    /// pinned fixture) and the loader preserves this marker verbatim without coercing one mode
    /// into another. Once the run has progressed past the opening pick, canonical-first-hand
    /// and pinned-opening states with the same single known skill are observationally
    /// indistinguishable, so a metadata relabel between those two modes cannot be inferred
    /// from authoritative state; it never converts simulation state or re-runs an opening draw.
    pub opening: NormalFixtureOpening,
    pub world: NormalWorldSnapshot,
}

/// Typed save/load errors; version/identity mismatches and unsupported resume fail explicitly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    SchemaVersion {
        found: SaveSchemaVersion,
        expected: SaveSchemaVersion,
    },
    ContentVersion {
        found: ContentVersion,
        expected: ContentVersion,
    },
    UnsupportedResume(ResumeSupport),
    /// Canonical model header structural validation failure (pending identity/coverage/etc.).
    SaveHeader(SaveStateError),
    /// Explicitly unsupported exhausted sequence cursor (canonical `snapshot()` boundary).
    UnsupportedExhaustedSequence {
        target_tick: Tick,
    },
    /// Verified content extraction/validation failure on verified load.
    Content(ContentError),
    /// Canonical safe-integer identity bound failure.
    Identity(NumericError),
    PendingOrder {
        command_id: d2s_model::CommandId,
        expected_seq: u32,
        found_seq: u32,
    },
    PendingTarget {
        command_id: d2s_model::CommandId,
        expected: Tick,
        found: Tick,
    },
    InvalidScenario(ScenarioError),
    Rng(RngError),
    InvalidPayload {
        reason: &'static str,
    },
    /// Embedded bounded Normal world save/restore failure (schema, manifest binding, content
    /// hash/profile mismatch or unreachable world state).
    NormalWorld(NormalWorldError),
}

impl From<NormalWorldError> for SaveError {
    fn from(value: NormalWorldError) -> Self {
        Self::NormalWorld(value)
    }
}

impl From<ScenarioError> for SaveError {
    fn from(value: ScenarioError) -> SaveError {
        SaveError::InvalidScenario(value)
    }
}

impl From<RngError> for SaveError {
    fn from(value: RngError) -> SaveError {
        SaveError::Rng(value)
    }
}

impl From<ContentError> for SaveError {
    fn from(value: ContentError) -> SaveError {
        SaveError::Content(value)
    }
}

impl From<NumericError> for SaveError {
    fn from(value: NumericError) -> SaveError {
        SaveError::Identity(value)
    }
}

impl From<CommandLedgerSnapshotError> for SaveError {
    fn from(error: CommandLedgerSnapshotError) -> Self {
        match error {
            CommandLedgerSnapshotError::UnsupportedExhaustedSequence { target_tick } => {
                Self::UnsupportedExhaustedSequence { target_tick }
            }
        }
    }
}

impl From<SaveStateError> for SaveError {
    fn from(error: SaveStateError) -> Self {
        match error {
            SaveStateError::UnsupportedExhaustedSequence { target_tick } => {
                Self::UnsupportedExhaustedSequence { target_tick }
            }
            other => Self::SaveHeader(other),
        }
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::SchemaVersion { found, expected } => {
                write!(
                    f,
                    "unsupported save schema version {} (expected {})",
                    found.get(),
                    expected.get()
                )
            }
            SaveError::ContentVersion { found, expected } => {
                write!(
                    f,
                    "save content version {:?} does not match {:?}",
                    found.as_str(),
                    expected.as_str()
                )
            }
            SaveError::UnsupportedResume(support) => {
                write!(f, "save is not resumable ({support:?})")
            }
            SaveError::SaveHeader(error) => write!(f, "invalid save header: {error}"),
            SaveError::UnsupportedExhaustedSequence { target_tick } => write!(
                f,
                "unsupported exhausted sequence cursor for tick {}",
                target_tick.get()
            ),
            SaveError::Content(error) => write!(f, "verified content error: {error}"),
            SaveError::Identity(error) => write!(f, "save identity error: {error}"),
            SaveError::PendingOrder {
                command_id,
                expected_seq,
                found_seq,
            } => {
                write!(
                    f,
                    "pending command {} seq {found_seq} breaks order (expected {expected_seq})",
                    command_id.get()
                )
            }
            SaveError::PendingTarget {
                command_id,
                expected,
                found,
            } => {
                write!(
                    f,
                    "pending command {} targets tick {}, expected next tick {}",
                    command_id.get(),
                    found.get(),
                    expected.get()
                )
            }
            SaveError::InvalidScenario(err) => write!(f, "invalid saved scenario: {err}"),
            SaveError::Rng(err) => write!(f, "invalid saved RNG streams: {err}"),
            SaveError::InvalidPayload { reason } => write!(f, "invalid saved payload: {reason}"),
            SaveError::NormalWorld(err) => write!(f, "normal world save error: {err}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Validate that nonempty pending sequence numbers form the exact contiguous suffix ending at
/// `saved_next - 1` for the canonical ledger's per-target-tick cursor `saved_next`.
///
/// Empty pending queues preserve any ledger cursor unchanged (future next seq), never resetting it
/// to zero. Under the canonical model a loaded ledger can never be exhausted (its snapshot/restore
/// rejects `Exhausted`), so `saved_next` is always the available cursor.
fn validate_pending_suffix(pending: &[CommandEnvelope], saved_next: u32) -> Result<(), SaveError> {
    if pending.is_empty() {
        return Ok(());
    }
    let count = pending.len() as u64;
    let next = u64::from(saved_next);
    if count > next {
        return Err(SaveError::InvalidPayload {
            reason: "saved next sequence has no room for pending suffix",
        });
    }
    let expected_first = next - count;
    for (index, env) in pending.iter().enumerate() {
        let expected_u64 = expected_first + index as u64;
        let expected = u32::try_from(expected_u64).map_err(|_| SaveError::InvalidPayload {
            reason: "pending sequence exceeds u32",
        })?;
        if env.seq() != expected {
            return Err(SaveError::PendingOrder {
                command_id: env.id(),
                expected_seq: expected,
                found_seq: env.seq(),
            });
        }
    }
    Ok(())
}

/// Validate saved pickup semantics against the same construction rules in `SyntheticScenario`
/// (`collect_tick` at least the first gameplay tick, positive effect amount, unique ids).
///
/// This deliberately checks only construction-equivalent semantics: it does not invent an
/// unreachable intermediate-state rule beyond what the controller's scenario validation proves.
fn validate_saved_pickups(pickups: &[SyntheticPickup]) -> Result<(), SaveError> {
    let mut pickup_ids = BTreeSet::new();
    for pickup in pickups {
        if !pickup_ids.insert(pickup.id) {
            return Err(SaveError::InvalidPayload {
                reason: "saved pickups contain a duplicate pickup id",
            });
        }
        if pickup.collect_tick < Tick::FIRST {
            return Err(SaveError::InvalidPayload {
                reason: "saved pickup must be due at tick 1 or later",
            });
        }
        let amount = match pickup.effect {
            crate::synthetic::PickupEffect::AddCurrency(amount)
            | crate::synthetic::PickupEffect::AddXp(amount) => amount,
        };
        if amount == 0 {
            return Err(SaveError::InvalidPayload {
                reason: "saved pickup amount must be positive",
            });
        }
    }
    Ok(())
}

/// Validate saved foe ids/health against the construction rules (unique ids and positive bounded
/// health). `Health` invariants are validated separately in `validate_saved_state_shape`.
fn validate_saved_foes(foes: &[FoeState]) -> Result<(), SaveError> {
    let mut foe_ids = BTreeSet::new();
    for foe in foes {
        if !foe_ids.insert(foe.id) {
            return Err(SaveError::InvalidPayload {
                reason: "saved foes contain a duplicate foe id",
            });
        }
        foe.health
            .validate_saved()
            .map_err(|reason| SaveError::InvalidPayload { reason })?;
    }
    Ok(())
}

/// Validate a saved timer entry's semantic payload matching the construction rules in
/// `SyntheticScenario::validate`: due tick at gameplay tick or later, no zero-amount silent
/// effects, representable `due_tick + delay_ticks` for deferred scheduling.
fn validate_saved_timer_entry(
    entry: &crate::timers::TimerEntry<GameTimer>,
) -> Result<(), &'static str> {
    if entry.due < Tick::FIRST {
        return Err("saved timer must be due at tick 1 or later");
    }
    match &entry.payload {
        GameTimer::Record(_) => Ok(()),
        GameTimer::AddCurrency { amount } if *amount == 0 => {
            Err("saved timer amount must be positive")
        }
        GameTimer::AddCurrency { .. } => Ok(()),
        GameTimer::ScheduleDeferred { delay_ticks, .. } => {
            crate::ids::tick_checked_add(entry.due, u64::from(*delay_ticks))
                .map_err(|_| "saved timer due tick + delay overflows")?;
            Ok(())
        }
    }
}

/// Deterministic RNG state reachable at a post-step boundary under the prototype draw schedule:
/// no gameplay draws before the first step (`Tick(0)`); exactly three gameplay draws for the
/// opening first-choice roll at the end of `Tick(1)`; no other current system draws gameplay,
/// item-id or Shattered Light evidence randomness.
fn expected_rng_for_tick(run_seed: u32, tick: Tick) -> Result<RngStreams, RngError> {
    let mut rng = RngStreams::new(run_seed)?;
    if tick != Tick::INITIAL {
        for _ in 0..SORCERESS_TREE_COUNT {
            let _ = rng.draw_gameplay()?;
        }
    }
    Ok(rng)
}

/// Validate that a chosen action is one of the Sorceress opening hand's skills.
fn validate_opening_action(action: &ActionState) -> Result<(), SaveError> {
    if !is_sorceress_opening_skill(action.skill) {
        return Err(SaveError::InvalidPayload {
            reason: "chosen action skill is not a Sorceress opening hand skill",
        });
    }
    action
        .cooldown
        .validate_saved()
        .map_err(|reason| SaveError::InvalidPayload { reason })?;
    Ok(())
}

/// Validate that saved state, opening-pick flag, RNG opening lifecycle, offer/card data and hero
/// action agree with the exact reachable states produced by the controller.
fn validate_saved_state_shape(payload: &SimSavePayload, save_tick: Tick) -> Result<(), SaveError> {
    let state = &payload.state;
    let hero = &payload.hero;
    let opening = payload.opening_pick_pending;

    hero.health
        .validate_saved()
        .map_err(|reason| SaveError::InvalidPayload { reason })?;
    for foe in &payload.foes {
        foe.health
            .validate_saved()
            .map_err(|reason| SaveError::InvalidPayload { reason })?;
    }

    // Legacy synthetic and movement-only Normal saves keep the original exact-three-draw
    // lifecycle check (there is no embedded world to justify any other draw).
    if payload.normal_world.is_none()
        && payload.rng != expected_rng_for_tick(payload.rng.run_seed(), save_tick)?
    {
        return Err(SaveError::InvalidPayload {
            reason: "saved RNG state does not match opening lifecycle draws",
        });
    }

    if let Some(normal) = &payload.normal {
        return validate_saved_normal_state_shape(payload, normal, save_tick);
    }
    if payload.normal_world.is_some() {
        return Err(SaveError::InvalidPayload {
            reason: "normal world payload requires a normal save payload",
        });
    }

    if payload.rules.is_none() {
        return Err(SaveError::InvalidPayload {
            reason: "synthetic save must carry synthetic rules",
        });
    }

    if save_tick == Tick::INITIAL {
        if !matches!(state, PlayState::Playing | PlayState::Paused) {
            return Err(SaveError::InvalidPayload {
                reason: "tick zero must be pre-offer playing or paused",
            });
        }
        if !opening {
            return Err(SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending",
            });
        }
        if hero.action.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "tick zero must not have a chosen action",
            });
        }
        if hero.pending_level_ups != 0 {
            return Err(SaveError::InvalidPayload {
                reason: "tick zero must not have pending level-ups",
            });
        }
        return Ok(());
    }

    if opening {
        return Err(SaveError::InvalidPayload {
            reason: if matches!(state, PlayState::LevelUp(_)) {
                "opening pick pending while already in level-up state"
            } else {
                "opening pick pending after tick zero"
            },
        });
    }

    match state {
        PlayState::Playing | PlayState::Paused => {
            let Some(action) = hero.action.as_ref() else {
                return Err(SaveError::InvalidPayload {
                    reason: "playing or paused after opening without a chosen action",
                });
            };
            validate_opening_action(action)?;
            if save_tick == Tick::FIRST && action.cooldown != Cooldown::ZERO {
                return Err(SaveError::InvalidPayload {
                    reason: "first-tick chosen action cooldown must be zero",
                });
            }
        }
        PlayState::LevelUp(level) => {
            if level.offer_tick != save_tick {
                return Err(SaveError::InvalidPayload {
                    reason: "level-up offer tick does not match saved tick",
                });
            }
            match level.offer {
                LevelUpOffer::OpeningFirstPick => {
                    if save_tick != Tick::FIRST {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening first-pick offer is only reachable at tick 1",
                        });
                    }
                    if hero.action.is_some() {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up has a chosen action already set",
                        });
                    }
                    if level.cards.len() != SORCERESS_TREE_COUNT {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up card count does not match Sorceress trees",
                        });
                    }
                    if level.cards.iter().any(|card| card.level != 1) {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up card level must be 1",
                        });
                    }
                    if level.cards != SORCERESS_OPENING_HAND {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up cards must be the canonical ordered Sorceress hand",
                        });
                    }
                    level
                        .validate_hand_contract()
                        .map_err(|_| SaveError::InvalidPayload {
                            reason: "opening level-up immutable hand identity is invalid",
                        })?;
                    let Some(hand) = level.hand.as_ref() else {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up immutable hand identity is invalid",
                        });
                    };
                    if hand.offer_epoch.get() != 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening offer hand epoch must be 1 without a normal offer ledger",
                        });
                    }
                }
                LevelUpOffer::NormalLevelUp => {
                    return Err(SaveError::InvalidPayload {
                        reason: "normal level-up offer requires an embedded normal world",
                    });
                }
                LevelUpOffer::UnsupportedNonOpeningLevelUp => {
                    if save_tick.get() < 2 {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up is only reachable at tick 2 or later",
                        });
                    }
                    if !level.cards.is_empty() {
                        return Err(SaveError::InvalidPayload {
                            reason: "unsupported non-opening level-up must have an empty hand",
                        });
                    }
                    level
                        .validate_hand_contract()
                        .map_err(|_| SaveError::InvalidPayload {
                            reason: "unsupported non-opening level-up must have an empty hand",
                        })?;
                    let Some(action) = hero.action.as_ref() else {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up before opening action was chosen",
                        });
                    };
                    validate_opening_action(action)?;
                }
            }
        }
    }
    Ok(())
}

/// Strict Normal-slice save shape validation. Rejects mixed synthetic payload
/// fields, invalid normal movement/profile data and unreachable normal states.
///
/// Two explicit schemas share the `normal` payload:
/// - legacy movement-only (`normal_world` absent, schema v1): the original constraints are
///   preserved verbatim so old saves load unchanged;
/// - embedded bounded world (`normal_world` present, [`NORMAL_WORLD_SAVE_SCHEMA_VERSION`]):
///   mirrors must derive from the world snapshot, level/kills/XP/pending/cooldown no longer
///   carry movement-only constants, the offer hand/epoch/skip ledger and bounded skill ranks
///   are validated, and the RNG stream coherence/hand counter is checked instead of the old
///   exact-three-draw formula. Legacy schema v2 world payloads migrate explicitly (see
///   `migrate_legacy_normal_world_payload`).
fn validate_saved_normal_state_shape(
    payload: &SimSavePayload,
    normal: &NormalModeState,
    save_tick: Tick,
) -> Result<(), SaveError> {
    if let Some(world_save) = &payload.normal_world {
        return validate_saved_normal_world_shape(payload, normal, world_save, save_tick);
    }
    normal
        .validate()
        .map_err(|reason| SaveError::InvalidPayload { reason })?;
    if normal.offer_runtime.is_some() {
        return Err(SaveError::InvalidPayload {
            reason: "worldless normal save must not carry an offer runtime ledger",
        });
    }
    // Legacy movement-only reachability constraints (split out of NormalModeState::validate so
    // an embedded progressing world is not forced back to the movement-only constants).
    if normal.level != 1 {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved level must be 1 for this slice",
        });
    }
    if normal.kills != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved kill count must be 0 for this slice",
        });
    }
    if payload.rules.is_some() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic rules",
        });
    }
    if !payload.foes.is_empty() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic foes",
        });
    }
    if !payload.pickups.is_empty() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic pickups",
        });
    }
    if payload.timers != TimerQueue::new() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic timers",
        });
    }
    if save_tick == Tick::INITIAL && normal.movement != HeroMovement::INITIAL {
        return Err(SaveError::InvalidPayload {
            reason: "normal tick zero movement must be the fresh INITIAL pose, east facing and idle stage",
        });
    }
    let hero = &payload.hero;
    if hero.health.max() != normal.profile.max_life {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero maximum life does not match profile",
        });
    }
    if hero.attributes != Some(normal.profile.attributes) {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero attributes do not match profile",
        });
    }
    if hero.currency != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero synthetic cast currency must be 0",
        });
    }
    if hero.xp != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal slice saved hero XP must be 0",
        });
    }
    if hero.pending_level_ups != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal slice saved hero pending level-ups must be 0",
        });
    }
    if payload.opening_pick_pending {
        if save_tick != Tick::INITIAL {
            return Err(SaveError::InvalidPayload {
                reason: "opening pick pending after tick zero",
            });
        }
        if !matches!(payload.state, PlayState::Playing | PlayState::Paused) {
            return Err(SaveError::InvalidPayload {
                reason: "tick zero must be pre-offer playing or paused",
            });
        }
        if hero.action.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "tick zero must not have a chosen action",
            });
        }
        return Ok(());
    }
    if save_tick == Tick::INITIAL {
        return Err(SaveError::InvalidPayload {
            reason: "tick zero must have opening pick pending",
        });
    }
    match &payload.state {
        PlayState::Playing | PlayState::Paused => {
            let Some(action) = hero.action.as_ref() else {
                return Err(SaveError::InvalidPayload {
                    reason: "playing or paused after opening without a chosen action",
                });
            };
            validate_opening_action(action)?;
            if action.cooldown != Cooldown::ZERO {
                return Err(SaveError::InvalidPayload {
                    reason: "normal slice chosen action cooldown must remain zero",
                });
            }
        }
        PlayState::LevelUp(level) => {
            if level.offer != LevelUpOffer::OpeningFirstPick
                || level.offer_tick != Tick::FIRST
                || save_tick != Tick::FIRST
            {
                return Err(SaveError::InvalidPayload {
                    reason: "normal slice only supports the tick-1 opening first-pick offer",
                });
            }
            if hero.action.is_some() {
                return Err(SaveError::InvalidPayload {
                    reason: "opening level-up has a chosen action already set",
                });
            }
            if level.cards != SORCERESS_OPENING_HAND {
                return Err(SaveError::InvalidPayload {
                    reason: "opening level-up cards must be the canonical ordered Sorceress hand",
                });
            }
            level
                .validate_hand_contract()
                .map_err(|_| SaveError::InvalidPayload {
                    reason: "opening level-up immutable hand identity is invalid",
                })?;
            let Some(hand) = level.hand.as_ref() else {
                return Err(SaveError::InvalidPayload {
                    reason: "opening level-up immutable hand identity is invalid",
                });
            };
            if hand.offer_epoch.get() != 1 {
                return Err(SaveError::InvalidPayload {
                    reason: "opening offer hand epoch must be 1 without a normal offer ledger",
                });
            }
        }
    }
    Ok(())
}

/// Validate bounded Normal RNG coherence for the embedded world save.
///
/// The bounded world only consumes the `gameplay` stream (monster/skill/projectile rules);
/// `item_id` never draws and `shattered_light` keeps its constructor one-draw source. The
/// serialized state must equal `seed + draws * 0x6d2b79f5` with no `act_began` history, because
/// no bounded module calls `act_began`. This rejects a tampered/aliased RNG state that would
/// otherwise resume with a duplicated or missing stream position.
fn validate_normal_world_rng(
    rng: &RngStreams,
    tick: Tick,
    opening: NormalFixtureOpening,
) -> Result<(), SaveError> {
    const MULBERRY_STEP: u32 = 0x6d2b_79f5;
    let snapshots = rng.snapshots();
    for snapshot in &snapshots {
        let expected_state = snapshot
            .seed
            .wrapping_add((snapshot.draws as u32).wrapping_mul(MULBERRY_STEP));
        if snapshot.state != expected_state {
            return Err(SaveError::InvalidPayload {
                reason: "normal world saved RNG state does not match its draw count",
            });
        }
    }
    for stream in [rng.gameplay(), rng.item_ids(), rng.shattered_light()] {
        if !stream.act_begins().is_empty() {
            return Err(SaveError::InvalidPayload {
                reason: "normal world saved RNG has unreachable act-begin history",
            });
        }
    }
    let gameplay = &snapshots[0];
    let item_ids = &snapshots[1];
    let shattered = &snapshots[2];
    if item_ids.draws != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal world saved item-id RNG must not have drawn",
        });
    }
    if shattered.draws != 1 {
        return Err(SaveError::InvalidPayload {
            reason: "normal world saved Shattered Light source draw count must be 1",
        });
    }
    if tick == Tick::INITIAL {
        if gameplay.draws != 0 {
            return Err(SaveError::InvalidPayload {
                reason: "normal world tick zero saved gameplay RNG must have zero draws",
            });
        }
    } else if opening == NormalFixtureOpening::CanonicalFirstHand && gameplay.draws < 3 {
        return Err(SaveError::InvalidPayload {
            reason: "normal world after tick zero requires the three opening-hand gameplay draws",
        });
    }
    Ok(())
}

/// Source-derived tick-1 empty-selection world state: the canonical first-hand fixture starts
/// with `OpeningSkillSelection::Empty`, so tick 1's ordered world step cannot cast, create a
/// projectile, spawn a gem, award XP or kill any actor. After that step only the typed opening
/// pick/offer controller state changes. Any other tick-1 embed is unreachable for this fixture.
fn canonical_first_tick_world_is_empty_selection(world: &NormalWorldSnapshot) -> bool {
    world.hero_health.current() > 0
        && world.hero_health.current() == world.hero_health.max()
        && world.projectiles.projectiles().is_empty()
        && world.gems.gem_count() == 0
        && world.experience == crate::pickups::ExperienceProgress::new()
        && world.actors.iter().all(|actor| actor.health().is_alive())
        && SkillKind::ALL
            .iter()
            .all(|kind| world.skills.cooldown(*kind).remaining_units() == 0)
}

/// Authoritative world held opener for a bounded Normal level-2 offer: exactly one known
/// opening skill at rank 1.
fn checked_normal_offer_world_opener(
    world: &NormalWorldSnapshot,
) -> Result<OpeningSkill, SaveError> {
    let mut held = None;
    let mut count = 0_usize;
    for kind in SkillKind::ALL {
        if !world.skills.is_known(kind) {
            continue;
        }
        count += 1;
        held = Some(kind);
    }
    if count != 1 {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer requires the selected opening skill",
        });
    }
    let kind = held.expect("one known skill");
    let opening = match kind {
        SkillKind::FireBolt => OpeningSkill::FireBolt,
        SkillKind::ChargedBolt => OpeningSkill::ChargedBolt,
        SkillKind::IceBolt => OpeningSkill::IceBolt,
    };
    if world.skills.rank_of_skill(kind) != Some(SkillRank::LEVEL_ONE) {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer requires held opening skill at level one",
        });
    }
    Ok(opening)
}

fn validate_opening_offer_ledger(
    level: &LevelUpState,
    runtime: &NormalOfferRuntime,
) -> Result<(), SaveError> {
    level
        .validate_hand_contract()
        .map_err(|_| SaveError::InvalidPayload {
            reason: "opening level-up immutable hand identity is invalid",
        })?;
    let Some(hand) = level.hand.as_ref() else {
        return Err(SaveError::InvalidPayload {
            reason: "opening level-up immutable hand identity is invalid",
        });
    };
    if hand.offer_epoch.get() != 1 {
        return Err(SaveError::InvalidPayload {
            reason: "opening offer hand epoch must be 1",
        });
    }
    runtime
        .validate_open_hand(hand)
        .map_err(|_| SaveError::InvalidPayload {
            reason: "opening offer hand epoch does not match offer ledger",
        })
}

fn validate_normal_level_two_offer(
    level: &LevelUpState,
    world: &NormalWorldSnapshot,
    runtime: &NormalOfferRuntime,
    rng: &RngStreams,
) -> Result<(), SaveError> {
    if !level.cards.is_empty() {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer must not carry opening card entries",
        });
    }
    let Some(hand) = level.hand.as_ref() else {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer is missing immutable hand identity",
        });
    };
    if hand.creation != OfferCreationKind::NormalLevelUp {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer hand creation kind mismatch",
        });
    }
    if hand.opened_tick != level.offer_tick {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer hand opened tick mismatch",
        });
    }
    hand.validate_structure()
        .map_err(|_| SaveError::InvalidPayload {
            reason: "normal level-up offer hand identity is invalid",
        })?;
    let Some(opener) = hand.opener else {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer is missing immutable hand identity",
        });
    };
    let world_opener = checked_normal_offer_world_opener(world)?;
    if opener != world_opener {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up hand opener does not match embedded world selection",
        });
    }
    runtime
        .validate_open_hand(hand)
        .map_err(|_| SaveError::InvalidPayload {
            reason: "normal level-up offer hand epoch does not match offer ledger",
        })?;
    // Semantic cross-field binding: the persisted ten raw roll samples must be exactly the
    // canonical trailing ten draws of the saved named gameplay stream at its saved counter
    // (the offer froze the modal at the draw endpoint; no later gameplay draw is reachable).
    // Standalone hand structure alone is never sufficient for a persisted save.
    hand.validate_gameplay_stream_binding(rng)
        .map_err(|_| SaveError::InvalidPayload {
            reason: "normal level-up offer hand raw samples do not match the saved gameplay RNG stream",
        })?;
    if world.experience.level() < 2
        || world.experience.pending_level_ups() + 1 > world.experience.level() - 1
    {
        return Err(SaveError::InvalidPayload {
            reason: "normal level-up offer requires one consumed world pending level-up",
        });
    }
    Ok(())
}

/// Strict validation of an embedded bounded Normal world save (current schema v3; legacy v2
/// payloads are migrated first): snapshot structure, profile identity, every
/// legacy/presentation mirror derived from the world, opening marker and state reachability,
/// immutable offer hand/epoch/skip ledger, bounded skill ranks, tick-zero pristine state and RNG
/// coherence.
fn validate_saved_normal_world_shape(
    payload: &SimSavePayload,
    normal: &NormalModeState,
    world_save: &NormalWorldSave,
    save_tick: Tick,
) -> Result<(), SaveError> {
    if world_save.schema_version != NORMAL_WORLD_SAVE_SCHEMA_VERSION {
        return Err(SaveError::InvalidPayload {
            reason: "unsupported embedded normal world save schema version",
        });
    }
    if normal.schema_version != NORMAL_MODE_SCHEMA_VERSION {
        return Err(SaveError::InvalidPayload {
            reason: "unsupported normal mode schema version",
        });
    }
    if world_save.world.skills.decoded_from_legacy_v1() {
        return Err(SaveError::InvalidPayload {
            reason: "normal world save schema 3 requires nested skill schema 2",
        });
    }
    let Some(offer_runtime) = normal.offer_runtime.as_ref() else {
        return Err(SaveError::InvalidPayload {
            reason: "normal world save requires explicit offer runtime ledger",
        });
    };
    offer_runtime
        .validate()
        .map_err(|_| SaveError::InvalidPayload {
            reason: "normal saved offer runtime is invalid",
        })?;
    if save_tick == Tick::INITIAL && offer_runtime.next_offer_epoch.get() != 1 {
        return Err(SaveError::InvalidPayload {
            reason: "normal world tick zero must start at offer epoch 1",
        });
    }
    if payload.rules.is_some() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic rules",
        });
    }
    if !payload.foes.is_empty() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic foes",
        });
    }
    if !payload.pickups.is_empty() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic pickups",
        });
    }
    if payload.timers != TimerQueue::new() {
        return Err(SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic timers",
        });
    }
    normal
        .profile
        .validate_canonical()
        .map_err(|reason| SaveError::InvalidPayload { reason })?;
    if normal.mana_max != normal.profile.max_mana {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved mana maximum does not match profile",
        });
    }
    if normal.mana_current != normal.mana_max {
        return Err(SaveError::InvalidPayload {
            reason: "normal slice keeps full mana (no ordinary cast spend)",
        });
    }
    if normal.run_gold != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal world saved run gold must be 0 (no verified gold source)",
        });
    }
    normal
        .movement
        .validate()
        .map_err(|_| SaveError::InvalidPayload {
            reason: "normal saved hero movement state is invalid",
        })?;
    if save_tick == Tick::INITIAL && normal.movement != HeroMovement::INITIAL {
        return Err(SaveError::InvalidPayload {
            reason: "normal tick zero movement must be the fresh INITIAL pose, east facing and idle stage",
        });
    }
    let hero = &payload.hero;
    if hero.attributes != Some(normal.profile.attributes) {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero attributes do not match profile",
        });
    }
    if hero.currency != 0 {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero synthetic cast currency must be 0",
        });
    }

    let world = &world_save.world;
    world.validate_structure()?;
    if world.profile != normal.profile {
        return Err(SaveError::InvalidPayload {
            reason: "saved normal world profile does not match verified content",
        });
    }
    let shown = normal_life_shown(world.hero_health.current(), world.hero_health.max());
    if hero.health.current() != shown.current || hero.health.max() != shown.max {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero life projection does not match embedded world half health",
        });
    }
    let total_xp =
        u32::try_from(world.experience.total_xp()).map_err(|_| SaveError::InvalidPayload {
            reason: "normal world XP projection exceeds u32",
        })?;
    if hero.xp != total_xp {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero XP projection does not match embedded world progress",
        });
    }
    if hero.pending_level_ups != world.experience.pending_level_ups() {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero pending level-ups do not match embedded world progress",
        });
    }
    if normal.level != world.experience.level() {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved level does not match embedded world progress",
        });
    }
    let dead_actors = world
        .actors
        .iter()
        .filter(|actor| !actor.health().is_alive())
        .count();
    let dead_actors = u32::try_from(dead_actors).map_err(|_| SaveError::InvalidPayload {
        reason: "normal world kill projection exceeds u32",
    })?;
    if normal.kills != dead_actors {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved kill count does not match embedded world actors",
        });
    }
    let derived_action =
        normal_action_from_skills(&world.skills).map_err(|reason| SaveError::InvalidPayload {
            reason: match reason {
                "normal world has more than one known opening skill" => {
                    "normal saved hero action has more than one known opening skill"
                }
                _ => "normal saved embedded world skill selection is invalid",
            },
        })?;
    if hero.action != derived_action {
        return Err(SaveError::InvalidPayload {
            reason: "normal saved hero action does not match embedded world skill state",
        });
    }
    let known_count = SkillKind::ALL
        .iter()
        .filter(|kind| world.skills.is_known(**kind))
        .count();

    if save_tick == Tick::INITIAL {
        if world.hero_health.current() != world.hero_health.max() {
            return Err(SaveError::InvalidPayload {
                reason: "normal world tick zero must start at full hero half health",
            });
        }
        if !world.projectiles.projectiles().is_empty() || world.gems.gem_count() != 0 {
            return Err(SaveError::InvalidPayload {
                reason: "normal world tick zero must not contain projectiles or gems",
            });
        }
        if world.experience != crate::pickups::ExperienceProgress::new() {
            return Err(SaveError::InvalidPayload {
                reason: "normal world tick zero must start at fresh experience progress",
            });
        }
        for kind in SkillKind::ALL {
            if world.skills.cooldown(kind).remaining_units() != 0 {
                return Err(SaveError::InvalidPayload {
                    reason: "normal world tick zero must start with zero cooldowns",
                });
            }
        }
        for actor in &world.actors {
            if actor.cooldown_units() != 0
                || actor.action_clock_units() != 0
                || actor.chilled_for_units() != 0
                || !actor.mode().is_normal()
                || actor.health().current() != actor.health().max()
            {
                return Err(SaveError::InvalidPayload {
                    reason: "normal world tick zero actors must be at fresh spawn state",
                });
            }
        }
    }

    validate_normal_world_rng(&payload.rng, save_tick, world_save.opening)?;

    // Authoritative dead-world lifecycle: the real world half health is the authority (mirror
    // agreement was already checked above). A dead hero is offered no modal of any kind
    // (opening first hand or unsupported non-opening offer, even with empty cards) and the
    // dead stopped world is only reachable as `Playing` (no pause/resume death panel).
    if world.hero_health.current() == 0 {
        match &payload.state {
            PlayState::Playing => {}
            PlayState::Paused => {
                return Err(SaveError::InvalidPayload {
                    reason: "dead normal world cannot be paused (only frozen Playing is reachable)",
                });
            }
            PlayState::LevelUp(_) => {
                return Err(SaveError::InvalidPayload {
                    reason: "dead normal world cannot hold a level-up offer",
                });
            }
        }
    }

    match (world_save.opening, payload.opening_pick_pending) {
        (NormalFixtureOpening::CanonicalFirstHand, true) => {
            // Only tick 0 before the first offer is reachable with the opening pick still
            // pending. (The canonical tick-1 world step runs with no known skill, so no
            // monster event frame can complete a hit or kill; a dead tick-one hero with a
            // pending hand is not a reachable source state.)
            if save_tick != Tick::INITIAL {
                return Err(SaveError::InvalidPayload {
                    reason: "opening pick pending after tick zero",
                });
            }
            if !matches!(payload.state, PlayState::Playing | PlayState::Paused) {
                return Err(SaveError::InvalidPayload {
                    reason: "tick zero must be pre-offer playing or paused",
                });
            }
            if known_count != 0 || hero.action.is_some() {
                return Err(SaveError::InvalidPayload {
                    reason: "tick zero must not have a chosen action",
                });
            }
        }
        (NormalFixtureOpening::CanonicalFirstHand, false) => {
            if save_tick == Tick::INITIAL {
                return Err(SaveError::InvalidPayload {
                    reason: "tick zero must have opening pick pending",
                });
            }
            match &payload.state {
                PlayState::Playing | PlayState::Paused => {
                    if known_count != 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "playing or paused after opening requires one chosen opening skill",
                        });
                    }
                    if offer_runtime.next_offer_epoch.get() < 2 {
                        return Err(SaveError::InvalidPayload {
                            reason: "canonical first-hand save must preserve the opening offer epoch history",
                        });
                    }
                    if save_tick == Tick::FIRST {
                        // The pick happened between ticks: tick 1's world step ran with the
                        // explicit Empty selection, then only the typed selection transition
                        // replaced the skill state (zero cooldown, no projectile/gem/XP/kill).
                        if !canonical_first_tick_world_is_empty_selection(world) {
                            return Err(SaveError::InvalidPayload {
                                reason: "canonical first-hand tick one save must preserve the unstepped empty-selection world state",
                            });
                        }
                    }
                }
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick => {
                    if world.hero_health.current() == 0 {
                        return Err(SaveError::InvalidPayload {
                            reason: "dead normal world cannot hold a level-up offer",
                        });
                    }
                    if save_tick != Tick::FIRST || level.offer_tick != Tick::FIRST {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening first-pick offer is only reachable at tick 1",
                        });
                    }
                    if known_count != 0 || hero.action.is_some() {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up has a chosen action already set",
                        });
                    }
                    if level.cards != SORCERESS_OPENING_HAND {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening level-up cards must be the canonical ordered Sorceress hand",
                        });
                    }
                    if !canonical_first_tick_world_is_empty_selection(world) {
                        return Err(SaveError::InvalidPayload {
                            reason: "opening first-pick offer must preserve the unstepped empty-selection world state",
                        });
                    }
                    validate_opening_offer_ledger(level, offer_runtime)?;
                }
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                    if level.offer_tick != save_tick {
                        return Err(SaveError::InvalidPayload {
                            reason: "normal level-up offer tick does not match saved tick",
                        });
                    }
                    validate_normal_level_two_offer(level, world, offer_runtime, &payload.rng)?;
                    if known_count != 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "normal level-up offer requires the selected opening skill",
                        });
                    }
                }
                PlayState::LevelUp(level) => {
                    if save_tick == Tick::INITIAL || level.offer_tick != save_tick {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up offer tick must match saved tick after tick zero",
                        });
                    }
                    if !level.cards.is_empty() {
                        return Err(SaveError::InvalidPayload {
                            reason: "unsupported non-opening level-up must have an empty hand",
                        });
                    }
                    level
                        .validate_hand_contract()
                        .map_err(|_| SaveError::InvalidPayload {
                            reason: "unsupported non-opening level-up must have an empty hand",
                        })?;
                    if world.experience.pending_level_ups() == 0 {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up requires pending world level-ups",
                        });
                    }
                    if known_count != 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up requires the selected opening skill",
                        });
                    }
                    if offer_runtime.next_offer_epoch.get() < 2 {
                        return Err(SaveError::InvalidPayload {
                            reason: "canonical first-hand save must preserve the opening offer epoch history",
                        });
                    }
                }
            }
        }
        (NormalFixtureOpening::PinnedOpeningSkill(skill), true) => {
            let _ = skill;
            return Err(SaveError::InvalidPayload {
                reason: "pinned opening fixture cannot have an opening pick pending",
            });
        }
        (NormalFixtureOpening::PinnedOpeningSkill(skill), false) => {
            let expected = skill_kind_for_opening(skill);
            let selected = OpeningSkillSelection::Opening(skill).initial_skill_state();
            for kind in SkillKind::ALL {
                if world.skills.is_known(kind) != (kind == expected)
                    || world.skills.is_known(kind) != selected.is_known(kind)
                {
                    return Err(SaveError::InvalidPayload {
                        reason: "pinned opening skill does not match embedded world selection",
                    });
                }
            }
            if save_tick == Tick::FIRST && world.skills.cooldown(expected).remaining_units() == 0 {
                // At tick 1 the pinned skill was known for the whole ordered world step, so
                // its skill phase ran: the cooldown either decremented below zero on a miss or
                // reset to verified recharge minus at most one tick of carry on a cast. Zero
                // is not reachable for any verified opening recharge, so a canonical tick-1
                // post-pick snapshot cannot be relabelled as a pinned fixture at the same tick.
                return Err(SaveError::InvalidPayload {
                    reason: "pinned opening tick one must reflect the selected skill world step (nonzero cooldown)",
                });
            }
            match &payload.state {
                PlayState::Playing | PlayState::Paused => {}
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick => {
                    return Err(SaveError::InvalidPayload {
                        reason: "pinned opening fixture cannot offer the opening first pick",
                    });
                }
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                    if level.offer_tick != save_tick {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up offer tick must match saved tick",
                        });
                    }
                    validate_normal_level_two_offer(level, world, offer_runtime, &payload.rng)?;
                }
                PlayState::LevelUp(level) => {
                    if level.offer_tick != save_tick {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up offer tick must match saved tick",
                        });
                    }
                    if !level.cards.is_empty() {
                        return Err(SaveError::InvalidPayload {
                            reason: "unsupported non-opening level-up must have an empty hand",
                        });
                    }
                    level
                        .validate_hand_contract()
                        .map_err(|_| SaveError::InvalidPayload {
                            reason: "unsupported non-opening level-up must have an empty hand",
                        })?;
                    if world.experience.pending_level_ups() == 0 {
                        return Err(SaveError::InvalidPayload {
                            reason: "non-opening level-up requires pending world level-ups",
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

/// Build the canonical header, explicitly propagating the ledger snapshot boundary first.
fn build_header(game: &Game, pending: Vec<CommandEnvelope>) -> Result<SaveStateHeader, SaveError> {
    // Explicit exhausted-cursor boundary: never hide a non-snapshottable ledger as tick-zero or a
    // reset cursor. `SaveStateHeader::new` repeats this check; failing here surfaces the canonical
    // `CommandLedgerSnapshotError` directly.
    game.ledger.snapshot()?;
    let identity = SaveIdentity::new(
        game.session_id,
        game.generation_id,
        game.tick,
        game.ui_revision.get(),
    )?;
    SaveStateHeader::new(
        SAVE_SCHEMA_VERSION,
        game.content.version().clone(),
        identity,
        ResumeSupport::Resumable,
        pending,
        game.ledger.clone(),
        game.presentation_slots.clone(),
    )
    .map_err(SaveError::from)
}

fn check_schema_and_resume(header: &SaveStateHeader) -> Result<(), SaveError> {
    header
        .validate_schema_version()
        .map_err(|error| SaveError::SchemaVersion {
            found: error.found,
            expected: error.expected,
        })?;
    let support = header.resume_support();
    if !support.is_resumable() {
        return Err(SaveError::UnsupportedResume(support));
    }
    Ok(())
}

/// Content-identity expectation applied while validating a save payload.
enum SaveContentCheck<'a> {
    /// Explicit synthetic prototype save: must not carry verified content attributes.
    Synthetic,
    /// Verified load against a validated `d2s-content` manifest: hero attributes/life must match.
    Verified(&'a VerifiedContent),
    /// Export from a verified controller: payload must match the verified facts bound to the
    /// controller's content identity.
    VerifiedShape {
        attributes: HeroAttributes,
        max_life: u32,
    },
    /// Normal-mode save: payload must carry the validated Normal profile and
    /// matching base content version, with no synthetic payload mixing.
    Normal(&'a NormalProfileIdentity),
}

/// Validate all load/export invariants shared by `load_*_save` and `export_save` so export can
/// never produce a state its loader rejects.
fn validate_payload_for_save(
    header: &SaveStateHeader,
    payload: &SimSavePayload,
    content: SaveContentCheck<'_>,
) -> Result<(), SaveError> {
    let session = header.session();
    let generation = header.generation();
    let tick = header.tick();
    if header.presentation_slots().generation() != generation {
        return Err(SaveError::InvalidPayload {
            reason: "saved presentation slot allocator generation does not match save generation",
        });
    }
    let ledger = header.command_ledger();
    if ledger.session() != session {
        return Err(SaveError::InvalidPayload {
            reason: "saved command ledger session does not match save session",
        });
    }
    let pending = header.pending_commands();
    // A settled `Tick(MAX_SAFE_INTEGER)` is a valid saved boundary; there is no next tick and no
    // pending future command can target one. Do not invent a wrapped target or require an
    // unreachable next tick construction. Legal recorded ledger history stays preserved.
    let next_tick = tick.checked_next().ok();

    // Semantic pending-envelope checks beyond canonical structural header validation.
    // (Header already validated session/generation/unique id/unique (tick,seq)/ledger coverage.)
    for env in pending {
        if env.session() != session {
            return Err(SaveError::SaveHeader(
                SaveStateError::PendingSessionMismatch {
                    command_id: env.id(),
                },
            ));
        }
        if env.generation() != generation {
            return Err(SaveError::SaveHeader(
                SaveStateError::PendingGenerationMismatch {
                    command_id: env.id(),
                },
            ));
        }
        match next_tick {
            Some(expected) => {
                if env.target_tick() != expected {
                    return Err(SaveError::PendingTarget {
                        command_id: env.id(),
                        expected,
                        found: env.target_tick(),
                    });
                }
            }
            None => {
                return Err(SaveError::InvalidPayload {
                    reason: "pending command cannot target a tick beyond MAX_SAFE_INTEGER",
                });
            }
        }
    }
    if let Some(next_tick) = next_tick {
        // The canonical ledger cursor for the next target tick; an exhausted cursor is not
        // representable in a validated save header, but map the canonical error explicitly.
        let next_cursor = match ledger.next_expected_seq(next_tick) {
            Ok(next) => next,
            Err(CommandSequenceError::SequenceOverflow { target_tick }) => {
                return Err(SaveError::UnsupportedExhaustedSequence { target_tick });
            }
            Err(_) => {
                return Err(SaveError::InvalidPayload {
                    reason: "saved command ledger cursor is invalid for next tick",
                });
            }
        };
        validate_pending_suffix(pending, next_cursor)?;
    }

    match (&payload.normal, &content) {
        (Some(_), SaveContentCheck::Normal(_)) => {}
        (Some(_), _) => {
            return Err(SaveError::InvalidPayload {
                reason: "normal save payload requires normal save loader/context",
            });
        }
        (None, SaveContentCheck::Normal(_)) => {
            return Err(SaveError::InvalidPayload {
                reason: "normal save loader requires a normal save payload",
            });
        }
        (None, _) => {}
    }

    // Explicit outer controller-kind coherence: an embedded bounded world requires the staged
    // combat discriminant, and the discriminant requires the embedded world. A save with only
    // the world stripped, only the kind removed/forged/null, or a kind without a world is
    // rejected typed (never a movement-only downgrade or synthetic default). This is not an
    // authentication hash: stripping BOTH the tag and the world at tick 0/1 produces a payload
    // byte-shape identical to a genuine legacy movement-only save, which intentionally loads
    // as legacy movement-only; that limit is documented rather than claimed as detection.
    match (&payload.normal_world, payload.normal_payload_kind) {
        (Some(_), Some(NormalPayloadKind::StagedCombat)) => {}
        (Some(_), None) => {
            return Err(SaveError::InvalidPayload {
                reason: "embedded normal world payload requires explicit normal_payload_kind staged_combat",
            });
        }
        (None, Some(NormalPayloadKind::StagedCombat)) => {
            return Err(SaveError::InvalidPayload {
                reason: "normal_payload_kind staged_combat requires an embedded normal world payload",
            });
        }
        (None, None) => {}
    }

    payload.rng.validate_saved()?;
    validate_saved_state_shape(payload, tick)?;

    // Verified/synthetic content consistency of the payload.
    match content {
        SaveContentCheck::Verified(verified) => {
            if payload.hero.attributes != Some(verified.attributes()) {
                return Err(SaveError::InvalidPayload {
                    reason: "saved hero attributes do not match verified content",
                });
            }
            if payload.hero.health.max() != verified.max_life() {
                return Err(SaveError::InvalidPayload {
                    reason: "saved hero maximum life does not match verified content",
                });
            }
        }
        SaveContentCheck::Synthetic => {
            if payload.hero.attributes.is_some() {
                return Err(SaveError::InvalidPayload {
                    reason: "synthetic save must not carry verified content attributes",
                });
            }
        }
        SaveContentCheck::VerifiedShape {
            attributes,
            max_life,
        } => {
            if payload.hero.attributes != Some(attributes) {
                return Err(SaveError::InvalidPayload {
                    reason: "saved hero attributes do not match verified content",
                });
            }
            if payload.hero.health.max() != max_life {
                return Err(SaveError::InvalidPayload {
                    reason: "saved hero maximum life does not match verified content",
                });
            }
        }
        SaveContentCheck::Normal(profile) => {
            if header.content_version() != &profile.base_content_version {
                return Err(SaveError::ContentVersion {
                    found: header.content_version().clone(),
                    expected: profile.base_content_version.clone(),
                });
            }
            let Some(normal) = payload.normal.as_ref() else {
                return Err(SaveError::InvalidPayload {
                    reason: "normal content context requires a normal payload",
                });
            };
            if normal.profile != *profile {
                return Err(SaveError::InvalidPayload {
                    reason: "saved normal profile does not match verified content",
                });
            }
            if payload.hero.attributes != Some(profile.attributes) {
                return Err(SaveError::InvalidPayload {
                    reason: "saved hero attributes do not match verified content",
                });
            }
            if payload.normal_world.is_none() && payload.hero.health.max() != profile.max_life {
                return Err(SaveError::InvalidPayload {
                    reason: "saved hero maximum life does not match verified content",
                });
            }
        }
    }

    // Validate pending payloads against the saved state, controller UI revision and
    // at-most-one card-pick intent policy.
    //
    // UI revision invariant: `UiRevision` starts at 1 and only increases when the visible UI
    // screen changes (tick timed HUD, modal offer/pick, pause/resume). A Normal movement
    // command is admitted only while `Playing` and its optional `expected_ui_revision` must
    // equal the current revision at admission (`Game::apply_commands` rejects stale/future
    // guards). The admitted envelope is immutable admission history: pause/resume may later
    // bump the controller revision before the command executes for the same target tick, so a
    // pending Normal movement guard is validated as `1 <= expected <= saved ui_revision`
    // (never a future guard, never a reset/drop). Execution uses the already-admitted intent
    // and never rechecks the historical guard; new commands admitted after resume must match
    // the newer current revision. Synthetic pending picks keep the original exact-equality
    // contract because their opening modal UI cannot advance while the pick is pending.
    let mut pick_count = 0usize;
    for env in pending {
        let normal_pending_movement = payload.normal.is_some()
            && matches!(
                env.payload(),
                ClientCommand::MoveDirection { .. }
                    | ClientCommand::MoveAnalog { .. }
                    | ClientCommand::WalkTo { .. }
                    | ClientCommand::StopMovement
            );
        if let Some(expected_revision) = env.expected_ui_revision() {
            if normal_pending_movement {
                if expected_revision < UiRevision::INITIAL.get() {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending normal movement expected_ui_revision predates the initial ui revision",
                    });
                }
                if expected_revision > header.ui_revision() {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending normal movement expected_ui_revision is newer than saved ui_revision",
                    });
                }
            } else if expected_revision != header.ui_revision() {
                return Err(SaveError::InvalidPayload {
                    reason: "pending command expected_ui_revision does not match saved ui_revision",
                });
            }
        }
        match env.payload() {
            ClientCommand::PickCard { index } => match &payload.state {
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick => {
                    if usize::from(*index) >= level.cards.len() {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending pick index is outside saved offer",
                        });
                    }
                    pick_count += 1;
                    if pick_count > 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "more than one card pick pending for the same target tick",
                        });
                    }
                }
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                    let Some(hand) = level.hand.as_ref() else {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending pick targets an invalid normal offer hand",
                        });
                    };
                    if usize::from(*index) >= hand.len() {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending pick index is outside saved offer",
                        });
                    }
                    let Some(opener) = hand.opener else {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending pick targets an invalid normal offer hand",
                        });
                    };
                    let Some(normal_world) = payload.normal_world.as_ref() else {
                        return Err(SaveError::InvalidPayload {
                            reason: "normal level-up offer requires an embedded normal world",
                        });
                    };
                    let world = &normal_world.world;
                    if checked_normal_offer_world_opener(world).ok() != Some(opener) {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending pick normal offer opener does not match embedded world selection",
                        });
                    }
                    let held_rank = world.skills.rank_of_skill(opening_skill_kind(opener));
                    match card_application(
                        opener,
                        hand.offered_card_keys[usize::from(*index)],
                        held_rank,
                    ) {
                        Ok(OfferCardApplication::SupportedHeldSkillLevelTwo { .. }) => {}
                        _ => {
                            return Err(SaveError::InvalidPayload {
                                reason: "pending pick targets an unsupported normal offer card",
                            });
                        }
                    }
                    pick_count += 1;
                    if pick_count > 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "more than one card pick pending for the same target tick",
                        });
                    }
                }
                _ => {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending pick outside opening level-up state",
                    });
                }
            },
            ClientCommand::SkipCards => match &payload.state {
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                    let Some(runtime) = payload
                        .normal
                        .as_ref()
                        .and_then(|normal| normal.offer_runtime.as_ref())
                    else {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending skip requires an explicit offer runtime ledger",
                        });
                    };
                    if runtime.skip_remaining == 0 {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending skip with exhausted normal offer skip counter",
                        });
                    }
                    pick_count += 1;
                    if pick_count > 1 {
                        return Err(SaveError::InvalidPayload {
                            reason: "more than one card pick pending for the same target tick",
                        });
                    }
                }
                _ => {
                    return Err(SaveError::InvalidPayload {
                        reason: "unsupported command in pending save queue",
                    });
                }
            },
            ClientCommand::RerollCards | ClientCommand::BanishCard { .. } => {
                return Err(SaveError::InvalidPayload {
                    reason: "unsupported command in pending save queue",
                });
            }
            ClientCommand::MoveDirection { .. }
            | ClientCommand::MoveAnalog { .. }
            | ClientCommand::WalkTo { .. }
            | ClientCommand::StopMovement => {
                if payload.normal.is_none() {
                    return Err(SaveError::InvalidPayload {
                        reason: "movement command in synthetic pending save queue",
                    });
                }
                if !matches!(payload.state, PlayState::Playing | PlayState::Paused) {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending movement command outside normal playing or paused state",
                    });
                }
                if !payload.hero.health.is_alive() {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending movement command on dead normal hero",
                    });
                }
                if let Some(Err(_)) = movement_intent_from_command(env.payload()) {
                    return Err(SaveError::InvalidPayload {
                        reason: "invalid movement command in pending save queue",
                    });
                }
            }
        }
    }

    // Validate payload rules/timers/pickups/foes with construction-equivalent semantics.
    if let Some(rules) = &payload.rules {
        rules.validate()?;
    }
    payload
        .timers
        .validate_saved_with(validate_saved_timer_entry)
        .map_err(|reason| SaveError::InvalidPayload { reason })?;
    validate_saved_foes(&payload.foes)?;
    validate_saved_pickups(&payload.pickups)?;
    Ok(())
}

fn restore_game(
    header: SaveStateHeader,
    payload: SimSavePayload,
    verified: Option<&VerifiedContent>,
) -> Result<Game, SaveError> {
    let session = header.session();
    let generation = header.generation();
    let tick = header.tick();
    let ui_revision = UiRevision::new(header.ui_revision())?;
    let presentation_slots: PresentationSlotAllocator = header.presentation_slots().clone();
    let ledger: CommandLedger = header.command_ledger().clone();
    let pending: Vec<CommandEnvelope> = header.pending_commands().to_vec();
    let content_check = match verified {
        Some(verified) => SaveContentCheck::Verified(verified),
        None => SaveContentCheck::Synthetic,
    };
    validate_payload_for_save(&header, &payload, content_check)?;

    let mut foes = BTreeMap::new();
    for foe in payload.foes {
        foes.insert(foe.id, foe);
    }
    let mut pickups = BTreeMap::new();
    for pickup in payload.pickups {
        pickups.insert(pickup.id, pickup);
    }
    let content = match verified {
        Some(verified) => ContentIdentity::verified(
            verified.content_version().clone(),
            verified.attributes(),
            verified.max_life(),
        ),
        None => ContentIdentity::synthetic_test_only(),
    };
    let mut commands = std::collections::VecDeque::new();
    for env in pending {
        commands.push_back(env);
    }
    let Some(rules) = payload.rules else {
        return Err(SaveError::InvalidPayload {
            reason: "synthetic save must carry synthetic rules",
        });
    };
    Ok(Game {
        session_id: session,
        generation_id: generation,
        tick,
        state: payload.state,
        rules,
        hero: payload.hero,
        foes,
        pickups,
        timers: payload.timers,
        rng: payload.rng,
        ui_revision,
        opening_pick_pending: payload.opening_pick_pending,
        commands,
        ledger,
        presentation_slots,
        content,
        mode: GameMode::Synthetic,
        normal_world: None,
        normal_content: None,
        normal_fixture: None,
    })
}

/// Restore a validated legacy movement-only Normal save with its verified profile identity.
fn restore_normal_game(
    header: SaveStateHeader,
    payload: SimSavePayload,
    expected: &NormalProfileIdentity,
) -> Result<Game, SaveError> {
    let session = header.session();
    let generation = header.generation();
    let tick = header.tick();
    let ui_revision = UiRevision::new(header.ui_revision())?;
    let presentation_slots: PresentationSlotAllocator = header.presentation_slots().clone();
    let ledger: CommandLedger = header.command_ledger().clone();
    let pending: Vec<CommandEnvelope> = header.pending_commands().to_vec();
    validate_payload_for_save(&header, &payload, SaveContentCheck::Normal(expected))?;

    let Some(normal) = payload.normal else {
        return Err(SaveError::InvalidPayload {
            reason: "normal save loader requires a normal save payload",
        });
    };
    if payload.normal_world.is_some() {
        return Err(SaveError::InvalidPayload {
            reason: "normal world save requires load_normal_staged_save with the verified encounter manifest",
        });
    }
    let content = ContentIdentity::verified(
        expected.base_content_version.clone(),
        expected.attributes,
        expected.max_life,
    );
    let mut commands = std::collections::VecDeque::new();
    for env in pending {
        commands.push_back(env);
    }
    Ok(Game {
        session_id: session,
        generation_id: generation,
        tick,
        state: payload.state,
        // Normal mode never consults synthetic rules; see export_save (rules omit).
        rules: SyntheticRules::default(),
        hero: payload.hero,
        foes: BTreeMap::new(),
        pickups: BTreeMap::new(),
        timers: payload.timers,
        rng: payload.rng,
        ui_revision,
        opening_pick_pending: payload.opening_pick_pending,
        commands,
        ledger,
        presentation_slots,
        content,
        mode: GameMode::Normal(normal),
        normal_world: None,
        normal_content: None,
        normal_fixture: None,
    })
}

/// Migrate a legacy schema-v2 embedded Normal world payload to the current schema:
/// - a legacy payload must not carry the new offer runtime (half-mix rejected);
/// - it must not contain rank-2 skills or a bounded normal level-up offer;
/// - its next offer epoch is derived deterministically from the opening history recorded by the
///   old state (canonical first-hand save after offer -> next epoch 2; pinned/tick-0 -> 1; an
///   open canonical opening hand -> hand epoch + 1);
/// - the skip counter starts at the source per-run limit 2 (no prior skip command existed).
///
/// The legacy world snapshot's skill record is independently migrated by `SkillCastState`'s
/// v1 reader (known -> rank 1). No state bytes are rewritten in place beyond this explicit
/// in-memory version step; the payload is then validated with the same current-schema rules.
fn migrate_legacy_normal_world_payload(payload: &mut SimSavePayload) -> Result<(), SaveError> {
    let Some(world_save) = payload.normal_world.as_ref() else {
        return Ok(());
    };
    match world_save.schema_version {
        s if s == NORMAL_WORLD_SAVE_SCHEMA_VERSION => return Ok(()),
        2 => {}
        _ => {
            return Err(SaveError::InvalidPayload {
                reason: "unsupported embedded normal world save schema version",
            });
        }
    }
    if payload
        .normal
        .as_ref()
        .is_some_and(|normal| normal.offer_runtime.is_some())
    {
        return Err(SaveError::InvalidPayload {
            reason: "legacy normal world save must not carry offer runtime",
        });
    }
    for kind in SkillKind::ALL {
        if payload.normal_world.as_ref().is_some_and(|world_save| {
            world_save
                .world
                .skills
                .rank_of_skill(kind)
                .is_some_and(|rank| rank.get() > 1)
        }) {
            return Err(SaveError::InvalidPayload {
                reason: "legacy normal world save cannot contain level-two skill ranks",
            });
        }
    }
    let opening = payload
        .normal_world
        .as_ref()
        .expect("checked world save")
        .opening;
    let next_epoch = match &payload.state {
        PlayState::LevelUp(level) => {
            if level.offer == LevelUpOffer::NormalLevelUp {
                return Err(SaveError::InvalidPayload {
                    reason: "legacy normal world save cannot contain a normal level-up offer",
                });
            }
            if let Some(hand) = &level.hand {
                if hand.creation != OfferCreationKind::OpeningFirstPick {
                    return Err(SaveError::InvalidPayload {
                        reason: "legacy normal world save cannot contain a non-opening hand",
                    });
                }
                hand.offer_epoch
                    .get()
                    .checked_add(1)
                    .ok_or(SaveError::InvalidPayload {
                        reason: "legacy opening offer epoch overflow",
                    })?
            } else if opening == NormalFixtureOpening::CanonicalFirstHand {
                2
            } else {
                1
            }
        }
        PlayState::Playing | PlayState::Paused => {
            if payload.opening_pick_pending {
                1
            } else if opening == NormalFixtureOpening::CanonicalFirstHand {
                2
            } else {
                1
            }
        }
    };
    let runtime =
        NormalOfferRuntime::migrated_legacy(next_epoch).map_err(|_| SaveError::InvalidPayload {
            reason: "legacy normal world offer runtime migration failed",
        })?;
    let normal = payload.normal.as_mut().ok_or(SaveError::InvalidPayload {
        reason: "normal world payload requires a normal save payload",
    })?;
    normal.offer_runtime = Some(runtime);
    if let Some(world_save) = payload.normal_world.as_mut() {
        world_save.schema_version = NORMAL_WORLD_SAVE_SCHEMA_VERSION;
        // The legacy outer v2 payload's nested v1 skill record was migrated in memory by the
        // standalone `SkillCastState` v1 reader; normalize it to the current schema
        // representation so the re-emitted world save is coherent v3 + nested v2.
        world_save.world.skills.normalize_to_current_schema();
    }
    Ok(())
}

/// Restore a Normal save carrying an embedded bounded combat world, rebuilding through the
/// manifest-bound `NormalCombatWorld::restore` with host-supplied verified manifests.
fn restore_normal_world_game(
    header: SaveStateHeader,
    mut payload: SimSavePayload,
    expected: &NormalProfileIdentity,
    game_content: NormalGameContent,
) -> Result<Game, SaveError> {
    let session = header.session();
    let generation = header.generation();
    let tick = header.tick();
    let ui_revision = UiRevision::new(header.ui_revision())?;
    let presentation_slots: PresentationSlotAllocator = header.presentation_slots().clone();
    let ledger: CommandLedger = header.command_ledger().clone();
    let pending: Vec<CommandEnvelope> = header.pending_commands().to_vec();
    migrate_legacy_normal_world_payload(&mut payload)?;
    validate_payload_for_save(&header, &payload, SaveContentCheck::Normal(expected))?;

    let Some(normal) = payload.normal.take() else {
        return Err(SaveError::InvalidPayload {
            reason: "normal save loader requires a normal save payload",
        });
    };
    let Some(world_save) = payload.normal_world.take() else {
        return Err(SaveError::InvalidPayload {
            reason: "normal world loader requires an embedded normal world payload",
        });
    };
    let NormalWorldSave {
        schema_version: _,
        opening,
        world: world_snapshot,
    } = world_save;
    let world = NormalCombatWorld::restore(
        world_snapshot,
        &game_content.base,
        &game_content.opening,
        &game_content.encounter,
    )?;
    let content = ContentIdentity::verified(
        expected.base_content_version.clone(),
        expected.attributes,
        expected.max_life,
    );
    let mut commands = std::collections::VecDeque::new();
    for env in pending {
        commands.push_back(env);
    }
    Ok(Game {
        session_id: session,
        generation_id: generation,
        tick,
        state: payload.state,
        rules: SyntheticRules::default(),
        hero: payload.hero,
        foes: BTreeMap::new(),
        pickups: BTreeMap::new(),
        timers: payload.timers,
        rng: payload.rng,
        ui_revision,
        opening_pick_pending: payload.opening_pick_pending,
        commands,
        ledger,
        presentation_slots,
        content,
        mode: GameMode::Normal(normal),
        normal_world: Some(world),
        normal_content: Some(game_content),
        normal_fixture: Some(opening),
    })
}

impl Game {
    /// Export a resumable canonical `SaveState<SimSavePayload>` including preserved
    /// session/generation identity, UI revision, ledger snapshot, presentation slot allocator
    /// state and admitted-but-not-yet-executed pending commands.
    ///
    /// Fails explicitly with [`SaveError::UnsupportedExhaustedSequence`] if the canonical
    /// command ledger has an exhausted per-tick cursor (a non-snapshottable state).
    pub fn export_save(&self) -> Result<SaveState<SimSavePayload>, SaveError> {
        let pending_commands: Vec<CommandEnvelope> = self.commands.iter().cloned().collect();
        let header = build_header(self, pending_commands)?;
        let payload = match &self.mode {
            GameMode::Synthetic => SimSavePayload {
                state: self.state.clone(),
                rules: Some(self.rules.clone()),
                hero: self.hero.clone(),
                foes: self.foes.values().cloned().collect(),
                pickups: self.pickups.values().cloned().collect(),
                timers: self.timers.clone(),
                rng: self.rng.clone(),
                opening_pick_pending: self.opening_pick_pending,
                normal: None,
                normal_world: None,
                normal_payload_kind: None,
            },
            GameMode::Normal(normal) => {
                let normal_world = match (&self.normal_world, self.normal_fixture) {
                    (Some(world), Some(opening)) => {
                        let Some(content) = self.normal_content.as_ref() else {
                            return Err(SaveError::InvalidPayload {
                                reason: "normal world export requires retained verified manifests",
                            });
                        };
                        let snapshot = world.snapshot();
                        // Prove the loader's manifest-bound restore accepts this exact snapshot
                        // before exporting it (no unreachable world bytes leave the controller).
                        NormalCombatWorld::restore(
                            snapshot.clone(),
                            &content.base,
                            &content.opening,
                            &content.encounter,
                        )?;
                        Some(NormalWorldSave {
                            schema_version: NORMAL_WORLD_SAVE_SCHEMA_VERSION,
                            opening,
                            world: snapshot,
                        })
                    }
                    (None, None) => None,
                    _ => {
                        return Err(SaveError::InvalidPayload {
                            reason: "normal world fixture marker and embedded world disagree",
                        });
                    }
                };
                SimSavePayload {
                    state: self.state.clone(),
                    rules: None,
                    hero: self.hero.clone(),
                    foes: Vec::new(),
                    pickups: Vec::new(),
                    timers: self.timers.clone(),
                    rng: self.rng.clone(),
                    opening_pick_pending: self.opening_pick_pending,
                    normal: Some(normal.clone()),
                    normal_payload_kind: normal_world
                        .as_ref()
                        .map(|_| NormalPayloadKind::StagedCombat),
                    normal_world,
                }
            }
        };
        // Never return a save state that the load path would reject: validate the complete
        // payload/header contract (state shape, RNG, safe bounded cooldown/rules, timer counters
        // and effects, pickups/foes, pending/ledger/UI revision, MAX_SAFE tick boundary) with the
        // same validator the loader uses. Validation never clamps/wraps or rewrites values.
        let content_check = match &self.mode {
            GameMode::Normal(normal) => SaveContentCheck::Normal(&normal.profile),
            GameMode::Synthetic => match self.content.verified_facts() {
                Some((attributes, max_life)) => SaveContentCheck::VerifiedShape {
                    attributes,
                    max_life,
                },
                None => SaveContentCheck::Synthetic,
            },
        };
        validate_payload_for_save(&header, &payload, content_check)?;
        Ok(SaveState::new(header, payload))
    }

    /// Load a save from the explicit synthetic prototype test path.
    ///
    /// This accepts only the synthetic test content token and explicitly synthetic payload
    /// (no verified attributes). It is test-mode API for synthetic data; verified host saves use
    /// [`Game::load_verified_save`] with the verified manifest. The saved
    /// `SessionId`/`GenerationId`, UI revision, pending envelopes, ledger history and slot
    /// allocator are preserved exactly; pending commands are never re-recorded.
    pub fn load_synthetic_save(save: SaveState<SimSavePayload>) -> Result<Game, SaveError> {
        let (header, payload) = save.into_parts();
        if payload.normal.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "normal save cannot load on the synthetic path",
            });
        }
        if payload.normal_world.is_some() || payload.normal_payload_kind.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "normal world save cannot load on the synthetic path",
            });
        }
        check_schema_and_resume(&header)?;
        let expected =
            ContentVersion::new(SYNTHETIC_CONTENT_VERSION).expect("synthetic token non-empty");
        if header.content_version() != &expected {
            return Err(SaveError::ContentVersion {
                found: header.content_version().clone(),
                expected,
            });
        }
        restore_game(header, payload, None)
    }

    /// Load a verified content save, validating the save's content version against the supplied
    /// `require_verified()` `d2s-content` manifest and checking saved hero attributes/life against
    /// the verified slice facts.
    pub fn load_verified_save(
        save: SaveState<SimSavePayload>,
        manifest: &ContentManifest,
    ) -> Result<Game, SaveError> {
        let verified = VerifiedContent::sorceress_act_i(manifest).map_err(SaveError::Content)?;
        verified
            .validate_game_initial()
            .map_err(SaveError::Content)?;
        let (header, payload) = save.into_parts();
        if payload.normal.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "normal save requires load_normal_save with normal manifests",
            });
        }
        if payload.normal_world.is_some() || payload.normal_payload_kind.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "normal world save requires load_normal_staged_save with normal manifests",
            });
        }
        check_schema_and_resume(&header)?;
        if header.content_version() != verified.content_version() {
            return Err(SaveError::ContentVersion {
                found: header.content_version().clone(),
                expected: verified.content_version().clone(),
            });
        }
        restore_game(header, payload, Some(&verified))
    }

    /// Load a Normal-mode save, validating the canonical header and payload
    /// against both verified manifests. The Normal profile proof (base and
    /// opening content versions, Sorceress attributes/life, 35/35 mana with
    /// zero ordinary cast cost) must match the saved payload exactly; mixed
    /// synthetic fields and invalid normal movement state are rejected typed.
    pub fn load_normal_save(
        save: SaveState<SimSavePayload>,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Game, SaveError> {
        let profile = NormalProfileIdentity::from_content(base_manifest, opening_manifest)
            .map_err(SaveError::Content)?;
        let (header, payload) = save.into_parts();
        check_schema_and_resume(&header)?;
        if payload.normal.is_none() {
            return Err(SaveError::InvalidPayload {
                reason: "normal save loader requires a normal save payload",
            });
        }
        if payload.normal_world.is_some() || payload.normal_payload_kind.is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "normal world save requires load_normal_staged_save with the verified encounter manifest",
            });
        }
        restore_normal_game(header, payload, &profile)
    }

    /// Load a Normal-mode save with the third verified encounter manifest.
    ///
    /// Migration policy:
    /// - a save with `normal_world` and `normal_payload_kind` both absent (genuine legacy
    ///   movement-only v1) resumes as the unchanged movement-only controller with no embedded
    ///   world (never silently upgraded to combat);
    /// - a save with `normal_world` present AND `normal_payload_kind = staged_combat` (explicit
    ///   schema v2) rebuilds the bounded world through manifest-bound `NormalCombatWorld::restore`,
    ///   preserving actors, half health, cooldowns, projectiles, gems, XP, timers and the single
    ///   owned RNG streams.
    ///
    /// A staged-combat save whose `normal_world` was stripped (tag `staged_combat` without a
    /// world), a world lacking the tag, a `null` tag with a world, an unknown tag or an unknown
    /// `normal_payload_kind` field are all rejected typed. There is deliberately no migration
    /// from a world-less payload into a combat world and no single-field downgrade from a
    /// combat payload into the legacy movement-only controller.
    ///
    /// Limits of this marker (honest scope): `normal_payload_kind` is a structural coherence
    /// tag, not a cryptographic authentication of the payload. If an untrusted caller strips
    /// BOTH `normal_payload_kind` and `normal_world` from a tick-0/tick-1 save whose remaining
    /// state is shape-identical to a genuine legacy movement-only save, those bytes are
    /// intentionally accepted as legacy movement-only (there is no hash to tell them apart).
    /// Post-progress combat payloads stripped of both fields still fail legacy reachability
    /// validation; no run is silently upgraded into combat from a world-less payload.
    ///
    /// Foreign base/opening/encounter profiles, unknown schema fields, multi-skill masks and
    /// stale/mismatched counts are rejected typed with no partial game constructed.
    pub fn load_normal_staged_save(
        save: SaveState<SimSavePayload>,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
    ) -> Result<Game, SaveError> {
        let profile = NormalProfileIdentity::from_content(base_manifest, opening_manifest)
            .map_err(SaveError::Content)?;
        let (header, payload) = save.into_parts();
        check_schema_and_resume(&header)?;
        if payload.normal.is_none() {
            return Err(SaveError::InvalidPayload {
                reason: "normal save loader requires a normal save payload",
            });
        }
        if payload.normal_world.is_none() {
            if payload.normal_payload_kind.is_some() {
                return Err(SaveError::InvalidPayload {
                    reason: "normal_payload_kind staged_combat requires an embedded normal world payload",
                });
            }
            // Genuine legacy v1 movement-only save (no kind, no world): explicit policy keeps
            // it the unchanged movement-only controller.
            return restore_normal_game(header, payload, &profile);
        }
        if payload.normal_payload_kind != Some(NormalPayloadKind::StagedCombat) {
            return Err(SaveError::InvalidPayload {
                reason: "embedded normal world payload requires explicit normal_payload_kind staged_combat",
            });
        }
        restore_normal_world_game(
            header,
            payload,
            &profile,
            NormalGameContent {
                base: base_manifest.clone(),
                opening: opening_manifest.clone(),
                encounter: encounter_manifest.clone(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use d2s_content::{
        ContentError, ContentManifest, ImportOptions, MemoryInputProvider, import_content_text,
    };
    use d2s_model::{
        CommandId, CommandLedgerRestoreError, CommandLedgerSnapshot, GenerationId, NextSeqSnapshot,
        PresentationSlotAllocator, SaveStateHeader, SessionId, TickSequenceSnapshot,
    };
    use serde_json::{Value, json};

    use crate::command::CommandRejectKind;
    use crate::cooldown::Cooldown;
    use crate::game::{
        ActionState, GameInit, GameInitError, LevelUpOffer, LevelUpState, PlayState, SimError,
        TickOutcome,
    };
    use crate::host::HostFrameAccumulator;
    use crate::ids::{FoeId, MAX_SAFE_INTEGER, NumericError, PickupId, RunSeed, Tick};
    use crate::opening::{Card, OpeningSkill, SORCERESS_OPENING_HAND};
    use crate::projection::{ProjectionUnavailable, UiProjectionScreen, UiRevision};
    use crate::rng::RngStreams;
    use crate::synthetic::{
        GameTimer, Health, PickupEffect, SyntheticFoe, SyntheticPickup, SyntheticScenario,
        SyntheticTimer,
    };
    use crate::timers::TimerError;

    const SORCERESS_INPUT: &str =
        include_str!("../../../fixtures/content/sorceress-fresh-start.input.json");
    const BARBARIAN_INPUT: &str =
        include_str!("../../../fixtures/content/barbarian-fresh-start.input.json");
    const EXPECTED_SORCERESS_CONTENT_HASH: &str =
        "30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893";

    fn session(raw: u64) -> SessionId {
        SessionId::new(raw).unwrap()
    }

    fn tick(raw: u64) -> Tick {
        Tick::new(raw).unwrap()
    }

    fn generation(raw: u32) -> GenerationId {
        GenerationId::new(raw)
    }

    fn game() -> Game {
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        Game::new(init).unwrap()
    }

    fn verified_game() -> (Game, ContentManifest) {
        let manifest = sorceress_manifest();
        let verified = VerifiedContent::sorceress_act_i(&manifest).unwrap();
        let mut scenario = SyntheticScenario {
            hero_health: verified.max_life(),
            ..SyntheticScenario::default()
        };
        // Keep the scenario explicitly synthetic; only initial hero facts come from content.
        scenario.hero_currency = 10;
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario = scenario;
        let game = Game::new_verified(init, &manifest).unwrap();
        (game, manifest)
    }

    fn envelope(
        game: &Game,
        id: u64,
        seq: u32,
        expected_ui_revision: Option<u64>,
        target_tick: Tick,
        payload: ClientCommand,
    ) -> CommandEnvelope {
        CommandEnvelope::new(
            CommandId::new(id).unwrap(),
            game.view().session_id(),
            game.view().generation_id(),
            target_tick,
            seq,
            expected_ui_revision,
            payload,
        )
        .unwrap()
    }

    fn pick_env(game: &Game, id: u64, index: u8) -> CommandEnvelope {
        envelope(
            game,
            id,
            0,
            Some(game.view().ui_revision().get()),
            game.view().next_tick().unwrap(),
            ClientCommand::PickCard { index },
        )
    }

    fn env_with_seq(game: &Game, id: u64, seq: u32, index: u8) -> CommandEnvelope {
        envelope(
            game,
            id,
            seq,
            Some(game.view().ui_revision().get()),
            game.view().next_tick().unwrap(),
            ClientCommand::PickCard { index },
        )
    }

    fn env_for_tick(game: &Game, id: u64, seq: u32, target: Tick, index: u8) -> CommandEnvelope {
        envelope(
            game,
            id,
            seq,
            Some(game.view().ui_revision().get()),
            target,
            ClientCommand::PickCard { index },
        )
    }

    fn levelup_game() -> Game {
        let mut game = game();
        let _ = game.step_tick().unwrap(); // opening LevelUp at tick 1
        game
    }

    fn mutate_payload(
        save: SaveState<SimSavePayload>,
        mutate: impl FnOnce(&mut SimSavePayload),
    ) -> SaveState<SimSavePayload> {
        let (header, mut payload) = save.into_parts();
        mutate(&mut payload);
        SaveState::new(header, payload)
    }

    fn save_with_payload(
        game: &Game,
        mutate: impl FnOnce(&mut SimSavePayload),
    ) -> SaveState<SimSavePayload> {
        let (header, mut payload) = game.export_save().unwrap().into_parts();
        mutate(&mut payload);
        SaveState::new(header, payload)
    }

    /// Build a save directly from controller fields without the export validator (tests that
    /// intentionally construct unreachable/invalid payloads to prove the loader rejects them).
    fn raw_save_from_game(
        game: &Game,
        tick: Tick,
        mutate: impl FnOnce(&mut SimSavePayload),
    ) -> SaveState<SimSavePayload> {
        let (rules, normal) = match &game.mode {
            GameMode::Synthetic => (Some(game.rules.clone()), None),
            GameMode::Normal(normal) => (None, Some(normal.clone())),
        };
        let mut payload = SimSavePayload {
            state: game.state.clone(),
            rules,
            hero: game.hero.clone(),
            foes: game.foes.values().cloned().collect(),
            pickups: game.pickups.values().cloned().collect(),
            timers: game.timers.clone(),
            rng: game.rng.clone(),
            opening_pick_pending: game.opening_pick_pending,
            normal,
            normal_world: None,
            normal_payload_kind: None,
        };
        mutate(&mut payload);
        let identity = SaveIdentity::new(
            game.session_id,
            game.generation_id,
            tick,
            game.ui_revision.get(),
        )
        .unwrap();
        let header = SaveStateHeader::new(
            SAVE_SCHEMA_VERSION,
            game.content.version().clone(),
            identity,
            ResumeSupport::Resumable,
            Vec::new(),
            game.ledger.clone(),
            game.presentation_slots.clone(),
        )
        .unwrap();
        SaveState::new(header, payload)
    }

    fn ledger_from_parts(
        session_id: SessionId,
        seen_ids: &[u64],
        cursors: &[(u64, u32)],
    ) -> CommandLedger {
        let ids: Vec<CommandId> = seen_ids
            .iter()
            .map(|id| CommandId::new(*id).unwrap())
            .collect();
        let seq_state: Vec<TickSequenceSnapshot> = cursors
            .iter()
            .map(|&(target, next)| {
                TickSequenceSnapshot::new(tick(target), NextSeqSnapshot::Available(next))
            })
            .collect();
        CommandLedger::restore(CommandLedgerSnapshot::new(session_id, ids, seq_state).unwrap())
            .unwrap()
    }

    fn custom_save_from_game(
        game: &Game,
        pending: Vec<CommandEnvelope>,
        ledger: CommandLedger,
    ) -> Result<SaveState<SimSavePayload>, SaveStateError> {
        let (_, payload) = game.export_save().unwrap().into_parts();
        let identity = SaveIdentity::new(
            game.session_id,
            game.generation_id,
            game.tick,
            game.ui_revision.get(),
        )
        .unwrap();
        let header = SaveStateHeader::new(
            SAVE_SCHEMA_VERSION,
            game.content.version().clone(),
            identity,
            ResumeSupport::Resumable,
            pending,
            ledger,
            game.presentation_slots.clone(),
        )?;
        Ok(SaveState::new(header, payload))
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_with(
        save: &SaveState<SimSavePayload>,
        schema: SaveSchemaVersion,
        content: ContentVersion,
        identity: SaveIdentity,
        resume: ResumeSupport,
        pending: Vec<CommandEnvelope>,
        ledger: CommandLedger,
        slots: PresentationSlotAllocator,
    ) -> Result<SaveState<SimSavePayload>, SaveStateError> {
        let (_, payload) = save.clone().into_parts();
        let header =
            SaveStateHeader::new(schema, content, identity, resume, pending, ledger, slots)?;
        Ok(SaveState::new(header, payload))
    }

    /// Pinned-layout synthetic wiki page footer accepted by d2s-content's importer
    /// (`extract_build_pin`) exactly like the real pinned wiki pages.
    fn wiki_build_footer(build: &str, commit: &str) -> String {
        format!(
            "<p class=\"wiki-build quiet\"><span data-in=\"en\">From the game’s code as of build</span> {build} ·{commit}.</p>"
        )
    }

    /// Pinned-layout synthetic attributes page carrying one class row and one life row.
    fn layout_attributes_page(
        class_display: &str,
        attributes: [u64; 4],
        max_life: u64,
        build: &str,
        commit: &str,
    ) -> String {
        let [strength, dexterity, vitality, energy] = attributes;
        format!(
            r#"<!doctype html><html><body><article>
<section id="classes">
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Strength</span></th>
<th><span data-in="en">Dexterity</span></th>
<th><span data-in="en">Vitality</span></th>
<th><span data-in="en">Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">{class_display}</span></td><td>{strength}</td><td>{dexterity}</td><td>{vitality}</td><td>{energy}</td></tr>
</tbody></table></div>
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Life at level 1</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">{class_display}</span></td><td>{max_life}</td></tr>
</tbody></table></div>
</section>
{}
</article></body></html>"#,
            wiki_build_footer(build, commit)
        )
    }

    /// Pinned-layout synthetic skill-systems page with the first-card evidence sentence.
    fn layout_skill_systems_page(tree_phrase: &str, build: &str, commit: &str) -> String {
        format!(
            r#"<!doctype html><html><body><article>
<section id="first-card">
<h2><span data-in="en">The first card</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new run starts with no skill, as a Diablo II character starts with no skill point spent. Its first card comes at once: one card for each of your class’s {tree_phrase} trees.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
            wiki_build_footer(build, commit)
        )
    }

    /// Pinned-layout synthetic a-run page with the initial-skill evidence sentence.
    fn layout_a_run_page(build: &str, commit: &str) -> String {
        format!(
            r#"<!doctype html><html><body><article>
<section id="level-ups">
<h2><span data-in="en">Level-ups and cards</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new hero’s first run starts at level 1 with no skill, only Diablo II’s Attack with your class’s starting weapon, which takes no slot. Your first card comes at once: one first skill of each tree.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
            wiki_build_footer(build, commit)
        )
    }

    /// Feed pinned-layout wiki HTML pages through the real `d2s-content` importer algorithm
    /// (`import_content_text` + `MemoryInputProvider`), mutating only the source hash/byte
    /// descriptors in the committed fixture input spec to describe the generated pages. The
    /// importer verifies bytes/hash/build footer and extracts the typed facts from the HTML; no
    /// typed `RecordData` is hand-assembled here.
    fn import_layout_fixture(
        input_text: &str,
        attributes_page: &str,
        skill_systems_page: &str,
        a_run_page: &str,
    ) -> Result<ContentManifest, ContentError> {
        let mut value: Value = serde_json::from_str(input_text).unwrap();
        let pages = [
            ("wiki.attributes", attributes_page),
            ("wiki.skill-systems", skill_systems_page),
            ("wiki.a-run", a_run_page),
        ];
        let mut provider = MemoryInputProvider::new();
        for (source_id, html) in pages {
            let bytes = html.as_bytes();
            let sha256 = d2s_content::sha256_hex(bytes);
            let byte_len = bytes.len() as u64;
            let mut found = false;
            for source in value["sources"].as_array_mut().unwrap() {
                if source["id"] == source_id {
                    source["sha256"] = json!(sha256);
                    source["bytes"] = json!(byte_len);
                    let uri = source["uri"].as_str().unwrap().to_owned();
                    provider.insert_wiki_html(&uri, bytes.to_vec());
                    found = true;
                }
            }
            assert!(found, "fixture input must declare source {source_id}");
        }
        let input_text = value.to_string();
        let imported = import_content_text(
            &input_text,
            &provider,
            ImportOptions {
                require_build_match: true,
            },
        )?;
        Ok(imported
            .content_manifest()
            .expect("normalize import returns a content manifest")
            .clone())
    }

    fn imported_manifest_with(
        input_text: &str,
        class_display: &str,
        attributes: [u64; 4],
        max_life: u64,
        tree_phrase: &str,
        build: &str,
        commit: &str,
    ) -> Result<ContentManifest, ContentError> {
        let attributes_page =
            layout_attributes_page(class_display, attributes, max_life, build, commit);
        let skill_systems_page = layout_skill_systems_page(tree_phrase, build, commit);
        let a_run_page = layout_a_run_page(build, commit);
        import_layout_fixture(
            input_text,
            &attributes_page,
            &skill_systems_page,
            &a_run_page,
        )
    }

    /// Source-backed Sorceress/Act I manifest: HTML -> d2s-content importer -> typed manifest.
    fn sorceress_manifest() -> ContentManifest {
        imported_manifest_with(
            SORCERESS_INPUT,
            "Sorceress",
            [10, 25, 10, 35],
            80,
            "three",
            d2s_content::REFERENCE_BUILD,
            d2s_content::REFERENCE_COMMIT,
        )
        .expect("synthetic pinned-layout Sorceress fixture imports")
    }

    /// Source-backed Barbarian manifest for explicit unsupported-slice tests.
    fn barbarian_manifest() -> ContentManifest {
        imported_manifest_with(
            BARBARIAN_INPUT,
            "Barbarian",
            [30, 20, 25, 10],
            110,
            "three",
            d2s_content::REFERENCE_BUILD,
            d2s_content::REFERENCE_COMMIT,
        )
        .expect("synthetic pinned-layout Barbarian fixture imports")
    }

    #[test]
    fn save_roundtrip_preserves_identity_state_rng_timers_and_pending_commands() {
        let mut game = game();
        let _ = game.step_tick().unwrap(); // opening LevelUp at tick 1
        let cmd = pick_env(&game, 7, 2); // Ice Bolt
        game.apply_commands(vec![cmd.clone()]).unwrap();
        // Direct tick outside Playing returns NoAdvance and leaves the command queued.
        assert!(matches!(
            game.step_tick().unwrap(),
            TickOutcome::NoAdvance(_)
        ));
        assert_eq!(game.view().pending_command_count(), 1);

        let save = game.export_save().unwrap();
        assert_all_json_numbers_safe(&serde_json::to_value(&save).unwrap());
        assert_eq!(save.schema_version(), SAVE_SCHEMA_VERSION);
        assert_eq!(save.content_version().as_str(), SYNTHETIC_CONTENT_VERSION);
        assert_eq!(save.resume_support(), ResumeSupport::Resumable);
        assert_eq!(save.session(), session(42));
        assert_eq!(save.generation(), generation(3));
        assert_eq!(save.tick(), tick(1));
        assert_eq!(save.ui_revision(), game.view().ui_revision().get());
        assert_eq!(save.pending_commands(), std::slice::from_ref(&cmd));
        assert!(
            matches!(&save.state().state, PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick)
        );
        // Canonical ledger snapshot contains the admitted pending id and per-tick cursor.
        assert!(save.command_ledger().contains_command_id(cmd.id()));
        assert_eq!(save.command_ledger().next_expected_seq(tick(2)), Ok(1));
        // Canonical allocator snapshot preserves generation/high-water/tombstones.
        assert_eq!(save.presentation_slots().generation(), generation(3));

        // Real canonical SaveState JSON round-trip.
        let json = serde_json::to_string(&save).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, save);

        // Resume preserves SessionId/GenerationId (does not allocate a fresh session).
        let mut loaded = Game::load_synthetic_save(decoded).unwrap();
        assert_eq!(loaded.view().session_id(), session(42));
        assert_eq!(loaded.view().generation_id(), generation(3));
        assert_eq!(loaded.view().tick(), tick(1));
        assert_eq!(loaded.view().ui_revision().get(), save.ui_revision());
        assert_eq!(loaded.view().rng_snapshots(), game.view().rng_snapshots());
        assert_eq!(loaded.view().pending_command_count(), 1);
        assert_eq!(loaded.view().content_version(), save.content_version());
        // Restored executed/seen command history is not lost: the admitted pending id is already
        // recorded and is not re-recorded on resume.
        assert!(loaded.view().command_ledger().contains_command_id(cmd.id()));
        assert_eq!(loaded.view().next_expected_seq(), Some(1));
        let dup = env_with_seq(&loaded, 7, 1, 0);
        assert_eq!(
            loaded.apply_commands(vec![dup]).unwrap_err().reasons[0].kind,
            CommandRejectKind::DuplicateCommandId
        );
        let second_pick = env_with_seq(&loaded, 8, 1, 1);
        assert_eq!(
            loaded
                .apply_commands(vec![second_pick])
                .unwrap_err()
                .reasons[0]
                .kind,
            CommandRejectKind::DuplicatePickForTick
        );
        assert_eq!(loaded.view().pending_command_count(), 1);
        assert_eq!(loaded.export_save().unwrap(), save);

        // The saved pending pick stays valid and resolves without advancing time.
        let before = loaded.export_save().unwrap();
        assert_eq!(before.pending_commands(), &[cmd]);
        let between = loaded.apply_between_tick_commands().unwrap();
        assert_eq!(between.tick, tick(1));
        assert!(matches!(between.state, PlayState::Playing));
        let original_between = game.apply_between_tick_commands().unwrap();
        assert_eq!(between.state, original_between.state);
        assert_eq!(between.applied, original_between.applied);
        // Cursor for the old target tick remains in the canonical ledger after execution.
        assert_eq!(loaded.view().next_expected_seq_for_tick(tick(2)), Some(1));

        // Continue one tick on both: state and RNG match.
        let _ = loaded.step_tick().unwrap();
        let _ = game.step_tick().unwrap();
        assert_eq!(loaded.view().tick(), game.view().tick());
        assert_eq!(loaded.view().state(), game.view().state());
        assert_eq!(loaded.view().hero(), game.view().hero());
        assert_eq!(loaded.view().rng_snapshots(), game.view().rng_snapshots());
        assert_eq!(loaded.export_save().unwrap(), game.export_save().unwrap());
    }

    #[test]
    fn versions_content_resume_and_header_invariant_mismatches_are_typed() {
        let mut game = game();
        let _ = game.step_tick().unwrap();
        let cmd = pick_env(&game, 1, 0);
        game.apply_commands(vec![cmd.clone()]).unwrap();
        let save = game.export_save().unwrap();
        let (header, _) = save.clone().into_parts();

        // Unsupported save schema version is rejected at load.
        let wrong_version = rebuild_with(
            &save,
            SaveSchemaVersion::new(SAVE_SCHEMA_VERSION.get() + 1),
            header.content_version().clone(),
            header.identity(),
            header.resume_support(),
            header.pending_commands().to_vec(),
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .unwrap();
        assert_eq!(
            Game::load_synthetic_save(wrong_version).unwrap_err(),
            SaveError::SchemaVersion {
                found: SaveSchemaVersion::new(SAVE_SCHEMA_VERSION.get() + 1),
                expected: SAVE_SCHEMA_VERSION,
            }
        );

        // Content version mismatch is explicit (synthetic token never accepted as verified).
        let wrong_content = rebuild_with(
            &save,
            SAVE_SCHEMA_VERSION,
            ContentVersion::new("other-content/9").unwrap(),
            header.identity(),
            header.resume_support(),
            header.pending_commands().to_vec(),
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .unwrap();
        assert!(matches!(
            Game::load_synthetic_save(wrong_content),
            Err(SaveError::ContentVersion { .. })
        ));

        // Explicit non-resumable support is rejected.
        let no_resume = rebuild_with(
            &save,
            SAVE_SCHEMA_VERSION,
            header.content_version().clone(),
            header.identity(),
            ResumeSupport::NoResumableActOne,
            header.pending_commands().to_vec(),
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .unwrap();
        assert_eq!(
            Game::load_synthetic_save(no_resume).unwrap_err(),
            SaveError::UnsupportedResume(ResumeSupport::NoResumableActOne)
        );

        // Canonical header rejects pending session/generation mismatches at construction.
        let wrong_session = CommandEnvelope::new(
            cmd.id(),
            session(999),
            game.view().generation_id(),
            cmd.target_tick(),
            cmd.seq(),
            cmd.expected_ui_revision(),
            cmd.payload().clone(),
        )
        .unwrap();
        assert!(matches!(
            custom_save_from_game(
                &game,
                vec![wrong_session],
                game.view().command_ledger().clone()
            ),
            Err(SaveStateError::PendingSessionMismatch { .. })
        ));
        let wrong_generation = CommandEnvelope::new(
            cmd.id(),
            game.view().session_id(),
            generation(99),
            cmd.target_tick(),
            cmd.seq(),
            cmd.expected_ui_revision(),
            cmd.payload().clone(),
        )
        .unwrap();
        assert!(matches!(
            custom_save_from_game(
                &game,
                vec![wrong_generation],
                game.view().command_ledger().clone()
            ),
            Err(SaveStateError::PendingGenerationMismatch { .. })
        ));

        // Canonical header rejects ledger/slot allocator identity mismatches.
        let wrong_ledger_session = ledger_from_parts(session(999), &[1], &[(2, 1)]);
        assert!(matches!(
            custom_save_from_game(&game, vec![cmd.clone()], wrong_ledger_session),
            Err(SaveStateError::LedgerSessionMismatch { .. })
        ));
        let wrong_slots = PresentationSlotAllocator::new(generation(99));
        let header_bad_slots = SaveStateHeader::new(
            SAVE_SCHEMA_VERSION,
            header.content_version().clone(),
            header.identity(),
            header.resume_support(),
            header.pending_commands().to_vec(),
            header.command_ledger().clone(),
            wrong_slots,
        );
        assert!(matches!(
            header_bad_slots,
            Err(SaveStateError::SlotAllocatorGenerationMismatch { .. })
        ));

        // Duplicate pending command id and duplicate pending (target,seq) coordinates are rejected
        // by the canonical header, not silently accepted.
        assert!(matches!(
            custom_save_from_game(
                &game,
                vec![cmd.clone(), cmd.clone()],
                game.view().command_ledger().clone()
            ),
            Err(SaveStateError::DuplicatePendingCommandId { .. })
        ));
        let duplicate_coord = envelope(
            &game,
            2,
            0,
            Some(game.view().ui_revision().get()),
            tick(2),
            ClientCommand::PickCard { index: 1 },
        );
        assert!(matches!(
            custom_save_from_game(
                &game,
                vec![cmd.clone(), duplicate_coord],
                game.view().command_ledger().clone()
            ),
            Err(SaveStateError::DuplicatePendingSequence { .. })
        ));

        // Pending id not covered by ledger, and pending seq not below ledger cursor, are header
        // errors (admission-ledger consistency).
        let empty_ledger = CommandLedger::new(session(42));
        assert!(matches!(
            custom_save_from_game(&game, vec![cmd.clone()], empty_ledger),
            Err(SaveStateError::PendingCommandNotInLedger { .. })
        ));
        // Put the valid accounting cursor on another tick so pending seq 0 is not covered.
        let other_tick_ledger = ledger_from_parts(session(42), &[1], &[(3, 1)]);
        assert!(matches!(
            custom_save_from_game(&game, vec![cmd.clone()], other_tick_ledger),
            Err(SaveStateError::PendingSequenceNotCovered { .. })
        ));

        // Invalid saved RNG derivation is rejected on load.
        let wrong_rng = mutate_payload(save.clone(), |payload| {
            payload.rng.tamper_item_seed_for_test();
        });
        assert!(matches!(
            Game::load_synthetic_save(wrong_rng),
            Err(SaveError::Rng(RngError::SeedMismatch { .. }))
        ));
        RngStreams::new(123).unwrap();
    }

    #[test]
    fn save_roundtrip_preserves_paused_state_and_ui_revision_without_advancing() {
        let mut game = game();
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let paused = game.pause().unwrap();
        let save = game.export_save().unwrap();
        assert_all_json_numbers_safe(&serde_json::to_value(&save).unwrap());
        assert_eq!(save.tick(), tick(1));
        assert_eq!(save.ui_revision(), paused.ui_revision.get());
        assert!(matches!(save.state().state, PlayState::Paused));
        let mut loaded = Game::load_synthetic_save(save).unwrap();
        assert!(matches!(loaded.view().state(), PlayState::Paused));
        assert_eq!(loaded.view().ui_revision(), paused.ui_revision);
        // Direct step while paused remains NoAdvance and changes nothing.
        assert!(matches!(
            loaded.step_tick().unwrap(),
            TickOutcome::NoAdvance(_)
        ));
        assert_eq!(loaded.view().tick(), tick(1));
        let resumed = loaded.resume().unwrap();
        assert!(matches!(resumed.state, PlayState::Playing));
        let _ = loaded.step_tick().unwrap();
        assert_eq!(loaded.view().tick(), tick(2));
    }

    #[test]
    fn save_load_accepts_intentional_zero_generation_and_roundtrips_identity_aliases() {
        // GenerationId zero is a valid canonical model value; it is the intentional initial
        // generation and must round-trip rather than being rejected by a sim-local rule.
        let init = GameInit::synthetic(0x1234_5678, session(1));
        assert_eq!(init.generation, crate::ids::INITIAL_GENERATION);
        let game = Game::new(init).unwrap();
        let save = game.export_save().unwrap();
        assert_eq!(save.generation(), generation(0));
        assert_eq!(save.session(), session(1));
        let loaded = Game::load_synthetic_save(save).unwrap();
        assert_eq!(loaded.view().generation_id(), generation(0));
        assert_eq!(loaded.view().session_id(), session(1));
        let _ = RunSeed::new(0);
        let _ = GameInitError::HeroHealthMismatch {
            expected: 1,
            found: 2,
        };
    }

    #[test]
    fn nonzero_sequence_suffix_roundtrips_and_validates_order() {
        let base = levelup_game();
        let pending_env = env_with_seq(&base, 15, 5, 0);
        // Canonical ledger accounting requires 6 admitted seen ids for a cursor of 6; the five
        // earlier ids are executed/historical commands and must survive resume even though only
        // the last one is still pending.
        let ledger = ledger_from_parts(session(42), &[10, 11, 12, 13, 14, 15], &[(2, 6)]);
        let save = custom_save_from_game(&base, vec![pending_env.clone()], ledger).unwrap();
        let mut loaded = Game::load_synthetic_save(save.clone()).unwrap();
        assert_eq!(loaded.export_save().unwrap(), save);
        assert_eq!(loaded.view().pending_command_count(), 1);
        assert_eq!(loaded.export_save().unwrap().pending_commands()[0].seq(), 5);
        assert_eq!(loaded.view().next_expected_seq(), Some(6));
        assert!(
            loaded
                .view()
                .command_ledger()
                .contains_command_id(CommandId::new(10).unwrap())
        );

        // Pending suffix is seq 5 with saved next 6: seq 4/7 are rejected as order errors and do
        // not mutate queue or equality.
        for bad_seq in [4u32, 7u32] {
            let bad = envelope(
                &loaded,
                16,
                bad_seq,
                Some(loaded.view().ui_revision().get()),
                tick(2),
                ClientCommand::PickCard { index: 1 },
            );
            let err = loaded.apply_commands(vec![bad]).unwrap_err();
            assert!(matches!(
                err.reasons[0].kind,
                CommandRejectKind::SequenceOrder { expected: 6, .. }
            ));
        }
        assert_eq!(loaded.export_save().unwrap(), save);
        // The pending id is already seen; re-admission is a duplicate id rejection.
        let dup_id = env_with_seq(&loaded, 15, 6, 1);
        assert!(matches!(
            loaded.apply_commands(vec![dup_id]).unwrap_err().reasons[0].kind,
            CommandRejectKind::DuplicateCommandId
        ));

        // Resolve the pick; next expected seq 6 must be preserved with an empty queue.
        let between = loaded.apply_between_tick_commands().unwrap();
        assert_eq!(between.applied, vec![pending_env.id()]);
        let after_pick = loaded.export_save().unwrap();
        assert_eq!(
            after_pick.command_ledger().next_expected_seq(tick(2)),
            Ok(6)
        );
        assert!(after_pick.pending_commands().is_empty());
        let mut reloaded = Game::load_synthetic_save(after_pick.clone()).unwrap();
        assert_eq!(reloaded.export_save().unwrap(), after_pick);
        for bad_seq in [4u32, 7u32] {
            let bad = env_for_tick(&reloaded, 20, bad_seq, tick(2), 0);
            let err = reloaded.apply_commands(vec![bad]).unwrap_err();
            assert!(matches!(
                err.reasons[0].kind,
                CommandRejectKind::SequenceOrder { expected: 6, .. }
            ));
        }
        // Seq 6 satisfies ordering (state is now Playing after the pick, so semantic state rejects).
        let seq_ok = env_for_tick(&reloaded, 21, 6, tick(2), 0);
        assert!(matches!(
            reloaded.apply_commands(vec![seq_ok]).unwrap_err().reasons[0].kind,
            CommandRejectKind::StateInconsistent { .. }
        ));

        // The canonical ledger keeps old tick cursors and starts a new target tick at Some(0),
        // not as an exhaustion/reset of history.
        let TickOutcome::Stepped(step) = reloaded.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(step.tick, tick(2));
        assert_eq!(reloaded.view().next_expected_seq_for_tick(tick(2)), Some(6));
        assert_eq!(reloaded.view().next_expected_seq(), Some(0));
        let receipt = reloaded.apply_commands(Vec::new()).unwrap();
        assert_eq!(receipt.target_tick, tick(3));
        assert_eq!(receipt.next_seq, Some(0));
        let next_tick_env = env_for_tick(&reloaded, 53, 0, tick(3), 0);
        let err = reloaded.apply_commands(vec![next_tick_env]).unwrap_err();
        assert!(matches!(
            err.reasons[0].kind,
            CommandRejectKind::StateInconsistent { .. }
        ));

        // Direct suffix validator coverage for arbitrary-length contiguous suffix seq N, N+1 with
        // next N+2, while two card-pick intents for the same target tick remain rejected.
        let two = vec![env_with_seq(&base, 30, 5, 0), env_with_seq(&base, 31, 6, 0)];
        assert_eq!(validate_pending_suffix(&two, 7), Ok(()));
        assert_eq!(validate_pending_suffix(&[two[0].clone()], 6), Ok(()));
        let ledger7 = ledger_from_parts(session(42), &[30, 31, 32, 33, 34, 35, 36], &[(2, 7)]);
        let two_save = custom_save_from_game(&base, two, ledger7).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(two_save),
            Err(SaveError::InvalidPayload {
                reason: "more than one card pick pending for the same target tick"
            })
        ));
    }

    #[test]
    fn invalid_pending_suffix_gap_backward_repeated_and_repeated_id_rejected() {
        let base = levelup_game();
        let five = env_with_seq(&base, 15, 5, 0);
        let seen6 = [10, 11, 12, 13, 14, 15];

        // Gap relative to cursor 7 (pending seq 5 with expected suffix start 6): the canonical
        // ledger accounting is valid (7 seen ids) and load rejects the non-suffix order.
        let ledger_gap = ledger_from_parts(session(42), &[10, 11, 12, 13, 14, 15, 16], &[(2, 7)]);
        let save = custom_save_from_game(&base, vec![five.clone()], ledger_gap).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(save),
            Err(SaveError::PendingOrder {
                expected_seq: 6,
                found_seq: 5,
                ..
            })
        ));
        // Backward cursor 5 cannot cover pending seq 5 under canonical header validation
        // (pending seq must be strictly below the cursor).
        let ledger_back = ledger_from_parts(session(42), &[10, 11, 12, 13, 15], &[(2, 5)]);
        assert!(matches!(
            custom_save_from_game(&base, vec![five.clone()], ledger_back),
            Err(SaveStateError::PendingSequenceNotCovered { .. })
        ));
        // Accounting requires seen ids == sum cursors; cursor 0 with seen ids is not representable.
        assert_eq!(
            CommandLedgerSnapshot::new(
                session(42),
                seen6
                    .iter()
                    .map(|id| CommandId::new(*id).unwrap())
                    .collect(),
                vec![TickSequenceSnapshot::new(
                    tick(2),
                    NextSeqSnapshot::Available(0)
                )],
            ),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 6,
                implied_commands: 0
            })
        );

        // Wrong seq in pending entry: gap from 6 (expected first 5, found 4 or 7).
        let ledger7 = ledger_from_parts(session(42), &[10, 11, 12, 13, 14, 15, 16], &[(2, 7)]);
        let seq4 = env_with_seq(&base, 15, 4, 0);
        let save = custom_save_from_game(&base, vec![seq4], ledger7.clone()).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(save),
            Err(SaveError::PendingOrder {
                expected_seq: 6,
                found_seq: 4,
                ..
            })
        ));
        // seq 7 is not below the canonical cursor 7; the header rejects coverage before load.
        let seq7 = env_with_seq(&base, 15, 7, 0);
        assert!(matches!(
            custom_save_from_game(&base, vec![seq7], ledger7),
            Err(SaveStateError::PendingSequenceNotCovered { .. })
        ));

        // Repeated sequence coordinate with distinct ids: canonical header rejects coordinates.
        let repeated_coord = vec![
            envelope(
                &base,
                30,
                5,
                Some(base.view().ui_revision().get()),
                tick(2),
                ClientCommand::PickCard { index: 0 },
            ),
            envelope(
                &base,
                31,
                5,
                Some(base.view().ui_revision().get()),
                tick(2),
                ClientCommand::PickCard { index: 0 },
            ),
        ];
        let ledger_6_ids = ledger_from_parts(session(42), &seen6, &[(2, 6)]);
        assert!(matches!(
            custom_save_from_game(&base, repeated_coord, ledger_6_ids),
            Err(SaveStateError::DuplicatePendingSequence { .. })
        ));

        // Jump: pending [5,7] with cursor 8 accounting; load rejects expected 6 found 7.
        let jump = vec![env_with_seq(&base, 30, 5, 0), env_with_seq(&base, 31, 7, 0)];
        // Cursor 8 covers both pending seqs (5 and 7 are below 8), so the canonical header
        // accepts the ledger; the controller's exact-suffix rule rejects the gap.
        let ledger_jump =
            ledger_from_parts(session(42), &[30, 31, 32, 33, 34, 35, 36, 37], &[(2, 8)]);
        let jump_save = custom_save_from_game(&base, jump, ledger_jump).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(jump_save),
            Err(SaveError::PendingOrder {
                expected_seq: 6,
                found_seq: 5,
                ..
            })
        ));

        // Backward pair [6,5] with cursor 7: expected first 5, found 6.
        let backward = vec![env_with_seq(&base, 30, 6, 0), env_with_seq(&base, 31, 5, 0)];
        let ledger7b = ledger_from_parts(session(42), &[30, 31, 32, 33, 34, 35, 36], &[(2, 7)]);
        let backward_save = custom_save_from_game(&base, backward, ledger7b).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(backward_save),
            Err(SaveError::PendingOrder {
                expected_seq: 5,
                found_seq: 6,
                ..
            })
        ));

        // Repeated command ID is rejected by the canonical header before load.
        let repeated_id = vec![
            envelope(
                &base,
                30,
                5,
                Some(base.view().ui_revision().get()),
                tick(2),
                ClientCommand::PickCard { index: 0 },
            ),
            envelope(
                &base,
                30,
                6,
                Some(base.view().ui_revision().get()),
                tick(2),
                ClientCommand::PickCard { index: 0 },
            ),
        ];
        let ledger7c = ledger_from_parts(session(42), &[30, 31, 32, 33, 34, 35, 36], &[(2, 7)]);
        assert!(matches!(
            custom_save_from_game(&base, repeated_id, ledger7c),
            Err(SaveStateError::DuplicatePendingCommandId { .. })
        ));

        // Direct validator checks contiguous suffix and exhausted accounting boundary.
        let two = vec![env_with_seq(&base, 40, 5, 0), env_with_seq(&base, 41, 6, 0)];
        assert_eq!(validate_pending_suffix(&two, 7), Ok(()));
        assert!(matches!(
            validate_pending_suffix(
                &[env_with_seq(&base, 42, 0, 0), env_with_seq(&base, 43, 1, 0)],
                1
            ),
            Err(SaveError::InvalidPayload {
                reason: "saved next sequence has no room for pending suffix"
            })
        ));
        assert!(matches!(
            validate_pending_suffix(&[env_with_seq(&base, 44, 5, 0)], 4),
            Err(SaveError::PendingOrder {
                expected_seq: 3,
                found_seq: 5,
                ..
            })
        ));
    }

    #[test]
    fn empty_queue_future_next_preserves_cursor_and_new_tick_starts_at_zero() {
        let base = levelup_game();
        // Empty pending queue with future ledger cursor 4 is legal when canonical accounting
        // holds (4 previously admitted/seen ids).
        let ledger4 = ledger_from_parts(session(42), &[1, 2, 3, 4], &[(2, 4)]);
        let save = custom_save_from_game(&base, Vec::new(), ledger4).unwrap();
        let mut game = Game::load_synthetic_save(save.clone()).unwrap();
        assert_eq!(game.export_save().unwrap(), save);
        assert_eq!(game.view().next_expected_seq(), Some(4));
        for bad_seq in [3u32, 5u32] {
            let bad = env_for_tick(&game, 11, bad_seq, tick(2), 0);
            assert!(matches!(
                game.apply_commands(vec![bad]).unwrap_err().reasons[0].kind,
                CommandRejectKind::SequenceOrder { expected: 4, .. }
            ));
        }
        let env4 = env_for_tick(&game, 12, 4, tick(2), 0);
        let receipt = game.apply_commands(vec![env4.clone()]).unwrap();
        assert_eq!(receipt.next_seq, Some(5));
        assert_eq!(
            game.export_save()
                .unwrap()
                .command_ledger()
                .next_expected_seq(tick(2)),
            Ok(5)
        );

        // Resolve the pick and step to a new target tick: the new tick's cursor is Some(0) while
        // old tick history/cursor stays intact (not exhaustion, not reset of seen ids).
        let _ = game.apply_between_tick_commands().unwrap();
        let TickOutcome::Stepped(step) = game.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(step.tick, tick(2));
        assert_eq!(game.view().next_expected_seq_for_tick(tick(2)), Some(5));
        assert_eq!(game.view().next_expected_seq(), Some(0));
        let empty_receipt = game.apply_commands(Vec::new()).unwrap();
        assert_eq!(empty_receipt.target_tick, tick(3));
        assert_eq!(empty_receipt.next_seq, Some(0));
        assert!(game.view().command_ledger().contains_command_id(env4.id()));
        assert!(
            game.view()
                .command_ledger()
                .contains_command_id(CommandId::new(1).unwrap())
        );

        // Exhausted-with-empty-queue softlock state is not representable in a canonical loaded
        // save; the canonical model rejects exhausted snapshots (see exhaustion test).
    }

    #[test]
    fn load_save_rejects_unreachable_state_shapes_ui_mismatch_and_pending_semantics() {
        let base = levelup_game();
        let mut action_save = base.export_save().unwrap();
        action_save = mutate_payload(action_save, |payload| {
            payload.hero.action = Some(ActionState {
                skill: OpeningSkill::FireBolt,
                cooldown: Cooldown::ZERO,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(action_save.clone()),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up has a chosen action already set"
            })
        ));
        // Even with a pending pick, that blocked combination must not be restored.
        let pending = env_with_seq(&base, 10, 0, 0);
        let ledger1 = ledger_from_parts(session(42), &[10], &[(2, 1)]);
        let blocked_pending =
            custom_save_from_game(&base, vec![pending.clone()], ledger1.clone()).unwrap();
        let blocked_pending = mutate_payload(blocked_pending, |payload| {
            payload.hero.action = Some(ActionState {
                skill: OpeningSkill::FireBolt,
                cooldown: Cooldown::ZERO,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(blocked_pending),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up has a chosen action already set"
            })
        ));

        // Opening-pick pending flag inconsistent with LevelUp state/tick.
        let flag_mismatch = save_with_payload(&base, |payload| payload.opening_pick_pending = true);
        assert!(matches!(
            Game::load_synthetic_save(flag_mismatch),
            Err(SaveError::InvalidPayload { .. })
        ));

        // Offer tick/card count/level mismatches.
        let valid_cards = match base.view().state() {
            PlayState::LevelUp(level) => level.cards.clone(),
            _ => unreachable!(),
        };
        let bad_offer_tick = save_with_payload(&base, |payload| {
            payload.state = PlayState::LevelUp(LevelUpState {
                offer_tick: tick(9),
                offer: LevelUpOffer::OpeningFirstPick,
                cards: valid_cards.clone(),
                hand: None,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(bad_offer_tick),
            Err(SaveError::InvalidPayload {
                reason: "level-up offer tick does not match saved tick"
            })
        ));
        let bad_cards = save_with_payload(&base, |payload| {
            payload.state = PlayState::LevelUp(LevelUpState {
                offer_tick: tick(1),
                offer: LevelUpOffer::OpeningFirstPick,
                cards: Vec::new(),
                hand: None,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(bad_cards),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up card count does not match Sorceress trees"
            })
        ));

        // Pending expected_ui_revision must equal saved controller revision when present.
        let ui_mismatch_env = envelope(
            &base,
            10,
            0,
            Some(99),
            tick(2),
            ClientCommand::PickCard { index: 0 },
        );
        let ui_mismatch =
            custom_save_from_game(&base, vec![ui_mismatch_env], ledger1.clone()).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(ui_mismatch),
            Err(SaveError::InvalidPayload {
                reason: "pending command expected_ui_revision does not match saved ui_revision"
            })
        ));
        // None revision is policy-allowed and preserved.
        let none_env = CommandEnvelope::new(
            CommandId::new(10).unwrap(),
            session(42),
            generation(3),
            tick(2),
            0,
            None,
            ClientCommand::PickCard { index: 0 },
        )
        .unwrap();
        let none_revision = custom_save_from_game(&base, vec![none_env], ledger1.clone()).unwrap();
        let loaded_none = Game::load_synthetic_save(none_revision.clone()).unwrap();
        assert_eq!(loaded_none.export_save().unwrap(), none_revision);

        // Canonical ledger snapshot accounting rejects missing/duplicate/unsorted seen history
        // rather than accepting the old loose synthetic arrays.
        let dup_ids = vec![CommandId::new(10).unwrap(), CommandId::new(10).unwrap()];
        assert_eq!(
            CommandLedgerSnapshot::new(
                session(42),
                dup_ids,
                vec![TickSequenceSnapshot::new(
                    tick(2),
                    NextSeqSnapshot::Available(1)
                )],
            ),
            Err(CommandLedgerRestoreError::DuplicateCommandId {
                id: CommandId::new(10).unwrap()
            })
        );
        let unsorted = vec![CommandId::new(11).unwrap(), CommandId::new(10).unwrap()];
        assert!(matches!(
            CommandLedgerSnapshot::new(
                session(42),
                unsorted,
                vec![TickSequenceSnapshot::new(
                    tick(2),
                    NextSeqSnapshot::Available(2)
                )],
            ),
            Err(CommandLedgerRestoreError::CommandIdsOutOfOrder { .. })
        ));
        assert_eq!(
            CommandLedgerSnapshot::new(
                session(42),
                vec![CommandId::new(10).unwrap()],
                vec![TickSequenceSnapshot::new(
                    tick(2),
                    NextSeqSnapshot::Available(2)
                )],
            ),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 1,
                implied_commands: 2
            })
        );

        // Pending card index out of range, unsupported pending command and targeted tick mismatch.
        let bad_index_env = env_with_seq(&base, 10, 0, 3);
        let bad_index = custom_save_from_game(&base, vec![bad_index_env], ledger1.clone()).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(bad_index),
            Err(SaveError::InvalidPayload {
                reason: "pending pick index is outside saved offer"
            })
        ));
        let unsupported_env = CommandEnvelope::new(
            CommandId::new(10).unwrap(),
            session(42),
            generation(3),
            tick(2),
            0,
            Some(base.view().ui_revision().get()),
            ClientCommand::RerollCards,
        )
        .unwrap();
        let unsupported =
            custom_save_from_game(&base, vec![unsupported_env], ledger1.clone()).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(unsupported),
            Err(SaveError::InvalidPayload {
                reason: "unsupported command in pending save queue"
            })
        ));
        let wrong_target_env = env_for_tick(&base, 10, 0, tick(3), 0);
        let ledger_tick3 = ledger_from_parts(session(42), &[10], &[(3, 1)]);
        let wrong_target =
            custom_save_from_game(&base, vec![wrong_target_env], ledger_tick3).unwrap();
        assert!(matches!(
            Game::load_synthetic_save(wrong_target),
            Err(SaveError::PendingTarget { .. })
        ));

        // Tampered Shattered Light rolled/plan seed is rejected by derivation validation.
        let bad_light = save_with_payload(&base, |payload| {
            payload.rng.tamper_light_plan_seed_for_test();
        });
        assert!(matches!(
            Game::load_synthetic_save(bad_light),
            Err(SaveError::Rng(RngError::SeedMismatch { .. }))
        ));
    }

    #[test]
    fn tick_zero_pre_offer_save_valid_and_prechosen_or_skipped_offer_rejected() {
        let base = game();
        let fresh = base.export_save().unwrap();
        assert_eq!(fresh.tick(), Tick::INITIAL);
        assert!(fresh.state().opening_pick_pending);
        assert!(fresh.state().hero.action.is_none());
        assert_eq!(fresh.state().hero.pending_level_ups, 0);
        assert_eq!(fresh.state().rng.gameplay_draws(), 0);

        // The genuine tick-zero pre-offer save round-trips and ticks into the 3-draw opening
        // LevelUp with the canonical hand.
        let loaded = Game::load_synthetic_save(fresh.clone()).unwrap();
        assert_eq!(loaded.export_save().unwrap(), fresh);
        let mut ticking = loaded;
        let TickOutcome::Stepped(step) = ticking.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(step.tick, tick(1));
        assert_eq!(ticking.view().gameplay_draws(), 3);
        let PlayState::LevelUp(level) = &step.post_state else {
            panic!();
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level.cards, SORCERESS_OPENING_HAND.to_vec());
        assert!(!ticking.export_save().unwrap().state().opening_pick_pending);

        // A paused tick-zero pre-offer save remains reachable/valid.
        let mut paused = Game::load_synthetic_save(fresh.clone()).unwrap();
        paused.pause().unwrap();
        assert!(matches!(paused.view().state(), PlayState::Paused));
        let paused_save = paused.export_save().unwrap();
        assert_eq!(
            Game::load_synthetic_save(paused_save.clone())
                .unwrap()
                .export_save()
                .unwrap(),
            paused_save
        );

        // Skipped offer: tick-zero Playing with opening_pick_pending=false is unreachable.
        let skipped = save_with_payload(&base, |payload| payload.opening_pick_pending = false);
        assert!(matches!(
            Game::load_synthetic_save(skipped),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending"
            })
        ));

        // Prechosen first card at tick zero is unreachable.
        let prechosen = save_with_payload(&base, |payload| {
            payload.opening_pick_pending = false;
            payload.hero.action = Some(ActionState {
                skill: OpeningSkill::FireBolt,
                cooldown: Cooldown::ZERO,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(prechosen),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending"
            })
        ));
        let prechosen_with_flag = save_with_payload(&base, |payload| {
            payload.hero.action = Some(ActionState {
                skill: OpeningSkill::ChargedBolt,
                cooldown: Cooldown::ZERO,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(prechosen_with_flag),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must not have a chosen action"
            })
        ));

        // Tick zero cannot already be a LevelUp offer, pending level-ups or prefabricated RNG.
        let tick_zero_levelup = save_with_payload(&base, |payload| {
            payload.state = PlayState::LevelUp(LevelUpState {
                offer_tick: Tick::INITIAL,
                offer: LevelUpOffer::OpeningFirstPick,
                cards: SORCERESS_OPENING_HAND.to_vec(),
                hand: None,
            });
        });
        assert!(matches!(
            Game::load_synthetic_save(tick_zero_levelup),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must be pre-offer playing or paused"
            })
        ));
        let pending_levels = save_with_payload(&base, |payload| payload.hero.pending_level_ups = 1);
        assert!(matches!(
            Game::load_synthetic_save(pending_levels),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must not have pending level-ups"
            })
        ));
        let prefabricated_rng = save_with_payload(&base, |payload| {
            for _ in 0..3 {
                payload.rng.draw_gameplay().unwrap();
            }
        });
        assert!(matches!(
            Game::load_synthetic_save(prefabricated_rng),
            Err(SaveError::InvalidPayload {
                reason: "saved RNG state does not match opening lifecycle draws"
            })
        ));

        // Unreachable prechosen controller constructed through crate-internal test access.
        let mut malformed_game = game();
        malformed_game.opening_pick_pending = false;
        malformed_game.hero.action = Some(ActionState {
            skill: OpeningSkill::FireBolt,
            cooldown: Cooldown::ZERO,
        });
        // Export now refuses loader-rejected states; build the malformed snapshot directly to
        // prove the loader still rejects it and to prove the illicit step without export.
        assert_eq!(
            malformed_game.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending"
            }
        );
        let malformed_tick0_save = raw_save_from_game(&malformed_game, tick(0), |_| {});
        assert!(matches!(
            Game::load_synthetic_save(malformed_tick0_save),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending"
            })
        ));
        let TickOutcome::Stepped(illicit) = malformed_game.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(illicit.tick, tick(1));
        assert!(matches!(illicit.post_state, PlayState::Playing));
        assert_eq!(malformed_game.view().gameplay_draws(), 0);
        assert_eq!(
            malformed_game.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved RNG state does not match opening lifecycle draws"
            }
        );
        let malformed_tick1_save = raw_save_from_game(&malformed_game, tick(1), |_| {});
        assert!(matches!(
            Game::load_synthetic_save(malformed_tick1_save),
            Err(SaveError::InvalidPayload {
                reason: "saved RNG state does not match opening lifecycle draws"
            })
        ));
    }

    #[test]
    fn tick1_levelup_hand_is_canonical_ordered_and_other_hands_rejected() {
        let base = levelup_game();
        let save = base.export_save().unwrap();
        assert_eq!(save.tick(), tick(1));
        assert!(!save.state().opening_pick_pending);
        assert_eq!(save.state().rng.gameplay_draws(), 3);
        let PlayState::LevelUp(level) = &save.state().state else {
            panic!();
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level.offer_tick, tick(1));
        assert_eq!(level.cards, SORCERESS_OPENING_HAND.to_vec());

        let loaded = Game::load_synthetic_save(save.clone()).unwrap();
        let loaded_save = loaded.export_save().unwrap();
        assert_eq!(loaded_save, save);
        let PlayState::LevelUp(loaded_level) = &loaded_save.state().state else {
            panic!();
        };
        assert_eq!(loaded_level.cards, SORCERESS_OPENING_HAND.to_vec());

        // Every 3-tuple of opening-family skill cards is tried: only canonical ordered is accepted.
        let skills = [
            OpeningSkill::FireBolt,
            OpeningSkill::ChargedBolt,
            OpeningSkill::IceBolt,
        ];
        for (a, first) in skills.iter().enumerate() {
            for (b, second) in skills.iter().enumerate() {
                for (c, third) in skills.iter().enumerate() {
                    let trial = mutate_payload(save.clone(), |payload| {
                        if let PlayState::LevelUp(level) = &mut payload.state {
                            level.cards =
                                vec![Card::new(*first), Card::new(*second), Card::new(*third)];
                        }
                    });
                    let canonical = (a, b, c) == (0, 1, 2);
                    if canonical {
                        assert!(Game::load_synthetic_save(trial).is_ok());
                    } else {
                        assert!(
                            matches!(
                                Game::load_synthetic_save(trial),
                                Err(SaveError::InvalidPayload {
                                    reason: "opening level-up cards must be the canonical ordered Sorceress hand"
                                })
                            ),
                            "non-canonical opening hand ({a},{b},{c}) must be rejected"
                        );
                    }
                }
            }
        }

        let wrong_level = mutate_payload(save.clone(), |payload| {
            if let PlayState::LevelUp(level) = &mut payload.state {
                level.cards[1].level = 2;
            }
        });
        assert!(matches!(
            Game::load_synthetic_save(wrong_level),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up card level must be 1"
            })
        ));
        let short_hand = mutate_payload(save.clone(), |payload| {
            if let PlayState::LevelUp(level) = &mut payload.state {
                level.cards.pop();
            }
        });
        assert!(matches!(
            Game::load_synthetic_save(short_hand),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up card count does not match Sorceress trees"
            })
        ));
        // Change the saved tick to 2 (header identity + payload offer tick).
        let (header, mut payload) = save.clone().into_parts();
        if let PlayState::LevelUp(level) = &mut payload.state {
            level.offer_tick = tick(2);
        }
        let tick2_identity = SaveIdentity::new(
            header.session(),
            header.generation(),
            tick(2),
            header.ui_revision(),
        )
        .unwrap();
        let offer_at_tick2 = SaveStateHeader::new(
            header.schema_version(),
            header.content_version().clone(),
            tick2_identity,
            header.resume_support(),
            header.pending_commands().to_vec(),
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .map(|header| SaveState::new(header, payload));
        assert!(matches!(
            Game::load_synthetic_save(offer_at_tick2.unwrap()),
            Err(SaveError::InvalidPayload {
                reason: "opening first-pick offer is only reachable at tick 1"
            })
        ));

        // Tick-1 Playing (post-pick) is reachable only with chosen opening skill at cooldown 0.
        let mut picked = levelup_game();
        picked
            .apply_commands(vec![pick_env(&picked, 1, 0)])
            .unwrap();
        picked.apply_between_tick_commands().unwrap();
        let picked_save = picked.export_save().unwrap();
        assert!(matches!(&picked_save.state().state, PlayState::Playing));
        assert!(Game::load_synthetic_save(picked_save.clone()).is_ok());
        let nonzero_cooldown = mutate_payload(picked_save, |payload| {
            payload
                .hero
                .action
                .as_mut()
                .expect("chosen action")
                .cooldown = Cooldown::from_remaining_units(1_000).unwrap();
        });
        assert!(matches!(
            Game::load_synthetic_save(nonzero_cooldown),
            Err(SaveError::InvalidPayload {
                reason: "first-tick chosen action cooldown must be zero"
            })
        ));
    }

    #[test]
    fn unsupported_non_opening_levelup_is_explicit_and_validated() {
        let scenario = SyntheticScenario {
            pickups: vec![SyntheticPickup {
                id: PickupId::new(5),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario = scenario;
        let mut game = Game::new(init).unwrap();
        let _ = game.step_tick().unwrap(); // tick 1 opening LevelUp; pickup leaves pending level-up
        game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
        game.apply_between_tick_commands().unwrap();
        let TickOutcome::Stepped(report) = game.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(report.tick, tick(2));
        assert!(matches!(
            &report.post_state,
            PlayState::LevelUp(level)
                if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
                    && level.cards.is_empty()
        ));

        let unsupported_save = game.export_save().unwrap();
        let mut loaded = Game::load_synthetic_save(unsupported_save.clone()).unwrap();
        assert_eq!(loaded.export_save().unwrap(), unsupported_save);
        assert!(matches!(
            loaded.view().state(),
            PlayState::LevelUp(level)
                if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
                    && level.cards.is_empty()
                    && level.offer_tick == tick(2)
        ));
        assert!(matches!(
            loaded.step_tick().unwrap(),
            TickOutcome::NoAdvance(_)
        ));
        let rejected = loaded
            .apply_commands(vec![pick_env(&loaded, 9, 0)])
            .unwrap_err();
        assert_eq!(rejected.reasons.len(), 1);
        assert!(matches!(
            rejected.reasons[0].kind,
            CommandRejectKind::StateInconsistent { .. }
        ));

        // Unsupported non-opening offers cannot exist at tick 1, with cards, or without action.
        let (header, mut payload) = unsupported_save.clone().into_parts();
        let tick1_identity = SaveIdentity::new(
            header.session(),
            header.generation(),
            tick(1),
            header.ui_revision(),
        )
        .unwrap();
        if let PlayState::LevelUp(level) = &mut payload.state {
            level.offer_tick = tick(1);
        }
        let at_tick1 = SaveStateHeader::new(
            header.schema_version(),
            header.content_version().clone(),
            tick1_identity,
            header.resume_support(),
            header.pending_commands().to_vec(),
            header.command_ledger().clone(),
            header.presentation_slots().clone(),
        )
        .map(|header| SaveState::new(header, payload));
        assert!(matches!(
            Game::load_synthetic_save(at_tick1.unwrap()),
            Err(SaveError::InvalidPayload {
                reason: "non-opening level-up is only reachable at tick 2 or later"
            })
        ));
        let with_cards = mutate_payload(unsupported_save.clone(), |payload| {
            if let PlayState::LevelUp(level) = &mut payload.state {
                level.cards = vec![Card::new(OpeningSkill::FireBolt)];
            }
        });
        assert!(matches!(
            Game::load_synthetic_save(with_cards),
            Err(SaveError::InvalidPayload {
                reason: "unsupported non-opening level-up must have an empty hand"
            })
        ));
        let no_action = mutate_payload(unsupported_save, |payload| {
            payload.hero.action = None;
        });
        assert!(matches!(
            Game::load_synthetic_save(no_action),
            Err(SaveError::InvalidPayload {
                reason: "non-opening level-up before opening action was chosen"
            })
        ));
    }

    #[test]
    fn exhausted_sequence_cursors_are_explicit_unsupported_at_both_endpoints() {
        // Endpoint 1: snapshot construction/serialization rejects the explicit exhausted cursor.
        let snapshot = CommandLedgerSnapshot::new(
            session(42),
            Vec::new(),
            vec![TickSequenceSnapshot::new(
                tick(2),
                NextSeqSnapshot::Exhausted,
            )],
        );
        assert_eq!(
            snapshot,
            Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence {
                target_tick: tick(2)
            })
        );
        assert!(serde_json::to_string(&NextSeqSnapshot::Exhausted).is_err());
        let exhausted_json = r#"{"session":42,"seen_ids":[],"seq_state":[{"target_tick":2,"next_seq":"exhausted"}]}"#;
        assert!(
            serde_json::from_str::<CommandLedger>(exhausted_json).is_err(),
            "canonical ledger restore must reject exhausted cursors"
        );
        assert!(serde_json::from_str::<CommandLedgerSnapshot>(exhausted_json).is_err());

        // Propagated error mapping: both canonical endpoints surface the same explicit variant.
        let mapped = SaveError::from(CommandLedgerSnapshotError::UnsupportedExhaustedSequence {
            target_tick: tick(2),
        });
        assert_eq!(
            mapped,
            SaveError::UnsupportedExhaustedSequence {
                target_tick: tick(2)
            }
        );
        let mapped_header = SaveError::from(SaveStateError::UnsupportedExhaustedSequence {
            target_tick: tick(2),
        });
        assert_eq!(
            mapped_header,
            SaveError::UnsupportedExhaustedSequence {
                target_tick: tick(2)
            }
        );
        // In-memory exhaustion is only reachable via canonical public admission at u32::MAX
        // (u32::MAX+1 contiguous admissions); the model intentionally exposes no test constructor
        // here. `build_header` calls `ledger.snapshot()?` so that runtime state propagates the
        // typed `UnsupportedExhaustedSequence` boundary rather than resetting to tick zero.

        // Endpoint 2: deserializing a save whose header carries an exhausted ledger is rejected by
        // the canonical model validators; Game::load_* never sees/accepts it.
        let base = levelup_game();
        let save = base.export_save().unwrap();
        let mut value = serde_json::to_value(&save).unwrap();
        value["header"]["command_ledger"]["seq_state"] =
            json!([{"target_tick": 2, "next_seq": "exhausted"}]);
        value["header"]["command_ledger"]["seen_ids"] = json!([]);
        let error = serde_json::from_value::<SaveState<SimSavePayload>>(value).unwrap_err();
        assert!(
            error.to_string().contains("unsupported exhausted sequence"),
            "unexpected exhausted-save error: {error}"
        );

        // The old synthetic snapshot encoding (`expected_seq`/`seen_command_ids` payload fields)
        // is rejected under the stronger canonical model/payload types; the ledger accounting is
        // enforced instead of being weakened.
        let mut old_style = serde_json::to_value(&save).unwrap();
        old_style["state"]["expected_seq"] = json!(null);
        old_style["state"]["seen_command_ids"] = json!([]);
        assert!(
            serde_json::from_value::<SaveState<SimSavePayload>>(old_style).is_err(),
            "legacy synthetic payload fields must not be silently accepted"
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                session(42),
                vec![CommandId::new(1).unwrap()],
                vec![TickSequenceSnapshot::new(
                    tick(2),
                    NextSeqSnapshot::Available(2)
                )],
            ),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 1,
                implied_commands: 2
            })
        );
    }

    #[test]
    fn presentation_slot_allocator_highwater_and_tombstones_roundtrip() {
        let mut game = game();
        let first = game.presentation_slots.allocate().unwrap();
        let second = game.presentation_slots.allocate().unwrap();
        game.presentation_slots.retire(first).unwrap();
        let save = game.export_save().unwrap();
        assert_eq!(save.presentation_slots().generation(), generation(3));
        assert_eq!(save.presentation_slots().allocated_count(), 2);
        assert_eq!(save.presentation_slots().retired_count(), 1);
        assert!(save.presentation_slots().is_retired(first));
        assert!(!save.presentation_slots().is_retired(second));
        let loaded = Game::load_synthetic_save(save.clone()).unwrap();
        let reloaded = loaded.export_save().unwrap();
        assert_eq!(reloaded, save);
        assert!(reloaded.presentation_slots().is_retired(first));
        assert_eq!(reloaded.presentation_slots().allocated_count(), 2);
        // Tombstones survive load: a resumed allocator cannot reuse the retired slot.
        let mut allocator = reloaded.presentation_slots().clone();
        let third = allocator.allocate().unwrap();
        assert_ne!(third.slot, first.slot);
        assert_eq!(third.slot, 2);
    }

    #[test]
    fn verified_content_initial_facts_and_invalid_provenance_are_explicit() {
        // Source-backed manifest imported from pinned-layout HTML through the d2s-content
        // importer algorithm (not hand-assembled typed records).
        let manifest = sorceress_manifest();
        assert_eq!(
            manifest.recompute_content_hash().unwrap(),
            *manifest.content_hash()
        );
        let imported_hash = manifest.content_hash().as_str().to_owned();
        let verified = VerifiedContent::sorceress_act_i(&manifest).unwrap();
        assert_eq!(
            verified.supported_class(),
            d2s_model::SupportedClass::Sorceress
        );
        assert_eq!(verified.supported_act(), d2s_model::SupportedAct::ActI);
        assert_eq!(
            verified.attributes(),
            crate::content::HeroAttributes::new(10, 25, 10, 35)
        );
        assert_eq!(verified.max_life(), 80);
        assert_eq!(verified.hand_size(), 3);
        assert_eq!(verified.tree_count(), 3);
        assert!(verified.one_per_tree());
        assert_eq!(verified.learned_skill_count(), 0);
        assert_eq!(
            verified.content_version().as_str(),
            format!("d2rust.content/1:{imported_hash}")
        );
        // Dynamic importer check: changing the pinned-layout source HTML numbers changes the
        // imported typed facts and verified constructor values (they are parsed, not hardcoded).
        let custom = imported_manifest_with(
            SORCERESS_INPUT,
            "Sorceress",
            [11, 26, 11, 36],
            81,
            "three",
            d2s_content::REFERENCE_BUILD,
            d2s_content::REFERENCE_COMMIT,
        )
        .unwrap();
        let custom_verified = VerifiedContent::sorceress_act_i(&custom).unwrap();
        assert_eq!(
            custom_verified.attributes(),
            crate::content::HeroAttributes::new(11, 26, 11, 36)
        );
        assert_eq!(custom_verified.max_life(), 81);
        let mut custom_init = GameInit::synthetic(0, session(1));
        custom_init.scenario.hero_health = 81;
        let custom_game = Game::new_verified(custom_init, &custom).unwrap();
        assert_eq!(custom_game.view().hero().health.max(), 81);
        assert_eq!(
            custom_game.view().hero().attributes,
            Some(crate::content::HeroAttributes::new(11, 26, 11, 36))
        );

        let (mut verified_run, manifest) = verified_game();
        assert!(verified_run.view().content_verified());
        assert_eq!(
            verified_run.view().content_version(),
            verified.content_version()
        );
        let view = verified_run.view();
        let hero = view.hero();
        assert_eq!(hero.health.current(), 80);
        assert_eq!(hero.health.max(), 80);
        assert_eq!(
            hero.attributes,
            Some(crate::content::HeroAttributes::new(10, 25, 10, 35))
        );
        let projection = verified_run.view().hero_projection();
        assert!(projection.content_verified);
        assert_eq!(projection.health.max(), 80);
        assert_eq!(
            projection.attributes,
            Some(crate::content::HeroAttributes::new(10, 25, 10, 35))
        );
        // Evidence boundary: Energy 35 must NOT be silently projected as max_mana (the Energy ->
        // max mana relation is not established by current content). Mana/max-mana stay typed
        // unavailable on the verified HUD input too.
        let ui = verified_run.view().ui_projection();
        let UiProjectionScreen::Hud(hud) = ui.screen else {
            panic!("initial verified state should project a HUD");
        };
        assert_eq!(hud.life, 80);
        assert_eq!(hud.max_life, 80);
        assert_eq!(
            hud.mana.unavailable_reason(),
            Some(ProjectionUnavailable::ManaRelationNotEvidenced)
        );
        assert_eq!(
            hud.max_mana.unavailable_reason(),
            Some(ProjectionUnavailable::ManaRelationNotEvidenced)
        );
        assert_ne!(hud.max_mana.value(), Some(35));
        // Opening offer still uses the evidenced triple and three draws.
        let TickOutcome::Stepped(step) = verified_run.step_tick().unwrap() else {
            panic!();
        };
        let PlayState::LevelUp(level) = &step.post_state else {
            panic!();
        };
        assert_eq!(level.cards, SORCERESS_OPENING_HAND.to_vec());
        assert_eq!(verified_run.view().gameplay_draws(), 3);

        // Scenario hero health must match the verified content starting life (no hardcoded 100).
        let mut bad_init = GameInit::synthetic(0, session(1));
        bad_init.scenario.hero_health = 100;
        assert_eq!(
            Game::new_verified(bad_init, &manifest).unwrap_err(),
            GameInitError::HeroHealthMismatch {
                expected: 80,
                found: 100
            }
        );

        // Barbarian-only manifest is not the Sorceress/Act I slice.
        let barbarian = barbarian_manifest();
        assert!(matches!(
            VerifiedContent::sorceress_act_i(&barbarian),
            Err(ContentError::Unsupported {
                code: "UNSUPPORTED_CONTENT_SLICE",
                ..
            })
        ));
        let mut init = GameInit::synthetic(0, session(1));
        init.scenario.hero_health = 110;
        assert!(matches!(
            Game::new_verified(init, &barbarian),
            Err(GameInitError::Content(ContentError::Unsupported { .. }))
        ));

        // Content declaring a non-evidenced opening-hand shape (four trees in the source HTML)
        // imports as typed facts but is rejected at the verified constructor boundary.
        let wide_hand = imported_manifest_with(
            SORCERESS_INPUT,
            "Sorceress",
            [10, 25, 10, 35],
            80,
            "four",
            d2s_content::REFERENCE_BUILD,
            d2s_content::REFERENCE_COMMIT,
        )
        .unwrap();
        assert!(matches!(
            VerifiedContent::sorceress_act_i(&wide_hand),
            Err(ContentError::Unsupported {
                code: "CONTENT_SLICE_UNSUPPORTED",
                ..
            })
        ));
        // A zero starting life parsed from source HTML is rejected while extracting the typed
        // initial facts.
        let zero_life = imported_manifest_with(
            SORCERESS_INPUT,
            "Sorceress",
            [10, 25, 10, 35],
            0,
            "three",
            d2s_content::REFERENCE_BUILD,
            d2s_content::REFERENCE_COMMIT,
        )
        .unwrap();
        assert!(matches!(
            VerifiedContent::sorceress_act_i(&zero_life),
            Err(ContentError::FieldInvalid { .. })
        ));

        // Stale-build source pages (20261217.1 footer) are rejected by the real importer before
        // typed content is ever produced; no verified manifest can be built from them.
        let stale = imported_manifest_with(
            SORCERESS_INPUT,
            "Sorceress",
            [10, 25, 10, 35],
            80,
            "three",
            "20261217.1",
            d2s_content::REFERENCE_COMMIT,
        );
        assert!(matches!(
            stale,
            Err(ContentError::Unsupported {
                code: "BUILD_MISMATCH",
                ..
            })
        ));
    }

    /// Optional real-reference integration: run the real d2s-content importer over the pinned
    /// sandbox wiki pages when D2S_REFERENCE_ROOT is set. Without the env var this skips
    /// explicitly (matching d2s-content's own importer integration test); the source-backed
    /// pinned-layout fixture above always exercises the importer algorithm.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn optional_real_reference_sorceress_import_matches_pinned_hash_and_constructor() {
        let Some(root) = std::env::var_os("D2S_REFERENCE_ROOT") else {
            eprintln!(
                "D2S_REFERENCE_ROOT is not set; skipping optional real-reference Sorceress import"
            );
            return;
        };
        assert!(!root.is_empty(), "D2S_REFERENCE_ROOT must not be empty");
        let root_path = std::path::PathBuf::from(&root);
        assert!(
            root_path.is_dir(),
            "D2S_REFERENCE_ROOT must be an existing directory: {}",
            root_path.display()
        );
        let provider = d2s_content::NativeFsProvider::new(Some(&root_path), None).unwrap();
        let imported = import_content_text(
            SORCERESS_INPUT,
            &provider,
            ImportOptions {
                require_build_match: true,
            },
        )
        .unwrap();
        let manifest = imported.content_manifest().unwrap();
        assert_eq!(
            manifest.content_hash().as_str(),
            EXPECTED_SORCERESS_CONTENT_HASH
        );
        let verified = VerifiedContent::sorceress_act_i(manifest).unwrap();
        assert_eq!(
            verified.attributes(),
            crate::content::HeroAttributes::new(10, 25, 10, 35)
        );
        assert_eq!(verified.max_life(), 80);
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario.hero_health = 80;
        let game = Game::new_verified(init, manifest).unwrap();
        assert!(game.view().content_verified());
        assert_eq!(
            game.view().content_version().as_str(),
            format!("d2rust.content/1:{EXPECTED_SORCERESS_CONTENT_HASH}")
        );
        let save = game.export_save().unwrap();
        let json = serde_json::to_string(&save).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        let loaded = Game::load_verified_save(decoded, manifest).unwrap();
        assert_eq!(loaded.export_save().unwrap(), save);
    }

    #[test]
    fn verified_save_roundtrip_json_preserves_ids_state_and_step_outcome() {
        let (mut verified_run, manifest) = verified_game();
        let _ = verified_run.step_tick().unwrap(); // tick 1 opening LevelUp
        let cmd = pick_env(&verified_run, 7, 2); // Ice Bolt
        verified_run.apply_commands(vec![cmd.clone()]).unwrap();
        let save = verified_run.export_save().unwrap();
        assert_eq!(
            save.content_version().as_str(),
            format!("d2rust.content/1:{}", manifest.content_hash().as_str())
        );
        assert_eq!(save.session(), session(42));
        assert_eq!(save.generation(), generation(3));
        assert_eq!(save.tick(), tick(1));
        assert_eq!(save.pending_commands(), std::slice::from_ref(&cmd));

        // Real canonical-model JSON serialization + deserialization + verified load.
        let json = serde_json::to_string(&save).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, save);
        let mut loaded = Game::load_verified_save(decoded, &manifest).unwrap();
        assert_eq!(loaded.view().session_id(), session(42));
        assert_eq!(loaded.view().generation_id(), generation(3));
        assert!(loaded.view().content_verified());
        assert_eq!(loaded.view().ui_revision().get(), save.ui_revision());
        assert_eq!(
            loaded.view().hero().attributes,
            Some(crate::content::HeroAttributes::new(10, 25, 10, 35))
        );
        assert_eq!(loaded.view().hero().health.max(), 80);
        assert_eq!(loaded.view().pending_command_count(), 1);
        assert!(loaded.view().command_ledger().contains_command_id(cmd.id()));
        assert_eq!(loaded.export_save().unwrap(), save);

        // Pending input stays valid; executing the chosen pick and one tick matches the original.
        let original_between = verified_run.apply_between_tick_commands().unwrap();
        let loaded_between = loaded.apply_between_tick_commands().unwrap();
        assert_eq!(loaded_between.applied, original_between.applied);
        assert_eq!(loaded_between.state, original_between.state);
        let TickOutcome::Stepped(original_step) = verified_run.step_tick().unwrap() else {
            panic!();
        };
        let TickOutcome::Stepped(loaded_step) = loaded.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(loaded_step.tick, original_step.tick);
        assert_eq!(loaded_step.post_state, original_step.post_state);
        assert_eq!(loaded_step.events, original_step.events);
        assert_eq!(loaded.view().hero(), verified_run.view().hero());
        assert_eq!(
            loaded.view().rng_snapshots(),
            verified_run.view().rng_snapshots()
        );
        assert_eq!(
            loaded.export_save().unwrap(),
            verified_run.export_save().unwrap()
        );

        // Content identity is enforced at load: synthetic save is not accepted as verified, and
        // verified save is not accepted on the synthetic test path.
        let synthetic = {
            let mut g = game();
            let _ = g.step_tick().unwrap();
            g.export_save().unwrap()
        };
        assert!(matches!(
            Game::load_verified_save(synthetic.clone(), &manifest),
            Err(SaveError::ContentVersion { .. })
        ));
        let verified_save = loaded.export_save().unwrap();
        assert!(matches!(
            Game::load_synthetic_save(verified_save.clone()),
            Err(SaveError::ContentVersion { .. })
        ));
        // Different verified manifest content hash is rejected.
        let barbarian = barbarian_manifest();
        assert!(matches!(
            Game::load_verified_save(verified_save.clone(), &barbarian),
            Err(SaveError::Content(ContentError::Unsupported { .. }))
        ));

        // Saved hero attributes/life must agree with the verified content facts.
        let tampered_attrs = mutate_payload(save.clone(), |payload| {
            payload.hero.attributes = Some(crate::content::HeroAttributes::new(1, 1, 1, 1));
        });
        assert!(matches!(
            Game::load_verified_save(tampered_attrs, &manifest),
            Err(SaveError::InvalidPayload {
                reason: "saved hero attributes do not match verified content"
            })
        ));
        let tampered_life = mutate_payload(save.clone(), |payload| {
            payload.hero.health = Health::full(99).unwrap();
        });
        assert!(matches!(
            Game::load_verified_save(tampered_life, &manifest),
            Err(SaveError::InvalidPayload {
                reason: "saved hero maximum life does not match verified content"
            })
        ));
        // Export from a verified controller is equally symmetric: internal tampering of the
        // verified facts cannot produce a save the loader would reject.
        let (header, payload) = save.clone().into_parts();
        let mut bad_attrs_game =
            Game::load_verified_save(SaveState::new(header.clone(), payload.clone()), &manifest)
                .unwrap();
        bad_attrs_game.hero.attributes = Some(crate::content::HeroAttributes::new(1, 2, 3, 4));
        assert_eq!(
            bad_attrs_game.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved hero attributes do not match verified content"
            }
        );
        let mut bad_life_game =
            Game::load_verified_save(SaveState::new(header, payload), &manifest).unwrap();
        bad_life_game.hero.health = Health::full(99).unwrap();
        assert_eq!(
            bad_life_game.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved hero maximum life does not match verified content"
            }
        );
    }

    #[test]
    fn save_roundtrip_preserves_timers_pickups_and_rng_streams() {
        let scenario = SyntheticScenario {
            timers: vec![
                SyntheticTimer {
                    due_tick: tick(1),
                    effect: GameTimer::Record(1),
                },
                SyntheticTimer {
                    due_tick: tick(1),
                    effect: GameTimer::AddCurrency { amount: 2 },
                },
            ],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(9),
                collect_tick: tick(2),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario = scenario;
        let mut game = Game::new(init).unwrap();
        let save = game.export_save().unwrap();
        let json = serde_json::to_string(&save).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, save);
        let mut loaded = Game::load_synthetic_save(decoded).unwrap();
        let original = game.step_tick().unwrap();
        let restored = loaded.step_tick().unwrap();
        let (TickOutcome::Stepped(a), TickOutcome::Stepped(b)) = (original, restored) else {
            panic!();
        };
        assert_eq!(a.events, b.events);
        assert_eq!(a.post_state, b.post_state);
        assert_eq!(game.export_save().unwrap(), loaded.export_save().unwrap());
        let _ = MAX_SAFE_INTEGER;
    }

    #[test]
    fn timer_counter_safe_bound_near_limit_roundtrip_and_atomic_boundary_failure() {
        let scenario = SyntheticScenario {
            timers: vec![
                SyntheticTimer {
                    due_tick: tick(1),
                    effect: GameTimer::ScheduleDeferred {
                        delay_ticks: 1,
                        tag: 100,
                    },
                },
                SyntheticTimer {
                    due_tick: tick(2),
                    effect: GameTimer::ScheduleDeferred {
                        delay_ticks: 1,
                        tag: 101,
                    },
                },
            ],
            ..SyntheticScenario::default()
        };
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario = scenario;
        let mut game = Game::new(init).unwrap();
        assert_eq!(game.timers.next_counters_for_test(), (2, 2));

        // Near-limit state: both counters share the canonical safe bound. Scheduling at
        // MAX_SAFE_INTEGER - 1 succeeds and moves both to MAX_SAFE_INTEGER (still exportable).
        game.timers.set_next_counters_for_test(MAX_SAFE_INTEGER - 1);
        let TickOutcome::Stepped(report) = game.step_tick().unwrap() else {
            panic!("near-limit timer scheduling should succeed at tick 1");
        };
        assert_eq!(report.tick, tick(1));
        assert_eq!(
            game.timers.next_counters_for_test(),
            (MAX_SAFE_INTEGER, MAX_SAFE_INTEGER)
        );
        // The newly scheduled Record timer received the last safe id/sequence value.
        let scheduled = report
            .events
            .iter()
            .find_map(|event| match event {
                crate::game::SimEvent::TimerScheduledDeferred { timer_id, .. } => Some(*timer_id),
                _ => None,
            })
            .expect("deferred timer scheduled near the boundary");
        assert_eq!(scheduled.get(), MAX_SAFE_INTEGER - 1);

        // Export produces safe, loadable JSON at the boundary and round-trips exactly.
        let after_success = game.export_save().unwrap();
        let json = serde_json::to_string(&after_success).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, after_success);
        let mut loaded = Game::load_synthetic_save(decoded).unwrap();
        assert_eq!(
            loaded.timers.next_counters_for_test(),
            (MAX_SAFE_INTEGER, MAX_SAFE_INTEGER)
        );
        assert_eq!(loaded.export_save().unwrap(), after_success);

        // Resolve the opening pick between ticks on both copies; tick boundary 1 Playing.
        game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
        let between = game.apply_between_tick_commands().unwrap();
        assert!(matches!(between.state, PlayState::Playing));
        loaded
            .apply_commands(vec![pick_env(&loaded, 1, 0)])
            .unwrap();
        let _ = loaded.apply_between_tick_commands().unwrap();
        let before_error = game.export_save().unwrap();
        assert_eq!(loaded.export_save().unwrap(), before_error);
        assert_eq!(
            Game::load_synthetic_save(before_error.clone())
                .unwrap()
                .export_save()
                .unwrap(),
            before_error
        );

        // Tick 2: the action phase would mutate cooldown/currency/foe health, then the second
        // deferred timer tries to schedule with next counters already at MAX_SAFE_INTEGER. That
        // crosses the safe bound and must be rejected atomically BEFORE any Game mutation:
        // queue/timers/RNG/state/pending commands/ledger all roll back to the pre-tick export.
        let rng_before = game.view().rng_snapshots();
        let pending_before = game.view().pending_command_count();
        let foe_before = game.view().foe(FoeId::new(1)).unwrap().health.current();
        let err = game.step_tick().unwrap_err();
        assert_eq!(err, SimError::Timer(TimerError::IdOverflow));
        assert_eq!(game.export_save().unwrap(), before_error);
        assert_eq!(game.view().rng_snapshots(), rng_before);
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().pending_command_count(), pending_before);
        assert_eq!(
            game.view().foe(FoeId::new(1)).unwrap().health.current(),
            foe_before
        );
        assert_eq!(
            game.timers.next_counters_for_test(),
            (MAX_SAFE_INTEGER, MAX_SAFE_INTEGER)
        );
        // Reloaded copy behaves identically and remains export-equal.
        assert_eq!(
            loaded.step_tick().unwrap_err(),
            SimError::Timer(TimerError::IdOverflow)
        );
        assert_eq!(loaded.export_save().unwrap(), before_error);

        // Export must never return an unloadable state: an internally tampered counter above the
        // safe bound fails explicitly instead of emitting unsafe JSON. A save JSON carrying such
        // counters is likewise rejected on load (never clamped/wrapped/reset to zero).
        let mut over_bound = Game::new(GameInit::synthetic(0, session(42))).unwrap();
        over_bound
            .timers
            .set_next_counters_for_test(MAX_SAFE_INTEGER + 1);
        assert_eq!(
            over_bound.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved timer queue counters exceed the exact safe-integer bound"
            }
        );
        let mut tampered = serde_json::to_value(&after_success).unwrap();
        tampered["state"]["timers"]["next_id"] = json!(MAX_SAFE_INTEGER + 1);
        tampered["state"]["timers"]["next_seq"] = json!(MAX_SAFE_INTEGER + 1);
        let tampered_save: SaveState<SimSavePayload> = serde_json::from_value(tampered).unwrap();
        assert_eq!(
            Game::load_synthetic_save(tampered_save).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved timer queue counters exceed the exact safe-integer bound"
            }
        );
    }

    #[test]
    fn saved_pickups_validate_semantics_and_legitimate_states_resume() {
        let base = game();
        let invalid = [
            (
                SyntheticPickup {
                    id: PickupId::new(1),
                    collect_tick: tick(0),
                    effect: PickupEffect::AddXp(0),
                },
                "saved pickup must be due at tick 1 or later",
            ),
            (
                SyntheticPickup {
                    id: PickupId::new(1),
                    collect_tick: tick(0),
                    effect: PickupEffect::AddCurrency(5),
                },
                "saved pickup must be due at tick 1 or later",
            ),
            (
                SyntheticPickup {
                    id: PickupId::new(1),
                    collect_tick: tick(1),
                    effect: PickupEffect::AddXp(0),
                },
                "saved pickup amount must be positive",
            ),
            (
                SyntheticPickup {
                    id: PickupId::new(1),
                    collect_tick: tick(1),
                    effect: PickupEffect::AddCurrency(0),
                },
                "saved pickup amount must be positive",
            ),
        ];
        for (pickup, reason) in invalid {
            let bad = save_with_payload(&base, |payload| payload.pickups = vec![pickup]);
            assert_eq!(
                Game::load_synthetic_save(bad).unwrap_err(),
                SaveError::InvalidPayload { reason }
            );
        }
        let duplicate = save_with_payload(&base, |payload| {
            payload.pickups = vec![
                SyntheticPickup {
                    id: PickupId::new(4),
                    collect_tick: tick(2),
                    effect: PickupEffect::AddXp(3),
                },
                SyntheticPickup {
                    id: PickupId::new(4),
                    collect_tick: tick(3),
                    effect: PickupEffect::AddCurrency(2),
                },
            ];
        });
        assert_eq!(
            Game::load_synthetic_save(duplicate).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved pickups contain a duplicate pickup id"
            }
        );

        // Pickup payload serde is strict: unknown fields/type coercion are rejected, never
        // defaulted or coerced to zero.
        let valid_save = base.export_save().unwrap();
        let mut value = serde_json::to_value(&valid_save).unwrap();
        value["state"]["pickups"] = json!([{
            "id": 9,
            "collect_tick": 2,
            "effect": {"AddXp": 3},
            "unrecognized": true
        }]);
        assert!(serde_json::from_value::<SaveState<SimSavePayload>>(value).is_err());
        for bad_effect in [
            json!({"AddXp": "3"}),
            json!({"AddXp": {"amount": 3}}),
            json!({"AddXp": 1.5}),
            json!({"AddXp": null}),
        ] {
            let mut value = serde_json::to_value(&valid_save).unwrap();
            value["state"]["pickups"] = json!([{
                "id": 9,
                "collect_tick": 2,
                "effect": bad_effect
            }]);
            assert!(
                serde_json::from_value::<SaveState<SimSavePayload>>(value).is_err(),
                "pickup effect must reject malformed/coerced values"
            );
        }
        let mut value = serde_json::to_value(&valid_save).unwrap();
        value["state"]["pickups"] = json!([{
            "id": 9,
            "collect_tick": 2,
            "effect": {"AddXp": 0}
        }]);
        let saved_zero: SaveState<SimSavePayload> = serde_json::from_value(value).unwrap();
        assert_eq!(
            Game::load_synthetic_save(saved_zero).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved pickup amount must be positive"
            }
        );

        // Deterministic property-style check: legitimate pickup/target states across several
        // due ticks and effects survive save/load at every boundary and step identically.
        let effects = [
            PickupEffect::AddCurrency(2),
            PickupEffect::AddXp(3),
            PickupEffect::AddCurrency(1),
        ];
        for (index, effect) in effects.into_iter().enumerate() {
            let due = 1 + index as u64;
            let scenario = SyntheticScenario {
                foes: vec![
                    SyntheticFoe {
                        id: FoeId::new(1),
                        health: 30,
                        distance: 10,
                    },
                    SyntheticFoe {
                        id: FoeId::new(2),
                        health: 30,
                        distance: 61,
                    },
                ],
                pickups: vec![
                    SyntheticPickup {
                        id: PickupId::new(7),
                        collect_tick: tick(due),
                        effect,
                    },
                    SyntheticPickup {
                        id: PickupId::new(8),
                        collect_tick: tick(due + 2),
                        effect: PickupEffect::AddCurrency(1),
                    },
                ],
                ..SyntheticScenario::default()
            };
            let mut init = GameInit::synthetic(0x1234_5678, session(42));
            init.generation = generation(3);
            init.scenario = scenario;
            let mut game = Game::new(init).unwrap();

            // Save at tick 0, JSON round-trip, resume; both step tick 1 identically.
            let save0 = game.export_save().unwrap();
            let decoded: SaveState<SimSavePayload> =
                serde_json::from_str(&serde_json::to_string(&save0).unwrap()).unwrap();
            let mut resumed0 = Game::load_synthetic_save(decoded).unwrap();
            assert_eq!(resumed0.export_save().unwrap(), save0);
            let TickOutcome::Stepped(original1) = game.step_tick().unwrap() else {
                panic!();
            };
            let TickOutcome::Stepped(resumed1) = resumed0.step_tick().unwrap() else {
                panic!();
            };
            assert_eq!(original1.tick, resumed1.tick);
            assert_eq!(original1.events, resumed1.events);
            assert_eq!(original1.post_state, resumed1.post_state);
            assert_eq!(
                game.view().hero().xp,
                resumed0.view().hero().xp,
                "effect {index} tick1 xp"
            );
            assert_eq!(
                game.view().pending_pickups(),
                resumed0.view().pending_pickups()
            );

            // Resolve the opening pick and verify multiple later save/load boundaries preserve
            // pending pickups and produce identical step outcomes.
            game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
            let _ = game.apply_between_tick_commands().unwrap();
            resumed0
                .apply_commands(vec![pick_env(&resumed0, 1, 0)])
                .unwrap();
            let _ = resumed0.apply_between_tick_commands().unwrap();
            assert_eq!(game.export_save().unwrap(), resumed0.export_save().unwrap());
            for _ in 0..3 {
                let save = game.export_save().unwrap();
                let decoded: SaveState<SimSavePayload> =
                    serde_json::from_str(&serde_json::to_string(&save).unwrap()).unwrap();
                let mut reloaded = Game::load_synthetic_save(decoded).unwrap();
                assert_eq!(reloaded.export_save().unwrap(), save);
                assert_eq!(
                    reloaded.view().pending_pickups(),
                    game.view().pending_pickups()
                );
                let TickOutcome::Stepped(original) = game.step_tick().unwrap() else {
                    panic!();
                };
                let TickOutcome::Stepped(restored) = reloaded.step_tick().unwrap() else {
                    panic!();
                };
                assert_eq!(original.tick, restored.tick);
                assert_eq!(original.events, restored.events);
                assert_eq!(original.post_state, restored.post_state);
                assert_eq!(game.view().hero().xp, reloaded.view().hero().xp);
                assert_eq!(game.view().hero().currency, reloaded.view().hero().currency);
                assert_eq!(
                    game.view().pending_pickups(),
                    reloaded.view().pending_pickups()
                );
                assert_eq!(
                    game.view().foes().cloned().collect::<Vec<_>>(),
                    reloaded.view().foes().cloned().collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn saved_timers_validate_semantics_and_strict_serde_fields() {
        let scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::ScheduleDeferred {
                    delay_ticks: 1,
                    tag: 9,
                },
            }],
            ..SyntheticScenario::default()
        };
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario = scenario;
        let game = Game::new(init).unwrap();
        let save = game.export_save().unwrap();
        let value = serde_json::to_value(&save).unwrap();
        assert!(value["state"]["timers"]["active"][0]["payload"]["ScheduleDeferred"].is_object());
        assert!(
            serde_json::from_str::<GameTimer>(
                r#"{"ScheduleDeferred":{"delay_ticks":1,"tag":9,"unrecognized":true}}"#
            )
            .is_err()
        );
        // Structurally invalid schedule-deferred JSON is rejected (unknown field, string/float
        // coercion, missing field, null) including through the full SaveState import path.
        for bad_payload in [
            json!({"ScheduleDeferred": {"delay_ticks": 1, "tag": 9, "unrecognized": true}}),
            json!({"ScheduleDeferred": {"delay_ticks": "1", "tag": 9}}),
            json!({"ScheduleDeferred": {"delay_ticks": 1.5, "tag": 9}}),
            json!({"ScheduleDeferred": {"delay_ticks": 1}}),
            json!({"ScheduleDeferred": {"delay_ticks": null, "tag": 9}}),
            json!({"AddCurrency": {"amount": 0, "unrecognized": true}}),
            json!({"AddCurrency": "0"}),
            json!({"Record": 0, "unrecognized": true}),
        ] {
            let mut mutated = value.clone();
            mutated["state"]["timers"]["active"][0]["payload"] = bad_payload;
            assert!(
                serde_json::from_value::<SaveState<SimSavePayload>>(mutated).is_err(),
                "strict timer payload import must reject unknown/missing/coerced fields"
            );
        }
        // Unknown fields on the serialized timer entry (active and deferred) and timer queue
        // itself are rejected; missing required queue fields are rejected too (no defaulting).
        let mut mutated = value.clone();
        mutated["state"]["timers"]["active"][0]["unrecognized"] = json!(true);
        assert!(serde_json::from_value::<SaveState<SimSavePayload>>(mutated).is_err());
        let mut mutated = value.clone();
        mutated["state"]["timers"]["deferred"] = json!([{
            "id": 3,
            "due": 2,
            "seq": 3,
            "payload": {"Record": 1},
            "unrecognized": true
        }]);
        assert!(serde_json::from_value::<SaveState<SimSavePayload>>(mutated).is_err());
        let mut mutated = value.clone();
        mutated["state"]["timers"]["unrecognized"] = json!(true);
        assert!(serde_json::from_value::<SaveState<SimSavePayload>>(mutated).is_err());
        let mut mutated = value.clone();
        mutated["state"]["timers"]
            .as_object_mut()
            .unwrap()
            .remove("deferred");
        assert!(serde_json::from_value::<SaveState<SimSavePayload>>(mutated).is_err());

        // Semantic construction-equivalent timer checks on saved entries: zero amounts and
        // due tick 0 / unrepresentable deferred delay are rejected (never silent zero effects).
        let mut zero_amount = value.clone();
        zero_amount["state"]["timers"]["active"][0]["payload"] =
            json!({"AddCurrency": {"amount": 0}});
        let zero_save: SaveState<SimSavePayload> = serde_json::from_value(zero_amount).unwrap();
        assert_eq!(
            Game::load_synthetic_save(zero_save).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved timer amount must be positive"
            }
        );
        let mut tick_zero = value.clone();
        tick_zero["state"]["timers"]["active"][0]["due"] = json!(0);
        tick_zero["state"]["timers"]["min_active_due"] = json!(0);
        let tick_zero_save: SaveState<SimSavePayload> = serde_json::from_value(tick_zero).unwrap();
        assert_eq!(
            Game::load_synthetic_save(tick_zero_save).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved timer must be due at tick 1 or later"
            }
        );
        let mut overflow = value.clone();
        overflow["state"]["timers"]["active"][0]["due"] = json!(MAX_SAFE_INTEGER);
        overflow["state"]["timers"]["min_active_due"] = json!(MAX_SAFE_INTEGER);
        overflow["state"]["timers"]["active"][0]["payload"] =
            json!({"ScheduleDeferred": {"delay_ticks": 1, "tag": 9}});
        let overflow_save: SaveState<SimSavePayload> = serde_json::from_value(overflow).unwrap();
        assert_eq!(
            Game::load_synthetic_save(overflow_save).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved timer due tick + delay overflows"
            }
        );
    }

    fn picked_playing_game_at_tick1() -> Game {
        let mut game = game();
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        game
    }

    fn assert_all_json_numbers_safe(value: &Value) {
        match value {
            Value::Number(number) => {
                if let Some(unsigned) = number.as_u64() {
                    assert!(unsigned <= MAX_SAFE_INTEGER, "unsafe JSON u64 {unsigned}");
                } else if let Some(signed) = number.as_i64() {
                    assert!(
                        signed >= -(MAX_SAFE_INTEGER as i64) && signed <= MAX_SAFE_INTEGER as i64,
                        "unsafe JSON i64 {signed}"
                    );
                } else {
                    panic!("unexpected non-integer JSON number {number}");
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_all_json_numbers_safe(item);
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    assert_all_json_numbers_safe(item);
                }
            }
            Value::Null | Value::Bool(_) | Value::String(_) => {}
        }
    }

    #[test]
    fn safe_bounds_reject_unsafe_integers_on_serde_construct_and_export() {
        // `SyntheticRules`: MAX_SAFE + 1 and i64::MAX serialize/deserialize/construct failures.
        for bad_base in [MAX_SAFE_INTEGER as i64 + 1, i64::MAX, i64::MIN] {
            let mut bad_game = game();
            bad_game.rules = SyntheticRules::unchecked_base_cooldown_for_test(bad_base);
            assert_eq!(
                bad_game.export_save().unwrap_err(),
                SaveError::InvalidScenario(ScenarioError::InvalidBaseCooldownUnits(bad_base))
            );
        }
        let base_save = game().export_save().unwrap();
        assert_all_json_numbers_safe(&serde_json::to_value(&base_save).unwrap());
        for bad in [
            json!(MAX_SAFE_INTEGER + 1),
            json!(i64::MAX),
            json!(i64::MIN),
            json!(0),
            json!(-5),
            json!("2500"),
            json!(2500.5),
        ] {
            let mut value = serde_json::to_value(&base_save).unwrap();
            value["state"]["rules"]["base_cooldown_units"] = bad.clone();
            assert!(
                serde_json::from_value::<SaveState<SimSavePayload>>(value).is_err(),
                "rules base_cooldown_units must reject {bad:?}"
            );
        }

        // `Cooldown`: safe bounded construct/arithmetic/serde/export, including negative overshoot.
        let mut tick2_game = picked_playing_game_at_tick1();
        let _ = tick2_game.step_tick().unwrap(); // tick 2 Playing, action cooldown may be nonzero
        let tick2_save = tick2_game.export_save().unwrap();
        assert_all_json_numbers_safe(&serde_json::to_value(&tick2_save).unwrap());
        let json = serde_json::to_string(&tick2_save).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        let loaded = Game::load_synthetic_save(decoded).unwrap();
        assert_eq!(loaded.export_save().unwrap(), tick2_save);
        for bad in [
            json!(MAX_SAFE_INTEGER + 1),
            json!(i64::MAX),
            json!(i64::MIN),
            json!(-(MAX_SAFE_INTEGER as i64) - 1),
            json!("1000"),
            json!(1.5),
            json!(null),
        ] {
            let mut value = serde_json::to_value(&tick2_save).unwrap();
            value["state"]["hero"]["action"]["cooldown"] = bad.clone();
            assert!(
                serde_json::from_value::<SaveState<SimSavePayload>>(value).is_err(),
                "cooldown must reject {bad:?} on deserialize"
            );
        }
        // Internal out-of-range cooldown/serialization is rejected explicitly, never emitted as
        // unsafe JSON.
        assert!(serde_json::to_string(&Cooldown::unchecked_for_test(i64::MAX)).is_err());
        let mut bad_cooldown_game = picked_playing_game_at_tick1();
        let _ = bad_cooldown_game.step_tick().unwrap();
        bad_cooldown_game.hero.action.as_mut().unwrap().cooldown =
            Cooldown::unchecked_for_test(MAX_SAFE_INTEGER as i64 + 1);
        assert_eq!(
            bad_cooldown_game.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "saved cooldown units exceed the safe bounded range"
            }
        );

        // RNG draw counters are bounded safe integers on deserialize/load/export; out-of-range
        // counters are rejected, never truncated/wrapped.
        for stream in ["gameplay", "item_ids", "shattered_light"] {
            for bad in [json!(MAX_SAFE_INTEGER + 1), json!(u64::MAX)] {
                let mut value = serde_json::to_value(&base_save).unwrap();
                value["state"]["rng"][stream]["draws"] = bad.clone();
                assert!(
                    serde_json::from_value::<SaveState<SimSavePayload>>(value).is_err(),
                    "RNG {stream} draws must reject {bad:?}"
                );
            }
        }

        // Timer sequence/id counters and effects remain bounded on load; representable delay
        // addition is checked (existing tests cover semantics; this asserts safe integer export).
        let timer_scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::ScheduleDeferred {
                    delay_ticks: 2,
                    tag: 1,
                },
            }],
            ..SyntheticScenario::default()
        };
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = generation(3);
        init.scenario = timer_scenario;
        let timer_game = Game::new(init).unwrap();
        let timer_save = timer_game.export_save().unwrap();
        assert_all_json_numbers_safe(&serde_json::to_value(&timer_save).unwrap());
        let decoded: SaveState<SimSavePayload> =
            serde_json::from_str(&serde_json::to_string(&timer_save).unwrap()).unwrap();
        assert_eq!(
            Game::load_synthetic_save(decoded)
                .unwrap()
                .export_save()
                .unwrap(),
            timer_save
        );
    }

    #[test]
    fn settled_tick_max_safe_roundtrips_and_rejects_further_step_atomically() {
        let picked = picked_playing_game_at_tick1();
        let base_save = picked.export_save().unwrap();
        let max_tick = tick(MAX_SAFE_INTEGER);
        let identity = SaveIdentity::new(
            base_save.session(),
            base_save.generation(),
            max_tick,
            base_save.ui_revision(),
        )
        .unwrap();
        // Preserve legal recorded command history at the settled boundary: an executed command
        // for the final target tick (MAX_SAFE_INTEGER) alongside earlier-tick history, no pending.
        let boundary_history_ledger =
            ledger_from_parts(session(42), &[1, 2], &[(2, 1), (MAX_SAFE_INTEGER, 1)]);
        let max_save = rebuild_with(
            &base_save,
            SAVE_SCHEMA_VERSION,
            base_save.content_version().clone(),
            identity,
            ResumeSupport::Resumable,
            Vec::new(),
            boundary_history_ledger,
            base_save.presentation_slots().clone(),
        )
        .unwrap();
        assert_eq!(max_save.tick(), max_tick);
        let value = serde_json::to_value(&max_save).unwrap();
        assert_all_json_numbers_safe(&value);
        let decoded: SaveState<SimSavePayload> =
            serde_json::from_str(&serde_json::to_string(&max_save).unwrap()).unwrap();
        assert_eq!(decoded, max_save);

        let mut loaded = Game::load_synthetic_save(decoded).unwrap();
        assert_eq!(loaded.view().tick(), max_tick);
        assert_eq!(loaded.view().next_tick(), None);
        assert_eq!(loaded.view().next_expected_seq(), None);
        assert_eq!(loaded.view().session_id(), session(42));
        assert_eq!(loaded.view().generation_id(), generation(3));
        assert_eq!(loaded.view().ui_revision().get(), max_save.ui_revision());
        assert_eq!(loaded.view().content_version(), max_save.content_version());
        // Recorded ledger history (executed command id + per-tick cursor) and slot allocator
        // identity are preserved exactly at the boundary.
        assert!(
            loaded
                .view()
                .command_ledger()
                .contains_command_id(CommandId::new(1).unwrap())
        );
        assert_eq!(loaded.view().next_expected_seq_for_tick(tick(2)), Some(1));
        assert_eq!(loaded.view().next_expected_seq_for_tick(max_tick), Some(1));
        assert!(
            loaded
                .view()
                .command_ledger()
                .contains_command_id(CommandId::new(2).unwrap())
        );
        assert_eq!(
            loaded.export_save().unwrap(),
            max_save,
            "settled Tick(MAX_SAFE_INTEGER) must round-trip unchanged"
        );

        // A further step fails explicitly and atomically; no pretend invalid tick advances, no
        // wrap to 0, RNG/pending/ledger/state remain exactly as before.
        let before = loaded.export_save().unwrap();
        let rng_before = loaded.view().rng_snapshots();
        let hero_before = loaded.view().hero().clone();
        let foes_before: Vec<_> = loaded.view().foes().cloned().collect();
        assert_eq!(
            loaded.step_tick().unwrap_err(),
            SimError::TickOverflow(NumericError::Overflow)
        );
        assert_eq!(loaded.export_save().unwrap(), before);
        assert_eq!(loaded.view().tick(), max_tick);
        assert_eq!(loaded.view().rng_snapshots(), rng_before);
        assert_eq!(loaded.view().hero(), &hero_before);
        assert_eq!(
            loaded.view().foes().cloned().collect::<Vec<_>>(),
            foes_before
        );
        assert_eq!(loaded.view().pending_command_count(), 0);

        // Between-tick command resolution and host frame catch-up fail explicitly/atomically too.
        assert_eq!(
            loaded.apply_between_tick_commands().unwrap_err(),
            SimError::TickOverflow(NumericError::Overflow)
        );
        assert_eq!(loaded.export_save().unwrap(), before);
        let mut acc = HostFrameAccumulator::new();
        assert_eq!(
            loaded.advance_host_frame(&mut acc, 0.2).unwrap_err(),
            SimError::TickOverflow(NumericError::Overflow)
        );
        assert_eq!(loaded.export_save().unwrap(), before);
        assert_eq!(loaded.view().tick(), max_tick);
        assert_eq!(acc.carry_seconds(), 0.0);
        assert!(!acc.interpolation().active);
        assert!(acc.interpolation().reset_this_frame);

        // Pending future command admission fails explicitly with the model/controller boundary
        // error; no fake wrapped u64 target is recorded or serialized.
        let rejected_env = envelope(
            &loaded,
            99,
            0,
            None,
            max_tick,
            ClientCommand::PickCard { index: 0 },
        );
        let rejection = loaded
            .apply_commands(vec![rejected_env.clone()])
            .unwrap_err();
        assert_eq!(rejection.command_ids, vec![rejected_env.id()]);
        assert!(matches!(
            rejection.reasons[0].kind,
            CommandRejectKind::TickOverflow
        ));
        assert_eq!(loaded.export_save().unwrap(), before);
        assert!(
            !loaded
                .view()
                .command_ledger()
                .contains_command_id(rejected_env.id())
        );

        // A save containing a pending future command at the settled boundary is explicitly
        // rejected rather than requiring/conjuring a wrapped target tick.
        let pending_env = CommandEnvelope::new(
            CommandId::new(77).unwrap(),
            session(42),
            generation(3),
            max_tick,
            0,
            None,
            ClientCommand::PickCard { index: 0 },
        )
        .unwrap();
        let pending_ledger = ledger_from_parts(session(42), &[77], &[(MAX_SAFE_INTEGER, 1)]);
        let pending_header = SaveStateHeader::new(
            SAVE_SCHEMA_VERSION,
            max_save.content_version().clone(),
            SaveIdentity::new(session(42), generation(3), max_tick, max_save.ui_revision())
                .unwrap(),
            ResumeSupport::Resumable,
            vec![pending_env.clone()],
            pending_ledger,
            max_save.presentation_slots().clone(),
        )
        .unwrap();
        let pending_save = SaveState::new(pending_header, max_save.state().clone());
        assert_eq!(
            Game::load_synthetic_save(pending_save).unwrap_err(),
            SaveError::InvalidPayload {
                reason: "pending command cannot target a tick beyond MAX_SAFE_INTEGER"
            }
        );
        // Manually injected internal pending at the boundary cannot be exported either. Use a
        // command id already recorded in the preserved boundary history (id 2) with pending
        // seq 0 covered by that tick's cursor; the boundary check still rejects it before any
        // header serialization.
        let mut injected = Game::load_synthetic_save(max_save.clone()).unwrap();
        let injected_env = CommandEnvelope::new(
            CommandId::new(2).unwrap(),
            session(42),
            generation(3),
            max_tick,
            0,
            None,
            ClientCommand::PickCard { index: 0 },
        )
        .unwrap();
        injected.commands.push_back(injected_env);
        assert_eq!(
            injected.export_save().unwrap_err(),
            SaveError::InvalidPayload {
                reason: "pending command cannot target a tick beyond MAX_SAFE_INTEGER"
            }
        );
    }

    #[test]
    fn ordinary_tick_ui_revision_matches_save_header_and_restored_controller() {
        let mut game = picked_playing_game_at_tick1();
        let revision_after_pick = game.view().ui_revision();
        let mut previous_view = game.view().ui_projection();
        for step in 1..=3u64 {
            let _ = game.step_tick().unwrap();
            let current_view = game.view().ui_projection();
            assert_eq!(
                current_view.revision,
                UiRevision::new(previous_view.revision.get() + 1).unwrap(),
                "ordinary tick {step} must bump revision exactly once"
            );
            match (&previous_view.screen, &current_view.screen) {
                (UiProjectionScreen::Hud(prev), UiProjectionScreen::Hud(cur)) => {
                    assert_ne!(prev, cur, "HUD content must differ when revision changes");
                    assert_eq!(cur.elapsed_ticks, prev.elapsed_ticks + 1);
                }
                other => panic!("expected HUD->HUD for ordinary tick, got {other:?}"),
            }
            previous_view = current_view;
        }
        assert!(game.view().ui_revision() > revision_after_pick);

        // Header identity UI revision exactly matches the authoritative controller view.
        let save = game.export_save().unwrap();
        assert_eq!(save.ui_revision(), game.view().ui_revision().get());
        assert_eq!(save.header().ui_revision(), game.view().ui_revision().get());
        let json = serde_json::to_string(&save).unwrap();
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
        let loaded = Game::load_synthetic_save(decoded).unwrap();
        assert_eq!(
            loaded.view().ui_revision().get(),
            loaded.export_save().unwrap().header().ui_revision()
        );
        assert_eq!(loaded.view().ui_revision().get(), save.ui_revision());
        assert_eq!(loaded.export_save().unwrap(), save);
        // Loading itself does not bump the revision; the next ordinary tick does once.
        let reloaded_revision = loaded.view().ui_revision();
        let mut loaded = loaded;
        let _ = loaded.step_tick().unwrap();
        assert_eq!(
            loaded.view().ui_revision(),
            UiRevision::new(reloaded_revision.get() + 1).unwrap()
        );
    }

    #[test]
    fn deferred_timer_delay_at_tick_boundary_fails_atomically_without_unsafe_addition() {
        let mut game = picked_playing_game_at_tick1();
        {
            let mut phase = game.timers.tick_phase();
            phase
                .schedule(
                    tick(MAX_SAFE_INTEGER - 1),
                    GameTimer::ScheduleDeferred {
                        delay_ticks: 1,
                        tag: 5,
                    },
                )
                .unwrap();
        }
        let base_save = game.export_save().unwrap();
        // Rewind/settle the saved tick at MAX_SAFE_INTEGER - 1: the timer is due at the next
        // executable tick (MAX_SAFE_INTEGER), and its due + delay is representable (MAX_SAFE).
        let identity = SaveIdentity::new(
            session(42),
            generation(3),
            tick(MAX_SAFE_INTEGER - 1),
            base_save.ui_revision(),
        )
        .unwrap();
        let boundary_save = rebuild_with(
            &base_save,
            SAVE_SCHEMA_VERSION,
            base_save.content_version().clone(),
            identity,
            ResumeSupport::Resumable,
            Vec::new(),
            base_save.command_ledger().clone(),
            base_save.presentation_slots().clone(),
        )
        .unwrap();
        let mut loaded = Game::load_synthetic_save(boundary_save.clone()).unwrap();
        assert_eq!(loaded.view().tick(), tick(MAX_SAFE_INTEGER - 1));
        assert_eq!(loaded.view().next_tick(), Some(tick(MAX_SAFE_INTEGER)));
        let before = loaded.export_save().unwrap();
        // At the timer phase now_tick=MAX_SAFE and tick + delay would be MAX_SAFE + 1; must fail
        // explicitly and atomically instead of wrapping or silently scheduling an unsafe tick.
        assert_eq!(
            loaded.step_tick().unwrap_err(),
            SimError::TickOverflow(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(loaded.export_save().unwrap(), before);
        assert_eq!(loaded.view().tick(), tick(MAX_SAFE_INTEGER - 1));
        assert_eq!(loaded.view().pending_timers(), 1);
        assert_eq!(loaded.view().hero().currency, 10);
        assert_eq!(
            loaded.view().foe(FoeId::new(1)).unwrap().health.current(),
            30
        );
    }

    fn normal_export_game_with_guard(expected_ui_revision: Option<u64>, ui_revision: u64) -> Game {
        let profile = NormalProfileIdentity {
            class: d2s_model::SupportedClass::Sorceress,
            act: d2s_model::SupportedAct::ActI,
            base_content_version: ContentVersion::new("d2rust.content/1:normal-export-test")
                .unwrap(),
            opening_content_version: ContentVersion::new(
                "d2rust.content/1:normal-opening-export-test",
            )
            .unwrap(),
            attributes: HeroAttributes::new(10, 25, 10, 35),
            max_life: 80,
            max_mana: 35,
            regular_cast_mana_cost: 0,
            starting_energy: 35,
        };
        let normal = NormalModeState {
            schema_version: crate::game::NORMAL_MODE_SCHEMA_VERSION,
            profile: profile.clone(),
            movement: HeroMovement::INITIAL,
            mana_current: 35,
            mana_max: 35,
            level: 1,
            run_gold: 0,
            kills: 0,
            offer_runtime: None,
        };
        let session_id = session(42);
        let generation_id = generation(0);
        let env = CommandEnvelope::new(
            CommandId::new(1).unwrap(),
            session_id,
            generation_id,
            tick(1),
            0,
            expected_ui_revision,
            ClientCommand::move_direction(65_536, 0).unwrap(),
        )
        .unwrap();
        let mut ledger = CommandLedger::new(session_id);
        ledger.record_batch(std::slice::from_ref(&env)).unwrap();
        Game {
            session_id,
            generation_id,
            tick: Tick::INITIAL,
            state: PlayState::Playing,
            rules: SyntheticRules::default(),
            hero: HeroState {
                health: Health::full(80).unwrap(),
                attributes: Some(profile.attributes),
                currency: 0,
                xp: 0,
                pending_level_ups: 0,
                action: None,
            },
            foes: std::collections::BTreeMap::new(),
            pickups: std::collections::BTreeMap::new(),
            timers: TimerQueue::new(),
            rng: RngStreams::new(0).unwrap(),
            ui_revision: UiRevision::new(ui_revision).unwrap(),
            opening_pick_pending: true,
            commands: std::collections::VecDeque::from([env]),
            ledger,
            presentation_slots: PresentationSlotAllocator::new(generation_id),
            content: ContentIdentity::verified(
                profile.base_content_version.clone(),
                profile.attributes,
                profile.max_life,
            ),
            mode: GameMode::Normal(normal),
            normal_world: None,
            normal_content: None,
            normal_fixture: None,
        }
    }

    #[test]
    fn normal_pending_movement_export_accepts_admission_history_and_rejects_forged_guards() {
        // Admission-time expected_ui_revision (1) remains exportable after pause/resume
        // advances the saved revision (2/3); it is preserved unchanged, never rewritten.
        for saved_ui in [1, 2, 3] {
            let game = normal_export_game_with_guard(Some(1), saved_ui);
            let save = game.export_save().unwrap();
            assert_eq!(save.ui_revision(), saved_ui);
            assert_eq!(save.pending_commands()[0].expected_ui_revision(), Some(1));
        }
        // None guard is also legal and preserved.
        let save = normal_export_game_with_guard(None, 3)
            .export_save()
            .unwrap();
        assert_eq!(save.pending_commands()[0].expected_ui_revision(), None);

        // A future guard is rejected by export validation.
        let future = normal_export_game_with_guard(Some(3), 2);
        assert!(matches!(
            future.export_save(),
            Err(SaveError::InvalidPayload {
                reason: "pending normal movement expected_ui_revision is newer than saved ui_revision"
            })
        ));
        // A guard predating the initial UI revision is rejected by export validation.
        let predate = normal_export_game_with_guard(Some(0), 1);
        assert!(matches!(
            predate.export_save(),
            Err(SaveError::InvalidPayload {
                reason: "pending normal movement expected_ui_revision predates the initial ui revision"
            })
        ));
        // Dead Normal hero with a pending movement command is rejected by export too.
        let mut dead = normal_export_game_with_guard(None, 1);
        dead.hero.health.apply_damage(80);
        assert_eq!(dead.hero.health.current(), 0);
        assert!(matches!(
            dead.export_save(),
            Err(SaveError::InvalidPayload {
                reason: "pending movement command on dead normal hero"
            })
        ));
    }

    #[test]
    fn synthetic_save_payload_wire_bytes_stay_identical_without_optional_normal_fields() {
        #[derive(Serialize)]
        struct LegacySyntheticPayload<'a> {
            state: &'a PlayState,
            rules: &'a SyntheticRules,
            hero: &'a HeroState,
            foes: &'a [FoeState],
            pickups: &'a [SyntheticPickup],
            timers: &'a TimerQueue<GameTimer>,
            rng: &'a RngStreams,
            opening_pick_pending: bool,
        }

        let game = game();
        let save = game.export_save().unwrap();
        let (_, payload) = save.clone().into_parts();
        let encoded_payload = serde_json::to_string(&payload).unwrap();
        let legacy_payload = LegacySyntheticPayload {
            state: &payload.state,
            rules: payload.rules.as_ref().expect("synthetic rules present"),
            hero: &payload.hero,
            foes: &payload.foes,
            pickups: &payload.pickups,
            timers: &payload.timers,
            rng: &payload.rng,
            opening_pick_pending: payload.opening_pick_pending,
        };
        assert_eq!(
            encoded_payload,
            serde_json::to_string(&legacy_payload).unwrap()
        );
        assert!(!encoded_payload.contains("\"normal\""));
        assert!(!encoded_payload.contains("\"rules\":null"));
        assert!(encoded_payload.starts_with("{\"state\":"));
        let encoded_save = serde_json::to_string(&save).unwrap();
        assert!(!encoded_save.contains("\"normal\""));
        let decoded: SaveState<SimSavePayload> = serde_json::from_str(&encoded_save).unwrap();
        assert_eq!(decoded, save);
        assert_eq!(
            Game::load_synthetic_save(decoded)
                .unwrap()
                .export_save()
                .unwrap(),
            save
        );
    }
}
