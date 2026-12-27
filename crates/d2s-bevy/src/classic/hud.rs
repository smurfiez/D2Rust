//! Bounded, renderer-local Classic native HUD presentation foundation.
//!
//! This module is the **presentation-only** side of the first Classic HUD
//! slice. It consumes already-accepted, read-only presentation data and real
//! decoded Classic UI pages from [`d2s_classic_assets::ui`]; it never reads a
//! simulation, steps a controller, reads a wall clock, advances an
//! authoritative cooldown, mutates a save or emits input commands.
//!
//! # Source evidence and exact scope
//!
//! The bounded slice is drawn from the eleven-file Classic UI subset loaded by
//! [`d2s_classic_assets::ui::ClassicUiAssets`] (`ui.json` plus control panel,
//! life/mana fill and glass pages, the Sorceress + generic skill icon sheets
//! and `font8`/`font16`/`font42`). All logical coordinates and text shadow
//! offsets come from [`ClassicUiLayout`] constants; the remaining constants
//! below cite the pinned source CSS/JS rules they preserve:
//!
//! * control panel `800x104` at `(0, 496)`, life fill `(30, 507, 80, 80)`,
//!   life glass `(28, 507, 82, 88)`, mana fill `(690, 508, 80, 80)`, mana
//!   glass `(691, 504, 82, 88)`, XP bar `(256, 560, 120, 4)` and the 48x48
//!   left/right skill buttons `(117, 552)` / `(635, 552)`:
//!   `#ctrlpnl`, `#d2-life`, `#life-glass`, `#d2-mana`, `#mana-glass`,
//!   `#d2-xp`, `#ctrlpnl .skill-button`.
//! * globe labels are `font16` white with the `(+1, +1)` black shadow pass at
//!   top `482` with left/right inset `12` (`Life: {shown} / {shown}` and
//!   `Mana: {current} / {max}`):
//!   `#ctrlpnl .globe-label`, `#life-label{left:12px}`, `#mana-label{right:12px}`,
//!   `runRows`/`update` and `itemArt_ph`/`itemArt_vh`.
//! * kills is a right-aligned `font8` white row with the same shadow at the
//!   top/right `8` run-info anchor (`"{kills} kills"`):
//!   `.d2ui #run-info{top:8px;right:8px}`, `#kills`, `runRows`.
//! * the right skill button shows the selected opening bolt icon, the left
//!   button always shows the real generic `Attack` icon; before any opening
//!   card is picked both show `Attack` (`setSkillButton`, `updateLoadout`).
//!   The cooldown shutter is a top-anchored `#0000008c` rectangle whose height
//!   is the exact rational `max(0, remaining_units) / recharge_units` of the
//!   48 px button (the source updates `height = clamp(0..1) * 100%` from the
//!   source cooldown ratio, never from a rounded ceiling tick count):
//!   `.skill-button .shutter{background:#0000008c;position:absolute;top:0;...}`,
//!   `fn1052`/`fn1055` and `loadout` (`Math.max(0, cooldown) / total`).
//! * the opening first-pick overlay is a full-screen `#0000004d` dim with the
//!   `.choose` column at `(16, 14)` width `372` max-height `478`: the
//!   `font42` heading `"Level Up"` (source colour pixels preserved, `(+1, +1)`
//!   black shadow), then `.d2-choice` rows with `#000000c7` background,
//!   `3px`/`8px` padding, the `8px` flex-row item gap (`key`, icon, lines),
//!   a `10px` key column showing `1`/`2`/`3` in `font16` `gold`, the real 48x48
//!   skill icon, and centered `font16` lines: the exact full opening skill name
//!   in `magic` (`textColors.blue` = `#6969ff`) and the source level-1 brief
//!   `"New skill"` in white. `.d2ui #level-up{background:#0000004d}`,
//!   `.d2ui #level-up .choose`, `#choices`, `.d2-choice`,
//!   `.d2ui #level-up .d2-choice{padding:3px 8px}`, `.d2-choice .key`,
//!   `.d2-choice .lines`, `fn887`/`fn294`/`fn295`, `levelUp`.
//!
//! The opening-card description is an opaque `UiTextIdView` semantic ID in
//! the accepted view. This module preserves that ID in the prepared card but
//! deliberately draws no description/synergy/tree/hint/action text: those
//! strings, build slot counts and state-changing buttons are not available
//! bounded presentation facts here. Text is emitted as real per-glyph
//! `Sprite` crops over the shared source page image, using exact
//! `layout_ascii` cells/advances, the `ui.json.textColors` tint and a separate
//! `(+1, +1)` black shadow pass. Source page RGBA bytes (including alpha) are
//! preserved verbatim by the single shared page image; `peak` remains present
//! on [`d2s_classic_assets::ui::ClassicUiFont`] for a later exact glyph
//! shader and is not baked into the source page pixels.
//!
//! The bounded baseline is the fixed `800x600` logical viewport of the shared
//! Classic scene camera. Window resize and portrait scaling are explicitly
//! unsupported in this bounded slice and are not approximated here.
//!
//! # Trust boundary (what this module does and does not validate)
//!
//! `d2s-bevy` does not depend on `d2s-host` (see `docs/OWNERSHIP.md`), so this
//! module cannot accept [`d2s_host::NormalCombatStatus`] directly. The parent
//! adapter must copy the already-validated host getters into the explicit
//! read-only DTOs below:
//!
//! * `ClassicHudLife` from `NormalLifeStatus::{current_half, max_half}`;
//! * `ClassicHudMana` from `NormalManaStatus::{current, max}` (always the
//!   validated full-globe display meaning, never fabricated `0/false`);
//! * `ClassicHudProgress` from `NormalProgressStatus::{level, total_xp,
//!   xp_into_level, pending_level_ups}`;
//! * `ClassicHudSkillStatus` / `ClassicHudCooldown` from
//!   `NormalSkillStatus::{NotLearned, Known}` and
//!   `NormalCooldownStatus::{remaining_units, recharge_units, ready}`;
//! * `kills` from `NormalCombatStatus::kills`;
//! * `ClassicHudOpeningOffer` from `NormalOpeningOfferFacts` /
//!   `NormalOpeningChoice::{index, skill, level}`;
//! * `ui: UiSnapshotView` from the accepted semantic presentation view and
//!   `meta` from the accepted frame header snapshot/tick plus its UI revision.
//!
//! The DTO constructors reject internally inconsistent values (non-full mana,
//! invalid half health, ready flag disagreeing with `remaining <= 0`, cooldown
//! outside `[.., recharge]`, progress exceeding its total, etc.) and never
//! clamp or replace them. They still trust that the caller copied validated
//! host values; they cannot prove provenance and are not an authority
//! validator. No `Default` exists for status/life/mana/progress/cooldown DTOs.
//!
//! # Fail-closed presentation states
//!
//! Supported screens are the in-run `Hud` (playing), a canonical Sorceress
//! `OpeningFirstPick` first-hand `LevelUp` overlay, and `Pause` / explicit
//! empty `None` as **empty** HUD states (the pause menu, menus, death screen,
//! non-opening level-up offers and every unsupported semantic screen clear
//! the HUD and fail typed where not modelled). Invalid status, inconsistent
//! `HudUiView` fields, non-canonical/reordered/duplicated opening hands,
//! unknown skills, missing palette names, out-of-bounds crops and stale frame
//! identities are typed errors that remove any previous HUD entities before
//! returning; an already-installed page cache is kept for recovery, and
//! [`reset_classic_hud`] releases every image/mesh/material asset so no
//! orphan assets remain.
//!
//! # Bevy presentation and coordinate contract
//!
//! * Exactly one `Assets<Image>` per Classic UI source page is registered
//!   through the shared [`image_from_rgba8`] profile (`Rgba8UnormSrgb`,
//!   `ImageSampler::nearest()`, source RGBA bytes preserved verbatim). Crops
//!   are `Sprite::rect` sub-rectangles in image-down source pixels; no per
//!   glyph image copies, no additive projectile material, no hardcoded PNG
//!   bytes.
//! * Logical `800x600` screen coordinates are image-down (`x` right, `y`
//!   down). [`classic_hud_local_translation`] converts a logical sprite
//!   rectangle to the isolated HUD root's Y-up Bevy local translation
//!   (`x - 400`, `300 - y`, `z`); [`classic_hud_world_translation`] adds the
//!   front-end supplied camera/overlay anchor `(camera_x, camera_y, 0)`.
//!   The root and every child carry an explicit `Transform` and matching
//!   `GlobalTransform` immediately on spawn, so no deferred hierarchy frame
//!   or default `GlobalTransform` warning occurs. HUD entities carry the
//!   renderer-local [`ClassicHudMarker`] and never actor/projection
//!   components; no `Camera2d` is created here. The plugin only reads the
//!   single existing `Camera2d` transform when exactly one exists, otherwise
//!   the explicit [`ClassicHudOverlayAnchor`] resource is used.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::math::Rect;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::sprite::SpriteAlphaMode;
use bevy::sprite_render::{AlphaMode2d, ColorMaterial, MeshMaterial2d};
use d2s_classic_assets::ui::normal_card_assets::NormalCardAssets;
use d2s_classic_assets::ui::{
    CLASSIC_UI_SKILL_ICON_SIZE, ClassicUiAssetId, ClassicUiAssets, ClassicUiError,
    ClassicUiFontKind, ClassicUiLayout, ClassicUiRgba, ClassicUiSkillIconId,
};
use d2s_classic_assets::{PixelSize, URect, to_hex};

use d2s_client_api::normal_offer::NormalOfferFrame;

use crate::classic::normal_offer::{
    NormalOfferPreparationError, PreparedNormalOffer, prepare_normal_offer,
};
use crate::classic::normal_offer_ui::{
    NormalOfferScreenRect, NormalOfferSharedFontPages, NormalOfferUiError, despawn_normal_offer_ui,
    release_normal_offer_ui_images, spawn_normal_offer_ui_with_font_pages_and_anchor,
};
use crate::classic::scene::image_from_rgba8;
use crate::presentation::view::{
    CardOfferView, HudUiView, NormalOfferView, SnapshotId, Tick, UiScreenClass,
    UiScreenSemanticView, UiScreenView, UiSnapshotView, UiTextIdView, VisualIdView,
};

/// Maximum number of paint items accepted for one prepared HUD frame.
///
/// A full bounded frame is roughly: 1 panel + 2 fills + 2 glasses + 2 icons +
/// 1 shutter + 1 XP gradient + three card backgrounds/icons + bounded glyph
/// runs (two font8/font16 globe labels, kills row, `Level Up` heading, three
/// card key/title/brief lines, each at most 64 glyphs with an optional shadow
/// pass). Exceeding this bound is a typed error rather than an unbounded
/// allocation.
pub const MAX_CLASSIC_HUD_PAINT_ITEMS: usize = 512;

/// Maximum number of text runs accepted for one prepared HUD frame.
pub const MAX_CLASSIC_HUD_TEXT_RUNS: usize = 32;

/// Maximum number of pending accepted frames buffered by [`ClassicHudInbox`].
pub const MAX_CLASSIC_HUD_PENDING_FRAMES: usize = 8;

/// Maximum number of opening cards accepted in the canonical first hand.
pub const CLASSIC_HUD_OPENING_CARD_COUNT: usize = 3;

/// Renderer-local HUD base depth.
///
/// Existing Classic actors are bounded around `ACTOR_Z_BASE=0` with a
/// `±50` depth delta (`MAX_ACTOR_DEPTH_DELTA`) and the floor is `-100`; the
/// single existing camera has near/far `-1000/1000`. The HUD base `500.0`
/// plus at most `512 * 0.001 = 0.512` stays strictly above every actor/floor
/// sprite and inside the camera clip volume without touching those systems.
pub const CLASSIC_HUD_Z_BASE: f32 = 500.0;

/// Depth increment per prepared paint item (deterministic draw order).
pub const CLASSIC_HUD_Z_STEP: f32 = 0.001;

/// `#0000004d`: `.d2ui #level-up{background:#0000004d}`.
pub const CLASSIC_HUD_OVERLAY_DIM_RGBA: ClassicUiRgba = ClassicUiRgba::new(0, 0, 0, 0x4d);

/// `#000000c7`: `.d2-choice` / `.d2ui .choice` background.
pub const CLASSIC_HUD_CARD_BACKGROUND_RGBA: ClassicUiRgba = ClassicUiRgba::new(0, 0, 0, 0xc7);

/// `.d2-choice` border-box 1px transparent border (`border:1px solid #0000`).
pub const CLASSIC_HUD_CARD_BORDER_WIDTH: u32 = 1;

/// `.d2ui #level-up .d2-choice{padding:3px 8px}` horizontal padding.
pub const CLASSIC_HUD_CARD_PADDING_X: u32 = 8;

/// `.d2ui #level-up .d2-choice{padding:3px 8px}` vertical padding.
pub const CLASSIC_HUD_CARD_PADDING_Y: u32 = 3;

/// `.d2-choice{...gap:8px;...}` flex-row gap between key, icon and lines.
pub const CLASSIC_HUD_CARD_ITEM_GAP: u32 = 8;

/// `.d2ui #choices{...gap:4px;...}` vertical gap between choice rows.
pub const CLASSIC_HUD_CARD_VERTICAL_GAP: u32 = 4;

/// `.d2ui #level-up .choose{...gap:4px;...}` vertical gap after the heading.
pub const CLASSIC_HUD_MODAL_ITEM_GAP: u32 = 4;

/// `.d2-choice .key{flex:none;width:10px}`.
pub const CLASSIC_HUD_CARD_KEY_WIDTH: u32 = 10;

/// `.d2-choice .lines{...gap:2px;...}` gap between title and brief lines.
pub const CLASSIC_HUD_CARD_LINES_GAP: u32 = 2;

/// `.skill-button .shutter{background:#0000008c;...}`.
pub const CLASSIC_HUD_SHUTTER_RGBA: ClassicUiRgba = ClassicUiRgba::new(0, 0, 0, 0x8c);

/// `#d2-xp .fill{background:linear-gradient(#e0d090,#8c7434)}` top stop.
pub const CLASSIC_HUD_XP_FILL_TOP_RGBA: ClassicUiRgba = ClassicUiRgba::new(0xe0, 0xd0, 0x90, 0xff);

/// `#d2-xp .fill{background:linear-gradient(#e0d090,#8c7434)}` bottom stop.
pub const CLASSIC_HUD_XP_FILL_BOTTOM_RGBA: ClassicUiRgba =
    ClassicUiRgba::new(0x8c, 0x74, 0x34, 0xff);

/// Source opening-card heading text (`<h2>Level Up</h2>` in the overlay).
pub const CLASSIC_HUD_OPENING_HEADING: &str = "Level Up";

/// Source level-1 opening-card brief text (`v4112.level === 1 ? "New skill"`).
pub const CLASSIC_HUD_OPENING_NEW_SKILL_BRIEF: &str = "New skill";

/// `ui.json.textColors` key for normal white text.
pub const CLASSIC_HUD_TEXT_WHITE: &str = "white";

/// `ui.json.textColors` key for `gold` key labels (`[199,179,119]`).
pub const CLASSIC_HUD_TEXT_GOLD: &str = "gold";

/// `ui.json.textColors` key for magic text (`blue` = `[105,105,255]` =
/// `#6969ff`, the source `--magic` colour).
pub const CLASSIC_HUD_TEXT_MAGIC: &str = "blue";

/// Source text shadow colour (`draw(..., color)` with `[0,0,0]` in
/// `BitmapFont.canvas`), preserved literally as black.
pub const CLASSIC_HUD_SHADOW_RGBA: ClassicUiRgba = ClassicUiRgba::new(0, 0, 0, 0xff);

/// Version of the renderer-local HUD presentation contract.
pub const CLASSIC_HUD_VIEW_VERSION: u16 = 1;

// ---------------------------------------------------------------------------
// Typed errors
// ---------------------------------------------------------------------------

/// Typed failure boundary for the bounded Classic HUD foundation.
///
/// Every variant is explicit and fail-closed: invalid inputs never produce a
/// partial HUD, guessed value, zero placeholder, silent clamp or stale entity.
#[derive(Debug)]
pub enum ClassicHudError {
    /// A required bounded frame identity is malformed (for example seq 0).
    InvalidFrameMeta {
        reason: &'static str,
    },
    /// A `UiSnapshotView` present screen id has no canonical class.
    UnknownUiScreenId {
        screen_id: u32,
    },
    /// A present opaque screen lacks semantic payload (or a non-empty opaque
    /// screen was supplied without semantic data).
    UnsupportedOpaqueUiScreen {
        screen_id: u32,
    },
    /// The semantic screen class disagrees with `UiSnapshotView::screen`.
    UiScreenMismatch {
        semantic: UiScreenClass,
    },
    /// Frame meta UI revision disagrees with the accepted UI snapshot revision.
    UiRevisionMismatch {
        meta: u64,
        ui: u64,
    },
    /// A modelled screen was supplied with an opening-offer fact that cannot
    /// belong to it.
    OpeningOfferMismatch {
        screen: &'static str,
        offer: &'static str,
    },
    /// The paired facts say the explicit unsupported non-opening level-up
    /// offer is displayed. It is never mapped to the opening hand.
    UnsupportedNonOpeningLevelUp,
    /// A screen class outside the bounded HUD/opening scope (`MainMenu`,
    /// `Death`, ... ) was presented.
    UnsupportedScreen {
        screen: &'static str,
    },
    /// The paired opening hand does not contain exactly the three canonical
    /// Sorceress first-hand cards in order.
    OpeningHandLength {
        found: usize,
        expected: usize,
    },
    OpeningChoiceIndex {
        position: usize,
        index: u8,
    },
    OpeningChoiceSkill {
        position: usize,
        expected: &'static str,
        found: &'static str,
    },
    OpeningChoiceLevel {
        position: usize,
        level: u8,
    },
    /// The accepted semantic `LevelUpUi` offers disagree with the paired
    /// canonical opening choices (count, visual id, variant, title id or
    /// description id).
    OpeningOffersLength {
        found: usize,
        expected: usize,
    },
    OpeningViewMismatch {
        card: usize,
        field: &'static str,
    },
    /// Canonical first-hand facts are paired with status that contradicts an
    /// unlearned opening state.
    InconsistentOpeningHand {
        reason: &'static str,
    },
    /// A HUD playing screen carried a pending level-up (the host would be on
    /// a level-up offer screen).
    PendingLevelUpOnHud {
        pending: u32,
    },
    /// `HudUiView` disagrees with the already-validated typed host status.
    HudViewMismatch {
        field: &'static str,
    },
    /// The bounded Normal slice requires a positive evidenced experience
    /// threshold; a zero/unavailable threshold is not replaced with zero.
    UnsupportedExperienceToNext {
        value: u64,
    },
    /// Half health is outside the validated host domain (`max_half >= 2`,
    /// `current_half <= max_half`, positive displayed maximum).
    InvalidLife {
        current_half: u32,
        max_half: u32,
        reason: &'static str,
    },
    /// Mana is outside the validated full-globe display status.
    InvalidMana {
        current: u32,
        max: u32,
        reason: &'static str,
    },
    /// The validated host mana display is only supported while the ordinary
    /// globe is full (`current == max`). Never replaced with zero/false.
    ManaNotFull {
        current: u32,
        max: u32,
    },
    /// Progress values contradict the bounded host invariants.
    InvalidProgress {
        level: u32,
        total_xp: u64,
        xp_into_level: u64,
        pending_level_ups: u32,
    },
    /// A cooldown recharge base must be a bounded positive unit count.
    InvalidRecharge {
        recharge_units: i64,
    },
    /// A cooldown remaining value lies outside the bounded unit domain.
    InvalidCooldown {
        remaining_units: i64,
        recharge_units: i64,
        reason: &'static str,
    },
    /// The explicit host `ready` flag contradicts `remaining_units <= 0`.
    InconsistentReadyFlag {
        remaining_units: i64,
        ready: bool,
    },
    /// A palette name required by the layout is absent from
    /// `ui.json.textColors`; no hardcoded colour fallback exists.
    MissingTextColor {
        name: String,
    },
    /// Classic bitmap-font layout failed (missing glyph, unsupported
    /// character, bounded length or advance overflow).
    TextLayout(ClassicUiError),
    /// A Classic UI metadata/helper failure mapped from the approved loader.
    UiError(ClassicUiError),
    /// A crop rectangle leaves its source page (or has a zero dimension).
    CropOutOfBounds {
        asset: ClassicUiAssetId,
        rect: URect,
        page: PixelSize,
    },
    /// A source page texture did not match its pinned expected dimensions.
    AssetDimensionMismatch {
        id: ClassicUiAssetId,
        expected: PixelSize,
        actual: PixelSize,
    },
    /// A decoded source page RGBA buffer did not match its dimensions.
    AssetBufferMismatch {
        id: ClassicUiAssetId,
        expected: u64,
        actual: u64,
    },
    /// The explicit page-binding map contained the same asset id twice.
    DuplicateAsset {
        id: ClassicUiAssetId,
    },
    /// The explicit page-binding map was missing a required source page.
    MissingAsset {
        id: ClassicUiAssetId,
    },
    /// A page-binding record or prepared image failed validation.
    InvalidAsset {
        id: ClassicUiAssetId,
        reason: String,
    },
    /// A prepared destination rectangle leaves the bounded `800x600` screen.
    OutOfBounds {
        part: &'static str,
        rect: ClassicHudRect,
    },
    /// A text line is wider than its bounded source container and wrapping is
    /// intentionally not modelled.
    TextOverflow {
        kind: &'static str,
        width: u32,
        available: u32,
    },
    /// The bounded prepared paint-item limit was exceeded.
    PaintLimitExceeded {
        count: usize,
        max: usize,
    },
    /// The bounded text-run limit was exceeded.
    TextRunLimitExceeded {
        count: usize,
        max: usize,
    },
    /// The opened modal content exceeded the source max height `478` or left
    /// the bounded screen.
    ModalHeightExceeded {
        height: u32,
        max: u32,
    },
    /// The Bevy image constructor rejected a validated page buffer.
    Image(crate::classic::visual::ClassicSceneError),
    /// An older snapshot/generation/tick/UI revision was supplied after a
    /// newer accepted frame.
    StaleFrame {
        accepted: SnapshotId,
        found: SnapshotId,
    },
    /// Same snapshot sequence but a different tick or UI revision.
    InconsistentFrameIdentity {
        reason: &'static str,
    },
    /// The accepted frame UI revision regressed inside one generation.
    StaleUiRevision {
        accepted: u64,
        found: u64,
    },
    StaleNormalOfferEpoch {
        accepted: u32,
        found: u32,
    },
    /// A HUD resource required for the explicit lifecycle call is not
    /// installed (add [`ClassicHudPlugin`] first).
    NotInstalled {
        resource: &'static str,
    },
    /// A Normal offer needs its validated optional source extension. Absence
    /// never falls back to opening-only art.
    MissingNormalCardAssets,
    NormalOfferIdentity {
        field: &'static str,
    },
    NormalOfferPreparation(NormalOfferPreparationError),
    NormalOfferUi(NormalOfferUiError),
    /// The bounded frame inbox already holds its maximum.
    InboxFull {
        len: usize,
        max: usize,
    },
}

