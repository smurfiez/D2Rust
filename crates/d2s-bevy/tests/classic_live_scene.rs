//! Headless real Classic live-scene tests.
//!
//! Synthetic unit fixtures use in-memory floor/frame data and typed stub frame
//! providers for placement, facing, clock, cache, epoch and sticky-error
//! contracts. No real media is embedded or committed. The
//! `real_classic_live_scene_opt_in` test does nothing unless
//! `D2S_CLASSIC_ASSETS_ROOT` (and optionally `D2S_CLASSIC_ASSETS_PROVENANCE`)
//! is set; it then validates a real prepared live scene, real sprite textures
//! and exact source pixels through the headless plugin.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::time::TimeUpdateStrategy;
use d2s_bevy::classic::live_scene::{
    ClassicTimedAttackError, FALLEN1_ATTACK1_EVENT_FRAME, FALLEN1_ATTACK1_FRAMES_PER_DIRECTION,
    FALLEN1_ATTACK2_EVENT_FRAME, FALLEN1_ATTACK2_FRAMES_PER_DIRECTION, MAX_LIVE_ACTORS,
    MAX_LIVE_FALLEN1_ACTORS,
};
use d2s_bevy::classic::visual::{
    ClassicFallen1Mode, ClassicFrameDiagnostics, ClassicHeroMode, ClassicLiveAnimationMetadata,
    ClassicLiveFrameKey, ClassicLiveProfile, ClassicLiveResolvedFrame, ClassicPageImage,
    ClassicResolvedSurface,
};
use d2s_bevy::presentation::view::{
    AnimSemanticView, AnimStateView, AnimationUnavailableView, AppearanceView, ClientAnimationView,
    DeltaView, EntityUpdateView, FacingView, GenerationId, KeyframeView, PositionView,
    PresentationEntityId, PresentationEntityView, PresentationFrameView, PresentationPayloadView,
    ProjectileSkillView, SessionId, SnapshotId, Tick, TickDurationView, TimedAttackModeView,
    TimedAttackView, TimedProjectileView, UiSnapshotView, VerifiedPayloadDigest,
};
use d2s_bevy::{
    CLASSIC_LIVE_FLOOR_CELLS, CLASSIC_LIVE_PREPARED_PROFILES, ClassicDepthKey, ClassicFloorReport,
    ClassicFrameResolver, ClassicHeroMotion, ClassicImageKey, ClassicLiveActorInfo,
    ClassicLiveActorRole, ClassicLiveClipState, ClassicLiveFixtureOpening, ClassicLiveFloor,
    ClassicLiveFrameProvider, ClassicLiveMotionCursor, ClassicLiveMotionQueue,
    ClassicLiveMotionQueueError, ClassicLiveMotionSource, ClassicLiveRuntimeStatus,
    ClassicLiveSceneError, ClassicLiveScenePlugin, ClassicLiveSceneProfile, ClassicLiveVisualKey,
    ClassicSceneError, ClassicSpriteInfo, ClassicSpriteRole, DEFAULT_LIVE_MOTION_QUEUE_CAPACITY,
    FLOOR_Z, FrameRejection, LogicalPoint, MAX_FRAMES_PER_UPDATE, MAX_LIVE_CACHED_FRAMES,
    MAX_LIVE_CACHED_PAGES, MAX_LIVE_MOTION_QUEUE_CAPACITY, PlacementError, PreparedAtlas,
    PreparedClassicLiveScene, PreparedImage, PreparedSprite, PresentationBridge,
    PresentationEntityRef, PresentationFrameCursor, PresentationFrameSource, actor_depth_z,
    classic_facing, gear_frame_center, packed_frame_center, prepare_classic_live_scene,
    prepare_classic_live_scene_from_pack, prepare_classic_probe_scene, sprite_bevy_translation,
    tile_center_logical,
};
use d2s_classic_assets::geometry::PixelSize;
use d2s_classic_assets::manifest::ExactSourceFps;
use d2s_classic_assets::{
    AssetRelPath, DirectionLut, FrameBox, FrameEvents, GearBounds, LocalClassicPack,
    PngDecodeLimits, SLICE_MAX_FILE_BYTES, TILE_CELL_HEIGHT, TILE_CELL_WIDTH, TimingsDocument,
    URect, read_png_dimensions, sha256_bytes, to_hex,
};
use d2s_client_api::{ClientTimedAttackState, TimedAttackFrameRate, TimedAttackMode};

const EXPECTED_SORCERESS_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

// Synthetic harness semantic appearance IDs. They are deliberately not the
// host `d2s-host` constants: the app supplies the numeric mapping through
// `ClassicLiveSceneProfile`.
const HARNESS_HERO_VISUAL: u32 = 0x5041;
const HARNESS_HERO_VARIANT: u16 = 2;
const HARNESS_FALLEN_VISUAL: u32 = 0x5042;
const HARNESS_FALLEN_VARIANT: u16 = 7;
const HARNESS_ZOMBIE_VISUAL: u32 = 0x5043;
const HARNESS_ZOMBIE_VARIANT: u16 = 1;

const ZERO: Duration = Duration::ZERO;
const MS_40: Duration = Duration::from_millis(40);
const MS_80: Duration = Duration::from_millis(80);
const MS_100: Duration = Duration::from_millis(100);
const MS_120: Duration = Duration::from_millis(120);
const MS_500: Duration = Duration::from_millis(500);
const MS_1000: Duration = Duration::from_millis(1000);

fn harness_profile() -> ClassicLiveSceneProfile {
    ClassicLiveSceneProfile::new(
        HARNESS_HERO_VISUAL,
        HARNESS_HERO_VARIANT,
        HARNESS_FALLEN_VISUAL,
        HARNESS_FALLEN_VARIANT,
    )
}

fn snapshot(session: u64, generation: u32, seq: u64) -> SnapshotId {
    SnapshotId::new(SessionId(session), GenerationId(generation), seq)
}

fn hero_unavailable() -> ClientAnimationView {
    ClientAnimationView::Unavailable(AnimationUnavailableView::HeroAnimationNotModelled)
}

fn fallen_unavailable() -> ClientAnimationView {
    ClientAnimationView::Unavailable(
        AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand,
    )
}

fn known_state(semantic: AnimSemanticView, sequence: u32) -> AnimStateView {
    AnimStateView {
        semantic,
        variant: 0,
        sequence,
        elapsed_ticks: 0,
        duration_ticks: None,
    }
}

fn known_animation(semantic: AnimSemanticView, sequence: u32) -> ClientAnimationView {
    ClientAnimationView::Known(known_state(semantic, sequence))
}

fn hero_entity(
    slot: u32,
    generation: GenerationId,
    x: f32,
    y: f32,
    facing: FacingView,
    animation: ClientAnimationView,
) -> PresentationEntityView {
    PresentationEntityView::new(
        PresentationEntityId { slot, generation },
        PositionView::new(x, y),
        animation,
        AppearanceView::placeholder_with_variant(
            HARNESS_HERO_VISUAL,
            HARNESS_HERO_VARIANT,
            [0.2, 0.4, 0.6],
            [16.0, 16.0],
        ),
    )
    .with_facing(facing)
}

fn fallen_entity(
    slot: u32,
    generation: GenerationId,
    x: f32,
    y: f32,
    facing: FacingView,
    animation: ClientAnimationView,
) -> PresentationEntityView {
    PresentationEntityView::new(
        PresentationEntityId { slot, generation },
        PositionView::new(x, y),
        animation,
        AppearanceView::placeholder_with_variant(
            HARNESS_FALLEN_VISUAL,
            HARNESS_FALLEN_VARIANT,
            [0.6, 0.3, 0.1],
            [16.0, 16.0],
        ),
    )
    .with_facing(facing)
}

const ATTACK_FPS_NUMERATOR: u32 = 25;
const ATTACK_FPS_DENOMINATOR: u32 = 1;

fn a1_view(clock: i64) -> TimedAttackView {
    timed_view(
        TimedAttackModeView::A1,
        FALLEN1_ATTACK1_FRAMES_PER_DIRECTION,
        FALLEN1_ATTACK1_EVENT_FRAME,
        ATTACK_FPS_NUMERATOR,
        ATTACK_FPS_DENOMINATOR,
        clock,
    )
}

fn a2_view(clock: i64) -> TimedAttackView {
    timed_view(
        TimedAttackModeView::A2,
        FALLEN1_ATTACK2_FRAMES_PER_DIRECTION,
        FALLEN1_ATTACK2_EVENT_FRAME,
        ATTACK_FPS_NUMERATOR,
        ATTACK_FPS_DENOMINATOR,
        clock,
    )
}

fn timed_view(
    mode: TimedAttackModeView,
    frames_per_direction: u32,
    event_frame: u32,
    fps_numerator: u32,
    fps_denominator: u32,
    clock: i64,
) -> TimedAttackView {
    let client_mode = match mode {
        TimedAttackModeView::A1 => TimedAttackMode::A1,
        TimedAttackModeView::A2 => TimedAttackMode::A2,
    };
    let state = ClientTimedAttackState::new(
        client_mode,
        TimedAttackFrameRate::new(fps_numerator, fps_denominator).expect("reduced attack rate"),
        frames_per_direction,
        event_frame,
        clock,
    )
    .expect("canonical timed attack state");
    TimedAttackView {
        mode,
        fps_numerator,
        fps_denominator,
        action_clock_units: clock,
        frame: state.frame,
        frames_per_direction,
        event_frame,
        event_fired: state.event_fired,
    }
}

fn timed_animation(view: TimedAttackView) -> ClientAnimationView {
    ClientAnimationView::timed_attack(view)
}

fn fallen_timed_entity(
    slot: u32,
    generation: GenerationId,
    x: f32,
    y: f32,
    facing: FacingView,
    view: TimedAttackView,
) -> PresentationEntityView {
    fallen_entity(slot, generation, x, y, facing, timed_animation(view))
}

fn keyframe_frame(
    snap: SnapshotId,
    digest_byte: u8,
    entities: Vec<PresentationEntityView>,
    ui: UiSnapshotView,
) -> PresentationFrameView {
    PresentationFrameView::keyframe(
        snap,
        Tick(snap.seq),
        TickDurationView::CANONICAL_1_30,
        VerifiedPayloadDigest::from_client_api_sha256([digest_byte; 32]),
        KeyframeView::new(entities, ui),
    )
}

fn delta_frame(
    snap: SnapshotId,
    base: SnapshotId,
    digest_byte: u8,
    delta: DeltaView,
) -> PresentationFrameView {
    PresentationFrameView::delta(
        snap,
        base,
        Tick(snap.seq),
        TickDurationView::CANONICAL_1_30,
        VerifiedPayloadDigest::from_client_api_sha256([digest_byte; 32]),
        delta,
    )
}

fn staged_sidecar(
    snap: SnapshotId,
    hero: ClassicHeroMode,
    fallen: ClassicFallen1Mode,
) -> ClassicHeroMotion {
    ClassicHeroMotion::staged_fixture(
        ClassicLiveFixtureOpening::CanonicalFirstHand,
        snap,
        Tick(snap.seq),
        hero,
        fallen,
    )
}

fn stub_hero_rgba(profile: ClassicLiveProfile, direction: u8, frame: u32) -> Vec<u8> {
    let mode_tag: u8 = match profile {
        ClassicLiveProfile::SorceressEmpty {
            mode: ClassicHeroMode::Neutral,
        } => 1,
        ClassicLiveProfile::SorceressEmpty {
            mode: ClassicHeroMode::Run,
        } => 2,
        ClassicLiveProfile::Fallen1 { .. } => 3,
    };
    let mut rgba8 = vec![0u8; 54 * 72 * 4];
    for (index, chunk) in rgba8.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        chunk[0] = mode_tag
            .wrapping_add(direction)
            .wrapping_add(frame as u8)
            .wrapping_add((index & 0xff) as u8);
        chunk[1] = direction;
        chunk[2] = frame as u8;
        chunk[3] = 255;
    }
    rgba8
}

fn stub_page_rgba() -> Vec<u8> {
    let mut rgba8 = vec![0u8; 64 * 64 * 4];
    for (index, chunk) in rgba8.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        chunk[0] = (index & 0xff) as u8;
        chunk[1] = 0x35;
        chunk[2] = 0x46;
        chunk[3] = 255;
    }
    rgba8
}

fn live_metadata() -> BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata> {
    let mut map = BTreeMap::new();
    for (profile, key, directions, frames, fps, events) in [
        (
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            "STF-NU",
            16,
            8,
            12.5,
            FrameEvents::new(),
        ),
        (
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run),
            "STF-RN",
            16,
            8,
            25.0,
            FrameEvents::new(),
        ),
        (
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu),
            "fallen1-NU",
            8,
            20,
            25.0,
            FrameEvents::new(),
        ),
        (
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1",
            8,
            10,
            25.0,
            FrameEvents::from([(7, 1)]),
        ),
        (
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2),
            "fallen1-A2",
            8,
            15,
            25.0,
            FrameEvents::from([(8, 1)]),
        ),
    ] {
        let metadata = ClassicLiveAnimationMetadata::new(
            profile,
            key.to_string(),
            directions,
            frames,
            fps,
            events,
        )
        .expect("stub metadata validates");
        let metadata = if matches!(profile, ClassicLiveProfile::Fallen1 { .. }) {
            metadata
                .with_exact_source_fps(ExactSourceFps::from_f64(fps).expect("exact stub fps"))
                .expect("stub exact metadata validates")
        } else {
            metadata
        };
        map.insert(profile, metadata);
    }
    map
}

fn stub_fallen_frame_geometry(
    mode: ClassicFallen1Mode,
    direction: u8,
    frame: u32,
) -> (URect, URect, FrameBox) {
    let direction = u32::from(direction);
    match mode {
        ClassicFallen1Mode::Nu => (
            URect::new(0, 0, 34, 55),
            URect::new(9, 6, 34, 55),
            FrameBox::new(54, 62, 27, 57).expect("stub NU frame box"),
        ),
        ClassicFallen1Mode::Attack1 => {
            // Deterministic attack geometry keyed by direction and absolute
            // frame inside the stub 64x64 page; real source geometry is proven
            // by the opt-in real asset test.
            let source = URect::new(direction * 4, frame * 3, 28, 24);
            let trim = URect::new(direction + 2, frame + 1, 28, 24);
            (
                source,
                trim,
                FrameBox::new(107, 88, 53, 81).expect("stub A1 frame box"),
            )
        }
        ClassicFallen1Mode::Attack2 => {
            let source = URect::new(direction * 4, frame * 2, 28, 20);
            let trim = URect::new(direction + 2, frame + 1, 28, 20);
            (
                source,
                trim,
                FrameBox::new(106, 72, 54, 66).expect("stub A2 frame box"),
            )
        }
    }
}

struct StubProvider {
    metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
    frames: BTreeMap<ClassicLiveFrameKey, Arc<ClassicLiveResolvedFrame>>,
}

impl StubProvider {
    fn new(metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>) -> Self {
        Self {
            metadata,
            frames: BTreeMap::new(),
        }
    }
}

impl ClassicLiveFrameProvider for StubProvider {
    fn live_animation_metadata(
        &mut self,
        profile: ClassicLiveProfile,
    ) -> Result<ClassicLiveAnimationMetadata, ClassicSceneError> {
        self.metadata.get(&profile).cloned().ok_or_else(|| {
            ClassicSceneError::MissingRequiredContent {
                subject: format!("stub metadata {profile:?}"),
            }
        })
    }

    fn resolve_live_frame(
        &mut self,
        profile: ClassicLiveProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError> {
        let key = ClassicLiveFrameKey::new(profile, direction, frame);
        if let Some(cached) = self.frames.get(&key) {
            return Ok(cached.clone());
        }
        let metadata = self.metadata.get(&profile).cloned().ok_or_else(|| {
            ClassicSceneError::MissingRequiredContent {
                subject: format!("stub metadata {profile:?}"),
            }
        })?;
        let lut = DirectionLut::from_directions(metadata.directions()).ok_or_else(|| {
            ClassicSceneError::InvalidLiveAnimation {
                subject: "stub".to_string(),
                reason: "no direction LUT".to_string(),
            }
        })?;
        let order_index = lut.order_index(u32::from(direction)).ok_or_else(|| {
            ClassicSceneError::InvalidLiveAnimation {
                subject: "stub".to_string(),
                reason: "direction has no order index".to_string(),
            }
        })?;
        let resolved = match profile {
            ClassicLiveProfile::SorceressEmpty { .. } => {
                let bounds = GearBounds {
                    x: -40,
                    y: -68,
                    width: 54,
                    height: 72,
                };
                ClassicLiveResolvedFrame {
                    key,
                    profile,
                    width: 54,
                    height: 72,
                    center_offset: gear_frame_center(bounds)?,
                    fps: metadata.fps,
                    direction_order_index: order_index,
                    surface: ClassicResolvedSurface::TightImage {
                        width: 54,
                        height: 72,
                        rgba8: stub_hero_rgba(profile, direction, frame),
                    },
                    diagnostics: ClassicFrameDiagnostics::Gear {
                        bounds,
                        opaque_pixels: 54 * 72,
                    },
                    animation: metadata,
                }
            }
            ClassicLiveProfile::Fallen1 { mode } => {
                let page_path = AssetRelPath::parse(&format!(
                    "sprites/monsters/fallen1-{}.png",
                    mode.mode_code()
                ))?;
                let (source, trim, frame_box) = stub_fallen_frame_geometry(mode, direction, frame);
                ClassicLiveResolvedFrame {
                    key,
                    profile,
                    width: source.width,
                    height: source.height,
                    center_offset: packed_frame_center(trim, frame_box)?,
                    fps: metadata.fps,
                    direction_order_index: order_index,
                    surface: ClassicResolvedSurface::PageRegion {
                        page: Arc::new(ClassicPageImage {
                            path: page_path,
                            width: 64,
                            height: 64,
                            rgba8: stub_page_rgba(),
                        }),
                        source,
                    },
                    diagnostics: ClassicFrameDiagnostics::Packed {
                        source_rect: source,
                        trim,
                        frame_box,
                        page_size: (64, 64),
                    },
                    animation: metadata,
                }
            }
        };
        let resolved = Arc::new(resolved);
        self.frames.insert(key, resolved.clone());
        Ok(resolved)
    }
}

struct FailingAttackProvider {
    inner: StubProvider,
}

impl ClassicLiveFrameProvider for FailingAttackProvider {
    fn live_animation_metadata(
        &mut self,
        profile: ClassicLiveProfile,
    ) -> Result<ClassicLiveAnimationMetadata, ClassicSceneError> {
        self.inner.live_animation_metadata(profile)
    }

