//! Canonical `ui.json` declarations for the seven visual descriptors.
//!
//! Only visual selection fields are read. Skill-tree page/row/column values are
//! deliberately ignored: they do not describe the 2D icon-sheet crop.

use serde_json::{Map, Value};

use super::{
    CLASSIC_UI_SKILL_ICON_SIZE, CLASSIC_UI_SKILL_SHEET_COLUMNS, CLASSIC_UI_SOR_SKILL_SHEET_COUNT,
    NormalCardAssetError, NormalCardSourceId, NormalCardVisualKey, NormalCardVisualSourceKind,
    UI_MANIFEST_PATH,
};

pub(super) fn validate(bytes: &[u8]) -> Result<(), NormalCardAssetError> {
    let value = match crate::terrain::parse_strict_json_bytes(bytes, UI_MANIFEST_PATH) {
        Ok(value) => value,
        Err(crate::terrain::TerrainError::DuplicateJsonKey { key, .. }) => {
            return Err(NormalCardAssetError::DuplicateJsonKey { key });
        }
        Err(error) => {
            return Err(NormalCardAssetError::ManifestJson {
                reason: error.to_string(),
            });
        }
    };
    let root = require_object(&value, UI_MANIFEST_PATH)?;
    let skill_icons = required_object(root, UI_MANIFEST_PATH, "skillIcons")?;
    let icon_size = required_u32(skill_icons, "ui.json.skillIcons", "size")?;
    if icon_size != CLASSIC_UI_SKILL_ICON_SIZE {
        return Err(NormalCardAssetError::DeclarationMismatch {
            field: "ui.json.skillIcons.size".to_string(),
            expected: CLASSIC_UI_SKILL_ICON_SIZE.to_string(),
            actual: icon_size.to_string(),
        });
    }

    let sheets = required_object(skill_icons, "ui.json.skillIcons", "sheets")?;
    let sor = required_object(sheets, "ui.json.skillIcons.sheets", "sor")?;
    expect_string(
        sor,
        "ui.json.skillIcons.sheets.sor",
        "file",
        NormalCardSourceId::SkillIconsSor.path(),
    )?;
    expect_u32(
        sor,
        "ui.json.skillIcons.sheets.sor",
        "columns",
        CLASSIC_UI_SKILL_SHEET_COLUMNS,
    )?;
    expect_u32(
        sor,
        "ui.json.skillIcons.sheets.sor",
        "count",
        CLASSIC_UI_SOR_SKILL_SHEET_COUNT,
    )?;

    let skills = required_object(skill_icons, "ui.json.skillIcons", "skills")?;
    for key in [
        NormalCardVisualKey::FrozenArmor,
        NormalCardVisualKey::Warmth,
        NormalCardVisualKey::Telekinesis,
    ] {
        let descriptor = key.descriptor();
        let NormalCardVisualSourceKind::SkillFrame { frame } = descriptor.source_kind else {
            return Err(NormalCardAssetError::InvalidField {
                subject: "Normal-card descriptor".to_string(),
                field: descriptor.manifest_key.to_string(),
                reason: "skill visual is not declared as a skill frame".to_string(),
            });
        };
        let subject = format!("ui.json.skillIcons.skills.{}", descriptor.manifest_key);
        let skill = required_object(skills, "ui.json.skillIcons.skills", descriptor.manifest_key)?;
        expect_string(skill, &subject, "sheet", "sor")?;
        expect_u32(skill, &subject, "frame", frame)?;
    }

    let items = required_object(root, UI_MANIFEST_PATH, "itemIcons")?;
    for key in [
        NormalCardVisualKey::SmallCharm,
        NormalCardVisualKey::Amulet,
        NormalCardVisualKey::Boots,
        NormalCardVisualKey::Ring,
    ] {
        let descriptor = key.descriptor();
        if descriptor.source_kind != NormalCardVisualSourceKind::WholeItem {
            return Err(NormalCardAssetError::InvalidField {
                subject: "Normal-card descriptor".to_string(),
                field: descriptor.manifest_key.to_string(),
                reason: "item visual is not declared as a whole image".to_string(),
            });
        }
        expect_string(
            items,
            "ui.json.itemIcons",
            descriptor.manifest_key,
            descriptor.source.path(),
        )?;
    }
    Ok(())
}

fn required_field<'a>(
    object: &'a Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<&'a Value, NormalCardAssetError> {
    object
        .get(field)
        .ok_or_else(|| NormalCardAssetError::MissingField {
            subject: subject.to_string(),
            field: field.to_string(),
        })
}

fn require_object<'a>(
    value: &'a Value,
    subject: &str,
) -> Result<&'a Map<String, Value>, NormalCardAssetError> {
    value
        .as_object()
        .ok_or_else(|| NormalCardAssetError::NotAnObject {
            subject: subject.to_string(),
        })
}

fn required_object<'a>(
    object: &'a Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<&'a Map<String, Value>, NormalCardAssetError> {
    require_object(
        required_field(object, subject, field)?,
        &format!("{subject}.{field}"),
    )
}

fn required_u32(
    object: &Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<u32, NormalCardAssetError> {
    let value = required_field(object, subject, field)?;
    let Some(number) = value.as_u64() else {
        return Err(NormalCardAssetError::InvalidField {
            subject: subject.to_string(),
            field: field.to_string(),
            reason: format!("expected a non-negative u32 integer, found {value}"),
        });
    };
    u32::try_from(number).map_err(|_| NormalCardAssetError::InvalidField {
        subject: subject.to_string(),
        field: field.to_string(),
        reason: format!("integer {number} exceeds u32"),
    })
}

fn expect_u32(
    object: &Map<String, Value>,
    subject: &str,
    field: &str,
    expected: u32,
) -> Result<(), NormalCardAssetError> {
    let actual = required_u32(object, subject, field)?;
    if actual != expected {
        return Err(NormalCardAssetError::DeclarationMismatch {
            field: format!("{subject}.{field}"),
            expected: expected.to_string(),
            actual: actual.to_string(),
        });
    }
    Ok(())
}

fn expect_string(
    object: &Map<String, Value>,
    subject: &str,
    field: &str,
    expected: &str,
) -> Result<(), NormalCardAssetError> {
    let value = required_field(object, subject, field)?;
    let Some(actual) = value.as_str() else {
        return Err(NormalCardAssetError::InvalidField {
            subject: subject.to_string(),
            field: field.to_string(),
            reason: format!("expected a string, found {value}"),
        });
    };
    if actual != expected {
        return Err(NormalCardAssetError::DeclarationMismatch {
            field: format!("{subject}.{field}"),
            expected: expected.to_string(),
            actual: actual.to_string(),
        });
    }
    Ok(())
}
