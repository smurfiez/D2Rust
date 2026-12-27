//! Bounded Classic HUD UI asset and layout metadata foundation.
//!
//! This module is the renderer-independent asset side of the native Classic
//! HUD. It loads exactly the small evidenced subset needed by the first HUD
//! slice from a validated Classic pack and never draws, mutates gameplay or
//! reads simulation state:
//!
//! ```text
//! ui.json                       manifest (one file)
//! ui/ctrlpnl.png                control panel background     800x104
//! ui/life.png                   life globe fill               80x80
//! ui/life-glass.png             life globe glass              82x88
//! ui/mana.png                   mana globe fill               80x80
//! ui/mana-glass.png             mana globe glass              82x88
//! ui/skillicons-sor.png         Sorceress skill icon sheet   480x288
//! ui/skillicons-generic.png     generic skill icon sheet     480x144
//! ui/font-font8.png             small HUD/kills font         240x224
//! ui/font-font16.png            labels/cards font            224x256
//! ui/font-font42.png            heading font                 624x656
//! ```
//!
//! Those eleven source files total 190,542 bytes in the pinned snapshot
//! (62,410 for `ui.json` plus 128,132 for the ten PNGs). The five other font
//! families, other skill sheets and skill frames, skill trees, cursors, item
//! icons, mini-panel images, store/inventory artwork and the remaining
//! `ui.json` PNGs are intentionally outside this bounded slice. They are not
//! synthesized, re-rendered or guessed. `ui.json`'s nullable `exocet` field is
//! a D2R font hook and must be null (or absent) here; a non-null value fails
//! explicitly as outside the Classic UI profile.
//!
//! # Provenance and verification boundary
//!
//! [`ClassicUiAssets::from_reader`] accepts any [`ClassicPackReader`] (native
//! `LocalClassicPack`, browser/memory `MemoryClassicPack`, or another
//! implementation). `ui.json` is read with
//! [`ClassicPackReader::read_verified_manifest`] and checked against the
//! reader's [`crate::PackProvenance`] byte length and SHA-256 before parsing.
//! The ten PNG paths are a fixed static list in [`ClassicUiAssetId::ALL`];
//! manifest path strings are compared with that list and are never used to
//! request files. Every PNG is read with
//! [`ClassicPackReader::read_retained_file`] under a provenance-retained `ui`
//! media root and capped at 4 MiB per file (or a smaller caller bound).
//! `MemoryClassicPack`'s existing default 16 MiB total staging budget remains
//! the runtime pack total bound; this module assumes that bounded reader seam
//! rather than implementing a full media-tree downloader.
//!
//! `PackProvenance` authenticates the `ui.json` manifest entry but does not
//! authenticate individual retained PNG bytes against the provenance media
//! tree hash (`34bee9dd…` for the local UI tree). This module therefore makes
//! no claim that per-file source hashes are provenance-authenticated: it
//! records the byte length and SHA-256 computed from the actual loaded bytes
//! on each [`ClassicUiTexture`] so a cache can key on observed content. The
//! opt-in real-asset test checks the pinned manifest digest/sizes and the
//! observed subset shapes; it does not turn the retained-subset trust policy
//! into full media-tree authentication.
//!
//! PNG payloads use the existing bounded [`crate::decode_png_rgba8`] decoder
//! (indexed 1/2/4/8-bit with or without `tRNS`, plus 8-bit RGBA). PNG header
//! dimensions are checked against the fixed expected source size before the
//! pixel buffer is decoded, and the decoded buffer is checked again. Decoded
//! RGBA8 bytes and alpha values are preserved verbatim; no palette expansion,
//! premultiplication, alpha binarization or color replacement is introduced
//! here. The full page is stored once behind [`std::sync::Arc`] so glyph and
//! icon frames refer back to their source rectangle instead of copying full
//! pages per glyph.
//!
//! # Layout and text boundary
//!
//! [`ClassicUiLayout`] carries only source-established logical 800x600
//! coordinates (image-down pixels): panel, globe/glass, XP, skill buttons,
//! run-info/kills anchor, opening modal box and the legacy text shadow offset.
//! [`ClassicUiLayout::bottom_fill_rect`] computes an integer, bottom-anchored
//! fill rectangle from authoritative non-negative value/max inputs; it keeps
//! no hero or world state. [`ClassicUiFont::layout_ascii`] uses the exact
//! 256-entry source advance table and image-down 16x16 glyph grid, rejecting
//! unsupported text instead of cloning a fallback glyph. Colors are looked up
//! by source name from `ui.json`'s `textColors` palette; no RGB values are
//! hardcoded here. The source shadow pass offset is `(+1, +1)` and is left to
//! the caller, as are all drawing, card/choice text resolution, selected-skill
//! state and HUD commands.

/// Optional Normal-card visual expansion; calling it never changes the
/// opening loader's source set or behavior.
#[path = "normal_card_assets/mod.rs"]
pub mod normal_card_assets;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::error::ClassicAssetError;
use crate::geometry::{PixelSize, URect};
use crate::path::{AssetPathError, AssetRelPath};
use crate::png_decode::{
    PngDecodeLimits, PngInputEncoding, RgbaImage, decode_png_rgba8, read_png_dimensions,
};
use crate::provenance::{sha256_bytes, to_hex};
use crate::source::ClassicPackReader;
use crate::validate::SLICE_MAX_FILE_BYTES;

/// Pinned manifest path for the Classic UI metadata.
pub const UI_MANIFEST_PATH: &str = "ui.json";

/// Pinned byte size of the real local snapshot's `ui.json` (opt-in evidence).
pub const UI_MANIFEST_BYTES: u64 = 62_410;

/// Pinned SHA-256 of the real local snapshot's `ui.json` (opt-in evidence).
pub const UI_MANIFEST_SHA256: &str =
    "d10ae68e41abcf98d8a8f3460deb2f59acfcb618e396a81f27debd78706dff30";

/// Per-file read cap for this bounded UI subset (4 MiB).
pub const CLASSIC_UI_MAX_FILE_BYTES: u64 = SLICE_MAX_FILE_BYTES;

/// Maximum expected decoded pixels for any single bounded UI page.
///
/// The largest required page is `font42` at 624x656 = 409,344 pixels; the
/// logical 800x600 picture bound (480,000 pixels) covers it.
pub const CLASSIC_UI_MAX_PAGE_PIXELS: u64 = 800 * 600;

/// Maximum expected RGBA8 output bytes for one bounded UI page.
pub const CLASSIC_UI_MAX_PAGE_RGBA_BYTES: u64 = CLASSIC_UI_MAX_PAGE_PIXELS * 4;

/// Tight default PNG decode limits for the bounded UI pages.
pub const CLASSIC_UI_PNG_LIMITS: PngDecodeLimits = PngDecodeLimits {
    max_pixels: CLASSIC_UI_MAX_PAGE_PIXELS,
    max_output_bytes: CLASSIC_UI_MAX_PAGE_RGBA_BYTES,
    max_internal_bytes: 4 * 1024 * 1024,
};

/// Manifest plus the ten named PNGs: the exact bounded source-file count.
pub const CLASSIC_UI_SOURCE_FILE_COUNT: usize = 11;

/// Total source bytes of the pinned eleven-file subset (opt-in evidence).
pub const CLASSIC_UI_TOTAL_SOURCE_BYTES: u64 = 190_542;

/// Number of glyph entries in each source font advance table and grid.
pub const CLASSIC_UI_GLYPH_COUNT: usize = 256;

/// Source glyph grid is 16 columns by 16 rows, row-major image-down.
pub const CLASSIC_UI_GLYPH_COLUMNS: u32 = 16;
pub const CLASSIC_UI_GLYPH_ROWS: u32 = 16;

/// Source skill icon cell size in pixels.
pub const CLASSIC_UI_SKILL_ICON_SIZE: u32 = 48;

/// Source skill icon sheet column count.
pub const CLASSIC_UI_SKILL_SHEET_COLUMNS: u32 = 10;

/// Source skill counts declared for the two bounded icon sheets.
pub const CLASSIC_UI_SOR_SKILL_SHEET_COUNT: u32 = 60;
pub const CLASSIC_UI_GENERIC_SKILL_SHEET_COUNT: u32 = 24;

/// Maximum UTF-8 byte length accepted by the bounded ASCII text layout helper.
pub const MAX_CLASSIC_UI_TEXT_BYTES: usize = 1024;

/// Maximum number of source `textColors` palette entries parsed.
pub const MAX_CLASSIC_UI_TEXT_COLORS: usize = 256;

/// Maximum byte length of a source `textColors` key.
pub const MAX_CLASSIC_UI_COLOR_NAME_BYTES: usize = 64;

/// The ten PNG files in the bounded Classic HUD subset, in load order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicUiAssetId {
    ControlPanel,
    Life,
    LifeGlass,
    Mana,
    ManaGlass,
    SkillIconsSor,
    SkillIconsGeneric,
    Font8,
    Font16,
    Font42,
}

impl ClassicUiAssetId {
    /// Exact bounded subset, in deterministic load order.
    pub const ALL: [Self; 10] = [
        Self::ControlPanel,
        Self::Life,
        Self::LifeGlass,
        Self::Mana,
        Self::ManaGlass,
        Self::SkillIconsSor,
        Self::SkillIconsGeneric,
        Self::Font8,
        Self::Font16,
        Self::Font42,
    ];

