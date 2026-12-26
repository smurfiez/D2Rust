//! Stable presentation identity types.
//!
//! These identifiers are lifecycle metadata only. They are never Bevy handles,
//! pointer addresses or gameplay outcomes.

use core::fmt;

/// A session is a single command stream. A genuinely new game (or an explicit
/// abandonment of the prior stream) allocates a fresh session. A resumable load
/// preserves the saved session and generation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

impl SessionId {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Authoritative lifecycle generation within a session.
///
/// Only simulation lifecycle transitions (new act/class/remount or world
/// replacement) increment it. Renderer-local resets never do.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenerationId(pub u32);

impl GenerationId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Stable presentation identity. Slots are allocated monotonically within one
/// generation and are never reused within that generation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PresentationEntityId {
    pub slot: u32,
    pub generation: GenerationId,
}

impl PresentationEntityId {
    pub const fn new(slot: u32, generation: GenerationId) -> Self {
        Self { slot, generation }
    }

    /// Ordering key within one generation. Cross-generation comparisons must be
    /// rejected before ordering slots.
    pub const fn slot(self) -> u32 {
        self.slot
    }

    pub const fn generation(self) -> GenerationId {
        self.generation
    }
}

impl fmt::Display for PresentationEntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.generation.0, self.slot)
    }
}

/// Exact snapshot identity. `seq` starts at 1 for each generation and increases
/// by exactly one for every published frame, including empty frames and
/// keyframes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnapshotId {
    pub session: SessionId,
    pub generation: GenerationId,
    pub seq: u64,
}

impl SnapshotId {
    pub const fn new(session: SessionId, generation: GenerationId, seq: u64) -> Self {
        Self {
            session,
            generation,
            seq,
        }
    }

    /// The next snapshot in the same session and generation.
    pub fn next(self) -> Result<Self, SnapshotSequenceError> {
        let next_seq = self
            .seq
            .checked_add(1)
            .ok_or(SnapshotSequenceError::Exhausted)?;
        Ok(Self {
            seq: next_seq,
            ..self
        })
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "session {} generation {} seq {}",
            self.session.0, self.generation.0, self.seq
        )
    }
}

/// Post-step simulation boundary. `Tick(0)` is the initial state; successful
/// step `N` ends at `Tick(N)`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tick(pub u64);

impl Tick {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Rational tick duration metadata for presentation transport. Simulation code
/// acts on ticks directly; this value is never accumulated as a floating delta.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct TickDuration {
    pub numerator: u32,
    pub denominator: u32,
}

impl TickDuration {
    pub const fn new(numerator: u32, denominator: u32) -> Self {
        Self {
            numerator,
            denominator,
        }
    }

    pub const fn is_valid(self) -> bool {
        self.numerator != 0 && self.denominator != 0
    }
}

/// Pinned reference cadence: one tick is 1/30 second.
pub const CANONICAL_TICK_DURATION: TickDuration = TickDuration::new(1, 30);

/// Errors from identity/sequence arithmetic.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SnapshotSequenceError {
    /// Snapshot sequence numbers are exhausted; wrapping or reuse is forbidden.
    Exhausted,
}

impl fmt::Display for SnapshotSequenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "snapshot sequence exhausted")
    }
}

impl std::error::Error for SnapshotSequenceError {}

/// Errors from presentation entity slot allocation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EntityIdError {
    /// All 2^32 slots of the generation were allocated.
    SlotExhausted,
    /// Generation must increase on reset; stale or repeated generations are rejected.
    GenerationNotIncreasing {
        current: GenerationId,
        requested: GenerationId,
    },
    /// The allocation request named a generation other than the allocator's.
    WrongGeneration {
        current: GenerationId,
        requested: GenerationId,
    },
}

impl fmt::Display for EntityIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SlotExhausted => write!(f, "presentation entity slot space exhausted"),
            Self::GenerationNotIncreasing { current, requested } => write!(
                f,
                "generation must increase from {} to {}",
                current.0, requested.0
            ),
            Self::WrongGeneration { current, requested } => write!(
                f,
                "allocator belongs to generation {}, not {}",
                current.0, requested.0
            ),
        }
    }
}

impl std::error::Error for EntityIdError {}

