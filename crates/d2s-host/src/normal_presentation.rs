//! Paired Normal live-presentation factory.
//!
//! A host application must not poll one read-only `GameView` for its
//! presentation frame and then poll a different authoritative view for hero
//! motion, the staged-fixture marker or the currently displayed opening hand.
//! This module pairs both halves from one `&mut NormalController` call:
//!
//! 1. capture the read-only presentation facts from a single immutable
//!    `GameView` borrow (frame metadata, canonical UI projection, hero
//!    [`MotionStage`], actual [`NormalFixtureOpening`] staged-fixture marker and
//!    the explicit opening-offer state [`NormalOpeningOfferFacts`]);
//! 2. publish through the existing public
//!    [`NormalController::publish_frame`] entry point with an empty
//!    [`NormalAnimationFacts`], so hero animation remains the authoritative
//!    typed [`d2s_client_api::ClientAnimation::Unavailable`]
//!    (`HeroAnimationNotModelled`) and no integer `AnimState` duration is ever
//!    fabricated for source 25 fps / non-30 Hz timing;
//! 3. run defensive post-publish validation that the sealed
//!    [`d2s_client_api::PublishedFrame`] header (session, generation, non-zero
//!    sequence, tick and tick duration) matches the captured authoritative
//!    metadata and a fresh [`NormalController::frame_meta`] read, and that a
//!    keyframe/delta UI revision, when carried, matches the captured UI
//!    revision. These checks run *after* `publish_frame` has committed and are
//!    unreachable through the safe controller invariants; if one were ever to
//!    fail it returns [`NormalHostError::MetaMismatch`] and does **not** roll
//!    back the already-published frame (no transaction undo is claimed);
//! 4. return a read-only [`NormalPresentationStep`] carrying the immutable
//!    sealed `Arc<PublishedFrame>` plus its typed presentation-only sidecar.
//!
//! The sidecar is facts only: it performs no authority, clock, RNG, input or
//! time calculation, adds no gameplay progress, and never mutates the
//! controller. It cannot be constructed or reserialized with a forged snapshot
//! identity: all fields are private and only the factory populates them after
//! the sealed metadata checks pass. Consumers receive the exact paired
//! `Arc<PublishedFrame>` and sidecar from the same call.
//!
//! Scope and failure boundaries:
//! - only the verified Normal mode is accepted; a synthetic/wrong-mode or
//!   missing-normal state returns the existing typed [`NormalHostError`]
//!   instead of unwrapping or substituting defaults;
//! - opening-offer state is an explicit closed fact: [`NormalOpeningOfferFacts`]
//!   distinguishes no offer displayed (HUD/playing, pause or dead), an actual
//!   displayed `OpeningFirstPick` with its exact displayed cards in actual index
//!   order (skill and level copied from the authoritative UI projection, never a
//!   hardcoded Fire Bolt or fixed card order), the explicit legacy
//!   [`NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp`] offer, and the
//!   bounded [`NormalOpeningOfferFacts::NormalLevelUp`] offer. Opening first-pick
//!   keeps its unchanged `UiScreen::LevelUp(LevelUpUi { offers })` cards. The
//!   legacy unsupported non-opening branch still carries its empty
//!   `UiScreen::LevelUp` offers list (it predates the v6 carrier), is never
//!   interpreted as an opening or normal hand, and has no supported resume.
//!   The bounded Normal level-2 offer is carried separately as
//!   `UiScreen::NormalOffer` and never through `LevelUp`;
//! - a bounded `LevelUpOffer::NormalLevelUp` offer is published as frame
//!   protocol v6 / UI schema v2 `UiScreen::NormalOffer(Arc<NormalOfferFrame>)`
//!   built once from the same immutable authoritative view via
//!   `map_normal_offer_presentation` with the real publisher's
//!   `next_sequence()`, canonical metadata tick and actual view UI revision.
//!   `NormalOfferPresentation` pairs the checked immutable hand with the
//!   same-view validated [`NormalCombatStatus`]; `bind_sealed_normal_offer`
//!   succeeds only on exact embedded-offer equality and exact sealed header
//!   identity (snapshot, tick, canonical duration, UI revision). The step
//!   exposes `sealed_normal_offer()` / `normal_offer()` when this frame embeds
//!   that current-bound offer. Re-publishing an unchanged hand (or a forced
//!   inherited keyframe) can legitimately publish `delta.ui: None` / an exact
//!   inherited accepted UI snapshot; no revision, epoch or identity is
//!   fabricated in that case (`sealed_normal_offer()` is `None` for that frame
//!   while the accepted cursor UI keeps the prior offer unchanged). Opening
//!   first-pick, empty opening offers and legacy
//!   `LevelUpOffer::UnsupportedNonOpeningLevelUp` keep their existing typed
//!   paths unchanged; world-less Normal, paused, dead-hero and legacy states
//!   are never coerced into a normal offer;
//! - the fixture marker copies the actual
//!   [`d2s_sim::projection::NormalStagedFixtureProjection`] fields
//!   (`scenario`, `staged_fixture`, and `NormalFixtureOpening`), preserving
//!   `CanonicalFirstHand` versus `PinnedOpeningSkill(_)`; it is absent when no
//!   bounded staged world is active;
//! - a Normal staged actor in verified `Attack` mode is published losslessly as
//!   frame protocol v6 `ClientAnimation::TimedAttack` metadata (availability
//!   contract carried from v5; A1/A2, reduced
//!   25 fps rational, exact source action clock at 30,000 units/second, derived
//!   frame, frames per direction, event frame and event-fired flag). The paired
//!   factory carries that exact metadata through keyframes/deltas without
//!   guessing fps, rounding into fake 30 Hz `duration_ticks`, interpolating,
//!   resetting on pause or inventing an attack-start serial; genuine source
//!   incompatibilities remain typed publication errors. This is protocol/host
//!   presentation availability only, NOT live Classic attack rendering
//!   acceptance; the bounded Classic live scene still decides its own profile
//!   compatibility explicitly;
//! - no opening-card pick is converted into a skill cast, and no wall clock,
//!   renderer state, Bevy dependency or host tick loop is introduced;
//! - [`publish_normal_presentation_with_combat_status`] (or the equivalent
//!   controller method) optionally pairs the same immutable presentation step
//!   and sidecar facts with the validated read-only [`NormalCombatStatus`]
//!   captured from the *same* immutable `GameView` borrow before publication.
//!   It requires an active bounded Normal combat world and fails typed before
//!   publication otherwise (`NormalStatusError::NoActiveBoundedWorld` for the
//!   movement-only slice), never defaulting status facts; the legacy factory
//!   above remains legal for its existing no-active-bounded-world baseline and
//!   both factories publish the same sealed frame bytes for the same state.

