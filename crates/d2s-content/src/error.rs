//! Explicit typed failures for content schema, provenance and policy checks.
//!
//! Content never falls back to guessed or fabricated values: an unverified,
//! missing or provenance-mismatched input fails with one of the specific
//! `ContentError` variants below.

use std::fmt;

/// Stable error codes used by error reports and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentError {
    /// Content or a source lacks a verified build/provenance binding.
    UnverifiedContent { detail: String },
    /// Required content, record, source or field is absent.
    MissingContent { detail: String },
    /// Reference pin, build namespace, source build, hash/byte binding or
    /// source authority does not match the pinned provenance.
    ProvenanceMismatch { detail: String },
    /// Input or manifest schema is not the supported version.
    SchemaUnsupported {
        expected: &'static str,
        found: String,
    },
    /// Input mode is missing or not one of the explicit supported modes.
    ModeInvalid { found: String },
    /// A field has the wrong JSON type or an invalid value.
    FieldInvalid { path: String, detail: String },
    /// An object contains a field outside its exact allow-list.
    UnknownField { path: String, field: String },
    /// Duplicate ids, fields, source references or JSON object keys.
    Duplicate { kind: &'static str, key: String },
    /// An identifier does not match its restricted stable pattern.
    InvalidId { kind: &'static str, value: String },
    /// An explicitly unsupported feature/policy case with a stable code.
    Unsupported { code: &'static str, detail: String },
    /// Record type is outside the exact four Gate 0 record types.
    RecordTypeUnsupported { record_type: String },
    /// Record type does not match the extractor or typed record data.
    RecordTypeMismatch {
        record_id: String,
        expected: &'static str,
        found: String,
    },
    /// Extractor is outside the approved Gate 0 extractor set.
    ExtractorUnsupported { extractor: String },
    /// Source kind is not supported in this context.
    SourceKindUnsupported { kind: String },
    /// A record references a source id absent from the manifest/input.
    RecordSourceMissing {
        record_id: String,
        source_id: String,
    },
    /// A record's source reference list is malformed (count, duplicate,
    /// ordering, empty or wrong kind).
    RecordSourcesInvalid { record_id: String, detail: String },
    /// A record tries to derive from a non-authoritative source kind.
    SourceNotAuthoritative {
        record_id: String,
        source_id: String,
        detail: String,
    },
    /// A class-scoped record's class context is missing, invalid or
    /// inconsistent with the validated input/extractor context.
    ClassContextInvalid { record_id: String, detail: String },
    /// A class-generic `run.*` record carries a forbidden `class_id` field
    /// or class-scoped args.
    ClassGenericFieldForbidden { record_id: String, field: String },
    /// Portable relative path policy failure (roots, media, traversal, ...).
    PathPolicy {
        label: String,
        uri: String,
        code: &'static str,
        detail: String,
    },
    /// Media/asset metadata, embedded bytes/base64, legacy world hashes or
    /// machine-specific paths are forbidden in semantic content.
    ForbiddenContent {
        path: String,
        code: &'static str,
        detail: String,
    },
    /// Stored per-record SHA-256 does not match the canonical record.
    RecordHashMismatch {
        record_id: String,
        expected: String,
        actual: String,
    },
    /// Stored portable content SHA-256 does not match the manifest.
    ContentHashMismatch { expected: String, actual: String },
    /// Exclusive creation of a temporary output file collided with an
    /// existing path (regular file, symlink, dangling symlink or directory).
    TemporaryFileExists { path: String, detail: String },
    /// Canonical JSON cannot be produced (non-finite numbers, bad data).
    CanonicalJson { detail: String },
    /// JSON text is malformed or contains duplicate object keys.
    Json { detail: String },
}

impl ContentError {
    /// Stable machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            ContentError::UnverifiedContent { .. } => "UNVERIFIED_CONTENT",
            ContentError::MissingContent { .. } => "MISSING_CONTENT",
            ContentError::ProvenanceMismatch { .. } => "PROVENANCE_MISMATCH",
            ContentError::SchemaUnsupported { .. } => "SCHEMA_UNSUPPORTED",
            ContentError::ModeInvalid { .. } => "MODE_INVALID",
            ContentError::FieldInvalid { .. } => "FIELD_INVALID",
            ContentError::UnknownField { .. } => "UNKNOWN_FIELD",
            ContentError::Duplicate { .. } => "DUPLICATE",
            ContentError::InvalidId { .. } => "INVALID_ID",
            // Preserve the specific Node-compatible code (e.g.
            // SOURCE_UNUSED / UNAPPROVED_STOCK_METADATA) rather than
            // flattening it to a generic outer label.
            ContentError::Unsupported { code, .. } => code,
            ContentError::RecordTypeUnsupported { .. } => "RECORD_TYPE_UNSUPPORTED",
            ContentError::RecordTypeMismatch { .. } => "RECORD_TYPE_MISMATCH",
            ContentError::ExtractorUnsupported { .. } => "EXTRACTOR_UNSUPPORTED",
            ContentError::SourceKindUnsupported { .. } => "SOURCE_KIND_UNSUPPORTED",
            ContentError::RecordSourceMissing { .. } => "RECORD_SOURCE_MISSING",
            ContentError::RecordSourcesInvalid { .. } => "RECORD_SOURCES_INVALID",
            ContentError::SourceNotAuthoritative { .. } => "SOURCE_NOT_AUTHORITATIVE",
            ContentError::ClassContextInvalid { .. } => "CLASS_CONTEXT_INVALID",
            ContentError::ClassGenericFieldForbidden { .. } => "CLASS_GENERIC_FIELD_FORBIDDEN",
            // Preserve the specific Node policy code (e.g.
            // MACHINE_SPECIFIC_PATH, MEDIA_METADATA_REJECTED,
            // PATH_EXTENSION_REJECTED, EMBEDDED_MEDIA_REJECTED) instead of
            // overriding callers with a generic outer label.
            ContentError::PathPolicy { code, .. } => code,
            ContentError::ForbiddenContent { code, .. } => code,
            ContentError::RecordHashMismatch { .. } => "RECORD_HASH_MISMATCH",
            ContentError::ContentHashMismatch { .. } => "CONTENT_HASH_MISMATCH",
            ContentError::TemporaryFileExists { .. } => "TEMPORARY_FILE_EXISTS",
            ContentError::CanonicalJson { .. } => "CANONICAL_JSON_INVALID",
            ContentError::Json { .. } => "JSON_INVALID",
        }
    }
}

