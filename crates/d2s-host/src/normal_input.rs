//! Bounded live logical-input bridge for the verified Normal-slice host.
//!
//! This module is a small, testable driver adapter, not a raw OS/DOM input
//! collector. A future Bevy native or browser UI converts already-documented
//! host input (keyboard/touch digital direction -> canonical full-deflection
//! Q16.16 vector, already-conditioned gamepad deflection, click world point,
//! opening-card choice, pause/resume UI action) into the typed
//! [`NormalCommandInput`] / [`NormalCommandAction`] values below. This crate
//! performs no key/pointer mapping, cursor->world conversion, dead-zone
//! conditioning, wall-clock timing or host randomness.
//!
//! Every authoritative change goes through the existing public
//! [`NormalController`] surface:
//!
//! - command inputs are translated to canonical
//!   [`d2s_sim::CommandEnvelope`] values and admitted in one
//!   `NormalController::apply_commands` call (all-or-nothing, typed
//!   session/generation/target-tick/sequence/UI-revision validation remains
//!   controller-owned);
//! - `Pause` / `Resume` are explicit host transitions through
//!   `NormalController::pause` / `resume`, and require an empty pending command
//!   queue so event order is explicit and a rejected transition cannot leave a
//!   partially applied command cohort;
//! - the receiver never mutates `GameView`, world, status or RNG directly, never
//!   advances time and never resolves between-tick modal commands itself. The
//!   caller still drives `apply_between_tick_commands`, `step_tick` and
//!   `advance_host_frame` on the controller.
//!
//! Canonical derivation rules:
//!
//! - session, generation and target tick come from the current read-only
//!   `view()` (`session_id()`, `generation_id()`, `next_tick()`) exactly like
//!   `NormalController::command_envelope`; pause/level-up do not invent a
//!   different target tick;
//! - the first sequence number comes from the canonical command ledger
//!   (`view().next_expected_seq_for_tick(target_tick)`), never a guessed `1`,
//!   and subsequent envelopes in one ordered batch increment from it;
//! - each command input carries the UI revision its screen event was generated
//!   against (`Option<UiRevision>`); when present it is the envelope's
//!   admission-time guard and a stale/future revision is rejected by the
//!   controller without mutation;
//! - command ids are supplied by the caller and are not deduplicated locally:
//!   repeated ids inside or across batches are rejected only by the canonical
//!   controller admission ledger.
//!
//! Movement inputs are validated through the same typed geometry/movement
//! constructors the controller uses: digital `Direction` uses
//! `MoveIntent::direction_from_raw_vector` (the canonical full-deflection
//! keyboard/touch constructor: zero and partial vectors fail typed, never
//! replaced with east, and full-deflection diagonals normalize exactly like
//! controller admission), `Analog` uses `MoveIntent::analog_from_raw_vector`
//! with preserved conditioned magnitude, `WalkTo` uses the canonical click
//! target constructor and `Stop` emits the canonical stop command. Opening-card
//! selection uses the grounded [`OpeningSkill`] type and resolves its index
//! against the actual displayed opening offer (never a fixed FireBolt/order);
//! any non-opening/unsupported level-up offer or absent offer is rejected
//! locally as an explicit typed reason with no grant.
//!
//! Bounded Normal level-2 offer selection is a stricter typed path: a pick
//! carries the displayed immutable offer epoch, zero-based index and expected
//! canonical card key (`PickNormalLevelUpCard`), and a skip carries the expected
//! immutable epoch (`SkipNormalLevelUp`). Both actions require an explicit
//! displayed UI revision (the optional revision shortcut is refused typed).
//! The bridge validates the expectation read-only against the same current
//! authority view (`validate_normal_offer_pick` / immutable hand + runtime skip
//! counters) immediately before canonical admission and then emits only the
//! canonical `PickCard { index }` / `SkipCards` command. Opening-skill picks are
//! refused for a normal hand; the explicit unsupported non-opening legacy state
//! and unsupported card applications remain typed rejections with no mutation.
//!
//! Selected-skill casting scope: the canonical command surface currently has
//! no cast/target payload (`ClientCommand` contains only card and movement
//! commands), and the bounded Normal combat world auto-casts its one selected
//! known opening skill at the nearest eligible target during its skills phase
//! when a world controller is active. A logical [`NormalCommandAction::CastSelectedSkill`]
//! request is therefore validated against the actual known selected skill
//! (no auto-selection when none is known and a typed mismatch for another
//! skill) and then refused with
//! [`NormalInputRejectReason::TargetedCastUnsupported`] rather than being
//! silently ignored or mutating the world/RNG. Live actor projection/live
//! staged-world binding through the host remains a separate task.
//!
//! Queue policy: the pending queue is hard-bounded by
//! [`MAX_PENDING_NORMAL_INPUT_EVENTS`] individual logical input events (one
//! queue slot per command-producing event; not ticks and not a per-tick
//! command allowance). Overflow is rejected typed and never overwrites or
//! drops older input. A rejected commit leaves the queue and controller
//! untouched (no partial cohort); [`NormalLiveInputReceiver::clear_pending`]
//! is the only discard API and returns the discarded events. There is no undo
//! or input-history rollback.

