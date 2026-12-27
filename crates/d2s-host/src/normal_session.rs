//! Bounded, Bevy-free Normal session driver.
//!
//! This module is the shared native/web application facade around the already
//! authoritative Normal host primitives. It owns exactly one deterministic
//! chain per [`NormalSession::advance_window`] call and introduces **no**
//! gameplay scheduler, no Bevy `FixedUpdate`, no wall clock, no unseeded RNG,
//! no OS/DOM input collection and no player-controlled mutation bypass:
//!
//! 1. **Canonical input admission** — the bounded, ordered pending queue of
//!    this session's [`NormalLiveInputReceiver`] is committed by one
//!    all-or-nothing `NormalLiveInputReceiver::commit` call against the
//!    `NormalController`. Every command id, session/generation/target-tick,
//!    per-tick sequence, UI-revision guard, payload validation and ledger
//!    deduplication rule remains controller-owned. A rejected cohort leaves
//!    both the receiver queue and the controller completely unchanged and
//!    returns the actual typed [`NormalInputError`]; the window does not
//!    advance the clock or publish a frame after a rejected cohort.
//! 2. **Between-tick modal resolution** — only when the authoritative state is
//!    `LevelUp(OpeningFirstPick)` with an admitted `PickCard` at the queue front, or
//!    `LevelUp(NormalLevelUp)` with an admitted `PickCard`/`SkipCards` at the queue front,
//!    does the session call `NormalController::apply_between_tick_commands`. That
//!    resolves the real displayed opening choice or bounded Normal level-2 card pick/skip
//!    at the same tick without advancing time, timers or RNG. Movement-only/Playing states
//!    and the explicit unsupported non-opening level-up state never call it.
//! 3. **Canonical single clock** — the session owns one existing
//!    [`HostFrameAccumulator`] and always delegates to
//!    `NormalController::advance_host_frame(&mut accumulator, frame_seconds)`
//!    with the externally supplied elapsed seconds unchanged. Validation
//!    (non-finite/negative), the `MAX_FRAME_SECONDS` clamp, complete-tick
//!    emission, catch-up interruption and the non-playing zero-tick/carry-reset
//!    behavior for `Paused`, `LevelUp(_)` and a dead Normal world are all the
//!    existing `Game`/accumulator contract; the session neither pre-validates
//!    nor guesses pause state and never resets the accumulator itself.
//! 4. **Paired publication only when needed** — at most one existing
//!    [`NormalPresentationStep`] is produced per window by
//!    [`publish_normal_presentation`] (the sealed `Arc<PublishedFrame>` is never
//!    re-wrapped or re-sequenced by the session). The first window always
//!    publishes; later windows publish only when the authoritative tick, the
//!    authoritative UI revision, or an explicit host
//!    [`NormalSession::request_keyframe`] hint changed. The decision reads only
//!    the read-only host view plus the session's two-field presentation cursor;
//!    it never reads RNG, forge an id, or advance simulation for a renderer
//!    frame. Adoption requests the existing host keyframe recovery hint, so the
//!    first window publishes a complete self-contained keyframe even when the
//!    adopted controller already published at the same fresh authority boundary
//!    (the first sequence may then be greater than 1, and no session,
//!    generation, slot or authority state is reset). A publication failure (for
//!    example a genuine typed actor-attack timing incompatibility or invalid
//!    hero animation facts) is propagated unchanged and is atomic for
//!    publication only: publisher history, last sealed frame and the session
//!    cursor are untouched and no stale step is returned, while authoritative
//!    state remains whatever the earlier stages of that window committed.
//!
//! Failure stages are scoped to the stage that produced them; a window is not
//! one all-or-nothing transaction across all four stages. A rejected input
//! cohort (`NormalSessionError::Input`) changes neither receiver queue,
//! controller, clock nor publication. A failed between-tick resolution
//! (`NormalSessionError::BetweenTick`) rolls back only its own controller
//! transaction and leaves the clock untouched and nothing published; the input
//! cohort admitted in stage 1 remains committed. A host-frame advance failure
//! (`NormalSessionError::Advance`) is controller-owned, does not publish, and
//! its effect on the accumulator depends on the cause:
//! - `SimError::FrameTime` (non-finite/negative `frame_seconds`) is rejected by
//!   the accumulator's input validation in `HostFrameAccumulator::begin_frame`
//!   before any tick runs, so the accumulator (carry, interpolation metadata
//!   and epoch), tick and authority are unchanged;
//! - any other `SimError` from tick execution follows the canonical
//!   `Game::advance_host_frame` rollback contract: the controller is restored to
//!   its state at the start of that call and
//!   `HostFrameAccumulator::interrupt_catch_up` is called (discarding carry,
//!   bumping the interpolation epoch and setting `reset_this_frame` with
//!   `interpolation_reset`), so the accumulator is intentionally **not**
//!   preserved in that case. The session neither restores nor resets the clock
//!   itself.
//!
//! In both advance-failure cases the failure does **not** roll back stage 1's
//! admitted input cohort (or stage 2's between-tick resolution): those stay in
//! the canonical ledger/queue and a later valid window executes them once. A
//! publication failure (`NormalSessionError::Presentation`) leaves the
//! controller at the state its earlier stages reached, touches only publication
//! state atomically and retries on a later window.
//!
//! Optional bounded combat-status presentation is an explicit opt-in
//! ([`NormalSession::enable_bounded_combat_status_presentation`] or
//! [`NormalSession::advance_window_bounded`]). The default session path,
//! outcome type, timing, input/cohort/clock behavior and legacy no-active-world
//! acceptance above are unchanged when the opt-in is absent. When opted in,
//! each actually published frame is produced through
//! [`publish_normal_presentation_with_combat_status`] so the same immutable
//! authoritative view supplies the sealed frame and the validated bounded
//! status; quiet windows publish nothing and return no new status, and
//! unavailable bounded status fails typed (`NormalSessionError::BoundedPresentation`)
//! before any window stage or authority mutation.
//!
//! Ownership and input policy:
//! - All new state in [`NormalSession`] is presentation bookkeeping (the last
//!   published tick and UI revision plus the first-publication marker, the
//!   explicit bounded-status opt-in flag and, only for opted-in sessions, a
//!   clone of the latest validated companion holding the last sealed frame for
//!   [`NormalSession::latest_combat_presentation`]). No authoritative mirror,
//!   no unbounded history and no retained frame history live in the session;
//!   each returned step is moved to the caller for its own bounded
//!   `FrameCursor` accept flow. The existing host recovery hint
//!   (`keyframe_requested` / `presentation_epoch`) belongs to the adopted
//!   `NormalController`; adoption sets it once so the first publication is
//!   guaranteed to be a complete keyframe.
//! - Inputs are logical and explicit: a caller enqueues an already-built
//!   [`NormalCommandInput`] (movement/opening-card choice with the UI revision
//!   captured at the actual UI event, not a wall-clock stamp), or applies a
//!   [`NormalSessionAction`]. Order is strict FIFO. Nothing in this module
//!   injects automatic movement, card picks, casts or autocast targets; the
//!   bounded Normal world's existing combat behavior is neither added to nor
//!   suppressed.
//! - `Pause` / `Resume` are real `NormalLiveInputReceiver` transitions (empty
//!   receiver queue required), not direct game rewrites. Because the queue is
//!   never silently dropped, a stale movement event held while paused is
//!   reported typed (`AdmissionRejected(StateInconsistent { state: "paused" })`)
//!   and a following transition fails typed with
//!   `PendingInputsNotCommitted`; the application resolves the order explicitly
//!   by calling [`NormalSession::clear_pending_inputs`] (which returns the
//!   discarded events for inspection) and then retrying the transition. Delayed
//!   controls are permitted; only the caller discards input.
//! - The bounded Normal level-2 offer is displayed as explicit typed unsupported
//!   presentation: the sealed client UI protocol has no normal-offer kind/epoch/card-key
//!   mapping, so publication returns `NormalProjectionError::UnsupportedNormalLevelUpPresentation`
//!   carrying immutable same-view offer facts/metadata (and the paired same-view
//!   `NormalCombatStatus` through the bounded companion factory) instead of an ambiguous
//!   empty/opening-looking frame. Authority stays frozen at the tick boundary and the
//!   canonical between-tick `PickCard`/`SkipCards` path resolves the supportable held
//!   Fire/Ice rank upgrade or bounded skip.
//! - The explicit unsupported non-opening level-up offer (legacy states and a held rank-2
//!   skill whose next pending level would need the unsupported level-3 pool) stays a frozen
//!   typed state: the world does not advance, `opening_choices()` is `None` (never an
//!   opening hand) and no card pick or skip can be admitted or granted.
//!
//! Scope: this is a driver around the already verified bounded Normal slice,
//! not a complete game, network session, replay service or native/web runtime
//! proof. No Bevy dependency, renderer state or platform I/O exists here.

