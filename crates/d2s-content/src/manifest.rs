//! Renderer-independent typed content manifest, source provenance binding
//! and portable canonical content hashes.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::canonical::{
    canonical_json, check_exact_keys, compare_utf16, parse_strict_json, require_field, sha256_hex,
};
use crate::error::ContentError;
use crate::pin::{
    AppRelease, BuildNamespace, REFERENCE_APP_RELEASE, ReferencePin, SourceBuild,
    assert_valid_source_uri_for_kind,
};
use crate::policy::{PortableRelativeUri, is_source_bytes_path, scan_forbidden_json};
use crate::records::{ContentRecord, RecordData, RecordFact, RecordType};
use crate::types::{
    MAX_SAFE_INTEGER, RecordId, Sha256Hex, SourceId, expect_array, expect_bool, expect_object,
    expect_string, is_valid_record_id, parse_safe_uint,
};

/// Normalized content manifest schema id.
pub const CONTENT_SCHEMA: &str = "d2rust.content/1";
/// Source-report manifest schema id.
pub const SOURCE_REPORT_SCHEMA: &str = "d2rust.source-report/1";

const SOURCE_KEYS: &[&str] = &[
    "id",
    "kind",
    "uri",
    "sha256",
    "bytes",
    "build",
    "build_match",
];
const RECORD_KEYS: &[&str] = &["id", "type", "source_refs", "data", "record_hash"];
const MANIFEST_KEYS: &[&str] = &["schema", "reference", "sources", "records", "content_hash"];
const REPORT_KEYS: &[&str] = &[
    "schema",
    "reference",
    "reference_app_release",
    "sources",
    "any_build_mismatch",
];

/// Source kinds permitted by the content policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceKind {
    /// Hash-verified semantic wiki HTML page (the only normalized content
    /// source kind).
    WikiHtml,
    /// Read-only desktop-stamp build probe (report-only; never semantic
    /// record content).
    StockTable,
}

impl SourceKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "wiki-html" => Some(Self::WikiHtml),
            "stock-table" => Some(Self::StockTable),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::WikiHtml => "wiki-html",
            Self::StockTable => "stock-table",
        }
    }
}

/// Declared/verified source with explicit per-source build and hash binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    id: SourceId,
    kind: SourceKind,
    uri: PortableRelativeUri,
    sha256: Sha256Hex,
    bytes: u64,
    build: SourceBuild,
    build_match: bool,
}

impl Source {
    /// Construct a source and derive `build_match` from verified build
    /// metadata. Use `verify_bytes` to bind the declared hash/byte count to
    /// actual source bytes.
    pub fn new(
        id: SourceId,
        kind: SourceKind,
        uri: PortableRelativeUri,
        sha256: Sha256Hex,
        bytes: u64,
        build: SourceBuild,
    ) -> Result<Self, ContentError> {
        let build_match = build.matches_pinned();
        Self::from_parts(id, kind, uri, sha256, bytes, build, build_match)
    }

    pub(crate) fn from_parts(
        id: SourceId,
        kind: SourceKind,
        uri: PortableRelativeUri,
        sha256: Sha256Hex,
        bytes: u64,
        build: SourceBuild,
        build_match: bool,
    ) -> Result<Self, ContentError> {
        if bytes > MAX_SAFE_INTEGER {
            return Err(ContentError::FieldInvalid {
                path: "source.bytes".to_owned(),
                detail: format!(
                    "value {bytes} exceeds the exact safe-integer range (<= {MAX_SAFE_INTEGER})"
                ),
            });
        }
        assert_valid_source_uri_for_kind(&uri, kind)?;
        build.validate_consistency("source.build")?;
        Ok(Self {
            id,
            kind,
            uri,
            sha256,
            bytes,
            build,
            build_match,
        })
    }

