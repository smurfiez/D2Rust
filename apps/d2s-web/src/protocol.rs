//! Pure, host-independent Classic browser bootstrap protocol rules.
//!
//! These rules are shared by the WASM transport (`browser.rs`) and native
//! unit tests. Nothing here performs network, DOM, filesystem or simulation
//! access; the WASM layer applies these checks to every response before
//! handing bounded bytes to `ClassicBrowserPackPlan::stage_file`.

use d2s_bevy::{ClassicBrowserPackPlan, ClassicSceneError, MemoryPackLimits};

use crate::{
    CLASSIC_STATUS_LABEL, OVERALL_BOOTSTRAP_TIMEOUT_MS, PACK_PROVENANCE_URL_PATH, PACK_URL_PREFIX,
    REQUEST_TIMEOUT_MS,
};

/// Longest header value echoed in a typed error message.
const MAX_HEADER_MESSAGE_CHARS: usize = 64;
/// Longest relative path echoed in a typed error message (the path guard
/// already bounds asset paths to 1024 bytes).
const MAX_PATH_MESSAGE_CHARS: usize = 1024;
/// Longest sanitized Classic scene error text shown in the status label.
const MAX_SCENE_MESSAGE_CHARS: usize = 512;

/// Expected media type for one bounded pack transport payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpectedMime {
    Json,
    Png,
    OctetStream,
}

impl ExpectedMime {
    /// Exact media type essence accepted for this payload.
    pub(crate) const fn media_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Png => "image/png",
            Self::OctetStream => "application/octet-stream",
        }
    }
}

/// Outcome of the status/redirect/final-URL response contract check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResponseContractError {
    PartialContent,
    NonOk(u16),
    Redirected,
    FinalUrlMismatch,
}

/// Typed, visible Classic browser bootstrap failure.
///
/// Messages contain only the relative pack URL path (never an absolute
/// filesystem path, raw provenance JSON, raw manifest bytes or serialized
/// response values) and a bounded, sanitized description where a server
/// header is echoed.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum ClassicBootstrapError {
    BrowserEnvironment {
        reason: &'static str,
    },
    InvalidAssetUrlPath {
        path: String,
    },
    UnknownAssetContentType {
        path: String,
    },
    HttpStatus {
        path: String,
        status: u16,
    },
    PartialContent {
        path: String,
    },
    Redirected {
        path: String,
    },
    FinalUrlMismatch {
        path: String,
    },
    ContentType {
        path: String,
        expected: &'static str,
        actual: String,
    },
    ContentRange {
        path: String,
    },
    InvalidContentLength {
        path: String,
    },
    MissingResponseBody {
        path: String,
    },
    LimitExceeded {
        path: String,
        limit: u64,
        actual: u64,
    },
    BudgetExhausted {
        path: String,
        limit: u64,
    },
    BodyExceedsDeclared {
        path: String,
        declared: u64,
        actual: u64,
    },
    TruncatedBody {
        path: String,
        expected: u64,
        actual: u64,
    },
    InvalidStreamChunk {
        path: String,
    },
    StreamReadLimit {
        path: String,
        limit: usize,
    },
    RequestTimedOut {
        path: String,
    },
    BootstrapTimedOut {
        path: String,
    },
    FetchRejected {
        path: String,
    },
    Scene(ClassicSceneError),
    AppStartupFailed,
}

