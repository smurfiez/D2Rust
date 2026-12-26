//! Renderer-independent typed content foundation for Gate 1.
//!
//! This crate owns the build-pinned, portable typed content manifest, the
//! narrow Gate 0 input/record validator and a bounded native evidence
//! importer for the four accepted records. It contains only
//! numeric/statistical typed facts and provenance metadata: no media
//! paths/bytes, no renderer or Bevy dependency and no JavaScript-runtime
//! emulation. The importer core is transport-independent (`InputBytes`
//! provided by a host); native filesystem access is isolated behind a
//! separate native-only module.
//!
//! Provenance is explicit:
//! - `ReferencePin` binds the pinned product/build/commit/kit values.
//! - `GameBuild` (`YYYYMMDD.N`) and `AppRelease` (`YYYY.MMDD.N`) stay in
//!   separate namespaces and map explicitly.
//! - `Source` binds each declared relative URI separately from portable
//!   content hashes, while its SHA-256, byte count and build metadata enter
//!   the portable content hash.
//! - `ContentManifest` stores and verifies canonical record/content SHA-256
//!   digests using UTF-16-key-sorted canonical JSON.
//! - Canonical JSON numbers use ECMAScript `Number::toString` formatting
//!   (`ryu-js`), with strict finite-only policy and accurate text parsing
//!   (`serde_json/float_roundtrip`), matching Node/`JSON.stringify` for valid
//!   JSON numbers (fixed notation for `1e-6 <= |v| < 1e21`, exponent outside,
//!   `-0 -> 0`). Non-finite values are rejected, never formatted.
//! - Class-scoped records bind ids to validated class context
//!   (`<class_id>.base_attributes` / `<class_id>.starting_life`) at every
//!   construction and manifest-validation path; class-generic `run.*` records
//!   never carry `class_id`.
//! - Policy scanning mirrors the current Node content tools case-insensitively
//!   (machine-path boundaries, all `file://` occurrences, media/data/base64
//!   tokens and `Library/Application Support`), measures portable URIs in
//!   UTF-16 code units (max 512), and limits text documents to 8 MiB with no
//!   NUL or binary/media signatures. `ContentError::code()` preserves the
//!   specific Node-compatible policy code.
//! - Text entry points (`parse_content_input`, `ContentManifest::parse_json`,
//!   `SourceReport::parse_json`) reject duplicate JSON object keys while
//!   parsing. Pre-built `serde_json::Value` inputs have already collapsed
//!   duplicates; `from_json_value` validators cannot restore that provenance
//!   but still enforce exact fields, policy, provenance, class binding and
//!   hashes.
//! - Missing, unverified and provenance-mismatched content fail explicitly
//!   (`ContentError::MissingContent`, `ContentError::UnverifiedContent`,
//!   `ContentError::ProvenanceMismatch`) with no fabricated fallback.

extern crate self as d2s_content;

pub mod canonical;
pub mod encounter;
pub mod error;
pub mod importer;
pub mod input;
pub mod manifest;
#[cfg(not(target_arch = "wasm32"))]
pub mod native_fs;
pub mod normal_runtime;
pub mod pin;
pub mod policy;
pub mod records;
pub mod sorceress;
pub mod types;
pub(crate) mod wiki;

#[cfg(test)]
mod tests;

pub use canonical::{
    canonical_json, compare_utf16, format_finite_json_number, hash_canonical, parse_strict_json,
    sha256_hex,
};
pub use error::ContentError;
pub use importer::{
    ImportOptions, ImportedContent, InputBytes, InputBytesProvider, MemoryInputProvider,
    import_content_text,
};
pub use input::{
    ContentInput, INPUT_SCHEMA, InputMode, SourceSpec, content_input_from_value,
    parse_content_input,
};
pub use manifest::{
    CONTENT_SCHEMA, ContentManifest, SOURCE_REPORT_SCHEMA, Source, SourceKind, SourceReport,
    compute_content_hash,
};
#[cfg(not(target_arch = "wasm32"))]
pub use native_fs::{
    CLI_USAGE, CliFailure, CliOptions, CliOutcome, NativeFsProvider, ensure_output_parent,
    parse_cli_args, read_input_spec_file, read_input_spec_text, resolve_artifact_output_path,
    run_native_cli, write_canonical_output,
};
pub use pin::{
    AppRelease, BuildNamespace, GameBuild, REFERENCE_APP_RELEASE, REFERENCE_BUILD,
    REFERENCE_COMMIT, REFERENCE_KIT_ID, REFERENCE_KIT_SHA256, REFERENCE_PRODUCT, ReferencePin,
    SourceBuild, app_release_to_game_build, game_build_to_app_release,
};
pub use policy::{
    FORBIDDEN_MEDIA_EXTENSIONS, MAX_PORTABLE_URI_UTF16_UNITS, MAX_SOURCE_BYTES,
    PortableRelativeUri, decode_text_source,
};
pub use records::{
    ContentRecord, Extractor, RecordData, RecordFact, RecordSpec, RecordType, compute_record_hash,
};
pub use sorceress::{
    CLASS_MANA_RECORD_SUFFIX, CLASS_OPENING_SKILLS_RECORD_SUFFIX, CastRng, ChargedBoltRng,
    ClassManaData, CollisionRule, DecimalEvidence, ManaGlobeBehavior, OpeningSkillData,
    OpeningSkillId, OpeningSkillsData, SORCERESS_CLASS_ID, SimulationStream, SkillTree,
    SorceressOpeningContent, SourcedDecimal, TARGET_RANGE_UNITS, TargetRangeComparison,
};
pub use types::{
    ClassId, MAX_SAFE_INTEGER, RecordId, Sha256Hex, SourceId, is_valid_class_id,
    is_valid_record_id, is_valid_source_id,
};

/// Crate schema generation: Gate 1 typed content foundation.
pub const SCHEMA_VERSION: u32 = 1;
