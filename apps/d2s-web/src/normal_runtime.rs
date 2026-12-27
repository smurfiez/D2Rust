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
//!   allocates a command id nor enqueues an entry. Legacy unsupported
//!   non-opening offers remain unsupported and never grant a card. Bounded
//!   Normal offers instead use their checked immutable hand and host guards for
//!   supported picks/skips; unsupported cards remain inspect-only;
//! - readiness requires a healthy adapter (no latch error, no keyframe need,
//!   no outstanding recovery request), the exact accepted snapshot present in
//!   the paired presentation metadata, the live scene actively rendering that
//!   exact snapshot with no sticky error, the accepted UI revision matching
//!   the current authority revision and a modal screen match. A HUD is only
//!   ready once an authoritative selected opening skill is known; an actual
//!   matching opening hand is ready. A bounded Normal offer requires its exact
//!   checked sealed hand and same-view presentation metadata at the accepted
//!   UI revision; supported held FireBolt/IceBolt upgrades and available skips
//!   remain host-revalidated canonical commands. It is never remapped to an
//!   opening hand or an invented card key.
//!   The browser app adds the real GPU startup latch before reporting host
//!   readiness; this remains a bounded diagnostic presentation, not a complete
//!   browser card GUI acceptance.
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
use d2s_bevy::classic::live_scene::ClassicLiveProjectileAppearance;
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
use d2s_client_api::normal_offer::{
    NormalOfferCardKey, NormalOfferFrame, NormalOfferPosition, NormalOfferSelectionError,
    NormalOfferSelectionIntent,
};
use d2s_content::normal_runtime::{
    NormalRuntimeError as ContentBundleError, ValidatedNormalContentBundle, normal_static_content,
};
use d2s_host::normal_offer_presentation::{
    NormalOfferPresentation, NormalOfferSelectionRejection, NormalOfferSkipIntent,
};
use d2s_host::{
    NormalCommandAction, NormalCommandInput, NormalHostError, NormalMoveInput,
    NormalOpeningChoiceFacts, NormalOpeningOfferFacts, NormalPresentationStep, NormalSession,
    NormalSessionError, opening_skill_title_text_id,
};
use d2s_sim::SimError;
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

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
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
    /// Focus/visibility transitions that arrived while the bounded key FIFO
    /// was full. They are coalesced to the latest state per kind (at most one
    /// pending focus and one pending visibility, kept in latest arrival order)
    /// and are never dropped by key-event overflow. This keeps blur/focus and
    /// document-visibility loss deliverable even when key events overflow.
    deferred_control: Vec<NormalInputEvent>,
    overflowed: bool,
}

/// Bounded shared input-edge queue. Browser DOM listeners push into one clone
/// and the app Input system drains the same queue in strict FIFO order.
///
/// The key FIFO is bounded by [`NORMAL_INPUT_QUEUE_CAPACITY`]. Key overflow is
/// explicit (never silently unbounded): the dropped edge is reported as a
/// non-fatal input diagnostic and the runtime reconciles fail-closed.
/// Focus/visibility transitions are never dropped: if the FIFO is full they
/// are retained in a bounded latest-state tail (at most two coalesced
/// entries) and drained after the FIFO in arrival order.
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

    fn is_control_event(event: &NormalInputEvent) -> bool {
        matches!(
            event,
            NormalInputEvent::Focus { .. } | NormalInputEvent::Visibility { .. }
        )
    }

    fn same_control_kind(a: &NormalInputEvent, b: &NormalInputEvent) -> bool {
        matches!(
            (a, b),
            (
                NormalInputEvent::Focus { .. },
                NormalInputEvent::Focus { .. }
            ) | (
                NormalInputEvent::Visibility { .. },
                NormalInputEvent::Visibility { .. }
            )
        )
    }

    /// Push one edge.
    ///
    /// * Key edges beyond the FIFO capacity are rejected (returns `false`) and
    ///   latch the overflow flag so the runtime reconciles fail-closed.
    /// * Focus/Visibility edges return `true` and are never dropped: when the
    ///   FIFO is full they are coalesced into the bounded latest-state tail
    ///   (latest value per kind, preserving latest arrival order).
    pub fn push(&self, event: NormalInputEvent) -> bool {
        match self.inner.lock() {
            Ok(mut inner) => {
                if inner.events.len() < NORMAL_INPUT_QUEUE_CAPACITY {
                    inner.events.push_back(event);
                    true
                } else if Self::is_control_event(&event) {
                    inner
                        .deferred_control
                        .retain(|existing| !Self::same_control_kind(existing, &event));
                    inner.deferred_control.push(event);
                    true
                } else {
                    inner.overflowed = true;
                    false
                }
            }
            Err(_) => false,
        }
    }

    /// Drain queued edges in order (FIFO key events followed by any coalesced
    /// latest focus/visibility events) and take/reset the overflow latch. A
    /// poisoned lock returns an empty batch plus the overflow latch so the
    /// runtime can latch a typed fault without panicking.
    pub fn drain(&self) -> (Vec<NormalInputEvent>, bool) {
        match self.inner.lock() {
            Ok(mut inner) => {
                let overflowed = core::mem::take(&mut inner.overflowed);
                let mut events: Vec<NormalInputEvent> = inner.events.drain(..).collect();
                events.append(&mut inner.deferred_control);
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
    pub fn deferred_control_len(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| inner.deferred_control.len())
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
    PickNormalOfferCard,
    SkipNormalOffer,
    PauseResume,
}

impl NormalUiAction {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::PickOpeningCard => "pick opening card",
            Self::PickNormalOfferCard => "pick normal offer card",
            Self::SkipNormalOffer => "skip normal offer",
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
    NormalOfferFactsMissing {
        snapshot: PresentSnapshotId,
    },
    NormalOfferUiMismatch {
        snapshot: PresentSnapshotId,
    },
    NormalOfferSelectionRejected(NormalOfferSelectionError),
    NormalOfferRejected(NormalOfferSelectionRejection),
    NormalOfferCommandPending {
        revision: u64,
        command_id: CommandId,
        action: &'static str,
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
    OpeningSelectionRequired {
        action: NormalUiAction,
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
            Self::NormalOfferFactsMissing { .. } => "NORMAL_OFFER_FACTS_MISSING",
            Self::NormalOfferUiMismatch { .. } => "NORMAL_OFFER_UI_MISMATCH",
            Self::NormalOfferSelectionRejected(_) => "NORMAL_OFFER_SELECTION_REJECTED",
            Self::NormalOfferRejected(_) => "NORMAL_OFFER_REJECTED",
            Self::NormalOfferCommandPending { .. } => "NORMAL_OFFER_COMMAND_PENDING",
            Self::PresentedMetaMissing { .. } => "NORMAL_PRESENTED_META_MISSING",
            Self::CommandIdExhausted => "NORMAL_COMMAND_ID_EXHAUSTED",
            Self::UiRevisionInvalid { .. } => "NORMAL_UI_REVISION_INVALID",
            Self::InvalidMovement(_) => "NORMAL_INVALID_MOVEMENT",
            Self::Adapter(_) => "NORMAL_ADAPTER_ERROR",
            Self::Renderer { .. } => "NORMAL_RENDERER_ERROR",
            Self::RendererOutOfSync { .. } => "NORMAL_RENDERER_OUT_OF_SYNC",
            Self::InputQueueOverflow { .. } => "NORMAL_INPUT_QUEUE_OVERFLOW",
            Self::OpeningSelectionRequired { .. } => "NORMAL_OPENING_SELECTION_REQUIRED",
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
                | Self::NormalOfferFactsMissing { .. }
                | Self::NormalOfferUiMismatch { .. }
                | Self::NormalOfferSelectionRejected(_)
                | Self::NormalOfferRejected(_)
                | Self::NormalOfferCommandPending { .. }
                | Self::CommandIdExhausted
                | Self::UiRevisionInvalid { .. }
                | Self::InvalidMovement(_)
                | Self::Input(_)
                | Self::PresentationQueueFull { .. }
                | Self::InputQueueOverflow { .. }
                | Self::OpeningSelectionRequired { .. }
                | Self::Session(NormalSessionError::Advance(SimError::FrameTime(_)))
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
            Self::NormalOfferFactsMissing { snapshot } => write!(
                f,
                "no paired sealed Normal offer sidecar exists for accepted snapshot {snapshot:?}"
            ),
            Self::NormalOfferUiMismatch { snapshot } => write!(
                f,
                "accepted Normal offer UI does not exactly match its sealed same-publication sidecar for snapshot {snapshot:?}"
            ),
            Self::NormalOfferSelectionRejected(error) => {
                write!(f, "Normal offer card selection was rejected: {error}")
            }
            Self::NormalOfferRejected(error) => {
                write!(
                    f,
                    "Normal offer intent was rejected against current authority: {error}"
                )
            }
            Self::NormalOfferCommandPending {
                revision,
                command_id,
                action,
            } => write!(
                f,
                "a Normal offer {action} (command id {}) is already pending for ui revision {revision}; no duplicate command was enqueued",
                command_id.get()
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
            Self::OpeningSelectionRequired { action } => write!(
                f,
                "{action} is unavailable until the opening hand selection is known"
            ),
        }
    }
}

impl std::error::Error for NormalRuntimeError {}

/// Whether a runtime window error is the host's recoverable frame-time
/// validation (`HostFrameAccumulator::begin_frame` rejects non-finite/negative
/// seconds before any tick or authority change). The session window contract
/// keeps the host accumulator, tick, authority and any already admitted input
/// cohort unchanged in this case, so it is a visible typed non-fatal
/// diagnostic and a later valid window executes the committed input once.
/// Every other session/advance/authority/tick error remains fatal.
pub(crate) fn is_recoverable_frame_time(error: &NormalRuntimeError) -> bool {
    matches!(
        error,
        NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(_)))
    )
}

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
    /// Immutable same-publication checked Normal offer (`frame` + same-view
    /// facts/status) for an embedded or legally inherited Normal level-2 offer;
    /// `None` for every non-offer frame.
    normal_offer: Option<NormalOfferPresentation>,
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
    NormalOffer {
        accepted: AcceptedUi,
        presentation: Box<NormalOfferPresentation>,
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
            Self::NormalOffer { .. } => UiScreenClass::NormalOffer,
            Self::Dead => UiScreenClass::Death,
        }
    }
}

