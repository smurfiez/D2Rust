//! Deterministic Gate 1 simulation foundation (`d2s-sim`).
//!
//! This crate owns the authoritative fixed-tick controller and its validation/mutations. It has
//! no Bevy, client-api, web-host or replay-I/O dependency. Future presentation reads only
//! [`GameView`], typed commands and the read-only [`projection`] inputs; it never receives
//! mutable [`Game`].
//!
//! Canonical contracts integrated from `d2s-model` (and verified initial facts from
//! `d2s-content`):
//! - `Tick`, `SessionId`, `GenerationId`, `CommandId`, `MAX_SAFE_INTEGER`, `TickDuration`,
//!   `ClientCommand`, `CommandEnvelope`, `CommandLedger` and the `SaveState`/`SaveStateHeader`
//!   envelope/header are the exact canonical model types (re-exported here, not mirrored).
//! - fixed 30 Hz direct tick (`TICK = 1/30` from `/src/game/config.ts`), one tick per
//!   `step_tick`, with post-step state; the rational `TickDuration` is presentation metadata and
//!   synthetic cooldown rules use separate documented integer sub-tick units;
//! - host frame accumulator capped at `MAX_FRAME = 1/5` that emits complete ticks and discards
//!   non-playing time/carry, stopping catch-up immediately when a state leaves `Playing`;
//! - typed `Playing` / `LevelUp` / `Paused` state and typed `NoAdvance` outside `Playing`;
//! - a **synthetic** local encounter (hero/foe health, eligible target, chosen named action and
//!   cooldown, synthetic pickup and timer phases) with explicitly synthetic amounts; the
//!   verified content path uses `d2s-content` records for initial Sorceress/Act I attributes,
//!   starting life and opening-hand shape only;
//! - the documented Sorceress Normal opening: one card per tree (Fire Bolt, Charged Bolt, Ice
//!   Bolt), consuming one gameplay RNG draw per tree even for one-element candidate lists;
//! - wrapping-32 mulberry32/fmix32 RNG evidence with named streams, draw counts, item-id salt
//!   `0x1d5eed`, Shattered Light salt `5951975`, act-begin counting and isolated cosmetic RNG;
//!   every public named/direct draw is checked against the canonical safe-integer counter bound
//!   and returns a typed `RngError` before changing state or counters (MAX-1 -> MAX valid; no
//!   clamp/saturate/partial mutation); act-begin counters are checked at their u32 boundary;
//! - deterministic timer insertion-order due selection (matching reference `runTimers` filter
//!   order, not due-tick sorting) and deferred timer-phase scheduling enforced by typestate; the
//!   `compile_fail` doctest pins only the borrow rule, while runtime phase tokens remain the
//!   state-machine discipline;
//! - failure-atomic prototype ticks and host frames (clone-and-commit rollback spanning staged
//!   RNG, pending queue, canonical command ledger, modal state, timers, slot allocator and
//!   content identity); the clone cost is acknowledged and must be replaced by validated staging
//!   before large-state performance claims;
//! - canonical `SaveState<SimSavePayload>` export/load with preserved session/generation,
//!   pending validated commands, canonical command ledger history/cursors, slot allocator
//!   high-water/tombstones, typed `UiRevision`, reachable opening lifecycle validation and
//!   explicit unsupported handling (including the exhausted-ledger snapshot boundary);
//! - UI revision increases exactly when the projected UI screen content changes (ordinary tick
//!   HUD `elapsed_ticks`/life, modal offer/card, pause/resume), never on NoAdvance/failed
//!   transactions; atomic checked bumps roll back the complete controller on overflow, and
//!   atomic `pause`/`resume` revision checks leave state and controller unchanged;
//! - read-only `GameView` + [`projection`] inputs for a future `d2s-client-api` adapter (stable
//!   generation-scoped domain keys, typed UI revision, hero/foe stats/action, typed unavailable
//!   positions/facings/mana rather than fabricated values).
//!
//! This is **not** a full Sorceress or Act I implementation, and no value in the synthetic
//! encounter is claimed as a D2/D2 Survivors damage, rate, mana or XP rule. Verified content
//! only validates initial attributes/life/cards from the four accepted records; full world
//! replay resumption from the synthetic fixture hero/enemy is not claimed.

pub mod command;
pub mod content;
pub mod cooldown;
pub mod director;
pub mod game;
pub mod host;
pub mod ids;
pub mod monster;
pub mod movement;
pub mod normal_offers;
pub mod normal_upgrades;
pub mod normal_world;
pub mod opening;
pub mod pickups;
pub mod projectiles;
pub mod projection;
pub mod rng;
pub mod save;
pub mod skill_casts;
pub mod synthetic;
pub mod timers;

