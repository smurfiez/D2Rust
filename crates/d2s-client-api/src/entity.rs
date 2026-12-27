//! Presentation entity data and cosmetic-only events.

use core::fmt;

use crate::geometry::{Facing, Position};
use crate::ids::PresentationEntityId;

/// Stable semantic visual identifier. Presentation asset resolution maps this
/// to classic sprite/atlas media; the protocol never carries file paths.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VisualId(pub u32);

impl VisualId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Stable semantic sound identifier. Audio resolution is presentation-local and
/// cosmetic.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundId(pub u32);

impl SoundId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Semantic identifier for a floating combat/presentation text template.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FloatingTextId(pub u16);

impl FloatingTextId {
    pub const fn new(raw: u16) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u16 {
        self.0
    }
}

/// Appearance facets that do not describe animation timing.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Appearance {
    pub visual: VisualId,
    pub variant: u16,
}

impl Appearance {
    pub const fn new(visual: VisualId, variant: u16) -> Self {
        Self { visual, variant }
    }
}

/// Versioned semantic animation discriminants. Adding a variant requires a
/// frame schema revision.
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnimSemantic {
    Idle = 0,
    Move = 1,
    Attack = 2,
    Cast = 3,
    Hit = 4,
    Death = 5,
    Dead = 6,
    Spawn = 7,
    Interact = 8,
}

impl AnimSemantic {
    pub const fn discriminant(self) -> u8 {
        self as u8
    }

    /// Strict decoding of a versioned semantic discriminant. Unknown values
    /// fail explicitly instead of mapping to a guessed semantic.
    pub const fn from_discriminant(raw: u8) -> Result<Self, AnimationCodecError> {
        match raw {
            0 => Ok(Self::Idle),
            1 => Ok(Self::Move),
            2 => Ok(Self::Attack),
            3 => Ok(Self::Cast),
            4 => Ok(Self::Hit),
            5 => Ok(Self::Death),
            6 => Ok(Self::Dead),
            7 => Ok(Self::Spawn),
            8 => Ok(Self::Interact),
            other => Err(AnimationCodecError::UnknownSemantic(other)),
        }
    }
}

/// Errors in a presentation animation state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimError {
    /// A zero-tick duration cannot describe a valid animation.
    ZeroDuration,
    /// A source-timed attack state violated its exact timing invariants.
    TimedAttack(TimedAttackError),
    /// A source-timed projectile state violated its exact timing invariants.
    TimedProjectile(TimedProjectileError),
}

impl AnimError {
    /// Stable validation reason used by frame-protocol errors.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::ZeroDuration => "duration_ticks must be non-zero",
            Self::TimedAttack(error) => error.reason(),
            Self::TimedProjectile(error) => error.reason(),
        }
    }
}

impl fmt::Display for AnimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDuration => write!(f, "animation duration_ticks must be non-zero"),
            Self::TimedAttack(error) => write!(f, "{error}"),
            Self::TimedProjectile(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AnimError {}

/// Strict decoding failures for canonical animation availability values.
///
/// Unknown tags, semantic discriminants, duration tags and unavailable reasons
/// are rejected rather than defaulted to a pose or legacy meaning.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimationCodecError {
    UnknownAvailabilityTag(u8),
    UnknownSemantic(u8),
    UnknownDurationTag(u8),
    UnknownUnavailableReason(u8),
    UnknownTimedAttackMode(u8),
    UnknownTimedAttackClockDomain(u8),
    InvalidTimedAttackEventFlag(u8),
    InvalidTimedAttack(TimedAttackError),
    UnknownTimedProjectileSkill(u8),
    UnknownTimedProjectileClockDomain(u8),
    InvalidTimedProjectile(TimedProjectileError),
    ZeroDuration,
    Truncated,
    TrailingBytes,
}

impl fmt::Display for AnimationCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownAvailabilityTag(tag) => {
                write!(f, "unknown animation availability tag {tag}")
            }
            Self::UnknownSemantic(raw) => {
                write!(f, "unknown animation semantic discriminant {raw}")
            }
            Self::UnknownDurationTag(tag) => {
                write!(f, "unknown animation duration tag {tag}")
            }
            Self::UnknownUnavailableReason(raw) => {
                write!(f, "unknown animation unavailable reason discriminant {raw}")
            }
            Self::UnknownTimedAttackMode(raw) => {
                write!(f, "unknown timed attack mode discriminant {raw}")
            }
            Self::UnknownTimedAttackClockDomain(raw) => {
                write!(f, "unknown timed attack clock domain tag {raw}")
            }
            Self::InvalidTimedAttackEventFlag(raw) => {
                write!(f, "invalid timed attack event flag byte {raw}")
            }
            Self::InvalidTimedAttack(error) => write!(f, "invalid timed attack state: {error}"),
            Self::UnknownTimedProjectileSkill(raw) => {
                write!(f, "unknown timed projectile skill discriminant {raw}")
            }
            Self::UnknownTimedProjectileClockDomain(raw) => {
                write!(f, "unknown timed projectile clock domain tag {raw}")
            }
            Self::InvalidTimedProjectile(error) => {
                write!(f, "invalid timed projectile state: {error}")
            }
            Self::ZeroDuration => write!(f, "animation duration_ticks must be non-zero"),
            Self::Truncated => write!(f, "truncated canonical animation encoding"),
            Self::TrailingBytes => write!(f, "trailing bytes after canonical animation encoding"),
        }
    }
}

impl std::error::Error for AnimationCodecError {}

/// Why an entity's semantic animation state is explicitly unavailable.
///
/// This is a closed, renderer-neutral presentation contract grounded only in
/// already-known current Normal simulation reasons. It is not open text and it
/// never implies a mechanic or a fallback pose. Unknown or future source
/// reasons fail strict decoding rather than being coerced into one of these
/// variants. Adding or changing a variant requires a frame schema revision;
/// frame protocol v3 introduced this type.
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnimationUnavailable {
    /// The current Normal hero has no authoritative semantic animation timeline
    /// (source mapping: hero `ProjectionField::Unavailable` with
    /// `ProjectionUnavailable::AnimationStateNotModelled`).
    HeroAnimationNotModelled = 0,
    /// Source `MonsterMode::Normal` covers idle, chase and stand and does not
    /// distinguish idle/walk/stand
    /// (source mapping: `NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand`).
    ActorModeDoesNotDistinguishIdleWalkOrStand = 1,
}

impl AnimationUnavailable {
    pub const fn discriminant(self) -> u8 {
        self as u8
    }

