//! Native filesystem boundary for the bounded evidence importer.
//!
//! This module is compiled only for native targets. The content core
//! (`importer`) is transport-independent and accepts raw [`InputBytes`]
//! through [`InputBytesProvider`], which keeps async/WASM hosts possible
//! without baking filesystem or environment access into the core.
//!
//! # Mutable output directory threat model
//!
//! Output is restricted to the repository's ignored `artifacts/` directory.
//! The repository root is canonicalized and every output parent directory is
//! required to be a real directory chain (no symlink components) inside the
//! canonical `artifacts/` directory. Before writing, this module validates
//! that chain and the final target path; the temporary file is created
//! adjacent to the destination with `OpenOptions::create_new(true)` only.
//! A pre-existing path at the temporary name — regular file, symlink,
//! dangling symlink or directory — fails with
//! [`ContentError::TemporaryFileExists`] without following, truncating or
//! removing it. After exclusive creation, the open handle is checked to be a
//! regular file and the temporary path is canonicalized/containment-checked
//! both before writing and again after flushing; the final destination is
//! checked not to be a symlink or directory and to canonicalize inside
//! `artifacts/` before the atomic rename.
//!
//! Same-user concurrent mutation of the output directory is outside the
//! guarantee: an attacker who can create or replace directory entries in
//! `artifacts/` while an import runs can still race path checks between the
//! validation and syscalls. The practical contract is that `artifacts/` and
//! its subdirectories are trusted/immutable for the duration of a write (not
//! shared with untrusted writers), and the final rename is atomic. Cleanup
//! after a failed write removes only the temporary regular file that this
//! process created, after re-verifying it is not a symlink and still resolves
//! inside the expected canonical parent directory; it never removes through
//! a symlink or deletes a pre-existing collision.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::ContentError;
use crate::importer::{
    ImportOptions, ImportedContent, InputBytes, InputBytesProvider, import_content_text,
};
use crate::input::{SourceSpec, parse_content_input};
use crate::manifest::SourceKind;
use crate::policy::{MAX_SOURCE_BYTES, PortableRelativeUri, decode_text_source};

const CLI_VALUE_FLAGS: &[(&str, &str)] = &[
    ("--input", "input"),
    ("--out", "out"),
    ("--reference-root", "reference_root"),
    ("--stock-root", "stock_root"),
];

/// CLI usage text (stdout for `--help`, never manifest content).
pub const CLI_USAGE: &str = "Usage:
  cargo run -p d2s-content --locked --example import-content -- \\
    --input <input-spec.json> --out artifacts/<path>.json \\
    [--reference-root <dir>] [--stock-root <dir>] [--require-build-match]

Environment alternatives:
  D2S_REFERENCE_ROOT  root containing read-only reference repos (e.g. d2-survivors-web)
  D2S_STOCK_ROOT      local D2 Survivors stock-table directory containing desktop-stamp.json

Output is written only to a .json path under the repository's ignored artifacts/ directory.
";

fn native_error(code: &'static str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code,
        detail: detail.into(),
    }
}

fn path_is_within(target: &Path, root: &Path) -> bool {
    #[cfg(not(windows))]
    {
        target.starts_with(root)
    }
    #[cfg(windows)]
    {
        let target_components: Vec<String> = target
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
            .collect();
        let root_components: Vec<String> = root
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
            .collect();
        target_components.len() >= root_components.len()
            && target_components[..root_components.len()] == root_components[..]
    }
}

fn path_equals(left: &Path, right: &Path) -> bool {
    #[cfg(not(windows))]
    {
        left == right
    }
    #[cfg(windows)]
    {
        left.components()
            .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
            .eq(right
                .components()
                .map(|component| component.as_os_str().to_string_lossy().to_lowercase()))
    }
}

fn resolve_root(path: &Path, label: &str) -> Result<PathBuf, ContentError> {
    let display = path.display();
    let metadata = fs::metadata(path).map_err(|_| {
        native_error(
            "ROOT_NOT_FOUND",
            format!("{label} directory does not exist: {display}"),
        )
    })?;
    if !metadata.is_dir() {
        return Err(native_error(
            "ROOT_NOT_DIRECTORY",
            format!("{label} is not a directory: {display}"),
        ));
    }
    fs::canonicalize(path).map_err(|_| {
        native_error(
            "ROOT_NOT_FOUND",
            format!("{label} directory cannot be resolved: {display}"),
        )
    })
}

