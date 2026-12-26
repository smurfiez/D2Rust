//! Canonical save envelope, schema version and explicit resume-support state.
//!
//! A resumable save preserves the original `SessionId` and `GenerationId`
//! together with admitted-but-not-yet-executed [`CommandEnvelope`]s and the
//! controller's pending input state. Resuming such a save continues that
//! stream; it does not allocate a new session (only a genuinely new game or
//! an abandoned prior stream receives a fresh `SessionId`).
//!
//! The header also owns the canonical command-ledger snapshot (admitted
//! `CommandId` history and per-tick sequence cursors) and the presentation
//! slot-allocator snapshot (generation, high-water limit and tombstones). Both
//! are mandatory on serialization/restore so a preserved `SessionId` and
//! `GenerationId` cannot silently recreate duplicate command admission or
//! ABA slot identities on load. Missing/mismatched snapshots fail explicitly.
//!
//! The ledger is an admission ledger: every pending admitted command is already
//! covered by its seen ids and per-tick `next_seq` cursor. Pending commands are
//! not re-recorded on load. An exhausted `u32` sequence cursor is explicitly
//! unsupported for save/snapshot persistence under the current schema.
//!
//! The authoritative simulation payload is generic because its detailed
//! state (phase, hero/world state, named RNG stream states, scheduled events)
//! is owned by `d2s-sim`/`d2s-content`; this model preserves the versioned
//! header, dedup/sequence ledger, slot allocator and pending command queue
//! around it and does not pretend to validate gameplay semantics.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::{self, Deserializer, Error as DeError, MapAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

use crate::command::{CommandEnvelope, CommandLedger, CommandLedgerSnapshotError};
use crate::ids::{CommandId, GenerationId, PresentationSlotAllocator, SessionId};
use crate::numeric::{NumericError, SafeU64, check_u64, deserialize_map_object};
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
        struct RawSaveIdentity {
            session: SessionId,
            generation: GenerationId,
            tick: Tick,
            ui_revision: SafeU64,
        }

        let raw: RawSaveIdentity = deserialize_map_object!(
            deserializer,
            RawSaveIdentity,
            {
                "session" => session: SessionId,
                "generation" => generation: GenerationId,
                "tick" => tick: Tick,
                "ui_revision" => ui_revision: SafeU64,
            }
        );
        Self::new(raw.session, raw.generation, raw.tick, raw.ui_revision.0)
            .map_err(D::Error::custom)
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
    /// Two pending envelopes target the same `(target_tick, seq)` coordinate
    /// even though they carry distinct command ids. The saved pending queue is
    /// an admitted contiguous order, so one coordinate cannot hold two queued
    /// commands.
    DuplicatePendingSequence { target_tick: Tick, seq: u32 },
    /// A pending admitted envelope's id is not present in the command ledger
    /// (the ledger is an admission ledger, so pending commands must be
    /// covered by its seen `CommandId`s).
    PendingCommandNotInLedger { command_id: CommandId },
    /// The ledger's per-tick sequence cursor does not cover an admitted pending
    /// envelope's sequence (pending `seq` must be below the cursor's next
    /// expected sequence).
    PendingSequenceNotCovered {
        command_id: CommandId,
        target_tick: Tick,
        seq: u32,
        next_seq: u32,
    },
    /// The ledger contains an exhausted sequence cursor that cannot be
    /// represented/validated by the current snapshot schema.
    UnsupportedExhaustedSequence { target_tick: Tick },
    /// The saved command ledger belongs to a different session than the save.
    LedgerSessionMismatch {
        expected: SessionId,
        found: SessionId,
    },
    /// The saved presentation slot allocator belongs to a different generation
    /// than the save identity.
    SlotAllocatorGenerationMismatch {
        expected: GenerationId,
        found: GenerationId,
    },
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
            Self::DuplicatePendingSequence { target_tick, seq } => write!(
                f,
                "pending command sequence {seq} for tick {} appears more than once",
                target_tick.get()
            ),
            Self::PendingCommandNotInLedger { command_id } => write!(
                f,
                "pending command {} is not covered by the saved command ledger",
                command_id.get()
            ),
            Self::PendingSequenceNotCovered {
                command_id,
                target_tick,
                seq,
                next_seq,
            } => write!(
                f,
                "pending command {} seq {} for tick {} is not covered by ledger next_seq {}",
                command_id.get(),
                seq,
                target_tick.get(),
                next_seq
            ),
            Self::UnsupportedExhaustedSequence { target_tick } => write!(
                f,
                "unsupported exhausted sequence cursor for tick {} in saved command ledger",
                target_tick.get()
            ),
            Self::LedgerSessionMismatch { expected, found } => write!(
                f,
                "saved command ledger session {} does not match save session {}",
                found.get(),
                expected.get()
            ),
            Self::SlotAllocatorGenerationMismatch { expected, found } => write!(
                f,
                "saved presentation slot allocator generation {} does not match save generation {}",
                found.get(),
                expected.get()
            ),
        }
    }
}

