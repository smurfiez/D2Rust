//! Optional, typed Classic Normal-card visual assets.
//!
//! This module extends the already validated opening UI only when called. It
//! does not change [`super::ClassicUiAssets`]'s eleven-file startup behavior,
//! contain gameplay/card authority, or depend on Bevy. Seven source visual
//! keys cover Frozen Armor, Warmth, Telekinesis, Small Charm, Amulet, Boots
//! and Ring. Rank/rarity/code ownership stays with the eventual presentation
//! adapter; a base frame never changes because a card is rare or upgraded.
//!
//! # Pinned source and crop evidence
//!
//! The source profile is build `20261224.1`. Its `ui.json` is exactly 62,410
//! bytes with SHA-256 [`UI_MANIFEST_SHA256`](super::UI_MANIFEST_SHA256). Every
//! required PNG has an independent path/byte-length/SHA-256 pin; the retained
//! media-tree aggregate alone is not treated as per-file authentication.
//!
//! `skillIcons.sheets.sor` declares ten 48-pixel columns on a 480x288 page.
//! Therefore `Telekinesis.frame = 14` selects row 1, column 4 and crop
//! `(192, 48, 48, 48)`. It does **not** select flattened x=672, nor x=384 on
//! row 1 (which is frame 18, Ice Blast). Frozen Armor frame 8 is `(384, 0)` and
//! Warmth frame 2 is `(96, 0)`. The manifest's skill-tree page/row/column
//! fields are not image-grid coordinates and are never used for cropping.
//!
//! The four item files total 2,795 bytes (450 + 738 + 926 + 681), not 3,282.
//! The full Classic UI plus this optional extension has fifteen unique files
//! totaling 193,337 bytes. No source bytes are embedded in this module.
//!
//! # Host loading contract
//!
//! Call [`NormalCardAssets::from_reader`] after loading the opening
//! [`super::ClassicUiAssets`] from the same pack. The extension revalidates
//! the exact canonical manifest and the opening Sorceress page pin, reuses its
//! `Arc<RgbaImage>` and reads only Charm, Amulet, Boots and Ring. Any missing
//! or invalid required source fails the entire extension without mutating the
//! opening assets or substituting another visual.
//!
//! A host using `MemoryClassicPack` must additionally require/stage the four
//! paths in [`NormalCardSourceId::ADDITIONAL_IMAGES`] before sealing. Native
//! `LocalClassicPack` supplies canonical-root containment, symlink rejection
//! and regular-file checks. Asset paths here are fixed descriptors, never
//! arbitrary paths taken from the manifest or a card/protocol input.
//!
//! [`NormalCardAssets::prepared`] returns source crop, 48x48-box destination,
//! fit and filter metadata. Small items remain centered 28x28 images; Boots
//! remains a complete 56x56 source contained into 48x48 with bilinear
//! sampling. No resized or replacement bitmap is generated here.

use std::fmt;
use std::sync::Arc;

use crate::error::ClassicAssetError;
use crate::geometry::{PixelSize, URect};
use crate::path::{AssetPathError, AssetRelPath};
use crate::png_decode::{
    PngDecodeLimits, PngInputEncoding, RgbaImage, decode_png_rgba8, read_png_dimensions,
};
use crate::provenance::{sha256_bytes, to_hex};
use crate::source::ClassicPackReader;

use super::{
    CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS, CLASSIC_UI_SKILL_ICON_SIZE,
    CLASSIC_UI_SKILL_SHEET_COLUMNS, CLASSIC_UI_SOR_SKILL_SHEET_COUNT, ClassicUiAssets,
    UI_MANIFEST_BYTES, UI_MANIFEST_PATH, UI_MANIFEST_SHA256,
};

pub mod layout;
mod manifest;

pub use layout::{
    NORMAL_CARD_ICON_BOX_SIZE, NormalCardBilinearKernel, NormalCardFit, NormalCardFraction,
    NormalCardLayout, NormalCardSampling, NormalCardScale,
};

/// Exact source build carrying these pins.
pub const NORMAL_CARD_SOURCE_BUILD: &str = "20261224.1";