#[derive(Clone, Debug)]
struct InputState {
    held: HeldDirectionState,
    last_dispatched_vector: (i32, i32),
    held_dirty: bool,
    /// Set when an input-queue overflow occurred while no current playing HUD
    /// was accepted (for example during the opening hand). The fail-closed
    /// canonical Stop is deferred until a current playing HUD is accepted; it
    /// is never turned into a synthetic pause or a stale/negative revision.
    overflow_stop_required: bool,
    focus_observed: Option<bool>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            held: HeldDirectionState::new(),
            last_dispatched_vector: (0, 0),
            held_dirty: false,
            overflow_stop_required: false,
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
    OpeningFirstPick {
        cards: Vec<(OpeningSkill, u8)>,
    },
    UnsupportedOpeningOffer,
    /// The bounded Normal level-2 offer (immutable hand/epoch owned by
    /// authority, carried by the checked `UiScreen::NormalOffer` semantic).
    /// Never interpreted as an opening first hand.
    NormalLevelUp,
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
                LevelUpOffer::NormalLevelUp => AuthorityModal::NormalLevelUp,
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
            UiScreenSemanticView::NormalOffer(_) => {
                matches!(self.modal, AuthorityModal::NormalLevelUp)
            }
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

/// Numeric semantic appearance mapping for the three closed primary opening
/// projectile skills, built from the host's own exported visual constants.
pub const fn normal_projectile_appearance() -> ClassicLiveProjectileAppearance {
    ClassicLiveProjectileAppearance::new(
        d2s_host::FIRE_BOLT_PROJECTILE_VISUAL_ID.get(),
        d2s_host::NORMAL_PROJECTILE_VARIANT,
        d2s_host::CHARGED_BOLT_PROJECTILE_VISUAL_ID.get(),
        d2s_host::NORMAL_PROJECTILE_VARIANT,
        d2s_host::ICE_BOLT_PROJECTILE_VISUAL_ID.get(),
        d2s_host::NORMAL_PROJECTILE_VARIANT,
    )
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
    pub fn held_raw_vector_for_test(&self) -> (i32, i32) {
        self.input.held.raw_vector()
    }

    #[cfg(test)]
    pub fn held_canonical_move_input_for_test(&self) -> Result<NormalMoveInput, MovementError> {
        self.input.held.canonical_move_input()
    }

    #[cfg(test)]
    pub fn overflow_stop_required_for_test(&self) -> bool {
        self.input.overflow_stop_required
    }

    #[cfg(test)]
    pub fn held_dirty_for_test(&self) -> bool {
        self.input.held_dirty
    }

    #[cfg(test)]
    pub fn session_draws_for_test(&self) -> u64 {
        self.session.view().gameplay_draws()
    }

    #[cfg(test)]
    pub fn rng_snapshots_for_test(&self) -> [d2s_sim::StreamSnapshot; 3] {
        self.session.view().rng_snapshots()
    }

    #[cfg(test)]
    pub fn visible_for_test(&self) -> bool {
        self.visible
    }

    #[cfg(test)]
    pub fn resume_after_hidden_for_test(&self) -> bool {
        self.resume_after_hidden
    }

    /// Read-only accepted immutable Normal level-2 offer presentation (checked
    /// DTO frame plus same-publication facts), only when the adapter-accepted
    /// UI is `NormalOffer` exactly matching its sealed app sidecar.
    pub fn accepted_normal_offer_presentation(&self) -> Option<&NormalOfferPresentation> {
        let status = self.adapter_shared.snapshot();
        let snapshot = status.accepted_snapshot?;
        let ui = status.last_ui?;
        let UiScreenSemanticView::NormalOffer(offer) = ui.semantic? else {
            return None;
        };
        let presentation = self.presented.get(&snapshot)?.normal_offer.as_ref()?;
        (presentation.frame() == offer.frame().as_ref()
            && presentation.frame().identity().ui_revision() == ui.revision)
            .then_some(presentation)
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
        let opening = step.opening_offer().clone();
        // Keep the current-bound sealed offer when this frame embeds it; a
        // legal delta.ui None / exact inherited keyframe for the unchanged
        // hand carries no new identity, so retain the previously accepted
        // same-hand presentation instead of fabricating revision/epoch.
        let sealed_normal_offer = step
            .sealed_normal_offer()
            .map(|sealed| sealed.presentation().clone());
        let normal_offer = match (&opening, sealed_normal_offer) {
            (NormalOpeningOfferFacts::NormalLevelUp, Some(presentation)) => Some(presentation),
            (NormalOpeningOfferFacts::NormalLevelUp, None) => {
                // Regular delta.ui None / inherited keyframe: the sealed step
                // exposes no new identity because the cursor keeps the last
                // complete accepted UI Arc unchanged. Retain the matching
                // previously published complete NormalOffer presentation (in
                // FIFO order that is the complete UI the delta preserves; a
                // drained runtime's last published meta is the accepted one)
                // rather than fabricating an epoch/identity/revision.
                Some(
                    self.presented
                        .values()
                        .rev()
                        .find_map(|meta| meta.normal_offer.clone())
                        .ok_or(NormalRuntimeError::NormalOfferFactsMissing { snapshot })?,
                )
            }
            (_, None) => None,
            (_, Some(_)) => {
                return Err(NormalRuntimeError::NormalOfferUiMismatch { snapshot });
            }
        };
        self.try_push_pair(step, motion)?;
        self.presented.insert(
            snapshot,
            PresentedMeta {
                tick_raw: step.tick().0,
                opening,
                normal_offer,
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
                        NormalUiAction::PickOpeningCard
                        | NormalUiAction::PickNormalOfferCard
                        | NormalUiAction::SkipNormalOffer => Err(self.input_error(
                            NormalRuntimeError::CurrentScreenUnavailable {
                                action,
                                screen: UiScreenClass::Hud,
                            },
                        )),
                    };
                }
                // The very first tick-0 HUD has no selected skill yet. A pause
                // before the opening selection would create a legal-looking
                // Paused screen that is not ready; reject it as a bounded
                // typed action until the selected opening skill is known.
                if action == NormalUiAction::PauseResume && !authority.selected_skill_known {
                    return Err(
                        self.input_error(NormalRuntimeError::OpeningSelectionRequired { action })
                    );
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
                    // The bounded Normal level-2 offer is a distinct semantic
                    // screen and is never accepted through the opening bridge.
                    AuthorityModal::NormalLevelUp => {
                        return Err(self.input_error(NormalRuntimeError::NormalOfferUiMismatch {
                            snapshot: accepted.snapshot,
                        }));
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
            UiScreenSemanticView::NormalOffer(offer) => {
                if !matches!(authority.modal, AuthorityModal::NormalLevelUp) {
                    return Err(deferred(self));
                }
                let Some(meta) = self.presented.get(&accepted.snapshot).cloned() else {
                    return Err(self.input_error(NormalRuntimeError::PresentedMetaMissing {
                        snapshot: accepted.snapshot,
                    }));
                };
                match &meta.opening {
                    NormalOpeningOfferFacts::NormalLevelUp => {}
                    NormalOpeningOfferFacts::NotDisplayed => {
                        return Err(self.input_error(
                            NormalRuntimeError::NormalOfferFactsMissing {
                                snapshot: accepted.snapshot,
                            },
                        ));
                    }
                    _ => {
                        return Err(self.input_error(NormalRuntimeError::NormalOfferUiMismatch {
                            snapshot: accepted.snapshot,
                        }));
                    }
                }
                let Some(presentation) = meta.normal_offer else {
                    return Err(
                        self.input_error(NormalRuntimeError::NormalOfferFactsMissing {
                            snapshot: accepted.snapshot,
                        }),
                    );
                };
                if presentation.frame() != offer.frame().as_ref()
                    || presentation.frame().identity().ui_revision() != accepted.revision
                    || presentation.frame().identity().session().get()
                        != self.session.view().session_id().get()
                    || presentation.frame().identity().generation().get()
                        != self.session.view().generation_id().get()
                {
                    return Err(self.input_error(NormalRuntimeError::NormalOfferUiMismatch {
                        snapshot: accepted.snapshot,
                    }));
                }
                Ok(InputBoundary::NormalOffer {
                    accepted,
                    presentation: Box::new(presentation),
                })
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
                if is_recoverable_frame_time(&error) {
                    // Recoverable frame-time validation: authority, the host
                    // accumulator, committed input and publication are
                    // unchanged; publish a bounded typed diagnostic and keep
                    // the runtime alive for a valid retry window.
                    self.visible_error = Some(error.clone());
                    return Err(error);
                }
                // Genuine session/tick/authority/input-admission or
                // presentation failures remain fatal.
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
        if self
            .visible_error
            .as_ref()
            .is_some_and(is_recoverable_frame_time)
        {
            // A valid retry window succeeded; the recovered frame-time
            // diagnostic is no longer active.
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
        // The mandatory post-hidden resume requirement stays pending until
        // the zero-second resume window actually SUCCEEDS. A typed
        // PresentationQueueFull backpressure or any error (including the
        // recoverable FrameTime validation) must not consume it, otherwise
        // the next visible attempt would feed ordinary elapsed time and could
        // advance authority/readiness without the mandatory zero window.
        let resume_pending = self.resume_after_hidden;
        let seconds = if resume_pending { 0.0 } else { frame_seconds };
        let report = self.execute_window(seconds)?;
        if resume_pending {
            self.resume_after_hidden = false;
        }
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
                // Keep a still-pending fail-closed overflow Stop diagnostic
                // visible until that deferred Stop is actually reconciled; an
                // ordinary later valid action clears it once no overflow Stop
                // is pending.
                if !self.input.overflow_stop_required {
                    self.visible_error = None;
                }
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
        if !self.input.held_dirty && !self.input.overflow_stop_required {
            return Ok(());
        }
        if self.fault.is_some() {
            return Ok(());
        }
        let new_vector = self.input.held.raw_vector();
        if !self.input.overflow_stop_required && new_vector == self.input.last_dispatched_vector {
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
        if self.input.overflow_stop_required {
            match self.enqueue_fail_closed_stop(&accepted) {
                Ok(()) => {
                    self.input.last_dispatched_vector = (0, 0);
                    self.input.overflow_stop_required = false;
                    // Preserve an explicit later direction press made after
                    // overflow while the HUD was not yet accepted; it is
                    // dispatched on the following reconciliation.
                    self.input.held_dirty = !self.input.held.is_empty();
                }
                Err(()) => {
                    self.input.held_dirty = true;
                }
            }
            // The overflow diagnostic stays published until a later ordinary
            // input dispatch succeeds; the Stop dispatch cannot clear it.
            self.visible_error = Some(NormalRuntimeError::InputQueueOverflow {
                capacity: NORMAL_INPUT_QUEUE_CAPACITY,
            });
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
        let action = match self.accepted_ui() {
            Some(accepted) if accepted.semantic.class() == UiScreenClass::NormalOffer => {
                NormalUiAction::PickNormalOfferCard
            }
            _ => NormalUiAction::PickOpeningCard,
        };
        let boundary = self.classify_input_boundary(action)?;
        match boundary {
            InputBoundary::OpeningFirstPick { accepted, choices } => {
                self.handle_opening_pick(&accepted, &choices, requested_index)
            }
            InputBoundary::NormalOffer {
                accepted,
                presentation,
            } => {
                let offered = presentation.frame().offers().len();
                let position_raw = u8::try_from(requested_index).map_err(|_| {
                    self.input_error(NormalRuntimeError::ChoiceUnavailable {
                        requested: requested_index,
                        offered,
                    })
                })?;
                let position = NormalOfferPosition::try_new(position_raw).map_err(|_| {
                    self.input_error(NormalRuntimeError::ChoiceUnavailable {
                        requested: requested_index,
                        offered,
                    })
                })?;
                self.submit_normal_offer_pick(&accepted, &presentation, position)
            }
            InputBoundary::UnsupportedOpeningOffer => {
                Err(self.input_error(NormalRuntimeError::UnsupportedOpeningOffer))
            }
            other => Err(
                self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                    action,
                    screen: other.screen(),
                }),
            ),
        }
    }

    fn handle_opening_pick(
        &mut self,
        accepted: &AcceptedUi,
        choices: &NormalOpeningChoiceFacts,
        requested_index: usize,
    ) -> Result<(), NormalRuntimeError> {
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
            accepted,
            NormalCommandAction::PickOpeningCard {
                skill: choice.skill(),
            },
        )
    }

    /// Submit a typed Normal level-2 offer card pick by exact immutable card
    /// position (view-only focus/click does not pick). Checked DTO selection
    /// intent + host guard revalidate against current authority before the
    /// existing canonical `PickNormalLevelUpCard` is queued through the
    /// ordered receiver; unsupported/stale/mismatched input mutates nothing.
    pub fn handle_normal_offer_pick(
        &mut self,
        position: NormalOfferPosition,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if !self.visible {
            return Ok(());
        }
        let boundary = self.classify_input_boundary(NormalUiAction::PickNormalOfferCard)?;
        match boundary {
            InputBoundary::NormalOffer {
                accepted,
                presentation,
            } => self.submit_normal_offer_pick(&accepted, &presentation, position),
            other => Err(
                self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                    action: NormalUiAction::PickNormalOfferCard,
                    screen: other.screen(),
                }),
            ),
        }
    }

    /// Submit an explicit typed `NormalOfferSelectionIntent` (epoch, position,
    /// exact canonical card key and expected UI revision) through the checked
    /// host guard. Stale epoch/UI revision/card key and unsupported cards are
    /// rejected typed before any command id or queue entry.
    pub fn handle_normal_offer_pick_intent(
        &mut self,
        intent: NormalOfferSelectionIntent,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if !self.visible {
            return Ok(());
        }
        let boundary = self.classify_input_boundary(NormalUiAction::PickNormalOfferCard)?;
        match boundary {
            InputBoundary::NormalOffer {
                accepted,
                presentation,
            } => self.submit_normal_offer_pick_intent(&accepted, &presentation, &intent),
            other => Err(
                self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                    action: NormalUiAction::PickNormalOfferCard,
                    screen: other.screen(),
                }),
            ),
        }
    }

    fn submit_normal_offer_pick(
        &mut self,
        accepted: &AcceptedUi,
        presentation: &NormalOfferPresentation,
        position: NormalOfferPosition,
    ) -> Result<(), NormalRuntimeError> {
        let frame = presentation.frame();
        let offered = frame.offers().len();
        if position.index() >= offered {
            return Err(self.input_error(NormalRuntimeError::ChoiceUnavailable {
                requested: position.index(),
                offered,
            }));
        }
        let key: NormalOfferCardKey = frame.card(position).key();
        let intent: NormalOfferSelectionIntent =
            frame.selection_intent(position, key).map_err(|error| {
                self.input_error(NormalRuntimeError::NormalOfferSelectionRejected(error))
            })?;
        self.submit_normal_offer_pick_intent(accepted, presentation, &intent)
    }

    fn submit_normal_offer_pick_intent(
        &mut self,
        accepted: &AcceptedUi,
        presentation: &NormalOfferPresentation,
        intent: &NormalOfferSelectionIntent,
    ) -> Result<(), NormalRuntimeError> {
        let validated = {
            let view = self.session.view();
            presentation.validate_pick_intent(intent, &view)
        };
        let request = match validated {
            Ok(request) => request,
            Err(rejection) => {
                return Err(self.input_error(NormalRuntimeError::NormalOfferRejected(rejection)));
            }
        };
        if request.expected_ui_revision().get() != accepted.revision {
            return Err(self.input_error(NormalRuntimeError::NormalOfferUiMismatch {
                snapshot: accepted.snapshot,
            }));
        }
        let revision = request.expected_ui_revision();
        let pending = self
            .session
            .pending_inputs()
            .find(|input| {
                matches!(
                    input.action,
                    NormalCommandAction::PickNormalLevelUpCard { .. }
                ) && input.expected_ui_revision == Some(revision)
            })
            .map(|input| input.command_id);
        if let Some(command_id) = pending {
            return Err(
                self.input_error(NormalRuntimeError::NormalOfferCommandPending {
                    revision: revision.get(),
                    command_id,
                    action: "pick",
                }),
            );
        }
        let command_id = self.allocate_command_id()?;
        let input = request.to_command_input(command_id);
        match self.session.enqueue_input(input) {
            Ok(()) => {
                if !self.input.overflow_stop_required {
                    self.visible_error = None;
                }
                Ok(())
            }
            Err(error) => Err(self.input_error(NormalRuntimeError::Input(error))),
        }
    }

