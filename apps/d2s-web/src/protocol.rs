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
/// Longest sanitized host failure (panic/readiness/timeout) detail shown in
/// the status label.
pub(crate) const MAX_HOST_FAILURE_CHARS: usize = 512;
/// Input window (Unicode scalar values) processed before redaction/bounding;
/// mirrors the JS `MAX_ERROR_INPUT` window. Inputs longer than this keep a
/// bounded head and a tail aligned to a whitespace token boundary.
pub(crate) const MAX_DIAGNOSTIC_INPUT_CHARS: usize = 8192;
/// Tail scalars kept from an over-window input (aligned to token boundary).
const DIAGNOSTIC_TAIL_SCALARS: usize = 256;
/// Head scalars kept from an over-window input.
const DIAGNOSTIC_HEAD_SCALARS: usize = MAX_DIAGNOSTIC_INPUT_CHARS - DIAGNOSTIC_TAIL_SCALARS;
/// Maximum tail scalars included in the final over-window diagnostic.
const DIAGNOSTIC_TAIL_BUDGET: usize = 96;
/// Replacement text for redacted path/URI-shaped untrusted tokens.
const REDACTED_PATH: &str = "<redacted-path>";
/// Bound on the quoted-token scan window; unterminated quoted tokens beyond
/// this window are never echoed (the remainder is redacted or dropped).
const MAX_QUOTED_SCAN_CHARS: usize = MAX_DIAGNOSTIC_INPUT_CHARS;

/// Format a trusted Rust-derived transport URL path as relative display text
/// (no leading slash) so the outward diagnostic sanitizer, which must treat
/// every slash-leading token as untrusted path-shaped text, keeps it readable
/// without any context-free `/pack/` exemption.
fn display_transport_path(path: &str) -> &str {
    path.strip_prefix('/').unwrap_or(path)
}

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
    GraphicsUnavailable,
    HostFailure {
        detail: String,
    },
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
                write!(
                    f,
                    "asset {} has no supported typed media type",
                    browser_diagnostic_with_limit(path, MAX_PATH_MESSAGE_CHARS)
                )
            }
            Self::HttpStatus { path, status } => {
                write!(
                    f,
                    "GET {} returned HTTP {status}, expected HTTP 200",
                    display_transport_path(path)
                )
            }
            Self::PartialContent { path } => {
                write!(
                    f,
                    "GET {} returned partial HTTP 206 content",
                    display_transport_path(path)
                )
            }
            Self::Redirected { path } => {
                write!(
                    f,
                    "GET {} was redirected; redirects are rejected",
                    display_transport_path(path)
                )
            }
            Self::FinalUrlMismatch { path } => {
                write!(
                    f,
                    "GET {} resolved to a different final URL",
                    display_transport_path(path)
                )
            }
            Self::ContentType {
                path,
                expected,
                actual,
            } => write!(
                f,
                "GET {} returned content type {}, expected {expected}",
                display_transport_path(path),
                browser_diagnostic_with_limit(actual, MAX_HEADER_MESSAGE_CHARS)
            ),
            Self::ContentRange { path } => {
                write!(
                    f,
                    "GET {} returned a forbidden Content-Range header",
                    display_transport_path(path)
                )
            }
            Self::InvalidContentLength { path } => {
                write!(
                    f,
                    "GET {} returned an invalid Content-Length header",
                    display_transport_path(path)
                )
            }
            Self::MissingResponseBody { path } => {
                write!(
                    f,
                    "GET {} returned no bounded response body",
                    display_transport_path(path)
                )
            }
            Self::LimitExceeded {
                path,
                limit,
                actual,
            } => write!(
                f,
                "GET {} payload of at least {actual} bytes exceeds the bounded transfer budget of {limit} bytes",
                display_transport_path(path)
            ),
            Self::BudgetExhausted { path, limit } => write!(
                f,
                "no remaining staging budget for GET {} (plan total limit {limit} bytes)",
                display_transport_path(path)
            ),
            Self::BodyExceedsDeclared {
                path,
                declared,
                actual,
            } => write!(
                f,
                "GET {} body of at least {actual} bytes exceeds its declared {declared} bytes",
                display_transport_path(path)
            ),
            Self::TruncatedBody {
                path,
                expected,
                actual,
            } => write!(
                f,
                "GET {} body was truncated: received {actual} of {expected} declared bytes",
                display_transport_path(path)
            ),
            Self::InvalidStreamChunk { path } => {
                write!(
                    f,
                    "GET {} returned a non-byte or malformed stream chunk",
                    display_transport_path(path)
                )
            }
            Self::StreamReadLimit { path, limit } => {
                write!(
                    f,
                    "GET {} exceeded the bounded {limit} stream read count",
                    display_transport_path(path)
                )
            }
            Self::RequestTimedOut { path } => {
                write!(
                    f,
                    "GET {} timed out before the bounded transfer completed",
                    display_transport_path(path)
                )
            }
            Self::BootstrapTimedOut { path } => {
                write!(
                    f,
                    "browser bootstrap deadline expired before GET {}",
                    display_transport_path(path)
                )
            }
            Self::FetchRejected { path } => write!(
                f,
                "GET {} failed or was rejected by the browser (network error or redirected response)",
                display_transport_path(path)
            ),
            Self::Scene(error) => {
                // Outward display boundary: route every scene error through
                // the checked label (path-shaped token redaction, digest
                // redaction, control-character replacement and length bound)
                // so raw provenance values never reach the page status.
                write!(f, "classic scene failure: {}", crate::scene_error(error))
            }
            Self::GraphicsUnavailable => write!(
                f,
                "no usable WebGL2 graphics context is available for the Classic renderer"
            ),
            Self::HostFailure { detail } => write!(
                f,
                "classic application host failure: {}",
                browser_diagnostic_with_limit(detail, MAX_HOST_FAILURE_CHARS)
            ),
            Self::AppStartupFailed => write!(
                f,
                "Classic scene application did not report renderer and scene readiness"
            ),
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
            path: browser_diagnostic_with_limit(asset_rel, MAX_PATH_MESSAGE_CHARS),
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
            path: sanitize_for_message(asset_rel, MAX_PATH_MESSAGE_CHARS),
        })
    }
}

