//! Bounded real Classic live-scene presentation for the Normal staged fixture.
//!
//! This module is the renderer-side live scene over the validated
//! presentation frame stream (`d2s-client-api` -> [`PresentationBridge`]) and
//! the source-backed live pose resolver in [`super::pack`]. It renders a
//! bounded Normal staged-fixture scene containing one Sorceress hero and at
//! most one `fallen1` actor using real classic sprites, a bounded radius-8
//! Blood Moor floor grid and an explicit hero-following camera.
//!
//! # Explicit scope and non-claims
//!
//! * This is **not** a source director, full-game scene, world spawner or
//!   replay parity claim. The only accepted scene is an explicitly marked
//!   bounded Normal staged fixture: the paired typed motion sidecar
//!   ([`ClassicHeroMotion`]) must carry
//!   [`ClassicLiveStage::StagedFixture`] and match the accepted frame's
//!   session, generation, tick and snapshot exactly. Missing, stale or
//!   non-fixture sidecar facts are typed failures, never a neutral pose.
//! * World positions are mapped 1:1 from accepted fixed-point presentation
//!   coordinates to logical right/down Classic coordinates (`1` Q16 world
//!   unit = `1` logical unit). No source-game unit calibration, pointer input
//!   or combat mechanics are claimed or implemented here.
//! * Hero animation clip selection uses the closed [`ClassicHeroMode`]
//!   (`Neutral` = source `STF-NU` at 12.5 fps, `Run` = source `STF-RN` at
//!   25 fps). Fallen1 clip selection uses only the bounded fixture policy
//!   [`ClassicFallen1Mode::Nu`] while the accepted animation contract is
//!   `Unavailable(ActorModeDoesNotDistinguishIdleWalkOrStand)`. This is an
//!   explicit bounded fixture policy, **not** a source fact for all monsters.
//!   Accepted authoritative `TimedAttack` metadata maps strictly to real
//!   Classic Fallen1 `A1`/`A2` only after exact profile/layout/rate/event
//!   validation, using the absolute accepted `frame` verbatim (never a clip
//!   clock/timer). The motion sidecar remains bounded idle `NU` and can never
//!   request or override an attack; any other timed/known state, missing or
//!   mismatched resource metadata fails typed and never falls back to `NU`.
//!   Unknown actor appearances (for example `zombie1`) fail typed; there is no
//!   default actor mapping.
//! * Semantic numeric appearance IDs are not hardcoded here. The host/app
//!   supplies a [`ClassicLiveSceneProfile`] mapping its own hero and `fallen1`
//!   numeric visual/variant IDs (for example from `d2s-host` exports) to the
//!   bounded actor roles.
//! * Accepted typed animation availability remains exactly as received from
//!   the presentation bridge on the spawned [`ClassicLiveActorInfo`]
//!   component: the Normal hero stays `Unavailable(HeroAnimationNotModelled)`
//!   and the `fallen1` actor is either
//!   `Unavailable(ActorModeDoesNotDistinguishIdleWalkOrStand)` (bounded `NU`
//!   clip policy) or exact source-timed `TimedAttack` (absolute accepted
//!   frame, no clip clock). Clip playback never coerces either value to
//!   `Known`; the presentation clock is presentation-only `f64` virtual time
//!   (`Time<Virtual>`) used only by bounded idle/run clips, never wall clock,
//!   authoritative simulation time or timed-attack frames. It pauses while
//!   the accepted UI screen is `Pause` or `LevelUp` without changing any UI
//!   revision.
//!
//! # Placement, facing, depth and camera
//!
//! Accepted entity positions are logical foot points; [`sprite_bevy_translation`]
//! (the single Y-inversion boundary inside [`logical_to_bevy_translation`])
//! applies the resolved frame center offset from the actor foot. Facing is the
//! actual accepted vector passed unchanged to [`classic_facing`] with the
//! source 16-direction hero / 8-direction `fallen1` tables: nonzero finite
//! vectors are never clamped, cardinal-snapped or defaulted. Actor depth is the
//! deterministic [`actor_depth_z`] from accepted world Y, never a Bevy entity
//! ID. The camera eye is exactly the accepted hero foot (not a frame center or
//! static probe origin) with the fixed logical 800x600 viewport.
//!
//! The floor is the same bounded radius-8 (`17x17` = 289 cells) Blood Moor grid
//! built by the existing source `build_floor` helper. If the camera viewport
//! around the hero foot is not covered by that bounded grid (for example the
//! hero moves thousands of logical units away), the scene surfaces the typed
//! [`ClassicLiveSceneError::MissingFloorCoverage`] error and never fabricates
//! additional terrain. The camera still follows the accepted hero foot exactly.
//!
//! # Frame caching, texture creation and epochs
//!
//! Resolved live frames are cached by the provider in the accepted closed
//! `(profile/mode, direction, frame)` namespace with bounded LRU eviction.
//! This Bevy layer creates `Image`/`TextureAtlasLayout` assets lazily only
//! when a frame is actually requested, keyed deterministically by
//! `(profile/mode, direction, frame)` for sprite frames and by page asset path
//! for shared page images, with bounded caps ([`MAX_LIVE_CACHED_FRAMES`],
//! [`MAX_LIVE_CACHED_PAGES`]) and real asset removal on eviction. Preparation
//! eagerly preflights every accepted source page and profile before boot; a
//! missing runtime frame/page is a typed sticky error, never a fallback.
//!
//! On a bridge `render_epoch` change (session/generation reset or keyframe
//! recovery) every live actor sprite and its clip state is retired, the
//! visual asset caches are cleared, and new sprites are allocated for the new
//! presentation IDs without reusing the old mappings.
//!
//! # Bounded hero Known-animation policy
//!
//! An authoritative hero `Unavailable(HeroAnimationNotModelled)` uses the
//! explicit bounded staged-art sidecar policy (`Neutral`/`Run`). A hero
//! `Known` state is accepted only when it is demonstrably compatible with the
//! closed bounded profile: `Known(Idle)` with `Neutral`, or `Known(Move)` with
//! `Run`, default animation variant, and no `duration_ticks` (the accepted
//! 8-frame clips at 12.5/25 fps are 19.2/9.6 canonical 30 Hz ticks per cycle,
//! so no integer tick duration can be verified without rounding). Every other
//! known semantic (`Attack`, `Cast`, `Hit`, `Death`, `Dead`, `Spawn`,
//! `Interact`), mismatched mode, non-default variant, supplied duration or
//! any known Fallen1 state fails typed as
//! [`ClassicLiveSceneError::AnimationAvailability`]; it never falls back to
//! an `Idle`/`NU` pose. Supported known states are preserved exactly on
//! [`ClassicLiveActorInfo::animation`].
//!
//! # Bounded motion sidecar queue
//!
//! [`ClassicLiveMotionQueue`] has an absolute fixed capacity
//! ([`MAX_LIVE_MOTION_QUEUE_CAPACITY`] = [`MAX_FRAMES_PER_UPDATE`], one drain
//! window). `push_back` returns a typed
//! [`ClassicLiveMotionQueueError::QueueFull`] at capacity without dropping,
//! overwriting or reordering existing sidecars; the producer boundary is
//! [`ClassicLiveMotionSource::try_push_motion`]. The consumer boundary never
//! substitutes a missing paired sidecar with a neutral body or stale frame: a
//! missing sidecar is a sticky typed
//! [`ClassicLiveSceneError::MissingMotionSidecar`].
//!
//! # Runtime status, sticky errors and recovery
//!
//! [`ClassicLiveRuntimeStatus`] is a typed resource for a future app UI to
//! render visible fatal messages. Any missing/invalid sidecar, bridge
//! rejection, unknown actor, unsupported attack mode, provider failure,
//! missing floor coverage or invalid facing latches the **first** typed error
//! (sticky: later failures do not replace it), clears every live actor sprite,
//! clip playhead and visual asset cache (never pretending the last pose is
//! alive), and requests at most one recovery keyframe hint from the source.
//!
//! * The normal drain consumes at most one validated frame/sidecar pair per
//!   `Update`; the first bridge or renderer error stops the batch immediately.
//!   Later queued frames/sidecars are not consumed on that update and stay
//!   paired at the front of their bounded queues.
//! * While the bridge reports `needs_keyframe` (or retains a rejection), the
//!   live scene never keeps or renders actors, even if the bridge state was
//!   externally/corruptly latched or a keyframe was already accepted.
//! * Deltas consumed after an error never apply, never clear the error and
//!   never clear a latched bridge needs-keyframe state.
//! * An earlier or already-seen keyframe cannot prove recovery from a later
//!   rejection. Recovery requires a **new** self-contained keyframe delivered
//!   after the error, with a matching typed sidecar identity/stage, accepted
//!   by the bridge during recovery, and then fully validated and rendered
//!   (actor/pose/asset/floor/camera checks) with the same snapshot, tick and
//!   renderer epoch in the sync stage before the sticky error clears. A
//!   renderer availability failure on a keyframe remains non-recoverable
//!   until a new matching keyframe is delivered from the source.
//!
//! This plugin does **not** mount any procedural colored-square presentation
//! system or `ClassicPresentationPlugin`/`PresentationPlugin`; it owns the
//! single bounded drain of [`PresentationFrameSource`] into
//! [`PresentationBridge`] and never publishes state back to the host/source.

#[path = "live_projectiles.rs"]
pub mod live_projectiles;

pub use live_projectiles::{
    ClassicLiveProjectileAppearance, ClassicLiveProjectileDeferredEffects,
    ClassicLiveProjectileError, ClassicLiveProjectileGeometry, ClassicLiveProjectileInfo,
    ClassicLiveProjectilePlacement, ClassicLiveProjectilePreparedProfile,
    ClassicLiveProjectileResolvedFrame, ClassicLiveProjectileVisualKey, ClassicProjectilePageKey,
    MAX_LIVE_PROJECTILE_FRAMES, MAX_LIVE_PROJECTILE_PAGES, MAX_LIVE_PROJECTILES,
    MAX_LIVE_RETIRED_PROJECTILES,
};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

use bevy::asset::AssetServer;
use bevy::camera::{CompositingSpace, ScalingMode};
use bevy::image::Image;
use bevy::mesh::{Mesh, Mesh2d};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::time::Virtual;

use d2s_classic_assets::geometry::PixelSize;
use d2s_classic_assets::missiles::ClassicProjectileProfile;
use d2s_classic_assets::path::AssetRelPath;
use d2s_classic_assets::{ClassicAssetError, TILE_CELL_HEIGHT, TILE_CELL_WIDTH};

use super::projectile_material::{
    CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE, ClassicProjectileMaterial,
    ClassicProjectileMaterialInitError, register_classic_projectile_material,
};
use live_projectiles::{
    CachedProjectilePageAssets, ClassicLiveProjectileMaterialState,
    ClassicLiveProjectileSceneState, ClassicProjectilePageVerifier, LiveProjectileRender,
    compute_projectile_placement, profile_for_skill, projectile_material_component,
    projectile_page_image, require_source_compositing_space,
    validate_resolved_projectile_frame_with_verifier, validate_timed_projectile_view,
};

use super::placement::{
    ClassicCameraConfig, FLOOR_Z, LOGICAL_VIEWPORT_HEIGHT_F32, LOGICAL_VIEWPORT_WIDTH_F32,
    LogicalPoint, PlacementError, actor_depth_z, classic_facing, logical_to_bevy_translation,
    sprite_bevy_translation, tile_center_logical,
};
use super::prepared::{
    ClassicFloorReport, ClassicImageKey, ClassicSpriteRole, PreparedAtlas, PreparedImage,
    PreparedSprite,
};
use super::scene::{atlas_layout_from_prepared, image_from_rgba8};
use super::visual::{
    ClassicFallen1Mode, ClassicFrameDiagnostics, ClassicHeroMode, ClassicLiveAnimationMetadata,
    ClassicLiveClipClock, ClassicLiveProfile, ClassicLiveResolvedFrame, ClassicPageImage,
    ClassicResolvedSurface, ClassicSceneError, MAX_CACHED_FRAMES, MAX_CACHED_PAGES,
    PROBE_FLOOR_GRID_RADIUS,
};
use crate::presentation::bridge::{FrameRejection, PresentationBridge};
use crate::presentation::plugin::{MAX_FRAMES_PER_UPDATE, PresentationFrameSource};
use crate::presentation::view::{
    AnimSemanticView, AnimStateView, AnimationUnavailableView, ClientAnimationView, GenerationId,
    PresentationEntityId, PresentationPayloadView, SessionId, SnapshotId, Tick,
    TimedAttackModeView, TimedAttackView, TimedProjectileView, UiScreenClass, UnknownUiScreenId,
};

/// Maximum distinct `fallen1` actors in the bounded Normal-offer fixture.
/// This is an explicit presentation-fixture cap, not a director or enemy bound.
pub const MAX_LIVE_FALLEN1_ACTORS: usize = 5;
/// Maximum live actor sprites in the bounded staged fixture (one Sorceress and
/// up to five distinct `fallen1` actors).
pub const MAX_LIVE_ACTORS: usize = 1 + MAX_LIVE_FALLEN1_ACTORS;
/// Maximum cached resolved-frame Bevy visual assets (keyed by profile/mode,
/// direction and frame) in the live scene.
pub const MAX_LIVE_CACHED_FRAMES: usize = MAX_CACHED_FRAMES;
/// Maximum cached shared decoded page Bevy texture assets in the live scene.
pub const MAX_LIVE_CACHED_PAGES: usize = MAX_CACHED_PAGES;
/// Absolute fixed capacity of [`ClassicLiveMotionQueue`], equal to the
/// presentation drain bound [`MAX_FRAMES_PER_UPDATE`]: one bounded drain
/// consumes at most this many frames and therefore at most this many paired
/// typed sidecars per update. A producer can never grow paired sidecar history
/// beyond one drain window; a push beyond it fails typed at the boundary.
pub const MAX_LIVE_MOTION_QUEUE_CAPACITY: usize = MAX_FRAMES_PER_UPDATE;
/// Default capacity of [`ClassicLiveMotionQueue::new`] (the absolute fixed
/// bound [`MAX_LIVE_MOTION_QUEUE_CAPACITY`]).
pub const DEFAULT_LIVE_MOTION_QUEUE_CAPACITY: usize = MAX_LIVE_MOTION_QUEUE_CAPACITY;
/// Bounded floor grid half radius (matches the existing probe floor helper).
pub const CLASSIC_LIVE_FLOOR_RADIUS: i32 = PROBE_FLOOR_GRID_RADIUS;
/// Number of floor cells in the bounded radius-8 grid (`17 * 17`).
pub const CLASSIC_LIVE_FLOOR_CELLS: usize = 289;
/// Real pinned classic Fallen1 `A1` frames per direction (10 at 25 fps with
/// event frame 7 in the verified source timing). Source-timed attack
/// presentation rejects any metadata that disagrees with this layout.
pub const FALLEN1_ATTACK1_FRAMES_PER_DIRECTION: u32 = 10;
/// Real pinned classic Fallen1 `A1` event frame.
pub const FALLEN1_ATTACK1_EVENT_FRAME: u32 = 7;
/// Real pinned classic Fallen1 `A2` frames per direction (15 at 25 fps with
/// event frame 8 in the verified source timing).
pub const FALLEN1_ATTACK2_FRAMES_PER_DIRECTION: u32 = 15;
/// Real pinned classic Fallen1 `A2` event frame.
pub const FALLEN1_ATTACK2_EVENT_FRAME: u32 = 8;

/// Typed reason a source-timed attack presentation cannot be mapped to the
/// bounded real classic Fallen1 `A1`/`A2` resource. Every reason is visible
/// and never falls back to `NU`, a static pose or an invented clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassicTimedAttackError {
    /// The accepted protocol timed-attack view fails canonical validation
    /// (non-reduced/zero fps, frame/clock derivation mismatch, event flag
    /// mismatch, out-of-range frame/event/clock, or clock at/past completion).
    InvalidCanonicalState,
    /// The prepared scene has no metadata entry for this attack profile.
    MissingMetadata,
    /// The resource metadata itself is invalid or names another profile.
    InvalidMetadata,
    /// The resource metadata carries only a display-only float fps and no
    /// exact rational source provenance.
    MissingExactFps,
    /// Resource metadata does not declare the classic 8-direction layout.
    DirectionsMismatch,
    /// Resource metadata/declared layout does not match the pinned classic
    /// Fallen1 `A1`/`A2` frame count.
    LayoutMismatch,
    /// Protocol `frames_per_direction` disagrees with the resource layout.
    FramesPerDirectionMismatch,
    /// Resource event map or protocol event frame disagrees with the pinned
    /// classic Fallen1 attack event frame.
    EventFrameMismatch,
    /// Exact rational resource fps is not equivalent to the protocol rate by
    /// cross-multiplication.
    FpsMismatch,
    /// Protocol frame index is outside the validated resource frame bounds.
    FrameOutOfRange,
    /// Provider returned a frame/direction/profile/animation identity that
    /// does not match the validated attack request.
    ResolvedFrameMismatch,
    /// Resolved classic frame geometry is empty, malformed or not a real
    /// packed page region with valid frame box/source rect/trim/page bounds.
    ResolvedGeometryInvalid,
}

