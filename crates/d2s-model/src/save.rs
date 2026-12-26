//! Canonical save envelope, schema version and explicit resume-support state.
//!
//! A resumable save preserves the original `SessionId` and `GenerationId`
//! together with admitted-but-not-yet-executed [`CommandEnvelope`]s and the
//! controller's pending input state. Resuming such a save continues that
//! stream; it does not allocate a new session (only a genuinely new game or
//! an abandoned prior stream receives a fresh `SessionId`).
//!
//! The authoritative simulation payload is generic because its detailed
//! state (phase, hero/world state, named RNG stream states, scheduled events)
//! is owned by `d2s-sim`/`d2s-content`; this model preserves the versioned
//! header and pending command queue around it and does not pretend to
//! validate gameplay semantics.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::{Deserializer, Error as DeError};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

use crate::command::CommandEnvelope;
use crate::ids::{CommandId, GenerationId, SessionId};
use crate::numeric::{NumericError, check_u64, safe_u64};
use crate::time::Tick;

/// Version of the canonical save format.
///
/// Save-schema versioning is independent from content hashes/build versions.
/// No migration is claimed yet; readers reject unsupported versions
/// explicitly instead of guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SaveSchemaVersion(u16);

impl SaveSchemaVersion {
    /// First D2Rust canonical save schema version.
    pub const V1: Self = Self(1);
    /// Current canonical save schema version written by new saves.
    pub const CURRENT: Self = Self::V1;

    /// Construct a version number.
    pub const fn new(raw: u16) -> Self {
        Self(raw)
    }

    /// Raw version number.
    pub const fn get(self) -> u16 {
        self.0
    }

    /// Whether this reader knows the version.
    pub const fn is_supported(self) -> bool {
        self.0 == Self::CURRENT.0
    }
}

impl Serialize for SaveSchemaVersion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u16(self.0)
    }
}

impl<'de> Deserialize<'de> for SaveSchemaVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = crate::numeric::safe_u32::deserialize(deserializer)?;
        let value =
            u16::try_from(raw).map_err(|_| D::Error::custom("save schema version exceeds u16"))?;
        Ok(Self(value))
    }
}

/// Typed save-schema version mismatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveVersionError {
    pub found: SaveSchemaVersion,
    pub expected: SaveSchemaVersion,
}

impl fmt::Display for SaveVersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported save schema version {} (expected {})",
            self.found.get(),
            self.expected.get()
        )
    }
}

impl std::error::Error for SaveVersionError {}

/// Opaque content version/fingerprint embedded in a save.
///
/// `d2s-content` owns deriving and validating content hashes/schemas; the
/// model preserves the non-empty string and never invents or substitutes a
/// version. Content-version comparison/rejection belongs to the save/load
/// boundary.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentVersion(String);

impl ContentVersion {
    /// Construct a non-empty content version token.
    pub fn new(raw: impl Into<String>) -> Result<Self, ContentVersionError> {
        let value = raw.into();
        if value.is_empty() {
            Err(ContentVersionError::Empty)
        } else {
            Ok(Self(value))
        }
    }

    /// Borrow the preserved version token.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Failure to construct/parse a content version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentVersionError {
    Empty,
}

impl fmt::Display for ContentVersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "content version must not be empty"),
        }
    }
}

impl std::error::Error for ContentVersionError {}

impl Serialize for ContentVersion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ContentVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::new(raw).map_err(D::Error::custom)
    }
}

/// Explicit resume capability for a save/game state.
///
/// Initial Act I has no resumable checkpoint in the evidenced reference
/// (`ACT_ONE_NOTE`: "Act I is not saved: your next run starts anew"). That
/// outcome must be explicit and must not be silently treated as a successful
/// resumable save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeSupport {
    /// Save preserves identity, pending commands and full authoritative state
    /// needed to continue the same stream deterministically.
    Resumable,
    /// Fresh Act I has no resumable run/checkpoint (explicit unsupported).
    NoResumableActOne,
}

