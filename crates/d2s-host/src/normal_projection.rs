//! Read-only conversion from the authoritative Normal `GameView` into
//! canonical `d2s-client-api` presentation data.
//!
//! The authoritative position is transported as exact Q16.16 raw integers and
//! the continuous `UnitVector` facing is transported through checked
//! `Facing::from_fixed` (no re-normalization, no cardinal snapping and no
//! coordinate-axis reinterpretation). Sprite/cardinal selection belongs to a
//! later renderer/profile layer.
//!
//! Animation is transported as the typed client [`ClientAnimation`] availability
//! contract. The bounded Normal controller has no authoritative animation
//! timeline and reports
//! `ProjectionField::Unavailable(AnimationStateNotModelled)` for the hero, which
//! maps honestly to
//! `ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled)`;
//! publication therefore succeeds with explicit unavailability rather than
//! refusing to build or forging `Idle`/`Move`/`Attack`/fps/frame values.
//! Caller-supplied legitimate typed semantic clip facts keyed by the exact
//! authoritative [`DomainEntityKey`] become `ClientAnimation::Known(...)` only
//! after their fields are validated. Nothing in this module infers animation.

use std::collections::BTreeMap;
use std::fmt;

use d2s_client_api::{
    AnimState, AnimationUnavailable, Appearance, CANONICAL_TICK_DURATION, CardOfferUi,
    ClientAnimation, Facing, FacingError, FixedCoord, GenerationId, HudUi, LevelUpUi, Position,
    ProjectedEntity, ReadOnlyProjectionView, SessionId, Tick, TickDuration, UiSchemaError,
    UiScreen, UiSnapshot, UiTextId, VisualId,
};
use d2s_sim::game::{GameModeKind, NormalProfileIdentity, NormalUnsupportedMechanism};
use d2s_sim::projection::{UiProjectionScreen, WorldFacing, WorldPosition};
use d2s_sim::{
    AnimationProjection, DomainEntityId, DomainEntityKey, EntityProjectionInput, GameView,
    OpeningSkill, ProjectionField, ProjectionUnavailable,
};

/// Human-readable scope statement carried by [`NormalInspection`]. This is a
/// bounded movement/opening-hand slice, not a complete Act I or full game.
pub const NORMAL_SLICE_SCOPE: &str = "bounded verified Normal Sorceress Act I movement/opening-hand slice; not a complete Act I or full game";

/// Host-local semantic visual id for the Normal hero. Asset resolution (classic
/// sprites or D2R art) maps this semantic id; it is not a D2R/classic asset claim.
pub const HERO_VISUAL_ID: VisualId = VisualId::new(0x0001);
/// Host-local semantic appearance variant for the Normal hero.
pub const HERO_VARIANT: u16 = 0;

/// Explicit typed error boundary for read-only conversion and publication
/// preparation. No variant substitutes a guessed default frame or position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalProjectionError {
    /// Only the verified Normal mode flow is accepted; synthetic controllers are
    /// never silently converted through it.
    WrongMode {
        found: GameModeKind,
    },
    MissingNormalState,
    NonCanonicalTickDuration {
        numerator: u64,
        denominator: u64,
    },
    StaleEntityGeneration {
        key: DomainEntityKey,
        expected: u32,
    },
    EntityKeyMismatch {
        key: DomainEntityKey,
    },
    DuplicateEntityKey {
        key: DomainEntityKey,
    },
    MissingHero,
    /// The current bounded Normal slice yields no other actor projections; a
    /// non-hero input is refused explicitly rather than fabricated from
    /// synthetic `FoeState` ids/distances or legacy stats.
    UnsupportedActorProjection {
        key: DomainEntityKey,
    },
    PositionUnavailable {
        key: DomainEntityKey,
        reason: ProjectionUnavailable,
    },
    FacingUnavailable {
        key: DomainEntityKey,
        reason: ProjectionUnavailable,
    },
    /// The authoritative facing raw components are not a valid bounded unit
    /// vector for the client contract. No re-normalization or snap is attempted.
    InvalidFacing {
        key: DomainEntityKey,
        error: FacingError,
    },
    /// The authoritative projection reported an animation unavailability reason
    /// this bounded Normal hero mapping does not understand. The current hero
    /// reason (`AnimationStateNotModelled`) maps to the typed client
    /// unavailable state instead of failing; any other source reason fails
    /// closed rather than being guessed or replaced with a pose.
    AnimationUnavailable {
        key: DomainEntityKey,
        reason: ProjectionUnavailable,
    },
    InvalidAnimation {
        key: DomainEntityKey,
    },
    /// Typed animation facts named an entity that is not present in the current
    /// authoritative view.
    UnknownAnimationKey {
        key: DomainEntityKey,
    },
    UiUnavailable {
        field: &'static str,
        reason: ProjectionUnavailable,
    },
    UiSchema(UiSchemaError),
}

