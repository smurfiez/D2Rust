//! Bounded, verified runtime content bundle for the Normal Sorceress / Act I
//! opening.
//!
//! The committed `d2rust.normal-runtime/1` fixture
//! (`fixtures/content/normal-runtime/v1.json`) holds only public
//! numerical/statistical game facts and canonical source provenance: the
//! four-record Sorceress base manifest, the two-record Sorceress opening
//! manifest and the encounter slice manifest with the two Normal opening
//! actors (`fallen1`, `zombie1`). It contains no media bytes, HTML source
//! text, JavaScript modules or machine paths.
//!
//! A host constructs [`ValidatedNormalContentBundle`] once at start-up from
//! compiled-in bytes ([`normal_static_content`]) or explicit host-registered
//! bytes ([`ValidatedNormalContentBundle::from_bytes`]). Every embedded
//! manifest is parsed and fully revalidated with the existing public
//! `ContentManifest::parse_json` and `EncounterSliceManifest::parse_json`
//! entry points; declared reference pins, part content hashes and per-record
//! hashes are then checked against the parsed manifests. No filesystem,
//! environment variable or network access is performed.
//!
//! Accessors borrow the owned, validated manifests so a host can pass them to
//! existing verified factories (`SkillRules::from_manifest`,
//! `VerifiedContent::sorceress_act_i`, encounter/director constructors)
//! without cloning or re-importing content every tick.
//!
//! Integration note: the parent registers this module as
//! `pub mod normal_runtime;` in `crates/d2s-content/src/lib.rs`. Until then
//! the crate's `tests/normal_runtime.rs` path-includes this same source file
//! and uses canonical `d2s_content::...` type paths, so no manifest or
//! encounter type is reimplemented.

use std::fmt;

use serde_json::{Map, Value};

use d2s_content::canonical::{parse_strict_json, sha256_hex};
use d2s_content::encounter::{
    ENCOUNTER_CLASS_ID, ENCOUNTER_RECORD_ID, ENCOUNTER_RECORD_TYPE, ENCOUNTER_SCOPE,
    EncounterRecord, EncounterSliceManifest, MONSTER_FALLEN1, MONSTER_ZOMBIE1,
    NormalOpeningEncounterData,
};
use d2s_content::error::ContentError;
use d2s_content::importer::InputBytes;
use d2s_content::manifest::ContentManifest;
use d2s_content::pin::ReferencePin;
use d2s_content::records::RecordType;
use d2s_content::sorceress::SorceressOpeningContent;
use d2s_content::types::{RecordId, Sha256Hex};

/// Supported `normal-runtime` bundle schema id.
pub const NORMAL_RUNTIME_SCHEMA: &str = "d2rust.normal-runtime/1";
/// Canonical repository-relative path of the compiled-in bundle fixture.
pub const NORMAL_RUNTIME_FIXTURE_PATH: &str = "fixtures/content/normal-runtime/v1.json";
/// Hard upper bound for a runtime bundle in bytes; the committed fixture is
/// far smaller and any larger payload is rejected before parsing.
pub const MAX_NORMAL_RUNTIME_BYTES: usize = 256 * 1024;

const NORMAL_RUNTIME_FIXTURE_TEXT: &str =
    include_str!("../../../fixtures/content/normal-runtime/v1.json");

const BUNDLE_KEYS: &[&str] = &["schema", "identity", "manifests"];
const IDENTITY_KEYS: &[&str] = &["reference", "parts"];
const REFERENCE_KEYS: &[&str] = &["product", "build", "commit", "kit_id", "kit_sha256"];
const PART_KEYS: &[&str] = &["content_hash", "record_count", "source_count", "records"];
const ENCOUNTER_PART_KEYS: &[&str] = &[
    "content_hash",
    "record_count",
    "source_count",
    "records",
    "scope",
    "class_id",
    "monster_keys",
];
const PART_RECORD_KEYS: &[&str] = &["id", "type", "record_hash"];
const MANIFEST_KEYS: &[&str] = &["base", "opening", "encounter"];

/// The four accepted Sorceress base record ids in canonical order.
pub const NORMAL_RUNTIME_BASE_RECORD_IDS: [&str; 4] = [
    "run.first_hand",
    "run.initial_skills",
    "sorceress.base_attributes",
    "sorceress.starting_life",
];
/// The four accepted Sorceress base record types in canonical order.
pub const NORMAL_RUNTIME_BASE_RECORD_TYPES: [RecordType; 4] = [
    RecordType::RunFirstHand,
    RecordType::RunInitialSkills,
    RecordType::ClassBaseAttributes,
    RecordType::ClassStartingLife,
];
/// The two accepted Sorceress opening record ids in canonical order.
pub const NORMAL_RUNTIME_OPENING_RECORD_IDS: [&str; 2] =
    ["sorceress.initial_mana", "sorceress.opening_skills"];
