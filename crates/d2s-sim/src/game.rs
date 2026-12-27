//! Authoritative fixed-tick controller and read-only view.
//!
//! `Game` is the host-owned mutable controller. It owns validation/admission, tick execution,
//! timers, pickups, the opening card offer, the synthetic encounter state, named RNG streams and
//! the authoritative UI revision. Presentation consumes only [`GameView`] (read-only), typed
//! command payloads and the read-only projection inputs in [`crate::projection`]; it never gets
//! mutable access to `Game`.
//!
//! Canonical model integration:
//! - Identities/time (`Tick`, `SessionId`, `GenerationId`, `CommandId`, `MAX_SAFE_INTEGER`,
//!   `TickDuration`), command envelopes/payloads and save headers/envelopes are owned by
//!   `d2s-model`; this crate re-exports and uses those exact types.
//! - Admission uses the canonical session-scoped `CommandLedger` for global `CommandId` dedup
//!   and per-target-tick contiguous `seq` cursors. A save/load preserves the complete ledger
//!   (including executed history) and pending envelopes are not re-recorded on resume.
//! - `Tick(0)` is initial construction. A successful step `N` ends at `N / 30` seconds. The
//!   canonical rational `TickDuration::TICK` is metadata; synthetic cooldown rules use separate
//!   integer sub-tick units (`TIME_UNITS_PER_TICK`), never a rounded float conversion.
//! - `GenerationId` uses the documented [`crate::ids::INITIAL_GENERATION`] (zero); zero is a
//!   valid canonical model value and is not rejected.
//! - Two honest construction paths exist: the explicitly synthetic prototype `Game::new` /
//!   `Game::new_synthetic` (test-mode, synthetic content token) and the verified-content
//!   `Game::new_verified` which extracts/validates the Sorceress / Act I initial facts from a
//!   `require_verified()` `d2s-content` manifest.
//! - Save export/load use the real canonical `SaveState<SimSavePayload>` / `SaveStateHeader`
//!   (schema/content identity, preserved session/generation, ledger snapshot, immutable slot
//!   allocator high-water/tombstones, UI revision and pending validated commands). An exhausted
//!   ledger cursor is an explicit unsupported save boundary, never a reset to tick-zero state.
//! - Failure atomicity remains clone-and-commit for this small prototype: the clone spans
//!   staged RNG, pending queue, canonical ledger, modal state, timers, presentation-slot
//!   allocator and content identity, so any typed error rolls back the complete transaction.
//!
//! Scope honesty: the encounter numbers are synthetic test amounts, not D2/D2 Survivors rules.
//! Verified content covers only initial attributes/life/cards for the four accepted records; it
//! does not claim complete Act I or world-replay resumption.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use d2s_content::encounter::EncounterSliceManifest;
use d2s_content::{CONTENT_SCHEMA, ContentError, ContentManifest};
use d2s_model::geometry::WorldPoint;
use d2s_model::{
    CommandEnvelope, CommandLedger, ContentVersion, GenerationId, NumericError,
    PresentationSlotAllocator, SupportedAct, SupportedClass,
};
use serde::{Deserialize, Deserializer, Serialize};

use crate::command::{
    ClientCommand, CommandReceipt, CommandRejectKind, CommandRejectReason, CommandRejection,
    command_name,
};
use crate::content::{HeroAttributes, VerifiedContent};
use crate::cooldown::Cooldown;
use crate::host::{FrameTicks, FrameTimeError, HostFrameAccumulator, InterpolationMetadata};
use crate::ids::{
    CommandId, FoeId, INITIAL_GENERATION, PickupId, RunSeed, SessionId, TICK_DURATION,
    TIME_UNITS_PER_TICK, Tick, TickDuration, TimerId, tick_checked_add,
};
use crate::monster::{HealthHalf, MonsterId};
use crate::movement::{
    HeroMovement, MotionEligibility, MoveIntent, MovementError, MovementModifier,
    base_step_with_modifiers, check_supported_modifiers,
};
use crate::normal_offers::{
    NormalOfferError, NormalOfferRuntime, OfferCardApplication, OfferCardKey, OfferCreationKind,
    OfferEpoch, OfferHand, card_application, draw_level_two_roll_samples, opening_skill_kind,
    roll_normal_level_two_offer,
};
use crate::normal_world::{
    NormalCombatWorld, NormalWorldError, NormalWorldStepOutcome, NormalWorldView,
    OpeningSkillSelection, StagedSpawnRequest,
};
use crate::opening::{
    Card, OpeningSkill, SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT, roll_opening_cards,
};
use crate::projection::{
    DomainEntityId, DomainEntityKey, EntityProjectionInput, FoeProjectionInput,
    HeroProjectionInput, NormalLifeShown, NormalStagedFixtureProjection,
    NormalWorldActorProjection, ProjectionField, ProjectionUnavailable, UiProjectionInput,
    UiProjectionScreen, UiRevision, normal_life_shown, project_ui_screen,
};
use crate::rng::{RngError, RngStreams, StreamSnapshot};
use crate::save::ContentIdentity;
use crate::skill_casts::{SkillCastState, SkillKind};
use crate::synthetic::{
    FoeState, GameTimer, Health, PickupEffect, ScenarioError, SyntheticPickup, SyntheticRules,
    SyntheticScenario,
};
use crate::timers::{TimerEntry, TimerError, TimerQueue};

/// Typed authoritative play state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PlayState {
    /// Normal gameplay: ticks advance.
    Playing,
    /// Paused by host/UI: direct ticks do not advance time, timers or RNG until resumed.
    Paused,
    /// Card pick pending: direct ticks report `NoAdvance`; a between-tick pick returns to `Playing`
    /// without advancing time.
    LevelUp(LevelUpState),
}

impl PlayState {
    pub fn name(&self) -> &'static str {
        match self {
            PlayState::Playing => "playing",
            PlayState::Paused => "paused",
            PlayState::LevelUp(level) => match level.offer {
                LevelUpOffer::OpeningFirstPick => "level_up_opening",
                LevelUpOffer::NormalLevelUp => "level_up_normal",
                LevelUpOffer::UnsupportedNonOpeningLevelUp => "level_up_unsupported",
            },
        }
    }
}

/// Why a `LevelUp` state is open.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LevelUpOffer {
    /// The run's first pick: one card per Sorceress tree, generated at the end of tick 1.
    OpeningFirstPick,
    /// A bounded Normal level-2 offer over the complete ten-card pool, generated only at the
    /// end of a completed tick after the authoritative world consumed one pending level-up.
    NormalLevelUp,
    /// A later level-up outside the bounded flows is not implemented. This typed state is an
    /// explicit, visible unsupported outcome; no card mechanics are guessed. Legacy synthetic
    /// and legacy movement-only controllers plus a normal world whose held skill is already
    /// rank 2 (requiring the unsupported level-3 pool) freeze in this state.
    UnsupportedNonOpeningLevelUp,
}

/// Typed `LevelUp` payload: the offered hand, its immutable identity (for supported offers) and
/// the tick whose end opened it.
///
/// `hand` is required for `OpeningFirstPick` and `NormalLevelUp` and is absent only on the
/// explicit legacy `UnsupportedNonOpeningLevelUp` empty-hand state. The field is serialized as
/// an explicit versioned [`OfferHand`] record; legacy opening saves without the field migrate
/// deterministically only when their opening cards are the canonical hand (never converting a
/// bad card/offer into an opening hand).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LevelUpState {
    pub offer_tick: Tick,
    pub offer: LevelUpOffer,
    /// Opening hand cards in canonical tree order for `OpeningFirstPick`; empty for normal and
    /// unsupported offers (a normal hand's canonical `CardKey`s live in the immutable [`OfferHand`]).
    pub cards: Vec<Card>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<OfferHand>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLevelUpState {
    offer_tick: Tick,
    offer: LevelUpOffer,
    cards: Vec<Card>,
    #[serde(default)]
    hand: Option<OfferHand>,
}

impl<'de> Deserialize<'de> for LevelUpState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawLevelUpState::deserialize(deserializer)?;
        let hand = match raw.hand {
            Some(hand) => Some(hand),
            None => match raw.offer {
                // Legacy opening save migration: only the canonical three-card hand at a
                // non-zero offer tick synthesizes the deterministic epoch-1 opening identity.
                // Any non-canonical card list stays without a hand so save validation reports the
                // precise reachability error rather than coercing it into an opening identity.
                LevelUpOffer::OpeningFirstPick => {
                    if raw.cards.len() == SORCERESS_TREE_COUNT
                        && raw.cards.as_slice() == SORCERESS_OPENING_HAND.as_slice()
                    {
                        let cards = [raw.cards[0], raw.cards[1], raw.cards[2]];
                        OfferEpoch::try_new(1).ok().and_then(|epoch| {
                            OfferHand::opening_first_pick(epoch, raw.offer_tick, cards).ok()
                        })
                    } else {
                        None
                    }
                }
                LevelUpOffer::NormalLevelUp | LevelUpOffer::UnsupportedNonOpeningLevelUp => None,
            },
        };
        Ok(LevelUpState {
            offer_tick: raw.offer_tick,
            offer: raw.offer,
            cards: raw.cards,
            hand,
        })
    }
}

impl LevelUpState {
    fn opening(offer_tick: Tick, cards: [Card; 3], hand: OfferHand) -> LevelUpState {
        LevelUpState {
            offer_tick,
            offer: LevelUpOffer::OpeningFirstPick,
            cards: cards.to_vec(),
            hand: Some(hand),
        }
    }

    fn normal_level_up(offer_tick: Tick, hand: OfferHand) -> LevelUpState {
        LevelUpState {
            offer_tick,
            offer: LevelUpOffer::NormalLevelUp,
            cards: Vec::new(),
            hand: Some(hand),
        }
    }

    fn unsupported_non_opening(offer_tick: Tick) -> LevelUpState {
        LevelUpState {
            offer_tick,
            offer: LevelUpOffer::UnsupportedNonOpeningLevelUp,
            cards: Vec::new(),
            hand: None,
        }
    }

    /// Validate internal immutable-hand agreement for the enclosing offer variant (schema,
    /// creation kind, opened tick and exact recomputed roll; no world/pool binding here).
    pub fn validate_hand_contract(&self) -> Result<(), NormalOfferError> {
        match self.offer {
            LevelUpOffer::OpeningFirstPick => {
                let hand = self
                    .hand
                    .as_ref()
                    .ok_or(NormalOfferError::MissingHandIdentity)?;
                if hand.creation != OfferCreationKind::OpeningFirstPick {
                    return Err(NormalOfferError::CreationMismatch {
                        expected: OfferCreationKind::OpeningFirstPick,
                        found: hand.creation,
                    });
                }
                hand.validate_opened_tick(self.offer_tick)?;
                hand.validate_structure()
            }
            LevelUpOffer::NormalLevelUp => {
                let hand = self
                    .hand
                    .as_ref()
                    .ok_or(NormalOfferError::MissingHandIdentity)?;
                if hand.creation != OfferCreationKind::NormalLevelUp {
                    return Err(NormalOfferError::CreationMismatch {
                        expected: OfferCreationKind::NormalLevelUp,
                        found: hand.creation,
                    });
                }
                hand.validate_opened_tick(self.offer_tick)?;
                hand.validate_structure()?;
                if hand.opener.is_none() {
                    return Err(NormalOfferError::NormalOfferMissingOpener);
                }
                Ok(())
            }
            LevelUpOffer::UnsupportedNonOpeningLevelUp => {
                if self.hand.is_some() {
                    return Err(NormalOfferError::UnexpectedHandIdentity);
                }
                Ok(())
            }
        }
    }
}

/// A named chosen action with generic cooldown state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionState {
    pub skill: OpeningSkill,
    pub cooldown: Cooldown,
}

/// Authoritative minimal hero state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeroState {
    pub health: Health,
    /// Verified content base attributes (`sorceress.base_attributes`); `None` for the explicit
    /// synthetic prototype, which has no content-backed attributes.
    pub attributes: Option<HeroAttributes>,
    /// Synthetic cast currency (test amount; not D2 mana).
    pub currency: u32,
    pub xp: u32,
    pub pending_level_ups: u32,
    pub action: Option<ActionState>,
}

/// Typed result of a direct `step_tick` call outside `Playing`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoAdvance {
    pub state: PlayState,
    /// Post-step boundary is unchanged (no time advanced).
    pub tick: Tick,
    pub ui_revision: UiRevision,
    pub pending_commands: usize,
}

/// One executed authoritative tick's report and post-step state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepReport {
    /// New post-step boundary (`previous + 1`).
    pub tick: Tick,
    /// `Tick(tick)` ends at `1/30 s` (metadata only; authoritative time is the tick index).
    pub post_state: PlayState,
    pub events: Vec<SimEvent>,
}

/// Typed result of `Game::step_tick`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TickOutcome {
    Stepped(StepReport),
    NoAdvance(NoAdvance),
}

/// Result of resolving admitted modal between-tick commands (currently card pick).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BetweenTickOutcome {
    /// Tick boundary is unchanged.
    pub tick: Tick,
    pub state: PlayState,
    pub ui_revision: UiRevision,
    pub applied: Vec<CommandId>,
    pub events: Vec<SimEvent>,
}

/// Result of a direct host pause/resume transition (no time advancement).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateTransition {
    pub tick: Tick,
    pub state: PlayState,
    pub ui_revision: UiRevision,
}

/// Result of driving one host frame through `Game::advance_host_frame`.
#[derive(Clone, Debug, PartialEq)]
pub struct HostFrameOutcome {
    pub planned_ticks: u32,
    pub ticks_executed: u32,
    /// Presentation interpolation alpha; `1.0` when final state is not `Playing`.
    pub alpha: f64,
    pub interpolation: InterpolationMetadata,
    pub tick: Tick,
    pub state: PlayState,
    pub events: Vec<SimEvent>,
    /// True when catch-up stopped early because a tick left `Playing` (or a step reported no
    /// advance) and the remaining planned ticks/carry were discarded.
    pub interrupted: bool,
}

/// Deterministic semantic events emitted in authoritative phase order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimEvent {
    TimerFired {
        timer_id: TimerId,
        effect: GameTimer,
    },
    TimerScheduledDeferred {
        timer_id: TimerId,
        due_tick: Tick,
        tag: u32,
    },
    PickupCollected {
        pickup_id: PickupId,
        effect: PickupEffect,
    },
    OfferOpened {
        offer_tick: Tick,
        offer: LevelUpOffer,
        cards: Vec<Card>,
        /// Immutable hand identity for supported offers; `None` for the explicit unsupported
        /// non-opening void.
        hand: Option<OfferHand>,
    },
    /// A bounded normal level-2 offer was skipped (no pick, no RNG draw, no clock advance, no
    /// cooldown/status reset and no pending refund).
    OfferSkipped {
        offer_tick: Tick,
        offer_epoch: OfferEpoch,
        skip_remaining: u8,
    },
    CardPicked {
        card: Card,
        index: u8,
    },
    CastStarted {
        skill: OpeningSkill,
        target: FoeId,
        damage: u32,
        currency_spent: u32,
        cooldown_after_units: i64,
    },
    /// Complete ephemeral outcome of the one authoritative bounded Normal world step run after
    /// hero movement in this tick. Carries the tick label and raw world identities/events so a
    /// host can inspect actor hits, casts, projectile events, pickups and half health without
    /// re-applying any of them.
    NormalWorldStep {
        tick: Tick,
        outcome: Box<NormalWorldStepOutcome>,
    },
}

/// Controller construction input. `scenario` is explicitly synthetic Gate 1 encounter content.
///
/// This is the stable public test-mode prototype input. `Game::new` constructs a synthetic
/// prototype game with the explicit synthetic content token (never a verified build identity).
/// `Game::new_verified` uses the same init plus a verified `d2s-content` manifest and takes the
/// hero's starting health/attributes/card shape from that content instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameInit {
    pub session: SessionId,
    pub generation: GenerationId,
    pub seed: RunSeed,
    pub scenario: SyntheticScenario,
}

impl GameInit {
    /// Default synthetic encounter with an explicit session and seed. Generation starts at the
    /// documented initial generation [`INITIAL_GENERATION`] (zero, a valid canonical model value).
    pub fn synthetic(seed: u32, session: SessionId) -> GameInit {
        GameInit {
            session,
            generation: INITIAL_GENERATION,
            seed: RunSeed::new(seed),
            scenario: SyntheticScenario::default(),
        }
    }
}

/// Schema version of the serialized normal-mode controller substate.
pub const NORMAL_MODE_SCHEMA_VERSION: u32 = 1;

/// Schema version of the explicit embedded Normal world save payload.
pub const NORMAL_WORLD_SAVE_SCHEMA_VERSION: u32 = 3;

/// Construction input for the bounded Normal-mode controller slice.
///
/// Deliberately separate from [`GameInit`]: normal mode has no synthetic
/// encounter scenario, synthetic hero health/currency or synthetic rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalGameInit {
    pub session: SessionId,
    pub generation: GenerationId,
    pub seed: RunSeed,
}

impl NormalGameInit {
    /// Explicit session/generation/run-seed construction input.
    pub const fn new(session: SessionId, generation: GenerationId, seed: RunSeed) -> Self {
        Self {
            session,
            generation,
            seed,
        }
    }

    /// Fresh Normal run: documented initial generation (zero) and run seed.
    pub fn fresh_start(seed: u32, session: SessionId) -> Self {
        Self {
            session,
            generation: INITIAL_GENERATION,
            seed: RunSeed::new(seed),
        }
    }
}

/// Explicit opening plan of a bounded Normal staged combat fixture.
///
/// There is no implicit opening card. `CanonicalFirstHand` preserves the fresh-run first-card
/// semantics (the world starts with no known skill; the canonical three-card hand is rolled on
/// tick 1 with three gameplay draws and the player picks one through the typed modal command).
/// `PinnedOpeningSkill` is an explicit fixture-only shortcut that declares one chosen opening
/// skill before gameplay; it marks itself as pinned, offers no first hand and consumes no
/// opening draw (documented staged-fixture deviation, never silently Fire Bolt).
///
/// This marker is non-authoritative fixture metadata: the world snapshot's skill mask,
/// cooldowns, actors, half health and progress remain authoritative. Save validation checks
/// every source-observable constraint for each mode and the loader preserves the stored marker
/// verbatim; it never coercively converts one mode into the other or replays an opening draw.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NormalFixtureOpening {
    CanonicalFirstHand,
    PinnedOpeningSkill(OpeningSkill),
}

impl NormalFixtureOpening {
    pub const fn name(self) -> &'static str {
        match self {
            Self::CanonicalFirstHand => "canonical_first_hand",
            Self::PinnedOpeningSkill(_) => "pinned_opening_skill",
        }
    }

    pub const fn pinned_skill(self) -> Option<OpeningSkill> {
        match self {
            Self::CanonicalFirstHand => None,
            Self::PinnedOpeningSkill(skill) => Some(skill),
        }
    }
}

/// Explicit input for the bounded Normal staged-fixture constructor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalStagedFixture {
    pub opening: NormalFixtureOpening,
    pub spawns: Vec<StagedSpawnRequest>,
}

impl NormalStagedFixture {
    /// Fresh opening hand is rolled on tick 1 with the staged spawns; no skill is known before
    /// the typed between-tick pick.
    pub fn canonical_first_hand(spawns: Vec<StagedSpawnRequest>) -> Self {
        Self {
            opening: NormalFixtureOpening::CanonicalFirstHand,
            spawns,
        }
    }

    /// Explicitly pinned opening skill for deterministic staged fixtures (recorded in the
    /// fixture marker; never an implicit default).
    pub fn pinned_opening(skill: OpeningSkill, spawns: Vec<StagedSpawnRequest>) -> Self {
        Self {
            opening: NormalFixtureOpening::PinnedOpeningSkill(skill),
            spawns,
        }
    }
}

/// Verified manifests retained by an active Normal world controller for its one-time opening
/// selection transition; never serialized (load receives manifests from the host).
#[derive(Clone, Debug)]
pub(crate) struct NormalGameContent {
    pub(crate) base: ContentManifest,
    pub(crate) opening: ContentManifest,
    pub(crate) encounter: EncounterSliceManifest,
}

/// Source `lifeShown` presentation in the legacy synthetic [`Health`] fields.
pub(crate) fn normal_health_shown_from_half(half: HealthHalf) -> Result<Health, &'static str> {
    let shown: NormalLifeShown = normal_life_shown(half.current(), half.max());
    if shown.max == 0 {
        return Err("normal shown maximum life must be positive");
    }
    let mut health =
        Health::full(shown.max).map_err(|_| "normal shown maximum life must be positive")?;
    health.apply_damage(shown.max.saturating_sub(shown.current));
    Ok(health)
}

/// Derive the legacy Normal action mirror from the authoritative world skill state. The world
/// remains the single cooldown/known-mask authority; this is a validated projection mirror.
pub(crate) fn normal_action_from_skills(
    skills: &SkillCastState,
) -> Result<Option<ActionState>, &'static str> {
    let mut selected = None;
    for kind in SkillKind::ALL {
        if skills.is_known(kind) {
            if selected.is_some() {
                return Err("normal world has more than one known opening skill");
            }
            selected = Some(kind);
        }
    }
    let Some(kind) = selected else {
        return Ok(None);
    };
    let skill = match kind {
        SkillKind::FireBolt => OpeningSkill::FireBolt,
        SkillKind::ChargedBolt => OpeningSkill::ChargedBolt,
        SkillKind::IceBolt => OpeningSkill::IceBolt,
    };
    let cooldown = Cooldown::from_remaining_units(skills.cooldown(kind).remaining_units())
        .map_err(|_| "normal world cooldown is outside the bounded cooldown range")?;
    Ok(Some(ActionState { skill, cooldown }))
}

/// Coarse controller mode for honest inspection (never inferred from saved fields).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GameModeKind {
    /// Explicit synthetic Gate 1 prototype encounter.
    Synthetic,
    /// Verified Normal Act I Sorceress movement slice.
    Normal,
}

impl GameModeKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Synthetic => "synthetic",
            Self::Normal => "normal",
        }
    }
}

/// Typed Normal-slice mechanisms that are intentionally unsupported until
/// their own modules connect. They are never filled with guessed defaults.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalUnsupportedMechanism {
    /// Enemy/actor update phases (no actors are spawned in this slice).
    ActorUpdate,
    /// Full spawn director and RNG sequence.
    SpawnDirector,
    /// Combat/damage/armor calculations.
    Combat,
    /// Projectile creation/movement/collision.
    Projectiles,
    /// Monster/potion/gold/item drops.
    Drops,
    /// Full level-up/upgrade/skill tree progression beyond the opening pick.
    FullUpgrades,
    /// Semantic animation clip/frame selection (projection stays typed unavailable).
    AnimationProfile,
    /// Roster rows beyond the bounded Fallen1/Zombie1 staged actors, champions and elites.
    OtherRosterChampionsAndElites,
    /// Props, scenery, walls, chests and shrines.
    PropsSceneryAndChests,
    /// Hostile monster projectiles.
    HostileProjectiles,
    /// Hero movement-speed/status modifiers.
    MovementSpeedModifiers,
    /// Non-opening actions and menus.
    OtherActions,
}