    pub(crate) fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_exact_keys(object, SOURCE_KEYS, SOURCE_KEYS, path)?;
        let id = SourceId::parse(expect_string(
            require_field(object, "id", path)?,
            &format!("{path}.id"),
        )?)?;
        let kind_raw = expect_string(
            require_field(object, "kind", path)?,
            &format!("{path}.kind"),
        )?;
        let kind =
            SourceKind::parse(kind_raw).ok_or_else(|| ContentError::SourceKindUnsupported {
                kind: kind_raw.to_owned(),
            })?;
        let allowed: &[&str] = match kind {
            SourceKind::WikiHtml => &[".html", ".htm"],
            SourceKind::StockTable => &[".json"],
        };
        let uri = PortableRelativeUri::parse(
            expect_string(require_field(object, "uri", path)?, &format!("{path}.uri"))?,
            &format!("{path}.uri"),
            allowed,
        )?;
        let sha256 = Sha256Hex::parse_at(
            expect_string(
                require_field(object, "sha256", path)?,
                &format!("{path}.sha256"),
            )?,
            &format!("{path}.sha256"),
        )?;
        let bytes = parse_safe_uint(
            require_field(object, "bytes", path)?,
            &format!("{path}.bytes"),
        )?;
        let build = SourceBuild::from_json_value(
            require_field(object, "build", path)?,
            &format!("{path}.build"),
        )?;
        let build_match = expect_bool(
            require_field(object, "build_match", path)?,
            &format!("{path}.build_match"),
        )?;
        Self::from_parts(id, kind, uri, sha256, bytes, build, build_match)
    }

    pub fn id(&self) -> &SourceId {
        &self.id
    }

    pub fn kind(&self) -> SourceKind {
        self.kind
    }

    pub fn uri(&self) -> &PortableRelativeUri {
        &self.uri
    }

    pub fn sha256(&self) -> &Sha256Hex {
        &self.sha256
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn build(&self) -> &SourceBuild {
        &self.build
    }

    pub fn build_match(&self) -> bool {
        self.build_match
    }

    /// Bind declared SHA-256 and byte count to actual source bytes.
    pub fn verify_bytes(&self, actual_bytes: &[u8]) -> Result<(), ContentError> {
        let actual_len = actual_bytes.len() as u64;
        if actual_len != self.bytes {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "source {} byte size mismatch: declared {}, actual {actual_len}",
                    self.id, self.bytes
                ),
            });
        }
        let actual_hash = sha256_hex(actual_bytes);
        if actual_hash != self.sha256.as_str() {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "source {} sha256 mismatch: declared {}, computed {actual_hash}",
                    self.id, self.sha256
                ),
            });
        }
        Ok(())
    }

    /// Validate this source as normalized semantic content provenance.
    pub fn validate_for_content(&self, path: &str) -> Result<(), ContentError> {
        if self.kind != SourceKind::WikiHtml {
            return Err(ContentError::SourceKindUnsupported {
                kind: self.kind.as_str().to_owned(),
            });
        }
        assert_valid_source_uri_for_kind(&self.uri, self.kind)?;
        if self.bytes > MAX_SAFE_INTEGER {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.bytes"),
                detail: "must be an exact safe non-negative integer".to_owned(),
            });
        }
        self.build.validate_for_content(&format!("{path}.build"))?;
        if !self.build_match {
            return Err(ContentError::UnverifiedContent {
                detail: format!(
                    "{path}.build_match is false; normalized content requires build-matching sources"
                ),
            });
        }
        Ok(())
    }

    /// Validate this source as an explicit source-report entry.
    pub(crate) fn validate_for_report(&self, path: &str) -> Result<(), ContentError> {
        assert_valid_source_uri_for_kind(&self.uri, self.kind)?;
        if self.bytes > MAX_SAFE_INTEGER {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.bytes"),
                detail: "must be an exact safe non-negative integer".to_owned(),
            });
        }
        self.build.validate_for_report(&format!("{path}.build"))?;
        if self.build_match != self.build.matches_pinned() {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{path}.build_match is {} but build metadata evaluates to match={}",
                    self.build_match,
                    self.build.matches_pinned()
                ),
            });
        }
        let expected_namespace = match self.kind {
            SourceKind::WikiHtml => BuildNamespace::GameBuild,
            SourceKind::StockTable => BuildNamespace::AppRelease,
        };
        if self.build.namespace() != expected_namespace {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{path}.build.namespace is {:?} but {} sources require {:?}",
                    self.build.namespace().as_str(),
                    self.kind.as_str(),
                    expected_namespace.as_str()
                ),
            });
        }
        if self.kind == SourceKind::StockTable {
            let lower = self.uri.as_str().to_ascii_lowercase();
            if lower != "desktop-stamp.json" && !lower.ends_with("/desktop-stamp.json") {
                return Err(ContentError::Unsupported {
                    code: "UNAPPROVED_STOCK_METADATA",
                    detail: format!(
                        "{path}.uri may only reference desktop-stamp.json for read-only build inspection"
                    ),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_owned(), Value::String(self.id.to_string()));
        object.insert(
            "kind".to_owned(),
            Value::String(self.kind.as_str().to_owned()),
        );
        object.insert(
            "uri".to_owned(),
            Value::String(self.uri.as_str().to_owned()),
        );
        object.insert("sha256".to_owned(), Value::String(self.sha256.to_string()));
        object.insert("bytes".to_owned(), Value::from(self.bytes));
        object.insert("build".to_owned(), self.build.to_json_value());
        object.insert("build_match".to_owned(), Value::Bool(self.build_match));
        Value::Object(object)
    }
}

/// Validated normalized semantic content manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentManifest {
    reference: ReferencePin,
    sources: Vec<Source>,
    records: Vec<ContentRecord>,
    content_hash: Sha256Hex,
}

