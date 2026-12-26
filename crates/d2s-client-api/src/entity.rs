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
    pub animation: AnimState,
    pub appearance: Appearance,
}

impl PresentationEntity {
    pub fn validate(&self) -> Result<(), AnimError> {
        self.animation.validate().map(|_| ())
    }
}

/// One canonical update projection for an existing presentation entity.
///
/// Each optional facet is changed state for that facet; `None` means the facet
/// is unchanged. An update with no facets is invalid.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntityUpdate {
    pub id: PresentationEntityId,
    pub position: Option<Position>,
    pub facing: Option<Facing>,
    pub animation: Option<AnimState>,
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
        update.animation = Some(bad);
        assert_eq!(update.validate(), Err(EntityUpdateError::InvalidAnimation));
        update.animation = Some(ok);
        assert_eq!(update.validate(), Ok(()));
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
