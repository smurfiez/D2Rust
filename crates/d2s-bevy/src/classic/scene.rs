//! Bevy composition for the prepared bounded Classic probe scene.
//!
//! The renderer receives a validated [`PreparedClassicScene`] containing no
//! Bevy writes and no simulation state. On startup it adds the prepared RGBA8
//! images and atlas layouts, spawns one explicit-eye `Camera2d` with a fixed
//! logical `800x600` orthographic projection, then spawns the authored sprite
//! list in prepared order with deterministic depth. Bevy handles are stored
//! only inside this crate's presentation state and are never exposed as game
//! or entity identities.
//!
//! Image construction is explicit: every `Image` uses `Rgba8UnormSrgb` with
//! `ImageSampler::nearest()`. Atlas sprites reference a `TextureAtlas` region
//! on their page image; the tight Sorceress composition is a standalone image
//! sprite. There is no procedural colored-rectangle fallback.
//!
//! An optional native capture driver (enabled only by the desktop
//! `--classic-capture` flag) waits a bounded number of rendered updates, emits
//! `Screenshot::primary_window()` once, records filename/dimensions/raw RGBA
//! SHA-256 on `ScreenshotCaptured`, verifies the bounded output file exists and
//! is non-empty, then requests `AppExit::Success`. It never runs during normal
//! startup or tests unless a capture config is supplied.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use bevy::app::AppExit;
use bevy::asset::RenderAssetUsages;
use bevy::camera::ScalingMode;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::error_handler::{RenderError, RenderErrorHandler, RenderErrorPolicy};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
#[cfg(not(target_arch = "wasm32"))]
use bevy::render::view::window::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy::render::{RenderApp, RenderStartup};

use super::capture::CaptureArtifact;
#[cfg(not(target_arch = "wasm32"))]
use super::capture::CaptureTemp;
use super::placement::{
    ClassicCameraConfig, ClassicDepthKey, LOGICAL_VIEWPORT_HEIGHT_F32, LOGICAL_VIEWPORT_WIDTH_F32,
    LogicalPoint, logical_to_bevy_translation, sprite_bevy_translation,
};
use super::prepared::{
    ClassicActorRole, ClassicImageKey, ClassicSceneReport, ClassicSpriteRole, PreparedAtlas,
    PreparedClassicScene, PreparedSprite,
};
use super::visual::ClassicSceneError;

/// Window title for the bounded native Classic visual probe scene.
pub const CLASSIC_SCENE_WINDOW_TITLE: &str = "D2Rust - Classic 2D scene probe (not simulation)";

/// A sprite spawned by the prepared scene; carries only presentation metadata.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ClassicSpriteInfo {
    pub role: ClassicSpriteRole,
    pub image_key: ClassicImageKey,
    pub atlas_region: Option<usize>,
    pub foot_logical: LogicalPoint,
    pub center_offset: LogicalPoint,
    pub logical_center: LogicalPoint,
    pub depth_key: ClassicDepthKey,
}

/// Presentation-only state of assets/spawns created by the Classic scene
/// plugin. Bevy handles live only here and are never used as game ids.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct ClassicSceneState {
    pub loaded: bool,
    pub image_count: usize,
    pub atlas_count: usize,
    pub sprite_count: usize,
    pub camera_spawned: bool,
    pub floor_sprite_count: usize,
    pub actor_sprite_count: usize,
}

#[derive(Resource)]
struct PreparedClassicSceneResource(PreparedClassicScene);

#[derive(Resource, Default)]
struct ClassicRenderHandles {
    images: BTreeMap<ClassicImageKey, Handle<Image>>,
    atlases: BTreeMap<ClassicImageKey, Handle<TextureAtlasLayout>>,
}

/// Optional bounded native screenshot capture configuration.
///
/// Construction requires a guard-created [`CaptureArtifact`] from
/// [`super::capture::CaptureArtifactRoot`]; there is no path-only constructor,
/// so library callers cannot bypass capture confinement. Capture is only
/// enabled when a host explicitly supplies this config; without it the plugin
/// performs no filesystem writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassicCaptureConfig {
    artifact: CaptureArtifact,
    after_frames: u32,
    exit_on_capture: bool,
}

impl ClassicCaptureConfig {
    /// Default bounded wait (rendered update count) before requesting capture.
    pub const DEFAULT_AFTER_FRAMES: u32 = 4;
    /// Maximum bounded wait before capture is requested.
    pub const MAX_AFTER_FRAMES: u32 = 120;

    /// Wrap a validated artifact destination. The artifact can only be
    /// obtained from `CaptureArtifactRoot::artifact`.
    pub fn new(artifact: CaptureArtifact) -> Self {
        Self {
            artifact,
            after_frames: Self::DEFAULT_AFTER_FRAMES,
            exit_on_capture: true,
        }
    }

    pub fn with_after_frames(mut self, after_frames: u32) -> Result<Self, ClassicSceneError> {
        if after_frames == 0 || after_frames > Self::MAX_AFTER_FRAMES {
            return Err(ClassicSceneError::InvalidCapturePath {
                reason: format!(
                    "capture after_frames {after_frames} is outside 1..={}",
                    Self::MAX_AFTER_FRAMES
                ),
            });
        }
        self.after_frames = after_frames;
        Ok(self)
    }

    pub fn artifact(&self) -> &CaptureArtifact {
        &self.artifact
    }

    pub fn after_frames(&self) -> u32 {
        self.after_frames
    }

    pub fn exit_on_capture(&self) -> bool {
        self.exit_on_capture
    }

    /// Validate capture configuration bounds (the artifact is already
    /// validated by construction).
    pub fn validate(&self) -> Result<(), ClassicSceneError> {
        if self.after_frames == 0 || self.after_frames > Self::MAX_AFTER_FRAMES {
            return Err(ClassicSceneError::InvalidCapturePath {
                reason: format!(
                    "capture after_frames {} is outside 1..={}",
                    self.after_frames,
                    Self::MAX_AFTER_FRAMES
                ),
            });
        }
        Ok(())
    }
}

/// Host-visible startup readiness hooks, installed as an optional Bevy
/// resource (for example by a web host before running the app).
///
/// When present, [`ClassicHostReadinessPlugin`]'s update system reports
/// readiness only after:
///
/// 1. the Bevy renderer resources exist in the main world
///    ([`RenderDevice`] and [`RenderAdapterInfo`], inserted by
///    `RenderPlugin::finish` only once asynchronous renderer creation has
///    completed with a real adapter/device), and
/// 2. when `require_classic_scene` is set, the Classic scene `Startup` system
///    has spawned the camera and every prepared sprite
///    ([`ClassicSceneState::loaded`], `camera_spawned`, `sprite_count > 0`).
///
/// It also reports a failure when Bevy writes an error [`AppExit`] before
/// or after readiness. The system observes the normal Bevy update pipeline;
/// when no [`ClassicHostHooks`] resource is installed it calls no host
/// callbacks, though the plugin still registers its readiness state and the
/// host-aware render-error handler. Native `App::run()` still blocks until
/// exit as before.
#[derive(Resource)]
pub struct ClassicHostHooks {
    require_classic_scene: bool,
    on_ready: Box<dyn Fn() + Send + Sync>,
    on_failure: Box<dyn Fn(&str) + Send + Sync>,
}