/// Recorded `ui` media-tree aggregate for provenance/reporting only.
///
/// This 121-file digest is not recomputed by the bounded loader and cannot
/// authenticate the five retained PNGs used here. Their independent exact
/// byte lengths and SHA-256 pins are checked on every construction.
pub const NORMAL_CARD_UI_MEDIA_TREE_SHA256: &str =
    "34bee9ddbe9d9b12d8a7f499e440e83af2a0264bf1c370b68a1e5533beeeb06e";

/// Sum of the four additional item PNGs: 450 + 738 + 926 + 681.
pub const NORMAL_CARD_ADDITIONAL_SOURCE_BYTES: u64 = 2_795;

/// Exact dependency set for this extension: manifest + Sorceress page + four
/// item PNGs. The opening UI shares the first two source files.
pub const NORMAL_CARD_SOURCE_FILE_COUNT: usize = 6;

/// Pinned image encoding/read bounds; the largest page remains 480x288.
pub const NORMAL_CARD_PNG_LIMITS: PngDecodeLimits = CLASSIC_UI_PNG_LIMITS;

/// Unique source files needed by the seven new visual descriptors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalCardSourceId {
    UiManifest,
    SkillIconsSor,
    Charm,
    Amulet,
    Boots,
    Ring,
}

impl NormalCardSourceId {
    pub const ALL: [Self; 6] = [
        Self::UiManifest,
        Self::SkillIconsSor,
        Self::Charm,
        Self::Amulet,
        Self::Boots,
        Self::Ring,
    ];

    /// Four new retained PNGs a staged host must supply beyond the opening.
    pub const ADDITIONAL_IMAGES: [Self; 4] = [Self::Charm, Self::Amulet, Self::Boots, Self::Ring];

    pub const fn path(self) -> &'static str {
        match self {
            Self::UiManifest => UI_MANIFEST_PATH,
            Self::SkillIconsSor => "ui/skillicons-sor.png",
            Self::Charm => "ui/charm.png",
            Self::Amulet => "ui/amulet.png",
            Self::Boots => "ui/boots.png",
            Self::Ring => "ui/ring.png",
        }
    }

    pub fn rel_path(self) -> Result<AssetRelPath, NormalCardAssetError> {
        AssetRelPath::parse(self.path())
            .map_err(|source| NormalCardAssetError::Path { id: self, source })
    }

    pub const fn expected_bytes(self) -> u64 {
        match self {
            Self::UiManifest => UI_MANIFEST_BYTES,
            Self::SkillIconsSor => 33_890,
            Self::Charm => 450,
            Self::Amulet => 738,
            Self::Boots => 926,
            Self::Ring => 681,
        }
    }

    pub const fn expected_sha256(self) -> &'static str {
        match self {
            Self::UiManifest => UI_MANIFEST_SHA256,
            Self::SkillIconsSor => {
                "91e8e63fde76bfd5bd5e762d125bbe4983a753573d44f140e4892ed9b1fd93dd"
            }
            Self::Charm => "60f04592cca856ea5de199b178f01c8385406916d188cdb3a8d004f9ce7e1473",
            Self::Amulet => "e7328ebd797da8b9741d23a73aed0bcaed154f7a2567241875aacf3071509baa",
            Self::Boots => "d1e64456cf40cb64ddc22d53241ed851e732ebdd6c2c7ba9fcc2d0a1394328ea",
            Self::Ring => "cbd6725f627c6343287b23c9534d0b33827a92d288b379927434a1359f4aa044",
        }
    }

    /// Expected decoded RGBA shape. `UiManifest` is JSON and returns `None`.
    pub const fn expected_size(self) -> Option<PixelSize> {
        match self {
            Self::UiManifest => None,
            Self::SkillIconsSor => Some(PixelSize::new(480, 288)),
            Self::Charm | Self::Amulet | Self::Ring => Some(PixelSize::new(28, 28)),
            Self::Boots => Some(PixelSize::new(56, 56)),
        }
    }
}

/// Source-backed visual identity, intentionally independent of simulator or
/// authoritative `CardKey` types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalCardVisualKey {
    FrozenArmor,
    Warmth,
    Telekinesis,
    SmallCharm,
    Amulet,
    Boots,
    Ring,
}

