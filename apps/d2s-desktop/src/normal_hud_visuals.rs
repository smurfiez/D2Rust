//! Native presentation wiring for the approved bounded Classic HUD.
//!
//! The logic-owned runtime adapter produces every accepted semantic frame.
//! These systems only order that frame into the bounded HUD inbox, clear the
//! HUD after a typed presentation failure, and propagate the foundation's
//! latched error. They never inspect game state, synthesize frame data, create
//! a camera, or maintain a second readiness policy.

use bevy::prelude::*;
use d2s_bevy::classic::hud::{
    ClassicHudInbox, ClassicHudRuntime, ClassicHudSystems, clear_classic_hud,
};
use d2s_bevy::{ClassicLiveRuntimeStatus, ClassicLiveSceneSystems};

use crate::normal_app::NormalRuntimeSystems;
use crate::normal_runtime::{NormalRuntime, NormalRuntimeError};

/// Ordered native HUD presentation stages around the approved foundation.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NormalHudSystems {
    /// Convert the runtime's exact accepted live snapshot into a bounded inbox
    /// entry. The runtime adapter owns mapping, identity and deduplication.
    Publish,
    /// Observe the result after the foundation drains/applies that entry and
    /// clear stale paint after any typed foundation rejection.
    Observe,
}

pub(crate) fn install_normal_hud_graphics(app: &mut App) {
    app.configure_sets(
        Update,
        NormalHudSystems::Publish
            .after(ClassicLiveSceneSystems::SyncRenderState)
            .after(ClassicHudSystems::SyncAnchor)
            .before(ClassicHudSystems::ApplyFrames),
    );
    app.configure_sets(
        Update,
        NormalHudSystems::Observe
            .after(ClassicHudSystems::ApplyFrames)
            .before(NormalRuntimeSystems::Ui),
    );
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Ui.after(NormalHudSystems::Observe),
    );
    app.add_systems(
        Update,
        publish_accepted_classic_hud.in_set(NormalHudSystems::Publish),
    );
    app.add_systems(
        Update,
        observe_applied_classic_hud.in_set(NormalHudSystems::Observe),
    );
}

/// Publish only the frame admitted by the logic-owned accepted-presenter seam.
/// The getter already proves exact live/adapter identity and deduplicates
/// against the actually installed HUD plan; the graphics layer does not
/// re-map status or poll the controller.
fn publish_accepted_classic_hud(world: &mut World) {
    let clear = world.resource_scope(|world, mut runtime: Mut<NormalRuntime>| {
        let outcome = {
            let live = world.resource::<ClassicLiveRuntimeStatus>();
            let hud = world.resource::<ClassicHudRuntime>();
            runtime.classic_hud_frame_for_accepted(live, hud)
        };
        if let Ok(Some(frame)) = outcome {
            let snapshot = frame.meta().snapshot();
            let push = world.resource_mut::<ClassicHudInbox>().push(frame);
            if let Err(error) = push {
                runtime.latch_classic_hud_error(NormalRuntimeError::Hud {
                    detail: format!(
                        "bounded inbox rejected accepted snapshot {snapshot:?}: {error}"
                    ),
                });
            }
        }
        // `Ok(None)` also covers a live-renderer or adapter fatal with no new
        // HUD frame. Observe those existing typed latches here, before window
        // status runs, so a previously installed HUD cannot remain painted
        // under the fatal title. This is read-only: the renderer/adapter and
        // NormalRuntime observers retain ownership of the actual errors.
        runtime.classic_hud_presentation_faulted(world.resource::<ClassicLiveRuntimeStatus>())
    });
    if clear {
        clear_classic_hud_after_failure(world);
    }
}

/// Preserve the typed foundation fault in `NormalRuntime`, then clear any
/// rejected/stale HUD paint. The fatal fault remains latched even though the
/// foundation's recoverable per-frame error text is cleared.
fn observe_applied_classic_hud(world: &mut World) {
    let has_error = world.resource::<ClassicHudRuntime>().last_error().is_some();
    world.resource_scope(|world, mut runtime: Mut<NormalRuntime>| {
        runtime.observe_classic_hud(world.resource::<ClassicHudRuntime>());
    });
    if has_error {
        clear_classic_hud_after_failure(world);
    }
}