impl std::fmt::Display for ClassicTimedAttackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidCanonicalState => f.write_str(
                "accepted timed attack view fails canonical frame/rate/clock validation",
            ),
            Self::MissingMetadata => {
                f.write_str("no precompiled live metadata exists for the attack profile")
            }
            Self::InvalidMetadata => f.write_str(
                "classic attack resource metadata is invalid or names another profile",
            ),
            Self::MissingExactFps => f.write_str(
                "classic attack resource metadata has no exact rational source fps provenance",
            ),
            Self::DirectionsMismatch => f.write_str(
                "classic attack resource directions disagree with the classic Fallen1 8-direction layout",
            ),
            Self::LayoutMismatch => f.write_str(
                "classic attack resource frame layout disagrees with the pinned Fallen1 A1/A2 layout",
            ),
            Self::FramesPerDirectionMismatch => f.write_str(
                "timed attack frames_per_direction disagrees with the validated resource layout",
            ),
            Self::EventFrameMismatch => f.write_str(
                "timed attack event frame disagrees with the validated classic Fallen1 event map",
            ),
            Self::FpsMismatch => f.write_str(
                "exact rational resource fps is not equivalent to the protocol timed attack rate",
            ),
            Self::FrameOutOfRange => {
                f.write_str("timed attack frame index is outside the validated resource bounds")
            }
            Self::ResolvedFrameMismatch => f.write_str(
                "resolved classic attack frame identity disagrees with the validated timed request",
            ),
            Self::ResolvedGeometryInvalid => f.write_str(
                "resolved classic attack frame geometry is empty or invalid for a real packed Fallen1 frame",
            ),
        }
    }
}

impl std::error::Error for ClassicTimedAttackError {}

/// Closed set of live profiles precompiled by preparation before sealing the
/// pack: hero `NU`/`RN` and Fallen1 `NU`/`A1`/`A2`.
pub const CLASSIC_LIVE_PREPARED_PROFILES: [ClassicLiveProfile; 5] = [
    ClassicLiveProfile::SorceressEmpty {
        mode: ClassicHeroMode::Neutral,
    },
    ClassicLiveProfile::SorceressEmpty {
        mode: ClassicHeroMode::Run,
    },
    ClassicLiveProfile::Fallen1 {
        mode: ClassicFallen1Mode::Nu,
    },
    ClassicLiveProfile::Fallen1 {
        mode: ClassicFallen1Mode::Attack1,
    },
    ClassicLiveProfile::Fallen1 {
        mode: ClassicFallen1Mode::Attack2,
    },
];

/// Typed live-scene failure. Every failure is visible and never replaced by a
/// neutral pose, colored square, guessed actor mapping, invented terrain or
/// silent fallback.
#[derive(Debug)]
pub enum ClassicLiveSceneError {
    /// Underlying classic asset/runtime failure.
    Classic(ClassicSceneError),
    /// Prepared live assets/metadata/floor configuration is invalid.
    InvalidPreparedScene { reason: String },
    /// Precompiled metadata for a required live profile is missing.
    MissingAnimationMetadata { profile: ClassicLiveProfile },
    /// The bounded radius-8 floor does not cover the 800x600 camera viewport
    /// around the accepted hero foot.
    MissingFloorCoverage { eye: LogicalPoint },
    /// No typed motion sidecar accompanied an accepted frame.
    MissingMotionSidecar { snapshot: SnapshotId },
    /// Sidecar session does not match the accepted frame snapshot session.
    MotionSessionMismatch { expected: SessionId, got: SessionId },
    /// Sidecar generation does not match the accepted frame snapshot
    /// generation.
    MotionGenerationMismatch {
        expected: GenerationId,
        got: GenerationId,
    },
    /// Sidecar tick does not match the accepted frame tick.
    MotionTickMismatch { expected: Tick, got: Tick },
    /// Sidecar snapshot does not match the accepted frame snapshot.
    MotionSnapshotMismatch {
        expected: SnapshotId,
        got: SnapshotId,
    },
    /// Sidecar stage is not an explicit bounded Normal staged fixture.
    MotionStageNotStagedFixture { snapshot: SnapshotId },
    /// Accepted appearance does not map to a bounded actor role.
    UnsupportedLiveActor { visual: u32, variant: u16 },
    /// A real duplicate `PresentationEntityId` was received for this role.
    DuplicateLiveActor { role: ClassicLiveActorRole },
    /// A bounded same-role cohort exceeded its declared capacity without any
    /// entity being filtered out or renumbered.
    TooManyLiveActors {
        role: ClassicLiveActorRole,
        count: usize,
        max: usize,
    },
    /// The bounded fixture has no Sorceress hero actor.
    MissingHeroActor,
    /// The motion sidecar requested an attacking Fallen1 mode. The bounded
    /// sidecar policy remains idle `NU`; attacks are selected only by an
    /// accepted authoritative `TimedAttack` animation state, never by the
    /// sidecar, symbolically or by inventing a clip.
    UnsupportedFallen1Attack { mode: ClassicFallen1Mode },
    /// An accepted source-timed `TimedAttack` cannot be mapped to the exact
    /// bounded real classic Fallen1 `A1`/`A2` resource.
    TimedAttack {
        profile: ClassicLiveProfile,
        reason: ClassicTimedAttackError,
    },
    /// Accepted typed animation availability does not match the bounded
    /// fixture actor contract (for example a `Known` attack on `fallen1`).
    AnimationAvailability {
        role: ClassicLiveActorRole,
        got: ClientAnimationView,
    },
    /// An accepted frame carries frame protocol v5 `TimedProjectile` metadata.
    /// The bounded Classic live scene has no projectile actor role, flight/
    /// impact window, missile material runtime or shader; this is explicitly
    /// and atomically unsupported rather than presented as a neutral/fake pose.
    UnsupportedTimedProjectile { state: TimedProjectileView },
    /// The presentation bridge rejected a frame.
    BridgeRejected { rejection: FrameRejection },
    /// The presentation bridge is latched for keyframe recovery without a
    /// retained rejection record (for example after a corrupt bridge state).
    /// The live scene never renders actors while the bridge needs a keyframe.
    BridgeNeedsKeyframe { snapshot: Option<SnapshotId> },
    /// Accepted UI screen id could not be decoded to a canonical screen class.
    UnknownUiScreen { error: UnknownUiScreenId },
    /// The live frame provider failed to resolve a requested pose.
    Provider {
        profile: ClassicLiveProfile,
        source: ClassicSceneError,
    },
    /// The provider returned a frame whose identity disagrees with the
    /// requested `(profile, direction, frame)` key.
    ResolvedFrameMismatch {
        expected_profile: ClassicLiveProfile,
        expected_direction: u8,
        expected_frame: u32,
        got_profile: ClassicLiveProfile,
        got_direction: u8,
        got_frame: u32,
    },
    /// The shared live provider lock is unavailable (poisoned); the scene does
    /// not guess or skip frames.
    ProviderUnavailable { reason: &'static str },
    /// The live camera entity is missing after startup.
    MissingCamera,
    /// Classic primary-projectile preparation/rendering failure.
    Projectile(ClassicLiveProjectileError),
}

impl std::fmt::Display for ClassicLiveSceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Classic(error) => write!(f, "classic live scene asset failure: {error}"),
            Self::InvalidPreparedScene { reason } => {
                write!(f, "prepared classic live scene is invalid: {reason}")
            }
            Self::MissingAnimationMetadata { profile } => {
                write!(f, "missing precompiled live metadata for {profile:?}")
            }
            Self::MissingFloorCoverage { eye } => write!(
                f,
                "bounded radius-{PROBE_FLOOR_GRID_RADIUS} floor does not cover the 800x600 camera viewport around hero foot ({:.2}, {:.2})",
                eye.x, eye.y
            ),
            Self::MissingMotionSidecar { snapshot } => {
                write!(f, "missing typed motion sidecar for snapshot {snapshot:?}")
            }
            Self::MotionSessionMismatch { expected, got } => write!(
                f,
                "motion sidecar session {got:?} does not match accepted frame session {expected:?}"
            ),
            Self::MotionGenerationMismatch { expected, got } => write!(
                f,
                "motion sidecar generation {got:?} does not match accepted frame generation {expected:?}"
            ),
            Self::MotionTickMismatch { expected, got } => write!(
                f,
                "motion sidecar tick {got:?} does not match accepted frame tick {expected:?}"
            ),
            Self::MotionSnapshotMismatch { expected, got } => write!(
                f,
                "motion sidecar snapshot {got:?} does not match accepted frame snapshot {expected:?}"
            ),
            Self::MotionStageNotStagedFixture { snapshot } => write!(
                f,
                "motion sidecar for snapshot {snapshot:?} is not an explicit bounded Normal staged fixture"
            ),
            Self::UnsupportedLiveActor { visual, variant } => write!(
                f,
                "live scene actor appearance visual {visual} variant {variant} is not in the bounded actor profile"
            ),
            Self::DuplicateLiveActor { role } => {
                write!(
                    f,
                    "live scene received more than one bounded {role:?} actor"
                )
            }
            Self::TooManyLiveActors { role, count, max } => {
                write!(
                    f,
                    "live scene received {count} distinct {role:?} actors; the bounded fixture allows at most {max}"
                )
            }
            Self::MissingHeroActor => {
                f.write_str("live scene has no accepted bounded Sorceress hero actor")
            }
            Self::UnsupportedFallen1Attack { mode } => write!(
                f,
                "live Fallen1 motion sidecar mode {} cannot request or override an attack; only accepted authoritative TimedAttack metadata selects real A1/A2 frames",
                mode.mode_code()
            ),
            Self::TimedAttack { profile, reason } => write!(
                f,
                "live classic timed attack profile {} is unsupported: {reason}",
                profile.profile_name()
            ),
            Self::AnimationAvailability { role, got } => write!(
                f,
                "live scene {role:?} carries unsupported typed animation availability {got:?}"
            ),
            Self::UnsupportedTimedProjectile { state } => write!(
                f,
                "live scene does not render typed projectile animation {state:?}; Classic projectile flight/impact visuals are unsupported"
            ),
            Self::BridgeRejected { rejection } => {
                write!(f, "presentation bridge rejected live frame: {rejection:?}")
            }
            Self::BridgeNeedsKeyframe { snapshot } => write!(
                f,
                "presentation bridge requires a full keyframe before snapshot {snapshot:?} can render"
            ),
            Self::UnknownUiScreen { error } => write!(f, "{error}"),
            Self::Provider { profile, source } => {
                write!(f, "live frame provider failed for {profile:?}: {source}")
            }
            Self::ResolvedFrameMismatch {
                expected_profile,
                expected_direction,
                expected_frame,
                got_profile,
                got_direction,
                got_frame,
            } => write!(
                f,
                "live frame provider returned {got_profile:?} direction {got_direction} frame {got_frame}, expected {expected_profile:?} direction {expected_direction} frame {expected_frame}"
            ),
            Self::ProviderUnavailable { reason } => {
                write!(f, "live frame provider is unavailable: {reason}")
            }
            Self::MissingCamera => f.write_str("live scene camera entity is missing"),
            Self::Projectile(error) => write!(f, "classic live projectile failure: {error}"),
        }
    }
}

impl std::error::Error for ClassicLiveSceneError {}

impl From<ClassicSceneError> for ClassicLiveSceneError {
    fn from(error: ClassicSceneError) -> Self {
        match error {
            ClassicSceneError::Projectile(error) => Self::Projectile(error),
            other => Self::Classic(other),
        }
    }
}

impl From<ClassicLiveProjectileError> for ClassicLiveSceneError {
    fn from(error: ClassicLiveProjectileError) -> Self {
        Self::Projectile(error)
    }
}

impl From<PlacementError> for ClassicLiveSceneError {
    fn from(error: PlacementError) -> Self {
        Self::Classic(ClassicSceneError::Placement(error))
    }
}

impl From<ClassicAssetError> for ClassicLiveSceneError {
    fn from(error: ClassicAssetError) -> Self {
        Self::Classic(ClassicSceneError::Asset(error))
    }
}

/// Explicit non-authoritative opening marker of the bounded Normal staged
/// fixture. A future app maps `d2s-sim`/`d2s-host` `NormalFixtureOpening`
/// values into this closed renderer-side marker without `d2s-bevy` depending on
/// simulation crates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassicLiveFixtureOpening {
    /// Fresh-run canonical first hand (no implicit opening card).
    CanonicalFirstHand,
    /// Explicit fixture-only pinned opening skill.
    PinnedOpeningSkill,
}

impl ClassicLiveFixtureOpening {
    /// Bounded marker name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::CanonicalFirstHand => "canonical_first_hand",
            Self::PinnedOpeningSkill => "pinned_opening_skill",
        }
    }
}

/// Explicit stage carried by the typed motion sidecar. Only
/// [`Self::StagedFixture`] is accepted by the live scene; an inactive stage is
/// a typed failure, never a neutral pose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassicLiveStage {
    /// No active bounded staged fixture.
    NotStagedFixture,
    /// Explicit bounded Normal staged fixture with its opening marker.
    StagedFixture {
        /// Non-none fixture opening marker.
        opening: ClassicLiveFixtureOpening,
    },
}

impl ClassicLiveStage {
    /// Whether this stage is an explicit staged fixture.
    pub const fn is_staged_fixture(self) -> bool {
        matches!(self, Self::StagedFixture { .. })
    }
}

/// Typed per-frame motion sidecar DTO paired with one accepted presentation
/// frame.
///
/// A future host/app worker maps read-only authoritative stage facts (without
/// depending on Bevy) into this DTO and pairs it with the matching validated
/// frame. All identity fields must match the accepted frame header exactly;
/// stale or missing facts fail typed. Hero/Fallen1 mode fields are bounded
/// fixture policy selectors, not authoritative simulation state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassicHeroMotion {
    /// Explicit bounded fixture stage.
    pub stage: ClassicLiveStage,
    /// Matched accepted session.
    pub session: SessionId,
    /// Matched accepted generation.
    pub generation: GenerationId,
    /// Matched accepted post-step tick.
    pub tick: Tick,
    /// Matched accepted snapshot.
    pub snapshot: SnapshotId,
    /// Bounded hero clip mode policy.
    pub hero_mode: ClassicHeroMode,
    /// Bounded Fallen1 clip mode policy (currently only `Nu` with an
    /// unavailable Normal animation contract is accepted).
    pub fallen1_mode: ClassicFallen1Mode,
}

impl ClassicHeroMotion {
    /// Construct an explicit staged-fixture sidecar matched to `snapshot` and
    /// `tick`.
    pub const fn staged_fixture(
        opening: ClassicLiveFixtureOpening,
        snapshot: SnapshotId,
        tick: Tick,
        hero_mode: ClassicHeroMode,
        fallen1_mode: ClassicFallen1Mode,
    ) -> Self {
        Self {
            stage: ClassicLiveStage::StagedFixture { opening },
            session: snapshot.session,
            generation: snapshot.generation,
            tick,
            snapshot,
            hero_mode,
            fallen1_mode,
        }
    }

    /// Construct an explicit non-fixture sidecar (rejected typed by the live
    /// scene).
    pub const fn not_staged_fixture(
        snapshot: SnapshotId,
        tick: Tick,
        hero_mode: ClassicHeroMode,
        fallen1_mode: ClassicFallen1Mode,
    ) -> Self {
        Self {
            stage: ClassicLiveStage::NotStagedFixture,
            session: snapshot.session,
            generation: snapshot.generation,
            tick,
            snapshot,
            hero_mode,
            fallen1_mode,
        }
    }

    /// Validate this sidecar against an accepted frame identity and require an
    /// explicit staged-fixture stage.
    pub fn validate_for_frame(
        &self,
        snapshot: SnapshotId,
        tick: Tick,
    ) -> Result<(), ClassicLiveSceneError> {
        if self.session != snapshot.session {
            return Err(ClassicLiveSceneError::MotionSessionMismatch {
                expected: snapshot.session,
                got: self.session,
            });
        }
        if self.generation != snapshot.generation {
            return Err(ClassicLiveSceneError::MotionGenerationMismatch {
                expected: snapshot.generation,
                got: self.generation,
            });
        }
        if self.tick != tick {
            return Err(ClassicLiveSceneError::MotionTickMismatch {
                expected: tick,
                got: self.tick,
            });
        }
        if self.snapshot != snapshot {
            return Err(ClassicLiveSceneError::MotionSnapshotMismatch {
                expected: snapshot,
                got: self.snapshot,
            });
        }
        if !self.stage.is_staged_fixture() {
            return Err(ClassicLiveSceneError::MotionStageNotStagedFixture { snapshot });
        }
        Ok(())
    }
}

/// Bounded live actor role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicLiveActorRole {
    /// Empty-loadout Sorceress hero.
    Hero,
    /// Bounded `fallen1` staged-fixture actor.
    Fallen1,
}

impl ClassicLiveActorRole {
    /// Source sheet direction count for the bounded role (16 for the Sorceress
    /// gear composition, 8 for the packed `fallen1` sheet).
    pub const fn directions(self) -> u32 {
        match self {
            Self::Hero => 16,
            Self::Fallen1 => 8,
        }
    }

    /// Expected typed animation availability reason in the current bounded
    /// contract.
    pub const fn expected_unavailable(self) -> AnimationUnavailableView {
        match self {
            Self::Hero => AnimationUnavailableView::HeroAnimationNotModelled,
            Self::Fallen1 => AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand,
        }
    }
}

/// Configurable numeric semantic appearance pair (`visual`, `variant`) for one
/// bounded live actor role. No host numeric ID is hardcoded in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicLiveActorVisual {
    /// Numeric semantic visual ID from the accepted projection/appearance.
    pub visual: u32,
    /// Versioned semantic appearance variant.
    pub variant: u16,
}

impl ClassicLiveActorVisual {
    /// Construct a numeric semantic appearance pair.
    pub const fn new(visual: u32, variant: u16) -> Self {
        Self { visual, variant }
    }
}

/// Caller-supplied bounded actor appearance mapping. The app maps its own
/// numeric semantic visual/variant IDs (for example `d2s-host` exports) to the
/// closed hero/fallen1 roles; no host path or ID constant is assumed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicLiveSceneProfile {
    /// Accepted appearance for the bounded Sorceress hero.
    pub hero: ClassicLiveActorVisual,
    /// Accepted appearance for the bounded `fallen1` actor.
    pub fallen1: ClassicLiveActorVisual,
}

