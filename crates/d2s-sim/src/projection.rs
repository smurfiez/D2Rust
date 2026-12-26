//! Read-only projection inputs for the future `d2s-client-api` adapter.
//!
//! The simulation never depends on `d2s-client-api` or Bevy. This module exposes the data a
//! host-side `ReadOnlyProjectionView` implementation needs to map authoritative state into
//! presentation projections:
//!
//! - stable domain entity keys carrying the authoritative `GenerationId` (hero and foes);
//! - a typed controller UI revision ([`UiRevision`]);
//! - hero/foe stats and action state;
//! - typed availability for presentation inputs the currently evidenced model does NOT define.
//!
//! Important honesty boundaries:
//! - The synthetic encounter has only a synthetic `distance` for foes and no authoritative
//!   hero position, facing or animation/frame state. Positions/facings/animations are therefore
//!   reported as [`ProjectionField::Unavailable`] rather than assuming `distance` equals screen
//!   coordinates or inferring animation from range, velocity or cooldown.
//! - Presentation positions, if added later, are logical 800x600-style pixels (right/down).
//! - Mana/max-mana is NOT derived from Energy: the current content documentation does not
//!   establish an Energy -> max mana relation. [`ProjectionUnavailable::ManaRelationNotEvidenced`]
//!   is explicit; a client adapter must leave mana outside declared supported presentation or
//!   return its own typed missing-content/projection-unavailable result.
//! - The synthetic cast currency and XP fields are explicitly synthetic prototype amounts, not
//!   claimed D2 mana/experience rules.

use std::fmt;

use d2s_model::{GenerationId, MAX_SAFE_INTEGER, NumericError, SupportedAct, SupportedClass, Tick};

use crate::game::{ActionState, LevelUpOffer, PlayState};
use crate::ids::FoeId;
use crate::opening::{Card, OpeningSkill};
use crate::synthetic::Health;

/// Controller-owned model-level UI revision, bounded to the canonical JSON-safe integer range.
///
/// It increments only on authoritative modal/content state changes, never on host/renderer
/// frames, and is rendered/validated by projection. The canonical save identity stores its raw
/// value, so the type enforces the same safe-integer bound instead of allowing an unsaveable
/// revision.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UiRevision(u64);

impl UiRevision {
    /// Initial authoritative UI revision for a newly constructed controller.
    pub const INITIAL: Self = Self(1);
    /// Highest representable/savable UI revision (the canonical safe-integer bound).
    pub const MAX: Self = Self(MAX_SAFE_INTEGER);

    /// Construct a bounded UI revision.
    pub fn new(raw: u64) -> Result<Self, NumericError> {
        if raw > MAX_SAFE_INTEGER {
            Err(NumericError::AboveMaxSafeInteger)
        } else {
            Ok(Self(raw))
        }
    }

    /// Raw numeric value for canonical save identity and command validation.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Checked increment, rejecting values above the safe-integer bound without wrapping.
    pub fn checked_next(self) -> Result<Self, NumericError> {
        let next = self.0.checked_add(1).ok_or(NumericError::Overflow)?;
        if next > MAX_SAFE_INTEGER {
            Err(NumericError::Overflow)
        } else {
            Ok(Self(next))
        }
    }
}

impl fmt::Display for UiRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Stable authoritative entity key for projection (`Key` of a future `ReadOnlyProjectionView`).
///
/// It carries the authoritative generation so a generation transition cannot alias old and new
/// domain entities. It is not a presentation slot or Bevy handle; the client adapter allocates
/// those monotonically.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DomainEntityKey {
    generation: GenerationId,
    domain: DomainEntityId,
}

impl DomainEntityKey {
    pub const fn new(generation: GenerationId, domain: DomainEntityId) -> Self {
        Self { generation, domain }
    }

    pub const fn generation(self) -> GenerationId {
        self.generation
    }

    pub const fn domain(self) -> DomainEntityId {
        self.domain
    }
}

