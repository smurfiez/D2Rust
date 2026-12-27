//! Browser (wasm32) Classic asset bootstrap: the only place that performs
//! same-origin `fetch` and touches the DOM.
//!
//! Transport policy lives in `protocol.rs` and is shared with native unit
//! tests. This module adds the browser-only mechanics: bounded streaming via
//! `Response.body()` + `ReadableStreamDefaultReader`, `AbortSignal.timeout`
//! deadlines, one-shot `ClassicBrowserPackPlan::stage_file` calls in the
//! Rust-derived request order, sealing/finishing the validated prepared scene
//! and only then building/running the Classic Bevy app.

use std::cell::RefCell;

use js_sys::{Array, Date, Error as JsError, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, AbortSignal, Event, EventTarget, HtmlCanvasElement, HtmlElement,
    ReadableStreamDefaultReader, Request, RequestCredentials, RequestInit, RequestMode,
    RequestRedirect, Response,
};

use d2s_bevy::classic::scene::{ClassicHostHooks, ClassicHostReadinessPlugin};
use d2s_bevy::{
    ClassicBrowserPackPlan, ClassicSceneReport, PreparedClassicScene, build_app,
    build_classic_scene_app,
};

use crate::protocol::{
    ClassicBootstrapError, ExpectedMime, MAX_HOST_FAILURE_CHARS, ResponseContractError,
    browser_diagnostic_with_limit, check_content_type, checked_chunk_total,
    expected_mime_for_asset_path, pack_asset_url_path, parse_content_length, provenance_max_bytes,
    validate_response_contract,
};
use crate::{
    CLASSIC_STATUS_LABEL, MAX_STREAM_READS_PER_FILE, OVERALL_BOOTSTRAP_TIMEOUT_MS,
    PACK_PROVENANCE_URL_PATH, READINESS_TIMEOUT_MS, REQUEST_TIMEOUT_MS,
};

const STATUS_ELEMENT_ID: &str = "shell-status";
const CANVAS_ELEMENT_ID: &str = "bevy";
const HOST_FAILURE_CALLBACK_GLOBAL: &str = "__d2sReportFailure";

type ContextListener = Closure<dyn FnMut(Event)>;

/// One pending browser-host readiness signal: the JS resolve/reject functions
/// of the promise awaited by `runClassic`/`demo`. Single-threaded wasm shares
/// the JS event loop with the Bevy app, so the app's own update system and the
/// panic hook settle this latch on the same thread.
struct HostSignal {
    resolve: Function,
    reject: Function,
    settled: bool,
}

thread_local! {
    static HOST_SIGNAL: RefCell<Option<HostSignal>> = const { RefCell::new(None) };
    static HOST_FAILURE_LATCH: RefCell<Option<String>> = const { RefCell::new(None) };
    static ACTIVE_ROUTE_LABEL: RefCell<&'static str> = const { RefCell::new("D2Rust browser presentation") };
    static CONTEXT_LISTENERS: RefCell<Vec<ContextListener>> = const { RefCell::new(Vec::new()) };
    static CONTEXT_LOST: RefCell<bool> = const { RefCell::new(false) };
}

/// Set the outward-facing label used for host failure status lines.
pub(crate) fn set_active_route_label(label: &'static str) {
    ACTIVE_ROUTE_LABEL.with(|slot| *slot.borrow_mut() = label);
}

/// Whether this page's WebGL context was lost (sticky for the page lifetime).
pub(crate) fn context_lost() -> bool {
    CONTEXT_LOST.with(|flag| *flag.borrow())
}

/// Installs the panic bridge: a bounded, redacted visible failure in
/// `#shell-status`, rejection of the pending readiness signal and one bounded
/// sanitized console diagnostic (never the raw panic text or a full stack).
/// This ensures a wasm panic (for example a failed wgpu surface creation)
/// surfaces a typed visible error and cannot leave the page showing a ready
/// state or a silent black canvas.
#[wasm_bindgen(start)]
pub fn start() {
    install_panic_bridge();
}

pub(crate) fn report_host_panic(raw: &str) {
    let safe = browser_diagnostic_with_limit(raw, MAX_HOST_FAILURE_CHARS);
    report_host_failure(&safe);
}