    /// Strict decoding of the versioned unavailable reason discriminant.
    /// Unseeded/unknown reasons are rejected instead of fabricating a state.
    pub const fn from_discriminant(raw: u8) -> Result<Self, AnimationCodecError> {
        match raw {
            0 => Ok(Self::HeroAnimationNotModelled),
            1 => Ok(Self::ActorModeDoesNotDistinguishIdleWalkOrStand),
            other => Err(AnimationCodecError::UnknownUnavailableReason(other)),
        }
    }
}

impl fmt::Display for AnimationUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HeroAnimationNotModelled => f.write_str("hero animation is not modelled"),
            Self::ActorModeDoesNotDistinguishIdleWalkOrStand => {
                f.write_str("actor mode does not distinguish idle, walk or stand")
            }
        }
    }
}

impl std::error::Error for AnimationUnavailable {}

/// Authoritative source action-clock unit convention for
/// [`ClientTimedAttackState`]: exactly 30,000 integer units per second
/// (the canonical 30 Hz tick cadence times 1,000 source units per tick). No
/// floating point, wall-clock time or renderer elapsed time enters this
/// representation.
pub const TIMED_ATTACK_CLOCK_UNITS_PER_SECOND: u32 = 30_000;

/// Largest action-clock value representable in the source clock domain
/// (`2^53 - 1`, the JSON-safe integer bound used by the authoritative
/// simulation).
pub const MAX_TIMED_ATTACK_CLOCK_UNITS: i64 = 9_007_199_254_740_991;

const TIMED_ATTACK_CLOCK_DOMAIN_SOURCE: u8 = 0;

/// Source attack animation mode selected by the authoritative simulation.
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TimedAttackMode {
    A1 = 0,
    A2 = 1,
}

impl TimedAttackMode {
    pub const fn discriminant(self) -> u8 {
        self as u8
    }

    /// Strict decoding of a versioned attack-mode discriminant. Unknown modes
    /// fail explicitly instead of defaulting to A1/A2 or a guessed clip.
    pub const fn from_discriminant(raw: u8) -> Result<Self, AnimationCodecError> {
        match raw {
            0 => Ok(Self::A1),
            1 => Ok(Self::A2),
            other => Err(AnimationCodecError::UnknownTimedAttackMode(other)),
        }
    }
}

impl fmt::Display for TimedAttackMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::A1 => f.write_str("A1"),
            Self::A2 => f.write_str("A2"),
        }
    }
}

/// Validation errors for source-timed attack presentation metadata.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TimedAttackError {
    ZeroFpsNumerator,
    ZeroFpsDenominator,
    NonReducedFrameRate {
        numerator: u32,
        denominator: u32,
    },
    ZeroFramesPerDirection,
    EventFrameOutOfRange {
        event_frame: u32,
        frames_per_direction: u32,
    },
    FrameOutOfRange {
        frame: u32,
        frames_per_direction: u32,
    },
    ActionClockNegative {
        units: i64,
    },
    ActionClockOutOfRange {
        units: i64,
    },
    ActionClockPastCompletion {
        units: i64,
    },
    FrameMismatch {
        found: u32,
        expected: u32,
    },
    EventFlagMismatch {
        event_fired: bool,
        expected: bool,
    },
    ArithmeticOverflow,
}

impl TimedAttackError {
    /// Stable short validation reason used by frame-protocol errors.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::ZeroFpsNumerator => "attack frame rate numerator must be non-zero",
            Self::ZeroFpsDenominator => "attack frame rate denominator must be non-zero",
            Self::NonReducedFrameRate { .. } => "attack frame rate rational must be reduced",
            Self::ZeroFramesPerDirection => "attack frames_per_direction must be positive",
            Self::EventFrameOutOfRange { .. } => {
                "attack event_frame must be lower than frames_per_direction"
            }
            Self::FrameOutOfRange { .. } => "attack frame must be lower than frames_per_direction",
            Self::ActionClockNegative { .. } => "attack action clock must be non-negative",
            Self::ActionClockOutOfRange { .. } => {
                "attack action clock exceeds the safe clock domain bound"
            }
            Self::ActionClockPastCompletion { .. } => {
                "attack action clock is at or past animation completion"
            }
            Self::FrameMismatch { .. } => {
                "attack frame does not match the exact source action clock derivation"
            }
            Self::EventFlagMismatch { .. } => {
                "attack event_fired disagrees with the derived frame and event frame"
            }
            Self::ArithmeticOverflow => "attack timing arithmetic overflowed",
        }
    }
}

impl fmt::Display for TimedAttackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroFpsNumerator => f.write_str("attack frame rate numerator must be non-zero"),
            Self::ZeroFpsDenominator => {
                f.write_str("attack frame rate denominator must be non-zero")
            }
            Self::NonReducedFrameRate {
                numerator,
                denominator,
            } => write!(
                f,
                "attack frame rate rational {numerator}/{denominator} must be reduced"
            ),
            Self::ZeroFramesPerDirection => {
                f.write_str("attack frames_per_direction must be positive")
            }
            Self::EventFrameOutOfRange {
                event_frame,
                frames_per_direction,
            } => write!(
                f,
                "attack event frame {event_frame} must be lower than frames per direction {frames_per_direction}"
            ),
            Self::FrameOutOfRange {
                frame,
                frames_per_direction,
            } => write!(
                f,
                "attack frame {frame} must be lower than frames per direction {frames_per_direction}"
            ),
            Self::ActionClockNegative { units } => {
                write!(f, "attack action clock {units} must be non-negative")
            }
            Self::ActionClockOutOfRange { units } => write!(
                f,
                "attack action clock {units} exceeds the safe clock domain bound {MAX_TIMED_ATTACK_CLOCK_UNITS}"
            ),
            Self::ActionClockPastCompletion { units } => write!(
                f,
                "attack action clock {units} is at or past animation completion"
            ),
            Self::FrameMismatch { found, expected } => write!(
                f,
                "attack frame {found} does not match the exact source derivation {expected}"
            ),
            Self::EventFlagMismatch {
                event_fired,
                expected,
            } => write!(
                f,
                "attack event_fired {event_fired} disagrees with the derived event flag {expected}"
            ),
            Self::ArithmeticOverflow => f.write_str("attack timing arithmetic overflowed"),
        }
    }
}

impl std::error::Error for TimedAttackError {}

/// Exact reduced, non-zero source animation frame rate rational.
///
/// The authoritative source fps is represented as an exact integer ratio
/// (`numerator/denominator` frames per second), never as a float. Both
/// components must be non-zero and share no common factor greater than one.
/// [`Self::new`] validates this; canonical decoding and frame/checkpoint
/// validation repeat it so a raw public value cannot bypass validation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct TimedAttackFrameRate {
    pub numerator: u32,
    pub denominator: u32,
}

impl TimedAttackFrameRate {
    /// Construct a validated reduced non-zero frame rate rational.
    pub fn new(numerator: u32, denominator: u32) -> Result<Self, TimedAttackError> {
        let rate = Self {
            numerator,
            denominator,
        };
        rate.validate()?;
        Ok(rate)
    }