fn clear_classic_hud_after_failure(world: &mut World) {
    if let Err(error) = clear_classic_hud(world) {
        world
            .resource_mut::<NormalRuntime>()
            .latch_classic_hud_error(NormalRuntimeError::HudRuntime {
                detail: format!("failed to clear rejected Classic HUD: {error}"),
            });
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use bevy::asset::AssetId;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::prelude::{
        App, Entity, GlobalTransform, Image, Res, Resource, Transform, Update, With,
    };
    use bevy::time::TimeUpdateStrategy;
    use d2s_bevy::classic::hud::{
        ClassicHudInbox, ClassicHudMarker, ClassicHudOverlayAnchor, ClassicHudRoot,
        ClassicHudRuntime, ClassicHudScreenKind, ClassicHudSpriteInfo, ClassicHudSystems,
        classic_hud_world_translation,
    };
    use d2s_bevy::{
        ClassicLiveActorVisual, ClassicLiveRuntimeStatus, ClassicLiveSceneProfile,
        ClientAdapterError,
    };
    use d2s_classic_assets::ui::ClassicUiAssetId;
    use d2s_client_api::PublishedFrame;
    use d2s_content::normal_runtime::normal_static_content;
    use d2s_host::{NORMAL_ACTOR_VARIANT, NormalSession, ZOMBIE1_ACTOR_VISUAL_ID};
    use d2s_sim::SessionId;
    use d2s_sim::game::{NormalGameInit, NormalStagedFixture};
    use d2s_sim::monster::{MonsterId, MonsterKind};
    use d2s_sim::normal_world::StagedSpawnRequest;
    use d2s_sim::projection::{WorldFacing, WorldPosition};

    use super::super::{
        PreparedNormalRuntime, PreparedNormalStartup, build_normal_app_with_optional_hud,
        prepare_normal_startup,
    };
    use crate::normal_runtime::{
        DEFAULT_PROTOTYPE_SEED, NormalRuntime, NormalRuntimeError, PrototypeKey,
        prototype_scene_profile, prototype_staged_fixture,
    };

    #[derive(Resource)]
    struct ApplyHudFrames(bool);

    fn real_pack_paths() -> Option<(PathBuf, PathBuf)> {
        let root = PathBuf::from(std::env::var_os("D2S_CLASSIC_ASSETS_ROOT")?);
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

    fn real_prepared_startup() -> Option<PreparedNormalStartup> {
        let (root, provenance) = real_pack_paths()?;
        Some(
            prepare_normal_startup(&root, &provenance, DEFAULT_PROTOTYPE_SEED)
                .expect("real pack and provenance validate"),
        )
    }

    fn real_hud_app(startup: PreparedNormalStartup, profile: ClassicLiveSceneProfile) -> App {
        let PreparedNormalRuntime {
            runtime,
            hud_assets,
        } = startup.runtime;
        let mut app = build_normal_app_with_optional_hud(
            runtime,
            startup.prepared,
            profile,
            true,
            Some(hud_assets),
        )
        .expect("headless app uses the real public HUD connector");
        app.add_plugins(bevy::transform::TransformPlugin);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app
    }

    fn default_real_hud_app() -> Option<App> {
        let startup = real_prepared_startup()?;
        Some(real_hud_app(startup, prototype_scene_profile()))
    }

    fn update(app: &mut App, duration: Duration) {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(duration));
        app.update();
    }

    fn tick_duration() -> Duration {
        Duration::from_nanos(33_333_334)
    }

    fn hud_entity_counts(app: &mut App) -> (usize, usize, usize) {
        let world = app.world_mut();
        let roots = world
            .query_filtered::<Entity, With<ClassicHudRoot>>()
            .iter(world)
            .count();
        let sprites = world
            .query_filtered::<Entity, With<ClassicHudSpriteInfo>>()
            .iter(world)
            .count();
        let markers = world
            .query_filtered::<Entity, With<ClassicHudMarker>>()
            .iter(world)
            .count();
        (roots, sprites, markers)
    }

    fn assert_no_hud_paint(app: &mut App) {
        assert_eq!(
            hud_entity_counts(app),
            (0, 0, 0),
            "fatal presentation state must not leave stale HUD entities"
        );
        let world = app.world_mut();
        let hud = world.resource::<ClassicHudRuntime>();
        assert!(hud.current_plan().is_none(), "no stale applied HUD plan");
        assert!(hud.root_entity().is_none());
        assert!(hud.sprite_entities().is_empty());
        let runtime = world.resource::<NormalRuntime>();
        assert_eq!(runtime.classic_hud_installed_snapshot(hud), None);
    }

    fn cached_page_handles(app: &App) -> Vec<(ClassicUiAssetId, AssetId<Image>)> {
        let hud = app.world().resource::<ClassicHudRuntime>();
        let pages = hud.page_assets().expect("real HUD pages installed");
        assert_eq!(pages.len(), ClassicUiAssetId::ALL.len());
        ClassicUiAssetId::ALL
            .iter()
            .map(|id| (*id, pages.image(*id).expect("cached page handle").id()))
            .collect()
    }

    fn assert_cached_pages_intact(app: &App, expected: &[(ClassicUiAssetId, AssetId<Image>)]) {
        let world = app.world();
        let hud = world.resource::<ClassicHudRuntime>();
        let pages = hud.page_assets().expect("cached proof pack retained");
        let images = world.resource::<bevy::prelude::Assets<Image>>();
        assert_eq!(pages.len(), expected.len());
        for (id, image) in expected {
            assert_eq!(pages.image(*id).map(|handle| handle.id()), Some(*image));
            assert!(
                images.get(*image).is_some(),
                "cached source page {id:?} remains alive"
            );
        }
    }

    fn assert_ready_paint_propagated(app: &mut App) {
        let model = app
            .world()
            .resource::<NormalRuntime>()
            .last_ui_model()
            .cloned()
            .expect("public connector emitted UI status");
        assert!(model.ready, "READY requires the installed public HUD");
        assert!(model.hud_ready);
        assert!(!model.hud_pending);
        let (roots, sprites, markers) = hud_entity_counts(app);
        assert_eq!(roots, 1);
        assert!(sprites > 0);
        assert!(markers > sprites);

        let anchor = *app.world().resource::<ClassicHudOverlayAnchor>();
        let world = app.world_mut();
        let mut query = world.query::<(&ClassicHudSpriteInfo, &Transform, &GlobalTransform)>();
        for (info, local, global) in query.iter(world) {
            let expected = classic_hud_world_translation(anchor, info.paint.rect, info.paint.z)
                .expect("valid HUD paint translation");
            let actual = global.translation().to_array();
            assert_eq!(
                actual, expected,
                "propagated transform for {:?}",
                info.paint.part
            );
            assert!(local.translation.is_finite());
        }
    }

    fn press_key(app: &mut App, key: PrototypeKey) {
        let mut runtime = app.world_mut().resource_mut::<NormalRuntime>();
        runtime
            .handle_key_event(key, true)
            .expect("typed key press accepted");
        runtime
            .handle_key_event(key, false)
            .expect("typed key release accepted");
    }

    fn foreign_session_keyframe() -> Arc<PublishedFrame> {
        let content = normal_static_content().expect("verified Normal content");
        let mut session = NormalSession::new_staged(
            NormalGameInit::fresh_start(
                DEFAULT_PROTOTYPE_SEED,
                SessionId::new(2).expect("foreign session id"),
            ),
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
            prototype_staged_fixture().expect("foreign fixture"),
        )
        .expect("real second-session producer");
        session
            .enable_bounded_combat_status_presentation()
            .expect("foreign producer supports bounded status");
        session
            .advance_window(0.0)
            .expect("foreign keyframe window")
            .presentation
            .expect("real sealed foreign keyframe")
            .frame()
            .clone()
    }

    #[test]
    fn real_pack_connector_pending_pause_adapter_fault_and_repeated_clear() {
        let Some(mut app) = default_real_hud_app() else {
            eprintln!("skipped real-pack connector fault regression: assets are not configured");
            return;
        };
        app.insert_resource(ApplyHudFrames(false));
        app.configure_sets(
            Update,
            ClassicHudSystems::ApplyFrames.run_if(|gate: Res<ApplyHudFrames>| gate.0),
        );

        // The actual Normal producer/adapter/live scene accept tick 0 and the
        // public connector publishes a real HUD frame, but the real foundation
        // is temporarily gated. Status must expose pending, never readiness.
        update(&mut app, Duration::ZERO);
        assert_eq!(app.world().resource::<ClassicHudInbox>().len(), 1);
        assert!(
            app.world()
                .resource::<ClassicHudRuntime>()
                .current_plan()
                .is_none()
        );
        let pending = app
            .world()
            .resource::<NormalRuntime>()
            .last_ui_model()
            .cloned()
            .expect("pending UI model");
        assert!(!pending.ready);
        assert!(!pending.hud_ready);
        assert!(pending.hud_pending);
        assert_eq!(hud_entity_counts(&mut app), (0, 0, 0));

        // Un-gating the actual ClassicHudPlugin installs that accepted frame;
        // TransformPlugin then propagates the exact camera-relative paint.
        app.world_mut().resource_mut::<ApplyHudFrames>().0 = true;
        update(&mut app, Duration::ZERO);
        assert_eq!(app.world().resource::<ClassicHudInbox>().len(), 0);
        assert_ready_paint_propagated(&mut app);
        let cached_pages = cached_page_handles(&app);
        let apply_count = app.world().resource::<ClassicHudRuntime>().apply_count();
        for _ in 0..2 {
            update(&mut app, Duration::ZERO);
            assert_ready_paint_propagated(&mut app);
            assert_eq!(
                app.world().resource::<ClassicHudRuntime>().apply_count(),
                apply_count
            );
        }

        // Pause is a valid explicit empty HUD, not a renderer fault. Resume
        // reinstalls a real newer accepted frame using the retained page set.
        press_key(&mut app, PrototypeKey::Escape);
        update(&mut app, Duration::ZERO);
        assert_eq!(hud_entity_counts(&mut app), (0, 0, 0));
        let paused = app
            .world()
            .resource::<NormalRuntime>()
            .last_ui_model()
            .cloned()
            .expect("paused UI model");
        assert!(paused.ready);
        assert!(paused.hud_ready);
        assert!(!paused.hud_pending);
        assert_eq!(
            app.world()
                .resource::<ClassicHudRuntime>()
                .current_plan()
                .map(|plan| plan.screen),
            Some(ClassicHudScreenKind::PausedEmpty)
        );
        assert_cached_pages_intact(&app, &cached_pages);
        press_key(&mut app, PrototypeKey::Escape);
        update(&mut app, Duration::ZERO);
        assert_ready_paint_propagated(&mut app);
        assert_cached_pages_intact(&app, &cached_pages);

        // A real sealed keyframe from session 2 now reaches the already-bound
        // session-1 adapter. It is rejected before the live scene can accept a
        // new frame, so the HUD getter takes Ok(None): the exact stale-paint
        // timing from the finding, with no direct error/flag manipulation.
        let foreign = foreign_session_keyframe();
        let (tick_before, revision_before, queued_before) = {
            let runtime = app.world().resource::<NormalRuntime>();
            (
                runtime.session_tick(),
                runtime.session_ui_revision(),
                runtime.frames_queued_total(),
            )
        };
        app.world()
            .resource::<NormalRuntime>()
            .push_sealed_frame_for_hud_fault_test(foreign);
        update(&mut app, Duration::ZERO);

        let adapter_error = app
            .world()
            .resource::<NormalRuntime>()
            .adapter_status()
            .latch_error
            .expect("actual adapter latch");
        assert!(matches!(adapter_error, ClientAdapterError::Cursor(_)));
        assert!(
            !app.world()
                .resource::<ClassicLiveRuntimeStatus>()
                .is_error(),
            "adapter rejection is distinct from a renderer failure"
        );
        assert_eq!(
            app.world().resource::<NormalRuntime>().fatal_error(),
            Some(&NormalRuntimeError::Adapter(adapter_error.clone())),
            "the typed adapter fatal is preserved"
        );
        let model = app
            .world()
            .resource::<NormalRuntime>()
            .last_ui_model()
            .cloned()
            .expect("adapter-error UI model");
        assert!(!model.ready);
        assert!(!model.hud_ready);
        assert!(!model.hud_pending);
        assert!(model.title.contains("NORMAL_ADAPTER_ERROR"));
        assert_no_hud_paint(&mut app);
        assert_cached_pages_intact(&app, &cached_pages);
        let apply_count = app.world().resource::<ClassicHudRuntime>().apply_count();

        for _ in 0..4 {
            update(&mut app, Duration::ZERO);
            let runtime = app.world().resource::<NormalRuntime>();
            assert_eq!(runtime.session_tick(), tick_before);
            assert_eq!(runtime.session_ui_revision(), revision_before);
            assert_eq!(runtime.frames_queued_total(), queued_before);
            assert_eq!(
                runtime.fatal_error(),
                Some(&NormalRuntimeError::Adapter(adapter_error.clone()))
            );
            assert!(
                !runtime
                    .last_ui_model()
                    .expect("persistent error model")
                    .ready
            );
            assert!(
                !runtime
                    .last_ui_model()
                    .expect("persistent error model")
                    .hud_pending
            );
            assert_eq!(
                app.world().resource::<ClassicHudRuntime>().apply_count(),
                apply_count
            );
            assert_no_hud_paint(&mut app);
            assert_cached_pages_intact(&app, &cached_pages);
        }
    }

    #[test]
    fn real_pack_installed_hud_clears_on_later_renderer_fault() {
        let Some(startup) = real_prepared_startup() else {
            eprintln!("skipped real-pack renderer fault regression: assets are not configured");
            return;
        };
        let spawn = StagedSpawnRequest::new(
            MonsterId::new(1),
            MonsterKind::Zombie1,
            WorldPosition::from_units(0, 25).expect("melee-contact fixture"),
            WorldFacing::NORTH,
        );
        let fixture = NormalStagedFixture::canonical_first_hand(vec![spawn]);
        let runtime = NormalRuntime::new_with_fixture_for_test(DEFAULT_PROTOTYPE_SEED, fixture)
            .expect("Zombie renderer-fault runtime");
        let profile = ClassicLiveSceneProfile {
            hero: prototype_scene_profile().hero,
            fallen1: ClassicLiveActorVisual {
                visual: ZOMBIE1_ACTOR_VISUAL_ID.get(),
                variant: NORMAL_ACTOR_VARIANT,
            },
        };
        let mut startup = startup;
        startup.runtime.runtime = runtime;
        let mut app = real_hud_app(startup, profile);

        update(&mut app, Duration::ZERO);
        assert_ready_paint_propagated(&mut app);
        let cached_pages = cached_page_handles(&app);
        let (tick_before, queued_before) = {
            let runtime = app.world().resource::<NormalRuntime>();
            (runtime.session_tick(), runtime.frames_queued_total())
        };
        assert_eq!(tick_before, 0);

        // Tick 1 is accepted by the adapter but its real Zombie TimedAttack is
        // unsupported by the bounded renderer. The live scene faults and the
        // HUD publisher receives no new accepted HUD frame (Ok(None)).
        update(&mut app, tick_duration());
        let live_error = app
            .world()
            .resource::<ClassicLiveRuntimeStatus>()
            .error()
            .expect("actual renderer error")
            .to_string();
        assert!(live_error.contains("timed attack profile"));
        assert_eq!(
            app.world().resource::<NormalRuntime>().fatal_error(),
            Some(&NormalRuntimeError::Renderer {
                detail: live_error.clone(),
            }),
            "the typed renderer fatal is preserved"
        );
        let model = app
            .world()
            .resource::<NormalRuntime>()
            .last_ui_model()
            .cloned()
            .expect("renderer-error UI model");
        assert!(!model.ready);
        assert!(!model.hud_ready);
        assert!(!model.hud_pending);
        assert!(model.title.contains("NORMAL_RENDERER_ERROR"));
        assert_no_hud_paint(&mut app);
        assert_cached_pages_intact(&app, &cached_pages);
        let (tick_at_fault, queued_at_fault, apply_at_fault) = {
            let runtime = app.world().resource::<NormalRuntime>();
            (
                runtime.session_tick(),
                runtime.frames_queued_total(),
                app.world().resource::<ClassicHudRuntime>().apply_count(),
            )
        };
        assert!(queued_at_fault > queued_before);

        for _ in 0..4 {
            update(&mut app, Duration::ZERO);
            let runtime = app.world().resource::<NormalRuntime>();
            assert_eq!(runtime.session_tick(), tick_at_fault);
            assert_eq!(runtime.frames_queued_total(), queued_at_fault);
            assert_eq!(
                runtime.fatal_error(),
                Some(&NormalRuntimeError::Renderer {
                    detail: live_error.clone(),
                })
            );
            assert_eq!(
                app.world().resource::<ClassicHudRuntime>().apply_count(),
                apply_at_fault
            );
            assert_no_hud_paint(&mut app);
            assert_cached_pages_intact(&app, &cached_pages);
        }
    }

    #[test]
    fn real_pack_camera_sync_uploads_no_hud_before_semantic_frame() {
        use std::path::PathBuf;

        use bevy::prelude::{App, Camera2d, GlobalTransform, MinimalPlugins, Transform};
        use bevy::sprite_render::ColorMaterial;
        use d2s_bevy::classic::hud::{
            ClassicHudOverlayAnchor, ClassicHudPlugin, ClassicHudRoot, ClassicHudRuntime,
            ClassicHudSpriteInfo,
        };
        use d2s_classic_assets::LocalClassicPack;
        use d2s_classic_assets::ui::ClassicUiAssets;

        let Some(root) = std::env::var_os("D2S_CLASSIC_ASSETS_ROOT") else {
            eprintln!(
                "skipped real_pack_camera_sync_uploads_no_hud_before_semantic_frame: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let root = PathBuf::from(root);
        let provenance = std::env::var_os("D2S_CLASSIC_ASSETS_PROVENANCE")
            .map(PathBuf::from)
            .or_else(|| root.parent().map(|parent| parent.join("provenance.json")))
            .expect("snapshot parent supplies provenance");
        let pack = LocalClassicPack::open(&root, &provenance).expect("open real Classic pack");
        let assets = ClassicUiAssets::from_reader_default(&pack).expect("load real UI assets");

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        // Explicit propagation is required for any nonzero-anchor geometry
        // assertion; this test never relies on placeholder GlobalTransforms.
        app.add_plugins(bevy::transform::TransformPlugin);
        app.add_plugins(ClassicHudPlugin::new(
            assets,
            ClassicHudOverlayAnchor::CALIBRATION,
        ));
        app.world_mut()
            .spawn((Camera2d, Transform::from_xyz(31.25, -17.5, 0.0)));
        app.update();

        let anchor = app.world().resource::<ClassicHudOverlayAnchor>();
        assert_eq!(anchor.camera_translation(), [31.25, -17.5, 0.0]);
        let runtime = app.world().resource::<ClassicHudRuntime>();
        assert!(runtime.last_accepted().is_none());
        assert!(runtime.current_plan().is_none());
        assert!(runtime.root_entity().is_none());
        assert!(runtime.sprite_entities().is_empty());
        assert!(runtime.page_assets().is_none());
        assert_eq!(
            app.world()
                .resource::<bevy::prelude::Assets<bevy::prelude::Image>>()
                .len(),
            0
        );
        assert_eq!(
            app.world()
                .resource::<bevy::prelude::Assets<bevy::prelude::Mesh>>()
                .len(),
            0
        );
        assert_eq!(
            app.world()
                .resource::<bevy::prelude::Assets<ColorMaterial>>()
                .len(),
            0
        );

        let world = app.world_mut();
        let mut cameras = world.query::<(&Camera2d, &GlobalTransform)>();
        let found: Vec<_> = cameras
            .iter(world)
            .map(|(_, transform)| transform.translation().to_array())
            .collect();
        assert_eq!(found, vec![[31.25, -17.5, 0.0]]);
        let mut hud_roots = world.query::<&ClassicHudRoot>();
        assert_eq!(hud_roots.iter(world).count(), 0);
        let mut hud_sprites = world.query::<&ClassicHudSpriteInfo>();
        assert_eq!(hud_sprites.iter(world).count(), 0);
    }
}
