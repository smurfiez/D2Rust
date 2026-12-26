//! Stable identity newtypes and the generation-scoped presentation slot allocator.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::numeric::{NumericError, check_u64, next_u32, next_u64, safe_u32, safe_u64};

/// Identity of a game/session lifetime.
///
/// A fresh game or load gets a new `SessionId`; resuming an existing save
/// preserves its `SessionId` and `GenerationId` so pending saved commands are
/// not treated as stale. Values are bounded to the exact JSON-safe integer
/// range and overflow is a typed error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(u64);

impl SessionId {
    /// Construct a session identity from a bounded raw value.
    pub fn new(raw: u64) -> Result<Self, NumericError> {
        check_u64(raw).map(Self)
    }

    /// Return the raw bounded identity.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Allocate the next session identity, rejecting overflow instead of wrapping.
    pub fn checked_next(self) -> Result<Self, NumericError> {
        next_u64(self.0).map(Self)
    }
}

impl From<SessionId> for u64 {
    fn from(id: SessionId) -> Self {
        id.0
    }
}

impl Serialize for SessionId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        safe_u64::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for SessionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = safe_u64::deserialize(deserializer)?;
        Self::new(raw).map_err(D::Error::custom)
    }
}

/// Identity of a command for session-scoped deduplication.
///
/// `CommandId`s are unique within a session scope. A duplicate id is a stable
/// rejection/idempotent-return decision owned by the controller; this type
/// only guarantees exact, non-wrapping identity values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommandId(u64);

impl CommandId {
    /// Construct a command identity from a bounded raw value.
    pub fn new(raw: u64) -> Result<Self, NumericError> {
        check_u64(raw).map(Self)
    }

    /// Return the raw bounded identity.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Allocate the next command identity, rejecting overflow instead of wrapping.
    pub fn checked_next(self) -> Result<Self, NumericError> {
        next_u64(self.0).map(Self)
    }
}

impl From<CommandId> for u64 {
    fn from(id: CommandId) -> Self {
        id.0
    }
}

impl Serialize for CommandId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        safe_u64::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for CommandId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = safe_u64::deserialize(deserializer)?;
        Self::new(raw).map_err(D::Error::custom)
    }
}

/// Authoritative lifecycle generation.
///
/// The controller increments `GenerationId` only on authoritative simulation
/// lifecycle transitions (new act/class/remount or world replacement). A
/// renderer-local reset/context loss cannot increment it. The raw `u32` is
/// exact in JSON; overflow is still checked explicitly at increments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenerationId(u32);

impl GenerationId {
    /// Construct a generation identity from any `u32` value.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Return the raw generation number.
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Increment the generation, rejecting `u32::MAX` overflow.
    pub fn checked_next(self) -> Result<Self, NumericError> {
        next_u32(self.0).map(Self)
    }
}

impl From<GenerationId> for u32 {
    fn from(id: GenerationId) -> Self {
        id.0
    }
}

impl Serialize for GenerationId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        safe_u32::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for GenerationId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = safe_u32::deserialize(deserializer)?;
        Ok(Self(raw))
    }
}

/// Presentation identity for an entity lifetime.
///
/// The pair is lifecycle metadata, never a Bevy handle or pointer address.
/// The canonical wire shape is `{ "slot": u32, "generation": u32 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationEntityId {
    #[serde(with = "safe_u32")]
    pub slot: u32,
    pub generation: GenerationId,
}

impl PresentationEntityId {
    /// Construct a presentation id value.
    pub const fn new(slot: u32, generation: GenerationId) -> Self {
        Self { slot, generation }
    }
}

/// Failure of generation-scoped presentation slot allocation or retirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotAllocationError {
    /// All `u32` slots in the current generation have been allocated.
    SlotExhausted,
    /// The id belongs to another generation.
    GenerationMismatch,
    /// The slot was never allocated in the current generation.
    UnknownSlot,
    /// The slot was already retired in the current generation.
    AlreadyRetired,
    /// The generation counter cannot be incremented again.
    GenerationOverflow,
    /// A generation transition must advance by exactly one.
    GenerationNotNext {
        expected: GenerationId,
        found: GenerationId,
    },
}

impl fmt::Display for SlotAllocationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SlotExhausted => write!(f, "presentation slot allocator exhausted"),
            Self::GenerationMismatch => {
                write!(f, "presentation entity belongs to another generation")
            }
            Self::UnknownSlot => write!(
                f,
                "presentation slot was never allocated in this generation"
            ),
            Self::AlreadyRetired => write!(f, "presentation slot is already retired"),
            Self::GenerationOverflow => write!(f, "generation counter overflow"),
            Self::GenerationNotNext { expected, found } => {
                write!(
                    f,
                    "generation reset expected {} but received {}",
                    expected.get(),
                    found.get()
                )
            }
        }
    }
}

impl std::error::Error for SlotAllocationError {}

