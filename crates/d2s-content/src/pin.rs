//! Build pin, build namespaces (game build vs desktop app release) and
//! per-source build provenance binding.

use serde_json::{Map, Value};

use crate::canonical::{check_exact_keys, require_field};
use crate::error::ContentError;
use crate::types::{expect_bool, expect_object, expect_string};

/// Pinned product: D2 Survivors, not Diablo II/D2R.
pub const REFERENCE_PRODUCT: &str = "D2 Survivors";
/// Pinned D2 Survivors behavior/game build (`YYYYMMDD.N` namespace).
pub const REFERENCE_BUILD: &str = "20261224.1";
/// Pinned behavior source commit.
pub const REFERENCE_COMMIT: &str = "b9cdbd537";
/// Pinned replay-kit id.
pub const REFERENCE_KIT_ID: &str = "20261224.1-b9cdbd537-2cb7169d4143";
/// Pinned replay-kit SHA-256.
pub const REFERENCE_KIT_SHA256: &str =
    "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98";
/// Desktop application release corresponding to the pinned game build
/// (`YYYY.MMDD.N` namespace; never compared raw to a game build).
pub const REFERENCE_APP_RELEASE: &str = "2026.1224.1";

const REFERENCE_KEYS: &[&str] = &["product", "build", "commit", "kit_id", "kit_sha256"];

/// Pinned provenance reference object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferencePin {
    product: String,
    build: String,
    commit: String,
    kit_id: String,
    kit_sha256: String,
}

impl ReferencePin {
    /// The exact pinned provenance from the current docs.
    pub fn pinned() -> Self {
        Self {
            product: REFERENCE_PRODUCT.to_owned(),
            build: REFERENCE_BUILD.to_owned(),
            commit: REFERENCE_COMMIT.to_owned(),
            kit_id: REFERENCE_KIT_ID.to_owned(),
            kit_sha256: REFERENCE_KIT_SHA256.to_owned(),
        }
    }

    pub fn product(&self) -> &str {
        &self.product
    }

    pub fn build(&self) -> &str {
        &self.build
    }

    pub fn commit(&self) -> &str {
        &self.commit
    }

    pub fn kit_id(&self) -> &str {
        &self.kit_id
    }

    pub fn kit_sha256(&self) -> &str {
        &self.kit_sha256
    }

