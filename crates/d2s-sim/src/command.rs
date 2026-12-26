//! Simulation admission receipts/rejections plus canonical model command types.
//!
//! `ClientCommand` and `CommandEnvelope` are owned by `d2s-model` and re-exported here
//! unchanged (private fields, validated constructor, exact accessors). The simulation owns
//! only admission control: receipts, typed rejection reasons and all-or-nothing error policy.

use std::fmt;

use crate::ids::{CommandId, GenerationId, SessionId, Tick};
use crate::movement::MovementError;

pub use d2s_model::ClientCommand;
pub use d2s_model::CommandEnvelope;

/// Stable diagnostic name for a canonical command payload.
pub const fn command_name(command: &ClientCommand) -> &'static str {
    match command {
        ClientCommand::PickCard { .. } => "pick_card",
        ClientCommand::RerollCards => "reroll_cards",
        ClientCommand::SkipCards => "skip_cards",
        ClientCommand::BanishCard { .. } => "banish_card",
        ClientCommand::MoveDirection { .. } => "move_direction",
        ClientCommand::MoveAnalog { .. } => "move_analog",
        ClientCommand::WalkTo { .. } => "walk_to",
        ClientCommand::StopMovement => "stop_movement",
    }
}

/// Successful admission result. Admission does not claim execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandReceipt {
    pub admitted: Vec<CommandId>,
    pub target_tick: Tick,
    /// Next expected sequence for this target tick; `None` means the `u32` sequence space is
    /// exhausted and further admissions are typed `SequenceOverflow` errors.
    pub next_seq: Option<u32>,
}

/// Typed rejection reason for one offending envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRejectReason {
    pub command_id: CommandId,
    pub kind: CommandRejectKind,
}

/// All-or-nothing rejection: nothing in the batch was queued and no sequence/id state changed.
///
/// Failure-report policy is explicitly **first-failure**: envelopes are validated in input order
/// and the controller stops at the first invalid envelope. `command_ids` lists every envelope id in
/// the rejected batch in input order, while `reasons` contains exactly that first failure (length
/// one for every non-empty rejected batch). It is not a per-envelope list of all defects; fix the
/// reported envelope before retrying. A valid empty batch is admitted with no mutation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRejection {
    pub command_ids: Vec<CommandId>,
    pub reasons: Vec<CommandRejectReason>,
}

/// Typed admission failure classes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandRejectKind {
    StaleSession {
        expected: SessionId,
        found: SessionId,
    },
    StaleGeneration {
        expected: GenerationId,
        found: GenerationId,
    },
    TargetOrder {
        expected: Tick,
        found: Tick,
    },
    SequenceOrder {
        expected: u32,
        found: u32,
    },
    SequenceOverflow,
    DuplicateCommandId,
    StaleUiRevision {
        expected: u64,
        found: u64,
    },
    /// Payload is not valid in the controller's current authoritative state.
    StateInconsistent {
        command: &'static str,
        state: &'static str,
    },
    /// Card index outside the currently offered hand.
    InvalidCardIndex {
        index: u8,
        offered: usize,
    },
    /// Another card pick is already admitted for this target tick (at most one tick intent).
    DuplicatePickForTick,
    /// Structurally known payload variant not implemented for this Gate 1 prototype.
    UnsupportedCommand {
        command: &'static str,
    },
    /// A normal movement payload failed typed movement validation at admission.
    InvalidMovement {
        command: &'static str,
        error: MovementError,
    },
    TickOverflow,
}

impl fmt::Display for CommandRejectKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandRejectKind::StaleSession { expected, found } => {
                write!(
                    f,
                    "stale session (expected {}, found {})",
                    expected.get(),
                    found.get()
                )
            }
            CommandRejectKind::StaleGeneration { expected, found } => write!(
                f,
                "stale generation (expected {}, found {})",
                expected.get(),
                found.get()
            ),
            CommandRejectKind::TargetOrder { expected, found } => {
                write!(
                    f,
                    "target tick out of order (expected {}, found {})",
                    expected.get(),
                    found.get()
                )
            }
            CommandRejectKind::SequenceOrder { expected, found } => {
                write!(
                    f,
                    "sequence out of order (expected {expected}, found {found})"
                )
            }
            CommandRejectKind::SequenceOverflow => f.write_str("sequence space exhausted"),
            CommandRejectKind::DuplicateCommandId => f.write_str("duplicate command id"),
            CommandRejectKind::StaleUiRevision { expected, found } => {
                write!(f, "stale ui revision (expected {expected}, found {found})")
            }
            CommandRejectKind::StateInconsistent { command, state } => {
                write!(f, "command {command} not valid in state {state}")
            }
            CommandRejectKind::InvalidCardIndex { index, offered } => {
                write!(
                    f,
                    "card index {index} out of bounds for {offered} offered cards"
                )
            }
            CommandRejectKind::DuplicatePickForTick => {
                f.write_str("more than one card pick admitted for the same target tick")
            }
            CommandRejectKind::UnsupportedCommand { command } => {
                write!(f, "command {command} is not implemented in this prototype")
            }
            CommandRejectKind::InvalidMovement { command, error } => {
                write!(f, "command {command} has invalid movement value: {error}")
            }
            CommandRejectKind::TickOverflow => f.write_str("tick overflow"),
        }
    }
}

impl std::error::Error for CommandRejectKind {}

impl fmt::Display for CommandRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "command batch rejected ({} command(s), {} reason(s))",
            self.command_ids.len(),
            self.reasons.len()
        )
    }
}

impl std::error::Error for CommandRejection {}
