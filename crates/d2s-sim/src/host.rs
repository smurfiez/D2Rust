//! Host frame accumulation at the fixed 30 Hz tick.
//!
//! The host owns wall-clock frame timing; the authoritative simulation only sees complete ticks.
//! This mirrors `/src/game/config.ts`'s `MAX_FRAME = 1/5`, `TICK = 1/30` and `frameTicks(carry,
//! seconds)` arithmetic, including the small epsilon used so accumulated float error does not lose
//! a whole tick. Authoritative state never stores a float time or adds `1/30` per tick.
//!
//! Public flow for a host:
//! 1. Ask the accumulator for the frame's complete ticks (`begin_frame`), or let
//!    [`crate::Game::advance_host_frame`] drive the controller directly.
//! 2. Execute at most those ticks, stopping immediately when a step leaves `Playing`.
//! 3. Non-playing frames return zero ticks and zero carry. Resume starts from zero carry with an
//!    interpolation reset, so a pause or level-up cannot burst on re-entry.

use std::fmt;

/// Reference tick length in seconds (`TICK = 1/30`); host-accumulator precision only.
pub const TICK_SECONDS: f64 = 1.0 / 30.0;

/// Reference maximum frame time simulated in one host frame (`MAX_FRAME = 1/5`).
pub const MAX_FRAME_SECONDS: f64 = 0.2;

/// Reference epsilon allowing accumulated float error to reach the whole tick boundary.
const TICK_BOUNDARY_EPSILON: f64 = 1e-9;

/// Largest complete tick count one frame can ever ask for: one tick of carry plus 0.2 s of new
/// time (6 ticks), i.e. 7. Exposed for bounded host work queues/assertions.
pub const MAX_TICKS_PER_FRAME: u32 = 7;

/// Invalid host frame-time input. Frame seconds may be fractional but must be finite/non-negative
/// and within numeric bounds before clamping to [`MAX_FRAME_SECONDS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameTimeError {
    NonFinite,
    Negative,
}

impl fmt::Display for FrameTimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameTimeError::NonFinite => f.write_str("frame time must be finite"),
            FrameTimeError::Negative => f.write_str("frame time must not be negative"),
        }
    }
}

impl std::error::Error for FrameTimeError {}

/// Presentation interpolation state produced by the host accumulator.
///
/// `epoch` changes whenever interpolation metadata is reset (entering non-playing, resuming after
/// a non-playing gap, or an interrupt reset from a mid-frame exit/error). Consumers discard cached
/// interpolation when the epoch changes; `reset_this_frame` and the matching `FrameTicks::
/// interpolation_reset` are true on exactly the frame where a reset occurred, including the frame
/// that enters non-playing. While not playing, `alpha` is `1.0` (draw at authoritative
/// positions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InterpolationMetadata {
    pub alpha: f64,
    pub epoch: u64,
    /// True on the frame that enters non-playing, the frame that resumes playback, or an
    /// interrupt reset. Never true while silently changing `epoch`.
    pub reset_this_frame: bool,
    /// Whether the simulation is currently being advanced.
    pub active: bool,
}

impl InterpolationMetadata {
    const fn initial() -> InterpolationMetadata {
        InterpolationMetadata {
            alpha: 1.0,
            epoch: 0,
            reset_this_frame: false,
            active: false,
        }
    }
}

/// A host frame's tick plan plus interpolation metadata.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTicks {
    /// Complete authoritative ticks to execute, at most [`MAX_TICKS_PER_FRAME`].
    pub ticks: u32,
    /// Seconds carried under one tick after this frame's ticks.
    pub carry_seconds: f64,
    /// Presentation interpolation alpha in `[0, 1]`; `1.0` when not playing.
    pub alpha: f64,
    /// True on the first playing frame after any non-playing frame (or initial start).
    pub resumed: bool,
    /// Whether interpolation metadata was reset for this frame. True both when entering
    /// non-playing from an active playing state and when resuming playback; always reflects an
    /// epoch change on this call.
    pub interpolation_reset: bool,
    /// Monotonic interpolation epoch, incremented on every reset.
    pub interpolation_epoch: u64,
}

/// Host-owned frame accumulator. It is deterministic given the same frame-time sequence and the
/// same playing/non-playing state transitions.
#[derive(Clone, Debug, PartialEq)]
pub struct HostFrameAccumulator {
    carry_seconds: f64,
    was_playing: bool,
    interpolation: InterpolationMetadata,
}

impl Default for HostFrameAccumulator {
    fn default() -> HostFrameAccumulator {
        HostFrameAccumulator {
            carry_seconds: 0.0,
            was_playing: false,
            interpolation: InterpolationMetadata::initial(),
        }
    }
}

impl HostFrameAccumulator {
    pub fn new() -> HostFrameAccumulator {
        HostFrameAccumulator::default()
    }

    /// Current carry under one tick, in seconds.
    pub fn carry_seconds(&self) -> f64 {
        self.carry_seconds
    }

