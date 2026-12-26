//! Bounded native evidence importer for the four accepted Gate 0 records.
//!
//! The importer consumes an explicit `d2rust.content-input/1` text spec,
//! obtains raw source bytes through a host-provided [`InputBytesProvider`]
//! (native filesystem implementation lives separately in `native_fs`), and
//! verifies each source's declared byte length, SHA-256 and embedded build
//! stamp before extracting typed records. It never reads files itself and it
//! never executes JavaScript or spawns a subprocess.
//!
//! Supported output is limited to the four accepted record types:
//! `class.base_attributes`, `class.starting_life`, `run.first_hand` and
//! `run.initial_skills`. Everything else fails explicitly.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use crate::canonical::{parse_strict_json, sha256_hex};
use crate::error::ContentError;
use crate::input::{ContentInput, InputMode, SourceSpec, parse_content_input};
use crate::manifest::{ContentManifest, Source, SourceKind, SourceReport};
use crate::pin::{
    AppRelease, BuildNamespace, REFERENCE_APP_RELEASE, REFERENCE_BUILD, REFERENCE_COMMIT,
    SourceBuild,
};
use crate::policy::{MAX_SOURCE_BYTES, decode_text_source};
use crate::records::{Extractor, RecordData, RecordFact, RecordSpec};
use crate::types::{ClassId, MAX_SAFE_INTEGER, SourceId};
use crate::wiki::{BuildPin, extract_build_pin, normalize_text, parse_section_tables};

fn importer_error(code: &'static str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code,
        detail: detail.into(),
    }
}

/// Immutable raw source bytes supplied by a host or reader adapter.
///
/// Bytes are stored behind an `Arc` so a loader cache can reuse the same
/// allocation without copying or re-reading a file for another source entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputBytes {
    bytes: Arc<[u8]>,
}

impl InputBytes {
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self {
            bytes: Arc::from(bytes),
        }
    }

    pub fn from_slice(bytes: &[u8]) -> Self {
        Self {
            bytes: Arc::from(bytes.to_vec()),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl From<Vec<u8>> for InputBytes {
    fn from(value: Vec<u8>) -> Self {
        Self::from_vec(value)
    }
}

impl From<&[u8]> for InputBytes {
    fn from(value: &[u8]) -> Self {
        Self::from_slice(value)
    }
}

impl AsRef<[u8]> for InputBytes {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

/// Host-provided raw byte reader for declared portable source descriptors.
///
/// The trait receives the validated [`SourceSpec`] (portable relative URI,
/// kind, id, declared hash/bytes) so a native implementation can resolve the
/// URI under an explicitly selected canonical root with realpath containment,
/// while a WASM host can supply in-memory bytes keyed by portable URI. The
/// core importer always re-validates size, hash, UTF-8/policy and build
/// provenance; a provider cannot bypass extraction policy.
pub trait InputBytesProvider {
    fn read_input_bytes(&self, source: &SourceSpec) -> Result<InputBytes, ContentError>;
}

/// Host-provided in-memory bytes keyed by `(source kind, portable URI)`.
///
/// Useful for tests and later async/WASM hosts; the core importer still
/// validates the declared source bytes and metadata.
#[derive(Default)]
pub struct MemoryInputProvider {
    entries: BTreeMap<(SourceKind, String), InputBytes>,
    reads: std::cell::Cell<usize>,
}

impl MemoryInputProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(
        &mut self,
        kind: SourceKind,
        uri: &str,
        bytes: impl Into<InputBytes>,
    ) -> &mut Self {
        self.entries.insert((kind, uri.to_owned()), bytes.into());
        self
    }

    pub fn insert_wiki_html(&mut self, uri: &str, bytes: impl Into<InputBytes>) -> &mut Self {
        self.insert(SourceKind::WikiHtml, uri, bytes)
    }

    pub fn insert_stock_table(&mut self, uri: &str, bytes: impl Into<InputBytes>) -> &mut Self {
        self.insert(SourceKind::StockTable, uri, bytes)
    }

    pub fn read_count(&self) -> usize {
        self.reads.get()
    }
}

impl InputBytesProvider for MemoryInputProvider {
    fn read_input_bytes(&self, source: &SourceSpec) -> Result<InputBytes, ContentError> {
        let key = (source.kind(), source.uri().as_str().to_owned());
        match self.entries.get(&key) {
            Some(bytes) => {
                self.reads.set(self.reads.get() + 1);
                Ok(bytes.clone())
            }
            None => Err(importer_error(
                "SOURCE_NOT_FOUND",
                format!(
                    "source {} does not exist in the provided input map: {}",
                    source.id(),
                    source.uri()
                ),
            )),
        }
    }
}

/// Explicit CLI/library build-match override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportOptions {
    /// Refuse any non-build-identical source (like `--require-build-match`).
    pub require_build_match: bool,
}

/// Validated import product: normalized content or an explicit source report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportedContent {
    Content(ContentManifest),
    SourceReport(SourceReport),
}

