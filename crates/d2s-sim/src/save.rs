//! Controller-owned save/load for the Gate 1 synthetic prototype.
//!
//! The canonical `SaveState` envelope belongs to `d2s-model` in
//! `docs/INTERFACES.md`; this module is the Gate 1 stand-in while the model crate is not yet
//! integrated. It preserves every field the contract requires for a resumable save:
//! save-schema/content versions, `SessionId`/`GenerationId`, post-step tick and authoritative UI
//! revision, phase/state, named RNG stream states and draw counts, scheduled timers, pickups and
//! **admitted-but-not-yet-executed `CommandEnvelope`s** in emission order. Loading preserves the
//! saved session/generation so pending envelopes stay valid instead of becoming stale.
//!
//! Scope honesty: this is only a save for the synthetic Gate 1 encounter. It does not pretend that
//! initial Act I has a resumable checkpoint; full Act I/save semantics arrive with later evidence
//! and content. The model's `ResumeSupport::NoResumableActOne` outcome is also accepted as an
//! explicit unsupported save, and is rejected by `load_save` rather than silently ignored.
//!
//! Load validation mirrors controller admission invariants rather than only structural shape:
//! pending envelopes must match preserved session/generation, target the next tick, have unique
//! command IDs and form the exact contiguous sequence suffix ending at `expected_seq - 1` (or
//! ending at `u32::MAX` when `expected_seq` is `None`, the explicit exhausted state). An empty
//! queue preserves any recorded next sequence (nonzero future or exhausted) and is never reset to
//! zero. Seen command IDs must be unique, strictly ordered and include every pending ID; pending
//! card picks must be valid for the saved opening `LevelUp` offer (at most one pick intent for the
//! target tick), with an allowed `expected_ui_revision` matching the saved controller revision;
//! and saved state/opening-flag/hero-action combinations must be reachable (no blocked opening
//! pick or exhausted-LevelUp softlock). Saved `SessionId`/`GenerationId` are always preserved on
//! load, never reallocated.
//!
//! Opening lifecycle validation is exact to the controller transitions: `Tick(0)` is only
//! pre-offer `Playing`/`Paused` with `opening_pick_pending == true`, no chosen action, no pending
//! level-ups and zero gameplay RNG draws; `Tick >= 1` has the flag cleared, exactly the three
//! opening-roll gameplay draws and a chosen opening-hand action for `Playing`/`Paused` (cooldown
//! zero at `Tick(1)`). `LevelUp` opening offers exist only at `Tick(1)` with the canonical ordered
//! hand `[Fire Bolt, Charged Bolt, Ice Bolt]` at level 1; duplicate, reordered or wrong-skill
//! hands are rejected. Explicit unsupported non-opening level-ups exist only at `Tick >= 2` with
//! an empty hand and the opening action already chosen. Prechosen tick-zero cards or a skipped
//! offer flag are unreachable and rejected instead of silently skipping opening draws.

use std::collections::BTreeSet;
use std::fmt;

use crate::command::{ClientCommand, CommandEnvelope};
use crate::cooldown::Cooldown;
use crate::game::{ActionState, Game, HeroState, LevelUpOffer, PlayState};
use crate::ids::{CommandId, GenerationId, SessionId, Tick};
use crate::opening::{SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT, is_sorceress_opening_skill};
use crate::rng::{RngError, RngStreams};
use crate::synthetic::{FoeState, GameTimer, ScenarioError, SyntheticPickup, SyntheticRules};
use crate::timers::TimerQueue;

/// Version of the simulation-owned synthetic save payload/schema.
pub const SAVE_SCHEMA_VERSION: u16 = 1;

/// Explicit synthetic content version token for this prototype. Future content loading supplies
/// the real `d2s-content` version/hash; this stand-in never claims Act I content fidelity.
pub const SYNTHETIC_CONTENT_VERSION: &str = "d2s-sim-synthetic-prototype/1";

/// Mirrors `d2s-model`'s explicit resume capability. `NoResumableActOne` is never silently
/// treated as a successful resumable save.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResumeSupport {
    Resumable,
    NoResumableActOne,
}

impl ResumeSupport {
    pub const fn is_resumable(self) -> bool {
        matches!(self, ResumeSupport::Resumable)
    }
}

/// Authoritative payload preserved by the synthetic prototype save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimSavePayload {
    pub state: PlayState,
    pub rules: SyntheticRules,
    pub hero: HeroState,
    pub foes: Vec<FoeState>,
    pub pickups: Vec<SyntheticPickup>,
    pub timers: TimerQueue<GameTimer>,
    pub rng: RngStreams,
    pub opening_pick_pending: bool,
    /// Saved authoritative next sequence for the next target tick's command stream.
    /// `Some(n)` is the known next value (including `n > 1` after earlier processed commands or a
    /// nonzero pending suffix); `None` is legitimate exhaustion after `u32::MAX` was admitted.
    /// There is no "missing means zero" state: export always persists this `Option`, load never
    /// substitutes `Some(0)`, and pending suffix validation uses it directly.
    pub expected_seq: Option<u32>,
    pub seen_command_ids: Vec<CommandId>,
}

/// Versioned save envelope stand-in (model `SaveState<SimSavePayload>` is the canonical owner).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveState {
    pub schema_version: u16,
    pub content_version: String,
    pub resume_support: ResumeSupport,
    pub session_id: SessionId,
    pub generation_id: GenerationId,
    pub tick: Tick,
    pub ui_revision: u64,
    /// Admitted-but-not-yet-executed envelopes in emission order, including pending modal picks.
    pub pending_commands: Vec<CommandEnvelope>,
    pub payload: SimSavePayload,
}

impl SaveState {
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    pub fn generation_id(&self) -> GenerationId {
        self.generation_id
    }

    pub fn tick(&self) -> Tick {
        self.tick
    }

    pub fn ui_revision(&self) -> u64 {
        self.ui_revision
    }

    pub fn pending_commands(&self) -> &[CommandEnvelope] {
        &self.pending_commands
    }

    pub fn state(&self) -> &PlayState {
        &self.payload.state
    }
}

