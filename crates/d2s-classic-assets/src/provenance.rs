//! Pack provenance, explicit root selection and bounded local reads.
//!
//! A classic snapshot is usable only with a verified provenance document:
//! the probe must describe a Classic snapshot, the run must have completed
//! with exit code 0 and no error, and the manifest integrity checks must pass.
//! Every top-level manifest read is bound to its recorded byte size and
//! SHA-256; media reads must fall under a retained media group recorded in
//! provenance. Nothing here hardcodes a home directory or eagerly loads a
//! media tree.
//!
//! # Filesystem containment and root-mutation contract
//!
//! The selected snapshot root is canonicalized when [`LocalClassicPack`] is
//! opened and must be an existing directory. Every nested read walks the
//! validated relative components under that canonical root:
//!
//! 1. each component is checked with `symlink_metadata`; any symlink (file,
//!    directory or dangling) fails with [`ClassicAssetError::SymlinkNotAllowed`]
//!    before bytes are read or hashes checked;
//! 2. intermediate components must be real directories and the final
//!    component must be a real regular file; missing paths are
//!    `MissingRequiredContent` and other file types are typed failures;
//! 3. the resolved path is canonicalized and must remain inside the canonical
//!    root (`PathEscapesRoot` otherwise);
//! 4. the file is opened, rechecked for regular-file type and size, read
//!    through a bounded handle, and (for manifests or paths carrying a
//!    provenance digest) SHA-256 verified on the exact bytes returned.
//!
//! **Mutation/race contract:** a trusted local player pack is assumed to be
//! immutable for the lifetime of reads. The checks above reject existing
//! symlink regressions visibly before content is returned or hashes accepted.
//! They are not atomic against a hostile process that concurrently replaces a
//! checked directory/file component between `symlink_metadata`/`canonicalize`
//! and `open` (std-only Rust without per-component `openat`/`openat2` handles
//! cannot close that race). This crate does not claim concurrent races can
//! never happen; callers that cannot guarantee an immutable root must add an
//! OS-enforced immutable root/namespace or a stronger handle-based opener.

use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::ClassicAssetError;
use crate::path::AssetRelPath;

/// Recorded size and SHA-256 of a source manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceDigest {
    pub bytes: u64,
    pub sha256: [u8; 32],
}

impl SourceDigest {
    pub fn sha256_hex(&self) -> String {
        to_hex(&self.sha256)
    }
}

/// Verified provenance for one classic snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackProvenance {
    probe: String,
    build: String,
    manifests: BTreeMap<AssetRelPath, SourceDigest>,
    media_roots: Vec<AssetRelPath>,
}

