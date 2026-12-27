use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bevy::image::ImageSampler;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyCode, KeyboardInput, NativeKey};
use bevy::mesh::Mesh2d;
use bevy::render::render_resource::TextureFormat;
use bevy::sprite_render::MeshMaterial2d;
use bevy::time::TimeUpdateStrategy;
use bevy::window::{PrimaryWindow, Window};
use d2s_bevy::classic::live_scene::ClassicLiveProjectileInfo;
use d2s_bevy::classic::projectile_material::ClassicProjectileMaterial;
use d2s_bevy::classic::visual::{
    ClassicFallen1Mode, ClassicFrameDiagnostics, ClassicHeroMode, ClassicLiveAnimationMetadata,
    ClassicLiveFrameKey, ClassicLiveProfile, ClassicLiveResolvedFrame, ClassicPageImage,
    ClassicResolvedSurface,
};
use d2s_bevy::presentation::view::{AnimationUnavailableView, ClientAnimationView};
use d2s_bevy::{
    CLASSIC_LIVE_FLOOR_CELLS, ClassicDepthKey, ClassicFloorReport, ClassicFrameResolver,
    ClassicImageKey, ClassicLiveActorInfo, ClassicLiveActorRole, ClassicLiveFloor,
    ClassicLiveFrameProvider, ClassicLiveRuntimeStatus, ClassicLiveSceneProfile, ClassicSceneError,
    ClassicSpriteInfo, ClassicSpriteRole, FLOOR_Z, LogicalPoint, PreparedAtlas,
    PreparedClassicLiveScene, PreparedImage, PreparedSprite, PresentationBridge,
    PresentationEntityRef, PresentationFrameSource, SnapshotId as PresentSnapshotId, UiScreenClass,
    UiScreenSemanticView, actor_depth_z, classic_facing, gear_frame_center,
    logical_to_bevy_translation, packed_frame_center, sprite_bevy_translation, tile_center_logical,
};
use d2s_classic_assets::manifest::ExactSourceFps;
use d2s_classic_assets::{
    AssetRelPath, DirectionLut, FrameBox, FrameEvents, GearBounds, TILE_CELL_HEIGHT,
    TILE_CELL_WIDTH, URect,
};
use d2s_host::{
    FALLEN1_ACTOR_VISUAL_ID, HERO_VARIANT, HERO_VISUAL_ID, NORMAL_ACTOR_VARIANT,
    NormalCommandAction, NormalCommandInput, NormalInputError, NormalMoveInput, NormalSessionError,
    opening_skill_title_text_id,
};
use d2s_sim::game::{LevelUpOffer, NormalFixtureOpening, NormalStagedFixture, PlayState};
use d2s_sim::host::TICK_SECONDS;
use d2s_sim::monster::{MonsterId, MonsterKind};
use d2s_sim::movement::{HERO_SPEED_PER_TICK_RAW, MotionEligibility, MotionStage, MoveIntent};
use d2s_sim::normal_world::StagedSpawnRequest;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{UiRevision, WorldFacing, WorldPosition};
use d2s_sim::{ActionState, CommandId, CommandLedger, CommandRejectKind, StreamSnapshot};

use super::*;
use crate::normal_runtime::*;

fn tick_duration() -> Duration {
    // Bevy `Time` stores nanosecond-resolution `Duration`s. The shortest
    // duration at or above the exact 1/30 s rational is 33_333_334 ns; using
    // it exercises the real `Time<Virtual>` path with one canonical tick per
    // frame while sub-millisecond carry tests below pin exact fractions.
    Duration::from_nanos(33_333_334)
}

fn real_pack_paths() -> Option<(PathBuf, PathBuf)> {
    let root = std::env::var_os("D2S_CLASSIC_ASSETS_ROOT")?;
    let root = PathBuf::from(root);
    let provenance = match std::env::var_os("D2S_CLASSIC_ASSETS_PROVENANCE") {
        Some(path) => PathBuf::from(path),
        None => {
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
                ))
                .expect("stub page path");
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

    fn resolve_live_projectile_frame(
        &mut self,
        profile: d2s_classic_assets::missiles::ClassicProjectileProfile,
        direction: u8,
        frame: u32,
    ) -> Result<
        Arc<d2s_bevy::classic::live_scene::ClassicLiveProjectileResolvedFrame>,
        d2s_bevy::classic::live_scene::ClassicLiveProjectileError,
    > {
        crate::normal_runtime::stub_projectile_resolved_frame(profile, direction, frame)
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
    PreparedClassicLiveScene::new_with_projectiles(
        Box::new(provider),
        synthetic_floor(),
        metadata,
        crate::normal_runtime::stub_projectile_prepared_profiles(),
    )
    .expect("synthetic prepared live scene validates")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Fingerprint {
    tick: u64,
    ui_revision: UiRevision,
    rng: [StreamSnapshot; 3],
    draws: u64,
    position: (i32, i32),
    action: Option<ActionState>,
    stage: MotionStage,
    pending_commands: usize,
    ledger: CommandLedger,
}

fn fingerprint(runtime: &NormalRuntime) -> Fingerprint {
    let view = runtime.session_view();
    let normal = view.normal().expect("Normal state");
    let position = normal.movement.position();
    Fingerprint {
        tick: view.tick().get(),
        ui_revision: view.ui_revision(),
        rng: view.rng_snapshots(),
        draws: view.gameplay_draws(),
        position: (position.x.raw(), position.y.raw()),
        action: view.hero().action.clone(),
        stage: normal.movement.stage(),
        pending_commands: view.pending_command_count(),
        ledger: view.command_ledger().clone(),
    }
}

struct HeadlessHarness {
    app: App,
}

impl HeadlessHarness {
    fn new(seed: u32) -> Self {
        let runtime = NormalRuntime::new(seed).expect("fresh runtime");
        Self::with_runtime(runtime)
    }

    fn with_runtime(runtime: NormalRuntime) -> Self {
        let app = build_normal_headless_app(runtime, synthetic_prepared()).expect("headless app");
        Self { app }
    }

    fn with_profile(runtime: NormalRuntime, profile: ClassicLiveSceneProfile) -> Self {
        let app = build_normal_app_with_plugins(runtime, synthetic_prepared(), profile, true)
            .expect("headless app with profile");
        Self { app }
    }

    fn update(&mut self, duration: Duration) {
        self.app
            .insert_resource(TimeUpdateStrategy::ManualDuration(duration));
        self.app.update();
    }

    fn runtime(&self) -> &NormalRuntime {
        self.app.world().resource::<NormalRuntime>()
    }

    fn runtime_mut<R>(&mut self, f: impl FnOnce(&mut NormalRuntime) -> R) -> R {
        let mut runtime = self.app.world_mut().resource_mut::<NormalRuntime>();
        f(&mut runtime)
    }

    fn key(&mut self, key: PrototypeKey, pressed: bool) -> Result<(), NormalRuntimeError> {
        self.runtime_mut(|runtime| runtime.handle_key_event(key, pressed))
    }

    /// Spawn the native primary window entity used by focus-aware input tests.
    fn spawn_primary_window(&mut self, focused: bool) -> Entity {
        self.app
            .world_mut()
            .spawn((
                Window {
                    focused,
                    ..Window::default()
                },
                PrimaryWindow,
            ))
            .id()
    }

    fn set_window_focus(&mut self, window: Entity, focused: bool) {
        let mut entity = self.app.world_mut().entity_mut(window);
        let mut component = entity
            .get_mut::<Window>()
            .expect("test primary window exists");
        component.focused = focused;
    }

    /// Send one real Bevy `KeyboardInput` message; `InputPlugin` translates it
    /// into `ButtonInput<KeyCode>` edges in `PreUpdate` before the app systems.
    fn send_key_event(&mut self, window: Entity, code: KeyCode, state: ButtonState) {
        self.app.world_mut().write_message(KeyboardInput {
            key_code: code,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state,
            text: None,
            repeat: false,
            window,
        });
    }

    fn press(&mut self, window: Entity, code: KeyCode) {
        self.send_key_event(window, code, ButtonState::Pressed);
    }

    fn release(&mut self, window: Entity, code: KeyCode) {
        self.send_key_event(window, code, ButtonState::Released);
    }

    fn fingerprint(&self) -> Fingerprint {
        fingerprint(self.runtime())
    }

    fn ui_model(&self) -> Option<NormalUiModel> {
        self.runtime().last_ui_model().cloned()
    }

    fn live_active(&self) -> Option<d2s_bevy::ClassicLiveActiveInfo> {
        self.app
            .world()
            .resource::<ClassicLiveRuntimeStatus>()
            .active()
            .copied()
    }

    fn live_is_error(&self) -> bool {
        self.app
            .world()
            .resource::<ClassicLiveRuntimeStatus>()
            .is_error()
    }

    fn live_error_text(&self) -> Option<String> {
        self.app
            .world()
            .resource::<ClassicLiveRuntimeStatus>()
            .error()
            .map(ToString::to_string)
    }

    fn actor_snaps(&mut self) -> Vec<(ClassicLiveActorInfo, Sprite, Transform)> {
        let world = self.app.world_mut();
        let mut query = world.query::<(&ClassicLiveActorInfo, &Sprite, &Transform)>();
        let mut result: Vec<_> = query
            .iter(world)
            .map(|(info, sprite, transform)| (info.clone(), sprite.clone(), *transform))
            .collect();
        result.sort_by_key(|(info, _, _)| info.role);
        result
    }

    fn actor(
        &mut self,
        role: ClassicLiveActorRole,
    ) -> Option<(ClassicLiveActorInfo, Sprite, Transform)> {
        self.actor_snaps()
            .into_iter()
            .find(|(info, _, _)| info.role == role)
    }

    fn camera_translation(&mut self) -> Option<Vec3> {
        let world = self.app.world_mut();
        let mut query = world.query::<(&Transform, &Camera2d)>();
        let mut cameras = query.iter(world);
        let first = cameras.next().map(|(transform, _)| transform.translation);
        assert!(cameras.next().is_none(), "exactly one live camera");
        first
    }

    fn floor_sprite_count(&mut self) -> usize {
        let world = self.app.world_mut();
        let mut query = world.query::<(&Sprite, &ClassicSpriteInfo)>();
        query
            .iter(world)
            .filter(|(_, info)| matches!(info.role, ClassicSpriteRole::FloorTile { .. }))
            .count()
    }

    fn all_sprites_not_placeholders(&mut self) -> usize {
        let world = self.app.world_mut();
        let mut query = world.query::<(
            &Sprite,
            Option<&ClassicSpriteInfo>,
            Option<&ClassicLiveActorInfo>,
        )>();
        let rows: Vec<_> = query
            .iter(world)
            .map(|(sprite, floor, actor)| (sprite.clone(), floor.is_some(), actor.is_some()))
            .collect();
        for (sprite, floor, actor) in &rows {
            assert!(
                *floor || *actor,
                "every sprite is a real floor or actor sprite"
            );
            assert_ne!(sprite.image, Handle::<Image>::default());
            assert_eq!(sprite.color, Color::WHITE);
        }
        rows.len()
    }

    fn image_size(&self, handle: &Handle<Image>) -> Option<(u32, u32)> {
        let images = self.app.world().resource::<Assets<Image>>();
        let image = images.get(handle.id())?;
        Some((
            image.texture_descriptor.size.width,
            image.texture_descriptor.size.height,
        ))
    }

    fn image_count(&self) -> usize {
        self.app.world().resource::<Assets<Image>>().len()
    }

    fn projectile_snaps(
        &mut self,
    ) -> Vec<(
        ClassicLiveProjectileInfo,
        Handle<Mesh>,
        Handle<ClassicProjectileMaterial>,
        Transform,
    )> {
        let world = self.app.world_mut();
        let mut query = world.query::<(
            &ClassicLiveProjectileInfo,
            &Mesh2d,
            &MeshMaterial2d<ClassicProjectileMaterial>,
            &Transform,
        )>();
        query
            .iter(world)
            .map(|(info, mesh, material, transform)| {
                (info.clone(), mesh.0.clone(), material.0.clone(), *transform)
            })
            .collect()
    }

    fn projectile_image(&self, material: &Handle<ClassicProjectileMaterial>) -> Option<&Image> {
        let material_assets = self
            .app
            .world()
            .resource::<Assets<ClassicProjectileMaterial>>();
        let material = material_assets.get(material.id())?;
        let images = self.app.world().resource::<Assets<Image>>();
        images.get(material.texture.id())
    }

    fn bridge(&self) -> &PresentationBridge {
        self.app.world().resource::<PresentationBridge>()
    }

    fn accepted_snapshot(&self) -> Option<PresentSnapshotId> {
        self.runtime().adapter_status().accepted_snapshot
    }
}

fn card_skill_name(skill: OpeningSkill) -> &'static str {
    skill.name()
}

fn assert_approx(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (tol {tolerance})"
    );
}

fn assert_vec3_matches(actual: Vec3, expected: [f32; 3], tolerance: f32) {
    for (actual, expected) in actual.to_array().into_iter().zip(expected) {
        assert_approx(actual, expected, tolerance);
    }
}