/// Re-install the browser panic bridge after building a Bevy app: Bevy's
/// `PanicHandlerPlugin` (part of `DefaultPlugins`) sets its own
/// console-only panic hook during plugin build, replacing the one installed
/// by the wasm start hook. Installing ours after app construction and before
/// `run()` keeps the bounded visible failure channel active. The console
/// receives only the same bounded, path/digest-redacted diagnostic — never
/// the raw panic payload or JavaScript stack.
pub(crate) fn install_panic_bridge() {
    std::panic::set_hook(Box::new(|info| {
        let raw = info.to_string();
        let safe = browser_diagnostic_with_limit(&raw, MAX_HOST_FAILURE_CHARS);
        report_host_panic(&raw);
        web_sys::console::error_1(&JsValue::from_str(&format!(
            "D2Rust Classic presentation host panic: {safe}"
        )));
    }));
}

/// Original Gate 1 procedural demonstration shell, explicit demo/default route
/// only. Resolves only after the real renderer reported readiness through the
/// app update pipeline; a blocked WebGL2 context or Bevy panic rejects with a
/// bounded visible failure instead of hiding the status.
#[wasm_bindgen(js_name = demo)]
pub async fn demo() -> Result<(), JsValue> {
    match demo_bootstrap().await {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = format!("D2Rust Gate 1 demonstration shell failed: {error}");
            set_status(&message);
            Err(JsError::new(&message).into())
        }
    }
}

async fn demo_bootstrap() -> Result<(), ClassicBootstrapError> {
    ACTIVE_ROUTE_LABEL.with(|label| *label.borrow_mut() = "D2Rust Gate 1 demonstration shell");
    preflight_webgl2()?;
    install_context_listeners()?;
    let ready = register_host_signal();
    let mut app = build_app();
    install_panic_bridge();
    install_host_readiness(&mut app, false)?;
    let exit = app.run();
    if exit.is_error() {
        return Err(ClassicBootstrapError::AppStartupFailed);
    }
    await_host_ready(ready, READINESS_TIMEOUT_MS).await
}

/// Test-only probe used by the browser lifecycle fixtures to verify that a
/// wasm panic occurring AFTER startup readiness clears stale success state and
/// surfaces a bounded visible failure. Never referenced by index.html.
#[wasm_bindgen(js_name = __d2sTestPostReadyPanic)]
pub fn test_post_ready_panic() {
    panic!(
        "controlled post-ready panic probe: /Users/smurf/games/d2-survivors-web/PANIC-PATH.json"
    );
}

/// Classic browser asset bootstrap entrypoint.
///
/// Resolves only after the validated `PreparedClassicScene` has been built,
/// the Bevy renderer and Classic scene `Startup` reported readiness through
/// the normal `Update` pipeline, the prepared-scene diagnostics were
/// published, and the shell status element has been hidden. Any provenance,
/// transport, staging, preparation, graphics or app-start failure rejects
/// with a typed error message and never publishes prepared/started fields.
#[wasm_bindgen(js_name = runClassic)]
pub async fn run_classic() -> Result<(), JsValue> {
    match classic_bootstrap().await {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = format!("{CLASSIC_STATUS_LABEL} failed: {error}");
            set_status(&message);
            Err(JsError::new(&message).into())
        }
    }
}

async fn classic_bootstrap() -> Result<(), ClassicBootstrapError> {
    ACTIVE_ROUTE_LABEL.with(|label| *label.borrow_mut() = CLASSIC_STATUS_LABEL);
    let started_ms = now_ms();
    let deadline_ms = started_ms + f64::from(OVERALL_BOOTSTRAP_TIMEOUT_MS);

    set_status(&format!(
        "{CLASSIC_STATUS_LABEL}: loading {PACK_PROVENANCE_URL_PATH}..."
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
    let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&provenance)?;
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
                return Err(ClassicBootstrapError::BudgetExhausted {
                    path: url_path,
                    limit: limits.max_total_bytes,
                });
            }
            set_status(&format!("{CLASSIC_STATUS_LABEL}: loading {url_path}..."));
            let bytes = fetch_bounded(&url_path, expected_mime, file_cap, deadline_ms).await?;
            // One-shot staging in the Rust-derived plan order.
            plan.stage_file(&request.path, &bytes)?;
            received_files += 1;
            let staged_bytes = plan.staged_total_bytes();
            set_status(&format!(
                "{CLASSIC_STATUS_LABEL}: received {url_path} ({received_files} files, {staged_bytes} bytes)"
            ));
            drop(bytes);
        }
    }

    set_status(&format!(
        "{CLASSIC_STATUS_LABEL}: preparing validated Classic scene..."
    ));
    let prepared = plan.finish()?;
    if !plan.is_sealed() {
        return Err(ClassicBootstrapError::Scene(
            d2s_bevy::ClassicSceneError::InvalidPreparedScene {
                reason: "browser pack plan did not seal before scene preparation".to_string(),
            },
        ));
    }
    let report = prepared.report.clone();
    let request_count = plan.requests().len();
    let staged_bytes = plan.staged_total_bytes();
    drop(plan);

    start_validated_scene(
        prepared,
        &report,
        request_count,
        staged_bytes,
        provenance_bytes_len,
        started_ms,
    )
    .await
}

