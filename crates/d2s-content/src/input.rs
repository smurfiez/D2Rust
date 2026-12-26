//! `d2rust.content-input/1` typed input spec parser and validator.
//!
//! This is the narrow Gate 0 content-input foundation: it validates declared
//! pinned sources, record ids/types/extractors, class context and generic-run
//! rules. It does not parse HTML or derive facts from source bytes; the next
//! evidence importer supplies verified source bytes/build stamps and typed
//! facts at the `Source`/`RecordFact` boundary.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::canonical::{check_exact_keys, parse_strict_json, require_field};
use crate::error::ContentError;
use crate::manifest::{Source, SourceKind};
use crate::pin::{ReferencePin, SourceBuild};
use crate::policy::{PortableRelativeUri, is_source_bytes_path, scan_forbidden_json};
use crate::records::{Extractor, RecordSpec, RecordType};
use crate::types::{
    ClassId, RecordId, Sha256Hex, SourceId, expect_array, expect_bool, expect_object,
    expect_string, is_valid_record_id, parse_safe_uint,
};

/// Input spec schema id.
pub const INPUT_SCHEMA: &str = "d2rust.content-input/1";

const INPUT_KEYS: &[&str] = &[
    "schema",
    "mode",
    "description",
    "reference",
    "require_build_match",
    "sources",
    "records",
];
const INPUT_REQUIRED_KEYS: &[&str] = &[
    "schema",
    "mode",
    "reference",
    "require_build_match",
    "sources",
    "records",
];
const RECORD_KEYS: &[&str] = &["id", "type", "extractor", "sources", "args"];
const RECORD_REQUIRED_KEYS: &[&str] = &["id", "type", "extractor", "sources"];

/// Input spec mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Normalize typed records from build-matching wiki-html sources.
    Normalize,
    /// Read-only source build-stamp report; never derives records.
    SourceReport,
}

impl InputMode {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        match value {
            "normalize" => Ok(Self::Normalize),
            "source-report" => Ok(Self::SourceReport),
            other => Err(ContentError::ModeInvalid {
                found: other.to_owned(),
            }),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normalize => "normalize",
            Self::SourceReport => "source-report",
        }
    }
}

/// Declared source in an input spec (before bytes/build verification).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSpec {
    WikiHtml {
        id: SourceId,
        uri: PortableRelativeUri,
        sha256: Sha256Hex,
        bytes: u64,
    },
    StockTable {
        id: SourceId,
        stamp_uri: PortableRelativeUri,
        sha256: Sha256Hex,
        bytes: u64,
    },
}

impl SourceSpec {
    pub fn id(&self) -> &SourceId {
        match self {
            Self::WikiHtml { id, .. } | Self::StockTable { id, .. } => id,
        }
    }

    pub fn kind(&self) -> SourceKind {
        match self {
            Self::WikiHtml { .. } => SourceKind::WikiHtml,
            Self::StockTable { .. } => SourceKind::StockTable,
        }
    }

    pub fn uri(&self) -> &PortableRelativeUri {
        match self {
            Self::WikiHtml { uri, .. } => uri,
            Self::StockTable { stamp_uri, .. } => stamp_uri,
        }
    }

    pub fn sha256(&self) -> &Sha256Hex {
        match self {
            Self::WikiHtml { sha256, .. } | Self::StockTable { sha256, .. } => sha256,
        }
    }

    pub fn bytes(&self) -> u64 {
        match self {
            Self::WikiHtml { bytes, .. } | Self::StockTable { bytes, .. } => *bytes,
        }
    }

    /// Bind declared source metadata to actual source bytes and verified
    /// build metadata. Fails explicitly on byte-size or SHA-256 mismatch.
    pub fn bind_verified_source(
        &self,
        actual_bytes: &[u8],
        build: SourceBuild,
    ) -> Result<Source, ContentError> {
        let source = Source::new(
            self.id().clone(),
            self.kind(),
            self.uri().clone(),
            self.sha256().clone(),
            self.bytes(),
            build,
        )?;
        source.verify_bytes(actual_bytes)?;
        Ok(source)
    }
}

/// Typed validated content input specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentInput {
    mode: InputMode,
    description: Option<String>,
    reference: ReferencePin,
    require_build_match: bool,
    sources: Vec<SourceSpec>,
    records: Vec<RecordSpec>,
}