impl std::error::Error for SaveStateError {}

impl From<CommandLedgerSnapshotError> for SaveStateError {
    fn from(error: CommandLedgerSnapshotError) -> Self {
        match error {
            CommandLedgerSnapshotError::UnsupportedExhaustedSequence { target_tick } => {
                Self::UnsupportedExhaustedSequence { target_tick }
            }
        }
    }
}

/// Canonical save header, including preserved identity, pending admitted
/// envelopes, the validated command ledger, the validated presentation slot
/// allocator and content/save-schema versions.
///
/// The command ledger is an **admission ledger**: its seen ids cover every
/// admitted command, including admitted-but-not-yet-executed pending
/// envelopes. Construction and deserialization therefore enforce:
///
/// - pending commands and the command ledger belong to the preserved session;
/// - pending commands match the preserved generation and have unique ids;
/// - pending commands have unique `(target_tick, seq)` coordinates (two
///   distinct commands cannot occupy the same queued sequence coordinate);
/// - every pending id is covered by the ledger's seen ids (pending commands
///   must not be re-recorded on load; they are already admitted);
/// - for each pending envelope's target tick, the ledger's `next_seq` cursor is
///   strictly greater than the pending `seq` (the cursor cannot lag behind
///   admitted pending commands);
/// - the ledger is snapshottable (no unsupported exhausted cursor);
/// - the slot allocator belongs to the preserved generation.
///
/// Restoring a save does not fall back to an empty ledger or a zeroed
/// allocator if those snapshots are absent or malformed. This is structural
/// integrity only; command legality and target-tick admission remain
/// controller-owned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveStateHeader {
    schema_version: SaveSchemaVersion,
    content_version: ContentVersion,
    identity: SaveIdentity,
    resume_support: ResumeSupport,
    pending_commands: Vec<CommandEnvelope>,
    command_ledger: CommandLedger,
    presentation_slots: PresentationSlotAllocator,
}