    /// Submit the checked Normal level-2 offer skip for the currently accepted
    /// epoch/UI revision. Only the authoritative per-run skip counter is used;
    /// reroll/banish have no authority command and are never guessed.
    pub fn handle_normal_offer_skip(&mut self) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if !self.visible {
            return Ok(());
        }
        let boundary = self.classify_input_boundary(NormalUiAction::SkipNormalOffer)?;
        match boundary {
            InputBoundary::NormalOffer {
                accepted,
                presentation,
            } => {
                let intent =
                    NormalOfferSkipIntent::new(presentation.frame().epoch(), accepted.revision)
                        .map_err(|error| {
                            self.input_error(NormalRuntimeError::NormalOfferSelectionRejected(
                                error,
                            ))
                        })?;
                self.submit_normal_offer_skip(&accepted, &presentation, &intent)
            }
            other => Err(
                self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                    action: NormalUiAction::SkipNormalOffer,
                    screen: other.screen(),
                }),
            ),
        }
    }

    /// Submit an explicit typed skip intent through the same checked host
    /// guard (displayed epoch + UI revision + authoritative skip counter).
    pub fn handle_normal_offer_skip_intent(
        &mut self,
        intent: NormalOfferSkipIntent,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if !self.visible {
            return Ok(());
        }
        let boundary = self.classify_input_boundary(NormalUiAction::SkipNormalOffer)?;
        match boundary {
            InputBoundary::NormalOffer {
                accepted,
                presentation,
            } => self.submit_normal_offer_skip(&accepted, &presentation, &intent),
            other => Err(
                self.input_error(NormalRuntimeError::CurrentScreenUnavailable {
                    action: NormalUiAction::SkipNormalOffer,
                    screen: other.screen(),
                }),
            ),
        }
    }

    fn submit_normal_offer_skip(
        &mut self,
        accepted: &AcceptedUi,
        presentation: &NormalOfferPresentation,
        intent: &NormalOfferSkipIntent,
    ) -> Result<(), NormalRuntimeError> {
        let validated = {
            let view = self.session.view();
            presentation.validate_skip_intent(intent, &view)
        };
        let request = match validated {
            Ok(request) => request,
            Err(rejection) => {
                return Err(self.input_error(NormalRuntimeError::NormalOfferRejected(rejection)));
            }
        };
        if request.expected_ui_revision().get() != accepted.revision {
            return Err(self.input_error(NormalRuntimeError::NormalOfferUiMismatch {
                snapshot: accepted.snapshot,
            }));
        }
        let revision = request.expected_ui_revision();
        let pending = self
            .session
            .pending_inputs()
            .find(|input| {
                matches!(input.action, NormalCommandAction::SkipNormalLevelUp { .. })
                    && input.expected_ui_revision == Some(revision)
            })
            .map(|input| input.command_id);
        if let Some(command_id) = pending {
            return Err(
                self.input_error(NormalRuntimeError::NormalOfferCommandPending {
                    revision: revision.get(),
                    command_id,
                    action: "skip",
                }),
            );
        }
        let command_id = self.allocate_command_id()?;
        let input = request.to_command_input(command_id);
        match self.session.enqueue_input(input) {
            Ok(()) => {
                if !self.input.overflow_stop_required {
                    self.visible_error = None;
                }
                Ok(())
            }
            Err(error) => Err(self.input_error(NormalRuntimeError::Input(error))),
        }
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

    /// Process one drained browser input batch in strict order and, when the
    /// bounded queue overflowed, reconcile fail-closed afterwards.
    ///
    /// Supported overflow semantics: queue overflow means the dropped tail
    /// may contain a key release (for example `keyup KeyD` after filling the
    /// queue with `keydown KeyD`). Retained direction-key edges therefore
    /// cannot be trusted as intentional new movement; they are discarded
    /// (never enqueued as a Move command), while every retained Focus,
    /// Visibility and non-movement key event (opening-card pick, Escape) is
    /// still applied in arrival order. After the retained events, the runtime
    /// always queues one canonical `Stop` through the accepted current HUD
    /// revision regardless of previous held state. If the accepted UI is not
    /// a current playing HUD (for example the opening hand), the fail-closed
    /// Stop stays deferred as bounded dirty state and is queued once a current
    /// HUD is accepted; no pause is synthesized. An explicit later valid key
    /// press processed after this batch is handled normally with a fresh
    /// command id.
    pub fn process_input_batch(
        &mut self,
        events: Vec<NormalInputEvent>,
        overflowed: bool,
        actual_visibility: Option<bool>,
    ) {
        for event in events {
            match event {
                NormalInputEvent::Key { key, pressed } => {
                    if overflowed && key.dir_key().is_some() {
                        // Unsafe affected movement cohort: discard direction
                        // edges so a lost release cannot leave stale motion.
                        continue;
                    }
                    // Input faults are bounded non-fatal diagnostics handled
                    // inside the runtime; a fatal runtime error stays latched.
                    let _ = self.handle_key_event(key, pressed);
                }
                NormalInputEvent::Focus { focused } => self.observe_focus(focused),
                NormalInputEvent::Visibility { visible } => {
                    // When a host visibility probe exists it is the truthful
                    // document state: queued events are advisory only and can
                    // never contradict the actual document visibility.
                    let effective = actual_visibility.unwrap_or(visible);
                    self.observe_visibility(effective);
                }
            }
        }
        if let Some(actual) = actual_visibility {
            // Handle a lost visibility event or a stale queued value.
            self.observe_visibility(actual);
        }
        if overflowed {
            self.reconcile_input_overflow();
        }
    }

    /// Reconcile after a bounded browser input-queue overflow: held direction
    /// state is cleared and a canonical Stop is queued at the accepted latest
    /// UI revision when available, or retained as bounded deferred state when
    /// the accepted UI is not a current playing HUD. The overflow diagnostic
    /// is published last so a successful Stop dispatch cannot silently clear
    /// it. Non-fatal.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn note_input_overflow(&mut self) {
        self.reconcile_input_overflow();
    }

    /// Queue the canonical Stop through `accepted` when not already pending
    /// for the same accepted UI revision. Unlike ordinary release handling
    /// this deliberately queues a Stop even when no direction was previously
    /// dispatched, because an overflow may have hidden presses/releases.
    fn enqueue_fail_closed_stop(&mut self, accepted: &AcceptedUi) -> Result<(), ()> {
        let revision = UiRevision::new(accepted.revision).map_err(|_| ())?;
        let stop_pending = self.session.pending_inputs().any(|input| {
            matches!(
                input.action,
                NormalCommandAction::Move(NormalMoveInput::Stop)
            ) && input.expected_ui_revision == Some(revision)
        });
        if stop_pending {
            return Ok(());
        }
        self.dispatch_action(accepted, NormalCommandAction::Move(NormalMoveInput::Stop))
            .map_err(|_| ())
    }

    fn reconcile_input_overflow(&mut self) {
        if self.fault.is_some() {
            return;
        }
        let overflow_error = NormalRuntimeError::InputQueueOverflow {
            capacity: NORMAL_INPUT_QUEUE_CAPACITY,
        };
        // Any retained movement cohort was discarded; never leave an old held
        // direction or deferred movement vector behind.
        self.input.held.clear();
        let stop_outcome = if self.ensure_queues_healthy().is_err() {
            Err(())
        } else {
            match self.classify_input_boundary(NormalUiAction::Move) {
                Ok(InputBoundary::Hud { accepted }) => self.enqueue_fail_closed_stop(&accepted),
                Ok(_) | Err(_) => Err(()),
            }
        };
        match stop_outcome {
            Ok(()) => {
                self.input.last_dispatched_vector = (0, 0);
                self.input.held_dirty = false;
                self.input.overflow_stop_required = false;
            }
            Err(()) => {
                // Deferred (no accepted UI, opening hand, stale revision,
                // paused, dead or input-queue rejection): retain bounded
                // fail-closed dirty state; never fake a pause or emit a stale
                // /negative revision.
                self.input.held_dirty = true;
                self.input.overflow_stop_required = true;
            }
        }
        // Always publish the overflow diagnostic last so the successful Stop
        // dispatch cannot erase it while the overflow condition is active.
        self.visible_error = Some(overflow_error);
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
                        let screen_ready = semantic_supports_ready_with_sidecar(
                            &semantic,
                            presented_meta.as_ref().map(|meta| &meta.opening),
                            presented_meta
                                .as_ref()
                                .and_then(|meta| meta.normal_offer.as_ref()),
                            ui.revision,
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
                                if authority.selected_skill_known {
                                    body = format!(
                                        "PAUSED tick={presented_tick} ui_rev={} (no ticks advance; press Escape to resume)",
                                        ui.revision
                                    );
                                } else {
                                    body = format!(
                                        "PAUSED tick={presented_tick} ui_rev={} (no ticks advance; opening selection not yet known; not ready; press Escape to resume)",
                                        ui.revision
                                    );
                                }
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
                                    NormalOpeningOfferFacts::NormalLevelUp => {
                                        let fault =
                                            NormalRuntimeError::NormalOfferUiMismatch { snapshot };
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
                            UiScreenSemanticView::NormalOffer(offer) => match &presented_meta {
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
                                Some(meta) => {
                                    let matched = match (&meta.opening, &meta.normal_offer) {
                                        (
                                            NormalOpeningOfferFacts::NormalLevelUp,
                                            Some(presentation),
                                        ) if presentation.frame() == offer.frame().as_ref()
                                            && presentation.frame().identity().ui_revision()
                                                == ui.revision =>
                                        {
                                            Some(presentation)
                                        }
                                        _ => None,
                                    };
                                    if matched.is_some() {
                                        let raw = normal_offer_hud_text(
                                            offer.frame().as_ref(),
                                            meta.tick_raw,
                                            ui.revision,
                                        );
                                        body = browser_diagnostic_with_limit(
                                            &raw,
                                            MAX_NORMAL_HUD_TEXT_CHARS,
                                        );
                                    } else {
                                        let fault = if matches!(
                                            meta.opening,
                                            NormalOpeningOfferFacts::NotDisplayed
                                        ) {
                                            NormalRuntimeError::NormalOfferFactsMissing { snapshot }
                                        } else {
                                            NormalRuntimeError::NormalOfferUiMismatch { snapshot }
                                        };
                                        error_code = Some(fault.code());
                                        let safe = browser_diagnostic_with_limit(
                                            &format!("{}: {fault}", fault.code()),
                                            MAX_NORMAL_HUD_TEXT_CHARS,
                                        );
                                        self.set_fault(fault);
                                        body = format!("ERROR {safe}");
                                    }
                                }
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
                && self.visible
                && !self.resume_after_hidden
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
    semantic_supports_ready_with_sidecar(semantic, opening, None, 0, authority)
}

/// Readiness with the paired app sidecar for Normal offers. Existing HUD /
/// opening / pause / death screens ignore the sidecar arguments (the legacy
/// wrapper above preserves their exact behavior); a `NormalOffer` is ready
/// only for the current `AuthorityModal::NormalLevelUp`, `NormalLevelUp`
/// opening marker, exact checked frame equality with the sealed sidecar and
/// accepted UI revision agreement.
pub(crate) fn semantic_supports_ready_with_sidecar(
    semantic: &UiScreenSemanticView,
    opening: Option<&NormalOpeningOfferFacts>,
    normal_offer: Option<&NormalOfferPresentation>,
    ui_revision: u64,
    authority: &AuthoritySnapshot,
) -> bool {
    if !authority.matches_semantic(semantic) {
        return false;
    }
    match semantic {
        UiScreenSemanticView::Hud(_) | UiScreenSemanticView::Pause => {
            authority.selected_skill_known
        }
        UiScreenSemanticView::Death => true,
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
        UiScreenSemanticView::NormalOffer(offer) => {
            matches!(opening, Some(NormalOpeningOfferFacts::NormalLevelUp))
                && normal_offer.is_some_and(|presentation| {
                    presentation.frame() == offer.frame().as_ref()
                        && presentation.frame().identity().ui_revision() == ui_revision
                })
                && offer.frame().identity().ui_revision() == ui_revision
        }
        UiScreenSemanticView::MainMenu | UiScreenSemanticView::None => false,
    }
}

/// Bounded browser diagnostic text for the accepted checked Normal offer.
/// Displays exact immutable key/order/rank/support and source-backed text only;
/// unsupported cards are explicit and unsupported source text is never replaced
/// with guessed copy.
fn normal_offer_hud_text(frame: &NormalOfferFrame, tick_raw: u64, ui_revision: u64) -> String {
    let cards = frame
        .offers()
        .iter()
        .map(|card| {
            let (title, description) = match card.content() {
                d2s_client_api::normal_offer::NormalOfferCardContent::SourceBacked(text) => (
                    text.title().text().to_owned(),
                    text.description().text().to_owned(),
                ),
                d2s_client_api::normal_offer::NormalOfferCardContent::Unsupported(reason) => {
                    (format!("source_text_unsupported:{reason:?}"), String::new())
                }
            };
            let support = match card.support() {
                d2s_client_api::normal_offer::NormalOfferCardSupport::Selectable => "selectable",
                d2s_client_api::normal_offer::NormalOfferCardSupport::Unsupported(_) => {
                    "inspect-only"
                }
            };
            // Outward browser diagnostics pass the protocol sanitizer, which
            // redacts `letter:` URI-scheme/path-shaped tokens such as the
            // canonical `skill:`/`passive:` card keys. The immutable key/order
            // identity stays in the checked DTO/presentation accessor; this
            // bounded text shows exact source titles/descriptions, position,
            // ranks and support posture without guessing or relabeling keys.
            format!(
                "[{}] ranks {}->{} {support} title={:?} description={:?}",
                card.position().get() + 1,
                card.ranks().current(),
                card.ranks().target(),
                title,
                description
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "NORMAL LEVEL-UP OFFER tick={tick_raw} ui_rev={ui_revision} epoch={} skip_remaining={} cards=[{cards}]",
        frame.epoch().get(),
        frame.controls().skip_remaining()
    )
}

/// Whether a paired opening-choice/offer/card census can represent a real
/// displayed opening hand. Empty/nil hands are never valid: an empty offer
/// list or empty authoritative card list must not match vacuously.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const fn opening_hand_counts_valid(
    choice_count: usize,
    counterpart_count: usize,
) -> bool {
    choice_count > 0 && counterpart_count > 0 && choice_count == counterpart_count
}

/// Whether paired opening choices exactly match the authoritative LevelUp
/// cards (actual displayed order, index, skill and level). An empty hand or
/// empty authority card list never matches.
pub(crate) fn opening_choices_match_level(
    choices: &NormalOpeningChoiceFacts,
    cards: &[(OpeningSkill, u8)],
) -> bool {
    if !opening_hand_counts_valid(choices.len(), cards.len()) {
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
/// client-api card offers (same non-zero count and canonical title text ids
/// per index). Empty/empty never matches vacuously.
pub(crate) fn opening_choices_match_offers(
    choices: &NormalOpeningChoiceFacts,
    offers: &[CardOfferView],
) -> bool {
    if !opening_hand_counts_valid(choices.len(), offers.len()) {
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
        UiScreenClass::NormalOffer => "normal_offer",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2s_bevy::{CardOfferView, PresentationFrameSource, VisualIdView};
    use d2s_host::opening_skill_description_text_id;
    use d2s_sim::host::{MAX_FRAME_SECONDS, MAX_TICKS_PER_FRAME, TICK_SECONDS};
    use d2s_sim::{FrameTimeError, SimError, StreamSnapshot};

    const TICK: f64 = 1.0 / 30.0;

    struct DirectHarness {
        runtime: NormalRuntime,
        source: PresentationFrameSource,
        motion: d2s_bevy::ClassicLiveMotionSource,
        live: ClassicLiveRuntimeStatus,
    }

    impl DirectHarness {
        fn new() -> Self {
            Self::with_runtime(NormalRuntime::new().expect("fresh Normal runtime"))
        }

        fn with_runtime(mut runtime: NormalRuntime) -> Self {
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

    fn natural_normal_offer_spawns() -> Vec<StagedSpawnRequest> {
        [
            (1u32, 45, -6),
            (2, 45, 6),
            (3, 52, -3),
            (4, 52, 3),
            (5, 60, 0),
        ]
        .into_iter()
        .map(|(id, x, y)| {
            StagedSpawnRequest::new(
                MonsterId::new(id),
                MonsterKind::Fallen1,
                WorldPosition::from_units(x, y).expect("bounded spawn"),
                WorldFacing::WEST,
            )
        })
        .collect()
    }

    use d2s_client_api::normal_offer::{
        NormalOfferCardUnsupported, NormalOfferEpoch, NormalOfferUnsupportedEffect,
    };
    use d2s_host::normal_offer_presentation::{
        NormalOfferSelectionRejection, NormalOfferSkipIntent,
    };

    fn web_normal_offer_spawns() -> Vec<StagedSpawnRequest> {
        natural_normal_offer_spawns()
    }

    fn web_reach_normal_offer(opener: OpeningSkill) -> DirectHarness {
        let runtime = NormalRuntime::new_with_fixture_for_test(
            NormalStagedFixture::pinned_opening(opener, web_normal_offer_spawns()),
        )
        .expect("five-Fallen browser runtime fixture");
        let mut h = DirectHarness::with_runtime(runtime);
        h.advance(0.0).expect("tick 0 window publishes");
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        let mut reached = false;
        for _ in 0..280 {
            h.advance(0.2).expect("bounded browser window");
            if matches!(
                h.runtime.session.view().state(),
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
            ) {
                reached = true;
                break;
            }
        }
        assert!(
            reached,
            "five-Fallen browser fixture reaches the Normal level-2 offer"
        );
        assert!(
            h.runtime.accepted_normal_offer_presentation().is_some(),
            "accepted adapter UI carries the sealed checked Normal offer"
        );
        h
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct WebAuthorityFingerprint {
        state: PlayState,
        tick: d2s_sim::Tick,
        ui_revision: UiRevision,
        rng: [d2s_sim::StreamSnapshot; 3],
        draws: u64,
        action: Option<d2s_sim::ActionState>,
        pending_commands: usize,
        ledger: d2s_sim::CommandLedger,
        position: Option<(i32, i32)>,
    }

    fn web_authority_fingerprint(runtime: &NormalRuntime) -> WebAuthorityFingerprint {
        let view = runtime.session.view();
        WebAuthorityFingerprint {
            state: view.state().clone(),
            tick: view.tick(),
            ui_revision: view.ui_revision(),
            rng: view.rng_snapshots(),
            draws: view.gameplay_draws(),
            action: view.hero().action.clone(),
            pending_commands: view.pending_command_count(),
            ledger: view.command_ledger().clone(),
            position: view.normal().map(|normal| {
                (
                    normal.movement.position().x.raw(),
                    normal.movement.position().y.raw(),
                )
            }),
        }
    }

    fn web_accepted_offer_ui(h: &DirectHarness) -> (PresentSnapshotId, d2s_bevy::UiSnapshotView) {
        let status = h.runtime.adapter_status();
        let snapshot = status.accepted_snapshot.expect("accepted snapshot");
        let ui = status.last_ui.expect("accepted UI");
        (snapshot, ui)
    }

    fn web_positions(frame: &NormalOfferFrame) -> (NormalOfferPosition, NormalOfferPosition) {
        let mut supported = None;
        let mut unsupported = None;
        for position in [
            NormalOfferPosition::FIRST,
            NormalOfferPosition::SECOND,
            NormalOfferPosition::THIRD,
        ] {
            if frame.card(position).selectable() {
                supported = Some(position);
            } else {
                unsupported = Some(position);
            }
        }
        (
            supported.expect("one selectable held Fire/Ice card"),
            unsupported.expect("one unsupported offered card"),
        )
    }

    fn web_source_text(
        card: &d2s_client_api::normal_offer::NormalOfferCard,
    ) -> (&str, &str, &str, &str) {
        let d2s_client_api::normal_offer::NormalOfferCardContent::SourceBacked(text) =
            card.content()
        else {
            panic!("all bounded Normal level-2 cards have source-backed content");
        };
        (
            text.title().text(),
            text.subtitle().text(),
            text.brief().text(),
            text.description().text(),
        )
    }

    fn web_digit_for(position: NormalOfferPosition) -> NormalKey {
        match position.get() {
            0 => NormalKey::Digit1,
            1 => NormalKey::Digit2,
            2 => NormalKey::Digit3,
            other => panic!("unexpected card position {other}"),
        }
    }

    #[test]
    fn web_normal_offer_is_distinct_modal_and_requires_matching_sealed_sidecar() {
        let h = web_reach_normal_offer(OpeningSkill::FireBolt);
        let authority = AuthoritySnapshot::capture(&h.runtime.session);
        assert_eq!(authority.modal, AuthorityModal::NormalLevelUp);
        assert_eq!(authority.state_name, "level_up_normal");
        let (_snapshot, ui) = web_accepted_offer_ui(&h);
        let UiScreenSemanticView::NormalOffer(offer) = ui.semantic.clone().unwrap() else {
            panic!("accepted UI must be the distinct NormalOffer semantic");
        };
        assert!(
            authority.matches_semantic(&UiScreenSemanticView::NormalOffer(offer.clone())),
            "NormalOffer matches the NormalLevelUp modal"
        );
        let empty_opening = UiScreenSemanticView::LevelUp { offers: Vec::new() };
        assert!(
            !authority.matches_semantic(&empty_opening),
            "NormalLevelUp never matches the opening LevelUp semantic"
        );
        assert!(
            !authority.matches_semantic(&UiScreenSemanticView::Hud(d2s_bevy::HudUiView {
                life: 80,
                max_life: 80,
                mana: 35,
                max_mana: 35,
                level: 2,
                experience: 5,
                experience_to_next: 9,
                gold: 0,
                kills: 5,
                elapsed_ticks: 103,
            }))
        );
        let presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted sealed NormalOffer presentation");
        assert_eq!(offer.frame().as_ref(), presentation.frame());
        assert_eq!(presentation.frame().epoch().get(), 1);
        assert_eq!(presentation.frame().offers().len(), 3);
        assert_eq!(
            presentation.frame().opener().card_key().canonical(),
            "skill:fireBolt"
        );
        // Readiness requires both the exact checked sidecar and input revision.
        assert!(semantic_supports_ready_with_sidecar(
            &ui.semantic.clone().unwrap(),
            Some(&NormalOpeningOfferFacts::NormalLevelUp),
            Some(presentation),
            ui.revision,
            &authority,
        ));
        let wrong_revision = semantic_supports_ready_with_sidecar(
            &ui.semantic.clone().unwrap(),
            Some(&NormalOpeningOfferFacts::NormalLevelUp),
            Some(presentation),
            ui.revision + 1,
            &authority,
        );
        assert!(!wrong_revision);
        assert!(
            !semantic_supports_ready_with_sidecar(
                &ui.semantic.clone().unwrap(),
                Some(&NormalOpeningOfferFacts::NormalLevelUp),
                None,
                ui.revision,
                &authority,
            ),
            "a NormalOffer without its sealed same-publication sidecar is never ready"
        );
        assert!(
            !semantic_supports_ready_with_sidecar(
                &empty_opening,
                Some(&NormalOpeningOfferFacts::NormalLevelUp),
                Some(presentation),
                ui.revision,
                &authority,
            ),
            "an empty LevelUp screen is never accepted as a Normal offer"
        );
        assert_eq!(
            ui_screen_dataset_value(UiScreenClass::NormalOffer),
            "normal_offer"
        );
        assert_eq!(ui_screen_dataset_value(UiScreenClass::LevelUp), "levelup");
        assert_ne!(
            ui_screen_dataset_value(UiScreenClass::NormalOffer),
            ui_screen_dataset_value(UiScreenClass::LevelUp)
        );
        // Legacy explicit unsupported non-opening offer remains its own typed
        // diagnostic; it is not the new Normal offer path.
        assert_eq!(
            NormalRuntimeError::UnsupportedOpeningOffer.code(),
            "NORMAL_UNSUPPORTED_OPENING_OFFER"
        );
        assert!(NormalRuntimeError::UnsupportedOpeningOffer.is_non_fatal_input());
        assert!(
            NormalRuntimeError::UnsupportedOpeningOffer
                .to_string()
                .contains("non-opening level-up offer")
        );
    }

    #[test]
    fn web_normal_level_two_offer_publishes_checked_offer_and_supported_pick_is_typed() {
        let mut h = web_reach_normal_offer(OpeningSkill::FireBolt);
        let (accepted, ui) = web_accepted_offer_ui(&h);
        let UiScreenSemanticView::NormalOffer(offer) = ui.semantic.clone().unwrap() else {
            panic!("accepted UI must be NormalOffer");
        };
        let presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted offer presentation")
            .clone();
        assert_eq!(offer.frame().as_ref(), presentation.frame());
        let frame = presentation.frame();
        assert_eq!(frame.identity().snapshot().seq, accepted.seq);
        assert_eq!(frame.identity().session().get(), 1);
        assert_eq!(frame.identity().generation().get(), 0);
        assert_eq!(frame.identity().ui_revision(), ui.revision);
        assert_eq!(frame.opened_tick().get(), frame.identity().tick().get());
        assert_eq!(frame.opener().card_key().canonical(), "skill:fireBolt");
        assert_eq!(frame.controls().skip_remaining(), 2);
        let (supported, unsupported) = web_positions(frame);
        assert_eq!(
            frame.card(supported).key().canonical(),
            "skill:fireBolt",
            "the held Fire opener is the one selectable card"
        );
        assert!(!frame.card(unsupported).selectable());
        let (title, subtitle, brief, description) = web_source_text(frame.card(supported));
        assert_eq!(title, "Fire Bolt");
        assert_eq!(subtitle, "Level 1 to 2");
        assert_eq!(brief, "Level 2");
        assert_eq!(
            description,
            "Fires 1 bolt at the nearest monsters for 25 damage."
        );
        let (_, _, _, unsupported_description) = web_source_text(frame.card(unsupported));
        assert!(!unsupported_description.is_empty());

        // Browser UI model exposes the real NormalOffer diagnostic body, never
        // an opening hand or an invented rank/key; no live scene is active in
        // this direct harness, so readiness stays false.
        let model = h.runtime.ui_model(&h.live);
        assert_eq!(model.screen_class, Some(UiScreenClass::NormalOffer));
        assert_eq!(model.error_code, None);
        assert!(!model.ready);
        assert!(model.hud_text.contains("NORMAL LEVEL-UP OFFER"));
        assert!(model.hud_text.contains("Fire Bolt"));
        assert!(model.hud_text.contains("25 damage"));
        assert!(model.hud_text.contains("epoch=1"));
        assert!(model.hud_text.contains("skip_remaining=2"));
        assert!(model.hud_text.contains("selectable"));
        assert!(model.hud_text.contains("inspect-only"));
        assert!(!model.hud_text.contains("OPENING FIRST HAND"));
        assert!(!model.hud_text.contains("source_text_unsupported"));

        // Read-only display/freeze: no ticks, RNG, draws, UI, accepted snapshot
        // or authority mutation while the modal hand stays open.
        let frozen = web_authority_fingerprint(&h.runtime);
        let frozen_next_id = h.runtime.next_command_id_raw();
        for seconds in [TICK, 0.2] {
            let report = h
                .advance(seconds)
                .expect("frozen modal window")
                .expect("visible frozen window");
            assert_eq!(report.ticks_executed, 0);
            assert_eq!(report.tick, frozen.tick.get());
            assert!(report.published_snapshot.is_none());
            assert_eq!(web_authority_fingerprint(&h.runtime), frozen);
            assert_eq!(h.runtime.adapter_status().accepted_snapshot, Some(accepted));
            assert_eq!(
                h.runtime.accepted_normal_offer_presentation(),
                Some(&presentation)
            );
        }
        assert_eq!(
            h.runtime.handle_key_event(NormalKey::Escape, true),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::PauseResume,
                screen: UiScreenClass::NormalOffer,
            })
        );
        assert_eq!(
            h.runtime.handle_key_event(NormalKey::ArrowRight, true),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::Move,
                screen: UiScreenClass::NormalOffer,
            })
        );
        h.runtime
            .handle_key_event(NormalKey::ArrowRight, false)
            .expect("direction release while modal is inert");
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(web_authority_fingerprint(&h.runtime), frozen);

        // Unsupported offered card is inspect-only: typed rejection with no
        // command id, queue entry, authority or RNG change.
        assert_eq!(
            h.runtime.handle_normal_offer_pick(unsupported),
            Err(NormalRuntimeError::NormalOfferSelectionRejected(
                NormalOfferSelectionError::CardNotSelectable {
                    position: unsupported,
                    key: frame.card(unsupported).key(),
                }
            ))
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id);
        assert_eq!(web_authority_fingerprint(&h.runtime), frozen);

        // Stale epoch / card key / UI revision and skip epoch/UI revision are
        // rejected typed before any canonical command reaches the queue.
        let stale_epoch = NormalOfferSelectionIntent::new(
            NormalOfferEpoch::try_new(frame.epoch().get() + 1).unwrap(),
            supported,
            frame.card(supported).key(),
            ui.revision,
        )
        .unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_pick_intent(stale_epoch),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::StaleEpoch { .. }
                )
            ))
        ));
        let wrong_key = NormalOfferSelectionIntent::new(
            frame.epoch(),
            supported,
            frame.card(unsupported).key(),
            ui.revision,
        )
        .unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_pick_intent(wrong_key),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::CardKeyMismatch { .. }
                )
            ))
        ));
        let stale_revision = NormalOfferSelectionIntent::new(
            frame.epoch(),
            supported,
            frame.card(supported).key(),
            ui.revision + 1,
        )
        .unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_pick_intent(stale_revision),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::UiRevisionMismatch { .. }
                )
            ))
        ));
        let unsupported_intent = NormalOfferSelectionIntent::new(
            frame.epoch(),
            unsupported,
            frame.card(unsupported).key(),
            ui.revision,
        )
        .unwrap();
        assert!(matches!(
            h.runtime
                .handle_normal_offer_pick_intent(unsupported_intent),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::CardNotSelectable { .. }
                )
            ))
        ));
        let stale_skip_epoch = NormalOfferSkipIntent::new(
            NormalOfferEpoch::try_new(frame.epoch().get() + 1).unwrap(),
            ui.revision,
        )
        .unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_skip_intent(stale_skip_epoch),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::StaleEpoch { .. }
                )
            ))
        ));
        let stale_skip_rev = NormalOfferSkipIntent::new(frame.epoch(), ui.revision + 1).unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_skip_intent(stale_skip_rev),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::UiRevisionMismatch { .. }
                )
            ))
        ));
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id);
        assert_eq!(web_authority_fingerprint(&h.runtime), frozen);

        // Valid typed pick (mouse-style FocusCard -> position or raw digit key)
        // enqueues exactly one canonical host action; duplicates don't repeat.
        let cooldown_before = h
            .runtime
            .session
            .view()
            .normal_world()
            .expect("bounded world")
            .skills()
            .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
            .remaining_units();
        let key = web_digit_for(supported);
        h.runtime
            .handle_key_event(key, true)
            .expect("digit key selects supported displayed Fire card");
        let pending = h.runtime.pending_inputs_for_test();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].command_id,
            CommandId::new(frozen_next_id).unwrap()
        );
        assert_eq!(
            pending[0].expected_ui_revision,
            Some(UiRevision::new(ui.revision).unwrap())
        );
        assert_eq!(
            pending[0].action,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: d2s_sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
                index: supported.get(),
                expected_card_key: d2s_sim::normal_offers::OfferCardKey::parse("skill:fireBolt")
                    .unwrap(),
            }
        );
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id + 1);
        assert_eq!(web_authority_fingerprint(&h.runtime), frozen);
        assert_eq!(
            h.runtime.handle_normal_offer_pick(supported),
            Err(NormalRuntimeError::NormalOfferCommandPending {
                revision: ui.revision,
                command_id: CommandId::new(frozen_next_id).unwrap(),
                action: "pick",
            })
        );
        assert_eq!(
            h.runtime.handle_key_event(key, true),
            Err(NormalRuntimeError::NormalOfferCommandPending {
                revision: ui.revision,
                command_id: CommandId::new(frozen_next_id).unwrap(),
                action: "pick",
            })
        );
        h.runtime
            .handle_key_event(key, false)
            .expect("digit release is inert");
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id + 1);

        // Next canonical zero-second window resolves the between-tick pick,
        // keeps tick/RNG/draws/cooldown, upgrades Fire to rank 2 and publishes
        // the new HUD accepted revision.
        let report = h
            .advance(0.0)
            .expect("between-tick NormalOffer pick window")
            .expect("visible pick window");
        assert!(report.had_between_tick);
        assert_eq!(report.ticks_executed, 0);
        assert_eq!(report.tick, frozen.tick.get());
        assert!(report.published_snapshot.is_some());
        let view = h.runtime.session.view();
        assert_eq!(view.tick(), frozen.tick);
        assert_eq!(view.state(), &PlayState::Playing);
        assert!(view.offer_hand().is_none());
        let world = view.normal_world().expect("bounded world");
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before,
            "rank 1->2 preserves the existing cooldown exactly"
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.rng_snapshots(), frozen.rng);
        assert_eq!(view.gameplay_draws(), frozen.draws);
        assert_eq!(
            web_authority_fingerprint(&h.runtime),
            WebAuthorityFingerprint {
                state: PlayState::Playing,
                tick: frozen.tick,
                ui_revision: view.ui_revision(),
                rng: frozen.rng,
                draws: frozen.draws,
                action: view.hero().action.clone(),
                pending_commands: view.pending_command_count(),
                ledger: view.command_ledger().clone(),
                position: view.normal().map(|normal| (
                    normal.movement.position().x.raw(),
                    normal.movement.position().y.raw()
                )),
            }
        );
        assert!(h.runtime.accepted_normal_offer_presentation().is_none());
        let (_, hud_ui) = web_accepted_offer_ui(&h);
        assert!(matches!(
            hud_ui.semantic,
            Some(UiScreenSemanticView::Hud(_))
        ));
        assert_eq!(hud_ui.revision, view.ui_revision().get());
        let post = h.runtime.ui_model(&h.live);
        assert_eq!(post.screen_class, Some(UiScreenClass::Hud));
        assert_eq!(post.error_code, None);
        assert!(h.runtime.fatal_error().is_none());
        // Repeating selection after hand closure is a typed screen reject.
        assert_eq!(
            h.runtime.handle_normal_offer_pick(supported),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::PickNormalOfferCard,
                screen: UiScreenClass::Hud,
            })
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
    }

    #[test]
    fn web_normal_level_two_offer_charged_is_inspect_only_and_valid_skip_resolves() {
        let mut h = web_reach_normal_offer(OpeningSkill::ChargedBolt);
        let (_accepted, ui) = web_accepted_offer_ui(&h);
        let UiScreenSemanticView::NormalOffer(offer) = ui.semantic.clone().unwrap() else {
            panic!("accepted UI must be NormalOffer");
        };
        let presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted offer presentation")
            .clone();
        assert_eq!(offer.frame().as_ref(), presentation.frame());
        let frame = presentation.frame();
        assert_eq!(frame.opener().card_key().canonical(), "skill:chargedBolt");
        for position in [
            NormalOfferPosition::FIRST,
            NormalOfferPosition::SECOND,
            NormalOfferPosition::THIRD,
        ] {
            assert!(
                !frame.card(position).selectable(),
                "Charged Bolt level-2 and all new cards are inspect-only"
            );
        }
        let held_position = frame
            .offers()
            .iter()
            .find(|card| card.key().canonical() == "skill:chargedBolt")
            .map(|card| card.position())
            .expect("held Charged Bolt card is present in the offer");
        let held = frame.card(held_position);
        assert_eq!(held.key().canonical(), "skill:chargedBolt");
        assert_eq!(held.ranks().current(), 1);
        assert_eq!(held.ranks().target(), 2);
        assert_eq!(
            held.support(),
            d2s_client_api::normal_offer::NormalOfferCardSupport::Unsupported(
                NormalOfferCardUnsupported::Catalog(
                    NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                )
            )
        );
        let (title, subtitle, brief, description) = web_source_text(held);
        assert_eq!(title, "Charged Bolt");
        assert_eq!(subtitle, "Level 1 to 2");
        assert_eq!(brief, "Level 2");
        assert_eq!(
            description,
            "Fires 7 sparks of lightning for 12 damage each."
        );
        let model = h.runtime.ui_model(&h.live);
        assert_eq!(model.screen_class, Some(UiScreenClass::NormalOffer));
        assert!(model.hud_text.contains("Charged Bolt"));
        assert!(model.hud_text.contains("inspect-only"));
        assert!(model.hud_text.contains("12 damage each"));
        assert!(!model.hud_text.contains("source_text_unsupported"));
        assert!(!model.hud_text.contains("OPENING FIRST HAND"));
        assert_eq!(model.error_code, None);
        let frozen = web_authority_fingerprint(&h.runtime);
        for position in [
            NormalOfferPosition::FIRST,
            NormalOfferPosition::SECOND,
            NormalOfferPosition::THIRD,
        ] {
            assert_eq!(
                h.runtime.handle_normal_offer_pick(position),
                Err(NormalRuntimeError::NormalOfferSelectionRejected(
                    NormalOfferSelectionError::CardNotSelectable {
                        position,
                        key: frame.card(position).key(),
                    }
                ))
            );
        }
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), 1);
        assert_eq!(web_authority_fingerprint(&h.runtime), frozen);
        // Valid skip via checked skip intent/guard (epoch + accepted UI rev +
        // authoritative runtime counter) queues the canonical SkipCards once.
        h.runtime
            .handle_normal_offer_skip()
            .expect("valid Normal offer skip enqueues");
        let pending = h.runtime.pending_inputs_for_test();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].action,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: d2s_sim::normal_offers::OfferEpoch::try_new(1).unwrap(),
            }
        );
        assert_eq!(
            pending[0].expected_ui_revision,
            Some(UiRevision::new(ui.revision).unwrap())
        );
        assert_eq!(
            h.runtime.handle_normal_offer_skip(),
            Err(NormalRuntimeError::NormalOfferCommandPending {
                revision: ui.revision,
                command_id: CommandId::new(1).unwrap(),
                action: "skip",
            })
        );
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2);
        let cooldown_before = h
            .runtime
            .session
            .view()
            .normal_world()
            .expect("bounded world")
            .skills()
            .cooldown(d2s_sim::skill_casts::SkillKind::ChargedBolt)
            .remaining_units();
        let report = h
            .advance(0.0)
            .expect("between-tick skip window")
            .expect("visible skip window");
        assert!(report.had_between_tick);
        assert_eq!(report.ticks_executed, 0);
        assert_eq!(report.tick, frozen.tick.get());
        assert!(report.published_snapshot.is_some());
        let view = h.runtime.session.view();
        assert_eq!(view.tick(), frozen.tick);
        assert_eq!(view.state(), &PlayState::Playing);
        let world = view.normal_world().expect("bounded world");
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::ChargedBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_ONE),
            "skip never applies or upgrades a card"
        );
        assert_eq!(
            world
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::ChargedBolt)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 1);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.rng_snapshots(), frozen.rng);
        assert_eq!(view.gameplay_draws(), frozen.draws);
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert!(matches!(
            h.runtime
                .adapter_status()
                .last_ui
                .expect("accepted HUD UI")
                .semantic,
            Some(UiScreenSemanticView::Hud(_))
        ));
        assert_eq!(
            h.runtime.handle_normal_offer_skip(),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::SkipNormalOffer,
                screen: UiScreenClass::Hud,
            })
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
    }

    #[test]
    fn web_normal_offer_forced_keyframe_recovery_rebinds_identity_without_authority_mutation() {
        let mut h = web_reach_normal_offer(OpeningSkill::FireBolt);
        assert_eq!(h.runtime.session_tick(), 103);
        let accepted_old = h.runtime.adapter_status().accepted_snapshot.unwrap();
        let presentation_old = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted presentation")
            .clone();
        let before = web_authority_fingerprint(&h.runtime);
        h.runtime.session.request_keyframe();
        assert!(h.runtime.session.keyframe_requested());
        let report = h
            .advance(0.0)
            .expect("forced keyframe recovery window")
            .expect("visible recovery window");
        assert_eq!(report.ticks_executed, 0);
        assert_eq!(report.tick, before.tick.get());
        assert!(report.published_snapshot.is_some());
        let accepted_new = h.runtime.adapter_status().accepted_snapshot.unwrap();
        assert!(accepted_new.seq > accepted_old.seq);
        let ui = h.runtime.adapter_status().last_ui.expect("recovered UI");
        let UiScreenSemanticView::NormalOffer(offer_new) =
            ui.semantic.expect("NormalOffer semantic")
        else {
            panic!("recovered NormalOffer UI");
        };
        let presentation_new = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("recovered presentation")
            .clone();
        assert_eq!(offer_new.frame().as_ref(), presentation_new.frame());
        assert_eq!(
            presentation_new.frame().identity().snapshot().seq,
            accepted_new.seq
        );
        assert_eq!(
            presentation_new.frame().identity().tick(),
            presentation_old.frame().identity().tick()
        );
        assert_eq!(
            presentation_new.frame().identity().ui_revision(),
            ui.revision
        );
        assert_ne!(
            presentation_new.frame().identity(),
            presentation_old.frame().identity()
        );
        assert!(d2s_client_api::normal_offer_hand_eq(
            presentation_new.frame(),
            presentation_old.frame()
        ));
        assert_eq!(
            presentation_new.frame().epoch(),
            presentation_old.frame().epoch()
        );
        assert_eq!(
            presentation_new.frame().opened_tick(),
            presentation_old.frame().opened_tick()
        );
        assert_eq!(web_authority_fingerprint(&h.runtime), before);
        assert!(h.runtime.fatal_error().is_none());
        let model = h.runtime.ui_model(&h.live);
        assert_eq!(model.screen_class, Some(UiScreenClass::NormalOffer));
        assert_eq!(model.error_code, None);
        let (supported, _) = web_positions(presentation_new.frame());
        h.runtime
            .handle_normal_offer_pick(supported)
            .expect("pick on recovered keyframe enqueues");
        let pick = h
            .advance(0.0)
            .expect("between-tick pick window")
            .expect("visible pick window");
        assert!(pick.had_between_tick);
        assert!(pick.published_snapshot.is_some());
        let view = h.runtime.session.view();
        assert_eq!(view.tick(), before.tick);
        assert_eq!(
            view.normal_world()
                .expect("bounded world")
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(view.rng_snapshots(), before.rng);
        assert_eq!(view.gameplay_draws(), before.draws);
    }

    #[test]
    fn web_normal_offer_stale_ui_and_missing_sidecar_reject_without_queue_or_mutation() {
        // Stale accepted UI: authority resolves a valid canonical pick through
        // the real session while the browser adapter still displays the old hand.
        let mut h = web_reach_normal_offer(OpeningSkill::FireBolt);
        let (_, ui) = web_accepted_offer_ui(&h);
        let UiScreenSemanticView::NormalOffer(_offer) = ui.semantic.clone().unwrap() else {
            panic!("accepted UI must be NormalOffer");
        };
        let presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted offer presentation")
            .clone();
        let frame = presentation.frame();
        let (supported, _) = web_positions(frame);
        let intent = frame
            .selection_intent(supported, frame.card(supported).key())
            .unwrap();
        let request = {
            let view = h.runtime.session.view();
            presentation.validate_pick_intent(&intent, &view).unwrap()
        };
        h.runtime
            .session
            .enqueue_input(request.to_command_input(CommandId::new(50).unwrap()))
            .expect("enqueue canonical pick for stale-boundary setup");
        let _ = h
            .runtime
            .session
            .advance_window(0.0)
            .expect("canonical session resolves pick");
        assert!(matches!(
            h.runtime.session.view().state(),
            PlayState::Playing
        ));
        assert_ne!(h.runtime.session.view().ui_revision().get(), ui.revision);
        let stale = web_authority_fingerprint(&h.runtime);
        let stale_id = h.runtime.next_command_id_raw();
        let error = h
            .runtime
            .handle_normal_offer_pick(supported)
            .expect_err("stale accepted NormalOffer UI defers input");
        assert!(matches!(
            error,
            NormalRuntimeError::InputDeferred {
                action: NormalUiAction::PickNormalOfferCard,
                accepted_screen: UiScreenClass::NormalOffer,
                ..
            }
        ));
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), stale_id);
        assert_eq!(web_authority_fingerprint(&h.runtime), stale);

        // Missing sidecar on the accepted frame: typed facts-missing rejection
        // with no command id/allocation or authority mutation.
        let mut h2 = web_reach_normal_offer(OpeningSkill::FireBolt);
        let (accepted2, ui2) = web_accepted_offer_ui(&h2);
        let UiScreenSemanticView::NormalOffer(offer2) = ui2.semantic.clone().unwrap() else {
            panic!("accepted UI must be NormalOffer");
        };
        let presentation2 = h2
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted offer presentation")
            .clone();
        let (supported2, _) = web_positions(presentation2.frame());
        h2.runtime
            .presented
            .get_mut(&accepted2)
            .expect("accepted presented meta")
            .normal_offer = None;
        assert!(h2.runtime.accepted_normal_offer_presentation().is_none());
        assert_eq!(offer2.frame().as_ref(), presentation2.frame());
        let frozen = web_authority_fingerprint(&h2.runtime);
        let frozen_id = h2.runtime.next_command_id_raw();
        assert_eq!(
            h2.runtime.handle_normal_offer_pick(supported2),
            Err(NormalRuntimeError::NormalOfferFactsMissing {
                snapshot: accepted2
            })
        );
        assert_eq!(h2.runtime.pending_input_count(), 0);
        assert_eq!(h2.runtime.next_command_id_raw(), frozen_id);
        assert_eq!(web_authority_fingerprint(&h2.runtime), frozen);
        assert!(h2.runtime.fatal_error().is_none());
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
        // A legal paused authority without a known selected opening skill is
        // never ready.
        let authority_paused_no_skill = AuthoritySnapshot {
            selected_skill_known: false,
            ..authority_paused.clone()
        };
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::Pause,
            None,
            &authority_paused_no_skill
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
    fn frame_time_validation_is_recoverable_and_huge_stall_bounded() {
        // Non-finite and negative frame seconds fail typed through the host
        // `HostFrameAccumulator::begin_frame` validation BEFORE any tick runs.
        // Per the host session contract that is recoverable: authority/
        // accumulator/publication are unchanged and a later valid window
        // works. It is a visible typed non-fatal diagnostic, never a fault.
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
        assert!(is_recoverable_frame_time(&err));
        assert!(err.is_non_fatal_input());
        assert!(nan_h.runtime.fatal_error().is_none());
        assert_eq!(
            nan_h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_SESSION_ERROR")
        );
        let retry = nan_h
            .advance(0.0)
            .expect("valid zero retry after NaN")
            .expect("report");
        assert_eq!(retry.tick, 0);
        assert_eq!(retry.ticks_executed, 0);
        assert!(nan_h.runtime.fatal_error().is_none());
        assert_eq!(
            nan_h.runtime.visible_error().map(NormalRuntimeError::code),
            None,
            "recovered frame-time diagnostic clears after a valid window"
        );

        let mut neg_h = DirectHarness::new();
        neg_h.advance(0.0).unwrap();
        let err = neg_h.runtime.advance_frame(-0.01, &neg_h.live).unwrap_err();
        assert!(matches!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::Negative
            )))
        ));
        assert!(is_recoverable_frame_time(&err));
        assert!(neg_h.runtime.fatal_error().is_none());
        neg_h
            .advance(0.0)
            .expect("valid zero retry after negative time")
            .expect("report");
        assert!(neg_h.runtime.fatal_error().is_none());
        let inf_err = neg_h
            .runtime
            .advance_frame(f64::INFINITY, &neg_h.live)
            .unwrap_err();
        assert!(matches!(
            inf_err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::NonFinite
            )))
        ));
        assert!(is_recoverable_frame_time(&inf_err));
        assert!(neg_h.runtime.fatal_error().is_none());
        neg_h
            .advance(0.0)
            .expect("valid zero retry after infinity")
            .expect("report");
        assert!(neg_h.runtime.fatal_error().is_none());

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
    fn frame_time_rejection_preserves_pending_move_and_retry_executes_once() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        assert_eq!(h.runtime.session_tick(), 1);
        assert_eq!(h.runtime.hero_position_raw(), (0, 0));
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        assert_eq!(h.runtime.pending_input_count(), 1);
        let accepted_rev = accepted_ui_revision(&h.runtime);
        let pending_before = h.runtime.pending_inputs_for_test();
        assert_eq!(pending_before.len(), 1);
        assert_eq!(
            pending_before[0].expected_ui_revision,
            UiRevision::new(accepted_rev).ok()
        );
        let id_after_enqueue = h.runtime.next_command_id_raw();
        let queued_before = h.runtime.frames_queued_total();

        // Invalid frame time: stage 1 admits the committed cohort into the
        // controller, stage 3 rejects before any tick; no publication, no fault.
        let err = h.runtime.advance_frame(f64::NAN, &h.live).unwrap_err();
        assert!(is_recoverable_frame_time(&err));
        assert_eq!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::NonFinite
            )))
        );
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime.pending_input_count(),
            0,
            "stage 1 committed the cohort"
        );
        assert_eq!(h.runtime.session_tick(), 1);
        assert_eq!(h.runtime.hero_position_raw(), (0, 0));
        assert_eq!(h.runtime.frames_queued_total(), queued_before);
        assert_eq!(
            h.runtime.next_command_id_raw(),
            id_after_enqueue,
            "failed window allocates no new command id"
        );
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_SESSION_ERROR")
        );

        // Valid zero window retry does not advance or re-admit anything.
        let zero = h.advance(0.0).expect("valid zero retry").expect("report");
        assert_eq!(zero.tick, 1);
        assert_eq!(zero.ticks_executed, 0);
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.next_command_id_raw(), id_after_enqueue);

        // Exactly one valid tick executes the already admitted Move once.
        let moved = h.advance(TICK).expect("valid tick retry").expect("report");
        assert_eq!(moved.tick, 2);
        assert_eq!(moved.ticks_executed, 1);
        let one_tick_east = d2s_sim::movement::HERO_SPEED_PER_TICK_RAW;
        assert_eq!(h.runtime.hero_position_raw(), (one_tick_east, 0));
        assert_eq!(
            h.runtime.next_command_id_raw(),
            id_after_enqueue,
            "retry reuses no new id; admitted command executed once"
        );
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            None
        );

        // A later tick without a release keeps the recorded movement intent
        // (unchanged ordinary host semantics); release stops it normally.
        h.runtime.handle_key_event(NormalKey::D, false).unwrap();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let stopped_pos = h.runtime.hero_position_raw();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.hero_position_raw(), stopped_pos);
    }

    #[test]
    fn frame_time_rejection_with_pending_stop_preserves_carry_and_retries_once() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let moved_pos = h.runtime.hero_position_raw();
        assert_eq!(moved_pos, (d2s_sim::movement::HERO_SPEED_PER_TICK_RAW, 0));
        assert_eq!(h.runtime.session_tick(), 2);

        // Partial frame builds accumulator carry without a tick.
        let partial = h.advance(0.01).expect("partial frame").expect("report");
        assert_eq!(partial.ticks_executed, 0);
        let carry_before = h.runtime.clock_carry_seconds();
        assert!((carry_before - 0.01).abs() < 1e-12);
        assert_eq!(h.runtime.session_tick(), 2);
        assert_eq!(h.runtime.hero_position_raw(), moved_pos);

        h.runtime.handle_key_event(NormalKey::D, false).unwrap();
        assert_eq!(h.runtime.pending_input_count(), 1);
        let id_before = h.runtime.next_command_id_raw();
        let queued_before = h.runtime.frames_queued_total();

        // Negative frame rejected recoverably; accumulator carry, authority and
        // publication unchanged while stage 1 commits the Stop.
        let err = h.runtime.advance_frame(-0.25, &h.live).unwrap_err();
        assert!(matches!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::Negative
            )))
        ));
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.clock_carry_seconds(), carry_before);
        assert_eq!(h.runtime.session_tick(), 2);
        assert_eq!(h.runtime.hero_position_raw(), moved_pos);
        assert_eq!(h.runtime.frames_queued_total(), queued_before);
        assert_eq!(h.runtime.next_command_id_raw(), id_before);

        // Retry: 0.01 carry + 0.024 = 0.034 s -> exactly one tick reapplies the
        // committed Stop once (no new command id, no duplicate admission).
        let retry = h.advance(0.024).expect("valid retry").expect("report");
        assert_eq!(retry.ticks_executed, 1);
        assert_eq!(retry.tick, 3);
        assert_eq!(h.runtime.hero_position_raw(), moved_pos);
        assert!(h.runtime.clock_carry_seconds() < TICK_SECONDS);
        assert_eq!(h.runtime.next_command_id_raw(), id_before);
        assert!(h.runtime.fatal_error().is_none());
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.hero_position_raw(), moved_pos);
    }

    #[test]
    fn genuine_session_errors_remain_fatal() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        let accepted_rev = accepted_ui_revision(&h.runtime);
        assert!(accepted_rev >= 2);
        let stale = UiRevision::new(accepted_rev - 1).expect("stale revision");
        let input = NormalCommandInput::with_ui_revision(
            CommandId::new(1_000_000).expect("fresh command id"),
            stale,
            NormalCommandAction::Move(NormalMoveInput::stop()),
        );
        h.runtime
            .session
            .enqueue_input(input)
            .expect("enqueue stale-guard input directly");
        assert_eq!(h.runtime.pending_input_count(), 1);
        let err = h.runtime.advance_frame(0.0, &h.live).unwrap_err();
        assert!(matches!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Input(_))
        ));
        assert!(
            !is_recoverable_frame_time(&err),
            "a genuine admission rejection must stay fatal"
        );
        assert!(h.runtime.fatal_error().is_some());
        assert_eq!(err.code(), "NORMAL_SESSION_ERROR");
        // Fatal latch: later valid frames stay refused and cannot admit input.
        let again = h.runtime.advance_frame(0.0, &h.live).unwrap_err();
        assert_eq!(again.code(), "NORMAL_SESSION_ERROR");
        assert!(h.runtime.fatal_error().is_some());
    }

    #[test]
    fn opening_hand_counts_reject_empty_or_mismatched_hands() {
        assert!(!opening_hand_counts_valid(0, 0));
        assert!(!opening_hand_counts_valid(0, 1));
        assert!(!opening_hand_counts_valid(1, 0));
        assert!(!opening_hand_counts_valid(0, 3));
        assert!(!opening_hand_counts_valid(3, 0));
        assert!(!opening_hand_counts_valid(3, 2));
        assert!(!opening_hand_counts_valid(2, 3));
        assert!(opening_hand_counts_valid(1, 1));
        assert!(opening_hand_counts_valid(3, 3));
    }

    #[test]
    fn empty_opening_hand_authority_or_empty_ui_never_ready() {
        let authority_empty_hand = AuthoritySnapshot {
            tick_raw: 1,
            ui_revision_raw: 2,
            state_name: "level_up_opening",
            modal: AuthorityModal::OpeningFirstPick { cards: Vec::new() },
            selected_skill_known: false,
        };
        let empty_offers = UiScreenSemanticView::LevelUp { offers: Vec::new() };
        for opening in [
            None,
            Some(&NormalOpeningOfferFacts::NotDisplayed),
            Some(&NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp),
        ] {
            assert!(
                !semantic_supports_ready(&empty_offers, opening, &authority_empty_hand),
                "empty opening cards/offers must never be ready"
            );
        }
        // Empty UI offers against a valid-looking opening modal with no
        // constructible paired facts must also never be ready.
        let authority_nonempty_modal_shape = AuthoritySnapshot {
            tick_raw: 1,
            ui_revision_raw: 2,
            state_name: "level_up_opening",
            modal: AuthorityModal::OpeningFirstPick {
                cards: vec![(OpeningSkill::FireBolt, 1)],
            },
            selected_skill_known: false,
        };
        assert!(!semantic_supports_ready(
            &empty_offers,
            Some(&NormalOpeningOfferFacts::NotDisplayed),
            &authority_nonempty_modal_shape
        ));
        assert!(!semantic_supports_ready(
            &empty_offers,
            None,
            &authority_nonempty_modal_shape
        ));
    }

    #[test]
    fn tick_zero_escape_is_rejected_typed_and_never_ready() {
        let mut h = DirectHarness::new();
        h.advance(0.0).expect("tick-0 HUD keyframe");
        assert_eq!(h.runtime.session_tick(), 0);
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert!(h.runtime.selected_opening_skill().is_none());
        let hud_semantic = accepted_semantic(&h.runtime);
        assert_eq!(hud_semantic.class(), UiScreenClass::Hud);
        let authority = authority_snapshot(&h.runtime);
        assert!(!semantic_supports_ready(&hud_semantic, None, &authority));
        let revision_before = h.runtime.session.view().ui_revision().get();
        let pending_before = h.runtime.pending_input_count();

        let err = h
            .runtime
            .handle_key_event(NormalKey::Escape, true)
            .unwrap_err();
        assert_eq!(
            err,
            NormalRuntimeError::OpeningSelectionRequired {
                action: NormalUiAction::PauseResume
            }
        );
        assert!(err.is_non_fatal_input());
        assert_eq!(err.code(), "NORMAL_OPENING_SELECTION_REQUIRED");
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(h.runtime.session_tick(), 0);
        assert_eq!(
            h.runtime.session.view().ui_revision().get(),
            revision_before,
            "rejected pause does not mutate authority UI revision"
        );
        assert_eq!(h.runtime.pending_input_count(), pending_before);
        h.advance(0.0).expect("HUD remains");
        assert_eq!(
            accepted_semantic(&h.runtime).class(),
            UiScreenClass::Hud,
            "tick-0 Escape cannot create a misleading Pause screen"
        );
        // The next tick opens the real opening hand (no selection yet).
        h.advance(TICK).expect("opening hand tick");
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
    }

    #[test]
    fn paused_authority_without_selected_skill_is_not_ready_but_resume_stays_legal() {
        let mut h = DirectHarness::new();
        h.advance(0.0).expect("tick-0 HUD keyframe");
        let play_rev = h.runtime.session.view().ui_revision().get();
        // A legal host pause transition before any opening selection exists.
        h.runtime.session.pause().expect("host pause transition");
        let paused_rev = h.runtime.session.view().ui_revision().get();
        assert_eq!(paused_rev, play_rev + 1);
        assert_eq!(h.runtime.session_play_state_name(), "paused");
        h.advance(0.0).expect("publish paired Pause frame");

        let semantic = accepted_semantic(&h.runtime);
        assert_eq!(semantic.class(), UiScreenClass::Pause);
        assert_eq!(accepted_ui_revision(&h.runtime), paused_rev);
        let offer = opening_offer(&h.runtime);
        assert_eq!(offer, NormalOpeningOfferFacts::NotDisplayed);
        let authority = authority_snapshot(&h.runtime);
        assert_eq!(authority.modal, AuthorityModal::Paused);
        assert!(!authority.selected_skill_known);
        assert!(!semantic_supports_ready(
            &semantic,
            Some(&offer),
            &authority
        ));
        let model = h.runtime.ui_model(&h.live);
        assert!(!model.ready);
        assert_eq!(model.screen_class, Some(UiScreenClass::Pause));
        assert!(model.hud_text.contains("PAUSED"));
        assert!(model.hud_text.contains("not ready"));

        // Resume remains a legal host transition from the accepted Pause UI;
        // the resulting unselected HUD is still not ready.
        h.runtime.handle_key_event(NormalKey::Escape, true).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert!(h.runtime.selected_opening_skill().is_none());
        h.advance(0.0).expect("publish resumed HUD frame");
        assert_eq!(accepted_semantic(&h.runtime).class(), UiScreenClass::Hud);
        let authority = authority_snapshot(&h.runtime);
        assert!(!semantic_supports_ready(
            &accepted_semantic(&h.runtime),
            None,
            &authority
        ));

        // Real opening hand at tick 1, actual displayed choice picked: Pause
        // becomes ready-capable and pause/resume works normally.
        h.advance(TICK).expect("opening hand tick");
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
        let choice = opening_choice(&h.runtime);
        h.runtime
            .handle_key_event(pick_key_for_index(choice.index()), true)
            .unwrap();
        h.advance(0.0).expect("pick window");
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert!(h.runtime.selected_opening_skill().is_some());
        h.runtime.handle_key_event(NormalKey::Escape, true).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "paused");
        h.advance(0.0).expect("publish paused frame");
        let semantic = accepted_semantic(&h.runtime);
        assert_eq!(semantic.class(), UiScreenClass::Pause);
        let offer = opening_offer(&h.runtime);
        assert_eq!(offer, NormalOpeningOfferFacts::NotDisplayed);
        let authority = authority_snapshot(&h.runtime);
        assert!(authority.selected_skill_known);
        assert!(semantic_supports_ready(&semantic, Some(&offer), &authority));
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

    fn pending_stops(runtime: &NormalRuntime, revision: u64) -> usize {
        runtime
            .pending_inputs_for_test()
            .iter()
            .filter(|input| {
                matches!(
                    input.action,
                    NormalCommandAction::Move(NormalMoveInput::Stop)
                ) && input.expected_ui_revision == UiRevision::new(revision).ok()
            })
            .count()
    }

    fn pending_moves(runtime: &NormalRuntime) -> usize {
        runtime
            .pending_inputs_for_test()
            .iter()
            .filter(|input| {
                matches!(
                    input.action,
                    NormalCommandAction::Move(NormalMoveInput::Direction { .. })
                        | NormalCommandAction::Move(NormalMoveInput::Analog { .. })
                        | NormalCommandAction::Move(NormalMoveInput::WalkTo { .. })
                )
            })
            .count()
    }

    fn pending_picks(runtime: &NormalRuntime) -> usize {
        runtime
            .pending_inputs_for_test()
            .iter()
            .filter(|input| matches!(input.action, NormalCommandAction::PickOpeningCard { .. }))
            .count()
    }

    fn authority_identity(runtime: &NormalRuntime) -> (u64, u32, [StreamSnapshot; 3], u64) {
        let view = runtime.session.view();
        (
            view.session_id().get(),
            view.generation_id().get(),
            view.rng_snapshots(),
            view.gameplay_draws(),
        )
    }

    #[test]
    fn bounded_queue_preserves_focus_and_visibility_under_key_overflow() {
        let queue = NormalInputQueue::new();
        for _ in 0..NORMAL_INPUT_QUEUE_CAPACITY {
            assert!(queue.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }));
        }
        assert_eq!(queue.len(), NORMAL_INPUT_QUEUE_CAPACITY);
        // Trailing release is dropped because the key FIFO is full.
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: false
        }));
        assert_eq!(queue.len(), NORMAL_INPUT_QUEUE_CAPACITY);
        assert_eq!(queue.deferred_control_len(), 0);
        // Focus and visibility are preserved, coalesced to the latest value
        // per kind in latest arrival order, and never counted as key overflow.
        assert!(queue.push(NormalInputEvent::Focus { focused: false }));
        assert!(queue.push(NormalInputEvent::Visibility { visible: false }));
        assert_eq!(queue.len(), NORMAL_INPUT_QUEUE_CAPACITY);
        assert_eq!(queue.deferred_control_len(), 2);
        assert!(queue.push(NormalInputEvent::Focus { focused: true }));
        assert_eq!(queue.deferred_control_len(), 2);
        let (events, overflowed) = queue.drain();
        assert!(overflowed);
        assert_eq!(events.len(), NORMAL_INPUT_QUEUE_CAPACITY + 2);
        assert!(events[..NORMAL_INPUT_QUEUE_CAPACITY].iter().all(|event| {
            matches!(
                event,
                NormalInputEvent::Key {
                    key: NormalKey::D,
                    pressed: true
                }
            )
        }));
        assert_eq!(
            events[NORMAL_INPUT_QUEUE_CAPACITY],
            NormalInputEvent::Visibility { visible: false }
        );
        assert_eq!(
            events[NORMAL_INPUT_QUEUE_CAPACITY + 1],
            NormalInputEvent::Focus { focused: true }
        );
        assert_eq!(queue.len(), 0);
        assert_eq!(queue.deferred_control_len(), 0);
        assert!(queue.is_empty());
        let (events, overflowed) = queue.drain();
        assert!(events.is_empty());
        assert!(!overflowed);
    }

    #[test]
    fn never_held_overflow_queues_canonical_stop_unconditionally() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        let accepted_rev = accepted_ui_revision(&h.runtime);
        let before_tick = h.runtime.session_tick();
        let before_pos = h.runtime.hero_position_raw();
        let before_id = h.runtime.next_command_id_raw();
        let before_identity = authority_identity(&h.runtime);
        assert_eq!(h.runtime.pending_input_count(), 0);

        h.runtime.note_input_overflow();
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        assert_eq!(h.runtime.held_raw_vector_for_test(), (0, 0));
        assert_eq!(
            h.runtime.held_canonical_move_input_for_test().unwrap(),
            NormalMoveInput::stop()
        );
        // Canonical Stop is queued at the accepted latest UI revision even
        // though no direction was ever held/dispatched.
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(pending_stops(&h.runtime, accepted_rev), 1);
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), before_id + 1);
        // No authority/timing mutation from overflow reconciliation itself.
        assert_eq!(authority_identity(&h.runtime), before_identity);
        assert_eq!(h.runtime.session_tick(), before_tick);
        assert_eq!(h.runtime.hero_position_raw(), before_pos);

        h.advance(0.0).expect("commit stop window");
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.session_tick(), before_tick);
        h.advance(TICK).expect("stop tick window");
        assert_eq!(h.runtime.session_tick(), before_tick + 1);
        assert_eq!(h.runtime.hero_position_raw(), before_pos);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        // Diagnostic is not silently cleared by the successful Stop dispatch
        // or by the subsequent bounded window.
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
    }

    #[test]
    fn previous_held_overflow_safe_stops_without_phantom_motion_or_timing() {
        // Reference path: identical real movement, then an ordinary release
        // dispatches the canonical Stop (no overflow).
        let mut control = DirectHarness::new();
        let _ = reach_playing_hud(&mut control);
        control
            .runtime
            .handle_key_event(NormalKey::D, true)
            .unwrap();
        control.advance(0.0).unwrap();
        control.advance(TICK).unwrap();
        let moved_pos = control.runtime.hero_position_raw();
        assert!(moved_pos.0 > 0);
        let moved_tick = control.runtime.session_tick();
        control
            .runtime
            .handle_key_event(NormalKey::D, false)
            .unwrap();
        assert_eq!(
            control
                .runtime
                .visible_error()
                .map(NormalRuntimeError::code),
            None
        );
        control.advance(0.0).expect("control stop commit");
        control.advance(TICK).expect("control stop tick");
        assert_eq!(control.runtime.session_tick(), moved_tick + 1);
        assert_eq!(control.runtime.hero_position_raw(), moved_pos);
        let control_identity = authority_identity(&control.runtime);
        assert_eq!(control.runtime.session_play_state_name(), "playing");

        // Overflow path: same real movement, then fail-closed overflow.
        let mut h = DirectHarness::new();
        let _ = reach_playing_hud(&mut h);
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.hero_position_raw(), moved_pos);
        assert_eq!(h.runtime.session_tick(), moved_tick);
        let accepted_rev = accepted_ui_revision(&h.runtime);
        let before_id = h.runtime.next_command_id_raw();

        h.runtime.note_input_overflow();
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.held_raw_vector_for_test(), (0, 0));
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(pending_stops(&h.runtime, accepted_rev), 1);
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), before_id + 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );

        h.advance(0.0).expect("overflow stop commit");
        assert_eq!(h.runtime.pending_input_count(), 0);
        let after_commit = h.runtime.hero_position_raw();
        h.advance(TICK).expect("overflow stop tick");
        assert_eq!(h.runtime.session_tick(), moved_tick + 1);
        assert_eq!(after_commit, moved_pos, "no movement on stop commit");
        assert_eq!(h.runtime.hero_position_raw(), moved_pos);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(authority_identity(&h.runtime), control_identity);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
    }

    #[test]
    fn lost_release_with_retained_focus_overflow_stops_and_recovers_with_fresh_press() {
        let mut h = DirectHarness::new();
        let _ = reach_playing_hud(&mut h);
        let accepted_rev = accepted_ui_revision(&h.runtime);
        let before_tick = h.runtime.session_tick();
        let before_pos = h.runtime.hero_position_raw();
        let before_identity = authority_identity(&h.runtime);
        let before_id = h.runtime.next_command_id_raw();

        // Exact regression: fill the bounded queue with KeyD presses, then a
        // trailing KeyD release is dropped because the queue is full, while a
        // focus loss event also arrives (retained out-of-band).
        let queue = NormalInputQueue::new();
        for _ in 0..NORMAL_INPUT_QUEUE_CAPACITY {
            assert!(queue.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }));
        }
        assert!(queue.push(NormalInputEvent::Focus { focused: false }));
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: false
        }));
        let (events, overflowed) = queue.drain();
        assert!(overflowed);
        assert_eq!(events.len(), NORMAL_INPUT_QUEUE_CAPACITY + 1);
        h.runtime.process_input_batch(events, overflowed, None);

        assert!(h.runtime.fatal_error().is_none());
        // Retained focus loss was preserved/published.
        assert!(!h.runtime.accepts_new_key_presses());
        // No retained keydown became movement; canonical Stop targets the
        // accepted latest UI revision regardless of previous held state.
        assert_eq!(h.runtime.held_raw_vector_for_test(), (0, 0));
        assert_eq!(
            h.runtime.held_canonical_move_input_for_test().unwrap(),
            NormalMoveInput::stop()
        );
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(pending_stops(&h.runtime, accepted_rev), 1);
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), before_id + 1);
        assert_eq!(authority_identity(&h.runtime), before_identity);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );

        h.advance(0.0).expect("commit overflow stop");
        assert_eq!(h.runtime.pending_input_count(), 0);
        h.advance(TICK).expect("overflow stop tick");
        assert_eq!(h.runtime.session_tick(), before_tick + 1);
        assert_eq!(h.runtime.hero_position_raw(), before_pos);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);
        assert_eq!(
            accepted_semantic(&h.runtime).class(),
            UiScreenClass::Hud,
            "overflow never fakes a pause screen"
        );
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );

        // While unfocused (retained focus loss), a raw press/release is
        // ignored as new input and movement stays stopped.
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        h.runtime.handle_key_event(NormalKey::D, false).unwrap();
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), before_id + 1);
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.hero_position_raw(), before_pos);

        // Focus regained: an explicit later valid press recovers with a fresh
        // command id and clears the diagnostic normally.
        h.runtime.observe_focus(true);
        assert!(h.runtime.accepts_new_key_presses());
        let recovery_id = h.runtime.next_command_id_raw();
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        assert_eq!(h.runtime.next_command_id_raw(), recovery_id + 1);
        assert!(recovery_id > before_id);
        assert_eq!(pending_moves(&h.runtime), 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            None
        );
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        let recovered_pos = h.runtime.hero_position_raw();
        assert!(recovered_pos.0 > before_pos.0, "valid press moves normally");
        h.runtime.handle_key_event(NormalKey::D, false).unwrap();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.hero_position_raw(), recovered_pos);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);
    }

    #[test]
    fn opening_tick_overflow_preserves_real_first_choice_and_defers_stop_boundedly() {
        let mut h = DirectHarness::new();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
        let accepted_rev = accepted_ui_revision(&h.runtime);
        assert_eq!(
            accepted_semantic(&h.runtime).class(),
            UiScreenClass::LevelUp
        );
        let choice = opening_choice(&h.runtime);
        let pick_key = pick_key_for_index(choice.index());
        let before_id = h.runtime.next_command_id_raw();

        // Fill 63 keydowns + the actual first-choice pick key, then overflow
        // with dropped movement press/release. The movement cohort is dropped;
        // the opening choice is preserved and resolved against the real hand.
        let queue = NormalInputQueue::new();
        for _ in 0..(NORMAL_INPUT_QUEUE_CAPACITY - 1) {
            assert!(queue.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }));
        }
        assert!(queue.push(NormalInputEvent::Key {
            key: pick_key,
            pressed: true
        }));
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: true
        }));
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: false
        }));
        let (events, overflowed) = queue.drain();
        assert!(overflowed);
        assert_eq!(events.len(), NORMAL_INPUT_QUEUE_CAPACITY);
        h.runtime.process_input_batch(events, overflowed, None);

        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(pending_picks(&h.runtime), 1);
        let pending = h.runtime.pending_inputs_for_test();
        assert_eq!(
            pending[0].action,
            NormalCommandAction::PickOpeningCard {
                skill: choice.skill()
            }
        );
        assert_eq!(
            pending[0].expected_ui_revision,
            UiRevision::new(accepted_rev).ok()
        );
        assert_eq!(h.runtime.next_command_id_raw(), before_id + 1);
        // Overflow Stop is deferred (not a stale/negative revision, no fake
        // pause) and bounded dirty state is retained.
        assert!(h.runtime.overflow_stop_required_for_test());
        assert!(h.runtime.held_dirty_for_test());
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");

        // The between-tick pick resolves the actual displayed first card at
        // the same tick and publishes the playing HUD frame.
        h.advance(0.0).expect("pick resolves between ticks");
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(h.runtime.session_tick(), 1);
        assert_eq!(h.runtime.selected_opening_skill(), Some(choice.skill()));
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(accepted_semantic(&h.runtime).class(), UiScreenClass::Hud);
        let hud_rev = accepted_ui_revision(&h.runtime);
        let pos_before = h.runtime.hero_position_raw();
        let tick_before = h.runtime.session_tick();

        // Now a current playing HUD is accepted: reconciliation queues the
        // fail-closed canonical Stop at that latest revision.
        h.runtime.reconcile_held_if_ready().unwrap();
        assert!(!h.runtime.overflow_stop_required_for_test());
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(pending_stops(&h.runtime, hud_rev), 1);
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        h.advance(0.0).expect("deferred stop commit");
        h.advance(TICK).expect("deferred stop tick");
        assert_eq!(h.runtime.session_tick(), tick_before + 1);
        assert_eq!(h.runtime.hero_position_raw(), pos_before);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);

        // Later explicit press works normally after overflow handling.
        let id = h.runtime.next_command_id_raw();
        h.runtime.handle_key_event(pick_key, false).unwrap();
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        assert_eq!(h.runtime.next_command_id_raw(), id + 1);
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert!(h.runtime.hero_position_raw().0 > pos_before.0);
    }

    #[test]
    fn overflow_preserves_retained_visibility_loss_without_burst_or_pause() {
        let mut h = DirectHarness::new();
        let _ = reach_playing_hud(&mut h);
        let accepted_rev = accepted_ui_revision(&h.runtime);
        let tick_before = h.runtime.session_tick();
        let pos_before = h.runtime.hero_position_raw();
        let queue = NormalInputQueue::new();
        for _ in 0..NORMAL_INPUT_QUEUE_CAPACITY {
            assert!(queue.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }));
        }
        assert!(queue.push(NormalInputEvent::Visibility { visible: false }));
        assert!(queue.push(NormalInputEvent::Focus { focused: false }));
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: false
        }));
        let (events, overflowed) = queue.drain();
        assert!(overflowed);
        h.runtime.process_input_batch(events, overflowed, None);
        assert!(!h.runtime.accepts_new_key_presses());
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(pending_stops(&h.runtime, accepted_rev), 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        // Hidden: frames are skipped without accumulating burst; pending Stop
        // stays queued (no authority advance, no fake pause).
        assert!(h.advance(5.0).unwrap().is_none());
        assert_eq!(h.runtime.session_tick(), tick_before);
        assert_eq!(h.runtime.hero_position_raw(), pos_before);
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(pending_stops(&h.runtime, accepted_rev), 1);

        // Visible again: first visible frame feeds exactly one 0.0 resume
        // window committing the Stop; ordinary next frame ticks 1 without
        // movement or hidden-time burst.
        h.runtime.observe_visibility(true);
        let resume = h
            .advance(5.0)
            .expect("visible resume window")
            .expect("visible window report");
        assert_eq!(resume.planned_ticks, 0);
        assert_eq!(resume.ticks_executed, 0);
        assert_eq!(h.runtime.pending_input_count(), 0);
        let next = h
            .advance(TICK)
            .expect("ordinary visible frame")
            .expect("ordinary report");
        assert_eq!(next.tick, tick_before + 1);
        assert_eq!(h.runtime.hero_position_raw(), pos_before);
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
    }

    #[test]
    fn opening_tick_overflow_without_pick_preserves_later_actual_keyboard_pick() {
        let mut h = DirectHarness::new();
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
        let choice = opening_choice(&h.runtime);
        let pick_key = pick_key_for_index(choice.index());

        // Overflow during the opening hand with no non-movement key retained.
        let queue = NormalInputQueue::new();
        for _ in 0..NORMAL_INPUT_QUEUE_CAPACITY {
            assert!(queue.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true
            }));
        }
        assert!(!queue.push(NormalInputEvent::Key {
            key: NormalKey::D,
            pressed: false
        }));
        let (events, overflowed) = queue.drain();
        assert!(overflowed);
        h.runtime.process_input_batch(events, overflowed, None);
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(pending_moves(&h.runtime), 0);
        assert!(h.runtime.overflow_stop_required_for_test());
        assert_eq!(h.runtime.session_play_state_name(), "level_up_opening");
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );

        // Actual later keyboard pick still chooses the real displayed card
        // and keeps the deferred overflow diagnostic visible until the Stop
        // is reconciled at the new HUD revision.
        let id = h.runtime.next_command_id_raw();
        h.runtime.handle_key_event(pick_key, true).unwrap();
        assert_eq!(h.runtime.next_command_id_raw(), id + 1);
        assert_eq!(pending_picks(&h.runtime), 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        h.advance(0.0).expect("between-tick pick window");
        assert_eq!(h.runtime.session_play_state_name(), "playing");
        assert_eq!(h.runtime.selected_opening_skill(), Some(choice.skill()));
        assert_eq!(accepted_semantic(&h.runtime).class(), UiScreenClass::Hud);
        let hud_rev = accepted_ui_revision(&h.runtime);
        let pos = h.runtime.hero_position_raw();
        let tick = h.runtime.session_tick();

        h.runtime.reconcile_held_if_ready().unwrap();
        assert_eq!(pending_stops(&h.runtime, hud_rev), 1);
        assert_eq!(pending_moves(&h.runtime), 0);
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW")
        );
        h.advance(0.0).expect("deferred stop commit");
        h.advance(TICK).expect("deferred stop tick");
        assert_eq!(h.runtime.session_tick(), tick + 1);
        assert_eq!(h.runtime.hero_position_raw(), pos);
        assert_eq!(h.runtime.hero_motion_stage(), MotionStage::Idle);
        assert_eq!(h.runtime.session_play_state_name(), "playing");

        // A later intentional keypress recovers with a fresh command id.
        let recovery_before = h.runtime.next_command_id_raw();
        h.runtime.handle_key_event(NormalKey::D, true).unwrap();
        assert_eq!(h.runtime.next_command_id_raw(), recovery_before + 1);
        assert_eq!(
            h.runtime.visible_error().map(NormalRuntimeError::code),
            None
        );
        h.advance(0.0).unwrap();
        h.advance(TICK).unwrap();
        assert!(h.runtime.hero_position_raw().0 > pos.0);
    }
    /// Helper: reach the real playing HUD at tick 1 through the public host
    /// session path (opening hand pick of the actual displayed first card).
    fn fill_presentation_queues_without_drain(h: &mut DirectHarness) -> usize {
        let mut queued = 0usize;
        for _ in 0..NORMAL_QUEUE_CAPACITY {
            let report = h
                .advance_without_drain(TICK)
                .expect("bounded window publishes one pair");
            assert!(report.is_some());
            queued += 1;
        }
        queued
    }

    #[test]
    fn resume_requirement_survives_queue_full_and_first_success_is_zero_window() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        assert_eq!(h.runtime.session_tick(), 1);
        assert_eq!(h.runtime.hero_position_raw(), (0, 0));
        let queued_before = h.runtime.frames_queued_total();
        let fill = fill_presentation_queues_without_drain(&mut h);
        assert_eq!(fill, NORMAL_QUEUE_CAPACITY);
        assert_eq!(
            h.runtime.frames_queued_total(),
            queued_before + NORMAL_QUEUE_CAPACITY as u64
        );
        assert_eq!(h.runtime.session_tick(), 1 + NORMAL_QUEUE_CAPACITY as u64);
        // Queues are exactly at capacity; no consumer drain has happened.
        assert!(h.runtime.visible_for_test());
        let tick_full = h.runtime.session_tick();
        let pos_full = h.runtime.hero_position_raw();
        let calls_full = h.runtime.window_calls();
        let queued_full = h.runtime.frames_queued_total();
        let id_full = h.runtime.next_command_id_raw();
        let pending_full = h.runtime.pending_input_count();
        let identity_full = authority_identity(&h.runtime);

        // Hide then show: the mandatory zero-second resume window is pending.
        h.runtime.observe_visibility(false);
        h.runtime.observe_visibility(true);
        assert!(h.runtime.visible_for_test());
        assert!(h.runtime.resume_after_hidden_for_test());

        // First visible attempt hits typed QueueFull backpressure: no walk of
        // time/tick/snapshot/authority, and the resume requirement MUST stay
        // pending (this is the reported defect: previously it was cleared
        // before execute_window).
        let error = h
            .runtime
            .advance_frame(TICK, &h.live)
            .expect_err("queues full backpressures the resume attempt");
        assert!(matches!(
            error,
            NormalRuntimeError::PresentationQueueFull { .. }
        ));
        assert!(error.is_non_fatal_input());
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.session_tick(), tick_full);
        assert_eq!(h.runtime.hero_position_raw(), pos_full);
        assert_eq!(h.runtime.window_calls(), calls_full);
        assert_eq!(h.runtime.frames_queued_total(), queued_full);
        assert_eq!(h.runtime.next_command_id_raw(), id_full);
        assert_eq!(h.runtime.pending_input_count(), pending_full);
        assert_eq!(authority_identity(&h.runtime), identity_full);
        assert!(h.runtime.visible_for_test());
        assert!(
            h.runtime.resume_after_hidden_for_test(),
            "presentation backpressure must not consume the resume requirement"
        );
        assert!(!h.runtime.ui_model(&h.live).ready);

        // A second queue-full failure behaves identically (typed, no mutation).
        let second = h.runtime.advance_frame(TICK, &h.live).unwrap_err();
        assert!(matches!(
            second,
            NormalRuntimeError::PresentationQueueFull { .. }
        ));
        assert_eq!(h.runtime.session_tick(), tick_full);
        assert!(h.runtime.resume_after_hidden_for_test());
        assert!(!h.runtime.ui_model(&h.live).ready);

        // Drain the single paired consumer (frames + sidecars) through the
        // public frame/motion sources to release capacity.
        while h.source.next_validated_frame().is_some() {
            assert!(h.motion.next_motion().is_some());
        }
        assert!(h.motion.next_motion().is_none());

        // First SUCCESSFUL visible window executes the mandatory zero window:
        // planned 0, executed 0, tick/time unchanged, no publication.
        let resume = h
            .advance(TICK)
            .expect("resume window succeeds after drain")
            .expect("visible window report");
        assert_eq!(resume.planned_ticks, 0);
        assert_eq!(resume.ticks_executed, 0);
        assert_eq!(resume.tick, tick_full);
        assert_eq!(resume.published_snapshot, None);
        assert_eq!(h.runtime.session_tick(), tick_full);
        assert_eq!(h.runtime.hero_position_raw(), pos_full);
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), id_full);
        assert_eq!(authority_identity(&h.runtime), identity_full);
        assert!(!h.runtime.resume_after_hidden_for_test());
        // Readiness may only be evaluated after the successful zero window;
        // here the live scene is not active (direct harness), so it stays
        // false regardless of model state.
        assert!(!h.runtime.ui_model(&h.live).ready);

        // Next ordinary bounded visible frame follows canonical advance.
        let ordinary = h
            .advance(TICK)
            .expect("ordinary frame")
            .expect("visible report");
        assert_eq!(ordinary.planned_ticks, 1);
        assert_eq!(ordinary.ticks_executed, 1);
        assert_eq!(ordinary.tick, tick_full + 1);
        assert_eq!(h.runtime.session_tick(), tick_full + 1);
        assert_eq!(h.runtime.hero_position_raw(), pos_full);
    }

    #[test]
    fn resume_requirement_survives_recoverable_frame_time_and_ignores_bad_delta() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        let tick_before = h.runtime.session_tick();
        let pos_before = h.runtime.hero_position_raw();

        // Direct execute_window probe: a recoverable FrameTime rejection from
        // the window path must NOT clear the pending resume requirement; only
        // an Ok window does (retention on every non-Ok error).
        h.runtime.observe_visibility(false);
        h.runtime.observe_visibility(true);
        assert!(h.runtime.resume_after_hidden_for_test());
        let err = h.runtime.execute_window(f64::NAN).unwrap_err();
        assert!(is_recoverable_frame_time(&err));
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(h.runtime.session_tick(), tick_before);
        assert!(
            h.runtime.resume_after_hidden_for_test(),
            "recoverable FrameTime error must retain the resume requirement"
        );
        assert!(!h.runtime.ui_model(&h.live).ready);

        // A second non-Ok window error (also recoverable FrameTime here) still
        // retains the resume requirement; nothing advances on the error path.
        let err = h.runtime.execute_window(f64::NAN).unwrap_err();
        assert!(matches!(
            err,
            NormalRuntimeError::Session(NormalSessionError::Advance(SimError::FrameTime(
                FrameTimeError::NonFinite
            )))
        ));
        assert!(h.runtime.resume_after_hidden_for_test());

        // While the resume requirement is pending, ordinary invalid/huge
        // elapsed deltas are not fed to authority: the mandatory window is
        // always 0.0 and succeeds with zero ticks, then clears the flag.
        for bad in [f64::NAN, -0.5, f64::INFINITY, 5.0] {
            h.runtime.observe_visibility(false);
            h.runtime.observe_visibility(true);
            assert!(h.runtime.resume_after_hidden_for_test());
            let report = h
                .runtime
                .advance_frame(bad, &h.live)
                .expect("mandatory 0.0 window ignores the ordinary delta")
                .expect("visible report");
            assert_eq!(report.planned_ticks, 0);
            assert_eq!(report.ticks_executed, 0);
            assert_eq!(report.tick, tick_before);
            assert!(!h.runtime.resume_after_hidden_for_test());
            assert!(h.runtime.fatal_error().is_none());
            assert_eq!(h.runtime.session_tick(), tick_before);
            assert_eq!(h.runtime.hero_position_raw(), pos_before);
            assert_eq!(h.runtime.pending_input_count(), 0);
        }

        // Next ordinary bounded visible frame advances exactly one tick.
        let next = h
            .advance(TICK)
            .expect("ordinary frame")
            .expect("visible report");
        assert_eq!(next.planned_ticks, 1);
        assert_eq!(next.ticks_executed, 1);
        assert_eq!(next.tick, tick_before + 1);
        assert_eq!(h.runtime.hero_position_raw(), pos_before);
    }

    #[test]
    fn resume_requirement_stays_pending_while_hidden() {
        let mut h = DirectHarness::new();
        let _skill = reach_playing_hud(&mut h);
        h.runtime.observe_visibility(false);
        assert!(!h.runtime.visible_for_test());
        assert!(!h.runtime.resume_after_hidden_for_test());
        assert!(h.advance(5.0).unwrap().is_none());
        assert!(!h.runtime.resume_after_hidden_for_test());
        h.runtime.observe_visibility(true);
        assert!(h.runtime.resume_after_hidden_for_test());
        let resume = h
            .advance(5.0)
            .expect("first visible window")
            .expect("report");
        assert_eq!(resume.planned_ticks, 0);
        assert_eq!(resume.ticks_executed, 0);
        assert!(!h.runtime.resume_after_hidden_for_test());
    }
}