/// Outward-facing sanitized diagnostic for any warning/error text shown in
/// the browser status label, promise rejection or console.
///
/// The text is processed in this order:
/// 1. path/URI-shaped tokens are replaced with `<redacted-path>` — quoted
///    tokens (single or double quotes, honor `\"` escapes) are scanned to
///    their closing quote so paths containing spaces are redacted whole;
///    unquoted tokens are matched on explicit path prefixes/schemes rather
///    than a naive slash replacement, so MIME types such as
///    `application/json`, HTTP phrases such as `expected HTTP 200` and the
///    literal `'/'` separator note survive intact. This runs BEFORE digest
///    redaction: a hex run ending in a drive letter (for example 31 `a`
///    characters followed by `C:Users...`) must still see the letter-colon
///    path prefix, which digest redaction would otherwise erase;
/// 2. long hexadecimal digests are replaced with `<digest>`;
/// 3. non-printable characters are replaced with `?` and the result is
///    bounded to `max_chars` characters (with a trailing `...` marker).
///
/// Only the documented MIME shape and bare `/` are exempt from quoted
/// redaction; every absolute POSIX, Windows drive/UNC, `file:` URI, network
/// URI and parent-relative path is redacted regardless of its first path
/// component (no `/Users`-specific shortcut).
pub(crate) fn browser_diagnostic_with_limit(raw: &str, max_chars: usize) -> String {
    // Count scalars while retaining only a bounded head and tail so huge
    // diagnostics never allocate large intermediate strings. Scalar
    // iteration never splits UTF-8.
    let mut count = 0usize;
    let mut head = String::new();
    // Each retained tail scalar is paired with whether it carries path/quote
    // context: a separator or quote (`/ \ " ' ~`) or a drive/URI-scheme
    // prefix (`C:`, `file:` — any ASCII letter immediately followed by `:`),
    // matching the token redactor's path triggers. Context that is evicted
    // from the ring (the dropped middle), present in the head, or present in
    // the raw tail makes independent tail redaction unsafe.
    let mut tail: std::collections::VecDeque<(char, bool)> =
        std::collections::VecDeque::with_capacity(DIAGNOSTIC_TAIL_SCALARS + 1);
    let mut dropped_middle_unsafe = false;
    let mut head_has_unsafe_context = false;
    let mut prev_was_ascii_alpha = false;
    for ch in raw.chars() {
        let char_has_context =
            matches!(ch, '/' | '\\' | '"' | '\'' | '~') || (ch == ':' && prev_was_ascii_alpha);
        prev_was_ascii_alpha = ch.is_ascii_alphabetic();
        if count < DIAGNOSTIC_HEAD_SCALARS {
            if char_has_context {
                head_has_unsafe_context = true;
            }
            head.push(ch);
        } else {
            if tail.len() == DIAGNOSTIC_TAIL_SCALARS
                && let Some((_, evicted_context)) = tail.pop_front()
                && evicted_context
            {
                dropped_middle_unsafe = true;
            }
            tail.push_back((ch, char_has_context));
        }
        count += 1;
    }
    if count <= MAX_DIAGNOSTIC_INPUT_CHARS {
        // Path detection runs BEFORE digest redaction: digest redaction
        // replaces a long hex run with `<digest>`, which would otherwise
        // erase the drive-letter context of an embedded slash-less prefix
        // (for example 31 `a` characters followed by `C:Users...` becomes
        // `<digest>:Users...`, where `:` no longer follows an ASCII letter).
        let path_redacted = redact_path_like_tokens(raw);
        let digest_redacted = redact_hex_digests(&path_redacted);
        return sanitize_for_message(&digest_redacted, max_chars);
    }
    // Over-window input: redact the head and a whitespace-aligned tail
    // independently (tokens split at the cut boundary are never joined), then
    // fit head + " ... " + tail within `max_chars` scalars. The explicit
    // marker shows the diagnostic was truncated.
    let raw_tail_unsafe = tail.iter().any(|(_, context)| *context);
    let tail_raw: String = tail.iter().map(|(ch, _)| *ch).collect();
    let aligned_start = tail_raw
        .char_indices()
        .find(|(_, c)| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000B}' | '\u{000C}'))
        .map(|(idx, c)| idx + c.len_utf8());
    let tail_aligned = aligned_start.map(|idx| &tail_raw[idx..]).unwrap_or("");
    // Context-free tail retention: the head/tail cut can fall inside a quoted
    // token or a path, so any retained tail containing path/quote context is
    // unsafe to redact independently (a filename after whitespace could be
    // exposed once its slash-bearing prefix was cut away). Only tails without
    // such context are kept; otherwise the diagnostic is head + "...".
    // A quoted token or path may open in the head or the dropped middle and
    // continue into the tail, so a head or raw-tail containing quote/path
    // context makes any retained tail unsafe. Check the RAW tail (before
    // whitespace alignment), not only the aligned suffix, and treat path
    // context in the head (separators, quotes, or drive/URI-scheme prefixes
    // like `C:` / `file:`) as unsafe: a path starting in the head can
    // continue through the evicted middle into a filename-only suffix.
    // `raw_tail_unsafe` already covers the aligned suffix (a subset of the
    // raw tail), so no separate aligned-tail context check is needed.
    let tail_safe = !head_has_unsafe_context
        && !raw_tail_unsafe
        && !dropped_middle_unsafe
        && !tail_aligned.is_empty();
    let map_ascii = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_graphic() || c == ' ' {
                    c
                } else {
                    '?'
                }
            })
            .collect()
    };
    let head_clean = map_ascii(&redact_hex_digests(&redact_path_like_tokens(&head)));
    let tail_clean = if tail_safe {
        map_ascii(&redact_hex_digests(&redact_path_like_tokens(tail_aligned)))
    } else {
        String::new()
    };
    let tail_budget = DIAGNOSTIC_TAIL_BUDGET.min(max_chars / 4);
    let head_budget = max_chars.saturating_sub(5 + tail_budget);
    let mut out: String = head_clean.chars().take(head_budget).collect();
    let tail_part: String = tail_clean.chars().take(tail_budget).collect();
    if tail_part.is_empty() {
        out.push_str("...");
    } else {
        out.push_str(" ... ");
        out.push_str(&tail_part);
    }
    out
}

