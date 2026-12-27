//! Bounded Classic primary-projectile timing, geometry, scene and material
//! integration tests.
//!
//! Synthetic tests use in-memory synthetic pages/metadata only (no real media
//! is embedded or committed). The `real_snapshot_..._opt_in` test does nothing
//! unless `D2S_CLASSIC_ASSETS_ROOT` (and optionally
//! `D2S_CLASSIC_ASSETS_PROVENANCE`) is set; it then reads the read-only local
//! snapshot and verifies the real retained projectile pages, frame crops and
//! material inputs.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bevy::image::ImageSampler;
use bevy::mesh::Mesh2d;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::sprite_render::MeshMaterial2d;
use bevy::time::TimeUpdateStrategy;

use d2s_bevy::classic::live_scene::live_projectiles::{
    ClassicProjectilePageVerifier, expected_primary_deferred_effects, expected_primary_page_size,
    expected_primary_source_ref, profile_for_skill, projectile_page_image,
    require_source_compositing_space, validate_resolved_projectile_frame,
    validate_resolved_projectile_frame_with_verifier, validate_timed_projectile_view,
    verify_page_rgba_digest, verify_projectile_image_digest,
};
use d2s_bevy::classic::live_scene::{
    ClassicLiveProjectileAppearance, ClassicLiveProjectileError, ClassicLiveProjectileInfo,
    ClassicLiveProjectilePreparedProfile, ClassicLiveProjectileResolvedFrame,
    ClassicLiveProjectileVisualKey, ClassicProjectilePageKey, MAX_LIVE_PROJECTILE_FRAMES,
    MAX_LIVE_PROJECTILE_PAGES, MAX_LIVE_PROJECTILES,
};
use d2s_bevy::classic::projectile_material::{
    CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE, CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT,
    ClassicProjectileMaterial, validate_classic_projectile_compositing_space,
    validate_classic_projectile_source_image,
};
use d2s_bevy::classic::visual::{
    ClassicFallen1Mode, ClassicFrameDiagnostics, ClassicHeroMode, ClassicLiveAnimationMetadata,
    ClassicLiveFrameKey, ClassicLiveProfile, ClassicLiveResolvedFrame, ClassicPageImage,
    ClassicResolvedSurface,
};
use d2s_bevy::presentation::view::{
    AnimationUnavailableView, ClientAnimationView, DeltaView, EntityUpdateView, FacingView,
    GenerationId, KeyframeView, PositionView, PresentationEntityId, PresentationEntityView,
    PresentationFrameView, ProjectileSkillView, SessionId, SnapshotId, Tick, TickDurationView,
    TimedProjectileView, UiSnapshotView, VerifiedPayloadDigest,
};
use d2s_bevy::{
    CLASSIC_LIVE_FLOOR_CELLS, ClassicDepthKey, ClassicFloorReport, ClassicFrameResolver,
    ClassicHeroMotion, ClassicImageKey, ClassicLiveActorInfo, ClassicLiveActorRole,
    ClassicLiveFixtureOpening, ClassicLiveFloor, ClassicLiveFrameProvider, ClassicLiveMotionCursor,
    ClassicLiveMotionSource, ClassicLiveRuntimeStatus, ClassicLiveSceneError,
    ClassicLiveScenePlugin, ClassicLiveSceneProfile, ClassicSceneError, ClassicSpriteInfo,
    ClassicSpriteRole, FLOOR_Z, LogicalPoint, PreparedAtlas, PreparedClassicLiveScene,
    PreparedImage, PreparedSprite, PresentationBridge, PresentationEntityRef,
    PresentationFrameCursor, PresentationFrameSource, actor_depth_z, gear_frame_center,
    logical_to_bevy_translation, packed_frame_center, prepare_classic_live_scene,
    sprite_bevy_translation, tile_center_logical,
};
use d2s_classic_assets::geometry::{FrameBox, PixelSize, SourceRef, URect};
use d2s_classic_assets::manifest::ExactSourceFps;
use d2s_classic_assets::missiles::{
    ClassicProjectileAssetTiming, ClassicProjectileProfile, ExactProjectileSourceFps,
    MAX_PROJECTILE_CLOCK_UNITS, ProjectileBlend, ProjectileEventPolicy, sprite_direction_for_turn,
};
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, ClassicPackReader, DirectionLut, FrameEvents, GearBounds,
    LocalClassicPack, PackProvenance, TILE_CELL_HEIGHT, TILE_CELL_WIDTH, sha256_bytes, to_hex,
};
use d2s_client_api::{ClientTimedProjectileState, TimedProjectileSkill};

// Synthetic harness semantic appearance IDs deliberately distinct from host
// constants; the app/scene receives them through the explicit mapping.
const HERO_VISUAL: u32 = 0x6041;
const HERO_VARIANT: u16 = 2;
const FALLEN_VISUAL: u32 = 0x6042;
const FALLEN_VARIANT: u16 = 7;
const FIRE_VISUAL: u32 = 0x6051;
const CHARGED_VISUAL: u32 = 0x6052;
const ICE_VISUAL: u32 = 0x6053;
const PROJECTILE_VARIANT: u16 = 3;

const ZERO: Duration = Duration::ZERO;
const ONE_SECOND: Duration = Duration::from_secs(1);

fn harness_profile() -> ClassicLiveSceneProfile {
    ClassicLiveSceneProfile::new(HERO_VISUAL, HERO_VARIANT, FALLEN_VISUAL, FALLEN_VARIANT)
}

fn harness_appearance() -> ClassicLiveProjectileAppearance {
    ClassicLiveProjectileAppearance::new(
        FIRE_VISUAL,
        PROJECTILE_VARIANT,
        CHARGED_VISUAL,
        PROJECTILE_VARIANT,
        ICE_VISUAL,
        PROJECTILE_VARIANT,
    )
}

fn appearance_for(profile: ClassicProjectileProfile) -> (u32, u16) {
    match profile {
        ClassicProjectileProfile::FireBolt => (FIRE_VISUAL, PROJECTILE_VARIANT),
        ClassicProjectileProfile::ChargedBolt => (CHARGED_VISUAL, PROJECTILE_VARIANT),
        ClassicProjectileProfile::IceBolt => (ICE_VISUAL, PROJECTILE_VARIANT),
    }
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

fn stub_projectile_pages() -> &'static BTreeMap<ClassicProjectileProfile, Arc<ClassicPageImage>> {
    static PAGES: OnceLock<BTreeMap<ClassicProjectileProfile, Arc<ClassicPageImage>>> =
        OnceLock::new();
    PAGES.get_or_init(|| {
        let mut map = BTreeMap::new();
        for profile in ClassicProjectileProfile::ALL {
            let size = expected_primary_page_size(profile).expect("stub page size");
            let mut rgba8 = vec![0u8; size.width as usize * size.height as usize * 4];
            for (index, chunk) in rgba8.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                chunk[0] = (index & 0xff) as u8;
                chunk[1] = ((index >> 8) & 0xff) as u8;
                chunk[2] = profile.asset_token().len() as u8;
                chunk[3] = 255;
            }
            map.insert(
                profile,
                Arc::new(ClassicPageImage {
                    path: AssetRelPath::parse(profile.asset_path()).expect("stub path"),
                    width: size.width,
                    height: size.height,
                    rgba8,
                }),
            );
        }
        map
    })
}

fn stub_page(profile: ClassicProjectileProfile) -> Arc<ClassicPageImage> {
    stub_projectile_pages()
        .get(&profile)
        .expect("stub projectile page")
        .clone()
}

fn stub_page_key(profile: ClassicProjectileProfile) -> ClassicProjectilePageKey {
    let page = stub_page(profile);
    let digest = sha256_bytes(&page.rgba8);
    ClassicProjectilePageKey {
        profile,
        asset_path: page.path.clone(),
        png_sha256: digest,
        rgba8_sha256: digest,
        width: page.width,
        height: page.height,
    }
}

fn stub_timing(profile: ClassicProjectileProfile) -> ClassicProjectileAssetTiming {
    let layout = profile.primary_source_layout();
    ClassicProjectileAssetTiming {
        asset_path: AssetRelPath::parse(profile.asset_path()).expect("stub asset path"),
        directions: layout.directions,
        frames_per_direction: layout.frames_per_direction,
        frame_box: layout.frame_box,
        fps: ExactProjectileSourceFps::new(25, 1).expect("exact 25/1 fps"),
        loop_range: Some(layout.loop_range),
        events: ProjectileEventPolicy::Absent,
    }
}

fn stub_prepared_profile(
    profile: ClassicProjectileProfile,
) -> ClassicLiveProjectilePreparedProfile {
    let layout = profile.primary_source_layout();
    let prepared = ClassicLiveProjectilePreparedProfile {
        profile,
        token: profile.asset_token().to_string(),
        timing: stub_timing(profile),
        policy: layout.policy,
        blend: ProjectileBlend::Add,
        page_key: stub_page_key(profile),
        deferred_effects: expected_primary_deferred_effects(profile),
    };
    prepared
        .validate()
        .expect("stub prepared profile validates");
    prepared
}

fn stub_prepared_profiles()
-> BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile> {
    ClassicProjectileProfile::ALL
        .into_iter()
        .map(|profile| (profile, stub_prepared_profile(profile)))
        .collect()
}

fn stub_resolved_frame(
    profile: ClassicProjectileProfile,
    direction: u8,
    frame: u32,
) -> Arc<ClassicLiveProjectileResolvedFrame> {
    let timing = stub_timing(profile);
    let source = expected_primary_source_ref(&timing, u32::from(direction), frame)
        .expect("valid stub source rect");
    let page = stub_page(profile);
    let page_key = stub_page_key(profile);
    let center_offset =
        packed_frame_center(source.trim, source.frame_box).expect("valid stub center offset");
    Arc::new(ClassicLiveProjectileResolvedFrame {
        profile,
        direction,
        frame,
        source,
        page_key,
        page,
        center_offset,
    })
}

fn stub_timed_view(
    skill: ProjectileSkillView,
    direction_turn: u16,
    absolute_clock_units: i64,
    lifetime_units: i64,
    elapsed_units: i64,
) -> TimedProjectileView {
    let client_skill = match skill {
        ProjectileSkillView::FireBolt => TimedProjectileSkill::FireBolt,
        ProjectileSkillView::ChargedBolt => TimedProjectileSkill::ChargedBolt,
        ProjectileSkillView::IceBolt => TimedProjectileSkill::IceBolt,
    };
    let state = ClientTimedProjectileState::new(
        client_skill,
        direction_turn,
        absolute_clock_units,
        lifetime_units,
        elapsed_units,
    )
    .expect("canonical timed projectile state");
    TimedProjectileView {
        skill,
        direction_turn: state.direction_turn,
        absolute_clock_units: state.absolute_clock_units,
        lifetime_units: state.lifetime_units,
        elapsed_units: state.elapsed_units,
    }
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

fn staged_sidecar(snap: SnapshotId) -> ClassicHeroMotion {
    ClassicHeroMotion::staged_fixture(
        ClassicLiveFixtureOpening::CanonicalFirstHand,
        snap,
        Tick(snap.seq),
        ClassicHeroMode::Neutral,
        ClassicFallen1Mode::Nu,
    )
}

fn entity(
    slot: u32,
    generation: GenerationId,
    x: f32,
    y: f32,
    visual: u32,
    variant: u16,
    animation: ClientAnimationView,
) -> PresentationEntityView {
    PresentationEntityView::new(
        PresentationEntityId { slot, generation },
        PositionView::new(x, y),
        animation,
        d2s_bevy::presentation::view::AppearanceView::placeholder_with_variant(
            visual,
            variant,
            [0.2, 0.4, 0.6],
            [16.0, 16.0],
        ),
    )
    .with_facing(FacingView::new(0.0, 1.0))
}

fn hero_entity(slot: u32, generation: GenerationId, x: f32, y: f32) -> PresentationEntityView {
    entity(
        slot,
        generation,
        x,
        y,
        HERO_VISUAL,
        HERO_VARIANT,
        hero_unavailable(),
    )
}

fn fallen_entity(slot: u32, generation: GenerationId, x: f32, y: f32) -> PresentationEntityView {
    entity(
        slot,
        generation,
        x,
        y,
        FALLEN_VISUAL,
        FALLEN_VARIANT,
        fallen_unavailable(),
    )
}

fn projectile_entity(
    slot: u32,
    generation: GenerationId,
    x: f32,
    y: f32,
    profile: ClassicProjectileProfile,
    view: TimedProjectileView,
) -> PresentationEntityView {
    let (visual, variant) = appearance_for(profile);
    entity(
        slot,
        generation,
        x,
        y,
        visual,
        variant,
        ClientAnimationView::timed_projectile(view),
    )
}

struct StubProvider {
    metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
    frames: BTreeMap<ClassicLiveFrameKey, Arc<ClassicLiveResolvedFrame>>,
    projectile_profiles: BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile>,
    projectile_frames:
        BTreeMap<ClassicLiveProjectileVisualKey, Arc<ClassicLiveProjectileResolvedFrame>>,
    projectile_page_verifier: ClassicProjectilePageVerifier,
    resolve_calls: Arc<AtomicUsize>,
    projectile_capable: bool,
}

impl StubProvider {
    fn new(metadata: BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>) -> Self {
        Self {
            metadata,
            frames: BTreeMap::new(),
            projectile_profiles: stub_prepared_profiles(),
            projectile_frames: BTreeMap::new(),
            projectile_page_verifier: ClassicProjectilePageVerifier::new(),
            resolve_calls: Arc::new(AtomicUsize::new(0)),
            projectile_capable: true,
        }
    }

    fn without_projectiles(mut self) -> Self {
        self.projectile_capable = false;
        self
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

    fn resolve_live_projectile_frame(
        &mut self,
        profile: ClassicProjectileProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveProjectileResolvedFrame>, ClassicLiveProjectileError> {
        if !self.projectile_capable {
            return Err(ClassicLiveProjectileError::ProviderUnsupported { profile });
        }
        let key = ClassicLiveProjectileVisualKey::new(profile, direction, frame);
        if let Some(cached) = self.projectile_frames.get(&key) {
            return Ok(cached.clone());
        }
        let prepared = self
            .projectile_profiles
            .get(&profile)
            .ok_or(ClassicLiveProjectileError::MissingPreparedProfile { profile })?;
        if u32::from(direction) >= prepared.timing.directions {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: "stub direction out of range".to_string(),
            });
        }
        if frame >= prepared.timing.frames_per_direction {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: "stub frame out of range".to_string(),
            });
        }
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        let resolved = stub_resolved_frame(profile, direction, frame);
        validate_resolved_projectile_frame_with_verifier(
            prepared,
            direction,
            frame,
            &resolved,
            &mut self.projectile_page_verifier,
        )?;
        self.projectile_frames.insert(key, resolved.clone());
        Ok(resolved)
    }
}

