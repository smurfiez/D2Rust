//! Canonical command envelopes and session-scoped sequence/dedup primitives.
//!
//! This module owns structure only: exact IDs, target-tick envelope shape,
//! session-scoped duplicate-command detection and contiguous per-tick `seq`
//! ordering. Semantic command legality, target-tick admission policy,
//! expected-UI-revision comparison and game-state mutation belong to the
//! authoritative controller in `d2s-sim`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::ids::{CommandId, GenerationId, SessionId};
use crate::numeric::{NumericError, check_u64, safe_option_u64, safe_u32};
use crate::time::Tick;

/// Typed canonical gameplay command payload accepted from a host/projection.
///
/// Gate 1 defines the evidenced card-draft actions from the current reference
/// (`levelUp` screen: pick / reroll / skip / banish). Other command families
/// (movement intent, potion, gear, town/shop, etc.) are not invented here;
/// unknown payload variants must fail explicitly during deserialization or
/// controller validation. `index` is zero-based into the current offered
/// hand; range and state legality belong to the controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientCommand {
    /// Choose the offered card at zero-based `index`.
    PickCard { index: u8 },
    /// Reroll the current card offer.
    RerollCards,
    /// Skip the current card offer.
    SkipCards,
    /// Banish the offered card at zero-based `index`.
    BanishCard { index: u8 },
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
                        other => {
                            return Err(de::Error::unknown_field(other, &["kind", "index"]));
                        }
                    }
                }
                let kind = kind.ok_or_else(|| de::Error::missing_field("kind"))?;
                match kind.as_str() {
                    "pick_card" => Ok(ClientCommand::PickCard {
                        index: index.ok_or_else(|| de::Error::missing_field("index"))?,
                    }),
                    "reroll_cards" => {
                        reject_index(&index, "reroll_cards")?;
                        Ok(ClientCommand::RerollCards)
                    }
                    "skip_cards" => {
                        reject_index(&index, "skip_cards")?;
                        Ok(ClientCommand::SkipCards)
                    }
                    "banish_card" => Ok(ClientCommand::BanishCard {
                        index: index.ok_or_else(|| de::Error::missing_field("index"))?,
                    }),
                    other => Err(de::Error::unknown_variant(
                        other,
                        &["pick_card", "reroll_cards", "skip_cards", "banish_card"],
                    )),
                }
            }
        }

        deserializer.deserialize_map(ClientCommandVisitor)
    }
}

fn reject_index<E: de::Error>(index: &Option<u8>, kind: &str) -> Result<(), E> {
    if index.is_some() {
        Err(E::custom(format!(
            "command `{kind}` does not take an index field"
        )))
    } else {
        Ok(())
    }
}

/// A canonical command envelope addressed to one session/generation/tick.
///
/// `id` is the explicit deduplication identity. `seq` is contiguous starting
/// at zero per `(session, target_tick)`; the controller owns admission and
/// semantic validation. `expected_ui_revision` is optional and bounded to the
/// JSON-safe integer range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandEnvelope {
    id: CommandId,
    session: SessionId,
    generation: GenerationId,
    target_tick: Tick,
    #[serde(with = "safe_u32")]
    seq: u32,
    #[serde(with = "safe_option_u64")]
    expected_ui_revision: Option<u64>,
    payload: ClientCommand,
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
    }
}
