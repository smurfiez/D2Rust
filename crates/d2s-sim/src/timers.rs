//! Deterministic timer queue with tick-phase and timer-phase typestates.
//!
//! Scheduling contract (mirrors the reference `schedule`/`runTimers` shape without importing code):
//! - Due selection is **insertion order among all entries with `due_tick <= now_tick`**, matching
//!   the reference `world.timers.filter(t => t.at <= world.time)` over an append-only array. A
//!   timer due later that was inserted earlier than another timer due sooner still runs first
//!   when both are due at the phase tick. Expiry is inclusive (`due_tick <= now_tick`).
//! - The global insertion `seq` is monotonic and never reused; active entries are kept in `seq`
//!   order (append at tail). `has_due` uses a cached earliest deadline so ordinary non-due tick
//!   checks stay O(1).
//! - Before/after the timer phase, callers hold a [`TickPhaseGuard`] from
//!   [`TimerQueue::tick_phase`]; `schedule` appends to the active queue and a timer due at the
//!   upcoming timer phase can run there.
//! - During the timer phase, callers hold a [`TimerPhaseGuard`] from
//!   [`TimerQueue::start_timer_phase`]. Due entries are withdrawn one at a time via
//!   [`TimerPhaseGuard::next_due`] in active insertion order. `schedule` on this guard inserts
//!   into a **deferred** buffer; those entries are appended to the active queue only when the
//!   guard is dropped, so a timer scheduled from inside the timer phase (even with
//!   `due_tick <= now_tick`) waits for the next timer phase rather than running in the current
//!   one, and existing future entries keep their earlier insertion order.
//!
//! Type-level phase check: the two guard types expose different operations and both mutably borrow
//! the queue, so safe Rust code cannot obtain a `tick_phase` guard while a timer-phase guard is
//! live, cannot call `next_due` outside a timer-phase guard, and scheduling through the timer-phase
//! guard can only reach the deferred path.
//!
//! The `compile_fail` doctest below pins only that borrow/typestate rule (that the code fails to
//! compile); it cannot prove at compile time which runtime method a type-erased caller chooses.
//! Runtime phase tokens and the controller's single timer-phase entry point remain the actual
//! state-machine discipline. This is a prototype queue, not a proof system.
//!
//! ```compile_fail
//! use d2s_sim::{Tick, TimerQueue};
//! let mut queue: TimerQueue<u32> = TimerQueue::new();
//! let mut phase = queue.start_timer_phase(Tick::ZERO);
//! let _tick_phase = queue.tick_phase();
//! let _ = phase.next_due();
//! ```

use std::fmt;
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::ids::{MAX_SAFE_INTEGER, NumericError, Tick, TimerId};

/// Typed timer bookkeeping errors; overflow never wraps or reuses an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerError {
    TickOverflow,
    IdOverflow,
    SequenceOverflow,
}

impl From<NumericError> for TimerError {
    fn from(_: NumericError) -> TimerError {
        TimerError::TickOverflow
    }
}

impl fmt::Display for TimerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimerError::TickOverflow => f.write_str("timer due tick overflow"),
            TimerError::IdOverflow => f.write_str("timer id overflow"),
            TimerError::SequenceOverflow => f.write_str("timer insertion sequence overflow"),
        }
    }
}

impl std::error::Error for TimerError {}

/// A scheduled timer entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimerEntry<A> {
    pub id: TimerId,
    pub due: Tick,
    /// Global insertion sequence, monotonic and never reused; active due entries are withdrawn
    /// in this insertion order (not sorted by due tick).
    pub seq: u64,
    pub payload: A,
}

/// Deterministic timer queue kept in insertion order (`seq` ascending), with a cached earliest
/// active deadline for `has_due`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimerQueue<A> {
    active: Vec<TimerEntry<A>>,
    deferred: Vec<TimerEntry<A>>,
    min_active_due: Option<Tick>,
    next_seq: u64,
    next_id: u64,
}

impl<A> Default for TimerQueue<A> {
    fn default() -> Self {
        TimerQueue::new()
    }
}

impl<A> TimerQueue<A> {
    pub fn new() -> TimerQueue<A> {
        TimerQueue {
            active: Vec::new(),
            deferred: Vec::new(),
            min_active_due: None,
            next_seq: 0,
            next_id: 0,
        }
    }
}