async fn start_validated_scene(
    prepared: PreparedClassicScene,
    report: &ClassicSceneReport,
    request_count: usize,
    staged_bytes: u64,
    provenance_bytes_len: u64,
    started_ms: f64,
) -> Result<(), ClassicBootstrapError> {
    set_status(&format!(
        "{CLASSIC_STATUS_LABEL}: starting Classic 2D presentation scene..."
    ));
    preflight_webgl2()?;
    install_context_listeners()?;
    let ready = register_host_signal();
    let mut app = build_classic_scene_app(prepared, None)?;
    install_panic_bridge();
    install_host_readiness(&mut app, true)?;
    let exit = app.run();
    if exit.is_error() {
        return Err(ClassicBootstrapError::AppStartupFailed);
    }
    // On wasm `App::run()` only registers the winit event loop and returns;
    // wait for the app's own update system to confirm real renderer resources
    // and a loaded Classic scene before publishing any ready/started state.
    await_host_ready(ready, READINESS_TIMEOUT_MS).await?;
    write_scene_attributes(report, request_count, staged_bytes, provenance_bytes_len)?;
    set_canvas_attribute("data-classic-renderer-ready", "true")?;
    let elapsed_ms = (now_ms() - started_ms).max(0.0);
    set_canvas_attribute("data-classic-elapsed-ms", &format!("{elapsed_ms:.1}"))?;
    set_canvas_attribute("data-classic-started", "true")?;
    hide_status()?;
    Ok(())
}

/// Install the host readiness hooks/plugin on the app before it runs.
pub(crate) fn install_host_readiness(
    app: &mut d2s_bevy::App,
    require_classic_scene: bool,
) -> Result<(), ClassicBootstrapError> {
    app.insert_resource(ClassicHostHooks::new(
        require_classic_scene,
        signal_host_ready,
        |reason| {
            report_host_failure(&format!("host application error: {reason}"));
        },
    ));
    app.add_plugins(ClassicHostReadinessPlugin);
    Ok(())
}

/// Probe that the target canvas can create a WebGL2 context before starting
/// the wasm Bevy app, so a blocked/disabled graphics stack fails visibly with a
/// typed error instead of a wgpu surface panic or a black canvas.
pub(crate) fn preflight_webgl2() -> Result<(), ClassicBootstrapError> {
    let window = browser_window()?;
    let document = window
        .document()
        .ok_or(ClassicBootstrapError::BrowserEnvironment {
            reason: "document is unavailable",
        })?;
    let canvas = document
        .get_element_by_id(CANVAS_ELEMENT_ID)
        .ok_or(ClassicBootstrapError::BrowserEnvironment {
            reason: "canvas element #bevy is missing",
        })?
        .dyn_into::<HtmlCanvasElement>()
        .map_err(|_| ClassicBootstrapError::BrowserEnvironment {
            reason: "canvas element #bevy is not an HTMLCanvasElement",
        })?;
    // Preflight the exact canvas wgpu will use with the same context
    // attributes as wgpu-hal's web GL backend (`antialias: false`); the first
    // getContext call fixes the attributes, so they must match.
    let options = js_sys::Object::new();
    Reflect::set(&options, &JsValue::from_str("antialias"), &JsValue::FALSE).map_err(|_| {
        ClassicBootstrapError::BrowserEnvironment {
            reason: "WebGL2 context options could not be constructed",
        }
    })?;
    match canvas.get_context_with_context_options("webgl2", &options) {
        Ok(Some(_)) => Ok(()),
        _ => Err(ClassicBootstrapError::GraphicsUnavailable),
    }
}

/// Register a promise resolved by the app's readiness system or rejected by
/// the panic hook / readiness timeout.
pub(crate) fn register_host_signal() -> Promise {
    HOST_FAILURE_LATCH.with(|latch| *latch.borrow_mut() = None);
    Promise::new(&mut |resolve: Function, reject: Function| {
        HOST_SIGNAL.with(|cell| {
            *cell.borrow_mut() = Some(HostSignal {
                resolve,
                reject,
                settled: false,
            });
        });
    })
}

