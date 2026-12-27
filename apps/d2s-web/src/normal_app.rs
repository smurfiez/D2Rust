//! Bevy app assembly for the bounded browser Normal runtime.
//!
//! Exactly one `ClassicLiveScenePlugin` owns the camera/floor/sprite scene and
//! the single bounded drain of `PresentationFrameSource` + the shared motion
//! sidecar. The static procedural/demo plugins and the static Classic probe
//! plugin are never composed here. The app adds no `FixedUpdate` simulation
//! loop: each `Update` calls `NormalSession::advance_window` once through
//! [`NormalRuntime::advance_frame`] using the real Bevy `Time<Virtual>` delta.
//!
//! Ordered systems mirror the approved window order:
//! `Input` -> `Advance` -> `ClassicLiveSceneSystems::ApplyFrames` ->
//! `ClassicLiveSceneSystems::SyncRenderState` -> `Ui` (DOM HUD/readiness).
//!
//! Readiness is app-local: `ClassicHostReadinessPlugin` is added only for the
//! real GPU startup latch (`ClassicGpuStartupState`), renderer error handling
//! and `AppExit` failure diagnostics; its own `on_ready` is intentionally a
//! no-op because that plugin's readiness gate expects `ClassicSceneState`,
//! which the live scene does not insert. The app's `Ui` system reports host
//! readiness only after the validated Normal model is ready AND the actual
//! renderer resources/GPU startup latch are present.

use std::time::Duration;

use bevy::prelude::*;
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
use bevy::time::{TimeUpdateStrategy, Virtual};

use d2s_bevy::classic::scene::{
    ClassicGpuStartupState, ClassicHostHooks, ClassicHostReadinessPlugin,
};
use d2s_bevy::{
    ClassicLiveMotionSource, ClassicLiveRuntimeStatus, ClassicLiveScenePlugin,
    ClassicLiveSceneProfile, ClassicLiveSceneSystems, PreparedClassicLiveScene,
};

use crate::normal_runtime::{
    NormalInputQueue, NormalRuntime, NormalRuntimeError, NormalUiModel,
    normal_projectile_appearance,
};

/// Named ordered system sets for the browser Normal app pipeline.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormalRuntimeSystems {
    /// Bounded browser key/focus/visibility edge processing.
    Input,
    /// One authoritative `NormalSession::advance_window` window per frame.
    Advance,
    /// DOM HUD/readiness update from the accepted UI + live scene status.
    Ui,
}

/// Host bridge function pointers. Native tests use the no-op bridge; the
/// browser route connects these to the existing host signal/failure latch and
/// DOM HUD updater.
#[derive(Resource, Clone, Copy)]
pub struct NormalHostBridge {
    /// Called at most once when host readiness (validated Normal model + real
    /// renderer/GPU latch) is first reached.
    pub on_ready: fn(),
    /// Called at most once for a fatal runtime error (and by the classic host
    /// readiness plugin on `AppExit`/render error diagnostics).
    pub on_failure: fn(&str),
    /// Called every `Ui` update with the validated model and host-ready gate.
    pub on_ui: fn(&NormalUiModel, bool),
    /// External halt latch (browser WebGL context loss / host failure latch);
    /// always false natively.
    pub halted: fn() -> bool,
    /// Truthful host document-visibility probe. `Some(visible)` is the actual
    /// current document visibility (browser `!document.hidden()`), consulted
    /// before/after each input batch so a lost or stale visibility event can
    /// never leave the runtime visible while the page is actually hidden.
    /// `None` for headless/native tests where typed visibility events are the
    /// only source of truth.
    pub visibility: fn() -> Option<bool>,
}

fn noop_ready() {}
#[cfg(test)]
fn noop_failure(_reason: &str) {}
#[cfg(test)]
fn noop_ui(_model: &NormalUiModel, _host_ready: bool) {}
#[cfg(test)]
fn never_halted() -> bool {
    false
}
#[cfg(test)]
fn no_visibility_probe() -> Option<bool> {
    None
}

impl NormalHostBridge {
    /// No-op host bridge for headless native tests.
    #[cfg(test)]
    pub const fn noop() -> Self {
        Self {
            on_ready: noop_ready,
            on_failure: noop_failure,
            on_ui: noop_ui,
            halted: never_halted,
            visibility: no_visibility_probe,
        }
    }
}

/// App-local host reporting latches (ready at most once, failure at most once).
#[derive(Resource, Default, Debug)]
pub struct NormalHostState {
    pub ready_reported: bool,
    pub failure_reported: bool,
}

/// Startup-phase typed error (live-scene pack preparation and Normal session
/// construction before any Bevy app/window exists).
#[derive(Debug)]
pub enum NormalStartupError {
    ClassicLive(d2s_bevy::ClassicLiveSceneError),
    Normal(NormalRuntimeError),
}

impl NormalStartupError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ClassicLive(_) => "CLASSIC_PACK_PREPARE_ERROR",
            Self::Normal(error) => error.code(),
        }
    }
}

impl std::fmt::Display for NormalStartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ClassicLive(error) => write!(f, "classic live pack preparation failed: {error}"),
            Self::Normal(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for NormalStartupError {}

/// Build the real browser/windowed bounded Normal app around the validated
/// prepared live scene. All pack/session validation has already completed.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn build_normal_windowed_app(
    runtime: NormalRuntime,
    prepared: PreparedClassicLiveScene,
    profile: ClassicLiveSceneProfile,
    bridge: NormalHostBridge,
    input_queue: NormalInputQueue,
) -> Result<App, NormalStartupError> {
    build_normal_app_with_plugins(runtime, prepared, profile, bridge, input_queue, false)
}

/// Build a headless app using the same ordered runtime systems and the real
/// `ClassicLiveScenePlugin` over an in-memory/real prepared live scene.
#[cfg(test)]
pub fn build_normal_headless_app(
    runtime: NormalRuntime,
    prepared: PreparedClassicLiveScene,
    profile: ClassicLiveSceneProfile,
    bridge: NormalHostBridge,
    input_queue: NormalInputQueue,
) -> Result<App, NormalStartupError> {
    build_normal_app_with_plugins(runtime, prepared, profile, bridge, input_queue, true)
}

fn build_normal_app_with_plugins(
    mut runtime: NormalRuntime,
    prepared: PreparedClassicLiveScene,
    profile: ClassicLiveSceneProfile,
    bridge: NormalHostBridge,
    input_queue: NormalInputQueue,
    headless: bool,
) -> Result<App, NormalStartupError> {
    let plugin = ClassicLiveScenePlugin::new_with_projectiles(
        prepared,
        profile,
        normal_projectile_appearance(),
    )
    .map_err(NormalStartupError::ClassicLive)?;
    let frame_source = runtime
        .take_presentation_frame_source()
        .map_err(NormalStartupError::Normal)?;
    let motion_source: ClassicLiveMotionSource = runtime.motion_source();
    let mut app = App::new();
    if headless {
        app.add_plugins(MinimalPlugins);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    } else {
        app.add_plugins(
            DefaultPlugins
                .set(d2s_bevy::window_plugin())
                .set(d2s_bevy::render_plugin()),
        );
    }
    app.add_plugins(plugin);
    app.insert_resource(frame_source);
    app.insert_resource(motion_source);
    app.insert_resource(runtime);
    app.insert_resource(bridge);
    app.insert_resource(input_queue);
    app.init_resource::<NormalHostState>();
    // Classic host readiness plugin: provides the real GPU startup latch and
    // renderer-error/AppExit failure diagnostics. Its on_ready is a no-op; the
    // Normal `Ui` system owns actual host readiness.
    let on_failure = bridge.on_failure;
    app.insert_resource(ClassicHostHooks::new(false, noop_ready, move |reason| {
        on_failure(&format!("host application error: {reason}"));
    }));
    app.add_plugins(ClassicHostReadinessPlugin);
    add_normal_runtime_systems(&mut app);
    Ok(app)
}

