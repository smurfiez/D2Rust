//! Browser (wasm32) Classic asset bootstrap: the only place that performs
//! same-origin `fetch` and touches the DOM.
//!
//! Transport policy lives in `protocol.rs` and is shared with native unit
//! tests. This module adds the browser-only mechanics: bounded streaming via
//! `Response.body()` + `ReadableStreamDefaultReader`, `AbortSignal.timeout`
//! deadlines, one-shot `ClassicBrowserPackPlan::stage_file` calls in the
//! Rust-derived request order, sealing/finishing the validated prepared scene
//! and only then building/running the Classic Bevy app.

use js_sys::{Array, Date, Error as JsError, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, AbortSignal, HtmlElement, ReadableStreamDefaultReader, Request,
    RequestCredentials, RequestInit, RequestMode, RequestRedirect, Response,
};

use d2s_bevy::{
    ClassicBrowserPackPlan, ClassicSceneReport, PreparedClassicScene, build_app,
    build_classic_scene_app,
};

use crate::protocol::{
    ClassicBootstrapError, ExpectedMime, ResponseContractError, check_content_type,
    checked_chunk_total, expected_mime_for_asset_path, pack_asset_url_path, parse_content_length,
    provenance_max_bytes, validate_response_contract,
};
use crate::{
    CLASSIC_STATUS_LABEL, MAX_STREAM_READS_PER_FILE, OVERALL_BOOTSTRAP_TIMEOUT_MS,
    PACK_PROVENANCE_URL_PATH, REQUEST_TIMEOUT_MS,
};

const STATUS_ELEMENT_ID: &str = "shell-status";
const CANVAS_ELEMENT_ID: &str = "bevy";

/// Installs the console panic bridge. Does not start any application; the JS
/// bootstrap calls the explicit `demo` or `runClassic` exports after `init()`.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// Original Gate 1 procedural demonstration shell, explicit demo/default route
/// only. Never called by the classic route.
#[wasm_bindgen(js_name = demo)]
pub fn demo() {
    let _ = build_app().run();
}

/// Classic browser asset bootstrap entrypoint.
///
/// Resolves only after the validated `PreparedClassicScene` has been built,
/// the Classic scene app has started (`app.run()` returned success), and the
/// shell status element has been hidden. Any provenance, transport, staging,
/// preparation or app-start failure rejects with a typed error message.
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
    let mut app = build_classic_scene_app(prepared, None)?;
    write_scene_attributes(report, request_count, staged_bytes, provenance_bytes_len)?;
    let exit = app.run();
    if !exit.is_success() {
        return Err(ClassicBootstrapError::AppStartupFailed);
    }
    let elapsed_ms = (now_ms() - started_ms).max(0.0);
    set_canvas_attribute("data-classic-elapsed-ms", &format!("{elapsed_ms:.1}"))?;
    set_canvas_attribute("data-classic-started", "true")?;
    hide_status()?;
    Ok(())
}

/// Bound `window` or return a typed environment failure.
fn browser_window() -> Result<web_sys::Window, ClassicBootstrapError> {
    web_sys::window().ok_or(ClassicBootstrapError::BrowserEnvironment {
        reason: "window is unavailable",
    })
}

fn document_element(id: &str) -> Option<web_sys::Element> {
    let window = web_sys::window()?;
    let document = window.document()?;
    document.get_element_by_id(id)
}

fn set_status(text: &str) {
    let Some(element) = document_element(STATUS_ELEMENT_ID) else {
        return;
    };
    if let Ok(html) = element.clone().dyn_into::<HtmlElement>() {
        html.set_hidden(false);
    }
    element.set_text_content(Some(text));
}

fn hide_status() -> Result<(), ClassicBootstrapError> {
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

fn set_canvas_attribute(name: &str, value: &str) -> Result<(), ClassicBootstrapError> {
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

fn now_ms() -> f64 {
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
async fn fetch_bounded(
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