impl ContentInput {
    pub fn mode(&self) -> InputMode {
        self.mode
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn reference(&self) -> &ReferencePin {
        &self.reference
    }

    pub fn require_build_match(&self) -> bool {
        self.require_build_match
    }

    pub fn sources(&self) -> &[SourceSpec] {
        &self.sources
    }

    pub fn records(&self) -> &[RecordSpec] {
        &self.records
    }

    pub fn source(&self, id: &SourceId) -> Result<&SourceSpec, ContentError> {
        self.sources
            .iter()
            .find(|spec| spec.id() == id)
            .ok_or_else(|| ContentError::MissingContent {
                detail: format!("input spec has no source {id:?}"),
            })
    }

    pub fn record_spec(&self, id: &RecordId) -> Result<&RecordSpec, ContentError> {
        self.records
            .iter()
            .find(|spec| spec.id() == id)
            .ok_or_else(|| ContentError::MissingContent {
                detail: format!("input spec has no record {id:?}"),
            })
    }
}

/// Parse and validate a `d2rust.content-input/1` JSON text.
///
/// Text documents are limited to 8 MiB and must not contain NUL bytes or
/// forbidden binary/media signatures (matching Node `decodeTextSource`);
/// duplicate JSON object keys are rejected while parsing.
pub fn parse_content_input(text: &str) -> Result<ContentInput, ContentError> {
    crate::policy::validate_text_document(text, "input spec")?;
    let value = parse_strict_json(text)?;
    content_input_from_value(&value)
}

/// Parse and validate an input spec from a strict JSON value.
///
/// A pre-built `serde_json::Value` has already collapsed duplicate object
/// keys, so duplicate-key rejection is only available through
/// `parse_content_input` on JSON text. This entry point still enforces exact
/// fields, policy, provenance and class context.
pub fn content_input_from_value(value: &Value) -> Result<ContentInput, ContentError> {
    let object = expect_object(value, "input spec")?;
    scan_forbidden_json(value, "input spec", is_source_bytes_path)?;
    check_exact_keys(object, INPUT_KEYS, INPUT_REQUIRED_KEYS, "input spec")?;

    let schema = expect_string(
        require_field(object, "schema", "input spec")?,
        "input spec.schema",
    )?;
    if schema != INPUT_SCHEMA {
        return Err(ContentError::SchemaUnsupported {
            expected: INPUT_SCHEMA,
            found: schema.to_owned(),
        });
    }
    let mode = InputMode::parse(expect_string(
        require_field(object, "mode", "input spec")?,
        "input spec.mode",
    )?)?;
    let description = match object.get("description") {
        None => None,
        Some(value) => {
            let text = expect_string(value, "input spec.description")?;
            if text.is_empty() {
                return Err(ContentError::FieldInvalid {
                    path: "input spec.description".to_owned(),
                    detail: "description must be a non-empty string when present".to_owned(),
                });
            }
            Some(text.to_owned())
        }
    };
    let reference = ReferencePin::from_json_value(
        require_field(object, "reference", "input spec")?,
        "input spec.reference",
    )?;
    reference.validate_pinned()?;
    let require_build_match = expect_bool(
        require_field(object, "require_build_match", "input spec")?,
        "input spec.require_build_match",
    )?;

    let sources_value = require_field(object, "sources", "input spec")?;
    let sources_array = expect_array(sources_value, "input spec.sources")?;
    if sources_array.is_empty() {
        return Err(ContentError::MissingContent {
            detail: "input spec.sources must be a non-empty array".to_owned(),
        });
    }
    let records_value = require_field(object, "records", "input spec")?;
    let records_array = expect_array(records_value, "input spec.records")?;
    match mode {
        InputMode::Normalize => {
            if records_array.is_empty() {
                return Err(ContentError::MissingContent {
                    detail: "normalize mode requires at least one record spec".to_owned(),
                });
            }
        }
        InputMode::SourceReport => {
            if !records_array.is_empty() {
                return Err(ContentError::FieldInvalid {
                    path: "input spec.records".to_owned(),
                    detail: "source-report mode must not declare records".to_owned(),
                });
            }
        }
    }

    let mut sources = Vec::with_capacity(sources_array.len());
    let mut source_kinds: BTreeMap<SourceId, SourceKind> = BTreeMap::new();
    for (index, source_value) in sources_array.iter().enumerate() {
        let spec = parse_source_spec(source_value, index)?;
        if source_kinds.contains_key(spec.id()) {
            return Err(ContentError::Duplicate {
                kind: "source id",
                key: spec.id().to_string(),
            });
        }
        source_kinds.insert(spec.id().clone(), spec.kind());
        sources.push(spec);
    }

    let mut records = Vec::with_capacity(records_array.len());
    let mut record_ids: BTreeSet<RecordId> = BTreeSet::new();
    let mut used_sources: BTreeSet<SourceId> = BTreeSet::new();
    for (index, record_value) in records_array.iter().enumerate() {
        let spec = parse_record_spec(record_value, index, &source_kinds, &mut used_sources)?;
        if !record_ids.insert(spec.id().clone()) {
            return Err(ContentError::Duplicate {
                kind: "record id",
                key: spec.id().to_string(),
            });
        }
        records.push(spec);
    }
    if mode == InputMode::Normalize {
        for source in &sources {
            if !used_sources.contains(source.id()) {
                return Err(ContentError::Unsupported {
                    code: "SOURCE_UNUSED",
                    detail: format!(
                        "source {:?} is not referenced by any record; remove it or add its record",
                        source.id().as_str()
                    ),
                });
            }
        }
    }

    Ok(ContentInput {
        mode,
        description,
        reference,
        require_build_match,
        sources,
        records,
    })
}

fn parse_source_spec(value: &Value, index: usize) -> Result<SourceSpec, ContentError> {
    let path = format!("sources[{index}]");
    let object = expect_object(value, &path)?;
    let kind_raw = expect_string(
        require_field(object, "kind", &path)?,
        &format!("{path}.kind"),
    )?;
    match kind_raw {
        "wiki-html" => {
            check_exact_keys(
                object,
                &["id", "kind", "uri", "sha256", "bytes"],
                &["id", "kind", "uri", "sha256", "bytes"],
                &path,
            )?;
            let id = SourceId::parse(expect_string(
                require_field(object, "id", &path)?,
                &format!("{path}.id"),
            )?)?;
            let uri = PortableRelativeUri::parse(
                expect_string(require_field(object, "uri", &path)?, &format!("{path}.uri"))?,
                &format!("{path}.uri"),
                &[".html", ".htm"],
            )?;
            let sha256 = Sha256Hex::parse_at(
                expect_string(
                    require_field(object, "sha256", &path)?,
                    &format!("{path}.sha256"),
                )?,
                &format!("{path}.sha256"),
            )?;
            let bytes = parse_safe_uint(
                require_field(object, "bytes", &path)?,
                &format!("{path}.bytes"),
            )?;
            Ok(SourceSpec::WikiHtml {
                id,
                uri,
                sha256,
                bytes,
            })
        }
        "stock-table" => {
            check_exact_keys(
                object,
                &["id", "kind", "stamp_uri", "sha256", "bytes"],
                &["id", "kind", "stamp_uri", "sha256", "bytes"],
                &path,
            )?;
            let id = SourceId::parse(expect_string(
                require_field(object, "id", &path)?,
                &format!("{path}.id"),
            )?)?;
            let stamp_uri_raw = expect_string(
                require_field(object, "stamp_uri", &path)?,
                &format!("{path}.stamp_uri"),
            )?;
            let lower = stamp_uri_raw.to_ascii_lowercase();
            if lower != "desktop-stamp.json" && !lower.ends_with("/desktop-stamp.json") {
                return Err(ContentError::Unsupported {
                    code: "UNAPPROVED_STOCK_METADATA",
                    detail: format!(
                        "{path}.stamp_uri may only reference desktop-stamp.json for read-only build inspection; itemstats.json/skills and other Diablo II metadata are not Survivors rule content"
                    ),
                });
            }
            let stamp_uri = PortableRelativeUri::parse(
                stamp_uri_raw,
                &format!("{path}.stamp_uri"),
                &[".json"],
            )?;
            let sha256 = Sha256Hex::parse_at(
                expect_string(
                    require_field(object, "sha256", &path)?,
                    &format!("{path}.sha256"),
                )?,
                &format!("{path}.sha256"),
            )?;
            let bytes = parse_safe_uint(
                require_field(object, "bytes", &path)?,
                &format!("{path}.bytes"),
            )?;
            Ok(SourceSpec::StockTable {
                id,
                stamp_uri,
                sha256,
                bytes,
            })
        }
        other => Err(ContentError::SourceKindUnsupported {
            kind: other.to_owned(),
        }),
    }
}

fn parse_record_spec(
    value: &Value,
    index: usize,
    source_kinds: &BTreeMap<SourceId, SourceKind>,
    used_sources: &mut BTreeSet<SourceId>,
) -> Result<RecordSpec, ContentError> {
    let path = format!("records[{index}]");
    let object = expect_object(value, &path)?;
    check_exact_keys(object, RECORD_KEYS, RECORD_REQUIRED_KEYS, &path)?;
    let id_raw = expect_string(require_field(object, "id", &path)?, &format!("{path}.id"))?;
    let id = RecordId::parse(id_raw)?;
    let record_id_text = id.to_string();

    let type_raw = expect_string(
        require_field(object, "type", &path)?,
        &format!("{path}.type"),
    )?;
    if !is_valid_record_id(type_raw) {
        return Err(ContentError::InvalidId {
            kind: "record type",
            value: type_raw.to_owned(),
        });
    }
    let record_type =
        RecordType::parse(type_raw).ok_or_else(|| ContentError::RecordTypeUnsupported {
            record_type: type_raw.to_owned(),
        })?;

    let extractor_raw = expect_string(
        require_field(object, "extractor", &path)?,
        &format!("{path}.extractor"),
    )?;
    let extractor =
        Extractor::parse(extractor_raw).ok_or_else(|| ContentError::ExtractorUnsupported {
            extractor: extractor_raw.to_owned(),
        })?;
    if record_type != extractor.output_type() {
        return Err(ContentError::RecordTypeMismatch {
            record_id: record_id_text,
            expected: extractor.output_type().as_str(),
            found: record_type.as_str().to_owned(),
        });
    }

    let sources_array = expect_array(
        require_field(object, "sources", &path)?,
        &format!("{path}.sources"),
    )?;
    if sources_array.len() != extractor.source_count() {
        return Err(ContentError::RecordSourcesInvalid {
            record_id: record_id_text,
            detail: format!(
                "must list exactly {} source id(s) for extractor {}",
                extractor.source_count(),
                extractor.as_str()
            ),
        });
    }
    let mut sources = Vec::with_capacity(sources_array.len());
    let mut seen_sources: BTreeSet<SourceId> = BTreeSet::new();
    for (ref_index, source_value) in sources_array.iter().enumerate() {
        let source_raw = expect_string(source_value, &format!("{path}.sources[{ref_index}]"))?;
        let source_id = SourceId::parse(source_raw)?;
        let Some(kind) = source_kinds.get(&source_id) else {
            return Err(ContentError::RecordSourceMissing {
                record_id: record_id_text,
                source_id: source_id.to_string(),
            });
        };
        if !seen_sources.insert(source_id.clone()) {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: record_id_text,
                detail: format!("lists {source_id} twice"),
            });
        }
        // All Gate 0 extractors read wiki-html semantic pages only.
        if *kind != SourceKind::WikiHtml {
            return Err(ContentError::SourceNotAuthoritative {
                record_id: record_id_text,
                source_id: source_id.to_string(),
                detail: format!(
                    "extractor {} requires wiki-html input, got {}",
                    extractor.as_str(),
                    kind.as_str()
                ),
            });
        }
        used_sources.insert(source_id.clone());
        sources.push(source_id);
    }

    let class_id = parse_record_args(object, &path, &record_id_text, extractor)?;
    // Class-scoped record ids are bound to validated class context
    // (`<class_id>.base_attributes` / `<class_id>.starting_life`); generic
    // run records have no class id and reject class-scoped args.
    crate::records::validate_record_class_binding(id.as_str(), record_type, class_id.as_ref())?;

    Ok(RecordSpec::new(
        id,
        record_type,
        extractor,
        sources,
        class_id,
    ))
}