use std::fmt;
use std::sync::Arc;

use d2s_client_api::{FrameBody, GenerationId, PublishedFrame, SessionId, SnapshotId, Tick};
use d2s_sim::game::{GameModeKind, GameView, LevelUpOffer, NormalFixtureOpening};
use d2s_sim::movement::MotionStage;
use d2s_sim::normal_world::NormalWorldScenarioKind;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::UiProjectionScreen;

use crate::host::{NormalController, NormalHostError};
use crate::normal_offer_presentation::{NormalOfferPresentation, SealedNormalOfferPresentation};
use crate::normal_projection::{
    NormalAnimationFacts, NormalProjectionError, frame_meta as capture_frame_meta,
};
pub use crate::normal_projection::{
    NormalLevelUpCardFacts, NormalLevelUpOfferFacts, capture_normal_level_up_offer,
};
use crate::normal_status::{NormalCombatStatus, NormalStatusError};

/// Read-only hero motion fact captured from the same authoritative view as the
/// paired sealed frame. `stage` is copied verbatim from
/// `GameView::normal().movement.stage()`; it is never inferred from the
/// published position/facing or from a renderer animation state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalHeroMotionFacts {
    stage: MotionStage,
}

impl NormalHeroMotionFacts {
    const fn from_stage(stage: MotionStage) -> Self {
        Self { stage }
    }

    /// The exact authoritative [`MotionStage`] (`Idle`, `Direction`, `Analog`
    /// or `WalkTo`) at the paired frame's tick.
    pub const fn stage(&self) -> MotionStage {
        self.stage
    }
}

/// One actually displayed opening first-pick card: its canonical zero-based
/// displayed index (the value used by `PickCard { index }`) plus the card's
/// authoritative opening skill and level, copied from the displayed UI
/// projection rather than a hardcoded Fire Bolt/order table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOpeningChoice {
    index: u8,
    skill: OpeningSkill,
    level: u8,
}

impl NormalOpeningChoice {
    /// Canonical zero-based index of this card in the actually displayed hand.
    pub const fn index(&self) -> u8 {
        self.index
    }

    /// The card's actual authoritative opening skill.
    pub const fn skill(&self) -> OpeningSkill {
        self.skill
    }

    /// The card's actual displayed level (`Card::level`).
    pub const fn level(&self) -> u8 {
        self.level
    }
}