    /// Validate non-zero components and exact reduced form.
    pub fn validate(self) -> Result<(), TimedAttackError> {
        if self.numerator == 0 {
            return Err(TimedAttackError::ZeroFpsNumerator);
        }
        if self.denominator == 0 {
            return Err(TimedAttackError::ZeroFpsDenominator);
        }
        if gcd_u32(self.numerator, self.denominator) != 1 {
            return Err(TimedAttackError::NonReducedFrameRate {
                numerator: self.numerator,
                denominator: self.denominator,
            });
        }
        Ok(())
    }

    /// Exact source frame derivation matching the authoritative simulation's
    /// `attack_frame`: `floor(action_clock_units * fps_numerator /
    /// (30000 * fps_denominator))`, clamped to `0..=frames_per_direction-1`.
    /// All arithmetic is widened to `i128` with checked multiplication.
    pub fn derived_frame(
        self,
        frames_per_direction: u32,
        action_clock_units: i64,
    ) -> Result<u32, TimedAttackError> {
        self.validate()?;
        if frames_per_direction == 0 {
            return Err(TimedAttackError::ZeroFramesPerDirection);
        }
        validate_action_clock_units(action_clock_units)?;
        compute_attack_frame(self, frames_per_direction, action_clock_units)
    }
}

/// Exact source-timed attack presentation metadata carried by frame protocol
/// v4's (preserved in v5) [`ClientAnimation::TimedAttack`] variant.
///
/// The authoritative simulation already chose the attack mode (`A1`/`A2`) and
/// advances an integer source action clock; this type preserves those exact
/// facts for renderers without rounding 25 fps timing into fake 30 Hz ticks,
/// without wall-clock interpolation and without inventing an attack-start
/// serial. [`Self::new`] derives `frame` and `event_fired` with the exact
/// source formula; [`Self::validate`] rejects any state whose fields disagree
/// with that derivation or leave the bounded clock domain.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientTimedAttackState {
    /// Authoritative source attack mode selected for this swing.
    pub mode: TimedAttackMode,
    /// Exact reduced non-zero source animation fps rational.
    pub frame_rate: TimedAttackFrameRate,
    /// Exact authoritative action clock in source units (30,000 per second).
    pub action_clock_units: i64,
    /// Exact derived source frame index (`0..frames_per_direction`).
    pub frame: u32,
    /// Source frames per animation direction (strictly positive).
    pub frames_per_direction: u32,
    /// Source event frame index (`0..frames_per_direction`).
    pub event_frame: u32,
    /// Whether the source attack event frame has been reached.
    pub event_fired: bool,
}

impl ClientTimedAttackState {
    /// Construct exact source-timed attack metadata, deriving `frame` and
    /// `event_fired` from the authoritative action clock using the source
    /// formula. The clock must remain inside the active attack domain (not at
    /// or past completion) and the event frame must be coherent.
    pub fn new(
        mode: TimedAttackMode,
        frame_rate: TimedAttackFrameRate,
        frames_per_direction: u32,
        event_frame: u32,
        action_clock_units: i64,
    ) -> Result<Self, TimedAttackError> {
        frame_rate.validate()?;
        if frames_per_direction == 0 {
            return Err(TimedAttackError::ZeroFramesPerDirection);
        }
        if event_frame >= frames_per_direction {
            return Err(TimedAttackError::EventFrameOutOfRange {
                event_frame,
                frames_per_direction,
            });
        }
        validate_action_clock_units(action_clock_units)?;
        if clock_at_or_past_completion(frame_rate, frames_per_direction, action_clock_units)? {
            return Err(TimedAttackError::ActionClockPastCompletion {
                units: action_clock_units,
            });
        }
        let frame = compute_attack_frame(frame_rate, frames_per_direction, action_clock_units)?;
        let event_fired = event_fired_at(action_clock_units, event_frame, frame);
        let state = Self {
            mode,
            frame_rate,
            action_clock_units,
            frame,
            frames_per_direction,
            event_frame,
            event_fired,
        };
        state.validate()?;
        Ok(state)
    }

    /// Validate every field and exact source derivation.
    pub fn validate(self) -> Result<(), TimedAttackError> {
        self.frame_rate.validate()?;
        if self.frames_per_direction == 0 {
            return Err(TimedAttackError::ZeroFramesPerDirection);
        }
        if self.event_frame >= self.frames_per_direction {
            return Err(TimedAttackError::EventFrameOutOfRange {
                event_frame: self.event_frame,
                frames_per_direction: self.frames_per_direction,
            });
        }
        validate_action_clock_units(self.action_clock_units)?;
        if self.frame >= self.frames_per_direction {
            return Err(TimedAttackError::FrameOutOfRange {
                frame: self.frame,
                frames_per_direction: self.frames_per_direction,
            });
        }
        if clock_at_or_past_completion(
            self.frame_rate,
            self.frames_per_direction,
            self.action_clock_units,
        )? {
            return Err(TimedAttackError::ActionClockPastCompletion {
                units: self.action_clock_units,
            });
        }
        let expected_frame = compute_attack_frame(
            self.frame_rate,
            self.frames_per_direction,
            self.action_clock_units,
        )?;
        if self.frame != expected_frame {
            return Err(TimedAttackError::FrameMismatch {
                found: self.frame,
                expected: expected_frame,
            });
        }
        let expected_event =
            event_fired_at(self.action_clock_units, self.event_frame, expected_frame);
        if self.event_fired != expected_event {
            return Err(TimedAttackError::EventFlagMismatch {
                event_fired: self.event_fired,
                expected: expected_event,
            });
        }
        Ok(())
    }
}