fn resolve_under_root(
    root: &Path,
    uri: &str,
    label: &str,
    allowed_extensions: &[&str],
) -> Result<PathBuf, ContentError> {
    let portable = PortableRelativeUri::parse(uri, label, allowed_extensions)?;
    let mut target = root.to_path_buf();
    for segment in portable.as_str().split('/') {
        target.push(segment);
    }
    if !path_is_within(&target, root) {
        return Err(native_error(
            "PATH_ESCAPES_ROOT",
            format!("{label} escapes its reference root: {uri}"),
        ));
    }
    match fs::metadata(&target) {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(native_error(
                "SOURCE_NOT_FOUND",
                format!("{label} does not exist under its root: {uri}"),
            ));
        }
        Err(error) => {
            return Err(native_error(
                "SOURCE_NOT_READABLE",
                format!("{label}: cannot inspect source {uri}: {error}"),
            ));
        }
    }
    let real_target = fs::canonicalize(&target).map_err(|error| {
        native_error(
            "PATH_ESCAPES_ROOT",
            format!("{label} cannot be resolved safely under its reference root ({uri}): {error}"),
        )
    })?;
    if !path_is_within(&real_target, root) || path_equals(&real_target, root) {
        return Err(native_error(
            "PATH_ESCAPES_ROOT",
            format!("{label} resolves outside its reference root: {uri}"),
        ));
    }
    let metadata = fs::metadata(&real_target).map_err(|error| {
        native_error(
            "SOURCE_NOT_READABLE",
            format!("{label}: cannot inspect source {uri}: {error}"),
        )
    })?;
    if !metadata.is_file() {
        return Err(native_error(
            "SOURCE_NOT_FILE",
            format!("{label} is not a regular file: {uri}"),
        ));
    }
    Ok(real_target)
}

fn read_real_file_bounded(path: &Path, label: &str) -> Result<InputBytes, ContentError> {
    let metadata = fs::metadata(path).map_err(|error| {
        native_error(
            "SOURCE_NOT_READABLE",
            format!("{label}: cannot read source: {error}"),
        )
    })?;
    if !metadata.is_file() {
        return Err(native_error(
            "SOURCE_NOT_FILE",
            format!("{label} is not a regular file"),
        ));
    }
    let declared_len = metadata.len();
    if declared_len > MAX_SOURCE_BYTES as u64 {
        return Err(native_error(
            "SOURCE_TOO_LARGE",
            format!(
                "{label}: {declared_len} bytes exceeds the {MAX_SOURCE_BYTES}-byte permitted-source limit"
            ),
        ));
    }
    let file = File::open(path).map_err(|error| {
        native_error(
            "SOURCE_NOT_READABLE",
            format!("{label}: cannot read source: {error}"),
        )
    })?;
    let mut buffer = Vec::with_capacity(declared_len as usize);
    let mut limited = file.take(MAX_SOURCE_BYTES as u64 + 1);
    limited.read_to_end(&mut buffer).map_err(|error| {
        native_error(
            "SOURCE_NOT_READABLE",
            format!("{label}: cannot read source: {error}"),
        )
    })?;
    if buffer.len() > MAX_SOURCE_BYTES {
        return Err(native_error(
            "SOURCE_TOO_LARGE",
            format!(
                "{label}: more than {MAX_SOURCE_BYTES} bytes read; source exceeds permitted limit"
            ),
        ));
    }
    Ok(InputBytes::from_vec(buffer))
}

/// Native explicit-root reader for declared portable source descriptors.
///
/// Roots are selected only from explicit CLI/library arguments or the
/// caller-supplied environment values; there are no hardcoded installation or
/// home directory fallbacks. Every URI is validated as portable relative,
/// resolved under the canonical root, checked with realpath containment (so
/// outside symlinks are refused) and read as bounded bytes. Identical real
/// files are cached by canonical path so a file reused by multiple source
/// entries is read once and shared through cheap `InputBytes` clones.
pub struct NativeFsProvider {
    reference_root: Option<PathBuf>,
    stock_root: Option<PathBuf>,
    cache: RefCell<BTreeMap<PathBuf, InputBytes>>,
    reads: Cell<usize>,
}

impl NativeFsProvider {
    pub fn new(
        reference_root: Option<&Path>,
        stock_root: Option<&Path>,
    ) -> Result<Self, ContentError> {
        let reference_root = match reference_root {
            Some(path) if !path.as_os_str().is_empty() => Some(resolve_root(
                path,
                "reference root (--reference-root or D2S_REFERENCE_ROOT)",
            )?),
            _ => None,
        };
        let stock_root = match stock_root {
            Some(path) if !path.as_os_str().is_empty() => Some(resolve_root(
                path,
                "stock root (--stock-root or D2S_STOCK_ROOT)",
            )?),
            _ => None,
        };
        Ok(Self {
            reference_root,
            stock_root,
            cache: RefCell::new(BTreeMap::new()),
            reads: Cell::new(0),
        })
    }

    /// Number of actual file reads performed (cache hits are not counted).
    pub fn read_count(&self) -> usize {
        self.reads.get()
    }
}