use std::fmt;

use d2s_content::ContentManifest;
use d2s_content::encounter::EncounterSliceManifest;
use d2s_sim::game::{Game, NormalGameInit, NormalStagedFixture};
use d2s_sim::host::HostFrameAccumulator;
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, GameView, HostFrameOutcome, LevelUpOffer, PlayState,
    SimError, StateTransition, Tick, UiRevision,
};

use crate::host::{NormalController, NormalHostError};
use crate::normal_input::{
    NormalCommandInput, NormalHostTransition, NormalInputError, NormalInputOutcome,
    NormalLiveInputReceiver,
};
use crate::normal_presentation::{
    NormalCombatPresentationError, NormalCombatPresentationStep, NormalPresentationStep,
    publish_normal_presentation, publish_normal_presentation_with_combat_status,
};
use crate::normal_projection::NormalFrameMeta;
use crate::normal_status::{NormalStatusError, normal_combat_status};

/// One ordered application-level Normal session action.
///
/// `Command` appends one validated logical command input to the bounded,
/// explicitly ordered receiver queue; `Pause` / `Resume` apply the real
/// receiver host transition immediately (requiring an empty pending queue).
/// Applying actions in caller order therefore preserves the actual UI event
/// order and fails closed with the receiver's existing typed error; this enum
/// performs no soft-command filtering, coalescing, rewriting or implicit
/// dropping of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalSessionAction {
    /// Enqueue one logical Normal command-producing input event (FIFO).
    Command(NormalCommandInput),
    /// Apply an explicit host Pause transition (requires an empty pending queue).
    Pause,
    /// Apply an explicit host Resume transition (requires an empty pending queue).
    Resume,
}