    /// Require exactly the pinned reference; anything else is a provenance
    /// mismatch (including stale builds and wrong namespaces).
    pub fn validate_pinned(&self) -> Result<(), ContentError> {
        let mismatches = [
            ("product", self.product.as_str(), REFERENCE_PRODUCT),
            ("build", self.build.as_str(), REFERENCE_BUILD),
            ("commit", self.commit.as_str(), REFERENCE_COMMIT),
            ("kit_id", self.kit_id.as_str(), REFERENCE_KIT_ID),
            ("kit_sha256", self.kit_sha256.as_str(), REFERENCE_KIT_SHA256),
        ];
        for (field, actual, expected) in mismatches {
            if actual != expected {
                return Err(ContentError::ProvenanceMismatch {
                    detail: format!(
                        "reference.{field} is {actual:?}, expected pinned {expected:?}"
                    ),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_exact_keys(object, REFERENCE_KEYS, REFERENCE_KEYS, path)?;
        let string_field = |key: &str| -> Result<String, ContentError> {
            let field = require_field(object, key, path)?;
            Ok(expect_string(field, &format!("{path}.{key}"))?.to_owned())
        };
        Ok(Self {
            product: string_field("product")?,
            build: string_field("build")?,
            commit: string_field("commit")?,
            kit_id: string_field("kit_id")?,
            kit_sha256: string_field("kit_sha256")?,
        })
    }

    pub fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("product".to_owned(), Value::String(self.product.clone()));
        object.insert("build".to_owned(), Value::String(self.build.clone()));
        object.insert("commit".to_owned(), Value::String(self.commit.clone()));
        object.insert("kit_id".to_owned(), Value::String(self.kit_id.clone()));
        object.insert(
            "kit_sha256".to_owned(),
            Value::String(self.kit_sha256.clone()),
        );
        Value::Object(object)
    }
}

/// Split a game build `YYYYMMDD.N` into year/month-day and patch strings.
fn split_game_build(value: &str) -> Option<(&str, &str, &str)> {
    if !value.is_ascii() {
        return None;
    }
    let bytes = value.as_bytes();
    if bytes.len() < 10 || bytes[8] != b'.' {
        return None;
    }
    let (date, patch) = value.split_at(8);
    let patch = patch.strip_prefix('.')?;
    if patch.is_empty() || !patch.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if !date.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((&date[0..4], &date[4..6], &date[6..8]))
}

/// Split an app release `YYYY.MMDD.N` into year/month-day and patch strings.
fn split_app_release(value: &str) -> Option<(&str, &str, &str)> {
    if !value.is_ascii() {
        return None;
    }
    let bytes = value.as_bytes();
    if bytes.len() < 11 || bytes[4] != b'.' || bytes[9] != b'.' {
        return None;
    }
    let year = &value[0..4];
    let month_day = &value[5..9];
    let patch = &value[10..];
    if !year.bytes().all(|byte| byte.is_ascii_digit())
        || !month_day.bytes().all(|byte| byte.is_ascii_digit())
        || patch.is_empty()
        || !patch.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((year, &month_day[0..2], &month_day[2..4]))
}

/// Map a game build (`20261224.1`) to its desktop app release
/// (`2026.1224.1`). Returns `None` for any other namespace.
pub fn game_build_to_app_release(game_build: &str) -> Option<String> {
    let (year, month, day, patch) = {
        let (year, month, day) = split_game_build(game_build)?;
        let patch = game_build.split_once('.')?.1;
        (year, month, day, patch)
    };
    Some(format!("{year}.{month}{day}.{patch}"))
}

/// Map a desktop app release (`2026.1224.1`) to its game build
/// (`20261224.1`). Returns `None` for any other namespace.
pub fn app_release_to_game_build(app_release: &str) -> Option<String> {
    let (year, month, day, patch) = {
        let (year, month, day) = split_app_release(app_release)?;
        let patch = app_release.rsplit_once('.')?.1;
        (year, month, day, patch)
    };
    Some(format!("{year}{month}{day}.{patch}"))
}

/// Game build (`YYYYMMDD.N` namespace), e.g. `20261224.1`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GameBuild(String);

impl GameBuild {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        if split_game_build(value).is_none() {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{value:?} is not a game build in the YYYYMMDD.N namespace (e.g. {REFERENCE_BUILD})"
                ),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn pinned() -> Self {
        Self(REFERENCE_BUILD.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn to_app_release(&self) -> AppRelease {
        let mapped = game_build_to_app_release(&self.0)
            .expect("a parsed game build always maps to an app release");
        AppRelease(mapped)
    }

    pub fn ensure_pinned(&self) -> Result<(), ContentError> {
        if self.0 != REFERENCE_BUILD {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "game build {} is stale/mismatched; expected pinned build {REFERENCE_BUILD}",
                    self.0
                ),
            });
        }
        Ok(())
    }
}

impl std::fmt::Display for GameBuild {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Desktop app release (`YYYY.MMDD.N` namespace), e.g. `2026.1224.1`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AppRelease(String);

impl AppRelease {
    pub fn parse(value: &str) -> Result<Self, ContentError> {
        if split_app_release(value).is_none() {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{value:?} is not a desktop app release in the YYYY.MMDD.N namespace (e.g. {REFERENCE_APP_RELEASE}); refusing to compare namespaces raw"
                ),
            });
        }
        Ok(Self(value.to_owned()))
    }

    pub fn pinned() -> Self {
        Self(REFERENCE_APP_RELEASE.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn to_game_build(&self) -> GameBuild {
        let mapped = app_release_to_game_build(&self.0)
            .expect("a parsed app release always maps to a game build");
        GameBuild(mapped)
    }

    /// Map to the game build and require it equals the pinned build.
    pub fn ensure_pinned(&self) -> Result<(), ContentError> {
        let mapped = self.to_game_build();
        if mapped.as_str() != REFERENCE_BUILD {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "app release {} maps to game build {}; expected pinned build {REFERENCE_BUILD} (app release {REFERENCE_APP_RELEASE})",
                    self.0, mapped
                ),
            });
        }
        Ok(())
    }
}

impl std::fmt::Display for AppRelease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Namespace of a source's build metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildNamespace {
    /// Wiki/game build (`YYYYMMDD.N`).
    GameBuild,
    /// Desktop app release stamp (`YYYY.MMDD.N`).
    AppRelease,
}

impl BuildNamespace {
    pub fn parse(value: &str, path: &str) -> Result<Self, ContentError> {
        match value {
            "game_build" => Ok(Self::GameBuild),
            "app_release" => Ok(Self::AppRelease),
            other => Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{path}.namespace is {other:?}; expected \"game_build\" or \"app_release\""
                ),
            }),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GameBuild => "game_build",
            Self::AppRelease => "app_release",
        }
    }
}

const SOURCE_BUILD_KEYS: &[&str] = &["namespace", "version", "game_build", "commit", "match"];

/// Per-source explicit build metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceBuild {
    namespace: BuildNamespace,
    version: Option<String>,
    game_build: Option<String>,
    commit: Option<String>,
    match_flag: bool,
}

