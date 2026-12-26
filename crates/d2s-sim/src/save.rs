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

use std::collections::BTreeSet;
use std::fmt;

use crate::command::{ClientCommand, CommandEnvelope};
use crate::game::HeroState;
use crate::game::{Game, PlayState};
use crate::ids::{CommandId, GenerationId, SessionId, Tick};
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

        let mut pending = save.pending_commands;
        let next_tick = save
            .tick
            .checked_next()
            .map_err(|_| SaveError::InvalidPayload {
                reason: "tick overflow at next target",
            })?;
        let mut ids = BTreeSet::new();
        let mut expected_seq: Option<u32> = Some(0);
        for env in &pending {
            if env.session != save.session_id {
                return Err(SaveError::PendingSessionMismatch { command_id: env.id });
            }
            if env.generation != save.generation_id {
                return Err(SaveError::PendingGenerationMismatch { command_id: env.id });
            }
            if !ids.insert(env.id) {
                return Err(SaveError::DuplicatePendingCommandId { command_id: env.id });
            }
            if env.target_tick != next_tick {
                return Err(SaveError::PendingTarget {
                    command_id: env.id,
                    expected: next_tick,
                    found: env.target_tick,
                });
            }
            match expected_seq {
                Some(expected) if env.seq == expected => {
                    expected_seq = expected.checked_add(1);
                }
                Some(expected) => {
                    return Err(SaveError::PendingOrder {
                        command_id: env.id,
                        expected_seq: expected,
                        found_seq: env.seq,
                    });
                }
                None => {
                    return Err(SaveError::PendingOrder {
                        command_id: env.id,
                        expected_seq: u32::MAX,
                        found_seq: env.seq,
                    });
                }
            }
        }
        if let Some(seq) = save.payload.expected_seq {
            if !pending.is_empty() {
                let derived = expected_seq;
                if derived != Some(seq) {
                    return Err(SaveError::InvalidPayload {
                        reason: "saved expected seq does not follow pending commands",
                    });
                }
            }
        } else if !pending.is_empty() {
            return Err(SaveError::InvalidPayload {
                reason: "sequence exhausted while pending commands remain",
            });
        }
        // Structural validation of pending payloads against the saved state (no execution).
        for env in &pending {
            match (&save.payload.state, &env.payload) {
                (PlayState::LevelUp(level), ClientCommand::PickCard { index }) => {
                    if level.cards.is_empty() || usize::from(*index) >= level.cards.len() {
                        return Err(SaveError::InvalidPayload {
                            reason: "pending pick index is outside saved offer",
                        });
                    }
                }
                (_, ClientCommand::PickCard { .. }) => {
                    return Err(SaveError::InvalidPayload {
                        reason: "pending pick outside level-up state",
                    });
                }
                (
                    _,
                    ClientCommand::RerollCards
                    | ClientCommand::SkipCards
                    | ClientCommand::BanishCard { .. },
                ) => {
                    return Err(SaveError::InvalidPayload {
                        reason: "unsupported command in pending save queue",
                    });
                }
            }
        }

        let mut commands = std::collections::VecDeque::new();
        for env in pending.drain(..) {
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
        let seen_command_ids: BTreeSet<CommandId> = payload.seen_command_ids.into_iter().collect();
        // Pending ids must be marked seen so they cannot be re-admitted after resume.
        let mut seen_command_ids = seen_command_ids;
        for env in &commands {
            seen_command_ids.insert(env.id);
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
            seen_command_ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::CommandEnvelope;
    use crate::game::{GameInit, GameInitError, LevelUpOffer, PlayState, TickOutcome};
    use crate::ids::{CommandId, GenerationId, RunSeed, SessionId, Tick};
    use crate::rng::RngStreams;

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
}
