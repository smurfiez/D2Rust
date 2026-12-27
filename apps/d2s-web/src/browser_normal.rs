//! Browser (wasm32) bounded Normal route: same-origin pack transport, DOM
//! keyboard/focus/visibility listeners and the sanitized `#normal-hud` UI.
//!
//! Transport policy and path/MIME checks are shared with native unit tests in
//! `protocol.rs`; this module only adds the browser mechanics:
//!
//! - fetch exactly `/pack-provenance.json`, initialize the canonical
//!   `ClassicBrowserPackPlan::from_live_provenance_bytes` (live scope derives
//!   the exact STF-NU/STF-RN `.bin` class counterparts and Fallen1 NU/A1/A2
//!   pages), fetch/stage every Rust-derived request in plan order and seal via
//!   `finish_live()` into the validated `PreparedClassicLiveScene`;
//! - construct the compiled-in-content canonical first-hand `NormalSession`
//!   runtime (never any filesystem game content), build the real Bevy app
//!   around `ClassicLiveScenePlugin`, and wait for the app-local readiness
//!   hook (validated Normal model + real renderer/GPU latch) before resolving
//!   or hiding the boot status;
//! - map only `KeyboardEvent.code` through the strict semantic enum in
//!   `normal_runtime`, ignore key repeat and modified presses, always process
//!   releases, and push focus/blur/visibility changes into the bounded input
//!   queue drained by the pre-advance `Input` system;
//! - write the validated HUD text via `textContent` only and clear every
//!   `data-normal-*` readiness attribute on faults, context loss and panics;
//!   a late DOM update can never reassert readiness after context loss.

use std::cell::RefCell;

use js_sys::Error as JsError;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Event, EventTarget, HtmlElement, KeyboardEvent, Window};

use d2s_bevy::{ClassicBrowserPackPlan, ClassicLiveSceneError, ClassicSceneError};

use crate::normal_app::{NormalHostBridge, NormalStartupError, build_normal_windowed_app};
use crate::normal_runtime::{
    NormalInputEvent, NormalInputQueue, NormalKey, NormalRuntime, NormalRuntimeError,
    NormalUiModel, normal_scene_profile, ui_screen_dataset_value,
};
use crate::protocol::{
    ExpectedMime, browser_diagnostic_with_limit, expected_mime_for_asset_path, pack_asset_url_path,
    provenance_max_bytes,
};
use crate::{
    NORMAL_STATUS_LABEL, OVERALL_BOOTSTRAP_TIMEOUT_MS, PACK_PROVENANCE_URL_PATH,
    READINESS_TIMEOUT_MS,
};

use super::browser::{
    await_host_ready, context_lost, document_element, fetch_bounded, hide_status,
    host_failure_latched, install_context_listeners, install_panic_bridge, now_ms,
    preflight_webgl2, register_host_signal, report_host_failure, set_canvas_attribute, set_status,
    signal_host_ready,
};

type NormalListener = Closure<dyn FnMut(Event)>;

// Retained window/document listeners for the page lifetime.
thread_local! {
    static NORMAL_LISTENERS: RefCell<Vec<NormalListener>> = const { RefCell::new(Vec::new()) };
}

/// Typed contextual browser Normal startup failure.
#[derive(Debug)]
enum NormalBrowserError {
    Transport(crate::protocol::ClassicBootstrapError),
    Scene(ClassicSceneError),
    Live(ClassicLiveSceneError),
    Runtime(NormalRuntimeError),
    Startup(NormalStartupError),
    AppStartupFailed,
    HostFailure { detail: String },
    HiddenAtStartup,
}