/// The host failure reported since the readiness signal was registered, if
/// any. A failure that races the readiness resolution still prevents the
/// continuation from publishing ready state or hiding the status.
pub(crate) fn host_failure_latched() -> Option<String> {
    HOST_FAILURE_LATCH.with(|latch| latch.borrow().clone())
}

pub(crate) fn signal_host_ready() {
    HOST_SIGNAL.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(signal) = slot.as_mut()
            && !signal.settled
        {
            signal.settled = true;
            let _ = signal.resolve.call0(&JsValue::UNDEFINED);
        }
    });
}

/// Report a host-level failure: invalidate every ready/prepared/started
/// attribute, reveal a bounded visible status failure, reject the pending
/// readiness promise (if any) and ALWAYS notify the page's immediate failure
/// listener. This is a persistent channel that also runs after readiness
/// settled, so post-ready panics, AppExit errors, renderer loss and WebGL
/// context loss can never leave stale success attributes or a silent black
/// canvas.
pub(crate) fn report_host_failure(raw: &str) {
    let detail = browser_diagnostic_with_limit(raw, MAX_HOST_FAILURE_CHARS);
    HOST_FAILURE_LATCH.with(|latch| {
        if latch.borrow().is_none() {
            *latch.borrow_mut() = Some(detail.clone());
        }
    });
    clear_scene_attributes();
    let label = ACTIVE_ROUTE_LABEL.with(|label| *label.borrow());
    set_status(&format!("{label} failed: {detail}"));
    HOST_SIGNAL.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(signal) = slot.as_mut()
            && !signal.settled
        {
            signal.settled = true;
            let _ = signal
                .reject
                .call1(&JsValue::UNDEFINED, &JsError::new(&detail).into());
        }
    });
    notify_js_failure(&detail);
}

/// Remove every readiness/prepared/started diagnostic attribute from the
/// canvas so a failed or lost renderer never claims a ready presentation.
pub(crate) fn clear_scene_attributes() {
    const ATTRIBUTES: &[&str] = &[
        "data-classic-prepared",
        "data-classic-visual-map-version",
        "data-classic-images",
        "data-classic-atlases",
        "data-classic-sprites",
        "data-classic-floor-cells",
        "data-classic-floor-grid-radius",
        "data-classic-pack-files",
        "data-classic-pack-bytes",
        "data-classic-provenance-bytes",
        "data-classic-renderer-ready",
        "data-classic-elapsed-ms",
        "data-classic-started",
    ];
    let Some(canvas) = document_element(CANVAS_ELEMENT_ID) else {
        return;
    };
    for name in ATTRIBUTES {
        let _ = canvas.remove_attribute(name);
    }
    for name in crate::protocol::NORMAL_DATASET_ATTRIBUTES {
        let _ = canvas.remove_attribute(name);
    }
}

