//! Strongly typed, workspace-confined capture artifact paths and temp handling.
//!
//! The native Classic probe may optionally save one bounded screenshot
//! artifact. That is the only runtime filesystem write this crate performs.
//! Callers cannot request an arbitrary path: `ClassicCaptureConfig` wraps a
//! `CaptureArtifact` which can only be constructed by [`CaptureArtifactRoot`]
//! after lexical and filesystem validation.
//!
//! # Confinement policy
//!
//! * The artifact root is an explicit path relative to the canonical
//!   workspace root (default `.local/artifacts`). The workspace root must be a
//!   real directory containing `.git` and `Cargo.toml`; `.gitignore` must
//!   ignore the artifact root (or its first component). The artifact root may
//!   not be `.git`, the workspace root, an ancestor, or contain `..`.
//! * Requested paths may be relative to the workspace root or absolute paths
//!   lexically under the canonical workspace root. After removing `.`
//!   components, the path must lie inside the artifact root, contain no `..`
//!   component, no `.git` component (case-insensitive), at least one filename
//!   below the artifact root, and a `.png` extension. The intended filename is
//!   preserved verbatim in the final artifact path.
//! * Existing path components from the canonical workspace root down to the
//!   destination are inspected one component at a time with
//!   `symlink_metadata`: symlinks (including dangling symlinks), non-directory
//!   intermediates and non-regular destination leaves are rejected. Existing
//!   real directories are canonicalized and required to remain inside the
//!   workspace root. Validation itself never creates a directory, temp file or
//!   destination file.
//! * At capture time [`CaptureArtifact::prepare`] creates missing directories
//!   one component at a time under the same checks, then creates a unique
//!   same-directory temp file with `OpenOptions::create_new(true)` (rejecting
//!   an existing temp file with a typed `TempCollision`; it never truncates
//!   or unlinks a pre-existing temp). Bevy's built-in `save_to_disk` writes the
//!   PNG to that guarded temp path, then [`CaptureTemp::finalize`] re-checks
//!   the destination (rejecting an existing symlink or directory even if
//!   planted after preparation) and atomically renames the temp over a
//!   regular destination file. Only the temp file this guard created is
//!   cleaned up on failure; existing destinations, directories, symlinks and
//!   foreign temp files are never removed or renamed over.
//!
//! # Trust model
//!
//! This matches the workspace pack-root trust contract: the root is trusted
//! and immutable by other writers for the duration of the operation. The
//! component checks reject existing symlinks/escapes and are not an atomic
//! lock against a same-user hostile process swapping paths between validation
//! and rename; no claim is made to defeat such concurrent races.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

/// Default artifact root relative to the canonical workspace root. It is
/// covered by the workspace `.gitignore` (`**/.local/`).
pub const DEFAULT_CAPTURE_ARTIFACT_ROOT: &str = ".local/artifacts";

/// Typed capture guard failure. Every denial happens before any artifact file
/// is written; no malformed/unsafe path silently falls back to another path.
#[derive(Debug)]
pub enum CapturePathError {
    WorkspaceNotDirectory {
        path: PathBuf,
    },
    WorkspaceMarkerMissing {
        path: PathBuf,
    },
    GitignoreMissing {
        path: PathBuf,
    },
    ArtifactRootNotGitignored {
        workspace: PathBuf,
        artifact_root: PathBuf,
    },
    InvalidArtifactRoot {
        reason: String,
    },
    InvalidRequestedPath {
        path: PathBuf,
        reason: String,
    },
    ParentComponent {
        path: PathBuf,
    },
    OutsideWorkspace {
        path: PathBuf,
    },
    OutsideArtifactRoot {
        path: PathBuf,
        artifact_root: PathBuf,
    },
    ForbiddenGitComponent {
        path: PathBuf,
    },
    RootOrAncestorPath {
        path: PathBuf,
    },
    MissingFileName {
        path: PathBuf,
    },
    NonPngExtension {
        path: PathBuf,
    },
    SymlinkComponent {
        path: PathBuf,
        component: String,
    },
    NotDirectory {
        path: PathBuf,
    },
    DestinationSymlink {
        path: PathBuf,
    },
    DestinationIsDirectory {
        path: PathBuf,
    },
    DestinationNotRegularFile {
        path: PathBuf,
    },
    DestinationInsidePackRoot {
        destination: PathBuf,
        pack_root: PathBuf,
    },
    TempCollision {
        path: PathBuf,
    },
    TempMissingOrEmpty {
        path: PathBuf,
    },
    TempNotRegularFile {
        path: PathBuf,
    },
    Io {
        path: PathBuf,
        action: &'static str,
        error: io::Error,
    },
}