    /// Exact retained asset path. Never derived from manifest input.
    pub const fn path(self) -> &'static str {
        match self {
            Self::ControlPanel => "ui/ctrlpnl.png",
            Self::Life => "ui/life.png",
            Self::LifeGlass => "ui/life-glass.png",
            Self::Mana => "ui/mana.png",
            Self::ManaGlass => "ui/mana-glass.png",
            Self::SkillIconsSor => "ui/skillicons-sor.png",
            Self::SkillIconsGeneric => "ui/skillicons-generic.png",
            Self::Font8 => "ui/font-font8.png",
            Self::Font16 => "ui/font-font16.png",
            Self::Font42 => "ui/font-font42.png",
        }
    }

    /// Validated typed relative path for this static asset record.
    pub fn rel_path(self) -> Result<AssetRelPath, ClassicUiError> {
        AssetRelPath::parse(self.path()).map_err(ClassicUiError::Path)
    }

    /// Exact source PNG dimensions required for this asset.
    pub const fn expected_size(self) -> PixelSize {
        match self {
            Self::ControlPanel => PixelSize::new(800, 104),
            Self::Life => PixelSize::new(80, 80),
            Self::LifeGlass => PixelSize::new(82, 88),
            Self::Mana => PixelSize::new(80, 80),
            Self::ManaGlass => PixelSize::new(82, 88),
            Self::SkillIconsSor => PixelSize::new(480, 288),
            Self::SkillIconsGeneric => PixelSize::new(480, 144),
            Self::Font8 => PixelSize::new(240, 224),
            Self::Font16 => PixelSize::new(224, 256),
            Self::Font42 => PixelSize::new(624, 656),
        }
    }

    /// Byte size of this source file in the pinned local snapshot
    /// (opt-in evidence; the generic loader records observed bytes instead of
    /// rejecting a re-encoded snapshot by compressed length).
    pub const fn expected_source_bytes(self) -> u64 {
        match self {
            Self::ControlPanel => 22_502,
            Self::Life => 878,
            Self::LifeGlass => 547,
            Self::Mana => 780,
            Self::ManaGlass => 583,
            Self::SkillIconsSor => 33_890,
            Self::SkillIconsGeneric => 13_117,
            Self::Font8 => 5_110,
            Self::Font16 => 6_386,
            Self::Font42 => 44_339,
        }
    }
}

/// The three bounded source bitmap fonts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicUiFontKind {
    Font8,
    Font16,
    Font42,
}

/// Source HUD role for each bounded font (not an exhaustive game role claim).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassicUiFontRole {
    /// `font8`: compact HUD numeric rows such as kills.
    Kills,
    /// `font16`: globe labels and compact card lines.
    LabelsAndCards,
    /// `font42`: headings.
    Heading,
}

impl ClassicUiFontKind {
    pub const ALL: [Self; 3] = [Self::Font8, Self::Font16, Self::Font42];

    /// Exact key under `ui.json.fonts`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Font8 => "font8",
            Self::Font16 => "font16",
            Self::Font42 => "font42",
        }
    }

    /// Exact bitmap asset backing this font.
    pub const fn asset(self) -> ClassicUiAssetId {
        match self {
            Self::Font8 => ClassicUiAssetId::Font8,
            Self::Font16 => ClassicUiAssetId::Font16,
            Self::Font42 => ClassicUiAssetId::Font42,
        }
    }

    /// Bounded source HUD role.
    pub const fn role(self) -> ClassicUiFontRole {
        match self {
            Self::Font8 => ClassicUiFontRole::Kills,
            Self::Font16 => ClassicUiFontRole::LabelsAndCards,
            Self::Font42 => ClassicUiFontRole::Heading,
        }
    }
}

/// The four bounded source skill icon frames.
///
/// These are source-backed icons for the opening HUD only. Active skill
/// selection, evolved frames, names and card state remain caller/game state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicUiSkillIconId {
    GenericAttack,
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl ClassicUiSkillIconId {
    pub const ALL: [Self; 4] = [
        Self::GenericAttack,
        Self::FireBolt,
        Self::ChargedBolt,
        Self::IceBolt,
    ];

    /// Exact key under `ui.json.skillIcons.skills`.
    pub const fn manifest_key(self) -> &'static str {
        match self {
            Self::GenericAttack => "Attack",
            Self::FireBolt => "Fire Bolt",
            Self::ChargedBolt => "Charged Bolt",
            Self::IceBolt => "Ice Bolt",
        }
    }

    /// Exact key under `ui.json.skillIcons.sheets`.
    pub const fn sheet_key(self) -> &'static str {
        match self {
            Self::GenericAttack => "generic",
            Self::FireBolt | Self::ChargedBolt | Self::IceBolt => "sor",
        }
    }

    /// Sheet asset backing this icon.
    pub const fn sheet_asset(self) -> ClassicUiAssetId {
        match self {
            Self::GenericAttack => ClassicUiAssetId::SkillIconsGeneric,
            Self::FireBolt | Self::ChargedBolt | Self::IceBolt => ClassicUiAssetId::SkillIconsSor,
        }
    }

    /// Exact source base frame index in the sheet.
    pub const fn expected_frame(self) -> u32 {
        match self {
            Self::GenericAttack => 2,
            Self::FireBolt => 0,
            Self::ChargedBolt => 4,
            Self::IceBolt => 6,
        }
    }

    /// Exact source rectangle derived from frame, ten columns and 48 px cells.
    pub const fn expected_source_rect(self) -> URect {
        match self {
            Self::GenericAttack => URect::new(96, 0, 48, 48),
            Self::FireBolt => URect::new(0, 0, 48, 48),
            Self::ChargedBolt => URect::new(192, 0, 48, 48),
            Self::IceBolt => URect::new(288, 0, 48, 48),
        }
    }
}

/// RGBA color with one byte per channel, parsed from `ui.json.textColors`.
///
/// Source arrays with three entries (RGB) receive opaque alpha `255`; four
/// entry arrays preserve the source alpha byte. Other lengths, non-integers
/// and out-of-range channels are rejected at load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassicUiRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ClassicUiRgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    pub const fn as_rgba8(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// One source glyph rectangle plus its signed source advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicUiGlyph {
    /// Source code point index in `0..=255` (image-down 16x16 grid).
    pub code: u8,
    /// Exact source crop inside the font bitmap page.
    pub source: URect,
    /// Signed source advance in logical pixels (`i32`, negatives preserved).
    pub advance: i32,
}

/// One glyph placement within a single line laid out from pen x = 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicUiPlacedGlyph {
    pub code: u8,
    pub source: URect,
    /// Left pen position before applying this glyph's advance; may be negative
    /// if a preceding source advance is negative.
    pub pen_x: i32,
    pub advance: i32,
}

/// Single-line integer pen layout of caller-supplied ASCII text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassicUiTextLayout {
    pub font: ClassicUiFontKind,
    pub placements: Vec<ClassicUiPlacedGlyph>,
    /// Pen position after the last glyph (sum of source advances).
    pub total_advance: i32,
}

/// Parsed metadata of one bounded source bitmap font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassicUiFont {
    kind: ClassicUiFontKind,
    cell_width: u32,
    cell_height: u32,
    top: u32,
    height: u32,
    peak: u32,
    advance: [i32; CLASSIC_UI_GLYPH_COUNT],
}

impl ClassicUiFont {
    pub fn kind(&self) -> ClassicUiFontKind {
        self.kind
    }

    pub fn asset(&self) -> ClassicUiAssetId {
        self.kind.asset()
    }

    /// Bounded source HUD role for this font.
    pub fn role(&self) -> ClassicUiFontRole {
        self.kind.role()
    }

    /// Character cell width in source bitmap pixels.
    pub fn cell_width(&self) -> u32 {
        self.cell_width
    }

    /// Character cell height in source bitmap pixels.
    pub fn cell_height(&self) -> u32 {
        self.cell_height
    }

    /// Source top offset inside each glyph cell row.
    pub fn top(&self) -> u32 {
        self.top
    }

    /// Source glyph crop height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Source brightness threshold preserved from `ui.json.fonts.<name>.peak`.
    pub fn peak(&self) -> u32 {
        self.peak
    }

    /// Full raw 256-entry source advance table.
    pub fn advances(&self) -> &[i32; CLASSIC_UI_GLYPH_COUNT] {
        &self.advance
    }

    /// Raw source advance for `code`; zero is preserved in the table and
    /// treated as a missing glyph by [`Self::glyph`].
    pub fn advance(&self, code: u8) -> i32 {
        self.advance[usize::from(code)]
    }

    /// Image-down source rectangle for `code` in the 16x16 glyph grid.
    pub fn glyph_rect(&self, code: u8) -> URect {
        let column = u32::from(code) % CLASSIC_UI_GLYPH_COLUMNS;
        let row = u32::from(code) / CLASSIC_UI_GLYPH_COLUMNS;
        let x = column * self.cell_width;
        let y = row * self.cell_height + self.top;
        URect::new(x, y, self.cell_width, self.height)
    }

    /// Exact source glyph lookup; a zero source advance is an explicit
    /// missing glyph, never silently cloned from another code point.
    ///
    /// The legacy helper maps out-of-table/zero-advance characters to `?`
    /// (63). This foundation does not copy that fallback: callers receive
    /// `MissingGlyph` and must decide any fallback explicitly. Every advance
    /// in the three selected real source fonts is non-zero.
    pub fn glyph(&self, code: u8) -> Result<ClassicUiGlyph, ClassicUiError> {
        let advance = self.advance(code);
        if advance == 0 {
            return Err(ClassicUiError::MissingGlyph {
                font: self.kind,
                code,
            });
        }
        Ok(ClassicUiGlyph {
            code,
            source: self.glyph_rect(code),
            advance,
        })
    }