fn gcd_u32(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn validate_action_clock_units(units: i64) -> Result<(), TimedAttackError> {
    if units < 0 {
        return Err(TimedAttackError::ActionClockNegative { units });
    }
    if units > MAX_TIMED_ATTACK_CLOCK_UNITS {
        return Err(TimedAttackError::ActionClockOutOfRange { units });
    }
    Ok(())
}

fn clock_at_or_past_completion(
    frame_rate: TimedAttackFrameRate,
    frames_per_direction: u32,
    action_clock_units: i64,
) -> Result<bool, TimedAttackError> {
    let numerator = i128::from(action_clock_units)
        .checked_mul(i128::from(frame_rate.numerator))
        .ok_or(TimedAttackError::ArithmeticOverflow)?;
    let denominator = i128::from(TIMED_ATTACK_CLOCK_UNITS_PER_SECOND)
        .checked_mul(i128::from(frame_rate.denominator))
        .ok_or(TimedAttackError::ArithmeticOverflow)?;
    let completion = i128::from(frames_per_direction)
        .checked_mul(denominator)
        .ok_or(TimedAttackError::ArithmeticOverflow)?;
    Ok(numerator >= completion)
}

fn compute_attack_frame(
    frame_rate: TimedAttackFrameRate,
    frames_per_direction: u32,
    action_clock_units: i64,
) -> Result<u32, TimedAttackError> {
    if frames_per_direction == 0 {
        return Err(TimedAttackError::ZeroFramesPerDirection);
    }
    validate_action_clock_units(action_clock_units)?;
    if action_clock_units == 0 {
        return Ok(0);
    }
    let numerator = i128::from(action_clock_units)
        .checked_mul(i128::from(frame_rate.numerator))
        .ok_or(TimedAttackError::ArithmeticOverflow)?;
    let denominator = i128::from(TIMED_ATTACK_CLOCK_UNITS_PER_SECOND)
        .checked_mul(i128::from(frame_rate.denominator))
        .ok_or(TimedAttackError::ArithmeticOverflow)?;
    if denominator <= 0 {
        return Err(TimedAttackError::ArithmeticOverflow);
    }
    let last = i128::from(frames_per_direction) - 1;
    let frame = (numerator / denominator).clamp(0, last);
    u32::try_from(frame).map_err(|_| TimedAttackError::ArithmeticOverflow)
}

fn event_fired_at(action_clock_units: i64, event_frame: u32, frame: u32) -> bool {
    // Match the authoritative `MonsterActor::validate` event coherence: at
    // clock zero its un-clamped `frame_at` returns -1 (event not fired); for a
    // positive active clock the clamped frame equals `frame_at`.
    action_clock_units > 0 && frame >= event_frame
}

/// Authoritative source clock unit convention for [`ClientTimedProjectileState`]:
/// exactly 30,000 integer units per second (the canonical 30 Hz tick cadence
/// times 1,000 source units per tick). No floating point, wall-clock time or
/// renderer elapsed time enters this representation.
pub const TIMED_PROJECTILE_CLOCK_UNITS_PER_SECOND: u32 = 30_000;

/// Largest projectile clock value representable in the source clock domain
/// (`2^53 - 1`, the safe-integer bound used by the authoritative simulation).
pub const MAX_TIMED_PROJECTILE_CLOCK_UNITS: i64 = 9_007_199_254_740_991;

/// Closed opening projectile skill carried by [`ClientTimedProjectileState`].
///
/// The three variants correspond one-to-one to the authoritative
/// `d2s_sim::skill_casts::SkillKind` (`FireBolt`, `ChargedBolt`, `IceBolt`);
/// this is not a missile taxonomy, asset profile or monster kind. Unknown
/// discriminants fail strict decoding instead of defaulting.
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TimedProjectileSkill {
    FireBolt = 0,
    ChargedBolt = 1,
    IceBolt = 2,
}

impl TimedProjectileSkill {
    pub const ALL: [Self; 3] = [Self::FireBolt, Self::ChargedBolt, Self::IceBolt];

    pub const fn discriminant(self) -> u8 {
        self as u8
    }

    /// Strict decoding of a versioned projectile skill discriminant.
    pub const fn from_discriminant(raw: u8) -> Result<Self, AnimationCodecError> {
        match raw {
            0 => Ok(Self::FireBolt),
            1 => Ok(Self::ChargedBolt),
            2 => Ok(Self::IceBolt),
            other => Err(AnimationCodecError::UnknownTimedProjectileSkill(other)),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::FireBolt => "Fire Bolt",
            Self::ChargedBolt => "Charged Bolt",
            Self::IceBolt => "Ice Bolt",
        }
    }
}

impl fmt::Display for TimedProjectileSkill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Validation errors for source-timed projectile presentation metadata.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TimedProjectileError {
    ZeroLifetime { units: i64 },
    LifetimeOutOfRange { units: i64 },
    ZeroElapsed { units: i64 },
    ElapsedNegative { units: i64 },
    ElapsedOutOfRange { units: i64 },
    ElapsedNotBeforeLifetime { elapsed: i64, lifetime: i64 },
    AbsoluteClockNegative { units: i64 },
    AbsoluteClockOutOfRange { units: i64 },
    ClockBeforeElapsed { clock: i64, elapsed: i64 },
    ArithmeticOverflow,
}

impl TimedProjectileError {
    /// Stable short validation reason used by frame-protocol errors.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::ZeroLifetime { .. } => "projectile lifetime must be positive",
            Self::LifetimeOutOfRange { .. } => {
                "projectile lifetime exceeds the safe clock domain bound"
            }
            Self::ZeroElapsed { .. } => {
                "projectile elapsed age must be positive (a live post-tick projectile is never at age zero)"
            }
            Self::ElapsedNegative { .. } => "projectile elapsed age must be non-negative",
            Self::ElapsedOutOfRange { .. } => {
                "projectile elapsed age exceeds the safe clock domain bound"
            }
            Self::ElapsedNotBeforeLifetime { .. } => {
                "projectile elapsed age must be lower than its initial lifetime (positive remaining life)"
            }
            Self::AbsoluteClockNegative { .. } => "projectile absolute clock must be non-negative",
            Self::AbsoluteClockOutOfRange { .. } => {
                "projectile absolute clock exceeds the safe clock domain bound"
            }
            Self::ClockBeforeElapsed { .. } => {
                "projectile absolute clock cannot precede its elapsed age"
            }
            Self::ArithmeticOverflow => "projectile timing arithmetic overflowed",
        }
    }
}

impl fmt::Display for TimedProjectileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroLifetime { units } => {
                write!(f, "projectile lifetime {units} must be positive")
            }
            Self::LifetimeOutOfRange { units } => write!(
                f,
                "projectile lifetime {units} exceeds the safe clock domain bound {MAX_TIMED_PROJECTILE_CLOCK_UNITS}"
            ),
            Self::ZeroElapsed { units } => {
                write!(f, "projectile elapsed age {units} must be positive")
            }
            Self::ElapsedNegative { units } => {
                write!(f, "projectile elapsed age {units} must be non-negative")
            }
            Self::ElapsedOutOfRange { units } => write!(
                f,
                "projectile elapsed age {units} exceeds the safe clock domain bound {MAX_TIMED_PROJECTILE_CLOCK_UNITS}"
            ),
            Self::ElapsedNotBeforeLifetime { elapsed, lifetime } => write!(
                f,
                "projectile elapsed age {elapsed} must be lower than initial lifetime {lifetime}"
            ),
            Self::AbsoluteClockNegative { units } => {
                write!(f, "projectile absolute clock {units} must be non-negative")
            }
            Self::AbsoluteClockOutOfRange { units } => write!(
                f,
                "projectile absolute clock {units} exceeds the safe clock domain bound {MAX_TIMED_PROJECTILE_CLOCK_UNITS}"
            ),
            Self::ClockBeforeElapsed { clock, elapsed } => write!(
                f,
                "projectile absolute clock {clock} precedes its elapsed age {elapsed}"
            ),
            Self::ArithmeticOverflow => f.write_str("projectile timing arithmetic overflowed"),
        }
    }
}

