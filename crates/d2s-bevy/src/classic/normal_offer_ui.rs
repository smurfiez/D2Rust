//! Immutable Bevy `World` scene construction for prepared Normal offers.
//!
//! This is a Sprite-based Classic scene, not `UiScreen`, a `Node` tree, a
//! gameplay controller or renderer acceptance. It deliberately shares the
//! existing HUD approach: direct `World` entities, `Sprite`/`Transform`/
//! `ChildOf`, source bitmap-font glyph crops and `image_from_rgba8` images.
//!
//! All frame/page/text/icon validation and image construction completes before
//! the first world mutation. Missing `Assets<Image>`, an existing root, an
//! invalid page or any failed preparation returns a typed error with no scene
//! or newly inserted images. [`NormalOfferUiAction`] values are view-only
//! facts. They are never client/game commands and emit no global events.

use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU8;
use std::sync::Arc;

use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::sprite::{Anchor, SpriteAlphaMode};
use d2s_classic_assets::URect;
use d2s_classic_assets::ui::{
    CLASSIC_UI_SKILL_ICON_SIZE, ClassicUiAssets, ClassicUiFontKind, ClassicUiRgba,
};
use d2s_client_api::normal_offer::{
    NormalOfferApplication, NormalOfferCardContent, NormalOfferCardKey, NormalOfferCardSupport,
    NormalOfferCardVisual, NormalOfferContentUnsupported, NormalOfferEpoch, NormalOfferFrame,
    NormalOfferIdentity, NormalOfferPosition, NormalOfferSkipAvailability, NormalOfferTextRole,
};

use crate::classic::hud::{CLASSIC_HUD_SHADOW_RGBA, ClassicHudOverlayAnchor, ClassicHudRect};
use crate::classic::normal_offer::{
    NORMAL_OFFER_CARD_BACKGROUND_RGBA, NORMAL_OFFER_OVERLAY_DIM_RGBA, NormalOfferIntentFacts,
    NormalOfferPageCursor, NormalOfferPageCursorError, PreparedNormalOffer,
};
use crate::classic::normal_offer_assets::NormalOfferImagePageId;
use crate::classic::normal_offer_pixels::{NormalOfferPixelError, rasterize_normal_offer_icon};
use crate::classic::normal_offer_text::NormalOfferTextBreak;
use crate::classic::scene::image_from_rgba8;

pub const NORMAL_OFFER_UI_Z_BASE: f32 = 700.0;
pub const NORMAL_OFFER_UI_Z_STEP: f32 = 0.001;

/// Only supported selection posture versus explicit inspection. Neither value
/// executes or authorizes an offer selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCardInteraction {
    Selectable,
    InspectOnly,
}

/// View-only action facts published on local entities. Parent adapters may
/// later read these typed values and independently validate client intents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferUiAction {
    FocusCard {
        identity: NormalOfferIdentity,
        epoch: NormalOfferEpoch,
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        interaction: NormalOfferCardInteraction,
    },
    NextPage {
        cursor: NormalOfferPageCursor,
        key: NormalOfferCardKey,
    },
    PreviousPage {
        cursor: NormalOfferPageCursor,
        key: NormalOfferCardKey,
    },
    Skip {
        identity: NormalOfferIdentity,
        epoch: NormalOfferEpoch,
        remaining: NonZeroU8,
    },
}

#[derive(Component, Clone, Debug)]
pub struct NormalOfferUiRoot {
    frame: Arc<NormalOfferFrame>,
}

impl NormalOfferUiRoot {
    pub fn frame(&self) -> &NormalOfferFrame {
        &self.frame
    }

    pub fn identity(&self) -> NormalOfferIdentity {
        self.frame.identity()
    }

    pub fn epoch(&self) -> NormalOfferEpoch {
        self.frame.epoch()
    }
}

#[derive(Component, Clone, Debug)]
pub struct NormalOfferCardRoot {
    facts: NormalOfferIntentFacts,
    visual: NormalOfferCardVisual,
    page_cursor: NormalOfferPageCursor,
    rect: ClassicHudRect,
}

impl NormalOfferCardRoot {
    pub fn facts(&self) -> NormalOfferIntentFacts {
        self.facts
    }

    pub fn position(&self) -> NormalOfferPosition {
        self.facts.position()
    }

    pub fn key(&self) -> NormalOfferCardKey {
        self.facts.key()
    }

    pub fn application(&self) -> NormalOfferApplication {
        self.facts.application()
    }

    pub fn support(&self) -> NormalOfferCardSupport {
        self.facts.support()
    }