/// Test provider that returns a page whose decoded RGBA8 bytes differ by
/// exactly one byte when armed, while preserving every identity/geometry
/// field and the trusted page key digest.
struct ForgingProvider {
    inner: StubProvider,
    forge_pages: Arc<std::sync::atomic::AtomicBool>,
    forged_resolves: Arc<AtomicUsize>,
}

impl ClassicLiveFrameProvider for ForgingProvider {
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
        self.inner.resolve_live_frame(profile, direction, frame)
    }

    fn resolve_live_projectile_frame(
        &mut self,
        profile: ClassicProjectileProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveProjectileResolvedFrame>, ClassicLiveProjectileError> {
        let good = self
            .inner
            .resolve_live_projectile_frame(profile, direction, frame)?;
        if !self.forge_pages.load(Ordering::SeqCst) {
            return Ok(good);
        }
        self.forged_resolves.fetch_add(1, Ordering::SeqCst);
        let mut forged_page = (*good.page).clone();
        forged_page.rgba8[0] ^= 0x01;
        Ok(Arc::new(ClassicLiveProjectileResolvedFrame {
            profile: good.profile,
            direction: good.direction,
            frame: good.frame,
            source: good.source,
            page_key: good.page_key.clone(),
            page: Arc::new(forged_page),
            center_offset: good.center_offset,
        }))
    }
}