impl ClassicHostHooks {
    /// Wrap host callbacks. `on_ready` is invoked at most once, after the
    /// readiness gate passes. `on_failure` is called at most once for the
    /// app's lifetime (the failure state is latched), with a short bounded
    /// reason when Bevy reports an error exit before readiness, when a
    /// post-ready invalidation occurs (renderer resources/device/scene
    /// unavailable), or when the renderer reports a render error.
    pub fn new(
        require_classic_scene: bool,
        on_ready: impl Fn() + Send + Sync + 'static,
        on_failure: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            require_classic_scene,
            on_ready: Box::new(on_ready),
            on_failure: Box::new(on_failure),
        }
    }
}

/// Internal latch for [`ClassicHostReadinessPlugin`].
#[derive(Resource, Default)]
struct ClassicHostSignalState {
    ready_reported: bool,
    failed: bool,
    /// RenderStartup revision the readiness report was issued for.
    ready_revision: u64,
    /// Whether the Classic scene was loaded when readiness was reported.
    ready_scene_loaded: bool,
}

/// Per-app GPU startup latch inserted into the main world by
/// [`ClassicHostReadinessPlugin`]. It becomes `true` only when this app's
/// render world runs Bevy's `RenderStartup` schedule, which happens after the
/// asynchronous `RenderDevice` has been acquired and unpacked into both
/// worlds and `RenderState` transitions from `Initializing` to `Ready`.
#[derive(Resource, Clone, Default)]
pub struct ClassicGpuStartupState {
    ran: Arc<AtomicBool>,
    /// Monotonic per-app render startup revision. Every time this app's
    /// render world acquires a new `RenderDevice` and runs `RenderStartup`,
    /// the revision increments, so readiness is tied to a specific device
    /// initialization rather than a permanent boolean.
    revision: Arc<AtomicU64>,
}

impl ClassicGpuStartupState {
    /// Whether this app's render world has completed `RenderStartup`.
    pub fn ran(&self) -> bool {
        self.ran.load(Ordering::SeqCst)
    }

    /// Render startup revision (0 before the first `RenderStartup` run).
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    fn mark_ran_for_test(&self) {
        self.ran.store(true, Ordering::SeqCst);
        self.revision.fetch_add(1, Ordering::SeqCst);
    }
}

/// Render-world resource holding the per-app latch; a `RenderStartup` system
/// bumps the latch/revision once the real GPU resources for this app exist.
#[derive(Resource)]
struct ClassicGpuStartupMarker {
    ran: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
}

fn mark_classic_gpu_startup(marker: Res<ClassicGpuStartupMarker>) {
    marker.ran.store(true, Ordering::SeqCst);
    marker.revision.fetch_add(1, Ordering::SeqCst);
}

/// Pure readiness decision used by [`classic_host_signal_system`]: readiness
/// requires real GPU resources and completed render startup, plus a loaded
/// Classic scene when requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicHostReadiness {
    Pending,
    Ready,
}

pub fn classic_host_readiness(
    renderer_resources_ready: bool,
    gpu_startup_ran: bool,
    require_classic_scene: bool,
    classic_scene_loaded: bool,
) -> ClassicHostReadiness {
    if renderer_resources_ready
        && gpu_startup_ran
        && (!require_classic_scene || classic_scene_loaded)
    {
        ClassicHostReadiness::Ready
    } else {
        ClassicHostReadiness::Pending
    }
}

/// Pure post-ready invalidation decision: once readiness has been reported for
/// a render-startup revision and loaded scene, the report is stale if a new
/// device/render startup replaced the revision, renderer resources vanished,
/// or the previously loaded Classic scene became unavailable.
pub fn classic_host_post_ready_invalidated(
    device_replaced: bool,
    renderer_missing: bool,
    require_classic_scene: bool,
    ready_scene_loaded: bool,
    classic_scene_loaded: bool,
) -> bool {
    device_replaced
        || renderer_missing
        || (require_classic_scene && ready_scene_loaded && !classic_scene_loaded)
}

/// Outer renderer error handler installed by [`ClassicHostReadinessPlugin`].
///
/// `RenderPlugin` installs Bevy's built-in default handler (which logs the
/// error, writes an error [`AppExit`] and stops rendering) during plugin
/// initialization, and a host may install its own handler before this plugin
/// runs. Rather than guessing which handler was there, the plugin captures the
/// previously installed handler into [`ClassicRenderErrorDelegate`] and always
/// installs this outer handler, which:
///
/// 1. notifies the host failure hook at most once (latched on
///    [`ClassicHostSignalState`]) so a post-ready renderer error always updates
///    the visible page state, and
/// 2. delegates the policy decision to the previously installed handler
///    (Bevy's default when only `RenderPlugin` ran, or the host's handler),
///    falling back to Bevy's default policy if none was installed.
fn classic_render_error_handler(
    error: &RenderError,
    main_world: &mut World,
    render_world: &mut World,
) -> RenderErrorPolicy {
    // Latch the direct notification on the shared host signal state so a
    // handler re-polled while `RenderState::Errored` persists (for example
    // under repeated manual stepping) does not call `on_failure` again. The
    // same latch gates the `AppExit` path in `classic_host_signal_system`.
    let already_failed = main_world
        .get_resource::<ClassicHostSignalState>()
        .is_some_and(|state| state.failed);
    if !already_failed {
        if let Some(mut state) = main_world.get_resource_mut::<ClassicHostSignalState>() {
            state.failed = true;
        }
        if let Some(hooks) = main_world.get_resource::<ClassicHostHooks>() {
            let reason = format!("renderer error {:?}", error.ty);
            (hooks.on_failure)(&reason);
        }
    }
    let delegate = main_world
        .get_resource::<ClassicRenderErrorDelegate>()
        .and_then(|delegate| delegate.0.as_ref().map(|handler| handler.0));
    match delegate {
        Some(handler) => handler(error, main_world, render_world),
        None => {
            // Same behavior as Bevy's default handler.
            bevy::log::error!("Quitting the application due to {:?} RenderError", error.ty);
            main_world.write_message(AppExit::error());
            RenderErrorPolicy::StopRendering
        }
    }
}

/// Snapshot of the handler that was installed before this plugin wrapped it
/// (Bevy's default handler from `RenderPlugin`, or a host-provided handler).
#[derive(Resource, Default)]
struct ClassicRenderErrorDelegate(Option<RenderErrorHandler>);

/// Plugin that runs the host readiness gate in the normal `Update` schedule.
/// Add it to the app (after inserting [`ClassicHostHooks`] when a callback is
/// wanted); both the classic probe app and the demonstration shell may use it.
#[derive(Default)]
pub struct ClassicHostReadinessPlugin;

impl Plugin for ClassicHostReadinessPlugin {
    fn build(&self, app: &mut App) {
        let gpu_startup = ClassicGpuStartupState::default();
        // Wrap whatever handler is currently installed (Bevy's default from
        // `RenderPlugin`, or a host-provided handler) instead of replacing it,
        // so a host handler and Bevy's default logging/AppExit are preserved.
        let previous = app.world_mut().remove_resource::<RenderErrorHandler>();
        app.insert_resource(ClassicRenderErrorDelegate(previous));
        app.insert_resource(RenderErrorHandler(classic_render_error_handler));
        app.insert_resource(gpu_startup.clone())
            .init_resource::<ClassicHostSignalState>()
            // Observe readiness in Update and also in Last so an error
            // AppExit written later in the same tick (for example in
            // PostUpdate) is caught before the winit runner evaluates
            // should_exit() and exits.
            .add_systems(Update, classic_host_signal_system)
            .add_systems(Last, classic_host_signal_system);
        // Late in plugin registration: require this app's render world to run
        // its RenderStartup schedule before readiness can be signalled. The
        // latch is per app instance, so a second app in the same process can
        // never observe the first app's startup.
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.insert_resource(ClassicGpuStartupMarker {
                ran: gpu_startup.ran.clone(),
                revision: gpu_startup.revision.clone(),
            });
            render_app.add_systems(RenderStartup, mark_classic_gpu_startup);
        }
    }
}

