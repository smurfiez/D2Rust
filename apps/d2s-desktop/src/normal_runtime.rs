//! Bounded native Classic Normal prototype runtime (app-local facade).
//!
//! This module is the desktop app's single owner of the bounded Normal
//! Sorceress session for one explicitly declared staged fixture (one `fallen1`
//! at `(140, 40)` on the curated test case; not a source director or
//! world-start coordinate claim). It is a thin application shell over the
//! existing reviewed contracts:
//!
//! - authoritative state is `d2s_host::NormalSession::new_staged` built from
//!   `d2s_content::normal_runtime::normal_static_content()` with the real
//!   `NormalStagedFixture::canonical_first_hand` plan (no pinned opening skill
//!   and no implicit card);
//! - every window is exactly one `NormalSession::advance_window` chain; no
//!   second clock, no `FixedUpdate` simulation, no renderer-driven tick and no
//!   mutable `NormalController`/`Game` escape hatch exist here;
//! - presentation frames are the immutable sealed `PublishedFrame` handles from
//!   the paired `NormalPresentationStep`; they are pushed together with a
//!   typed `ClassicHeroMotion` sidecar into the shared bounded FIFO queues
//!   consumed by the single `ClientFrameAdapter` / `ClassicLiveScenePlugin`
//!   drain. Frame and sidecar queues are always checked for capacity before a
//!   window advances; overflow is typed backpressure and never drops, reorders
//!   or keeps advancing authority without a coherent pair;
//! - keyboard input is reduced to edge/state changes through a pure physical
//!   key mapper (WASD + arrows full-deflection Q16.16 vectors normalized by
//!   `NormalMoveInput::direction`, canonical `Stop` on zero/release, Digits
//!   1/2/3 picking the actual accepted displayed opening card, Escape using the
//!   real host pause/resume transitions with lifecycle guards). Nothing is
//!   re-enqueued per render frame and command ids come from a deterministic
//!   checked presentation-input counter, never RNG.
//!
//! Scope boundaries are explicit: this is a bounded staged Normal prototype,
//! not full Act I, not a complete classic HUD, no capture/IO, no save/resume
//! UI and no targeted cast command (the world auto-casts its selected opening
//! skill; a bound-input unsupported cast path stays typed).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use bevy::prelude::Resource;
#[cfg(test)]
use d2s_bevy::AdapterStatus;
use d2s_bevy::canonical_ui_text_id;
use d2s_bevy::classic::hud::{
    ClassicHudAcceptedFrame, ClassicHudFrameMeta, ClassicHudRuntime, ClassicHudScreenKind,
};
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
    NormalCombatStatus, NormalCommandAction, NormalCommandInput, NormalHostError, NormalMoveInput,
    NormalOpeningChoiceFacts, NormalOpeningOfferFacts, NormalPresentationStep, NormalSession,
    NormalSessionError, NormalStatusError, opening_skill_title_text_id,
};
use d2s_sim::game::{NormalFixtureOpening, NormalGameInit, NormalStagedFixture};
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::movement::{MotionStage, MovementError};
use d2s_sim::normal_world::StagedSpawnRequest;
#[cfg(test)]
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{UiRevision, WorldFacing, WorldPosition};
use d2s_sim::{CommandId, SessionId};

// Declared as a child module of the runtime adapter so the new typed HUD
// mapping/adapter lives in its own file without editing the integration-owned
// entrypoint module declarations; the frontend reaches it through the typed
// `NormalRuntime` methods below.
#[path = "normal_hud.rs"]
pub(crate) mod normal_hud;

use self::normal_hud::{classic_hud_accepted_frame, classic_hud_frame_meta};
/// Honest product identity shown in the window title and console diagnostics.
pub const PROTOTYPE_LABEL: &str = "bounded staged Normal prototype";
/// Base native window title before dynamic status is appended.
pub const PROTOTYPE_WINDOW_TITLE: &str = "D2Rust - bounded staged Normal prototype";
/// Documented safe default seed for this named staged fixture (the seed only
/// selects deterministic gameplay RNG streams; no wall clock is ever read).
pub const DEFAULT_PROTOTYPE_SEED: u32 = 0x00D2_0001;
/// Deterministic prototype session id (fresh generation zero via
/// `NormalGameInit::fresh_start`).
pub const PROTOTYPE_SESSION_ID: u64 = 1;
/// Stable curated-test actor id for the single staged Fallen.
pub const PROTOTYPE_FALLEN1_ID: u32 = 1;
/// Curated declared Fallen position in world units `(140, 40)`.
pub const PROTOTYPE_FALLEN1_X: i32 = 140;
/// Curated declared Fallen position in world units `(140, 40)`.
pub const PROTOTYPE_FALLEN1_Y: i32 = 40;
/// Fixed capacity of both shared presentation queues (frames and sidecars).
/// One bounded drain window; small enough that backlog is visible as typed
/// backpressure instead of hidden latency.
pub const PROTOTYPE_QUEUE_CAPACITY: usize = 8;
/// Full-deflection keyboard raw component (Q16.16 `1.0`).
pub const FULL_DEFLECTION_RAW: i32 = 65_536;

/// Curated one-Fallen staged fixture used by the prototype entrypoint.
///
/// `(140, 40)` with west-facing staging is an explicitly declared test case,
/// not a claim about source world-start coordinates or director behavior.
pub fn prototype_staged_fixture() -> Result<NormalStagedFixture, NormalRuntimeError> {
    let position =
        WorldPosition::from_units(PROTOTYPE_FALLEN1_X, PROTOTYPE_FALLEN1_Y).map_err(|error| {
            NormalRuntimeError::InvalidFixturePosition {
                detail: error.to_string(),
            }
        })?;
    let spawn = StagedSpawnRequest::new(
        MonsterId::new(PROTOTYPE_FALLEN1_ID),
        MonsterKind::Fallen1,
        position,
        WorldFacing::WEST,
    );
    Ok(NormalStagedFixture::canonical_first_hand(vec![spawn]))
}

/// Numeric semantic appearance mapping from the host IDs to the bounded live
/// scene actor roles. No host ID is hardcoded in `d2s-bevy`.
pub const fn prototype_scene_profile() -> ClassicLiveSceneProfile {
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

/// Numeric semantic appearance mapping for the three closed primary opening
/// projectile skills, built from the host's own exported visual constants.
/// No numeric projectile ID or asset path is hardcoded in `d2s-bevy`.
pub const fn prototype_projectile_appearance() -> ClassicLiveProjectileAppearance {
    ClassicLiveProjectileAppearance::new(
        d2s_host::FIRE_BOLT_PROJECTILE_VISUAL_ID.get(),
        d2s_host::NORMAL_PROJECTILE_VARIANT,
        d2s_host::CHARGED_BOLT_PROJECTILE_VISUAL_ID.get(),
        d2s_host::NORMAL_PROJECTILE_VARIANT,
        d2s_host::ICE_BOLT_PROJECTILE_VISUAL_ID.get(),
        d2s_host::NORMAL_PROJECTILE_VARIANT,
    )
}

/// Semantic keyboard key handled by the prototype input mapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PrototypeKey {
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
    Space,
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

impl PrototypeKey {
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
            Self::Digit1 | Self::Digit2 | Self::Digit3 | Self::Escape | Self::Space => None,
        }
    }
}

/// Pure physical-key-state to canonical Q16.16 direction mapper.
///
/// Tracks the exact held physical keys (so releasing `W` while `ArrowUp` is
/// still held keeps moving up). The logical vector uses the explicit
/// full-deflection axis constants: Up `(0, -65536)`, Down `(0, 65536)`, Left
/// `(-65536, 0)`, Right `(65536, 0)`. Diagonals are passed to
/// [`NormalMoveInput::direction`] which normalizes them through canonical
/// geometry; an exactly opposing combination yields the zero vector and the
/// canonical `Stop` input. No vector is rounded to a cardinal or replaced by
/// east.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldDirectionState {
    held: BTreeSet<PhysicalDirKey>,
}

impl HeldDirectionState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one physical key edge if it maps to a direction key.
    /// Returns `true` when the held physical-key set changed.
    pub fn apply_key(&mut self, key: PrototypeKey, pressed: bool) -> bool {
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
    /// explicit `Stop` input, any non-zero full-deflection vector is validated
    /// and normalized through [`NormalMoveInput::direction`].
    pub fn canonical_move_input(&self) -> Result<NormalMoveInput, MovementError> {
        let (x, y) = self.raw_vector();
        if x == 0 && y == 0 {
            Ok(NormalMoveInput::stop())
        } else {
            NormalMoveInput::direction(x, y)
        }
    }

    /// The canonical command vector the latest dispatched edge should represent
    /// (zero is the stop vector).
    fn normalized_vector_signature(&self) -> (i32, i32) {
        self.raw_vector()
    }
}

/// Application-level typed action for unavailable-screen diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalUiAction {
    Move,
    PickOpeningCard,
    PickNormalOfferCard,
    #[allow(dead_code)]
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

/// Typed runtime failure (recoverable input rejections are returned visibly
/// but only session/renderer/queue/protocol failures latch a fatal halt).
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
    CombatStatus(NormalStatusError),
    CombatStatusIdentity {
        snapshot: PresentSnapshotId,
    },
    // Constructed by the typed HUD adapter seam and its unit tests; the
    // frontend wiring (owned separately) reaches these through the runtime.
    #[allow(dead_code)]
    Hud {
        detail: String,
    },
    #[allow(dead_code)]
    HudRuntime {
        detail: String,
    },
    #[allow(dead_code)]
    HudIdentity {
        snapshot: PresentSnapshotId,
        reason: &'static str,
    },
    Renderer {
        detail: String,
    },
    RendererOutOfSync {
        accepted: PresentSnapshotId,
        active: PresentSnapshotId,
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
            Self::CombatStatus(_) => "NORMAL_COMBAT_STATUS_ERROR",
            Self::CombatStatusIdentity { .. } => "NORMAL_COMBAT_STATUS_IDENTITY",
            Self::Hud { .. } => "NORMAL_HUD_ERROR",
            Self::HudRuntime { .. } => "NORMAL_HUD_RUNTIME_ERROR",
            Self::HudIdentity { .. } => "NORMAL_HUD_IDENTITY_ERROR",
            Self::Renderer { .. } => "NORMAL_RENDERER_ERROR",
            Self::RendererOutOfSync { .. } => "NORMAL_RENDERER_OUT_OF_SYNC",
        }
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
            Self::Session(error) => match error {
                NormalSessionError::Input(d2s_host::NormalInputError::AdmissionRejected(
                    rejection,
                )) => {
                    write!(f, "normal session input failed: {}", rejection)?;
                    for reason in &rejection.reasons {
                        write!(
                            f,
                            ": {} (command id {})",
                            reason.kind,
                            reason.command_id.get()
                        )?;
                    }
                    Ok(())
                }
                other => write!(f, "{other}"),
            },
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
                "accepted Normal offer UI does not exactly match its sealed same-publication offer sidecar for snapshot {snapshot:?}"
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
            Self::CombatStatus(error) => {
                write!(f, "bounded Normal combat status failed: {error}")
            }
            Self::CombatStatusIdentity { snapshot } => write!(
                f,
                "bounded Normal combat status has no matching sealed publication for accepted snapshot {snapshot:?}"
            ),
            Self::Hud { detail } => write!(f, "bounded Classic HUD frame rejected: {detail}"),
            Self::HudRuntime { detail } => {
                write!(
                    f,
                    "bounded Classic HUD runtime rejected the frame: {detail}"
                )
            }
            Self::HudIdentity { snapshot, reason } => write!(
                f,
                "bounded Classic HUD frame identity drift at snapshot {snapshot:?}: {reason}"
            ),
            Self::Renderer { detail } => {
                write!(f, "classic live scene rejected presentation: {detail}")
            }
            Self::RendererOutOfSync { accepted, active } => write!(
                f,
                "live scene active snapshot {active:?} does not match accepted snapshot {accepted:?}"
            ),
        }
    }
}

impl std::error::Error for NormalRuntimeError {}

/// Startup-phase typed error (pack/provenance preparation before any window or
/// runtime app exists).
#[derive(Debug)]
pub enum NormalStartupError {
    ClassicLive(d2s_bevy::ClassicLiveSceneError),
    Normal(NormalRuntimeError),
}

impl NormalStartupError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ClassicLive(_) => "CLASSIC_PACK_PREPARE_ERROR",
            Self::Normal(error) => error.code(),
        }
    }
}

impl std::fmt::Display for NormalStartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ClassicLive(error) => write!(f, "classic live pack preparation failed: {error}"),
            Self::Normal(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for NormalStartupError {}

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

/// UI model computed from the accepted presentation frame + real live-scene
/// status. `ready` is true only when a validated keyframe has been accepted by
/// the client cursor and the actual classic live scene is actively rendering
/// that exact snapshot (never set from a prepared/started flag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalUiModel {
    pub title: String,
    pub console_line: String,
    pub console_changed: bool,
    pub ready: bool,
    pub accepted_snapshot: Option<PresentSnapshotId>,
    pub screen_class: Option<UiScreenClass>,
    pub error_description: Option<String>,
    /// Whether the bounded Classic HUD frame for the accepted snapshot is
    /// actually installed in the live [`ClassicHudRuntime`] (false for the
    /// legacy no-HUD [`NormalRuntime::ui_model`] diagnostics path).
    pub hud_ready: bool,
    /// True when an accepted UI exists with no fault but its bounded Classic
    /// HUD frame is not yet installed (queued/pending or cleared). Readiness
    /// stays false until the actual frame is installed.
    pub hud_pending: bool,
}

/// Bounded shared sealed-frame queue handle. The same `Arc<Mutex<...>>` is held
/// by the runtime producer and the single `ClientFrameAdapter` consumer.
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
        // The adapter coalesces requests per recovery latch; the runtime
        // services this flag once per latch (never per render frame) by calling
        // the presentation-only `NormalSession::request_keyframe` hint.
        self.keyframe_request_pending.store(true, Ordering::SeqCst);
        KeyframeRecoveryAdvice::Scheduled
    }
}

/// Bounded shared motion-sidecar cursor handle paired one-to-one with the
/// shared sealed-frame queue.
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
    /// facts/status) when this published frame embedded or legally inherited a
    /// Normal level-2 offer (for example delta.ui None with the unchanged hand).
    /// `None` for every non-offer frame.
    normal_offer: Option<NormalOfferPresentation>,
    /// Validated read-only status captured from the *same* immutable
    /// authoritative borrow as the sealed frame at publication time. This copy
    /// is the only status source for the corresponding accepted HUD frame;
    /// the current controller view is never read later to build it.
    #[allow(dead_code)]
    combat_status: NormalCombatStatus,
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

