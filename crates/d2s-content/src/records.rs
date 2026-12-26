//! Exact Gate 0 typed record types, extractor mapping and record validation.

use serde_json::{Map, Value};

use crate::canonical::{canonical_json, check_exact_keys, require_field, sha256_hex};
use crate::error::ContentError;
use crate::types::{
    ClassId, RecordId, Sha256Hex, SourceId, expect_bool, expect_object, parse_safe_uint,
};

/// Exact typed record type allow-list: the four Gate 0 record types plus
/// the two Sorceress opening-evidence record types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecordType {
    /// `class.base_attributes`
    ClassBaseAttributes,
    /// `class.starting_life`
    ClassStartingLife,
    /// `class.initial_mana`: class-scoped initial mana rule (Sorceress only).
    ClassMana,
    /// `class.opening_skills`: class-scoped basic normal opening skills
    /// (Sorceress only).
    ClassOpeningSkills,
    /// `run.first_hand`
    RunFirstHand,
    /// `run.initial_skills`
    RunInitialSkills,
}

impl RecordType {
    pub const ALL: [RecordType; 6] = [
        RecordType::ClassBaseAttributes,
        RecordType::ClassStartingLife,
        RecordType::ClassMana,
        RecordType::ClassOpeningSkills,
        RecordType::RunFirstHand,
        RecordType::RunInitialSkills,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "class.base_attributes" => Some(Self::ClassBaseAttributes),
            "class.starting_life" => Some(Self::ClassStartingLife),
            "class.initial_mana" => Some(Self::ClassMana),
            "class.opening_skills" => Some(Self::ClassOpeningSkills),
            "run.first_hand" => Some(Self::RunFirstHand),
            "run.initial_skills" => Some(Self::RunInitialSkills),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ClassBaseAttributes => "class.base_attributes",
            Self::ClassStartingLife => "class.starting_life",
            Self::ClassMana => "class.initial_mana",
            Self::ClassOpeningSkills => "class.opening_skills",
            Self::RunFirstHand => "run.first_hand",
            Self::RunInitialSkills => "run.initial_skills",
        }
    }

    pub fn is_class_scoped(&self) -> bool {
        matches!(
            self,
            Self::ClassBaseAttributes
                | Self::ClassStartingLife
                | Self::ClassMana
                | Self::ClassOpeningSkills
        )
    }

    pub fn required_source_count(&self) -> usize {
        match self {
            Self::ClassBaseAttributes | Self::ClassStartingLife => 1,
            Self::ClassMana => 2,
            Self::ClassOpeningSkills => 4,
            Self::RunFirstHand | Self::RunInitialSkills => 2,
        }
    }
}

impl RecordType {
    /// Required record-id suffix for class-scoped record types. Class-scoped
    /// record ids are bound to validated class context as
    /// `<class_id>.base_attributes` / `<class_id>.starting_life`.
    pub fn class_scoped_id_suffix(&self) -> Option<&'static str> {
        match self {
            Self::ClassBaseAttributes => Some("base_attributes"),
            Self::ClassStartingLife => Some("starting_life"),
            Self::ClassMana => Some("initial_mana"),
            Self::ClassOpeningSkills => Some("opening_skills"),
            Self::RunFirstHand | Self::RunInitialSkills => None,
        }
    }
}