impl NormalCardVisualKey {
    pub const ALL: [Self; 7] = [
        Self::FrozenArmor,
        Self::Warmth,
        Self::Telekinesis,
        Self::SmallCharm,
        Self::Amulet,
        Self::Boots,
        Self::Ring,
    ];

    pub const fn descriptor(self) -> NormalCardVisualDescriptor {
        let (source, manifest_key, page_size, source_kind) = match self {
            Self::FrozenArmor => (
                NormalCardSourceId::SkillIconsSor,
                "Frozen Armor",
                PixelSize::new(480, 288),
                NormalCardVisualSourceKind::SkillFrame { frame: 8 },
            ),
            Self::Warmth => (
                NormalCardSourceId::SkillIconsSor,
                "Warmth",
                PixelSize::new(480, 288),
                NormalCardVisualSourceKind::SkillFrame { frame: 2 },
            ),
            Self::Telekinesis => (
                NormalCardSourceId::SkillIconsSor,
                "Telekinesis",
                PixelSize::new(480, 288),
                NormalCardVisualSourceKind::SkillFrame { frame: 14 },
            ),
            Self::SmallCharm => (
                NormalCardSourceId::Charm,
                "charm",
                PixelSize::new(28, 28),
                NormalCardVisualSourceKind::WholeItem,
            ),
            Self::Amulet => (
                NormalCardSourceId::Amulet,
                "amulet",
                PixelSize::new(28, 28),
                NormalCardVisualSourceKind::WholeItem,
            ),
            Self::Boots => (
                NormalCardSourceId::Boots,
                "boots",
                PixelSize::new(56, 56),
                NormalCardVisualSourceKind::WholeItem,
            ),
            Self::Ring => (
                NormalCardSourceId::Ring,
                "ring",
                PixelSize::new(28, 28),
                NormalCardVisualSourceKind::WholeItem,
            ),
        };
        NormalCardVisualDescriptor {
            key: self,
            source,
            manifest_key,
            page_size,
            source_kind,
        }
    }

    /// Exact crop inside the decoded source page, image-down coordinates.
    pub const fn source_rect(self) -> URect {
        self.descriptor().source_rect()
    }

    /// Zero-based row/column for skill frames, never the unrelated skill-tree
    /// page/row/column declarations in `ui.json`.
    pub const fn skill_grid_position(self) -> Option<(u32, u32)> {
        match self.descriptor().source_kind {
            NormalCardVisualSourceKind::SkillFrame { frame } => Some((
                frame / CLASSIC_UI_SKILL_SHEET_COLUMNS,
                frame % CLASSIC_UI_SKILL_SHEET_COLUMNS,
            )),
            NormalCardVisualSourceKind::WholeItem => None,
        }
    }

    /// Source-established preparation for the future 48x48 renderer box.
    pub const fn layout(self) -> NormalCardLayout {
        match self {
            Self::FrozenArmor | Self::Warmth | Self::Telekinesis => NormalCardLayout {
                source: self.source_rect(),
                destination: URect::new(0, 0, 48, 48),
                sampling: NormalCardSampling::Nearest,
                fit: NormalCardFit::SkillFrame,
                scale: NormalCardScale::Native,
            },
            Self::SmallCharm | Self::Amulet | Self::Ring => NormalCardLayout {
                source: self.source_rect(),
                destination: URect::new(10, 10, 28, 28),
                sampling: NormalCardSampling::Nearest,
                fit: NormalCardFit::NativeItemCentered,
                scale: NormalCardScale::Native,
            },
            Self::Boots => NormalCardLayout {
                source: self.source_rect(),
                destination: URect::new(0, 0, 48, 48),
                sampling: NormalCardSampling::Bilinear,
                fit: NormalCardFit::LargeItemContain,
                scale: NormalCardScale::Contain {
                    numerator: 6,
                    denominator: 7,
                },
            },
        }
    }
}

/// Whether the visual is a grid frame or one complete item image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormalCardVisualSourceKind {
    SkillFrame { frame: u32 },
    WholeItem,
}

/// Static, source-derived identity and geometry for one visual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NormalCardVisualDescriptor {
    pub key: NormalCardVisualKey,
    pub source: NormalCardSourceId,
    /// Key under `skillIcons.skills` or `itemIcons` in canonical `ui.json`.
    pub manifest_key: &'static str,
    pub page_size: PixelSize,
    pub source_kind: NormalCardVisualSourceKind,
}