fn actual_opening_cards(h: &HeadlessHarness) -> Vec<d2s_sim::opening::Card> {
    match h.runtime().session_view().state() {
        PlayState::LevelUp(level) => {
            assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
            level.cards.clone()
        }
        other => panic!("expected OpeningFirstPick LevelUp, got {other:?}"),
    }
}

fn reach_playing_hud(
    h: &mut HeadlessHarness,
    pick_key: PrototypeKey,
) -> Vec<d2s_sim::opening::Card> {
    // First native frame establishes Bevy's real-time baseline (zero delta)
    // and accepts the fresh tick-0 HUD keyframe; the next 1/30 s frame opens
    // the canonical first hand at tick 1.
    h.update(Duration::ZERO);
    h.update(tick_duration());
    let cards = actual_opening_cards(h);
    h.key(pick_key, true).expect("opening pick enqueues");
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().session_tick(), 1);
    cards
}

// ---------------------------------------------------------------------------
// 1. Real pack opt-in first keyframe + two real actors and renderer status.
// ---------------------------------------------------------------------------

#[test]
fn real_pack_opt_in_first_frame_is_validated_keyframe_with_two_real_actors() {
    let Some((root, provenance)) = real_pack_paths() else {
        eprintln!(
            "skipped real_pack_opt_in_first_frame_is_validated_keyframe_with_two_real_actors: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let prepared = prepare_classic_live_scene(&root, &provenance)
        .expect("prepare real bounded Classic live scene");
    let runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("fresh normal runtime");
    let app = build_normal_headless_app(runtime, prepared).expect("headless real app");
    let mut h = HeadlessHarness { app };
    // First native frame: Bevy real-time baseline at zero delta; the fresh
    // client cursor validates and accepts the first complete tick-0 keyframe.
    h.update(Duration::ZERO);
    {
        let runtime = h.runtime();
        let report = runtime.last_window_report().expect("first window report");
        assert_eq!(report.tick, 0);
        assert_eq!(report.planned_ticks, 0);
        assert_eq!(report.ticks_executed, 0);
        assert_eq!(
            report.published_snapshot.map(|snapshot| snapshot.seq),
            Some(1)
        );
        assert_eq!(runtime.session_tick(), 0);
        assert_eq!(runtime.gameplay_draws(), 0);
        assert!(runtime.selected_opening_skill().is_none());
        let adapter = runtime.adapter_status();
        assert_eq!(adapter.stats.frames_pulled, 1);
        assert_eq!(adapter.stats.keyframes_applied, 1);
        assert_eq!(adapter.stats.deltas_applied, 0);
        assert_eq!(adapter.stats.cursor_rejections, 0);
        assert_eq!(adapter.stats.mapping_errors, 0);
        assert!(adapter.latch_error.is_none());
        assert_eq!(
            adapter.accepted_snapshot.map(|snapshot| snapshot.seq),
            Some(1)
        );
        let model = runtime.last_ui_model().expect("ui model");
        assert!(
            model.ready,
            "ready only after accepted frame + active renderer"
        );
        assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
        assert!(model.title.contains("bounded staged Normal prototype"));
        assert!(model.title.contains("not full Act I"));
    }
    {
        let status = h.app.world().resource::<ClassicLiveRuntimeStatus>();
        let active = status.active().expect("real live scene active");
        assert_eq!(active.actor_count, 2);
        assert_eq!(active.snapshot.seq, 1);
        assert_eq!(
            active.hero_profile,
            ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
        );
        assert_eq!(
            active.fallen1_profile,
            Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu))
        );
        assert_eq!(
            active.hero_direction,
            classic_facing(16, 1.0, 0.0)
                .expect("east facing")
                .sprite_direction
        );
        assert_eq!(
            active.fallen1_direction,
            Some(
                classic_facing(8, -1.0, 0.0)
                    .expect("west facing")
                    .sprite_direction
            )
        );
    }
    {
        let world = h.app.world();
        let bridge = world.resource::<PresentationBridge>();
        let entities: Vec<_> = bridge.entities().collect();
        assert_eq!(entities.len(), 2);
        assert!(entities.iter().any(|entity| {
            entity.appearance().visual.0 == HERO_VISUAL_ID.get()
                && entity.appearance().variant == HERO_VARIANT
        }));
        assert!(entities.iter().any(|entity| {
            entity.appearance().visual.0 == FALLEN1_ACTOR_VISUAL_ID.get()
                && entity.appearance().variant == NORMAL_ACTOR_VARIANT
        }));
    }
    let mut reference_resolver =
        ClassicFrameResolver::open(&root, &provenance).expect("open real resolver reference");
    let snaps = h.actor_snaps();
    assert_eq!(snaps.len(), 2);
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    let hero_direction = classic_facing(16, 1.0, 0.0).expect("east").sprite_direction;
    let reference_hero = reference_resolver
        .resolve_live_hero_frame(ClassicHeroMode::Neutral, hero_direction, 0)
        .expect("real hero east frame");
    assert_eq!(hero.0.foot_logical, LogicalPoint::new(0.0, 0.0));
    assert_eq!(
        hero.0.animation,
        ClientAnimationView::Unavailable(AnimationUnavailableView::HeroAnimationNotModelled)
    );
    assert_eq!(
        hero.0.source_size,
        [reference_hero.width, reference_hero.height]
    );
    assert_eq!(hero.0.center_offset, reference_hero.center_offset);
    assert_eq!(hero.0.direction, hero_direction);
    assert_eq!(
        h.image_size(&hero.1.image),
        Some((reference_hero.width, reference_hero.height))
    );
    assert!(hero.1.texture_atlas.is_none());
    let expected_hero_transform = sprite_bevy_translation(
        LogicalPoint::new(0.0, 0.0),
        reference_hero.center_offset,
        actor_depth_z(0.0).expect("hero depth"),
    )
    .expect("hero translation");
    assert_vec3_matches(hero.2.translation, expected_hero_transform, 1e-4);
    let fallen = h
        .actor(ClassicLiveActorRole::Fallen1)
        .expect("fallen actor");
    let fallen_direction = classic_facing(8, -1.0, 0.0).expect("west").sprite_direction;
    let reference_fallen = reference_resolver
        .resolve_live_fallen1_frame(ClassicFallen1Mode::Nu, fallen_direction, 0)
        .expect("real fallen west frame");
    assert_eq!(fallen.0.foot_logical, LogicalPoint::new(140.0, 40.0));
    assert_eq!(
        fallen.0.animation,
        ClientAnimationView::Unavailable(
            AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
    assert_eq!(
        fallen.0.source_size,
        [reference_fallen.width, reference_fallen.height]
    );
    assert_eq!(fallen.0.center_offset, reference_fallen.center_offset);
    assert_eq!(fallen.0.direction, fallen_direction);
    let expected_page_size = match &reference_fallen.surface {
        ClassicResolvedSurface::PageRegion { page, .. } => (page.width, page.height),
        other => panic!("expected real fallen page region, got {other:?}"),
    };
    assert_eq!(h.image_size(&fallen.1.image), Some(expected_page_size));
    assert!(fallen.1.texture_atlas.is_some());
    let expected_fallen_transform = sprite_bevy_translation(
        LogicalPoint::new(140.0, 40.0),
        reference_fallen.center_offset,
        actor_depth_z(40.0).expect("fallen depth"),
    )
    .expect("fallen translation");
    assert_vec3_matches(fallen.2.translation, expected_fallen_transform, 1e-4);
    assert_eq!(h.floor_sprite_count(), 289);
    assert!(
        h.image_count() >= 3,
        "floor + hero tight image + fallen page image"
    );
    assert_eq!(h.all_sprites_not_placeholders(), 289 + 2);
    let refs_world = h.app.world_mut();
    let mut refs = refs_world.query::<&PresentationEntityRef>();
    assert_eq!(
        refs.iter(&*refs_world).count(),
        0,
        "no procedural placeholders"
    );
    let camera = h.camera_translation().expect("camera");
    let expected_camera =
        logical_to_bevy_translation(LogicalPoint::new(0.0, 0.0), 0.0).expect("camera translation");
    assert_vec3_matches(camera, expected_camera, 1e-4);

    // Second frame at exactly 1/30 s: one canonical tick opens the actual
    // canonical first hand; the real live scene renders the delta.
    h.update(tick_duration());
    {
        let runtime = h.runtime();
        let report = runtime.last_window_report().expect("opening window report");
        assert_eq!(report.tick, 1);
        assert_eq!(report.planned_ticks, 1);
        assert_eq!(report.ticks_executed, 1);
        assert_eq!(
            report.published_snapshot.map(|snapshot| snapshot.seq),
            Some(2)
        );
        assert_eq!(runtime.session_tick(), 1);
        assert_eq!(runtime.session_play_state_name(), "level_up_opening");
        assert_eq!(runtime.gameplay_draws(), 3);
        assert!(runtime.selected_opening_skill().is_none());
        assert_eq!(runtime.pending_input_count(), 0);
        let adapter = runtime.adapter_status();
        assert_eq!(adapter.stats.keyframes_applied, 1);
        assert_eq!(adapter.stats.deltas_applied, 1);
        assert_eq!(adapter.stats.cursor_rejections, 0);
        assert_eq!(adapter.stats.mapping_errors, 0);
        let model = runtime.last_ui_model().expect("ui model");
        assert!(model.ready);
        assert_eq!(model.screen_class, Some(UiScreenClass::LevelUp));
        assert!(model.title.contains("OPENING FIRST HAND"));
    }
    let active = h.live_active().expect("live active");
    assert_eq!(active.snapshot.seq, 2);
    assert_eq!(active.actor_count, 2);
}

#[test]
fn autocast_fire_bolt_renders_real_scene_meshes_and_pause_keeps_frame_without_authority_change() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    assert_eq!(
        h.runtime().selected_opening_skill(),
        Some(OpeningSkill::FireBolt)
    );
    let before_cast = h.fingerprint();

    // Next authoritative tick autocasts the selected opening skill; the host
    // publishes a v5 TimedProjectile that the live scene now presents.
    h.update(tick_duration());
    assert!(!h.live_is_error(), "{:?}", h.live_error_text());
    let active = h.live_active().expect("live active after autocast");
    assert!(active.projectile_count >= 1, "autocast projectile rendered");
    let snaps = h.projectile_snaps();
    assert_eq!(snaps.len(), active.projectile_count);
    let (fire_info, _mesh, material, _transform) = snaps
        .iter()
        .find(|(info, ..)| {
            info.profile == d2s_classic_assets::missiles::ClassicProjectileProfile::FireBolt
        })
        .cloned()
        .expect("real Fire Bolt projectile presentation");
    assert_eq!(fire_info.frame, 0, "elapsed 1000 selects Fire frame 0");
    assert_eq!(fire_info.elapsed_units, 1_000);
    assert_eq!(
        fire_info.direction,
        d2s_classic_assets::missiles::sprite_direction_for_turn(fire_info.direction_turn)
    );
    assert_eq!(fire_info.frame_size, [116, 66]);
    assert_eq!(fire_info.page_size, [580, 1056]);
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    // The accepted authoritative projectile position is the frame-origin
    // anchor (already integrated/jittered by authority, never re-derived from
    // the hero or a bbox center); the camera keeps following the hero.
    let authority_position = h
        .bridge()
        .entity(fire_info.presentation_id)
        .expect("bridge projectile entity")
        .position();
    assert_eq!(
        fire_info.anchor_logical,
        LogicalPoint::new(authority_position.x, authority_position.y)
    );
    assert_ne!(fire_info.anchor_logical, hero.0.foot_logical);
    assert_eq!(fire_info.center_offset, LogicalPoint::new(0.0, -43.0));
    assert_eq!(
        fire_info.logical_center,
        fire_info
            .anchor_logical
            .checked_add(LogicalPoint::new(0.0, -43.0))
            .unwrap()
    );
    assert_eq!(
        fire_info.depth_z,
        actor_depth_z(fire_info.anchor_logical.y).unwrap()
    );
    let camera = h.camera_translation().expect("camera");
    assert_vec3_matches(
        camera,
        logical_to_bevy_translation(hero.0.foot_logical, 0.0).expect("camera"),
        1e-4,
    );
    // Page image uploaded as raw Rgba8Unorm with explicit linear sampler.
    let image = h
        .projectile_image(&material)
        .expect("projectile page image");
    assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    assert!(matches!(image.sampler, ImageSampler::Descriptor(_)));
    // Authority: one tick advanced with no RNG or extra draw from rendering.
    let after_cast = h.fingerprint();
    assert_eq!(after_cast.tick, before_cast.tick + 1);
    assert_eq!(after_cast.rng, before_cast.rng);
    assert_eq!(after_cast.draws, before_cast.draws);

    // Re-rendering the same accepted snapshot (zero virtual time) changes no
    // authority state and keeps the identical projectile frame/handles.
    h.update(Duration::ZERO);
    assert_eq!(h.fingerprint(), after_cast);
    let snaps_again = h.projectile_snaps();
    let again = snaps_again
        .iter()
        .find(|(info, ..)| info.presentation_id == fire_info.presentation_id)
        .expect("same projectile");
    assert_eq!(again.0.frame, fire_info.frame);
    assert_eq!(again.1, _mesh);
    assert_eq!(again.2, material);

    // Pause UI freezes authority and presentation: repeated paused updates
    // keep the exact same accepted elapsed/frame and camera.
    h.key(PrototypeKey::Escape, true)
        .expect("escape enqueues pause");
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    let paused_tick = h.runtime().session_tick();
    let paused_fp = h.fingerprint();
    h.update(tick_duration());
    h.update(tick_duration());
    assert_eq!(h.runtime().session_tick(), paused_tick);
    assert_eq!(h.fingerprint(), paused_fp);
    assert!(!h.live_is_error(), "{:?}", h.live_error_text());
    let paused_snap = h
        .projectile_snaps()
        .into_iter()
        .find(|(info, ..)| info.presentation_id == fire_info.presentation_id)
        .expect("paused projectile");
    assert_eq!(paused_snap.0.elapsed_units, fire_info.elapsed_units);
    assert_eq!(paused_snap.0.frame, fire_info.frame);
    assert_eq!(paused_snap.0.direction, fire_info.direction);
    let hero_now = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_vec3_matches(
        h.camera_translation().unwrap(),
        logical_to_bevy_translation(hero_now.0.foot_logical, 0.0).unwrap(),
        1e-4,
    );

    // Resume: first accepted window keeps same elapsed/frame; next
    // authoritative tick advances elapsed to 2000 -> Fire frame 1.
    h.key(PrototypeKey::Escape, true)
        .expect("escape enqueues resume");
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    let resumed = h
        .projectile_snaps()
        .into_iter()
        .find(|(info, ..)| info.presentation_id == fire_info.presentation_id)
        .expect("resumed projectile");
    assert_eq!(resumed.0.frame, fire_info.frame);
    h.update(tick_duration());
    assert!(!h.live_is_error(), "{:?}", h.live_error_text());
    let advanced = h
        .projectile_snaps()
        .into_iter()
        .find(|(info, ..)| info.presentation_id == fire_info.presentation_id)
        .expect("advanced projectile");
    assert_eq!(advanced.0.elapsed_units, 2_000);
    assert_eq!(advanced.0.frame, 1);
}

#[test]
fn real_pack_opt_in_autocast_fire_bolt_renders_real_source_page_pixels() {
    let Some((root, provenance)) = real_pack_paths() else {
        eprintln!(
            "skipped real_pack_opt_in_autocast_fire_bolt_renders_real_source_page_pixels: D2S_CLASSIC_ASSETS_ROOT is not set"
        );
        return;
    };
    let prepared = prepare_classic_live_scene(&root, &provenance)
        .expect("prepare real bounded Classic live scene");
    assert!(prepared.has_projectile_capability());
    let runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("fresh normal runtime");
    let app = build_normal_headless_app(runtime, prepared).expect("headless real app");
    let mut h = HeadlessHarness { app };
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    assert_eq!(
        h.runtime().selected_opening_skill(),
        Some(OpeningSkill::FireBolt)
    );
    let before_cast = h.fingerprint();
    h.update(tick_duration());
    assert!(!h.live_is_error(), "{:?}", h.live_error_text());
    let active = h.live_active().expect("live active");
    assert_eq!(active.projectile_count, 1);
    let snaps = h.projectile_snaps();
    assert_eq!(snaps.len(), 1);
    let (info, _mesh, material, transform) = &snaps[0];
    assert_eq!(
        info.profile,
        d2s_classic_assets::missiles::ClassicProjectileProfile::FireBolt
    );
    assert_eq!(info.frame, 0);
    assert_eq!(info.elapsed_units, 1_000);
    assert_eq!(info.frame_size, [116, 66]);
    assert_eq!(info.page_size, [580, 1056]);
    let authority_position = h
        .bridge()
        .entity(info.presentation_id)
        .expect("bridge projectile entity")
        .position();
    assert_eq!(
        info.anchor_logical,
        LogicalPoint::new(authority_position.x, authority_position.y)
    );
    assert_vec3_matches(
        transform.translation,
        logical_to_bevy_translation(
            info.anchor_logical,
            actor_depth_z(info.anchor_logical.y).expect("depth"),
        )
        .expect("translation"),
        1e-4,
    );
    let image = h
        .projectile_image(material)
        .expect("real projectile page image");
    assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    assert_eq!(
        (
            image.texture_descriptor.size.width,
            image.texture_descriptor.size.height
        ),
        (580, 1056)
    );
    let mut resolver =
        ClassicFrameResolver::open(&root, &provenance).expect("open native resolver");
    let native = resolver
        .resolve_projectile_frame(
            d2s_classic_assets::missiles::ClassicProjectileProfile::FireBolt,
            info.direction,
            info.frame,
        )
        .expect("native resolved frame");
    assert_eq!(image.data.as_deref(), Some(native.page.rgba8.as_slice()));
    // Rendered source page is real art, not a blank/placeholder rectangle.
    let data = image.data.as_ref().unwrap();
    assert!(
        data.as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] == 255 && (pixel[0] | pixel[1] | pixel[2]) != 0)
    );
    let after_cast = h.fingerprint();
    assert_eq!(after_cast.tick, before_cast.tick + 1);
    assert_eq!(after_cast.rng, before_cast.rng);
    assert_eq!(after_cast.draws, before_cast.draws);
}