impl ResumeSupport {
    /// Whether resuming this stream is supported.
    pub const fn is_resumable(self) -> bool {
        matches!(self, Self::Resumable)
    }

    /// Return the explicit unsupported state unless resuming is supported.
    pub const fn require_resumable(self) -> Result<(), Self> {
        if self.is_resumable() {
            Ok(())
        } else {
            Err(self)
        }
    }
}

/// Identity and revision metadata preserved by a save.
///
/// `SessionId` and `GenerationId` are preserved exactly on resume so pending
/// saved envelopes remain admissible rather than stale. `ui_revision` is the
/// controller's own model-level UI revision, bounded to the JSON-safe range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveIdentity {
    session: SessionId,
    generation: GenerationId,
    tick: Tick,
    ui_revision: u64,
}

impl SaveIdentity {
    /// Construct save identity metadata.
    pub fn new(
        session: SessionId,
        generation: GenerationId,
        tick: Tick,
        ui_revision: u64,
    ) -> Result<Self, NumericError> {
        check_u64(ui_revision)?;
        Ok(Self {
            session,
            generation,
            tick,
            ui_revision,
        })
    }

    /// Preserved session identity; resuming keeps this value.
    pub const fn session(self) -> SessionId {
        self.session
    }

    /// Preserved authoritative generation; resuming keeps this value.
    pub const fn generation(self) -> GenerationId {
        self.generation
    }

    /// Post-step tick boundary at save time.
    pub const fn tick(self) -> Tick {
        self.tick
    }

    /// Controller-owned model-level UI revision.
    pub const fn ui_revision(self) -> u64 {
        self.ui_revision
    }
}

impl Serialize for SaveIdentity {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("SaveIdentity", 4)?;
        state.serialize_field("session", &self.session)?;
        state.serialize_field("generation", &self.generation)?;
        state.serialize_field("tick", &self.tick)?;
        state.serialize_field("ui_revision", &self.ui_revision)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for SaveIdentity {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawSaveIdentity {
            session: SessionId,
            generation: GenerationId,
            tick: Tick,
            #[serde(with = "safe_u64")]
            ui_revision: u64,
        }

        let raw = RawSaveIdentity::deserialize(deserializer)?;
        Self::new(raw.session, raw.generation, raw.tick, raw.ui_revision).map_err(D::Error::custom)
    }
}

/// Structural invariant violation in a canonical save header/state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveStateError {
    /// A pending envelope belongs to a different session than the save.
    PendingSessionMismatch { command_id: CommandId },
    /// A pending envelope was built for a different generation than the save.
    PendingGenerationMismatch { command_id: CommandId },
    /// A pending command id is duplicated in the saved queue.
    DuplicatePendingCommandId { id: CommandId },
}

impl fmt::Display for SaveStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PendingSessionMismatch { command_id } => write!(
                f,
                "pending command {} belongs to a different session than the save",
                command_id.get()
            ),
            Self::PendingGenerationMismatch { command_id } => write!(
                f,
                "pending command {} belongs to a different generation than the save",
                command_id.get()
            ),
            Self::DuplicatePendingCommandId { id } => {
                write!(f, "pending command id {} appears more than once", id.get())
            }
        }
    }
}

impl std::error::Error for SaveStateError {}

/// Canonical save header, including preserved identity, pending admitted
/// envelopes and content/save-schema versions.
///
/// Construction and deserialization enforce that every pending command
/// belongs to the preserved session/generation and has a unique command id.
/// This is structural integrity only; command legality and target-tick
/// admission remain controller-owned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveStateHeader {
    schema_version: SaveSchemaVersion,
    content_version: ContentVersion,
    identity: SaveIdentity,
    resume_support: ResumeSupport,
    pending_commands: Vec<CommandEnvelope>,
}