/// Typed result of applying one [`NormalSessionAction`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalSessionActionOutcome {
    /// The command input was appended to the bounded pending queue; `pending`
    /// is the resulting queue length.
    Queued { pending: usize },
    /// An explicit Pause/Resume transition was applied atomically without time
    /// advancement.
    Transition(StateTransition),
}

/// Typed failure of one session stage. Every variant is atomic with respect to
/// the stage that produced it, exactly as documented by the underlying
/// controller/input/publication primitive; stages that already completed
/// earlier in the same [`NormalSession::advance_window`] call remain committed
/// (the window is not rolled back as a whole).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalSessionError {
    /// Pending input admission/translation/transition failed; receiver queue and
    /// controller are unchanged (all-or-nothing admission). The clock was not
    /// advanced and no frame was published. Includes the actual typed admission
    /// rejection.
    Input(NormalInputError),
    /// Canonical between-tick resolution failed and its own controller
    /// transaction rolled back atomically. The input cohort already admitted in
    /// stage 1 remains in the canonical ledger/queue; the clock was not advanced
    /// and no frame was published.
    BetweenTick(SimError),
    /// Canonical host-frame advance failed. This applies only to this stage's
    /// clock, tick and intended host-frame outcome: prior stages of the same
    /// window are not rolled back, so any input cohort already admitted and any
    /// between-tick resolution already applied stay committed in the
    /// controller ledger/queue, and a later valid window applies the
    /// already-admitted input once (no re-admission or duplication). No frame
    /// is published on this error.
    ///
    /// The accumulator effect is cause-dependent and controller-owned:
    /// - `SimError::FrameTime` (non-finite/negative `frame_seconds`) is rejected
    ///   by `HostFrameAccumulator::begin_frame` validation before any tick
    ///   executes; the accumulator (carry and interpolation metadata), tick and
    ///   authority are unchanged.
    /// - Any other `SimError` from tick execution follows the canonical
    ///   `Game::advance_host_frame` contract: the controller is restored to its
    ///   state at the start of that call and
    ///   `HostFrameAccumulator::interrupt_catch_up` discards carry, bumps the
    ///   interpolation epoch and sets `reset_this_frame` with
    ///   `interpolation_reset`. The accumulator is therefore not preserved for
    ///   these tick-execution errors, and the session neither restores nor
    ///   resets it itself.
    Advance(SimError),
    /// Paired presentation publication failed atomically (for example a genuine
    /// typed actor attack timing incompatibility or invalid animation facts).
    /// Authoritative controller state is whatever the earlier stages of this
    /// window committed; publisher history, the last sealed frame and the
    /// session presentation cursor are unchanged, and no stale step is returned.
    ///
    /// The exact [`NormalHostError`] is boxed only as an in-memory payload so
    /// this session stage error stays compact on every `Result` path; its
    /// diagnostics, equality, `Clone`/`Debug` contents and public meaning are
    /// unchanged (not a wire/save schema change).
    Presentation(Box<NormalHostError>),
    /// Opted-in bounded combat-status presentation failed. The exact
    /// [`NormalCombatPresentationError`] is preserved distinctly: a bounded
    /// status failure (for example
    /// [`NormalStatusError::NoActiveBoundedWorld`]) is never flattened into a
    /// host error or replaced with default facts, and an existing host
    /// publication error stays wrapped in its original form inside
    /// [`NormalCombatPresentationError::Host`]. Boxed only as an in-memory
    /// payload for the same size reason; diagnostics and meaning are unchanged.
    BoundedPresentation(Box<NormalCombatPresentationError>),
}

impl fmt::Display for NormalSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(error) => write!(f, "normal session input failed: {error}"),
            Self::BetweenTick(error) => {
                write!(f, "normal session between-tick resolution failed: {error}")
            }
            Self::Advance(error) => write!(f, "normal session host frame failed: {error}"),
            Self::Presentation(error) => {
                write!(f, "normal session presentation failed: {}", error.as_ref())
            }
            Self::BoundedPresentation(error) => write!(
                f,
                "normal session bounded presentation failed: {}",
                error.as_ref()
            ),
        }
    }
}