/// Attach WebGL context lifecycle listeners to the real `#bevy` canvas.
///
/// `webglcontextlost` immediately invalidates the presentation: every
/// ready/prepared/started attribute is cleared, the status element shows a
/// bounded visible failure, and the promise/failure channel is notified so no
/// stale ready state can survive a black canvas. `webglcontextrestored`
/// surfaces an explicit state and never silently revives stale readiness; an
/// explicit page reload rebuilds the renderer and Classic scene from scratch.
pub(crate) fn install_context_listeners() -> Result<(), ClassicBootstrapError> {
    // Listeners are process-global per canvas for this single-route page;
    // re-installing would drop the retained closures while leaving the old JS
    // callbacks attached.
    if CONTEXT_LISTENERS.with(|listeners| !listeners.borrow().is_empty()) {
        return Ok(());
    }
    let window = browser_window()?;
    let document = window
        .document()
        .ok_or(ClassicBootstrapError::BrowserEnvironment {
            reason: "document is unavailable",
        })?;
    let canvas = document
        .get_element_by_id(CANVAS_ELEMENT_ID)
        .ok_or(ClassicBootstrapError::BrowserEnvironment {
            reason: "canvas element #bevy is missing",
        })?
        .dyn_into::<HtmlCanvasElement>()
        .map_err(|_| ClassicBootstrapError::BrowserEnvironment {
            reason: "canvas element #bevy is not an HTMLCanvasElement",
        })?;
    let target: EventTarget = canvas.clone().into();
    let lost_canvas = canvas.clone();
    let lost_listener = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        // Allow the browser to attempt context restoration; the presentation
        // remains explicitly not-ready until the page is rebuilt.
        event.prevent_default();
        CONTEXT_LOST.with(|flag| *flag.borrow_mut() = true);
        report_host_failure("WebGL context lost; the Classic renderer is unavailable");
        let _ = lost_canvas.set_attribute("data-classic-context-lost", "true");
        let is_normal_route =
            ACTIVE_ROUTE_LABEL.with(|label| *label.borrow()) == crate::NORMAL_STATUS_LABEL;
        if is_normal_route {
            let _ = lost_canvas.set_attribute("data-normal-context-lost", "true");
        }
    });
    let restored_canvas = canvas;
    let restored_listener = Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
        let was_lost = CONTEXT_LOST.with(|flag| *flag.borrow());
        if !was_lost {
            return;
        }
        let _ = restored_canvas.remove_attribute("data-classic-context-lost");
        let _ = restored_canvas.remove_attribute("data-normal-context-lost");
        clear_scene_attributes();
        let detail =
            "WebGL context was restored after loss; reload the page to rebuild the presentation";
        let label = ACTIVE_ROUTE_LABEL.with(|label| *label.borrow());
        set_status(&format!("{label} failed: {detail}"));
        notify_js_failure(detail);
    });
    target
        .add_event_listener_with_callback(
            "webglcontextlost",
            lost_listener.as_ref().unchecked_ref(),
        )
        .map_err(|_| ClassicBootstrapError::BrowserEnvironment {
            reason: "webglcontextlost listener could not be registered",
        })?;
    target
        .add_event_listener_with_callback(
            "webglcontextrestored",
            restored_listener.as_ref().unchecked_ref(),
        )
        .map_err(|_| ClassicBootstrapError::BrowserEnvironment {
            reason: "webglcontextrestored listener could not be registered",
        })?;
    CONTEXT_LISTENERS.with(|listeners| {
        let mut slot = listeners.borrow_mut();
        slot.push(lost_listener);
        slot.push(restored_listener);
    });
    Ok(())
}

fn notify_js_failure(detail: &str) {
    let global: JsValue = js_sys::global().into();
    let Ok(callback) = Reflect::get(&global, &JsValue::from_str(HOST_FAILURE_CALLBACK_GLOBAL))
    else {
        return;
    };
    if let Ok(function) = callback.dyn_into::<Function>() {
        let _ = function.call1(&JsValue::UNDEFINED, &JsValue::from_str(detail));
    }
}

pub(crate) async fn await_host_ready(
    promise: Promise,
    limit_ms: u32,
) -> Result<(), ClassicBootstrapError> {
    // Bounded failure timeout: if neither a readiness signal nor a panic
    // arrives, fail visibly instead of leaving the page waiting forever.
    schedule_host_timeout(limit_ms);
    match JsFuture::from(promise).await {
        Ok(_) => {
            // A failure may have been reported after on_ready() resolved but
            // before this continuation ran: never treat that as ready.
            if let Some(detail) = host_failure_latched() {
                Err(ClassicBootstrapError::HostFailure { detail })
            } else {
                Ok(())
            }
        }
        Err(value) => {
            // The readiness promise may reject with a JsError object (string
            // coercion loses `.message`) or with a plain string.
            let raw = value
                .as_string()
                .or_else(|| {
                    value
                        .dyn_ref::<JsError>()
                        .and_then(|error| error.message().as_string())
                })
                .or_else(|| {
                    Reflect::get(&value, &JsValue::from_str("message"))
                        .ok()
                        .and_then(|message| message.as_string())
                })
                .unwrap_or_else(|| "host application failed before startup readiness".to_string());
            Err(ClassicBootstrapError::HostFailure {
                detail: browser_diagnostic_with_limit(&raw, MAX_HOST_FAILURE_CHARS),
            })
        }
    }
}

fn schedule_host_timeout(limit_ms: u32) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let callback = Closure::once_into_js(|| {
        let settled =
            HOST_SIGNAL.with(|cell| cell.borrow().as_ref().is_some_and(|signal| signal.settled));
        if !settled {
            report_host_failure(
                "host application did not report renderer and scene readiness before the bounded deadline",
            );
        }
    });
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
        callback.unchecked_ref::<Function>(),
        i32::try_from(limit_ms).unwrap_or(i32::MAX),
    );
}

/// Bound `window` or return a typed environment failure.
fn browser_window() -> Result<web_sys::Window, ClassicBootstrapError> {
    web_sys::window().ok_or(ClassicBootstrapError::BrowserEnvironment {
        reason: "window is unavailable",
    })
}