fn forging_prepared_scene(
    forge_pages: Arc<std::sync::atomic::AtomicBool>,
    forged_resolves: Arc<AtomicUsize>,
) -> PreparedClassicLiveScene {
    let metadata = live_metadata();
    let provider = ForgingProvider {
        inner: StubProvider::new(metadata.clone()),
        forge_pages,
        forged_resolves,
    };
    PreparedClassicLiveScene::new_with_projectiles(
        Box::new(provider),
        synthetic_floor(),
        metadata,
        stub_prepared_profiles(),
    )
    .expect("synthetic forging prepared scene validates")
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

fn synthetic_prepared_with_projectiles() -> PreparedClassicLiveScene {
    let metadata = live_metadata();
    let provider = StubProvider::new(metadata.clone());
    PreparedClassicLiveScene::new_with_projectiles(
        Box::new(provider),
        synthetic_floor(),
        metadata,
        stub_prepared_profiles(),
    )
    .expect("synthetic projectile-capable prepared scene validates")
}

fn synthetic_prepared_legacy() -> PreparedClassicLiveScene {
    let metadata = live_metadata();
    let provider = StubProvider::new(metadata.clone());
    PreparedClassicLiveScene::new(Box::new(provider), synthetic_floor(), metadata)
        .expect("synthetic legacy prepared scene validates")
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
struct ProjectileSnap {
    info: ClassicLiveProjectileInfo,
    mesh: Handle<Mesh>,
    material: Handle<ClassicProjectileMaterial>,
    transform: Transform,
}

struct ProjectileHarness {
    app: App,
    frames: Arc<Mutex<VecDeque<PresentationFrameView>>>,
    motions: Arc<Mutex<VecDeque<ClassicHeroMotion>>>,
}

impl ProjectileHarness {
    fn new(prepared: PreparedClassicLiveScene) -> Self {
        let plugin = ClassicLiveScenePlugin::new_with_projectiles(
            prepared,
            harness_profile(),
            harness_appearance(),
        )
        .expect("bounded projectile plugin validates");
        Self::with_plugin(plugin)
    }

    fn with_plugin(plugin: ClassicLiveScenePlugin) -> Self {
        let frames = Arc::new(Mutex::new(VecDeque::new()));
        let motions = Arc::new(Mutex::new(VecDeque::new()));
        let requests = Arc::new(AtomicUsize::new(0));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(ZERO));
        app.add_plugins(plugin);
        app.insert_resource(PresentationFrameSource::new(SharedFrameCursor {
            frames: frames.clone(),
            requests: requests.clone(),
        }));
        app.insert_resource(ClassicLiveMotionSource::new(SharedMotionCursor {
            motions: motions.clone(),
        }));
        let _ = requests;
        Self {
            app,
            frames,
            motions,
        }
    }

    fn push_pair(&mut self, frame: PresentationFrameView, motion: ClassicHeroMotion) {
        self.frames.lock().unwrap().push_back(frame);
        self.motions.lock().unwrap().push_back(motion);
    }

    fn update(&mut self, duration: Duration) {
        self.app
            .insert_resource(TimeUpdateStrategy::ManualDuration(duration));
        self.app.update();
    }

    fn status(&self) -> &ClassicLiveRuntimeStatus {
        self.app.world().resource::<ClassicLiveRuntimeStatus>()
    }

    fn bridge(&self) -> &PresentationBridge {
        self.app.world().resource::<PresentationBridge>()
    }

    fn actor_snaps(&mut self) -> Vec<(ClassicLiveActorInfo, Sprite, Transform)> {
        let world = self.app.world_mut();
        let mut query = world.query::<(&ClassicLiveActorInfo, &Sprite, &Transform)>();
        query
            .iter(world)
            .map(|(info, sprite, transform)| (info.clone(), sprite.clone(), *transform))
            .collect()
    }

    fn actor(
        &mut self,
        role: ClassicLiveActorRole,
    ) -> Option<(ClassicLiveActorInfo, Sprite, Transform)> {
        self.actor_snaps()
            .into_iter()
            .find(|(info, _, _)| info.role == role)
    }

    fn projectile_snaps(&mut self) -> Vec<ProjectileSnap> {
        let world = self.app.world_mut();
        let mut query = world.query::<(
            &ClassicLiveProjectileInfo,
            &Mesh2d,
            &MeshMaterial2d<ClassicProjectileMaterial>,
            &Transform,
        )>();
        query
            .iter(world)
            .map(|(info, mesh, material, transform)| ProjectileSnap {
                info: info.clone(),
                mesh: mesh.0.clone(),
                material: material.0.clone(),
                transform: *transform,
            })
            .collect()
    }

    fn projectile(&mut self, slot: u32) -> Option<ProjectileSnap> {
        self.projectile_snaps()
            .into_iter()
            .find(|snap| snap.info.presentation_id.slot == slot)
    }

    fn image_count(&self) -> usize {
        self.app.world().resource::<Assets<Image>>().len()
    }

    fn mesh_count(&self) -> usize {
        self.app.world().resource::<Assets<Mesh>>().len()
    }

    fn material_count(&self) -> usize {
        self.app
            .world()
            .resource::<Assets<ClassicProjectileMaterial>>()
            .len()
    }

    fn atlas_count(&self) -> usize {
        self.app
            .world()
            .resource::<Assets<TextureAtlasLayout>>()
            .len()
    }

    fn image(&self, handle: &Handle<Image>) -> Option<&Image> {
        self.app
            .world()
            .resource::<Assets<Image>>()
            .get(handle.id())
    }

    fn mesh(&self, handle: &Handle<Mesh>) -> Option<&Mesh> {
        self.app.world().resource::<Assets<Mesh>>().get(handle.id())
    }

    fn material(
        &self,
        handle: &Handle<ClassicProjectileMaterial>,
    ) -> Option<&ClassicProjectileMaterial> {
        self.app
            .world()
            .resource::<Assets<ClassicProjectileMaterial>>()
            .get(handle.id())
    }

    fn camera_transform(&mut self) -> Option<Vec3> {
        let world = self.app.world_mut();
        let mut query = world.query_filtered::<&Transform, With<Camera2d>>();
        query
            .iter(world)
            .next()
            .map(|transform| transform.translation)
    }

    fn camera_compositing_space(&mut self) -> Option<bevy::camera::CompositingSpace> {
        let world = self.app.world_mut();
        let mut query = world.query_filtered::<&bevy::camera::CompositingSpace, With<Camera2d>>();
        query.iter(world).next().copied()
    }

    fn floor_sprite_count(&mut self) -> usize {
        let world = self.app.world_mut();
        let mut query = world.query::<&ClassicSpriteInfo>();
        query
            .iter(world)
            .filter(|info| matches!(info.role, ClassicSpriteRole::FloorTile { .. }))
            .count()
    }

    fn scene_snapshot(&mut self) -> SceneViewSnap {
        let camera_translation = self.camera_transform();
        let camera_compositing_space = self.camera_compositing_space();
        let mut actors: Vec<ActorRuntimeSnap> = self
            .actor_snaps()
            .into_iter()
            .map(|(info, sprite, transform)| ActorRuntimeSnap {
                info,
                sprite_image: format!("{:?}", sprite.image.id()),
                sprite_color: sprite.color,
                sprite_flip_x: sprite.flip_x,
                sprite_flip_y: sprite.flip_y,
                sprite_atlas_index: sprite.texture_atlas.as_ref().map(|atlas| atlas.index),
                transform_translation: transform.translation,
            })
            .collect();
        actors.sort_by_key(|snap| snap.info.presentation_id.slot);
        let mut projectiles: Vec<ProjectileRuntimeSnap> = self
            .projectile_snaps()
            .into_iter()
            .map(|snap| ProjectileRuntimeSnap {
                info: snap.info,
                mesh: format!("{:?}", snap.mesh.id()),
                material: format!("{:?}", snap.material.id()),
                transform_translation: snap.transform.translation,
            })
            .collect();
        projectiles.sort_by_key(|snap| snap.info.presentation_id.slot);
        let world = self.app.world();
        let mut images: Vec<ImageAssetSnap> = world
            .resource::<Assets<Image>>()
            .iter()
            .map(|(id, image)| {
                let data = image.data.as_deref().unwrap_or(&[]);
                ImageAssetSnap {
                    id: format!("{id:?}"),
                    format: image.texture_descriptor.format,
                    width: image.texture_descriptor.size.width,
                    height: image.texture_descriptor.size.height,
                    sampler: format!("{:?}", image.sampler),
                    data_len: data.len(),
                    data_sha256: sha256_bytes(data),
                }
            })
            .collect();
        images.sort_by(|a, b| a.id.cmp(&b.id));
        let mut meshes: Vec<MeshAssetSnap> = world
            .resource::<Assets<Mesh>>()
            .iter()
            .map(|(id, mesh)| mesh_asset_snap(id, mesh))
            .collect();
        meshes.sort_by(|a, b| a.id.cmp(&b.id));
        let mut materials: Vec<MaterialAssetSnap> = world
            .resource::<Assets<ClassicProjectileMaterial>>()
            .iter()
            .map(|(id, material)| MaterialAssetSnap {
                id: format!("{id:?}"),
                texture: format!("{:?}", material.texture.id()),
            })
            .collect();
        materials.sort_by(|a, b| a.id.cmp(&b.id));
        let mut atlases: Vec<AtlasAssetSnap> = world
            .resource::<Assets<TextureAtlasLayout>>()
            .iter()
            .map(|(id, layout)| AtlasAssetSnap {
                id: format!("{id:?}"),
                size: [layout.size.x, layout.size.y],
                rects: layout
                    .textures
                    .iter()
                    .map(|rect| [rect.min.x, rect.min.y, rect.max.x, rect.max.y])
                    .collect(),
            })
            .collect();
        atlases.sort_by(|a, b| a.id.cmp(&b.id));
        SceneViewSnap {
            actors,
            projectiles,
            images,
            meshes,
            materials,
            atlases,
            camera_translation,
            camera_compositing_space,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ActorRuntimeSnap {
    info: ClassicLiveActorInfo,
    sprite_image: String,
    sprite_color: Color,
    sprite_flip_x: bool,
    sprite_flip_y: bool,
    sprite_atlas_index: Option<usize>,
    transform_translation: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
struct ProjectileRuntimeSnap {
    info: ClassicLiveProjectileInfo,
    mesh: String,
    material: String,
    transform_translation: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
struct ImageAssetSnap {
    id: String,
    format: TextureFormat,
    width: u32,
    height: u32,
    sampler: String,
    data_len: usize,
    data_sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq)]
struct MeshAssetSnap {
    id: String,
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
struct MaterialAssetSnap {
    id: String,
    texture: String,
}

#[derive(Clone, Debug, PartialEq)]
struct AtlasAssetSnap {
    id: String,
    size: [u32; 2],
    rects: Vec<[u32; 4]>,
}

/// Full observable renderer snapshot: presenter components, typed asset
/// stores (handle IDs + exact content digests) and camera state.
#[derive(Clone, Debug, PartialEq)]
struct SceneViewSnap {
    actors: Vec<ActorRuntimeSnap>,
    projectiles: Vec<ProjectileRuntimeSnap>,
    images: Vec<ImageAssetSnap>,
    meshes: Vec<MeshAssetSnap>,
    materials: Vec<MaterialAssetSnap>,
    atlases: Vec<AtlasAssetSnap>,
    camera_translation: Option<Vec3>,
    camera_compositing_space: Option<bevy::camera::CompositingSpace>,
}

fn mesh_asset_snap(id: bevy::asset::AssetId<Mesh>, mesh: &Mesh) -> MeshAssetSnap {
    use bevy::mesh::VertexAttributeValues;
    let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(values)) => values.clone(),
        _ => Vec::new(),
    };
    let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(values)) => values.clone(),
        _ => Vec::new(),
    };
    let indices = match mesh.indices() {
        Some(bevy::mesh::Indices::U32(values)) => values.clone(),
        Some(bevy::mesh::Indices::U16(values)) => values.iter().map(|&v| u32::from(v)).collect(),
        None => Vec::new(),
    };
    MeshAssetSnap {
        id: format!("{id:?}"),
        positions,
        uvs,
        indices,
    }
}

fn assert_vec3_approx(actual: Vec3, expected: [f32; 3], tolerance: f32) {
    assert!(
        (actual.x - expected[0]).abs() <= tolerance
            && (actual.y - expected[1]).abs() <= tolerance
            && (actual.z - expected[2]).abs() <= tolerance,
        "expected {expected:?}, got {actual:?}"
    );
}

fn primary_layout_frames(profile: ClassicProjectileProfile) -> u32 {
    profile.primary_source_layout().frames_per_direction
}

// ---------------------------------------------------------------------------
// Pure timing/frame tests.
// ---------------------------------------------------------------------------

#[test]
fn primary_frame_timing_matches_source_boundaries_intro_loop_and_max_clock() {
    let fire = stub_prepared_profile(ClassicProjectileProfile::FireBolt);
    let ice = stub_prepared_profile(ClassicProjectileProfile::IceBolt);
    let charged = stub_prepared_profile(ClassicProjectileProfile::ChargedBolt);

    assert_eq!(fire.frame_index_for_elapsed(1_000).unwrap(), 0);
    assert_eq!(fire.frame_index_for_elapsed(1_199).unwrap(), 0);
    assert_eq!(fire.frame_index_for_elapsed(1_200).unwrap(), 1);
    assert_eq!(fire.frame_index_for_elapsed(2_399).unwrap(), 1);
    assert_eq!(fire.frame_index_for_elapsed(2_400).unwrap(), 2);
    assert_eq!(fire.frame_index_for_elapsed(4_799).unwrap(), 3);
    assert_eq!(fire.frame_index_for_elapsed(4_800).unwrap(), 4);
    assert_eq!(fire.frame_index_for_elapsed(5_999).unwrap(), 4);
    assert_eq!(fire.frame_index_for_elapsed(6_000).unwrap(), 0);
    assert_eq!(fire.frame_index_for_elapsed(5_000).unwrap(), 4);

    assert_eq!(ice.frame_index_for_elapsed(1_000).unwrap(), 0);
    assert_eq!(ice.frame_index_for_elapsed(1_199).unwrap(), 0);
    assert_eq!(ice.frame_index_for_elapsed(1_200).unwrap(), 1);
    assert_eq!(ice.frame_index_for_elapsed(7_199).unwrap(), 5);
    assert_eq!(ice.frame_index_for_elapsed(7_200).unwrap(), 0);
    assert_eq!(ice.frame_index_for_elapsed(8_399).unwrap(), 0);

    // Charged Bolt: intro 0,1 once then inclusive loop 2..=8; frame 9 never.
    for (elapsed, expected) in [
        (1_000u64, 0u32),
        (1_199, 0),
        (1_200, 1),
        (2_000, 1),
        (2_399, 1),
        (2_400, 2),
        (3_599, 2),
        (3_600, 3),
        (10_799, 8),
        (10_800, 2),
        (12_000, 3),
        (60_000, 8),
    ] {
        assert_eq!(
            charged.frame_index_for_elapsed(elapsed).unwrap(),
            expected,
            "charged elapsed {elapsed}"
        );
    }

    // Rational overflow and bound: u128 intermediate with MAX clock values.
    for profile in ClassicProjectileProfile::ALL {
        let prepared = stub_prepared_profile(profile);
        let max_frame = prepared
            .frame_index_for_elapsed(MAX_PROJECTILE_CLOCK_UNITS)
            .expect("max clock fits checked u128 arithmetic");
        assert!(max_frame < primary_layout_frames(profile));
        if profile == ClassicProjectileProfile::ChargedBolt {
            assert_ne!(max_frame, 9);
        }
        let near_max = prepared
            .frame_index_for_elapsed(MAX_PROJECTILE_CLOCK_UNITS - 1)
            .expect("max-1 fits checked u128 arithmetic");
        assert!(near_max < primary_layout_frames(profile));
        assert!(matches!(
            prepared.frame_index_for_elapsed(MAX_PROJECTILE_CLOCK_UNITS + 1),
            Err(ClassicLiveProjectileError::Asset(
                d2s_classic_assets::missiles::ProjectileAssetError::ClockOutOfRange { .. }
            ))
        ));
    }
    // Frame 9 is never selected at any raw frame index.
    for raw in 0..=300u64 {
        let elapsed = raw * 1_200;
        assert!(
            charged.frame_index_for_elapsed(elapsed).unwrap() <= 8,
            "charged raw {raw} produced frame 9"
        );
    }
}

#[test]
fn keyframe_aged_projectile_starts_at_authoritative_phase_frame() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let fire_aged = stub_timed_view(ProjectileSkillView::FireBolt, 1_000, 6_000, 42_000, 5_000);
    let charged_aged = stub_timed_view(
        ProjectileSkillView::ChargedBolt,
        20_000,
        10_800,
        82_320,
        10_800,
    );
    h.push_pair(
        active_three_entity_keyframe(
            snap,
            generation,
            vec![
                projectile_entity(
                    3,
                    generation,
                    195.0,
                    0.0,
                    ClassicProjectileProfile::FireBolt,
                    fire_aged,
                ),
                projectile_entity(
                    4,
                    generation,
                    -20.0,
                    30.0,
                    ClassicProjectileProfile::ChargedBolt,
                    charged_aged,
                ),
            ],
        ),
        staged_sidecar(snap),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let fire = h.projectile(3).expect("aged fire keyframe");
    assert_eq!(
        fire.info.frame, 4,
        "aged 5000 Fire keyframe starts at frame 4"
    );
    let charged = h.projectile(4).expect("aged charged keyframe");
    assert_eq!(
        charged.info.frame, 2,
        "aged 10800 Charged keyframe wraps loop 2..=8 to frame 2"
    );
    assert_ne!(charged.info.frame, 9);
    assert_eq!(charged.info.direction, sprite_direction_for_turn(20_000));
    assert_eq!(fire.info.anchor_logical, LogicalPoint::new(195.0, 0.0));
    assert_vec3_approx(
        fire.transform.translation,
        logical_to_bevy_translation(LogicalPoint::new(195.0, 0.0), actor_depth_z(0.0).unwrap())
            .unwrap(),
        1e-5,
    );
    assert_vec3_approx(
        h.camera_transform().unwrap(),
        logical_to_bevy_translation(LogicalPoint::new(0.0, 0.0), 0.0).unwrap(),
        1e-5,
    );
}

#[test]
fn timed_projectile_canonical_validation_and_elapsed_domain_boundaries() {
    let valid = TimedProjectileView {
        skill: ProjectileSkillView::FireBolt,
        direction_turn: 48_723,
        absolute_clock_units: 5_000,
        lifetime_units: 42_000,
        elapsed_units: 5_000,
    };
    let validated = validate_timed_projectile_view(valid).expect("canonical view validates");
    assert_eq!(validated.profile, ClassicProjectileProfile::FireBolt);
    assert_eq!(validated.profile, profile_for_skill(valid.skill));
    assert_eq!(validated.elapsed_units, 5_000);
    assert_eq!(
        validated.direction,
        sprite_direction_for_turn(valid.direction_turn)
    );
    // Same elapsed with a different absolute clock resolves the same frame.
    let fire = stub_prepared_profile(ClassicProjectileProfile::FireBolt);
    let mut later_clock = valid;
    later_clock.absolute_clock_units = 30_000;
    let validated_later =
        validate_timed_projectile_view(later_clock).expect("later absolute clock is valid");
    assert_eq!(
        fire.frame_index_for_elapsed(validated.elapsed_units)
            .unwrap(),
        fire.frame_index_for_elapsed(validated_later.elapsed_units)
            .unwrap()
    );

    for invalid in [
        TimedProjectileView {
            elapsed_units: 0,
            ..valid
        },
        TimedProjectileView {
            elapsed_units: -1,
            ..valid
        },
        TimedProjectileView {
            elapsed_units: 42_000,
            ..valid
        },
        TimedProjectileView {
            elapsed_units: 42_001,
            lifetime_units: 42_000,
            ..valid
        },
        TimedProjectileView {
            absolute_clock_units: 4_999,
            ..valid
        },
        TimedProjectileView {
            lifetime_units: 0,
            ..valid
        },
        TimedProjectileView {
            lifetime_units: -1,
            ..valid
        },
    ] {
        assert!(
            matches!(
                validate_timed_projectile_view(invalid),
                Err(ClassicLiveProjectileError::InvalidCanonicalState { .. })
            ),
            "invalid view must fail canonical validation: {invalid:?}"
        );
    }
}

#[test]
fn direction_mapping_matches_exact_sixteen_way_lut_for_all_raw_turns() {
    // Independent copy of the evidenced integer interval table (source fn452
    // / DirectionLut::Sixteen); every one of the 65,536 raw turns must match.
    let expected_lut = DirectionLut::Sixteen.table();
    let bucket_for = |turn: u16| -> usize {
        match turn {
            0..=1033 => 12,
            1034..=3363 => 13,
            3364..=6700 => 14,
            6701..=12434 => 15,
            12435..=20333 => 0,
            20334..=26067 => 1,
            26068..=29404 => 2,
            29405..=31734 => 3,
            31735..=33801 => 4,
            33802..=36131 => 5,
            36132..=39468 => 6,
            39469..=45202 => 7,
            45203..=53101 => 8,
            53102..=58835 => 9,
            58836..=62172 => 10,
            62173..=64502 => 11,
            64503..=65535 => 12,
        }
    };
    for turn in 0..=u16::MAX {
        let expected = expected_lut[bucket_for(turn)];
        assert_eq!(sprite_direction_for_turn(turn), expected, "turn {turn}");
    }
    for (left, right) in [
        (0u16, 1u16),
        (1033, 1034),
        (3363, 3364),
        (6700, 6701),
        (12434, 12435),
        (20333, 20334),
        (26067, 26068),
        (29404, 29405),
        (31734, 31735),
        (33801, 33802),
        (36131, 36132),
        (39468, 39469),
        (45202, 45203),
        (53101, 53102),
        (58835, 58836),
        (62172, 62173),
        (64502, 64503),
        (65535, 65535),
    ] {
        assert_eq!(
            sprite_direction_for_turn(left),
            expected_lut[bucket_for(left)]
        );
        assert_eq!(
            sprite_direction_for_turn(right),
            expected_lut[bucket_for(right)]
        );
    }
    assert_eq!(
        expected_lut,
        [4u8, 8, 0, 9, 5, 10, 1, 11, 6, 12, 2, 13, 7, 14, 3, 15]
    );
}

#[test]
fn anchored_quad_geometry_placement_and_origin_above_height_are_exact() {
    // Fire: 116x66 origin (58,76); Ice: 92x55 origin (46,71); Charged
    // 85x78 origin (41,42); anchor (195, 0) logical right/down.
    let anchor = LogicalPoint::new(195.0, 0.0);
    let cases = [
        (
            ClassicProjectileProfile::FireBolt,
            0.0f32,
            -43.0f32,
            [195.0f32, 43.0, actor_depth_z(0.0).unwrap()],
            [195.0f32, 0.0, actor_depth_z(0.0).unwrap()],
        ),
        (
            ClassicProjectileProfile::IceBolt,
            0.0,
            -43.5,
            [195.0, 43.5, actor_depth_z(0.0).unwrap()],
            [195.0, 0.0, actor_depth_z(0.0).unwrap()],
        ),
        (
            ClassicProjectileProfile::ChargedBolt,
            1.5,
            -3.0,
            [196.5, 3.0, actor_depth_z(0.0).unwrap()],
            [195.0, 0.0, actor_depth_z(0.0).unwrap()],
        ),
    ];
    for (
        profile,
        expected_offset_x,
        expected_offset_y,
        expected_center_translation,
        expected_anchor_translation,
    ) in cases
    {
        let prepared = stub_prepared_profile(profile);
        let resolved = stub_resolved_frame(profile, 0, 0);
        let geometry = validate_resolved_projectile_frame(&prepared, 0, 0, &resolved)
            .expect("stub resolved frame validates");
        assert_eq!(geometry.center_offset.x, expected_offset_x);
        assert_eq!(geometry.center_offset.y, expected_offset_y);
        let placement =
            d2s_bevy::classic::live_scene::live_projectiles::compute_projectile_placement(
                anchor,
                geometry.center_offset,
            )
            .expect("placement");
        assert_eq!(placement.logical_center.x, 195.0 + expected_offset_x);
        assert_eq!(placement.logical_center.y, expected_offset_y);
        assert_eq!(placement.anchor_translation, expected_anchor_translation);
        assert_vec3_approx(
            Vec3::from_array(placement.center_translation),
            expected_center_translation,
            1e-4,
        );
        // Quad vertices are anchored at the frame origin in Y-up pixels.
        let frame_box = profile.primary_source_layout().frame_box;
        assert_eq!(
            geometry.quad.positions[0],
            [
                (frame_box.width as f32 - frame_box.origin_x as f32),
                frame_box.origin_y as f32,
                0.0
            ]
        );
        assert_eq!(
            geometry.quad.positions[1],
            [-(frame_box.origin_x as f32), frame_box.origin_y as f32, 0.0]
        );
        assert_eq!(
            geometry.quad.positions[2],
            [
                -(frame_box.origin_x as f32),
                frame_box.origin_y as f32 - frame_box.height as f32,
                0.0
            ]
        );
        assert_eq!(
            geometry.quad.positions[3],
            [
                frame_box.width as f32 - frame_box.origin_x as f32,
                frame_box.origin_y as f32 - frame_box.height as f32,
                0.0
            ]
        );
        assert_eq!(geometry.quad.indices, [0, 1, 2, 0, 2, 3]);
        // The frame box origin above the frame height is preserved.
        if profile == ClassicProjectileProfile::FireBolt {
            assert_eq!(frame_box.origin_y, 76);
            assert_eq!(frame_box.height, 66);
            assert!(frame_box.origin_y > frame_box.height as i32);
            assert_eq!(geometry.quad.positions[2][1], 10.0);
        }
        if profile == ClassicProjectileProfile::IceBolt {
            assert_eq!(frame_box.origin_y, 71);
            assert_eq!(frame_box.height, 55);
            assert!(frame_box.origin_y > frame_box.height as i32);
        }
    }

    // Specific UV rect/frame crop for Fire direction 4 frame 2 (116x66 page 580x1056).
    let fire = stub_prepared_profile(ClassicProjectileProfile::FireBolt);
    let resolved = stub_resolved_frame(ClassicProjectileProfile::FireBolt, 4, 2);
    let geometry = validate_resolved_projectile_frame(&fire, 4, 2, &resolved).expect("geometry");
    assert_eq!(resolved.source.source, URect::new(232, 264, 116, 66));
    assert_eq!(
        geometry.quad.uvs,
        [
            [0.6, 264.0 / 1056.0],
            [0.4, 264.0 / 1056.0],
            [0.4, 330.0 / 1056.0],
            [0.6, 330.0 / 1056.0],
        ]
    );

    // Synthetic origin-43 frame (origin beyond width/height): never clamped.
    let synthetic_box = FrameBox {
        width: 20,
        height: 30,
        origin_x: 10,
        origin_y: 43,
    };
    let synthetic = SourceRef {
        page: 0,
        source: URect::new(0, 0, 20, 30),
        trim: URect::new(0, 0, 20, 30),
        frame_box: synthetic_box,
    };
    let geometry = d2s_bevy::classic::projectile_material::classic_projectile_quad_geometry(
        synthetic,
        PixelSize::new(20, 30),
    )
    .expect("synthetic geometry");
    assert_eq!(geometry.positions[1][1], 43.0);
    assert_eq!(geometry.positions[2][1], 13.0);
    let center = packed_frame_center(synthetic.trim, synthetic_box).expect("center");
    assert_eq!(center.x, 0.0);
    assert_eq!(center.y, 15.0 - 43.0);
}

fn manifest_sheet(
    value: &serde_json::Value,
    token: &str,
) -> d2s_classic_assets::missiles::MissileSheet {
    let manifest = d2s_classic_assets::missiles::MissileManifest::from_json_bytes(
        &serde_json::to_vec(value).expect("json bytes"),
    )
    .expect("manifest parses");
    manifest.sheet(token).expect("closed token").clone()
}

fn fire_manifest_value() -> serde_json::Value {
    serde_json::json!({
        "firebolt": {
            "file": "sprites/missiles/firebolt.png",
            "directions": 16,
            "framesPerDirection": 5,
            "frameWidth": 116,
            "frameHeight": 66,
            "originX": 58,
            "originY": 76,
            "fps": 25,
            "blend": "add",
            "loopStart": 0,
            "loopEnd": 4,
            "explosion": "fireexplode",
            "light": { "radius": 7, "color": 16757312 }
        }
    })
}

#[test]
fn primary_profile_from_sheet_rejects_layout_fps_blend_unknown_fields_and_aliases() {
    let page_key = stub_page_key(ClassicProjectileProfile::FireBolt);
    let valid_value = fire_manifest_value();
    let valid_sheet = manifest_sheet(&valid_value, "firebolt");
    let prepared = ClassicLiveProjectilePreparedProfile::from_sheet(
        ClassicProjectileProfile::FireBolt,
        &valid_sheet,
        page_key.clone(),
    )
    .expect("valid synthetic firebolt sheet");
    assert_eq!(prepared.profile, ClassicProjectileProfile::FireBolt);
    assert_eq!(
        prepared.policy,
        d2s_classic_assets::missiles::ProjectilePrimaryPlaybackPolicy::FullRange
    );

    // Wrong retained path (token "firebolt" aliased onto another asset).
    for alias_path in [
        "sprites/tiles/blood-moor.png",
        "sprites/missiles/icebolt.png",
        "sprites/overlays/shockhitsm.png",
    ] {
        let mut value = valid_value.clone();
        value["firebolt"]["file"] = serde_json::json!(alias_path);
        let sheet = manifest_sheet(&value, "firebolt");
        assert!(
            matches!(
                ClassicLiveProjectilePreparedProfile::from_sheet(
                    ClassicProjectileProfile::FireBolt,
                    &sheet,
                    page_key.clone()
                ),
                Err(ClassicLiveProjectileError::ManifestProfile { .. })
            ),
            "path alias {alias_path} must fail typed"
        );
    }

    // Wrong frame box/origin/layout.
    for (field, value_json) in [
        ("frameWidth", serde_json::json!(117)),
        ("frameHeight", serde_json::json!(65)),
        ("originX", serde_json::json!(57)),
        ("originY", serde_json::json!(75)),
        ("framesPerDirection", serde_json::json!(4)),
        ("directions", serde_json::json!(8)),
    ] {
        let mut value = valid_value.clone();
        value["firebolt"][field] = value_json;
        if field == "framesPerDirection" {
            // Loop 0..=4 now out of range: manifest parser rejects it; also
            // explicitly test a valid 0..=3 loop variant below.
            assert!(
                d2s_classic_assets::missiles::MissileManifest::from_json_bytes(
                    &serde_json::to_vec(&value).expect("bytes")
                )
                .is_err(),
                "out-of-range loop must fail strict manifest parse"
            );
            value["firebolt"]["loopEnd"] = serde_json::json!(3);
        }
        let sheet = manifest_sheet(&value, "firebolt");
        assert!(
            matches!(
                ClassicLiveProjectilePreparedProfile::from_sheet(
                    ClassicProjectileProfile::FireBolt,
                    &sheet,
                    page_key.clone()
                ),
                Err(ClassicLiveProjectileError::Asset(_))
                    | Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
                    | Err(ClassicLiveProjectileError::InvalidPreparedProfile { .. })
            ),
            "layout mutation {field} must fail typed"
        );
    }
    // Loop range mismatch (non-source loop for Fire).
    let mut wrong_loop = valid_value.clone();
    wrong_loop["firebolt"]["loopStart"] = serde_json::json!(1);
    let sheet = manifest_sheet(&wrong_loop, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::Asset(
            d2s_classic_assets::missiles::ProjectileAssetError::PrimaryProfileLayoutMismatch { .. }
        ))
    ));

    // Wrong exact fps (non-25/1).
    let mut wrong_fps = valid_value.clone();
    wrong_fps["firebolt"]["fps"] = serde_json::json!(30);
    let sheet = manifest_sheet(&wrong_fps, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
    ));
    // Non-integer fps parses as an explicit unsupported exact-rational form
    // and is rejected typed by prepared-profile asset timing.
    let mut non_integer_fps = valid_value.clone();
    non_integer_fps["firebolt"]["fps"] = serde_json::json!(25.5);
    let sheet = manifest_sheet(&non_integer_fps, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::Asset(
            d2s_classic_assets::missiles::ProjectileAssetError::UnsupportedSourceFps { .. }
        ))
    ));

    // Non-additive blend rejected (never alpha fallback).
    let mut wrong_blend = valid_value.clone();
    wrong_blend["firebolt"]["blend"] = serde_json::json!("normal");
    let sheet = manifest_sheet(&wrong_blend, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
    ));

    // Unknown top-level field ("backlit") rejected.
    let mut backlit = valid_value.clone();
    backlit["firebolt"]["backlit"] = serde_json::json!(true);
    let sheet = manifest_sheet(&backlit, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
    ));

    // Class-restricted alias entry is not a primary opening projectile.
    let mut class_alias = valid_value.clone();
    class_alias["firebolt"]["classes"] = serde_json::json!(["sorceress"]);
    let sheet = manifest_sheet(&class_alias, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
    ));

    // Declared event frames rejected.
    let mut events = valid_value.clone();
    events["firebolt"]["events"] = serde_json::json!({"0": 1});
    let sheet = manifest_sheet(&events, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::Asset(_))
    ));

    // Unknown light field rejected.
    let mut unknown_light = valid_value.clone();
    unknown_light["firebolt"]["light"]["blend"] = serde_json::json!(1);
    let sheet = manifest_sheet(&unknown_light, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
    ));

    // Wrong deferred effect metadata (explosion swapped) rejected.
    let mut wrong_explosion = valid_value.clone();
    wrong_explosion["firebolt"]["explosion"] = serde_json::json!("iceexplode");
    let sheet = manifest_sheet(&wrong_explosion, "firebolt");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::UnsupportedManifestMetadata { .. })
    ));

    // Wrong token key for the profile (icebolt entry asked as FireBolt).
    let mut wrong_token_value = valid_value.clone();
    wrong_token_value["icebolt"] = wrong_token_value["firebolt"].clone();
    let manifest = d2s_classic_assets::missiles::MissileManifest::from_json_bytes(
        &serde_json::to_vec(&wrong_token_value).expect("json"),
    )
    .expect("parses with renamed key");
    let sheet = manifest.sheet("icebolt").expect("renamed entry");
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            sheet,
            page_key.clone()
        ),
        Err(ClassicLiveProjectileError::ManifestProfile { .. })
    ));

    // Wrong page size / profile identity in the bound page key.
    let wrong_page_key = ClassicProjectilePageKey {
        profile: ClassicProjectileProfile::IceBolt,
        asset_path: AssetRelPath::parse("sprites/missiles/firebolt.png").unwrap(),
        png_sha256: [0u8; 32],
        rgba8_sha256: [0u8; 32],
        width: 580,
        height: 1056,
    };
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &valid_sheet,
            wrong_page_key
        ),
        Err(ClassicLiveProjectileError::ManifestProfile { .. })
    ));
    let wrong_size_key = ClassicProjectilePageKey {
        width: 579,
        ..page_key.clone()
    };
    assert!(matches!(
        ClassicLiveProjectilePreparedProfile::from_sheet(
            ClassicProjectileProfile::FireBolt,
            &valid_sheet,
            wrong_size_key
        ),
        Err(ClassicLiveProjectileError::ManifestProfile { .. })
    ));
}