use std::collections::VecDeque;
use std::fmt;

use d2s_sim::game::{GameModeKind, LevelUpOffer, PlayState};
use d2s_sim::movement::{MoveIntent, MovementError};
use d2s_sim::normal_offers::{NormalOfferError, OfferCardKey, OfferEpoch};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{UiRevision, WorldPosition};
use d2s_sim::skill_casts::SkillKind;
use d2s_sim::{
    ClientCommand, CommandEnvelope, CommandId, CommandReceipt, CommandRejection, GameView,
    NumericError, SimError, StateTransition, Tick,
};

use crate::host::NormalController;

/// Hard capacity of one receiver's pending queue, in individual logical
/// command-producing input events (one queue slot per event; not ticks and not
/// a per-tick command allowance).
///
/// This is a fixed memory guard for bursts of human keyboard/pointer/UI events
/// arriving between authoritative drains. It is not a gameplay mechanic and
/// does not silently drop, coalesce or overwrite input beyond the bound.
pub const MAX_PENDING_NORMAL_INPUT_EVENTS: usize = 256;

/// Logical Normal-slice movement input.
///
/// Constructors validate through the existing canonical movement/geometry
/// constructors. Variants are public data; the same validation is repeated
/// before translation so a directly constructed invalid value is rejected typed
/// and never reaches controller admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalMoveInput {
    /// Keyboard/touch full-deflection unit direction, raw Q16.16 components.
    Direction { x: i32, y: i32 },
    /// Already-conditioned gamepad deflection, raw Q16.16 components (magnitude
    /// preserved; zero has canonical `Stop` semantics).
    Analog { x: i32, y: i32 },
    /// Click-to-walk world coordinate, raw Q16.16 components.
    WalkTo { x: i32, y: i32 },
    /// Explicit stop movement while retaining position and facing.
    Stop,
}

impl NormalMoveInput {
    /// Validate a canonical full-deflection keyboard/touch direction through
    /// [`MoveIntent::direction_from_raw_vector`] (the same constructor the
    /// controller admission/execution path uses). Zero and partial vectors
    /// fail typed; nothing is replaced with east.
    pub fn direction(x: i32, y: i32) -> Result<Self, MovementError> {
        MoveIntent::direction_from_raw_vector(x, y)?;
        Ok(Self::Direction { x, y })
    }

    /// Validate an already-conditioned analog vector through
    /// [`MoveIntent::analog_from_raw_vector`] (magnitude in `0..=1` full
    /// deflection; zero maps to canonical stop semantics).
    pub fn analog(x: i32, y: i32) -> Result<Self, MovementError> {
        MoveIntent::analog_from_raw_vector(x, y)?;
        Ok(Self::Analog { x, y })
    }

    /// Validate a click world target through the canonical `ClientCommand`
    /// point constructor.
    pub fn walk_to(x: i32, y: i32) -> Result<Self, MovementError> {
        ClientCommand::walk_to(x, y).map_err(MovementError::Geometry)?;
        Ok(Self::WalkTo { x, y })
    }

    /// Explicit stop movement.
    pub const fn stop() -> Self {
        Self::Stop
    }