impl fmt::Display for CapturePathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WorkspaceNotDirectory { path } => {
                write!(
                    f,
                    "capture workspace root {} is not a directory",
                    path.display()
                )
            }
            Self::WorkspaceMarkerMissing { path } => {
                write!(f, "capture workspace marker {} is missing", path.display())
            }
            Self::GitignoreMissing { path } => {
                write!(
                    f,
                    "capture workspace .gitignore {} is missing or not a regular file",
                    path.display()
                )
            }
            Self::ArtifactRootNotGitignored {
                workspace,
                artifact_root,
            } => write!(
                f,
                "capture artifact root {} is not ignored by {}/.gitignore",
                artifact_root.display(),
                workspace.display()
            ),
            Self::InvalidArtifactRoot { reason } => {
                write!(f, "invalid capture artifact root: {reason}")
            }
            Self::InvalidRequestedPath { path, reason } => {
                write!(f, "invalid capture path {}: {reason}", path.display())
            }
            Self::ParentComponent { path } => {
                write!(
                    f,
                    "capture path {} contains a parent '..' component",
                    path.display()
                )
            }
            Self::OutsideWorkspace { path } => {
                write!(
                    f,
                    "capture path {} is outside the canonical workspace root",
                    path.display()
                )
            }
            Self::OutsideArtifactRoot {
                path,
                artifact_root,
            } => write!(
                f,
                "capture path {} is outside the capture artifact root {}",
                path.display(),
                artifact_root.display()
            ),
            Self::ForbiddenGitComponent { path } => {
                write!(
                    f,
                    "capture path {} contains a forbidden .git component",
                    path.display()
                )
            }
            Self::RootOrAncestorPath { path } => write!(
                f,
                "capture path {} names the artifact root or one of its ancestors, not a file",
                path.display()
            ),
            Self::MissingFileName { path } => {
                write!(f, "capture path {} has no file name", path.display())
            }
            Self::NonPngExtension { path } => {
                write!(
                    f,
                    "capture path {} must use a .png file name",
                    path.display()
                )
            }
            Self::SymlinkComponent { path, component } => write!(
                f,
                "capture path {} has disallowed symlink component {component:?}",
                path.display()
            ),
            Self::NotDirectory { path } => {
                write!(
                    f,
                    "capture path component {} is not a directory",
                    path.display()
                )
            }
            Self::DestinationSymlink { path } => {
                write!(
                    f,
                    "capture destination {} is an existing symlink",
                    path.display()
                )
            }
            Self::DestinationIsDirectory { path } => {
                write!(
                    f,
                    "capture destination {} is an existing directory",
                    path.display()
                )
            }
            Self::DestinationNotRegularFile { path } => {
                write!(
                    f,
                    "capture destination {} exists and is not a regular file",
                    path.display()
                )
            }
            Self::DestinationInsidePackRoot {
                destination,
                pack_root,
            } => write!(
                f,
                "capture destination {} resolves inside the read-only pack root {}",
                destination.display(),
                pack_root.display()
            ),
            Self::TempCollision { path } => {
                write!(
                    f,
                    "capture temp path {} already exists; refusing to overwrite",
                    path.display()
                )
            }
            Self::TempMissingOrEmpty { path } => {
                write!(
                    f,
                    "capture temp file {} is missing or empty",
                    path.display()
                )
            }
            Self::TempNotRegularFile { path } => {
                write!(
                    f,
                    "capture temp file {} is not a regular file",
                    path.display()
                )
            }
            Self::Io {
                path,
                action,
                error,
            } => {
                write!(
                    f,
                    "capture I/O failure during {action} for {}: {error}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for CapturePathError {}

/// Validated canonical workspace + gitignored artifact root. Construction
/// performs only filesystem metadata/read inspections, never writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureArtifactRoot {
    workspace_root: PathBuf,
    artifact_root_relative: PathBuf,
    artifact_root_components: Vec<OsString>,
    artifact_root_absolute: PathBuf,
}

impl CaptureArtifactRoot {
    /// Discover the workspace root from the current directory and use the
    /// default `.local/artifacts` root.
    pub fn discover_from_cwd() -> Result<Self, CapturePathError> {
        Self::discover_from(
            &std::env::current_dir().map_err(|error| CapturePathError::Io {
                path: PathBuf::from("<cwd>"),
                action: "current_dir",
                error,
            })?,
        )
    }

    /// Discover the workspace root by walking up from `start` to the first
    /// directory containing `.git` and `Cargo.toml`.
    pub fn discover_from(start: &Path) -> Result<Self, CapturePathError> {
        let canonical = fs::canonicalize(start).map_err(|error| CapturePathError::Io {
            path: start.to_path_buf(),
            action: "canonicalize start",
            error,
        })?;
        let mut current = canonical.as_path();
        loop {
            let has_git = fs::symlink_metadata(current.join(".git")).is_ok();
            let has_cargo = fs::symlink_metadata(current.join("Cargo.toml"))
                .is_ok_and(|meta| meta.file_type().is_file());
            if has_git && has_cargo {
                return Self::from_workspace_root(current);
            }
            match current.parent() {
                Some(parent) => current = parent,
                None => {
                    return Err(CapturePathError::WorkspaceMarkerMissing { path: canonical });
                }
            }
        }
    }

    /// Use the default gitignored `.local/artifacts` root of an explicit
    /// workspace checkout.
    pub fn from_workspace_root(workspace_root: &Path) -> Result<Self, CapturePathError> {
        Self::from_workspace_root_with_artifact_root(
            workspace_root,
            Path::new(DEFAULT_CAPTURE_ARTIFACT_ROOT),
        )
    }

    /// Use an explicit relative gitignored artifact root under an explicit
    /// workspace checkout. Absolute artifact roots, `.git` components, `..`
    /// and roots equal to/above the workspace are rejected.
    pub fn from_workspace_root_with_artifact_root(
        workspace_root: &Path,
        artifact_root_relative: &Path,
    ) -> Result<Self, CapturePathError> {
        let canonical = fs::canonicalize(workspace_root).map_err(|error| CapturePathError::Io {
            path: workspace_root.to_path_buf(),
            action: "canonicalize workspace root",
            error,
        })?;
        let metadata = fs::metadata(&canonical).map_err(|error| CapturePathError::Io {
            path: canonical.clone(),
            action: "workspace metadata",
            error,
        })?;
        if !metadata.is_dir() {
            return Err(CapturePathError::WorkspaceNotDirectory { path: canonical });
        }
        let git_marker = canonical.join(".git");
        let git_meta = fs::symlink_metadata(&git_marker).map_err(|_| {
            CapturePathError::WorkspaceMarkerMissing {
                path: git_marker.clone(),
            }
        })?;
        if git_meta.file_type().is_symlink()
            || !(git_meta.file_type().is_file() || git_meta.file_type().is_dir())
        {
            return Err(CapturePathError::WorkspaceMarkerMissing { path: git_marker });
        }
        let cargo_marker = canonical.join("Cargo.toml");
        let cargo_meta = fs::symlink_metadata(&cargo_marker).map_err(|_| {
            CapturePathError::WorkspaceMarkerMissing {
                path: cargo_marker.clone(),
            }
        })?;
        if cargo_meta.file_type().is_symlink() || !cargo_meta.file_type().is_file() {
            return Err(CapturePathError::WorkspaceMarkerMissing { path: cargo_marker });
        }
        let artifact_root_components = normalize_relative_components(
            artifact_root_relative,
            CapturePathError::InvalidArtifactRoot {
                reason: format!(
                    "artifact root {} must be a relative path under the workspace",
                    artifact_root_relative.display()
                ),
            },
        )?;
        reject_git_components_path(artifact_root_relative, &artifact_root_components)?;
        if artifact_root_components.is_empty() {
            return Err(CapturePathError::InvalidArtifactRoot {
                reason: "artifact root must not be the workspace root or empty".to_string(),
            });
        }
        let mut artifact_root_relative = PathBuf::new();
        for component in &artifact_root_components {
            artifact_root_relative.push(component);
        }
        let artifact_root_absolute = canonical.join(&artifact_root_relative);
        let root = Self {
            workspace_root: canonical,
            artifact_root_relative,
            artifact_root_components,
            artifact_root_absolute,
        };
        root.verify_gitignored()?;
        root.verify_existing_prefix()?;
        Ok(root)
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Absolute artifact root under the canonical workspace root (may not
    /// exist yet; validation never creates it).
    pub fn artifact_root(&self) -> &Path {
        &self.artifact_root_absolute
    }

    pub fn artifact_root_relative(&self) -> &Path {
        &self.artifact_root_relative
    }

    /// Validate a requested capture destination without touching the
    /// filesystem beyond metadata/canonicalization reads.
    pub fn artifact(&self, requested: &Path) -> Result<CaptureArtifact, CapturePathError> {
        self.artifact_with_relative_components(requested)
    }

    fn artifact_with_relative_components(
        &self,
        requested: &Path,
    ) -> Result<CaptureArtifact, CapturePathError> {
        let requested_str = requested.as_os_str().to_str().ok_or_else(|| {
            CapturePathError::InvalidRequestedPath {
                path: requested.to_path_buf(),
                reason: "path must be valid UTF-8".to_string(),
            }
        })?;
        if requested_str.is_empty() {
            return Err(CapturePathError::InvalidRequestedPath {
                path: requested.to_path_buf(),
                reason: "path must not be empty".to_string(),
            });
        }
        if requested_str.contains('\0') {
            return Err(CapturePathError::InvalidRequestedPath {
                path: requested.to_path_buf(),
                reason: "path must not contain NUL".to_string(),
            });
        }
        if requested_str.ends_with('/') {
            return Err(CapturePathError::InvalidRequestedPath {
                path: requested.to_path_buf(),
                reason: "path must name a file, not end with '/'".to_string(),
            });
        }
        // Reject parent components anywhere before any prefix stripping so
        // `../`, `a/../b` and absolute `.local/artifacts/../.git/x` are all
        // denied lexically.
        for component in requested.components() {
            if matches!(component, Component::ParentDir) {
                return Err(CapturePathError::ParentComponent {
                    path: requested.to_path_buf(),
                });
            }
        }
        let relative_request: &Path = if requested.is_absolute() {
            match requested.strip_prefix(&self.workspace_root) {
                Ok(rest) => rest,
                Err(_) => {
                    return Err(CapturePathError::OutsideWorkspace {
                        path: requested.to_path_buf(),
                    });
                }
            }
        } else {
            requested
        };
        let components = collect_normal_components(relative_request, requested)?;
        if components.is_empty() {
            return Err(CapturePathError::RootOrAncestorPath {
                path: requested.to_path_buf(),
            });
        }
        // Any `.git` component is rejected even if it would also be outside
        // the artifact root, so `.git/review-should-not-write.png` reports a
        // specific forbidden-component denial.
        if components.iter().any(is_git_component) {
            return Err(CapturePathError::ForbiddenGitComponent {
                path: requested.to_path_buf(),
            });
        }
        if components.len() < self.artifact_root_components.len()
            || !components
                .iter()
                .zip(self.artifact_root_components.iter())
                .all(|(a, b)| a == b)
        {
            return Err(CapturePathError::OutsideArtifactRoot {
                path: requested.to_path_buf(),
                artifact_root: self.artifact_root_absolute.clone(),
            });
        }
        if components.len() == self.artifact_root_components.len() {
            return Err(CapturePathError::RootOrAncestorPath {
                path: requested.to_path_buf(),
            });
        }
        let tail = &components[self.artifact_root_components.len()..];
        let Some(file_name_os) = tail.last() else {
            return Err(CapturePathError::MissingFileName {
                path: requested.to_path_buf(),
            });
        };
        let file_name = file_name_os
            .to_str()
            .ok_or_else(|| CapturePathError::InvalidRequestedPath {
                path: requested.to_path_buf(),
                reason: "file name must be valid UTF-8".to_string(),
            })?
            .to_string();
        if file_name == "." || file_name == ".." {
            return Err(CapturePathError::MissingFileName {
                path: requested.to_path_buf(),
            });
        }
        let file_path = Path::new(&file_name);
        let extension = file_path.extension().and_then(|ext| ext.to_str());
        let stem = file_path.file_stem().and_then(|stem| stem.to_str());
        if !extension.is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            || stem.is_none_or(str::is_empty)
        {
            return Err(CapturePathError::NonPngExtension {
                path: requested.to_path_buf(),
            });
        }
        let mut absolute = self.workspace_root.clone();
        let mut relative = PathBuf::new();
        for component in &components {
            absolute.push(component);
            relative.push(component);
        }
        self.verify_destination_chain(&components, &absolute)?;
        Ok(CaptureArtifact {
            root: self.clone(),
            relative_components: components,
            workspace_relative: relative,
            absolute,
            file_name,
        })
    }

    fn verify_gitignored(&self) -> Result<(), CapturePathError> {
        let gitignore = self.workspace_root.join(".gitignore");
        let meta =
            fs::symlink_metadata(&gitignore).map_err(|_| CapturePathError::GitignoreMissing {
                path: gitignore.clone(),
            })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(CapturePathError::GitignoreMissing { path: gitignore });
        }
        let content = fs::read_to_string(&gitignore).map_err(|error| CapturePathError::Io {
            path: gitignore.clone(),
            action: "read .gitignore",
            error,
        })?;
        let first_component = self
            .artifact_root_components
            .first()
            .and_then(|component| component.to_str())
            .unwrap_or_default()
            .to_string();
        let full_relative = self
            .artifact_root_components
            .iter()
            .map(|component| component.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let mut ignored = false;
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
                continue;
            }
            let mut pattern = trimmed;
            if let Some(stripped) = pattern.strip_prefix("**/") {
                pattern = stripped;
            }
            if let Some(stripped) = pattern.strip_prefix('/') {
                pattern = stripped;
            }
            if let Some(stripped) = pattern.strip_suffix("/**") {
                pattern = stripped;
            }
            let pattern = pattern.trim_end_matches('/');
            if pattern == first_component || pattern == full_relative {
                ignored = true;
                break;
            }
        }
        if ignored {
            Ok(())
        } else {
            Err(CapturePathError::ArtifactRootNotGitignored {
                workspace: self.workspace_root.clone(),
                artifact_root: self.artifact_root_absolute.clone(),
            })
        }
    }

    /// Verify already-existing artifact-root prefix components are real
    /// non-symlink directories inside the canonical workspace. Missing tail
    /// components are allowed (validation never creates them).
    fn verify_existing_prefix(&self) -> Result<(), CapturePathError> {
        let mut current = self.workspace_root.clone();
        for component in &self.artifact_root_components {
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(meta) => {
                    let file_type = meta.file_type();
                    if file_type.is_symlink() {
                        return Err(CapturePathError::SymlinkComponent {
                            path: current,
                            component: component.to_string_lossy().into_owned(),
                        });
                    }
                    if !file_type.is_dir() {
                        return Err(CapturePathError::NotDirectory { path: current });
                    }
                    let canonical =
                        fs::canonicalize(&current).map_err(|error| CapturePathError::Io {
                            path: current.clone(),
                            action: "canonicalize artifact root component",
                            error,
                        })?;
                    if !canonical.starts_with(&self.workspace_root) {
                        return Err(CapturePathError::OutsideWorkspace { path: current });
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => {
                    return Err(CapturePathError::Io {
                        path: current,
                        action: "artifact root metadata",
                        error,
                    });
                }
            }
        }
        Ok(())
    }

    /// Verify the existing prefix of a destination path component by
    /// component, rejecting symlinks (regular or dangling), non-directory
    /// intermediates and unsafe destinations.
    fn verify_destination_chain(
        &self,
        components: &[OsString],
        absolute: &Path,
    ) -> Result<(), CapturePathError> {
        let mut current = self.workspace_root.clone();
        let total = components.len();
        for (index, component) in components.iter().enumerate() {
            current.push(component);
            let is_last = index + 1 == total;
            match fs::symlink_metadata(&current) {
                Ok(meta) => {
                    let file_type = meta.file_type();
                    if file_type.is_symlink() {
                        return Err(if is_last {
                            CapturePathError::DestinationSymlink { path: current }
                        } else {
                            CapturePathError::SymlinkComponent {
                                path: current,
                                component: component.to_string_lossy().into_owned(),
                            }
                        });
                    }
                    if is_last {
                        if file_type.is_dir() {
                            return Err(CapturePathError::DestinationIsDirectory { path: current });
                        }
                        if !file_type.is_file() {
                            return Err(CapturePathError::DestinationNotRegularFile {
                                path: current,
                            });
                        }
                    } else {
                        if !file_type.is_dir() {
                            return Err(CapturePathError::NotDirectory { path: current });
                        }
                        let canonical =
                            fs::canonicalize(&current).map_err(|error| CapturePathError::Io {
                                path: current.clone(),
                                action: "canonicalize capture parent component",
                                error,
                            })?;
                        if !canonical.starts_with(&self.workspace_root) {
                            return Err(CapturePathError::OutsideWorkspace { path: current });
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => {
                    return Err(CapturePathError::Io {
                        path: current,
                        action: "capture path metadata",
                        error,
                    });
                }
            }
        }
        let _ = absolute;
        Ok(())
    }

    fn ensure_parent_directories(&self, components: &[OsString]) -> Result<(), CapturePathError> {
        let parent_components = &components[..components.len().saturating_sub(1)];
        let mut current = self.workspace_root.clone();
        for component in parent_components {
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(meta) => {
                    let file_type = meta.file_type();
                    if file_type.is_symlink() {
                        return Err(CapturePathError::SymlinkComponent {
                            path: current,
                            component: component.to_string_lossy().into_owned(),
                        });
                    }
                    if !file_type.is_dir() {
                        return Err(CapturePathError::NotDirectory { path: current });
                    }
                    let canonical =
                        fs::canonicalize(&current).map_err(|error| CapturePathError::Io {
                            path: current.clone(),
                            action: "canonicalize capture directory",
                            error,
                        })?;
                    if !canonical.starts_with(&self.workspace_root) {
                        return Err(CapturePathError::OutsideWorkspace { path: current });
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match fs::create_dir(&current) {
                        Ok(()) => {}
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists =>
                        {
                            // Re-inspect: a symlink/file may have appeared.
                            let meta =
                                fs::symlink_metadata(&current).map_err(|metadata_error| {
                                    CapturePathError::Io {
                                        path: current.clone(),
                                        action: "capture directory metadata",
                                        error: metadata_error,
                                    }
                                })?;
                            if meta.file_type().is_symlink() {
                                return Err(CapturePathError::SymlinkComponent {
                                    path: current,
                                    component: component.to_string_lossy().into_owned(),
                                });
                            }
                            if !meta.file_type().is_dir() {
                                return Err(CapturePathError::NotDirectory { path: current });
                            }
                        }
                        Err(create_error) => {
                            return Err(CapturePathError::Io {
                                path: current,
                                action: "create capture directory",
                                error: create_error,
                            });
                        }
                    }
                    let meta =
                        fs::symlink_metadata(&current).map_err(|error| CapturePathError::Io {
                            path: current.clone(),
                            action: "created capture directory metadata",
                            error,
                        })?;
                    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                        return Err(CapturePathError::NotDirectory { path: current });
                    }
                    let canonical =
                        fs::canonicalize(&current).map_err(|error| CapturePathError::Io {
                            path: current.clone(),
                            action: "canonicalize created capture directory",
                            error,
                        })?;
                    if !canonical.starts_with(&self.workspace_root) {
                        return Err(CapturePathError::OutsideWorkspace { path: current });
                    }
                }
                Err(error) => {
                    return Err(CapturePathError::Io {
                        path: current,
                        action: "capture directory metadata",
                        error,
                    });
                }
            }
        }
        Ok(())
    }
}

fn collect_normal_components(
    path: &Path,
    original: &Path,
) -> Result<Vec<OsString>, CapturePathError> {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => components.push(value.to_os_string()),
            Component::ParentDir => {
                return Err(CapturePathError::ParentComponent {
                    path: original.to_path_buf(),
                });
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(CapturePathError::OutsideWorkspace {
                    path: original.to_path_buf(),
                });
            }
        }
    }
    Ok(components)
}

fn normalize_relative_components(
    path: &Path,
    error: CapturePathError,
) -> Result<Vec<OsString>, CapturePathError> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err(error);
    }
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(value) => {
                if value.to_str().is_none() {
                    return Err(error);
                }
                components.push(value.to_os_string());
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(error);
            }
        }
    }
    Ok(components)
}