impl NormalUnsupportedMechanism {
    pub const ALL: [Self; 7] = [
        Self::ActorUpdate,
        Self::SpawnDirector,
        Self::Combat,
        Self::Projectiles,
        Self::Drops,
        Self::FullUpgrades,
        Self::AnimationProfile,
    ];

    /// Remaining unsupported mechanisms when the bounded staged combat world is active.
    pub const WORLD_ACTIVE: [Self; 9] = [
        Self::SpawnDirector,
        Self::OtherRosterChampionsAndElites,
        Self::PropsSceneryAndChests,
        Self::Drops,
        Self::HostileProjectiles,
        Self::FullUpgrades,
        Self::MovementSpeedModifiers,
        Self::AnimationProfile,
        Self::OtherActions,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ActorUpdate => "actor_update",
            Self::SpawnDirector => "spawn_director",
            Self::Combat => "combat",
            Self::Projectiles => "projectiles",
            Self::Drops => "drops",
            Self::FullUpgrades => "full_upgrades",
            Self::AnimationProfile => "animation_profile",
            Self::OtherRosterChampionsAndElites => "other_roster_champions_and_elites",
            Self::PropsSceneryAndChests => "props_scenery_and_chests",
            Self::HostileProjectiles => "hostile_projectiles",
            Self::MovementSpeedModifiers => "movement_speed_modifiers",
            Self::OtherActions => "other_actions",
        }
    }
}

/// Verified content identity and source proof for the bounded Normal profile.
///
/// Built only from a verified four-record Sorceress/Act I manifest plus the
/// verified Sorceress opening-evidence manifest; persisted with normal saves
/// and revalidated on load.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalProfileIdentity {
    pub class: SupportedClass,
    pub act: SupportedAct,
    pub base_content_version: ContentVersion,
    pub opening_content_version: ContentVersion,
    pub attributes: HeroAttributes,
    pub max_life: u32,
    pub max_mana: u32,
    pub regular_cast_mana_cost: u32,
    pub starting_energy: u32,
}

impl NormalProfileIdentity {
    /// Validate both manifests and extract the verified, gearless level-1
    /// Sorceress Normal facts (80 life, Str 10/Dex 25/Vit 10/Energy 35,
    /// 35 mana with zero ordinary cast mana cost, empty initial hands).
    pub fn from_content(
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Self, ContentError> {
        let verified = VerifiedContent::sorceress_act_i(base_manifest)?;
        verified.validate_game_initial()?;
        let opening = opening_manifest.sorceress_opening()?;
        let attributes = verified.attributes();
        if attributes != HeroAttributes::new(10, 25, 10, 35) || verified.max_life() != 80 {
            return Err(ContentError::Unsupported {
                code: "NORMAL_PROFILE_MISMATCH",
                detail: format!(
                    "Normal Sorceress slice requires verified level-1 attributes 10/25/10/35 and 80 life; got {:?} and {} life",
                    attributes,
                    verified.max_life()
                ),
            });
        }
        let u32_from = |value: u64, field: &str| {
            u32::try_from(value).map_err(|_| ContentError::FieldInvalid {
                path: format!("sorceress.initial_mana.{field}"),
                detail: format!("value {value} does not fit u32"),
            })
        };
        let max_mana = u32_from(opening.mana().mana_at_level_1(), "mana_at_level_1")?;
        let regular_cast_mana_cost = u32_from(
            opening.mana().regular_cast_mana_cost(),
            "regular_cast_mana_cost",
        )?;
        let starting_energy = u32_from(opening.mana().starting_energy(), "starting_energy")?;
        if max_mana != 35 || regular_cast_mana_cost != 0 || starting_energy != 35 {
            return Err(ContentError::Unsupported {
                code: "NORMAL_PROFILE_MISMATCH",
                detail: format!(
                    "Normal Sorceress slice requires level-1 mana 35 with zero ordinary cast cost and starting Energy 35; got mana {max_mana}, cost {regular_cast_mana_cost}, energy {starting_energy}"
                ),
            });
        }
        let opening_content_version = ContentVersion::new(format!(
            "{CONTENT_SCHEMA}:{}",
            opening_manifest.content_hash()
        ))
        .map_err(|_| ContentError::FieldInvalid {
            path: "normal.opening_content_version".to_owned(),
            detail: "opening content version token must be non-empty".to_owned(),
        })?;
        let profile = Self {
            class: SupportedClass::Sorceress,
            act: SupportedAct::ActI,
            base_content_version: verified.content_version().clone(),
            opening_content_version,
            attributes,
            max_life: verified.max_life(),
            max_mana,
            regular_cast_mana_cost,
            starting_energy,
        };
        profile
            .validate_canonical()
            .map_err(|detail| ContentError::Unsupported {
                code: "NORMAL_PROFILE_MISMATCH",
                detail: detail.to_owned(),
            })?;
        Ok(profile)
    }

    /// Canonical bounded Normal Sorceress profile validation (used on
    /// construction and save restore).
    pub fn validate_canonical(&self) -> Result<(), &'static str> {
        if self.class != SupportedClass::Sorceress {
            return Err("normal profile class must be sorceress");
        }
        if self.act != SupportedAct::ActI {
            return Err("normal profile act must be act_i");
        }
        if self.attributes != HeroAttributes::new(10, 25, 10, 35) {
            return Err("normal profile attributes must be Sorceress 10/25/10/35");
        }
        if self.max_life != 80 {
            return Err("normal profile maximum life must be 80");
        }
        if self.max_mana != 35 {
            return Err("normal profile maximum mana must be 35");
        }
        if self.regular_cast_mana_cost != 0 {
            return Err("normal profile ordinary cast mana cost must be 0");
        }
        if self.starting_energy != 35 {
            return Err("normal profile starting energy must be 35");
        }
        Ok(())
    }
}

/// Authoritative Normal-mode substate stored in `Game` and saved verbatim.
///
/// Holds the real hero movement state (position/facing/active motion stage),
/// verified profile identity, bounded mana/level/gold/kills fields and schema
/// version. XP and pending level-ups remain in the canonical [`HeroState`].
/// No source status/modifier field is stored: unmodelled afflictions are
/// rejected through the movement modifier guard instead of being serialized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalModeState {
    pub schema_version: u32,
    pub profile: NormalProfileIdentity,
    pub movement: HeroMovement,
    pub mana_current: u32,
    pub mana_max: u32,
    pub level: u32,
    pub run_gold: u64,
    pub kills: u32,
    /// Versioned Normal offer epoch/skip ledger (`Some` for a bounded staged Normal world;
    /// omitted for legacy movement-only saves so their legacy wire bytes stay unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_runtime: Option<NormalOfferRuntime>,
}

impl NormalModeState {
    fn initial(profile: NormalProfileIdentity) -> Self {
        let max_mana = profile.max_mana;
        Self {
            schema_version: NORMAL_MODE_SCHEMA_VERSION,
            profile,
            movement: HeroMovement::INITIAL,
            mana_current: max_mana,
            mana_max: max_mana,
            level: 1,
            run_gold: 0,
            kills: 0,
            offer_runtime: None,
        }
    }

    /// Validate the bounded Normal-mode structural invariants shared by the
    /// movement-only slice and an embedded combat world: schema, canonical profile, full
    /// 35/35 mana (ordinary casts spend 0), zero run gold (no verified gold source) and a
    /// valid hero movement state.
    ///
    /// Progress fields (`level`, `kills`) are structural here because an active bounded world
    /// derives them from its authoritative experience/actor state (level 1..=3, dead-actor
    /// count). The legacy movement-only reachability constraints (level exactly 1 and zero
    /// kills) are enforced by the save loader for world-less payloads, never by fabricating a
    /// world level of 1 when the embedded world progressed.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != NORMAL_MODE_SCHEMA_VERSION {
            return Err("unsupported normal mode schema version");
        }
        self.profile.validate_canonical()?;
        if self.mana_max != self.profile.max_mana {
            return Err("normal saved mana maximum does not match profile");
        }
        if self.mana_current > self.mana_max {
            return Err("normal saved mana current exceeds maximum");
        }
        if self.mana_current != self.mana_max {
            return Err("normal slice keeps full mana (no ordinary cast spend)");
        }
        if self.run_gold != 0 {
            return Err("normal saved run gold must be 0 for this slice");
        }
        if self.level == 0 {
            return Err("normal saved level must be positive");
        }
        if let Some(runtime) = &self.offer_runtime
            && runtime.validate().is_err()
        {
            return Err("normal saved offer runtime is invalid");
        }
        self.movement
            .validate()
            .map_err(|_| "normal saved hero movement state is invalid")?;
        Ok(())
    }
}

/// Internal mode discriminator: cleared synthetic prototype or Normal slice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GameMode {
    Synthetic,
    Normal(NormalModeState),
}

/// Typed construction errors (host must surface, never silently fall back).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameInitError {
    Scenario(ScenarioError),
    /// Verified content extraction/validation failed (unverified, missing, mismatched or
    /// unsupported slice).
    Content(ContentError),
    /// The synthetic scenario's hero health disagrees with the verified content starting life.
    HeroHealthMismatch {
        expected: u32,
        found: u32,
    },
    Timer(TimerError),
    /// Initial RNG stream construction failed a checked draw boundary (typed, never panics).
    Rng(RngError),
    /// Bounded Normal combat world construction failed (content binding, actor id/geometry,
    /// profile mismatch or unsupported staged request).
    NormalWorld(NormalWorldError),
}

impl From<ScenarioError> for GameInitError {
    fn from(value: ScenarioError) -> GameInitError {
        GameInitError::Scenario(value)
    }
}

impl From<ContentError> for GameInitError {
    fn from(value: ContentError) -> GameInitError {
        GameInitError::Content(value)
    }
}

impl From<RngError> for GameInitError {
    fn from(value: RngError) -> GameInitError {
        GameInitError::Rng(value)
    }
}

impl From<NormalWorldError> for GameInitError {
    fn from(value: NormalWorldError) -> GameInitError {
        GameInitError::NormalWorld(value)
    }
}

impl fmt::Display for GameInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GameInitError::Scenario(err) => write!(f, "invalid synthetic scenario: {err}"),
            GameInitError::Content(err) => write!(f, "invalid verified content: {err}"),
            GameInitError::HeroHealthMismatch { expected, found } => write!(
                f,
                "scenario hero health {found} does not match verified content starting life {expected}"
            ),
            GameInitError::Timer(err) => write!(f, "invalid initial timer schedule: {err}"),
            GameInitError::Rng(err) => write!(f, "invalid initial RNG streams: {err}"),
            GameInitError::NormalWorld(err) => write!(f, "invalid Normal staged world: {err}"),
        }
    }
}

impl std::error::Error for GameInitError {}

/// Typed simulation errors (never guessed approximations or wrapping counters).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimError {
    TickOverflow(NumericError),
    Cooldown(crate::cooldown::CooldownError),
    Timer(TimerError),
    /// A required authoritative RNG draw failed its checked safe-integer counter boundary. The
    /// controller transaction rolls back completely (stage clone/commit), never partially.
    Rng(RngError),
    FrameTime(FrameTimeError),
    UiRevisionOverflow,
    CurrencyOverflow,
    XpOverflow,
    CommandExecution {
        reason: &'static str,
    },
    InvalidStateTransition {
        from: &'static str,
        action: &'static str,
    },
    /// Typed hero movement failure (modifier guard, bounds, geometry or eligibility).
    Movement(MovementError),
    /// Bounded Normal combat world failure (transaction already rolled back).
    /// Boxed only as an in-memory error payload so the controller error stays
    /// compact; diagnostics, equality and public meaning are unchanged.
    NormalWorld(Box<NormalWorldError>),
    /// Bounded Normal offer identity/application failure (transaction already rolled back).
    NormalOffer(NormalOfferError),
}

impl From<NumericError> for SimError {
    fn from(value: NumericError) -> SimError {
        SimError::TickOverflow(value)
    }
}

impl From<crate::cooldown::CooldownError> for SimError {
    fn from(value: crate::cooldown::CooldownError) -> SimError {
        SimError::Cooldown(value)
    }
}

impl From<TimerError> for SimError {
    fn from(value: TimerError) -> SimError {
        SimError::Timer(value)
    }
}

impl From<RngError> for SimError {
    fn from(value: RngError) -> SimError {
        SimError::Rng(value)
    }
}

impl From<FrameTimeError> for SimError {
    fn from(value: FrameTimeError) -> SimError {
        SimError::FrameTime(value)
    }
}

impl From<MovementError> for SimError {
    fn from(value: MovementError) -> SimError {
        SimError::Movement(value)
    }
}

impl From<NormalWorldError> for SimError {
    fn from(value: NormalWorldError) -> SimError {
        SimError::NormalWorld(Box::new(value))
    }
}

impl From<NormalOfferError> for SimError {
    fn from(value: NormalOfferError) -> SimError {
        SimError::NormalOffer(value)
    }
}

impl fmt::Display for SimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SimError::TickOverflow(err) => write!(f, "{err}"),
            SimError::Cooldown(err) => write!(f, "cooldown error: {err}"),
            SimError::Timer(err) => write!(f, "timer error: {err}"),
            SimError::Rng(err) => write!(f, "RNG error: {err}"),
            SimError::FrameTime(err) => write!(f, "host frame time error: {err}"),
            SimError::UiRevisionOverflow => f.write_str("authoritative ui revision overflow"),
            SimError::CurrencyOverflow => f.write_str("synthetic currency overflow"),
            SimError::XpOverflow => f.write_str("synthetic xp overflow"),
            SimError::CommandExecution { reason } => {
                write!(f, "command execution failed: {reason}")
            }
            SimError::InvalidStateTransition { from, action } => {
                write!(f, "cannot {action} from state {from}")
            }
            SimError::Movement(err) => write!(f, "hero movement error: {err}"),
            SimError::NormalWorld(err) => write!(f, "Normal world error: {}", err.as_ref()),
            SimError::NormalOffer(err) => write!(f, "Normal offer error: {err}"),
        }
    }
}

impl std::error::Error for SimError {}

/// Read-only view for future presentation/projection. Holds `&Game`; it never exposes mutable
/// controller/state access.
#[derive(Debug)]
pub struct GameView<'a> {
    game: &'a Game,
}

