//! Bounded Normal browser runtime facade (host-independent).
//!
//! This module is the browser app's single owner of the bounded Normal
//! Sorceress session for the explicitly declared canonical first-hand staged
//! fixture (one `fallen1` at `(140, 40)` facing west). It is a thin
//! application shell over the already reviewed host / client-api / Bevy
//! presentation contracts:
//!
//! - authoritative state is `d2s_host::NormalSession::new_staged` built from
//!   the compiled-in verified `d2s_content::normal_runtime::normal_static_content()`
//!   bundle and the real `NormalStagedFixture::canonical_first_hand` plan (no
//!   pinned opening skill and no implicit card);
//! - every window is exactly one `NormalSession::advance_window` chain; no
//!   second clock, no `FixedUpdate` simulation, no renderer-driven tick, no
//!   wall clock and no mutable-controller/`Game` escape hatch exist here;
//! - presentation frames are the immutable sealed `PublishedFrame` handles
//!   from the paired `NormalPresentationStep`, pushed together with a typed
//!   `ClassicHeroMotion` sidecar into the shared bounded FIFO queues consumed
//!   by the single `ClientFrameAdapter` / `ClassicLiveScenePlugin` drain.
//!   Frame and sidecar queues are capacity-checked before a window advances;
//!   overflow is typed backpressure and never drops, reorders or advances
//!   authority without a coherent pair;
//! - keyboard input is reduced to physical key edges (WASD, arrows, digit
//!   1/2/3 and Escape) whose semantic enum is derived only from the browser
//!   `event.code` string by [`NormalKey::from_browser_code`]. Held keys are
//!   deterministic and opposing directions cancel to the canonical `Stop`;
//!   focused/unfocused and visibility transitions clear held state and issue
//!   the canonical Stop through the accepted current UI revision when
//!   possible, deferring stale cases as bounded non-fatal diagnostics;
//! - opening-card picks read the actually accepted semantic level-up screen
//!   and the paired `OpeningFirstPick` choices matched against the
//!   authoritative known cards; no skill/index is hardcoded. A duplicate pick
//!   for the same UI revision is a typed non-fatal pending error that neither
//!   allocates a command id nor enqueues an entry. An unsupported non-opening
//!   level-up offer is never ready and never grants a card;
//! - readiness requires a healthy adapter (no latch error, no keyframe need,
//!   no outstanding recovery request), the exact accepted snapshot present in
//!   the paired presentation metadata, the live scene actively rendering that
//!   exact snapshot with no sticky error, the accepted UI revision matching
//!   the current authority revision and a modal screen match. A HUD is only
//!   ready once an authoritative selected opening skill is known; an actual
//!   matching opening hand is ready; an unsupported non-opening level-up offer
//!   never is. The browser app adds the real GPU startup latch before
//!   reporting host readiness.
//!
//! Scope: this is the bounded Normal browser prototype, not full Act I, not a
//! complete classic HUD and not replay parity. A targeted cast request is not
//! mapped or synthesized: the canonical bounded world keeps its original
//! nearest auto-cast behavior with zero ordinary mana and no scroll target
//! cast.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use bevy::prelude::Resource;
use d2s_bevy::classic::visual::{ClassicFallen1Mode, ClassicHeroMode};
use d2s_bevy::{
    AdapterShared, BoundedSealedFrameQueue, CardOfferView, ClassicHeroMotion,
    ClassicLiveActorVisual, ClassicLiveFixtureOpening, ClassicLiveMotionCursor,
    ClassicLiveMotionQueue, ClassicLiveMotionQueueError, ClassicLiveRuntimeStatus,
    ClassicLiveSceneProfile, ClientAdapterError, ClientFrameAdapter,
    GenerationId as PresentGenerationId, KeyframeRecoveryAdvice, PresentationFrameSource,
    SealedFrameSource, SealedQueueError, SessionId as PresentSessionId,
    SnapshotId as PresentSnapshotId, Tick as PresentTick, UiScreenClass, UiScreenSemanticView,
    canonical_ui_text_id,
};
use d2s_client_api::PublishedFrame;
use d2s_content::normal_runtime::{
    NormalRuntimeError as ContentBundleError, ValidatedNormalContentBundle, normal_static_content,
};
use d2s_host::{
    NormalCommandAction, NormalCommandInput, NormalHostError, NormalMoveInput,
    NormalOpeningChoiceFacts, NormalOpeningOfferFacts, NormalPresentationStep, NormalSession,
    NormalSessionError, opening_skill_title_text_id,
};
use d2s_sim::game::{
    LevelUpOffer, NormalFixtureOpening, NormalGameInit, NormalStagedFixture, PlayState,
};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::movement::{MotionStage, MovementError};
use d2s_sim::normal_world::StagedSpawnRequest;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{UiRevision, WorldFacing, WorldPosition};
use d2s_sim::{CommandId, SessionId};

use crate::protocol::browser_diagnostic_with_limit;
#[cfg(test)]
use d2s_bevy::AdapterStatus;

/// Fixed documented deterministic seed for the named canonical staged fixture.
/// The seed only selects deterministic gameplay RNG streams; no wall clock is
/// ever read.
pub const NORMAL_PROTOTYPE_SEED: u32 = 0x00D2_0001;
/// Deterministic prototype session id (fresh generation zero).
pub const NORMAL_SESSION_ID: u64 = 1;
/// Stable curated-test actor id for the single staged Fallen.
pub const NORMAL_FALLEN1_ID: u32 = 1;
/// Curated declared Fallen position in world units `(140, 40)`.
pub const NORMAL_FALLEN1_X: i32 = 140;
/// Curated declared Fallen position in world units `(140, 40)`.
pub const NORMAL_FALLEN1_Y: i32 = 40;
/// Fixed capacity of both shared presentation queues (frames and sidecars).
pub const NORMAL_QUEUE_CAPACITY: usize = 8;
/// Bounded browser input edge queue capacity.
pub const NORMAL_INPUT_QUEUE_CAPACITY: usize = 64;
/// Full-deflection keyboard raw component (Q16.16 `1.0`).
pub const FULL_DEFLECTION_RAW: i32 = 65_536;
/// Maximum characters in the validated DOM HUD text.
pub const MAX_NORMAL_HUD_TEXT_CHARS: usize = 512;

/// Semantic keyboard key handled by the browser input mapper. Only the
/// browser `KeyboardEvent.code` string maps to this enum; no key characters,
/// key codes or layout-dependent text are consulted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalKey {
    W,
    A,
    S,
    D,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Digit1,
    Digit2,
    Digit3,
    Escape,
}

impl NormalKey {
    /// Strict `event.code` mapping for the bounded key set. Any other code
    /// fails typed (`None`) instead of being guessed or defaulted.
    pub fn from_browser_code(code: &str) -> Option<Self> {
        match code {
            "KeyW" => Some(Self::W),
            "KeyA" => Some(Self::A),
            "KeyS" => Some(Self::S),
            "KeyD" => Some(Self::D),
            "ArrowUp" => Some(Self::ArrowUp),
            "ArrowDown" => Some(Self::ArrowDown),
            "ArrowLeft" => Some(Self::ArrowLeft),
            "ArrowRight" => Some(Self::ArrowRight),
            "Digit1" => Some(Self::Digit1),
            "Digit2" => Some(Self::Digit2),
            "Digit3" => Some(Self::Digit3),
            "Escape" => Some(Self::Escape),
            _ => None,
        }
    }

    fn dir_key(self) -> Option<PhysicalDirKey> {
        match self {
            Self::W => Some(PhysicalDirKey::W),
            Self::A => Some(PhysicalDirKey::A),
            Self::S => Some(PhysicalDirKey::S),
            Self::D => Some(PhysicalDirKey::D),
            Self::ArrowUp => Some(PhysicalDirKey::Up),
            Self::ArrowDown => Some(PhysicalDirKey::Down),
            Self::ArrowLeft => Some(PhysicalDirKey::Left),
            Self::ArrowRight => Some(PhysicalDirKey::Right),
            Self::Digit1 | Self::Digit2 | Self::Digit3 | Self::Escape => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PhysicalDirKey {
    W,
    A,
    S,
    D,
    Up,
    Down,
    Left,
    Right,
}

/// Pure physical-key-state to canonical Q16.16 direction mapper. Held keys are
/// tracked exactly (so releasing `W` while `ArrowUp` is still held keeps
/// moving up); opposing axes cancel to the zero vector and the canonical
/// `Stop` input. Diagonals are normalized by `NormalMoveInput::direction`,
/// never rounded to a cardinal or replaced by east.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldDirectionState {
    held: BTreeSet<PhysicalDirKey>,
}

impl HeldDirectionState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one physical key edge if it maps to a direction key. Returns
    /// `true` only when the held physical-key set changed.
    pub fn apply_key(&mut self, key: NormalKey, pressed: bool) -> bool {
        let Some(dir) = key.dir_key() else {
            return false;
        };
        if pressed {
            self.held.insert(dir)
        } else {
            self.held.remove(&dir)
        }
    }

    pub fn clear(&mut self) -> bool {
        if self.held.is_empty() {
            false
        } else {
            self.held.clear();
            true
        }
    }

    /// Exact full-deflection raw vector for the currently held physical keys.
    pub fn raw_vector(&self) -> (i32, i32) {
        let up = self.held.contains(&PhysicalDirKey::W) || self.held.contains(&PhysicalDirKey::Up);
        let down =
            self.held.contains(&PhysicalDirKey::S) || self.held.contains(&PhysicalDirKey::Down);
        let left =
            self.held.contains(&PhysicalDirKey::A) || self.held.contains(&PhysicalDirKey::Left);
        let right =
            self.held.contains(&PhysicalDirKey::D) || self.held.contains(&PhysicalDirKey::Right);
        let x = i32::from(right) * FULL_DEFLECTION_RAW - i32::from(left) * FULL_DEFLECTION_RAW;
        let y = i32::from(down) * FULL_DEFLECTION_RAW - i32::from(up) * FULL_DEFLECTION_RAW;
        (x, y)
    }

    /// Canonical movement input for the current held state: zero maps to the
    /// explicit `Stop` input; non-zero full deflection is validated and
    /// normalized through [`NormalMoveInput::direction`].
    pub fn canonical_move_input(&self) -> Result<NormalMoveInput, MovementError> {
        let (x, y) = self.raw_vector();
        if x == 0 && y == 0 {
            Ok(NormalMoveInput::stop())
        } else {
            NormalMoveInput::direction(x, y)
        }
    }
}

/// One ordered browser input edge delivered to the app Input system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalInputEvent {
    Key { key: NormalKey, pressed: bool },
    Focus { focused: bool },
    Visibility { visible: bool },
}

#[derive(Debug, Default)]
struct NormalInputQueueInner {
    events: VecDeque<NormalInputEvent>,
    overflowed: bool,
}

/// Bounded shared input-edge queue. Browser DOM listeners push into one clone
/// and the app Input system drains the same queue in strict FIFO order.
/// Overflow is explicit (never silently unbounded): the dropped edge is
/// reported as a non-fatal input diagnostic and held state is reconciled by
/// the runtime.
#[derive(Clone, Debug, Resource)]
pub struct NormalInputQueue {
    inner: Arc<Mutex<NormalInputQueueInner>>,
}

impl Default for NormalInputQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl NormalInputQueue {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(NormalInputQueueInner::default())),
        }
    }

    /// Push one edge; returns `false` when the bounded queue was already full
    /// and the edge was dropped (the overflow flag is latched).
    pub fn push(&self, event: NormalInputEvent) -> bool {
        match self.inner.lock() {
            Ok(mut inner) => {
                if inner.events.len() >= NORMAL_INPUT_QUEUE_CAPACITY {
                    inner.overflowed = true;
                    false
                } else {
                    inner.events.push_back(event);
                    true
                }
            }
            Err(_) => false,
        }
    }

    /// Drain queued edges in order and take/reset the overflow latch. A
    /// poisoned lock returns an empty batch plus the overflow latch so the
    /// runtime can latch a typed fault without panicking.
    pub fn drain(&self) -> (Vec<NormalInputEvent>, bool) {
        match self.inner.lock() {
            Ok(mut inner) => {
                let overflowed = core::mem::take(&mut inner.overflowed);
                let events = inner.events.drain(..).collect();
                (events, overflowed)
            }
            Err(_) => (Vec::new(), true),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| inner.events.len())
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Application-level typed action for unavailable-screen diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalUiAction {
    Move,
    PickOpeningCard,
    PauseResume,
}

impl NormalUiAction {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::PickOpeningCard => "pick opening card",
            Self::PauseResume => "pause/resume",
        }
    }
}

impl std::fmt::Display for NormalUiAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Typed runtime failure. Recoverable input rejections are visible non-fatal
/// diagnostics; session/renderer/queue/health errors latch a fatal halt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalRuntimeError {
    Content(ContentBundleError),
    InvalidSessionId,
    InvalidFixturePosition {
        detail: String,
    },
    SessionInit(NormalHostError),
    Session(NormalSessionError),
    Input(d2s_host::NormalInputError),
    QueueConfig {
        detail: String,
    },
    PresentationQueueFull {
        frame_len: usize,
        frame_capacity: usize,
        motion_len: usize,
        motion_capacity: usize,
    },
    QueuePoisoned {
        queue: &'static str,
    },
    MotionQueue {
        detail: String,
    },
    FrameSourceTaken,
    FrameIdentity(NormalHostError),
    MissingStagedFixture,
    UnsupportedFixtureMarker {
        reason: &'static str,
    },
    NoAcceptedUi {
        action: NormalUiAction,
    },
    InputDeferred {
        action: NormalUiAction,
        accepted_screen: UiScreenClass,
        accepted_revision: u64,
        authority_revision: u64,
        authority_state: &'static str,
    },
    CurrentScreenUnavailable {
        action: NormalUiAction,
        screen: UiScreenClass,
    },
    OpeningPickPending {
        revision: u64,
        command_id: CommandId,
    },
    HeroDead,
    UnsupportedOpeningOffer,
    ChoiceUnavailable {
        requested: usize,
        offered: usize,
    },
    OpeningFactsMissing {
        snapshot: PresentSnapshotId,
    },
    OpeningUiMismatch {
        snapshot: PresentSnapshotId,
    },
    PresentedMetaMissing {
        snapshot: PresentSnapshotId,
    },
    CommandIdExhausted,
    UiRevisionInvalid {
        raw: u64,
    },
    InvalidMovement(MovementError),
    Adapter(ClientAdapterError),
    Renderer {
        detail: String,
    },
    RendererOutOfSync {
        accepted: PresentSnapshotId,
        active: PresentSnapshotId,
    },
    InputQueueOverflow {
        capacity: usize,
    },
}

