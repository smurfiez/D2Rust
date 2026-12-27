//! Pure, immutable Classic Normal-offer visual preparation.
//!
//! This is not a `UiScreen::LevelUp` implementation, an active HUD frame, a
//! renderer plugin, or a selection controller. It consumes an already validated
//! private-field DTO and real Classic assets, retains the complete frame, and
//! returns source-page/text/geometry metadata only. No host, world, clock, RNG,
//! Bevy `World`, camera creation, command construction, or effect inference is
//! present. Preparation and page selection are deterministic pure functions;
//! moving a local page cursor cannot alter the retained offer or its controls.

use std::fmt;
use std::sync::Arc;

use d2s_classic_assets::ui::normal_card_assets::{NORMAL_CARD_ICON_BOX_SIZE, NormalCardAssets};
use d2s_classic_assets::ui::{
    CLASSIC_UI_SKILL_ICON_SIZE, ClassicUiAssetId, ClassicUiAssets, ClassicUiFontKind,
    ClassicUiLayout, ClassicUiRgba,
};
use d2s_client_api::normal_offer::{
    NormalOfferApplication, NormalOfferCardDetail, NormalOfferCardKey, NormalOfferCardSupport,
    NormalOfferCardVisual, NormalOfferContentUnsupported, NormalOfferDetailUnsupported,
    NormalOfferEpoch, NormalOfferError, NormalOfferFrame, NormalOfferFrameStyle,
    NormalOfferPosition, NormalOfferRankTransition, NormalOfferRarity,
};
use d2s_client_api::{SnapshotId, Tick};

use super::hud::ClassicHudRect;
use super::normal_offer_assets::{
    NormalOfferAssetError, NormalOfferImageRegistrations, PreparedNormalOfferIcon,
    prepare_normal_offer_icon,
};
use super::normal_offer_text::{
    NORMAL_OFFER_TEXT_LINE_WIDTH, NORMAL_OFFER_TEXT_LINES_PER_PAGE, NormalOfferTextError,
    NormalOfferTextLine, NormalOfferTextPage, PreparedNormalOfferText, prepare_normal_offer_text,
};

// Exact original fixed-screen choice geometry. These values deliberately do
// not introduce Normal-specific expansion/rescaling.
pub const NORMAL_OFFER_MODAL_X: u32 = 16;
pub const NORMAL_OFFER_MODAL_Y: u32 = 14;
pub const NORMAL_OFFER_MODAL_WIDTH: u32 = 372;
pub const NORMAL_OFFER_MODAL_MAX_HEIGHT: u32 = 478;
pub const NORMAL_OFFER_CARD_BORDER_WIDTH: u32 = 1;
pub const NORMAL_OFFER_CARD_PADDING_X: u32 = 8;
pub const NORMAL_OFFER_CARD_PADDING_Y: u32 = 3;
pub const NORMAL_OFFER_CARD_ITEM_GAP: u32 = 8;
pub const NORMAL_OFFER_CARD_VERTICAL_GAP: u32 = 4;
pub const NORMAL_OFFER_MODAL_ITEM_GAP: u32 = 4;
pub const NORMAL_OFFER_CARD_KEY_WIDTH: u32 = 10;
pub const NORMAL_OFFER_CARD_LINES_GAP: u32 = 2;
pub const NORMAL_OFFER_HEADING: &str = "Level Up";
pub const NORMAL_OFFER_CARD_BACKGROUND_RGBA: ClassicUiRgba = ClassicUiRgba::new(0, 0, 0, 0xc7);
pub const NORMAL_OFFER_OVERLAY_DIM_RGBA: ClassicUiRgba = ClassicUiRgba::new(0, 0, 0, 0x4d);

pub const NORMAL_OFFER_CONTENT_WIDTH: u32 =
    NORMAL_OFFER_MODAL_WIDTH - 2 * (NORMAL_OFFER_CARD_BORDER_WIDTH + NORMAL_OFFER_CARD_PADDING_X);
