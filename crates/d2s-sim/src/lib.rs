//! Deterministic Gate 1 simulation foundation (`d2s-sim`).
//!
//! This crate owns the authoritative fixed-tick controller and its validation/mutations. It has
//! no Bevy, client-api, web-host or replay-I/O dependency. Future presentation reads only
//! [`GameView`] and typed commands; it never receives mutable [`Game`].
//!
//! Scope is a small, real, usable prototype:
//! - fixed 30 Hz direct tick (`TICK = 1/30`, from `/src/game/config.ts`), one tick per
//!   `step_tick`, with post-step state;
//! - host frame accumulator capped at `MAX_FRAME = 1/5` that emits complete ticks and discards
//!   non-playing time/carry, stopping catch-up immediately when a state leaves `Playing`;
//! - typed `Playing` / `LevelUp` / `Paused` state and typed `NoAdvance` outside `Playing`;
//! - a **synthetic** local encounter (hero/foe health, eligible target, chosen named action and
//!   cooldown, synthetic pickup and timer phases) with explicitly synthetic amounts;
//! - the documented Sorceress Normal opening: one card per tree (Fire Bolt, Charged Bolt, Ice
//!   Bolt), consuming one gameplay RNG draw per tree even for one-element candidate lists;
//! - wrapping-32 mulberry32/fmix32 RNG evidence with named streams, draw counts, item-id salt
//!   `0x1d5eed`, Shattered Light salt `5951975`, act-begin counting and isolated cosmetic RNG;
//! - deterministic timer insertion-order due selection (matching reference `runTimers` filter
//!   order, not due-tick sorting) and deferred timer-phase scheduling enforced by typestate; the
//!   `compile_fail` doctest pins only the borrow rule, while runtime phase tokens remain the
//!   state-machine discipline;
//! - failure-atomic prototype ticks and host frames (clone-and-commit rollback); the clone cost is
//!   acknowledged and must be replaced by validated staging before large-state performance claims;
//! - save/load of the synthetic prototype with preserved session/generation, pending commands,
//!   exact sequence-suffix validation (`None` = exhausted after `u32::MAX`, never zero/default),
//!   reachable opening lifecycle/RNG/canonical-hand validation (no prechosen tick-zero or
//!   skipped-offer saves), and explicit unsupported-resume handling;
//! - atomic `pause`/`resume` revision checks, so a UI-revision overflow leaves state and
//!   controller unchanged.
//!
//! This is **not** a full Sorceress or Act I implementation, and no value in the synthetic
//! encounter is claimed as a D2/D2 Survivors damage, rate, mana or XP rule. Unsupported
//! behaviors (such as a later non-opening level-up card roll) fail explicitly and visibly.
//! `ClientCommand`, `CommandEnvelope`, save envelopes and ID/tick types remain isolated mirrors of
//! the in-progress `d2s-model` contract until the separately queued integration replaces them.
//!
//! Gate 1 stand-in types (`Tick`, `CommandId`, `SessionId`, `GenerationId`, `CommandEnvelope`,
//! `ClientCommand`) mirror the contract in `docs/INTERFACES.md`, which assigns canonical
//! ownership to `d2s-model`. They are isolated in [`ids`] and [`command`] pending the model API;
//! the delivery report lists the exact model API requested. `d2s-client-api` should re-export /
//! adapt read-only [`GameView`] data, never import mutable `Game`.

pub mod command;
pub mod cooldown;
pub mod game;
pub mod host;
pub mod ids;
pub mod opening;
pub mod rng;
pub mod save;
pub mod synthetic;
pub mod timers;

pub use command::{
    ClientCommand, CommandEnvelope, CommandReceipt, CommandRejectKind, CommandRejectReason,
    CommandRejection,
};
pub use cooldown::{Cooldown, CooldownError};
pub use game::{
    ActionState, BetweenTickOutcome, Game, GameInit, GameInitError, GameView, HeroState,
    HostFrameOutcome, LevelUpOffer, LevelUpState, NoAdvance, PlayState, SimError, SimEvent,
    StateTransition, StepReport, TickOutcome,
};
pub use host::{
    FrameTicks, FrameTimeError, HostFrameAccumulator, InterpolationMetadata, MAX_FRAME_SECONDS,
};
pub use ids::{
    CommandId, FoeId, GenerationId, MAX_SAFE_INTEGER, PickupId, RunSeed, SafeIntegerError,
    SessionId, TICK_DURATION, TICKS_PER_SECOND, TIME_UNITS_PER_SECOND, TIME_UNITS_PER_TICK, Tick,
    TickDuration, TickOverflow, TimerId,
};
pub use opening::{
    Card, OpeningSkill, SORCERESS_OPENING_CANDIDATES, SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT,
    is_sorceress_opening_skill,
};
pub use rng::{
    CosmeticRng, ITEM_ID_SALT, RngError, RngStreams, SHATTERED_LIGHT_SALT, SimRandom, StreamId,
    StreamSnapshot, roll_seed,
};
pub use save::{
    ResumeSupport, SAVE_SCHEMA_VERSION, SYNTHETIC_CONTENT_VERSION, SaveError, SaveState,
    SimSavePayload,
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
}