impl InputBytesProvider for NativeFsProvider {
    fn read_input_bytes(&self, source: &SourceSpec) -> Result<InputBytes, ContentError> {
        let (root, allowed_extensions, missing_root_code, missing_root_detail) = match source.kind()
        {
            SourceKind::WikiHtml => (
                self.reference_root.as_deref(),
                &[".html", ".htm"][..],
                "REFERENCE_ROOT_MISSING",
                "wiki-html sources require --reference-root or D2S_REFERENCE_ROOT",
            ),
            SourceKind::StockTable => (
                self.stock_root.as_deref(),
                &[".json"][..],
                "STOCK_ROOT_MISSING",
                "stock-table sources require --stock-root or D2S_STOCK_ROOT",
            ),
        };
        let Some(root) = root else {
            return Err(native_error(missing_root_code, missing_root_detail));
        };
        let label = format!("source {} ({})", source.id(), source.uri());
        let real_target =
            resolve_under_root(root, source.uri().as_str(), &label, allowed_extensions)?;
        let cached = self.cache.borrow().get(&real_target).cloned();
        if let Some(bytes) = cached {
            return Ok(bytes);
        }
        let bytes = read_real_file_bounded(&real_target, &label)?;
        self.reads.set(self.reads.get() + 1);
        self.cache.borrow_mut().insert(real_target, bytes.clone());
        Ok(bytes)
    }
}

/// Read a `d2rust.content-input/1` spec file from disk with bounded bytes.
/// The input spec may live outside the reference root; it is read-only.
pub fn read_input_spec_file(path: &Path) -> Result<InputBytes, ContentError> {
    let display = path.display();
    let metadata = fs::metadata(path).map_err(|error| {
        native_error(
            "INPUT_NOT_READABLE",
            format!("cannot read input spec {display}: {error}"),
        )
    })?;
    if !metadata.is_file() {
        return Err(native_error(
            "INPUT_NOT_READABLE",
            format!("cannot read input spec {display}: not a regular file"),
        ));
    }
    if metadata.len() > MAX_SOURCE_BYTES as u64 {
        return Err(native_error(
            "SOURCE_TOO_LARGE",
            format!(
                "input spec {display}: {} bytes exceeds the {MAX_SOURCE_BYTES}-byte permitted-source limit",
                metadata.len()
            ),
        ));
    }
    let file = File::open(path).map_err(|error| {
        native_error(
            "INPUT_NOT_READABLE",
            format!("cannot read input spec {display}: {error}"),
        )
    })?;
    let mut buffer = Vec::with_capacity(metadata.len() as usize);
    let mut limited = file.take(MAX_SOURCE_BYTES as u64 + 1);
    limited.read_to_end(&mut buffer).map_err(|error| {
        native_error(
            "INPUT_NOT_READABLE",
            format!("cannot read input spec {display}: {error}"),
        )
    })?;
    if buffer.len() > MAX_SOURCE_BYTES {
        return Err(native_error(
            "SOURCE_TOO_LARGE",
            format!(
                "input spec {display}: more than {MAX_SOURCE_BYTES} bytes read; input exceeds permitted limit"
            ),
        ));
    }
    Ok(InputBytes::from_vec(buffer))
}

/// Read and decode a strict input-spec JSON text file.
pub fn read_input_spec_text(path: &Path) -> Result<String, ContentError> {
    let bytes = read_input_spec_file(path)?;
    decode_text_source(bytes.as_slice(), &format!("input spec {}", path.display()))
}

fn reject_control_and_colon(segment: &str, out_arg: &str) -> Result<(), ContentError> {
    if segment.contains(':') || segment.chars().any(|ch| ch <= '\u{1f}' || ch == '\u{7f}') {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!("--out contains a drive/scheme or control segment: {out_arg:?}"),
        ));
    }
    Ok(())
}

fn validate_raw_segments(out_arg: &str, absolute_form: bool) -> Result<Vec<String>, ContentError> {
    let mut segments: Vec<&str> = out_arg.split(['/', '\\']).collect();
    if absolute_form {
        if let Some(first) = segments.first()
            && first.len() == 2
            && first.as_bytes()[0].is_ascii_alphabetic()
            && first.as_bytes()[1] == b':'
        {
            segments.remove(0);
        }
        if segments.first().is_some_and(|segment| segment.is_empty()) {
            segments.remove(0);
        }
    }
    let mut result = Vec::with_capacity(segments.len());
    for segment in segments {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!(
                    "--out must be a canonical relative path under artifacts/ without empty, '.', or '..' segments; got {out_arg:?}"
                ),
            ));
        }
        reject_control_and_colon(segment, out_arg)?;
        result.push(segment.to_owned());
    }
    Ok(result)
}

fn finish_output_path(
    artifacts_dir: &Path,
    candidate: &Path,
    portable_relative: &str,
    out_arg: &str,
) -> Result<PathBuf, ContentError> {
    let candidate_text = candidate.to_string_lossy().to_ascii_lowercase();
    if !candidate_text.ends_with(".json") {
        return Err(native_error(
            "OUTPUT_EXTENSION",
            "--out must be a .json file",
        ));
    }
    let _ = PortableRelativeUri::parse(portable_relative, "--out", &[".json"])?;
    let mut reconstructed = artifacts_dir.to_path_buf();
    for segment in portable_relative.split('/') {
        reconstructed.push(segment);
    }
    if !path_equals(&reconstructed, candidate) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "--out must resolve to the same file as its portable artifacts/ relative path; got {out_arg:?}"
            ),
        ));
    }
    Ok(candidate.to_path_buf())
}

