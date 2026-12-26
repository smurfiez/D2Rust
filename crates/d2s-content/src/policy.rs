//! Permitted-content policy: portable relative paths, media/path rejection
//! and forbidden metadata/legacy-field scanning.

use serde_json::Value;

use crate::error::ContentError;

/// Maximum permitted semantic source file size in bytes (8 MiB), matching
/// the Node content-import `MAX_SOURCE_BYTES` limit. File-reading importers
/// must enforce this after reading bytes; this crate only validates typed
/// metadata and never reads files.
pub const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;

/// Maximum portable relative URI length in UTF-16 code units, matching the
/// Node `assertSafeRelativeUri` `uri.length > 512` check. This is deliberately
/// measured in UTF-16 code units (JS string length), not UTF-8 bytes.
pub const MAX_PORTABLE_URI_UTF16_UNITS: usize = 512;

/// Forbidden media/binary extensions from the content policy.
pub const FORBIDDEN_MEDIA_EXTENSIONS: &[&str] = &[
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".webp",
    ".bmp",
    ".ico",
    ".tga",
    ".dds",
    ".ktx",
    ".ktx2",
    ".glb",
    ".gltf",
    ".pkfx",
    ".particles",
    ".casc",
    ".mpq",
    ".m4a",
    ".wav",
    ".mp3",
    ".ogg",
    ".opus",
    ".flac",
    ".aac",
    ".opfs",
    ".zip",
    ".gz",
    ".7z",
    ".rar",
    ".mp4",
    ".webm",
    ".mov",
    ".avi",
    ".ttf",
    ".otf",
    ".woff",
    ".woff2",
    ".svg",
    ".psd",
    ".exe",
    ".dll",
    ".dylib",
    ".so",
];

const MEDIA_DIRECTORIES: &[&str] = &[
    "sprites",
    "sounds",
    "music",
    "audio",
    "textures",
    "images",
    "animations",
    "videos",
    "movies",
    "fonts",
    "shaders",
    "gpucache",
    "dawncache",
    "graphitecache",
    "webstorage",
    "blob_storage",
];

const FORBIDDEN_LOCAL_SEGMENTS: &[&str] = &["assets", ".local", "artifacts", ".git"];

/// Portable relative URI using POSIX `/` separators and no machine prefix.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PortableRelativeUri(String);

