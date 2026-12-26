//! Deterministic timer queue with tick-phase and timer-phase typestates.
//!
//! Scheduling contract (mirrors the reference `schedule`/`runTimers` shape without importing code):
//! - Timers are ordered by `(due_tick, insertion_sequence)`. Same-tick due timers run in stable
//!   FIFO insertion order; expiry is inclusive (`due_tick <= now_tick`).
//! - Before/after the timer phase, callers hold a [`TickPhaseGuard`] from
//!   [`TimerQueue::tick_phase`]; `schedule` inserts into the active queue and a timer due at the
//!   upcoming timer phase can run there.
//! - During the timer phase, callers hold a [`TimerPhaseGuard`] from
//!   [`TimerQueue::start_timer_phase`]. Due entries are withdrawn one at a time via
//!   [`TimerPhaseGuard::next_due`]. `schedule` on this guard inserts into a **deferred** buffer;
//!   those entries are merged only when the guard is dropped, so a timer scheduled from inside the
//!   timer phase (even with `due_tick <= now_tick`) waits for the next timer phase rather than
//!   running in the current one.
//!
//! Type-level phase check: the two guard types expose different operations and both mutably borrow
//! the queue, so safe Rust code cannot obtain a `tick_phase` guard while a timer-phase guard is
//! live, cannot call `next_due` outside a timer-phase guard, and scheduling through the timer-phase
//! guard can only reach the deferred path. A `compile_fail` doctest below pins the borrow rule.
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

use crate::ids::{Tick, TickOverflow, TimerId};

/// Typed timer bookkeeping errors; overflow never wraps or reuses an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerError {
    TickOverflow,
    IdOverflow,
    SequenceOverflow,
}

impl From<TickOverflow> for TimerError {
    fn from(_: TickOverflow) -> TimerError {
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerEntry<A> {
    pub id: TimerId,
    pub due: Tick,
    /// Insertion sequence, monotonic across the queue lifetime; tie-breaker for stable FIFO.
    pub seq: u64,
    pub payload: A,
}

/// Deterministic timer queue ordered by `(due, seq)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerQueue<A> {
    active: Vec<TimerEntry<A>>,
    deferred: Vec<TimerEntry<A>>,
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
    pub fn has_due(&self, now: Tick) -> bool {
        self.active.first().is_some_and(|entry| entry.due <= now)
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

    fn make_entry(&mut self, due: Tick, payload: A) -> Result<TimerEntry<A>, TimerError> {
        if self.next_id == u64::MAX {
            return Err(TimerError::IdOverflow);
        }
        if self.next_seq == u64::MAX {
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

fn insert_sorted<A>(entries: &mut Vec<TimerEntry<A>>, entry: TimerEntry<A>) {
    // Stable by unique seq: two entries never share (due, seq).
    let pos = entries
        .binary_search_by(|existing| (existing.due, existing.seq).cmp(&(entry.due, entry.seq)))
        .unwrap_or_else(|pos| pos);
    entries.insert(pos, entry);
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
        insert_sorted(&mut self.queue.active, entry);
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
        if self
            .queue
            .active
            .first()
            .is_some_and(|entry| entry.due <= self.now)
        {
            Some(self.queue.active.remove(0))
        } else {
            None
        }
    }

    /// Schedule an entry for a later timer phase. It is inserted into the deferred buffer now and
    /// merged into the active queue when the phase ends, even if `due <= now`.
    pub fn schedule(&mut self, due: Tick, payload: A) -> Result<TimerId, TimerError> {
        let entry = self.queue.make_entry(due, payload)?;
        let id = entry.id;
        insert_sorted(&mut self.queue.deferred, entry);
        Ok(id)
    }

    /// Current phase tick.
    pub const fn now(&self) -> Tick {
        self.now
    }
}

impl<A> Drop for TimerPhaseGuard<'_, A> {
    fn drop(&mut self) {
        let mut deferred = std::mem::take(&mut self.queue.deferred);
        for entry in deferred.drain(..) {
            insert_sorted(&mut self.queue.active, entry);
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
    fn due_timers_fire_in_due_then_fifo_order() {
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
        assert_eq!(fired, vec!["c-at-1", "a-first-at-2", "b-second-at-2"]);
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

        // The deferred timer fires on the next timer phase (tick 3), ordered before future (due 2 < 3).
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
        assert_eq!(fired_at_3, vec!["inserted-in-phase", "future"]);
        assert_eq!(queue.pending_len(), 0);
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