/// Register the app's ordered Normal systems around the already-added
/// `ClassicLiveScenePlugin` systems.
fn add_normal_runtime_systems(app: &mut App) {
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Input
            .before(NormalRuntimeSystems::Advance)
            .before(ClassicLiveSceneSystems::ApplyFrames),
    );
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Advance.before(ClassicLiveSceneSystems::ApplyFrames),
    );
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Ui.after(ClassicLiveSceneSystems::SyncRenderState),
    );
    app.add_systems(
        Update,
        normal_input_system.in_set(NormalRuntimeSystems::Input),
    );
    app.add_systems(
        Update,
        normal_advance_system.in_set(NormalRuntimeSystems::Advance),
    );
    app.add_systems(Update, normal_ui_system.in_set(NormalRuntimeSystems::Ui));
}

fn normal_input_system(
    input_queue: Res<NormalInputQueue>,
    mut runtime: ResMut<NormalRuntime>,
    bridge: Res<NormalHostBridge>,
) {
    let actual_visibility = (bridge.visibility)();
    if let Some(actual) = actual_visibility {
        // Truthful document state is applied before any retained input so a
        // press processed in the same frame cannot act while actually hidden.
        runtime.observe_visibility(actual);
    }
    let (events, overflowed) = input_queue.drain();
    // Retained events are processed in arrival order first; an overflow then
    // reconciles fail-closed (discarding unsafe retained movement edges and
    // always queueing the canonical Stop at the accepted current HUD).
    runtime.process_input_batch(events, overflowed, actual_visibility);
}

fn normal_advance_system(
    mut runtime: ResMut<NormalRuntime>,
    live: Res<ClassicLiveRuntimeStatus>,
    time: Res<Time<Virtual>>,
    bridge: Res<NormalHostBridge>,
) {
    if (bridge.halted)() {
        return;
    }
    // Exact Bevy virtual-time delta; the host accumulator owns finiteness,
    // clamping and bounded tick planning. Hidden frames inside the runtime
    // skip the window entirely and the first visible frame feeds one `0.0`
    // resume/hint window.
    let _ = runtime.advance_frame(time.delta_secs_f64(), &live);
}

/// Pure browser host-readiness gate: the validated Normal model must be ready,
/// the real renderer resources and GPU startup latch must exist, and the page
/// must be unhalted with no fatal fault.
pub(crate) fn host_ready_gate(
    model_ready: bool,
    renderer_ready: bool,
    halted: bool,
    fatal: bool,
) -> bool {
    model_ready && renderer_ready && !halted && !fatal
}