impl NormalBrowserError {
    fn code(&self) -> &'static str {
        match self {
            Self::Transport(error) => match error {
                crate::protocol::ClassicBootstrapError::BrowserEnvironment { .. } => {
                    "NORMAL_ENVIRONMENT_ERROR"
                }
                crate::protocol::ClassicBootstrapError::GraphicsUnavailable => {
                    "NORMAL_GRAPHICS_UNAVAILABLE"
                }
                crate::protocol::ClassicBootstrapError::HostFailure { .. } => "NORMAL_HOST_FAILURE",
                crate::protocol::ClassicBootstrapError::AppStartupFailed => {
                    "NORMAL_APP_STARTUP_ERROR"
                }
                crate::protocol::ClassicBootstrapError::RequestTimedOut { .. }
                | crate::protocol::ClassicBootstrapError::BootstrapTimedOut { .. } => {
                    "NORMAL_BOOTSTRAP_TIMEOUT"
                }
                crate::protocol::ClassicBootstrapError::HttpStatus { .. } => {
                    "NORMAL_PACK_HTTP_ERROR"
                }
                crate::protocol::ClassicBootstrapError::ContentType { .. } => {
                    "NORMAL_PACK_CONTENT_TYPE_ERROR"
                }
                crate::protocol::ClassicBootstrapError::LimitExceeded { .. }
                | crate::protocol::ClassicBootstrapError::BudgetExhausted { .. }
                | crate::protocol::ClassicBootstrapError::BodyExceedsDeclared { .. }
                | crate::protocol::ClassicBootstrapError::TruncatedBody { .. }
                | crate::protocol::ClassicBootstrapError::StreamReadLimit { .. } => {
                    "NORMAL_PACK_BUDGET_ERROR"
                }
                crate::protocol::ClassicBootstrapError::Scene(_) => "NORMAL_PACK_PREPARE_ERROR",
                _ => "NORMAL_TRANSPORT_ERROR",
            },
            Self::Scene(_) => "NORMAL_PACK_PREPARE_ERROR",
            Self::Live(_) => "NORMAL_LIVE_PACK_ERROR",
            Self::Runtime(error) => error.code(),
            Self::Startup(error) => error.code(),
            Self::AppStartupFailed => "NORMAL_APP_STARTUP_ERROR",
            Self::HostFailure { .. } => "NORMAL_HOST_FAILURE",
            Self::HiddenAtStartup => "NORMAL_HIDDEN_AT_STARTUP",
        }
    }
}

impl std::fmt::Display for NormalBrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(error) => write!(f, "{error}"),
            Self::Scene(error) => write!(f, "classic pack scene failure: {error}"),
            Self::Live(error) => write!(f, "classic live pack failure: {error}"),
            Self::Runtime(error) => write!(f, "{error}"),
            Self::Startup(error) => write!(f, "{error}"),
            Self::AppStartupFailed => {
                f.write_str("Normal application did not report renderer and Normal readiness")
            }
            Self::HostFailure { detail } => write!(f, "Normal host failure: {detail}"),
            Self::HiddenAtStartup => f.write_str(
                "the page document is hidden; Normal startup requires a visible tab (reload when visible)",
            ),
        }
    }
}

impl From<crate::protocol::ClassicBootstrapError> for NormalBrowserError {
    fn from(error: crate::protocol::ClassicBootstrapError) -> Self {
        Self::Transport(error)
    }
}

impl From<ClassicSceneError> for NormalBrowserError {
    fn from(error: ClassicSceneError) -> Self {
        Self::Scene(error)
    }
}

impl From<ClassicLiveSceneError> for NormalBrowserError {
    fn from(error: ClassicLiveSceneError) -> Self {
        Self::Live(error)
    }
}

impl From<NormalRuntimeError> for NormalBrowserError {
    fn from(error: NormalRuntimeError) -> Self {
        Self::Runtime(error)
    }
}

impl From<NormalStartupError> for NormalBrowserError {
    fn from(error: NormalStartupError) -> Self {
        Self::Startup(error)
    }
}

/// Bounded, sanitized visible failure text for a Normal startup error. The
/// typed contextual code is preserved; private paths/digests/control
/// characters are redacted/bounded by the shared diagnostic sanitizer.
fn normal_failure_message(error: &NormalBrowserError) -> String {
    let raw = format!("{NORMAL_STATUS_LABEL} failed [{}]: {error}", error.code());
    browser_diagnostic_with_limit(&raw, crate::protocol::MAX_HOST_FAILURE_CHARS)
}

/// Browser Normal route entrypoint (`?mode=normal` only).
///
/// Resolves only after the validated live scene and Normal session are built,
/// the real Bevy app reported host readiness through the app-local readiness
/// hook (validated Normal model + real renderer/GPU latch), a racing host
/// failure/context loss was excluded, and the boot status was hidden.
#[wasm_bindgen(js_name = runNormal)]
pub async fn run_normal() -> Result<(), JsValue> {
    match normal_bootstrap().await {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = normal_failure_message(&error);
            clear_normal_state_attributes();
            set_status(&message);
            Err(JsError::new(&message).into())
        }
    }
}