    pub fn visual(&self) -> NormalOfferCardVisual {
        self.visual
    }

    pub fn selectable(&self) -> bool {
        self.facts.selectable()
    }

    pub fn page_cursor(&self) -> NormalOfferPageCursor {
        self.page_cursor
    }

    pub fn rect(&self) -> ClassicHudRect {
        self.rect
    }
}

/// Focus fact is local to a card root, never a button press side effect.
#[derive(Component, Clone, Debug)]
pub struct NormalOfferCardButton {
    action: NormalOfferUiAction,
}

impl NormalOfferCardButton {
    pub fn action(&self) -> &NormalOfferUiAction {
        &self.action
    }
}

#[derive(Component, Clone, Debug)]
pub struct NormalOfferPageButton {
    action: NormalOfferUiAction,
}

impl NormalOfferPageButton {
    pub fn action(&self) -> &NormalOfferUiAction {
        &self.action
    }
}

#[derive(Component, Clone, Debug)]
pub struct NormalOfferSkipButton {
    action: NormalOfferUiAction,
}

impl NormalOfferSkipButton {
    pub fn action(&self) -> &NormalOfferUiAction {
        &self.action
    }
}

/// Immutable number label: the text is just `1`/`2`/`3`; canonical selection
/// identity remains its position and card key, never the label string.
#[derive(Component, Clone, Debug)]
pub struct NormalOfferHotkeyLabel {
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    text: &'static str,
}

impl NormalOfferHotkeyLabel {
    pub fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub fn text(&self) -> &'static str {
        self.text
    }
}

/// One complete logical line, independent of whether it has visible glyphs.
#[derive(Component, Clone, Debug)]
pub struct NormalOfferUiTextLine {
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    page_index: usize,
    text: String,
    color: ClassicUiRgba,
    source_range: std::ops::Range<usize>,
    break_kind: NormalOfferTextBreak,
    rect: ClassicHudRect,
}

impl NormalOfferUiTextLine {
    pub fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub fn role(&self) -> NormalOfferTextRole {
        self.role
    }

    pub fn page_index(&self) -> usize {
        self.page_index
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn color(&self) -> ClassicUiRgba {
        self.color
    }

    pub fn source_range(&self) -> std::ops::Range<usize> {
        self.source_range.clone()
    }

    pub fn break_kind(&self) -> NormalOfferTextBreak {
        self.break_kind
    }

    pub fn rect(&self) -> ClassicHudRect {
        self.rect
    }
}

#[derive(Component, Clone, Debug)]
pub struct NormalOfferUiGlyph {
    font: ClassicUiFontKind,
    code: u8,
    source: URect,
    rect: ClassicHudRect,
    shadow: bool,
}

impl NormalOfferUiGlyph {
    pub fn font(&self) -> ClassicUiFontKind {
        self.font
    }

    pub fn code(&self) -> u8 {
        self.code
    }

    pub fn source(&self) -> URect {
        self.source
    }

    pub fn rect(&self) -> ClassicHudRect {
        self.rect
    }

    pub fn shadow(&self) -> bool {
        self.shadow
    }
}

#[derive(Component, Clone, Debug)]
pub struct NormalOfferUiIcon {
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    page: NormalOfferImagePageId,
    image: Handle<Image>,
    rect: ClassicHudRect,
}

impl NormalOfferUiIcon {
    pub fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub fn page(&self) -> NormalOfferImagePageId {
        self.page
    }

    pub fn image(&self) -> &Handle<Image> {
        &self.image
    }