// ---------------------------------------------------------------------------
// 2. Canonical opening display, between-tick pick, no time/RNG, stale guards.
// ---------------------------------------------------------------------------

#[test]
fn canonical_opening_displays_actual_cards_and_picks_between_ticks_without_time_or_rng() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_tick(), 0);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    h.update(tick_duration());
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
    assert_eq!(h.runtime().gameplay_draws(), 3);
    assert!(h.runtime().selected_opening_skill().is_none());
    let actual_cards = actual_opening_cards(&h);
    assert_eq!(actual_cards.len(), 3);
    let opening_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("accepted opening UI");
    let Some(UiScreenSemanticView::LevelUp { offers }) = &opening_ui.semantic else {
        panic!("accepted opening UI must be LevelUp");
    };
    assert_eq!(offers.len(), actual_cards.len());
    for (offer, card) in offers.iter().zip(actual_cards.iter()) {
        assert_eq!(
            offer.title,
            d2s_bevy::canonical_ui_text_id(opening_skill_title_text_id(card.skill))
        );
    }
    let opening_revision = opening_ui.revision;

    let model = h.ui_model().expect("opening ui model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::LevelUp));
    assert!(model.title.contains("OPENING FIRST HAND"));
    for (index, card) in actual_cards.iter().enumerate() {
        let card_text = format!(
            "[{}] {} (index {index}, lv {})",
            index + 1,
            card_skill_name(card.skill),
            card.level
        );
        assert!(
            model.title.contains(&card_text),
            "title {:?} missing actual displayed card {:?}",
            model.title,
            card_text
        );
    }

    let before_press = h.fingerprint();
    let chosen = actual_cards[1];
    assert_eq!(
        chosen.skill,
        d2s_sim::opening::SORCERESS_OPENING_HAND[1].skill,
        "actual displayed middle card is derived, not a hardcoded FireBolt default"
    );
    h.key(PrototypeKey::Digit2, true)
        .expect("digit 2 enqueues pick");
    h.key(PrototypeKey::Digit2, false)
        .expect("digit release ignored");
    assert_eq!(
        h.fingerprint(),
        before_press,
        "enqueue alone never mutates authority"
    );
    let pending = h.runtime().pending_inputs_for_test();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].command_id.get(), 1);
    assert_eq!(
        pending[0].expected_ui_revision,
        Some(UiRevision::new(opening_revision).expect("opening revision"))
    );
    assert_eq!(
        pending[0].action,
        NormalCommandAction::PickOpeningCard {
            skill: chosen.skill
        }
    );
    assert_eq!(
        h.runtime().next_command_id_raw(),
        2,
        "deterministic input id counter"
    );

    // The canonical zero-second window resolves the admitted pick between
    // ticks: same tick, Playing/HUD, no clock or RNG draw beyond the opening's
    // three source draws.
    h.update(Duration::ZERO);
    let between = h
        .runtime()
        .last_window_report()
        .cloned()
        .expect("window report");
    assert_eq!(between.tick, 1);
    assert!(between.had_between_tick);
    assert_eq!(between.planned_ticks, 0);
    assert_eq!(between.ticks_executed, 0);
    let after_pick = h.fingerprint();
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(after_pick.tick, before_press.tick);
    assert_eq!(after_pick.rng, before_press.rng);
    assert_eq!(after_pick.draws, before_press.draws);
    assert_eq!(after_pick.draws, 3);
    assert_eq!(after_pick.position, before_press.position);
    assert_eq!(h.runtime().selected_opening_skill(), Some(chosen.skill));
    assert_eq!(
        after_pick.action.as_ref().map(|action| action.skill),
        Some(chosen.skill)
    );
    assert!(after_pick.ui_revision.get() > opening_revision);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().world_projectile_count(), 0);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    let hud_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("accepted HUD UI");
    assert!(matches!(
        hud_ui.semantic,
        Some(UiScreenSemanticView::Hud(_))
    ));
    let model = h.ui_model().expect("HUD ui model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(model.title.contains("HUD"));

    // Repeating the pick key on the accepted HUD surfaces a typed visible
    // message and enqueues nothing; no repeat grant or authority change.
    let before_repeat = h.fingerprint();
    let err = h
        .key(PrototypeKey::Digit1, true)
        .expect_err("repeat card key on HUD is visibly rejected");
    assert_eq!(
        err,
        NormalRuntimeError::CurrentScreenUnavailable {
            action: NormalUiAction::PickOpeningCard,
            screen: UiScreenClass::Hud,
        }
    );
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert!(matches!(
        h.runtime().visible_error(),
        Some(NormalRuntimeError::CurrentScreenUnavailable {
            action: NormalUiAction::PickOpeningCard,
            screen: UiScreenClass::Hud,
        })
    ));
    h.update(Duration::ZERO);
    assert_eq!(h.fingerprint(), before_repeat);
    assert_eq!(h.runtime().selected_opening_skill(), Some(chosen.skill));
    let model = h.ui_model().expect("ui model with note");
    assert!(model.title.contains("NOTE NORMAL_SCREEN_UNAVAILABLE"));

    // Stale UI revision / dedup guard: enqueue one movement command guarded by
    // the stale opening revision. Admission rejects the whole cohort typed and
    // leaves authority, clock, copy and the pending queue untouched.
    let stale = NormalCommandInput::new(
        CommandId::new(77).expect("command id"),
        Some(UiRevision::new(opening_revision).expect("stale revision")),
        NormalCommandAction::Move(
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, 0).expect("direction"),
        ),
    );
    h.runtime_mut(|runtime| {
        runtime
            .enqueue_input_for_test(stale)
            .expect("bounded receiver queue accepts stale event for canonical rejection")
    });
    let before_stale = h.fingerprint();
    let carry_before_stale = h.runtime().clock_carry_seconds();
    let accepted_before_stale = h.accepted_snapshot();
    h.update(Duration::ZERO);
    let fatal = h
        .runtime()
        .fatal_error()
        .cloned()
        .expect("stale rejection halts typed");
    match &fatal {
        NormalRuntimeError::Session(NormalSessionError::Input(
            NormalInputError::AdmissionRejected(rejection),
        )) => {
            assert_eq!(rejection.command_ids, vec![CommandId::new(77).unwrap()]);
            assert!(matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StaleUiRevision { .. }
            ));
        }
        other => panic!("expected stale UI admission rejection, got {other:?}"),
    }
    let after_stale = h.fingerprint();
    assert_eq!(after_stale.tick, before_stale.tick);
    assert_eq!(after_stale.ui_revision, before_stale.ui_revision);
    assert_eq!(after_stale.rng, before_stale.rng);
    assert_eq!(after_stale.draws, before_stale.draws);
    assert_eq!(after_stale.position, before_stale.position);
    assert_eq!(after_stale.action, before_stale.action);
    assert_eq!(after_stale.ledger, before_stale.ledger);
    assert_eq!(h.runtime().clock_carry_seconds(), carry_before_stale);
    assert_eq!(h.accepted_snapshot(), accepted_before_stale);
    assert_eq!(
        h.runtime().pending_input_count(),
        1,
        "rejected cohort keeps pending input; no stale automatic drop"
    );
    assert_eq!(h.runtime().selected_opening_skill(), Some(chosen.skill));
    let model = h.ui_model().expect("error ui model");
    assert!(
        !model.ready,
        "halted runtime never claims readiness from stale active"
    );
    assert!(model.title.contains("ERROR"));
    assert!(model.title.contains("NORMAL_SESSION_ERROR"));
    assert!(model.title.contains("stale ui revision"));
}

