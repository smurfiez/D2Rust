//! Composable authoritative Normal-mode combat world for the bounded opening slice.
//!
//! This module composes the already-evidenced sibling simulation modules into one ordered,
//! transactional encounter state that the integration parent can embed in the Normal-mode
//! controller **after** its hero command/movement phase. It is deliberately **not** a spawn
//! director and it is **not** full Act I: the only actors it accepts are explicitly declared
//! staged-fixture `fallen1`/`zombie1` spawns at caller-supplied bounded positions, derived from
//! the host-supplied validated encounter manifest. Full director selection, other roster rows,
//! champions/elites, scenery/props/chests/shrines, drops/equipment, full level-up upgrades and
//! hostile projectiles remain explicitly typed unsupported work outside this module.
//!
//! # Bounded scope and content bindings
//!
//! - Fresh, gearless Normal level-1 Sorceress, 0 run gold, 80 life = 160 half-points
//!   ([`HealthHalf`]); no equipment, summons, passives or movement-speed modifiers. Source
//!   `gainLevelLife` grants [`SORCERESS_LEVEL_LIFE_HALF`] (8 half = 4 whole life) to both
//!   current and maximum life for every level gained in the pickup phase (level 2 = 168/168
//!   half, level 3 = 176/176 half), preserving prior damage rather than healing to maximum.
//! - The constructor requires a [`NormalProfileIdentity`] that exactly equals the profile
//!   revalidated from the host-supplied verified base manifest (four-record Sorceress/Act I
//!   slice: 80 life, Str 10/Dex 25/Vit 10/Energy 35) and verified opening manifest (two-record
//!   Sorceress mana/opening-skills content: mana 35, ordinary cast cost 0, Fire Bolt 21 / Charged
//!   Bolt 5×11 / Ice Bolt 18 with pierce 1 and 36 000-unit chill). `SkillRules` and monster
//!   `MonsterDefinition`s are always derived from those manifests; nothing is fetched from disk
//!   during a tick, and no raw source bytes are required in a save payload.
//! - The encounter manifest is revalidated (`require_verified`) and its typed `fallen1`/`zombie1`
//!   rows are converted through [`MonsterDefinition::from_opening_row`]. The manifest's hero
//!   facts (base speed 150, body radius 12, pickup radius 70, mana display 35 with no cast spend,
//!   16 directions/east facing, exact XP thresholds 5 and 9) must agree with the implemented
//!   bounded slice.
//! - Initial skills are an explicit [`OpeningSkillSelection`] (`Empty` or one `OpeningSkill`,
//!   mapped one-to-one to canonical [`SkillKind`]); there is no `Default` and no implicit first
//!   card pick. A snapshot may restore `Empty` or one known opening skill only; multiple known
//!   skills require full upgrade progression and fail explicitly.
//! - All actors are marked as a staged fixture ([`NormalWorldScenarioKind::StagedFixture`]).
//! - Ordinary Sorceress casts spend 0 mana (the verified `regular_cast_mana_cost = 0`,
//!   `stays_full` rule); this world never mutates a mana pool.
//!
//! # Tick phase order (caller must run this after hero movement)
//!
//! [`NormalCombatWorld::step`] takes the caller's post-movement hero [`WorldPoint`], the
//! authoritative [`Tick`] label and the caller-owned [`RngStreams`]. It never advances
//! `HeroMovement`, never resets a controller tick and never consumes user commands/cards. One
//! step executes exactly these ordered phases, inside one clone-and-commit transaction:
//!
//! 1. **Monster actors** in stable ascending [`MonsterId`] order via
//!    [`crate::monster::tick_monsters`] against the canonical [`HeroTarget`] (hero position
//!    passed in, hero health from this world, radius 12). Events and aggregate `HeroHit` half
//!    damage are applied once to the world-owned hero [`HealthHalf`] (no rounding to whole life,
//!    no hero cold/status modifier is inferred). [`HealthHalf`] stores only nonnegative life, so
//!    the pre-damage current and monster half-damage total are also retained for the phase tail:
//!    source `player.life -= taken` is not clamped before pickups/XP, and overkill is kept as a
//!    signed phase-internal value until the pickup-phase level life has been added.
//! 2. **Acquisition and skills** via [`crate::skill_casts::step_skill_casts`] using the
//!    post-actor positions of live actors in stable actor order as targets (dead actors are not
//!    acquirable; equal squared distances retain the earlier actor ID). Cast origin is the
//!    passed hero point; aim is computed by the skill module at cast time (hero facing is not a
//!    cast gate).
//! 3. **Friendly projectiles** via [`crate::projectiles::step_projectiles`] in the same tick,
//!    including newly spawned projectiles, against post-actor positions. The accepted
//!    `step_projectiles` API steps a whole store at once, while pinned source `hitEnemy`
//!    (`effects.ts`) skips `e.dead` and applies `damageEnemy`/`kill` synchronously. This module
//!    therefore preserves source order without rewriting projectile rules: live projectiles are
//!    stepped one at a time in stable ascending projectile ID order by projecting each one
//!    through the accepted public `schema_version = 1` serialized store wire and calling the
//!    unchanged `step_projectiles` for that single projectile. The returned ordered
//!    [`DamageRecord`]s are applied immediately, and target liveness is updated before the next
//!    projectile in the same tick is stepped. A later spark whose source `hitEnemy` would see the
//!    target already dead therefore skips that body and stays in flight/continues its sweeps
//!    instead of consuming itself on a stale live flag; stable projectile IDs, RNG draw order,
//!    hit-ID sets, half-step remainders and expiry stay owned by the projectile module. Each
//!    ordered [`DamageRecord`] is routed back to the matching actor by its checked `MonsterId`
//!    ↔ `FoeId` identity and applied **exactly once** through
//!    [`MonsterActor::apply_ordinary_damage`]: the verified whole-life-unit skill amount is
//!    converted to half-points by an exact checked `× 2` (so Fire Bolt's 21 removes 42 half
//!    points: killing a 10-life Fallen outright and leaving a 38-life Zombie at 17 life / 34
//!    half). A hit on an already-dead actor is a no-op: it never kills or emits XP twice. Ice
//!    Bolt's [`crate::projectiles::ChillMetadata`] applies `apply_chill(36_000)` to the target
//!    actor once per ordered hit (dead actors ignore chill); it never invents a hero movement
//!    modifier.
//! 4. **Pickups and experience** through a single per-tick
//!    [`crate::pickups::ExperienceGemStore::begin_frame`] frame covering both the kill
//!    `PickupCommand::SpawnGem` commands from phase 3 and the phase-4 pickup step. The frame is
//!    created once per `Playing` tick, never per gem, and is dropped at tick end (or on error);
//!    restores always start a fresh frame exactly like the source `world.time` boundary.
//!    XP is only awarded by collection (`< 16` units), never directly on kill; magnet
//!    activation is strict `< 70` and persistent; IDs/positions/values/worth and the
//!    5-then-9 per-level curve are owned by the pickups module. XP beyond the verified
//!    level-3 total (14) fails with [`crate::pickups::PickupError::UnsupportedSubsequentCurve`]
//!    and rolls the entire world and RNG back. Immediately after that step, source
//!    `gainLevelLife` is applied once for every level actually gained (ordered `Levelled`
//!    events): maximum half life rises by [`SORCERESS_LEVEL_LIFE_HALF`] per level through
//!    checked integer arithmetic (level 1→2: 160→168, 2→3: 168→176). Because source
//!    `player.life -= taken` is not clamped before pickups/XP, the phase tail computes the
//!    signed pre-tail life `raw = health_before - monster_damage_total + gain_half` in `i64`
//!    and only then commits `current = max(raw, 0)` with `hero_died = raw <= 0`. Consequently a
//!    partially damaged hero keeps its damage (140/160 with no damage but one level becomes
//!    148/168, then 156/176), while overkill survives a level only if the signed remainder is
//!    positive: a 4-half hero struck for 9 half with one level gained ends at 3/168 half
//!    (source `2 - 4.5 + 4 = 1.5` whole) and is alive, a 1-half hero struck for 9 half with one
//!    level ends at 0/168 (`0.5 - 4.5 + 4 = 0`) and is dead, and with two levels it ends at
//!    8/176 (`0.5 - 4.5 + 8 = 4`) and is alive. Negative raw values exist only inside this
//!    phase and are never stored or serialized. The `Levelled` count, order and pending counts
//!    must match the reported new level; any mismatch, arithmetic overflow, inconsistent
//!    derived maximum or raw above the derived maximum fails with
//!    [`NormalWorldError::LevelLifeGain`] and rolls back the tick.
//!
//! The tick is one transaction: the complete world and the caller's [`RngStreams`] are cloned
//! and committed only after every phase succeeds. Any RNG boundary, geometry, content, snapshot,
//! level-life or XP error returns typed with both the world and RNG byte-for-byte unchanged. For
//! a hero reduced to zero or below after a phase-1 strike, the *current* tick still runs the
//! remaining ordered phases (no invented early abort) because source `Game` checks
//! `player.life <= 0` / calls `onLifeGone` only after pickups. A same-tick level gain rescues the
//! hero only when it leaves the signed value positive: for example 4 half − 9 half + 8 = 3 half
//! reports `hero_died = false` and may advance again, while 1 half − 9 half + 8 = 0 half reports
//! `hero_died = true`; every subsequent call is then blocked with
//! [`NormalWorldBlock::HeroDead`], performing no damage, mutation or RNG draw.
//!
//! # Caller contract
//!
//! - Call only while the controller play state is `Playing` and after hero movement; pass the
//!   updated hero point. Paused/level-up/dead ticks must not call `step` (and the world itself
//!   blocks once its hero health is zero).
//! - The world owns hero health ([`HealthHalf`], full = 160 half at level 1; maximum 168 at
//!   level 2 and 176 at level 3 after source level life). Do not apply `hero_damage_half` a
//!   second time and do not add level life separately: read
//!   [`NormalWorldStepOutcome::hero_health_after`] / [`NormalCombatWorld::hero_health`], which
//!   are post-pickup and include level life and the signed overkill clamp. `hero_damage_half`
//!   is only the analytic half-point amount removed by monster strikes this tick (clamped to
//!   the pre-strike current); it is not reconstructive hit points and never includes level
//!   life. The stored/serialized current is always nonnegative (`0..=max`); negative overkill
//!   exists only inside the tick's phase tail.
//! - Treat `monster_events`, `skill_phase`, `projectile_events`, `hits`, `pickup` and `blocked`
//!   as **ephemeral, read-only outputs** of this tick for presentation/UI/controller state
//!   decisions (death state, level-up offer scheduling). Do not re-apply their damage, gem
//!   spawns, XP or cooldowns.
//! - `pending_level_ups` (and [`NormalCombatWorld::experience`]) is surfaced for the parent's
//!   card-offer phase. The parent consumes one pending level through
//!   [`NormalCombatWorld::consume_pending_level_up_for_level_two_offer`] (atomic world-owned
//!   experience operation; no pending consume happens at pick) and applies only the bounded
//!   held Fire/Ice rank 1 -> 2 upgrade through
//!   [`NormalCombatWorld::apply_level_two_rank_upgrade`] (cooldown preserved exactly). Other
//!   cards, full level-3+ offers and meta-run progression remain explicit unsupported work
//!   ([`NormalWorldUnsupported::FullLevelUpUpgrades`]); the world never consumes pending on its
//!   own outside that single operation.
//! - On `Err(_)` nothing changed: surface the typed error and do not commit partial outcomes.
//! - Saving/restoration: snapshot with [`NormalCombatWorld::snapshot`] and restore with
//!   [`NormalCombatWorld::restore`] using the host-validated profile manifests. The snapshot's
//!   profile and encounter content hash are revalidated against those manifests and every
//!   actor's stored [`MonsterDefinition`] must equal the definition rederived from the verified
//!   encounter row, so mutated definitions/hashes/IDs cannot be substituted.
//!
//! # Projection
//!
//! [`NormalCombatWorld::view`] returns deterministic read-only projection inputs (actors with
//! id/kind/point/continuous facing/half life/max half life/mode/chill/alive; projectiles with
//! id/skill/point/direction/lifetime/hit state; gems with positions/value/worth/magnet; hero
//! half health and XP progress). Actor animation is derived from the actor mode and its verified
//! attack timing (`Attack` frame/event flag) or is a typed
//! [`NormalWorldActorAnimation::Unavailable`] in the plain Normal mode, where the source does
//! not distinguish idle/chase/stand; no 8-way cardinal or invented clip is fabricated.
//!
//! # Snapshot schema
//!
//! [`NormalWorldSnapshot`] is a distinct `schema_version = 1` envelope with strict JSON
//! (`deny_unknown_fields`), integer-only numbers and full invariants: profile identity,
//! nested `SkillCastState` schema version 2 (explicit bounded ranks `{0,1,2}` with the legacy
//! `known` mirror; legacy schema-1 skill records migrate deterministically `known -> rank 1`),
//! encounter content hash, staged scenario marker, hero half health (maximum bound to profile
//! life, level and [`SORCERESS_LEVEL_LIFE_HALF`]; current preserved from damage history), full [`SkillCastState`]
//! (known mask, cooldowns), full mid-flight [`ProjectileStore`] (positions, directions,
//! remainders, timers, life, per-skill hit sets/remaining hits, chill/jitter), [`ExperienceGemStore`]
//! (next id, IDs, positions, value/worth, magnet flags), [`ExperienceProgress`] (level, cumulative
//! total, pending level-ups) and every [`MonsterActor`] (definition, position, facing, half
//! health, mode including `Attack { attack, event_fired }`, action clock, cooldown, chill) in
//! strictly ascending unique identity order. RNG streams are owned by the parent controller and
//! are intentionally not duplicated in this envelope.
//!
//! Unknown fields, floats/negative integers where unsigned, duplicate/unsorted actor IDs,
//! out-of-range clocks/cooldowns/chill, invalid skill masks, schema mismatches and content-hash
//! or profile changes all fail explicitly rather than silently defaulting. In addition,
//! [`NormalCombatWorld::restore`] binds every restored field to the verified content rather
//! than accepting generic "any positive value": in-flight projectiles must match their verified
//! selected opening skill and that rule (element, damage, speed, radius, lifetime consumption,
//! chill, jitter, pierce/hit-strike total and age-cross-validated timer cadence) and name only
//! present authoritative actors in their hit history; skill state must be zero-or-one selected
//! opening skill with reachable cooldown values derived from the verified recharge and tick
//! decrement and zero cooldowns on unselected skills; actor attack-rest cooldown, Ice chill only
//! with Ice Bolt selected, and attack clocks must be reachable values under the verified
//! timing/slow rules. A rejection returns a typed error and never clamps, wraps or rewrites the
//! snapshot.