/// Stable domain entity identity within a generation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DomainEntityId {
    Hero,
    Foe(FoeId),
}

/// Why a projection input is not available from the current authoritative model/content.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProjectionUnavailable {
    /// No authoritative hero/foe position exists in the current synthetic encounter; synthetic
    /// `distance` is not assumed to be a screen coordinate.
    PositionNotModelled,
    /// No authoritative facing direction exists in the current model.
    FacingNotModelled,
    /// No authoritative semantic animation timeline exists in the current model.
    AnimationStateNotModelled,
    /// The Energy -> max mana relation is not established by current content evidence, and the
    /// synthetic cast currency is not mana.
    ManaRelationNotEvidenced,
    /// Character level progression is not modelled in this prototype.
    LevelNotModelled,
    /// Experience and the next-level threshold are synthetic prototype amounts, not D2 XP rules.
    ExperienceRuleNotEvidenced,
    /// Gold is not modelled in this prototype.
    GoldNotModelled,
    /// Kill counting is not modelled in this prototype.
    KillsNotModelled,
}

impl fmt::Display for ProjectionUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PositionNotModelled => f.write_str("authoritative position is not modelled"),
            Self::FacingNotModelled => f.write_str("authoritative facing is not modelled"),
            Self::AnimationStateNotModelled => {
                f.write_str("authoritative animation state is not modelled")
            }
            Self::ManaRelationNotEvidenced => {
                f.write_str("max mana from Energy is not evidenced by current content")
            }
            Self::LevelNotModelled => f.write_str("character level is not modelled"),
            Self::ExperienceRuleNotEvidenced => {
                f.write_str("D2 experience rules are not evidenced in this prototype")
            }
            Self::GoldNotModelled => f.write_str("gold is not modelled"),
            Self::KillsNotModelled => f.write_str("kill count is not modelled"),
        }
    }
}

impl std::error::Error for ProjectionUnavailable {}

/// Typed projection input availability: either an authoritative value or an explicit reason.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProjectionField<T> {
    Available(T),
    Unavailable(ProjectionUnavailable),
}

impl<T: Copy> ProjectionField<T> {
    pub const fn value(self) -> Option<T> {
        match self {
            Self::Available(value) => Some(value),
            Self::Unavailable(_) => None,
        }
    }

    pub const fn unavailable_reason(self) -> Option<ProjectionUnavailable> {
        match self {
            Self::Available(_) => None,
            Self::Unavailable(reason) => Some(reason),
        }
    }
}

/// Logical screen-space position in whole pixels (x right, y down), 800x600-style layout.
///
/// Not currently produced by the synthetic encounter because it has no authoritative position.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScreenPointPx {
    pub x: i32,
    pub y: i32,
}

/// Logical screen-space facing as an 8-way cardinal index (0 = +x/right, increasing
/// counter-clockwise) matching the client presentation facing table.
///
/// Not currently produced because the authoritative model has no facing state.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScreenFacing {
    pub cardinal: u8,
}

/// Authoritative animation projection input.
///
/// The current model has no authoritative animation/frame timeline (no grounded semantic action,
/// facing-dependent clip, sequence or duration state). Every hero/foe projection therefore
/// reports `ProjectionField::Unavailable(ProjectionUnavailable::AnimationStateNotModelled)`.
/// This type is intentionally uninhabited today so a host adapter cannot fabricate or receive an
/// `Available` animation value until grounded authoritative animation state exists; future
/// grounded fields must extend/replace this type rather than inferring animation from synthetic
/// range, velocity or cooldown.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnimationProjection {}