/// Monotonic slot allocator for one generation. It never reuses a slot; a
/// generation reset starts a new slot sequence because the generation is part
/// of every [`PresentationEntityId`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotAllocator {
    generation: GenerationId,
    next_slot: u64,
}

impl SlotAllocator {
    pub fn new(generation: GenerationId) -> Self {
        Self {
            generation,
            next_slot: 0,
        }
    }

    pub const fn generation(&self) -> GenerationId {
        self.generation
    }

    /// Next slot high-water mark to be allocated. Includes retired/tombstone
    /// slots so a checkpoint/restore cannot reuse an old slot.
    pub const fn next_slot(&self) -> u64 {
        self.next_slot
    }

    /// Restore an allocator from a validated high-water mark. Callers must not
    /// lower the mark below any slot ever used in this generation.
    pub const fn from_next_slot(generation: GenerationId, next_slot: u64) -> Self {
        Self {
            generation,
            next_slot,
        }
    }

    /// Allocate the next slot in this generation. Returns a typed error rather
    /// than wrapping after `u32::MAX`.
    pub fn allocate(
        &mut self,
        generation: GenerationId,
    ) -> Result<PresentationEntityId, EntityIdError> {
        if generation != self.generation {
            return Err(EntityIdError::WrongGeneration {
                current: self.generation,
                requested: generation,
            });
        }
        if self.next_slot > u64::from(u32::MAX) {
            return Err(EntityIdError::SlotExhausted);
        }
        let slot = self.next_slot as u32;
        self.next_slot += 1;
        Ok(PresentationEntityId::new(slot, generation))
    }

    /// Move to a strictly newer generation and restart the slot sequence. Old
    /// IDs remain distinguishable by their generation component.
    pub fn reset_for_generation(
        &mut self,
        new_generation: GenerationId,
    ) -> Result<(), EntityIdError> {
        if new_generation <= self.generation {
            return Err(EntityIdError::GenerationNotIncreasing {
                current: self.generation,
                requested: new_generation,
            });
        }
        self.generation = new_generation;
        self.next_slot = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_next_is_exact_and_overflow_is_typed() {
        let id = SnapshotId::new(SessionId(7), GenerationId(2), 1);
        assert_eq!(
            id.next().unwrap(),
            SnapshotId::new(SessionId(7), GenerationId(2), 2)
        );
        let max = SnapshotId::new(SessionId(7), GenerationId(2), u64::MAX);
        assert_eq!(max.next(), Err(SnapshotSequenceError::Exhausted));
    }

    #[test]
    fn slots_are_monotonic_within_a_generation_and_reset_only_on_increment() {
        let mut allocator = SlotAllocator::new(GenerationId(1));
        let a = allocator.allocate(GenerationId(1)).unwrap();
        let b = allocator.allocate(GenerationId(1)).unwrap();
        assert_eq!(a, PresentationEntityId::new(0, GenerationId(1)));
        assert_eq!(b, PresentationEntityId::new(1, GenerationId(1)));
        assert!(a != b);

        assert_eq!(
            allocator.allocate(GenerationId(2)),
            Err(EntityIdError::WrongGeneration {
                current: GenerationId(1),
                requested: GenerationId(2),
            })
        );
        assert_eq!(
            allocator.reset_for_generation(GenerationId(1)),
            Err(EntityIdError::GenerationNotIncreasing {
                current: GenerationId(1),
                requested: GenerationId(1),
            })
        );
        allocator.reset_for_generation(GenerationId(2)).unwrap();
        let c = allocator.allocate(GenerationId(2)).unwrap();
        assert_eq!(c, PresentationEntityId::new(0, GenerationId(2)));
        assert!(c != a, "generation makes the old slot unambiguous");
    }

    #[test]
    fn slot_overflow_is_explicit() {
        let mut allocator = SlotAllocator {
            generation: GenerationId(3),
            next_slot: u64::from(u32::MAX),
        };
        let last = allocator.allocate(GenerationId(3)).unwrap();
        assert_eq!(last.slot, u32::MAX);
        assert_eq!(
            allocator.allocate(GenerationId(3)),
            Err(EntityIdError::SlotExhausted)
        );
    }
}
