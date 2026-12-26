//! Canonical command envelopes and session-scoped sequence/dedup primitives.
//!
//! This module owns structure only: exact IDs, target-tick envelope shape,
//! session-scoped duplicate-command detection and contiguous per-tick `seq`
//! ordering. Semantic command legality, target-tick admission policy,
//! expected-UI-revision comparison and game-state mutation belong to the
//! authoritative controller in `d2s-sim`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{self, Deserializer, Error as DeError, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};

use crate::geometry::{GeometryError, WorldPoint, WorldVector};
use crate::ids::{CommandId, GenerationId, SessionId};
use crate::numeric::{NumericError, SafeOptionU64, check_u64, deserialize_map_object};
use crate::time::Tick;

/// Schema version for the normal-mode movement command payloads.
///
/// Existing card payloads (`pick_card`, `reroll_cards`, `skip_cards`,
/// `banish_card`) keep their original unversioned wire shape. Movement
/// payloads carry this explicit version so a later format change can fail
/// typed instead of being guessed.
pub const NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION: u32 = 1;

/// Typed canonical gameplay command payload accepted from a host/projection.
///
/// Gate 1 defines the evidenced card-draft actions from the current reference
/// (`levelUp` screen: pick / reroll / skip / banish) plus the bounded Normal
/// Act I hero movement intents. Other command families (potion, gear,
/// town/shop, etc.) are not invented here; unknown payload variants must fail
/// explicitly during deserialization or controller validation. `index` is
/// zero-based into the current offered hand; range and state legality belong
/// to the controller.
///
/// Normal movement payloads carry only bounded raw Q16.16 integers and a
/// required `schema_version` (1). `MoveDirection` is a keyboard/touch
/// full-deflection vector (normalized by the controller, partial vectors are
/// rejected rather than normalized), `MoveAnalog` is an already-conditioned
/// gamepad vector whose magnitude is preserved, `WalkTo` is a raw world
/// coordinate and `StopMovement` clears active movement while retaining
/// position/facing. Raw bounds are checked through the existing typed
/// geometry primitives at construction/deserialization; semantic movement
/// legality (zero/partial keyboard input, analog deflection above full,
/// target state) is validated by the authoritative controller admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientCommand {
    /// Choose the offered card at zero-based `index`.
    PickCard { index: u8 },
    /// Reroll the current card offer.
    RerollCards,
    /// Skip the current card offer.
    SkipCards,
    /// Banish the offered card at zero-based `index`.
    BanishCard { index: u8 },
    /// Normal-mode keyboard/touch movement vector in raw Q16.16 units.
    MoveDirection { x: i32, y: i32 },
    /// Normal-mode already-conditioned gamepad movement vector in raw Q16.16 units.
    MoveAnalog { x: i32, y: i32 },
    /// Normal-mode click-to-walk world coordinate in raw Q16.16 units.
    WalkTo { x: i32, y: i32 },
    /// Normal-mode stop movement while preserving position and facing.
    StopMovement,
}

impl ClientCommand {
    /// Movement payload schema version emitted/required by this build.
    pub const MOVEMENT_SCHEMA_VERSION: u32 = NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION;

    /// Build a keyboard/touch movement command, validating raw bounds through
    /// the typed Q16.16 geometry primitives. Full-deflection/zero semantics are
    /// checked by controller admission.
    pub fn move_direction(x: i32, y: i32) -> Result<Self, GeometryError> {
        WorldVector::from_raw(x, y)?;
        Ok(Self::MoveDirection { x, y })
    }

    /// Build an already-conditioned analog movement command, validating raw
    /// bounds through the typed Q16.16 geometry primitives. Deflection range is
    /// checked by controller admission.
    pub fn move_analog(x: i32, y: i32) -> Result<Self, GeometryError> {
        WorldVector::from_raw(x, y)?;
        Ok(Self::MoveAnalog { x, y })
    }

    /// Build a click-to-walk command, validating the raw world coordinate
    /// through the typed Q16.16 geometry primitive.
    pub fn walk_to(x: i32, y: i32) -> Result<Self, GeometryError> {
        WorldPoint::from_raw(x, y)?;
        Ok(Self::WalkTo { x, y })
    }

    /// Build the stop-movement command.
    pub const fn stop_movement() -> Self {
        Self::StopMovement
    }
}

impl Serialize for ClientCommand {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::PickCard { index } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "pick_card")?;
                map.serialize_entry("index", index)?;
                map.end()
            }
            Self::RerollCards => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("kind", "reroll_cards")?;
                map.end()
            }
            Self::SkipCards => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("kind", "skip_cards")?;
                map.end()
            }
            Self::BanishCard { index } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "banish_card")?;
                map.serialize_entry("index", index)?;
                map.end()
            }
            Self::MoveDirection { x, y } => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("kind", "move_direction")?;
                map.serialize_entry("schema_version", &NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
                map.end()
            }
            Self::MoveAnalog { x, y } => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("kind", "move_analog")?;
                map.serialize_entry("schema_version", &NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
                map.end()
            }
            Self::WalkTo { x, y } => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("kind", "walk_to")?;
                map.serialize_entry("schema_version", &NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
                map.end()
            }
            Self::StopMovement => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("kind", "stop_movement")?;
                map.serialize_entry("schema_version", &NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for ClientCommand {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ClientCommandVisitor;

        impl<'de> Visitor<'de> for ClientCommandVisitor {
            type Value = ClientCommand;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a client command object with a known `kind` and only its allowed fields",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut kind: Option<String> = None;
                let mut index: Option<u8> = None;
                let mut schema_version: Option<u32> = None;
                let mut x: Option<i32> = None;
                let mut y: Option<i32> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "kind" => {
                            if kind.is_some() {
                                return Err(de::Error::duplicate_field("kind"));
                            }
                            kind = Some(map.next_value()?);
                        }
                        "index" => {
                            if index.is_some() {
                                return Err(de::Error::duplicate_field("index"));
                            }
                            index = Some(map.next_value()?);
                        }
                        "schema_version" => {
                            if schema_version.is_some() {
                                return Err(de::Error::duplicate_field("schema_version"));
                            }
                            schema_version = Some(map.next_value()?);
                        }
                        "x" => {
                            if x.is_some() {
                                return Err(de::Error::duplicate_field("x"));
                            }
                            x = Some(map.next_value()?);
                        }
                        "y" => {
                            if y.is_some() {
                                return Err(de::Error::duplicate_field("y"));
                            }
                            y = Some(map.next_value()?);
                        }
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["kind", "index", "schema_version", "x", "y"],
                            ));
                        }
                    }
                }
                let kind = kind.ok_or_else(|| de::Error::missing_field("kind"))?;
                match kind.as_str() {
                    "pick_card" => {
                        reject_extra(&schema_version, "pick_card", "schema_version")?;
                        reject_extra(&x, "pick_card", "x")?;
                        reject_extra(&y, "pick_card", "y")?;
                        Ok(ClientCommand::PickCard {
                            index: index.ok_or_else(|| de::Error::missing_field("index"))?,
                        })
                    }
                    "reroll_cards" => {
                        reject_extra(&index, "reroll_cards", "index")?;
                        reject_extra(&schema_version, "reroll_cards", "schema_version")?;
                        reject_extra(&x, "reroll_cards", "x")?;
                        reject_extra(&y, "reroll_cards", "y")?;
                        Ok(ClientCommand::RerollCards)
                    }
                    "skip_cards" => {
                        reject_extra(&index, "skip_cards", "index")?;
                        reject_extra(&schema_version, "skip_cards", "schema_version")?;
                        reject_extra(&x, "skip_cards", "x")?;
                        reject_extra(&y, "skip_cards", "y")?;
                        Ok(ClientCommand::SkipCards)
                    }
                    "banish_card" => {
                        reject_extra(&schema_version, "banish_card", "schema_version")?;
                        reject_extra(&x, "banish_card", "x")?;
                        reject_extra(&y, "banish_card", "y")?;
                        Ok(ClientCommand::BanishCard {
                            index: index.ok_or_else(|| de::Error::missing_field("index"))?,
                        })
                    }
                    "move_direction" => {
                        reject_extra(&index, "move_direction", "index")?;
                        let (x, y) = movement_fields::<A::Error>(schema_version, x, y)?;
                        ClientCommand::move_direction(x, y).map_err(de::Error::custom)
                    }
                    "move_analog" => {
                        reject_extra(&index, "move_analog", "index")?;
                        let (x, y) = movement_fields::<A::Error>(schema_version, x, y)?;
                        ClientCommand::move_analog(x, y).map_err(de::Error::custom)
                    }
                    "walk_to" => {
                        reject_extra(&index, "walk_to", "index")?;
                        let (x, y) = movement_fields::<A::Error>(schema_version, x, y)?;
                        ClientCommand::walk_to(x, y).map_err(de::Error::custom)
                    }
                    "stop_movement" => {
                        reject_extra(&index, "stop_movement", "index")?;
                        reject_extra(&x, "stop_movement", "x")?;
                        reject_extra(&y, "stop_movement", "y")?;
                        check_movement_schema::<A::Error>(schema_version)?;
                        Ok(ClientCommand::StopMovement)
                    }
                    other => Err(de::Error::unknown_variant(
                        other,
                        &[
                            "pick_card",
                            "reroll_cards",
                            "skip_cards",
                            "banish_card",
                            "move_direction",
                            "move_analog",
                            "walk_to",
                            "stop_movement",
                        ],
                    )),
                }
            }
        }

        deserializer.deserialize_map(ClientCommandVisitor)
    }
}