    /// Lay out one line of printable ASCII (`U+0020..=U+007E`) using the raw
    /// source advances and image-down glyph rects.
    ///
    /// No float conversion, kerning guess, normalization or fallback glyph is
    /// applied. Negative advances are preserved and checked; overflow fails
    /// with [`ClassicUiError::TextAdvanceOverflow`]. Color selection and the
    /// optional `(+1, +1)` shadow pass are caller responsibilities.
    pub fn layout_ascii(&self, text: &str) -> Result<ClassicUiTextLayout, ClassicUiError> {
        if text.len() > MAX_CLASSIC_UI_TEXT_BYTES {
            return Err(ClassicUiError::TextTooLong {
                bytes: text.len(),
                max: MAX_CLASSIC_UI_TEXT_BYTES,
            });
        }
        let mut placements = Vec::with_capacity(text.len());
        let mut pen_x = 0i32;
        for character in text.chars() {
            if !(character == ' ' || character.is_ascii_graphic()) {
                return Err(ClassicUiError::UnsupportedTextCharacter {
                    font: self.kind,
                    character,
                });
            }
            let code = u8::try_from(u32::from(character)).map_err(|_| {
                ClassicUiError::UnsupportedTextCharacter {
                    font: self.kind,
                    character,
                }
            })?;
            let glyph = self.glyph(code)?;
            placements.push(ClassicUiPlacedGlyph {
                code,
                source: glyph.source,
                pen_x,
                advance: glyph.advance,
            });
            pen_x = pen_x
                .checked_add(glyph.advance)
                .ok_or(ClassicUiError::TextAdvanceOverflow { font: self.kind })?;
        }
        Ok(ClassicUiTextLayout {
            font: self.kind,
            placements,
            total_advance: pen_x,
        })
    }
}

/// Parsed metadata of one bounded source skill icon sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicUiSkillSheet {
    asset: ClassicUiAssetId,
    columns: u32,
    count: u32,
    icon_size: u32,
}

impl ClassicUiSkillSheet {
    pub fn asset(&self) -> ClassicUiAssetId {
        self.asset
    }

    pub fn columns(&self) -> u32 {
        self.columns
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn icon_size(&self) -> u32 {
        self.icon_size
    }
}

/// Parsed metadata and frame rectangle of one bounded source skill icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicUiSkillIcon {
    id: ClassicUiSkillIconId,
    sheet: ClassicUiSkillSheet,
    frame: u32,
    source: URect,
    page: u32,
    row: u32,
    column: u32,
}

impl ClassicUiSkillIcon {
    pub fn id(&self) -> ClassicUiSkillIconId {
        self.id
    }

    pub fn sheet(&self) -> &ClassicUiSkillSheet {
        &self.sheet
    }

    pub fn sheet_asset(&self) -> ClassicUiAssetId {
        self.sheet.asset()
    }

    /// Exact source sheet frame index.
    pub fn frame(&self) -> u32 {
        self.frame
    }

    /// Exact 48x48 source sheet crop selected by `frame`, ten columns,
    /// image-down row-major. This is a source frame reference, not a
    /// multicolor or scaled re-render copy.
    pub fn source(&self) -> URect {
        self.source
    }

    /// Preserved `ui.json` skill-tree metadata fields (not used to compute the
    /// sheet crop; full skill tree panes are out of scope).
    pub fn page(&self) -> u32 {
        self.page
    }

    pub fn row(&self) -> u32 {
        self.row
    }

    pub fn column(&self) -> u32 {
        self.column
    }
}

/// One fully decoded, source-backed UI bitmap page.
///
/// The full decoded RGBA8 page is stored once in an [`Arc`]; glyph/icon/frame
/// records refer to source rectangles instead of duplicating pixels.
#[derive(Debug, Clone)]
pub struct ClassicUiTexture {
    id: ClassicUiAssetId,
    path: AssetRelPath,
    encoding: PngInputEncoding,
    image: Arc<RgbaImage>,
    source_byte_len: u64,
    source_sha256: [u8; 32],
}

impl ClassicUiTexture {
    pub fn id(&self) -> ClassicUiAssetId {
        self.id
    }

    pub fn path(&self) -> &AssetRelPath {
        &self.path
    }

    pub fn encoding(&self) -> PngInputEncoding {
        self.encoding
    }

    /// Shared full-page decoded RGBA8 image (one allocation, not per glyph).
    pub fn image_arc(&self) -> &Arc<RgbaImage> {
        &self.image
    }

    pub fn image(&self) -> &RgbaImage {
        &self.image
    }

    pub fn size(&self) -> PixelSize {
        self.image.size()
    }

    /// Actual bytes read for this retained source file.
    pub fn source_byte_len(&self) -> u64 {
        self.source_byte_len
    }

    /// SHA-256 of the actual bytes returned by the pack reader, for cache
    /// identity. This is not a provenance-authenticated tree digest.
    pub fn source_sha256(&self) -> [u8; 32] {
        self.source_sha256
    }

    pub fn source_sha256_hex(&self) -> String {
        to_hex(&self.source_sha256)
    }

    /// Cache/source record for this loaded file.
    pub fn source_file(&self) -> ClassicUiSourceFile {
        ClassicUiSourceFile {
            path: self.path.clone(),
            byte_len: self.source_byte_len,
            sha256: self.source_sha256,
        }
    }
}

/// Observed byte length and SHA-256 for one loaded source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassicUiSourceFile {
    pub path: AssetRelPath,
    pub byte_len: u64,
    pub sha256: [u8; 32],
}

impl ClassicUiSourceFile {
    pub fn sha256_hex(&self) -> String {
        to_hex(&self.sha256)
    }
}

/// Source-established logical 800x600 HUD layout geometry.
///
/// Coordinates are integer, image-down logical pixels. This carries only
/// static asset geometry; it is not hero/world state and performs no drawing.
/// Opening-modal constants describe container geometry only: card titles,
/// levels, descriptions/opaque text IDs, skill-tree panes, active cards and
/// title color choices remain caller/upstream data and are intentionally
/// absent rather than fabricated here.
pub struct ClassicUiLayout;

impl ClassicUiLayout {
    pub const LOGICAL_WIDTH: u32 = 800;
    pub const LOGICAL_HEIGHT: u32 = 600;
    pub const LOGICAL_SIZE: PixelSize = PixelSize::new(800, 600);

    /// `ui/ctrlpnl.png` origin and 800x104 panel rectangle at the bottom of
    /// the logical picture.
    pub const CONTROL_PANEL_ORIGIN: (u32, u32) = (0, 496);
    pub const CONTROL_PANEL_RECT: URect = URect::new(0, 496, 800, 104);

    /// Life globe fill base rectangle (`ui/life.png`, bottom-anchored 80x80)
    /// and glass overlay (`ui/life-glass.png`, 82x88).
    pub const LIFE_FILL_RECT: URect = URect::new(30, 507, 80, 80);
    pub const LIFE_GLASS_RECT: URect = URect::new(28, 507, 82, 88);

    /// Mana globe fill base rectangle (`ui/mana.png`, 80x80) and glass
    /// overlay (`ui/mana-glass.png`, 82x88).
    pub const MANA_FILL_RECT: URect = URect::new(690, 508, 80, 80);
    pub const MANA_GLASS_RECT: URect = URect::new(691, 504, 82, 88);

    /// Life/mana label anchors relative to the logical 800x600 picture.
    pub const LIFE_LABEL_TOP: u32 = 482;
    pub const LIFE_LABEL_LEFT: u32 = 12;
    pub const MANA_LABEL_TOP: u32 = 482;
    pub const MANA_LABEL_RIGHT_INSET: u32 = 12;
    pub const LIFE_MANA_LABEL_FONT: ClassicUiFontKind = ClassicUiFontKind::Font16;

    /// XP bar rectangle.
    pub const XP_BAR_RECT: URect = URect::new(256, 560, 120, 4);

    /// Standardized 48x48 skill button rectangles. The left button displays
    /// the generic Attack icon in the bounded HUD; the right button is where
    /// the caller places its selected skill icon. Active selection is not
    /// derived here.
    pub const SKILL_LEFT_BUTTON_RECT: URect = URect::new(117, 552, 48, 48);
    pub const SKILL_RIGHT_BUTTON_RECT: URect = URect::new(635, 552, 48, 48);

    /// Run-info block anchor containing the right-aligned kills row.
    ///
    /// Source layout anchors `#run-info` at top/right inset 8 in the logical
    /// 800x600 picture; the kills row is a right-aligned `font8` row inside
    /// that block, so its y depends on the rows above it and is not claimed
    /// as fixed 8.
    pub const RUN_INFO_TOP_INSET: u32 = 8;
    pub const RUN_INFO_RIGHT_INSET: u32 = 8;
    pub const KILLS_FONT: ClassicUiFontKind = ClassicUiFontKind::Font8;

    /// Generic opening choice-modal box anchor/width and source maximum
    /// height. No card text, title color or description content is implied.
    pub const OPENING_MODAL_X: u32 = 16;
    pub const OPENING_MODAL_Y: u32 = 14;
    pub const OPENING_MODAL_WIDTH: u32 = 372;
    pub const OPENING_MODAL_MAX_HEIGHT: u32 = 478;

    /// Source shadow pass offset (`+1, +1`), left to the caller.
    pub const TEXT_SHADOW_OFFSET_X: i32 = 1;
    pub const TEXT_SHADOW_OFFSET_Y: i32 = 1;

    /// Compute a bottom-anchored fill rectangle from authoritative integer
    /// value/max inputs.
    ///
    /// `value` is clamped to `0..=max`, zero `max` is an explicit error, and
    /// multiplication is performed in `u128` so no `u32` scaling overflow is
    /// possible. A zero filled height yields a zero-height rectangle, meaning
    /// nothing is visible. Example: the life base rect `(30, 507, 80, 80)` at
    /// half health (`value = 1, max = 2`) yields `(30, 547, 80, 40)`.
    pub fn bottom_fill_rect(base: URect, value: u64, max: u64) -> Result<URect, ClassicUiError> {
        if max == 0 {
            return Err(ClassicUiError::InvalidFillCapacity { max });
        }
        let clamped = value.min(max);
        let scaled = (u128::from(base.height) * u128::from(clamped)) / u128::from(max);
        let filled = u32::try_from(scaled).map_err(|_| ClassicUiError::ArithmeticOverflow {
            context: "bottom_fill_rect height",
        })?;
        let offset = base.height - filled;
        let y = base
            .y
            .checked_add(offset)
            .ok_or(ClassicUiError::ArithmeticOverflow {
                context: "bottom_fill_rect origin",
            })?;
        Ok(URect::new(base.x, y, base.width, filled))
    }
}

