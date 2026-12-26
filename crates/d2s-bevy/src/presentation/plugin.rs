//! Bevy presentation plugin and display bridge systems.
//!
//! The plugin pulls at most a bounded batch of validated presentation frames
//! per `Update` from an optional [`PresentationFrameSource`] cursor, applies
//! them through [`PresentationBridge`], then reconciles presentation-only Bevy
//! entities (procedural square sprites). It does not run fixed-tick simulation,
//! read input or expose commands. Animation playheads and position
//! interpolation are presentation-side only.

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy::time::Virtual;

use super::bridge::PresentationBridge;
use super::view::{
    AnimStateView, AppearanceView, FacingView, PresentationEntityId, PresentationFrameView,
};

/// Maximum frames consumed from one cursor per `Update`.
///
/// Bounded so a misbehaving cursor cannot monopolize a presentation frame;
/// remaining frames are consumed on later updates.
pub const MAX_FRAMES_PER_UPDATE: usize = 256;

/// Read-only per-frame presentation cursor abstraction.
///
/// Integration implements this over the `d2s-client-api` validated per-tick
/// cursor (or a test adapter). The renderer pulls frames; the cursor does not
/// carry commands, authoritative input or mutable simulation state.
pub trait PresentationFrameCursor: Send + Sync {
    /// Returns the next already-validated frame, or `None` if no new frame is
    /// available yet. It must never return unvalidated frames.
    fn next_validated_frame(&mut self) -> Option<PresentationFrameView>;

    /// Optional, non-authoritative request to arrange a self-contained
    /// keyframe on a later pull. It must never mutate simulation state or
    /// increment a generation; the renderer only latches recovery locally.
    fn request_keyframe(&mut self) {}
}

/// Bevy resource holding the presentation frame cursor.
///
/// Hosts insert this resource before running the app (or before calling
/// `update` in tests). `build_app()` itself has no cursor so the static probe
/// scene renders without framing any simulation.
#[derive(Resource)]
pub struct PresentationFrameSource {
    cursor: Box<dyn PresentationFrameCursor>,
}

impl PresentationFrameSource {
    /// Wraps a concrete cursor adapter.
    pub fn new(cursor: impl PresentationFrameCursor + 'static) -> Self {
        Self {
            cursor: Box::new(cursor),
        }
    }

    /// Wraps a boxed cursor adapter.
    pub fn from_boxed(cursor: Box<dyn PresentationFrameCursor>) -> Self {
        Self { cursor }
    }

    /// Pulls the next validated presentation frame.
    pub fn next_validated_frame(&mut self) -> Option<PresentationFrameView> {
        self.cursor.next_validated_frame()
    }

    /// Requests a keyframe from the cursor without changing authority.
    pub fn request_keyframe(&mut self) {
        self.cursor.request_keyframe();
    }
}

/// Link component from a rendered Bevy entity to its stable presentation ID.
///
/// This is a presentation handle, never a simulation ID or command identity.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationEntityRef(pub PresentationEntityId);

/// Presentation-side facing data kept separate from transform semantics.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct PresentationFacing(pub FacingView);

/// Presentation-side appearance data mirrored on the procedural square.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct PresentationAppearance(pub AppearanceView);

/// Presentation-side semantic animation state and playhead.
///
/// `playhead_seconds` advances only from presentation virtual time while
/// unpaused; it never changes simulation state or animation sequence numbers.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct PresentationAnimation {
    /// Latest accepted animation state from the bridge.
    pub state: AnimStateView,
    /// Presentation-local elapsed animation time.
    pub playhead_seconds: f32,
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct PresentationMotion {
    from: Vec2,
    to: Vec2,
    elapsed_seconds: f32,
    motion_serial: u64,
    reset_serial: u64,
}

/// Ordered presentation system sets.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresentationSystems {
    /// Pull validated frames and atomically apply them to the bridge.
    ApplyFrames,
    /// Reconcile presentation Bevy entities and advance presentation timing.
    SyncRenderState,
}