/// Monotonic, generation-scoped allocator for [`PresentationEntityId`]s.
///
/// Slots are allocated monotonically starting at 0 and are never reused
/// within a generation. Retired slots remain as tombstones until the
/// controller performs an authoritative generation reset; only then may a
/// slot value be allocated again, and the new `GenerationId` keeps old and new
/// identities unambiguous. Overflow is a typed allocation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationSlotAllocator {
    generation: GenerationId,
    /// Number of slots allocated so far: valid slots are `0..allocated_limit`.
    /// Kept as `u64` so exhaustion at `u32::MAX + 1` is representable.
    allocated_limit: u64,
    retired: BTreeSet<u32>,
}

impl PresentationSlotAllocator {
    /// Start a fresh allocator for an authoritative generation.
    pub fn new(generation: GenerationId) -> Self {
        Self {
            generation,
            allocated_limit: 0,
            retired: BTreeSet::new(),
        }
    }

    /// Current generation of every id allocated here.
    pub const fn generation(&self) -> GenerationId {
        self.generation
    }

    /// Number of slots allocated in this generation, including retired ones.
    pub const fn allocated_count(&self) -> u64 {
        self.allocated_limit
    }

    /// Number of tombstoned (retired) slots retained for this generation.
    pub fn retired_count(&self) -> usize {
        self.retired.len()
    }

    /// Allocate the next monotonic slot in the current generation.
    pub fn allocate(&mut self) -> Result<PresentationEntityId, SlotAllocationError> {
        if self.allocated_limit > u64::from(u32::MAX) {
            return Err(SlotAllocationError::SlotExhausted);
        }
        let slot = self.allocated_limit as u32;
        self.allocated_limit += 1;
        Ok(PresentationEntityId::new(slot, self.generation))
    }

    /// Mark a previously allocated live slot retired without freeing it for reuse.
    pub fn retire(&mut self, id: PresentationEntityId) -> Result<(), SlotAllocationError> {
        if id.generation != self.generation {
            return Err(SlotAllocationError::GenerationMismatch);
        }
        if u64::from(id.slot) >= self.allocated_limit {
            return Err(SlotAllocationError::UnknownSlot);
        }
        if !self.retired.insert(id.slot) {
            return Err(SlotAllocationError::AlreadyRetired);
        }
        Ok(())
    }

    /// Whether the id is a retired tombstone in the current generation.
    pub fn is_retired(&self, id: PresentationEntityId) -> bool {
        id.generation == self.generation && self.retired.contains(&id.slot)
    }

    /// Advance to the next authoritative generation, clearing tombstones and
    /// restarting slot allocation. The next generation must be exactly
    /// `current + 1`; overflow is a typed error.
    pub fn reset_generation(
        &mut self,
        next: GenerationId,
    ) -> Result<GenerationId, SlotAllocationError> {
        let expected = self
            .generation
            .checked_next()
            .map_err(|_| SlotAllocationError::GenerationOverflow)?;
        if next != expected {
            return Err(SlotAllocationError::GenerationNotNext {
                expected,
                found: next,
            });
        }
        self.generation = next;
        self.allocated_limit = 0;
        self.retired.clear();
        Ok(next)
    }