pub const NORMAL_OFFER_LINES_WIDTH: u32 = NORMAL_OFFER_CONTENT_WIDTH
    - NORMAL_OFFER_CARD_KEY_WIDTH
    - NORMAL_OFFER_CARD_ITEM_GAP
    - CLASSIC_UI_SKILL_ICON_SIZE
    - NORMAL_OFFER_CARD_ITEM_GAP;

const _: () = assert!(NORMAL_OFFER_LINES_WIDTH == NORMAL_OFFER_TEXT_LINE_WIDTH);
const _: () = assert!(NORMAL_CARD_ICON_BOX_SIZE == CLASSIC_UI_SKILL_ICON_SIZE);

/// Numeric key labels are bindings only, never a sufficient selection command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferInputKey {
    One,
    Two,
    Three,
}

impl NormalOfferInputKey {
    pub const fn from_position(position: NormalOfferPosition) -> Self {
        match position {
            NormalOfferPosition::FIRST => Self::One,
            NormalOfferPosition::SECOND => Self::Two,
            _ => Self::Three,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::Two => "2",
            Self::Three => "3",
        }
    }
}

/// Values needed by a later canonical intent builder. This is not an intent,
/// command, authorization, effect selection, or assertion of host acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOfferIntentFacts {
    snapshot: SnapshotId,
    epoch: NormalOfferEpoch,
    expected_ui_revision: u64,
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    ranks: NormalOfferRankTransition,
    application: NormalOfferApplication,
    support: NormalOfferCardSupport,
    input_key: NormalOfferInputKey,
}

impl NormalOfferIntentFacts {
    pub const fn snapshot(&self) -> SnapshotId {
        self.snapshot
    }

    pub const fn epoch(&self) -> NormalOfferEpoch {
        self.epoch
    }

    pub const fn expected_ui_revision(&self) -> u64 {
        self.expected_ui_revision
    }

    pub const fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub const fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub const fn ranks(&self) -> NormalOfferRankTransition {
        self.ranks
    }

    pub const fn application(&self) -> NormalOfferApplication {
        self.application
    }

    pub const fn support(&self) -> NormalOfferCardSupport {
        self.support
    }

    pub const fn selectable(&self) -> bool {
        self.support.selectable()
    }

    pub const fn input_key(&self) -> NormalOfferInputKey {
        self.input_key
    }
}

/// A fixed gold numeric key run, measured by the real `font16` advances.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferKeyLine {
    input_key: NormalOfferInputKey,
    text: &'static str,
    font: ClassicUiFontKind,
    asset: ClassicUiAssetId,
    color: ClassicUiRgba,
    rect: ClassicHudRect,
    total_advance: u32,
}

impl NormalOfferKeyLine {
    pub const fn input_key(&self) -> NormalOfferInputKey {
        self.input_key
    }

    pub const fn text(&self) -> &'static str {
        self.text
    }

    pub const fn font(&self) -> ClassicUiFontKind {
        self.font
    }

    pub const fn asset(&self) -> ClassicUiAssetId {
        self.asset
    }

    pub const fn color(&self) -> ClassicUiRgba {
        self.color
    }

    pub const fn rect(&self) -> ClassicHudRect {
        self.rect
    }

    pub const fn total_advance(&self) -> u32 {
        self.total_advance
    }
}

/// One prepared Normal card, including all source copy and all future pages.
#[derive(Clone, Debug)]
pub struct PreparedNormalOfferCard {
    visual: NormalOfferCardVisual,
    facts: NormalOfferIntentFacts,
    rect: ClassicHudRect,
    lines_rect: ClassicHudRect,
    icon_box: ClassicHudRect,
    icon: PreparedNormalOfferIcon,
    key_line: NormalOfferKeyLine,
    text: PreparedNormalOfferText,
}

impl PreparedNormalOfferCard {
    pub const fn visual(&self) -> NormalOfferCardVisual {
        self.visual
    }

    pub const fn facts(&self) -> NormalOfferIntentFacts {
        self.facts
    }

