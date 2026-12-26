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
//! shapes are checked. The payload owns phase, rules, hero/foes, pickups, timers and named RNG
//! streams; the header owns identities, ledger, slots, UI revision and pending commands.
//!
//! Scope honesty: this is a resumable save for the synthetic/verified prototype encounter. The
//! verified slice only fixes initial Sorceress/Act I facts; it does not claim complete Act I or
//! world-replay resumption from the synthetic fixture hero/enemy.

use std::collections::BTreeMap;
use std::fmt;

use d2s_content::{ContentError, ContentManifest};
use d2s_model::{
    CommandEnvelope, CommandLedger, CommandLedgerSnapshotError, CommandSequenceError,
    ContentVersion, NumericError, PresentationSlotAllocator, SaveIdentity, SaveState,
    SaveStateError, SaveStateHeader, Tick,
};
pub use d2s_model::{ResumeSupport, SaveSchemaVersion};
use serde::{Deserialize, Serialize};

use crate::command::ClientCommand;
use crate::content::VerifiedContent;
use crate::cooldown::Cooldown;
use crate::game::{ActionState, Game, HeroState, LevelUpOffer, PlayState};
use crate::opening::{SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT, is_sorceress_opening_skill};
use crate::projection::UiRevision;
use crate::rng::{RngError, RngStreams};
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
    /// Verified `d2s-content` token bound to a manifest content hash.
    Verified { version: ContentVersion },
}

impl ContentIdentity {
    pub(crate) fn synthetic_test_only() -> Self {
        Self::SyntheticTestOnly {
            version: ContentVersion::new(SYNTHETIC_CONTENT_VERSION)
                .expect("synthetic content token is non-empty"),
        }
    }

    pub(crate) fn verified(version: ContentVersion) -> Self {
        Self::Verified { version }
    }

    pub(crate) fn version(&self) -> &ContentVersion {
        match self {
            Self::SyntheticTestOnly { version } | Self::Verified { version } => version,
        }
    }

    pub(crate) fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. })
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
    pub rules: SyntheticRules,
    pub hero: HeroState,
    pub foes: Vec<FoeState>,
    pub pickups: Vec<SyntheticPickup>,
    pub timers: TimerQueue<GameTimer>,
    pub rng: RngStreams,
    pub opening_pick_pending: bool,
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

/// Deterministic RNG state reachable at a post-step boundary under the prototype draw schedule:
/// no gameplay draws before the first step (`Tick(0)`); exactly three gameplay draws for the
/// opening first-choice roll at the end of `Tick(1)`; no other current system draws gameplay,
/// item-id or Shattered Light evidence randomness.
fn expected_rng_for_tick(run_seed: u32, tick: Tick) -> RngStreams {
    let mut rng = RngStreams::new(run_seed);
    if tick != Tick::INITIAL {
        for _ in 0..SORCERESS_TREE_COUNT {
            let _ = rng.draw_gameplay();
        }
    }
    rng
}