    pub fn rect(&self) -> ClassicHudRect {
        self.rect
    }
}

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct NormalOfferScreenRect {
    pub rect: ClassicHudRect,
    pub z: f32,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalOfferSolidKind {
    Backdrop,
    CardBackground(NormalOfferPosition),
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOfferUiSolid(pub NormalOfferSolidKind);

#[derive(Component, Clone, Debug)]
pub struct NormalOfferHeading;

#[derive(Clone, Debug)]
pub struct NormalOfferSharedFontPages {
    font16: Handle<Image>,
    font42: Handle<Image>,
}

impl NormalOfferSharedFontPages {
    pub fn new(font16: Handle<Image>, font42: Handle<Image>) -> Self {
        Self { font16, font42 }
    }

    pub fn font16(&self) -> &Handle<Image> {
        &self.font16
    }

    pub fn font42(&self) -> &Handle<Image> {
        &self.font42
    }
}

/// Read-only return/state record. The full prepared frame remains immutable
/// and no selected card is chosen implicitly by scene creation.
#[derive(Clone, Debug)]
pub struct SpawnedNormalOfferUi {
    root: Entity,
    cards: [Entity; 3],
    prepared: PreparedNormalOffer,
    page_cursors: [NormalOfferPageCursor; 3],
    font_pages: BTreeMap<ClassicUiFontKind, Handle<Image>>,
    icon_images: [Handle<Image>; 3],
    sprite_count: usize,
    owns_font_images: bool,
}

impl SpawnedNormalOfferUi {
    pub fn root(&self) -> Entity {
        self.root
    }

    pub fn cards(&self) -> &[Entity; 3] {
        &self.cards
    }

    pub fn prepared(&self) -> &PreparedNormalOffer {
        &self.prepared
    }

    pub fn focus(&self) -> Option<NormalOfferPosition> {
        None
    }

    pub fn page_cursors(&self) -> &[NormalOfferPageCursor; 3] {
        &self.page_cursors
    }

    pub fn font_page(&self, font: ClassicUiFontKind) -> Option<&Handle<Image>> {
        self.font_pages.get(&font)
    }

    pub fn icon_images(&self) -> &[Handle<Image>; 3] {
        &self.icon_images
    }

    pub fn sprite_count(&self) -> usize {
        self.sprite_count
    }

    pub fn owns_font_images(&self) -> bool {
        self.owns_font_images
    }
}

#[derive(Clone, Debug)]
pub struct NormalOfferUiCleanupReport {
    pub root: Entity,
    pub despawned_entities: usize,
}

/// Remove the complete entity tree for one owned root, including every card,
/// line and glyph. The frame fence prevents deleting a newer replacement root.
pub fn despawn_normal_offer_ui(
    world: &mut World,
    spawned: &SpawnedNormalOfferUi,
) -> Result<NormalOfferUiCleanupReport, NormalOfferUiError> {
    let root = spawned.root;
    let owned = world
        .get::<NormalOfferUiRoot>(root)
        .is_some_and(|installed| {
            Arc::ptr_eq(&installed.frame, spawned.prepared.frame_arc())
                && installed.identity() == spawned.prepared.frame().identity()
                && installed.epoch() == spawned.prepared.frame().epoch()
        });
    if !owned {
        return Err(NormalOfferUiError::MissingRoot { root });
    }
    let mut pending = vec![root];
    let mut ordered = Vec::new();
    while let Some(entity) = pending.pop() {
        ordered.push(entity);
        if let Some(children) = world.get::<Children>(entity) {
            pending.extend(children.iter());
        }
    }
    for entity in ordered.iter().rev().copied() {
        let _ = world.despawn(entity);
    }
    Ok(NormalOfferUiCleanupReport {
        root,
        despawned_entities: ordered.len(),
    })
}

/// Release per-offer icon images and any font pages inserted by the standalone
/// factory. Shared Classic font pages are never released by this function.
pub fn release_normal_offer_ui_images(
    world: &mut World,
    spawned: &SpawnedNormalOfferUi,
) -> Result<usize, NormalOfferUiError> {
    let mut images = world
        .get_resource_mut::<Assets<Image>>()
        .ok_or(NormalOfferUiError::MissingImageAssets)?;
    let mut removed = 0usize;
    for handle in spawned.icon_images.iter() {
        if images.remove(handle.id()).is_some() {
            removed += 1;
        }
    }
    if spawned.owns_font_images {
        for handle in spawned.font_pages.values() {
            if images.remove(handle.id()).is_some() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn validate_shared_font_page(
    world: &World,
    resources: &ClassicUiAssets,
    handle: &Handle<Image>,
    kind: ClassicUiFontKind,
) -> Result<(), NormalOfferUiError> {
    let texture = resources.texture(kind.asset());
    let Some(image) = world
        .get_resource::<Assets<Image>>()
        .and_then(|images| images.get(handle.id()))
    else {
        return Err(NormalOfferUiError::Image {
            subject: format!("shared {kind:?} page is not present in Assets<Image>"),
        });
    };
    let sampler_matches = match &image.sampler {
        ImageSampler::Descriptor(descriptor) => *descriptor == ImageSamplerDescriptor::nearest(),
        _ => false,
    };
    if image.width() != texture.size().width
        || image.height() != texture.size().height
        || image.texture_descriptor.format
            != bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
        || image.data.as_deref() != Some(texture.image().pixels())
        || !sampler_matches
    {
        return Err(NormalOfferUiError::Image {
            subject: format!("shared {kind:?} page does not match the validated source"),
        });
    }
    Ok(())
}

#[derive(Debug)]
pub enum NormalOfferUiError {
    MissingImageAssets,
    RootAlreadyInstalled {
        root: Entity,
    },
    InvalidPrepared {
        reason: String,
    },
    UnsupportedContent {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        reason: NormalOfferContentUnsupported,
    },
    Page(NormalOfferPageCursorError),
    Pixels(NormalOfferPixelError),
    Image {
        subject: String,
    },
    Glyph {
        subject: String,
    },
    Geometry {
        subject: &'static str,
        rect: ClassicHudRect,
    },
    MissingRoot {
        root: Entity,
    },
}

impl fmt::Display for NormalOfferUiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingImageAssets => write!(f, "Assets<Image> is unavailable"),
            Self::RootAlreadyInstalled { root } => {
                write!(f, "Normal-offer root {root:?} is already installed")
            }
            Self::InvalidPrepared { reason } => write!(f, "invalid prepared offer: {reason}"),
            Self::UnsupportedContent {
                position,
                key,
                reason,
            } => write!(
                f,
                "unsupported content at {position:?} for {key:?}: {reason:?}"
            ),
            Self::Page(error) => write!(f, "invalid local page cursor: {error}"),
            Self::Pixels(error) => write!(f, "icon rasterization failed: {error}"),
            Self::Image { subject } => write!(f, "Classic image preparation failed: {subject}"),
            Self::Glyph { subject } => write!(f, "Classic glyph preparation failed: {subject}"),
            Self::Geometry { subject, rect } => {
                write!(f, "invalid {subject} geometry: {rect:?}")
            }
            Self::MissingRoot { root } => write!(f, "Normal-offer root {root:?} is missing"),
        }
    }
}

impl std::error::Error for NormalOfferUiError {}

impl From<NormalOfferPageCursorError> for NormalOfferUiError {
    fn from(value: NormalOfferPageCursorError) -> Self {
        Self::Page(value)
    }
}

impl From<NormalOfferPixelError> for NormalOfferUiError {
    fn from(value: NormalOfferPixelError) -> Self {
        Self::Pixels(value)
    }
}

/// Build one completely new root and exactly three ordered card roots. No
/// existing HUD entity/resource is changed and no camera is spawned.
pub fn spawn_normal_offer_ui(
    world: &mut World,
    prepared: &PreparedNormalOffer,
    resources: &ClassicUiAssets,
) -> Result<SpawnedNormalOfferUi, NormalOfferUiError> {
    spawn_normal_offer_ui_impl(
        world,
        prepared,
        resources,
        None,
        ClassicHudOverlayAnchor::CALIBRATION,
    )
}

/// Install an offer using already validated shared Classic font pages. Those
/// handles are borrowed, never released by this scene's image cleanup.
pub fn spawn_normal_offer_ui_with_font_pages(
    world: &mut World,
    prepared: &PreparedNormalOffer,
    resources: &ClassicUiAssets,
    font_pages: &NormalOfferSharedFontPages,
) -> Result<SpawnedNormalOfferUi, NormalOfferUiError> {
    spawn_normal_offer_ui_impl(
        world,
        prepared,
        resources,
        Some(font_pages),
        ClassicHudOverlayAnchor::CALIBRATION,
    )
}

/// Install using validated shared font pages and the actual Classic HUD anchor.
/// The anchor is applied once at the root; all child glyphs and icons retain
/// their already-computed local image-down-coordinate translations.
pub fn spawn_normal_offer_ui_with_font_pages_and_anchor(
    world: &mut World,
    prepared: &PreparedNormalOffer,
    resources: &ClassicUiAssets,
    font_pages: &NormalOfferSharedFontPages,
    anchor: ClassicHudOverlayAnchor,
) -> Result<SpawnedNormalOfferUi, NormalOfferUiError> {
    spawn_normal_offer_ui_impl(world, prepared, resources, Some(font_pages), anchor)
}

fn spawn_normal_offer_ui_impl(
    world: &mut World,
    prepared: &PreparedNormalOffer,
    resources: &ClassicUiAssets,
    shared_font_pages: Option<&NormalOfferSharedFontPages>,
    anchor: ClassicHudOverlayAnchor,
) -> Result<SpawnedNormalOfferUi, NormalOfferUiError> {
    if !world.contains_resource::<Assets<Image>>() {
        return Err(NormalOfferUiError::MissingImageAssets);
    }
    if let Some(shared) = shared_font_pages {
        validate_shared_font_page(world, resources, shared.font16(), ClassicUiFontKind::Font16)?;
        validate_shared_font_page(world, resources, shared.font42(), ClassicUiFontKind::Font42)?;
    }
    let existing = {
        let mut query = world.query_filtered::<Entity, With<NormalOfferUiRoot>>();
        query.iter(world).next()
    };
    if let Some(root) = existing {
        return Err(NormalOfferUiError::RootAlreadyInstalled { root });
    }
    prepared
        .frame()
        .validate()
        .map_err(|error| NormalOfferUiError::InvalidPrepared {
            reason: error.to_string(),
        })?;
    for card in prepared.frame().offers() {
        if let NormalOfferCardContent::Unsupported(reason) = card.content() {
            return Err(NormalOfferUiError::UnsupportedContent {
                position: card.position(),
                key: card.key(),
                reason: *reason,
            });
        }
    }

    let mut page_cursors = Vec::with_capacity(3);
    let mut card_plans = Vec::with_capacity(3);
    let mut total_sprites = 1usize;
    for card in prepared.cards() {
        let position = card.position();
        let cursor = NormalOfferPageCursor::first(prepared.frame(), position);
        let page = prepared.page(&cursor)?;
        let lines = page
            .viewport_lines()
            .into_iter()
            .map(|viewport| {
                let line = viewport.line();
                let glyphs = plan_text(
                    resources,
                    ClassicUiFontKind::Font16,
                    line.text(),
                    viewport.rect(),
                    line.color(),
                    false,
                )?;
                total_sprites += glyphs.len();
                Ok(NormalOfferLinePlan {
                    info: NormalOfferUiTextLine {
                        position,
                        key: card.key(),
                        role: line.role(),
                        page_index: page.page().index(),
                        text: line.text().to_string(),
                        color: line.color(),
                        source_range: line.source_range(),
                        break_kind: line.break_kind(),
                        rect: viewport.rect(),
                    },
                    glyphs,
                })
            })
            .collect::<Result<Vec<_>, NormalOfferUiError>>()?;
        let next = cursor
            .next(prepared)
            .ok()
            .map(|next_cursor| NormalOfferUiAction::NextPage {
                cursor: next_cursor,
                key: card.key(),
            });
        let previous = cursor.previous(prepared).ok().map(|previous_cursor| {
            NormalOfferUiAction::PreviousPage {
                cursor: previous_cursor,
                key: card.key(),
            }
        });
        let icon = card.icon();
        let pixels = rasterize_normal_offer_icon(icon)?;
        let image = image_from_rgba8(48, 48, pixels.into_rgba8().into_vec()).map_err(|error| {
            NormalOfferUiError::Image {
                subject: error.to_string(),
            }
        })?;
        total_sprites += 2; // Card background and icon; hotkey glyphs are below.
        let key_glyphs = plan_text(
            resources,
            ClassicUiFontKind::Font16,
            card.key_line().text(),
            card.key_line().rect(),
            card.key_line().color(),
            false,
        )?;
        total_sprites += key_glyphs.len();
        let focus = NormalOfferUiAction::FocusCard {
            identity: prepared.frame().identity(),
            epoch: prepared.frame().epoch(),
            position,
            key: card.key(),
            interaction: if card.facts().selectable() {
                NormalOfferCardInteraction::Selectable
            } else {
                NormalOfferCardInteraction::InspectOnly
            },
        };
        page_cursors.push(cursor);
        card_plans.push(CardScenePlan {
            root: NormalOfferCardRoot {
                facts: card.facts(),
                visual: card.visual(),
                page_cursor: cursor,
                rect: card.rect(),
            },
            focus,
            key_glyphs,
            icon_image: image,
            lines,
            next,
            previous,
        });
    }
    let card_plans: [CardScenePlan; 3] =
        card_plans
            .try_into()
            .map_err(|_| NormalOfferUiError::InvalidPrepared {
                reason: "prepared hand does not contain exactly three cards".to_string(),
            })?;
    let page_cursors: [NormalOfferPageCursor; 3] =
        page_cursors
            .try_into()
            .map_err(|_| NormalOfferUiError::InvalidPrepared {
                reason: "prepared hand does not contain exactly three page cursors".to_string(),
            })?;
    let heading_glyphs = plan_heading(resources, prepared)?;
    total_sprites += heading_glyphs.len();
    if total_sprites > 999 {
        return Err(NormalOfferUiError::InvalidPrepared {
            reason: format!("Sprite budget exceeded: {total_sprites}"),
        });
    }

    let font16_image = font_image(resources, ClassicUiFontKind::Font16)?;
    let font42_image = font_image(resources, ClassicUiFontKind::Font42)?;
    let skip = match prepared.frame().controls().skip_availability() {
        NormalOfferSkipAvailability::Available { remaining } => Some(NormalOfferUiAction::Skip {
            identity: prepared.frame().identity(),
            epoch: prepared.frame().epoch(),
            remaining,
        }),
        NormalOfferSkipAvailability::Exhausted => None,
    };

    // Every fallible operation above this comment is complete. Resource and
    // hierarchy operations below cannot return partial errors.
    let (font16, font42, icon_images) = {
        let mut images = world
            .get_resource_mut::<Assets<Image>>()
            .ok_or(NormalOfferUiError::MissingImageAssets)?;
        let (font16, font42) = match shared_font_pages {
            Some(shared) => (shared.font16().clone(), shared.font42().clone()),
            None => (images.add(font16_image), images.add(font42_image)),
        };
        let icons: [Handle<Image>; 3] =
            std::array::from_fn(|index| images.add(card_plans[index].icon_image.clone()));
        (font16, font42, icons)
    };
    let owns_font_images = shared_font_pages.is_none();
    let mut font_pages = BTreeMap::new();
    font_pages.insert(ClassicUiFontKind::Font16, font16);
    font_pages.insert(ClassicUiFontKind::Font42, font42);
    let [x, y, z] = anchor.root_translation();
    let root_transform = Transform::from_xyz(x, y, z);
    let root = world
        .spawn((
            NormalOfferUiRoot {
                frame: Arc::clone(prepared.frame_arc()),
            },
            Visibility::default(),
            root_transform,
            GlobalTransform::from(root_transform),
        ))
        .id();
    let mut z = ZOrder::new();
    spawn_solid(
        world,
        root,
        prepared.overlay_rect(),
        NORMAL_OFFER_OVERLAY_DIM_RGBA,
        &mut z,
        NormalOfferSolidKind::Backdrop,
    );
    let heading = spawn_node(world, root);
    world.entity_mut(heading).insert(NormalOfferHeading);
    spawn_glyphs(world, heading, &heading_glyphs, &font_pages, &mut z);
    let mut card_entities = Vec::with_capacity(3);
    for (index, plan) in card_plans.iter().enumerate() {
        let card_root = world
            .spawn((
                plan.root.clone(),
                NormalOfferCardButton {
                    action: plan.focus.clone(),
                },
                Visibility::default(),
                Transform::default(),
                GlobalTransform::default(),
                ChildOf(root),
            ))
            .id();
        card_entities.push(card_root);
        spawn_solid(
            world,
            card_root,
            plan.root.rect,
            NORMAL_OFFER_CARD_BACKGROUND_RGBA,
            &mut z,
            NormalOfferSolidKind::CardBackground(plan.root.position()),
        );
        let label = spawn_node(world, card_root);
        world.entity_mut(label).insert(NormalOfferHotkeyLabel {
            position: plan.root.position(),
            key: plan.root.key(),
            text: plan.root.facts.input_key().label(),
        });
        spawn_glyphs(world, label, &plan.key_glyphs, &font_pages, &mut z);
        let icon_rect = plan.root.facts.position().index();
        let card = &prepared.cards()[icon_rect];
        spawn_icon(world, card_root, &icon_images[index], card, &mut z);
        for line in &plan.lines {
            let line_entity = world
                .spawn((
                    line.info.clone(),
                    Visibility::default(),
                    Transform::default(),
                    GlobalTransform::default(),
                    ChildOf(card_root),
                ))
                .id();
            spawn_glyphs(world, line_entity, &line.glyphs, &font_pages, &mut z);
        }
        for action in [&plan.previous, &plan.next].into_iter().flatten() {
            world.spawn((
                NormalOfferPageButton {
                    action: action.clone(),
                },
                Visibility::default(),
                Transform::default(),
                GlobalTransform::default(),
                ChildOf(card_root),
            ));
        }
    }
    if let Some(action) = skip {
        world.spawn((
            NormalOfferSkipButton { action },
            Visibility::default(),
            Transform::default(),
            GlobalTransform::default(),
            ChildOf(root),
        ));
    }
    let card_entities = [card_entities[0], card_entities[1], card_entities[2]];
    Ok(SpawnedNormalOfferUi {
        root,
        cards: card_entities,
        prepared: prepared.clone(),
        page_cursors,
        font_pages,
        icon_images,
        sprite_count: total_sprites,
        owns_font_images,
    })
}

struct CardScenePlan {
    root: NormalOfferCardRoot,
    focus: NormalOfferUiAction,
    key_glyphs: Vec<GlyphPlan>,
    icon_image: Image,
    lines: Vec<NormalOfferLinePlan>,
    next: Option<NormalOfferUiAction>,
    previous: Option<NormalOfferUiAction>,
}

struct NormalOfferLinePlan {
    info: NormalOfferUiTextLine,
    glyphs: Vec<GlyphPlan>,
}

#[derive(Clone)]
struct GlyphPlan {
    font: ClassicUiFontKind,
    code: u8,
    source: URect,
    rect: ClassicHudRect,
    color: ClassicUiRgba,
    shadow: bool,
}

struct ZOrder(f32);

impl ZOrder {
    fn new() -> Self {
        Self(NORMAL_OFFER_UI_Z_BASE)
    }

    fn next(&mut self) -> f32 {
        let result = self.0;
        self.0 += NORMAL_OFFER_UI_Z_STEP;
        result
    }
}

fn font_image(
    resources: &ClassicUiAssets,
    kind: ClassicUiFontKind,
) -> Result<Image, NormalOfferUiError> {
    let texture = resources.texture(kind.asset());
    image_from_rgba8(
        texture.size().width,
        texture.size().height,
        texture.image().pixels().to_vec(),
    )
    .map_err(|error| NormalOfferUiError::Image {
        subject: format!("{kind:?}: {error}"),
    })
}

fn plan_heading(
    resources: &ClassicUiAssets,
    prepared: &PreparedNormalOffer,
) -> Result<Vec<GlyphPlan>, NormalOfferUiError> {
    plan_text(
        resources,
        ClassicUiFontKind::Font42,
        prepared.heading(),
        prepared.heading_rect(),
        ClassicUiRgba::rgb(255, 255, 255),
        true,
    )
}

fn plan_text(
    resources: &ClassicUiAssets,
    kind: ClassicUiFontKind,
    text: &str,
    rect: ClassicHudRect,
    color: ClassicUiRgba,
    shadow: bool,
) -> Result<Vec<GlyphPlan>, NormalOfferUiError> {
    let font = resources.font(kind);
    let layout = font
        .layout_ascii(text)
        .map_err(|error| NormalOfferUiError::Glyph {
            subject: format!("{kind:?} text: {error}"),
        })?;
    let advance = u32::try_from(layout.total_advance).map_err(|_| NormalOfferUiError::Glyph {
        subject: format!("{kind:?} text has negative advance"),
    })?;
    if advance.checked_add(if shadow { 1 } else { 0 }) != Some(rect.width) {
        return Err(NormalOfferUiError::Glyph {
            subject: format!(
                "{kind:?} measured canvas does not match supplied {}",
                rect.width
            ),
        });
    }
    let canvas_width = rect.width;
    let page = resources.texture(kind.asset()).size();
    let mut output = Vec::with_capacity(layout.placements.len() * if shadow { 2 } else { 1 });
    for placed in layout.placements {
        if shadow
            && let Some((source, rect)) = clipped_glyph(
                placed.source,
                placed.pen_x + 1,
                canvas_width,
                rect.x,
                rect.y + 1,
                "heading shadow",
            )?
        {
            output.push(GlyphPlan {
                font: kind,
                code: placed.code,
                source,
                rect,
                color: CLASSIC_HUD_SHADOW_RGBA,
                shadow: true,
            });
        }
        if let Some((source, rect)) = clipped_glyph(
            placed.source,
            placed.pen_x,
            advance,
            rect.x,
            rect.y,
            "glyph main",
        )? {
            if !source.is_within(page) {
                return Err(NormalOfferUiError::Glyph {
                    subject: format!("{kind:?} source crop is outside its real page"),
                });
            }
            output.push(GlyphPlan {
                font: kind,
                code: placed.code,
                source,
                rect,
                color,
                shadow: false,
            });
        }
    }
    Ok(output)
}

fn clipped_glyph(
    source: URect,
    pen_x: i32,
    canvas_width: u32,
    origin_x: u32,
    origin_y: u32,
    subject: &'static str,
) -> Result<Option<(URect, ClassicHudRect)>, NormalOfferUiError> {
    let start = i64::from(pen_x).max(0);
    let end = (i64::from(pen_x) + i64::from(source.width)).min(i64::from(canvas_width));
    if end <= start {
        return Ok(None);
    }
    let width = u32::try_from(end - start).map_err(|_| NormalOfferUiError::Geometry {
        subject,
        rect: ClassicHudRect::new(origin_x, origin_y, 0, source.height),
    })?;
    let source_offset =
        u32::try_from(start - i64::from(pen_x)).map_err(|_| NormalOfferUiError::Geometry {
            subject,
            rect: ClassicHudRect::new(origin_x, origin_y, width, source.height),
        })?;
    let source_x = source
        .x
        .checked_add(source_offset)
        .ok_or(NormalOfferUiError::Geometry {
            subject,
            rect: ClassicHudRect::new(origin_x, origin_y, width, source.height),
        })?;
    let destination_x = origin_x
        .checked_add(
            u32::try_from(start).map_err(|_| NormalOfferUiError::Geometry {
                subject,
                rect: ClassicHudRect::new(origin_x, origin_y, width, source.height),
            })?,
        )
        .ok_or(NormalOfferUiError::Geometry {
            subject,
            rect: ClassicHudRect::new(origin_x, origin_y, width, source.height),
        })?;
    let rect = ClassicHudRect::new(destination_x, origin_y, width, source.height);
    if !rect.is_inside_screen() {
        return Err(NormalOfferUiError::Geometry { subject, rect });
    }
    Ok(Some((
        URect::new(source_x, source.y, width, source.height),
        rect,
    )))
}

fn spawn_node(world: &mut World, parent: Entity) -> Entity {
    world
        .spawn((
            Visibility::default(),
            Transform::default(),
            GlobalTransform::default(),
            ChildOf(parent),
        ))
        .id()
}

fn logical_transform(rect: ClassicHudRect, z: f32) -> Transform {
    Transform::from_xyz(
        rect.x as f32 + rect.width as f32 / 2.0 - 400.0,
        300.0 - (rect.y as f32 + rect.height as f32 / 2.0),
        z,
    )
}

fn spawn_solid(
    world: &mut World,
    parent: Entity,
    rect: ClassicHudRect,
    color: ClassicUiRgba,
    z: &mut ZOrder,
    kind: NormalOfferSolidKind,
) {
    let z = z.next();
    let mut sprite = Sprite::from_color(
        Color::srgba_u8(color.r, color.g, color.b, color.a),
        Vec2::new(rect.width as f32, rect.height as f32),
    );
    sprite.alpha_mode = SpriteAlphaMode::Blend;
    let transform = logical_transform(rect, z);
    world.spawn((
        sprite,
        Anchor::CENTER,
        NormalOfferUiSolid(kind),
        NormalOfferScreenRect { rect, z },
        transform,
        GlobalTransform::from(transform),
        ChildOf(parent),
    ));
}

fn spawn_icon(
    world: &mut World,
    parent: Entity,
    image: &Handle<Image>,
    card: &crate::classic::normal_offer::PreparedNormalOfferCard,
    z: &mut ZOrder,
) {
    let rect = card.icon_box();
    let z = z.next();
    let mut sprite = Sprite::from_image(image.clone());
    sprite.custom_size = Some(Vec2::new(
        CLASSIC_UI_SKILL_ICON_SIZE as f32,
        CLASSIC_UI_SKILL_ICON_SIZE as f32,
    ));
    sprite.alpha_mode = SpriteAlphaMode::Blend;
    let transform = logical_transform(rect, z);
    world.spawn((
        sprite,
        Anchor::CENTER,
        NormalOfferUiIcon {
            position: card.position(),
            key: card.key(),
            page: card.icon().page().id(),
            image: image.clone(),
            rect,
        },
        NormalOfferScreenRect { rect, z },
        transform,
        GlobalTransform::from(transform),
        ChildOf(parent),
    ));
}

fn spawn_glyphs(
    world: &mut World,
    parent: Entity,
    glyphs: &[GlyphPlan],
    pages: &BTreeMap<ClassicUiFontKind, Handle<Image>>,
    z: &mut ZOrder,
) {
    for glyph in glyphs {
        let image = &pages[&glyph.font];
        let z = z.next();
        let mut sprite = Sprite::from_image(image.clone());
        sprite.rect = Some(Rect::new(
            glyph.source.x as f32,
            glyph.source.y as f32,
            (glyph.source.x + glyph.source.width) as f32,
            (glyph.source.y + glyph.source.height) as f32,
        ));
        sprite.custom_size = Some(Vec2::new(glyph.rect.width as f32, glyph.rect.height as f32));
        sprite.color = Color::srgba_u8(glyph.color.r, glyph.color.g, glyph.color.b, glyph.color.a);
        sprite.alpha_mode = SpriteAlphaMode::Blend;
        let transform = logical_transform(glyph.rect, z);
        world.spawn((
            sprite,
            Anchor::CENTER,
            NormalOfferUiGlyph {
                font: glyph.font,
                code: glyph.code,
                source: glyph.source,
                rect: glyph.rect,
                shadow: glyph.shadow,
            },
            NormalOfferScreenRect {
                rect: glyph.rect,
                z,
            },
            transform,
            GlobalTransform::from(transform),
            ChildOf(parent),
        ));
    }
}