/// Read-only facts for an actually displayed `OpeningFirstPick` hand.
///
/// Only constructed when the authoritative UI projection is a level-up screen
/// whose offer is `LevelUpOffer::OpeningFirstPick` (and not the explicit
/// unsupported non-opening level-up state). Cards are in actual displayed
/// order and carry their actual indices; no order or skill is hardcoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOpeningChoiceFacts {
    choices: Vec<NormalOpeningChoice>,
}

impl NormalOpeningChoiceFacts {
    /// The actually displayed opening cards in canonical index order.
    pub fn choices(&self) -> &[NormalOpeningChoice] {
        &self.choices
    }

    /// Number of displayed opening cards.
    pub fn len(&self) -> usize {
        self.choices.len()
    }

    /// Whether the displayed opening hand is empty (unreachable for the
    /// verified three-card Sorceress opening hand, represented truthfully if
    /// the authoritative state ever carried none).
    pub fn is_empty(&self) -> bool {
        self.choices.is_empty()
    }
}

/// Explicit closed presentation-only fact describing the authoritative opening
/// offer state at the paired frame's tick.
///
/// The legacy unsupported non-opening branch predates the v6 carrier and still
/// publishes `UiScreen::LevelUp(LevelUpUi { offers })` with an empty list. This
/// paired sidecar fact distinguishes it explicitly; the bounded Normal level-2
/// offer uses the separate typed `UiScreen::NormalOffer` carrier and is never
/// inferred from empty `LevelUp` offers:
///
/// - [`Self::NotDisplayed`]: no level-up offer is displayed at all (the
///   authoritative UI screen is HUD/playing, pause, or a dead hero);
/// - [`Self::OpeningFirstPick`]: the authoritative `OpeningFirstPick` offer is
///   displayed with the actual cards in actual index order;
/// - [`Self::UnsupportedNonOpeningLevelUp`]: the explicit unsupported
///   non-opening level-up offer is displayed. It is never interpreted as an
///   opening hand, never grants/coerces a known opening skill or other reward,
///   and the sealed frame still carries its actual empty `offers` list because
///   the UI protocol cannot express this offer kind.
///
/// Called `UnsupportedNonOpeningLevelUp` after the authoritative
/// `LevelUpOffer` variant; the legacy state has no supported resume or
/// alternate interpretation.
///
/// `NormalLevelUp` is the bounded Normal level-2 offer now carried by the
/// sealed v6 `UiScreen::NormalOffer(Arc<NormalOfferFrame>)`; it is never an
/// opening hand or the legacy unsupported branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOpeningOfferFacts {
    NotDisplayed,
    OpeningFirstPick(NormalOpeningChoiceFacts),
    UnsupportedNonOpeningLevelUp,
    NormalLevelUp,
}

/// Actual bounded staged-fixture marker copied from
/// [`d2s_sim::projection::NormalStagedFixtureProjection`]:
/// `scenario`, the projection's `staged_fixture` flag (preserved, never
/// hardcoded true) and the explicit [`NormalFixtureOpening`] marker preserving
/// `CanonicalFirstHand` versus `PinnedOpeningSkill(_)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalStagedFixtureFacts {
    scenario: NormalWorldScenarioKind,
    staged_fixture: bool,
    opening: NormalFixtureOpening,
}

impl NormalStagedFixtureFacts {
    const fn new(
        scenario: NormalWorldScenarioKind,
        staged_fixture: bool,
        opening: NormalFixtureOpening,
    ) -> Self {
        Self {
            scenario,
            staged_fixture,
            opening,
        }
    }

    /// The actual staged scenario marker.
    pub const fn scenario(&self) -> NormalWorldScenarioKind {
        self.scenario
    }

    /// The projection's actual staged-fixture flag.
    pub const fn staged_fixture(&self) -> bool {
        self.staged_fixture
    }

    /// The explicit opening plan marker, preserving pinned versus canonical
    /// first hand semantics.
    pub const fn opening(&self) -> NormalFixtureOpening {
        self.opening
    }
}

/// Paired Normal presentation step: one immutable sealed
/// `Arc<PublishedFrame>` plus the typed presentation-only sidecar facts captured
/// from the same authoritative view during the same factory call.
///
/// All fields are private and the type has no public constructor: the only way
/// to obtain a step is [`publish_normal_presentation`] (or the equivalent
/// [`NormalController::publish_presentation_step`]). A caller can read the
/// frame, the exact session/generation/snapshot/tick identity, hero motion
/// facts, actual staged-fixture marker and explicit opening-offer state, but
/// cannot assemble mismatched snapshot metadata.
#[derive(Clone, Debug)]
pub struct NormalPresentationStep {
    frame: Arc<PublishedFrame>,
    identity: SnapshotId,
    tick: Tick,
    hero_motion: NormalHeroMotionFacts,
    fixture: Option<NormalStagedFixtureFacts>,
    opening_offer: NormalOpeningOfferFacts,
    sealed_normal_offer: Option<SealedNormalOfferPresentation>,
}