async fn normal_bootstrap() -> Result<(), NormalBrowserError> {
    super::browser::set_active_route_label(NORMAL_STATUS_LABEL);
    let started_ms = now_ms();
    let deadline_ms = started_ms + f64::from(OVERALL_BOOTSTRAP_TIMEOUT_MS);
    if context_lost() {
        return Err(NormalBrowserError::HostFailure {
            detail: "WebGL context is unavailable".to_string(),
        });
    }
    // Explicit bounded behavior when the document is already hidden: fail
    // fast with a typed visible error instead of silently claiming readiness
    // or waiting on an indefinite/hidden promise.
    if document_hidden() {
        return Err(NormalBrowserError::HiddenAtStartup);
    }

    set_status(&format!(
        "{NORMAL_STATUS_LABEL}: loading {PACK_PROVENANCE_URL_PATH}..."
    ));
    let provenance_limit = provenance_max_bytes();
    let provenance = fetch_bounded(
        PACK_PROVENANCE_URL_PATH,
        ExpectedMime::Json,
        provenance_limit,
        deadline_ms,
    )
    .await?;
    let provenance_bytes_len = provenance.len() as u64;
    let mut plan = ClassicBrowserPackPlan::from_live_provenance_bytes(&provenance)?;
    drop(provenance);

    let mut received_files = 0usize;
    loop {
        let pending = plan.pending_requests()?;
        if pending.is_empty() {
            break;
        }
        for request in pending {
            let asset_rel = request.path.as_str();
            let url_path = pack_asset_url_path(asset_rel)?;
            let expected_mime = expected_mime_for_asset_path(asset_rel)?;
            let limits = plan.limits();
            let remaining_total = limits
                .max_total_bytes
                .saturating_sub(plan.staged_total_bytes());
            let file_cap = limits.max_file_bytes.min(remaining_total);
            if file_cap == 0 {
                return Err(NormalBrowserError::Transport(
                    crate::protocol::ClassicBootstrapError::BudgetExhausted {
                        path: url_path,
                        limit: limits.max_total_bytes,
                    },
                ));
            }
            set_status(&format!("{NORMAL_STATUS_LABEL}: loading {url_path}..."));
            let bytes = fetch_bounded(&url_path, expected_mime, file_cap, deadline_ms).await?;
            // One-shot staging in the Rust-derived live plan order (includes
            // the exact STF-RN `.bin` counterparts and Fallen1 A1/A2 pages).
            plan.stage_file(&request.path, &bytes)?;
            received_files += 1;
            let staged_bytes = plan.staged_total_bytes();
            set_status(&format!(
                "{NORMAL_STATUS_LABEL}: received {url_path} ({received_files} files, {staged_bytes} bytes)"
            ));
            drop(bytes);
        }
    }

    set_status(&format!(
        "{NORMAL_STATUS_LABEL}: preparing validated Classic Normal live scene..."
    ));
    let request_count = plan.requests().len();
    let staged_bytes = plan.staged_total_bytes();
    let prepared = plan.finish_live()?;

    let runtime = NormalRuntime::new()?;
    set_status(&format!(
        "{NORMAL_STATUS_LABEL}: starting bounded Normal runtime..."
    ));
    // Re-check after the asynchronous pack load: the tab may have been
    // hidden meanwhile. Startup is bounded and explicit while hidden.
    if document_hidden() {
        return Err(NormalBrowserError::HiddenAtStartup);
    }

    preflight_webgl2()?;
    install_context_listeners()?;
    let input_queue = NormalInputQueue::new();
    install_normal_input_listeners(input_queue.clone())?;
    let ready = register_host_signal();
    let bridge = NormalHostBridge {
        on_ready: signal_host_ready,
        on_failure: normal_host_failure,
        on_ui: normal_ui_update,
        halted: normal_halted,
        visibility: browser_visibility_probe,
    };
    let mut app = build_normal_windowed_app(
        runtime,
        prepared,
        normal_scene_profile(),
        bridge,
        input_queue,
    )?;
    install_panic_bridge();
    let exit = app.run();
    if exit.is_error() {
        return Err(NormalBrowserError::AppStartupFailed);
    }
    // On wasm `App::run()` only registers the winit event loop and returns;
    // wait for the app-local readiness hook to confirm the validated Normal
    // model AND actual renderer/GPU latch before publishing ready state.
    await_host_ready(ready, READINESS_TIMEOUT_MS).await?;
    if let Some(detail) = host_failure_latched() {
        return Err(NormalBrowserError::HostFailure { detail });
    }
    if context_lost() {
        return Err(NormalBrowserError::HostFailure {
            detail: "WebGL context lost before Normal readiness completed".to_string(),
        });
    }
    set_canvas_attribute("data-normal-pack-files", &request_count.to_string())?;
    set_canvas_attribute("data-normal-pack-bytes", &staged_bytes.to_string())?;
    set_canvas_attribute(
        "data-normal-provenance-bytes",
        &provenance_bytes_len.to_string(),
    )?;
    set_canvas_attribute("data-normal-started", "true")?;
    hide_status()?;
    Ok(())
}