impl std::error::Error for NormalSessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Input(error) => Some(error),
            Self::BetweenTick(error) | Self::Advance(error) => Some(error),
            Self::Presentation(error) => Some(error.as_ref()),
            Self::BoundedPresentation(error) => Some(error.as_ref()),
        }
    }
}

impl From<NormalInputError> for NormalSessionError {
    fn from(error: NormalInputError) -> Self {
        Self::Input(error)
    }
}

impl From<NormalHostError> for NormalSessionError {
    fn from(error: NormalHostError) -> Self {
        Self::Presentation(Box::new(error))
    }
}

impl From<NormalCombatPresentationError> for NormalSessionError {
    fn from(error: NormalCombatPresentationError) -> Self {
        Self::BoundedPresentation(Box::new(error))
    }
}

/// Result of one coherent [`NormalSession::advance_window`] step, in chain
/// order: input admission, optional between-tick resolution, canonical host
/// frame advance, and at most one paired presentation step.
#[derive(Debug)]
pub struct NormalSessionAdvance {
    /// Canonical input admission outcome (`Idle` when nothing was queued, or
    /// the controller `CommandReceipt` for the complete admitted cohort).
    pub input: NormalInputOutcome,
    /// Present only when an admitted opening-card pick was resolved between
    /// ticks by `NormalController::apply_between_tick_commands` (same tick, no
    /// time/RNG advance).
    pub between_tick: Option<BetweenTickOutcome>,
    /// Canonical host-frame outcome from `NormalController::advance_host_frame`
    /// driven by this session's single `HostFrameAccumulator`.
    pub frame: HostFrameOutcome,
    /// At most one paired sealed presentation step; `None` when the tick, UI
    /// revision and keyframe hint were unchanged since the last publication.
    /// Ownership is moved to the caller for its own `FrameCursor` accept flow.
    pub presentation: Option<NormalPresentationStep>,
}

/// Validated outcome of one opted-in bounded-status Normal session window.
///
/// All fields are private and only the session can construct one: the sealed
/// frame, window stage outcomes and optional same-view
/// [`NormalCombatPresentationStep`] come from one coherent
/// [`NormalSession::advance_window_bounded`] call. `combat_presentation` is
/// `Some` exactly when this window actually published a new paired frame, and
/// `None` when the unchanged tick/UI revision and keyframe hint required no
/// publication (no frame is manufactured merely to expose status). Consumers
/// read the fields through read-only getters; they cannot assemble a mismatched
/// status/step pair or write a forged status into this outcome.
#[derive(Debug)]
pub struct NormalSessionCombatAdvance {
    input: NormalInputOutcome,
    between_tick: Option<BetweenTickOutcome>,
    frame: HostFrameOutcome,
    combat_presentation: Option<NormalCombatPresentationStep>,
}

impl NormalSessionCombatAdvance {
    /// Canonical input admission outcome for this window.
    pub fn input(&self) -> &NormalInputOutcome {
        &self.input
    }

    /// Between-tick opening-card resolution outcome, when one occurred.
    pub fn between_tick(&self) -> Option<&BetweenTickOutcome> {
        self.between_tick.as_ref()
    }

    /// Canonical host-frame advance outcome for this window.
    pub fn frame(&self) -> &HostFrameOutcome {
        &self.frame
    }

    /// The paired sealed presentation frame produced by this window, if any.
    pub fn presentation(&self) -> Option<&NormalPresentationStep> {
        self.combat_presentation
            .as_ref()
            .map(NormalCombatPresentationStep::presentation)
    }

    /// The validated bounded presentation companion captured from the exact
    /// same immutable authoritative view as this window's published sealed
    /// frame, or `None` when this window published no new frame.
    pub fn combat_presentation(&self) -> Option<&NormalCombatPresentationStep> {
        self.combat_presentation.as_ref()
    }

    /// Consume the outcome into its component read-only values in chain order.
    pub fn into_parts(
        self,
    ) -> (
        NormalInputOutcome,
        Option<BetweenTickOutcome>,
        HostFrameOutcome,
        Option<NormalCombatPresentationStep>,
    ) {
        (
            self.input,
            self.between_tick,
            self.frame,
            self.combat_presentation,
        )
    }
}

/// Minimal presentation-only change cursor: the authoritative tick and UI
/// revision of the last successfully published paired step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PublishedCursor {
    tick: Tick,
    ui_revision: UiRevision,
}

/// Bounded Normal session driver owning one authoritative
/// [`NormalController`], one bounded ordered [`NormalLiveInputReceiver`], one
/// canonical [`HostFrameAccumulator`] and the presentation change cursor.
///
/// Construction requires a verified Normal controller at the fresh authority
/// boundary (tick 0, initial UI revision; use [`NormalSession::from_controller`]
/// with a `NormalController::from_game` result, [`NormalSession::new`] for the
/// movement/opening-hand Normal slice, or [`NormalSession::new_staged`] for an
/// explicit staged fixture). A validated controller already at that boundary is
/// adoptable even if it was restored through an existing host save loader or
/// already published; adoption preserves its publisher history and requests a
/// keyframe recovery hint so the first publication is a complete keyframe.
/// There is no `Default`, no implicit scenario/class/spawn, no unseeded state
/// and no public mutable controller access: callers mutate authority only
/// through the typed input/admission path and the explicit host transitions.
#[derive(Debug)]
pub struct NormalSession {
    controller: NormalController,
    input: NormalLiveInputReceiver,
    clock: HostFrameAccumulator,
    last_published: Option<PublishedCursor>,
    bounded_combat_status: bool,
    latest_combat_presentation: Option<NormalCombatPresentationStep>,
}