impl ImportedContent {
    /// Canonical output JSON plus the trailing newline used by output files.
    pub fn to_canonical_json_line(&self) -> Result<String, ContentError> {
        match self {
            Self::Content(manifest) => manifest.to_canonical_json_line(),
            Self::SourceReport(report) => report.to_canonical_json_line(),
        }
    }

    /// Short CLI summary line matching the Node content-import tool.
    pub fn summary(&self) -> String {
        match self {
            Self::Content(manifest) => format!(
                "records={} content_hash={}",
                manifest.records().len(),
                manifest.content_hash()
            ),
            Self::SourceReport(report) => format!(
                "sources={} any_build_mismatch={}",
                report.sources().len(),
                report.any_build_mismatch()
            ),
        }
    }

    pub fn content_manifest(&self) -> Option<&ContentManifest> {
        match self {
            Self::Content(manifest) => Some(manifest),
            Self::SourceReport(_) => None,
        }
    }

    pub fn source_report(&self) -> Option<&SourceReport> {
        match self {
            Self::Content(_) => None,
            Self::SourceReport(report) => Some(report),
        }
    }
}

struct LoadedSource {
    source: Source,
    html: Option<String>,
    text: Option<String>,
}

fn format_build_mismatch(source: &Source) -> String {
    let build = source.build();
    let namespace_label = match build.namespace() {
        BuildNamespace::AppRelease => "app release",
        BuildNamespace::GameBuild => "game build",
    };
    let actual_version = match build.version() {
        None => "unknown version".to_owned(),
        Some(version) => format!("{namespace_label} {version}"),
    };
    let mapped = match (build.namespace(), build.game_build()) {
        (BuildNamespace::AppRelease, Some(game_build)) => {
            format!(" (maps to game build {game_build})")
        }
        _ => String::new(),
    };
    let actual_commit = match build.commit() {
        None => "unknown commit".to_owned(),
        Some(commit) => format!("commit {commit}"),
    };
    format!(
        "{:?} ({}) is {actual_version}{mapped} / {actual_commit} (build_match=false)",
        source.id().as_str(),
        source.uri().as_str()
    )
}