pub(crate) fn document_element(id: &str) -> Option<web_sys::Element> {
    let window = web_sys::window()?;
    let document = window.document()?;
    document.get_element_by_id(id)
}

pub(crate) fn set_status(text: &str) {
    let Some(element) = document_element(STATUS_ELEMENT_ID) else {
        return;
    };
    if let Ok(html) = element.clone().dyn_into::<HtmlElement>() {
        html.set_hidden(false);
    }
    element.set_text_content(Some(text));
}

pub(crate) fn hide_status() -> Result<(), ClassicBootstrapError> {
    let Some(element) = document_element(STATUS_ELEMENT_ID) else {
        return Err(ClassicBootstrapError::BrowserEnvironment {
            reason: "status element #shell-status is missing",
        });
    };
    let html = element.dyn_into::<HtmlElement>().map_err(|_| {
        ClassicBootstrapError::BrowserEnvironment {
            reason: "status element #shell-status is not an HTMLElement",
        }
    })?;
    html.set_hidden(true);
    Ok(())
}

pub(crate) fn set_canvas_attribute(name: &str, value: &str) -> Result<(), ClassicBootstrapError> {
    let Some(canvas) = document_element(CANVAS_ELEMENT_ID) else {
        return Err(ClassicBootstrapError::BrowserEnvironment {
            reason: "canvas element #bevy is missing",
        });
    };
    canvas
        .set_attribute(name, value)
        .map_err(|_| ClassicBootstrapError::BrowserEnvironment {
            reason: "canvas diagnostic attribute could not be written",
        })
}

fn write_scene_attributes(
    report: &ClassicSceneReport,
    request_count: usize,
    staged_bytes: u64,
    provenance_bytes_len: u64,
) -> Result<(), ClassicBootstrapError> {
    set_canvas_attribute("data-classic-prepared", "true")?;
    set_canvas_attribute(
        "data-classic-visual-map-version",
        &report.map_version.to_string(),
    )?;
    set_canvas_attribute("data-classic-images", &report.image_count.to_string())?;
    set_canvas_attribute("data-classic-atlases", &report.atlas_count.to_string())?;
    set_canvas_attribute("data-classic-sprites", &report.sprite_count.to_string())?;
    set_canvas_attribute(
        "data-classic-floor-cells",
        &report.floor.cell_count.to_string(),
    )?;
    set_canvas_attribute(
        "data-classic-floor-grid-radius",
        &report.floor.grid_radius.to_string(),
    )?;
    set_canvas_attribute("data-classic-pack-files", &request_count.to_string())?;
    set_canvas_attribute("data-classic-pack-bytes", &staged_bytes.to_string())?;
    set_canvas_attribute(
        "data-classic-provenance-bytes",
        &provenance_bytes_len.to_string(),
    )?;
    Ok(())
}

pub(crate) fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map(|performance| performance.now())
        .unwrap_or_else(Date::now)
}

