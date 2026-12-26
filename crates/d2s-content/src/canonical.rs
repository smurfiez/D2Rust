//! Deterministic canonical JSON, strict JSON parsing and SHA-256 hashing.
//!
//! Canonical JSON sorts object keys by UTF-16 code units (matching the Node
//! contract's `Object.keys(value).sort()`), preserves array order, emits no
//! insignificant whitespace and uses strict JSON values. Numbers are written
//! as JSON numbers; negative zero normalises to `0` (matching `JSON.stringify`
//! handling in the Node canonicalizer).

use std::cmp::Ordering;
use std::fmt::Write as _;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

use crate::error::ContentError;

/// Compare two strings by UTF-16 code units, matching JS default string sort.
pub fn compare_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Lowercase SHA-256 hex digest of raw bytes using the workspace `sha2`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        write!(&mut out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

/// Hash canonical JSON text.
pub fn hash_canonical(value: &Value) -> Result<String, ContentError> {
    let canonical = canonical_json(value)?;
    Ok(sha256_hex(canonical.as_bytes()))
}

/// Portable canonical JSON: sorted object keys (UTF-16 code-unit order),
/// original array order, strict values and no insignificant whitespace.
pub fn canonical_json(value: &Value) -> Result<String, ContentError> {
    let mut out = String::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

fn write_canonical(value: &Value, out: &mut String) -> Result<(), ContentError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => write_number(number, out)?,
        Value::String(string) => {
            let encoded =
                serde_json::to_string(string).map_err(|error| ContentError::CanonicalJson {
                    detail: format!("string encoding failed: {error}"),
                })?;
            out.push_str(&encoded);
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out)?;
            }
            out.push(']');
        }
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort_by(|a, b| compare_utf16(a, b));
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let encoded_key =
                    serde_json::to_string(*key).map_err(|error| ContentError::CanonicalJson {
                        detail: format!("key encoding failed: {error}"),
                    })?;
                out.push_str(&encoded_key);
                out.push(':');
                let entry = object
                    .get(*key)
                    .ok_or_else(|| ContentError::CanonicalJson {
                        detail: format!("missing object key {key:?}"),
                    })?;
                write_canonical(entry, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// Format a finite `f64` as an ECMAScript `Number::toString` decimal (the
/// representation used by Node/`JSON.stringify`), matching the Node
/// canonical-JSON contract for valid JSON numbers.
///
/// Canonical policy:
/// - non-finite values (`NaN`, `Infinity`, `-Infinity`) are invalid and
///   return an explicit `CanonicalJson` error, never a guessed numeric text;
/// - both signed zeros normalize to `0` (the Node canonicalizer maps `-0` to
///   `0` before `JSON.stringify`);
/// - fixed notation is used for `1e-6 <= |value| < 1e21` and exponent notation
///   (`e+21`, `e-7`, no leading exponent zeros) outside that range;
/// - output is the shortest decimal that round-trips to the same `f64`.
///
/// Backed by the ECMAScript-compliant `ryu-js` formatter rather than a
/// hand-written multi-branch float algorithm.
pub fn format_finite_json_number(value: f64) -> Result<String, ContentError> {
    if !value.is_finite() {
        return Err(ContentError::CanonicalJson {
            detail: "non-finite numbers are not valid canonical JSON".to_owned(),
        });
    }
    if value == 0.0 {
        return Ok("0".to_owned());
    }
    let mut buffer = ryu_js::Buffer::new();
    Ok(buffer.format_finite(value).to_owned())
}

fn write_number(number: &Number, out: &mut String) -> Result<(), ContentError> {
    // Treat every JSON number as an IEEE-754 double, matching Node/JS number
    // semantics: a JSON integer literal is also a JS number, so large
    // integers must print with the same shortest-round-trip digits that
    // `JSON.stringify` produces (e.g. 12345678901234567890 ->
    // 12345678901234567000). Values within the exact safe-integer range are
    // unchanged, so existing manifest hashes and output stay identical.
    let Some(value) = number.as_f64() else {
        return Err(ContentError::CanonicalJson {
            detail: "unsupported JSON number representation".to_owned(),
        });
    };
    out.push_str(&format_finite_json_number(value)?);
    Ok(())
}

/// Parse strict JSON while rejecting duplicate object keys anywhere.
///
/// This text entry point is the only place duplicate-key provenance exists:
/// it rejects duplicate object fields at every nesting level while parsing.
/// Once a caller has a pre-built `serde_json::Value` (for example constructed
/// or deserialized elsewhere), duplicate keys have already been collapsed and
/// cannot be detected again by `from_json_value`-style validators; those
/// validators still enforce exact keys, types, policy and hashes.
pub fn parse_strict_json(text: &str) -> Result<Value, ContentError> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let strict = StrictValue::deserialize(&mut deserializer).map_err(map_json_error)?;
    deserializer.end().map_err(map_json_error)?;
    Ok(strict.0)
}

fn map_json_error(error: serde_json::Error) -> ContentError {
    let message = error.to_string();
    if let Some(rest) = message.split("duplicate object field ").nth(1) {
        let key = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches('\'')
            .trim_matches('"')
            .to_owned();
        return ContentError::Duplicate {
            kind: "json field",
            key,
        };
    }
    ContentError::Json { detail: message }
}

struct StrictValue(Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StrictVisitor;

        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = StrictValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("strict JSON value")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Bool(value)))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Number(Number::from(value))))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Number(Number::from(value))))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                let number = Number::from_f64(value)
                    .ok_or_else(|| E::custom("non-finite numbers are not valid JSON"))?;
                Ok(StrictValue(Value::Number(number)))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::String(value.to_owned())))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::String(value)))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Null))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Null))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<StrictValue>()? {
                    items.push(item.0);
                }
                Ok(StrictValue(Value::Array(items)))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut object = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if object.contains_key(&key) {
                        return Err(de::Error::custom(format!("duplicate object field '{key}'")));
                    }
                    let value = map.next_value::<StrictValue>()?;
                    object.insert(key, value.0);
                }
                Ok(StrictValue(Value::Object(object)))
            }
        }

        deserializer.deserialize_any(StrictVisitor)
    }
}

/// Check that an object contains only allowed keys and all required keys.
pub(crate) fn check_exact_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    required: &[&str],
    path: &str,
) -> Result<(), ContentError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ContentError::UnknownField {
                path: path.to_owned(),
                field: key.clone(),
            });
        }
    }
    for key in required {
        if !object.contains_key(*key) {
            return Err(ContentError::MissingContent {
                detail: format!("{path}.{key} is required"),
            });
        }
    }
    Ok(())
}

pub(crate) fn require_field<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value, ContentError> {
    object.get(key).ok_or_else(|| ContentError::MissingContent {
        detail: format!("{path}.{key} is required"),
    })
}