// ---------------------------------------------------------------------------
// 3. Keyboard movement edges, exact tick, normalized diagonal, stop, camera.
// ---------------------------------------------------------------------------

#[test]
fn movement_edges_emit_one_canonical_command_and_exact_ticks_without_reenqueue() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit3);
    let hud_ui = h.runtime().adapter_status().last_ui.clone().expect("HUD");
    let hud_revision = hud_ui.revision;
    assert_eq!(
        h.runtime().selected_opening_skill(),
        Some(OpeningSkill::IceBolt)
    );
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);

    let before_edge = h.fingerprint();
    let cmd_id_before = h.runtime().next_command_id_raw();
    assert_eq!(
        cmd_id_before, 2,
        "one pick command id was already allocated"
    );
    h.key(PrototypeKey::ArrowRight, true)
        .expect("right edge enqueues");
    h.key(PrototypeKey::ArrowRight, true)
        .expect("duplicate press is a no-op");
    assert_eq!(
        h.fingerprint(),
        before_edge,
        "input dispatch never reads RNG or advances"
    );
    let pending = h.runtime().pending_inputs_for_test();
    assert_eq!(
        pending.len(),
        1,
        "only the edge change enqueues one command"
    );
    assert_eq!(pending[0].command_id.get(), cmd_id_before);
    assert_eq!(
        pending[0].expected_ui_revision,
        Some(UiRevision::new(hud_revision).unwrap())
    );
    assert_eq!(
        pending[0].action,
        NormalCommandAction::Move(
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, 0).expect("east")
        )
    );
    assert_eq!(h.runtime().next_command_id_raw(), cmd_id_before + 1);

    // Zero-second window admits the movement cohort without executing a tick.
    h.update(Duration::ZERO);
    let admit = h
        .runtime()
        .last_window_report()
        .cloned()
        .expect("admit report");
    assert_eq!(admit.planned_ticks, 0);
    assert_eq!(admit.ticks_executed, 0);
    assert_eq!(admit.published_snapshot, None);
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    assert_eq!(h.runtime().pending_input_count(), 0);

    // Exactly one 1/30 s window executes exactly one canonical tick: 5 world
    // units east at the verified 150 units/s base speed.
    h.update(tick_duration());
    assert_eq!(h.runtime().session_tick(), 2);
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    let stage_after_tick = h.runtime().hero_motion_stage();
    assert!(matches!(stage_after_tick, MotionStage::Direction(_)));
    if let MotionStage::Direction(direction) = stage_after_tick {
        assert_eq!(
            (direction.raw_x(), direction.raw_y()),
            (FULL_DEFLECTION_RAW, 0)
        );
    }
    let ledger_before_hold = h.fingerprint().ledger;
    let cmd_id_before_hold = h.runtime().next_command_id_raw();
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(
        hero.0.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    assert_eq!(
        hero.0.animation,
        ClientAnimationView::Unavailable(AnimationUnavailableView::HeroAnimationNotModelled)
    );
    assert_eq!(hero.0.foot_logical, LogicalPoint::new(5.0, 0.0));
    assert_eq!(
        hero.0.direction,
        classic_facing(16, 1.0, 0.0).unwrap().sprite_direction
    );
    let expected_camera =
        logical_to_bevy_translation(LogicalPoint::new(5.0, 0.0), 0.0).expect("camera");
    let camera = h.camera_translation().expect("camera");
    assert_vec3_matches(camera, expected_camera, 1e-4);

    // Held key across further render frames never re-enqueues a command.
    h.update(Duration::ZERO);
    h.update(Duration::from_millis(10));
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_id_before_hold);
    assert_eq!(h.fingerprint().ledger, ledger_before_hold);
    assert_eq!(h.fingerprint().position, (HERO_SPEED_PER_TICK_RAW, 0));
    assert_eq!(h.runtime().hero_motion_stage(), stage_after_tick);

    // Releasing the held direction emits exactly one canonical Stop; the stop
    // tick preserves position and facing and returns to Neutral/NU.
    h.key(PrototypeKey::ArrowRight, false)
        .expect("release emits stop");
    let pending = h.runtime().pending_inputs_for_test();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].action,
        NormalCommandAction::Move(NormalMoveInput::stop())
    );
    assert_eq!(pending[0].command_id.get(), cmd_id_before_hold);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(h.runtime().session_tick(), 3);
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(
        hero.0.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
    );
    assert_eq!(
        hero.0.direction,
        classic_facing(16, 1.0, 0.0).unwrap().sprite_direction,
        "stop retains facing east"
    );

    // Diagonal Up+Right is normalized through canonical geometry, never
    // rounded to east. Two edge presses produce two distinct commands; the
    // later intent wins on the target tick.
    h.key(PrototypeKey::ArrowUp, true).expect("up enqueues");
    h.key(PrototypeKey::ArrowRight, true)
        .expect("right extends to diagonal");
    let pending = h.runtime().pending_inputs_for_test();
    assert_eq!(pending.len(), 2);
    assert_eq!(
        pending[0].action,
        NormalCommandAction::Move(NormalMoveInput::direction(0, -FULL_DEFLECTION_RAW).expect("up"))
    );
    assert_eq!(
        pending[1].action,
        NormalCommandAction::Move(
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, -FULL_DEFLECTION_RAW)
                .expect("normalized diagonal")
        )
    );
    let reverse_diagonal =
        MoveIntent::direction_from_raw_vector(FULL_DEFLECTION_RAW, -FULL_DEFLECTION_RAW)
            .expect("canonical diagonal intent");
    let movement_before = h
        .runtime()
        .session_view()
        .normal()
        .expect("normal")
        .movement;
    let expected_step = movement_before
        .advance_tick(reverse_diagonal, MotionEligibility::Allowed)
        .expect("canonical diagonal step");
    h.update(Duration::ZERO);
    h.update(tick_duration());
    let expected_position = (
        expected_step.state.position().x.raw(),
        expected_step.state.position().y.raw(),
    );
    assert_eq!(h.runtime().hero_position_raw(), expected_position);
    let stage = h.runtime().hero_motion_stage();
    assert!(matches!(stage, MotionStage::Direction(_)));
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(
        hero.0.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
    );
    assert_eq!(
        hero.0.foot_logical,
        LogicalPoint::new(
            expected_position.0 as f32 / FULL_DEFLECTION_RAW as f32,
            expected_position.1 as f32 / FULL_DEFLECTION_RAW as f32
        )
    );
    let expected_camera = logical_to_bevy_translation(
        LogicalPoint::new(
            expected_position.0 as f32 / FULL_DEFLECTION_RAW as f32,
            expected_position.1 as f32 / FULL_DEFLECTION_RAW as f32,
        ),
        0.0,
    )
    .expect("diagonal camera");
    let camera = h.camera_translation().expect("camera");
    assert_vec3_matches(camera, expected_camera, 1e-4);
    // Facing comes from the accepted bridge entity, not a guessed cardinal.
    let accepted_direction = {
        let bridge = h.bridge();
        let hero = bridge
            .entities()
            .find(|entity| {
                entity.appearance().visual.0 == HERO_VISUAL_ID.get()
                    && entity.appearance().variant == HERO_VARIANT
            })
            .expect("hero entity in bridge");
        let facing = hero.facing();
        classic_facing(16, f64::from(facing.x), f64::from(facing.y))
            .expect("classic facing")
            .sprite_direction
    };
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(hero.0.direction, accepted_direction);

    // Opposing axes cancel to the zero vector -> canonical Stop (not east).
    h.key(PrototypeKey::ArrowDown, true).expect("right axis");
    h.key(PrototypeKey::ArrowLeft, true)
        .expect("all four axes cancel");
    let pending = h.runtime().pending_inputs_for_test();
    assert_eq!(
        pending.last().unwrap().action,
        NormalCommandAction::Move(NormalMoveInput::stop())
    );
    let diag_position = h.runtime().hero_position_raw();
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        diag_position,
        "zero vector stops movement"
    );
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    assert_eq!(
        h.runtime()
            .session_view()
            .normal()
            .unwrap()
            .movement
            .stage(),
        MotionStage::Idle,
        "previous facing retained by Stop; stage is Idle"
    );
    let hero = h.actor(ClassicLiveActorRole::Hero).expect("hero actor");
    assert_eq!(
        hero.0.profile,
        ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Neutral)
    );
}

// ---------------------------------------------------------------------------
// 4. Pause/resume ordering, zero flush, clock/carry/revision and no shooting.
// ---------------------------------------------------------------------------

#[test]
fn pause_resume_preserves_event_order_zero_flush_clock_carry_and_no_automatic_resume() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    let hud_revision = h.runtime().session_ui_revision();
    let before_moving = h.fingerprint();
    // Press and hold right (pending direction), then Escape pause in the same
    // input frame before any app window has run.
    h.key(PrototypeKey::ArrowRight, true)
        .expect("right enqueues");
    assert_eq!(h.runtime().pending_input_count(), 1);
    h.key(PrototypeKey::Escape, true)
        .expect("escape pause with pending input");
    // Stop was queued then the pending cohort was admitted by the single
    // canonical zero-second flush before the transition: no tick, no RNG, no
    // time advance, pending queue empty, state Paused.
    let after_pause = h.fingerprint();
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(after_pause.tick, before_moving.tick);
    assert_eq!(after_pause.rng, before_moving.rng);
    assert_eq!(after_pause.draws, before_moving.draws);
    assert_eq!(after_pause.position, before_moving.position);
    assert_eq!(after_pause.ui_revision.get(), hud_revision + 1);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));
    assert_eq!(
        h.runtime()
            .session_view()
            .normal()
            .unwrap()
            .movement
            .position()
            .x
            .raw(),
        0
    );
    let flush = h
        .runtime()
        .last_flush_report()
        .cloned()
        .expect("zero flush report");
    assert_eq!(flush.tick, 1);
    assert_eq!(flush.planned_ticks, 0);
    assert_eq!(flush.ticks_executed, 0);
    assert_eq!(flush.published_snapshot, None);
    assert_eq!(flush.ui_revision, hud_revision);
    let pending = h.runtime().pending_inputs_for_test();
    assert!(pending.is_empty());
    assert_eq!(
        h.runtime().session_view().pending_command_count(),
        2,
        "Stop + direction queued for next tick"
    );
    // The user released the movement key while pausing (renderer still shows
    // the last accepted HUD). Because Stop was already the last dispatched
    // vector at the canonical pause flush, the release emits no duplicate
    // command and leaves no held direction to restore on resume.
    h.key(PrototypeKey::ArrowRight, false)
        .expect("release after pause callback");
    assert_eq!(h.runtime().pending_input_count(), 0);

    // Paused window with 0.032 s emits zero ticks and zero carry, publishes the
    // Pause UI at the same tick, and never shoots or auto-resumes.
    let accepted_before_pause_frame = h.accepted_snapshot();
    h.update(Duration::from_millis(32));
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 1);
    assert_eq!(h.runtime().world_projectile_count(), 0);
    assert_eq!(h.fingerprint().rng, before_moving.rng);
    assert!(
        h.accepted_snapshot() != accepted_before_pause_frame,
        "Pause UI published"
    );
    let pause_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("Pause UI");
    assert!(matches!(
        pause_ui.semantic,
        Some(UiScreenSemanticView::Pause)
    ));
    assert_eq!(pause_ui.revision, hud_revision + 1);
    let model = h.ui_model().expect("pause model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Pause));
    assert!(model.title.contains("PAUSED"));
    let paused_fp = h.fingerprint();

    // Long paused elapsed time never accumulates carry, ticks, revisions or
    // shots, and never automatically resumes.
    h.update(Duration::from_secs(5));
    h.update(Duration::from_millis(32));
    assert_eq!(h.fingerprint(), paused_fp);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    assert_eq!(h.runtime().world_projectile_count(), 0);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 1);

    // Resume uses the real host transition; no revision is forged.
    h.key(PrototypeKey::Escape, true)
        .expect("escape resumes from accepted Pause");
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 2);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    assert_eq!(h.fingerprint().rng, before_moving.rng);
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));

    // Resume frame with 0.02 s: canonical resume starts from zero carry, emits
    // zero ticks, keeps exact 0.02 s carry, and publishes the Playing HUD.
    h.update(Duration::from_millis(20));
    let resumed = h
        .runtime()
        .last_window_report()
        .cloned()
        .expect("resume window");
    assert_eq!(resumed.planned_ticks, 0);
    assert_eq!(resumed.ticks_executed, 0);
    assert_eq!(resumed.tick, 1);
    assert_eq!(h.runtime().session_tick(), 1);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().clock_carry_seconds(), 0.02);
    assert_eq!(h.runtime().world_projectile_count(), 0);
    assert_eq!(h.runtime().pending_input_count(), 0);
    let model = h.ui_model().expect("resumed HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(model.title.contains("HUD"));
    let resume_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    assert_eq!(resume_ui.revision, hud_revision + 2);

    // Next 0.015 s completes exactly one canonical tick (0.02 + 0.015 s), not
    // a catch-up burst. The queued Stop is the last movement intent for the
    // tick, so a key released during pause never moves the hero on resume.
    h.update(Duration::from_millis(15));
    let tick = h
        .runtime()
        .last_window_report()
        .cloned()
        .expect("tick report");
    assert_eq!(tick.tick, 2);
    assert_eq!(tick.planned_ticks, 1);
    assert_eq!(tick.ticks_executed, 1);
    assert_eq!(h.runtime().session_tick(), 2);
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    assert!(h.runtime().clock_carry_seconds() < TICK_SECONDS);
    assert!(
        (h.runtime().clock_carry_seconds() - (0.035 - TICK_SECONDS)).abs() < 1e-9,
        "exact carry after one tick"
    );
    assert_eq!(
        h.runtime().selected_opening_skill(),
        Some(OpeningSkill::FireBolt)
    );
    assert_eq!(h.runtime().pending_input_count(), 0);

    // Escape from a non-paused lifecycle is not invented: a second resume
    // attempt from HUD invokes the real pause transition (which succeeds and
    // bumps revision canonically), while Escape during the opening offer is
    // declined typed without flushing the pick or touching authority.
    let mut offer = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    offer.update(Duration::ZERO);
    offer.update(tick_duration());
    assert_eq!(
        offer.runtime().session_play_state_name(),
        "level_up_opening"
    );
    let before_offer_escape = offer.fingerprint();
    let err = offer
        .key(PrototypeKey::Escape, true)
        .expect_err("pause during opening offer is declined typed");
    assert_eq!(
        err,
        NormalRuntimeError::CurrentScreenUnavailable {
            action: NormalUiAction::PauseResume,
            screen: UiScreenClass::LevelUp,
        }
    );
    assert_eq!(offer.runtime().pending_input_count(), 0);
    assert_eq!(offer.fingerprint(), before_offer_escape);
    offer.update(Duration::ZERO);
    assert_eq!(
        offer.runtime().session_play_state_name(),
        "level_up_opening"
    );
    assert!(offer.runtime().fatal_error().is_none());
}