fn reject_git_components_path(
    original: &Path,
    components: &[OsString],
) -> Result<(), CapturePathError> {
    if components.iter().any(is_git_component) {
        return Err(CapturePathError::ForbiddenGitComponent {
            path: original.to_path_buf(),
        });
    }
    Ok(())
}

fn is_git_component(component: &OsString) -> bool {
    component
        .to_str()
        .is_some_and(|value| value.eq_ignore_ascii_case(".git"))
}

/// Guard-created validated capture destination. Fields are private so the only
/// way for library callers to obtain one is [`CaptureArtifactRoot::artifact`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureArtifact {
    root: CaptureArtifactRoot,
    relative_components: Vec<OsString>,
    workspace_relative: PathBuf,
    absolute: PathBuf,
    file_name: String,
}

impl CaptureArtifact {
    /// Absolute destination path under the canonical artifact root. The
    /// intended file name is preserved verbatim.
    pub fn path(&self) -> &Path {
        &self.absolute
    }

    /// Destination path relative to the canonical workspace root.
    pub fn workspace_relative_path(&self) -> &Path {
        &self.workspace_relative
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    pub fn root(&self) -> &CaptureArtifactRoot {
        &self.root
    }

    /// Reject a destination that resolves inside a host-supplied pack root,
    /// preserving the "no runtime files under the pack" contract. The pack
    /// root must exist to be canonicalized; a nonexistent pack root cannot
    /// contain the destination.
    pub fn ensure_outside_pack_root(&self, pack_root: &Path) -> Result<(), CapturePathError> {
        let canonical = match fs::canonicalize(pack_root) {
            Ok(canonical) => canonical,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(CapturePathError::Io {
                    path: pack_root.to_path_buf(),
                    action: "canonicalize pack root",
                    error,
                });
            }
        };
        if self.absolute.starts_with(&canonical) {
            return Err(CapturePathError::DestinationInsidePackRoot {
                destination: self.absolute.clone(),
                pack_root: canonical,
            });
        }
        Ok(())
    }

