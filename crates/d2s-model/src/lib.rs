//! Canonical D2Rust model foundation: ordered identities, tick duration,
//! command envelopes/sequence primitives and versioned save envelopes.
//!
//! `CommandLedger` and `PresentationSlotAllocator` serialize to validated
//! canonical snapshots and are mandatory fields of `SaveStateHeader`, so a
//! resumed save preserves admitted command dedup/sequence state and slot
//! allocation/tombstone state instead of restarting them empty. Exhausted
//! `u32` sequence cursors are explicitly unsupported for snapshot/save
//! persistence until a versioned schema carries exact admitted-history
//! metadata; they fail before serialization and never reinterpret as zero.
//!
//! This crate is renderer-free and does not implement simulation semantics.
//! The authoritative controller in `d2s-sim` owns command legality, state
//! mutation and gameplay validation; this crate only provides typed,
//! evidenced primitives and structural invariants.

mod command;
pub mod geometry;
mod ids;
mod numeric;
mod save;
mod supported;
mod time;

pub use command::{
    ClientCommand, CommandEnvelope, CommandLedger, CommandLedgerRestoreError,
    CommandLedgerSnapshot, CommandLedgerSnapshotError, CommandSequenceError, NextSeqSnapshot,
    TickSequenceSnapshot,
};
pub use ids::{
    CommandId, GenerationId, PresentationEntityId, PresentationSlotAllocator,
    PresentationSlotAllocatorSnapshot, SessionId, SlotAllocationError, SlotAllocatorRestoreError,
};
pub use numeric::{MAX_SAFE_INTEGER, NumericError};
pub use save::{
    ContentVersion, ContentVersionError, ResumeSupport, SaveIdentity, SaveSchemaVersion, SaveState,
    SaveStateError, SaveStateHeader, SaveVersionError,
};
pub use supported::{SupportedAct, SupportedClass};
pub use time::{Tick, TickDuration};