fn reject_extra<T, E: de::Error>(value: &Option<T>, kind: &str, field: &str) -> Result<(), E> {
    if value.is_some() {
        Err(E::custom(format!(
            "command `{kind}` does not take a {field} field"
        )))
    } else {
        Ok(())
    }
}

fn check_movement_schema<E: de::Error>(schema_version: Option<u32>) -> Result<(), E> {
    let version = schema_version.ok_or_else(|| E::missing_field("schema_version"))?;
    if version != NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION {
        return Err(E::custom(format!(
            "unsupported movement command schema version {version} (expected {NORMAL_MOVEMENT_COMMAND_SCHEMA_VERSION})"
        )));
    }
    Ok(())
}

fn movement_fields<E: de::Error>(
    schema_version: Option<u32>,
    x: Option<i32>,
    y: Option<i32>,
) -> Result<(i32, i32), E> {
    check_movement_schema::<E>(schema_version)?;
    let x = x.ok_or_else(|| E::missing_field("x"))?;
    let y = y.ok_or_else(|| E::missing_field("y"))?;
    Ok((x, y))
}

/// A canonical command envelope addressed to one session/generation/tick.
///
/// `id` is the explicit deduplication identity. `seq` is contiguous starting
/// at zero per `(session, target_tick)`; the controller owns admission and
/// semantic validation. `expected_ui_revision` is optional and bounded to the
/// JSON-safe integer range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandEnvelope {
    id: CommandId,
    session: SessionId,
    generation: GenerationId,
    target_tick: Tick,
    seq: u32,
    expected_ui_revision: Option<u64>,
    payload: ClientCommand,
}

impl<'de> Deserialize<'de> for CommandEnvelope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RawCommandEnvelope {
            id: CommandId,
            session: SessionId,
            generation: GenerationId,
            target_tick: Tick,
            seq: u32,
            expected_ui_revision: SafeOptionU64,
            payload: ClientCommand,
        }

        let raw: RawCommandEnvelope = deserialize_map_object!(
            deserializer,
            RawCommandEnvelope,
            {
                "id" => id: CommandId,
                "session" => session: SessionId,
                "generation" => generation: GenerationId,
                "target_tick" => target_tick: Tick,
                "seq" => seq: u32,
                "expected_ui_revision" => expected_ui_revision: SafeOptionU64,
                "payload" => payload: ClientCommand,
            }
        );
        Ok(Self {
            id: raw.id,
            session: raw.session,
            generation: raw.generation,
            target_tick: raw.target_tick,
            seq: raw.seq,
            expected_ui_revision: raw.expected_ui_revision.0,
            payload: raw.payload,
        })
    }
}

impl CommandEnvelope {
    /// Construct a structurally valid envelope. This does not assert command
    /// legality, target-tick ordering or UI revision freshness.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: CommandId,
        session: SessionId,
        generation: GenerationId,
        target_tick: Tick,
        seq: u32,
        expected_ui_revision: Option<u64>,
        payload: ClientCommand,
    ) -> Result<Self, NumericError> {
        if let Some(revision) = expected_ui_revision {
            check_u64(revision)?;
        }
        Ok(Self {
            id,
            session,
            generation,
            target_tick,
            seq,
            expected_ui_revision,
            payload,
        })
    }

    /// Deduplication identity for this command.
    pub const fn id(&self) -> CommandId {
        self.id
    }

    /// Session scope this command belongs to.
    pub const fn session(&self) -> SessionId {
        self.session
    }

    /// Authoritative lifecycle generation this command was built for.
    pub const fn generation(&self) -> GenerationId {
        self.generation
    }

    /// Tick boundary immediately before which this command is processed.
    pub const fn target_tick(&self) -> Tick {
        self.target_tick
    }

    /// Contiguous per-`(session, target_tick)` sequence number.
    pub const fn seq(&self) -> u32 {
        self.seq
    }

    /// Optional controller UI revision this command expects.
    pub const fn expected_ui_revision(&self) -> Option<u64> {
        self.expected_ui_revision
    }

    /// Canonical typed gameplay payload.
    pub const fn payload(&self) -> &ClientCommand {
        &self.payload
    }
}

/// Typed structural error from session-scoped command deduplication or
/// sequence ordering. Semantic legality belongs to the controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandSequenceError {
    /// Envelope session does not match this ledger's session scope.
    WrongSession {
        expected: SessionId,
        found: SessionId,
    },
    /// `CommandId` was already recorded in this session or appears twice in
    /// the candidate batch.
    DuplicateCommandId { id: CommandId },
    /// Sequence number is not the next contiguous value for its target tick.
    UnexpectedSeq {
        target_tick: Tick,
        expected: u32,
        actual: u32,
    },
    /// The per-tick `u32` sequence space is exhausted; it never wraps.
    SequenceOverflow { target_tick: Tick },
}