fn normal_ui_system(
    mut runtime: ResMut<NormalRuntime>,
    live: Res<ClassicLiveRuntimeStatus>,
    gpu: Option<Res<ClassicGpuStartupState>>,
    render_device: Option<Res<RenderDevice>>,
    adapter_info: Option<Res<RenderAdapterInfo>>,
    bridge: Res<NormalHostBridge>,
    mut host_state: ResMut<NormalHostState>,
) {
    let model = runtime.ui_model(&live);
    let halted = (bridge.halted)();
    let renderer_ready = gpu.as_ref().is_some_and(|gpu| gpu.ran())
        && render_device.is_some()
        && adapter_info.is_some();
    let fatal = runtime.fatal_error().cloned();
    let host_ready = host_ready_gate(
        model.ready,
        renderer_ready,
        halted,
        fatal.is_some() || host_state.failure_reported,
    );
    if let Some(fault) = fatal
        && !host_state.failure_reported
    {
        host_state.failure_reported = true;
        let reason = format!("normal runtime {}: {fault}", fault.code());
        (bridge.on_failure)(&reason);
    }
    if host_ready && !host_state.ready_reported {
        host_state.ready_reported = true;
        (bridge.on_ready)();
    }
    (bridge.on_ui)(&model, host_ready);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use d2s_bevy::classic::visual::{ClassicFallen1Mode, ClassicHeroMode, ClassicLiveProfile};
    use d2s_bevy::{
        ClassicBrowserPackPlan, ClassicLiveActorInfo, ClassicLiveActorRole,
        ClassicLiveRuntimeStatus, ClassicSceneError, PreparedClassicLiveScene,
    };
    use d2s_host::{NormalMoveInput, NormalOpeningChoice, NormalOpeningOfferFacts};

    use super::*;
    use crate::normal_runtime::{
        NORMAL_INPUT_QUEUE_CAPACITY, NORMAL_QUEUE_CAPACITY, NormalInputEvent, NormalKey,
        NormalUiModel, normal_scene_profile,
    };

    fn tick_duration() -> Duration {
        // Shortest Bevy nanosecond duration at or above exact 1/30 s rational.
        Duration::from_nanos(33_333_334)
    }

    fn real_pack_paths() -> Option<(PathBuf, PathBuf)> {
        let root = std::env::var_os("D2S_CLASSIC_ASSETS_ROOT")?;
        let root = PathBuf::from(root);
        let provenance = match std::env::var_os("D2S_CLASSIC_ASSETS_PROVENANCE") {
            Some(path) => PathBuf::from(path),
            None => root
                .parent()
                .map(|parent| parent.join("provenance.json"))
                .unwrap_or_else(|| root.join("provenance.json")),
        };
        Some((root, provenance))
    }

    fn read_relative_file(root: &std::path::Path, rel: &str) -> Vec<u8> {
        let mut path = root.to_path_buf();
        for component in rel.split('/') {
            path.push(component);
        }
        std::fs::read(&path).unwrap_or_else(|error| panic!("read {rel} from opt-in root: {error}"))
    }

    /// Drive the public live-scoped browser plan over the actual local pack
    /// (read-only) and verify the exact Rust-derived request set, including the
    /// STF-RN `.bin` counterparts and Fallen1 A1/A2 pages.
    fn prepare_real_live_scene_with_plan(
        root: &std::path::Path,
        provenance_path: &std::path::Path,
    ) -> PreparedClassicLiveScene {
        let provenance_bytes = std::fs::read(provenance_path).expect("read local provenance bytes");
        let mut plan = ClassicBrowserPackPlan::from_live_provenance_bytes(&provenance_bytes)
            .expect("initialize live browser pack plan");
        let mut requests = Vec::new();
        let mut batches = 0usize;
        loop {
            let pending = plan.pending_requests().expect("derive next live requests");
            if pending.is_empty() {
                break;
            }
            batches += 1;
            assert!(batches <= 3, "live plan derives in bounded phases");
            for request in pending {
                let rel = request.path.as_str().to_string();
                let bytes = read_relative_file(root, &rel);
                plan.stage_file(&request.path, &bytes)
                    .expect("stage exact source bytes");
                requests.push(rel);
            }
        }
        assert_eq!(batches, 3);
        assert_eq!(requests.len(), 30);
        let manifests: Vec<&str> = requests.iter().take(5).map(String::as_str).collect();
        assert_eq!(
            manifests,
            vec![
                "gear.json",
                "missiles.json",
                "monsters.json",
                "tiles.json",
                "timings.json"
            ]
        );
        assert!(
            requests
                .iter()
                .any(|path| path == "sprites/monsters/fallen1-A1.png")
        );
        assert!(
            requests
                .iter()
                .any(|path| path == "sprites/monsters/fallen1-A2.png")
        );
        for page in [
            "sprites/missiles/firebolt.png",
            "sprites/missiles/chargedbolt.png",
            "sprites/missiles/icebolt.png",
        ] {
            assert!(
                requests.iter().any(|path| path == page),
                "live plan requests closed projectile page {page}"
            );
        }
        let nu_bins = requests
            .iter()
            .filter(|path| {
                path.starts_with("sprites/gear/sorceress/")
                    && path.ends_with(".bin")
                    && path.contains("-NU-")
            })
            .count();
        let rn_bins = requests
            .iter()
            .filter(|path| {
                path.starts_with("sprites/gear/sorceress/")
                    && path.ends_with(".bin")
                    && path.contains("-RN-")
            })
            .count();
        assert!(
            rn_bins >= 1,
            "live plan must request STF-RN .bin counterparts"
        );
        assert_eq!(
            rn_bins, nu_bins,
            "STF-RN class counterparts match the NU sheet set"
        );
        for path in &requests {
            assert!(
                crate::protocol::pack_asset_url_path(path).is_ok(),
                "request has a bounded raw pack URL path: {path}"
            );
            assert!(
                crate::protocol::expected_mime_for_asset_path(path).is_ok(),
                "request has a typed MIME: {path}"
            );
        }
        plan.finish_live().expect("seal and prepare live scene")
    }

    struct AppHarness {
        app: App,
        input: NormalInputQueue,
    }

    impl AppHarness {
        fn new(prepared: PreparedClassicLiveScene) -> Self {
            let runtime = NormalRuntime::new().expect("fresh Normal runtime");
            Self::with_runtime(runtime, prepared)
        }

        fn with_runtime(runtime: NormalRuntime, prepared: PreparedClassicLiveScene) -> Self {
            Self::with_runtime_and_bridge(runtime, prepared, NormalHostBridge::noop())
        }

        fn with_runtime_and_bridge(
            runtime: NormalRuntime,
            prepared: PreparedClassicLiveScene,
            bridge: NormalHostBridge,
        ) -> Self {
            let input = NormalInputQueue::new();
            let app = build_normal_headless_app(
                runtime,
                prepared,
                normal_scene_profile(),
                bridge,
                input.clone(),
            )
            .expect("headless Normal app");
            Self { app, input }
        }

        fn update(&mut self, duration: Duration) {
            self.app
                .insert_resource(TimeUpdateStrategy::ManualDuration(duration));
            self.app.update();
        }

        fn key(&self, key: NormalKey, pressed: bool) -> bool {
            self.input.push(NormalInputEvent::Key { key, pressed })
        }

        fn runtime(&self) -> &NormalRuntime {
            self.app.world().resource::<NormalRuntime>()
        }

        fn runtime_mut<R>(&mut self, f: impl FnOnce(&mut NormalRuntime) -> R) -> R {
            let mut runtime = self.app.world_mut().resource_mut::<NormalRuntime>();
            f(&mut runtime)
        }

        fn live_status(&self) -> &ClassicLiveRuntimeStatus {
            self.app.world().resource::<ClassicLiveRuntimeStatus>()
        }

        fn live_active(&self) -> Option<d2s_bevy::ClassicLiveActiveInfo> {
            self.live_status().active().copied()
        }

        fn live_error(&self) -> Option<String> {
            self.live_status().error().map(ToString::to_string)
        }

        fn actor_profile(&mut self, role: ClassicLiveActorRole) -> Option<ClassicLiveProfile> {
            let world = self.app.world_mut();
            let mut query = world.query::<&ClassicLiveActorInfo>();
            query
                .iter(world)
                .find(|info| info.role == role)
                .map(|info| info.profile)
        }

        fn host_state(&self) -> &NormalHostState {
            self.app.world().resource::<NormalHostState>()
        }

        fn last_model(&self) -> Option<crate::normal_runtime::NormalUiModel> {
            self.runtime().last_ui_model().cloned()
        }

        /// Compute the validated UI model against the actual live scene
        /// status without running an app schedule update (for pre-resume /
        /// hidden readiness checks).
        fn ui_model_now(&mut self) -> NormalUiModel {
            let world = self.app.world_mut();
            let mut runtime = world
                .remove_resource::<NormalRuntime>()
                .expect("runtime resource present");
            let model = {
                let live = world.resource::<ClassicLiveRuntimeStatus>();
                runtime.ui_model(live)
            };
            world.insert_resource(runtime);
            model
        }
    }

    thread_local! {
        static TEST_DOCUMENT_VISIBLE: std::cell::Cell<u8> = const { std::cell::Cell::new(2) };
    }

    fn set_test_document_visibility(state: u8) {
        TEST_DOCUMENT_VISIBLE.with(|cell| cell.set(state));
    }

    /// Truthful typed visibility probe for the headless app test: `1` =
    /// hidden, `2` = visible, `0` = no probe (queued events only).
    fn test_visibility_probe() -> Option<bool> {
        TEST_DOCUMENT_VISIBLE.with(|cell| match cell.get() {
            0 => None,
            1 => Some(false),
            _ => Some(true),
        })
    }

    fn pick_key_for_choice(choice: NormalOpeningChoice) -> NormalKey {
        match choice.index() {
            0 => NormalKey::Digit1,
            1 => NormalKey::Digit2,
            2 => NormalKey::Digit3,
            other => panic!("unexpected choice index {other}"),
        }
    }

    fn opening_choice(runtime: &NormalRuntime) -> NormalOpeningChoice {
        match runtime
            .accepted_opening_offer_for_test()
            .expect("paired opening offer facts")
        {
            NormalOpeningOfferFacts::OpeningFirstPick(choices) => choices.choices()[0],
            other => panic!("expected OpeningFirstPick, got {other:?}"),
        }
    }

    #[test]
    fn host_ready_gate_requires_model_renderer_unhalted_and_no_fatal() {
        assert!(host_ready_gate(true, true, false, false));
        assert!(!host_ready_gate(false, true, false, false));
        assert!(!host_ready_gate(true, false, false, false));
        assert!(!host_ready_gate(true, true, true, false));
        assert!(!host_ready_gate(true, true, false, true));
        assert_eq!(
            NormalStartupError::Normal(crate::normal_runtime::NormalRuntimeError::InvalidSessionId)
                .code(),
            "NORMAL_INVALID_SESSION_ID"
        );
    }

    fn shape_provenance(manifests: &[(&str, &[u8])], media: &[(&str, u64)]) -> Vec<u8> {
        // Same canonical shape as the shared live-pack tests: sha256("{}") for
        // every two-byte manifest fixture, no real media bytes.
        let empty_sha = "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
        let manifest_json = manifests
            .iter()
            .map(|(path, bytes)| {
                format!(
                    r#"{{"path": "{path}", "bytes": {}, "sha256": "{empty_sha}"}}"#,
                    bytes.len()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let media_json = media
            .iter()
            .map(|(path, files)| format!(r#"{{"path": "{path}", "files": {files}}}"#))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            r#"{{
                "probe": "Matching player-owned CLASSIC-install bounded live fixture",
                "build_pin": {{"build": "test-build"}},
                "run_status": {{"exitCode": 0, "error": null}},
                "checks": {{
                    "all_selected_manifests_present_and_valid_json": true,
                    "all_selected_pinned_manifest_names_match": true
                }},
                "parts": [{{
                    "part": "Bounded live pack failure fixture",
                    "manifests": [{manifest_json}],
                    "media": [{media_json}]
                }}]
            }}"#
        )
        .into_bytes()
    }

    #[test]
    fn live_pack_failure_gate_is_typed_and_never_advances_or_seals() {
        // HTML provenance never initializes a live plan.
        let html_error = ClassicBrowserPackPlan::from_live_provenance_bytes(
            b"<!doctype html><p>not provenance</p>",
        )
        .err()
        .expect("HTML provenance rejected");
        let html_text = html_error.to_string();
        assert!(html_text.contains("provenance") || html_text.contains("unverified"));
        assert!(!html_text.contains("<!doctype"));

        // Missing manifest hash fails typed before any request.
        let full = shape_provenance(
            &[
                ("gear.json", b"{}"),
                ("missiles.json", b"{}"),
                ("monsters.json", b"{}"),
                ("tiles.json", b"{}"),
                ("timings.json", b"{}"),
            ],
            &[
                ("gear", 1),
                ("sprites/monsters", 1),
                ("tiles", 1),
                ("sprites/gear", 1),
            ],
        );
        let missing_hash = shape_provenance(
            &[
                ("monsters.json", b"{}"),
                ("tiles.json", b"{}"),
                ("timings.json", b"{}"),
            ],
            &[
                ("gear", 1),
                ("sprites/monsters", 1),
                ("tiles", 1),
                ("sprites/gear", 1),
            ],
        );
        let missing_error = ClassicBrowserPackPlan::from_live_provenance_bytes(&missing_hash)
            .err()
            .expect("missing manifest hash rejected");
        assert!(matches!(missing_error, ClassicSceneError::Asset(_)));
        assert!(
            missing_error.to_string().to_lowercase().contains("hash")
                || missing_error.to_string().contains("unverified")
        );

        // Corrupt (wrong hash) bytes are rejected atomically at staging.
        let mut plan = ClassicBrowserPackPlan::from_live_provenance_bytes(&full)
            .expect("valid-shape live plan initializes");
        let pending = plan.pending_requests().expect("initial manifest requests");
        assert_eq!(pending.len(), 5);
        assert!(pending.iter().all(|r| matches!(
            crate::protocol::expected_mime_for_asset_path(r.path.as_str()),
            Ok(crate::protocol::ExpectedMime::Json)
        )));
        let error = plan
            .stage_file(&pending[0].path, b"<!doctype html>")
            .expect_err("corrupt manifest bytes fail hash verification");
        assert!(matches!(error, ClassicSceneError::Asset(_)));
        assert_eq!(plan.staged_total_bytes(), 0);
        assert!(!plan.is_sealed());
        assert_eq!(
            plan.phase(),
            d2s_bevy::ClassicBrowserPackPhase::TopLevelManifests
        );

        // Probe-scoped plan refuses live finish typed (never a silent fallback).
        let probe =
            ClassicBrowserPackPlan::from_provenance_bytes(&full).expect("probe plan initializes");
        let scope_error = probe
            .finish_live()
            .expect_err("probe scope rejects finish_live");
        assert!(scope_error.to_string().contains("live-scoped"));
    }

    #[test]
    fn live_request_mime_mapping_covers_extra_rn_stf_and_fallen_attack_pages() {
        use crate::protocol::{ExpectedMime, expected_mime_for_asset_path};
        assert_eq!(
            expected_mime_for_asset_path("gear/sorceress.json").unwrap(),
            ExpectedMime::Json
        );
        assert_eq!(
            expected_mime_for_asset_path("sprites/gear/sorceress/RA-LIT-RN-STF.bin").unwrap(),
            ExpectedMime::OctetStream
        );
        assert_eq!(
            expected_mime_for_asset_path("sprites/monsters/fallen1-A1.png").unwrap(),
            ExpectedMime::Png
        );
        assert_eq!(
            expected_mime_for_asset_path("sprites/monsters/fallen1-A2.png").unwrap(),
            ExpectedMime::Png
        );
        assert!(expected_mime_for_asset_path("sprites/monsters/fallen1-A3.dat").is_err());
    }

    /// Opt-in real-pack headless app test: real prepared live scene + real
    /// ordered Bevy systems, opening hand pick, movement, pause/resume and
    /// inevitable Fallen1 timed attacks rendered as real A1/A2 (never NU
    /// fallback). Skips when `D2S_CLASSIC_ASSETS_ROOT` is unset (no media
    /// bytes are embedded or committed).
    #[test]
    fn real_pack_opt_in_headless_normal_flow_opening_movement_pause_and_attack() {
        let Some((root, provenance)) = real_pack_paths() else {
            eprintln!(
                "skipped real_pack_opt_in_headless_normal_flow_opening_movement_pause_and_attack: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let prepared = prepare_real_live_scene_with_plan(&root, &provenance);
        let mut h = AppHarness::new(prepared);

        // First headless frame: zero delta establishes the tick-0 HUD keyframe
        // and renders the two real actors in the live Classic scene.
        h.update(Duration::ZERO);
        {
            let runtime = h.runtime();
            let report = runtime.last_window_report().expect("tick 0 window report");
            assert_eq!(report.tick, 0);
            assert_eq!(report.planned_ticks, 0);
            assert_eq!(report.published_snapshot.map(|s| s.seq), Some(1));
            assert_eq!(runtime.session_tick(), 0);
            assert!(runtime.selected_opening_skill().is_none());
            let adapter = runtime.adapter_status();
            assert_eq!(adapter.accepted_snapshot.map(|s| s.seq), Some(1));
            assert_eq!(adapter.stats.cursor_rejections, 0);
            assert_eq!(adapter.stats.mapping_errors, 0);
            assert!(adapter.latch_error.is_none());
        }
        {
            let active = h.live_active().expect("live scene active");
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
            assert!(h.live_error().is_none());
        }
        let model0 = {
            let runtime = h.runtime();
            let model = runtime.last_ui_model().expect("ui model tick 0");
            assert_eq!(model.screen_class, Some(d2s_bevy::UiScreenClass::Hud));
            assert!(
                !model.ready,
                "first HUD without selected skill is not ready"
            );
            model
        };
        assert!(model0.hud_text.contains("skill=none"));
        // Even though the Normal model is not ready yet, the real renderer
        // latch is absent in this headless app so host readiness is never
        // reported from data alone.
        assert!(!h.host_state().ready_reported);

        // Tick 1 opens the canonical first hand; real live scene active on the
        // accepted snapshot, semantic ready => model ready, but GPU latch still
        // gates host readiness.
        h.update(tick_duration());
        assert_eq!(h.runtime().session_tick(), 1);
        assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
        let choice = opening_choice(h.runtime());
        let skill = choice.skill();
        let model1 = h.last_model().expect("ui model tick 1");
        assert_eq!(model1.screen_class, Some(d2s_bevy::UiScreenClass::LevelUp));
        assert!(
            model1.ready,
            "matching opening hand + active live scene is ready"
        );
        assert!(model1.hud_text.contains("OPENING FIRST HAND"));
        assert!(
            !h.host_state().ready_reported,
            "headless app has no real GPU latch, so host readiness must stay false"
        );
        let active1 = h.live_active().expect("live active on opening hand");
        assert_eq!(
            active1.snapshot,
            h.runtime().adapter_status().accepted_snapshot.unwrap()
        );

        // Pick the actual displayed opening card (no hardcoded Fire index).
        assert!(h.key(pick_key_for_choice(choice), true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_tick(), 1);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(h.runtime().selected_opening_skill(), Some(skill));
        let model2 = h.last_model().expect("ui model after pick");
        assert_eq!(model2.screen_class, Some(d2s_bevy::UiScreenClass::Hud));
        assert!(
            model2.ready,
            "HUD with known selected skill + live active is ready"
        );
        assert!(model2.hud_text.contains(skill.name()));
        assert!(!h.host_state().ready_reported);
        assert!(h.live_error().is_none());

        // Real movement through the host command path updates the projected
        // position and selects the real STF-RN run profile in the live scene.
        assert!(h.key(NormalKey::D, true));
        h.update(Duration::ZERO);
        h.update(tick_duration());
        let (x1, _) = h.runtime().hero_position_raw();
        assert!(x1 > 0, "hero moved east through real commands: {x1}");
        assert!(matches!(
            h.runtime().hero_motion_stage(),
            d2s_sim::movement::MotionStage::Direction(_)
        ));
        {
            let active = h.live_active().expect("live active while moving");
            assert_eq!(
                active.hero_profile,
                ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run)
            );
            assert_eq!(
                active.hero_profile,
                d2s_bevy::classic::visual::ClassicLiveProfile::sorceress_empty(
                    ClassicHeroMode::Run
                )
            );
            assert!(h.live_error().is_none());
        }
        assert_eq!(
            h.actor_profile(ClassicLiveActorRole::Hero),
            Some(ClassicLiveProfile::sorceress_empty(ClassicHeroMode::Run))
        );
        assert_eq!(
            h.actor_profile(ClassicLiveActorRole::Fallen1),
            Some(ClassicLiveProfile::fallen1(ClassicFallen1Mode::Nu))
        );

        // Stop and pause freeze the current tick/position; resume stays at the
        // same tick before the next ordinary window ticks once.
        assert!(h.key(NormalKey::D, false));
        h.update(Duration::ZERO);
        h.update(tick_duration());
        let pause_tick = h.runtime().session_tick();
        let pause_pos = h.runtime().hero_position_raw();
        assert!(h.key(NormalKey::Escape, true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "paused");
        h.update(tick_duration());
        assert_eq!(h.runtime().session_tick(), pause_tick);
        assert_eq!(h.runtime().hero_position_raw(), pause_pos);
        let model_pause = h.last_model().expect("pause ui model");
        assert_eq!(
            model_pause.screen_class,
            Some(d2s_bevy::UiScreenClass::Pause)
        );
        assert!(model_pause.ready);
        h.update(tick_duration());
        assert_eq!(h.runtime().session_tick(), pause_tick);
        assert_eq!(h.runtime().hero_position_raw(), pause_pos);
        assert!(h.key(NormalKey::Escape, true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(h.runtime().session_tick(), pause_tick);
        h.update(tick_duration());
        assert_eq!(h.runtime().session_tick(), pause_tick + 1);
        assert!(h.runtime().fatal_error().is_none());
        assert!(h.live_error().is_none());

        // Ordinary bounded combat ticks with the canonical fixture keep the
        // real live scene healthy and the accepted presentation ready (the
        // always-armed auto-cast is untouched; no scroll/cast input exists).
        for _ in 0..40 {
            h.update(tick_duration());
            assert!(
                h.live_error().is_none(),
                "live renderer must not fail: {:?}",
                h.live_error()
            );
            assert!(
                h.runtime().fatal_error().is_none(),
                "runtime must not fault: {:?}",
                h.runtime().fatal_error()
            );
        }
        let model_end = h.last_model().expect("ui model after combat");
        assert!(
            model_end.ready,
            "real live scene + accepted HUD stays ready during bounded combat"
        );
        assert!(h.live_active().is_some());
    }

    /// Opt-in real-pack attack renderer proof using the bounded melee-contact
    /// Fallen fixture: host protocol v4 TimedAttack metadata must select real
    /// Fallen1 A1/A2 frames in the Classic live scene (never NU or a typed
    /// unsupported fallback), without changing authority from renderer time.
    #[test]
    fn real_pack_opt_in_melee_fixture_fallen_timed_attack_renders_real_a1_or_a2() {
        let Some((root, provenance)) = real_pack_paths() else {
            eprintln!(
                "skipped real_pack_opt_in_melee_fixture_fallen_timed_attack_renders_real_a1_or_a2: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let prepared = prepare_real_live_scene_with_plan(&root, &provenance);
        let spawn = d2s_sim::normal_world::StagedSpawnRequest::new(
            d2s_sim::monster::MonsterId::new(1),
            d2s_sim::monster::MonsterKind::Fallen1,
            d2s_sim::projection::WorldPosition::from_units(0, 25).expect("bounded melee contact"),
            d2s_sim::projection::WorldFacing::NORTH,
        );
        let fixture = d2s_sim::game::NormalStagedFixture::canonical_first_hand(vec![spawn]);
        let runtime = NormalRuntime::new_with_fixture_for_test(fixture).expect("melee runtime");
        let mut h = AppHarness::with_runtime(runtime, prepared);
        h.update(Duration::ZERO);
        let mut picked = false;
        let mut saw_attack: Option<ClassicLiveProfile> = None;
        let mut timed_seen = false;
        for _ in 0..120 {
            h.update(tick_duration());
            assert!(h.live_error().is_none(), "live error: {:?}", h.live_error());
            assert!(h.runtime().fatal_error().is_none());
            if !picked && h.runtime().session_play_state_name() == "level_up_opening" {
                let choice = opening_choice(h.runtime());
                assert!(h.key(pick_key_for_choice(choice), true));
                h.update(Duration::ZERO);
                picked = true;
            }
            let Some(active) = h.live_active() else {
                continue;
            };
            let Some(profile) = active.fallen1_profile else {
                continue;
            };
            if matches!(
                profile,
                ClassicLiveProfile::Fallen1 {
                    mode: ClassicFallen1Mode::Attack1 | ClassicFallen1Mode::Attack2
                }
            ) {
                saw_attack = Some(profile);
                let world = h.app.world_mut();
                let mut query = world.query::<&ClassicLiveActorInfo>();
                let fallen = query
                    .iter(world)
                    .find(|info| info.role == ClassicLiveActorRole::Fallen1)
                    .expect("real Fallen actor rendered");
                assert_eq!(fallen.profile, profile);
                assert_eq!(fallen.frame, active.fallen1_frame.unwrap_or(u32::MAX));
                let timed = fallen
                    .animation
                    .timed_attack_state()
                    .expect("protocol v4 TimedAttack metadata preserved on the actor");
                let (frames, event) = match profile {
                    ClassicLiveProfile::Fallen1 {
                        mode: ClassicFallen1Mode::Attack1,
                    } => (10, 7),
                    ClassicLiveProfile::Fallen1 {
                        mode: ClassicFallen1Mode::Attack2,
                    } => (15, 8),
                    _ => unreachable!(),
                };
                assert_eq!(timed.frames_per_direction, frames);
                assert_eq!(timed.event_frame, event);
                timed_seen = true;
                break;
            }
        }
        assert!(
            saw_attack.is_some() && timed_seen,
            "melee-contact Fallen attack must render real A1/A2 with TimedAttack metadata"
        );
        assert!(h.live_error().is_none());
    }

    /// Opt-in real-pack Bevy app harness regression for the queue-overflow
    /// defect: 65 synchronous `keydown KeyD` fill the bounded queue, the
    /// trailing `keyup KeyD` is dropped. Retained movement edges must not
    /// become new movement; the retained focus loss must be published; one
    /// canonical Stop must be queued at the accepted latest UI revision; the
    /// hero must not move while ticks continue (no fake pause); the overflow
    /// diagnostic must not be cleared; and a later explicit press recovers
    /// with a fresh command id.
    #[test]
    fn real_pack_opt_in_app_harness_overflow_lost_release_stops_and_preserves_focus() {
        let Some((root, provenance)) = real_pack_paths() else {
            eprintln!(
                "skipped real_pack_opt_in_app_harness_overflow_lost_release_stops_and_preserves_focus: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let prepared = prepare_real_live_scene_with_plan(&root, &provenance);
        let mut h = AppHarness::new(prepared);
        h.update(Duration::ZERO);
        h.update(tick_duration());
        assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
        let choice = opening_choice(h.runtime());
        assert!(h.key(pick_key_for_choice(choice), true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(h.runtime().session_tick(), 1);
        let accepted_revision = h
            .runtime()
            .adapter_status()
            .last_ui
            .as_ref()
            .expect("accepted HUD ui")
            .revision;
        let before_tick = h.runtime().session_tick();
        let before_pos = h.runtime().hero_position_raw();
        let before_id = h.runtime().next_command_id_raw();
        assert_eq!(h.runtime().pending_input_count(), 0);

        // Exact Chromium reproducer order: 64 keydowns fill capacity, the
        // 65th keydown and the trailing keyup are dropped (overflow latched),
        // and a focus-loss event arrives while the queue is full.
        for index in 0..(NORMAL_INPUT_QUEUE_CAPACITY + 1) {
            let accepted = h.input.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: true,
            });
            assert_eq!(
                accepted,
                index < NORMAL_INPUT_QUEUE_CAPACITY,
                "queue accepts exactly capacity keydowns"
            );
        }
        assert!(h.input.push(NormalInputEvent::Focus { focused: false }));
        assert!(
            !h.input.push(NormalInputEvent::Key {
                key: NormalKey::D,
                pressed: false
            }),
            "trailing keyup is dropped while full; overflow latched"
        );
        let (events, overflowed) = h.input.drain();
        assert!(overflowed);
        assert_eq!(events.len(), NORMAL_INPUT_QUEUE_CAPACITY + 1);
        assert_eq!(
            events[NORMAL_INPUT_QUEUE_CAPACITY],
            NormalInputEvent::Focus { focused: false }
        );
        // Drain retained events, process each then reconcile overflow exactly
        // as the app Input system does.
        h.runtime_mut(|runtime| runtime.process_input_batch(events, overflowed, None));

        // Before movement/advance: the canonical movement decision is Stop
        // targeting the accepted latest UI revision; no Move remained.
        {
            let runtime = h.runtime();
            assert!(runtime.fatal_error().is_none());
            assert!(!runtime.accepts_new_key_presses(), "focus loss preserved");
            assert_eq!(runtime.held_raw_vector_for_test(), (0, 0));
            assert_eq!(
                runtime.held_canonical_move_input_for_test().unwrap(),
                NormalMoveInput::stop()
            );
            let pending: Vec<_> = runtime.pending_inputs_for_test();
            assert_eq!(pending.len(), 1);
            assert!(matches!(
                pending[0].action,
                d2s_host::NormalCommandAction::Move(NormalMoveInput::Stop)
            ));
            assert_eq!(
                pending[0].expected_ui_revision,
                d2s_sim::projection::UiRevision::new(accepted_revision).ok()
            );
            assert_eq!(runtime.next_command_id_raw(), before_id + 1);
            assert_eq!(
                runtime.visible_error().map(NormalRuntimeError::code),
                Some("NORMAL_INPUT_QUEUE_OVERFLOW")
            );
            assert_eq!(runtime.session_tick(), before_tick);
            assert_eq!(runtime.hero_position_raw(), before_pos);
        }

        // Zero-delta app update: Input system drains empty queue, Advance
        // commits the canonical Stop with zero ticks.
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().pending_input_count(), 0);
        assert_eq!(h.runtime().session_tick(), before_tick);
        assert_eq!(h.runtime().hero_position_raw(), before_pos);
        // Ordinary tick: ticks advance (no fake Pause/freeze), hero stays put.
        h.update(tick_duration());
        assert_eq!(h.runtime().session_tick(), before_tick + 1);
        assert_eq!(h.runtime().hero_position_raw(), before_pos);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(
            h.runtime()
                .adapter_status()
                .last_ui
                .as_ref()
                .unwrap()
                .semantic
                .clone()
                .map(|s| s.class()),
            Some(d2s_bevy::UiScreenClass::Hud),
            "overflow must not fake a pause screen"
        );
        assert_eq!(
            h.runtime().visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_INPUT_QUEUE_OVERFLOW"),
            "overflow diagnostic not silently cleared by Stop dispatch"
        );
        assert!(h.live_error().is_none());
        let model = h.last_model().expect("ui model");
        let _ = model;
        assert!(h.runtime().fatal_error().is_none());

        // Focus regained; a later explicit valid keypress recovers with a
        // fresh command id and moves normally; release stops it again.
        h.input.push(NormalInputEvent::Focus { focused: true });
        h.update(Duration::ZERO);
        let recovery_id = h.runtime().next_command_id_raw();
        assert_eq!(recovery_id, before_id + 1);
        assert!(h.key(NormalKey::D, true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().next_command_id_raw(), recovery_id + 1);
        assert_eq!(
            h.runtime().visible_error().map(NormalRuntimeError::code),
            None
        );
        h.update(tick_duration());
        let moved_pos = h.runtime().hero_position_raw();
        assert!(moved_pos.0 > before_pos.0, "valid press moves normally");
        assert!(h.key(NormalKey::D, false));
        h.update(Duration::ZERO);
        h.update(tick_duration());
        let stopped_pos = h.runtime().hero_position_raw();
        h.update(tick_duration());
        assert_eq!(h.runtime().hero_position_raw(), stopped_pos);
        assert!(h.live_error().is_none());
    }
    /// Opt-in real-pack headless app regression for tick-0 readiness: Escape
    /// before the opening selection must never enter a legal-looking Pause
    /// and must never signal readiness.
    #[test]
    fn real_pack_opt_in_headless_tick_zero_escape_is_rejected_and_never_pauses() {
        let Some((root, provenance)) = real_pack_paths() else {
            eprintln!(
                "skipped real_pack_opt_in_headless_tick_zero_escape_is_rejected_and_never_pauses: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let prepared = prepare_real_live_scene_with_plan(&root, &provenance);
        let mut h = AppHarness::new(prepared);
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(h.runtime().session_tick(), 0);
        assert!(h.runtime().selected_opening_skill().is_none());
        let model0 = h.last_model().expect("tick-0 ui model");
        assert_eq!(model0.screen_class, Some(d2s_bevy::UiScreenClass::Hud));
        assert!(
            !model0.ready,
            "tick-0 HUD without selected skill is not ready"
        );
        assert!(!h.host_state().ready_reported);

        assert!(h.key(NormalKey::Escape, true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(h.runtime().session_tick(), 0);
        assert!(h.runtime().pending_input_count() == 0);
        assert!(h.runtime().fatal_error().is_none());
        assert_eq!(
            h.runtime().visible_error().map(NormalRuntimeError::code),
            Some("NORMAL_OPENING_SELECTION_REQUIRED")
        );
        let model1 = h.last_model().expect("ui model after rejected escape");
        assert_eq!(model1.screen_class, Some(d2s_bevy::UiScreenClass::Hud));
        assert!(!model1.ready);
        assert!(!h.host_state().ready_reported);

        // A further tick still opens the real first hand (no Pause state).
        h.update(tick_duration());
        assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
        assert_eq!(
            h.last_model().unwrap().screen_class,
            Some(d2s_bevy::UiScreenClass::LevelUp)
        );
    }

    /// Opt-in real-pack headless app regression for hidden-tab readiness:
    /// the truthful visibility probe alone (no queued Visibility event) hides
    /// the runtime, stops ticking, reports model readiness false even with the
    /// validated live snapshot active, and refuses to report ready until the
    /// first visible frame's mandatory `0.0` resume window has run.
    #[test]
    fn real_pack_opt_in_headless_hidden_tab_clears_readiness_and_requires_zero_window_resume() {
        let Some((root, provenance)) = real_pack_paths() else {
            eprintln!(
                "skipped real_pack_opt_in_headless_hidden_tab_clears_readiness_and_requires_zero_window_resume: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let prepared = prepare_real_live_scene_with_plan(&root, &provenance);
        set_test_document_visibility(2);
        let runtime = NormalRuntime::new().expect("fresh Normal runtime");
        let bridge = NormalHostBridge {
            visibility: test_visibility_probe,
            ..NormalHostBridge::noop()
        };
        let mut h = AppHarness::with_runtime_and_bridge(runtime, prepared, bridge);
        h.update(Duration::ZERO);
        h.update(tick_duration());
        let choice = opening_choice(h.runtime());
        assert!(h.key(pick_key_for_choice(choice), true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        let tick_ready = h.runtime().session_tick();
        let pos_ready = h.runtime().hero_position_raw();
        let model_ready = h.last_model().expect("ready ui model");
        assert!(model_ready.ready, "visible live HUD is ready before hiding");
        assert_eq!(model_ready.screen_class, Some(d2s_bevy::UiScreenClass::Hud));
        let active_snapshot = h.live_active().expect("live active").snapshot;
        assert_eq!(
            active_snapshot,
            h.runtime().adapter_status().accepted_snapshot.unwrap()
        );

        // Hide through the truthful host probe only; no queued Visibility
        // event is emitted (simulates a lost visibility event too).
        set_test_document_visibility(1);
        let calls_before_hidden = h.runtime().window_calls();
        h.update(Duration::ZERO);
        assert!(!h.runtime().visible_for_test());
        assert_eq!(h.runtime().window_calls(), calls_before_hidden);
        assert_eq!(h.runtime().session_tick(), tick_ready);
        assert_eq!(h.runtime().hero_position_raw(), pos_ready);
        let hidden_model = h.last_model().expect("hidden ui model");
        assert!(!hidden_model.ready, "model never ready while hidden");
        assert_eq!(
            hidden_model.screen_class,
            Some(d2s_bevy::UiScreenClass::Hud)
        );
        // Another hidden update with a large delta neither ticks nor bursts.
        h.update(tick_duration());
        assert_eq!(h.runtime().window_calls(), calls_before_hidden);
        assert_eq!(h.runtime().session_tick(), tick_ready);
        assert!(!h.last_model().unwrap().ready);
        assert!(h.live_error().is_none());

        // A stale queued Visibility{true} cannot contradict the truthful
        // hidden probe.
        assert!(h.input.push(NormalInputEvent::Visibility { visible: true }));
        h.update(Duration::ZERO);
        assert!(!h.runtime().visible_for_test());
        assert!(!h.last_model().unwrap().ready);
        assert_eq!(h.runtime().window_calls(), calls_before_hidden);

        // Become visible in the probe. Merely observing visibility true before
        // the mandatory zero-window resume must not report ready.
        set_test_document_visibility(2);
        h.runtime_mut(|runtime| runtime.observe_visibility(true));
        assert!(h.runtime().resume_after_hidden_for_test());
        let pre_resume_model = h.ui_model_now();
        assert!(
            !pre_resume_model.ready,
            "not ready from a merely observed visibility flag before zero-window resume"
        );

        // First visible frame (even with a full ordinary delta) feeds exactly
        // one `0.0` resume window: no tick advance/no hidden burst; readiness
        // returns only because the model is genuinely computed ready again.
        h.update(tick_duration());
        assert_eq!(
            h.runtime().session_tick(),
            tick_ready,
            "first visible frame is the 0.0 resume window"
        );
        assert_eq!(h.runtime().window_calls(), calls_before_hidden + 1);
        assert_eq!(h.runtime().hero_position_raw(), pos_ready);
        let resumed_model = h.last_model().expect("resumed ui model");
        assert!(
            resumed_model.ready,
            "genuine validated model ready again after zero-window resume"
        );
        assert_eq!(
            resumed_model.screen_class,
            Some(d2s_bevy::UiScreenClass::Hud)
        );
        assert_eq!(
            h.live_active().expect("live active").snapshot,
            active_snapshot
        );
        assert!(h.live_error().is_none());

        // Next ordinary visible frame advances normally from the same state.
        h.update(tick_duration());
        assert_eq!(h.runtime().session_tick(), tick_ready + 1);
        assert!(h.runtime().fatal_error().is_none());
        assert!(h.live_error().is_none());
    }
    /// Opt-in real-pack app-level regression for the exact reported defect:
    /// the mandatory post-hidden 0.0 resume window must stay pending across a
    /// typed PresentationQueueFull backpressure, and the first SUCCESSFUL
    /// visible window must be the zero-tick resume window (readiness may only
    /// reassert after that), followed by an ordinary bounded frame.
    #[test]
    fn real_pack_opt_in_app_harness_resume_requirement_survives_queue_full() {
        let Some((root, provenance)) = real_pack_paths() else {
            eprintln!(
                "skipped real_pack_opt_in_app_harness_resume_requirement_survives_queue_full: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let prepared = prepare_real_live_scene_with_plan(&root, &provenance);
        set_test_document_visibility(2);
        let runtime = NormalRuntime::new().expect("fresh Normal runtime");
        let bridge = NormalHostBridge {
            visibility: test_visibility_probe,
            ..NormalHostBridge::noop()
        };
        let mut h = AppHarness::with_runtime_and_bridge(runtime, prepared, bridge);

        // Reach the real playing HUD at tick 1 through the public session
        // path (actual displayed opening choice, no mocked authority).
        h.update(Duration::ZERO);
        h.update(tick_duration());
        assert_eq!(h.runtime().session_play_state_name(), "level_up_opening");
        let choice = opening_choice(h.runtime());
        let chosen_skill = choice.skill();
        assert!(h.key(pick_key_for_choice(choice), true));
        h.update(Duration::ZERO);
        assert_eq!(h.runtime().session_play_state_name(), "playing");
        assert_eq!(h.runtime().session_tick(), 1);
        assert_eq!(h.runtime().selected_opening_skill(), Some(chosen_skill));
        let ready_model = h.last_model().expect("ready hud model");
        assert!(ready_model.ready, "pre-hide playing HUD is genuinely ready");
        assert_eq!(ready_model.screen_class, Some(d2s_bevy::UiScreenClass::Hud));

        // Fill the real bounded presentation queues through bounded windows
        // without running the render consumer (8 windows = capacity).
        let mut runtime = h
            .app
            .world_mut()
            .remove_resource::<NormalRuntime>()
            .expect("runtime resource present");
        {
            let world = h.app.world();
            let live = world.resource::<ClassicLiveRuntimeStatus>();
            let queued_before = runtime.frames_queued_total();
            for _ in 0..NORMAL_QUEUE_CAPACITY {
                let report = runtime
                    .advance_frame(tick_duration().as_secs_f64(), live)
                    .expect("bounded tick window publishes a pair")
                    .expect("visible report");
                assert_eq!(report.ticks_executed, 1);
            }
            assert_eq!(
                runtime.frames_queued_total(),
                queued_before + NORMAL_QUEUE_CAPACITY as u64,
                "exactly the bounded capacity was filled"
            );
        }
        let tick_full = runtime.session_tick();
        assert_eq!(tick_full, 1 + NORMAL_QUEUE_CAPACITY as u64);
        let pos_full = runtime.hero_position_raw();
        let id_full = runtime.next_command_id_raw();
        let pending_full = runtime.pending_input_count();
        let calls_full = runtime.window_calls();
        let queued_full = runtime.frames_queued_total();
        let draws_full = runtime.session_draws_for_test();
        let rng_full = runtime.rng_snapshots_for_test();
        let accepted_full = runtime.adapter_status().accepted_snapshot;
        assert_eq!(pending_full, 0);
        // After the direct fills the accepted frontend revision is stale
        // relative to the advanced authority tick, so the model is already
        // false here; the genuine pre-hide ready state was asserted above
        // before filling. Readiness must stay false across hide/show, the
        // queue-full failures and the hidden drain until the mandatory resume
        // window succeeds.
        let filled_model_ready = {
            let world = h.app.world();
            let live = world.resource::<ClassicLiveRuntimeStatus>();
            runtime.ui_model(live).ready
        };
        assert!(
            !filled_model_ready,
            "stale accepted UI revision after fill is not ready"
        );

        // Hide and show: mandatory zero-second resume window is pending.
        runtime.observe_visibility(false);
        assert!(!runtime.visible_for_test());
        {
            let world = h.app.world();
            let live = world.resource::<ClassicLiveRuntimeStatus>();
            assert!(!runtime.ui_model(live).ready, "hidden model never ready");
        }
        runtime.observe_visibility(true);
        assert!(runtime.visible_for_test());
        assert!(runtime.resume_after_hidden_for_test());

        // First visible attempt hits typed PresentationQueueFull backpressure:
        // authority/tick/position/snapshot unchanged and the resume
        // requirement MUST remain pending, so readiness stays false.
        {
            let world = h.app.world();
            let live = world.resource::<ClassicLiveRuntimeStatus>();
            let error = runtime
                .advance_frame(tick_duration().as_secs_f64(), live)
                .expect_err("queues full backpressures the first visible attempt");
            assert!(matches!(
                error,
                NormalRuntimeError::PresentationQueueFull { .. }
            ));
            assert!(error.is_non_fatal_input());
            assert!(runtime.fatal_error().is_none());
            assert_eq!(runtime.session_tick(), tick_full);
            assert_eq!(runtime.hero_position_raw(), pos_full);
            assert_eq!(runtime.window_calls(), calls_full);
            assert_eq!(runtime.frames_queued_total(), queued_full);
            assert_eq!(runtime.next_command_id_raw(), id_full);
            assert_eq!(runtime.pending_input_count(), pending_full);
            assert_eq!(runtime.session_draws_for_test(), draws_full);
            assert_eq!(runtime.rng_snapshots_for_test(), rng_full);
            assert_eq!(runtime.adapter_status().accepted_snapshot, accepted_full);
            assert_eq!(runtime.selected_opening_skill(), Some(chosen_skill));
            assert!(
                runtime.visible_for_test(),
                "truthful visibility still visible"
            );
            assert!(
                runtime.resume_after_hidden_for_test(),
                "queue-full error must not consume the resume requirement"
            );
            assert!(
                !runtime.ui_model(live).ready,
                "no readiness may reassert before the mandatory resume window succeeds"
            );
        }
        // Second consecutive typed failure behaves identically.
        {
            let world = h.app.world();
            let live = world.resource::<ClassicLiveRuntimeStatus>();
            let second = runtime
                .advance_frame(tick_duration().as_secs_f64(), live)
                .expect_err("still full");
            assert!(matches!(
                second,
                NormalRuntimeError::PresentationQueueFull { .. }
            ));
            assert_eq!(runtime.session_tick(), tick_full);
            assert!(runtime.resume_after_hidden_for_test());
        }

        // Reinsert the runtime and drain both paired presentation sources
        // through the real app pipeline while hidden (hidden frames skip the
        // authoritative window; ApplyFrames consumes one pair per update).
        h.app.world_mut().insert_resource(runtime);
        assert!(h.runtime().resume_after_hidden_for_test());
        set_test_document_visibility(1);
        let calls_before_drain = h.runtime().window_calls();
        for _ in 0..NORMAL_QUEUE_CAPACITY {
            h.update(Duration::ZERO);
        }
        assert_eq!(
            h.runtime().window_calls(),
            calls_before_drain,
            "hidden drain updates execute no authoritative window"
        );
        assert_eq!(h.runtime().session_tick(), tick_full);
        assert_eq!(h.runtime().hero_position_raw(), pos_full);
        assert_eq!(h.runtime().pending_input_count(), 0);
        assert_eq!(h.runtime().next_command_id_raw(), id_full);
        assert!(
            h.runtime().resume_after_hidden_for_test(),
            "hidden drain must not consume the resume requirement"
        );
        assert!(
            !h.last_model().expect("hidden model").ready,
            "no readiness while hidden even after queues drained"
        );
        {
            let live = h.app.world().resource::<ClassicLiveRuntimeStatus>();
            let active = live
                .active()
                .expect("live scene caught up to queued frames");
            assert_eq!(
                Some(active.snapshot),
                h.runtime().adapter_status().accepted_snapshot
            );
            assert_eq!(active.snapshot.seq, h.runtime().frames_queued_total());
            assert!(h.runtime().fatal_error().is_none());
        }

        // Show again. The first visible app update (full ordinary delta) must
        // run the mandatory 0.0 resume window: planned 0, executed 0, tick
        // unchanged, no publication, resume requirement cleared. Readiness
        // may reassert only now because the validated model is genuinely ready.
        set_test_document_visibility(2);
        let calls_before_resume = h.runtime().window_calls();
        let frames_before_resume = h.runtime().frames_queued_total();
        h.update(tick_duration());
        assert_eq!(h.runtime().window_calls(), calls_before_resume + 1);
        assert_eq!(h.runtime().session_tick(), tick_full);
        assert_eq!(h.runtime().hero_position_raw(), pos_full);
        assert_eq!(h.runtime().pending_input_count(), 0);
        assert_eq!(h.runtime().next_command_id_raw(), id_full);
        assert_eq!(h.runtime().frames_queued_total(), frames_before_resume);
        let resume_report = h.runtime().last_window_report().cloned().expect("report");
        assert_eq!(resume_report.planned_ticks, 0);
        assert_eq!(resume_report.ticks_executed, 0);
        assert_eq!(resume_report.tick, tick_full);
        assert_eq!(resume_report.published_snapshot, None);
        assert!(!h.runtime().resume_after_hidden_for_test());
        assert!(h.runtime().visible_for_test());
        assert_eq!(h.runtime().selected_opening_skill(), Some(chosen_skill));
        assert_eq!(h.runtime().session_draws_for_test(), draws_full);
        assert!(h.runtime().fatal_error().is_none());
        assert!(h.live_error().is_none());
        let resumed_model = h.last_model().expect("resumed model");
        assert!(
            resumed_model.ready,
            "genuine model ready again only after successful zero-window resume"
        );
        assert_eq!(
            resumed_model.screen_class,
            Some(d2s_bevy::UiScreenClass::Hud)
        );
        assert_eq!(
            h.live_active().expect("live active").snapshot.seq,
            frames_before_resume,
            "live scene active on the last queued snapshot without a new publication"
        );
        assert_eq!(resumed_model.accepted_tick, Some(tick_full));

        // Next ordinary bounded visible window advances exactly one tick.
        let calls_after_resume = h.runtime().window_calls();
        h.update(tick_duration());
        assert_eq!(h.runtime().window_calls(), calls_after_resume + 1);
        assert_eq!(h.runtime().session_tick(), tick_full + 1);
        assert_eq!(h.runtime().hero_position_raw(), pos_full);
        assert!(h.runtime().fatal_error().is_none());
        assert!(h.live_error().is_none());
        assert!(h.last_model().expect("model").ready);
    }
}