    fn canonical_command_name(self) -> &'static str {
        match self {
            Self::Direction { .. } => "move_direction",
            Self::Analog { .. } => "move_analog",
            Self::WalkTo { .. } => "walk_to",
            Self::Stop => "stop_movement",
        }
    }

    fn to_client_command(self) -> Result<ClientCommand, MovementError> {
        match self {
            Self::Direction { x, y } => {
                MoveIntent::direction_from_raw_vector(x, y)?;
                ClientCommand::move_direction(x, y).map_err(MovementError::Geometry)
            }
            Self::Analog { x, y } => {
                MoveIntent::analog_from_raw_vector(x, y)?;
                ClientCommand::move_analog(x, y).map_err(MovementError::Geometry)
            }
            Self::WalkTo { x, y } => ClientCommand::walk_to(x, y).map_err(MovementError::Geometry),
            Self::Stop => Ok(ClientCommand::stop_movement()),
        }
    }
}

/// Typed logical command action for the verified Normal slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalCommandAction {
    /// Canonical movement input.
    Move(NormalMoveInput),
    /// Select the card for `skill` from the currently displayed opening offer.
    PickOpeningCard { skill: OpeningSkill },
    /// Choose one card from the currently displayed bounded Normal level-2 offer by its
    /// exact immutable offer epoch, zero-based offered index and expected canonical card
    /// key. Read-only authority validation binds all three to the immutable hand (and the
    /// card's supported application) before a canonical `PickCard { index }` is produced;
    /// no name, position or spatial-slot lookup is performed.
    PickNormalLevelUpCard {
        expected_offer_epoch: OfferEpoch,
        index: u8,
        expected_card_key: OfferCardKey,
    },
    /// Skip the currently displayed bounded Normal level-2 offer. The expected epoch must
    /// match the immutable hand; skip availability comes from the authoritative per-run
    /// offer runtime, never a host-owned default.
    SkipNormalLevelUp { expected_offer_epoch: OfferEpoch },
    /// Request a targeted cast of a known selected opening skill at a logical
    /// world position. Currently validated and refused typed because the
    /// canonical command surface has no cast/target payload; see module docs.
    CastSelectedSkill {
        skill: OpeningSkill,
        target: WorldPosition,
    },
}

/// One ordered logical command-producing UI input event.
///
/// `command_id` is the canonical session-scoped deduplication identity; the
/// receiver never deduplicates or rewrites repeated ids. `expected_ui_revision`
/// is the UI revision the originating screen event was generated against, if
/// the caller has one; the controller rejects stale/future guards atomically.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalCommandInput {
    pub command_id: CommandId,
    pub expected_ui_revision: Option<UiRevision>,
    pub action: NormalCommandAction,
}

impl NormalCommandInput {
    /// Build one logical command input event.
    pub const fn new(
        command_id: CommandId,
        expected_ui_revision: Option<UiRevision>,
        action: NormalCommandAction,
    ) -> Self {
        Self {
            command_id,
            expected_ui_revision,
            action,
        }
    }

    /// Build one UI-revision-guarded logical command input event.
    pub const fn with_ui_revision(
        command_id: CommandId,
        expected_ui_revision: UiRevision,
        action: NormalCommandAction,
    ) -> Self {
        Self::new(command_id, Some(expected_ui_revision), action)
    }
}

/// Explicit host pause/resume transition request (not a canonical command
/// payload; delivered through the controller's typed host transitions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalHostTransition {
    Pause,
    Resume,
}