/// Enforce the class-context/id binding for a record:
///
/// - Class-scoped record types must have data with a validated `class_id` and
///   a record id exactly `<class_id>.<suffix>` (`base_attributes` or
///   `starting_life`). This applies at every construction path, including
///   caller-built `RecordFact`s and manifest JSON validation.
/// - Class-generic `run.*` records must not carry `class_id`.
pub(crate) fn validate_record_class_binding(
    record_id: &str,
    record_type: RecordType,
    class_id: Option<&ClassId>,
) -> Result<(), ContentError> {
    match record_type.class_scoped_id_suffix() {
        Some(suffix) => {
            let Some(class_id) = class_id else {
                return Err(ContentError::ClassContextInvalid {
                    record_id: record_id.to_owned(),
                    detail: "class-scoped record data lacks class_id".to_owned(),
                });
            };
            let expected = format!("{}.{}", class_id.as_str(), suffix);
            if record_id != expected {
                return Err(ContentError::ClassContextInvalid {
                    record_id: record_id.to_owned(),
                    detail: format!(
                        "class-scoped record id must be <class_id>.{suffix} for class_id {} (expected {expected:?})",
                        class_id.as_str()
                    ),
                });
            }
        }
        None => {
            if class_id.is_some() {
                return Err(ContentError::ClassGenericFieldForbidden {
                    record_id: record_id.to_owned(),
                    field: "class_id".to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// Approved narrow Gate 0 extractors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Extractor {
    WikiClassTableAttributes,
    WikiClassTableStartingLife,
    WikiClassTableMana,
    WikiSkillPagesOpeningSkills,
    WikiRunFirstHand,
    WikiRunInitialSkills,
}

impl Extractor {
    pub const ALL: [Extractor; 6] = [
        Extractor::WikiClassTableAttributes,
        Extractor::WikiClassTableStartingLife,
        Extractor::WikiClassTableMana,
        Extractor::WikiSkillPagesOpeningSkills,
        Extractor::WikiRunFirstHand,
        Extractor::WikiRunInitialSkills,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "wiki.class_table.attributes" => Some(Self::WikiClassTableAttributes),
            "wiki.class_table.starting_life" => Some(Self::WikiClassTableStartingLife),
            "wiki.class_table.initial_mana" => Some(Self::WikiClassTableMana),
            "wiki.skill_pages.opening_skills" => Some(Self::WikiSkillPagesOpeningSkills),
            "wiki.run.first_hand" => Some(Self::WikiRunFirstHand),
            "wiki.run.initial_skills" => Some(Self::WikiRunInitialSkills),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::WikiClassTableAttributes => "wiki.class_table.attributes",
            Self::WikiClassTableStartingLife => "wiki.class_table.starting_life",
            Self::WikiClassTableMana => "wiki.class_table.initial_mana",
            Self::WikiSkillPagesOpeningSkills => "wiki.skill_pages.opening_skills",
            Self::WikiRunFirstHand => "wiki.run.first_hand",
            Self::WikiRunInitialSkills => "wiki.run.initial_skills",
        }
    }

    pub fn output_type(&self) -> RecordType {
        match self {
            Self::WikiClassTableAttributes => RecordType::ClassBaseAttributes,
            Self::WikiClassTableStartingLife => RecordType::ClassStartingLife,
            Self::WikiClassTableMana => RecordType::ClassMana,
            Self::WikiSkillPagesOpeningSkills => RecordType::ClassOpeningSkills,
            Self::WikiRunFirstHand => RecordType::RunFirstHand,
            Self::WikiRunInitialSkills => RecordType::RunInitialSkills,
        }
    }

    pub fn is_class_scoped(&self) -> bool {
        self.output_type().is_class_scoped()
    }

    pub fn source_count(&self) -> usize {
        self.output_type().required_source_count()
    }
}

/// Typed numeric/statistical record facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordData {
    /// `class.base_attributes`: class-scoped starting attributes.
    ClassBaseAttributes {
        class_id: ClassId,
        strength: u64,
        dexterity: u64,
        vitality: u64,
        energy: u64,
    },
    /// `class.starting_life`: class-scoped maximum life at level 1.
    ClassStartingLife { class_id: ClassId, max_life: u64 },
    /// `class.initial_mana`: class-scoped initial mana rule (Sorceress evidence).
    ClassMana(crate::sorceress::ClassManaData),
    /// `class.opening_skills`: class-scoped basic normal opening skills
    /// (Sorceress evidence).
    OpeningSkills(Box<crate::sorceress::OpeningSkillsData>),
    /// `run.first_hand`: class-generic first-hand structure.
    RunFirstHand {
        hand_size: u64,
        one_per_tree: bool,
        tree_count: u64,
    },
    /// `run.initial_skills`: class-generic initial learned-skill state.
    RunInitialSkills { learned_skill_count: u64 },
}

impl RecordData {
    pub fn record_type(&self) -> RecordType {
        match self {
            Self::ClassBaseAttributes { .. } => RecordType::ClassBaseAttributes,
            Self::ClassStartingLife { .. } => RecordType::ClassStartingLife,
            Self::ClassMana(_) => RecordType::ClassMana,
            Self::OpeningSkills(_) => RecordType::ClassOpeningSkills,
            Self::RunFirstHand { .. } => RecordType::RunFirstHand,
            Self::RunInitialSkills { .. } => RecordType::RunInitialSkills,
        }
    }

    pub fn class_id(&self) -> Option<&ClassId> {
        match self {
            Self::ClassBaseAttributes { class_id, .. }
            | Self::ClassStartingLife { class_id, .. } => Some(class_id),
            Self::ClassMana(data) => Some(data.class_id()),
            Self::OpeningSkills(data) => Some(data.class_id()),
            Self::RunFirstHand { .. } | Self::RunInitialSkills { .. } => None,
        }
    }

    /// Check stored typed values against Gate 0 constraints (all values are
    /// exact safe non-negative integers; class-generic data has no class).
    pub fn validate(&self, record_id: &str) -> Result<(), ContentError> {
        let check_safe = |value: u64, field: &str| -> Result<(), ContentError> {
            if value > crate::types::MAX_SAFE_INTEGER {
                return Err(ContentError::FieldInvalid {
                    path: field.to_owned(),
                    detail: format!(
                        "value {value} exceeds the exact safe-integer range (<= {})",
                        crate::types::MAX_SAFE_INTEGER
                    ),
                });
            }
            Ok(())
        };
        match self {
            Self::ClassBaseAttributes {
                strength,
                dexterity,
                vitality,
                energy,
                ..
            } => {
                check_safe(*strength, "strength")?;
                check_safe(*dexterity, "dexterity")?;
                check_safe(*vitality, "vitality")?;
                check_safe(*energy, "energy")?;
            }
            Self::ClassStartingLife { max_life, .. } => {
                check_safe(*max_life, "max_life")?;
            }
            Self::ClassMana(data) => {
                data.validate(record_id)?;
            }
            Self::OpeningSkills(data) => {
                data.validate(record_id)?;
            }
            Self::RunFirstHand {
                hand_size,
                one_per_tree,
                tree_count,
            } => {
                check_safe(*hand_size, "hand_size")?;
                check_safe(*tree_count, "tree_count")?;
                if *hand_size < 1 || *tree_count < 1 {
                    return Err(ContentError::FieldInvalid {
                        path: format!("record {record_id}"),
                        detail: "hand_size and tree_count must be >= 1".to_owned(),
                    });
                }
                if !*one_per_tree {
                    return Err(ContentError::FieldInvalid {
                        path: format!("record {record_id}"),
                        detail: "one_per_tree must be true".to_owned(),
                    });
                }
            }
            Self::RunInitialSkills {
                learned_skill_count,
            } => {
                if *learned_skill_count != 0 {
                    return Err(ContentError::FieldInvalid {
                        path: format!("record {record_id}"),
                        detail: "learned_skill_count must be 0".to_owned(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Canonical data object serialization (canonical key sorting happens in
    /// the canonical JSON writer).
    pub fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        match self {
            Self::ClassBaseAttributes {
                class_id,
                strength,
                dexterity,
                vitality,
                energy,
            } => {
                object.insert(
                    "class_id".to_owned(),
                    Value::String(class_id.as_str().to_owned()),
                );
                object.insert("strength".to_owned(), Value::from(*strength));
                object.insert("dexterity".to_owned(), Value::from(*dexterity));
                object.insert("vitality".to_owned(), Value::from(*vitality));
                object.insert("energy".to_owned(), Value::from(*energy));
            }
            Self::ClassStartingLife { class_id, max_life } => {
                object.insert(
                    "class_id".to_owned(),
                    Value::String(class_id.as_str().to_owned()),
                );
                object.insert("max_life".to_owned(), Value::from(*max_life));
            }
            Self::ClassMana(data) => return data.to_json_value(),
            Self::OpeningSkills(data) => return data.to_json_value(),
            Self::RunFirstHand {
                hand_size,
                one_per_tree,
                tree_count,
            } => {
                object.insert("hand_size".to_owned(), Value::from(*hand_size));
                object.insert("one_per_tree".to_owned(), Value::Bool(*one_per_tree));
                object.insert("tree_count".to_owned(), Value::from(*tree_count));
            }
            Self::RunInitialSkills {
                learned_skill_count,
            } => {
                object.insert(
                    "learned_skill_count".to_owned(),
                    Value::from(*learned_skill_count),
                );
            }
        }
        Value::Object(object)
    }

    /// Parse exact typed record data for a known record type.
    pub fn from_json_value(
        record_type: RecordType,
        value: &Value,
        record_id: &str,
        path: &str,
    ) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        match record_type {
            RecordType::ClassBaseAttributes => {
                let class_id = parse_class_id_field(object, path, record_id)?;
                check_exact_keys(
                    object,
                    &["class_id", "strength", "dexterity", "vitality", "energy"],
                    &["strength", "dexterity", "vitality", "energy"],
                    path,
                )?;
                let strength = parse_safe_uint(
                    require_field(object, "strength", path)?,
                    &format!("{path}.strength"),
                )?;
                let dexterity = parse_safe_uint(
                    require_field(object, "dexterity", path)?,
                    &format!("{path}.dexterity"),
                )?;
                let vitality = parse_safe_uint(
                    require_field(object, "vitality", path)?,
                    &format!("{path}.vitality"),
                )?;
                let energy = parse_safe_uint(
                    require_field(object, "energy", path)?,
                    &format!("{path}.energy"),
                )?;
                let data = Self::ClassBaseAttributes {
                    class_id,
                    strength,
                    dexterity,
                    vitality,
                    energy,
                };
                data.validate(record_id)?;
                Ok(data)
            }
            RecordType::ClassStartingLife => {
                let class_id = parse_class_id_field(object, path, record_id)?;
                check_exact_keys(object, &["class_id", "max_life"], &["max_life"], path)?;
                let max_life = parse_safe_uint(
                    require_field(object, "max_life", path)?,
                    &format!("{path}.max_life"),
                )?;
                let data = Self::ClassStartingLife { class_id, max_life };
                data.validate(record_id)?;
                Ok(data)
            }
            RecordType::ClassMana => Ok(Self::ClassMana(
                crate::sorceress::ClassManaData::from_object(object, record_id, path)?,
            )),
            RecordType::ClassOpeningSkills => Ok(Self::OpeningSkills(Box::new(
                crate::sorceress::OpeningSkillsData::from_object(object, record_id, path)?,
            ))),
            RecordType::RunFirstHand => {
                if object.contains_key("class_id") {
                    return Err(ContentError::ClassGenericFieldForbidden {
                        record_id: record_id.to_owned(),
                        field: "class_id".to_owned(),
                    });
                }
                check_exact_keys(
                    object,
                    &["hand_size", "one_per_tree", "tree_count"],
                    &["hand_size", "one_per_tree", "tree_count"],
                    path,
                )?;
                let hand_size = parse_safe_uint(
                    require_field(object, "hand_size", path)?,
                    &format!("{path}.hand_size"),
                )?;
                let one_per_tree = expect_bool(
                    require_field(object, "one_per_tree", path)?,
                    &format!("{path}.one_per_tree"),
                )?;
                let tree_count = parse_safe_uint(
                    require_field(object, "tree_count", path)?,
                    &format!("{path}.tree_count"),
                )?;
                let data = Self::RunFirstHand {
                    hand_size,
                    one_per_tree,
                    tree_count,
                };
                data.validate(record_id)?;
                Ok(data)
            }
            RecordType::RunInitialSkills => {
                if object.contains_key("class_id") {
                    return Err(ContentError::ClassGenericFieldForbidden {
                        record_id: record_id.to_owned(),
                        field: "class_id".to_owned(),
                    });
                }
                check_exact_keys(
                    object,
                    &["learned_skill_count"],
                    &["learned_skill_count"],
                    path,
                )?;
                let learned_skill_count = parse_safe_uint(
                    require_field(object, "learned_skill_count", path)?,
                    &format!("{path}.learned_skill_count"),
                )?;
                let data = Self::RunInitialSkills {
                    learned_skill_count,
                };
                data.validate(record_id)?;
                Ok(data)
            }
        }
    }
}

pub(crate) fn parse_class_id_field(
    object: &Map<String, Value>,
    path: &str,
    record_id: &str,
) -> Result<ClassId, ContentError> {
    let Some(value) = object.get("class_id") else {
        return Err(ContentError::ClassContextInvalid {
            record_id: record_id.to_owned(),
            detail: format!("{path}.class_id is required for class-scoped record"),
        });
    };
    let raw = value
        .as_str()
        .ok_or_else(|| ContentError::ClassContextInvalid {
            record_id: record_id.to_owned(),
            detail: format!("{path}.class_id must be a lowercase class id string"),
        })?;
    ClassId::parse(raw).map_err(|_| ContentError::ClassContextInvalid {
        record_id: record_id.to_owned(),
        detail: format!("{path}.class_id {raw:?} must be a lowercase class id"),
    })
}

/// A typed record fact before manifest hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordFact {
    pub id: RecordId,
    pub source_refs: Vec<SourceId>,
    pub data: RecordData,
}

impl RecordFact {
    /// Construct a typed record fact while enforcing record-data constraints
    /// and the class-scoped/class-generic id binding.
    pub fn new(
        id: RecordId,
        source_refs: Vec<SourceId>,
        data: RecordData,
    ) -> Result<Self, ContentError> {
        data.validate(id.as_str())?;
        validate_record_class_binding(id.as_str(), data.record_type(), data.class_id())?;
        Ok(Self {
            id,
            source_refs,
            data,
        })
    }
}

/// Approved input record specification with validated class context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSpec {
    id: RecordId,
    record_type: RecordType,
    extractor: Extractor,
    sources: Vec<SourceId>,
    class_id: Option<ClassId>,
}

impl RecordSpec {
    pub(crate) fn new(
        id: RecordId,
        record_type: RecordType,
        extractor: Extractor,
        sources: Vec<SourceId>,
        class_id: Option<ClassId>,
    ) -> Self {
        Self {
            id,
            record_type,
            extractor,
            sources,
            class_id,
        }
    }

    pub fn id(&self) -> &RecordId {
        &self.id
    }

    pub fn record_type(&self) -> RecordType {
        self.record_type
    }

    pub fn extractor(&self) -> Extractor {
        self.extractor
    }

    pub fn sources(&self) -> &[SourceId] {
        &self.sources
    }

    /// Validated class context for class-scoped records; `None` for
    /// class-generic `run.*` records.
    pub fn class_id(&self) -> Option<&ClassId> {
        self.class_id.as_ref()
    }

    /// Validate extracted typed data against this record spec, including
    /// exact type and class context (class-scoped data must match the
    /// validated `class_id` args; generic run data carries no class_id).
    pub fn validate_data(&self, data: &RecordData) -> Result<(), ContentError> {
        if data.record_type() != self.record_type {
            return Err(ContentError::RecordTypeMismatch {
                record_id: self.id.to_string(),
                expected: self.record_type.as_str(),
                found: data.record_type().as_str().to_owned(),
            });
        }
        data.validate(self.id.as_str())?;
        if self.extractor.is_class_scoped() {
            let expected =
                self.class_id
                    .as_ref()
                    .ok_or_else(|| ContentError::ClassContextInvalid {
                        record_id: self.id.to_string(),
                        detail: "class-scoped record spec lacks validated class context".to_owned(),
                    })?;
            let found = data
                .class_id()
                .ok_or_else(|| ContentError::ClassContextInvalid {
                    record_id: self.id.to_string(),
                    detail: "class-scoped record data lacks class_id".to_owned(),
                })?;
            if found != expected {
                return Err(ContentError::ClassContextInvalid {
                    record_id: self.id.to_string(),
                    detail: format!(
                        "data.class_id {} does not match validated input class_id {}",
                        found, expected
                    ),
                });
            }
        } else if data.class_id().is_some() {
            return Err(ContentError::ClassGenericFieldForbidden {
                record_id: self.id.to_string(),
                field: "class_id".to_owned(),
            });
        }
        validate_record_class_binding(self.id.as_str(), self.record_type, data.class_id())?;
        Ok(())
    }

    /// Build a typed record fact from extracted data, validating class
    /// context and the exact type.
    pub fn build_fact(&self, data: RecordData) -> Result<RecordFact, ContentError> {
        self.validate_data(&data)?;
        Ok(RecordFact {
            id: self.id.clone(),
            source_refs: self.sources.clone(),
            data,
        })
    }
}

/// Validated manifest record with canonical sorted refs and stored hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentRecord {
    id: RecordId,
    record_type: RecordType,
    source_refs: Vec<SourceId>,
    data: RecordData,
    record_hash: Sha256Hex,
}

impl ContentRecord {
    /// Build a record from a fact: validates data/class rules, sorts and
    /// deduplicates source refs, counts refs per type and computes the
    /// canonical per-record SHA-256.
    pub fn from_fact(fact: RecordFact) -> Result<Self, ContentError> {
        let record_type = fact.data.record_type();
        fact.data.validate(fact.id.as_str())?;
        validate_record_class_binding(fact.id.as_str(), record_type, fact.data.class_id())?;
        if fact.source_refs.is_empty() {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: fact.id.to_string(),
                detail: "record must reference at least one source".to_owned(),
            });
        }
        let mut source_refs = fact.source_refs;
        source_refs.sort_by(|a, b| crate::canonical::compare_utf16(a.as_str(), b.as_str()));
        for pair in source_refs.windows(2) {
            if pair[0] == pair[1] {
                return Err(ContentError::RecordSourcesInvalid {
                    record_id: fact.id.to_string(),
                    detail: format!("source {} is listed twice", pair[0]),
                });
            }
        }
        if source_refs.len() != record_type.required_source_count() {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: fact.id.to_string(),
                detail: format!(
                    "record type {} requires exactly {} source reference(s), got {}",
                    record_type.as_str(),
                    record_type.required_source_count(),
                    source_refs.len()
                ),
            });
        }
        let record_hash =
            compute_record_hash(fact.id.as_str(), record_type, &source_refs, &fact.data)?;
        Ok(Self {
            id: fact.id,
            record_type,
            source_refs,
            data: fact.data,
            record_hash,
        })
    }

    pub(crate) fn from_declared(
        id: RecordId,
        record_type: RecordType,
        source_refs: Vec<SourceId>,
        data: RecordData,
        record_hash: Sha256Hex,
    ) -> Self {
        Self {
            id,
            record_type,
            source_refs,
            data,
            record_hash,
        }
    }

    /// Validate stored record type/data/class-context/id binding. This is
    /// applied at manifest validation for records parsed from JSON so a
    /// caller cannot bypass class scoping by supplying recomputed hashes.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.record_type != self.data.record_type() {
            return Err(ContentError::RecordTypeMismatch {
                record_id: self.id.to_string(),
                expected: self.record_type.as_str(),
                found: self.data.record_type().as_str().to_owned(),
            });
        }
        self.data.validate(self.id.as_str())?;
        validate_record_class_binding(self.id.as_str(), self.record_type, self.data.class_id())?;
        Ok(())
    }

    pub fn id(&self) -> &RecordId {
        &self.id
    }

    pub fn record_type(&self) -> RecordType {
        self.record_type
    }

    pub fn source_refs(&self) -> &[SourceId] {
        &self.source_refs
    }

    pub fn data(&self) -> &RecordData {
        &self.data
    }

    pub fn record_hash(&self) -> &Sha256Hex {
        &self.record_hash
    }

    /// Recompute the canonical per-record SHA-256 (excluding `record_hash`).
    pub fn compute_hash(&self) -> Result<Sha256Hex, ContentError> {
        compute_record_hash(
            self.id.as_str(),
            self.record_type,
            &self.source_refs,
            &self.data,
        )
    }
}

/// Canonical per-record hash:
/// `sha256(canonical_json({id, type, source_refs, data}))`.
pub fn compute_record_hash(
    id: &str,
    record_type: RecordType,
    source_refs: &[SourceId],
    data: &RecordData,
) -> Result<Sha256Hex, ContentError> {
    let mut sorted_refs: Vec<&SourceId> = source_refs.iter().collect();
    sorted_refs.sort_by(|a, b| crate::canonical::compare_utf16(a.as_str(), b.as_str()));
    let mut object = Map::new();
    object.insert("id".to_owned(), Value::String(id.to_owned()));
    object.insert(
        "type".to_owned(),
        Value::String(record_type.as_str().to_owned()),
    );
    object.insert(
        "source_refs".to_owned(),
        Value::Array(
            sorted_refs
                .into_iter()
                .map(|source| Value::String(source.as_str().to_owned()))
                .collect(),
        ),
    );
    object.insert("data".to_owned(), data.to_json_value());
    let canonical = canonical_json(&Value::Object(object))?;
    Ok(Sha256Hex::from_computed_hex(sha256_hex(
        canonical.as_bytes(),
    )))
}