impl NormalPresentationStep {
    /// The immutable sealed frame published for this step. Clone the `Arc` to
    /// hand it to a consumer [`d2s_client_api::FrameCursor`]; the paired
    /// sidecar belongs to this exact sealed frame.
    pub fn frame(&self) -> &Arc<PublishedFrame> {
        &self.frame
    }

    /// Consume the step and return its immutable sealed frame.
    pub fn into_frame(self) -> Arc<PublishedFrame> {
        self.frame
    }

    /// Exact paired session identity (equals the sealed frame header snapshot
    /// session).
    pub const fn session(&self) -> SessionId {
        self.identity.session
    }

    /// Exact paired generation identity (equals the sealed frame header
    /// snapshot generation).
    pub const fn generation(&self) -> GenerationId {
        self.identity.generation
    }

    /// Exact paired snapshot sequence (strictly positive; equals the sealed
    /// frame header snapshot sequence).
    pub const fn snapshot_seq(&self) -> u64 {
        self.identity.seq
    }

    /// Exact paired snapshot identity.
    pub const fn snapshot(&self) -> SnapshotId {
        self.identity
    }

    /// Exact paired authoritative tick (equals the sealed frame header tick).
    pub const fn tick(&self) -> Tick {
        self.tick
    }

    /// Captured authoritative hero motion stage facts.
    pub const fn hero_motion(&self) -> NormalHeroMotionFacts {
        self.hero_motion
    }

    /// The actual bounded staged-fixture marker, or `None` when no staged
    /// Normal world is active (for example the movement/opening-hand slice).
    pub const fn fixture(&self) -> Option<NormalStagedFixtureFacts> {
        self.fixture
    }

    /// The explicit closed opening-offer state paired with this frame:
    /// [`NormalOpeningOfferFacts::NotDisplayed`],
    /// [`NormalOpeningOfferFacts::OpeningFirstPick`] (with actual cards), or
    /// [`NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp`]. Consumers
    /// that must distinguish an unsupported non-opening offer from no offer
    /// should match this getter rather than inferring from `opening_choices`.
    pub const fn opening_offer(&self) -> &NormalOpeningOfferFacts {
        &self.opening_offer
    }

    /// The actual displayed `OpeningFirstPick` cards, or `None` when no
    /// supported opening offer is displayed (HUD, pause, or an explicit
    /// unsupported non-opening level-up offer; never interpreted as an opening
    /// hand). Prefer [`Self::opening_offer`] to distinguish the two `None`
    /// cases.
    pub fn opening_choices(&self) -> Option<&NormalOpeningChoiceFacts> {
        match &self.opening_offer {
            NormalOpeningOfferFacts::OpeningFirstPick(choices) => Some(choices),
            NormalOpeningOfferFacts::NotDisplayed
            | NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp
            | NormalOpeningOfferFacts::NormalLevelUp => None,
        }
    }

    /// The sealed current-bound Normal level-2 offer presentation when THIS
    /// frame embeds `UiScreen::NormalOffer` exactly matching the same-publication
    /// checked mapping (snapshot sequence, tick, canonical duration and UI
    /// revision all exact).
    ///
    /// `None` for non-offer frames and for a legal `delta.ui: None` or exact
    /// inherited accepted-UI keyframe that preserves a previously accepted
    /// normal offer without embedding a new current-bound identity; in those
    /// cases the accepted cursor UI remains the immutable hand and no new
    /// identity/epoch/revision is fabricated.
    pub fn sealed_normal_offer(&self) -> Option<&SealedNormalOfferPresentation> {
        self.sealed_normal_offer.as_ref()
    }

    /// The immutable same-view checked Normal offer presentation (`frame` +
    /// `facts` including the same-view validated combat status) when this frame
    /// embedded the current-bound sealed Normal offer; see
    /// [`Self::sealed_normal_offer`].
    pub fn normal_offer(&self) -> Option<&NormalOfferPresentation> {
        self.sealed_normal_offer
            .as_ref()
            .map(SealedNormalOfferPresentation::presentation)
    }

    /// Validate that this step's sealed frame and sidecar identity match an
    /// expected `(session, generation, sequence)` snapshot and tick identity.
    /// Returns the existing typed [`NormalHostError::MetaMismatch`] on any
    /// mismatch without mutating the step.
    pub fn validate_expected_identity(
        &self,
        expected_snapshot: SnapshotId,
        expected_tick: Tick,
    ) -> Result<(), NormalHostError> {
        let header = self.frame.header();
        if self.identity != expected_snapshot
            || header.snapshot != expected_snapshot
            || self.tick != expected_tick
            || header.tick != expected_tick
        {
            return Err(NormalHostError::MetaMismatch {
                reason: "normal presentation step identity does not match the expected sealed snapshot/tick",
            });
        }
        Ok(())
    }
}

