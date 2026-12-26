//! Restricted identifiers, safe-integer helpers and SHA-256 hex values.

use std::fmt;
use std::str::FromStr;

use crate::error::ContentError;

/// JavaScript/ECMAScript exact safe-integer bound (`2^53 - 1`).
///
/// Identity/counter/byte fields and Gate 0 statistics are restricted to exact
/// safe non-negative integers so JSON round-trips never alias unequal values.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn is_lower_alnum(c: u8, allow_dash: bool) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || (allow_dash && c == b'-')
}

/// `^[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)+$`
///
/// Matches the current Node content tools' `SOURCE_ID_PATTERN` exactly: only
/// the first character of the whole id must be a lowercase letter; later
/// characters and later dotted segments may start with digits, `_` or `-`
/// (e.g. `wiki.1source`, `wiki._source`, `wiki.source.2`).
pub fn is_valid_source_id(value: &str) -> bool {
    let mut segments = value.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    let mut first_bytes = first.bytes();
    let Some(head) = first_bytes.next() else {
        return false;
    };
    if !head.is_ascii_lowercase() {
        return false;
    }
    let is_source_tail = |byte: u8| is_lower_alnum(byte, true) || byte == b'_';
    if !first_bytes.all(is_source_tail) {
        return false;
    }
    let mut dot_segments = 0usize;
    for segment in segments {
        dot_segments += 1;
        if segment.is_empty() || !segment.bytes().all(is_source_tail) {
            return false;
        }
    }
    dot_segments >= 1
}

/// `^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$`
///
/// Matches the current Node content tools' `RECORD_ID_PATTERN` exactly: only
/// the first character of the whole id must be a lowercase letter; later
/// characters and later dotted segments may start with digits or `_`
/// (e.g. `barbarian.1record`, `run._record`, `run.first_hand`). Hyphens are
/// not permitted in record ids.
pub fn is_valid_record_id(value: &str) -> bool {
    let mut segments = value.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    let mut first_bytes = first.bytes();
    let Some(head) = first_bytes.next() else {
        return false;
    };
    if !head.is_ascii_lowercase() {
        return false;
    }
    let is_record_tail = |byte: u8| is_lower_alnum(byte, false) || byte == b'_';
    if !first_bytes.all(is_record_tail) {
        return false;
    }
    let mut dot_segments = 0usize;
    for segment in segments {
        dot_segments += 1;
        if segment.is_empty() || !segment.bytes().all(is_record_tail) {
            return false;
        }
    }
    dot_segments >= 1
}

/// `^[a-z][a-z0-9-]*$`
pub fn is_valid_class_id(value: &str) -> bool {
    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    bytes.all(|byte| is_lower_alnum(byte, true))
}

/// Stable source identifier, e.g. `wiki.attributes`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(String);

impl SourceId {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        if !is_valid_source_id(value) {
            return Err(ContentError::InvalidId {
                kind: "source id",
                value: value.to_owned(),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for SourceId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for SourceId {
    type Err = ContentError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Stable typed record identifier, e.g. `barbarian.base_attributes`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordId(String);

impl RecordId {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        if !is_valid_record_id(value) {
            return Err(ContentError::InvalidId {
                kind: "record id",
                value: value.to_owned(),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for RecordId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for RecordId {
    type Err = ContentError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Lowercase class identifier used as validated class context.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassId(String);

impl ClassId {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        if !is_valid_class_id(value) {
            return Err(ContentError::InvalidId {
                kind: "class id",
                value: value.to_owned(),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClassId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ClassId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for ClassId {
    type Err = ContentError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Strict lowercase 64-character SHA-256 hex digest.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256Hex(String);

impl Sha256Hex {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(ContentError::FieldInvalid {
                path: "sha256".to_owned(),
                detail: format!("{value:?} must be 64 lowercase hex characters"),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn parse_at(value: &str, path: &str) -> Result<Self, ContentError> {
        Self::parse(value).map_err(|error| match error {
            ContentError::FieldInvalid { detail, .. } => ContentError::FieldInvalid {
                path: path.to_owned(),
                detail,
            },
            other => other,
        })
    }

    pub(crate) fn from_computed_hex(value: String) -> Self {
        debug_assert!(value.len() == 64);
        Self(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha256Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Sha256Hex {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Parse a JSON value as an exact non-negative safe integer.
///
/// Mirrors the Node tools' `Number.isSafeInteger(value) && value >= 0` check,
/// including integral floats such as `3.0` and exponent forms, without using
/// lossy `f64` reconstruction for integers outside the exact safe range.
pub(crate) fn parse_safe_uint(value: &serde_json::Value, path: &str) -> Result<u64, ContentError> {
    if let Some(number) = value.as_u64() {
        if number > MAX_SAFE_INTEGER {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!(
                    "value {number} exceeds the exact safe-integer range (<= {MAX_SAFE_INTEGER})"
                ),
            });
        }
        return Ok(number);
    }
    if let Some(number) = value.as_i64() {
        if number < 0 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "must be a non-negative integer".to_owned(),
            });
        }
        let number = number as u64;
        if number > MAX_SAFE_INTEGER {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!(
                    "value {number} exceeds the exact safe-integer range (<= {MAX_SAFE_INTEGER})"
                ),
            });
        }
        return Ok(number);
    }
    if let Some(number) = value.as_f64() {
        if !number.is_finite() || number.fract() != 0.0 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "must be an integer".to_owned(),
            });
        }
        if number < 0.0 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "must be a non-negative integer".to_owned(),
            });
        }
        if number > MAX_SAFE_INTEGER as f64 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!(
                    "value {number} exceeds the exact safe-integer range (<= {MAX_SAFE_INTEGER})"
                ),
            });
        }
        return Ok(number as u64);
    }
    Err(ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an exact non-negative integer".to_owned(),
    })
}

pub(crate) fn expect_string<'a>(
    value: &'a serde_json::Value,
    path: &str,
) -> Result<&'a str, ContentError> {
    value.as_str().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be a string".to_owned(),
    })
}

pub(crate) fn expect_bool(value: &serde_json::Value, path: &str) -> Result<bool, ContentError> {
    value.as_bool().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be a boolean".to_owned(),
    })
}

pub(crate) fn expect_object<'a>(
    value: &'a serde_json::Value,
    path: &str,
) -> Result<&'a serde_json::Map<String, serde_json::Value>, ContentError> {
    value.as_object().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an object".to_owned(),
    })
}

pub(crate) fn expect_array<'a>(
    value: &'a serde_json::Value,
    path: &str,
) -> Result<&'a Vec<serde_json::Value>, ContentError> {
    value.as_array().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an array".to_owned(),
    })
}