    #[cfg(test)]
    fn with_allocated_limit_for_test(
        generation: GenerationId,
        allocated_limit: u64,
        retired: impl IntoIterator<Item = u32>,
    ) -> Self {
        Self {
            generation,
            allocated_limit,
            retired: retired.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::MAX_SAFE_INTEGER;

    #[test]
    fn ids_are_bounded_and_checked_for_overflow() {
        let session = SessionId::new(MAX_SAFE_INTEGER).expect("bound accepted");
        assert_eq!(session.get(), MAX_SAFE_INTEGER);
        assert_eq!(
            SessionId::new(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(
            session.checked_next(),
            Err(NumericError::Overflow),
            "session allocation never wraps"
        );
        assert_eq!(
            SessionId::new(0)
                .expect("zero valid")
                .checked_next()
                .unwrap()
                .get(),
            1
        );

        let command = CommandId::new(MAX_SAFE_INTEGER).expect("bound accepted");
        assert_eq!(command.checked_next(), Err(NumericError::Overflow));
        assert_eq!(
            CommandId::new(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );

        let generation = GenerationId::new(u32::MAX);
        assert_eq!(generation.checked_next(), Err(NumericError::Overflow));
        assert_eq!(GenerationId::new(0).checked_next().unwrap().get(), 1);
    }

    #[test]
    fn id_json_rejects_unsafe_negative_fractional_and_string_values() {
        assert_eq!(
            serde_json::from_str::<SessionId>("9007199254740991")
                .unwrap()
                .get(),
            MAX_SAFE_INTEGER
        );
        for bad in ["9007199254740992", "9007199254740993", "-1", "1.5", "\"7\""] {
            assert!(
                serde_json::from_str::<SessionId>(bad).is_err(),
                "SessionId must reject {bad}"
            );
            assert!(
                serde_json::from_str::<CommandId>(bad).is_err(),
                "CommandId must reject {bad}"
            );
        }
        for bad in ["4294967296", "-1", "1.5", "\"1\""] {
            assert!(
                serde_json::from_str::<GenerationId>(bad).is_err(),
                "GenerationId must reject {bad}"
            );
        }
        assert_eq!(
            serde_json::to_string(&SessionId::new(5).unwrap()).unwrap(),
            "5"
        );
    }

    #[test]
    fn presentation_slots_are_monotonic_and_never_reused_within_generation() {
        let gen0 = GenerationId::new(0);
        let mut allocator = PresentationSlotAllocator::new(gen0);

        let first = allocator.allocate().unwrap();
        let second = allocator.allocate().unwrap();
        assert_eq!(first, PresentationEntityId::new(0, gen0));
        assert_eq!(second, PresentationEntityId::new(1, gen0));
        assert_eq!(allocator.allocated_count(), 2);

        allocator.retire(first).unwrap();
        assert!(allocator.is_retired(first));
        assert_eq!(allocator.retired_count(), 1);
        assert_eq!(
            allocator.retire(first),
            Err(SlotAllocationError::AlreadyRetired)
        );

        let third = allocator.allocate().unwrap();
        assert_eq!(third, PresentationEntityId::new(2, gen0));
        assert_ne!(third.slot, first.slot, "retired slot is never reused");

        assert_eq!(
            allocator.retire(PresentationEntityId::new(99, gen0)),
            Err(SlotAllocationError::UnknownSlot)
        );
        assert_eq!(
            allocator.retire(PresentationEntityId::new(0, GenerationId::new(7))),
            Err(SlotAllocationError::GenerationMismatch)
        );
    }

    #[test]
    fn generation_reset_clears_tombstones_and_rejects_non_next_generation() {
        let mut allocator = PresentationSlotAllocator::new(GenerationId::new(3));
        let old = allocator.allocate().unwrap();
        allocator.retire(old).unwrap();

        assert_eq!(
            allocator.reset_generation(GenerationId::new(5)),
            Err(SlotAllocationError::GenerationNotNext {
                expected: GenerationId::new(4),
                found: GenerationId::new(5),
            })
        );
        assert_eq!(allocator.generation(), GenerationId::new(3));
        assert!(allocator.is_retired(old));

        let next_gen = GenerationId::new(4);
        assert_eq!(allocator.reset_generation(next_gen), Ok(next_gen));
        assert!(!allocator.is_retired(old));
        assert_eq!(allocator.retired_count(), 0);
        assert_eq!(allocator.allocated_count(), 0);

        // Old identity stays distinguishable by generation; slot 0 may restart.
        let fresh = allocator.allocate().unwrap();
        assert_eq!(fresh, PresentationEntityId::new(0, next_gen));
        assert_ne!(fresh, old);
        assert_eq!(
            allocator.retire(old),
            Err(SlotAllocationError::GenerationMismatch)
        );
        assert!(allocator.retire(fresh).is_ok());
    }

    #[test]
    fn slot_and_generation_overflows_are_typed_errors() {
        let max_gen = GenerationId::new(u32::MAX);
        let mut allocator = PresentationSlotAllocator::new(max_gen);
        assert_eq!(
            allocator.reset_generation(GenerationId::new(0)),
            Err(SlotAllocationError::GenerationOverflow)
        );

        let mut exhausted = PresentationSlotAllocator::with_allocated_limit_for_test(
            GenerationId::new(0),
            u64::from(u32::MAX) + 1,
            [],
        );
        assert_eq!(
            exhausted.allocate(),
            Err(SlotAllocationError::SlotExhausted)
        );

        let mut last_slot = PresentationSlotAllocator::with_allocated_limit_for_test(
            GenerationId::new(0),
            u64::from(u32::MAX),
            [],
        );
        let last = last_slot.allocate().expect("last u32 slot is allocatable");
        assert_eq!(last.slot, u32::MAX);
        assert_eq!(
            last_slot.allocate(),
            Err(SlotAllocationError::SlotExhausted)
        );
    }

    #[test]
    fn presentation_entity_id_serializes_deterministically() {
        let id = PresentationEntityId::new(7, GenerationId::new(2));
        assert_eq!(
            serde_json::to_string(&id).unwrap(),
            r#"{"slot":7,"generation":2}"#
        );
        let parsed: PresentationEntityId =
            serde_json::from_str(r#"{"slot":7,"generation":2}"#).unwrap();
        assert_eq!(parsed, id);
        assert!(serde_json::from_str::<PresentationEntityId>(r#"{"slot":7}"#).is_err());
        assert!(
            serde_json::from_str::<PresentationEntityId>(r#"{"slot":7,"generation":2,"extra":1}"#)
                .is_err()
        );
    }
}