/// Why one queued input event was refused before controller admission.
/// Nothing is applied when any event in the cohort has a reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalInputRejectReason {
    /// Movement input failed canonical typed validation.
    InvalidMovement {
        command: &'static str,
        error: MovementError,
    },
    /// Card selection was requested while no opening offer was displayed.
    NoOpeningCardOffer { state: &'static str },
    /// The displayed offer is the explicit unsupported non-opening level-up
    /// state; no card may be picked or granted.
    UnsupportedNonOpeningOffer,
    /// A bounded Normal level-2 offer selection/skip failed read-only authority
    /// validation; carries the exact typed authority reason (stale epoch, wrong
    /// canonical card key, out-of-range index, unsupported card application, no active
    /// normal hand, incoherent hand/runtime or exhausted skip counter).
    NormalOfferRejected { reason: NormalOfferError },
    /// An opening-only `PickOpeningCard { skill }` action was requested while a bounded
    /// Normal level-2 offer is displayed; the immutable hand requires the exact offer
    /// epoch, index and canonical card key via `PickNormalLevelUpCard`.
    NormalLevelUpRequiresEpochAndCardKey,
    /// A bounded Normal level-up pick or skip omitted the displayed UI revision. The host
    /// bridge never admits a normal hand selection without the exact displayed revision.
    NormalOfferRequiresUiRevision,
    /// Requested opening skill is not one of the actually displayed cards.
    CardNotOffered {
        requested: OpeningSkill,
        offered: Vec<OpeningSkill>,
    },
    /// Canonical offered hand index does not fit the canonical `u8` index
    /// representation (unreachable for the bounded canonical hand).
    CardIndexOutOfRange { index: usize },
    /// No opening skill is currently known/selected on the controller.
    NoKnownOpeningSkill,
    /// Requested cast skill differs from the known selected opening skill.
    SelectedSkillMismatch {
        requested: OpeningSkill,
        selected: OpeningSkill,
    },
    /// Controller reports more than one known opening skill, which the bounded
    /// Normal slice cannot represent; refused rather than guessing one.
    AmbiguousKnownSkills,
    /// The requested skill matches the selected known skill, but the canonical
    /// controller command surface has no targeted cast payload.
    TargetedCastUnsupported { skill: OpeningSkill },
    /// The per-tick sequence cursor was exhausted mid-batch.
    SequenceExhausted { target_tick: Tick },
}

impl fmt::Display for NormalInputRejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMovement { command, error } => {
                write!(f, "invalid movement for {command}: {error}")
            }
            Self::NoOpeningCardOffer { state } => {
                write!(f, "no opening card offer is displayed in state {state}")
            }
            Self::UnsupportedNonOpeningOffer => f.write_str(
                "non-opening level-up offers are explicitly unsupported; no card can be granted",
            ),
            Self::NormalOfferRejected { reason } => {
                write!(f, "normal level-up offer rejected: {reason}")
            }
            Self::NormalLevelUpRequiresEpochAndCardKey => f.write_str(
                "a bounded Normal level-2 offer requires PickNormalLevelUpCard { expected_offer_epoch, index, expected_card_key }; an opening skill pick cannot select it",
            ),
            Self::NormalOfferRequiresUiRevision => f.write_str(
                "a bounded Normal level-2 offer pick or skip requires an explicit displayed UI revision",
            ),
            Self::CardNotOffered { requested, offered } => write!(
                f,
                "opening skill {} is not in the displayed offer {offered:?}",
                requested.name()
            ),
            Self::CardIndexOutOfRange { index } => {
                write!(f, "offered card index {index} exceeds canonical u8 range")
            }
            Self::NoKnownOpeningSkill => {
                f.write_str("no opening skill is known or selected on the controller")
            }
            Self::SelectedSkillMismatch {
                requested,
                selected,
            } => write!(
                f,
                "requested cast skill {} differs from the selected known skill {}",
                requested.name(),
                selected.name()
            ),
            Self::AmbiguousKnownSkills => {
                f.write_str("controller reports more than one known opening skill")
            }
            Self::TargetedCastUnsupported { skill } => write!(
                f,
                "targeted cast of known skill {} has no canonical command payload; the bounded Normal world auto-casts its selected skill",
                skill.name()
            ),
            Self::SequenceExhausted { target_tick } => write!(
                f,
                "command sequence space is exhausted for target tick {}",
                target_tick.get()
            ),
        }
    }
}

impl std::error::Error for NormalInputRejectReason {}

