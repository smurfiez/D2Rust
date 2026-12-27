//! Immutable Normal-offer image-page and sampling preparation.
//!
//! This module describes source pages only. It does not create Bevy `Image`
//! assets, install GPU samplers, resize pixels, or assume that an existing HUD
//! cache contains any page. A later host can atomically register the returned
//! full-page, straight-RGBA sources and then consume the exact crop/layout and
//! bilinear kernels. The Sorceress page is shared by `Arc`; the four item pages
//! retain their independent source identities.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use d2s_classic_assets::ui::normal_card_assets::{
    NORMAL_CARD_ICON_BOX_SIZE, NORMAL_CARD_SOURCE_BUILD, NormalCardAssetError, NormalCardAssets,
    NormalCardFit, NormalCardLayout, NormalCardSampling, NormalCardScale, NormalCardSourceId,
    NormalCardVisualKey,
};
use d2s_classic_assets::ui::{
    CLASSIC_UI_SKILL_ICON_SIZE, ClassicUiAssetId, ClassicUiAssets, ClassicUiSkillIconId,
};
use d2s_classic_assets::{PixelSize, RgbaImage, URect};
use d2s_client_api::normal_offer::NormalOfferVisualKey;

/// Exact decoded page identity needed by the ten Normal-offer visuals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalOfferImagePageId {
    SharedSorceress,
    Charm,
    Amulet,
    Boots,
    Ring,
}

impl NormalOfferImagePageId {
    pub const ALL: [Self; 5] = [
        Self::SharedSorceress,
        Self::Charm,
        Self::Amulet,
        Self::Boots,
        Self::Ring,
    ];

    pub const fn source_id(self) -> NormalCardSourceId {
        match self {
            Self::SharedSorceress => NormalCardSourceId::SkillIconsSor,
            Self::Charm => NormalCardSourceId::Charm,
            Self::Amulet => NormalCardSourceId::Amulet,
            Self::Boots => NormalCardSourceId::Boots,
            Self::Ring => NormalCardSourceId::Ring,
        }
    }

    pub const fn opening_asset(self) -> Option<ClassicUiAssetId> {
        match self {
            Self::SharedSorceress => Some(ClassicUiAssetId::SkillIconsSor),
            Self::Charm | Self::Amulet | Self::Boots | Self::Ring => None,
        }
    }
}

/// Full decoded source page plus the evidence needed for a later cache key.
/// No renderer asset handle is present in this preparation type.
#[derive(Clone, Debug)]
pub struct NormalOfferImagePage {
    id: NormalOfferImagePageId,
    path: &'static str,
    size: PixelSize,
    source_byte_len: u64,
    source_sha256: [u8; 32],
    rgba: Arc<RgbaImage>,
}

impl NormalOfferImagePage {
    pub const fn id(&self) -> NormalOfferImagePageId {
        self.id
    }

    pub const fn source_id(&self) -> NormalCardSourceId {
        self.id.source_id()
    }

    pub const fn path(&self) -> &'static str {
        self.path
    }

    pub const fn size(&self) -> PixelSize {
        self.size
    }

    pub const fn source_byte_len(&self) -> u64 {
        self.source_byte_len
    }

    pub const fn source_sha256(&self) -> [u8; 32] {
        self.source_sha256
    }

    pub fn source_sha256_hex(&self) -> String {
        d2s_classic_assets::to_hex(&self.source_sha256)
    }

    /// Complete source page, never a prepared/cropped/resized replacement.
    pub fn rgba(&self) -> &Arc<RgbaImage> {
        &self.rgba
    }

    pub const fn opening_asset(&self) -> Option<ClassicUiAssetId> {
        self.id.opening_asset()
    }
}

/// Atomic source-page input set for a later renderer installation.
#[derive(Clone, Debug)]
pub struct NormalOfferImageRegistrations {
    source_build: &'static str,
    pages: Vec<NormalOfferImagePage>,
}

impl NormalOfferImageRegistrations {
    /// Collect exactly the unique pages used by one prepared hand in stable
    /// page-id order. Reusing another allocation for a duplicate page is a
    /// typed error rather than a hidden cache/mutation assumption.
    pub fn from_icons(icons: &[PreparedNormalOfferIcon]) -> Result<Self, NormalOfferAssetError> {
        let mut pages = BTreeMap::new();
        for icon in icons {
            let page = icon.page();
            if let Some(existing) = pages.insert(page.id, page.clone())
                && !Arc::ptr_eq(&existing.rgba, &page.rgba)
            {
                return Err(NormalOfferAssetError::DuplicatePageStorage { page: page.id });
            }
        }
        Ok(Self {
            source_build: NORMAL_CARD_SOURCE_BUILD,
            pages: pages.into_values().collect(),
        })
    }