/// Resolve `--out` to an explicit `.json` file under `<repo_root>/artifacts`.
///
/// Confinement is proved on the resolved path: traversal, empty/`.`/`..`
/// segments, drive/UNC/absolute alternates outside artifacts, non-`.json`
/// files and reconstructed-path mismatches are rejected with explicit codes.
/// Windows-produced separators normalize only after root confinement is
/// proved, matching the Node tool.
pub fn resolve_artifact_output_path(
    repo_root: &Path,
    out_arg: &str,
) -> Result<PathBuf, ContentError> {
    if out_arg.trim().is_empty() {
        return Err(native_error(
            "OUTPUT_PATH_REQUIRED",
            "an explicit --out <artifacts/...json> path is required; output is never written elsewhere",
        ));
    }
    if out_arg.contains('\0') {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "--out contains NUL",
        ));
    }
    let repo_real = fs::canonicalize(repo_root).map_err(|error| {
        native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!("cannot resolve repository root for output containment: {error}"),
        )
    })?;
    let artifacts_dir = repo_real.join("artifacts");

    let absolute_by_platform = Path::new(out_arg).is_absolute();
    let windows_drive = out_arg.len() >= 2
        && out_arg.as_bytes()[0].is_ascii_alphabetic()
        && out_arg.as_bytes()[1] == b':';
    let unc_or_rooted_backslash = out_arg.starts_with('\\');

    if absolute_by_platform || windows_drive || unc_or_rooted_backslash {
        if windows_drive && !absolute_by_platform {
            return Err(native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!(
                    "--out must resolve to a file under the ignored artifacts/ directory; drive-letter paths are not accepted here: {out_arg:?}"
                ),
            ));
        }
        if unc_or_rooted_backslash && !absolute_by_platform {
            return Err(native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!(
                    "--out must resolve to a file under the ignored artifacts/ directory; got {out_arg:?}"
                ),
            ));
        }
        let _ = validate_raw_segments(out_arg, true)?;
        let candidate = PathBuf::from(out_arg);
        if !path_is_within(&candidate, &artifacts_dir) || path_equals(&candidate, &artifacts_dir) {
            return Err(native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!(
                    "--out must resolve to a file under the ignored artifacts/ directory (relative artifacts/... .json); got {out_arg:?}"
                ),
            ));
        }
        let Ok(relative) = candidate.strip_prefix(&artifacts_dir) else {
            return Err(native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!(
                    "--out must resolve to a file under the ignored artifacts/ directory; got {out_arg:?}"
                ),
            ));
        };
        let mut components = Vec::new();
        for component in relative.components() {
            let text = component.as_os_str().to_str().ok_or_else(|| {
                native_error(
                    "OUTPUT_OUTSIDE_ARTIFACTS",
                    format!("--out relative path is not portable UTF-8: {out_arg:?}"),
                )
            })?;
            components.push(text.to_owned());
        }
        let portable = components.join("/");
        return finish_output_path(&artifacts_dir, &candidate, &portable, out_arg);
    }

    let segments = validate_raw_segments(out_arg, false)?;
    let mut candidate = repo_real.clone();
    for segment in &segments {
        candidate.push(segment);
    }
    if !path_is_within(&candidate, &artifacts_dir) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "--out must resolve to a file under the ignored artifacts/ directory (relative artifacts/... .json); got {out_arg:?}"
            ),
        ));
    }
    let Ok(relative) = candidate.strip_prefix(&artifacts_dir) else {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "--out must resolve to a file under the ignored artifacts/ directory; got {out_arg:?}"
            ),
        ));
    };
    let mut components = Vec::new();
    for component in relative.components() {
        let text = component.as_os_str().to_str().ok_or_else(|| {
            native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!("--out relative path is not portable UTF-8: {out_arg:?}"),
            )
        })?;
        components.push(text.to_owned());
    }
    let portable = components.join("/");
    finish_output_path(&artifacts_dir, &candidate, &portable, out_arg)
}

