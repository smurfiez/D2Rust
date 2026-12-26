//! Verified content constructor for the tiny Sorceress / Act I slice.
//!
//! `d2s-content` owns provenance, hashes and typed records. This module extracts the four
//! evidenced records by exact `RecordId` from a `require_verified()` manifest and turns them into
//! the typed initial facts the controller needs: base attributes, level-1 max life, the
//! first-hand shape and the initial learned-skill count. It never uses stock tables, hardcoded
//! stat answers or the synthetic test content token as a verified build identity.
//!
//! Current evidenced scope is deliberately narrow: only the four accepted records
//! (`run.first_hand`, `run.initial_skills`, `sorceress.base_attributes`,
//! `sorceress.starting_life`) and only the Sorceress / Act I slice are accepted. Any missing,
//! unverified, mismatched or broader record set fails explicitly with `ContentError`.

use d2s_content::{CONTENT_SCHEMA, ClassId, ContentError, ContentManifest, RecordData};
use d2s_model::{ContentVersion, SupportedAct, SupportedClass};
use serde::{Deserialize, Serialize};

use crate::opening::{SORCERESS_OPENING_HAND, SORCERESS_TREE_COUNT, is_sorceress_opening_skill};

/// The four accepted typed record ids for the Sorceress / Act I Gate 1 slice, in the manifest's
/// canonical UTF-16 sorted order.
pub const SORCERESS_SLICE_RECORD_IDS: [&str; 4] = [
    "run.first_hand",
    "run.initial_skills",
    "sorceress.base_attributes",
    "sorceress.starting_life",
];

/// Evidenced starting attributes extracted from `sorceress.base_attributes`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeroAttributes {
    pub strength: u32,
    pub dexterity: u32,
    pub vitality: u32,
    pub energy: u32,
}

impl HeroAttributes {
    pub const fn new(strength: u32, dexterity: u32, vitality: u32, energy: u32) -> Self {
        Self {
            strength,
            dexterity,
            vitality,
            energy,
        }
    }
}

/// Verified typed initial facts for the Sorceress / Act I slice.
///
/// Fields are private and can only be obtained through [`VerifiedContent::sorceress_act_i`],
/// so an unchecked or synthetic build token cannot masquerade as verified content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedContent {
    content_version: ContentVersion,
    content_hash: String,
    class: SupportedClass,
    act: SupportedAct,
    attributes: HeroAttributes,
    max_life: u32,
    hand_size: u32,
    one_per_tree: bool,
    tree_count: u32,
    learned_skill_count: u32,
}