impl NormalController {
    /// Paired Normal presentation factory method. Equivalent to
    /// [`publish_normal_presentation`]; see that function and the module docs
    /// for the exact pairing, read-only, publication-failure atomicity and
    /// post-publish validation contract.
    pub fn publish_presentation_step(&mut self) -> Result<NormalPresentationStep, NormalHostError> {
        publish_normal_presentation(self)
    }
}

impl NormalController {
    /// Bounded Normal presentation companion factory method. Equivalent to
    /// [`publish_normal_presentation_with_combat_status`]; see that function
    /// and the module docs for the same-view status capture, typed status
    /// failure before publication and existing publication-error semantics.
    pub fn publish_presentation_step_with_combat_status(
        &mut self,
    ) -> Result<NormalCombatPresentationStep, NormalCombatPresentationError> {
        publish_normal_presentation_with_combat_status(self)
    }
}

/// Typed failure of the bounded Normal presentation + combat-status companion
/// factory.
///
/// The two variants keep the failure source explicit:
/// - [`Self::Host`] is an existing Normal host presentation failure (wrong
///   mode, projection/publication error or defensive metadata mismatch);
/// - [`Self::Status`] is the validated bounded combat-status failure (for
///   example [`NormalStatusError::NoActiveBoundedWorld`] for the movement-only
///   Normal slice), reported before any frame is published. A status failure
///   is never replaced with default zero/full-mana/learned-skill facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalCombatPresentationError {
    Host(NormalHostError),
    Status(NormalStatusError),
}

impl fmt::Display for NormalCombatPresentationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host(error) => write!(f, "bounded Normal presentation host failed: {error}"),
            Self::Status(error) => write!(
                f,
                "bounded Normal presentation combat status failed: {error}"
            ),
        }
    }
}

impl std::error::Error for NormalCombatPresentationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Host(error) => Some(error),
            Self::Status(error) => Some(error),
        }
    }
}

impl From<NormalHostError> for NormalCombatPresentationError {
    fn from(error: NormalHostError) -> Self {
        Self::Host(error)
    }
}

impl From<NormalStatusError> for NormalCombatPresentationError {
    fn from(error: NormalStatusError) -> Self {
        Self::Status(error)
    }
}

/// Immutable paired bounded Normal presentation companion: one sealed
/// [`NormalPresentationStep`] plus the validated [`NormalCombatStatus`]
/// captured from the *same* immutable authoritative `GameView` in one factory
/// call before publication.
///
/// All fields are private and the type has no public constructor: the only way
/// to obtain one is [`publish_normal_presentation_with_combat_status`] (or the
/// equivalent controller method). The status therefore cannot be paired with a
/// different snapshot/tick or forged separately; consumers read the frame,
/// sidecar facts and status only through the read-only getters or
/// [`Self::into_parts`].
#[derive(Clone, Debug)]
pub struct NormalCombatPresentationStep {
    presentation: NormalPresentationStep,
    status: NormalCombatStatus,
}

impl NormalCombatPresentationStep {
    /// The immutable sealed frame paired with this step's status.
    pub fn frame(&self) -> &Arc<PublishedFrame> {
        self.presentation.frame()
    }

    /// The underlying paired presentation step captured from the same
    /// authoritative view.
    pub fn presentation(&self) -> &NormalPresentationStep {
        &self.presentation
    }

    /// The validated bounded combat status captured from the same immutable
    /// authoritative view as the sealed frame.
    pub const fn status(&self) -> &NormalCombatStatus {
        &self.status
    }

    /// Consume the companion and return its two immutable read-only parts: the
    /// paired presentation step and its same-view combat status.
    pub fn into_parts(self) -> (NormalPresentationStep, NormalCombatStatus) {
        (self.presentation, self.status)
    }

    /// Consume the companion and return its paired presentation step.
    pub fn into_presentation(self) -> NormalPresentationStep {
        self.presentation
    }

    /// Consume the companion and return its immutable sealed frame.
    pub fn into_frame(self) -> Arc<PublishedFrame> {
        self.presentation.into_frame()
    }

    /// Exact paired session identity (equals the sealed frame header snapshot
    /// session).
    pub const fn session(&self) -> SessionId {
        self.presentation.session()
    }