impl NormalCardVisualDescriptor {
    pub const fn source_rect(self) -> URect {
        match self.source_kind {
            NormalCardVisualSourceKind::SkillFrame { frame } => URect::new(
                (frame % CLASSIC_UI_SKILL_SHEET_COLUMNS) * CLASSIC_UI_SKILL_ICON_SIZE,
                (frame / CLASSIC_UI_SKILL_SHEET_COLUMNS) * CLASSIC_UI_SKILL_ICON_SIZE,
                CLASSIC_UI_SKILL_ICON_SIZE,
                CLASSIC_UI_SKILL_ICON_SIZE,
            ),
            NormalCardVisualSourceKind::WholeItem => {
                URect::new(0, 0, self.page_size.width, self.page_size.height)
            }
        }
    }
}

/// Actual verified source record retained for diagnostics and renderer caches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalCardSourceFile {
    pub id: NormalCardSourceId,
    pub path: AssetRelPath,
    pub byte_len: u64,
    pub sha256: [u8; 32],
}

impl NormalCardSourceFile {
    pub fn sha256_hex(&self) -> String {
        to_hex(&self.sha256)
    }
}

/// One fully decoded, exact-pinned source PNG.
#[derive(Debug, Clone)]
pub struct NormalCardImage {
    id: NormalCardSourceId,
    path: AssetRelPath,
    encoding: PngInputEncoding,
    image: Arc<RgbaImage>,
    source_byte_len: u64,
    source_sha256: [u8; 32],
}

impl NormalCardImage {
    pub fn id(&self) -> NormalCardSourceId {
        self.id
    }

    pub fn path(&self) -> &AssetRelPath {
        &self.path
    }

    pub fn encoding(&self) -> PngInputEncoding {
        self.encoding
    }

    pub fn size(&self) -> PixelSize {
        self.image.size()
    }

    /// Full decoded, straight RGBA8 source; no crop/resample is baked into it.
    pub fn image(&self) -> &RgbaImage {
        &self.image
    }

    pub fn image_arc(&self) -> &Arc<RgbaImage> {
        &self.image
    }

    pub fn source_byte_len(&self) -> u64 {
        self.source_byte_len
    }

    pub fn source_sha256(&self) -> [u8; 32] {
        self.source_sha256
    }

    pub fn source_sha256_hex(&self) -> String {
        to_hex(&self.source_sha256)
    }

    pub fn source_file(&self) -> NormalCardSourceFile {
        NormalCardSourceFile {
            id: self.id,
            path: self.path.clone(),
            byte_len: self.source_byte_len,
            sha256: self.source_sha256,
        }
    }
}

/// Loaded pixels plus renderer-neutral placement for one source visual.
#[derive(Debug, Clone)]
pub struct PreparedNormalCardIcon<'a> {
    key: NormalCardVisualKey,
    image: &'a NormalCardImage,
    layout: NormalCardLayout,
}

impl PreparedNormalCardIcon<'_> {
    pub fn key(&self) -> NormalCardVisualKey {
        self.key
    }

    pub fn image(&self) -> &NormalCardImage {
        self.image
    }

    pub fn layout(&self) -> NormalCardLayout {
        self.layout
    }

    pub fn source_rect(&self) -> URect {
        self.layout.source
    }

    pub fn destination_rect(&self) -> URect {
        self.layout.destination
    }

    pub fn bilinear_kernel(&self, x: u32, y: u32) -> Option<NormalCardBilinearKernel> {
        self.layout.bilinear_kernel(x, y)
    }
}

/// Complete optional extension. Construction is atomic: this value exists
/// only after every manifest declaration, file pin, image and crop validates.
#[derive(Debug, Clone)]
pub struct NormalCardAssets {
    manifest: NormalCardSourceFile,
    skill_icons_sor: NormalCardImage,
    charm: NormalCardImage,
    amulet: NormalCardImage,
    boots: NormalCardImage,
    ring: NormalCardImage,
}