/// Renderer-only Classic 2D presentation plugin.
///
/// Consumes [`PresentationBridge`] state and optional [`PresentationFrameSource`].
/// It spawns no scene of its own and never imports or mutates simulation.
/// Position interpolation and animation playheads follow Bevy's
/// `Time<Virtual>`; pausing it displays the latest accepted state without
/// advancing presentation clocks, and resuming resets interpolation so no
/// pre-pause carry remains.
#[derive(Debug, Clone, Copy, Default)]
pub struct PresentationPlugin;

impl Plugin for PresentationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PresentationBridge>()
            .init_resource::<PresentationRenderSync>()
            .configure_sets(
                Update,
                (
                    PresentationSystems::ApplyFrames,
                    PresentationSystems::SyncRenderState,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                drain_presentation_frames.in_set(PresentationSystems::ApplyFrames),
            )
            .add_systems(
                Update,
                sync_presentation_render_state.in_set(PresentationSystems::SyncRenderState),
            );
    }
}

/// Shared Classic 2D scene plugin: static probe scene plus presentation bridge.
///
/// `build_app()` is the only native/web startup composition; native and wasm
/// differ only inside `render_plugin()`. The probe scene is a static rendering
/// smoke support, not simulation.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClassicPresentationPlugin;

impl Plugin for ClassicPresentationPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(crate::CLEAR_COLOR))
            .add_plugins(PresentationPlugin)
            .add_systems(Startup, crate::spawn_probe_scene);
    }
}

#[derive(Resource, Default)]
struct PresentationRenderSync {
    mapped: BTreeMap<PresentationEntityId, Entity>,
    epoch_seen: Option<u64>,
    was_paused: bool,
}