impl std::fmt::Display for ClassicBootstrapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BrowserEnvironment { reason } => {
                write!(f, "browser environment is unavailable: {reason}")
            }
            Self::InvalidAssetUrlPath { path } => {
                write!(f, "asset URL path {path} is not a bounded raw pack path")
            }
            Self::UnknownAssetContentType { path } => {
                write!(f, "asset {path} has no supported typed media type")
            }
            Self::HttpStatus { path, status } => {
                write!(f, "GET {path} returned HTTP {status}, expected HTTP 200")
            }
            Self::PartialContent { path } => {
                write!(f, "GET {path} returned partial HTTP 206 content")
            }
            Self::Redirected { path } => {
                write!(f, "GET {path} was redirected; redirects are rejected")
            }
            Self::FinalUrlMismatch { path } => {
                write!(f, "GET {path} resolved to a different final URL")
            }
            Self::ContentType {
                path,
                expected,
                actual,
            } => write!(
                f,
                "GET {path} returned content type {actual}, expected {expected}"
            ),
            Self::ContentRange { path } => {
                write!(f, "GET {path} returned a forbidden Content-Range header")
            }
            Self::InvalidContentLength { path } => {
                write!(f, "GET {path} returned an invalid Content-Length header")
            }
            Self::MissingResponseBody { path } => {
                write!(f, "GET {path} returned no bounded response body")
            }
            Self::LimitExceeded {
                path,
                limit,
                actual,
            } => write!(
                f,
                "GET {path} payload of at least {actual} bytes exceeds the bounded transfer budget of {limit} bytes"
            ),
            Self::BudgetExhausted { path, limit } => write!(
                f,
                "no remaining staging budget for GET {path} (plan total limit {limit} bytes)"
            ),
            Self::BodyExceedsDeclared {
                path,
                declared,
                actual,
            } => write!(
                f,
                "GET {path} body of at least {actual} bytes exceeds its declared {declared} bytes"
            ),
            Self::TruncatedBody {
                path,
                expected,
                actual,
            } => write!(
                f,
                "GET {path} body was truncated: received {actual} of {expected} declared bytes"
            ),
            Self::InvalidStreamChunk { path } => {
                write!(
                    f,
                    "GET {path} returned a non-byte or malformed stream chunk"
                )
            }
            Self::StreamReadLimit { path, limit } => {
                write!(
                    f,
                    "GET {path} exceeded the bounded {limit} stream read count"
                )
            }
            Self::RequestTimedOut { path } => {
                write!(
                    f,
                    "GET {path} timed out before the bounded transfer completed"
                )
            }
            Self::BootstrapTimedOut { path } => {
                write!(f, "browser bootstrap deadline expired before GET {path}")
            }
            Self::FetchRejected { path } => write!(
                f,
                "GET {path} failed or was rejected by the browser (network error or redirected response)"
            ),
            Self::Scene(error) => {
                // Bound and sanitize: provenance parse errors can embed a
                // server-supplied raw path value, so the displayed text keeps
                // typed meaning and relative paths only within a fixed cap.
                let redacted = redact_hex_digests(&error.to_string());
                write!(
                    f,
                    "classic scene failure: {}",
                    sanitize_for_message(&redacted, MAX_SCENE_MESSAGE_CHARS)
                )
            }
            Self::AppStartupFailed => write!(f, "Classic scene application did not start cleanly"),
        }
    }
}

impl std::error::Error for ClassicBootstrapError {}

impl From<ClassicSceneError> for ClassicBootstrapError {
    fn from(error: ClassicSceneError) -> Self {
        Self::Scene(error)
    }
}

/// Per-file provenance cap: the default memory-pack per-file bound. The
/// staged asset budgets themselves always come from `plan.limits()`.
pub(crate) fn provenance_max_bytes() -> u64 {
    MemoryPackLimits::default().max_file_bytes
}

/// Validate that an already-typed raw relative asset path can be placed under
/// the exact `/pack/` URL prefix without rewriting, percent-decoding or
/// fragment/query injection.
pub(crate) fn pack_asset_url_path(asset_rel: &str) -> Result<String, ClassicBootstrapError> {
    const INVALID: &[char] = &['?', '#', '%', '\\'];
    let invalid = asset_rel.is_empty()
        || asset_rel.starts_with('/')
        || asset_rel.ends_with('/')
        || asset_rel.contains(INVALID)
        || asset_rel
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if invalid {
        return Err(ClassicBootstrapError::InvalidAssetUrlPath {
            path: sanitize_for_message(asset_rel, MAX_PATH_MESSAGE_CHARS),
        });
    }
    Ok(format!("{PACK_URL_PREFIX}{asset_rel}"))
}

/// Resolve the typed expected media type from an asset's extension. Unknown
/// extensions are a typed failure rather than a guessed content type.
pub(crate) fn expected_mime_for_asset_path(
    asset_rel: &str,
) -> Result<ExpectedMime, ClassicBootstrapError> {
    let extension = asset_rel
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    if extension.eq_ignore_ascii_case("json") {
        Ok(ExpectedMime::Json)
    } else if extension.eq_ignore_ascii_case("png") {
        Ok(ExpectedMime::Png)
    } else if extension.eq_ignore_ascii_case("bin") {
        Ok(ExpectedMime::OctetStream)
    } else {
        Err(ClassicBootstrapError::UnknownAssetContentType {
            path: sanitize_for_message(
                &format!("{PACK_URL_PREFIX}{asset_rel}"),
                MAX_PATH_MESSAGE_CHARS,
            ),
        })
    }
}