    pub const fn source_build(&self) -> &'static str {
        self.source_build
    }

    pub fn pages(&self) -> &[NormalOfferImagePage] {
        &self.pages
    }
}

/// Alpha/interpolation domain required by the source resize instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferRgbaDomain {
    /// Interpolate R, G, B and A independently without premultiplying.
    StraightRgba8,
}

/// One exact source-to-48x48-box instruction. `layout.destination` remains
/// relative to the icon box; screen placement belongs to the caller.
#[derive(Clone, Debug)]
pub struct PreparedNormalOfferIcon {
    key: NormalOfferVisualKey,
    page: NormalOfferImagePage,
    layout: NormalCardLayout,
}

impl PreparedNormalOfferIcon {
    pub const fn key(&self) -> NormalOfferVisualKey {
        self.key
    }

    pub fn page(&self) -> &NormalOfferImagePage {
        &self.page
    }

    pub const fn layout(&self) -> NormalCardLayout {
        self.layout
    }

    pub const fn source_rect(&self) -> URect {
        self.layout.source
    }

    pub const fn destination_within_box(&self) -> URect {
        self.layout.destination
    }

    pub const fn sampling(&self) -> NormalCardSampling {
        self.layout.sampling
    }

    pub const fn fit(&self) -> NormalCardFit {
        self.layout.fit
    }

    pub const fn scale(&self) -> NormalCardScale {
        self.layout.scale
    }

    pub const fn rgba_domain(&self) -> NormalOfferRgbaDomain {
        NormalOfferRgbaDomain::StraightRgba8
    }

    /// Pixel-center kernel in full-page coordinates. Coordinates are relative
    /// to the 48x48 destination box, exactly as in `NormalCardLayout`.
    pub fn bilinear_kernel(
        &self,
        x: u32,
        y: u32,
    ) -> Option<d2s_classic_assets::ui::normal_card_assets::NormalCardBilinearKernel> {
        self.layout.bilinear_kernel(x, y)
    }
}

/// Typed visual-source failure. No variant selects substitute artwork.
#[derive(Debug)]
pub enum NormalOfferAssetError {
    CardAsset(NormalCardAssetError),
    SharedSorceressPageMismatch,
    PageDimension {
        page: NormalOfferImagePageId,
        expected: PixelSize,
        actual: PixelSize,
    },
    PageBufferLength {
        page: NormalOfferImagePageId,
        expected: usize,
        actual: usize,
    },
    SourceCropOutOfBounds {
        key: NormalOfferVisualKey,
        source: URect,
        page: PixelSize,
    },
    DestinationOutOfBounds {
        key: NormalOfferVisualKey,
        destination: URect,
    },
    DuplicatePageStorage {
        page: NormalOfferImagePageId,
    },
}

impl fmt::Display for NormalOfferAssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Normal-offer image preparation failed: {self:?}")
    }
}

impl std::error::Error for NormalOfferAssetError {}

impl From<NormalCardAssetError> for NormalOfferAssetError {
    fn from(value: NormalCardAssetError) -> Self {
        Self::CardAsset(value)
    }
}

/// Resolve one of all ten validated DTO visuals against the actual opening
/// and optional Normal-card asset sets. No rank/rarity inference occurs here.
pub fn prepare_normal_offer_icon(
    opening: &ClassicUiAssets,
    cards: &NormalCardAssets,
    key: NormalOfferVisualKey,
) -> Result<PreparedNormalOfferIcon, NormalOfferAssetError> {
    verify_shared_sorceress(opening, cards)?;
    match key {
        NormalOfferVisualKey::FireBolt
        | NormalOfferVisualKey::ChargedBolt
        | NormalOfferVisualKey::IceBolt => {
            let icon_id = match key {
                NormalOfferVisualKey::FireBolt => ClassicUiSkillIconId::FireBolt,
                NormalOfferVisualKey::ChargedBolt => ClassicUiSkillIconId::ChargedBolt,
                NormalOfferVisualKey::IceBolt => ClassicUiSkillIconId::IceBolt,
                _ => unreachable!("opening icons are exhausted above"),
            };
            let icon = opening.skill_icon(icon_id);
            if icon.source() != icon_id.expected_source_rect()
                || icon.frame() != icon_id.expected_frame()
                || icon.sheet_asset() != icon_id.sheet_asset()
            {
                return Err(NormalOfferAssetError::SharedSorceressPageMismatch);
            }
            let page = page_from_cards(cards, NormalOfferImagePageId::SharedSorceress)?;
            finish_icon(
                key,
                page,
                NormalCardLayout {
                    source: icon.source(),
                    destination: URect::new(0, 0, 48, 48),
                    sampling: NormalCardSampling::Nearest,
                    fit: NormalCardFit::SkillFrame,
                    scale: NormalCardScale::Native,
                },
            )
        }
        _ => {
            let card_key = match key {
                NormalOfferVisualKey::FrozenArmor => NormalCardVisualKey::FrozenArmor,
                NormalOfferVisualKey::Warmth => NormalCardVisualKey::Warmth,
                NormalOfferVisualKey::Telekinesis => NormalCardVisualKey::Telekinesis,
                NormalOfferVisualKey::SmallCharm => NormalCardVisualKey::SmallCharm,
                NormalOfferVisualKey::Amulet => NormalCardVisualKey::Amulet,
                NormalOfferVisualKey::Boots => NormalCardVisualKey::Boots,
                NormalOfferVisualKey::Ring => NormalCardVisualKey::Ring,
                NormalOfferVisualKey::FireBolt
                | NormalOfferVisualKey::ChargedBolt
                | NormalOfferVisualKey::IceBolt => {
                    unreachable!("opening icons were handled above")
                }
            };
            let prepared = cards.prepared(card_key)?;
            let page_id = match prepared.image().id() {
                NormalCardSourceId::SkillIconsSor => NormalOfferImagePageId::SharedSorceress,
                NormalCardSourceId::Charm => NormalOfferImagePageId::Charm,
                NormalCardSourceId::Amulet => NormalOfferImagePageId::Amulet,
                NormalCardSourceId::Boots => NormalOfferImagePageId::Boots,
                NormalCardSourceId::Ring => NormalOfferImagePageId::Ring,
                NormalCardSourceId::UiManifest => {
                    return Err(NormalOfferAssetError::SharedSorceressPageMismatch);
                }
            };
            let page = page_from_cards(cards, page_id)?;
            finish_icon(key, page, prepared.layout())
        }
    }
}