/// Fetch one exact same-origin read-only URL into a bounded byte buffer.
///
/// All failure paths cancel the active reader/controller before returning a
/// typed error. Content-Length is checked before allocating any payload
/// buffer; when the header is absent the streamed chunks are budget-checked in
/// `u64` arithmetic before each chunk is cloned into Rust memory.
pub(crate) async fn fetch_bounded(
    url_path: &str,
    expected_mime: ExpectedMime,
    max_bytes: u64,
    deadline_ms: f64,
) -> Result<Vec<u8>, ClassicBootstrapError> {
    let path = url_path.to_string();
    let window = browser_window()?;
    let origin = window.origin();
    if origin.is_empty() || origin == "null" {
        return Err(ClassicBootstrapError::BrowserEnvironment {
            reason: "page origin is unavailable",
        });
    }
    let remaining_ms = deadline_ms - now_ms();
    if !remaining_ms.is_finite() || remaining_ms <= 0.0 {
        return Err(ClassicBootstrapError::BootstrapTimedOut { path });
    }
    let timeout_ms = remaining_ms
        .min(f64::from(REQUEST_TIMEOUT_MS))
        .max(1.0)
        .ceil();
    let timeout_ms = if timeout_ms > f64::from(u32::MAX) {
        u32::MAX
    } else {
        timeout_ms as u32
    };

    let controller =
        AbortController::new().map_err(|_| ClassicBootstrapError::BrowserEnvironment {
            reason: "AbortController could not be created",
        })?;
    let timeout_signal = AbortSignal::timeout_with_u32(timeout_ms);
    let controller_signal_value: JsValue = controller.signal().into();
    let timeout_signal_value: JsValue = timeout_signal.clone().into();
    let signals = Array::of2(&controller_signal_value, &timeout_signal_value);
    let signals_value: JsValue = signals.into();
    let combined_signal = AbortSignal::any(&signals_value);

    let init = RequestInit::new();
    init.set_method("GET");
    init.set_mode(RequestMode::SameOrigin);
    init.set_credentials(RequestCredentials::SameOrigin);
    init.set_redirect(RequestRedirect::Error);
    init.set_signal(Some(&combined_signal));

    let request_url = format!("{origin}{url_path}");
    let request = Request::new_with_str_and_init(&request_url, &init).map_err(|_| {
        ClassicBootstrapError::BrowserEnvironment {
            reason: "same-origin request could not be constructed",
        }
    })?;

    let response_value = match JsFuture::from(window.fetch_with_request(&request)).await {
        Ok(value) => value,
        Err(_) => {
            return Err(if timeout_signal.aborted() {
                ClassicBootstrapError::RequestTimedOut { path }
            } else {
                ClassicBootstrapError::FetchRejected { path }
            });
        }
    };
    let response: Response = match response_value.dyn_into() {
        Ok(response) => response,
        Err(_) => {
            controller.abort();
            return Err(ClassicBootstrapError::FetchRejected { path });
        }
    };

    let status = response.status();
    let ok = response.ok();
    let redirected = response.redirected();
    let response_url = response.url();
    let actual_request_url = request.url();
    if let Err(contract_error) =
        validate_response_contract(status, ok, redirected, &response_url, &actual_request_url)
    {
        cancel_response(&response, &controller);
        return Err(match contract_error {
            ResponseContractError::PartialContent => ClassicBootstrapError::PartialContent { path },
            ResponseContractError::NonOk(status) => {
                ClassicBootstrapError::HttpStatus { path, status }
            }
            ResponseContractError::Redirected => ClassicBootstrapError::Redirected { path },
            ResponseContractError::FinalUrlMismatch => {
                ClassicBootstrapError::FinalUrlMismatch { path }
            }
        });
    }

    let headers = response.headers();
    let content_type = match headers.get("content-type") {
        Ok(value) => value,
        Err(_) => {
            cancel_response(&response, &controller);
            return Err(ClassicBootstrapError::BrowserEnvironment {
                reason: "response headers are unreadable",
            });
        }
    };
    if let Err(actual) = check_content_type(expected_mime, content_type.as_deref()) {
        cancel_response(&response, &controller);
        return Err(ClassicBootstrapError::ContentType {
            path,
            expected: expected_mime.media_type(),
            actual,
        });
    }

    let content_range = match headers.get("content-range") {
        Ok(value) => value,
        Err(_) => {
            cancel_response(&response, &controller);
            return Err(ClassicBootstrapError::BrowserEnvironment {
                reason: "response headers are unreadable",
            });
        }
    };
    if content_range.is_some() {
        cancel_response(&response, &controller);
        return Err(ClassicBootstrapError::ContentRange { path });
    }

    let content_length = match headers.get("content-length") {
        Ok(value) => value,
        Err(_) => {
            cancel_response(&response, &controller);
            return Err(ClassicBootstrapError::BrowserEnvironment {
                reason: "response headers are unreadable",
            });
        }
    };
    let declared_length = match parse_content_length(content_length.as_deref()) {
        Ok(value) => value,
        Err(()) => {
            cancel_response(&response, &controller);
            return Err(ClassicBootstrapError::InvalidContentLength { path });
        }
    };
    if let Some(declared) = declared_length
        && declared > max_bytes
    {
        cancel_response(&response, &controller);
        return Err(ClassicBootstrapError::LimitExceeded {
            path,
            limit: max_bytes,
            actual: declared,
        });
    }

    let Some(body) = response.body() else {
        controller.abort();
        return Err(ClassicBootstrapError::MissingResponseBody { path });
    };
    let reader: ReadableStreamDefaultReader = match body.get_reader().dyn_into() {
        Ok(reader) => reader,
        Err(_) => {
            absorb_promise(body.cancel());
            controller.abort();
            return Err(ClassicBootstrapError::InvalidStreamChunk { path });
        }
    };

    let result = read_stream_bounded(
        reader,
        &path,
        max_bytes,
        declared_length,
        &controller,
        &timeout_signal,
    )
    .await;
    if result.is_err() {
        controller.abort();
    }
    result
}