impl PackProvenance {
    /// Parse and verify a provenance document (`provenance.json`).
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, ClassicAssetError> {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|error| ClassicAssetError::UnverifiedPack {
                reason: format!("provenance is not valid JSON: {error}"),
            })?;
        let root = value
            .as_object()
            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                reason: "provenance document is not an object".to_string(),
            })?;

        let probe = root
            .get("probe")
            .and_then(Value::as_str)
            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                reason: "provenance probe is missing".to_string(),
            })?
            .to_string();
        if !probe.to_ascii_lowercase().contains("classic") {
            return Err(ClassicAssetError::UnverifiedPack {
                reason: "provenance probe is not a Classic snapshot".to_string(),
            });
        }

        let build = root
            .get("build_pin")
            .and_then(Value::as_object)
            .and_then(|pin| pin.get("build"))
            .and_then(Value::as_str)
            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                reason: "provenance build_pin.build is missing".to_string(),
            })?
            .to_string();

        let run_status = root
            .get("run_status")
            .and_then(Value::as_object)
            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                reason: "provenance run_status is missing".to_string(),
            })?;
        if run_status.get("exitCode").and_then(Value::as_i64) != Some(0) {
            return Err(ClassicAssetError::UnverifiedPack {
                reason: "provenance run_status.exitCode is not 0".to_string(),
            });
        }
        if run_status
            .get("error")
            .is_some_and(|error| !error.is_null())
        {
            return Err(ClassicAssetError::UnverifiedPack {
                reason: "provenance run_status.error is set".to_string(),
            });
        }

        let checks = root
            .get("checks")
            .and_then(Value::as_object)
            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                reason: "provenance checks are missing".to_string(),
            })?;
        for key in [
            "all_selected_manifests_present_and_valid_json",
            "all_selected_pinned_manifest_names_match",
        ] {
            if checks.get(key).and_then(Value::as_bool) != Some(true) {
                return Err(ClassicAssetError::UnverifiedPack {
                    reason: format!("provenance check {key} is not true"),
                });
            }
        }

        let parts = root.get("parts").and_then(Value::as_array).ok_or_else(|| {
            ClassicAssetError::UnverifiedPack {
                reason: "provenance parts are missing".to_string(),
            }
        })?;
        if parts.is_empty() {
            return Err(ClassicAssetError::UnverifiedPack {
                reason: "provenance parts is empty".to_string(),
            });
        }

        let mut manifests = BTreeMap::new();
        let mut media_roots = Vec::new();
        for part in parts {
            let part_obj = part
                .as_object()
                .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                    reason: "provenance part entry is not an object".to_string(),
                })?;
            if let Some(entries) = part_obj.get("manifests").and_then(Value::as_array) {
                for entry in entries {
                    let entry =
                        entry
                            .as_object()
                            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                                reason: "provenance manifest entry is not an object".to_string(),
                            })?;
                    let path_raw = entry.get("path").and_then(Value::as_str).ok_or_else(|| {
                        ClassicAssetError::UnverifiedPack {
                            reason: "provenance manifest entry is missing path".to_string(),
                        }
                    })?;
                    let path = AssetRelPath::parse(path_raw).map_err(|error| {
                        ClassicAssetError::UnverifiedPack {
                            reason: format!(
                                "provenance manifest path {path_raw:?} is invalid: {error}"
                            ),
                        }
                    })?;
                    let bytes = entry.get("bytes").and_then(Value::as_u64).ok_or_else(|| {
                        ClassicAssetError::UnverifiedPack {
                            reason: format!("provenance manifest {path} is missing bytes"),
                        }
                    })?;
                    let sha_raw = entry.get("sha256").and_then(Value::as_str).ok_or_else(|| {
                        ClassicAssetError::UnverifiedPack {
                            reason: format!("provenance manifest {path} is missing sha256"),
                        }
                    })?;
                    let sha256 =
                        parse_hex_32(sha_raw).ok_or_else(|| ClassicAssetError::UnverifiedPack {
                            reason: format!("provenance manifest {path} has invalid sha256"),
                        })?;
                    let digest = SourceDigest { bytes, sha256 };
                    if let Some(previous) = manifests.insert(path.clone(), digest)
                        && previous != digest
                    {
                        return Err(ClassicAssetError::UnverifiedPack {
                            reason: format!(
                                "provenance contains conflicting hashes for manifest {path}"
                            ),
                        });
                    }
                }
            }
            if let Some(media) = part_obj.get("media").and_then(Value::as_array) {
                for entry in media {
                    let entry =
                        entry
                            .as_object()
                            .ok_or_else(|| ClassicAssetError::UnverifiedPack {
                                reason: "provenance media entry is not an object".to_string(),
                            })?;
                    let path_raw = entry.get("path").and_then(Value::as_str).ok_or_else(|| {
                        ClassicAssetError::UnverifiedPack {
                            reason: "provenance media entry is missing path".to_string(),
                        }
                    })?;
                    let path = AssetRelPath::parse(path_raw).map_err(|error| {
                        ClassicAssetError::UnverifiedPack {
                            reason: format!(
                                "provenance media root {path_raw:?} is invalid: {error}"
                            ),
                        }
                    })?;
                    let files = entry.get("files").and_then(Value::as_u64).unwrap_or(0);
                    if files > 0 && !media_roots.contains(&path) {
                        media_roots.push(path);
                    }
                }
            }
        }
        if manifests.is_empty() || media_roots.is_empty() {
            return Err(ClassicAssetError::UnverifiedPack {
                reason: "provenance retains no hashed manifests or media roots".to_string(),
            });
        }
        Ok(Self {
            probe,
            build,
            manifests,
            media_roots,
        })
    }

    pub fn probe(&self) -> &str {
        &self.probe
    }

    pub fn build(&self) -> &str {
        &self.build
    }

    /// Recorded digest for a top-level manifest; `MissingHash` when absent.
    pub fn manifest_digest(&self, path: &AssetRelPath) -> Result<SourceDigest, ClassicAssetError> {
        self.manifests
            .get(path)
            .copied()
            .ok_or_else(|| ClassicAssetError::MissingHash { path: path.clone() })
    }

    /// Check that bytes match the recorded manifest size and SHA-256.
    pub fn verify_manifest_bytes(
        &self,
        path: &AssetRelPath,
        bytes: &[u8],
    ) -> Result<(), ClassicAssetError> {
        let digest = self.manifest_digest(path)?;
        let actual = sha256_bytes(bytes);
        if digest.bytes != bytes.len() as u64 || digest.sha256 != actual {
            return Err(ClassicAssetError::HashMismatch {
                path: path.clone(),
                expected: digest.sha256_hex(),
                actual: to_hex(&actual),
            });
        }
        Ok(())
    }

    /// Whether a media path falls under a retained provenance media root.
    pub fn is_retained(&self, path: &AssetRelPath) -> bool {
        self.media_roots.iter().any(|root| path.starts_with(root))
    }

    /// Ensure a media path is under a retained media group, otherwise
    /// `MissingRetained` (the snapshot explicitly excluded that group).
    pub fn ensure_retained(&self, path: &AssetRelPath) -> Result<(), ClassicAssetError> {
        if self.is_retained(path) {
            Ok(())
        } else {
            Err(ClassicAssetError::MissingRetained { path: path.clone() })
        }
    }

    pub fn media_roots(&self) -> &[AssetRelPath] {
        &self.media_roots
    }
}