    fn resolve_live_frame(
        &mut self,
        profile: ClassicLiveProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError> {
        if profile == ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1) {
            return Err(ClassicSceneError::EmptyFrame {
                subject: "fallen1 A1".to_string(),
                direction: u32::from(direction),
                frame,
            });
        }
        self.inner.resolve_live_frame(profile, direction, frame)
    }
}

fn synthetic_floor() -> ClassicLiveFloor {
    let path = AssetRelPath::parse("tiles/test.png").expect("stub tile path");
    let page_key = ClassicImageKey::Page { path: path.clone() };
    let mut rgba8 = vec![0u8; (TILE_CELL_WIDTH * TILE_CELL_HEIGHT * 4) as usize];
    for chunk in rgba8.as_chunks_mut::<4>().0 {
        chunk[0] = 0x20;
        chunk[1] = 0x30;
        chunk[2] = 0x40;
        chunk[3] = 255;
    }
    let mut sprites = Vec::with_capacity(CLASSIC_LIVE_FLOOR_CELLS);
    let mut ordinal = 0u32;
    for tx in -8..=8 {
        for ty in -8..=8 {
            let center = tile_center_logical(tx, ty).expect("tile center");
            let depth_key = ClassicDepthKey::new(center.y, ordinal).expect("tile depth");
            sprites.push(PreparedSprite {
                role: ClassicSpriteRole::FloorTile {
                    tx,
                    ty,
                    tile_index: 0,
                },
                image_key: page_key.clone(),
                atlas_region: Some(0),
                visible_size: [TILE_CELL_WIDTH as f32, TILE_CELL_HEIGHT as f32],
                foot_logical: center,
                center_offset: LogicalPoint::ORIGIN,
                logical_center: center,
                z: FLOOR_Z,
                depth_key,
            });
            ordinal = ordinal.saturating_add(1);
        }
    }
    ClassicLiveFloor {
        image: PreparedImage {
            key: page_key.clone(),
            width: TILE_CELL_WIDTH,
            height: TILE_CELL_HEIGHT,
            rgba8,
        },
        atlas: PreparedAtlas {
            page_key,
            page_width: TILE_CELL_WIDTH,
            page_height: TILE_CELL_HEIGHT,
            rects: vec![URect::new(0, 0, TILE_CELL_WIDTH, TILE_CELL_HEIGHT)],
        },
        sprites,
        report: ClassicFloorReport {
            area: "blood-moor".to_string(),
            atlas_path: path,
            atlas_width: TILE_CELL_WIDTH,
            atlas_height: TILE_CELL_HEIGHT,
            grid_radius: 8,
            cell_count: CLASSIC_LIVE_FLOOR_CELLS,
            distinct_tile_indices: 1,
            distinct_source_rects: 1,
        },
    }
}

fn synthetic_prepared() -> PreparedClassicLiveScene {
    prepared_from_metadata(live_metadata()).expect("synthetic prepared live scene validates")
}

fn prepared_from_metadata(
    metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
) -> Result<PreparedClassicLiveScene, ClassicLiveSceneError> {
    let provider = StubProvider::new(metadata.clone());
    PreparedClassicLiveScene::new(Box::new(provider), synthetic_floor(), metadata)
}

struct SharedFrameCursor {
    frames: Arc<Mutex<VecDeque<PresentationFrameView>>>,
    requests: Arc<AtomicUsize>,
}

impl PresentationFrameCursor for SharedFrameCursor {
    fn next_validated_frame(&mut self) -> Option<PresentationFrameView> {
        self.frames.lock().expect("frame queue lock").pop_front()
    }

    fn request_keyframe(&mut self) {
        self.requests.fetch_add(1, Ordering::SeqCst);
    }
}

struct SharedMotionCursor {
    motions: Arc<Mutex<VecDeque<ClassicHeroMotion>>>,
}

impl ClassicLiveMotionCursor for SharedMotionCursor {
    fn next_motion(&mut self) -> Option<ClassicHeroMotion> {
        self.motions.lock().expect("motion queue lock").pop_front()
    }
}

#[derive(Clone)]
struct ActorSnap {
    info: ClassicLiveActorInfo,
    transform: Vec3,
    sprite: Sprite,
}

struct LiveHarness {
    app: App,
    frames: Arc<Mutex<VecDeque<PresentationFrameView>>>,
    motions: Arc<Mutex<VecDeque<ClassicHeroMotion>>>,
    requests: Arc<AtomicUsize>,
}

impl LiveHarness {
    fn with_prepared(prepared: PreparedClassicLiveScene) -> Self {
        let frames = Arc::new(Mutex::new(VecDeque::new()));
        let motions = Arc::new(Mutex::new(VecDeque::new()));
        let requests = Arc::new(AtomicUsize::new(0));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(ZERO));
        let plugin = ClassicLiveScenePlugin::new(prepared, harness_profile())
            .expect("bounded live plugin validates");
        app.add_plugins(plugin);
        app.insert_resource(PresentationFrameSource::new(SharedFrameCursor {
            frames: frames.clone(),
            requests: requests.clone(),
        }));
        app.insert_resource(ClassicLiveMotionSource::new(SharedMotionCursor {
            motions: motions.clone(),
        }));
        Self {
            app,
            frames,
            motions,
            requests,
        }
    }

    fn stub() -> Self {
        Self::with_prepared(synthetic_prepared())
    }

    fn push_frame(&mut self, frame: PresentationFrameView) {
        self.frames
            .lock()
            .expect("frame queue lock")
            .push_back(frame);
    }

    fn push_motion(&mut self, motion: ClassicHeroMotion) {
        self.motions
            .lock()
            .expect("motion queue lock")
            .push_back(motion);
    }

    fn push_pair(&mut self, frame: PresentationFrameView, motion: ClassicHeroMotion) {
        self.push_frame(frame);
        self.push_motion(motion);
    }

    fn frames_left(&self) -> usize {
        self.frames.lock().expect("frame queue lock").len()
    }

    fn motions_left(&self) -> usize {
        self.motions.lock().expect("motion queue lock").len()
    }

    fn update(&mut self, step: Duration) {
        self.app
            .insert_resource(TimeUpdateStrategy::ManualDuration(step));
        self.app.update();
    }

    fn bridge(&self) -> &PresentationBridge {
        self.app.world().resource::<PresentationBridge>()
    }

    fn status(&self) -> &ClassicLiveRuntimeStatus {
        self.app.world().resource::<ClassicLiveRuntimeStatus>()
    }

    fn actor_snaps(&mut self) -> Vec<ActorSnap> {
        let world = self.app.world_mut();
        let mut query = world.query::<(&ClassicLiveActorInfo, &Transform, &Sprite)>();
        let mut actors: Vec<ActorSnap> = query
            .iter(world)
            .map(|(info, transform, sprite)| ActorSnap {
                info: info.clone(),
                transform: transform.translation,
                sprite: sprite.clone(),
            })
            .collect();
        actors.sort_by_key(|actor| actor.info.role);
        actors
    }

    fn actor(&mut self, role: ClassicLiveActorRole) -> Option<ActorSnap> {
        self.actor_snaps()
            .into_iter()
            .find(|actor| actor.info.role == role)
    }

    fn all_sprites(
        &mut self,
    ) -> Vec<(
        Sprite,
        Option<ClassicSpriteInfo>,
        Option<ClassicLiveActorInfo>,
    )> {
        let world = self.app.world_mut();
        let mut query = world.query::<(
            &Sprite,
            Option<&ClassicSpriteInfo>,
            Option<&ClassicLiveActorInfo>,
        )>();
        query
            .iter(world)
            .map(|(sprite, floor, actor)| (sprite.clone(), floor.cloned(), actor.cloned()))
            .collect()
    }

    fn floor_sprite_count(&mut self) -> usize {
        self.all_sprites()
            .iter()
            .filter(|(_, floor, _)| {
                matches!(
                    floor.as_ref().map(|info| info.role),
                    Some(ClassicSpriteRole::FloorTile { .. })
                )
            })
            .count()
    }

    fn camera_translation(&mut self) -> Option<Vec3> {
        let world = self.app.world_mut();
        let mut query = world.query::<(&Transform, &Camera2d)>();
        query
            .iter(world)
            .next()
            .map(|(transform, _)| transform.translation)
    }

    fn entity_exists(&self, entity: Entity) -> bool {
        self.app.world().get_entity(entity).is_ok()
    }

    fn image_info(&self, handle: &Handle<Image>) -> Option<(u32, u32, TextureFormat, Vec<u8>)> {
        let images = self.app.world().resource::<Assets<Image>>();
        let image = images.get(handle.id())?;
        Some((
            image.texture_descriptor.size.width,
            image.texture_descriptor.size.height,
            image.texture_descriptor.format,
            image.data.clone().unwrap_or_default(),
        ))
    }

    fn image_uses_nearest_sampler(&self, handle: &Handle<Image>) -> bool {
        let images = self.app.world().resource::<Assets<Image>>();
        let Some(image) = images.get(handle.id()) else {
            return false;
        };
        matches!(&image.sampler, ImageSampler::Descriptor(descriptor) if *descriptor == ImageSamplerDescriptor::nearest())
    }

    fn image_count(&self) -> usize {
        self.app.world().resource::<Assets<Image>>().len()
    }

    fn atlas_count(&self) -> usize {
        self.app
            .world()
            .resource::<Assets<TextureAtlasLayout>>()
            .len()
    }

    fn atlas_info(
        &self,
        handle: &Handle<TextureAtlasLayout>,
    ) -> Option<(UVec2, Vec<bevy::math::URect>)> {
        let atlases = self.app.world().resource::<Assets<TextureAtlasLayout>>();
        let layout = atlases.get(handle.id())?;
        Some((layout.size, layout.textures.clone()))
    }
}

fn assert_vec3_approx(actual: Vec3, expected: [f32; 3], tolerance: f32) {
    assert!(
        (actual.x - expected[0]).abs() <= tolerance
            && (actual.y - expected[1]).abs() <= tolerance
            && (actual.z - expected[2]).abs() <= tolerance,
        "expected transform {:?}, got {:?}",
        expected,
        actual
    );
}

#[test]
fn stub_live_scene_renders_real_classic_sprites_without_colored_square_fallback() {
    let mut h = LiveHarness::stub();
    // Startup only: bounded floor + camera, no actor texture created yet.
    h.update(ZERO);
    assert!(h.status().is_awaiting_keyframe());
    assert_eq!(h.floor_sprite_count(), 289);
    assert_eq!(h.image_count(), 1);
    assert_eq!(h.atlas_count(), 1);
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.camera_translation(), Some(Vec3::ZERO));
    for (sprite, _, _) in h.all_sprites() {
        assert_ne!(sprite.image, Handle::<Image>::default());
        assert_eq!(sprite.color, Color::WHITE);
    }

    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let hero = hero_entity(
        1,
        generation,
        0.0,
        0.0,
        FacingView::new(0.0, 1.0),
        hero_unavailable(),
    );
    let fallen = fallen_entity(
        2,
        generation,
        140.0,
        40.0,
        FacingView::new(0.0, 1.0),
        fallen_unavailable(),
    );
    let frame = keyframe_frame(snap, 1, vec![hero, fallen], UiSnapshotView::none());
    let motion = staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu);
    h.push_pair(frame, motion);
    h.update(ZERO);

    let status = h.status();
    let active = status.active().expect("live scene active");
    assert_eq!(active.snapshot, snap);
    assert_eq!(active.actor_count, 2);
    assert_eq!(
        active.hero_profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
    );
    assert_eq!(active.hero_direction, 4);
    assert_eq!(active.hero_frame, 0);
    assert_eq!(active.fallen1_direction, Some(4));
    assert_eq!(active.fallen1_frame, Some(0));
    assert!(status.error().is_none());
    assert_eq!(h.bridge().entity_count(), 2);
    assert_eq!(
        h.bridge()
            .entity(PresentationEntityId {
                slot: 1,
                generation
            })
            .expect("hero bridge entity")
            .animation(),
        hero_unavailable()
    );
    assert_eq!(
        h.bridge()
            .entity(PresentationEntityId {
                slot: 2,
                generation
            })
            .expect("fallen bridge entity")
            .animation(),
        fallen_unavailable()
    );

    let actors = h.actor_snaps();
    assert_eq!(actors.len(), 2);
    let hero_actor = &actors[0];
    assert_eq!(hero_actor.info.role, ClassicLiveActorRole::Hero);
    assert_eq!(
        hero_actor.info.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
    );
    assert_eq!(
        hero_actor.info.visual_key,
        ClassicLiveVisualKey {
            profile: hero_actor.info.profile,
            direction: 4,
            frame: 0,
        }
    );
    assert_eq!(hero_actor.info.foot_logical, LogicalPoint::new(0.0, 0.0));
    assert_eq!(
        hero_actor.info.center_offset,
        LogicalPoint::new(-13.0, -32.0)
    );
    assert_eq!(
        hero_actor.info.logical_center,
        LogicalPoint::new(-13.0, -32.0)
    );
    assert_eq!(hero_actor.info.depth_z, 0.0);
    assert_eq!(hero_actor.info.source_size, [54, 72]);
    assert_eq!(hero_actor.info.animation, hero_unavailable());
    assert_vec3_approx(hero_actor.transform, [-13.0, 32.0, 0.0], 1e-5);
    assert_ne!(hero_actor.sprite.image, Handle::<Image>::default());
    assert!(hero_actor.sprite.texture_atlas.is_none());
    assert_eq!(hero_actor.sprite.color, Color::WHITE);
    let (hw, hh, hformat, hbytes) = h
        .image_info(&hero_actor.sprite.image)
        .expect("hero tight image exists");
    assert_eq!((hw, hh), (54, 72));
    assert_eq!(hformat, TextureFormat::Rgba8UnormSrgb);
    assert!(h.image_uses_nearest_sampler(&hero_actor.sprite.image));
    assert_eq!(
        hbytes,
        stub_hero_rgba(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            4,
            0,
        )
    );

    let fallen_actor = &actors[1];
    assert_eq!(fallen_actor.info.role, ClassicLiveActorRole::Fallen1);
    assert_eq!(
        fallen_actor.info.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu)
    );
    assert_eq!(fallen_actor.info.direction, 4);
    assert_eq!(fallen_actor.info.frame, 0);
    assert_eq!(
        fallen_actor.info.foot_logical,
        LogicalPoint::new(140.0, 40.0)
    );
    assert_eq!(
        fallen_actor.info.center_offset,
        LogicalPoint::new(-1.0, -23.5)
    );
    assert_eq!(
        fallen_actor.info.logical_center,
        LogicalPoint::new(139.0, 16.5)
    );
    assert!((fallen_actor.info.depth_z - actor_depth_z(40.0).unwrap()).abs() < 1e-7);
    assert_eq!(fallen_actor.info.source_size, [34, 55]);
    assert_eq!(fallen_actor.info.animation, fallen_unavailable());
    assert_vec3_approx(
        fallen_actor.transform,
        [139.0, -16.5, actor_depth_z(40.0).unwrap()],
        1e-5,
    );
    assert_ne!(fallen_actor.sprite.image, Handle::<Image>::default());
    assert_eq!(fallen_actor.sprite.color, Color::WHITE);
    let atlas = fallen_actor
        .sprite
        .texture_atlas
        .as_ref()
        .expect("fallen1 uses a page atlas region");
    assert_eq!(atlas.index, 0);
    let (fallen_page_size, fallen_rects) = h
        .atlas_info(&atlas.layout)
        .expect("fallen1 atlas layout exists");
    assert_eq!(fallen_page_size, UVec2::new(64, 64));
    assert_eq!(fallen_rects.len(), 1);
    assert_eq!(fallen_rects[0].min, UVec2::new(0, 0));
    assert_eq!(fallen_rects[0].max, UVec2::new(34, 55));
    let (fw, fh, fformat, _) = h
        .image_info(&fallen_actor.sprite.image)
        .expect("fallen1 page image exists");
    assert_eq!((fw, fh), (64, 64));
    assert_eq!(fformat, TextureFormat::Rgba8UnormSrgb);
    assert!(h.image_uses_nearest_sampler(&fallen_actor.sprite.image));

    // Actor textures were created lazily when requested; floor image/atlas
    // were created at startup only.
    assert_eq!(h.image_count(), 3);
    assert_eq!(h.atlas_count(), 2);
    assert_eq!(h.camera_translation(), Some(Vec3::ZERO));
    assert_eq!(h.floor_sprite_count(), 289);

    // The live plugin never mounts procedural colored-square entities or the
    // procedural presentation plugin's entity links.
    for (sprite, floor, actor) in h.all_sprites() {
        assert_ne!(sprite.image, Handle::<Image>::default());
        assert_eq!(sprite.color, Color::WHITE);
        assert!(floor.is_some() || actor.is_some());
    }
    let world = h.app.world_mut();
    let mut refs = world.query::<&PresentationEntityRef>();
    assert_eq!(refs.iter(world).count(), 0);
    let mut cameras = world.query::<&Camera2d>();
    assert_eq!(cameras.iter(world).count(), 1);
    let mut colored_squares = world.query_filtered::<&Sprite, Without<ClassicLiveActorInfo>>();
    assert!(
        colored_squares
            .iter(world)
            .all(|sprite| sprite.texture_atlas.is_some()),
        "only floor sprites exist without actor info, and they use real atlas images"
    );
}

#[test]
fn placement_and_facing_follow_accepted_values_without_clamping() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let hero_facing = FacingView::new(0.6, 0.8);
    let fallen_facing = FacingView::new(-1.0, 1.0);
    let hero = hero_entity(
        1,
        generation,
        123.5,
        -45.25,
        hero_facing,
        hero_unavailable(),
    );
    let fallen = fallen_entity(
        2,
        generation,
        -60.25,
        50.5,
        fallen_facing,
        fallen_unavailable(),
    );
    h.push_pair(
        keyframe_frame(snap, 1, vec![hero, fallen], UiSnapshotView::none()),
        staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);

    let hero_actor = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    let fallen_actor = h
        .actor(ClassicLiveActorRole::Fallen1)
        .expect("fallen actor");
    let expected_hero_dir = classic_facing(16, f64::from(hero_facing.x), f64::from(hero_facing.y))
        .expect("valid hero facing")
        .sprite_direction;
    let expected_fallen_dir =
        classic_facing(8, f64::from(fallen_facing.x), f64::from(fallen_facing.y))
            .expect("valid fallen facing")
            .sprite_direction;
    assert_eq!(hero_actor.info.direction, expected_hero_dir);
    assert_eq!(fallen_actor.info.direction, expected_fallen_dir);
    // Non-cardinal/vector facing maps through the actual 16/8 direction LUT
    // without being clamped or replaced by a single default direction.
    assert_eq!(expected_hero_dir, 15);
    assert_eq!(expected_fallen_dir, 0);

    let hero_foot = LogicalPoint::new(123.5, -45.25);
    let expected_hero_translation = sprite_bevy_translation(
        hero_foot,
        LogicalPoint::new(-13.0, -32.0),
        actor_depth_z(hero_foot.y).expect("hero depth"),
    )
    .expect("hero translation");
    assert_vec3_approx(hero_actor.transform, expected_hero_translation, 1e-5);
    assert_eq!(
        hero_actor.info.logical_center,
        hero_foot
            .checked_add(LogicalPoint::new(-13.0, -32.0))
            .expect("hero center")
    );

    let fallen_foot = LogicalPoint::new(-60.25, 50.5);
    let expected_fallen_translation = sprite_bevy_translation(
        fallen_foot,
        LogicalPoint::new(-1.0, -23.5),
        actor_depth_z(fallen_foot.y).expect("fallen depth"),
    )
    .expect("fallen translation");
    assert_vec3_approx(fallen_actor.transform, expected_fallen_translation, 1e-5);

    // A zero facing vector is a typed placement failure, not a default east.
    let snap2 = snapshot(1, 0, 2);
    let delta = delta_frame(
        snap2,
        snap,
        2,
        DeltaView {
            updates: vec![
                EntityUpdateView::new(PresentationEntityId {
                    slot: 1,
                    generation,
                })
                .with_facing(FacingView::new(0.0, 0.0)),
            ],
            ..DeltaView::empty()
        },
    );
    h.push_pair(
        delta,
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(
        matches!(
            h.status().error(),
            Some(ClassicLiveSceneError::Classic(
                ClassicSceneError::Placement(PlacementError::InvalidFacing { .. })
            ))
        ),
        "zero facing must fail typed, got {:?}",
        h.status().error()
    );
    assert_eq!(h.actor_snaps().len(), 0);

    // A full keyframe recovers.
    let snap3 = snapshot(1, 0, 3);
    let hero = hero_entity(
        1,
        generation,
        123.5,
        -45.25,
        FacingView::new(1.0, 0.0),
        hero_unavailable(),
    );
    h.push_pair(
        keyframe_frame(snap3, 3, vec![hero], UiSnapshotView::none()),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(
        h.actor(ClassicLiveActorRole::Hero).unwrap().info.direction,
        7
    );
}

#[test]
fn camera_follows_hero_foot_exactly_and_missing_floor_coverage_is_typed_and_sticky() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.camera_translation(), Some(Vec3::ZERO));

    // Inside bounded radius-8 coverage: camera eye is hero foot, not the
    // sprite center or the static probe origin.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation,
                    })
                    .with_position(PositionView::new(80.0, 40.0)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.camera_translation(), Some(Vec3::new(80.0, -40.0, 0.0)));
    let hero = h.actor(ClassicLiveActorRole::Hero).unwrap();
    assert_eq!(hero.info.foot_logical, LogicalPoint::new(80.0, 40.0));
    assert_eq!(hero.info.logical_center, LogicalPoint::new(67.0, 8.0));

    // Thousands of logical units away: camera still follows the accepted hero
    // foot exactly, while the bounded floor reports a typed error and never
    // fabricates new terrain.
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation,
                    })
                    .with_position(PositionView::new(4321.5, -1234.25)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert_eq!(
        h.camera_translation(),
        Some(Vec3::new(4321.5, 1234.25, 0.0))
    );
    let error = h.status().error().expect("missing floor coverage error");
    match error {
        ClassicLiveSceneError::MissingFloorCoverage { eye } => {
            assert_eq!(*eye, LogicalPoint::new(4321.5, -1234.25));
        }
        other => panic!("expected MissingFloorCoverage, got {other:?}"),
    }
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.floor_sprite_count(), 289);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap3));

    // Sticky across a later delta even when the hero returns into coverage.
    let snap4 = snapshot(1, 0, 4);
    h.push_pair(
        delta_frame(
            snap4,
            snap3,
            4,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation,
                    })
                    .with_position(PositionView::new(0.0, 0.0)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap4, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.floor_sprite_count(), 289);

    // A valid self-contained keyframe recovers.
    let snap5 = snapshot(1, 0, 5);
    h.push_pair(
        keyframe_frame(
            snap5,
            5,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap5, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.camera_translation(), Some(Vec3::ZERO));
}