#[test]
fn focus_loss_clears_held_keys_stops_once_and_never_auto_pauses_or_resumes() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    h.runtime_mut(|runtime| runtime.observe_focus(true));
    h.key(PrototypeKey::ArrowRight, true)
        .expect("right enqueues");
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert!(matches!(
        h.runtime().hero_motion_stage(),
        MotionStage::Direction(_)
    ));
    assert_eq!(h.runtime().pending_input_count(), 0);
    let accepted_revision = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("accepted HUD")
        .revision;
    let before_loss = h.fingerprint();
    let rev_before_loss = h.runtime().session_ui_revision();

    // Focus loss clears held state and emits exactly one canonical Stop through
    // the accepted UI revision; no authority mutation before the next window,
    // no pause state change and no UI revision forged.
    h.runtime_mut(|runtime| runtime.observe_focus(false));
    assert_eq!(h.fingerprint(), before_loss);
    assert_eq!(h.runtime().session_ui_revision(), rev_before_loss);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    let pending = h.runtime().pending_inputs_for_test();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].action,
        NormalCommandAction::Move(NormalMoveInput::stop())
    );
    assert_eq!(
        pending[0].expected_ui_revision,
        Some(UiRevision::new(accepted_revision).expect("accepted revision"))
    );
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0),
        "focus-loss stop preserves position"
    );
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    assert_eq!(h.runtime().pending_input_count(), 0);
    let cmd_after_stop = h.runtime().next_command_id_raw();

    // Focus regain never auto-pauses, never auto-resumes and never re-enqueues
    // held keys; an idle tick after regain emits no command.
    h.runtime_mut(|runtime| runtime.observe_focus(true));
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(h.runtime().next_command_id_raw(), cmd_after_stop);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );

    // Repeated focus loss with no held keys or active direction touches no
    // command, authority, UI revision or pause state.
    let rev = h.runtime().session_ui_revision();
    let fp = h.fingerprint();
    h.runtime_mut(|runtime| runtime.observe_focus(false));
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_after_stop);
    assert_eq!(h.fingerprint(), fp);
    assert_eq!(h.runtime().session_ui_revision(), rev);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    h.update(Duration::ZERO);

    // Focus loss while paused clears held state only; it never pauses again,
    // never resumes and never resets game meta or UI revisions.
    h.runtime_mut(|runtime| runtime.observe_focus(true));
    h.key(PrototypeKey::Escape, true).expect("pause from HUD");
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    h.update(Duration::from_millis(32));
    let paused_fp = h.fingerprint();
    let paused_revision = h.runtime().session_ui_revision();
    h.runtime_mut(|runtime| {
        runtime.observe_focus(true);
        runtime.observe_focus(false);
        runtime.observe_focus(true);
    });
    h.update(Duration::from_millis(32));
    assert_eq!(h.fingerprint(), paused_fp);
    assert_eq!(h.runtime().session_ui_revision(), paused_revision);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
}

#[test]
fn rejected_pending_cohort_blocks_pause_and_preserves_authority_clock_and_queue() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    let opening_revision = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("opening UI")
        .revision;
    h.key(PrototypeKey::Digit1, true).expect("pick");
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    let stale = NormalCommandInput::new(
        CommandId::new(55).expect("id"),
        Some(UiRevision::new(opening_revision).expect("opening revision")),
        NormalCommandAction::Move(
            NormalMoveInput::direction(FULL_DEFLECTION_RAW, 0).expect("east"),
        ),
    );
    h.runtime_mut(|runtime| runtime.enqueue_input_for_test(stale).expect("enqueue"));
    let before = h.fingerprint();
    let carry_before = h.runtime().clock_carry_seconds();
    let accepted_before = h.accepted_snapshot();
    let err = h
        .key(PrototypeKey::Escape, true)
        .expect_err("flush before pause rejects stale cohort typed");
    assert!(matches!(
        err,
        NormalRuntimeError::Session(NormalSessionError::Input(
            NormalInputError::AdmissionRejected(ref rejection)
        )) if matches!(rejection.reasons[0].kind, CommandRejectKind::StaleUiRevision { .. })
    ));
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.fingerprint(), before);
    assert_eq!(h.runtime().clock_carry_seconds(), carry_before);
    assert_eq!(h.accepted_snapshot(), accepted_before);
    assert_eq!(
        h.runtime().pending_input_count(),
        1,
        "rejected pending cohort is retained, never silently dropped"
    );
    h.update(Duration::ZERO);
    let model = h.ui_model().expect("error model");
    assert!(!model.ready);
    assert!(model.title.contains("ERROR"));
    assert!(model.title.contains("stale ui revision"));
}

#[test]
fn supervisor_keyframe_request_is_serviced_once_and_publishes_fresh_keyframe_without_authority_change()
 {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    let before = h.fingerprint();
    let accepted_before = h.accepted_snapshot().expect("HUD accepted");
    let epoch_before = h.runtime().presentation_epoch();
    let hints_before = h.runtime().keyframe_hints_serviced();
    // A supervisor/renderer keyframe request enters through the exact same
    // PresentationFrameSource -> ClientFrameAdapter -> shared source boundary.
    h.app
        .world_mut()
        .resource_mut::<PresentationFrameSource>()
        .request_keyframe();
    let pending_request = h.runtime().adapter_status();
    assert!(pending_request.recovery_request_outstanding);
    assert_eq!(pending_request.stats.keyframe_requests_sent, 1);

    // The next canonical zero-duration window services the latch hint once
    // (presentation-only) and publishes a fresh complete keyframe; authority,
    // tick, RNG, ledger and position are unchanged.
    h.update(Duration::ZERO);
    assert_eq!(h.fingerprint(), before);
    assert_eq!(h.runtime().presentation_epoch(), epoch_before + 1);
    assert_eq!(h.runtime().keyframe_hints_serviced(), hints_before + 1);
    let accepted_after = h.accepted_snapshot().expect("fresh keyframe accepted");
    assert_eq!(accepted_after.seq, accepted_before.seq + 1);
    let adapter = h.runtime().adapter_status();
    assert!(!adapter.recovery_request_outstanding);
    assert!(adapter.latch_error.is_none());
    assert_eq!(adapter.stats.cursor_rejections, 0);
    assert_eq!(adapter.stats.mapping_errors, 0);
    let active = h
        .live_active()
        .expect("live active after keyframe recovery");
    assert_eq!(active.snapshot, accepted_after);
    let model = h.ui_model().expect("recovered ui model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(!model.title.contains("ERROR"));

    // Subsequent idle render frames neither repeat the keyframe hint nor
    // advance the presentation epoch.
    h.update(Duration::ZERO);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().presentation_epoch(), epoch_before + 1);
    assert_eq!(h.runtime().keyframe_hints_serviced(), hints_before + 1);
    assert_eq!(h.fingerprint(), before);
    assert_eq!(h.accepted_snapshot(), Some(accepted_after));
}

// ---------------------------------------------------------------------------
// 5. Startup problems, unsupported states, typed cast refusal, backpressure.
// ---------------------------------------------------------------------------