    pub const fn position(&self) -> NormalOfferPosition {
        self.facts.position
    }

    pub const fn key(&self) -> NormalOfferCardKey {
        self.facts.key
    }

    pub const fn rect(&self) -> ClassicHudRect {
        self.rect
    }

    pub const fn lines_rect(&self) -> ClassicHudRect {
        self.lines_rect
    }

    pub const fn icon_box(&self) -> ClassicHudRect {
        self.icon_box
    }

    pub fn icon_destination_rect(&self) -> ClassicHudRect {
        let destination = self.icon.destination_within_box();
        ClassicHudRect::new(
            self.icon_box.x + destination.x,
            self.icon_box.y + destination.y,
            destination.width,
            destination.height,
        )
    }

    pub fn icon(&self) -> &PreparedNormalOfferIcon {
        &self.icon
    }

    pub fn key_line(&self) -> &NormalOfferKeyLine {
        &self.key_line
    }

    pub fn text(&self) -> &PreparedNormalOfferText {
        &self.text
    }
}

/// A local per-card page position. Its complete frame fence prevents a cursor
/// from one snapshot/epoch/UI revision being applied to another offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferPageCursor {
    snapshot: SnapshotId,
    epoch: NormalOfferEpoch,
    ui_revision: u64,
    position: NormalOfferPosition,
    page_index: usize,
}

impl NormalOfferPageCursor {
    pub const fn first(frame: &NormalOfferFrame, position: NormalOfferPosition) -> Self {
        Self {
            snapshot: frame.identity().snapshot(),
            epoch: frame.epoch(),
            ui_revision: frame.identity().ui_revision(),
            position,
            page_index: 0,
        }
    }

    pub const fn with_page(mut self, page_index: usize) -> Self {
        self.page_index = page_index;
        self
    }

    pub const fn snapshot(self) -> SnapshotId {
        self.snapshot
    }

    pub const fn epoch(self) -> NormalOfferEpoch {
        self.epoch
    }

    pub const fn ui_revision(self) -> u64 {
        self.ui_revision
    }

    pub const fn position(self) -> NormalOfferPosition {
        self.position
    }

    pub const fn page_index(self) -> usize {
        self.page_index
    }

    pub fn next(self, prepared: &PreparedNormalOffer) -> Result<Self, NormalOfferPageCursorError> {
        let page = prepared.page(&self)?;
        if self.page_index + 1 >= page.page_count() {
            return Err(NormalOfferPageCursorError::LastPage {
                position: self.position,
                page_index: self.page_index,
            });
        }
        Ok(Self {
            page_index: self.page_index + 1,
            ..self
        })
    }

    pub fn previous(
        self,
        prepared: &PreparedNormalOffer,
    ) -> Result<Self, NormalOfferPageCursorError> {
        prepared.page(&self)?;
        let Some(page_index) = self.page_index.checked_sub(1) else {
            return Err(NormalOfferPageCursorError::FirstPage {
                position: self.position,
            });
        };
        Ok(Self { page_index, ..self })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferPageCursorError {
    FrameMismatch {
        position: NormalOfferPosition,
    },
    PageOutOfBounds {
        position: NormalOfferPosition,
        found: usize,
        count: usize,
    },
    FirstPage {
        position: NormalOfferPosition,
    },
    LastPage {
        position: NormalOfferPosition,
        page_index: usize,
    },
}

impl fmt::Display for NormalOfferPageCursorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Normal-offer local page cursor failed: {self:?}")
    }
}

impl std::error::Error for NormalOfferPageCursorError {}

/// One selected two-line view, borrowed from a complete prepared card.
#[derive(Clone, Debug)]
pub struct NormalOfferPageView<'a> {
    prepared: &'a PreparedNormalOffer,
    card: &'a PreparedNormalOfferCard,
    page: NormalOfferTextPage,
}