impl ClassicLiveSceneProfile {
    /// Construct from numeric semantic visual/variant pairs.
    pub const fn new(
        hero_visual: u32,
        hero_variant: u16,
        fallen1_visual: u32,
        fallen1_variant: u16,
    ) -> Self {
        Self {
            hero: ClassicLiveActorVisual::new(hero_visual, hero_variant),
            fallen1: ClassicLiveActorVisual::new(fallen1_visual, fallen1_variant),
        }
    }

    /// Validate that the two actor appearances are distinguishable.
    pub fn validate(&self) -> Result<(), ClassicLiveSceneError> {
        if self.hero == self.fallen1 {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "hero and fallen1 numeric appearance mapping must differ".to_string(),
            });
        }
        Ok(())
    }

    /// Resolve an accepted numeric appearance to a bounded actor role. Unknown
    /// appearances (for example `zombie1`) return `None` and are rejected typed
    /// by the scene; there is no default actor.
    pub const fn resolve_actor(&self, visual: u32, variant: u16) -> Option<ClassicLiveActorRole> {
        if visual == self.hero.visual && variant == self.hero.variant {
            Some(ClassicLiveActorRole::Hero)
        } else if visual == self.fallen1.visual && variant == self.fallen1.variant {
            Some(ClassicLiveActorRole::Fallen1)
        } else {
            None
        }
    }
}

/// Source-backed live pose provider boundary. Implementors resolve closed
/// live profiles/directions/frames and expose validated source metadata. All
/// failures are typed; there is no placeholder fallback.
pub trait ClassicLiveFrameProvider: Send + Sync {
    /// Validated source animation metadata for a closed live profile.
    fn live_animation_metadata(
        &mut self,
        profile: ClassicLiveProfile,
    ) -> Result<ClassicLiveAnimationMetadata, ClassicSceneError>;

    /// Lazily resolve one live pose frame in the closed profile namespace.
    fn resolve_live_frame(
        &mut self,
        profile: ClassicLiveProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError>;

    /// Lazily resolve one closed primary-projectile source frame from the
    /// provider's validated decoded page. Providers without a projectile
    /// capability keep this typed failure instead of fabricating a frame.
    fn resolve_live_projectile_frame(
        &mut self,
        profile: ClassicProjectileProfile,
        _direction: u8,
        _frame: u32,
    ) -> Result<Arc<ClassicLiveProjectileResolvedFrame>, ClassicLiveProjectileError> {
        Err(ClassicLiveProjectileError::ProviderUnsupported { profile })
    }
}

/// One bounded radius-8 floor grid slice reused from the existing source
/// `build_floor` helper.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveFloor {
    /// Decoded terrain atlas image (RGBA8).
    pub image: PreparedImage,
    /// Atlas layout covering the distinct source tile rects.
    pub atlas: PreparedAtlas,
    /// Prepared floor tile sprites in deterministic order (289 cells).
    pub sprites: Vec<PreparedSprite>,
    /// Bounded floor evidence report.
    pub report: ClassicFloorReport,
}

impl ClassicLiveFloor {
    /// Validate the bounded floor invariants. Invalid floor data is a typed
    /// failure, never partial terrain.
    pub fn validate(&self) -> Result<(), ClassicLiveSceneError> {
        if self.report.grid_radius != PROBE_FLOOR_GRID_RADIUS {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: format!(
                    "live floor grid radius {} does not match bounded radius {PROBE_FLOOR_GRID_RADIUS}",
                    self.report.grid_radius
                ),
            });
        }
        if self.report.cell_count != CLASSIC_LIVE_FLOOR_CELLS
            || self.sprites.len() != CLASSIC_LIVE_FLOOR_CELLS
        {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: format!(
                    "live floor must contain exactly {CLASSIC_LIVE_FLOOR_CELLS} cells, found report={} sprites={}",
                    self.report.cell_count,
                    self.sprites.len()
                ),
            });
        }
        let expected_page_key = ClassicImageKey::Page {
            path: self.report.atlas_path.clone(),
        };
        if self.image.key != expected_page_key
            || self.atlas.page_key != expected_page_key
            || self.image.width != self.report.atlas_width
            || self.image.height != self.report.atlas_height
            || self.atlas.page_width != self.report.atlas_width
            || self.atlas.page_height != self.report.atlas_height
        {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor image, atlas and report disagree on page identity/dimensions"
                    .to_string(),
            });
        }
        if self.image.width == 0 || self.image.height == 0 {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor image dimensions must be non-zero".to_string(),
            });
        }
        let expected_bytes = u64::from(self.image.width)
            .checked_mul(u64::from(self.image.height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor image byte size overflowed".to_string(),
            })?;
        if expected_bytes != self.image.rgba8.len() as u64 {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor image RGBA8 length disagrees with its dimensions".to_string(),
            });
        }
        if self.atlas.rects.is_empty()
            || self.report.distinct_source_rects != self.atlas.rects.len()
        {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor atlas rect count disagrees with its report".to_string(),
            });
        }
        for rect in &self.atlas.rects {
            if rect.width != TILE_CELL_WIDTH
                || rect.height != TILE_CELL_HEIGHT
                || !rect.is_within(d2s_classic_assets::geometry::PixelSize::new(
                    self.image.width,
                    self.image.height,
                ))
            {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: "live floor atlas rect is out of bounds or not a full tile cell"
                        .to_string(),
                });
            }
        }
        let mut cells = BTreeSet::new();
        let mut distinct_tiles = BTreeSet::new();
        for sprite in &self.sprites {
            let ClassicSpriteRole::FloorTile { tx, ty, tile_index } = sprite.role else {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: "live floor sprite list contains a non-floor role".to_string(),
                });
            };
            if !(-PROBE_FLOOR_GRID_RADIUS..=PROBE_FLOOR_GRID_RADIUS).contains(&tx)
                || !(-PROBE_FLOOR_GRID_RADIUS..=PROBE_FLOOR_GRID_RADIUS).contains(&ty)
            {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!("live floor cell ({tx}, {ty}) is outside the bounded radius"),
                });
            }
            if !cells.insert((tx, ty)) {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!("duplicate live floor cell ({tx}, {ty})"),
                });
            }
            distinct_tiles.insert(tile_index);
            let expected_center = tile_center_logical(tx, ty)?;
            if sprite.foot_logical != expected_center
                || sprite.center_offset != LogicalPoint::ORIGIN
                || sprite.logical_center != expected_center
                || sprite.visible_size != [TILE_CELL_WIDTH as f32, TILE_CELL_HEIGHT as f32]
                || sprite.z != FLOOR_Z
                || sprite.image_key != expected_page_key
            {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!(
                        "live floor cell ({tx}, {ty}) placement/geometry is inconsistent"
                    ),
                });
            }
            let Some(region) = sprite.atlas_region else {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!("live floor cell ({tx}, {ty}) has no atlas region"),
                });
            };
            let Some(rect) = self.atlas.rects.get(region) else {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!("live floor cell ({tx}, {ty}) atlas region is out of bounds"),
                });
            };
            if sprite.visible_size != [rect.width as f32, rect.height as f32] {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!("live floor cell ({tx}, {ty}) size disagrees with its atlas"),
                });
            }
            if !sprite.depth_key.world_y.is_finite() {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!("live floor cell ({tx}, {ty}) depth is not finite"),
                });
            }
        }
        if cells.len() != CLASSIC_LIVE_FLOOR_CELLS {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor does not cover the complete bounded radius-8 grid".to_string(),
            });
        }
        if distinct_tiles.len() != self.report.distinct_tile_indices {
            return Err(ClassicLiveSceneError::InvalidPreparedScene {
                reason: "live floor distinct tile count disagrees with its report".to_string(),
            });
        }
        Ok(())
    }

    /// Whether one logical point is covered by a bounded floor tile bounding
    /// cell.
    pub fn covers_point(&self, point: LogicalPoint) -> bool {
        if !point.x.is_finite() || !point.y.is_finite() {
            return false;
        }
        let half_width = TILE_CELL_WIDTH as f32 / 2.0;
        let half_height = TILE_CELL_HEIGHT as f32 / 2.0;
        self.sprites.iter().any(|sprite| {
            matches!(sprite.role, ClassicSpriteRole::FloorTile { .. })
                && (point.x - sprite.foot_logical.x).abs() <= half_width
                && (point.y - sprite.foot_logical.y).abs() <= half_height
        })
    }

    /// Whether the 800x600 logical viewport around `eye` is covered by the
    /// bounded floor grid.
    pub fn covers_viewport(&self, eye: LogicalPoint) -> bool {
        let camera = ClassicCameraConfig { eye, eye_z: 0.0 };
        let Ok(corners) = camera.logical_viewport_corners() else {
            return false;
        };
        let half_w = LOGICAL_VIEWPORT_WIDTH_F32 / 2.0;
        let half_h = LOGICAL_VIEWPORT_HEIGHT_F32 / 2.0;
        let samples = [
            corners[0],
            corners[1],
            corners[2],
            corners[3],
            LogicalPoint::new(eye.x, eye.y - half_h),
            LogicalPoint::new(eye.x + half_w, eye.y),
            LogicalPoint::new(eye.x, eye.y + half_h),
            LogicalPoint::new(eye.x - half_w, eye.y),
            eye,
        ];
        samples.iter().all(|point| self.covers_point(*point))
    }

    /// Require complete viewport coverage around `eye`; missing coverage is a
    /// typed error and never fabricates additional terrain.
    pub fn require_viewport_coverage(
        &self,
        eye: LogicalPoint,
    ) -> Result<(), ClassicLiveSceneError> {
        if !self.covers_viewport(eye) {
            return Err(ClassicLiveSceneError::MissingFloorCoverage { eye });
        }
        Ok(())
    }
}

/// Prepared bounded live scene assets plus an owned live frame provider.
///
/// Construction validates the bounded floor and precompiled animation metadata
/// for every closed live profile. The provider is shared behind an internal
/// mutex so the same prepared value can be inspected by hosts/tests and moved
/// into [`ClassicLiveScenePlugin`] without cloning media.
pub struct PreparedClassicLiveScene {
    floor: ClassicLiveFloor,
    provider: Arc<Mutex<Box<dyn ClassicLiveFrameProvider>>>,
    metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
    projectiles: Option<BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile>>,
}

impl std::fmt::Debug for PreparedClassicLiveScene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedClassicLiveScene")
            .field("floor_cells", &self.floor.sprites.len())
            .field("metadata_profiles", &self.metadata.len())
            .field(
                "projectile_profiles",
                &self.projectiles.as_ref().map_or(0, BTreeMap::len),
            )
            .finish_non_exhaustive()
    }
}

impl PreparedClassicLiveScene {
    /// Construct from an owned provider, validated bounded floor and
    /// precompiled metadata for all [`CLASSIC_LIVE_PREPARED_PROFILES`].
    ///
    /// This legacy constructor intentionally carries **no** projectile
    /// capability: any accepted frame containing `TimedProjectile` remains the
    /// typed [`ClassicLiveSceneError::UnsupportedTimedProjectile`] failure.
    /// Real native/browser live preparation uses
    /// [`Self::new_with_projectiles`].
    pub fn new(
        provider: Box<dyn ClassicLiveFrameProvider>,
        floor: ClassicLiveFloor,
        metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
    ) -> Result<Self, ClassicLiveSceneError> {
        Self::validate_floor_and_metadata(&floor, &metadata)?;
        Ok(Self {
            floor,
            provider: Arc::new(Mutex::new(provider)),
            metadata,
            projectiles: None,
        })
    }

    /// Construct a complete live scene carrying validated primary-projectile
    /// capability for all three closed opening skills. Every closed profile
    /// must be present and pass full metadata/page/frame validation before
    /// construction succeeds.
    pub fn new_with_projectiles(
        provider: Box<dyn ClassicLiveFrameProvider>,
        floor: ClassicLiveFloor,
        metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
        projectiles: BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile>,
    ) -> Result<Self, ClassicLiveSceneError> {
        Self::validate_floor_and_metadata(&floor, &metadata)?;
        for profile in ClassicProjectileProfile::ALL {
            let entry = projectiles
                .get(&profile)
                .ok_or(ClassicLiveProjectileError::MissingPreparedProfile { profile })
                .map_err(ClassicLiveSceneError::Projectile)?;
            if entry.profile != profile {
                return Err(ClassicLiveSceneError::Projectile(
                    ClassicLiveProjectileError::InvalidPreparedProfile {
                        profile,
                        reason: format!(
                            "prepared metadata profile {:?} disagrees with map key {profile:?}",
                            entry.profile
                        ),
                    },
                ));
            }
            entry
                .validate()
                .map_err(ClassicLiveSceneError::Projectile)?;
        }
        Ok(Self {
            floor,
            provider: Arc::new(Mutex::new(provider)),
            metadata,
            projectiles: Some(projectiles),
        })
    }

    fn validate_floor_and_metadata(
        floor: &ClassicLiveFloor,
        metadata: &BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
    ) -> Result<(), ClassicLiveSceneError> {
        floor.validate()?;
        for profile in CLASSIC_LIVE_PREPARED_PROFILES {
            let entry = metadata
                .get(&profile)
                .ok_or(ClassicLiveSceneError::MissingAnimationMetadata { profile })?;
            entry.validate()?;
            if entry.profile != profile {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!(
                        "precompiled metadata profile {:?} disagrees with map key {profile:?}",
                        entry.profile
                    ),
                });
            }
            let expected_directions = match profile {
                ClassicLiveProfile::SorceressEmpty { .. } => 16,
                ClassicLiveProfile::Fallen1 { .. } => 8,
            };
            if entry.directions() != expected_directions {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: format!(
                        "live profile {profile:?} must declare {expected_directions} directions, found {}",
                        entry.directions()
                    ),
                });
            }
        }
        Ok(())
    }

    /// Bounded prepared floor.
    pub fn floor(&self) -> &ClassicLiveFloor {
        &self.floor
    }

    /// Precompiled metadata for one closed live profile.
    pub fn animation_metadata(
        &self,
        profile: ClassicLiveProfile,
    ) -> Option<&ClassicLiveAnimationMetadata> {
        self.metadata.get(&profile)
    }

    /// All precompiled metadata in deterministic profile order.
    pub fn metadata(&self) -> &BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata> {
        &self.metadata
    }

    /// Whether this prepared scene carries validated primary-projectile
    /// capability for all three closed opening profiles.
    pub fn has_projectile_capability(&self) -> bool {
        self.projectiles.is_some()
    }

    /// Validated prepared primary-projectile metadata, if this scene carries
    /// projectile capability.
    pub fn projectile_metadata(
        &self,
    ) -> Option<&BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile>> {
        self.projectiles.as_ref()
    }

    /// Validated prepared metadata for one closed projectile profile.
    pub fn projectile_profile(
        &self,
        profile: ClassicProjectileProfile,
    ) -> Option<&ClassicLiveProjectilePreparedProfile> {
        self.projectiles.as_ref().and_then(|map| map.get(&profile))
    }

    /// Resolve one live pose frame through the owned provider. This is the
    /// same path the live plugin uses; failures are typed and never fall back.
    pub fn resolve_live_frame(
        &self,
        profile: ClassicLiveProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicLiveSceneError> {
        self.with_provider(|provider| provider.resolve_live_frame(profile, direction, frame))?
            .map_err(|source| ClassicLiveSceneError::Provider { profile, source })
    }

    /// Pure resolved frame lookup for one closed primary-projectile
    /// `(profile, direction, frame)` key. Fails typed when the scene has no
    /// projectile capability, the profile is missing, the provider has no
    /// projectile implementation or the resolved frame disagrees with the
    /// validated prepared metadata. No App, Game or GPU is required.
    pub fn resolve_projectile_frame(
        &self,
        profile: ClassicProjectileProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveProjectileResolvedFrame>, ClassicLiveSceneError> {
        let prepared = self
            .projectile_profile(profile)
            .ok_or(ClassicLiveProjectileError::MissingPreparedProfile { profile })?;
        prepared.validate()?;
        if u32::from(direction) >= prepared.timing.directions {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: format!("direction {direction} is out of range"),
            }
            .into());
        }
        if frame >= prepared.timing.frames_per_direction {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: format!("frame {frame} is out of range"),
            }
            .into());
        }
        let resolved = self
            .with_provider(|provider| {
                provider.resolve_live_projectile_frame(profile, direction, frame)
            })?
            .map_err(ClassicLiveSceneError::Projectile)?;
        let mut verifier = ClassicProjectilePageVerifier::new();
        let geometry = validate_resolved_projectile_frame_with_verifier(
            prepared,
            direction,
            frame,
            &resolved,
            &mut verifier,
        )?;
        let expected_center = geometry.center_offset;
        if resolved.center_offset != expected_center {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: "resolved center offset disagrees with geometry".to_string(),
            }
            .into());
        }
        Ok(resolved)
    }

    /// Run one provider operation while holding the internal lock; a poisoned
    /// lock is a typed unavailable error, never a panic or guessed frame.
    fn with_provider<T>(
        &self,
        operation: impl FnOnce(&mut dyn ClassicLiveFrameProvider) -> T,
    ) -> Result<T, ClassicLiveSceneError> {
        let mut guard =
            self.provider
                .lock()
                .map_err(|_| ClassicLiveSceneError::ProviderUnavailable {
                    reason: "live frame provider lock was poisoned",
                })?;
        Ok(operation(guard.as_mut()))
    }
}

/// Pure presentation-only clip selection/advance kernel for one live actor.
///
/// It preserves the exact fractional playhead for a stable `(metadata
/// identity, sequence)` and resets only when the closed profile/metadata
/// identity or accepted animation sequence actually changes. `select` is not
/// called on ordinary unchanged frames, so frame continuity across render
/// updates and UI clock pauses is preserved. All timing is caller-supplied
/// presentation-only `f64` seconds; no wall clock, RNG or simulation state is
/// read.
#[derive(Debug, Clone, Default)]
pub struct ClassicLiveClipState {
    clock: Option<ClassicLiveClipClock>,
    selected_profile: Option<ClassicLiveProfile>,
    sequence: Option<u32>,
    select_count: u64,
}