#[test]
fn startup_rejects_missing_bad_and_hash_mismatch_pack_before_any_app() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir().join(format!(
        "d2s-desktop-normal-startup-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let token = "SECRET_PACK_PATH_TOKEN";

    // Missing pack/provenance.
    let missing_root = base.join(format!("{token}-missing-root"));
    let missing_prov = base.join(format!("{token}-missing-provenance.json"));
    let error = prepare_normal_startup(&missing_root, &missing_prov, DEFAULT_PROTOTYPE_SEED)
        .err()
        .expect("missing pack/provenance rejects before app");
    assert!(matches!(error, NormalStartupError::ClassicLive(_)));
    assert_eq!(error.code(), "CLASSIC_PACK_PREPARE_ERROR");
    let text = startup_error_text(&error, &missing_root, &missing_prov);
    assert!(
        !text.contains(token),
        "visible startup error must redact paths: {text}"
    );
    assert!(text.contains("CLASSIC_PACK_PREPARE_ERROR"));

    // Existing pack directory with invalid provenance JSON.
    let pack = base.join(format!("{token}-pack"));
    std::fs::create_dir_all(&pack).unwrap();
    let prov = base.join(format!("{token}-provenance.json"));
    std::fs::write(&prov, b"not-json-provenance").unwrap();
    let entries_before: Vec<_> = std::fs::read_dir(&pack)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let error = prepare_normal_startup(&pack, &prov, DEFAULT_PROTOTYPE_SEED)
        .err()
        .expect("bad provenance rejects before app");
    assert!(matches!(error, NormalStartupError::ClassicLive(_)));
    let text = startup_error_text(&error, &pack, &prov);
    assert!(
        !text.contains(token),
        "visible startup error must redact paths: {text}"
    );
    assert!(!text.contains('\n') && !text.contains('\u{0}'));
    let entries_after: Vec<_> = std::fs::read_dir(&pack)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        entries_before, entries_after,
        "startup validation never writes to pack"
    );

    // Provenance-declared manifest hash mismatch (the pack is never modified).
    for name in ["gear.json", "monsters.json", "tiles.json", "timings.json"] {
        std::fs::write(pack.join(name), b"{}").unwrap();
    }
    let wrong_hash = "0".repeat(64);
    let manifests: Vec<String> = ["gear.json", "monsters.json", "tiles.json", "timings.json"]
        .iter()
        .map(|name| format!(r#"{{"path":"{name}","bytes":2,"sha256":"{wrong_hash}"}}"#))
        .collect();
    let provenance_json = format!(
        r#"{{
            "probe": "synthetic startup rejection fixture",
            "build_pin": {{"build": "test-build"}},
            "run_status": {{"exitCode": 0, "error": null}},
            "checks": {{
                "all_selected_manifests_present_and_valid_json": true,
                "all_selected_pinned_manifest_names_match": true
            }},
            "parts": [{{
                "part": "Bounded live pack plan",
                "manifests": [{}],
                "media": [{{"path": "gear", "files": 0}}]
            }}]
        }}"#,
        manifests.join(",")
    );
    std::fs::write(&prov, provenance_json).unwrap();
    let error = prepare_normal_startup(&pack, &prov, DEFAULT_PROTOTYPE_SEED)
        .err()
        .expect("provenance hash mismatch rejects before app");
    assert!(matches!(error, NormalStartupError::ClassicLive(_)));
    let text = startup_error_text(&error, &pack, &prov);
    assert!(
        !text.contains(token),
        "hash mismatch error must redact paths: {text}"
    );
    assert!(
        !text.contains(&wrong_hash),
        "long digest must be redacted in visible startup error: {text}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn unsupported_zombie_attack_fails_typed_at_renderer_without_advancing_or_claiming_ready() {
    // Genuine negative for an unsupported attack animation. The host-proven
    // melee-contact Zombie at (0,25) NORTH with the canonical first hand has
    // 100% melee chance so Attack begins on tick 1. Its host projection and
    // frame publication now succeed losslessly as protocol v4 `TimedAttack`
    // (Zombie timing: 16 frames per direction, event frame 9); the bounded
    // Classic renderer maps only real Fallen1 `A1`/`A2` (10/15 frames, events
    // 7/8), so the unsupported Zombie attack is rejected typed at the live
    // renderer, clears actors, never becomes ready and halts authority. This
    // does not demote a proper Fallen1 attack to the old failure. The Zombie
    // visual is deliberately mapped to the bounded fallen1 role so its tick-0
    // Normal state renders as bounded NU and only the Attack is unsupported.
    let spawn = StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Zombie1,
        WorldPosition::from_units(0, 25).expect("bounded melee contact"),
        WorldFacing::NORTH,
    );
    let fixture = NormalStagedFixture::canonical_first_hand(vec![spawn]);
    let runtime =
        NormalRuntime::new_with_fixture_for_test(DEFAULT_PROTOTYPE_SEED, fixture).expect("runtime");
    let zombie_profile = ClassicLiveSceneProfile {
        hero: prototype_scene_profile().hero,
        fallen1: d2s_bevy::ClassicLiveActorVisual {
            visual: d2s_host::ZOMBIE1_ACTOR_VISUAL_ID.get(),
            variant: NORMAL_ACTOR_VARIANT,
        },
    };
    let mut h = HeadlessHarness::with_profile(runtime, zombie_profile);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_tick(), 0);
    let tick0 = h
        .live_active()
        .expect("tick-0 Normal actor renders bounded NU");
    assert_eq!(tick0.actor_count, 2);
    assert_eq!(
        tick0.fallen1_profile,
        Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu))
    );

    // Tick 1: authoritative Attack starts, the host publishes exact TimedAttack
    // metadata, and the live renderer rejects the unsupported Zombie layout.
    h.update(tick_duration());
    assert_eq!(
        h.runtime().session_tick(),
        1,
        "authority advanced to the attacking tick"
    );
    assert!(
        h.live_is_error(),
        "unsupported Zombie attack latches a typed renderer error"
    );
    let live_error = h.live_error_text().expect("live error text");
    assert!(
        live_error.contains("timed attack profile fallen1-a")
            && live_error.contains("frames_per_direction"),
        "expected typed unsupported timed attack error, got: {live_error}"
    );
    assert!(h.live_active().is_none(), "no active renderer state");
    assert!(h.actor_snaps().is_empty(), "no stale or fake attack sprite");
    {
        let bridge = h.bridge();
        let zombie = bridge
            .entities()
            .find(|entity| {
                entity.appearance().visual.0 == d2s_host::ZOMBIE1_ACTOR_VISUAL_ID.get()
                    && entity.appearance().variant == NORMAL_ACTOR_VARIANT
            })
            .expect("published Zombie entity");
        let timed = zombie
            .animation()
            .timed_attack_state()
            .expect("host published exact TimedAttack metadata");
        assert_eq!(timed.frames_per_direction, 16);
        assert_eq!(timed.event_frame, 9);
        assert_eq!(timed.fps_numerator, 25);
        assert_eq!(timed.fps_denominator, 1);
        assert!(timed.frame < 16);
    }
    let model = h.ui_model().expect("error model");
    assert!(!model.ready, "unsupported attack state is never ready");
    assert!(model.title.contains("ERROR"));
    assert!(model.title.contains("NORMAL_RENDERER_ERROR"));
    let error_description = model.error_description.expect("error description");
    assert!(error_description.contains("timed attack profile fallen1-a"));
    assert!(
        !error_description.contains("UnsupportedActorAttackAnimation"),
        "obsolete host negative must not be used for a supported Fallen attack"
    );

    // Authority and queues are frozen after the fatal renderer failure; no
    // stale frame is returned as updated and no presentation-only keyframe
    // hint is serviced afterwards.
    let tick_at_error = h.runtime().session_tick();
    let queued_at_error = h.runtime().frames_queued_total();
    let accepted_at_error = h.accepted_snapshot();
    assert!(
        queued_at_error >= 2,
        "tick-0 and tick-1 frames were published"
    );
    for _ in 0..4 {
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_tick(), tick_at_error);
        assert_eq!(h.runtime().frames_queued_total(), queued_at_error);
        assert_eq!(h.accepted_snapshot(), accepted_at_error);
        assert_eq!(h.runtime().keyframe_hints_serviced(), 0);
        assert!(!h.ui_model().expect("still error").ready);
        assert!(h.actor_snaps().is_empty());
    }
}

#[test]
fn fallen_authoritative_attack_renders_exact_timed_frames_without_authority_change() {
    // Positive bounded Fallen1 integration: a melee-contact Fallen at (0,25)
    // NORTH with the canonical first hand deterministically starts an
    // authoritative A1/A2 attack (50% swing odds on fixed seed). The host
    // publishes protocol v4 TimedAttack metadata; the live renderer maps only
    // the exact real Fallen1 A1/A2 profile/frame and never uses renderer time
    // or the bounded Nu sidecar to choose/advance it.
    let spawn = StagedSpawnRequest::new(
        MonsterId::new(1),
        MonsterKind::Fallen1,
        WorldPosition::from_units(0, 25).expect("bounded melee contact"),
        WorldFacing::NORTH,
    );
    let fixture = NormalStagedFixture::canonical_first_hand(vec![spawn]);
    let runtime =
        NormalRuntime::new_with_fixture_for_test(DEFAULT_PROTOTYPE_SEED, fixture).expect("runtime");
    let mut h = HeadlessHarness::with_runtime(runtime);
    h.update(Duration::ZERO);
    let mut picked = false;
    let mut attack_ticks = 0usize;
    let mut saw_attack = false;
    for _ in 0..120 {
        h.update(tick_duration());
        if !picked && matches!(h.runtime().session_view().state(), PlayState::LevelUp(_)) {
            h.key(PrototypeKey::Digit1, true)
                .expect("pick opening card");
            h.update(Duration::ZERO);
            picked = true;
        }
        let Some(active) = h.live_active() else {
            break;
        };
        let Some(profile) = active.fallen1_profile else {
            break;
        };
        let mode = profile.fallen1_mode().expect("fallen profile");
        if !matches!(
            mode,
            ClassicFallen1Mode::Attack1 | ClassicFallen1Mode::Attack2
        ) {
            if saw_attack {
                break;
            }
            continue;
        }
        saw_attack = true;
        attack_ticks += 1;
        let (timed_animation, timed) = {
            let bridge = h.bridge();
            let fallen = bridge
                .entities()
                .find(|entity| {
                    entity.appearance().visual.0 == FALLEN1_ACTOR_VISUAL_ID.get()
                        && entity.appearance().variant == NORMAL_ACTOR_VARIANT
                })
                .expect("published Fallen entity");
            let animation = fallen.animation();
            (
                animation,
                animation
                    .timed_attack_state()
                    .expect("host published exact TimedAttack"),
            )
        };
        let (expected_frames, expected_event) = match mode {
            ClassicFallen1Mode::Attack1 => (10, 7),
            ClassicFallen1Mode::Attack2 => (15, 8),
            ClassicFallen1Mode::Nu => unreachable!(),
        };
        assert_eq!(timed.frames_per_direction, expected_frames);
        assert_eq!(timed.event_frame, expected_event);
        assert_eq!(timed.fps_numerator, 25);
        assert_eq!(timed.fps_denominator, 1);
        assert_eq!(active.fallen1_frame, Some(timed.frame));
        let (actor_info, _, _) = h
            .actor(ClassicLiveActorRole::Fallen1)
            .expect("fallen actor");
        assert_eq!(actor_info.profile, profile);
        assert_eq!(actor_info.frame, timed.frame);
        assert_eq!(actor_info.animation, timed_animation);
        assert_eq!(actor_info.animation.timed_attack_state(), Some(timed));

        // One zero-time render update with unchanged content neither changes
        // authority/RNG/save state nor restarts/moves the attack frame.
        let before = h.fingerprint();
        let before_active = h.live_active().expect("active attack");
        h.update(Duration::ZERO);
        assert_eq!(h.fingerprint(), before);
        let after = h.live_active().expect("still active");
        assert_eq!(after.snapshot, before_active.snapshot);
        assert_eq!(after.fallen1_frame, Some(timed.frame));
        if attack_ticks >= 4 {
            break;
        }
    }
    assert!(
        saw_attack,
        "deterministic melee-contact Fallen must start a timed attack within 120 ticks"
    );
    assert!(attack_ticks >= 1);
    assert!(
        !h.live_is_error(),
        "proper Fallen attack must not be rejected"
    );
}

#[test]
fn unsupported_appearance_and_renderer_error_latch_once_and_halt_authority() {
    // A deliberately mismatched profile (zombie visual mapped as the hero)
    // proves unsupported appearance is typed by the real live scene, never
    // rendered as a placeholder active actor and never falsely ready.
    let wrong_profile = ClassicLiveSceneProfile {
        hero: d2s_bevy::ClassicLiveActorVisual {
            visual: d2s_host::ZOMBIE1_ACTOR_VISUAL_ID.get(),
            variant: NORMAL_ACTOR_VARIANT,
        },
        fallen1: prototype_scene_profile().fallen1,
    };
    let runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("runtime");
    let mut h = HeadlessHarness::with_profile(runtime, wrong_profile);
    h.update(tick_duration());
    assert!(
        h.live_is_error(),
        "real live scene latches unsupported hero visual"
    );
    let live_error = h.live_error_text().expect("live error text");
    assert!(
        live_error.contains("not in the bounded actor profile"),
        "{live_error}"
    );
    let model = h.ui_model().expect("error model");
    assert!(!model.ready);
    assert!(model.title.contains("ERROR"));
    assert!(model.title.contains("NORMAL_RENDERER_ERROR"));
    assert!(h.actor_snaps().is_empty(), "no actors rendered on error");
    let tick_after_first_error = h.runtime().session_tick();
    let queued_after_first_error = h.runtime().frames_queued_total();
    assert_eq!(h.runtime().keyframe_hints_serviced(), 0);
    assert_eq!(h.runtime().presentation_epoch(), 1);
    // The live scene's next drain schedules the latch keyframe hint on the
    // shared source (adapter coalesced), but a fatal halt must never service a
    // presentation-only keyframe epoch hint afterwards.
    let accepted_after_fatal = h.accepted_snapshot();
    for _ in 0..6 {
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_tick(), tick_after_first_error);
        assert_eq!(
            h.runtime().keyframe_hints_serviced(),
            0,
            "no presentation-only keyframe hint may be serviced after a fatal halt"
        );
        assert_eq!(h.runtime().presentation_epoch(), 1);
        assert_eq!(h.accepted_snapshot(), accepted_after_fatal);
        assert_eq!(h.runtime().frames_queued_total(), queued_after_first_error);
        assert!(!h.ui_model().expect("still error").ready);
    }
    assert_eq!(tick_after_first_error, h.runtime().session_tick());
}

#[test]
fn unsupported_selected_skill_cast_is_typed_without_effect_or_pretend_cast() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    let hud_revision = h.runtime().session_ui_revision();
    let selected = h
        .runtime()
        .selected_opening_skill()
        .expect("selected skill");
    let before = h.fingerprint();
    let target = WorldPosition::from_units(100, 0).expect("target");
    let cast = NormalCommandInput::new(
        CommandId::new(50).expect("id"),
        Some(UiRevision::new(hud_revision).expect("revision")),
        NormalCommandAction::CastSelectedSkill {
            skill: selected,
            target,
        },
    );
    h.runtime_mut(|runtime| runtime.enqueue_input_for_test(cast).expect("enqueue"));
    h.update(Duration::ZERO);
    let fatal = h
        .runtime()
        .fatal_error()
        .cloned()
        .expect("cast refusal typed");
    match &fatal {
        NormalRuntimeError::Session(NormalSessionError::Input(NormalInputError::Rejected {
            index: 0,
            reason: d2s_host::NormalInputRejectReason::TargetedCastUnsupported { skill },
        })) => assert_eq!(*skill, selected),
        other => panic!("expected typed targeted-cast unsupported, got {other:?}"),
    }
    assert_eq!(h.fingerprint(), before);
    assert_eq!(h.runtime().world_projectile_count(), 0);
    assert!(h.runtime().pending_input_count() >= 1);
    let model = h.ui_model().expect("cast error model");
    assert!(!model.ready);
    assert!(model.title.contains("ERROR"));
    assert!(model.title.contains("targeted cast"));
}