impl SaveStateHeader {
    /// Construct a validated save header.
    pub fn new(
        schema_version: SaveSchemaVersion,
        content_version: ContentVersion,
        identity: SaveIdentity,
        resume_support: ResumeSupport,
        pending_commands: Vec<CommandEnvelope>,
    ) -> Result<Self, SaveStateError> {
        let mut ids = BTreeSet::new();
        for envelope in &pending_commands {
            if envelope.session() != identity.session() {
                return Err(SaveStateError::PendingSessionMismatch {
                    command_id: envelope.id(),
                });
            }
            if envelope.generation() != identity.generation() {
                return Err(SaveStateError::PendingGenerationMismatch {
                    command_id: envelope.id(),
                });
            }
            if !ids.insert(envelope.id()) {
                return Err(SaveStateError::DuplicatePendingCommandId { id: envelope.id() });
            }
        }
        Ok(Self {
            schema_version,
            content_version,
            identity,
            resume_support,
            pending_commands,
        })
    }

    /// Canonical save schema version.
    pub const fn schema_version(&self) -> SaveSchemaVersion {
        self.schema_version
    }

    /// Preserved content version token.
    pub fn content_version(&self) -> &ContentVersion {
        &self.content_version
    }

    /// Preserved identity metadata.
    pub const fn identity(&self) -> SaveIdentity {
        self.identity
    }

    /// Preserved session identity.
    pub const fn session(&self) -> SessionId {
        self.identity.session()
    }

    /// Preserved generation identity.
    pub const fn generation(&self) -> GenerationId {
        self.identity.generation()
    }

    /// Post-step tick boundary at save time.
    pub const fn tick(&self) -> Tick {
        self.identity.tick()
    }

    /// Controller UI revision at save time.
    pub const fn ui_revision(&self) -> u64 {
        self.identity.ui_revision()
    }

    /// Explicit resume support for this save.
    pub const fn resume_support(&self) -> ResumeSupport {
        self.resume_support
    }

    /// Validate that this save uses the current known schema version.
    pub fn validate_schema_version(&self) -> Result<(), SaveVersionError> {
        if self.schema_version.is_supported() {
            Ok(())
        } else {
            Err(SaveVersionError {
                found: self.schema_version,
                expected: SaveSchemaVersion::CURRENT,
            })
        }
    }

    /// Require that this save can actually be resumed.
    pub const fn require_resumable(&self) -> Result<(), ResumeSupport> {
        self.resume_support.require_resumable()
    }

    /// Admitted-but-not-yet-executed envelopes preserved in emission order.
    pub fn pending_commands(&self) -> &[CommandEnvelope] {
        &self.pending_commands
    }
}

impl Serialize for SaveStateHeader {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("SaveStateHeader", 5)?;
        state.serialize_field("schema_version", &self.schema_version)?;
        state.serialize_field("content_version", &self.content_version)?;
        state.serialize_field("identity", &self.identity)?;
        state.serialize_field("resume_support", &self.resume_support)?;
        state.serialize_field("pending_commands", &self.pending_commands)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for SaveStateHeader {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawSaveStateHeader {
            schema_version: SaveSchemaVersion,
            content_version: ContentVersion,
            identity: SaveIdentity,
            resume_support: ResumeSupport,
            pending_commands: Vec<CommandEnvelope>,
        }

        let raw = RawSaveStateHeader::deserialize(deserializer)?;
        Self::new(
            raw.schema_version,
            raw.content_version,
            raw.identity,
            raw.resume_support,
            raw.pending_commands,
        )
        .map_err(D::Error::custom)
    }
}

/// Canonical save state pairing a validated [`SaveStateHeader`] with a
/// generic authoritative payload.
///
/// `State` must carry every piece of authoritative game state required for
/// deterministic continuation under `schema_version`: phase, hero/world
/// state, all named RNG stream states and scheduled simulation events. The
/// model wraps that payload, the preserved session/generation identity and the
/// pending command queue; it does not invent or validate gameplay semantics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveState<State> {
    header: SaveStateHeader,
    state: State,
}

impl<State> SaveState<State> {
    /// Construct a save state; all pending-command identity invariants are
    /// checked by [`SaveStateHeader::new`] (or validated here if built from
    /// an existing header).
    pub fn new(header: SaveStateHeader, state: State) -> Self {
        Self { header, state }
    }