/// Redact long hexadecimal digests from a diagnostic string so a displayed
/// failure keeps its typed meaning and relative path without echoing raw
/// provenance hash metadata.
pub(crate) fn redact_hex_digests(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 32 && run.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            out.push_str("<digest>");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for ch in raw.chars() {
        if ch.is_ascii_hexdigit() {
            run.push(ch);
        } else {
            flush(&mut run, &mut out);
            out.push(ch);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Bound a server-provided string for safe inclusion in a typed error message.
pub(crate) fn sanitize_for_message(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut truncated = false;
    for (count, ch) in raw.chars().enumerate() {
        if count >= max_chars {
            truncated = true;
            break;
        }
        if ch.is_ascii_graphic() || ch == ' ' {
            out.push(ch);
        } else {
            out.push('?');
        }
    }
    if truncated {
        out.push_str("...");
    }
    if out.is_empty() {
        out.push_str("<empty>");
    }
    out
}

/// Validate the minimal safe same-origin response contract: HTTP 200 only,
/// no partial-content/redirected response and an exact final URL match.
pub(crate) fn validate_response_contract(
    status: u16,
    ok: bool,
    redirected: bool,
    response_url: &str,
    request_url: &str,
) -> Result<(), ResponseContractError> {
    if status == 206 {
        return Err(ResponseContractError::PartialContent);
    }
    if !ok || status != 200 {
        return Err(ResponseContractError::NonOk(status));
    }
    if redirected {
        return Err(ResponseContractError::Redirected);
    }
    if response_url != request_url {
        return Err(ResponseContractError::FinalUrlMismatch);
    }
    Ok(())
}

/// Strictly validate a `Content-Type` header against the expected media type.
///
/// JSON accepts the bare type or a single `charset=utf-8` parameter (matching
/// the host's `application/json; charset=utf-8`). PNG and `.bin` require the
/// bare exact type with no parameters. On failure the returned string is a
/// bounded sanitized description of the actual header for display.
pub(crate) fn check_content_type(
    expected: ExpectedMime,
    header: Option<&str>,
) -> Result<(), String> {
    let Some(raw) = header else {
        return Err("<missing>".to_string());
    };
    let mut parts = raw.split(';');
    let essence = parts.next().unwrap_or("").trim();
    if !essence.eq_ignore_ascii_case(expected.media_type()) {
        return Err(sanitize_for_message(raw, MAX_HEADER_MESSAGE_CHARS));
    }
    let mut saw_json_charset = false;
    for parameter in parts {
        let parameter = parameter.trim();
        if parameter.is_empty() {
            return Err(sanitize_for_message(raw, MAX_HEADER_MESSAGE_CHARS));
        }
        if expected == ExpectedMime::Json
            && !saw_json_charset
            && parameter.eq_ignore_ascii_case("charset=utf-8")
        {
            saw_json_charset = true;
            continue;
        }
        return Err(sanitize_for_message(raw, MAX_HEADER_MESSAGE_CHARS));
    }
    Ok(())
}

/// Parse an optional `Content-Length` header as a strict non-negative decimal
/// integer. Missing -> `None`; present but malformed/negative/comma-joined or
/// overflowing -> typed invalid-header error.
pub(crate) fn parse_content_length(header: Option<&str>) -> Result<Option<u64>, ()> {
    let Some(raw) = header else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(());
    }
    trimmed.parse::<u64>().map(Some).map_err(|_| ())
}

/// Budget-check a streamed chunk length in `u64` arithmetic before copying
/// the chunk into the bounded payload buffer.
pub(crate) fn checked_chunk_total(current: u64, chunk_len: u64, max_bytes: u64) -> Option<u64> {
    let total = current.checked_add(chunk_len)?;
    (total <= max_bytes).then_some(total)
}

/// Public bootstrap contract constants checked by native tests and the HTML
/// bootstrap. They are document constants, not hidden transport budgets;
/// staged file budgets always come from the live plan.
#[allow(dead_code)]
pub(crate) const fn _protocol_references() -> (&'static str, &'static str, &'static str, u32, u32) {
    (
        CLASSIC_STATUS_LABEL,
        PACK_PROVENANCE_URL_PATH,
        PACK_URL_PREFIX,
        REQUEST_TIMEOUT_MS,
        OVERALL_BOOTSTRAP_TIMEOUT_MS,
    )
}

/// Compile-time proof that the plan type used by the transport is the shared
/// Rust plan re-export.
#[allow(dead_code)]
fn _plan_type_is_shared(plan: &ClassicBrowserPackPlan) -> u64 {
    plan.limits().max_file_bytes
}