#[test]
fn presentation_queue_backpressure_never_advances_drops_or_reorders() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    let accepted_before = h.accepted_snapshot().expect("HUD accepted");
    let frames_before = h.runtime().frames_queued_total();
    let mut ticks_queued = Vec::new();
    {
        let mut runtime = h.app.world_mut().resource_mut::<NormalRuntime>();
        let awaiting = ClassicLiveRuntimeStatus::default();
        for _ in 0..PROTOTYPE_QUEUE_CAPACITY {
            let report = runtime
                .advance_frame(TICK_SECONDS, &awaiting)
                .expect("bounded queue has room");
            ticks_queued.push(report.tick);
            assert_eq!(
                runtime.queue_lengths_for_test().unwrap().0,
                report.tick as usize - 1
            );
        }
        assert_eq!(
            runtime.queue_lengths_for_test().unwrap(),
            (PROTOTYPE_QUEUE_CAPACITY, PROTOTYPE_QUEUE_CAPACITY)
        );
        assert_eq!(
            ticks_queued.last().copied(),
            Some(1 + PROTOTYPE_QUEUE_CAPACITY as u64)
        );
        let tick_before_full = runtime.session_tick();
        let carry_before_full = runtime.clock_carry_seconds();
        let fp_before_full = fingerprint(&runtime);
        let error = runtime
            .advance_frame(TICK_SECONDS, &awaiting)
            .expect_err("full queues refuse advancement typed");
        assert!(matches!(
            error,
            NormalRuntimeError::PresentationQueueFull {
                frame_len: PROTOTYPE_QUEUE_CAPACITY,
                frame_capacity: PROTOTYPE_QUEUE_CAPACITY,
                motion_len: PROTOTYPE_QUEUE_CAPACITY,
                motion_capacity: PROTOTYPE_QUEUE_CAPACITY,
            }
        ));
        assert_eq!(runtime.session_tick(), tick_before_full);
        assert_eq!(runtime.clock_carry_seconds(), carry_before_full);
        assert_eq!(fingerprint(&runtime), fp_before_full);
    }
    assert_eq!(
        h.runtime().frames_queued_total(),
        frames_before + PROTOTYPE_QUEUE_CAPACITY as u64,
        "no drop or duplicate on overflow"
    );
    // The next render update drains exactly the oldest queued pair first; the
    // FIFO accepted sequence advances by one and the motion sidecar matches.
    h.update(Duration::ZERO);
    let first_drained = h.accepted_snapshot().expect("accepted drained");
    assert_eq!(first_drained.seq, accepted_before.seq + 1);
    let active = h.live_active().expect("live active drained frame");
    assert_eq!(active.snapshot, first_drained);
    assert_eq!(h.runtime().queue_lengths_for_test().unwrap(), (7, 7));
    assert!(h.runtime().fatal_error().is_none());
    // Drain the remaining seven pairs one bounded Update at a time; every
    // frame is accepted in order with its matching sidecar (no mismatch error).
    for expected in 2..=PROTOTYPE_QUEUE_CAPACITY {
        h.update(Duration::ZERO);
        let accepted = h.accepted_snapshot().expect("accepted");
        assert_eq!(accepted.seq, accepted_before.seq + expected as u64);
        let active = h.live_active().expect("active");
        assert_eq!(active.snapshot, accepted);
    }
    assert_eq!(h.runtime().queue_lengths_for_test().unwrap(), (0, 0));
    assert!(h.runtime().fatal_error().is_none());
    let adapter = h.runtime().adapter_status();
    assert_eq!(adapter.stats.cursor_rejections, 0);
    assert_eq!(adapter.stats.mapping_errors, 0);
    assert!(adapter.latch_error.is_none());
    assert!(h.ui_model().expect("final model").ready);
}

// ---------------------------------------------------------------------------
// Sanitizer used for pre-startup errors.
// ---------------------------------------------------------------------------

#[test]
fn sanitizer_redacts_paths_digests_and_controls() {
    let base = std::env::temp_dir().join(format!(
        "d2s-desktop-sanitize-{}-SECRET-TOKEN",
        std::process::id()
    ));
    let pack = base.join("pack");
    let prov = base.join("provenance");
    let raw = format!(
        "failed at {} and {}\n with hash 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef and \u{0007}bell",
        pack.display(),
        prov.display()
    );
    let out = sanitize_startup_error(&raw, &[&pack, &prov]);
    assert!(!out.contains("SECRET-TOKEN"));
    assert!(!out.contains("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"));
    assert!(out.contains("<redacted-path>"));
    assert!(out.contains("<redacted-digest>"));
    assert!(!out.contains('\u{0007}'));
}

// ---------------------------------------------------------------------------
// 6. Review fixes: focus gating through real ButtonInput scheduling, boundary
//    consistency for held-pause/pick+Escape/duplicate picks, and immediate
//    poison fault latching.
// ---------------------------------------------------------------------------

#[test]
fn initial_unfocused_window_ignores_movement_pause_and_pick_until_focused() {
    let runtime = NormalRuntime::new(DEFAULT_PROTOTYPE_SEED).expect("runtime");
    let mut h = HeadlessHarness::with_runtime(runtime);
    let window = h.spawn_primary_window(false);
    // First update establishes Bevy's time baseline and observes initial focus
    // false before any gameplay press arrives.
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_tick(), 0);
    let before = h.fingerprint();
    let cmd_before = h.runtime().next_command_id_raw();
    h.press(window, KeyCode::ArrowRight);
    h.press(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.fingerprint(), before);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    // Stale releases while unfocused consume cleanly with no phantom commands.
    h.release(window, KeyCode::ArrowRight);
    h.release(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().pending_input_count(), 0);
    // Still unfocused: the canonical opening tick opens; an opening digit press
    // is ignored and leaves the accepted offer/origin state untouched.
    h.update(tick_duration());
    assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
    let opening_revision = h.runtime().session_ui_revision();
    let cmd_before_pick = h.runtime().next_command_id_raw();
    h.press(window, KeyCode::Digit1);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
    assert_eq!(h.runtime().session_ui_revision(), opening_revision);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before_pick);
    // Refocus with no new key: the consumed unfocused edge never replays.
    h.set_window_focus(window, true);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before_pick);
    assert!(h.runtime().fatal_error().is_none());
    // Releasing a never-registered digit is a no-op; a fresh focused press works.
    h.release(window, KeyCode::Digit1);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().pending_input_count(), 0);
    let cards = actual_opening_cards(&h);
    h.press(window, KeyCode::Digit1);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().selected_opening_skill(), Some(cards[0].skill));
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before_pick + 1);
    assert!(h.runtime().fatal_error().is_none());
    h.release(window, KeyCode::Digit1);
    h.update(Duration::ZERO);
}

#[test]
fn focus_loss_plus_press_clears_held_stops_once_ignores_new_press_and_refocus_has_no_phantom() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    let window = h.spawn_primary_window(true);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    h.update(Duration::ZERO);

    h.press(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert!(matches!(
        h.runtime().hero_motion_stage(),
        MotionStage::Direction(_)
    ));
    assert_eq!(h.runtime().pending_input_count(), 0);

    let before_loss = h.fingerprint();
    let cmd_before_loss = h.runtime().next_command_id_raw();
    // Lose focus and press a new direction plus Escape in the same frame.
    h.set_window_focus(window, false);
    h.press(window, KeyCode::ArrowLeft);
    h.press(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    // Focus loss emits only the canonical Stop; the new ArrowLeft/Escape
    // presses are ignored, so authority tick/UI/position/stage are unchanged
    // before the next tick and only one command id was allocated.
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().session_tick(), before_loss.tick);
    assert_eq!(
        h.runtime().session_ui_revision(),
        before_loss.ui_revision.get()
    );
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(h.runtime().hero_motion_stage(), before_loss.stage);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(
        h.runtime().next_command_id_raw(),
        cmd_before_loss + 1,
        "only the focus-loss Stop consumed one deterministic command id"
    );
    assert_eq!(
        h.runtime().session_view().pending_command_count(),
        1,
        "only the canonical Stop was admitted"
    );
    assert!(h.runtime().fatal_error().is_none());

    // Stop executes on the next tick; the ignored ArrowLeft never moves left.
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    assert_eq!(h.runtime().pending_input_count(), 0);

    // Stale releases while unfocused stay harmless.
    h.release(window, KeyCode::ArrowLeft);
    h.release(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().pending_input_count(), 0);

    // Refocus without a fresh key: stale ButtonInput pressed state is not
    // replayed as phantom movement or pause.
    let before_refocus = h.fingerprint();
    let cmd_before_refocus = h.runtime().next_command_id_raw();
    h.set_window_focus(window, true);
    h.update(Duration::ZERO);
    assert_eq!(h.fingerprint(), before_refocus);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before_refocus);
    assert_eq!(h.runtime().session_play_state_name(), "playing");

    // Stale release of the original ArrowRight (still marked pressed in the
    // resource) is a no-op; a fresh focused press works normally.
    h.release(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert!(h.runtime().fatal_error().is_none());
    h.press(window, KeyCode::ArrowLeft);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before_refocus + 1);
    h.update(tick_duration());
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));
    assert!(matches!(
        h.runtime().hero_motion_stage(),
        MotionStage::Direction(_)
    ));
    assert!(h.runtime().fatal_error().is_none());
    h.release(window, KeyCode::ArrowLeft);
    h.update(Duration::ZERO);
}

#[test]
fn pause_while_direction_held_never_reconciles_old_hud_and_resumes_consistently() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    let window = h.spawn_primary_window(true);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    h.update(Duration::ZERO);

    h.press(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert!(matches!(
        h.runtime().hero_motion_stage(),
        MotionStage::Direction(_)
    ));
    let hud_revision = h.runtime().session_ui_revision();
    let before_pause = h.fingerprint();

    // Pause while ArrowRight remains physically held (no release).
    h.press(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert!(
        h.runtime().fatal_error().is_none(),
        "no stale UI fatal from reconciling old HUD after pause revision bump"
    );
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().session_tick(), before_pause.tick);
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 1);
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(
        h.runtime().session_view().pending_command_count(),
        1,
        "canonical Stop was queued before pause"
    );
    assert_eq!(h.runtime().visible_error(), None);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    let model = h.ui_model().expect("pause model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Pause));
    let paused_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("Pause UI");
    assert_eq!(paused_ui.revision, hud_revision + 1);
    assert!(matches!(
        paused_ui.semantic,
        Some(UiScreenSemanticView::Pause)
    ));

    // Release both keys while paused; held key release emits no command and
    // creates no deferred error.
    let cmd_after_pause = h.runtime().next_command_id_raw();
    h.release(window, KeyCode::ArrowRight);
    h.release(window, KeyCode::Escape);
    h.update(Duration::from_millis(32));
    assert_eq!(h.runtime().next_command_id_raw(), cmd_after_pause);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().clock_carry_seconds(), 0.0);
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert!(h.runtime().fatal_error().is_none());

    // Resume with the direction released: no automatic movement.
    h.press(window, KeyCode::Escape);
    h.update(Duration::from_millis(20));
    h.release(window, KeyCode::Escape);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert!(h.runtime().fatal_error().is_none());
    assert!((h.runtime().clock_carry_seconds() - 0.02).abs() < 1e-12);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().visible_error(), None);
    h.update(Duration::from_millis(15));
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0),
        "release during pause must not move on resume"
    );
    assert_eq!(h.runtime().hero_motion_stage(), MotionStage::Idle);
    let model = h.ui_model().expect("resumed HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(h.runtime().fatal_error().is_none());
}