fn classic_host_signal_system(
    hooks: Option<Res<ClassicHostHooks>>,
    mut signal_state: ResMut<ClassicHostSignalState>,
    gpu_startup: Option<Res<ClassicGpuStartupState>>,
    scene_state: Option<Res<ClassicSceneState>>,
    render_device: Option<Res<RenderDevice>>,
    adapter_info: Option<Res<RenderAdapterInfo>>,
    mut exits: MessageReader<AppExit>,
) {
    let Some(hooks) = hooks else {
        return;
    };
    // Drain exit messages every update so post-ready failures are observed.
    let error_exit = exits.read().any(|exit| exit.is_error());
    if signal_state.failed {
        return;
    }
    if error_exit {
        signal_state.failed = true;
        if signal_state.ready_reported {
            (hooks.on_failure)("Bevy application exited with an error after startup readiness");
        } else {
            (hooks.on_failure)("Bevy application exited with an error before startup readiness");
        }
        return;
    }
    let renderer_resources_ready = render_device.is_some() && adapter_info.is_some();
    let classic_scene_loaded = scene_state
        .as_deref()
        .is_some_and(|state| state.loaded && state.camera_spawned && state.sprite_count > 0);
    let gpu_startup_revision = gpu_startup
        .as_deref()
        .map(ClassicGpuStartupState::revision)
        .unwrap_or(0);
    if !signal_state.ready_reported {
        if classic_host_readiness(
            renderer_resources_ready,
            gpu_startup_revision > 0,
            hooks.require_classic_scene,
            classic_scene_loaded,
        ) == ClassicHostReadiness::Ready
        {
            signal_state.ready_reported = true;
            signal_state.ready_revision = gpu_startup_revision;
            signal_state.ready_scene_loaded = classic_scene_loaded;
            (hooks.on_ready)();
        }
        return;
    }
    // Post-ready invalidation (observed through `MessageReader<AppExit>`):
    // the readiness report is tied to the render startup revision and loaded
    // scene it was issued for. A new RenderStartup
    // (new device), missing renderer resources, or an unloaded scene means the
    // earlier ready state is stale and must be reported as a failure.
    let device_replaced = gpu_startup_revision != signal_state.ready_revision;
    let renderer_missing = !renderer_resources_ready;
    let scene_invalidated = classic_host_post_ready_invalidated(
        device_replaced,
        renderer_missing,
        hooks.require_classic_scene,
        signal_state.ready_scene_loaded,
        classic_scene_loaded,
    );
    if scene_invalidated {
        signal_state.failed = true;
        (hooks.on_failure)(
            "renderer device or Classic scene became unavailable after startup readiness",
        );
    }
}

/// Renderer-local Classic probe plugin for one prepared scene.
#[derive(Debug, Clone)]
pub struct ClassicScenePlugin {
    prepared: PreparedClassicScene,
    capture: Option<ClassicCaptureConfig>,
}

impl ClassicScenePlugin {
    /// Construct the plugin after validating the prepared scene and capture
    /// configuration. Invalid input is a typed error, never a partial scene.
    pub fn new(
        prepared: PreparedClassicScene,
        capture: Option<ClassicCaptureConfig>,
    ) -> Result<Self, ClassicSceneError> {
        prepared.validate()?;
        if let Some(config) = &capture {
            config.validate()?;
        }
        Ok(Self { prepared, capture })
    }

    pub fn prepared(&self) -> &PreparedClassicScene {
        &self.prepared
    }
}

impl Plugin for ClassicScenePlugin {
    fn build(&self, app: &mut App) {
        #[cfg(target_arch = "wasm32")]
        let _ = &self.capture;
        app.insert_resource(ClearColor(crate::CLEAR_COLOR))
            .insert_resource(PreparedClassicSceneResource(self.prepared.clone()))
            .init_resource::<ClassicRenderHandles>()
            .init_resource::<ClassicSceneState>()
            .add_systems(Startup, spawn_prepared_classic_scene);

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(config) = &self.capture {
            app.insert_resource(ClassicCaptureRuntime::new(config.clone()))
                .add_systems(
                    Update,
                    (drive_classic_capture, finish_classic_capture).chain(),
                );
        }
    }
}

/// Build a Bevy `Image` for a prepared RGBA8 buffer using the pinned 2D
/// profile: `TextureFormat::Rgba8UnormSrgb`, 2D single-layer, explicit
/// `ImageSampler::nearest()`.
pub fn image_from_rgba8(
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
) -> Result<Image, ClassicSceneError> {
    if width == 0 || height == 0 {
        return Err(ClassicSceneError::InvalidPreparedScene {
            reason: "image width and height must be non-zero".to_string(),
        });
    }
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
            reason: "image byte size overflowed".to_string(),
        })?;
    if expected != rgba8.len() as u64 {
        return Err(ClassicSceneError::InvalidPreparedScene {
            reason: format!(
                "image buffer is {} bytes, expected {expected} for {width}x{height} RGBA8",
                rgba8.len()
            ),
        });
    }
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba8,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    Ok(image)
}

/// Build a Bevy `TextureAtlasLayout` from a prepared atlas page.
pub fn atlas_layout_from_prepared(atlas: &PreparedAtlas) -> TextureAtlasLayout {
    let textures = atlas
        .rects
        .iter()
        .map(|rect| bevy::math::URect {
            min: UVec2::new(rect.x, rect.y),
            max: UVec2::new(rect.x + rect.width, rect.y + rect.height),
        })
        .collect();
    TextureAtlasLayout {
        size: UVec2::new(atlas.page_width, atlas.page_height),
        textures,
    }
}