impl GameView<'_> {
    pub fn tick(&self) -> Tick {
        self.game.tick
    }

    /// Canonical rational one-tick metadata (`1/30` s). Authoritative systems use integer ticks;
    /// synthetic cooldown rules use separate integer sub-tick units.
    pub fn tick_duration_metadata(&self) -> TickDuration {
        TICK_DURATION
    }

    pub fn state(&self) -> &PlayState {
        &self.game.state
    }

    pub fn is_playing(&self) -> bool {
        matches!(self.game.state, PlayState::Playing)
    }

    /// Coarse mode of this controller (synthetic prototype or verified Normal slice).
    pub fn mode(&self) -> GameModeKind {
        match &self.game.mode {
            GameMode::Synthetic => GameModeKind::Synthetic,
            GameMode::Normal(_) => GameModeKind::Normal,
        }
    }

    /// Whether this is the verified Normal-mode controller slice.
    pub fn is_normal(&self) -> bool {
        matches!(self.game.mode, GameMode::Normal(_))
    }

    /// Authoritative Normal-mode substate when in normal mode. Synthetic games return `None`
    /// rather than inventing a normal hero pose/profile.
    pub fn normal(&self) -> Option<&NormalModeState> {
        match &self.game.mode {
            GameMode::Normal(normal) => Some(normal),
            GameMode::Synthetic => None,
        }
    }

    /// Typed Normal-slice mechanisms that are intentionally not implemented yet.
    /// Empty for the synthetic prototype (which has its own explicitly synthetic rules).
    /// Movement-only Normal keeps the original list; an active bounded staged world reports the
    /// remaining world mechanisms (actor/combat/projectile phases are provided by that world).
    pub fn unsupported_normal_mechanisms(&self) -> &'static [NormalUnsupportedMechanism] {
        match (&self.game.mode, &self.game.normal_world) {
            (GameMode::Normal(_), Some(_)) => &NormalUnsupportedMechanism::WORLD_ACTIVE,
            (GameMode::Normal(_), None) => &NormalUnsupportedMechanism::ALL,
            (GameMode::Synthetic, _) => &[],
        }
    }

    /// Remaining bounded-world unsupported mechanisms (the world module's typed list), or empty
    /// when no Normal combat world is active.
    pub fn normal_world_unsupported(
        &self,
    ) -> &'static [crate::normal_world::NormalWorldUnsupported] {
        match &self.game.normal_world {
            Some(_) => NormalCombatWorld::unsupported_mechanisms(),
            None => &[],
        }
    }

    /// Read-only access to the active bounded Normal combat world, if any. Exposes immutable
    /// getters/snapshots only; presentation never receives mutable world access.
    pub fn normal_world(&self) -> Option<&NormalCombatWorld> {
        self.game.normal_world.as_ref()
    }

    /// Read-only deterministic world view (actors/positions/facings/semantic animation, live
    /// projectiles, gems, skill cooldowns, half health and XP progress), if active.
    pub fn normal_world_view(&self) -> Option<NormalWorldView> {
        self.game.normal_world.as_ref().map(|world| world.view())
    }

    /// Explicit staged-fixture marker plus the bounded world view and opening plan.
    pub fn normal_staged_fixture(&self) -> Option<NormalStagedFixtureProjection> {
        let world = self.game.normal_world.as_ref()?;
        let opening = self.game.normal_fixture?;
        Some(NormalStagedFixtureProjection {
            scenario: world.scenario(),
            staged_fixture: world.is_staged_fixture(),
            opening,
            world: world.view(),
        })
    }

    /// Explicit fixture opening marker for an active world.
    pub fn normal_fixture_opening(&self) -> Option<NormalFixtureOpening> {
        self.game.normal_fixture
    }

    /// Immutable hand identity of the currently open level-up offer, when the offer is an
    /// `OpeningFirstPick` or bounded `NormalLevelUp` hand (never fabricated for the explicit
    /// unsupported empty-hand state).
    pub fn offer_hand(&self) -> Option<&OfferHand> {
        match &self.game.state {
            PlayState::LevelUp(level) => level.hand.as_ref(),
            PlayState::Playing | PlayState::Paused => None,
        }
    }

    /// Precise Normal offer runtime ledger (monotonic next epoch, bounded skip counter).
    pub fn normal_offer_runtime(&self) -> Option<&NormalOfferRuntime> {
        match &self.game.mode {
            GameMode::Normal(normal) => normal.offer_runtime.as_ref(),
            GameMode::Synthetic => None,
        }
    }

    /// Resolve the immutable bounded Normal level-2 offer hand and authoritative opener.
    fn normal_offer_context(&self) -> Result<(&OfferHand, OpeningSkill), NormalOfferError> {
        let PlayState::LevelUp(level) = &self.game.state else {
            return Err(NormalOfferError::NoOpenNormalOffer);
        };
        if level.offer != LevelUpOffer::NormalLevelUp {
            return Err(NormalOfferError::OfferIsNotNormalLevelTwo);
        }
        level.validate_hand_contract()?;
        let hand = level
            .hand
            .as_ref()
            .ok_or(NormalOfferError::MissingHandIdentity)?;
        let Some(world) = self.game.normal_world.as_ref() else {
            return Err(NormalOfferError::NoOpenNormalOffer);
        };
        let world_opener = world.held_level_two_offer_opener()?;
        if hand.opener != Some(world_opener) {
            return Err(NormalOfferError::OpenerMismatch {
                hand_opener: hand.opener,
                world_opener,
            });
        }
        Ok((hand, world_opener))
    }

    /// Typed application status of the currently offered bounded Normal level-2 card at `index`
    /// (held-skill rank upgrade supported, every other card explicit unsupported).
    pub fn normal_offer_card_application(
        &self,
        index: u8,
    ) -> Result<OfferCardApplication, NormalOfferError> {
        let (hand, opener) = self.normal_offer_context()?;
        let card_key = hand.card_key_at(index)?;
        let world = self
            .game
            .normal_world
            .as_ref()
            .ok_or(NormalOfferError::NoOpenNormalOffer)?;
        let held_rank = world.skills().rank_of_skill(opening_skill_kind(opener));
        card_application(opener, card_key, held_rank)
    }

    /// Validate a typed caller expectation (epoch, index and expected canonical card key)
    /// against the currently open immutable Normal level-2 hand and its application status.
    /// This is read-only; mutations only occur through the canonical command ledger path.
    pub fn validate_normal_offer_pick(
        &self,
        expected_epoch: OfferEpoch,
        index: u8,
        expected_card_key: OfferCardKey,
    ) -> Result<OfferCardKey, NormalOfferError> {
        let (hand, opener) = self.normal_offer_context()?;
        let key = hand.validate_choice(expected_epoch, index, expected_card_key)?;
        let world = self
            .game
            .normal_world
            .as_ref()
            .ok_or(NormalOfferError::NoOpenNormalOffer)?;
        let held_rank = world.skills().rank_of_skill(opening_skill_kind(opener));
        match card_application(opener, key, held_rank)? {
            OfferCardApplication::SupportedHeldSkillLevelTwo { .. } => Ok(key),
            OfferCardApplication::Unsupported(reason) => Err(NormalOfferError::CardUnsupported {
                card_key: key,
                reason,
            }),
        }
    }

    /// Map a bounded world [`MonsterId`] to its generation-scoped domain entity key using the
    /// verified same-namespace `FoeId` mapping (no generated/random identity, no synthetic foe
    /// state injected into the map).
    pub fn monster_key(&self, id: MonsterId) -> DomainEntityKey {
        self.foe_key(FoeId::new(id.get()))
    }

    /// Read-only projection for one authoritative Normal staged-fixture actor (or `None`).
    pub fn normal_world_actor_projection(
        &self,
        id: MonsterId,
    ) -> Option<NormalWorldActorProjection> {
        let world = self.game.normal_world.as_ref()?;
        let view = world.view();
        let actor = view.actors.into_iter().find(|actor| actor.id == id)?;
        Some(NormalWorldActorProjection {
            key: self.monster_key(actor.id),
            id: actor.id,
            kind: actor.kind,
            position: actor.position,
            facing: actor.facing,
            health_half: actor.health_half,
            max_health_half: actor.max_health_half,
            mode: actor.mode,
            animation: actor.animation,
        })
    }

    /// Visit authoritative Normal staged-fixture actor projections in ascending raw `MonsterId`
    /// order (world actor order). Empty when no world is active.
    pub fn visit_normal_world_actor_projections(
        &self,
        visit: &mut dyn FnMut(DomainEntityKey, NormalWorldActorProjection),
    ) {
        let Some(world) = self.game.normal_world.as_ref() else {
            return;
        };
        let view = world.view();
        for actor in view.actors {
            let key = self.monster_key(actor.id);
            visit(
                key,
                NormalWorldActorProjection {
                    key,
                    id: actor.id,
                    kind: actor.kind,
                    position: actor.position,
                    facing: actor.facing,
                    health_half: actor.health_half,
                    max_health_half: actor.max_health_half,
                    mode: actor.mode,
                    animation: actor.animation,
                },
            );
        }
    }

    pub fn hero(&self) -> &HeroState {
        &self.game.hero
    }

    pub fn foes(&self) -> impl Iterator<Item = &FoeState> + '_ {
        self.game.foes.values()
    }

    pub fn foe(&self, id: FoeId) -> Option<&FoeState> {
        self.game.foes.get(&id)
    }

    /// Synthetic prototype rules when this controller is the synthetic prototype;
    /// `None` for Normal mode.
    ///
    /// Normal mode has no synthetic combat/cooldown/XP rules: returning a fabricated
    /// [`SyntheticRules`] default here would let a Normal host consume invented
    /// mechanics (cast range 60/damage 7/etc.). Normal hosts must use `mode()`/`normal()`
    /// and the typed [`NormalUnsupportedMechanism`] boundary instead. The internal
    /// `Game::rules` storage remains only as an unexposed placeholder for the shared
    /// controller layout and is never read on any Normal path.
    pub fn rules(&self) -> Option<&SyntheticRules> {
        self.synthetic_rules()
    }

    /// Explicit alias of [`GameView::rules`]: synthetic rules for the synthetic
    /// prototype, `None` in Normal mode.
    pub fn synthetic_rules(&self) -> Option<&SyntheticRules> {
        match &self.game.mode {
            GameMode::Synthetic => Some(&self.game.rules),
            GameMode::Normal(_) => None,
        }
    }

    pub fn pending_pickups(&self) -> usize {
        self.game.pickups.len()
    }

    pub fn pending_timers(&self) -> usize {
        self.game.timers.pending_len()
    }

    pub fn pending_commands(&self) -> impl Iterator<Item = &CommandEnvelope> + '_ {
        self.game.commands.iter()
    }

    pub fn pending_command_count(&self) -> usize {
        self.game.commands.len()
    }

    pub fn rng(&self) -> &RngStreams {
        &self.game.rng
    }

    pub fn rng_snapshots(&self) -> [StreamSnapshot; 3] {
        self.game.rng.snapshots()
    }

    pub fn gameplay_draws(&self) -> u64 {
        self.game.rng.gameplay_draws()
    }

    /// Controller-owned authoritative model-level UI revision. It increases exactly when the
    /// projected [`UiProjectionScreen`] content changes: every successful tick whose HUD
    /// `elapsed_ticks`/life content changes, modal offer/card transitions and pause/resume when
    /// the screen differs. It never increments for a `NoAdvance` tick, a failed transaction or a
    /// host/renderer frame, and unchanged screen content keeps the same revision so the client
    /// adapter's "same screen => same revision, changed screen => greater revision" contract
    /// holds. It is bounded to the canonical safe-integer range; overflow is an explicit typed
    /// error rolled back with the whole controller transaction.
    pub fn ui_revision(&self) -> UiRevision {
        self.game.ui_revision
    }

    pub fn session_id(&self) -> SessionId {
        self.game.session_id
    }

    pub fn generation_id(&self) -> GenerationId {
        self.game.generation_id
    }

    pub fn next_tick(&self) -> Option<Tick> {
        self.game.tick.checked_next().ok()
    }

    /// Whether initial facts came from a verified `d2s-content` manifest (`false` for the
    /// explicitly synthetic prototype).
    pub fn content_verified(&self) -> bool {
        self.game.content.is_verified()
    }

    /// Content version token bound to this game (verified `d2rust.content/1:<hash>` or the
    /// explicit synthetic prototype test token).
    pub fn content_version(&self) -> &ContentVersion {
        self.game.content.version()
    }

    /// Canonical admission ledger (read-only). Pending admitted envelopes are already recorded
    /// here and are never re-recorded on resume.
    pub fn command_ledger(&self) -> &CommandLedger {
        &self.game.ledger
    }

    /// Next expected sequence for the next target tick, mapped from the canonical ledger's
    /// per-target-tick cursor: `Some(0)` after moving to a new target tick, `None` when that
    /// tick's `u32` cursor is exhausted, or `None` if the tick boundary itself overflows.
    pub fn next_expected_seq(&self) -> Option<u32> {
        let next_tick = self.game.tick.checked_next().ok()?;
        self.next_expected_seq_for_tick(next_tick)
    }

    /// Next expected sequence for an explicit target tick from the canonical ledger
    /// (`Some(0)` for a not-yet-admitted tick, `None` for exhausted/invalid tick).
    pub fn next_expected_seq_for_tick(&self, target_tick: Tick) -> Option<u32> {
        self.game.ledger.next_expected_seq(target_tick).ok()
    }

    /// Stable domain entity key for the hero (carries the authoritative generation).
    pub fn hero_key(&self) -> DomainEntityKey {
        DomainEntityKey::new(self.game.generation_id, DomainEntityId::Hero)
    }

    /// Stable domain entity key for a foe id in this generation.
    pub fn foe_key(&self, id: FoeId) -> DomainEntityKey {
        DomainEntityKey::new(self.game.generation_id, DomainEntityId::Foe(id))
    }

    /// Read-only projection input for the hero.
    pub fn hero_projection(&self) -> HeroProjectionInput {
        let (position, facing) = match &self.game.mode {
            GameMode::Normal(normal) => (
                ProjectionField::Available(normal.movement.position()),
                ProjectionField::Available(normal.movement.facing()),
            ),
            GameMode::Synthetic => (
                ProjectionField::Unavailable(ProjectionUnavailable::PositionNotModelled),
                ProjectionField::Unavailable(ProjectionUnavailable::FacingNotModelled),
            ),
        };
        let world = self.game.normal_world.as_ref();
        let health = match world {
            Some(world) => {
                normal_health_shown_from_half(world.hero_health()).unwrap_or(self.game.hero.health)
            }
            None => self.game.hero.health,
        };
        let (synthetic_xp, pending_level_ups, action) = match world {
            Some(world) => (
                u32::try_from(world.total_xp()).unwrap_or(u32::MAX),
                world.pending_level_ups(),
                normal_action_from_skills(world.skills()).ok().flatten(),
            ),
            None => (
                self.game.hero.xp,
                self.game.hero.pending_level_ups,
                self.game.hero.action.clone(),
            ),
        };
        HeroProjectionInput {
            key: self.hero_key(),
            class: d2s_model::SupportedClass::Sorceress,
            act: d2s_model::SupportedAct::ActI,
            content_verified: self.game.content.is_verified(),
            health,
            attributes: self.game.hero.attributes,
            cast_currency: self.game.hero.currency,
            synthetic_xp,
            pending_level_ups,
            action,
            position,
            facing,
            animation: ProjectionField::Unavailable(
                ProjectionUnavailable::AnimationStateNotModelled,
            ),
        }
    }

    /// Read-only projection input for one synthetic foe (already-present foe id).
    ///
    /// Normal mode has no actor/combat rules; target eligibility is explicitly false
    /// there instead of reading the unexposed synthetic rules placeholder.
    pub fn foe_projection(&self, foe: &FoeState) -> FoeProjectionInput {
        let target_eligible = match &self.game.mode {
            GameMode::Synthetic => foe.is_target_eligible(self.game.rules.cast_range()),
            GameMode::Normal(_) => false,
        };
        FoeProjectionInput {
            key: self.foe_key(foe.id),
            id: foe.id,
            health: foe.health,
            distance: foe.distance,
            target_eligible,
            position: ProjectionField::Unavailable(ProjectionUnavailable::PositionNotModelled),
            facing: ProjectionField::Unavailable(ProjectionUnavailable::FacingNotModelled),
            animation: ProjectionField::Unavailable(
                ProjectionUnavailable::AnimationStateNotModelled,
            ),
            normal_world_actor: None,
        }
    }

    fn normal_world_actor_foe_projection(
        &self,
        actor: NormalWorldActorProjection,
    ) -> FoeProjectionInput {
        let shown = normal_life_shown(actor.health_half, actor.max_health_half);
        let shown_max = shown.max.max(1);
        let mut health = Health::full(shown_max)
            .unwrap_or_else(|_| Health::full(1).expect("one is a positive health maximum"));
        health.apply_damage(shown_max.saturating_sub(shown.current));
        FoeProjectionInput {
            key: actor.key,
            id: FoeId::new(actor.id.get()),
            health,
            distance: 0,
            target_eligible: false,
            position: ProjectionField::Available(actor.position),
            facing: ProjectionField::Available(actor.facing),
            animation: ProjectionField::Unavailable(
                ProjectionUnavailable::AnimationStateNotModelled,
            ),
            normal_world_actor: Some(actor),
        }
    }

    /// Visit all entity projection inputs in deterministic domain order (hero first, then foes
    /// ascending by `FoeId`). This is ready for a host-side `ReadOnlyProjectionView` adapter;
    /// the adapter owns presentation slots/visuals and must inspect typed unavailable fields
    /// instead of fabricating positions, facings, animations or mana.
    pub fn visit_entity_projections(
        &self,
        visit: &mut dyn FnMut(DomainEntityKey, EntityProjectionInput),
    ) {
        let hero = self.hero_projection();
        visit(hero.key, EntityProjectionInput::Hero(hero));
        for foe in self.game.foes.values() {
            let projection = self.foe_projection(foe);
            visit(projection.key, EntityProjectionInput::Foe(projection));
        }
        self.visit_normal_world_actor_projections(&mut |_key, actor| {
            let projection = self.normal_world_actor_foe_projection(actor);
            visit(projection.key, EntityProjectionInput::Foe(projection));
        });
    }

    /// Ready UI projection input for the client-api adapter: typed UI revision plus the
    /// authoritative screen data/typed unavailable fields. The adapter maps this into the
    /// client-api `UiSnapshot`; it must not substitute a fabricated valid mana/hud counter.
    pub fn ui_projection(&self) -> UiProjectionInput {
        let normal = match &self.game.mode {
            GameMode::Normal(normal) => Some(normal),
            GameMode::Synthetic => None,
        };
        UiProjectionInput::from_parts_with_normal(
            self.game.ui_revision,
            self.game.tick,
            &self.game.state,
            &self.game.hero,
            &self.game.rules,
            self.game.hero.xp,
            self.game.hero.pending_level_ups,
            normal,
            self.game.normal_world.as_ref(),
        )
    }
}

/// Host-owned authoritative simulation controller.
///
/// Failure atomicity (prototype): a direct `step_tick` or a host frame clones the complete
/// authoritative state before execution and commits only on success. On any typed `Err`, timers,
/// pickups, hero/foe/action/currency/XP/cooldown state, RNG states/draw counts, UI revision,
/// opening flag, canonical command ledger, pending command queue, presentation-slot allocator
/// and content identity all remain exactly as before. This clone-and-commit rollback is
/// acceptable for this small Gate 1 prototype only; it must be replaced by validated
/// staging/transactional mutation before large-state performance or production claims.
#[derive(Clone, Debug)]
pub struct Game {
    pub(crate) session_id: SessionId,
    pub(crate) generation_id: GenerationId,
    pub(crate) tick: Tick,
    pub(crate) state: PlayState,
    /// Synthetic prototype rules (unexposed placeholder in Normal mode; no Normal path reads it).
    pub(crate) rules: SyntheticRules,
    pub(crate) hero: HeroState,
    pub(crate) foes: BTreeMap<FoeId, FoeState>,
    pub(crate) pickups: BTreeMap<PickupId, SyntheticPickup>,
    pub(crate) timers: TimerQueue<GameTimer>,
    pub(crate) rng: RngStreams,
    pub(crate) ui_revision: UiRevision,
    pub(crate) opening_pick_pending: bool,
    pub(crate) commands: VecDeque<CommandEnvelope>,
    pub(crate) ledger: CommandLedger,
    pub(crate) presentation_slots: PresentationSlotAllocator,
    pub(crate) content: ContentIdentity,
    pub(crate) mode: GameMode,
    /// Active bounded Normal combat world (staged fixture). `None` for synthetic and for the
    /// legacy movement-only Normal controller; never populated in synthetic mode.
    pub(crate) normal_world: Option<NormalCombatWorld>,
    /// Verified manifests retained while a Normal world is active for the one-time opening
    /// selection transition. Never serialized; host manifolds are passed on load.
    pub(crate) normal_content: Option<NormalGameContent>,
    /// Explicit fixture opening marker while a Normal world is active.
    pub(crate) normal_fixture: Option<NormalFixtureOpening>,
}

impl Game {
    /// Construct the explicit synthetic test-mode prototype controller.
    ///
    /// Content identity is the explicitly synthetic prototype test token, never a verified
    /// build identity. Prefer [`Game::new_verified`] for verified `d2s-content` initial facts.
    pub fn new(init: GameInit) -> Result<Game, GameInitError> {
        let hero_health = init.scenario.hero_health;
        Self::build(
            init,
            hero_health,
            None,
            ContentIdentity::synthetic_test_only(),
        )
    }

    /// Explicitly named synthetic test-mode constructor alias of [`Game::new`].
    pub fn new_synthetic(init: GameInit) -> Result<Game, GameInitError> {
        Self::new(init)
    }

    /// Construct a controller from verified `d2s-content` initial facts for the Sorceress /
    /// Act I slice.
    ///
    /// The manifest must pass `require_verified()` and contain exactly the four accepted
    /// records; the hero's starting attributes and maximum life come from the manifest, and the
    /// opening-hand shape is validated against the evidenced Sorceress opening hand. The initial
    /// synthetic scenario must declare the same starting life (no hardcoded health answer).
    pub fn new_verified(init: GameInit, manifest: &ContentManifest) -> Result<Game, GameInitError> {
        let verified = VerifiedContent::sorceress_act_i(manifest)?;
        verified.validate_game_initial()?;
        if init.scenario.hero_health != verified.max_life() {
            return Err(GameInitError::HeroHealthMismatch {
                expected: verified.max_life(),
                found: init.scenario.hero_health,
            });
        }
        Self::build(
            init,
            verified.max_life(),
            Some(verified.attributes()),
            ContentIdentity::verified(
                verified.content_version().clone(),
                verified.attributes(),
                verified.max_life(),
            ),
        )
    }

    /// Construct the verified Normal-mode controller slice (Sorceress, Act I,
    /// fresh gearless level-1 run) with a real open-field hero movement state.
    ///
    /// Both manifests must be verified: `base_manifest` supplies the four
    /// accepted Sorceress/Act I records (80 life, Str 10/Dex 25/Vit 10/Energy
    /// 35, no initial skills) and `opening_manifest` supplies the evidenced
    /// level-1 Sorceress mana rule (35/35, regular cast cost 0) and opening
    /// skill facts. There are no synthetic foes, pickups, timers, cast
    /// currency or synthetic rules in this mode; spawn director, actors,
    /// combat, projectiles, drops and full upgrades remain explicitly
    /// unsupported until their modules connect.
    pub fn new_normal(
        init: NormalGameInit,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Game, GameInitError> {
        let profile = NormalProfileIdentity::from_content(base_manifest, opening_manifest)
            .map_err(GameInitError::Content)?;
        let hero_health = Health::full(profile.max_life)?;
        let normal = NormalModeState::initial(profile.clone());
        let rng = RngStreams::new(init.seed.get()).map_err(GameInitError::Rng)?;
        let content = ContentIdentity::verified(
            profile.base_content_version.clone(),
            profile.attributes,
            profile.max_life,
        );
        Ok(Game {
            session_id: init.session,
            generation_id: init.generation,
            tick: Tick::INITIAL,
            state: PlayState::Playing,
            // Not consulted in normal mode; see GameView::synthetic_rules (None).
            rules: SyntheticRules::default(),
            hero: HeroState {
                health: hero_health,
                attributes: Some(profile.attributes),
                currency: 0,
                xp: 0,
                pending_level_ups: 0,
                action: None,
            },
            foes: BTreeMap::new(),
            pickups: BTreeMap::new(),
            timers: TimerQueue::new(),
            rng,
            ui_revision: UiRevision::INITIAL,
            opening_pick_pending: true,
            commands: VecDeque::new(),
            ledger: CommandLedger::new(init.session),
            presentation_slots: PresentationSlotAllocator::new(init.generation),
            content,
            mode: GameMode::Normal(normal),
            normal_world: None,
            normal_content: None,
            normal_fixture: None,
        })
    }

    /// Construct the verified bounded Normal controller with an explicitly staged combat
    /// fixture (Fallen1/Zombie1 spawns at caller positions/facings and an explicit opening plan).
    ///
    /// This is the ground-up playable-controller binding: hero movement executes first each
    /// tick, then the bounded [`NormalCombatWorld`] runs its ordered actor/skill/projectile/
    /// pickup phases at the post-movement hero position using the controller's single owned
    /// [`RngStreams`] (no parallel RNG owner). World half health and `ExperienceProgress` are
    /// authoritative; the legacy `HeroState` fields are validated presentation mirrors.
    ///
    /// `encounter_manifest` must be the verified Normal opening encounter slice; mixed or
    /// foreign base/opening/encounter content is rejected typed by the world constructor.
    ///
    /// Opening plans are explicit ([`NormalFixtureOpening`]); there is no implicit card. A
    /// canonical first hand still rolls the three-card opening on tick 1 with three gameplay
    /// draws and requires the typed between-tick pick; a pinned skill is marked as such and
    /// documents its staged-fixture shortcut (no first-hand offer/draw).
    pub fn new_normal_staged(
        init: NormalGameInit,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
        fixture: NormalStagedFixture,
    ) -> Result<Game, GameInitError> {
        let profile = NormalProfileIdentity::from_content(base_manifest, opening_manifest)
            .map_err(GameInitError::Content)?;
        let selection = match fixture.opening {
            NormalFixtureOpening::CanonicalFirstHand => OpeningSkillSelection::Empty,
            NormalFixtureOpening::PinnedOpeningSkill(skill) => {
                OpeningSkillSelection::Opening(skill)
            }
        };
        let world = NormalCombatWorld::new(
            &profile,
            base_manifest,
            opening_manifest,
            encounter_manifest,
            selection,
            &fixture.spawns,
        )?;
        let mut normal = NormalModeState::initial(profile.clone());
        normal.offer_runtime = Some(NormalOfferRuntime::initial());
        let hero_health = normal_health_shown_from_half(world.hero_health()).map_err(|detail| {
            GameInitError::NormalWorld(NormalWorldError::InvalidSnapshot {
                detail: detail.to_owned(),
            })
        })?;
        let action = normal_action_from_skills(world.skills()).map_err(|detail| {
            GameInitError::NormalWorld(NormalWorldError::InvalidSnapshot {
                detail: detail.to_owned(),
            })
        })?;
        let opening_pick_pending =
            matches!(fixture.opening, NormalFixtureOpening::CanonicalFirstHand);
        let rng = RngStreams::new(init.seed.get()).map_err(GameInitError::Rng)?;
        let content = ContentIdentity::verified(
            profile.base_content_version.clone(),
            profile.attributes,
            profile.max_life,
        );
        Ok(Game {
            session_id: init.session,
            generation_id: init.generation,
            tick: Tick::INITIAL,
            state: PlayState::Playing,
            rules: SyntheticRules::default(),
            hero: HeroState {
                health: hero_health,
                attributes: Some(profile.attributes),
                currency: 0,
                xp: 0,
                pending_level_ups: 0,
                action,
            },
            foes: BTreeMap::new(),
            pickups: BTreeMap::new(),
            timers: TimerQueue::new(),
            rng,
            ui_revision: UiRevision::INITIAL,
            opening_pick_pending,
            commands: VecDeque::new(),
            ledger: CommandLedger::new(init.session),
            presentation_slots: PresentationSlotAllocator::new(init.generation),
            content,
            mode: GameMode::Normal(normal),
            normal_world: Some(world),
            normal_content: Some(NormalGameContent {
                base: base_manifest.clone(),
                opening: opening_manifest.clone(),
                encounter: encounter_manifest.clone(),
            }),
            normal_fixture: Some(fixture.opening),
        })
    }

    fn build(
        init: GameInit,
        hero_health_max: u32,
        attributes: Option<HeroAttributes>,
        content: ContentIdentity,
    ) -> Result<Game, GameInitError> {
        init.scenario.validate()?;
        let hero_health = Health::full(hero_health_max)?;
        let mut foes = BTreeMap::new();
        for foe in &init.scenario.foes {
            // Scenario validation already checked positive health; map any construction failure.
            let health = Health::full(foe.health)?;
            foes.insert(
                foe.id,
                FoeState {
                    id: foe.id,
                    health,
                    distance: foe.distance,
                },
            );
        }
        let mut pickups = BTreeMap::new();
        for pickup in &init.scenario.pickups {
            pickups.insert(pickup.id, pickup.clone());
        }
        let mut timers = TimerQueue::new();
        {
            let mut phase = timers.tick_phase();
            for timer in &init.scenario.timers {
                phase
                    .schedule(timer.due_tick, timer.effect.clone())
                    .map_err(GameInitError::Timer)?;
            }
        }
        Ok(Game {
            session_id: init.session,
            generation_id: init.generation,
            tick: Tick::INITIAL,
            state: PlayState::Playing,
            rules: init.scenario.rules.clone(),
            hero: HeroState {
                health: hero_health,
                attributes,
                currency: init.scenario.hero_currency,
                xp: init.scenario.hero_xp,
                pending_level_ups: 0,
                action: None,
            },
            foes,
            pickups,
            timers,
            rng: RngStreams::new(init.seed.get()).map_err(GameInitError::Rng)?,
            ui_revision: UiRevision::INITIAL,
            opening_pick_pending: true,
            commands: VecDeque::new(),
            ledger: CommandLedger::new(init.session),
            presentation_slots: PresentationSlotAllocator::new(init.generation),
            content,
            mode: GameMode::Synthetic,
            normal_world: None,
            normal_content: None,
            normal_fixture: None,
        })
    }

    /// Read-only view for presentation/projection/tests. No mutable controller access is exposed.
    pub fn view(&self) -> GameView<'_> {
        GameView { game: self }
    }

    /// Whether the controller is currently `Playing`.
    pub fn is_playing(&self) -> bool {
        matches!(self.state, PlayState::Playing)
    }

    fn bump_ui_revision(&mut self) -> Result<UiRevision, SimError> {
        let next = self
            .ui_revision
            .checked_next()
            .map_err(|_| SimError::UiRevisionOverflow)?;
        self.ui_revision = next;
        Ok(self.ui_revision)
    }

    fn projected_ui_screen(&self) -> UiProjectionScreen {
        let normal = match &self.mode {
            GameMode::Normal(normal) => Some(normal),
            GameMode::Synthetic => None,
        };
        project_ui_screen(
            self.tick,
            &self.state,
            &self.hero,
            &self.rules,
            self.hero.xp,
            self.hero.pending_level_ups,
            normal,
            self.normal_world.as_ref(),
        )
    }

    /// Actual living status for authority decisions: active bounded world half health when a
    /// Normal world is embedded, legacy synthetic/whole `Health` otherwise. Never an integer
    /// flooring of world half health.
    fn normal_hero_alive(&self) -> bool {
        match &self.normal_world {
            // Exact world-owned half-point authority: strictly positive current half health
            // (0.5 life = 1 half is alive; zero is dead). Never the floored legacy mirror.
            Some(world) => world.hero_health().current() > 0,
            None => self.hero.health.is_alive(),
        }
    }