#[test]
fn resume_while_direction_still_held_defers_held_move_until_current_hud_is_accepted() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    let window = h.spawn_primary_window(true);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    h.update(Duration::ZERO);

    h.press(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    // Pause while still holding ArrowRight.
    h.press(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert!(h.runtime().fatal_error().is_none());
    let pause_revision = h.runtime().session_ui_revision();
    let paused_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("Pause UI");
    assert!(matches!(
        paused_ui.semantic,
        Some(UiScreenSemanticView::Pause)
    ));
    assert_eq!(paused_ui.revision, pause_revision);

    // Release Escape while paused so resume can be pressed; ArrowRight stays
    // physically held throughout.
    h.release(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().pending_input_count(), 0);

    // Resume while ArrowRight is still held. The same-frame reconcile sees
    // accepted Pause against the new Playing revision and defers without
    // enqueueing or panicking; the frame publishes and accepts the new HUD.
    h.press(window, KeyCode::Escape);
    h.update(Duration::from_millis(20));
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert!(h.runtime().fatal_error().is_none());
    assert!((h.runtime().clock_carry_seconds() - 0.02).abs() < 1e-12);
    assert_eq!(h.runtime().pending_input_count(), 0);
    match h.runtime().visible_error() {
        Some(NormalRuntimeError::InputDeferred {
            action: NormalUiAction::Move,
            accepted_screen: UiScreenClass::Pause,
            accepted_revision,
            authority_revision,
            authority_state: "playing",
        }) => {
            assert_eq!(*accepted_revision, pause_revision);
            assert_eq!(*authority_revision, pause_revision + 1);
        }
        other => panic!("expected typed deferred held reconcile diagnostic, got {other:?}"),
    }
    let resumed_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    assert!(matches!(
        resumed_ui.semantic,
        Some(UiScreenSemanticView::Hud(_))
    ));
    assert_eq!(resumed_ui.revision, pause_revision + 1);
    assert_eq!(resumed_ui.revision, h.runtime().session_ui_revision());
    let model = h.ui_model().expect("resumed HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(model.title.contains("NOTE NORMAL_INPUT_DEFERRED"));
    h.release(window, KeyCode::Escape);

    // Next window: accepted HUD now matches the current revision, so the held
    // direction reconciles once against the new revision and clears the note.
    let cmd_before_reconcile = h.runtime().next_command_id_raw();
    h.update(Duration::ZERO);
    assert!(h.runtime().fatal_error().is_none());
    assert_eq!(h.runtime().visible_error(), None);
    assert_eq!(h.runtime().next_command_id_raw(), cmd_before_reconcile + 1);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(
        h.runtime().session_view().pending_command_count(),
        2,
        "held move follows the queued pause Stop for the resumed tick"
    );
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW * 2, 0),
        "still-held direction resumes movement after current HUD acceptance"
    );
    assert!(matches!(
        h.runtime().hero_motion_stage(),
        MotionStage::Direction(_)
    ));
    assert!(h.runtime().fatal_error().is_none());
    let model = h.ui_model().expect("moving HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(!model.title.contains("NOTE"));
    h.release(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
}

#[test]
fn stale_accepted_hud_against_paused_authority_defers_move_and_escape_without_inversion() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    reach_playing_hud(&mut h, PrototypeKey::Digit1);
    let hud_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    let hud_revision = hud_ui.revision;

    // Pause via the semantic key handler before any frame publication: raw
    // authority is Paused at revision+1 while accepted UI still shows HUD.
    h.key(PrototypeKey::Escape, true)
        .expect("pause from current HUD");
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 1);
    assert_eq!(h.runtime().pending_input_count(), 0);
    let accepted_before = h.accepted_snapshot();
    let fp_before = h.fingerprint();

    // Movement against the lagging HUD is deferred typed with no enqueue.
    let err = h
        .key(PrototypeKey::ArrowRight, true)
        .expect_err("move deferred while accepted HUD lags Paused");
    assert_eq!(
        err,
        NormalRuntimeError::InputDeferred {
            action: NormalUiAction::Move,
            accepted_screen: UiScreenClass::Hud,
            accepted_revision: hud_revision,
            authority_revision: hud_revision + 1,
            authority_state: "paused",
        }
    );
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.fingerprint(), fp_before);
    assert_eq!(h.accepted_snapshot(), accepted_before);

    // Escape against the lagging HUD must not resume/invert state.
    let err = h
        .key(PrototypeKey::Escape, true)
        .expect_err("escape deferred while accepted HUD lags Paused");
    assert_eq!(
        err,
        NormalRuntimeError::InputDeferred {
            action: NormalUiAction::PauseResume,
            accepted_screen: UiScreenClass::Hud,
            accepted_revision: hud_revision,
            authority_revision: hud_revision + 1,
            authority_state: "paused",
        }
    );
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 1);
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.fingerprint(), fp_before);
    assert!(h.runtime().fatal_error().is_none());

    // Release the deferred direction; resuming after publication has no held move.
    h.key(PrototypeKey::ArrowRight, false)
        .expect("release clears held state");
    assert_eq!(h.runtime().pending_input_count(), 0);
    h.update(Duration::ZERO);
    let pause_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("Pause UI");
    assert!(matches!(
        pause_ui.semantic,
        Some(UiScreenSemanticView::Pause)
    ));
    assert_eq!(pause_ui.revision, hud_revision + 1);
    let model = h.ui_model().expect("pause model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Pause));

    // Accepted Pause now matches Paused authority; Escape resumes normally.
    h.key(PrototypeKey::Escape, true)
        .expect("resume from accepted Pause");
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().session_ui_revision(), hud_revision + 2);
    h.update(Duration::from_millis(20));
    let resumed_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    assert!(matches!(
        resumed_ui.semantic,
        Some(UiScreenSemanticView::Hud(_))
    ));
    assert_eq!(resumed_ui.revision, hud_revision + 2);
    assert!(h.runtime().fatal_error().is_none());
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(h.runtime().hero_position_raw(), (0, 0));
}

#[test]
fn multiple_opening_digits_in_one_frame_enqueue_only_the_first_and_report_typed_error() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    let window = h.spawn_primary_window(true);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
    let opening_revision = h.runtime().session_ui_revision();
    let cards = actual_opening_cards(&h);
    let cmd_before = h.runtime().next_command_id_raw();

    h.press(window, KeyCode::Digit1);
    h.press(window, KeyCode::Digit2);
    h.update(Duration::ZERO);

    assert!(h.runtime().fatal_error().is_none());
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().selected_opening_skill(), Some(cards[0].skill));
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert_eq!(
        h.runtime().next_command_id_raw(),
        cmd_before + 1,
        "the rejected second digit must not allocate a command id"
    );
    match h.runtime().visible_error() {
        Some(NormalRuntimeError::OpeningPickPending {
            revision,
            command_id,
        }) => {
            assert_eq!(*revision, opening_revision);
            assert_eq!(command_id.get(), cmd_before);
        }
        other => panic!("expected typed pending pick diagnostic, got {other:?}"),
    }
    let accepted = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    assert!(matches!(
        accepted.semantic,
        Some(UiScreenSemanticView::Hud(_))
    ));
    assert_eq!(accepted.revision, h.runtime().session_ui_revision());
    let model = h.ui_model().expect("HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert!(model.title.contains("NOTE NORMAL_OPENING_PICK_PENDING"));
    assert!(model.title.contains("no duplicate pick was enqueued"));

    // Releases and another window do not grant a second pick.
    h.release(window, KeyCode::Digit1);
    h.release(window, KeyCode::Digit2);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().selected_opening_skill(), Some(cards[0].skill));
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert!(h.runtime().fatal_error().is_none());
}

#[test]
fn opening_pick_plus_escape_same_frame_declines_pause_then_movement_and_escape_stay_consistent() {
    let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
    let window = h.spawn_primary_window(true);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
    let cards = actual_opening_cards(&h);
    let chosen = cards[1];

    // Same frame: pick Digit2 then Escape. Escape must be declined typed
    // against the accepted LevelUp view; it must not flush the pick and then
    // pause (which previously left accepted HUD lagging Paused authority).
    h.press(window, KeyCode::Digit2);
    h.press(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert!(h.runtime().fatal_error().is_none());
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert_eq!(h.runtime().selected_opening_skill(), Some(chosen.skill));
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert!(matches!(
        h.runtime().visible_error(),
        Some(NormalRuntimeError::CurrentScreenUnavailable {
            action: NormalUiAction::PauseResume,
            screen: UiScreenClass::LevelUp,
        })
    ));
    let hud_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    assert!(matches!(
        hud_ui.semantic,
        Some(UiScreenSemanticView::Hud(_))
    ));
    assert_eq!(hud_ui.revision, h.runtime().session_ui_revision());
    let model = h.ui_model().expect("HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));

    // Release both keys before further presses.
    h.release(window, KeyCode::Digit2);
    h.release(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert!(h.runtime().fatal_error().is_none());

    // Movement now works against the current accepted HUD revision.
    h.press(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
    h.update(tick_duration());
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert!(matches!(
        h.runtime().hero_motion_stage(),
        MotionStage::Direction(_)
    ));
    assert!(h.runtime().fatal_error().is_none());
    h.release(window, KeyCode::ArrowRight);
    h.update(Duration::ZERO);
    assert!(h.runtime().fatal_error().is_none());

    // Escape pauses the current HUD (not inverted to a resume).
    h.press(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    assert_eq!(h.runtime().session_play_state_name(), "paused");
    assert_eq!(h.runtime().session_tick(), 2);
    assert!(h.runtime().fatal_error().is_none());
    let pause_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("Pause UI");
    assert!(matches!(
        pause_ui.semantic,
        Some(UiScreenSemanticView::Pause)
    ));
    assert_eq!(pause_ui.revision, h.runtime().session_ui_revision());
    let model = h.ui_model().expect("pause model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Pause));

    // Release and press Escape again resumes the accepted Pause view.
    h.release(window, KeyCode::Escape);
    h.update(Duration::ZERO);
    h.press(window, KeyCode::Escape);
    h.update(Duration::from_millis(20));
    h.release(window, KeyCode::Escape);
    assert_eq!(h.runtime().session_play_state_name(), "playing");
    assert!(h.runtime().fatal_error().is_none());
    let resume_ui = h
        .runtime()
        .adapter_status()
        .last_ui
        .clone()
        .expect("HUD UI");
    assert!(matches!(
        resume_ui.semantic,
        Some(UiScreenSemanticView::Hud(_))
    ));
    assert_eq!(resume_ui.revision, h.runtime().session_ui_revision());
    let model = h.ui_model().expect("resumed HUD model");
    assert!(model.ready);
    assert_eq!(model.screen_class, Some(UiScreenClass::Hud));
    assert_eq!(
        h.runtime().hero_position_raw(),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(h.runtime().pending_input_count(), 0);
    assert!(h.runtime().visible_error().is_none());
}

#[test]
fn poisoned_frame_or_motion_queue_latches_fatal_same_update_without_authority_change() {
    for poison_motion in [false, true] {
        let mut h = HeadlessHarness::new(DEFAULT_PROTOTYPE_SEED);
        reach_playing_hud(&mut h, PrototypeKey::Digit1);
        assert_eq!(h.runtime().queue_lengths_for_test().unwrap(), (0, 0));
        let before = h.fingerprint();
        let tick_before = h.runtime().session_tick();
        let rev_before = h.runtime().session_ui_revision();
        let carry_before = h.runtime().clock_carry_seconds();
        let hints_before = h.runtime().keyframe_hints_serviced();
        let epoch_before = h.runtime().presentation_epoch();
        if poison_motion {
            h.runtime_mut(|runtime| runtime.poison_motion_queue_for_test());
        } else {
            h.runtime_mut(|runtime| runtime.poison_frame_queue_for_test());
        }

        // One single Update must latch fatal and compute ready=false.
        h.update(Duration::ZERO);
        let fatal = h
            .runtime()
            .fatal_error()
            .cloned()
            .expect("poison latched in the same update");
        match &fatal {
            NormalRuntimeError::QueuePoisoned { queue } => {
                if poison_motion {
                    assert_eq!(*queue, "motion");
                } else {
                    assert_eq!(*queue, "sealed frame");
                }
            }
            other => panic!("expected typed queue poison, got {other:?}"),
        }
        assert_eq!(fatal.code(), "NORMAL_QUEUE_POISONED");
        assert_eq!(h.runtime().session_tick(), tick_before);
        assert_eq!(h.runtime().session_ui_revision(), rev_before);
        assert_eq!(h.runtime().clock_carry_seconds(), carry_before);
        assert_eq!(h.runtime().pending_input_count(), 0);
        assert_eq!(h.fingerprint(), before, "authority unchanged by poison");
        let model = h.ui_model().expect("same-update ui model");
        assert!(!model.ready, "ready false in the same update");
        assert!(model.title.contains("ERROR"));
        assert!(model.title.contains("NORMAL_QUEUE_POISONED"));
        assert_eq!(h.runtime().keyframe_hints_serviced(), hints_before);
        assert_eq!(h.runtime().presentation_epoch(), epoch_before);

        // Further updates remain halted without servicing presentation-only
        // keyframe hints or moving authority.
        let epoch_at_fatal = h.runtime().presentation_epoch();
        h.update(Duration::ZERO);
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().keyframe_hints_serviced(), hints_before);
        assert_eq!(h.runtime().presentation_epoch(), epoch_at_fatal);
        assert_eq!(h.fingerprint(), before);
        assert!(!h.ui_model().expect("still fatal").ready);
        assert_eq!(h.runtime().fatal_error(), Some(&fatal));
    }
}

#[test]
fn prototype_fixture_and_profile_are_honest_bounded_values() {
    assert_eq!(PROTOTYPE_LABEL, "bounded staged Normal prototype");
    assert!(PROTOTYPE_WINDOW_TITLE.contains("bounded staged Normal prototype"));
    assert_eq!(DEFAULT_PROTOTYPE_SEED, 0x00D2_0001);
    let profile = prototype_scene_profile();
    assert_eq!(profile.hero.visual, HERO_VISUAL_ID.get());
    assert_eq!(profile.hero.variant, HERO_VARIANT);
    assert_eq!(profile.fallen1.visual, FALLEN1_ACTOR_VISUAL_ID.get());
    assert_eq!(profile.fallen1.variant, NORMAL_ACTOR_VARIANT);
    let fixture = prototype_staged_fixture().expect("fixture");
    assert_eq!(fixture.opening, NormalFixtureOpening::CanonicalFirstHand);
    assert_eq!(fixture.spawns.len(), 1);
    assert_eq!(fixture.spawns[0].kind, MonsterKind::Fallen1);
    assert_eq!(
        (
            fixture.spawns[0].position.x.raw(),
            fixture.spawns[0].position.y.raw()
        ),
        (140 * FULL_DEFLECTION_RAW, 40 * FULL_DEFLECTION_RAW)
    );
}