fn spawn_prepared_classic_scene(
    mut commands: Commands,
    prepared: Res<PreparedClassicSceneResource>,
    mut images: ResMut<Assets<Image>>,
    mut atlases: ResMut<Assets<TextureAtlasLayout>>,
    mut handles: ResMut<ClassicRenderHandles>,
    mut state: ResMut<ClassicSceneState>,
) {
    if state.loaded {
        return;
    }
    let scene = &prepared.0;
    if let Err(error) = scene.validate() {
        error!("classic scene validation failed before spawn: {error}");
        return;
    }

    for prepared_image in &scene.images {
        let Ok(image) = image_from_rgba8(
            prepared_image.width,
            prepared_image.height,
            prepared_image.rgba8.clone(),
        ) else {
            error!("classic scene image preparation failed");
            return;
        };
        let handle = images.add(image);
        handles.images.insert(prepared_image.key.clone(), handle);
    }

    for prepared_atlas in &scene.atlases {
        let handle = atlases.add(atlas_layout_from_prepared(prepared_atlas));
        handles
            .atlases
            .insert(prepared_atlas.page_key.clone(), handle);
    }

    match camera_bundle(scene.camera) {
        Ok((camera, projection, transform)) => {
            commands.spawn((camera, projection, transform));
            state.camera_spawned = true;
        }
        Err(error) => {
            error!("classic scene camera placement failed: {error}");
            return;
        }
    }

    let mut spawned = 0usize;
    for sprite in &scene.sprites {
        let Some(image_handle) = handles.images.get(&sprite.image_key) else {
            error!("classic scene sprite references an image that was not added");
            return;
        };
        let Ok(translation) =
            sprite_bevy_translation(sprite.foot_logical, sprite.center_offset, sprite.z)
        else {
            error!("classic scene sprite placement failed");
            return;
        };
        let mut component = match sprite.atlas_region {
            Some(region) => {
                let Some(atlas_handle) = handles.atlases.get(&sprite.image_key) else {
                    error!("classic scene sprite references a missing atlas");
                    return;
                };
                Sprite::from_atlas_image(
                    image_handle.clone(),
                    TextureAtlas {
                        layout: atlas_handle.clone(),
                        index: region,
                    },
                )
            }
            None => Sprite::from_image(image_handle.clone()),
        };
        component.color = Color::WHITE;
        commands.spawn((
            component,
            Transform::from_xyz(translation[0], translation[1], translation[2]),
            ClassicSpriteInfo {
                role: sprite.role,
                image_key: sprite.image_key.clone(),
                atlas_region: sprite.atlas_region,
                foot_logical: sprite.foot_logical,
                center_offset: sprite.center_offset,
                logical_center: sprite.logical_center,
                depth_key: sprite.depth_key,
            },
        ));
        spawned += 1;
        match sprite.role {
            ClassicSpriteRole::FloorTile { .. } => state.floor_sprite_count += 1,
            ClassicSpriteRole::Actor(_) => state.actor_sprite_count += 1,
        }
    }

    state.loaded = true;
    state.image_count = scene.images.len();
    state.atlas_count = scene.atlases.len();
    state.sprite_count = spawned;
    let report = &scene.report;
    for line in report.summary_lines() {
        info!("{line}");
    }
}

fn camera_bundle(
    camera: ClassicCameraConfig,
) -> Result<(Camera2d, Projection, Transform), ClassicSceneError> {
    let translation = camera.camera_bevy_translation()?;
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
    Ok((
        Camera2d,
        Projection::Orthographic(projection),
        Transform::from_xyz(translation[0], translation[1], translation[2]),
    ))
}

/// Classic probe camera transform for external diagnostics/tests.
pub fn classic_camera_translation(
    camera: ClassicCameraConfig,
) -> Result<[f32; 3], ClassicSceneError> {
    Ok(camera.camera_bevy_translation()?)
}

/// Classic probe sprite transform for a prepared sprite, via the pure
/// placement functions (kept public for exact transform tests).
pub fn classic_sprite_translation(sprite: &PreparedSprite) -> Result<[f32; 3], ClassicSceneError> {
    let _ = logical_to_bevy_translation(sprite.logical_center, sprite.z)?;
    Ok(sprite_bevy_translation(
        sprite.foot_logical,
        sprite.center_offset,
        sprite.z,
    )?)
}

/// Report accessor for hosts/tests that want the bounded evidence summary.
pub fn classic_scene_report(prepared: &PreparedClassicScene) -> &ClassicSceneReport {
    &prepared.report
}

/// Actor role helper for tests: identify the two calibration actors in a
/// prepared sprite list without using Bevy entity ids.
pub fn actor_role(role: ClassicSpriteRole) -> Option<ClassicActorRole> {
    match role {
        ClassicSpriteRole::Actor(actor) => Some(actor),
        ClassicSpriteRole::FloorTile { .. } => None,
    }
}

// --- Native-only bounded screenshot capture driver -------------------------