impl<A: Clone> TimerQueue<A> {
    /// Number of active (not deferred) scheduled entries.
    pub fn active_len(&self) -> usize {
        self.active.len()
    }

    /// Number of entries waiting in the deferred buffer (non-zero only during a timer phase).
    pub fn deferred_len(&self) -> usize {
        self.deferred.len()
    }

    /// Total scheduled entries not yet fired.
    pub fn pending_len(&self) -> usize {
        self.active.len() + self.deferred.len()
    }

    /// True when there are active entries due at or before `now` (exclusive of deferred entries).
    /// O(1) via the cached earliest active deadline.
    pub fn has_due(&self, now: Tick) -> bool {
        self.min_active_due.is_some_and(|min_due| min_due <= now)
    }

    /// Earliest due tick among active entries (excluding deferred entries), if any.
    pub fn earliest_active_due(&self) -> Option<Tick> {
        self.min_active_due
    }

    /// Validate invariants required after loading saved timer state.
    ///
    /// A resumable save is only taken between ticks, so no deferred entries may exist. Active
    /// entries must be in insertion (`seq`) order with monotonic ids below the next counters,
    /// ids/sequences unique, and the cached earliest deadline must match the active entries.
    pub(crate) fn validate_saved(&self) -> Result<(), &'static str> {
        if !self.deferred.is_empty() {
            return Err("saved timer queue has deferred entries outside a timer phase");
        }
        if self.next_seq != self.next_id {
            return Err("saved timer queue id and sequence counters disagree");
        }
        if self.next_seq > MAX_SAFE_INTEGER || self.next_id > MAX_SAFE_INTEGER {
            return Err("saved timer queue counters exceed the exact safe-integer bound");
        }
        let mut previous_seq: Option<u64> = None;
        let mut previous_id: Option<u64> = None;
        let mut min_due: Option<Tick> = None;
        for entry in &self.active {
            if entry.seq >= self.next_seq {
                return Err("saved timer insertion sequence is not below the next counter");
            }
            if entry.id.get() >= self.next_id {
                return Err("saved timer id is not below the next counter");
            }
            if let Some(previous) = previous_seq
                && entry.seq <= previous
            {
                return Err("saved timer queue is not in strictly ascending insertion order");
            }
            if let Some(previous) = previous_id
                && entry.id.get() <= previous
            {
                return Err("saved timer ids are not in strictly ascending order");
            }
            previous_seq = Some(entry.seq);
            previous_id = Some(entry.id.get());
            note_due(&mut min_due, entry.due);
        }
        if min_due != self.min_active_due {
            return Err("saved timer queue earliest due metadata disagrees with active entries");
        }
        Ok(())
    }

    /// Validate saved timer state and each active entry's semantic payload constraints.
    ///
    /// The queue structure is checked by [`Self::validate_saved`]; `check_entry` additionally
    /// validates effect semantics equivalent to construction (no zero-amount silent effects,
    /// representable due tick + delay) for the simulation's `GameTimer` payload.
    pub(crate) fn validate_saved_with(
        &self,
        mut check_entry: impl FnMut(&TimerEntry<A>) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        self.validate_saved()?;
        for entry in &self.active {
            check_entry(entry)?;
        }
        Ok(())
    }

    /// Test-only override of the monotonic counters to reach near-limit scheduling boundaries
    /// without materializing billions of entries.
    #[cfg(test)]
    pub(crate) fn set_next_counters_for_test(&mut self, next: u64) {
        self.next_id = next;
        self.next_seq = next;
    }

    /// Test-only read access to the monotonic `(next_id, next_seq)` counters.
    #[cfg(test)]
    pub(crate) fn next_counters_for_test(&self) -> (u64, u64) {
        (self.next_id, self.next_seq)
    }

    /// Enter the ordinary tick phase where scheduling targets the active queue.
    ///
    /// Only one phase guard can exist at a time because each mutably borrows the queue.
    pub fn tick_phase(&mut self) -> TickPhaseGuard<'_, A> {
        TickPhaseGuard {
            queue: self,
            _phase: PhantomData,
        }
    }

    /// Enter the timer phase at `now` where due entries fire and new scheduling is deferred.
    pub fn start_timer_phase(&mut self, now: Tick) -> TimerPhaseGuard<'_, A> {
        TimerPhaseGuard {
            queue: self,
            now,
            _phase: PhantomData,
        }
    }

    /// Allocate the next monotonic id/sequence entry.
    ///
    /// Both counters share the canonical JSON-safe integer bound (`MAX_SAFE_INTEGER`): a queue
    /// with next counter `MAX_SAFE_INTEGER` is still loadable/exportable, but scheduling would
    /// increment it past the safe bound, so it is rejected *before* either counter, the active
    /// queue, the deferred buffer or any caller/RNG state is mutated. Exhaustion is a typed
    /// error, never clamped or wrapped.
    fn make_entry(&mut self, due: Tick, payload: A) -> Result<TimerEntry<A>, TimerError> {
        if self.next_id >= MAX_SAFE_INTEGER {
            return Err(TimerError::IdOverflow);
        }
        if self.next_seq >= MAX_SAFE_INTEGER {
            return Err(TimerError::SequenceOverflow);
        }
        let id = TimerId::new(self.next_id);
        let seq = self.next_seq;
        self.next_id += 1;
        self.next_seq += 1;
        Ok(TimerEntry {
            id,
            due,
            seq,
            payload,
        })
    }
}