#[test]
fn ui_pause_mode_switch_and_exact_fractional_clip_clocks_keep_typed_unavailable() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    let hero_id = PresentationEntityId {
        slot: 1,
        generation,
    };
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert_eq!(h.status().active().unwrap().hero_frame, 0);
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(0));

    // 12.5 fps * 0.1s = 1.25 source frames -> displayed frame 1 (floored).
    h.update(MS_100);
    assert_eq!(h.status().active().unwrap().hero_frame, 1);
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(2));
    // 1.25 + 1.5 = 2.75 source frames -> displayed frame 2 (exact fractional
    // playhead preserved across updates, not rounded to a tick).
    h.update(MS_120);
    assert_eq!(h.status().active().unwrap().hero_frame, 2);
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(5));
    let hero_neutral_frame = h.actor(ClassicLiveActorRole::Hero).unwrap();
    assert_eq!(hero_neutral_frame.info.frame, 2);
    let neutral_frame2_bytes = h.image_info(&hero_neutral_frame.sprite.image).unwrap().3;
    assert_eq!(
        neutral_frame2_bytes,
        stub_hero_rgba(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            4,
            2,
        )
    );

    // Mode switch via a matched sidecar on a routine accepted delta. Profile
    // identity change resets the playhead to 0 then advances 0.12s at 25 fps
    // -> exact frame 3. The bridge's typed animation remains unavailable and
    // the UI revision does not change for a motion-only state change.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(snap2, snap1, 2, DeltaView::empty()),
        staged_sidecar(snap2, ClassicHeroMode::Run, ClassicFallen1Mode::Nu),
    );
    h.update(MS_120);
    let active = h.status().active().unwrap();
    assert_eq!(
        active.hero_profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    assert_eq!(active.hero_frame, 3);
    assert_eq!(h.bridge().ui().revision, 0);
    assert_eq!(
        h.bridge().entity(hero_id).unwrap().animation(),
        hero_unavailable()
    );
    let run_actor = h.actor(ClassicLiveActorRole::Hero).unwrap();
    assert_eq!(run_actor.info.animation, hero_unavailable());
    assert_eq!(
        run_actor.info.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    let run_bytes = h.image_info(&run_actor.sprite.image).unwrap().3;
    assert_eq!(
        run_bytes,
        stub_hero_rgba(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run),
            4,
            3,
        )
    );
    assert_ne!(run_bytes, neutral_frame2_bytes);

    // Fallen1 remains typed unavailable too.
    let fallen_actor = h.actor(ClassicLiveActorRole::Fallen1).unwrap();
    assert_eq!(fallen_actor.info.animation, fallen_unavailable());

    // 25 fps * 0.04s = 1 frame -> frame 4.
    h.update(MS_40);
    assert_eq!(h.status().active().unwrap().hero_frame, 4);

    // Pause UI screen freezes the clip clock without changing revision.
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                ui: Some(UiSnapshotView::screen(1, 4)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap3, ClassicHeroMode::Run, ClassicFallen1Mode::Nu),
    );
    h.update(MS_1000);
    assert_eq!(h.status().active().unwrap().hero_frame, 4);
    assert_eq!(h.bridge().ui().revision, 1);
    assert_eq!(
        h.bridge().ui().screen,
        d2s_bevy::presentation::view::UiScreenView::Present { screen_id: 4 }
    );

    // Resume to HUD: playhead continues from the preserved fractional frame
    // (no reset), 0.04s at 25 fps -> frame 5.
    let snap4 = snapshot(1, 0, 4);
    h.push_pair(
        delta_frame(
            snap4,
            snap3,
            4,
            DeltaView {
                ui: Some(UiSnapshotView::screen(2, 2)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap4, ClassicHeroMode::Run, ClassicFallen1Mode::Nu),
    );
    h.update(MS_40);
    assert_eq!(h.status().active().unwrap().hero_frame, 5);
    assert_eq!(h.bridge().ui().revision, 2);

    // Level-up screen also pauses the clip clock.
    let snap5 = snapshot(1, 0, 5);
    h.push_pair(
        delta_frame(
            snap5,
            snap4,
            5,
            DeltaView {
                ui: Some(UiSnapshotView::screen(3, 3)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap5, ClassicHeroMode::Run, ClassicFallen1Mode::Nu),
    );
    h.update(MS_500);
    assert_eq!(h.status().active().unwrap().hero_frame, 5);
    // Resume to HUD: 0.04s -> frame 6.
    let snap6 = snapshot(1, 0, 6);
    h.push_pair(
        delta_frame(
            snap6,
            snap5,
            6,
            DeltaView {
                ui: Some(UiSnapshotView::screen(4, 2)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap6, ClassicHeroMode::Run, ClassicFallen1Mode::Nu),
    );
    h.update(MS_40);
    assert_eq!(h.status().active().unwrap().hero_frame, 6);
    assert_eq!(h.bridge().ui().revision, 4);
}

#[test]
fn live_clip_kernel_retime_and_selection_identity_only_on_actual_change() {
    let metadata = live_metadata();
    let nu = metadata
        .get(&ClassicLiveProfile::sorceress_empty(
            ClassicHeroMode::Neutral,
        ))
        .cloned()
        .expect("nu metadata");
    let rn = metadata
        .get(&ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run))
        .cloned()
        .expect("rn metadata");
    let mut clip = ClassicLiveClipState::new();
    assert_eq!(clip.select_count(), 0);
    assert_eq!(clip.update(&nu, None, 0.1).unwrap(), 1); // 1.25 -> 1
    assert_eq!(clip.select_count(), 1);
    assert!((clip.playhead_frames().unwrap() - 1.25).abs() < 1e-12);
    assert_eq!(clip.update(&nu, None, 0.12).unwrap(), 2); // 2.75 -> 2
    assert_eq!(clip.select_count(), 1);
    assert!((clip.playhead_frames().unwrap() - 2.75).abs() < 1e-12);
    // Identical metadata/sequence never reselects.
    assert_eq!(clip.update(&nu, None, 0.0).unwrap(), 2);
    assert_eq!(clip.select_count(), 1);
    // Accepted Known animation sequence change reselects/resets playhead.
    let known_sequence = Some(9);
    assert_eq!(clip.update(&nu, known_sequence, 0.0).unwrap(), 0);
    assert_eq!(clip.select_count(), 2);
    assert_eq!(clip.update(&nu, known_sequence, 0.08).unwrap(), 1);
    assert_eq!(clip.select_count(), 2);
    // Profile/mode change reselects/resets.
    assert_eq!(clip.update(&rn, known_sequence, 0.12).unwrap(), 3);
    assert_eq!(clip.select_count(), 3);
    assert_eq!(clip.selected_profile(), Some(rn.profile));
    assert_eq!(clip.update(&rn, known_sequence, 0.08).unwrap(), 5);
    assert_eq!(clip.select_count(), 3);

    // Retimed source metadata for the same closed profile changes fps
    // identity: selection triggers once and resets the playhead.
    let retimed = ClassicLiveAnimationMetadata::new(
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
        "STF-NU".to_string(),
        16,
        8,
        25.0,
        FrameEvents::new(),
    )
    .expect("retimed metadata");
    assert_eq!(clip.update(&retimed, none_sequence(), 0.0).unwrap(), 0);
    assert_eq!(clip.select_count(), 4);
    assert_eq!(clip.update(&retimed, none_sequence(), 0.12).unwrap(), 3);
    assert_eq!(clip.select_count(), 4);
    // Clear drops selection state for epoch/cache resets.
    clip.clear();
    assert_eq!(clip.select_count(), 0);
    assert!(clip.clock().is_none());
    let _ = metadata;
}

fn none_sequence() -> Option<u32> {
    None
}

#[test]
fn missing_stale_unknown_attack_and_bridge_errors_are_typed_sticky_until_keyframe() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let zombie_id = PresentationEntityId {
        slot: 3,
        generation,
    };
    let hero = || {
        hero_entity(
            1,
            generation,
            0.0,
            0.0,
            FacingView::new(0.0, 1.0),
            hero_unavailable(),
        )
    };
    let fallen = || {
        fallen_entity(
            2,
            generation,
            140.0,
            40.0,
            FacingView::new(0.0, 1.0),
            fallen_unavailable(),
        )
    };

    // Frame without a paired sidecar fails typed and does not render actors.
    let snap1 = snapshot(1, 0, 1);
    h.push_frame(keyframe_frame(
        snap1,
        1,
        vec![hero(), fallen()],
        UiSnapshotView::none(),
    ));
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::MissingMotionSidecar { snapshot }) if *snapshot == snap1
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    // Valid keyframe + matched sidecar recovers.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        keyframe_frame(snap2, 2, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);

    // Stale snapshot sidecar (same session/generation/tick but old snapshot)
    // fails typed; the bridge still accepted the delta, but actors are
    // retired and subsequent valid deltas cannot recover.
    let snap3 = snapshot(1, 0, 3);
    let stale_sidecar = ClassicHeroMotion::staged_fixture(
        ClassicLiveFixtureOpening::CanonicalFirstHand,
        snap2,
        Tick(3),
        ClassicHeroMode::Neutral,
        ClassicFallen1Mode::Nu,
    );
    h.push_pair(
        delta_frame(snap3, snap2, 3, DeltaView::empty()),
        stale_sidecar,
    );
    h.update(ZERO);
    assert!(
        matches!(
            h.status().error(),
            Some(ClassicLiveSceneError::MotionSnapshotMismatch { expected, got })
                if *expected == snap3 && *got == snap2
        ),
        "got {:?}",
        h.status().error()
    );
    assert_eq!(h.actor_snaps().len(), 0);
    let snap4 = snapshot(1, 0, 4);
    h.push_pair(
        delta_frame(snap4, snap3, 4, DeltaView::empty()),
        staged_sidecar(snap4, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0);

    // Valid full keyframe recovers.
    let snap5 = snapshot(1, 0, 5);
    h.push_pair(
        keyframe_frame(snap5, 5, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap5, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());

    // Explicit non-fixture stage is refused.
    let snap6 = snapshot(1, 0, 6);
    h.push_pair(
        keyframe_frame(snap6, 6, vec![hero(), fallen()], UiSnapshotView::none()),
        ClassicHeroMotion::not_staged_fixture(
            snap6,
            Tick(6),
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Nu,
        ),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::MotionStageNotStagedFixture { snapshot }) if *snapshot == snap6
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    let snap7 = snapshot(1, 0, 7);
    h.push_pair(
        keyframe_frame(snap7, 7, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap7, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());

    // Unknown Zombie actor fails typed; no fallback actor is rendered.
    let zombie = PresentationEntityView::new(
        zombie_id,
        PositionView::new(30.0, 40.0),
        fallen_unavailable(),
        AppearanceView::placeholder_with_variant(
            HARNESS_ZOMBIE_VISUAL,
            HARNESS_ZOMBIE_VARIANT,
            [0.3, 0.3, 0.3],
            [16.0, 16.0],
        ),
    )
    .with_facing(FacingView::new(0.0, 1.0));
    let snap8 = snapshot(1, 0, 8);
    h.push_pair(
        keyframe_frame(
            snap8,
            8,
            vec![hero(), fallen(), zombie],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap8, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::UnsupportedLiveActor { visual, variant })
            if *visual == HARNESS_ZOMBIE_VISUAL && *variant == HARNESS_ZOMBIE_VARIANT
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    // Retiring the zombie through a delta does not recover the sticky error.
    let snap9 = snapshot(1, 0, 9);
    h.push_pair(
        delta_frame(
            snap9,
            snap8,
            9,
            DeltaView {
                retired: vec![zombie_id],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap9, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0);

    let snap10 = snapshot(1, 0, 10);
    h.push_pair(
        keyframe_frame(snap10, 10, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap10, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());

    // Fallen1 attack requests are unsupported without exact typed source
    // attack timing/FPS and never fall back to NU.
    let snap11 = snapshot(1, 0, 11);
    h.push_pair(
        keyframe_frame(snap11, 11, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(
            snap11,
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Attack1,
        ),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::UnsupportedFallen1Attack {
            mode: ClassicFallen1Mode::Attack1
        })
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    let snap12 = snapshot(1, 0, 12);
    h.push_pair(
        keyframe_frame(snap12, 12, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap12, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());

    // Wrong typed animation availability reason on the bounded hero fails
    // typed rather than coercing to a default.
    let snap13 = snapshot(1, 0, 13);
    let wrong_hero = hero_entity(
        1,
        generation,
        0.0,
        0.0,
        FacingView::new(0.0, 1.0),
        fallen_unavailable(),
    );
    h.push_pair(
        keyframe_frame(
            snap13,
            13,
            vec![wrong_hero, fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap13, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Hero,
            ..
        })
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    let snap14 = snapshot(1, 0, 14);
    h.push_pair(
        keyframe_frame(snap14, 14, vec![hero(), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap14, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());

    // Unknown UI screen id fails typed.
    let snap15 = snapshot(1, 0, 15);
    h.push_pair(
        keyframe_frame(
            snap15,
            15,
            vec![hero(), fallen()],
            UiSnapshotView::screen(1, 99),
        ),
        staged_sidecar(snap15, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::UnknownUiScreen { error }) if error.screen_id == 99
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    let snap16 = snapshot(1, 0, 16);
    h.push_pair(
        keyframe_frame(
            snap16,
            16,
            vec![hero(), fallen()],
            UiSnapshotView::screen(2, 2),
        ),
        staged_sidecar(snap16, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());

    // Bridge rejection is a sticky typed error; keyframe recovery works.
    let requests_before_reject = h.requests.load(Ordering::SeqCst);
    let snap17 = snapshot(1, 0, 17);
    h.push_pair(
        delta_frame(snap17, snap15, 17, DeltaView::empty()),
        staged_sidecar(snap17, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::BridgeRejected { .. })
    ));
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(
        h.requests.load(Ordering::SeqCst),
        requests_before_reject + 1,
        "a bridge rejection should request exactly one recovery keyframe"
    );
    let snap18 = snapshot(1, 0, 18);
    h.push_pair(
        keyframe_frame(
            snap18,
            18,
            vec![hero(), fallen()],
            UiSnapshotView::screen(3, 2),
        ),
        staged_sidecar(snap18, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
}

#[test]
fn epoch_reset_retires_sprites_and_caches_without_id_reuse_and_cache_is_bounded() {
    let mut h = LiveHarness::stub();
    let gen0 = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![
                hero_entity(
                    1,
                    gen0,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    gen0,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    let actors = h.actor_snaps();
    assert_eq!(actors.len(), 2);
    let old_hero_entity = {
        let world = h.app.world_mut();
        let mut query = world.query::<(Entity, &ClassicLiveActorInfo)>();
        query
            .iter(world)
            .find(|(_, info)| info.role == ClassicLiveActorRole::Hero)
            .map(|(entity, _)| entity)
            .expect("hero entity")
    };
    let old_fallen_entity = {
        let world = h.app.world_mut();
        let mut query = world.query::<(Entity, &ClassicLiveActorInfo)>();
        query
            .iter(world)
            .find(|(_, info)| info.role == ClassicLiveActorRole::Fallen1)
            .map(|(entity, _)| entity)
            .expect("fallen entity")
    };
    assert_eq!(h.image_count(), 3);
    assert_eq!(h.atlas_count(), 2);
    let epoch_before = h.bridge().render_epoch();

    // Delta retire removes only that actor sprite/clip.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                retired: vec![PresentationEntityId {
                    slot: 2,
                    generation: gen0,
                }],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.status().active().unwrap().actor_count, 1);
    assert!(h.status().active().unwrap().fallen1_frame.is_none());
    assert!(!h.entity_exists(old_fallen_entity));
    assert_eq!(h.actor_snaps().len(), 1);
    assert_eq!(h.actor(ClassicLiveActorRole::Hero).unwrap().info.frame, 0);

    // Session/generation reset keyframe increments the renderer epoch, drops
    // all old actor sprites/caches and allocates fresh sprites for the new
    // presentation IDs (no mapping/ID reuse).
    let gen1 = GenerationId(1);
    let snap_new = snapshot(2, 1, 1);
    h.push_pair(
        keyframe_frame(
            snap_new,
            3,
            vec![
                hero_entity(
                    1,
                    gen1,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    gen1,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap_new, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert_eq!(h.bridge().render_epoch(), epoch_before + 1);
    assert!(h.status().is_active());
    let new_actors = h.actor_snaps();
    assert_eq!(new_actors.len(), 2);
    assert!(
        new_actors
            .iter()
            .all(|actor| actor.info.presentation_id.generation == gen1)
    );
    assert!(!h.entity_exists(old_hero_entity));
    let (new_hero_entity, new_fallen_entity) = {
        let world = h.app.world_mut();
        let mut query = world.query::<(Entity, &ClassicLiveActorInfo)>();
        let mut hero_entity = None;
        let mut fallen_entity = None;
        for (entity, info) in query.iter(world) {
            match info.role {
                ClassicLiveActorRole::Hero => hero_entity = Some(entity),
                ClassicLiveActorRole::Fallen1 => fallen_entity = Some(entity),
            }
        }
        (
            hero_entity.expect("new hero entity"),
            fallen_entity.expect("new fallen entity"),
        )
    };
    assert_ne!(new_hero_entity, old_hero_entity);
    assert_ne!(new_fallen_entity, old_fallen_entity);
    assert_eq!(h.image_count(), 3);
    assert_eq!(h.atlas_count(), 2);

    // Cycle enough unique hero frames/directions to force deterministic LRU
    // evictions. Both image and atlas asset stores stay bounded.
    let hero_facings = [
        (0.0, 1.0),
        (1.0, 1.0),
        (1.0, 0.0),
        (1.0, -1.0),
        (0.0, -1.0),
        (-1.0, -1.0),
        (-1.0, 0.0),
        (-1.0, 1.0),
    ];
    let mut prev = snap_new;
    for index in 0..40u64 {
        let seq = index + 2;
        let snap = snapshot(2, 1, seq);
        let (dx, dy) = hero_facings[(index as usize / 8) % hero_facings.len()];
        h.push_pair(
            delta_frame(
                snap,
                prev,
                0x80u8.wrapping_add(index as u8),
                DeltaView {
                    updates: vec![
                        EntityUpdateView::new(PresentationEntityId {
                            slot: 1,
                            generation: gen1,
                        })
                        .with_facing(FacingView::new(dx, dy)),
                    ],
                    ..DeltaView::empty()
                },
            ),
            staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
        );
        h.update(MS_80);
        assert!(h.status().is_active(), "cycle {index} must stay active");
        prev = snap;
    }
    assert!(
        h.image_count() <= 1 + MAX_LIVE_CACHED_PAGES + MAX_LIVE_CACHED_FRAMES,
        "image assets must stay bounded, got {}",
        h.image_count()
    );
    assert!(
        h.atlas_count() <= 1 + MAX_LIVE_CACHED_FRAMES,
        "atlas assets must stay bounded, got {}",
        h.atlas_count()
    );
    let current_actors = h.actor_snaps();
    assert_eq!(current_actors.len(), 2);
    for actor in &current_actors {
        assert!(h.image_info(&actor.sprite.image).is_some());
        assert_ne!(actor.sprite.image, Handle::<Image>::default());
        assert_eq!(actor.sprite.color, Color::WHITE);
        if let Some(atlas) = &actor.sprite.texture_atlas {
            assert!(h.atlas_info(&atlas.layout).is_some());
        }
    }
}

#[test]
fn first_bridge_error_stops_batch_leaves_paired_queue_and_earlier_keyframe_is_not_recovery() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let hero = |x: f32, y: f32| {
        hero_entity(
            1,
            generation,
            x,
            y,
            FacingView::new(0.0, 1.0),
            hero_unavailable(),
        )
    };
    let fallen = || {
        fallen_entity(
            2,
            generation,
            140.0,
            40.0,
            FacingView::new(0.0, 1.0),
            fallen_unavailable(),
        )
    };
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![hero(0.0, 0.0), fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.requests.load(Ordering::SeqCst), 0);
    assert_eq!(h.camera_translation(), Some(Vec3::ZERO));
    let epoch_before_error = h.bridge().render_epoch();

    // One update: wrong-base delta seq2 then another delta seq3, each with a
    // paired sidecar. The first error stops the batch: only the seq2 pair is
    // consumed, and the seq3 pair stays aligned at the queue front.
    let snap2 = snapshot(1, 0, 2);
    let snap3 = snapshot(1, 0, 3);
    let wrong_base = snapshot(1, 0, 99);
    h.push_pair(
        delta_frame(snap2, wrong_base, 2, DeltaView::empty()),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.push_pair(
        delta_frame(snap3, snap2, 3, DeltaView::empty()),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert_eq!(h.frames_left(), 1, "first error must stop the drain batch");
    assert_eq!(h.motions_left(), 1, "paired sidecar queue stays aligned");
    assert_eq!(
        h.requests.load(Ordering::SeqCst),
        1,
        "a bridge rejection requests exactly one recovery keyframe"
    );
    assert!(h.status().is_error());
    assert!(h.status().active().is_none());
    match h.status().error() {
        Some(ClassicLiveSceneError::BridgeRejected {
            rejection: FrameRejection::WrongBase { expected, got },
        }) => {
            assert_eq!(*expected, snap1);
            assert_eq!(*got, wrong_base);
        }
        other => panic!("expected typed WrongBase error, got {other:?}"),
    }
    assert_eq!(h.actor_snaps().len(), 0, "no stale actors while error");
    assert_eq!(
        h.image_count(),
        1,
        "visual caches are cleared on error; only the floor image remains"
    );
    assert_eq!(h.atlas_count(), 1);
    assert!(h.bridge().needs_keyframe());
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap1));
    assert_eq!(
        h.bridge().last_rejection(),
        Some(&FrameRejection::WrongBase {
            expected: snap1,
            got: wrong_base,
        })
    );

    // The earlier valid keyframe seq1 (still bridge accepted) must not prove
    // recovery: an update with no new keyframe stays error while the queued
    // delta pair is consumed in recovery mode without mutating bridge state.
    h.update(ZERO);
    assert_eq!(h.frames_left(), 0);
    assert_eq!(h.motions_left(), 0);
    assert!(h.status().is_error());
    assert_eq!(h.status().active(), None);
    assert_eq!(h.actor_snaps().len(), 0);
    assert!(h.bridge().needs_keyframe());
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap1));
    assert_eq!(h.requests.load(Ordering::SeqCst), 1, "no request spin");

    // A keyframe with a mismatched (earlier) sidecar must not be accepted or
    // clear the sticky error.
    let snap4 = snapshot(1, 0, 4);
    h.push_frame(keyframe_frame(
        snap4,
        4,
        vec![hero(0.0, 0.0), fallen()],
        UiSnapshotView::none(),
    ));
    h.push_motion(staged_sidecar(
        snap3,
        ClassicHeroMode::Neutral,
        ClassicFallen1Mode::Nu,
    ));
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.frames_left(), 0);
    assert_eq!(h.motions_left(), 0);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap1));
    assert!(h.bridge().needs_keyframe());
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::BridgeRejected {
            rejection: FrameRejection::WrongBase { .. }
        })
    ));

    // A new matching self-contained keyframe recovers only after full
    // validation/rendering and bumps the bridge renderer epoch (latch
    // recovery).
    let snap5 = snapshot(1, 0, 5);
    h.push_pair(
        keyframe_frame(
            snap5,
            5,
            vec![hero(80.0, 40.0), fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap5, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert!(h.status().error().is_none());
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap5));
    assert!(!h.bridge().needs_keyframe());
    assert_eq!(h.bridge().render_epoch(), epoch_before_error + 1);
    assert_eq!(h.camera_translation(), Some(Vec3::new(80.0, -40.0, 0.0)));
    assert_eq!(h.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn renderer_error_is_sticky_no_stale_actors_until_matching_keyframe_renders() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let hero_id = PresentationEntityId {
        slot: 1,
        generation,
    };
    let hero = |animation: ClientAnimationView| {
        hero_entity(
            1,
            generation,
            0.0,
            0.0,
            FacingView::new(0.0, 1.0),
            animation,
        )
    };
    let fallen = || {
        fallen_entity(
            2,
            generation,
            140.0,
            40.0,
            FacingView::new(0.0, 1.0),
            fallen_unavailable(),
        )
    };
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![hero(hero_unavailable()), fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);

    // The bridge accepts a Known(Cast) delta (valid client state), but the
    // bounded fixture refuses to fake a Neutral pose for Cast.
    let cast = known_animation(AnimSemanticView::Cast, 3);
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                updates: vec![EntityUpdateView::new(hero_id).with_animation(cast)],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap2));
    assert!(!h.bridge().needs_keyframe());
    assert_eq!(h.bridge().entity(hero_id).unwrap().animation(), cast);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Hero,
            got,
        }) if *got == cast
    ));
    assert!(h.status().active().is_none());
    assert_eq!(
        h.actor_snaps().len(),
        0,
        "old actors must not remain rendered as current while erroring"
    );
    assert_eq!(
        h.image_count(),
        1,
        "only the floor image remains while error"
    );
    assert_eq!(h.atlas_count(), 1);

    // A later valid delta is consumed in recovery mode but never clears the
    // error and never mutates accepted bridge state.
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(hero_id).with_position(PositionView::new(10.0, 20.0)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap2));
    assert_eq!(h.bridge().entity(hero_id).unwrap().animation(), cast);
    assert_eq!(
        h.requests.load(Ordering::SeqCst),
        1,
        "a renderer availability error requests a recovery keyframe once"
    );

    // A new keyframe accepted by the bridge but still failing renderer
    // validation stays error with no actor.
    let snap4 = snapshot(1, 0, 4);
    h.push_pair(
        keyframe_frame(snap4, 4, vec![hero(cast), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap4, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap4));
    assert_eq!(h.requests.load(Ordering::SeqCst), 1);

    // Only a matching keyframe that fully validates and renders clears it.
    let snap5 = snapshot(1, 0, 5);
    h.push_pair(
        keyframe_frame(
            snap5,
            5,
            vec![hero(hero_unavailable()), fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap5, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert!(h.status().error().is_none());
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap5));
    assert_eq!(h.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn known_hero_animation_is_bounded_to_matching_idle_or_move_and_preserved_exactly() {
    let harness_for = |animation: ClientAnimationView,
                       hero_mode: ClassicHeroMode,
                       fallen_animation: ClientAnimationView|
     -> LiveHarness {
        let mut h = LiveHarness::stub();
        let generation = GenerationId(0);
        let snap = snapshot(1, 0, 1);
        h.push_pair(
            keyframe_frame(
                snap,
                1,
                vec![
                    hero_entity(
                        1,
                        generation,
                        0.0,
                        0.0,
                        FacingView::new(0.0, 1.0),
                        animation,
                    ),
                    fallen_entity(
                        2,
                        generation,
                        140.0,
                        40.0,
                        FacingView::new(0.0, 1.0),
                        fallen_animation,
                    ),
                ],
                UiSnapshotView::none(),
            ),
            staged_sidecar(snap, hero_mode, ClassicFallen1Mode::Nu),
        );
        h.update(ZERO);
        h
    };

    // Known Idle matches Neutral and is preserved exactly.
    let idle = known_animation(AnimSemanticView::Idle, 5);
    let mut h = harness_for(idle, ClassicHeroMode::Neutral, fallen_unavailable());
    assert!(h.status().is_active());
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(hero.info.animation, idle);
    assert_eq!(
        hero.info.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
    );
    assert_eq!(hero.info.direction, 4);
    assert_eq!(hero.info.frame, 0);
    assert_eq!(
        h.bridge()
            .entity(PresentationEntityId {
                slot: 1,
                generation: GenerationId(0),
            })
            .unwrap()
            .animation(),
        idle
    );

    // Known Move matches Run and is preserved exactly.
    let moving = known_animation(AnimSemanticView::Move, 9);
    let mut h = harness_for(moving, ClassicHeroMode::Run, fallen_unavailable());
    assert!(h.status().is_active());
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(hero.info.animation, moving);
    assert_eq!(
        hero.info.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );

    // Every other known semantic or mismatched profile fails typed with no
    // actor and no fake pose.
    for (animation, hero_mode) in [
        (
            known_animation(AnimSemanticView::Cast, 1),
            ClassicHeroMode::Neutral,
        ),
        (
            known_animation(AnimSemanticView::Attack, 1),
            ClassicHeroMode::Run,
        ),
        (
            known_animation(AnimSemanticView::Hit, 1),
            ClassicHeroMode::Neutral,
        ),
        (
            known_animation(AnimSemanticView::Death, 1),
            ClassicHeroMode::Neutral,
        ),
        (
            known_animation(AnimSemanticView::Dead, 1),
            ClassicHeroMode::Neutral,
        ),
        (
            known_animation(AnimSemanticView::Spawn, 1),
            ClassicHeroMode::Run,
        ),
        (
            known_animation(AnimSemanticView::Interact, 1),
            ClassicHeroMode::Neutral,
        ),
        (
            known_animation(AnimSemanticView::Cast, 1),
            ClassicHeroMode::Run,
        ),
        (
            known_animation(AnimSemanticView::Idle, 5),
            ClassicHeroMode::Run,
        ),
        (
            known_animation(AnimSemanticView::Move, 9),
            ClassicHeroMode::Neutral,
        ),
    ] {
        let mut h = harness_for(animation, hero_mode, fallen_unavailable());
        assert!(
            h.status().is_error(),
            "case {animation:?} {hero_mode:?} must fail typed"
        );
        match h.status().error() {
            Some(ClassicLiveSceneError::AnimationAvailability {
                role: ClassicLiveActorRole::Hero,
                got,
            }) => assert_eq!(*got, animation),
            other => panic!(
                "expected AnimationAvailability Hero for {animation:?} {hero_mode:?}, got {other:?}"
            ),
        }
        assert_eq!(h.actor_snaps().len(), 0);
        assert_eq!(h.image_count(), 1);
        assert_eq!(h.atlas_count(), 1);
        assert!(h.bridge().accepted_snapshot().is_some());
        assert!(!h.bridge().needs_keyframe());
    }

    // Duration ticks inconsistent with the accepted source metadata (8 frames
    // at 12.5/25 fps are 19.2/9.6 canonical 30 Hz ticks, never an integer) are
    // rejected typed rather than bypassed.
    let mut idle_with_duration = known_state(AnimSemanticView::Idle, 5);
    idle_with_duration.duration_ticks = Some(30);
    let mut h = harness_for(
        ClientAnimationView::Known(idle_with_duration),
        ClassicHeroMode::Neutral,
        fallen_unavailable(),
    );
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Hero,
            ..
        })
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    // Non-default animation variant is not evidenced by the bounded fixture.
    let mut idle_with_variant = known_state(AnimSemanticView::Idle, 5);
    idle_with_variant.variant = 1;
    let mut h = harness_for(
        ClientAnimationView::Known(idle_with_variant),
        ClassicHeroMode::Neutral,
        fallen_unavailable(),
    );
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Hero,
            ..
        })
    ));
    assert_eq!(h.actor_snaps().len(), 0);

    // Fallen1 known animation is never accepted either.
    let mut h = harness_for(
        hero_unavailable(),
        ClassicHeroMode::Neutral,
        known_animation(AnimSemanticView::Idle, 1),
    );
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Fallen1,
            ..
        })
    ));
    assert_eq!(h.actor_snaps().len(), 0);
}