impl fmt::Display for ContentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContentError::UnverifiedContent { detail } => {
                write!(f, "unverified content: {detail}")
            }
            ContentError::MissingContent { detail } => {
                write!(f, "missing content: {detail}")
            }
            ContentError::ProvenanceMismatch { detail } => {
                write!(f, "provenance mismatch: {detail}")
            }
            ContentError::SchemaUnsupported { expected, found } => write!(
                f,
                "unsupported schema: expected {expected:?}, got {found:?}"
            ),
            ContentError::ModeInvalid { found } => write!(
                f,
                "invalid content input mode {found:?}: expected \"normalize\" or \"source-report\""
            ),
            ContentError::FieldInvalid { path, detail } => {
                write!(f, "{path}: {detail}")
            }
            ContentError::UnknownField { path, field } => {
                write!(f, "{path}: unknown field {field:?}")
            }
            ContentError::Duplicate { kind, key } => {
                write!(f, "duplicate {kind} {key:?}")
            }
            ContentError::InvalidId { kind, value } => {
                write!(f, "invalid {kind} {value:?}")
            }
            ContentError::Unsupported { code, detail } => {
                write!(f, "{code}: {detail}")
            }
            ContentError::RecordTypeUnsupported { record_type } => write!(
                f,
                "unsupported record type {record_type:?}; supported types are class.base_attributes, class.starting_life, class.initial_mana, class.opening_skills, run.first_hand, run.initial_skills"
            ),
            ContentError::RecordTypeMismatch {
                record_id,
                expected,
                found,
            } => write!(
                f,
                "record {record_id}: type {found:?} does not match expected {expected:?}"
            ),
            ContentError::ExtractorUnsupported { extractor } => {
                write!(f, "unsupported extractor {extractor:?}")
            }
            ContentError::SourceKindUnsupported { kind } => {
                write!(f, "unsupported source kind {kind:?}")
            }
            ContentError::RecordSourceMissing {
                record_id,
                source_id,
            } => write!(
                f,
                "record {record_id}: source reference {source_id:?} is not declared"
            ),
            ContentError::RecordSourcesInvalid { record_id, detail } => {
                write!(f, "record {record_id}: invalid sources: {detail}")
            }
            ContentError::SourceNotAuthoritative {
                record_id,
                source_id,
                detail,
            } => write!(
                f,
                "record {record_id}: source {source_id:?} is not authoritative: {detail}"
            ),
            ContentError::ClassContextInvalid { record_id, detail } => {
                write!(f, "record {record_id}: invalid class context: {detail}")
            }
            ContentError::ClassGenericFieldForbidden { record_id, field } => write!(
                f,
                "record {record_id}: class-generic record must not carry {field:?}"
            ),
            ContentError::PathPolicy {
                label,
                uri,
                code,
                detail,
            } => write!(f, "{label} {uri:?} rejected ({code}): {detail}"),
            ContentError::ForbiddenContent { path, code, detail } => {
                write!(f, "{path}: forbidden content ({code}): {detail}")
            }
            ContentError::RecordHashMismatch {
                record_id,
                expected,
                actual,
            } => write!(
                f,
                "record {record_id}: record_hash {actual} does not match canonical {expected}"
            ),
            ContentError::ContentHashMismatch { expected, actual } => write!(
                f,
                "content_hash {actual} does not match canonical {expected}"
            ),
            ContentError::TemporaryFileExists { path, detail } => {
                write!(f, "temporary output file {path:?} already exists: {detail}")
            }
            ContentError::CanonicalJson { detail } => {
                write!(f, "canonical JSON error: {detail}")
            }
            ContentError::Json { detail } => write!(f, "invalid JSON: {detail}"),
        }
    }
}

impl std::error::Error for ContentError {}