impl ContentManifest {
    /// Assemble a canonical manifest from verified sources and typed facts.
    ///
    /// Sources and records are sorted by id (UTF-16 code-unit order), source
    /// refs are sorted and validated, per-record hashes and the portable
    /// content hash are computed, and the resulting manifest is fully
    /// validated before it is returned.
    pub fn assemble(
        reference: ReferencePin,
        sources: Vec<Source>,
        facts: Vec<RecordFact>,
    ) -> Result<Self, ContentError> {
        reference.validate_pinned()?;
        if sources.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "content manifest requires at least one source".to_owned(),
            });
        }
        if facts.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "content manifest requires at least one typed record".to_owned(),
            });
        }
        let mut sources = sources;
        sources.sort_by(|a, b| compare_utf16(a.id().as_str(), b.id().as_str()));
        let mut source_ids: BTreeSet<SourceId> = BTreeSet::new();
        for (index, source) in sources.iter().enumerate() {
            if !source_ids.insert(source.id().clone()) {
                return Err(ContentError::Duplicate {
                    kind: "source id",
                    key: source.id().to_string(),
                });
            }
            source.validate_for_content(&format!("sources[{index}]"))?;
        }
        let source_map: BTreeMap<SourceId, &Source> = sources
            .iter()
            .map(|source| (source.id().clone(), source))
            .collect();

        let mut records = Vec::with_capacity(facts.len());
        let mut record_ids: BTreeSet<RecordId> = BTreeSet::new();
        let mut used_sources: BTreeSet<SourceId> = BTreeSet::new();
        for fact in facts {
            if !record_ids.insert(fact.id.clone()) {
                return Err(ContentError::Duplicate {
                    kind: "record id",
                    key: fact.id.to_string(),
                });
            }
            let record = ContentRecord::from_fact(fact)?;
            for source_id in record.source_refs() {
                let Some(source) = source_map.get(source_id) else {
                    return Err(ContentError::RecordSourceMissing {
                        record_id: record.id().to_string(),
                        source_id: source_id.to_string(),
                    });
                };
                if source.kind() != SourceKind::WikiHtml {
                    return Err(ContentError::SourceNotAuthoritative {
                        record_id: record.id().to_string(),
                        source_id: source_id.to_string(),
                        detail: format!(
                            "normalized semantic records require wiki-html sources, got {}",
                            source.kind().as_str()
                        ),
                    });
                }
                used_sources.insert(source_id.clone());
            }
            records.push(record);
        }
        records.sort_by(|a, b| compare_utf16(a.id().as_str(), b.id().as_str()));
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
        let content_hash = compute_content_hash(&reference, &sources, &records)?;
        let manifest = Self {
            reference,
            sources,
            records,
            content_hash,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Parse and strictly validate a canonical content manifest JSON text.
    ///
    /// Text documents are limited to 8 MiB and must not contain NUL bytes or
    /// forbidden binary/media signatures (matching Node `decodeTextSource`);
    /// duplicate JSON object keys are rejected while parsing.
    pub fn parse_json(text: &str) -> Result<Self, ContentError> {
        crate::policy::validate_text_document(text, "content manifest")?;
        let value = parse_strict_json(text)?;
        Self::from_json_value(&value)
    }

    /// Parse and strictly validate a content manifest from a JSON value.
    ///
    /// Note: a pre-built `serde_json::Value` has already collapsed duplicate
    /// object keys, so this entry point cannot detect duplicate JSON fields
    /// that were lost before it was called. Use `parse_json` for text input;
    /// it rejects duplicate keys while parsing. This validator still enforces
    /// exact fields, policy, provenance, class binding and hashes.
    pub fn from_json_value(value: &Value) -> Result<Self, ContentError> {
        let object = expect_object(value, "content manifest")?;
        scan_forbidden_json(value, "content manifest", is_source_bytes_path)?;
        check_exact_keys(object, MANIFEST_KEYS, MANIFEST_KEYS, "content manifest")?;

        let schema = expect_string(
            require_field(object, "schema", "content manifest")?,
            "content manifest.schema",
        )?;
        if schema != CONTENT_SCHEMA {
            return Err(ContentError::SchemaUnsupported {
                expected: CONTENT_SCHEMA,
                found: schema.to_owned(),
            });
        }
        let reference = ReferencePin::from_json_value(
            require_field(object, "reference", "content manifest")?,
            "content manifest.reference",
        )?;
        reference.validate_pinned()?;
        let content_hash = Sha256Hex::parse_at(
            expect_string(
                require_field(object, "content_hash", "content manifest")?,
                "content manifest.content_hash",
            )?,
            "content manifest.content_hash",
        )?;
        let sources_array = expect_array(
            require_field(object, "sources", "content manifest")?,
            "content manifest.sources",
        )?;
        if sources_array.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "content manifest.sources must be a non-empty array".to_owned(),
            });
        }
        let mut sources = Vec::with_capacity(sources_array.len());
        for (index, source_value) in sources_array.iter().enumerate() {
            sources.push(Source::from_json_value(
                source_value,
                &format!("sources[{index}]"),
            )?);
        }
        let records_array = expect_array(
            require_field(object, "records", "content manifest")?,
            "content manifest.records",
        )?;
        if records_array.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "content manifest.records must be a non-empty array".to_owned(),
            });
        }
        let mut records = Vec::with_capacity(records_array.len());
        for (index, record_value) in records_array.iter().enumerate() {
            records.push(parse_record_value(record_value, index)?);
        }
        let manifest = Self {
            reference,
            sources,
            records,
            content_hash,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn reference(&self) -> &ReferencePin {
        &self.reference
    }

    pub fn sources(&self) -> &[Source] {
        &self.sources
    }

    pub fn records(&self) -> &[ContentRecord] {
        &self.records
    }

    pub fn content_hash(&self) -> &Sha256Hex {
        &self.content_hash
    }

    /// Look up a required typed record; absent records are an explicit
    /// `MissingContent` failure, never a fabricated fallback.
    pub fn record(&self, id: &str) -> Result<&ContentRecord, ContentError> {
        let id = RecordId::parse(id)?;
        self.records
            .iter()
            .find(|record| record.id() == &id)
            .ok_or_else(|| ContentError::MissingContent {
                detail: format!("content manifest has no record {id:?}"),
            })
    }

    /// Recompute the portable content hash from the manifest fields.
    pub fn recompute_content_hash(&self) -> Result<Sha256Hex, ContentError> {
        compute_content_hash(&self.reference, &self.sources, &self.records)
    }

    /// Require a fully build-pinned, hash-verified manifest. Explicit
    /// unverified sources fail with `UnverifiedContent`.
    pub fn require_verified(&self) -> Result<(), ContentError> {
        self.validate()
    }

    /// Full manifest validation: exact schema/pin, verified build-matched
    /// sources, canonical ordering, typed record data/class rules, record
    /// hashes, source usage and portable content hash.
    pub fn validate(&self) -> Result<(), ContentError> {
        let value = self.to_json_value();
        scan_forbidden_json(&value, "content manifest", is_source_bytes_path)?;
        self.reference.validate_pinned()?;
        if self.sources.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "content manifest.sources must be a non-empty array".to_owned(),
            });
        }
        if self.records.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "content manifest.records must be a non-empty array".to_owned(),
            });
        }
        let mut source_ids: BTreeSet<SourceId> = BTreeSet::new();
        let mut previous_source: Option<&str> = None;
        for (index, source) in self.sources.iter().enumerate() {
            if !source_ids.insert(source.id().clone()) {
                return Err(ContentError::Duplicate {
                    kind: "source id",
                    key: source.id().to_string(),
                });
            }
            if let Some(previous) = previous_source
                && compare_utf16(previous, source.id().as_str()).is_gt()
            {
                return Err(ContentError::FieldInvalid {
                    path: "content manifest.sources".to_owned(),
                    detail: "manifest sources must be sorted by id in canonical output".to_owned(),
                });
            }
            previous_source = Some(source.id().as_str());
            source.validate_for_content(&format!("sources[{index}]"))?;
        }
        let source_map: BTreeMap<SourceId, &Source> = self
            .sources
            .iter()
            .map(|source| (source.id().clone(), source))
            .collect();
        let mut record_ids: BTreeSet<RecordId> = BTreeSet::new();
        let mut used_sources: BTreeSet<SourceId> = BTreeSet::new();
        let mut previous_record: Option<&str> = None;
        for (index, record) in self.records.iter().enumerate() {
            let path = format!("records[{index}]");
            if !record_ids.insert(record.id().clone()) {
                return Err(ContentError::Duplicate {
                    kind: "record id",
                    key: record.id().to_string(),
                });
            }
            if let Some(previous) = previous_record
                && compare_utf16(previous, record.id().as_str()).is_gt()
            {
                return Err(ContentError::FieldInvalid {
                    path: "content manifest.records".to_owned(),
                    detail: "manifest records must be sorted by id in canonical output".to_owned(),
                });
            }
            previous_record = Some(record.id().as_str());
            record.validate()?;
            if record.source_refs().is_empty() {
                return Err(ContentError::RecordSourcesInvalid {
                    record_id: record.id().to_string(),
                    detail: "record source_refs must be a non-empty array".to_owned(),
                });
            }
            let mut seen_refs: BTreeSet<&SourceId> = BTreeSet::new();
            let mut previous_ref: Option<&str> = None;
            for source_id in record.source_refs() {
                if !seen_refs.insert(source_id) {
                    return Err(ContentError::RecordSourcesInvalid {
                        record_id: record.id().to_string(),
                        detail: format!("lists source {source_id} twice"),
                    });
                }
                if let Some(previous) = previous_ref
                    && compare_utf16(previous, source_id.as_str()).is_gt()
                {
                    return Err(ContentError::FieldInvalid {
                        path: format!("{path}.source_refs"),
                        detail: "record source_refs must be sorted by id".to_owned(),
                    });
                }
                previous_ref = Some(source_id.as_str());
                if !source_map.contains_key(source_id) {
                    return Err(ContentError::RecordSourceMissing {
                        record_id: record.id().to_string(),
                        source_id: source_id.to_string(),
                    });
                }
                if let Some(source) = source_map.get(source_id)
                    && source.kind() != SourceKind::WikiHtml
                {
                    return Err(ContentError::SourceNotAuthoritative {
                        record_id: record.id().to_string(),
                        source_id: source_id.to_string(),
                        detail: format!(
                            "normalized semantic records require wiki-html sources, got {}",
                            source.kind().as_str()
                        ),
                    });
                }
                used_sources.insert(source_id.clone());
            }
            if record.source_refs().len() != record.record_type().required_source_count() {
                return Err(ContentError::RecordSourcesInvalid {
                    record_id: record.id().to_string(),
                    detail: format!(
                        "record type {} requires exactly {} source reference(s), got {}",
                        record.record_type().as_str(),
                        record.record_type().required_source_count(),
                        record.source_refs().len()
                    ),
                });
            }
            let expected_hash = record.compute_hash()?;
            if expected_hash != *record.record_hash() {
                return Err(ContentError::RecordHashMismatch {
                    record_id: record.id().to_string(),
                    expected: expected_hash.to_string(),
                    actual: record.record_hash().to_string(),
                });
            }
        }
        for source_id in &source_ids {
            if !used_sources.contains(source_id) {
                return Err(ContentError::Unsupported {
                    code: "SOURCE_UNUSED",
                    detail: format!("manifest source {source_id} is not referenced by any record"),
                });
            }
        }
        let recomputed = compute_content_hash(&self.reference, &self.sources, &self.records)?;
        if recomputed != self.content_hash {
            return Err(ContentError::ContentHashMismatch {
                expected: recomputed.to_string(),
                actual: self.content_hash.to_string(),
            });
        }
        Ok(())
    }

    pub fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "schema".to_owned(),
            Value::String(CONTENT_SCHEMA.to_owned()),
        );
        object.insert("reference".to_owned(), self.reference.to_json_value());
        object.insert(
            "sources".to_owned(),
            Value::Array(self.sources.iter().map(Source::to_json_value).collect()),
        );
        object.insert(
            "records".to_owned(),
            Value::Array(self.records.iter().map(record_to_json_value).collect()),
        );
        object.insert(
            "content_hash".to_owned(),
            Value::String(self.content_hash.to_string()),
        );
        Value::Object(object)
    }

    /// Canonical manifest JSON (no trailing newline), validated first.
    pub fn to_canonical_json(&self) -> Result<String, ContentError> {
        self.validate()?;
        canonical_json(&self.to_json_value())
    }

    /// Canonical manifest JSON plus the trailing newline used by output
    /// files.
    pub fn to_canonical_json_line(&self) -> Result<String, ContentError> {
        let mut text = self.to_canonical_json()?;
        text.push('\n');
        Ok(text)
    }
}