impl ClassicLiveClipState {
    /// Fresh unselected clip state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Selected clock, if this state has been updated at least once.
    pub fn clock(&self) -> Option<&ClassicLiveClipClock> {
        self.clock.as_ref()
    }

    /// Currently selected closed live profile.
    pub fn selected_profile(&self) -> Option<ClassicLiveProfile> {
        self.selected_profile
    }

    /// Currently selected accepted animation sequence (if the typed animation
    /// was `Known`).
    pub fn sequence(&self) -> Option<u32> {
        self.sequence
    }

    /// Number of actual profile/metadata/sequence selection transitions. A
    /// stable unchanged frame does not increment this counter.
    pub fn select_count(&self) -> u64 {
        self.select_count
    }

    /// Current fractional playhead in source frames, if selected.
    pub fn playhead_frames(&self) -> Option<f64> {
        self.clock
            .as_ref()
            .map(ClassicLiveClipClock::playhead_frames)
    }

    /// Reset the playhead to frame 0 while keeping selected identity.
    pub fn reset_playhead(&mut self) {
        if let Some(clock) = &mut self.clock {
            clock.reset();
        }
    }

    /// Drop all selection/clock state (for example on a render epoch reset).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Select metadata only when the closed profile/metadata identity or the
    /// accepted animation sequence actually changed, then advance by
    /// `elapsed_seconds` and return the displayed frame index.
    pub fn update(
        &mut self,
        metadata: &ClassicLiveAnimationMetadata,
        sequence: Option<u32>,
        elapsed_seconds: f64,
    ) -> Result<u32, ClassicSceneError> {
        metadata.validate()?;
        let identity_changed = match &self.clock {
            None => true,
            Some(clock) => {
                clock.profile() != metadata.profile
                    || clock.animation_key() != metadata.animation_key
                    || clock.fps().to_bits() != metadata.fps.to_bits()
                    || clock.frames_per_direction() != metadata.frames_per_direction
            }
        };
        let profile_changed = self.selected_profile != Some(metadata.profile);
        let sequence_changed = self.sequence != sequence;
        if identity_changed || profile_changed || sequence_changed {
            match &mut self.clock {
                None => {
                    self.clock = Some(ClassicLiveClipClock::new(metadata)?);
                }
                Some(clock) => {
                    clock.select(metadata)?;
                    if sequence_changed && !identity_changed {
                        clock.reset();
                    }
                }
            }
            self.selected_profile = Some(metadata.profile);
            self.sequence = sequence;
            self.select_count = self.select_count.saturating_add(1);
        }
        let Some(clock) = self.clock.as_mut() else {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: "classic live clip state".to_string(),
                reason: "clip clock was not initialized".to_string(),
            });
        };
        clock.advance_by(elapsed_seconds)
    }
}

/// Typed boundary error for bounded motion sidecar queueing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicLiveMotionQueueError {
    /// The fixed queue capacity is full; the rejected sidecar was not stored,
    /// dropped or reordered.
    QueueFull { capacity: usize },
    /// Requested capacity is outside `1..=MAX_LIVE_MOTION_QUEUE_CAPACITY`.
    InvalidCapacity { requested: usize, max: usize },
    /// This cursor implementation has no producer push boundary.
    UnsupportedCursor,
}

impl std::fmt::Display for ClassicLiveMotionQueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::QueueFull { capacity } => {
                write!(f, "typed live motion queue is full at capacity {capacity}")
            }
            Self::InvalidCapacity { requested, max } => write!(
                f,
                "live motion queue capacity {requested} is outside 1..={max}"
            ),
            Self::UnsupportedCursor => {
                f.write_str("this live motion cursor has no bounded producer queue")
            }
        }
    }
}

impl std::error::Error for ClassicLiveMotionQueueError {}

/// Cursor of typed motion sidecars paired one-to-one with the validated frame
/// stream. Every pulled frame requires a paired sidecar; missing/stale facts
/// fail typed.
pub trait ClassicLiveMotionCursor: Send + Sync {
    /// Returns the next paired typed motion sidecar, or `None` when none is
    /// available.
    fn next_motion(&mut self) -> Option<ClassicHeroMotion>;

    /// Optional bounded producer boundary: enqueue one sidecar or return a
    /// typed backpressure/overflow error. Cursors without a producer queue
    /// return [`ClassicLiveMotionQueueError::UnsupportedCursor`]; they never
    /// silently drop a sidecar.
    fn try_push_motion(
        &mut self,
        _motion: ClassicHeroMotion,
    ) -> Result<(), ClassicLiveMotionQueueError> {
        Err(ClassicLiveMotionQueueError::UnsupportedCursor)
    }
}

/// Bounded in-memory queue of typed motion sidecars implementing
/// [`ClassicLiveMotionCursor`] for tests/hosts.
///
/// Capacity is absolute and fixed at construction (default
/// [`DEFAULT_LIVE_MOTION_QUEUE_CAPACITY`] = [`MAX_LIVE_MOTION_QUEUE_CAPACITY`],
/// one bounded presentation drain window [`MAX_FRAMES_PER_UPDATE`]). Appending
/// beyond capacity returns a typed [`ClassicLiveMotionQueueError::QueueFull`]
/// and leaves the queue byte-for-byte unchanged (no silent drop, overwrite or
/// reordering). The consumer boundary never substitutes an empty/missing
/// sidecar with a neutral body or stale frame: a missing paired sidecar is a
/// sticky typed [`ClassicLiveSceneError::MissingMotionSidecar`].
#[derive(Debug)]
pub struct ClassicLiveMotionQueue {
    motions: VecDeque<ClassicHeroMotion>,
    capacity: usize,
}

impl Default for ClassicLiveMotionQueue {
    fn default() -> Self {
        Self {
            motions: VecDeque::with_capacity(DEFAULT_LIVE_MOTION_QUEUE_CAPACITY),
            capacity: DEFAULT_LIVE_MOTION_QUEUE_CAPACITY,
        }
    }
}

impl ClassicLiveMotionQueue {
    /// Bounded motion queue with the default fixed capacity
    /// ([`DEFAULT_LIVE_MOTION_QUEUE_CAPACITY`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// Bounded motion queue with an explicit fixed capacity in
    /// `1..=MAX_LIVE_MOTION_QUEUE_CAPACITY`. Out-of-range requests fail typed
    /// instead of growing an unbounded queue.
    pub fn with_capacity(requested: usize) -> Result<Self, ClassicLiveMotionQueueError> {
        Self::with_fixed_capacity(requested)
    }

    fn with_fixed_capacity(capacity: usize) -> Result<Self, ClassicLiveMotionQueueError> {
        if capacity == 0 || capacity > MAX_LIVE_MOTION_QUEUE_CAPACITY {
            return Err(ClassicLiveMotionQueueError::InvalidCapacity {
                requested: capacity,
                max: MAX_LIVE_MOTION_QUEUE_CAPACITY,
            });
        }
        Ok(Self {
            motions: VecDeque::with_capacity(capacity),
            capacity,
        })
    }

    /// Fixed queue capacity.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Append one sidecar at the back of the queue.
    ///
    /// Returns `Err(QueueFull { capacity })` without modifying the queue when
    /// it is already at its fixed capacity; no existing sidecar is dropped or
    /// reordered and the rejected sidecar is never retained.
    pub fn push_back(
        &mut self,
        motion: ClassicHeroMotion,
    ) -> Result<(), ClassicLiveMotionQueueError> {
        if self.motions.len() >= self.capacity {
            return Err(ClassicLiveMotionQueueError::QueueFull {
                capacity: self.capacity,
            });
        }
        self.motions.push_back(motion);
        Ok(())
    }

    /// Number of queued sidecars.
    pub fn len(&self) -> usize {
        self.motions.len()
    }

    /// Whether the queue is empty.
    pub fn is_empty(&self) -> bool {
        self.motions.is_empty()
    }

    /// Whether the queue is at its fixed capacity.
    pub fn is_full(&self) -> bool {
        self.motions.len() >= self.capacity
    }

    /// Remaining capacity.
    pub fn remaining_capacity(&self) -> usize {
        self.capacity.saturating_sub(self.motions.len())
    }

    /// Inspect the next sidecar without removing it.
    pub fn front(&self) -> Option<&ClassicHeroMotion> {
        self.motions.front()
    }

    /// Discard all queued sidecars.
    pub fn clear(&mut self) {
        self.motions.clear();
    }
}

impl ClassicLiveMotionCursor for ClassicLiveMotionQueue {
    fn next_motion(&mut self) -> Option<ClassicHeroMotion> {
        self.motions.pop_front()
    }

    fn try_push_motion(
        &mut self,
        motion: ClassicHeroMotion,
    ) -> Result<(), ClassicLiveMotionQueueError> {
        self.push_back(motion)
    }
}

/// Bevy resource holding the typed motion sidecar cursor paired with
/// [`PresentationFrameSource`].
#[derive(Resource)]
pub struct ClassicLiveMotionSource {
    cursor: Box<dyn ClassicLiveMotionCursor>,
}

impl ClassicLiveMotionSource {
    /// Wrap a concrete motion cursor.
    pub fn new(cursor: impl ClassicLiveMotionCursor + 'static) -> Self {
        Self {
            cursor: Box::new(cursor),
        }
    }

    /// Wrap a boxed motion cursor.
    pub fn from_boxed(cursor: Box<dyn ClassicLiveMotionCursor>) -> Self {
        Self { cursor }
    }

    /// Pull the next paired sidecar.
    pub fn next_motion(&mut self) -> Option<ClassicHeroMotion> {
        self.cursor.next_motion()
    }

    /// Bounded producer boundary: enqueue one sidecar into a queue-backed
    /// cursor, returning a typed overflow error at capacity (never a silent
    /// drop).
    pub fn try_push_motion(
        &mut self,
        motion: ClassicHeroMotion,
    ) -> Result<(), ClassicLiveMotionQueueError> {
        self.cursor.try_push_motion(motion)
    }
}

/// Stable presentation key of one live resolved visual frame. It includes the
/// complete closed profile (class + mode), direction and frame, so `NU`/`RN`
/// and `NU`/`A1`/`A2` frames never alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicLiveVisualKey {
    /// Closed live profile including mode.
    pub profile: ClassicLiveProfile,
    /// Classic sprite direction index.
    pub direction: u8,
    /// Source frame index within the profile.
    pub frame: u32,
}

impl ClassicLiveVisualKey {
    /// Construct a live visual cache key.
    pub const fn new(profile: ClassicLiveProfile, direction: u8, frame: u32) -> Self {
        Self {
            profile,
            direction,
            frame,
        }
    }
}

/// Presentation component for one live classical actor sprite.
///
/// This is a renderer-local presentation component only; `presentation_id` is
/// the accepted stable presentation identity, never a Bevy entity ID or
/// simulation identity. `animation` preserves the exact typed availability
/// received from the presentation bridge (never coerced to `Known` for clip
/// playback).
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ClassicLiveActorInfo {
    /// Stable accepted presentation identity for this actor.
    pub presentation_id: PresentationEntityId,
    /// Bounded actor role (hero or `fallen1`).
    pub role: ClassicLiveActorRole,
    /// Closed live profile including mode actually displayed.
    pub profile: ClassicLiveProfile,
    /// Deterministic live visual cache key `(profile, direction, frame)`.
    pub visual_key: ClassicLiveVisualKey,
    /// Actual classic sprite direction derived from the accepted facing vector.
    pub direction: u8,
    /// Displayed source frame index within the profile.
    pub frame: u32,
    /// Accepted logical right/down actor foot point.
    pub foot_logical: LogicalPoint,
    /// Resolved frame visible-center offset relative to the foot.
    pub center_offset: LogicalPoint,
    /// Logical visible center (`foot + center_offset`).
    pub logical_center: LogicalPoint,
    /// Deterministic depth from accepted world Y (not a Bevy entity ID).
    pub depth_z: f32,
    /// Displayed source frame pixel dimensions.
    pub source_size: [u32; 2],
    /// Exact typed animation availability preserved from the presentation
    /// bridge (for example `Unavailable(HeroAnimationNotModelled)` or
    /// `Unavailable(ActorModeDoesNotDistinguishIdleWalkOrStand)`).
    pub animation: ClientAnimationView,
}

/// Active bounded live presentation summary exposed for future app UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicLiveActiveInfo {
    /// Accepted snapshot currently displayed.
    pub snapshot: SnapshotId,
    /// Bridge renderer epoch the display belongs to.
    pub render_epoch: u64,
    /// `fallen1_profile` is a summary of the lowest stable rendered Fallen ID,
    /// not the whole actor cohort. `actor_count` always counts all actors.
    pub actor_count: usize,
    /// Hero closed live profile.
    pub hero_profile: ClassicLiveProfile,
    /// Hero sprite direction.
    pub hero_direction: u8,
    /// Hero displayed frame.
    pub hero_frame: u32,
    /// Summary of the lowest stable rendered Fallen ID, if any. It is not a
    /// filter, selection target or claim that only one Fallen is rendered.
    pub fallen1_profile: Option<ClassicLiveProfile>,
    /// Fallen1 sprite direction, if rendered.
    pub fallen1_direction: Option<u8>,
    /// Fallen1 displayed frame, if rendered.
    pub fallen1_frame: Option<u32>,
    /// Number of live primary-projectile presentations rendered for the
    /// accepted snapshot (0 when none are live).
    pub projectile_count: usize,
}

/// Explicit typed runtime status/error state for the live scene.
#[derive(Debug)]
pub enum ClassicLiveRuntimeState {
    /// Waiting for the first validated self-contained keyframe + sidecar.
    AwaitingKeyframe,
    /// Bounded live scene actively rendering the accepted snapshot.
    Active(ClassicLiveActiveInfo),
    /// Sticky typed fatal error until a valid next self-contained keyframe
    /// (with a matching sidecar) renders successfully or on a new epoch.
    Error(ClassicLiveSceneError),
}

/// Typed runtime status resource for the live scene. A future app UI can read
/// this resource to surface visible fatal messages instead of silently
/// swallowing errors.
#[derive(Resource, Debug)]
pub struct ClassicLiveRuntimeStatus {
    state: ClassicLiveRuntimeState,
}

impl Default for ClassicLiveRuntimeStatus {
    fn default() -> Self {
        Self {
            state: ClassicLiveRuntimeState::AwaitingKeyframe,
        }
    }
}

impl ClassicLiveRuntimeStatus {
    /// Current typed runtime state.
    pub fn state(&self) -> &ClassicLiveRuntimeState {
        &self.state
    }

    /// Active snapshot summary, if currently active.
    pub fn active(&self) -> Option<&ClassicLiveActiveInfo> {
        match &self.state {
            ClassicLiveRuntimeState::Active(info) => Some(info),
            _ => None,
        }
    }

    /// Sticky typed fatal error, if any.
    pub fn error(&self) -> Option<&ClassicLiveSceneError> {
        match &self.state {
            ClassicLiveRuntimeState::Error(error) => Some(error),
            _ => None,
        }
    }

    /// Whether the scene is actively rendering.
    pub fn is_active(&self) -> bool {
        matches!(self.state, ClassicLiveRuntimeState::Active(_))
    }

    /// Whether a sticky fatal error is latched.
    pub fn is_error(&self) -> bool {
        matches!(self.state, ClassicLiveRuntimeState::Error(_))
    }

    /// Whether the scene is still awaiting its first validated keyframe.
    pub fn is_awaiting_keyframe(&self) -> bool {
        matches!(self.state, ClassicLiveRuntimeState::AwaitingKeyframe)
    }

    /// Latch a sticky error; returns `true` only when this call newly entered
    /// the error state (so recovery keyframe hints are not re-requested on
    /// every subsequent update).
    fn latch_error(&mut self, error: ClassicLiveSceneError) -> bool {
        if !matches!(self.state, ClassicLiveRuntimeState::Error(_)) {
            self.state = ClassicLiveRuntimeState::Error(error);
            true
        } else {
            false
        }
    }

    fn set_active(&mut self, info: ClassicLiveActiveInfo) {
        self.state = ClassicLiveRuntimeState::Active(info);
    }

    fn set_awaiting(&mut self) {
        self.state = ClassicLiveRuntimeState::AwaitingKeyframe;
    }
}

/// Ordered live scene system sets (`ApplyFrames` then `SyncRenderState`).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassicLiveSceneSystems {
    /// Pull validated frames/sidecars once and apply them to the bridge.
    ApplyFrames,
    /// Reconcile live sprites/camera/clip clocks from accepted bridge state.
    SyncRenderState,
}

#[derive(Resource)]
struct ClassicLivePreparedResource(Arc<PreparedClassicLiveScene>);

#[derive(Resource, Clone, Copy)]
struct ClassicLiveProfileResource(ClassicLiveSceneProfile);

#[derive(Debug)]
struct VisualAssetHandles {
    image: Handle<Image>,
    atlas: Option<Handle<TextureAtlasLayout>>,
    owns_image: bool,
    page_path: Option<AssetRelPath>,
    size: [u32; 2],
}

impl Clone for VisualAssetHandles {
    fn clone(&self) -> Self {
        Self {
            image: self.image.clone(),
            atlas: self.atlas.clone(),
            owns_image: self.owns_image,
            page_path: self.page_path.clone(),
            size: self.size,
        }
    }
}

#[derive(Clone)]
struct CachedLivePage {
    image: Handle<Image>,
}

struct LiveActorRender {
    entity: Entity,
}

#[derive(Debug, Clone)]
struct MatchedSidecar {
    snapshot: SnapshotId,
    tick: Tick,
    motion: ClassicHeroMotion,
}

#[derive(Debug, Clone)]
struct RecoveryCandidate {
    snapshot: SnapshotId,
    tick: Tick,
    render_epoch: u64,
    motion: ClassicHeroMotion,
}