use std::collections::BTreeSet;
use std::fmt;

use d2s_content::encounter::{
    ENCOUNTER_RECORD_ID, ENCOUNTER_RECORD_TYPE, EncounterSliceManifest, UnsupportedMechanism,
};
use d2s_content::types::Sha256Hex;
use d2s_content::{ContentError, ContentManifest};
use d2s_model::geometry::{GeometryError, Turn, UnitVector, WorldCoord, WorldPoint};
use serde::de::value::StrDeserializer;
use serde::de::{
    self, EnumAccess, Error as DeError, MapAccess, SeqAccess, Unexpected, VariantAccess, Visitor,
};
use serde::{Deserialize, Deserializer, Serialize};

use crate::cooldown::MIN_COOLDOWN_UNITS;
use crate::game::NormalProfileIdentity;
use crate::ids::{FoeId, TIME_UNITS_PER_SECOND, TIME_UNITS_PER_TICK, Tick};
use crate::monster::{
    ATTACK_REST_UNITS, AttackMode, HealthHalf, HeroTarget, ICE_BOLT_CHILL_UNITS, KillNotice,
    MonsterActor, MonsterDefinition, MonsterError, MonsterId, MonsterKind, MonsterMode,
    MonsterTickEvent, tick_monsters,
};
use crate::movement::{HERO_SPEED_UNITS_PER_SECOND, MotionEligibility};
use crate::normal_offers::NormalOfferError;
use crate::opening::OpeningSkill;
use crate::pickups::{
    ExperienceGemStore, ExperienceProgress, GemId, HERO_PICKUP_RADIUS_UNITS, MAX_SUPPORTED_LEVEL,
    PickupError, PickupFrame, PickupStepResult, XP_FOR_LEVEL_1, XP_FOR_LEVEL_2,
};
use crate::projectiles::{
    DamageRecord, JitterSpec, PROJECTILE_SCHEMA_VERSION, Projectile, ProjectileError,
    ProjectileEvent, ProjectileId, ProjectileStepResult, ProjectileStore, ProjectileUpdateContext,
    step_projectiles,
};
use crate::rng::{RngError, RngStreams};
use crate::skill_casts::{
    Element, PipelinePhase, SkillCastError, SkillCastState, SkillKind, SkillPhaseResult, SkillRank,
    SkillRules, TargetActor, step_skill_casts,
};

/// Schema version of the strict [`NormalWorldSnapshot`] envelope.
///
/// The envelope fields are unchanged from version 1; the nested `SkillCastState` record carries
/// its own schema version 2 (bounded ranks), so legacy snapshots with skill schema 1 migrate
/// without reinterpreting or dropping the legacy `known` map.
pub const NORMAL_WORLD_SCHEMA_VERSION: u32 = 1;

/// Checked factor converting the verified whole-life-unit skill damage into the
/// half-point health unit used by [`crate::monster`] (`1 life = 2 half`). Fire Bolt's
/// 21 whole damage therefore removes at most 42 half points; no float or rounding enters.
pub const ORDINARY_DAMAGE_TO_HALF_FACTOR: u32 = 2;

/// Sorceress life gained per level in half-point life units, added to both current and maximum
/// life once per level gained (pinned build `20261224.1`, commit `b9cdbd537`).
///
/// Source evidence (read-only, never executed): `life.ts` `CHARSTATS.sorceress.lifePerLevel = 8`
/// fourths... more precisely `lifePerLevel(cls) = CHARSTATS[cls].lifePerLevel / 4 * LIFE_SCALE`
/// with `LIFE_SCALE = 2`, i.e. `8 / 4 * 2 = 4` whole survivor life units per level;
/// `gainLevelLife(player, levels = 1)` does `player.maxLife += life; player.life += life` with
/// `life = lifePerLevel(player.cls) * levels`. In the fresh gearless scope `player.lifePercent`
/// is absent so no `keepGearLife` share applies. `Game.gainXp` invokes `gainLevelLife(player)`
/// once for each level callback from `experience.ts gainExperience`, inside the tick's pickup
/// phase. One whole life unit is two half points, so the exact per-level gain is
/// `4 * 2 = 8` half points: level 1 is `80/80` (`160/160` half), level 2 `84/84` (`168/168`),
/// level 3 `88/88` (`176/176`). No rounding, float, gear or Vitality share participates.
pub const SORCERESS_LEVEL_LIFE_HALF: u32 = 8;

/// Bounded Normal mechanisms that stay explicitly unsupported by this composed world.
///
/// They are never filled with guessed defaults; the parent controller and later modules own
/// them. [`NormalCombatWorld::unsupported_mechanisms`] exposes the static list for
/// projection/UI honesty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalWorldUnsupported {
    /// Full spawn director, wave/area selection and its RNG sequence.
    SpawnDirector,
    /// Roster rows beyond `fallen1`/`zombie1`, champions, uniques, bosses and elites.
    OtherRosterChampionsAndElites,
    /// Scenery, props, walls, chests and shrines.
    PropsSceneryAndChests,
    /// Monster/potion/gold/item drops and equipment.
    DropsAndItems,
    /// Hostile monster projectiles.
    HostileProjectiles,
    /// Level-3+ card pools, other card effect applications, full skill trees and meta-run
    /// progression (only the bounded held Fire/Ice level-2 rank upgrade is supported).
    FullLevelUpUpgrades,
    /// Movement-speed or other status modifiers (including any hero cold modifier).
    MovementSpeedModifiers,
    /// Semantic hero/monster animation clips and frames beyond raw actor mode/timing.
    AnimationProfile,
    /// Non-opening/other class/act actions and menus.
    OtherActions,
}

impl NormalWorldUnsupported {
    /// The complete explicit unsupported list of this bounded composition.
    pub const ALL: [Self; 9] = [
        Self::SpawnDirector,
        Self::OtherRosterChampionsAndElites,
        Self::PropsSceneryAndChests,
        Self::DropsAndItems,
        Self::HostileProjectiles,
        Self::FullLevelUpUpgrades,
        Self::MovementSpeedModifiers,
        Self::AnimationProfile,
        Self::OtherActions,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::SpawnDirector => "spawn_director",
            Self::OtherRosterChampionsAndElites => "other_roster_champions_elites",
            Self::PropsSceneryAndChests => "props_scenery_chests",
            Self::DropsAndItems => "drops_items",
            Self::HostileProjectiles => "hostile_projectiles",
            Self::FullLevelUpUpgrades => "full_level_up_upgrades",
            Self::MovementSpeedModifiers => "movement_speed_modifiers",
            Self::AnimationProfile => "animation_profile",
            Self::OtherActions => "other_actions",
        }
    }
}

/// Explicit staged-scenario marker. This bounded world is only a declared staged fixture; it is
/// never a claim of the full Blood Moor director or area population.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NormalWorldScenarioKind {
    /// Caller-declared staged fixture spawns only (no director).
    StagedFixture,
}

/// Explicit initial opening-skill selection. There is deliberately no `Default`: the caller
/// either keeps the first pick empty or chooses one of the three opening skills, mapped
/// one-to-one to canonical [`SkillKind`] without reinterpretation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpeningSkillSelection {
    /// The opening card has not been picked yet: no skill is known.
    Empty,
    /// The opening hand's chosen card: only that one opening skill is known at level 1.
    Opening(OpeningSkill),
}

impl OpeningSkillSelection {
    /// The selected opening skill, if any.
    pub const fn selected(self) -> Option<OpeningSkill> {
        match self {
            Self::Empty => None,
            Self::Opening(skill) => Some(skill),
        }
    }

    /// Canonical skill kind for the selected opening skill (`None` for `Empty`).
    pub const fn canonical_kind(self) -> Option<SkillKind> {
        match self {
            Self::Empty => None,
            Self::Opening(skill) => Some(skill_kind_for_opening(skill)),
        }
    }

    /// Build the matching fresh [`SkillCastState`] (ready cooldowns, exactly the selected skill
    /// known or none).
    pub fn initial_skill_state(self) -> SkillCastState {
        let mut known = [false; 3];
        if let Some(kind) = self.canonical_kind() {
            known[kind.index()] = true;
        }
        SkillCastState::new(known)
    }
}

/// Explicit mapping from the opening hand's [`OpeningSkill`] to the canonical [`SkillKind`].
pub const fn skill_kind_for_opening(skill: OpeningSkill) -> SkillKind {
    match skill {
        OpeningSkill::FireBolt => SkillKind::FireBolt,
        OpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
        OpeningSkill::IceBolt => SkillKind::IceBolt,
    }
}

/// One explicitly declared staged-fixture spawn request. Positions are bounded
/// [`WorldPoint`]s, facing is a continuous [`UnitVector`] and the kind is limited to the two
/// validated Normal opening rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedSpawnRequest {
    pub id: MonsterId,
    pub kind: MonsterKind,
    pub position: WorldPoint,
    pub facing: UnitVector,
}

impl StagedSpawnRequest {
    pub const fn new(
        id: MonsterId,
        kind: MonsterKind,
        position: WorldPoint,
        facing: UnitVector,
    ) -> Self {
        Self {
            id,
            kind,
            position,
            facing,
        }
    }
}

/// Typed failures for construction, stepping, snapshots and content-bound restoration. Every
/// error leaves the world and RNG untouched (clone-and-commit transactions).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalWorldError {
    /// Verified content could not be imported/validated.
    Content(ContentError),
    /// Skill rules/cast/state failure.
    SkillCast(SkillCastError),
    /// Monster definition/actor/tick failure.
    Monster(MonsterError),
    /// Projectile phase failure.
    Projectile(ProjectileError),
    /// Pickup/XP/gem failure (including the explicit unsupported XP curve beyond level 3).
    Pickup(PickupError),
    /// Owned-geometry failure.
    Geometry(GeometryError),
    /// Named RNG stream failure (e.g. the safe-integer draw counter cap).
    Rng(RngError),
    /// Two spawn requests declared the same stable actor identity.
    DuplicateActorId(MonsterId),
    /// A projectile damage record named a target id absent from the actor set.
    UnknownHitTarget(FoeId),
    /// Skill damage conversion overflowed half-point units.
    DamageOverflow,
    /// Source per-level hero life gain (`gainLevelLife`) could not be applied coherently or
    /// overflowed checked half-point arithmetic. The whole world and RNG remain unchanged.
    LevelLifeGain { detail: String },
    /// The supplied [`NormalProfileIdentity`] is not the profile revalidated from the manifests.
    ProfileMismatch { detail: String },
    /// Snapshot content hash / actor definition does not match the verified manifests.
    ContentBindingMismatch { detail: String },
    /// Snapshot structural/validation failure.
    InvalidSnapshot { detail: String },
    /// An explicitly unsupported bounded mechanism was requested or persisted.
    Unsupported {
        mechanism: NormalWorldUnsupported,
        detail: String,
    },
    /// Bounded Normal upgrade-offer authority failure (hand/epoch/card application).
    Offer(NormalOfferError),
}

impl fmt::Display for NormalWorldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Content(error) => write!(f, "normal world content error: {error}"),
            Self::SkillCast(error) => write!(f, "normal world skill cast error: {error}"),
            Self::Monster(error) => write!(f, "normal world monster error: {error}"),
            Self::Projectile(error) => write!(f, "normal world projectile error: {error}"),
            Self::Pickup(error) => write!(f, "normal world pickup error: {error}"),
            Self::Geometry(error) => write!(f, "normal world geometry error: {error}"),
            Self::Rng(error) => write!(f, "normal world RNG error: {error}"),
            Self::DuplicateActorId(id) => {
                write!(f, "normal world duplicate actor id {}", id.get())
            }
            Self::UnknownHitTarget(target) => {
                write!(f, "normal world hit target {} has no actor", target.get())
            }
            Self::DamageOverflow => f.write_str("normal world skill damage conversion overflowed"),
            Self::LevelLifeGain { detail } => {
                write!(f, "normal world level life gain error: {detail}")
            }
            Self::ProfileMismatch { detail } => {
                write!(
                    f,
                    "normal world profile does not match verified manifests: {detail}"
                )
            }
            Self::ContentBindingMismatch { detail } => {
                write!(f, "normal world content binding mismatch: {detail}")
            }
            Self::InvalidSnapshot { detail } => {
                write!(f, "normal world invalid snapshot: {detail}")
            }
            Self::Unsupported { mechanism, detail } => {
                write!(
                    f,
                    "normal world unsupported mechanism {}: {detail}",
                    mechanism.code()
                )
            }
            Self::Offer(error) => write!(f, "normal offer error: {error}"),
        }
    }
}

impl std::error::Error for NormalWorldError {}

impl From<ContentError> for NormalWorldError {
    fn from(error: ContentError) -> Self {
        Self::Content(error)
    }
}

impl From<SkillCastError> for NormalWorldError {
    fn from(error: SkillCastError) -> Self {
        Self::SkillCast(error)
    }
}

impl From<MonsterError> for NormalWorldError {
    fn from(error: MonsterError) -> Self {
        Self::Monster(error)
    }
}

impl From<ProjectileError> for NormalWorldError {
    fn from(error: ProjectileError) -> Self {
        Self::Projectile(error)
    }
}

impl From<NormalOfferError> for NormalWorldError {
    fn from(error: NormalOfferError) -> Self {
        NormalWorldError::Offer(error)
    }
}

impl From<PickupError> for NormalWorldError {
    fn from(error: PickupError) -> Self {
        Self::Pickup(error)
    }
}

impl From<GeometryError> for NormalWorldError {
    fn from(error: GeometryError) -> Self {
        Self::Geometry(error)
    }
}