/// Fully validated, bounded Classic HUD asset and metadata profile.
///
/// This type owns the eleven source records and derived layouts only. It
/// carries no hero/world state, no Bevy types, no commands and no RNG.
#[derive(Debug, Clone)]
pub struct ClassicUiAssets {
    manifest_path: AssetRelPath,
    manifest_source_byte_len: u64,
    manifest_source_sha256: [u8; 32],
    control_panel: ClassicUiTexture,
    life: ClassicUiTexture,
    life_glass: ClassicUiTexture,
    mana: ClassicUiTexture,
    mana_glass: ClassicUiTexture,
    skill_icons_sor: ClassicUiTexture,
    skill_icons_generic: ClassicUiTexture,
    font8_texture: ClassicUiTexture,
    font16_texture: ClassicUiTexture,
    font42_texture: ClassicUiTexture,
    font8: ClassicUiFont,
    font16: ClassicUiFont,
    font42: ClassicUiFont,
    skill_sheet_sor: ClassicUiSkillSheet,
    skill_sheet_generic: ClassicUiSkillSheet,
    generic_attack: ClassicUiSkillIcon,
    fire_bolt: ClassicUiSkillIcon,
    charged_bolt: ClassicUiSkillIcon,
    ice_bolt: ClassicUiSkillIcon,
    text_colors: BTreeMap<String, ClassicUiRgba>,
}

impl ClassicUiAssets {
    /// Load the exact bounded Classic HUD subset from a validated pack reader.
    ///
    /// The effective per-file read bound is `min(max_file_bytes,
    /// CLASSIC_UI_MAX_FILE_BYTES)` (4 MiB). `ui.json` is verified against the
    /// reader's provenance digest/size, parsed with strict duplicate-key
    /// rejection, and its selected declarations are cross-checked against the
    /// static source records before any PNG is read. Each PNG is read only
    /// from the static [`ClassicUiAssetId::ALL`] path under the retained `ui`
    /// root, header-checked against the expected source dimensions and then
    /// decoded with the existing bounded PNG decoder.
    pub fn from_reader<P: ClassicPackReader + ?Sized>(
        pack: &P,
        max_file_bytes: u64,
        limits: PngDecodeLimits,
    ) -> Result<Self, ClassicUiError> {
        let manifest_path = AssetRelPath::parse(UI_MANIFEST_PATH).map_err(ClassicUiError::Path)?;
        let file_bound = max_file_bytes.min(CLASSIC_UI_MAX_FILE_BYTES);
        let manifest_bytes = pack.read_verified_manifest(&manifest_path, file_bound)?;
        if manifest_bytes.len() as u64 > file_bound {
            return Err(ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
                subject: UI_MANIFEST_PATH.to_string(),
                limit: file_bound,
                actual: manifest_bytes.len() as u64,
            }));
        }
        // Recheck the exact manifest bytes against provenance as a defense in
        // depth around the reader seam.
        pack.provenance()
            .verify_manifest_bytes(&manifest_path, &manifest_bytes)?;
        let manifest_source_byte_len = manifest_bytes.len() as u64;
        let manifest_source_sha256 = sha256_bytes(&manifest_bytes);
        let parsed = parse_manifest(&manifest_bytes)?;

        let control_panel = load_texture(pack, ClassicUiAssetId::ControlPanel, file_bound, limits)?;
        let life = load_texture(pack, ClassicUiAssetId::Life, file_bound, limits)?;
        let life_glass = load_texture(pack, ClassicUiAssetId::LifeGlass, file_bound, limits)?;
        let mana = load_texture(pack, ClassicUiAssetId::Mana, file_bound, limits)?;
        let mana_glass = load_texture(pack, ClassicUiAssetId::ManaGlass, file_bound, limits)?;
        let skill_icons_sor =
            load_texture(pack, ClassicUiAssetId::SkillIconsSor, file_bound, limits)?;
        let skill_icons_generic = load_texture(
            pack,
            ClassicUiAssetId::SkillIconsGeneric,
            file_bound,
            limits,
        )?;
        let font8_texture = load_texture(pack, ClassicUiAssetId::Font8, file_bound, limits)?;
        let font16_texture = load_texture(pack, ClassicUiAssetId::Font16, file_bound, limits)?;
        let font42_texture = load_texture(pack, ClassicUiAssetId::Font42, file_bound, limits)?;

        Ok(Self {
            manifest_path,
            manifest_source_byte_len,
            manifest_source_sha256,
            control_panel,
            life,
            life_glass,
            mana,
            mana_glass,
            skill_icons_sor,
            skill_icons_generic,
            font8_texture,
            font16_texture,
            font42_texture,
            font8: parsed.font8,
            font16: parsed.font16,
            font42: parsed.font42,
            skill_sheet_sor: parsed.skill_sheet_sor,
            skill_sheet_generic: parsed.skill_sheet_generic,
            generic_attack: parsed.generic_attack,
            fire_bolt: parsed.fire_bolt,
            charged_bolt: parsed.charged_bolt,
            ice_bolt: parsed.ice_bolt,
            text_colors: parsed.text_colors,
        })
    }

    /// Load with the bounded 4 MiB per-file cap and tight UI PNG limits.
    pub fn from_reader_default<P: ClassicPackReader + ?Sized>(
        pack: &P,
    ) -> Result<Self, ClassicUiError> {
        Self::from_reader(pack, CLASSIC_UI_MAX_FILE_BYTES, CLASSIC_UI_PNG_LIMITS)
    }

    pub fn manifest_path(&self) -> &AssetRelPath {
        &self.manifest_path
    }

    /// Actual byte length of the loaded `ui.json`.
    pub fn manifest_source_byte_len(&self) -> u64 {
        self.manifest_source_byte_len
    }

    /// SHA-256 of the actual `ui.json` bytes loaded through the reader.
    pub fn manifest_source_sha256(&self) -> [u8; 32] {
        self.manifest_source_sha256
    }

    pub fn manifest_source_sha256_hex(&self) -> String {
        to_hex(&self.manifest_source_sha256)
    }

    pub fn control_panel(&self) -> &ClassicUiTexture {
        &self.control_panel
    }

    pub fn life(&self) -> &ClassicUiTexture {
        &self.life
    }

    pub fn life_glass(&self) -> &ClassicUiTexture {
        &self.life_glass
    }

    pub fn mana(&self) -> &ClassicUiTexture {
        &self.mana
    }

    pub fn mana_glass(&self) -> &ClassicUiTexture {
        &self.mana_glass
    }

    pub fn skill_icons_sor(&self) -> &ClassicUiTexture {
        &self.skill_icons_sor
    }

    pub fn skill_icons_generic(&self) -> &ClassicUiTexture {
        &self.skill_icons_generic
    }

    /// Look up one of the ten loaded source textures.
    pub fn texture(&self, id: ClassicUiAssetId) -> &ClassicUiTexture {
        match id {
            ClassicUiAssetId::ControlPanel => &self.control_panel,
            ClassicUiAssetId::Life => &self.life,
            ClassicUiAssetId::LifeGlass => &self.life_glass,
            ClassicUiAssetId::Mana => &self.mana,
            ClassicUiAssetId::ManaGlass => &self.mana_glass,
            ClassicUiAssetId::SkillIconsSor => &self.skill_icons_sor,
            ClassicUiAssetId::SkillIconsGeneric => &self.skill_icons_generic,
            ClassicUiAssetId::Font8 => &self.font8_texture,
            ClassicUiAssetId::Font16 => &self.font16_texture,
            ClassicUiAssetId::Font42 => &self.font42_texture,
        }
    }

    /// Look up one of the three selected fonts.
    pub fn font(&self, kind: ClassicUiFontKind) -> &ClassicUiFont {
        match kind {
            ClassicUiFontKind::Font8 => &self.font8,
            ClassicUiFontKind::Font16 => &self.font16,
            ClassicUiFontKind::Font42 => &self.font42,
        }
    }

    pub fn font8(&self) -> &ClassicUiFont {
        &self.font8
    }

    pub fn font16(&self) -> &ClassicUiFont {
        &self.font16
    }

    pub fn font42(&self) -> &ClassicUiFont {
        &self.font42
    }

    pub fn skill_sheet_sor(&self) -> &ClassicUiSkillSheet {
        &self.skill_sheet_sor
    }

    pub fn skill_sheet_generic(&self) -> &ClassicUiSkillSheet {
        &self.skill_sheet_generic
    }

    /// Look up one of the four bounded source skill icons.
    pub fn skill_icon(&self, id: ClassicUiSkillIconId) -> &ClassicUiSkillIcon {
        match id {
            ClassicUiSkillIconId::GenericAttack => &self.generic_attack,
            ClassicUiSkillIconId::FireBolt => &self.fire_bolt,
            ClassicUiSkillIconId::ChargedBolt => &self.charged_bolt,
            ClassicUiSkillIconId::IceBolt => &self.ice_bolt,
        }
    }

    /// All parsed `ui.json.textColors` entries in deterministic name order.
    pub fn text_colors(&self) -> &BTreeMap<String, ClassicUiRgba> {
        &self.text_colors
    }

    /// Resolve a source color name from `ui.json.textColors`; unknown names
    /// fail explicitly rather than falling back to white or another color.
    pub fn text_color(&self, name: &str) -> Result<ClassicUiRgba, ClassicUiError> {
        self.text_colors
            .get(name)
            .copied()
            .ok_or_else(|| ClassicUiError::UnknownTextColor {
                name: name.to_string(),
            })
    }

    /// Lay out one line of printable ASCII using the selected source font.
    pub fn layout_text(
        &self,
        font: ClassicUiFontKind,
        text: &str,
    ) -> Result<ClassicUiTextLayout, ClassicUiError> {
        self.font(font).layout_ascii(text)
    }

    /// Ordered observed source records for `ui.json` followed by the ten PNGs.
    pub fn source_files(&self) -> Vec<ClassicUiSourceFile> {
        let mut files = Vec::with_capacity(CLASSIC_UI_SOURCE_FILE_COUNT);
        files.push(ClassicUiSourceFile {
            path: self.manifest_path.clone(),
            byte_len: self.manifest_source_byte_len,
            sha256: self.manifest_source_sha256,
        });
        for id in ClassicUiAssetId::ALL {
            files.push(self.texture(id).source_file());
        }
        files
    }

    /// Total bytes actually loaded across the eleven bounded source files.
    pub fn total_source_bytes(&self) -> u64 {
        let mut total = self.manifest_source_byte_len;
        for id in ClassicUiAssetId::ALL {
            total = total.saturating_add(self.texture(id).source_byte_len);
        }
        total
    }
}

