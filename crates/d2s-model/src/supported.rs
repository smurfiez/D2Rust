//! Explicitly supported class/act scope for Gate 1.
//!
//! Only the evidenced Sorceress / Act I slice is represented. Other classes
//! and modes are intentionally not accepted here rather than silently
//! pretending to support them.

use serde::{Deserialize, Serialize};

/// Class currently supported by the D2Rust Gate 1 slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportedClass {
    /// Sorceress (Classic offline Normal Act I first slice).
    Sorceress,
}

/// Act currently supported by the D2Rust Gate 1 slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportedAct {
    /// Act I only; later acts and difficulty/mode growth are outside this slice.
    ActI,
}

impl SupportedClass {
    /// Canonical content id string for the class.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sorceress => "sorceress",
        }
    }
}

impl SupportedAct {
    /// Canonical content id string for the act.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ActI => "act_i",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_class_and_act_are_accepted() {
        assert_eq!(SupportedClass::Sorceress.as_str(), "sorceress");
        assert_eq!(
            serde_json::to_string(&SupportedClass::Sorceress).unwrap(),
            "\"sorceress\""
        );
        assert_eq!(
            serde_json::from_str::<SupportedClass>("\"sorceress\"").unwrap(),
            SupportedClass::Sorceress
        );
        for unsupported in ["\"barbarian\"", "\"necromancer\"", "\"amazon\"", "1"] {
            assert!(
                serde_json::from_str::<SupportedClass>(unsupported).is_err(),
                "unsupported class must fail explicitly: {unsupported}"
            );
        }

        assert_eq!(SupportedAct::ActI.as_str(), "act_i");
        assert_eq!(
            serde_json::to_string(&SupportedAct::ActI).unwrap(),
            "\"act_i\""
        );
        for unsupported in ["\"act_ii\"", "\"act_v\"", "\"normal\""] {
            assert!(
                serde_json::from_str::<SupportedAct>(unsupported).is_err(),
                "unsupported act must fail explicitly: {unsupported}"
            );
        }
    }
}