/// A local snapshot root plus verified provenance, with bounded reads.
///
/// Native-only: this type performs filesystem reads and is not compiled for
/// `wasm32`; use [`crate::MemoryClassicPack`] for a pure in-memory reader.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub struct LocalClassicPack {
    root: PathBuf,
    provenance: PackProvenance,
}

#[cfg(not(target_arch = "wasm32"))]
impl LocalClassicPack {
    /// Open an explicit local snapshot root and provenance file.
    ///
    /// The root and provenance path are chosen by the host (CLI/environment);
    /// no home-directory guess is made. Missing provenance is an explicit
    /// `UnverifiedPack`.
    pub fn open(root: &Path, provenance_path: &Path) -> Result<Self, ClassicAssetError> {
        let bytes =
            fs::read(provenance_path).map_err(|error| ClassicAssetError::UnverifiedPack {
                reason: format!(
                    "provenance {} could not be read: {error}",
                    provenance_path.display()
                ),
            })?;
        Self::from_provenance_bytes(root, &bytes)
    }

    /// Open a pack from already-read provenance bytes.
    ///
    /// The selected root must exist, be a directory and is canonicalized
    /// immediately; all later reads resolve under that canonical root.
    pub fn from_provenance_bytes(
        root: &Path,
        provenance_bytes: &[u8],
    ) -> Result<Self, ClassicAssetError> {
        let provenance = PackProvenance::from_json_bytes(provenance_bytes)?;
        let canonical_root =
            fs::canonicalize(root).map_err(|error| ClassicAssetError::UnverifiedPack {
                reason: format!(
                    "pack root {} could not be canonicalized: {error}",
                    root.display()
                ),
            })?;
        let metadata =
            fs::metadata(&canonical_root).map_err(|error| ClassicAssetError::UnverifiedPack {
                reason: format!(
                    "pack root {} metadata could not be read: {error}",
                    canonical_root.display()
                ),
            })?;
        if !metadata.is_dir() {
            return Err(ClassicAssetError::UnverifiedPack {
                reason: format!("pack root {} is not a directory", canonical_root.display()),
            });
        }
        Ok(Self {
            root: canonical_root,
            provenance,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn provenance(&self) -> &PackProvenance {
        &self.provenance
    }

    /// Read a top-level manifest bounded by `max_bytes`, verifying its
    /// provenance SHA-256 and byte size.
    pub fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        let digest = self.provenance.manifest_digest(rel)?;
        if digest.bytes > max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: max_bytes,
                actual: digest.bytes,
            });
        }
        let bytes = self.read_bounded(rel, max_bytes)?;
        self.provenance.verify_manifest_bytes(rel, &bytes)?;
        Ok(bytes)
    }

    /// Read a retained media file bounded by `max_bytes`.
    ///
    /// Paths outside retained provenance media groups fail with
    /// `MissingRetained`; absent files fail with `MissingRequiredContent`. If
    /// provenance also records a manifest digest for this exact path, it is
    /// verified.
    pub fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.provenance.ensure_retained(rel)?;
        let bytes = self.read_bounded(rel, max_bytes)?;
        if self.provenance.manifests.contains_key(rel) {
            self.provenance.verify_manifest_bytes(rel, &bytes)?;
        }
        Ok(bytes)
    }

    fn read_bounded(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        let components: Vec<&str> = rel.components().collect();
        let mut current = self.root.clone();
        for (index, component) in components.iter().enumerate() {
            current.push(component);
            let metadata = match fs::symlink_metadata(&current) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ClassicAssetError::MissingRequiredContent { path: rel.clone() });
                }
                Err(source) => {
                    return Err(ClassicAssetError::Io {
                        path: current.display().to_string(),
                        source,
                    });
                }
            };
            let file_type = metadata.file_type();
            if file_type.is_symlink() {
                return Err(ClassicAssetError::SymlinkNotAllowed {
                    path: rel.clone(),
                    component: (*component).to_string(),
                });
            }
            let is_last = index + 1 == components.len();
            if is_last {
                if !file_type.is_file() {
                    return Err(ClassicAssetError::NotRegularFile {
                        path: rel.clone(),
                        kind: describe_file_type(&file_type),
                    });
                }
            } else if !file_type.is_dir() {
                return Err(ClassicAssetError::NotDirectory {
                    path: rel.clone(),
                    component: (*component).to_string(),
                });
            }
        }

        let canonical = fs::canonicalize(&current).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => {
                ClassicAssetError::MissingRequiredContent { path: rel.clone() }
            }
            _ => ClassicAssetError::Io {
                path: current.display().to_string(),
                source: error,
            },
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(ClassicAssetError::PathEscapesRoot { path: rel.clone() });
        }

        let file = match fs::File::open(&canonical) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ClassicAssetError::MissingRequiredContent { path: rel.clone() });
            }
            Err(source) => {
                return Err(ClassicAssetError::Io {
                    path: canonical.display().to_string(),
                    source,
                });
            }
        };
        let opened_meta = file.metadata().map_err(|source| ClassicAssetError::Io {
            path: canonical.display().to_string(),
            source,
        })?;
        if !opened_meta.is_file() {
            return Err(ClassicAssetError::NotRegularFile {
                path: rel.clone(),
                kind: describe_file_type(&opened_meta.file_type()),
            });
        }
        if opened_meta.len() > max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: max_bytes,
                actual: opened_meta.len(),
            });
        }

        // Post-open containment recheck is a visible defense for roots mutated
        // during this call; it is not an atomic guarantee (see module docs).
        if let Ok(post_canonical) = fs::canonicalize(&current)
            && !post_canonical.starts_with(&self.root)
        {
            return Err(ClassicAssetError::PathEscapesRoot { path: rel.clone() });
        }

        let mut limited = file.take(max_bytes.saturating_add(1));
        let mut bytes = Vec::new();
        limited
            .read_to_end(&mut bytes)
            .map_err(|source| ClassicAssetError::Io {
                path: canonical.display().to_string(),
                source,
            })?;
        if bytes.len() as u64 > max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: max_bytes,
                actual: bytes.len() as u64,
            });
        }
        Ok(bytes)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn describe_file_type(file_type: &fs::FileType) -> &'static str {
    if file_type.is_dir() {
        "directory"
    } else if file_type.is_file() {
        "regular file"
    } else if file_type.is_symlink() {
        "symlink"
    } else {
        "other non-regular file"
    }
}