/// Alias used by the prepared paint/geometry code.
type HudResult<T> = Result<T, ClassicHudError>;

impl fmt::Display for ClassicHudError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFrameMeta { reason } => write!(f, "invalid HUD frame meta: {reason}"),
            Self::UnknownUiScreenId { screen_id } => {
                write!(f, "unknown presentation UI screen id {screen_id}")
            }
            Self::UnsupportedOpaqueUiScreen { screen_id } => write!(
                f,
                "opaque UI screen id {screen_id} has no accepted semantic payload"
            ),
            Self::UiScreenMismatch { semantic } => write!(
                f,
                "semantic UI screen class {semantic:?} disagrees with the snapshot screen id"
            ),
            Self::UiRevisionMismatch { meta, ui } => write!(
                f,
                "frame meta UI revision {meta} disagrees with accepted UI revision {ui}"
            ),
            Self::OpeningOfferMismatch { screen, offer } => write!(
                f,
                "opening offer {offer} cannot be paired with screen {screen}"
            ),
            Self::UnsupportedNonOpeningLevelUp => {
                f.write_str("non-opening level-up offer is explicitly unsupported (no HUD)")
            }
            Self::UnsupportedScreen { screen } => {
                write!(f, "UI screen {screen} is outside the bounded HUD slice")
            }
            Self::OpeningHandLength { found, expected } => write!(
                f,
                "opening hand has {found} cards, expected canonical {expected}"
            ),
            Self::OpeningChoiceIndex { position, index } => write!(
                f,
                "opening choice at display position {position} carries index {index}"
            ),
            Self::OpeningChoiceSkill {
                position,
                expected,
                found,
            } => write!(
                f,
                "opening choice at position {position} is {found}, expected canonical {expected}"
            ),
            Self::OpeningChoiceLevel { position, level } => write!(
                f,
                "opening choice at position {position} has unsupported level {level}"
            ),
            Self::OpeningOffersLength { found, expected } => write!(
                f,
                "accepted level-up view carries {found} offers, expected {expected} canonical cards"
            ),
            Self::OpeningViewMismatch { card, field } => write!(
                f,
                "accepted level-up offer {card} disagrees with canonical opening choice ({field})"
            ),
            Self::InconsistentOpeningHand { reason } => {
                write!(f, "canonical opening hand contradicts status: {reason}")
            }
            Self::PendingLevelUpOnHud { pending } => {
                write!(f, "HUD playing frame carries {pending} pending level-up(s)")
            }
            Self::HudViewMismatch { field } => write!(
                f,
                "accepted HudUiView disagrees with the validated typed status ({field})"
            ),
            Self::UnsupportedExperienceToNext { value } => write!(
                f,
                "unsupported experience-to-next value {value}; bounded HUD requires a positive threshold"
            ),
            Self::InvalidLife {
                current_half,
                max_half,
                reason,
            } => write!(f, "invalid half life {current_half}/{max_half}: {reason}"),
            Self::InvalidMana {
                current,
                max,
                reason,
            } => write!(f, "invalid mana status {current}/{max}: {reason}"),
            Self::ManaNotFull { current, max } => write!(
                f,
                "ordinary mana is {current}/{max}; bounded HUD requires the validated full globe"
            ),
            Self::InvalidProgress {
                level,
                total_xp,
                xp_into_level,
                pending_level_ups,
            } => write!(
                f,
                "invalid progress level {level}, total_xp {total_xp}, xp_into_level {xp_into_level}, pending {pending_level_ups}"
            ),
            Self::InvalidRecharge { recharge_units } => {
                write!(f, "invalid bounded cooldown recharge {recharge_units}")
            }
            Self::InvalidCooldown {
                remaining_units,
                recharge_units,
                reason,
            } => write!(
                f,
                "invalid cooldown {remaining_units}/{recharge_units}: {reason}"
            ),
            Self::InconsistentReadyFlag {
                remaining_units,
                ready,
            } => write!(
                f,
                "ready flag {ready} contradicts cooldown remaining {remaining_units} units"
            ),
            Self::MissingTextColor { name } => {
                write!(f, "ui.json.textColors has no required colour {name:?}")
            }
            Self::TextLayout(error) => write!(f, "Classic HUD text layout failed: {error}"),
            Self::UiError(error) => write!(f, "Classic UI helper failed: {error}"),
            Self::CropOutOfBounds { asset, rect, page } => write!(
                f,
                "crop {}x{}+{},{} leaves {:?} page {}x{}",
                rect.width, rect.height, rect.x, rect.y, asset, page.width, page.height
            ),
            Self::AssetDimensionMismatch {
                id,
                expected,
                actual,
            } => write!(f, "UI page {id:?} is {actual}, expected {expected}"),
            Self::AssetBufferMismatch {
                id,
                expected,
                actual,
            } => write!(
                f,
                "UI page {id:?} decoded buffer is {actual} bytes, expected {expected}"
            ),
            Self::DuplicateAsset { id } => write!(f, "duplicate Classic HUD page binding {id:?}"),
            Self::MissingAsset { id } => write!(f, "missing Classic HUD page binding {id:?}"),
            Self::InvalidAsset { id, reason } => {
                write!(f, "invalid Classic HUD page {id:?}: {reason}")
            }
            Self::OutOfBounds { part, rect } => write!(
                f,
                "{part} rectangle {}x{}+{},{} leaves the 800x600 HUD screen",
                rect.width, rect.height, rect.x, rect.y
            ),
            Self::TextOverflow {
                kind,
                width,
                available,
            } => write!(
                f,
                "{kind} text width {width} exceeds bounded container {available}"
            ),
            Self::PaintLimitExceeded { count, max } => {
                write!(f, "HUD paint count {count} exceeds bound {max}")
            }
            Self::TextRunLimitExceeded { count, max } => {
                write!(f, "HUD text run count {count} exceeds bound {max}")
            }
            Self::ModalHeightExceeded { height, max } => {
                write!(f, "opening modal height {height} exceeds bound {max}")
            }
            Self::Image(error) => write!(f, "HUD image preparation failed: {error}"),
            Self::StaleFrame { accepted, found } => write!(
                f,
                "stale HUD frame {found:?} is older than accepted frame {accepted:?}"
            ),
            Self::InconsistentFrameIdentity { reason } => {
                write!(f, "inconsistent HUD frame identity: {reason}")
            }
            Self::StaleUiRevision { accepted, found } => {
                write!(f, "HUD UI revision regressed from {accepted} to {found}")
            }
            Self::StaleNormalOfferEpoch { accepted, found } => {
                write!(f, "Normal-offer epoch regressed from {accepted} to {found}")
            }
            Self::NotInstalled { resource } => {
                write!(f, "Classic HUD resource {resource} is not installed")
            }
            Self::MissingNormalCardAssets => write!(
                f,
                "Normal-offer card assets are not installed; opening artwork is never substituted"
            ),
            Self::NormalOfferIdentity { field } => {
                write!(f, "Normal-offer identity mismatch in {field}")
            }
            Self::NormalOfferPreparation(error) => error.fmt(f),
            Self::NormalOfferUi(error) => error.fmt(f),
            Self::InboxFull { len, max } => {
                write!(f, "Classic HUD frame inbox holds {len}/{max} frames")
            }
        }
    }
}

impl std::error::Error for ClassicHudError {}

impl From<ClassicUiError> for ClassicHudError {
    fn from(error: ClassicUiError) -> Self {
        Self::UiError(error)
    }
}

// ---------------------------------------------------------------------------
// Accepted read-only input DTOs (trust boundary documented above)
// ---------------------------------------------------------------------------

/// Accepted frame identity copied from one sealed presentation frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudFrameMeta {
    snapshot: SnapshotId,
    tick: Tick,
    ui_revision: u64,
}

impl ClassicHudFrameMeta {
    /// Construct frame metadata from an accepted presentation header. A
    /// snapshot sequence of zero is rejected (sequences start at 1).
    pub fn new(snapshot: SnapshotId, tick: Tick, ui_revision: u64) -> HudResult<Self> {
        if snapshot.seq == 0 {
            return Err(ClassicHudError::InvalidFrameMeta {
                reason: "snapshot sequence must be non-zero",
            });
        }
        Ok(Self {
            snapshot,
            tick,
            ui_revision,
        })
    }

    pub const fn snapshot(self) -> SnapshotId {
        self.snapshot
    }

    pub const fn tick(self) -> Tick {
        self.tick
    }

    pub const fn ui_revision(self) -> u64 {
        self.ui_revision
    }
}

/// The closed Sorceress opening-skill set, copied from the host
/// `OpeningSkill` / canonical first-hand evidence. No default or zero skill is
/// assumed; the full display names match the source skill names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicHudOpeningSkill {
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl ClassicHudOpeningSkill {
    /// Canonical first-hand order (Fire, Lightning, Cold trees).
    pub const CANONICAL_FIRST_HAND: [Self; 3] = [Self::FireBolt, Self::ChargedBolt, Self::IceBolt];

    pub const ALL: [Self; 3] = Self::CANONICAL_FIRST_HAND;

    /// Exact full skill display name (`"Fire Bolt"`, `"Charged Bolt"`,
    /// `"Ice Bolt"`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::FireBolt => "Fire Bolt",
            Self::ChargedBolt => "Charged Bolt",
            Self::IceBolt => "Ice Bolt",
        }
    }

    /// Canonical zero-based card/display position in the first hand.
    pub const fn canonical_index(self) -> u8 {
        match self {
            Self::FireBolt => 0,
            Self::ChargedBolt => 1,
            Self::IceBolt => 2,
        }
    }

    /// Source `opening_skill_code` (1/2/3) used by the host semantic ids.
    pub const fn host_code(self) -> u16 {
        match self {
            Self::FireBolt => 1,
            Self::ChargedBolt => 2,
            Self::IceBolt => 3,
        }
    }

    /// Host semantic visual id (`0x0100 + code`, `opening_skill_visual_id`).
    pub const fn expected_visual_id(self) -> u32 {
        0x0100 + self.host_code() as u32
    }

    /// Host semantic title text id (`0x0100 + code`).
    pub const fn expected_title_text_id(self) -> u16 {
        0x0100 + self.host_code()
    }

    /// Host semantic description text id (`0x0200 + code`).
    pub const fn expected_description_text_id(self) -> u16 {
        0x0200 + self.host_code()
    }

    /// Exact real source icon for this opening skill:
    /// Fire Bolt = Sorceress frame 0, Charged Bolt = frame 4, Ice Bolt = frame 6.
    pub const fn icon_id(self) -> ClassicUiSkillIconId {
        match self {
            Self::FireBolt => ClassicUiSkillIconId::FireBolt,
            Self::ChargedBolt => ClassicUiSkillIconId::ChargedBolt,
            Self::IceBolt => ClassicUiSkillIconId::IceBolt,
        }
    }
}

/// Validated half-point life copied from `NormalLifeStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudLife {
    current_half: u32,
    max_half: u32,
    shown_current: u32,
    shown_max: u32,
}

impl ClassicHudLife {
    /// Validate the same half-health domain as the host status
    /// (`max_half >= 2`, `current_half <= max_half`) and derive the exact
    /// `lifeShown` pair (`ceil(current_half / 2)`, `floor(max_half / 2)`,
    /// clamped to the displayed maximum). No `Default` exists.
    pub fn new(current_half: u32, max_half: u32) -> HudResult<Self> {
        if max_half < 2 {
            return Err(ClassicHudError::InvalidLife {
                current_half,
                max_half,
                reason: "displayed maximum life (max_half / 2) must be positive",
            });
        }
        if current_half > max_half {
            return Err(ClassicHudError::InvalidLife {
                current_half,
                max_half,
                reason: "current half life must not exceed maximum half life",
            });
        }
        let shown_max = max_half / 2;
        let rounded_up = u64::from(current_half).div_ceil(2);
        let shown_current = if rounded_up > u64::from(shown_max) {
            shown_max
        } else {
            rounded_up as u32
        };
        if shown_max == 0 || shown_current > shown_max {
            return Err(ClassicHudError::InvalidLife {
                current_half,
                max_half,
                reason: "displayed life maximum must be positive and shown current within it",
            });
        }
        Ok(Self {
            current_half,
            max_half,
            shown_current,
            shown_max,
        })
    }

    pub const fn current_half(self) -> u32 {
        self.current_half
    }

    pub const fn max_half(self) -> u32 {
        self.max_half
    }

    /// Source `lifeShown` current (`ceil(current_half / 2)`, clamped to max).
    pub const fn shown_current(self) -> u32 {
        self.shown_current
    }

    /// Source `lifeShown` maximum (`floor(max_half / 2)`).
    pub const fn shown_max(self) -> u32 {
        self.shown_max
    }

    pub const fn is_alive(self) -> bool {
        self.current_half > 0
    }
}

/// Validated full-globe ordinary mana copied from `NormalManaStatus`.
///
/// The bounded Normal display is only the validated
/// `FullManaGlobeNotConsumed` meaning (`current == max > 0`). Missing mana is
/// never replaced with zero or false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudMana {
    current: u32,
    max: u32,
}

impl ClassicHudMana {
    pub fn new(current: u32, max: u32) -> HudResult<Self> {
        if max == 0 {
            return Err(ClassicHudError::InvalidMana {
                current,
                max,
                reason: "ordinary mana maximum must be positive",
            });
        }
        if current != max {
            return Err(ClassicHudError::ManaNotFull { current, max });
        }
        Ok(Self { current, max })
    }

    pub const fn current(self) -> u32 {
        self.current
    }

    pub const fn max(self) -> u32 {
        self.max
    }
}

/// Validated bounded world level/experience progress copied from
/// `NormalProgressStatus`. `pending_level_ups` is preserved, never invented as
/// zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudProgress {
    level: u32,
    total_xp: u64,
    xp_into_level: u64,
    pending_level_ups: u32,
}

impl ClassicHudProgress {
    pub fn new(
        level: u32,
        total_xp: u64,
        xp_into_level: u64,
        pending_level_ups: u32,
    ) -> HudResult<Self> {
        if level == 0 || xp_into_level > total_xp || pending_level_ups > level.saturating_sub(1) {
            return Err(ClassicHudError::InvalidProgress {
                level,
                total_xp,
                xp_into_level,
                pending_level_ups,
            });
        }
        Ok(Self {
            level,
            total_xp,
            xp_into_level,
            pending_level_ups,
        })
    }

    pub const fn level(self) -> u32 {
        self.level
    }

    pub const fn total_xp(self) -> u64 {
        self.total_xp
    }

    pub const fn xp_into_level(self) -> u64 {
        self.xp_into_level
    }

    pub const fn pending_level_ups(self) -> u32 {
        self.pending_level_ups
    }
}

/// Validated read-only cooldown copy of `NormalCooldownStatus` with exact
/// authoritative integer units (`1 s = 30_000`). The explicit host `ready`
/// flag must agree with `remaining_units <= 0`; no ceiling-tick value is
/// accepted or used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudCooldown {
    remaining_units: i64,
    recharge_units: i64,
    ready: bool,
}

impl ClassicHudCooldown {
    pub fn new(remaining_units: i64, recharge_units: i64, ready: bool) -> HudResult<Self> {
        if recharge_units <= 0 {
            return Err(ClassicHudError::InvalidRecharge { recharge_units });
        }
        if remaining_units > recharge_units {
            return Err(ClassicHudError::InvalidCooldown {
                remaining_units,
                recharge_units,
                reason: "remaining units exceed the verified recharge base",
            });
        }
        if ready != (remaining_units <= 0) {
            return Err(ClassicHudError::InconsistentReadyFlag {
                remaining_units,
                ready,
            });
        }
        Ok(Self {
            remaining_units,
            recharge_units,
            ready,
        })
    }

    pub const fn remaining_units(self) -> i64 {
        self.remaining_units
    }

    pub const fn recharge_units(self) -> i64 {
        self.recharge_units
    }

    pub const fn ready(self) -> bool {
        self.ready
    }

    /// Top-anchored 48 px cooldown shutter height as the exact floor of
    /// `max(0, remaining_units) * 48 / recharge_units` (checked in `u128`).
    /// Negative remaining values are ready and clamp to zero pixels. The
    /// host ceiling tick value is intentionally not part of this type.
    pub fn shutter_height_px(self) -> u32 {
        let clamped_remaining = self.remaining_units.max(0);
        let numerator =
            u128::from(CLASSIC_UI_SKILL_ICON_SIZE).saturating_mul(clamped_remaining as u128);
        let height = numerator / self.recharge_units as u128;
        u32::try_from(height.min(u128::from(CLASSIC_UI_SKILL_ICON_SIZE)))
            .unwrap_or(CLASSIC_UI_SKILL_ICON_SIZE)
    }
}

/// One actually known opening skill with its exact bounded cooldown status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudKnownSkill {
    skill: ClassicHudOpeningSkill,
    cooldown: ClassicHudCooldown,
}

impl ClassicHudKnownSkill {
    pub const fn new(skill: ClassicHudOpeningSkill, cooldown: ClassicHudCooldown) -> Self {
        Self { skill, cooldown }
    }

    pub const fn skill(self) -> ClassicHudOpeningSkill {
        self.skill
    }

    pub const fn cooldown(self) -> ClassicHudCooldown {
        self.cooldown
    }
}

/// Explicit opening skill state: unlearned (both buttons show Attack) or
/// exactly one known skill (right button shows its real bolt icon).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassicHudSkillStatus {
    NotLearned,
    Known(ClassicHudKnownSkill),
}

impl ClassicHudSkillStatus {
    pub const fn known_skill(self) -> Option<ClassicHudOpeningSkill> {
        match self {
            Self::NotLearned => None,
            Self::Known(known) => Some(known.skill()),
        }
    }

    pub const fn cooldown(self) -> Option<ClassicHudCooldown> {
        match self {
            Self::NotLearned => None,
            Self::Known(known) => Some(known.cooldown()),
        }
    }
}

/// Complete validated read-only status copied from the host
/// `NormalCombatStatus` getters. No `Default` exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudStatus {
    life: ClassicHudLife,
    mana: ClassicHudMana,
    progress: ClassicHudProgress,
    kills: u32,
    skill: ClassicHudSkillStatus,
}

impl ClassicHudStatus {
    pub const fn new(
        life: ClassicHudLife,
        mana: ClassicHudMana,
        progress: ClassicHudProgress,
        kills: u32,
        skill: ClassicHudSkillStatus,
    ) -> Self {
        Self {
            life,
            mana,
            progress,
            kills,
            skill,
        }
    }

    pub const fn life(self) -> ClassicHudLife {
        self.life
    }

    pub const fn mana(self) -> ClassicHudMana {
        self.mana
    }

    pub const fn progress(self) -> ClassicHudProgress {
        self.progress
    }

    pub const fn kills(self) -> u32 {
        self.kills
    }

    pub const fn skill(self) -> ClassicHudSkillStatus {
        self.skill
    }
}

/// One displayed opening choice copied from `NormalOpeningChoice`
/// (`index`, actual `skill`, actual `level`). Free-form construction is
/// validated against the canonical first hand by [`prepare_classic_hud`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudOpeningChoice {
    index: u8,
    skill: ClassicHudOpeningSkill,
    level: u8,
}

impl ClassicHudOpeningChoice {
    pub const fn new(index: u8, skill: ClassicHudOpeningSkill, level: u8) -> Self {
        Self {
            index,
            skill,
            level,
        }
    }

    pub const fn index(self) -> u8 {
        self.index
    }