impl From<RngError> for NormalWorldError {
    fn from(error: RngError) -> Self {
        Self::Rng(error)
    }
}

/// Why a [`NormalCombatWorld::step`] call made no advance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalWorldBlock {
    /// The world-owned hero health reached zero; no damage, mutation or RNG occurs.
    HeroDead,
}

/// One ordered projectile-impact outcome with the damage applied exactly once to its actor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldHitOutcome {
    /// Projectile module damage record (projectile/target/skill/element/amount/chill/position).
    pub damage: DamageRecord,
    /// Checked actor identity for `damage.target`.
    pub actor: MonsterId,
    /// Half-points actually removed from the actor by this record (clamped at zero).
    pub applied_half: u32,
    /// Whether this record killed the actor (false when it was already dead).
    pub killed: bool,
    /// Kill notice emitted once on the killing record.
    pub kill_notice: Option<KillNotice>,
    /// XP gem created in the tick's single pickup frame for the killing record.
    pub gem_spawned: Option<GemId>,
    /// Actor half health after applying this record (and before any later record).
    pub actor_health_after: HealthHalf,
}

/// Ephemeral ordered outcome of one authoritative [`NormalCombatWorld::step`] call.
///
/// All fields are read-only reports for this tick; the world has already applied the damage,
/// kills, gem spawns, collection, XP and cooldowns. The caller must not re-apply them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalWorldStepOutcome {
    /// Caller-provided tick label echoed in the skill/projectile events.
    pub tick: Tick,
    /// True when the tick advanced through all phases.
    pub advanced: bool,
    /// Set when the tick was blocked (`HeroDead`); all collections below are then empty/unchanged.
    pub blocked: Option<NormalWorldBlock>,
    /// Ordered monster actor events (including `HeroHit` raw half damage).
    pub monster_events: Vec<MonsterTickEvent>,
    /// Ordered skill casts and created projectiles for this tick.
    pub skill_phase: SkillPhaseResult,
    /// Ordered projectile events (jitter/motion/hit/expiry).
    pub projectile_events: Vec<ProjectileEvent>,
    /// Ordered hits applied to actors with kill/gem accounting.
    pub hits: Vec<NormalWorldHitOutcome>,
    /// Analytic half-points removed from the world-owned hero health this tick by monster
    /// strikes, as returned by the clamped removal (`min(pre_strike current, monster damage)`).
    /// It is not reconstructive hit points: per-level life gain never alters this value and the
    /// unreported overkill remainder is only used internally to decide post-pickup life.
    pub hero_damage_half: u32,
    /// World-owned hero health after this tick's phases: maximum half health including source
    /// per-level life gain, and current half health equal to the nonnegative clamp of the signed
    /// source tail `pre_strike_current - monster_damage_total + level_life_gain` (post-pickup).
    pub hero_health_after: HealthHalf,
    /// True only when the post-pickup signed life after this tick's pickup/level-life phase is
    /// `<= 0` (source `onLifeGone` runs after pickups). A lethal monster strike that is rescued
    /// by enough same-tick level life reports `false`; overkill whose signed remainder stays
    /// `<= 0` reports `true` even if a level was gained.
    pub hero_died: bool,
    /// Pickup phase result (collected gems, XP, progress, per-level callbacks).
    pub pickup: PickupStepResult,
    /// Pending level-ups after this tick (surfaced for the parent's card-offer phase).
    pub pending_level_ups: u32,
}

impl NormalWorldStepOutcome {
    /// Whether the hero is dead after this call (newly dead or already blocked).
    pub const fn hero_is_dead(&self) -> bool {
        !self.hero_health_after.is_alive()
    }
}

/// Authoritative bounded Normal combat world composition.
///
/// See the module documentation for the phase order, caller contract and snapshot schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalCombatWorld {
    profile: NormalProfileIdentity,
    encounter_content_hash: String,
    scenario: NormalWorldScenarioKind,
    hero_health: HealthHalf,
    skills: SkillCastState,
    rules: SkillRules,
    projectiles: ProjectileStore,
    gems: ExperienceGemStore,
    experience: ExperienceProgress,
    /// Always sorted by strictly ascending [`MonsterId`]; duplicates are rejected.
    actors: Vec<MonsterActor>,
}

/// Verified, manifest-derived monster definitions and encounter-slice bindings.
struct VerifiedEncounter {
    fallen1: MonsterDefinition,
    zombie1: MonsterDefinition,
}

impl VerifiedEncounter {
    fn definition(&self, kind: MonsterKind) -> &MonsterDefinition {
        match kind {
            MonsterKind::Fallen1 => &self.fallen1,
            MonsterKind::Zombie1 => &self.zombie1,
        }
    }
}

fn verify_encounter(
    manifest: &EncounterSliceManifest,
    profile: &NormalProfileIdentity,
) -> Result<VerifiedEncounter, NormalWorldError> {
    manifest.require_verified()?;
    let record = manifest.record(ENCOUNTER_RECORD_ID)?;
    if record.record_type() != ENCOUNTER_RECORD_TYPE {
        return Err(NormalWorldError::ContentBindingMismatch {
            detail: format!(
                "encounter record type {} is not {ENCOUNTER_RECORD_TYPE}",
                record.record_type()
            ),
        });
    }
    let data = record.data();
    if data.unsupported != UnsupportedMechanism::ALL.to_vec() {
        return Err(NormalWorldError::ContentBindingMismatch {
            detail: "encounter manifest must keep the explicit unsupported mechanism list"
                .to_owned(),
        });
    }
    let hero = &data.hero;
    let expected_xp = [(1_u32, XP_FOR_LEVEL_1), (2_u32, XP_FOR_LEVEL_2)];
    let actual_xp: Vec<(u32, u64)> = hero
        .xp_thresholds
        .iter()
        .map(|threshold| (threshold.level, threshold.xp_to_next))
        .collect();
    if hero.facing_directions != 16
        || hero.initial_facing != [1, 0]
        || hero.base_speed != HERO_SPEED_UNITS_PER_SECOND as u32
        || hero.body_radius != crate::monster::HERO_TARGET_RADIUS_UNITS
        || hero.pickup_radius != HERO_PICKUP_RADIUS_UNITS as u32
        || hero.mana_display_baseline != profile.max_mana
        || hero.mana_cast_spend
        || actual_xp != expected_xp
    {
        return Err(NormalWorldError::ContentBindingMismatch {
            detail: "encounter hero facts do not match the bounded Normal Sorceress slice"
                .to_owned(),
        });
    }
    let find_row = |key: &str| {
        data.monsters
            .iter()
            .find(|row| row.logical_key == key)
            .ok_or_else(|| NormalWorldError::ContentBindingMismatch {
                detail: format!("encounter manifest has no {key} Normal row"),
            })
    };
    let fallen1 = MonsterDefinition::from_opening_row(find_row("fallen1")?)?;
    if fallen1.kind() != MonsterKind::Fallen1 {
        return Err(NormalWorldError::ContentBindingMismatch {
            detail: "fallen1 row did not derive the Fallen1 definition".to_owned(),
        });
    }
    let zombie1 = MonsterDefinition::from_opening_row(find_row("zombie1")?)?;
    if zombie1.kind() != MonsterKind::Zombie1 {
        return Err(NormalWorldError::ContentBindingMismatch {
            detail: "zombie1 row did not derive the Zombie1 definition".to_owned(),
        });
    }
    Ok(VerifiedEncounter { fallen1, zombie1 })
}

/// Checked exact conversion of verified whole-life-unit ordinary skill damage to half-points.
fn ordinary_damage_half(amount: u32) -> Result<u32, NormalWorldError> {
    amount
        .checked_mul(ORDINARY_DAMAGE_TO_HALF_FACTOR)
        .ok_or(NormalWorldError::DamageOverflow)
}

/// One read-only actor projection input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldActorView {
    pub id: MonsterId,
    pub kind: MonsterKind,
    pub position: WorldPoint,
    pub facing: UnitVector,
    pub health_half: u32,
    pub max_health_half: u32,
    pub mode: MonsterMode,
    pub action_clock_units: i64,
    pub cooldown_units: i64,
    pub chilled_for_units: i64,
    pub alive: bool,
    /// Mode/timing-derived animation semantic or typed unavailable (never a fake cardinal).
    pub animation: NormalWorldActorAnimation,
}

/// Actor animation semantic derived only from the authoritative monster mode and its verified
/// attack timing, or explicitly unavailable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalWorldActorAnimation {
    /// Active attack animation with its verified timing frame and event flag.
    Attack {
        attack: AttackMode,
        frame: u32,
        frames_per_direction: u32,
        event_fired: bool,
    },
    /// The authoritative mode does not define a semantic animation (typed unavailable).
    Unavailable {
        reason: NormalWorldAnimationUnavailable,
    },
}

/// Why an actor's semantic animation projection is typed unavailable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalWorldAnimationUnavailable {
    /// Source `MonsterMode::Normal` covers idle/chase/stand and does not distinguish them.
    NormalModeDoesNotDistinguishIdleWalkOrStand,
}

/// One read-only projectile projection input (mid-flight state preserved).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldProjectileView {
    pub id: ProjectileId,
    pub skill: SkillKind,
    pub element: Element,
    pub position: WorldPoint,
    pub direction: Turn,
    pub speed_units_per_second: u32,
    pub damage: u32,
    pub radius: WorldCoord,
    pub life_units: i64,
    pub timer_units: i64,
    pub hits_remaining: u32,
    pub hit_ids: Vec<FoeId>,
    pub chill_units: i64,
    pub residual_x: u16,
    pub residual_y: u16,
}

/// One read-only XP gem projection input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldGemView {
    pub id: GemId,
    pub position: WorldPoint,
    pub value_xp: u64,
    pub worth_xp: u64,
    pub magnet: bool,
}

/// One read-only opening-skill cooldown projection input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldSkillView {
    pub kind: SkillKind,
    pub known: bool,
    pub cooldown_remaining_units: i64,
}

/// Deterministic read-only projection input snapshot for the composed world.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldView {
    pub hero_health_half: u32,
    pub hero_max_health_half: u32,
    pub level: u32,
    pub total_xp: u64,
    pub xp_into_level: u64,
    pub pending_level_ups: u32,
    pub actors: Vec<NormalWorldActorView>,
    pub projectiles: Vec<NormalWorldProjectileView>,
    pub gems: Vec<NormalWorldGemView>,
    pub skills: Vec<NormalWorldSkillView>,
}

fn attack_frame(
    clock_units: i64,
    frames_per_direction: u32,
    fps_numerator: i64,
    fps_denominator: u64,
) -> u32 {
    if clock_units <= 0 || frames_per_direction == 0 {
        return 0;
    }
    let numerator = i128::from(clock_units) * i128::from(fps_numerator);
    let denominator = i128::from(TIME_UNITS_PER_SECOND) * i128::from(fps_denominator);
    if denominator <= 0 || numerator <= 0 {
        return 0;
    }
    let frame = numerator / denominator;
    let last = i128::from(frames_per_direction) - 1;
    frame.clamp(0, last) as u32
}

fn actor_animation(actor: &MonsterActor) -> NormalWorldActorAnimation {
    match actor.mode() {
        MonsterMode::Normal => NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand,
        },
        MonsterMode::Attack {
            attack,
            event_fired,
        } => {
            let timing = actor.definition().attack_timing(attack);
            NormalWorldActorAnimation::Attack {
                attack,
                frame: attack_frame(
                    actor.action_clock_units(),
                    timing.frames_per_direction(),
                    timing.fps_numerator(),
                    timing.fps_denominator(),
                ),
                frames_per_direction: timing.frames_per_direction(),
                event_fired,
            }
        }
    }
}

impl NormalCombatWorld {
    /// Construct a bounded staged-fixture combat world from host-supplied verified content.
    ///
    /// - `profile` must equal `NormalProfileIdentity::from_content(base_manifest, opening_manifest)`.
    /// - `base_manifest` is the verified four-record Sorceress/Act I slice.
    /// - `opening_manifest` is the verified two-record opening mana/skill content; skills are
    ///   derived from it through [`SkillRules::from_manifest`].
    /// - `encounter_manifest` is the verified Normal opening encounter slice; its `fallen1` and
    ///   `zombie1` rows derive the only accepted [`MonsterDefinition`]s.
    /// - `selection` explicitly chooses no skill or one opening card.
    /// - `spawns` are explicit staged-fixture spawn requests (unique IDs, bounded positions).
    ///
    /// No files are read here or on any tick; the host passes the manifests from memory.
    pub fn new(
        profile: &NormalProfileIdentity,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
        selection: OpeningSkillSelection,
        spawns: &[StagedSpawnRequest],
    ) -> Result<Self, NormalWorldError> {
        let expected_profile =
            NormalProfileIdentity::from_content(base_manifest, opening_manifest)?;
        if expected_profile != *profile {
            return Err(NormalWorldError::ProfileMismatch {
                detail: "provided profile differs from the verified base/opening manifests"
                    .to_owned(),
            });
        }
        let rules = SkillRules::from_manifest(opening_manifest)?;
        let bindings = verify_encounter(encounter_manifest, profile)?;
        let hero_health = HealthHalf::full_life_units(profile.max_life)?;
        let mut seen = BTreeSet::new();
        let mut actors = Vec::with_capacity(spawns.len());
        for request in spawns {
            if !seen.insert(request.id.get()) {
                return Err(NormalWorldError::DuplicateActorId(request.id));
            }
            let definition = bindings.definition(request.kind).clone();
            let actor =
                MonsterActor::spawn(request.id, definition, request.position, request.facing)?;
            actors.push(actor);
        }
        actors.sort_by_key(|actor| actor.identity().get());
        Ok(Self {
            profile: profile.clone(),
            encounter_content_hash: encounter_manifest.content_hash().as_str().to_owned(),
            scenario: NormalWorldScenarioKind::StagedFixture,
            hero_health,
            skills: selection.initial_skill_state(),
            rules,
            projectiles: ProjectileStore::new(),
            gems: ExperienceGemStore::new(),
            experience: ExperienceProgress::new(),
            actors,
        })
    }

