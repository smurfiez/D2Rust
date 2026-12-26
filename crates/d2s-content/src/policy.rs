//! Permitted-content policy: portable relative paths, media/path rejection
//! and forbidden metadata/legacy-field scanning.

use serde_json::Value;

use crate::error::ContentError;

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
        if uri.is_empty() || uri.len() > 512 {
            return Err(path_error(
                label,
                uri,
                "PATH_INVALID",
                "must be a non-empty relative URI string of at most 512 bytes",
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

fn normalize_key(key: &str) -> String {
    key.chars()
        .filter(|ch| *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_forbidden_key(key: &str) -> Option<&'static str> {
    let normalized = normalize_key(key);
    if matches!(
        normalized.as_str(),
        "base64"
            | "b64"
            | "dataurl"
            | "blob"
            | "rawbytes"
            | "rawdata"
            | "binary"
            | "assetbytes"
            | "mediabytes"
            | "filebytes"
            | "media"
            | "assetmetadata"
            | "sprite"
            | "sprites"
            | "texture"
            | "textures"
            | "image"
            | "images"
            | "audio"
            | "sound"
            | "sounds"
            | "music"
            | "video"
            | "videos"
            | "movie"
            | "movies"
            | "shader"
            | "shaders"
            | "font"
            | "fonts"
            | "localpath"
            | "sourcepath"
            | "filepath"
            | "machinepath"
            | "absolutepath"
            | "abspath"
            | "realpath"
            | "diskpath"
            | "hostpath"
            | "mediapath"
            | "assetpath"
            | "imagepath"
            | "audiopath"
            | "spritepath"
            | "texturepath"
    ) {
        return Some("MEDIA_METADATA_REJECTED");
    }
    if normalized.contains("jsworld") || normalized.contains("worldhash") {
        return Some("LEGACY_WORLD_HASH_FORBIDDEN");
    }
    if normalized.contains("legacyreplay")
        || normalized.contains("legacyverdict")
        || normalized.contains("legacyworld")
        || normalized.contains("legacyhash")
    {
        return Some("LEGACY_REPLAY_FIELD_FORBIDDEN");
    }
    None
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
                Some(ch) => ch.is_whitespace() || matches!(ch, '?' | '#' | ')' | '"' | '\'' | '`'),
            };
            if boundary {
                return Some(extension);
            }
            search_from = search_from + offset + 1;
        }
    }
    None
}

fn preceded_by_boundary(text: &str, index: usize) -> bool {
    match text[..index].chars().next_back() {
        None => true,
        Some(ch) => {
            ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | '(' | '=' | '[' | '{' | ':' | ',')
        }
    }
}

fn has_machine_path(text: &str) -> bool {
    if text.contains("Library/Application Support") {
        return true;
    }
    if text.contains("file://") && preceded_by_boundary(text, text.find("file://").unwrap_or(0)) {
        return true;
    }
    let bytes = text.as_bytes();
    for index in 0..bytes.len().saturating_sub(2) {
        if bytes[index].is_ascii_alphabetic()
            && bytes[index + 1] == b':'
            && bytes[index + 2] == b'\\'
            && preceded_by_boundary(text, index)
        {
            return true;
        }
    }
    for prefix in [
        "/Users/",
        "/home/",
        "/Volumes/",
        "/private/",
        "/var/",
        "/tmp/",
        "/opt/",
        "/mnt/",
        "/media/",
        "/root/",
    ] {
        let mut search_from = 0;
        while let Some(offset) = text[search_from..].find(prefix) {
            let index = search_from + offset;
            if preceded_by_boundary(text, index) {
                return true;
            }
            search_from = index + 1;
        }
    }
    false
}

fn is_long_base64_like(text: &str) -> bool {
    text.len() >= 256
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
        && !text.ends_with("===")
}

fn has_data_base64_uri(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(offset) = lower[search_from..].find("data:") {
        let index = search_from + offset;
        if preceded_by_boundary(text, index) {
            let rest = &lower[index..];
            let end = rest
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\''))
                .unwrap_or(rest.len());
            if rest[..end].contains(";base64,") {
                return true;
            }
        }
        search_from = index + 1;
    }
    false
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