    /// Whether an embedded bounded Normal world's authoritative hero is dead (`current == 0`).
    /// `false` for synthetic and legacy movement-only controllers.
    fn normal_world_dead(&self) -> bool {
        self.normal_world
            .as_ref()
            .is_some_and(|world| world.hero_health().current() == 0)
    }

    /// Re-derive the legacy Normal/hero presentation mirrors from the single authoritative world
    /// (half health, experience, selected action/cooldown, level and dead-actor kill count).
    /// No RNG or world state is mutated here.
    fn sync_normal_from_world(&mut self) -> Result<(), SimError> {
        let Some(world) = self.normal_world.as_ref() else {
            return Ok(());
        };
        let health = normal_health_shown_from_half(world.hero_health()).map_err(|detail| {
            SimError::NormalWorld(Box::new(NormalWorldError::InvalidSnapshot {
                detail: detail.to_owned(),
            }))
        })?;
        let level = world.level();
        let kills = u32::try_from(
            world
                .actors()
                .iter()
                .filter(|actor| !actor.health().is_alive())
                .count(),
        )
        .map_err(|_| {
            SimError::NormalWorld(Box::new(NormalWorldError::InvalidSnapshot {
                detail: "normal kill count overflowed u32".to_owned(),
            }))
        })?;
        let total_xp = u32::try_from(world.total_xp()).map_err(|_| {
            SimError::NormalWorld(Box::new(NormalWorldError::InvalidSnapshot {
                detail: "normal bounded total XP overflowed u32".to_owned(),
            }))
        })?;
        let pending = world.pending_level_ups();
        let action = normal_action_from_skills(world.skills()).map_err(|detail| {
            SimError::NormalWorld(Box::new(NormalWorldError::InvalidSnapshot {
                detail: detail.to_owned(),
            }))
        })?;
        let attributes = match &self.mode {
            GameMode::Normal(normal) => Some(normal.profile.attributes),
            GameMode::Synthetic => unreachable!("normal world requires normal mode"),
        };
        self.hero.health = health;
        self.hero.attributes = attributes;
        self.hero.currency = 0;
        self.hero.xp = total_xp;
        self.hero.pending_level_ups = pending;
        self.hero.action = action;
        if let GameMode::Normal(normal) = &mut self.mode {
            normal.level = level;
            normal.kills = kills;
            normal.run_gold = 0;
            normal.mana_current = normal.mana_max;
        }
        Ok(())
    }

    /// Bump exactly once if the projected UI screen content changed from `before`.
    fn bump_if_screen_changed(
        &mut self,
        before: &UiProjectionScreen,
    ) -> Result<UiRevision, SimError> {
        if &self.projected_ui_screen() != before {
            self.bump_ui_revision()
        } else {
            Ok(self.ui_revision)
        }
    }