    /// Restore a validated snapshot against host-supplied verified manifests.
    ///
    /// Revalidates the complete profile from `base_manifest`/`opening_manifest`, re-verifies the
    /// encounter manifest, checks the snapshot's encounter content hash equals that manifest's
    /// hash and checks every actor's stored definition equals the definition rederived from the
    /// manifest row. `SkillRules` are rederived from the verified opening manifest and every
    /// manifest-bound reachable-state invariant is checked before returning a world:
    ///
    /// - in-flight projectiles must belong to the snapshot's single selected opening skill,
    ///   match their verified skill rule's element, damage, speed, radius, lifetime, chill,
    ///   jitter and pierce/hit-strike total, have reachable life/time consumption with the
    ///   timer cross-derived from the same consumed age and per-skill reset cadence (not an
    ///   independent residue), and name only present authoritative actors in their hit history;
    /// - skill state must be exactly no selected opening skill (all cooldowns zero) or one
    ///   selected opening skill whose cooldown is a reachable `gcd(verified_recharge,
    ///   TIME_UNITS_PER_TICK)` multiple within `[MIN_COOLDOWN_UNITS, verified_recharge]`, with
    ///   every unselected cooldown exactly zero;
    /// - actor cooldowns are reachable `ATTACK_REST_UNITS`/per-tick decrement values, actor chill
    ///   is the verified `ICE_BOLT_CHILL_UNITS` value drained per tick and is zero unless Ice
    ///   Bolt is the selected skill, and attack clocks are multiples of the selected-skill
    ///   reachable tick increment below their completion timing with zero cooldown while
    ///   attacking;
    /// - hero maximum half health must equal
    ///   `profile.max_life * 2 + SORCERESS_LEVEL_LIFE_HALF * (experience.level() - 1)` for a
    ///   validated level in `1..=3` (160 / 168 / 176 half for a fresh Sorceress at levels
    ///   1 / 2 / 3), while current half health may be any value `0..=max` (damage history is
    ///   preserved, never reconstructed from the level or clamped to maximum).
    ///
    /// No supplied state or stream is mutated on failure; every rejection is typed and the
    /// snapshot bytes are never clamped or rewritten.
    pub fn restore(
        snapshot: NormalWorldSnapshot,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
    ) -> Result<Self, NormalWorldError> {
        snapshot.validate_structure()?;
        let expected_profile =
            NormalProfileIdentity::from_content(base_manifest, opening_manifest)?;
        if snapshot.profile != expected_profile {
            return Err(NormalWorldError::ProfileMismatch {
                detail: "snapshot profile differs from the verified base/opening manifests"
                    .to_owned(),
            });
        }
        let rules = SkillRules::from_manifest(opening_manifest)?;
        let bindings = verify_encounter(encounter_manifest, &snapshot.profile)?;
        let expected_hash = encounter_manifest.content_hash().as_str();
        if snapshot.encounter_content_hash != expected_hash {
            return Err(NormalWorldError::ContentBindingMismatch {
                detail: format!(
                    "snapshot encounter content hash {} differs from verified manifest {expected_hash}",
                    snapshot.encounter_content_hash
                ),
            });
        }
        for actor in &snapshot.actors {
            let expected = bindings.definition(actor.definition().kind());
            if actor.definition() != expected {
                return Err(NormalWorldError::ContentBindingMismatch {
                    detail: format!(
                        "actor {} stored definition does not match the verified {} row",
                        actor.identity().get(),
                        actor.definition().kind().content_id()
                    ),
                });
            }
        }
        validate_skill_state_reachable(&snapshot.skills, &rules)?;
        validate_projectiles_bound_to_rules(
            &snapshot.projectiles,
            &rules,
            &snapshot.skills,
            &snapshot.actors,
        )?;
        validate_actor_clocks_reachable(&snapshot.actors, &rules, &snapshot.skills)?;
        Ok(Self {
            profile: snapshot.profile,
            encounter_content_hash: snapshot.encounter_content_hash,
            scenario: snapshot.scenario,
            hero_health: snapshot.hero_health,
            skills: snapshot.skills,
            rules,
            projectiles: snapshot.projectiles,
            gems: snapshot.gems,
            experience: snapshot.experience,
            actors: snapshot.actors,
        })
    }

    /// Snapshot the complete authoritative bounded world for saving/continuation.
    pub fn snapshot(&self) -> NormalWorldSnapshot {
        NormalWorldSnapshot {
            schema_version: NORMAL_WORLD_SCHEMA_VERSION,
            scenario: self.scenario,
            profile: self.profile.clone(),
            encounter_content_hash: self.encounter_content_hash.clone(),
            hero_health: self.hero_health,
            skills: self.skills.clone(),
            projectiles: self.projectiles.clone(),
            gems: self.gems.clone(),
            experience: self.experience,
            actors: self.actors.clone(),
        }
    }

    /// Verified profile identity bound to this world.
    pub fn profile(&self) -> &NormalProfileIdentity {
        &self.profile
    }

    /// Verified encounter manifest content hash bound to this world.
    pub fn encounter_content_hash(&self) -> &str {
        &self.encounter_content_hash
    }

    /// Always [`NormalWorldScenarioKind::StagedFixture`] for this bounded world.
    pub const fn scenario(&self) -> NormalWorldScenarioKind {
        self.scenario
    }

    /// Whether this world is the explicitly declared staged fixture (always true here).
    pub const fn is_staged_fixture(&self) -> bool {
        true
    }

    /// The static list of mechanisms this bounded composition does not implement.
    pub const fn unsupported_mechanisms() -> &'static [NormalWorldUnsupported] {
        &NormalWorldUnsupported::ALL
    }

    /// World-owned authoritative hero health in half-points (full = 160).
    pub const fn hero_health(&self) -> HealthHalf {
        self.hero_health
    }

    /// Whether the world-owned hero health reached zero.
    pub const fn is_hero_dead(&self) -> bool {
        !self.hero_health.is_alive()
    }

    /// Ordered actors in strictly ascending stable identity order.
    pub fn actors(&self) -> &[MonsterActor] {
        &self.actors
    }

    /// Look up one actor by stable identity.
    pub fn actor(&self, id: MonsterId) -> Option<&MonsterActor> {
        self.actors
            .binary_search_by_key(&id.get(), |actor| actor.identity().get())
            .ok()
            .map(|index| &self.actors[index])
    }

    /// Opening-skill known/cooldown state.
    pub const fn skills(&self) -> &SkillCastState {
        &self.skills
    }

    /// Verified opening skill rules derived from the opening manifest.
    pub const fn rules(&self) -> &SkillRules {
        &self.rules
    }

    /// Live mid-flight projectile store.
    pub const fn projectiles(&self) -> &ProjectileStore {
        &self.projectiles
    }

    /// XP gem floor in stable ascending ID order.
    pub const fn gems(&self) -> &ExperienceGemStore {
        &self.gems
    }

    /// Bounded experience progress (level, cumulative total, pending level-ups).
    pub const fn experience(&self) -> ExperienceProgress {
        self.experience
    }

    /// Current hero level (`1..=3` in this bounded curve).
    pub const fn level(&self) -> u32 {
        self.experience.level()
    }

    /// Cumulative collected XP (`0..=14` in this bounded curve).
    pub const fn total_xp(&self) -> u64 {
        self.experience.total_xp()
    }

    /// XP accumulated into the current level.
    pub const fn xp_into_level(&self) -> u64 {
        self.experience.xp_into_level()
    }

    /// Pending level-ups surfaced for the parent's card-offer phase.
    pub const fn pending_level_ups(&self) -> u32 {
        self.experience.pending_level_ups()
    }

    /// Resolve the single held opening-skill opener eligible for the bounded level-2 card pool.
    ///
    /// Exactly one opening skill must be known and it must be at bounded rank 1. A held rank-2
    /// skill means the next pending level would require the unsupported level-3 card pool; that
    /// case is a typed `HeldSkillRankUnsupported` error (the parent freezes it as the explicit
    /// unsupported non-opening offer without consuming pending). No skill or several skills are
    /// typed errors, never a guessed default.
    pub fn held_level_two_offer_opener(&self) -> Result<OpeningSkill, NormalOfferError> {
        let mut held = None;
        let mut known_count = 0_usize;
        for kind in SkillKind::ALL {
            if !self.skills.is_known(kind) {
                continue;
            }
            known_count += 1;
            held = Some(kind);
        }
        if known_count == 0 {
            return Err(NormalOfferError::NoHeldOpeningSkill);
        }
        if known_count > 1 {
            return Err(NormalOfferError::MultipleHeldOpeningSkills);
        }
        let kind = held.expect("one known skill exists");
        let rank =
            self.skills
                .rank_of_skill(kind)
                .ok_or(NormalOfferError::HeldSkillRankUnsupported {
                    skill: match kind {
                        SkillKind::FireBolt => OpeningSkill::FireBolt,
                        SkillKind::ChargedBolt => OpeningSkill::ChargedBolt,
                        SkillKind::IceBolt => OpeningSkill::IceBolt,
                    },
                    rank: 0,
                })?;
        let opening = match kind {
            SkillKind::FireBolt => OpeningSkill::FireBolt,
            SkillKind::ChargedBolt => OpeningSkill::ChargedBolt,
            SkillKind::IceBolt => OpeningSkill::IceBolt,
        };
        if rank != SkillRank::LEVEL_ONE {
            return Err(NormalOfferError::HeldSkillRankUnsupported {
                skill: opening,
                rank: rank.get(),
            });
        }
        Ok(opening)
    }

    /// Single atomic world/experience operation for the bounded Normal level-2 offer: validate
    /// the living world and its rank-1 held opening skill, then consume exactly one pending
    /// level-up owned by the world's [`ExperienceProgress`] and return the held opener.
    ///
    /// Any failure (dead hero, no/multiple held skills, rank != 1, no pending level) leaves the
    /// world, pending count, hero health, skills and cooldowns byte-for-byte unchanged.
    pub fn consume_pending_level_up_for_level_two_offer(
        &mut self,
    ) -> Result<OpeningSkill, NormalWorldError> {
        if !self.hero_health.is_alive() {
            return Err(NormalWorldError::Offer(NormalOfferError::HeroDead));
        }
        let opener = self.held_level_two_offer_opener()?;
        self.experience.consume_pending_level_up()?;
        Ok(opener)
    }

    /// Apply the single supported upgrade card effect: held Fire Bolt or Ice Bolt moves from
    /// bounded rank 1 to rank 2. The existing cooldown value is preserved exactly (source
    /// `applyChoice` preserves it), and no other world field (health, experience level/pending,
    /// actors, projectiles, gems, positions) is mutated. Charged Bolt rank 2 is explicitly
    /// unsupported (seventh-root recharge has no exact integer time-unit value).
    pub fn apply_level_two_rank_upgrade(
        &mut self,
        skill: SkillKind,
    ) -> Result<SkillRank, NormalWorldError> {
        if !self.hero_health.is_alive() {
            return Err(NormalWorldError::Offer(NormalOfferError::HeroDead));
        }
        let rank = self.skills.upgrade_level_one_to_two(skill)?;
        Ok(rank)
    }

    /// Deterministic read-only projection input snapshot.
    pub fn view(&self) -> NormalWorldView {
        NormalWorldView {
            hero_health_half: self.hero_health.current(),
            hero_max_health_half: self.hero_health.max(),
            level: self.experience.level(),
            total_xp: self.experience.total_xp(),
            xp_into_level: self.experience.xp_into_level(),
            pending_level_ups: self.experience.pending_level_ups(),
            actors: self
                .actors
                .iter()
                .map(|actor| NormalWorldActorView {
                    id: actor.identity(),
                    kind: actor.definition().kind(),
                    position: actor.position(),
                    facing: actor.facing(),
                    health_half: actor.health().current(),
                    max_health_half: actor.health().max(),
                    mode: actor.mode(),
                    action_clock_units: actor.action_clock_units(),
                    cooldown_units: actor.cooldown_units(),
                    chilled_for_units: actor.chilled_for_units(),
                    alive: actor.health().is_alive(),
                    animation: actor_animation(actor),
                })
                .collect(),
            projectiles: self
                .projectiles
                .projectiles()
                .iter()
                .map(|projectile| NormalWorldProjectileView {
                    id: projectile.id(),
                    skill: projectile.skill(),
                    element: projectile.element(),
                    position: projectile.position(),
                    direction: projectile.direction(),
                    speed_units_per_second: projectile.speed_units_per_second(),
                    damage: projectile.damage(),
                    radius: projectile.radius(),
                    life_units: projectile.life_units(),
                    timer_units: projectile.timer_units(),
                    hits_remaining: projectile.hits_remaining(),
                    hit_ids: projectile.hit_ids().to_vec(),
                    chill_units: projectile.chill_units(),
                    residual_x: projectile.residual_x(),
                    residual_y: projectile.residual_y(),
                })
                .collect(),
            gems: self
                .gems
                .iter()
                .map(|gem| NormalWorldGemView {
                    id: gem.id(),
                    position: gem.position(),
                    value_xp: gem.value_xp(),
                    worth_xp: gem.worth_xp(),
                    magnet: gem.is_magnet(),
                })
                .collect(),
            skills: SkillKind::ALL
                .iter()
                .map(|kind| NormalWorldSkillView {
                    kind: *kind,
                    known: self.skills.is_known(*kind),
                    cooldown_remaining_units: self.skills.cooldown(*kind).remaining_units(),
                })
                .collect(),
        }
    }

    fn blocked_outcome(&self, tick: Tick) -> NormalWorldStepOutcome {
        NormalWorldStepOutcome {
            tick,
            advanced: false,
            blocked: Some(NormalWorldBlock::HeroDead),
            monster_events: Vec::new(),
            skill_phase: SkillPhaseResult {
                phase: PipelinePhase::Skills,
                casts: Vec::new(),
                created: Vec::new(),
            },
            projectile_events: Vec::new(),
            hits: Vec::new(),
            hero_damage_half: 0,
            hero_health_after: self.hero_health,
            hero_died: false,
            pickup: PickupStepResult {
                advanced: false,
                blocked: None,
                collected_gems: Vec::new(),
                collected_xp: 0,
                progress: self.experience,
                levelled: Vec::new(),
            },
            pending_level_ups: self.experience.pending_level_ups(),
        }
    }

    /// Advance one authoritative combat tick after the caller's hero movement phase.
    ///
    /// `tick` is the caller's authoritative tick label (used for projectile event correlation);
    /// `hero_position` is the post-movement hero point; `rng` is the caller-owned named stream
    /// set (only the `gameplay` stream is consumed by actor/skill/projectile rules).
    ///
    /// The complete world and RNG are staged on clones and committed only if every phase
    /// succeeds. When the world-owned hero health is already zero, the call returns a blocked
    /// outcome with no damage, mutation or RNG draw.
    pub fn step(
        &mut self,
        tick: Tick,
        hero_position: WorldPoint,
        rng: &mut RngStreams,
    ) -> Result<NormalWorldStepOutcome, NormalWorldError> {
        if !self.hero_health.is_alive() {
            return Ok(self.blocked_outcome(tick));
        }
        let mut staged = self.clone();
        let mut staged_rng = rng.clone();
        let outcome = staged.step_inner(tick, hero_position, &mut staged_rng)?;
        *self = staged;
        *rng = staged_rng;
        Ok(outcome)
    }

    fn step_inner(
        &mut self,
        tick: Tick,
        hero_position: WorldPoint,
        rng: &mut RngStreams,
    ) -> Result<NormalWorldStepOutcome, NormalWorldError> {
        let Self {
            profile,
            encounter_content_hash: _,
            scenario: _,
            hero_health,
            skills,
            rules,
            projectiles,
            gems,
            experience,
            actors,
        } = self;

        // One pickup frame per `Playing` tick covers kill gem spawns in phase 3 and the phase-4
        // pickup step; it is never recreated per gem and is dropped at function exit.
        let mut frame = gems.begin_frame(hero_position);

        // Phase 1: ordered monster actors against the post-movement hero position and world-owned
        // hero health.
        let hero_target = HeroTarget::new(hero_position, *hero_health);
        let monster_result = tick_monsters(actors, &hero_target, rng, MotionEligibility::Allowed)?;
        if !monster_result.advanced() {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: "monster phase unexpectedly blocked for a living allowed hero".to_owned(),
            });
        }
        let monster_events = monster_result.events().to_vec();
        let monster_damage_total = monster_result.hero_damage_total_half()?;
        // Source `player.life -= taken` does not clamp before pickups/XP. HealthHalf stores
        // only nonnegative life, so keep the pre-damage value and monster half-damage total to
        // reconstruct the signed phase-internal pre-tail life after level life is known.
        let health_before = hero_health.current();
        let hero_damage_half = hero_health.apply_damage(monster_damage_total);

        // Post-actor positions with stable ascending actor order and live flags. `MonsterId` and
        // `FoeId` share the same `u32` namespace; the conversion is lossless and every hit target
        // is checked back against a present actor below.
        let targets: Vec<TargetActor> = actors
            .iter()
            .map(|actor| {
                let mut target = TargetActor::new(
                    FoeId::new(actor.identity().get()),
                    actor.position(),
                    actor.definition().radius(),
                );
                target.alive = actor.is_targetable();
                target
            })
            .collect();

        // Phase 2: opening skills at the post-movement hero point against post-actor positions.
        let skill_phase =
            step_skill_casts(rules, skills, projectiles, rng, hero_position, &targets)?;

        // Phase 3: friendly projectiles created above plus existing mid-flight projectiles,
        // stepped one projectile at a time in stable ID order through the unchanged
        // `step_projectiles` API so each projectile's ordered hits update actor liveness before
        // the next projectile collides (source synchronous `hitEnemy`/`killed.dead` ordering).
        let mut targets = targets;
        let projectile_result = step_projectiles_synchronized(
            projectiles,
            rng,
            tick,
            &mut targets,
            actors,
            &mut frame,
        )?;

        // Phase 4: single pickup/XP step on the same per-tick frame, then source
        // `gainLevelLife` once for every level actually gained by that pickup step.
        let level_before = experience.level();
        let pending_before = experience.pending_level_ups();
        let pickup = frame.step(experience, MotionEligibility::Allowed)?;
        drop(frame);
        // Source `Game` checks `player.life <= 0` / calls `onLifeGone` only after pickups; the
        // signed tail decides both the committed nonnegative current and the death flag.
        let hero_died = apply_level_life_gain(
            hero_health,
            profile.max_life,
            health_before,
            monster_damage_total,
            level_before,
            pending_before,
            &pickup,
        )?;

        Ok(NormalWorldStepOutcome {
            tick,
            advanced: true,
            blocked: None,
            monster_events,
            skill_phase,
            projectile_events: projectile_result.events,
            hits: projectile_result.hits,
            hero_damage_half,
            hero_health_after: *hero_health,
            hero_died,
            pickup,
            pending_level_ups: experience.pending_level_ups(),
        })
    }
}