/// Compute SHA-256 of bytes.
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

/// Lower-case hex for a digest.
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn parse_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, chunk) in hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let high = hex_nibble(chunk[0])?;
        let low = hex_nibble(chunk[1])?;
        out[index] = (high << 4) | low;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "d2s-classic-assets-{tag}-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn fixture_provenance(manifests: &[(&str, u64, &str)], media: &[(&str, u64)]) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "probe": "Matching player-owned CLASSIC-install bounded reference snapshot",
            "build_pin": {"build": "20261224.1"},
            "run_status": {"exitCode": 0, "error": null},
            "checks": {
                "all_selected_manifests_present_and_valid_json": true,
                "all_selected_pinned_manifest_names_match": true
            },
            "parts": [{
                "part": "Units",
                "manifests": manifests.iter().map(|(path, bytes, sha)| json!({
                    "path": path, "bytes": bytes, "sha256": sha
                })).collect::<Vec<_>>(),
                "media": media.iter().map(|(path, files)| json!({
                    "path": path, "files": files, "tree_sha256": "00"
                })).collect::<Vec<_>>()
            }]
        }))
        .unwrap()
    }

    #[test]
    fn missing_or_failed_provenance_is_unverified() {
        let no_provenance = LocalClassicPack::open(
            Path::new("/nonexistent"),
            Path::new("/nonexistent/provenance.json"),
        )
        .unwrap_err();
        assert!(matches!(
            no_provenance,
            ClassicAssetError::UnverifiedPack { .. }
        ));

        assert!(matches!(
            PackProvenance::from_json_bytes(b"not json"),
            Err(ClassicAssetError::UnverifiedPack { .. })
        ));

        let mut value: Value = serde_json::from_slice(&fixture_provenance(
            &[("units.json", 1, &"00".repeat(32))],
            &[("sprites/units", 1)],
        ))
        .unwrap();
        value["checks"]["all_selected_manifests_present_and_valid_json"] = json!(false);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(matches!(
            PackProvenance::from_json_bytes(&bytes),
            Err(ClassicAssetError::UnverifiedPack { .. })
        ));

        let mut value: Value = serde_json::from_slice(&fixture_provenance(
            &[("units.json", 1, &"00".repeat(32))],
            &[("sprites/units", 1)],
        ))
        .unwrap();
        value["run_status"]["exitCode"] = json!(1);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(matches!(
            PackProvenance::from_json_bytes(&bytes),
            Err(ClassicAssetError::UnverifiedPack { .. })
        ));

        // Existing root but no provenance file is still an explicit failure.
        let temp = TempDir::new("no-prov");
        assert!(matches!(
            LocalClassicPack::open(temp.path(), &temp.path().join("missing-provenance.json")),
            Err(ClassicAssetError::UnverifiedPack { .. })
        ));
    }

    #[test]
    fn missing_retained_content_and_limits_are_typed_without_writes() {
        let units = b"{\"fallen\":{}}";
        let digest = sha256_bytes(units);
        let hex = to_hex(&digest);
        let temp = TempDir::new("limits");
        let root = temp.path().join("root");
        fs::create_dir_all(&root).unwrap();
        let provenance = fixture_provenance(
            &[("units.json", units.len() as u64, &hex)],
            &[("sprites/units", 25)],
        );
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();
        assert_eq!(pack.root(), fs::canonicalize(&root).unwrap());

        let manifest = AssetRelPath::parse("units.json").unwrap();
        assert!(matches!(
            pack.read_verified_manifest(&manifest, 1),
            Err(ClassicAssetError::LimitExceeded { .. })
        ));
        assert!(matches!(
            pack.read_verified_manifest(&manifest, 1024),
            Err(ClassicAssetError::MissingRequiredContent { .. })
        ));
        let retained = AssetRelPath::parse("sprites/units/fallen-WL.png").unwrap();
        assert!(matches!(
            pack.read_retained_file(&retained, 1024),
            Err(ClassicAssetError::MissingRequiredContent { .. })
        ));
        let excluded = AssetRelPath::parse("sounds/title.wav").unwrap();
        assert!(matches!(
            pack.read_retained_file(&excluded, 1024),
            Err(ClassicAssetError::MissingRetained { .. })
        ));

        // The root is canonicalized at open: a missing root or a non-directory
        // root fails explicitly instead of being remembered lexically.
        assert!(matches!(
            LocalClassicPack::from_provenance_bytes(&temp.path().join("absent"), &provenance),
            Err(ClassicAssetError::UnverifiedPack { .. })
        ));
        write_file(&temp.path().join("a-file"), b"x");
        assert!(matches!(
            LocalClassicPack::from_provenance_bytes(&temp.path().join("a-file"), &provenance),
            Err(ClassicAssetError::UnverifiedPack { .. })
        ));
    }

    #[test]
    fn hashes_missing_hash_and_retention_are_typed() {
        let units = b"{\"fallen\":{}}";
        let digest = sha256_bytes(units);
        let hex = to_hex(&digest);
        let prov = PackProvenance::from_json_bytes(&fixture_provenance(
            &[("units.json", units.len() as u64, &hex)],
            &[("sprites/units", 25), ("sprites/monsters", 10)],
        ))
        .unwrap();

        let path = AssetRelPath::parse("units.json").unwrap();
        prov.verify_manifest_bytes(&path, units).unwrap();
        assert!(matches!(
            prov.verify_manifest_bytes(&path, b"{\"fallen\":1}"),
            Err(ClassicAssetError::HashMismatch { .. })
        ));
        let absent = AssetRelPath::parse("monsters.json").unwrap();
        assert!(matches!(
            prov.verify_manifest_bytes(&absent, b"{}"),
            Err(ClassicAssetError::MissingHash { .. })
        ));

        let retained = AssetRelPath::parse("sprites/units/fallen-WL.png").unwrap();
        prov.ensure_retained(&retained).unwrap();
        let excluded = AssetRelPath::parse("sounds/title.wav").unwrap();
        assert!(matches!(
            prov.ensure_retained(&excluded),
            Err(ClassicAssetError::MissingRetained { .. })
        ));
    }

    #[test]
    fn hashes_verify_on_actual_retained_bytes_and_mismatches_fail() {
        let temp = TempDir::new("verify");
        let root = temp.path().join("root");
        write_file(&root.join("sprites/monsters/data.bin"), b"secret-content");
        let provenance = fixture_provenance(
            &[
                (
                    "sprites/monsters/data.bin",
                    14,
                    &to_hex(&sha256_bytes(b"secret-content")),
                ),
                ("units.json", 2, &to_hex(&sha256_bytes(b"{}"))),
            ],
            &[("sprites/monsters", 1)],
        );
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();
        let retained = AssetRelPath::parse("sprites/monsters/data.bin").unwrap();
        assert_eq!(
            pack.read_retained_file(&retained, 1024).unwrap(),
            b"secret-content"
        );
        // Same path with a different recorded hash must fail visibly.
        let wrong_prov = fixture_provenance(
            &[(
                "sprites/monsters/data.bin",
                14,
                &to_hex(&sha256_bytes(b"different-data")),
            )],
            &[("sprites/monsters", 1)],
        );
        let wrong_pack = LocalClassicPack::from_provenance_bytes(&root, &wrong_prov).unwrap();
        assert!(matches!(
            wrong_pack.read_retained_file(&retained, 1024),
            Err(ClassicAssetError::HashMismatch { .. })
        ));
        let manifest = AssetRelPath::parse("units.json").unwrap();
        assert!(matches!(
            pack.read_verified_manifest(&manifest, 1024),
            Err(ClassicAssetError::MissingRequiredContent { .. })
        ));
    }

    #[test]
    fn root_must_be_a_real_directory_and_selected_root_symlink_canonicalizes() {
        let temp = TempDir::new("root-symlink");
        let real_root = temp.path().join("real-root");
        write_file(&real_root.join("sprites/monsters/normal.png"), b"png-bytes");
        let provenance = fixture_provenance(
            &[("units.json", 2, &to_hex(&sha256_bytes(b"{}")))],
            &[("sprites/monsters", 1)],
        );
        let pack = LocalClassicPack::from_provenance_bytes(&real_root, &provenance).unwrap();
        let rel = AssetRelPath::parse("sprites/monsters/normal.png").unwrap();
        assert_eq!(pack.read_retained_file(&rel, 1024).unwrap(), b"png-bytes");

        #[cfg(unix)]
        {
            let root_link = temp.path().join("root-link");
            std::os::unix::fs::symlink(&real_root, &root_link).unwrap();
            let linked_pack =
                LocalClassicPack::from_provenance_bytes(&root_link, &provenance).unwrap();
            assert_eq!(linked_pack.root(), fs::canonicalize(&real_root).unwrap());
            assert_eq!(
                linked_pack.read_retained_file(&rel, 1024).unwrap(),
                b"png-bytes"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn directory_symlink_to_outside_secret_is_rejected_before_hash_acceptance() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new("dir-symlink");
        let root = temp.path().join("root");
        let outside = temp.path().join("outside-secret");
        let secret = b"OUTSIDE-SECRET-DO-NOT-READ";
        write_file(&outside.join("monsters/secret.png"), secret);
        fs::create_dir_all(&root).unwrap();
        symlink(&outside, root.join("sprites")).unwrap();

        // Provenance hash matches the outside secret; if lexical following
        // happened the read would succeed. It must fail on the symlink first.
        let provenance = fixture_provenance(
            &[(
                "sprites/monsters/secret.png",
                secret.len() as u64,
                &to_hex(&sha256_bytes(secret)),
            )],
            &[("sprites/monsters", 1)],
        );
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();
        let rel = AssetRelPath::parse("sprites/monsters/secret.png").unwrap();
        let err = pack.read_retained_file(&rel, 1024).unwrap_err();
        match err {
            ClassicAssetError::SymlinkNotAllowed { component, .. } => {
                assert_eq!(component, "sprites");
            }
            other => panic!("expected SymlinkNotAllowed, got {other:?}"),
        }
        let manifest_err = pack.read_verified_manifest(&rel, 1024).unwrap_err();
        assert!(matches!(
            manifest_err,
            ClassicAssetError::SymlinkNotAllowed { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn file_symlink_and_dangling_symlink_are_rejected_before_reading() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new("file-symlink");
        let root = temp.path().join("root");
        let outside = temp.path().join("outside-secret.png");
        let secret = b"OUTSIDE-FILE-SECRET";
        write_file(&outside, secret);
        let dir = root.join("sprites/monsters");
        fs::create_dir_all(&dir).unwrap();
        write_file(&dir.join("normal.png"), b"NORMAL");

        symlink(&outside, dir.join("secret.png")).unwrap();
        symlink(
            temp.path().join("does-not-exist.png"),
            dir.join("dangling.png"),
        )
        .unwrap();

        let provenance = fixture_provenance(
            &[(
                "sprites/monsters/secret.png",
                secret.len() as u64,
                &to_hex(&sha256_bytes(secret)),
            )],
            &[("sprites/monsters", 1)],
        );
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();

        // Normal sibling still reads; symlink races/regressions are targeted.
        let normal = AssetRelPath::parse("sprites/monsters/normal.png").unwrap();
        assert_eq!(pack.read_retained_file(&normal, 1024).unwrap(), b"NORMAL");

        let secret_rel = AssetRelPath::parse("sprites/monsters/secret.png").unwrap();
        match pack.read_retained_file(&secret_rel, 1024).unwrap_err() {
            ClassicAssetError::SymlinkNotAllowed { component, .. } => {
                assert_eq!(component, "secret.png");
            }
            other => panic!("expected SymlinkNotAllowed, got {other:?}"),
        }
        assert!(matches!(
            pack.read_verified_manifest(&secret_rel, 1024),
            Err(ClassicAssetError::SymlinkNotAllowed { .. })
        ));

        let dangling_rel = AssetRelPath::parse("sprites/monsters/dangling.png").unwrap();
        match pack.read_retained_file(&dangling_rel, 1024).unwrap_err() {
            ClassicAssetError::SymlinkNotAllowed { component, .. } => {
                assert_eq!(component, "dangling.png");
            }
            other => panic!("expected SymlinkNotAllowed for dangling link, got {other:?}"),
        }
    }

    #[test]
    fn other_file_types_and_intermediate_non_directories_are_typed() {
        let temp = TempDir::new("file-types");
        let root = temp.path().join("root");
        write_file(&root.join("sprites/monsters/normal.png"), b"x");
        fs::create_dir_all(root.join("sprites/monsters/box")).unwrap();
        let provenance = fixture_provenance(
            &[("units.json", 2, &to_hex(&sha256_bytes(b"{}")))],
            &[("sprites/monsters", 4)],
        );
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();

        let dir_rel = AssetRelPath::parse("sprites/monsters/box").unwrap();
        match pack.read_retained_file(&dir_rel, 1024).unwrap_err() {
            ClassicAssetError::NotRegularFile { kind, .. } => assert_eq!(kind, "directory"),
            other => panic!("expected NotRegularFile, got {other:?}"),
        }

        let file_component = AssetRelPath::parse("sprites/monsters/normal.png/child").unwrap();
        match pack.read_retained_file(&file_component, 1024).unwrap_err() {
            ClassicAssetError::NotDirectory { component, .. } => {
                assert_eq!(component, "normal.png");
            }
            other => panic!("expected NotDirectory, got {other:?}"),
        }

        let missing = AssetRelPath::parse("sprites/monsters/missing.png").unwrap();
        assert!(matches!(
            pack.read_retained_file(&missing, 1024),
            Err(ClassicAssetError::MissingRequiredContent { .. })
        ));
    }
}
