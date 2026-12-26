//! Pack provenance, explicit root selection and bounded local reads.
//!
//! A classic snapshot is usable only with a verified provenance document:
//! the probe must describe a Classic snapshot, the run must have completed
//! with exit code 0 and no error, and the manifest integrity checks must pass.
//! Every top-level manifest read is bound to its recorded byte size and
//! SHA-256; media reads must fall under a retained media group recorded in
//! provenance. Nothing here hardcodes a home directory or eagerly loads a
//! media tree.

use std::collections::BTreeMap;
use std::fs;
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
#[derive(Debug, Clone)]
pub struct LocalClassicPack {
    root: PathBuf,
    provenance: PackProvenance,
}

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

    pub fn from_provenance_bytes(
        root: &Path,
        provenance_bytes: &[u8],
    ) -> Result<Self, ClassicAssetError> {
        let provenance = PackProvenance::from_json_bytes(provenance_bytes)?;
        Ok(Self {
            root: root.to_path_buf(),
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
        let path = rel.to_path_under(&self.root);
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ClassicAssetError::MissingRequiredContent { path: rel.clone() });
            }
            Err(source) => {
                return Err(ClassicAssetError::Io {
                    path: path.display().to_string(),
                    source,
                });
            }
        };
        if metadata.len() > max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: max_bytes,
                actual: metadata.len(),
            });
        }
        fs::read(&path).map_err(|source| ClassicAssetError::Io {
            path: path.display().to_string(),
            source,
        })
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
    }

    #[test]
    fn missing_retained_content_and_limits_are_typed_without_writes() {
        let units = b"{\"fallen\":{}}";
        let digest = sha256_bytes(units);
        let hex = to_hex(&digest);
        let prov = PackProvenance::from_json_bytes(&fixture_provenance(
            &[("units.json", units.len() as u64, &hex)],
            &[("sprites/units", 25)],
        ))
        .unwrap();
        // Explicit root that does not exist: retained reads fail visibly and
        // do not create anything.
        let pack = LocalClassicPack::from_provenance_bytes(
            Path::new("/nonexistent-d2s-classic-root"),
            &fixture_provenance(
                &[("units.json", units.len() as u64, &hex)],
                &[("sprites/units", 25)],
            ),
        )
        .unwrap();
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
        let _ = prov;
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
}