impl<'a> NormalOfferPageView<'a> {
    pub fn frame(&self) -> &'a NormalOfferFrame {
        self.prepared.frame()
    }

    pub const fn card(&self) -> &'a PreparedNormalOfferCard {
        self.card
    }

    pub const fn page(&self) -> NormalOfferTextPage {
        self.page
    }

    pub fn page_count(&self) -> usize {
        self.card.text.pages().len()
    }

    pub fn lines(&self) -> &'a [NormalOfferTextLine] {
        self.card.text.page_lines(self.page)
    }

    /// Place this page in the original fixed 280px/two-row text viewport.
    pub fn viewport_lines(&self) -> Vec<NormalOfferViewportLine<'a>> {
        self.lines()
            .iter()
            .enumerate()
            .map(|(row, line)| {
                debug_assert!(row < NORMAL_OFFER_TEXT_LINES_PER_PAGE);
                let lines = self.card.lines_rect;
                let x = lines.x + (lines.width - line.total_advance()) / 2;
                let line_height = self.prepared.font16_height;
                let y = lines.y + row as u32 * (line_height + NORMAL_OFFER_CARD_LINES_GAP);
                NormalOfferViewportLine {
                    line,
                    rect: ClassicHudRect::new(x, y, line.total_advance(), line_height),
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct NormalOfferViewportLine<'a> {
    line: &'a NormalOfferTextLine,
    rect: ClassicHudRect,
}

impl<'a> NormalOfferViewportLine<'a> {
    pub const fn line(&self) -> &'a NormalOfferTextLine {
        self.line
    }

    pub const fn rect(&self) -> ClassicHudRect {
        self.rect
    }
}

/// Explicit integration destination: metadata only, no root entity is spawned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalOfferRootDestination {
    ExistingClassicHudRoot { viewport: ClassicHudRect },
}

/// The complete modal frame plan, including immutable DTO and source pages.
#[derive(Clone, Debug)]
pub struct PreparedNormalOffer {
    frame: Arc<NormalOfferFrame>,
    cards: [PreparedNormalOfferCard; 3],
    images: NormalOfferImageRegistrations,
    root: NormalOfferRootDestination,
    heading_rect: ClassicHudRect,
    modal_height: u32,
    font16_height: u32,
}

impl PreparedNormalOffer {
    pub fn frame(&self) -> &NormalOfferFrame {
        &self.frame
    }

    pub fn frame_arc(&self) -> &Arc<NormalOfferFrame> {
        &self.frame
    }

    pub fn cards(&self) -> &[PreparedNormalOfferCard; 3] {
        &self.cards
    }

    pub fn images(&self) -> &NormalOfferImageRegistrations {
        &self.images
    }

    pub const fn root(&self) -> NormalOfferRootDestination {
        self.root
    }

    pub const fn heading_rect(&self) -> ClassicHudRect {
        self.heading_rect
    }

    pub const fn modal_height(&self) -> u32 {
        self.modal_height
    }

    pub const fn heading(&self) -> &'static str {
        NORMAL_OFFER_HEADING
    }

    pub const fn overlay_rect(&self) -> ClassicHudRect {
        ClassicHudRect::new(
            0,
            0,
            ClassicUiLayout::LOGICAL_WIDTH,
            ClassicUiLayout::LOGICAL_HEIGHT,
        )
    }

    pub fn page(
        &self,
        cursor: &NormalOfferPageCursor,
    ) -> Result<NormalOfferPageView<'_>, NormalOfferPageCursorError> {
        if cursor.snapshot != self.frame.identity().snapshot()
            || cursor.epoch != self.frame.epoch()
            || cursor.ui_revision != self.frame.identity().ui_revision()
        {
            return Err(NormalOfferPageCursorError::FrameMismatch {
                position: cursor.position,
            });
        }
        let card = &self.cards[cursor.position.index()];
        let count = card.text.pages().len();
        let Some(page) = card.text.page(cursor.page_index) else {
            return Err(NormalOfferPageCursorError::PageOutOfBounds {
                position: cursor.position,
                found: cursor.page_index,
                count,
            });
        };
        Ok(NormalOfferPageView {
            prepared: self,
            card,
            page,
        })
    }
}