/// Validate that `out_path` is a portable file path lexically under
/// `artifacts_dir` (no `.`/`..`/root/prefix escape) and return its validated
/// relative `Normal` components.
fn portable_output_components(
    artifacts_dir: &Path,
    out_path: &Path,
) -> Result<Vec<String>, ContentError> {
    let relative = out_path.strip_prefix(artifacts_dir).map_err(|_| {
        native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "output path {:?} is not lexically under the canonical artifacts directory",
                out_path.display()
            ),
        )
    })?;
    let mut components = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(value) => {
                let text = value.to_str().ok_or_else(|| {
                    native_error(
                        "OUTPUT_OUTSIDE_ARTIFACTS",
                        "output path contains a non-portable non-UTF-8 segment",
                    )
                })?;
                if text.is_empty() || text == "." || text == ".." {
                    return Err(native_error(
                        "OUTPUT_OUTSIDE_ARTIFACTS",
                        "output path contains an empty, '.' or '..' segment",
                    ));
                }
                components.push(text.to_owned());
            }
            _ => {
                return Err(native_error(
                    "OUTPUT_OUTSIDE_ARTIFACTS",
                    format!(
                        "output path {:?} must contain only normal relative segments",
                        out_path.display()
                    ),
                ));
            }
        }
    }
    if components.is_empty() {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "output path must name a file under artifacts/",
        ));
    }
    Ok(components)
}

/// Verify/create `artifacts/` and the output parent as a real, symlink-free
/// directory chain under the canonical repository root. Returns the canonical
/// artifacts root and canonical parent directory.
fn prepare_output_parent(
    repo_root: &Path,
    out_path: &Path,
) -> Result<(PathBuf, PathBuf), ContentError> {
    let repo_real = fs::canonicalize(repo_root).map_err(|error| {
        native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!("cannot resolve repository root for output containment: {error}"),
        )
    })?;
    let artifacts_dir = repo_real.join("artifacts");
    if !artifacts_dir.exists() {
        fs::create_dir_all(&artifacts_dir).map_err(|error| {
            native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!("cannot create ignored artifacts directory: {error}"),
            )
        })?;
    }
    let artifacts_real = fs::canonicalize(&artifacts_dir).map_err(|error| {
        native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!("cannot resolve ignored artifacts directory: {error}"),
        )
    })?;
    if !path_equals(&artifacts_real, &artifacts_dir) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "artifacts/ must be a real directory inside the repository, not a symlink",
        ));
    }
    let relative_components = portable_output_components(&artifacts_real, out_path)?;
    let Some(file_name) = relative_components.last() else {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "output path must name a file under artifacts/",
        ));
    };
    if !file_name.to_ascii_lowercase().ends_with(".json") {
        return Err(native_error(
            "OUTPUT_EXTENSION",
            "--out must be a .json file",
        ));
    }
    let Some(parent) = out_path.parent() else {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "output path has no parent directory",
        ));
    };
    if !path_is_within(parent, &artifacts_real) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "output parent directory is not under ignored artifacts/: {}",
                parent.display()
            ),
        ));
    }
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|error| {
            native_error(
                "OUTPUT_OUTSIDE_ARTIFACTS",
                format!("cannot create output parent directory: {error}"),
            )
        })?;
    }
    let parent_real = fs::canonicalize(parent).map_err(|error| {
        native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!("cannot resolve output parent directory: {error}"),
        )
    })?;
    if !path_equals(&parent_real, parent) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "output parent directory chain must contain only real directories, not symlinks: {}",
                parent.display()
            ),
        ));
    }
    if !path_is_within(&parent_real, &artifacts_real) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "output parent directory resolves outside ignored artifacts/: {}",
                parent.display()
            ),
        ));
    }
    Ok((artifacts_real, parent_real))
}

/// Verify/create the ignored artifacts directory and output parents as a real
/// directory chain inside the repository artifacts boundary.
pub fn ensure_output_parent(repo_root: &Path, out_path: &Path) -> Result<(), ContentError> {
    prepare_output_parent(repo_root, out_path).map(|_| ())
}

fn temporary_file_exists(path: &Path, detail: impl Into<String>) -> ContentError {
    ContentError::TemporaryFileExists {
        path: path.display().to_string(),
        detail: detail.into(),
    }
}

fn output_write_failed(detail: impl Into<String>) -> ContentError {
    native_error("OUTPUT_WRITE_FAILED", detail)
}

/// Validate that a path created under the canonical output parent is still a
/// canonical regular-file path directly inside that parent and artifacts root.
fn validate_created_temp_path(
    temp_path: &Path,
    artifacts_real: &Path,
    parent_real: &Path,
    expected_name: &str,
) -> Result<(), ContentError> {
    let canonical = fs::canonicalize(temp_path).map_err(|error| {
        output_write_failed(format!(
            "cannot resolve temporary output {}: {error}",
            temp_path.display()
        ))
    })?;
    let expected = parent_real.join(expected_name);
    if !path_is_within(&canonical, artifacts_real) || !path_equals(&canonical, &expected) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "temporary output path resolved outside the expected artifacts output parent: {}",
                temp_path.display()
            ),
        ));
    }
    let metadata = fs::symlink_metadata(&canonical).map_err(|error| {
        output_write_failed(format!(
            "cannot inspect temporary output {}: {error}",
            temp_path.display()
        ))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "temporary output path is not a regular non-symlink file: {}",
                temp_path.display()
            ),
        ));
    }
    Ok(())
}