#[test]
fn forged_resolved_projectile_frames_fail_typed() {
    let prepared = stub_prepared_profile(ClassicProjectileProfile::FireBolt);
    let good = stub_resolved_frame(ClassicProjectileProfile::FireBolt, 0, 0);
    validate_resolved_projectile_frame(&prepared, 0, 0, &good).expect("good frame");

    let mut wrong_profile = (*good).clone();
    wrong_profile.profile = ClassicProjectileProfile::IceBolt;
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_profile),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut wrong_direction = (*good).clone();
    wrong_direction.direction = 1;
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_direction),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut wrong_frame = (*good).clone();
    wrong_frame.frame = 1;
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_frame),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut wrong_source = (*good).clone();
    wrong_source.source.source = URect::new(116, 0, 116, 66);
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_source),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut wrong_page_key = (*good).clone();
    wrong_page_key.page_key.png_sha256[0] ^= 0xff;
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_page_key),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut wrong_page_path = (*good).clone();
    wrong_page_path.page = Arc::new(ClassicPageImage {
        path: AssetRelPath::parse(ClassicProjectileProfile::IceBolt.asset_path()).unwrap(),
        width: 580,
        height: 1056,
        rgba8: vec![0; 580 * 1056 * 4],
    });
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_page_path),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut wrong_center = (*good).clone();
    wrong_center.center_offset = LogicalPoint::new(0.5, 0.0);
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &wrong_center),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    let mut short_page = (*good).clone();
    short_page.page = Arc::new(ClassicPageImage {
        path: stublike_path(),
        width: 580,
        height: 1056,
        rgba8: vec![0; 3],
    });
    assert!(matches!(
        validate_resolved_projectile_frame(&prepared, 0, 0, &short_page),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));

    // Blocking one-byte pixel forgery: every identity/geometric field
    // (profile, direction, frame, source rect, page key with trusted digest,
    // path, dimensions, buffer length, center offset) is preserved, and only
    // one decoded RGBA8 byte differs. Production validation must hash the
    // actual page bytes and fail typed.
    let mut forged_page = (*good.page).clone();
    forged_page.rgba8[0] ^= 0x01;
    let mut pixel_forged = (*good).clone();
    pixel_forged.page = Arc::new(forged_page.clone());
    assert_eq!(pixel_forged.page_key, good.page_key);
    assert_eq!(pixel_forged.source, good.source);
    assert_eq!(pixel_forged.center_offset, good.center_offset);
    assert_eq!(pixel_forged.page.rgba8.len(), good.page.rgba8.len());
    assert!(!verify_page_rgba_digest(&pixel_forged).expect("digest helper"));
    let error = validate_resolved_projectile_frame(&prepared, 0, 0, &pixel_forged)
        .expect_err("one-byte pixel forgery must fail production validation");
    match error {
        ClassicLiveProjectileError::ResolvedFrameMismatch { profile, reason } => {
            assert_eq!(profile, ClassicProjectileProfile::FireBolt);
            assert!(
                reason.contains("RGBA8 digest"),
                "unexpected digest mismatch reason: {reason}"
            );
        }
        other => panic!("expected ResolvedFrameMismatch, got {other:?}"),
    }

    // Bounded strong-Arc verifier cache: the same verified page allocation is
    // accepted without re-hashing; a forged allocation for the same trusted
    // key/digest is hashed and rejected without being cached.
    let mut verifier = ClassicProjectilePageVerifier::new();
    validate_resolved_projectile_frame_with_verifier(&prepared, 0, 0, &good, &mut verifier)
        .expect("verified good page");
    assert_eq!(verifier.verified_len(), 1);
    assert!(verifier.contains_verified(&good.page, prepared.page_key.rgba8_sha256));
    validate_resolved_projectile_frame_with_verifier(&prepared, 0, 0, &good, &mut verifier)
        .expect("cached strong-Arc pointer identity accepted");
    assert_eq!(verifier.verified_len(), 1);
    assert!(matches!(
        validate_resolved_projectile_frame_with_verifier(
            &prepared,
            0,
            0,
            &pixel_forged,
            &mut verifier
        ),
        Err(ClassicLiveProjectileError::ResolvedFrameMismatch { .. })
    ));
    assert!(!verifier.contains_verified(&pixel_forged.page, prepared.page_key.rgba8_sha256));
    assert_eq!(verifier.verified_len(), 1, "forged page never cached");
    // A fresh allocation of the *valid* bytes is hashed and accepted, and
    // the bounded cache never exceeds its page bound.
    let mut fresh_valid = (*good).clone();
    fresh_valid.page = Arc::new((*good.page).clone());
    validate_resolved_projectile_frame_with_verifier(&prepared, 0, 0, &fresh_valid, &mut verifier)
        .expect("fresh valid allocation hashes and passes");
    assert!(verifier.verified_len() <= MAX_LIVE_PROJECTILE_PAGES);
    assert!(verifier.contains_verified(&fresh_valid.page, prepared.page_key.rgba8_sha256));

    // The upload-point digest guard also rejects a pixel-forged page whose
    // image structure/format/sampler otherwise satisfies the material helper.
    let forged_image = projectile_page_image(&forged_page).expect("forged page still images");
    validate_classic_projectile_source_image(&forged_image)
        .expect("structure check alone would accept forged bytes");
    let upload_error = verify_projectile_image_digest(&prepared.page_key, &forged_image)
        .expect_err("upload digest guard must reject forged bytes");
    assert!(matches!(
        upload_error,
        ClassicLiveProjectileError::ResolvedFrameMismatch { profile, .. }
            if profile == ClassicProjectileProfile::FireBolt
    ));
    let good_image = projectile_page_image(&good.page).expect("good source image");
    verify_projectile_image_digest(&prepared.page_key, &good_image)
        .expect("upload digest guard accepts pinned bytes");
}

fn stublike_path() -> AssetRelPath {
    AssetRelPath::parse("sprites/missiles/firebolt.png").expect("stub path")
}