impl NormalRuntimeError {
    /// Stable machine-readable diagnostic code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Content(_) => "NORMAL_CONTENT_ERROR",
            Self::InvalidSessionId => "NORMAL_INVALID_SESSION_ID",
            Self::InvalidFixturePosition { .. } => "NORMAL_INVALID_FIXTURE_POSITION",
            Self::SessionInit(_) => "NORMAL_SESSION_INIT",
            Self::Session(_) => "NORMAL_SESSION_ERROR",
            Self::Input(_) => "NORMAL_INPUT_ERROR",
            Self::QueueConfig { .. } => "NORMAL_QUEUE_CONFIG_ERROR",
            Self::PresentationQueueFull { .. } => "QUEUE_FULL",
            Self::QueuePoisoned { .. } => "NORMAL_QUEUE_POISONED",
            Self::MotionQueue { .. } => "NORMAL_MOTION_QUEUE_ERROR",
            Self::FrameSourceTaken => "NORMAL_FRAME_SOURCE_TAKEN",
            Self::FrameIdentity(_) => "NORMAL_FRAME_IDENTITY_ERROR",
            Self::MissingStagedFixture => "NORMAL_MISSING_STAGED_FIXTURE",
            Self::UnsupportedFixtureMarker { .. } => "NORMAL_UNSUPPORTED_FIXTURE_MARKER",
            Self::NoAcceptedUi { .. } => "NORMAL_NO_ACCEPTED_UI",
            Self::InputDeferred { .. } => "NORMAL_INPUT_DEFERRED",
            Self::CurrentScreenUnavailable { .. } => "NORMAL_SCREEN_UNAVAILABLE",
            Self::OpeningPickPending { .. } => "NORMAL_OPENING_PICK_PENDING",
            Self::HeroDead => "NORMAL_HERO_DEAD",
            Self::UnsupportedOpeningOffer => "NORMAL_UNSUPPORTED_OPENING_OFFER",
            Self::ChoiceUnavailable { .. } => "NORMAL_CHOICE_UNAVAILABLE",
            Self::OpeningFactsMissing { .. } => "NORMAL_OPENING_FACTS_MISSING",
            Self::OpeningUiMismatch { .. } => "NORMAL_OPENING_UI_MISMATCH",
            Self::PresentedMetaMissing { .. } => "NORMAL_PRESENTED_META_MISSING",
            Self::CommandIdExhausted => "NORMAL_COMMAND_ID_EXHAUSTED",
            Self::UiRevisionInvalid { .. } => "NORMAL_UI_REVISION_INVALID",
            Self::InvalidMovement(_) => "NORMAL_INVALID_MOVEMENT",
            Self::Adapter(_) => "NORMAL_ADAPTER_ERROR",
            Self::Renderer { .. } => "NORMAL_RENDERER_ERROR",
            Self::RendererOutOfSync { .. } => "NORMAL_RENDERER_OUT_OF_SYNC",
            Self::InputQueueOverflow { .. } => "NORMAL_INPUT_QUEUE_OVERFLOW",
        }
    }

    /// Whether this error is a bounded non-fatal input/backpressure diagnostic
    /// (as opposed to a fatal session/health/queue error).
    #[allow(dead_code)]
    pub fn is_non_fatal_input(&self) -> bool {
        matches!(
            self,
            Self::NoAcceptedUi { .. }
                | Self::InputDeferred { .. }
                | Self::CurrentScreenUnavailable { .. }
                | Self::OpeningPickPending { .. }
                | Self::HeroDead
                | Self::UnsupportedOpeningOffer
                | Self::ChoiceUnavailable { .. }
                | Self::OpeningFactsMissing { .. }
                | Self::OpeningUiMismatch { .. }
                | Self::CommandIdExhausted
                | Self::UiRevisionInvalid { .. }
                | Self::InvalidMovement(_)
                | Self::Input(_)
                | Self::PresentationQueueFull { .. }
                | Self::InputQueueOverflow { .. }
        )
    }
}

impl std::fmt::Display for NormalRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Content(error) => write!(f, "normal runtime content failed: {error}"),
            Self::InvalidSessionId => f.write_str("prototype session id is not a valid SessionId"),
            Self::InvalidFixturePosition { detail } => {
                write!(f, "staged Fallen fixture position is invalid: {detail}")
            }
            Self::SessionInit(error) => write!(f, "normal session construction failed: {error}"),
            Self::Session(error) => write!(f, "{error}"),
            Self::Input(error) => write!(f, "{error}"),
            Self::QueueConfig { detail } => {
                write!(f, "presentation queue configuration failed: {detail}")
            }
            Self::PresentationQueueFull {
                frame_len,
                frame_capacity,
                motion_len,
                motion_capacity,
            } => write!(
                f,
                "bounded presentation queues are full: frames {frame_len}/{frame_capacity}, guards/motion {motion_len}/{motion_capacity}; authority was not advanced"
            ),
            Self::QueuePoisoned { queue } => {
                write!(
                    f,
                    "shared {queue} queue lock is poisoned; no frame or motion was guessed"
                )
            }
            Self::MotionQueue { detail } => write!(f, "typed motion queue failed: {detail}"),
            Self::FrameSourceTaken => {
                f.write_str("single presentation frame source was already taken by the app")
            }
            Self::FrameIdentity(error) => {
                write!(f, "presentation pair identity validation failed: {error}")
            }
            Self::MissingStagedFixture => f.write_str(
                "presentation step carries no staged-fixture marker; sidecar is never fabricated",
            ),
            Self::UnsupportedFixtureMarker { reason } => {
                write!(
                    f,
                    "presentation step staged-fixture marker is unsupported: {reason}"
                )
            }
            Self::NoAcceptedUi { action } => write!(
                f,
                "{action} is unavailable before the first validated presentation frame is accepted"
            ),
            Self::InputDeferred {
                action,
                accepted_screen,
                accepted_revision,
                authority_revision,
                authority_state,
            } => write!(
                f,
                "{action} deferred: accepted {accepted_screen:?} ui revision {accepted_revision} is not consistent with authoritative {authority_state} ui revision {authority_revision}; no command or transition was enqueued"
            ),
            Self::CurrentScreenUnavailable { action, screen } => {
                write!(
                    f,
                    "{action} is unavailable on the accepted {screen:?} screen"
                )
            }
            Self::OpeningPickPending {
                revision,
                command_id,
            } => write!(
                f,
                "an opening card pick (command id {}) is already pending for ui revision {revision}; no duplicate pick was enqueued",
                command_id.get()
            ),
            Self::HeroDead => {
                f.write_str("the Normal hero is dead; movement and pause are unavailable")
            }
            Self::UnsupportedOpeningOffer => f.write_str(
                "the displayed non-opening level-up offer is unsupported; no card can be granted",
            ),
            Self::ChoiceUnavailable { requested, offered } => write!(
                f,
                "requested opening card choice {requested} is unavailable; the accepted hand displays {offered} card(s)"
            ),
            Self::OpeningFactsMissing { snapshot } => write!(
                f,
                "no paired opening-offer facts exist for accepted snapshot {snapshot:?}"
            ),
            Self::OpeningUiMismatch { snapshot } => write!(
                f,
                "accepted opening UI and paired opening-offer facts disagree for snapshot {snapshot:?}"
            ),
            Self::PresentedMetaMissing { snapshot } => write!(
                f,
                "accepted snapshot {snapshot:?} has no app presentation record"
            ),
            Self::CommandIdExhausted => {
                f.write_str("deterministic presentation input command id space is exhausted")
            }
            Self::UiRevisionInvalid { raw } => {
                write!(
                    f,
                    "accepted UI revision {raw} is outside the canonical bounded range"
                )
            }
            Self::InvalidMovement(error) => {
                write!(f, "keyboard movement input is invalid: {error}")
            }
            Self::Adapter(error) => write!(f, "sealed presentation frame adapter failed: {error}"),
            Self::Renderer { detail } => {
                write!(f, "classic live scene rejected presentation: {detail}")
            }
            Self::RendererOutOfSync { accepted, active } => write!(
                f,
                "live scene active snapshot {active:?} does not match accepted snapshot {accepted:?}"
            ),
            Self::InputQueueOverflow { capacity } => write!(
                f,
                "bounded browser input queue overflowed (capacity {capacity}); held direction was reconciled to the canonical stop"
            ),
        }
    }
}

impl std::error::Error for NormalRuntimeError {}

/// One coherent authoritative window report (also used for the canonical
/// zero-second admitted-input flush before a transition).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalWindowReport {
    pub tick: u64,
    pub ui_revision: u64,
    pub planned_ticks: u32,
    pub ticks_executed: u32,
    pub had_between_tick: bool,
    pub published_snapshot: Option<PresentSnapshotId>,
}

/// Validated UI model consumed by the DOM HUD/readiness system. Every text
/// field is built only from validated host enums, accepted timestamps, or
/// bounded protocol-sanitized diagnostics (never arbitrary strings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalUiModel {
    /// Semantic readiness without the browser GPU latch (accepted frame UI +
    /// matching active live snapshot + paired metadata + healthy adapter).
    pub ready: bool,
    pub accepted_snapshot: Option<PresentSnapshotId>,
    pub accepted_tick: Option<u64>,
    pub accepted_ui_revision: Option<u64>,
    pub screen_class: Option<UiScreenClass>,
    /// Bounded validated HUD/status text (safe for `textContent`).
    pub hud_text: String,
    pub error_code: Option<&'static str>,
    pub note_code: Option<&'static str>,
}

/// Bounded shared sealed-frame queue handle.
#[derive(Clone)]
struct SharedSealedFrameSource {
    queue: Arc<Mutex<BoundedSealedFrameQueue>>,
    poisoned: Arc<AtomicBool>,
    keyframe_request_pending: Arc<AtomicBool>,
}

impl SealedFrameSource for SharedSealedFrameSource {
    fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>> {
        match self.queue.lock() {
            Ok(mut queue) => queue.pop(),
            Err(_) => {
                self.poisoned.store(true, Ordering::SeqCst);
                None
            }
        }
    }

    fn request_keyframe(&mut self) -> KeyframeRecoveryAdvice {
        self.keyframe_request_pending.store(true, Ordering::SeqCst);
        KeyframeRecoveryAdvice::Scheduled
    }
}

/// Bounded shared motion-sidecar cursor paired one-to-one with the frame queue.
#[derive(Clone)]
struct SharedMotionCursor {
    queue: Arc<Mutex<ClassicLiveMotionQueue>>,
    poisoned: Arc<AtomicBool>,
}

impl ClassicLiveMotionCursor for SharedMotionCursor {
    fn next_motion(&mut self) -> Option<ClassicHeroMotion> {
        match self.queue.lock() {
            Ok(mut queue) => queue.next_motion(),
            Err(_) => {
                self.poisoned.store(true, Ordering::SeqCst);
                None
            }
        }
    }

    fn try_push_motion(
        &mut self,
        motion: ClassicHeroMotion,
    ) -> Result<(), ClassicLiveMotionQueueError> {
        match self.queue.lock() {
            Ok(mut queue) => queue.push_back(motion),
            Err(_) => {
                self.poisoned.store(true, Ordering::SeqCst);
                Err(ClassicLiveMotionQueueError::UnsupportedCursor)
            }
        }
    }
}

#[derive(Clone, Debug)]
struct PresentedMeta {
    tick_raw: u64,
    opening: NormalOpeningOfferFacts,
}

#[derive(Clone, Debug)]
struct AcceptedUi {
    snapshot: PresentSnapshotId,
    revision: u64,
    semantic: UiScreenSemanticView,
}

/// Accepted rendered UI view classified against the current authoritative
/// state. Only consistent, current views permit gameplay input/transitions.
#[derive(Clone, Debug)]
enum InputBoundary {
    Hud {
        accepted: AcceptedUi,
    },
    Pause,
    OpeningFirstPick {
        accepted: AcceptedUi,
        choices: NormalOpeningChoiceFacts,
    },
    UnsupportedOpeningOffer,
    Dead,
}

impl InputBoundary {
    fn screen(&self) -> UiScreenClass {
        match self {
            Self::Hud { .. } => UiScreenClass::Hud,
            Self::Pause => UiScreenClass::Pause,
            Self::OpeningFirstPick { .. } | Self::UnsupportedOpeningOffer => UiScreenClass::LevelUp,
            Self::Dead => UiScreenClass::Death,
        }
    }
}

#[derive(Clone, Debug)]
struct InputState {
    held: HeldDirectionState,
    last_dispatched_vector: (i32, i32),
    held_dirty: bool,
    focus_observed: Option<bool>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            held: HeldDirectionState::new(),
            last_dispatched_vector: (0, 0),
            held_dirty: false,
            focus_observed: None,
        }
    }
}

/// Authoritative modal summary extracted from one read-only `GameView` borrow
/// (owned values so UI/readiness logic can mutate presentation-only state).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AuthorityModal {
    Playing,
    Paused,
    OpeningFirstPick { cards: Vec<(OpeningSkill, u8)> },
    UnsupportedOpeningOffer,
}