fn browser_window() -> Result<Window, crate::protocol::ClassicBootstrapError> {
    web_sys::window().ok_or(crate::protocol::ClassicBootstrapError::BrowserEnvironment {
        reason: "window is unavailable",
    })
}

fn browser_document() -> Result<Document, crate::protocol::ClassicBootstrapError> {
    browser_window()?
        .document()
        .ok_or(crate::protocol::ClassicBootstrapError::BrowserEnvironment {
            reason: "document is unavailable",
        })
}

fn document_hidden() -> bool {
    browser_document()
        .map(|document| document.hidden())
        .unwrap_or(false)
}

/// Truthful document-visibility probe for the runtime input bridge: the
/// actual DOM `document.hidden()` state is the single source of truth for
/// gameplay ticking/readiness gating, not a queued advisory event.
fn browser_visibility_probe() -> Option<bool> {
    browser_document().ok().map(|document| !document.hidden())
}

/// The readiness/diagnostic attributes that must never reassert while the
/// actual document is hidden (`clear_normal_readiness_attributes`). HUD
/// text and the sticky context-lost/startup metadata are not part of this
/// set.
const NORMAL_READINESS_ATTRIBUTE_NAMES: [&str; 6] = [
    "data-normal-ready",
    "data-normal-screen",
    "data-normal-tick",
    "data-normal-ui-revision",
    "data-normal-snapshot-seq",
    "data-normal-session",
];

/// Synchronously remove every Normal readiness attribute. Called from the
/// `visibilitychange` listener when the document becomes hidden and from the
/// `Ui` system whenever the actual document is hidden, so readiness can never
/// stay stale in the DOM across hidden frames.
fn clear_normal_readiness_attributes() {
    let Some(canvas) = document_element("bevy") else {
        return;
    };
    for name in NORMAL_READINESS_ATTRIBUTE_NAMES {
        let _ = canvas.remove_attribute(name);
    }
}

/// Install the bounded keyboard/focus/visibility listeners on the real window
/// and document. Listener closures only map semantic `event.code` values and
/// enqueue typed edges into the bounded FIFO; no gameplay state is mutated in
/// the event callback.
fn install_normal_input_listeners(
    queue: NormalInputQueue,
) -> Result<(), crate::protocol::ClassicBootstrapError> {
    if NORMAL_LISTENERS.with(|listeners| !listeners.borrow().is_empty()) {
        return Ok(());
    }
    let window = browser_window()?;
    let document = browser_document()?;
    let window_target: EventTarget = window.into();
    let document_target: EventTarget = document.clone().into();

    let queue_down = queue.clone();
    let keydown = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        let Ok(key_event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        // Key repeat is never a new edge.
        if key_event.repeat() || key_event.is_composing() {
            return;
        }
        // Modified presses (browser shortcuts) are ignored; releases below
        // are always processed regardless of modifiers.
        if key_event.ctrl_key()
            || key_event.alt_key()
            || key_event.meta_key()
            || key_event.shift_key()
        {
            return;
        }
        let code = key_event.code();
        if let Some(key) = NormalKey::from_browser_code(&code) {
            queue_down.push(NormalInputEvent::Key { key, pressed: true });
        }
    });
    window_target
        .add_event_listener_with_callback("keydown", keydown.as_ref().unchecked_ref())
        .map_err(
            |_| crate::protocol::ClassicBootstrapError::BrowserEnvironment {
                reason: "keydown listener could not be registered",
            },
        )?;

    let queue_up = queue.clone();
    let keyup = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        let Ok(key_event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        let code = key_event.code();
        if let Some(key) = NormalKey::from_browser_code(&code) {
            queue_up.push(NormalInputEvent::Key {
                key,
                pressed: false,
            });
        }
    });
    window_target
        .add_event_listener_with_callback("keyup", keyup.as_ref().unchecked_ref())
        .map_err(
            |_| crate::protocol::ClassicBootstrapError::BrowserEnvironment {
                reason: "keyup listener could not be registered",
            },
        )?;

    let queue_focus = queue.clone();
    let focus = Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
        queue_focus.push(NormalInputEvent::Focus { focused: true });
    });
    window_target
        .add_event_listener_with_callback("focus", focus.as_ref().unchecked_ref())
        .map_err(
            |_| crate::protocol::ClassicBootstrapError::BrowserEnvironment {
                reason: "focus listener could not be registered",
            },
        )?;

    let queue_blur = queue.clone();
    let blur = Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
        queue_blur.push(NormalInputEvent::Focus { focused: false });
    });
    window_target
        .add_event_listener_with_callback("blur", blur.as_ref().unchecked_ref())
        .map_err(
            |_| crate::protocol::ClassicBootstrapError::BrowserEnvironment {
                reason: "blur listener could not be registered",
            },
        )?;

    let queue_visibility = queue;
    let doc_for_visibility = document.clone();
    let visibility = Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
        let visible = !doc_for_visibility.hidden();
        if !visible {
            // Synchronous DOM policy: readiness attributes are cleared
            // immediately on the visibility event itself, never waiting for
            // a (stopped) render/update frame or the queued input cohort.
            clear_normal_readiness_attributes();
        }
        queue_visibility.push(NormalInputEvent::Visibility { visible });
    });
    document_target
        .add_event_listener_with_callback("visibilitychange", visibility.as_ref().unchecked_ref())
        .map_err(
            |_| crate::protocol::ClassicBootstrapError::BrowserEnvironment {
                reason: "visibilitychange listener could not be registered",
            },
        )?;

    NORMAL_LISTENERS.with(|listeners| {
        let mut slot = listeners.borrow_mut();
        slot.push(keydown);
        slot.push(keyup);
        slot.push(focus);
        slot.push(blur);
        slot.push(visibility);
    });
    Ok(())
}