/// Typed rejection or transition failure from the input bridge. Every error
/// is atomic: controller state, RNG, ledger and the pending queue are unchanged
/// except a successful host transition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalInputError {
    /// Pending queue is at [`MAX_PENDING_NORMAL_INPUT_EVENTS`]; the new event
    /// was refused and the existing queue/controller were untouched.
    QueueFull { capacity: usize },
    /// A host pause/resume transition was requested while command inputs were
    /// still pending; commit or clear them first so order stays explicit.
    PendingInputsNotCommitted { pending: usize },
    /// Controller is not the verified Normal mode.
    WrongMode { found: GameModeKind },
    /// Normal mode view had no Normal substate.
    MissingNormalState,
    /// Authoritative next tick overflows.
    TickOverflow,
    /// Canonical ledger has no available sequence for the target tick.
    SequenceUnavailable { target_tick: Tick },
    /// Queued event at `index` failed local typed translation; nothing in the
    /// cohort was admitted and the queue was left intact.
    Rejected {
        index: usize,
        reason: NormalInputRejectReason,
    },
    /// Canonical envelope construction failed (e.g. bounded revision error).
    Envelope { index: usize, error: NumericError },
    /// Controller admission rejected the complete cohort atomically. The
    /// pending queue is retained and the controller was not mutated.
    AdmissionRejected(CommandRejection),
    /// Host pause/resume transition failed atomically. Boxed only as an
    /// in-memory error payload so the input error stays compact; diagnostics,
    /// equality and public meaning are unchanged.
    TransitionRejected(Box<SimError>),
}

impl fmt::Display for NormalInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::QueueFull { capacity } => {
                write!(f, "bounded input queue is full at {capacity} events")
            }
            Self::PendingInputsNotCommitted { pending } => write!(
                f,
                "{pending} pending command input event(s) must be committed or cleared before a host pause/resume transition"
            ),
            Self::WrongMode { found } => write!(
                f,
                "normal live input requires Normal mode, found {} mode",
                found.name()
            ),
            Self::MissingNormalState => f.write_str("authoritative view has no Normal state"),
            Self::TickOverflow => f.write_str("authoritative next tick overflows"),
            Self::SequenceUnavailable { target_tick } => write!(
                f,
                "command sequence is unavailable for target tick {}",
                target_tick.get()
            ),
            Self::Rejected { index, reason } => {
                write!(f, "input event {index} rejected: {reason}")
            }
            Self::Envelope { index, error } => {
                write!(f, "envelope for input event {index} is invalid: {error}")
            }
            Self::AdmissionRejected(rejection) => write!(f, "{rejection}"),
            Self::TransitionRejected(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for NormalInputError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rejected { reason, .. } => Some(reason),
            Self::AdmissionRejected(rejection) => Some(rejection),
            Self::TransitionRejected(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

/// Successful result of draining the pending queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalInputOutcome {
    /// Queue was empty; no controller method was called.
    Idle,
    /// The complete ordered command cohort was admitted atomically.
    Commands(CommandReceipt),
}

/// Bounded logical Normal live-input receiver.
///
/// Holds only queued logical input events; it mirrors no authoritative state.
/// Every envelope field is derived read-only from the current
/// [`NormalController`] when a batch is built/committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalLiveInputReceiver {
    pending: VecDeque<NormalCommandInput>,
}

impl NormalLiveInputReceiver {
    /// Construct an empty receiver with the fixed hard capacity.
    pub fn new() -> Self {
        Self {
            pending: VecDeque::with_capacity(MAX_PENDING_NORMAL_INPUT_EVENTS),
        }
    }

    /// Hard capacity in individual logical input events.
    pub const fn capacity(&self) -> usize {
        MAX_PENDING_NORMAL_INPUT_EVENTS
    }

    /// Number of pending logical input events.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// Whether no input events are pending.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Read-only iteration over pending input events in enqueue order.
    pub fn pending(&self) -> impl Iterator<Item = &NormalCommandInput> {
        self.pending.iter()
    }

    /// Append one logical input event in order. Rejects typed at the hard
    /// capacity without changing the existing queue or controller.
    pub fn try_enqueue(&mut self, input: NormalCommandInput) -> Result<(), NormalInputError> {
        if self.pending.len() >= MAX_PENDING_NORMAL_INPUT_EVENTS {
            return Err(NormalInputError::QueueFull {
                capacity: MAX_PENDING_NORMAL_INPUT_EVENTS,
            });
        }
        self.pending.push_back(input);
        Ok(())
    }

    /// Explicitly discard all pending events, returning them in order so the
    /// caller can inspect them. There is no undo or state rollback API.
    pub fn clear_pending(&mut self) -> Vec<NormalCommandInput> {
        self.pending.drain(..).collect()
    }