#[derive(Clone, Debug)]
pub(crate) struct AuthoritySnapshot {
    tick_raw: u64,
    ui_revision_raw: u64,
    state_name: &'static str,
    modal: AuthorityModal,
    selected_skill_known: bool,
}

impl AuthoritySnapshot {
    fn capture(session: &NormalSession) -> Self {
        let view = session.view();
        let modal = match view.state() {
            PlayState::Playing => AuthorityModal::Playing,
            PlayState::Paused => AuthorityModal::Paused,
            PlayState::LevelUp(level) => match level.offer {
                LevelUpOffer::OpeningFirstPick => AuthorityModal::OpeningFirstPick {
                    cards: level
                        .cards
                        .iter()
                        .map(|card| (card.skill, card.level))
                        .collect(),
                },
                LevelUpOffer::UnsupportedNonOpeningLevelUp => {
                    AuthorityModal::UnsupportedOpeningOffer
                }
            },
        };
        Self {
            tick_raw: view.tick().get(),
            ui_revision_raw: view.ui_revision().get(),
            state_name: view.state().name(),
            modal,
            selected_skill_known: view.hero().action.is_some(),
        }
    }

    fn matches_semantic(&self, semantic: &UiScreenSemanticView) -> bool {
        match semantic {
            UiScreenSemanticView::Hud(_) => {
                matches!(self.modal, AuthorityModal::Playing) && self.selected_skill_known
            }
            UiScreenSemanticView::Pause => matches!(self.modal, AuthorityModal::Paused),
            UiScreenSemanticView::LevelUp { .. } => matches!(
                self.modal,
                AuthorityModal::OpeningFirstPick { .. } | AuthorityModal::UnsupportedOpeningOffer
            ),
            UiScreenSemanticView::Death => matches!(self.modal, AuthorityModal::Playing),
            UiScreenSemanticView::MainMenu | UiScreenSemanticView::None => false,
        }
    }

    fn selected_skill_name(&self, session: &NormalSession) -> Option<&'static str> {
        session
            .view()
            .hero()
            .action
            .as_ref()
            .map(|action| action.skill.name())
    }
}

/// Bounded Normal session + single presentation consumer/producer facade.
#[derive(Resource)]
pub struct NormalRuntime {
    session: NormalSession,
    adapter: Option<ClientFrameAdapter>,
    adapter_shared: AdapterShared,
    frame_queue: Arc<Mutex<BoundedSealedFrameQueue>>,
    motion_queue: Arc<Mutex<ClassicLiveMotionQueue>>,
    queue_poisoned: Arc<AtomicBool>,
    keyframe_request_pending: Arc<AtomicBool>,
    presented: BTreeMap<PresentSnapshotId, PresentedMeta>,
    input: InputState,
    visible: bool,
    resume_after_hidden: bool,
    next_command_id_raw: u64,
    fault: Option<NormalRuntimeError>,
    visible_error: Option<NormalRuntimeError>,
    last_window: Option<NormalWindowReport>,
    last_flush_window: Option<NormalWindowReport>,
    #[cfg(test)]
    last_ui_model: Option<NormalUiModel>,
    keyframe_hints_serviced: u64,
    frames_queued_total: u64,
    window_calls: u64,
}

impl std::fmt::Debug for NormalRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NormalRuntime")
            .field("tick", &self.session.view().tick().get())
            .field("fault", &self.fault)
            .field("queued_presentations", &self.presented.len())
            .finish_non_exhaustive()
    }
}

/// Curated one-Fallen canonical first-hand staged fixture used by the browser
/// runtime. `(140, 40)` west-facing is the explicit bounded fixture, not a
/// source world-start coordinate claim.
pub fn normal_staged_fixture() -> Result<NormalStagedFixture, NormalRuntimeError> {
    let position =
        WorldPosition::from_units(NORMAL_FALLEN1_X, NORMAL_FALLEN1_Y).map_err(|error| {
            NormalRuntimeError::InvalidFixturePosition {
                detail: error.to_string(),
            }
        })?;
    let spawn = StagedSpawnRequest::new(
        MonsterId::new(NORMAL_FALLEN1_ID),
        MonsterKind::Fallen1,
        position,
        WorldFacing::WEST,
    );
    Ok(NormalStagedFixture::canonical_first_hand(vec![spawn]))
}

/// Numeric semantic appearance mapping from the host IDs to the bounded live
/// scene actor roles (strict profile: only the hero and `fallen1`).
pub const fn normal_scene_profile() -> ClassicLiveSceneProfile {
    ClassicLiveSceneProfile {
        hero: ClassicLiveActorVisual {
            visual: d2s_host::HERO_VISUAL_ID.get(),
            variant: d2s_host::HERO_VARIANT,
        },
        fallen1: ClassicLiveActorVisual {
            visual: d2s_host::FALLEN1_ACTOR_VISUAL_ID.get(),
            variant: d2s_host::NORMAL_ACTOR_VARIANT,
        },
    }
}

impl NormalRuntime {
    /// Build the fresh bounded Normal staged session from the compiled-in
    /// verified content bundle. All validation runs before any Bevy app/window
    /// exists; no filesystem or network content is read.
    pub fn new() -> Result<Self, NormalRuntimeError> {
        let content = normal_static_content().map_err(NormalRuntimeError::Content)?;
        let fixture = normal_staged_fixture()?;
        Self::from_content_and_fixture(NORMAL_PROTOTYPE_SEED, &content, fixture)
    }

    /// Test-only constructor with an explicit fixture for renderer-path
    /// proof (the production browser route always uses the canonical fixture).
    #[cfg(test)]
    pub fn new_with_fixture_for_test(
        fixture: NormalStagedFixture,
    ) -> Result<Self, NormalRuntimeError> {
        let content = normal_static_content().map_err(NormalRuntimeError::Content)?;
        Self::from_content_and_fixture(NORMAL_PROTOTYPE_SEED, &content, fixture)
    }

    fn from_content_and_fixture(
        seed: u32,
        content: &ValidatedNormalContentBundle,
        fixture: NormalStagedFixture,
    ) -> Result<Self, NormalRuntimeError> {
        let session_id =
            SessionId::new(NORMAL_SESSION_ID).map_err(|_| NormalRuntimeError::InvalidSessionId)?;
        let session = NormalSession::new_staged(
            NormalGameInit::fresh_start(seed, session_id),
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
            fixture,
        )
        .map_err(NormalRuntimeError::SessionInit)?;
        let frame_queue = BoundedSealedFrameQueue::new(NORMAL_QUEUE_CAPACITY).map_err(|error| {
            NormalRuntimeError::QueueConfig {
                detail: error.to_string(),
            }
        })?;
        let motion_queue =
            ClassicLiveMotionQueue::with_capacity(NORMAL_QUEUE_CAPACITY).map_err(|error| {
                NormalRuntimeError::QueueConfig {
                    detail: error.to_string(),
                }
            })?;
        let frame_queue = Arc::new(Mutex::new(frame_queue));
        let motion_queue = Arc::new(Mutex::new(motion_queue));
        let queue_poisoned = Arc::new(AtomicBool::new(false));
        let keyframe_request_pending = Arc::new(AtomicBool::new(false));
        let shared_source = SharedSealedFrameSource {
            queue: frame_queue.clone(),
            poisoned: queue_poisoned.clone(),
            keyframe_request_pending: keyframe_request_pending.clone(),
        };
        let adapter = ClientFrameAdapter::new(shared_source);
        let adapter_shared = adapter.shared();
        Ok(Self {
            session,
            adapter: Some(adapter),
            adapter_shared,
            frame_queue,
            motion_queue,
            queue_poisoned,
            keyframe_request_pending,
            presented: BTreeMap::new(),
            input: InputState::default(),
            visible: true,
            resume_after_hidden: false,
            next_command_id_raw: 1,
            fault: None,
            visible_error: None,
            last_window: None,
            last_flush_window: None,
            #[cfg(test)]
            last_ui_model: None,
            keyframe_hints_serviced: 0,
            frames_queued_total: 0,
            window_calls: 0,
        })
    }

    /// Take the single `PresentationFrameSource` wrapping the validated
    /// `ClientFrameAdapter` over the shared sealed-frame queue. Calling this
    /// more than once is a typed error; there is never a second frame consumer.
    pub fn take_presentation_frame_source(
        &mut self,
    ) -> Result<PresentationFrameSource, NormalRuntimeError> {
        let adapter = self
            .adapter
            .take()
            .ok_or(NormalRuntimeError::FrameSourceTaken)?;
        Ok(PresentationFrameSource::new(adapter))
    }

    /// Construct the single motion-sidecar source over the shared bounded
    /// motion queue draining the exact same FIFO state the producer pushes.
    pub fn motion_source(&self) -> d2s_bevy::ClassicLiveMotionSource {
        d2s_bevy::ClassicLiveMotionSource::new(SharedMotionCursor {
            queue: self.motion_queue.clone(),
            poisoned: self.queue_poisoned.clone(),
        })
    }

    /// Whether new key presses may be interpreted from focus/visibility. An
    /// observed unfocused or hidden state ignores presses; releases and the
    /// loss-of-focus/visibility Stop remain active.
    pub fn accepts_new_key_presses(&self) -> bool {
        self.input.focus_observed != Some(false) && self.visible
    }

    /// Current fatal halt, if any. A fatal runtime never advances authority
    /// again and never claims readiness.
    pub fn fatal_error(&self) -> Option<&NormalRuntimeError> {
        self.fault.as_ref()
    }

    /// Last non-fatal visible input/backpressure diagnostic, if any.
    #[cfg(test)]
    pub fn visible_error(&self) -> Option<&NormalRuntimeError> {
        self.visible_error.as_ref()
    }

    #[cfg(test)]
    pub fn last_window_report(&self) -> Option<&NormalWindowReport> {
        self.last_window.as_ref()
    }

    #[cfg(test)]
    pub fn last_ui_model(&self) -> Option<&NormalUiModel> {
        self.last_ui_model.as_ref()
    }

    #[cfg(test)]
    pub fn adapter_status(&self) -> AdapterStatus {
        self.adapter_shared.snapshot()
    }

    #[cfg(test)]
    pub fn session_tick(&self) -> u64 {
        self.session.view().tick().get()
    }