/// The two accepted Sorceress opening record types in canonical order.
pub const NORMAL_RUNTIME_OPENING_RECORD_TYPES: [RecordType; 2] =
    [RecordType::ClassMana, RecordType::ClassOpeningSkills];
/// The two accepted Normal opening monsters in canonical order.
pub const NORMAL_RUNTIME_MONSTER_KEYS: [&str; 2] = [MONSTER_FALLEN1, MONSTER_ZOMBIE1];

/// Typed failure while building a verified Normal runtime bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalRuntimeError {
    /// Bundle schema id is not [`NORMAL_RUNTIME_SCHEMA`].
    SchemaUnsupported {
        expected: &'static str,
        found: String,
    },
    /// Bundle bytes are oversized, contain NUL bytes or are not UTF-8.
    BytesInvalid { detail: String },
    /// Declared reference pin does not match the current pinned build.
    BuildPinMismatch { detail: String },
    /// Declared bundle identity disagrees with the parsed manifests.
    IdentityMismatch { part: &'static str, detail: String },
    /// Declared content or record hash disagrees with the parsed manifests.
    HashMismatch {
        part: &'static str,
        field: String,
        expected: String,
        actual: String,
    },
    /// Parsed manifests do not form the supported Normal Sorceress opening
    /// slice (wrong record set, order, type, qualifier, scope or actors).
    SliceUnsupported { detail: String },
    /// Existing content parser/validator failure (schema, duplicate, unknown,
    /// provenance, record hash, policy or extraction failure).
    Content(ContentError),
}

impl NormalRuntimeError {
    /// Stable machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::SchemaUnsupported { .. } => "NORMAL_RUNTIME_SCHEMA_UNSUPPORTED",
            Self::BytesInvalid { .. } => "NORMAL_RUNTIME_BYTES_INVALID",
            Self::BuildPinMismatch { .. } => "NORMAL_RUNTIME_BUILD_PIN_MISMATCH",
            Self::IdentityMismatch { .. } => "NORMAL_RUNTIME_IDENTITY_MISMATCH",
            Self::HashMismatch { .. } => "NORMAL_RUNTIME_HASH_MISMATCH",
            Self::SliceUnsupported { .. } => "NORMAL_RUNTIME_SLICE_UNSUPPORTED",
            Self::Content(error) => error.code(),
        }
    }
}

impl fmt::Display for NormalRuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SchemaUnsupported { expected, found } => {
                write!(
                    f,
                    "unsupported normal-runtime schema: expected {expected:?}, got {found:?}"
                )
            }
            Self::BytesInvalid { detail } => write!(f, "invalid normal-runtime bytes: {detail}"),
            Self::BuildPinMismatch { detail } => {
                write!(f, "normal-runtime build pin mismatch: {detail}")
            }
            Self::IdentityMismatch { part, detail } => {
                write!(f, "normal-runtime {part} identity mismatch: {detail}")
            }
            Self::HashMismatch {
                part,
                field,
                expected,
                actual,
            } => write!(
                f,
                "normal-runtime {part} {field} hash mismatch: declared {expected}, actual {actual}"
            ),
            Self::SliceUnsupported { detail } => {
                write!(f, "unsupported normal-runtime slice: {detail}")
            }
            Self::Content(error) => write!(f, "normal-runtime content error: {error}"),
        }
    }
}

impl std::error::Error for NormalRuntimeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Content(error) => Some(error),
            _ => None,
        }
    }
}

impl From<ContentError> for NormalRuntimeError {
    fn from(value: ContentError) -> Self {
        Self::Content(value)
    }
}

/// One declared record identity (id, type and canonical record hash).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalRuntimeRecordIdentity {
    id: RecordId,
    record_type: String,
    record_hash: Sha256Hex,
}

impl NormalRuntimeRecordIdentity {
    pub fn id(&self) -> &RecordId {
        &self.id
    }

    pub fn record_type(&self) -> &str {
        &self.record_type
    }

    pub fn record_hash(&self) -> &Sha256Hex {
        &self.record_hash
    }
}

/// Declared identity of one embedded content manifest part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalRuntimePartIdentity {
    content_hash: Sha256Hex,
    record_count: usize,
    source_count: usize,
    records: Vec<NormalRuntimeRecordIdentity>,
}