/// Validate that a chosen action is one of the Sorceress opening hand's skills.
fn validate_opening_action(action: &ActionState) -> Result<(), SaveError> {
    if !is_sorceress_opening_skill(action.skill) {
        return Err(SaveError::InvalidPayload {
            reason: "chosen action skill is not a Sorceress opening hand skill",
        });
    }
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

    if payload.rng != expected_rng_for_tick(payload.rng.run_seed(), save_tick) {
        return Err(SaveError::InvalidPayload {
            reason: "saved RNG state does not match opening lifecycle draws",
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
    if presentation_slots.generation() != generation {
        return Err(SaveError::InvalidPayload {
            reason: "saved presentation slot allocator generation does not match save generation",
        });
    }
    let ledger: CommandLedger = header.command_ledger().clone();
    if ledger.session() != session {
        return Err(SaveError::InvalidPayload {
            reason: "saved command ledger session does not match save session",
        });
    }
    let pending: Vec<CommandEnvelope> = header.pending_commands().to_vec();
    let next_tick = tick.checked_next().map_err(|_| SaveError::InvalidPayload {
        reason: "tick overflow at next target",
    })?;

    // Semantic pending-envelope checks beyond canonical structural header validation.
    // (Header already validated session/generation/unique id/unique (tick,seq)/ledger coverage.)
    for env in &pending {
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
        if env.target_tick() != next_tick {
            return Err(SaveError::PendingTarget {
                command_id: env.id(),
                expected: next_tick,
                found: env.target_tick(),
            });
        }
    }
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
    validate_pending_suffix(&pending, next_cursor)?;
    payload.rng.validate_saved()?;
    validate_saved_state_shape(&payload, tick)?;

    // Verified/synthetic content consistency of the payload.
    match verified {
        Some(verified) => {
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
        None => {
            if payload.hero.attributes.is_some() {
                return Err(SaveError::InvalidPayload {
                    reason: "synthetic save must not carry verified content attributes",
                });
            }
        }
    }

    // Validate pending payloads against the saved state, controller UI revision and
    // at-most-one card-pick intent policy.
    let mut pick_count = 0usize;
    for env in &pending {
        if let Some(expected_revision) = env.expected_ui_revision()
            && expected_revision != header.ui_revision()
        {
            return Err(SaveError::InvalidPayload {
                reason: "pending command expected_ui_revision does not match saved ui_revision",
            });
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
                _ => {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending pick outside opening level-up state",
                    });
                }
            },
            ClientCommand::RerollCards
            | ClientCommand::SkipCards
            | ClientCommand::BanishCard { .. } => {
                return Err(SaveError::InvalidPayload {
                    reason: "unsupported command in pending save queue",
                });
            }
        }
    }

    // Validate payload rules/timers and rebuild deterministic ordered maps.
    payload.rules.validate()?;
    payload
        .timers
        .validate_saved()
        .map_err(|reason| SaveError::InvalidPayload { reason })?;

    let mut foes = BTreeMap::new();
    for foe in payload.foes {
        if foes.insert(foe.id, foe).is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "saved foes contain a duplicate foe id",
            });
        }
    }
    let mut pickups = BTreeMap::new();
    for pickup in payload.pickups {
        if pickups.insert(pickup.id, pickup).is_some() {
            return Err(SaveError::InvalidPayload {
                reason: "saved pickups contain a duplicate pickup id",
            });
        }
    }
    let content = match verified {
        Some(verified) => ContentIdentity::verified(verified.content_version().clone()),
        None => ContentIdentity::synthetic_test_only(),
    };
    let mut commands = std::collections::VecDeque::new();
    for env in pending {
        commands.push_back(env);
    }
    Ok(Game {
        session_id: session,
        generation_id: generation,
        tick,
        state: payload.state,
        rules: payload.rules,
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
        let payload = SimSavePayload {
            state: self.state.clone(),
            rules: self.rules.clone(),
            hero: self.hero.clone(),
            foes: self.foes.values().cloned().collect(),
            pickups: self.pickups.values().cloned().collect(),
            timers: self.timers.clone(),
            rng: self.rng.clone(),
            opening_pick_pending: self.opening_pick_pending,
        };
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
        check_schema_and_resume(&header)?;
        if header.content_version() != verified.content_version() {
            return Err(SaveError::ContentVersion {
                found: header.content_version().clone(),
                expected: verified.content_version().clone(),
            });
        }
        restore_game(header, payload, Some(&verified))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use d2s_content::{
        ClassId, ContentManifest, RecordData, RecordId, Source, SourceBuild, parse_content_input,
    };
    use d2s_model::{
        CommandId, CommandLedgerRestoreError, CommandLedgerSnapshot, GenerationId, NextSeqSnapshot,
        PresentationSlotAllocator, SaveStateHeader, SessionId, TickSequenceSnapshot,
    };
    use serde_json::json;

    use crate::command::CommandRejectKind;
    use crate::cooldown::Cooldown;
    use crate::game::{
        ActionState, GameInit, GameInitError, LevelUpOffer, LevelUpState, PlayState, TickOutcome,
    };
    use crate::ids::{MAX_SAFE_INTEGER, PickupId, RunSeed, Tick};
    use crate::opening::{Card, OpeningSkill, SORCERESS_OPENING_HAND};
    use crate::projection::{ProjectionUnavailable, UiProjectionScreen};
    use crate::rng::RngStreams;
    use crate::synthetic::{
        GameTimer, Health, PickupEffect, SyntheticPickup, SyntheticScenario, SyntheticTimer,
    };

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

    fn sorceress_manifest() -> ContentManifest {
        real_manifest(SORCERESS_INPUT, true, 10, 25, 10, 35, 80, "sorceress", 3, 3)
    }

    fn barbarian_manifest() -> ContentManifest {
        real_manifest(
            BARBARIAN_INPUT,
            true,
            30,
            20,
            25,
            10,
            110,
            "barbarian",
            3,
            3,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn real_manifest(
        input_text: &str,
        pinned_build: bool,
        strength: u64,
        dexterity: u64,
        vitality: u64,
        energy: u64,
        max_life: u64,
        class_id: &str,
        hand_size: u64,
        tree_count: u64,
    ) -> ContentManifest {
        let input = parse_content_input(input_text).unwrap();
        let build = if pinned_build {
            SourceBuild::from_game_build(
                d2s_content::REFERENCE_BUILD,
                d2s_content::REFERENCE_COMMIT,
            )
            .unwrap()
        } else {
            SourceBuild::from_game_build("20261217.1", d2s_content::REFERENCE_COMMIT).unwrap()
        };
        let sources: Vec<Source> = input
            .sources()
            .iter()
            .map(|spec| {
                Source::new(
                    spec.id().clone(),
                    spec.kind(),
                    spec.uri().clone(),
                    spec.sha256().clone(),
                    spec.bytes(),
                    build.clone(),
                )
                .unwrap()
            })
            .collect();
        let class = ClassId::parse(class_id).unwrap();
        let base = input
            .record_spec(&RecordId::parse(&format!("{class_id}.base_attributes")).unwrap())
            .unwrap()
            .build_fact(RecordData::ClassBaseAttributes {
                class_id: class.clone(),
                strength,
                dexterity,
                vitality,
                energy,
            })
            .unwrap();
        let life = input
            .record_spec(&RecordId::parse(&format!("{class_id}.starting_life")).unwrap())
            .unwrap()
            .build_fact(RecordData::ClassStartingLife {
                class_id: class,
                max_life,
            })
            .unwrap();
        let hand = input
            .record_spec(&RecordId::parse("run.first_hand").unwrap())
            .unwrap()
            .build_fact(RecordData::RunFirstHand {
                hand_size,
                one_per_tree: true,
                tree_count,
            })
            .unwrap();
        let initial = input
            .record_spec(&RecordId::parse("run.initial_skills").unwrap())
            .unwrap()
            .build_fact(RecordData::RunInitialSkills {
                learned_skill_count: 0,
            })
            .unwrap();
        ContentManifest::assemble(
            input.reference().clone(),
            sources,
            vec![base, life, hand, initial],
        )
        .unwrap()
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
        let _ = RngStreams::new(123);
    }

    #[test]
    fn save_roundtrip_preserves_paused_state_and_ui_revision_without_advancing() {
        let mut game = game();
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let paused = game.pause().unwrap();
        let save = game.export_save().unwrap();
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
                let _ = payload.rng.draw_gameplay();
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
        let malformed_tick0_save = malformed_game.export_save().unwrap();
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
        let malformed_tick1_save = malformed_game.export_save().unwrap();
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
                .cooldown = Cooldown::from_remaining_units(1_000);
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
        let manifest = sorceress_manifest();
        assert_eq!(
            manifest.content_hash().as_str(),
            EXPECTED_SORCERESS_CONTENT_HASH
        );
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
            format!("d2rust.content/1:{EXPECTED_SORCERESS_CONTENT_HASH}")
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

        // Content declaring a non-evidenced opening-hand shape is rejected at the verified
        // constructor boundary (not silently accepted as the three-tree slice).
        let wide_hand = real_manifest(SORCERESS_INPUT, true, 10, 25, 10, 35, 80, "sorceress", 4, 3);
        assert!(matches!(
            VerifiedContent::sorceress_act_i(&wide_hand),
            Err(ContentError::Unsupported {
                code: "CONTENT_SLICE_UNSUPPORTED",
                ..
            })
        ));
        // A zero starting life is rejected while extracting the typed initial facts.
        let zero_life = real_manifest(SORCERESS_INPUT, true, 10, 25, 10, 35, 0, "sorceress", 3, 3);
        assert!(matches!(
            VerifiedContent::sorceress_act_i(&zero_life),
            Err(ContentError::FieldInvalid { .. })
        ));

        // Stale-build (unverified) provenance is rejected by the canonical content source
        // validator; a verified ContentManifest cannot be assembled from it, so no shortcut path
        // can feed an unverified manifest into the verified constructor.
        let input = parse_content_input(SORCERESS_INPUT).unwrap();
        let spec = &input.sources()[0];
        let stale_build =
            SourceBuild::from_game_build("20261217.1", d2s_content::REFERENCE_COMMIT).unwrap();
        assert!(!stale_build.matches_pinned());
        let stale_source = Source::new(
            spec.id().clone(),
            spec.kind(),
            spec.uri().clone(),
            spec.sha256().clone(),
            spec.bytes(),
            stale_build,
        )
        .unwrap();
        assert!(matches!(
            stale_source.validate_for_content("sources[0]"),
            Err(ContentError::UnverifiedContent { .. } | ContentError::ProvenanceMismatch { .. })
        ));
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
            format!("d2rust.content/1:{EXPECTED_SORCERESS_CONTENT_HASH}")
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
        let tampered_life = mutate_payload(save, |payload| {
            payload.hero.health = Health::full(99).unwrap();
        });
        assert!(matches!(
            Game::load_verified_save(tampered_life, &manifest),
            Err(SaveError::InvalidPayload {
                reason: "saved hero maximum life does not match verified content"
            })
        ));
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
}