/// Bounded application facade owning the single Normal session, the shared
/// bounded frame/motion queues and the deterministic prototype input mapper.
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
    hud_expected_meta: Option<ClassicHudFrameMeta>,
    input: InputState,
    next_command_id_raw: u64,
    fault: Option<NormalRuntimeError>,
    visible_error: Option<NormalRuntimeError>,
    last_window: Option<NormalWindowReport>,
    last_flush_window: Option<NormalWindowReport>,
    #[cfg(test)]
    last_ui_model: Option<NormalUiModel>,
    last_console_line: String,
    keyframe_hints_serviced: u64,
    frames_queued_total: u64,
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

impl NormalRuntime {
    /// Build the fresh bounded Normal staged prototype session from the
    /// compiled-in verified `d2s-content` normal-runtime bundle. All validation
    /// (content, session/generation/seed, staged fixture, bounded queues) runs
    /// before any Bevy app/window is constructed.
    pub fn new(seed: u32) -> Result<Self, NormalRuntimeError> {
        let content = normal_static_content().map_err(NormalRuntimeError::Content)?;
        let fixture = prototype_staged_fixture()?;
        Self::from_content_and_fixture(seed, &content, fixture)
    }

    #[cfg(test)]
    pub(crate) fn new_with_fixture_for_test(
        seed: u32,
        fixture: NormalStagedFixture,
    ) -> Result<Self, NormalRuntimeError> {
        let content = normal_static_content().map_err(NormalRuntimeError::Content)?;
        Self::from_content_and_fixture(seed, &content, fixture)
    }