/// Read-only hero projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeroProjectionInput {
    pub key: DomainEntityKey,
    pub class: SupportedClass,
    pub act: SupportedAct,
    /// Whether initial facts come from verified `d2s-content` or the explicit synthetic fixture.
    pub content_verified: bool,
    pub health: Health,
    /// Verified base attributes (from `sorceress.base_attributes`); `None` for the synthetic
    /// prototype, which has no content-backed attributes.
    pub attributes: Option<crate::content::HeroAttributes>,
    /// Synthetic prototype cast currency. This is NOT mana; do not map it to mana.
    pub cast_currency: u32,
    /// Synthetic prototype XP amount (not D2 experience).
    pub synthetic_xp: u32,
    pub pending_level_ups: u32,
    pub action: Option<ActionState>,
    pub position: ProjectionField<ScreenPointPx>,
    pub facing: ProjectionField<ScreenFacing>,
    /// Always explicitly unavailable until authoritative animation/frame semantics exist.
    pub animation: ProjectionField<AnimationProjection>,
}

/// Read-only foe projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoeProjectionInput {
    pub key: DomainEntityKey,
    pub id: FoeId,
    pub health: Health,
    /// Synthetic prototype distance in test distance units, not screen pixels.
    pub distance: u32,
    /// Synthetic eligibility predicate (alive and within synthetic cast range).
    pub target_eligible: bool,
    pub position: ProjectionField<ScreenPointPx>,
    pub facing: ProjectionField<ScreenFacing>,
    /// Always explicitly unavailable until authoritative animation/frame semantics exist.
    pub animation: ProjectionField<AnimationProjection>,
}

/// One entity's projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntityProjectionInput {
    Hero(HeroProjectionInput),
    Foe(FoeProjectionInput),
}

impl EntityProjectionInput {
    pub fn key(&self) -> DomainEntityKey {
        match self {
            Self::Hero(hero) => hero.key,
            Self::Foe(foe) => foe.key,
        }
    }

    pub fn position(&self) -> ProjectionField<ScreenPointPx> {
        match self {
            Self::Hero(hero) => hero.position,
            Self::Foe(foe) => foe.position,
        }
    }

    pub fn facing(&self) -> ProjectionField<ScreenFacing> {
        match self {
            Self::Hero(hero) => hero.facing,
            Self::Foe(foe) => foe.facing,
        }
    }

    pub fn animation(&self) -> ProjectionField<AnimationProjection> {
        match self {
            Self::Hero(hero) => hero.animation,
            Self::Foe(foe) => foe.animation,
        }
    }
}

/// One offered card on the level-up screen, mapped from authoritative card state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct OfferedCardProjection {
    pub skill: OpeningSkill,
    pub level: u8,
    /// Evidenced skill name (client-api owns visual id/text mapping).
    pub name: &'static str,
    /// 1 = Fire, 2 = Lightning, 3 = Cold.
    pub tree: u8,
}

impl OfferedCardProjection {
    pub fn from_card(card: Card) -> Self {
        Self {
            skill: card.skill,
            level: card.level,
            name: card.name(),
            tree: card.tree(),
        }
    }
}

/// Level-up screen projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelUpProjectionInput {
    pub offer: LevelUpOffer,
    pub offer_tick: Tick,
    pub offers: Vec<OfferedCardProjection>,
    /// True for the explicit unsupported non-opening level-up state (empty offers).
    pub unsupported_non_opening: bool,
}

/// HUD projection input.
///
/// Only life/max-life and elapsed ticks are authoritative/evidenced here. Mana/max-mana, level,
/// experience, experience-to-next, gold and kills are explicitly typed unavailable rather than
/// fabricated valid HUD counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudProjectionInput {
    pub life: u32,
    pub max_life: u32,
    pub mana: ProjectionField<u32>,
    pub max_mana: ProjectionField<u32>,
    pub level: ProjectionField<u32>,
    pub experience: ProjectionField<u64>,
    pub experience_to_next: ProjectionField<u64>,
    pub gold: ProjectionField<u64>,
    pub kills: ProjectionField<u32>,
    pub elapsed_ticks: u64,
}

/// Complete UI input for client-api snapshot mapping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiProjectionInput {
    pub revision: UiRevision,
    pub screen: UiProjectionScreen,
}

/// Screen variant mapped from authoritative `PlayState`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiProjectionScreen {
    Hud(HudProjectionInput),
    LevelUp(LevelUpProjectionInput),
    Pause,
}