#[derive(Resource, Clone, Copy)]
struct ClassicLiveProjectileAppearanceResource(Option<ClassicLiveProjectileAppearance>);

#[derive(Resource)]
struct ClassicLiveRenderState {
    epoch_seen: Option<u64>,
    camera: Option<Entity>,
    actors: BTreeMap<PresentationEntityId, LiveActorRender>,
    clips: BTreeMap<PresentationEntityId, ClassicLiveClipState>,
    visual_cache: super::visual::BoundedLruCache<ClassicLiveVisualKey, VisualAssetHandles>,
    visual_assets: BTreeMap<ClassicLiveVisualKey, VisualAssetHandles>,
    page_cache: super::visual::BoundedLruCache<AssetRelPath, CachedLivePage>,
    page_handles: BTreeMap<AssetRelPath, Handle<Image>>,
    page_refs: BTreeMap<AssetRelPath, usize>,
    active_sidecar: Option<MatchedSidecar>,
    recovery_candidate: Option<RecoveryCandidate>,
    request_source_keyframe: bool,
    projectiles: ClassicLiveProjectileSceneState,
}

impl Default for ClassicLiveRenderState {
    fn default() -> Self {
        Self {
            epoch_seen: None,
            camera: None,
            actors: BTreeMap::new(),
            clips: BTreeMap::new(),
            visual_cache: super::visual::BoundedLruCache::new(MAX_LIVE_CACHED_FRAMES),
            visual_assets: BTreeMap::new(),
            page_cache: super::visual::BoundedLruCache::new(MAX_LIVE_CACHED_PAGES),
            page_handles: BTreeMap::new(),
            page_refs: BTreeMap::new(),
            active_sidecar: None,
            recovery_candidate: None,
            request_source_keyframe: false,
            projectiles: ClassicLiveProjectileSceneState::default(),
        }
    }
}

/// Bounded real Classic live-scene Bevy plugin.
///
/// Add it to a headless or windowed app together with an optional
/// [`PresentationFrameSource`] and paired [`ClassicLiveMotionSource`] resource.
/// It initializes [`PresentationBridge`], owns the single bounded drain of the
/// validated frame cursor, and renders only real classic sprites plus the
/// bounded floor. It never adds the procedural colored-square presentation
/// plugin/scene and never exposes simulation authority.
#[derive(Clone)]
pub struct ClassicLiveScenePlugin {
    prepared: Arc<PreparedClassicLiveScene>,
    profile: ClassicLiveSceneProfile,
    projectile_appearance: Option<ClassicLiveProjectileAppearance>,
}

impl ClassicLiveScenePlugin {
    /// Construct the plugin from validated prepared assets and the caller's
    /// numeric semantic appearance mapping. Invalid profile/floor/metadata
    /// input is a typed error, never a partial scene.
    ///
    /// This default legacy constructor carries no projectile appearance
    /// mapping: any `TimedProjectile` remains the typed
    /// [`ClassicLiveSceneError::UnsupportedTimedProjectile`] failure (or a
    /// typed missing-appearance failure once projectile capability exists).
    pub fn new(
        prepared: PreparedClassicLiveScene,
        profile: ClassicLiveSceneProfile,
    ) -> Result<Self, ClassicLiveSceneError> {
        profile.validate()?;
        Ok(Self {
            prepared: Arc::new(prepared),
            profile,
            projectile_appearance: None,
        })
    }

    /// Construct the complete live plugin with caller-supplied host visual
    /// mappings for the three closed opening projectile skills. The
    /// appearance mapping is validated distinct from each other and from the
    /// bounded actor appearances; no host numeric ID is hardcoded here.
    pub fn new_with_projectiles(
        prepared: PreparedClassicLiveScene,
        profile: ClassicLiveSceneProfile,
        projectile_appearance: ClassicLiveProjectileAppearance,
    ) -> Result<Self, ClassicLiveSceneError> {
        profile.validate()?;
        projectile_appearance
            .validate_against(&profile)
            .map_err(ClassicLiveSceneError::Projectile)?;
        Ok(Self {
            prepared: Arc::new(prepared),
            profile,
            projectile_appearance: Some(projectile_appearance),
        })
    }

    /// Numeric semantic appearance mapping used by this plugin.
    pub fn profile(&self) -> ClassicLiveSceneProfile {
        self.profile
    }

    /// Host projectile appearance mapping, if supplied.
    pub fn projectile_appearance(&self) -> Option<ClassicLiveProjectileAppearance> {
        self.projectile_appearance
    }
}

impl Plugin for ClassicLiveScenePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(crate::CLEAR_COLOR))
            .insert_resource(ClassicLivePreparedResource(self.prepared.clone()))
            .insert_resource(ClassicLiveProfileResource(self.profile))
            .insert_resource(ClassicLiveProjectileAppearanceResource(
                self.projectile_appearance,
            ))
            .init_resource::<PresentationBridge>()
            .init_resource::<ClassicLiveRuntimeStatus>()
            .init_resource::<ClassicLiveRenderState>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<TextureAtlasLayout>>()
            .init_resource::<Assets<Mesh>>()
            .configure_sets(
                Update,
                (
                    ClassicLiveSceneSystems::ApplyFrames,
                    ClassicLiveSceneSystems::SyncRenderState,
                )
                    .chain(),
            )
            .add_systems(Startup, spawn_classic_live_floor_and_camera)
            .add_systems(
                Update,
                drain_classic_live_frames_and_motion.in_set(ClassicLiveSceneSystems::ApplyFrames),
            )
            .add_systems(
                Update,
                sync_classic_live_scene_render.in_set(ClassicLiveSceneSystems::SyncRenderState),
            );
        // Real windowed composition (AssetPlugin + RenderPlugin already ran)
        // registers the material pipeline through the foundation helper. A
        // headless app without AssetServer/RenderApp never calls it and only
        // initializes inspection assets; it makes no GPU composition claim.
        let has_asset_server = app.world().get_resource::<AssetServer>().is_some();
        let has_render_app = app.get_sub_app(RenderApp).is_some();
        let material_state = if has_asset_server || has_render_app {
            // A real composition context (or a partial one missing required
            // windowed resources) goes through the foundation registration
            // helper; a partial context fails typed there instead of silently
            // pretending to be headless.
            match register_classic_projectile_material(app) {
                Ok(()) => ClassicLiveProjectileMaterialState::Registered,
                Err(ClassicProjectileMaterialInitError::AlreadyRegistered) => {
                    ClassicLiveProjectileMaterialState::AlreadyRegistered
                }
                Err(error) => ClassicLiveProjectileMaterialState::RegistrationFailed(error),
            }
        } else {
            ClassicLiveProjectileMaterialState::HeadlessInspection
        };
        app.init_resource::<Assets<ClassicProjectileMaterial>>();
        app.world_mut()
            .resource_mut::<ClassicLiveRenderState>()
            .projectiles
            .material_state = material_state;
    }
}

fn spawn_classic_live_floor_and_camera(
    mut commands: Commands,
    prepared: Res<ClassicLivePreparedResource>,
    mut images: ResMut<Assets<Image>>,
    mut atlases: ResMut<Assets<TextureAtlasLayout>>,
    mut state: ResMut<ClassicLiveRenderState>,
    mut status: ResMut<ClassicLiveRuntimeStatus>,
) {
    if state.camera.is_some() {
        return;
    }
    let floor = prepared.0.floor();
    let floor_image = match image_from_rgba8(
        floor.image.width,
        floor.image.height,
        floor.image.rgba8.clone(),
    ) {
        Ok(image) => images.add(image),
        Err(error) => {
            status.latch_error(error.into());
            return;
        }
    };
    let floor_atlas = atlases.add(atlas_layout_from_prepared(&floor.atlas));
    for sprite in &floor.sprites {
        let translation =
            match sprite_bevy_translation(sprite.foot_logical, sprite.center_offset, sprite.z) {
                Ok(translation) => translation,
                Err(error) => {
                    status.latch_error(error.into());
                    return;
                }
            };
        let mut component = match sprite.atlas_region {
            Some(region) => Sprite::from_atlas_image(
                floor_image.clone(),
                TextureAtlas {
                    layout: floor_atlas.clone(),
                    index: region,
                },
            ),
            None => Sprite::from_image(floor_image.clone()),
        };
        component.color = Color::WHITE;
        commands.spawn((
            component,
            Transform::from_xyz(translation[0], translation[1], translation[2]),
            super::scene::ClassicSpriteInfo {
                role: sprite.role,
                image_key: sprite.image_key.clone(),
                atlas_region: sprite.atlas_region,
                foot_logical: sprite.foot_logical,
                center_offset: sprite.center_offset,
                logical_center: sprite.logical_center,
                depth_key: sprite.depth_key,
            },
        ));
    }
    let projection = OrthographicProjection {
        scaling_mode: ScalingMode::Fixed {
            width: LOGICAL_VIEWPORT_WIDTH_F32,
            height: LOGICAL_VIEWPORT_HEIGHT_F32,
        },
        scale: 1.0,
        near: -1000.0,
        far: 1000.0,
        viewport_origin: Vec2::new(0.5, 0.5),
        ..OrthographicProjection::default_2d()
    };
    // Explicit encoded-space compositing required by the raw-source additive
    // projectile material policy. The same policy is revalidated before any
    // projectile preflight (see `require_source_compositing_space`).
    let camera_space =
        match require_source_compositing_space(Some(CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE))
        {
            Ok(space) => space,
            Err(error) => {
                status.latch_error(error.into());
                return;
            }
        };
    let camera = commands
        .spawn((
            Camera2d,
            Projection::Orthographic(projection),
            Transform::default(),
            camera_space,
        ))
        .id();
    state.camera = Some(camera);
}

fn drain_classic_live_frames_and_motion(
    mut source: Option<ResMut<PresentationFrameSource>>,
    mut motion_source: Option<ResMut<ClassicLiveMotionSource>>,
    mut bridge: ResMut<PresentationBridge>,
    mut state: ResMut<ClassicLiveRenderState>,
    mut status: ResMut<ClassicLiveRuntimeStatus>,
) {
    let Some(source) = source.as_deref_mut() else {
        return;
    };
    if core::mem::take(&mut state.request_source_keyframe) {
        source.request_keyframe();
    }
    let mut processed = 0usize;
    while processed < MAX_FRAMES_PER_UPDATE {
        let Some(frame) = source.next_validated_frame() else {
            break;
        };
        processed += 1;
        let snapshot = frame.header.snapshot;
        let tick = frame.header.tick;
        let is_keyframe = matches!(frame.payload, PresentationPayloadView::Keyframe(_));
        let motion = motion_source
            .as_deref_mut()
            .and_then(ClassicLiveMotionSource::next_motion);
        if status.is_error() {
            // Recovery mode: only a self-contained keyframe delivered after the
            // latched error can be a recovery candidate. Deltas and their
            // paired sidecars are consumed in lockstep but never apply, never
            // clear the error and never substitute for a keyframe.
            if !is_keyframe {
                continue;
            }
            state.recovery_candidate = None;
            let motion = match motion {
                Some(motion) => motion,
                None => {
                    let newly = status
                        .latch_error(ClassicLiveSceneError::MissingMotionSidecar { snapshot });
                    if newly {
                        state.request_source_keyframe = true;
                    }
                    break;
                }
            };
            if let Err(error) = motion.validate_for_frame(snapshot, tick) {
                let newly = status.latch_error(error);
                if newly {
                    state.request_source_keyframe = true;
                }
                break;
            }
            match bridge.apply_frame(frame) {
                Err(rejection) => {
                    let newly =
                        status.latch_error(ClassicLiveSceneError::BridgeRejected { rejection });
                    if newly {
                        state.request_source_keyframe = true;
                    }
                    break;
                }
                Ok(_) => {
                    // Never clear the renderer error here: the sync stage must
                    // validate and fully render this matching complete keyframe
                    // with the same sidecar/epoch before recovery.
                    state.recovery_candidate = Some(RecoveryCandidate {
                        snapshot,
                        tick,
                        render_epoch: bridge.render_epoch(),
                        motion,
                    });
                    break;
                }
            }
        }
        // Normal active/awaiting path. The first bridge or sidecar error stops
        // the batch: later frames/sidecars are left in the bounded queues in
        // their original paired alignment.
        match bridge.apply_frame(frame) {
            Err(rejection) => {
                status.latch_error(ClassicLiveSceneError::BridgeRejected { rejection });
                state.recovery_candidate = None;
                state.active_sidecar = None;
                state.request_source_keyframe = true;
                break;
            }
            Ok(_) => {
                let motion = match motion {
                    Some(motion) => motion,
                    None => {
                        let newly = status
                            .latch_error(ClassicLiveSceneError::MissingMotionSidecar { snapshot });
                        state.recovery_candidate = None;
                        state.active_sidecar = None;
                        state.request_source_keyframe = newly;
                        break;
                    }
                };
                if let Err(error) = motion.validate_for_frame(snapshot, tick) {
                    let newly = status.latch_error(error);
                    state.recovery_candidate = None;
                    state.active_sidecar = None;
                    state.request_source_keyframe = newly;
                    break;
                }
                state.active_sidecar = Some(MatchedSidecar {
                    snapshot,
                    tick,
                    motion,
                });
                state.recovery_candidate = None;
                // Consume at most one normal frame/sidecar pair per Update so
                // a renderer validation failure in the sync stage can stop
                // before any later queued frame or sidecar is consumed. The
                // remaining pairs stay aligned at the queue front; recovery
                // mode above is the only path that scans further frames
                // (skipping deltas without applying them) to reach a matching
                // self-contained keyframe.
                break;
            }
        }
    }
    let bridge_request = bridge.take_keyframe_request();
    let explicit_request = core::mem::take(&mut state.request_source_keyframe);
    if bridge_request || explicit_request {
        source.request_keyframe();
    }
}

fn clear_live_actor_sprites(state: &mut ClassicLiveRenderState, commands: &mut Commands) {
    let actors = core::mem::take(&mut state.actors);
    for (_, render) in actors {
        commands.entity(render.entity).despawn();
    }
    state.projectiles.clear_sprites(commands);
    state.clips.clear();
}

fn clear_live_visual_caches(
    state: &mut ClassicLiveRenderState,
    images: &mut Assets<Image>,
    atlases: &mut Assets<TextureAtlasLayout>,
    materials: &mut Assets<ClassicProjectileMaterial>,
    meshes: &mut Assets<Mesh>,
) {
    let visual_assets = core::mem::take(&mut state.visual_assets);
    for (_, asset) in visual_assets {
        if let Some(atlas) = asset.atlas {
            atlases.remove(atlas.id());
        }
        if asset.owns_image {
            images.remove(asset.image.id());
        }
    }
    let page_handles = core::mem::take(&mut state.page_handles);
    for (_, handle) in page_handles {
        images.remove(handle.id());
    }
    state.projectiles.clear_assets(images, materials, meshes);
    state.visual_cache = super::visual::BoundedLruCache::new(MAX_LIVE_CACHED_FRAMES);
    state.page_cache = super::visual::BoundedLruCache::new(MAX_LIVE_CACHED_PAGES);
    state.page_refs.clear();
}

fn remove_evicted_visual(
    key: ClassicLiveVisualKey,
    asset: VisualAssetHandles,
    state: &mut ClassicLiveRenderState,
    images: &mut Assets<Image>,
    atlases: &mut Assets<TextureAtlasLayout>,
) {
    state.visual_assets.remove(&key);
    if let Some(atlas) = asset.atlas {
        atlases.remove(atlas.id());
    }
    if asset.owns_image {
        images.remove(asset.image.id());
    }
    if let Some(path) = asset.page_path
        && let Some(refs) = state.page_refs.get_mut(&path)
    {
        *refs = refs.saturating_sub(1);
        if *refs == 0 {
            state.page_refs.remove(&path);
            if !state.page_cache.contains_key(&path)
                && let Some(handle) = state.page_handles.remove(&path)
            {
                images.remove(handle.id());
            }
        }
    }
}

fn insert_page_cache_entry(
    path: AssetRelPath,
    entry: CachedLivePage,
    state: &mut ClassicLiveRenderState,
    images: &mut Assets<Image>,
) {
    if let Some((evicted_path, evicted)) = state.page_cache.insert(path, entry)
        && state.page_refs.get(&evicted_path).copied().unwrap_or(0) == 0
    {
        state.page_handles.remove(&evicted_path);
        images.remove(evicted.image.id());
    }
}

fn ensure_page_image_asset(
    page: &super::visual::ClassicPageImage,
    state: &mut ClassicLiveRenderState,
    images: &mut Assets<Image>,
) -> Result<Handle<Image>, ClassicLiveSceneError> {
    if let Some(entry) = state.page_cache.get(&page.path) {
        return Ok(entry.image.clone());
    }
    if let Some(handle) = state.page_handles.get(&page.path).cloned() {
        insert_page_cache_entry(
            page.path.clone(),
            CachedLivePage {
                image: handle.clone(),
            },
            state,
            images,
        );
        return Ok(handle);
    }
    let image = image_from_rgba8(page.width, page.height, page.rgba8.clone())?;
    let handle = images.add(image);
    state.page_handles.insert(page.path.clone(), handle.clone());
    insert_page_cache_entry(
        page.path.clone(),
        CachedLivePage {
            image: handle.clone(),
        },
        state,
        images,
    );
    Ok(handle)
}