fn verify_shared_sorceress(
    opening: &ClassicUiAssets,
    cards: &NormalCardAssets,
) -> Result<(), NormalOfferAssetError> {
    let card_page = cards
        .image(NormalCardSourceId::SkillIconsSor)
        .ok_or(NormalOfferAssetError::SharedSorceressPageMismatch)?;
    let opening_page = opening.skill_icons_sor();
    if !Arc::ptr_eq(card_page.image_arc(), opening_page.image_arc())
        || card_page.path().as_str() != opening_page.path().as_str()
        || card_page.source_byte_len() != opening_page.source_byte_len()
        || card_page.source_sha256() != opening_page.source_sha256()
    {
        return Err(NormalOfferAssetError::SharedSorceressPageMismatch);
    }
    Ok(())
}

fn page_from_cards(
    cards: &NormalCardAssets,
    id: NormalOfferImagePageId,
) -> Result<NormalOfferImagePage, NormalOfferAssetError> {
    let source = cards
        .image(id.source_id())
        .ok_or(NormalOfferAssetError::SharedSorceressPageMismatch)?;
    let expected = id
        .source_id()
        .expected_size()
        .ok_or(NormalOfferAssetError::SharedSorceressPageMismatch)?;
    let actual = source.size();
    if actual != expected {
        return Err(NormalOfferAssetError::PageDimension {
            page: id,
            expected,
            actual,
        });
    }
    let expected_len = expected
        .rgba_bytes()
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(NormalOfferAssetError::PageBufferLength {
            page: id,
            expected: usize::MAX,
            actual: source.image().pixels().len(),
        })?;
    if source.image().pixels().len() != expected_len {
        return Err(NormalOfferAssetError::PageBufferLength {
            page: id,
            expected: expected_len,
            actual: source.image().pixels().len(),
        });
    }
    Ok(NormalOfferImagePage {
        id,
        path: id.source_id().path(),
        size: actual,
        source_byte_len: source.source_byte_len(),
        source_sha256: source.source_sha256(),
        rgba: Arc::clone(source.image_arc()),
    })
}

fn finish_icon(
    key: NormalOfferVisualKey,
    page: NormalOfferImagePage,
    layout: NormalCardLayout,
) -> Result<PreparedNormalOfferIcon, NormalOfferAssetError> {
    if !layout.source.is_within(page.size) {
        return Err(NormalOfferAssetError::SourceCropOutOfBounds {
            key,
            source: layout.source,
            page: page.size,
        });
    }
    if !layout.destination.is_within(PixelSize::new(
        NORMAL_CARD_ICON_BOX_SIZE,
        NORMAL_CARD_ICON_BOX_SIZE,
    )) {
        return Err(NormalOfferAssetError::DestinationOutOfBounds {
            key,
            destination: layout.destination,
        });
    }
    if layout.destination.width != CLASSIC_UI_SKILL_ICON_SIZE
        && layout.fit == NormalCardFit::SkillFrame
    {
        return Err(NormalOfferAssetError::DestinationOutOfBounds {
            key,
            destination: layout.destination,
        });
    }
    Ok(PreparedNormalOfferIcon { key, page, layout })
}