impl fmt::Display for CommandSequenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongSession { expected, found } => write!(
                f,
                "command session {} does not match ledger session {}",
                found.get(),
                expected.get()
            ),
            Self::DuplicateCommandId { id } => {
                write!(f, "duplicate command id {} in session scope", id.get())
            }
            Self::UnexpectedSeq {
                target_tick,
                expected,
                actual,
            } => write!(
                f,
                "command seq {actual} for tick {} is not the next contiguous value {expected}",
                target_tick.get()
            ),
            Self::SequenceOverflow { target_tick } => write!(
                f,
                "command sequence space exhausted for tick {}",
                target_tick.get()
            ),
        }
    }
}

impl std::error::Error for CommandSequenceError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NextSeq {
    Available(u32),
    Exhausted,
}

impl NextSeq {
    fn after(seq: u32) -> Self {
        match seq.checked_add(1) {
            Some(next) => Self::Available(next),
            None => Self::Exhausted,
        }
    }
}

/// Session-scoped command deduplication and per-`(session, target_tick)`
/// sequence-order primitive.
///
/// The controller records only commands it has fully validated and admitted;
/// `check_batch` is a non-mutating structural preflight and `record_batch` is
/// atomic (a rejected batch leaves the ledger unchanged). Duplicate
/// `CommandId`s within the session scope and non-contiguous `seq` values are
/// stable typed errors rather than silently de-duplicated actions.
///
/// This is an **admission ledger**: the controller records a batch here when
/// the batch is admitted (accepted into the pending command queue), including
/// admitted-but-not-yet-executed envelopes. On resumable load, saved pending
/// envelopes are already covered by the restored ledger and must not be
/// re-recorded through `record_batch` (that would be a duplicate rejection);
/// they execute from the pending queue.
///
/// The ledger serializes canonically as its [`CommandLedgerSnapshot`], which
/// preserves all admitted command ids and per-tick sequence cursors. An
/// exhausted `u32` sequence cursor is **not snapshottable** under the current
/// schema (there is no admitted-count/truncated-history metadata to validate
/// it): [`CommandLedger::snapshot`] and serialization return an explicit
/// [`CommandLedgerSnapshotError::UnsupportedExhaustedSequence`] before
/// emitting state. Restoring via [`CommandLedger::restore`] / serde
/// validates the snapshot; deserializing a ledger never starts empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLedger {
    session: SessionId,
    seen_ids: BTreeSet<CommandId>,
    next_seq: BTreeMap<Tick, NextSeq>,
}

impl CommandLedger {
    /// Start an empty ledger for one session scope.
    pub fn new(session: SessionId) -> Self {
        Self {
            session,
            seen_ids: BTreeSet::new(),
            next_seq: BTreeMap::new(),
        }
    }

    /// Session scope of this ledger.
    pub const fn session(&self) -> SessionId {
        self.session
    }

    /// Whether a command id has already been admitted in this session.
    pub fn contains_command_id(&self, id: CommandId) -> bool {
        self.seen_ids.contains(&id)
    }

    /// Next expected sequence number for a target tick.
    pub fn next_expected_seq(&self, target_tick: Tick) -> Result<u32, CommandSequenceError> {
        match self.next_seq.get(&target_tick).copied() {
            Some(NextSeq::Exhausted) => Err(CommandSequenceError::SequenceOverflow { target_tick }),
            Some(NextSeq::Available(next)) => Ok(next),
            None => Ok(0),
        }
    }

    /// Non-mutating preflight of a candidate batch's structural dedup/seq
    /// contract. The batch is evaluated in its given order.
    pub fn check_batch(&self, batch: &[CommandEnvelope]) -> Result<(), CommandSequenceError> {
        let mut batch_ids = BTreeSet::new();
        let mut next_by_tick: BTreeMap<Tick, NextSeq> = BTreeMap::new();

        for envelope in batch {
            if envelope.session() != self.session {
                return Err(CommandSequenceError::WrongSession {
                    expected: self.session,
                    found: envelope.session(),
                });
            }
            if self.seen_ids.contains(&envelope.id()) || !batch_ids.insert(envelope.id()) {
                return Err(CommandSequenceError::DuplicateCommandId { id: envelope.id() });
            }

            let current = next_by_tick
                .get(&envelope.target_tick())
                .copied()
                .or_else(|| self.next_seq.get(&envelope.target_tick()).copied())
                .unwrap_or(NextSeq::Available(0));

            match current {
                NextSeq::Exhausted => {
                    return Err(CommandSequenceError::SequenceOverflow {
                        target_tick: envelope.target_tick(),
                    });
                }
                NextSeq::Available(expected) => {
                    if envelope.seq() != expected {
                        return Err(CommandSequenceError::UnexpectedSeq {
                            target_tick: envelope.target_tick(),
                            expected,
                            actual: envelope.seq(),
                        });
                    }
                    next_by_tick.insert(envelope.target_tick(), NextSeq::after(envelope.seq()));
                }
            }
        }

        Ok(())
    }

    /// Atomically record an already-fully-admitted batch. On error no id or
    /// sequence state changes. The batch order is preserved for seq checking.
    pub fn record_batch(&mut self, batch: &[CommandEnvelope]) -> Result<(), CommandSequenceError> {
        self.check_batch(batch)?;
        for envelope in batch {
            self.seen_ids.insert(envelope.id());
            let current = self
                .next_seq
                .get(&envelope.target_tick())
                .copied()
                .unwrap_or(NextSeq::Available(0));
            // `check_batch` already proved the expected seq matches.
            debug_assert!(matches!(
                current,
                NextSeq::Available(expected) if expected == envelope.seq()
            ));
            self.next_seq
                .insert(envelope.target_tick(), NextSeq::after(envelope.seq()));
        }
        Ok(())
    }

    /// Canonical snapshot of this session-scoped deduplication/sequence state.
    ///
    /// It preserves the session, every admitted `CommandId` (executed or
    /// still pending) and the per-target-tick sequence cursors. Returns
    /// [`CommandLedgerSnapshotError::UnsupportedExhaustedSequence`] if any
    /// cursor is exhausted: exact admitted history for `u32::MAX + 1` commands
    /// is not representable/validated by the current snapshot schema, so such
    /// state must fail before serialization instead of pretending future dedup
    /// can be restored.
    pub fn snapshot(&self) -> Result<CommandLedgerSnapshot, CommandLedgerSnapshotError> {
        let mut seq_state = Vec::with_capacity(self.next_seq.len());
        for (&target_tick, next) in &self.next_seq {
            match next {
                NextSeq::Available(next) => seq_state.push(TickSequenceSnapshot::new(
                    target_tick,
                    NextSeqSnapshot::Available(*next),
                )),
                NextSeq::Exhausted => {
                    return Err(CommandLedgerSnapshotError::UnsupportedExhaustedSequence {
                        target_tick,
                    });
                }
            }
        }
        Ok(CommandLedgerSnapshot {
            session: self.session,
            seen_ids: self.seen_ids.iter().copied().collect(),
            seq_state,
        })
    }