fn ensure_live_visual_asset(
    resolved: &ClassicLiveResolvedFrame,
    state: &mut ClassicLiveRenderState,
    images: &mut Assets<Image>,
    atlases: &mut Assets<TextureAtlasLayout>,
) -> Result<VisualAssetHandles, ClassicLiveSceneError> {
    let key =
        ClassicLiveVisualKey::new(resolved.profile, resolved.key.direction, resolved.key.frame);
    if state.visual_cache.contains_key(&key) {
        let (cached, page_path) = {
            let cached = state.visual_cache.get(&key).cloned().ok_or(
                ClassicLiveSceneError::InvalidPreparedScene {
                    reason: "live visual cache entry disappeared".to_string(),
                },
            )?;
            let page_path = cached.page_path.clone();
            (cached, page_path)
        };
        if let Some(path) = page_path {
            if state.page_cache.contains_key(&path) {
                let _ = state.page_cache.get(&path);
            } else if let Some(handle) = state.page_handles.get(&path).cloned() {
                insert_page_cache_entry(path, CachedLivePage { image: handle }, state, images);
            }
        }
        return Ok(cached);
    }
    let (asset, page_path) = match &resolved.surface {
        ClassicResolvedSurface::TightImage {
            width,
            height,
            rgba8,
        } => {
            let image = image_from_rgba8(*width, *height, rgba8.clone())?;
            let handle = images.add(image);
            (
                VisualAssetHandles {
                    image: handle,
                    atlas: None,
                    owns_image: true,
                    page_path: None,
                    size: [*width, *height],
                },
                None,
            )
        }
        ClassicResolvedSurface::PageRegion { page, source } => {
            if source.width == 0
                || source.height == 0
                || u64::from(source.x)
                    .checked_add(u64::from(source.width))
                    .is_none_or(|right| right > u64::from(page.width))
                || u64::from(source.y)
                    .checked_add(u64::from(source.height))
                    .is_none_or(|bottom| bottom > u64::from(page.height))
            {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: "live packed frame source rect is outside its decoded page".to_string(),
                });
            }
            let handle = ensure_page_image_asset(page, state, images)?;
            let layout = TextureAtlasLayout {
                size: UVec2::new(page.width, page.height),
                textures: vec![bevy::math::URect {
                    min: UVec2::new(source.x, source.y),
                    max: UVec2::new(source.x + source.width, source.y + source.height),
                }],
            };
            let atlas = atlases.add(layout);
            (
                VisualAssetHandles {
                    image: handle,
                    atlas: Some(atlas),
                    owns_image: false,
                    page_path: Some(page.path.clone()),
                    size: [source.width, source.height],
                },
                Some(page.path.clone()),
            )
        }
    };
    if let Some((evicted_key, evicted)) = state.visual_cache.insert(key, asset.clone()) {
        remove_evicted_visual(evicted_key, evicted, state, images, atlases);
    }
    state.visual_assets.insert(key, asset.clone());
    if let Some(path) = page_path {
        let refs = state.page_refs.entry(path).or_insert(0);
        *refs = refs.saturating_add(1);
    }
    Ok(asset)
}

/// Bounded fixture policy for accepted typed animation availability.
///
/// The exact accepted [`ClientAnimationView`] is preserved unchanged on the
/// rendered actor component; this only decides whether the bounded fixture can
/// honestly present a pose for that value given the sidecar-selected profile.
///
/// * Hero `Unavailable(HeroAnimationNotModelled)` is the authoritative Normal
///   contract; the explicit bounded staged-art policy selects the source pose
///   from the sidecar mode (`Neutral` = `STF-NU`, `Run` = `STF-RN`).
/// * Hero `Known(Idle)` is accepted only with the matching `Neutral` profile and
///   `Known(Move)` only with the matching `Run` profile. Any other known
///   semantic (Attack/Cast/Hit/Death/Dead/Spawn/Interact) is rejected typed as
///   unsupported instead of rendering an unrelated NU/RN pose. A non-default
///   animation variant or any `duration_ticks` is also rejected: the accepted
///   source clips are 8 frames at 12.5/25 fps (19.2/9.6 canonical 30 Hz ticks
///   per cycle), so no integer tick duration can be verified against the
///   source metadata without rounding, and only the default animation variant
///   is evidenced by this bounded fixture.
/// * Fallen1 is not handled here: `Unavailable` selects the bounded `NU` loop
///   and validated `TimedAttack` selects real `A1`/`A2` frames directly (see
///   `collect_desired_actors`). Any other accepted animation is rejected typed.
/// * Frame protocol v4+ `TimedAttack` is explicitly rejected for the hero here
///   (typed `AnimationAvailability`), never mapped to NU/idle or rendered as an
///   invented attack.
/// * Frame protocol v5 `TimedProjectile` is explicitly unsupported for every
///   bounded fixture entity (`UnsupportedTimedProjectile`), checked atomically
///   before any render-state mutation; it is never a neutral pose, fake shader
///   or ColorMaterial substitute.
fn bounded_fixture_animation_compatible(
    role: ClassicLiveActorRole,
    animation: ClientAnimationView,
    hero_mode: ClassicHeroMode,
    fallen1_mode: ClassicFallen1Mode,
) -> bool {
    match role {
        ClassicLiveActorRole::Hero => match animation {
            ClientAnimationView::Unavailable(
                AnimationUnavailableView::HeroAnimationNotModelled,
            ) => true,
            ClientAnimationView::Unavailable(
                AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand,
            ) => false,
            ClientAnimationView::Known(state) => hero_known_state_compatible(state, hero_mode),
            ClientAnimationView::TimedAttack(_) | ClientAnimationView::TimedProjectile(_) => false,
        },
        ClassicLiveActorRole::Fallen1 => {
            matches!(
                animation,
                ClientAnimationView::Unavailable(
                    AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand
                )
            ) && matches!(fallen1_mode, ClassicFallen1Mode::Nu)
        }
    }
}

fn hero_known_state_compatible(state: AnimStateView, hero_mode: ClassicHeroMode) -> bool {
    if state.variant != 0 || state.duration_ticks.is_some() {
        return false;
    }
    match state.semantic {
        AnimSemanticView::Idle => hero_mode == ClassicHeroMode::Neutral,
        AnimSemanticView::Move => hero_mode == ClassicHeroMode::Run,
        AnimSemanticView::Attack
        | AnimSemanticView::Cast
        | AnimSemanticView::Hit
        | AnimSemanticView::Death
        | AnimSemanticView::Dead
        | AnimSemanticView::Spawn
        | AnimSemanticView::Interact => false,
    }
}