#[test]
fn page_image_and_compositing_policy_match_material_foundation() {
    let resolved = stub_resolved_frame(ClassicProjectileProfile::FireBolt, 0, 0);
    assert!(verify_page_rgba_digest(&resolved).expect("digest check"));

    let small_page = ClassicPageImage {
        path: stublike_path(),
        width: 3,
        height: 2,
        rgba8: vec![255u8; 3 * 2 * 4],
    };
    let mut image = projectile_page_image(&small_page).expect("source image helper");
    assert_eq!(
        image.texture_descriptor.format,
        CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT
    );
    assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    assert_eq!(image.data.as_deref(), Some(small_page.rgba8.as_slice()));
    validate_classic_projectile_source_image(&image).expect("material validator accepts image");
    assert!(matches!(image.sampler, ImageSampler::Descriptor(_)));
    // Wrong format/sampler/host default is rejected by the material helper.
    image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
    assert!(validate_classic_projectile_source_image(&image).is_err());
    let mut image = projectile_page_image(&small_page).expect("source image helper");
    image.sampler = ImageSampler::nearest();
    assert!(validate_classic_projectile_source_image(&image).is_err());
    let mut image = projectile_page_image(&small_page).expect("source image helper");
    image.sampler = ImageSampler::Default;
    assert!(validate_classic_projectile_source_image(&image).is_err());
    let bad_page = ClassicPageImage {
        path: stublike_path(),
        width: 3,
        height: 2,
        rgba8: vec![0u8; 23],
    };
    assert!(matches!(
        projectile_page_image(&bad_page),
        Err(ClassicLiveProjectileError::SourceImage(_))
    ));

    // Explicit source-encoded compositing space policy: absent/Linear rejected.
    assert_eq!(
        require_source_compositing_space(Some(CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE))
            .expect("explicit Srgb policy"),
        bevy::camera::CompositingSpace::Srgb
    );
    assert!(require_source_compositing_space(None).is_err());
    assert!(
        require_source_compositing_space(Some(bevy::camera::CompositingSpace::Linear)).is_err()
    );
    assert!(
        validate_classic_projectile_compositing_space(Some(bevy::camera::CompositingSpace::Srgb))
            .is_ok()
    );
    assert!(validate_classic_projectile_compositing_space(None).is_err());

    // Shader audit: raw sample only, no sRGB encode/tone-map tail in the
    // fragment shader itself; the raw sample + explicit Srgb compositing is
    // the approved path (no GPU raster comparison is claimed here).
    let shader = include_str!("../src/classic/projectile_material.wesl");
    assert!(shader.contains("textureSample(projectile_texture, projectile_sampler, in.uv)"));
    assert!(!shader.contains("linear_to_srgb"));
    assert!(!shader.contains("tone_mapping"));
    for line in shader.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        assert!(
            !code.contains("clamp") && !code.contains("pow(") && !code.contains("mix("),
            "fragment shader must return the raw source sample: {line}"
        );
    }
}

// ---------------------------------------------------------------------------
// Headless scene integration tests.
// ---------------------------------------------------------------------------

fn active_three_entity_keyframe(
    snap: SnapshotId,
    generation: GenerationId,
    projectiles: Vec<PresentationEntityView>,
) -> PresentationFrameView {
    let mut entities = vec![
        hero_entity(1, generation, 0.0, 0.0),
        fallen_entity(2, generation, 140.0, 40.0),
    ];
    entities.extend(projectiles);
    keyframe_frame(snap, snap.seq as u8, entities, UiSnapshotView::none())
}

#[test]
fn scene_renders_two_same_kind_fire_projectiles_with_one_page_material_and_exact_placements() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    let fire_a = stub_timed_view(ProjectileSkillView::FireBolt, 0, 2_000, 42_000, 1_000);
    let fire_b = stub_timed_view(ProjectileSkillView::FireBolt, 16_384, 1_200, 42_000, 1_200);
    h.push_pair(
        active_three_entity_keyframe(
            snap1,
            generation,
            vec![
                projectile_entity(
                    3,
                    generation,
                    195.0,
                    0.0,
                    ClassicProjectileProfile::FireBolt,
                    fire_a,
                ),
                projectile_entity(
                    4,
                    generation,
                    -40.5,
                    12.25,
                    ClassicProjectileProfile::FireBolt,
                    fire_b,
                ),
            ],
        ),
        staged_sidecar(snap1),
    );
    h.update(ZERO);

    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let active = *h.status().active().unwrap();
    assert_eq!(active.actor_count, 2);
    assert_eq!(active.projectile_count, 2);
    assert_eq!(h.actor_snaps().len(), 2);
    assert_eq!(h.projectile_snaps().len(), 2);
    assert_eq!(h.floor_sprite_count(), 289);

    // Camera explicitly uses the source-encoded compositing space; old actor
    // placement/transforms remain the existing logical-to-Bevy mapping.
    assert_eq!(
        h.camera_compositing_space(),
        Some(bevy::camera::CompositingSpace::Srgb)
    );
    assert_vec3_approx(h.camera_transform().unwrap(), [0.0, 0.0, 0.0], 1e-6);
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero");
    assert_eq!(hero.0.foot_logical, LogicalPoint::new(0.0, 0.0));
    assert_vec3_approx(
        hero.2.translation,
        sprite_bevy_translation(
            LogicalPoint::new(0.0, 0.0),
            hero.0.center_offset,
            actor_depth_z(0.0).unwrap(),
        )
        .unwrap(),
        1e-5,
    );

    let a = h.projectile(3).expect("projectile a");
    let b = h.projectile(4).expect("projectile b");
    assert_eq!(a.info.profile, ClassicProjectileProfile::FireBolt);
    assert_eq!(b.info.profile, ClassicProjectileProfile::FireBolt);
    assert_eq!(a.info.frame, 0);
    assert_eq!(b.info.frame, 1);
    assert_eq!(a.info.direction_turn, 0);
    assert_eq!(b.info.direction_turn, 16_384);
    assert_eq!(a.info.direction, sprite_direction_for_turn(0));
    assert_eq!(b.info.direction, sprite_direction_for_turn(16_384));
    assert_eq!(a.info.anchor_logical, LogicalPoint::new(195.0, 0.0));
    assert_eq!(b.info.anchor_logical, LogicalPoint::new(-40.5, 12.25));
    assert_eq!(a.info.center_offset, LogicalPoint::new(0.0, -43.0));
    assert_eq!(a.info.logical_center, LogicalPoint::new(195.0, -43.0));
    assert_eq!(a.info.depth_z, actor_depth_z(0.0).unwrap());
    assert_eq!(b.info.depth_z, actor_depth_z(12.25).unwrap());
    assert_eq!(a.info.frame_size, [116, 66]);
    assert_eq!(a.info.page_size, [580, 1056]);
    assert_eq!(
        a.info.animation,
        ClientAnimationView::timed_projectile(fire_a)
    );
    assert_eq!(
        a.info.deferred_effects,
        expected_primary_deferred_effects(ClassicProjectileProfile::FireBolt)
    );
    assert_vec3_approx(
        a.transform.translation,
        logical_to_bevy_translation(LogicalPoint::new(195.0, 0.0), actor_depth_z(0.0).unwrap())
            .unwrap(),
        1e-5,
    );
    assert_vec3_approx(
        b.transform.translation,
        logical_to_bevy_translation(
            LogicalPoint::new(-40.5, 12.25),
            actor_depth_z(12.25).unwrap(),
        )
        .unwrap(),
        1e-5,
    );
    // Equivalent centered translation matches the placement helpers.
    let center_translation_expected = sprite_bevy_translation(
        LogicalPoint::new(195.0, 0.0),
        a.info.center_offset,
        a.info.depth_z,
    )
    .unwrap();
    assert_vec3_approx(
        Vec3::new(
            a.transform.translation.x + a.info.center_offset.x,
            a.transform.translation.y - a.info.center_offset.y,
            a.transform.translation.z,
        ),
        center_translation_expected,
        1e-4,
    );

    // Same profile pages => one Image + one material, shared by both entities;
    // different (direction, frame) => two distinct cached meshes.
    assert_eq!(h.material_count(), 1);
    assert_eq!(a.material, b.material);
    assert_ne!(a.mesh, b.mesh);
    assert_eq!(h.mesh_count(), 2);
    // Floor image + hero tight image + fallen page image + one shared Fire page.
    assert_eq!(h.image_count(), 4);
    assert_eq!(h.atlas_count(), 2);

    let material = h.material(&a.material).expect("projectile material");
    let image_handle = material.texture.clone();
    let image = h.image(&image_handle).expect("projectile page image");
    assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    assert_eq!(image.texture_descriptor.size.width, 580);
    assert_eq!(image.texture_descriptor.size.height, 1056);
    validate_classic_projectile_source_image(image).expect("source image contract");
    assert_eq!(
        image.data.as_deref(),
        Some(
            stub_page(ClassicProjectileProfile::FireBolt)
                .rgba8
                .as_slice()
        )
    );
    let expected_page_key = stub_page_key(ClassicProjectileProfile::FireBolt);
    assert_eq!(a.info.page_key, expected_page_key);
    let mesh_a = h.mesh(&a.mesh).expect("mesh a");
    let positions = mesh_a
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .expect("positions");
    let bevy::mesh::VertexAttributeValues::Float32x3(positions) = positions else {
        panic!("expected Float32x3 positions");
    };
    assert_eq!(positions[0], [58.0, 76.0, 0.0]);
    assert_eq!(positions[1], [-58.0, 76.0, 0.0]);
    assert_eq!(positions[2], [-58.0, 10.0, 0.0]);
    assert_eq!(positions[3], [58.0, 10.0, 0.0]);

    // No procedural placeholder components were spawned.
    let world = h.app.world_mut();
    let mut refs = world.query::<&PresentationEntityRef>();
    assert_eq!(refs.iter(&*world).count(), 0);

    // Re-rendering the same accepted snapshot keeps identical projectile
    // frame and cached handles. A large virtual-time delta may advance the
    // bounded hero clip, but projectiles only consume authoritative elapsed.
    let mesh_id = a.mesh.id();
    let material_id = a.material.id();
    let image_id = image_handle.id();
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let a_again = h.projectile(3).expect("projectile a again");
    assert_eq!(a_again.info.frame, 0);
    assert_eq!(a_again.mesh.id(), mesh_id);
    assert_eq!(a_again.material.id(), material_id);
    assert_eq!(h.image_count(), 4);
    assert_eq!(h.material_count(), 1);
    h.update(ONE_SECOND);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let a_big_delta = h.projectile(3).expect("projectile a after big delta");
    assert_eq!(a_big_delta.info.frame, 0);
    assert_eq!(a_big_delta.mesh.id(), mesh_id);
    assert_eq!(a_big_delta.material.id(), material_id);
    assert_eq!(h.material_count(), 1);

    // Same elapsed/direction under Pause UI produces the same frame; next
    // authoritative elapsed advance selects the next frame deterministically.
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
        staged_sidecar(snap2),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.projectile(3).unwrap().info.frame, 0);

    let snap3 = snapshot(1, 0, 3);
    let fire_a5 = stub_timed_view(ProjectileSkillView::FireBolt, 0, 7_000, 42_000, 5_000);
    let fire_b5 = stub_timed_view(ProjectileSkillView::FireBolt, 16_384, 7_000, 42_000, 6_000);
    h.push_pair(
        delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 3,
                        generation,
                    })
                    .with_position(PositionView::new(210.0, 5.0))
                    .with_animation(ClientAnimationView::timed_projectile(fire_a5)),
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 4,
                        generation,
                    })
                    .with_animation(ClientAnimationView::timed_projectile(fire_b5)),
                ],
                ui: Some(UiSnapshotView::screen(2, 2)),
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap3),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let a5 = h.projectile(3).unwrap();
    let b5 = h.projectile(4).unwrap();
    assert_eq!(a5.info.frame, 4, "elapsed 5000 Fire selects frame 4");
    assert_eq!(b5.info.frame, 0, "elapsed 6000 Fire wraps to frame 0");
    assert_eq!(a5.info.anchor_logical, LogicalPoint::new(210.0, 5.0));
    assert_eq!(a5.info.elapsed_units, 5_000);
    // Same page image/material handles reused across frames; mesh keys differ.
    assert_eq!(a5.material.id(), material_id);
    assert_ne!(a5.mesh.id(), b5.mesh.id());
    assert_eq!(h.material(&a5.material).unwrap().texture.id(), image_id);
    assert_eq!(h.material_count(), 1);
    assert_eq!(
        h.mesh_count(),
        2,
        "only the two active frame keys remain cached"
    );
}

#[test]
fn scene_renders_five_charged_projectiles_unique_directions_and_never_frame9() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let turns = [0u16, 10_000, 20_000, 30_000, 60_000];
    let elapsed = [1_000i64, 2_000, 2_400, 10_799, 10_800];
    let expected_frames = [0u32, 1, 2, 8, 2];
    let mut projectiles = Vec::new();
    for index in 0..5 {
        let view = stub_timed_view(
            ProjectileSkillView::ChargedBolt,
            turns[index],
            12_000,
            82_320,
            elapsed[index],
        );
        projectiles.push(projectile_entity(
            10 + index as u32,
            generation,
            10.0 * index as f32,
            -5.0 * index as f32,
            ClassicProjectileProfile::ChargedBolt,
            view,
        ));
    }
    let frame = active_three_entity_keyframe(snap, generation, projectiles);
    h.push_pair(frame, staged_sidecar(snap));
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.status().active().unwrap().projectile_count, 5);
    assert_eq!(h.projectile_snaps().len(), 5);
    assert_eq!(h.material_count(), 1);
    // Floor + hero + fallen + one Charged page = 4 images total.
    assert_eq!(h.image_count(), 4);
    for index in 0..5 {
        let snap_info = h.projectile(10 + index as u32).expect("charged projectile");
        assert_eq!(
            snap_info.info.profile,
            ClassicProjectileProfile::ChargedBolt
        );
        assert_eq!(snap_info.info.frame, expected_frames[index]);
        assert_ne!(snap_info.info.frame, 9);
        assert_eq!(
            snap_info.info.direction,
            sprite_direction_for_turn(turns[index])
        );
        assert_eq!(snap_info.info.direction_turn, turns[index]);
        assert_eq!(snap_info.info.frame_size, [85, 78]);
        assert_eq!(snap_info.info.page_size, [850, 1248]);
        assert_eq!(snap_info.info.center_offset, LogicalPoint::new(1.5, -3.0));
        assert_eq!(
            snap_info.info.deferred_effects.overlay.as_deref(),
            Some("lightning")
        );
        assert_eq!(
            snap_info
                .info
                .deferred_effects
                .light
                .as_ref()
                .map(|light| light.flicker),
            Some(Some(4))
        );
        let image = h
            .image(&h.material(&snap_info.material).unwrap().texture.clone())
            .expect("page");
        assert_eq!(
            (
                image.texture_descriptor.size.width,
                image.texture_descriptor.size.height
            ),
            (850, 1248)
        );
    }
    assert!(h.mesh_count() <= 5, "only per-key meshes exist");
    assert!(
        h.mesh_count() >= 3,
        "distinct directions/frames use distinct meshes"
    );
}