    /// Validate and restore a ledger snapshot. Subsequent atomic admission
    /// continues from the preserved ids/sequence cursors; it never starts empty.
    /// Exhausted cursor state is rejected as unsupported.
    pub fn restore(snapshot: CommandLedgerSnapshot) -> Result<Self, CommandLedgerRestoreError> {
        snapshot.validate()?;
        let CommandLedgerSnapshot {
            session,
            seen_ids,
            seq_state,
        } = snapshot;
        let seen_ids = seen_ids.into_iter().collect();
        let mut next_seq = BTreeMap::new();
        for entry in seq_state {
            let next = match entry.next_seq {
                NextSeqSnapshot::Available(next) => NextSeq::Available(next),
                NextSeqSnapshot::Exhausted => {
                    return Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence {
                        target_tick: entry.target_tick,
                    });
                }
            };
            next_seq.insert(entry.target_tick, next);
        }
        Ok(Self {
            session,
            seen_ids,
            next_seq,
        })
    }

    /// Test-only internal setup to reach a real in-memory exhausted cursor
    /// without materializing `u32::MAX + 1` admissions. Snapshotting or saving
    /// such a ledger must fail as explicitly unsupported.
    #[cfg(test)]
    pub(crate) fn force_exhausted_tick_for_test(&mut self, target_tick: Tick, seen_id: CommandId) {
        self.seen_ids.insert(seen_id);
        self.next_seq.insert(target_tick, NextSeq::Exhausted);
    }

    /// Restore a snapshot that must belong to the expected session (for
    /// example, the preserved save `SessionId`). A snapshot from another
    /// session/stream is rejected instead of being adopted as new state.
    pub fn restore_for_session(
        snapshot: CommandLedgerSnapshot,
        expected: SessionId,
    ) -> Result<Self, CommandLedgerRestoreError> {
        if snapshot.session != expected {
            return Err(CommandLedgerRestoreError::SessionMismatch {
                expected,
                found: snapshot.session,
            });
        }
        Self::restore(snapshot)
    }
}

/// Failure to create or serialize a canonical [`CommandLedgerSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandLedgerSnapshotError {
    /// An exhausted per-tick sequence cursor cannot be represented in the
    /// current snapshot schema because exact admitted history for all
    /// `u32::MAX + 1` sequences is not carried. This state is explicitly
    /// unsupported for persistence until a versioned snapshot schema includes
    /// exact admitted-count/truncated-history metadata.
    UnsupportedExhaustedSequence { target_tick: Tick },
}

impl fmt::Display for CommandLedgerSnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedExhaustedSequence { target_tick } => write!(
                f,
                "unsupported exhausted sequence cursor for tick {}: exact admitted history cannot be represented by this snapshot schema",
                target_tick.get()
            ),
        }
    }
}

impl std::error::Error for CommandLedgerSnapshotError {}

/// Failure to validate or restore a canonical [`CommandLedgerSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandLedgerRestoreError {
    /// The snapshot belongs to a different session/stream than expected.
    SessionMismatch {
        expected: SessionId,
        found: SessionId,
    },
    /// The same `CommandId` appears more than once in the seen-id history.
    DuplicateCommandId { id: CommandId },
    /// Seen command ids are not in canonical ascending order.
    CommandIdsOutOfOrder {
        previous: CommandId,
        found: CommandId,
    },
    /// Two sequence entries target the same tick.
    DuplicateSequenceTick { target_tick: Tick },
    /// Sequence entries are not in canonical ascending tick order.
    SequenceEntriesOutOfOrder { previous: Tick, found: Tick },
    /// Seen command ids do not account for the implied admitted sequence
    /// count from the per-tick cursors.
    SequenceCountMismatch {
        seen_ids: usize,
        implied_commands: u64,
    },
    /// An exhausted per-tick sequence cursor cannot be validated or restored
    /// by the current snapshot schema (no exact admitted-history metadata).
    UnsupportedExhaustedSequence { target_tick: Tick },
}

impl fmt::Display for CommandLedgerRestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionMismatch { expected, found } => write!(
                f,
                "command ledger session {} does not match expected session {}",
                found.get(),
                expected.get()
            ),
            Self::DuplicateCommandId { id } => {
                write!(f, "command id {} appears more than once", id.get())
            }
            Self::CommandIdsOutOfOrder { previous, found } => write!(
                f,
                "command id {} is out of order after {}",
                found.get(),
                previous.get()
            ),
            Self::DuplicateSequenceTick { target_tick } => {
                write!(f, "duplicate sequence entry for tick {}", target_tick.get())
            }
            Self::SequenceEntriesOutOfOrder { previous, found } => write!(
                f,
                "sequence entry tick {} is out of order after {}",
                found.get(),
                previous.get()
            ),
            Self::SequenceCountMismatch {
                seen_ids,
                implied_commands,
            } => write!(
                f,
                "seen command ids ({seen_ids}) do not account for sequence state ({implied_commands} implied commands)"
            ),
            Self::UnsupportedExhaustedSequence { target_tick } => write!(
                f,
                "unsupported exhausted sequence cursor for tick {}: exact admitted history cannot be represented by this snapshot schema",
                target_tick.get()
            ),
        }
    }
}

impl std::error::Error for CommandLedgerRestoreError {}

impl From<CommandLedgerSnapshotError> for CommandLedgerRestoreError {
    fn from(error: CommandLedgerSnapshotError) -> Self {
        match error {
            CommandLedgerSnapshotError::UnsupportedExhaustedSequence { target_tick } => {
                Self::UnsupportedExhaustedSequence { target_tick }
            }
        }
    }
}

/// Serializable next-sequence cursor for one target tick.
///
/// JSON form: `{"available":<0..=u32::MAX>}`. `Available(0)` represents a
/// tick with no admitted commands yet and round-trips unchanged (it is
/// equivalent to an absent cursor).
///
/// `Exhausted` is retained only to recognize that explicit unsupported state
/// during parsing/validation: snapshot creation, validation, serialization
/// and restore reject it with `UnsupportedExhaustedSequence`. It is never
/// emitted by a valid snapshot and must not be reinterpreted as `Available(0)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextSeqSnapshot {
    /// Next contiguous sequence number to admit.
    Available(u32),
    /// The per-tick `u32` sequence space is exhausted (unsupported for
    /// snapshot persistence under the current schema).
    Exhausted,
}

impl NextSeqSnapshot {
    /// Whether this cursor has exhausted its sequence bound.
    pub const fn is_exhausted(self) -> bool {
        matches!(self, Self::Exhausted)
    }

    /// Return the next available sequence, or `None` when exhausted.
    pub const fn available(self) -> Option<u32> {
        match self {
            Self::Available(next) => Some(next),
            Self::Exhausted => None,
        }
    }
}

impl Serialize for NextSeqSnapshot {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Available(next) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("available", next)?;
                map.end()
            }
            Self::Exhausted => Err(<S::Error as serde::ser::Error>::custom(
                "unsupported exhausted sequence cursor: exact admitted history cannot be represented by this snapshot schema",
            )),
        }
    }
}

impl<'de> Deserialize<'de> for NextSeqSnapshot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct NextSeqVisitor;

        impl<'de> Visitor<'de> for NextSeqVisitor {
            type Value = NextSeqSnapshot;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "`{\"available\": <next_seq>}` (the explicit `\"exhausted\"` marker is parsed only so snapshot validation can reject it as unsupported)",
                )
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                if value == "exhausted" {
                    Ok(NextSeqSnapshot::Exhausted)
                } else {
                    Err(E::unknown_variant(value, &["exhausted"]))
                }
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let key = match map.next_key::<String>()? {
                    Some(key) => key,
                    None => return Err(de::Error::invalid_length(0, &self)),
                };
                if key != "available" {
                    return Err(de::Error::unknown_field(&key, &["available"]));
                }
                let raw = map.next_value::<u64>()?;
                check_u64(raw).map_err(de::Error::custom)?;
                let next = u32::try_from(raw)
                    .map_err(|_| de::Error::custom("next_seq overflows u32 range"))?;
                if map.next_key::<String>()?.is_some() {
                    return Err(de::Error::custom(
                        "next_seq object must contain only the `available` field",
                    ));
                }
                Ok(NextSeqSnapshot::Available(next))
            }
        }

        deserializer.deserialize_any(NextSeqVisitor)
    }
}

