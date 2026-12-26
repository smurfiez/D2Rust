//! Versioned complete UI snapshots.
//!
//! A keyframe always carries a complete [`UiSnapshot`]; `UiScreen::None` is a
//! valid complete screen meaning no UI is shown. A delta uses
//! `Option<UiSnapshot>`: `None` means UI is unchanged, while
//! `Some(UiSnapshot { screen: UiScreen::None, .. })` explicitly clears the UI.
//!
//! UI data is presentation data only. Widgets never mutate authoritative state
//! and UI revisions never interpolate.

use core::fmt;

use crate::entity::VisualId;

/// Current UI schema revision. Adding or changing UI fields requires a schema
/// revision and review.
pub const UI_SCHEMA_VERSION: u16 = 1;

/// Semantic UI text/template identifier.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UiTextId(pub u16);

impl UiTextId {
    pub const fn new(raw: u16) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u16 {
        self.0
    }
}

/// Presentation values for the in-run HUD.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct HudUi {
    pub life: u32,
    pub max_life: u32,
    pub mana: u32,
    pub max_mana: u32,
    pub level: u32,
    pub experience: u64,
    pub experience_to_next: u64,
    pub gold: u64,
    pub kills: u32,
    pub elapsed_ticks: u64,
}

/// One card offered on the level-up screen.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CardOfferUi {
    pub visual: VisualId,
    pub variant: u16,
    pub title: UiTextId,
    pub description: UiTextId,
}

/// Level-up card selection UI.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LevelUpUi {
    pub offers: Vec<CardOfferUi>,
}

/// Complete UI screen value. `None` is an explicit empty screen, distinct from
/// the delta-level `Option::None` that means "unchanged".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UiScreen {
    None,
    MainMenu,
    Hud(HudUi),
    LevelUp(LevelUpUi),
    Pause,
    Death,
}

/// Complete UI snapshot with an authoritative revision counter.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UiSnapshot {
    pub schema: u16,
    pub revision: u64,
    pub screen: UiScreen,
}

impl UiSnapshot {
    pub const fn new(revision: u64, screen: UiScreen) -> Self {
        Self {
            schema: UI_SCHEMA_VERSION,
            revision,
            screen,
        }
    }

    /// The explicitly empty complete UI.
    pub const fn none(revision: u64) -> Self {
        Self::new(revision, UiScreen::None)
    }

    pub fn validate(&self) -> Result<(), UiSchemaError> {
        if self.schema != UI_SCHEMA_VERSION {
            return Err(UiSchemaError {
                found: self.schema,
                expected: UI_SCHEMA_VERSION,
            });
        }
        Ok(())
    }
}

/// Unsupported UI schema version.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct UiSchemaError {
    pub found: u16,
    pub expected: u16,
}

impl fmt::Display for UiSchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported UI schema {}, expected {}",
            self.found, self.expected
        )
    }
}

impl std::error::Error for UiSchemaError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_screen_is_complete_and_schema_is_versioned() {
        let none = UiSnapshot::none(0);
        assert_eq!(none.screen, UiScreen::None);
        assert_eq!(none.validate(), Ok(()));

        let mut wrong = UiSnapshot::none(0);
        wrong.schema += 1;
        assert_eq!(
            wrong.validate(),
            Err(UiSchemaError {
                found: UI_SCHEMA_VERSION + 1,
                expected: UI_SCHEMA_VERSION
            })
        );

        let hud = UiSnapshot::new(
            3,
            UiScreen::Hud(HudUi {
                life: 10,
                max_life: 10,
                mana: 5,
                max_mana: 5,
                level: 1,
                experience: 0,
                experience_to_next: 10,
                gold: 0,
                kills: 0,
                elapsed_ticks: 0,
            }),
        );
        assert_ne!(hud.screen, UiScreen::None);
        assert_eq!(hud.validate(), Ok(()));
    }
}