fn note_due(min_due: &mut Option<Tick>, due: Tick) {
    if min_due.is_none_or(|current| due < current) {
        *min_due = Some(due);
    }
}

/// Phase token for ordinary tick code (before/after a timer phase).
#[derive(Debug)]
pub struct TickPhaseMarker;

/// Phase token for the active timer phase.
#[derive(Debug)]
pub struct TimerPhaseMarker;

/// Guard for the ordinary tick phase. Scheduling here enters the active queue and may be due at
/// the upcoming timer phase.
#[derive(Debug)]
pub struct TickPhaseGuard<'a, A> {
    queue: &'a mut TimerQueue<A>,
    _phase: PhantomData<TickPhaseMarker>,
}

impl<A: Clone> TickPhaseGuard<'_, A> {
    /// Schedule an entry in the active queue. Due expiry is inclusive at the stated tick.
    pub fn schedule(&mut self, due: Tick, payload: A) -> Result<TimerId, TimerError> {
        let entry = self.queue.make_entry(due, payload)?;
        let id = entry.id;
        note_due(&mut self.queue.min_active_due, entry.due);
        debug_assert!(
            self.queue
                .active
                .last()
                .is_none_or(|last| last.seq < entry.seq)
        );
        self.queue.active.push(entry);
        Ok(id)
    }
}

/// Guard for the active timer phase. Due entries can only be withdrawn here; scheduling goes to
/// the deferred buffer and becomes visible only after this guard is dropped.
#[derive(Debug)]
pub struct TimerPhaseGuard<'a, A> {
    queue: &'a mut TimerQueue<A>,
    now: Tick,
    _phase: PhantomData<TimerPhaseMarker>,
}

impl<A: Clone> TimerPhaseGuard<'_, A> {
    /// Withdraw the next due entry in `(due, seq)` order, or `None` when no active entry is due at
    /// or before this phase's tick. Entries scheduled via this guard are never returned here.
    pub fn next_due(&mut self) -> Option<TimerEntry<A>> {
        let index = self
            .queue
            .active
            .iter()
            .position(|entry| entry.due <= self.now)?;
        let entry = self.queue.active.remove(index);
        if self.queue.min_active_due == Some(entry.due) {
            self.queue.min_active_due = self.queue.active.iter().map(|item| item.due).min();
        }
        Some(entry)
    }

    /// Schedule an entry for a later timer phase. It is inserted into the deferred buffer now and
    /// merged into the active queue when the phase ends, even if `due <= now`.
    pub fn schedule(&mut self, due: Tick, payload: A) -> Result<TimerId, TimerError> {
        let entry = self.queue.make_entry(due, payload)?;
        let id = entry.id;
        self.queue.deferred.push(entry);
        Ok(id)
    }

    /// Current phase tick.
    pub const fn now(&self) -> Tick {
        self.now
    }
}