impl NormalSession {
    /// Adopt a fresh-authority verified Normal controller into a new session.
    ///
    /// Only a fresh authority boundary is accepted (tick 0, initial UI
    /// revision); a progressed controller (tick greater than 0 or a later UI
    /// revision) fails typed with [`NormalHostError::NotFreshController`], and
    /// a synthetic controller fails with [`NormalHostError::WrongMode`]
    /// (validation delegates to the existing host metadata check).
    ///
    /// This constructor is not itself a save or presentation-checkpoint
    /// deserializer, and it never resets identity or rewinds authority. It does
    /// legitimately accept any already validated `NormalController` that sits at
    /// this boundary, including one freshly built, one that already published
    /// at the boundary, or one loaded through the existing host save loaders
    /// (for example `NormalController::load_normal_save` from a save and paired
    /// checkpoint whose restored tick is 0 and UI revision is the initial
    /// revision). Save-bundle serialization/loading and checkpoint restoration
    /// remain owned by the existing host APIs outside this session.
    ///
    /// The adopted controller may already have published presentation frames
    /// at this same boundary (its publisher history and sequence are
    /// preserved and never reset). Adoption therefore calls the existing
    /// presentation recovery hint [`NormalController::request_keyframe`], which
    /// increments only the presentation epoch hint and changes no authoritative
    /// tick, RNG, UI revision, session/generation, command ledger or
    /// presentation slot state. Consequently `keyframe_requested()` is true and
    /// `presentation_epoch()` advances by this adoption (to 1 for a newly
    /// constructed or merely published controller) until the first window
    /// publishes a complete self-contained keyframe (at the adopted publisher's
    /// next sequence, which may be greater than 1) accepted by a fresh
    /// `FrameCursor`.
    pub fn from_controller(controller: NormalController) -> Result<Self, NormalHostError> {
        let meta = controller.frame_meta()?;
        let ui_revision = controller.view().ui_revision();
        if meta.tick.get() != 0 || ui_revision.get() != UiRevision::INITIAL.get() {
            return Err(NormalHostError::NotFreshController {
                tick: meta.tick.get(),
                ui_revision: ui_revision.get(),
            });
        }
        let mut controller = controller;
        // Presentation-only recovery hint: guarantee the first session window
        // publishes a complete keyframe even if this controller already
        // published frames at the same unchanged fresh authority boundary.
        controller.request_keyframe();
        Ok(Self {
            controller,
            input: NormalLiveInputReceiver::new(),
            clock: HostFrameAccumulator::new(),
            last_published: None,
            bounded_combat_status: false,
            latest_combat_presentation: None,
        })
    }

    /// Construct the verified movement/opening-hand Normal slice
    /// (`Game::new_normal`) through the existing host constructor and adopt it.
    /// Both manifests must be verified content; validation is `Game`-owned.
    pub fn new(
        init: NormalGameInit,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Self, NormalHostError> {
        let controller = NormalController::new(init, base_manifest, opening_manifest)?;
        Self::from_controller(controller)
    }

    /// Construct an explicitly staged bounded Normal fixture through the
    /// existing `Game::new_normal_staged` constructor with verified manifests
    /// and an explicit fixture/opening plan, then adopt the fresh controller.
    /// There is no implicit opening card, spawn or scenario.
    pub fn new_staged(
        init: NormalGameInit,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
        fixture: NormalStagedFixture,
    ) -> Result<Self, NormalHostError> {
        let game = Game::new_normal_staged(
            init,
            base_manifest,
            opening_manifest,
            encounter_manifest,
            fixture,
        )
        .map_err(|error| NormalHostError::Init(Box::new(error)))?;
        let controller = NormalController::from_game(game)?;
        Self::from_controller(controller)
    }

    /// Read-only borrowed authoritative view (for status/bootstrap metadata and
    /// tests). Never exposes mutable controller or game access; per-frame
    /// presentation must come from the paired [`NormalPresentationStep`].
    pub fn view(&self) -> GameView<'_> {
        self.controller.view()
    }

    /// Captured stream/frame metadata from the authoritative view (session,
    /// generation, tick and canonical 1/30 tick duration).
    pub fn frame_meta(&self) -> Result<NormalFrameMeta, NormalHostError> {
        self.controller.frame_meta()
    }