impl VerifiedContent {
    /// Extract verified Sorceress / Act I initial facts from a canonical content manifest.
    ///
    /// Steps enforced here:
    /// 1. `manifest.require_verified()` (pin, source build match, class binding, record/hash
    ///    integrity and content hash).
    /// 2. The manifest record set is exactly the four accepted slice records (no silent broader
    ///    skill/item/class content).
    /// 3. Typed extraction by exact `RecordId`: `sorceress.base_attributes` ->
    ///    `RecordData::ClassBaseAttributes`, `sorceress.starting_life` ->
    ///    `RecordData::ClassStartingLife`, `run.first_hand` -> `RecordData::RunFirstHand`,
    ///    `run.initial_skills` -> `RecordData::RunInitialSkills`.
    /// 4. Slice compatibility: positive starting life, hand size/tree count matching the
    ///    evidenced three-tree Sorceress opening hand, one card per tree and zero initial
    ///    learned skills.
    /// 5. A canonical content version token `d2rust.content/1:<content_hash>` bound to the
    ///    manifest's own content hash (never the synthetic prototype token).
    pub fn sorceress_act_i(manifest: &ContentManifest) -> Result<Self, ContentError> {
        manifest.require_verified()?;
        let ids: Vec<&str> = manifest
            .records()
            .iter()
            .map(|record| record.id().as_str())
            .collect();
        if ids != SORCERESS_SLICE_RECORD_IDS {
            return Err(ContentError::Unsupported {
                code: "UNSUPPORTED_CONTENT_SLICE",
                detail: format!(
                    "Sorceress/Act I verified content requires exactly the four accepted records {SORCERESS_SLICE_RECORD_IDS:?}; manifest has {ids:?}"
                ),
            });
        }

        let sorceress = ClassId::parse("sorceress")?;
        let base_record = manifest.record("sorceress.base_attributes")?;
        let RecordData::ClassBaseAttributes {
            class_id,
            strength,
            dexterity,
            vitality,
            energy,
        } = base_record.data()
        else {
            return Err(ContentError::RecordTypeMismatch {
                record_id: "sorceress.base_attributes".to_owned(),
                expected: "class.base_attributes",
                found: base_record.record_type().as_str().to_owned(),
            });
        };
        if class_id != &sorceress {
            return Err(ContentError::ClassContextInvalid {
                record_id: "sorceress.base_attributes".to_owned(),
                detail: format!("class_id {class_id} is not the supported sorceress class"),
            });
        }
        let attributes = HeroAttributes::new(
            u32_field(*strength, "sorceress.base_attributes.strength")?,
            u32_field(*dexterity, "sorceress.base_attributes.dexterity")?,
            u32_field(*vitality, "sorceress.base_attributes.vitality")?,
            u32_field(*energy, "sorceress.base_attributes.energy")?,
        );

        let life_record = manifest.record("sorceress.starting_life")?;
        let RecordData::ClassStartingLife { class_id, max_life } = life_record.data() else {
            return Err(ContentError::RecordTypeMismatch {
                record_id: "sorceress.starting_life".to_owned(),
                expected: "class.starting_life",
                found: life_record.record_type().as_str().to_owned(),
            });
        };
        if class_id != &sorceress {
            return Err(ContentError::ClassContextInvalid {
                record_id: "sorceress.starting_life".to_owned(),
                detail: format!("class_id {class_id} is not the supported sorceress class"),
            });
        }
        let max_life = u32_field(*max_life, "sorceress.starting_life.max_life")?;
        if max_life == 0 {
            return Err(ContentError::FieldInvalid {
                path: "sorceress.starting_life.max_life".to_owned(),
                detail: "starting life must be positive".to_owned(),
            });
        }

        let hand_record = manifest.record("run.first_hand")?;
        let RecordData::RunFirstHand {
            hand_size,
            one_per_tree,
            tree_count,
        } = hand_record.data()
        else {
            return Err(ContentError::RecordTypeMismatch {
                record_id: "run.first_hand".to_owned(),
                expected: "run.first_hand",
                found: hand_record.record_type().as_str().to_owned(),
            });
        };
        let hand_size = u32_field(*hand_size, "run.first_hand.hand_size")?;
        let tree_count = u32_field(*tree_count, "run.first_hand.tree_count")?;
        let one_per_tree = *one_per_tree;

        let initial_record = manifest.record("run.initial_skills")?;
        let RecordData::RunInitialSkills {
            learned_skill_count,
        } = initial_record.data()
        else {
            return Err(ContentError::RecordTypeMismatch {
                record_id: "run.initial_skills".to_owned(),
                expected: "run.initial_skills",
                found: initial_record.record_type().as_str().to_owned(),
            });
        };
        let learned_skill_count = u32_field(
            *learned_skill_count,
            "run.initial_skills.learned_skill_count",
        )?;

        let content_hash = manifest.content_hash().as_str().to_owned();
        let content_version = ContentVersion::new(format!("{CONTENT_SCHEMA}:{content_hash}"))
            .map_err(|_| ContentError::FieldInvalid {
                path: "content_version".to_owned(),
                detail: "content version token must be non-empty".to_owned(),
            })?;

        let verified = Self {
            content_version,
            content_hash,
            class: SupportedClass::Sorceress,
            act: SupportedAct::ActI,
            attributes,
            max_life,
            hand_size,
            one_per_tree,
            tree_count,
            learned_skill_count,
        };
        verified.validate_game_initial()?;
        Ok(verified)
    }