#[test]
fn scene_updates_retires_and_epoch_reset_clears_projectile_assets() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    let ice_a = stub_timed_view(ProjectileSkillView::IceBolt, 30_000, 2_000, 42_000, 1_000);
    let ice_b = stub_timed_view(ProjectileSkillView::IceBolt, 45_000, 2_000, 42_000, 1_200);
    h.push_pair(
        active_three_entity_keyframe(
            snap1,
            generation,
            vec![
                projectile_entity(
                    3,
                    generation,
                    10.0,
                    20.0,
                    ClassicProjectileProfile::IceBolt,
                    ice_a,
                ),
                projectile_entity(
                    4,
                    generation,
                    30.0,
                    40.0,
                    ClassicProjectileProfile::IceBolt,
                    ice_b,
                ),
            ],
        ),
        staged_sidecar(snap1),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.projectile_snaps().len(), 2);
    assert_eq!(h.status().active().unwrap().projectile_count, 2);
    let b_mesh = h.projectile(4).unwrap().mesh.id();

    // Update one projectile and retire the other in a single accepted delta.
    let snap2 = snapshot(1, 0, 2);
    let ice_a2 = stub_timed_view(ProjectileSkillView::IceBolt, 30_000, 7_200, 42_000, 6_000);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 3,
                        generation,
                    })
                    .with_position(PositionView::new(10.0, 20.0))
                    .with_animation(ClientAnimationView::timed_projectile(ice_a2)),
                ],
                retired: vec![PresentationEntityId {
                    slot: 4,
                    generation,
                }],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.projectile_snaps().len(), 1);
    assert!(
        h.projectile(4).is_none(),
        "retired projectile entity despawned"
    );
    let kept = h.projectile(3).unwrap();
    assert_eq!(kept.info.frame, 5, "elapsed 6000 Ice selects frame 5");
    assert_eq!(h.status().active().unwrap().projectile_count, 1);
    assert_eq!(
        h.material_count(),
        1,
        "one Ice page despite both projectiles sharing it"
    );
    // Active mesh is present; the retired projectile's frame key (only used by
    // the despawned entity) and its mesh asset are removed.
    assert!(h.mesh(&kept.mesh).is_some());
    assert_eq!(h.mesh_count(), 1);
    assert!(
        h.app
            .world()
            .resource::<Assets<Mesh>>()
            .get(b_mesh)
            .is_none(),
        "retired frame mesh asset removed"
    );

    // A new session/generation keyframe advances the bridge render epoch and
    // clears all live actor/projectile sprites and cached assets.
    let snap3 = snapshot(2, 0, 1);
    let ice_new = stub_timed_view(ProjectileSkillView::IceBolt, 30_000, 2_000, 42_000, 1_000);
    h.push_pair(
        keyframe_frame(
            snap3,
            3,
            vec![
                hero_entity(1, GenerationId(0), 0.0, 0.0),
                projectile_entity(
                    5,
                    GenerationId(0),
                    12.0,
                    14.0,
                    ClassicProjectileProfile::IceBolt,
                    ice_new,
                ),
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap3),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.projectile_snaps().len(), 1);
    assert_eq!(h.projectile_snaps()[0].info.presentation_id.slot, 5);
    assert_eq!(h.projectile_snaps()[0].info.frame, 0);
    assert_eq!(h.status().active().unwrap().projectile_count, 1);
    // Old epoch projectile entities are gone; only new assets remain.
    assert!(h.projectile(3).is_none());
    assert_eq!(h.material_count(), 1);
    assert_eq!(h.mesh_count(), 1);
    // Floor + hero tight + current Ice page = 3 images (old page/hero images cleared).
    assert_eq!(h.image_count(), 3);
    assert_eq!(h.atlas_count(), 1);
}

#[test]
fn scene_projectile_errors_are_typed_atomic_and_recoverable() {
    // Appearance/skill mismatch.
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    let fire = stub_timed_view(ProjectileSkillView::FireBolt, 0, 2_000, 42_000, 1_000);
    // Fire skill with Charged appearance.
    let (charged_visual, charged_variant) = appearance_for(ClassicProjectileProfile::ChargedBolt);
    let mismatched = entity(
        3,
        generation,
        5.0,
        5.0,
        charged_visual,
        charged_variant,
        ClientAnimationView::timed_projectile(fire),
    );
    h.push_pair(
        active_three_entity_keyframe(snap1, generation, vec![mismatched]),
        staged_sidecar(snap1),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::Projectile(
            ClassicLiveProjectileError::AppearanceMismatch { .. }
        ))
    ));
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.projectile_snaps().len(), 0);
    assert_eq!(h.image_count(), 1, "only startup floor image remains");
    assert_eq!(h.atlas_count(), 1);
    assert_eq!(h.mesh_count(), 0);
    assert_eq!(h.material_count(), 0);
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap1));

    // Legitimate recovery keyframe renders projectiles again.
    let snap2 = snapshot(1, 0, 2);
    let ice = stub_timed_view(ProjectileSkillView::IceBolt, 0, 2_000, 42_000, 1_000);
    h.push_pair(
        active_three_entity_keyframe(
            snap2,
            generation,
            vec![projectile_entity(
                4,
                generation,
                1.0,
                2.0,
                ClassicProjectileProfile::IceBolt,
                ice,
            )],
        ),
        staged_sidecar(snap2),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.projectile_snaps().len(), 1);

    // Unknown nonprojectile appearance still reports UnsupportedLiveActor.
    let mut h_unknown = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let snap_u = snapshot(1, 0, 1);
    let unknown = entity(9, generation, 0.0, 0.0, 0x7777, 1, hero_unavailable());
    h_unknown.push_pair(
        keyframe_frame(
            snap_u,
            1,
            vec![hero_entity(1, generation, 0.0, 0.0), unknown],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap_u),
    );
    h_unknown.update(ZERO);
    assert!(matches!(
        h_unknown.status().error(),
        Some(ClassicLiveSceneError::UnsupportedLiveActor {
            visual: 0x7777,
            variant: 1
        })
    ));

    // A projectile appearance without TimedProjectile is a typed kind mismatch.
    let mut h_kind = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let snap_k = snapshot(1, 0, 1);
    let (fire_visual, fire_variant) = appearance_for(ClassicProjectileProfile::FireBolt);
    let wrong_kind = entity(
        8,
        generation,
        3.0,
        3.0,
        fire_visual,
        fire_variant,
        hero_unavailable(),
    );
    h_kind.push_pair(
        keyframe_frame(
            snap_k,
            1,
            vec![
                hero_entity(1, generation, 0.0, 0.0),
                fallen_entity(2, generation, 140.0, 40.0),
                wrong_kind,
            ],
            UiSnapshotView::none(),
        ),
        staged_sidecar(snap_k),
    );
    h_kind.update(ZERO);
    assert!(matches!(
        h_kind.status().error(),
        Some(ClassicLiveSceneError::Projectile(
            ClassicLiveProjectileError::AppearanceMismatch { .. }
        ))
    ));
    assert_eq!(h_kind.actor_snaps().len(), 0);

    // Legacy no-capability prepared scene keeps typed UnsupportedTimedProjectile.
    let mut h_legacy = ProjectileHarness::new(synthetic_prepared_legacy());
    let snap_l = snapshot(1, 0, 1);
    h_legacy.push_pair(
        active_three_entity_keyframe(
            snap_l,
            generation,
            vec![projectile_entity(
                3,
                generation,
                5.0,
                5.0,
                ClassicProjectileProfile::FireBolt,
                fire,
            )],
        ),
        staged_sidecar(snap_l),
    );
    h_legacy.update(ZERO);
    assert!(matches!(
        h_legacy.status().error(),
        Some(ClassicLiveSceneError::UnsupportedTimedProjectile { .. })
    ));

    // Capability-bearing prepared scene without a plugin appearance mapping
    // fails typed MissingAppearanceMapping.
    let plugin =
        ClassicLiveScenePlugin::new(synthetic_prepared_with_projectiles(), harness_profile())
            .expect("legacy plugin constructor");
    let mut h_missing = ProjectileHarness::with_plugin(plugin);
    h_missing.push_pair(
        active_three_entity_keyframe(
            snap_l,
            generation,
            vec![projectile_entity(
                3,
                generation,
                5.0,
                5.0,
                ClassicProjectileProfile::FireBolt,
                fire,
            )],
        ),
        staged_sidecar(snap_l),
    );
    h_missing.update(ZERO);
    assert!(matches!(
        h_missing.status().error(),
        Some(ClassicLiveSceneError::Projectile(
            ClassicLiveProjectileError::MissingAppearanceMapping { .. }
        ))
    ));

    // Provider with no projectile implementation fails typed before mutation.
    let metadata = live_metadata();
    let provider = StubProvider::new(metadata.clone()).without_projectiles();
    let prepared = PreparedClassicLiveScene::new_with_projectiles(
        Box::new(provider),
        synthetic_floor(),
        metadata,
        stub_prepared_profiles(),
    )
    .expect("capability with non-projectile provider validates");
    let mut h_no_provider = ProjectileHarness::new(prepared);
    let snap_p = snapshot(1, 0, 1);
    h_no_provider.push_pair(
        active_three_entity_keyframe(
            snap_p,
            generation,
            vec![projectile_entity(
                3,
                generation,
                5.0,
                5.0,
                ClassicProjectileProfile::FireBolt,
                fire,
            )],
        ),
        staged_sidecar(snap_p),
    );
    h_no_provider.update(ZERO);
    assert!(matches!(
        h_no_provider.status().error(),
        Some(ClassicLiveSceneError::Projectile(
            ClassicLiveProjectileError::ProviderUnsupported { .. }
        ))
    ));
    assert_eq!(h_no_provider.actor_snaps().len(), 0);
    assert_eq!(h_no_provider.projectile_snaps().len(), 0);
}