/// Result of the synchronized projectile phase: ordered events and ordered hit outcomes.
struct SynchronizedProjectileStep {
    events: Vec<ProjectileEvent>,
    hits: Vec<NormalWorldHitOutcome>,
}

/// Step every live projectile in stable ascending ID order, applying each projectile's ordered
/// hit records to actors and updating target liveness before the next projectile is stepped.
///
/// `step_projectiles` owns all projectile rules but operates on a whole store with a static
/// target slice. To keep source synchronous `hitEnemy` (`e.dead` skip + immediate
/// `damageEnemy`/`kill`) ordering without reimplementing projectile behavior, each original live
/// projectile is projected alone into a single-projectile store through the accepted public
/// `schema_version = 1` serialized wire and stepped with the unchanged `step_projectiles`. The
/// remaining live store is rebuilt with the original monotonic `next_id` and the updated
/// projectile states. Stable IDs, RNG draws, hit-ID sets, motion remainders and expiry are all
/// preserved by the projectile module itself.
fn step_projectiles_synchronized(
    projectiles: &mut ProjectileStore,
    rng: &mut RngStreams,
    tick: Tick,
    targets: &mut [TargetActor],
    actors: &mut [MonsterActor],
    frame: &mut PickupFrame<'_>,
) -> Result<SynchronizedProjectileStep, NormalWorldError> {
    projectiles.validate_snapshot()?;
    let next_id = projectiles.next_id();
    let originals: Vec<Projectile> = projectiles.projectiles().to_vec();
    let mut events = Vec::new();
    let mut hits = Vec::new();
    let mut survivors: Vec<Projectile> = Vec::with_capacity(originals.len());

    for original in &originals {
        let single_wire = single_projectile_store_wire(original, next_id)?;
        let mut single = projectile_store_from_wire(&single_wire)?;
        let ProjectileStepResult {
            events: step_events,
            alive: step_alive,
            hits: step_hits,
            ..
        } = step_projectiles(
            &mut single,
            rng,
            ProjectileUpdateContext {
                tick,
                targets: &*targets,
            },
        )?;
        events.extend(step_events);
        survivors.extend(step_alive);

        for record in &step_hits {
            let actor_id = MonsterId::new(record.target.get());
            let index = actors
                .binary_search_by_key(&record.target.get(), |actor| actor.identity().get())
                .map_err(|_| NormalWorldError::UnknownHitTarget(record.target))?;
            if actors[index].identity() != actor_id {
                return Err(NormalWorldError::UnknownHitTarget(record.target));
            }
            let damage_half = ordinary_damage_half(record.damage.amount())?;
            let damage_outcome = actors[index].apply_ordinary_damage(damage_half)?;
            let mut gem_spawned = None;
            if damage_outcome.killed {
                if damage_outcome.kill_notice.is_none() {
                    return Err(NormalWorldError::InvalidSnapshot {
                        detail: "killed actor is missing its kill notice".to_owned(),
                    });
                }
                let command =
                    damage_outcome
                        .pickup
                        .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                            detail: "killed actor is missing its gem pickup command".to_owned(),
                        })?;
                gem_spawned = Some(frame.spawn_from_pickup_command(command)?);
            }
            if let Some(chill) = &record.chill
                && !chill.target_cold_immune
            {
                actors[index].apply_chill(chill.duration_units)?;
            }
            // Source `kill` marks the actor dead immediately; update the collision liveness
            // snapshot before the next projectile in this tick is stepped.
            targets[index].alive = actors[index].is_targetable();
            hits.push(NormalWorldHitOutcome {
                damage: record.clone(),
                actor: actor_id,
                applied_half: damage_outcome.applied_half,
                killed: damage_outcome.killed,
                kill_notice: damage_outcome.kill_notice,
                gem_spawned,
                actor_health_after: actors[index].health(),
            });
        }
    }

    let combined_wire = projectile_store_wire(&survivors, next_id)?;
    *projectiles = projectile_store_from_wire(&combined_wire)?;
    Ok(SynchronizedProjectileStep { events, hits })
}

/// In-memory projection of the accepted public projectile-store wire schema (`schema_version = 1`)
/// used only to isolate one projectile for source-ordered stepping. Values are built from public
/// getters; construction from wire goes through the projectile module's own validated
/// `Deserialize`, so all per-skill/ID/motion invariants are revalidated by that module.
#[derive(Debug)]
enum ProjectileWireValue {
    Null,
    Int(i64),
    Str(&'static str),
    Seq(Vec<ProjectileWireValue>),
    Map(Vec<(&'static str, ProjectileWireValue)>),
}

type WireError = de::value::Error;

fn wire_u64(value: u64, field: &'static str) -> Result<ProjectileWireValue, NormalWorldError> {
    i64::try_from(value)
        .map(ProjectileWireValue::Int)
        .map_err(|_| NormalWorldError::InvalidSnapshot {
            detail: format!("projectile wire field {field} does not fit the bounded integer wire"),
        })
}

fn wire_u32(value: u32) -> ProjectileWireValue {
    ProjectileWireValue::Int(i64::from(value))
}

fn wire_i64(value: i64) -> ProjectileWireValue {
    ProjectileWireValue::Int(value)
}

fn skill_wire_name(kind: SkillKind) -> &'static str {
    match kind {
        SkillKind::FireBolt => "FireBolt",
        SkillKind::ChargedBolt => "ChargedBolt",
        SkillKind::IceBolt => "IceBolt",
    }
}

fn element_wire_name(element: Element) -> &'static str {
    match element {
        Element::Fire => "Fire",
        Element::Lightning => "Lightning",
        Element::Cold => "Cold",
    }
}

fn projectile_wire_value(projectile: &Projectile) -> Result<ProjectileWireValue, NormalWorldError> {
    let position = projectile.position();
    let jitter = match projectile.jitter() {
        None => ProjectileWireValue::Null,
        Some(jitter) => ProjectileWireValue::Map(vec![
            ("draws_per_tick", wire_u32(jitter.draws_per_tick)),
            ("timer_reset_units", wire_i64(jitter.timer_reset_units)),
            ("veer_half_turn", wire_u32(jitter.veer_half_turn)),
        ]),
    };
    let hit_ids = projectile
        .hit_ids()
        .iter()
        .map(|id| ProjectileWireValue::Int(i64::from(id.get())))
        .collect();
    Ok(ProjectileWireValue::Map(vec![
        ("id", wire_u64(projectile.id().get(), "id")?),
        (
            "skill",
            ProjectileWireValue::Str(skill_wire_name(projectile.skill())),
        ),
        (
            "element",
            ProjectileWireValue::Str(element_wire_name(projectile.element())),
        ),
        (
            "position",
            ProjectileWireValue::Map(vec![
                ("x", wire_i64(i64::from(position.x.raw()))),
                ("y", wire_i64(i64::from(position.y.raw()))),
            ]),
        ),
        (
            "direction",
            wire_u32(u32::from(projectile.direction().raw())),
        ),
        (
            "speed_units_per_second",
            wire_u32(projectile.speed_units_per_second()),
        ),
        ("damage", wire_u32(projectile.damage())),
        ("radius", wire_i64(i64::from(projectile.radius().raw()))),
        ("life_units", wire_i64(projectile.life_units())),
        ("timer_units", wire_i64(projectile.timer_units())),
        ("hits_remaining", wire_u32(projectile.hits_remaining())),
        ("chill_units", wire_i64(projectile.chill_units())),
        ("hit_ids", ProjectileWireValue::Seq(hit_ids)),
        ("residual_x", wire_u32(u32::from(projectile.residual_x()))),
        ("residual_y", wire_u32(u32::from(projectile.residual_y()))),
        ("jitter", jitter),
    ]))
}

fn single_projectile_store_wire(
    projectile: &Projectile,
    next_id: u64,
) -> Result<ProjectileWireValue, NormalWorldError> {
    Ok(ProjectileWireValue::Map(vec![
        ("schema_version", wire_u32(PROJECTILE_SCHEMA_VERSION)),
        ("next_id", wire_u64(next_id, "next_id")?),
        (
            "projectiles",
            ProjectileWireValue::Seq(vec![projectile_wire_value(projectile)?]),
        ),
    ]))
}

fn projectile_store_wire(
    projectiles: &[Projectile],
    next_id: u64,
) -> Result<ProjectileWireValue, NormalWorldError> {
    let mut values = Vec::with_capacity(projectiles.len());
    for projectile in projectiles {
        values.push(projectile_wire_value(projectile)?);
    }
    Ok(ProjectileWireValue::Map(vec![
        ("schema_version", wire_u32(PROJECTILE_SCHEMA_VERSION)),
        ("next_id", wire_u64(next_id, "next_id")?),
        ("projectiles", ProjectileWireValue::Seq(values)),
    ]))
}

fn projectile_store_from_wire(
    value: &ProjectileWireValue,
) -> Result<ProjectileStore, NormalWorldError> {
    ProjectileStore::deserialize(ProjectileWireDeserializer { value }).map_err(|error| {
        NormalWorldError::Projectile(ProjectileError::InvalidSnapshot(format!(
            "public projectile-store wire projection rejected: {error}"
        )))
    })
}

struct ProjectileWireDeserializer<'a> {
    value: &'a ProjectileWireValue,
}