impl NormalRuntimePartIdentity {
    pub fn content_hash(&self) -> &Sha256Hex {
        &self.content_hash
    }

    pub const fn record_count(&self) -> usize {
        self.record_count
    }

    pub const fn source_count(&self) -> usize {
        self.source_count
    }

    pub fn records(&self) -> &[NormalRuntimeRecordIdentity] {
        &self.records
    }
}

/// Declared identity of the embedded encounter slice manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalRuntimeEncounterIdentity {
    part: NormalRuntimePartIdentity,
    scope: String,
    class_id: String,
    monster_keys: Vec<String>,
}

impl NormalRuntimeEncounterIdentity {
    pub fn part(&self) -> &NormalRuntimePartIdentity {
        &self.part
    }

    pub fn content_hash(&self) -> &Sha256Hex {
        self.part.content_hash()
    }

    pub fn record_count(&self) -> usize {
        self.part.record_count()
    }

    pub fn source_count(&self) -> usize {
        self.part.source_count()
    }

    pub fn records(&self) -> &[NormalRuntimeRecordIdentity] {
        self.part.records()
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }

    pub fn class_id(&self) -> &str {
        &self.class_id
    }

    pub fn monster_keys(&self) -> &[String] {
        &self.monster_keys
    }
}

/// Verified reference pin and separate part hashes for the Normal Sorceress
/// opening runtime content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalRuntimeIdentity {
    reference: ReferencePin,
    base: NormalRuntimePartIdentity,
    opening: NormalRuntimePartIdentity,
    encounter: NormalRuntimeEncounterIdentity,
}

impl NormalRuntimeIdentity {
    pub fn reference(&self) -> &ReferencePin {
        &self.reference
    }

    pub fn base(&self) -> &NormalRuntimePartIdentity {
        &self.base
    }

    pub fn opening(&self) -> &NormalRuntimePartIdentity {
        &self.opening
    }

    pub fn encounter(&self) -> &NormalRuntimeEncounterIdentity {
        &self.encounter
    }
}

/// Owned, fully revalidated Normal Sorceress / Act I opening content.
///
/// Construct once at host start-up (for example via [`normal_static_content`])
/// and borrow the manifests through the accessors below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedNormalContentBundle {
    identity: NormalRuntimeIdentity,
    base: ContentManifest,
    opening: ContentManifest,
    encounter: EncounterSliceManifest,
}