/// Typed failures at the bounded Classic UI asset/metadata boundary.
#[derive(Debug)]
pub enum ClassicUiError {
    Asset(ClassicAssetError),
    Path(AssetPathError),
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
    UnsupportedManifestField {
        field: String,
        reason: String,
    },
    UnsupportedSkillIconSize {
        size: u32,
    },
    SkillFrameOutOfBounds {
        icon: ClassicUiSkillIconId,
        frame: u32,
        count: u32,
    },
    FontGridOutOfBounds {
        font: ClassicUiFontKind,
        code: u8,
        rect: URect,
        page: PixelSize,
    },
    SkillIconOutOfBounds {
        icon: ClassicUiSkillIconId,
        rect: URect,
        page: PixelSize,
    },
    ImageBufferMismatch {
        id: ClassicUiAssetId,
        expected: u64,
        actual: usize,
    },
    MissingGlyph {
        font: ClassicUiFontKind,
        code: u8,
    },
    UnsupportedTextCharacter {
        font: ClassicUiFontKind,
        character: char,
    },
    TextTooLong {
        bytes: usize,
        max: usize,
    },
    TextAdvanceOverflow {
        font: ClassicUiFontKind,
    },
    UnknownTextColor {
        name: String,
    },
    InvalidFillCapacity {
        max: u64,
    },
    ArithmeticOverflow {
        context: &'static str,
    },
}

impl fmt::Display for ClassicUiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Asset(error) => write!(f, "classic asset failure: {error}"),
            Self::Path(error) => write!(f, "UI asset path failure: {error}"),
            Self::ManifestJson { reason } => write!(f, "ui.json is invalid JSON: {reason}"),
            Self::DuplicateJsonKey { key } => {
                write!(f, "ui.json contains duplicate JSON key {key:?}")
            }
            Self::NotAnObject { subject } => write!(f, "{subject} must be a JSON object"),
            Self::MissingField { subject, field } => {
                write!(f, "{subject} is missing required field {field}")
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
                "{field} declaration mismatch: expected {expected}, found {actual}"
            ),
            Self::UnsupportedManifestField { field, reason } => {
                write!(f, "unsupported ui.json field {field}: {reason}")
            }
            Self::UnsupportedSkillIconSize { size } => write!(
                f,
                "unsupported skill icon size {size}; bounded Classic HUD requires {CLASSIC_UI_SKILL_ICON_SIZE}"
            ),
            Self::SkillFrameOutOfBounds { icon, frame, count } => write!(
                f,
                "skill icon {icon:?} frame {frame} is out of bounds for sheet count {count}"
            ),
            Self::FontGridOutOfBounds {
                font,
                code,
                rect,
                page,
            } => write!(
                f,
                "font {font:?} glyph {code} rect {}x{}+{},{} leaves {}x{} page",
                rect.width, rect.height, rect.x, rect.y, page.width, page.height
            ),
            Self::SkillIconOutOfBounds { icon, rect, page } => write!(
                f,
                "skill icon {icon:?} rect {}x{}+{},{} leaves {}x{} page",
                rect.width, rect.height, rect.x, rect.y, page.width, page.height
            ),
            Self::ImageBufferMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "UI texture {id:?} decoded to {actual} RGBA bytes, expected {expected}"
            ),
            Self::MissingGlyph { font, code } => {
                write!(f, "font {font:?} has no glyph for code {code}")
            }
            Self::UnsupportedTextCharacter { font, character } => write!(
                f,
                "font {font:?} ASCII layout does not support character {character:?}"
            ),
            Self::TextTooLong { bytes, max } => {
                write!(f, "UI text is {bytes} bytes, exceeds bound {max}")
            }
            Self::TextAdvanceOverflow { font } => {
                write!(f, "font {font:?} text advance overflows i32")
            }
            Self::UnknownTextColor { name } => {
                write!(f, "ui.json.textColors has no color named {name:?}")
            }
            Self::InvalidFillCapacity { max } => {
                write!(f, "fill maximum must be positive, found {max}")
            }
            Self::ArithmeticOverflow { context } => {
                write!(f, "checked UI arithmetic overflowed ({context})")
            }
        }
    }
}

impl std::error::Error for ClassicUiError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Asset(error) => Some(error),
            Self::Path(error) => Some(error),
            _ => None,
        }
    }
}

impl From<ClassicAssetError> for ClassicUiError {
    fn from(error: ClassicAssetError) -> Self {
        Self::Asset(error)
    }
}

impl From<AssetPathError> for ClassicUiError {
    fn from(error: AssetPathError) -> Self {
        Self::Path(error)
    }
}

#[derive(Debug)]
struct ParsedManifest {
    font8: ClassicUiFont,
    font16: ClassicUiFont,
    font42: ClassicUiFont,
    skill_sheet_sor: ClassicUiSkillSheet,
    skill_sheet_generic: ClassicUiSkillSheet,
    generic_attack: ClassicUiSkillIcon,
    fire_bolt: ClassicUiSkillIcon,
    charged_bolt: ClassicUiSkillIcon,
    ice_bolt: ClassicUiSkillIcon,
    text_colors: BTreeMap<String, ClassicUiRgba>,
}

fn load_texture<P: ClassicPackReader + ?Sized>(
    pack: &P,
    id: ClassicUiAssetId,
    file_bound: u64,
    limits: PngDecodeLimits,
) -> Result<ClassicUiTexture, ClassicUiError> {
    let path = id.rel_path()?;
    let expected = id.expected_size();
    let expected_pixels = expected.area().ok_or(ClassicUiError::ArithmeticOverflow {
        context: "expected texture pixel count",
    })?;
    if expected_pixels > CLASSIC_UI_MAX_PAGE_PIXELS {
        return Err(ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
            subject: path.to_string(),
            limit: CLASSIC_UI_MAX_PAGE_PIXELS,
            actual: expected_pixels,
        }));
    }
    let expected_rgba = expected
        .rgba_bytes()
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "expected texture RGBA byte length",
        })?;
    if expected_rgba > CLASSIC_UI_MAX_PAGE_RGBA_BYTES {
        return Err(ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
            subject: path.to_string(),
            limit: CLASSIC_UI_MAX_PAGE_RGBA_BYTES,
            actual: expected_rgba,
        }));
    }
    pack.provenance().ensure_retained(&path)?;
    let bytes = pack.read_retained_file(&path, file_bound)?;
    if bytes.len() as u64 > file_bound {
        return Err(ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
            subject: path.to_string(),
            limit: file_bound,
            actual: bytes.len() as u64,
        }));
    }
    let source_byte_len = bytes.len() as u64;
    let source_sha256 = sha256_bytes(&bytes);
    let header_size = read_png_dimensions(&bytes, limits.max_internal_bytes)?;
    if header_size != expected {
        return Err(ClassicAssetError::DimsMismatch {
            subject: path.to_string(),
            expected,
            actual: header_size,
        }
        .into());
    }
    let decoded = decode_png_rgba8(&bytes, limits)?;
    if decoded.image.size() != expected {
        return Err(ClassicAssetError::DimsMismatch {
            subject: path.to_string(),
            expected,
            actual: decoded.image.size(),
        }
        .into());
    }
    if decoded.image.pixels().len() as u64 != expected_rgba {
        return Err(ClassicUiError::ImageBufferMismatch {
            id,
            expected: expected_rgba,
            actual: decoded.image.pixels().len(),
        });
    }
    Ok(ClassicUiTexture {
        id,
        path,
        encoding: decoded.encoding,
        image: Arc::new(decoded.image),
        source_byte_len,
        source_sha256,
    })
}