impl NormalCardAssets {
    /// Load with the existing bounded 4 MiB read cap and tight UI PNG limits.
    pub fn from_reader<P: ClassicPackReader + ?Sized>(
        opening: &ClassicUiAssets,
        pack: &P,
    ) -> Result<Self, NormalCardAssetError> {
        Self::from_reader_with_limits(
            opening,
            pack,
            CLASSIC_UI_MAX_FILE_BYTES,
            NORMAL_CARD_PNG_LIMITS,
        )
    }

    /// Load the optional visual extension without altering opening behavior.
    pub fn from_reader_with_limits<P: ClassicPackReader + ?Sized>(
        opening: &ClassicUiAssets,
        pack: &P,
        max_file_bytes: u64,
        limits: PngDecodeLimits,
    ) -> Result<Self, NormalCardAssetError> {
        if pack.provenance().build() != NORMAL_CARD_SOURCE_BUILD {
            return Err(NormalCardAssetError::SourceBuildMismatch {
                expected: NORMAL_CARD_SOURCE_BUILD,
                actual: pack.provenance().build().to_string(),
            });
        }
        let file_bound = max_file_bytes.min(CLASSIC_UI_MAX_FILE_BYTES);
        let manifest = load_manifest(pack, file_bound)?;

        verify_observed_pin(
            NormalCardSourceId::UiManifest,
            opening.manifest_source_byte_len(),
            opening.manifest_source_sha256(),
        )?;
        let skill_icons_sor = reuse_sorceress_page(opening)?;
        let charm = load_image(pack, NormalCardSourceId::Charm, file_bound, limits)?;
        let amulet = load_image(pack, NormalCardSourceId::Amulet, file_bound, limits)?;
        let boots = load_image(pack, NormalCardSourceId::Boots, file_bound, limits)?;
        let ring = load_image(pack, NormalCardSourceId::Ring, file_bound, limits)?;

        let assets = Self {
            manifest,
            skill_icons_sor,
            charm,
            amulet,
            boots,
            ring,
        };
        assets.validate_visuals()?;
        Ok(assets)
    }

    pub fn image(&self, id: NormalCardSourceId) -> Option<&NormalCardImage> {
        match id {
            NormalCardSourceId::UiManifest => None,
            NormalCardSourceId::SkillIconsSor => Some(&self.skill_icons_sor),
            NormalCardSourceId::Charm => Some(&self.charm),
            NormalCardSourceId::Amulet => Some(&self.amulet),
            NormalCardSourceId::Boots => Some(&self.boots),
            NormalCardSourceId::Ring => Some(&self.ring),
        }
    }

    pub fn prepared(
        &self,
        key: NormalCardVisualKey,
    ) -> Result<PreparedNormalCardIcon<'_>, NormalCardAssetError> {
        let source = key.descriptor().source;
        let image = self
            .image(source)
            .ok_or(NormalCardAssetError::MissingVisualSource { key, source })?;
        Ok(PreparedNormalCardIcon {
            key,
            image,
            layout: key.layout(),
        })
    }

    /// All six dependencies, including the two shared with the opening UI.
    pub fn source_files(&self) -> Vec<NormalCardSourceFile> {
        NormalCardSourceId::ALL
            .into_iter()
            .map(|id| match id {
                NormalCardSourceId::UiManifest => self.manifest.clone(),
                NormalCardSourceId::SkillIconsSor => self.skill_icons_sor.source_file(),
                NormalCardSourceId::Charm => self.charm.source_file(),
                NormalCardSourceId::Amulet => self.amulet.source_file(),
                NormalCardSourceId::Boots => self.boots.source_file(),
                NormalCardSourceId::Ring => self.ring.source_file(),
            })
            .collect()
    }

    /// Total bytes across the six dependencies (99,095 in this pinned build).
    pub fn total_source_bytes(&self) -> u64 {
        self.source_files().iter().map(|file| file.byte_len).sum()
    }

    /// Bytes newly read beyond the opening source set (2,795 bytes).
    pub const fn additional_source_bytes(&self) -> u64 {
        NORMAL_CARD_ADDITIONAL_SOURCE_BYTES
    }

    fn validate_visuals(&self) -> Result<(), NormalCardAssetError> {
        for key in NormalCardVisualKey::ALL {
            let descriptor = key.descriptor();
            if Some(descriptor.page_size) != descriptor.source.expected_size() {
                return Err(NormalCardAssetError::DescriptorShapeMismatch {
                    key,
                    descriptor: descriptor.page_size,
                    source: descriptor.source.expected_size(),
                });
            }
            if let NormalCardVisualSourceKind::SkillFrame { frame } = descriptor.source_kind
                && frame >= CLASSIC_UI_SOR_SKILL_SHEET_COUNT
            {
                return Err(NormalCardAssetError::SkillFrameOutOfBounds {
                    key,
                    frame,
                    count: CLASSIC_UI_SOR_SKILL_SHEET_COUNT,
                });
            }
            let image =
                self.image(descriptor.source)
                    .ok_or(NormalCardAssetError::MissingVisualSource {
                        key,
                        source: descriptor.source,
                    })?;
            let rect = key.source_rect();
            if !rect.is_within(image.size()) {
                return Err(NormalCardAssetError::SourceOutOfBounds {
                    key,
                    source: rect,
                    page: image.size(),
                });
            }
            let destination = key.layout().destination;
            if !destination.is_within(PixelSize::new(
                NORMAL_CARD_ICON_BOX_SIZE,
                NORMAL_CARD_ICON_BOX_SIZE,
            )) {
                return Err(NormalCardAssetError::DestinationOutOfBounds { key, destination });
            }
        }
        Ok(())
    }
}