    /// Read-only access to the session's canonical host frame accumulator
    /// (carry/interpolation metadata). The accumulator remains owned by the
    /// session; callers cannot replace or reset it.
    pub fn clock(&self) -> &HostFrameAccumulator {
        &self.clock
    }

    /// Append one already-validated logical command input to the bounded
    /// ordered receiver queue. Overflow is rejected typed
    /// (`QueueFull { capacity }`) without changing existing queued events or
    /// the controller; nothing is coalesced or dropped.
    pub fn enqueue_input(&mut self, input: NormalCommandInput) -> Result<(), NormalInputError> {
        self.input.try_enqueue(input)
    }

    /// Explicitly discard all pending receiver inputs, returning them in order
    /// for inspection. This is the only input discard path; the session never
    /// silently drops queued events (for example a movement event held while
    /// paused).
    pub fn clear_pending_inputs(&mut self) -> Vec<NormalCommandInput> {
        self.input.clear_pending()
    }

    /// Read-only iteration over pending receiver inputs in enqueue order.
    pub fn pending_inputs(&self) -> impl Iterator<Item = &NormalCommandInput> {
        self.input.pending()
    }

    /// Number of pending receiver inputs.
    pub fn pending_input_count(&self) -> usize {
        self.input.len()
    }

    /// Apply an explicit receiver Pause/Resume transition. Fails typed with
    /// [`NormalInputError::PendingInputsNotCommitted`] while receiver inputs are
    /// pending (commit or clear them first) and propagates the controller's
    /// exact transition error atomically otherwise.
    pub fn apply_transition(
        &mut self,
        transition: NormalHostTransition,
    ) -> Result<StateTransition, NormalInputError> {
        self.input
            .apply_transition(&mut self.controller, transition)
    }

    /// Apply an explicit host Pause transition (requires an empty receiver
    /// queue). Does not advance time, timers or RNG.
    pub fn pause(&mut self) -> Result<StateTransition, NormalInputError> {
        self.input.pause(&mut self.controller)
    }

    /// Apply an explicit host Resume transition (requires an empty receiver
    /// queue). Does not advance time, timers or RNG.
    pub fn resume(&mut self) -> Result<StateTransition, NormalInputError> {
        self.input.resume(&mut self.controller)
    }

    /// Apply one ordered [`NormalSessionAction`]: enqueue a command input, or
    /// apply an explicit Pause/Resume host transition. Fails closed with the
    /// receiver's typed error and performs no implicit reordering or drop.
    pub fn apply_action(
        &mut self,
        action: NormalSessionAction,
    ) -> Result<NormalSessionActionOutcome, NormalInputError> {
        match action {
            NormalSessionAction::Command(input) => {
                self.input.try_enqueue(input)?;
                Ok(NormalSessionActionOutcome::Queued {
                    pending: self.input.len(),
                })
            }
            NormalSessionAction::Pause => self
                .input
                .pause(&mut self.controller)
                .map(NormalSessionActionOutcome::Transition),
            NormalSessionAction::Resume => self
                .input
                .resume(&mut self.controller)
                .map(NormalSessionActionOutcome::Transition),
        }
    }

    /// Request a complete presentation keyframe through the existing host
    /// recovery hint (`NormalController::request_keyframe`). This touches no
    /// authoritative state, RNG, tick, UI revision or command ledger; it only
    /// makes the next [`Self::advance_window`] publish a complete keyframe at
    /// the next snapshot sequence even when tick and UI revision are unchanged.
    pub fn request_keyframe(&mut self) {
        self.controller.request_keyframe();
    }

    /// Whether a presentation keyframe is requested and not yet satisfied by a
    /// successful publication.
    pub fn keyframe_requested(&self) -> bool {
        self.controller.keyframe_requested()
    }

    /// Presentation-only recovery hint epoch. Adoption requests the initial
    /// keyframe hint (so this starts at 1 for a controller that had not already
    /// requested one) and each [`Self::request_keyframe`] call increments it;
    /// successful publication does not change the epoch.
    pub fn presentation_epoch(&self) -> u64 {
        self.controller.presentation_epoch()
    }

    /// Explicitly opt this session into bounded combat-status presentation.
    ///
    /// The current authoritative read-only view is validated with
    /// [`normal_combat_status`] first. Only when bounded status is actually
    /// available does the session enable the opt-in flag; a status failure
    /// (for example [`NormalStatusError::NoActiveBoundedWorld`] for the
    /// movement-only Normal slice) is returned typed while leaving the opt-in
    /// state, controller, clock, input queue, ledger, RNG and publication
    /// history unchanged. No frame is published by this call and no
    /// default/zero/full-mana/known-skill status is invented.
    ///
    /// Once enabled, [`Self::advance_window`] publishes through the validated
    /// bounded companion and stores the latest companion for
    /// [`Self::latest_combat_presentation`], and
    /// [`Self::advance_window_bounded`] additionally returns the companion for
    /// the exact window that published it.
    pub fn enable_bounded_combat_status_presentation(&mut self) -> Result<(), NormalStatusError> {
        normal_combat_status(&self.controller.view())?;
        self.bounded_combat_status = true;
        Ok(())
    }