fn validate_timed_attack_view(
    view: TimedAttackView,
    profile: ClassicLiveProfile,
    metadata: &ClassicLiveAnimationMetadata,
) -> Result<(), ClassicLiveSceneError> {
    let fail = |reason| ClassicLiveSceneError::TimedAttack { profile, reason };
    // Reuse the canonical protocol/client validation (reduced non-zero fps,
    // bounded action clock, exact derived frame/clamp, event flag coherence and
    // active-before-completion) instead of duplicating or weakening it.
    if view.to_client_state().is_none() {
        return Err(fail(ClassicTimedAttackError::InvalidCanonicalState));
    }
    metadata
        .validate()
        .map_err(|_| fail(ClassicTimedAttackError::InvalidMetadata))?;
    if metadata.profile != profile {
        return Err(fail(ClassicTimedAttackError::InvalidMetadata));
    }
    let Some(mode) = profile.fallen1_mode() else {
        return Err(fail(ClassicTimedAttackError::InvalidMetadata));
    };
    let (layout_frames, layout_event) = match mode {
        ClassicFallen1Mode::Attack1 => (
            FALLEN1_ATTACK1_FRAMES_PER_DIRECTION,
            FALLEN1_ATTACK1_EVENT_FRAME,
        ),
        ClassicFallen1Mode::Attack2 => (
            FALLEN1_ATTACK2_FRAMES_PER_DIRECTION,
            FALLEN1_ATTACK2_EVENT_FRAME,
        ),
        ClassicFallen1Mode::Nu => {
            return Err(fail(ClassicTimedAttackError::InvalidMetadata));
        }
    };
    if metadata.directions() != ClassicLiveActorRole::Fallen1.directions() {
        return Err(fail(ClassicTimedAttackError::DirectionsMismatch));
    }
    if metadata.frames_per_direction() != layout_frames {
        return Err(fail(ClassicTimedAttackError::LayoutMismatch));
    }
    if view.frames_per_direction != layout_frames
        || view.frames_per_direction != metadata.frames_per_direction()
    {
        return Err(fail(ClassicTimedAttackError::FramesPerDirectionMismatch));
    }
    if metadata.events().len() != 1 || metadata.events().get(&layout_event) != Some(&1) {
        return Err(fail(ClassicTimedAttackError::EventFrameMismatch));
    }
    if view.event_frame != layout_event {
        return Err(fail(ClassicTimedAttackError::EventFrameMismatch));
    }
    let Some(exact) = metadata.exact_frame_rate() else {
        return Err(fail(ClassicTimedAttackError::MissingExactFps));
    };
    let meta_numerator = u32::try_from(exact.numerator())
        .map_err(|_| fail(ClassicTimedAttackError::InvalidMetadata))?;
    let meta_denominator = u32::try_from(exact.denominator())
        .map_err(|_| fail(ClassicTimedAttackError::InvalidMetadata))?;
    let left = u128::from(meta_numerator)
        .checked_mul(u128::from(view.fps_denominator))
        .ok_or_else(|| fail(ClassicTimedAttackError::InvalidMetadata))?;
    let right = u128::from(view.fps_numerator)
        .checked_mul(u128::from(meta_denominator))
        .ok_or_else(|| fail(ClassicTimedAttackError::InvalidMetadata))?;
    if left != right {
        return Err(fail(ClassicTimedAttackError::FpsMismatch));
    }
    if view.frame >= metadata.frames_per_direction() {
        return Err(fail(ClassicTimedAttackError::FrameOutOfRange));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_timed_attack_resolved_frame(
    resolved: &ClassicLiveResolvedFrame,
    profile: ClassicLiveProfile,
    direction: u8,
    order_index: u8,
    frame: u32,
    metadata: &ClassicLiveAnimationMetadata,
) -> Result<(), ClassicLiveSceneError> {
    let fail = |reason| ClassicLiveSceneError::TimedAttack { profile, reason };
    if resolved.profile != profile
        || resolved.key.profile != profile
        || resolved.key.direction != direction
        || resolved.key.frame != frame
        || resolved.direction_order_index != order_index
    {
        return Err(fail(ClassicTimedAttackError::ResolvedFrameMismatch));
    }
    if resolved.animation != *metadata || resolved.animation.validate().is_err() {
        return Err(fail(ClassicTimedAttackError::ResolvedFrameMismatch));
    }
    if !resolved.fps.is_finite() || resolved.fps <= 0.0 {
        return Err(fail(ClassicTimedAttackError::ResolvedGeometryInvalid));
    }
    if resolved.width == 0
        || resolved.height == 0
        || !resolved.center_offset.x.is_finite()
        || !resolved.center_offset.y.is_finite()
    {
        return Err(fail(ClassicTimedAttackError::ResolvedGeometryInvalid));
    }
    let ClassicFrameDiagnostics::Packed {
        source_rect,
        trim,
        frame_box,
        page_size,
    } = &resolved.diagnostics
    else {
        return Err(fail(ClassicTimedAttackError::ResolvedGeometryInvalid));
    };
    let page_size = PixelSize::new(page_size.0, page_size.1);
    if frame_box.validate().is_err()
        || !source_rect.is_within(page_size)
        || trim.width == 0
        || trim.height == 0
        || !frame_box.contains_trim(*trim)
    {
        return Err(fail(ClassicTimedAttackError::ResolvedGeometryInvalid));
    }
    let ClassicResolvedSurface::PageRegion { page, source } = &resolved.surface else {
        return Err(fail(ClassicTimedAttackError::ResolvedGeometryInvalid));
    };
    if *source != *source_rect || page.width != page_size.width || page.height != page_size.height {
        return Err(fail(ClassicTimedAttackError::ResolvedGeometryInvalid));
    }
    Ok(())
}

struct DesiredActor {
    presentation_id: PresentationEntityId,
    role: ClassicLiveActorRole,
    profile: ClassicLiveProfile,
    visual_key: ClassicLiveVisualKey,
    direction: u8,
    frame: u32,
    foot: LogicalPoint,
    center_offset: LogicalPoint,
    logical_center: LogicalPoint,
    depth_z: f32,
    translation: [f32; 3],
    animation: ClientAnimationView,
    source_size: [u32; 2],
    resolved: Arc<ClassicLiveResolvedFrame>,
}

struct DesiredProjectile {
    presentation_id: PresentationEntityId,
    profile: ClassicProjectileProfile,
    visual_key: ClassicLiveProjectileVisualKey,
    direction_turn: u16,
    direction: u8,
    frame: u32,
    elapsed_units: u64,
    absolute_clock_units: i64,
    lifetime_units: i64,
    placement: ClassicLiveProjectilePlacement,
    geometry: ClassicLiveProjectileGeometry,
    page_key: ClassicProjectilePageKey,
    page: Arc<ClassicPageImage>,
    animation: ClientAnimationView,
    deferred_effects: ClassicLiveProjectileDeferredEffects,
    frame_size: [u32; 2],
}

struct PreparedLiveRender {
    actors: Vec<DesiredActor>,
    projectiles: Vec<DesiredProjectile>,
    clips: BTreeMap<PresentationEntityId, ClassicLiveClipState>,
    hero_foot: LogicalPoint,
    active: ClassicLiveActiveInfo,
    staged_pages: BTreeMap<ClassicProjectilePageKey, Image>,
    page_verifier: ClassicProjectilePageVerifier,
}

/// Pure validation of the visual asset preconditions for one resolved actor
/// frame before any Bevy asset allocation occurs. Mirrors the exact checks of
/// `image_from_rgba8` and packed-page bounds so an invalid frame fails during
/// preflight without mutating caches or sprites.
fn validate_actor_visual_preconditions(
    resolved: &ClassicLiveResolvedFrame,
) -> Result<(), ClassicLiveSceneError> {
    let invalid = |reason: String| {
        ClassicLiveSceneError::Classic(ClassicSceneError::InvalidPreparedScene { reason })
    };
    match &resolved.surface {
        ClassicResolvedSurface::TightImage {
            width,
            height,
            rgba8,
        } => {
            if *width == 0 || *height == 0 {
                return Err(invalid(
                    "image width and height must be non-zero".to_string(),
                ));
            }
            let expected = u64::from(*width)
                .checked_mul(u64::from(*height))
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| invalid("image byte size overflowed".to_string()))?;
            if expected != rgba8.len() as u64 {
                return Err(invalid(format!(
                    "image buffer is {} bytes, expected {expected} for {width}x{height} RGBA8",
                    rgba8.len()
                )));
            }
        }
        ClassicResolvedSurface::PageRegion { page, source } => {
            if page.width == 0 || page.height == 0 {
                return Err(invalid(
                    "image width and height must be non-zero".to_string(),
                ));
            }
            let expected = u64::from(page.width)
                .checked_mul(u64::from(page.height))
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| invalid("image byte size overflowed".to_string()))?;
            if expected != page.rgba8.len() as u64 {
                return Err(invalid(format!(
                    "image buffer is {} bytes, expected {expected} for {}x{} RGBA8",
                    page.rgba8.len(),
                    page.width,
                    page.height
                )));
            }
            if source.width == 0
                || source.height == 0
                || u64::from(source.x)
                    .checked_add(u64::from(source.width))
                    .is_none_or(|right| right > u64::from(page.width))
                || u64::from(source.y)
                    .checked_add(u64::from(source.height))
                    .is_none_or(|bottom| bottom > u64::from(page.height))
            {
                return Err(ClassicLiveSceneError::InvalidPreparedScene {
                    reason: "live packed frame source rect is outside its decoded page".to_string(),
                });
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn preflight_live_render(
    prepared: &PreparedClassicLiveScene,
    profile: ClassicLiveSceneProfile,
    projectile_appearance: Option<ClassicLiveProjectileAppearance>,
    bridge: &PresentationBridge,
    sidecar: ClassicHeroMotion,
    elapsed_seconds: f64,
    state: &ClassicLiveRenderState,
) -> Result<PreparedLiveRender, ClassicLiveSceneError> {
    // Phase A: pure validation/resolution. All state that would normally be
    // mutated (clip playheads, page/material/mesh/visual caches, sprites,
    // camera, queues) is staged or untouched here, so an invalid frame leaves
    // the prior renderer/caches completely unchanged until the existing
    // sticky-error handler clears them.
    let mut staged_clips = state.clips.clone();
    let mut staged_page_verifier = state.projectiles.page_verifier.clone();
    let mut desired_actors = Vec::new();
    let mut desired_projectiles = Vec::new();
    let mut staged_pages: BTreeMap<ClassicProjectilePageKey, Image> = BTreeMap::new();
    let mut seen_hero: Option<PresentationEntityId> = None;
    let mut seen_fallen: BTreeSet<PresentationEntityId> = BTreeSet::new();

    for entity in bridge.entities() {
        let id = entity.id();
        if state.projectiles.retired.contains(&id) {
            return Err(ClassicLiveProjectileError::ResurrectedPresentationId { id }.into());
        }
        let appearance = entity.appearance();
        let animation = entity.animation();
        if let ClientAnimationView::TimedProjectile(view) = animation {
            // Legacy no-capability prepared scenes preserve the established
            // atomic unsupported rejection before any appearance/asset check.
            let Some(prepared_profiles) = prepared.projectile_metadata() else {
                return Err(ClassicLiveSceneError::UnsupportedTimedProjectile { state: view });
            };
            let projectile_profile = profile_for_skill(view.skill);
            let Some(mapping) = projectile_appearance else {
                return Err(ClassicLiveProjectileError::MissingAppearanceMapping {
                    profile: projectile_profile,
                }
                .into());
            };
            let prepared_profile = prepared_profiles.get(&projectile_profile).ok_or(
                ClassicLiveProjectileError::MissingPreparedProfile {
                    profile: projectile_profile,
                },
            )?;
            prepared_profile.validate()?;
            let expected_appearance = mapping.appearance_for(projectile_profile);
            if appearance.visual.0 != expected_appearance.visual
                || appearance.variant != expected_appearance.variant
            {
                return Err(ClassicLiveProjectileError::AppearanceMismatch {
                    profile: Some(projectile_profile),
                    reason: format!(
                        "skill {:?} requires visual {} variant {}, got visual {} variant {}",
                        view.skill,
                        expected_appearance.visual,
                        expected_appearance.variant,
                        appearance.visual.0,
                        appearance.variant
                    ),
                }
                .into());
            }
            let validated = validate_timed_projectile_view(view)?;
            if validated.profile != projectile_profile {
                return Err(ClassicLiveProjectileError::InvalidCanonicalState {
                    reason: "validated projectile profile disagrees with the view skill"
                        .to_string(),
                }
                .into());
            }
            let frame = prepared_profile.frame_index_for_elapsed(validated.elapsed_units)?;
            let resolved = prepared
                .with_provider(|provider| {
                    provider.resolve_live_projectile_frame(
                        projectile_profile,
                        validated.direction,
                        frame,
                    )
                })?
                .map_err(ClassicLiveSceneError::Projectile)?;
            let geometry = validate_resolved_projectile_frame_with_verifier(
                prepared_profile,
                validated.direction,
                frame,
                &resolved,
                &mut staged_page_verifier,
            )?;
            let position = entity.position();
            let placement = compute_projectile_placement(
                LogicalPoint::new(position.x, position.y),
                geometry.center_offset,
            )?;
            state.projectiles.require_material_available()?;
            if desired_projectiles.len() >= MAX_LIVE_PROJECTILES {
                return Err(ClassicLiveProjectileError::TooManyLiveProjectiles {
                    count: desired_projectiles.len() + 1,
                    max: MAX_LIVE_PROJECTILES,
                }
                .into());
            }
            if !state.projectiles.pages.contains_key(&resolved.page_key)
                && !staged_pages.contains_key(&resolved.page_key)
            {
                if state.projectiles.pages.len() + staged_pages.len() >= MAX_LIVE_PROJECTILE_PAGES {
                    return Err(ClassicLiveProjectileError::TooManyProjectilePages {
                        count: state.projectiles.pages.len() + staged_pages.len() + 1,
                        max: MAX_LIVE_PROJECTILE_PAGES,
                    }
                    .into());
                }
                let image = projectile_page_image(&resolved.page)?;
                staged_pages.insert(resolved.page_key.clone(), image);
            }
            desired_projectiles.push(DesiredProjectile {
                presentation_id: id,
                profile: projectile_profile,
                visual_key: ClassicLiveProjectileVisualKey::new(
                    projectile_profile,
                    validated.direction,
                    frame,
                ),
                direction_turn: validated.direction_turn,
                direction: validated.direction,
                frame,
                elapsed_units: validated.elapsed_units,
                absolute_clock_units: validated.absolute_clock_units,
                lifetime_units: validated.lifetime_units,
                placement,
                geometry,
                page_key: resolved.page_key.clone(),
                page: resolved.page.clone(),
                animation,
                deferred_effects: prepared_profile.deferred_effects.clone(),
                frame_size: [
                    resolved.source.frame_box.width,
                    resolved.source.frame_box.height,
                ],
            });
            continue;
        }
        // A projectile-mapped appearance used without TimedProjectile is a
        // typed appearance/kind mismatch, never silently treated as an actor.
        if let Some(mapping) = projectile_appearance
            && let Some(projectile_profile) =
                mapping.resolve(appearance.visual.0, appearance.variant)
        {
            return Err(ClassicLiveProjectileError::AppearanceMismatch {
                profile: Some(projectile_profile),
                reason: format!(
                    "appearance visual {} variant {} is mapped to projectile {:?} but carries non-projectile animation {animation:?}",
                    appearance.visual.0, appearance.variant, projectile_profile
                ),
            }
            .into());
        }
        let role = profile
            .resolve_actor(appearance.visual.0, appearance.variant)
            .ok_or(ClassicLiveSceneError::UnsupportedLiveActor {
                visual: appearance.visual.0,
                variant: appearance.variant,
            })?;
        match role {
            ClassicLiveActorRole::Hero => {
                if seen_hero.replace(id).is_some() {
                    return Err(ClassicLiveSceneError::DuplicateLiveActor { role });
                }
            }
            ClassicLiveActorRole::Fallen1 => {
                if !seen_fallen.insert(id) {
                    return Err(ClassicLiveSceneError::DuplicateLiveActor { role });
                }
                if seen_fallen.len() > MAX_LIVE_FALLEN1_ACTORS {
                    return Err(ClassicLiveSceneError::TooManyLiveActors {
                        role,
                        count: seen_fallen.len(),
                        max: MAX_LIVE_FALLEN1_ACTORS,
                    });
                }
            }
        }
        let mut timed_attack: Option<TimedAttackView> = None;
        let (live_profile, frame) = match role {
            ClassicLiveActorRole::Hero => {
                if !bounded_fixture_animation_compatible(
                    role,
                    animation,
                    sidecar.hero_mode,
                    sidecar.fallen1_mode,
                ) {
                    return Err(ClassicLiveSceneError::AnimationAvailability {
                        role,
                        got: animation,
                    });
                }
                let live_profile = ClassicLiveProfile::sorceress_empty(sidecar.hero_mode);
                let metadata = prepared.animation_metadata(live_profile).ok_or(
                    ClassicLiveSceneError::MissingAnimationMetadata {
                        profile: live_profile,
                    },
                )?;
                let sequence = animation.sequence();
                let clip = staged_clips.entry(id).or_default();
                let frame = clip.update(metadata, sequence, elapsed_seconds)?;
                (live_profile, frame)
            }
            ClassicLiveActorRole::Fallen1 => {
                // The sidecar policy stays bounded idle `NU`: it can never
                // request/select attack mode or override real TimedAttack data.
                if sidecar.fallen1_mode != ClassicFallen1Mode::Nu {
                    return Err(ClassicLiveSceneError::UnsupportedFallen1Attack {
                        mode: sidecar.fallen1_mode,
                    });
                }
                match animation {
                    ClientAnimationView::Unavailable(
                        AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand,
                    ) => {
                        let live_profile = ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu);
                        let metadata = prepared.animation_metadata(live_profile).ok_or(
                            ClassicLiveSceneError::MissingAnimationMetadata {
                                profile: live_profile,
                            },
                        )?;
                        let sequence = animation.sequence();
                        let clip = staged_clips.entry(id).or_default();
                        let frame = clip.update(metadata, sequence, elapsed_seconds)?;
                        (live_profile, frame)
                    }
                    ClientAnimationView::TimedAttack(view) => {
                        let mode = match view.mode {
                            TimedAttackModeView::A1 => ClassicFallen1Mode::Attack1,
                            TimedAttackModeView::A2 => ClassicFallen1Mode::Attack2,
                        };
                        let live_profile = ClassicLiveProfile::fallen1(mode);
                        let metadata = prepared.animation_metadata(live_profile).ok_or(
                            ClassicLiveSceneError::TimedAttack {
                                profile: live_profile,
                                reason: ClassicTimedAttackError::MissingMetadata,
                            },
                        )?;
                        validate_timed_attack_view(view, live_profile, metadata)?;
                        // Source-timed attack frames are absolute accepted
                        // frames; the presentation clip kernel is never
                        // selected, advanced or reset for them. Drop any
                        // stale idle playhead so a later idle resumes cleanly.
                        staged_clips.remove(&id);
                        timed_attack = Some(view);
                        (live_profile, view.frame)
                    }
                    other => {
                        return Err(ClassicLiveSceneError::AnimationAvailability {
                            role,
                            got: other,
                        });
                    }
                }
            }
        };
        let metadata = prepared.animation_metadata(live_profile).ok_or(
            ClassicLiveSceneError::MissingAnimationMetadata {
                profile: live_profile,
            },
        )?;
        let facing = entity.facing();
        let facing = classic_facing(
            metadata.directions(),
            f64::from(facing.x),
            f64::from(facing.y),
        )?;
        let position = entity.position();
        let foot = LogicalPoint::new(position.x, position.y);
        if !foot.x.is_finite() || !foot.y.is_finite() {
            return Err(ClassicLiveSceneError::Classic(
                ClassicSceneError::Placement(PlacementError::NonFinite {
                    subject: "actor foot point",
                }),
            ));
        }
        let resolved = prepared
            .with_provider(|provider| {
                provider.resolve_live_frame(live_profile, facing.sprite_direction, frame)
            })?
            .map_err(|source| ClassicLiveSceneError::Provider {
                profile: live_profile,
                source,
            })?;
        if resolved.profile != live_profile
            || resolved.key.profile != live_profile
            || resolved.key.direction != facing.sprite_direction
            || resolved.key.frame != frame
        {
            return Err(ClassicLiveSceneError::ResolvedFrameMismatch {
                expected_profile: live_profile,
                expected_direction: facing.sprite_direction,
                expected_frame: frame,
                got_profile: resolved.profile,
                got_direction: resolved.key.direction,
                got_frame: resolved.key.frame,
            });
        }
        if let Some(view) = timed_attack {
            validate_timed_attack_resolved_frame(
                &resolved,
                live_profile,
                facing.sprite_direction,
                facing.order_index,
                view.frame,
                metadata,
            )?;
        }
        validate_actor_visual_preconditions(&resolved)?;
        let logical_center = foot.checked_add(resolved.center_offset)?;
        let depth_z = actor_depth_z(foot.y)?;
        let translation = sprite_bevy_translation(foot, resolved.center_offset, depth_z)?;
        desired_actors.push(DesiredActor {
            presentation_id: id,
            role,
            profile: live_profile,
            visual_key: ClassicLiveVisualKey::new(live_profile, facing.sprite_direction, frame),
            direction: facing.sprite_direction,
            frame,
            foot,
            center_offset: resolved.center_offset,
            logical_center,
            depth_z,
            translation,
            animation,
            source_size: [resolved.width, resolved.height],
            resolved,
        });
    }
    let Some(hero_index) = desired_actors
        .iter()
        .position(|actor| actor.role == ClassicLiveActorRole::Hero)
    else {
        return Err(ClassicLiveSceneError::MissingHeroActor);
    };
    let hero_foot = desired_actors[hero_index].foot;
    let hero_profile = desired_actors[hero_index].profile;
    let hero_direction = desired_actors[hero_index].direction;
    let hero_frame = desired_actors[hero_index].frame;
    // Backward-compatible summary only. The lowest stable immutable ID selects
    // this compact Fallen summary, never which Fallen actors are rendered or
    // retired; all cohort actors are already present above with their own IDs.
    let fallen = seen_fallen.first().and_then(|id| {
        desired_actors
            .iter()
            .find(|actor| actor.presentation_id == *id)
    });
    let fallen1_profile = fallen.map(|actor| actor.profile);
    let fallen1_direction = fallen.map(|actor| actor.direction);
    let fallen1_frame = fallen.map(|actor| actor.frame);
    let active = ClassicLiveActiveInfo {
        snapshot: bridge
            .accepted_snapshot()
            .ok_or(ClassicLiveSceneError::MissingCamera)?,
        render_epoch: bridge.render_epoch(),
        actor_count: desired_actors.len(),
        hero_profile,
        hero_direction,
        hero_frame,
        fallen1_profile,
        fallen1_direction,
        fallen1_frame,
        projectile_count: desired_projectiles.len(),
    };
    Ok(PreparedLiveRender {
        actors: desired_actors,
        projectiles: desired_projectiles,
        clips: staged_clips,
        hero_foot,
        active,
        staged_pages,
        page_verifier: staged_page_verifier,
    })
}

#[allow(clippy::too_many_arguments)]
fn commit_live_render(
    plan: PreparedLiveRender,
    state: &mut ClassicLiveRenderState,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    atlases: &mut Assets<TextureAtlasLayout>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ClassicProjectileMaterial>,
) -> Result<(), ClassicLiveSceneError> {
    // Phase B: commit after every preflight validation succeeded. Asset
    // allocation happens first so a (defensive) error cannot leave a
    // half-updated clip map or partial entity set.
    let PreparedLiveRender {
        actors,
        projectiles,
        clips,
        hero_foot: _,
        active: _,
        mut staged_pages,
        page_verifier,
    } = plan;
    // Projectile assets are strictly scoped to the currently accepted
    // projectile set: drop any cached page/material/mesh no longer referenced
    // before allocating replacements, so stale or retired projectile assets
    // never remain resident and the bounded cache caps hold.
    let desired_page_keys: BTreeSet<ClassicProjectilePageKey> = projectiles
        .iter()
        .map(|projectile| projectile.page_key.clone())
        .collect();
    let desired_page_digests: BTreeSet<[u8; 32]> = desired_page_keys
        .iter()
        .map(|key| key.rgba8_sha256)
        .collect();
    let desired_visual_keys: BTreeSet<ClassicLiveProjectileVisualKey> = projectiles
        .iter()
        .map(|projectile| projectile.visual_key)
        .collect();
    let stale_page_keys: Vec<ClassicProjectilePageKey> = state
        .projectiles
        .pages
        .keys()
        .filter(|key| !desired_page_keys.contains(*key))
        .cloned()
        .collect();
    for key in stale_page_keys {
        if let Some(assets) = state.projectiles.pages.remove(&key) {
            images.remove(assets.image.id());
            materials.remove(assets.material.id());
        }
    }
    for handle in state.projectiles.frames.retain_only(&desired_visual_keys) {
        meshes.remove(handle.id());
    }
    let mut actor_visuals: Vec<VisualAssetHandles> = Vec::with_capacity(actors.len());
    for actor in &actors {
        actor_visuals.push(ensure_live_visual_asset(
            &actor.resolved,
            state,
            images,
            atlases,
        )?);
    }
    let mut projectile_assets: Vec<(CachedProjectilePageAssets, Handle<Mesh>)> =
        Vec::with_capacity(projectiles.len());
    for projectile in &projectiles {
        let page_assets = state.projectiles.ensure_page_assets(
            &projectile.page_key,
            &projectile.page,
            &mut staged_pages,
            images,
            materials,
        )?;
        let mesh = state.projectiles.ensure_frame_mesh(
            projectile.visual_key,
            &projectile.geometry,
            meshes,
        )?;
        projectile_assets.push((page_assets, mesh));
    }
    // All allocation succeeded: adopt the staged page verification cache
    // (strong Arc identities for pages whose actual bytes were just
    // validated against the pinned digest), releasing any retired page that
    // is no longer referenced by an active projectile.
    let mut page_verifier = page_verifier;
    page_verifier.retain_page_digests(&desired_page_digests);
    state.projectiles.page_verifier = page_verifier;
    // Actor commit: clip map swap, stale actor retirement, spawn/update.
    state.clips = clips;
    let desired_actor_ids: BTreeSet<PresentationEntityId> =
        actors.iter().map(|actor| actor.presentation_id).collect();
    let stale_actor_ids: Vec<PresentationEntityId> = state
        .actors
        .keys()
        .copied()
        .filter(|id| !desired_actor_ids.contains(id))
        .collect();
    for id in stale_actor_ids {
        if let Some(render) = state.actors.remove(&id) {
            commands.entity(render.entity).despawn();
        }
    }
    state.clips.retain(|id, _| desired_actor_ids.contains(id));
    for (actor, visual) in actors.into_iter().zip(actor_visuals) {
        let info = ClassicLiveActorInfo {
            presentation_id: actor.presentation_id,
            role: actor.role,
            profile: actor.profile,
            visual_key: actor.visual_key,
            direction: actor.direction,
            frame: actor.frame,
            foot_logical: actor.foot,
            center_offset: actor.center_offset,
            logical_center: actor.logical_center,
            depth_z: actor.depth_z,
            source_size: actor.source_size,
            animation: actor.animation,
        };
        let mut sprite = match &visual.atlas {
            Some(layout) => Sprite::from_atlas_image(
                visual.image.clone(),
                TextureAtlas {
                    layout: layout.clone(),
                    index: 0,
                },
            ),
            None => Sprite::from_image(visual.image.clone()),
        };
        sprite.color = Color::WHITE;
        let transform = Transform::from_xyz(
            actor.translation[0],
            actor.translation[1],
            actor.translation[2],
        );
        match state.actors.get(&actor.presentation_id) {
            Some(render) => {
                commands
                    .entity(render.entity)
                    .insert((sprite, transform, info));
            }
            None => {
                let entity = commands.spawn((sprite, transform, info)).id();
                state
                    .actors
                    .insert(actor.presentation_id, LiveActorRender { entity });
            }
        }
    }
    // Projectile commit: stale retirement (recorded for defense-in-depth
    // same-epoch resurrection checks), then spawn/update mesh entities.
    let desired_projectile_ids: BTreeSet<PresentationEntityId> =
        projectiles.iter().map(|p| p.presentation_id).collect();
    let stale_projectile_ids: Vec<PresentationEntityId> = state
        .projectiles
        .projectiles
        .keys()
        .copied()
        .filter(|id| !desired_projectile_ids.contains(id))
        .collect();
    for id in stale_projectile_ids {
        if let Some(render) = state.projectiles.projectiles.remove(&id) {
            commands.entity(render.entity).despawn();
            state.projectiles.note_retired(id);
        }
    }
    for (projectile, (page_assets, mesh)) in projectiles.into_iter().zip(projectile_assets) {
        let info = ClassicLiveProjectileInfo {
            presentation_id: projectile.presentation_id,
            profile: projectile.profile,
            direction_turn: projectile.direction_turn,
            direction: projectile.direction,
            frame: projectile.frame,
            elapsed_units: projectile.elapsed_units,
            absolute_clock_units: projectile.absolute_clock_units,
            lifetime_units: projectile.lifetime_units,
            anchor_logical: projectile.placement.anchor,
            center_offset: projectile.placement.center_offset,
            logical_center: projectile.placement.logical_center,
            depth_z: projectile.placement.depth_z,
            frame_size: projectile.frame_size,
            page_size: [projectile.page_key.width, projectile.page_key.height],
            page_key: projectile.page_key.clone(),
            visual_key: projectile.visual_key,
            animation: projectile.animation,
            deferred_effects: projectile.deferred_effects,
        };
        let translation = projectile.placement.anchor_translation;
        let transform = Transform::from_xyz(translation[0], translation[1], translation[2]);
        let mesh_component = Mesh2d(mesh);
        let material_component = projectile_material_component(&page_assets);
        match state
            .projectiles
            .projectiles
            .get_mut(&projectile.presentation_id)
        {
            Some(render) => {
                render.profile = projectile.profile;
                render.direction = projectile.direction;
                render.frame = projectile.frame;
                render.visual_key = projectile.visual_key;
                commands.entity(render.entity).insert((
                    mesh_component,
                    material_component,
                    transform,
                    info,
                ));
            }
            None => {
                let entity = commands
                    .spawn((
                        mesh_component,
                        material_component,
                        transform,
                        info,
                        Visibility::default(),
                    ))
                    .id();
                state.projectiles.projectiles.insert(
                    projectile.presentation_id,
                    LiveProjectileRender {
                        entity,
                        profile: projectile.profile,
                        direction: projectile.direction,
                        frame: projectile.frame,
                        visual_key: projectile.visual_key,
                    },
                );
            }
        }
    }
    Ok(())
}

fn update_live_camera(
    camera_query: &mut Query<&mut Transform, With<Camera2d>>,
    eye: LogicalPoint,
) -> Result<(), ClassicLiveSceneError> {
    let translation = logical_to_bevy_translation(eye, 0.0)?;
    let Ok(mut transform) = camera_query.single_mut() else {
        return Err(ClassicLiveSceneError::MissingCamera);
    };
    transform.translation = Vec3::new(translation[0], translation[1], translation[2]);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_live_scene_with_sidecar(
    commands: &mut Commands,
    bridge: &PresentationBridge,
    time: &Time<Virtual>,
    prepared: &ClassicLivePreparedResource,
    profile: &ClassicLiveProfileResource,
    projectile_appearance: &ClassicLiveProjectileAppearanceResource,
    state: &mut ClassicLiveRenderState,
    images: &mut Assets<Image>,
    atlases: &mut Assets<TextureAtlasLayout>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ClassicProjectileMaterial>,
    camera_query: &mut Query<&mut Transform, With<Camera2d>>,
    camera_space_query: &Query<&CompositingSpace, With<Camera2d>>,
    accepted: SnapshotId,
    epoch: u64,
    sidecar: ClassicHeroMotion,
) -> Result<ClassicLiveActiveInfo, ClassicLiveSceneError> {
    let screen_class = UiScreenClass::from_screen_view(&bridge.ui().screen)
        .map_err(|error| ClassicLiveSceneError::UnknownUiScreen { error })?;
    let paused_by_ui = matches!(
        screen_class,
        UiScreenClass::Pause | UiScreenClass::LevelUp | UiScreenClass::NormalOffer
    );
    let elapsed_seconds = if paused_by_ui || time.is_paused() {
        0.0
    } else {
        time.delta_secs_f64()
    };
    // Require exactly one live camera with explicit source-encoded
    // compositing before any preflight or mutation.
    let mut space_iter = camera_space_query.iter();
    let Some(space) = space_iter.next() else {
        return Err(ClassicLiveSceneError::MissingCamera);
    };
    if space_iter.next().is_some() {
        return Err(ClassicLiveSceneError::MissingCamera);
    }
    let _ = require_source_compositing_space(Some(*space))?;
    let plan = preflight_live_render(
        prepared.0.as_ref(),
        profile.0,
        projectile_appearance.0,
        bridge,
        sidecar,
        elapsed_seconds,
        state,
    )?;
    if plan.active.snapshot != accepted || plan.active.render_epoch != epoch {
        return Err(ClassicLiveSceneError::MissingCamera);
    }
    // Existing documented floor-coverage contract: the camera still follows
    // the accepted hero foot exactly even when the bounded floor grid cannot
    // cover the viewport, while actors/projectiles/caches are never committed.
    if let Err(error) = prepared.0.floor().require_viewport_coverage(plan.hero_foot) {
        let _ = update_live_camera(camera_query, plan.hero_foot);
        return Err(error);
    }
    update_live_camera(camera_query, plan.hero_foot)?;
    let active = plan.active;
    commit_live_render(plan, state, commands, images, atlases, meshes, materials)?;
    Ok(active)
}

#[allow(clippy::too_many_arguments)]
fn sync_classic_live_scene_render(
    mut commands: Commands,
    bridge: Res<PresentationBridge>,
    time: Res<Time<Virtual>>,
    prepared: Res<ClassicLivePreparedResource>,
    profile: Res<ClassicLiveProfileResource>,
    projectile_appearance: Res<ClassicLiveProjectileAppearanceResource>,
    mut status: ResMut<ClassicLiveRuntimeStatus>,
    mut state: ResMut<ClassicLiveRenderState>,
    mut images: ResMut<Assets<Image>>,
    mut atlases: ResMut<Assets<TextureAtlasLayout>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ClassicProjectileMaterial>>,
    mut camera_query: Query<&mut Transform, With<Camera2d>>,
    camera_space_query: Query<&CompositingSpace, With<Camera2d>>,
) {
    let epoch = bridge.render_epoch();
    let accepted_now = bridge.accepted_snapshot();
    if state.epoch_seen != Some(epoch) {
        clear_live_actor_sprites(&mut state, &mut commands);
        clear_live_visual_caches(
            &mut state,
            &mut images,
            &mut atlases,
            &mut materials,
            &mut meshes,
        );
        state.projectiles.clear_retired_history();
        state.epoch_seen = Some(epoch);
        if state
            .active_sidecar
            .as_ref()
            .is_some_and(|matched| Some(matched.snapshot) != accepted_now)
        {
            state.active_sidecar = None;
        }
        if state
            .recovery_candidate
            .as_ref()
            .is_some_and(|candidate| candidate.render_epoch != epoch)
        {
            state.recovery_candidate = None;
        }
        if !status.is_error() {
            status.set_awaiting();
        }
    }
    // Hard gate: a bridge that needs a keyframe (or still carries a rejection)
    // must never be presented as active live actors. This also covers a
    // corrupt/inconsistent bridge state where accepted content changed without
    // a valid typed keyframe recovery.
    let bridge_latched = bridge.needs_keyframe() || bridge.last_rejection().is_some();
    if bridge_latched {
        let error = match bridge.last_rejection() {
            Some(rejection) => ClassicLiveSceneError::BridgeRejected {
                rejection: rejection.clone(),
            },
            None => ClassicLiveSceneError::BridgeNeedsKeyframe {
                snapshot: accepted_now,
            },
        };
        let _ = status.latch_error(error);
        state.recovery_candidate = None;
        state.active_sidecar = None;
        clear_live_actor_sprites(&mut state, &mut commands);
        clear_live_visual_caches(
            &mut state,
            &mut images,
            &mut atlases,
            &mut materials,
            &mut meshes,
        );
        // The bridge's own keyframe request is forwarded once by the drain
        // stage; no duplicate renderer request is queued here.
        state.request_source_keyframe = false;
        return;
    }
    if status.is_error() {
        // Sticky error: drop any stale rendering context and require a
        // complete keyframe accepted after the error with matching sidecar,
        // epoch, snapshot and tick before rendering again.
        if !state.actors.is_empty()
            || !state.clips.is_empty()
            || !state.projectiles.projectiles.is_empty()
        {
            clear_live_actor_sprites(&mut state, &mut commands);
        }
        if !state.visual_assets.is_empty()
            || !state.page_handles.is_empty()
            || !state.visual_cache.is_empty()
            || !state.page_cache.is_empty()
            || !state.projectiles.pages.is_empty()
            || !state.projectiles.frames.is_empty()
        {
            clear_live_visual_caches(
                &mut state,
                &mut images,
                &mut atlases,
                &mut materials,
                &mut meshes,
            );
        }
        state.active_sidecar = None;
        let Some(candidate) = state.recovery_candidate.take() else {
            return;
        };
        let Some(accepted) = accepted_now else {
            return;
        };
        let Some(tick) = bridge.accepted_tick() else {
            return;
        };
        if candidate.snapshot != accepted
            || candidate.tick != tick
            || candidate.render_epoch != epoch
        {
            return;
        }
        if let Err(error) = candidate.motion.validate_for_frame(accepted, tick) {
            let _ = status.latch_error(error);
            return;
        }
        match render_live_scene_with_sidecar(
            &mut commands,
            &bridge,
            &time,
            &prepared,
            &profile,
            &projectile_appearance,
            &mut state,
            &mut images,
            &mut atlases,
            &mut meshes,
            &mut materials,
            &mut camera_query,
            &camera_space_query,
            accepted,
            epoch,
            candidate.motion,
        ) {
            Ok(active) => {
                state.active_sidecar = Some(MatchedSidecar {
                    snapshot: accepted,
                    tick,
                    motion: candidate.motion,
                });
                state.recovery_candidate = None;
                status.set_active(active);
            }
            Err(error) => {
                let _ = status.latch_error(error);
                clear_live_actor_sprites(&mut state, &mut commands);
                clear_live_visual_caches(
                    &mut state,
                    &mut images,
                    &mut atlases,
                    &mut materials,
                    &mut meshes,
                );
                state.active_sidecar = None;
            }
        }
        return;
    }
    let Some(accepted) = accepted_now else {
        if status.is_active() {
            status.set_awaiting();
            state.active_sidecar = None;
        }
        return;
    };
    let Some(tick) = bridge.accepted_tick() else {
        let newly =
            status.latch_error(ClassicLiveSceneError::MissingMotionSidecar { snapshot: accepted });
        state.active_sidecar = None;
        state.request_source_keyframe = newly;
        clear_live_actor_sprites(&mut state, &mut commands);
        return;
    };
    let Some(matched) = state
        .active_sidecar
        .clone()
        .filter(|matched| matched.snapshot == accepted && matched.tick == tick)
    else {
        let newly =
            status.latch_error(ClassicLiveSceneError::MissingMotionSidecar { snapshot: accepted });
        state.active_sidecar = None;
        state.request_source_keyframe = newly;
        clear_live_actor_sprites(&mut state, &mut commands);
        clear_live_visual_caches(
            &mut state,
            &mut images,
            &mut atlases,
            &mut materials,
            &mut meshes,
        );
        return;
    };
    if let Err(error) = matched.motion.validate_for_frame(accepted, tick) {
        let newly = status.latch_error(error);
        state.active_sidecar = None;
        state.request_source_keyframe = newly;
        clear_live_actor_sprites(&mut state, &mut commands);
        clear_live_visual_caches(
            &mut state,
            &mut images,
            &mut atlases,
            &mut materials,
            &mut meshes,
        );
        return;
    }
    match render_live_scene_with_sidecar(
        &mut commands,
        &bridge,
        &time,
        &prepared,
        &profile,
        &projectile_appearance,
        &mut state,
        &mut images,
        &mut atlases,
        &mut meshes,
        &mut materials,
        &mut camera_query,
        &camera_space_query,
        accepted,
        epoch,
        matched.motion,
    ) {
        Ok(active) => status.set_active(active),
        Err(error) => {
            let newly = status.latch_error(error);
            clear_live_actor_sprites(&mut state, &mut commands);
            clear_live_visual_caches(
                &mut state,
                &mut images,
                &mut atlases,
                &mut materials,
                &mut meshes,
            );
            state.active_sidecar = None;
            state.request_source_keyframe = newly;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_kernel_selects_only_on_profile_metadata_or_sequence_change() {
        let nu = ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            "STF-NU".to_string(),
            16,
            8,
            12.5,
            d2s_classic_assets::FrameEvents::new(),
        )
        .unwrap();
        let rn = ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run),
            "STF-RN".to_string(),
            16,
            8,
            25.0,
            d2s_classic_assets::FrameEvents::new(),
        )
        .unwrap();
        let mut clip = ClassicLiveClipState::new();
        assert_eq!(clip.select_count(), 0);
        assert_eq!(clip.update(&nu, None, 0.1).unwrap(), 1);
        assert_eq!(clip.select_count(), 1);
        assert!((clip.playhead_frames().unwrap() - 1.25).abs() < 1e-12);
        // Same profile/metadata/sequence: no re-selection, playhead continues.
        assert_eq!(clip.update(&nu, None, 0.12).unwrap(), 2);
        assert_eq!(clip.select_count(), 1);
        assert!((clip.playhead_frames().unwrap() - 2.75).abs() < 1e-12);
        // Sequence change re-selects/resets to frame 0 even without a new frame.
        assert_eq!(clip.update(&nu, Some(7), 0.0).unwrap(), 0);
        assert_eq!(clip.select_count(), 2);
        assert_eq!(clip.playhead_frames().unwrap(), 0.0);
        // Same sequence continues without selection.
        assert_eq!(clip.update(&nu, Some(7), 0.08).unwrap(), 1);
        assert_eq!(clip.select_count(), 2);
        // Profile/mode change re-selects and resets.
        assert_eq!(clip.update(&rn, Some(7), 0.12).unwrap(), 3);
        assert_eq!(clip.select_count(), 3);
        assert_eq!(clip.selected_profile(), Some(rn.profile));
        // Clear drops selection state for epoch/cache resets.
        clip.clear();
        assert_eq!(clip.select_count(), 0);
        assert!(clip.clock().is_none());
    }

    #[test]
    fn timed_attack_renderer_validation_rejects_noncanonical_and_fps_mismatch() {
        let profile = ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1);
        let metadata = ClassicLiveAnimationMetadata::new(
            profile,
            "fallen1-A1".to_string(),
            8,
            10,
            25.0,
            d2s_classic_assets::FrameEvents::from([(7, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(d2s_classic_assets::manifest::ExactSourceFps::new(25, 1).unwrap())
        .unwrap();
        let valid = TimedAttackView {
            mode: TimedAttackModeView::A1,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: 9_000,
            frame: 7,
            frames_per_direction: 10,
            event_frame: 7,
            event_fired: true,
        };
        assert!(validate_timed_attack_view(valid, profile, &metadata).is_ok());
        for (name, invalid) in [
            (
                "non-reduced",
                TimedAttackView {
                    fps_numerator: 50,
                    fps_denominator: 2,
                    ..valid
                },
            ),
            (
                "zero fps",
                TimedAttackView {
                    fps_numerator: 0,
                    ..valid
                },
            ),
            (
                "completion",
                TimedAttackView {
                    action_clock_units: 12_000,
                    frame: 9,
                    ..valid
                },
            ),
            ("frame mismatch", TimedAttackView { frame: 6, ..valid }),
            (
                "event mismatch",
                TimedAttackView {
                    event_fired: false,
                    ..valid
                },
            ),
        ] {
            assert!(
                matches!(
                    validate_timed_attack_view(invalid, profile, &metadata),
                    Err(ClassicLiveSceneError::TimedAttack {
                        reason: ClassicTimedAttackError::InvalidCanonicalState,
                        ..
                    })
                ),
                "{name}"
            );
        }
        let fps_mismatch = ClassicLiveAnimationMetadata::new(
            profile,
            "fallen1-A1".to_string(),
            8,
            10,
            30.0,
            d2s_classic_assets::FrameEvents::from([(7, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(d2s_classic_assets::manifest::ExactSourceFps::new(30, 1).unwrap())
        .unwrap();
        assert!(matches!(
            validate_timed_attack_view(valid, profile, &fps_mismatch),
            Err(ClassicLiveSceneError::TimedAttack {
                reason: ClassicTimedAttackError::FpsMismatch,
                ..
            })
        ));
        let missing_exact = ClassicLiveAnimationMetadata::new(
            profile,
            "fallen1-A1".to_string(),
            8,
            10,
            25.0,
            d2s_classic_assets::FrameEvents::from([(7, 1)]),
        )
        .unwrap();
        assert!(matches!(
            validate_timed_attack_view(valid, profile, &missing_exact),
            Err(ClassicLiveSceneError::TimedAttack {
                reason: ClassicTimedAttackError::MissingExactFps,
                ..
            })
        ));
    }

    #[test]
    fn motion_sidecar_requires_exact_identity_and_staged_fixture() {
        let snapshot = SnapshotId::new(SessionId(3), GenerationId(1), 7);
        let motion = ClassicHeroMotion::staged_fixture(
            ClassicLiveFixtureOpening::CanonicalFirstHand,
            snapshot,
            Tick(42),
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Nu,
        );
        assert!(motion.validate_for_frame(snapshot, Tick(42)).is_ok());
        assert!(matches!(
            motion.validate_for_frame(snapshot, Tick(43)),
            Err(ClassicLiveSceneError::MotionTickMismatch { .. })
        ));
        let other_snapshot = SnapshotId::new(SessionId(3), GenerationId(1), 8);
        assert!(matches!(
            motion.validate_for_frame(other_snapshot, Tick(42)),
            Err(ClassicLiveSceneError::MotionSnapshotMismatch { .. })
        ));
        let other_session = SnapshotId::new(SessionId(4), GenerationId(1), 7);
        assert!(matches!(
            motion.validate_for_frame(other_session, Tick(42)),
            Err(ClassicLiveSceneError::MotionSessionMismatch { .. })
        ));
        let other_generation = SnapshotId::new(SessionId(3), GenerationId(2), 7);
        assert!(matches!(
            motion.validate_for_frame(other_generation, Tick(42)),
            Err(ClassicLiveSceneError::MotionGenerationMismatch { .. })
        ));
        let inactive = ClassicHeroMotion::not_staged_fixture(
            snapshot,
            Tick(42),
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Nu,
        );
        assert!(matches!(
            inactive.validate_for_frame(snapshot, Tick(42)),
            Err(ClassicLiveSceneError::MotionStageNotStagedFixture { .. })
        ));
    }
}