impl fmt::Display for NormalProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongMode { found } => write!(
                f,
                "normal host projection requires Normal mode, found {} mode",
                found.name()
            ),
            Self::MissingNormalState => f.write_str("authoritative view has no Normal state"),
            Self::NonCanonicalTickDuration {
                numerator,
                denominator,
            } => write!(
                f,
                "authoritative tick duration {numerator}/{denominator} is not canonical 1/30"
            ),
            Self::StaleEntityGeneration { key, expected } => write!(
                f,
                "entity key generation {} does not match authoritative generation {expected}",
                key.generation().get()
            ),
            Self::EntityKeyMismatch { key } => {
                write!(f, "entity projection payload key does not match {key:?}")
            }
            Self::DuplicateEntityKey { key } => {
                write!(f, "duplicate authoritative domain entity key {key:?}")
            }
            Self::MissingHero => f.write_str("authoritative Normal view has no hero projection"),
            Self::UnsupportedActorProjection { key } => write!(
                f,
                "Normal slice has no actor projection boundary for non-hero key {key:?}"
            ),
            Self::PositionUnavailable { key, reason } => {
                write!(f, "position unavailable for {key:?}: {reason}")
            }
            Self::FacingUnavailable { key, reason } => {
                write!(f, "facing unavailable for {key:?}: {reason}")
            }
            Self::InvalidFacing { key, error } => {
                write!(f, "authoritative facing for {key:?} is invalid: {error}")
            }
            Self::AnimationUnavailable { key, reason } => {
                write!(f, "animation unavailable for {key:?}: {reason}")
            }
            Self::InvalidAnimation { key } => {
                write!(f, "animation facts for {key:?} are invalid")
            }
            Self::UnknownAnimationKey { key } => {
                write!(f, "animation facts name absent entity {key:?}")
            }
            Self::UiUnavailable { field, reason } => {
                write!(f, "UI field `{field}` unavailable: {reason}")
            }
            Self::UiSchema(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for NormalProjectionError {}

/// Explicit boundary describing additional actor projections available in the
/// current bounded Normal world.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalActorBoundary {
    /// The verified Normal slice exposes only the hero; no enemy/foe actor
    /// projection exists yet. Future grounded world actors must extend this
    /// typed boundary rather than reuse synthetic `FoeState` data.
    NoActorProjection,
}

/// Captured frame/stream metadata validated from the authoritative `GameView`.
/// All values are transport integers/rationals (no floating-point time).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalFrameMeta {
    pub session: SessionId,
    pub generation: GenerationId,
    pub tick: Tick,
    pub tick_duration: TickDuration,
}

/// Read-only typed entity inspection produced without animation facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalEntityView {
    pub key: DomainEntityKey,
    pub position: Position,
    pub facing: Facing,
    pub appearance: Appearance,
    /// Explicit typed client animation availability: the authoritative hero
    /// maps to `Unavailable(HeroAnimationNotModelled)` unless real validated
    /// typed semantic clip facts were supplied during projection preparation,
    /// in which case this is `Known(state)`. Never an inferred idle pose.
    pub animation: ClientAnimation,
}

/// Read-only inspection of the authoritative Normal view. This is available
/// even before animation profile/asset metadata exists: the hero's animation
/// is explicit typed `Unavailable(HeroAnimationNotModelled)`, which is valid
/// first-class presentation data for publication as well as inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalInspection {
    pub meta: NormalFrameMeta,
    pub ui: UiSnapshot,
    pub hero: NormalEntityView,
    pub actors: NormalActorBoundary,
    pub profile: NormalProfileIdentity,
    /// Mechanisms explicitly not implemented by the bounded Normal slice.
    pub unsupported_mechanisms: &'static [NormalUnsupportedMechanism],
    pub scope: &'static str,
}