    pub const fn skill(self) -> ClassicHudOpeningSkill {
        self.skill
    }

    pub const fn level(self) -> u8 {
        self.level
    }
}

/// Paired opening-offer facts copied from `NormalOpeningOfferFacts`.
///
/// `UnsupportedNonOpeningLevelUp` is never interpreted as an opening hand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassicHudOpeningOffer {
    NotDisplayed,
    OpeningFirstPick(Vec<ClassicHudOpeningChoice>),
    UnsupportedNonOpeningLevelUp,
}

impl ClassicHudOpeningOffer {
    pub fn opening_first_pick(choices: Vec<ClassicHudOpeningChoice>) -> Self {
        Self::OpeningFirstPick(choices)
    }

    pub fn choices(&self) -> Option<&[ClassicHudOpeningChoice]> {
        match self {
            Self::OpeningFirstPick(choices) => Some(choices),
            Self::NotDisplayed | Self::UnsupportedNonOpeningLevelUp => None,
        }
    }
}

/// One accepted read-only frame for the bounded HUD foundation: frame
/// identity, validated host status, accepted semantic UI view and paired
/// opening-offer facts.
#[derive(Clone, Debug)]
pub struct ClassicHudAcceptedFrame {
    meta: ClassicHudFrameMeta,
    status: ClassicHudStatus,
    ui: UiSnapshotView,
    opening_offer: ClassicHudOpeningOffer,
}

impl ClassicHudAcceptedFrame {
    pub fn new(
        meta: ClassicHudFrameMeta,
        status: ClassicHudStatus,
        ui: UiSnapshotView,
        opening_offer: ClassicHudOpeningOffer,
    ) -> Self {
        Self {
            meta,
            status,
            ui,
            opening_offer,
        }
    }

    pub fn from_normal_offer(
        meta: ClassicHudFrameMeta,
        status: ClassicHudStatus,
        offer: NormalOfferView,
    ) -> HudResult<Self> {
        let frame = Self::new(
            meta,
            status,
            UiSnapshotView::from_semantic(
                meta.ui_revision,
                UiScreenSemanticView::NormalOffer(offer),
            ),
            ClassicHudOpeningOffer::NotDisplayed,
        );
        let normal = frame
            .normal_offer_frame()
            .ok_or(ClassicHudError::NormalOfferIdentity {
                field: "semantic screen",
            })?;
        validate_normal_offer_identity(frame.meta, &frame.ui, normal)?;
        Ok(frame)
    }

    pub fn normal_offer_frame(&self) -> Option<&Arc<NormalOfferFrame>> {
        match &self.ui.semantic {
            Some(UiScreenSemanticView::NormalOffer(offer)) => Some(offer.frame()),
            _ => None,
        }
    }

    pub const fn meta(&self) -> ClassicHudFrameMeta {
        self.meta
    }

    pub const fn status(&self) -> ClassicHudStatus {
        self.status
    }

    pub fn ui(&self) -> &UiSnapshotView {
        &self.ui
    }

    pub fn opening_offer(&self) -> &ClassicHudOpeningOffer {
        &self.opening_offer
    }
}

// ---------------------------------------------------------------------------
// Prepared (renderer-independent) HUD plan
// ---------------------------------------------------------------------------

/// Bounded logical HUD rectangle in image-down 800x600 screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicHudRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl ClassicHudRect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_urect(rect: URect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }

    pub fn right(self) -> Option<u32> {
        self.x.checked_add(self.width)
    }

    pub fn bottom(self) -> Option<u32> {
        self.y.checked_add(self.height)
    }

    pub fn is_inside(self, width: u32, height: u32) -> bool {
        self.width > 0
            && self.height > 0
            && matches!(self.right(), Some(right) if right <= width)
            && matches!(self.bottom(), Some(bottom) if bottom <= height)
    }

    pub fn is_inside_screen(self) -> bool {
        self.is_inside(
            ClassicUiLayout::LOGICAL_WIDTH,
            ClassicUiLayout::LOGICAL_HEIGHT,
        )
    }

    /// Logical center in right/down screen pixels.
    pub fn center_logical(self) -> (f32, f32) {
        (
            self.x as f32 + self.width as f32 / 2.0,
            self.y as f32 + self.height as f32 / 2.0,
        )
    }
}

/// Source crop reference for a prepared sprite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClassicHudSourceCrop {
    pub asset: ClassicUiAssetId,
    pub source: URect,
}

/// Tint policy for a source sprite: preserve source pixels (`Source`) or
/// multiply by a palette/CSS RGBA colour (`Palette`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClassicHudTint {
    Source,
    Palette(ClassicUiRgba),
}

/// Render layer order for the bounded layering contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicHudLayer {
    OverlayDim,
    OpeningCardBackground,
    OpeningCardIcon,
    OpeningTextShadow,
    OpeningText,
    ControlPanel,
    LifeFill,
    LifeGlass,
    ManaFill,
    ManaGlass,
    SkillIcon,
    SkillShutter,
    XpFill,
    KillsShadow,
    KillsText,
    HudLabelShadow,
    HudLabelText,
}

impl ClassicHudLayer {
    pub const fn order(self) -> u32 {
        match self {
            Self::OverlayDim => 0,
            Self::OpeningCardBackground => 1,
            Self::OpeningCardIcon => 2,
            Self::OpeningTextShadow => 3,
            Self::OpeningText => 4,
            Self::ControlPanel => 5,
            Self::LifeFill => 6,
            Self::LifeGlass => 7,
            Self::ManaFill => 8,
            Self::ManaGlass => 9,
            Self::SkillIcon => 10,
            Self::SkillShutter => 11,
            Self::XpFill => 12,
            Self::KillsShadow => 13,
            Self::KillsText => 14,
            Self::HudLabelShadow => 15,
            Self::HudLabelText => 16,
        }
    }
}

/// Shadow or main pass of one bitmap-font glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicHudTextPass {
    Shadow,
    Main,
}

/// Stable identity of one prepared paint item (presentation-only; never an
/// actor, simulation or command identity).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicHudPart {
    OverlayDim,
    ControlPanel,
    LifeFill,
    LifeGlass,
    ManaFill,
    ManaGlass,
    XpFill,
    SkillLeftIcon,
    SkillRightIcon,
    SkillLeftShutter,
    SkillRightShutter,
    OpeningCardBackground(u8),
    OpeningCardIcon(u8),
    TextGlyph {
        run: u16,
        glyph: u16,
        pass: ClassicHudTextPass,
    },
}

/// Paint payload of one prepared HUD entity.
#[derive(Clone, Debug, PartialEq)]
pub enum ClassicHudPaintKind {
    /// Cropped source page pixels on one shared page `Image`.
    SourceSprite {
        asset: ClassicUiAssetId,
        source: URect,
        tint: ClassicHudTint,
    },
    /// Solid CSS colour/opacity quad (dim, card background, cooldown shutter).
    SolidColor { color: ClassicUiRgba },
    /// Source CSS vertical linear gradient (XP bar fill) rendered as one
    /// vertex-coloured `Mesh2d` quad.
    VerticalGradient {
        top: ClassicUiRgba,
        bottom: ClassicUiRgba,
    },
}

/// One prepared paint item in deterministic draw order.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassicHudPaint {
    pub part: ClassicHudPart,
    pub layer: ClassicHudLayer,
    pub paint_index: u32,
    pub z: f32,
    pub rect: ClassicHudRect,
    pub kind: ClassicHudPaintKind,
}

impl ClassicHudPaint {
    pub fn source_crop(&self) -> Option<ClassicHudSourceCrop> {
        match &self.kind {
            ClassicHudPaintKind::SourceSprite { asset, source, .. } => Some(ClassicHudSourceCrop {
                asset: *asset,
                source: *source,
            }),
            _ => None,
        }
    }
}

/// Source kind of one prepared text run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicHudTextKind {
    LifeLabel,
    ManaLabel,
    Kills,
    OpeningHeading,
    OpeningCardKey(u8),
    OpeningCardTitle(u8),
    OpeningCardBrief(u8),
}

impl ClassicHudTextKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::LifeLabel => "life label",
            Self::ManaLabel => "mana label",
            Self::Kills => "kills row",
            Self::OpeningHeading => "opening heading",
            Self::OpeningCardKey(_) => "opening card key",
            Self::OpeningCardTitle(_) => "opening card title",
            Self::OpeningCardBrief(_) => "opening card brief",
        }
    }
}

/// One visible clipped glyph crop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClassicHudGlyphCrop {
    pub source: URect,
    pub rect: ClassicHudRect,
}

/// One placed glyph in a prepared bitmap-font run. The source cell is the
/// exact `ClassicUiFont::layout_ascii` cell; `main`/`shadow` are the
/// source-canvas-clipped visible crops (matching the source canvas width
/// clipping of transparent/overflowing cell columns).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClassicHudGlyphPlacement {
    pub code: u8,
    pub pen_x: i32,
    pub advance: i32,
    pub cell_source: URect,
    pub main: Option<ClassicHudGlyphCrop>,
    pub shadow: Option<ClassicHudGlyphCrop>,
}

/// One prepared bitmap-font text run (single line, exact source advances).
#[derive(Clone, Debug, PartialEq)]
pub struct ClassicHudTextRun {
    pub kind: ClassicHudTextKind,
    pub text: String,
    pub font: ClassicUiFontKind,
    pub asset: ClassicUiAssetId,
    pub color: ClassicHudTint,
    pub shadow_color: ClassicUiRgba,
    pub shadow: bool,
    pub canvas: ClassicHudRect,
    pub total_advance: i32,
    pub placements: Vec<ClassicHudGlyphPlacement>,
}

impl ClassicHudTextRun {
    /// Pixel width of the source canvas (`total_advance + shadow offset`).
    pub fn canvas_width(&self) -> u32 {
        self.canvas.width
    }
}

/// Prepared bottom-anchored life globe fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudLifeFillPlan {
    pub current_half: u32,
    pub max_half: u32,
    pub height_px: u32,
    pub rect: ClassicHudRect,
    pub source: URect,
}

/// Prepared mana globe fill (validated full globe).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudManaFillPlan {
    pub current: u32,
    pub max: u32,
    pub height_px: u32,
    pub rect: ClassicHudRect,
    pub source: URect,
}

/// Prepared XP bar fill (only available when the accepted `HudUiView`
/// carries a positive evidenced `experience_to_next`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudXpFillPlan {
    pub experience: u64,
    pub experience_to_next: u64,
    pub width_px: u32,
    pub rect: ClassicHudRect,
    pub top: ClassicUiRgba,
    pub bottom: ClassicUiRgba,
}

/// Prepared exact-unit cooldown shutter state for the selected right skill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudCooldownPlan {
    pub skill: ClassicHudOpeningSkill,
    pub remaining_units: i64,
    pub recharge_units: i64,
    pub ready: bool,
    pub shutter_height_px: u32,
    pub rect: ClassicHudRect,
}

/// One prepared opening card: key, real skill icon, title/brief lines and the
/// opaque accepted description id (preserved, never rendered as a guessed
/// string).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudCardPlan {
    pub index: u8,
    pub skill: ClassicHudOpeningSkill,
    pub level: u8,
    pub rect: ClassicHudRect,
    pub key_origin: (u32, u32),
    pub icon_rect: ClassicHudRect,
    pub icon_source: ClassicUiAssetId,
    pub icon_crop: URect,
    pub lines_rect: ClassicHudRect,
    pub key_run: u16,
    pub title_run: u16,
    pub brief_run: u16,
    pub description_text_id: u16,
    /// The accepted description remains an opaque ID; no description text is
    /// rendered in this bounded slice.
    pub description_rendered: bool,
}

/// Closed prepared screen classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassicHudScreenKind {
    /// In-run playing HUD.
    PlayingHud,
    /// Canonical first-hand opening card overlay over the HUD control panel.
    OpeningFirstHand,
    /// Complete immutable Normal level-up offer, never an opening first hand.
    NormalOffer,
    /// Explicit pause screen: the pause menu is outside the bounded bitmap
    /// slice, so no HUD entities are shown (never a stale playing HUD).
    PausedEmpty,
    /// Explicit empty `UiScreen::None`.
    HiddenEmpty,
}

/// Fully validated, bounded, renderer-independent prepared HUD frame.
#[derive(Clone, Debug)]
pub struct PreparedClassicHud {
    pub meta: ClassicHudFrameMeta,
    pub screen: ClassicHudScreenKind,
    pub paint: Vec<ClassicHudPaint>,
    pub text_runs: Vec<ClassicHudTextRun>,
    pub cards: Vec<ClassicHudCardPlan>,
    pub life_fill: Option<ClassicHudLifeFillPlan>,
    pub mana_fill: Option<ClassicHudManaFillPlan>,
    pub xp_fill: Option<ClassicHudXpFillPlan>,
    pub cooldown: Option<ClassicHudCooldownPlan>,
    pub kills: Option<u32>,
    pub level: Option<u32>,
    pub experience_into_level: Option<u64>,
    pub experience_to_next: Option<u64>,
    pub opening_modal_height: Option<u32>,
    /// Complete prepared immutable Normal plan, when this is `NormalOffer`.
    pub normal_offer: Option<PreparedNormalOffer>,
}

impl PreparedClassicHud {
    pub fn paint_count(&self) -> usize {
        self.paint.len()
    }

    pub fn min_z(&self) -> Option<f32> {
        self.paint.first().map(|paint| paint.z)
    }

    pub fn max_z(&self) -> Option<f32> {
        self.paint.last().map(|paint| paint.z)
    }

    pub fn paint_by_part(&self, part: ClassicHudPart) -> Option<&ClassicHudPaint> {
        self.paint.iter().find(|paint| paint.part == part)
    }
}

// ---------------------------------------------------------------------------
// Coordinate conversion (explicit right/down -> Bevy Y-up boundary)
// ---------------------------------------------------------------------------

/// Bevy-local translation of a logical screen rectangle center relative to
/// the isolated HUD overlay root (camera eye at the logical viewport center).
///
/// `x_local = x + width/2 - 400`, `y_local = 300 - (y + height/2)`, `z`.
pub fn classic_hud_local_translation(rect: ClassicHudRect, z: f32) -> HudResult<[f32; 3]> {
    let (center_x, center_y) = rect.center_logical();
    let half_w = ClassicUiLayout::LOGICAL_WIDTH as f32 / 2.0;
    let half_h = ClassicUiLayout::LOGICAL_HEIGHT as f32 / 2.0;
    let x = center_x - half_w;
    let y = half_h - center_y;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err(ClassicHudError::InvalidFrameMeta {
            reason: "HUD coordinate must be finite",
        });
    }
    Ok([x, y, z])
}

/// World translation of a logical HUD rectangle for the supplied overlay
/// anchor (camera translation `x/y`, z kept as the bounded HUD layer).
pub fn classic_hud_world_translation(
    anchor: ClassicHudOverlayAnchor,
    rect: ClassicHudRect,
    z: f32,
) -> HudResult<[f32; 3]> {
    let local = classic_hud_local_translation(rect, z)?;
    let root = anchor.root_translation();
    Ok([root[0] + local[0], root[1] + local[1], local[2]])
}

// ---------------------------------------------------------------------------
// Pure preparation
// ---------------------------------------------------------------------------

/// Validate the explicit mapping of all ten source pages (dimensions, RGBA
/// buffer length, source identity) before any Bevy image asset is created.
pub fn validate_classic_hud_crop(
    asset: ClassicUiAssetId,
    rect: URect,
    page: PixelSize,
) -> HudResult<()> {
    if !rect.is_within(page) {
        return Err(ClassicHudError::CropOutOfBounds { asset, rect, page });
    }
    Ok(())
}

/// Prepare the bounded HUD plan from a validated Classic UI asset set and one
/// accepted read-only frame.
///
/// This function is pure: it touches no Bevy world, assets, entity or clock.
/// Any unsupported/inconsistent input returns a typed error and no partial
/// plan.
pub fn prepare_classic_hud(
    assets: &ClassicUiAssets,
    frame: &ClassicHudAcceptedFrame,
) -> HudResult<PreparedClassicHud> {
    prepare_classic_hud_with_normal(assets, None, frame)
}

/// As [`prepare_classic_hud`], with the optional validated Normal-card source
/// supplied separately. No loader, file I/O or source installation occurs here.
pub fn prepare_classic_hud_with_normal(
    assets: &ClassicUiAssets,
    normal_cards: Option<&NormalCardAssets>,
    frame: &ClassicHudAcceptedFrame,
) -> HudResult<PreparedClassicHud> {
    // Validate every source page binding (dimensions/RGBA bytes) before any
    // layout reads pixels. ClassicUiAssets was already validated by the
    // loader; this is a defense-in-depth fail-closed check.
    let _page_set = ClassicHudPageSet::from_ui_assets(assets)?;
    let ui = &frame.ui;
    if frame.meta.ui_revision != ui.revision {
        return Err(ClassicHudError::UiRevisionMismatch {
            meta: frame.meta.ui_revision,
            ui: ui.revision,
        });
    }

    // Reject an unknown present screen id before any semantic matching.
    if let UiScreenView::Present { screen_id } = &ui.screen
        && UiScreenClass::from_screen_id(*screen_id).is_err()
    {
        return Err(ClassicHudError::UnknownUiScreenId {
            screen_id: *screen_id,
        });
    }

    let Some(semantic) = ui.semantic.as_ref() else {
        return match &ui.screen {
            UiScreenView::None => {
                require_not_displayed(&frame.opening_offer, "none")?;
                Ok(empty_plan(frame.meta, ClassicHudScreenKind::HiddenEmpty))
            }
            UiScreenView::Present { screen_id } => {
                Err(ClassicHudError::UnsupportedOpaqueUiScreen {
                    screen_id: *screen_id,
                })
            }
        };
    };
    if semantic.class().screen_view() != ui.screen {
        return Err(ClassicHudError::UiScreenMismatch {
            semantic: semantic.class(),
        });
    }

    match semantic {
        UiScreenSemanticView::None => {
            require_not_displayed(&frame.opening_offer, "none")?;
            Ok(empty_plan(frame.meta, ClassicHudScreenKind::HiddenEmpty))
        }
        UiScreenSemanticView::MainMenu => Err(ClassicHudError::UnsupportedScreen {
            screen: "main_menu",
        }),
        UiScreenSemanticView::Death => Err(ClassicHudError::UnsupportedScreen { screen: "death" }),
        UiScreenSemanticView::Pause => {
            require_not_displayed(&frame.opening_offer, "pause")?;
            Ok(empty_plan(frame.meta, ClassicHudScreenKind::PausedEmpty))
        }
        UiScreenSemanticView::Hud(hud) => prepare_playing(assets, frame, hud),
        UiScreenSemanticView::LevelUp { offers } => prepare_opening(assets, frame, offers),
        UiScreenSemanticView::NormalOffer(offer) => {
            if frame.opening_offer != ClassicHudOpeningOffer::NotDisplayed {
                return Err(ClassicHudError::OpeningOfferMismatch {
                    screen: "normal_offer",
                    offer: "opening first-hand facts supplied",
                });
            }
            validate_normal_offer_identity(frame.meta, &frame.ui, offer.frame())?;
            let cards = normal_cards.ok_or(ClassicHudError::MissingNormalCardAssets)?;
            let normal = prepare_normal_offer(Arc::clone(offer.frame()), assets, cards)
                .map_err(ClassicHudError::NormalOfferPreparation)?;
            let mut plan = empty_plan(frame.meta, ClassicHudScreenKind::NormalOffer);
            plan.normal_offer = Some(normal);
            Ok(plan)
        }
    }
}

fn validate_normal_offer_identity(
    meta: ClassicHudFrameMeta,
    ui: &UiSnapshotView,
    offer: &Arc<NormalOfferFrame>,
) -> HudResult<()> {
    let identity = offer.identity();
    if identity.session().get() != meta.snapshot.session.0
        || identity.generation().get() != meta.snapshot.generation.0
        || identity.snapshot().seq != meta.snapshot.seq
    {
        return Err(ClassicHudError::NormalOfferIdentity { field: "snapshot" });
    }
    if identity.tick().get() != meta.tick.0 {
        return Err(ClassicHudError::NormalOfferIdentity { field: "tick" });
    }
    if identity.ui_revision() != ui.revision {
        return Err(ClassicHudError::NormalOfferIdentity {
            field: "ui revision",
        });
    }
    Ok(())
}

fn empty_plan(meta: ClassicHudFrameMeta, screen: ClassicHudScreenKind) -> PreparedClassicHud {
    PreparedClassicHud {
        meta,
        screen,
        paint: Vec::new(),
        text_runs: Vec::new(),
        cards: Vec::new(),
        life_fill: None,
        mana_fill: None,
        xp_fill: None,
        cooldown: None,
        kills: None,
        level: None,
        experience_into_level: None,
        experience_to_next: None,
        opening_modal_height: None,
        normal_offer: None,
    }
}

fn require_not_displayed(offer: &ClassicHudOpeningOffer, screen: &'static str) -> HudResult<()> {
    match offer {
        ClassicHudOpeningOffer::NotDisplayed => Ok(()),
        ClassicHudOpeningOffer::OpeningFirstPick(_) => Err(ClassicHudError::OpeningOfferMismatch {
            screen,
            offer: "opening_first_pick",
        }),
        ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp => {
            Err(ClassicHudError::OpeningOfferMismatch {
                screen,
                offer: "unsupported_non_opening_level_up",
            })
        }
    }
}