    /// Exact paired generation identity (equals the sealed frame header
    /// snapshot generation).
    pub const fn generation(&self) -> GenerationId {
        self.presentation.generation()
    }

    /// Exact paired snapshot sequence (strictly positive; equals the sealed
    /// frame header snapshot sequence).
    pub const fn snapshot_seq(&self) -> u64 {
        self.presentation.snapshot_seq()
    }

    /// Exact paired snapshot identity.
    pub const fn snapshot(&self) -> SnapshotId {
        self.presentation.snapshot()
    }

    /// Exact paired authoritative tick (equals the sealed frame header tick).
    pub const fn tick(&self) -> Tick {
        self.presentation.tick()
    }

    /// Captured authoritative hero motion stage facts.
    pub const fn hero_motion(&self) -> NormalHeroMotionFacts {
        self.presentation.hero_motion()
    }

    /// The actual bounded staged-fixture marker, or `None` when no staged
    /// Normal world is active.
    pub const fn fixture(&self) -> Option<NormalStagedFixtureFacts> {
        self.presentation.fixture()
    }

    /// The explicit closed opening-offer state paired with this frame.
    pub const fn opening_offer(&self) -> &NormalOpeningOfferFacts {
        self.presentation.opening_offer()
    }

    /// The actual displayed `OpeningFirstPick` cards, or `None` when no
    /// supported opening offer is displayed.
    pub fn opening_choices(&self) -> Option<&NormalOpeningChoiceFacts> {
        self.presentation.opening_choices()
    }

    /// The sealed current-bound Normal level-2 offer presentation when this
    /// paired frame embeds the exact `UiScreen::NormalOffer`; see
    /// [`NormalPresentationStep::sealed_normal_offer`].
    pub fn sealed_normal_offer(&self) -> Option<&SealedNormalOfferPresentation> {
        self.presentation.sealed_normal_offer()
    }

    /// The immutable same-view checked Normal offer presentation (`frame` +
    /// `facts` incl. same-view status) when this paired frame embedded it; see
    /// [`NormalPresentationStep::normal_offer`].
    pub fn normal_offer(&self) -> Option<&NormalOfferPresentation> {
        self.presentation.normal_offer()
    }

    /// Validate that this companion's sealed frame, sidecar identity and
    /// snapshot/tick identity match an expected snapshot/tick, exactly as
    /// [`NormalPresentationStep::validate_expected_identity`]. The paired
    /// status was captured from that same view.
    pub fn validate_expected_identity(
        &self,
        expected_snapshot: SnapshotId,
        expected_tick: Tick,
    ) -> Result<(), NormalHostError> {
        self.presentation
            .validate_expected_identity(expected_snapshot, expected_tick)
    }
}

/// Publish the current authoritative Normal view as one paired presentation
/// step: the sealed `Arc<PublishedFrame>` returned by
/// `NormalController::publish_frame(&NormalAnimationFacts::new())` plus typed
/// sidecar facts captured from the same immutable authoritative view before
/// publication. Verified `Attack` actors carry exact frame protocol v6
/// `ClientAnimation::TimedAttack` state (protocol/host availability only, not
/// live Classic attack rendering acceptance).
///
/// The controller's authoritative state, RNG, save/ledger and UI revision are
/// never mutated by the factory; only the existing publisher/projection stream
/// advances through `publish_frame`. Any publication error (for example a
/// genuine typed source attack timing incompatibility or invalid hero
/// animation facts) is propagated unchanged and atomically leaves the last
/// sealed frame and all controller state intact, because `publish_frame`
/// commits only after projection/publication validation succeeds. After that
/// publication commits, the sealed frame header session/generation/tick and a
/// fresh [`NormalController::frame_meta`] read are checked against the captured
/// authoritative metadata, the snapshot sequence is checked to be non-zero,
/// and any UI carried by the frame is checked against the captured UI
/// revision before the step is returned. Those post-publish checks are
/// defensive and currently unreachable through the safe controller invariants;
/// if one ever failed, it returns [`NormalHostError::MetaMismatch`] and does not
/// roll back the already-published frame (no transaction undo is claimed).
pub fn publish_normal_presentation(
    controller: &mut NormalController,
) -> Result<NormalPresentationStep, NormalHostError> {
    let (frame, sealed_normal_offer, captured) = controller.publish_presentation_frame(
        &NormalAnimationFacts::new(),
        |view| -> Result<CapturedFacts, NormalHostError> { capture_presentation_facts(view) },
    )?;
    finish_presentation_step(controller, frame, sealed_normal_offer, captured)
}

