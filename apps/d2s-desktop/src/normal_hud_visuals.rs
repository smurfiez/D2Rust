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
    use bevy::input::ButtonState;
    use bevy::input::keyboard::{Key, KeyboardInput, NativeKey};
    use bevy::prelude::{
        App, Assets, ButtonInput, Entity, GlobalTransform, Image, KeyCode, Res, Resource, Sprite,
        Transform, Update, With,
    };
    use bevy::time::TimeUpdateStrategy;
    use bevy::window::{PrimaryWindow, Window};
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
    use crate::normal_app::NativeInputTelemetry;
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
            normal_card_assets,
        } = startup.runtime;
        let mut app = build_normal_app_with_optional_hud(
            runtime,
            startup.prepared,
            profile,
            true,
            Some(hud_assets),
            Some(normal_card_assets),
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

    use d2s_bevy::classic::normal_offer_ui::*;
    use d2s_client_api::normal_offer::{
        NormalOfferApplication, NormalOfferCardKey, NormalOfferFrame, NormalOfferOpenerSkill,
        NormalOfferPosition,
    };
    use d2s_sim::game::{LevelUpOffer, PlayState};
    use d2s_sim::opening::OpeningSkill;
    use d2s_sim::skill_casts::SkillKind;
    use d2s_sim::{CommandLedger, StreamSnapshot, Tick, UiRevision};

    const NATIVE_OFFER_TEST_SEED: u32 = 0x1234_5678;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct NativeAuthorityCheckpoint {
        state: PlayState,
        tick: Tick,
        ui_revision: UiRevision,
        rng: [StreamSnapshot; 3],
        draws: u64,
        pending_commands: usize,
        ledger: CommandLedger,
        next_command_id: u64,
        position: Option<(i32, i32)>,
    }

    fn authority_checkpoint(app: &App) -> NativeAuthorityCheckpoint {
        let runtime = app.world().resource::<NormalRuntime>();
        let view = runtime.session_view();
        NativeAuthorityCheckpoint {
            state: view.state().clone(),
            tick: view.tick(),
            ui_revision: view.ui_revision(),
            rng: view.rng_snapshots(),
            draws: view.gameplay_draws(),
            pending_commands: view.pending_command_count(),
            ledger: view.command_ledger().clone(),
            next_command_id: runtime.next_command_id_raw(),
            position: view.normal().map(|normal| {
                (
                    normal.movement.position().x.raw(),
                    normal.movement.position().y.raw(),
                )
            }),
        }
    }

    fn typed_five_fallen_fixture(opener: OpeningSkill) -> NormalStagedFixture {
        let spawns = [(1, 45, -6), (2, 45, 6), (3, 52, -3), (4, 52, 3), (5, 60, 0)]
            .into_iter()
            .map(|(id, x, y)| {
                StagedSpawnRequest::new(
                    MonsterId::new(id),
                    MonsterKind::Fallen1,
                    WorldPosition::from_units(x, y).expect("typed native fixture coordinate"),
                    WorldFacing::WEST,
                )
            })
            .collect();
        NormalStagedFixture::pinned_opening(opener, spawns)
    }
    fn native_offer_app(opener: OpeningSkill) -> App {
        let mut startup = real_prepared_startup().expect("required real validated pack/provenance");
        startup.runtime.runtime = NormalRuntime::new_with_fixture_for_test(
            NATIVE_OFFER_TEST_SEED,
            typed_five_fallen_fixture(opener),
        )
        .expect("typed five-Fallen fixture");
        let mut app = real_hud_app(startup, prototype_scene_profile());
        app.init_resource::<NativeInputTelemetry>();
        app
    }

    fn reach_installed_normal_offer(app: &mut App) {
        for _ in 0..240 {
            update(app, tick_duration());
            if matches!(
                app.world().resource::<NormalRuntime>().session_view().state(),
                PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
            ) {
                return;
            }
            let fault = app
                .world()
                .resource::<NormalRuntime>()
                .fatal_error()
                .cloned();
            assert!(
                fault.is_none(),
                "native producer/projection must not fail before Normal level-up: {fault:?}"
            );
        }
        panic!("natural native windows must reach Normal level-up");
    }

    fn ordered_card_facts(app: &mut App) -> Vec<(NormalOfferPosition, NormalOfferCardKey)> {
        let world = app.world_mut();
        let mut cards: Vec<_> = world
            .query::<&NormalOfferCardRoot>()
            .iter(world)
            .map(|card| (card.position(), card.key()))
            .collect();
        cards.sort_by_key(|(position, _)| position.get());
        cards
    }

    fn supported_selected_skill(frame: &NormalOfferFrame) -> (NormalOfferPosition, SkillKind) {
        for position in [
            NormalOfferPosition::FIRST,
            NormalOfferPosition::SECOND,
            NormalOfferPosition::THIRD,
        ] {
            if let NormalOfferApplication::SupportedHeldSkillLevelTwo { skill } =
                frame.card(position).application()
                && frame.card(position).selectable()
            {
                let kind = match skill {
                    NormalOfferOpenerSkill::FireBolt => SkillKind::FireBolt,
                    NormalOfferOpenerSkill::ChargedBolt => SkillKind::ChargedBolt,
                    NormalOfferOpenerSkill::IceBolt => SkillKind::IceBolt,
                };
                return (position, kind);
            }
        }
        panic!("the native fixture must offer its held skill as supported")
    }

    fn digit_for_position(position: NormalOfferPosition) -> KeyCode {
        match position.get() {
            0 => KeyCode::Digit1,
            1 => KeyCode::Digit2,
            2 => KeyCode::Digit3,
            other => panic!("unexpected offered position {other}"),
        }
    }

    fn normal_entity_counts(app: &mut App) -> (usize, usize, usize, usize, usize) {
        let world = app.world_mut();
        let roots = world
            .query_filtered::<Entity, With<NormalOfferUiRoot>>()
            .iter(world)
            .count();
        let cards = world.query::<&NormalOfferCardRoot>().iter(world).count();
        let glyphs = world.query::<&NormalOfferUiGlyph>().iter(world).count();
        let lines = world.query::<&NormalOfferUiTextLine>().iter(world).count();
        let icons = world.query::<&NormalOfferUiIcon>().iter(world).count();
        (roots, cards, glyphs, lines, icons)
    }

    fn assert_native_offer_hierarchy(
        app: &mut App,
        frame: &NormalOfferFrame,
    ) -> Vec<AssetId<Image>> {
        let scene = app
            .world()
            .resource::<ClassicHudRuntime>()
            .normal_offer_scene()
            .expect("actual installed immutable Normal scene")
            .clone();
        assert_eq!(
            app.world()
                .get::<NormalOfferUiRoot>(scene.root())
                .unwrap()
                .frame(),
            frame
        );
        assert!(app.world().get::<ClassicHudRoot>(scene.root()).is_none());
        assert_eq!(hud_entity_counts(app), (0, 0, 0));
        let expected_cards: Vec<_> = frame
            .offers()
            .iter()
            .map(|card| (card.position(), card.key()))
            .collect();
        assert_eq!(ordered_card_facts(app), expected_cards);
        let mut selectable = 0usize;
        let mut inspect_only = 0usize;
        for (position, _) in &expected_cards {
            let expected = frame.card(*position);
            let card_entity = scene.cards()[position.index()];
            let actual = app.world().get::<NormalOfferCardRoot>(card_entity).unwrap();
            assert_eq!(actual.facts().ranks(), expected.ranks());
            assert_eq!(actual.application(), expected.application());
            assert_eq!(actual.support(), expected.support());
            assert_eq!(actual.visual(), expected.visual());
            let button = app
                .world()
                .get::<NormalOfferCardButton>(card_entity)
                .unwrap();
            let NormalOfferUiAction::FocusCard { interaction, .. } = button.action() else {
                panic!("card roots publish only view-only focus facts")
            };
            match interaction {
                NormalOfferCardInteraction::Selectable => {
                    assert!(expected.selectable());
                    selectable += 1;
                }
                NormalOfferCardInteraction::InspectOnly => {
                    assert!(!expected.selectable());
                    inspect_only += 1;
                }
            }
        }
        assert_eq!(
            selectable,
            frame
                .offers()
                .iter()
                .filter(|card| card.selectable())
                .count()
        );
        assert_eq!(inspect_only, frame.offers().len() - selectable);

        let world = app.world_mut();
        for (glyph, sprite) in world.query::<(&NormalOfferUiGlyph, &Sprite)>().iter(world) {
            assert_eq!(
                scene.font_page(glyph.font()).map(|image| image.id()),
                Some(sprite.image.id()),
                "actual bitmap glyph references the immutable shared font cache"
            );
            assert!(glyph.source().width > 0 && glyph.source().height > 0);
        }
        let mut icons = Vec::new();
        let mut icons_with_bytes: Vec<(NormalOfferUiIcon, AssetId<Image>, usize, u32, u32)> = world
            .query::<(&NormalOfferUiIcon, &Sprite)>()
            .iter(world)
            .map(|(icon, sprite)| {
                let image = world
                    .resource::<Assets<Image>>()
                    .get(sprite.image.id())
                    .expect("real icon handle has actual decoded pixels");
                assert_eq!(icon.rect().width, 48);
                assert_eq!(icon.rect().height, 48);
                (
                    icon.clone(),
                    sprite.image.id(),
                    image.data.as_ref().unwrap().len(),
                    image.width(),
                    image.height(),
                )
            })
            .collect();
        icons_with_bytes.sort_by_key(|(icon, _, _, _, _)| icon.position().get());
        for (icon, handle, byte_count, width, height) in icons_with_bytes.into_iter() {
            assert_eq!(icon.position().get() as usize, icons.len());
            assert_eq!(icon.key(), expected_cards[icon.position().index()].1);
            assert_eq!(byte_count, 48 * 48 * 4);
            assert_eq!((width, height), (48, 48));
            icons.push(handle);
        }
        assert_eq!(
            icons,
            scene
                .icon_images()
                .iter()
                .map(|image| image.id())
                .collect::<Vec<_>>()
        );
        let mut labels: Vec<_> = world
            .query::<&NormalOfferHotkeyLabel>()
            .iter(world)
            .collect();
        labels.sort_by_key(|label| label.position().get());
        assert_eq!(labels.len(), 3);
        for (index, label) in labels.into_iter().enumerate() {
            assert_eq!(label.text(), ["1", "2", "3"][index]);
            assert_eq!(label.position().get() as usize, index);
            assert_eq!(label.key(), expected_cards[index].1);
        }
        icons
    }

    fn native_focus_window(app: &mut App) -> Entity {
        app.world_mut()
            .spawn((
                Window {
                    focused: true,
                    ..Window::default()
                },
                PrimaryWindow,
            ))
            .id()
    }

    fn send_key_event(app: &mut App, window: Entity, code: KeyCode, state: ButtonState) {
        app.world_mut().write_message(KeyboardInput {
            key_code: code,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state,
            text: None,
            repeat: false,
            window,
        });
    }

    #[test]
    fn native_real_pack_offer_keyboard_pick_preserves_ownership_and_authority_fences() {
        let mut app = native_offer_app(OpeningSkill::FireBolt);
        reach_installed_normal_offer(&mut app);
        let frame = app
            .world()
            .resource::<NormalRuntime>()
            .accepted_normal_offer_presentation()
            .expect("accepted sealed NormalOffer")
            .frame()
            .clone();
        let (position, skill) = supported_selected_skill(&frame);
        let selection_key = digit_for_position(position);
        let cooldown_before = app
            .world()
            .resource::<NormalRuntime>()
            .session_view()
            .normal_world()
            .unwrap()
            .skills()
            .cooldown(skill)
            .remaining_units();
        let owned_icons = assert_native_offer_hierarchy(&mut app, &frame);
        let cached_pages = cached_page_handles(&app);
        let (_, cards, glyphs, lines, icons) = normal_entity_counts(&mut app);
        assert_eq!(normal_entity_counts(&mut app).0, 1);
        assert_eq!(cards, 3);
        assert!(glyphs > 0);
        assert_eq!(lines, 6);
        assert_eq!(icons, 3);
        let model = app
            .world()
            .resource::<NormalRuntime>()
            .last_ui_model()
            .cloned()
            .expect("actual native Normal-offer readiness");
        assert!(model.ready && model.hud_ready && !model.hud_pending);
        assert!(
            app.world()
                .resource::<ClassicHudRuntime>()
                .last_error()
                .is_none()
        );
        let frozen = authority_checkpoint(&app);
        let frozen_root = app
            .world()
            .resource::<ClassicHudRuntime>()
            .root_entity()
            .unwrap();
        let apply_count = app.world().resource::<ClassicHudRuntime>().apply_count();
        let image_count = app.world().resource::<Assets<Image>>().len();
        let primary_window = native_focus_window(&mut app);
        for duration in [Duration::ZERO, tick_duration(), tick_duration() * 2] {
            update(&mut app, duration);
            assert_eq!(authority_checkpoint(&app), frozen);
            assert_eq!(
                app.world().resource::<ClassicHudRuntime>().root_entity(),
                Some(frozen_root)
            );
            assert_eq!(
                app.world().resource::<ClassicHudRuntime>().apply_count(),
                apply_count
            );
            assert_eq!(app.world().resource::<Assets<Image>>().len(), image_count);
            assert_cached_pages_intact(&app, &cached_pages);
        }

        send_key_event(
            &mut app,
            primary_window,
            selection_key,
            ButtonState::Pressed,
        );
        let before_edge = {
            let input = app.world().resource::<ButtonInput<KeyCode>>();
            (
                input.pressed(selection_key),
                input.just_pressed(selection_key),
            )
        };
        update(&mut app, Duration::ZERO);
        let after_edge = {
            let input = app.world().resource::<ButtonInput<KeyCode>>();
            let runtime = app.world().resource::<NormalRuntime>();
            (
                input.pressed(selection_key),
                input.just_pressed(selection_key),
                runtime.accepts_new_key_presses(),
            )
        };
        assert_eq!(
            before_edge,
            (false, false),
            "message drives real InputPlugin"
        );
        assert_eq!(
            after_edge,
            (true, false, true),
            "plugin created the edge and normal_input_system consumed it"
        );
        let input_diagnostic = {
            let runtime = app.world().resource::<NormalRuntime>();
            let view = runtime.session_view();
            (
                runtime.fatal_error().cloned(),
                runtime.visible_error().cloned(),
                runtime.session_play_state_name(),
                runtime.session_ui_revision(),
                runtime.next_command_id_raw(),
                view.normal_world()
                    .and_then(|world| world.skills().rank_of_skill(skill)),
            )
        };
        let telemetry = app
            .world()
            .resource::<NativeInputTelemetry>()
            .events
            .clone();
        assert_eq!(
            app.world()
                .resource::<NormalRuntime>()
                .pending_input_count(),
            0,
            "pending pick is applied by the zero-time between-ticks window: {input_diagnostic:?}; telemetry: {telemetry:?}"
        );
        assert_eq!(
            app.world()
                .resource::<NormalRuntime>()
                .last_window_report()
                .map(|report| (report.had_between_tick, report.ticks_executed)),
            Some((true, 0)),
            "admitted keyboard pick resolves in a real between-ticks window; command ID increments exactly once"
        );
        assert_eq!(
            authority_checkpoint(&app).next_command_id,
            frozen.next_command_id + 1
        );
        assert!(
            app.world()
                .resource::<NormalRuntime>()
                .fatal_error()
                .is_none()
        );
        assert!(
            app.world()
                .resource::<NormalRuntime>()
                .visible_error()
                .is_none()
        );
        assert_eq!(
            app.world()
                .resource::<NormalRuntime>()
                .session_play_state_name(),
            "playing"
        );

        // Holding this same physical key is not a new edge; the one accepted
        // command resolves between ticks with no duplicate selection.
        update(&mut app, Duration::ZERO);
        assert_eq!(
            app.world()
                .resource::<NormalRuntime>()
                .session_play_state_name(),
            "playing"
        );
        assert_eq!(
            app.world()
                .resource::<NormalRuntime>()
                .pending_input_count(),
            0
        );
        let runtime = app.world().resource::<NormalRuntime>();
        assert_eq!(
            runtime
                .session_view()
                .normal_world()
                .unwrap()
                .skills()
                .rank_of_skill(skill),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            runtime
                .session_view()
                .normal_world()
                .unwrap()
                .skills()
                .cooldown(skill)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(runtime.session_tick(), frozen.tick.get());
        assert_eq!(runtime.gameplay_draws(), frozen.draws);
        assert_eq!(
            runtime
                .session_view()
                .normal_offer_runtime()
                .unwrap()
                .next_offer_epoch
                .get(),
            frame.epoch().get() + 1
        );
        assert!(runtime.fatal_error().is_none());
        assert_ready_paint_propagated(&mut app);
        assert_eq!(normal_entity_counts(&mut app), (0, 0, 0, 0, 0));
        assert!(
            app.world()
                .resource::<ClassicHudRuntime>()
                .normal_offer_scene()
                .is_none()
        );
        for id in owned_icons {
            assert!(app.world().resource::<Assets<Image>>().get(id).is_none());
        }
        assert_cached_pages_intact(&app, &cached_pages);
        let after_pick = authority_checkpoint(&app);
        send_key_event(
            &mut app,
            primary_window,
            selection_key,
            ButtonState::Released,
        );
        update(&mut app, Duration::ZERO);
        assert_eq!(authority_checkpoint(&app), after_pick);
        send_key_event(
            &mut app,
            primary_window,
            selection_key,
            ButtonState::Pressed,
        );
        update(&mut app, Duration::ZERO);
        assert_eq!(
            app.world()
                .resource::<NormalRuntime>()
                .pending_input_count(),
            0
        );
        assert_eq!(authority_checkpoint(&app), after_pick);
        assert_eq!(normal_entity_counts(&mut app).0, 0);
        send_key_event(
            &mut app,
            primary_window,
            selection_key,
            ButtonState::Released,
        );
        update(&mut app, Duration::ZERO);
    }

    #[test]
    fn native_real_pack_charged_inspection_and_space_skip_preserve_unchanged_held_rank() {
        let mut app = native_offer_app(OpeningSkill::ChargedBolt);
        reach_installed_normal_offer(&mut app);
        let frame = app
            .world()
            .resource::<NormalRuntime>()
            .accepted_normal_offer_presentation()
            .expect("real validated native Charged hand")
            .frame()
            .clone();
        assert_eq!(frame.opener(), NormalOfferOpenerSkill::ChargedBolt);
        let position = frame
            .offers()
            .iter()
            .find_map(|card| {
                matches!(
                    card.key(),
                    d2s_client_api::normal_offer::NormalOfferCardKey::Skill(
                        d2s_client_api::normal_offer::NormalOfferSkillKey::ChargedBolt
                    )
                )
                .then_some(card.position())
            })
            .expect("actual ChargedBolt card key must be present");
        assert!(
            !frame.card(position).selectable(),
            "Charged remains inspect-only"
        );
        assert_eq!(
            frame
                .offers()
                .iter()
                .filter(|card| card.selectable())
                .count(),
            0,
            "this Charged pool publishes inspect-only offers; no selectable support is fabricated"
        );
        let owned_icons = assert_native_offer_hierarchy(&mut app, &frame);
        let cached_pages = cached_page_handles(&app);
        let frozen = authority_checkpoint(&app);
        let (rank_before, cooldown_before, skip_before) = {
            let runtime = app.world().resource::<NormalRuntime>();
            let view = runtime.session_view();
            let skills = view.normal_world().unwrap().skills();
            (
                skills.rank_of_skill(SkillKind::ChargedBolt),
                skills.cooldown(SkillKind::ChargedBolt).remaining_units(),
                view.normal_offer_runtime().unwrap().skip_remaining,
            )
        };
        assert_eq!(skip_before, frame.controls().skip_remaining());
        assert!(rank_before.is_some(), "hero really holds Charged");
        assert!(skip_before > 0, "real DTO must make skip available");
        let root = app
            .world()
            .resource::<ClassicHudRuntime>()
            .root_entity()
            .unwrap();
        let primary_window = native_focus_window(&mut app);

        // Attempting selection itself remains a checked rejection: no crafted
        // effect or gateway is introduced by inspect-only card presentation.
        send_key_event(
            &mut app,
            primary_window,
            digit_for_position(position),
            ButtonState::Pressed,
        );
        update(&mut app, Duration::ZERO);
        assert_eq!(authority_checkpoint(&app), frozen);
        assert_eq!(
            app.world().resource::<ClassicHudRuntime>().root_entity(),
            Some(root)
        );
        assert!(
            app.world()
                .resource::<NormalRuntime>()
                .visible_error()
                .is_some()
        );
        assert!(
            app.world()
                .resource::<NormalRuntime>()
                .fatal_error()
                .is_none()
        );
        send_key_event(
            &mut app,
            primary_window,
            digit_for_position(position),
            ButtonState::Released,
        );
        update(&mut app, Duration::ZERO);
        assert_eq!(authority_checkpoint(&app), frozen);

        // Space uses the same real input pipeline. Its zero-time command flush
        // advances the offer epoch and decrements only the actual skip ledger;
        // no unsupported Charged level-up grant is substituted.
        send_key_event(
            &mut app,
            primary_window,
            KeyCode::Space,
            ButtonState::Pressed,
        );
        update(&mut app, Duration::ZERO);
        let runtime = app.world().resource::<NormalRuntime>();
        let view = runtime.session_view();
        let skills = view.normal_world().unwrap().skills();
        assert_eq!(skills.rank_of_skill(SkillKind::ChargedBolt), rank_before);
        assert_eq!(
            skills.cooldown(SkillKind::ChargedBolt).remaining_units(),
            cooldown_before
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().skip_remaining,
            skip_before - 1
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            frame.epoch().get() + 1
        );
        assert_eq!(runtime.next_command_id_raw(), frozen.next_command_id + 1);
        assert!(runtime.fatal_error().is_none());
        assert!(runtime.visible_error().is_none());
        let report = runtime.last_window_report().unwrap();
        assert!(report.had_between_tick);
        assert_eq!(report.ticks_executed, 0);
        assert_eq!(runtime.pending_input_count(), 0);
        assert_ready_paint_propagated(&mut app);
        assert_eq!(normal_entity_counts(&mut app), (0, 0, 0, 0, 0));
        for id in owned_icons {
            assert!(app.world().resource::<Assets<Image>>().get(id).is_none());
        }
        assert_cached_pages_intact(&app, &cached_pages);
        assert!(
            app.world()
                .resource::<ClassicHudRuntime>()
                .normal_offer_scene()
                .is_none()
        );

        let after_skip = authority_checkpoint(&app);
        update(&mut app, Duration::ZERO);
        assert_eq!(authority_checkpoint(&app), after_skip);
        send_key_event(
            &mut app,
            primary_window,
            KeyCode::Space,
            ButtonState::Released,
        );
        update(&mut app, Duration::ZERO);
        assert_eq!(authority_checkpoint(&app), after_skip);
        assert_eq!(normal_entity_counts(&mut app).0, 0);
    }
}
