//! Portable, relative asset URIs.
//!
//! Classic manifests store media paths as relative URIs with `/` separators
//! (for example `sprites/monsters/fallen1-NU.png`). `AssetRelPath` is the typed
//! boundary for those strings:
//!
//! * Paths are always stored with `/`; backslashes are rejected rather than
//!   silently normalized on one platform.
//! * Absolute paths, drive letters, URI schemes, NUL, control characters,
//!   `.`, `..`, empty segments, Windows-reserved device names and
//!   Windows-invalid characters are rejected.
//! * `%` and `#` are rejected. Manifest strings are raw relative path text,
//!   never URL-encoded input: accepting `%2e%2e` or `%2f` would let a later
//!   URL consumer decode traversal segments, and `#` would become a fragment
//!   when concatenated into a URL. This crate never percent-decodes manifest
//!   strings.
//! * Nesting is component concatenation through [`AssetRelPath::join`]. A
//!   nested relative URI can never escape its parent because neither side may
//!   contain `..` or an absolute component.
//! * Native resolution under a host-selected root goes through
//!   [`AssetRelPath::to_path_under`], which pushes one validated normal
//!   component at a time and never interprets `/` as an OS separator alias.
//!   That function is lexical only: it does not resolve symlinks and must not
//!   be used as a security boundary on its own. Pack reads use
//!   `LocalClassicPack`, which canonicalizes the selected root at open, rejects
//!   symlink components, checks regular-file types and requires
//!   canonicalized containment under that root before returning bytes.
//! * Web resolution treats `as_str()` as a same-origin relative URL path under
//!   an explicitly mounted prefix. Because `%`, `#`, `?`, backslash and
//!   absolute forms are rejected, concatenating the prefix with the manifest
//!   path cannot introduce a fragment, scheme, drive or decoded traversal. A
//!   host that needs to encode characters such as spaces for URL syntax does
//!   so at its own URL-serialization boundary; it must not percent-decode
//!   manifest strings. No unrestricted static filesystem route is implied.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Maximum portable relative URI length in bytes.
pub const MAX_ASSET_REL_PATH_LEN: usize = 1024;

/// Rejection reasons for portable asset relative URIs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetPathError {
    Empty,
    TooLong { max: usize },
    Absolute,
    TrailingSlash,
    EmptySegment,
    Backslash,
    Nul,
    ControlCharacter { ch: char },
    DriveOrScheme,
    InvalidCharacter { ch: char },
    PercentEncoding,
    Fragment,
    DotSegment,
    ParentSegment,
    WindowsReservedName { name: String },
    TrailingDotOrSpace,
}

impl fmt::Display for AssetPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "asset path is empty"),
            Self::TooLong { max } => write!(f, "asset path exceeds {max} bytes"),
            Self::Absolute => write!(f, "asset path must be relative, not absolute"),
            Self::TrailingSlash => write!(f, "asset path must not end with '/'"),
            Self::EmptySegment => write!(f, "asset path contains an empty segment"),
            Self::Backslash => write!(f, "asset path must use '/' separators, not backslash"),
            Self::Nul => write!(f, "asset path contains NUL"),
            Self::ControlCharacter { ch } => {
                write!(
                    f,
                    "asset path contains control character U+{:04X}",
                    *ch as u32
                )
            }
            Self::DriveOrScheme => {
                write!(f, "asset path contains a drive letter or URI scheme colon")
            }
            Self::InvalidCharacter { ch } => {
                write!(f, "asset path contains non-portable character {ch:?}")
            }
            Self::PercentEncoding => {
                write!(f, "asset path must be raw path text, not percent-encoded")
            }
            Self::Fragment => {
                write!(f, "asset path must not contain URL fragment character '#'")
            }
            Self::DotSegment => write!(f, "asset path contains a '.' segment"),
            Self::ParentSegment => write!(f, "asset path contains a '..' segment"),
            Self::WindowsReservedName { name } => {
                write!(f, "asset path contains Windows-reserved name {name:?}")
            }
            Self::TrailingDotOrSpace => {
                write!(f, "asset path segment ends with a dot or space")
            }
        }
    }
}

impl std::error::Error for AssetPathError {}

/// Validated portable relative asset URI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetRelPath(String);

