//! Versioned complete UI snapshots.
//!
//! A keyframe always carries a complete [`UiSnapshot`]; `UiScreen::None` is a
//! valid complete screen meaning no UI is shown. A delta uses
//! `Option<UiSnapshot>`: `None` means UI is unchanged, while
//! `Some(UiSnapshot { screen: UiScreen::None, .. })` explicitly clears the UI.
//!
//! UI data is presentation data only. Widgets never mutate authoritative state
//! and UI revisions never interpolate.
//!
//! Schema version 2 embeds the complete bounded Normal level-2 offer as
//! [`UiScreen::NormalOffer`] carrying an immutable checked
//! [`crate::normal_offer::NormalOfferFrame`] (the complete hand, publication
//! identity and source-backed text). UI schema 1 is explicitly unsupported and
//! never migrated; opening first-pick cards remain the separate,
//! unchanged `UiScreen::LevelUp(LevelUpUi)` model. A normal offer is never
//! represented by an empty or opening-looking `LevelUpUi`.

use core::fmt;
use std::sync::Arc;

use crate::entity::VisualId;
use crate::normal_offer::{NormalOfferFrame, normal_offer_hand_eq};

/// Current UI schema revision. Adding or changing UI fields requires a schema
/// revision and review. Version 2 adds the embedded [`UiScreen::NormalOffer`]
/// immutable hand payload; version 1 and all other values are rejected
/// explicitly by [`UiSnapshot::validate`].
pub const UI_SCHEMA_VERSION: u16 = 2;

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
///
/// `LevelUp(LevelUpUi)` remains the opening first-pick screen only. The bounded
/// Normal level-2 offer is the distinct `NormalOffer(Arc<NormalOfferFrame>)`
/// complete immutable hand; it is never encoded as an empty/opening `LevelUp`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum UiScreen {
    None,
    MainMenu,
    Hud(HudUi),
    LevelUp(LevelUpUi),
    Pause,
    Death,
    /// Complete bounded Normal level-2 offer: immutable hand/epoch/opened tick/
    /// ranks/application/support/visuals/controls and source text plus exact
    /// publication identity.
    NormalOffer(Arc<NormalOfferFrame>),
}

impl UiScreen {
    /// Semantic screen equality used only for UI-revision continuity checks.
    ///
    /// Two `NormalOffer` screens compare by [`normal_offer_hand_eq`] (the
    /// complete immutable hand/controls/epoch/opened tick, excluding only the
    /// publication identity triple), so a freshly rebound identity with the
    /// same hand and same UI revision is not a visible screen change. Every
    /// other screen variant compares with strict derived equality.
    ///
    /// This is NOT frame payload identity, NOT a digest, and NOT cryptographic
    /// equivalence: the strict derived `PartialEq`/`Hash` (used by frame
    /// payload digests and exact accepted-UI inheritance) remain unchanged.
    pub fn semantic_eq(&self, other: &UiScreen) -> bool {
        match (self, other) {
            (UiScreen::NormalOffer(left), UiScreen::NormalOffer(right)) => {
                normal_offer_hand_eq(left.as_ref(), right.as_ref())
            }
            (UiScreen::NormalOffer(_), _) | (_, UiScreen::NormalOffer(_)) => false,
            _ => self == other,
        }
    }
}

/// Free-function form of [`UiScreen::semantic_eq`] for UI-revision continuity.
/// Not frame digest identity and not cryptographic equality.
pub fn ui_screen_semantic_eq(left: &UiScreen, right: &UiScreen) -> bool {
    left.semantic_eq(right)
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

    /// Schema-only validation of this snapshot. For the complete checked
    /// validation (including `NormalOffer` frame validation and its identity UI
    /// revision agreement) use [`crate::validate_ui_snapshot`] or
    /// [`Self::normal_offer`].
    pub fn validate(&self) -> Result<(), UiSchemaError> {
        if self.schema != UI_SCHEMA_VERSION {
            return Err(UiSchemaError {
                found: self.schema,
                expected: UI_SCHEMA_VERSION,
            });
        }
        Ok(())
    }

    /// Checked read-only access to the embedded bounded Normal offer.
    ///
    /// Validates the complete UI snapshot first: current UI schema, and for a
    /// `NormalOffer` screen the checked [`NormalOfferFrame`] invariants and
    /// `identity.ui_revision == self.revision`. Returns `Ok(None)` for every
    /// other screen (None/MainMenu/Hud/LevelUp/Pause/Death), so opening
    /// `LevelUp` and empty screens are never confused with a normal offer.
    pub fn normal_offer(&self) -> Result<Option<&NormalOfferFrame>, crate::frame::ProtocolError> {
        crate::frame::validate_ui_snapshot(self)?;
        match &self.screen {
            UiScreen::NormalOffer(frame) => Ok(Some(frame.as_ref())),
            _ => Ok(None),
        }
    }

    /// Semantic-screen comparison used for UI-revision continuity: schema plus
    /// [`UiScreen::semantic_eq`]. It intentionally does not compare `revision`
    /// (callers enforce revision monotonicity separately) and is not frame
    /// payload identity or a digest; strict `PartialEq` remains the exact
    /// accepted-payload relation.
    pub fn semantic_screen_eq(&self, other: &UiSnapshot) -> bool {
        self.schema == other.schema && self.screen.semantic_eq(&other.screen)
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