impl<'de> Deserializer<'de> for ProjectileWireDeserializer<'_> {
    type Error = WireError;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            ProjectileWireValue::Null => visitor.visit_unit(),
            ProjectileWireValue::Int(value) => visitor.visit_i64(*value),
            ProjectileWireValue::Str(value) => visitor.visit_str(value),
            ProjectileWireValue::Seq(items) => {
                visitor.visit_seq(ProjectileWireSeqAccess { iter: items.iter() })
            }
            ProjectileWireValue::Map(entries) => visitor.visit_map(ProjectileWireMapAccess {
                entries,
                index: 0,
                pending: None,
            }),
        }
    }

    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            ProjectileWireValue::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_enum<V>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            ProjectileWireValue::Str(variant) => {
                visitor.visit_enum(ProjectileWireEnumAccess { variant })
            }
            _ => Err(<WireError as de::Error>::invalid_type(
                Unexpected::Other("non-string projectile wire enum value"),
                &"unit enum variant string",
            )),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        unit unit_struct newtype_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

struct ProjectileWireMapAccess<'a> {
    entries: &'a [(&'static str, ProjectileWireValue)],
    index: usize,
    pending: Option<usize>,
}

impl<'de> MapAccess<'de> for ProjectileWireMapAccess<'_> {
    type Error = WireError;

    fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
    where
        K: de::DeserializeSeed<'de>,
    {
        if self.index >= self.entries.len() {
            return Ok(None);
        }
        let index = self.index;
        self.index += 1;
        self.pending = Some(index);
        let key = self.entries[index].0;
        seed.deserialize(StrDeserializer::<WireError>::new(key))
            .map(Some)
    }

    fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
    where
        V: de::DeserializeSeed<'de>,
    {
        let index = self.pending.take().ok_or_else(|| {
            <WireError as de::Error>::custom("projectile wire map value requested before key")
        })?;
        let value = &self.entries[index].1;
        seed.deserialize(ProjectileWireDeserializer { value })
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.entries.len() - self.index)
    }
}

struct ProjectileWireSeqAccess<'a> {
    iter: std::slice::Iter<'a, ProjectileWireValue>,
}

impl<'de> SeqAccess<'de> for ProjectileWireSeqAccess<'_> {
    type Error = WireError;

    fn next_element_seed<T>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error>
    where
        T: de::DeserializeSeed<'de>,
    {
        self.iter
            .next()
            .map(|value| seed.deserialize(ProjectileWireDeserializer { value }))
            .transpose()
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct ProjectileWireEnumAccess {
    variant: &'static str,
}

impl<'de> EnumAccess<'de> for ProjectileWireEnumAccess {
    type Error = WireError;
    type Variant = ProjectileWireUnitVariant;

    fn variant_seed<V>(self, seed: V) -> Result<(V::Value, Self::Variant), Self::Error>
    where
        V: de::DeserializeSeed<'de>,
    {
        let variant = seed.deserialize(StrDeserializer::<WireError>::new(self.variant))?;
        Ok((variant, ProjectileWireUnitVariant))
    }
}

struct ProjectileWireUnitVariant;

impl<'de> VariantAccess<'de> for ProjectileWireUnitVariant {
    type Error = WireError;

    fn unit_variant(self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn newtype_variant_seed<T>(self, _seed: T) -> Result<T::Value, Self::Error>
    where
        T: de::DeserializeSeed<'de>,
    {
        Err(<WireError as de::Error>::invalid_type(
            Unexpected::UnitVariant,
            &"newtype variant",
        ))
    }

    fn tuple_variant<V>(self, _len: usize, _visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        Err(<WireError as de::Error>::invalid_type(
            Unexpected::UnitVariant,
            &"tuple variant",
        ))
    }

    fn struct_variant<V>(
        self,
        _fields: &'static [&'static str],
        _visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        Err(<WireError as de::Error>::invalid_type(
            Unexpected::UnitVariant,
            &"struct variant",
        ))
    }
}

fn gcd_nonnegative(mut left: i64, mut right: i64) -> i64 {
    left = left.abs();
    right = right.abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

/// Validate the restored skill known mask and cooldowns against the verified opening rules.
///
/// Reachable skill state in this bounded world:
/// - `Empty` selection: no skill known and every cooldown exactly zero.
/// - one selected opening skill: every unselected cooldown exactly zero, and the selected
///   cooldown is a reachable value of the deterministic per-tick decrement / successful-cast
///   recharge recurrence. With verified recharge `B > 0` and tick decrement `T`, that set is
///   exactly the multiples of `gcd(B, T)` in `[MIN_COOLDOWN_UNITS, B]` (initial `0`, positive
///   casts `B - k`, and negative miss carry down to the accepted `MIN_COOLDOWN_UNITS` floor).
fn validate_skill_state_reachable(
    skills: &SkillCastState,
    rules: &SkillRules,
) -> Result<(), NormalWorldError> {
    let known: Vec<SkillKind> = SkillKind::ALL
        .iter()
        .copied()
        .filter(|kind| skills.is_known(*kind))
        .collect();
    if known.len() > 1 {
        return Err(NormalWorldError::Unsupported {
            mechanism: NormalWorldUnsupported::FullLevelUpUpgrades,
            detail: format!(
                "snapshot declares {} known opening skills; only the empty opening state or one selected opening skill is within this bounded world",
                known.len()
            ),
        });
    }
    for kind in SkillKind::ALL {
        let cooldown = skills.cooldown(kind).remaining_units();
        if !skills.is_known(kind) {
            if cooldown != 0 {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "unselected skill {kind:?} has nonzero cooldown {cooldown}; unselected cooldowns must stay 0"
                    ),
                });
            }
            continue;
        }
        let Some(rank) = skills.rank_of_skill(kind) else {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!("selected skill {kind:?} has no bounded rank (expected 1 or 2)"),
            });
        };
        let base_recharge = rules.skill(kind).recharge_units();
        if base_recharge <= 0 {
            return Err(NormalWorldError::ContentBindingMismatch {
                detail: format!("verified {kind:?} recharge {base_recharge} must be positive"),
            });
        }
        let base_step = gcd_nonnegative(base_recharge, TIME_UNITS_PER_TICK);
        let rank_one_reachable = |value: i64| {
            value >= MIN_COOLDOWN_UNITS && value <= base_recharge && value % base_step == 0
        };
        let reachable = match rank.get() {
            1 => rank_one_reachable(cooldown),
            2 => {
                let rank_rule = rules
                    .rule_for_rank(kind, rank)
                    .map_err(NormalWorldError::SkillCast)?;
                let recharge = rank_rule.recharge_units();
                if recharge <= 0 {
                    return Err(NormalWorldError::ContentBindingMismatch {
                        detail: format!(
                            "verified rank-two {kind:?} recharge {recharge} must be positive"
                        ),
                    });
                }
                let step = gcd_nonnegative(recharge, TIME_UNITS_PER_TICK);
                let rank_two_reachable =
                    cooldown >= MIN_COOLDOWN_UNITS && cooldown <= recharge && cooldown % step == 0;
                // Source `applyChoice` preserves the held skill's existing cooldown, which may
                // be any rank-one-reachable value (including above the new shorter recharge);
                // subsequent ticks decrement it and future casts use the rank-two recharge.
                rank_two_reachable || rank_one_reachable(cooldown)
            }
            other => {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!("selected skill {kind:?} has unsupported bounded rank {other}"),
                });
            }
        };
        if !reachable {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "selected skill {kind:?} rank {} cooldown {cooldown} is not reachable from the verified level-one/level-two recharge and {TIME_UNITS_PER_TICK}-unit tick decrement",
                    rank.get()
                ),
            });
        }
    }
    Ok(())
}