#[test]
fn bounded_motion_queue_rejects_overflow_typed_without_drop_or_reorder() {
    assert_eq!(MAX_LIVE_MOTION_QUEUE_CAPACITY, MAX_FRAMES_PER_UPDATE);
    assert_eq!(
        DEFAULT_LIVE_MOTION_QUEUE_CAPACITY,
        MAX_LIVE_MOTION_QUEUE_CAPACITY
    );

    let mut queue = ClassicLiveMotionQueue::new();
    assert_eq!(queue.capacity(), MAX_LIVE_MOTION_QUEUE_CAPACITY);
    assert!(queue.is_empty());
    for index in 0..MAX_LIVE_MOTION_QUEUE_CAPACITY as u64 {
        queue
            .push_back(staged_sidecar(
                snapshot(1, 0, index + 1),
                ClassicHeroMode::Neutral,
                ClassicFallen1Mode::Nu,
            ))
            .unwrap();
    }
    assert_eq!(queue.len(), MAX_LIVE_MOTION_QUEUE_CAPACITY);
    assert!(queue.is_full());
    assert_eq!(queue.remaining_capacity(), 0);
    let front_before = *queue.front().expect("front sidecar");
    let overflow = staged_sidecar(
        snapshot(9, 9, 9),
        ClassicHeroMode::Run,
        ClassicFallen1Mode::Nu,
    );
    assert!(matches!(
        queue.push_back(overflow),
        Err(ClassicLiveMotionQueueError::QueueFull { capacity })
            if capacity == MAX_LIVE_MOTION_QUEUE_CAPACITY
    ));
    assert_eq!(queue.len(), MAX_LIVE_MOTION_QUEUE_CAPACITY);
    assert_eq!(
        *queue.front().expect("front sidecar"),
        front_before,
        "overflow must not drop or reorder existing sidecars"
    );
    let popped = queue.next_motion().expect("front sidecar");
    assert_eq!(popped, front_before);
    assert_eq!(queue.len(), MAX_LIVE_MOTION_QUEUE_CAPACITY - 1);

    // 10000 pushes cannot grow the bounded queue past capacity.
    let mut queue = ClassicLiveMotionQueue::new();
    let mut accepted = 0usize;
    let mut rejected = 0usize;
    for index in 0..10_000u64 {
        match queue.push_back(staged_sidecar(
            snapshot(1, 0, index + 1),
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Nu,
        )) {
            Ok(()) => accepted += 1,
            Err(ClassicLiveMotionQueueError::QueueFull { capacity }) => {
                assert_eq!(capacity, MAX_LIVE_MOTION_QUEUE_CAPACITY);
                rejected += 1;
            }
            Err(other) => panic!("unexpected queue error {other:?}"),
        }
    }
    assert_eq!(accepted, MAX_LIVE_MOTION_QUEUE_CAPACITY);
    assert_eq!(rejected, 10_000 - MAX_LIVE_MOTION_QUEUE_CAPACITY);
    assert_eq!(queue.len(), MAX_LIVE_MOTION_QUEUE_CAPACITY);

    // Explicit fixed capacity boundaries fail typed outside 1..=MAX.
    assert!(matches!(
        ClassicLiveMotionQueue::with_capacity(0),
        Err(ClassicLiveMotionQueueError::InvalidCapacity { requested: 0, .. })
    ));
    assert!(matches!(
        ClassicLiveMotionQueue::with_capacity(MAX_LIVE_MOTION_QUEUE_CAPACITY + 1),
        Err(ClassicLiveMotionQueueError::InvalidCapacity { requested, .. })
            if requested == MAX_LIVE_MOTION_QUEUE_CAPACITY + 1
    ));
    let mut tiny = ClassicLiveMotionQueue::with_capacity(2).unwrap();
    let m1 = staged_sidecar(
        snapshot(1, 0, 1),
        ClassicHeroMode::Neutral,
        ClassicFallen1Mode::Nu,
    );
    let m2 = staged_sidecar(
        snapshot(1, 0, 2),
        ClassicHeroMode::Neutral,
        ClassicFallen1Mode::Nu,
    );
    let m3 = staged_sidecar(
        snapshot(1, 0, 3),
        ClassicHeroMode::Neutral,
        ClassicFallen1Mode::Nu,
    );
    tiny.push_back(m1).unwrap();
    tiny.push_back(m2).unwrap();
    assert!(matches!(
        tiny.push_back(m3),
        Err(ClassicLiveMotionQueueError::QueueFull { capacity: 2 })
    ));
    assert_eq!(tiny.len(), 2);
    assert_eq!(tiny.next_motion(), Some(m1));
    assert_eq!(tiny.next_motion(), Some(m2));
    assert_eq!(tiny.next_motion(), None);

    // The ClassicLiveMotionSource producer boundary forwards typed overflow
    // without dropping; non-queue cursors return a typed unsupported error.
    let mut source =
        ClassicLiveMotionSource::new(ClassicLiveMotionQueue::with_capacity(1).unwrap());
    source.try_push_motion(m1).unwrap();
    assert!(matches!(
        source.try_push_motion(m2),
        Err(ClassicLiveMotionQueueError::QueueFull { capacity: 1 })
    ));
    assert_eq!(source.next_motion(), Some(m1));
    assert_eq!(source.next_motion(), None);
    struct EmptyCursor;
    impl ClassicLiveMotionCursor for EmptyCursor {
        fn next_motion(&mut self) -> Option<ClassicHeroMotion> {
            None
        }
    }
    let mut source = ClassicLiveMotionSource::new(EmptyCursor);
    assert!(matches!(
        source.try_push_motion(m1),
        Err(ClassicLiveMotionQueueError::UnsupportedCursor)
    ));
}