fn parse_manifest(bytes: &[u8]) -> Result<ParsedManifest, ClassicUiError> {
    let value = match crate::terrain::parse_strict_json_bytes(bytes, UI_MANIFEST_PATH) {
        Ok(value) => value,
        Err(crate::terrain::TerrainError::DuplicateJsonKey { key, .. }) => {
            return Err(ClassicUiError::DuplicateJsonKey { key });
        }
        Err(error) => {
            return Err(ClassicUiError::ManifestJson {
                reason: error.to_string(),
            });
        }
    };
    let root = value
        .as_object()
        .ok_or_else(|| ClassicUiError::NotAnObject {
            subject: UI_MANIFEST_PATH.to_string(),
        })?;

    for (field, expected) in [
        ("controlPanel", ClassicUiAssetId::ControlPanel.path()),
        ("life", ClassicUiAssetId::Life.path()),
        ("lifeGlass", ClassicUiAssetId::LifeGlass.path()),
        ("mana", ClassicUiAssetId::Mana.path()),
        ("manaGlass", ClassicUiAssetId::ManaGlass.path()),
    ] {
        expect_string_field(root, UI_MANIFEST_PATH, field, expected)?;
    }

    match root.get("exocet") {
        None | Some(Value::Null) => {}
        Some(Value::String(path)) => {
            return Err(ClassicUiError::UnsupportedManifestField {
                field: "ui.json.exocet".to_string(),
                reason: format!(
                    "non-null D2R Exocet font {path:?} is outside the bounded Classic UI profile"
                ),
            });
        }
        Some(other) => {
            return Err(invalid_field(
                UI_MANIFEST_PATH,
                "exocet",
                format!("expected null or absent, found {}", value_kind(other)),
            ));
        }
    }

    let fonts_value = required_field(root, UI_MANIFEST_PATH, "fonts")?;
    let fonts_obj = require_object(fonts_value, "ui.json.fonts")?;
    let font8 = parse_font(ClassicUiFontKind::Font8, fonts_obj)?;
    let font16 = parse_font(ClassicUiFontKind::Font16, fonts_obj)?;
    let font42 = parse_font(ClassicUiFontKind::Font42, fonts_obj)?;

    let skill_icons_value = required_field(root, UI_MANIFEST_PATH, "skillIcons")?;
    let skill_icons_obj = require_object(skill_icons_value, "ui.json.skillIcons")?;
    let icon_size = required_u32(skill_icons_obj, "ui.json.skillIcons", "size")?;
    if icon_size != CLASSIC_UI_SKILL_ICON_SIZE {
        return Err(ClassicUiError::UnsupportedSkillIconSize { size: icon_size });
    }
    let sheets_value = required_field(skill_icons_obj, "ui.json.skillIcons", "sheets")?;
    let sheets_obj = require_object(sheets_value, "ui.json.skillIcons.sheets")?;
    let skill_sheet_sor = parse_skill_sheet(
        sheets_obj,
        "sor",
        ClassicUiAssetId::SkillIconsSor,
        CLASSIC_UI_SOR_SKILL_SHEET_COUNT,
        icon_size,
    )?;
    let skill_sheet_generic = parse_skill_sheet(
        sheets_obj,
        "generic",
        ClassicUiAssetId::SkillIconsGeneric,
        CLASSIC_UI_GENERIC_SKILL_SHEET_COUNT,
        icon_size,
    )?;
    let skills_value = required_field(skill_icons_obj, "ui.json.skillIcons", "skills")?;
    let skills_obj = require_object(skills_value, "ui.json.skillIcons.skills")?;
    let generic_attack = parse_skill_icon(
        skills_obj,
        ClassicUiSkillIconId::GenericAttack,
        &skill_sheet_generic,
    )?;
    let fire_bolt = parse_skill_icon(skills_obj, ClassicUiSkillIconId::FireBolt, &skill_sheet_sor)?;
    let charged_bolt = parse_skill_icon(
        skills_obj,
        ClassicUiSkillIconId::ChargedBolt,
        &skill_sheet_sor,
    )?;
    let ice_bolt = parse_skill_icon(skills_obj, ClassicUiSkillIconId::IceBolt, &skill_sheet_sor)?;

    let text_colors_value = required_field(root, UI_MANIFEST_PATH, "textColors")?;
    let text_colors = parse_text_colors(text_colors_value)?;

    Ok(ParsedManifest {
        font8,
        font16,
        font42,
        skill_sheet_sor,
        skill_sheet_generic,
        generic_attack,
        fire_bolt,
        charged_bolt,
        ice_bolt,
        text_colors,
    })
}

fn parse_font(
    kind: ClassicUiFontKind,
    fonts_obj: &serde_json::Map<String, Value>,
) -> Result<ClassicUiFont, ClassicUiError> {
    let subject = format!("ui.json.fonts.{}", kind.key());
    let value = fonts_obj
        .get(kind.key())
        .ok_or_else(|| ClassicUiError::MissingField {
            subject: "ui.json.fonts".to_string(),
            field: kind.key().to_string(),
        })?;
    let obj = require_object(value, &subject)?;
    let file = required_string(obj, &subject, "file")?;
    expect_declaration(&format!("{subject}.file"), kind.asset().path(), file)?;
    let cell_width = required_u32(obj, &subject, "cellWidth")?;
    let cell_height = required_u32(obj, &subject, "cellHeight")?;
    let top_i32 = required_i32(obj, &subject, "top")?;
    let height = required_u32(obj, &subject, "height")?;
    let peak = required_u32(obj, &subject, "peak")?;
    let advance_value = required_field(obj, &subject, "advance")?;
    let advance_array = advance_value.as_array().ok_or_else(|| {
        invalid_field(
            &subject,
            "advance",
            format!(
                "expected array of {CLASSIC_UI_GLYPH_COUNT} integers, found {}",
                value_kind(advance_value)
            ),
        )
    })?;
    if advance_array.len() != CLASSIC_UI_GLYPH_COUNT {
        return Err(invalid_field(
            &subject,
            "advance",
            format!(
                "expected {CLASSIC_UI_GLYPH_COUNT} entries, found {}",
                advance_array.len()
            ),
        ));
    }
    let mut advance = [0i32; CLASSIC_UI_GLYPH_COUNT];
    for (index, entry) in advance_array.iter().enumerate() {
        let Some(number) = entry.as_number() else {
            return Err(invalid_field(
                &subject,
                &format!("advance[{index}]"),
                format!("expected integer, found {}", value_kind(entry)),
            ));
        };
        let Some(value) = number.as_i64() else {
            return Err(invalid_field(
                &subject,
                &format!("advance[{index}]"),
                "expected a finite integer in i32 range".to_string(),
            ));
        };
        advance[index] = i32::try_from(value).map_err(|_| {
            invalid_field(
                &subject,
                &format!("advance[{index}]"),
                format!("integer {value} does not fit i32"),
            )
        })?;
    }

    if cell_width == 0 {
        return Err(invalid_field(&subject, "cellWidth", "must be positive"));
    }
    if cell_height == 0 {
        return Err(invalid_field(&subject, "cellHeight", "must be positive"));
    }
    if height == 0 {
        return Err(invalid_field(&subject, "height", "must be positive"));
    }
    let top = u32::try_from(top_i32).map_err(|_| {
        invalid_field(
            &subject,
            "top",
            format!("glyph origin top {top_i32} must not be negative"),
        )
    })?;

    let expected = kind.asset().expected_size();
    let grid_width = cell_width.checked_mul(CLASSIC_UI_GLYPH_COLUMNS).ok_or(
        ClassicUiError::ArithmeticOverflow {
            context: "font grid width",
        },
    )?;
    let grid_height = cell_height.checked_mul(CLASSIC_UI_GLYPH_ROWS).ok_or(
        ClassicUiError::ArithmeticOverflow {
            context: "font grid height",
        },
    )?;
    if grid_width != expected.width || grid_height != expected.height {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.cellWidth/cellHeight"),
            expected: expected.to_string(),
            actual: format!("{grid_width}x{grid_height}"),
        });
    }
    let cell_bottom = top
        .checked_add(height)
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "font glyph cell height",
        })?;
    if cell_bottom > cell_height {
        return Err(invalid_field(
            &subject,
            "height",
            format!("top {top} + height {height} exceeds cellHeight {cell_height}"),
        ));
    }
    for code in 0..CLASSIC_UI_GLYPH_COUNT {
        let code_u32 = u32::try_from(code).map_err(|_| ClassicUiError::ArithmeticOverflow {
            context: "font glyph code",
        })?;
        let column = code_u32 % CLASSIC_UI_GLYPH_COLUMNS;
        let row = code_u32 / CLASSIC_UI_GLYPH_COLUMNS;
        let x = column
            .checked_mul(cell_width)
            .ok_or(ClassicUiError::ArithmeticOverflow {
                context: "font glyph x",
            })?;
        let y = row
            .checked_mul(cell_height)
            .and_then(|value| value.checked_add(top))
            .ok_or(ClassicUiError::ArithmeticOverflow {
                context: "font glyph y",
            })?;
        let rect = URect::new(x, y, cell_width, height);
        if !rect.is_within(expected) {
            let code = u8::try_from(code).map_err(|_| ClassicUiError::ArithmeticOverflow {
                context: "font glyph code byte",
            })?;
            return Err(ClassicUiError::FontGridOutOfBounds {
                font: kind,
                code,
                rect,
                page: expected,
            });
        }
    }

    Ok(ClassicUiFont {
        kind,
        cell_width,
        cell_height,
        top,
        height,
        peak,
        advance,
    })
}

fn parse_skill_sheet(
    sheets_obj: &serde_json::Map<String, Value>,
    key: &str,
    asset: ClassicUiAssetId,
    expected_count: u32,
    icon_size: u32,
) -> Result<ClassicUiSkillSheet, ClassicUiError> {
    let subject = format!("ui.json.skillIcons.sheets.{key}");
    let value = sheets_obj
        .get(key)
        .ok_or_else(|| ClassicUiError::MissingField {
            subject: "ui.json.skillIcons.sheets".to_string(),
            field: key.to_string(),
        })?;
    let obj = require_object(value, &subject)?;
    let file = required_string(obj, &subject, "file")?;
    expect_declaration(&format!("{subject}.file"), asset.path(), file)?;
    let columns = required_u32(obj, &subject, "columns")?;
    let count = required_u32(obj, &subject, "count")?;
    if columns == 0 {
        return Err(invalid_field(&subject, "columns", "must be positive"));
    }
    if count == 0 {
        return Err(invalid_field(&subject, "count", "must be positive"));
    }
    if columns != CLASSIC_UI_SKILL_SHEET_COLUMNS {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.columns"),
            expected: CLASSIC_UI_SKILL_SHEET_COLUMNS.to_string(),
            actual: columns.to_string(),
        });
    }
    if count != expected_count {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.count"),
            expected: expected_count.to_string(),
            actual: count.to_string(),
        });
    }
    let rows = count
        .checked_add(columns - 1)
        .and_then(|total| total.checked_div(columns))
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "skill sheet row count",
        })?;
    let expected = asset.expected_size();
    let width = columns
        .checked_mul(icon_size)
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "skill sheet width",
        })?;
    let height = rows
        .checked_mul(icon_size)
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "skill sheet height",
        })?;
    if width != expected.width || height != expected.height {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.gridSize"),
            expected: expected.to_string(),
            actual: format!("{width}x{height}"),
        });
    }
    Ok(ClassicUiSkillSheet {
        asset,
        columns,
        count,
        icon_size,
    })
}