    /// Canonical save header.
    pub const fn header(&self) -> &SaveStateHeader {
        &self.header
    }

    /// Schema version of this save.
    pub const fn schema_version(&self) -> SaveSchemaVersion {
        self.header.schema_version()
    }

    /// Preserved content version token.
    pub fn content_version(&self) -> &ContentVersion {
        self.header.content_version()
    }

    /// Preserved identity metadata.
    pub const fn identity(&self) -> SaveIdentity {
        self.header.identity()
    }

    /// Preserved session identity; resuming keeps this value.
    pub const fn session(&self) -> SessionId {
        self.header.session()
    }

    /// Preserved generation identity; resuming keeps this value.
    pub const fn generation(&self) -> GenerationId {
        self.header.generation()
    }

    /// Post-step tick boundary at save time.
    pub const fn tick(&self) -> Tick {
        self.header.tick()
    }

    /// Controller UI revision at save time.
    pub const fn ui_revision(&self) -> u64 {
        self.header.ui_revision()
    }

    /// Explicit resume support for this save.
    pub const fn resume_support(&self) -> ResumeSupport {
        self.header.resume_support()
    }

    /// Admitted-but-not-yet-executed envelopes preserved in emission order.
    pub fn pending_commands(&self) -> &[CommandEnvelope] {
        self.header.pending_commands()
    }

    /// Authoritative simulation payload.
    pub const fn state(&self) -> &State {
        &self.state
    }

    /// Validate that this save uses the current known schema version.
    pub fn validate_schema_version(&self) -> Result<(), SaveVersionError> {
        self.header.validate_schema_version()
    }

    /// Require that this save can actually be resumed.
    pub const fn require_resumable(&self) -> Result<(), ResumeSupport> {
        self.header.require_resumable()
    }

    /// Split into header and authoritative payload when loading.
    pub fn into_parts(self) -> (SaveStateHeader, State) {
        (self.header, self.state)
    }
}