#[test]
fn externally_latched_bridge_never_renders_or_leaves_stale_actors() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);

    // A bridge-side latch (for example a host-side recovery request) must
    // never leave actors rendered as current.
    h.app
        .world_mut()
        .resource_mut::<PresentationBridge>()
        .request_fresh_keyframe();
    h.update(ZERO);
    assert!(h.bridge().needs_keyframe());
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::BridgeNeedsKeyframe { snapshot })
            if *snapshot == Some(snap)
    ));
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.frames_left(), 0);
    assert_eq!(h.image_count(), 1);
    assert_eq!(
        h.requests.load(Ordering::SeqCst),
        1,
        "bridge keyframe request is forwarded once, not duplicated"
    );

    // No keyframe from the source: stays sticky without spinning.
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_eq!(h.requests.load(Ordering::SeqCst), 1);

    // A new matching keyframe recovers only after validation/rendering.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        keyframe_frame(
            snap2,
            2,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap2));
}

#[test]
fn renderer_error_stops_batch_before_later_frames_are_consumed() {
    let mut h = LiveHarness::stub();
    let generation = GenerationId(0);
    let hero = |animation: ClientAnimationView| {
        hero_entity(
            1,
            generation,
            0.0,
            0.0,
            FacingView::new(0.0, 1.0),
            animation,
        )
    };
    let fallen = || {
        fallen_entity(
            2,
            generation,
            140.0,
            40.0,
            FacingView::new(0.0, 1.0),
            fallen_unavailable(),
        )
    };
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![hero(hero_unavailable()), fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);

    // Same update: a keyframe whose hero Known(Cast) fails renderer validation
    // followed by a valid delta pair. The renderer error must stop the batch
    // before the later delta/sidecar pair is consumed.
    let cast = known_animation(AnimSemanticView::Cast, 2);
    let snap2 = snapshot(1, 0, 2);
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        keyframe_frame(snap2, 2, vec![hero(cast), fallen()], UiSnapshotView::none()),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.push_pair(
        delta_frame(snap3, snap2, 3, DeltaView::empty()),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Hero,
            got,
        }) if *got == cast
    ));
    assert_eq!(h.frames_left(), 1, "later delta pair must remain queued");
    assert_eq!(h.motions_left(), 1, "later sidecar must remain aligned");
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap2));
    assert_eq!(h.actor_snaps().len(), 0);

    // Recovery consumes/skips the queued delta without applying it or
    // clearing the error.
    h.update(ZERO);
    assert_eq!(h.frames_left(), 0);
    assert_eq!(h.motions_left(), 0);
    assert!(h.status().is_error());
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap2));
    assert_eq!(h.actor_snaps().len(), 0);

    // Only a matching keyframe that validates and renders recovers.
    let snap4 = snapshot(1, 0, 4);
    h.push_pair(
        keyframe_frame(
            snap4,
            4,
            vec![hero(hero_unavailable()), fallen()],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap4, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap4));
}

#[test]
fn timed_attack_maps_every_direction_and_mode_to_exact_stub_frames() {
    let generation = GenerationId(0);
    let facings = [
        (0.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (1.0, 1.0),
        (0.0, -1.0),
        (-1.0, 0.0),
        (1.0, 0.0),
        (-1.0, -1.0),
    ];
    for (mode_view, mode, clock, expected_frame) in [
        (
            TimedAttackModeView::A1,
            ClassicFallen1Mode::Attack1,
            9_000,
            7u32,
        ),
        (
            TimedAttackModeView::A2,
            ClassicFallen1Mode::Attack2,
            10_000,
            8u32,
        ),
    ] {
        let view = match mode_view {
            TimedAttackModeView::A1 => a1_view(clock),
            TimedAttackModeView::A2 => a2_view(clock),
        };
        assert_eq!(view.frame, expected_frame);
        let mut seen_directions = std::collections::BTreeSet::new();
        for (dx, dy) in facings {
            let mut h = LiveHarness::stub();
            let snap = snapshot(1, 0, 1);
            let facing = classic_facing(8, dx, dy).expect("classic facing");
            seen_directions.insert(facing.sprite_direction);
            h.push_pair(
                keyframe_frame(
                    snap,
                    1,
                    vec![
                        hero_entity(
                            1,
                            generation,
                            0.0,
                            0.0,
                            FacingView::new(0.0, 1.0),
                            hero_unavailable(),
                        ),
                        fallen_timed_entity(
                            2,
                            generation,
                            140.0,
                            40.0,
                            FacingView::new(dx as f32, dy as f32),
                            view,
                        ),
                    ],
                    UiSnapshotView::none(),
                ),
                staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
            );
            h.update(ZERO);
            assert!(
                h.status().is_active(),
                "{mode:?} facing ({dx},{dy}) must render: {:?}",
                h.status().error()
            );
            let active = *h.status().active().expect("active");
            let expected_profile = ClassicLiveProfile::fallen1(mode);
            assert_eq!(active.actor_count, 2);
            assert_eq!(active.fallen1_profile, Some(expected_profile));
            assert_eq!(active.fallen1_direction, Some(facing.sprite_direction));
            assert_eq!(active.fallen1_frame, Some(expected_frame));

            let actor = h
                .actor(ClassicLiveActorRole::Fallen1)
                .expect("fallen actor");
            assert_eq!(actor.info.profile, expected_profile);
            assert_eq!(actor.info.animation, timed_animation(view));
            assert_eq!(
                actor.info.visual_key,
                ClassicLiveVisualKey::new(
                    expected_profile,
                    facing.sprite_direction,
                    expected_frame
                )
            );
            assert_eq!(actor.info.direction, facing.sprite_direction);
            assert_eq!(actor.info.frame, expected_frame);
            assert_eq!(actor.info.foot_logical, LogicalPoint::new(140.0, 40.0));

            let (source, trim, frame_box) =
                stub_fallen_frame_geometry(mode, facing.sprite_direction, expected_frame);
            assert_eq!(actor.info.source_size, [source.width, source.height]);
            let center = packed_frame_center(trim, frame_box).expect("stub center");
            assert_eq!(actor.info.center_offset, center);
            assert_eq!(
                actor.info.logical_center,
                LogicalPoint::new(140.0, 40.0).checked_add(center).unwrap()
            );
            let expected_translation = sprite_bevy_translation(
                LogicalPoint::new(140.0, 40.0),
                center,
                actor_depth_z(40.0).expect("depth"),
            )
            .expect("translation");
            assert_vec3_approx(actor.transform, expected_translation, 1e-5);
            let atlas = actor
                .sprite
                .texture_atlas
                .as_ref()
                .expect("attack uses page atlas");
            assert_eq!(atlas.index, 0);
            let (page_size, rects) = h.atlas_info(&atlas.layout).expect("atlas");
            assert_eq!(page_size, UVec2::new(64, 64));
            assert_eq!(rects.len(), 1);
            assert_eq!(rects[0].min, UVec2::new(source.x, source.y));
            assert_eq!(
                rects[0].max,
                UVec2::new(source.x + source.width, source.y + source.height)
            );
            assert_eq!(h.actor_snaps().len(), 2);
        }
        assert_eq!(
            seen_directions.into_iter().collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4, 5, 6, 7],
            "all 8 classic directions must be exercised through classic_facing"
        );
    }
}

#[test]
fn timed_attack_clock_examples_events_completion_and_chilled_steps_are_exact() {
    let generation = GenerationId(0);
    let cases = [
        (TimedAttackModeView::A1, 8_000, 6u32, false),
        (TimedAttackModeView::A1, 9_000, 7u32, true),
        (TimedAttackModeView::A1, 11_000, 9, true),
        (TimedAttackModeView::A1, 11_999, 9, true),
        // Chilled clock can advance 500 source units per tick.
        (TimedAttackModeView::A1, 8_500, 7, true),
        (TimedAttackModeView::A1, 9_500, 7, true),
        (TimedAttackModeView::A1, 10_500, 8, true),
        (TimedAttackModeView::A2, 9_000, 7, false),
        (TimedAttackModeView::A2, 10_000, 8, true),
        (TimedAttackModeView::A2, 17_000, 14, true),
        (TimedAttackModeView::A2, 17_999, 14, true),
        (TimedAttackModeView::A2, 9_500, 7, false),
        (TimedAttackModeView::A2, 10_500, 8, true),
    ];
    for (mode_view, clock, expected_frame, expected_event) in cases {
        let view = match mode_view {
            TimedAttackModeView::A1 => a1_view(clock),
            TimedAttackModeView::A2 => a2_view(clock),
        };
        assert_eq!(view.frame, expected_frame, "{mode_view:?} clock {clock}");
        assert_eq!(
            view.event_fired, expected_event,
            "{mode_view:?} clock {clock}"
        );
        let mode = match mode_view {
            TimedAttackModeView::A1 => ClassicFallen1Mode::Attack1,
            TimedAttackModeView::A2 => ClassicFallen1Mode::Attack2,
        };
        let mut h = LiveHarness::stub();
        let snap = snapshot(1, 0, 1);
        h.push_pair(
            keyframe_frame(
                snap,
                1,
                vec![
                    hero_entity(
                        1,
                        generation,
                        0.0,
                        0.0,
                        FacingView::new(0.0, 1.0),
                        hero_unavailable(),
                    ),
                    fallen_timed_entity(
                        2,
                        generation,
                        140.0,
                        40.0,
                        FacingView::new(0.0, 1.0),
                        view,
                    ),
                ],
                UiSnapshotView::none(),
            ),
            staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
        );
        h.update(ZERO);
        assert!(
            h.status().is_active(),
            "{mode_view:?} clock {clock}: {:?}",
            h.status().error()
        );
        let active = *h.status().active().unwrap();
        assert_eq!(
            active.fallen1_profile,
            Some(ClassicLiveProfile::fallen1(mode))
        );
        assert_eq!(active.fallen1_frame, Some(expected_frame));
        let actor = h
            .actor(ClassicLiveActorRole::Fallen1)
            .expect("fallen actor");
        assert_eq!(actor.info.animation, timed_animation(view));
        assert_eq!(actor.info.frame, expected_frame);
        let (source, _, _) = stub_fallen_frame_geometry(
            mode,
            classic_facing(8, 0.0, 1.0).unwrap().sprite_direction,
            expected_frame,
        );
        let atlas = actor.sprite.texture_atlas.as_ref().expect("attack atlas");
        let (_, rects) = h.atlas_info(&atlas.layout).expect("attack atlas layout");
        assert_eq!(rects[0].min, UVec2::new(source.x, source.y));
        assert_eq!(
            rects[0].max,
            UVec2::new(source.x + source.width, source.y + source.height)
        );
    }
    assert_eq!(FALLEN1_ATTACK1_FRAMES_PER_DIRECTION, 10);
    assert_eq!(FALLEN1_ATTACK1_EVENT_FRAME, 7);
    assert_eq!(FALLEN1_ATTACK2_FRAMES_PER_DIRECTION, 15);
    assert_eq!(FALLEN1_ATTACK2_EVENT_FRAME, 8);

    // Completion clocks are outside the active authoritative timed-attack
    // domain for both the canonical constructor and the bridge/renderer.
    let a1_rate = TimedAttackFrameRate::new(25, 1).unwrap();
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A1, a1_rate, 10, 7, 12_000).unwrap_err(),
        d2s_client_api::TimedAttackError::ActionClockPastCompletion { units: 12_000 }
    );
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A2, a1_rate, 15, 8, 18_000).unwrap_err(),
        d2s_client_api::TimedAttackError::ActionClockPastCompletion { units: 18_000 }
    );

    // Non-canonical raw timed states (past completion, frame/event mismatch,
    // non-reduced rate, zero fps) are rejected by the bridge atomically: no
    // accepted snapshot and no actor sprites.
    let valid_a1 = a1_view(9_000);
    let invalid_views = [
        (
            "A1 completion",
            TimedAttackView {
                action_clock_units: 12_000,
                frame: 9,
                event_fired: true,
                ..valid_a1
            },
        ),
        (
            "A2 completion",
            TimedAttackView {
                mode: TimedAttackModeView::A2,
                frames_per_direction: 15,
                event_frame: 8,
                action_clock_units: 18_000,
                frame: 14,
                event_fired: true,
                ..valid_a1
            },
        ),
        (
            "frame mismatch",
            TimedAttackView {
                frame: 6,
                ..valid_a1
            },
        ),
        (
            "event flag mismatch",
            TimedAttackView {
                event_fired: false,
                ..valid_a1
            },
        ),
        (
            "non-reduced rate",
            TimedAttackView {
                fps_numerator: 50,
                fps_denominator: 2,
                ..valid_a1
            },
        ),
        (
            "zero fps numerator",
            TimedAttackView {
                fps_numerator: 0,
                ..valid_a1
            },
        ),
        (
            "zero fps denominator",
            TimedAttackView {
                fps_denominator: 0,
                ..valid_a1
            },
        ),
        (
            "frame out of bounds",
            TimedAttackView {
                frame: 10,
                ..valid_a1
            },
        ),
        (
            "event frame out of bounds",
            TimedAttackView {
                event_frame: 10,
                ..valid_a1
            },
        ),
    ];
    for (name, invalid) in invalid_views {
        let mut h = LiveHarness::stub();
        let snap = snapshot(1, 0, 1);
        h.push_pair(
            keyframe_frame(
                snap,
                1,
                vec![
                    hero_entity(
                        1,
                        generation,
                        0.0,
                        0.0,
                        FacingView::new(0.0, 1.0),
                        hero_unavailable(),
                    ),
                    fallen_timed_entity(
                        2,
                        generation,
                        140.0,
                        40.0,
                        FacingView::new(0.0, 1.0),
                        invalid,
                    ),
                ],
                UiSnapshotView::none(),
            ),
            staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
        );
        h.update(ZERO);
        assert!(
            matches!(
                h.status().error(),
                Some(ClassicLiveSceneError::BridgeRejected {
                    rejection: FrameRejection::InvalidAnimation
                })
            ),
            "{name}: got {:?}",
            h.status().error()
        );
        assert_eq!(h.actor_snaps().len(), 0, "{name}");
        assert_eq!(h.bridge().accepted_snapshot(), None, "{name}");
        assert!(h.bridge().needs_keyframe(), "{name}");
    }
}