#[cfg(not(target_arch = "wasm32"))]
const MAX_CAPTURE_WAIT_UPDATES: u32 = 600;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource)]
struct ClassicCaptureRuntime {
    config: ClassicCaptureConfig,
    updates_seen: u32,
    requested: bool,
    captured: bool,
    temp: Option<CaptureTemp>,
    captured_width: u32,
    captured_height: u32,
    captured_bytes: usize,
    captured_sha256: String,
    captured_format: String,
    wait_updates: u32,
    finished: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl ClassicCaptureRuntime {
    fn new(config: ClassicCaptureConfig) -> Self {
        Self {
            config,
            updates_seen: 0,
            requested: false,
            captured: false,
            temp: None,
            captured_width: 0,
            captured_height: 0,
            captured_bytes: 0,
            captured_sha256: String::new(),
            captured_format: String::new(),
            wait_updates: 0,
            finished: false,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn drive_classic_capture(
    mut commands: Commands,
    mut runtime: ResMut<ClassicCaptureRuntime>,
    state: Res<ClassicSceneState>,
    mut exit: MessageWriter<AppExit>,
) {
    if runtime.requested || runtime.finished || !state.loaded {
        return;
    }
    runtime.updates_seen = runtime.updates_seen.saturating_add(1);
    if runtime.updates_seen < runtime.config.after_frames {
        return;
    }
    runtime.requested = true;
    let artifact = runtime.config.artifact().clone();
    match artifact.prepare() {
        Ok(temp) => {
            let temp_path = temp.path().to_path_buf();
            runtime.temp = Some(temp);
            info!(
                "[classic-capture] request temp={} destination={} after_updates={} images={} atlases={} sprites={}",
                temp_path.display(),
                artifact.path().display(),
                runtime.updates_seen,
                state.image_count,
                state.atlas_count,
                state.sprite_count
            );
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(temp_path))
                .observe(on_classic_capture_captured);
        }
        Err(error) => {
            runtime.finished = true;
            error!(
                "[classic-capture] FAILED guard destination={} error={error}",
                artifact.path().display()
            );
            if runtime.config.exit_on_capture {
                exit.write(AppExit::error());
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn on_classic_capture_captured(
    captured: On<ScreenshotCaptured>,
    mut runtime: ResMut<ClassicCaptureRuntime>,
) {
    let image = &captured.image;
    let size = image.size();
    let data = image.data.as_deref().unwrap_or(&[]);
    let hash = d2s_classic_assets::to_hex(&d2s_classic_assets::sha256_bytes(data));
    let format = format!("{:?}", image.texture_descriptor.format);
    runtime.captured = true;
    runtime.captured_width = size.x;
    runtime.captured_height = size.y;
    runtime.captured_bytes = data.len();
    runtime.captured_sha256 = hash.clone();
    runtime.captured_format = format.clone();
    info!(
        "[classic-capture] captured temp={} destination={} width={} height={} raw_bytes={} format={} raw_bytes_sha256={}",
        runtime
            .temp
            .as_ref()
            .map(|temp| temp.path().display().to_string())
            .unwrap_or_default(),
        runtime.config.artifact().path().display(),
        size.x,
        size.y,
        data.len(),
        format,
        hash
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn finish_classic_capture(
    mut runtime: ResMut<ClassicCaptureRuntime>,
    mut exit: MessageWriter<AppExit>,
) {
    if runtime.finished {
        return;
    }
    if runtime.captured {
        runtime.finished = true;
        let destination = runtime.config.artifact().path().to_path_buf();
        let Some(temp) = runtime.temp.take() else {
            error!(
                "[classic-capture] FAILED missing guarded temp for destination={}",
                destination.display()
            );
            if runtime.config.exit_on_capture {
                exit.write(AppExit::error());
            }
            return;
        };
        match temp.finalize() {
            Ok(()) => match std::fs::read(&destination) {
                Ok(bytes) if !bytes.is_empty() => {
                    let file_sha256 =
                        d2s_classic_assets::to_hex(&d2s_classic_assets::sha256_bytes(&bytes));
                    info!(
                        "[classic-capture] complete path={} file_bytes={} file_sha256={} width={} height={} raw_bytes={} format={} raw_bytes_sha256={}",
                        destination.display(),
                        bytes.len(),
                        file_sha256,
                        runtime.captured_width,
                        runtime.captured_height,
                        runtime.captured_bytes,
                        runtime.captured_format,
                        runtime.captured_sha256
                    );
                    if runtime.config.exit_on_capture {
                        exit.write(AppExit::Success);
                    }
                }
                _ => {
                    error!(
                        "[classic-capture] FAILED destination missing or empty after rename path={}",
                        destination.display()
                    );
                    if runtime.config.exit_on_capture {
                        exit.write(AppExit::error());
                    }
                }
            },
            Err(error) => {
                error!(
                    "[classic-capture] FAILED finalize destination={} error={error}",
                    destination.display()
                );
                if runtime.config.exit_on_capture {
                    exit.write(AppExit::error());
                }
            }
        }
        return;
    }
    if runtime.requested {
        runtime.wait_updates = runtime.wait_updates.saturating_add(1);
        if runtime.wait_updates >= MAX_CAPTURE_WAIT_UPDATES {
            runtime.finished = true;
            // Drop any self-created guarded temp; never touch destinations.
            runtime.temp = None;
            error!(
                "[classic-capture] FAILED timeout waiting for ScreenshotCaptured destination={}",
                runtime.config.artifact().path().display()
            );
            if runtime.config.exit_on_capture {
                exit.write(AppExit::error());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic::placement::{
        ACTOR_Z_BASE, FLOOR_Z, LOGICAL_VIEWPORT_HEIGHT, LOGICAL_VIEWPORT_WIDTH,
    };
    use crate::classic::prepared::{
        ClassicActorReport, ClassicFloorReport, ClassicImageKey, ClassicSceneReport,
        ClassicSpriteRole, MAX_PREPARED_IMAGE_BYTES, PreparedAtlas, PreparedImage, PreparedSprite,
    };
    use crate::classic::visual::{
        CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FALLEN1_FOOT, CLASSIC_PROBE_FRAME,
        CLASSIC_PROBE_SORCERESS_FOOT, CLASSIC_PROBE_VARIANT, CLASSIC_PROBE_VISUAL_FALLEN1,
        CLASSIC_PROBE_VISUAL_MAP_VERSION, CLASSIC_PROBE_VISUAL_SORCERESS, ClassicFrameKey,
        PROBE_FLOOR_GRID_RADIUS, PROBE_TERRAIN_AREA,
    };
    use bevy::ecs::system::RunSystemOnce;
    use d2s_classic_assets::geometry::URect;
    use d2s_classic_assets::path::AssetRelPath;

    fn test_scene() -> PreparedClassicScene {
        let page_path = AssetRelPath::parse("tiles/test.png").unwrap();
        let page_key = ClassicImageKey::Page {
            path: page_path.clone(),
        };
        let gear_key = ClassicImageKey::ActorImage {
            frame: ClassicFrameKey::new(
                CLASSIC_PROBE_VISUAL_SORCERESS,
                CLASSIC_PROBE_VARIANT,
                CLASSIC_PROBE_DOWN_DIRECTION,
                CLASSIC_PROBE_FRAME,
            ),
        };
        let fallen_key = ClassicImageKey::ActorImage {
            frame: ClassicFrameKey::new(
                CLASSIC_PROBE_VISUAL_FALLEN1,
                CLASSIC_PROBE_VARIANT,
                CLASSIC_PROBE_DOWN_DIRECTION,
                CLASSIC_PROBE_FRAME,
            ),
        };
        let gear_offset = LogicalPoint::new(-13.0, -32.0);
        let fallen_offset = LogicalPoint::new(-1.0, -23.5);
        let tile_center = LogicalPoint::new(0.0, 0.0);
        let tile_depth = ClassicDepthKey::new(tile_center.y, 0).unwrap();
        let gear_center = CLASSIC_PROBE_SORCERESS_FOOT
            .checked_add(gear_offset)
            .unwrap();
        let fallen_center = CLASSIC_PROBE_FALLEN1_FOOT
            .checked_add(fallen_offset)
            .unwrap();
        PreparedClassicScene {
            camera: ClassicCameraConfig::classic_probe(),
            images: vec![
                PreparedImage {
                    key: gear_key.clone(),
                    width: 1,
                    height: 1,
                    rgba8: vec![1, 2, 3, 255],
                },
                PreparedImage {
                    key: fallen_key.clone(),
                    width: 1,
                    height: 1,
                    rgba8: vec![4, 5, 6, 255],
                },
                PreparedImage {
                    key: page_key.clone(),
                    width: 2,
                    height: 1,
                    rgba8: vec![7, 8, 9, 255, 10, 11, 12, 255],
                },
            ],
            atlases: vec![PreparedAtlas {
                page_key: page_key.clone(),
                page_width: 2,
                page_height: 1,
                rects: vec![URect::new(0, 0, 1, 1)],
            }],
            sprites: vec![
                PreparedSprite {
                    role: ClassicSpriteRole::FloorTile {
                        tx: 1,
                        ty: 0,
                        tile_index: 0,
                    },
                    image_key: page_key.clone(),
                    atlas_region: Some(0),
                    visible_size: [1.0, 1.0],
                    foot_logical: tile_center,
                    center_offset: LogicalPoint::ORIGIN,
                    logical_center: tile_center,
                    z: FLOOR_Z,
                    depth_key: tile_depth,
                },
                PreparedSprite {
                    role: ClassicSpriteRole::Actor(ClassicActorRole::RootCalibrationSorceress),
                    image_key: gear_key,
                    atlas_region: None,
                    visible_size: [1.0, 1.0],
                    foot_logical: CLASSIC_PROBE_SORCERESS_FOOT,
                    center_offset: gear_offset,
                    logical_center: gear_center,
                    z: ACTOR_Z_BASE,
                    depth_key: ClassicDepthKey::new(CLASSIC_PROBE_SORCERESS_FOOT.y, 1).unwrap(),
                },
                PreparedSprite {
                    role: ClassicSpriteRole::Actor(ClassicActorRole::CalibrationFallen1),
                    image_key: fallen_key,
                    atlas_region: None,
                    visible_size: [1.0, 1.0],
                    foot_logical: CLASSIC_PROBE_FALLEN1_FOOT,
                    center_offset: fallen_offset,
                    logical_center: fallen_center,
                    z: crate::classic::placement::actor_depth_z(CLASSIC_PROBE_FALLEN1_FOOT.y)
                        .unwrap(),
                    depth_key: ClassicDepthKey::new(CLASSIC_PROBE_FALLEN1_FOOT.y, 2).unwrap(),
                },
            ],
            report: ClassicSceneReport {
                map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
                pack_build: "unit-test".to_string(),
                sorceress: ClassicActorReport {
                    role: ClassicActorRole::RootCalibrationSorceress,
                    visual: CLASSIC_PROBE_VISUAL_SORCERESS,
                    variant: CLASSIC_PROBE_VARIANT,
                    direction: CLASSIC_PROBE_DOWN_DIRECTION,
                    frame: CLASSIC_PROBE_FRAME,
                    width: 1,
                    height: 1,
                    center_offset: gear_offset,
                    fps: 12.5,
                    bounds_xy: Some((-40, -68)),
                    opaque_pixels: Some(1),
                    source_rect: None,
                    trim: None,
                    frame_box: None,
                    sha256: "aa".to_string(),
                },
                fallen1: ClassicActorReport {
                    role: ClassicActorRole::CalibrationFallen1,
                    visual: CLASSIC_PROBE_VISUAL_FALLEN1,
                    variant: CLASSIC_PROBE_VARIANT,
                    direction: CLASSIC_PROBE_DOWN_DIRECTION,
                    frame: CLASSIC_PROBE_FRAME,
                    width: 1,
                    height: 1,
                    center_offset: fallen_offset,
                    fps: 25.0,
                    bounds_xy: None,
                    opaque_pixels: None,
                    source_rect: None,
                    trim: None,
                    frame_box: None,
                    sha256: "bb".to_string(),
                },
                floor: ClassicFloorReport {
                    area: PROBE_TERRAIN_AREA.to_string(),
                    atlas_path: page_path,
                    atlas_width: 2,
                    atlas_height: 1,
                    grid_radius: PROBE_FLOOR_GRID_RADIUS,
                    cell_count: 1,
                    distinct_tile_indices: 1,
                    distinct_source_rects: 1,
                },
                image_count: 3,
                image_bytes: 4 + 4 + 8,
                atlas_count: 1,
                sprite_count: 3,
            },
        }
    }

    fn headless_app(scene: PreparedClassicScene) -> App {
        let plugin = ClassicScenePlugin::new(scene, None).expect("valid scene plugin");
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(Assets::<Image>::default());
        app.insert_resource(Assets::<TextureAtlasLayout>::default());
        app.add_plugins(plugin);
        app
    }

    #[test]
    fn host_readiness_gate_requires_renderer_and_loaded_classic_scene() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Renderer resources alone are not enough: RenderStartup must have run.
        assert_eq!(
            classic_host_readiness(true, false, false, false),
            ClassicHostReadiness::Pending
        );
        assert_eq!(
            classic_host_readiness(true, false, true, true),
            ClassicHostReadiness::Pending
        );
        assert_eq!(
            classic_host_readiness(false, true, false, false),
            ClassicHostReadiness::Pending
        );
        assert_eq!(
            classic_host_readiness(true, true, false, false),
            ClassicHostReadiness::Ready
        );
        assert_eq!(
            classic_host_readiness(true, true, true, false),
            ClassicHostReadiness::Pending
        );
        assert_eq!(
            classic_host_readiness(true, true, true, true),
            ClassicHostReadiness::Ready
        );
        // Post-ready invalidation decision.
        assert!(classic_host_post_ready_invalidated(
            true, false, false, false, false
        ));
        assert!(classic_host_post_ready_invalidated(
            false, true, false, false, false
        ));
        assert!(classic_host_post_ready_invalidated(
            false, false, true, true, false
        ));
        assert!(!classic_host_post_ready_invalidated(
            false, false, true, true, true
        ));
        assert!(!classic_host_post_ready_invalidated(
            false, false, true, false, false
        ));
        assert!(!classic_host_post_ready_invalidated(
            false, false, false, true, false
        ));

        // A headless world without RenderDevice/RenderAdapterInfo must never
        // signal readiness even when the Classic scene loaded, and the signal
        // is latched at most once.
        let ready_calls = Arc::new(AtomicUsize::new(0));
        let failure_calls = Arc::new(AtomicUsize::new(0));
        let ready_counter = ready_calls.clone();
        let failure_counter = failure_calls.clone();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(ClassicHostHooks::new(
            true,
            move || {
                ready_counter.fetch_add(1, Ordering::SeqCst);
            },
            move |_reason| {
                failure_counter.fetch_add(1, Ordering::SeqCst);
            },
        ));
        app.add_plugins(ClassicHostReadinessPlugin);
        assert!(
            !app.world().resource::<ClassicGpuStartupState>().ran(),
            "fresh plugin state must not be ready"
        );
        app.update();
        app.update();
        assert_eq!(ready_calls.load(Ordering::SeqCst), 0);
        assert_eq!(failure_calls.load(Ordering::SeqCst), 0);
        // Even with a fully loaded Classic scene state, headless startup must
        // not report readiness without the renderer resources/latch.
        app.insert_resource(ClassicSceneState {
            loaded: true,
            image_count: 3,
            atlas_count: 2,
            sprite_count: 291,
            camera_spawned: true,
            floor_sprite_count: 289,
            actor_sprite_count: 2,
        });
        app.update();
        assert_eq!(ready_calls.load(Ordering::SeqCst), 0);

        // Leaving the scene unloaded with no renderer resources also stays
        // pending; adding a plain state resource without loaded=true does not
        // satisfy the gate.
        app.insert_resource(ClassicSceneState::default());
        app.update();
        assert_eq!(ready_calls.load(Ordering::SeqCst), 0);

        // An error AppExit before readiness reports the failure once and never
        // reports readiness.
        let mut failing = App::new();
        failing.add_plugins(MinimalPlugins);
        let ready_fail = Arc::new(AtomicUsize::new(0));
        let failure_fail = Arc::new(AtomicUsize::new(0));
        let rf = ready_fail.clone();
        let ff = failure_fail.clone();
        failing.insert_resource(ClassicHostHooks::new(
            true,
            move || {
                rf.fetch_add(1, Ordering::SeqCst);
            },
            move |_reason| {
                ff.fetch_add(1, Ordering::SeqCst);
            },
        ));
        failing.add_plugins(ClassicHostReadinessPlugin);
        failing.world_mut().write_message(AppExit::error());
        failing.update();
        failing.world_mut().write_message(AppExit::error());
        failing.update();
        assert_eq!(ready_fail.load(Ordering::SeqCst), 0);
        assert_eq!(failure_fail.load(Ordering::SeqCst), 1);

        // Same-tick late AppExit: an error exit written in PostUpdate must be
        // observed in the same update before the runner exits.
        {
            let mut late = App::new();
            late.add_plugins(MinimalPlugins);
            let late_ready = Arc::new(AtomicUsize::new(0));
            let late_fail = Arc::new(AtomicUsize::new(0));
            let lr = late_ready.clone();
            let lf = late_fail.clone();
            late.insert_resource(ClassicHostHooks::new(
                true,
                move || {
                    lr.fetch_add(1, Ordering::SeqCst);
                },
                move |_reason| {
                    lf.fetch_add(1, Ordering::SeqCst);
                },
            ));
            late.add_plugins(ClassicHostReadinessPlugin);
            late.add_systems(PostUpdate, |mut exit: MessageWriter<AppExit>| {
                exit.write(AppExit::error());
            });
            late.update();
            assert_eq!(late_ready.load(Ordering::SeqCst), 0);
            assert_eq!(
                late_fail.load(Ordering::SeqCst),
                1,
                "PostUpdate error AppExit must be reported in the same tick"
            );
            // A second update must not report the failure again.
            late.update();
            assert_eq!(late_fail.load(Ordering::SeqCst), 1);
        }

        // Without hooks the plugin installs no failure callbacks and does not
        // signal readiness (it still registers its inert readiness state and
        // the host-aware render-error handler).
        let mut inert = App::new();
        inert.add_plugins(MinimalPlugins);
        inert.add_plugins(ClassicHostReadinessPlugin);
        inert.update();
        assert_eq!(ready_calls.load(Ordering::SeqCst), 0);

        // Bevy's `RenderPlugin` initialises `RenderErrorHandler` with the
        // built-in default handler before our plugin runs; the plugin must
        // wrap it (not skip installing) and keep Bevy's default policy.
        {
            let mut with_default = App::new();
            with_default.add_plugins(MinimalPlugins);
            with_default.init_resource::<RenderErrorHandler>();
            with_default.add_plugins(ClassicHostReadinessPlugin);
            assert!(
                with_default
                    .world()
                    .contains_resource::<ClassicRenderErrorDelegate>()
            );
            assert!(std::ptr::fn_addr_eq(
                with_default.world().resource::<RenderErrorHandler>().0,
                classic_render_error_handler
                    as for<'a> fn(
                        &'a RenderError,
                        &'a mut World,
                        &'a mut World,
                    ) -> RenderErrorPolicy
            ));
            let error = RenderError {
                ty: bevy::render::error_handler::ErrorType::Validation,
                description: "synthetic".to_string(),
                source: None,
            };
            let handler = with_default.world().resource::<RenderErrorHandler>().0;
            let mut world = World::new();
            world.init_resource::<Messages<AppExit>>();
            world.init_resource::<ClassicHostSignalState>();
            // Move the captured delegate in so the wrapper delegates to the
            // RenderPlugin default handler that was installed before us.
            let delegate = with_default
                .world_mut()
                .remove_resource::<ClassicRenderErrorDelegate>()
                .expect("delegate captured");
            assert!(delegate.0.is_some(), "default handler captured");
            world.insert_resource(delegate);
            let mut render_world = World::new();
            let policy = handler(&error, &mut world, &mut render_world);
            assert!(matches!(policy, RenderErrorPolicy::StopRendering));
            assert_eq!(world.resource::<Messages<AppExit>>().len(), 1);
        }
        // A host-installed custom handler is preserved and consulted for the
        // policy decision.
        {
            fn host_handler_for_test(
                _error: &RenderError,
                _main_world: &mut World,
                _render_world: &mut World,
            ) -> RenderErrorPolicy {
                RenderErrorPolicy::Ignore
            }
            let mut with_host = App::new();
            with_host.add_plugins(MinimalPlugins);
            with_host.insert_resource(RenderErrorHandler(host_handler_for_test));
            with_host.add_plugins(ClassicHostReadinessPlugin);
            assert!(std::ptr::fn_addr_eq(
                with_host.world().resource::<RenderErrorHandler>().0,
                classic_render_error_handler
                    as for<'a> fn(
                        &'a RenderError,
                        &'a mut World,
                        &'a mut World,
                    ) -> RenderErrorPolicy
            ));
            let error = RenderError {
                ty: bevy::render::error_handler::ErrorType::Validation,
                description: "synthetic".to_string(),
                source: None,
            };
            let handler = with_host.world().resource::<RenderErrorHandler>().0;
            let mut world = World::new();
            world.init_resource::<Messages<AppExit>>();
            world.init_resource::<ClassicHostSignalState>();
            let delegate = with_host
                .world_mut()
                .remove_resource::<ClassicRenderErrorDelegate>()
                .expect("delegate captured");
            world.insert_resource(delegate);
            let failure_calls = Arc::new(AtomicUsize::new(0));
            let fc = failure_calls.clone();
            world.insert_resource(ClassicHostHooks::new(
                true,
                || {},
                move |_reason| {
                    fc.fetch_add(1, Ordering::SeqCst);
                },
            ));
            let mut render_world = World::new();
            let policy = handler(&error, &mut world, &mut render_world);
            // Host handler chose Ignore; our wrapper still notified once and
            // did not write Bevy's default error AppExit.
            assert!(matches!(policy, RenderErrorPolicy::Ignore));
            assert_eq!(failure_calls.load(Ordering::SeqCst), 1);
            assert_eq!(world.resource::<Messages<AppExit>>().len(), 0);
        }

        // Render-error hook: calls the host failure hook directly (the render
        // sub-app extract writes AppExit after the main schedule) and keeps
        // the default quit-on-render-error policy.
        {
            let mut world = World::new();
            let calls = Arc::new(AtomicUsize::new(0));
            let c = calls.clone();
            world.insert_resource(ClassicHostHooks::new(
                true,
                || {},
                move |_reason| {
                    c.fetch_add(1, Ordering::SeqCst);
                },
            ));
            world.init_resource::<Messages<AppExit>>();
            world.init_resource::<ClassicHostSignalState>();
            let mut render_world = World::new();
            let error = RenderError {
                ty: bevy::render::error_handler::ErrorType::Validation,
                description: "synthetic".to_string(),
                source: None,
            };
            let policy = classic_render_error_handler(&error, &mut world, &mut render_world);
            assert!(matches!(policy, RenderErrorPolicy::StopRendering));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            let exits = world.resource::<Messages<AppExit>>();
            assert_eq!(exits.len(), 1);
            // Repeated polling of the errored render state must not call the
            // host failure hook again.
            let policy = classic_render_error_handler(&error, &mut world, &mut render_world);
            assert!(matches!(policy, RenderErrorPolicy::StopRendering));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn gpu_startup_latch_is_per_app_instance() {
        let first = ClassicGpuStartupState::default();
        let second = ClassicGpuStartupState::default();
        assert!(!first.ran());
        assert!(!second.ran());
        assert_eq!(first.revision(), 0);
        first.mark_ran_for_test();
        assert!(first.ran());
        assert_eq!(first.revision(), 1);
        assert!(
            !second.ran(),
            "second app must not observe first app's startup"
        );
        assert_eq!(second.revision(), 0);
        // Clone shares the same app latch (main/render worlds).
        let first_clone = first.clone();
        assert!(first_clone.ran());
        assert_eq!(first_clone.revision(), 1);
        // A later RenderStartup (new device) bumps the revision again.
        first.mark_ran_for_test();
        assert_eq!(first_clone.revision(), 2);
    }

    #[test]
    fn image_creation_uses_rgba8_srgb_and_explicit_nearest_sampling() {
        let image = image_from_rgba8(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        assert_eq!(image.size(), UVec2::new(2, 1));
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(image.texture_descriptor.dimension, TextureDimension::D2);
        assert_eq!(image.texture_descriptor.size.width, 2);
        assert_eq!(image.texture_descriptor.size.height, 1);
        match image.sampler {
            ImageSampler::Descriptor(descriptor) => {
                assert_eq!(descriptor.mag_filter, bevy::image::ImageFilterMode::Nearest);
                assert_eq!(descriptor.min_filter, bevy::image::ImageFilterMode::Nearest);
                assert_eq!(
                    descriptor.mipmap_filter,
                    bevy::image::ImageFilterMode::Nearest
                );
                let expected = bevy::image::ImageSamplerDescriptor::nearest();
                assert_eq!(descriptor, expected);
            }
            other => panic!("expected explicit nearest sampler, got {other:?}"),
        }
        assert_eq!(image.data.as_deref(), Some(&[1, 2, 3, 4, 5, 6, 7, 8][..]));
        assert!(image_from_rgba8(0, 1, vec![]).is_err());
        assert!(image_from_rgba8(2, 1, vec![0; 7]).is_err());
        assert!(image_from_rgba8(u32::MAX, u32::MAX, vec![]).is_err());
    }

    #[test]
    fn atlas_layout_conversion_keeps_prepared_rects_exact() {
        let atlas = PreparedAtlas {
            page_key: ClassicImageKey::Page {
                path: AssetRelPath::parse("tiles/blood-moor.png").unwrap(),
            },
            page_width: 1296,
            page_height: 738,
            rects: vec![URect::new(0, 0, 160, 80), URect::new(1134, 0, 160, 80)],
        };
        let layout = atlas_layout_from_prepared(&atlas);
        assert_eq!(layout.size, UVec2::new(1296, 738));
        assert_eq!(layout.textures.len(), 2);
        assert_eq!(layout.textures[0].min, UVec2::new(0, 0));
        assert_eq!(layout.textures[0].max, UVec2::new(160, 80));
        assert_eq!(layout.textures[1].min, UVec2::new(1134, 0));
        assert_eq!(layout.textures[1].max, UVec2::new(1294, 80));
    }

    #[test]
    fn headless_app_spawns_bounded_scene_with_expected_transforms_and_assets() {
        let mut app = headless_app(test_scene());
        // Startup runs on the first update; a second update proves the spawn
        // is idempotent and bounded (one camera, one sprite set).
        app.update();
        app.update();

        let state = app.world().resource::<ClassicSceneState>().clone();
        assert!(state.loaded);
        assert_eq!(state.image_count, 3);
        assert_eq!(state.atlas_count, 1);
        assert_eq!(state.sprite_count, 3);
        assert_eq!(state.floor_sprite_count, 1);
        assert_eq!(state.actor_sprite_count, 2);
        assert!(state.camera_spawned);

        let images = app.world().resource::<Assets<Image>>();
        assert_eq!(images.len(), 3);
        for (_, image) in images.iter() {
            assert_eq!(
                image.texture_descriptor.format,
                TextureFormat::Rgba8UnormSrgb
            );
            match &image.sampler {
                ImageSampler::Descriptor(descriptor) => {
                    assert_eq!(*descriptor, bevy::image::ImageSamplerDescriptor::nearest());
                }
                other => panic!("unexpected sampler {other:?}"),
            }
        }
        let atlases = app.world().resource::<Assets<TextureAtlasLayout>>();
        assert_eq!(atlases.len(), 1);
        let layout = atlases.iter().next().unwrap().1;
        assert_eq!(layout.size, UVec2::new(2, 1));
        assert_eq!(
            layout.textures,
            vec![bevy::math::URect {
                min: UVec2::new(0, 0),
                max: UVec2::new(1, 1),
            }]
        );

        // Exactly one Camera2d at the explicit eye with fixed logical viewport.
        let mut camera_query = app
            .world_mut()
            .query::<(&Camera2d, &Projection, &Transform)>();
        let cameras: Vec<_> = camera_query
            .iter(app.world())
            .map(|(_, projection, transform)| (projection.clone(), transform.translation))
            .collect();
        assert_eq!(cameras.len(), 1);
        let (projection, translation) = &cameras[0];
        assert_eq!(*translation, Vec3::new(0.0, 0.0, 0.0));
        match projection {
            Projection::Orthographic(ortho) => {
                match ortho.scaling_mode {
                    ScalingMode::Fixed { width, height } => {
                        assert_eq!(width, LOGICAL_VIEWPORT_WIDTH_F32);
                        assert_eq!(height, LOGICAL_VIEWPORT_HEIGHT_F32);
                    }
                    other => panic!("expected fixed logical viewport, got {other:?}"),
                }
                assert_eq!(ortho.viewport_origin, Vec2::new(0.5, 0.5));
            }
            other => panic!("expected orthographic 2D projection, got {other:?}"),
        }

        // Sprites: one atlas sprite, two standalone images, exact transforms.
        let mut sprite_query = app
            .world_mut()
            .query::<(&Sprite, &Transform, &ClassicSpriteInfo)>();
        let mut sprites: Vec<_> = sprite_query
            .iter(app.world())
            .map(|(sprite, transform, info)| {
                (
                    info.role,
                    info.atlas_region,
                    sprite.texture_atlas.clone(),
                    sprite.custom_size,
                    transform.translation,
                    info.depth_key,
                )
            })
            .collect();
        assert_eq!(sprites.len(), 3);
        sprites.sort_by_key(|entry| entry.5);
        let floor = &sprites[0];
        assert!(matches!(floor.0, ClassicSpriteRole::FloorTile { .. }));
        assert_eq!(floor.1, Some(0));
        assert!(floor.2.is_some());
        assert_eq!(floor.4, Vec3::new(0.0, 0.0, FLOOR_Z));

        let sorceress = &sprites[1];
        assert!(matches!(
            sorceress.0,
            ClassicSpriteRole::Actor(ClassicActorRole::RootCalibrationSorceress)
        ));
        assert!(sorceress.2.is_none());
        assert_eq!(sorceress.4, Vec3::new(-13.0, 32.0, ACTOR_Z_BASE));

        let fallen = &sprites[2];
        assert!(matches!(
            fallen.0,
            ClassicSpriteRole::Actor(ClassicActorRole::CalibrationFallen1)
        ));
        assert!(fallen.2.is_none());
        // foot (140,40) + center offset (-1,-23.5) -> (139, 16.5) logical -> Bevy (139, -16.5)
        assert_eq!(fallen.4.x, 139.0);
        assert_eq!(fallen.4.y, -16.5);
        assert!(fallen.4.z > sorceress.4.z, "higher world y draws in front");
        assert!(sorceress.4.z > floor.4.z, "actors draw in front of floor");
        assert_eq!(LOGICAL_VIEWPORT_WIDTH, 800);
        assert_eq!(LOGICAL_VIEWPORT_HEIGHT, 600);
        let _ = MAX_PREPARED_IMAGE_BYTES;
    }

    #[test]
    fn capture_config_requires_guard_artifact_and_bounded_frames() {
        use crate::classic::capture::CaptureArtifactRoot;
        let base = std::env::temp_dir().join(format!(
            "d2s-bevy-scene-capture-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let workspace = base.join("workspace");
        std::fs::create_dir_all(workspace.join(".git")).unwrap();
        std::fs::write(workspace.join("Cargo.toml"), "[workspace]\n").unwrap();
        std::fs::write(workspace.join(".gitignore"), "**/.local/\n").unwrap();
        let root = CaptureArtifactRoot::from_workspace_root(&workspace).unwrap();
        let artifact = root
            .artifact(std::path::Path::new(".local/artifacts/scene-shot.png"))
            .unwrap();
        assert!(!workspace.join(".local").exists());
        let config = ClassicCaptureConfig::new(artifact);
        assert_eq!(
            config.after_frames(),
            ClassicCaptureConfig::DEFAULT_AFTER_FRAMES
        );
        assert!(config.exit_on_capture());
        assert!(matches!(
            config.clone().with_after_frames(0),
            Err(ClassicSceneError::InvalidCapturePath { .. })
        ));
        assert!(matches!(
            config
                .clone()
                .with_after_frames(ClassicCaptureConfig::MAX_AFTER_FRAMES + 1),
            Err(ClassicSceneError::InvalidCapturePath { .. })
        ));
        let valid_config = config.with_after_frames(8).unwrap();
        assert_eq!(valid_config.after_frames(), 8);
        ClassicScenePlugin::new(test_scene(), Some(valid_config)).unwrap();
        assert!(!workspace.join(".local").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn invalid_scene_rejected_by_plugin_before_app_creation() {
        let mut scene = test_scene();
        scene.images[0].rgba8.clear();
        assert!(matches!(
            ClassicScenePlugin::new(scene, None),
            Err(ClassicSceneError::InvalidPreparedScene { .. })
        ));
    }

    #[test]
    fn world_run_system_once_is_available_for_headless_tests() {
        // Ensure minimal headless world setup supports direct system runs for
        // future probe diagnostics without DefaultPlugins/window/render device.
        let mut app = headless_app(test_scene());
        app.world_mut()
            .run_system_once(|mut commands: Commands| {
                commands.spawn_empty();
            })
            .unwrap();
    }
}