    /// Read-only translation of the pending events into exact canonical
    /// envelopes. Does not mutate the controller or consume the queue.
    ///
    /// Session/generation/target tick come from the current controller view;
    /// sequence starts at the canonical ledger cursor for that target tick and
    /// increments in queue order; each event's UI revision (when present)
    /// becomes its admission-time guard. Any local validation failure rejects
    /// the whole plan with the offending event index; nothing is applied.
    pub fn build_command_batch(
        &self,
        controller: &NormalController,
    ) -> Result<Vec<CommandEnvelope>, NormalInputError> {
        ensure_normal(controller)?;
        let view = controller.view();
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }
        let target_tick = view.next_tick().ok_or(NormalInputError::TickOverflow)?;
        let first_seq = view
            .next_expected_seq_for_tick(target_tick)
            .ok_or(NormalInputError::SequenceUnavailable { target_tick })?;
        let mut next_seq = Some(first_seq);
        let mut batch = Vec::with_capacity(self.pending.len());
        for (index, input) in self.pending.iter().enumerate() {
            let seq = next_seq.ok_or(NormalInputError::Rejected {
                index,
                reason: NormalInputRejectReason::SequenceExhausted { target_tick },
            })?;
            // A bounded Normal level-up pick/skip binds the displayed hand to the displayed
            // UI revision; the optional revision shortcut is never accepted for these actions.
            if matches!(
                input.action,
                NormalCommandAction::PickNormalLevelUpCard { .. }
                    | NormalCommandAction::SkipNormalLevelUp { .. }
            ) && input.expected_ui_revision.is_none()
            {
                return Err(NormalInputError::Rejected {
                    index,
                    reason: NormalInputRejectReason::NormalOfferRequiresUiRevision,
                });
            }
            let payload = resolve_action(&view, input.action)
                .map_err(|reason| NormalInputError::Rejected { index, reason })?;
            let envelope = CommandEnvelope::new(
                input.command_id,
                view.session_id(),
                view.generation_id(),
                target_tick,
                seq,
                input.expected_ui_revision.map(UiRevision::get),
                payload,
            )
            .map_err(|error| NormalInputError::Envelope { index, error })?;
            batch.push(envelope);
            next_seq = seq.checked_add(1);
        }
        Ok(batch)
    }

    /// Translate and atomically admit all pending command inputs through
    /// `NormalController::apply_commands`. On success the queue is drained.
    ///
    /// On any local rejection or controller admission rejection the controller
    /// is unchanged and the pending queue is retained intact (no partial
    /// cohort, no silent drop or deduplication). The caller may inspect the
    /// error, retry after a state change, or explicitly `clear_pending()`.
    pub fn commit(
        &mut self,
        controller: &mut NormalController,
    ) -> Result<NormalInputOutcome, NormalInputError> {
        let batch = self.build_command_batch(controller)?;
        if batch.is_empty() {
            return Ok(NormalInputOutcome::Idle);
        }
        match controller.apply_commands(batch) {
            Ok(receipt) => {
                self.pending.clear();
                Ok(NormalInputOutcome::Commands(receipt))
            }
            Err(rejection) => Err(NormalInputError::AdmissionRejected(rejection)),
        }
    }

    /// Apply an explicit host pause/resume transition through
    /// `NormalController::pause` / `resume`.
    ///
    /// Requires an empty pending command queue so ordered UI events are never
    /// silently reordered across a state transition; otherwise returns
    /// [`NormalInputError::PendingInputsNotCommitted`] without mutating the
    /// controller. The transition itself is atomic and never advances time.
    pub fn apply_transition(
        &mut self,
        controller: &mut NormalController,
        transition: NormalHostTransition,
    ) -> Result<StateTransition, NormalInputError> {
        ensure_normal(controller)?;
        if !self.pending.is_empty() {
            return Err(NormalInputError::PendingInputsNotCommitted {
                pending: self.pending.len(),
            });
        }
        let result = match transition {
            NormalHostTransition::Pause => controller.pause(),
            NormalHostTransition::Resume => controller.resume(),
        };
        result.map_err(|error| NormalInputError::TransitionRejected(Box::new(error)))
    }

    /// Apply a host Pause transition (requires an empty pending queue).
    pub fn pause(
        &mut self,
        controller: &mut NormalController,
    ) -> Result<StateTransition, NormalInputError> {
        self.apply_transition(controller, NormalHostTransition::Pause)
    }

    /// Apply a host Resume transition (requires an empty pending queue).
    pub fn resume(
        &mut self,
        controller: &mut NormalController,
    ) -> Result<StateTransition, NormalInputError> {
        self.apply_transition(controller, NormalHostTransition::Resume)
    }
}