    /// Whether this session was explicitly opted into bounded combat-status
    /// presentation. Default is `false`.
    pub fn bounded_combat_status_presentation_enabled(&self) -> bool {
        self.bounded_combat_status
    }

    /// Immutable companion captured from the exact same authoritative view as
    /// the last sealed frame published by this opted-in session, or `None`
    /// before any opted-in publication or for default legacy sessions.
    pub fn latest_combat_presentation(&self) -> Option<&NormalCombatPresentationStep> {
        self.latest_combat_presentation.as_ref()
    }

    /// Drive one coherent application window in the fixed chain order:
    /// input admission -> between-tick opening pick resolution -> canonical
    /// host-frame advance -> paired publication when needed.
    ///
    /// Each failure returns the exact typed error for its stage without running
    /// later stages, and is atomic only for that stage:
    /// - a rejected input cohort ([`NormalSessionError::Input`]) leaves the
    ///   receiver queue, controller, clock and publication untouched;
    /// - a failed between-tick resolution ([`NormalSessionError::BetweenTick`])
    ///   rolls back only its own transaction; stage 1's admitted cohort stays
    ///   committed, the clock is untouched and nothing is published;
    /// - a failed host-frame advance ([`NormalSessionError::Advance`]) does not
    ///   publish and does not undo stage 1's admitted input cohort or stage 2's
    ///   between-tick resolution; a later valid window executes that
    ///   already-admitted input once. `SimError::FrameTime` validation rejects
    ///   before the tick loop, leaving the accumulator and tick unchanged,
    ///   whereas any other `SimError` from tick execution follows the canonical
    ///   `Game::advance_host_frame` contract of restoring the state from the
    ///   start of that call and calling
    ///   `HostFrameAccumulator::interrupt_catch_up` (carry discarded, epoch
    ///   bumped, interpolation reset), so the accumulator is not preserved then;
    /// - a failed publication ([`NormalSessionError::Presentation`]) leaves the
    ///   session cursor unchanged and returns no stale frame, so a later window
    ///   retries the changed authoritative state at the next uncontested
    ///   sequence.
    pub fn advance_window(
        &mut self,
        frame_seconds: f64,
    ) -> Result<NormalSessionAdvance, NormalSessionError> {
        if self.bounded_combat_status {
            // An opted-in session validates bounded status before any stage so
            // an unavailable status never mutates authority or publication
            // history. When available, the returned status is still captured
            // only by the bounded factory at actual publication.
            self.validate_opted_in_status()?;
        }
        let (input, between_tick, frame) = self.run_window_stages(frame_seconds)?;
        let presentation = if self.bounded_combat_status {
            self.publish_bounded_if_needed()?
                .map(NormalCombatPresentationStep::into_presentation)
        } else {
            self.publish_if_needed()?
        };
        Ok(NormalSessionAdvance {
            input,
            between_tick,
            frame,
            presentation,
        })
    }

    /// Opt-in bounded-status window producer: identical stage chain, timing,
    /// input admission, between-tick resolution, canonical clock, publication
    /// trigger and authority behavior as [`Self::advance_window`], but every
    /// actually published frame is paired with the validated
    /// [`NormalCombatPresentationStep`] captured from the same immutable
    /// authoritative view before publication via
    /// [`publish_normal_presentation_with_combat_status`].
    ///
    /// Bounded status availability is validated read-only before any window stage
    /// runs. If that pre-validation fails, the typed `BoundedPresentation` error
    /// preserves the opt-in state, controller, clock, input queue, ledger, RNG and
    /// last published companion, and no frame is emitted. Otherwise, earlier input
    /// and tick stages may commit before a bounded publication failure. Such a
    /// failure returns the exact typed error without emitting the failed frame,
    /// but does not roll back those earlier stages or an already-published frame;
    /// the presentation cursor and last accepted companion remain unchanged.
    /// Defensive post-publish checks likewise do not undo a committed frame.
    /// Calling this method on a bounded Normal world marks the session opted in on
    /// successful pre-validation; a movement-only session remains default/legacy
    /// and fails typed with [`NormalStatusError::NoActiveBoundedWorld`].
    ///
    /// A window that changes nothing (same tick/UI revision and no requested
    /// keyframe) returns `combat_presentation() == None` and publishes no frame
    /// merely to expose status.
    pub fn advance_window_bounded(
        &mut self,
        frame_seconds: f64,
    ) -> Result<NormalSessionCombatAdvance, NormalSessionError> {
        // Validate bounded status availability before any stage/authority
        // mutation. The returned status is never taken from this pre-check;
        // it comes from the bounded companion at actual publication.
        normal_combat_status(&self.controller.view()).map_err(|error| {
            NormalSessionError::BoundedPresentation(Box::new(
                NormalCombatPresentationError::Status(error),
            ))
        })?;
        self.bounded_combat_status = true;
        let (input, between_tick, frame) = self.run_window_stages(frame_seconds)?;
        let combat_presentation = self.publish_bounded_if_needed()?;
        Ok(NormalSessionCombatAdvance {
            input,
            between_tick,
            frame,
            combat_presentation,
        })
    }