    /// Admit a command batch all-or-nothing. Valid input enqueues envelopes; no mutation occurs
    /// until the appropriate between-tick resolution or tick execution.
    ///
    /// Structural dedup/sequence admission uses the canonical session-scoped `CommandLedger`:
    /// `CommandId` history is global to the session and `seq` is contiguous per
    /// `(session, next_tick)`. The contract differs from a per-tick reset only in persistence:
    /// after a successful step to a new tick, that new tick's cursor is `Some(0)` (no commands
    /// admitted yet), while earlier ticks' cursors and the complete seen-id history remain in
    /// the ledger and are preserved in saves. Pending envelopes are recorded here at admission
    /// and are never re-recorded on resume.
    ///
    /// `expected_ui_revision` is an admission-time guard: when present it must equal the
    /// current authoritative `ui_revision` at admission (stale or future guards are typed
    /// `StaleUiRevision`). A pending Normal movement command keeps that guard as immutable
    /// admission history while pause/resume may legitimately bump the UI revision before
    /// its target tick; save/load validate `1 <= expected <= saved ui_revision` rather than
    /// equality, never rewriting or dropping the envelope. Execution does not recheck the
    /// admission-time guard.
    pub fn apply_commands(
        &mut self,
        batch: Vec<CommandEnvelope>,
    ) -> Result<CommandReceipt, CommandRejection> {
        let batch_ids: Vec<CommandId> = batch.iter().map(|env| env.id()).collect();
        let reject = |reason: CommandRejectReason| CommandRejection {
            command_ids: batch_ids.clone(),
            reasons: vec![reason],
        };

        let next_tick = match self.tick.checked_next() {
            Ok(tick) => tick,
            Err(_) => {
                let id = batch
                    .first()
                    .map(|env| env.id())
                    .unwrap_or_else(|| CommandId::new(0).expect("zero is safe"));
                return Err(reject(CommandRejectReason {
                    command_id: id,
                    kind: CommandRejectKind::TickOverflow,
                }));
            }
        };

        // Local expected cursor starts from the canonical ledger's next seq for this target tick.
        // `None` is the explicit exhausted state (never zero/default).
        let mut local_next_seq = self.ledger.next_expected_seq(next_tick).ok();
        let mut local_ids: BTreeSet<CommandId> = BTreeSet::new();
        let mut pick_claimed = self.commands.iter().any(|existing| {
            existing.target_tick() == next_tick
                && matches!(
                    existing.payload(),
                    ClientCommand::PickCard { .. } | ClientCommand::SkipCards
                )
        });

        for env in &batch {
            let check = |kind: CommandRejectKind| {
                Err(reject(CommandRejectReason {
                    command_id: env.id(),
                    kind,
                }))
            };
            if env.session() != self.session_id {
                return check(CommandRejectKind::StaleSession {
                    expected: self.session_id,
                    found: env.session(),
                });
            }
            if env.generation() != self.generation_id {
                return check(CommandRejectKind::StaleGeneration {
                    expected: self.generation_id,
                    found: env.generation(),
                });
            }
            if env.target_tick() != next_tick {
                return check(CommandRejectKind::TargetOrder {
                    expected: next_tick,
                    found: env.target_tick(),
                });
            }
            match local_next_seq {
                Some(expected) if env.seq() == expected => {}
                Some(expected) => {
                    return check(CommandRejectKind::SequenceOrder {
                        expected,
                        found: env.seq(),
                    });
                }
                None => return check(CommandRejectKind::SequenceOverflow),
            }
            if self.ledger.contains_command_id(env.id()) || local_ids.contains(&env.id()) {
                return check(CommandRejectKind::DuplicateCommandId);
            }
            if let Some(expected) = env.expected_ui_revision()
                && expected != self.ui_revision.get()
            {
                return check(CommandRejectKind::StaleUiRevision {
                    expected: self.ui_revision.get(),
                    found: expected,
                });
            }
            match env.payload() {
                ClientCommand::PickCard { index } => {
                    // A dead authoritative world hero can never re-enter the reward flow: no
                    // pick may be admitted (or revived into a chosen skill), even if a
                    // stale/forged modal state were present. Checked against the real world
                    // half health, not the presentation mirror alone.
                    if self.normal_world_dead() {
                        return check(CommandRejectKind::StateInconsistent {
                            command: command_name(env.payload()),
                            state: "dead",
                        });
                    }
                    match &self.state {
                        PlayState::LevelUp(level)
                            if level.offer == LevelUpOffer::OpeningFirstPick =>
                        {
                            if pick_claimed {
                                return check(CommandRejectKind::DuplicatePickForTick);
                            }
                            let index_usize = usize::from(*index);
                            if index_usize >= level.cards.len() {
                                return check(CommandRejectKind::InvalidCardIndex {
                                    index: *index,
                                    offered: level.cards.len(),
                                });
                            }
                        }
                        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                            if pick_claimed {
                                return check(CommandRejectKind::DuplicatePickForTick);
                            }
                            if level.validate_hand_contract().is_err() {
                                return check(CommandRejectKind::StateInconsistent {
                                    command: command_name(env.payload()),
                                    state: "normal_offer_invalid_hand",
                                });
                            }
                            let Some(hand) = level.hand.as_ref() else {
                                return check(CommandRejectKind::StateInconsistent {
                                    command: command_name(env.payload()),
                                    state: "normal_offer_invalid_hand",
                                });
                            };
                            let index_usize = usize::from(*index);
                            if index_usize >= hand.len() {
                                return check(CommandRejectKind::InvalidCardIndex {
                                    index: *index,
                                    offered: hand.len(),
                                });
                            }
                            let Some(opener) = hand.opener else {
                                return check(CommandRejectKind::StateInconsistent {
                                    command: command_name(env.payload()),
                                    state: "normal_offer_invalid_hand",
                                });
                            };
                            let supported = match &self.normal_world {
                                Some(world)
                                    if world.held_level_two_offer_opener().ok() == Some(opener) =>
                                {
                                    let held_rank =
                                        world.skills().rank_of_skill(opening_skill_kind(opener));
                                    matches!(
                                        card_application(
                                            opener,
                                            hand.offered_card_keys[index_usize],
                                            held_rank,
                                        ),
                                        Ok(OfferCardApplication::SupportedHeldSkillLevelTwo { .. })
                                    )
                                }
                                _ => false,
                            };
                            if !supported {
                                return check(CommandRejectKind::StateInconsistent {
                                    command: command_name(env.payload()),
                                    state: "normal_offer_card_unsupported",
                                });
                            }
                        }
                        _ => {
                            return check(CommandRejectKind::StateInconsistent {
                                command: command_name(env.payload()),
                                state: self.state.name(),
                            });
                        }
                    }
                    pick_claimed = true;
                }
                ClientCommand::SkipCards => {
                    if self.normal_world_dead() {
                        return check(CommandRejectKind::StateInconsistent {
                            command: command_name(env.payload()),
                            state: "dead",
                        });
                    }
                    match &self.state {
                        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                            if pick_claimed {
                                return check(CommandRejectKind::DuplicatePickForTick);
                            }
                            if level.validate_hand_contract().is_err() {
                                return check(CommandRejectKind::StateInconsistent {
                                    command: command_name(env.payload()),
                                    state: "normal_offer_invalid_hand",
                                });
                            }
                            let skip_available = matches!(
                                &self.mode,
                                GameMode::Normal(normal)
                                    if normal
                                        .offer_runtime
                                        .as_ref()
                                        .is_some_and(|runtime| runtime.validate().is_ok()
                                            && runtime.skip_remaining > 0)
                            );
                            if !skip_available {
                                return check(CommandRejectKind::StateInconsistent {
                                    command: command_name(env.payload()),
                                    state: "normal_offer_skip_limit_exhausted",
                                });
                            }
                            pick_claimed = true;
                        }
                        _ => {
                            return check(CommandRejectKind::UnsupportedCommand {
                                command: command_name(env.payload()),
                            });
                        }
                    }
                }
                ClientCommand::RerollCards | ClientCommand::BanishCard { .. } => {
                    return check(CommandRejectKind::UnsupportedCommand {
                        command: command_name(env.payload()),
                    });
                }
                ClientCommand::MoveDirection { .. }
                | ClientCommand::MoveAnalog { .. }
                | ClientCommand::WalkTo { .. }
                | ClientCommand::StopMovement => {
                    let command = command_name(env.payload());
                    if !matches!(self.mode, GameMode::Normal(_)) {
                        return check(CommandRejectKind::StateInconsistent {
                            command,
                            state: "synthetic",
                        });
                    }
                    if !matches!(self.state, PlayState::Playing) {
                        return check(CommandRejectKind::StateInconsistent {
                            command,
                            state: self.state.name(),
                        });
                    }
                    if !self.normal_hero_alive() {
                        return check(CommandRejectKind::StateInconsistent {
                            command,
                            state: "dead",
                        });
                    }
                    if let Some(Err(error)) = movement_intent_from_command(env.payload()) {
                        return check(CommandRejectKind::InvalidMovement { command, error });
                    }
                }
            }
            local_ids.insert(env.id());
            local_next_seq = match env.seq() {
                u32::MAX => None,
                value => Some(value + 1),
            };
        }

        // Commit atomically after every envelope in the batch validated: record the canonical
        // ledger (global seen id + per-tick cursor) and enqueue the admitted envelopes.
        self.ledger
            .record_batch(&batch)
            .expect("validated batch matches canonical ledger invariants");
        for env in batch {
            self.commands.push_back(env);
        }
        let next_seq = self.ledger.next_expected_seq(next_tick).ok();
        Ok(CommandReceipt {
            admitted: batch_ids,
            target_tick: next_tick,
            next_seq,
        })
    }

    /// Resolve admitted modal between-tick commands (currently a card pick in `LevelUp`).
    ///
    /// A valid pick returns the controller to `Playing` **without advancing time, timers or RNG**.
    /// Commands not applicable here remain queued untouched. This helper is the explicit typed
    /// host-between-tick adapter: it does not change `step_tick`'s meaning (a direct `step_tick`
    /// outside `Playing` is `NoAdvance`, and a direct `step_tick` in `Playing` with an unresolved
    /// modal pick is a typed `CommandExecution` error while the queue stays intact).
    ///
    /// Failure atomicity: the complete controller is cloned before processing; if any admitted
    /// pick fails (for example an impossible UI-revision overflow), the queue pop, action choice,
    /// state change, UI revision and any events are all rolled back. The pending command is never
    /// silently lost and the controller is not poisoned.
    pub fn apply_between_tick_commands(&mut self) -> Result<BetweenTickOutcome, SimError> {
        let next_tick = self.tick.checked_next()?;
        let before_screen = self.projected_ui_screen();
        let snapshot = self.clone();
        let result = (|| -> Result<BetweenTickOutcome, SimError> {
            enum ModalAction {
                OpeningPick {
                    card: Card,
                    index: u8,
                },
                NormalPick {
                    epoch: OfferEpoch,
                    index: u8,
                    expected: OfferCardKey,
                },
                Skip {
                    epoch: OfferEpoch,
                },
            }
            let mut applied = Vec::new();
            let mut events = Vec::new();
            while let Some(front) = self.commands.front() {
                if front.target_tick() != next_tick {
                    break;
                }
                let action = match (&self.state, front.payload()) {
                    (PlayState::LevelUp(level), ClientCommand::PickCard { index })
                        if level.offer == LevelUpOffer::OpeningFirstPick =>
                    {
                        // Re-check the real world health at execution time too: an admitted
                        // pick command must not apply/revive if the authoritative world hero
                        // is dead (atomic rollback preserves queue, RNG and state).
                        if self.normal_world_dead() {
                            return Err(SimError::CommandExecution {
                                reason: "cannot apply an opening card pick for a dead normal hero",
                            });
                        }
                        let idx = usize::from(*index);
                        let Some(card) = level.cards.get(idx).copied() else {
                            return Err(SimError::CommandExecution {
                                reason: "admitted pick index is no longer valid",
                            });
                        };
                        ModalAction::OpeningPick {
                            card,
                            index: *index,
                        }
                    }
                    (PlayState::LevelUp(level), ClientCommand::PickCard { index })
                        if level.offer == LevelUpOffer::NormalLevelUp =>
                    {
                        if self.normal_world_dead() {
                            return Err(SimError::NormalOffer(NormalOfferError::HeroDead));
                        }
                        level.validate_hand_contract()?;
                        let hand = level
                            .hand
                            .as_ref()
                            .ok_or(NormalOfferError::MissingHandIdentity)?;
                        let expected = hand.card_key_at(*index)?;
                        let opener = hand
                            .opener
                            .ok_or(NormalOfferError::NormalOfferMissingOpener)?;
                        let world = self
                            .normal_world
                            .as_ref()
                            .ok_or(NormalOfferError::NoOpenNormalOffer)?;
                        let world_opener = world.held_level_two_offer_opener()?;
                        if world_opener != opener {
                            return Err(NormalOfferError::OpenerMismatch {
                                hand_opener: Some(opener),
                                world_opener,
                            }
                            .into());
                        }
                        let held_rank = world.skills().rank_of_skill(opening_skill_kind(opener));
                        match card_application(opener, expected, held_rank)? {
                            OfferCardApplication::SupportedHeldSkillLevelTwo { .. } => {}
                            OfferCardApplication::Unsupported(reason) => {
                                return Err(NormalOfferError::CardUnsupported {
                                    card_key: expected,
                                    reason,
                                }
                                .into());
                            }
                        }
                        ModalAction::NormalPick {
                            epoch: hand.offer_epoch,
                            index: *index,
                            expected,
                        }
                    }
                    (PlayState::LevelUp(level), ClientCommand::SkipCards)
                        if level.offer == LevelUpOffer::NormalLevelUp =>
                    {
                        if self.normal_world_dead() {
                            return Err(SimError::NormalOffer(NormalOfferError::HeroDead));
                        }
                        level.validate_hand_contract()?;
                        let hand = level
                            .hand
                            .as_ref()
                            .ok_or(NormalOfferError::MissingHandIdentity)?;
                        ModalAction::Skip {
                            epoch: hand.offer_epoch,
                        }
                    }
                    _ => break,
                };
                let env = self.commands.pop_front().expect("front exists");
                match action {
                    ModalAction::OpeningPick { card, index } => {
                        self.apply_pick(card, index, &mut events)?;
                    }
                    ModalAction::NormalPick {
                        epoch,
                        index,
                        expected,
                    } => {
                        self.apply_normal_offer_pick(epoch, index, expected, &mut events)?;
                    }
                    ModalAction::Skip { epoch } => {
                        self.apply_normal_offer_skip(epoch, &mut events)?;
                    }
                }
                applied.push(env.id());
            }
            let ui_revision = self.bump_if_screen_changed(&before_screen)?;
            Ok(BetweenTickOutcome {
                tick: self.tick,
                state: self.state.clone(),
                ui_revision,
                applied,
                events,
            })
        })();
        if result.is_err() {
            *self = snapshot;
        }
        result
    }

    /// Apply one supported bounded Normal level-2 card pick between ticks: only the held
    /// Fire/Ice rank-1 upgrade is supported. Mutates only the held skill rank (preserving the
    /// exact existing cooldown) and returns to Playing without advancing time or consuming RNG.
    fn apply_normal_offer_pick(
        &mut self,
        expected_epoch: OfferEpoch,
        index: u8,
        expected_key: OfferCardKey,
        events: &mut Vec<SimEvent>,
    ) -> Result<(), SimError> {
        let hand = match &self.state {
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                level.validate_hand_contract()?;
                let hand = level
                    .hand
                    .clone()
                    .ok_or(NormalOfferError::MissingHandIdentity)?;
                hand.validate_choice(expected_epoch, index, expected_key)?;
                hand
            }
            other => {
                return Err(SimError::InvalidStateTransition {
                    from: other.name(),
                    action: "normal_offer_pick",
                });
            }
        };
        if self.normal_world_dead() {
            return Err(NormalOfferError::HeroDead.into());
        }
        match &self.mode {
            GameMode::Normal(normal) => {
                let runtime = normal
                    .offer_runtime
                    .as_ref()
                    .ok_or(NormalOfferError::MissingHandIdentity)?;
                runtime.validate_open_hand(&hand)?;
            }
            GameMode::Synthetic => return Err(NormalOfferError::NoOpenNormalOffer.into()),
        }
        let opener = hand
            .opener
            .ok_or(NormalOfferError::NormalOfferMissingOpener)?;
        let world_opener = self
            .normal_world
            .as_ref()
            .ok_or(NormalOfferError::NoOpenNormalOffer)?
            .held_level_two_offer_opener()?;
        if world_opener != opener {
            return Err(NormalOfferError::OpenerMismatch {
                hand_opener: Some(opener),
                world_opener,
            }
            .into());
        }
        let application = {
            let world = self
                .normal_world
                .as_ref()
                .expect("checked normal world presence");
            let held_rank = world.skills().rank_of_skill(opening_skill_kind(opener));
            card_application(opener, expected_key, held_rank)?
        };
        let (skill, to_level) = match application {
            OfferCardApplication::SupportedHeldSkillLevelTwo { skill, to_rank, .. } => {
                (skill, to_rank.get())
            }
            OfferCardApplication::Unsupported(reason) => {
                return Err(NormalOfferError::CardUnsupported {
                    card_key: expected_key,
                    reason,
                }
                .into());
            }
        };
        self.normal_world
            .as_mut()
            .expect("checked normal world presence")
            .apply_level_two_rank_upgrade(skill)?;
        self.sync_normal_from_world()?;
        self.state = PlayState::Playing;
        events.push(SimEvent::CardPicked {
            card: Card {
                skill: opener,
                level: to_level,
            },
            index,
        });
        Ok(())
    }

    /// Skip the current bounded Normal level-2 hand: consume one bounded per-run skip, return
    /// to Playing without time/RNG/cooldown/status changes and without refunding the pending
    /// level consumed when the hand was displayed.
    fn apply_normal_offer_skip(
        &mut self,
        expected_epoch: OfferEpoch,
        events: &mut Vec<SimEvent>,
    ) -> Result<(), SimError> {
        let (offer_tick, hand) = match &self.state {
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
                level.validate_hand_contract()?;
                let hand = level
                    .hand
                    .as_ref()
                    .ok_or(NormalOfferError::MissingHandIdentity)?
                    .clone();
                if hand.offer_epoch != expected_epoch {
                    return Err(NormalOfferError::StaleOffer {
                        expected: expected_epoch,
                        found: hand.offer_epoch,
                    }
                    .into());
                }
                (level.offer_tick, hand)
            }
            other => {
                return Err(SimError::InvalidStateTransition {
                    from: other.name(),
                    action: "normal_offer_skip",
                });
            }
        };
        if self.normal_world_dead() {
            return Err(NormalOfferError::HeroDead.into());
        }
        let skip_remaining = match &mut self.mode {
            GameMode::Normal(normal) => {
                let runtime = normal
                    .offer_runtime
                    .as_mut()
                    .ok_or(NormalOfferError::MissingHandIdentity)?;
                runtime.validate_open_hand(&hand)?;
                runtime.consume_skip()?
            }
            GameMode::Synthetic => return Err(NormalOfferError::NoOpenNormalOffer.into()),
        };
        self.state = PlayState::Playing;
        events.push(SimEvent::OfferSkipped {
            offer_tick,
            offer_epoch: expected_epoch,
            skip_remaining,
        });
        Ok(())
    }

    fn apply_pick(
        &mut self,
        card: Card,
        index: u8,
        events: &mut Vec<SimEvent>,
    ) -> Result<(), SimError> {
        match &mut self.state {
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick => {}
            other => {
                return Err(SimError::InvalidStateTransition {
                    from: other.name(),
                    action: "pick_card",
                });
            }
        }
        if self.hero.action.is_some() {
            return Err(SimError::CommandExecution {
                reason: "chosen action already set by an earlier pick",
            });
        }
        if self.normal_world_dead() {
            // Never construct a chosen skill / revive a dead world hero through selection.
            return Err(SimError::CommandExecution {
                reason: "opening card pick cannot revive a dead normal hero",
            });
        }
        if self.normal_world.is_some() {
            // One-time typed opening transition: the fixture started with the explicit Empty
            // world while the canonical first hand was pending. Replace only the complete
            // snapshot's skill selection with the canonical chosen opening skill (one known
            // mask, zero cooldown) and rebuild through the manifest-bound restore, which
            // revalidates all actors/clocks/health/XP/gems/projectiles and selected-skill rules.
            // No RNG draw, position/stat reset, respawn or re-roll happens here.
            let world = self
                .normal_world
                .as_ref()
                .expect("checked normal world presence");
            let skills = world.skills();
            let any_known = SkillKind::ALL.iter().any(|kind| skills.is_known(*kind));
            let any_nonzero_cooldown = SkillKind::ALL
                .iter()
                .any(|kind| skills.cooldown(*kind).remaining_units() != 0);
            let any_chilled = world
                .actors()
                .iter()
                .any(|actor| actor.chilled_for_units() != 0);
            let projectiles_empty = world.projectiles().projectiles().is_empty();
            if any_known || any_nonzero_cooldown || any_chilled || !projectiles_empty {
                return Err(SimError::CommandExecution {
                    reason: "opening selection transition requires an unselected world with no projectiles or chill",
                });
            }
            let Some(content) = self.normal_content.as_ref() else {
                return Err(SimError::CommandExecution {
                    reason: "normal world verified manifests are unavailable for the opening transition",
                });
            };
            let mut snapshot = world.snapshot();
            snapshot.skills = OpeningSkillSelection::Opening(card.skill).initial_skill_state();
            let restored = NormalCombatWorld::restore(
                snapshot,
                &content.base,
                &content.opening,
                &content.encounter,
            )
            .map_err(|error| SimError::NormalWorld(Box::new(error)))?;
            self.normal_world = Some(restored);
            self.sync_normal_from_world()?;
        } else {
            // Legacy movement-only Normal (and synthetic never reaches this opening pick in
            // Normal branch): applyChoice for a new skill level 1, cooldown 0, no RNG advance.
            self.hero.action = Some(ActionState {
                skill: card.skill,
                cooldown: Cooldown::ZERO,
            });
        }
        self.state = PlayState::Playing;
        events.push(SimEvent::CardPicked { card, index });
        Ok(())
    }

    /// Pause from `Playing`. Does not advance time, timers, RNG or consume queued commands.
    ///
    /// The fallible checked UI revision increment is computed before committing state; if it
    /// overflows, returns `UiRevisionOverflow` and leaves the entire controller unchanged (state
    /// remains `Playing`, revision unchanged, nothing else mutated).
    pub fn pause(&mut self) -> Result<StateTransition, SimError> {
        if !matches!(self.state, PlayState::Playing) {
            return Err(SimError::InvalidStateTransition {
                from: self.state.name(),
                action: "pause",
            });
        }
        if self.normal_world_dead() {
            // A stopped dead Normal world cannot enter Paused: its only reachable restored
            // state is Playing (frozen, no advance); no death-panel state is invented.
            return Err(SimError::InvalidStateTransition {
                from: "dead",
                action: "pause",
            });
        }
        let next_ui_revision = self
            .ui_revision
            .checked_next()
            .map_err(|_| SimError::UiRevisionOverflow)?;
        self.state = PlayState::Paused;
        self.ui_revision = next_ui_revision;
        Ok(StateTransition {
            tick: self.tick,
            state: self.state.clone(),
            ui_revision: self.ui_revision,
        })
    }

    /// Resume from `Paused` to `Playing`. Does not advance time/timers/RNG; host accumulator resets
    /// interpolation metadata on the next playing frame.
    ///
    /// The fallible checked UI revision increment is computed before committing state; if it
    /// overflows, returns `UiRevisionOverflow` and leaves the entire controller unchanged (state
    /// remains `Paused`, revision unchanged, nothing else mutated).
    pub fn resume(&mut self) -> Result<StateTransition, SimError> {
        if !matches!(self.state, PlayState::Paused) {
            return Err(SimError::InvalidStateTransition {
                from: self.state.name(),
                action: "resume",
            });
        }
        let next_ui_revision = self
            .ui_revision
            .checked_next()
            .map_err(|_| SimError::UiRevisionOverflow)?;
        self.state = PlayState::Playing;
        self.ui_revision = next_ui_revision;
        Ok(StateTransition {
            tick: self.tick,
            state: self.state.clone(),
            ui_revision: self.ui_revision,
        })
    }

    /// Execute at most one authoritative 30 Hz tick and return post-step state.
    ///
    /// The admitted command queue is the target-tick intent stream: batches may target only the
    /// next expected tick, and this prototype admits at most one modal card pick for a target
    /// tick (a duplicate pick intent for the same tick is rejected). The chosen action is
    /// authoritative system state, not per-frame input; a single `step_tick` never receives a
    /// render/frame delta.
    ///
    /// Outside `Playing`, returns typed [`TickOutcome::NoAdvance`] with no state, timer, RNG or
    /// queue changes (`NoAdvance` leaves admitted commands queued). In `Playing`, a queued modal
    /// card pick is a typed `CommandExecution` error and leaves the entire controller unchanged;
    /// hosts resolve it between ticks via [`Game::apply_between_tick_commands`].
    ///
    /// Failure atomicity: this prototype clones the complete controller into a staged transaction,
    /// runs the ordered phases there, and commits only on `Ok`. Any `Err` (timer/pickup/currency/XP
    /// overflow, cooldown arithmetic error, tick/UI-revision overflow, command error, etc.) drops
    /// the staged copy; no authoritative field, timer, pickup, RNG stream/draw count, event or
    /// queued command is altered. The cloning cost and replacement requirement are documented on
    /// [`Game`].
    pub fn step_tick(&mut self) -> Result<TickOutcome, SimError> {
        self.step_tick_with_movement_modifiers(&[])
    }

    /// Execute at most one authoritative tick with an explicit list of active source
    /// hero speed modifiers (see [`MovementModifier`]: chill, frozen, webbed,
    /// decrepify, holy freeze).
    ///
    /// Only the base profile (`&[]`) is supported in this increment. In Normal mode
    /// any present modifier is rejected through [`crate::movement::check_supported_modifiers`]
    /// / [`crate::movement::base_step_with_modifiers`] with
    /// `SimError::Movement(MovementError::Unsupported(UnsupportedMovement::MovementModifier(_)))`
    /// before any position/facing/geometry change; the complete controller transaction
    /// rolls back (RNG, commands/ledger, timers, UI). Normal mode stores no status
    /// fields and never serializes unmodelled modifiers. Synthetic mode ignores this
    /// list (no hero world movement exists there), preserving existing behavior.
    pub fn step_tick_with_movement_modifiers(
        &mut self,
        modifiers: &[MovementModifier],
    ) -> Result<TickOutcome, SimError> {
        if !self.advances_ticks() {
            return Ok(TickOutcome::NoAdvance(NoAdvance {
                state: self.state.clone(),
                tick: self.tick,
                ui_revision: self.ui_revision,
                pending_commands: self.commands.len(),
            }));
        }
        let mut staged = self.clone();
        let report = staged.step_tick_in_place(modifiers)?;
        *self = staged;
        Ok(TickOutcome::Stepped(report))
    }

    /// Whether a direct step (and therefore a host-frame tick) can advance from the current
    /// authoritative state. `Playing` is the only advancing play state; a dead Normal hero is
    /// also a stopped world (`NoAdvance`), matching the source death stop without mutating
    /// `PlayState` or health. Synthetic hero death is not modelled and keeps its prior
    /// behavior.
    fn advances_ticks(&self) -> bool {
        match self.state {
            PlayState::Playing => match &self.mode {
                GameMode::Normal(_) => self.normal_hero_alive(),
                GameMode::Synthetic => true,
            },
            PlayState::Paused | PlayState::LevelUp(_) => false,
        }
    }

    /// Execute one tick on a controller already cloned/staged by `step_tick` or
    /// `advance_host_frame`. Private: any error is rolled back by the owning transaction.
    fn step_tick_in_place(
        &mut self,
        modifiers: &[MovementModifier],
    ) -> Result<StepReport, SimError> {
        let next_tick = self.tick.checked_next()?;
        let before_screen = self.projected_ui_screen();
        let mut events = Vec::new();

        if matches!(self.mode, GameMode::Normal(_)) {
            // Ordered play-step pipeline for the bounded Normal slice:
            // 1. command intent admission for this target tick, then hero movement/facing.
            // Synthetic action/timer/pickup phases are not normal mechanics and are not run.
            // 2. opening card offer phase at end of tick (first hand: 3 gameplay draws at tick 1).
            if let Some(front) = self.commands.front()
                && front.target_tick() != next_tick
            {
                return Err(SimError::CommandExecution {
                    reason: "queued command target does not match next tick",
                });
            }
            let mut intent: Option<MoveIntent> = None;
            while let Some(front) = self.commands.front() {
                if front.target_tick() != next_tick {
                    break;
                }
                match front.payload() {
                    ClientCommand::MoveDirection { .. }
                    | ClientCommand::MoveAnalog { .. }
                    | ClientCommand::WalkTo { .. }
                    | ClientCommand::StopMovement => {
                        let payload = front.payload().clone();
                        let env = self.commands.pop_front().expect("front exists");
                        debug_assert_eq!(env.payload(), &payload);
                        let next = movement_intent_from_command(&payload)
                            .expect("movement payload maps to an intent")
                            .map_err(SimError::Movement)?;
                        // Per-tick sequence ordering: later admitted movement intents
                        // replace earlier ones (e.g. keyboard clears a click target).
                        intent = Some(next);
                    }
                    other => {
                        return Err(SimError::CommandExecution {
                            reason: format_command_in_playing(other),
                        });
                    }
                }
            }
            let intent = intent.unwrap_or(MoveIntent::KeepCurrent);
            // Base-profile modifier guard runs before any eligibility/geometry/movement
            // change: a present source modifier is typed unsupported, never a silent
            // fallback to 150 units/s or an invented slow fraction.
            check_supported_modifiers(modifiers)?;
            let eligibility = self.motion_eligibility();
            let movement = match &self.mode {
                GameMode::Normal(normal) => normal.movement,
                GameMode::Synthetic => unreachable!("normal branch requires normal mode"),
            };
            let step = base_step_with_modifiers(&movement, intent, eligibility, modifiers)?;
            match &mut self.mode {
                GameMode::Normal(normal) => normal.movement = step.state,
                GameMode::Synthetic => unreachable!("normal branch requires normal mode"),
            }
            // Post-movement combat world (bounded staged fixture) using the controller's same
            // owned RngStreams: world phase order = actors, skills, projectiles, pickups/XP.
            // After the world step the legacy Normal/hero mirrors are re-derived from the
            // single authoritative world state before any controller lifecycle decision.
            if let Some(mut world) = self.normal_world.take() {
                let hero_position = match &self.mode {
                    GameMode::Normal(normal) => normal.movement.position(),
                    GameMode::Synthetic => unreachable!("normal branch requires normal mode"),
                };
                let outcome = match world.step(next_tick, hero_position, &mut self.rng) {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        self.normal_world = Some(world);
                        return Err(SimError::NormalWorld(Box::new(error)));
                    }
                };
                self.normal_world = Some(world);
                self.sync_normal_from_world()?;
                let blocked = outcome.blocked.is_some();
                events.push(SimEvent::NormalWorldStep {
                    tick: next_tick,
                    outcome: Box::new(outcome),
                });
                // Source lifecycle (Game.ts update): a living hero after the world's full
                // ordered tick opens the pending level-up offer; a dead hero does not offer.
                // The opening first-pick hand still follows its canonical tick-1 rule.
                if !blocked && self.normal_hero_alive() {
                    self.offer_phase(next_tick, &mut events)?;
                }
            } else {
                // Legacy movement-only Normal: no world is embedded; opening/later offer only.
                self.offer_phase(next_tick, &mut events)?;
            }
        } else {
            // Commands targeting the next tick would be applied immediately before the step.
            // The only prototype payload is a modal card pick, which must have been resolved
            // while in LevelUp; reaching tick execution in Playing is a typed error rather
            // than a silent skip.
            if let Some(front) = self.commands.front() {
                if front.target_tick() != next_tick {
                    return Err(SimError::CommandExecution {
                        reason: "queued command target does not match next tick",
                    });
                }
                return Err(SimError::CommandExecution {
                    reason: format_command_in_playing(front.payload()),
                });
            }

            // Explicit system order:
            // 1. named action/cooldown phase (auto-cast when ready, target/currency eligible)
            self.step_action(&mut events)?;
            // 2. timer phase (due timers in insertion order; insertion during this phase deferred)
            self.run_timer_phase(next_tick, &mut events)?;
            // 3. pickup phase (pickups resolved before the offer phase)
            self.collect_pickups(next_tick, &mut events)?;
            // 4. offer phase (opening card offer or explicit unsupported later-level offer)
            self.offer_phase(next_tick, &mut events)?;
        }

        self.tick = next_tick;
        // The projected UI content changed (HUD elapsed_ticks/life on an ordinary step, or an
        // offer transition). Bump the authoritative revision exactly once for the one screen
        // content change; overflow fails here before the staged transaction commits, so the
        // whole tick (RNG/queue/ledger/timers/pickups/state/tick) rolls back atomically.
        self.bump_if_screen_changed(&before_screen)?;
        // The canonical session ledger keeps every tick's cursor and global seen-id history.
        // The next target tick simply has no cursor yet, so `next_expected_seq` maps to
        // `Some(0)` until commands are admitted for it; nothing is reset or forgotten here.
        Ok(StepReport {
            tick: next_tick,
            post_state: self.state.clone(),
            events,
        })
    }

    fn motion_eligibility(&self) -> MotionEligibility {
        if !self.normal_hero_alive() {
            return MotionEligibility::Dead;
        }
        match self.state {
            PlayState::Playing => MotionEligibility::Allowed,
            PlayState::Paused => MotionEligibility::Paused,
            PlayState::LevelUp(_) => MotionEligibility::LevelUp,
        }
    }

    fn select_eligible_target(&self) -> Option<FoeId> {
        self.foes
            .values()
            .filter(|foe| foe.is_target_eligible(self.rules.cast_range()))
            .min_by_key(|foe| (foe.distance, foe.id))
            .map(|foe| foe.id)
    }

    fn step_action(&mut self, events: &mut Vec<SimEvent>) -> Result<(), SimError> {
        let Some(mut action) = self.hero.action.take() else {
            return Ok(());
        };
        let result = (|| -> Result<(), SimError> {
            action.cooldown.decrement_for_tick(TIME_UNITS_PER_TICK)?;
            if !action.cooldown.is_ready() {
                return Ok(());
            }
            let Some(target_id) = self.select_eligible_target() else {
                // No target: cast does not fire; cooldown remains at its decremented value.
                return Ok(());
            };
            let cost = self.rules.cast_currency_cost();
            if self.hero.currency < cost {
                // Insufficient synthetic cast currency: no cast, cooldown continues decrementing.
                return Ok(());
            }
            let cooldown_after = action.cooldown.start_after_successful_cast(
                self.rules.base_cooldown_units(),
                TIME_UNITS_PER_TICK,
            )?;
            self.hero.currency -= cost;
            let applied = {
                let foe = self
                    .foes
                    .get_mut(&target_id)
                    .expect("target chosen from foes");
                foe.health.apply_damage(self.rules.cast_damage())
            };
            events.push(SimEvent::CastStarted {
                skill: action.skill,
                target: target_id,
                damage: applied,
                currency_spent: cost,
                cooldown_after_units: cooldown_after,
            });
            Ok(())
        })();
        // Restore action state unless? On successful cast cooldown updated, so put back always.
        self.hero.action = Some(action);
        result
    }

    fn run_timer_phase(
        &mut self,
        now_tick: Tick,
        events: &mut Vec<SimEvent>,
    ) -> Result<(), SimError> {
        let mut phase = self.timers.start_timer_phase(now_tick);
        while let Some(entry) = phase.next_due() {
            let TimerEntry {
                id, payload, due, ..
            } = entry;
            debug_assert!(due <= now_tick);
            match &payload {
                GameTimer::Record(_) => {
                    events.push(SimEvent::TimerFired {
                        timer_id: id,
                        effect: payload,
                    });
                }
                GameTimer::ScheduleDeferred { delay_ticks, tag } => {
                    events.push(SimEvent::TimerFired {
                        timer_id: id,
                        effect: payload.clone(),
                    });
                    let due_tick = tick_checked_add(now_tick, u64::from(*delay_ticks))?;
                    let new_id = phase.schedule(due_tick, GameTimer::Record(*tag))?;
                    events.push(SimEvent::TimerScheduledDeferred {
                        timer_id: new_id,
                        due_tick,
                        tag: *tag,
                    });
                }
                GameTimer::AddCurrency { amount } => {
                    let amount = *amount;
                    events.push(SimEvent::TimerFired {
                        timer_id: id,
                        effect: payload,
                    });
                    self.hero.currency = self
                        .hero
                        .currency
                        .checked_add(amount)
                        .ok_or(SimError::CurrencyOverflow)?;
                }
            }
        }
        Ok(())
        // `phase` drops here, merging deferred timers into the active queue for the next phase.
    }

    fn collect_pickups(
        &mut self,
        now_tick: Tick,
        events: &mut Vec<SimEvent>,
    ) -> Result<(), SimError> {
        let mut due: Vec<(Tick, PickupId)> = self
            .pickups
            .values()
            .filter(|pickup| pickup.collect_tick <= now_tick)
            .map(|pickup| (pickup.collect_tick, pickup.id))
            .collect();
        due.sort_by_key(|(tick, id)| (*tick, *id));
        for (_, pickup_id) in due {
            let pickup = self
                .pickups
                .remove(&pickup_id)
                .expect("listed pickup exists");
            match pickup.effect {
                PickupEffect::AddCurrency(amount) => {
                    self.hero.currency = self
                        .hero
                        .currency
                        .checked_add(amount)
                        .ok_or(SimError::CurrencyOverflow)?;
                }
                PickupEffect::AddXp(amount) => {
                    let old_xp = self.hero.xp;
                    let new_xp = old_xp.checked_add(amount).ok_or(SimError::XpOverflow)?;
                    let threshold = self.rules.level_up_xp();
                    let old_levels = old_xp / threshold;
                    let new_levels = new_xp / threshold;
                    let gained = new_levels - old_levels;
                    self.hero.pending_level_ups = self
                        .hero
                        .pending_level_ups
                        .checked_add(gained)
                        .ok_or(SimError::XpOverflow)?;
                    self.hero.xp = new_xp;
                }
            }
            events.push(SimEvent::PickupCollected {
                pickup_id,
                effect: pickup.effect,
            });
        }
        Ok(())
    }

    fn offer_phase(&mut self, now_tick: Tick, events: &mut Vec<SimEvent>) -> Result<(), SimError> {
        // Defensive invariant: a dead authoritative world hero is offered no modal at all
        // (neither the opening first hand nor a normal level-up offer), even if a caller
        // reached this phase with a dead world state.
        if self.normal_world_dead() {
            return Ok(());
        }
        if self.opening_pick_pending {
            self.opening_pick_pending = false;
            let cards = roll_opening_cards(self.rng.gameplay_mut())?;
            // The canonical first pick is always epoch 1 unless an active embedded bounded
            // world owns a validated offer runtime ledger. A world-less/legacy/synthetic
            // controller never consults a mutable stored runtime for opening identity.
            let epoch = if self.normal_world.is_some() {
                match &mut self.mode {
                    GameMode::Normal(normal) => match &mut normal.offer_runtime {
                        Some(runtime) => runtime.allocate_epoch().map_err(SimError::NormalOffer)?,
                        None => OfferEpoch::try_new(1).map_err(SimError::NormalOffer)?,
                    },
                    GameMode::Synthetic => OfferEpoch::try_new(1).map_err(SimError::NormalOffer)?,
                }
            } else {
                OfferEpoch::try_new(1).map_err(SimError::NormalOffer)?
            };
            let hand = OfferHand::opening_first_pick(epoch, now_tick, cards)
                .map_err(SimError::NormalOffer)?;
            self.state = PlayState::LevelUp(LevelUpState::opening(now_tick, cards, hand.clone()));
            events.push(SimEvent::OfferOpened {
                offer_tick: now_tick,
                offer: LevelUpOffer::OpeningFirstPick,
                cards: cards.to_vec(),
                hand: Some(hand),
            });
            return Ok(());
        }
        if self
            .normal_world
            .as_ref()
            .is_some_and(|world| world.pending_level_ups() > 0)
        {
            // Bounded Normal world active and its authoritative ExperienceProgress owns a
            // pending level-up. Only the complete level-2 pool of a held rank-1 opening skill
            // is within this flow; a held rank-2 skill would need the unsupported level-3 pool
            // and freezes in the explicit typed unsupported offer without consuming pending.
            let opener_result = self
                .normal_world
                .as_ref()
                .expect("checked pending world presence")
                .held_level_two_offer_opener();
            match opener_result {
                Err(NormalOfferError::HeldSkillRankUnsupported { .. }) => {
                    let has_offer = matches!(
                        &self.state,
                        PlayState::LevelUp(level)
                            if level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp
                    );
                    if !has_offer {
                        self.state =
                            PlayState::LevelUp(LevelUpState::unsupported_non_opening(now_tick));
                        events.push(SimEvent::OfferOpened {
                            offer_tick: now_tick,
                            offer: LevelUpOffer::UnsupportedNonOpeningLevelUp,
                            cards: Vec::new(),
                            hand: None,
                        });
                    }
                    return Ok(());
                }
                Err(error) => return Err(SimError::NormalOffer(error)),
                Ok(opener) => {
                    let mut staged_runtime = match &self.mode {
                        GameMode::Normal(normal) => normal
                            .offer_runtime
                            .clone()
                            .ok_or(SimError::NormalOffer(NormalOfferError::MissingHandIdentity))?,
                        GameMode::Synthetic => {
                            return Err(SimError::NormalOffer(NormalOfferError::NoOpenNormalOffer));
                        }
                    };
                    let epoch = staged_runtime
                        .allocate_epoch()
                        .map_err(SimError::NormalOffer)?;
                    // Stage the ten canonical gameplay draws on a clone and commit only after
                    // the roll, immutable hand and world-owned pending consume all succeed.
                    let mut staged_rng = self.rng.clone();
                    let samples = draw_level_two_roll_samples(&mut staged_rng)
                        .map_err(SimError::NormalOffer)?;
                    let outcome = roll_normal_level_two_offer(
                        opener,
                        &samples,
                        Some(RunSeed::new(self.rng.run_seed())),
                    )
                    .map_err(SimError::NormalOffer)?;
                    let hand =
                        OfferHand::normal_level_up(epoch, now_tick, opener, &outcome, samples)
                            .map_err(SimError::NormalOffer)?;
                    let consumed_opener = self
                        .normal_world
                        .as_mut()
                        .expect("checked pending world presence")
                        .consume_pending_level_up_for_level_two_offer()
                        .map_err(|error| SimError::NormalWorld(Box::new(error)))?;
                    if consumed_opener != opener {
                        return Err(SimError::NormalOffer(NormalOfferError::OpenerMismatch {
                            hand_opener: Some(opener),
                            world_opener: consumed_opener,
                        }));
                    }
                    self.rng = staged_rng;
                    if let GameMode::Normal(normal) = &mut self.mode {
                        normal.offer_runtime = Some(staged_runtime);
                    }
                    self.sync_normal_from_world()?;
                    self.state =
                        PlayState::LevelUp(LevelUpState::normal_level_up(now_tick, hand.clone()));
                    events.push(SimEvent::OfferOpened {
                        offer_tick: now_tick,
                        offer: LevelUpOffer::NormalLevelUp,
                        cards: Vec::new(),
                        hand: Some(hand),
                    });
                    return Ok(());
                }
            }
        }
        if self.normal_world.is_some() {
            // Normal world pending count was zero (or was consumed/frozen above): never fall
            // through to the synthetic/legacy hero mirror branch.
            return Ok(());
        }
        if self.hero.pending_level_ups > 0 {
            // Reference offerLevelUp decrements pendingLevelUps when no slot pick is queued, then
            // rolls normal level-up cards. The non-world synthetic/legacy path remains the
            // explicit unsupported Gate 1 outcome; expose a visible typed LevelUp state rather
            // than fabricating cards.
            self.hero.pending_level_ups -= 1;
            self.state = PlayState::LevelUp(LevelUpState::unsupported_non_opening(now_tick));
            events.push(SimEvent::OfferOpened {
                offer_tick: now_tick,
                offer: LevelUpOffer::UnsupportedNonOpeningLevelUp,
                cards: Vec::new(),
                hand: None,
            });
        }
        Ok(())
    }

    /// Drive one host frame: cap frame time, emit complete ticks, stop catch-up immediately when a
    /// tick leaves `Playing`, and reset interpolation metadata/carry for re-entry.
    ///
    /// Frame atomicity (prototype): the complete controller is cloned before the frame's ticks.
    /// If any tick returns `Err`, the earlier successful ticks of this frame are rolled back too,
    /// host catch-up carry/interpolation are interrupted, and `Err` is returned with no partial
    /// state/events exposed. On success the aggregate outcome carries all executed ticks/events.
    /// The per-frame/per-tick clone cost is acknowledged; see [`Game`].
    pub fn advance_host_frame(
        &mut self,
        accumulator: &mut HostFrameAccumulator,
        frame_seconds: f64,
    ) -> Result<HostFrameOutcome, SimError> {
        let frame_start = self.clone();
        // A dead Normal world is still `PlayState::Playing` (no resurrection/state rewrite),
        // but it is stopped like pause/level-up: the accumulator sees a non-playing frame,
        // emits no ticks, discards carry and resets interpolation instead of repeatedly
        // failing `MotionBlocked(Dead)`.
        let planned: FrameTicks = accumulator.begin_frame(self.advances_ticks(), frame_seconds)?;
        let mut ticks_executed = 0u32;
        let mut events = Vec::new();
        let mut interrupted = false;
        for _ in 0..planned.ticks {
            if !self.advances_ticks() {
                accumulator.interrupt_catch_up();
                interrupted = true;
                break;
            }
            match self.step_tick_in_place(&[]) {
                Ok(report) => {
                    ticks_executed += 1;
                    events.extend(report.events);
                    if !self.advances_ticks() {
                        accumulator.interrupt_catch_up();
                        interrupted = true;
                        break;
                    }
                }
                Err(err) => {
                    *self = frame_start;
                    accumulator.interrupt_catch_up();
                    return Err(err);
                }
            }
        }
        if !interrupted && ticks_executed < planned.ticks {
            // Defensive: if something ended the loop early, never let unplayed ticks carry.
            *self = frame_start;
            accumulator.interrupt_catch_up();
            interrupted = true;
        }
        let playing_after = self.is_playing();
        let interpolation = accumulator.interpolation();
        let alpha = if playing_after {
            interpolation.alpha
        } else {
            1.0
        };
        Ok(HostFrameOutcome {
            planned_ticks: planned.ticks,
            ticks_executed,
            alpha,
            interpolation,
            tick: self.tick,
            state: self.state.clone(),
            events,
            interrupted,
        })
    }
}