/// Caller-supplied typed semantic animation facts for publication.
///
/// The host does not derive animation from movement, attack state, distance,
/// cooldown or default values. Callers may only pass actual typed semantic clip
/// facts keyed by an existing authoritative [`DomainEntityKey`]; entries are
/// validated (`AnimState::validate`, finite/typed fields only) and stored as
/// explicit `ClientAnimation::Known(state)` with the bounded mapping. Absence
/// of facts keeps the authoritative typed unavailable state; it is never
/// wrapped into `Known` or an idle pose. Keys not present in the current view
/// are rejected as [`NormalProjectionError::UnknownAnimationKey`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalAnimationFacts {
    states: BTreeMap<DomainEntityKey, ClientAnimation>,
}

impl NormalAnimationFacts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert validated typed semantic clip facts as explicit
    /// `ClientAnimation::Known`. A zero-duration animation is rejected
    /// explicitly rather than wrapped.
    pub fn insert(
        &mut self,
        key: DomainEntityKey,
        state: AnimState,
    ) -> Result<(), NormalProjectionError> {
        state
            .validate()
            .map_err(|_| NormalProjectionError::InvalidAnimation { key })?;
        self.states.insert(key, ClientAnimation::Known(state));
        Ok(())
    }

    pub fn get(&self, key: DomainEntityKey) -> Option<ClientAnimation> {
        self.states.get(&key).copied()
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }
}

/// Semantic visual id for one evidenced Sorceress opening card. Local to the
/// host presentation contract; not an exact D2R/classic asset identifier.
pub const fn opening_skill_visual_id(skill: OpeningSkill) -> VisualId {
    VisualId::new(0x0100 + opening_skill_code(skill) as u32)
}

/// Semantic title text template id for one opening skill.
pub const fn opening_skill_title_text_id(skill: OpeningSkill) -> UiTextId {
    UiTextId::new(0x0100 + opening_skill_code(skill))
}

/// Semantic description text template id for one opening skill.
pub const fn opening_skill_description_text_id(skill: OpeningSkill) -> UiTextId {
    UiTextId::new(0x0200 + opening_skill_code(skill))
}

/// Host-local semantic appearance for the hero entity.
pub const fn hero_appearance() -> Appearance {
    Appearance::new(HERO_VISUAL_ID, HERO_VARIANT)
}

const fn opening_skill_code(skill: OpeningSkill) -> u16 {
    match skill {
        OpeningSkill::FireBolt => 1,
        OpeningSkill::ChargedBolt => 2,
        OpeningSkill::IceBolt => 3,
    }
}

/// Validate and capture session/generation/tick/tick-duration metadata from the
/// authoritative read-only view. Non-Normal controllers and non-canonical tick
/// durations fail explicitly.
pub fn frame_meta(view: &GameView<'_>) -> Result<NormalFrameMeta, NormalProjectionError> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalProjectionError::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalProjectionError::MissingNormalState);
    }
    let duration = view.tick_duration_metadata();
    let numerator = duration.numerator_seconds();
    let denominator = duration.denominator_seconds();
    if numerator != 1 || denominator != 30 {
        return Err(NormalProjectionError::NonCanonicalTickDuration {
            numerator,
            denominator,
        });
    }
    Ok(NormalFrameMeta {
        session: SessionId::new(view.session_id().get()),
        generation: GenerationId::new(view.generation_id().get()),
        tick: Tick::new(view.tick().get()),
        tick_duration: CANONICAL_TICK_DURATION,
    })
}

/// Convert the authoritative projection inputs to typed read-only inspection.
///
/// Animation is explicitly `Unavailable(AnimationStateNotModelled)`; the hero's
/// genuine raw world position/facing and verified Normal HUD are mapped. A
/// synthetic controller is rejected rather than converted.
pub fn inspect_view(view: &GameView<'_>) -> Result<NormalInspection, NormalProjectionError> {
    let meta = frame_meta(view)?;
    let ui = client_ui(view)?;
    let (mut entity_views, actors) = collect_entity_views(view, None)?;
    let hero_index = entity_views
        .iter()
        .position(|(key, _)| key.domain() == DomainEntityId::Hero)
        .ok_or(NormalProjectionError::MissingHero)?;
    let (_, hero) = entity_views.remove(hero_index);
    if let Some((key, _)) = entity_views.first() {
        return Err(NormalProjectionError::UnsupportedActorProjection { key: *key });
    }
    let normal = view
        .normal()
        .ok_or(NormalProjectionError::MissingNormalState)?;
    Ok(NormalInspection {
        meta,
        ui,
        hero,
        actors,
        profile: normal.profile.clone(),
        unsupported_mechanisms: view.unsupported_normal_mechanisms(),
        scope: NORMAL_SLICE_SCOPE,
    })
}