    /// Same-directory temp file name for this process id. Preserves the
    /// `.png` extension so Bevy's `save_to_disk` recognizes the format.
    pub fn temp_file_name_for_process(&self, pid: u32) -> String {
        let stem = Path::new(&self.file_name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("capture");
        format!(".{stem}.tmp-{pid}.png")
    }

    /// Revalidate the current filesystem state for this destination (never
    /// creates or writes). Rejects existing symlinks, directories, symlink
    /// ancestors and escapes.
    pub fn revalidate(&self) -> Result<(), CapturePathError> {
        self.root.verify_existing_prefix()?;
        self.root
            .verify_destination_chain(&self.relative_components, &self.absolute)
    }

    /// Prepare a guarded same-directory temp file for this destination.
    ///
    /// Missing artifact directories are created one component at a time under
    /// component checks. The temp is created with `create_new(true)`; an
    /// existing temp path (including a symlink, regular file or directory) is
    /// a typed `TempCollision`, never overwritten or unlinked. Existing
    /// destination symlinks/directories/non-regular files are rejected before
    /// creating the temp; existing regular destination files are allowed and
    /// are only replaced by atomic rename in [`CaptureTemp::finalize`].
    pub fn prepare(&self) -> Result<CaptureTemp, CapturePathError> {
        self.root.verify_existing_prefix()?;
        self.root
            .verify_destination_chain(&self.relative_components, &self.absolute)?;
        self.root
            .ensure_parent_directories(&self.relative_components)?;
        // Revalidate after directory creation so the leaf and every component
        // are checked against the now-existing directory state.
        self.root.verify_existing_prefix()?;
        self.root
            .verify_destination_chain(&self.relative_components, &self.absolute)?;
        let parent =
            self.absolute
                .parent()
                .ok_or_else(|| CapturePathError::InvalidRequestedPath {
                    path: self.absolute.clone(),
                    reason: "destination has no parent directory".to_string(),
                })?;
        let parent_canonical = fs::canonicalize(parent).map_err(|error| CapturePathError::Io {
            path: parent.to_path_buf(),
            action: "canonicalize capture destination parent",
            error,
        })?;
        if !parent_canonical.starts_with(&self.root.workspace_root) {
            return Err(CapturePathError::OutsideWorkspace {
                path: parent.to_path_buf(),
            });
        }
        let temp_path = parent.join(self.temp_file_name_for_process(std::process::id()));
        // Ensure temp does not coincide with the destination (defensive; temp
        // names start with "." and include ".tmp-<pid>").
        if temp_path == self.absolute {
            return Err(CapturePathError::TempCollision { path: temp_path });
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(_file) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(CapturePathError::TempCollision { path: temp_path });
            }
            Err(error) => {
                return Err(CapturePathError::Io {
                    path: temp_path,
                    action: "create capture temp file",
                    error,
                });
            }
        }
        let meta = fs::symlink_metadata(&temp_path).map_err(|error| CapturePathError::Io {
            path: temp_path.clone(),
            action: "capture temp metadata",
            error,
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            let _ = fs::remove_file(&temp_path);
            return Err(CapturePathError::TempNotRegularFile { path: temp_path });
        }
        Ok(CaptureTemp {
            path: temp_path,
            artifact: self.clone(),
            finalized: false,
        })
    }
}

/// Guard-created same-directory temp file. Bevy's `save_to_disk` target path
/// comes only from [`CaptureTemp::path`]; [`CaptureTemp::finalize`] verifies
/// and atomically renames it to the validated [`CaptureArtifact`] destination.
#[derive(Debug)]
pub struct CaptureTemp {
    path: PathBuf,
    artifact: CaptureArtifact,
    finalized: bool,
}

impl CaptureTemp {
    /// Guarded temp file path (same directory as the destination, `.png`
    /// extension preserved for `save_to_disk`).
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn artifact(&self) -> &CaptureArtifact {
        &self.artifact
    }