fn load_manifest<P: ClassicPackReader + ?Sized>(
    pack: &P,
    file_bound: u64,
) -> Result<NormalCardSourceFile, NormalCardAssetError> {
    let bytes = read_manifest_bytes(pack, file_bound)?;
    manifest::validate(&bytes)?;
    Ok(NormalCardSourceFile {
        id: NormalCardSourceId::UiManifest,
        path: NormalCardSourceId::UiManifest.rel_path()?,
        byte_len: bytes.len() as u64,
        sha256: sha256_bytes(&bytes),
    })
}

fn read_manifest_bytes<P: ClassicPackReader + ?Sized>(
    pack: &P,
    file_bound: u64,
) -> Result<Vec<u8>, NormalCardAssetError> {
    let id = NormalCardSourceId::UiManifest;
    let path = id.rel_path()?;
    let bytes = pack
        .read_verified_manifest(&path, file_bound)
        .map_err(|source| NormalCardAssetError::Asset { id, source })?;
    if bytes.len() as u64 > file_bound {
        return Err(NormalCardAssetError::Asset {
            id,
            source: ClassicAssetError::LimitExceeded {
                subject: id.path().to_string(),
                limit: file_bound,
                actual: bytes.len() as u64,
            },
        });
    }
    pack.provenance()
        .verify_manifest_bytes(&path, &bytes)
        .map_err(|source| NormalCardAssetError::Asset { id, source })?;
    verify_bytes_pin(id, &bytes)?;
    Ok(bytes)
}

fn reuse_sorceress_page(
    opening: &ClassicUiAssets,
) -> Result<NormalCardImage, NormalCardAssetError> {
    let id = NormalCardSourceId::SkillIconsSor;
    let texture = opening.skill_icons_sor();
    let path = id.rel_path()?;
    if texture.path() != &path {
        return Err(NormalCardAssetError::DeclarationMismatch {
            field: "opening.skill_icons_sor.path".to_string(),
            expected: id.path().to_string(),
            actual: texture.path().to_string(),
        });
    }
    verify_observed_pin(id, texture.source_byte_len(), texture.source_sha256())?;
    let expected = id
        .expected_size()
        .ok_or(NormalCardAssetError::SourceIsNotImage { id })?;
    if texture.size() != expected {
        return Err(NormalCardAssetError::DimensionMismatch {
            id,
            expected,
            actual: texture.size(),
        });
    }
    verify_rgba_len(id, texture.image(), expected)?;
    Ok(NormalCardImage {
        id,
        path,
        encoding: texture.encoding(),
        image: Arc::clone(texture.image_arc()),
        source_byte_len: texture.source_byte_len(),
        source_sha256: texture.source_sha256(),
    })
}