    fn validate_opted_in_status(&self) -> Result<(), NormalSessionError> {
        normal_combat_status(&self.controller.view())
            .map(|_| ())
            .map_err(|error| {
                NormalSessionError::BoundedPresentation(Box::new(
                    NormalCombatPresentationError::Status(error),
                ))
            })
    }

    fn run_window_stages(
        &mut self,
        frame_seconds: f64,
    ) -> Result<
        (
            NormalInputOutcome,
            Option<BetweenTickOutcome>,
            HostFrameOutcome,
        ),
        NormalSessionError,
    > {
        // 1. All-or-nothing canonical admission of the complete pending cohort.
        let input = self.input.commit(&mut self.controller)?;
        // 2. Resolve an admitted opening-card pick between ticks only when the
        //    canonical controller state and queue front actually call for it.
        let between_tick = self.resolve_between_tick_commands()?;
        // 3. Single canonical clock: validation, clamp, non-playing zero ticks
        //    and carry/interpolation resets are all Game-owned.
        let frame = self
            .controller
            .advance_host_frame(&mut self.clock, frame_seconds)
            .map_err(NormalSessionError::Advance)?;
        Ok((input, between_tick, frame))
    }

    fn resolve_between_tick_commands(
        &mut self,
    ) -> Result<Option<BetweenTickOutcome>, NormalSessionError> {
        let applies = {
            let view = self.controller.view();
            let front = view
                .pending_commands()
                .next()
                .map(|envelope| envelope.payload());
            match (view.state(), front) {
                // Opening first pick: only a canonical PickCard resolves.
                (PlayState::LevelUp(level), Some(ClientCommand::PickCard { .. }))
                    if level.offer == LevelUpOffer::OpeningFirstPick =>
                {
                    true
                }
                // Bounded Normal level-2 offer: canonical PickCard (already admission-checked
                // against the immutable hand/application) or SkipCards (admission-checked
                // against the authoritative per-run skip runtime) resolves between ticks.
                (PlayState::LevelUp(level), Some(ClientCommand::PickCard { .. }))
                    if level.offer == LevelUpOffer::NormalLevelUp =>
                {
                    true
                }
                (PlayState::LevelUp(level), Some(ClientCommand::SkipCards))
                    if level.offer == LevelUpOffer::NormalLevelUp =>
                {
                    true
                }
                // The explicit unsupported non-opening offer (legacy or held rank-2) never
                // resolves between ticks.
                _ => false,
            }
        };
        if !applies {
            return Ok(None);
        }
        self.controller
            .apply_between_tick_commands()
            .map(Some)
            .map_err(NormalSessionError::BetweenTick)
    }

    fn publish_bounded_if_needed(
        &mut self,
    ) -> Result<Option<NormalCombatPresentationStep>, NormalSessionError> {
        let (tick, ui_revision) = {
            let view = self.controller.view();
            (view.tick(), view.ui_revision())
        };
        let changed = self
            .last_published
            .is_none_or(|last| last.tick != tick || last.ui_revision != ui_revision);
        if !changed && !self.controller.keyframe_requested() {
            return Ok(None);
        }
        let companion = publish_normal_presentation_with_combat_status(&mut self.controller)
            .map_err(|error| NormalSessionError::BoundedPresentation(Box::new(error)))?;
        // The bounded factory validated the paired step and status against the
        // same authoritative view and did not mutate authority; advance the
        // presentation cursor only after successful publication so failures
        // retry the changed state.
        let (published_tick, published_ui_revision) = {
            let view = self.controller.view();
            (view.tick(), view.ui_revision())
        };
        self.last_published = Some(PublishedCursor {
            tick: published_tick,
            ui_revision: published_ui_revision,
        });
        self.latest_combat_presentation = Some(companion.clone());
        Ok(Some(companion))
    }

    fn publish_if_needed(&mut self) -> Result<Option<NormalPresentationStep>, NormalHostError> {
        let (tick, ui_revision) = {
            let view = self.controller.view();
            (view.tick(), view.ui_revision())
        };
        let changed = self
            .last_published
            .is_none_or(|last| last.tick != tick || last.ui_revision != ui_revision);
        if !changed && !self.controller.keyframe_requested() {
            return Ok(None);
        }
        let step = publish_normal_presentation(&mut self.controller)?;
        // The paired factory validated the step against the authoritative view
        // and did not mutate authority; advance the presentation cursor only
        // after successful publication so failures retry the changed state.
        let (published_tick, published_ui_revision) = {
            let view = self.controller.view();
            (view.tick(), view.ui_revision())
        };
        self.last_published = Some(PublishedCursor {
            tick: published_tick,
            ui_revision: published_ui_revision,
        });
        Ok(Some(step))
    }
}
