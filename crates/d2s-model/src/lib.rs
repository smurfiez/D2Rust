//! Canonical D2Rust model foundation: ordered identities, tick duration,
//! command envelopes/sequence primitives and versioned save envelopes.
//!
//! This crate is renderer-free and does not implement simulation semantics.
//! The authoritative controller in `d2s-sim` owns command legality, state
//! mutation and gameplay validation; this crate only provides typed,
//! evidenced primitives and structural invariants.

mod command;
mod ids;
mod numeric;
mod save;
mod supported;
mod time;

pub use command::{ClientCommand, CommandEnvelope, CommandLedger, CommandSequenceError};
pub use ids::{
    CommandId, GenerationId, PresentationEntityId, PresentationSlotAllocator, SessionId,
    SlotAllocationError,
};
pub use numeric::{MAX_SAFE_INTEGER, NumericError};
pub use save::{
    ContentVersion, ContentVersionError, ResumeSupport, SaveIdentity, SaveSchemaVersion, SaveState,
    SaveStateError, SaveStateHeader, SaveVersionError,
};
pub use supported::{SupportedAct, SupportedClass};
pub use time::{Tick, TickDuration};