fn prepare_playing(
    assets: &ClassicUiAssets,
    frame: &ClassicHudAcceptedFrame,
    hud: &HudUiView,
) -> HudResult<PreparedClassicHud> {
    require_not_displayed(&frame.opening_offer, "hud")?;
    let status = frame.status;
    let progress = status.progress();
    if progress.pending_level_ups() != 0 {
        return Err(ClassicHudError::PendingLevelUpOnHud {
            pending: progress.pending_level_ups(),
        });
    }
    check_hud_field("kills", u64::from(hud.kills), u64::from(status.kills()))?;
    check_hud_field("level", u64::from(hud.level), u64::from(progress.level()))?;
    check_hud_field("experience", hud.experience, progress.xp_into_level())?;
    check_hud_field(
        "life",
        u64::from(hud.life),
        u64::from(status.life().shown_current()),
    )?;
    check_hud_field(
        "max_life",
        u64::from(hud.max_life),
        u64::from(status.life().shown_max()),
    )?;
    check_hud_field(
        "mana",
        u64::from(hud.mana),
        u64::from(status.mana().current()),
    )?;
    check_hud_field(
        "max_mana",
        u64::from(hud.max_mana),
        u64::from(status.mana().max()),
    )?;
    if hud.experience_to_next == 0 {
        return Err(ClassicHudError::UnsupportedExperienceToNext { value: 0 });
    }
    if hud.experience > hud.experience_to_next {
        return Err(ClassicHudError::HudViewMismatch {
            field: "experience_to_next",
        });
    }

    let mut builder = HudPlanBuilder::new(assets);
    let life_fill = builder.add_hud_panel_and_orbs(status)?;
    let mana_fill = builder.mana_fill.ok_or(ClassicHudError::InvalidAsset {
        id: ClassicUiAssetId::Mana,
        reason: "mana fill plan missing after preparation".to_string(),
    })?;
    let cooldown = builder.add_skill_buttons(status)?;

    // XP bar: exact width floor of source `min(1, xp / xpToNext) * 120`.
    let xp_width = floor_ratio_u64(
        u64::from(ClassicUiLayout::XP_BAR_RECT.width),
        hud.experience.min(hud.experience_to_next),
        hud.experience_to_next,
    );
    let xp_width = u32::try_from(xp_width).unwrap_or(ClassicUiLayout::XP_BAR_RECT.width);
    let xp_rect = ClassicHudRect::new(
        ClassicUiLayout::XP_BAR_RECT.x,
        ClassicUiLayout::XP_BAR_RECT.y,
        xp_width,
        ClassicUiLayout::XP_BAR_RECT.height,
    );
    let xp_fill = ClassicHudXpFillPlan {
        experience: hud.experience,
        experience_to_next: hud.experience_to_next,
        width_px: xp_width,
        rect: xp_rect,
        top: CLASSIC_HUD_XP_FILL_TOP_RGBA,
        bottom: CLASSIC_HUD_XP_FILL_BOTTOM_RGBA,
    };
    if xp_width > 0 {
        builder.push_gradient(
            ClassicHudPart::XpFill,
            ClassicHudLayer::XpFill,
            ClassicHudRect::new(
                ClassicUiLayout::XP_BAR_RECT.x,
                ClassicUiLayout::XP_BAR_RECT.y,
                xp_width,
                ClassicUiLayout::XP_BAR_RECT.height,
            ),
            CLASSIC_HUD_XP_FILL_TOP_RGBA,
            CLASSIC_HUD_XP_FILL_BOTTOM_RGBA,
        )?;
    }

    // Globe labels (`font16` white + (+1,+1) black shadow).
    let life_text = format!(
        "Life: {} / {}",
        format_source_life_value(status.life().shown_current()),
        format_source_life_value(status.life().shown_max())
    );
    builder.add_text_run(TextRunRequest {
        kind: ClassicHudTextKind::LifeLabel,
        text: &life_text,
        font: ClassicUiLayout::LIFE_MANA_LABEL_FONT,
        color: ClassicHudTint::Palette(palette_color(assets, CLASSIC_HUD_TEXT_WHITE)?),
        shadow: true,
        anchor: HudTextAnchor::Left(ClassicUiLayout::LIFE_LABEL_LEFT),
        top: ClassicUiLayout::LIFE_LABEL_TOP,
        shadow_layer: ClassicHudLayer::HudLabelShadow,
        text_layer: ClassicHudLayer::HudLabelText,
    })?;
    let mana_text = format!(
        "Mana: {} / {}",
        format_source_life_value(status.mana().current()),
        format_source_life_value(status.mana().max())
    );
    builder.add_text_run(TextRunRequest {
        kind: ClassicHudTextKind::ManaLabel,
        text: &mana_text,
        font: ClassicUiLayout::LIFE_MANA_LABEL_FONT,
        color: ClassicHudTint::Palette(palette_color(assets, CLASSIC_HUD_TEXT_WHITE)?),
        shadow: true,
        anchor: HudTextAnchor::RightEdge(
            ClassicUiLayout::LOGICAL_WIDTH - ClassicUiLayout::MANA_LABEL_RIGHT_INSET,
        ),
        top: ClassicUiLayout::MANA_LABEL_TOP,
        shadow_layer: ClassicHudLayer::HudLabelShadow,
        text_layer: ClassicHudLayer::HudLabelText,
    })?;

    // Kills row (`font8` white + black shadow, right-aligned top/right 8).
    let kills_text = format!(
        "{} kills",
        format_source_grouped_u64(u64::from(status.kills()))
    );
    builder.add_text_run(TextRunRequest {
        kind: ClassicHudTextKind::Kills,
        text: &kills_text,
        font: ClassicUiLayout::KILLS_FONT,
        color: ClassicHudTint::Palette(palette_color(assets, CLASSIC_HUD_TEXT_WHITE)?),
        shadow: true,
        anchor: HudTextAnchor::RightEdge(
            ClassicUiLayout::LOGICAL_WIDTH - ClassicUiLayout::RUN_INFO_RIGHT_INSET,
        ),
        top: ClassicUiLayout::RUN_INFO_TOP_INSET,
        shadow_layer: ClassicHudLayer::KillsShadow,
        text_layer: ClassicHudLayer::KillsText,
    })?;

    let mut plan = builder.finalize(frame.meta, ClassicHudScreenKind::PlayingHud)?;
    plan.life_fill = Some(life_fill);
    plan.mana_fill = Some(mana_fill);
    plan.xp_fill = Some(xp_fill);
    plan.cooldown = cooldown;
    plan.kills = Some(status.kills());
    plan.level = Some(progress.level());
    plan.experience_into_level = Some(hud.experience);
    plan.experience_to_next = Some(hud.experience_to_next);
    Ok(plan)
}

fn prepare_opening(
    assets: &ClassicUiAssets,
    frame: &ClassicHudAcceptedFrame,
    offers: &[CardOfferView],
) -> HudResult<PreparedClassicHud> {
    let choices = match &frame.opening_offer {
        ClassicHudOpeningOffer::NotDisplayed => {
            return Err(ClassicHudError::OpeningOfferMismatch {
                screen: "level_up",
                offer: "not_displayed",
            });
        }
        ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp => {
            return Err(ClassicHudError::UnsupportedNonOpeningLevelUp);
        }
        ClassicHudOpeningOffer::OpeningFirstPick(choices) => choices.as_slice(),
    };
    validate_canonical_first_hand(choices, offers)?;
    let status = frame.status;
    if status.skill().known_skill().is_some() {
        return Err(ClassicHudError::InconsistentOpeningHand {
            reason: "an opening skill is already known while the canonical first hand is displayed",
        });
    }
    if status.progress().pending_level_ups() != 0 {
        return Err(ClassicHudError::InconsistentOpeningHand {
            reason: "pending level-ups contradict the canonical first hand",
        });
    }

    let mut builder = HudPlanBuilder::new(assets);
    let life_fill = builder.add_hud_panel_and_orbs(status)?;
    let mana_fill = builder.mana_fill.ok_or(ClassicHudError::InvalidAsset {
        id: ClassicUiAssetId::Mana,
        reason: "mana fill plan missing after preparation".to_string(),
    })?;
    let _cooldown = builder.add_skill_buttons(status)?;

    // Full-screen #0000004d dim overlay.
    builder.push_solid(
        ClassicHudPart::OverlayDim,
        ClassicHudLayer::OverlayDim,
        ClassicHudRect::new(
            0,
            0,
            ClassicUiLayout::LOGICAL_WIDTH,
            ClassicUiLayout::LOGICAL_HEIGHT,
        ),
        CLASSIC_HUD_OVERLAY_DIM_RGBA,
    )?;

    let magic = palette_color(assets, CLASSIC_HUD_TEXT_MAGIC)?;
    let gold = palette_color(assets, CLASSIC_HUD_TEXT_GOLD)?;
    let white = palette_color(assets, CLASSIC_HUD_TEXT_WHITE)?;

    // Heading: font42, source colour pixels (no palette tint), (+1,+1) shadow.
    let heading_run = builder.add_text_run(TextRunRequest {
        kind: ClassicHudTextKind::OpeningHeading,
        text: CLASSIC_HUD_OPENING_HEADING,
        font: ClassicUiFontKind::Font42,
        color: ClassicHudTint::Source,
        shadow: true,
        anchor: HudTextAnchor::CenterIn {
            left: ClassicUiLayout::OPENING_MODAL_X,
            width: ClassicUiLayout::OPENING_MODAL_WIDTH,
        },
        top: ClassicUiLayout::OPENING_MODAL_Y,
        shadow_layer: ClassicHudLayer::OpeningTextShadow,
        text_layer: ClassicHudLayer::OpeningText,
    })?;
    let heading_height = builder
        .runs
        .get(usize::from(heading_run))
        .ok_or(ClassicHudError::InvalidAsset {
            id: ClassicUiAssetId::Font42,
            reason: "opening heading run missing".to_string(),
        })?
        .canvas
        .height;

    let modal_left = ClassicUiLayout::OPENING_MODAL_X;
    let modal_width = ClassicUiLayout::OPENING_MODAL_WIDTH;
    let modal_max_height = ClassicUiLayout::OPENING_MODAL_MAX_HEIGHT;
    let first_card_y = ClassicUiLayout::OPENING_MODAL_Y
        .checked_add(heading_height)
        .and_then(|value| value.checked_add(CLASSIC_HUD_MODAL_ITEM_GAP))
        .ok_or(ClassicHudError::ModalHeightExceeded {
            height: u32::MAX,
            max: modal_max_height,
        })?;

    let icon_size = CLASSIC_UI_SKILL_ICON_SIZE;
    let content_width = modal_width
        .checked_sub(2 * (CLASSIC_HUD_CARD_BORDER_WIDTH + CLASSIC_HUD_CARD_PADDING_X))
        .ok_or(ClassicHudError::ModalHeightExceeded {
            height: u32::MAX,
            max: modal_max_height,
        })?;
    let lines_width = content_width
        .checked_sub(
            CLASSIC_HUD_CARD_KEY_WIDTH
                + CLASSIC_HUD_CARD_ITEM_GAP
                + icon_size
                + CLASSIC_HUD_CARD_ITEM_GAP,
        )
        .ok_or(ClassicHudError::ModalHeightExceeded {
            height: u32::MAX,
            max: modal_max_height,
        })?;
    let font16_height = assets.font(ClassicUiFontKind::Font16).height();
    let lines_height = font16_height
        .checked_mul(2)
        .and_then(|value| value.checked_add(CLASSIC_HUD_CARD_LINES_GAP))
        .ok_or(ClassicHudError::ModalHeightExceeded {
            height: u32::MAX,
            max: modal_max_height,
        })?;
    let content_height = icon_size.max(lines_height);
    let card_height = content_height
        .checked_add(2 * (CLASSIC_HUD_CARD_BORDER_WIDTH + CLASSIC_HUD_CARD_PADDING_Y))
        .ok_or(ClassicHudError::ModalHeightExceeded {
            height: u32::MAX,
            max: modal_max_height,
        })?;

    let mut cards = Vec::with_capacity(CLASSIC_HUD_OPENING_CARD_COUNT);
    for (position, choice) in choices.iter().enumerate() {
        let card_index =
            u8::try_from(position).map_err(|_| ClassicHudError::OpeningHandLength {
                found: choices.len(),
                expected: CLASSIC_HUD_OPENING_CARD_COUNT,
            })?;
        let row_offset = u32::try_from(position)
            .map_err(|_| ClassicHudError::ModalHeightExceeded {
                height: u32::MAX,
                max: modal_max_height,
            })?
            .checked_mul(card_height + CLASSIC_HUD_CARD_VERTICAL_GAP)
            .ok_or(ClassicHudError::ModalHeightExceeded {
                height: u32::MAX,
                max: modal_max_height,
            })?;
        let card_y =
            first_card_y
                .checked_add(row_offset)
                .ok_or(ClassicHudError::ModalHeightExceeded {
                    height: u32::MAX,
                    max: modal_max_height,
                })?;
        let card_rect = ClassicHudRect::new(modal_left, card_y, modal_width, card_height);
        let modal_bottom =
            card_y
                .checked_add(card_height)
                .ok_or(ClassicHudError::ModalHeightExceeded {
                    height: u32::MAX,
                    max: modal_max_height,
                })?;
        let modal_limit = ClassicUiLayout::OPENING_MODAL_Y
            .checked_add(modal_max_height)
            .ok_or(ClassicHudError::ModalHeightExceeded {
                height: u32::MAX,
                max: modal_max_height,
            })?;
        if modal_bottom > modal_limit {
            let height = modal_bottom.saturating_sub(ClassicUiLayout::OPENING_MODAL_Y);
            return Err(ClassicHudError::ModalHeightExceeded {
                height,
                max: modal_max_height,
            });
        }
        builder.push_solid(
            ClassicHudPart::OpeningCardBackground(card_index),
            ClassicHudLayer::OpeningCardBackground,
            card_rect,
            CLASSIC_HUD_CARD_BACKGROUND_RGBA,
        )?;

        let content_x = modal_left + CLASSIC_HUD_CARD_BORDER_WIDTH + CLASSIC_HUD_CARD_PADDING_X;
        let content_y = card_y + CLASSIC_HUD_CARD_BORDER_WIDTH + CLASSIC_HUD_CARD_PADDING_Y;
        let key_x = content_x;
        let key_y = content_y + (content_height - font16_height) / 2;
        let icon_x = content_x + CLASSIC_HUD_CARD_KEY_WIDTH + CLASSIC_HUD_CARD_ITEM_GAP;
        let icon_y = content_y;
        let lines_x = icon_x + icon_size + CLASSIC_HUD_CARD_ITEM_GAP;
        let lines_y = content_y + (content_height - lines_height) / 2;

        let icon_id = choice.skill().icon_id();
        let icon = assets.skill_icon(icon_id);
        if icon.source() != icon_id.expected_source_rect()
            || icon.frame() != icon_id.expected_frame()
            || icon.sheet_asset() != icon_id.sheet_asset()
        {
            return Err(ClassicHudError::InvalidAsset {
                id: icon.sheet_asset(),
                reason: format!("skill icon {icon_id:?} metadata diverged from pinned source"),
            });
        }
        let icon_source_rect = icon.source();
        let icon_rect = ClassicHudRect::new(icon_x, icon_y, icon_size, icon_size);
        let icon_asset = icon.sheet_asset();
        builder.push_source(
            ClassicHudPart::OpeningCardIcon(card_index),
            ClassicHudLayer::OpeningCardIcon,
            icon_asset,
            icon_source_rect,
            icon_rect,
            ClassicHudTint::Source,
        )?;

        let key_text = (u16::from(card_index) + 1).to_string();
        let key_run = builder.add_text_run(TextRunRequest {
            kind: ClassicHudTextKind::OpeningCardKey(card_index),
            text: &key_text,
            font: ClassicUiFontKind::Font16,
            color: ClassicHudTint::Palette(gold),
            shadow: false,
            anchor: HudTextAnchor::Left(key_x),
            top: key_y,
            shadow_layer: ClassicHudLayer::OpeningTextShadow,
            text_layer: ClassicHudLayer::OpeningText,
        })?;
        let title_run = builder.add_text_run_constrained(
            TextRunRequest {
                kind: ClassicHudTextKind::OpeningCardTitle(card_index),
                text: choice.skill().name(),
                font: ClassicUiFontKind::Font16,
                color: ClassicHudTint::Palette(magic),
                shadow: false,
                anchor: HudTextAnchor::CenterIn {
                    left: lines_x,
                    width: lines_width,
                },
                top: lines_y,
                shadow_layer: ClassicHudLayer::OpeningTextShadow,
                text_layer: ClassicHudLayer::OpeningText,
            },
            lines_width,
        )?;
        let brief_text = if choice.level() == 1 {
            CLASSIC_HUD_OPENING_NEW_SKILL_BRIEF.to_string()
        } else {
            format!("Level {}", choice.level())
        };
        let brief_y = lines_y + font16_height + CLASSIC_HUD_CARD_LINES_GAP;
        let brief_run = builder.add_text_run_constrained(
            TextRunRequest {
                kind: ClassicHudTextKind::OpeningCardBrief(card_index),
                text: &brief_text,
                font: ClassicUiFontKind::Font16,
                color: ClassicHudTint::Palette(white),
                shadow: false,
                anchor: HudTextAnchor::CenterIn {
                    left: lines_x,
                    width: lines_width,
                },
                top: brief_y,
                shadow_layer: ClassicHudLayer::OpeningTextShadow,
                text_layer: ClassicHudLayer::OpeningText,
            },
            lines_width,
        )?;

        let offer = &offers[position];
        cards.push(ClassicHudCardPlan {
            index: card_index,
            skill: choice.skill(),
            level: choice.level(),
            rect: card_rect,
            key_origin: (key_x, key_y),
            icon_rect,
            icon_source: icon_asset,
            icon_crop: icon_source_rect,
            lines_rect: ClassicHudRect::new(lines_x, lines_y, lines_width, lines_height),
            key_run,
            title_run,
            brief_run,
            description_text_id: offer.description.0,
            description_rendered: false,
        });
    }

    let last_card_bottom = cards.last().and_then(|card| card.rect.bottom()).ok_or(
        ClassicHudError::ModalHeightExceeded {
            height: 0,
            max: modal_max_height,
        },
    )?;
    let modal_height = last_card_bottom.saturating_sub(ClassicUiLayout::OPENING_MODAL_Y);
    if modal_height > modal_max_height {
        return Err(ClassicHudError::ModalHeightExceeded {
            height: modal_height,
            max: modal_max_height,
        });
    }

    let mut plan = builder.finalize(frame.meta, ClassicHudScreenKind::OpeningFirstHand)?;
    plan.life_fill = Some(life_fill);
    plan.mana_fill = Some(mana_fill);
    plan.xp_fill = None;
    plan.cooldown = None;
    plan.kills = None;
    plan.level = Some(status.progress().level());
    plan.experience_into_level = Some(status.progress().xp_into_level());
    // The bounded LevelUp semantic view has no HudUiView experience_to_next;
    // this frame intentionally omits the XP fill rather than inventing one.
    plan.experience_to_next = None;
    plan.cards = cards;
    plan.opening_modal_height = Some(modal_height);
    Ok(plan)
}

fn check_hud_field(field: &'static str, hud: u64, status: u64) -> HudResult<()> {
    if hud != status {
        return Err(ClassicHudError::HudViewMismatch { field });
    }
    Ok(())
}