/// Validate every in-flight projectile against the snapshot's selected opening skill, the
/// verified skill rule it was spawned from, its reachable post-spawn life/timer phase and the
/// snapshot's authoritative actor identities.
fn validate_projectiles_bound_to_rules(
    store: &ProjectileStore,
    rules: &SkillRules,
    skills: &SkillCastState,
    actors: &[MonsterActor],
) -> Result<(), NormalWorldError> {
    for projectile in store.projectiles() {
        let skill = projectile.skill();
        // The bounded world has no unlearn/selection change: only the snapshot's selected
        // opening skill may have live projectiles. Never accept a globally valid skill whose
        // mask is not selected here.
        if !skills.is_known(skill) {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "in-flight projectile {} has skill {skill:?}, which is not the selected opening skill of this snapshot",
                    projectile.id().get()
                ),
            });
        }
        let rule = rules.skill(skill);
        let binding_mismatch = |field: &str, found: String, expected: String| {
            NormalWorldError::ContentBindingMismatch {
                detail: format!(
                    "in-flight projectile {} ({skill:?}) {field} {found} differs from verified {expected}",
                    projectile.id().get()
                ),
            }
        };
        if projectile.element() != rule.element() {
            return Err(binding_mismatch(
                "element",
                format!("{:?}", projectile.element()),
                format!("{:?}", rule.element()),
            ));
        }
        let rank = skills
            .rank_of_skill(skill)
            .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "in-flight projectile {} has skill {skill:?}, which is not known at a bounded rank in this snapshot",
                    projectile.id().get()
                ),
            })?;
        let allowed_damage = match rank.get() {
            1 => vec![rule.damage()],
            2 => {
                let rank_rule = rules
                    .rule_for_rank(skill, rank)
                    .map_err(NormalWorldError::SkillCast)?;
                // Existing projectiles spawned before the between-tick rank upgrade keep their
                // spawn-time damage; new rank-two casts use the upgraded damage.
                vec![rule.damage(), rank_rule.damage()]
            }
            other => {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} has skill {skill:?} at unsupported bounded rank {other}",
                        projectile.id().get()
                    ),
                });
            }
        };
        if !allowed_damage.contains(&projectile.damage()) {
            return Err(binding_mismatch(
                "damage",
                projectile.damage().to_string(),
                format!("{allowed_damage:?}"),
            ));
        }
        if projectile.speed_units_per_second() != rule.speed_units_per_second() {
            return Err(binding_mismatch(
                "speed_units_per_second",
                projectile.speed_units_per_second().to_string(),
                rule.speed_units_per_second().to_string(),
            ));
        }
        if projectile.radius() != rule.radius() {
            return Err(binding_mismatch(
                "radius",
                projectile.radius().raw().to_string(),
                rule.radius().raw().to_string(),
            ));
        }
        if projectile.chill_units() != rule.chill_units().unwrap_or(0) {
            return Err(binding_mismatch(
                "chill_units",
                projectile.chill_units().to_string(),
                rule.chill_units().unwrap_or(0).to_string(),
            ));
        }
        let expected_jitter = if rule.flight_draws_per_live_spark() > 0 {
            Some(JitterSpec {
                draws_per_tick: rule.flight_draws_per_live_spark(),
                timer_reset_units: rule.jitter_timer_reset_units(),
                veer_half_turn: rule.veer_half_turn(),
            })
        } else {
            None
        };
        if projectile.jitter() != expected_jitter {
            return Err(binding_mismatch(
                "jitter",
                format!("{:?}", projectile.jitter()),
                format!("{expected_jitter:?}"),
            ));
        }
        let expected_strikes = rule.pierce_count().checked_add(1).ok_or_else(|| {
            NormalWorldError::InvalidSnapshot {
                detail: format!("verified {skill:?} strike count overflowed"),
            }
        })?;
        let history_len = u32::try_from(projectile.hit_ids().len()).map_err(|_| {
            NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "in-flight projectile {} hit history length overflowed",
                    projectile.id().get()
                ),
            }
        })?;
        if projectile.hits_remaining() == 0
            || projectile.hits_remaining() > expected_strikes
            || history_len.checked_add(projectile.hits_remaining()) != Some(expected_strikes)
        {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "in-flight projectile {} ({skill:?}) has hit history {history_len} and {} remaining strikes; verified skill total is {expected_strikes}",
                    projectile.id().get(),
                    projectile.hits_remaining()
                ),
            });
        }

        // Life/time consumption: a stored projectile has already survived the spawn tick's
        // projectile phase, so remaining life is `lifetime - k * tick` for an integer `k >= 1`.
        let lifetime = rule.lifetime_units();
        if lifetime <= 0 {
            return Err(NormalWorldError::ContentBindingMismatch {
                detail: format!("verified {skill:?} lifetime {lifetime} must be positive"),
            });
        }
        let life = projectile.life_units();
        if life <= 0 || life > lifetime {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "in-flight projectile {} ({skill:?}) remaining life {life} is outside (0, verified lifetime {lifetime}]",
                    projectile.id().get()
                ),
            });
        }
        let elapsed =
            lifetime
                .checked_sub(life)
                .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) consumed lifetime overflowed",
                        projectile.id().get()
                    ),
                })?;
        if elapsed < TIME_UNITS_PER_TICK || elapsed % TIME_UNITS_PER_TICK != 0 {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "in-flight projectile {} ({skill:?}) remaining life {life} is not a reachable post-tick lifetime {lifetime} - k*{TIME_UNITS_PER_TICK} (k >= 1)",
                    projectile.id().get()
                ),
            });
        }
        let ticks_elapsed = elapsed / TIME_UNITS_PER_TICK;
        let timer = projectile.timer_units();
        if let Some(jitter) = expected_jitter {
            // `process_projectile` decrements the timer every tick and, only after that
            // decrement reaches `<= 0`, draws jitter and resets the timer to exactly `reset`
            // (discarding tick overshoot). From the spawn value `0`, a live projectile that has
            // consumed `k >= 1` ticks therefore has timer
            // `reset - (((k - 1) mod ceil(reset / tick)) * tick)`, derived pointwise from the
            // same lifetime/age consumption rather than validated as an independent residue.
            let reset = jitter.timer_reset_units;
            if reset <= 0 {
                return Err(NormalWorldError::ContentBindingMismatch {
                    detail: format!("verified {skill:?} jitter reset {reset} must be positive"),
                });
            }
            let increment = TIME_UNITS_PER_TICK - 1;
            let cycle_ticks = reset
                .checked_add(increment)
                .and_then(|value| value.checked_div(TIME_UNITS_PER_TICK))
                .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) jitter cadence overflowed",
                        projectile.id().get()
                    ),
                })?;
            if cycle_ticks <= 0 {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) jitter cadence is not positive",
                        projectile.id().get()
                    ),
                });
            }
            let age_phase = ticks_elapsed
                .checked_sub(1)
                .and_then(|value| value.checked_rem(cycle_ticks))
                .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) jitter age phase overflowed",
                        projectile.id().get()
                    ),
                })?;
            let expected_timer = age_phase
                .checked_mul(TIME_UNITS_PER_TICK)
                .and_then(|offset| reset.checked_sub(offset))
                .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) expected jitter timer overflowed",
                        projectile.id().get()
                    ),
                })?;
            if timer != expected_timer {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) timer {timer} does not match consumed lifetime {elapsed} ({ticks_elapsed} elapsed ticks) and verified jitter reset {reset} (expected timer {expected_timer})",
                        projectile.id().get()
                    ),
                });
            }
        } else {
            let expected_timer =
                elapsed
                    .checked_neg()
                    .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                        detail: format!(
                            "in-flight projectile {} ({skill:?}) expected timer overflowed",
                            projectile.id().get()
                        ),
                    })?;
            if timer != expected_timer {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) timer {timer} does not match its consumed lifetime {elapsed} (expected -elapsed {expected_timer})",
                        projectile.id().get()
                    ),
                });
            }
        }

        // Every already-hit identity must be an existing authoritative actor in this snapshot.
        for hit_id in projectile.hit_ids() {
            let present = actors
                .binary_search_by_key(&hit_id.get(), |actor| actor.identity().get())
                .is_ok();
            if !present {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "in-flight projectile {} ({skill:?}) already-hit target {} has no authoritative actor in this snapshot",
                        projectile.id().get(),
                        hit_id.get()
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Validate actor cooldown/chill/attack-clock reachability for the verified opening rows and the
/// snapshot's selected opening skill. Only a selected Ice Bolt can ever chill an actor, so a
/// snapshot without Ice Bolt selected can never contain a chilled actor or a cold-slowed attack
/// clock increment.
fn validate_actor_clocks_reachable(
    actors: &[MonsterActor],
    rules: &SkillRules,
    skills: &SkillCastState,
) -> Result<(), NormalWorldError> {
    let max_chill = rules
        .skill(SkillKind::IceBolt)
        .chill_units()
        .filter(|units| *units == ICE_BOLT_CHILL_UNITS)
        .ok_or_else(|| NormalWorldError::ContentBindingMismatch {
            detail: format!(
                "verified Ice Bolt chill must be the contracted {ICE_BOLT_CHILL_UNITS} units"
            ),
        })?;
    let ice_selected = skills.is_known(SkillKind::IceBolt);
    for actor in actors {
        let cooldown = actor.cooldown_units();
        if !(0..=ATTACK_REST_UNITS).contains(&cooldown) || cooldown % TIME_UNITS_PER_TICK != 0 {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "actor {} cooldown {cooldown} is not a reachable attack-rest value (multiple of {TIME_UNITS_PER_TICK} in [0, {ATTACK_REST_UNITS}])",
                    actor.identity().get()
                ),
            });
        }
        let chilled = actor.chilled_for_units();
        if chilled != 0 && !ice_selected {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "actor {} has chill {chilled} but Ice Bolt is not the selected opening skill of this snapshot",
                    actor.identity().get()
                ),
            });
        }
        if !(0..=max_chill).contains(&chilled) || chilled % TIME_UNITS_PER_TICK != 0 {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "actor {} chill {chilled} is not a reachable Ice Bolt chill value (multiple of {TIME_UNITS_PER_TICK} in [0, {max_chill}])",
                    actor.identity().get()
                ),
            });
        }
        if let MonsterMode::Attack { .. } = actor.mode() {
            if cooldown != 0 {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "attacking actor {} must have cooldown 0, found {cooldown}",
                        actor.identity().get()
                    ),
                });
            }
            let clock_step = if ice_selected {
                let unchilled_step = TIME_UNITS_PER_TICK;
                let cold_effect = actor.definition().cold_effect_percent();
                let chilled_step = if cold_effect < 0 {
                    i64::from(100 + cold_effect) * (TIME_UNITS_PER_TICK / 100)
                } else {
                    TIME_UNITS_PER_TICK
                };
                gcd_nonnegative(unchilled_step, chilled_step)
            } else {
                TIME_UNITS_PER_TICK
            };
            let clock = actor.action_clock_units();
            if clock % clock_step != 0 {
                return Err(NormalWorldError::InvalidSnapshot {
                    detail: format!(
                        "attacking actor {} action clock {clock} is not a multiple of its reachable tick increment {clock_step}",
                        actor.identity().get()
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Expected world-owned hero maximum half health for a bounded experience level:
/// `profile.max_life * 2 + SORCERESS_LEVEL_LIFE_HALF * (level - 1)` with checked arithmetic.
///
/// Only the verified level range `1..=MAX_SUPPORTED_LEVEL` (1..=3) is accepted; every step is
/// checked so a forged/overflowing level or profile value fails typed and never wraps.
fn hero_max_half_for_level(profile_max_life: u32, level: u32) -> Result<u32, NormalWorldError> {
    if !(1..=MAX_SUPPORTED_LEVEL).contains(&level) {
        return Err(NormalWorldError::InvalidSnapshot {
            detail: format!(
                "hero level {level} is outside the verified bounded range 1..={MAX_SUPPORTED_LEVEL}"
            ),
        });
    }
    let base =
        profile_max_life
            .checked_mul(2)
            .ok_or_else(|| NormalWorldError::InvalidSnapshot {
                detail: "hero base maximum half health overflowed".to_owned(),
            })?;
    let gains = level - 1;
    let level_life = SORCERESS_LEVEL_LIFE_HALF
        .checked_mul(gains)
        .ok_or_else(|| NormalWorldError::InvalidSnapshot {
            detail: "hero per-level life gain overflowed".to_owned(),
        })?;
    base.checked_add(level_life)
        .ok_or_else(|| NormalWorldError::InvalidSnapshot {
            detail: "hero maximum half health with level life overflowed".to_owned(),
        })
}

/// Apply the source per-level life gain and signed phase tail to the world-owned hero health
/// after the pickup phase produced its ordered [`crate::pickups::Levelled`] events.
///
/// Source `gainLevelLife` runs once inside `Game.gainXp`'s per-level callback and adds
/// `SORCERESS_LEVEL_LIFE_HALF` to maximum life. Source damage (`player.life -= taken`) is not
/// clamped before pickups, so the pickup-tail life is the signed value
/// `health_before - monster_damage_total + gain_half`; only after computing it is the committed
/// current clamped to `max(raw, 0)` and death defined as `raw <= 0` (source `onLifeGone` check
/// `player.life <= 0`). This helper:
/// - defensively checks that the ordered `Levelled` events exactly match the new level number
///   (`after_level - before_level`), each event's `level` is consecutive from `before_level + 1`
///   and each `pending` is consecutive from `before_pending + 1`, and the final pending count
///   matches; a mismatch is a typed [`NormalWorldError::LevelLifeGain`] and leaves health
///   untouched (the enclosing clone-and-commit tick then rolls back world and RNG);
/// - rejects a downward/unknown level transition with checked subtraction;
/// - checks the pre-damage current does not exceed the stored maximum, adds
///   `gains * SORCERESS_LEVEL_LIFE_HALF` to the maximum with checked arithmetic and requires it
///   to equal the level-derived [`hero_max_half_for_level`];
/// - computes the signed tail in `i64` from known `u32` values (no wrap/overflow), rejects a
///   value above the derived maximum instead of clamping incorrectly, and rebuilds the
///   nonnegative [`HealthHalf`] via [`HealthHalf::from_parts`] without partial mutation.
///
/// Returns `true` when the post-pickup hero is dead (`raw <= 0`).
#[allow(clippy::too_many_arguments)]
fn apply_level_life_gain(
    hero_health: &mut HealthHalf,
    profile_max_life: u32,
    health_before: u32,
    monster_damage_total: u32,
    level_before: u32,
    pending_before: u32,
    pickup: &PickupStepResult,
) -> Result<bool, NormalWorldError> {
    let after_level = pickup.progress.level();
    let after_pending = pickup.progress.pending_level_ups();
    let gains =
        after_level
            .checked_sub(level_before)
            .ok_or_else(|| NormalWorldError::LevelLifeGain {
                detail: format!(
                    "pickup progress level {after_level} went backwards from {level_before}"
                ),
            })?;
    let expected_pending =
        pending_before
            .checked_add(gains)
            .ok_or_else(|| NormalWorldError::LevelLifeGain {
                detail: "pending level-up count overflowed".to_owned(),
            })?;
    if after_pending != expected_pending {
        return Err(NormalWorldError::LevelLifeGain {
            detail: format!(
                "pickup progress pending level-ups {after_pending} differs from {pending_before} + {gains} gained levels"
            ),
        });
    }
    if pickup.levelled.len() as u64 != u64::from(gains) {
        return Err(NormalWorldError::LevelLifeGain {
            detail: format!(
                "pickup reported {} Levelled events for {gains} gained level(s) from level {level_before} to {after_level}",
                pickup.levelled.len()
            ),
        });
    }
    for (index, event) in pickup.levelled.iter().enumerate() {
        let index_u32 = u32::try_from(index).map_err(|_| NormalWorldError::LevelLifeGain {
            detail: "Levelled event index overflowed".to_owned(),
        })?;
        let expected_level = level_before
            .checked_add(index_u32)
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| NormalWorldError::LevelLifeGain {
                detail: "Levelled event level overflowed".to_owned(),
            })?;
        let expected_event_pending = pending_before
            .checked_add(index_u32)
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| NormalWorldError::LevelLifeGain {
                detail: "Levelled event pending count overflowed".to_owned(),
            })?;
        if event.level != expected_level || event.pending != expected_event_pending {
            return Err(NormalWorldError::LevelLifeGain {
                detail: format!(
                    "Levelled event {index} is (level {}, pending {}) but expected (level {expected_level}, pending {expected_event_pending})",
                    event.level, event.pending
                ),
            });
        }
    }

    let old_max = (*hero_health).max();
    if health_before > old_max {
        return Err(NormalWorldError::LevelLifeGain {
            detail: format!(
                "pre-damage hero half life {health_before} exceeds stored maximum {old_max}"
            ),
        });
    }
    let gained_half = gains
        .checked_mul(SORCERESS_LEVEL_LIFE_HALF)
        .ok_or_else(|| NormalWorldError::LevelLifeGain {
            detail: "hero level life gain overflowed".to_owned(),
        })?;
    let new_max =
        old_max
            .checked_add(gained_half)
            .ok_or_else(|| NormalWorldError::LevelLifeGain {
                detail: format!("hero maximum half life {old_max} + {gained_half} overflowed"),
            })?;
    let expected_max = hero_max_half_for_level(profile_max_life, after_level).map_err(|error| {
        NormalWorldError::LevelLifeGain {
            detail: format!(
                "hero level-derived maximum for level {after_level} is invalid: {error}"
            ),
        }
    })?;
    if new_max != expected_max {
        return Err(NormalWorldError::LevelLifeGain {
            detail: format!(
                "hero maximum half life {new_max} after {gains} gained level(s) differs from level-derived maximum {expected_max}"
            ),
        });
    }

    // All inputs are bounded u32 values; their difference and sum fit i64 with checked ops.
    let raw = i64::from(health_before)
        .checked_sub(i64::from(monster_damage_total))
        .and_then(|value| value.checked_add(i64::from(gained_half)))
        .ok_or_else(|| NormalWorldError::LevelLifeGain {
            detail: "hero signed post-pickup half life overflowed".to_owned(),
        })?;
    if raw > i64::from(new_max) {
        return Err(NormalWorldError::LevelLifeGain {
            detail: format!(
                "hero signed post-pickup half life {raw} exceeds derived maximum {new_max}"
            ),
        });
    }
    let committed_current =
        u32::try_from(raw.max(0)).map_err(|_| NormalWorldError::LevelLifeGain {
            detail: format!(
                "hero signed post-pickup half life {raw} cannot be committed as nonnegative half life"
            ),
        })?;
    let committed = HealthHalf::from_parts(committed_current, new_max).map_err(|error| {
        NormalWorldError::LevelLifeGain {
            detail: format!(
                "hero post-pickup health state ({committed_current}/{new_max} half) is invalid: {error}"
            ),
        }
    })?;
    *hero_health = committed;
    Ok(raw <= 0)
}

/// Strict `schema_version = 1` snapshot envelope of the bounded Normal combat world.
///
/// Deserialization validates every structural invariant via [`Self::validate_structure`];
/// [`NormalCombatWorld::restore`] additionally revalidates the profile/content hash and every
/// actor definition against the host-supplied verified manifests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalWorldSnapshot {
    pub schema_version: u32,
    pub scenario: NormalWorldScenarioKind,
    pub profile: NormalProfileIdentity,
    pub encounter_content_hash: String,
    pub hero_health: HealthHalf,
    pub skills: SkillCastState,
    pub projectiles: ProjectileStore,
    pub gems: ExperienceGemStore,
    pub experience: ExperienceProgress,
    pub actors: Vec<MonsterActor>,
}

impl NormalWorldSnapshot {
    /// Validate all structural/generic invariants of this snapshot that do not require the
    /// verified content manifests (strict field shapes, schema, profile canonical shape,
    /// generic actor/projectile/gem/XP bounds and duplicate/order checks).
    ///
    /// Manifest-derived reachable-state validation (verified projectile rule binding, skill
    /// selection/cooldown reachability, authoritative hit-target membership and actor clock
    /// reachability) is enforced by [`NormalCombatWorld::restore`], which is the only public
    /// path that creates a world from a snapshot.
    pub fn validate_structure(&self) -> Result<(), NormalWorldError> {
        if self.schema_version != NORMAL_WORLD_SCHEMA_VERSION {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "unsupported normal world snapshot schema {} (expected {NORMAL_WORLD_SCHEMA_VERSION})",
                    self.schema_version
                ),
            });
        }
        self.profile
            .validate_canonical()
            .map_err(|detail| NormalWorldError::InvalidSnapshot {
                detail: format!("snapshot profile is not canonical: {detail}"),
            })?;
        Sha256Hex::parse(&self.encounter_content_hash).map_err(|_| {
            NormalWorldError::InvalidSnapshot {
                detail: "snapshot encounter_content_hash must be 64 lowercase hex characters"
                    .to_owned(),
            }
        })?;
        // Experience progress (level 1..=3, exact cumulative curve and pending count) must be
        // validated before deriving the expected maximum health from the level.
        self.experience.validate()?;
        let expected_max = hero_max_half_for_level(self.profile.max_life, self.experience.level())?;
        if self.hero_health.max() != expected_max {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "snapshot hero max half health {} differs from expected {expected_max} half for profile max life {} at level {}",
                    self.hero_health.max(),
                    self.profile.max_life,
                    self.experience.level()
                ),
            });
        }
        if self.hero_health.current() > self.hero_health.max() {
            return Err(NormalWorldError::InvalidSnapshot {
                detail: format!(
                    "snapshot hero current half health {} exceeds max {}",
                    self.hero_health.current(),
                    self.hero_health.max()
                ),
            });
        }
        self.skills
            .validate_saved()
            .map_err(|error| NormalWorldError::InvalidSnapshot {
                detail: format!("snapshot skill state is invalid: {error}"),
            })?;
        let known_count = SkillKind::ALL
            .iter()
            .filter(|kind| self.skills.is_known(**kind))
            .count();
        if known_count > 1 {
            return Err(NormalWorldError::Unsupported {
                mechanism: NormalWorldUnsupported::FullLevelUpUpgrades,
                detail: format!(
                    "snapshot declares {known_count} known opening skills; only the empty opening state or one selected opening skill is within this bounded world"
                ),
            });
        }
        self.projectiles.validate_snapshot().map_err(|error| {
            NormalWorldError::InvalidSnapshot {
                detail: format!("snapshot projectile store is invalid: {error}"),
            }
        })?;
        self.gems.validate()?;
        let mut previous: Option<u32> = None;
        for actor in &self.actors {
            let id = actor.identity().get();
            if let Some(previous) = previous {
                if id == previous {
                    return Err(NormalWorldError::DuplicateActorId(actor.identity()));
                }
                if id < previous {
                    return Err(NormalWorldError::InvalidSnapshot {
                        detail: format!(
                            "snapshot actors must be in strictly ascending identity order; {id} follows {previous}"
                        ),
                    });
                }
            }
            previous = Some(id);
            actor.validate()?;
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for NormalWorldSnapshot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawNormalWorldSnapshot {
            schema_version: u32,
            scenario: NormalWorldScenarioKind,
            profile: NormalProfileIdentity,
            encounter_content_hash: String,
            hero_health: HealthHalf,
            skills: SkillCastState,
            projectiles: ProjectileStore,
            gems: ExperienceGemStore,
            experience: ExperienceProgress,
            actors: Vec<MonsterActor>,
        }
        let raw = RawNormalWorldSnapshot::deserialize(deserializer)?;
        let snapshot = NormalWorldSnapshot {
            schema_version: raw.schema_version,
            scenario: raw.scenario,
            profile: raw.profile,
            encounter_content_hash: raw.encounter_content_hash,
            hero_health: raw.hero_health,
            skills: raw.skills,
            projectiles: raw.projectiles,
            gems: raw.gems,
            experience: raw.experience,
            actors: raw.actors,
        };
        snapshot.validate_structure().map_err(D::Error::custom)?;
        Ok(snapshot)
    }
}