#[derive(Debug)]
pub enum NormalOfferPreparationError {
    InvalidFrame(NormalOfferError),
    UnsupportedContent {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        reason: NormalOfferContentUnsupported,
    },
    UnsupportedDetail {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        reason: NormalOfferDetailUnsupported,
    },
    SelectableDimFrame {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
    },
    Palette {
        name: &'static str,
    },
    PaletteValue {
        name: &'static str,
        expected: ClassicUiRgba,
        actual: ClassicUiRgba,
    },
    HeadingLayout {
        reason: String,
    },
    Geometry {
        position: Option<NormalOfferPosition>,
        height: u32,
        max: u32,
    },
    Text(NormalOfferTextError),
    Asset(NormalOfferAssetError),
}

impl fmt::Display for NormalOfferPreparationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFrame(error) => write!(f, "invalid Normal offer frame: {error}"),
            Self::Text(error) => error.fmt(f),
            Self::Asset(error) => error.fmt(f),
            _ => write!(f, "Normal-offer preparation failed closed: {self:?}"),
        }
    }
}

impl std::error::Error for NormalOfferPreparationError {}

impl From<NormalOfferError> for NormalOfferPreparationError {
    fn from(value: NormalOfferError) -> Self {
        Self::InvalidFrame(value)
    }
}

impl From<NormalOfferTextError> for NormalOfferPreparationError {
    fn from(value: NormalOfferTextError) -> Self {
        Self::Text(value)
    }
}

impl From<NormalOfferAssetError> for NormalOfferPreparationError {
    fn from(value: NormalOfferAssetError) -> Self {
        Self::Asset(value)
    }
}