    /// Current interpolation metadata.
    pub fn interpolation(&self) -> InterpolationMetadata {
        self.interpolation
    }

    /// Begin a host frame.
    ///
    /// - Validates `frame_seconds` is finite and non-negative.
    /// - While `playing == false`: emits zero ticks, zero carry and resets interpolation metadata
    ///   on entry from active play (`interpolation_reset`/`reset_this_frame` true on that frame);
    ///   accumulated non-playing frame time is discarded and repeated paused frames do not bump
    ///   the epoch again.
    /// - While `playing == true`: on resume resets interpolation and carry, then clamps frame time
    ///   to [`MAX_FRAME_SECONDS`] and emits complete ticks from carry + clamped time.
    pub fn begin_frame(
        &mut self,
        playing: bool,
        frame_seconds: f64,
    ) -> Result<FrameTicks, FrameTimeError> {
        if !frame_seconds.is_finite() {
            return Err(FrameTimeError::NonFinite);
        }
        if frame_seconds < 0.0 {
            return Err(FrameTimeError::Negative);
        }

        if !playing {
            // Entering non-playing (from an active playing frame or after an interrupt) resets
            // interpolation metadata and exposes that reset on this frame; staying non-playing
            // does not bump the epoch again.
            let entered_non_playing = self.was_playing || self.interpolation.active;
            if entered_non_playing {
                self.interpolation.epoch = self.interpolation.epoch.wrapping_add(1);
            }
            self.carry_seconds = 0.0;
            self.was_playing = false;
            self.interpolation = InterpolationMetadata {
                alpha: 1.0,
                epoch: self.interpolation.epoch,
                reset_this_frame: entered_non_playing,
                active: false,
            };
            return Ok(FrameTicks {
                ticks: 0,
                carry_seconds: 0.0,
                alpha: 1.0,
                resumed: false,
                interpolation_reset: entered_non_playing,
                interpolation_epoch: self.interpolation.epoch,
            });
        }

        let resumed = !self.was_playing;
        if resumed {
            // Reference: `if (resumed) this.interpolation.reset();` and `tickCarry` was 0 while stopped.
            self.carry_seconds = 0.0;
            self.interpolation.epoch = self.interpolation.epoch.wrapping_add(1);
            self.interpolation.reset_this_frame = true;
            self.interpolation.active = true;
        } else {
            self.interpolation.reset_this_frame = false;
        }
        self.was_playing = true;

        let clamped = frame_seconds.clamp(0.0, MAX_FRAME_SECONDS);
        let total = self.carry_seconds + clamped;
        // Reference frameTicks: floor(total / TICK + 1e-9), bounded by the cap.
        let raw_ticks = (total / TICK_SECONDS + TICK_BOUNDARY_EPSILON).floor();
        let ticks = raw_ticks.clamp(0.0, MAX_TICKS_PER_FRAME as f64) as u32;
        let left = (total - f64::from(ticks) * TICK_SECONDS).max(0.0);
        let alpha = (left / TICK_SECONDS).clamp(0.0, 1.0);
        self.carry_seconds = left;
        self.interpolation.alpha = alpha;

        Ok(FrameTicks {
            ticks,
            carry_seconds: left,
            alpha,
            resumed,
            interpolation_reset: resumed,
            interpolation_epoch: self.interpolation.epoch,
        })
    }