impl<A> Drop for TimerPhaseGuard<'_, A> {
    fn drop(&mut self) {
        let deferred = std::mem::take(&mut self.queue.deferred);
        for entry in deferred {
            note_due(&mut self.queue.min_active_due, entry.due);
            debug_assert!(
                self.queue
                    .active
                    .last()
                    .is_none_or(|last| last.seq < entry.seq)
            );
            self.queue.active.push(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(n: u64) -> Tick {
        Tick::new(n).unwrap()
    }

    #[test]
    fn due_timers_fire_in_insertion_order_not_due_sort() {
        let mut queue: TimerQueue<&'static str> = TimerQueue::new();
        {
            let mut phase = queue.tick_phase();
            phase.schedule(tick(2), "a-first-at-2").unwrap();
            phase.schedule(tick(1), "c-at-1").unwrap();
            phase.schedule(tick(2), "b-second-at-2").unwrap();
            phase.schedule(tick(3), "d-at-3").unwrap();
        }
        let mut fired = Vec::new();
        {
            let mut phase = queue.start_timer_phase(tick(2));
            while let Some(entry) = phase.next_due() {
                fired.push(entry.payload);
            }
        }
        assert_eq!(fired, vec!["a-first-at-2", "c-at-1", "b-second-at-2"]);
        assert_eq!(queue.pending_len(), 1);

        // At tick 3, d is due (inclusive <=).
        let mut phase = queue.start_timer_phase(tick(3));
        assert_eq!(phase.next_due().unwrap().payload, "d-at-3");
        assert!(phase.next_due().is_none());
    }

    #[test]
    fn insertion_during_timer_phase_is_deferred_to_the_next_phase() {
        let mut queue: TimerQueue<&'static str> = TimerQueue::new();
        let mut scheduled_later_id = TimerId::new(0);
        {
            let mut phase = queue.tick_phase();
            phase.schedule(tick(2), "original-1").unwrap();
            phase.schedule(tick(2), "original-2").unwrap();
            phase.schedule(tick(3), "future").unwrap();
        }

        let mut fired_at_2 = Vec::new();
        {
            let mut phase = queue.start_timer_phase(tick(2));
            while let Some(entry) = phase.next_due() {
                fired_at_2.push(entry.payload);
                if entry.payload == "original-1" {
                    // Even though due_tick == now, this must not fire in the active phase.
                    scheduled_later_id = phase.schedule(tick(2), "inserted-in-phase").unwrap();
                }
            }
            // Still not visible to this phase.
            assert!(phase.next_due().is_none());
        }
        assert_eq!(fired_at_2, vec!["original-1", "original-2"]);
        assert_eq!(queue.deferred_len(), 0);
        assert_eq!(queue.active_len(), 2); // future at 3 + deferred at 2

        // The deferred timer fires on the next timer phase (tick 3). Active entries stay in
        // insertion order: the earlier `future` entry runs before the deferred insertion even
        // though the deferred entry's due tick is smaller.
        let mut fired_at_3 = Vec::new();
        {
            let mut phase = queue.start_timer_phase(tick(3));
            while let Some(entry) = phase.next_due() {
                if entry.payload == "inserted-in-phase" {
                    assert_eq!(entry.id, scheduled_later_id);
                }
                fired_at_3.push(entry.payload);
            }
        }
        assert_eq!(fired_at_3, vec!["future", "inserted-in-phase"]);
        assert_eq!(queue.pending_len(), 0);
    }

    #[test]
    fn earlier_inserted_later_due_timer_runs_first_when_both_are_due() {
        // Reproduces reference `runTimers`: A due tick 3 inserted first, B due tick 2 inserted
        // second; phase at tick 3 filters due<=3 in push order, so A runs before B.
        let mut queue: TimerQueue<&'static str> = TimerQueue::new();
        {
            let mut phase = queue.tick_phase();
            phase.schedule(tick(3), "A-due-3").unwrap();
            phase.schedule(tick(2), "B-due-2").unwrap();
        }
        assert_eq!(queue.earliest_active_due(), Some(tick(2)));
        assert!(queue.has_due(tick(2)));
        assert!(!queue.has_due(tick(1)));
        let mut phase = queue.start_timer_phase(tick(3));
        assert_eq!(phase.next_due().unwrap().payload, "A-due-3");
        assert_eq!(phase.next_due().unwrap().payload, "B-due-2");
        assert!(phase.next_due().is_none());
        drop(phase);
        assert_eq!(queue.earliest_active_due(), None);
        assert!(!queue.has_due(tick(3)));
    }

    #[test]
    fn scheduling_in_tick_phase_before_timer_phase_is_due_in_same_tick() {
        let mut queue: TimerQueue<u32> = TimerQueue::new();
        {
            let mut phase = queue.tick_phase();
            phase.schedule(tick(1), 7).unwrap();
        }
        let mut phase = queue.start_timer_phase(tick(1));
        let entry = phase.next_due().expect("due at same tick");
        assert_eq!(entry.payload, 7);
        assert!(phase.next_due().is_none());
    }

    #[test]
    fn timer_counters_share_the_safe_integer_bound_and_reject_before_mutation() {
        // Near-limit success: id/seq MAX_SAFE_INTEGER - 1 is emitted; both counters advance to
        // MAX_SAFE_INTEGER (still representable and loadable), never beyond.
        let mut queue: TimerQueue<u32> = TimerQueue::new();
        queue.set_next_counters_for_test(MAX_SAFE_INTEGER - 1);
        let id = {
            let mut phase = queue.tick_phase();
            phase.schedule(tick(1), 7).unwrap()
        };
        assert_eq!(id, TimerId::new(MAX_SAFE_INTEGER - 1));
        assert_eq!(
            queue.next_counters_for_test(),
            (MAX_SAFE_INTEGER, MAX_SAFE_INTEGER)
        );
        assert_eq!(queue.validate_saved(), Ok(()));

        // Boundary failure in the ordinary tick phase: rejected atomically before any mutation.
        let before = queue.clone();
        {
            let mut phase = queue.tick_phase();
            assert_eq!(phase.schedule(tick(2), 8), Err(TimerError::IdOverflow));
        }
        assert_eq!(queue, before);
        assert_eq!(
            queue.next_counters_for_test(),
            (MAX_SAFE_INTEGER, MAX_SAFE_INTEGER)
        );

        // Boundary failure in the timer phase (deferred buffer) rejects before any deferred
        // push/counter change; the guard drop leaves the queue exactly unchanged.
        let mut boundary: TimerQueue<u32> = TimerQueue::new();
        boundary.set_next_counters_for_test(MAX_SAFE_INTEGER);
        let before_boundary = boundary.clone();
        {
            let mut phase = boundary.start_timer_phase(tick(1));
            assert_eq!(phase.schedule(tick(1), 9), Err(TimerError::IdOverflow));
            assert_eq!(phase.next_due(), None);
            assert_eq!(phase.schedule(tick(2), 10), Err(TimerError::IdOverflow));
        }
        assert_eq!(boundary, before_boundary);
        assert_eq!(
            boundary.next_counters_for_test(),
            (MAX_SAFE_INTEGER, MAX_SAFE_INTEGER)
        );

        // Counters above the safe bound are rejected by saved-state validation rather than
        // serialized as unsafe JSON (no clamp/wrap/reset).
        let mut over = boundary.clone();
        over.set_next_counters_for_test(MAX_SAFE_INTEGER + 1);
        assert_eq!(
            over.validate_saved(),
            Err("saved timer queue counters exceed the exact safe-integer bound")
        );
    }

    #[test]
    fn timer_ids_and_sequences_never_reuse_after_firing() {
        let mut queue: TimerQueue<u32> = TimerQueue::new();
        let mut ids = Vec::new();
        {
            let mut phase = queue.tick_phase();
            ids.push(phase.schedule(tick(1), 1).unwrap());
            ids.push(phase.schedule(tick(1), 2).unwrap());
        }
        {
            let mut phase = queue.start_timer_phase(tick(1));
            while phase.next_due().is_some() {}
        }
        {
            let mut phase = queue.tick_phase();
            let third = phase.schedule(tick(2), 3).unwrap();
            assert!(ids.iter().all(|id| *id != third));
            assert_eq!(third.get(), 2);
        }
    }
}