/// Canonical serializable sequence cursor for one target tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TickSequenceSnapshot {
    target_tick: Tick,
    next_seq: NextSeqSnapshot,
}

impl TickSequenceSnapshot {
    /// Construct a per-tick sequence cursor value (validated by
    /// [`CommandLedgerSnapshot::new`] when part of a ledger snapshot).
    pub const fn new(target_tick: Tick, next_seq: NextSeqSnapshot) -> Self {
        Self {
            target_tick,
            next_seq,
        }
    }

    /// Target tick boundary this cursor belongs to.
    pub const fn target_tick(self) -> Tick {
        self.target_tick
    }

    /// Next-sequence cursor for the target tick.
    pub const fn next_seq(self) -> NextSeqSnapshot {
        self.next_seq
    }
}

impl<'de> Deserialize<'de> for TickSequenceSnapshot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RawTickSequenceSnapshot {
            target_tick: Tick,
            next_seq: NextSeqSnapshot,
        }

        let raw: RawTickSequenceSnapshot = deserialize_map_object!(
            deserializer,
            RawTickSequenceSnapshot,
            {
                "target_tick" => target_tick: Tick,
                "next_seq" => next_seq: NextSeqSnapshot,
            }
        );
        Ok(Self::new(raw.target_tick, raw.next_seq))
    }
}

/// Canonical serializable snapshot of a [`CommandLedger`].
///
/// JSON form: `{"session":N,"seen_ids":[id,...],"seq_state":[{"target_tick":N,"next_seq":...},...]}`.
/// `seen_ids` are ascending unique ids; `seq_state` is ascending by target
/// tick with unique cursor entries. Only `NextSeqSnapshot::Available` cursors
/// are valid; `Exhausted` is rejected as explicitly unsupported because the
/// schema cannot carry the exact admitted history needed to validate it.
/// Restoring validates ordering, exact history accounting (`seen_ids.len()`
/// must equal the sum of the admitted per-tick sequence counts) and then
/// reconstructs the ledger so later atomic dedup/sequence admission continues
/// instead of silently starting empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandLedgerSnapshot {
    session: SessionId,
    seen_ids: Vec<CommandId>,
    seq_state: Vec<TickSequenceSnapshot>,
}

impl CommandLedgerSnapshot {
    /// Validate raw snapshot parts and produce a canonical snapshot.
    pub fn new(
        session: SessionId,
        seen_ids: Vec<CommandId>,
        seq_state: Vec<TickSequenceSnapshot>,
    ) -> Result<Self, CommandLedgerRestoreError> {
        let snapshot = Self {
            session,
            seen_ids,
            seq_state,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    /// Session scope preserved by this snapshot.
    pub const fn session(&self) -> SessionId {
        self.session
    }

    /// Accepted command ids in canonical ascending order.
    pub fn seen_ids(&self) -> &[CommandId] {
        &self.seen_ids
    }

    /// Per-target-tick sequence cursors in canonical ascending tick order.
    pub fn seq_state(&self) -> &[TickSequenceSnapshot] {
        &self.seq_state
    }

    fn validate(&self) -> Result<(), CommandLedgerRestoreError> {
        let mut previous_id: Option<CommandId> = None;
        for &id in &self.seen_ids {
            if let Some(previous) = previous_id {
                if id == previous {
                    return Err(CommandLedgerRestoreError::DuplicateCommandId { id });
                }
                if id < previous {
                    return Err(CommandLedgerRestoreError::CommandIdsOutOfOrder {
                        previous,
                        found: id,
                    });
                }
            }
            previous_id = Some(id);
        }

        let mut previous_tick: Option<Tick> = None;
        let mut available_sum: u64 = 0;
        for entry in &self.seq_state {
            if let Some(previous) = previous_tick {
                if entry.target_tick == previous {
                    return Err(CommandLedgerRestoreError::DuplicateSequenceTick {
                        target_tick: entry.target_tick,
                    });
                }
                if entry.target_tick < previous {
                    return Err(CommandLedgerRestoreError::SequenceEntriesOutOfOrder {
                        previous,
                        found: entry.target_tick,
                    });
                }
            }
            previous_tick = Some(entry.target_tick);
            match entry.next_seq {
                NextSeqSnapshot::Available(next) => {
                    available_sum = available_sum.saturating_add(u64::from(next));
                }
                NextSeqSnapshot::Exhausted => {
                    return Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence {
                        target_tick: entry.target_tick,
                    });
                }
            }
        }

        if available_sum != self.seen_ids.len() as u64 {
            return Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: self.seen_ids.len(),
                implied_commands: available_sum,
            });
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for CommandLedgerSnapshot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RawCommandLedgerSnapshot {
            session: SessionId,
            seen_ids: Vec<CommandId>,
            seq_state: Vec<TickSequenceSnapshot>,
        }

        let raw: RawCommandLedgerSnapshot = deserialize_map_object!(
            deserializer,
            RawCommandLedgerSnapshot,
            {
                "session" => session: SessionId,
                "seen_ids" => seen_ids: Vec<CommandId>,
                "seq_state" => seq_state: Vec<TickSequenceSnapshot>,
            }
        );
        Self::new(raw.session, raw.seen_ids, raw.seq_state).map_err(D::Error::custom)
    }
}

impl Serialize for CommandLedger {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let snapshot = self
            .snapshot()
            .map_err(<S::Error as serde::ser::Error>::custom)?;
        snapshot.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CommandLedger {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let snapshot = CommandLedgerSnapshot::deserialize(deserializer)?;
        Self::restore(snapshot).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(raw: u64) -> SessionId {
        SessionId::new(raw).unwrap()
    }

    fn generation(raw: u32) -> GenerationId {
        GenerationId::new(raw)
    }

    fn tick(raw: u64) -> Tick {
        Tick::new(raw).unwrap()
    }

    fn command_id(raw: u64) -> CommandId {
        CommandId::new(raw).unwrap()
    }

    fn envelope(
        id: u64,
        session_id: SessionId,
        generation_id: GenerationId,
        target_tick: Tick,
        seq: u32,
        payload: ClientCommand,
    ) -> CommandEnvelope {
        CommandEnvelope::new(
            command_id(id),
            session_id,
            generation_id,
            target_tick,
            seq,
            None,
            payload,
        )
        .unwrap()
    }

    #[test]
    fn envelope_preserves_all_fields_and_rejects_unsafe_ui_revision() {
        let env = CommandEnvelope::new(
            command_id(42),
            session(7),
            generation(3),
            tick(9),
            2,
            Some(11),
            ClientCommand::PickCard { index: 1 },
        )
        .unwrap();
        assert_eq!(env.id(), command_id(42));
        assert_eq!(env.session(), session(7));
        assert_eq!(env.generation(), generation(3));
        assert_eq!(env.target_tick(), tick(9));
        assert_eq!(env.seq(), 2);
        assert_eq!(env.expected_ui_revision(), Some(11));
        assert_eq!(env.payload(), &ClientCommand::PickCard { index: 1 });

        assert_eq!(
            CommandEnvelope::new(
                command_id(1),
                session(1),
                generation(0),
                tick(1),
                0,
                Some(crate::MAX_SAFE_INTEGER + 1),
                ClientCommand::RerollCards,
            ),
            Err(NumericError::AboveMaxSafeInteger)
        );
    }

    #[test]
    fn envelope_serialization_is_deterministic_ordered_and_bounded() {
        let env = CommandEnvelope::new(
            command_id(42),
            session(7),
            generation(3),
            tick(9),
            2,
            Some(11),
            ClientCommand::PickCard { index: 1 },
        )
        .unwrap();
        let encoded = serde_json::to_string(&env).unwrap();
        assert_eq!(
            encoded,
            r#"{"id":42,"session":7,"generation":3,"target_tick":9,"seq":2,"expected_ui_revision":11,"payload":{"kind":"pick_card","index":1}}"#
        );
        assert_eq!(serde_json::to_string(&env).unwrap(), encoded);
        let decoded: CommandEnvelope = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, env);

        // None revision is explicit null, not omitted.
        let plain = envelope(
            1,
            session(1),
            generation(0),
            tick(1),
            0,
            ClientCommand::SkipCards,
        );
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":null,"payload":{"kind":"skip_cards"}}"#
        );