    /// Stop catch-up immediately: discard remaining carry and reset interpolation metadata.
    ///
    /// Called by [`crate::Game::advance_host_frame`] as soon as a tick leaves `Playing` or a
    /// direct step reports `NoAdvance`, so re-entry cannot burst stale ticks.
    pub fn interrupt_catch_up(&mut self) {
        self.carry_seconds = 0.0;
        self.was_playing = false;
        self.interpolation.alpha = 1.0;
        self.interpolation.active = false;
        self.interpolation.epoch = self.interpolation.epoch.wrapping_add(1);
        self.interpolation.reset_this_frame = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_alert_frame_gives_one_tick_and_zero_carry() {
        let mut acc = HostFrameAccumulator::new();
        // Initial playing frame is a resume frame: interpolation resets, carry starts at zero.
        let frame = acc.begin_frame(true, TICK_SECONDS).unwrap();
        assert_eq!(frame.ticks, 1);
        assert!(frame.resumed);
        assert!(frame.interpolation_reset);
        assert_eq!(frame.interpolation_epoch, 1);
        assert!(frame.carry_seconds.abs() < 1e-12);
        assert!(frame.alpha.abs() < 1e-6);
    }

    #[test]
    fn variable_jitter_frames_total_the_same_complete_ticks() {
        // Dyadic fractions of 1/1024 sum exactly to 1024/1024 = 1.0 s, so 30 complete ticks are
        // produced regardless of jitter in individual host frame deltas.
        let units: [u32; 33] = [
            7, 19, 3, 41, 12, 6, 33, 27, 9, 24, 18, 1, 55, 14, 22, 8, 32, 11, 5, 19, 47, 6, 13, 28,
            21, 4, 37, 9, 15, 23, 192, 113, 150,
        ];
        assert_eq!(units.iter().sum::<u32>(), 1024);
        let mut acc = HostFrameAccumulator::new();
        let mut ticks = 0u32;
        let mut frames = 0usize;
        for unit in units {
            let dt = f64::from(unit) / 1024.0;
            let frame = acc.begin_frame(true, dt).unwrap();
            assert!(frame.ticks <= MAX_TICKS_PER_FRAME);
            ticks += frame.ticks;
            frames += 1;
        }
        assert_eq!(frames, units.len());
        assert_eq!(ticks, 30);
        assert!(acc.carry_seconds() < TICK_SECONDS);
    }

    #[test]
    fn stall_frame_is_capped_at_max_frame_not_leaped() {
        let mut acc = HostFrameAccumulator::new();
        // 5 seconds of wall time simulates only MAX_FRAME=0.2 s => 6 ticks, never 150.
        let frame = acc.begin_frame(true, 5.0).unwrap();
        assert_eq!(frame.ticks, 6);
        assert!(frame.ticks <= MAX_TICKS_PER_FRAME);
        // A second huge stall likewise contributes at most six more ticks; carry stays under a tick.
        let frame2 = acc.begin_frame(true, 100.0).unwrap();
        assert!(frame2.ticks <= 6);
        assert!(frame2.carry_seconds < TICK_SECONDS);
    }

    #[test]
    fn frame_input_rejects_non_finite_and_negative_values() {
        let mut acc = HostFrameAccumulator::new();
        assert_eq!(
            acc.begin_frame(true, f64::NAN),
            Err(FrameTimeError::NonFinite)
        );
        assert_eq!(
            acc.begin_frame(true, f64::INFINITY),
            Err(FrameTimeError::NonFinite)
        );
        assert_eq!(acc.begin_frame(true, -0.001), Err(FrameTimeError::Negative));
    }

    #[test]
    fn non_playing_frames_do_not_advance_accumulate_or_carry() {
        let mut acc = HostFrameAccumulator::new();
        // Build some carry while playing.
        let first = acc.begin_frame(true, 0.03).unwrap();
        assert_eq!(first.ticks, 0);
        assert!(acc.carry_seconds() > 0.0);
        // Pause/level-up: every frame emits no ticks and clears carry, however long it lasts.
        let first_paused = acc.begin_frame(false, 0.2).unwrap();
        assert_eq!(first_paused.ticks, 0);
        assert_eq!(first_paused.interpolation_epoch, 2);
        assert!(
            first_paused.interpolation_reset,
            "entering non-playing must expose the epoch reset"
        );
        assert!(acc.interpolation().reset_this_frame);
        assert!(!first_paused.resumed);
        for _ in 1..20 {
            let paused = acc.begin_frame(false, 0.2).unwrap();
            assert_eq!(paused.ticks, 0);
            assert_eq!(paused.carry_seconds, 0.0);
            assert_eq!(paused.alpha, 1.0);
            assert!(!paused.resumed);
            assert_eq!(paused.interpolation_epoch, 2);
            assert!(!paused.interpolation_reset);
            assert!(!acc.interpolation().reset_this_frame);
            assert_eq!(acc.carry_seconds(), 0.0);
        }
        // Resume: interpolation metadata resets and no stale carry bursts out. 0.02 s is under one
        // tick; it must produce zero ticks, not the discarded paused time or old carry.
        let resumed = acc.begin_frame(true, 0.02).unwrap();
        assert_eq!(resumed.ticks, 0);
        assert!(resumed.resumed);
        assert!(resumed.interpolation_reset);
        assert_eq!(resumed.interpolation_epoch, 3);
        assert!((resumed.carry_seconds - 0.02).abs() < 1e-12);
        assert!((resumed.alpha - 0.6).abs() < 1e-9);
        // The next small frame completes the one tick normally.
        let next = acc.begin_frame(true, 0.015).unwrap();
        assert_eq!(next.ticks, 1);
        assert!(!next.resumed);
    }

    #[test]
    fn interrupt_resets_carry_and_interpolation_for_reentry() {
        let mut acc = HostFrameAccumulator::new();
        let frame = acc.begin_frame(true, 0.2).unwrap();
        assert_eq!(frame.ticks, 6);
        let epoch = frame.interpolation_epoch;
        acc.interrupt_catch_up();
        assert_eq!(acc.carry_seconds(), 0.0);
        assert!(!acc.interpolation().active);
        assert_eq!(acc.interpolation().alpha, 1.0);
        assert!(acc.interpolation().epoch > epoch);
        // Re-entry frame only gets ticks from its own time, starting from zero carry.
        let reentry = acc.begin_frame(true, 0.0167).unwrap();
        assert_eq!(reentry.ticks, 0);
        assert!(reentry.resumed);
        assert!(reentry.interpolation_reset);
        assert!(reentry.carry_seconds < TICK_SECONDS);
    }
}