/// Cancel a response body without leaving an unhandled rejection behind; the
/// typed error is reported by the caller regardless.
fn cancel_response(response: &Response, controller: &AbortController) {
    if let Some(body) = response.body() {
        absorb_promise(body.cancel());
    }
    controller.abort();
}

/// Drive a cancellation promise to completion through `JsFuture` so a
/// rejection is consumed rather than surfacing as console noise.
fn absorb_promise(promise: js_sys::Promise) {
    wasm_bindgen_futures::spawn_local(async move {
        let _ = JsFuture::from(promise).await;
    });
}

async fn read_stream_bounded(
    reader: ReadableStreamDefaultReader,
    path: &str,
    max_bytes: u64,
    declared_length: Option<u64>,
    controller: &AbortController,
    timeout_signal: &AbortSignal,
) -> Result<Vec<u8>, ClassicBootstrapError> {
    let result = read_stream_inner(&reader, path, max_bytes, declared_length, timeout_signal).await;
    match &result {
        Ok(_) => reader.release_lock(),
        Err(_) => {
            absorb_promise(reader.cancel());
            controller.abort();
        }
    }
    result
}

async fn read_stream_inner(
    reader: &ReadableStreamDefaultReader,
    path: &str,
    max_bytes: u64,
    declared_length: Option<u64>,
    timeout_signal: &AbortSignal,
) -> Result<Vec<u8>, ClassicBootstrapError> {
    let path_owned = path.to_string();
    let mut bytes = match declared_length {
        Some(declared) => Vec::with_capacity(usize::try_from(declared).unwrap_or(0)),
        None => Vec::new(),
    };
    let mut read_count = 0usize;
    loop {
        read_count += 1;
        if read_count > MAX_STREAM_READS_PER_FILE {
            return Err(ClassicBootstrapError::StreamReadLimit {
                path: path_owned,
                limit: MAX_STREAM_READS_PER_FILE,
            });
        }
        let read_result = match JsFuture::from(reader.read()).await {
            Ok(value) => value,
            Err(_) => {
                return Err(if timeout_signal.aborted() {
                    ClassicBootstrapError::RequestTimedOut { path: path_owned }
                } else {
                    ClassicBootstrapError::FetchRejected { path: path_owned }
                });
            }
        };
        // ReadableStreamReadResult is a dictionary, not a global constructor:
        // read its `done`/`value` fields without an instanceof cast.
        let done_value =
            js_sys::Reflect::get(&read_result, &JsValue::from_str("done")).map_err(|_| {
                ClassicBootstrapError::InvalidStreamChunk {
                    path: path_owned.clone(),
                }
            })?;
        let Some(done) = done_value.as_bool() else {
            return Err(ClassicBootstrapError::InvalidStreamChunk { path: path_owned });
        };
        if done {
            break;
        }
        let value =
            js_sys::Reflect::get(&read_result, &JsValue::from_str("value")).map_err(|_| {
                ClassicBootstrapError::InvalidStreamChunk {
                    path: path_owned.clone(),
                }
            })?;
        let chunk: Uint8Array =
            value
                .dyn_into()
                .map_err(|_| ClassicBootstrapError::InvalidStreamChunk {
                    path: path_owned.clone(),
                })?;
        let chunk_len = u64::from(chunk.length());
        let current_len = bytes.len() as u64;
        let Some(new_len) = checked_chunk_total(current_len, chunk_len, max_bytes) else {
            return Err(ClassicBootstrapError::LimitExceeded {
                path: path_owned,
                limit: max_bytes,
                actual: current_len.saturating_add(chunk_len),
            });
        };
        if let Some(declared) = declared_length
            && new_len > declared
        {
            return Err(ClassicBootstrapError::BodyExceedsDeclared {
                path: path_owned,
                declared,
                actual: new_len,
            });
        }
        if usize::try_from(new_len).is_err() {
            return Err(ClassicBootstrapError::LimitExceeded {
                path: path_owned,
                limit: max_bytes,
                actual: new_len,
            });
        }
        // Clone the JS chunk only after the u64 budget checks passed.
        let copied = chunk.to_vec();
        bytes.extend_from_slice(&copied);
    }
    let actual = bytes.len() as u64;
    if let Some(declared) = declared_length
        && actual != declared
    {
        return Err(ClassicBootstrapError::TruncatedBody {
            path: path_owned,
            expected: declared,
            actual,
        });
    }
    Ok(bytes)
}