    #[cfg(test)]
    pub fn session_play_state_name(&self) -> &'static str {
        self.session.view().state().name()
    }

    #[cfg(test)]
    pub fn pending_input_count(&self) -> usize {
        self.session.pending_input_count()
    }

    #[cfg(test)]
    pub fn pending_inputs_for_test(&self) -> Vec<NormalCommandInput> {
        self.session.pending_inputs().cloned().collect()
    }

    #[cfg(test)]
    pub fn next_command_id_raw(&self) -> u64 {
        self.next_command_id_raw
    }

    #[cfg(test)]
    pub fn window_calls(&self) -> u64 {
        self.window_calls
    }

    #[cfg(test)]
    pub fn clock_carry_seconds(&self) -> f64 {
        self.session.clock().carry_seconds()
    }

    #[cfg(test)]
    pub fn hero_position_raw(&self) -> (i32, i32) {
        let position = self
            .session
            .view()
            .normal()
            .expect("session is verified Normal")
            .movement
            .position();
        (position.x.raw(), position.y.raw())
    }

    #[cfg(test)]
    pub fn hero_motion_stage(&self) -> MotionStage {
        self.session
            .view()
            .normal()
            .expect("session is verified Normal")
            .movement
            .stage()
    }

    #[cfg(test)]
    pub fn selected_opening_skill(&self) -> Option<OpeningSkill> {
        self.session
            .view()
            .hero()
            .action
            .as_ref()
            .map(|action| action.skill)
    }

    #[cfg(test)]
    pub fn accepted_opening_offer_for_test(&self) -> Option<NormalOpeningOfferFacts> {
        let accepted = self.adapter_shared.snapshot().accepted_snapshot?;
        self.presented
            .get(&accepted)
            .map(|meta| meta.opening.clone())
    }

    #[cfg(test)]
    pub fn frames_queued_total(&self) -> u64 {
        self.frames_queued_total
    }

    #[cfg(test)]
    pub fn pick_index_for_test(&mut self, index: usize) -> Result<(), NormalRuntimeError> {
        self.handle_pick(index)
    }

    fn mark_queue_poisoned(&self, queue: &'static str) -> NormalRuntimeError {
        self.queue_poisoned.store(true, Ordering::SeqCst);
        NormalRuntimeError::QueuePoisoned { queue }
    }

    fn set_fault(&mut self, error: NormalRuntimeError) {
        if self.fault.is_none() {
            self.fault = Some(error);
        }
    }

    fn input_error(&mut self, error: NormalRuntimeError) -> NormalRuntimeError {
        if self.fault.is_none() {
            self.visible_error = Some(error.clone());
        }
        error
    }

    fn service_keyframe_hint(&mut self) {
        if !self.keyframe_request_pending.swap(false, Ordering::SeqCst) {
            return;
        }
        if self.fault.is_some() {
            return;
        }
        // Presentation-only recovery hint: no authoritative state, tick, RNG,
        // ledger or UI revision changes here.
        self.session.request_keyframe();
        self.keyframe_hints_serviced = self.keyframe_hints_serviced.saturating_add(1);
    }

    fn queue_usage(&self) -> Result<(usize, usize, usize, usize), NormalRuntimeError> {
        let (motion_len, motion_capacity) = {
            let motion = self
                .motion_queue
                .lock()
                .map_err(|_| self.mark_queue_poisoned("motion"))?;
            (motion.len(), motion.capacity())
        };
        let (frame_len, frame_capacity) = {
            let frame = self
                .frame_queue
                .lock()
                .map_err(|_| self.mark_queue_poisoned("sealed frame"))?;
            (frame.len(), frame.capacity())
        };
        Ok((frame_len, frame_capacity, motion_len, motion_capacity))
    }

    fn ensure_queues_healthy(
        &mut self,
    ) -> Result<(usize, usize, usize, usize), NormalRuntimeError> {
        if self.queue_poisoned.load(Ordering::SeqCst) {
            let error = NormalRuntimeError::QueuePoisoned {
                queue: "presentation",
            };
            self.set_fault(error.clone());
            return Err(error);
        }
        match self.queue_usage() {
            Ok(usage) => Ok(usage),
            Err(error) => {
                self.set_fault(error.clone());
                Err(error)
            }
        }
    }

    fn try_push_pair(
        &mut self,
        step: &NormalPresentationStep,
        motion: ClassicHeroMotion,
    ) -> Result<(), NormalRuntimeError> {
        let (motion_len, motion_capacity) = {
            let motion = self
                .motion_queue
                .lock()
                .map_err(|_| self.mark_queue_poisoned("motion"))?;
            (motion.len(), motion.capacity())
        };
        let (frame_len, frame_capacity) = {
            let frame = self
                .frame_queue
                .lock()
                .map_err(|_| self.mark_queue_poisoned("sealed frame"))?;
            (frame.len(), frame.capacity())
        };
        if frame_len >= frame_capacity || motion_len >= motion_capacity {
            return Err(NormalRuntimeError::PresentationQueueFull {
                frame_len,
                frame_capacity,
                motion_len,
                motion_capacity,
            });
        }
        {
            let mut motion_guard = self
                .motion_queue
                .lock()
                .map_err(|_| self.mark_queue_poisoned("motion"))?;
            if let Err(error) = motion_guard.push_back(motion) {
                return Err(NormalRuntimeError::MotionQueue {
                    detail: error.to_string(),
                });
            }
        }
        {
            let mut frame_guard = self
                .frame_queue
                .lock()
                .map_err(|_| self.mark_queue_poisoned("sealed frame"))?;
            if let Err(error) = frame_guard.push(step.frame().clone()) {
                return Err(match error {
                    SealedQueueError::Full { capacity } => {
                        NormalRuntimeError::PresentationQueueFull {
                            frame_len: frame_guard.len(),
                            frame_capacity: capacity,
                            motion_len: motion_len + 1,
                            motion_capacity,
                        }
                    }
                    SealedQueueError::InvalidCapacity { .. } => NormalRuntimeError::QueueConfig {
                        detail: error.to_string(),
                    },
                });
            }
        }
        Ok(())
    }

    fn base_snapshot_from_step(step: &NormalPresentationStep) -> PresentSnapshotId {
        let header = step.frame().header();
        PresentSnapshotId {
            session: PresentSessionId(header.snapshot.session.0),
            generation: PresentGenerationId(header.snapshot.generation.0),
            seq: header.snapshot.seq,
        }
    }

    fn motion_sidecar_from_step(
        step: &NormalPresentationStep,
    ) -> Result<ClassicHeroMotion, NormalRuntimeError> {
        let header = step.frame().header();
        step.validate_expected_identity(header.snapshot, header.tick)
            .map_err(NormalRuntimeError::FrameIdentity)?;
        let fixture = step
            .fixture()
            .ok_or(NormalRuntimeError::MissingStagedFixture)?;
        if !fixture.staged_fixture() {
            return Err(NormalRuntimeError::UnsupportedFixtureMarker {
                reason: "projection staged_fixture flag is false",
            });
        }
        let opening = match fixture.opening() {
            NormalFixtureOpening::CanonicalFirstHand => {
                ClassicLiveFixtureOpening::CanonicalFirstHand
            }
            NormalFixtureOpening::PinnedOpeningSkill(_) => {
                ClassicLiveFixtureOpening::PinnedOpeningSkill
            }
        };
        // Hero motion comes from the paired authoritative `MotionStage`; the
        // bounded Fallen1 sidecar stays idle NU while exact protocol v4
        // `TimedAttack` metadata on the sealed frame selects real A1/A2 frames
        // in the live scene (never overridden by the sidecar).
        let hero_mode = hero_mode_for_stage(step.hero_motion().stage());
        let snapshot = Self::base_snapshot_from_step(step);
        let tick = PresentTick(header.tick.0);
        let motion = ClassicHeroMotion::staged_fixture(
            opening,
            snapshot,
            tick,
            hero_mode,
            ClassicFallen1Mode::Nu,
        );
        motion.validate_for_frame(snapshot, tick).map_err(|error| {
            NormalRuntimeError::Renderer {
                detail: error.to_string(),
            }
        })?;
        Ok(motion)
    }

    fn publish_step(
        &mut self,
        step: &NormalPresentationStep,
    ) -> Result<PresentSnapshotId, NormalRuntimeError> {
        let motion = Self::motion_sidecar_from_step(step)?;
        let snapshot = Self::base_snapshot_from_step(step);
        self.try_push_pair(step, motion)?;
        self.presented.insert(
            snapshot,
            PresentedMeta {
                tick_raw: step.tick().0,
                opening: step.opening_offer().clone(),
            },
        );
        self.prune_presented();
        self.frames_queued_total = self.frames_queued_total.saturating_add(1);
        Ok(snapshot)
    }

    fn prune_presented(&mut self) {
        let adapter = self.adapter_shared.snapshot();
        if let Some(accepted) = adapter.accepted_snapshot {
            self.presented.retain(|snapshot, _| {
                snapshot.session == accepted.session
                    && snapshot.generation == accepted.generation
                    && snapshot.seq >= accepted.seq
            });
        }
    }

    /// Service one latch-scoped keyframe request hint (if any) and inspect
    /// renderer/adapter status. Never advances authority.
    pub fn observe_renderer(&mut self, live: &ClassicLiveRuntimeStatus) {
        let adapter = self.adapter_shared.snapshot();
        if let Some(error) = adapter.latch_error {
            self.set_fault(NormalRuntimeError::Adapter(error));
            return;
        }
        if let Some(error) = live.error() {
            let detail = error.to_string();
            self.set_fault(NormalRuntimeError::Renderer { detail });
            return;
        }
        if let (Some(info), Some(accepted)) = (live.active(), adapter.accepted_snapshot)
            && info.snapshot != accepted
        {
            self.set_fault(NormalRuntimeError::RendererOutOfSync {
                accepted,
                active: info.snapshot,
            });
        }
    }

    fn accepted_ui(&self) -> Option<AcceptedUi> {
        let status = self.adapter_shared.snapshot();
        let snapshot = status.accepted_snapshot?;
        let ui = status.last_ui?;
        let semantic = ui.semantic?;
        Some(AcceptedUi {
            snapshot,
            revision: ui.revision,
            semantic,
        })
    }

    fn classify_input_boundary(
        &mut self,
        action: NormalUiAction,
    ) -> Result<InputBoundary, NormalRuntimeError> {
        let accepted = match self.accepted_ui() {
            Some(accepted) => accepted,
            None => {
                return Err(self.input_error(NormalRuntimeError::NoAcceptedUi { action }));
            }
        };
        let accepted_screen = accepted.semantic.class();
        let accepted_revision = accepted.revision;
        let authority = AuthoritySnapshot::capture(&self.session);
        let deferred = |this: &mut NormalRuntime| {
            let error = NormalRuntimeError::InputDeferred {
                action,
                accepted_screen,
                accepted_revision,
                authority_revision: authority.ui_revision_raw,
                authority_state: authority.state_name,
            };
            this.input_error(error)
        };
        if accepted.revision != authority.ui_revision_raw {
            return Err(deferred(self));
        }
        match &accepted.semantic {
            UiScreenSemanticView::Hud(hud) => {
                if !matches!(authority.modal, AuthorityModal::Playing) {
                    return Err(deferred(self));
                }
                if hud.life == 0 {
                    return match action {
                        NormalUiAction::Move | NormalUiAction::PauseResume => {
                            Err(self.input_error(NormalRuntimeError::HeroDead))
                        }
                        NormalUiAction::PickOpeningCard => Err(self.input_error(
                            NormalRuntimeError::CurrentScreenUnavailable {
                                action,
                                screen: UiScreenClass::Hud,
                            },
                        )),
                    };
                }
                Ok(InputBoundary::Hud { accepted })
            }
            UiScreenSemanticView::Pause => {
                if !matches!(authority.modal, AuthorityModal::Paused) {
                    return Err(deferred(self));
                }
                Ok(InputBoundary::Pause)
            }
            UiScreenSemanticView::LevelUp { offers } => {
                let (offer, cards) = match &authority.modal {
                    AuthorityModal::OpeningFirstPick { cards } => {
                        (LevelUpOffer::OpeningFirstPick, cards.clone())
                    }
                    AuthorityModal::UnsupportedOpeningOffer => {
                        (LevelUpOffer::UnsupportedNonOpeningLevelUp, Vec::new())
                    }
                    _ => return Err(deferred(self)),
                };
                let Some(meta) = self.presented.get(&accepted.snapshot).cloned() else {
                    return Err(self.input_error(NormalRuntimeError::OpeningFactsMissing {
                        snapshot: accepted.snapshot,
                    }));
                };
                match (&meta.opening, offer) {
                    (
                        NormalOpeningOfferFacts::OpeningFirstPick(choices),
                        LevelUpOffer::OpeningFirstPick,
                    ) => {
                        if !opening_choices_match_offers(choices, offers)
                            || !opening_choices_match_level(choices, &cards)
                        {
                            return Err(self.input_error(NormalRuntimeError::OpeningUiMismatch {
                                snapshot: accepted.snapshot,
                            }));
                        }
                        Ok(InputBoundary::OpeningFirstPick {
                            accepted,
                            choices: choices.clone(),
                        })
                    }
                    (
                        NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp,
                        LevelUpOffer::UnsupportedNonOpeningLevelUp,
                    ) => {
                        if !offers.is_empty() {
                            return Err(self.input_error(NormalRuntimeError::OpeningUiMismatch {
                                snapshot: accepted.snapshot,
                            }));
                        }
                        Ok(InputBoundary::UnsupportedOpeningOffer)
                    }
                    (NormalOpeningOfferFacts::NotDisplayed, _) => {
                        Err(self.input_error(NormalRuntimeError::OpeningFactsMissing {
                            snapshot: accepted.snapshot,
                        }))
                    }
                    _ => Err(self.input_error(NormalRuntimeError::OpeningUiMismatch {
                        snapshot: accepted.snapshot,
                    })),
                }
            }
            UiScreenSemanticView::Death => {
                if !matches!(authority.modal, AuthorityModal::Playing) {
                    return Err(deferred(self));
                }
                Ok(InputBoundary::Dead)
            }
            UiScreenSemanticView::MainMenu | UiScreenSemanticView::None => Err(self.input_error(
                NormalRuntimeError::CurrentScreenUnavailable {
                    action,
                    screen: accepted_screen,
                },
            )),
        }
    }

    fn execute_window(
        &mut self,
        frame_seconds: f64,
    ) -> Result<NormalWindowReport, NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let (frame_len, frame_capacity, motion_len, motion_capacity) =
            self.ensure_queues_healthy()?;
        self.service_keyframe_hint();
        if frame_len >= frame_capacity || motion_len >= motion_capacity {
            let error = NormalRuntimeError::PresentationQueueFull {
                frame_len,
                frame_capacity,
                motion_len,
                motion_capacity,
            };
            self.visible_error = Some(error.clone());
            return Err(error);
        }
        self.window_calls = self.window_calls.saturating_add(1);
        let advance = match self.session.advance_window(frame_seconds) {
            Ok(advance) => advance,
            Err(error) => {
                let error = NormalRuntimeError::Session(error);
                self.set_fault(error.clone());
                return Err(error);
            }
        };
        let tick = advance.frame.tick.get();
        let planned_ticks = advance.frame.planned_ticks;
        let ticks_executed = advance.frame.ticks_executed;
        let had_between_tick = advance.between_tick.is_some();
        let mut published_snapshot = None;
        if let Some(step) = advance.presentation.as_ref() {
            match self.publish_step(step) {
                Ok(snapshot) => published_snapshot = Some(snapshot),
                Err(error) => {
                    self.set_fault(error.clone());
                    return Err(error);
                }
            }
        }
        if matches!(
            self.visible_error,
            Some(NormalRuntimeError::PresentationQueueFull { .. })
        ) {
            self.visible_error = None;
        }
        let report = NormalWindowReport {
            tick,
            ui_revision: self.session.view().ui_revision().get(),
            planned_ticks,
            ticks_executed,
            had_between_tick,
            published_snapshot,
        };
        self.last_window = Some(report.clone());
        Ok(report)
    }

    fn flush_pending_for_transition(&mut self) -> Result<(), NormalRuntimeError> {
        if self.session.pending_input_count() == 0 {
            return Ok(());
        }
        let report = self.execute_window(0.0)?;
        self.last_flush_window = Some(report);
        Ok(())
    }

    /// Advance one application frame using the supplied elapsed seconds (from
    /// Bevy `Time<Virtual>` in the app). `None` means the frame was skipped
    /// because the document is hidden; no authority advanced and no window was
    /// logged. After returning from hidden, the first visible frame feeds
    /// exactly one `0.0` resume/hint window, then normal frames resume feeding
    /// the actual per-frame seconds.
    pub fn advance_frame(
        &mut self,
        frame_seconds: f64,
        live: &ClassicLiveRuntimeStatus,
    ) -> Result<Option<NormalWindowReport>, NormalRuntimeError> {
        self.observe_renderer(live);
        self.prune_presented();
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if !self.visible {
            return Ok(None);
        }
        let _ = self.reconcile_held_if_ready();
        let seconds = if self.resume_after_hidden {
            self.resume_after_hidden = false;
            0.0
        } else {
            frame_seconds
        };
        let report = self.execute_window(seconds)?;
        Ok(Some(report))
    }

    /// Apply one semantic key edge (`pressed` true for press, false for
    /// release). Only edge/state changes generate a command; held keys are
    /// never re-enqueued per frame. New presses are ignored while unfocused or
    /// hidden; releases and loss-of-focus Stop remain active.
    pub fn handle_key_event(
        &mut self,
        key: NormalKey,
        pressed: bool,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if pressed && !self.accepts_new_key_presses() {
            return Ok(());
        }
        if key.dir_key().is_some() {
            return self.handle_direction_key(key, pressed);
        }
        match key {
            NormalKey::Digit1 => {
                if pressed {
                    self.handle_pick(0)
                } else {
                    Ok(())
                }
            }
            NormalKey::Digit2 => {
                if pressed {
                    self.handle_pick(1)
                } else {
                    Ok(())
                }
            }
            NormalKey::Digit3 => {
                if pressed {
                    self.handle_pick(2)
                } else {
                    Ok(())
                }
            }
            NormalKey::Escape => {
                if pressed {
                    self.handle_escape()
                } else {
                    Ok(())
                }
            }
            NormalKey::W
            | NormalKey::A
            | NormalKey::S
            | NormalKey::D
            | NormalKey::ArrowUp
            | NormalKey::ArrowDown
            | NormalKey::ArrowLeft
            | NormalKey::ArrowRight => unreachable!("direction keys handled above"),
        }
    }

    fn handle_direction_key(
        &mut self,
        key: NormalKey,
        pressed: bool,
    ) -> Result<(), NormalRuntimeError> {
        if !self.input.held.apply_key(key, pressed) {
            return Ok(());
        }
        let new_vector = self.input.held.raw_vector();
        if new_vector == self.input.last_dispatched_vector {
            self.input.held_dirty = false;
            return Ok(());
        }
        let boundary = match self.classify_input_boundary(NormalUiAction::Move) {
            Ok(boundary) => boundary,
            Err(error) => {
                // Preserve the physical change for reconciliation once the
                // accepted HUD catches up / permits movement.
                self.input.held_dirty = true;
                return Err(error);
            }
        };
        let accepted = match boundary {
            InputBoundary::Hud { accepted } => accepted,
            other => {
                self.input.held_dirty = true;
                return Err(
                    self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                        action: NormalUiAction::Move,
                        screen: other.screen(),
                    }),
                );
            }
        };
        let move_input = match self.input.held.canonical_move_input() {
            Ok(input) => input,
            Err(error) => {
                self.input.held_dirty = true;
                return Err(self.input_error(NormalRuntimeError::InvalidMovement(error)));
            }
        };
        self.dispatch_move(&accepted, move_input, new_vector)
    }

    fn dispatch_move(
        &mut self,
        accepted: &AcceptedUi,
        move_input: NormalMoveInput,
        new_vector: (i32, i32),
    ) -> Result<(), NormalRuntimeError> {
        match self.dispatch_action(accepted, NormalCommandAction::Move(move_input)) {
            Ok(()) => {
                self.input.last_dispatched_vector = new_vector;
                self.input.held_dirty = false;
                Ok(())
            }
            Err(error) => {
                self.input.held_dirty = new_vector != self.input.last_dispatched_vector;
                Err(error)
            }
        }
    }

    fn dispatch_action(
        &mut self,
        accepted: &AcceptedUi,
        action: NormalCommandAction,
    ) -> Result<(), NormalRuntimeError> {
        let revision = UiRevision::new(accepted.revision).map_err(|_| {
            self.input_error(NormalRuntimeError::UiRevisionInvalid {
                raw: accepted.revision,
            })
        })?;
        let command_id = self.allocate_command_id()?;
        let input = NormalCommandInput::with_ui_revision(command_id, revision, action);
        match self.session.enqueue_input(input) {
            Ok(()) => {
                self.visible_error = None;
                Ok(())
            }
            Err(error) => Err(self.input_error(NormalRuntimeError::Input(error))),
        }
    }

    fn allocate_command_id(&mut self) -> Result<CommandId, NormalRuntimeError> {
        let raw = self.next_command_id_raw;
        if raw > d2s_sim::MAX_SAFE_INTEGER {
            let error = NormalRuntimeError::CommandIdExhausted;
            return Err(self.input_error(error));
        }
        self.next_command_id_raw = raw.saturating_add(1);
        CommandId::new(raw).map_err(|_| NormalRuntimeError::CommandIdExhausted)
    }

    fn reconcile_held_if_ready(&mut self) -> Result<(), NormalRuntimeError> {
        if !self.input.held_dirty {
            return Ok(());
        }
        if self.fault.is_some() {
            return Ok(());
        }
        let new_vector = self.input.held.raw_vector();
        if new_vector == self.input.last_dispatched_vector {
            self.input.held_dirty = false;
            return Ok(());
        }
        let authority = AuthoritySnapshot::capture(&self.session);
        if !matches!(authority.modal, AuthorityModal::Playing) {
            return Ok(());
        }
        let authority_revision = authority.ui_revision_raw;
        let authority_state = authority.state_name;
        let Some(accepted) = self.accepted_ui() else {
            return Ok(());
        };
        let accepted_screen = accepted.semantic.class();
        if accepted.revision != authority_revision {
            let _ = self.input_error(NormalRuntimeError::InputDeferred {
                action: NormalUiAction::Move,
                accepted_screen,
                accepted_revision: accepted.revision,
                authority_revision,
                authority_state,
            });
            return Ok(());
        }
        let UiScreenSemanticView::Hud(hud) = &accepted.semantic else {
            let _ = self.input_error(NormalRuntimeError::InputDeferred {
                action: NormalUiAction::Move,
                accepted_screen,
                accepted_revision: accepted.revision,
                authority_revision,
                authority_state,
            });
            return Ok(());
        };
        if hud.life == 0 {
            return Ok(());
        }
        let move_input = match self.input.held.canonical_move_input() {
            Ok(input) => input,
            Err(error) => {
                self.input.held_dirty = false;
                return Err(self.input_error(NormalRuntimeError::InvalidMovement(error)));
            }
        };
        self.dispatch_move(&accepted, move_input, new_vector)
    }

    fn handle_pick(&mut self, requested_index: usize) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let (accepted, choices) =
            match self.classify_input_boundary(NormalUiAction::PickOpeningCard) {
                Ok(InputBoundary::OpeningFirstPick { accepted, choices }) => (accepted, choices),
                Ok(InputBoundary::UnsupportedOpeningOffer) => {
                    return Err(self.input_error(NormalRuntimeError::UnsupportedOpeningOffer));
                }
                Ok(other) => {
                    return Err(
                        self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                            action: NormalUiAction::PickOpeningCard,
                            screen: other.screen(),
                        }),
                    );
                }
                Err(error) => return Err(error),
            };
        let revision = UiRevision::new(accepted.revision).map_err(|_| {
            self.input_error(NormalRuntimeError::UiRevisionInvalid {
                raw: accepted.revision,
            })
        })?;
        let pending_pick_id = self
            .session
            .pending_inputs()
            .find(|input| {
                matches!(input.action, NormalCommandAction::PickOpeningCard { .. })
                    && input.expected_ui_revision == Some(revision)
            })
            .map(|input| input.command_id);
        if let Some(command_id) = pending_pick_id {
            return Err(self.input_error(NormalRuntimeError::OpeningPickPending {
                revision: accepted.revision,
                command_id,
            }));
        }
        let offered = choices.len();
        let Some(choice) = choices.choices().get(requested_index).copied() else {
            return Err(self.input_error(NormalRuntimeError::ChoiceUnavailable {
                requested: requested_index,
                offered,
            }));
        };
        self.dispatch_action(
            &accepted,
            NormalCommandAction::PickOpeningCard {
                skill: choice.skill(),
            },
        )
    }

    fn handle_escape(&mut self) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let boundary = self.classify_input_boundary(NormalUiAction::PauseResume)?;
        match boundary {
            InputBoundary::Hud { accepted } => {
                // Pausing from a live Playing HUD while a direction is active
                // queues the canonical Stop before the transition so resume
                // never inherits automatic movement from a stale key.
                if self.input.last_dispatched_vector != (0, 0) {
                    self.dispatch_move(&accepted, NormalMoveInput::stop(), (0, 0))?;
                }
                // Preserve event order: admit already queued logical inputs
                // through the one canonical zero-second window (no tick, no
                // RNG/time advance) before the transition, which requires an
                // empty logical receiver queue.
                self.flush_pending_for_transition()?;
                self.session
                    .pause()
                    .map_err(|error| self.input_error(NormalRuntimeError::Input(error)))?;
                self.visible_error = None;
                Ok(())
            }
            InputBoundary::Pause => {
                self.session
                    .resume()
                    .map_err(|error| self.input_error(NormalRuntimeError::Input(error)))?;
                // Reconsider actual held key state only once the resumed HUD
                // is accepted with the current revision.
                self.input.held_dirty = true;
                self.visible_error = None;
                Ok(())
            }
            other => Err(
                self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                    action: NormalUiAction::PauseResume,
                    screen: other.screen(),
                }),
            ),
        }
    }

    /// Clear held keys and emit one canonical Stop through the accepted
    /// current UI revision when a movement direction was active and the
    /// accepted HUD is current. Stale/other screens defer the Stop as a
    /// bounded non-fatal diagnostic and never emit a negative revision.
    fn release_held_and_stop(&mut self) {
        self.input.held.clear();
        let new_vector = self.input.held.raw_vector();
        if new_vector == self.input.last_dispatched_vector {
            self.input.held_dirty = false;
            return;
        }
        if self.fault.is_some() || self.ensure_queues_healthy().is_err() {
            self.input.held_dirty = true;
            return;
        }
        match self.classify_input_boundary(NormalUiAction::Move) {
            Ok(InputBoundary::Hud { accepted }) => {
                self.input.held_dirty = self
                    .dispatch_move(&accepted, NormalMoveInput::stop(), new_vector)
                    .is_err();
            }
            Ok(_) | Err(_) => {
                self.input.held_dirty = true;
            }
        }
    }

    /// Observe browser window focus. Losing focus clears held key state and
    /// issues the canonical Stop when permitted; it never changes pause state
    /// or authority and never auto-resumes.
    pub fn observe_focus(&mut self, focused: bool) {
        let previous = self.input.focus_observed.replace(focused);
        if focused || previous == Some(false) {
            return;
        }
        self.release_held_and_stop();
    }

    /// Observe document visibility. Hidden stops ticking without accumulating
    /// burst and clears held keys with the canonical Stop; visible schedules
    /// one `0.0` resume/hint window before ordinary bounded frames.
    pub fn observe_visibility(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        if !visible {
            self.visible = false;
            self.release_held_and_stop();
        } else {
            self.visible = true;
            self.resume_after_hidden = true;
        }
    }

    /// Reconcile after a bounded browser input-queue overflow: held keys are
    /// cleared and a canonical Stop is issued when permitted. Non-fatal.
    pub fn note_input_overflow(&mut self) {
        if self.fault.is_some() {
            return;
        }
        let error = NormalRuntimeError::InputQueueOverflow {
            capacity: NORMAL_INPUT_QUEUE_CAPACITY,
        };
        let _ = self.input_error(error);
        self.release_held_and_stop();
    }

    /// Compute the typed UI model from the accepted frame UI and actual live
    /// scene status. Also observes renderer errors (which halt advancement).
    pub fn ui_model(&mut self, live: &ClassicLiveRuntimeStatus) -> NormalUiModel {
        self.observe_renderer(live);
        let status = self.adapter_shared.snapshot();
        let accepted = status.accepted_snapshot;
        let authority = AuthoritySnapshot::capture(&self.session);
        let mut ready = false;
        let mut screen_class = None;
        let mut error_code = None;
        let accepted_ui_revision = status.last_ui.as_ref().map(|ui| ui.revision);
        let body;

        if let Some(fault) = &self.fault {
            let safe = browser_diagnostic_with_limit(
                &format!("{}: {fault}", fault.code()),
                MAX_NORMAL_HUD_TEXT_CHARS,
            );
            error_code = Some(fault.code());
            body = format!("ERROR {safe}");
        } else if let Some(snapshot) = accepted {
            let presented_meta = self.presented.get(&snapshot).cloned();
            let presented_tick = presented_meta
                .as_ref()
                .map(|meta| meta.tick_raw)
                .unwrap_or(authority.tick_raw);
            let ui_ready = if let Some(ui) = &status.last_ui {
                match ui.semantic.clone() {
                    Some(semantic) => {
                        screen_class = Some(semantic.class());
                        let screen_ready = semantic_supports_ready(
                            &semantic,
                            presented_meta.as_ref().map(|meta| &meta.opening),
                            &authority,
                        );
                        match &semantic {
                            UiScreenSemanticView::Hud(hud) => {
                                let skill = authority
                                    .selected_skill_name(&self.session)
                                    .unwrap_or("none");
                                if hud.life == 0 {
                                    body = format!(
                                        "HUD tick={presented_tick} ui_rev={} life={}/{} mana={}/{} level={} xp={}/{} kills={} elapsed_ticks={} skill={skill} DEAD",
                                        ui.revision,
                                        hud.life,
                                        hud.max_life,
                                        hud.mana,
                                        hud.max_mana,
                                        hud.level,
                                        hud.experience,
                                        hud.experience_to_next,
                                        hud.kills,
                                        hud.elapsed_ticks
                                    );
                                } else {
                                    body = format!(
                                        "HUD tick={presented_tick} ui_rev={} life={}/{} mana={}/{} level={} xp={}/{} kills={} elapsed_ticks={} skill={skill}",
                                        ui.revision,
                                        hud.life,
                                        hud.max_life,
                                        hud.mana,
                                        hud.max_mana,
                                        hud.level,
                                        hud.experience,
                                        hud.experience_to_next,
                                        hud.kills,
                                        hud.elapsed_ticks
                                    );
                                }
                            }
                            UiScreenSemanticView::Pause => {
                                body = format!(
                                    "PAUSED tick={presented_tick} ui_rev={} (no ticks advance; press Escape to resume)",
                                    ui.revision
                                );
                            }
                            UiScreenSemanticView::LevelUp { offers } => match &presented_meta {
                                None => {
                                    let fault =
                                        NormalRuntimeError::PresentedMetaMissing { snapshot };
                                    error_code = Some(fault.code());
                                    let safe = browser_diagnostic_with_limit(
                                        &format!("{}: {fault}", fault.code()),
                                        MAX_NORMAL_HUD_TEXT_CHARS,
                                    );
                                    self.set_fault(fault);
                                    body = format!("ERROR {safe}");
                                }
                                Some(meta) => match &meta.opening {
                                    NormalOpeningOfferFacts::OpeningFirstPick(choices) => {
                                        if opening_choices_match_offers(choices, offers) {
                                            let cards = choices
                                                .choices()
                                                .iter()
                                                .map(|choice| {
                                                    format!(
                                                        "[{}] {} (index {}, lv {})",
                                                        usize::from(choice.index()) + 1,
                                                        choice.skill().name(),
                                                        choice.index(),
                                                        choice.level()
                                                    )
                                                })
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            body = format!(
                                                "OPENING FIRST HAND tick={} ui_rev={}: {cards} (press 1/2/3 to pick the displayed card)",
                                                meta.tick_raw, ui.revision
                                            );
                                        } else {
                                            let fault =
                                                NormalRuntimeError::OpeningUiMismatch { snapshot };
                                            error_code = Some(fault.code());
                                            let safe = browser_diagnostic_with_limit(
                                                &format!("{}: {fault}", fault.code()),
                                                MAX_NORMAL_HUD_TEXT_CHARS,
                                            );
                                            self.set_fault(fault);
                                            body = format!("ERROR {safe}");
                                        }
                                    }
                                    NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp => {
                                        if !offers.is_empty() {
                                            let fault =
                                                NormalRuntimeError::OpeningUiMismatch { snapshot };
                                            error_code = Some(fault.code());
                                            let safe = browser_diagnostic_with_limit(
                                                &format!("{}: {fault}", fault.code()),
                                                MAX_NORMAL_HUD_TEXT_CHARS,
                                            );
                                            self.set_fault(fault);
                                            body = format!("ERROR {safe}");
                                        } else {
                                            body = format!(
                                                "UNSUPPORTED non-opening level-up offer tick={} ui_rev={} (no card can be granted; run frozen)",
                                                meta.tick_raw, ui.revision
                                            );
                                        }
                                    }
                                    NormalOpeningOfferFacts::NotDisplayed => {
                                        let fault =
                                            NormalRuntimeError::OpeningFactsMissing { snapshot };
                                        error_code = Some(fault.code());
                                        let safe = browser_diagnostic_with_limit(
                                            &format!("{}: {fault}", fault.code()),
                                            MAX_NORMAL_HUD_TEXT_CHARS,
                                        );
                                        self.set_fault(fault);
                                        body = format!("ERROR {safe}");
                                    }
                                },
                            },
                            UiScreenSemanticView::Death => {
                                body = format!(
                                    "DEAD tick={presented_tick} ui_rev={} (no advance)",
                                    ui.revision
                                );
                            }
                            UiScreenSemanticView::MainMenu | UiScreenSemanticView::None => {
                                body = format!(
                                    "screen {:?} tick={presented_tick} ui_rev={} (unsupported in the bounded prototype)",
                                    semantic.class(),
                                    ui.revision
                                );
                            }
                        }
                        screen_ready
                    }
                    None => {
                        let fault = NormalRuntimeError::PresentedMetaMissing { snapshot };
                        error_code = Some(fault.code());
                        let safe = browser_diagnostic_with_limit(
                            &format!("{}: {fault}", fault.code()),
                            MAX_NORMAL_HUD_TEXT_CHARS,
                        );
                        self.set_fault(fault);
                        body = format!("ERROR {safe}");
                        false
                    }
                }
            } else {
                let fault = NormalRuntimeError::PresentedMetaMissing { snapshot };
                error_code = Some(fault.code());
                let safe = browser_diagnostic_with_limit(
                    &format!("{}: {fault}", fault.code()),
                    MAX_NORMAL_HUD_TEXT_CHARS,
                );
                self.set_fault(fault);
                body = format!("ERROR {safe}");
                false
            };
            if self.fault.is_none()
                && ui_ready
                && accepted_ui_revision == Some(authority.ui_revision_raw)
                && let Some(info) = live.active()
            {
                ready = info.snapshot == snapshot
                    && status.latch_error.is_none()
                    && !status.needs_keyframe
                    && !status.recovery_request_outstanding
                    && self.presented.contains_key(&snapshot);
            }
        } else {
            body =
                "awaiting first validated presentation frame and loaded classic scene".to_string();
        }

        let note_code = if self.fault.is_none() {
            self.visible_error.as_ref().map(NormalRuntimeError::code)
        } else {
            None
        };
        let mut hud_text = body;
        if let Some(note) = &self.visible_error
            && self.fault.is_none()
        {
            let safe = browser_diagnostic_with_limit(
                &format!("{}: {note}", note.code()),
                MAX_NORMAL_HUD_TEXT_CHARS,
            );
            hud_text.push_str(&format!(" | NOTE {safe}"));
        }
        if hud_text.chars().count() > MAX_NORMAL_HUD_TEXT_CHARS {
            hud_text = hud_text
                .chars()
                .take(MAX_NORMAL_HUD_TEXT_CHARS)
                .collect::<String>();
        }
        let model = NormalUiModel {
            ready,
            accepted_snapshot: accepted,
            accepted_tick: accepted.map(|snapshot| {
                self.presented
                    .get(&snapshot)
                    .map(|meta| meta.tick_raw)
                    .unwrap_or(authority.tick_raw)
            }),
            accepted_ui_revision,
            screen_class,
            hud_text,
            error_code,
            note_code,
        };
        #[cfg(test)]
        {
            self.last_ui_model = Some(model.clone());
        }
        model
    }
}