#[test]
fn timed_attack_holds_across_render_deltas_pause_keyframes_and_retire() {
    let generation = GenerationId(0);
    let hero_id = PresentationEntityId {
        slot: 1,
        generation,
    };
    let fallen_id = PresentationEntityId {
        slot: 2,
        generation,
    };
    let view_a1 = a1_view(9_000);
    let view_a1_next = a1_view(10_500);
    let view_a2 = a2_view(10_000);
    let mut h = LiveHarness::stub();
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    view_a1,
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h.status().active().expect("active attack");
    assert_eq!(
        active.fallen1_profile,
        Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
    );
    assert_eq!(active.fallen1_frame, Some(7));
    let source7 = {
        let actor = h.actor(ClassicLiveActorRole::Fallen1).unwrap();
        assert_eq!(actor.info.animation, timed_animation(view_a1));
        let (source, _, _) =
            stub_fallen_frame_geometry(ClassicFallen1Mode::Attack1, actor.info.direction, 7);
        source
    };

    // Arbitrarily different/larger render Time deltas must never advance or
    // restart the absolute accepted attack frame.
    for step in [
        MS_40,
        MS_500,
        MS_1000,
        Duration::from_secs(10),
        Duration::from_secs(3_600),
    ] {
        h.update(step);
        let active = *h.status().active().expect("active attack");
        assert_eq!(active.fallen1_frame, Some(7), "step {step:?}");
        let actor = h.actor(ClassicLiveActorRole::Fallen1).unwrap();
        assert_eq!(actor.info.frame, 7);
        assert_eq!(actor.info.animation, timed_animation(view_a1));
        let atlas = actor.sprite.texture_atlas.as_ref().unwrap();
        let (_, rects) = h.atlas_info(&atlas.layout).unwrap();
        assert_eq!(
            (rects[0].min, rects[0].max),
            (
                UVec2::new(source7.x, source7.y),
                UVec2::new(source7.x + source7.width, source7.y + source7.height)
            )
        );
    }

    // UI pause holds the absolute accepted frame too.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                ui: Some(UiSnapshotView::screen(1, 4)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(Duration::from_millis(5000));
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(7));
    h.update(Duration::from_secs(3600));
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(7));

    // Changing the authoritative clock/frame moves the attack exactly.
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(fallen_id).with_animation(timed_animation(view_a1_next)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h.status().active().expect("active attack next frame");
    assert_eq!(active.fallen1_frame, Some(8));
    let actor = h.actor(ClassicLiveActorRole::Fallen1).unwrap();
    assert_eq!(actor.info.animation, timed_animation(view_a1_next));
    assert_eq!(actor.info.frame, 8);
    let (source8, _, _) =
        stub_fallen_frame_geometry(ClassicFallen1Mode::Attack1, actor.info.direction, 8);
    assert_ne!(source7, source8);
    let atlas = actor.sprite.texture_atlas.as_ref().unwrap();
    let (_, rects) = h.atlas_info(&atlas.layout).unwrap();
    assert_eq!(rects[0].min, UVec2::new(source8.x, source8.y));

    // A fresh keyframe carrying the same absolute source state after an
    // exponentially delayed render time shows that absolute frame, never 0.
    let snap4 = snapshot(1, 0, 4);
    h.push_pair(
        keyframe_frame(
            snap4,
            4,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    view_a1_next,
                ),
            ],
            UiSnapshotView::screen(2, 2),
        ),
        staged_sidecar(snap4, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(Duration::from_secs(123_456));
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(8));
    assert_eq!(
        h.actor(ClassicLiveActorRole::Fallen1)
            .unwrap()
            .info
            .animation,
        timed_animation(view_a1_next)
    );

    // Switching authoritative mode A1 -> A2 selects the real A2 profile and
    // its absolute frame exactly.
    let snap5 = snapshot(1, 0, 5);
    h.push_pair(
        delta_frame(
            snap5,
            snap4,
            5,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(fallen_id).with_animation(timed_animation(view_a2)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap5, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h.status().active().expect("A2 active");
    assert_eq!(
        active.fallen1_profile,
        Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2))
    );
    assert_eq!(active.fallen1_frame, Some(8));
    let actor = h.actor(ClassicLiveActorRole::Fallen1).unwrap();
    assert_eq!(
        actor.info.profile,
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2)
    );
    assert_eq!(actor.info.animation, timed_animation(view_a2));

    // Authoritative life-cycle retirement removes the fallen sprite entirely;
    // no fake death pose or stale attack frame remains.
    let snap6 = snapshot(1, 0, 6);
    h.push_pair(
        delta_frame(
            snap6,
            snap5,
            6,
            DeltaView {
                retired: vec![fallen_id],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap6, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h.status().active().expect("hero-only active");
    assert_eq!(active.actor_count, 1);
    assert_eq!(active.fallen1_profile, None);
    assert_eq!(active.fallen1_direction, None);
    assert_eq!(active.fallen1_frame, None);
    let snaps = h.actor_snaps();
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].info.role, ClassicLiveActorRole::Hero);
    assert_eq!(
        h.bridge().entity(fallen_id),
        None,
        "retired actor is gone from the bridge too"
    );
    assert_eq!(
        h.bridge().entity(hero_id).map(|entity| entity.id()),
        Some(hero_id)
    );
    for (_, floor, actor) in h.all_sprites() {
        assert!(floor.is_some() || actor.is_some());
        if let Some(actor) = actor {
            assert_eq!(actor.role, ClassicLiveActorRole::Hero);
        }
    }

    // Fresh keyframe with a new live actor slot carrying real timed attack
    // resynchronizes cleanly; the retired slot remains tombstoned.
    let snap7 = snapshot(1, 0, 7);
    h.push_pair(
        keyframe_frame(
            snap7,
            7,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(
                    3,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    view_a2,
                ),
            ],
            UiSnapshotView::screen(3, 2),
        ),
        staged_sidecar(snap7, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h
        .status()
        .active()
        .unwrap_or_else(|| panic!("resynced attack: {:?}", h.status().error()));
    assert_eq!(active.actor_count, 2);
    assert_eq!(active.fallen1_frame, Some(8));
    assert_eq!(h.bridge().entity(fallen_id), None);
    assert!(
        h.bridge()
            .entity(PresentationEntityId {
                slot: 3,
                generation
            })
            .is_some()
    );
}

#[test]
fn timed_attack_uses_exact_fps_provenance_not_display_f64_or_clip_elapsed() {
    let generation = GenerationId(0);
    let mut metadata = live_metadata();
    // Deliberately perturb only the display-only f64 while keeping the exact
    // source rational 25/1. Attack frame selection must not use the f64.
    metadata.insert(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1".to_string(),
            8,
            10,
            24.0,
            FrameEvents::from([(7, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(ExactSourceFps::new(25, 1).unwrap())
        .unwrap(),
    );
    let view = a1_view(9_000);
    let mut h = LiveHarness::with_prepared(prepared_from_metadata(metadata).unwrap());
    let snap = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(2, generation, 140.0, 40.0, FacingView::new(0.0, 1.0), view),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h
        .status()
        .active()
        .unwrap_or_else(|| panic!("exact provenance attack: {:?}", h.status().error()));
    assert_eq!(active.fallen1_frame, Some(7));
    let actor = h.actor(ClassicLiveActorRole::Fallen1).unwrap();
    assert_eq!(actor.info.frame, 7);
    assert_eq!(actor.info.animation, timed_animation(view));
    // Large render deltas still do not move the absolute attack frame through
    // the display-only f64 clip clock.
    h.update(Duration::from_secs(3600));
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(7));
    assert_eq!(
        h.actor(ClassicLiveActorRole::Fallen1).unwrap().info.frame,
        7
    );
}

fn assert_no_actor_sprites(h: &mut LiveHarness) {
    assert!(h.status().active().is_none());
    assert!(h.status().is_error());
    assert_eq!(h.actor_snaps().len(), 0, "no stale actor sprite remains");
    assert_eq!(h.floor_sprite_count(), CLASSIC_LIVE_FLOOR_CELLS);
    for (sprite, floor, actor) in h.all_sprites() {
        assert_ne!(sprite.image, Handle::<Image>::default());
        assert_eq!(sprite.color, Color::WHITE);
        assert!(floor.is_some());
        assert!(actor.is_none(), "no hidden actor sprite inside error state");
    }
}

#[test]
fn timed_attack_sidecar_override_and_non_timed_states_are_typed_errors() {
    let generation = GenerationId(0);
    let view_a1 = a1_view(9_000);
    let build = |fallen_animation: ClientAnimationView,
                 sidecar_mode: ClassicFallen1Mode,
                 zombie: bool|
     -> LiveHarness {
        let mut h = LiveHarness::stub();
        let snap = snapshot(1, 0, 1);
        let actor = if zombie {
            PresentationEntityView::new(
                PresentationEntityId {
                    slot: 3,
                    generation,
                },
                PositionView::new(30.0, 40.0),
                fallen_animation,
                AppearanceView::placeholder_with_variant(
                    HARNESS_ZOMBIE_VISUAL,
                    HARNESS_ZOMBIE_VARIANT,
                    [0.3, 0.3, 0.3],
                    [16.0, 16.0],
                ),
            )
            .with_facing(FacingView::new(0.0, 1.0))
        } else {
            fallen_entity(
                2,
                generation,
                140.0,
                40.0,
                FacingView::new(0.0, 1.0),
                fallen_animation,
            )
        };
        h.push_pair(
            keyframe_frame(
                snap,
                1,
                vec![
                    hero_entity(
                        1,
                        generation,
                        0.0,
                        0.0,
                        FacingView::new(0.0, 1.0),
                        hero_unavailable(),
                    ),
                    actor,
                ],
                UiSnapshotView::none(),
            ),
            staged_sidecar(snap, ClassicHeroMode::Neutral, sidecar_mode),
        );
        h.update(ZERO);
        h
    };

    // The sidecar can never request/select an attack, even when its mode
    // coincidentally matches the actor's TimedAttack data.
    for sidecar_mode in [ClassicFallen1Mode::Attack1, ClassicFallen1Mode::Attack2] {
        for animation in [fallen_unavailable(), timed_animation(view_a1)] {
            let mut h = build(animation, sidecar_mode, false);
            assert!(
                matches!(
                    h.status().error(),
                    Some(ClassicLiveSceneError::UnsupportedFallen1Attack { mode })
                        if *mode == sidecar_mode
                ),
                "sidecar {sidecar_mode:?} animation {animation:?}: got {:?}",
                h.status().error()
            );
            assert_no_actor_sprites(&mut h);
        }
    }

    // A fresh keyframe with the bounded Nu sidecar and the same authoritative
    // TimedAttack state recovers and shows the exact absolute frame.
    let mut h = build(timed_animation(view_a1), ClassicFallen1Mode::Attack1, false);
    assert!(h.status().is_error());
    assert_no_actor_sprites(&mut h);
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        keyframe_frame(
            snap2,
            2,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    view_a1,
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h
        .status()
        .active()
        .unwrap_or_else(|| panic!("recovered attack: {:?}", h.status().error()));
    assert_eq!(
        active.fallen1_profile,
        Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
    );
    assert_eq!(active.fallen1_frame, Some(7));

    // Hero TimedAttack is typed unsupported, never idle or a fake pose.
    let mut h = LiveHarness::stub();
    let snap = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    timed_animation(view_a1),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::AnimationAvailability {
            role: ClassicLiveActorRole::Hero,
            got,
        }) if *got == timed_animation(view_a1)
    ));
    assert_no_actor_sprites(&mut h);

    // Fallen1 known death/cast/attack/hit/etc and the wrong unavailable reason
    // stay typed errors, never idle.
    for semantic in [
        AnimSemanticView::Attack,
        AnimSemanticView::Cast,
        AnimSemanticView::Hit,
        AnimSemanticView::Death,
        AnimSemanticView::Dead,
        AnimSemanticView::Spawn,
        AnimSemanticView::Interact,
    ] {
        let animation = known_animation(semantic, 1);
        let mut h = build(animation, ClassicFallen1Mode::Nu, false);
        assert!(
            matches!(
                h.status().error(),
                Some(ClassicLiveSceneError::AnimationAvailability {
                    role: ClassicLiveActorRole::Fallen1,
                    got,
                }) if *got == animation
            ),
            "semantic {semantic:?}: got {:?}",
            h.status().error()
        );
        assert_no_actor_sprites(&mut h);
    }
    for wrong in [
        hero_unavailable(),
        ClientAnimationView::Known(known_state(AnimSemanticView::Idle, 1)),
    ] {
        let mut h = build(wrong, ClassicFallen1Mode::Nu, false);
        assert!(
            matches!(
                h.status().error(),
                Some(ClassicLiveSceneError::AnimationAvailability {
                    role: ClassicLiveActorRole::Fallen1,
                    ..
                })
            ),
            "wrong fallen animation {wrong:?}: got {:?}",
            h.status().error()
        );
        assert_no_actor_sprites(&mut h);
    }

    // Unsupported Zombie appearance stays typed even with valid timed metadata.
    let mut h = build(timed_animation(view_a1), ClassicFallen1Mode::Nu, true);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::UnsupportedLiveActor { visual, variant })
            if *visual == HARNESS_ZOMBIE_VISUAL && *variant == HARNESS_ZOMBIE_VARIANT
    ));
    assert_no_actor_sprites(&mut h);

    // A Fallen1 sidecar A1/A2 value is not a real source mode; parsing stays
    // closed (pseudo mode names fail typed).
    for pseudo in ["DD", "SC", "A3", "a1", "attack"] {
        assert!(matches!(
            ClassicFallen1Mode::from_mode_code(pseudo),
            Err(ClassicSceneError::UnsupportedLivePose { .. })
        ));
    }
}

#[test]
fn invalid_timed_attack_resource_metadata_fails_typed_without_stale_sprites() {
    let generation = GenerationId(0);
    let view_a1 = a1_view(9_000);
    let view_a2 = a2_view(10_000);
    let run = |prepared: PreparedClassicLiveScene, view: TimedAttackView| -> LiveHarness {
        let mut h = LiveHarness::with_prepared(prepared);
        let snap = snapshot(1, 0, 1);
        h.push_pair(
            keyframe_frame(
                snap,
                1,
                vec![
                    hero_entity(
                        1,
                        generation,
                        0.0,
                        0.0,
                        FacingView::new(0.0, 1.0),
                        hero_unavailable(),
                    ),
                    fallen_timed_entity(
                        2,
                        generation,
                        140.0,
                        40.0,
                        FacingView::new(0.0, 1.0),
                        view,
                    ),
                ],
                UiSnapshotView::none(),
            ),
            staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
        );
        h.update(ZERO);
        h
    };
    let fallback_a1 =
        |metadata: &mut BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>| {
            metadata.insert(
                ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
                ClassicLiveAnimationMetadata::new(
                    ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
                    "fallen1-A1".to_string(),
                    8,
                    10,
                    25.0,
                    FrameEvents::from([(7, 1)]),
                )
                .unwrap()
                .with_exact_source_fps(ExactSourceFps::new(25, 1).unwrap())
                .unwrap(),
            );
        };

    // 1) Mismatched exact rational fps (metadata says 30/1, protocol 25/1).
    let mut metadata = live_metadata();
    metadata.insert(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1".to_string(),
            8,
            10,
            30.0,
            FrameEvents::from([(7, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(ExactSourceFps::new(30, 1).unwrap())
        .unwrap(),
    );
    let mut h = run(prepared_from_metadata(metadata).unwrap(), view_a1);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::TimedAttack {
            profile,
            reason: ClassicTimedAttackError::FpsMismatch,
        }) if *profile == ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1)
    ));
    assert_no_actor_sprites(&mut h);
    let accepted_after_error = h.bridge().accepted_snapshot();
    // A later delta cannot recover; only a fresh valid self-contained keyframe
    // carrying exact matching A2 source state recovers and renders.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(snap2, snapshot(1, 0, 1), 2, DeltaView::empty()),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    assert_no_actor_sprites(&mut h);
    assert_eq!(h.bridge().accepted_snapshot(), accepted_after_error);
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        keyframe_frame(
            snap3,
            3,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    view_a2,
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = *h
        .status()
        .active()
        .unwrap_or_else(|| panic!("valid A2 recovery: {:?}", h.status().error()));
    assert_eq!(
        active.fallen1_profile,
        Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2))
    );
    assert_eq!(active.fallen1_frame, Some(8));

    // 2) Resource event map disagrees with the pinned event frame.
    let mut metadata = live_metadata();
    metadata.insert(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1".to_string(),
            8,
            10,
            25.0,
            FrameEvents::from([(8, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(ExactSourceFps::new(25, 1).unwrap())
        .unwrap(),
    );
    let mut h = run(prepared_from_metadata(metadata).unwrap(), view_a1);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::TimedAttack {
            reason: ClassicTimedAttackError::EventFrameMismatch,
            ..
        })
    ));
    assert_no_actor_sprites(&mut h);

    // 3) Resource frame layout disagrees with the pinned A1 10-frame layout.
    let mut metadata = live_metadata();
    metadata.insert(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1".to_string(),
            8,
            9,
            25.0,
            FrameEvents::from([(7, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(ExactSourceFps::new(25, 1).unwrap())
        .unwrap(),
    );
    let mut h = run(prepared_from_metadata(metadata).unwrap(), view_a1);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::TimedAttack {
            reason: ClassicTimedAttackError::LayoutMismatch,
            ..
        })
    ));
    assert_no_actor_sprites(&mut h);

    // 4) Protocol frames_per_direction disagrees with the validated layout.
    let mismatch_frames = timed_view(TimedAttackModeView::A1, 9, 7, 25, 1, 9_000);
    assert_eq!(mismatch_frames.frame, 7);
    let mut h = run(synthetic_prepared(), mismatch_frames);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::TimedAttack {
            reason: ClassicTimedAttackError::FramesPerDirectionMismatch,
            ..
        })
    ));
    assert_no_actor_sprites(&mut h);

    // 5) Protocol event frame disagrees with the validated event map.
    let mismatch_event = timed_view(TimedAttackModeView::A1, 10, 8, 25, 1, 9_000);
    assert!(!mismatch_event.event_fired);
    let mut h = run(synthetic_prepared(), mismatch_event);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::TimedAttack {
            reason: ClassicTimedAttackError::EventFrameMismatch,
            ..
        })
    ));
    assert_no_actor_sprites(&mut h);

    // 6) Display-only f64 provenance without exact rational is rejected.
    let mut metadata = live_metadata();
    metadata.insert(
        ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
        ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1".to_string(),
            8,
            10,
            25.0,
            FrameEvents::from([(7, 1)]),
        )
        .unwrap(),
    );
    let mut h = run(prepared_from_metadata(metadata).unwrap(), view_a1);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::TimedAttack {
            reason: ClassicTimedAttackError::MissingExactFps,
            ..
        })
    ));
    assert_no_actor_sprites(&mut h);

    // 7) Invalid/missing prepared resource metadata fails typed at preparation.
    let mut metadata = live_metadata();
    fallback_a1(&mut metadata);
    let bad_directions = {
        let mut map = metadata.clone();
        map.insert(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            ClassicLiveAnimationMetadata::new(
                ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
                "fallen1-A1".to_string(),
                7,
                10,
                25.0,
                FrameEvents::from([(7, 1)]),
            )
            .unwrap()
            .with_exact_source_fps(ExactSourceFps::new(25, 1).unwrap())
            .unwrap(),
        );
        map
    };
    assert!(matches!(
        prepared_from_metadata(bad_directions),
        Err(ClassicLiveSceneError::InvalidPreparedScene { .. })
    ));
    let mut missing_a1 = metadata.clone();
    missing_a1.remove(&ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1));
    assert!(matches!(
        prepared_from_metadata(missing_a1),
        Err(ClassicLiveSceneError::MissingAnimationMetadata { profile })
            if profile == ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1)
    ));
    // Exact fps components outside bounded u32 protocol components are rejected.
    assert!(matches!(
        ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1),
            "fallen1-A1".to_string(),
            8,
            10,
            25.0,
            FrameEvents::from([(7, 1)]),
        )
        .unwrap()
        .with_exact_source_fps(ExactSourceFps::new(u64::from(u32::MAX) + 1, 1).unwrap()),
        Err(ClassicSceneError::InvalidLiveAnimation { .. })
    ));

    // 8) Provider resource failure (explicit empty frame) is a typed scene
    // error with no stale sprites; a fresh keyframe using valid A2 recovers.
    let metadata = live_metadata();
    let provider = FailingAttackProvider {
        inner: StubProvider::new(metadata.clone()),
    };
    let prepared = PreparedClassicLiveScene::new(Box::new(provider), synthetic_floor(), metadata)
        .expect("fail-provider prepared scene validates");
    let mut h = run(prepared, view_a1);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::Provider {
            profile,
            source: ClassicSceneError::EmptyFrame { subject, direction, frame },
        }) if *profile == ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1)
            && subject == "fallen1 A1"
            && *direction == 4
            && *frame == 7
    ));
    assert_no_actor_sprites(&mut h);
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        keyframe_frame(
            snap2,
            2,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_timed_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    view_a2,
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert_eq!(h.status().active().unwrap().fallen1_frame, Some(8));
}

fn opt_in_paths() -> Option<(PathBuf, PathBuf)> {
    let root = std::env::var("D2S_CLASSIC_ASSETS_ROOT").ok()?;
    let root = PathBuf::from(root);
    let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
        Ok(path) => PathBuf::from(path),
        Err(_) => {
            let sibling = root
                .parent()
                .map(|parent| parent.join("provenance.json"))
                .unwrap_or_else(|| root.join("provenance.json"));
            if sibling.is_file() {
                sibling
            } else {
                root.join("provenance.json")
            }
        }
    };
    Some((root, provenance))
}