fn validate_canonical_first_hand(
    choices: &[ClassicHudOpeningChoice],
    offers: &[CardOfferView],
) -> HudResult<()> {
    if choices.len() != CLASSIC_HUD_OPENING_CARD_COUNT {
        return Err(ClassicHudError::OpeningHandLength {
            found: choices.len(),
            expected: CLASSIC_HUD_OPENING_CARD_COUNT,
        });
    }
    for (position, choice) in choices.iter().enumerate() {
        let expected_skill = ClassicHudOpeningSkill::CANONICAL_FIRST_HAND[position];
        if choice.index() != position as u8 {
            return Err(ClassicHudError::OpeningChoiceIndex {
                position,
                index: choice.index(),
            });
        }
        if choice.skill() != expected_skill {
            return Err(ClassicHudError::OpeningChoiceSkill {
                position,
                expected: expected_skill.name(),
                found: choice.skill().name(),
            });
        }
        if choice.level() != 1 {
            return Err(ClassicHudError::OpeningChoiceLevel {
                position,
                level: choice.level(),
            });
        }
    }
    if offers.len() != choices.len() {
        return Err(ClassicHudError::OpeningOffersLength {
            found: offers.len(),
            expected: choices.len(),
        });
    }
    for (position, (choice, offer)) in choices.iter().zip(offers.iter()).enumerate() {
        let skill = choice.skill();
        if offer.visual != VisualIdView(skill.expected_visual_id()) {
            return Err(ClassicHudError::OpeningViewMismatch {
                card: position,
                field: "visual",
            });
        }
        if offer.variant != u16::from(choice.level()) {
            return Err(ClassicHudError::OpeningViewMismatch {
                card: position,
                field: "variant",
            });
        }
        if offer.title != UiTextIdView(skill.expected_title_text_id()) {
            return Err(ClassicHudError::OpeningViewMismatch {
                card: position,
                field: "title",
            });
        }
        if offer.description != UiTextIdView(skill.expected_description_text_id()) {
            return Err(ClassicHudError::OpeningViewMismatch {
                card: position,
                field: "description",
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Source number formatting
// ---------------------------------------------------------------------------

/// Source `itemArt_bh` integer formatting for bounded kills: round (already
/// integer) and comma-group every three digits deterministically. The source
/// `NaN`/`1e21` scientific branch is unreachable for `u32`.
fn format_source_grouped_u64(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let first = digits.len() % 3;
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && index % 3 == first {
            out.push(',');
        }
        out.push(character);
    }
    out
}

/// Source `itemArt_vh` / `fn305(value, 4)` display for globe label counts:
/// up to four rounded digits use comma grouping, larger values use the
/// source `k/M/B/T` compact suffix with two trimmed decimals. Computed with
/// integer arithmetic (half-up on the third decimal) so no floating runtime
/// or locale dependency enters presentation.
fn format_source_life_value(value: u32) -> String {
    let digits = value.to_string();
    if digits.len() <= 4 {
        return format_source_grouped_u64(u64::from(value));
    }
    const SUFFIXES: [&str; 5] = ["", "k", "M", "B", "T"];
    const SCALES: [u128; 5] = [1, 1_000, 1_000_000, 1_000_000_000, 1_000_000_000_000];
    let mut index = 1usize;
    while index < SUFFIXES.len() - 1 && u128::from(value) >= SCALES[index + 1] {
        index += 1;
    }
    let mut scaled_hundredths = (u128::from(value) * 100 + SCALES[index] / 2) / SCALES[index];
    if scaled_hundredths >= 100_000 && index < SUFFIXES.len() - 1 {
        index += 1;
        scaled_hundredths = (u128::from(value) * 100 + SCALES[index] / 2) / SCALES[index];
    }
    let whole = scaled_hundredths / 100;
    let fraction = scaled_hundredths % 100;
    let whole_text = format_source_grouped_u64(u64::try_from(whole).unwrap_or(u64::MAX));
    if fraction == 0 {
        format!("{whole_text}{}", SUFFIXES[index])
    } else if fraction.is_multiple_of(10) {
        format!("{whole_text}.{}{}", fraction / 10, SUFFIXES[index])
    } else {
        format!("{whole_text}.{:02}{}", fraction, SUFFIXES[index])
    }
}

fn floor_ratio_u64(scale: u64, numerator: u64, denominator: u64) -> u64 {
    if denominator == 0 {
        return 0;
    }
    let value = u128::from(scale) * u128::from(numerator) / u128::from(denominator);
    u64::try_from(value).unwrap_or(scale)
}

fn palette_color(assets: &ClassicUiAssets, name: &'static str) -> HudResult<ClassicUiRgba> {
    assets
        .text_color(name)
        .map_err(|_| ClassicHudError::MissingTextColor {
            name: name.to_string(),
        })
}

// ---------------------------------------------------------------------------
// Plan builder
// ---------------------------------------------------------------------------

struct PendingPaint {
    layer: ClassicHudLayer,
    seq: u32,
    part: ClassicHudPart,
    rect: ClassicHudRect,
    kind: ClassicHudPaintKind,
}

struct TextRunRequest<'a> {
    kind: ClassicHudTextKind,
    text: &'a str,
    font: ClassicUiFontKind,
    color: ClassicHudTint,
    shadow: bool,
    anchor: HudTextAnchor,
    top: u32,
    shadow_layer: ClassicHudLayer,
    text_layer: ClassicHudLayer,
}

enum HudTextAnchor {
    Left(u32),
    RightEdge(u32),
    CenterIn { left: u32, width: u32 },
}

struct HudPlanBuilder<'a> {
    assets: &'a ClassicUiAssets,
    runs: Vec<ClassicHudTextRun>,
    pending: Vec<PendingPaint>,
    seq: u32,
    life_fill: Option<ClassicHudLifeFillPlan>,
    mana_fill: Option<ClassicHudManaFillPlan>,
}

impl<'a> HudPlanBuilder<'a> {
    fn new(assets: &'a ClassicUiAssets) -> Self {
        Self {
            assets,
            runs: Vec::new(),
            pending: Vec::new(),
            seq: 0,
            life_fill: None,
            mana_fill: None,
        }
    }

    fn next_seq(&mut self) -> u32 {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        seq
    }

    fn push_paint(
        &mut self,
        part: ClassicHudPart,
        layer: ClassicHudLayer,
        rect: ClassicHudRect,
        kind: ClassicHudPaintKind,
    ) -> HudResult<()> {
        if !rect.is_inside_screen() {
            return Err(ClassicHudError::OutOfBounds {
                part: part_name(part),
                rect,
            });
        }
        if self.pending.len() >= MAX_CLASSIC_HUD_PAINT_ITEMS {
            return Err(ClassicHudError::PaintLimitExceeded {
                count: self.pending.len() + 1,
                max: MAX_CLASSIC_HUD_PAINT_ITEMS,
            });
        }
        let seq = self.next_seq();
        self.pending.push(PendingPaint {
            layer,
            seq,
            part,
            rect,
            kind,
        });
        Ok(())
    }

    fn push_source(
        &mut self,
        part: ClassicHudPart,
        layer: ClassicHudLayer,
        asset: ClassicUiAssetId,
        source: URect,
        rect: ClassicHudRect,
        tint: ClassicHudTint,
    ) -> HudResult<()> {
        let page = self.assets.texture(asset).size();
        validate_classic_hud_crop(asset, source, page)?;
        if source.width != rect.width || source.height != rect.height {
            return Err(ClassicHudError::InvalidAsset {
                id: asset,
                reason: "prepared sprite destination must be a 1:1 source crop".to_string(),
            });
        }
        self.push_paint(
            part,
            layer,
            rect,
            ClassicHudPaintKind::SourceSprite {
                asset,
                source,
                tint,
            },
        )
    }

    fn push_solid(
        &mut self,
        part: ClassicHudPart,
        layer: ClassicHudLayer,
        rect: ClassicHudRect,
        color: ClassicUiRgba,
    ) -> HudResult<()> {
        self.push_paint(part, layer, rect, ClassicHudPaintKind::SolidColor { color })
    }

    fn push_gradient(
        &mut self,
        part: ClassicHudPart,
        layer: ClassicHudLayer,
        rect: ClassicHudRect,
        top: ClassicUiRgba,
        bottom: ClassicUiRgba,
    ) -> HudResult<()> {
        self.push_paint(
            part,
            layer,
            rect,
            ClassicHudPaintKind::VerticalGradient { top, bottom },
        )
    }

    fn add_hud_panel_and_orbs(
        &mut self,
        status: ClassicHudStatus,
    ) -> HudResult<ClassicHudLifeFillPlan> {
        // Control panel art: full source page 1:1 at the source panel rect.
        let panel_rect = ClassicHudRect::from_urect(ClassicUiLayout::CONTROL_PANEL_RECT);
        let panel_page = self.assets.control_panel().size();
        if panel_page.width != panel_rect.width || panel_page.height != panel_rect.height {
            return Err(ClassicHudError::AssetDimensionMismatch {
                id: ClassicUiAssetId::ControlPanel,
                expected: ClassicUiAssetId::ControlPanel.expected_size(),
                actual: panel_page,
            });
        }
        self.push_source(
            ClassicHudPart::ControlPanel,
            ClassicHudLayer::ControlPanel,
            ClassicUiAssetId::ControlPanel,
            URect::new(0, 0, panel_page.width, panel_page.height),
            panel_rect,
            ClassicHudTint::Source,
        )?;

        // Life fill: exact authoritative half-point bottom coverage via the
        // approved `bottom_fill_rect` floor formula. Validated life already
        // satisfies 0 <= current_half <= max_half, so the helper's
        // presentation-only clamp is unreachable for authority.
        let life = status.life();
        let life_base = ClassicUiLayout::LIFE_FILL_RECT;
        let life_rect = ClassicUiLayout::bottom_fill_rect(
            life_base,
            u64::from(life.current_half()),
            u64::from(life.max_half()),
        )
        .map_err(ClassicHudError::UiError)?;
        let life_page = self.assets.life().size();
        let life_source_y = life_page.height.checked_sub(life_rect.height).ok_or(
            ClassicHudError::InvalidAsset {
                id: ClassicUiAssetId::Life,
                reason: "life fill height exceeds the source page".to_string(),
            },
        )?;
        let life_source = URect::new(0, life_source_y, life_page.width, life_rect.height);
        let life_hud_rect = ClassicHudRect::from_urect(life_rect);
        if life_rect.height > 0 {
            validate_classic_hud_crop(ClassicUiAssetId::Life, life_source, life_page)?;
            self.push_source(
                ClassicHudPart::LifeFill,
                ClassicHudLayer::LifeFill,
                ClassicUiAssetId::Life,
                life_source,
                life_hud_rect,
                ClassicHudTint::Source,
            )?;
        }
        let life_fill = ClassicHudLifeFillPlan {
            current_half: life.current_half(),
            max_half: life.max_half(),
            height_px: life_rect.height,
            rect: life_hud_rect,
            source: life_source,
        };
        self.life_fill = Some(life_fill);

        // Life glass overlay (full 82x88 source page at its source rect).
        let glass_rect = ClassicHudRect::from_urect(ClassicUiLayout::LIFE_GLASS_RECT);
        let life_glass_page = self.assets.life_glass().size();
        if life_glass_page.width != glass_rect.width || life_glass_page.height != glass_rect.height
        {
            return Err(ClassicHudError::AssetDimensionMismatch {
                id: ClassicUiAssetId::LifeGlass,
                expected: ClassicUiAssetId::LifeGlass.expected_size(),
                actual: life_glass_page,
            });
        }
        self.push_source(
            ClassicHudPart::LifeGlass,
            ClassicHudLayer::LifeGlass,
            ClassicUiAssetId::LifeGlass,
            URect::new(0, 0, life_glass_page.width, life_glass_page.height),
            glass_rect,
            ClassicHudTint::Source,
        )?;

        // Mana fill: validated full globe stays 100% (80 px); never treated as
        // missing/zero.
        let mana = status.mana();
        let mana_base = ClassicUiLayout::MANA_FILL_RECT;
        let mana_rect = ClassicUiLayout::bottom_fill_rect(
            mana_base,
            u64::from(mana.current()),
            u64::from(mana.max()),
        )
        .map_err(ClassicHudError::UiError)?;
        let mana_page = self.assets.mana().size();
        let mana_source_y = mana_page.height.checked_sub(mana_rect.height).ok_or(
            ClassicHudError::InvalidAsset {
                id: ClassicUiAssetId::Mana,
                reason: "mana fill height exceeds the source page".to_string(),
            },
        )?;
        let mana_source = URect::new(0, mana_source_y, mana_page.width, mana_rect.height);
        let mana_hud_rect = ClassicHudRect::from_urect(mana_rect);
        if mana_rect.height > 0 {
            validate_classic_hud_crop(ClassicUiAssetId::Mana, mana_source, mana_page)?;
            self.push_source(
                ClassicHudPart::ManaFill,
                ClassicHudLayer::ManaFill,
                ClassicUiAssetId::Mana,
                mana_source,
                mana_hud_rect,
                ClassicHudTint::Source,
            )?;
        }
        let mana_fill = ClassicHudManaFillPlan {
            current: mana.current(),
            max: mana.max(),
            height_px: mana_rect.height,
            rect: mana_hud_rect,
            source: mana_source,
        };
        self.mana_fill = Some(mana_fill);

        // Mana glass overlay.
        let mana_glass_rect = ClassicHudRect::from_urect(ClassicUiLayout::MANA_GLASS_RECT);
        let mana_glass_page = self.assets.mana_glass().size();
        if mana_glass_page.width != mana_glass_rect.width
            || mana_glass_page.height != mana_glass_rect.height
        {
            return Err(ClassicHudError::AssetDimensionMismatch {
                id: ClassicUiAssetId::ManaGlass,
                expected: ClassicUiAssetId::ManaGlass.expected_size(),
                actual: mana_glass_page,
            });
        }
        self.push_source(
            ClassicHudPart::ManaGlass,
            ClassicHudLayer::ManaGlass,
            ClassicUiAssetId::ManaGlass,
            URect::new(0, 0, mana_glass_page.width, mana_glass_page.height),
            mana_glass_rect,
            ClassicHudTint::Source,
        )?;

        Ok(life_fill)
    }

    fn add_skill_buttons(
        &mut self,
        status: ClassicHudStatus,
    ) -> HudResult<Option<ClassicHudCooldownPlan>> {
        let left_rect = ClassicHudRect::from_urect(ClassicUiLayout::SKILL_LEFT_BUTTON_RECT);
        let right_rect = ClassicHudRect::from_urect(ClassicUiLayout::SKILL_RIGHT_BUTTON_RECT);
        let left_icon_id = ClassicUiSkillIconId::GenericAttack;
        let right_icon_id = match status.skill().known_skill() {
            None => ClassicUiSkillIconId::GenericAttack,
            Some(skill) => skill.icon_id(),
        };
        self.push_skill_icon(ClassicHudPart::SkillLeftIcon, left_rect, left_icon_id)?;
        self.push_skill_icon(ClassicHudPart::SkillRightIcon, right_rect, right_icon_id)?;

        let Some(known) = status.skill().cooldown().map(|cooldown| (status, cooldown)) else {
            return Ok(None);
        };
        let (status_ref, cooldown) = known;
        let skill = status_ref
            .skill()
            .known_skill()
            .ok_or(ClassicHudError::InvalidCooldown {
                remaining_units: cooldown.remaining_units(),
                recharge_units: cooldown.recharge_units(),
                reason: "cooldown without a known opening skill",
            })?;
        let height_px = cooldown.shutter_height_px();
        let shutter_rect =
            ClassicHudRect::new(right_rect.x, right_rect.y, right_rect.width, height_px);
        if height_px > 0 {
            self.push_solid(
                ClassicHudPart::SkillRightShutter,
                ClassicHudLayer::SkillShutter,
                shutter_rect,
                CLASSIC_HUD_SHUTTER_RGBA,
            )?;
        }
        Ok(Some(ClassicHudCooldownPlan {
            skill,
            remaining_units: cooldown.remaining_units(),
            recharge_units: cooldown.recharge_units(),
            ready: cooldown.ready(),
            shutter_height_px: height_px,
            rect: shutter_rect,
        }))
    }

    fn push_skill_icon(
        &mut self,
        part: ClassicHudPart,
        dest: ClassicHudRect,
        icon_id: ClassicUiSkillIconId,
    ) -> HudResult<()> {
        let icon = self.assets.skill_icon(icon_id);
        if icon.source() != icon_id.expected_source_rect()
            || icon.frame() != icon_id.expected_frame()
            || icon.sheet_asset() != icon_id.sheet_asset()
        {
            return Err(ClassicHudError::InvalidAsset {
                id: icon.sheet_asset(),
                reason: format!("skill icon {icon_id:?} diverged from pinned source metadata"),
            });
        }
        let source = icon.source();
        let asset = icon.sheet_asset();
        if dest.width != source.width || dest.height != source.height {
            return Err(ClassicHudError::InvalidAsset {
                id: asset,
                reason: "skill button destination must match the 48x48 source icon".to_string(),
            });
        }
        self.push_source(
            part,
            ClassicHudLayer::SkillIcon,
            asset,
            source,
            dest,
            ClassicHudTint::Source,
        )
    }

    fn add_text_run(&mut self, request: TextRunRequest<'_>) -> HudResult<u16> {
        self.add_text_run_inner(request, None)
    }

    fn add_text_run_constrained(
        &mut self,
        request: TextRunRequest<'_>,
        max_width: u32,
    ) -> HudResult<u16> {
        self.add_text_run_inner(request, Some(max_width))
    }

    fn add_text_run_inner(
        &mut self,
        request: TextRunRequest<'_>,
        max_width: Option<u32>,
    ) -> HudResult<u16> {
        if self.runs.len() >= MAX_CLASSIC_HUD_TEXT_RUNS {
            return Err(ClassicHudError::TextRunLimitExceeded {
                count: self.runs.len() + 1,
                max: MAX_CLASSIC_HUD_TEXT_RUNS,
            });
        }
        let font = self.assets.font(request.font);
        let layout = font
            .layout_ascii(request.text)
            .map_err(ClassicHudError::TextLayout)?;
        let text_width =
            u32::try_from(layout.total_advance).map_err(|_| ClassicHudError::TextOverflow {
                kind: request.kind.name(),
                width: 0,
                available: ClassicUiLayout::LOGICAL_WIDTH,
            })?;
        let shadow_dx = if request.shadow {
            u32::try_from(ClassicUiLayout::TEXT_SHADOW_OFFSET_X).unwrap_or(0)
        } else {
            0
        };
        let shadow_dy = if request.shadow {
            u32::try_from(ClassicUiLayout::TEXT_SHADOW_OFFSET_Y).unwrap_or(0)
        } else {
            0
        };
        let canvas_width =
            text_width
                .checked_add(shadow_dx)
                .ok_or(ClassicHudError::OutOfBounds {
                    part: request.kind.name(),
                    rect: ClassicHudRect::new(0, 0, text_width, font.height()),
                })?;
        let canvas_height =
            font.height()
                .checked_add(shadow_dy)
                .ok_or(ClassicHudError::OutOfBounds {
                    part: request.kind.name(),
                    rect: ClassicHudRect::new(0, 0, canvas_width, font.height()),
                })?;
        if let Some(available) = max_width
            && text_width > available
        {
            return Err(ClassicHudError::TextOverflow {
                kind: request.kind.name(),
                width: text_width,
                available,
            });
        }
        let origin_x = match request.anchor {
            HudTextAnchor::Left(x) => x,
            HudTextAnchor::RightEdge(right) => {
                right
                    .checked_sub(canvas_width)
                    .ok_or(ClassicHudError::OutOfBounds {
                        part: request.kind.name(),
                        rect: ClassicHudRect::new(0, request.top, canvas_width, canvas_height),
                    })?
            }
            HudTextAnchor::CenterIn { left, width } => {
                if canvas_width > width {
                    return Err(ClassicHudError::TextOverflow {
                        kind: request.kind.name(),
                        width: canvas_width,
                        available: width,
                    });
                }
                left + (width - canvas_width) / 2
            }
        };
        let canvas = ClassicHudRect::new(origin_x, request.top, canvas_width, canvas_height);
        if !canvas.is_inside_screen() {
            return Err(ClassicHudError::OutOfBounds {
                part: request.kind.name(),
                rect: canvas,
            });
        }

        let font_asset = request.font.asset();
        let font_page = self.assets.texture(font_asset).size();
        let shadow_offset_x = if request.shadow {
            ClassicUiLayout::TEXT_SHADOW_OFFSET_X
        } else {
            0
        };
        let mut placements = Vec::with_capacity(layout.placements.len());
        for placed in &layout.placements {
            validate_classic_hud_crop(font_asset, placed.source, font_page)?;
            let main = clipped_glyph_crop(
                placed.source,
                placed.pen_x,
                canvas_width,
                origin_x,
                request.top,
                request.kind.name(),
            )?;
            let shadow = if request.shadow {
                let shadow_pen = placed.pen_x.checked_add(shadow_offset_x).ok_or(
                    ClassicHudError::OutOfBounds {
                        part: request.kind.name(),
                        rect: canvas,
                    },
                )?;
                let shadow_top =
                    request
                        .top
                        .checked_add(shadow_dy)
                        .ok_or(ClassicHudError::OutOfBounds {
                            part: request.kind.name(),
                            rect: canvas,
                        })?;
                clipped_glyph_crop(
                    placed.source,
                    shadow_pen,
                    canvas_width,
                    origin_x,
                    shadow_top,
                    request.kind.name(),
                )?
            } else {
                None
            };
            if let Some(crop) = &main {
                validate_classic_hud_crop(font_asset, crop.source, font_page)?;
            }
            if let Some(crop) = &shadow {
                validate_classic_hud_crop(font_asset, crop.source, font_page)?;
            }
            placements.push(ClassicHudGlyphPlacement {
                code: placed.code,
                pen_x: placed.pen_x,
                advance: placed.advance,
                cell_source: placed.source,
                main,
                shadow,
            });
        }

        let run_index =
            u16::try_from(self.runs.len()).map_err(|_| ClassicHudError::TextRunLimitExceeded {
                count: self.runs.len() + 1,
                max: MAX_CLASSIC_HUD_TEXT_RUNS,
            })?;
        self.runs.push(ClassicHudTextRun {
            kind: request.kind,
            text: request.text.to_string(),
            font: request.font,
            asset: font_asset,
            color: request.color,
            shadow_color: CLASSIC_HUD_SHADOW_RGBA,
            shadow: request.shadow,
            canvas,
            total_advance: layout.total_advance,
            placements: placements.clone(),
        });

        if request.shadow {
            for (glyph_index, placement) in placements.iter().enumerate() {
                if let Some(crop) = placement.shadow {
                    let glyph = u16::try_from(glyph_index).map_err(|_| {
                        ClassicHudError::PaintLimitExceeded {
                            count: self.pending.len(),
                            max: MAX_CLASSIC_HUD_PAINT_ITEMS,
                        }
                    })?;
                    self.push_source(
                        ClassicHudPart::TextGlyph {
                            run: run_index,
                            glyph,
                            pass: ClassicHudTextPass::Shadow,
                        },
                        request.shadow_layer,
                        font_asset,
                        crop.source,
                        crop.rect,
                        ClassicHudTint::Palette(CLASSIC_HUD_SHADOW_RGBA),
                    )?;
                }
            }
        }
        for (glyph_index, placement) in placements.iter().enumerate() {
            if let Some(crop) = placement.main {
                let glyph = u16::try_from(glyph_index).map_err(|_| {
                    ClassicHudError::PaintLimitExceeded {
                        count: self.pending.len(),
                        max: MAX_CLASSIC_HUD_PAINT_ITEMS,
                    }
                })?;
                self.push_source(
                    ClassicHudPart::TextGlyph {
                        run: run_index,
                        glyph,
                        pass: ClassicHudTextPass::Main,
                    },
                    request.text_layer,
                    font_asset,
                    crop.source,
                    crop.rect,
                    request.color,
                )?;
            }
        }
        Ok(run_index)
    }

    fn finalize(
        mut self,
        meta: ClassicHudFrameMeta,
        screen: ClassicHudScreenKind,
    ) -> HudResult<PreparedClassicHud> {
        if self.pending.len() > MAX_CLASSIC_HUD_PAINT_ITEMS {
            return Err(ClassicHudError::PaintLimitExceeded {
                count: self.pending.len(),
                max: MAX_CLASSIC_HUD_PAINT_ITEMS,
            });
        }
        self.pending
            .sort_by_key(|pending| (pending.layer.order(), pending.seq));
        let mut paint = Vec::with_capacity(self.pending.len());
        for (index, pending) in self.pending.into_iter().enumerate() {
            let index_u32 =
                u32::try_from(index).map_err(|_| ClassicHudError::PaintLimitExceeded {
                    count: index,
                    max: MAX_CLASSIC_HUD_PAINT_ITEMS,
                })?;
            let step = u32::try_from(index).map_err(|_| ClassicHudError::PaintLimitExceeded {
                count: index,
                max: MAX_CLASSIC_HUD_PAINT_ITEMS,
            })? as f32;
            let z = CLASSIC_HUD_Z_BASE + step * CLASSIC_HUD_Z_STEP;
            paint.push(ClassicHudPaint {
                part: pending.part,
                layer: pending.layer,
                paint_index: index_u32,
                z,
                rect: pending.rect,
                kind: pending.kind,
            });
        }
        Ok(PreparedClassicHud {
            meta,
            screen,
            paint,
            text_runs: self.runs,
            cards: Vec::new(),
            life_fill: self.life_fill,
            mana_fill: self.mana_fill,
            xp_fill: None,
            cooldown: None,
            kills: None,
            level: None,
            experience_into_level: None,
            experience_to_next: None,
            opening_modal_height: None,
            normal_offer: None,
        })
    }
}

/// Clip one glyph cell horizontally to the source canvas `[0, canvas_width)`
/// exactly like `BitmapFont.draw` (`if (x >= canvas.width) break;` and
/// ignoring negative x), returning the visible source crop and logical
/// destination rectangle in screen pixels.
fn clipped_glyph_crop(
    cell_source: URect,
    pen_x: i32,
    canvas_width: u32,
    origin_x: u32,
    origin_y: u32,
    part: &'static str,
) -> HudResult<Option<ClassicHudGlyphCrop>> {
    let cell_width = i64::from(cell_source.width);
    let pen = i64::from(pen_x);
    let canvas_end = i64::from(canvas_width);
    let start = pen.max(0);
    let end = (pen + cell_width).min(canvas_end);
    if end <= start {
        return Ok(None);
    }
    let width = u32::try_from(end - start).map_err(|_| ClassicHudError::OutOfBounds {
        part,
        rect: ClassicHudRect::new(origin_x, origin_y, 0, cell_source.height),
    })?;
    let source_x_offset = u32::try_from(start - pen).map_err(|_| ClassicHudError::OutOfBounds {
        part,
        rect: ClassicHudRect::new(origin_x, origin_y, width, cell_source.height),
    })?;
    let source = URect::new(
        cell_source.x.saturating_add(source_x_offset),
        cell_source.y,
        width,
        cell_source.height,
    );
    let dest_x = origin_x
        .checked_add(
            u32::try_from(start).map_err(|_| ClassicHudError::OutOfBounds {
                part,
                rect: ClassicHudRect::new(origin_x, origin_y, width, cell_source.height),
            })?,
        )
        .ok_or(ClassicHudError::OutOfBounds {
            part,
            rect: ClassicHudRect::new(origin_x, origin_y, width, cell_source.height),
        })?;
    let rect = ClassicHudRect::new(dest_x, origin_y, width, cell_source.height);
    if !rect.is_inside_screen() {
        return Err(ClassicHudError::OutOfBounds { part, rect });
    }
    Ok(Some(ClassicHudGlyphCrop { source, rect }))
}

fn part_name(part: ClassicHudPart) -> &'static str {
    match part {
        ClassicHudPart::OverlayDim => "overlay dim",
        ClassicHudPart::ControlPanel => "control panel",
        ClassicHudPart::LifeFill => "life fill",
        ClassicHudPart::LifeGlass => "life glass",
        ClassicHudPart::ManaFill => "mana fill",
        ClassicHudPart::ManaGlass => "mana glass",
        ClassicHudPart::XpFill => "xp fill",
        ClassicHudPart::SkillLeftIcon => "left skill icon",
        ClassicHudPart::SkillRightIcon => "right skill icon",
        ClassicHudPart::SkillLeftShutter => "left skill shutter",
        ClassicHudPart::SkillRightShutter => "right skill shutter",
        ClassicHudPart::OpeningCardBackground(_) => "opening card background",
        ClassicHudPart::OpeningCardIcon(_) => "opening card icon",
        ClassicHudPart::TextGlyph { .. } => "hud glyph",
    }
}

// ---------------------------------------------------------------------------
// Asset page bindings and Bevy image assets
// ---------------------------------------------------------------------------

/// Validated descriptor of one bounded Classic UI source page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassicHudPageDescriptor {
    id: ClassicUiAssetId,
    size: PixelSize,
    rgba_len: u64,
    source_byte_len: u64,
    source_sha256: [u8; 32],
}