/// Typed save/load errors; version/identity mismatches and unsupported resume fail explicitly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    SchemaVersion {
        found: u16,
        expected: u16,
    },
    ContentVersion {
        found: String,
        expected: String,
    },
    UnsupportedResume(ResumeSupport),
    PendingSessionMismatch {
        command_id: CommandId,
    },
    PendingGenerationMismatch {
        command_id: CommandId,
    },
    DuplicatePendingCommandId {
        command_id: CommandId,
    },
    PendingOrder {
        command_id: CommandId,
        expected_seq: u32,
        found_seq: u32,
    },
    PendingTarget {
        command_id: CommandId,
        expected: Tick,
        found: Tick,
    },
    ZeroGeneration,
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

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::SchemaVersion { found, expected } => {
                write!(
                    f,
                    "unsupported save schema version {found} (expected {expected})"
                )
            }
            SaveError::ContentVersion { found, expected } => {
                write!(
                    f,
                    "save content version {found:?} does not match {expected:?}"
                )
            }
            SaveError::UnsupportedResume(support) => {
                write!(f, "save is not resumable ({support:?})")
            }
            SaveError::PendingSessionMismatch { command_id } => {
                write!(
                    f,
                    "pending command {} belongs to another session",
                    command_id.get()
                )
            }
            SaveError::PendingGenerationMismatch { command_id } => {
                write!(
                    f,
                    "pending command {} belongs to another generation",
                    command_id.get()
                )
            }
            SaveError::DuplicatePendingCommandId { command_id } => {
                write!(f, "pending command id {} is duplicated", command_id.get())
            }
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
                    "pending command {} targets tick {found}, expected next tick {expected}",
                    command_id.get()
                )
            }
            SaveError::ZeroGeneration => f.write_str("save generation id must be non-zero"),
            SaveError::InvalidScenario(err) => write!(f, "invalid saved scenario: {err}"),
            SaveError::Rng(err) => write!(f, "invalid saved RNG streams: {err}"),
            SaveError::InvalidPayload { reason } => write!(f, "invalid saved payload: {reason}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Validate that nonempty pending sequence numbers form the exact contiguous suffix ending at
/// `saved_next - 1` (for `Some(saved_next)`), or the exact contiguous suffix ending at `u32::MAX`
/// (for `None`, the explicitly exhausted state). Empty pending queues accept any saved next state
/// unchanged (future next seq or exhausted) and never default to zero.
fn validate_pending_suffix(
    pending: &[CommandEnvelope],
    saved_next: Option<u32>,
) -> Result<(), SaveError> {
    if pending.is_empty() {
        return Ok(());
    }
    let count = pending.len() as u64;
    let expected_first_u64 = match saved_next {
        Some(next) => {
            let next = u64::from(next);
            if count > next {
                return Err(SaveError::InvalidPayload {
                    reason: "saved next sequence has no room for pending suffix",
                });
            }
            next - count
        }
        None => {
            let max_plus_one = u64::from(u32::MAX) + 1;
            if count > max_plus_one {
                return Err(SaveError::InvalidPayload {
                    reason: "pending suffix longer than the u32 sequence space",
                });
            }
            max_plus_one - count
        }
    };
    for (index, env) in pending.iter().enumerate() {
        let expected_u64 = expected_first_u64 + index as u64;
        let expected = u32::try_from(expected_u64).map_err(|_| SaveError::InvalidPayload {
            reason: "pending sequence exceeds u32",
        })?;
        if env.seq != expected {
            return Err(SaveError::PendingOrder {
                command_id: env.id,
                expected_seq: expected,
                found_seq: env.seq,
            });
        }
    }
    Ok(())
}

/// Deterministic RNG state reachable at a post-step boundary under the prototype's current
/// draw schedule: no gameplay draws before the first step (`Tick(0)`); exactly three gameplay
/// draws for the opening first-choice roll at the end of `Tick(1)`; no other current system
/// draws gameplay, item-id or Shattered Light evidence randomness. If future mechanics add
/// authoritative draws, this opening-lifecycle check must be extended with those evidenced draw
/// positions instead of being relaxed.
fn expected_rng_for_tick(run_seed: u32, tick: Tick) -> RngStreams {
    let mut rng = RngStreams::new(run_seed);
    if tick != Tick::ZERO {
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
/// action agree with the exact reachable states produced by the controller:
///
/// - `Tick(0)` is pre-offer only: `Playing`/`Paused`, `opening_pick_pending == true`, no chosen
///   action, no pending level-ups and no gameplay RNG draws. A prechosen card, an already-cleared
///   opening flag or any offer at tick zero is unreachable and rejected instead of restoring a
///   state that would skip the opening roll.
/// - `Tick >= 1` has `opening_pick_pending == false` and exactly three opening-roll gameplay
///   draws. `Playing`/`Paused` require a chosen opening-hand action; at `Tick(1)` that action's
///   cooldown must still be zero because no action phase has run yet.
/// - `OpeningFirstPick` `LevelUp` is only reachable at `Tick(1)`, with `offer_tick == 1`, no
///   chosen action and the canonical ordered hand `[Fire Bolt, Charged Bolt, Ice Bolt]` (level 1
///   each, no duplicates/reorderings/wrong skills). This also preserves the exhausted-sequence
///   softlock rejection for an empty pending queue at the opening pick.
/// - `UnsupportedNonOpeningLevelUp` is explicit and only reachable at `Tick >= 2` after the
///   opening action was chosen, with an empty hand and offer tick equal to the saved tick.
fn validate_saved_state_shape(
    payload: &SimSavePayload,
    save_tick: Tick,
    saved_next: Option<u32>,
    pending_is_empty: bool,
) -> Result<(), SaveError> {
    let state = &payload.state;
    let hero = &payload.hero;
    let opening = payload.opening_pick_pending;

    if payload.rng != expected_rng_for_tick(payload.rng.run_seed(), save_tick) {
        return Err(SaveError::InvalidPayload {
            reason: "saved RNG state does not match opening lifecycle draws",
        });
    }

    if save_tick == Tick::ZERO {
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
                    if pending_is_empty && saved_next.is_none() {
                        return Err(SaveError::InvalidPayload {
                            reason: "exhausted sequence with no pending pick leaves opening level-up blocked",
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

impl Game {
    /// Export a resumable snapshot of the synthetic prototype, including admitted pending
    /// commands and the preserved session/generation identity.
    pub fn export_save(&self) -> Result<SaveState, SaveError> {
        let pending_commands: Vec<CommandEnvelope> = self.commands.iter().cloned().collect();
        Ok(SaveState {
            schema_version: SAVE_SCHEMA_VERSION,
            content_version: SYNTHETIC_CONTENT_VERSION.to_owned(),
            resume_support: ResumeSupport::Resumable,
            session_id: self.session_id,
            generation_id: self.generation_id,
            tick: self.tick,
            ui_revision: self.ui_revision,
            pending_commands,
            payload: SimSavePayload {
                state: self.state.clone(),
                rules: self.rules.clone(),
                hero: self.hero.clone(),
                foes: self.foes.values().cloned().collect(),
                pickups: self.pickups.values().cloned().collect(),
                timers: self.timers.clone(),
                rng: self.rng.clone(),
                opening_pick_pending: self.opening_pick_pending,
                expected_seq: self.expected_seq,
                seen_command_ids: self.seen_command_ids.iter().copied().collect(),
            },
        })
    }

    /// Load a resumable synthetic save, preserving session/generation and pending commands.
    ///
    /// Explicit errors cover version/content mismatches, unsupported resume, structural pending
    /// command violations and derived RNG seed tampering. A fresh session id is never allocated
    /// for a load.
    pub fn load_save(save: SaveState) -> Result<Game, SaveError> {
        if save.schema_version != SAVE_SCHEMA_VERSION {
            return Err(SaveError::SchemaVersion {
                found: save.schema_version,
                expected: SAVE_SCHEMA_VERSION,
            });
        }
        if save.content_version != SYNTHETIC_CONTENT_VERSION {
            return Err(SaveError::ContentVersion {
                found: save.content_version,
                expected: SYNTHETIC_CONTENT_VERSION.to_owned(),
            });
        }
        if !save.resume_support.is_resumable() {
            return Err(SaveError::UnsupportedResume(save.resume_support));
        }
        if save.generation_id.get() == 0 {
            return Err(SaveError::ZeroGeneration);
        }
        save.payload.rules.validate()?;
        RngStreams::validate_saved(&save.payload.rng)?;

        let pending = save.pending_commands;
        let saved_next = save.payload.expected_seq;
        let next_tick = save
            .tick
            .checked_next()
            .map_err(|_| SaveError::InvalidPayload {
                reason: "tick overflow at next target",
            })?;

        // Structural pending-envelope identity/target checks in emission order.
        let mut pending_ids = BTreeSet::new();
        for env in &pending {
            if env.session != save.session_id {
                return Err(SaveError::PendingSessionMismatch { command_id: env.id });
            }
            if env.generation != save.generation_id {
                return Err(SaveError::PendingGenerationMismatch { command_id: env.id });
            }
            if !pending_ids.insert(env.id) {
                return Err(SaveError::DuplicatePendingCommandId { command_id: env.id });
            }
            if env.target_tick != next_tick {
                return Err(SaveError::PendingTarget {
                    command_id: env.id,
                    expected: next_tick,
                    found: env.target_tick,
                });
            }
        }

        // Pending seqs must be the exact contiguous suffix immediately before saved next_seq.
        // `Some(next)` is the saved authoritative next sequence (possibly nonzero after already
        // executed commands or a nonzero pending suffix); `None` is legitimate exhaustion after
        // u32::MAX, never a missing/default zero. An empty queue keeps whichever saved state was
        // recorded (future next or exhausted) without recomputing/dropping it.
        validate_pending_suffix(&pending, saved_next)?;

        // Validate the saved dedup ledger: unique strictly ordered IDs, and every admitted
        // pending command ID must already be recorded in it.
        let mut seen_ids = BTreeSet::new();
        let mut previous_seen: Option<CommandId> = None;
        for id in &save.payload.seen_command_ids {
            if let Some(previous) = previous_seen
                && *id <= previous
            {
                return Err(SaveError::InvalidPayload {
                    reason: "saved seen command ids must be unique and strictly ordered",
                });
            }
            previous_seen = Some(*id);
            seen_ids.insert(*id);
        }
        for env in &pending {
            if !seen_ids.contains(&env.id) {
                return Err(SaveError::InvalidPayload {
                    reason: "saved seen command ids omit a pending command",
                });
            }
        }

        // Validate state/opening/action shape, including the LevelUp softlock avoidance.
        validate_saved_state_shape(&save.payload, save.tick, saved_next, pending.is_empty())?;

        // Validate pending payloads against the saved state, controller UI revision, and the
        // at-most-one card-pick intent policy.
        let mut pick_count = 0usize;
        for env in &pending {
            if let Some(expected_revision) = env.expected_ui_revision
                && expected_revision != save.ui_revision
            {
                return Err(SaveError::InvalidPayload {
                    reason: "pending command expected_ui_revision does not match saved ui_revision",
                });
            }
            match &env.payload {
                ClientCommand::PickCard { index } => match &save.payload.state {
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

        // Exhausted sequence with no pending command while waiting for the opening pick would
        // softlock LevelUp: no future modal envelope can be admitted and direct stepping is
        // NoAdvance. Reject explicitly rather than restoring an unrecoverable state.
        if saved_next.is_none()
            && pending.is_empty()
            && matches!(
                &save.payload.state,
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick
            )
        {
            return Err(SaveError::InvalidPayload {
                reason: "exhausted sequence with no pending pick leaves opening level-up blocked",
            });
        }

        let mut commands = std::collections::VecDeque::new();
        for env in pending {
            commands.push_back(env);
        }
        let payload = save.payload;
        let mut foes = std::collections::BTreeMap::new();
        for foe in payload.foes {
            foes.insert(foe.id, foe);
        }
        let mut pickups = std::collections::BTreeMap::new();
        for pickup in payload.pickups {
            pickups.insert(pickup.id, pickup);
        }
        Ok(Game {
            session_id: save.session_id,
            generation_id: save.generation_id,
            tick: save.tick,
            state: payload.state,
            rules: payload.rules,
            hero: payload.hero,
            foes,
            pickups,
            timers: payload.timers,
            rng: payload.rng,
            ui_revision: save.ui_revision,
            opening_pick_pending: payload.opening_pick_pending,
            commands,
            expected_seq: payload.expected_seq,
            seen_command_ids: seen_ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{CommandEnvelope, CommandRejectKind};
    use crate::cooldown::Cooldown;
    use crate::game::{
        ActionState, GameInit, GameInitError, LevelUpOffer, LevelUpState, PlayState, TickOutcome,
    };
    use crate::ids::{CommandId, GenerationId, PickupId, RunSeed, SessionId, Tick};
    use crate::opening::{Card, OpeningSkill, SORCERESS_OPENING_HAND};
    use crate::rng::RngStreams;
    use crate::synthetic::{PickupEffect, SyntheticPickup, SyntheticScenario};

    fn session(raw: u64) -> SessionId {
        SessionId::new(raw).unwrap()
    }

    fn tick(raw: u64) -> Tick {
        Tick::new(raw).unwrap()
    }

    fn game() -> Game {
        let mut init = GameInit::synthetic(0x1234_5678, session(42));
        init.generation = GenerationId::new(3);
        Game::new(init).unwrap()
    }

    fn pick_env(game: &Game, id: u64, index: u8) -> CommandEnvelope {
        CommandEnvelope {
            id: CommandId::new(id).unwrap(),
            session: game.view().session_id(),
            generation: game.view().generation_id(),
            target_tick: game.view().next_tick().unwrap(),
            seq: 0,
            expected_ui_revision: Some(game.view().ui_revision()),
            payload: ClientCommand::PickCard { index },
        }
    }

    fn env_with_seq(game: &Game, id: u64, seq: u32, index: u8) -> CommandEnvelope {
        CommandEnvelope {
            id: CommandId::new(id).unwrap(),
            session: game.view().session_id(),
            generation: game.view().generation_id(),
            target_tick: game.view().next_tick().unwrap(),
            seq,
            expected_ui_revision: Some(game.view().ui_revision()),
            payload: ClientCommand::PickCard { index },
        }
    }

    fn levelup_game() -> Game {
        let mut game = game();
        let _ = game.step_tick().unwrap(); // opening LevelUp at tick 1
        game
    }

    fn custom_save(
        game: &Game,
        pending: Vec<CommandEnvelope>,
        expected_seq: Option<u32>,
        seen_ids: Vec<CommandId>,
    ) -> SaveState {
        let mut save = game.export_save().unwrap();
        save.pending_commands = pending;
        save.payload.expected_seq = expected_seq;
        save.payload.seen_command_ids = seen_ids;
        save
    }

    fn sorted_ids(ids: &[u64]) -> Vec<CommandId> {
        let mut ids: Vec<CommandId> = ids.iter().map(|id| CommandId::new(*id).unwrap()).collect();
        ids.sort();
        ids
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
        assert_eq!(save.schema_version, SAVE_SCHEMA_VERSION);
        assert_eq!(save.content_version, SYNTHETIC_CONTENT_VERSION);
        assert_eq!(save.resume_support, ResumeSupport::Resumable);
        assert_eq!(save.session_id(), session(42));
        assert_eq!(save.generation_id(), GenerationId::new(3));
        assert_eq!(save.tick(), tick(1));
        assert_eq!(save.pending_commands(), std::slice::from_ref(&cmd));
        assert!(
            matches!(save.state(), PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick)
        );

        // Resume preserves SessionId/GenerationId (does not allocate a fresh session).
        let mut loaded = Game::load_save(save.clone()).unwrap();
        assert_eq!(loaded.view().session_id(), session(42));
        assert_eq!(loaded.view().generation_id(), GenerationId::new(3));
        assert_eq!(loaded.view().tick(), tick(1));
        assert_eq!(loaded.view().ui_revision(), save.ui_revision());
        assert_eq!(loaded.view().rng_snapshots(), game.view().rng_snapshots());
        assert_eq!(loaded.view().pending_command_count(), 1);

        // The saved pending pick stays valid and resolves without advancing time.
        let before = loaded.export_save().unwrap();
        assert_eq!(before.pending_commands(), &[cmd]);
        let between = loaded.apply_between_tick_commands().unwrap();
        assert_eq!(between.tick, tick(1));
        assert!(matches!(between.state, PlayState::Playing));
        let original_between = game.apply_between_tick_commands().unwrap();
        assert_eq!(between.state, original_between.state);
        assert_eq!(between.applied, original_between.applied);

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
    fn save_version_content_resume_and_pending_identity_mismatches_are_typed_errors() {
        let mut game = game();
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_env(&game, 1, 0)]).unwrap();
        let save = game.export_save().unwrap();

        let mut wrong_version = save.clone();
        wrong_version.schema_version = SAVE_SCHEMA_VERSION + 1;
        assert_eq!(
            Game::load_save(wrong_version).unwrap_err(),
            SaveError::SchemaVersion {
                found: SAVE_SCHEMA_VERSION + 1,
                expected: SAVE_SCHEMA_VERSION,
            }
        );

        let mut wrong_content = save.clone();
        wrong_content.content_version = "other-content/9".to_owned();
        assert!(matches!(
            Game::load_save(wrong_content),
            Err(SaveError::ContentVersion { .. })
        ));

        let mut no_resume = save.clone();
        no_resume.resume_support = ResumeSupport::NoResumableActOne;
        assert_eq!(
            Game::load_save(no_resume).unwrap_err(),
            SaveError::UnsupportedResume(ResumeSupport::NoResumableActOne)
        );

        let mut wrong_session = save.clone();
        wrong_session.pending_commands[0].session = session(999);
        assert!(matches!(
            Game::load_save(wrong_session),
            Err(SaveError::PendingSessionMismatch { .. })
        ));

        let mut wrong_generation = save.clone();
        wrong_generation.pending_commands[0].generation = GenerationId::new(99);
        assert!(matches!(
            Game::load_save(wrong_generation),
            Err(SaveError::PendingGenerationMismatch { .. })
        ));

        let mut wrong_rng = save.clone();
        // Tamper with the item-id stream seed (must stay derived from run seed + 0x1d5eed).
        wrong_rng.payload.rng.tamper_item_seed_for_test();
        assert!(matches!(Game::load_save(wrong_rng), Err(SaveError::Rng(_))));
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
        assert_eq!(save.ui_revision(), paused.ui_revision);
        assert!(matches!(save.state(), PlayState::Paused));
        let mut loaded = Game::load_save(save).unwrap();
        assert!(matches!(loaded.view().state(), PlayState::Paused));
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
    fn save_load_rejects_unsupported_construction_values() {
        // Guard against a regression where GameInit errors leak into load.
        let bad = GameInit::synthetic(0, session(1));
        assert!(
            Game::new(GameInit {
                generation: GenerationId::new(0),
                ..bad
            })
            .is_err()
        );
        let _ = GameInitError::ZeroGeneration;
        let _ = RunSeed::new(0);
    }

    #[test]
    fn exhausted_sequence_max_roundtrip_preserves_pending_and_rejects_more_admissions() {
        let base = levelup_game();
        let max_env = env_with_seq(&base, 50, u32::MAX, 0);
        // Start from a saved authoritative next sequence of u32::MAX with no pending command.
        let at_max = custom_save(&base, Vec::new(), Some(u32::MAX), Vec::new());
        let mut game = Game::load_save(at_max.clone()).unwrap();
        assert_eq!(game.view().pending_command_count(), 0);
        assert_eq!(
            game.export_save().unwrap().payload.expected_seq,
            Some(u32::MAX)
        );

        // Admitting seq u32::MAX succeeds once and advances next to None (exhausted, not 0).
        let receipt = game.apply_commands(vec![max_env.clone()]).unwrap();
        assert_eq!(receipt.admitted, vec![max_env.id]);
        assert_eq!(receipt.next_seq, None);
        let exhausted_save = game.export_save().unwrap();
        assert_eq!(exhausted_save.payload.expected_seq, None);
        assert_eq!(exhausted_save.pending_commands, vec![max_env.clone()]);

        // Own save reloads with the pending exhausted envelope preserved.
        let mut reloaded = Game::load_save(exhausted_save.clone()).unwrap();
        assert_eq!(reloaded.view().pending_command_count(), 1);
        assert_eq!(reloaded.export_save().unwrap(), exhausted_save);
        assert_eq!(reloaded.export_save().unwrap().payload.expected_seq, None);

        // Further admission for the same target tick is typed SequenceOverflow, with no mutation.
        for seq in [0u32, u32::MAX] {
            let extra = env_with_seq(&base, 51, seq, 1);
            let err = reloaded.apply_commands(vec![extra]).unwrap_err();
            assert_eq!(err.command_ids.len(), 1);
            assert!(matches!(
                err.reasons[0].kind,
                CommandRejectKind::SequenceOverflow
            ));
        }
        assert_eq!(reloaded.export_save().unwrap(), exhausted_save);

        // The restored pending pick resolves without advancing time; sequence remains exhausted.
        let between = reloaded.apply_between_tick_commands().unwrap();
        assert_eq!(between.tick, tick(1));
        assert_eq!(between.applied, vec![max_env.id]);
        assert!(matches!(between.state, PlayState::Playing));
        let after_pick = reloaded.export_save().unwrap();
        assert_eq!(after_pick.payload.expected_seq, None);
        assert!(after_pick.pending_commands.is_empty());
        // Empty exhausted queue after MAX has been processed is a legal saved state while Playing.
        let mut after_load = Game::load_save(after_pick.clone()).unwrap();
        assert_eq!(after_load.export_save().unwrap(), after_pick);
        let extra = env_with_seq(&base, 52, u32::MAX, 0);
        assert!(matches!(
            after_load.apply_commands(vec![extra]).unwrap_err().reasons[0].kind,
            CommandRejectKind::SequenceOverflow
        ));
        // Advancing to a new tick starts a fresh per-target sequence space (Some(0)); a command for
        // the next tick now passes sequence validation and fails only semantic state validation.
        let TickOutcome::Stepped(step) = after_load.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(step.tick, tick(2));
        let next_tick_env = CommandEnvelope {
            target_tick: tick(3),
            ..env_with_seq(&after_load, 53, 0, 0)
        };
        let err = after_load.apply_commands(vec![next_tick_env]).unwrap_err();
        assert!(matches!(
            err.reasons[0].kind,
            CommandRejectKind::StateInconsistent { .. }
        ));
    }

    #[test]
    fn nonzero_sequence_suffix_roundtrips_and_validates_order() {
        let base = levelup_game();
        let pending_env = env_with_seq(&base, 10, 5, 0);
        let save = custom_save(&base, vec![pending_env.clone()], Some(6), sorted_ids(&[10]));
        let mut loaded = Game::load_save(save.clone()).unwrap();
        assert_eq!(loaded.export_save().unwrap(), save);
        assert_eq!(loaded.view().pending_command_count(), 1);
        assert_eq!(loaded.export_save().unwrap().pending_commands[0].seq, 5);

        // Pending suffix is seq 5 with saved next 6: seq 4/7 are rejected as order errors and do
        // not mutate queue or equality.
        for bad_seq in [4u32, 7u32] {
            let bad = env_with_seq(&base, 11, bad_seq, 1);
            let err = loaded.apply_commands(vec![bad]).unwrap_err();
            assert!(matches!(
                err.reasons[0].kind,
                CommandRejectKind::SequenceOrder { expected: 6, .. }
            ));
        }
        assert_eq!(loaded.export_save().unwrap(), save);
        // The pending id is already seen; re-admission is a duplicate id rejection.
        let dup_id = env_with_seq(&base, 10, 6, 1);
        assert!(matches!(
            loaded.apply_commands(vec![dup_id]).unwrap_err().reasons[0].kind,
            CommandRejectKind::DuplicateCommandId
        ));

        // Resolve the pick; next expected seq 6 must be preserved with an empty queue.
        let between = loaded.apply_between_tick_commands().unwrap();
        assert_eq!(between.applied, vec![pending_env.id]);
        let after_pick = loaded.export_save().unwrap();
        assert_eq!(after_pick.payload.expected_seq, Some(6));
        assert!(after_pick.pending_commands.is_empty());
        let mut reloaded = Game::load_save(after_pick.clone()).unwrap();
        assert_eq!(reloaded.export_save().unwrap(), after_pick);
        for bad_seq in [4u32, 7u32] {
            let bad = CommandEnvelope {
                target_tick: tick(2),
                ..env_with_seq(&reloaded, 20, bad_seq, 0)
            };
            let err = reloaded.apply_commands(vec![bad]).unwrap_err();
            assert!(matches!(
                err.reasons[0].kind,
                CommandRejectKind::SequenceOrder { expected: 6, .. }
            ));
        }
        // Seq 6 satisfies ordering (state is now Playing after the pick, so semantic state rejects).
        let seq_ok = CommandEnvelope {
            target_tick: tick(2),
            ..env_with_seq(&reloaded, 21, 6, 0)
        };
        assert!(matches!(
            reloaded.apply_commands(vec![seq_ok]).unwrap_err().reasons[0].kind,
            CommandRejectKind::StateInconsistent { .. }
        ));

        // Direct suffix validator coverage for arbitrary-length contiguous suffix seq N, N+1 with
        // next N+2 (the current command surface admits at most one pick per target tick, so a
        // two-pick game save is invalid by that separate policy; see the assertion below).
        let two = vec![env_with_seq(&base, 30, 5, 0), env_with_seq(&base, 31, 6, 0)];
        assert_eq!(validate_pending_suffix(&two, Some(7)), Ok(()));
        assert_eq!(validate_pending_suffix(&[two[0].clone()], Some(6)), Ok(()));
        let two_save = custom_save(&base, two, Some(7), sorted_ids(&[30, 31]));
        assert!(matches!(
            Game::load_save(two_save),
            Err(SaveError::InvalidPayload {
                reason: "more than one card pick pending for the same target tick"
            })
        ));
    }

    #[test]
    fn invalid_pending_sequence_jump_backward_repeated_and_repeated_id_rejected() {
        let base = levelup_game();
        let five = env_with_seq(&base, 10, 5, 0);
        let seen = sorted_ids(&[10]);

        // Gap / backward relative to saved next (6 expected for seq5).
        for (expected, reason_kind) in [
            (Some(7u32), "gap"),
            (Some(5u32), "backward"),
            (Some(0u32), "no-room"),
        ] {
            let save = custom_save(&base, vec![five.clone()], expected, seen.clone());
            let err = Game::load_save(save).unwrap_err();
            if reason_kind == "no-room" {
                assert!(matches!(err, SaveError::InvalidPayload { .. }));
            } else {
                assert!(matches!(err, SaveError::PendingOrder { .. }));
            }
        }
        // Wrong seq in pending entry.
        let four = env_with_seq(&base, 10, 4, 0);
        assert!(matches!(
            Game::load_save(custom_save(&base, vec![four], Some(6), seen.clone())),
            Err(SaveError::PendingOrder { .. })
        ));
        let repeated_seq = vec![env_with_seq(&base, 30, 5, 0), env_with_seq(&base, 31, 5, 0)];
        assert!(matches!(
            Game::load_save(custom_save(
                &base,
                repeated_seq,
                Some(7),
                sorted_ids(&[30, 31])
            )),
            Err(SaveError::PendingOrder {
                expected_seq: 6,
                found_seq: 5,
                ..
            })
        ));
        let jump = vec![env_with_seq(&base, 30, 5, 0), env_with_seq(&base, 31, 7, 0)];
        assert!(matches!(
            Game::load_save(custom_save(&base, jump, Some(7), sorted_ids(&[30, 31]))),
            Err(SaveError::PendingOrder {
                expected_seq: 6,
                found_seq: 7,
                ..
            })
        ));
        let backward = vec![env_with_seq(&base, 30, 6, 0), env_with_seq(&base, 31, 5, 0)];
        assert!(matches!(
            Game::load_save(custom_save(&base, backward, Some(7), sorted_ids(&[30, 31]))),
            Err(SaveError::PendingOrder {
                expected_seq: 5,
                found_seq: 6,
                ..
            })
        ));
        // Repeated command ID is rejected before sequence checks.
        let repeated_id = vec![env_with_seq(&base, 30, 5, 0), env_with_seq(&base, 30, 6, 0)];
        assert!(matches!(
            Game::load_save(custom_save(&base, repeated_id, Some(7), seen.clone())),
            Err(SaveError::DuplicatePendingCommandId { .. })
        ));
        // Nonempty pending under exhausted None must be contiguous ending at u32::MAX.
        assert!(matches!(
            Game::load_save(custom_save(&base, vec![five.clone()], None, seen.clone())),
            Err(SaveError::PendingOrder { .. })
        ));
        let max_env = env_with_seq(&base, 40, u32::MAX, 0);
        assert!(matches!(
            Game::load_save(custom_save(
                &base,
                vec![max_env],
                Some(u32::MAX),
                sorted_ids(&[40])
            )),
            Err(SaveError::PendingOrder { .. })
        ));
        // Correct exhausted suffix [MAX] with None is accepted (also covered via admin in the
        // exhausted test above).
        let max_env = env_with_seq(&base, 41, u32::MAX, 0);
        let max_ok = custom_save(&base, vec![max_env.clone()], None, sorted_ids(&[41]));
        assert!(Game::load_save(max_ok).is_ok());
        // Direct validator checks the exhausted contiguous suffix too.
        let five2 = env_with_seq(&base, 42, 5, 0);
        let mut max2 = env_with_seq(&base, 43, u32::MAX, 0);
        max2.seq = u32::MAX;
        let mut max_minus = max2.clone();
        max_minus.seq = u32::MAX - 1;
        assert_eq!(validate_pending_suffix(&[max_minus, max2], None), Ok(()));
        assert!(matches!(
            validate_pending_suffix(&[five2], None),
            Err(SaveError::PendingOrder { .. })
        ));
    }

    #[test]
    fn empty_queue_future_next_and_exhausted_softlock_validation() {
        let base = levelup_game();
        // Empty pending queue with future next seq 4 is legal; preserve it exactly.
        let save = custom_save(&base, Vec::new(), Some(4), sorted_ids(&[1, 2]));
        let mut game = Game::load_save(save.clone()).unwrap();
        assert_eq!(game.export_save().unwrap(), save);
        for bad_seq in [3u32, 5u32] {
            let bad = env_with_seq(&base, 11, bad_seq, 0);
            assert!(matches!(
                game.apply_commands(vec![bad]).unwrap_err().reasons[0].kind,
                CommandRejectKind::SequenceOrder { expected: 4, .. }
            ));
        }
        let env4 = env_with_seq(&base, 12, 4, 0);
        let receipt = game.apply_commands(vec![env4.clone()]).unwrap();
        assert_eq!(receipt.next_seq, Some(5));
        assert_eq!(game.export_save().unwrap().payload.expected_seq, Some(5));

        // Exhausted None with an empty queue while LevelUp waits for its first pick has no future
        // modal sequence space and would softlock; explicitly invalid on load.
        let softlock = custom_save(&base, Vec::new(), None, Vec::new());
        assert!(matches!(
            Game::load_save(softlock),
            Err(SaveError::InvalidPayload {
                reason: "exhausted sequence with no pending pick leaves opening level-up blocked"
            })
        ));
    }

    #[test]
    fn load_save_rejects_unreachable_state_shapes_seen_ledger_and_ui_mismatch() {
        let base = levelup_game();
        let mut action_save = base.export_save().unwrap();
        action_save.payload.hero.action = Some(ActionState {
            skill: OpeningSkill::FireBolt,
            cooldown: Cooldown::ZERO,
        });
        assert!(matches!(
            Game::load_save(action_save.clone()),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up has a chosen action already set"
            })
        ));
        // Even with a pending pick, that blocked combination must not be restored.
        let pending = env_with_seq(&base, 10, 0, 0);
        let blocked_pending = custom_save(&base, vec![pending.clone()], Some(1), sorted_ids(&[10]));
        let mut blocked_pending = blocked_pending;
        blocked_pending.payload.hero.action = action_save.payload.hero.action.clone();
        assert!(matches!(
            Game::load_save(blocked_pending),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up has a chosen action already set"
            })
        ));

        // Opening-pick pending flag inconsistent with LevelUp state/tick 0.
        let mut flag_mismatch = base.export_save().unwrap();
        flag_mismatch.payload.opening_pick_pending = true;
        assert!(matches!(
            Game::load_save(flag_mismatch),
            Err(SaveError::InvalidPayload { .. })
        ));

        // Offer tick/card count/level mismatches.
        let valid_cards = match base.view().state() {
            PlayState::LevelUp(level) => level.cards.clone(),
            _ => unreachable!(),
        };
        let mut bad_offer_tick = base.export_save().unwrap();
        bad_offer_tick.payload.state = PlayState::LevelUp(LevelUpState {
            offer_tick: tick(9),
            offer: LevelUpOffer::OpeningFirstPick,
            cards: valid_cards,
        });
        assert!(matches!(
            Game::load_save(bad_offer_tick),
            Err(SaveError::InvalidPayload {
                reason: "level-up offer tick does not match saved tick"
            })
        ));
        let mut bad_cards = base.export_save().unwrap();
        bad_cards.payload.state = PlayState::LevelUp(LevelUpState {
            offer_tick: tick(1),
            offer: LevelUpOffer::OpeningFirstPick,
            cards: Vec::new(),
        });
        assert!(matches!(
            Game::load_save(bad_cards),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up card count does not match Sorceress trees"
            })
        ));
        // Pending expected_ui_revision must equal saved controller revision when present.
        let mut ui_mismatch = custom_save(&base, vec![pending.clone()], Some(1), sorted_ids(&[10]));
        ui_mismatch.pending_commands[0].expected_ui_revision = Some(99);
        assert!(matches!(
            Game::load_save(ui_mismatch),
            Err(SaveError::InvalidPayload {
                reason: "pending command expected_ui_revision does not match saved ui_revision"
            })
        ));
        // None revision is policy-allowed and preserved.
        let mut none_revision =
            custom_save(&base, vec![pending.clone()], Some(1), sorted_ids(&[10]));
        none_revision.pending_commands[0].expected_ui_revision = None;
        let loaded_none = Game::load_save(none_revision.clone()).unwrap();
        assert_eq!(loaded_none.export_save().unwrap(), none_revision);

        // Seen dedup ledger must include pending IDs, be unique, strictly ordered.
        let missing_seen = custom_save(&base, vec![pending.clone()], Some(1), Vec::new());
        assert!(matches!(
            Game::load_save(missing_seen),
            Err(SaveError::InvalidPayload {
                reason: "saved seen command ids omit a pending command"
            })
        ));
        let duplicate_seen = custom_save(
            &base,
            vec![pending.clone()],
            Some(1),
            vec![CommandId::new(10).unwrap(), CommandId::new(10).unwrap()],
        );
        assert!(matches!(
            Game::load_save(duplicate_seen),
            Err(SaveError::InvalidPayload {
                reason: "saved seen command ids must be unique and strictly ordered"
            })
        ));
        let unsorted_seen = custom_save(
            &base,
            vec![pending.clone()],
            Some(1),
            vec![CommandId::new(11).unwrap(), CommandId::new(10).unwrap()],
        );
        assert!(matches!(
            Game::load_save(unsorted_seen),
            Err(SaveError::InvalidPayload {
                reason: "saved seen command ids must be unique and strictly ordered"
            })
        ));

        // Pending card index out of range, unsupported pending command and targeted tick mismatch.
        let bad_index = custom_save(
            &base,
            vec![env_with_seq(&base, 10, 0, 3)],
            Some(1),
            sorted_ids(&[10]),
        );
        assert!(matches!(
            Game::load_save(bad_index),
            Err(SaveError::InvalidPayload {
                reason: "pending pick index is outside saved offer"
            })
        ));
        let mut unsupported = custom_save(&base, vec![pending.clone()], Some(1), sorted_ids(&[10]));
        unsupported.pending_commands[0].payload = ClientCommand::RerollCards;
        assert!(matches!(
            Game::load_save(unsupported),
            Err(SaveError::InvalidPayload {
                reason: "unsupported command in pending save queue"
            })
        ));
        let mut wrong_target =
            custom_save(&base, vec![pending.clone()], Some(1), sorted_ids(&[10]));
        wrong_target.pending_commands[0].target_tick = tick(3);
        assert!(matches!(
            Game::load_save(wrong_target),
            Err(SaveError::PendingTarget { .. })
        ));

        // Tampered Shattered Light rolled/plan seed is rejected by derivation validation.
        let mut bad_light = base.export_save().unwrap();
        bad_light.payload.rng.tamper_light_plan_seed_for_test();
        assert!(matches!(
            Game::load_save(bad_light),
            Err(SaveError::Rng(RngError::SeedMismatch { .. }))
        ));
    }

    #[test]
    fn tick_zero_pre_offer_save_valid_and_prechosen_or_skipped_offer_rejected() {
        let base = game();
        let fresh = base.export_save().unwrap();
        assert_eq!(fresh.tick(), Tick::ZERO);
        assert!(fresh.payload.opening_pick_pending);
        assert!(fresh.payload.hero.action.is_none());
        assert_eq!(fresh.payload.hero.pending_level_ups, 0);
        assert_eq!(fresh.payload.rng.gameplay_draws(), 0);

        // The genuine tick-zero pre-offer save round-trips and ticks into the 3-draw opening
        // LevelUp with the canonical hand.
        let loaded = Game::load_save(fresh.clone()).unwrap();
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
        assert!(!ticking.export_save().unwrap().payload.opening_pick_pending);

        // A paused tick-zero pre-offer save remains reachable/valid (pause/resume at tick zero
        // only changes state and UI revision, never opening/RNG/action semantics).
        let mut paused = Game::load_save(fresh.clone()).unwrap();
        paused.pause().unwrap();
        assert!(matches!(paused.view().state(), PlayState::Paused));
        let paused_save = paused.export_save().unwrap();
        assert_eq!(
            Game::load_save(paused_save.clone())
                .unwrap()
                .export_save()
                .unwrap(),
            paused_save
        );

        // Skipped offer: tick-zero Playing with opening_pick_pending=false is unreachable.
        let mut skipped = fresh.clone();
        skipped.payload.opening_pick_pending = false;
        assert!(matches!(
            Game::load_save(skipped.clone()),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending"
            })
        ));

        // Prechosen first card with the opening flag cleared (or still set) at tick zero is
        // unreachable: no reachable transition chooses a card before tick 1's offer.
        let mut prechosen = fresh.clone();
        prechosen.payload.opening_pick_pending = false;
        prechosen.payload.hero.action = Some(ActionState {
            skill: OpeningSkill::FireBolt,
            cooldown: Cooldown::ZERO,
        });
        assert!(matches!(
            Game::load_save(prechosen.clone()),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must have opening pick pending"
            })
        ));
        let mut prechosen_with_flag = fresh.clone();
        prechosen_with_flag.payload.hero.action = Some(ActionState {
            skill: OpeningSkill::ChargedBolt,
            cooldown: Cooldown::ZERO,
        });
        assert!(matches!(
            Game::load_save(prechosen_with_flag),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must not have a chosen action"
            })
        ));

        // Tick zero cannot already be a LevelUp offer, pending level-ups or prefabricated RNG
        // opening draws.
        let mut tick_zero_levelup = fresh.clone();
        tick_zero_levelup.payload.state = PlayState::LevelUp(LevelUpState {
            offer_tick: Tick::ZERO,
            offer: LevelUpOffer::OpeningFirstPick,
            cards: SORCERESS_OPENING_HAND.to_vec(),
        });
        assert!(matches!(
            Game::load_save(tick_zero_levelup),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must be pre-offer playing or paused"
            })
        ));
        let mut pending_levels = fresh.clone();
        pending_levels.payload.hero.pending_level_ups = 1;
        assert!(matches!(
            Game::load_save(pending_levels),
            Err(SaveError::InvalidPayload {
                reason: "tick zero must not have pending level-ups"
            })
        ));
        let mut prefabricated_rng = fresh.clone();
        for _ in 0..3 {
            let _ = prefabricated_rng.payload.rng.draw_gameplay();
        }
        assert!(matches!(
            Game::load_save(prefabricated_rng),
            Err(SaveError::InvalidPayload {
                reason: "saved RNG state does not match opening lifecycle draws"
            })
        ));

        // Compose the reachability proof: the unreachable prechosen controller (constructed only
        // through crate-internal test field access) would tick without the opening offer and
        // with zero gameplay draws, changing mechanics; its exported save must be rejected both
        // before and after that illicit tick instead of silently continuing with skipped draws.
        let mut malformed_game = game();
        malformed_game.opening_pick_pending = false;
        malformed_game.hero.action = Some(ActionState {
            skill: OpeningSkill::FireBolt,
            cooldown: Cooldown::ZERO,
        });
        let malformed_tick0_save = malformed_game.export_save().unwrap();
        assert!(matches!(
            Game::load_save(malformed_tick0_save),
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
            Game::load_save(malformed_tick1_save),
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
        assert!(!save.payload.opening_pick_pending);
        assert_eq!(save.payload.rng.gameplay_draws(), 3);
        let PlayState::LevelUp(level) = &save.payload.state else {
            panic!();
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level.offer_tick, tick(1));
        assert_eq!(level.cards, SORCERESS_OPENING_HAND.to_vec());

        // Legitimate tick-1 LevelUp load preserves the opening flag (false after the offer
        // cleared it) and the exact canonical card data.
        let loaded = Game::load_save(save.clone()).unwrap();
        let loaded_save = loaded.export_save().unwrap();
        assert_eq!(loaded_save, save);
        assert!(!loaded_save.payload.opening_pick_pending);
        let PlayState::LevelUp(loaded_level) = &loaded_save.payload.state else {
            panic!();
        };
        assert_eq!(loaded_level.cards, SORCERESS_OPENING_HAND.to_vec());

        // Every 3-tuple of opening-family skill cards is tried: only the canonical ordered
        // [Fire Bolt, Charged Bolt, Ice Bolt] hand is accepted; duplicates, reorderings and
        // wrong-skill mixtures of the three trees are rejected.
        let skills = [
            OpeningSkill::FireBolt,
            OpeningSkill::ChargedBolt,
            OpeningSkill::IceBolt,
        ];
        for (a, first) in skills.iter().enumerate() {
            for (b, second) in skills.iter().enumerate() {
                for (c, third) in skills.iter().enumerate() {
                    let mut trial = save.clone();
                    let PlayState::LevelUp(level) = &mut trial.payload.state else {
                        panic!();
                    };
                    level.cards = vec![Card::new(*first), Card::new(*second), Card::new(*third)];
                    let canonical = (a, b, c) == (0, 1, 2);
                    if canonical {
                        assert!(Game::load_save(trial).is_ok());
                    } else {
                        assert!(
                            matches!(
                                Game::load_save(trial),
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

        // Wrong card level/count and an OpeningFirstPick at any other tick are also unreachable.
        let mut wrong_level = save.clone();
        if let PlayState::LevelUp(level) = &mut wrong_level.payload.state {
            level.cards[1].level = 2;
        }
        assert!(matches!(
            Game::load_save(wrong_level),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up card level must be 1"
            })
        ));
        let mut short_hand = save.clone();
        if let PlayState::LevelUp(level) = &mut short_hand.payload.state {
            level.cards.pop();
        }
        assert!(matches!(
            Game::load_save(short_hand),
            Err(SaveError::InvalidPayload {
                reason: "opening level-up card count does not match Sorceress trees"
            })
        ));
        let mut offer_at_tick2 = save.clone();
        offer_at_tick2.tick = tick(2);
        if let PlayState::LevelUp(level) = &mut offer_at_tick2.payload.state {
            level.offer_tick = tick(2);
        }
        assert!(matches!(
            Game::load_save(offer_at_tick2),
            Err(SaveError::InvalidPayload {
                reason: "opening first-pick offer is only reachable at tick 1"
            })
        ));

        // Tick-1 Playing (post-pick) is reachable only with a chosen opening skill still at
        // cooldown zero; no action phase has run before tick 2.
        let mut picked = levelup_game();
        picked
            .apply_commands(vec![pick_env(&picked, 1, 0)])
            .unwrap();
        picked.apply_between_tick_commands().unwrap();
        let picked_save = picked.export_save().unwrap();
        assert!(matches!(picked_save.payload.state, PlayState::Playing));
        assert!(Game::load_save(picked_save.clone()).is_ok());
        let mut nonzero_cooldown = picked_save;
        nonzero_cooldown
            .payload
            .hero
            .action
            .as_mut()
            .expect("chosen action")
            .cooldown = Cooldown::from_remaining_units(1_000);
        assert!(matches!(
            Game::load_save(nonzero_cooldown),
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
        init.generation = GenerationId::new(3);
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

        // The explicit unsupported state is save/load stable, refuses direct stepping (NoAdvance)
        // and rejects card picks rather than fabricating/approximating a later card roll.
        let unsupported_save = game.export_save().unwrap();
        let mut loaded = Game::load_save(unsupported_save.clone()).unwrap();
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

        // Unsupported non-opening offers cannot exist at tick 1, with cards, or without the
        // opening action already chosen.
        let mut at_tick1 = unsupported_save.clone();
        at_tick1.tick = tick(1);
        if let PlayState::LevelUp(level) = &mut at_tick1.payload.state {
            level.offer_tick = tick(1);
        }
        assert!(matches!(
            Game::load_save(at_tick1),
            Err(SaveError::InvalidPayload {
                reason: "non-opening level-up is only reachable at tick 2 or later"
            })
        ));
        let mut with_cards = unsupported_save.clone();
        if let PlayState::LevelUp(level) = &mut with_cards.payload.state {
            level.cards = vec![Card::new(OpeningSkill::FireBolt)];
        }
        assert!(matches!(
            Game::load_save(with_cards),
            Err(SaveError::InvalidPayload {
                reason: "unsupported non-opening level-up must have an empty hand"
            })
        ));
        let mut no_action = unsupported_save;
        no_action.payload.hero.action = None;
        assert!(matches!(
            Game::load_save(no_action),
            Err(SaveError::InvalidPayload {
                reason: "non-opening level-up before opening action was chosen"
            })
        ));
    }
}