impl ValidatedNormalContentBundle {
    /// Parse and fully revalidate a bundle from explicit bytes supplied by
    /// the host (compiled-in payload, browser pack or memory buffer).
    ///
    /// No filesystem, environment or network access is performed.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NormalRuntimeError> {
        validate_bundle_bytes(bytes)?;
        let text =
            std::str::from_utf8(bytes).map_err(|error| NormalRuntimeError::BytesInvalid {
                detail: format!("bundle is not UTF-8: {error}"),
            })?;
        let value = parse_strict_json(text)?;
        Self::from_json_value(&value)
    }

    /// Parse and fully revalidate a bundle from explicit text bytes.
    pub fn from_text(text: &str) -> Result<Self, NormalRuntimeError> {
        Self::from_bytes(text.as_bytes())
    }

    /// Parse and revalidate a bundle from an existing typed `InputBytes`
    /// holder (the existing provider byte type) without copying bytes.
    pub fn from_input_bytes(bytes: &InputBytes) -> Result<Self, NormalRuntimeError> {
        Self::from_bytes(bytes.as_slice())
    }

    fn from_json_value(value: &Value) -> Result<Self, NormalRuntimeError> {
        let root = expect_object(value, "normal runtime bundle")?;
        check_exact_keys(root, BUNDLE_KEYS, BUNDLE_KEYS, "normal runtime bundle")?;
        let schema = expect_string(
            require_field(root, "schema", "normal runtime bundle")?,
            "normal runtime bundle.schema",
        )?;
        if schema != NORMAL_RUNTIME_SCHEMA {
            return Err(NormalRuntimeError::SchemaUnsupported {
                expected: NORMAL_RUNTIME_SCHEMA,
                found: schema.to_owned(),
            });
        }
        let identity = parse_identity(require_field(root, "identity", "normal runtime bundle")?)?;
        let manifests = expect_object(
            require_field(root, "manifests", "normal runtime bundle")?,
            "normal runtime bundle.manifests",
        )?;
        check_exact_keys(
            manifests,
            MANIFEST_KEYS,
            MANIFEST_KEYS,
            "normal runtime bundle.manifests",
        )?;
        let base = parse_content_manifest(
            require_field(manifests, "base", "normal runtime bundle.manifests")?,
            "base",
        )?;
        let opening = parse_content_manifest(
            require_field(manifests, "opening", "normal runtime bundle.manifests")?,
            "opening",
        )?;
        let encounter = parse_encounter_manifest(require_field(
            manifests,
            "encounter",
            "normal runtime bundle.manifests",
        )?)?;
        verify_content_part(&identity.reference, &identity.base, &base, "base")?;
        verify_content_part(&identity.reference, &identity.opening, &opening, "opening")?;
        verify_encounter_part(&identity.reference, &identity.encounter, &encounter)?;
        Ok(Self {
            identity,
            base,
            opening,
            encounter,
        })
    }

    /// Declared and verified reference/part identity of this bundle.
    pub fn identity(&self) -> &NormalRuntimeIdentity {
        &self.identity
    }

    /// Verified reference pin shared by all embedded manifests.
    pub fn reference(&self) -> &ReferencePin {
        &self.identity.reference
    }

    /// Verified four-record Sorceress base manifest (attributes, level-1
    /// life, first-hand shape and initial learned-skill count).
    pub fn base_manifest(&self) -> &ContentManifest {
        &self.base
    }

    /// Verified two-record Sorceress opening manifest (initial mana rule and
    /// the three basic normal opening skills). Pass to
    /// `SkillRules::from_manifest`.
    pub fn opening_manifest(&self) -> &ContentManifest {
        &self.opening
    }

    /// Verified typed Sorceress opening content borrowed from the opening
    /// manifest.
    pub fn sorceress_opening(&self) -> Result<SorceressOpeningContent<'_>, ContentError> {
        self.opening.sorceress_opening()
    }

    /// Verified encounter slice manifest with the two Normal opening actors
    /// (`fallen1`, `zombie1`), timings, stats and provenance.
    pub fn encounter_manifest(&self) -> &EncounterSliceManifest {
        &self.encounter
    }

    /// The single verified encounter record. The constructor guarantees the
    /// manifest contains exactly this record.
    pub fn encounter_record(&self) -> &EncounterRecord {
        &self.encounter.records()[0]
    }

    /// Verified typed opening encounter data (hero profile, both monster rows
    /// and the explicit unsupported-mechanism list).
    pub fn encounter_data(&self) -> &NormalOpeningEncounterData {
        self.encounter_record().data()
    }
}

/// Raw compiled-in fixture bytes (for host packaging and deterministic byte
/// checks). Prefer [`normal_static_content`] to obtain parsed manifests.
pub fn normal_runtime_bytes() -> &'static [u8] {
    NORMAL_RUNTIME_FIXTURE_TEXT.as_bytes()
}

/// SHA-256 of the compiled-in fixture bytes.
pub fn normal_runtime_bytes_sha256() -> String {
    sha256_hex(normal_runtime_bytes())
}

/// Parse and revalidate the compiled-in `normal-runtime/v1` fixture.
///
/// This is the default no-filesystem, no-environment constructor. Call it
/// once at host start-up and keep the returned bundle.
pub fn normal_static_content() -> Result<ValidatedNormalContentBundle, NormalRuntimeError> {
    ValidatedNormalContentBundle::from_bytes(normal_runtime_bytes())
}

fn validate_bundle_bytes(bytes: &[u8]) -> Result<(), NormalRuntimeError> {
    if bytes.len() > MAX_NORMAL_RUNTIME_BYTES {
        return Err(NormalRuntimeError::BytesInvalid {
            detail: format!(
                "bundle is {} bytes, above the {MAX_NORMAL_RUNTIME_BYTES}-byte limit",
                bytes.len()
            ),
        });
    }
    if bytes.contains(&0) {
        return Err(NormalRuntimeError::BytesInvalid {
            detail: "bundle contains NUL bytes; binary payloads are not permitted".to_owned(),
        });
    }
    Ok(())
}

fn expect_object<'a>(
    value: &'a Value,
    path: &str,
) -> Result<&'a Map<String, Value>, NormalRuntimeError> {
    value.as_object().ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: "must be a JSON object".to_owned(),
        })
    })
}

fn require_field<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value, NormalRuntimeError> {
    object.get(key).ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::MissingContent {
            detail: format!("{path}.{key} is required"),
        })
    })
}

fn expect_string<'a>(value: &'a Value, path: &str) -> Result<&'a str, NormalRuntimeError> {
    value.as_str().ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: "must be a string".to_owned(),
        })
    })
}