fn load_verified_source(
    spec: &SourceSpec,
    index: usize,
    provider: &dyn InputBytesProvider,
) -> Result<LoadedSource, ContentError> {
    let label = format!("sources[{index}] ({})", spec.uri().as_str());
    let bytes = provider.read_input_bytes(spec)?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(importer_error(
            "SOURCE_TOO_LARGE",
            format!(
                "{label}: {} bytes exceeds the {MAX_SOURCE_BYTES}-byte permitted-source limit",
                bytes.len()
            ),
        ));
    }
    let actual_len = bytes.len() as u64;
    if actual_len != spec.bytes() {
        return Err(importer_error(
            "SOURCE_SIZE_MISMATCH",
            format!(
                "{label}: expected {} bytes, read {actual_len}",
                spec.bytes()
            ),
        ));
    }
    let actual_hash = sha256_hex(bytes.as_slice());
    if actual_hash != spec.sha256().as_str() {
        return Err(importer_error(
            "SOURCE_HASH_MISMATCH",
            format!(
                "{label}: expected sha256 {}, computed {actual_hash}",
                spec.sha256()
            ),
        ));
    }
    let text = decode_text_source(bytes.as_slice(), &label)?;
    match spec {
        SourceSpec::WikiHtml { .. } => {
            let build = match extract_build_pin(&text, &label)? {
                BuildPin::Missing => SourceBuild::missing_game_build(),
                BuildPin::Found { build, commit } => SourceBuild::from_game_build(&build, &commit)?,
            };
            let source = spec.bind_verified_source(bytes.as_slice(), build)?;
            let normalized = normalize_text(&text, &label)?;
            Ok(LoadedSource {
                source,
                html: Some(text),
                text: Some(normalized),
            })
        }
        SourceSpec::StockTable { .. } => {
            let value = parse_strict_json(&text).map_err(|error| {
                importer_error(
                    "SOURCE_JSON_INVALID",
                    format!("{label}: desktop-stamp.json is not valid JSON: {error}"),
                )
            })?;
            let object = value.as_object().ok_or_else(|| {
                importer_error(
                    "STAMP_INVALID",
                    format!("{label}: desktop-stamp.json must be a JSON object"),
                )
            })?;
            let app = object
                .get("app")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    importer_error(
                        "STAMP_INVALID",
                        format!(
                            "{label}: desktop-stamp.json must contain a non-empty \"app\" string"
                        ),
                    )
                })?;
            // desktop-stamp.json "app" is an Electron app release
            // (YYYY.MMDD.N), a different namespace from the game build.
            // Map it before comparing; never compare namespaces raw.
            let release = AppRelease::parse(app).map_err(|_| {
                importer_error(
                    "STAMP_INVALID",
                    format!(
                        "{label}: desktop-stamp.json \"app\" {app:?} is not a recognisable app release (expected YYYY.MMDD.N such as {REFERENCE_APP_RELEASE}); refusing to guess build_match"
                    ),
                )
            })?;
            let build = SourceBuild::from_app_release(release.as_str())?;
            let source = spec.bind_verified_source(bytes.as_slice(), build)?;
            Ok(LoadedSource {
                source,
                html: None,
                text: None,
            })
        }
    }
}

fn record_context(error: ContentError, label: &str, record_id: &str) -> ContentError {
    match error {
        ContentError::Unsupported { code, detail } => ContentError::Unsupported {
            code,
            detail: format!("{label} ({record_id}): {detail}"),
        },
        other => other,
    }
}

fn source_label(sources: &[&LoadedSource]) -> String {
    sources
        .iter()
        .map(|source| source.source.id().as_str())
        .collect::<Vec<_>>()
        .join("+")
}

fn source_html<'a>(source: &'a LoadedSource, label: &str) -> Result<&'a str, ContentError> {
    source.html.as_deref().ok_or_else(|| {
        importer_error(
            "SOURCE_NOT_AUTHORITATIVE",
            format!("{label}: expected a hash-verified wiki-html source"),
        )
    })
}

pub(crate) fn find_class_row(
    tables: &[Vec<Vec<String>>],
    header_prefix: &[&str],
    class_id: &str,
    label: &str,
) -> Result<Vec<String>, ContentError> {
    let normalized_header: Vec<String> = header_prefix
        .iter()
        .map(|cell| cell.to_lowercase())
        .collect();
    let mut matches: Option<Vec<&Vec<String>>> = None;
    for rows in tables {
        let Some(header) = rows.first() else {
            continue;
        };
        if header.len() < header_prefix.len() {
            continue;
        }
        let head_ok = normalized_header
            .iter()
            .enumerate()
            .all(|(index, expected)| {
                header
                    .get(index)
                    .is_some_and(|cell| cell.to_lowercase() == *expected)
            });
        if !head_ok {
            continue;
        }
        let found: Vec<&Vec<String>> = rows
            .iter()
            .skip(1)
            .filter(|row| {
                row.first()
                    .is_some_and(|cell| cell.to_lowercase() == class_id)
            })
            .collect();
        if found.is_empty() {
            continue;
        }
        if matches.is_some() {
            return Err(importer_error(
                "EXTRACTOR_ROW_AMBIGUOUS",
                format!("{label}: multiple rows found for {class_id}"),
            ));
        }
        matches = Some(found);
    }
    let Some(matches) = matches else {
        return Err(importer_error(
            "EXTRACTOR_ROW_NOT_FOUND",
            format!("{label}: no class row found for {class_id}"),
        ));
    };
    if matches.len() != 1 {
        return Err(importer_error(
            "EXTRACTOR_ROW_AMBIGUOUS",
            format!(
                "{label}: expected one row for {class_id}, found {}",
                matches.len()
            ),
        ));
    }
    Ok(matches[0].clone())
}