#[test]
fn real_classic_live_scene_opt_in() {
    let Some((root, provenance)) = opt_in_paths() else {
        eprintln!("skipped real_classic_live_scene_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let prepared = prepare_classic_live_scene(&root, &provenance)
        .expect("prepare real bounded live scene from native pack");
    let pack = LocalClassicPack::open(&root, &provenance).expect("open validated classic pack");
    let prepared_from_pack = prepare_classic_live_scene_from_pack(pack.clone())
        .expect("prepare real bounded live scene from pack");
    assert_eq!(prepared.floor(), prepared_from_pack.floor());
    assert_eq!(prepared.metadata(), prepared_from_pack.metadata());

    // Precompiled metadata matches real source timings.
    assert_eq!(CLASSIC_LIVE_PREPARED_PROFILES.len(), 5);
    let hero_nu = prepared
        .animation_metadata(ClassicLiveProfile::sorceress_empty(
            ClassicHeroMode::Neutral,
        ))
        .expect("hero NU metadata");
    let hero_rn = prepared
        .animation_metadata(ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run))
        .expect("hero RN metadata");
    let fallen_nu = prepared
        .animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu))
        .expect("fallen NU metadata");
    let fallen_a1 = prepared
        .animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
        .expect("fallen A1 metadata");
    let fallen_a2 = prepared
        .animation_metadata(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack2))
        .expect("fallen A2 metadata");
    assert_eq!(
        (
            hero_nu.directions(),
            hero_nu.frames_per_direction(),
            hero_nu.fps
        ),
        (16, 8, 12.5)
    );
    assert_eq!(
        (
            hero_rn.directions(),
            hero_rn.frames_per_direction(),
            hero_rn.fps
        ),
        (16, 8, 25.0)
    );
    assert_eq!(
        (
            fallen_nu.directions(),
            fallen_nu.frames_per_direction(),
            fallen_nu.fps
        ),
        (8, 20, 25.0)
    );
    assert_eq!(
        (
            fallen_a1.directions(),
            fallen_a1.frames_per_direction(),
            fallen_a1.fps
        ),
        (8, 10, 25.0)
    );
    assert_eq!(fallen_a1.expected_event(7), Some(1));
    assert_eq!(
        (
            fallen_a2.directions(),
            fallen_a2.frames_per_direction(),
            fallen_a2.fps
        ),
        (8, 15, 25.0)
    );
    assert_eq!(fallen_a2.expected_event(8), Some(1));

    // Floor matches the existing probe floor data and bounded 289-cell grid.
    let probe = prepare_classic_probe_scene(&root, &provenance)
        .expect("prepare existing static probe scene");
    let probe_floor_image = probe
        .images
        .iter()
        .find(|image| {
            matches!(
                &image.key,
                ClassicImageKey::Page { path } if path.as_str() == "tiles/blood-moor.png"
            )
        })
        .expect("probe blood-moor image");
    assert_eq!(prepared.floor().image, *probe_floor_image);
    assert_eq!(prepared.floor().sprites.len(), 289);
    assert_eq!(prepared.floor().report.grid_radius, 8);
    assert_eq!(prepared.floor().report.cell_count, 289);
    assert_eq!(
        prepared.floor().report.atlas_path.as_str(),
        "tiles/blood-moor.png"
    );

    // Sealed memory provider resolves the same real frames as the native
    // resolver (hero tight 54x72 golden and Fallen1 NU 34x55 page region).
    let memory_hero = prepared
        .resolve_live_frame(
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral),
            4,
            0,
        )
        .expect("sealed memory hero frame");
    let mut native_resolver =
        ClassicFrameResolver::open(&root, &provenance).expect("open native live resolver");
    let native_hero = native_resolver
        .resolve_live_hero_frame(ClassicHeroMode::Neutral, 4, 0)
        .expect("native hero frame");
    assert_eq!(*memory_hero, *native_hero);
    assert_eq!((memory_hero.width, memory_hero.height), (54, 72));
    assert_eq!(
        (memory_hero.center_offset.x, memory_hero.center_offset.y),
        (-13.0, -32.0)
    );
    let hero_rgba = match &memory_hero.surface {
        ClassicResolvedSurface::TightImage { rgba8, .. } => rgba8,
        other => panic!("real hero frame must be a tight image, got {other:?}"),
    };
    assert_eq!(to_hex(&sha256_bytes(hero_rgba)), EXPECTED_SORCERESS_SHA);

    let memory_fallen = prepared
        .resolve_live_frame(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu), 4, 0)
        .expect("sealed memory fallen frame");
    let native_fallen = native_resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, 4, 0)
        .expect("native fallen frame");
    assert_eq!(*memory_fallen, *native_fallen);
    assert_eq!((memory_fallen.width, memory_fallen.height), (34, 55));
    assert_eq!(
        (memory_fallen.center_offset.x, memory_fallen.center_offset.y),
        (-1.0, -23.5)
    );

    // Headless Bevy app with real prepared assets and real textures.
    let mut h = LiveHarness::with_prepared(prepared);
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    let active = h.status().active().expect("real live scene active");
    assert_eq!(active.actor_count, 2);
    assert_eq!(active.hero_direction, 4);
    assert_eq!(active.hero_frame, 0);
    assert_eq!(active.fallen1_direction, Some(4));
    assert_eq!(active.fallen1_frame, Some(0));

    // Real Sorceress tight image: 54x72, golden SHA, exact source geometry and
    // sprite center from the accepted foot (-13, -32) -> Bevy (-13, 32).
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(hero.info.animation, hero_unavailable());
    assert_eq!(hero.info.source_size, [54, 72]);
    assert_eq!(hero.info.center_offset, LogicalPoint::new(-13.0, -32.0));
    assert_eq!(hero.info.logical_center, LogicalPoint::new(-13.0, -32.0));
    assert_vec3_approx(hero.transform, [-13.0, 32.0, 0.0], 1e-5);
    assert!(hero.sprite.texture_atlas.is_none());
    assert_ne!(hero.sprite.image, Handle::<Image>::default());
    let (hw, hh, hformat, hbytes) = h.image_info(&hero.sprite.image).expect("real hero image");
    assert_eq!((hw, hh), (54, 72));
    assert_eq!(hformat, TextureFormat::Rgba8UnormSrgb);
    assert!(h.image_uses_nearest_sampler(&hero.sprite.image));
    assert_eq!(to_hex(&sha256_bytes(&hbytes)), EXPECTED_SORCERESS_SHA);
    assert_eq!(hbytes.as_slice(), hero_rgba.as_slice());

    // Real Fallen1 NU page region: 34x55 source rect (81, 534), atlas layout
    // placed at foot (140, 40) with center (-1, -23.5).
    let fallen = h
        .actor(ClassicLiveActorRole::Fallen1)
        .expect("fallen actor");
    assert_eq!(fallen.info.animation, fallen_unavailable());
    assert_eq!(fallen.info.source_size, [34, 55]);
    assert_eq!(fallen.info.center_offset, LogicalPoint::new(-1.0, -23.5));
    assert_eq!(fallen.info.logical_center, LogicalPoint::new(139.0, 16.5));
    assert_vec3_approx(
        fallen.transform,
        [139.0, -16.5, actor_depth_z(40.0).unwrap()],
        1e-5,
    );
    let fallen_atlas = fallen
        .sprite
        .texture_atlas
        .as_ref()
        .expect("real fallen atlas");
    let (page_size, rects) = h
        .atlas_info(&fallen_atlas.layout)
        .expect("real fallen atlas layout");
    assert_eq!(page_size, UVec2::new(610, 645));
    assert_eq!(rects.len(), 1);
    assert_eq!(rects[0].min, UVec2::new(81, 534));
    assert_eq!(rects[0].max, UVec2::new(115, 589));
    let (fw, fh, fformat, _) = h
        .image_info(&fallen.sprite.image)
        .expect("real fallen page image");
    assert_eq!((fw, fh), (610, 645));
    assert_eq!(fformat, TextureFormat::Rgba8UnormSrgb);

    // Floor sprites are real atlas sprites (289) and no colored square exists.
    assert_eq!(h.floor_sprite_count(), 289);
    for (sprite, floor, actor) in h.all_sprites() {
        assert_ne!(sprite.image, Handle::<Image>::default());
        assert_eq!(sprite.color, Color::WHITE);
        assert!(floor.is_some() || actor.is_some());
    }
    let world = h.app.world_mut();
    let mut cameras = world.query::<&Camera2d>();
    assert_eq!(cameras.iter(world).count(), 1);
    let mut refs = world.query::<&PresentationEntityRef>();
    assert_eq!(refs.iter(world).count(), 0);

    // Exact fractional source timing advances real hero frames (12.5 fps *
    // 0.12s = 1.5 -> frame 1) with identical source pixels.
    h.update(MS_120);
    assert_eq!(h.status().active().unwrap().hero_frame, 1);
    let hero_frame1 = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    let frame1_bytes = h
        .image_info(&hero_frame1.sprite.image)
        .expect("hero frame 1 image")
        .3;
    let resolved_frame1 = native_resolver
        .resolve_live_hero_frame(ClassicHeroMode::Neutral, 4, 1)
        .expect("native hero frame 1");
    match &resolved_frame1.surface {
        ClassicResolvedSurface::TightImage { rgba8, .. } => {
            assert_eq!(frame1_bytes.as_slice(), rgba8.as_slice());
            assert_ne!(frame1_bytes, hbytes);
        }
        other => panic!("hero frame 1 must be a tight image, got {other:?}"),
    }

    // Mode switch to Run resets the playhead and uses the real STF-RN frame
    // (0.12s at 25 fps -> frame 3), still typed unavailable in the bridge.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        delta_frame(snap2, snap1, 2, DeltaView::empty()),
        staged_sidecar(snap2, ClassicHeroMode::Run, ClassicFallen1Mode::Nu),
    );
    h.update(MS_120);
    let run_active = h.status().active().expect("run active");
    assert_eq!(
        run_active.hero_profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    assert_eq!(run_active.hero_frame, 3);
    assert_eq!(
        h.bridge()
            .entity(PresentationEntityId {
                slot: 1,
                generation,
            })
            .unwrap()
            .animation(),
        hero_unavailable()
    );
    let run_actor = h.actor(ClassicLiveActorRole::Hero).expect("run hero actor");
    assert_eq!(run_actor.info.animation, hero_unavailable());
    assert_eq!(
        run_actor.info.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    let run_bytes = h
        .image_info(&run_actor.sprite.image)
        .expect("run hero image")
        .3;
    let resolved_run = native_resolver
        .resolve_live_hero_frame(ClassicHeroMode::Run, 4, 3)
        .expect("native hero run frame 3");
    match &resolved_run.surface {
        ClassicResolvedSurface::TightImage {
            rgba8,
            width,
            height,
        } => {
            assert_eq!(run_actor.info.source_size, [*width, *height]);
            assert!(*width > 0 && *height > 0);
            assert_eq!(run_bytes.len(), rgba8.len());
            assert_eq!(run_bytes.as_slice(), rgba8.as_slice());
        }
        other => panic!("hero run frame must be a tight image, got {other:?}"),
    }

    eprintln!(
        "real classic live scene verified: hero 54x72 sha={} floor cells=289 fallen page 610x645 rect=(81,534) 34x55",
        EXPECTED_SORCERESS_SHA
    );
}

#[test]
fn real_classic_live_scene_timed_attack_opt_in() {
    let Some((root, provenance)) = opt_in_paths() else {
        eprintln!(
            "skipped real_classic_live_scene_timed_attack_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let prepared = prepare_classic_live_scene(&root, &provenance)
        .expect("prepare real bounded live scene from native pack");
    let pack = LocalClassicPack::open(&root, &provenance).expect("open validated classic pack");
    let mut native_resolver =
        ClassicFrameResolver::open(&root, &provenance).expect("open native live resolver");
    let fallen_path = "sprites/monsters/fallen1.json";
    let fallen_bytes = pack
        .read_retained_file(
            &AssetRelPath::parse(fallen_path).unwrap(),
            SLICE_MAX_FILE_BYTES,
        )
        .expect("read fallen1 manifest");
    let fallen_value =
        d2s_classic_assets::terrain::parse_strict_json_bytes(&fallen_bytes, fallen_path)
            .expect("strict fallen1 manifest");
    let modes = fallen_value.as_object().expect("fallen1 mode object");
    let timings = TimingsDocument::from_json_bytes(
        &pack
            .read_verified_manifest(
                &AssetRelPath::parse("timings.json").unwrap(),
                SLICE_MAX_FILE_BYTES,
            )
            .expect("read timings"),
    )
    .expect("timings parse");

    struct RawAttackSheet {
        directions: u32,
        frames_per_direction: u32,
        frame_width: u32,
        frame_height: u32,
        origin_x: i32,
        origin_y: i32,
        pages: Vec<String>,
        frames: Vec<[u32; 7]>,
        events: FrameEvents,
        page_sizes: Vec<PixelSize>,
    }
    impl RawAttackSheet {
        fn row(&self, direction: u8, frame: u32) -> [u32; 7] {
            let index =
                usize::from(direction) * self.frames_per_direction as usize + frame as usize;
            self.frames[index]
        }
        fn geometry(&self, direction: u8, frame: u32) -> (URect, URect, FrameBox, u32) {
            let [page, x, y, width, height, trim_x, trim_y] = self.row(direction, frame);
            let source = URect::new(x, y, width, height);
            let trim = URect::new(trim_x, trim_y, width, height);
            let frame_box = FrameBox::new(
                self.frame_width,
                self.frame_height,
                self.origin_x,
                self.origin_y,
            )
            .expect("raw frame box");
            assert!(source.is_within(self.page_sizes[page as usize]));
            assert!(frame_box.contains_trim(trim));
            (source, trim, frame_box, page)
        }
        fn page_path(&self, page: u32) -> &str {
            &self.pages[page as usize]
        }
    }

    let parse_raw_sheet = |mode_code: &str,
                           expected_frames: u32,
                           expected_event: u32|
     -> RawAttackSheet {
        let sheet = modes
            .get(mode_code)
            .unwrap_or_else(|| panic!("missing fallen1 {mode_code}"))
            .as_object()
            .expect("mode object");
        let directions = sheet["directions"].as_u64().expect("directions") as u32;
        let frames_per_direction = sheet["framesPerDirection"].as_u64().expect("frames") as u32;
        let frame_width = sheet["frameWidth"].as_u64().expect("frameWidth") as u32;
        let frame_height = sheet["frameHeight"].as_u64().expect("frameHeight") as u32;
        let origin_x = sheet["originX"].as_i64().expect("originX") as i32;
        let origin_y = sheet["originY"].as_i64().expect("originY") as i32;
        assert_eq!(directions, 8);
        assert_eq!(frames_per_direction, expected_frames);
        assert_eq!(sheet["fps"].as_f64(), Some(25.0));
        let pages: Vec<String> = sheet["pages"]
            .as_array()
            .expect("pages")
            .iter()
            .map(|value| value.as_str().expect("page path").to_string())
            .collect();
        let frames_array = sheet["frames"].as_array().expect("frames");
        assert_eq!(
            frames_array.len(),
            (directions * frames_per_direction * 7) as usize
        );
        let frames: Vec<[u32; 7]> = frames_array
            .as_slice()
            .as_chunks::<7>()
            .0
            .iter()
            .map(|chunk| {
                let mut row = [0u32; 7];
                for (slot, value) in row.iter_mut().zip(chunk) {
                    *slot = value.as_u64().expect("frame integer") as u32;
                }
                row
            })
            .collect();
        let events_obj = sheet["events"].as_object().expect("events");
        let mut events = FrameEvents::new();
        for (frame, value) in events_obj {
            events.insert(
                frame.parse::<u32>().expect("event frame"),
                value.as_u64().expect("event value") as u16,
            );
        }
        let page_sizes: Vec<PixelSize> = pages
            .iter()
            .map(|path| {
                let bytes = pack
                    .read_retained_file(&AssetRelPath::parse(path).unwrap(), SLICE_MAX_FILE_BYTES)
                    .expect("read retained attack page");
                read_png_dimensions(&bytes, PngDecodeLimits::default().max_internal_bytes)
                    .expect("attack page dimensions")
            })
            .collect();
        let timing = timings
            .timing("fallen1", mode_code)
            .expect("timing for attack mode");
        assert_eq!(timing.frames_per_direction, expected_frames);
        assert_eq!(timing.fps_exact, ExactSourceFps::new(25, 1).unwrap());
        assert_eq!(timing.fps, 25.0);
        assert_eq!(timing.events, FrameEvents::from([(expected_event, 1)]));
        RawAttackSheet {
            directions,
            frames_per_direction,
            frame_width,
            frame_height,
            origin_x,
            origin_y,
            pages,
            frames,
            events,
            page_sizes,
        }
    };

    let raw_a1 = parse_raw_sheet(
        "A1",
        FALLEN1_ATTACK1_FRAMES_PER_DIRECTION,
        FALLEN1_ATTACK1_EVENT_FRAME,
    );
    let raw_a2 = parse_raw_sheet(
        "A2",
        FALLEN1_ATTACK2_FRAMES_PER_DIRECTION,
        FALLEN1_ATTACK2_EVENT_FRAME,
    );
    assert!(raw_a1.frames_per_direction == 10 && raw_a1.directions == 8);
    assert!(raw_a2.frames_per_direction == 15 && raw_a2.directions == 8);
    assert!(raw_a1.events == FrameEvents::from([(7, 1)]));
    assert!(raw_a2.events == FrameEvents::from([(8, 1)]));
    assert_eq!((raw_a1.frame_width, raw_a1.frame_height), (107, 88));
    assert_eq!((raw_a1.origin_x, raw_a1.origin_y), (53, 81));
    assert_eq!((raw_a2.frame_width, raw_a2.frame_height), (106, 72));
    assert_eq!((raw_a2.origin_x, raw_a2.origin_y), (54, 66));

    let views = [
        (ClassicFallen1Mode::Attack1, "A1", &raw_a1, a1_view(9_000)),
        (ClassicFallen1Mode::Attack2, "A2", &raw_a2, a2_view(10_000)),
    ];
    assert_eq!(views[0].3.frame, 7);
    assert!(views[0].3.event_fired);
    assert_eq!(views[1].3.frame, 8);
    assert!(views[1].3.event_fired);

    // Validate every source A1/A2 lookup row, direction and origin geometry
    // resolves through the sealed prepared provider with no empty fallback.
    let lut = DirectionLut::from_directions(8).expect("classic 8-direction LUT");
    for (mode, mode_code, raw, view) in views {
        let profile = ClassicLiveProfile::fallen1(mode);
        let metadata = prepared
            .animation_metadata(profile)
            .expect("real attack metadata");
        assert_eq!(metadata.profile, profile);
        assert_eq!(metadata.animation_key(), format!("fallen1-{mode_code}"));
        assert_eq!(metadata.mode_code(), mode_code);
        assert_eq!(metadata.directions(), 8);
        assert_eq!(metadata.frames_per_direction(), raw.frames_per_direction);
        assert_eq!(metadata.fps, 25.0);
        assert_eq!(
            metadata.exact_frame_rate(),
            Some(ExactSourceFps::new(25, 1).unwrap())
        );
        assert_eq!(metadata.events(), &raw.events);
        assert_eq!(
            metadata.expected_event(view.event_frame),
            Some(1),
            "real {mode_code} event frame"
        );
        for direction in 0u8..8 {
            assert_eq!(
                lut.order_index(u32::from(direction)),
                Some(d2s_classic_assets::INVERSE_LUT8[usize::from(direction)])
            );
            for frame in 0..raw.frames_per_direction {
                let row = raw.row(direction, frame);
                assert_ne!(
                    row,
                    [0, 0, 0, 1, 1, 0, 0],
                    "real {mode_code} direction {direction} frame {frame} must not be an empty sentinel"
                );
                let (source, trim, frame_box, page) = raw.geometry(direction, frame);
                let page_path = raw.page_path(page);
                let page_size = raw.page_sizes[page as usize];
                let resolved = prepared
                    .resolve_live_frame(profile, direction, frame)
                    .unwrap_or_else(|error| {
                        panic!(
                            "real {mode_code} direction {direction} frame {frame} must resolve: {error}"
                        )
                    });
                assert_eq!(
                    resolved.key,
                    ClassicLiveFrameKey::new(profile, direction, frame)
                );
                assert_eq!(resolved.profile, profile);
                assert_eq!(
                    (resolved.width, resolved.height),
                    (source.width, source.height)
                );
                assert_eq!(
                    resolved.center_offset,
                    packed_frame_center(trim, frame_box).expect("raw center")
                );
                assert_eq!(
                    resolved.direction_order_index,
                    lut.order_index(u32::from(direction)).unwrap()
                );
                assert_eq!(resolved.animation, *metadata);
                assert_eq!(resolved.fps, 25.0);
                let (page_image, page_source) = resolved
                    .page_region()
                    .expect("real attack frame is page region");
                assert_eq!(page_image.path.as_str(), page_path);
                assert_eq!(page_source, source);
                assert_eq!(
                    (page_image.width, page_image.height),
                    (page_size.width, page_size.height)
                );
                match &resolved.diagnostics {
                    ClassicFrameDiagnostics::Packed {
                        source_rect,
                        trim: got_trim,
                        frame_box: got_box,
                        page_size: got_page_size,
                    } => {
                        assert_eq!(*source_rect, source);
                        assert_eq!(*got_trim, trim);
                        assert_eq!(
                            (
                                got_box.width,
                                got_box.height,
                                got_box.origin_x,
                                got_box.origin_y
                            ),
                            (
                                raw.frame_width,
                                raw.frame_height,
                                raw.origin_x,
                                raw.origin_y
                            )
                        );
                        assert_eq!(*got_page_size, (page_size.width, page_size.height));
                    }
                    other => panic!("real attack frame must be packed, got {other:?}"),
                }
                // Native resolver agrees with the sealed prepared provider.
                let native = native_resolver
                    .resolve_live_fallen1_frame(mode, direction, frame)
                    .expect("native real attack frame");
                assert_eq!(*resolved, *native);
            }
        }
    }

    // Drive the real headless live scene through every supported direction for
    // both A1 and A2 and compare rendered sprite geometry/pixels to the raw
    // manifest and decoded source page.
    let mut h = LiveHarness::with_prepared(prepared);
    let generation = GenerationId(0);
    let fallen_id = PresentationEntityId {
        slot: 2,
        generation,
    };
    let facings = [
        (0.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (1.0, 1.0),
        (0.0, -1.0),
        (-1.0, 0.0),
        (1.0, 0.0),
        (-1.0, -1.0),
    ];
    let mut seq = 0u64;
    for (mode, mode_code, raw, view) in views {
        for (dx, dy) in facings {
            seq += 1;
            let snap = snapshot(1, 0, seq);
            let facing = FacingView::new(dx as f32, dy as f32);
            let expected_direction = classic_facing(8, dx, dy).expect("classic facing");
            let hero = hero_entity(
                1,
                generation,
                0.0,
                0.0,
                FacingView::new(0.0, 1.0),
                hero_unavailable(),
            );
            if seq == 1 {
                h.push_pair(
                    keyframe_frame(
                        snap,
                        1,
                        vec![
                            hero,
                            fallen_timed_entity(2, generation, 140.0, 40.0, facing, view),
                        ],
                        UiSnapshotView::none(),
                    ),
                    staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
                );
            } else {
                let base = snapshot(1, 0, seq - 1);
                h.push_pair(
                    delta_frame(
                        snap,
                        base,
                        seq as u8,
                        DeltaView {
                            updates: vec![
                                EntityUpdateView::new(fallen_id)
                                    .with_facing(facing)
                                    .with_animation(timed_animation(view)),
                            ],
                            ..DeltaView::empty()
                        },
                    ),
                    staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
                );
            }
            h.update(ZERO);
            assert!(
                h.status().is_active(),
                "real {mode_code} facing ({dx},{dy}) must render: {:?}",
                h.status().error()
            );
            let active = *h.status().active().expect("real attack active");
            assert_eq!(
                active.fallen1_profile,
                Some(ClassicLiveProfile::fallen1(mode))
            );
            assert_eq!(
                active.fallen1_direction,
                Some(expected_direction.sprite_direction)
            );
            assert_eq!(active.fallen1_frame, Some(view.frame));
            let actor = h
                .actor(ClassicLiveActorRole::Fallen1)
                .expect("real fallen actor");
            assert_eq!(actor.info.profile, ClassicLiveProfile::fallen1(mode));
            assert_eq!(actor.info.animation, timed_animation(view));
            assert_eq!(actor.info.direction, expected_direction.sprite_direction);
            assert_eq!(actor.info.frame, view.frame);
            let (source, trim, frame_box, page) =
                raw.geometry(expected_direction.sprite_direction, view.frame);
            let page_size = raw.page_sizes[page as usize];
            let center = packed_frame_center(trim, frame_box).expect("raw center");
            assert_eq!(actor.info.source_size, [source.width, source.height]);
            assert_eq!(actor.info.center_offset, center);
            let expected_translation = sprite_bevy_translation(
                LogicalPoint::new(140.0, 40.0),
                center,
                actor_depth_z(40.0).expect("depth"),
            )
            .expect("translation");
            assert_vec3_approx(actor.transform, expected_translation, 1e-5);
            let atlas = actor
                .sprite
                .texture_atlas
                .as_ref()
                .expect("real attack sprite uses page atlas");
            assert_eq!(atlas.index, 0);
            let (got_page_size, rects) = h
                .atlas_info(&atlas.layout)
                .expect("real attack atlas layout");
            assert_eq!(got_page_size, UVec2::new(page_size.width, page_size.height));
            assert_eq!(rects.len(), 1);
            assert_eq!(rects[0].min, UVec2::new(source.x, source.y));
            assert_eq!(
                rects[0].max,
                UVec2::new(source.x + source.width, source.y + source.height)
            );
            let (img_w, img_h, format, bytes) = h
                .image_info(&actor.sprite.image)
                .expect("real attack page image");
            assert_eq!((img_w, img_h), (page_size.width, page_size.height));
            assert_eq!(format, TextureFormat::Rgba8UnormSrgb);
            let native = native_resolver
                .resolve_live_fallen1_frame(mode, expected_direction.sprite_direction, view.frame)
                .expect("native attack page");
            let (native_page, _) = native.page_region().expect("native page region");
            assert_eq!(
                bytes.as_slice(),
                native_page.rgba8.as_slice(),
                "rendered real page bytes match decoded source for {mode_code} dir {} frame {}",
                expected_direction.sprite_direction,
                view.frame
            );
            // The sprite is real and not a colored placeholder; the rendered
            // attack frame is the pinned absolute frame (never 0).
            assert_ne!(actor.sprite.image, Handle::<Image>::default());
            assert_eq!(actor.sprite.color, Color::WHITE);
            assert_ne!(actor.info.frame, 0);
        }
    }
    eprintln!(
        "real classic live timed attack verified: A1 10f/event7 and A2 15f/event8 at 25/1 fps across all 8 directions and every source row"
    );
}

#[test]
fn timed_projectile_animation_is_typed_atomically_unsupported_never_a_fake_pose() {
    let generation = GenerationId(0);
    let projectile_view = TimedProjectileView {
        skill: ProjectileSkillView::ChargedBolt,
        direction_turn: 48_723,
        absolute_clock_units: 1_000,
        lifetime_units: 82_320,
        elapsed_units: 1_000,
    };
    let projectile_animation = ClientAnimationView::TimedProjectile(projectile_view);

    // A valid generic frame whose animation includes TimedProjectile is
    // accepted by the generic bridge (typed propagation) but explicitly,
    // atomically rejected by the bounded Classic live renderer: no actor from
    // that frame is committed and no pose/shader is fabricated.
    let mut h = LiveHarness::stub();
    let snap1 = snapshot(1, 0, 1);
    h.push_pair(
        keyframe_frame(
            snap1,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
                hero_entity(
                    3,
                    generation,
                    5.0,
                    5.0,
                    FacingView::new(1.0, 0.0),
                    projectile_animation,
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap1, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_error());
    match h.status().error() {
        Some(ClassicLiveSceneError::UnsupportedTimedProjectile { state }) => {
            assert_eq!(*state, projectile_view)
        }
        other => panic!("expected typed UnsupportedTimedProjectile, got {other:?}"),
    }
    assert_eq!(
        h.actor_snaps().len(),
        0,
        "no partial actor or neutral/fake pose is rendered"
    );
    assert_eq!(h.image_count(), 1, "only the floor image remains");
    assert_eq!(
        h.atlas_count(),
        1,
        "no projectile shader/material or atlas added"
    );
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap1));
    assert!(!h.bridge().needs_keyframe());
    assert_eq!(h.bridge().entity_count(), 3);

    // A fresh complete valid keyframe recovers the live scene exactly; the
    // unsupported projectile entity is simply absent from the valid frame.
    let snap2 = snapshot(1, 0, 2);
    h.push_pair(
        keyframe_frame(
            snap2,
            2,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    2,
                    generation,
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap2, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    assert!(h.status().error().is_none());
    assert_eq!(h.actor_snaps().len(), 2);

    // A delta that changes an existing hero to TimedProjectile fails typed with
    // zero rendered actors; the old pose is not left as a stale fallback.
    let snap3 = snapshot(1, 0, 3);
    h.push_pair(
        delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation,
                    })
                    .with_animation(projectile_animation),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap3, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::UnsupportedTimedProjectile { state })
            if *state == projectile_view
    ));
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap3));

    // A generic projectile appearance id is not in the bounded harness actor
    // profile: even without TimedProjectile it is explicitly unsupported and
    // never faked as a hero/fallen monster pose.
    let mut projectile_appearance = hero_entity(
        3,
        generation,
        5.0,
        5.0,
        FacingView::new(1.0, 0.0),
        hero_unavailable(),
    );
    projectile_appearance.appearance =
        AppearanceView::placeholder_with_variant(0x0301, 1, [0.2, 0.4, 0.6], [16.0, 16.0]);
    let mut h2 = LiveHarness::stub();
    let snap_a = snapshot(1, 0, 1);
    h2.push_pair(
        keyframe_frame(
            snap_a,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                projectile_appearance.clone(),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap_a, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h2.update(ZERO);
    assert!(matches!(
        h2.status().error(),
        Some(ClassicLiveSceneError::UnsupportedLiveActor {
            visual: 0x0301,
            variant: 1,
        })
    ));
    assert_eq!(h2.actor_snaps().len(), 0);

    // Same projectile appearance plus TimedProjectile reports the explicit
    // projectile-unsupported variant first (preflight) with zero actors.
    let mut h3 = LiveHarness::stub();
    let mut timed = projectile_appearance;
    timed.animation = projectile_animation;
    h3.push_pair(
        keyframe_frame(
            snap_a,
            1,
            vec![
                hero_entity(
                    1,
                    generation,
                    0.0,
                    0.0,
                    FacingView::new(0.0, 1.0),
                    hero_unavailable(),
                ),
                timed,
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap_a, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
    h3.update(ZERO);
    assert!(matches!(
        h3.status().error(),
        Some(ClassicLiveSceneError::UnsupportedTimedProjectile { state })
            if *state == projectile_view
    ));
    assert_eq!(h3.actor_snaps().len(), 0);
}

fn cohort_frame(fallen_count: usize, seq: u64) -> PresentationFrameView {
    let generation = GenerationId(0);
    let mut entities = vec![hero_entity(
        0,
        generation,
        0.0,
        0.0,
        FacingView::new(1.0, 0.0),
        hero_unavailable(),
    )];
    let positions: [(f32, f32); 6] = [
        (1.5, 4.0),
        (2.5, -7.0),
        (3.5, 3.0),
        (4.5, 14.0),
        (5.5, -3.0),
        (6.5, 22.0),
    ];
    let facings = [
        FacingView::new(0.0, 1.0),
        FacingView::new(1.0, 0.0),
        FacingView::new(0.0, -1.0),
        FacingView::new(-1.0, 0.0),
        FacingView::new(0.0, 1.0),
        FacingView::new(1.0, 0.0),
    ];
    entities.extend((1..=fallen_count).map(|slot| {
        if slot == 1 {
            fallen_timed_entity(
                slot as u32,
                generation,
                positions[slot - 1].0,
                positions[slot - 1].1,
                facings[slot - 1],
                a1_view(0),
            )
        } else {
            fallen_entity(
                slot as u32,
                generation,
                positions[slot - 1].0,
                positions[slot - 1].1,
                facings[slot - 1],
                fallen_unavailable(),
            )
        }
    }));
    keyframe_frame(
        snapshot(9, 0, seq),
        seq as u8,
        entities,
        UiSnapshotView::none(),
    )
}

fn cohort_actor_infos(app: &mut App) -> Vec<ClassicLiveActorInfo> {
    let world = app.world_mut();
    let mut actors: Vec<_> = world
        .query::<&ClassicLiveActorInfo>()
        .iter(world)
        .cloned()
        .collect();
    actors.sort_by_key(|actor| actor.presentation_id.slot);
    actors
}

fn cohort_update(h: &mut LiveHarness, frame: PresentationFrameView) {
    let snap = frame.header.snapshot;
    h.push_pair(
        frame,
        staged_sidecar(snap, ClassicHeroMode::Neutral, ClassicFallen1Mode::Nu),
    );
}

fn cohort_initial(count: usize) -> LiveHarness {
    let mut h = LiveHarness::stub();
    cohort_update(&mut h, cohort_frame(count, 1));
    h.update(ZERO);
    assert!(h.status().error().is_none());
    assert_eq!(h.status().active().unwrap().actor_count, count + 1);
    h
}

fn assert_cohort_immutable_positions(h: &mut LiveHarness, expected_actors: usize) {
    let mut provider = StubProvider::new(live_metadata());
    let positions = [
        (1.5f32, 4.0f32),
        (2.5, -7.0),
        (3.5, 3.0),
        (4.5, 14.0),
        (5.5, -3.0),
        (6.5, 22.0),
    ];
    let facings = [
        (0.0, 1.0),
        (1.0, 0.0),
        (0.0, -1.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (1.0, 0.0),
    ];
    let world = h.app.world_mut();
    let mut actual: Vec<_> = world
        .query::<(&ClassicLiveActorInfo, &Transform)>()
        .iter(world)
        .map(|(info, transform)| (info.clone(), transform.translation))
        .collect();
    actual.sort_by_key(|(info, _)| info.presentation_id.slot);
    assert_eq!(actual.len(), expected_actors);
    for (info, actual_position) in actual
        .into_iter()
        .filter(|(info, _)| info.role == ClassicLiveActorRole::Fallen1)
    {
        let index = info.presentation_id.slot as usize;
        let (x, y) = positions[index - 1];
        let (fx, fy) = facings[index - 1];
        let facing = classic_facing(8, fx, fy).unwrap();
        assert_eq!(info.direction, facing.sprite_direction);
        let resolved = provider
            .resolve_live_frame(info.profile, info.direction, info.frame)
            .expect("explicit cohort resolved frame");
        let expected = sprite_bevy_translation(
            LogicalPoint::new(x, y),
            resolved.center_offset,
            actor_depth_z(y).unwrap(),
        )
        .unwrap();
        assert_eq!(
            actual_position,
            Vec3::new(expected[0], expected[1], expected[2]),
            "immutable placement for Fallen ID {index}"
        );
    }
}

#[test]
fn cohort_representation_renders_every_immutable_actor_and_retires_per_id() {
    let mut h = cohort_initial(5);
    assert_eq!(MAX_LIVE_ACTORS, 6);
    assert_eq!(MAX_LIVE_FALLEN1_ACTORS, 5);
    let info = h.status().active().unwrap();
    assert_eq!(
        info.fallen1_profile,
        Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Attack1))
    );
    assert_cohort_immutable_positions(&mut h, 6);
    let slots: Vec<_> = cohort_actor_infos(&mut h.app)
        .into_iter()
        .map(|actor| actor.presentation_id.slot)
        .collect();
    assert_eq!(slots, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(h.bridge().entity_count(), 6);

    // Retirement is strictly by immutable ID, never by appearance/role. Slot 2
    // disappears while the other individual pose/placement identities survive.
    let mut frame = cohort_frame(5, 2);
    let PresentationPayloadView::Keyframe(ref mut keyframe) = frame.payload else {
        panic!("complete cohort keyframe")
    };
    keyframe.entities.retain(|entity| entity.id.slot != 2);
    cohort_update(&mut h, frame);
    h.update(ZERO);
    assert_eq!(h.status().active().unwrap().actor_count, 5);
    let slots: Vec<_> = cohort_actor_infos(&mut h.app)
        .into_iter()
        .map(|actor| actor.presentation_id.slot)
        .collect();
    assert_eq!(slots, vec![0, 1, 3, 4, 5]);
    assert_eq!(h.bridge().entity_count(), 5);
    assert_cohort_immutable_positions(&mut h, 5);

    // A hero-only frame is valid and removes the rest of the cohort. It does not
    // collapse/collect or misuse the optional compact Fallen summary.
    let mut frame = cohort_frame(5, 3);
    let PresentationPayloadView::Keyframe(ref mut keyframe) = frame.payload else {
        panic!("complete cohort keyframe")
    };
    keyframe.entities.retain(|entity| entity.id.slot == 0);
    cohort_update(&mut h, frame);
    h.update(ZERO);
    assert_eq!(h.status().active().unwrap().actor_count, 1);
    assert_eq!(cohort_actor_infos(&mut h.app).len(), 1);
    assert!(h.status().active().unwrap().fallen1_profile.is_none());
}

#[test]
fn cohort_cap_rejects_six_without_partial_actor_scene() {
    let mut h = LiveHarness::stub();
    cohort_update(&mut h, cohort_frame(6, 1));
    h.update(ZERO);
    let error = h.status().error().expect("declared cohort cap is typed");
    assert!(
        matches!(
            error,
            ClassicLiveSceneError::TooManyLiveActors {
                role: ClassicLiveActorRole::Fallen1,
                count: 6,
                max: MAX_LIVE_FALLEN1_ACTORS,
            }
        ),
        "unexpected cohort overflow error: {error:?}"
    );
    assert!(cohort_actor_infos(&mut h.app).is_empty());
}

#[test]
fn normal_offer_pauses_fractional_clip_time_exactly_like_level_up() {
    let mut h = LiveHarness::stub();
    h.push_pair(
        keyframe_frame(
            snapshot(28, 0, 1),
            1,
            vec![
                hero_entity(
                    0,
                    GenerationId(0),
                    0.0,
                    0.0,
                    FacingView::new(1.0, 0.0),
                    hero_unavailable(),
                ),
                fallen_entity(
                    1,
                    GenerationId(0),
                    140.0,
                    40.0,
                    FacingView::new(0.0, 1.0),
                    fallen_unavailable(),
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(
            snapshot(28, 0, 1),
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Nu,
        ),
    );
    h.update(ZERO);
    h.update(MS_100);
    let before = h
        .actor(ClassicLiveActorRole::Fallen1)
        .expect("active Fallen before Normal offer")
        .info
        .frame;

    // The normal-offer class is UI screen id 6, distinct from opening id 3.
    // It pauses only this presentation clock, with no controller/RNG use.
    cohort_update(
        &mut h,
        delta_frame(
            snapshot(28, 0, 2),
            snapshot(28, 0, 1),
            2,
            DeltaView {
                ui: Some(UiSnapshotView::screen(2, 6)),
                ..DeltaView::empty()
            },
        ),
    );
    h.update(ZERO);
    assert_eq!(
        h.actor(ClassicLiveActorRole::Fallen1).unwrap().info.frame,
        before
    );
    h.update(MS_1000);
    assert_eq!(
        h.actor(ClassicLiveActorRole::Fallen1).unwrap().info.frame,
        before
    );
    assert!(h.status().error().is_none());

    // Returning to the ordinary HUD class retains the per-ID clip playhead and
    // allows time to advance again from that retained point.
    h.push_pair(
        delta_frame(
            snapshot(28, 0, 3),
            snapshot(28, 0, 2),
            3,
            DeltaView {
                ui: Some(UiSnapshotView::screen(3, 2)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(
            snapshot(28, 0, 3),
            ClassicHeroMode::Neutral,
            ClassicFallen1Mode::Nu,
        ),
    );
    h.update(ZERO);
    assert!(h.status().error().is_none());
}