impl std::error::Error for TimedProjectileError {}

/// Exact source-timed projectile presentation metadata carried by frame
/// protocol v5's [`ClientAnimation::TimedProjectile`] variant.
///
/// The authoritative simulation already owns the projectile's exact raw
/// position/facing transport, quantized `Turn` direction,
/// static per-skill lifetime, remaining life and post-tick elapsed age in the
/// explicit 30,000-units-per-second clock domain. This type preserves the
/// closed opening skill, exact raw turn, exact absolute source clock
/// (authoritative tick times 1,000 units), initial lifetime and completed
/// elapsed phase as data. It never infers trajectory, jitter, RNG, damage or
/// interpolation, and it is not renderer control. Validation uses widened
/// checked arithmetic so `remaining + elapsed == lifetime` and every bound
/// are exact in debug and release.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientTimedProjectileState {
    /// Closed authoritative opening projectile skill.
    pub skill: TimedProjectileSkill,
    /// Exact authoritative quantized direction in full-turn positions
    /// (`0..=65_535`, `0 = +x` clockwise); preserved raw, never snapped.
    pub direction_turn: u16,
    /// Exact absolute authoritative source clock in 30,000 units/second.
    pub absolute_clock_units: i64,
    /// Exact initial/source lifetime in integer time units.
    pub lifetime_units: i64,
    /// Exact completed elapsed phase in integer time units (post-spawn-tick
    /// completed age, normally 1,000 units on the spawn tick, never a
    /// fabricated zero-age frame).
    pub elapsed_units: i64,
}

impl ClientTimedProjectileState {
    /// Construct validated source-timed projectile metadata. `direction_turn`
    /// is the exact raw `Turn`; no snapping or re-normalization occurs.
    pub fn new(
        skill: TimedProjectileSkill,
        direction_turn: u16,
        absolute_clock_units: i64,
        lifetime_units: i64,
        elapsed_units: i64,
    ) -> Result<Self, TimedProjectileError> {
        let state = Self {
            skill,
            direction_turn,
            absolute_clock_units,
            lifetime_units,
            elapsed_units,
        };
        state.validate()?;
        Ok(state)
    }

    /// Validate every timing invariant with widened checked arithmetic.
    pub fn validate(self) -> Result<(), TimedProjectileError> {
        if self.lifetime_units <= 0 {
            return Err(TimedProjectileError::ZeroLifetime {
                units: self.lifetime_units,
            });
        }
        if self.lifetime_units > MAX_TIMED_PROJECTILE_CLOCK_UNITS {
            return Err(TimedProjectileError::LifetimeOutOfRange {
                units: self.lifetime_units,
            });
        }
        if self.elapsed_units < 0 {
            return Err(TimedProjectileError::ElapsedNegative {
                units: self.elapsed_units,
            });
        }
        if self.elapsed_units == 0 {
            return Err(TimedProjectileError::ZeroElapsed {
                units: self.elapsed_units,
            });
        }
        if self.elapsed_units > MAX_TIMED_PROJECTILE_CLOCK_UNITS {
            return Err(TimedProjectileError::ElapsedOutOfRange {
                units: self.elapsed_units,
            });
        }
        if self.elapsed_units >= self.lifetime_units {
            return Err(TimedProjectileError::ElapsedNotBeforeLifetime {
                elapsed: self.elapsed_units,
                lifetime: self.lifetime_units,
            });
        }
        if self.absolute_clock_units < 0 {
            return Err(TimedProjectileError::AbsoluteClockNegative {
                units: self.absolute_clock_units,
            });
        }
        if self.absolute_clock_units > MAX_TIMED_PROJECTILE_CLOCK_UNITS {
            return Err(TimedProjectileError::AbsoluteClockOutOfRange {
                units: self.absolute_clock_units,
            });
        }
        if self.absolute_clock_units < self.elapsed_units {
            return Err(TimedProjectileError::ClockBeforeElapsed {
                clock: self.absolute_clock_units,
                elapsed: self.elapsed_units,
            });
        }
        let _ = self.remaining_checked()?;
        Ok(())
    }

    /// Exact remaining lifetime `lifetime - elapsed`, computed with widened
    /// checked arithmetic and verified to satisfy `remaining + elapsed ==
    /// lifetime` exactly. A zero/negative remaining life is rejected; this
    /// method first runs complete canonical validation so an invalid clock or
    /// zero age is never reported as a valid remaining lifetime.
    pub fn remaining_units(self) -> Result<i64, TimedProjectileError> {
        self.validate()?;
        self.remaining_checked()
    }

    fn remaining_checked(self) -> Result<i64, TimedProjectileError> {
        let widened = i128::from(self.lifetime_units)
            .checked_sub(i128::from(self.elapsed_units))
            .ok_or(TimedProjectileError::ArithmeticOverflow)?;
        if widened <= 0 {
            return Err(TimedProjectileError::ElapsedNotBeforeLifetime {
                elapsed: self.elapsed_units,
                lifetime: self.lifetime_units,
            });
        }
        if widened > i128::from(MAX_TIMED_PROJECTILE_CLOCK_UNITS) {
            return Err(TimedProjectileError::ArithmeticOverflow);
        }
        let remaining =
            i64::try_from(widened).map_err(|_| TimedProjectileError::ArithmeticOverflow)?;
        let reconstructed = i128::from(remaining)
            .checked_add(i128::from(self.elapsed_units))
            .ok_or(TimedProjectileError::ArithmeticOverflow)?;
        if reconstructed != i128::from(self.lifetime_units) {
            return Err(TimedProjectileError::ArithmeticOverflow);
        }
        Ok(remaining)
    }
}

/// Typed availability of a presentation entity's semantic animation.
///
/// `Known` carries a complete semantic [`AnimState`]; `Unavailable` carries an
/// explicit typed [`AnimationUnavailable`] reason; `TimedAttack` carries exact
/// source-timed attack metadata ([`ClientTimedAttackState`]) that cannot be
/// represented as a rounded integer-tick `AnimState` without lying. There is
/// no default or legacy meaning: absence of known source animation is never
/// represented as [`AnimSemantic::Idle`] or any fabricated pose/frame/sequence,
/// and optional update facets use `Option<ClientAnimation>` only where `None`
/// means the animation facet is unchanged.
///
/// This type is versioned with the frame protocol (v5). The canonical byte
/// encoding begins with the availability tag (`0` known, `1` unavailable,
/// `2` source-timed attack, `3` source-timed projectile) so every payload
/// digest distinguishes availability, mode, skill, timing and reason. Decoding
/// is strict: unknown tags, discriminants, clock-domain tags, event flags,
/// duration tags, invalid timed attack/projectile states, reasons, truncation
/// and trailing bytes are rejected.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ClientAnimation {
    Known(AnimState),
    Unavailable(AnimationUnavailable),
    TimedAttack(ClientTimedAttackState),
    TimedProjectile(ClientTimedProjectileState),
}