fn parse_record_value(value: &Value, index: usize) -> Result<ContentRecord, ContentError> {
    let path = format!("records[{index}]");
    let object = expect_object(value, &path)?;
    check_exact_keys(object, RECORD_KEYS, RECORD_KEYS, &path)?;
    let id_raw = expect_string(require_field(object, "id", &path)?, &format!("{path}.id"))?;
    let id = RecordId::parse(id_raw)?;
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
    let source_refs_array = expect_array(
        require_field(object, "source_refs", &path)?,
        &format!("{path}.source_refs"),
    )?;
    if source_refs_array.is_empty() {
        return Err(ContentError::RecordSourcesInvalid {
            record_id: id.to_string(),
            detail: "record source_refs must be a non-empty array".to_owned(),
        });
    }
    let mut source_refs = Vec::with_capacity(source_refs_array.len());
    for (ref_index, ref_value) in source_refs_array.iter().enumerate() {
        let raw = expect_string(ref_value, &format!("{path}.source_refs[{ref_index}]"))?;
        source_refs.push(SourceId::parse(raw)?);
    }
    let data_value = require_field(object, "data", &path)?;
    expect_object(data_value, &format!("{path}.data"))?;
    let data =
        RecordData::from_json_value(record_type, data_value, id_raw, &format!("{path}.data"))?;
    let record_hash = Sha256Hex::parse_at(
        expect_string(
            require_field(object, "record_hash", &path)?,
            &format!("{path}.record_hash"),
        )?,
        &format!("{path}.record_hash"),
    )?;
    Ok(ContentRecord::from_declared(
        id,
        record_type,
        source_refs,
        data,
        record_hash,
    ))
}