/// Borrowed read-only projection view consumed by
/// [`d2s_client_api::ProjectionAdapter`].
///
/// It holds the actual authoritative [`GameView`] borrow and a pre-validated,
/// deterministic conversion of that view. The adapter only reads through
/// `visit_entities`/`ui_snapshot`; the renderer never receives a mutable
/// controller, and snapshotting never mutates the controller.
pub struct NormalProjectionView<'a> {
    view: GameView<'a>,
    meta: NormalFrameMeta,
    entities: Vec<(DomainEntityKey, ProjectedEntity)>,
    ui: UiSnapshot,
    actors: NormalActorBoundary,
}

impl fmt::Debug for NormalProjectionView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NormalProjectionView")
            .field("meta", &self.meta)
            .field("entities", &self.entities)
            .field("ui", &self.ui)
            .field("actors", &self.actors)
            .finish_non_exhaustive()
    }
}

impl<'a> NormalProjectionView<'a> {
    /// Build a validated projection view from the authoritative borrow plus
    /// caller-supplied typed semantic clip facts. Entities with validated facts
    /// carry explicit `ClientAnimation::Known`; entities without facts carry the
    /// authoritative typed `ClientAnimation::Unavailable` reason and remain
    /// valid for honest publication. Nothing is mutated.
    pub fn try_new(
        view: GameView<'a>,
        animation_facts: &NormalAnimationFacts,
    ) -> Result<Self, NormalProjectionError> {
        let meta = frame_meta(&view)?;
        let ui = client_ui(&view)?;
        let (entity_views, actors) = collect_entity_views(&view, Some(animation_facts))?;
        let mut entities = Vec::with_capacity(entity_views.len());
        for (key, entity) in entity_views {
            entities.push((
                key,
                ProjectedEntity {
                    visual: entity.appearance.visual,
                    variant: entity.appearance.variant,
                    position: entity.position,
                    facing: entity.facing,
                    animation: entity.animation,
                },
            ));
        }
        Ok(Self {
            view,
            meta,
            entities,
            ui,
            actors,
        })
    }

    pub fn meta(&self) -> NormalFrameMeta {
        self.meta
    }

    pub fn entities(&self) -> &[(DomainEntityKey, ProjectedEntity)] {
        &self.entities
    }

    pub fn ui(&self) -> &UiSnapshot {
        &self.ui
    }

    pub fn actor_boundary(&self) -> NormalActorBoundary {
        self.actors
    }

    /// The authoritative read-only source view this projection borrows from.
    pub fn source_view(&self) -> &GameView<'_> {
        &self.view
    }
}

impl ReadOnlyProjectionView for NormalProjectionView<'_> {
    type Key = DomainEntityKey;

    fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
        for (key, entity) in &self.entities {
            visit(*key, *entity);
        }
    }

    fn ui_snapshot(&self) -> UiSnapshot {
        self.ui.clone()
    }

    // The bounded Normal slice has no pending cosmetic event source; the
    // default empty repeatable visitor is intentional (no invented events).
}

fn collect_entity_views(
    view: &GameView<'_>,
    facts: Option<&NormalAnimationFacts>,
) -> Result<
    (
        Vec<(DomainEntityKey, NormalEntityView)>,
        NormalActorBoundary,
    ),
    NormalProjectionError,
> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalProjectionError::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalProjectionError::MissingNormalState);
    }
    let mut raw_inputs = Vec::new();
    view.visit_entity_projections(&mut |key, input| raw_inputs.push((key, input)));
    let expected_generation = view.generation_id().get();
    let mut entities: BTreeMap<DomainEntityKey, NormalEntityView> = BTreeMap::new();
    for (key, input) in raw_inputs {
        if key.generation().get() != expected_generation {
            return Err(NormalProjectionError::StaleEntityGeneration {
                key,
                expected: expected_generation,
            });
        }
        if entities.contains_key(&key) {
            return Err(NormalProjectionError::DuplicateEntityKey { key });
        }
        let entity = match input {
            EntityProjectionInput::Hero(hero) => {
                if hero.key != key {
                    return Err(NormalProjectionError::EntityKeyMismatch { key });
                }
                convert_hero(key, hero.position, hero.facing, hero.animation, facts)?
            }
            EntityProjectionInput::Foe(_) => {
                // Current Normal world produces no foe projections. Never
                // reinterpret synthetic distance/ids or legacy stats as actor
                // presentation data; future grounded actors extend this boundary.
                return Err(NormalProjectionError::UnsupportedActorProjection { key });
            }
        };
        entities.insert(key, entity);
    }
    if let Some(facts) = facts {
        for &key in facts.states.keys() {
            if !entities.contains_key(&key) {
                return Err(NormalProjectionError::UnknownAnimationKey { key });
            }
        }
    }
    if !entities
        .keys()
        .any(|key| key.domain() == DomainEntityId::Hero)
    {
        return Err(NormalProjectionError::MissingHero);
    }
    let actors = NormalActorBoundary::NoActorProjection;
    Ok((entities.into_iter().collect(), actors))
}