impl PortableRelativeUri {
    /// Validate and wrap a portable relative URI with an allowed extension
    /// set (for example `[".html", ".htm"]`).
    pub fn parse(
        uri: &str,
        label: &str,
        allowed_extensions: &[&str],
    ) -> Result<Self, ContentError> {
        if uri.is_empty() || uri.encode_utf16().count() > MAX_PORTABLE_URI_UTF16_UNITS {
            return Err(path_error(
                label,
                uri,
                "PATH_INVALID",
                "must be a non-empty relative URI string of at most 512 UTF-16 code units",
            ));
        }
        if uri.contains('\0') || uri.contains('\\') {
            return Err(path_error(
                label,
                uri,
                "PATH_INVALID",
                "must not contain NUL or backslashes",
            ));
        }
        let starts_absolute = uri.starts_with('/');
        let has_drive_prefix =
            uri.len() >= 2 && uri.as_bytes()[0].is_ascii_alphabetic() && uri.as_bytes()[1] == b':';
        if starts_absolute || has_drive_prefix || uri.contains(':') {
            return Err(path_error(
                label,
                uri,
                "MACHINE_SPECIFIC_PATH",
                "must be a relative URI without drive/scheme/machine prefix",
            ));
        }
        let segments: Vec<&str> = uri.split('/').collect();
        if segments
            .iter()
            .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
        {
            return Err(path_error(
                label,
                uri,
                "PATH_INVALID",
                "has empty, '.', or '..' path segments",
            ));
        }
        for segment in &segments {
            if segment.chars().any(|ch| ch <= '\u{1f}' || ch == '\u{7f}') {
                return Err(path_error(
                    label,
                    uri,
                    "PATH_INVALID",
                    "contains control characters",
                ));
            }
            let lower = segment.to_ascii_lowercase();
            if FORBIDDEN_LOCAL_SEGMENTS.contains(&lower.as_str()) {
                return Err(path_error(
                    label,
                    uri,
                    "UNAPPROVED_LOCAL_PATH",
                    &format!("points into unapproved local directory {segment:?}"),
                ));
            }
            if MEDIA_DIRECTORIES.contains(&lower.as_str()) {
                return Err(path_error(
                    label,
                    uri,
                    "MEDIA_PATH_REJECTED",
                    &format!("points into media directory {segment:?}"),
                ));
            }
        }
        let basename = segments
            .last()
            .copied()
            .ok_or_else(|| path_error(label, uri, "PATH_INVALID", "missing basename"))?;
        let extension = match basename.rfind('.') {
            Some(index) if index > 0 => basename[index..].to_ascii_lowercase(),
            _ => String::new(),
        };
        if FORBIDDEN_MEDIA_EXTENSIONS.contains(&extension.as_str()) {
            return Err(path_error(
                label,
                uri,
                "MEDIA_PATH_REJECTED",
                &format!("references forbidden media extension {extension}"),
            ));
        }
        if !allowed_extensions.contains(&extension.as_str()) {
            return Err(path_error(
                label,
                uri,
                "PATH_EXTENSION_REJECTED",
                &format!(
                    "extension {:?} is not in the allowed set {}",
                    extension,
                    allowed_extensions.join(", ")
                ),
            ));
        }
        Ok(Self(uri.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for PortableRelativeUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for PortableRelativeUri {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

fn path_error(label: &str, uri: &str, code: &'static str, detail: &str) -> ContentError {
    ContentError::PathPolicy {
        label: label.to_owned(),
        uri: uri.to_owned(),
        code,
        detail: detail.to_owned(),
    }
}

/// Check whether a JSON path is an approved source `bytes` binding
/// (`sources[<index>].bytes` at the top level, matching the Node policy).
pub(crate) fn is_source_bytes_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("sources[") else {
        return false;
    };
    let Some((index, tail)) = rest.split_once(']') else {
        return false;
    };
    tail == ".bytes" && !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
}

fn matches_optional_underscore_pair(key: &str, left: &str, right: &str) -> bool {
    key == format!("{left}{right}") || key == format!("{left}_{right}")
}

fn matches_optional_separator_pair(key: &str, left: &str, right: &str) -> bool {
    matches_optional_underscore_pair(key, left, right) || key == format!("{left}-{right}")
}

fn is_one_of_optional_underscore_pairs(key: &str, pairs: &[(&str, &str)]) -> bool {
    pairs
        .iter()
        .any(|(left, right)| matches_optional_underscore_pair(key, left, right))
}

fn is_one_of_optional_separator_pairs(key: &str, pairs: &[(&str, &str)]) -> bool {
    pairs
        .iter()
        .any(|(left, right)| matches_optional_separator_pair(key, left, right))
}

/// Case-insensitive substring match for `left[_-]?right` (at most one
/// optional separator, matching Node regexes such as `world[_-]?hash`).
fn contains_optional_separator_pair(key: &str, left: &str, right: &str) -> bool {
    let mut search_from = 0;
    while let Some(offset) = key[search_from..].find(left) {
        let after_left = search_from + offset + left.len();
        let tail = &key[after_left..];
        if tail.starts_with(right)
            || tail.starts_with(&format!("_{right}"))
            || tail.starts_with(&format!("-{right}"))
        {
            return true;
        }
        search_from = after_left;
    }
    false
}

const FORBIDDEN_EXACT_KEYS_GROUP1: &[&str] = &["base64", "b64", "blob", "binary"];
const FORBIDDEN_SEPARATOR_KEYS_GROUP1: &[(&str, &str)] = &[
    ("data", "url"),
    ("raw", "bytes"),
    ("raw", "data"),
    ("asset", "bytes"),
    ("media", "bytes"),
    ("file", "bytes"),
];
const FORBIDDEN_EXACT_KEYS_GROUP2: &[&str] = &[
    "media", "sprite", "sprites", "texture", "textures", "image", "images", "audio", "sound",
    "sounds", "music", "video", "videos", "movie", "movies", "shader", "shaders", "font", "fonts",
];
const FORBIDDEN_SEPARATOR_KEYS_PATH_LOCATION: &[(&str, &str)] = &[
    ("local", "path"),
    ("source", "path"),
    ("file", "path"),
    ("machine", "path"),
    ("absolute", "path"),
    ("abs", "path"),
    ("real", "path"),
    ("disk", "path"),
    ("host", "path"),
];
const FORBIDDEN_SEPARATOR_KEYS_PATH_MEDIA: &[(&str, &str)] = &[
    ("media", "path"),
    ("asset", "path"),
    ("image", "path"),
    ("audio", "path"),
    ("sprite", "path"),
    ("texture", "path"),
];

/// Exact case-insensitive key policy matching the Node `isForbiddenKey`
/// regex allow-list: optional single `_`/`-` separator where declared, no
/// other normalization (e.g. `data__url` or `wo_rld_hash` are not matched).
fn is_forbidden_key(key: &str) -> Option<&'static str> {
    let lower = key.to_ascii_lowercase();
    if FORBIDDEN_EXACT_KEYS_GROUP1.contains(&lower.as_str())
        || is_one_of_optional_underscore_pairs(&lower, FORBIDDEN_SEPARATOR_KEYS_GROUP1)
        || FORBIDDEN_EXACT_KEYS_GROUP2.contains(&lower.as_str())
        || matches_optional_underscore_pair(&lower, "asset", "metadata")
        || is_one_of_optional_separator_pairs(&lower, FORBIDDEN_SEPARATOR_KEYS_PATH_LOCATION)
        || is_one_of_optional_separator_pairs(&lower, FORBIDDEN_SEPARATOR_KEYS_PATH_MEDIA)
    {
        return Some("MEDIA_METADATA_REJECTED");
    }
    if contains_optional_separator_pair(&lower, "world", "hash")
        || contains_optional_separator_pair(&lower, "js", "world")
    {
        return Some("LEGACY_WORLD_HASH_FORBIDDEN");
    }
    for suffix in ["replay", "verdict", "world", "hash"] {
        if contains_optional_separator_pair(&lower, "legacy", suffix) {
            return Some("LEGACY_REPLAY_FIELD_FORBIDDEN");
        }
    }
    None
}

/// JavaScript `\s` whitespace set (ECMAScript WhiteSpace + LineTerminator).
pub(crate) fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn has_media_extension(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    for extension in FORBIDDEN_MEDIA_EXTENSIONS {
        let mut search_from = 0;
        while let Some(offset) = lower[search_from..].find(extension) {
            let end = search_from + offset + extension.len();
            let next = lower[end..].chars().next();
            let boundary = match next {
                None => true,
                Some(ch) => {
                    is_js_whitespace(ch) || matches!(ch, '?' | '#' | ')' | '"' | '\'' | '`')
                }
            };
            if boundary {
                return Some(extension);
            }
            search_from = search_from + offset + 1;
        }
    }
    None
}

/// Node machine-path boundary set: `^` or one of `\s " ' ` (`.
fn at_machine_boundary(text: &str, byte_index: usize) -> bool {
    match text[..byte_index].chars().next_back() {
        None => true,
        Some(ch) => is_js_whitespace(ch) || matches!(ch, '"' | '\'' | '`' | '('),
    }
}

/// Node data-URI boundary set: `^` or one of `\s " ' ` ( =`.
fn at_data_boundary(text: &str, byte_index: usize) -> bool {
    match text[..byte_index].chars().next_back() {
        None => true,
        Some(ch) => is_js_whitespace(ch) || matches!(ch, '"' | '\'' | '`' | '(' | '='),
    }
}

/// Exact Node `MACHINE_PATH_PATTERN` semantics, case-insensitive:
/// `(?:^|[\s"'`(])(?:\/(?:Users|home|Volumes|private|var|tmp|opt|mnt|media|root)\/|[A-Za-z]:\\|file:\/\/)|Library\/Application Support`
///
/// - all occurrences are scanned (not only the first `file://`);
/// - `Library/Application Support` matches anywhere, case-insensitively;
/// - other alternatives require the exact boundary character set.
fn has_machine_path(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("library/application support") {
        return true;
    }
    const MACHINE_ROOT_PREFIXES: &[&str] = &[
        "/users/",
        "/home/",
        "/volumes/",
        "/private/",
        "/var/",
        "/tmp/",
        "/opt/",
        "/mnt/",
        "/media/",
        "/root/",
    ];
    let bytes = lower.as_bytes();
    for (index, _) in lower.char_indices() {
        if !at_machine_boundary(text, index) {
            continue;
        }
        let rest = &bytes[index..];
        if MACHINE_ROOT_PREFIXES
            .iter()
            .any(|prefix| rest.starts_with(prefix.as_bytes()))
        {
            return true;
        }
        if rest.len() >= 3 && rest[0].is_ascii_alphabetic() && rest[1] == b':' && rest[2] == b'\\' {
            return true;
        }
        if rest.starts_with(b"file://") {
            return true;
        }
    }
    false
}

/// Node long base64-like rejection:
/// `node.length >= 256 && /^[A-Za-z0-9+/]+={0,2}$/.test(node)`, where
/// `length` is the UTF-16 code-unit length (equivalent here since only ASCII
/// characters can match the pattern).
fn is_long_base64_like(text: &str) -> bool {
    if text.encode_utf16().count() < 256 {
        return false;
    }
    let bytes = text.as_bytes();
    let mut body = bytes;
    let mut padding = 0usize;
    while let Some((&last, rest)) = body.split_last() {
        if last == b'=' && padding < 3 {
            padding += 1;
            body = rest;
        } else {
            break;
        }
    }
    if padding > 2 || body.is_empty() {
        return false;
    }
    body.iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
}

/// Node data-URI rejection:
/// `/(?:^|[\s"'`(=])data:[^\s"']*;base64,/i` (case-insensitive, any
/// matching occurrence).
fn has_data_base64_uri(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(offset) = lower[search_from..].find("data:") {
        let index = search_from + offset;
        if at_data_boundary(text, index) {
            let rest = &lower[index..];
            let end = rest
                .find(|ch: char| is_js_whitespace(ch) || matches!(ch, '"' | '\''))
                .unwrap_or(rest.len());
            if rest[..end].contains(";base64,") {
                return true;
            }
        }
        search_from = index + 1;
    }
    false
}

fn has_forbidden_binary_signature(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(16)];
    if head.len() >= 4 && head[0] == 0x89 && &head[1..4] == b"PNG" {
        return true;
    }
    if head.len() >= 2 && head[0] == 0xff && head[1] == 0xd8 {
        return true;
    }
    let starts_with = |prefix: &[u8]| head.starts_with(prefix);
    if starts_with(b"GIF8")
        || starts_with(b"RIFF")
        || starts_with(b"OggS")
        || starts_with(b"ID3")
        || starts_with(b"glTF")
        || starts_with(b"MPQ")
        || starts_with(b"%PDF-")
        || starts_with(b"SQLite format 3")
    {
        return true;
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return true;
    }
    head.len() >= 4 && head[0] == 0x50 && head[1] == 0x4b && head[2] == 0x03 && head[3] == 0x04
}

/// Decode raw source bytes as strict UTF-8 text with the Node
/// `decodeTextSource` policy: at most [`MAX_SOURCE_BYTES`], no NUL bytes, no
/// forbidden binary/media signature and valid UTF-8 only.
///
/// This is the byte-level entry point used by the evidence importer and native
/// readers. A leading UTF-8 BOM is stripped to match `TextDecoder`'s default
/// BOM handling in the Node tools.
pub fn decode_text_source(bytes: &[u8], label: &str) -> Result<String, ContentError> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(ContentError::Unsupported {
            code: "SOURCE_TOO_LARGE",
            detail: format!(
                "{label}: {} bytes exceeds the {MAX_SOURCE_BYTES}-byte permitted-source limit",
                bytes.len()
            ),
        });
    }
    if bytes.contains(&0) {
        return Err(ContentError::Unsupported {
            code: "BINARY_SOURCE_REJECTED",
            detail: format!("{label} contains NUL bytes; media/binary sources are not permitted"),
        });
    }
    if has_forbidden_binary_signature(bytes) {
        return Err(ContentError::Unsupported {
            code: "BINARY_SOURCE_REJECTED",
            detail: format!("{label} starts with a forbidden binary/media signature"),
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ContentError::Unsupported {
        code: "NON_TEXT_SOURCE_REJECTED",
        detail: format!("{label} is not valid UTF-8 text"),
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Ok(text.to_owned())
}

/// Validate an in-memory text document with the Node `decodeTextSource`
/// limits: at most [`MAX_SOURCE_BYTES`] UTF-8 bytes, no NUL bytes and no
/// forbidden binary/media signatures. Rust `&str` input is already UTF-8;
/// non-UTF-8 byte rejection belongs to a file-reading byte importer (not
/// implemented here).
pub(crate) fn validate_text_document(text: &str, label: &str) -> Result<(), ContentError> {
    if text.len() > MAX_SOURCE_BYTES {
        return Err(ContentError::Unsupported {
            code: "SOURCE_TOO_LARGE",
            detail: format!(
                "{label} is {} bytes, above the {MAX_SOURCE_BYTES}-byte permitted-source limit",
                text.len()
            ),
        });
    }
    let bytes = text.as_bytes();
    if bytes.contains(&0) || has_forbidden_binary_signature(bytes) {
        return Err(ContentError::Unsupported {
            code: "BINARY_SOURCE_REJECTED",
            detail: format!(
                "{label} contains NUL bytes or starts with a forbidden binary/media signature"
            ),
        });
    }
    Ok(())
}

fn scan_string(text: &str, path: &str, label: &str) -> Result<(), ContentError> {
    if has_data_base64_uri(text) {
        return Err(ContentError::ForbiddenContent {
            path: path.to_owned(),
            code: "EMBEDDED_MEDIA_REJECTED",
            detail: format!("{label} contains a data: base64 URI"),
        });
    }
    if is_long_base64_like(text) {
        return Err(ContentError::ForbiddenContent {
            path: path.to_owned(),
            code: "EMBEDDED_BINARY_REJECTED",
            detail: format!("{label} contains a long base64-like string"),
        });
    }
    if has_machine_path(text) {
        return Err(ContentError::ForbiddenContent {
            path: path.to_owned(),
            code: "MACHINE_SPECIFIC_PATH",
            detail: format!("{label} contains a machine-specific/absolute path"),
        });
    }
    if let Some(extension) = has_media_extension(text) {
        return Err(ContentError::ForbiddenContent {
            path: path.to_owned(),
            code: "MEDIA_METADATA_REJECTED",
            detail: format!("{label} references forbidden media extension {extension}"),
        });
    }
    Ok(())
}

/// Recursively reject unapproved media metadata, embedded bytes, legacy
/// world-hash fields, machine paths and base64/data URIs.
pub(crate) fn scan_forbidden_json(
    value: &Value,
    label: &str,
    allow_bytes: impl Fn(&str) -> bool,
) -> Result<(), ContentError> {
    fn walk(
        node: &Value,
        label: &str,
        path: &str,
        allow_bytes: &dyn Fn(&str) -> bool,
    ) -> Result<(), ContentError> {
        match node {
            Value::String(text) => scan_string(text, path, label),
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    let child = format!("{path}[{index}]");
                    walk(item, label, &child, allow_bytes)?;
                }
                Ok(())
            }
            Value::Object(object) => {
                for (key, child) in object {
                    let child_path = if path == "$" {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    if key == "bytes" {
                        if !allow_bytes(&child_path) {
                            return Err(ContentError::ForbiddenContent {
                                path: child_path,
                                code: "EMBEDDED_BYTES_REJECTED",
                                detail: format!("{label} contains an unapproved \"bytes\" field"),
                            });
                        }
                        crate::types::parse_safe_uint(child, &child_path)?;
                        continue;
                    }
                    if let Some(code) = is_forbidden_key(key) {
                        return Err(ContentError::ForbiddenContent {
                            path: child_path,
                            code,
                            detail: format!("{label} contains unapproved field {key:?}"),
                        });
                    }
                    walk(child, label, &child_path, allow_bytes)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    walk(value, label, "$", &allow_bytes)
}