fn parse_skill_icon(
    skills_obj: &serde_json::Map<String, Value>,
    id: ClassicUiSkillIconId,
    sheet: &ClassicUiSkillSheet,
) -> Result<ClassicUiSkillIcon, ClassicUiError> {
    let subject = format!("ui.json.skillIcons.skills.{}", id.manifest_key());
    let value = skills_obj
        .get(id.manifest_key())
        .ok_or_else(|| ClassicUiError::MissingField {
            subject: "ui.json.skillIcons.skills".to_string(),
            field: id.manifest_key().to_string(),
        })?;
    let obj = require_object(value, &subject)?;
    let sheet_key = required_string(obj, &subject, "sheet")?;
    expect_declaration(&format!("{subject}.sheet"), id.sheet_key(), sheet_key)?;
    if sheet.asset() != id.sheet_asset() {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.sheetAsset"),
            expected: format!("{:?}", id.sheet_asset()),
            actual: format!("{:?}", sheet.asset()),
        });
    }
    let frame = required_u32(obj, &subject, "frame")?;
    if frame >= sheet.count() {
        return Err(ClassicUiError::SkillFrameOutOfBounds {
            icon: id,
            frame,
            count: sheet.count(),
        });
    }
    if frame != id.expected_frame() {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.frame"),
            expected: id.expected_frame().to_string(),
            actual: frame.to_string(),
        });
    }
    let page = required_u32(obj, &subject, "page")?;
    let row = required_u32(obj, &subject, "row")?;
    let column = required_u32(obj, &subject, "column")?;

    let cell_x = (frame % sheet.columns())
        .checked_mul(sheet.icon_size())
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "skill icon x",
        })?;
    let cell_y = (frame / sheet.columns())
        .checked_mul(sheet.icon_size())
        .ok_or(ClassicUiError::ArithmeticOverflow {
            context: "skill icon y",
        })?;
    let source = URect::new(cell_x, cell_y, sheet.icon_size(), sheet.icon_size());
    if !source.is_within(sheet.asset().expected_size()) {
        return Err(ClassicUiError::SkillIconOutOfBounds {
            icon: id,
            rect: source,
            page: sheet.asset().expected_size(),
        });
    }
    let expected = id.expected_source_rect();
    if source != expected {
        return Err(ClassicUiError::DeclarationMismatch {
            field: format!("{subject}.sourceRect"),
            expected: describe_rect(expected),
            actual: describe_rect(source),
        });
    }
    Ok(ClassicUiSkillIcon {
        id,
        sheet: *sheet,
        frame,
        source,
        page,
        row,
        column,
    })
}

fn parse_text_colors(value: &Value) -> Result<BTreeMap<String, ClassicUiRgba>, ClassicUiError> {
    let subject = "ui.json.textColors";
    let obj = require_object(value, subject)?;
    if obj.len() > MAX_CLASSIC_UI_TEXT_COLORS {
        return Err(ClassicUiError::Asset(ClassicAssetError::LimitExceeded {
            subject: subject.to_string(),
            limit: MAX_CLASSIC_UI_TEXT_COLORS as u64,
            actual: obj.len() as u64,
        }));
    }
    let mut out = BTreeMap::new();
    for (name, entry) in obj {
        if name.is_empty() {
            return Err(invalid_field(subject, "textColors", "color name is empty"));
        }
        if name.len() > MAX_CLASSIC_UI_COLOR_NAME_BYTES {
            return Err(invalid_field(
                subject,
                name,
                format!(
                    "color name length {} exceeds {}",
                    name.len(),
                    MAX_CLASSIC_UI_COLOR_NAME_BYTES
                ),
            ));
        }
        let color = parse_color(entry, subject, name)?;
        out.insert(name.clone(), color);
    }
    Ok(out)
}

fn parse_color(value: &Value, subject: &str, name: &str) -> Result<ClassicUiRgba, ClassicUiError> {
    let Some(array) = value.as_array() else {
        return Err(invalid_field(
            subject,
            name,
            format!(
                "expected RGB or RGBA array of 1-byte channels, found {}",
                value_kind(value)
            ),
        ));
    };
    if array.len() != 3 && array.len() != 4 {
        return Err(invalid_field(
            subject,
            name,
            format!(
                "expected 3 (RGB) or 4 (RGBA) one-byte channels, found {} entries",
                array.len()
            ),
        ));
    }
    let mut channels = [0u8; 4];
    channels[3] = 255;
    for (index, entry) in array.iter().enumerate() {
        let channel = channel_byte(entry).ok_or_else(|| {
            invalid_field(
                subject,
                name,
                format!(
                    "channel {index} must be an integer in 0..=255, found {}",
                    value_kind(entry)
                ),
            )
        })?;
        channels[index] = channel;
    }
    Ok(ClassicUiRgba::new(
        channels[0],
        channels[1],
        channels[2],
        channels[3],
    ))
}

fn channel_byte(value: &Value) -> Option<u8> {
    let number = value.as_number()?;
    let raw = number.as_u64()?;
    u8::try_from(raw).ok()
}

fn required_field<'a>(
    obj: &'a serde_json::Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<&'a Value, ClassicUiError> {
    obj.get(field).ok_or_else(|| ClassicUiError::MissingField {
        subject: subject.to_string(),
        field: field.to_string(),
    })
}

fn required_string<'a>(
    obj: &'a serde_json::Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<&'a str, ClassicUiError> {
    let value = required_field(obj, subject, field)?;
    value.as_str().ok_or_else(|| {
        invalid_field(
            subject,
            field,
            format!("expected string, found {}", value_kind(value)),
        )
    })
}

fn required_u32(
    obj: &serde_json::Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<u32, ClassicUiError> {
    let value = required_field(obj, subject, field)?;
    parse_u32_value(value, subject, field)
}

fn required_i32(
    obj: &serde_json::Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<i32, ClassicUiError> {
    let value = required_field(obj, subject, field)?;
    let Some(number) = value.as_number() else {
        return Err(invalid_field(
            subject,
            field,
            format!("expected finite integer, found {}", value_kind(value)),
        ));
    };
    let Some(raw) = number.as_i64() else {
        return Err(invalid_field(
            subject,
            field,
            "expected integer in i32 range".to_string(),
        ));
    };
    i32::try_from(raw)
        .map_err(|_| invalid_field(subject, field, format!("integer {raw} does not fit i32")))
}

fn parse_u32_value(value: &Value, subject: &str, field: &str) -> Result<u32, ClassicUiError> {
    let Some(number) = value.as_number() else {
        return Err(invalid_field(
            subject,
            field,
            format!(
                "expected non-negative integer in u32 range, found {}",
                value_kind(value)
            ),
        ));
    };
    let Some(raw) = number.as_u64() else {
        return Err(invalid_field(
            subject,
            field,
            "expected non-negative integer in u32 range".to_string(),
        ));
    };
    u32::try_from(raw)
        .map_err(|_| invalid_field(subject, field, format!("integer {raw} does not fit u32")))
}

fn require_object<'a>(
    value: &'a Value,
    subject: &str,
) -> Result<&'a serde_json::Map<String, Value>, ClassicUiError> {
    value
        .as_object()
        .ok_or_else(|| ClassicUiError::NotAnObject {
            subject: subject.to_string(),
        })
}

fn expect_string_field(
    obj: &serde_json::Map<String, Value>,
    subject: &str,
    field: &str,
    expected: &str,
) -> Result<(), ClassicUiError> {
    let actual = required_string(obj, subject, field)?;
    expect_declaration(field, expected, actual)
}

fn expect_declaration(field: &str, expected: &str, actual: &str) -> Result<(), ClassicUiError> {
    if actual == expected {
        Ok(())
    } else {
        Err(ClassicUiError::DeclarationMismatch {
            field: field.to_string(),
            expected: expected.to_string(),
            actual: actual.to_string(),
        })
    }
}

