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
    NormalInputEvent, NormalInputQueue, NormalRuntime, NormalRuntimeError, NormalUiModel,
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

impl NormalHostBridge {
    /// No-op host bridge for headless native tests.
    #[cfg(test)]
    pub const fn noop() -> Self {
        Self {
            on_ready: noop_ready,
            on_failure: noop_failure,
            on_ui: noop_ui,
            halted: never_halted,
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
    let plugin =
        ClassicLiveScenePlugin::new(prepared, profile).map_err(NormalStartupError::ClassicLive)?;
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

fn normal_input_system(input_queue: Res<NormalInputQueue>, mut runtime: ResMut<NormalRuntime>) {
    let (events, overflowed) = input_queue.drain();
    if overflowed {
        runtime.note_input_overflow();
    }
    for event in events {
        match event {
            NormalInputEvent::Key { key, pressed } => {
                // Input faults are bounded non-fatal diagnostics handled inside
                // the runtime; a fatal runtime error is latched and returned on
                // later calls.
                let _ = runtime.handle_key_event(key, pressed);
            }
            NormalInputEvent::Focus { focused } => runtime.observe_focus(focused),
            NormalInputEvent::Visibility { visible } => runtime.observe_visibility(visible),
        }
    }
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
    use d2s_host::{NormalOpeningChoice, NormalOpeningOfferFacts};

    use super::*;
    use crate::normal_runtime::{NormalInputEvent, NormalKey, normal_scene_profile};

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
        let manifests: Vec<&str> = requests.iter().take(4).map(String::as_str).collect();
        assert_eq!(
            manifests,
            vec!["gear.json", "monsters.json", "tiles.json", "timings.json"]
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
            let input = NormalInputQueue::new();
            let app = build_normal_headless_app(
                runtime,
                prepared,
                normal_scene_profile(),
                NormalHostBridge::noop(),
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
        assert_eq!(pending.len(), 4);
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
}