impl AssetRelPath {
    /// Validate a portable relative URI using `/` separators.
    pub fn parse(raw: &str) -> Result<Self, AssetPathError> {
        if raw.is_empty() {
            return Err(AssetPathError::Empty);
        }
        if raw.len() > MAX_ASSET_REL_PATH_LEN {
            return Err(AssetPathError::TooLong {
                max: MAX_ASSET_REL_PATH_LEN,
            });
        }
        if raw.contains('\0') {
            return Err(AssetPathError::Nul);
        }
        if raw.contains('\\') {
            return Err(AssetPathError::Backslash);
        }
        if raw.contains('%') {
            return Err(AssetPathError::PercentEncoding);
        }
        if raw.contains('#') {
            return Err(AssetPathError::Fragment);
        }
        if raw.starts_with('/') {
            return Err(AssetPathError::Absolute);
        }
        if raw.ends_with('/') {
            return Err(AssetPathError::TrailingSlash);
        }

        for segment in raw.split('/') {
            if segment.is_empty() {
                return Err(AssetPathError::EmptySegment);
            }
            if segment == "." {
                return Err(AssetPathError::DotSegment);
            }
            if segment == ".." {
                return Err(AssetPathError::ParentSegment);
            }
            if segment.ends_with('.') || segment.ends_with(' ') {
                return Err(AssetPathError::TrailingDotOrSpace);
            }
            for ch in segment.chars() {
                if ch == ':' {
                    return Err(AssetPathError::DriveOrScheme);
                }
                if ch.is_control() || ch == '\u{7f}' {
                    return Err(AssetPathError::ControlCharacter { ch });
                }
                if matches!(ch, '<' | '>' | '"' | '|' | '?' | '*') {
                    return Err(AssetPathError::InvalidCharacter { ch });
                }
            }
            if is_windows_reserved(segment) {
                return Err(AssetPathError::WindowsReservedName {
                    name: segment.to_string(),
                });
            }
        }

        Ok(Self(raw.to_string()))
    }

    /// Borrow the canonical portable URI text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Iterate validated path segments in order.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    /// Last segment (the file name).
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// Parent path, or `None` for a single-segment path.
    pub fn parent(&self) -> Option<AssetRelPath> {
        let (parent, _) = self.0.rsplit_once('/')?;
        // The parent is a strict prefix of an already validated path, so it
        // cannot contain a rejected segment or character.
        Some(AssetRelPath(parent.to_string()))
    }

    /// Nest `child` under this relative path by component concatenation.
    ///
    /// Returns an error if the combined length exceeds the portable limit.
    pub fn join(&self, child: &AssetRelPath) -> Result<AssetRelPath, AssetPathError> {
        let joined = format!("{}/{}", self.0, child.0);
        AssetRelPath::parse(&joined)
    }

    /// Whether this path is `prefix` or nested under it, component-wise.
    pub fn starts_with(&self, prefix: &AssetRelPath) -> bool {
        let mut mine = self.components();
        let mut theirs = prefix.components();
        loop {
            match theirs.next() {
                Some(seg) => match mine.next() {
                    Some(other) if other == seg => continue,
                    _ => return false,
                },
                None => return true,
            }
        }
    }

    /// Lexically resolve under a host-selected root directory.
    ///
    /// Each validated component is pushed individually; this never interprets
    /// `/` as an OS separator alias and never normalizes `..`. It is lexical
    /// only and does not inspect or resolve symlinks: an existing symlink
    /// below `root` can still redirect the returned path. Filesystem reads
    /// must go through `LocalClassicPack` (which canonicalizes the root and
    /// rejects symlink components) or an equivalent containment-checked
    /// boundary.
    pub fn to_path_under(&self, root: &Path) -> PathBuf {
        let mut out = root.to_path_buf();
        for component in self.components() {
            out.push(component);
        }
        out
    }
}