/// Remove only the temporary regular file created by this process, after
/// re-checking it is not a symlink and still resolves directly inside the
/// expected canonical artifacts parent. Collisions or suspicious replacements
/// are never removed.
fn cleanup_created_temp(artifacts_real: &Path, parent_real: &Path, temp_path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(temp_path) else {
        return;
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return;
    }
    let Ok(canonical) = fs::canonicalize(temp_path) else {
        return;
    };
    if !path_is_within(&canonical, artifacts_real) {
        return;
    }
    if canonical
        .parent()
        .is_none_or(|parent| !path_equals(parent, parent_real))
    {
        return;
    }
    let _ = fs::remove_file(temp_path);
}

fn verify_final_target_parent(
    artifacts_real: &Path,
    parent_real: &Path,
) -> Result<(), ContentError> {
    let parent_now = fs::canonicalize(parent_real).map_err(|error| {
        output_write_failed(format!(
            "cannot re-resolve output parent {}: {error}",
            parent_real.display()
        ))
    })?;
    if !path_equals(&parent_now, parent_real) || !path_is_within(&parent_now, artifacts_real) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "output parent changed or resolves outside artifacts/ before rename: {}",
                parent_real.display()
            ),
        ));
    }
    Ok(())
}

fn verify_final_target_before_rename(
    artifacts_real: &Path,
    parent_real: &Path,
    out_path: &Path,
) -> Result<(), ContentError> {
    verify_final_target_parent(artifacts_real, parent_real)?;
    let expected_target =
        parent_real.join(out_path.file_name().ok_or_else(|| {
            native_error("OUTPUT_OUTSIDE_ARTIFACTS", "output path has no file name")
        })?);
    if !path_is_within(&expected_target, artifacts_real) {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "final output target is outside ignored artifacts/: {}",
                out_path.display()
            ),
        ));
    }
    match fs::symlink_metadata(out_path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(native_error(
                    "OUTPUT_OUTSIDE_ARTIFACTS",
                    format!(
                        "final output path must not be a symlink: {}",
                        out_path.display()
                    ),
                ));
            }
            if !metadata.is_file() {
                return Err(output_write_failed(format!(
                    "final output path is not a regular file: {}",
                    out_path.display()
                )));
            }
            let canonical_target = fs::canonicalize(out_path).map_err(|error| {
                output_write_failed(format!(
                    "cannot resolve final output target {}: {error}",
                    out_path.display()
                ))
            })?;
            if !path_is_within(&canonical_target, artifacts_real)
                || !path_equals(&canonical_target, &expected_target)
            {
                return Err(native_error(
                    "OUTPUT_OUTSIDE_ARTIFACTS",
                    format!(
                        "final output target resolves outside its canonical artifacts parent: {}",
                        out_path.display()
                    ),
                ));
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(output_write_failed(format!(
                "cannot inspect final output target {}: {error}",
                out_path.display()
            )));
        }
    }
    Ok(())
}

fn finish_created_temp_and_rename(
    mut file: File,
    artifacts_real: &Path,
    parent_real: &Path,
    out_path: &Path,
    temp_path: &Path,
    temp_name: &str,
    payload: &[u8],
) -> Result<(), ContentError> {
    let file_metadata = file.metadata().map_err(|error| {
        output_write_failed(format!(
            "cannot inspect newly created temporary output {}: {error}",
            temp_path.display()
        ))
    })?;
    if !file_metadata.is_file() {
        return Err(output_write_failed(format!(
            "newly created temporary output is not a regular file: {}",
            temp_path.display()
        )));
    }
    validate_created_temp_path(temp_path, artifacts_real, parent_real, temp_name)?;
    file.write_all(payload).map_err(|error| {
        output_write_failed(format!(
            "cannot write temporary output {}: {error}",
            temp_path.display()
        ))
    })?;
    file.flush().map_err(|error| {
        output_write_failed(format!(
            "cannot flush temporary output {}: {error}",
            temp_path.display()
        ))
    })?;
    drop(file);
    // Re-validate after the bytes are written and the handle is closed.
    validate_created_temp_path(temp_path, artifacts_real, parent_real, temp_name)?;
    verify_final_target_before_rename(artifacts_real, parent_real, out_path)?;
    fs::rename(temp_path, out_path).map_err(|error| {
        output_write_failed(format!(
            "cannot atomically rename temporary output onto {}: {error}",
            out_path.display()
        ))
    })?;
    // Post-rename verification: the destination must be a real regular file
    // directly under the canonical artifacts parent. Do not delete the
    // destination if this fails; a later writer may already own it.
    let destination_metadata = fs::symlink_metadata(out_path).map_err(|error| {
        output_write_failed(format!(
            "cannot inspect written output {}: {error}",
            out_path.display()
        ))
    })?;
    if destination_metadata.file_type().is_symlink() || !destination_metadata.is_file() {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "written output is not a regular non-symlink file: {}",
                out_path.display()
            ),
        ));
    }
    let canonical_destination = fs::canonicalize(out_path).map_err(|error| {
        output_write_failed(format!(
            "cannot resolve written output {}: {error}",
            out_path.display()
        ))
    })?;
    let expected_destination =
        parent_real.join(out_path.file_name().ok_or_else(|| {
            native_error("OUTPUT_OUTSIDE_ARTIFACTS", "output path has no file name")
        })?);
    if !path_is_within(&canonical_destination, artifacts_real)
        || !path_equals(&canonical_destination, &expected_destination)
    {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "written output resolved outside its canonical artifacts parent: {}",
                out_path.display()
            ),
        ));
    }
    Ok(())
}