/// Map a validated movement payload to a typed [`MoveIntent`].
///
/// Raw-bound construction happened in `d2s-model` (and save/deserialize validation);
/// this revalidates semantic movement values through the typed geometry API:
/// keyboard vectors must be full-deflection/zero-checked (`MoveIntent::direction_from_raw_vector`
/// rejects partial vectors instead of normalizing to full speed), analog vectors preserve
/// conditioned magnitude (`analog_from_raw_vector`), click targets are bounded world points
/// and stop clears active motion. Non-movement payloads return `None`.
pub(crate) fn movement_intent_from_command(
    payload: &ClientCommand,
) -> Option<Result<MoveIntent, MovementError>> {
    match payload {
        ClientCommand::MoveDirection { x, y } => {
            Some(MoveIntent::direction_from_raw_vector(*x, *y))
        }
        ClientCommand::MoveAnalog { x, y } => Some(MoveIntent::analog_from_raw_vector(*x, *y)),
        ClientCommand::WalkTo { x, y } => Some(
            WorldPoint::from_raw(*x, *y)
                .map(MoveIntent::WalkTo)
                .map_err(MovementError::Geometry),
        ),
        ClientCommand::StopMovement => Some(Ok(MoveIntent::Stop)),
        ClientCommand::PickCard { .. }
        | ClientCommand::RerollCards
        | ClientCommand::SkipCards
        | ClientCommand::BanishCard { .. } => None,
    }
}