fn check_exact_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    required: &[&str],
    path: &str,
) -> Result<(), NormalRuntimeError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(NormalRuntimeError::Content(ContentError::UnknownField {
                path: path.to_owned(),
                field: key.clone(),
            }));
        }
    }
    for key in required {
        if !object.contains_key(*key) {
            return Err(NormalRuntimeError::Content(ContentError::MissingContent {
                detail: format!("{path}.{key} is required"),
            }));
        }
    }
    Ok(())
}

fn expect_count(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<usize, NormalRuntimeError> {
    let value = require_field(object, key, path)?;
    let count = value.as_u64().and_then(|raw| usize::try_from(raw).ok());
    count.ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::FieldInvalid {
            path: format!("{path}.{key}"),
            detail: "must be a non-negative integer".to_owned(),
        })
    })
}

fn parse_identity(value: &Value) -> Result<NormalRuntimeIdentity, NormalRuntimeError> {
    let path = "normal runtime identity";
    let object = expect_object(value, path)?;
    check_exact_keys(object, IDENTITY_KEYS, IDENTITY_KEYS, path)?;
    let reference = parse_pinned_reference(require_field(object, "reference", path)?)?;
    let parts_path = format!("{path}.parts");
    let parts = expect_object(require_field(object, "parts", path)?, &parts_path)?;
    check_exact_keys(parts, MANIFEST_KEYS, MANIFEST_KEYS, &parts_path)?;
    let base = parse_part_identity(
        require_field(parts, "base", &parts_path)?,
        "base",
        "normal runtime identity.parts.base",
        &NORMAL_RUNTIME_BASE_RECORD_IDS,
        &NORMAL_RUNTIME_BASE_RECORD_TYPES,
    )?;
    let opening = parse_part_identity(
        require_field(parts, "opening", &parts_path)?,
        "opening",
        "normal runtime identity.parts.opening",
        &NORMAL_RUNTIME_OPENING_RECORD_IDS,
        &NORMAL_RUNTIME_OPENING_RECORD_TYPES,
    )?;
    let encounter = parse_encounter_identity(require_field(parts, "encounter", &parts_path)?)?;
    Ok(NormalRuntimeIdentity {
        reference,
        base,
        opening,
        encounter,
    })
}

fn parse_pinned_reference(value: &Value) -> Result<ReferencePin, NormalRuntimeError> {
    let path = "normal runtime identity.reference";
    let object = expect_object(value, path)?;
    check_exact_keys(object, REFERENCE_KEYS, REFERENCE_KEYS, path)?;
    let pinned = ReferencePin::pinned();
    let expected_fields = [
        ("product", pinned.product()),
        ("build", pinned.build()),
        ("commit", pinned.commit()),
        ("kit_id", pinned.kit_id()),
        ("kit_sha256", pinned.kit_sha256()),
    ];
    for (key, expected) in expected_fields {
        let actual = expect_string(require_field(object, key, path)?, &format!("{path}.{key}"))?;
        if actual != expected {
            return Err(NormalRuntimeError::BuildPinMismatch {
                detail: format!("{path}.{key} is {actual:?}, expected pinned {expected:?}"),
            });
        }
    }
    Ok(pinned)
}

fn parse_part_identity(
    value: &Value,
    part: &'static str,
    path: &str,
    expected_ids: &[&str],
    expected_types: &[RecordType],
) -> Result<NormalRuntimePartIdentity, NormalRuntimeError> {
    let object = expect_object(value, path)?;
    check_exact_keys(object, PART_KEYS, PART_KEYS, path)?;
    let content_hash = Sha256Hex::parse_at(
        expect_string(
            require_field(object, "content_hash", path)?,
            &format!("{path}.content_hash"),
        )?,
        &format!("{path}.content_hash"),
    )?;
    let record_count = expect_count(object, "record_count", path)?;
    let source_count = expect_count(object, "source_count", path)?;
    let records = parse_record_identities(
        require_field(object, "records", path)?,
        &format!("{path}.records"),
        expected_ids,
        expected_types,
    )?;
    if record_count != records.len() {
        return Err(NormalRuntimeError::IdentityMismatch {
            part,
            detail: format!(
                "{path}.record_count is {record_count}, but {} records are declared",
                records.len()
            ),
        });
    }
    Ok(NormalRuntimePartIdentity {
        content_hash,
        record_count,
        source_count,
        records,
    })
}