fn is_commit_hash(value: &str) -> bool {
    (7..=40).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl SourceBuild {
    /// Build metadata for a wiki/game-build source stamped with an embedded
    /// build/commit. `match` is computed against the pinned values; a stale
    /// build is represented with `match = false` for reports, and rejected
    /// for normalized content.
    pub fn from_game_build(version: &str, commit: &str) -> Result<Self, ContentError> {
        let build = GameBuild::parse(version)?;
        if !is_commit_hash(commit) {
            return Err(ContentError::FieldInvalid {
                path: "build.commit".to_owned(),
                detail: format!("{commit:?} must be 7-40 lowercase hex characters"),
            });
        }
        let matches = build.as_str() == REFERENCE_BUILD && commit == REFERENCE_COMMIT;
        Ok(Self {
            namespace: BuildNamespace::GameBuild,
            version: Some(build.as_str().to_owned()),
            game_build: Some(build.as_str().to_owned()),
            commit: Some(commit.to_owned()),
            match_flag: matches,
        })
    }

    /// Build metadata mapped explicitly from a desktop app release stamp.
    pub fn from_app_release(app_release: &str) -> Result<Self, ContentError> {
        let release = AppRelease::parse(app_release)?;
        let mapped = release.to_game_build();
        let matches = mapped.as_str() == REFERENCE_BUILD;
        Ok(Self {
            namespace: BuildNamespace::AppRelease,
            version: Some(release.as_str().to_owned()),
            game_build: Some(mapped.as_str().to_owned()),
            commit: None,
            match_flag: matches,
        })
    }

    /// Report metadata for a build with no embedded build/commit stamp.
    pub fn missing_game_build() -> Self {
        Self {
            namespace: BuildNamespace::GameBuild,
            version: None,
            game_build: None,
            commit: None,
            match_flag: false,
        }
    }

    pub fn namespace(&self) -> BuildNamespace {
        self.namespace
    }

    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub fn game_build(&self) -> Option<&str> {
        self.game_build.as_deref()
    }

    pub fn commit(&self) -> Option<&str> {
        self.commit.as_deref()
    }

    /// The declared/computed `match` flag carried in the build object.
    pub fn matches_pinned(&self) -> bool {
        self.match_flag
    }

    pub(crate) fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_exact_keys(object, SOURCE_BUILD_KEYS, SOURCE_BUILD_KEYS, path)?;
        let namespace_value = expect_string(
            require_field(object, "namespace", path)?,
            &format!("{path}.namespace"),
        )?;
        let namespace = BuildNamespace::parse(namespace_value, path)?;
        let optional_string = |key: &str| -> Result<Option<String>, ContentError> {
            let field = require_field(object, key, path)?;
            match field {
                Value::Null => Ok(None),
                Value::String(text) => Ok(Some(text.clone())),
                _ => Err(ContentError::FieldInvalid {
                    path: format!("{path}.{key}"),
                    detail: "must be a string or null".to_owned(),
                }),
            }
        };
        let version = optional_string("version")?;
        let game_build = optional_string("game_build")?;
        let commit = optional_string("commit")?;
        let match_flag = expect_bool(
            require_field(object, "match", path)?,
            &format!("{path}.match"),
        )?;
        let build = Self {
            namespace,
            version,
            game_build,
            commit,
            match_flag,
        };
        build.validate_consistency(path)?;
        Ok(build)
    }

    /// Validate internal consistency of namespace fields (independent of
    /// whether the build matches the pin or is marked verified).
    pub fn validate_consistency(&self, path: &str) -> Result<(), ContentError> {
        match self.namespace {
            BuildNamespace::GameBuild => match (&self.version, &self.game_build, &self.commit) {
                (None, None, None) => {
                    if self.match_flag {
                        return Err(ContentError::ProvenanceMismatch {
                            detail: format!(
                                "{path}.match is true but no build/commit stamp is present"
                            ),
                        });
                    }
                }
                (Some(version), Some(game_build), Some(commit)) => {
                    GameBuild::parse(version).map_err(|_| {
                        ContentError::ProvenanceMismatch {
                            detail: format!(
                                "{path}.version {version:?} is not in the game_build namespace YYYYMMDD.N"
                            ),
                        }
                    })?;
                    if game_build != version {
                        return Err(ContentError::ProvenanceMismatch {
                            detail: format!(
                                "{path}.game_build {game_build:?} must equal version {version:?}"
                            ),
                        });
                    }
                    if !is_commit_hash(commit) {
                        return Err(ContentError::FieldInvalid {
                            path: format!("{path}.commit"),
                            detail: format!("{commit:?} must be 7-40 lowercase hex characters"),
                        });
                    }
                }
                _ => {
                    return Err(ContentError::FieldInvalid {
                        path: path.to_owned(),
                        detail: "game_build metadata must provide version, game_build and commit together (or all null for a missing stamp)".to_owned(),
                    });
                }
            },
            BuildNamespace::AppRelease => {
                let version =
                    self.version
                        .as_deref()
                        .ok_or_else(|| ContentError::FieldInvalid {
                            path: format!("{path}.version"),
                            detail: "app_release metadata requires a version string".to_owned(),
                        })?;
                let release = AppRelease::parse(version).map_err(|_| {
                    ContentError::ProvenanceMismatch {
                        detail: format!(
                            "{path}.version {version:?} is not in the app_release namespace YYYY.MMDD.N"
                        ),
                    }
                })?;
                let mapped = release.to_game_build();
                if self.game_build.as_deref() != Some(mapped.as_str()) {
                    return Err(ContentError::ProvenanceMismatch {
                        detail: format!(
                            "{path}.game_build {:?} must equal mapped game build {:?}",
                            self.game_build,
                            mapped.as_str()
                        ),
                    });
                }
                if self.commit.is_some() {
                    return Err(ContentError::FieldInvalid {
                        path: format!("{path}.commit"),
                        detail: "app_release metadata must have commit null".to_owned(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Require verified build-identical game-build provenance for normalized
    /// content.
    pub fn validate_for_content(&self, path: &str) -> Result<(), ContentError> {
        self.validate_consistency(path)?;
        if self.namespace != BuildNamespace::GameBuild {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{path}.namespace is {:?}; normalized content requires the game_build namespace (app release {REFERENCE_APP_RELEASE} maps to game build {REFERENCE_BUILD})",
                    self.namespace.as_str()
                ),
            });
        }
        let Some(version) = self.version.as_deref() else {
            return Err(ContentError::UnverifiedContent {
                detail: format!(
                    "{path}: source has no verified game build/commit stamp; content cannot be treated as verified"
                ),
            });
        };
        let game_build = self.game_build.as_deref().unwrap_or("");
        let commit = self.commit.as_deref().unwrap_or("");
        if version != REFERENCE_BUILD || game_build != REFERENCE_BUILD || commit != REFERENCE_COMMIT
        {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{path} declares game build {version:?} / commit {commit:?}; expected pinned build {REFERENCE_BUILD} / commit {REFERENCE_COMMIT}"
                ),
            });
        }
        if !self.match_flag {
            return Err(ContentError::UnverifiedContent {
                detail: format!(
                    "{path}.match is false; source build is not verified against the pinned build"
                ),
            });
        }
        Ok(())
    }

    /// Validate build metadata for an explicit source report (stale and
    /// missing stamps are reported, never imported).
    pub fn validate_for_report(&self, path: &str) -> Result<(), ContentError> {
        self.validate_consistency(path)?;
        let computed_match = match self.namespace {
            BuildNamespace::GameBuild => match (
                self.version.as_deref(),
                self.game_build.as_deref(),
                self.commit.as_deref(),
            ) {
                (Some(version), Some(game_build), Some(commit)) => {
                    version == REFERENCE_BUILD
                        && game_build == REFERENCE_BUILD
                        && commit == REFERENCE_COMMIT
                }
                _ => false,
            },
            BuildNamespace::AppRelease => {
                let mapped = self
                    .version
                    .as_deref()
                    .and_then(app_release_to_game_build)
                    .unwrap_or_default();
                mapped == REFERENCE_BUILD
            }
        };
        if self.match_flag != computed_match {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!(
                    "{path}.match is {} but build metadata evaluates to match={computed_match}",
                    self.match_flag
                ),
            });
        }
        Ok(())
    }

    pub fn to_json_value(&self) -> Value {
        let optional = |value: &Option<String>| match value {
            Some(text) => Value::String(text.clone()),
            None => Value::Null,
        };
        let mut object = Map::new();
        object.insert(
            "namespace".to_owned(),
            Value::String(self.namespace.as_str().to_owned()),
        );
        object.insert("version".to_owned(), optional(&self.version));
        object.insert("game_build".to_owned(), optional(&self.game_build));
        object.insert("commit".to_owned(), optional(&self.commit));
        object.insert("match".to_owned(), Value::Bool(self.match_flag));
        Value::Object(object)
    }
}

pub(crate) fn assert_valid_source_uri_for_kind(
    uri: &crate::policy::PortableRelativeUri,
    kind: crate::manifest::SourceKind,
) -> Result<(), ContentError> {
    let allowed: &[&str] = match kind {
        crate::manifest::SourceKind::WikiHtml => &[".html", ".htm"],
        crate::manifest::SourceKind::StockTable => &[".json"],
    };
    crate::policy::PortableRelativeUri::parse(uri.as_str(), "source uri", allowed)?;
    Ok(())
}