pub use command::{
    ClientCommand, CommandEnvelope, CommandReceipt, CommandRejectKind, CommandRejectReason,
    CommandRejection, command_name,
};
pub use content::{HeroAttributes, SORCERESS_SLICE_RECORD_IDS, VerifiedContent};
pub use cooldown::{Cooldown, CooldownError, MAX_COOLDOWN_UNITS, MIN_COOLDOWN_UNITS};
pub use d2s_model::{
    CommandLedger, CommandLedgerSnapshot, ContentVersion, ResumeSupport, SaveIdentity, SaveState,
    SaveStateError, SaveStateHeader,
};
pub use game::{
    ActionState, BetweenTickOutcome, Game, GameInit, GameInitError, GameView, HeroState,
    HostFrameOutcome, LevelUpOffer, LevelUpState, NoAdvance, PlayState, SimError, SimEvent,
    StateTransition, StepReport, TickOutcome,
};
pub use host::{
    FrameTicks, FrameTimeError, HostFrameAccumulator, InterpolationMetadata, MAX_FRAME_SECONDS,
};
pub use ids::{
    CommandId, FoeId, GenerationId, INITIAL_GENERATION, MAX_SAFE_INTEGER, NumericError, PickupId,
    RunSeed, SafeIntegerError, SessionId, TICK_DURATION, TICKS_PER_SECOND, TIME_UNITS_PER_SECOND,
    TIME_UNITS_PER_TICK, Tick, TickDuration, TimerId, parse_safe_integer, parse_tick_decimal,
    tick_checked_add,
};
pub use movement::{
    HeroMovement, MotionEligibility, MotionStage, MoveIntent, MovementError, MovementStep,
};
pub use opening::{
    Card, OpeningSkill, SORCERESS_OPENING_CANDIDATES, SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT,
    is_sorceress_opening_skill,
};
pub use projection::{
    AnimationProjection, DomainEntityId, DomainEntityKey, EntityProjectionInput,
    FoeProjectionInput, HeroProjectionInput, HudProjectionInput, LevelUpProjectionInput,
    OfferedCardProjection, ProjectionField, ProjectionUnavailable, ScreenFacing, ScreenPointPx,
    UiProjectionInput, UiProjectionScreen, UiRevision,
};
pub use rng::{
    CosmeticRng, ITEM_ID_SALT, RngError, RngStreams, SHATTERED_LIGHT_SALT, SimRandom, StreamId,
    StreamSnapshot, roll_seed,
};
pub use save::{
    SAVE_SCHEMA_VERSION, SYNTHETIC_CONTENT_VERSION, SaveError, SaveSchemaVersion, SimSavePayload,
};
pub use synthetic::{
    FoeState, GameTimer, Health, PickupEffect, ScenarioError, SyntheticFoe, SyntheticPickup,
    SyntheticRules, SyntheticScenario, SyntheticTimer,
};
pub use timers::{TickPhaseGuard, TimerEntry, TimerError, TimerPhaseGuard, TimerQueue};

/// Crate schema version for this Gate 1 prototype (not a frozen save/content version).
pub const SCHEMA_VERSION: u32 = 1;

#[cfg(test)]
mod crate_tests {
    #[test]
    fn crate_exports_gate_one_behavior_schema() {
        assert_eq!(super::SCHEMA_VERSION, 1);
        assert_eq!(super::TICKS_PER_SECOND, 30);
    }

    #[test]
    fn root_boundary_generator_rejects_draw_past_max_safe_without_mutation() {
        // Public serde boundary generator at draws=MAX: valid to load/serialize, typed error on
        // draw with state and counter unchanged.
        let json = format!(
            r#"{{"seed":1,"state":1,"begun":{{}},"draws":{}}}"#,
            super::MAX_SAFE_INTEGER
        );
        let mut rng: super::SimRandom = serde_json::from_str(&json).unwrap();
        let before = rng.clone();
        assert_eq!(
            rng.next_raw(),
            Err(super::RngError::CounterOutOfBounds {
                stream: "sim_random"
            })
        );
        assert_eq!(rng, before);
        assert_eq!(
            serde_json::to_value(&rng).unwrap()["draws"],
            super::MAX_SAFE_INTEGER
        );

        // Named public facade stream boundary: validates/serializes at MAX but cannot advance.
        let mut value = serde_json::to_value(super::RngStreams::new(1).unwrap()).unwrap();
        value["gameplay"]["draws"] = serde_json::json!(super::MAX_SAFE_INTEGER);
        let mut streams: super::RngStreams = serde_json::from_value(value).unwrap();
        assert_eq!(streams.validate_saved(), Ok(()));
        let snapshots = streams.snapshots();
        assert_eq!(
            streams.draw_gameplay(),
            Err(super::RngError::CounterOutOfBounds { stream: "gameplay" })
        );
        assert_eq!(streams.snapshots(), snapshots);
    }
}