#[cfg(test)]
mod level_life_unit_tests {
    use super::*;
    use crate::pickups::Levelled;

    fn progress(level: u32, total_xp: u64, pending: u32) -> ExperienceProgress {
        ExperienceProgress::from_parts(level, total_xp, pending).expect("valid progress")
    }

    fn pickup(progress: ExperienceProgress, levelled: Vec<Levelled>) -> PickupStepResult {
        PickupStepResult {
            advanced: true,
            blocked: None,
            collected_gems: Vec::new(),
            collected_xp: 0,
            progress,
            levelled,
        }
    }

    fn one_level() -> PickupStepResult {
        pickup(
            progress(2, 5, 1),
            vec![Levelled {
                level: 2,
                pending: 1,
            }],
        )
    }

    fn two_levels() -> PickupStepResult {
        pickup(
            progress(3, 14, 2),
            vec![
                Levelled {
                    level: 2,
                    pending: 1,
                },
                Levelled {
                    level: 3,
                    pending: 2,
                },
            ],
        )
    }

    #[test]
    fn level_life_gain_preserves_partial_current_and_adds_eight_half_per_level() {
        // No damage: source `gainLevelLife` raises max and current by 8 half per level, so a
        // partially damaged hero keeps its damage (140/160 -> 148/168 -> 156/176).
        let mut health = HealthHalf::from_parts(140, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut health, 80, 140, 0, 1, 0, &one_level()),
            Ok(false)
        );
        assert_eq!((health.current(), health.max()), (148, 168));
        let next_one = pickup(
            progress(3, 14, 2),
            vec![Levelled {
                level: 3,
                pending: 2,
            }],
        );
        assert_eq!(
            apply_level_life_gain(&mut health, 80, 148, 0, 2, 1, &next_one),
            Ok(false)
        );
        assert_eq!((health.current(), health.max()), (156, 176));

        // Two levels in one tick from 140/160: +16 half current and max, never healed to max.
        let mut multi = HealthHalf::from_parts(140, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut multi, 80, 140, 0, 1, 0, &two_levels()),
            Ok(false)
        );
        assert_eq!((multi.current(), multi.max()), (156, 176));

        // No level gained: health untouched.
        let mut unchanged = HealthHalf::from_parts(151, 160).unwrap();
        let none = pickup(progress(1, 0, 0), Vec::new());
        assert_eq!(
            apply_level_life_gain(&mut unchanged, 80, 151, 0, 1, 0, &none),
            Ok(false)
        );
        assert_eq!((unchanged.current(), unchanged.max()), (151, 160));

        // Odd current half value at L2 max is preserved (no rounding/clamp).
        let mut odd = HealthHalf::from_parts(151, 168).unwrap();
        assert_eq!(
            apply_level_life_gain(
                &mut odd,
                80,
                151,
                0,
                2,
                0,
                &pickup(
                    progress(3, 14, 1),
                    vec![Levelled {
                        level: 3,
                        pending: 1
                    }]
                )
            ),
            Ok(false)
        );
        assert_eq!((odd.current(), odd.max()), (159, 176));
    }

    #[test]
    fn signed_pickup_tail_models_source_overkill_before_level_life() {
        // Source `player.life -= taken` does not clamp before pickups/XP; `gainLevelLife` then
        // adds 8 half per level and `onLifeGone` checks `life <= 0`.
        // 4 - 9 + 8 = 3 half, 168 max: alive (source 2 - 4.5 + 4 = 1.5 whole).
        let mut fatal_one = HealthHalf::from_parts(4, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut fatal_one, 80, 4, 9, 1, 0, &one_level()),
            Ok(false)
        );
        assert_eq!((fatal_one.current(), fatal_one.max()), (3, 168));

        // 1 - 9 + 8 = 0 half, 168 max: dead exactly at zero (source 0.5 - 4.5 + 4 = 0).
        let mut exact_zero = HealthHalf::from_parts(1, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut exact_zero, 80, 1, 9, 1, 0, &one_level()),
            Ok(true)
        );
        assert_eq!((exact_zero.current(), exact_zero.max()), (0, 168));

        // 1 - 9 + 16 = 8 half, 176 max: two levels saved with 8, not naive clamped 16.
        let mut two_level_rescue = HealthHalf::from_parts(1, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut two_level_rescue, 80, 1, 9, 1, 0, &two_levels()),
            Ok(false)
        );
        assert_eq!(
            (two_level_rescue.current(), two_level_rescue.max()),
            (8, 176)
        );

        // 4 - 9 + 16 = 11 half, 176 max: two-level rescue carries the positive remainder.
        let mut fatal_four_two = HealthHalf::from_parts(4, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut fatal_four_two, 80, 4, 9, 1, 0, &two_levels()),
            Ok(false)
        );
        assert_eq!((fatal_four_two.current(), fatal_four_two.max()), (11, 176));

        // 1 - 12 + 8 = -3 raw: negative remainder stays dead (no implicit revival), stored 0.
        let mut negative_remainder = HealthHalf::from_parts(1, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut negative_remainder, 80, 1, 12, 1, 0, &one_level()),
            Ok(true)
        );
        assert_eq!(
            (negative_remainder.current(), negative_remainder.max()),
            (0, 168)
        );

        // 165 - 200 + 8 = -27 raw: large overkill with a level still dead.
        let mut huge_overkill = HealthHalf::from_parts(160, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut huge_overkill, 80, 160, 200, 1, 0, &one_level()),
            Ok(true)
        );
        assert_eq!((huge_overkill.current(), huge_overkill.max()), (0, 168));

        // 4 - 9 + 0 = -5 raw with no level: dead, max unchanged.
        let mut no_level_dead = HealthHalf::from_parts(4, 160).unwrap();
        let none = pickup(progress(1, 0, 0), Vec::new());
        assert_eq!(
            apply_level_life_gain(&mut no_level_dead, 80, 4, 9, 1, 0, &none),
            Ok(true)
        );
        assert_eq!((no_level_dead.current(), no_level_dead.max()), (0, 160));

        // 160 - 53*3 = 1 half: ordinary partial half health (no floating half helper) still
        // satisfies the signed tail: 1 - 9 + 8 = 0 dead; 1 - 9 + 16 = 8 alive.
        assert_eq!(160 - 53 * 3, 1);
        let mut partial = HealthHalf::from_parts(1, 160).unwrap();
        assert_eq!(
            apply_level_life_gain(&mut partial, 80, 1, 9, 1, 0, &one_level()),
            Ok(true)
        );
        assert_eq!((partial.current(), partial.max()), (0, 168));
    }

    #[test]
    fn level_life_gain_rejects_artificial_event_mismatch_without_mutation() {
        let mut health = HealthHalf::from_parts(140, 160).unwrap();
        let wrong_count = pickup(
            progress(2, 5, 1),
            vec![
                Levelled {
                    level: 2,
                    pending: 1,
                },
                Levelled {
                    level: 2,
                    pending: 1,
                },
            ],
        );
        assert!(matches!(
            apply_level_life_gain(&mut health, 80, 140, 0, 1, 0, &wrong_count),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((health.current(), health.max()), (140, 160));
        let missing = pickup(progress(2, 5, 1), Vec::new());
        assert!(matches!(
            apply_level_life_gain(&mut health, 80, 140, 0, 1, 0, &missing),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((health.current(), health.max()), (140, 160));
        let wrong_order = pickup(
            progress(3, 14, 2),
            vec![
                Levelled {
                    level: 3,
                    pending: 2,
                },
                Levelled {
                    level: 2,
                    pending: 1,
                },
            ],
        );
        assert!(matches!(
            apply_level_life_gain(&mut health, 80, 140, 0, 1, 0, &wrong_order),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((health.current(), health.max()), (140, 160));
        let wrong_pending_event = pickup(
            progress(2, 5, 1),
            vec![Levelled {
                level: 2,
                pending: 2,
            }],
        );
        assert!(matches!(
            apply_level_life_gain(&mut health, 80, 140, 0, 1, 0, &wrong_pending_event),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((health.current(), health.max()), (140, 160));
        let wrong_after_pending = pickup(
            progress(2, 5, 1),
            vec![Levelled {
                level: 2,
                pending: 1,
            }],
        );
        assert!(matches!(
            apply_level_life_gain(&mut health, 80, 140, 0, 1, 1, &wrong_after_pending),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((health.current(), health.max()), (140, 160));
    }

    #[test]
    fn level_life_gain_rejects_backward_level_overkill_bounds_and_overflow() {
        // Downward/unknown level transition: checked subtraction, never wrapping.
        let mut health = HealthHalf::from_parts(140, 168).unwrap();
        let backwards = pickup(progress(1, 0, 0), Vec::new());
        assert!(matches!(
            apply_level_life_gain(&mut health, 80, 140, 0, 2, 1, &backwards),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((health.current(), health.max()), (140, 168));

        // Pre-damage current above stored maximum is an impossible input and rejects.
        let mut impossible = HealthHalf::from_parts(140, 160).unwrap();
        assert!(matches!(
            apply_level_life_gain(&mut impossible, 80, 161, 0, 1, 0, &one_level()),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((impossible.current(), impossible.max()), (140, 160));

        // Stored maximum not matching the level-derived maximum rejects (e.g. forged old max).
        let mut inconsistent = HealthHalf::from_parts(140, 160).unwrap();
        assert!(matches!(
            apply_level_life_gain(&mut inconsistent, 80, 140, 0, 2, 0, &one_level()),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((inconsistent.current(), inconsistent.max()), (140, 160));

        // u32 overflow in the max gain is typed and leaves health untouched.
        let mut maxed = HealthHalf::from_parts(u32::MAX - 4, u32::MAX).unwrap();
        assert!(matches!(
            apply_level_life_gain(&mut maxed, 80, u32::MAX - 4, 0, 1, 0, &one_level()),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((maxed.current(), maxed.max()), (u32::MAX - 4, u32::MAX));

        // Two-level gain where the first fits and the second overflows must not keep the first
        // partial mutation.
        let mut almost = HealthHalf::from_parts(0, u32::MAX - 8).unwrap();
        assert!(matches!(
            apply_level_life_gain(&mut almost, 80, 0, 0, 1, 0, &two_levels()),
            Err(NormalWorldError::LevelLifeGain { .. })
        ));
        assert_eq!((almost.current(), almost.max()), (0, u32::MAX - 8));

        // Level outside the verified curve fails the snapshot max derivation helper typed.
        assert!(matches!(
            hero_max_half_for_level(80, 0),
            Err(NormalWorldError::InvalidSnapshot { .. })
        ));
        assert!(matches!(
            hero_max_half_for_level(80, 4),
            Err(NormalWorldError::InvalidSnapshot { .. })
        ));
        assert_eq!(hero_max_half_for_level(80, 1).unwrap(), 160);
        assert_eq!(hero_max_half_for_level(80, 2).unwrap(), 168);
        assert_eq!(hero_max_half_for_level(80, 3).unwrap(), 176);
    }
}