impl UiProjectionInput {
    /// Build from authoritative controller state. The client adapter maps this into the
    /// versioned `UiSnapshot` screen; unavailable fields remain explicit.
    pub fn from_parts(
        revision: UiRevision,
        tick: Tick,
        state: &PlayState,
        hero: &crate::game::HeroState,
        rules: &crate::synthetic::SyntheticRules,
        synthetic_xp: u32,
        _pending_level_ups: u32,
    ) -> Self {
        match state {
            PlayState::Playing => Self {
                revision,
                screen: UiProjectionScreen::Hud(hud_input(tick, hero, rules, synthetic_xp)),
            },
            PlayState::Paused => Self {
                revision,
                screen: UiProjectionScreen::Pause,
            },
            PlayState::LevelUp(level) => Self {
                revision,
                screen: UiProjectionScreen::LevelUp(LevelUpProjectionInput {
                    offer: level.offer,
                    offer_tick: level.offer_tick,
                    offers: level
                        .cards
                        .iter()
                        .copied()
                        .map(OfferedCardProjection::from_card)
                        .collect(),
                    unsupported_non_opening: level.offer
                        == LevelUpOffer::UnsupportedNonOpeningLevelUp,
                }),
            },
        }
        // `synthetic_xp` and `pending_level_ups` are intentionally not used by the HUD
        // experience fields above: the synthetic prototype amounts are not D2 experience rules.
        // Keep them out of presentation until evidenced; hero/synthetic controls are exposed on
        // HeroProjectionInput for prototype tests.
    }
}