/// Bounded Normal presentation companion factory: returns one immutable
/// [`NormalCombatPresentationStep`] pairing the exact sealed frame and sidecar
/// facts of [`publish_normal_presentation`] with the validated
/// [`NormalCombatStatus`] captured from the *same* immutable authoritative
/// `GameView` borrow before publication.
///
/// Scope and failure contract:
/// - requires an active bounded Normal combat world; the movement-only Normal
///   slice (and any other view for which the existing validated
///   [`NormalCombatStatus::from_view`] fails) is rejected typed with
///   [`NormalCombatPresentationError::Status`] **before** any publication
///   call. No frame is emitted, the last published frame and controller
///   publication history/state are unchanged, and status is never defaulted or
///   discarded;
/// - existing presentation failures (wrong mode, projection/publication errors,
///   defensive post-publish metadata mismatches) are surfaced unchanged as
///   [`NormalCombatPresentationError::Host`]; the legacy factory's behavior,
///   including its legal movement-only/`NoActiveBoundedWorld` acceptance, is
///   unchanged;
/// - publication commits through the existing `publish_frame` path exactly as
///   the legacy factory does; the defensive post-publish metadata checks do
///   not claim to roll back an already-published frame on mismatch. Status is
///   validated before publication so a status failure cannot emit a frame;
/// - for a bounded Normal level-2 offer the sealed `UiScreen::NormalOffer`
///   presentation captured from this same view carries the same validated
///   status; [`NormalCombatPresentationStep::sealed_normal_offer`] exposes the
///   exact current-bound offer frame when this publication embedded it, and
///   [`NormalCombatPresentationStep::status`] remains the same-view validated
///   status (equal to the sealed offer facts' status);
/// - no authority, clock, RNG, input, UI revision, save bytes or frame
///   schema/payload rules change: reading status and the companion facts is
///   strictly read-only and the published frame is identical to the legacy
///   factory's frame from the same authoritative state.
pub fn publish_normal_presentation_with_combat_status(
    controller: &mut NormalController,
) -> Result<NormalCombatPresentationStep, NormalCombatPresentationError> {
    // Capture the presentation sidecar facts and validated bounded combat
    // status from the exact same immutable authoritative borrow used to build
    // the projection/publication UI (single `GameView` capture inside the
    // controller publication helper).
    let (frame, sealed_normal_offer, (captured, status)) =
        controller.publish_presentation_frame(&NormalAnimationFacts::new(), |view| {
            let captured =
                capture_presentation_facts(view).map_err(NormalCombatPresentationError::Host)?;
            let status = NormalCombatStatus::from_view(view)
                .map_err(NormalCombatPresentationError::Status)?;
            Ok::<(CapturedFacts, NormalCombatStatus), NormalCombatPresentationError>((
                captured, status,
            ))
        })?;
    let presentation = finish_presentation_step(controller, frame, sealed_normal_offer, captured)
        .map_err(NormalCombatPresentationError::Host)?;
    if let Some(sealed) = presentation.sealed_normal_offer()
        && sealed.presentation().facts().status() != &status
    {
        return Err(NormalCombatPresentationError::Host(
            NormalHostError::MetaMismatch {
                reason: "normal offer same-view status does not match the sealed offer facts",
            },
        ));
    }
    Ok(NormalCombatPresentationStep {
        presentation,
        status,
    })
}

fn capture_presentation_facts(view: &GameView<'_>) -> Result<CapturedFacts, NormalHostError> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalHostError::WrongMode { found: view.mode() });
    }
    let meta = capture_frame_meta(view).map_err(map_frame_meta_error)?;
    let normal = view.normal().ok_or(NormalHostError::Projection(
        NormalProjectionError::MissingNormalState,
    ))?;
    let hero_motion = NormalHeroMotionFacts::from_stage(normal.movement.stage());
    let fixture = view.normal_staged_fixture().map(|projection| {
        NormalStagedFixtureFacts::new(
            projection.scenario,
            projection.staged_fixture,
            projection.opening,
        )
    });
    let ui_projection = view.ui_projection();
    let ui_revision = ui_revision_of(&ui_projection);
    // The bounded Normal level-2 offer is mapped once, from this same view
    // borrow, inside the controller publication helper's projection mapping
    // (`map_normal_offer_presentation` with the real publisher next sequence).
    // Here we only classify the authoritative screen truthfully; no duplicate
    // offer-authority capture is performed and no opening/unsupported fallback
    // is substituted.
    let opening_offer = opening_offer_from_screen(&ui_projection.screen)?;
    Ok(CapturedFacts {
        meta,
        ui_revision,
        hero_motion,
        fixture,
        opening_offer,
    })
}