    /// Verify the temp file is a regular non-empty file, revalidate the
    /// destination (rejecting a destination symlink/directory planted after
    /// preparation), then atomically rename temp -> destination.
    ///
    /// On any failure the temp file created by this guard is removed (only
    /// the exact guarded temp path); existing destination paths are untouched.
    pub fn finalize(mut self) -> Result<(), CapturePathError> {
        // Revalidate the whole chain immediately before rename; this rejects a
        // destination leaf symlink/directory or ancestor symlink even if
        // planted after prepare().
        self.artifact.revalidate()?;
        let meta = match fs::symlink_metadata(&self.path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(CapturePathError::TempMissingOrEmpty {
                    path: self.path.clone(),
                });
            }
            Err(error) => {
                return Err(CapturePathError::Io {
                    path: self.path.clone(),
                    action: "capture temp metadata",
                    error,
                });
            }
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(CapturePathError::TempNotRegularFile {
                path: self.path.clone(),
            });
        }
        if meta.len() == 0 {
            return Err(CapturePathError::TempMissingOrEmpty {
                path: self.path.clone(),
            });
        }
        let destination = &self.artifact.absolute;
        match fs::rename(&self.path, destination) {
            Ok(()) => {
                self.finalized = true;
            }
            Err(error) => {
                return Err(CapturePathError::Io {
                    path: destination.clone(),
                    action: "atomic rename capture temp to destination",
                    error,
                });
            }
        }
        let dest_meta = fs::metadata(destination).map_err(|error| CapturePathError::Io {
            path: destination.clone(),
            action: "final capture metadata",
            error,
        })?;
        if !dest_meta.is_file() || dest_meta.len() == 0 {
            return Err(CapturePathError::DestinationNotRegularFile {
                path: destination.clone(),
            });
        }
        Ok(())
    }
}

