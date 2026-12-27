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
use d2s_bevy::classic::visual::{
    ClassicFallen1Mode, ClassicFrameDiagnostics, ClassicHeroMode, ClassicLiveAnimationMetadata,
    ClassicLiveFrameKey, ClassicLiveProfile, ClassicLiveResolvedFrame, ClassicPageImage,
    ClassicResolvedSurface,
};
use d2s_bevy::presentation::view::{
    AnimSemanticView, AnimStateView, AnimationUnavailableView, AppearanceView, ClientAnimationView,
    DeltaView, EntityUpdateView, FacingView, GenerationId, KeyframeView, PositionView,
    PresentationEntityId, PresentationEntityView, PresentationFrameView, SessionId, SnapshotId,
    Tick, TickDurationView, UiSnapshotView, VerifiedPayloadDigest,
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
use d2s_classic_assets::{
    AssetRelPath, DirectionLut, FrameBox, FrameEvents, GearBounds, LocalClassicPack,
    TILE_CELL_HEIGHT, TILE_CELL_WIDTH, URect, sha256_bytes, to_hex,
};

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
        map.insert(
            profile,
            ClassicLiveAnimationMetadata::new(
                profile,
                key.to_string(),
                directions,
                frames,
                fps,
                events,
            )
            .expect("stub metadata validates"),
        );
    }
    map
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
                let source = URect::new(0, 0, 34, 55);
                let trim = URect::new(9, 6, 34, 55);
                let frame_box = FrameBox::new(54, 62, 27, 57).expect("stub frame box");
                ClassicLiveResolvedFrame {
                    key,
                    profile,
                    width: 34,
                    height: 55,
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
    let metadata = live_metadata();
    let provider = StubProvider::new(metadata.clone());
    PreparedClassicLiveScene::new(Box::new(provider), synthetic_floor(), metadata)
        .expect("synthetic prepared live scene validates")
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