    fn from_content_and_fixture(
        seed: u32,
        content: &ValidatedNormalContentBundle,
        fixture: NormalStagedFixture,
    ) -> Result<Self, NormalRuntimeError> {
        let session_id = SessionId::new(PROTOTYPE_SESSION_ID)
            .map_err(|_| NormalRuntimeError::InvalidSessionId)?;
        let mut session = NormalSession::new_staged(
            NormalGameInit::fresh_start(seed, session_id),
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
            fixture,
        )
        .map_err(NormalRuntimeError::SessionInit)?;
        // Explicit same-publication bounded combat-status opt-in. Failure is
        // typed and leaves the constructed session's authority/timing
        // untouched; no app or placeholder status is created.
        session
            .enable_bounded_combat_status_presentation()
            .map_err(NormalRuntimeError::CombatStatus)?;
        let frame_queue = BoundedSealedFrameQueue::new(PROTOTYPE_QUEUE_CAPACITY).map_err(|e| {
            NormalRuntimeError::QueueConfig {
                detail: e.to_string(),
            }
        })?;
        let motion_queue = ClassicLiveMotionQueue::with_capacity(PROTOTYPE_QUEUE_CAPACITY)
            .map_err(|e| NormalRuntimeError::QueueConfig {
                detail: e.to_string(),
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
            hud_expected_meta: None,
            input: InputState::default(),
            next_command_id_raw: 1,
            fault: None,
            visible_error: None,
            last_window: None,
            last_flush_window: None,
            #[cfg(test)]
            last_ui_model: None,
            last_console_line: String::new(),
            keyframe_hints_serviced: 0,
            frames_queued_total: 0,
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
    /// motion queue. The returned cursor drains the exact same FIFO state the
    /// runtime producer pushes into.
    pub fn motion_source(&self) -> d2s_bevy::ClassicLiveMotionSource {
        d2s_bevy::ClassicLiveMotionSource::new(SharedMotionCursor {
            queue: self.motion_queue.clone(),
            poisoned: self.queue_poisoned.clone(),
        })
    }

    /// Read-only adapter diagnostics handle shared with the app.
    #[cfg(test)]
    pub fn adapter_status(&self) -> AdapterStatus {
        self.adapter_shared.snapshot()
    }

    /// Current deterministic presentation-input command counter (the next id
    /// to be allocated), for diagnostics/tests.
    #[cfg(test)]
    pub fn next_command_id_raw(&self) -> u64 {
        self.next_command_id_raw
    }

    /// Serviced presentation keyframe-hint count (one per adapter latch
    /// request, never per render frame).
    #[cfg(test)]
    pub fn keyframe_hints_serviced(&self) -> u64 {
        self.keyframe_hints_serviced
    }

    /// Number of presentation pairs pushed to the shared queues so far.
    #[cfg(test)]
    pub fn frames_queued_total(&self) -> u64 {
        self.frames_queued_total
    }

    /// Current fatal halt, if any. A fatal runtime never advances authority
    /// again and never claims readiness.
    #[cfg(test)]
    pub fn fatal_error(&self) -> Option<&NormalRuntimeError> {
        self.fault.as_ref()
    }

    /// Last non-fatal visible input/backpressure diagnostic, if any.
    #[cfg(test)]
    pub fn visible_error(&self) -> Option<&NormalRuntimeError> {
        self.visible_error.as_ref()
    }

    /// Last completed authoritative window report (includes canonical zero
    /// flushes).
    #[cfg(test)]
    pub fn last_window_report(&self) -> Option<&NormalWindowReport> {
        self.last_window.as_ref()
    }

    /// Last canonical zero-second admitted-input flush executed immediately
    /// before an Escape pause/resume transition.
    #[cfg(test)]
    pub fn last_flush_report(&self) -> Option<&NormalWindowReport> {
        self.last_flush_window.as_ref()
    }

    /// Last computed UI model (updated by the app's ordered status system).
    #[cfg(test)]
    pub fn last_ui_model(&self) -> Option<&NormalUiModel> {
        self.last_ui_model.as_ref()
    }

    /// Authoritative tick (read-only status accessor).
    #[cfg(test)]
    pub fn session_tick(&self) -> u64 {
        self.session.view().tick().get()
    }

    /// Authoritative UI revision (read-only status accessor).
    #[cfg(test)]
    pub fn session_ui_revision(&self) -> u64 {
        self.session.view().ui_revision().get()
    }

    /// Authoritative play-state diagnostic name.
    #[cfg(test)]
    pub fn session_play_state_name(&self) -> &'static str {
        self.session.view().state().name()
    }

    /// Pending logical input events still queued in the host receiver.
    #[cfg(test)]
    pub fn pending_input_count(&self) -> usize {
        self.session.pending_input_count()
    }

    /// Presentation epoch from the controller's non-authoritative recovery
    /// hint (incremented once by adoption and once per serviced latch hint).
    #[cfg(test)]
    pub fn presentation_epoch(&self) -> u64 {
        self.session.presentation_epoch()
    }

    /// Current canonical host frame accumulator carry, in seconds.
    #[cfg(test)]
    pub fn clock_carry_seconds(&self) -> f64 {
        self.session.clock().carry_seconds()
    }

    /// Canonical gameplay RNG draw count (read-only status).
    #[cfg(test)]
    pub fn gameplay_draws(&self) -> u64 {
        self.session.view().gameplay_draws()
    }

    /// Canonical named RNG stream snapshots (read-only status).
    #[cfg(test)]
    pub fn hero_motion_stage(&self) -> MotionStage {
        self.session
            .view()
            .normal()
            .expect("session is verified Normal")
            .movement
            .stage()
    }

    /// Raw Q16.16 authoritative hero position (read-only status).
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

    /// Selected opening skill mirror (read-only status), if picked.
    #[cfg(test)]
    pub fn selected_opening_skill(&self) -> Option<OpeningSkill> {
        self.session
            .view()
            .hero()
            .action
            .as_ref()
            .map(|action| action.skill)
    }

    /// Read-only accepted immutable Normal level-2 offer presentation (checked
    /// DTO frame plus same-publication facts/status), available only when the
    /// adapter-accepted UI snapshot is `UiScreenSemanticView::NormalOffer` and
    /// exactly matches its sealed app sidecar at the accepted UI revision.
    ///
    /// This accessor is for read-only presentation/focus (for example the
    /// view-only `FocusCard` UI action); it never selects a card, enqueues a
    /// command or mutates authority. Input must use the typed
    /// [`Self::handle_normal_offer_pick`] / [`Self::handle_normal_offer_skip`]
    /// paths.
    #[allow(dead_code)]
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

    /// Current authoritative projectile count in the bounded staged world.
    #[cfg(test)]
    pub fn world_projectile_count(&self) -> usize {
        self.session
            .view()
            .normal_world_view()
            .map(|view| view.projectiles.len())
            .unwrap_or(0)
    }

    /// Read-only authoritative view for tests/status inspection (never a
    /// mutable controller or `Game` access).
    #[cfg(test)]
    pub(crate) fn session_view(&self) -> d2s_sim::GameView<'_> {
        self.session.view()
    }

    #[cfg(test)]
    pub(crate) fn pending_inputs_for_test(&self) -> Vec<NormalCommandInput> {
        self.session.pending_inputs().cloned().collect()
    }

    #[cfg(test)]
    pub(crate) fn enqueue_input_for_test(
        &mut self,
        input: NormalCommandInput,
    ) -> Result<(), NormalRuntimeError> {
        self.session
            .enqueue_input(input)
            .map_err(NormalRuntimeError::Input)
    }

    #[cfg(test)]
    pub(crate) fn queue_lengths_for_test(&self) -> Result<(usize, usize), NormalRuntimeError> {
        // Motion then frame acquisition order, one lock at a time (no nested
        // guards), matching the producer/consumer lock order.
        let motion_len = {
            let motion = self
                .motion_queue
                .lock()
                .map_err(|_| NormalRuntimeError::QueuePoisoned { queue: "motion" })?;
            motion.len()
        };
        let frame_len = {
            let frame = self
                .frame_queue
                .lock()
                .map_err(|_| NormalRuntimeError::QueuePoisoned {
                    queue: "sealed frame",
                })?;
            frame.len()
        };
        Ok((frame_len, motion_len))
    }

    #[cfg(test)]
    pub(crate) fn push_sealed_frame_for_hud_fault_test(&self, frame: Arc<PublishedFrame>) {
        self.frame_queue
            .lock()
            .expect("HUD fault test locks sealed frame queue")
            .push(frame)
            .expect("HUD fault test queue has capacity");
    }

    #[cfg(test)]
    pub(crate) fn poison_frame_queue_for_test(&self) {
        let queue = self.frame_queue.clone();
        let _ = std::thread::spawn(move || {
            let _guard = queue.lock().expect("test locks frame queue before panic");
            panic!("intentional test poison of sealed frame queue");
        })
        .join();
    }

    #[cfg(test)]
    pub(crate) fn poison_motion_queue_for_test(&self) {
        let queue = self.motion_queue.clone();
        let _ = std::thread::spawn(move || {
            let _guard = queue.lock().expect("test locks motion queue before panic");
            panic!("intentional test poison of live motion queue");
        })
        .join();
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

    /// Whether new key presses may be interpreted from focus state. An
    /// initial or observed unfocused window (`Some(false)`) ignores presses;
    /// releases and the focus-loss Stop remain active.
    pub(crate) fn accepts_new_key_presses(&self) -> bool {
        self.input.focus_observed != Some(false)
    }

    fn service_keyframe_hint(&mut self) {
        if !self.keyframe_request_pending.swap(false, Ordering::SeqCst) {
            return;
        }
        // A fatal halt is not allowed to mutate even presentation-only epoch
        // hints. The pending request is consumed and never serviced.
        if self.fault.is_some() {
            return;
        }
        // Presentation-only recovery hint: no authoritative state, tick, RNG,
        // ledger or UI revision changes here.
        self.session.request_keyframe();
        self.keyframe_hints_serviced = self.keyframe_hints_serviced.saturating_add(1);
    }

    fn queue_usage(&self) -> Result<(usize, usize, usize, usize), NormalRuntimeError> {
        // Fixed acquisition order is motion then sealed frame, one lock at a
        // time (no nested guards hold both mutexes together).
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

    /// Verify both shared queue mutexes are healthy before authority or input
    /// can change. A poisoned lock is latched as the immediate fatal fault
    /// before the typed error is returned.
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
        // Preflight both bounded queues one lock at a time in the fixed
        // motion-then-frame order; never hold nested guards.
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
        // Push in the same fixed order. Both capacities were verified above;
        // this runtime has one producer and one consumer on the same thread,
        // so a push can only fail on an unexpected lock poison.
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
        // Defensive validation of the paired sidecar identity against the
        // sealed frame header identity (no re-creation outside the accepted
        // paired step).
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
        let hero_mode = hero_mode_for_stage(step.hero_motion().stage());
        let snapshot = Self::base_snapshot_from_step(step);
        let tick = PresentTick(header.tick.0);
        // Fallen1 uses the bounded Nu sidecar policy only after the verified
        // staged marker above. The sidecar stays bounded idle NU and can never
        // request or override an attack; accepted authoritative `TimedAttack`
        // metadata on the frame itself selects exact real Fallen1 A1/A2
        // frames, while unsupported actor/layout attacks stay typed renderer
        // errors.
        Ok(ClassicHeroMotion::staged_fixture(
            opening,
            snapshot,
            tick,
            hero_mode,
            ClassicFallen1Mode::Nu,
        ))
    }

    fn publish_step(
        &mut self,
        step: &NormalPresentationStep,
        combat_status: NormalCombatStatus,
    ) -> Result<PresentSnapshotId, NormalRuntimeError> {
        let motion = Self::motion_sidecar_from_step(step)?;
        let snapshot = Self::base_snapshot_from_step(step);
        let opening = step.opening_offer().clone();
        // Current-bound sealed offer presentation when this exact frame embeds
        // UiScreen::NormalOffer. For a legal delta.ui None / exact inherited
        // keyframe preserving the same hand, the host deliberately exposes no
        // new identity; retain the previously accepted same-hand presentation
        // instead of fabricating an epoch/identity/revision.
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
                combat_status,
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

    /// Service one latch-scoped presentation keyframe request hint (if any)
    /// and inspect renderer/adapter status. Never advances authority.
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

    /// Classify the accepted rendered UI against the authoritative UI revision
    /// and play/offer state. Gameplay input and transitions require both to be
    /// current and consistent; a merely lagging frontend is a bounded typed
    /// deferral (never a fatal authority corruption) and never enqueues.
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
        let authority_revision = self.session.view().ui_revision().get();
        let authority_state = self.session.view().state().name();
        let deferred = |this: &mut NormalRuntime| {
            let error = NormalRuntimeError::InputDeferred {
                action,
                accepted_screen,
                accepted_revision,
                authority_revision,
                authority_state,
            };
            this.input_error(error)
        };
        if accepted.revision != authority_revision {
            return Err(deferred(self));
        }
        match &accepted.semantic {
            UiScreenSemanticView::Hud(hud) => {
                if !matches!(
                    self.session.view().state(),
                    d2s_sim::game::PlayState::Playing
                ) {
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
                Ok(InputBoundary::Hud { accepted })
            }
            UiScreenSemanticView::Pause => {
                if !matches!(
                    self.session.view().state(),
                    d2s_sim::game::PlayState::Paused
                ) {
                    return Err(deferred(self));
                }
                Ok(InputBoundary::Pause)
            }
            UiScreenSemanticView::LevelUp { offers } => {
                let (offer, cards) = match self.session.view().state() {
                    d2s_sim::game::PlayState::LevelUp(level) => (level.offer, level.cards.clone()),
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
                        d2s_sim::game::LevelUpOffer::OpeningFirstPick,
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
                        d2s_sim::game::LevelUpOffer::UnsupportedNonOpeningLevelUp,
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
                let authority_normal_offer = matches!(
                    self.session.view().state(),
                    d2s_sim::game::PlayState::LevelUp(level)
                        if level.offer == d2s_sim::game::LevelUpOffer::NormalLevelUp
                );
                if !authority_normal_offer {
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
                if !matches!(
                    self.session.view().state(),
                    d2s_sim::game::PlayState::Playing
                ) {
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

    /// Execute one authoritative `NormalSession::advance_window` and publish its
    /// paired step (if any) into the shared queues. Queue health and capacity
    /// are checked before the session call so a poisoned or full bounded queue
    /// latches a typed fault/backpressure without advancing authority.
    fn execute_window(
        &mut self,
        frame_seconds: f64,
    ) -> Result<NormalWindowReport, NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let (frame_len, frame_capacity, motion_len, motion_capacity) =
            self.ensure_queues_healthy()?;
        // Presentation-only hint is serviced only after fatal/queue checks.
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
            // The opted-in session retains its bounded companion for exactly
            // this publication. It is accepted only when it is the identical
            // sealed frame/identity/tick/status pair returned for this window;
            // an older "latest" companion can never be paired with a newer
            // step and the current controller is never consulted here.
            let (identity_ok, paired_status) = match self.session.latest_combat_presentation() {
                Some(companion) => {
                    let step_header = step.frame().header();
                    let companion_header = companion.frame().header();
                    let ok = std::sync::Arc::ptr_eq(companion.frame(), step.frame())
                        && companion.snapshot() == step.snapshot()
                        && companion.tick() == step.tick()
                        && companion.presentation().snapshot() == step.snapshot()
                        && companion.presentation().tick() == step.tick()
                        && companion_header.snapshot == step_header.snapshot
                        && companion_header.tick == step_header.tick;
                    (ok, Some(*companion.status()))
                }
                None => (false, None),
            };
            let snapshot = Self::base_snapshot_from_step(step);
            if !identity_ok {
                let error = NormalRuntimeError::CombatStatusIdentity { snapshot };
                self.set_fault(error.clone());
                return Err(error);
            }
            let Some(combat_status) = paired_status else {
                let error = NormalRuntimeError::CombatStatusIdentity { snapshot };
                self.set_fault(error.clone());
                return Err(error);
            };
            match self.publish_step(step, combat_status) {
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

    /// Advance the authoritative session for one app render frame using the
    /// supplied elapsed seconds (from Bevy `Time<Virtual>` on native; tests use
    /// the same `advance_window` chain). Never called in `FixedUpdate`.
    pub fn advance_frame(
        &mut self,
        frame_seconds: f64,
        live: &ClassicLiveRuntimeStatus,
    ) -> Result<NormalWindowReport, NormalRuntimeError> {
        self.observe_renderer(live);
        self.prune_presented();
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        // Latch any poisoned queue mutex before held-key reconciliation or
        // authority advancement can touch state.
        self.ensure_queues_healthy()?;
        // Reconcile one dirty held-key state only in actual Playing with the
        // accepted current-revision HUD. A pause/opening/resume frontend
        // deferral waits for the rendered frame and never enqueues stale UI
        // revisions.
        let _ = self.reconcile_held_if_ready();
        self.execute_window(frame_seconds)
    }

    /// Apply one semantic key edge (`pressed` true for press, false for
    /// release). Only edge/state changes generate a command; held keys are
    /// never re-enqueued on subsequent frames. New presses are ignored while
    /// the window is observed unfocused; releases and focus-loss Stop remain.
    pub fn handle_key_event(
        &mut self,
        key: PrototypeKey,
        pressed: bool,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
        if pressed && !self.accepts_new_key_presses() {
            return Ok(());
        }
        if let Some(_dir) = key.dir_key() {
            return self.handle_direction_key(key, pressed);
        }
        match key {
            PrototypeKey::Digit1 => {
                if pressed {
                    self.handle_pick(0)
                } else {
                    Ok(())
                }
            }
            PrototypeKey::Digit2 => {
                if pressed {
                    self.handle_pick(1)
                } else {
                    Ok(())
                }
            }
            PrototypeKey::Digit3 => {
                if pressed {
                    self.handle_pick(2)
                } else {
                    Ok(())
                }
            }
            PrototypeKey::Escape => {
                if pressed {
                    self.handle_escape()
                } else {
                    Ok(())
                }
            }
            PrototypeKey::Space => {
                if pressed {
                    self.handle_normal_offer_skip()
                } else {
                    Ok(())
                }
            }
            PrototypeKey::W
            | PrototypeKey::A
            | PrototypeKey::S
            | PrototypeKey::D
            | PrototypeKey::ArrowUp
            | PrototypeKey::ArrowDown
            | PrototypeKey::ArrowLeft
            | PrototypeKey::ArrowRight => unreachable!("direction keys handled above"),
        }
    }

    fn handle_direction_key(
        &mut self,
        key: PrototypeKey,
        pressed: bool,
    ) -> Result<(), NormalRuntimeError> {
        if !self.input.held.apply_key(key, pressed) {
            return Ok(());
        }
        let new_vector = self.input.held.normalized_vector_signature();
        if new_vector == self.input.last_dispatched_vector {
            // Releasing/cancelling back to the already dispatched vector needs
            // no command and clears any stale deferred movement latch.
            self.input.held_dirty = false;
            return Ok(());
        }
        let boundary = match self.classify_input_boundary(NormalUiAction::Move) {
            Ok(boundary) => boundary,
            Err(error) => {
                // Preserve the physical change for reconciliation once the
                // accepted HUD catches up/focus screen permits movement.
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
        let new_vector = self.input.held.normalized_vector_signature();
        if new_vector == self.input.last_dispatched_vector {
            self.input.held_dirty = false;
            return Ok(());
        }
        // Reconcile held state only in actual Playing with the accepted current
        // revision and HUD screen. Pause/opening/resume waits for publication.
        if !matches!(
            self.session.view().state(),
            d2s_sim::game::PlayState::Playing
        ) {
            return Ok(());
        }
        let authority_revision = self.session.view().ui_revision().get();
        let authority_state = self.session.view().state().name();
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

    /// Submit a typed Normal level-2 offer card pick by immutable card
    /// position (for example from the view-only `FocusCard` action or an
    /// explicit native click). This read-only-denied path allocates a command
    /// id only after the checked DTO selection intent and the host guard
    /// (`NormalOfferPresentation::validate_pick_intent`) both accept against
    /// the current authoritative view; it then enqueues the existing canonical
    /// `PickNormalLevelUpCard` action through the ordered receiver. Unsupported
    /// cards, stale UI/epoch, key/position mismatches and missing or stale
    /// sidecars fail typed with no queue, RNG, save or authority mutation.
    #[allow(dead_code)]
    pub fn handle_normal_offer_pick(
        &mut self,
        position: NormalOfferPosition,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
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

    /// Submit an explicit typed `NormalOfferSelectionIntent` (epoch, exact
    /// immutable card position/key and expected UI revision). The checked DTO
    /// frame and host guard revalidate it against the current authoritative
    /// view; stale epoch/UI revision/card key/unsupported cards fail typed
    /// before any command is queued or id allocated.
    #[allow(dead_code)]
    pub fn handle_normal_offer_pick_intent(
        &mut self,
        intent: NormalOfferSelectionIntent,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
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
                self.visible_error = None;
                Ok(())
            }
            Err(error) => Err(self.input_error(NormalRuntimeError::Input(error))),
        }
    }

    /// Submit a typed Normal level-2 offer skip for the currently accepted
    /// offer epoch/UI revision through the checked host skip guard. Skip is
    /// only allowed for an accepted current-revision NormalOffer with available
    /// authoritative skip runtime; reroll/banish have no authority command and
    /// are never invented. Authority/time/RNG/cooldown are untouched here; the
    /// existing canonical `SkipCards` command resolves between ticks on the
    /// next ordered window.
    #[allow(dead_code)]
    pub fn handle_normal_offer_skip(&mut self) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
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

    /// Submit an explicit typed skip intent (for example from a UI skip
    /// control carrying the displayed epoch/UI revision). The intent and the
    /// authoritative skip runtime are revalidated against the current view.
    #[allow(dead_code)]
    pub fn handle_normal_offer_skip_intent(
        &mut self,
        intent: NormalOfferSkipIntent,
    ) -> Result<(), NormalRuntimeError> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.ensure_queues_healthy()?;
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

    #[allow(dead_code)]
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
                self.visible_error = None;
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
                // Do not mark held keys dirty on pause: a held direction waits
                // until pause is published and is reconsidered only on resume.
                self.visible_error = None;
                Ok(())
            }
            InputBoundary::Pause => {
                self.session
                    .resume()
                    .map_err(|error| self.input_error(NormalRuntimeError::Input(error)))?;
                // Reconsider the actual held key state only once the resumed
                // HUD is accepted with the current revision.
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

    /// Observe native window focus from the Bevy system. Losing focus clears
    /// held key state and, when a movement direction was active and the
    /// accepted HUD is current, emits one canonical Stop through the accepted
    /// UI revision. It never changes pause state or authoritative meta and
    /// never auto-resumes.
    pub fn observe_focus(&mut self, focused: bool) {
        let previous = self.input.focus_observed.replace(focused);
        if previous != Some(true) || focused {
            return;
        }
        self.input.held.clear();
        let new_vector = self.input.held.normalized_vector_signature();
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
                // Preserve the pending Stop/movement difference for the next
                // consistent HUD reconciliation; no fatal on deferral.
                self.input.held_dirty = true;
            }
        }
    }

    /// Observe the bounded Classic HUD runtime's latched error (if any) and
    /// latch it as the explicit typed [`NormalRuntimeError::HudRuntime`] fault.
    /// The foundation only stores its typed apply/anchor error as diagnostic
    /// text in `last_error`; this wrapper preserves that text and makes the
    /// halt visible/typed instead of swallowing it. Never marks readiness.
    #[allow(dead_code)]
    pub fn observe_classic_hud(&mut self, hud: &ClassicHudRuntime) {
        if self.fault.is_some() {
            return;
        }
        if let Some(detail) = hud.last_error() {
            self.set_fault(NormalRuntimeError::HudRuntime {
                detail: detail.to_owned(),
            });
        }
    }

    /// Whether an existing fatal presentation latch forbids further accepted
    /// HUD frames. The publisher uses this read-only observation to distinguish
    /// a live-renderer/adapter `Ok(None)` fault from an ordinary no-new-frame
    /// update and to clear stale paint before status is drawn. It never creates,
    /// clears or replaces a controller/renderer error and never advances or
    /// recovers any presentation state.
    pub(crate) fn classic_hud_presentation_faulted(&self, live: &ClassicLiveRuntimeStatus) -> bool {
        self.fault.is_some()
            || live.error().is_some()
            || self.adapter_shared.snapshot().latch_error.is_some()
    }

    /// Latch an explicit external typed HUD failure (for example a bounded
    /// inbox push failure reported by the frontend's classic HUD system). The
    /// first fatal fault is preserved; readiness can never claim a HUD frame.
    #[allow(dead_code)]
    pub fn latch_classic_hud_error(&mut self, error: NormalRuntimeError) {
        self.set_fault(error);
    }

    /// Accepted snapshot whose bounded Classic HUD frame is actually installed
    /// and coherent in `hud`: the foundation accepted the exact expected frame
    /// metadata, holds the matching prepared plan, has no latched error, and a
    /// non-empty screen owns its root and real page assets (an explicitly
    /// empty Pause/None screen owns no root/paint assets). Returns `None` on
    /// any runtime fault, pending/queued frame, cleared HUD or mismatch.
    pub fn classic_hud_installed_snapshot(
        &self,
        hud: &ClassicHudRuntime,
    ) -> Option<PresentSnapshotId> {
        if self.fault.is_some() {
            return None;
        }
        let expected = self.hud_expected_meta?;
        if hud.last_error().is_some() {
            return None;
        }
        if hud.last_accepted() != Some(expected) {
            return None;
        }
        let plan = hud.current_plan()?;
        if plan.meta != expected {
            return None;
        }
        let installed = match plan.screen {
            ClassicHudScreenKind::PlayingHud | ClassicHudScreenKind::OpeningFirstHand => {
                !plan.paint.is_empty() && hud.root_entity().is_some() && hud.page_assets().is_some()
            }
            ClassicHudScreenKind::NormalOffer => {
                let status = self.adapter_shared.snapshot();
                let ui = status.last_ui?;
                let Some(UiScreenSemanticView::NormalOffer(accepted)) = ui.semantic.as_ref() else {
                    return None;
                };
                let coherent = plan
                    .normal_offer
                    .as_ref()
                    .is_some_and(|installed| installed.frame() == accepted.frame().as_ref())
                    && hud.root_entity().is_some()
                    && hud.page_assets().is_some()
                    && hud
                        .normal_offer_scene()
                        .is_some_and(|scene| scene.cards().len() == 3);
                if coherent {
                    return status.accepted_snapshot;
                }
                return None;
            }
            ClassicHudScreenKind::PausedEmpty | ClassicHudScreenKind::HiddenEmpty => {
                plan.paint.is_empty() && hud.root_entity().is_none()
            }
        };
        installed.then_some(expected.snapshot())
    }

    /// Typed read-only HUD frame getter for the frontend's ordered HUD stage.
    ///
    /// Returns `Ok(Some(frame))` only after the adapter fully accepted the
    /// frame, the live Classic scene is actively rendering that exact accepted
    /// snapshot, a same-publication combat-status copy exists for it, and the
    /// frame meta/UI revision/screen/offer structure validates. It reads the
    /// adapter-accepted `UiSnapshotView` only (never pending/raw UI), records
    /// the expected frame metadata, and returns `Ok(None)` when no new frame is
    /// needed (or the runtime is already faulted). Any invalid/mismatched
    /// state latches a typed [`NormalRuntimeError`], returns `Err`, and the
    /// caller is expected to clear the bounded HUD; readiness stays false.
    ///
    /// This method never pushes to an inbox, touches Bevy assets/entities or
    /// spawns a camera; the frontend owns those presentation steps.
    #[allow(dead_code)]
    pub fn classic_hud_frame_for_accepted(
        &mut self,
        live: &ClassicLiveRuntimeStatus,
        hud: &ClassicHudRuntime,
    ) -> Result<Option<ClassicHudAcceptedFrame>, NormalRuntimeError> {
        if self.fault.is_some() {
            return Ok(None);
        }
        if let Some(detail) = hud.last_error() {
            let error = NormalRuntimeError::HudRuntime {
                detail: detail.to_owned(),
            };
            self.set_fault(error.clone());
            return Err(error);
        }
        if live.error().is_some() {
            // The existing renderer observer latches the typed live error;
            // never build a HUD frame for a failed/stale live scene.
            return Ok(None);
        }
        let adapter = self.adapter_shared.snapshot();
        if adapter.latch_error.is_some()
            || adapter.needs_keyframe
            || adapter.recovery_request_outstanding
        {
            return Ok(None);
        }
        let Some(accepted) = adapter.accepted_snapshot else {
            return Ok(None);
        };
        let Some(ui) = adapter.last_ui else {
            return Ok(None);
        };
        if matches!(ui.semantic, Some(UiScreenSemanticView::NormalOffer(_))) {
            // Existing Classic world rendering still renders the frozen
            // simulation scene. The normal offer HUD is installed separately
            // through the checked frame adapter below.
        }
        let Some(active) = live.active() else {
            return Ok(None);
        };
        if active.snapshot != accepted {
            return Ok(None);
        }
        let Some(meta) = self.presented.get(&accepted).cloned() else {
            let error = NormalRuntimeError::CombatStatusIdentity { snapshot: accepted };
            self.set_fault(error.clone());
            return Err(error);
        };
        let hud_meta_input = match &ui.semantic {
            Some(UiScreenSemanticView::NormalOffer(offer)) => {
                let identity = offer.frame().identity();
                let source = identity.snapshot();
                (
                    PresentSnapshotId::new(
                        PresentSessionId(source.session.0),
                        PresentGenerationId(source.generation.0),
                        source.seq,
                    ),
                    identity.tick().get(),
                )
            }
            _ => (accepted, meta.tick_raw),
        };
        let hud_meta = match classic_hud_frame_meta(hud_meta_input.0, hud_meta_input.1, ui.revision)
        {
            Ok(meta) => meta,
            Err(error) => {
                let error = NormalRuntimeError::Hud {
                    detail: error.to_string(),
                };
                self.set_fault(error.clone());
                return Err(error);
            }
        };
        if let Some(last) = self.hud_expected_meta
            && let Err(reason) = classic_hud_meta_transition(last, hud_meta)
        {
            let error = NormalRuntimeError::HudIdentity {
                snapshot: accepted,
                reason,
            };
            self.set_fault(error.clone());
            return Err(error);
        }
        if self.hud_expected_meta == Some(hud_meta)
            && self.classic_hud_installed_snapshot(hud) == Some(accepted)
        {
            return Ok(None);
        }
        let frame =
            match classic_hud_accepted_frame(hud_meta, &meta.combat_status, ui, &meta.opening) {
                Ok(frame) => frame,
                Err(error) => {
                    let error = NormalRuntimeError::Hud {
                        detail: error.to_string(),
                    };
                    self.set_fault(error.clone());
                    return Err(error);
                }
            };
        self.hud_expected_meta = Some(hud_meta);
        Ok(Some(frame))
    }

    /// Compute the typed UI model and diagnostics from the accepted frame UI
    /// and the actual live-scene status. This is also the observer that halts
    /// advancement when the renderer reports a sticky error. Legacy no-HUD
    /// diagnostics path; the integrated app calls [`Self::ui_model_with_hud`]
    /// so readiness also requires the actual installed bounded HUD frame.
    pub fn ui_model(&mut self, live: &ClassicLiveRuntimeStatus) -> NormalUiModel {
        self.ui_model_internal(live, None)
    }

    /// Compute the typed UI model with the bounded Classic HUD readiness gate:
    /// `ready` additionally requires the actual accepted HUD frame to be
    /// installed and anchored to the accepted snapshot in `hud`. While the
    /// frame is queued/pending or the HUD was cleared, readiness is false and
    /// the model carries the explicit pending marker.
    #[allow(dead_code)]
    pub fn ui_model_with_hud(
        &mut self,
        live: &ClassicLiveRuntimeStatus,
        hud: &ClassicHudRuntime,
    ) -> NormalUiModel {
        self.observe_classic_hud(hud);
        self.ui_model_internal(live, Some(hud))
    }

    fn ui_model_internal(
        &mut self,
        live: &ClassicLiveRuntimeStatus,
        hud: Option<&ClassicHudRuntime>,
    ) -> NormalUiModel {
        self.observe_renderer(live);
        let status = self.adapter_shared.snapshot();
        let accepted = status.accepted_snapshot;
        let hud_installed = hud.and_then(|hud| self.classic_hud_installed_snapshot(hud));
        let mut ready = false;
        let mut screen_class = None;
        let mut error_description = None;
        let body;

        if let Some(fault) = &self.fault {
            error_description = Some(format!("{}: {}", fault.code(), fault));
            body = format!("ERROR {}: {}", fault.code(), fault);
        } else if let Some(snapshot) = accepted {
            let screen_ready = if let Some(ui) = &status.last_ui {
                let presented_meta_for_ready = self.presented.get(&snapshot).cloned();
                let screen_ready = ui.semantic.as_ref().is_some_and(|semantic| {
                    semantic_supports_ready(
                        semantic,
                        presented_meta_for_ready.as_ref().map(|meta| &meta.opening),
                        presented_meta_for_ready
                            .as_ref()
                            .and_then(|meta| meta.normal_offer.as_ref()),
                        ui.revision,
                    )
                });
                match ui.semantic.clone() {
                    Some(UiScreenSemanticView::Hud(hud)) => {
                        screen_class = Some(UiScreenClass::Hud);
                        if hud.life == 0 {
                            body = format!(
                                "HUD tick={} ui_rev={} life={}/{} mana={}/{} level={} xp={}/{} kills={} elapsed_ticks={} DEAD (no further ticks; restart required)",
                                self.presented_tick(snapshot),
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
                                "HUD tick={} ui_rev={} life={}/{} mana={}/{} level={} xp={}/{} kills={} elapsed_ticks={}",
                                self.presented_tick(snapshot),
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
                    Some(UiScreenSemanticView::Pause) => {
                        screen_class = Some(UiScreenClass::Pause);
                        body = format!(
                            "PAUSED tick={} ui_rev={} (no ticks advance; press Escape to resume)",
                            self.presented_tick(snapshot),
                            ui.revision
                        );
                    }
                    Some(UiScreenSemanticView::LevelUp { offers }) => {
                        screen_class = Some(UiScreenClass::LevelUp);
                        match presented_meta_for_ready {
                            None => {
                                let fault = NormalRuntimeError::PresentedMetaMissing { snapshot };
                                error_description = Some(format!("{}: {}", fault.code(), fault));
                                self.set_fault(fault.clone());
                                ready = false;
                                body = format!("ERROR {}: {}", fault.code(), fault);
                            }
                            Some(meta) => match &meta.opening {
                                NormalOpeningOfferFacts::OpeningFirstPick(choices) => {
                                    if opening_choices_match_offers(choices, &offers) {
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
                                        error_description =
                                            Some(format!("{}: {}", fault.code(), fault));
                                        self.set_fault(fault.clone());
                                        ready = false;
                                        body = format!("ERROR {}: {}", fault.code(), fault);
                                    }
                                }
                                NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp => {
                                    body = format!(
                                        "UNSUPPORTED non-opening level-up offer tick={} ui_rev={} (no card can be granted; run frozen)",
                                        meta.tick_raw, ui.revision
                                    );
                                }
                                NormalOpeningOfferFacts::NotDisplayed => {
                                    let fault =
                                        NormalRuntimeError::OpeningFactsMissing { snapshot };
                                    error_description =
                                        Some(format!("{}: {}", fault.code(), fault));
                                    self.set_fault(fault.clone());
                                    ready = false;
                                    body = format!("ERROR {}: {}", fault.code(), fault);
                                }
                                NormalOpeningOfferFacts::NormalLevelUp => {
                                    let fault =
                                        NormalRuntimeError::NormalOfferUiMismatch { snapshot };
                                    error_description =
                                        Some(format!("{}: {}", fault.code(), fault));
                                    self.set_fault(fault.clone());
                                    ready = false;
                                    body = format!("ERROR {}: {}", fault.code(), fault);
                                }
                            },
                        }
                    }
                    Some(UiScreenSemanticView::NormalOffer(offer)) => {
                        screen_class = Some(UiScreenClass::NormalOffer);
                        match presented_meta_for_ready {
                            None => {
                                let fault = NormalRuntimeError::PresentedMetaMissing { snapshot };
                                error_description = Some(format!("{}: {}", fault.code(), fault));
                                self.set_fault(fault.clone());
                                ready = false;
                                body = format!("ERROR {}: {}", fault.code(), fault);
                            }
                            Some(meta) => match (&meta.opening, &meta.normal_offer) {
                                (NormalOpeningOfferFacts::NormalLevelUp, Some(presentation))
                                    if presentation.frame() == offer.frame().as_ref()
                                        && presentation.frame().identity().ui_revision()
                                            == ui.revision =>
                                {
                                    body = normal_offer_body(
                                        offer.frame().as_ref(),
                                        meta.tick_raw,
                                        ui.revision,
                                    );
                                    ready = hud.is_none() && live.active().is_some();
                                }
                                (NormalOpeningOfferFacts::NotDisplayed, _) => {
                                    let fault =
                                        NormalRuntimeError::NormalOfferFactsMissing { snapshot };
                                    error_description =
                                        Some(format!("{}: {}", fault.code(), fault));
                                    self.set_fault(fault.clone());
                                    ready = false;
                                    body = format!("ERROR {}: {}", fault.code(), fault);
                                }
                                _ => {
                                    let fault =
                                        NormalRuntimeError::NormalOfferUiMismatch { snapshot };
                                    error_description =
                                        Some(format!("{}: {}", fault.code(), fault));
                                    self.set_fault(fault.clone());
                                    ready = false;
                                    body = format!("ERROR {}: {}", fault.code(), fault);
                                }
                            },
                        }
                    }
                    Some(UiScreenSemanticView::Death) => {
                        screen_class = Some(UiScreenClass::Death);
                        body = format!(
                            "DEAD tick={} ui_rev={} (no advance)",
                            self.presented_tick(snapshot),
                            ui.revision
                        );
                    }
                    Some(UiScreenSemanticView::MainMenu) | Some(UiScreenSemanticView::None) => {
                        screen_class = ui.semantic.as_ref().map(UiScreenSemanticView::class);
                        body = format!(
                            "screen {:?} tick={} ui_rev={} (unsupported in the bounded prototype)",
                            screen_class,
                            self.presented_tick(snapshot),
                            ui.revision
                        );
                    }
                    None => {
                        let fault = NormalRuntimeError::PresentedMetaMissing { snapshot };
                        error_description = Some(format!("{}: {}", fault.code(), fault));
                        self.set_fault(fault.clone());
                        body = format!("ERROR {}: {}", fault.code(), fault);
                    }
                }
                screen_ready
            } else {
                let fault = NormalRuntimeError::PresentedMetaMissing { snapshot };
                error_description = Some(format!("{}: {}", fault.code(), fault));
                self.set_fault(fault.clone());
                body = format!("ERROR {}: {}", fault.code(), fault);
                false
            };
            let hud_requirement_ok = match hud {
                Some(_) => hud_installed == Some(snapshot),
                None => true,
            };
            if self.fault.is_none()
                && screen_ready
                && hud_requirement_ok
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

        let hud_ready = hud.is_some() && accepted.is_some() && hud_installed == accepted;
        let hud_pending = hud.is_some() && accepted.is_some() && self.fault.is_none() && !hud_ready;
        let ready_text = if ready { "READY" } else { "LOADING/HALTED" };
        let mut title = format!(
            "{PROTOTYPE_WINDOW_TITLE} | {ready_text} | {body} | keys: WASD/Arrows move, 1/2/3 pick opening card, Esc pause/resume | {PROTOTYPE_LABEL}, not full Act I or complete classic HUD"
        );
        if let Some(visible) = &self.visible_error
            && self.fault.is_none()
        {
            title.push_str(&format!(" | NOTE {}: {}", visible.code(), visible));
        }
        if hud_pending {
            title.push_str(" | HUD unavailable pending (NORMAL_HUD_PENDING)");
        }
        let mut console_line = format!(
            "{PROTOTYPE_WINDOW_TITLE} | ready={ready} | accepted={accepted:?} | screen={screen_class:?} | {body}"
        );
        if hud_pending {
            console_line.push_str(" | hud=pending");
        }
        if let Some(error) = &error_description {
            console_line.push_str(&format!(" | error={error}"));
        } else if let Some(visible) = &self.visible_error {
            console_line.push_str(&format!(" | note[{}]={visible}", visible.code()));
        }
        let console_changed = console_line != self.last_console_line;
        self.last_console_line = console_line.clone();
        let model = NormalUiModel {
            title,
            console_line,
            console_changed,
            ready,
            accepted_snapshot: accepted,
            screen_class,
            error_description,
            hud_ready,
            hud_pending,
        };
        #[cfg(test)]
        {
            self.last_ui_model = Some(model.clone());
        }
        model
    }

    fn presented_tick(&self, snapshot: PresentSnapshotId) -> u64 {
        self.presented
            .get(&snapshot)
            .map(|meta| meta.tick_raw)
            .unwrap_or_else(|| self.session.view().tick().get())
    }
}

/// Monotonic accepted-HUD frame metadata transition guard matching the
/// foundation's frame identity contract within one session: a generation may
/// never regress, and within one generation the snapshot sequence, tick and
/// UI revision may not regress (same sequence with a different tick/revision
/// is an identity conflict). Session changes are accepted as a fresh identity.
#[allow(dead_code)]
fn classic_hud_meta_transition(
    last: ClassicHudFrameMeta,
    next: ClassicHudFrameMeta,
) -> Result<(), &'static str> {
    let last_snapshot = last.snapshot();
    let next_snapshot = next.snapshot();
    if last_snapshot.session != next_snapshot.session {
        return Ok(());
    }
    if next_snapshot.generation < last_snapshot.generation {
        return Err("HUD snapshot generation regressed");
    }
    if next_snapshot.generation != last_snapshot.generation {
        return Ok(());
    }
    if next_snapshot.seq < last_snapshot.seq {
        return Err("HUD snapshot sequence regressed");
    }
    if next.tick().0 < last.tick().0 {
        return Err("HUD tick regressed");
    }
    if next.ui_revision() < last.ui_revision() {
        return Err("HUD UI revision regressed");
    }
    if next_snapshot.seq == last_snapshot.seq
        && (next.tick() != last.tick() || next.ui_revision() != last.ui_revision())
    {
        return Err("same HUD snapshot sequence with different tick or UI revision");
    }
    Ok(())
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

/// Whether an accepted semantic screen is supported for the READY marker.
/// An explicit unsupported non-opening level-up offer is never "ready".
fn semantic_supports_ready(
    semantic: &UiScreenSemanticView,
    opening: Option<&NormalOpeningOfferFacts>,
    normal_offer: Option<&NormalOfferPresentation>,
    ui_revision: u64,
) -> bool {
    match semantic {
        UiScreenSemanticView::Hud(_)
        | UiScreenSemanticView::Pause
        | UiScreenSemanticView::Death => true,
        UiScreenSemanticView::LevelUp { offers } => matches!(
            opening,
            Some(NormalOpeningOfferFacts::OpeningFirstPick(choices))
                if opening_choices_match_offers(choices, offers)
        ),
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

/// Diagnostic body for the accepted checked Normal offer: exact card order,
/// canonical keys, rank transitions, application/support and source-backed
/// text come only from the immutable DTO. Unsupported cards are explicit.
fn normal_offer_body(frame: &NormalOfferFrame, tick_raw: u64, ui_revision: u64) -> String {
    let cards = frame
        .offers()
        .iter()
        .map(|card| {
            let (title, subtitle, description) = match card.content() {
                d2s_client_api::normal_offer::NormalOfferCardContent::SourceBacked(text) => (
                    text.title().text().to_owned(),
                    text.subtitle().text().to_owned(),
                    text.description().text().to_owned(),
                ),
                d2s_client_api::normal_offer::NormalOfferCardContent::Unsupported(reason) => (
                    format!("source_text_unsupported:{reason:?}"),
                    String::new(),
                    String::new(),
                ),
            };
            let support = match card.support() {
                d2s_client_api::normal_offer::NormalOfferCardSupport::Selectable => "selectable",
                d2s_client_api::normal_offer::NormalOfferCardSupport::Unsupported(_) => {
                    "unsupported"
                }
            };
            format!(
                "[{}] {} key={} ranks={}->{} max={} {support} application={:?} title={:?} subtitle={:?} description={:?}",
                card.position().get() + 1,
                card.key().canonical(),
                card.key().canonical(),
                card.ranks().current(),
                card.ranks().target(),
                card.ranks().max(),
                card.application(),
                title,
                subtitle,
                description
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "NORMAL LEVEL-UP OFFER tick={tick_raw} ui_rev={ui_revision} epoch={} opened_tick={} opener={:?} skip_remaining={} cards=[{cards}] (press 1/2/3 for selectable cards; unsupported cards are inspect-only)",
        frame.epoch().get(),
        frame.opened_tick().get(),
        frame.opener(),
        frame.controls().skip_remaining()
    )
}

/// Whether paired opening-choice/offer/card counts can represent a real
/// displayed opening hand. Empty/nil hands never match vacuously.
const fn opening_hand_counts_valid(choice_count: usize, counterpart_count: usize) -> bool {
    choice_count > 0 && counterpart_count > 0 && choice_count == counterpart_count
}

/// Whether paired opening choices exactly match the authoritative LevelUp
/// cards (actual displayed order, index, skill and level). Empty hands or
/// empty authoritative card lists never match.
fn opening_choices_match_level(
    choices: &NormalOpeningChoiceFacts,
    cards: &[d2s_sim::opening::Card],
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
                && cards.get(position).is_some_and(|card| {
                    choice.skill() == card.skill && choice.level() == card.level
                })
        })
}

/// Whether the paired opening-choice sidecar exactly matches the displayed
/// client-api card offers (same count and canonical title text ids per index).
pub fn opening_choices_match_offers(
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

/// Synthetic test-only stub projectile metadata + synthetic page pattern used
/// by the bounded headless Normal-app harness. These are test stub bytes
/// (parallel to the existing stub hero/fallen frames), never real source
/// assets and never used by any production preparation path.
#[cfg(test)]
pub(crate) fn stub_projectile_prepared_profiles() -> BTreeMap<
    d2s_classic_assets::missiles::ClassicProjectileProfile,
    d2s_bevy::classic::live_scene::ClassicLiveProjectilePreparedProfile,
> {
    let mut out = BTreeMap::new();
    for profile in d2s_classic_assets::missiles::ClassicProjectileProfile::ALL {
        let layout = profile.primary_source_layout();
        let page = stub_projectile_page(profile);
        let page_key = stub_projectile_page_key(profile, &page);
        let timing = d2s_classic_assets::missiles::ClassicProjectileAssetTiming {
            asset_path: page.path.clone(),
            directions: layout.directions,
            frames_per_direction: layout.frames_per_direction,
            frame_box: layout.frame_box,
            fps: d2s_classic_assets::missiles::ExactProjectileSourceFps::new(25, 1)
                .expect("exact stub projectile fps"),
            loop_range: Some(layout.loop_range),
            events: d2s_classic_assets::missiles::ProjectileEventPolicy::Absent,
        };
        let prepared = d2s_bevy::classic::live_scene::ClassicLiveProjectilePreparedProfile {
            profile,
            token: profile.asset_token().to_string(),
            timing,
            policy: layout.policy,
            blend: d2s_classic_assets::missiles::ProjectileBlend::Add,
            page_key,
            deferred_effects:
                d2s_bevy::classic::live_scene::live_projectiles::expected_primary_deferred_effects(
                    profile,
                ),
        };
        prepared
            .validate()
            .expect("stub projectile metadata validates");
        out.insert(profile, prepared);
    }
    out
}

#[cfg(test)]
fn stub_projectile_page(
    profile: d2s_classic_assets::missiles::ClassicProjectileProfile,
) -> std::sync::Arc<d2s_bevy::ClassicPageImage> {
    use std::sync::OnceLock;
    static PAGES: OnceLock<
        BTreeMap<
            d2s_classic_assets::missiles::ClassicProjectileProfile,
            std::sync::Arc<d2s_bevy::ClassicPageImage>,
        >,
    > = OnceLock::new();
    let pages = PAGES.get_or_init(|| {
        let mut map = BTreeMap::new();
        for profile in d2s_classic_assets::missiles::ClassicProjectileProfile::ALL {
            let size = d2s_bevy::classic::live_scene::live_projectiles::expected_primary_page_size(
                profile,
            )
            .expect("stub projectile page size");
            let mut rgba8 = vec![0u8; (size.width as usize) * (size.height as usize) * 4];
            for (index, chunk) in rgba8.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                chunk[0] = (index & 0xff) as u8;
                chunk[1] = (index >> 8) as u8;
                chunk[2] = profile.asset_token().len() as u8;
                chunk[3] = 255;
            }
            map.insert(
                profile,
                std::sync::Arc::new(d2s_bevy::ClassicPageImage {
                    path: d2s_classic_assets::AssetRelPath::parse(profile.asset_path())
                        .expect("stub projectile path"),
                    width: size.width,
                    height: size.height,
                    rgba8,
                }),
            );
        }
        map
    });
    pages.get(&profile).expect("stub page").clone()
}

#[cfg(test)]
fn stub_projectile_page_key(
    profile: d2s_classic_assets::missiles::ClassicProjectileProfile,
    page: &d2s_bevy::ClassicPageImage,
) -> d2s_bevy::classic::live_scene::ClassicProjectilePageKey {
    d2s_bevy::classic::live_scene::ClassicProjectilePageKey {
        profile,
        asset_path: page.path.clone(),
        png_sha256: [0u8; 32],
        rgba8_sha256: d2s_classic_assets::sha256_bytes(&page.rgba8),
        width: page.width,
        height: page.height,
    }
}

#[cfg(test)]
pub(crate) fn stub_projectile_resolved_frame(
    profile: d2s_classic_assets::missiles::ClassicProjectileProfile,
    direction: u8,
    frame: u32,
) -> Result<
    std::sync::Arc<d2s_bevy::classic::live_scene::ClassicLiveProjectileResolvedFrame>,
    d2s_bevy::classic::live_scene::ClassicLiveProjectileError,
> {
    let layout = profile.primary_source_layout();
    let timing = d2s_classic_assets::missiles::ClassicProjectileAssetTiming {
        asset_path: d2s_classic_assets::AssetRelPath::parse(profile.asset_path()).map_err(
            |error| {
                d2s_bevy::classic::live_scene::ClassicLiveProjectileError::ClassicAsset(
                    error.into(),
                )
            },
        )?,
        directions: layout.directions,
        frames_per_direction: layout.frames_per_direction,
        frame_box: layout.frame_box,
        fps: d2s_classic_assets::missiles::ExactProjectileSourceFps::new(25, 1)
            .map_err(d2s_bevy::classic::live_scene::ClassicLiveProjectileError::Asset)?,
        loop_range: Some(layout.loop_range),
        events: d2s_classic_assets::missiles::ProjectileEventPolicy::Absent,
    };
    let source = d2s_bevy::classic::live_scene::live_projectiles::expected_primary_source_ref(
        &timing,
        u32::from(direction),
        frame,
    )?;
    let page = stub_projectile_page(profile);
    let page_key = stub_projectile_page_key(profile, &page);
    let center_offset = d2s_bevy::packed_frame_center(source.trim, source.frame_box)
        .map_err(d2s_bevy::classic::live_scene::ClassicLiveProjectileError::Placement)?;
    Ok(std::sync::Arc::new(
        d2s_bevy::classic::live_scene::ClassicLiveProjectileResolvedFrame {
            profile,
            direction,
            frame,
            source,
            page_key,
            page,
            center_offset,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_direction_mapper_axes_diagonals_and_opposing_zero() {
        let mut held = HeldDirectionState::new();
        assert!(held.apply_key(PrototypeKey::ArrowUp, true));
        assert_eq!(held.raw_vector(), (0, -FULL_DEFLECTION_RAW));
        assert_eq!(
            held.canonical_move_input().expect("up direction"),
            NormalMoveInput::direction(0, -FULL_DEFLECTION_RAW).expect("canonical up")
        );
        assert_eq!(
            held.canonical_move_input().unwrap(),
            NormalMoveInput::Direction {
                x: 0,
                y: -FULL_DEFLECTION_RAW
            }
        );
        assert!(held.apply_key(PrototypeKey::W, true));
        // W + ArrowUp are the same logical axis; releasing one keeps Up.
        assert!(held.apply_key(PrototypeKey::ArrowUp, false));
        assert_eq!(held.raw_vector(), (0, -FULL_DEFLECTION_RAW));

        // Down cancels up to the zero vector -> canonical Stop, never east.
        assert!(held.apply_key(PrototypeKey::ArrowDown, true));
        assert_eq!(held.raw_vector(), (0, 0));
        assert_eq!(
            held.canonical_move_input().expect("opposing zero is stop"),
            NormalMoveInput::stop()
        );

        // Diagonal is passed raw and normalized by canonical geometry, not
        // rounded to an axis.
        held.clear();
        assert!(held.apply_key(PrototypeKey::ArrowUp, true));
        assert!(held.apply_key(PrototypeKey::ArrowRight, true));
        assert_eq!(
            held.raw_vector(),
            (FULL_DEFLECTION_RAW, -FULL_DEFLECTION_RAW)
        );
        let diagonal = held.canonical_move_input().expect("normalized diagonal");
        assert_eq!(
            diagonal,
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, -FULL_DEFLECTION_RAW)
                .expect("canonical raw diagonal")
        );
        assert_ne!(
            diagonal,
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, 0).expect("east")
        );
        assert_ne!(diagonal, NormalMoveInput::stop());

        // All four opposing axes cancel.
        held.clear();
        for key in [
            PrototypeKey::W,
            PrototypeKey::S,
            PrototypeKey::A,
            PrototypeKey::D,
        ] {
            held.apply_key(key, true);
        }
        assert_eq!(held.raw_vector(), (0, 0));
        assert_eq!(
            held.canonical_move_input().unwrap(),
            NormalMoveInput::stop()
        );
    }

    #[test]
    fn staged_motion_mapping_uses_exact_stage_not_speed() {
        let mut movement = d2s_sim::movement::HeroMovement::INITIAL;
        assert_eq!(
            hero_mode_for_stage(movement.stage()),
            ClassicHeroMode::Neutral
        );
        let step = movement
            .advance_tick(
                MoveIntentFixture::direction(),
                d2s_sim::movement::MotionEligibility::Allowed,
            )
            .expect("one movement tick");
        movement = step.state;
        assert_eq!(hero_mode_for_stage(movement.stage()), ClassicHeroMode::Run);
        let stop = movement
            .advance_tick(
                d2s_sim::movement::MoveIntent::Stop,
                d2s_sim::movement::MotionEligibility::Allowed,
            )
            .expect("stop tick");
        assert_eq!(
            hero_mode_for_stage(stop.state.stage()),
            ClassicHeroMode::Neutral
        );
    }

    struct MoveIntentFixture;
    impl MoveIntentFixture {
        fn direction() -> d2s_sim::movement::MoveIntent {
            d2s_sim::movement::MoveIntent::direction_from_raw_vector(65_536, 0)
                .expect("east intent")
        }
    }

    #[test]
    fn prototype_profile_maps_only_host_hero_and_fallen_and_rejects_zombie_visual() {
        let profile = prototype_scene_profile();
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
    }

    #[test]
    fn default_runtime_fixture_is_canonical_first_hand_with_one_fallen_at_curated_point() {
        let runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("fresh runtime");
        let view = runtime.session_view();
        assert_eq!(view.tick().get(), 0);
        assert_eq!(view.ui_revision(), UiRevision::INITIAL);
        assert_eq!(view.gameplay_draws(), 0);
        assert!(view.hero().action.is_none());
        assert_eq!(runtime.hero_position_raw(), (0, 0));
        assert_eq!(runtime.hero_motion_stage(), MotionStage::Idle);
        let fixture = view.normal_staged_fixture().expect("staged fixture");
        assert!(fixture.staged_fixture);
        assert_eq!(fixture.opening, NormalFixtureOpening::CanonicalFirstHand);
        assert_eq!(fixture.world.actors.len(), 1);
        let actor = &fixture.world.actors[0];
        assert_eq!(actor.kind, MonsterKind::Fallen1);
        assert_eq!(
            (actor.position.x.raw(), actor.position.y.raw()),
            (
                PROTOTYPE_FALLEN1_X * FULL_DEFLECTION_RAW,
                PROTOTYPE_FALLEN1_Y * FULL_DEFLECTION_RAW
            )
        );
        assert_eq!(runtime.adapter_status().accepted_snapshot, None);
        assert_eq!(runtime.pending_input_count(), 0);
        assert_eq!(runtime.frames_queued_total(), 0);
        assert!(runtime.fatal_error().is_none());
    }

    #[test]
    fn unsupported_non_opening_offer_is_not_ready_while_real_opening_hand_is_ready() {
        // An unsupported non-opening level-up offer can never compute ready.
        let unsupported_screen = UiScreenSemanticView::LevelUp { offers: Vec::new() };
        assert!(!semantic_supports_ready(
            &unsupported_screen,
            Some(&NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp),
            None,
            0
        ));
        assert!(!semantic_supports_ready(
            &unsupported_screen,
            Some(&NormalOpeningOfferFacts::NotDisplayed),
            None,
            0
        ));
        assert!(!semantic_supports_ready(&unsupported_screen, None, None, 0));
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::None,
            None,
            None,
            0
        ));
        assert!(!semantic_supports_ready(
            &UiScreenSemanticView::MainMenu,
            None,
            None,
            0
        ));
        assert!(semantic_supports_ready(
            &UiScreenSemanticView::Pause,
            None,
            None,
            0
        ));
        assert!(semantic_supports_ready(
            &UiScreenSemanticView::Hud(d2s_bevy::HudUiView {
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
            }),
            None,
            None,
            0
        ));

        // The actual canonical first-hand step produces matching choices,
        // offers and authoritative level cards, which are ready and consistent.
        let mut runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("fresh runtime");
        assert!(
            runtime
                .session
                .advance_window(0.0)
                .expect("tick0 window")
                .presentation
                .is_some()
        );
        let opening = runtime
            .session
            .advance_window(1.0 / 30.0)
            .expect("opening tick window");
        let step = opening.presentation.expect("opening paired step");
        let choices = step.opening_choices().expect("opening choices").clone();
        let offers: Vec<CardOfferView> = choices
            .choices()
            .iter()
            .map(|choice| CardOfferView {
                visual: d2s_bevy::VisualIdView(
                    d2s_host::opening_skill_visual_id(choice.skill()).get(),
                ),
                variant: u16::from(choice.level()),
                title: canonical_ui_text_id(opening_skill_title_text_id(choice.skill())),
                description: canonical_ui_text_id(d2s_host::opening_skill_description_text_id(
                    choice.skill(),
                )),
            })
            .collect();
        let semantic = UiScreenSemanticView::LevelUp {
            offers: offers.clone(),
        };
        assert!(semantic_supports_ready(
            &semantic,
            Some(step.opening_offer()),
            None,
            0
        ));
        // Bounded nonempty opening-hand guard: an empty/empty paired hand can
        // never match vacuously; the real canonical three-card hand does.
        assert!(!opening_hand_counts_valid(0, 0));
        assert!(!opening_hand_counts_valid(0, 3));
        assert!(!opening_hand_counts_valid(3, 0));
        assert!(!opening_hand_counts_valid(3, 2));
        assert!(opening_hand_counts_valid(3, 3));
        assert_eq!(choices.len(), 3);
        assert!(opening_choices_match_offers(&choices, &offers));
        assert!(!opening_choices_match_offers(&choices, &[]));
        assert!(!opening_choices_match_level(&choices, &[]));
        let view = runtime.session.view();
        let d2s_sim::game::PlayState::LevelUp(level) = view.state() else {
            panic!("opening tick must be LevelUp");
        };
        assert_eq!(level.offer, d2s_sim::game::LevelUpOffer::OpeningFirstPick);
        assert!(opening_choices_match_level(&choices, &level.cards));
    }

    #[test]
    fn bounded_status_opt_in_pairs_each_publication_with_same_window_status() {
        use d2s_sim::game::PlayState;

        let mut runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("fresh runtime");
        assert!(
            runtime.session.bounded_combat_status_presentation_enabled(),
            "NormalRuntime opts into bounded status presentation at startup"
        );
        let awaiting = ClassicLiveRuntimeStatus::default();

        // Tick-0 keyframe publication carries the validated initial status.
        let tick0 = runtime
            .advance_frame(0.0, &awaiting)
            .expect("tick-0 window");
        let snapshot0 = tick0.published_snapshot.expect("tick-0 publication");
        let meta0 = runtime.presented.get(&snapshot0).cloned().expect("meta0");
        assert_eq!(meta0.tick_raw, 0);
        let host0 = d2s_host::normal_combat_status(&runtime.session.view())
            .expect("validated host status at tick 0");
        assert_eq!(meta0.combat_status, host0);
        assert_eq!(meta0.combat_status.skill().known_skill(), None);

        // Tick 1 opens the canonical first hand.
        let opening = runtime
            .advance_frame(1.0 / 30.0, &awaiting)
            .expect("opening tick window");
        let snapshot_opening = opening.published_snapshot.expect("opening publication");
        let meta_opening = runtime
            .presented
            .get(&snapshot_opening)
            .cloned()
            .expect("opening meta");
        assert_eq!(meta_opening.tick_raw, 1);
        let host_opening = d2s_host::normal_combat_status(&runtime.session.view())
            .expect("validated host status at opening tick");
        assert_eq!(meta_opening.combat_status, host_opening);

        // Pick the actual displayed middle card through canonical typed input.
        let chosen_skill = match runtime.session.view().state() {
            PlayState::LevelUp(level) => {
                assert_eq!(level.offer, d2s_sim::game::LevelUpOffer::OpeningFirstPick);
                level.cards[1].skill
            }
            other => panic!("expected opening LevelUp, got {other:?}"),
        };
        let revision =
            UiRevision::new(runtime.session.view().ui_revision().get()).expect("revision");
        runtime
            .enqueue_input_for_test(NormalCommandInput::new(
                CommandId::new(1).expect("command id"),
                Some(revision),
                NormalCommandAction::PickOpeningCard {
                    skill: chosen_skill,
                },
            ))
            .expect("admit actual opening pick");

        // Zero-second between-tick pick publishes a new snapshot at the same
        // authoritative tick with the newly known skill status.
        let pick = runtime.advance_frame(0.0, &awaiting).expect("pick window");
        let snapshot_pick = pick.published_snapshot.expect("pick publication");
        let meta_pick = runtime
            .presented
            .get(&snapshot_pick)
            .cloned()
            .expect("pick meta");
        assert_eq!(meta_pick.tick_raw, 1);
        assert_eq!(
            meta_pick.combat_status.skill().known_skill(),
            Some(chosen_skill)
        );
        let host_pick = d2s_host::normal_combat_status(&runtime.session.view())
            .expect("validated host status at pick");
        assert_eq!(meta_pick.combat_status, host_pick);

        // Tick 2 auto-casts the known skill; the same-window status has the
        // real positive cooldown.
        let tick2 = runtime
            .advance_frame(1.0 / 30.0, &awaiting)
            .expect("autocast tick window");
        let snapshot2 = tick2.published_snapshot.expect("tick-2 publication");
        let meta2 = runtime.presented.get(&snapshot2).cloned().expect("meta2");
        assert_eq!(meta2.tick_raw, 2);
        let cooldown2 = meta2
            .combat_status
            .skill()
            .cooldown()
            .expect("known skill cooldown at tick 2");
        assert!(cooldown2.remaining_units() > 0);
        assert!(!cooldown2.ready());
        let host2 = d2s_host::normal_combat_status(&runtime.session.view())
            .expect("validated host status at tick 2");
        assert_eq!(meta2.combat_status, host2);

        // Tick 3 advances the controller's cooldown further. The stored tick-2
        // metadata must still carry the tick-2 status copy, not a later read of
        // the current controller; the older opening/tick-0 copies remain
        // unlearned.
        let tick3 = runtime
            .advance_frame(1.0 / 30.0, &awaiting)
            .expect("next tick window");
        let snapshot3 = tick3.published_snapshot.expect("tick-3 publication");
        let meta3 = runtime.presented.get(&snapshot3).cloned().expect("meta3");
        let cooldown3 = meta3
            .combat_status
            .skill()
            .cooldown()
            .expect("known skill cooldown at tick 3");
        assert!(
            cooldown3.remaining_units() < cooldown2.remaining_units()
                || (cooldown3.ready() && !cooldown2.ready())
        );
        let host3 = d2s_host::normal_combat_status(&runtime.session.view())
            .expect("validated host status at tick 3");
        assert_eq!(meta3.combat_status, host3);
        assert_ne!(meta2.combat_status, host3);
        assert_eq!(
            runtime
                .presented
                .get(&snapshot2)
                .expect("stored tick-2 meta")
                .combat_status,
            meta2.combat_status,
            "tick-2 presented status copy is immutable after later ticks"
        );
        assert_eq!(
            runtime
                .presented
                .get(&snapshot0)
                .expect("stored tick-0 meta")
                .combat_status
                .skill()
                .known_skill(),
            None,
            "tick-0 presented status never mutates into the later known skill"
        );
        assert_eq!(
            meta2.combat_status.mana().current(),
            meta2.combat_status.mana().max(),
            "full mana globe is never invented as consumed"
        );
        assert_eq!(meta2.combat_status.life().current_half(), 160);
        assert_eq!(meta2.combat_status.life().max_half(), 160);
        assert_eq!(meta2.combat_status.life().shown().current, 80);
        assert_eq!(meta2.combat_status.life().shown().max, 80);
    }

    #[test]
    fn classic_hud_meta_transition_guards_identity_drift() {
        let meta = |seq: u64, tick: u64, revision: u64| {
            ClassicHudFrameMeta::new(
                PresentSnapshotId::new(PresentSessionId(1), PresentGenerationId(1), seq),
                PresentTick(tick),
                revision,
            )
            .expect("valid meta")
        };
        let base = meta(5, 4, 3);
        assert!(classic_hud_meta_transition(base, meta(5, 4, 3)).is_ok());
        assert!(classic_hud_meta_transition(base, meta(6, 5, 4)).is_ok());
        // Between-tick pick: sequence and revision advance at the same tick.
        assert!(classic_hud_meta_transition(base, meta(6, 4, 4)).is_ok());
        // Same snapshot sequence with different tick/revision is drift.
        assert!(classic_hud_meta_transition(base, meta(5, 5, 3)).is_err());
        assert!(classic_hud_meta_transition(base, meta(5, 4, 4)).is_err());
        // Sequence, tick and revision may never regress in one generation.
        assert!(classic_hud_meta_transition(base, meta(4, 4, 3)).is_err());
        assert!(classic_hud_meta_transition(base, meta(6, 3, 4)).is_err());
        assert!(classic_hud_meta_transition(base, meta(6, 5, 2)).is_err());
        // A new generation/session is accepted as a fresh identity.
        let next_gen = ClassicHudFrameMeta::new(
            PresentSnapshotId::new(PresentSessionId(1), PresentGenerationId(2), 1),
            PresentTick(0),
            0,
        )
        .expect("valid next-generation meta");
        assert!(classic_hud_meta_transition(base, next_gen).is_ok());
        let next_session = ClassicHudFrameMeta::new(
            PresentSnapshotId::new(PresentSessionId(2), PresentGenerationId(1), 1),
            PresentTick(0),
            0,
        )
        .expect("valid next-session meta");
        assert!(classic_hud_meta_transition(base, next_session).is_ok());
    }

    #[test]
    fn hud_readiness_is_false_until_actual_installed_frame_and_on_typed_fault() {
        let mut runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("fresh runtime");
        let hud = ClassicHudRuntime::new();
        let live = ClassicLiveRuntimeStatus::default();
        assert_eq!(runtime.classic_hud_installed_snapshot(&hud), None);
        assert!(
            runtime
                .classic_hud_frame_for_accepted(&live, &hud)
                .expect("no accepted frame is not a fault")
                .is_none()
        );
        let model = runtime.ui_model_with_hud(&live, &hud);
        assert!(!model.ready);
        assert!(!model.hud_ready);
        assert!(!model.hud_pending);

        // A typed HUD runtime failure latches a visible code and never claims
        // readiness or an installed HUD snapshot.
        runtime.latch_classic_hud_error(NormalRuntimeError::HudRuntime {
            detail: "foundation HUD apply rejected".to_string(),
        });
        assert_eq!(
            runtime.fault.as_ref().map(|error| error.code()),
            Some("NORMAL_HUD_RUNTIME_ERROR")
        );
        assert_eq!(runtime.classic_hud_installed_snapshot(&hud), None);
        let model = runtime.ui_model_with_hud(&live, &hud);
        assert!(!model.ready);
        assert!(!model.hud_ready);
        assert!(!model.hud_pending);
        assert!(model.title.contains("NORMAL_HUD_RUNTIME_ERROR"));
    }

    #[test]
    fn input_before_first_accepted_frame_is_typed_and_does_not_enqueue() {
        let mut runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("runtime");
        let error = runtime
            .handle_key_event(PrototypeKey::ArrowRight, true)
            .expect_err("move before UI accepted");
        assert_eq!(
            error,
            NormalRuntimeError::NoAcceptedUi {
                action: NormalUiAction::Move
            }
        );
        assert_eq!(runtime.pending_input_count(), 0);
        assert_eq!(runtime.next_command_id_raw(), 1);
        let error = runtime
            .handle_key_event(PrototypeKey::Digit1, true)
            .expect_err("pick before UI accepted");
        assert_eq!(
            error,
            NormalRuntimeError::NoAcceptedUi {
                action: NormalUiAction::PickOpeningCard
            }
        );
        assert_eq!(runtime.pending_input_count(), 0);
        let error = runtime
            .handle_key_event(PrototypeKey::Escape, true)
            .expect_err("pause before UI accepted");
        assert_eq!(
            error,
            NormalRuntimeError::NoAcceptedUi {
                action: NormalUiAction::PauseResume
            }
        );
        assert_eq!(runtime.session_play_state_name(), "playing");
    }

    use d2s_client_api::normal_offer::{
        NormalOfferCardUnsupported, NormalOfferEpoch, NormalOfferPosition,
        NormalOfferSelectionError, NormalOfferSelectionIntent, NormalOfferUnsupportedEffect,
    };
    use d2s_host::normal_offer_presentation::{
        NormalOfferSelectionRejection, NormalOfferSkipIntent,
    };
    use d2s_sim::game::{LevelUpOffer, PlayState};

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct DesktopAuthoritySnapshot {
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

    fn authority_snapshot(runtime: &NormalRuntime) -> DesktopAuthoritySnapshot {
        let view = runtime.session_view();
        DesktopAuthoritySnapshot {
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

    const NATIVE_OFFER_TEST_SEED: u32 = 0x1234_5678;

    struct NativeOfferHarness {
        runtime: NormalRuntime,
        source: PresentationFrameSource,
        motion: d2s_bevy::ClassicLiveMotionSource,
        live: ClassicLiveRuntimeStatus,
    }

    impl NativeOfferHarness {
        fn new(fixture: NormalStagedFixture) -> Self {
            let mut runtime =
                NormalRuntime::new_with_fixture_for_test(NATIVE_OFFER_TEST_SEED, fixture)
                    .expect("five-Fallen native runtime fixture");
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
            let mut frames = 0usize;
            while self.source.next_validated_frame().is_some() {
                assert!(
                    self.motion.next_motion().is_some(),
                    "paired hero motion sidecar"
                );
                frames += 1;
                assert!(frames <= 16, "bounded per-window frame drain");
            }
            while self.motion.next_motion().is_some() {}
            frames
        }

        fn advance(&mut self, seconds: f64) -> Result<NormalWindowReport, NormalRuntimeError> {
            let result = self.runtime.advance_frame(seconds, &self.live);
            let _ = self.drain();
            result
        }
    }

    fn native_five_fallen_fixture(opener: OpeningSkill) -> NormalStagedFixture {
        let spawns = [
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
        .collect();
        NormalStagedFixture::pinned_opening(opener, spawns)
    }

    fn reach_native_normal_offer(opener: OpeningSkill) -> NativeOfferHarness {
        let mut h = NativeOfferHarness::new(native_five_fallen_fixture(opener));
        h.advance(0.0).expect("tick-0 HUD window");
        let mut reached = false;
        for _ in 0..240 {
            h.advance(1.0 / 30.0).expect("canonical tick window");
            if matches!(
                h.runtime.session_view().state(),
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
            ) {
                reached = true;
                break;
            }
        }
        assert!(
            reached,
            "five-Fallen fixture reaches the Normal level-2 offer"
        );
        assert!(h.runtime.session_view().tick().get() >= 1);
        assert!(
            h.runtime.accepted_normal_offer_presentation().is_some(),
            "accepted adapter UI carries the sealed checked Normal offer"
        );
        h
    }

    fn accepted_normal_offer_semantic(h: &NativeOfferHarness) -> d2s_bevy::NormalOfferView {
        match h
            .runtime
            .adapter_status()
            .last_ui
            .and_then(|ui| ui.semantic)
        {
            Some(UiScreenSemanticView::NormalOffer(offer)) => offer,
            other => panic!("expected accepted NormalOffer semantic, got {other:?}"),
        }
    }

    fn positions_by_selectability(
        frame: &NormalOfferFrame,
    ) -> (NormalOfferPosition, NormalOfferPosition) {
        let mut supported = None;
        let mut unsupported = None;
        for position in [
            NormalOfferPosition::FIRST,
            NormalOfferPosition::SECOND,
            NormalOfferPosition::THIRD,
        ] {
            let card = frame.card(position);
            if card.selectable() {
                supported = Some(position);
            } else {
                unsupported = Some(position);
            }
        }
        (
            supported.expect("one selectable held Fire/Ice card"),
            unsupported.expect("at least one unsupported offered card"),
        )
    }

    fn digit_for_position(position: NormalOfferPosition) -> PrototypeKey {
        match position.get() {
            0 => PrototypeKey::Digit1,
            1 => PrototypeKey::Digit2,
            2 => PrototypeKey::Digit3,
            other => panic!("unexpected card position {other}"),
        }
    }

    fn source_text(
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

    fn assert_desktop_offer_matches_accepted(h: &NativeOfferHarness) -> NormalOfferPresentation {
        let accepted = accepted_normal_offer_semantic(h);
        let presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted sealed NormalOffer presentation")
            .clone();
        assert_eq!(accepted.frame().as_ref(), presentation.frame());
        let frame = presentation.frame();
        assert_eq!(frame.epoch().get(), 1);
        assert_eq!(frame.opened_tick(), frame.identity().tick());
        assert_eq!(frame.offers().len(), 3);
        assert_eq!(frame.controls().skip_remaining(), 2);
        for (position, card) in frame.offers().iter().enumerate() {
            assert_eq!(card.position().get(), position as u8);
        }
        presentation
    }

    #[test]
    fn native_fire_normal_offer_is_displayed_frozen_and_mouse_pick_upgrades_rank_two() {
        let mut h = reach_native_normal_offer(OpeningSkill::FireBolt);
        let presentation = assert_desktop_offer_matches_accepted(&h);
        let frame = presentation.frame();
        assert_eq!(h.runtime.session_view().tick().get(), 103);
        assert_eq!(frame.opened_tick().get(), 103);
        assert_eq!(frame.identity().tick().get(), 103);
        let accepted = h
            .runtime
            .adapter_status()
            .accepted_snapshot
            .expect("accepted snapshot");
        let accepted_ui = h.runtime.adapter_status().last_ui.expect("accepted UI");
        let accepted_revision = accepted_ui.revision;
        assert_eq!(frame.identity().ui_revision(), accepted_revision);
        assert_eq!(frame.identity().snapshot().seq, accepted.seq);
        assert_eq!(frame.identity().session().get(), 1);
        assert_eq!(frame.identity().generation().get(), 0);
        assert_eq!(frame.opener().card_key().canonical(), "skill:fireBolt");
        assert_eq!(frame.offers()[0].key().canonical(), "skill:fireBolt");
        let (supported, unsupported) = positions_by_selectability(frame);
        assert_eq!(supported, NormalOfferPosition::FIRST);
        let (title, subtitle, brief, description) = source_text(frame.card(supported));
        assert_eq!(title, "Fire Bolt");
        assert_eq!(subtitle, "Level 1 to 2");
        assert_eq!(brief, "Level 2");
        assert_eq!(
            description,
            "Fires 1 bolt at the nearest monsters for 25 damage."
        );
        let unsupported_card = frame.card(unsupported);
        assert!(!unsupported_card.selectable());
        let (_, _, _, unsupported_description) = source_text(unsupported_card);
        assert!(!unsupported_description.is_empty());

        // Read-only display/focus and UI model expose the exact NormalOffer and
        // never select or mutate authority; no HUD paint is claimed.
        let model = h.runtime.ui_model(&h.live);
        assert_eq!(model.screen_class, Some(UiScreenClass::NormalOffer));
        assert!(model.error_description.is_none());
        assert!(model.title.contains("NORMAL LEVEL-UP OFFER"));
        assert!(model.title.contains("skill:fireBolt"));
        assert!(model.title.contains("25 damage"));
        assert!(model.title.contains("epoch=1"));
        assert!(model.title.contains("skip_remaining=2"));
        assert!(
            !model.ready,
            "no active live scene in this direct runtime test"
        );
        assert!(
            semantic_supports_ready(
                accepted_ui.semantic.as_ref().unwrap(),
                Some(&h.runtime.presented[&accepted].opening),
                h.runtime.presented[&accepted].normal_offer.as_ref(),
                accepted_revision,
            ),
            "matching NormalOffer semantic + sidecar is ready-capable"
        );
        assert!(h.runtime.fatal_error().is_none());
        let frozen_save = authority_snapshot(&h.runtime);
        let frozen_rng = h.runtime.session_view().rng_snapshots();
        let frozen_draws = h.runtime.gameplay_draws();
        let frozen_tick = h.runtime.session_view().tick();
        let frozen_ui = h.runtime.session_view().ui_revision();
        let frozen_pending = h.runtime.pending_input_count();
        let frozen_next_id = h.runtime.next_command_id_raw();
        let frozen_accepted = h.runtime.adapter_status().accepted_snapshot;
        let frozen_presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("read-only offer")
            .clone();
        for _ in 0..3 {
            let _ = h.runtime.accepted_normal_offer_presentation();
            let _ = h.runtime.ui_model(&h.live);
        }
        assert_eq!(authority_snapshot(&h.runtime), frozen_save);
        assert_eq!(h.runtime.session_view().rng_snapshots(), frozen_rng);
        assert_eq!(h.runtime.gameplay_draws(), frozen_draws);
        assert_eq!(h.runtime.session_view().tick(), frozen_tick);
        assert_eq!(h.runtime.session_view().ui_revision(), frozen_ui);
        assert_eq!(h.runtime.pending_input_count(), frozen_pending);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id);
        assert_eq!(
            h.runtime.adapter_status().accepted_snapshot,
            frozen_accepted
        );
        assert_eq!(
            h.runtime.accepted_normal_offer_presentation(),
            Some(&frozen_presentation)
        );

        // Modal freeze: wall/update time passes but no sim tick, RNG, draw, UI,
        // accepted snapshot or frame publication happens while choosing.
        for seconds in [1.0 / 30.0, 0.2] {
            let report = h.advance(seconds).expect("frozen modal window");
            assert_eq!(report.ticks_executed, 0);
            assert_eq!(report.tick, frozen_tick.get());
            assert!(report.published_snapshot.is_none());
            assert_eq!(h.runtime.queue_lengths_for_test().unwrap(), (0, 0));
            assert_eq!(authority_snapshot(&h.runtime), frozen_save);
            assert_eq!(h.runtime.session_view().rng_snapshots(), frozen_rng);
            assert_eq!(h.runtime.gameplay_draws(), frozen_draws);
            assert_eq!(h.runtime.session_view().tick(), frozen_tick);
            assert_eq!(h.runtime.session_view().ui_revision(), frozen_ui);
            assert_eq!(
                h.runtime.adapter_status().accepted_snapshot,
                frozen_accepted
            );
            assert_eq!(
                h.runtime.accepted_normal_offer_presentation(),
                Some(&frozen_presentation)
            );
        }
        assert_eq!(
            h.runtime.handle_key_event(PrototypeKey::Escape, true),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::PauseResume,
                screen: UiScreenClass::NormalOffer,
            })
        );
        assert_eq!(h.runtime.session_play_state_name(), "level_up_normal");
        assert_eq!(
            h.runtime.handle_key_event(PrototypeKey::ArrowRight, true),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::Move,
                screen: UiScreenClass::NormalOffer,
            })
        );
        h.runtime
            .handle_key_event(PrototypeKey::ArrowRight, false)
            .expect("direction release while modal emits nothing");
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(authority_snapshot(&h.runtime), frozen_save);

        // Unsupported card is present/readable but never selectable: no command
        // id, queue entry, authority, save or RNG mutation.
        let unsupported_err = h
            .runtime
            .handle_normal_offer_pick(unsupported)
            .expect_err("unsupported card cannot be selected");
        assert_eq!(
            unsupported_err,
            NormalRuntimeError::NormalOfferSelectionRejected(
                NormalOfferSelectionError::CardNotSelectable {
                    position: unsupported,
                    key: frame.card(unsupported).key(),
                }
            )
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id);
        assert_eq!(authority_snapshot(&h.runtime), frozen_save);
        assert_eq!(h.runtime.session_view().rng_snapshots(), frozen_rng);
        assert_eq!(h.runtime.session_view().tick(), frozen_tick);

        // Stale epoch / card key / UI revision and explicit unsupported intent
        // fail typed at the host guard before any canonical command is queued.
        let stale_epoch = NormalOfferSelectionIntent::new(
            NormalOfferEpoch::try_new(frame.epoch().get() + 1).unwrap(),
            supported,
            frame.card(supported).key(),
            accepted_revision,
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
            accepted_revision,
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
        let wrong_revision = NormalOfferSelectionIntent::new(
            frame.epoch(),
            supported,
            frame.card(supported).key(),
            accepted_revision + 1,
        )
        .unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_pick_intent(wrong_revision),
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
            accepted_revision,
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
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id);
        assert_eq!(authority_snapshot(&h.runtime), frozen_save);
        assert_eq!(h.runtime.session_view().rng_snapshots(), frozen_rng);
        assert_eq!(h.runtime.session_view().tick(), frozen_tick);

        // Valid mouse-style pick by exact immutable card position (read-only
        // FocusCard action does not itself pick) enqueues one canonical host
        // intent; duplicate press before resolution is rejected with no repeat.
        let cooldown_before = h
            .runtime
            .session_view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
            .remaining_units();
        h.runtime
            .handle_normal_offer_pick(supported)
            .expect("supported Fire card pick enqueues");
        let pending = h.runtime.pending_inputs_for_test();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].command_id,
            CommandId::new(frozen_next_id).unwrap()
        );
        assert_eq!(
            pending[0].expected_ui_revision,
            Some(UiRevision::new(accepted_revision).unwrap())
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
        assert_eq!(authority_snapshot(&h.runtime), frozen_save);
        assert_eq!(h.runtime.session_view().rng_snapshots(), frozen_rng);
        assert_eq!(h.runtime.session_view().tick(), frozen_tick);
        let duplicate = h
            .runtime
            .handle_normal_offer_pick(supported)
            .expect_err("duplicate pending pick rejected");
        assert_eq!(
            duplicate,
            NormalRuntimeError::NormalOfferCommandPending {
                revision: accepted_revision,
                command_id: CommandId::new(frozen_next_id).unwrap(),
                action: "pick",
            }
        );
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), frozen_next_id + 1);

        // The next canonical zero-second host window resolves the between-tick
        // pick, publishes the upgraded HUD and preserves tick/RNG/draws/cooldown.
        let pick_window = h
            .advance(0.0)
            .expect("between-tick NormalOffer pick window");
        assert!(pick_window.had_between_tick);
        assert_eq!(pick_window.ticks_executed, 0);
        assert_eq!(pick_window.tick, frozen_tick.get());
        assert!(pick_window.published_snapshot.is_some());
        let view = h.runtime.session_view();
        assert_eq!(view.tick(), frozen_tick);
        assert_eq!(view.state(), &PlayState::Playing);
        assert!(view.offer_hand().is_none());
        let world = view.normal_world().unwrap();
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
            "supported rank 1->2 upgrade preserves the existing cooldown exactly"
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
        assert_eq!(h.runtime.session_view().rng_snapshots(), frozen_rng);
        assert_eq!(h.runtime.gameplay_draws(), frozen_draws);
        assert!(h.runtime.accepted_normal_offer_presentation().is_none());
        let hud_ui = h
            .runtime
            .adapter_status()
            .last_ui
            .expect("post-pick HUD UI");
        assert!(matches!(
            hud_ui.semantic,
            Some(UiScreenSemanticView::Hud(_))
        ));
        assert_eq!(hud_ui.revision, view.ui_revision().get());
        assert!(h.runtime.fatal_error().is_none());
        // A repeated selection after closure is a typed screen rejection, no queue.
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
    fn native_ice_normal_offer_digit_key_picks_and_never_repeats() {
        let mut h = reach_native_normal_offer(OpeningSkill::IceBolt);
        let presentation = assert_desktop_offer_matches_accepted(&h);
        let frame = presentation.frame();
        let accepted = h.runtime.adapter_status().accepted_snapshot.unwrap();
        let accepted_revision = h.runtime.adapter_status().last_ui.unwrap().revision;
        let (supported, _) = positions_by_selectability(frame);
        let card = frame.card(supported);
        assert_eq!(card.key().canonical(), "skill:iceBolt");
        let (title, subtitle, brief, description) = source_text(card);
        assert_eq!(title, "Ice Bolt");
        assert_eq!(subtitle, "Level 1 to 2");
        assert_eq!(brief, "Level 2");
        assert_eq!(
            description,
            "Fires 1 bolt of ice that pierces 1 and chills, for 21 damage."
        );
        assert_eq!(frame.identity().snapshot().seq, accepted.seq);
        let save_before = authority_snapshot(&h.runtime);
        let rng_before = h.runtime.session_view().rng_snapshots();
        let draws_before = h.runtime.gameplay_draws();
        let tick_before = h.runtime.session_view().tick();
        let cooldown_before = h
            .runtime
            .session_view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(d2s_sim::skill_casts::SkillKind::IceBolt)
            .remaining_units();
        let key = digit_for_position(supported);
        h.runtime
            .handle_key_event(key, true)
            .expect("digit key selects displayed supported Ice card");
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2);
        assert_eq!(
            h.runtime
                .handle_key_event(key, true)
                .expect_err("held/repeated digit before resolution rejected"),
            NormalRuntimeError::NormalOfferCommandPending {
                revision: accepted_revision,
                command_id: CommandId::new(1).unwrap(),
                action: "pick",
            }
        );
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2);
        h.runtime
            .handle_key_event(key, false)
            .expect("digit release is inert");
        assert_eq!(authority_snapshot(&h.runtime), save_before);
        assert_eq!(h.runtime.session_view().rng_snapshots(), rng_before);
        assert_eq!(h.runtime.gameplay_draws(), draws_before);
        assert_eq!(h.runtime.session_view().tick(), tick_before);
        let window = h.advance(0.0).expect("between-tick Ice pick window");
        assert!(window.had_between_tick);
        assert!(window.published_snapshot.is_some());
        let view = h.runtime.session_view();
        assert_eq!(view.tick(), tick_before);
        assert_eq!(view.state(), &PlayState::Playing);
        assert_eq!(
            view.normal_world()
                .unwrap()
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::IceBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            view.normal_world()
                .unwrap()
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::IceBolt)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(view.rng_snapshots(), rng_before);
        assert_eq!(h.runtime.gameplay_draws(), draws_before);
        assert!(matches!(
            h.runtime.adapter_status().last_ui.unwrap().semantic,
            Some(UiScreenSemanticView::Hud(_))
        ));
        // Repeating the digit on the resulting HUD is a typed screen rejection.
        assert_eq!(
            h.runtime.handle_key_event(key, true),
            Err(NormalRuntimeError::CurrentScreenUnavailable {
                action: NormalUiAction::PickOpeningCard,
                screen: UiScreenClass::Hud,
            })
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
    }

    #[test]
    fn native_normal_offer_forced_keyframe_recovery_rebinds_identity_without_authority_mutation() {
        let mut h = reach_native_normal_offer(OpeningSkill::FireBolt);
        let accepted_old = h.runtime.adapter_status().accepted_snapshot.unwrap();
        let presentation_old = h
            .runtime
            .accepted_normal_offer_presentation()
            .expect("accepted presentation")
            .clone();
        let before = authority_snapshot(&h.runtime);
        h.runtime.session.request_keyframe();
        assert!(h.runtime.session.keyframe_requested());
        let report = h.advance(0.0).expect("forced keyframe recovery window");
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
        assert_eq!(
            presentation_new.frame().controls(),
            presentation_old.frame().controls()
        );
        assert_eq!(authority_snapshot(&h.runtime), before);
        assert!(h.runtime.fatal_error().is_none());
        // Recovered frame remains selectable via the same typed host path.
        let (supported, _) = positions_by_selectability(presentation_new.frame());
        h.runtime
            .handle_normal_offer_pick(supported)
            .expect("pick on recovered keyframe enqueues");
        let pick = h.advance(0.0).expect("between-tick pick window");
        assert!(pick.had_between_tick);
        assert!(pick.published_snapshot.is_some());
        let view = h.runtime.session.view();
        assert_eq!(view.tick(), before.tick);
        assert_eq!(
            view.normal_world()
                .unwrap()
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(view.rng_snapshots(), before.rng);
        assert_eq!(view.gameplay_draws(), before.draws);
    }

    #[test]
    fn native_normal_offer_maps_checked_classic_hud_frame_without_fault() {
        let mut h = reach_native_normal_offer(OpeningSkill::FireBolt);
        let ui = h.runtime.adapter_status().last_ui.expect("accepted UI");
        // Classic HUD opening mapping preserves legacy/opening variants.
        // A separately mapped checked NormalOffer has its own complete frame;
        // no authority fault is latched when its HUD assets are still pending.
        assert!(matches!(
            normal_hud::classic_hud_opening_offer(&NormalOpeningOfferFacts::NotDisplayed),
            Ok(d2s_bevy::classic::hud::ClassicHudOpeningOffer::NotDisplayed)
        ));
        assert!(matches!(
            normal_hud::classic_hud_opening_offer(
                &NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
            ),
            Ok(d2s_bevy::classic::hud::ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp)
        ));
        assert!(matches!(
            normal_hud::classic_hud_opening_offer(&NormalOpeningOfferFacts::NormalLevelUp),
            Err(d2s_bevy::classic::hud::ClassicHudError::UnsupportedScreen {
                screen: "normal_offer"
            })
        ));
        let snapshot = h.runtime.adapter_status().accepted_snapshot.unwrap();
        let meta = classic_hud_frame_meta(
            PresentSnapshotId::new(
                PresentSessionId(snapshot.session.0),
                PresentGenerationId(snapshot.generation.0),
                snapshot.seq,
            ),
            103,
            ui.revision,
        )
        .expect("HUD frame meta");
        let typed = classic_hud_accepted_frame(
            meta,
            &h.runtime.presented[&snapshot].combat_status,
            ui.clone(),
            &NormalOpeningOfferFacts::NormalLevelUp,
        )
        .expect("checked Normal-offer HUD frame");
        assert!(typed.normal_offer_frame().is_some());
        // With the bounded Classic HUD gate, a NormalOffer is honestly pending
        // (not ready, not a runtime/authority fault, not stale paint).
        let hud = ClassicHudRuntime::new();
        let model = h.runtime.ui_model_with_hud(&h.live, &hud);
        assert_eq!(model.screen_class, Some(UiScreenClass::NormalOffer));
        assert!(!model.ready);
        assert!(!model.hud_ready);
        assert!(model.hud_pending);
        assert!(model.error_description.is_none());
        assert!(model.title.contains("NORMAL_HUD_PENDING"));
        assert!(model.title.contains("NORMAL LEVEL-UP OFFER"));
        assert!(model.title.contains("Fire Bolt"));
        assert!(h.runtime.fatal_error().is_none());
        // The accepted NormalOffer remains fully readable independent of the
        // Classic HUD paint limitation.
        assert!(h.runtime.accepted_normal_offer_presentation().is_some());
    }

    #[test]
    fn native_charged_offer_is_inspect_only_and_checked_skip_resolves_between_ticks() {
        let mut h = reach_native_normal_offer(OpeningSkill::ChargedBolt);
        let presentation = assert_desktop_offer_matches_accepted(&h);
        let frame = presentation.frame();
        let accepted_revision = h.runtime.adapter_status().last_ui.unwrap().revision;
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
        let held = frame.card(NormalOfferPosition::FIRST);
        assert_eq!(held.key().canonical(), "skill:chargedBolt");
        assert_eq!(
            held.support(),
            d2s_client_api::normal_offer::NormalOfferCardSupport::Unsupported(
                NormalOfferCardUnsupported::Catalog(
                    NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                )
            )
        );
        let (title, subtitle, brief, description) = source_text(held);
        assert_eq!(title, "Charged Bolt");
        assert_eq!(subtitle, "Level 1 to 2");
        assert_eq!(brief, "Level 2");
        assert_eq!(
            description,
            "Fires 7 sparks of lightning for 12 damage each."
        );
        assert!(h.runtime.fatal_error().is_none());
        assert_eq!(
            h.runtime
                .handle_normal_offer_pick(NormalOfferPosition::FIRST),
            Err(NormalRuntimeError::NormalOfferSelectionRejected(
                NormalOfferSelectionError::CardNotSelectable {
                    position: NormalOfferPosition::FIRST,
                    key: held.key(),
                }
            ))
        );
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(h.runtime.next_command_id_raw(), 1);
        let save_before = authority_snapshot(&h.runtime);
        let rng_before = h.runtime.session_view().rng_snapshots();
        let draws_before = h.runtime.gameplay_draws();
        let tick_before = h.runtime.session_view().tick();
        let cooldown_before = h
            .runtime
            .session_view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(d2s_sim::skill_casts::SkillKind::ChargedBolt)
            .remaining_units();
        // Stale skip epoch and stale UI revision reject before any command.
        let stale_epoch = NormalOfferSkipIntent::new(
            NormalOfferEpoch::try_new(frame.epoch().get() + 1).unwrap(),
            accepted_revision,
        )
        .unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_skip_intent(stale_epoch),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::StaleEpoch { .. }
                )
            ))
        ));
        let stale_rev = NormalOfferSkipIntent::new(frame.epoch(), accepted_revision + 1).unwrap();
        assert!(matches!(
            h.runtime.handle_normal_offer_skip_intent(stale_rev),
            Err(NormalRuntimeError::NormalOfferRejected(
                NormalOfferSelectionRejection::Selection(
                    NormalOfferSelectionError::UiRevisionMismatch { .. }
                )
            ))
        ));
        assert_eq!(h.runtime.pending_input_count(), 0);
        assert_eq!(authority_snapshot(&h.runtime), save_before);
        // Valid skip uses authoritative runtime/epoch/UI revision and enqueues
        // the existing canonical SkipNormalLevelUp action once.
        h.runtime
            .handle_key_event(PrototypeKey::Space, true)
            .expect("valid skip enqueues");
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
            Some(UiRevision::new(accepted_revision).unwrap())
        );
        assert_eq!(
            h.runtime
                .handle_key_event(PrototypeKey::Space, true)
                .expect_err("duplicate pending skip rejected"),
            NormalRuntimeError::NormalOfferCommandPending {
                revision: accepted_revision,
                command_id: CommandId::new(1).unwrap(),
                action: "skip",
            }
        );
        assert_eq!(h.runtime.pending_input_count(), 1);
        assert_eq!(h.runtime.next_command_id_raw(), 2);
        let skip_window = h.advance(0.0).expect("between-tick skip window");
        assert!(skip_window.had_between_tick);
        assert!(skip_window.published_snapshot.is_some());
        let view = h.runtime.session_view();
        assert_eq!(view.tick(), tick_before);
        assert!(matches!(view.state(), PlayState::Playing));
        let world = view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::ChargedBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_ONE),
            "skip never grants or upgrades a card"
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
        assert_eq!(view.rng_snapshots(), rng_before);
        assert_eq!(h.runtime.gameplay_draws(), draws_before);
        assert!(matches!(
            h.runtime.adapter_status().last_ui.unwrap().semantic,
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
    fn native_normal_offer_stale_accepted_ui_and_missing_sidecar_reject_without_command() {
        // Stale accepted UI: authority resolves a valid pick through the real
        // canonical session while the app adapter still shows the old offer.
        let mut h = reach_native_normal_offer(OpeningSkill::FireBolt);
        let presentation = h
            .runtime
            .accepted_normal_offer_presentation()
            .unwrap()
            .clone();
        let frame = presentation.frame();
        let accepted_revision = h.runtime.adapter_status().last_ui.unwrap().revision;
        let (supported, _) = positions_by_selectability(frame);
        let intent = frame
            .selection_intent(supported, frame.card(supported).key())
            .unwrap();
        let request = {
            let view = h.runtime.session_view();
            presentation.validate_pick_intent(&intent, &view).unwrap()
        };
        h.runtime
            .enqueue_input_for_test(request.to_command_input(CommandId::new(50).unwrap()))
            .expect("enqueue canonical pick directly for stale-boundary setup");
        let _authority_advance = h
            .runtime
            .session
            .advance_window(0.0)
            .expect("canonical session resolves pick");
        assert!(matches!(
            h.runtime.session_view().state(),
            PlayState::Playing
        ));
        assert_ne!(
            h.runtime.session_view().ui_revision().get(),
            accepted_revision
        );
        let stale_save = authority_snapshot(&h.runtime);
        let stale_rng = h.runtime.session_view().rng_snapshots();
        let stale_tick = h.runtime.session_view().tick();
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
        assert_eq!(authority_snapshot(&h.runtime), stale_save);
        assert_eq!(h.runtime.session_view().rng_snapshots(), stale_rng);
        assert_eq!(h.runtime.session_view().tick(), stale_tick);

        // Missing sidecar: append a valid accepted frame while removing the
        // app's sealed sidecar; pick fails typed with no command/id/mutation.
        let mut h2 = reach_native_normal_offer(OpeningSkill::FireBolt);
        let accepted = h2.runtime.adapter_status().accepted_snapshot.unwrap();
        let presentation2 = h2
            .runtime
            .accepted_normal_offer_presentation()
            .unwrap()
            .clone();
        let (supported2, _) = positions_by_selectability(presentation2.frame());
        h2.runtime
            .presented
            .get_mut(&accepted)
            .expect("accepted presented meta")
            .normal_offer = None;
        assert!(h2.runtime.accepted_normal_offer_presentation().is_none());
        let save_before = authority_snapshot(&h2.runtime);
        let rng_before = h2.runtime.session_view().rng_snapshots();
        let draws_before = h2.runtime.gameplay_draws();
        let tick_before = h2.runtime.session_view().tick();
        let id_before = h2.runtime.next_command_id_raw();
        assert_eq!(
            h2.runtime.handle_normal_offer_pick(supported2),
            Err(NormalRuntimeError::NormalOfferFactsMissing { snapshot: accepted })
        );
        assert_eq!(h2.runtime.pending_input_count(), 0);
        assert_eq!(h2.runtime.next_command_id_raw(), id_before);
        assert_eq!(authority_snapshot(&h2.runtime), save_before);
        assert_eq!(h2.runtime.session_view().rng_snapshots(), rng_before);
        assert_eq!(h2.runtime.gameplay_draws(), draws_before);
        assert_eq!(h2.runtime.session_view().tick(), tick_before);
        assert!(h2.runtime.fatal_error().is_none());
    }
}