impl SaveStateHeader {
    /// Construct a validated save header.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        schema_version: SaveSchemaVersion,
        content_version: ContentVersion,
        identity: SaveIdentity,
        resume_support: ResumeSupport,
        pending_commands: Vec<CommandEnvelope>,
        command_ledger: CommandLedger,
        presentation_slots: PresentationSlotAllocator,
    ) -> Result<Self, SaveStateError> {
        if command_ledger.session() != identity.session() {
            return Err(SaveStateError::LedgerSessionMismatch {
                expected: identity.session(),
                found: command_ledger.session(),
            });
        }
        if presentation_slots.generation() != identity.generation() {
            return Err(SaveStateError::SlotAllocatorGenerationMismatch {
                expected: identity.generation(),
                found: presentation_slots.generation(),
            });
        }
        // The ledger must be representable/restorable by the current schema;
        // an exhausted cursor is explicitly unsupported even with no pending
        // commands.
        command_ledger.snapshot().map_err(SaveStateError::from)?;

        let mut ids = BTreeSet::new();
        let mut sequences = BTreeSet::new();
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
            if !sequences.insert((envelope.target_tick(), envelope.seq())) {
                return Err(SaveStateError::DuplicatePendingSequence {
                    target_tick: envelope.target_tick(),
                    seq: envelope.seq(),
                });
            }
        }
        // Admission-ledger consistency: every pending admitted command is
        // already covered by the ledger's seen ids and by its per-tick cursor.
        // Pending commands are not re-recorded on resume; they execute from
        // the pending queue.
        for envelope in &pending_commands {
            if !command_ledger.contains_command_id(envelope.id()) {
                return Err(SaveStateError::PendingCommandNotInLedger {
                    command_id: envelope.id(),
                });
            }
            let next_seq = command_ledger
                .next_expected_seq(envelope.target_tick())
                .map_err(|_| SaveStateError::UnsupportedExhaustedSequence {
                    target_tick: envelope.target_tick(),
                })?;
            if envelope.seq() >= next_seq {
                return Err(SaveStateError::PendingSequenceNotCovered {
                    command_id: envelope.id(),
                    target_tick: envelope.target_tick(),
                    seq: envelope.seq(),
                    next_seq,
                });
            }
        }
        Ok(Self {
            schema_version,
            content_version,
            identity,
            resume_support,
            pending_commands,
            command_ledger,
            presentation_slots,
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

    /// Validated session-scoped command ledger snapshot restored from the save.
    ///
    /// Continuing admission must use this ledger (or clone it) so already-seen
    /// `CommandId`s and per-tick sequence cursors are preserved.
    pub fn command_ledger(&self) -> &CommandLedger {
        &self.command_ledger
    }

    /// Validated presentation slot allocator restored from the save. Its
    /// generation matches [`Self::generation`] and its high-water limit and
    /// tombstones prevent ABA slot reuse across reload.
    pub fn presentation_slots(&self) -> &PresentationSlotAllocator {
        &self.presentation_slots
    }

    /// Consume the header and take ownership of its restored command ledger.
    pub fn into_command_ledger(self) -> CommandLedger {
        self.command_ledger
    }

    /// Consume the header and take ownership of its restored slot allocator.
    pub fn into_presentation_slots(self) -> PresentationSlotAllocator {
        self.presentation_slots
    }
}

impl Serialize for SaveStateHeader {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        // Defensive: a validated header cannot hold an exhausted ledger cursor,
        // but fail explicitly before emitting partial data if that invariant
        // is ever bypassed.
        self.command_ledger
            .snapshot()
            .map_err(<S::Error as serde::ser::Error>::custom)?;
        let mut state = serializer.serialize_struct("SaveStateHeader", 7)?;
        state.serialize_field("schema_version", &self.schema_version)?;
        state.serialize_field("content_version", &self.content_version)?;
        state.serialize_field("identity", &self.identity)?;
        state.serialize_field("resume_support", &self.resume_support)?;
        state.serialize_field("pending_commands", &self.pending_commands)?;
        state.serialize_field("command_ledger", &self.command_ledger)?;
        state.serialize_field("presentation_slots", &self.presentation_slots)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for SaveStateHeader {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RawSaveStateHeader {
            schema_version: SaveSchemaVersion,
            content_version: ContentVersion,
            identity: SaveIdentity,
            resume_support: ResumeSupport,
            pending_commands: Vec<CommandEnvelope>,
            command_ledger: CommandLedger,
            presentation_slots: PresentationSlotAllocator,
        }

        let raw: RawSaveStateHeader = deserialize_map_object!(
            deserializer,
            RawSaveStateHeader,
            {
                "schema_version" => schema_version: SaveSchemaVersion,
                "content_version" => content_version: ContentVersion,
                "identity" => identity: SaveIdentity,
                "resume_support" => resume_support: ResumeSupport,
                "pending_commands" => pending_commands: Vec<CommandEnvelope>,
                "command_ledger" => command_ledger: CommandLedger,
                "presentation_slots" => presentation_slots: PresentationSlotAllocator,
            }
        );
        Self::new(
            raw.schema_version,
            raw.content_version,
            raw.identity,
            raw.resume_support,
            raw.pending_commands,
            raw.command_ledger,
            raw.presentation_slots,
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

    /// Validated command ledger restored from this save.
    pub fn command_ledger(&self) -> &CommandLedger {
        self.header.command_ledger()
    }

    /// Validated presentation slot allocator restored from this save.
    pub fn presentation_slots(&self) -> &PresentationSlotAllocator {
        self.header.presentation_slots()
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

struct RawSaveState<State> {
    header: SaveStateHeader,
    state: State,
}

impl<'de, State> Deserialize<'de> for RawSaveState<State>
where
    State: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RawSaveStateVisitor<State>(std::marker::PhantomData<State>);

        impl<'de, State> Visitor<'de> for RawSaveStateVisitor<State>
        where
            State: Deserialize<'de>,
        {
            type Value = RawSaveState<State>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object containing exactly `header` and `state`")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut header: Option<SaveStateHeader> = None;
                let mut state: Option<State> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "header" => {
                            if header.is_some() {
                                return Err(<A::Error as de::Error>::duplicate_field("header"));
                            }
                            header = Some(map.next_value()?);
                        }
                        "state" => {
                            if state.is_some() {
                                return Err(<A::Error as de::Error>::duplicate_field("state"));
                            }
                            state = Some(map.next_value()?);
                        }
                        other => {
                            return Err(<A::Error as de::Error>::unknown_field(
                                other,
                                &["header", "state"],
                            ));
                        }
                    }
                }
                Ok(RawSaveState {
                    header: header
                        .ok_or_else(|| <A::Error as de::Error>::missing_field("header"))?,
                    state: state.ok_or_else(|| <A::Error as de::Error>::missing_field("state"))?,
                })
            }
        }

        deserializer.deserialize_map(RawSaveStateVisitor(std::marker::PhantomData))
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
        let raw = RawSaveState::<State>::deserialize(deserializer)?;
        Ok(Self::new(raw.header, raw.state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{
        ClientCommand, CommandLedgerSnapshot, CommandSequenceError, NextSeqSnapshot,
        TickSequenceSnapshot,
    };
    use crate::ids::{PresentationEntityId, SlotAllocationError};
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

    fn empty_ledger(session_id: SessionId) -> CommandLedger {
        CommandLedger::new(session_id)
    }

    fn empty_slots(generation_id: GenerationId) -> PresentationSlotAllocator {
        PresentationSlotAllocator::new(generation_id)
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
            empty_ledger(session(1)),
            empty_slots(generation(0)),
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
            empty_ledger(session(1)),
            empty_slots(generation(0)),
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
    fn resumable_save_preserves_identity_pending_commands_ledger_and_slots() {
        let s = session(7);
        let g = generation(2);
        let pending = vec![
            pending_env(1, s, g, tick(12), 0),
            pending_env(2, s, g, tick(12), 1),
        ];
        let mut ledger = CommandLedger::new(s);
        ledger.record_batch(&pending).unwrap();
        let mut slots = PresentationSlotAllocator::new(g);
        let retired = slots.allocate().unwrap();
        let live = slots.allocate().unwrap();
        slots.retire(retired).unwrap();

        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            pending,
            ledger.clone(),
            slots.clone(),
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
        assert_eq!(save.command_ledger(), &ledger);
        assert_eq!(save.presentation_slots(), &slots);
        assert_eq!(
            save.content_version().as_str(),
            "d2rust.content/1:test-only"
        );
        assert_eq!(save.validate_schema_version(), Ok(()));

        let (loaded_header, state) = save.into_parts();
        assert_eq!(loaded_header.session(), s);
        assert_eq!(loaded_header.generation(), g);
        assert_eq!(loaded_header.pending_commands().len(), 2);
        assert_eq!(loaded_header.command_ledger(), &ledger);
        assert_eq!(
            loaded_header.command_ledger().next_expected_seq(tick(12)),
            Ok(2)
        );
        // Pending commands are already admitted/seen in the restored ledger;
        // they must not be re-recorded as new admissions on resume.
        let loaded_pending = loaded_header.pending_commands().to_vec();
        assert_eq!(
            loaded_header.command_ledger().check_batch(&loaded_pending),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(1) })
        );
        let restored_slots = loaded_header.presentation_slots();
        assert_eq!(restored_slots, &slots);
        assert!(restored_slots.is_retired(retired));
        assert!(!restored_slots.is_retired(live));
        assert_eq!(state.phase, "level_up");

        let owned_ledger = loaded_header.into_command_ledger();
        assert_eq!(owned_ledger, ledger);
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
                empty_ledger(s),
                empty_slots(g),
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
                empty_ledger(s),
                empty_slots(g),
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
                empty_ledger(s),
                empty_slots(g),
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
        let pending = vec![pending_env(1, s, g, tick(12), 0)];
        let mut ledger = CommandLedger::new(s);
        ledger.record_batch(&pending).unwrap();
        let mut slots = PresentationSlotAllocator::new(g);
        let slot = slots.allocate().unwrap();
        assert_eq!(slot, PresentationEntityId::new(0, g));
        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            pending,
            ledger,
            slots,
        )
        .unwrap();
        let save = SaveState::new(header, test_state("level_up"));

        let encoded = serde_json::to_string(&save).unwrap();
        assert_eq!(
            encoded,
            r#"{"header":{"schema_version":1,"content_version":"d2rust.content/1:test-only","identity":{"session":7,"generation":2,"tick":11,"ui_revision":4},"resume_support":"resumable","pending_commands":[{"id":1,"session":7,"generation":2,"target_tick":12,"seq":0,"expected_ui_revision":4,"payload":{"kind":"pick_card","index":0}}],"command_ledger":{"session":7,"seen_ids":[1],"seq_state":[{"target_tick":12,"next_seq":{"available":1}}]},"presentation_slots":{"generation":2,"allocated_limit":1,"retired":[]}},"state":{"phase":"level_up","tick_note":"synthetic test payload"}}"#
        );
        assert_eq!(serde_json::to_string(&save).unwrap(), encoded);

        let decoded: SaveState<TestSimState> = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, save);

        // Reordered JSON keys still parse, but serialization stays canonical.
        let reordered = r#"{"state":{"tick_note":"synthetic test payload","phase":"level_up"},"header":{"presentation_slots":{"retired":[],"allocated_limit":1,"generation":2},"command_ledger":{"seq_state":[{"next_seq":{"available":1},"target_tick":12}],"seen_ids":[1],"session":7},"pending_commands":[{"payload":{"index":0,"kind":"pick_card"},"expected_ui_revision":4,"seq":0,"target_tick":12,"generation":2,"session":7,"id":1}],"resume_support":"resumable","identity":{"ui_revision":4,"tick":11,"generation":2,"session":7},"content_version":"d2rust.content/1:test-only","schema_version":1}}"#;
        let decoded_reordered: SaveState<TestSimState> = serde_json::from_str(reordered).unwrap();
        assert_eq!(decoded_reordered, save);

        // Tampered saves with mismatched pending identity, mismatched ledger
        // session/slot generation, missing mandatory snapshots or malformed
        // ledger data fail during deserialization rather than loading.
        let wrong_pending_session = encoded.replace(
            "\"session\":7,\"generation\":2,\"target_tick\"",
            "\"session\":8,\"generation\":2,\"target_tick\"",
        );
        assert_ne!(wrong_pending_session, encoded);
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&wrong_pending_session).is_err());

        let wrong_ledger_session = encoded.replace(
            "\"command_ledger\":{\"session\":7",
            "\"command_ledger\":{\"session\":8",
        );
        assert_ne!(wrong_ledger_session, encoded);
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&wrong_ledger_session).is_err());

        let wrong_slot_generation = encoded.replace(
            "\"presentation_slots\":{\"generation\":2",
            "\"presentation_slots\":{\"generation\":3",
        );
        assert_ne!(wrong_slot_generation, encoded);
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&wrong_slot_generation).is_err());

        let missing_ledger = encoded.replace(
            ",\"command_ledger\":{\"session\":7,\"seen_ids\":[1],\"seq_state\":[{\"target_tick\":12,\"next_seq\":{\"available\":1}}]}",
            "",
        );
        assert_ne!(missing_ledger, encoded);
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&missing_ledger).is_err());

        let missing_slots = encoded.replace(
            ",\"presentation_slots\":{\"generation\":2,\"allocated_limit\":1,\"retired\":[]}",
            "",
        );
        assert_ne!(missing_slots, encoded);
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&missing_slots).is_err());

        for bad_ledger in [
            ("\"seen_ids\":[1]", "\"seen_ids\":[1,1]"),
            ("\"seen_ids\":[1]", "\"seen_ids\":[2]"),
            ("{\"available\":1}", "{\"available\":0}"),
            ("{\"available\":1}", "{\"available\":2}"),
            ("{\"available\":1}", "{\"available\":9007199254740992}"),
            ("{\"available\":1}", "\"available\""),
            ("{\"available\":1}", "{\"available\":4294967296}"),
            ("{\"available\":1}", "\"exhausted\""),
            ("\"seq\":0", "\"seq\":1"),
            (
                "{\"target_tick\":12,\"next_seq\":{\"available\":1}}",
                "{\"target_tick\":12,\"next_seq\":{\"available\":1},\"extra\":1}",
            ),
            (
                "\"next_seq\":{\"available\":1}",
                "\"next_seq\":{\"available\":1,\"extra\":1}",
            ),
            (
                "\"command_ledger\":{\"session\":7",
                "\"command_ledger\":{\"extra\":1,\"session\":7",
            ),
        ] {
            let tampered = encoded.replace(bad_ledger.0, bad_ledger.1);
            assert_ne!(tampered, encoded, "tamper must change JSON");
            assert!(
                serde_json::from_str::<SaveState<TestSimState>>(&tampered).is_err(),
                "tampered save must fail: {tampered}"
            );
        }

        // Exhausted cursor tampering fails explicitly as unsupported.
        let exhausted = encoded.replace("{\"available\":1}", "\"exhausted\"");
        assert_ne!(exhausted, encoded);
        let exhausted_error = serde_json::from_str::<SaveState<TestSimState>>(&exhausted)
            .expect_err("exhausted ledger cursor must not load");
        assert!(
            exhausted_error
                .to_string()
                .contains("unsupported exhausted sequence cursor"),
            "unexpected error: {exhausted_error}"
        );

        // Pending id not covered by ledger seen ids is rejected by cross-check
        // (replacing ledger seen_ids [1] with [2] keeps count consistent).
        let pending_not_in_ledger = encoded.replace(
            "\"command_ledger\":{\"session\":7,\"seen_ids\":[1]",
            "\"command_ledger\":{\"session\":7,\"seen_ids\":[2]",
        );
        assert_ne!(pending_not_in_ledger, encoded);
        assert!(serde_json::from_str::<SaveState<TestSimState>>(&pending_not_in_ledger).is_err());

        assert!(
            serde_json::from_str::<SaveState<TestSimState>>(
                r#"{"header":{"schema_version":1,"content_version":"c","identity":{"session":1,"generation":0,"tick":0,"ui_revision":0},"resume_support":"resumable","pending_commands":[]},"state":{"phase":"x","tick_note":"y"},"extra":1}"#
            )
            .is_err()
        );
    }

    #[test]
    fn save_rejects_ledger_session_and_slot_generation_mismatches() {
        let s = session(1);
        let g = generation(0);
        let id = identity(s, g, tick(1));

        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![],
                CommandLedger::new(session(2)),
                empty_slots(g),
            ),
            Err(SaveStateError::LedgerSessionMismatch {
                expected: s,
                found: session(2),
            })
        );
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![],
                empty_ledger(s),
                PresentationSlotAllocator::new(generation(1)),
            ),
            Err(SaveStateError::SlotAllocatorGenerationMismatch {
                expected: g,
                found: generation(1),
            })
        );
    }

    #[test]
    fn save_reload_continues_command_dedup_and_sequence() {
        let s = session(7);
        let g = generation(2);
        let mut ledger = CommandLedger::new(s);
        ledger
            .record_batch(std::slice::from_ref(&pending_env(10, s, g, tick(12), 0)))
            .unwrap();
        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            vec![],
            ledger.clone(),
            empty_slots(g),
        )
        .unwrap();
        let save = SaveState::new(header, test_state("playing"));
        let encoded = serde_json::to_string(&save).unwrap();
        let loaded: SaveState<TestSimState> = serde_json::from_str(&encoded).unwrap();

        let mut restored_ledger = loaded.command_ledger().clone();
        assert_eq!(restored_ledger, ledger);
        assert_eq!(loaded.session(), s);
        assert_eq!(loaded.generation(), g);
        assert!(restored_ledger.contains_command_id(command_id(10)));
        assert_eq!(restored_ledger.next_expected_seq(tick(12)), Ok(1));

        // Replaying the accepted id is rejected even with the next valid seq.
        let duplicate = pending_env(10, s, g, tick(12), 1);
        assert_eq!(
            restored_ledger.check_batch(std::slice::from_ref(&duplicate)),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(10) })
        );
        // A new id at the consumed sequence is an explicit sequence error.
        let old_seq = pending_env(11, s, g, tick(12), 0);
        assert_eq!(
            restored_ledger.check_batch(std::slice::from_ref(&old_seq)),
            Err(CommandSequenceError::UnexpectedSeq {
                target_tick: tick(12),
                expected: 1,
                actual: 0,
            })
        );
        // The next contiguous sequence with a fresh id is admitted, and a
        // future tick still starts its own zero-based sequencer.
        let next = pending_env(11, s, g, tick(12), 1);
        restored_ledger
            .record_batch(std::slice::from_ref(&next))
            .unwrap();
        assert_eq!(restored_ledger.next_expected_seq(tick(12)), Ok(2));
        let later_tick = pending_env(12, s, g, tick(13), 0);
        assert_eq!(restored_ledger.next_expected_seq(tick(13)), Ok(0));
        assert!(
            restored_ledger
                .check_batch(std::slice::from_ref(&later_tick))
                .is_ok()
        );
    }

    #[test]
    fn save_reload_preserves_slot_allocator_no_aba() {
        let s = session(7);
        let g = generation(2);
        let mut slots = PresentationSlotAllocator::new(g);
        let retired = slots.allocate().unwrap();
        let live = slots.allocate().unwrap();
        slots.retire(retired).unwrap();
        let header = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            vec![],
            empty_ledger(s),
            slots.clone(),
        )
        .unwrap();
        let save = SaveState::new(header, test_state("playing"));
        let encoded = serde_json::to_string(&save).unwrap();
        let loaded: SaveState<TestSimState> = serde_json::from_str(&encoded).unwrap();

        let mut restored_slots = loaded.presentation_slots().clone();
        assert_eq!(restored_slots, slots);
        assert!(restored_slots.is_retired(retired));
        assert!(!restored_slots.is_retired(live));
        assert_eq!(
            restored_slots.retire(retired),
            Err(SlotAllocationError::AlreadyRetired)
        );
        let next = restored_slots.allocate().unwrap();
        assert_eq!(next, PresentationEntityId::new(2, g));
        assert_ne!(next, retired);
        assert_ne!(next, live);
        assert_eq!(loaded.generation(), g);
    }

    #[test]
    fn save_rejects_pending_commands_not_covered_by_admitted_ledger() {
        let s = session(7);
        let g = generation(2);
        let id = identity(s, g, tick(11));

        // Pending present with empty ledger must fail: pending is admitted and
        // therefore must already be covered by the ledger's seen ids.
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, s, g, tick(12), 0)],
                empty_ledger(s),
                empty_slots(g),
            ),
            Err(SaveStateError::PendingCommandNotInLedger {
                command_id: command_id(1),
            })
        );

        // Ledger contains a different admitted id; pending id is mismatched.
        let mut other_ledger = CommandLedger::new(s);
        other_ledger
            .record_batch(std::slice::from_ref(&pending_env(2, s, g, tick(12), 0)))
            .unwrap();
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, s, g, tick(12), 0)],
                other_ledger,
                empty_slots(g),
            ),
            Err(SaveStateError::PendingCommandNotInLedger {
                command_id: command_id(1),
            })
        );

        // Pending id is in ledger, but its target tick cursor has not admitted
        // that sequence (pending begins past/at the expected next seq).
        let mut ledger = CommandLedger::new(s);
        ledger
            .record_batch(std::slice::from_ref(&pending_env(1, s, g, tick(12), 0)))
            .unwrap();
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, s, g, tick(12), 1)],
                ledger.clone(),
                empty_slots(g),
            ),
            Err(SaveStateError::PendingSequenceNotCovered {
                command_id: command_id(1),
                target_tick: tick(12),
                seq: 1,
                next_seq: 1,
            })
        );

        // Id admitted at another tick does not cover its use as pending on a
        // tick whose cursor is still 0.
        let mut wrong_tick_ledger = CommandLedger::new(s);
        wrong_tick_ledger
            .record_batch(std::slice::from_ref(&pending_env(1, s, g, tick(11), 0)))
            .unwrap();
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, s, g, tick(12), 0)],
                wrong_tick_ledger,
                empty_slots(g),
            ),
            Err(SaveStateError::PendingSequenceNotCovered {
                command_id: command_id(1),
                target_tick: tick(12),
                seq: 0,
                next_seq: 0,
            })
        );

        // Pending seq beyond the admitted cursor (next=2, seq=2) is rejected.
        let mut two_admitted = CommandLedger::new(s);
        two_admitted
            .record_batch(&[
                pending_env(1, s, g, tick(12), 0),
                pending_env(2, s, g, tick(12), 1),
            ])
            .unwrap();
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(2, s, g, tick(12), 2)],
                two_admitted.clone(),
                empty_slots(g),
            ),
            Err(SaveStateError::PendingSequenceNotCovered {
                command_id: command_id(2),
                target_tick: tick(12),
                seq: 2,
                next_seq: 2,
            })
        );

        // A pending subset of admitted commands (the earlier admitted command
        // already executed) is normal and accepted without reactivation.
        let accepted = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            id,
            ResumeSupport::Resumable,
            vec![pending_env(2, s, g, tick(12), 1)],
            two_admitted,
            empty_slots(g),
        )
        .unwrap();
        assert_eq!(accepted.pending_commands().len(), 1);
        assert!(accepted.command_ledger().contains_command_id(command_id(2)));
        // Re-activating (re-recording) an admitted pending command would be a
        // duplicate rejection; pending executes from the queue instead.
        let pending = accepted.pending_commands().to_vec();
        assert_eq!(
            accepted.command_ledger().check_batch(&pending),
            Err(CommandSequenceError::DuplicateCommandId { id: command_id(2) })
        );
    }

    #[test]
    fn save_rejects_duplicate_pending_tick_sequence_coordinates() {
        let s = session(7);
        let g = generation(2);
        let id = identity(s, g, tick(11));
        let t12 = tick(12);
        let t13 = tick(13);

        // Authentic admitted ledger for tick 12: ids 1 and 2 already admitted at
        // seq 0 and seq 1, so next_seq = 2. Both pending ids are covered, but
        // two distinct pending commands at tick=12 seq=0 are two commands for
        // one admitted queue coordinate and must fail explicitly.
        let mut ledger = CommandLedger::new(s);
        ledger
            .record_batch(&[pending_env(1, s, g, t12, 0), pending_env(2, s, g, t12, 1)])
            .unwrap();
        assert_eq!(ledger.next_expected_seq(t12), Ok(2));

        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![pending_env(1, s, g, t12, 0), pending_env(2, s, g, t12, 0),],
                ledger.clone(),
                empty_slots(g),
            ),
            Err(SaveStateError::DuplicatePendingSequence {
                target_tick: t12,
                seq: 0,
            })
        );

        // Normal distinct pending coordinates are accepted faithfully in order.
        let normal = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            id,
            ResumeSupport::Resumable,
            vec![pending_env(1, s, g, t12, 0), pending_env(2, s, g, t12, 1)],
            ledger.clone(),
            empty_slots(g),
        )
        .unwrap();
        assert_eq!(normal.pending_commands().len(), 2);
        assert_eq!(normal.pending_commands()[0].id(), command_id(1));
        assert_eq!(normal.pending_commands()[1].id(), command_id(2));
        assert_eq!(normal.pending_commands()[0].seq(), 0);
        assert_eq!(normal.pending_commands()[1].seq(), 1);

        // The same apply must reject a JSON-tampered pending queue whose ids,
        // ledger membership and cursor coverage are all valid, but whose
        // pending entries collide on tick=12 seq=0.
        let valid_save = SaveState::new(normal, test_state("playing"));
        let encoded = serde_json::to_string(&valid_save).unwrap();
        let second_pending_coord =
            "\"id\":2,\"session\":7,\"generation\":2,\"target_tick\":12,\"seq\":1";
        assert_eq!(encoded.matches(second_pending_coord).count(), 1);
        let tampered = encoded.replacen(
            second_pending_coord,
            "\"id\":2,\"session\":7,\"generation\":2,\"target_tick\":12,\"seq\":0",
            1,
        );
        assert_ne!(tampered, encoded);
        let error = serde_json::from_str::<SaveState<TestSimState>>(&tampered)
            .expect_err("tampered duplicate pending coordinate must fail deserialization");
        assert!(
            error
                .to_string()
                .contains("pending command sequence 0 for tick 12 appears more than once"),
            "unexpected deserialization error: {error}"
        );

        // The same seq value is legal at different target ticks.
        let mut cross_ledger = CommandLedger::new(s);
        cross_ledger
            .record_batch(&[pending_env(1, s, g, t12, 0), pending_env(2, s, g, t13, 0)])
            .unwrap();
        let cross_tick = SaveStateHeader::new(
            SaveSchemaVersion::CURRENT,
            content(),
            identity(s, g, tick(11)),
            ResumeSupport::Resumable,
            vec![pending_env(1, s, g, t12, 0), pending_env(2, s, g, t13, 0)],
            cross_ledger,
            empty_slots(g),
        )
        .unwrap();
        assert_eq!(cross_tick.pending_commands().len(), 2);
        assert_eq!(cross_tick.pending_commands()[0].target_tick(), t12);
        assert_eq!(cross_tick.pending_commands()[1].target_tick(), t13);
        let cross_save = SaveState::new(cross_tick, test_state("playing"));
        let cross_encoded = serde_json::to_string(&cross_save).unwrap();
        let cross_decoded: SaveState<TestSimState> = serde_json::from_str(&cross_encoded).unwrap();
        assert_eq!(cross_decoded, cross_save);
    }

    #[test]
    fn save_rejects_unsupported_exhausted_ledger_state() {
        let s = session(7);
        let g = generation(2);
        let id = identity(s, g, tick(11));
        let mut ledger = empty_ledger(s);
        ledger.force_exhausted_tick_for_test(tick(12), command_id(1));
        assert_eq!(
            SaveStateHeader::new(
                SaveSchemaVersion::CURRENT,
                content(),
                id,
                ResumeSupport::Resumable,
                vec![],
                ledger,
                empty_slots(g),
            ),
            Err(SaveStateError::UnsupportedExhaustedSequence {
                target_tick: tick(12),
            })
        );

        // Snapshot construction itself rejects exhausted state as unsupported.
        assert_eq!(
            CommandLedgerSnapshot::new(
                s,
                vec![command_id(1)],
                vec![TickSequenceSnapshot::new(
                    tick(12),
                    NextSeqSnapshot::Exhausted,
                )],
            ),
            Err(
                crate::command::CommandLedgerRestoreError::UnsupportedExhaustedSequence {
                    target_tick: tick(12),
                }
            )
        );
    }
}