impl fmt::Display for AssetRelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for AssetRelPath {
    type Err = AssetPathError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for AssetRelPath {
    type Error = AssetPathError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    // Only ASCII names can be Windows device names; check bytes so a 4-byte
    // UTF-8 name such as "a€" or a 4-byte musical symbol never slices inside
    // a multibyte scalar value.
    let bytes = stem.as_bytes();
    if bytes.len() == 4 {
        let is_com_or_lpt =
            bytes[..3].eq_ignore_ascii_case(b"COM") || bytes[..3].eq_ignore_ascii_case(b"LPT");
        if is_com_or_lpt && bytes[3].is_ascii_digit() && bytes[3] != b'0' {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_portable_nested_paths() {
        let p = AssetRelPath::parse("sprites/monsters/fallen1-NU.png").unwrap();
        assert_eq!(p.as_str(), "sprites/monsters/fallen1-NU.png");
        assert_eq!(p.file_name(), "fallen1-NU.png");
        assert_eq!(p.parent().unwrap().as_str(), "sprites/monsters");
        assert_eq!(
            p.components().collect::<Vec<_>>(),
            vec!["sprites", "monsters", "fallen1-NU.png"]
        );
        assert!(p.starts_with(&AssetRelPath::parse("sprites").unwrap()));
        assert!(p.starts_with(&AssetRelPath::parse("sprites/monsters").unwrap()));
        assert!(!p.starts_with(&AssetRelPath::parse("sprites/unit").unwrap()));
    }

    #[test]
    fn rejects_non_portable_path_forms() {
        type PathCase = (&'static str, fn(&AssetPathError) -> bool);
        let cases: &[PathCase] = &[
            ("", |e| matches!(e, AssetPathError::Empty)),
            ("/etc/passwd", |e| matches!(e, AssetPathError::Absolute)),
            ("/", |e| matches!(e, AssetPathError::Absolute)),
            ("C:/Windows/system32", |e| {
                matches!(e, AssetPathError::DriveOrScheme)
            }),
            ("c:foo", |e| matches!(e, AssetPathError::DriveOrScheme)),
            ("file:///tmp/x", |e| {
                matches!(e, AssetPathError::DriveOrScheme)
            }),
            ("http://example.com/x", |e| {
                matches!(e, AssetPathError::DriveOrScheme)
            }),
            ("sprites\\monsters\\fallen1.png", |e| {
                matches!(e, AssetPathError::Backslash)
            }),
            ("sprites/fallen1\0.png", |e| {
                matches!(e, AssetPathError::Nul)
            }),
            ("sprites/../secret", |e| {
                matches!(e, AssetPathError::ParentSegment)
            }),
            ("sprites/./fallen1.png", |e| {
                matches!(e, AssetPathError::DotSegment)
            }),
            ("sprites//fallen1.png", |e| {
                matches!(e, AssetPathError::EmptySegment)
            }),
            ("sprites/monsters/", |e| {
                matches!(e, AssetPathError::TrailingSlash)
            }),
            ("sprites/fallen1\n.png", |e| {
                matches!(e, AssetPathError::ControlCharacter { .. })
            }),
            ("sprites/fallen1?.png", |e| {
                matches!(e, AssetPathError::InvalidCharacter { .. })
            }),
            ("sprites/CON.png", |e| {
                matches!(e, AssetPathError::WindowsReservedName { .. })
            }),
            ("sprites/LPT1", |e| {
                matches!(e, AssetPathError::WindowsReservedName { .. })
            }),
            ("sprites/name.", |e| {
                matches!(e, AssetPathError::TrailingDotOrSpace)
            }),
            ("sprites/name ", |e| {
                matches!(e, AssetPathError::TrailingDotOrSpace)
            }),
            ("sprites/%2e%2e/secret", |e| {
                matches!(e, AssetPathError::PercentEncoding)
            }),
            ("sprites/%2f..", |e| {
                matches!(e, AssetPathError::PercentEncoding)
            }),
            ("%2e%2e", |e| matches!(e, AssetPathError::PercentEncoding)),
            ("sprites/a.png#frag", |e| {
                matches!(e, AssetPathError::Fragment)
            }),
            ("#frag", |e| matches!(e, AssetPathError::Fragment)),
        ];
        for (raw, predicate) in cases {
            let err = AssetRelPath::parse(raw).expect_err(raw);
            assert!(predicate(&err), "unexpected error for {raw:?}: {err:?}");
        }
        let long = "a/".repeat(MAX_ASSET_REL_PATH_LEN) + "a";
        assert!(matches!(
            AssetRelPath::parse(&long),
            Err(AssetPathError::TooLong { .. })
        ));
    }

    #[test]
    fn multibyte_and_four_byte_names_do_not_panic() {
        for raw in [
            "a€",
            "€a",
            "𝄞",
            "sprites/a€.png",
            "sprites/𝄞-NU.png",
            "sprites/monsters/fallen1-NU.png",
        ] {
            let parsed = AssetRelPath::parse(raw).expect(raw);
            assert_eq!(parsed.as_str(), raw);
        }
        // Four-character ASCII device names remain rejected.
        assert!(matches!(
            AssetRelPath::parse("COM1"),
            Err(AssetPathError::WindowsReservedName { .. })
        ));
        assert!(matches!(
            AssetRelPath::parse("lpt9.png"),
            Err(AssetPathError::WindowsReservedName { .. })
        ));
        // And a 4-byte UTF-8 name is not mistaken for a device name.
        assert!(AssetRelPath::parse("a€").is_ok());
    }

    #[test]
    fn joins_relative_nesting_without_escape() {
        let base = AssetRelPath::parse("sprites").unwrap();
        let child = AssetRelPath::parse("monsters/fallen1-NU.png").unwrap();
        let joined = base.join(&child).unwrap();
        assert_eq!(joined.as_str(), "sprites/monsters/fallen1-NU.png");

        // Both operands are validated, so a child can never inject '..'.
        assert!(AssetRelPath::parse("../sprites").is_err());
    }

    #[test]
    fn resolves_under_explicit_root_component_wise() {
        let rel = AssetRelPath::parse("sprites/monsters/fallen1-NU.png").unwrap();
        let root = Path::new("/tmp/example-root");
        let resolved = rel.to_path_under(root);
        assert_eq!(
            resolved,
            PathBuf::from("/tmp/example-root/sprites/monsters/fallen1-NU.png")
        );
        assert!(resolved.starts_with(root));
    }
}