impl ClassicHudPageDescriptor {
    /// Validate one page descriptor against the pinned expected dimensions and
    /// RGBA byte count for `id`.
    pub fn new(
        id: ClassicUiAssetId,
        width: u32,
        height: u32,
        rgba_len: u64,
        source_byte_len: u64,
        source_sha256: [u8; 32],
    ) -> HudResult<Self> {
        let expected = id.expected_size();
        let actual = PixelSize::new(width, height);
        if actual != expected {
            return Err(ClassicHudError::AssetDimensionMismatch {
                id,
                expected,
                actual,
            });
        }
        let expected_rgba = expected.rgba_bytes().ok_or(ClassicHudError::InvalidAsset {
            id,
            reason: "expected RGBA byte count overflowed".to_string(),
        })?;
        if rgba_len != expected_rgba {
            return Err(ClassicHudError::AssetBufferMismatch {
                id,
                expected: expected_rgba,
                actual: rgba_len,
            });
        }
        if source_byte_len == 0 {
            return Err(ClassicHudError::InvalidAsset {
                id,
                reason: "source page byte length must be positive".to_string(),
            });
        }
        Ok(Self {
            id,
            size: actual,
            rgba_len,
            source_byte_len,
            source_sha256,
        })
    }

    pub fn from_texture(texture: &d2s_classic_assets::ui::ClassicUiTexture) -> HudResult<Self> {
        let id = texture.id();
        if texture.path().as_str() != id.path() {
            return Err(ClassicHudError::InvalidAsset {
                id,
                reason: format!(
                    "texture path {:?} does not match pinned path {:?}",
                    texture.path().as_str(),
                    id.path()
                ),
            });
        }
        Self::new(
            id,
            texture.size().width,
            texture.size().height,
            texture.image().pixels().len() as u64,
            texture.source_byte_len(),
            texture.source_sha256(),
        )
    }

    pub const fn id(&self) -> ClassicUiAssetId {
        self.id
    }

    pub const fn size(&self) -> PixelSize {
        self.size
    }

    pub const fn rgba_len(&self) -> u64 {
        self.rgba_len
    }

    pub const fn source_byte_len(&self) -> u64 {
        self.source_byte_len
    }

    pub const fn source_sha256(&self) -> [u8; 32] {
        self.source_sha256
    }

    pub fn source_sha256_hex(&self) -> String {
        to_hex(&self.source_sha256)
    }

    pub fn path(&self) -> &'static str {
        self.id.path()
    }
}

/// Explicit, complete ten-page binding map. Constructing it rejects duplicate
/// or missing asset ids; the map is keyed by the closed asset enum (never a
/// manifest-supplied path string).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassicHudPageSet {
    pages: BTreeMap<ClassicUiAssetId, ClassicHudPageDescriptor>,
}

impl ClassicHudPageSet {
    /// Build from explicit descriptors; duplicates or missing required pages
    /// fail typed.
    pub fn from_descriptors(
        descriptors: impl IntoIterator<Item = ClassicHudPageDescriptor>,
    ) -> HudResult<Self> {
        let mut pages = BTreeMap::new();
        for descriptor in descriptors {
            let id = descriptor.id();
            if pages.insert(id, descriptor).is_some() {
                return Err(ClassicHudError::DuplicateAsset { id });
            }
        }
        for id in ClassicUiAssetId::ALL {
            if !pages.contains_key(&id) {
                return Err(ClassicHudError::MissingAsset { id });
            }
        }
        Ok(Self { pages })
    }

    /// Build the explicit binding map from the validated Classic UI asset
    /// container.
    pub fn from_ui_assets(assets: &ClassicUiAssets) -> HudResult<Self> {
        let mut descriptors = Vec::with_capacity(ClassicUiAssetId::ALL.len());
        for id in ClassicUiAssetId::ALL {
            descriptors.push(ClassicHudPageDescriptor::from_texture(assets.texture(id))?);
        }
        Self::from_descriptors(descriptors)
    }

    pub fn page(&self, id: ClassicUiAssetId) -> Option<&ClassicHudPageDescriptor> {
        self.pages.get(&id)
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
}

/// Handle and observed source identity for one installed Classic UI page.
#[derive(Clone, Debug)]
pub struct ClassicHudPageHandle {
    id: ClassicUiAssetId,
    path: &'static str,
    size: PixelSize,
    source_byte_len: u64,
    source_sha256: [u8; 32],
    image: Handle<Image>,
}

impl ClassicHudPageHandle {
    pub fn id(&self) -> ClassicUiAssetId {
        self.id
    }

    pub fn path(&self) -> &'static str {
        self.path
    }

    pub fn size(&self) -> PixelSize {
        self.size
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

    pub fn image(&self) -> &Handle<Image> {
        &self.image
    }
}

/// Ten installed page-image handles keyed explicitly by source asset id.
#[derive(Clone, Debug)]
pub struct ClassicHudPageHandles {
    pages: BTreeMap<ClassicUiAssetId, ClassicHudPageHandle>,
}

impl ClassicHudPageHandles {
    pub fn get(&self, id: ClassicUiAssetId) -> Option<&ClassicHudPageHandle> {
        self.pages.get(&id)
    }

    pub fn image(&self, id: ClassicUiAssetId) -> Option<&Handle<Image>> {
        self.pages.get(&id).map(|page| &page.image)
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Remove every owned page image from the Bevy `Assets<Image>` store,
    /// returning the number of removed images. No handle remains held by this
    /// value after release.
    pub fn release(self, images: &mut Assets<Image>) -> usize {
        let mut removed = 0usize;
        for (_, page) in self.pages {
            if images.remove(page.image.id()).is_some() {
                removed += 1;
            }
        }
        removed
    }
}

/// Create exactly one Bevy `Image` per Classic UI source page (ten images),
/// using the shared pinned 2D profile (`Rgba8UnormSrgb`, nearest sampler) and
/// preserving source RGBA bytes verbatim. All ten page bindings and buffers
/// are validated before the first image is added, so a failure never leaves a
/// partial page set or orphan image asset.
pub fn prepare_classic_hud_page_images(
    assets: &ClassicUiAssets,
    images: &mut Assets<Image>,
) -> HudResult<ClassicHudPageHandles> {
    let page_set = ClassicHudPageSet::from_ui_assets(assets)?;
    let mut prepared = Vec::with_capacity(ClassicUiAssetId::ALL.len());
    for id in ClassicUiAssetId::ALL {
        let texture = assets.texture(id);
        let descriptor = page_set
            .page(id)
            .ok_or(ClassicHudError::MissingAsset { id })?;
        validate_classic_hud_page_texture(assets, id, descriptor)?;
        let size = texture.size();
        let image = image_from_rgba8(size.width, size.height, texture.image().pixels().to_vec())
            .map_err(ClassicHudError::Image)?;
        if image.texture_descriptor.format
            != bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
            || image.sampler != ImageSampler::nearest()
        {
            return Err(ClassicHudError::InvalidAsset {
                id,
                reason: "prepared page image did not use the pinned nearest sRGB profile"
                    .to_string(),
            });
        }
        prepared.push((id, descriptor.clone(), image));
    }
    let baseline = images.len();
    let mut pages = BTreeMap::new();
    for (id, descriptor, image) in prepared {
        let handle = images.add(image);
        pages.insert(
            id,
            ClassicHudPageHandle {
                id,
                path: id.path(),
                size: descriptor.size(),
                source_byte_len: descriptor.source_byte_len(),
                source_sha256: descriptor.source_sha256(),
                image: handle,
            },
        );
    }
    debug_assert_eq!(images.len(), baseline + ClassicUiAssetId::ALL.len());
    Ok(ClassicHudPageHandles { pages })
}

fn validate_classic_hud_page_texture(
    assets: &ClassicUiAssets,
    id: ClassicUiAssetId,
    descriptor: &ClassicHudPageDescriptor,
) -> HudResult<()> {
    let texture = assets.texture(id);
    let expected = id.expected_size();
    if texture.size() != expected || texture.size() != descriptor.size() {
        return Err(ClassicHudError::AssetDimensionMismatch {
            id,
            expected,
            actual: texture.size(),
        });
    }
    let rgba_len = texture.image().pixels().len() as u64;
    let expected_rgba = expected.rgba_bytes().ok_or(ClassicHudError::InvalidAsset {
        id,
        reason: "expected RGBA byte count overflowed".to_string(),
    })?;
    if rgba_len != expected_rgba {
        return Err(ClassicHudError::AssetBufferMismatch {
            id,
            expected: expected_rgba,
            actual: rgba_len,
        });
    }
    if texture.source_sha256() != descriptor.source_sha256() {
        return Err(ClassicHudError::InvalidAsset {
            id,
            reason: "texture source digest changed after page binding".to_string(),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Overlay anchor
// ---------------------------------------------------------------------------

/// Explicit front-end supplied HUD overlay anchor. The world-space root is
/// placed at `(camera_translation.x, camera_translation.y, 0.0)`; a camera's
/// z is deliberately not copied into the bounded HUD depth layer.
#[derive(Clone, Copy, Debug, PartialEq, Resource)]
pub struct ClassicHudOverlayAnchor {
    camera_translation: [f32; 3],
}

impl ClassicHudOverlayAnchor {
    /// Calibration anchor for the single classic camera at the logical
    /// viewport center (`Transform::default()`).
    pub const CALIBRATION: Self = Self {
        camera_translation: [0.0, 0.0, 0.0],
    };

    pub fn from_camera_translation(camera_translation: [f32; 3]) -> HudResult<Self> {
        if !camera_translation.iter().all(|value| value.is_finite()) {
            return Err(ClassicHudError::InvalidFrameMeta {
                reason: "camera overlay anchor must be finite",
            });
        }
        Ok(Self { camera_translation })
    }

    pub fn from_camera_transform(transform: &Transform) -> HudResult<Self> {
        Self::from_camera_translation([
            transform.translation.x,
            transform.translation.y,
            transform.translation.z,
        ])
    }

    pub const fn camera_translation(self) -> [f32; 3] {
        self.camera_translation
    }

    /// Root `Transform` translation: camera `x/y`, bounded HUD z origin `0`.
    pub const fn root_translation(self) -> [f32; 3] {
        [self.camera_translation[0], self.camera_translation[1], 0.0]
    }
}

// ---------------------------------------------------------------------------
// Bevy components and resources
// ---------------------------------------------------------------------------

/// Renderer-local HUD namespace marker carried by the overlay root and every
/// HUD paint entity.
///
/// HUD entities never carry actor/projection components (`ClassicSpriteInfo`,
/// `PresentationEntityRef`, ...); actor queries can exclude this marker.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClassicHudMarker;

/// Marker component for the isolated HUD overlay root entity.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClassicHudRoot;

/// Read-only component describing one spawned HUD paint entity.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct ClassicHudSpriteInfo {
    pub paint: ClassicHudPaint,
}

impl ClassicHudSpriteInfo {
    pub fn part(&self) -> ClassicHudPart {
        self.paint.part
    }

    pub fn layer(&self) -> ClassicHudLayer {
        self.paint.layer
    }

    pub fn logical_rect(&self) -> ClassicHudRect {
        self.paint.rect
    }

    pub fn source_crop(&self) -> Option<ClassicHudSourceCrop> {
        self.paint.source_crop()
    }
}

/// Shared read-only Classic UI asset source installed for the HUD plugin.
#[derive(Resource)]
pub struct ClassicHudSource {
    assets: Arc<ClassicUiAssets>,
    normal_cards: Option<Arc<NormalCardAssets>>,
}

impl ClassicHudSource {
    pub fn new(assets: ClassicUiAssets) -> Self {
        Self {
            assets: Arc::new(assets),
            normal_cards: None,
        }
    }

    pub fn from_arc(assets: Arc<ClassicUiAssets>) -> Self {
        Self {
            assets,
            normal_cards: None,
        }
    }

    pub fn with_normal_card_assets(mut self, cards: Arc<NormalCardAssets>) -> Self {
        self.normal_cards = Some(cards);
        self
    }

    pub fn normal_card_assets(&self) -> Option<&NormalCardAssets> {
        self.normal_cards.as_deref()
    }

    pub fn assets(&self) -> &ClassicUiAssets {
        &self.assets
    }
}

/// Bounded queue of accepted frames consumed by the plugin update system.
#[derive(Resource)]
pub struct ClassicHudInbox {
    frames: VecDeque<ClassicHudAcceptedFrame>,
}

impl Default for ClassicHudInbox {
    fn default() -> Self {
        Self::new()
    }
}

impl ClassicHudInbox {
    pub fn new() -> Self {
        Self {
            frames: VecDeque::new(),
        }
    }

    /// Queue one accepted frame for the next plugin update. The inbox is
    /// bounded; overflow is a typed error, never a silent drop.
    pub fn push(&mut self, frame: ClassicHudAcceptedFrame) -> HudResult<()> {
        if self.frames.len() >= MAX_CLASSIC_HUD_PENDING_FRAMES {
            return Err(ClassicHudError::InboxFull {
                len: self.frames.len(),
                max: MAX_CLASSIC_HUD_PENDING_FRAMES,
            });
        }
        self.frames.push_back(frame);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn clear(&mut self) {
        self.frames.clear();
    }

    fn pop_front(&mut self) -> Option<ClassicHudAcceptedFrame> {
        self.frames.pop_front()
    }
}

#[derive(Debug)]
struct AppliedClassicHud {
    plan: PreparedClassicHud,
    root: Option<Entity>,
    entities: Vec<Entity>,
}

struct AppliedNormalOfferUi {
    spawned: crate::classic::normal_offer_ui::SpawnedNormalOfferUi,
    report: ClassicHudApplyReport,
}

/// Runtime state of the bounded HUD foundation.
///
/// Owns only presentation state: last accepted frame metadata, the currently
/// applied prepared plan and its spawned entities, the cached page images and
/// the shared XP gradient mesh/material. No game/authority handle exists.
#[derive(Resource)]
pub struct ClassicHudRuntime {
    last_accepted: Option<ClassicHudFrameMeta>,
    current: Option<AppliedClassicHud>,
    pages: Option<ClassicHudPageHandles>,
    xp_mesh: Option<Handle<Mesh>>,
    xp_material: Option<Handle<ColorMaterial>>,
    normal_offer: Option<AppliedNormalOfferUi>,
    last_error: Option<String>,
    apply_count: u64,
}

impl Default for ClassicHudRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ClassicHudRuntime {
    pub fn new() -> Self {
        Self {
            last_accepted: None,
            current: None,
            pages: None,
            xp_mesh: None,
            xp_material: None,
            normal_offer: None,
            last_error: None,
            apply_count: 0,
        }
    }

    pub fn last_accepted(&self) -> Option<ClassicHudFrameMeta> {
        self.last_accepted
    }

    pub fn current_plan(&self) -> Option<&PreparedClassicHud> {
        self.current.as_ref().map(|applied| &applied.plan)
    }

    /// Diagnostic text latched for the most recent rejected lifecycle call;
    /// the typed [`ClassicHudError`] itself is returned by that call. Cleared
    /// by the next accepted frame, [`clear_classic_hud`] or
    /// [`reset_classic_hud`].
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn root_entity(&self) -> Option<Entity> {
        self.normal_offer
            .as_ref()
            .map(|applied| applied.spawned.root())
            .or_else(|| self.current.as_ref().and_then(|applied| applied.root))
    }

    /// Complete current immutable Normal scene, including source-backed pages
    /// and renderer-local pagination actions, when one is installed.
    pub fn normal_offer_scene(
        &self,
    ) -> Option<&crate::classic::normal_offer_ui::SpawnedNormalOfferUi> {
        self.normal_offer.as_ref().map(|applied| &applied.spawned)
    }

    pub fn sprite_entities(&self) -> Vec<Entity> {
        self.current
            .as_ref()
            .map(|applied| applied.entities.clone())
            .unwrap_or_default()
    }

    pub fn page_assets(&self) -> Option<&ClassicHudPageHandles> {
        self.pages.as_ref()
    }

    pub fn apply_count(&self) -> u64 {
        self.apply_count
    }
}

/// Ordered HUD system sets for parent integration.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassicHudSystems {
    /// Read the single existing `Camera2d` transform into the overlay anchor
    /// when exactly one camera exists (never spawns a camera).
    SyncAnchor,
    /// Drain the bounded accepted frame inbox.
    ApplyFrames,
}

/// Bounded Classic HUD foundation plugin.
///
/// It never creates a `Camera2d`, never reads a clock/RNG, never exposes
/// commands and never imports game state. Parent integration supplies the
/// validated Classic UI assets, an explicit overlay anchor and accepted
/// read-only frames (via [`ClassicHudInbox`] or directly through
/// [`apply_classic_hud_frame`]).
#[derive(Clone)]
pub struct ClassicHudPlugin {
    source: Arc<ClassicUiAssets>,
    normal_cards: Option<Arc<NormalCardAssets>>,
    anchor: ClassicHudOverlayAnchor,
}

impl ClassicHudPlugin {
    pub fn new(source: ClassicUiAssets, anchor: ClassicHudOverlayAnchor) -> Self {
        Self {
            source: Arc::new(source),
            normal_cards: None,
            anchor,
        }
    }

    pub fn from_arc(source: Arc<ClassicUiAssets>, anchor: ClassicHudOverlayAnchor) -> Self {
        Self {
            source,
            normal_cards: None,
            anchor,
        }
    }

    /// Optional extension only; the normal `ClassicHudPlugin::new` and
    /// `from_arc` legacy loading paths remain unchanged.
    pub fn with_normal_card_assets(mut self, cards: Arc<NormalCardAssets>) -> Self {
        self.normal_cards = Some(cards);
        self
    }
}

impl Plugin for ClassicHudPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClassicHudSource {
            assets: self.source.clone(),
            normal_cards: self.normal_cards.clone(),
        })
        .insert_resource(self.anchor)
        .insert_resource(ClassicHudInbox::new())
        .insert_resource(ClassicHudRuntime::new())
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .configure_sets(
            Update,
            (
                ClassicHudSystems::SyncAnchor,
                ClassicHudSystems::ApplyFrames,
            )
                .chain(),
        )
        .add_systems(
            Update,
            sync_classic_hud_anchor_from_camera.in_set(ClassicHudSystems::SyncAnchor),
        )
        .add_systems(
            Update,
            drain_classic_hud_inbox.in_set(ClassicHudSystems::ApplyFrames),
        );
    }
}

// ---------------------------------------------------------------------------
// Bevy lifecycle API
// ---------------------------------------------------------------------------

/// Report returned by a successful [`apply_classic_hud_frame`].
#[derive(Clone, Debug, PartialEq)]
pub struct ClassicHudApplyReport {
    pub meta: ClassicHudFrameMeta,
    pub screen: ClassicHudScreenKind,
    /// Isolated HUD overlay root; `None` for empty bounded screens (Pause /
    /// explicit None), which spawn neither a root nor any paint entity.
    pub root: Option<Entity>,
    pub sprite_count: usize,
    pub paint_count: usize,
    pub text_run_count: usize,
    pub opening_card_count: usize,
    /// Exactly three actual Normal card roots when `screen == NormalOffer`,
    /// otherwise zero. This is deliberately separate from opening facts.
    pub normal_card_count: usize,
    pub normal_line_count: usize,
    /// Per-offer Icon images plus font images only when factory-owned. Shared
    /// Classic font cache handles are never counted as newly owned images.
    pub normal_image_count: usize,
    pub page_image_count: usize,
    pub min_z: f32,
    pub max_z: f32,
}

/// Report returned by [`clear_classic_hud`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudClearReport {
    pub despawned_entities: usize,
}

/// Report returned by [`reset_classic_hud`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudResetReport {
    pub despawned_entities: usize,
    pub removed_images: usize,
    pub removed_meshes: usize,
    pub removed_materials: usize,
}