fn format_command_in_playing(payload: &ClientCommand) -> &'static str {
    match payload {
        ClientCommand::PickCard { .. } => {
            "card pick must be resolved between ticks while in level-up"
        }
        ClientCommand::RerollCards
        | ClientCommand::SkipCards
        | ClientCommand::BanishCard { .. } => {
            "unsupported card command must not reach tick execution"
        }
        ClientCommand::MoveDirection { .. }
        | ClientCommand::MoveAnalog { .. }
        | ClientCommand::WalkTo { .. }
        | ClientCommand::StopMovement => {
            "movement commands are only valid in the Normal-mode movement slice"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cooldown::Cooldown;
    use crate::host::HostFrameAccumulator;
    use crate::ids::{GenerationId, MAX_SAFE_INTEGER, SessionId, TICKS_PER_SECOND};
    use crate::opening::{OpeningSkill, SORCERESS_OPENING_HAND};
    use crate::rng::{RngError, RngStreams, StreamId};
    use crate::save::{SaveError, SimSavePayload};
    use crate::synthetic::GameTimer;
    use crate::synthetic::PickupEffect;
    use crate::synthetic::{SyntheticFoe, SyntheticPickup, SyntheticRules, SyntheticTimer};
    use d2s_model::SaveState;

    fn session() -> SessionId {
        SessionId::new(77).unwrap()
    }

    fn tick(n: u64) -> Tick {
        Tick::new(n).unwrap()
    }

    fn game_with(scenario: SyntheticScenario, seed: u32) -> Game {
        let mut init = GameInit::synthetic(seed, session());
        init.scenario = scenario;
        Game::new(init).unwrap()
    }

    fn game_default(seed: u32) -> Game {
        Game::new(GameInit::synthetic(seed, session())).unwrap()
    }

    fn envelope(
        game: &Game,
        id: u64,
        seq: u32,
        expected_ui_revision: Option<UiRevision>,
        target_tick: Tick,
        payload: ClientCommand,
    ) -> CommandEnvelope {
        CommandEnvelope::new(
            CommandId::new(id).unwrap(),
            game.view().session_id(),
            game.view().generation_id(),
            target_tick,
            seq,
            expected_ui_revision.map(UiRevision::get),
            payload,
        )
        .unwrap()
    }

    fn pick_command(game: &Game, id: u64, index: u8) -> CommandEnvelope {
        let next_tick = game.view().next_tick().unwrap();
        envelope(
            game,
            id,
            0,
            Some(game.view().ui_revision()),
            next_tick,
            ClientCommand::PickCard { index },
        )
    }

    fn mutate_payload(
        save: SaveState<SimSavePayload>,
        mutate: impl FnOnce(&mut SimSavePayload),
    ) -> SaveState<SimSavePayload> {
        let (header, mut payload) = save.into_parts();
        mutate(&mut payload);
        SaveState::new(header, payload)
    }

    #[test]
    fn opening_tick_offers_one_card_per_sorceress_tree_and_consumes_three_draws() {
        let mut game = game_default(0x1234_5678);
        let before = game.view().rng_snapshots();
        assert_eq!(before[0].draws, 0);
        let outcome = game.step_tick().unwrap();
        let TickOutcome::Stepped(report) = outcome else {
            panic!("first tick should step");
        };
        assert_eq!(report.tick, tick(1));
        assert_eq!(
            report.tick.get() as f64 / f64::from(TICKS_PER_SECOND),
            1.0 / 30.0
        );
        let PlayState::LevelUp(level) = &report.post_state else {
            panic!("opening tick should end in LevelUp");
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level.offer_tick, tick(1));
        let names: Vec<&str> = level.cards.iter().map(|card| card.name()).collect();
        assert_eq!(names, vec!["Fire Bolt", "Charged Bolt", "Ice Bolt"]);
        let trees: Vec<u8> = level.cards.iter().map(|card| card.tree()).collect();
        assert_eq!(trees, vec![1, 2, 3]);
        // Three gameplay draws consumed even though every candidate list had one element.
        let after = game.view().rng_snapshots();
        assert_eq!(after[0].draws, 3);
        // Item-id and Shattered Light streams did not move.
        assert_eq!(after[1], before[1]);
        assert_eq!(after[2], before[2]);
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().state(), &report.post_state);
    }

    #[test]
    fn opening_pick_between_ticks_returns_to_playing_without_advancing_time_or_rng() {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap();
        let tick_after_open = game.view().tick();
        let rng_after_open = game.view().rng_snapshots();
        let before_pick = game.view().ui_revision();

        // Admit a pick targeting the next tick boundary (tick 2) and observe admission does not execute.
        let cmd = pick_command(&game, 1, 1); // choose Charged Bolt
        let receipt = game.apply_commands(vec![cmd.clone()]).unwrap();
        assert_eq!(receipt.admitted, vec![cmd.id()]);
        assert_eq!(receipt.target_tick, tick(2));
        assert_eq!(receipt.next_seq, Some(1));
        assert_eq!(game.view().pending_command_count(), 1);
        assert!(matches!(game.view().state(), PlayState::LevelUp(_)));

        let TickOutcome::NoAdvance(no) = game.step_tick().unwrap() else {
            panic!("direct tick while level-up must not advance");
        };
        assert!(matches!(no.state, PlayState::LevelUp(_)));
        assert_eq!(no.tick, tick_after_open);
        assert_eq!(no.pending_commands, 1);
        assert_eq!(game.view().tick(), tick_after_open);
        assert_eq!(game.view().rng_snapshots(), rng_after_open);
        assert_eq!(game.view().pending_command_count(), 1);

        // Resolve the between-tick pick: state becomes Playing, time/RNG unchanged, command consumed.
        let between = game.apply_between_tick_commands().unwrap();
        assert_eq!(between.tick, tick_after_open);
        assert_eq!(between.applied, vec![cmd.id()]);
        assert!(matches!(between.state, PlayState::Playing));
        assert_eq!(game.view().tick(), tick_after_open);
        assert_eq!(game.view().rng_snapshots(), rng_after_open);
        assert_eq!(game.view().pending_command_count(), 0);
        assert_eq!(
            game.view().ui_revision(),
            UiRevision::new(before_pick.get() + 1).unwrap()
        );
        let view = game.view();
        let hero = view.hero();
        let action = hero.action.as_ref().expect("chosen action");
        assert_eq!(action.skill, OpeningSkill::ChargedBolt);
        assert_eq!(action.cooldown, Cooldown::ZERO);
        assert!(between.events.iter().any(|event| matches!(
            event,
            SimEvent::CardPicked { card, index: 1 } if card.skill == OpeningSkill::ChargedBolt
        )));
    }

    #[test]
    fn next_eligible_tick_casts_cooldown_zero_spell_with_target_and_currency_checks() {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap();
        let cmd = pick_command(&game, 1, 0); // Fire Bolt
        game.apply_commands(vec![cmd]).unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let (base_cooldown, cost, damage) = {
            let view = game.view();
            let rules = view.rules().expect("synthetic rules");
            (
                rules.base_cooldown_units(),
                rules.cast_currency_cost(),
                rules.cast_damage(),
            )
        };
        let currency_before = game.view().hero().currency;
        let foe_before = game.view().foe(FoeId::new(1)).unwrap().health.current();

        // Tick 2: chosen action has cooldown 0, target eligible and currency sufficient => casts.
        let TickOutcome::Stepped(report) = game.step_tick().unwrap() else {
            panic!("tick 2 should step");
        };
        assert_eq!(report.tick, tick(2));
        let cast = report
            .events
            .iter()
            .find_map(|event| match event {
                SimEvent::CastStarted {
                    skill,
                    target,
                    damage,
                    currency_spent,
                    cooldown_after_units,
                } => Some((
                    *skill,
                    *target,
                    *damage,
                    *currency_spent,
                    *cooldown_after_units,
                )),
                _ => None,
            })
            .expect("cast event");
        assert_eq!(cast.0, OpeningSkill::FireBolt);
        assert_eq!(cast.1, FoeId::new(1));
        assert_eq!(cast.2, damage);
        assert_eq!(cast.3, cost);
        // Generic overshoot rule: fresh 0 -> -1000, overshoot 1000 => base - 1000.
        assert_eq!(cast.4, base_cooldown - TIME_UNITS_PER_TICK);
        assert_eq!(game.view().hero().currency, currency_before - cost);
        assert_eq!(
            game.view().foe(FoeId::new(1)).unwrap().health.current(),
            foe_before - damage
        );
        let view_after = game.view();
        let action = view_after.hero().action.as_ref().unwrap();
        assert_eq!(
            action.cooldown.remaining_units(),
            base_cooldown - TIME_UNITS_PER_TICK
        );
    }

    #[test]
    fn chosen_target_and_currency_checks_skip_cast_without_resetting_cooldown() {
        // Foe 1 out of synthetic range; foe 2 in range with lower health; currency initially 0,
        // pickup adds currency at tick 3 so tick 2 and tick 3 action phases cannot pay.
        let scenario = SyntheticScenario {
            hero_currency: 0,
            foes: vec![
                SyntheticFoe {
                    id: FoeId::new(1),
                    health: 30,
                    distance: 61,
                },
                SyntheticFoe {
                    id: FoeId::new(2),
                    health: 30,
                    distance: 20,
                },
            ],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(9),
                collect_tick: tick(3),
                effect: PickupEffect::AddCurrency(2),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let _ = game.step_tick().unwrap();
        let cmd = pick_command(&game, 1, 0);
        game.apply_commands(vec![cmd]).unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        // Tick 2: no currency -> no cast, cooldown becomes -1000.
        let TickOutcome::Stepped(r2) = game.step_tick().unwrap() else {
            panic!();
        };
        assert!(
            !r2.events
                .iter()
                .any(|e| matches!(e, SimEvent::CastStarted { .. }))
        );
        assert_eq!(
            game.view()
                .hero()
                .action
                .as_ref()
                .unwrap()
                .cooldown
                .remaining_units(),
            -TIME_UNITS_PER_TICK
        );
        assert_eq!(game.view().foe(FoeId::new(2)).unwrap().health.current(), 30);
        // Tick 3: action phase runs before pickups -> still cannot pay; pickup adds 2 currency at
        // tick 3, so tick 4 can cast.
        let TickOutcome::Stepped(r3) = game.step_tick().unwrap() else {
            panic!();
        };
        assert!(
            !r3.events
                .iter()
                .any(|e| matches!(e, SimEvent::CastStarted { .. }))
        );
        assert!(
            r3.events
                .iter()
                .any(|e| matches!(e, SimEvent::PickupCollected { .. }))
        );
        assert_eq!(game.view().hero().currency, 2);
        assert_eq!(
            game.view()
                .hero()
                .action
                .as_ref()
                .unwrap()
                .cooldown
                .remaining_units(),
            -2 * TIME_UNITS_PER_TICK
        );
        let TickOutcome::Stepped(r4) = game.step_tick().unwrap() else {
            panic!();
        };
        let cast = r4.events.iter().find_map(|e| match e {
            SimEvent::CastStarted {
                target,
                cooldown_after_units,
                ..
            } => Some((*target, *cooldown_after_units)),
            _ => None,
        });
        // Foe 1 is out of range (61 > 60), so target is nearest eligible foe 2. Overshoot capped at
        // one tick even though cooldown was -3000 before decrement.
        assert_eq!(
            cast,
            Some((
                FoeId::new(2),
                game.view()
                    .rules()
                    .expect("synthetic rules")
                    .base_cooldown_units()
                    - TIME_UNITS_PER_TICK
            ))
        );
        assert_eq!(game.view().foe(FoeId::new(2)).unwrap().health.current(), 23);
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 30);
    }

    #[test]
    fn dead_foe_is_not_target_eligible() {
        let scenario = SyntheticScenario {
            foes: vec![
                SyntheticFoe {
                    id: FoeId::new(1),
                    health: 7, // one synthetic cast kills exactly
                    distance: 5,
                },
                SyntheticFoe {
                    id: FoeId::new(2),
                    health: 20,
                    distance: 10,
                },
            ],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let TickOutcome::Stepped(r2) = game.step_tick().unwrap() else {
            panic!()
        };
        assert!(r2.events.iter().any(
            |e| matches!(e, SimEvent::CastStarted { target, .. } if *target == FoeId::new(1))
        ));
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 0);
        assert!(!game.view().foe(FoeId::new(1)).unwrap().health.is_alive());
        // Cooldown after tick 2 is 1500; tick 3 decrements to 500 (not ready) — no cast.
        let TickOutcome::Stepped(r3) = game.step_tick().unwrap() else {
            panic!()
        };
        assert!(
            !r3.events
                .iter()
                .any(|e| matches!(e, SimEvent::CastStarted { .. }))
        );
        // tick 4: 500 -> -500 ready; target selection skips dead foe 1 and casts at foe 2.
        let TickOutcome::Stepped(r4) = game.step_tick().unwrap() else {
            panic!()
        };
        let target = r4.events.iter().find_map(|e| match e {
            SimEvent::CastStarted { target, .. } => Some(*target),
            _ => None,
        });
        assert_eq!(target, Some(FoeId::new(2)));
    }

    #[test]
    fn pause_and_level_up_boundaries_do_not_advance_or_burst_and_reset_interpolation() {
        let mut acc = HostFrameAccumulator::new();
        let mut game = game_default(0);
        // Opening frame with a stall 0.2 s plans 6 catch-up ticks, but tick 1 enters LevelUp and
        // catch-up must stop immediately (only 1 executed), discarding remaining carry.
        let opening_frame = game.advance_host_frame(&mut acc, 0.2).unwrap();
        assert_eq!(opening_frame.planned_ticks, 6);
        assert_eq!(opening_frame.ticks_executed, 1);
        assert!(opening_frame.interrupted);
        assert!(matches!(opening_frame.state, PlayState::LevelUp(_)));
        assert_eq!(opening_frame.tick, tick(1));
        assert_eq!(opening_frame.alpha, 1.0);
        assert_eq!(acc.carry_seconds(), 0.0);
        assert!(!acc.interpolation().active);

        // Several large frames while LevelUp: no ticks, no carry, no RNG/timer movement.
        let rng_before = game.view().rng_snapshots();
        for _ in 0..3 {
            let frame = game.advance_host_frame(&mut acc, 0.2).unwrap();
            assert_eq!(frame.planned_ticks, 0);
            assert_eq!(frame.ticks_executed, 0);
            assert_eq!(frame.state, opening_frame.state);
        }
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().rng_snapshots(), rng_before);
        assert_eq!(acc.carry_seconds(), 0.0);

        // Resolve the pick between ticks (no time advance), then a short resume frame must not burst
        // stale catch-up ticks from the discarded 0.2 s frames.
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        assert!(game.is_playing());
        let epoch_before_resume = acc.interpolation().epoch;
        let resume_frame = game.advance_host_frame(&mut acc, 0.0167).unwrap();
        assert_eq!(resume_frame.planned_ticks, 0);
        assert_eq!(resume_frame.ticks_executed, 0);
        assert!(resume_frame.interpolation.reset_this_frame);
        assert!(resume_frame.interpolation.epoch > epoch_before_resume);
        assert!(acc.carry_seconds() < crate::host::TICK_SECONDS);

        // Pausing mid-play: no advancement while paused, resume resets interpolation.
        // Finish this frame's tick so state is Playing at boundary 2.
        let finish_frame = game.advance_host_frame(&mut acc, 0.02).unwrap();
        assert_eq!(finish_frame.ticks_executed, 1);
        assert_eq!(finish_frame.tick, tick(2));
        let _pause = game.pause().unwrap();
        assert!(matches!(game.view().state(), PlayState::Paused));
        let paused_rng = game.view().rng_snapshots();
        for _ in 0..5 {
            let frame = game.advance_host_frame(&mut acc, 0.2).unwrap();
            assert_eq!(frame.planned_ticks, 0);
            assert_eq!(frame.ticks_executed, 0);
        }
        assert_eq!(game.view().tick(), tick(2));
        assert_eq!(game.view().rng_snapshots(), paused_rng);
        let _resume = game.resume().unwrap();
        let resume2 = game.advance_host_frame(&mut acc, 0.01).unwrap();
        assert_eq!(resume2.ticks_executed, 0);
        assert!(resume2.interpolation.reset_this_frame);
        assert_eq!(resume2.state, PlayState::Playing);
    }

    #[test]
    fn direct_no_advance_changes_nothing_and_leaves_commands_queued() {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let before_tick = game.view().tick();
        let before_rng = game.view().rng_snapshots();
        let before_ui = game.view().ui_revision();
        let before_state = game.view().state().clone();
        for _ in 0..3 {
            let outcome = game.step_tick().unwrap();
            match outcome {
                TickOutcome::NoAdvance(no) => {
                    assert_eq!(no.tick, before_tick);
                    assert_eq!(no.state, before_state);
                    assert_eq!(no.pending_commands, 1);
                }
                TickOutcome::Stepped(_) => panic!("must not advance"),
            }
        }
        assert_eq!(game.view().tick(), before_tick);
        assert_eq!(game.view().rng_snapshots(), before_rng);
        assert_eq!(game.view().ui_revision(), before_ui);
        assert_eq!(game.view().pending_command_count(), 1);
        assert_eq!(game.view().state(), &before_state);
    }

    #[test]
    fn pickup_phase_runs_before_offer_phase_and_pickup_effect_is_visible_to_offer() {
        // Synthetic pickup collected on tick 1 grants 10 synthetic XP (one pending level-up). The
        // pickup event must precede the opening offer event, and the opening slot pick still takes
        // precedence over the pending level-up count (reference `offerLevelUp`).
        let scenario = SyntheticScenario {
            pickups: vec![SyntheticPickup {
                id: PickupId::new(5),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let TickOutcome::Stepped(report) = game.step_tick().unwrap() else {
            panic!();
        };
        let pickup_pos = report
            .events
            .iter()
            .position(|event| matches!(event, SimEvent::PickupCollected { pickup_id, .. } if *pickup_id == PickupId::new(5)))
            .expect("pickup event");
        let offer_pos = report
            .events
            .iter()
            .position(|event| matches!(event, SimEvent::OfferOpened { .. }))
            .expect("offer event");
        assert!(
            pickup_pos < offer_pos,
            "pickup must be processed before offer"
        );
        assert_eq!(game.view().hero().xp, 10);
        assert_eq!(game.view().hero().pending_level_ups, 1);
        let view_after = game.view();
        let PlayState::LevelUp(level) = view_after.state() else {
            panic!();
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level.cards.len(), 3);
        let _ = game.step_tick().unwrap(); // NoAdvance leaves pending picks queued / state unchanged.
    }

    #[test]
    fn post_opening_level_up_is_explicitly_unsupported_not_fabricated() {
        let scenario = SyntheticScenario {
            pickups: vec![SyntheticPickup {
                id: PickupId::new(5),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let _ = game.step_tick().unwrap();
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let TickOutcome::Stepped(report) = game.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(report.tick, tick(2));
        let PlayState::LevelUp(level) = &report.post_state else {
            panic!("second offer should open explicitly unsupported level-up state");
        };
        assert_eq!(level.offer, LevelUpOffer::UnsupportedNonOpeningLevelUp);
        assert!(level.cards.is_empty());
        assert_eq!(game.view().hero().pending_level_ups, 0);
    }

    #[test]
    fn timers_fire_fifo_at_tick_phase_and_timer_phase_insertion_is_deferred() {
        let scenario = SyntheticScenario {
            timers: vec![
                SyntheticTimer {
                    due_tick: tick(2),
                    effect: GameTimer::Record(1),
                },
                SyntheticTimer {
                    due_tick: tick(2),
                    effect: GameTimer::Record(2),
                },
                SyntheticTimer {
                    due_tick: tick(3),
                    effect: GameTimer::ScheduleDeferred {
                        delay_ticks: 0,
                        tag: 99,
                    },
                },
                SyntheticTimer {
                    due_tick: tick(3),
                    effect: GameTimer::Record(3),
                },
            ],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        // tick 1: opening tick, timers due 2/3 not due yet.
        let TickOutcome::Stepped(r1) = game.step_tick().unwrap() else {
            panic!()
        };
        assert!(
            !r1.events
                .iter()
                .any(|e| matches!(e, SimEvent::TimerFired { .. }))
        );
        // pick between ticks
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        // tick 2: due 1 and 2 in FIFO insertion order.
        let TickOutcome::Stepped(r2) = game.step_tick().unwrap() else {
            panic!()
        };
        let fired2: Vec<u32> = r2
            .events
            .iter()
            .filter_map(|e| match e {
                SimEvent::TimerFired {
                    effect: GameTimer::Record(tag),
                    ..
                } => Some(*tag),
                _ => None,
            })
            .collect();
        assert_eq!(fired2, vec![1, 2]);
        // tick 3: due Record(3) fires; ScheduleDeferred(99, delay 0) fires as timer event but the
        // inserted timer (due tick 3, inserted during timer phase) must NOT fire in this phase.
        let TickOutcome::Stepped(r3) = game.step_tick().unwrap() else {
            panic!()
        };
        let fired3: Vec<u32> = r3
            .events
            .iter()
            .filter_map(|e| match e {
                SimEvent::TimerFired {
                    effect: GameTimer::Record(tag),
                    ..
                } => Some(*tag),
                _ => None,
            })
            .collect();
        assert_eq!(fired3, vec![3]);
        assert!(r3.events.iter().any(|e| matches!(
            e,
            SimEvent::TimerScheduledDeferred { due_tick, tag: 99, .. } if *due_tick == tick(3)
        )));
        // tick 4: deferred timer 99 now fires at the next timer phase.
        let TickOutcome::Stepped(r4) = game.step_tick().unwrap() else {
            panic!()
        };
        let fired4: Vec<u32> = r4
            .events
            .iter()
            .filter_map(|e| match e {
                SimEvent::TimerFired {
                    effect: GameTimer::Record(tag),
                    ..
                } => Some(*tag),
                _ => None,
            })
            .collect();
        assert_eq!(fired4, vec![99]);
    }

    #[test]
    fn command_admission_is_all_or_nothing_and_validates_identity_order_and_ui_revision() {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap(); // LevelUp opening
        let valid = pick_command(&game, 10, 0);
        // An invalid card index in the empty queue is rejected without admitting anything.
        let bad_index = envelope(
            &game,
            16,
            0,
            Some(game.view().ui_revision()),
            game.view().next_tick().unwrap(),
            ClientCommand::PickCard { index: 3 },
        );
        assert!(matches!(
            game.apply_commands(vec![bad_index]).unwrap_err().reasons[0].kind,
            CommandRejectKind::InvalidCardIndex {
                index: 3,
                offered: 3
            }
        ));
        assert_eq!(game.view().pending_command_count(), 0);
        // Bad batch: first valid, second stale UI revision -> nothing admitted.
        let bad_ui = envelope(
            &game,
            11,
            1,
            Some(UiRevision::new(game.view().ui_revision().get() - 1).unwrap()),
            valid.target_tick(),
            ClientCommand::PickCard { index: 0 },
        );
        let err = game
            .apply_commands(vec![valid.clone(), bad_ui.clone()])
            .unwrap_err();
        assert_eq!(err.command_ids.len(), 2);
        // Documented first-failure policy: all batch IDs are reported, but only the first invalid
        // envelope's typed reason is returned (not one reason per envelope).
        assert_eq!(err.reasons.len(), 1);
        assert_eq!(err.reasons[0].command_id, bad_ui.id());
        assert!(matches!(
            err.reasons[0].kind,
            CommandRejectKind::StaleUiRevision { .. }
        ));
        assert_eq!(game.view().pending_command_count(), 0);
        // Corrected batch admits.
        let ok = game.apply_commands(vec![valid.clone()]).unwrap();
        assert_eq!(ok.admitted, vec![valid.id()]);
        // Duplicate id rejected; stale session/generation/target/seq rejected without queue change.
        let dup = envelope(
            &game,
            valid.id().get(),
            1,
            Some(game.view().ui_revision()),
            valid.target_tick(),
            ClientCommand::PickCard { index: 0 },
        );
        assert_eq!(
            game.apply_commands(vec![dup]).unwrap_err().reasons[0].kind,
            CommandRejectKind::DuplicateCommandId
        );
        let stale_session = CommandEnvelope::new(
            CommandId::new(12).unwrap(),
            SessionId::new(99).unwrap(),
            game.view().generation_id(),
            valid.target_tick(),
            1,
            Some(game.view().ui_revision().get()),
            ClientCommand::PickCard { index: 0 },
        )
        .unwrap();
        assert!(matches!(
            game.apply_commands(vec![stale_session])
                .unwrap_err()
                .reasons[0]
                .kind,
            CommandRejectKind::StaleSession { .. }
        ));
        let stale_gen = CommandEnvelope::new(
            CommandId::new(13).unwrap(),
            game.view().session_id(),
            GenerationId::new(2),
            valid.target_tick(),
            1,
            Some(game.view().ui_revision().get()),
            ClientCommand::PickCard { index: 0 },
        )
        .unwrap();
        assert!(matches!(
            game.apply_commands(vec![stale_gen]).unwrap_err().reasons[0].kind,
            CommandRejectKind::StaleGeneration { .. }
        ));
        let wrong_target = envelope(
            &game,
            14,
            1,
            Some(game.view().ui_revision()),
            tick(3),
            ClientCommand::PickCard { index: 0 },
        );
        assert!(matches!(
            game.apply_commands(vec![wrong_target]).unwrap_err().reasons[0].kind,
            CommandRejectKind::TargetOrder { .. }
        ));
        let wrong_seq = envelope(
            &game,
            15,
            2,
            Some(game.view().ui_revision()),
            valid.target_tick(),
            ClientCommand::PickCard { index: 0 },
        );
        assert!(matches!(
            game.apply_commands(vec![wrong_seq]).unwrap_err().reasons[0].kind,
            CommandRejectKind::SequenceOrder {
                expected: 1,
                found: 2
            }
        ));
        // A second pick for the same target tick is rejected as duplicate tick intent.
        let second_pick = envelope(
            &game,
            16,
            1,
            Some(game.view().ui_revision()),
            valid.target_tick(),
            ClientCommand::PickCard { index: 1 },
        );
        assert!(matches!(
            game.apply_commands(vec![second_pick]).unwrap_err().reasons[0].kind,
            CommandRejectKind::DuplicatePickForTick
        ));
        assert_eq!(game.view().pending_command_count(), 1);
        // The originally admitted pick still resolves exactly once.
        let between = game.apply_between_tick_commands().unwrap();
        assert_eq!(between.applied, vec![valid.id()]);
        assert!(matches!(between.state, PlayState::Playing));
    }

    #[test]
    fn unsupported_card_variants_are_rejected_explicitly_and_change_nothing() {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap();
        for (offset, payload) in [
            (0u64, ClientCommand::RerollCards),
            (1, ClientCommand::SkipCards),
            (2, ClientCommand::BanishCard { index: 0 }),
        ] {
            let env = envelope(
                &game,
                900 + offset,
                0,
                Some(game.view().ui_revision()),
                game.view().next_tick().unwrap(),
                payload,
            );
            let err = game.apply_commands(vec![env]).unwrap_err();
            assert!(matches!(
                err.reasons[0].kind,
                CommandRejectKind::UnsupportedCommand { .. }
            ));
            assert_eq!(game.view().pending_command_count(), 0);
            assert!(matches!(game.view().state(), PlayState::LevelUp(_)));
        }
    }

    #[test]
    fn construction_rejects_invalid_synthetic_bounds() {
        let scenario = SyntheticScenario {
            hero_health: 0,
            ..SyntheticScenario::default()
        };
        let mut init = GameInit::synthetic(0, session());
        init.scenario = scenario;
        assert!(matches!(
            Game::new(init),
            Err(GameInitError::Scenario(ScenarioError::ZeroHeroHealth))
        ));

        // SyntheticRules cannot be constructed with a zero/negative/unsafe base cooldown at all.
        assert_eq!(
            SyntheticRules::new(
                SyntheticRules::default().cast_damage(),
                SyntheticRules::default().cast_range(),
                SyntheticRules::default().cast_currency_cost(),
                0,
                SyntheticRules::default().level_up_xp(),
            ),
            Err(ScenarioError::InvalidBaseCooldownUnits(0))
        );
        assert_eq!(
            SyntheticRules::new(
                SyntheticRules::default().cast_damage(),
                SyntheticRules::default().cast_range(),
                SyntheticRules::default().cast_currency_cost(),
                i64::MAX,
                SyntheticRules::default().level_up_xp(),
            ),
            Err(ScenarioError::InvalidBaseCooldownUnits(i64::MAX))
        );

        let mut scenario = SyntheticScenario::default();
        scenario.foes.push(scenario.foes[0].clone());
        let mut init = GameInit::synthetic(0, session());
        init.scenario = scenario;
        assert!(matches!(
            Game::new(init),
            Err(GameInitError::Scenario(ScenarioError::DuplicateFoeId(_)))
        ));

        // GenerationId zero is a valid canonical model value and is accepted intentionally as
        // the documented initial generation (no sim-local non-zero rejection).
        let init = GameInit::synthetic(0, session());
        assert_eq!(init.generation, INITIAL_GENERATION);
        let game = Game::new(init).unwrap();
        assert_eq!(game.view().generation_id(), INITIAL_GENERATION);
    }

    #[test]
    fn direct_ticks_and_variable_jitter_frames_produce_identical_state() {
        // Both games: tick 1 opening, pick Fire Bolt between ticks, then run 30 further ticks.
        let mut direct = game_default(0x1234_5678);
        let _ = direct.step_tick().unwrap();
        direct
            .apply_commands(vec![pick_command(&direct, 1, 0)])
            .unwrap();
        let _ = direct.apply_between_tick_commands().unwrap();
        for _ in 0..30 {
            let outcome = direct.step_tick().unwrap();
            assert!(matches!(outcome, TickOutcome::Stepped(_)));
        }
        assert_eq!(direct.view().tick(), tick(31));

        let mut frame_game = game_default(0x1234_5678);
        let mut acc = HostFrameAccumulator::new();
        // First frame produces tick 1 (opening LevelUp) and stops; then pick between ticks.
        let first = frame_game.advance_host_frame(&mut acc, 0.04).unwrap();
        assert_eq!(first.ticks_executed, 1);
        assert!(matches!(first.state, PlayState::LevelUp(_)));
        frame_game
            .apply_commands(vec![pick_command(&frame_game, 1, 0)])
            .unwrap();
        let _ = frame_game.apply_between_tick_commands().unwrap();
        // Dyadic jitter frames (1/1024 units) summing exactly to 1.0 s => 30 complete ticks.
        let units: [u32; 33] = [
            7, 19, 3, 41, 12, 6, 33, 27, 9, 24, 18, 1, 55, 14, 22, 8, 32, 11, 5, 19, 47, 6, 13, 28,
            21, 4, 37, 9, 15, 23, 192, 113, 150,
        ];
        assert_eq!(units.iter().sum::<u32>(), 1024);
        let mut produced = 0u32;
        for unit in units {
            let dt = f64::from(unit) / 1024.0;
            let outcome = frame_game.advance_host_frame(&mut acc, dt).unwrap();
            produced += outcome.ticks_executed;
            assert!(outcome.planned_ticks <= crate::host::MAX_TICKS_PER_FRAME);
        }
        assert_eq!(produced, 30);
        assert_eq!(frame_game.view().tick(), tick(31));
        // Compare authoritative read-only views (events are grouped differently per frame, so
        // compare state, tick, hero, foes, RNG streams, UI revision).
        assert_eq!(frame_game.view().tick(), direct.view().tick());
        assert_eq!(frame_game.view().state(), direct.view().state());
        assert_eq!(frame_game.view().hero(), direct.view().hero());
        assert_eq!(
            frame_game.view().rng_snapshots(),
            direct.view().rng_snapshots()
        );
        assert_eq!(frame_game.view().ui_revision(), direct.view().ui_revision());
        let frame_foes: Vec<_> = frame_game.view().foes().cloned().collect();
        let direct_foes: Vec<_> = direct.view().foes().cloned().collect();
        assert_eq!(frame_foes, direct_foes);
    }

    #[test]
    fn stall_frames_are_capped_and_do_not_leap_authoritative_time() {
        let mut game = game_default(0);
        let mut acc = HostFrameAccumulator::new();
        let frame = game.advance_host_frame(&mut acc, 5.0).unwrap();
        assert_eq!(frame.planned_ticks, 6);
        assert_eq!(frame.ticks_executed, 1); // opening tick stops at LevelUp
        assert!(frame.interrupted);
        assert_eq!(game.view().tick(), tick(1));

        // A non-opening game stall: after pick, a 5 s frame at most 6 ticks (not 150).
        let _ = game
            .apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let frame2 = game.advance_host_frame(&mut acc, 5.0).unwrap();
        assert_eq!(frame2.planned_ticks, 6);
        assert_eq!(frame2.ticks_executed, 6);
        assert_eq!(game.view().tick(), tick(7));
    }

    #[test]
    fn initial_tick_zero_frame_and_paused_direct_no_advance() {
        let mut game = game_default(0);
        let mut acc = HostFrameAccumulator::new();
        // Initial frame shorter than one tick: post-step boundary stays Tick(0), no step occurs.
        let first = game.advance_host_frame(&mut acc, 0.01).unwrap();
        assert_eq!(first.planned_ticks, 0);
        assert_eq!(first.ticks_executed, 0);
        assert_eq!(first.tick, tick(0));
        assert_eq!(first.state, PlayState::Playing);
        assert_eq!(game.view().tick(), tick(0));
        assert_eq!(game.view().rng_snapshots()[0].draws, 0);
        // Carry plus next frame completes exactly one tick; post-step state is LevelUp at Tick(1).
        let second = game.advance_host_frame(&mut acc, 0.03).unwrap();
        assert_eq!(second.ticks_executed, 1);
        assert_eq!(second.tick, tick(1));
        assert!(matches!(second.state, PlayState::LevelUp(_)));
        assert_eq!(second.alpha, 1.0);
        assert_eq!(game.view().rng_snapshots()[0].draws, 3);

        // Direct tick while Paused returns NoAdvance with no time/RNG movement; resume works.
        let mut paused_game = game_default(0);
        let _ = paused_game.pause().unwrap();
        let rng_before = paused_game.view().rng_snapshots();
        assert_eq!(paused_game.view().tick(), tick(0));
        let TickOutcome::NoAdvance(no) = paused_game.step_tick().unwrap() else {
            panic!("paused direct tick must not advance");
        };
        assert_eq!(no.state, PlayState::Paused);
        assert_eq!(no.tick, tick(0));
        assert_eq!(paused_game.view().rng_snapshots(), rng_before);
        let _ = paused_game.resume().unwrap();
        assert!(matches!(
            paused_game.step_tick().unwrap(),
            TickOutcome::Stepped(_)
        ));
        assert_eq!(paused_game.view().tick(), tick(1));
    }

    #[test]
    fn timer_currency_overflow_tick_is_failure_atomic_and_retry_preserves_effects() {
        let scenario = SyntheticScenario {
            hero_currency: u32::MAX,
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::AddCurrency { amount: 1 },
            }],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(3),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0x1234_5678);
        let before = game.export_save().unwrap();
        // The initial GameInit state with max currency and an overflowing scheduled timer
        // is constructible and saveable; the overflow is a typed tick-time error, not a hidden
        // pre-save invalid state. Loading that exact snapshot round-trips unchanged.
        assert_eq!(
            Game::load_synthetic_save(before.clone())
                .unwrap()
                .export_save()
                .unwrap(),
            before
        );
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().gameplay_draws(), 0);

        assert_eq!(game.step_tick().unwrap_err(), SimError::CurrencyOverflow);

        // Entire exported state (including pending command queue, timers, pickups, RNG, queue seq)
        // is byte-for-byte equivalent to before the failed tick.
        let after = game.export_save().unwrap();
        assert_eq!(after, before);
        assert_eq!(game.view().tick(), tick(0));
        assert_eq!(game.view().state(), &PlayState::Playing);
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().gameplay_draws(), 0);
        // A second failing retry remains identical (no hidden consumption on first failure).
        assert_eq!(game.step_tick().unwrap_err(), SimError::CurrencyOverflow);
        assert_eq!(game.export_save().unwrap(), before);

        // Fix only the initial currency in the saved snapshot and retry: both the timer and pickup
        // effects must still be present, and the opening offer/RNG draws must occur once.
        let fixed = mutate_payload(before.clone(), |payload| payload.hero.currency = 0);
        let mut retry = Game::load_synthetic_save(fixed).unwrap();
        let TickOutcome::Stepped(report) = retry.step_tick().unwrap() else {
            panic!();
        };
        assert_eq!(report.tick, tick(1));
        assert!(report.events.iter().any(|e| matches!(
            e,
            SimEvent::TimerFired {
                effect: GameTimer::AddCurrency { amount: 1 },
                ..
            }
        )));
        assert!(report.events.iter().any(|e| matches!(
            e,
            SimEvent::PickupCollected {
                pickup_id,
                effect: PickupEffect::AddXp(10)
            } if *pickup_id == PickupId::new(3)
        )));
        assert_eq!(retry.view().hero().currency, 1);
        assert_eq!(retry.view().hero().xp, 10);
        assert_eq!(retry.view().hero().pending_level_ups, 1);
        assert_eq!(retry.view().gameplay_draws(), 3);
        let view = retry.view();
        assert!(
            matches!(view.state(), PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick)
        );
    }

    #[test]
    fn currency_pickup_overflow_rolls_back_earlier_timer_phase_in_same_tick() {
        let scenario = SyntheticScenario {
            hero_currency: u32::MAX,
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::Record(7),
            }],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(4),
                collect_tick: tick(1),
                effect: PickupEffect::AddCurrency(1),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0x1234_5678);
        let before = game.export_save().unwrap();
        assert_eq!(game.step_tick().unwrap_err(), SimError::CurrencyOverflow);
        let after = game.export_save().unwrap();
        // The earlier Record timer in the same staged tick must be restored, not silently lost,
        // and no event or gameplay RNG draw leaks from the failed tick.
        assert_eq!(after, before);
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().gameplay_draws(), 0);

        let fixed = mutate_payload(before.clone(), |payload| payload.hero.currency = 0);
        let mut retry = Game::load_synthetic_save(fixed).unwrap();
        let TickOutcome::Stepped(report) = retry.step_tick().unwrap() else {
            panic!();
        };
        let record_pos = report
            .events
            .iter()
            .position(|e| {
                matches!(
                    e,
                    SimEvent::TimerFired {
                        effect: GameTimer::Record(7),
                        ..
                    }
                )
            })
            .expect("timer event survives rollback");
        let pickup_pos = report
            .events
            .iter()
            .position(|e| matches!(e, SimEvent::PickupCollected { pickup_id, .. } if *pickup_id == PickupId::new(4)))
            .expect("pickup event");
        assert!(record_pos < pickup_pos);
        assert_eq!(retry.view().hero().currency, 1);
        assert_eq!(retry.view().pending_timers(), 0);
        assert_eq!(retry.view().pending_pickups(), 0);
    }

    #[test]
    fn xp_pickup_overflow_rolls_back_timer_pickup_and_rng_state() {
        let scenario = SyntheticScenario {
            hero_xp: u32::MAX,
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::Record(8),
            }],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(5),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(1),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let before = game.export_save().unwrap();
        assert_eq!(game.step_tick().unwrap_err(), SimError::XpOverflow);
        let after = game.export_save().unwrap();
        assert_eq!(after, before);
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().gameplay_draws(), 0);
        assert_eq!(game.view().tick(), tick(0));

        let fixed = mutate_payload(before.clone(), |payload| payload.hero.xp = 0);
        let mut retry = Game::load_synthetic_save(fixed).unwrap();
        let TickOutcome::Stepped(report) = retry.step_tick().unwrap() else {
            panic!();
        };
        assert!(report.events.iter().any(|e| matches!(
            e,
            SimEvent::TimerFired {
                effect: GameTimer::Record(8),
                ..
            }
        )));
        assert!(report.events.iter().any(|e| matches!(
            e,
            SimEvent::PickupCollected { pickup_id, .. } if *pickup_id == PickupId::new(5)
        )));
        assert_eq!(retry.view().hero().xp, 1);
        assert_eq!(retry.view().pending_timers(), 0);
        assert_eq!(retry.view().pending_pickups(), 0);
        assert!(matches!(
            retry.view().state(),
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::OpeningFirstPick
        ));
    }

    #[test]
    fn earlier_action_phase_rolls_back_when_later_timer_overflows() {
        let scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: tick(2),
                effect: GameTimer::AddCurrency { amount: u32::MAX },
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let _ = game.step_tick().unwrap(); // tick 1 opening LevelUp
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let before_tick2 = game.export_save().unwrap();
        assert_eq!(before_tick2.state().hero.currency, 10);
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 30);
        let action_before = game.view().hero().action.clone().unwrap();
        assert_eq!(action_before.cooldown, Cooldown::ZERO);

        assert_eq!(game.step_tick().unwrap_err(), SimError::CurrencyOverflow);
        let after = game.export_save().unwrap();
        assert_eq!(after, before_tick2);
        // Action cast damage/currency spend/cooldown change must all be rolled back too.
        assert_eq!(game.view().hero().currency, 10);
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 30);
        assert_eq!(
            game.view().hero().action.as_ref().unwrap().cooldown,
            Cooldown::ZERO
        );
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().gameplay_draws(), 3);
    }

    #[test]
    fn ui_revision_overflow_rolls_back_rng_draws_timer_pickup_offer_and_state() {
        let scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::Record(9),
            }],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(6),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0x1234_5678);
        game.ui_revision = UiRevision::MAX;
        let before = game.export_save().unwrap();
        assert_eq!(game.step_tick().unwrap_err(), SimError::UiRevisionOverflow);
        let after = game.export_save().unwrap();
        // The staged tick phases already rolled opening cards (3 RNG draws) and opened the offer
        // before the end-of-tick screen-change revision bump failed; the whole transaction must
        // restore RNG state, opening flag, timer, pickup, state and tick.
        assert_eq!(after, before);
        assert_eq!(game.view().gameplay_draws(), 0);
        assert_eq!(game.view().tick(), tick(0));
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().state(), &PlayState::Playing);
    }

    #[test]
    fn host_frame_later_tick_failure_rolls_back_prior_ticks_and_events() {
        let scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: tick(3),
                effect: GameTimer::AddCurrency { amount: u32::MAX },
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0);
        let _ = game.step_tick().unwrap(); // tick 1 LevelUp
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let before_frame = game.export_save().unwrap();
        let mut acc = HostFrameAccumulator::new();
        // 0.2 s plans 6 ticks: tick 2 casts successfully, tick 3's timer overflows. The whole
        // frame must roll back rather than leaving tick 2 committed without its events.
        assert_eq!(
            game.advance_host_frame(&mut acc, 0.2).unwrap_err(),
            SimError::CurrencyOverflow
        );
        assert_eq!(game.export_save().unwrap(), before_frame);
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().hero().currency, 10);
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 30);
        assert_eq!(acc.carry_seconds(), 0.0);
        assert!(!acc.interpolation().active);
        assert!(acc.interpolation().reset_this_frame);
    }

    #[test]
    fn between_tick_pick_error_rolls_back_queue_pop_and_state_without_poisoning() {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap(); // LevelUp opening, ui_revision 2
        // Admit a pick with no expected revision so the artificial failed-bump state below is
        // still a saveable state (a matching Some(revision) would correctly be rejected by export
        // once the revision is forced for the overflow test).
        let cmd = envelope(
            &game,
            1,
            0,
            None,
            game.view().next_tick().unwrap(),
            ClientCommand::PickCard { index: 0 },
        );
        game.apply_commands(vec![cmd]).unwrap();
        // Force the next ui_revision bump inside apply_between_tick_commands to fail after the
        // queue pop.
        game.ui_revision = UiRevision::MAX;
        let before = game.export_save().unwrap();
        assert_eq!(
            game.apply_between_tick_commands().unwrap_err(),
            SimError::UiRevisionOverflow
        );
        let after = game.export_save().unwrap();
        assert_eq!(after, before);
        assert_eq!(game.view().pending_command_count(), 1);
        assert!(matches!(game.view().state(), PlayState::LevelUp(_)));
        assert!(game.view().hero().action.is_none());
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().gameplay_draws(), 3);

        // Restore a valid revision and retry: the preserved pending pick resolves exactly once.
        game.ui_revision = UiRevision::new(2).unwrap();
        let outcome = game.apply_between_tick_commands().unwrap();
        assert_eq!(outcome.tick, tick(1));
        assert!(matches!(outcome.state, PlayState::Playing));
        assert_eq!(outcome.applied.len(), 1);
        assert_eq!(game.view().pending_command_count(), 0);
        assert!(game.view().hero().action.is_some());
    }

    #[test]
    fn step_tick_error_preserves_pending_command_queue_unchanged() {
        let mut game = game_default(0);
        // Artificially place an admitted modal command in Playing for this rollback assertion
        // (normal admission/load rejects that state). Direct stepping must error without consuming
        // or otherwise altering the queued envelope or any other field.
        let env = pick_command(&game, 33, 0);
        game.ledger
            .record_batch(std::slice::from_ref(&env))
            .expect("admit test envelope into canonical ledger");
        game.commands.push_back(env);
        // Export correctly refuses this artificial loader-rejected state; use the complete
        // controller debug snapshot (all fields) to prove step rollback leaves everything intact.
        assert!(matches!(
            game.export_save(),
            Err(SaveError::InvalidPayload {
                reason: "pending pick outside opening level-up state"
            })
        ));
        let before = format!("{:?}", game);
        assert!(matches!(
            game.step_tick(),
            Err(SimError::CommandExecution { .. })
        ));
        assert_eq!(format!("{:?}", game), before);
        assert!(matches!(
            game.export_save(),
            Err(SaveError::InvalidPayload {
                reason: "pending pick outside opening level-up state"
            })
        ));
        assert_eq!(game.view().pending_command_count(), 1);
        assert_eq!(game.view().tick(), tick(0));
        assert_eq!(game.view().gameplay_draws(), 0);
    }

    fn picked_at_tick1() -> Game {
        let mut game = game_default(0);
        let _ = game.step_tick().unwrap(); // tick 1 opening LevelUp
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        assert!(matches!(game.view().state(), PlayState::Playing));
        assert_eq!(game.view().tick(), tick(1));
        game
    }

    #[test]
    fn pause_revision_overflow_is_atomic_and_preserves_accumulator_epoch_and_carry() {
        let mut game = picked_at_tick1();
        let mut acc = HostFrameAccumulator::new();
        // Establish active playing interpolation with a small carry; epoch 1.
        let initial = acc.begin_frame(true, 0.01).unwrap();
        assert_eq!(initial.ticks, 0);
        assert_eq!(initial.interpolation_epoch, 1);
        let carry_before = acc.carry_seconds();
        let epoch_before = acc.interpolation().epoch;
        let reset_before = acc.interpolation().reset_this_frame;
        let alpha_before = acc.interpolation().alpha;
        assert!(carry_before > 0.0);
        assert!(acc.interpolation().active);

        // Pause at UI revision u64::MAX fails in the checked increment. State/revision and every
        // other controller field must remain exactly as before; interpolation epoch/carry do not
        // drift or reset because playback never actually left Playing.
        let valid_ui_revision = game.view().ui_revision();
        game.ui_revision = UiRevision::MAX;
        let before = game.export_save().unwrap();
        assert_eq!(game.pause().unwrap_err(), SimError::UiRevisionOverflow);
        assert_eq!(game.export_save().unwrap(), before);
        assert!(matches!(game.view().state(), PlayState::Playing));
        assert_eq!(game.view().ui_revision(), UiRevision::MAX);
        assert_eq!(acc.interpolation().epoch, epoch_before);
        assert_eq!(acc.interpolation().reset_this_frame, reset_before);
        assert_eq!(acc.interpolation().alpha, alpha_before);
        assert_eq!(acc.carry_seconds(), carry_before);
        assert!(acc.interpolation().active);

        // A subsequent playing host frame still sees the same epoch and carry (no extra reset or
        // bit drift caused by the failed pause attempt).
        let after_error_frame = acc.begin_frame(game.is_playing(), 0.0).unwrap();
        assert!(game.is_playing());
        assert_eq!(after_error_frame.interpolation_epoch, epoch_before);
        assert!(!after_error_frame.resumed);
        assert!(!after_error_frame.interpolation_reset);
        assert_eq!(after_error_frame.carry_seconds, carry_before);
        assert_eq!(after_error_frame.alpha, alpha_before);

        // Restore a valid revision: conventional pause/resume still works, advances only UI
        // revision/state (no time advance), and round-trips through save/load.
        game.ui_revision = valid_ui_revision;
        let paused = game.pause().unwrap();
        assert!(matches!(paused.state, PlayState::Paused));
        assert_eq!(
            paused.ui_revision,
            UiRevision::new(valid_ui_revision.get() + 1).unwrap()
        );
        assert_eq!(game.view().tick(), tick(1));
        let paused_save = game.export_save().unwrap();
        assert_eq!(
            Game::load_synthetic_save(paused_save.clone())
                .unwrap()
                .export_save()
                .unwrap(),
            paused_save
        );
        let nonplaying = acc.begin_frame(game.is_playing(), 0.2).unwrap();
        assert!(!game.is_playing());
        assert!(nonplaying.interpolation_reset);
        assert_eq!(nonplaying.ticks, 0);
        let epoch_paused = nonplaying.interpolation_epoch;
        assert!(epoch_paused > epoch_before);
        let still_paused = acc.begin_frame(game.is_playing(), 0.2).unwrap();
        assert_eq!(still_paused.interpolation_epoch, epoch_paused);
        assert!(!still_paused.interpolation_reset);
        assert_eq!(acc.carry_seconds(), 0.0);
        let resumed = game.resume().unwrap();
        assert!(matches!(resumed.state, PlayState::Playing));
        assert_eq!(
            resumed.ui_revision,
            UiRevision::new(valid_ui_revision.get() + 2).unwrap()
        );
        assert_eq!(game.view().tick(), tick(1));
    }

    #[test]
    fn resume_revision_overflow_is_atomic_and_preserves_accumulator_epoch_and_carry() {
        let mut game = picked_at_tick1();
        let paused = game.pause().unwrap();
        assert!(matches!(paused.state, PlayState::Paused));

        // Host accumulator: play one active frame, then observe the non-playing frame once so its
        // interpolation reset epoch is established before the failed resume.
        let mut acc = HostFrameAccumulator::new();
        let active = acc.begin_frame(true, 0.01).unwrap();
        assert_eq!(active.interpolation_epoch, 1);
        let nonplaying = acc.begin_frame(false, 0.2).unwrap();
        assert!(nonplaying.interpolation_reset);
        let paused_epoch = nonplaying.interpolation_epoch;
        assert_eq!(paused_epoch, 2);
        let stable_paused = acc.begin_frame(false, 0.2).unwrap();
        assert_eq!(stable_paused.interpolation_epoch, paused_epoch);
        assert!(!stable_paused.interpolation_reset);
        assert_eq!(acc.carry_seconds(), 0.0);

        // Resume at UI revision u64::MAX fails in the checked increment. State/revision and every
        // field stay Paused/exact; the accumulator neither bumps epoch nor accumulates carry.
        let valid_ui_revision = game.view().ui_revision();
        game.ui_revision = UiRevision::MAX;
        let before = game.export_save().unwrap();
        assert_eq!(game.resume().unwrap_err(), SimError::UiRevisionOverflow);
        assert_eq!(game.export_save().unwrap(), before);
        assert!(matches!(game.view().state(), PlayState::Paused));
        assert_eq!(game.view().ui_revision(), UiRevision::MAX);
        assert_eq!(acc.interpolation().epoch, paused_epoch);
        assert!(!acc.interpolation().active);
        assert_eq!(acc.carry_seconds(), 0.0);
        let after_error_frame = acc.begin_frame(game.is_playing(), 0.2).unwrap();
        assert_eq!(after_error_frame.ticks, 0);
        assert_eq!(after_error_frame.interpolation_epoch, paused_epoch);
        assert!(!after_error_frame.interpolation_reset);
        assert_eq!(after_error_frame.carry_seconds, 0.0);

        // Restore a valid revision: conventional resume works, resets interpolation once, does
        // not burst discarded paused time into carry/ticks, and only changes state/revision.
        game.ui_revision = valid_ui_revision;
        let resumed = game.resume().unwrap();
        assert!(matches!(resumed.state, PlayState::Playing));
        assert_eq!(
            resumed.ui_revision,
            UiRevision::new(valid_ui_revision.get() + 1).unwrap()
        );
        assert_eq!(game.view().tick(), tick(1));
        let resume_plan = acc.begin_frame(game.is_playing(), 0.01).unwrap();
        assert!(resume_plan.resumed);
        assert!(resume_plan.interpolation_reset);
        assert_eq!(resume_plan.interpolation_epoch, paused_epoch + 1);
        assert_eq!(resume_plan.ticks, 0);
        assert!(resume_plan.carry_seconds > 0.0 && resume_plan.carry_seconds < 0.011);
        assert_eq!(after_error_frame.carry_seconds, 0.0);
        // A pause after restoring valid state also works and round-trips.
        let paused_again = game.pause().unwrap();
        assert!(matches!(paused_again.state, PlayState::Paused));
        assert_eq!(
            paused_again.ui_revision,
            UiRevision::new(valid_ui_revision.get() + 2).unwrap()
        );
        let save = game.export_save().unwrap();
        assert_eq!(
            Game::load_synthetic_save(save.clone())
                .unwrap()
                .export_save()
                .unwrap(),
            save
        );
    }

    #[test]
    fn ordinary_tick_ui_revision_overflow_rolls_back_complete_controller_atomically() {
        let scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: tick(2),
                effect: GameTimer::AddCurrency { amount: 1 },
            }],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(3),
                collect_tick: tick(2),
                effect: PickupEffect::AddCurrency(1),
            }],
            ..SyntheticScenario::default()
        };
        let mut game = game_with(scenario, 0x1234_5678);
        let _ = game.step_tick().unwrap(); // tick 1 opening LevelUp (rev 2)
        game.apply_commands(vec![pick_command(&game, 1, 0)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap(); // tick 1 Playing (rev 3)
        assert_eq!(
            game.view().hero().action.as_ref().unwrap().skill,
            OpeningSkill::FireBolt
        );
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);

        // Force the HUD-change revision bump on ordinary tick 2 to overflow. Tick 2 phases would
        // otherwise cast (currency/cooldown/foe health), fire the timer and collect the pickup;
        // the whole controller transaction must roll back atomically.
        game.ui_revision = UiRevision::MAX;
        let before = game.export_save().unwrap();
        let before_rng = game.view().rng_snapshots();
        let before_ledger = game.view().command_ledger().clone();
        let before_pending: Vec<_> = game.view().pending_commands().cloned().collect();
        assert_eq!(game.step_tick().unwrap_err(), SimError::UiRevisionOverflow);
        assert_eq!(game.export_save().unwrap(), before);
        assert_eq!(game.view().tick(), tick(1));
        assert_eq!(game.view().next_tick(), Some(tick(2)));
        assert_eq!(game.view().ui_revision(), UiRevision::MAX);
        assert_eq!(game.view().state(), &PlayState::Playing);
        assert_eq!(game.view().hero().currency, 10);
        assert_eq!(
            game.view().hero().action.as_ref().unwrap().cooldown,
            Cooldown::ZERO
        );
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 30);
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().rng_snapshots(), before_rng);
        assert_eq!(game.view().command_ledger(), &before_ledger);
        assert_eq!(
            game.view().pending_commands().cloned().collect::<Vec<_>>(),
            before_pending
        );

        // Host-frame catch-up under the same failure rolls back the whole frame atomically too.
        let mut frame_game = game.clone();
        let mut accumulator = HostFrameAccumulator::new();
        let before_frame = frame_game.export_save().unwrap();
        assert_eq!(
            frame_game
                .advance_host_frame(&mut accumulator, 0.2)
                .unwrap_err(),
            SimError::UiRevisionOverflow
        );
        assert_eq!(frame_game.export_save().unwrap(), before_frame);
        assert_eq!(frame_game.view().tick(), tick(1));
        assert_eq!(frame_game.view().ui_revision(), UiRevision::MAX);
        assert_eq!(accumulator.carry_seconds(), 0.0);
        assert!(!accumulator.interpolation().active);
        assert!(accumulator.interpolation().reset_this_frame);

        // Restore a valid revision: the still-unused next tick executes exactly once, applies the
        // retained staged inputs and bumps the revision once for the visible HUD change.
        let valid_revision = UiRevision::new(3).unwrap();
        game.ui_revision = valid_revision;
        let TickOutcome::Stepped(report) = game.step_tick().unwrap() else {
            panic!("tick 2 should step after restoring a valid revision");
        };
        assert_eq!(report.tick, tick(2));
        assert!(matches!(report.post_state, PlayState::Playing));
        assert_eq!(
            game.view().ui_revision(),
            UiRevision::new(valid_revision.get() + 1).unwrap()
        );
        assert_eq!(game.view().hero().currency, 10); // 10 - 2 cast + 1 timer + 1 pickup
        assert_eq!(game.view().foe(FoeId::new(1)).unwrap().health.current(), 23);
        assert_eq!(game.view().pending_timers(), 0);
        assert_eq!(game.view().pending_pickups(), 0);
    }

    #[test]
    fn rng_draw_boundary_rolls_back_full_game_and_allows_ordinary_max_three_draw_retry() {
        let scenario = SyntheticScenario {
            hero_currency: 5,
            timers: vec![SyntheticTimer {
                due_tick: tick(1),
                effect: GameTimer::AddCurrency { amount: 3 },
            }],
            pickups: vec![SyntheticPickup {
                id: PickupId::new(1),
                collect_tick: tick(1),
                effect: PickupEffect::AddXp(10),
            }],
            ..SyntheticScenario::default()
        };
        let game = game_with(scenario, 0x1234_5678);
        let initial_export = game.export_save().unwrap();
        assert_eq!(initial_export.tick(), tick(0));
        assert_eq!(game.view().pending_command_count(), 0);
        assert_eq!(game.view().pending_timers(), 1);
        assert_eq!(game.view().pending_pickups(), 1);
        assert_eq!(game.view().hero().currency, 5);
        assert!(game.view().hero().action.is_none());
        assert!(matches!(game.view().state(), PlayState::Playing));

        // Failure positions: draws=MAX fails immediately; draws=MAX-2 fails on the third draw
        // after two staged draws already advanced the staged RNG (mid-draw failure). In both
        // cases the complete Game (including staged RNG/state/UI/pending/timers/pickups/cooldown)
        // must be byte-equivalent and export-probe-equivalent after the error.
        for draws in [MAX_SAFE_INTEGER, MAX_SAFE_INTEGER - 2] {
            let mut failed = game.clone();
            failed
                .rng
                .set_stream_draws_for_test(StreamId::Gameplay, draws);
            let before_debug = format!("{:?}", failed);
            let before_snapshots = failed.view().rng_snapshots();
            let before_export_probe = format!("{:?}", failed.export_save());
            let expected_error = SimError::Rng(RngError::CounterOutOfBounds { stream: "gameplay" });
            for attempt in 0..2 {
                if attempt == 1 {
                    assert_eq!(format!("{:?}", failed), before_debug);
                }
                assert_eq!(failed.step_tick().unwrap_err(), expected_error);
                assert_eq!(format!("{:?}", failed), before_debug);
                assert_eq!(failed.view().rng_snapshots(), before_snapshots);
                assert_eq!(failed.view().tick(), tick(0));
                assert_eq!(
                    failed.view().ui_revision().get(),
                    initial_export.ui_revision()
                );
                assert_eq!(failed.view().pending_command_count(), 0);
                assert_eq!(failed.view().pending_timers(), 1);
                assert_eq!(failed.view().pending_pickups(), 1);
                assert_eq!(failed.view().hero().currency, 5);
                assert!(failed.view().hero().action.is_none());
                assert!(matches!(failed.view().state(), PlayState::Playing));
                assert_eq!(format!("{:?}", failed.export_save()), before_export_probe);
                assert_eq!(
                    failed.view().rng().snapshot(StreamId::Gameplay).draws,
                    draws
                );
            }
            // Host frame catch-up uses the same transaction boundary and resets the accumulator
            // when the required opening draw fails inside tick execution.
            let mut accumulator = HostFrameAccumulator::new();
            assert_eq!(
                failed
                    .advance_host_frame(&mut accumulator, 0.2)
                    .unwrap_err(),
                expected_error
            );
            assert_eq!(format!("{:?}", failed), before_debug);
            assert_eq!(accumulator.carry_seconds(), 0.0);
            assert!(!accumulator.interpolation().active);
            assert!(accumulator.interpolation().reset_this_frame);
        }

        // Ordinary allowed retry from MAX - 3: the three opening draws reach MAX, produce the
        // canonical offer and fire timers/pickups exactly once. The resulting boundary RNG
        // streams serialize/round-trip/validate, then reject a further draw unchanged.
        let mut allowed = game.clone();
        allowed
            .rng
            .set_stream_draws_for_test(StreamId::Gameplay, MAX_SAFE_INTEGER - 3);
        let TickOutcome::Stepped(report) = allowed.step_tick().unwrap() else {
            panic!("allowed MAX-3 opening draws must step");
        };
        assert_eq!(report.tick, tick(1));
        let PlayState::LevelUp(level) = &report.post_state else {
            panic!("opening tick must end in LevelUp");
        };
        assert_eq!(level.cards, SORCERESS_OPENING_HAND.to_vec());
        assert_eq!(allowed.view().gameplay_draws(), MAX_SAFE_INTEGER);
        assert_eq!(allowed.view().pending_timers(), 0);
        assert_eq!(allowed.view().pending_pickups(), 0);
        assert_eq!(allowed.view().hero().currency, 8);
        assert_eq!(allowed.view().hero().xp, 10);
        assert_eq!(allowed.view().hero().pending_level_ups, 1);
        assert_eq!(allowed.view().pending_command_count(), 0);
        assert_eq!(
            allowed.view().ui_revision(),
            UiRevision::new(initial_export.ui_revision() + 1).unwrap()
        );
        // The raw algorithm state matches an ordinary fresh 3-draw reference (no value drift).
        let mut reference = RngStreams::new(0x1234_5678).unwrap();
        for _ in 0..3 {
            let _ = reference.draw_gameplay().unwrap();
        }
        assert_eq!(
            allowed.view().rng().gameplay().state(),
            reference.gameplay().state()
        );
        assert_eq!(
            allowed.view().rng().gameplay().draw_count(),
            MAX_SAFE_INTEGER
        );
        // Boundary RNG streams JSON round-trip + validate + reject further draw unchanged.
        // (Game save lifecycle validation intentionally requires exact normal opening draw
        // counts 0/3, so injected near-boundary streams are proven at the RngStreams boundary
        // rather than weakening that exact lifecycle check.)
        let rng = allowed.view().rng().clone();
        let json = serde_json::to_string(&rng).unwrap();
        let mut restored: RngStreams = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, rng);
        assert_eq!(restored.validate_saved(), Ok(()));
        let before_draw = restored.snapshots();
        for _ in 0..2 {
            assert_eq!(
                restored.draw_gameplay(),
                Err(RngError::CounterOutOfBounds { stream: "gameplay" })
            );
            assert_eq!(restored.snapshots(), before_draw);
        }
    }
}