pub(crate) fn parse_integer_cell(value: &str, label: &str) -> Result<u64, ContentError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(importer_error(
            "EXTRACTOR_VALUE_NOT_INTEGER",
            format!("{label} is not an integer: {value:?}"),
        ));
    }
    let parsed: Option<u128> = value.parse().ok();
    match parsed {
        Some(number) if number <= u128::from(MAX_SAFE_INTEGER) => Ok(number as u64),
        _ => Err(importer_error(
            "EXTRACTOR_VALUE_OUT_OF_RANGE",
            format!("{label} is out of range"),
        )),
    }
}

fn extract_class_attributes(
    spec: &RecordSpec,
    sources: &[&LoadedSource],
) -> Result<RecordData, ContentError> {
    let class_id: ClassId = spec.class_id().cloned().ok_or_else(|| {
        importer_error(
            "EXTRACTOR_ARGS_INVALID",
            "class-scoped extractor requires args.class_id",
        )
    })?;
    let source = sources.first().ok_or_else(|| {
        importer_error("RECORD_SOURCES_INVALID", "missing class attribute source")
    })?;
    let label = source.source.id().as_str();
    let html = source_html(source, label)?;
    let tables = parse_section_tables(html, "classes", label)?;
    let row = find_class_row(
        &tables,
        &["Class", "Strength", "Dexterity", "Vitality", "Energy"],
        class_id.as_str(),
        label,
    )?;
    if row.len() < 5 {
        return Err(importer_error(
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            format!("{label}: attribute row has {} cells", row.len()),
        ));
    }
    let strength = parse_integer_cell(&row[1], &format!("{label}: strength"))?;
    let dexterity = parse_integer_cell(&row[2], &format!("{label}: dexterity"))?;
    let vitality = parse_integer_cell(&row[3], &format!("{label}: vitality"))?;
    let energy = parse_integer_cell(&row[4], &format!("{label}: energy"))?;
    Ok(RecordData::ClassBaseAttributes {
        class_id,
        strength,
        dexterity,
        vitality,
        energy,
    })
}

fn extract_class_starting_life(
    spec: &RecordSpec,
    sources: &[&LoadedSource],
) -> Result<RecordData, ContentError> {
    let class_id: ClassId = spec.class_id().cloned().ok_or_else(|| {
        importer_error(
            "EXTRACTOR_ARGS_INVALID",
            "class-scoped extractor requires args.class_id",
        )
    })?;
    let source = sources
        .first()
        .ok_or_else(|| importer_error("RECORD_SOURCES_INVALID", "missing starting life source"))?;
    let label = source.source.id().as_str();
    let html = source_html(source, label)?;
    let tables = parse_section_tables(html, "classes", label)?;
    let row = find_class_row(
        &tables,
        &["Class", "Life at level 1"],
        class_id.as_str(),
        label,
    )?;
    if row.len() < 2 {
        return Err(importer_error(
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            format!("{label}: life row has {} cells", row.len()),
        ));
    }
    let max_life = parse_integer_cell(&row[1], &format!("{label}: life at level 1"))?;
    Ok(RecordData::ClassStartingLife { class_id, max_life })
}

fn combined_text(sources: &[&LoadedSource], label: &str) -> Result<String, ContentError> {
    let mut texts = Vec::with_capacity(sources.len());
    for source in sources {
        let text = source.text.as_deref().ok_or_else(|| {
            importer_error(
                "SOURCE_NOT_AUTHORITATIVE",
                format!("{label}: expected a hash-verified wiki-html source"),
            )
        })?;
        texts.push(text);
    }
    Ok(texts.join(" \u{0001} "))
}

pub(crate) fn require_unique_sentence(
    text: &str,
    needle: &str,
    label: &str,
    description: &str,
) -> Result<(), ContentError> {
    let matches = text.match_indices(needle).count();
    if matches == 0 {
        return Err(importer_error(
            "EXTRACTOR_CLAIM_NOT_FOUND",
            format!("{label}: expected evidence sentence not found: {description}"),
        ));
    }
    if matches > 1 {
        return Err(importer_error(
            "EXTRACTOR_CLAIM_AMBIGUOUS",
            format!("{label}: expected evidence sentence found {matches} times: {description}"),
        ));
    }
    Ok(())
}