impl Drop for CaptureTemp {
    fn drop(&mut self) {
        if self.finalized {
            return;
        }
        // Clean up only the exact guarded temp path created by prepare() and
        // only if it is still a regular non-symlink file (never follow or
        // delete anything else).
        if let Ok(meta) = fs::symlink_metadata(&self.path) {
            let file_type = meta.file_type();
            if file_type.is_file() && !file_type.is_symlink() {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use d2s_classic_assets::{sha256_bytes, to_hex};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    // Minimal valid 1x1 RGBA PNG (8-bit, non-interlaced).
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60,
        0x60, 0xf8, 0xcf, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    struct TestWorkspace {
        base: PathBuf,
        workspace: PathBuf,
    }

    impl TestWorkspace {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "d2s-bevy-capture-{tag}-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&base);
            let workspace = base.join("workspace");
            fs::create_dir_all(&workspace).unwrap();
            fs::create_dir_all(workspace.join(".git")).unwrap();
            fs::write(workspace.join("Cargo.toml"), "[workspace]\n").unwrap();
            fs::write(workspace.join(".gitignore"), "**/.local/\n").unwrap();
            Self { base, workspace }
        }

        fn canonical_workspace(&self) -> PathBuf {
            fs::canonicalize(&self.workspace).unwrap()
        }

        fn outside(&self) -> PathBuf {
            let outside = self.base.join("outside");
            fs::create_dir_all(&outside).unwrap();
            outside
        }
    }

    impl Drop for TestWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[cfg(unix)]
    fn symlink(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    fn root(ws: &TestWorkspace) -> CaptureArtifactRoot {
        CaptureArtifactRoot::from_workspace_root(&ws.workspace).unwrap()
    }

    #[test]
    fn workspace_checks_require_markers_and_gitignore() {
        let ws = TestWorkspace::new("markers");
        let good = root(&ws);
        assert_eq!(
            good.artifact_root(),
            ws.canonical_workspace().join(".local/artifacts")
        );
        assert!(
            !ws.workspace.join(".local").exists(),
            "validation must not create dirs"
        );

        // Missing .git marker.
        fs::remove_dir_all(ws.workspace.join(".git")).unwrap();
        assert!(matches!(
            CaptureArtifactRoot::from_workspace_root(&ws.workspace),
            Err(CapturePathError::WorkspaceMarkerMissing { .. })
        ));
        fs::create_dir_all(ws.workspace.join(".git")).unwrap();

        // Missing .gitignore.
        fs::remove_file(ws.workspace.join(".gitignore")).unwrap();
        assert!(matches!(
            CaptureArtifactRoot::from_workspace_root(&ws.workspace),
            Err(CapturePathError::GitignoreMissing { .. })
        ));
        // .gitignore that does not cover .local.
        fs::write(ws.workspace.join(".gitignore"), "target/\n").unwrap();
        assert!(matches!(
            CaptureArtifactRoot::from_workspace_root(&ws.workspace),
            Err(CapturePathError::ArtifactRootNotGitignored { .. })
        ));
        fs::write(ws.workspace.join(".gitignore"), "**/.local/\n").unwrap();

        // Explicit artifact root cannot be absolute, .git, or workspace root.
        assert!(matches!(
            CaptureArtifactRoot::from_workspace_root_with_artifact_root(
                &ws.workspace,
                Path::new("/tmp/artifacts")
            ),
            Err(CapturePathError::InvalidArtifactRoot { .. })
        ));
        assert!(matches!(
            CaptureArtifactRoot::from_workspace_root_with_artifact_root(
                &ws.workspace,
                Path::new(".git/artifacts")
            ),
            Err(CapturePathError::ForbiddenGitComponent { .. })
        ));
        assert!(matches!(
            CaptureArtifactRoot::from_workspace_root_with_artifact_root(
                &ws.workspace,
                Path::new(".")
            ),
            Err(CapturePathError::InvalidArtifactRoot { .. })
        ));
        // Custom gitignored root works when ignored.
        fs::write(ws.workspace.join(".gitignore"), ".output/\n").unwrap();
        let custom = CaptureArtifactRoot::from_workspace_root_with_artifact_root(
            &ws.workspace,
            Path::new(".output/artifacts"),
        )
        .unwrap();
        assert_eq!(
            custom.artifact_root(),
            ws.canonical_workspace().join(".output/artifacts")
        );
    }

    #[test]
    fn nonexistent_artifact_root_validation_and_absolute_path_preserve_filename() {
        let ws = TestWorkspace::new("nonexistent");
        let root = root(&ws);
        let artifact = root
            .artifact(Path::new(".local/artifacts/classic-probe.png"))
            .unwrap();
        assert_eq!(artifact.file_name(), "classic-probe.png");
        assert_eq!(
            artifact.path(),
            ws.canonical_workspace()
                .join(".local/artifacts/classic-probe.png")
        );
        assert!(!ws.workspace.join(".local").exists());
        assert!(!ws.base.join("outside").exists());

        let absolute = ws
            .canonical_workspace()
            .join(".local/artifacts/absolute-name.png");
        let artifact_abs = root.artifact(&absolute).unwrap();
        assert_eq!(artifact_abs.file_name(), "absolute-name.png");
        assert_eq!(artifact_abs.path(), absolute);
        assert!(!ws.workspace.join(".local").exists());

        // Existing real `.local` + `.local/artifacts` directories are accepted
        // by both root construction and artifact validation without writes.
        std::fs::create_dir_all(ws.workspace.join(".local/artifacts")).unwrap();
        let existing_root = CaptureArtifactRoot::from_workspace_root(&ws.workspace).unwrap();
        let existing_artifact = existing_root
            .artifact(Path::new(".local/artifacts/existing-root.png"))
            .unwrap();
        assert_eq!(
            existing_artifact.path(),
            ws.canonical_workspace()
                .join(".local/artifacts/existing-root.png")
        );
        assert!(!existing_artifact.path().exists());
        let entries: Vec<_> = fs::read_dir(ws.workspace.join(".local/artifacts"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(entries.is_empty(), "validation must not create files");
    }

    #[test]
    fn adversarial_path_denials_do_not_create_anything() {
        let ws = TestWorkspace::new("denials");
        let root = root(&ws);
        let canonical = ws.canonical_workspace();
        let cases: Vec<(PathBuf, bool)> = vec![
            (PathBuf::from(".git/review-should-not-write.png"), true),
            (canonical.join(".git/review-should-not-write.png"), true),
            (PathBuf::from("legacy/out.png"), false),
            (PathBuf::from(".local/imports/out.png"), false),
            (PathBuf::from("snapshot/out.png"), false),
            (PathBuf::from("Cargo.toml"), false),
            (PathBuf::from("../escape.png"), false),
            (PathBuf::from(".local/artifacts/../escape.png"), false),
            (
                PathBuf::from(".local/artifacts/sub/../../escape.png"),
                false,
            ),
            (PathBuf::from(".local/artifacts/.git/out.png"), true),
            (PathBuf::from(".local/artifacts"), false),
            (PathBuf::from(".local"), false),
            (PathBuf::from("."), false),
            (canonical.clone(), false),
            (canonical.join(".local/artifacts"), false),
            (canonical.join(".local/artifacts/out.jpg"), false),
            (PathBuf::from(".local/artifacts/out.jpg"), false),
            (PathBuf::from(".local/artifacts/"), false),
            (ws.base.join("elsewhere/out.png"), false),
            (PathBuf::from("/tmp/elsewhere-out.png"), false),
        ];
        for (case, expect_git) in cases {
            let result = root.artifact(&case);
            assert!(result.is_err(), "expected denial for {}", case.display());
            if expect_git {
                assert!(
                    matches!(result, Err(CapturePathError::ForbiddenGitComponent { .. })),
                    "expected forbidden .git denial for {}",
                    case.display()
                );
            }
        }
        // No files or directories were created by any rejected request.
        assert!(!ws.workspace.join(".local").exists());
        assert!(
            !ws.workspace
                .join(".git/review-should-not-write.png")
                .exists()
        );
        assert!(!ws.workspace.join("legacy").exists());
        assert!(!ws.base.join("elsewhere").exists());
    }

    #[cfg(unix)]
    #[test]
    fn planted_parent_and_leaf_symlinks_are_rejected_without_writes() {
        let ws = TestWorkspace::new("symlinks");
        let root = root(&ws);
        let outside = ws.outside();
        let secret = outside.join("secret.txt");
        fs::write(&secret, b"OUTSIDE-SECRET-SENTINEL").unwrap();
        let secret_before = fs::read(&secret).unwrap();

        // Parent directory symlink: .local -> outside.
        let parent_link = ws.workspace.join(".local");
        symlink(&outside, &parent_link);
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::SymlinkComponent { .. })
        ));
        assert!(!outside.join("artifacts/shot.png").exists());
        assert_eq!(fs::read(&secret).unwrap(), secret_before);
        fs::remove_file(&parent_link).unwrap();

        // Artifact root itself symlinked to outside.
        fs::create_dir_all(ws.workspace.join(".local")).unwrap();
        let artifacts_link = ws.workspace.join(".local/artifacts");
        symlink(&outside, &artifacts_link);
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::SymlinkComponent { .. })
        ));
        assert!(!outside.join("shot.png").exists());
        fs::remove_file(&artifacts_link).unwrap();