fn hud_input(
    tick: Tick,
    hero: &crate::game::HeroState,
    _rules: &crate::synthetic::SyntheticRules,
    _synthetic_xp: u32,
) -> HudProjectionInput {
    HudProjectionInput {
        life: hero.health.current(),
        max_life: hero.health.max(),
        mana: ProjectionField::Unavailable(ProjectionUnavailable::ManaRelationNotEvidenced),
        max_mana: ProjectionField::Unavailable(ProjectionUnavailable::ManaRelationNotEvidenced),
        level: ProjectionField::Unavailable(ProjectionUnavailable::LevelNotModelled),
        experience: ProjectionField::Unavailable(ProjectionUnavailable::ExperienceRuleNotEvidenced),
        experience_to_next: ProjectionField::Unavailable(
            ProjectionUnavailable::ExperienceRuleNotEvidenced,
        ),
        gold: ProjectionField::Unavailable(ProjectionUnavailable::GoldNotModelled),
        kills: ProjectionField::Unavailable(ProjectionUnavailable::KillsNotModelled),
        elapsed_ticks: tick.get(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    use d2s_model::{CommandEnvelope, CommandId};

    use crate::command::ClientCommand;
    use crate::game::{Game, GameInit};
    use crate::ids::{FoeId, SessionId};

    fn session() -> SessionId {
        SessionId::new(77).unwrap()
    }

    fn tick(n: u64) -> Tick {
        Tick::new(n).unwrap()
    }

    fn game_default() -> Game {
        Game::new(GameInit::synthetic(0x1234_5678, session())).unwrap()
    }

    fn pick_command(game: &Game, id: u64, index: u8) -> CommandEnvelope {
        CommandEnvelope::new(
            CommandId::new(id).unwrap(),
            game.view().session_id(),
            game.view().generation_id(),
            game.view().next_tick().unwrap(),
            0,
            Some(game.view().ui_revision().get()),
            ClientCommand::PickCard { index },
        )
        .unwrap()
    }

    #[test]
    fn typed_ui_revision_is_bounded_and_never_wraps() {
        assert_eq!(UiRevision::INITIAL.get(), 1);
        assert_eq!(UiRevision::MAX.get(), MAX_SAFE_INTEGER);
        assert_eq!(UiRevision::new(0).unwrap().get(), 0);
        assert_eq!(
            UiRevision::new(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(UiRevision::MAX.checked_next(), Err(NumericError::Overflow));
        assert_eq!(
            UiRevision::new(MAX_SAFE_INTEGER - 1)
                .unwrap()
                .checked_next()
                .unwrap(),
            UiRevision::MAX
        );
    }

    #[test]
    fn projection_inputs_expose_keys_stats_action_and_typed_unavailable_fields() {
        let mut game = game_default();
        assert!(!game.view().content_verified());
        assert_eq!(
            game.view().content_version().as_str(),
            crate::save::SYNTHETIC_CONTENT_VERSION
        );
        let generation = game.view().generation_id();
        assert_eq!(generation, crate::ids::INITIAL_GENERATION);

        // Stable generation-scoped keys for hero/foes in deterministic domain order.
        let hero_key = game.view().hero_key();
        assert_eq!(hero_key.generation(), generation);
        assert_eq!(hero_key.domain(), DomainEntityId::Hero);
        let foe_key = game.view().foe_key(FoeId::new(1));
        assert_eq!(foe_key.generation(), generation);
        assert_eq!(foe_key.domain(), DomainEntityId::Foe(FoeId::new(1)));
        assert!(hero_key < foe_key);
        let mut visited = Vec::new();
        game.view()
            .visit_entity_projections(&mut |key, entity| visited.push((key, entity)));
        assert_eq!(
            visited.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec![hero_key, foe_key]
        );
        let mut keys = BTreeSet::new();
        keys.insert(hero_key);
        keys.insert(foe_key);
        assert_eq!(keys.len(), 2);

        // Hero/foe stats and action state; positions/facings are explicitly unavailable rather
        // than derived from synthetic distance.
        let hero = game.view().hero_projection();
        assert_eq!(hero.key, hero_key);
        assert_eq!(hero.class, SupportedClass::Sorceress);
        assert_eq!(hero.act, SupportedAct::ActI);
        assert_eq!(hero.health.current(), 100);
        assert_eq!(hero.health.max(), 100);
        assert_eq!(hero.attributes, None);
        assert_eq!(hero.cast_currency, 10);
        assert!(hero.action.is_none());
        assert_eq!(
            hero.position.unavailable_reason(),
            Some(ProjectionUnavailable::PositionNotModelled)
        );
        assert_eq!(
            hero.facing.unavailable_reason(),
            Some(ProjectionUnavailable::FacingNotModelled)
        );
        assert_eq!(
            hero.animation.unavailable_reason(),
            Some(ProjectionUnavailable::AnimationStateNotModelled)
        );
        assert!(matches!(
            hero.animation,
            ProjectionField::Unavailable(ProjectionUnavailable::AnimationStateNotModelled)
        ));
        let roar = {
            let view = game.view();
            view.foes().next().unwrap().clone()
        };
        let foe_projection = game.view().foe_projection(&roar);
        assert_eq!(foe_projection.key, foe_key);
        assert_eq!(foe_projection.health.current(), 30);
        // Synthetic distance is exposed as such, never as a screen position.
        assert_eq!(foe_projection.distance, 10);
        assert!(foe_projection.target_eligible);
        assert_eq!(
            foe_projection.position.unavailable_reason(),
            Some(ProjectionUnavailable::PositionNotModelled)
        );
        assert_eq!(
            foe_projection.facing.unavailable_reason(),
            Some(ProjectionUnavailable::FacingNotModelled)
        );
        assert_eq!(
            foe_projection.animation.unavailable_reason(),
            Some(ProjectionUnavailable::AnimationStateNotModelled)
        );
        // A foe is alive/within synthetic range with a small synthetic distance; animation must
        // still be explicitly unavailable (never inferred from range/distance/eligibility).
        assert!(foe_projection.target_eligible);
        assert!(matches!(
            foe_projection.animation,
            ProjectionField::Unavailable(ProjectionUnavailable::AnimationStateNotModelled)
        ));
        // Both visited entity projections carry explicit animation unavailability.
        for (_, entity) in &visited {
            assert_eq!(
                entity.animation().unavailable_reason(),
                Some(ProjectionUnavailable::AnimationStateNotModelled)
            );
        }

        // HUD input: life/max life/elapsed ticks are authoritative; mana is never fabricated from
        // energy or synthetic currency; other unproven counters stay typed unavailable.
        let ui = game.view().ui_projection();
        assert_eq!(ui.revision, game.view().ui_revision());
        let UiProjectionScreen::Hud(hud) = ui.screen else {
            panic!("initial state should project a HUD");
        };
        assert_eq!(hud.life, 100);
        assert_eq!(hud.max_life, 100);
        assert_eq!(hud.elapsed_ticks, 0);
        assert_eq!(
            hud.mana.unavailable_reason(),
            Some(ProjectionUnavailable::ManaRelationNotEvidenced)
        );
        assert_eq!(
            hud.max_mana.unavailable_reason(),
            Some(ProjectionUnavailable::ManaRelationNotEvidenced)
        );
        assert_eq!(hud.mana.value(), None);
        assert_eq!(hud.max_mana.value(), None);
        assert_eq!(
            hud.level.unavailable_reason(),
            Some(ProjectionUnavailable::LevelNotModelled)
        );
        assert_eq!(
            hud.experience.unavailable_reason(),
            Some(ProjectionUnavailable::ExperienceRuleNotEvidenced)
        );
        assert_eq!(
            hud.experience_to_next.unavailable_reason(),
            Some(ProjectionUnavailable::ExperienceRuleNotEvidenced)
        );
        assert_eq!(
            hud.gold.unavailable_reason(),
            Some(ProjectionUnavailable::GoldNotModelled)
        );
        assert_eq!(
            hud.kills.unavailable_reason(),
            Some(ProjectionUnavailable::KillsNotModelled)
        );

        // Opening tick -> LevelUp projection offers the canonical triple at the new revision.
        let _ = game.step_tick().unwrap();
        let ui = game.view().ui_projection();
        let UiProjectionScreen::LevelUp(level_up) = ui.screen else {
            panic!("opening tick should project a level-up screen");
        };
        assert_eq!(level_up.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level_up.offer_tick, tick(1));
        assert!(!level_up.unsupported_non_opening);
        assert_eq!(
            level_up
                .offers
                .iter()
                .map(|offer| offer.name)
                .collect::<Vec<_>>(),
            vec!["Fire Bolt", "Charged Bolt", "Ice Bolt"]
        );
        assert_eq!(
            level_up
                .offers
                .iter()
                .map(|offer| offer.tree)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(ui.revision, game.view().ui_revision());

        // Between-tick pick updates action state and UI screen back to HUD without time advance.
        game.apply_commands(vec![pick_command(&game, 1, 1)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let hero = game.view().hero_projection();
        assert!(hero.action.is_some());
        assert_eq!(
            hero.action.as_ref().unwrap().skill,
            crate::opening::OpeningSkill::ChargedBolt
        );
        assert_eq!(
            hero.animation.unavailable_reason(),
            Some(ProjectionUnavailable::AnimationStateNotModelled)
        );
        // Casting/cooldown/action state must not invent animation either.
        {
            let view = game.view();
            let foe = view.foes().next().unwrap().clone();
            let foe_projection = view.foe_projection(&foe);
            assert_eq!(
                foe_projection.animation.unavailable_reason(),
                Some(ProjectionUnavailable::AnimationStateNotModelled)
            );
        }
        let UiProjectionScreen::Hud(hud) = game.view().ui_projection().screen else {
            panic!("post-pick should project a HUD");
        };
        assert_eq!(hud.elapsed_ticks, 1);

        // Pause projects Pause with a bumped typed revision.
        let paused = game.pause().unwrap();
        let ui = game.view().ui_projection();
        assert_eq!(ui.revision, paused.ui_revision);
        assert!(matches!(ui.screen, UiProjectionScreen::Pause));
    }
}