fn parse_tree_phrase(after_class: &str) -> Option<(String, usize)> {
    let mut offset = 0usize;
    let apostrophe = after_class.chars().next()?;
    if apostrophe != '’' && apostrophe != '\'' {
        return None;
    }
    offset += apostrophe.len_utf8();
    if !after_class[offset..].starts_with('s') {
        return None;
    }
    offset += 1;
    if !after_class[offset..].starts_with(' ') {
        return None;
    }
    offset += 1;
    let rest = &after_class[offset..];
    if rest.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let mut digits_end = 0;
        while digits_end < rest.len() && rest.as_bytes()[digits_end].is_ascii_digit() {
            digits_end += 1;
        }
        let token = &rest[..digits_end];
        if !rest[digits_end..].starts_with(" trees") {
            return None;
        }
        return Some((token.to_owned(), offset + digits_end + " trees".len()));
    }
    for word in [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ] {
        if let Some(tail) = rest.strip_prefix(word)
            && tail.starts_with(" trees")
        {
            return Some((word.to_owned(), offset + word.len() + " trees".len()));
        }
    }
    None
}

fn find_first_hand_tokens(text: &str) -> Vec<String> {
    const PREFIX: &str = "one card for each of your class";
    let mut tokens = Vec::new();
    let mut search = 0usize;
    while let Some(relative) = text[search..].find(PREFIX) {
        let index = search + relative;
        let after = &text[index + PREFIX.len()..];
        if let Some((token, consumed)) = parse_tree_phrase(after) {
            tokens.push(token);
            search = index + PREFIX.len() + consumed;
        } else {
            search = index + PREFIX.len();
        }
    }
    tokens
}

fn parse_tree_count(token: &str) -> Option<u64> {
    match token {
        "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "six" => Some(6),
        "seven" => Some(7),
        "eight" => Some(8),
        "nine" => Some(9),
        "ten" => Some(10),
        other => {
            if other.is_empty() || !other.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let value: u64 = other.parse().ok()?;
            if value == 0 || value > MAX_SAFE_INTEGER {
                return None;
            }
            Some(value)
        }
    }
}

fn extract_first_hand(sources: &[&LoadedSource], label: &str) -> Result<RecordData, ContentError> {
    let text = combined_text(sources, label)?;
    let tokens = find_first_hand_tokens(&text);
    if tokens.is_empty() {
        return Err(importer_error(
            "EXTRACTOR_CLAIM_NOT_FOUND",
            format!(
                "{label}: expected evidence sentence not found: one card for each of the class three trees"
            ),
        ));
    }
    require_unique_sentence(
        &text,
        "A new run starts with no skill",
        label,
        "a new run starts with no skill",
    )?;
    require_unique_sentence(
        &text,
        "Your first card comes at once: one first skill of each tree.",
        label,
        "one first skill of each tree",
    )?;
    if tokens.len() > 1 {
        return Err(importer_error(
            "EXTRACTOR_CLAIM_AMBIGUOUS",
            format!(
                "{label}: expected one first-hand tree sentence, found {}",
                tokens.len()
            ),
        ));
    }
    let token = &tokens[0];
    let tree_count = parse_tree_count(token).ok_or_else(|| {
        importer_error(
            "EXTRACTOR_VALUE_UNSUPPORTED",
            format!("unsupported tree count {token:?}"),
        )
    })?;
    Ok(RecordData::RunFirstHand {
        hand_size: tree_count,
        one_per_tree: true,
        tree_count,
    })
}

fn extract_initial_skills(
    sources: &[&LoadedSource],
    label: &str,
) -> Result<RecordData, ContentError> {
    let text = combined_text(sources, label)?;
    require_unique_sentence(
        &text,
        "A new run starts with no skill",
        label,
        "a new run starts with no skill",
    )?;
    require_unique_sentence(
        &text,
        "starts at level 1 with no skill",
        label,
        "a new hero starts at level 1 with no skill",
    )?;
    Ok(RecordData::RunInitialSkills {
        learned_skill_count: 0,
    })
}

fn source_evidence_list<'a>(
    sources: &'a [&'a LoadedSource],
    label: &str,
) -> Result<Vec<(&'a str, &'a str)>, ContentError> {
    let mut list = Vec::with_capacity(sources.len());
    for source in sources {
        let id = source.source.id().as_str();
        let html = source_html(source, label)?;
        list.push((id, html));
    }
    Ok(list)
}