        // Dangling parent symlink.
        let dangling_target = outside.join("does-not-exist-dir");
        symlink(&dangling_target, &artifacts_link);
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::SymlinkComponent { .. })
        ));
        assert!(!dangling_target.exists());
        fs::remove_file(&artifacts_link).unwrap();

        // Leaf symlink to external secret.
        fs::create_dir_all(&artifacts_link).unwrap();
        let dest = artifacts_link.join("shot.png");
        symlink(&secret, &dest);
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::DestinationSymlink { .. })
        ));
        assert_eq!(fs::read(&secret).unwrap(), secret_before);
        fs::remove_file(&dest).unwrap();

        // Leaf symlink to pack source file.
        let pack_dir = ws.workspace.join(".local/imports/pack");
        fs::create_dir_all(&pack_dir).unwrap();
        let pack_source = pack_dir.join("tiles.json");
        fs::write(&pack_source, b"PACK-SOURCE-SENTINEL").unwrap();
        let pack_before = fs::read(&pack_source).unwrap();
        symlink(&pack_source, &dest);
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::DestinationSymlink { .. })
        ));
        assert_eq!(fs::read(&pack_source).unwrap(), pack_before);
        fs::remove_file(&dest).unwrap();

        // Dangling leaf symlink.
        symlink(&outside.join("missing-target.png"), &dest);
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::DestinationSymlink { .. })
        ));
        fs::remove_file(&dest).unwrap();

        // Existing leaf directory is rejected and prepare never renames over it.
        fs::create_dir(&dest).unwrap();
        let result = root.artifact(Path::new(".local/artifacts/shot.png"));
        assert!(matches!(
            result,
            Err(CapturePathError::DestinationIsDirectory { .. })
        ));
        fs::remove_dir(&dest).unwrap();
    }

    #[test]
    fn finalize_writes_valid_png_replaces_regular_file_and_cleans_temp() {
        let ws = TestWorkspace::new("finalize");
        let root = root(&ws);
        let artifact = root
            .artifact(Path::new(".local/artifacts/classic-probe.png"))
            .unwrap();
        let temp = artifact.prepare().unwrap();
        assert_eq!(temp.path().parent(), artifact.path().parent());
        assert_eq!(
            temp.path().extension().and_then(|ext| ext.to_str()),
            Some("png")
        );
        assert_ne!(temp.path(), artifact.path());
        let temp_path = temp.path().to_path_buf();
        fs::write(temp.path(), TINY_PNG).unwrap();
        temp.finalize().unwrap();
        let bytes = fs::read(artifact.path()).unwrap();
        assert_eq!(bytes, TINY_PNG);
        assert_eq!(
            to_hex(&sha256_bytes(&bytes)),
            to_hex(&sha256_bytes(TINY_PNG))
        );
        assert!(!temp_path.exists(), "temp must be gone after rename");

        // Existing regular destination is overwritten by the next capture.
        fs::write(artifact.path(), b"OLD-REGULAR-CONTENT").unwrap();
        let temp2 = artifact.prepare().unwrap();
        fs::write(temp2.path(), TINY_PNG).unwrap();
        temp2.finalize().unwrap();
        assert_eq!(fs::read(artifact.path()).unwrap(), TINY_PNG);
        // Only the destination file remains in the artifact directory.
        let entries: Vec<_> = fs::read_dir(artifact.path().parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn temp_collision_and_failure_cleanup_only_touch_self_created_temp() {
        let ws = TestWorkspace::new("collision");
        let root = root(&ws);
        let artifact = root
            .artifact(Path::new(".local/artifacts/classic-probe.png"))
            .unwrap();
        // Create the directories, then plant the exact temp path for this pid.
        let temp = artifact.prepare().unwrap();
        let temp_path = temp.path().to_path_buf();
        drop(temp); // cleans self-created temp
        assert!(!temp_path.exists());
        fs::write(&temp_path, b"COLLISION-SENTINEL").unwrap();
        let result = artifact.prepare();
        assert!(matches!(
            result,
            Err(CapturePathError::TempCollision { .. })
        ));
        assert_eq!(fs::read(&temp_path).unwrap(), b"COLLISION-SENTINEL");
        assert!(!artifact.path().exists());
        fs::remove_file(&temp_path).unwrap();

        // Drop without finalize removes only the self-created temp.
        let temp = artifact.prepare().unwrap();
        let owned_temp = temp.path().to_path_buf();
        assert!(owned_temp.exists());
        drop(temp);
        assert!(!owned_temp.exists());
        assert!(!artifact.path().exists());

        // Dest directory planted after prepare: finalize rejects, cleans temp,
        // and leaves the directory untouched (never silently renames over it).
        let temp = artifact.prepare().unwrap();
        fs::write(temp.path(), TINY_PNG).unwrap();
        fs::create_dir(artifact.path()).unwrap();
        let result = temp.finalize();
        assert!(matches!(
            result,
            Err(CapturePathError::DestinationIsDirectory { .. })
        ));
        assert!(artifact.path().is_dir());
        let entries: Vec<_> = fs::read_dir(artifact.path().parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1, "temp cleaned; only planted dir remains");
        fs::remove_dir(artifact.path()).unwrap();

        // Empty temp (save_to_disk failure) is rejected and cleaned.
        let temp = artifact.prepare().unwrap();
        let temp_path = temp.path().to_path_buf();
        fs::write(temp.path(), b"").unwrap();
        let result = temp.finalize();
        assert!(matches!(
            result,
            Err(CapturePathError::TempMissingOrEmpty { .. })
        ));
        assert!(!temp_path.exists());
        assert!(!artifact.path().exists());
    }

    #[cfg(unix)]
    #[test]
    fn finalize_rechecks_leaf_symlink_planted_after_prepare() {
        let ws = TestWorkspace::new("late-symlink");
        let root = root(&ws);
        let artifact = root
            .artifact(Path::new(".local/artifacts/shot.png"))
            .unwrap();
        let temp = artifact.prepare().unwrap();
        fs::write(temp.path(), TINY_PNG).unwrap();
        let secret = ws.outside().join("secret.txt");
        fs::write(&secret, b"SECRET-UNCHANGED").unwrap();
        symlink(&secret, artifact.path());
        let result = temp.finalize();
        assert!(matches!(
            result,
            Err(CapturePathError::DestinationSymlink { .. })
        ));
        assert_eq!(fs::read(&secret).unwrap(), b"SECRET-UNCHANGED");
        assert_eq!(fs::read_link(artifact.path()).unwrap(), secret);
        // Cleanup self temp; leaf symlink remains.
        let temp_count = fs::read_dir(artifact.path().parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(temp_count, 0);
    }

    #[test]
    fn ensure_outside_pack_root_rejects_pack_ancestors() {
        let ws = TestWorkspace::new("pack-root");
        let root = root(&ws);
        let artifact = root
            .artifact(Path::new(".local/artifacts/shot.png"))
            .unwrap();
        // Pack root `.local` contains the artifact destination -> rejected.
        fs::create_dir_all(ws.workspace.join(".local")).unwrap();
        assert!(matches!(
            artifact.ensure_outside_pack_root(&ws.workspace.join(".local")),
            Err(CapturePathError::DestinationInsidePackRoot { .. })
        ));
        // Pack root `.local/imports/snapshot` does not -> allowed.
        let pack = ws.workspace.join(".local/imports/snapshot");
        fs::create_dir_all(&pack).unwrap();
        artifact.ensure_outside_pack_root(&pack).unwrap();
    }
}