    /// Re-validate the slice's card/health/learned-skill facts against the simulation's
    /// evidenced Sorceress opening hand. Called by the verified constructor at `Game::new`.
    pub(crate) fn validate_game_initial(&self) -> Result<(), ContentError> {
        if self.max_life == 0 {
            return Err(ContentError::FieldInvalid {
                path: "sorceress.starting_life.max_life".to_owned(),
                detail: "starting life must be positive".to_owned(),
            });
        }
        if self.learned_skill_count != 0 {
            return Err(ContentError::Unsupported {
                code: "CONTENT_SLICE_UNSUPPORTED",
                detail: format!(
                    "Sorceress initial learned_skill_count must be 0, got {}",
                    self.learned_skill_count
                ),
            });
        }
        if !self.one_per_tree
            || self.hand_size != SORCERESS_TREE_COUNT as u32
            || self.tree_count != SORCERESS_TREE_COUNT as u32
            || SORCERESS_OPENING_HAND.len() as u32 != self.hand_size
        {
            return Err(ContentError::Unsupported {
                code: "CONTENT_SLICE_UNSUPPORTED",
                detail: format!(
                    "evidenced Sorceress opening hand is {} cards, one per each of {} trees; content declares hand_size={} tree_count={} one_per_tree={}",
                    SORCERESS_TREE_COUNT,
                    SORCERESS_TREE_COUNT,
                    self.hand_size,
                    self.tree_count,
                    self.one_per_tree
                ),
            });
        }
        let mut trees: Vec<u8> = SORCERESS_OPENING_HAND
            .iter()
            .map(|card| card.tree())
            .collect();
        trees.sort_unstable();
        trees.dedup();
        if trees.len() != self.tree_count as usize
            || !SORCERESS_OPENING_HAND
                .iter()
                .all(|card| card.level == 1 && is_sorceress_opening_skill(card.skill))
        {
            return Err(ContentError::Unsupported {
                code: "CONTENT_SLICE_UNSUPPORTED",
                detail: "opening hand does not cover one level-1 card per Sorceress tree"
                    .to_owned(),
            });
        }
        Ok(())
    }

    /// Canonical content version token bound to the verified manifest hash.
    pub fn content_version(&self) -> &ContentVersion {
        &self.content_version
    }

    /// Verified content manifest SHA-256 hex.
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Supported class for this verified slice (always Sorceress).
    pub const fn supported_class(&self) -> SupportedClass {
        self.class
    }

    /// Supported act for this verified slice (always Act I).
    pub const fn supported_act(&self) -> SupportedAct {
        self.act
    }

    /// Evidenced base attributes.
    pub const fn attributes(&self) -> HeroAttributes {
        self.attributes
    }

    /// Evidenced level-1 maximum life.
    pub const fn max_life(&self) -> u32 {
        self.max_life
    }

    /// First-hand card count (`run.first_hand.hand_size`).
    pub const fn hand_size(&self) -> u32 {
        self.hand_size
    }

    /// Whether the first hand takes one card per tree.
    pub const fn one_per_tree(&self) -> bool {
        self.one_per_tree
    }

    /// Class tree count (`run.first_hand.tree_count`).
    pub const fn tree_count(&self) -> u32 {
        self.tree_count
    }

    /// Initial learned-skill count (`run.initial_skills.learned_skill_count`).
    pub const fn learned_skill_count(&self) -> u32 {
        self.learned_skill_count
    }
}

fn u32_field(value: u64, path: &str) -> Result<u32, ContentError> {
    u32::try_from(value).map_err(|_| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: format!("value {value} does not fit the simulation's u32 range"),
    })
}