const ANIMATION_TAG_KNOWN: u8 = 0;
const ANIMATION_TAG_UNAVAILABLE: u8 = 1;
const ANIMATION_TAG_TIMED_ATTACK: u8 = 2;
const ANIMATION_TAG_TIMED_PROJECTILE: u8 = 3;
const DURATION_TAG_NONE: u8 = 0;
const DURATION_TAG_SOME: u8 = 1;
const TIMED_PROJECTILE_CLOCK_DOMAIN_SOURCE: u8 = 0;

impl ClientAnimation {
    pub const fn known(state: AnimState) -> Self {
        Self::Known(state)
    }

    pub const fn unavailable(reason: AnimationUnavailable) -> Self {
        Self::Unavailable(reason)
    }

    pub const fn timed_attack(state: ClientTimedAttackState) -> Self {
        Self::TimedAttack(state)
    }

    pub const fn timed_projectile(state: ClientTimedProjectileState) -> Self {
        Self::TimedProjectile(state)
    }

    /// Validate the carried state. Explicit unavailable metadata is already
    /// valid by construction (its closed enum cannot encode zero duration or a
    /// fabricated pose); timed attacks must satisfy every exact source
    /// derivation invariant and timed projectiles every exact source clock,
    /// lifetime and elapsed-age invariant.
    pub fn validate(self) -> Result<(), AnimError> {
        match self {
            Self::Known(state) => state.validate().map(|_| ()),
            Self::Unavailable(_) => Ok(()),
            Self::TimedAttack(state) => state.validate().map_err(AnimError::TimedAttack),
            Self::TimedProjectile(state) => state.validate().map_err(AnimError::TimedProjectile),
        }
    }

    /// Canonical deterministic byte encoding shared by the frame payload
    /// digest and strict round-trip decoding. Layout (little-endian):
    /// - availability tag `u8` (`0` known, `1` unavailable, `2` timed attack);
    /// - known: semantic discriminant `u8`, variant `u16`, sequence `u32`,
    ///   elapsed `u32`, duration tag `u8`, optional duration `u32`;
    /// - unavailable: reason discriminant `u8`;
    /// - timed attack: mode discriminant `u8`, clock-domain tag `u8` (`0` =
    ///   30,000 source units per second), fps numerator `u32`, fps denominator
    ///   `u32`, exact action clock `i64`, frame `u32`, frames per direction
    ///   `u32`, event frame `u32`, event-fired flag `u8` (`0`/`1`).
    pub fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            Self::Known(state) => {
                out.push(ANIMATION_TAG_KNOWN);
                out.push(state.semantic.discriminant());
                out.extend_from_slice(&state.variant.to_le_bytes());
                out.extend_from_slice(&state.sequence.to_le_bytes());
                out.extend_from_slice(&state.elapsed_ticks.to_le_bytes());
                match state.duration_ticks {
                    Some(duration) => {
                        out.push(DURATION_TAG_SOME);
                        out.extend_from_slice(&duration.to_le_bytes());
                    }
                    None => out.push(DURATION_TAG_NONE),
                }
            }
            Self::Unavailable(reason) => {
                out.push(ANIMATION_TAG_UNAVAILABLE);
                out.push(reason.discriminant());
            }
            Self::TimedAttack(state) => {
                out.push(ANIMATION_TAG_TIMED_ATTACK);
                out.push(state.mode.discriminant());
                out.push(TIMED_ATTACK_CLOCK_DOMAIN_SOURCE);
                out.extend_from_slice(&state.frame_rate.numerator.to_le_bytes());
                out.extend_from_slice(&state.frame_rate.denominator.to_le_bytes());
                out.extend_from_slice(&state.action_clock_units.to_le_bytes());
                out.extend_from_slice(&state.frame.to_le_bytes());
                out.extend_from_slice(&state.frames_per_direction.to_le_bytes());
                out.extend_from_slice(&state.event_frame.to_le_bytes());
                out.push(u8::from(state.event_fired));
            }
            Self::TimedProjectile(state) => {
                out.push(ANIMATION_TAG_TIMED_PROJECTILE);
                out.push(state.skill.discriminant());
                out.push(TIMED_PROJECTILE_CLOCK_DOMAIN_SOURCE);
                out.extend_from_slice(&state.direction_turn.to_le_bytes());
                out.extend_from_slice(&state.absolute_clock_units.to_le_bytes());
                out.extend_from_slice(&state.lifetime_units.to_le_bytes());
                out.extend_from_slice(&state.elapsed_units.to_le_bytes());
            }
        }
    }

    /// Decode one complete canonical encoding strictly. Unknown tags,
    /// unknown enum/reason discriminants, zero durations, truncation and
    /// trailing bytes are explicit errors.
    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, AnimationCodecError> {
        let mut offset = 0usize;
        let tag = take_u8(bytes, &mut offset)?;
        let animation = match tag {
            ANIMATION_TAG_KNOWN => {
                let semantic = AnimSemantic::from_discriminant(take_u8(bytes, &mut offset)?)?;
                let variant = take_u16(bytes, &mut offset)?;
                let sequence = take_u32(bytes, &mut offset)?;
                let elapsed_ticks = take_u32(bytes, &mut offset)?;
                let duration_ticks = match take_u8(bytes, &mut offset)? {
                    DURATION_TAG_NONE => None,
                    DURATION_TAG_SOME => {
                        let duration = take_u32(bytes, &mut offset)?;
                        if duration == 0 {
                            return Err(AnimationCodecError::ZeroDuration);
                        }
                        Some(duration)
                    }
                    other => return Err(AnimationCodecError::UnknownDurationTag(other)),
                };
                let state =
                    AnimState::new(semantic, variant, sequence, elapsed_ticks, duration_ticks);
                state
                    .validate()
                    .map_err(|_| AnimationCodecError::ZeroDuration)?;
                Self::Known(state)
            }
            ANIMATION_TAG_UNAVAILABLE => {
                let reason = AnimationUnavailable::from_discriminant(take_u8(bytes, &mut offset)?)?;
                Self::Unavailable(reason)
            }
            ANIMATION_TAG_TIMED_ATTACK => {
                let mode = TimedAttackMode::from_discriminant(take_u8(bytes, &mut offset)?)?;
                let clock_domain = take_u8(bytes, &mut offset)?;
                if clock_domain != TIMED_ATTACK_CLOCK_DOMAIN_SOURCE {
                    return Err(AnimationCodecError::UnknownTimedAttackClockDomain(
                        clock_domain,
                    ));
                }
                let frame_rate = TimedAttackFrameRate {
                    numerator: take_u32(bytes, &mut offset)?,
                    denominator: take_u32(bytes, &mut offset)?,
                };
                let action_clock_units = take_i64(bytes, &mut offset)?;
                let frame = take_u32(bytes, &mut offset)?;
                let frames_per_direction = take_u32(bytes, &mut offset)?;
                let event_frame = take_u32(bytes, &mut offset)?;
                let event_fired = match take_u8(bytes, &mut offset)? {
                    0 => false,
                    1 => true,
                    other => {
                        return Err(AnimationCodecError::InvalidTimedAttackEventFlag(other));
                    }
                };
                let state = ClientTimedAttackState {
                    mode,
                    frame_rate,
                    action_clock_units,
                    frame,
                    frames_per_direction,
                    event_frame,
                    event_fired,
                };
                state
                    .validate()
                    .map_err(AnimationCodecError::InvalidTimedAttack)?;
                Self::TimedAttack(state)
            }
            ANIMATION_TAG_TIMED_PROJECTILE => {
                let skill = TimedProjectileSkill::from_discriminant(take_u8(bytes, &mut offset)?)?;
                let clock_domain = take_u8(bytes, &mut offset)?;
                if clock_domain != TIMED_PROJECTILE_CLOCK_DOMAIN_SOURCE {
                    return Err(AnimationCodecError::UnknownTimedProjectileClockDomain(
                        clock_domain,
                    ));
                }
                let direction_turn = take_u16(bytes, &mut offset)?;
                let absolute_clock_units = take_i64(bytes, &mut offset)?;
                let lifetime_units = take_i64(bytes, &mut offset)?;
                let elapsed_units = take_i64(bytes, &mut offset)?;
                let state = ClientTimedProjectileState {
                    skill,
                    direction_turn,
                    absolute_clock_units,
                    lifetime_units,
                    elapsed_units,
                };
                state
                    .validate()
                    .map_err(AnimationCodecError::InvalidTimedProjectile)?;
                Self::TimedProjectile(state)
            }
            other => return Err(AnimationCodecError::UnknownAvailabilityTag(other)),
        };
        if offset != bytes.len() {
            return Err(AnimationCodecError::TrailingBytes);
        }
        Ok(animation)
    }
}