fn parse_encounter_identity(
    value: &Value,
) -> Result<NormalRuntimeEncounterIdentity, NormalRuntimeError> {
    let path = "normal runtime identity.parts.encounter";
    let object = expect_object(value, path)?;
    check_exact_keys(object, ENCOUNTER_PART_KEYS, ENCOUNTER_PART_KEYS, path)?;
    let part = parse_encounter_part_fields(object, path)?;
    let scope = expect_string(
        require_field(object, "scope", path)?,
        &format!("{path}.scope"),
    )?;
    let class_id = expect_string(
        require_field(object, "class_id", path)?,
        &format!("{path}.class_id"),
    )?;
    let monster_keys_value = require_field(object, "monster_keys", path)?;
    let monster_keys_array = monster_keys_value.as_array().ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::FieldInvalid {
            path: format!("{path}.monster_keys"),
            detail: "must be an array".to_owned(),
        })
    })?;
    let mut monster_keys = Vec::with_capacity(monster_keys_array.len());
    for (index, item) in monster_keys_array.iter().enumerate() {
        monster_keys
            .push(expect_string(item, &format!("{path}.monster_keys[{index}]"))?.to_owned());
    }
    if scope != ENCOUNTER_SCOPE
        || class_id != ENCOUNTER_CLASS_ID
        || monster_keys != NORMAL_RUNTIME_MONSTER_KEYS
    {
        return Err(NormalRuntimeError::SliceUnsupported {
            detail: format!(
                "{path} must declare scope {ENCOUNTER_SCOPE:?}, class_id {ENCOUNTER_CLASS_ID:?} and monster keys {NORMAL_RUNTIME_MONSTER_KEYS:?}"
            ),
        });
    }
    Ok(NormalRuntimeEncounterIdentity {
        part,
        scope: scope.to_owned(),
        class_id: class_id.to_owned(),
        monster_keys,
    })
}

fn parse_encounter_part_fields(
    object: &Map<String, Value>,
    path: &str,
) -> Result<NormalRuntimePartIdentity, NormalRuntimeError> {
    let content_hash = Sha256Hex::parse_at(
        expect_string(
            require_field(object, "content_hash", path)?,
            &format!("{path}.content_hash"),
        )?,
        &format!("{path}.content_hash"),
    )?;
    let record_count = expect_count(object, "record_count", path)?;
    let source_count = expect_count(object, "source_count", path)?;
    let records_value = require_field(object, "records", path)?;
    let records_array = records_value.as_array().ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::FieldInvalid {
            path: format!("{path}.records"),
            detail: "must be an array".to_owned(),
        })
    })?;
    if records_array.len() != 1 || record_count != 1 {
        return Err(NormalRuntimeError::IdentityMismatch {
            part: "encounter",
            detail: format!("{path}.records must declare exactly one encounter record"),
        });
    }
    let item_path = format!("{path}.records[0]");
    let item = expect_object(&records_array[0], &item_path)?;
    check_exact_keys(item, PART_RECORD_KEYS, PART_RECORD_KEYS, &item_path)?;
    let id = RecordId::parse(expect_string(
        require_field(item, "id", &item_path)?,
        &format!("{item_path}.id"),
    )?)?;
    let type_raw = expect_string(
        require_field(item, "type", &item_path)?,
        &format!("{item_path}.type"),
    )?;
    let record_hash = Sha256Hex::parse_at(
        expect_string(
            require_field(item, "record_hash", &item_path)?,
            &format!("{item_path}.record_hash"),
        )?,
        &format!("{item_path}.record_hash"),
    )?;
    if id.as_str() != ENCOUNTER_RECORD_ID || type_raw != ENCOUNTER_RECORD_TYPE {
        return Err(NormalRuntimeError::SliceUnsupported {
            detail: format!(
                "{item_path} must declare id {ENCOUNTER_RECORD_ID:?} and type {ENCOUNTER_RECORD_TYPE:?}"
            ),
        });
    }
    Ok(NormalRuntimePartIdentity {
        content_hash,
        record_count,
        source_count,
        records: vec![NormalRuntimeRecordIdentity {
            id,
            record_type: type_raw.to_owned(),
            record_hash,
        }],
    })
}

