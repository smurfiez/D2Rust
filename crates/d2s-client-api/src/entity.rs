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

/// Errors in a semantic animation state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimError {
    /// A zero-tick duration cannot describe a valid animation.
    ZeroDuration,
}

impl fmt::Display for AnimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDuration => write!(f, "animation duration_ticks must be non-zero"),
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

/// Typed availability of a presentation entity's semantic animation.
///
/// `Known` carries a complete semantic [`AnimState`]; `Unavailable` carries an
/// explicit typed [`AnimationUnavailable`] reason. There is no default or
/// legacy meaning: absence of known source animation is never represented as
/// [`AnimSemantic::Idle`] or any fabricated pose/frame/sequence, and optional
/// update facets use `Option<ClientAnimation>` only where `None` means the
/// animation facet is unchanged.
///
/// This type is versioned with the frame protocol (v3). The canonical byte
/// encoding begins with the availability tag (`0` known, `1` unavailable) so
/// every payload digest distinguishes availability and reason. Decoding is
/// strict: unknown tags, discriminants, duration tags or reasons are rejected.
///
/// Attack chronology from a host clock/fps requires grounded clip metadata
/// (frame rate rational and frames-per-direction/event frame) from the source
/// stage; this protocol layer does not guess fps or convert fractional frame
/// timing into fake ticks.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ClientAnimation {
    Known(AnimState),
    Unavailable(AnimationUnavailable),
}

const ANIMATION_TAG_KNOWN: u8 = 0;
const ANIMATION_TAG_UNAVAILABLE: u8 = 1;
const DURATION_TAG_NONE: u8 = 0;
const DURATION_TAG_SOME: u8 = 1;

impl ClientAnimation {
    pub const fn known(state: AnimState) -> Self {
        Self::Known(state)
    }

    pub const fn unavailable(reason: AnimationUnavailable) -> Self {
        Self::Unavailable(reason)
    }

    /// Validate the known semantic state. Explicit unavailable metadata is
    /// already valid by construction (its closed enum cannot encode zero
    /// duration or a fabricated pose).
    pub fn validate(self) -> Result<(), AnimError> {
        match self {
            Self::Known(state) => state.validate().map(|_| ()),
            Self::Unavailable(_) => Ok(()),
        }
    }

    /// Canonical deterministic byte encoding shared by the frame payload
    /// digest and strict round-trip decoding. Layout (little-endian):
    /// - availability tag `u8` (`0` known, `1` unavailable);
    /// - known: semantic discriminant `u8`, variant `u16`, sequence `u32`,
    ///   elapsed `u32`, duration tag `u8`, optional duration `u32`;
    /// - unavailable: reason discriminant `u8`.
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
    /// Known semantic animation or explicit typed unavailability; never an
    /// implicit default pose.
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
/// preserves the entity's previous exact `Known` or `Unavailable` state; an
/// explicit `Some(ClientAnimation::Unavailable(..))` is a real change, not an
/// error or missing value.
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
                .map_err(|_| EntityUpdateError::InvalidAnimation)?;
        }
        Ok(())
    }
}

/// Errors in an entity update projection.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EntityUpdateError {
    NoFacets,
    InvalidAnimation,
}

impl fmt::Display for EntityUpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFacets => write!(f, "entity update has no changed facets"),
            Self::InvalidAnimation => write!(f, "entity update has an invalid animation state"),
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
        assert_eq!(update.validate(), Err(EntityUpdateError::InvalidAnimation));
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
            ClientAnimation::decode_canonical(&[2, 0]),
            Err(AnimationCodecError::UnknownAvailabilityTag(2))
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