fn finish_presentation_step(
    controller: &NormalController,
    frame: Arc<PublishedFrame>,
    sealed_normal_offer: Option<SealedNormalOfferPresentation>,
    captured: CapturedFacts,
) -> Result<NormalPresentationStep, NormalHostError> {
    let sealed_meta = controller.frame_meta()?;

    let header = frame.header();
    let snapshot = header.snapshot;
    if snapshot.seq == 0 {
        return Err(NormalHostError::MetaMismatch {
            reason: "published Normal presentation snapshot sequence must be positive",
        });
    }
    if snapshot.session != captured.meta.session
        || snapshot.generation != captured.meta.generation
        || header.tick != captured.meta.tick
        || header.tick_duration != captured.meta.tick_duration
    {
        return Err(NormalHostError::MetaMismatch {
            reason: "published Normal frame header does not match the captured authoritative metadata",
        });
    }
    if header.tick.get() != sealed_meta.tick.get()
        || snapshot.session != sealed_meta.session
        || snapshot.generation != sealed_meta.generation
        || sealed_meta.session != captured.meta.session
        || sealed_meta.generation != captured.meta.generation
    {
        return Err(NormalHostError::MetaMismatch {
            reason: "published Normal frame header does not match the controller frame metadata",
        });
    }
    if let Some(frame_ui_revision) = carried_ui_revision(&frame)
        && frame_ui_revision != captured.ui_revision
    {
        return Err(NormalHostError::MetaMismatch {
            reason: "published Normal frame UI revision does not match the captured authoritative UI",
        });
    }
    if sealed_normal_offer.is_some()
        && captured.opening_offer != NormalOpeningOfferFacts::NormalLevelUp
    {
        return Err(NormalHostError::MetaMismatch {
            reason: "sealed Normal offer is present for a non-normal-offer opening sidecar",
        });
    }

    Ok(NormalPresentationStep {
        frame,
        identity: SnapshotId::new(
            captured.meta.session,
            captured.meta.generation,
            snapshot.seq,
        ),
        tick: captured.meta.tick,
        hero_motion: captured.hero_motion,
        fixture: captured.fixture,
        opening_offer: captured.opening_offer,
        sealed_normal_offer,
    })
}

struct CapturedFacts {
    meta: crate::normal_projection::NormalFrameMeta,
    ui_revision: u64,
    hero_motion: NormalHeroMotionFacts,
    fixture: Option<NormalStagedFixtureFacts>,
    opening_offer: NormalOpeningOfferFacts,
}

fn map_frame_meta_error(error: NormalProjectionError) -> NormalHostError {
    match error {
        NormalProjectionError::WrongMode { found } => NormalHostError::WrongMode { found },
        other => NormalHostError::Projection(other),
    }
}

fn opening_offer_from_screen(
    screen: &UiProjectionScreen,
) -> Result<NormalOpeningOfferFacts, NormalHostError> {
    let UiProjectionScreen::LevelUp(level) = screen else {
        return Ok(NormalOpeningOfferFacts::NotDisplayed);
    };
    match level.offer {
        LevelUpOffer::OpeningFirstPick if !level.unsupported_non_opening => {}
        // The explicit legacy unsupported non-opening level-up offer, and any
        // defensive inconsistent OpeningFirstPick flagged unsupported, is never
        // interpreted as an opening hand; authoritative state is untouched and
        // the published frame still carries the real empty `UiScreen::LevelUp`
        // value. The bounded `NormalLevelUp` offer is not this legacy branch.
        LevelUpOffer::OpeningFirstPick | LevelUpOffer::UnsupportedNonOpeningLevelUp => {
            return Ok(NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp);
        }
        LevelUpOffer::NormalLevelUp => return Ok(NormalOpeningOfferFacts::NormalLevelUp),
    }
    let mut choices = Vec::with_capacity(level.offers.len());
    for (position, offer) in level.offers.iter().enumerate() {
        let index = u8::try_from(position).map_err(|_| NormalHostError::MetaMismatch {
            reason: "opening offer card index exceeds the canonical u8 pick index",
        })?;
        choices.push(NormalOpeningChoice {
            index,
            skill: offer.skill,
            level: offer.level,
        });
    }
    Ok(NormalOpeningOfferFacts::OpeningFirstPick(
        NormalOpeningChoiceFacts { choices },
    ))
}

fn ui_revision_of(input: &d2s_sim::projection::UiProjectionInput) -> u64 {
    input.revision.get()
}

fn carried_ui_revision(frame: &PublishedFrame) -> Option<u64> {
    match frame.body() {
        FrameBody::Keyframe(keyframe) => Some(keyframe.ui.revision),
        FrameBody::Delta(delta) => delta.ui.as_ref().map(|ui| ui.revision),
    }
}