fn parse_record_identities(
    value: &Value,
    path: &str,
    expected_ids: &[&str],
    expected_types: &[RecordType],
) -> Result<Vec<NormalRuntimeRecordIdentity>, NormalRuntimeError> {
    let array = value.as_array().ok_or_else(|| {
        NormalRuntimeError::Content(ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: "must be an array".to_owned(),
        })
    })?;
    if array.len() != expected_ids.len() {
        return Err(NormalRuntimeError::SliceUnsupported {
            detail: format!(
                "{path} must declare exactly {} records {expected_ids:?}, found {}",
                expected_ids.len(),
                array.len()
            ),
        });
    }
    let mut records = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let item_path = format!("{path}[{index}]");
        let object = expect_object(item, &item_path)?;
        check_exact_keys(object, PART_RECORD_KEYS, PART_RECORD_KEYS, &item_path)?;
        let id = RecordId::parse(expect_string(
            require_field(object, "id", &item_path)?,
            &format!("{item_path}.id"),
        )?)?;
        let type_raw = expect_string(
            require_field(object, "type", &item_path)?,
            &format!("{item_path}.type"),
        )?;
        let record_type = RecordType::parse(type_raw).ok_or_else(|| {
            NormalRuntimeError::Content(ContentError::RecordTypeUnsupported {
                record_type: type_raw.to_owned(),
            })
        })?;
        let record_hash = Sha256Hex::parse_at(
            expect_string(
                require_field(object, "record_hash", &item_path)?,
                &format!("{item_path}.record_hash"),
            )?,
            &format!("{item_path}.record_hash"),
        )?;
        if id.as_str() != expected_ids[index] || record_type != expected_types[index] {
            return Err(NormalRuntimeError::SliceUnsupported {
                detail: format!(
                    "{item_path} is {} ({}) but the Normal Sorceress opening slice requires {} ({})",
                    id.as_str(),
                    record_type.as_str(),
                    expected_ids[index],
                    expected_types[index].as_str()
                ),
            });
        }
        records.push(NormalRuntimeRecordIdentity {
            id,
            record_type: record_type.as_str().to_owned(),
            record_hash,
        });
    }
    Ok(records)
}

fn value_to_json_text(value: &Value, path: &str) -> Result<String, NormalRuntimeError> {
    serde_json::to_string(value).map_err(|error| {
        NormalRuntimeError::Content(ContentError::Json {
            detail: format!("{path}: {error}"),
        })
    })
}

fn parse_content_manifest(
    value: &Value,
    part: &'static str,
) -> Result<ContentManifest, NormalRuntimeError> {
    let text = value_to_json_text(value, &format!("normal runtime manifests.{part}"))?;
    ContentManifest::parse_json(&text).map_err(NormalRuntimeError::Content)
}

fn parse_encounter_manifest(value: &Value) -> Result<EncounterSliceManifest, NormalRuntimeError> {
    let text = value_to_json_text(value, "normal runtime manifests.encounter")?;
    EncounterSliceManifest::parse_json(&text).map_err(NormalRuntimeError::Content)
}

fn verify_content_part(
    reference: &ReferencePin,
    identity: &NormalRuntimePartIdentity,
    manifest: &ContentManifest,
    part: &'static str,
) -> Result<(), NormalRuntimeError> {
    if manifest.reference() != reference {
        return Err(NormalRuntimeError::BuildPinMismatch {
            detail: format!("{part} manifest reference pin disagrees with the bundle identity"),
        });
    }
    let expected_ids: &[&str] = match part {
        "base" => &NORMAL_RUNTIME_BASE_RECORD_IDS,
        "opening" => &NORMAL_RUNTIME_OPENING_RECORD_IDS,
        _ => unreachable!("only base and opening content manifests are verified here"),
    };
    let expected_types: &[RecordType] = match part {
        "base" => &NORMAL_RUNTIME_BASE_RECORD_TYPES,
        "opening" => &NORMAL_RUNTIME_OPENING_RECORD_TYPES,
        _ => unreachable!("only base and opening content manifests are verified here"),
    };
    if manifest.records().len() != expected_ids.len() {
        return Err(NormalRuntimeError::SliceUnsupported {
            detail: format!(
                "{part} manifest must contain exactly {} records {expected_ids:?}, found {}",
                expected_ids.len(),
                manifest.records().len()
            ),
        });
    }
    for (index, record) in manifest.records().iter().enumerate() {
        if record.id().as_str() != expected_ids[index]
            || record.record_type() != expected_types[index]
        {
            return Err(NormalRuntimeError::SliceUnsupported {
                detail: format!(
                    "{part} manifest record {index} is {} ({}) but the Normal Sorceress opening slice requires {} ({})",
                    record.id().as_str(),
                    record.record_type().as_str(),
                    expected_ids[index],
                    expected_types[index].as_str()
                ),
            });
        }
    }
    if manifest.content_hash() != &identity.content_hash {
        return Err(NormalRuntimeError::HashMismatch {
            part,
            field: "content_hash".to_owned(),
            expected: identity.content_hash.to_string(),
            actual: manifest.content_hash().to_string(),
        });
    }
    let records: Vec<&d2s_content::records::ContentRecord> = manifest.records().iter().collect();
    verify_part_counts_and_records(
        part,
        identity,
        manifest.records().len(),
        manifest.sources().len(),
        &records,
    )
}