fn load_image<P: ClassicPackReader + ?Sized>(
    pack: &P,
    id: NormalCardSourceId,
    file_bound: u64,
    limits: PngDecodeLimits,
) -> Result<NormalCardImage, NormalCardAssetError> {
    let path = id.rel_path()?;
    let expected = id
        .expected_size()
        .ok_or(NormalCardAssetError::SourceIsNotImage { id })?;
    pack.provenance()
        .ensure_retained(&path)
        .map_err(|source| NormalCardAssetError::Asset { id, source })?;
    let bytes = pack
        .read_retained_file(&path, file_bound)
        .map_err(|source| NormalCardAssetError::Asset { id, source })?;
    if bytes.len() as u64 > file_bound {
        return Err(NormalCardAssetError::Asset {
            id,
            source: ClassicAssetError::LimitExceeded {
                subject: id.path().to_string(),
                limit: file_bound,
                actual: bytes.len() as u64,
            },
        });
    }

    // Header validation precedes hashing so a wrong-shaped source gets the
    // more useful typed dimension error. Full pixel decode happens only after
    // exact source size and digest authentication.
    let header_size = read_png_dimensions(&bytes, limits.max_internal_bytes)
        .map_err(|source| NormalCardAssetError::Asset { id, source })?;
    if header_size != expected {
        return Err(NormalCardAssetError::DimensionMismatch {
            id,
            expected,
            actual: header_size,
        });
    }
    verify_bytes_pin(id, &bytes)?;
    let decoded = decode_png_rgba8(&bytes, limits)
        .map_err(|source| NormalCardAssetError::Asset { id, source })?;
    if decoded.image.size() != expected {
        return Err(NormalCardAssetError::DimensionMismatch {
            id,
            expected,
            actual: decoded.image.size(),
        });
    }
    verify_rgba_len(id, &decoded.image, expected)?;

    Ok(NormalCardImage {
        id,
        path,
        encoding: decoded.encoding,
        image: Arc::new(decoded.image),
        source_byte_len: bytes.len() as u64,
        source_sha256: sha256_bytes(&bytes),
    })
}

fn verify_bytes_pin(id: NormalCardSourceId, bytes: &[u8]) -> Result<(), NormalCardAssetError> {
    verify_observed_pin(id, bytes.len() as u64, sha256_bytes(bytes))
}

fn verify_observed_pin(
    id: NormalCardSourceId,
    byte_len: u64,
    sha256: [u8; 32],
) -> Result<(), NormalCardAssetError> {
    if byte_len != id.expected_bytes() {
        return Err(NormalCardAssetError::SourceSizeMismatch {
            id,
            expected: id.expected_bytes(),
            actual: byte_len,
        });
    }
    let actual = to_hex(&sha256);
    if actual != id.expected_sha256() {
        return Err(NormalCardAssetError::SourceHashMismatch {
            id,
            expected: id.expected_sha256(),
            actual,
        });
    }
    Ok(())
}

fn verify_rgba_len(
    id: NormalCardSourceId,
    image: &RgbaImage,
    expected: PixelSize,
) -> Result<(), NormalCardAssetError> {
    let expected_len = expected
        .rgba_bytes()
        .ok_or(NormalCardAssetError::ArithmeticOverflow { id })?;
    if image.pixels().len() as u64 != expected_len {
        return Err(NormalCardAssetError::ImageBufferMismatch {
            id,
            expected: expected_len,
            actual: image.pixels().len(),
        });
    }
    Ok(())
}

