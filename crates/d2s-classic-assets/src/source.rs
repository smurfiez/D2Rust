//! Pure read-only classic pack interface and staged in-memory pack.
//!
//! [`ClassicPackReader`] is the synchronous, read-only seam consumed by the
//! validated asset helpers. [`LocalClassicPack`] implements it natively by
//! delegating to its existing filesystem-guarded reads; the implementation is
//! omitted on `wasm32` together with `LocalClassicPack` so the WASM library
//! compiles no filesystem reader. [`MemoryClassicPack`] is a pure in-memory
//! implementation that compiles on native and `wasm32` and uses no `std::fs`,
//! network, clock or ambient host state.
//!
//! # Staged transport protocol
//!
//! A host drives a `MemoryClassicPack` in explicit phases:
//!
//! 1. [`MemoryClassicPack::from_provenance_bytes`] parses and validates the
//!    provenance document (the exact [`PackProvenance::from_json_bytes`]
//!    method used by the native pack) and applies the configured
//!    [`MemoryPackLimits`].
//! 2. Rust requests only the assets it actually needs. Top-level manifests are
//!    required with [`MemoryClassicPack::require_manifest`] (the path must be
//!    hashed by provenance or `MissingHash` is returned), and retained files
//!    are required with [`MemoryClassicPack::require_retained_file`] (the path
//!    must fall under a retained provenance media root or `MissingRetained` is
//!    returned). Request paths are typed [`AssetRelPath`] values, so absolute
//!    paths, `.`/`..`, percent-encoded traversal, fragments, drive/scheme
//!    prefixes, backslashes and control characters are rejected by the
//!    existing path guard before any transport request exists.
//! 3. The host asks [`MemoryClassicPack::pending_requests`] or
//!    [`MemoryClassicPack::requests`] for the Rust-derived list. Requests are
//!    stably sorted: all required manifests first (by path), then all
//!    requested retained files (by path). The browser/host only fetches paths
//!    from this list; it never invents or rewrites asset paths.
//! 4. Each file is supplied exactly once with
//!    [`MemoryClassicPack::stage_file`]. Bytes are bounded per file and in
//!    total, copied into immutable `Box<[u8]>` storage keyed by the typed path,
//!    and verified immediately when provenance records a manifest digest for
//!    that exact path. A failed supply does not mutate the pack.
//! 5. [`MemoryClassicPack::seal`] is the strict end-to-end commit check: every
//!    requested file (manifests first) must have been supplied, every required
//!    manifest must match its recorded byte count and SHA-256 exactly, every
//!    retained filename must be under a retained provenance media root, and no
//!    unrequested path may be staged. A failed seal is atomic and the host may
//!    resume supplying missing files and retry. A successful seal is
//!    idempotent and freezes the pack: later supplies are typed
//!    `SourceAfterSeal` errors and the stored bytes never change.
//!
//! Reads use only staged bytes; there is no filesystem or artifact-root
//! fallback. A missing staged file is `MissingRequiredContent`. A manifest
//! read always checks its provenance digest and exact byte length before
//! returning bytes, even though staging and sealing already checked them. A
//! retained read rechecks retained-root membership and the caller's
//! `max_bytes` bound and verifies the exact digest only when provenance also
//! records a manifest digest for that exact path.
//!
//! # Trust scope
//!
//! This is the same **retained subset** trust model as the native
//! [`LocalClassicPack`]: the selected provenance document and source pack are
//! trusted local configuration. Top-level manifests and any exact path that
//! provenance also hashes are byte/SHA-256 verified. Other retained files are
//! checked only for retained-root membership, bounded size, and strict
//! parsing/decoding by their typed consumers. `PackProvenance` does not verify
//! `media.tree_sha256`, so fetching only the requested subset of a retained
//! media tree is explicitly **not** full media-tree authentication. The
//! host/browser side remains responsible for same-origin `/pack/` fetching,
//! HTTP status/redirect/content-type/MIME checks and bounded byte transfer;
//! this crate performs no HTTP, HTML or JavaScript execution, and nothing in
//! this module enters simulation state.

use std::collections::BTreeMap;
use std::fmt;

use crate::error::ClassicAssetError;
use crate::path::AssetRelPath;
use crate::provenance::PackProvenance;
use crate::validate::SLICE_MAX_FILE_BYTES;

#[cfg(not(target_arch = "wasm32"))]
use crate::provenance::LocalClassicPack;

/// Synchronous, read-only access to a validated classic pack.
///
/// Implementations return provenance-derived payloads only: there is no
/// filesystem, network, clock or ambient-state access in the interface. The
/// signatures mirror the existing bounded native [`LocalClassicPack`] calls
/// and are object-safe so callers may pass `&dyn ClassicPackReader`.
pub trait ClassicPackReader {
    /// Verified provenance for this pack.
    fn provenance(&self) -> &PackProvenance;