/// Report returned by [`set_classic_hud_overlay_anchor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicHudAnchorReport {
    pub respawned: bool,
    pub sprite_count: usize,
}

fn validate_frame_identity(
    last: Option<ClassicHudFrameMeta>,
    meta: ClassicHudFrameMeta,
) -> HudResult<()> {
    if meta.snapshot.seq == 0 {
        return Err(ClassicHudError::InvalidFrameMeta {
            reason: "snapshot sequence must be non-zero",
        });
    }
    let Some(last) = last else {
        return Ok(());
    };
    if meta.snapshot.session != last.snapshot.session {
        return Ok(());
    }
    if meta.snapshot.generation < last.snapshot.generation {
        return Err(ClassicHudError::StaleFrame {
            accepted: last.snapshot,
            found: meta.snapshot,
        });
    }
    if meta.snapshot.generation == last.snapshot.generation {
        if meta.snapshot.seq < last.snapshot.seq {
            return Err(ClassicHudError::StaleFrame {
                accepted: last.snapshot,
                found: meta.snapshot,
            });
        }
        if meta.tick.0 < last.tick.0 {
            return Err(ClassicHudError::StaleFrame {
                accepted: last.snapshot,
                found: meta.snapshot,
            });
        }
        if meta.ui_revision < last.ui_revision {
            return Err(ClassicHudError::StaleUiRevision {
                accepted: last.ui_revision,
                found: meta.ui_revision,
            });
        }
        if meta.snapshot.seq == last.snapshot.seq
            && (meta.tick != last.tick || meta.ui_revision != last.ui_revision)
        {
            return Err(ClassicHudError::InconsistentFrameIdentity {
                reason: "same snapshot sequence with a different tick or UI revision",
            });
        }
    }
    Ok(())
}

/// Explicit lifecycle entry point: validate and apply one accepted frame.
///
/// Validation and [`prepare_classic_hud`] run before any entity or image
/// asset mutation. On any error, existing HUD paint/root entities are removed
/// (no stale panel), the error is latched in [`ClassicHudRuntime`] and no new
/// image asset is added; installed page images remain cached for recovery and
/// are released by [`reset_classic_hud`].
pub fn apply_classic_hud_frame(
    world: &mut World,
    frame: ClassicHudAcceptedFrame,
) -> HudResult<ClassicHudApplyReport> {
    let (source, normal_cards) = world
        .get_resource::<ClassicHudSource>()
        .map(|source| (source.assets.clone(), source.normal_cards.clone()))
        .ok_or(ClassicHudError::NotInstalled {
            resource: "ClassicHudSource",
        })?;
    let anchor = world
        .get_resource::<ClassicHudOverlayAnchor>()
        .copied()
        .ok_or(ClassicHudError::NotInstalled {
            resource: "ClassicHudOverlayAnchor",
        })?;
    let last_accepted = world
        .get_resource::<ClassicHudRuntime>()
        .ok_or(ClassicHudError::NotInstalled {
            resource: "ClassicHudRuntime",
        })?
        .last_accepted;

    if let Err(error) = validate_frame_identity(last_accepted, frame.meta) {
        let message = error.to_string();
        fail_classic_hud_apply(world, message);
        return Err(error);
    }
    let plan = match prepare_classic_hud_with_normal(&source, normal_cards.as_deref(), &frame) {
        Ok(plan) => plan,
        Err(error) => {
            let message = error.to_string();
            fail_classic_hud_apply(world, message);
            return Err(error);
        }
    };

    if let Some(report) = unchanged_normal_offer_report(world, last_accepted, &frame, &plan) {
        return Ok(report);
    }
    if plan.normal_offer.is_some()
        && let Err(error) = validate_accepted_normal_epoch(world, &frame, &plan)
    {
        let message = error.to_string();
        fail_classic_hud_apply(world, message);
        return Err(error);
    }

    // Empty bounded screens (Pause / explicit None) clear the previous HUD
    // without creating a root entity or adding page image assets: valid empty
    // frames must not mutate assets either.
    if plan.paint.is_empty() && plan.normal_offer.is_none() {
        despawn_applied_hud(world);
        let page_image_count = world
            .get_resource::<ClassicHudRuntime>()
            .and_then(|runtime| runtime.pages.as_ref().map(ClassicHudPageHandles::len))
            .unwrap_or(0);
        let report = ClassicHudApplyReport {
            meta: plan.meta,
            screen: plan.screen,
            root: None,
            sprite_count: 0,
            paint_count: 0,
            text_run_count: 0,
            opening_card_count: 0,
            normal_card_count: 0,
            normal_line_count: 0,
            normal_image_count: 0,
            page_image_count,
            min_z: CLASSIC_HUD_Z_BASE,
            max_z: CLASSIC_HUD_Z_BASE,
        };
        let mut runtime =
            world
                .get_resource_mut::<ClassicHudRuntime>()
                .ok_or(ClassicHudError::NotInstalled {
                    resource: "ClassicHudRuntime",
                })?;
        runtime.last_accepted = Some(frame.meta);
        runtime.last_error = None;
        runtime.apply_count = runtime.apply_count.saturating_add(1);
        runtime.current = Some(AppliedClassicHud {
            plan,
            root: None,
            entities: Vec::new(),
        });
        return Ok(report);
    }

    let pages = match world
        .get_resource::<ClassicHudRuntime>()
        .and_then(|runtime| runtime.pages.clone())
    {
        Some(pages) => pages,
        None => {
            let prepared = {
                let mut images = world.get_resource_mut::<Assets<Image>>().ok_or(
                    ClassicHudError::NotInstalled {
                        resource: "Assets<Image>",
                    },
                )?;
                prepare_classic_hud_page_images(&source, &mut images)
            };
            match prepared {
                Ok(pages) => pages,
                Err(error) => {
                    let message = error.to_string();
                    fail_classic_hud_apply(world, message);
                    return Err(error);
                }
            }
        }
    };

    if let Err(error) = ensure_xp_gradient_assets(world, &plan) {
        let message = error.to_string();
        fail_classic_hud_apply(world, message);
        return Err(error);
    }
    if let Err(error) = validate_plan_page_handles(&plan, &pages) {
        let message = error.to_string();
        fail_classic_hud_apply(world, message);
        return Err(error);
    }

    despawn_applied_hud(world);
    if plan.normal_offer.is_some() {
        let report = install_normal_offer_scene(world, &source, &pages, plan, frame.meta);
        match report {
            Ok(report) => return Ok(report),
            Err(error) => {
                let message = error.to_string();
                fail_classic_hud_apply(world, message);
                return Err(error);
            }
        }
    }
    let xp_handles = xp_gradient_handles(world);
    let (root, entities) = match spawn_prepared_hud(world, &plan, &pages, xp_handles, anchor) {
        Ok(spawned) => spawned,
        Err(error) => {
            let message = error.to_string();
            fail_classic_hud_apply(world, message);
            return Err(error);
        }
    };
    let report = ClassicHudApplyReport {
        meta: plan.meta,
        screen: plan.screen,
        root,
        sprite_count: entities.len(),
        paint_count: plan.paint.len(),
        text_run_count: plan.text_runs.len(),
        opening_card_count: plan.cards.len(),
        normal_card_count: 0,
        normal_line_count: 0,
        normal_image_count: 0,
        page_image_count: pages.len(),
        min_z: plan.min_z().unwrap_or(CLASSIC_HUD_Z_BASE),
        max_z: plan.max_z().unwrap_or(CLASSIC_HUD_Z_BASE),
    };
    let mut runtime =
        world
            .get_resource_mut::<ClassicHudRuntime>()
            .ok_or(ClassicHudError::NotInstalled {
                resource: "ClassicHudRuntime",
            })?;
    runtime.pages = Some(pages);
    runtime.last_accepted = Some(frame.meta);
    runtime.last_error = None;
    runtime.apply_count = runtime.apply_count.saturating_add(1);
    runtime.current = Some(AppliedClassicHud {
        plan,
        root,
        entities,
    });
    Ok(report)
}

fn install_normal_offer_scene(
    world: &mut World,
    source: &ClassicUiAssets,
    pages: &ClassicHudPageHandles,
    plan: PreparedClassicHud,
    meta: ClassicHudFrameMeta,
) -> HudResult<ClassicHudApplyReport> {
    let Some(normal) = plan.normal_offer.as_ref() else {
        return Err(ClassicHudError::InvalidFrameMeta {
            reason: "Normal installer requires a prepared Normal plan",
        });
    };
    let font_pages = NormalOfferSharedFontPages::new(
        pages
            .image(ClassicUiAssetId::Font16)
            .ok_or(ClassicHudError::MissingAsset {
                id: ClassicUiAssetId::Font16,
            })?
            .clone(),
        pages
            .image(ClassicUiAssetId::Font42)
            .ok_or(ClassicHudError::MissingAsset {
                id: ClassicUiAssetId::Font42,
            })?
            .clone(),
    );
    let anchor = world
        .get_resource::<ClassicHudOverlayAnchor>()
        .copied()
        .ok_or(ClassicHudError::NotInstalled {
            resource: "ClassicHudOverlayAnchor",
        })?;
    let spawned = spawn_normal_offer_ui_with_font_pages_and_anchor(
        world,
        normal,
        source,
        &font_pages,
        anchor,
    )
    .map_err(ClassicHudError::NormalOfferUi)?;
    let (min_z, max_z) = normal_offer_z_bounds(world);
    let normal_line_count = normal_line_count(normal);
    let normal_image_count =
        spawned.icon_images().len() + if spawned.owns_font_images() { 2 } else { 0 };
    let root = spawned.root();
    let report = ClassicHudApplyReport {
        meta,
        screen: ClassicHudScreenKind::NormalOffer,
        root: Some(root),
        sprite_count: spawned.sprite_count(),
        paint_count: plan.paint.len(),
        text_run_count: plan.text_runs.len(),
        opening_card_count: 0,
        normal_card_count: spawned.cards().len(),
        normal_line_count,
        normal_image_count,
        page_image_count: pages.len(),
        min_z,
        max_z,
    };
    let mut runtime =
        world
            .get_resource_mut::<ClassicHudRuntime>()
            .ok_or(ClassicHudError::NotInstalled {
                resource: "ClassicHudRuntime",
            })?;
    runtime.pages = Some(pages.clone());
    runtime.last_accepted = Some(meta);
    runtime.last_error = None;
    runtime.apply_count = runtime.apply_count.saturating_add(1);
    runtime.current = Some(AppliedClassicHud {
        plan,
        root: None,
        entities: Vec::new(),
    });
    runtime.normal_offer = Some(AppliedNormalOfferUi {
        spawned,
        report: report.clone(),
    });
    Ok(report)
}

fn normal_line_count(prepared: &PreparedNormalOffer) -> usize {
    prepared
        .cards()
        .iter()
        .map(|card| {
            card.text()
                .pages()
                .first()
                .map(|page| card.text().page_lines(*page).len())
                .unwrap_or(0)
        })
        .sum()
}

fn normal_offer_z_bounds(world: &mut World) -> (f32, f32) {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for rect in world.query::<&NormalOfferScreenRect>().iter(world) {
        min = min.min(rect.z);
        max = max.max(rect.z);
    }
    if min.is_finite() && max.is_finite() {
        (min, max)
    } else {
        (
            crate::classic::normal_offer_ui::NORMAL_OFFER_UI_Z_BASE,
            crate::classic::normal_offer_ui::NORMAL_OFFER_UI_Z_BASE,
        )
    }
}

fn unchanged_normal_offer_report(
    world: &World,
    previous: Option<ClassicHudFrameMeta>,
    frame: &ClassicHudAcceptedFrame,
    plan: &PreparedClassicHud,
) -> Option<ClassicHudApplyReport> {
    if plan.normal_offer.is_none()
        || world.resource::<ClassicHudRuntime>().last_accepted != previous
    {
        return None;
    }
    let current = world
        .resource::<ClassicHudRuntime>()
        .normal_offer
        .as_ref()?;
    let expected = frame.normal_offer_frame()?;
    if current.spawned.prepared().frame() != expected.as_ref() {
        return None;
    }
    Some(current.report.clone())
}

fn validate_accepted_normal_epoch(
    world: &World,
    frame: &ClassicHudAcceptedFrame,
    plan: &PreparedClassicHud,
) -> HudResult<()> {
    let Some(current) = world.resource::<ClassicHudRuntime>().normal_offer.as_ref() else {
        return Ok(());
    };
    if plan.normal_offer.is_none() {
        return Ok(());
    }
    let current_epoch = current.spawned.prepared().frame().epoch();
    let current_identity = current.spawned.prepared().frame().identity();
    let next = frame
        .normal_offer_frame()
        .ok_or(ClassicHudError::NormalOfferIdentity {
            field: "semantic frame",
        })?;
    let identity = next.identity();
    if current_identity.session() != identity.session()
        || current_identity.generation() != identity.generation()
    {
        // Session/generation changes are handled by the generic frame identity
        // fence and by replacement of the previous scene, not epoch arithmetic.
        return Ok(());
    }
    if next.epoch() > current_epoch {
        return Ok(());
    }
    if next.epoch() < current_epoch {
        return Err(ClassicHudError::StaleNormalOfferEpoch {
            accepted: current_epoch.get(),
            found: next.epoch().get(),
        });
    }

    // A forced authoritative/publication keyframe can legitimately rebind the
    // complete same hand at the same epoch. The canonical hand relation excludes
    // publication snapshot/tick/revision, so require non-regressing values here.
    // Exact payload replay/idempotence is handled before this helper; a different
    // hand at the reused epoch remains a typed rejection.
    let same_hand = d2s_client_api::normal_offer_hand_eq(current.spawned.prepared().frame(), next);
    let publication_advanced = identity.snapshot().seq >= current_identity.snapshot().seq
        && identity.tick() >= current_identity.tick()
        && identity.ui_revision() >= current_identity.ui_revision();
    if same_hand && publication_advanced {
        return Ok(());
    }
    Err(ClassicHudError::StaleNormalOfferEpoch {
        accepted: current_epoch.get(),
        found: next.epoch().get(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct HudEntityCleanup {
    entities: usize,
    normal_images: usize,
}

fn retire_normal_offer(world: &mut World, release_images: bool) -> HudEntityCleanup {
    let Some(applied) = world
        .get_resource_mut::<ClassicHudRuntime>()
        .and_then(|mut runtime| runtime.normal_offer.take())
    else {
        return HudEntityCleanup::default();
    };
    let mut cleanup = HudEntityCleanup::default();
    match despawn_normal_offer_ui(world, &applied.spawned) {
        Ok(report) => cleanup.entities = report.despawned_entities,
        Err(error) => {
            if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                runtime.last_error = Some(error.to_string());
            }
        }
    }
    if release_images {
        match release_normal_offer_ui_images(world, &applied.spawned) {
            Ok(removed) => cleanup.normal_images = removed,
            Err(error) => {
                if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                    runtime.last_error = Some(error.to_string());
                }
            }
        }
    }
    cleanup
}

/// Remove any currently spawned HUD entities/root while keeping installed
/// page image assets cached for recovery. Clears the latched runtime error.
pub fn clear_classic_hud(world: &mut World) -> HudResult<ClassicHudClearReport> {
    if world.get_resource::<ClassicHudRuntime>().is_none() {
        return Err(ClassicHudError::NotInstalled {
            resource: "ClassicHudRuntime",
        });
    }
    let despawned = despawn_applied_hud(world);
    if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
        runtime.last_error = None;
    }
    Ok(ClassicHudClearReport {
        despawned_entities: despawned.entities,
    })
}

/// Explicit full reset: remove every HUD entity and release all owned Bevy
/// assets (ten page images, the shared XP gradient mesh and its material),
/// clearing last accepted identity/error. No orphan image/mesh/material asset
/// remains after this call.
pub fn reset_classic_hud(world: &mut World) -> HudResult<ClassicHudResetReport> {
    if world.get_resource::<ClassicHudRuntime>().is_none() {
        return Err(ClassicHudError::NotInstalled {
            resource: "ClassicHudRuntime",
        });
    }
    let despawned = despawn_applied_hud(world);
    let pages = world
        .get_resource_mut::<ClassicHudRuntime>()
        .and_then(|mut runtime| runtime.pages.take());
    let removed_images = despawned.normal_images
        + match pages {
            Some(pages) => match world.get_resource_mut::<Assets<Image>>() {
                Some(mut images) => pages.release(&mut images),
                None => 0,
            },
            None => 0,
        };
    let (mesh_handle, material_handle) = world
        .get_resource_mut::<ClassicHudRuntime>()
        .map(|mut runtime| (runtime.xp_mesh.take(), runtime.xp_material.take()))
        .unwrap_or((None, None));
    let mut removed_meshes = 0usize;
    if let Some(handle) = mesh_handle
        && let Some(mut meshes) = world.get_resource_mut::<Assets<Mesh>>()
        && meshes.remove(handle.id()).is_some()
    {
        removed_meshes += 1;
    }
    let mut removed_materials = 0usize;
    if let Some(handle) = material_handle
        && let Some(mut materials) = world.get_resource_mut::<Assets<ColorMaterial>>()
        && materials.remove(handle.id()).is_some()
    {
        removed_materials += 1;
    }
    if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
        runtime.pages = None;
        runtime.current = None;
        runtime.last_accepted = None;
        runtime.last_error = None;
        runtime.xp_mesh = None;
        runtime.xp_material = None;
        runtime.apply_count = 0;
    }
    Ok(ClassicHudResetReport {
        despawned_entities: despawned.entities,
        removed_images,
        removed_meshes,
        removed_materials,
    })
}