fn drain_presentation_frames(
    mut source: Option<ResMut<PresentationFrameSource>>,
    mut bridge: ResMut<PresentationBridge>,
) {
    let Some(source) = source.as_deref_mut() else {
        return;
    };
    let mut processed = 0;
    while processed < MAX_FRAMES_PER_UPDATE {
        let Some(frame) = source.next_validated_frame() else {
            break;
        };
        let _ = bridge.apply_frame(frame);
        processed += 1;
    }
    if bridge.take_keyframe_request() {
        source.request_keyframe();
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_presentation_render_state(
    mut commands: Commands,
    bridge: Res<PresentationBridge>,
    time: Res<Time<Virtual>>,
    mut sync: ResMut<PresentationRenderSync>,
    mut rendered: Query<
        (
            &mut Transform,
            &mut Sprite,
            &mut PresentationFacing,
            &mut PresentationAppearance,
            &mut PresentationAnimation,
            &mut PresentationMotion,
        ),
        With<PresentationEntityRef>,
    >,
) {
    let current_epoch = bridge.render_epoch();
    if sync.epoch_seen != Some(current_epoch) {
        for (_, entity) in core::mem::take(&mut sync.mapped) {
            commands.entity(entity).despawn();
        }
        sync.epoch_seen = Some(current_epoch);
    }

    let stale_ids: Vec<PresentationEntityId> = sync
        .mapped
        .keys()
        .copied()
        .filter(|id| bridge.entity(*id).is_none())
        .collect();
    for id in stale_ids {
        if let Some(entity) = sync.mapped.remove(&id) {
            commands.entity(entity).despawn();
        }
    }

    let missing_ids: Vec<PresentationEntityId> = bridge
        .entities()
        .filter(|state| !sync.mapped.contains_key(&state.id()))
        .map(|state| state.id())
        .collect();
    for id in missing_ids {
        let Some(state) = bridge.entity(id) else {
            continue;
        };
        let position = state.position();
        let appearance = state.appearance();
        let target = Vec2::new(position.x, position.y);
        let entity = commands
            .spawn((
                PresentationEntityRef(id),
                sprite_for_appearance(appearance),
                Transform::from_xyz(position.x, position.y, 0.0),
                PresentationFacing(state.facing()),
                PresentationAppearance(appearance),
                PresentationAnimation {
                    state: state.animation(),
                    playhead_seconds: 0.0,
                },
                PresentationMotion {
                    from: target,
                    to: target,
                    elapsed_seconds: 0.0,
                    motion_serial: state.motion_serial,
                    reset_serial: state.reset_serial,
                },
            ))
            .id();
        sync.mapped.insert(id, entity);
    }

    let paused = time.is_paused();
    let resume_reset = sync.was_paused && !paused;
    let delta_seconds = if paused { 0.0 } else { time.delta_secs() };
    let tick_seconds = bridge
        .accepted_tick_duration()
        .map(|duration| duration.as_secs_f32())
        .unwrap_or(0.0);

    for state in bridge.entities() {
        let Some(&entity) = sync.mapped.get(&state.id()) else {
            continue;
        };
        let Ok((mut transform, mut sprite, mut facing, mut appearance, mut animation, mut motion)) =
            rendered.get_mut(entity)
        else {
            continue;
        };

        let target = Vec2::new(state.position().x, state.position().y);
        let mut restarted = false;
        if motion.reset_serial != state.reset_serial {
            motion.from = target;
            motion.to = target;
            motion.elapsed_seconds = 0.0;
            motion.reset_serial = state.reset_serial;
            motion.motion_serial = state.motion_serial;
            restarted = true;
        } else if motion.motion_serial != state.motion_serial {
            motion.from = motion.to;
            motion.to = target;
            motion.elapsed_seconds = 0.0;
            motion.motion_serial = state.motion_serial;
            restarted = true;
        }

        if paused || resume_reset {
            motion.from = motion.to;
            motion.elapsed_seconds = 0.0;
        } else if !restarted {
            motion.elapsed_seconds =
                (motion.elapsed_seconds + delta_seconds).clamp(0.0, tick_seconds.max(0.0));
        }

        let alpha = if tick_seconds > 0.0 {
            (motion.elapsed_seconds / tick_seconds).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let display = if alpha <= 0.0 {
            motion.from
        } else if alpha >= 1.0 {
            motion.to
        } else {
            motion.from.lerp(motion.to, alpha)
        };
        transform.translation.x = display.x;
        transform.translation.y = display.y;
        transform.translation.z = 0.0;

        let view_appearance = state.appearance();
        sprite.color = color_for_appearance(view_appearance);
        sprite.custom_size = Some(Vec2::new(view_appearance.size[0], view_appearance.size[1]));
        facing.0 = state.facing();
        appearance.0 = view_appearance;

        let sequence_changed = animation.state.sequence != state.animation().sequence;
        if sequence_changed {
            animation.playhead_seconds = 0.0;
        }
        animation.state = state.animation();
        if !paused && !sequence_changed && !resume_reset {
            animation.playhead_seconds += delta_seconds;
        }
    }

    sync.was_paused = paused;
}

fn color_for_appearance(appearance: AppearanceView) -> Color {
    Color::srgb(
        appearance.color_srgb[0],
        appearance.color_srgb[1],
        appearance.color_srgb[2],
    )
}

fn sprite_for_appearance(appearance: AppearanceView) -> Sprite {
    Sprite::from_color(
        color_for_appearance(appearance),
        Vec2::new(appearance.size[0], appearance.size[1]),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::presentation::bridge::FrameRejection;
    use crate::presentation::view::{
        AnimSemanticView, AppearanceView, CosmeticEventView, DeltaView, EntityUpdateView,
        GenerationId, KeyframeView, PositionView, PresentationEntityView, SessionId, SnapshotId,
        Tick, UiSnapshotView,
    };

    const TICK_DURATION: Duration = Duration::from_millis(20);
    const RENDER_STEP: Duration = Duration::from_millis(10);

    struct QueueCursor {
        frames: Arc<Mutex<VecDeque<PresentationFrameView>>>,
        requests: Arc<AtomicUsize>,
    }

    impl PresentationFrameCursor for QueueCursor {
        fn next_validated_frame(&mut self) -> Option<PresentationFrameView> {
            self.frames.lock().unwrap().pop_front()
        }

        fn request_keyframe(&mut self) {
            self.requests.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Harness {
        app: App,
        frames: Arc<Mutex<VecDeque<PresentationFrameView>>>,
        requests: Arc<AtomicUsize>,
    }

    impl Harness {
        fn new() -> Self {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(RENDER_STEP));
            app.add_plugins(PresentationPlugin);
            let frames = Arc::new(Mutex::new(VecDeque::new()));
            let requests = Arc::new(AtomicUsize::new(0));
            app.insert_resource(PresentationFrameSource::new(QueueCursor {
                frames: frames.clone(),
                requests: requests.clone(),
            }));
            Self {
                app,
                frames,
                requests,
            }
        }

        fn push(&self, frame: PresentationFrameView) {
            self.frames.lock().unwrap().push_back(frame);
        }

        fn update(&mut self) {
            self.app.update();
        }

        fn bridge(&self) -> &PresentationBridge {
            self.app.world().resource::<PresentationBridge>()
        }

        fn rendered(&mut self) -> BTreeMap<PresentationEntityId, RenderedSnapshot> {
            let world = self.app.world_mut();
            let mut query = world.query::<(
                Entity,
                &PresentationEntityRef,
                &Transform,
                &Sprite,
                &PresentationAppearance,
                &PresentationFacing,
                &PresentationAnimation,
            )>();
            query
                .iter(world)
                .map(
                    |(entity, link, transform, sprite, appearance, facing, animation)| {
                        (
                            link.0,
                            RenderedSnapshot {
                                entity,
                                x: transform.translation.x,
                                y: transform.translation.y,
                                color: sprite.color,
                                custom_size: sprite.custom_size,
                                appearance: *appearance,
                                facing: *facing,
                                animation: animation.clone(),
                            },
                        )
                    },
                )
                .collect()
        }

        fn entity_exists(&self, entity: Entity) -> bool {
            self.app.world().get_entity(entity).is_ok()
        }
    }

    #[derive(Debug, Clone)]
    struct RenderedSnapshot {
        entity: Entity,
        x: f32,
        y: f32,
        color: Color,
        custom_size: Option<Vec2>,
        appearance: PresentationAppearance,
        facing: PresentationFacing,
        animation: PresentationAnimation,
    }

    fn snapshot(session: u64, generation: u32, seq: u64) -> SnapshotId {
        SnapshotId::new(SessionId(session), GenerationId(generation), seq)
    }

    fn id(slot: u32, generation: u32) -> PresentationEntityId {
        PresentationEntityId {
            slot,
            generation: GenerationId(generation),
        }
    }

    fn red_appearance() -> AppearanceView {
        AppearanceView::placeholder(1, [0.8, 0.1, 0.1], [10.0, 10.0])
    }

    fn blue_appearance() -> AppearanceView {
        AppearanceView::placeholder(2, [0.1, 0.2, 0.9], [20.0, 20.0])
    }

    fn green_appearance() -> AppearanceView {
        AppearanceView::placeholder(3, [0.1, 0.8, 0.2], [6.0, 6.0])
    }

    fn entity(
        slot: u32,
        generation: u32,
        x: f32,
        y: f32,
        appearance: AppearanceView,
        anim: AnimStateView,
    ) -> PresentationEntityView {
        PresentationEntityView::new(
            id(slot, generation),
            PositionView::new(x, y),
            anim,
            appearance,
        )
        .with_facing(FacingView::new(1.0, 0.0))
    }

    fn keyframe_frame(
        snap: SnapshotId,
        digest: u8,
        entities: Vec<PresentationEntityView>,
        ui: UiSnapshotView,
    ) -> PresentationFrameView {
        PresentationFrameView::keyframe(
            snap,
            Tick(snap.seq),
            TICK_DURATION,
            [digest; 32],
            KeyframeView::new(entities, ui),
        )
    }

    fn delta_frame(
        snap: SnapshotId,
        base: SnapshotId,
        digest: u8,
        delta: DeltaView,
    ) -> PresentationFrameView {
        PresentationFrameView::delta(
            snap,
            base,
            Tick(snap.seq),
            TICK_DURATION,
            [digest; 32],
            delta,
        )
    }

    #[test]
    fn plugin_spawns_motion_retire_and_recovery_are_render_only() {
        let mut harness = Harness::new();
        let snap1 = snapshot(1, 0, 1);
        harness.push(keyframe_frame(
            snap1,
            1,
            vec![
                entity(1, 0, 0.0, 0.0, red_appearance(), AnimStateView::idle(1)),
                entity(2, 0, 5.0, 5.0, blue_appearance(), AnimStateView::idle(1)),
            ],
            UiSnapshotView::screen(1, 10),
        ));
        harness.update();
        let initial = harness.rendered();
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[&id(1, 0)].x, 0.0);
        assert_eq!(initial[&id(1, 0)].color, Color::srgb(0.8, 0.1, 0.1));
        assert_eq!(initial[&id(1, 0)].custom_size, Some(Vec2::new(10.0, 10.0)));
        assert_eq!(initial[&id(1, 0)].appearance.0, red_appearance());
        assert_eq!(
            initial[&id(1, 0)].facing,
            PresentationFacing(FacingView::new(1.0, 0.0))
        );
        assert_eq!(initial[&id(2, 0)].x, 5.0);
        let entity_a = initial[&id(1, 0)].entity;
        let entity_b = initial[&id(2, 0)].entity;
        assert!(harness.entity_exists(entity_a));
        assert!(harness.entity_exists(entity_b));
        assert_eq!(harness.bridge().entity_count(), 2);
        assert_eq!(harness.requests.load(Ordering::SeqCst), 0);

        // Motion-only update preserves the Bevy object and static appearance.
        let snap2 = snapshot(1, 0, 2);
        harness.push(delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                spawns: vec![entity(
                    3,
                    0,
                    1.0,
                    2.0,
                    green_appearance(),
                    AnimStateView::idle(1),
                )],
                updates: vec![
                    EntityUpdateView::new(id(1, 0)).with_position(PositionView::new(10.0, 0.0)),
                ],
                retired: vec![id(2, 0)],
                cosmetic_events: vec![CosmeticEventView(1), CosmeticEventView(2)],
                ui: Some(UiSnapshotView::screen(2, 11)),
            },
        ));
        harness.update();
        let after_delta = harness.rendered();
        assert_eq!(after_delta.len(), 2);
        assert_eq!(after_delta[&id(1, 0)].entity, entity_a);
        assert!(!harness.entity_exists(entity_b));
        assert_eq!(after_delta[&id(1, 0)].color, Color::srgb(0.8, 0.1, 0.1));
        assert_eq!(
            after_delta[&id(1, 0)].custom_size,
            Some(Vec2::new(10.0, 10.0))
        );
        assert_eq!(after_delta[&id(1, 0)].appearance.0, red_appearance());
        assert_eq!(after_delta[&id(3, 0)].appearance.0, green_appearance());
        // Newly accepted motion starts at the previous target and snaps later.
        assert_eq!(after_delta[&id(1, 0)].x, 0.0);
        assert_eq!(after_delta[&id(3, 0)].x, 1.0);
        assert_eq!(harness.bridge().ui(), &UiSnapshotView::screen(2, 11));
        assert_eq!(
            harness.bridge().last_cosmetic_events(),
            &[CosmeticEventView(1), CosmeticEventView(2)]
        );
        let entity_c = after_delta[&id(3, 0)].entity;

        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 5.0);
        harness.update();
        let settled = harness.rendered();
        assert_eq!(settled[&id(1, 0)].x, 10.0);

        // Invalid delta is rejected wholesale; rendered handles/state do not change.
        let before_reject = harness.rendered();
        let before_ui = harness.bridge().ui().clone();
        harness.push(delta_frame(
            snapshot(1, 0, 3),
            snap2,
            4,
            DeltaView {
                spawns: vec![entity(
                    7,
                    0,
                    99.0,
                    99.0,
                    blue_appearance(),
                    AnimStateView::idle(1),
                )],
                updates: vec![
                    EntityUpdateView::new(id(1, 0)).with_position(PositionView::new(50.0, 50.0)),
                ],
                retired: vec![id(99, 0)],
                ..DeltaView::empty()
            },
        ));
        harness.update();
        assert!(harness.bridge().needs_keyframe());
        assert_eq!(
            harness.bridge().last_rejection(),
            Some(&FrameRejection::MissingEntity { id: id(99, 0) })
        );
        assert_eq!(harness.requests.load(Ordering::SeqCst), 1);
        assert_eq!(harness.bridge().ui(), &before_ui);
        let after_reject = harness.rendered();
        assert_eq!(after_reject.len(), before_reject.len());
        for (entity_id, before) in &before_reject {
            let after = &after_reject[entity_id];
            assert_eq!(after.entity, before.entity);
            assert_eq!(after.x, before.x);
            assert_eq!(after.y, before.y);
            assert_eq!(after.color, before.color);
        }

        // Session/generation reset via keyframe drops mapped objects and caches.
        let epoch_before = harness.bridge().render_epoch();
        let snap3 = snapshot(2, 1, 1);
        harness.push(keyframe_frame(
            snap3,
            5,
            vec![entity(
                1,
                1,
                7.0,
                7.0,
                blue_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::none(),
        ));
        harness.update();
        assert_eq!(harness.bridge().render_epoch(), epoch_before + 1);
        assert!(!harness.bridge().needs_keyframe());
        assert_eq!(harness.bridge().accepted_snapshot(), Some(snap3));
        let recovered = harness.rendered();
        assert_eq!(recovered.len(), 1);
        assert!(recovered.contains_key(&id(1, 1)));
        assert!(!harness.entity_exists(entity_a));
        assert!(!harness.entity_exists(entity_c));
        assert_eq!(recovered[&id(1, 1)].x, 7.0);
        assert_eq!(recovered[&id(1, 1)].y, 7.0);
        assert_eq!(recovered[&id(1, 1)].color, Color::srgb(0.1, 0.2, 0.9));
        assert_eq!(harness.bridge().ui(), &UiSnapshotView::none());
        let recovered_entity = recovered[&id(1, 1)].entity;

        // Idempotent replay of the accepted keyframe keeps the same handle/epoch.
        let epoch_after = harness.bridge().render_epoch();
        harness.push(keyframe_frame(
            snap3,
            5,
            vec![entity(
                1,
                1,
                7.0,
                7.0,
                blue_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::none(),
        ));
        harness.update();
        assert_eq!(harness.bridge().render_epoch(), epoch_after);
        assert_eq!(harness.rendered()[&id(1, 1)].entity, recovered_entity);
    }

    #[test]
    fn slot_replacement_allocates_fresh_identity_and_object() {
        let mut harness = Harness::new();
        let snap1 = snapshot(1, 0, 1);
        harness.push(keyframe_frame(
            snap1,
            1,
            vec![entity(
                1,
                0,
                0.0,
                0.0,
                red_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::none(),
        ));
        harness.update();
        let old_entity = harness.rendered()[&id(1, 0)].entity;

        let snap2 = snapshot(1, 0, 2);
        harness.push(delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                spawns: vec![entity(
                    2,
                    0,
                    0.0,
                    0.0,
                    red_appearance(),
                    AnimStateView::idle(1),
                )],
                retired: vec![id(1, 0)],
                ..DeltaView::empty()
            },
        ));
        harness.update();
        let rendered = harness.rendered();
        assert_eq!(rendered.len(), 1);
        assert!(rendered.contains_key(&id(2, 0)));
        assert!(!rendered.contains_key(&id(1, 0)));
        assert!(!harness.entity_exists(old_entity));
        assert_ne!(rendered[&id(2, 0)].entity, old_entity);
    }

    #[test]
    fn identical_frame_is_idempotent_and_delta_ui_replaces_without_interpolation() {
        let mut harness = Harness::new();
        let snap1 = snapshot(1, 0, 1);
        let keyframe = keyframe_frame(
            snap1,
            1,
            vec![entity(
                1,
                0,
                0.0,
                0.0,
                red_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::screen(1, 1),
        );
        harness.push(keyframe.clone());
        harness.update();
        let entity = harness.rendered()[&id(1, 0)].entity;
        let accepted = harness.bridge().accepted_frame_count();
        harness.push(keyframe);
        harness.update();
        assert_eq!(harness.bridge().accepted_frame_count(), accepted);
        assert_eq!(harness.rendered()[&id(1, 0)].entity, entity);

        let snap2 = snapshot(1, 0, 2);
        harness.push(delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                ui: Some(UiSnapshotView::screen(2, 2)),
                ..DeltaView::empty()
            },
        ));
        harness.update();
        assert_eq!(harness.bridge().ui(), &UiSnapshotView::screen(2, 2));
        // UI is complete state replacement, never interpolated state.
        harness.update();
        assert_eq!(harness.bridge().ui(), &UiSnapshotView::screen(2, 2));
    }

    #[test]
    fn animation_sequence_change_resets_interpolation_and_playhead() {
        let mut harness = Harness::new();
        let snap1 = snapshot(1, 0, 1);
        harness.push(keyframe_frame(
            snap1,
            1,
            vec![entity(
                1,
                0,
                0.0,
                0.0,
                red_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::none(),
        ));
        harness.update();
        let snap2 = snapshot(1, 0, 2);
        harness.push(delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id(1, 0))
                        .with_position(PositionView::new(20.0, 0.0))
                        .with_animation(AnimStateView::idle(1)),
                ],
                ..DeltaView::empty()
            },
        ));
        harness.update();
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 10.0);

        let snap3 = snapshot(1, 0, 3);
        harness.push(delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id(1, 0))
                        .with_position(PositionView::new(30.0, 0.0))
                        .with_animation(AnimStateView {
                            semantic: AnimSemanticView::Move,
                            variant: 1,
                            sequence: 2,
                            elapsed_ticks: 0,
                            duration_ticks: None,
                        }),
                ],
                ..DeltaView::empty()
            },
        ));
        harness.update();
        let rendered = harness.rendered();
        assert_eq!(rendered[&id(1, 0)].x, 30.0);
        assert_eq!(rendered[&id(1, 0)].animation.state.sequence, 2);
        assert_eq!(rendered[&id(1, 0)].animation.playhead_seconds, 0.0);
    }

    #[test]
    fn timing_pause_resets_interpolation_without_stale_carry() {
        let mut harness = Harness::new();
        let snap1 = snapshot(1, 0, 1);
        harness.push(keyframe_frame(
            snap1,
            1,
            vec![entity(
                1,
                0,
                0.0,
                0.0,
                red_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::none(),
        ));
        harness.update();
        let snap2 = snapshot(1, 0, 2);
        harness.push(delta_frame(
            snap2,
            snap1,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id(1, 0)).with_position(PositionView::new(20.0, 0.0)),
                ],
                ..DeltaView::empty()
            },
        ));
        harness.update();
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 10.0);
        let playhead_before_pause = harness.rendered()[&id(1, 0)].animation.playhead_seconds;

        // Paused presentation shows the latest accepted state and stops clocks.
        harness
            .app
            .world_mut()
            .resource_mut::<Time<Virtual>>()
            .pause();
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 20.0);
        let playhead_paused = harness.rendered()[&id(1, 0)].animation.playhead_seconds;
        assert_eq!(playhead_paused, playhead_before_pause);
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 20.0);
        assert_eq!(
            harness.rendered()[&id(1, 0)].animation.playhead_seconds,
            playhead_paused
        );

        // Resume resets interpolation and snaps to accepted state; no old carry.
        harness
            .app
            .world_mut()
            .resource_mut::<Time<Virtual>>()
            .unpause();
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 20.0);
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 20.0);

        // New motion after resume interpolates from the accepted state.
        let snap3 = snapshot(1, 0, 3);
        harness.push(delta_frame(
            snap3,
            snap2,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id(1, 0)).with_position(PositionView::new(40.0, 0.0)),
                ],
                ..DeltaView::empty()
            },
        ));
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 20.0);
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 30.0);
        harness.update();
        assert_eq!(harness.rendered()[&id(1, 0)].x, 40.0);
    }

    #[test]
    fn drained_frames_are_bounded_per_update() {
        let mut harness = Harness::new();
        let first = snapshot(1, 0, 1);
        harness.push(keyframe_frame(
            first,
            1,
            vec![entity(
                1,
                0,
                0.0,
                0.0,
                red_appearance(),
                AnimStateView::idle(1),
            )],
            UiSnapshotView::none(),
        ));
        for seq in 2..=(MAX_FRAMES_PER_UPDATE as u64 + 5) {
            harness.push(delta_frame(
                snapshot(1, 0, seq),
                snapshot(1, 0, seq - 1),
                1,
                DeltaView::empty(),
            ));
        }
        harness.update();
        assert_eq!(
            harness.bridge().accepted_snapshot(),
            Some(snapshot(1, 0, MAX_FRAMES_PER_UPDATE as u64))
        );
        harness.update();
        assert_eq!(
            harness.bridge().accepted_snapshot(),
            Some(snapshot(1, 0, MAX_FRAMES_PER_UPDATE as u64 + 5))
        );
    }
}