impl Default for NormalLiveInputReceiver {
    fn default() -> Self {
        Self::new()
    }
}

/// Free-function drain hook matching [`NormalLiveInputReceiver::commit`],
/// usable as a Bevy fixed-update system function or test-injected drain.
pub fn drain_pending_commands(
    receiver: &mut NormalLiveInputReceiver,
    controller: &mut NormalController,
) -> Result<NormalInputOutcome, NormalInputError> {
    receiver.commit(controller)
}

/// Function-pointer type for a future native/browser fixed-step bridge test
/// that drains pending input exactly once per authoritative input point.
pub type NormalInputDrainFn = fn(
    &mut NormalLiveInputReceiver,
    &mut NormalController,
) -> Result<NormalInputOutcome, NormalInputError>;

/// Free-function Pause transition hook.
pub fn pause_host_controller(
    receiver: &mut NormalLiveInputReceiver,
    controller: &mut NormalController,
) -> Result<StateTransition, NormalInputError> {
    receiver.pause(controller)
}

/// Free-function Resume transition hook.
pub fn resume_host_controller(
    receiver: &mut NormalLiveInputReceiver,
    controller: &mut NormalController,
) -> Result<StateTransition, NormalInputError> {
    receiver.resume(controller)
}

/// Function-pointer type for a future fixed-step bridge test applying a host
/// pause/resume transition without a Bevy dependency in this crate.
pub type NormalInputTransitionFn = fn(
    &mut NormalLiveInputReceiver,
    &mut NormalController,
) -> Result<StateTransition, NormalInputError>;

fn ensure_normal(controller: &NormalController) -> Result<(), NormalInputError> {
    let view = controller.view();
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalInputError::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalInputError::MissingNormalState);
    }
    Ok(())
}

fn resolve_action(
    view: &GameView<'_>,
    action: NormalCommandAction,
) -> Result<ClientCommand, NormalInputRejectReason> {
    match action {
        NormalCommandAction::Move(movement) => {
            let command = movement.canonical_command_name();
            movement
                .to_client_command()
                .map_err(|error| NormalInputRejectReason::InvalidMovement { command, error })
        }
        NormalCommandAction::PickOpeningCard { skill } => resolve_opening_pick(view, skill),
        NormalCommandAction::PickNormalLevelUpCard {
            expected_offer_epoch,
            index,
            expected_card_key,
        } => resolve_normal_level_up_pick(view, expected_offer_epoch, index, expected_card_key),
        NormalCommandAction::SkipNormalLevelUp {
            expected_offer_epoch,
        } => resolve_normal_level_up_skip(view, expected_offer_epoch),
        NormalCommandAction::CastSelectedSkill { skill, target: _ } => {
            let selected = selected_opening_skill(view)?;
            if selected != skill {
                return Err(NormalInputRejectReason::SelectedSkillMismatch {
                    requested: skill,
                    selected,
                });
            }
            Err(NormalInputRejectReason::TargetedCastUnsupported { skill })
        }
    }
}

fn resolve_opening_pick(
    view: &GameView<'_>,
    skill: OpeningSkill,
) -> Result<ClientCommand, NormalInputRejectReason> {
    match view.state() {
        PlayState::LevelUp(level) => match level.offer {
            LevelUpOffer::OpeningFirstPick => {
                let Some(index) = level.cards.iter().position(|card| card.skill == skill) else {
                    return Err(NormalInputRejectReason::CardNotOffered {
                        requested: skill,
                        offered: level.cards.iter().map(|card| card.skill).collect(),
                    });
                };
                let index = u8::try_from(index)
                    .map_err(|_| NormalInputRejectReason::CardIndexOutOfRange { index })?;
                Ok(ClientCommand::PickCard { index })
            }
            LevelUpOffer::UnsupportedNonOpeningLevelUp => {
                Err(NormalInputRejectReason::UnsupportedNonOpeningOffer)
            }
            LevelUpOffer::NormalLevelUp => {
                Err(NormalInputRejectReason::NormalLevelUpRequiresEpochAndCardKey)
            }
        },
        other => Err(NormalInputRejectReason::NoOpeningCardOffer {
            state: other.name(),
        }),
    }
}