/// Update the explicit overlay anchor.
///
/// For a non-empty applied HUD, its root/sprites are respawned synchronously
/// at the new anchor with identical prepared layout and no asset
/// reallocation. For an explicitly empty bounded screen (Pause / explicit
/// `None`), neither a root nor paint entities nor page assets exist; the
/// anchor resource is updated while the accepted runtime snapshot/plan is
/// retained untouched, with no asset requirement and no respawn. A
/// non-empty plan without installed page handles is a typed invariant
/// failure that leaves the previous anchor, plan and entities untouched and
/// latches the error.
pub fn set_classic_hud_overlay_anchor(
    world: &mut World,
    anchor: ClassicHudOverlayAnchor,
) -> HudResult<ClassicHudAnchorReport> {
    if world.get_resource::<ClassicHudOverlayAnchor>().is_none() {
        return Err(ClassicHudError::NotInstalled {
            resource: "ClassicHudOverlayAnchor",
        });
    }
    if world.get_resource::<ClassicHudRuntime>().is_none() {
        return Err(ClassicHudError::NotInstalled {
            resource: "ClassicHudRuntime",
        });
    }
    let current_anchor = world
        .get_resource::<ClassicHudOverlayAnchor>()
        .copied()
        .unwrap_or(ClassicHudOverlayAnchor::CALIBRATION);
    if current_anchor == anchor {
        let sprite_count = world
            .resource::<ClassicHudRuntime>()
            .normal_offer
            .as_ref()
            .map(|normal| normal.report.sprite_count)
            .or_else(|| {
                world
                    .get_resource::<ClassicHudRuntime>()
                    .and_then(|runtime| runtime.current.as_ref())
                    .map(|applied| applied.entities.len())
            })
            .unwrap_or(0);
        if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
            runtime.last_error = None;
        }
        return Ok(ClassicHudAnchorReport {
            respawned: false,
            sprite_count,
        });
    }

    // Classify the applied state before mutating anything. Empty bounded
    // screens and the no-HUD state intentionally hold no page image cache,
    // no root and no paint entities, so they only update the anchor resource
    // and retain the accepted runtime snapshot/plan untouched.
    enum AnchorAction {
        UpdateOnly,
        Respawn,
    }
    let action = {
        let runtime =
            world
                .get_resource::<ClassicHudRuntime>()
                .ok_or(ClassicHudError::NotInstalled {
                    resource: "ClassicHudRuntime",
                })?;
        if runtime.normal_offer.is_some() {
            AnchorAction::Respawn
        } else {
            match runtime.current.as_ref() {
                Some(applied) if !applied.plan.paint.is_empty() => AnchorAction::Respawn,
                _ => AnchorAction::UpdateOnly,
            }
        }
    };
    if matches!(action, AnchorAction::Respawn)
        && world
            .get_resource::<ClassicHudRuntime>()
            .and_then(|runtime| runtime.pages.as_ref())
            .is_none()
    {
        // Invariant: `apply_classic_hud_frame` installs page handles before
        // spawning any non-empty plan, and `reset_classic_hud` releases pages
        // only while clearing the applied snapshot. Reaching this branch
        // would mean externally inconsistent runtime state; fail typed and
        // leave anchor/current/entities mutually consistent.
        let error = ClassicHudError::MissingAsset {
            id: ClassicUiAssetId::ControlPanel,
        };
        let message = error.to_string();
        if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
            runtime.last_error = Some(message);
        }
        return Err(error);
    }

    world.insert_resource(anchor);
    match action {
        AnchorAction::UpdateOnly => {
            if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                runtime.last_error = None;
            }
            Ok(ClassicHudAnchorReport {
                respawned: false,
                sprite_count: 0,
            })
        }
        AnchorAction::Respawn => {
            let normal_before = world
                .get_resource::<ClassicHudRuntime>()
                .and_then(|runtime| {
                    runtime
                        .normal_offer
                        .as_ref()
                        .map(|normal| normal.spawned.prepared().frame_arc().clone())
                });
            let applied = world
                .get_resource_mut::<ClassicHudRuntime>()
                .and_then(|mut runtime| runtime.current.take());
            let Some(applied) = applied else {
                return Ok(ClassicHudAnchorReport {
                    respawned: false,
                    sprite_count: 0,
                });
            };
            let pages = world
                .get_resource::<ClassicHudRuntime>()
                .and_then(|runtime| runtime.pages.clone());
            let Some(pages) = pages else {
                // Unreachable after the precondition above (no concurrent
                // mutation is possible in the exclusive `&mut World` call);
                // restore the previous anchor and snapshot rather than
                // dropping accepted state or leaving anchor/entities mismatched.
                world.insert_resource(current_anchor);
                if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                    runtime.current = Some(applied);
                    runtime.last_error = Some(
                        ClassicHudError::MissingAsset {
                            id: ClassicUiAssetId::ControlPanel,
                        }
                        .to_string(),
                    );
                }
                return Err(ClassicHudError::MissingAsset {
                    id: ClassicUiAssetId::ControlPanel,
                });
            };
            let meta = applied.plan.meta;
            if normal_before.is_some() {
                let _ = retire_normal_offer(world, true);
                let source = world
                    .get_resource::<ClassicHudSource>()
                    .map(|source| source.assets.clone())
                    .ok_or(ClassicHudError::NotInstalled {
                        resource: "ClassicHudSource",
                    })?;
                match install_normal_offer_scene(world, &source, &pages, applied.plan, meta) {
                    Ok(report) => {
                        return Ok(ClassicHudAnchorReport {
                            respawned: true,
                            sprite_count: report.sprite_count,
                        });
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                            runtime.last_error = Some(message);
                        }
                        return Err(error);
                    }
                }
            }
            despawn_entities(world, applied.entities);
            if let Some(root) = applied.root {
                let _ = world.despawn(root);
            }
            let xp_handles = xp_gradient_handles(world);
            match spawn_prepared_hud(world, &applied.plan, &pages, xp_handles, anchor) {
                Ok((root, entities)) => {
                    let sprite_count = entities.len();
                    if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                        runtime.current = Some(AppliedClassicHud {
                            plan: applied.plan,
                            root,
                            entities,
                        });
                        runtime.last_error = None;
                    }
                    Ok(ClassicHudAnchorReport {
                        respawned: true,
                        sprite_count,
                    })
                }
                Err(error) => {
                    let message = error.to_string();
                    if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
                        runtime.last_error = Some(message);
                    }
                    Err(error)
                }
            }
        }
    }
}

fn fail_classic_hud_apply(world: &mut World, message: String) {
    despawn_applied_hud(world);
    if let Some(mut runtime) = world.get_resource_mut::<ClassicHudRuntime>() {
        runtime.last_error = Some(message);
    }
}

fn despawn_applied_hud(world: &mut World) -> HudEntityCleanup {
    let mut cleanup = retire_normal_offer(world, true);
    let applied = world
        .get_resource_mut::<ClassicHudRuntime>()
        .and_then(|mut runtime| runtime.current.take());
    let Some(applied) = applied else {
        return cleanup;
    };
    let entities_len = applied.entities.len();
    despawn_entities(world, applied.entities);
    if let Some(root) = applied.root {
        let _ = world.despawn(root);
    }
    cleanup.entities += entities_len + usize::from(applied.root.is_some());
    cleanup
}

fn despawn_entities(world: &mut World, entities: Vec<Entity>) {
    for entity in entities.into_iter().rev() {
        let _ = world.despawn(entity);
    }
}

// ---------------------------------------------------------------------------
// Bevy spawning/syncing
// ---------------------------------------------------------------------------

fn validate_plan_page_handles(
    plan: &PreparedClassicHud,
    pages: &ClassicHudPageHandles,
) -> HudResult<()> {
    for paint in &plan.paint {
        if let ClassicHudPaintKind::SourceSprite { asset, .. } = &paint.kind
            && pages.image(*asset).is_none()
        {
            return Err(ClassicHudError::MissingAsset { id: *asset });
        }
    }
    Ok(())
}

fn ensure_xp_gradient_assets(world: &mut World, plan: &PreparedClassicHud) -> HudResult<()> {
    let Some(gradient) = plan.paint.iter().find_map(|paint| match &paint.kind {
        ClassicHudPaintKind::VerticalGradient { top, bottom } => Some((*top, *bottom)),
        _ => None,
    }) else {
        return Ok(());
    };
    let already = world
        .get_resource::<ClassicHudRuntime>()
        .map(|runtime| runtime.xp_mesh.is_some() && runtime.xp_material.is_some())
        .unwrap_or(false);
    if already {
        return Ok(());
    }
    let mesh = build_xp_gradient_mesh(gradient.0, gradient.1)?;
    let material = ColorMaterial {
        color: Color::WHITE,
        alpha_mode: AlphaMode2d::Blend,
        ..default()
    };
    let mesh_handle = {
        let mut meshes =
            world
                .get_resource_mut::<Assets<Mesh>>()
                .ok_or(ClassicHudError::NotInstalled {
                    resource: "Assets<Mesh>",
                })?;
        meshes.add(mesh)
    };
    let material_handle = {
        let mut materials = world.get_resource_mut::<Assets<ColorMaterial>>().ok_or(
            ClassicHudError::NotInstalled {
                resource: "Assets<ColorMaterial>",
            },
        )?;
        materials.add(material)
    };
    let (old_mesh, old_material) = {
        let mut runtime =
            world
                .get_resource_mut::<ClassicHudRuntime>()
                .ok_or(ClassicHudError::NotInstalled {
                    resource: "ClassicHudRuntime",
                })?;
        (
            runtime.xp_mesh.replace(mesh_handle),
            runtime.xp_material.replace(material_handle),
        )
    };
    if let Some(old) = old_mesh
        && let Some(mut meshes) = world.get_resource_mut::<Assets<Mesh>>()
    {
        meshes.remove(old.id());
    }
    if let Some(old) = old_material
        && let Some(mut materials) = world.get_resource_mut::<Assets<ColorMaterial>>()
    {
        materials.remove(old.id());
    }
    Ok(())
}

fn xp_gradient_handles(world: &World) -> Option<(Handle<Mesh>, Handle<ColorMaterial>)> {
    let runtime = world.get_resource::<ClassicHudRuntime>()?;
    Some((runtime.xp_mesh.clone()?, runtime.xp_material.clone()?))
}

fn build_xp_gradient_mesh(top: ClassicUiRgba, bottom: ClassicUiRgba) -> HudResult<Mesh> {
    let to_linear = |color: ClassicUiRgba| -> [f32; 4] {
        let linear = Color::srgba_u8(color.r, color.g, color.b, color.a).to_linear();
        [linear.red, linear.green, linear.blue, linear.alpha]
    };
    let top_linear = to_linear(top);
    let bottom_linear = to_linear(bottom);
    let positions = vec![
        [-0.5, -0.5, 0.0],
        [0.5, -0.5, 0.0],
        [-0.5, 0.5, 0.0],
        [0.5, 0.5, 0.0],
    ];
    let colors = vec![bottom_linear, bottom_linear, top_linear, top_linear];
    let indices = vec![0u32, 1, 2, 2, 1, 3];
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        VertexAttributeValues::Float32x3(positions),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_COLOR,
        VertexAttributeValues::Float32x4(colors),
    );
    mesh.insert_indices(Indices::U32(indices));
    Ok(mesh)
}

fn sprite_tint_color(tint: ClassicHudTint) -> Color {
    match tint {
        ClassicHudTint::Source => Color::WHITE,
        ClassicHudTint::Palette(color) => Color::srgba_u8(color.r, color.g, color.b, color.a),
    }
}

fn spawn_prepared_hud(
    world: &mut World,
    plan: &PreparedClassicHud,
    pages: &ClassicHudPageHandles,
    xp_handles: Option<(Handle<Mesh>, Handle<ColorMaterial>)>,
    anchor: ClassicHudOverlayAnchor,
) -> HudResult<(Option<Entity>, Vec<Entity>)> {
    if plan.paint.is_empty() {
        return Ok((None, Vec::new()));
    }
    for paint in &plan.paint {
        match &paint.kind {
            ClassicHudPaintKind::SourceSprite { asset, .. } => {
                if pages.image(*asset).is_none() {
                    return Err(ClassicHudError::MissingAsset { id: *asset });
                }
            }
            ClassicHudPaintKind::SolidColor { .. } => {}
            ClassicHudPaintKind::VerticalGradient { .. } => {
                if xp_handles.is_none() {
                    return Err(ClassicHudError::NotInstalled {
                        resource: "XP gradient material",
                    });
                }
            }
        }
    }
    let root_translation = anchor.root_translation();
    let root_transform = Transform::from_xyz(
        root_translation[0],
        root_translation[1],
        root_translation[2],
    );
    let root_global = GlobalTransform::from(root_transform);
    let root = world
        .spawn((
            ClassicHudRoot,
            ClassicHudMarker,
            // Visibility's required components install the inherited/view
            // visibility expected by Bevy's parent validator and propagation
            // systems on every real HUD child before their first update.
            Visibility::default(),
            root_transform,
            root_global,
        ))
        .id();
    let mut entities = Vec::with_capacity(plan.paint.len());
    for paint in &plan.paint {
        let local = classic_hud_local_translation(paint.rect, paint.z)?;
        let world_translation = classic_hud_world_translation(anchor, paint.rect, paint.z)?;
        let local_transform = Transform::from_xyz(local[0], local[1], local[2]);
        let world_transform = Transform::from_xyz(
            world_translation[0],
            world_translation[1],
            world_translation[2],
        );
        let world_global = GlobalTransform::from(world_transform);
        let info = ClassicHudSpriteInfo {
            paint: paint.clone(),
        };
        let entity = match &paint.kind {
            ClassicHudPaintKind::SourceSprite {
                asset,
                source,
                tint,
            } => {
                let handle = pages
                    .image(*asset)
                    .ok_or(ClassicHudError::MissingAsset { id: *asset })?;
                let mut sprite = Sprite::from_image(handle.clone());
                sprite.rect = Some(Rect::new(
                    source.x as f32,
                    source.y as f32,
                    (source.x + source.width) as f32,
                    (source.y + source.height) as f32,
                ));
                sprite.custom_size =
                    Some(Vec2::new(paint.rect.width as f32, paint.rect.height as f32));
                sprite.color = sprite_tint_color(*tint);
                sprite.alpha_mode = SpriteAlphaMode::Blend;
                world
                    .spawn((
                        sprite,
                        local_transform,
                        world_global,
                        ChildOf(root),
                        ClassicHudMarker,
                        info,
                    ))
                    .id()
            }
            ClassicHudPaintKind::SolidColor { color } => {
                let mut sprite = Sprite::from_color(
                    Color::srgba_u8(color.r, color.g, color.b, color.a),
                    Vec2::new(paint.rect.width as f32, paint.rect.height as f32),
                );
                sprite.alpha_mode = SpriteAlphaMode::Blend;
                world
                    .spawn((
                        sprite,
                        local_transform,
                        world_global,
                        ChildOf(root),
                        ClassicHudMarker,
                        info,
                    ))
                    .id()
            }
            ClassicHudPaintKind::VerticalGradient { .. } => {
                let (mesh_handle, material_handle) =
                    xp_handles.clone().ok_or(ClassicHudError::NotInstalled {
                        resource: "XP gradient material",
                    })?;
                // The child `Transform` is local to `ClassicHudRoot` (which
                // already carries the overlay anchor translation), exactly
                // like the source/solid sprite branches above. The immediate
                // `GlobalTransform` is the anchor-composed world-space
                // transform, so the first rendered frame and every later
                // propagation pass agree instead of applying the anchor
                // twice.
                let scale = Vec3::new(paint.rect.width as f32, paint.rect.height as f32, 1.0);
                let local_transform = local_transform.with_scale(scale);
                let world_transform = Transform::from_xyz(
                    world_translation[0],
                    world_translation[1],
                    world_translation[2],
                )
                .with_scale(scale);
                let global = GlobalTransform::from(world_transform);
                world
                    .spawn((
                        Mesh2d(mesh_handle),
                        MeshMaterial2d(material_handle),
                        local_transform,
                        global,
                        ChildOf(root),
                        ClassicHudMarker,
                        info,
                    ))
                    .id()
            }
        };
        entities.push(entity);
    }
    Ok((Some(root), entities))
}

fn sync_classic_hud_anchor_from_camera(world: &mut World) {
    if world.get_resource::<ClassicHudOverlayAnchor>().is_none() {
        return;
    }
    let camera_translation = {
        let mut query = world.query_filtered::<&Transform, With<Camera2d>>();
        let mut iter = query.iter(world);
        let first = iter.next().copied();
        let second = iter.next().copied();
        match (first, second) {
            (Some(transform), None) => Some(transform.translation),
            _ => None,
        }
    };
    let Some(translation) = camera_translation else {
        return;
    };
    let Ok(anchor) = ClassicHudOverlayAnchor::from_camera_translation([
        translation.x,
        translation.y,
        translation.z,
    ]) else {
        return;
    };
    let current = world.get_resource::<ClassicHudOverlayAnchor>().copied();
    if current == Some(anchor) {
        return;
    }
    if let Err(error) = set_classic_hud_overlay_anchor(world, anchor) {
        // Explicitly surface an anchor-sync rejection instead of dropping it;
        // the setter already latched the same typed error on the runtime and
        // kept the previous anchor/plan/entities mutually consistent.
        error!("classic HUD camera anchor sync failed: {error}");
    }
}

fn drain_classic_hud_inbox(world: &mut World) {
    let frames = {
        let Some(mut inbox) = world.get_resource_mut::<ClassicHudInbox>() else {
            return;
        };
        let mut frames = Vec::with_capacity(inbox.len());
        while let Some(frame) = inbox.pop_front() {
            frames.push(frame);
        }
        frames
    };
    for frame in frames {
        let _ = apply_classic_hud_frame(world, frame);
    }
}

// ---------------------------------------------------------------------------
// Compile-time sanity anchors
// ---------------------------------------------------------------------------

const _: () = {
    assert!(CLASSIC_HUD_Z_BASE + MAX_CLASSIC_HUD_PAINT_ITEMS as f32 * CLASSIC_HUD_Z_STEP < 1000.0);
    assert!(CLASSIC_HUD_Z_BASE > 50.0);
    assert!(ClassicUiLayout::LOGICAL_WIDTH == 800);
    assert!(ClassicUiLayout::LOGICAL_HEIGHT == 600);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_number_formatting_is_deterministic() {
        assert_eq!(format_source_grouped_u64(0), "0");
        assert_eq!(format_source_grouped_u64(999), "999");
        assert_eq!(format_source_grouped_u64(1_000), "1,000");
        assert_eq!(format_source_grouped_u64(1_234_567), "1,234,567");
        assert_eq!(format_source_life_value(80), "80");
        assert_eq!(format_source_life_value(1_000), "1,000");
        assert_eq!(format_source_life_value(12_345), "12.35k");
        assert_eq!(format_source_life_value(1_000_000), "1M");
    }

    #[test]
    fn crop_validator_rejects_out_of_bounds() {
        let page = PixelSize::new(480, 288);
        assert!(
            validate_classic_hud_crop(
                ClassicUiAssetId::SkillIconsSor,
                URect::new(432, 240, 48, 48),
                page
            )
            .is_ok()
        );
        assert!(matches!(
            validate_classic_hud_crop(
                ClassicUiAssetId::SkillIconsSor,
                URect::new(480, 0, 48, 48),
                page
            ),
            Err(ClassicHudError::CropOutOfBounds { .. })
        ));
        assert!(matches!(
            validate_classic_hud_crop(
                ClassicUiAssetId::SkillIconsSor,
                URect::new(0, 0, 0, 48),
                page
            ),
            Err(ClassicHudError::CropOutOfBounds { .. })
        ));
    }

    #[test]
    fn logical_translation_flips_image_down_y_explicitly() {
        // Logical top-left 1x1 center is (0.5, 0.5) logical -> local
        // (-399.5, 299.5); bottom-right center (799.5, 599.5) -> (399.5, -299.5).
        let top_left =
            classic_hud_local_translation(ClassicHudRect::new(0, 0, 1, 1), 500.0).unwrap();
        assert_eq!(top_left, [-399.5, 299.5, 500.0]);
        let bottom_right =
            classic_hud_local_translation(ClassicHudRect::new(799, 599, 1, 1), 500.0).unwrap();
        assert_eq!(bottom_right, [399.5, -299.5, 500.0]);
        let panel = classic_hud_local_translation(
            ClassicHudRect::from_urect(ClassicUiLayout::CONTROL_PANEL_RECT),
            500.0,
        )
        .unwrap();
        assert_eq!(panel, [0.0, -248.0, 500.0]);
    }
}