/// Prepare one complete immutable Normal offer. Any failure returns no plan.
/// The original frame is retained by `Arc`, including all application/support,
/// controls, locale strings, ranks and identities for later client processing.
pub fn prepare_normal_offer(
    frame: Arc<NormalOfferFrame>,
    assets: &ClassicUiAssets,
    normal_cards: &NormalCardAssets,
) -> Result<PreparedNormalOffer, NormalOfferPreparationError> {
    frame.validate()?;
    for card in frame.offers() {
        match card.content() {
            d2s_client_api::normal_offer::NormalOfferCardContent::SourceBacked(text) => {
                if let NormalOfferCardDetail::Unsupported(reason) = text.detail() {
                    return Err(NormalOfferPreparationError::UnsupportedDetail {
                        position: card.position(),
                        key: card.key(),
                        reason: *reason,
                    });
                }
            }
            d2s_client_api::normal_offer::NormalOfferCardContent::Unsupported(reason) => {
                return Err(NormalOfferPreparationError::UnsupportedContent {
                    position: card.position(),
                    key: card.key(),
                    reason: *reason,
                });
            }
        }
        if card.visual().frame() == NormalOfferFrameStyle::Dim && card.selectable() {
            return Err(NormalOfferPreparationError::SelectableDimFrame {
                position: card.position(),
                key: card.key(),
            });
        }
    }

    let magic = palette(assets, "blue", ClassicUiRgba::rgb(105, 105, 255))?;
    let rare = palette(assets, "yellow", ClassicUiRgba::rgb(255, 255, 100))?;
    let gold = palette(assets, "gold", ClassicUiRgba::rgb(199, 179, 119))?;
    let white = palette(assets, "white", ClassicUiRgba::rgb(255, 255, 255))?;
    let font16 = assets.font(ClassicUiFontKind::Font16);
    let font42 = assets.font(ClassicUiFontKind::Font42);

    let heading_layout = font42.layout_ascii(NORMAL_OFFER_HEADING).map_err(|error| {
        NormalOfferPreparationError::HeadingLayout {
            reason: error.to_string(),
        }
    })?;
    let heading_advance = u32::try_from(heading_layout.total_advance).map_err(|_| {
        NormalOfferPreparationError::HeadingLayout {
            reason: "negative heading advance".to_string(),
        }
    })?;
    let heading_width =
        heading_advance
            .checked_add(1)
            .ok_or(NormalOfferPreparationError::HeadingLayout {
                reason: "heading shadow width overflow".to_string(),
            })?;
    if heading_width > NORMAL_OFFER_MODAL_WIDTH {
        return Err(NormalOfferPreparationError::HeadingLayout {
            reason: format!(
                "heading width {heading_width} exceeds modal {NORMAL_OFFER_MODAL_WIDTH}"
            ),
        });
    }
    let heading_rect = ClassicHudRect::new(
        NORMAL_OFFER_MODAL_X + (NORMAL_OFFER_MODAL_WIDTH - heading_width) / 2,
        NORMAL_OFFER_MODAL_Y,
        heading_width,
        font42.height() + 1,
    );
    let first_card_y = NORMAL_OFFER_MODAL_Y
        .checked_add(heading_rect.height)
        .and_then(|value| value.checked_add(NORMAL_OFFER_MODAL_ITEM_GAP))
        .ok_or(NormalOfferPreparationError::Geometry {
            position: None,
            height: u32::MAX,
            max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
        })?;

    let lines_height = font16
        .height()
        .checked_mul(2)
        .and_then(|value| value.checked_add(NORMAL_OFFER_CARD_LINES_GAP))
        .ok_or(NormalOfferPreparationError::Geometry {
            position: None,
            height: u32::MAX,
            max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
        })?;
    let content_height = CLASSIC_UI_SKILL_ICON_SIZE.max(lines_height);
    let card_height = content_height
        .checked_add(2 * (NORMAL_OFFER_CARD_BORDER_WIDTH + NORMAL_OFFER_CARD_PADDING_Y))
        .ok_or(NormalOfferPreparationError::Geometry {
            position: None,
            height: u32::MAX,
            max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
        })?;
    let mut cards = Vec::with_capacity(3);
    for (index, card) in frame.offers().iter().enumerate() {
        let position = card.position();
        let row_offset = index as u32 * (card_height + NORMAL_OFFER_CARD_VERTICAL_GAP);
        let card_y = first_card_y + row_offset;
        let rect = ClassicHudRect::new(
            NORMAL_OFFER_MODAL_X,
            card_y,
            NORMAL_OFFER_MODAL_WIDTH,
            card_height,
        );
        let content_x =
            NORMAL_OFFER_MODAL_X + NORMAL_OFFER_CARD_BORDER_WIDTH + NORMAL_OFFER_CARD_PADDING_X;
        let content_y = card_y + NORMAL_OFFER_CARD_BORDER_WIDTH + NORMAL_OFFER_CARD_PADDING_Y;
        let key_x = content_x;
        let key_y = content_y + (content_height - font16.height()) / 2;
        let icon_x = content_x + NORMAL_OFFER_CARD_KEY_WIDTH + NORMAL_OFFER_CARD_ITEM_GAP;
        let icon_box = ClassicHudRect::new(
            icon_x,
            content_y,
            CLASSIC_UI_SKILL_ICON_SIZE,
            CLASSIC_UI_SKILL_ICON_SIZE,
        );
        let lines_x = icon_x + CLASSIC_UI_SKILL_ICON_SIZE + NORMAL_OFFER_CARD_ITEM_GAP;
        let lines_y = content_y + (content_height - lines_height) / 2;
        let lines_rect =
            ClassicHudRect::new(lines_x, lines_y, NORMAL_OFFER_LINES_WIDTH, lines_height);

        let key_layout = font16
            .layout_ascii(NormalOfferInputKey::from_position(position).label())
            .map_err(|error| NormalOfferPreparationError::HeadingLayout {
                reason: format!("numeric card key failed: {error}"),
            })?;
        let key_advance = u32::try_from(key_layout.total_advance).map_err(|_| {
            NormalOfferPreparationError::HeadingLayout {
                reason: "negative numeric-card-key advance".to_string(),
            }
        })?;
        let input_key = NormalOfferInputKey::from_position(position);
        let key_line = NormalOfferKeyLine {
            input_key,
            text: input_key.label(),
            font: ClassicUiFontKind::Font16,
            asset: ClassicUiAssetId::Font16,
            color: gold,
            rect: ClassicHudRect::new(key_x, key_y, key_advance, font16.height()),
            total_advance: key_advance,
        };
        let title_color = match card.visual().rarity() {
            NormalOfferRarity::Magic => magic,
            NormalOfferRarity::Rare => rare,
        };
        let text =
            prepare_normal_offer_text(card, font16, title_color, white, NORMAL_OFFER_LINES_WIDTH)?;
        let icon = prepare_normal_offer_icon(assets, normal_cards, card.visual().key())?;
        cards.push(PreparedNormalOfferCard {
            visual: card.visual(),
            facts: NormalOfferIntentFacts {
                snapshot: frame.identity().snapshot(),
                epoch: frame.epoch(),
                expected_ui_revision: frame.identity().ui_revision(),
                position,
                key: card.key(),
                ranks: card.ranks(),
                application: card.application(),
                support: card.support(),
                input_key,
            },
            rect,
            lines_rect,
            icon_box,
            icon,
            key_line,
            text,
        });
        let modal_bottom = rect.bottom().ok_or(NormalOfferPreparationError::Geometry {
            position: Some(position),
            height: u32::MAX,
            max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
        })?;
        if modal_bottom - NORMAL_OFFER_MODAL_Y > NORMAL_OFFER_MODAL_MAX_HEIGHT {
            return Err(NormalOfferPreparationError::Geometry {
                position: Some(position),
                height: modal_bottom - NORMAL_OFFER_MODAL_Y,
                max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
            });
        }
    }
    let cards: [PreparedNormalOfferCard; 3] =
        cards
            .try_into()
            .map_err(|cards: Vec<_>| NormalOfferPreparationError::Geometry {
                position: None,
                height: cards.len() as u32,
                max: 3,
            })?;
    let images = NormalOfferImageRegistrations::from_icons(
        &cards
            .iter()
            .map(|card| card.icon.clone())
            .collect::<Vec<_>>(),
    )?;
    let modal_height = cards
        .last()
        .and_then(|card| card.rect.bottom())
        .map(|bottom| bottom - NORMAL_OFFER_MODAL_Y)
        .ok_or(NormalOfferPreparationError::Geometry {
            position: None,
            height: 0,
            max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
        })?;
    if modal_height > NORMAL_OFFER_MODAL_MAX_HEIGHT {
        return Err(NormalOfferPreparationError::Geometry {
            position: None,
            height: modal_height,
            max: NORMAL_OFFER_MODAL_MAX_HEIGHT,
        });
    }
    Ok(PreparedNormalOffer {
        frame,
        cards,
        images,
        root: NormalOfferRootDestination::ExistingClassicHudRoot {
            viewport: ClassicHudRect::new(
                0,
                0,
                ClassicUiLayout::LOGICAL_WIDTH,
                ClassicUiLayout::LOGICAL_HEIGHT,
            ),
        },
        heading_rect,
        modal_height,
        font16_height: font16.height(),
    })
}

fn palette(
    assets: &ClassicUiAssets,
    name: &'static str,
    expected: ClassicUiRgba,
) -> Result<ClassicUiRgba, NormalOfferPreparationError> {
    let actual = assets
        .text_color(name)
        .map_err(|_| NormalOfferPreparationError::Palette { name })?;
    if actual != expected {
        return Err(NormalOfferPreparationError::PaletteValue {
            name,
            expected,
            actual,
        });
    }
    Ok(actual)
}

/// Tick retained for explicit read-only snapshot/evidence assertions. This is
/// presentation data, not a clock read or simulation step.
pub const fn normal_offered_opened_tick(frame: &NormalOfferFrame) -> Tick {
    frame.opened_tick()
}