fn take_u8(bytes: &[u8], offset: &mut usize) -> Result<u8, AnimationCodecError> {
    let value = *bytes.get(*offset).ok_or(AnimationCodecError::Truncated)?;
    *offset += 1;
    Ok(value)
}

fn take_u16(bytes: &[u8], offset: &mut usize) -> Result<u16, AnimationCodecError> {
    let mut raw = [0u8; 2];
    for byte in &mut raw {
        *byte = take_u8(bytes, offset)?;
    }
    Ok(u16::from_le_bytes(raw))
}

fn take_u32(bytes: &[u8], offset: &mut usize) -> Result<u32, AnimationCodecError> {
    let mut raw = [0u8; 4];
    for byte in &mut raw {
        *byte = take_u8(bytes, offset)?;
    }
    Ok(u32::from_le_bytes(raw))
}

fn take_i64(bytes: &[u8], offset: &mut usize) -> Result<i64, AnimationCodecError> {
    let mut raw = [0u8; 8];
    for byte in &mut raw {
        *byte = take_u8(bytes, offset)?;
    }
    Ok(i64::from_le_bytes(raw))
}

/// Semantic animation timing for one presentation entity.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct AnimState {
    pub semantic: AnimSemantic,
    pub variant: u16,
    pub sequence: u32,
    pub elapsed_ticks: u32,
    pub duration_ticks: Option<u32>,
}

impl AnimState {
    pub const fn new(
        semantic: AnimSemantic,
        variant: u16,
        sequence: u32,
        elapsed_ticks: u32,
        duration_ticks: Option<u32>,
    ) -> Self {
        Self {
            semantic,
            variant,
            sequence,
            elapsed_ticks,
            duration_ticks,
        }
    }

    pub fn validate(self) -> Result<Self, AnimError> {
        if self.duration_ticks == Some(0) {
            return Err(AnimError::ZeroDuration);
        }
        Ok(self)
    }
}

/// Complete presentation entity as carried by a keyframe or spawn.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PresentationEntity {
    pub id: PresentationEntityId,
    pub position: Position,
    pub facing: Facing,
    /// Known semantic animation, explicit typed unavailability or exact
    /// source-timed attack metadata; never an implicit default pose.
    pub animation: ClientAnimation,
    pub appearance: Appearance,
}

impl PresentationEntity {
    pub fn validate(&self) -> Result<(), AnimError> {
        self.animation.validate()
    }
}

/// One canonical update projection for an existing presentation entity.
///
/// Each optional facet is changed state for that facet; `None` means the facet
/// is unchanged. An update with no facets is invalid. `animation: None`
/// preserves the entity's previous exact `Known`, `Unavailable` or
/// `TimedAttack` state; an explicit `Some(ClientAnimation::Unavailable(..))`
/// or `Some(ClientAnimation::TimedAttack(..))` is a real change, not an error
/// or missing value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntityUpdate {
    pub id: PresentationEntityId,
    pub position: Option<Position>,
    pub facing: Option<Facing>,
    pub animation: Option<ClientAnimation>,
    pub appearance: Option<Appearance>,
}

impl EntityUpdate {
    pub const fn new(id: PresentationEntityId) -> Self {
        Self {
            id,
            position: None,
            facing: None,
            animation: None,
            appearance: None,
        }
    }

    pub fn has_facets(&self) -> bool {
        self.position.is_some()
            || self.facing.is_some()
            || self.animation.is_some()
            || self.appearance.is_some()
    }

    pub fn validate(&self) -> Result<(), EntityUpdateError> {
        if !self.has_facets() {
            return Err(EntityUpdateError::NoFacets);
        }
        if let Some(animation) = self.animation {
            animation
                .validate()
                .map_err(EntityUpdateError::InvalidAnimation)?;
        }
        Ok(())
    }
}

/// Errors in an entity update projection.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EntityUpdateError {
    NoFacets,
    InvalidAnimation(AnimError),
}

impl EntityUpdateError {
    /// Stable validation reason used by frame-protocol errors.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NoFacets => "entity update has no changed facets",
            Self::InvalidAnimation(error) => error.reason(),
        }
    }
}

