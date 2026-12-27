//! Bounded renderer-local Classic 2D visual probe.
//!
//! This module is the first real Classic art layer over `d2s-classic-assets`:
//! it resolves a small documented set of authored visual ids to actual
//! decoded/composed classic pixels, places them with pure logical-to-Bevy
//! math, and renders them with Bevy 2D sprites/atlases. It contains **no
//! simulation**, no mutable `Game`, no D2R/legacy-JS path, no UI widgets and
//! no authoritative timing.
//!
//! Layers:
//!
//! * [`placement`] — pure right/down logical -> Y-up Bevy placement math and
//!   explicit camera eye (compiles on native and WASM).
//! * [`visual`] — versioned bounded visual map, frame keys, resolved frame
//!   data and bounded LRU cache (compiles on native and WASM).
//! * [`prepared`] — validated renderer-local prepared scene data (compiles on
//!   native and WASM).
//! * [`capture`] — strongly typed workspace-confined capture artifact paths,
//!   guarded same-directory temp files and atomic finalize (no arbitrary paths).
//! * [`scene`] — Bevy `Image`/`TextureAtlasLayout` construction, camera and
//!   sprite spawning, optional native bounded capture driver that writes only
//!   through a guard-created capture artifact/temp.
//! * [`pack`] — dual-target explicit Classic pack loader/resolver with lazy
//!   bounded caches over `P: ClassicPackReader`, plus the staged
//!   [`ClassicBrowserPackPlan`] driver (probe and live-scene scopes).
//! * [`live_scene`] — bounded real Classic live-scene Bevy plugin over the
//!   validated presentation frame stream plus a typed motion sidecar for an
//!   explicit Normal staged fixture (one Sorceress hero and up to five distinct
//!   accepted `fallen1` actors). It never mounts the procedural colored-square systems;
//!   the static [`ClassicScenePlugin`] probe above is unchanged. Native hosts use `LocalClassicPack`
//!   through `ClassicFrameResolver::open`; browser hosts derive the exact
//!   bounded requests from Rust, stage immutable bytes into
//!   `MemoryClassicPack`, build and validate the same [`PreparedClassicScene`],
//!   then seal the successfully loaded media. Corrupt retained media leaves the
//!   plan unsealed; an explicit full-reset/re-fetch recovers the load.
//!   The generic resolver and plan compile on native and WASM and perform no
//!   filesystem, network or ambient-host access themselves.
//!
//! Unsupported boundaries in this probe (explicit, not silently approximated):
//! other visuals/variants, other classes/loadouts/equipment beyond the empty
//! Sorceress default, full animation playback/skill ticks/movement/collision/
//! projection systems, areas with border blending, runtime path-network floor
//! override, UI/widgets/cards/mana, audio, browser fetch/network transport and
//! full browser lifecycle. No tight-gear golden value is clamped or replaced by
//! a colored rectangle.

pub mod capture;
pub mod hud;
pub mod live_scene;
pub mod missiles;
pub mod normal_offer;
pub mod normal_offer_assets;
pub mod normal_offer_pixels;
pub mod normal_offer_text;
pub mod normal_offer_ui;
pub mod placement;
pub mod prepared;
pub mod projectile_material;
pub mod scene;
pub mod visual;

pub mod pack;

pub use capture::{
    CaptureArtifact, CaptureArtifactRoot, CapturePathError, CaptureTemp,
    DEFAULT_CAPTURE_ARTIFACT_ROOT,
};
pub use live_scene::{
    CLASSIC_LIVE_FLOOR_CELLS, CLASSIC_LIVE_FLOOR_RADIUS, CLASSIC_LIVE_PREPARED_PROFILES,
    ClassicHeroMotion, ClassicLiveActiveInfo, ClassicLiveActorInfo, ClassicLiveActorRole,
    ClassicLiveActorVisual, ClassicLiveClipState, ClassicLiveFixtureOpening, ClassicLiveFloor,
    ClassicLiveFrameProvider, ClassicLiveMotionCursor, ClassicLiveMotionQueue,
    ClassicLiveMotionQueueError, ClassicLiveMotionSource, ClassicLiveRuntimeState,
    ClassicLiveRuntimeStatus, ClassicLiveSceneError, ClassicLiveScenePlugin,
    ClassicLiveSceneProfile, ClassicLiveSceneSystems, ClassicLiveStage, ClassicLiveVisualKey,
    DEFAULT_LIVE_MOTION_QUEUE_CAPACITY, MAX_LIVE_ACTORS, MAX_LIVE_CACHED_FRAMES,
    MAX_LIVE_CACHED_PAGES, MAX_LIVE_MOTION_QUEUE_CAPACITY, PreparedClassicLiveScene,
};
pub use placement::{
    ACTOR_Z_BASE, BevyPoint, ClassicCameraConfig, ClassicDepthKey, ClassicFacing,
    DEPTH_Z_PER_WORLD_Y, FLOOR_Z, LOGICAL_VIEWPORT_HEIGHT, LOGICAL_VIEWPORT_HEIGHT_F32,
    LOGICAL_VIEWPORT_WIDTH, LOGICAL_VIEWPORT_WIDTH_F32, LogicalPoint, PlacementError,
    actor_depth_z, classic_facing, gear_frame_center, grid_frame_center, logical_to_bevy_point,
    logical_to_bevy_translation, packed_frame_center, sprite_bevy_translation, tile_center_logical,
};
pub use prepared::{
    ClassicActorReport, ClassicActorRole, ClassicFloorReport, ClassicImageKey, ClassicSceneReport,
    ClassicSpriteRole, MAX_PREPARED_ATLASES, MAX_PREPARED_IMAGE_BYTES, MAX_PREPARED_IMAGES,
    MAX_PREPARED_SPRITES, PreparedAtlas, PreparedClassicScene, PreparedImage, PreparedSprite,
};
pub use scene::{
    CLASSIC_SCENE_WINDOW_TITLE, ClassicCaptureConfig, ClassicScenePlugin, ClassicSceneState,
    ClassicSpriteInfo, actor_role, atlas_layout_from_prepared, classic_camera_translation,
    classic_scene_report, classic_sprite_translation, image_from_rgba8,
};
pub use visual::{
    BoundedLruCache, CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FALLEN1_FOOT, CLASSIC_PROBE_FRAME,
    CLASSIC_PROBE_SORCERESS_FOOT, CLASSIC_PROBE_VARIANT, CLASSIC_PROBE_VISUAL_FALLEN1,
    CLASSIC_PROBE_VISUAL_MAP_VERSION, CLASSIC_PROBE_VISUAL_SORCERESS, ClassicFrameDiagnostics,
    ClassicFrameKey, ClassicPageImage, ClassicResolvedFrame, ClassicResolvedSurface,
    ClassicSceneError, ClassicVisualProfile, FALLEN1_MANIFEST_PATH, GEAR_METADATA_PATH,
    MAX_CACHED_FRAMES, MAX_CACHED_PAGES, PROBE_FLOOR_GRID_RADIUS, PROBE_TERRAIN_AREA,
    SORCERESS_GEAR_MANIFEST_PATH, TERRAIN_MANIFEST_PATH,
};

#[cfg(not(target_arch = "wasm32"))]
pub use pack::prepare_classic_live_scene;
#[cfg(not(target_arch = "wasm32"))]
pub use pack::prepare_classic_probe_scene;
pub use pack::{
    ClassicBrowserPackPhase, ClassicBrowserPackPlan, ClassicBrowserPackScope, ClassicFrameResolver,
    ClassicResolverStats, prepare_classic_live_scene_from_pack,
    prepare_classic_probe_scene_from_pack,
};