    /// Read a top-level manifest bounded by `max_bytes`, verifying its
    /// provenance byte count and SHA-256 on the exact bytes returned.
    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError>;

    /// Read a retained media file bounded by `max_bytes`; paths outside
    /// retained provenance media roots fail with `MissingRetained`.
    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError>;
}

impl<T: ClassicPackReader + ?Sized> ClassicPackReader for &T {
    fn provenance(&self) -> &PackProvenance {
        (**self).provenance()
    }

    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        (**self).read_verified_manifest(rel, max_bytes)
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        (**self).read_retained_file(rel, max_bytes)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ClassicPackReader for LocalClassicPack {
    fn provenance(&self) -> &PackProvenance {
        LocalClassicPack::provenance(self)
    }

    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        LocalClassicPack::read_verified_manifest(self, rel, max_bytes)
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        LocalClassicPack::read_retained_file(self, rel, max_bytes)
    }
}

/// Default per-file staging budget (`SLICE_MAX_FILE_BYTES`, 4 MiB).
pub const DEFAULT_MEMORY_MAX_FILE_BYTES: u64 = SLICE_MAX_FILE_BYTES;

/// Default total staging budget for a bounded scene (16 MiB).
pub const DEFAULT_MEMORY_MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;

/// Configurable per-file and total byte budgets for [`MemoryClassicPack`].
///
/// Defaults match the existing bounded native per-file read cap
/// ([`SLICE_MAX_FILE_BYTES`], 4 MiB) and allow 16 MiB total for one bounded
/// scene. No full media tree is assumed to be downloaded or resident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPackLimits {
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for MemoryPackLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_MEMORY_MAX_FILE_BYTES,
            max_total_bytes: DEFAULT_MEMORY_MAX_TOTAL_BYTES,
        }
    }
}

/// Flavor of a Rust-derived staged file request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PackRequestKind {
    /// Provenance-hashed top-level manifest; required manifest bytes are
    /// byte-count and SHA-256 verified.
    Manifest,
    /// Retained media file under a provenance media root; verified only by
    /// membership, bounded size and strict consumers unless provenance also
    /// records a manifest digest for that exact path.
    Retained,
}

impl PackRequestKind {
    /// Stable lower-case tag for host transport/reporting.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manifest => "manifest",
            Self::Retained => "retained",
        }
    }
}

impl fmt::Display for PackRequestKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One Rust-derived staged file request.
///
/// Ordering is stable: manifests sort before retained files, and paths sort
/// lexicographically within each kind.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackRequest {
    pub kind: PackRequestKind,
    pub path: AssetRelPath,
}

/// Pure in-memory classic pack with one-shot staged file supply and a strict
/// seal step.
///
/// See the module documentation for the staged protocol, limits, error
/// taxonomy and retained-subset trust scope. This type holds no filesystem,
/// network, Bevy, clock or simulation state and compiles on native and
/// `wasm32`.
#[derive(Debug, Clone)]
pub struct MemoryClassicPack {
    provenance: PackProvenance,
    limits: MemoryPackLimits,
    requested: BTreeMap<AssetRelPath, PackRequestKind>,
    staged: BTreeMap<AssetRelPath, Box<[u8]>>,
    total_bytes: u64,
    sealed: bool,
}

impl MemoryClassicPack {
    /// Parse and verify provenance bytes using the same
    /// `PackProvenance::from_json_bytes` method as the native pack, with the
    /// default bounded-scene budgets.
    pub fn from_provenance_bytes(provenance_bytes: &[u8]) -> Result<Self, ClassicAssetError> {
        Self::from_provenance_bytes_with_limits(provenance_bytes, MemoryPackLimits::default())
    }

    /// Parse and verify provenance bytes with explicit staging budgets.
    pub fn from_provenance_bytes_with_limits(
        provenance_bytes: &[u8],
        limits: MemoryPackLimits,
    ) -> Result<Self, ClassicAssetError> {
        let provenance = PackProvenance::from_json_bytes(provenance_bytes)?;
        Ok(Self {
            provenance,
            limits,
            requested: BTreeMap::new(),
            staged: BTreeMap::new(),
            total_bytes: 0,
            sealed: false,
        })
    }

    /// Verified provenance for this pack.
    pub fn provenance(&self) -> &PackProvenance {
        &self.provenance
    }

    /// Configured per-file and total staging budgets.
    pub fn limits(&self) -> MemoryPackLimits {
        self.limits
    }

    /// Whether the pack has passed its strict seal check.
    pub fn is_sealed(&self) -> bool {
        self.sealed
    }

    /// Total bytes currently held in immutable staged storage.
    pub fn staged_total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// Whether `rel` has already been supplied.
    pub fn is_staged(&self, rel: &AssetRelPath) -> bool {
        self.staged.contains_key(rel)
    }