impl<'de, State> Deserialize<'de> for SaveState<State>
where
    State: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawSaveState<State> {
            header: SaveStateHeader,
            state: State,
        }

        let raw = RawSaveState::<State>::deserialize(deserializer)?;
        Ok(Self::new(raw.header, raw.state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::ClientCommand;
    use crate::numeric::MAX_SAFE_INTEGER;
    use crate::time::Tick;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct TestSimState {
        phase: String,
        tick_note: String,
    }

    fn test_state(phase: &str) -> TestSimState {
        TestSimState {
            phase: phase.to_owned(),
            tick_note: "synthetic test payload".to_owned(),
        }
    }

    fn session(raw: u64) -> SessionId {
        SessionId::new(raw).unwrap()
    }

    fn generation(raw: u32) -> GenerationId {
        GenerationId::new(raw)
    }

    fn tick(raw: u64) -> Tick {
        Tick::new(raw).unwrap()
    }

    fn command_id(raw: u64) -> CommandId {
        CommandId::new(raw).unwrap()
    }

    fn content() -> ContentVersion {
        ContentVersion::new("d2rust.content/1:test-only").unwrap()
    }

    fn identity(
        session_id: SessionId,
        generation_id: GenerationId,
        tick_value: Tick,
    ) -> SaveIdentity {
        SaveIdentity::new(session_id, generation_id, tick_value, 4).unwrap()
    }

    fn pending_env(
        id: u64,
        session_id: SessionId,
        generation_id: GenerationId,
        target_tick: Tick,
        seq: u32,
    ) -> CommandEnvelope {
        CommandEnvelope::new(
            command_id(id),
            session_id,
            generation_id,
            target_tick,
            seq,
            Some(4),
            ClientCommand::PickCard { index: 0 },
        )
        .unwrap()
    }

    #[test]
    fn save_schema_version_is_current_and_mismatches_are_explicit() {
        assert_eq!(SaveSchemaVersion::CURRENT, SaveSchemaVersion::V1);
        assert!(SaveSchemaVersion::CURRENT.is_supported());
        assert!(!SaveSchemaVersion::new(0).is_supported());
        assert!(!SaveSchemaVersion::new(2).is_supported());
        assert_eq!(serde_json::to_string(&SaveSchemaVersion::V1).unwrap(), "1");
        for bad in ["-1", "1.5", "\"1\"", "70000", "9007199254740992"] {
            assert!(
                serde_json::from_str::<SaveSchemaVersion>(bad).is_err(),
                "schema version must reject {bad}"
            );
        }

        let header = SaveStateHeader::new(
            SaveSchemaVersion::new(2),
            content(),
            identity(session(1), generation(0), tick(3)),
            ResumeSupport::Resumable,
            vec![],
        )
        .unwrap();
        let save = SaveState::new(header, test_state("playing"));
        assert_eq!(
            save.validate_schema_version(),
            Err(SaveVersionError {
                found: SaveSchemaVersion::new(2),
                expected: SaveSchemaVersion::CURRENT,
            })
        );
    }

    #[test]
    fn resume_support_makes_act_one_explicitly_non_resumable() {
        assert!(ResumeSupport::Resumable.is_resumable());
        assert_eq!(ResumeSupport::Resumable.require_resumable(), Ok(()));
        assert!(!ResumeSupport::NoResumableActOne.is_resumable());
        assert_eq!(
            ResumeSupport::NoResumableActOne.require_resumable(),
            Err(ResumeSupport::NoResumableActOne)
        );
        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(session(1), generation(0), tick(0)),
            ResumeSupport::NoResumableActOne,
            vec![],
        )
        .unwrap();
        assert_eq!(
            header.require_resumable(),
            Err(ResumeSupport::NoResumableActOne)
        );
        assert_eq!(
            serde_json::to_string(&ResumeSupport::Resumable).unwrap(),
            "\"resumable\""
        );
        assert_eq!(
            serde_json::to_string(&ResumeSupport::NoResumableActOne).unwrap(),
            "\"no_resumable_act_one\""
        );
        assert!(serde_json::from_str::<ResumeSupport>("\"resumable\"").is_ok());
        assert!(serde_json::from_str::<ResumeSupport>("\"always\"").is_err());
    }

    #[test]
    fn resumable_save_preserves_identity_and_pending_commands() {
        let s = session(7);
        let g = generation(2);
        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            vec![
                pending_env(1, s, g, tick(12), 0),
                pending_env(2, s, g, tick(12), 1),
            ],
        )
        .unwrap();
        let save = SaveState::new(header, test_state("level_up"));

        assert_eq!(save.session(), s);
        assert_eq!(save.generation(), g);
        assert_eq!(save.tick(), tick(11));
        assert_eq!(save.ui_revision(), 4);
        assert_eq!(save.resume_support(), ResumeSupport::Resumable);
        assert_eq!(save.require_resumable(), Ok(()));
        assert_eq!(save.pending_commands().len(), 2);
        assert_eq!(save.pending_commands()[0].id(), command_id(1));
        assert_eq!(save.pending_commands()[1].seq(), 1);
        assert_eq!(
            save.content_version().as_str(),
            "d2rust.content/1:test-only"
        );
        assert_eq!(save.validate_schema_version(), Ok(()));

        let (loaded_header, state) = save.into_parts();
        assert_eq!(loaded_header.session(), s);
        assert_eq!(loaded_header.generation(), g);
        assert_eq!(loaded_header.pending_commands().len(), 2);
        assert_eq!(state.phase, "level_up");
    }

    #[test]
    fn save_rejects_pending_commands_with_wrong_identity_or_duplicate_ids() {
        let s = session(1);
        let g = generation(0);
        let id = identity(s, g, tick(1));

        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, session(2), g, tick(2), 0)],
            ),
            Err(SaveStateError::PendingSessionMismatch {
                command_id: command_id(1)
            })
        );
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, s, generation(1), tick(2), 0)],
            ),
            Err(SaveStateError::PendingGenerationMismatch {
                command_id: command_id(1)
            })
        );
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![
                    pending_env(9, s, g, tick(2), 0),
                    pending_env(9, s, g, tick(2), 1),
                ],
            ),
            Err(SaveStateError::DuplicatePendingCommandId { id: command_id(9) })
        );
    }

    #[test]
    fn save_identity_bounds_ui_revision_and_content_version() {
        assert_eq!(
            SaveIdentity::new(session(1), generation(0), tick(0), MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        let bounded =
            SaveIdentity::new(session(1), generation(0), tick(0), MAX_SAFE_INTEGER).unwrap();
        assert_eq!(bounded.ui_revision(), MAX_SAFE_INTEGER);
        assert_eq!(
            serde_json::to_string(&bounded).unwrap(),
            r#"{"session":1,"generation":0,"tick":0,"ui_revision":9007199254740991}"#
        );
        for bad in [
            r#"{"session":1,"generation":0,"tick":0,"ui_revision":9007199254740992}"#,
            r#"{"session":1,"generation":0,"tick":0,"ui_revision":-1}"#,
            r#"{"session":1,"generation":0,"tick":0,"ui_revision":1.5}"#,
            r#"{"session":1,"generation":0,"tick":0,"ui_revision":"1"}"#,
        ] {
            assert!(
                serde_json::from_str::<SaveIdentity>(bad).is_err(),
                "SaveIdentity must reject {bad}"
            );
        }
        assert_eq!(ContentVersion::new(""), Err(ContentVersionError::Empty));
        assert!(serde_json::from_str::<ContentVersion>("\"\"").is_err());
        assert!(serde_json::from_str::<ContentVersion>("1").is_err());
    }

    #[test]
    fn save_state_serialization_is_deterministic_and_round_trips() {
        let s = session(7);
        let g = generation(2);
        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            vec![pending_env(1, s, g, tick(12), 0)],
        )
        .unwrap();
        let save = SaveState::new(header, test_state("level_up"));

        let encoded = serde_json::to_string(&save).unwrap();
        assert_eq!(
            encoded,
            r#"{"header":{"schema_version":1,"content_version":"d2rust.content/1:test-only","identity":{"session":7,"generation":2,"tick":11,"ui_revision":4},"resume_support":"resumable","pending_commands":[{"id":1,"session":7,"generation":2,"target_tick":12,"seq":0,"expected_ui_revision":4,"payload":{"kind":"pick_card","index":0}}]},"state":{"phase":"level_up","tick_note":"synthetic test payload"}}"#
        );
        assert_eq!(serde_json::to_string(&save).unwrap(), encoded);

        let decoded: SaveState<TestSimState> = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, save);

        // Reordered JSON keys still parse, but serialization stays canonical.
        let reordered = r#"{"state":{"tick_note":"synthetic test payload","phase":"level_up"},"header":{"pending_commands":[{"payload":{"index":0,"kind":"pick_card"},"expected_ui_revision":4,"seq":0,"target_tick":12,"generation":2,"session":7,"id":1}],"resume_support":"resumable","identity":{"ui_revision":4,"tick":11,"generation":2,"session":7},"content_version":"d2rust.content/1:test-only","schema_version":1}}"#;
        let decoded_reordered: SaveState<TestSimState> = serde_json::from_str(reordered).unwrap();
        assert_eq!(decoded_reordered, save);

        // Tampered saves with mismatched pending identity or duplicate ids
        // fail during deserialization rather than loading silently.
        let wrong_session = encoded.replace(
            "\"session\":7,\"generation\":2,\"target_tick\"",
            "\"session\":8,\"generation\":2,\"target_tick\"",
        );
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&wrong_session).is_err());
        assert!(serde_json::from_str::<SaveState<TestSimState>>(
            r#"{"header":{"schema_version":1,"content_version":"c","identity":{"session":1,"generation":0,"tick":0,"ui_revision":0},"resume_support":"resumable","pending_commands":[]},"state":{"phase":"x","tick_note":"y"},"extra":1}"#
        )
        .is_err());
    }
}