fn convert_hero(
    key: DomainEntityKey,
    position: ProjectionField<WorldPosition>,
    facing: ProjectionField<WorldFacing>,
    animation: ProjectionField<AnimationProjection>,
    facts: Option<&NormalAnimationFacts>,
) -> Result<NormalEntityView, NormalProjectionError> {
    let position = match position {
        ProjectionField::Available(point) => {
            // Exact raw Q16.16 integer transport; never float, never inferred.
            Position::from_raw(point.x.raw(), point.y.raw())
        }
        ProjectionField::Unavailable(reason) => {
            return Err(NormalProjectionError::PositionUnavailable { key, reason });
        }
    };
    let facing = match facing {
        ProjectionField::Available(unit) => {
            let (x_raw, y_raw) = unit.raw_components();
            // Checked fixed-point acceptance only: no re-normalization, no
            // cardinal snap, no y-axis inversion. Sprite-direction mapping is
            // a renderer/profile concern.
            Facing::from_fixed(FixedCoord::from_raw(x_raw), FixedCoord::from_raw(y_raw))
                .map_err(|error| NormalProjectionError::InvalidFacing { key, error })?
        }
        ProjectionField::Unavailable(reason) => {
            return Err(NormalProjectionError::FacingUnavailable { key, reason });
        }
    };
    let source_animation = match animation {
        ProjectionField::Unavailable(reason) => match reason {
            ProjectionUnavailable::AnimationStateNotModelled => {
                ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled)
            }
            other => {
                return Err(NormalProjectionError::AnimationUnavailable { key, reason: other });
            }
        },
        // `AnimationProjection` is intentionally uninhabited: the current
        // authoritative model cannot supply animation through it.
        ProjectionField::Available(never) => match never {},
    };
    let animation = match facts.and_then(|facts| facts.get(key)) {
        Some(animation) => animation,
        None => source_animation,
    };
    Ok(NormalEntityView {
        key,
        position,
        facing,
        appearance: hero_appearance(),
        animation,
    })
}

fn client_ui(view: &GameView<'_>) -> Result<UiSnapshot, NormalProjectionError> {
    let input = view.ui_projection();
    let revision = input.revision.get();
    let screen = match input.screen {
        UiProjectionScreen::Hud(hud) => UiScreen::Hud(HudUi {
            life: hud.life,
            max_life: hud.max_life,
            mana: require_ui_field(hud.mana, "mana")?,
            max_mana: require_ui_field(hud.max_mana, "max_mana")?,
            level: require_ui_field(hud.level, "level")?,
            experience: require_ui_field(hud.experience, "experience")?,
            experience_to_next: require_ui_field(hud.experience_to_next, "experience_to_next")?,
            gold: require_ui_field(hud.gold, "gold")?,
            kills: require_ui_field(hud.kills, "kills")?,
            elapsed_ticks: hud.elapsed_ticks,
        }),
        UiProjectionScreen::LevelUp(level) => UiScreen::LevelUp(LevelUpUi {
            offers: level
                .offers
                .iter()
                .map(|offer| CardOfferUi {
                    visual: opening_skill_visual_id(offer.skill),
                    variant: u16::from(offer.level),
                    title: opening_skill_title_text_id(offer.skill),
                    description: opening_skill_description_text_id(offer.skill),
                })
                .collect(),
        }),
        UiProjectionScreen::Pause => UiScreen::Pause,
    };
    let snapshot = UiSnapshot::new(revision, screen);
    snapshot
        .validate()
        .map_err(NormalProjectionError::UiSchema)?;
    Ok(snapshot)
}

fn require_ui_field<T: Copy>(
    field: ProjectionField<T>,
    name: &'static str,
) -> Result<T, NormalProjectionError> {
    match field {
        ProjectionField::Available(value) => Ok(value),
        ProjectionField::Unavailable(reason) => Err(NormalProjectionError::UiUnavailable {
            field: name,
            reason,
        }),
    }
}