    /// Require a provenance-hashed top-level manifest.
    ///
    /// Fails with `MissingHash` when provenance does not record a digest for
    /// `rel`, and with `SourceAfterSeal` when a new path is requested after a
    /// successful seal. Requiring the same path again is idempotent.
    pub fn require_manifest(&mut self, rel: &AssetRelPath) -> Result<(), ClassicAssetError> {
        self.provenance.manifest_digest(rel)?;
        self.request_path(rel, PackRequestKind::Manifest)
    }

    /// Require a retained media file under a provenance media root.
    ///
    /// Fails with `MissingRetained` when `rel` is not under a retained media
    /// root (component-wise path membership, never textual prefix matching),
    /// and with `SourceAfterSeal` when a new path is requested after a
    /// successful seal. Requiring the same path again is idempotent; a path
    /// also required as a manifest keeps the stricter `Manifest` kind.
    pub fn require_retained_file(&mut self, rel: &AssetRelPath) -> Result<(), ClassicAssetError> {
        self.provenance.ensure_retained(rel)?;
        self.request_path(rel, PackRequestKind::Retained)
    }

    fn request_path(
        &mut self,
        rel: &AssetRelPath,
        kind: PackRequestKind,
    ) -> Result<(), ClassicAssetError> {
        if let Some(existing) = self.requested.get(rel).copied() {
            if existing == kind {
                return Ok(());
            }
            // Manifest is the stricter classification and wins; downgrading a
            // manifest to retained is a no-op. Mutating classification after
            // seal is rejected.
            if self.sealed {
                return Err(ClassicAssetError::SourceAfterSeal { path: rel.clone() });
            }
            if existing == PackRequestKind::Retained && kind == PackRequestKind::Manifest {
                self.requested
                    .insert(rel.clone(), PackRequestKind::Manifest);
            }
            return Ok(());
        }
        if self.sealed {
            return Err(ClassicAssetError::SourceAfterSeal { path: rel.clone() });
        }
        self.requested.insert(rel.clone(), kind);
        Ok(())
    }

    /// All Rust-derived requests (staged and pending), stably ordered with
    /// manifests first and then retained files, each kind sorted by path.
    pub fn requests(&self) -> Vec<PackRequest> {
        let mut out: Vec<PackRequest> = self
            .requested
            .iter()
            .map(|(path, kind)| PackRequest {
                kind: *kind,
                path: path.clone(),
            })
            .collect();
        out.sort();
        out
    }

    /// Requests not yet supplied, in the same stable manifest-first order.
    pub fn pending_requests(&self) -> Vec<PackRequest> {
        let mut out: Vec<PackRequest> = self
            .requested
            .iter()
            .filter(|(path, _)| !self.staged.contains_key(*path))
            .map(|(path, kind)| PackRequest {
                kind: *kind,
                path: path.clone(),
            })
            .collect();
        out.sort();
        out
    }