impl fmt::Display for EntityUpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFacets => write!(f, "entity update has no changed facets"),
            Self::InvalidAnimation(error) => {
                write!(f, "entity update has an invalid animation state: {error}")
            }
        }
    }
}

impl std::error::Error for EntityUpdateError {}

/// Typed cosmetic-only presentation events. They are droppable visual/audio
/// hints ordered by their position in the delta; they never mutate
/// authoritative state or consume authoritative RNG.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PresentationEvent {
    /// Spawn a cosmetic effect at a world position.
    Effect {
        visual: VisualId,
        variant: u16,
        position: Position,
    },
    /// Play a sound, optionally positional.
    Sound {
        sound: SoundId,
        variant: u16,
        position: Option<Position>,
    },
    /// Show a floating text template and numeric value.
    FloatingText {
        text: FloatingTextId,
        value: i32,
        position: Position,
    },
    /// Shake the presentation camera for a bounded number of ticks.
    ScreenShake { strength: u16, duration_ticks: u32 },
}

impl PresentationEvent {
    pub fn validate(&self) -> Result<(), CosmeticEventError> {
        match self {
            Self::ScreenShake { duration_ticks, .. } if *duration_ticks == 0 => {
                Err(CosmeticEventError::ZeroDuration)
            }
            _ => Ok(()),
        }
    }
}

/// Errors in a cosmetic-only event.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CosmeticEventError {
    ZeroDuration,
}

impl fmt::Display for CosmeticEventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDuration => write!(f, "cosmetic event duration_ticks must be non-zero"),
        }
    }
}

impl std::error::Error for CosmeticEventError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_and_update_validation() {
        let ok = AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(30));
        assert_eq!(ok.validate(), Ok(ok));
        let bad = AnimState::new(AnimSemantic::Move, 0, 1, 0, Some(0));
        assert_eq!(bad.validate(), Err(AnimError::ZeroDuration));
        assert_eq!(AnimSemantic::Interact.discriminant(), 8);

        let id = PresentationEntityId::new(0, crate::ids::GenerationId(1));
        assert_eq!(
            EntityUpdate::new(id).validate(),
            Err(EntityUpdateError::NoFacets)
        );
        let mut update = EntityUpdate::new(id);
        update.animation = Some(ClientAnimation::known(bad));
        assert_eq!(
            update.validate(),
            Err(EntityUpdateError::InvalidAnimation(AnimError::ZeroDuration))
        );
        update.animation = Some(ClientAnimation::known(ok));
        assert_eq!(update.validate(), Ok(()));
        update.animation = Some(ClientAnimation::unavailable(
            AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand,
        ));
        assert_eq!(update.validate(), Ok(()));
        assert_eq!(
            ClientAnimation::unavailable(AnimationUnavailable::HeroAnimationNotModelled).validate(),
            Ok(())
        );
    }

    #[test]
    fn animation_availability_codec_is_strict_and_round_trips() {
        let known = ClientAnimation::known(AnimState::new(
            AnimSemantic::Cast,
            0x1234,
            0x0102_0304,
            0x0506_0708,
            Some(30),
        ));
        let mut bytes = Vec::new();
        known.encode_canonical(&mut bytes);
        assert_eq!(bytes[0], ANIMATION_TAG_KNOWN);
        assert_eq!(ClientAnimation::decode_canonical(&bytes), Ok(known));

        for reason in [
            AnimationUnavailable::HeroAnimationNotModelled,
            AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand,
        ] {
            let unavailable = ClientAnimation::unavailable(reason);
            let mut encoded = Vec::new();
            unavailable.encode_canonical(&mut encoded);
            assert_eq!(encoded[0], ANIMATION_TAG_UNAVAILABLE);
            assert_eq!(encoded[1], reason.discriminant());
            assert_eq!(ClientAnimation::decode_canonical(&encoded), Ok(unavailable));
            assert_eq!(
                AnimationUnavailable::from_discriminant(reason.discriminant()),
                Ok(reason)
            );
        }
        for semantic in [
            AnimSemantic::Idle,
            AnimSemantic::Move,
            AnimSemantic::Attack,
            AnimSemantic::Cast,
            AnimSemantic::Hit,
            AnimSemantic::Death,
            AnimSemantic::Dead,
            AnimSemantic::Spawn,
            AnimSemantic::Interact,
        ] {
            assert_eq!(
                AnimSemantic::from_discriminant(semantic.discriminant()),
                Ok(semantic)
            );
        }

        assert_eq!(
            AnimSemantic::from_discriminant(9),
            Err(AnimationCodecError::UnknownSemantic(9))
        );
        assert_eq!(
            AnimationUnavailable::from_discriminant(2),
            Err(AnimationCodecError::UnknownUnavailableReason(2))
        );
        assert_eq!(
            ClientAnimation::decode_canonical(&[4, 0]),
            Err(AnimationCodecError::UnknownAvailabilityTag(4))
        );
        assert_eq!(
            ClientAnimation::decode_canonical(&[ANIMATION_TAG_UNAVAILABLE, 7]),
            Err(AnimationCodecError::UnknownUnavailableReason(7))
        );
        let mut bad_semantic = bytes.clone();
        bad_semantic[1] = 9;
        assert_eq!(
            ClientAnimation::decode_canonical(&bad_semantic),
            Err(AnimationCodecError::UnknownSemantic(9))
        );
        let mut bad_duration_tag = bytes.clone();
        bad_duration_tag[12] = 9;
        assert_eq!(
            ClientAnimation::decode_canonical(&bad_duration_tag),
            Err(AnimationCodecError::UnknownDurationTag(9))
        );
        let mut zero_duration = bytes.clone();
        zero_duration[13..17].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            ClientAnimation::decode_canonical(&zero_duration),
            Err(AnimationCodecError::ZeroDuration)
        );
        let mut truncated = bytes.clone();
        truncated.pop();
        assert_eq!(
            ClientAnimation::decode_canonical(&truncated),
            Err(AnimationCodecError::Truncated)
        );
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(
            ClientAnimation::decode_canonical(&trailing),
            Err(AnimationCodecError::TrailingBytes)
        );
        assert_ne!(
            known,
            ClientAnimation::unavailable(AnimationUnavailable::HeroAnimationNotModelled)
        );
    }

    #[test]
    fn cosmetic_events_validate_without_mechanics() {
        let shake = PresentationEvent::ScreenShake {
            strength: 3,
            duration_ticks: 0,
        };
        assert_eq!(shake.validate(), Err(CosmeticEventError::ZeroDuration));
        let sound = PresentationEvent::Sound {
            sound: SoundId::new(4),
            variant: 2,
            position: None,
        };
        assert_eq!(sound.validate(), Ok(()));
    }
}