/// Map the paired authoritative motion stage to the bounded staged-art hero
/// mode: `Idle` -> neutral (`STF-NU`), any active directed/analog/walk stage
/// -> run (`STF-RN`). Speed and position deltas are never inspected.
pub const fn hero_mode_for_stage(stage: MotionStage) -> ClassicHeroMode {
    match stage {
        MotionStage::Idle => ClassicHeroMode::Neutral,
        MotionStage::Direction(_) | MotionStage::Analog { .. } | MotionStage::WalkTo(_) => {
            ClassicHeroMode::Run
        }
    }
}

/// Pure readiness gate for one accepted semantic screen and authority modal
/// snapshot. A HUD requires a correctly known authoritative selected opening
/// skill; an actual matching opening hand is ready; an unsupported non-opening
/// level-up offer is never ready.
pub(crate) fn semantic_supports_ready(
    semantic: &UiScreenSemanticView,
    opening: Option<&NormalOpeningOfferFacts>,
    authority: &AuthoritySnapshot,
) -> bool {
    if !authority.matches_semantic(semantic) {
        return false;
    }
    match semantic {
        UiScreenSemanticView::Hud(_) => authority.selected_skill_known,
        UiScreenSemanticView::Pause | UiScreenSemanticView::Death => true,
        UiScreenSemanticView::LevelUp { offers } => {
            let AuthorityModal::OpeningFirstPick { cards } = &authority.modal else {
                return false;
            };
            match opening {
                Some(NormalOpeningOfferFacts::OpeningFirstPick(choices)) => {
                    opening_choices_match_offers(choices, offers)
                        && opening_choices_match_level(choices, cards)
                }
                _ => false,
            }
        }
        UiScreenSemanticView::MainMenu | UiScreenSemanticView::None => false,
    }
}

