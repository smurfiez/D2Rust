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
        match outcome {
            Ok(Some(frame)) => {
                let snapshot = frame.meta().snapshot();
                let push = world.resource_mut::<ClassicHudInbox>().push(frame);
                if let Err(error) = push {
                    runtime.latch_classic_hud_error(NormalRuntimeError::Hud {
                        detail: format!(
                            "bounded inbox rejected accepted snapshot {snapshot:?}: {error}"
                        ),
                    });
                    true
                } else {
                    false
                }
            }
            Ok(None) => false,
            Err(_) => true,
        }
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