#[test]
fn forged_page_pixels_with_trusted_identity_fail_typed_before_scene_mutation_and_recover() {
    let generation = GenerationId(0);

    // 1. Public prepared-scene provider path: a provider returning a frame
    // whose page bytes are forged under trusted identity/metadata must fail
    // typed `ResolvedFrameMismatch` before any geometry/scene state exists.
    {
        let forge = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let forged_resolves = Arc::new(AtomicUsize::new(0));
        let prepared = forging_prepared_scene(forge.clone(), forged_resolves.clone());
        let error = prepared
            .resolve_projectile_frame(ClassicProjectileProfile::FireBolt, 0, 0)
            .expect_err("forged provider page must fail resolved-frame validation");
        match error {
            ClassicLiveSceneError::Projectile(
                ClassicLiveProjectileError::ResolvedFrameMismatch { profile, reason },
            ) => {
                assert_eq!(profile, ClassicProjectileProfile::FireBolt);
                assert!(reason.contains("RGBA8 digest"), "{reason}");
            }
            other => panic!(
                "expected typed ResolvedFrameMismatch via prepared provider path, got {other:?}"
            ),
        }
        assert_eq!(forged_resolves.load(Ordering::SeqCst), 1);
    }

    // 2. Full ClassicLiveScene apply path. Start valid, then arm the provider
    // to return one-byte-forged page bytes for an updated projectile (with a
    // co-generated valid Ice projectile in the same accepted delta), and
    // snapshot/diff every observable actor/projectile component, asset store
    // handle ID + content digest, and the camera.
    let forge = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let forged_resolves = Arc::new(AtomicUsize::new(0));
    let prepared = forging_prepared_scene(forge.clone(), forged_resolves.clone());
    let prepared_profiles = stub_prepared_profiles();
    let fire_prepared = prepared_profiles
        .get(&ClassicProjectileProfile::FireBolt)
        .expect("prepared Fire profile");
    let stub_fire_page = stub_page(ClassicProjectileProfile::FireBolt);
    let mut forged_page = (*stub_fire_page).clone();
    forged_page.rgba8[0] ^= 0x01;
    let forged_digest = sha256_bytes(&forged_page.rgba8);
    assert_ne!(forged_digest, fire_prepared.page_key.rgba8_sha256);

    let mut h = ProjectileHarness::new(prepared);
    let snap1 = snapshot(1, 0, 1);
    let fire_a = stub_timed_view(ProjectileSkillView::FireBolt, 3_007, 2_000, 42_000, 1_000);
    h.push_pair(
        active_three_entity_keyframe(
            snap1,
            generation,
            vec![projectile_entity(
                3,
                generation,
                195.0,
                0.0,
                ClassicProjectileProfile::FireBolt,
                fire_a,
            )],
        ),
        staged_sidecar(snap1),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let before = h.scene_snapshot();
    assert_eq!(before.actors.len(), 2);
    assert_eq!(before.projectiles.len(), 1);
    assert_eq!(before.images.len(), 4);
    assert_eq!(before.meshes.len(), 1);
    assert_eq!(before.materials.len(), 1);
    assert_eq!(before.atlases.len(), 2);
    assert!(
        before
            .images
            .iter()
            .any(|image| image.data_sha256 == fire_prepared.page_key.rgba8_sha256),
        "valid Fire page image is present before the invalid frame"
    );
    assert!(
        before
            .images
            .iter()
            .all(|image| image.data_sha256 != forged_digest)
    );
    let fire_info_before = before.projectiles[0].info.clone();
    assert_eq!(fire_info_before.frame, 0);
    let fire_mesh_before = before.projectiles[0].mesh.clone();
    let fire_material_before = before.projectiles[0].material.clone();
    let fire_image_before = before
        .images
        .iter()
        .find(|image| image.data_sha256 == fire_prepared.page_key.rgba8_sha256)
        .expect("Fire page image snapshot")
        .clone();
    let before_actor_image_ids: Vec<String> = before
        .actors
        .iter()
        .map(|actor| actor.sprite_image.clone())
        .collect();
    let before_camera = (before.camera_translation, before.camera_compositing_space);
    assert_eq!(before_camera.1, Some(bevy::camera::CompositingSpace::Srgb));

    // Arm forgery; update slot 3 to frame 1 and spawn a co-generated valid Ice
    // projectile. Preflight must reject before committing either projectile.
    forge.store(true, Ordering::SeqCst);
    let snap2 = snapshot(1, 0, 2);
    let fire_b = stub_timed_view(ProjectileSkillView::FireBolt, 3_007, 3_200, 42_000, 1_200);
    let ice_valid = stub_timed_view(ProjectileSkillView::IceBolt, 48_000, 2_000, 42_000, 1_000);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                spawns: vec![projectile_entity(
                    4,
                    generation,
                    30.0,
                    30.0,
                    ClassicProjectileProfile::IceBolt,
                    ice_valid,
                )],
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 3,
                        generation,
                    })
                    .with_position(PositionView::new(210.0, 5.0))
                    .with_animation(ClientAnimationView::timed_projectile(fire_b)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2),
    );
    h.update(ZERO);
    assert!(forged_resolves.load(Ordering::SeqCst) >= 1);
    match h.status().error() {
        Some(ClassicLiveSceneError::Projectile(
            ClassicLiveProjectileError::ResolvedFrameMismatch { profile, reason },
        )) => {
            assert_eq!(*profile, ClassicProjectileProfile::FireBolt);
            assert!(reason.contains("RGBA8 digest"), "{reason}");
        }
        other => panic!("expected typed ResolvedFrameMismatch from scene, got {other:?}"),
    }
    assert_eq!(h.bridge().accepted_snapshot(), Some(snap2));
    let after = h.scene_snapshot();

    // Existing sticky-error clear semantics (documented contract): prior
    // actor/projectile sprites and their caches are cleared rather than kept
    // stale, while the floor image/atlas remain byte-for-byte untouched. No
    // forged bytes, no partial valid-Ice assets, and no newly inserted asset
    // handles exist anywhere.
    assert!(after.actors.is_empty(), "actors cleared by sticky error");
    assert!(
        after.projectiles.is_empty(),
        "projectiles cleared by sticky error"
    );
    assert!(after.meshes.is_empty(), "no projectile mesh committed");
    assert!(
        after.materials.is_empty(),
        "no projectile material committed"
    );
    assert_eq!(
        after.images.len(),
        1,
        "only the untouched floor image remains"
    );
    assert_eq!(
        after.atlases.len(),
        1,
        "only the untouched floor atlas remains"
    );
    let floor_image_after = &after.images[0];
    let floor_image_before = before
        .images
        .iter()
        .find(|image| image.id == floor_image_after.id)
        .expect("remaining image existed before failure (same handle, not a new insertion)");
    assert_eq!(
        floor_image_after, floor_image_before,
        "floor image unchanged byte-for-byte (same ID, format, sampler, digest)"
    );
    let floor_atlas_after = &after.atlases[0];
    let floor_atlas_before = before
        .atlases
        .iter()
        .find(|atlas| atlas.id == floor_atlas_after.id)
        .expect("remaining atlas existed before failure");
    assert_eq!(floor_atlas_after, floor_atlas_before);
    // Every prior actor/projectile handle is removed (not mutated in place).
    assert_ne!(floor_image_after.id, fire_image_before.id);
    assert!(
        before_actor_image_ids
            .iter()
            .all(|id| id != &floor_image_after.id)
    );
    assert!(!after.materials.iter().any(|m| m.id == fire_material_before));
    assert!(!after.meshes.iter().any(|m| m.id == fire_mesh_before));
    assert!(
        after
            .images
            .iter()
            .all(|image| image.data_sha256 != forged_digest)
    );
    assert!(
        after
            .images
            .iter()
            .all(|image| image.data_sha256 != fire_prepared.page_key.rgba8_sha256),
        "old Fire page asset was removed on sticky error"
    );
    // Camera untouched on failed preflight.
    assert_eq!(after.camera_translation, before.camera_translation);
    assert_eq!(
        after.camera_compositing_space,
        before.camera_compositing_space
    );

    // Recovery: a fresh valid keyframe renders real projectile assets again
    // from digest-verified pages.
    forge.store(false, Ordering::SeqCst);
    let snap3 = snapshot(1, 0, 3);
    let fire_recovered =
        stub_timed_view(ProjectileSkillView::FireBolt, 3_007, 7_000, 42_000, 5_000);
    h.push_pair(
        active_three_entity_keyframe(
            snap3,
            generation,
            vec![projectile_entity(
                3,
                generation,
                195.0,
                0.0,
                ClassicProjectileProfile::FireBolt,
                fire_recovered,
            )],
        ),
        staged_sidecar(snap3),
    );
    h.update(ZERO);
    assert!(
        h.status().is_active(),
        "recovery error: {:?}",
        h.status().error()
    );
    assert_eq!(h.status().active().unwrap().projectile_count, 1);
    let recovered = h.scene_snapshot();
    assert_eq!(recovered.actors.len(), 2);
    assert_eq!(recovered.projectiles.len(), 1);
    assert_eq!(recovered.projectiles[0].info.frame, 4);
    assert_eq!(recovered.meshes.len(), 1);
    assert_eq!(recovered.materials.len(), 1);
    assert!(
        recovered
            .images
            .iter()
            .any(|image| image.data_sha256 == fire_prepared.page_key.rgba8_sha256),
        "recovered Fire page image has pinned digest"
    );
    assert!(
        recovered
            .images
            .iter()
            .all(|image| image.data_sha256 != forged_digest)
    );
}

#[test]
fn scene_rejects_too_many_projectiles_atomically() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let mut projectiles = Vec::new();
    for index in 0..=MAX_LIVE_PROJECTILES {
        let view = stub_timed_view(ProjectileSkillView::FireBolt, 0, 2_000, 42_000, 1_000);
        projectiles.push(projectile_entity(
            100 + index as u32,
            generation,
            index as f32,
            0.0,
            ClassicProjectileProfile::FireBolt,
            view,
        ));
    }
    h.push_pair(
        active_three_entity_keyframe(snap, generation, projectiles),
        staged_sidecar(snap),
    );
    h.update(ZERO);
    assert!(matches!(
        h.status().error(),
        Some(ClassicLiveSceneError::Projectile(
            ClassicLiveProjectileError::TooManyLiveProjectiles { .. }
        ))
    ));
    assert_eq!(h.actor_snaps().len(), 0);
    assert_eq!(h.projectile_snaps().len(), 0);
    assert_eq!(h.image_count(), 1);
    assert_eq!(h.mesh_count(), 0);
}

#[test]
fn scene_mesh_cache_is_bounded_and_removes_unused_mesh_assets() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let start = stub_timed_view(ProjectileSkillView::FireBolt, 0, 2_000, 42_000, 1_000);
    h.push_pair(
        active_three_entity_keyframe(
            snap,
            generation,
            vec![projectile_entity(
                3,
                generation,
                0.0,
                0.0,
                ClassicProjectileProfile::FireBolt,
                start,
            )],
        ),
        staged_sidecar(snap),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    // Fire has 5 frames x 16 directions = 80 possible keys > 64 cache cap.
    // Drive every direction/frame key through accepted deltas.
    let turns = [
        0u16, 1_034, 3_364, 6_701, 12_435, 20_334, 26_068, 29_405, 31_735, 33_802, 36_132, 39_469,
        45_203, 53_102, 58_836, 62_173,
    ];
    let mut seq = 1u64;
    let mut previous = snap;
    for turn in turns {
        for frame_index in 0..5u64 {
            let elapsed = 1_000 + 1_200 * frame_index;
            let view = stub_timed_view(
                ProjectileSkillView::FireBolt,
                turn,
                2_000 + elapsed as i64,
                42_000,
                elapsed as i64,
            );
            seq += 1;
            let next = snapshot(1, 0, seq);
            h.push_pair(
                delta_frame(
                    next,
                    previous,
                    (seq & 0xff) as u8,
                    DeltaView {
                        updates: vec![
                            EntityUpdateView::new(PresentationEntityId {
                                slot: 3,
                                generation,
                            })
                            .with_animation(ClientAnimationView::timed_projectile(view)),
                        ],
                        ..DeltaView::empty()
                    },
                ),
                staged_sidecar(next),
            );
            h.update(ZERO);
            assert!(
                h.status().is_active(),
                "seq {seq} error: {:?}",
                h.status().error()
            );
            assert!(
                h.mesh_count() <= MAX_LIVE_PROJECTILE_FRAMES,
                "mesh assets bounded after seq {seq}: {}",
                h.mesh_count()
            );
            assert_eq!(
                h.mesh_count(),
                1,
                "only the current active frame mesh remains"
            );
            previous = next;
        }
    }
    assert_eq!(h.mesh_count(), 1);
    assert_eq!(h.material_count(), 1);
    assert_eq!(h.image_count(), 4);
}

#[test]
fn scene_keeps_actor_presentation_unchanged_and_material_audit_is_exact() {
    // Compare old actor presentation with legacy plugin vs projectile-capable
    // plugin for the same accepted actor-only keyframe. No GPU raster capture
    // is available in this headless test; component-level actor/camera data is
    // identical and the camera/color-space decision is explicit.
    let snap = snapshot(1, 0, 1);
    let generation = GenerationId(0);
    let mut legacy = ProjectileHarness::with_plugin(
        ClassicLiveScenePlugin::new(synthetic_prepared_legacy(), harness_profile())
            .expect("legacy plugin"),
    );
    let mut complete = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    for harness in [&mut legacy, &mut complete] {
        harness.push_pair(
            keyframe_frame(
                snap,
                1,
                vec![
                    hero_entity(1, generation, 0.0, 0.0),
                    fallen_entity(2, generation, 140.0, 40.0),
                ],
                UiSnapshotView::none(),
            ),
            staged_sidecar(snap),
        );
        harness.update(ZERO);
        assert!(harness.status().is_active());
    }
    for role in [ClassicLiveActorRole::Hero, ClassicLiveActorRole::Fallen1] {
        let old = legacy.actor(role).expect("legacy actor");
        let new = complete.actor(role).expect("new actor");
        assert_eq!(old.0, new.0);
        assert_eq!(old.1.color, new.1.color);
        assert_eq!(old.1.flip_x, new.1.flip_x);
        assert_eq!(old.1.flip_y, new.1.flip_y);
        assert_eq!(old.2.translation, new.2.translation);
        assert_eq!(old.2.rotation, new.2.rotation);
        assert_eq!(old.2.scale, new.2.scale);
        assert_eq!(
            old.1.texture_atlas.as_ref().map(|atlas| atlas.index),
            new.1.texture_atlas.as_ref().map(|atlas| atlas.index)
        );
    }
    assert_eq!(legacy.camera_transform(), complete.camera_transform());
    // The complete plugin explicitly uses source-encoded Srgb compositing;
    // legacy plugin also spawns the same camera component (camera is shared
    // live-scene infrastructure), so old camera transform/actor sprites are
    // unchanged while compositing is explicit.
    assert_eq!(
        complete.camera_compositing_space(),
        Some(bevy::camera::CompositingSpace::Srgb)
    );
    let _ = legacy.camera_compositing_space();

    // Material contract audit (pure, no GPU compile claimed): the material's
    // fragment shader is the raw sample and the specialization replaces the
    // generic Mesh2d alpha-blend target with explicit ONE/ONE/Add.
    let image = projectile_page_image(&ClassicPageImage {
        path: stublike_path(),
        width: 2,
        height: 2,
        rgba8: vec![1, 2, 3, 255, 0, 0, 0, 0, 4, 5, 6, 255, 0, 0, 0, 0],
    })
    .expect("source image");
    validate_classic_projectile_source_image(&image).expect("material image contract");
    assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    assert_eq!(
        CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE,
        bevy::camera::CompositingSpace::Srgb
    );
    assert_eq!(
        validate_classic_projectile_compositing_space(Some(bevy::camera::CompositingSpace::Srgb))
            .unwrap(),
        bevy::camera::CompositingSpace::Srgb
    );
}

#[test]
fn scene_does_not_duplicate_page_assets_across_many_frames() {
    let mut h = ProjectileHarness::new(synthetic_prepared_with_projectiles());
    let generation = GenerationId(0);
    let snap = snapshot(1, 0, 1);
    let start = stub_timed_view(ProjectileSkillView::ChargedBolt, 0, 2_000, 82_320, 1_000);
    h.push_pair(
        active_three_entity_keyframe(
            snap,
            generation,
            vec![projectile_entity(
                3,
                generation,
                0.0,
                0.0,
                ClassicProjectileProfile::ChargedBolt,
                start,
            )],
        ),
        staged_sidecar(snap),
    );
    h.update(ZERO);
    assert!(h.status().is_active());
    let first = h.projectile(3).unwrap();
    let material_id = first.material.id();
    let image_id = h.material(&first.material).unwrap().texture.id();
    let image = h
        .image(&h.material(&first.material).unwrap().texture)
        .unwrap();
    assert_eq!(
        (
            image.texture_descriptor.size.width,
            image.texture_descriptor.size.height
        ),
        (850, 1248)
    );
    let mut previous = snap;
    let mut seq = 1u64;
    for direction in 1..=8u16 {
        let turn = direction * 3_500;
        let elapsed = 1_000 + direction as i64 * 1_200;
        let view = stub_timed_view(
            ProjectileSkillView::ChargedBolt,
            turn,
            100_000,
            82_320,
            elapsed,
        );
        seq += 1;
        let next = snapshot(1, 0, seq);
        h.push_pair(
            delta_frame(
                next,
                previous,
                seq as u8,
                DeltaView {
                    updates: vec![
                        EntityUpdateView::new(PresentationEntityId {
                            slot: 3,
                            generation,
                        })
                        .with_animation(ClientAnimationView::timed_projectile(view)),
                    ],
                    ..DeltaView::empty()
                },
            ),
            staged_sidecar(next),
        );
        h.update(ZERO);
        assert!(h.status().is_active(), "error: {:?}", h.status().error());
        let snap_info = h.projectile(3).unwrap();
        assert_ne!(snap_info.info.frame, 9);
        assert_eq!(snap_info.material.id(), material_id);
        assert_eq!(h.material_count(), 1);
        assert_eq!(
            h.image_count(),
            4,
            "page image created once, never per frame"
        );
        assert_eq!(
            h.material(&snap_info.material).unwrap().texture.id(),
            image_id
        );
        previous = next;
    }
}

#[test]
fn expected_counts_and_limits_are_bounded_constants() {
    assert_eq!(MAX_LIVE_PROJECTILES, 64);
    assert_eq!(MAX_LIVE_PROJECTILE_FRAMES, 64);
    assert_eq!(MAX_LIVE_PROJECTILE_PAGES, 3);
}