    /// Supply one requested file exactly once.
    ///
    /// Error order and tags:
    /// * post-seal supply -> `SourceAfterSeal`
    /// * path not requested -> `UnexpectedSource`
    /// * path already staged -> `DuplicateSource`
    /// * retained path outside provenance media roots -> `MissingRetained`
    /// * bytes exceed the per-file budget -> `LimitExceeded`
    /// * bytes exceed the remaining total budget -> `LimitExceeded`
    /// * exact path has a provenance manifest digest and bytes differ in
    ///   length/hash -> `HashMismatch`
    ///
    /// Checks are atomic: a failed supply stores no bytes and consumes no
    /// budget, so the host may correct and retry the same request.
    pub fn stage_file(
        &mut self,
        rel: &AssetRelPath,
        bytes: &[u8],
    ) -> Result<(), ClassicAssetError> {
        if self.sealed {
            return Err(ClassicAssetError::SourceAfterSeal { path: rel.clone() });
        }
        let Some(kind) = self.requested.get(rel).copied() else {
            return Err(ClassicAssetError::UnexpectedSource { path: rel.clone() });
        };
        if self.staged.contains_key(rel) {
            return Err(ClassicAssetError::DuplicateSource { path: rel.clone() });
        }
        if kind == PackRequestKind::Retained {
            self.provenance.ensure_retained(rel)?;
        }
        let len = bytes.len() as u64;
        if len > self.limits.max_file_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: self.limits.max_file_bytes,
                actual: len,
            });
        }
        if self.provenance.manifest_digest(rel).is_ok() {
            self.provenance.verify_manifest_bytes(rel, bytes)?;
        } else if kind == PackRequestKind::Manifest {
            // Defense: require_manifest rejects paths without a digest.
            return Err(ClassicAssetError::MissingHash { path: rel.clone() });
        }
        let new_total = match self.total_bytes.checked_add(len) {
            Some(total) => total,
            None => {
                return Err(ClassicAssetError::LimitExceeded {
                    subject: "memory pack total staged bytes".to_string(),
                    limit: self.limits.max_total_bytes,
                    actual: u64::MAX,
                });
            }
        };
        if new_total > self.limits.max_total_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: "memory pack total staged bytes".to_string(),
                limit: self.limits.max_total_bytes,
                actual: new_total,
            });
        }
        self.staged
            .insert(rel.clone(), bytes.to_vec().into_boxed_slice());
        self.total_bytes = new_total;
        Ok(())
    }

    /// Strictly seal the pack, freezing its staged bytes.
    ///
    /// Requires every requested file to be staged (missing paths return
    /// `MissingRequiredContent` in manifest-first stable order), every
    /// required manifest to match its exact provenance byte count and SHA-256
    /// (`HashMismatch`), every staged retained file to be under a retained
    /// media root (`MissingRetained`), and no unrequested staged path
    /// (`UnexpectedSource`). On error the pack is unchanged, not sealed, and
    /// may be resumed and retried. Sealing an already sealed pack is
    /// idempotent.
    pub fn seal(&mut self) -> Result<(), ClassicAssetError> {
        if self.sealed {
            return Ok(());
        }
        if let Some(missing) = self.pending_requests().into_iter().next() {
            return Err(ClassicAssetError::MissingRequiredContent { path: missing.path });
        }
        if let Some(unexpected) = self
            .staged
            .keys()
            .find(|path| !self.requested.contains_key(*path))
        {
            return Err(ClassicAssetError::UnexpectedSource {
                path: unexpected.clone(),
            });
        }
        for (path, kind) in &self.requested {
            let Some(bytes) = self.staged.get(path) else {
                return Err(ClassicAssetError::MissingRequiredContent { path: path.clone() });
            };
            if bytes.len() as u64 > self.limits.max_file_bytes {
                return Err(ClassicAssetError::LimitExceeded {
                    subject: path.to_string(),
                    limit: self.limits.max_file_bytes,
                    actual: bytes.len() as u64,
                });
            }
            match kind {
                PackRequestKind::Manifest => {
                    self.provenance.verify_manifest_bytes(path, bytes)?;
                }
                PackRequestKind::Retained => {
                    self.provenance.ensure_retained(path)?;
                    if self.provenance.manifest_digest(path).is_ok() {
                        self.provenance.verify_manifest_bytes(path, bytes)?;
                    }
                }
            }
        }
        self.sealed = true;
        Ok(())
    }

    /// Read a staged top-level manifest bounded by `max_bytes`, verifying its
    /// provenance byte count and SHA-256 on the exact bytes returned.
    ///
    /// Missing declared digests are `MissingHash`; absent staged bytes are
    /// `MissingRequiredContent`; budget failures are `LimitExceeded`; exact
    /// length/SHA-256 failures are `HashMismatch`. Reads work before or after
    /// seal so a host can parse verified manifests to derive the next
    /// Rust-side retained requests; missing manifests never fall back to
    /// ambient files or artifact content.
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
        let bytes = self
            .staged
            .get(rel)
            .ok_or_else(|| ClassicAssetError::MissingRequiredContent { path: rel.clone() })?;
        if bytes.len() as u64 > max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: max_bytes,
                actual: bytes.len() as u64,
            });
        }
        self.provenance.verify_manifest_bytes(rel, bytes)?;
        Ok(bytes.to_vec())
    }

    /// Read a staged retained file bounded by `max_bytes`.
    ///
    /// Paths outside retained provenance media roots fail with
    /// `MissingRetained`; absent staged bytes fail with
    /// `MissingRequiredContent`; budget failures are `LimitExceeded`. If
    /// provenance also records a manifest digest for this exact path, it is
    /// verified; otherwise no tree hash or beyond-membership verification is
    /// claimed.
    pub fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.provenance.ensure_retained(rel)?;
        let bytes = self
            .staged
            .get(rel)
            .ok_or_else(|| ClassicAssetError::MissingRequiredContent { path: rel.clone() })?;
        if bytes.len() as u64 > max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: rel.to_string(),
                limit: max_bytes,
                actual: bytes.len() as u64,
            });
        }
        if self.provenance.manifest_digest(rel).is_ok() {
            self.provenance.verify_manifest_bytes(rel, bytes)?;
        }
        Ok(bytes.to_vec())
    }
}

impl ClassicPackReader for MemoryClassicPack {
    fn provenance(&self) -> &PackProvenance {
        MemoryClassicPack::provenance(self)
    }

    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        MemoryClassicPack::read_verified_manifest(self, rel, max_bytes)
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        MemoryClassicPack::read_retained_file(self, rel, max_bytes)
    }
}