fn resolve_normal_level_up_pick(
    view: &GameView<'_>,
    expected_offer_epoch: OfferEpoch,
    index: u8,
    expected_card_key: OfferCardKey,
) -> Result<ClientCommand, NormalInputRejectReason> {
    // Read-only authority validation: state is the bounded Normal level-up offer, the
    // immutable hand is coherent, the expected epoch and canonical card key match the
    // offered card at `index`, and the card has a supported application right now. The
    // canonical pick carries only the validated exact index.
    view.validate_normal_offer_pick(expected_offer_epoch, index, expected_card_key)
        .map_err(|reason| NormalInputRejectReason::NormalOfferRejected { reason })?;
    Ok(ClientCommand::PickCard { index })
}

fn resolve_normal_level_up_skip(
    view: &GameView<'_>,
    expected_offer_epoch: OfferEpoch,
) -> Result<ClientCommand, NormalInputRejectReason> {
    match view.state() {
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
            level
                .validate_hand_contract()
                .map_err(|reason| NormalInputRejectReason::NormalOfferRejected { reason })?;
            let hand = view
                .offer_hand()
                .ok_or(NormalInputRejectReason::NormalOfferRejected {
                    reason: NormalOfferError::MissingHandIdentity,
                })?;
            if hand.offer_epoch != expected_offer_epoch {
                return Err(NormalInputRejectReason::NormalOfferRejected {
                    reason: NormalOfferError::StaleOffer {
                        expected: expected_offer_epoch,
                        found: hand.offer_epoch,
                    },
                });
            }
            let runtime = view.normal_offer_runtime().ok_or(
                NormalInputRejectReason::NormalOfferRejected {
                    reason: NormalOfferError::MissingHandIdentity,
                },
            )?;
            runtime
                .validate()
                .map_err(|reason| NormalInputRejectReason::NormalOfferRejected { reason })?;
            runtime
                .validate_open_hand(hand)
                .map_err(|reason| NormalInputRejectReason::NormalOfferRejected { reason })?;
            if view.normal_world().is_none() {
                return Err(NormalInputRejectReason::NormalOfferRejected {
                    reason: NormalOfferError::NoOpenNormalOffer,
                });
            }
            if runtime.skip_remaining == 0 {
                return Err(NormalInputRejectReason::NormalOfferRejected {
                    reason: NormalOfferError::SkipLimitExhausted,
                });
            }
            Ok(ClientCommand::SkipCards)
        }
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp => {
            Err(NormalInputRejectReason::UnsupportedNonOpeningOffer)
        }
        _ => Err(NormalInputRejectReason::NormalOfferRejected {
            reason: NormalOfferError::OfferIsNotNormalLevelTwo,
        }),
    }
}

fn selected_opening_skill(view: &GameView<'_>) -> Result<OpeningSkill, NormalInputRejectReason> {
    if let Some(world) = view.normal_world() {
        let skills = world.skills();
        let mut selected = None;
        for kind in SkillKind::ALL {
            if skills.is_known(kind) {
                if selected.is_some() {
                    return Err(NormalInputRejectReason::AmbiguousKnownSkills);
                }
                selected = Some(match kind {
                    SkillKind::FireBolt => OpeningSkill::FireBolt,
                    SkillKind::ChargedBolt => OpeningSkill::ChargedBolt,
                    SkillKind::IceBolt => OpeningSkill::IceBolt,
                });
            }
        }
        return selected.ok_or(NormalInputRejectReason::NoKnownOpeningSkill);
    }
    view.hero()
        .action
        .as_ref()
        .map(|action| action.skill)
        .ok_or(NormalInputRejectReason::NoKnownOpeningSkill)
}