fn write_atomic(
    artifacts_real: &Path,
    parent_real: &Path,
    out_path: &Path,
    payload: &[u8],
) -> Result<(), ContentError> {
    let Some(file_name) = out_path.file_name().and_then(|name| name.to_str()) else {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "output path must name a UTF-8 .json file",
        ));
    };
    if file_name.is_empty()
        || file_name == "."
        || file_name == ".."
        || file_name.contains(['/', '\\', ':'])
    {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            "output path must name a simple UTF-8 .json file",
        ));
    }
    if out_path
        .parent()
        .is_none_or(|parent| !path_equals(parent, parent_real))
        || !path_is_within(out_path, artifacts_real)
    {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "final output path is outside its canonical artifacts parent: {}",
                out_path.display()
            ),
        ));
    }
    let temp_name = format!("{file_name}.{}.tmp", std::process::id());
    let temp_path = parent_real.join(&temp_name);
    // Defensive write-boundary containment: the temporary path must be a
    // sibling of the final target inside the canonical artifacts root, with
    // the same canonical parent.
    if temp_path
        .parent()
        .is_none_or(|parent| !path_equals(parent, parent_real))
        || !path_is_within(&temp_path, artifacts_real)
    {
        return Err(native_error(
            "OUTPUT_OUTSIDE_ARTIFACTS",
            format!(
                "temporary output path is outside the canonical artifacts parent: {}",
                temp_path.display()
            ),
        ));
    }
    // Explicit pre-check: a collision (regular file, symlink, dangling
    // symlink or directory) is reported typed and never followed/truncated.
    // create_new below is the authoritative atomic guard against a race.
    match fs::symlink_metadata(&temp_path) {
        Ok(_) => {
            return Err(temporary_file_exists(
                &temp_path,
                "exclusive temporary output path already exists (file, symlink, dangling symlink or directory); refusing to follow, truncate or remove it",
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(output_write_failed(format!(
                "cannot inspect temporary output {}: {error}",
                temp_path.display()
            )));
        }
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let file = match options.open(&temp_path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            return Err(temporary_file_exists(
                &temp_path,
                "exclusive create collided with an existing path; refusing to follow, truncate or remove it",
            ));
        }
        Err(error) => {
            return Err(output_write_failed(format!(
                "cannot exclusively create temporary output {}: {error}",
                temp_path.display()
            )));
        }
    };
    let result = finish_created_temp_and_rename(
        file,
        artifacts_real,
        parent_real,
        out_path,
        &temp_path,
        &temp_name,
        payload,
    );
    if let Err(error) = result {
        // Cleanup only the regular temp file this process created, and only
        // after re-verifying its canonical containment and non-symlink type.
        cleanup_created_temp(artifacts_real, parent_real, &temp_path);
        return Err(error);
    }
    Ok(())
}

/// Write an imported product as canonical JSON plus newline, only within
/// `<repo_root>/artifacts`. Nothing is written when validation fails.
///
/// The destination's parent directory chain must be real (non-symlink)
/// directories inside the canonical repository `artifacts/` directory. The
/// temporary sibling `<dest>.<pid>.tmp` is created exclusively with
/// `create_new(true)`; an existing file/symlink/dangling link/directory there
/// fails with [`ContentError::TemporaryFileExists`] and is left untouched.
/// On success the validated temporary file is atomically renamed onto the
/// validated non-symlink regular destination. Same-user concurrent mutation
/// of the trusted output directory during the write is outside this
/// guarantee; see the module threat-model notes.
pub fn write_canonical_output(
    repo_root: &Path,
    out_arg: &str,
    imported: &ImportedContent,
) -> Result<PathBuf, ContentError> {
    let payload = imported.to_canonical_json_line()?;
    let out_path = resolve_artifact_output_path(repo_root, out_arg)?;
    let (artifacts_real, parent_real) = prepare_output_parent(repo_root, &out_path)?;
    write_atomic(&artifacts_real, &parent_real, &out_path, payload.as_bytes())?;
    Ok(out_path)
}

/// Parsed CLI options for the native example wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliOptions {
    pub input: Option<String>,
    pub out: Option<String>,
    pub reference_root: Option<String>,
    pub stock_root: Option<String>,
    pub require_build_match: bool,
    pub help: bool,
}