// ---------------------------------------------------------------------------
// Opt-in real snapshot tests.
// ---------------------------------------------------------------------------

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

struct CountingPack<'a> {
    inner: &'a LocalClassicPack,
    retained_reads: Arc<Mutex<BTreeMap<String, usize>>>,
}

impl ClassicPackReader for CountingPack<'_> {
    fn provenance(&self) -> &PackProvenance {
        self.inner.provenance()
    }

    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.inner.read_verified_manifest(rel, max_bytes)
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        *self
            .retained_reads
            .lock()
            .expect("read counter lock")
            .entry(rel.as_str().to_string())
            .or_insert(0) += 1;
        self.inner.read_retained_file(rel, max_bytes)
    }
}

#[test]
fn real_snapshot_projectile_pages_resolver_cache_and_scene_opt_in() {
    let Some((root, provenance_path)) = opt_in_paths() else {
        eprintln!(
            "skipped real_snapshot_projectile_pages_resolver_cache_and_scene_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let local = LocalClassicPack::open(&root, &provenance_path).expect("open validated pack");
    let reads = Arc::new(Mutex::new(BTreeMap::new()));
    let mut resolver = ClassicFrameResolver::from_pack(CountingPack {
        inner: &local,
        retained_reads: reads.clone(),
    });
    let prepared_profiles = resolver
        .preflight_live_projectiles()
        .expect("real projectile preflight");
    assert_eq!(prepared_profiles.len(), 3);
    // Each projectile PNG read exactly once during preflight.
    {
        let reads = reads.lock().unwrap();
        for profile in ClassicProjectileProfile::ALL {
            assert_eq!(
                reads.get(profile.asset_path()).copied(),
                Some(1),
                "page {} read once",
                profile.asset_path()
            );
        }
    }
    let expected = [
        (
            ClassicProjectileProfile::FireBolt,
            580u32,
            1056u32,
            "7a4278903fefe528452454986b3c4479d6f923159b3fcd6037bf1fa31b57d449",
            "d8c02aa43279ffb087ec40089a72aff1043ab11fa75528b97f2039068f07f16b",
            (116u32, 66, 58, 76),
            5u32,
        ),
        (
            ClassicProjectileProfile::IceBolt,
            552,
            880,
            "12327143b716fd8643a3188272b79425335f34c262e65bcd82a97ee69c2b19a1",
            "8dc00f0de1346f4bef5ef08a5b15627c0325506c7ddfb223ac4d37713b131491",
            (92, 55, 46, 71),
            6,
        ),
        (
            ClassicProjectileProfile::ChargedBolt,
            850,
            1248,
            "e3d33cb3c847a2f7a556d8c14b38fbc0dd2002e80394b26dfb8f5c49a3401eab",
            "93ec4738f0c14728ae47dfc2052d2aa019b67a3f669225186e3fb5d2a7667ea5",
            (85, 78, 41, 42),
            10,
        ),
    ];
    for (profile, width, height, png_sha, rgba_sha, (fw, fh, ox, oy), fpd) in expected {
        let prepared = prepared_profiles
            .get(&profile)
            .expect("prepared real profile");
        assert_eq!(
            (prepared.page_key.width, prepared.page_key.height),
            (width, height)
        );
        assert_eq!(to_hex(&prepared.page_key.png_sha256), png_sha);
        assert_eq!(to_hex(&prepared.page_key.rgba8_sha256), rgba_sha);
        assert_eq!(prepared.timing.fps.numerator(), 25);
        assert_eq!(prepared.timing.fps.denominator(), 1);
        assert_eq!(
            prepared.timing.frame_box,
            FrameBox {
                width: fw,
                height: fh,
                origin_x: ox,
                origin_y: oy
            }
        );
        assert_eq!(prepared.timing.frames_per_direction, fpd);
        // All real primary pages have binary alpha {0,255} and alpha-0 RGB 0.
        let page = stub_like_real_page(&mut resolver, profile);
        for chunk in page.rgba8.as_chunks::<4>().0 {
            assert!(chunk[3] == 0 || chunk[3] == 255, "binary alpha");
            if chunk[3] == 0 {
                assert_eq!(&chunk[..3], &[0, 0, 0]);
            }
        }
    }

    // Repeated frame lookups never re-read or re-decode the full page.
    let mut resolved_counts = Vec::new();
    for profile in ClassicProjectileProfile::ALL {
        for direction in [0u8, 4, 15] {
            for frame in 0..primary_layout_frames(profile).min(3) {
                let resolved = resolver
                    .resolve_projectile_frame(profile, direction, frame)
                    .expect("real resolved frame");
                assert_eq!(resolved.profile, profile);
                assert_eq!(resolved.direction, direction);
                assert_eq!(resolved.frame, frame);
                assert!(verify_page_rgba_digest(&resolved).unwrap());
                let prepared = prepared_profiles.get(&profile).unwrap();
                let geometry =
                    validate_resolved_projectile_frame(prepared, direction, frame, &resolved)
                        .expect("real geometry validates");
                assert_eq!(geometry.center_offset, resolved.center_offset);
                resolved_counts.push((profile, direction, frame));
            }
        }
    }
    assert!(!resolved_counts.is_empty());
    {
        let reads = reads.lock().unwrap();
        for profile in ClassicProjectileProfile::ALL {
            assert_eq!(
                reads.get(profile.asset_path()).copied(),
                Some(1),
                "no per-frame PNG re-read for {}",
                profile.asset_path()
            );
        }
    }

    // Exact all-frame crop digests from the pinned source study.
    let frame_crop_shas = [
        (
            ClassicProjectileProfile::FireBolt,
            "9e650171bdcc12ca976c1cb134a7b2449bfcbc5e4105b7fa60555e4a2e3666d8",
        ),
        (
            ClassicProjectileProfile::IceBolt,
            "843a42a1a0eeeac7e2fac836bebe06abdc263ffd601936b92ce2504788950dc9",
        ),
        (
            ClassicProjectileProfile::ChargedBolt,
            "57362646063a5607c6e136b7c61302577283d5d97c495527698069fb0dda4216",
        ),
    ];
    for (profile, expected_frames_sha) in frame_crop_shas {
        let prepared = prepared_profiles.get(&profile).unwrap();
        let page = resolver_page(&mut resolver, profile);
        let mut concatenated = Vec::new();
        let mut unique_frames = std::collections::BTreeSet::new();
        for direction in 0..prepared.timing.directions {
            for frame in 0..prepared.timing.frames_per_direction {
                let resolved = resolver
                    .resolve_projectile_frame(profile, direction as u8, frame)
                    .expect("frame");
                let rect = resolved.source.source;
                let crop = crop_page_rect(&page, rect);
                assert_eq!(crop.len(), (rect.width * rect.height * 4) as usize);
                assert_eq!(
                    crop_page_rect(&page, rect),
                    crop_manual_from_source(&page.rgba8, page.width, rect)
                );
                unique_frames.insert(sha256_bytes(&crop));
                concatenated.extend_from_slice(&crop);
            }
        }
        assert_eq!(
            unique_frames.len(),
            (prepared.timing.directions * prepared.timing.frames_per_direction) as usize
        );
        assert_eq!(
            to_hex(&sha256_bytes(&concatenated)),
            expected_frames_sha,
            "all-frame crop digest for {profile:?}"
        );
    }

    // Real prepared scene renders real source pixels through the headless app.
    let prepared_scene = prepare_classic_live_scene(&root, &provenance_path)
        .expect("prepare real projectile-capable live scene");
    assert!(prepared_scene.has_projectile_capability());
    let mut h = ProjectileHarness::new(prepared_scene);
    let generation = GenerationId(0);
    let snap1 = snapshot(1, 0, 1);
    let fire = stub_timed_view(ProjectileSkillView::FireBolt, 3_007, 2_000, 42_000, 1_000);
    let charged = stub_timed_view(
        ProjectileSkillView::ChargedBolt,
        63_156,
        10_800,
        82_320,
        10_800,
    );
    let ice = stub_timed_view(ProjectileSkillView::IceBolt, 48_000, 2_000, 42_000, 1_200);
    h.push_pair(
        active_three_entity_keyframe(
            snap1,
            generation,
            vec![
                projectile_entity(
                    3,
                    generation,
                    195.0,
                    0.0,
                    ClassicProjectileProfile::FireBolt,
                    fire,
                ),
                projectile_entity(
                    4,
                    generation,
                    -40.0,
                    12.0,
                    ClassicProjectileProfile::ChargedBolt,
                    charged,
                ),
                projectile_entity(
                    5,
                    generation,
                    30.0,
                    30.0,
                    ClassicProjectileProfile::IceBolt,
                    ice,
                ),
            ],
        ),
        staged_sidecar(snap1),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    assert_eq!(h.status().active().unwrap().projectile_count, 3);
    assert_eq!(h.projectile_snaps().len(), 3);
    assert_eq!(h.material_count(), 3);
    assert_eq!(h.mesh_count(), 3);
    // Floor + hero tight + fallen page + 3 projectile pages = 6 images.
    assert_eq!(h.image_count(), 6);
    // Check each rendered page image matches the native resolver page bytes.
    for (slot, profile, expected_frame, expected_size) in [
        (
            3u32,
            ClassicProjectileProfile::FireBolt,
            0u32,
            (580u32, 1056u32),
        ),
        (4, ClassicProjectileProfile::ChargedBolt, 9u32, (850, 1248)),
        (5, ClassicProjectileProfile::IceBolt, 1, (552, 880)),
    ] {
        let snap_info = h.projectile(slot).expect("real projectile");
        assert_eq!(snap_info.info.profile, profile);
        let expected_frame = if profile == ClassicProjectileProfile::ChargedBolt {
            // elapsed 10800 -> raw index 9 -> loop 2..=8 wraps to frame 2
            2
        } else {
            expected_frame
        };
        assert_eq!(snap_info.info.frame, expected_frame);
        assert_ne!(snap_info.info.frame, 9);
        assert_eq!(
            snap_info.info.frame_size,
            [
                profile.primary_source_layout().frame_box.width,
                profile.primary_source_layout().frame_box.height
            ]
        );
        let material = h.material(&snap_info.material).expect("real material");
        let image = h.image(&material.texture).expect("real page image");
        assert_eq!(
            image.texture_descriptor.format,
            CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT
        );
        assert_eq!(
            (
                image.texture_descriptor.size.width,
                image.texture_descriptor.size.height
            ),
            expected_size
        );
        validate_classic_projectile_source_image(image).expect("real source image contract");
        let native = resolver
            .resolve_projectile_frame(profile, snap_info.info.direction, snap_info.info.frame)
            .expect("native resolved");
        assert_eq!(
            image.data.as_deref(),
            Some(native.page.rgba8.as_slice()),
            "rendered real page bytes match decoded source for {profile:?}"
        );
        // Mesh geometry matches the real source frame geometry.
        let geometry = validate_resolved_projectile_frame(
            prepared_profiles.get(&profile).unwrap(),
            snap_info.info.direction,
            snap_info.info.frame,
            &native,
        )
        .expect("real geometry");
        let mesh = h.mesh(&snap_info.mesh).expect("real mesh");
        let bevy::mesh::VertexAttributeValues::Float32x3(positions) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap()
        else {
            panic!("positions");
        };
        assert_eq!(positions, &geometry.quad.positions.to_vec());
    }
    // No real page image is a colored rectangle placeholder: check a non-zero
    // alpha pixel exists in the Fire page.
    let fire_material = h.projectile(3).unwrap().material;
    let fire_image = h
        .image(&h.material(&fire_material).unwrap().texture)
        .expect("fire page");
    let data = fire_image.data.as_ref().unwrap();
    assert!(
        data.as_chunks::<4>()
            .0
            .iter()
            .any(|chunk| chunk[3] == 255 && (chunk[0] | chunk[1] | chunk[2]) != 0)
    );

    // Update elapsed on the real Fire projectile to 5000 -> frame 4; same page
    // image/material handles reused, no duplicate page bytes.
    let old_material_id = h.projectile(3).unwrap().material.id();
    let old_image_id = h.material(&fire_material).unwrap().texture.id();
    let snap2 = snapshot(1, 0, 2);
    let fire5 = stub_timed_view(ProjectileSkillView::FireBolt, 3_007, 7_000, 42_000, 5_000);
    h.push_pair(
        delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 3,
                        generation,
                    })
                    .with_position(PositionView::new(197.0, 1.0))
                    .with_animation(ClientAnimationView::timed_projectile(fire5)),
                ],
                ..DeltaView::empty()
            },
        ),
        staged_sidecar(snap2),
    );
    h.update(ZERO);
    assert!(h.status().is_active(), "error: {:?}", h.status().error());
    let updated = h.projectile(3).unwrap();
    assert_eq!(updated.info.frame, 4);
    assert_eq!(updated.info.anchor_logical, LogicalPoint::new(197.0, 1.0));
    assert_eq!(updated.material.id(), old_material_id);
    assert_eq!(
        h.material(&updated.material).unwrap().texture.id(),
        old_image_id
    );
    assert_eq!(h.image_count(), 6);
    assert_eq!(h.material_count(), 3);
}

fn resolver_page<P: ClassicPackReader>(
    resolver: &mut ClassicFrameResolver<P>,
    profile: ClassicProjectileProfile,
) -> Arc<ClassicPageImage> {
    resolver
        .resolve_projectile_frame(profile, 0, 0)
        .expect("resolver page")
        .page
        .clone()
}

fn stub_like_real_page<P: ClassicPackReader>(
    resolver: &mut ClassicFrameResolver<P>,
    profile: ClassicProjectileProfile,
) -> Arc<ClassicPageImage> {
    resolver_page(resolver, profile)
}

fn crop_manual_from_source(page: &[u8], page_width: u32, rect: URect) -> Vec<u8> {
    let mut out = Vec::with_capacity((rect.width * rect.height * 4) as usize);
    let row_bytes = (rect.width * 4) as usize;
    let stride_bytes = (page_width * 4) as usize;
    for row in 0..rect.height {
        let row_start = (rect.y + row) as usize * stride_bytes + (rect.x * 4) as usize;
        out.extend_from_slice(&page[row_start..row_start + row_bytes]);
    }
    out
}

fn crop_page_rect(page: &ClassicPageImage, rect: URect) -> Vec<u8> {
    let mut out = Vec::with_capacity((rect.width * rect.height * 4) as usize);
    for row in 0..rect.height {
        let start = ((rect.y + row) as usize * page.width as usize + rect.x as usize) * 4;
        out.extend_from_slice(&page.rgba8[start..start + (rect.width * 4) as usize]);
    }
    out
}