fn record_to_json_value(record: &ContentRecord) -> Value {
    let mut object = Map::new();
    object.insert("id".to_owned(), Value::String(record.id().to_string()));
    object.insert(
        "type".to_owned(),
        Value::String(record.record_type().as_str().to_owned()),
    );
    object.insert(
        "source_refs".to_owned(),
        Value::Array(
            record
                .source_refs()
                .iter()
                .map(|source| Value::String(source.to_string()))
                .collect(),
        ),
    );
    object.insert("data".to_owned(), record.data().to_json_value());
    object.insert(
        "record_hash".to_owned(),
        Value::String(record.record_hash().to_string()),
    );
    Value::Object(object)
}

/// Portable content hash:
/// `sha256(canonical_json({reference, sources, records}))` where sources and
/// records are sorted by id, source entries omit relative URIs, and record
/// `source_refs` are sorted. No source paths, timestamps or machine paths
/// enter this hash.
pub fn compute_content_hash(
    reference: &ReferencePin,
    sources: &[Source],
    records: &[ContentRecord],
) -> Result<Sha256Hex, ContentError> {
    let mut sorted_sources: Vec<&Source> = sources.iter().collect();
    sorted_sources.sort_by(|a, b| compare_utf16(a.id().as_str(), b.id().as_str()));
    let source_values: Vec<Value> = sorted_sources
        .iter()
        .map(|source| {
            let mut object = Map::new();
            object.insert("id".to_owned(), Value::String(source.id().to_string()));
            object.insert(
                "kind".to_owned(),
                Value::String(source.kind().as_str().to_owned()),
            );
            object.insert(
                "sha256".to_owned(),
                Value::String(source.sha256().to_string()),
            );
            object.insert("bytes".to_owned(), Value::from(source.bytes()));
            object.insert("build".to_owned(), source.build().to_json_value());
            object.insert("build_match".to_owned(), Value::Bool(source.build_match()));
            Value::Object(object)
        })
        .collect();
    let mut sorted_records: Vec<&ContentRecord> = records.iter().collect();
    sorted_records.sort_by(|a, b| compare_utf16(a.id().as_str(), b.id().as_str()));
    let record_values: Vec<Value> = sorted_records
        .iter()
        .map(|record| {
            let mut sorted_refs: Vec<&SourceId> = record.source_refs().iter().collect();
            sorted_refs.sort_by(|a, b| compare_utf16(a.as_str(), b.as_str()));
            let mut object = Map::new();
            object.insert("id".to_owned(), Value::String(record.id().to_string()));
            object.insert(
                "type".to_owned(),
                Value::String(record.record_type().as_str().to_owned()),
            );
            object.insert(
                "source_refs".to_owned(),
                Value::Array(
                    sorted_refs
                        .into_iter()
                        .map(|source| Value::String(source.to_string()))
                        .collect(),
                ),
            );
            object.insert("data".to_owned(), record.data().to_json_value());
            object.insert(
                "record_hash".to_owned(),
                Value::String(record.record_hash().to_string()),
            );
            Value::Object(object)
        })
        .collect();
    let mut object = Map::new();
    object.insert("reference".to_owned(), reference.to_json_value());
    object.insert("sources".to_owned(), Value::Array(source_values));
    object.insert("records".to_owned(), Value::Array(record_values));
    let canonical = canonical_json(&Value::Object(object))?;
    Ok(Sha256Hex::from_computed_hex(sha256_hex(
        canonical.as_bytes(),
    )))
}