        // Unsafe/fractional/string revision and unknown payload kinds fail.
        for bad in [
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":9007199254740992,"payload":{"kind":"skip_cards"}}"#,
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":1.5,"payload":{"kind":"skip_cards"}}"#,
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":-1,"payload":{"kind":"skip_cards"}}"#,
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":"1","payload":{"kind":"skip_cards"}}"#,
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":null,"payload":{"kind":"unimplemented_action"}}"#,
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":null,"payload":{"kind":"reroll_cards","extra":1}}"#,
            r#"{"id":1,"session":1,"generation":0,"target_tick":1,"seq":0,"expected_ui_revision":null,"payload":{"kind":"reroll_cards"},"extra":1}"#,
        ] {
            assert!(
                serde_json::from_str::<CommandEnvelope>(bad).is_err(),
                "envelope must reject {bad}"
            );
        }
    }

    #[test]
    fn duplicate_commands_and_sequence_order_are_stable_rejections() {
        let s = session(1);
        let g = generation(0);
        let t = tick(1);
        let mut ledger = CommandLedger::new(s);
        assert_eq!(ledger.next_expected_seq(t), Ok(0));

        let first = envelope(10, s, g, t, 0, ClientCommand::PickCard { index: 0 });
        let second = envelope(11, s, g, t, 1, ClientCommand::SkipCards);

        ledger.check_batch(std::slice::from_ref(&first)).unwrap();
        assert!(ledger.seen_ids.is_empty(), "check is non-mutating");
        ledger
            .record_batch(&[first.clone(), second.clone()])
            .unwrap();
        assert!(ledger.contains_command_id(command_id(10)));
        assert!(ledger.contains_command_id(command_id(11)));
        assert_eq!(ledger.next_expected_seq(t), Ok(2));

        // Duplicate already seen command id is a stable typed rejection, even
        // with an otherwise valid seq; the ledger does not change.
        let duplicate = envelope(10, s, g, t, 2, ClientCommand::PickCard { index: 0 });
        let before = ledger.clone();
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&duplicate)),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(10) })
        );
        assert_eq!(
            ledger.record_batch(std::slice::from_ref(&duplicate)),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(10) })
        );
        assert_eq!(ledger, before);

        // Duplicate id within the same candidate batch.
        let a = envelope(20, s, g, t, 2, ClientCommand::RerollCards);
        let b = envelope(20, s, g, t, 3, ClientCommand::RerollCards);
        assert_eq!(
            ledger.check_batch(&[a, b]),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(20) })
        );

        // Wrong session.
        let wrong_session = envelope(30, session(2), g, t, 2, ClientCommand::RerollCards);
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&wrong_session)),
            Err(CommandSequenceError::WrongSession {
                expected: s,
                found: session(2),
            })
        );

        // Sequence gap and duplicate seq are explicit errors.
        let gap = envelope(31, s, g, t, 5, ClientCommand::RerollCards);
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&gap)),
            Err(CommandSequenceError::UnexpectedSeq {
                target_tick: t,
                expected: 2,
                actual: 5,
            })
        );
        let old_seq = envelope(32, s, g, t, 1, ClientCommand::RerollCards);
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&old_seq)),
            Err(CommandSequenceError::UnexpectedSeq {
                target_tick: t,
                expected: 2,
                actual: 1,
            })
        );

        // All-or-nothing: a batch whose last envelope is bad records nothing.
        let good = envelope(40, s, g, t, 2, ClientCommand::PickCard { index: 2 });
        let bad = envelope(41, s, g, t, 4, ClientCommand::PickCard { index: 2 });
        let before = ledger.clone();
        assert!(ledger.record_batch(&[good.clone(), bad]).is_err());
        assert_eq!(ledger, before);

        // A second admitted batch for the same tick continues contiguous seq.
        ledger.record_batch(std::slice::from_ref(&good)).unwrap();
        assert_eq!(ledger.next_expected_seq(t), Ok(3));

        // A different target tick has its own zero-based sequencer.
        let other_tick = envelope(50, s, g, tick(2), 0, ClientCommand::RerollCards);
        ledger
            .record_batch(std::slice::from_ref(&other_tick))
            .unwrap();
        assert_eq!(ledger.next_expected_seq(tick(2)), Ok(1));
    }

    #[test]
    fn new_session_ledger_starts_empty() {
        let s1 = session(1);
        let s2 = session(2);
        let g = generation(0);
        let t = tick(1);
        let mut old = CommandLedger::new(s1);
        old.record_batch(&[envelope(1, s1, g, t, 0, ClientCommand::RerollCards)])
            .unwrap();

        let fresh = CommandLedger::new(s2);
        assert!(!fresh.contains_command_id(command_id(1)));
        assert_eq!(fresh.next_expected_seq(t), Ok(0));
        // Same CommandId value is valid in a genuinely new session scope.
        assert!(
            fresh
                .check_batch(&[envelope(1, s2, g, t, 0, ClientCommand::RerollCards)])
                .is_ok()
        );
    }

    #[test]
    fn sequence_overflow_is_typed_never_wraps() {
        let s = session(1);
        let g = generation(0);
        let t = tick(1);
        let mut ledger = CommandLedger {
            session: s,
            seen_ids: BTreeSet::new(),
            next_seq: BTreeMap::from([(t, NextSeq::Available(u32::MAX))]),
        };

        let last = envelope(1, s, g, t, u32::MAX, ClientCommand::PickCard { index: 0 });
        ledger.check_batch(std::slice::from_ref(&last)).unwrap();
        ledger.record_batch(std::slice::from_ref(&last)).unwrap();
        assert_eq!(
            ledger.next_expected_seq(t),
            Err(CommandSequenceError::SequenceOverflow { target_tick: t })
        );

        let extra = envelope(2, s, g, t, u32::MAX, ClientCommand::PickCard { index: 0 });
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&extra)),
            Err(CommandSequenceError::SequenceOverflow { target_tick: t })
        );
        let before = ledger.clone();
        assert_eq!(
            ledger.record_batch(std::slice::from_ref(&extra)),
            Err(CommandSequenceError::SequenceOverflow { target_tick: t })
        );
        assert_eq!(ledger, before);
        // Another tick still has a fresh sequencer.
        assert_eq!(ledger.next_expected_seq(tick(2)), Ok(0));

        // An exhausted in-memory ledger is not snapshottable: it fails
        // explicitly before any state is serialized.
        assert_eq!(
            ledger.snapshot(),
            Err(CommandLedgerSnapshotError::UnsupportedExhaustedSequence { target_tick: t })
        );
        assert!(serde_json::to_string(&ledger).is_err());
    }

    #[test]
    fn command_ledger_snapshot_roundtrip_preserves_dedup_and_sequence() {
        let s = session(1);
        let g = generation(0);
        let t1 = tick(1);
        let t2 = tick(2);
        let mut ledger = CommandLedger::new(s);
        ledger
            .record_batch(&[
                envelope(10, s, g, t1, 0, ClientCommand::PickCard { index: 0 }),
                envelope(11, s, g, t1, 1, ClientCommand::SkipCards),
            ])
            .unwrap();
        ledger
            .record_batch(&[envelope(12, s, g, t2, 0, ClientCommand::RerollCards)])
            .unwrap();

        let expected_json = r#"{"session":1,"seen_ids":[10,11,12],"seq_state":[{"target_tick":1,"next_seq":{"available":2}},{"target_tick":2,"next_seq":{"available":1}}]}"#;
        assert_eq!(
            serde_json::to_string(&ledger.snapshot().unwrap()).unwrap(),
            expected_json
        );
        assert_eq!(serde_json::to_string(&ledger).unwrap(), expected_json);

        // A saved snapshot/ledger parses and restores without losing history.
        let snapshot: CommandLedgerSnapshot = serde_json::from_str(expected_json).unwrap();
        assert_eq!(snapshot.session(), s);
        assert_eq!(snapshot.seen_ids().len(), 3);
        assert_eq!(snapshot.seq_state().len(), 2);
        let mut restored = CommandLedger::restore(snapshot.clone()).unwrap();
        assert_eq!(restored, ledger);
        let decoded: CommandLedger = serde_json::from_str(expected_json).unwrap();
        assert_eq!(decoded, ledger);

        // Already-seen CommandIds remain stable rejections after resume, even
        // when presented with an otherwise-valid next sequence.
        let replay_id_10 = envelope(10, s, g, t1, 2, ClientCommand::PickCard { index: 0 });
        assert_eq!(
            restored.check_batch(std::slice::from_ref(&replay_id_10)),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(10) })
        );
        let replay_id_12 = envelope(12, s, g, t2, 1, ClientCommand::RerollCards);
        assert_eq!(
            restored.record_batch(std::slice::from_ref(&replay_id_12)),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(12) })
        );

        // Sequence state continues where the save left it, and future ticks
        // still start from zero.
        assert_eq!(restored.next_expected_seq(t1), Ok(2));
        assert_eq!(restored.next_expected_seq(t2), Ok(1));
        assert_eq!(restored.next_expected_seq(tick(3)), Ok(0));
        let old_seq = envelope(15, s, g, t1, 1, ClientCommand::SkipCards);
        assert_eq!(
            restored.check_batch(std::slice::from_ref(&old_seq)),
            Err(CommandSequenceError::UnexpectedSeq {
                target_tick: t1,
                expected: 2,
                actual: 1,
            })
        );
        let next_t1 = envelope(13, s, g, t1, 2, ClientCommand::PickCard { index: 1 });
        let future_t3 = envelope(14, s, g, tick(3), 0, ClientCommand::RerollCards);
        restored.record_batch(&[next_t1, future_t3]).unwrap();
        assert_eq!(restored.next_expected_seq(t1), Ok(3));
        assert_eq!(restored.next_expected_seq(tick(3)), Ok(1));

        // Restoring a snapshot for a different expected session is a typed
        // mismatch, not a silent reset into a new stream.
        assert_eq!(
            CommandLedger::restore_for_session(snapshot, session(2)),
            Err(CommandLedgerRestoreError::SessionMismatch {
                expected: session(2),
                found: s,
            })
        );
    }

    #[test]
    fn command_ledger_exhausted_cursor_is_runtime_error_but_unsupported_for_snapshot() {
        let s = session(1);
        let g = generation(0);
        let t1 = tick(1);
        let t2 = tick(2);
        let mut ledger = CommandLedger {
            session: s,
            seen_ids: BTreeSet::new(),
            next_seq: BTreeMap::from([(t1, NextSeq::Available(u32::MAX))]),
        };
        let last = envelope(1, s, g, t1, u32::MAX, ClientCommand::PickCard { index: 0 });
        ledger.record_batch(std::slice::from_ref(&last)).unwrap();
        assert_eq!(
            ledger.next_expected_seq(t1),
            Err(CommandSequenceError::SequenceOverflow { target_tick: t1 })
        );

        // Real runtime sequence overflow remains typed and never wraps.
        let extra = envelope(2, s, g, t1, u32::MAX, ClientCommand::PickCard { index: 0 });
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&extra)),
            Err(CommandSequenceError::SequenceOverflow { target_tick: t1 })
        );
        let before = ledger.clone();
        assert_eq!(
            ledger.record_batch(std::slice::from_ref(&extra)),
            Err(CommandSequenceError::SequenceOverflow { target_tick: t1 })
        );
        assert_eq!(ledger, before);
        // Replaying the exhausted tick's seen id is still a duplicate error.
        let replay = envelope(1, s, g, t1, 0, ClientCommand::PickCard { index: 0 });
        assert_eq!(
            ledger.check_batch(std::slice::from_ref(&replay)),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(1) })
        );
        // Other ticks remain usable in memory; the exhausted tick still blocks
        // snapshotting the whole ledger, regardless of later activity.
        let other = envelope(3, s, g, t2, 0, ClientCommand::RerollCards);
        ledger.record_batch(std::slice::from_ref(&other)).unwrap();
        assert_eq!(ledger.next_expected_seq(t2), Ok(1));
        assert_eq!(
            ledger.snapshot(),
            Err(CommandLedgerSnapshotError::UnsupportedExhaustedSequence { target_tick: t1 })
        );
        assert!(
            serde_json::to_string(&ledger).is_err(),
            "exhausted cursor must fail before serialization"
        );
        assert!(
            serde_json::to_string(&TickSequenceSnapshot::new(t1, NextSeqSnapshot::Exhausted))
                .is_err(),
            "an exhausted cursor entry must not serialize"
        );
        assert!(serde_json::to_string(&NextSeqSnapshot::Exhausted).is_err());
        assert_eq!(NextSeqSnapshot::Exhausted.available(), None);

        // Fabricated/exhausted snapshots are rejected with explicit
        // Unsupported errors: seen_id=1 + exhausted, empty + exhausted, and a
        // mixed extra available cursor + exhausted cursor.
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1)],
                vec![TickSequenceSnapshot::new(t1, NextSeqSnapshot::Exhausted)]
            ),
            Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence { target_tick: t1 })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![],
                vec![TickSequenceSnapshot::new(t1, NextSeqSnapshot::Exhausted)]
            ),
            Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence { target_tick: t1 })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1)],
                vec![
                    TickSequenceSnapshot::new(t2, NextSeqSnapshot::Exhausted),
                    TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(1))
                ]
            ),
            Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence { target_tick: t2 })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1)],
                vec![
                    TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(1)),
                    TickSequenceSnapshot::new(t2, NextSeqSnapshot::Exhausted)
                ]
            ),
            Err(CommandLedgerRestoreError::UnsupportedExhaustedSequence { target_tick: t2 })
        );

        let exhausted_json = r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":"exhausted"}]}"#;
        let parse_error = serde_json::from_str::<CommandLedgerSnapshot>(exhausted_json)
            .expect_err("seen_id 1 plus exhausted cursor must be rejected");
        assert!(
            parse_error
                .to_string()
                .contains("unsupported exhausted sequence cursor"),
            "unexpected parse error: {parse_error}"
        );
        assert!(serde_json::from_str::<CommandLedger>(exhausted_json).is_err());
        assert!(
            serde_json::from_str::<CommandLedgerSnapshot>(
                r#"{"session":1,"seen_ids":[],"seq_state":[{"target_tick":1,"next_seq":"exhausted"}]}"#
            )
            .is_err()
        );
        let mixed_exhausted_json = r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":1}},{"target_tick":2,"next_seq":"exhausted"}]}"#;
        assert!(serde_json::from_str::<CommandLedgerSnapshot>(mixed_exhausted_json).is_err());
        assert!(
            serde_json::from_str::<CommandLedgerSnapshot>(
                r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":"exhausted"}],"extra":1}"#
            )
            .is_err()
        );
    }

    #[test]
    fn command_ledger_snapshot_validation_rejects_malformed_state() {
        let s = session(1);
        let t1 = tick(1);
        let t2 = tick(2);
        let avail = |n: u32| TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(n));

        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(2), command_id(1)],
                vec![TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(2))]
            ),
            Err(CommandLedgerRestoreError::CommandIdsOutOfOrder {
                previous: command_id(2),
                found: command_id(1),
            })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1), command_id(1)],
                vec![TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(2))]
            ),
            Err(CommandLedgerRestoreError::DuplicateCommandId { id: command_id(1) })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1), command_id(2)],
                vec![
                    TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(1)),
                    TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(1)),
                ]
            ),
            Err(CommandLedgerRestoreError::DuplicateSequenceTick { target_tick: t1 })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1), command_id(2)],
                vec![
                    TickSequenceSnapshot::new(t2, NextSeqSnapshot::Available(1)),
                    TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(1)),
                ]
            ),
            Err(CommandLedgerRestoreError::SequenceEntriesOutOfOrder {
                previous: t2,
                found: t1,
            })
        );
        // `Available(0)` is a legitimate explicit zero cursor (equivalent to
        // an absent future tick), but it must still match exact history.
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1)],
                vec![TickSequenceSnapshot::new(t1, NextSeqSnapshot::Available(0))]
            ),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 1,
                implied_commands: 0,
            })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(s, vec![command_id(1)], vec![avail(2)]),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 1,
                implied_commands: 2,
            })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1)],
                vec![
                    avail(1),
                    TickSequenceSnapshot::new(t2, NextSeqSnapshot::Available(1))
                ]
            ),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 1,
                implied_commands: 2,
            })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(s, vec![command_id(1), command_id(2)], vec![avail(1)]),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 2,
                implied_commands: 1,
            })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(s, vec![command_id(1)], vec![]),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 1,
                implied_commands: 0,
            })
        );
        assert_eq!(
            CommandLedgerSnapshot::new(s, vec![], vec![avail(1)]),
            Err(CommandLedgerRestoreError::SequenceCountMismatch {
                seen_ids: 0,
                implied_commands: 1,
            })
        );

        // Empty history is the valid initial state; future ticks and ids work.
        let empty = CommandLedgerSnapshot::new(s, vec![], vec![]).unwrap();
        let restored = CommandLedger::restore(empty).unwrap();
        assert_eq!(restored.next_expected_seq(t1), Ok(0));
        assert!(!restored.contains_command_id(command_id(1)));

        // Regular snapshots preserve an explicit Available(0) cursor and the
        // initial/future zero behavior without reinterpreting it.
        let zero_tick = tick(9);
        let zero_snapshot = CommandLedgerSnapshot::new(
            s,
            vec![],
            vec![TickSequenceSnapshot::new(
                zero_tick,
                NextSeqSnapshot::Available(0),
            )],
        )
        .unwrap();
        let zero_json = r#"{"session":1,"seen_ids":[],"seq_state":[{"target_tick":9,"next_seq":{"available":0}}]}"#;
        assert_eq!(serde_json::to_string(&zero_snapshot).unwrap(), zero_json);
        let mut zero_restored = CommandLedger::restore(zero_snapshot).unwrap();
        assert_eq!(zero_restored.next_expected_seq(zero_tick), Ok(0));
        assert_eq!(serde_json::to_string(&zero_restored).unwrap(), zero_json);
        let zero_env = envelope(
            1,
            s,
            generation(0),
            zero_tick,
            0,
            ClientCommand::RerollCards,
        );
        zero_restored
            .record_batch(std::slice::from_ref(&zero_env))
            .unwrap();
        assert_eq!(zero_restored.next_expected_seq(zero_tick), Ok(1));
        assert_eq!(restored.next_expected_seq(zero_tick), Ok(0));

        // Parser tampering: unsafe/out-of-sequence entries, invalid/overflow
        // next_seq bounds, unknown fields/variants and wrong shapes.
        for bad in [
            r#"{"session":1,"seen_ids":[9007199254740992],"seq_state":[]}"#,
            r#"{"session":1,"seen_ids":[-1],"seq_state":[]}"#,
            r#"{"session":9007199254740992,"seen_ids":[],"seq_state":[]}"#,
            r#"{"session":1,"seen_ids":[2,1],"seq_state":[{"target_tick":1,"next_seq":{"available":2}}]}"#,
            r#"{"session":1,"seen_ids":[1,1],"seq_state":[{"target_tick":1,"next_seq":{"available":2}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":0}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":2}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":4294967296}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":9007199254740992}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":-1}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":1.5}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":2,"extra":1}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"exhausted":null}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":"available"}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":2}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":2,"next_seq":{"available":1}},{"target_tick":1,"next_seq":{"available":1}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":9007199254740992,"next_seq":{"available":1}}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":1},"extra":1}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":"exhausted"}],"extra":1}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":"exhausted","extra":1}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":"exhausted"}]}"#,
            r#"{"session":1,"seen_ids":[1],"seq_state":[{"target_tick":1,"next_seq":{"available":1}},{"target_tick":2,"next_seq":"exhausted"}]}"#,
            r#"{"session":1,"seen_ids":[],"seq_state":[{"target_tick":1,"next_seq":"exhausted"}]}"#,
            r#"{"session":1,"seen_ids":[1]}"#,
            r#"{"session":1,"seq_state":[]}"#,
            r#"[1,[],[]]"#,
        ] {
            assert!(
                serde_json::from_str::<CommandLedgerSnapshot>(bad).is_err(),
                "snapshot must reject {bad}"
            );
            assert!(
                serde_json::from_str::<CommandLedger>(bad).is_err(),
                "ledger must reject {bad}"
            );
        }
    }
}