fn verify_encounter_part(
    reference: &ReferencePin,
    identity: &NormalRuntimeEncounterIdentity,
    manifest: &EncounterSliceManifest,
) -> Result<(), NormalRuntimeError> {
    if manifest.reference() != reference {
        return Err(NormalRuntimeError::BuildPinMismatch {
            detail: "encounter manifest reference pin disagrees with the bundle identity"
                .to_owned(),
        });
    }
    if manifest.content_hash() != identity.content_hash() {
        return Err(NormalRuntimeError::HashMismatch {
            part: "encounter",
            field: "content_hash".to_owned(),
            expected: identity.content_hash().to_string(),
            actual: manifest.content_hash().to_string(),
        });
    }
    if manifest.records().len() != 1 {
        return Err(NormalRuntimeError::SliceUnsupported {
            detail: format!(
                "encounter manifest must contain exactly one record, found {}",
                manifest.records().len()
            ),
        });
    }
    let record = &manifest.records()[0];
    let record_identity = &identity.records()[0];
    if record.id() != record_identity.id()
        || record.record_type() != ENCOUNTER_RECORD_TYPE
        || record_identity.record_type() != ENCOUNTER_RECORD_TYPE
    {
        return Err(NormalRuntimeError::SliceUnsupported {
            detail: format!(
                "encounter record must be {} ({ENCOUNTER_RECORD_TYPE:?})",
                record.id()
            ),
        });
    }
    if record.record_hash() != record_identity.record_hash() {
        return Err(NormalRuntimeError::HashMismatch {
            part: "encounter",
            field: format!("record_hash[{}]", record.id()),
            expected: record_identity.record_hash().to_string(),
            actual: record.record_hash().to_string(),
        });
    }
    if manifest.sources().len() != identity.source_count() {
        return Err(NormalRuntimeError::IdentityMismatch {
            part: "encounter",
            detail: format!(
                "identity declares {} sources, manifest has {}",
                identity.source_count(),
                manifest.sources().len()
            ),
        });
    }
    let data = record.data();
    let monster_keys: Vec<&str> = data
        .monsters
        .iter()
        .map(|row| row.logical_key.as_str())
        .collect();
    if data.scope != identity.scope()
        || data.class_id.as_str() != identity.class_id()
        || monster_keys != NORMAL_RUNTIME_MONSTER_KEYS
        || identity.monster_keys() != NORMAL_RUNTIME_MONSTER_KEYS
    {
        return Err(NormalRuntimeError::IdentityMismatch {
            part: "encounter",
            detail: format!(
                "encounter data must declare scope {ENCOUNTER_SCOPE:?}, class_id {ENCOUNTER_CLASS_ID:?} and actors {NORMAL_RUNTIME_MONSTER_KEYS:?}"
            ),
        });
    }
    Ok(())
}

fn verify_part_counts_and_records(
    part: &'static str,
    identity: &NormalRuntimePartIdentity,
    record_count: usize,
    source_count: usize,
    records: &[&d2s_content::records::ContentRecord],
) -> Result<(), NormalRuntimeError> {
    if identity.record_count != record_count {
        return Err(NormalRuntimeError::IdentityMismatch {
            part,
            detail: format!(
                "identity declares {} records, manifest has {record_count}",
                identity.record_count
            ),
        });
    }
    if identity.source_count != source_count {
        return Err(NormalRuntimeError::IdentityMismatch {
            part,
            detail: format!(
                "identity declares {} sources, manifest has {source_count}",
                identity.source_count
            ),
        });
    }
    for (index, (declared, record)) in identity.records.iter().zip(records.iter()).enumerate() {
        if declared.id != *record.id() || declared.record_type != record.record_type().as_str() {
            return Err(NormalRuntimeError::IdentityMismatch {
                part,
                detail: format!(
                    "identity record {index} is {} ({}) but manifest has {} ({})",
                    declared.id,
                    declared.record_type,
                    record.id(),
                    record.record_type().as_str()
                ),
            });
        }
        if &declared.record_hash != record.record_hash() {
            return Err(NormalRuntimeError::HashMismatch {
                part,
                field: format!("record_hash[{}]", record.id()),
                expected: declared.record_hash.to_string(),
                actual: record.record_hash().to_string(),
            });
        }
    }
    Ok(())
}