fn normal_halted() -> bool {
    context_lost() || host_failure_latched().is_some()
}

fn normal_host_failure(reason: &str) {
    report_host_failure(reason);
}

/// Remove every `data-normal-*` attribute except the sticky context-lost
/// marker.
fn clear_normal_state_attributes() {
    let Some(canvas) = document_element("bevy") else {
        return;
    };
    for name in crate::protocol::NORMAL_DATASET_ATTRIBUTES {
        if *name == "data-normal-context-lost" {
            continue;
        }
        let _ = canvas.remove_attribute(name);
    }
}

/// DOM HUD/readiness update called by the ordered `Ui` system after the live
/// scene synced its accepted snapshot. `textContent` only from the validated
/// model; readiness attributes are written only when the host-ready gate
/// includes the real renderer/GPU latch, and a halted/context-lost page can
/// never reassert ready state.
fn normal_ui_update(model: &NormalUiModel, host_ready: bool) {
    if normal_halted() {
        clear_normal_state_attributes();
        return;
    }
    // Document policy: while the actual document is hidden, no UI/readiness
    // update may assert ready state. The runtime model also reports
    // `ready == false` when hidden; checking the actual DOM here covers a
    // lost visibility event or a UI update racing the hide transition.
    if document_hidden() {
        clear_normal_readiness_attributes();
        return;
    }
    if let Some(element) = document_element(crate::protocol::NORMAL_HUD_ELEMENT_ID) {
        element.set_text_content(Some(&model.hud_text));
        if let Ok(html) = element.clone().dyn_into::<HtmlElement>() {
            html.set_hidden(false);
        }
    }
    if host_ready
        && model.ready
        && let Some(snapshot) = model.accepted_snapshot
    {
        let _ = set_canvas_attribute("data-normal-ready", "true");
        let _ = set_canvas_attribute(
            "data-normal-screen",
            model
                .screen_class
                .map(ui_screen_dataset_value)
                .unwrap_or("none"),
        );
        if let Some(tick) = model.accepted_tick {
            let _ = set_canvas_attribute("data-normal-tick", &tick.to_string());
        }
        if let Some(revision) = model.accepted_ui_revision {
            let _ = set_canvas_attribute("data-normal-ui-revision", &revision.to_string());
        }
        let _ = set_canvas_attribute("data-normal-snapshot-seq", &snapshot.seq.to_string());
        let _ = set_canvas_attribute("data-normal-session", &snapshot.session.0.to_string());
    } else {
        clear_normal_readiness_attributes();
    }
}