/// Typed source/declaration failure. No variant selects substitute art.
#[derive(Debug)]
pub enum NormalCardAssetError {
    SourceBuildMismatch {
        expected: &'static str,
        actual: String,
    },
    Asset {
        id: NormalCardSourceId,
        source: ClassicAssetError,
    },
    Path {
        id: NormalCardSourceId,
        source: AssetPathError,
    },
    SourceIsNotImage {
        id: NormalCardSourceId,
    },
    MissingVisualSource {
        key: NormalCardVisualKey,
        source: NormalCardSourceId,
    },
    SourceSizeMismatch {
        id: NormalCardSourceId,
        expected: u64,
        actual: u64,
    },
    SourceHashMismatch {
        id: NormalCardSourceId,
        expected: &'static str,
        actual: String,
    },
    DimensionMismatch {
        id: NormalCardSourceId,
        expected: PixelSize,
        actual: PixelSize,
    },
    ImageBufferMismatch {
        id: NormalCardSourceId,
        expected: u64,
        actual: usize,
    },
    ManifestJson {
        reason: String,
    },
    DuplicateJsonKey {
        key: String,
    },
    NotAnObject {
        subject: String,
    },
    MissingField {
        subject: String,
        field: String,
    },
    InvalidField {
        subject: String,
        field: String,
        reason: String,
    },
    DeclarationMismatch {
        field: String,
        expected: String,
        actual: String,
    },
    DescriptorShapeMismatch {
        key: NormalCardVisualKey,
        descriptor: PixelSize,
        source: Option<PixelSize>,
    },
    SkillFrameOutOfBounds {
        key: NormalCardVisualKey,
        frame: u32,
        count: u32,
    },
    SourceOutOfBounds {
        key: NormalCardVisualKey,
        source: URect,
        page: PixelSize,
    },
    DestinationOutOfBounds {
        key: NormalCardVisualKey,
        destination: URect,
    },
    ArithmeticOverflow {
        id: NormalCardSourceId,
    },
}

impl fmt::Display for NormalCardAssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceBuildMismatch { expected, actual } => write!(
                f,
                "Normal-card source build mismatch: expected {expected}, found {actual}"
            ),
            Self::Asset { id, source } => {
                write!(f, "Normal-card source {id:?} failed: {source}")
            }
            Self::Path { id, source } => {
                write!(f, "Normal-card source {id:?} path failed: {source}")
            }
            Self::SourceIsNotImage { id } => {
                write!(f, "Normal-card source {id:?} has no decoded image shape")
            }
            Self::MissingVisualSource { key, source } => write!(
                f,
                "Normal-card visual {key:?} has no image for source {source:?}"
            ),
            Self::SourceSizeMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "Normal-card source {id:?} is {actual} bytes, expected {expected}"
            ),
            Self::SourceHashMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "Normal-card source {id:?} SHA-256 is {actual}, expected {expected}"
            ),
            Self::DimensionMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "Normal-card source {id:?} decoded shape is {actual}, expected {expected}"
            ),
            Self::ImageBufferMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "Normal-card source {id:?} has {actual} RGBA bytes, expected {expected}"
            ),
            Self::ManifestJson { reason } => {
                write!(f, "Normal-card ui.json is invalid: {reason}")
            }
            Self::DuplicateJsonKey { key } => {
                write!(f, "Normal-card ui.json has duplicate key {key:?}")
            }
            Self::NotAnObject { subject } => write!(f, "{subject} must be an object"),
            Self::MissingField { subject, field } => {
                write!(f, "{subject} is missing field {field}")
            }
            Self::InvalidField {
                subject,
                field,
                reason,
            } => write!(f, "{subject}.{field} is invalid: {reason}"),
            Self::DeclarationMismatch {
                field,
                expected,
                actual,
            } => write!(
                f,
                "Normal-card declaration {field} is {actual}, expected {expected}"
            ),
            Self::DescriptorShapeMismatch {
                key,
                descriptor,
                source,
            } => write!(
                f,
                "Normal-card visual {key:?} descriptor shape {descriptor} differs from source pin {source:?}"
            ),
            Self::SkillFrameOutOfBounds { key, frame, count } => write!(
                f,
                "Normal-card visual {key:?} frame {frame} exceeds sheet count {count}"
            ),
            Self::SourceOutOfBounds { key, source, page } => write!(
                f,
                "Normal-card visual {key:?} source {}x{}+{},{} leaves page {}",
                source.width, source.height, source.x, source.y, page
            ),
            Self::DestinationOutOfBounds { key, destination } => write!(
                f,
                "Normal-card visual {key:?} destination {}x{}+{},{} leaves the 48x48 box",
                destination.width, destination.height, destination.x, destination.y
            ),
            Self::ArithmeticOverflow { id } => {
                write!(f, "Normal-card source {id:?} RGBA shape overflows")
            }
        }
    }
}

impl std::error::Error for NormalCardAssetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Asset { source, .. } => Some(source),
            Self::Path { source, .. } => Some(source),
            _ => None,
        }
    }
}