fn parse_record_args(
    object: &serde_json::Map<String, Value>,
    path: &str,
    record_id: &str,
    extractor: Extractor,
) -> Result<Option<ClassId>, ContentError> {
    let args_path = format!("{path}.args");
    let args_value = object.get("args");
    if extractor.is_class_scoped() {
        let Some(args_value) = args_value else {
            return Err(ContentError::ClassContextInvalid {
                record_id: record_id.to_owned(),
                detail: "class-scoped extractor requires args.class_id".to_owned(),
            });
        };
        let args = expect_object(args_value, &args_path).map_err(|_| {
            ContentError::ClassContextInvalid {
                record_id: record_id.to_owned(),
                detail: "extractor args must be an object".to_owned(),
            }
        })?;
        for key in args.keys() {
            if key != "class_id" {
                return Err(ContentError::UnknownField {
                    path: args_path,
                    field: key.clone(),
                });
            }
        }
        let Some(raw_value) = args.get("class_id") else {
            return Err(ContentError::ClassContextInvalid {
                record_id: record_id.to_owned(),
                detail: "args.class_id is required for a class-scoped extractor".to_owned(),
            });
        };
        let raw = raw_value
            .as_str()
            .ok_or_else(|| ContentError::ClassContextInvalid {
                record_id: record_id.to_owned(),
                detail: "args.class_id must be a lowercase class id".to_owned(),
            })?;
        let class_id = ClassId::parse(raw).map_err(|_| ContentError::ClassContextInvalid {
            record_id: record_id.to_owned(),
            detail: "args.class_id must be a lowercase class id".to_owned(),
        })?;
        return Ok(Some(class_id));
    }
    // Class-generic run extractors take no arguments.
    if let Some(args_value) = args_value {
        let args = expect_object(args_value, &args_path)?;
        if !args.is_empty() {
            let keys: Vec<&str> = args.keys().map(String::as_str).collect();
            return Err(ContentError::FieldInvalid {
                path: args_path,
                detail: format!(
                    "class-generic extractor takes no args; got {}",
                    keys.join(", ")
                ),
            });
        }
    }
    Ok(None)
}