/// Browser status/rejection diagnostic with the standard bounded length.
pub(crate) fn browser_diagnostic(raw: &str) -> String {
    browser_diagnostic_with_limit(raw, MAX_SCENE_MESSAGE_CHARS)
}

/// Typed scene error map to its bounded outward-facing diagnostic.
pub(crate) fn scene_error_display(error: &ClassicSceneError) -> String {
    browser_diagnostic(&error.to_string())
}

/// True when `s` is a single dotted media type such as `application/json`
/// (or one with safe `key=value` parameters such as
/// `text/html; charset=utf-8`), never a filesystem path.
fn is_mime_like(s: &str) -> bool {
    let mut parts = s.split(';');
    let essence = parts.next().unwrap_or("").trim();
    if !is_mime_essence(essence) {
        return false;
    }
    for parameter in parts {
        let parameter = parameter.trim();
        if parameter.is_empty() {
            continue;
        }
        let Some((key, value)) = parameter.split_once('=') else {
            return false;
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() || value.is_empty() {
            return false;
        }
        let token_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+');
        if !key.chars().all(token_char) || !value.chars().all(token_char) {
            return false;
        }
    }
    true
}

/// Exact media-type essences the bootstrap diagnostics may legitimately
/// echo. Any other `token/token` shape is treated as untrusted path-like text
/// (for example a provenance/manifest key `CONTROLLED/SECRET`).
const KNOWN_MEDIA_TYPE_ESSENCES: &[&str] = &[
    "application/json",
    "application/octet-stream",
    "application/wasm",
    "application/pdf",
    "text/html",
    "text/plain",
    "text/javascript",
    "text/css",
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/svg+xml",
];

fn is_mime_essence(s: &str) -> bool {
    KNOWN_MEDIA_TYPE_ESSENCES
        .iter()
        .any(|known| s.eq_ignore_ascii_case(known))
}

/// Explicit Windows drive prefix such as `C:\...`, `D:/...` or `C:relative`.
fn has_windows_drive_prefix(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Marker for a slash-less Windows-drive or URI-scheme prefix embedded in a
/// token (for example `C:relative`, `file:relative`, or an attacker-prefixed
/// run such as `xxxC:Users.smurf.private`): an ASCII alphabetic character
/// immediately followed by `:` whose next character is not whitespace, a
/// second `:`, or a slash/backslash (those shapes are handled by the token
/// boundary, scheme, or separator rules). Returns `true` so the caller treats
/// the token as path-shaped.
fn has_slashless_drive_or_uri_prefix(token: &str) -> bool {
    let mut chars = token.chars().peekable();
    let mut prev: Option<char> = None;
    while let Some(ch) = chars.next() {
        if ch == ':'
            && prev.is_some_and(|c| c.is_ascii_alphabetic())
            && let Some(next) = chars.peek().copied()
            && !next.is_whitespace()
            && !matches!(next, ':' | '/' | '\\')
        {
            return true;
        }
        prev = Some(ch);
    }
    false
}

/// Index of a slash inside an otherwise plain unquoted token that starts a
/// path-shaped substring after a field delimiter (for example
/// `prefix::/Users/x`, `label:/a/b`, `x=(/a/b)`). Returns the byte index of
/// the slash so the caller can keep the typed prefix and redact the rest.
fn embedded_path_start(token: &str) -> Option<usize> {
    for (idx, ch) in token.char_indices() {
        if ch == '/' && idx > 0 {
            let previous = token[..idx].chars().next_back();
            if previous.is_some_and(|c| !c.is_ascii_alphanumeric()) {
                return Some(idx);
            }
        }
    }
    None
}

/// Whether an already-delimited token (quoted content or unquoted word core)
/// is path/URI-shaped untrusted text that must not be echoed.
fn is_path_like_token(value: &str) -> bool {
    if value.is_empty() || value == "/" {
        return false;
    }
    if is_mime_like(value) {
        return false;
    }
    let file_scheme = value
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"));
    value.starts_with('/')
        || value.starts_with('~')
        || value.starts_with('\\')
        || has_windows_drive_prefix(value)
        || file_scheme
        || value.contains("://")
        || value.starts_with("./")
        || value.starts_with("../")
        || value.contains("/../")
        || value.contains("/./")
        || value.contains('\\')
        || has_slashless_drive_or_uri_prefix(value)
}

/// Bare filename-like token (for example `secret.json`) that may be the
/// whitespace-separated filename half of an unquoted path whose path prefix
/// was just redacted. Only consulted immediately after a redacted path token
/// so ordinary typed filenames elsewhere (for example a hash-mismatch asset
/// name) are preserved.
fn is_bare_filename_token(value: &str) -> bool {
    if value.len() < 3 || value == "/" || value == "." || value == ".." {
        return false;
    }
    if is_mime_like(value) {
        return false;
    }
    let has_alpha = value.chars().any(|c| c.is_ascii_alphanumeric());
    let has_dot = value.contains('.');
    has_alpha
        && has_dot
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Redact the inner content of a quoted token when it is path-shaped,
/// contains an embedded path after an arbitrary delimiter (`prefix::/abs`,
/// `key=/abs`) or a whitespace-bearing relative path. Returns `None` when the
/// content is safe to keep verbatim.
fn redacted_quoted_content(content: &str) -> Option<String> {
    if content.is_empty() || content == "/" || is_mime_like(content) {
        return None;
    }
    if is_path_like_token(content)
        || (content.contains('/') && content.chars().any(char::is_whitespace))
    {
        return Some(REDACTED_PATH.to_string());
    }
    let rescanned = redact_path_like_tokens(content);
    if rescanned != content {
        return Some(rescanned);
    }
    None
}

/// Redact path/URI-shaped tokens from a diagnostic string.
fn redact_path_like_tokens(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    // Set when the previous token was emitted as `<redacted-path>` so a bare
    // filename token immediately following it (the whitespace-separated
    // filename half of an unquoted path) is redacted too.
    let mut prev_redacted = false;
    while !rest.is_empty() {
        let first = rest.chars().next().expect("non-empty remainder");
        if first == '"' || first == '\'' {
            let quote = first;
            let after_open = &rest[quote.len_utf8()..];
            let mut close_idx: Option<usize> = None;
            let mut escaped = false;
            let mut truncated = false;
            for (scanned, (idx, c)) in after_open.char_indices().enumerate() {
                if scanned >= MAX_QUOTED_SCAN_CHARS {
                    truncated = true;
                    break;
                }
                if escaped {
                    escaped = false;
                    continue;
                }
                if c == '\\' {
                    if quote == '"' {
                        escaped = true;
                        continue;
                    }
                    // Single-quoted Windows-style paths keep literal
                    // backslashes; only an escaped quote/backslash is an
                    // escape sequence there.
                    if matches!(
                        after_open[idx + 1..].chars().next(),
                        Some('\'') | Some('\\')
                    ) {
                        escaped = true;
                        continue;
                    }
                }
                if c == quote {
                    close_idx = Some(idx);
                    break;
                }
            }
            let content = match close_idx {
                Some(idx) => &after_open[..idx],
                None => after_open,
            };
            // If the closing quote is beyond the bounded scan window, inspect
            // only the scanned prefix; a path-shaped prefix redacts to the
            // end of the string so no suffix of a huge path can leak.
            let (prefix, rest_is_unbounded) = if truncated {
                let end = content
                    .char_indices()
                    .nth(MAX_QUOTED_SCAN_CHARS)
                    .map(|(idx, _)| idx)
                    .unwrap_or(content.len());
                (&content[..end], true)
            } else {
                (content, false)
            };
            let quoted_redaction = redacted_quoted_content(prefix);
            let quoted_redaction = match quoted_redaction {
                None if prev_redacted && is_bare_filename_token(prefix) => {
                    Some(REDACTED_PATH.to_string())
                }
                other => other,
            };
            match quoted_redaction {
                Some(redacted) => {
                    out.push(quote);
                    out.push_str(&redacted);
                    prev_redacted = true;
                    if truncated || close_idx.is_none() {
                        // Unterminated or longer than the scan window: stop
                        // here so no suffix of a huge value can leak.
                        break;
                    }
                    out.push(quote);
                    rest = &after_open[close_idx.expect("checked above") + quote.len_utf8()..];
                }
                None => {
                    prev_redacted = false;
                    if rest_is_unbounded {
                        // Beyond the bounded scan window with no path shape
                        // in the scanned prefix: stop; the final length bound
                        // would drop the remainder anyway.
                        out.push(quote);
                        out.push_str(prefix);
                        break;
                    }
                    out.push(quote);
                    out.push_str(content);
                    if let Some(idx) = close_idx {
                        out.push(quote);
                        rest = &after_open[idx + quote.len_utf8()..];
                    } else {
                        // Unterminated quote: match the JS sanitizer, which
                        // leaves the closing quote absent.
                        break;
                    }
                }
            }
            continue;
        }
        if first.is_whitespace() {
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        // Unquoted token up to whitespace or a quote character.
        let end = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || *c == '"' || *c == '\'')
            .map(|(idx, _)| idx)
            .unwrap_or(rest.len());
        let token = &rest[..end];
        let was_redacted = push_unquoted_token(token, prev_redacted, &mut out);
        prev_redacted = was_redacted;
        rest = &rest[end..];
    }
    out
}

/// Emit one unquoted token. Returns `true` when the token was emitted as
/// `<redacted-path>` (so a following bare filename token is redacted too).
fn push_unquoted_token(token: &str, prev_redacted: bool, out: &mut String) -> bool {
    // Keep trailing sentence punctuation outside the redaction marker.
    let trimmed_len = token
        .char_indices()
        .rev()
        .find(|(_, c)| !matches!(c, ',' | ';' | ':' | ')' | ']' | '}' | '.' | '!' | '?'))
        .map(|(idx, c)| idx + c.len_utf8())
        .unwrap_or(0);
    let (core, trailing) = token.split_at(trimmed_len);
    if core.is_empty() {
        out.push_str(token);
        return false;
    }
    if prev_redacted && is_bare_filename_token(core) {
        out.push_str(REDACTED_PATH);
        out.push_str(trailing);
        return true;
    }
    if let Some((prefix, value)) = core.split_once('=')
        && !prefix.is_empty()
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !value.is_empty()
    {
        if is_mime_like(value)
            && embedded_path_start(value).is_none()
            && !is_path_like_token(value)
            && !(prev_redacted && is_bare_filename_token(value))
        {
            out.push_str(token);
            return false;
        } else if is_path_like_token(value)
            || embedded_path_start(value).is_some()
            || value.contains('/')
            || (prev_redacted && is_bare_filename_token(value))
        {
            out.push_str(prefix);
            out.push('=');
            out.push_str(REDACTED_PATH);
            out.push_str(trailing);
            return true;
        } else {
            out.push_str(token);
            return false;
        }
    }
    if core == "/" {
        out.push_str(token);
        return false;
    }
    if is_path_like_token(core) {
        out.push_str(REDACTED_PATH);
        out.push_str(trailing);
        return true;
    }
    if is_mime_like(core) {
        out.push_str(token);
        return false;
    }
    if let Some(index) = embedded_path_start(core) {
        if core[..index].contains('/') {
            // The text before the delimiter is itself path-like (for example
            // `gear.json.anims.CONTROLLED/SECRET?/x`): redact the whole token
            // so no relative path prefix leaks.
            out.push_str(REDACTED_PATH);
        } else {
            out.push_str(&core[..index]);
            out.push_str(REDACTED_PATH);
        }
        out.push_str(trailing);
        return true;
    }
    if core.contains('/') {
        out.push_str(REDACTED_PATH);
        out.push_str(trailing);
        return true;
    }
    out.push_str(token);
    false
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

/// DOM element id of the validated Normal HUD text node.
#[allow(dead_code)]
pub(crate) const NORMAL_HUD_ELEMENT_ID: &str = "normal-hud";

/// Every `data-normal-*` canvas diagnostic attribute written by the Normal
/// browser runtime. Faults, context loss and panics clear this exact set so a
/// failed/lost renderer can never keep stale readiness metadata.
#[allow(dead_code)]
pub(crate) const NORMAL_DATASET_ATTRIBUTES: &[&str] = &[
    "data-normal-ready",
    "data-normal-screen",
    "data-normal-tick",
    "data-normal-ui-revision",
    "data-normal-snapshot-seq",
    "data-normal-session",
    "data-normal-context-lost",
    "data-normal-started",
    "data-normal-pack-files",
    "data-normal-pack-bytes",
    "data-normal-provenance-bytes",
];

/// Matching HTML `dataset` camelCase keys cleared by the page failure bridge.
#[allow(dead_code)]
pub(crate) const NORMAL_DATASET_KEYS: &[&str] = &[
    "normalReady",
    "normalScreen",
    "normalTick",
    "normalUiRevision",
    "normalSnapshotSeq",
    "normalSession",
    "normalContextLost",
    "normalStarted",
    "normalPackFiles",
    "normalPackBytes",
    "normalProvenanceBytes",
];

/// Public bootstrap contract constants checked by native tests and the HTML
/// bootstrap. They are document constants, not hidden transport budgets;
/// staged file budgets always come from the live plan.
#[allow(dead_code)]
pub(crate) const fn _protocol_references() -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    u32,
    u32,
) {
    (
        CLASSIC_STATUS_LABEL,
        crate::NORMAL_STATUS_LABEL,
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