/// Whether paired opening choices exactly match the authoritative LevelUp
/// cards (actual displayed order, index, skill and level).
pub(crate) fn opening_choices_match_level(
    choices: &NormalOpeningChoiceFacts,
    cards: &[(OpeningSkill, u8)],
) -> bool {
    if choices.len() != cards.len() {
        return false;
    }
    choices
        .choices()
        .iter()
        .enumerate()
        .all(|(position, choice)| {
            usize::from(choice.index()) == position
                && cards.get(position).is_some_and(|(skill, level)| {
                    choice.skill() == *skill && choice.level() == *level
                })
        })
}

/// Whether the paired opening-choice sidecar exactly matches the displayed
/// client-api card offers (same count and canonical title text ids per index).
pub(crate) fn opening_choices_match_offers(
    choices: &NormalOpeningChoiceFacts,
    offers: &[CardOfferView],
) -> bool {
    if choices.len() != offers.len() {
        return false;
    }
    choices.choices().iter().enumerate().all(|(index, choice)| {
        offers.get(index).is_some_and(|offer| {
            offer.title == canonical_ui_text_id(opening_skill_title_text_id(choice.skill()))
        })
    })
}

/// Map one `UiScreenClass` to a stable bounded DOM dataset value.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub const fn ui_screen_dataset_value(screen: UiScreenClass) -> &'static str {
    match screen {
        UiScreenClass::None => "none",
        UiScreenClass::MainMenu => "mainmenu",
        UiScreenClass::Hud => "hud",
        UiScreenClass::LevelUp => "levelup",
        UiScreenClass::Pause => "pause",
        UiScreenClass::Death => "death",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2s_bevy::{CardOfferView, PresentationFrameSource, VisualIdView};
    use d2s_host::opening_skill_description_text_id;
    use d2s_sim::host::{MAX_FRAME_SECONDS, MAX_TICKS_PER_FRAME, TICK_SECONDS};
    use d2s_sim::{FrameTimeError, SimError};

    const TICK: f64 = 1.0 / 30.0;

    struct DirectHarness {
        runtime: NormalRuntime,
        source: PresentationFrameSource,
        motion: d2s_bevy::ClassicLiveMotionSource,
        live: ClassicLiveRuntimeStatus,
    }

    impl DirectHarness {
        fn new() -> Self {
            let mut runtime = NormalRuntime::new().expect("fresh Normal runtime");
            let source = runtime
                .take_presentation_frame_source()
                .expect("single presentation source");
            let motion = runtime.motion_source();
            Self {
                runtime,
                source,
                motion,
                live: ClassicLiveRuntimeStatus::default(),
            }
        }

        fn drain(&mut self) -> usize {
            let mut count = 0usize;
            let mut motions = 0usize;
            // The live plugin consumes one frame + one paired sidecar per
            // drain step; the direct harness mirrors that paired FIFO drain.
            while self.source.next_validated_frame().is_some() {
                assert!(self.motion.next_motion().is_some(), "paired motion sidecar");
                count += 1;
                motions += 1;
                assert!(count <= 32, "bounded frame drain");
            }
            while self.motion.next_motion().is_some() {
                motions += 1;
                assert!(motions <= 64, "bounded motion drain");
            }
            count
        }

        fn advance(
            &mut self,
            seconds: f64,
        ) -> Result<Option<NormalWindowReport>, NormalRuntimeError> {
            let result = self.runtime.advance_frame(seconds, &self.live);
            let _ = self.drain();
            result
        }

        fn advance_without_drain(
            &mut self,
            seconds: f64,
        ) -> Result<Option<NormalWindowReport>, NormalRuntimeError> {
            self.runtime.advance_frame(seconds, &self.live)
        }
    }

    fn pick_key_for_index(index: u8) -> NormalKey {
        match index {
            0 => NormalKey::Digit1,
            1 => NormalKey::Digit2,
            2 => NormalKey::Digit3,
            other => panic!("unexpected opening choice index {other}"),
        }
    }

    fn accepted_semantic(runtime: &NormalRuntime) -> UiScreenSemanticView {
        runtime
            .adapter_status()
            .last_ui
            .and_then(|ui| ui.semantic)
            .expect("accepted semantic UI")
    }

    fn accepted_ui_revision(runtime: &NormalRuntime) -> u64 {
        runtime
            .adapter_status()
            .last_ui
            .expect("accepted UI")
            .revision
    }

    fn opening_offer(runtime: &NormalRuntime) -> NormalOpeningOfferFacts {
        runtime
            .accepted_opening_offer_for_test()
            .expect("paired opening offer facts")
    }

    fn opening_choice(runtime: &NormalRuntime) -> d2s_host::NormalOpeningChoice {
        match opening_offer(runtime) {
            NormalOpeningOfferFacts::OpeningFirstPick(choices) => choices.choices()[0],
            other => panic!("expected opening first pick, got {other:?}"),
        }
    }

    /// Reach the real tick-1 opening hand and pick the actual first displayed
    /// choice through its paired sidecar skill (never a hardcoded Fire index).
    fn reach_playing_hud(h: &mut DirectHarness) -> OpeningSkill {
        h.advance(0.0).expect("tick 0 window");
        h.advance(TICK).expect("tick 1 opening window");
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
        let choice = opening_choice(&h.runtime);
        let key = pick_key_for_index(choice.index());
        h.runtime
            .handle_key_event(key, true)
            .expect("opening pick enqueues");
        h.advance(0.0).expect("between-tick pick window");
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        let skill = h
            .runtime
            .selected_opening_skill()
            .expect("selected opening skill known after pick");
        assert_eq!(skill, choice.skill());
        skill
    }

    fn authority_snapshot(runtime: &NormalRuntime) -> AuthoritySnapshot {
        AuthoritySnapshot::capture(&runtime.session)
    }

    #[test]
    fn browser_code_mapping_is_strict_semantic_enum_only() {
        let valid = [
            ("KeyW", NormalKey::W),
            ("KeyA", NormalKey::A),
            ("KeyS", NormalKey::S),
            ("KeyD", NormalKey::D),
            ("ArrowUp", NormalKey::ArrowUp),
            ("ArrowDown", NormalKey::ArrowDown),
            ("ArrowLeft", NormalKey::ArrowLeft),
            ("ArrowRight", NormalKey::ArrowRight),
            ("Digit1", NormalKey::Digit1),
            ("Digit2", NormalKey::Digit2),
            ("Digit3", NormalKey::Digit3),
            ("Escape", NormalKey::Escape),
        ];
        for (code, key) in valid {
            assert_eq!(NormalKey::from_browser_code(code), Some(key));
        }
        for bad in [
            "",
            "keyw",
            "KeyW ",
            " w",
            "KeyQ",
            "Digit0",
            "Digit4",
            "Enter",
            "Space",
            "Escape ",
            "Numpad1",
            "ShiftLeft",
            "Arrowup",
            "KeyW\u{0}",
        ] {
            assert_eq!(NormalKey::from_browser_code(bad), None, "code {bad:?}");
        }
        // Bounded key set size is exactly the four directions + WASD + 3
        // digits + Escape.
        assert_eq!(valid.len(), 12);
    }

    #[test]
    fn held_direction_coalesces_opposites_cancel_and_diagonals_normalize() {
        let mut held = HeldDirectionState::new();
        assert!(held.apply_key(NormalKey::ArrowUp, true));
        assert_eq!(held.raw_vector(), (0, -FULL_DEFLECTION_RAW));
        assert_eq!(
            held.canonical_move_input().unwrap(),
            NormalMoveInput::Direction {
                x: 0,
                y: -FULL_DEFLECTION_RAW
            }
        );
        // W + ArrowUp are the same logical axis; releasing one keeps up.
        assert!(held.apply_key(NormalKey::W, true));
        assert!(held.apply_key(NormalKey::ArrowUp, false));
        assert_eq!(held.raw_vector(), (0, -FULL_DEFLECTION_RAW));
        // Down cancels up to the zero vector -> canonical Stop, never east.
        assert!(held.apply_key(NormalKey::ArrowDown, true));
        assert_eq!(held.raw_vector(), (0, 0));
        assert_eq!(
            held.canonical_move_input().unwrap(),
            NormalMoveInput::stop()
        );
        // Diagonal is normalized by canonical geometry, not rounded.
        held.clear();
        assert!(held.apply_key(NormalKey::ArrowUp, true));
        assert!(held.apply_key(NormalKey::ArrowRight, true));
        assert_eq!(
            held.raw_vector(),
            (FULL_DEFLECTION_RAW, -FULL_DEFLECTION_RAW)
        );
        let diagonal = held.canonical_move_input().unwrap();
        assert_eq!(
            diagonal,
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, -FULL_DEFLECTION_RAW)
                .expect("canonical raw diagonal")
        );
        assert_ne!(
            diagonal,
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, 0).expect("east")
        );
        // All four opposing axes cancel.
        held.clear();
        for key in [NormalKey::W, NormalKey::S, NormalKey::A, NormalKey::D] {
            held.apply_key(key, true);
        }
        assert_eq!(held.raw_vector(), (0, 0));
        assert_eq!(
            held.canonical_move_input().unwrap(),
            NormalMoveInput::stop()
        );
        // Non-direction keys never affect held direction state.
        assert!(!held.apply_key(NormalKey::Digit1, true));
        assert!(!held.apply_key(NormalKey::Escape, false));
    }

    #[test]
    fn bounded_input_queue_drains_fifo_and_reports_overflow() {
        let queue = NormalInputQueue::new();
        assert!(queue.is_empty());
        assert!(queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: true
        }));
        assert!(queue.push(NormalInputEvent::Focus { focused: false }));
        assert_eq!(queue.len(), 2);
        for _ in 0..(NORMAL_INPUT_QUEUE_CAPACITY - 2) {
            assert!(queue.push(NormalInputEvent::Visibility { visible: true }));
        }
        assert_eq!(queue.len(), NORMAL_INPUT_QUEUE_CAPACITY);
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::W,
            pressed: true
        }));
        let (events, overflowed) = queue.drain();
        assert!(overflowed);
        assert_eq!(events.len(), NORMAL_INPUT_QUEUE_CAPACITY);
        assert_eq!(
            events[0],
            NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }
        );
        assert_eq!(events[1], NormalInputEvent::Focus { focused: false });
        assert!(queue.is_empty());
        let (events, overflowed) = queue.drain();
        assert!(events.is_empty());
        assert!(!overflowed);
    }

    #[test]
    fn fixture_profile_and_canonical_first_hand_are_exact() {
        let runtime = NormalRuntime::new().expect("fresh runtime");
        let view = runtime.session.view();
        assert_eq!(view.tick().get(), 0);
        assert_eq!(view.ui_revision(), UiRevision::INITIAL);
        assert_eq!(view.gameplay_draws(), 0);
        assert!(view.hero().action.is_none());
        let fixture = view.normal_staged_fixture().expect("staged fixture");
        assert!(fixture.staged_fixture);
        assert_eq!(fixture.opening, NormalFixtureOpening::CanonicalFirstHand);
        assert_eq!(fixture.world.actors.len(), 1);
        let actor = &fixture.world.actors[0];
        assert_eq!(actor.kind, MonsterKind::Fallen1);
        assert_eq!(
            (actor.position.x.raw(), actor.position.y.raw()),
            (
                NORMAL_FALLEN1_X * FULL_DEFLECTION_RAW,
                NORMAL_FALLEN1_Y * FULL_DEFLECTION_RAW
            )
        );
        assert_eq!(actor.facing, WorldFacing::WEST);
        let profile = normal_scene_profile();
        assert_eq!(
            profile.resolve_actor(d2s_host::HERO_VISUAL_ID.get(), d2s_host::HERO_VARIANT),
            Some(d2s_bevy::ClassicLiveActorRole::Hero)
        );
        assert_eq!(
            profile.resolve_actor(
                d2s_host::FALLEN1_ACTOR_VISUAL_ID.get(),
                d2s_host::NORMAL_ACTOR_VARIANT
            ),
            Some(d2s_bevy::ClassicLiveActorRole::Fallen1)
        );
        assert_eq!(
            profile.resolve_actor(
                d2s_host::ZOMBIE1_ACTOR_VISUAL_ID.get(),
                d2s_host::NORMAL_ACTOR_VARIANT
            ),
            None
        );
        // A second runtime build is deterministic (immutable seed).
        let other = NormalRuntime::new().expect("second runtime");
        assert_eq!(other.session.view().gameplay_draws(), 0);
    }

    #[test]
    fn input_before_first_accepted_frame_is_typed_nonfatal() {
        let mut runtime = NormalRuntime::new().expect("runtime");
        for (key, action) in [
            (NormalKey::ArrowRight, NormalUiAction::Move),
            (NormalKey::Digit1, NormalUiAction::PickOpeningCard),
            (NormalKey::Escape, NormalUiAction::PauseResume),
        ] {
            let error = runtime.handle_key_event(key, true).unwrap_err();
            assert_eq!(error, NormalRuntimeError::NoAcceptedUi { action });
            assert!(error.is_non_fatal_input());
            assert_eq!(runtime.pending_input_count(), 0);
            assert_eq!(runtime.next_command_id_raw(), 1);
            assert!(runtime.fatal_error().is_none());
            assert_eq!(
                runtime.visible_error().map(NormalRuntimeError::code),
                Some("NORMAL_NO_ACCEPTED_UI")
            );
        }
        // Releases are accepted no-ops even without an accepted UI.
        runtime
            .handle_key_event(NormalKey::ArrowRight, false)
            .unwrap();
        runtime.handle_key_event(NormalKey::Escape, false).unwrap();
    }

    #[test]
    fn first_hud_without_selected_skill_is_not_ready_and_opening_hand_is_ready() {
        let mut h = DirectHarness::new();
        h.advance(0.0).expect("tick 0 window");
        assert_eq!(h.runtime.session_tick(), 0);
        assert_eq!(
            h.runtime.adapter_status().accepted_snapshot.map(|s| s.seq),
            Some(1)
        );
        let hud_semantic = accepted_semantic(&h.runtime);
        assert_eq!(hud_semantic.class(), UiScreenClass::Hud);
        let authority0 = authority_snapshot(&h.runtime);
        assert!(!authority0.selected_skill_known);
        assert!(
            !semantic_supports_ready(&hud_semantic, None, &authority0),
            "a HUD with no known selected skill must not pretend ready"
        );
        let model = h.runtime.ui_model(&h.live);
        assert!(!model.ready);
        assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
        assert!(model.hud_text.contains("skill=none"));

        // Tick 1 opens the canonical first hand: paired sidecar choices match
        // the authoritative known cards and the accepted semantic offers.
        h.advance(TICK).expect("tick 1 opening window");
        assert_eq!(h.runtime.session_tick(), 1);
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
        let semantic = accepted_semantic(&h.runtime);
        let UiScreenSemanticView::LevelUp { offers } = &semantic else {
            panic!("expected LevelUp semantic, got {semantic:?}");
        };
        let offer_facts = opening_offer(&h.runtime);
        let NormalOpeningOfferFacts::OpeningFirstPick(choices) = &offer_facts else {
            panic!("expected paired OpeningFirstPick facts");
        };
        assert_eq!(choices.len(), offers.len());
        assert_eq!(choices.len(), 3);
        let authority = authority_snapshot(&h.runtime);
        assert!(semantic_supports_ready(
            &semantic,
            Some(&offer_facts),
            &authority
        ));
        // Wrong offered titles or wrong authority cards are typed mismatches.
        let mut wrong_offers = offers.clone();
        wrong_offers[0].title =
            canonical_ui_text_id(opening_skill_title_text_id(OpeningSkill::ChargedBolt));
        if choices.choices()[0].skill() == OpeningSkill::ChargedBolt {
            wrong_offers[0].title =
                canonical_ui_text_id(opening_skill_title_text_id(OpeningSkill::FireBolt));
        }
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::LevelUp {
                offers: wrong_offers
            },
            Some(&offer_facts),
            &authority
        ));
        let mut wrong_offers_len = offers.clone();
        wrong_offers_len.pop();
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::LevelUp {
                offers: wrong_offers_len
            },
            Some(&offer_facts),
            &authority
        ));
        let AuthorityModal::OpeningFirstPick { cards } = &authority.modal else {
            panic!("expected opening authority modal");
        };
        let mut wrong_cards = cards.clone();
        wrong_cards[0].1 = wrong_cards[0].1.wrapping_add(1);
        assert!(!opening_choices_match_level(choices, &wrong_cards));
        assert!(!opening_choices_match_level(choices, &cards[..2]));
        let model = h.runtime.ui_model(&h.live);
        assert_eq!(model.screen_class, Some(UiScreenClass::LevelUp));
        assert!(model.hud_text.contains("OPENING FIRST HAND"));
        // The model's semantic ready is true, but with no real live scene
        // active `ready` stays false (never from model text alone).
        assert!(!model.ready);
    }

    #[test]
    fn opening_choice_matching_uses_canonical_offers_and_authority_cards() {
        let mut h = DirectHarness::new();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let offer = opening_offer(&h.runtime);
        let NormalOpeningOfferFacts::OpeningFirstPick(choices) = &offer else {
            panic!("opening choices");
        };
        let offers: Vec<CardOfferView> = choices
            .choices()
            .iter()
            .map(|choice| CardOfferView {
                visual: VisualIdView(d2s_host::opening_skill_visual_id(choice.skill()).get()),
                variant: u16::from(choice.level()),
                title: canonical_ui_text_id(opening_skill_title_text_id(choice.skill())),
                description: canonical_ui_text_id(opening_skill_description_text_id(
                    choice.skill(),
                )),
            })
            .collect();
        assert!(opening_choices_match_offers(choices, &offers));
        // Actual index/skill/level order is preserved; replacing a title or
        // index breaks the match.
        let mut wrong = offers.clone();
        wrong.swap(0, 1);
        if choices.choices()[..2]
            .iter()
            .any(|c| c.skill() != choices.choices()[0].skill())
        {
            assert!(!opening_choices_match_offers(choices, &wrong));
        }
    }

    #[test]
    fn unsupported_non_opening_offer_and_other_screens_never_ready() {
        let authority_play = AuthoritySnapshot {
            tick_raw: 2,
            ui_revision_raw: 3,
            state_name: "playing",
            modal: AuthorityModal::Playing,
            selected_skill_known: true,
        };
        let hud = UiScreenSemanticView::Hud(d2s_bevy::HudUiView {
            life: 80,
            max_life: 80,
            mana: 35,
            max_mana: 35,
            level: 1,
            experience: 0,
            experience_to_next: 5,
            gold: 0,
            kills: 0,
            elapsed_ticks: 0,
        });
        assert!(semantic_supports_ready(&hud, None, &authority_play));
        let mut no_skill = authority_play.clone();
        no_skill.selected_skill_known = false;
        assert!(!semantic_supports_ready(&hud, None, &no_skill));

        let authority_unsupported = AuthoritySnapshot {
            tick_raw: 2,
            ui_revision_raw: 4,
            state_name: "level_up_unsupported",
            modal: AuthorityModal::UnsupportedOpeningOffer,
            selected_skill_known: false,
        };
        let unsupported_screen = UiScreenSemanticView::LevelUp { offers: Vec::new() };
        assert!(!semantic_supports_ready(
            &unsupported_screen,
            Some(&NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp),
            &authority_unsupported
        ));
        assert!(!semantic_supports_ready(
            &unsupported_screen,
            Some(&NormalOpeningOfferFacts::NotDisplayed),
            &authority_unsupported
        ));
        assert!(!semantic_supports_ready(
            &unsupported_screen,
            None,
            &authority_unsupported
        ));
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::None,
            None,
            &authority_play
        ));
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::MainMenu,
            None,
            &authority_play
        ));
        // Pause requires the authority to actually be paused.
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::Pause,
            None,
            &authority_play
        ));
        let authority_paused = AuthoritySnapshot {
            tick_raw: 2,
            ui_revision_raw: 5,
            state_name: "paused",
            modal: AuthorityModal::Paused,
            selected_skill_known: true,
        };
        assert!(semantic_supports_ready(
            &UiScreenSemanticView::Pause,
            None,
            &authority_paused
        ));
        // A HUD screen with a paused authority is not ready.
        assert!(!semantic_supports_ready(&hud, None, &authority_paused));
        assert!(semantic_supports_ready(
            &UiScreenSemanticView::Death,
            None,
            &authority_play
        ));
    }

    #[test]
    fn duplicate_opening_pick_same_revision_is_typed_pending_without_new_id_or_entry() {
        let mut h = DirectHarness::new();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let revision = accepted_ui_revision(&h.runtime);
        let choice = opening_choice(&h.runtime);
        let key = pick_key_for_index(choice.index());

        // Out-of-range index is typed and allocates nothing.
        let err = h.runtime.pick_index_for_test(9).unwrap_err();
        assert_eq!(
            err,
            NormalRuntimeError::ChoiceUnavailable {
                requested: 9,
                offered: 3
            }
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), 1);
        assert!(h.runtime.fatal_error().is_none());

        h.runtime
            .handle_key_event(key, true)
            .expect("first pick enqueues");
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2);
        let pending_id = h.runtime.pending_inputs_for_test()[0].command_id;
        assert_eq!(pending_id.get(), 1);

        let duplicate = h.runtime.handle_key_event(key, true).unwrap_err();
        assert_eq!(
            duplicate,
            NormalRuntimeError::OpeningPickPending {
                revision,
                command_id: pending_id
            }
        );
        assert!(duplicate.is_non_fatal_input());
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2, "no new id allocated");
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_OPENING_PICK_PENDING")
        );
        // The duplicate did not mutate the queued command.
        assert_eq!(
            h.runtime.pending_inputs_for_test()[0].command_id,
            pending_id
        );

        // Another digit for the same revision is also a duplicate pending pick.
        let other_key = if key == NormalKey::Digit1 {
            NormalKey::Digit2
        } else {
            NormalKey::Digit1
        };
        let other_duplicate = h.runtime.handle_key_event(other_key, true).unwrap_err();
        assert!(matches!(
            other_duplicate,
            NormalRuntimeError::OpeningPickPending { revision: r, .. } if r == revision
        ));
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2);

        // The one admitted pick resolves between ticks without advancing time.
        h.advance(0.0).expect("pick window");
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(h.runtime.session_tick(), 1);
        assert_eq!(h.runtime.selected_opening_skill(), Some(choice.skill()));
        let semantic = accepted_semantic(&h.runtime);
        assert_eq!(semantic.class(), UiScreenClass::Hud);
        let authority = authority_snapshot(&h.runtime);
        assert!(authority.selected_skill_known);
        assert!(semantic_supports_ready(&semantic, None, &authority));
        let model = h.runtime.ui_model(&h.live);
        assert!(model.hud_text.contains(choice.skill().name()));
        assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    }

    #[test]
    fn real_movement_pause_resume_and_visibility_use_host_semantics() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        let start_tick = h.runtime.session_tick();
        assert_eq!(start_tick, 1);
        assert_eq!(h.runtime.hero_position_raw(), (0, 0));

        // Move east through real accepted-UI command admission.
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        assert_eq!(h.runtime.pending_input_count(), 1);
        h.advance(0.0).expect("commit move window");
        assert_eq!(
            h.runtime.hero_position_raw(),
            (0, 0),
            "zero-second window has no tick"
        );
        h.advance(TICK).expect("move tick window");
        let (x1, _) = h.runtime.hero_position_raw();
        assert!(x1 > 0, "hero moved east on a real tick: {x1}");
        assert!(matches!(
            h.runtime.hero_motion_stage(),
            MotionStage::Direction(_)
        ));
        h.advance(TICK).expect("second move tick window");
        let (x2, _) = h.runtime.hero_position_raw();
        assert!(x2 > x1);
        let moving_tick = h.runtime.session_tick();

        // Focus loss clears held keys and emits the canonical Stop through the
        // accepted current UI revision; presses while unfocused are ignored but
        // releases still process.
        h.runtime.observe_focus(false);
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.pending_input_count(), 1);
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        assert_eq!(
            h.runtime.pending_input_count(),
            1,
            "unfocused press ignored"
        );
        h.runtime.handle_key_event(NormalKey::D, false).unwrap();
        assert_eq!(
            h.runtime.pending_input_count(),
            1,
            "release processed as no-op"
        );
        h.advance(0.0).expect("stop commit window");
        h.advance(TICK).expect("stop tick window");
        let stopped_tick = h.runtime.session_tick();
        assert!(stopped_tick > moving_tick);
        h.advance(TICK).expect("idle tick window");
        assert_eq!(
            h.runtime.hero_position_raw().0,
            x2,
            "stopped hero keeps position"
        );
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);

        // Focus back; moving again then hide the document. Hidden frames skip
        // ticking entirely and do not accumulate a burst.
        h.runtime.observe_focus(true);
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let hidden_tick = h.runtime.session_tick();
        let hidden_pos = h.runtime.hero_position_raw();
        let calls_before_hidden = h.runtime.window_calls();
        h.runtime.observe_visibility(false);
        assert_eq!(
            h.runtime.pending_input_count(),
            1,
            "visibility loss queues stop"
        );
        let hidden_result = h
            .runtime
            .advance_frame(5.0, &h.live)
            .expect("hidden frame is skipped without error");
        assert!(hidden_result.is_none());
        assert_eq!(h.runtime.session_tick(), hidden_tick);
        assert_eq!(h.runtime.hero_position_raw(), hidden_pos);
        assert_eq!(h.runtime.window_calls(), calls_before_hidden);

        // First visible frame feeds exactly one 0.0 resume/hint window, then
        // ordinary bounded frames (never the huge hidden elapsed time).
        h.runtime.observe_visibility(true);
        let resume_report = h
            .advance(5.0)
            .expect("visible resume window")
            .expect("visible window report");
        assert_eq!(resume_report.planned_ticks, 0);
        assert_eq!(resume_report.ticks_executed, 0);
        assert_eq!(resume_report.tick, hidden_tick);
        assert_eq!(h.runtime.window_calls(), calls_before_hidden + 1);
        let after_resume = h
            .advance(TICK)
            .expect("ordinary frame after resume")
            .unwrap();
        assert_eq!(after_resume.tick, hidden_tick + 1);
        assert_eq!(h.runtime.window_calls(), calls_before_hidden + 2);
        assert_eq!(h.runtime.hero_position_raw(), hidden_pos);

        // Escape pause: host freeze at the current tick, no ticks advance
        // while paused, carry reset, and resume stays at the same tick before
        // the next ordinary window ticks once.
        let pause_tick = h.runtime.session_tick();
        let pause_pos = h.runtime.hero_position_raw();
        h.runtime.handle_key_event(NormalKey::Escape, true).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "paused");
        assert_eq!(h.runtime.session_tick(), pause_tick);
        let pause_window = h.advance(TICK).expect("paused window").unwrap();
        assert_eq!(pause_window.planned_ticks, 0);
        assert_eq!(pause_window.ticks_executed, 0);
        assert_eq!(pause_window.tick, pause_tick);
        assert_eq!(h.runtime.session_tick(), pause_tick);
        assert_eq!(h.runtime.hero_position_raw(), pause_pos);
        assert_eq!(h.runtime.clock_carry_seconds(), 0.0);
        assert_eq!(accepted_semantic(&h.runtime).class(), UiScreenClass::Pause);
        // Another paused window still freezes the same tick.
        let paused_again = h.advance(TICK).expect("paused window 2").unwrap();
        assert_eq!(paused_again.tick, pause_tick);
        assert_eq!(paused_again.ticks_executed, 0);
        assert_eq!(h.runtime.session_tick(), pause_tick);

        // Resume: host transition at the same tick; next window ticks once from
        // that exact tick.
        h.runtime.handle_key_event(NormalKey::Escape, true).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(h.runtime.session_tick(), pause_tick);
        let resumed_window = h.advance(TICK).expect("resumed window").unwrap();
        assert_eq!(resumed_window.tick, pause_tick + 1);
        assert_eq!(resumed_window.ticks_executed, 1);
        assert_eq!(h.runtime.session_tick(), pause_tick + 1);
        assert!(h.runtime.fatal_error().is_none());
    }

    #[test]
    fn stale_focus_loss_defers_without_fatal_or_negative_revision() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let moving_pos = h.runtime.hero_position_raw();
        assert!(moving_pos.0 > 0);
        let accepted_before = accepted_ui_revision(&h.runtime);

        // A real host transition changes the authoritative UI revision while
        // the accepted frontend frame has not caught up yet (stale frontend).
        // Focus loss while a direction is held must defer the canonical Stop
        // non-fatally rather than emit a negative/stale revision.
        h.runtime.session.pause().expect("host pause transition");
        assert_eq!(h.runtime.session_play_state_name(), "paused");
        h.runtime.observe_focus(false);
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_DEFERRED")
        );
        assert!(matches!(
            h.runtime.visible_error(),
            Some(NormalRuntimeError::InputDeferred {
                action: NormalUiAction::Move,
                accepted_revision,
                authority_revision,
                ..
            }) if *accepted_revision == accepted_before && *authority_revision > accepted_before
        ));
        // The paused window publishes the real Pause UI at zero ticks.
        let paused = h.advance(TICK).expect("paused publish window").unwrap();
        assert_eq!(paused.ticks_executed, 0);
        assert_eq!(accepted_semantic(&h.runtime).class(), UiScreenClass::Pause);
        // Resume through the accepted Pause screen; the deferred held change
        // reconciles to a canonical Stop through the current HUD revision.
        h.runtime.observe_focus(true);
        h.runtime.handle_key_event(NormalKey::Escape, true).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        h.advance(0.0).expect("resume HUD publish window");
        assert_eq!(accepted_semantic(&h.runtime).class(), UiScreenClass::Hud);
        h.advance(0.0).expect("reconcile stop window");
        assert!(h.runtime.fatal_error().is_none());
        h.advance(TICK).expect("stop tick window");
        let stopped_pos = h.runtime.hero_position_raw();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.hero_position_raw(), stopped_pos);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);
    }

    #[test]
    fn nonfinite_negative_and_huge_frame_inputs_follow_host_bounds() {
        // Non-finite and negative frame seconds fail typed through the host.
        let mut nan_h = DirectHarness::new();
        nan_h.advance(0.0).unwrap();
        let err = nan_h
            .runtime
            .advance_frame(f64::NAN, &nan_h.live)
            .unwrap_err();
        assert!(matches!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::NonFinite
            )))
        ));
        assert!(nan_h.runtime.fatal_error().is_some());
        assert!(nan_h.runtime.advance_frame(0.0, &nan_h.live).is_err());

        let mut neg_h = DirectHarness::new();
        neg_h.advance(0.0).unwrap();
        let err = neg_h.runtime.advance_frame(-0.01, &neg_h.live).unwrap_err();
        assert!(matches!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::Negative
            )))
        ));

        // A huge stall is clamped by the canonical host accumulator: never 150
        // ticks, bounded planned ticks ≤ MAX_TICKS_PER_FRAME and bounded carry.
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        let before = h.runtime.session_tick();
        let report = h.advance(5.0).expect("stall window").unwrap();
        assert!(report.planned_ticks <= MAX_TICKS_PER_FRAME);
        assert!(report.ticks_executed <= MAX_TICKS_PER_FRAME);
        assert!(report.ticks_executed <= 6);
        assert_eq!(report.tick, before + u64::from(report.ticks_executed));
        assert!(report.tick < before + 150);
        assert!(h.runtime.clock_carry_seconds() < TICK_SECONDS);
        assert_eq!(d2s_sim::host::MAX_FRAME_SECONDS, MAX_FRAME_SECONDS);
        const { assert!(MAX_FRAME_SECONDS <= 0.2) };
    }

    #[test]
    fn queue_full_backpressures_without_advancing_or_faulting() {
        let mut h = DirectHarness::new();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let choice = opening_choice(&h.runtime);
        h.runtime
            .handle_key_event(pick_key_for_index(choice.index()), true)
            .unwrap();
        let queued_before = h.runtime.frames_queued_total();
        // Do not drain after the pick: each changed window fills the bounded
        // frame/motion queues (capacity 8).
        h.advance_without_drain(0.0).expect("pick HUD frame");
        for _ in 0..(NORMAL_QUEUE_CAPACITY - 1) {
            h.advance_without_drain(TICK).expect("bounded tick frame");
        }
        assert_eq!(
            h.runtime.frames_queued_total(),
            queued_before + NORMAL_QUEUE_CAPACITY as u64
        );
        let tick_before = h.runtime.session_tick();
        let calls_before = h.runtime.window_calls();
        let error = h
            .advance_without_drain(TICK)
            .expect_err("full queues backpressure");
        assert!(matches!(
            error,
            NormalRuntimeError::PresentationQueueFull { .. }
        ));
        assert!(error.is_non_fatal_input());
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime.session_tick(),
            tick_before,
            "authority not advanced"
        );
        assert_eq!(h.runtime.window_calls(), calls_before, "no window executed");
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("QUEUE_FULL")
        );
        // Draining the single consumer recovers and the next valid window
        // advances once from the unchanged authority tick.
        let drained = h.drain();
        assert_eq!(drained, NORMAL_QUEUE_CAPACITY);
        let report = h.advance(TICK).expect("recovered window").unwrap();
        assert_eq!(report.tick, tick_before + 1);
        assert!(h.runtime.fatal_error().is_none());
    }

    #[test]
    fn oversized_input_queue_reconciles_to_non_fatal_stop() {
        let queue = NormalInputQueue::new();
        for _ in 0..NORMAL_INPUT_QUEUE_CAPACITY {
            assert!(queue.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }));
        }
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: true
        }));
        let (_events, overflowed) = queue.drain();
        assert!(overflowed);
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        h.runtime.note_input_overflow();
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        assert_eq!(h.runtime.pending_input_count(), 0, "held state was empty");
    }
}