/// Explicit read-only source build-stamp report (never normalized content).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceReport {
    reference: ReferencePin,
    reference_app_release: String,
    sources: Vec<Source>,
    any_build_mismatch: bool,
}

impl SourceReport {
    /// Assemble a source report from explicit sources; source build metadata
    /// may be stale/missing (reported with `build_match=false`), but fields
    /// must be internally consistent and sorted canonically.
    pub fn assemble(reference: ReferencePin, sources: Vec<Source>) -> Result<Self, ContentError> {
        reference.validate_pinned()?;
        if sources.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "source report requires at least one source".to_owned(),
            });
        }
        AppRelease::parse(REFERENCE_APP_RELEASE)?.ensure_pinned()?;
        let mut sources = sources;
        sources.sort_by(|a, b| compare_utf16(a.id().as_str(), b.id().as_str()));
        let any_build_mismatch = sources.iter().any(|source| !source.build_match());
        let report = Self {
            reference,
            reference_app_release: REFERENCE_APP_RELEASE.to_owned(),
            sources,
            any_build_mismatch,
        };
        report.validate()?;
        Ok(report)
    }

    /// Parse and strictly validate a source-report JSON text.
    ///
    /// Text documents are limited to 8 MiB and must not contain NUL bytes or
    /// forbidden binary/media signatures; duplicate JSON object keys are
    /// rejected while parsing.
    pub fn parse_json(text: &str) -> Result<Self, ContentError> {
        crate::policy::validate_text_document(text, "source report")?;
        let value = parse_strict_json(text)?;
        let object = expect_object(&value, "source report")?;
        scan_forbidden_json(&value, "source report", is_source_bytes_path)?;
        check_exact_keys(object, REPORT_KEYS, REPORT_KEYS, "source report")?;
        let schema = expect_string(
            require_field(object, "schema", "source report")?,
            "source report.schema",
        )?;
        if schema != SOURCE_REPORT_SCHEMA {
            return Err(ContentError::SchemaUnsupported {
                expected: SOURCE_REPORT_SCHEMA,
                found: schema.to_owned(),
            });
        }
        let reference = ReferencePin::from_json_value(
            require_field(object, "reference", "source report")?,
            "source report.reference",
        )?;
        reference.validate_pinned()?;
        let reference_app_release = expect_string(
            require_field(object, "reference_app_release", "source report")?,
            "source report.reference_app_release",
        )?
        .to_owned();
        let sources_array = expect_array(
            require_field(object, "sources", "source report")?,
            "source report.sources",
        )?;
        if sources_array.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "source report.sources must be a non-empty array".to_owned(),
            });
        }
        let mut sources = Vec::with_capacity(sources_array.len());
        for (index, source_value) in sources_array.iter().enumerate() {
            sources.push(Source::from_json_value(
                source_value,
                &format!("sources[{index}]"),
            )?);
        }
        let any_build_mismatch = expect_bool(
            require_field(object, "any_build_mismatch", "source report")?,
            "source report.any_build_mismatch",
        )?;
        let report = Self {
            reference,
            reference_app_release,
            sources,
            any_build_mismatch,
        };
        report.validate()?;
        Ok(report)
    }

    pub fn reference(&self) -> &ReferencePin {
        &self.reference
    }

    pub fn reference_app_release(&self) -> &str {
        &self.reference_app_release
    }

    pub fn sources(&self) -> &[Source] {
        &self.sources
    }

    pub fn any_build_mismatch(&self) -> bool {
        self.any_build_mismatch
    }

    pub fn validate(&self) -> Result<(), ContentError> {
        let value = self.to_json_value();
        scan_forbidden_json(&value, "source report", is_source_bytes_path)?;
        self.reference.validate_pinned()?;
        let release = AppRelease::parse(&self.reference_app_release)?;
        release.ensure_pinned()?;
        if self.reference_app_release != REFERENCE_APP_RELEASE {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "reference_app_release {:?} must equal pinned {REFERENCE_APP_RELEASE:?}",
                    self.reference_app_release
                ),
            });
        }
        if self.sources.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "source report.sources must be a non-empty array".to_owned(),
            });
        }
        let mut ids: BTreeSet<SourceId> = BTreeSet::new();
        let mut previous: Option<&str> = None;
        for (index, source) in self.sources.iter().enumerate() {
            if !ids.insert(source.id().clone()) {
                return Err(ContentError::Duplicate {
                    kind: "source id",
                    key: source.id().to_string(),
                });
            }
            if let Some(previous) = previous
                && compare_utf16(previous, source.id().as_str()).is_gt()
            {
                return Err(ContentError::FieldInvalid {
                    path: "source report.sources".to_owned(),
                    detail: "report sources must be sorted by id".to_owned(),
                });
            }
            previous = Some(source.id().as_str());
            source.validate_for_report(&format!("sources[{index}]"))?;
        }
        let computed_mismatch = self.sources.iter().any(|source| !source.build_match());
        if computed_mismatch != self.any_build_mismatch {
            return Err(ContentError::FieldInvalid {
                path: "source report.any_build_mismatch".to_owned(),
                detail: format!(
                    "any_build_mismatch is {} but sources evaluate to {computed_mismatch}",
                    self.any_build_mismatch
                ),
            });
        }
        Ok(())
    }

    /// A report is for local inspection only. Even a matching local stock
    /// stamp remains unverified semantic content; stale/missing sources are
    /// explicitly unverified.
    pub fn require_verified_content(&self) -> Result<(), ContentError> {
        self.validate()?;
        if self.any_build_mismatch {
            return Err(ContentError::UnverifiedContent {
                detail:
                    "source report contains non-build-matching source(s); report data is for local inspection only and cannot be treated as verified content".to_owned(),
            });
        }
        if self
            .sources
            .iter()
            .any(|source| !source.build_match() || source.kind() != SourceKind::WikiHtml)
        {
            return Err(ContentError::UnverifiedContent {
                detail:
                    "source report is not verified semantic wiki content (stock-table probes are report-only)".to_owned(),
            });
        }
        Ok(())
    }

    pub fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "schema".to_owned(),
            Value::String(SOURCE_REPORT_SCHEMA.to_owned()),
        );
        object.insert("reference".to_owned(), self.reference.to_json_value());
        object.insert(
            "reference_app_release".to_owned(),
            Value::String(self.reference_app_release.clone()),
        );
        object.insert(
            "sources".to_owned(),
            Value::Array(self.sources.iter().map(Source::to_json_value).collect()),
        );
        object.insert(
            "any_build_mismatch".to_owned(),
            Value::Bool(self.any_build_mismatch),
        );
        Value::Object(object)
    }

    pub fn to_canonical_json(&self) -> Result<String, ContentError> {
        self.validate()?;
        canonical_json(&self.to_json_value())
    }

    /// Canonical source-report JSON plus the trailing newline used by output
    /// files (equivalent to the manifest writer's output convention).
    pub fn to_canonical_json_line(&self) -> Result<String, ContentError> {
        let mut text = self.to_canonical_json()?;
        text.push('\n');
        Ok(text)
    }
}