/// Parse CLI arguments (without argv[0]) matching the Node content-import
/// CLI flags. Unknown flags (including unsupported GUI modes) fail explicitly.
pub fn parse_cli_args<I, S>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args
        .into_iter()
        .map(|arg| arg.as_ref().to_owned())
        .collect();
    let mut options = CliOptions::default();
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--help" || arg == "-h" {
            options.help = true;
            index += 1;
            continue;
        }
        if arg == "--require-build-match" {
            options.require_build_match = true;
            index += 1;
            continue;
        }
        let Some((_, key)) = CLI_VALUE_FLAGS.iter().find(|(flag, _)| *flag == arg) else {
            return Err(format!("unknown argument {arg:?}"));
        };
        let Some(value) = args.get(index + 1) else {
            return Err(format!("{arg} requires a value"));
        };
        if value.starts_with("--") {
            return Err(format!("{arg} requires a value"));
        }
        let slot = match *key {
            "input" => &mut options.input,
            "out" => &mut options.out,
            "reference_root" => &mut options.reference_root,
            "stock_root" => &mut options.stock_root,
            _ => unreachable!("CLI flag table key"),
        };
        if slot.is_some() {
            return Err(format!("{arg} was supplied more than once"));
        }
        *slot = Some(value.clone());
        index += 2;
    }
    Ok(options)
}

/// Result of a native CLI execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliOutcome {
    Help(String),
    Written {
        input_arg: String,
        out_arg: String,
        out_path: PathBuf,
        summary: String,
    },
}

/// Explicit CLI failure with a stable error code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliFailure {
    pub code: String,
    pub message: String,
}

impl CliFailure {
    fn from_content(error: ContentError) -> Self {
        let message = match &error {
            ContentError::Unsupported { detail, .. } => detail.clone(),
            _ => error.to_string(),
        };
        Self {
            code: error.code().to_owned(),
            message,
        }
    }

    fn plain(message: impl Into<String>) -> Self {
        Self {
            code: "ERROR".to_owned(),
            message: message.into(),
        }
    }
}

fn select_root_option(explicit: Option<&str>, environment: Option<&str>) -> Option<PathBuf> {
    let chosen = match explicit {
        Some(value) => {
            if value.is_empty() {
                None
            } else {
                Some(value)
            }
        }
        None => environment.filter(|value| !value.is_empty()),
    };
    chosen.map(PathBuf::from)
}

/// Run the native import CLI end-to-end with explicit environment values and
/// repository root. The example binary supplies `D2S_REFERENCE_ROOT` /
/// `D2S_STOCK_ROOT` from the process environment; tests can pass explicit
/// values without mutating global state.
pub fn run_native_cli(
    args: &[String],
    repo_root: &Path,
    reference_root_env: Option<&str>,
    stock_root_env: Option<&str>,
) -> Result<CliOutcome, CliFailure> {
    let options = parse_cli_args(args.iter().map(String::as_str)).map_err(CliFailure::plain)?;
    if options.help {
        return Ok(CliOutcome::Help(CLI_USAGE.to_owned()));
    }
    let Some(input_arg) = options.input.as_deref() else {
        return Err(CliFailure::plain("--input <input-spec.json> is required"));
    };
    let Some(out_arg) = options.out.as_deref() else {
        return Err(CliFailure::plain("--out <artifacts/...json> is required"));
    };
    // Guard the output path early, before reading reference content.
    resolve_artifact_output_path(repo_root, out_arg).map_err(CliFailure::from_content)?;

    let input_bytes =
        read_input_spec_file(Path::new(input_arg)).map_err(CliFailure::from_content)?;
    let input_text = decode_text_source(input_bytes.as_slice(), &format!("input spec {input_arg}"))
        .map_err(CliFailure::from_content)?;
    // Validate the input spec (strict text entry) before resolving roots or
    // reading reference bytes, preserving the Node error ordering.
    parse_content_input(&input_text).map_err(CliFailure::from_content)?;

    let reference_root = select_root_option(options.reference_root.as_deref(), reference_root_env);
    let stock_root = select_root_option(options.stock_root.as_deref(), stock_root_env);
    let provider = NativeFsProvider::new(reference_root.as_deref(), stock_root.as_deref())
        .map_err(CliFailure::from_content)?;
    let imported = import_content_text(
        &input_text,
        &provider,
        ImportOptions {
            require_build_match: options.require_build_match,
        },
    )
    .map_err(CliFailure::from_content)?;
    let out_path =
        write_canonical_output(repo_root, out_arg, &imported).map_err(CliFailure::from_content)?;
    Ok(CliOutcome::Written {
        input_arg: input_arg.to_owned(),
        out_arg: out_arg.to_owned(),
        out_path,
        summary: imported.summary(),
    })
}