fn extract_record_data(
    spec: &RecordSpec,
    sources: &[&LoadedSource],
) -> Result<RecordData, ContentError> {
    match spec.extractor() {
        Extractor::WikiClassTableAttributes => extract_class_attributes(spec, sources),
        Extractor::WikiClassTableStartingLife => extract_class_starting_life(spec, sources),
        Extractor::WikiClassTableMana => {
            let label = source_label(sources);
            let html_sources = source_evidence_list(sources, &label)?;
            crate::sorceress::extract_class_mana(spec, &html_sources)
        }
        Extractor::WikiSkillPagesOpeningSkills => {
            let label = source_label(sources);
            let html_sources = source_evidence_list(sources, &label)?;
            crate::sorceress::extract_opening_skills(spec, &html_sources)
        }
        Extractor::WikiRunFirstHand => {
            let label = source_label(sources);
            extract_first_hand(sources, &label)
        }
        Extractor::WikiRunInitialSkills => {
            let label = source_label(sources);
            extract_initial_skills(sources, &label)
        }
    }
}

/// Import a `d2rust.content-input/1` spec from strict input text.
///
/// All source bytes are obtained through `provider`; this core function does
/// no filesystem or environment access on its own. The returned content is
/// fully validated (`ContentManifest::assemble` / `SourceReport::assemble`).
pub fn import_content_text(
    input_text: &str,
    provider: &dyn InputBytesProvider,
    options: ImportOptions,
) -> Result<ImportedContent, ContentError> {
    let input: ContentInput = parse_content_input(input_text)?;
    let enforce_build_match = input.require_build_match() || options.require_build_match;

    let mut loaded_sources: Vec<LoadedSource> = Vec::with_capacity(input.sources().len());
    let mut source_index: BTreeMap<SourceId, usize> = BTreeMap::new();
    for (index, spec) in input.sources().iter().enumerate() {
        let loaded = load_verified_source(spec, index, provider)?;
        source_index.insert(spec.id().clone(), index);
        loaded_sources.push(loaded);
    }

    let mismatched: Vec<&LoadedSource> = loaded_sources
        .iter()
        .filter(|loaded| !loaded.source.build_match())
        .collect();
    if enforce_build_match && !mismatched.is_empty() {
        return Err(importer_error(
            "BUILD_MISMATCH",
            format!(
                "build-identical input required for reference game build {REFERENCE_BUILD} / app release {REFERENCE_APP_RELEASE} ({REFERENCE_COMMIT}); refusing non-matching source(s): {}",
                mismatched
                    .iter()
                    .map(|loaded| format_build_mismatch(&loaded.source))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        ));
    }

    if input.mode() == InputMode::SourceReport {
        let sources: Vec<Source> = loaded_sources
            .iter()
            .map(|loaded| loaded.source.clone())
            .collect();
        let report = SourceReport::assemble(input.reference().clone(), sources)?;
        return Ok(ImportedContent::SourceReport(report));
    }

    let mut facts: Vec<RecordFact> = Vec::with_capacity(input.records().len());
    for (index, record_spec) in input.records().iter().enumerate() {
        let label = format!("records[{index}]");
        let mut record_sources: Vec<&LoadedSource> =
            Vec::with_capacity(record_spec.sources().len());
        for source_id in record_spec.sources() {
            let Some(source_position) = source_index.get(source_id) else {
                return Err(ContentError::RecordSourceMissing {
                    record_id: record_spec.id().to_string(),
                    source_id: source_id.to_string(),
                });
            };
            let loaded = &loaded_sources[*source_position];
            if !loaded.source.build_match() {
                return Err(importer_error(
                    "BUILD_MISMATCH",
                    format!(
                        "records may not be derived from non-build-identical source {label}: {}",
                        format_build_mismatch(&loaded.source)
                    ),
                ));
            }
            record_sources.push(loaded);
        }
        let data = extract_record_data(record_spec, &record_sources)
            .map_err(|error| record_context(error, &label, record_spec.id().as_str()))?;
        record_spec.validate_data(&data)?;
        let fact = RecordFact::new(
            record_spec.id().clone(),
            record_spec.sources().to_vec(),
            data,
        )?;
        facts.push(fact);
    }
    let sources: Vec<Source> = loaded_sources
        .into_iter()
        .map(|loaded| loaded.source)
        .collect();
    let manifest = ContentManifest::assemble(input.reference().clone(), sources, facts)?;
    Ok(ImportedContent::Content(manifest))
}