fn invalid_field(subject: &str, field: &str, reason: impl Into<String>) -> ClassicUiError {
    ClassicUiError::InvalidField {
        subject: subject.to_string(),
        field: field.to_string(),
        reason: reason.into(),
    }
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn describe_rect(rect: URect) -> String {
    format!("{}x{}+{},{}", rect.width, rect.height, rect.x, rect.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_font(kind: ClassicUiFontKind) -> ClassicUiFont {
        let (cell_width, cell_height, expected) = match kind {
            ClassicUiFontKind::Font8 => (15, 14, ClassicUiAssetId::Font8.expected_size()),
            ClassicUiFontKind::Font16 => (14, 16, ClassicUiAssetId::Font16.expected_size()),
            ClassicUiFontKind::Font42 => (39, 41, ClassicUiAssetId::Font42.expected_size()),
        };
        assert_eq!(cell_width * CLASSIC_UI_GLYPH_COLUMNS, expected.width);
        assert_eq!(cell_height * CLASSIC_UI_GLYPH_ROWS, expected.height);
        let mut advance = [5i32; CLASSIC_UI_GLYPH_COUNT];
        let (space, a, b, zero, eight, colon, slash) = match kind {
            ClassicUiFontKind::Font8 => (4, 8, 8, 7, 7, 4, 4),
            ClassicUiFontKind::Font16 => (8, 12, 7, 12, 7, 5, 9),
            ClassicUiFontKind::Font42 => (21, 30, 20, 29, 19, 10, 21),
        };
        advance[usize::from(b' ')] = space;
        advance[usize::from(b'A')] = a;
        advance[usize::from(b'B')] = b;
        advance[usize::from(b'0')] = zero;
        advance[usize::from(b'8')] = eight;
        advance[usize::from(b':')] = colon;
        advance[usize::from(b'/')] = slash;
        let peak = match kind {
            ClassicUiFontKind::Font8 | ClassicUiFontKind::Font16 => 196,
            ClassicUiFontKind::Font42 => 244,
        };
        ClassicUiFont {
            kind,
            cell_width,
            cell_height,
            top: 0,
            height: cell_height,
            peak,
            advance,
        }
    }

    #[test]
    fn bounded_asset_table_matches_pinned_subset_shape() {
        assert_eq!(CLASSIC_UI_SOURCE_FILE_COUNT, 11);
        assert_eq!(ClassicUiAssetId::ALL.len(), 10);
        assert_eq!(UI_MANIFEST_BYTES, 62_410);
        assert_eq!(UI_MANIFEST_SHA256.len(), 64);
        let mut bytes = UI_MANIFEST_BYTES;
        for id in ClassicUiAssetId::ALL {
            assert!(id.path().starts_with("ui/"));
            assert!(id.rel_path().is_ok());
            let size = id.expected_size();
            assert!(size.area().unwrap() <= CLASSIC_UI_MAX_PAGE_PIXELS);
            bytes += id.expected_source_bytes();
        }
        assert_eq!(bytes, CLASSIC_UI_TOTAL_SOURCE_BYTES);
        assert_eq!(CLASSIC_UI_TOTAL_SOURCE_BYTES, 190_542);
        assert_eq!(ClassicUiAssetId::ControlPanel.path(), "ui/ctrlpnl.png");
        assert_eq!(
            ClassicUiAssetId::Font42.expected_size(),
            PixelSize::new(624, 656)
        );
    }

    #[test]
    fn source_layout_coordinates_match_validated_evidence() {
        assert_eq!(ClassicUiLayout::LOGICAL_SIZE, PixelSize::new(800, 600));
        assert_eq!(ClassicUiLayout::CONTROL_PANEL_ORIGIN, (0, 496));
        assert_eq!(
            ClassicUiLayout::CONTROL_PANEL_RECT,
            URect::new(0, 496, 800, 104)
        );
        assert_eq!(ClassicUiLayout::LIFE_FILL_RECT, URect::new(30, 507, 80, 80));
        assert_eq!(
            ClassicUiLayout::LIFE_GLASS_RECT,
            URect::new(28, 507, 82, 88)
        );
        assert_eq!(
            ClassicUiLayout::MANA_FILL_RECT,
            URect::new(690, 508, 80, 80)
        );
        assert_eq!(
            ClassicUiLayout::MANA_GLASS_RECT,
            URect::new(691, 504, 82, 88)
        );
        assert_eq!(ClassicUiLayout::XP_BAR_RECT, URect::new(256, 560, 120, 4));
        assert_eq!(
            ClassicUiLayout::SKILL_LEFT_BUTTON_RECT,
            URect::new(117, 552, 48, 48)
        );
        assert_eq!(
            ClassicUiLayout::SKILL_RIGHT_BUTTON_RECT,
            URect::new(635, 552, 48, 48)
        );
        assert_eq!(ClassicUiLayout::RUN_INFO_TOP_INSET, 8);
        assert_eq!(ClassicUiLayout::RUN_INFO_RIGHT_INSET, 8);
        assert_eq!(ClassicUiLayout::KILLS_FONT, ClassicUiFontKind::Font8);
        assert_eq!(ClassicUiLayout::OPENING_MODAL_X, 16);
        assert_eq!(ClassicUiLayout::OPENING_MODAL_Y, 14);
        assert_eq!(ClassicUiLayout::OPENING_MODAL_WIDTH, 372);
        assert_eq!(ClassicUiLayout::OPENING_MODAL_MAX_HEIGHT, 478);
        assert_eq!(ClassicUiLayout::TEXT_SHADOW_OFFSET_X, 1);
        assert_eq!(ClassicUiLayout::TEXT_SHADOW_OFFSET_Y, 1);
    }

    #[test]
    fn bottom_fill_rect_uses_integer_clamping_and_bottom_anchor() {
        let half =
            ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::LIFE_FILL_RECT, 1, 2).unwrap();
        assert_eq!(half, URect::new(30, 547, 80, 40));
        let full =
            ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::MANA_FILL_RECT, 35, 35).unwrap();
        assert_eq!(full, ClassicUiLayout::MANA_FILL_RECT);
        let clamped =
            ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::MANA_FILL_RECT, 100, 35).unwrap();
        assert_eq!(clamped, ClassicUiLayout::MANA_FILL_RECT);
        let empty =
            ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::LIFE_FILL_RECT, 0, 80).unwrap();
        assert_eq!(empty, URect::new(30, 587, 80, 0));
        assert!(matches!(
            ClassicUiLayout::bottom_fill_rect(ClassicUiLayout::LIFE_FILL_RECT, 1, 0),
            Err(ClassicUiError::InvalidFillCapacity { max: 0 })
        ));
        let overflow_base = URect::new(0, u32::MAX - 1, 1, 10);
        assert!(matches!(
            ClassicUiLayout::bottom_fill_rect(overflow_base, 1, 2),
            Err(ClassicUiError::ArithmeticOverflow { .. })
        ));
    }

    #[test]
    fn font_grid_rects_advances_and_source_vectors_are_exact() {
        for kind in ClassicUiFontKind::ALL {
            let font = synthetic_font(kind);
            let (a_rect, zero_rect, colon_rect) = match kind {
                ClassicUiFontKind::Font8 => (
                    URect::new(15, 56, 15, 14),
                    URect::new(0, 42, 15, 14),
                    URect::new(150, 42, 15, 14),
                ),
                ClassicUiFontKind::Font16 => (
                    URect::new(14, 64, 14, 16),
                    URect::new(0, 48, 14, 16),
                    URect::new(140, 48, 14, 16),
                ),
                ClassicUiFontKind::Font42 => (
                    URect::new(39, 164, 39, 41),
                    URect::new(0, 123, 39, 41),
                    URect::new(390, 123, 39, 41),
                ),
            };
            assert_eq!(font.glyph_rect(b'A'), a_rect);
            assert_eq!(font.glyph_rect(b'0'), zero_rect);
            assert_eq!(font.glyph_rect(b':'), colon_rect);
            assert_eq!(font.glyph(b'A').unwrap().source, a_rect);
            assert_eq!(font.glyph(b'A').unwrap().advance, font.advance(b'A'));
            for code in 0..=255u8 {
                let rect = font.glyph_rect(code);
                assert!(rect.is_within(kind.asset().expected_size()));
                assert_eq!(rect.width, font.cell_width());
                assert_eq!(rect.height, font.height());
            }
            for text in ["A B", "A:0", "A"] {
                let layout = font.layout_ascii(text).unwrap();
                let mut pen = 0i32;
                assert_eq!(layout.placements.len(), text.len());
                for (placed, character) in layout.placements.iter().zip(text.bytes()) {
                    assert_eq!(placed.code, character);
                    assert_eq!(placed.pen_x, pen);
                    assert_eq!(placed.advance, font.advance(character));
                    assert_eq!(placed.source, font.glyph_rect(character));
                    pen = pen.checked_add(placed.advance).unwrap();
                }
                assert_eq!(layout.total_advance, pen);
            }
        }
        let font8 = synthetic_font(ClassicUiFontKind::Font8);
        let layout = font8.layout_ascii("A B").unwrap();
        assert_eq!(
            layout
                .placements
                .iter()
                .map(|placed| (placed.code, placed.pen_x, placed.advance))
                .collect::<Vec<_>>(),
            vec![(b'A', 0, 8), (b' ', 8, 4), (b'B', 12, 8)]
        );
        assert_eq!(layout.total_advance, 20);
        let font42 = synthetic_font(ClassicUiFontKind::Font42);
        assert_eq!(font42.glyph(b'A').unwrap().advance, 30);
        assert_eq!(font42.glyph_rect(b'A'), URect::new(39, 164, 39, 41));
    }

    #[test]
    fn font_layout_preserves_negative_advances_and_rejects_bad_inputs() {
        let mut font = synthetic_font(ClassicUiFontKind::Font8);
        font.advance[usize::from(b'A')] = -2;
        let layout = font.layout_ascii("AB").unwrap();
        assert_eq!(layout.placements[0].pen_x, 0);
        assert_eq!(layout.placements[0].advance, -2);
        assert_eq!(layout.placements[1].pen_x, -2);
        assert_eq!(layout.total_advance, 6);

        font.advance[usize::from(b'B')] = 0;
        assert!(matches!(
            font.glyph(b'B'),
            Err(ClassicUiError::MissingGlyph {
                font: ClassicUiFontKind::Font8,
                code: b'B'
            })
        ));
        assert!(matches!(
            font.layout_ascii("B"),
            Err(ClassicUiError::MissingGlyph { .. })
        ));

        let mut overflow = synthetic_font(ClassicUiFontKind::Font8);
        overflow.advance[usize::from(b'A')] = i32::MAX;
        overflow.advance[usize::from(b'B')] = 1;
        assert!(matches!(
            overflow.layout_ascii("AB"),
            Err(ClassicUiError::TextAdvanceOverflow {
                font: ClassicUiFontKind::Font8
            })
        ));

        let normal = synthetic_font(ClassicUiFontKind::Font8);
        assert!(matches!(
            normal.layout_ascii("A\nB"),
            Err(ClassicUiError::UnsupportedTextCharacter { .. })
        ));
        assert!(matches!(
            normal.layout_ascii("é"),
            Err(ClassicUiError::UnsupportedTextCharacter { .. })
        ));
        assert!(matches!(
            normal.layout_ascii(&"A".repeat(MAX_CLASSIC_UI_TEXT_BYTES + 1)),
            Err(ClassicUiError::TextTooLong { .. })
        ));
        assert!(normal.layout_ascii("").unwrap().placements.is_empty());
    }

    #[test]
    fn skill_icon_frame_rects_match_source_frames() {
        assert_eq!(
            ClassicUiSkillIconId::GenericAttack.expected_source_rect(),
            URect::new(96, 0, 48, 48)
        );
        assert_eq!(
            ClassicUiSkillIconId::FireBolt.expected_source_rect(),
            URect::new(0, 0, 48, 48)
        );
        assert_eq!(
            ClassicUiSkillIconId::ChargedBolt.expected_source_rect(),
            URect::new(192, 0, 48, 48)
        );
        assert_eq!(
            ClassicUiSkillIconId::IceBolt.expected_source_rect(),
            URect::new(288, 0, 48, 48)
        );
    }
}
