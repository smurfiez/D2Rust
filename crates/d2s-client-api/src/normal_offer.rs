//! Additive, immutable Normal level-2 offer presentation contract.
//!
//! The DTO keeps its independent schema version 1. Frame schema v6 / UI schema
//! v2 embed the complete checked [`NormalOfferFrame`] as
//! `UiScreen::NormalOffer(Arc<...>)` inside the ordinary complete `UiSnapshot`
//! (see this crate's `ui`, `frame` and `digest` modules); it is never encoded as
//! an empty or opening-looking `UiScreen::LevelUp`. This module remains a
//! data-only contract: it is not a command, RNG, authority state or asset
//! implementation. A host maps authoritative facts into [`NormalOfferFrame`]
//! and generates only the typed selection intents validated here.
//!
//! All constructors revalidate supplied facts and all mutation-capable fields
//! are private. The canonical binary codec follows this crate's existing
//! dependency-free strict-decoding idiom. It rejects unsupported schemas,
//! nonzero reserved bytes, unknown enum tags, malformed UTF-8, invalid values,
//! truncation and trailing bytes. In particular, it does not silently accept
//! unknown future fields or turn an unknown card into a default/no-op.

use core::fmt;
use std::num::NonZeroU8;

use crate::{GenerationId, SessionId, SnapshotId, Tick};

/// Independent schema for this additive contract, not the frame protocol.
pub const NORMAL_OFFER_SCHEMA_VERSION: u16 = 1;
/// Exactly three offered cards, retained in issued roll order.
pub const NORMAL_OFFER_HAND_CARD_COUNT: usize = 3;
/// The only bounded source skip limit represented by this contract.
pub const NORMAL_OFFER_SKIP_LIMIT: u8 = 2;
/// Presentation bound for each slot capacity; this is not an authority rule.
pub const NORMAL_OFFER_SLOT_CAPACITY_MAX: u8 = 6;
/// No copy is truncated: larger input fails explicitly instead.
pub const NORMAL_OFFER_TEXT_MAX_BYTES: usize = 1024 * 1024;
/// Bounded locale identifier bytes.
pub const NORMAL_OFFER_LOCALE_MAX_BYTES: usize = 64;
/// Bounded source-localization key bytes.
pub const NORMAL_OFFER_SOURCE_KEY_MAX_BYTES: usize = 256;

/// Checked independent schema value. Only version 1 is currently constructible.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferSchemaVersion(u16);

impl NormalOfferSchemaVersion {
    pub const CURRENT: Self = Self(NORMAL_OFFER_SCHEMA_VERSION);

    pub fn try_new(raw: u16) -> Result<Self, NormalOfferError> {
        if raw == NORMAL_OFFER_SCHEMA_VERSION {
            Ok(Self::CURRENT)
        } else {
            Err(NormalOfferError::Schema {
                found: raw,
                expected: NORMAL_OFFER_SCHEMA_VERSION,
            })
        }
    }

    pub const fn get(self) -> u16 {
        self.0
    }
}

/// One nonzero hand identifier. Lifecycle allocation/monotonicity remains an
/// authority responsibility; ordered-frame helper validation never allocates.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NormalOfferEpoch(u32);

impl NormalOfferEpoch {
    pub fn try_new(raw: u32) -> Result<Self, NormalOfferError> {
        if raw == 0 {
            Err(NormalOfferError::ZeroIdentity { field: "epoch" })
        } else {
            Ok(Self(raw))
        }
    }

    pub fn try_from_u64(raw: u64) -> Result<Self, NormalOfferError> {
        let narrowed =
            u32::try_from(raw).map_err(|_| NormalOfferError::EpochOutOfBounds { found: raw })?;
        Self::try_new(narrowed)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for NormalOfferEpoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Canonical zero-based offered-card position. Position zero means first in
/// issued roll order; it does not mean card rarity, rank or enum ordering.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NormalOfferPosition(u8);

impl NormalOfferPosition {
    pub const FIRST: Self = Self(0);
    pub const SECOND: Self = Self(1);
    pub const THIRD: Self = Self(2);

    pub fn try_new(raw: u8) -> Result<Self, NormalOfferError> {
        if usize::from(raw) < NORMAL_OFFER_HAND_CARD_COUNT {
            Ok(Self(raw))
        } else {
            Err(NormalOfferError::InvalidPosition { found: raw })
        }
    }

    pub const fn get(self) -> u8 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Exact presentation identity supplied by the host for a displayed offer.
/// Session and generation zero are canonical model identities. A normal offer
/// is a post-tick state whose snapshot sequence, tick and UI revision are nonzero.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferIdentity {
    snapshot: SnapshotId,
    tick: Tick,
    ui_revision: u64,
}

impl NormalOfferIdentity {
    pub fn new(
        snapshot: SnapshotId,
        tick: Tick,
        ui_revision: u64,
    ) -> Result<Self, NormalOfferError> {
        let identity = Self {
            snapshot,
            tick,
            ui_revision,
        };
        identity.validate()?;
        Ok(identity)
    }

    pub fn validate(&self) -> Result<(), NormalOfferError> {
        if self.snapshot.seq == 0 {
            return Err(NormalOfferError::ZeroIdentity { field: "snapshot" });
        }
        if self.tick.get() == 0 {
            return Err(NormalOfferError::ZeroIdentity { field: "tick" });
        }
        if self.ui_revision == 0 {
            return Err(NormalOfferError::ZeroIdentity {
                field: "ui_revision",
            });
        }
        Ok(())
    }

    pub const fn session(self) -> SessionId {
        self.snapshot.session
    }

    pub const fn generation(self) -> GenerationId {
        self.snapshot.generation
    }

    pub const fn snapshot(self) -> SnapshotId {
        self.snapshot
    }

    pub const fn tick(self) -> Tick {
        self.tick
    }

    pub const fn ui_revision(self) -> u64 {
        self.ui_revision
    }
}

/// Closed creation discriminator. Opening hands deliberately have no variant
/// here and continue to use their separate model.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCreationKind {
    NormalLevelUp,
}

/// The held opening skill that produced this Normal level-2 pool.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalOfferOpenerSkill {
    FireBolt,
    IceBolt,
    ChargedBolt,
}

impl NormalOfferOpenerSkill {
    pub const ALL: [Self; 3] = [Self::FireBolt, Self::IceBolt, Self::ChargedBolt];

    pub const fn skill(self) -> NormalOfferSkillKey {
        match self {
            Self::FireBolt => NormalOfferSkillKey::FireBolt,
            Self::IceBolt => NormalOfferSkillKey::IceBolt,
            Self::ChargedBolt => NormalOfferSkillKey::ChargedBolt,
        }
    }

    pub const fn card_key(self) -> NormalOfferCardKey {
        NormalOfferCardKey::Skill(self.skill())
    }
}

/// All four skill identities in the complete Normal level-2 key union.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalOfferSkillKey {
    FireBolt,
    IceBolt,
    ChargedBolt,
    FrozenArmor,
}

/// All six passive identities in the complete Normal level-2 key union.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalOfferPassiveKey {
    Vitality,
    FasterCastRate,
    FasterRunWalk,
    ReplenishLife,
    Telekinesis,
    Warmth,
}

/// Canonical ten-card key union. `ALL` is only exhaustive test/catalog data;
/// hand order always comes from `NormalOfferFrame::offers`, never enum order.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalOfferCardKey {
    Skill(NormalOfferSkillKey),
    Passive(NormalOfferPassiveKey),
}

/// Explicit role carried independently from the card key's numeric rank.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCardKind {
    Skill,
    Passive,
}

impl NormalOfferCardKey {
    pub const ALL: [Self; 10] = [
        Self::Skill(NormalOfferSkillKey::FireBolt),
        Self::Skill(NormalOfferSkillKey::IceBolt),
        Self::Skill(NormalOfferSkillKey::ChargedBolt),
        Self::Skill(NormalOfferSkillKey::FrozenArmor),
        Self::Passive(NormalOfferPassiveKey::Vitality),
        Self::Passive(NormalOfferPassiveKey::FasterCastRate),
        Self::Passive(NormalOfferPassiveKey::FasterRunWalk),
        Self::Passive(NormalOfferPassiveKey::ReplenishLife),
        Self::Passive(NormalOfferPassiveKey::Telekinesis),
        Self::Passive(NormalOfferPassiveKey::Warmth),
    ];

    pub const fn kind(self) -> NormalOfferCardKind {
        match self {
            Self::Skill(_) => NormalOfferCardKind::Skill,
            Self::Passive(_) => NormalOfferCardKind::Passive,
        }
    }

    /// Canonical source identity for host localization/provenance mapping.
    /// Renderers and commands must compare the typed key, never this string.
    pub const fn canonical(self) -> &'static str {
        match self {
            Self::Skill(NormalOfferSkillKey::FireBolt) => "skill:fireBolt",
            Self::Skill(NormalOfferSkillKey::IceBolt) => "skill:iceBolt",
            Self::Skill(NormalOfferSkillKey::ChargedBolt) => "skill:chargedBolt",
            Self::Skill(NormalOfferSkillKey::FrozenArmor) => "skill:frozenArmor",
            Self::Passive(NormalOfferPassiveKey::Vitality) => "passive:vitality",
            Self::Passive(NormalOfferPassiveKey::FasterCastRate) => "passive:fcr",
            Self::Passive(NormalOfferPassiveKey::FasterRunWalk) => "passive:frw",
            Self::Passive(NormalOfferPassiveKey::ReplenishLife) => "passive:replenish",
            Self::Passive(NormalOfferPassiveKey::Telekinesis) => "passive:telekinesis",
            Self::Passive(NormalOfferPassiveKey::Warmth) => "passive:warmth",
        }
    }

    pub const fn expected_max_rank(self) -> u16 {
        match self {
            Self::Skill(_) => 8,
            Self::Passive(_) => 5,
        }
    }

    /// Stable visual identity matching the optional Classic asset descriptors.
    /// This maps no file, bytes, crop or layout and loads no asset.
    pub const fn visual_key(self) -> NormalOfferVisualKey {
        match self {
            Self::Skill(NormalOfferSkillKey::FireBolt) => NormalOfferVisualKey::FireBolt,
            Self::Skill(NormalOfferSkillKey::IceBolt) => NormalOfferVisualKey::IceBolt,
            Self::Skill(NormalOfferSkillKey::ChargedBolt) => NormalOfferVisualKey::ChargedBolt,
            Self::Skill(NormalOfferSkillKey::FrozenArmor) => NormalOfferVisualKey::FrozenArmor,
            Self::Passive(NormalOfferPassiveKey::Vitality) => NormalOfferVisualKey::SmallCharm,
            Self::Passive(NormalOfferPassiveKey::FasterCastRate) => NormalOfferVisualKey::Amulet,
            Self::Passive(NormalOfferPassiveKey::FasterRunWalk) => NormalOfferVisualKey::Boots,
            Self::Passive(NormalOfferPassiveKey::ReplenishLife) => NormalOfferVisualKey::Ring,
            Self::Passive(NormalOfferPassiveKey::Telekinesis) => NormalOfferVisualKey::Telekinesis,
            Self::Passive(NormalOfferPassiveKey::Warmth) => NormalOfferVisualKey::Warmth,
        }
    }
}

/// Rank facts supplied by the host. General unsupported representations may
/// skip ranks; the supported held-level-2 application below is stricter.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferRankTransition {
    current: u16,
    target: u16,
    max: u16,
}

impl NormalOfferRankTransition {
    pub fn new(current: u16, target: u16, max: u16) -> Result<Self, NormalOfferError> {
        if max == 0 {
            return Err(NormalOfferError::InvalidRank {
                current,
                target,
                max,
                reason: "maximum rank must be nonzero",
            });
        }
        if current >= target {
            return Err(NormalOfferError::InvalidRank {
                current,
                target,
                max,
                reason: "target rank must exceed current rank",
            });
        }
        if target > max {
            return Err(NormalOfferError::InvalidRank {
                current,
                target,
                max,
                reason: "target rank exceeds maximum rank",
            });
        }
        Ok(Self {
            current,
            target,
            max,
        })
    }

    pub const fn current(self) -> u16 {
        self.current
    }

    pub const fn target(self) -> u16 {
        self.target
    }

    pub const fn max(self) -> u16 {
        self.max
    }
}

/// Explicit typed application/effect refusal. There is no unknown/default
/// effect variant and every non-held passive carries its exact identity.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferUnsupportedEffect {
    FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
    PassiveEffectApplicationNotImplemented { passive: NormalOfferPassiveKey },
    ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
    MultiKnownSkillAcquisitionAndCastOrderNotModeled,
}

/// Authority-mirrored unsupported application facts, without a `d2s-sim`
/// dependency or attempted effect execution.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCardUnsupported {
    Catalog(NormalOfferUnsupportedEffect),
    HeldSkillNotAtLevelOne {
        skill: NormalOfferOpenerSkill,
        rank: u16,
    },
}

/// Presentation mirror of the authoritative application posture at issue time.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferApplication {
    SupportedHeldSkillLevelTwo { skill: NormalOfferOpenerSkill },
    Unsupported(NormalOfferCardUnsupported),
}

/// Authoritative selection posture. Displaying a card never changes this state.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCardSupport {
    Selectable,
    Unsupported(NormalOfferCardUnsupported),
}

impl NormalOfferCardSupport {
    pub const fn selectable(self) -> bool {
        matches!(self, Self::Selectable)
    }
}

/// Stable semantic visual keys corresponding to the three opening skill icons
/// and seven optional Normal-card source descriptors, not paths or pack bytes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalOfferVisualKey {
    FireBolt,
    IceBolt,
    ChargedBolt,
    FrozenArmor,
    Warmth,
    Telekinesis,
    SmallCharm,
    Amulet,
    Boots,
    Ring,
}

/// Frame treatment is independent of rarity and of rank transition data.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferFrameStyle {
    Base,
    Dim,
}

/// Display rarity, not an offer-weight or RNG sample.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferRarity {
    Magic,
    Rare,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferCardVisual {
    key: NormalOfferVisualKey,
    frame: NormalOfferFrameStyle,
    rarity: NormalOfferRarity,
}

impl NormalOfferCardVisual {
    pub const fn new(
        key: NormalOfferVisualKey,
        frame: NormalOfferFrameStyle,
        rarity: NormalOfferRarity,
    ) -> Self {
        Self { key, frame, rarity }
    }

    pub const fn key(self) -> NormalOfferVisualKey {
        self.key
    }

    pub const fn frame(self) -> NormalOfferFrameStyle {
        self.frame
    }

    pub const fn rarity(self) -> NormalOfferRarity {
        self.rarity
    }
}

/// The five deliberately distinct source text roles.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferTextRole {
    Title,
    Subtitle,
    Brief,
    Description,
    Detail,
}

/// One owned, nonempty localized source string with typed subject/rank/role.
/// `source_key` is localization metadata, never command/card identity. Every
/// provided role in one card uses the exact same locale string; other
/// cards may use different locales. Absence has no invented global locale.
/// Nonempty strings are retained verbatim, including meaningful edge spaces.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferLocalizedText {
    card_key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    target_rank: u16,
    locale: String,
    source_key: String,
    text: String,
}

impl NormalOfferLocalizedText {
    pub fn new(
        card_key: NormalOfferCardKey,
        role: NormalOfferTextRole,
        target_rank: u16,
        locale: impl Into<String>,
        source_key: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<Self, NormalOfferError> {
        let value = Self {
            card_key,
            role,
            target_rank,
            locale: locale.into(),
            source_key: source_key.into(),
            text: text.into(),
        };
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<(), NormalOfferError> {
        validate_identifier(&self.locale, "locale", NORMAL_OFFER_LOCALE_MAX_BYTES, true)?;
        validate_identifier(
            &self.source_key,
            "source_key",
            NORMAL_OFFER_SOURCE_KEY_MAX_BYTES,
            false,
        )?;
        validate_text_presence(&self.text, "text")?;
        if self.text.len() > NORMAL_OFFER_TEXT_MAX_BYTES {
            return Err(NormalOfferError::TextTooLong {
                field: "text",
                found: self.text.len() as u64,
                max: NORMAL_OFFER_TEXT_MAX_BYTES,
            });
        }
        if self.text.contains('\0') {
            return Err(NormalOfferError::InvalidText { field: "text" });
        }
        Ok(())
    }

    pub const fn card_key(&self) -> NormalOfferCardKey {
        self.card_key
    }

    pub const fn role(&self) -> NormalOfferTextRole {
        self.role
    }

    pub const fn target_rank(&self) -> u16 {
        self.target_rank
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn source_key(&self) -> &str {
        &self.source_key
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// Optional detail is explicit about absence and unsupported future effects.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferDetailUnsupported {
    SourceDetailUnavailable,
    FutureEffectNotRepresentable,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCardDetail {
    Provided(NormalOfferLocalizedText),
    NotProvided,
    Unsupported(NormalOfferDetailUnsupported),
}

/// Complete source-backed text roles. `description` cannot silently fall back
/// to `brief`, a blank string or generated "free loot" copy.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferCardText {
    title: NormalOfferLocalizedText,
    subtitle: NormalOfferLocalizedText,
    brief: NormalOfferLocalizedText,
    description: NormalOfferLocalizedText,
    detail: NormalOfferCardDetail,
}

impl NormalOfferCardText {
    pub fn new(
        card_key: NormalOfferCardKey,
        target_rank: u16,
        title: NormalOfferLocalizedText,
        subtitle: NormalOfferLocalizedText,
        brief: NormalOfferLocalizedText,
        description: NormalOfferLocalizedText,
        detail: NormalOfferCardDetail,
    ) -> Result<Self, NormalOfferError> {
        let expected_locale = title.locale.clone();
        for text in [&title, &subtitle, &brief, &description] {
            validate_expected_text(text, card_key, target_rank)?;
            if text.locale != expected_locale {
                return Err(NormalOfferError::LocaleMismatch {
                    key: card_key,
                    expected: expected_locale.clone(),
                    found: text.locale.clone(),
                });
            }
        }
        for (text, role) in [
            (&title, NormalOfferTextRole::Title),
            (&subtitle, NormalOfferTextRole::Subtitle),
            (&brief, NormalOfferTextRole::Brief),
            (&description, NormalOfferTextRole::Description),
        ] {
            if text.role != role {
                return Err(NormalOfferError::TextRoleMismatch {
                    expected: role,
                    found: text.role,
                });
            }
            text.validate()?;
        }
        if let NormalOfferCardDetail::Provided(text) = &detail {
            validate_expected_text(text, card_key, target_rank)?;
            if text.locale != expected_locale {
                return Err(NormalOfferError::LocaleMismatch {
                    key: card_key,
                    expected: expected_locale.clone(),
                    found: text.locale.clone(),
                });
            }
            if text.role != NormalOfferTextRole::Detail {
                return Err(NormalOfferError::TextRoleMismatch {
                    expected: NormalOfferTextRole::Detail,
                    found: text.role,
                });
            }
            text.validate()?;
        }
        Ok(Self {
            title,
            subtitle,
            brief,
            description,
            detail,
        })
    }

    pub const fn title(&self) -> &NormalOfferLocalizedText {
        &self.title
    }

    pub const fn subtitle(&self) -> &NormalOfferLocalizedText {
        &self.subtitle
    }

    pub const fn brief(&self) -> &NormalOfferLocalizedText {
        &self.brief
    }

    pub const fn description(&self) -> &NormalOfferLocalizedText {
        &self.description
    }

    pub const fn detail(&self) -> &NormalOfferCardDetail {
        &self.detail
    }
}

/// Explicit unavailable-card copy. Unsupported bulk generation stays visible
/// as such instead of becoming plausible-looking replacement text.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferContentUnsupported {
    SourceTextNotMapped,
    BulkGeneratedTextNotAccepted,
    FutureEffectNotRepresentable,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferCardContent {
    SourceBacked(Box<NormalOfferCardText>),
    Unsupported(NormalOfferContentUnsupported),
}

impl NormalOfferCardContent {
    fn validate(
        &self,
        card_key: NormalOfferCardKey,
        target_rank: u16,
    ) -> Result<(), NormalOfferError> {
        if let Self::SourceBacked(text) = self {
            let rebuilt = NormalOfferCardText::new(
                card_key,
                target_rank,
                text.title.clone(),
                text.subtitle.clone(),
                text.brief.clone(),
                text.description.clone(),
                text.detail.clone(),
            )?;
            if &rebuilt != text.as_ref() {
                return Err(NormalOfferError::ContentMismatch { key: card_key });
            }
        }
        Ok(())
    }
}

/// One immutable offered card. Position and typed key, not title text or a
/// visual variant interpreted as rank, identify a selection.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferCard {
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    ranks: NormalOfferRankTransition,
    application: NormalOfferApplication,
    support: NormalOfferCardSupport,
    visual: NormalOfferCardVisual,
    content: NormalOfferCardContent,
}

impl NormalOfferCard {
    pub fn new(
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        ranks: NormalOfferRankTransition,
        application: NormalOfferApplication,
        support: NormalOfferCardSupport,
        visual: NormalOfferCardVisual,
        content: NormalOfferCardContent,
    ) -> Result<Self, NormalOfferError> {
        let card = Self {
            position,
            key,
            ranks,
            application,
            support,
            visual,
            content,
        };
        card.validate_shape()?;
        Ok(card)
    }

    fn validate_shape(&self) -> Result<(), NormalOfferError> {
        if self.ranks.max != self.key.expected_max_rank() {
            return Err(NormalOfferError::InvalidMaxRank {
                key: self.key,
                found: self.ranks.max,
                expected: self.key.expected_max_rank(),
            });
        }
        if self.ranks.target > 2 {
            return Err(NormalOfferError::InvalidOfferedRank {
                key: self.key,
                target: self.ranks.target,
                reason: "Normal level-2 cards target rank 1 or 2",
            });
        }
        if self.visual.key != self.key.visual_key() {
            return Err(NormalOfferError::VisualKeyMismatch {
                key: self.key,
                found: self.visual.key,
                expected: self.key.visual_key(),
            });
        }
        match (self.application, self.support) {
            (
                NormalOfferApplication::SupportedHeldSkillLevelTwo { skill },
                NormalOfferCardSupport::Selectable,
            ) => {
                if self.key != skill.card_key() {
                    return Err(NormalOfferError::ApplicationKeyMismatch {
                        key: self.key,
                        claimed: skill,
                    });
                }
                if matches!(skill, NormalOfferOpenerSkill::ChargedBolt) {
                    return Err(NormalOfferError::ApplicationNotCoherent {
                        key: self.key,
                        reason: "Charged Bolt is not a supported held rank upgrade",
                    });
                }
                if self.ranks.current != 1 || self.ranks.target != 2 {
                    return Err(NormalOfferError::InvalidOfferedRank {
                        key: self.key,
                        target: self.ranks.target,
                        reason: "supported held upgrade must be exactly rank 1 to rank 2",
                    });
                }
            }
            (
                NormalOfferApplication::Unsupported(application_reason),
                NormalOfferCardSupport::Unsupported(support_reason),
            ) if application_reason == support_reason => {}
            _ => {
                return Err(NormalOfferError::SupportApplicationMismatch { key: self.key });
            }
        }
        self.content.validate(self.key, self.ranks.target)
    }

    pub const fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub const fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub const fn kind(&self) -> NormalOfferCardKind {
        self.key.kind()
    }

    pub const fn ranks(&self) -> NormalOfferRankTransition {
        self.ranks
    }

    pub const fn application(&self) -> NormalOfferApplication {
        self.application
    }

    pub const fn support(&self) -> NormalOfferCardSupport {
        self.support
    }

    pub const fn selectable(&self) -> bool {
        self.support.selectable()
    }

    pub const fn visual(&self) -> NormalOfferCardVisual {
        self.visual
    }

    pub const fn content(&self) -> &NormalOfferCardContent {
        &self.content
    }
}

/// Snapshot slot occupancy supplied by the host. Values are bounded display
/// facts; the constructor never derives selection support from them.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferSlotOccupancy {
    held: u8,
    capacity: u8,
}

impl NormalOfferSlotOccupancy {
    pub fn new(
        kind: NormalOfferCardKind,
        held: u8,
        capacity: u8,
    ) -> Result<Self, NormalOfferError> {
        if capacity == 0 || capacity > NORMAL_OFFER_SLOT_CAPACITY_MAX {
            return Err(NormalOfferError::SlotCapacity {
                kind,
                capacity,
                max: NORMAL_OFFER_SLOT_CAPACITY_MAX,
            });
        }
        if held > capacity {
            return Err(NormalOfferError::SlotHeldExceedsCapacity {
                kind,
                held,
                capacity,
            });
        }
        Ok(Self { held, capacity })
    }

    pub const fn held(self) -> u8 {
        self.held
    }

    pub const fn capacity(self) -> u8 {
        self.capacity
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferSkipAvailability {
    Available { remaining: NonZeroU8 },
    Exhausted,
}

/// Reroll has no available/count state in this bounded authority increment.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RerollUnavailable {
    CommandUnsupported,
}

/// Banish has no available/count state in this bounded authority increment.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BanishUnavailable {
    CommandUnsupported,
}

/// Immutable authority-supplied controls. Skip 2 means two remaining uses, not
/// reroll 2/banish 2; zero disables skip and no numeric default enables others.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferControls {
    skip_remaining: u8,
    skill_slots: NormalOfferSlotOccupancy,
    passive_slots: NormalOfferSlotOccupancy,
}

impl NormalOfferControls {
    pub fn new(
        skip_remaining: u8,
        skill_slots: NormalOfferSlotOccupancy,
        passive_slots: NormalOfferSlotOccupancy,
    ) -> Result<Self, NormalOfferError> {
        if skip_remaining > NORMAL_OFFER_SKIP_LIMIT {
            return Err(NormalOfferError::SkipOutOfBounds {
                found: skip_remaining,
                max: NORMAL_OFFER_SKIP_LIMIT,
            });
        }
        if skill_slots.held > skill_slots.capacity {
            return Err(NormalOfferError::SlotHeldExceedsCapacity {
                kind: NormalOfferCardKind::Skill,
                held: skill_slots.held,
                capacity: skill_slots.capacity,
            });
        }
        if passive_slots.held > passive_slots.capacity {
            return Err(NormalOfferError::SlotHeldExceedsCapacity {
                kind: NormalOfferCardKind::Passive,
                held: passive_slots.held,
                capacity: passive_slots.capacity,
            });
        }
        Ok(Self {
            skip_remaining,
            skill_slots,
            passive_slots,
        })
    }

    pub const fn skip_remaining(self) -> u8 {
        self.skip_remaining
    }

    pub fn skip_availability(self) -> NormalOfferSkipAvailability {
        match NonZeroU8::new(self.skip_remaining) {
            Some(remaining) => NormalOfferSkipAvailability::Available { remaining },
            None => NormalOfferSkipAvailability::Exhausted,
        }
    }

    pub const fn reroll(self) -> RerollUnavailable {
        RerollUnavailable::CommandUnsupported
    }

    pub const fn banish(self) -> BanishUnavailable {
        BanishUnavailable::CommandUnsupported
    }

    pub const fn skill_slots(self) -> NormalOfferSlotOccupancy {
        self.skill_slots
    }

    pub const fn passive_slots(self) -> NormalOfferSlotOccupancy {
        self.passive_slots
    }
}

/// Selection-fact mismatch, never a command outcome or a claim of success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferSelectionError {
    IndexOutOfBounds {
        found: u8,
    },
    ZeroUiRevision,
    StaleEpoch {
        expected: NormalOfferEpoch,
        displayed: NormalOfferEpoch,
    },
    UiRevisionMismatch {
        expected: u64,
        displayed: u64,
    },
    CardKeyMismatch {
        position: NormalOfferPosition,
        expected: NormalOfferCardKey,
        displayed: NormalOfferCardKey,
    },
    CardNotSelectable {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
    },
}

impl fmt::Display for NormalOfferSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "normal offer selection facts do not match: {self:?}")
    }
}

impl std::error::Error for NormalOfferSelectionError {}

/// Typed intent captured from one displayed immutable offer. This carries no
/// command ID, tick, RNG, target rank, assumed effect or success result.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferSelectionIntent {
    schema: NormalOfferSchemaVersion,
    epoch: NormalOfferEpoch,
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    expected_ui_revision: u64,
}

impl NormalOfferSelectionIntent {
    pub fn new(
        epoch: NormalOfferEpoch,
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        expected_ui_revision: u64,
    ) -> Result<Self, NormalOfferSelectionError> {
        if expected_ui_revision == 0 {
            return Err(NormalOfferSelectionError::ZeroUiRevision);
        }
        Ok(Self {
            schema: NormalOfferSchemaVersion::CURRENT,
            epoch,
            position,
            key,
            expected_ui_revision,
        })
    }

    pub const fn schema(&self) -> NormalOfferSchemaVersion {
        self.schema
    }

    pub const fn epoch(&self) -> NormalOfferEpoch {
        self.epoch
    }

    pub const fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub const fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub const fn expected_ui_revision(&self) -> u64 {
        self.expected_ui_revision
    }

    pub fn encode_canonical(&self, out: &mut Vec<u8>) {
        encode_schema(out);
        put_u32(out, self.epoch.get());
        put_u8(out, self.position.get());
        put_card_key(out, self.key);
        put_u64(out, self.expected_ui_revision);
    }

    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode_canonical(&mut out);
        out
    }

    /// Structural decode only. Call `NormalOfferFrame::validate_selection_intent`
    /// against the actual installed frame before translating any host command.
    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, NormalOfferCodecError> {
        let mut reader = Reader::new(bytes);
        decode_schema(&mut reader)?;
        let epoch = NormalOfferEpoch::try_new(reader.u32("selection.epoch")?)?;
        let raw_index = reader.u8("selection.position")?;
        let position = NormalOfferPosition::try_new(raw_index)
            .map_err(|_| NormalOfferSelectionError::IndexOutOfBounds { found: raw_index })?;
        let key = read_card_key(&mut reader)?;
        let expected_ui_revision = reader.u64("selection.expected_ui_revision")?;
        reader.finish()?;
        Ok(Self::new(epoch, position, key, expected_ui_revision)?)
    }
}

/// Complete validated Normal level-2 offer snapshot. There is no `Default`,
/// opening-hand conversion, live authority reference or public mutable field.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferFrame {
    schema: NormalOfferSchemaVersion,
    identity: NormalOfferIdentity,
    epoch: NormalOfferEpoch,
    creation: NormalOfferCreationKind,
    opened_tick: Tick,
    opener: NormalOfferOpenerSkill,
    offers: [NormalOfferCard; NORMAL_OFFER_HAND_CARD_COUNT],
    controls: NormalOfferControls,
}

impl NormalOfferFrame {
    /// Construct from an exactly-three ordered collection. Zero, one, two and
    /// more-than-three inputs are rejected without padding or truncation.
    pub fn new(
        identity: NormalOfferIdentity,
        epoch: NormalOfferEpoch,
        opened_tick: Tick,
        opener: NormalOfferOpenerSkill,
        cards: Vec<NormalOfferCard>,
        controls: NormalOfferControls,
    ) -> Result<Self, NormalOfferError> {
        let found = cards.len();
        let offers: [NormalOfferCard; NORMAL_OFFER_HAND_CARD_COUNT] = cards
            .try_into()
            .map_err(|_| NormalOfferError::InvalidHandCount { found })?;
        let frame = Self {
            schema: NormalOfferSchemaVersion::CURRENT,
            identity,
            epoch,
            creation: NormalOfferCreationKind::NormalLevelUp,
            opened_tick,
            opener,
            offers,
            controls,
        };
        frame.validate()?;
        Ok(frame)
    }

    /// Construct a fresh, validated Normal offer frame carrying the exact
    /// immutable hand and controls of this frame with a new publication
    /// identity (`{session, generation, seq}`, tick and UI revision). All
    /// non-identity fields are preserved verbatim and revalidated through the
    /// checked constructor; the original frame is never mutated and remains
    /// valid. The new identity must itself validate and cannot precede
    /// `opened_tick` (`OpenedAfterSnapshot`).
    pub fn rebind(&self, identity: NormalOfferIdentity) -> Result<Self, NormalOfferError> {
        self.validate()?;
        Self::new(
            identity,
            self.epoch,
            self.opened_tick,
            self.opener,
            self.offers.to_vec(),
            self.controls,
        )
    }

    pub fn validate(&self) -> Result<(), NormalOfferError> {
        self.identity.validate()?;
        if self.opened_tick.get() == 0 {
            return Err(NormalOfferError::ZeroIdentity {
                field: "opened_tick",
            });
        }
        if self.opened_tick.get() > self.identity.tick.get() {
            return Err(NormalOfferError::OpenedAfterSnapshot {
                opened: self.opened_tick.get(),
                snapshot: self.identity.tick.get(),
            });
        }
        for first in 0..NORMAL_OFFER_HAND_CARD_COUNT {
            for second in first + 1..NORMAL_OFFER_HAND_CARD_COUNT {
                if self.offers[first].position == self.offers[second].position {
                    return Err(NormalOfferError::DuplicatePosition {
                        position: self.offers[first].position,
                    });
                }
                if self.offers[first].key == self.offers[second].key {
                    return Err(NormalOfferError::DuplicateCardKey {
                        first,
                        second,
                        key: self.offers[first].key,
                    });
                }
            }
        }
        for (index, card) in self.offers.iter().enumerate() {
            if card.position.index() != index {
                return Err(NormalOfferError::PositionMismatch {
                    slot: index,
                    found: card.position,
                });
            }
            self.validate_card_for_opener(index, card)?;
        }
        NormalOfferControls::new(
            self.controls.skip_remaining,
            self.controls.skill_slots,
            self.controls.passive_slots,
        )?;
        Ok(())
    }

    fn validate_card_for_opener(
        &self,
        index: usize,
        card: &NormalOfferCard,
    ) -> Result<(), NormalOfferError> {
        card.validate_shape()?;
        let held = card.key == self.opener.card_key();
        if held {
            if card.ranks.target != 2 {
                return Err(NormalOfferError::CardOpenerMismatch {
                    index,
                    key: card.key,
                    opener: self.opener,
                    reason: "held opener card must target rank 2",
                });
            }
            // Canonical application resolves the catalog refusal first for a
            // held Charged Bolt. Only Fire/Ice can reach held-rank mismatch.
            match card.application {
                NormalOfferApplication::SupportedHeldSkillLevelTwo { skill }
                    if skill == self.opener && card.ranks.current == 1 => {}
                NormalOfferApplication::Unsupported(NormalOfferCardUnsupported::Catalog(
                    NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
                )) if self.opener == NormalOfferOpenerSkill::ChargedBolt => {}
                NormalOfferApplication::Unsupported(
                    NormalOfferCardUnsupported::HeldSkillNotAtLevelOne { skill, rank },
                ) if skill == self.opener
                    && !matches!(
                        self.opener,
                        NormalOfferOpenerSkill::ChargedBolt
                    )
                    && rank != 1
                    && rank == card.ranks.current => {}
                _ => {
                    return Err(NormalOfferError::ApplicationNotCoherent {
                        key: card.key,
                        reason: "held card application/rank does not match its opener",
                    });
                }
            }
            return Ok(());
        }

        if card.ranks.current != 0 || card.ranks.target != 1 {
            return Err(NormalOfferError::CardOpenerMismatch {
                index,
                key: card.key,
                opener: self.opener,
                reason: "non-held Normal level-2 cards must be rank 0 to rank 1",
            });
        }
        let expected = expected_nonheld_unsupported(card.key);
        if card.application != NormalOfferApplication::Unsupported(expected) {
            return Err(NormalOfferError::ApplicationNotCoherent {
                key: card.key,
                reason: "non-held card must carry its exact typed unsupported reason",
            });
        }
        Ok(())
    }

    pub const fn schema(&self) -> NormalOfferSchemaVersion {
        self.schema
    }

    pub const fn identity(&self) -> NormalOfferIdentity {
        self.identity
    }

    pub const fn epoch(&self) -> NormalOfferEpoch {
        self.epoch
    }

    pub const fn creation(&self) -> NormalOfferCreationKind {
        self.creation
    }

    pub const fn opened_tick(&self) -> Tick {
        self.opened_tick
    }

    pub const fn opener(&self) -> NormalOfferOpenerSkill {
        self.opener
    }

    pub const fn offers(&self) -> &[NormalOfferCard; NORMAL_OFFER_HAND_CARD_COUNT] {
        &self.offers
    }

    pub const fn controls(&self) -> NormalOfferControls {
        self.controls
    }

    pub fn card(&self, position: NormalOfferPosition) -> &NormalOfferCard {
        &self.offers[position.index()]
    }

    /// Validate ordered snapshots from one session/generation without sorting
    /// or allocating epochs. Duplicate/reused and decreasing epochs fail.
    pub fn validate_epoch_order(frames: &[Self]) -> Result<(), NormalOfferError> {
        for pair in frames.windows(2) {
            let previous = &pair[0];
            let next = &pair[1];
            if previous.identity.session() != next.identity.session()
                || previous.identity.generation() != next.identity.generation()
            {
                return Err(NormalOfferError::EpochLifecycleMismatch {
                    previous: previous.epoch,
                    found: next.epoch,
                });
            }
            if next.epoch == previous.epoch {
                return Err(NormalOfferError::DuplicateEpoch { epoch: next.epoch });
            }
            if next.epoch < previous.epoch {
                return Err(NormalOfferError::NonIncreasingEpoch {
                    previous: previous.epoch,
                    found: next.epoch,
                });
            }
        }
        Ok(())
    }

    /// Read a typed request against the installed immutable frame. Unsupported
    /// cards are presentable but deliberately cannot produce a selection intent.
    pub fn selection_intent(
        &self,
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
    ) -> Result<NormalOfferSelectionIntent, NormalOfferSelectionError> {
        let candidate =
            NormalOfferSelectionIntent::new(self.epoch, position, key, self.identity.ui_revision)?;
        self.validate_selection_intent(&candidate)?;
        Ok(candidate)
    }

    pub fn selection_intent_at(
        &self,
        index: u8,
        key: NormalOfferCardKey,
    ) -> Result<NormalOfferSelectionIntent, NormalOfferSelectionError> {
        let position = NormalOfferPosition::try_new(index)
            .map_err(|_| NormalOfferSelectionError::IndexOutOfBounds { found: index })?;
        self.selection_intent(position, key)
    }

    /// Independently reject stale, reordered, mismatched and unsupported input.
    /// A duplicate/replayed command or authority acceptance is checked later.
    pub fn validate_selection_intent(
        &self,
        intent: &NormalOfferSelectionIntent,
    ) -> Result<(), NormalOfferSelectionError> {
        if intent.epoch != self.epoch {
            return Err(NormalOfferSelectionError::StaleEpoch {
                expected: intent.epoch,
                displayed: self.epoch,
            });
        }
        if intent.expected_ui_revision != self.identity.ui_revision {
            return Err(NormalOfferSelectionError::UiRevisionMismatch {
                expected: intent.expected_ui_revision,
                displayed: self.identity.ui_revision,
            });
        }
        let card = self.card(intent.position);
        if card.key != intent.key {
            return Err(NormalOfferSelectionError::CardKeyMismatch {
                position: intent.position,
                expected: intent.key,
                displayed: card.key,
            });
        }
        if !card.selectable() {
            return Err(NormalOfferSelectionError::CardNotSelectable {
                position: intent.position,
                key: card.key,
            });
        }
        Ok(())
    }

    pub fn encode_canonical(&self, out: &mut Vec<u8>) {
        encode_schema(out);
        put_u64(out, self.identity.session().get());
        put_u32(out, self.identity.generation().get());
        put_u64(out, self.identity.snapshot.seq);
        put_u64(out, self.identity.tick.get());
        put_u64(out, self.identity.ui_revision);
        put_u32(out, self.epoch.get());
        put_u8(out, 0); // NormalLevelUp creation tag.
        put_u64(out, self.opened_tick.get());
        put_u8(out, opener_tag(self.opener));
        put_u8(out, self.controls.skip_remaining);
        put_u8(out, self.controls.skill_slots.held);
        put_u8(out, self.controls.skill_slots.capacity);
        put_u8(out, self.controls.passive_slots.held);
        put_u8(out, self.controls.passive_slots.capacity);
        put_u8(out, 0); // RerollUnavailable::CommandUnsupported.
        put_u8(out, 0); // BanishUnavailable::CommandUnsupported.
        put_u8(out, NORMAL_OFFER_HAND_CARD_COUNT as u8);
        for card in &self.offers {
            put_u8(out, card.position.get());
            put_u8(out, card_kind_tag(card.kind()));
            put_card_key(out, card.key);
            put_u16(out, card.ranks.current);
            put_u16(out, card.ranks.target);
            put_u16(out, card.ranks.max);
            put_application(out, card.application);
            put_support(out, card.support);
            put_u8(out, visual_tag(card.visual.key));
            put_u8(
                out,
                match card.visual.frame {
                    NormalOfferFrameStyle::Base => 0,
                    NormalOfferFrameStyle::Dim => 1,
                },
            );
            put_u8(
                out,
                match card.visual.rarity {
                    NormalOfferRarity::Magic => 0,
                    NormalOfferRarity::Rare => 1,
                },
            );
            put_content(out, &card.content);
        }
    }

    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode_canonical(&mut out);
        out
    }

    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, NormalOfferCodecError> {
        let mut reader = Reader::new(bytes);
        decode_schema(&mut reader)?;
        let identity = NormalOfferIdentity::new(
            SnapshotId::new(
                SessionId::new(reader.u64("identity.session")?),
                GenerationId::new(reader.u32("identity.generation")?),
                reader.u64("identity.snapshot")?,
            ),
            Tick::new(reader.u64("identity.tick")?),
            reader.u64("identity.ui_revision")?,
        )?;
        let epoch = NormalOfferEpoch::try_new(reader.u32("epoch")?)?;
        let creation = read_creation(&mut reader)?;
        let opened_tick = Tick::new(reader.u64("opened_tick")?);
        let opener = read_opener(&mut reader)?;
        let skip_remaining = reader.u8("controls.skip_remaining")?;
        let skill_slots = NormalOfferSlotOccupancy::new(
            NormalOfferCardKind::Skill,
            reader.u8("controls.skill_slots.held")?,
            reader.u8("controls.skill_slots.capacity")?,
        )?;
        let passive_slots = NormalOfferSlotOccupancy::new(
            NormalOfferCardKind::Passive,
            reader.u8("controls.passive_slots.held")?,
            reader.u8("controls.passive_slots.capacity")?,
        )?;
        read_reroll_unavailable(&mut reader)?;
        read_banish_unavailable(&mut reader)?;
        let controls = NormalOfferControls::new(skip_remaining, skill_slots, passive_slots)?;
        let found = reader.u8("offers.count")?;
        if usize::from(found) != NORMAL_OFFER_HAND_CARD_COUNT {
            return Err(NormalOfferError::InvalidHandCount {
                found: usize::from(found),
            }
            .into());
        }
        let mut cards = Vec::with_capacity(NORMAL_OFFER_HAND_CARD_COUNT);
        for _ in 0..NORMAL_OFFER_HAND_CARD_COUNT {
            cards.push(read_card(&mut reader)?);
        }
        reader.finish()?;
        let frame = Self::new(identity, epoch, opened_tick, opener, cards, controls)?;
        if frame.creation != creation {
            return Err(NormalOfferError::CreationMismatch.into());
        }
        Ok(frame)
    }
}

/// Compare the complete immutable hand semantics of two Normal offer frames:
/// schema, epoch, creation kind, opened tick, opener, all three ordered cards
/// (positions, keys, rank transitions, applications, support, visuals and full
/// source-backed content/locale/source keys/detail) and controls. Only the
/// publication identity triple `{SnapshotId, tick, ui_revision}` is excluded.
///
/// This is the UI-revision continuity/semantic-screen relation only. It is NOT
/// frame payload identity: the strict derived `PartialEq`/`Hash` remain the
/// full frame identity used for exact replay/digest comparison, and a changed
/// rebuilt identity may change the payload digest while the hand is equal.
pub fn normal_offer_hand_eq(a: &NormalOfferFrame, b: &NormalOfferFrame) -> bool {
    a.schema == b.schema
        && a.epoch == b.epoch
        && a.creation == b.creation
        && a.opened_tick == b.opened_tick
        && a.opener == b.opener
        && a.offers == b.offers
        && a.controls == b.controls
}

/// Complete validation/construction failure. Cross-field errors deliberately
/// retain the typed key/index wherever useful for host diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferError {
    Schema {
        found: u16,
        expected: u16,
    },
    ZeroIdentity {
        field: &'static str,
    },
    EpochOutOfBounds {
        found: u64,
    },
    OpenedAfterSnapshot {
        opened: u64,
        snapshot: u64,
    },
    InvalidHandCount {
        found: usize,
    },
    InvalidPosition {
        found: u8,
    },
    DuplicatePosition {
        position: NormalOfferPosition,
    },
    PositionMismatch {
        slot: usize,
        found: NormalOfferPosition,
    },
    DuplicateCardKey {
        first: usize,
        second: usize,
        key: NormalOfferCardKey,
    },
    CardKindMismatch {
        key: NormalOfferCardKey,
        declared: NormalOfferCardKind,
    },
    InvalidRank {
        current: u16,
        target: u16,
        max: u16,
        reason: &'static str,
    },
    InvalidMaxRank {
        key: NormalOfferCardKey,
        found: u16,
        expected: u16,
    },
    InvalidOfferedRank {
        key: NormalOfferCardKey,
        target: u16,
        reason: &'static str,
    },
    ApplicationKeyMismatch {
        key: NormalOfferCardKey,
        claimed: NormalOfferOpenerSkill,
    },
    ApplicationNotCoherent {
        key: NormalOfferCardKey,
        reason: &'static str,
    },
    SupportApplicationMismatch {
        key: NormalOfferCardKey,
    },
    CardOpenerMismatch {
        index: usize,
        key: NormalOfferCardKey,
        opener: NormalOfferOpenerSkill,
        reason: &'static str,
    },
    SlotCapacity {
        kind: NormalOfferCardKind,
        capacity: u8,
        max: u8,
    },
    SlotHeldExceedsCapacity {
        kind: NormalOfferCardKind,
        held: u8,
        capacity: u8,
    },
    SkipOutOfBounds {
        found: u8,
        max: u8,
    },
    VisualKeyMismatch {
        key: NormalOfferCardKey,
        found: NormalOfferVisualKey,
        expected: NormalOfferVisualKey,
    },
    EmptyText {
        field: &'static str,
    },
    WhitespaceOnlyText {
        field: &'static str,
    },
    LocaleMismatch {
        key: NormalOfferCardKey,
        expected: String,
        found: String,
    },
    TextTooLong {
        field: &'static str,
        found: u64,
        max: usize,
    },
    InvalidText {
        field: &'static str,
    },
    TextSubjectMismatch {
        expected: NormalOfferCardKey,
        found: NormalOfferCardKey,
    },
    TextRoleMismatch {
        expected: NormalOfferTextRole,
        found: NormalOfferTextRole,
    },
    TextRankMismatch {
        expected: u16,
        found: u16,
    },
    ContentMismatch {
        key: NormalOfferCardKey,
    },
    DuplicateEpoch {
        epoch: NormalOfferEpoch,
    },
    NonIncreasingEpoch {
        previous: NormalOfferEpoch,
        found: NormalOfferEpoch,
    },
    EpochLifecycleMismatch {
        previous: NormalOfferEpoch,
        found: NormalOfferEpoch,
    },
    CreationMismatch,
}

impl fmt::Display for NormalOfferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid Normal offer presentation: {self:?}")
    }
}

impl std::error::Error for NormalOfferError {}

/// Strict transport failures. Unknown/trailing field bytes are never ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferCodecError {
    Truncated { context: &'static str },
    TrailingBytes { remaining: usize },
    NonzeroReserved { offset: usize, found: u8 },
    UnknownTag { field: &'static str, found: u8 },
    InvalidUtf8 { field: &'static str },
    Invalid(NormalOfferError),
    Selection(NormalOfferSelectionError),
}

impl fmt::Display for NormalOfferCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid canonical Normal offer encoding: {self:?}")
    }
}

impl std::error::Error for NormalOfferCodecError {}

impl From<NormalOfferError> for NormalOfferCodecError {
    fn from(value: NormalOfferError) -> Self {
        Self::Invalid(value)
    }
}

impl From<NormalOfferSelectionError> for NormalOfferCodecError {
    fn from(value: NormalOfferSelectionError) -> Self {
        Self::Selection(value)
    }
}

fn expected_nonheld_unsupported(key: NormalOfferCardKey) -> NormalOfferCardUnsupported {
    let effect = match key {
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor) => {
            NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented
        }
        NormalOfferCardKey::Skill(_) => {
            NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled
        }
        NormalOfferCardKey::Passive(passive) => {
            NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented { passive }
        }
    };
    NormalOfferCardUnsupported::Catalog(effect)
}

fn validate_expected_text(
    text: &NormalOfferLocalizedText,
    key: NormalOfferCardKey,
    target_rank: u16,
) -> Result<(), NormalOfferError> {
    if text.card_key != key {
        return Err(NormalOfferError::TextSubjectMismatch {
            expected: key,
            found: text.card_key,
        });
    }
    if text.target_rank != target_rank {
        return Err(NormalOfferError::TextRankMismatch {
            expected: target_rank,
            found: text.target_rank,
        });
    }
    Ok(())
}

fn validate_text_presence(value: &str, field: &'static str) -> Result<(), NormalOfferError> {
    if value.is_empty() {
        return Err(NormalOfferError::EmptyText { field });
    }
    if value.trim().is_empty() {
        return Err(NormalOfferError::WhitespaceOnlyText { field });
    }
    Ok(())
}

fn validate_identifier(
    value: &str,
    field: &'static str,
    max: usize,
    locale: bool,
) -> Result<(), NormalOfferError> {
    validate_text_presence(value, field)?;
    if value.len() > max {
        return Err(NormalOfferError::TextTooLong {
            field,
            found: value.len() as u64,
            max,
        });
    }
    let valid = if locale {
        value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && value
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
    } else {
        !value.chars().any(char::is_control)
    };
    if !valid {
        return Err(NormalOfferError::InvalidText { field });
    }
    Ok(())
}

fn card_kind_tag(kind: NormalOfferCardKind) -> u8 {
    match kind {
        NormalOfferCardKind::Skill => 0,
        NormalOfferCardKind::Passive => 1,
    }
}

fn opener_tag(opener: NormalOfferOpenerSkill) -> u8 {
    match opener {
        NormalOfferOpenerSkill::FireBolt => 0,
        NormalOfferOpenerSkill::IceBolt => 1,
        NormalOfferOpenerSkill::ChargedBolt => 2,
    }
}

fn visual_tag(visual: NormalOfferVisualKey) -> u8 {
    match visual {
        NormalOfferVisualKey::FireBolt => 0,
        NormalOfferVisualKey::IceBolt => 1,
        NormalOfferVisualKey::ChargedBolt => 2,
        NormalOfferVisualKey::FrozenArmor => 3,
        NormalOfferVisualKey::Warmth => 4,
        NormalOfferVisualKey::Telekinesis => 5,
        NormalOfferVisualKey::SmallCharm => 6,
        NormalOfferVisualKey::Amulet => 7,
        NormalOfferVisualKey::Boots => 8,
        NormalOfferVisualKey::Ring => 9,
    }
}

fn put_u8(out: &mut Vec<u8>, value: u8) {
    out.push(value);
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn encode_schema(out: &mut Vec<u8>) {
    put_u16(out, NORMAL_OFFER_SCHEMA_VERSION);
    put_u8(out, 0); // Required reserved byte; extensions cannot be ignored.
}

fn put_card_key(out: &mut Vec<u8>, key: NormalOfferCardKey) {
    let tag = match key {
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt) => 0,
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt) => 1,
        NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt) => 2,
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor) => 3,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality) => 4,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate) => 5,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk) => 6,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife) => 7,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis) => 8,
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth) => 9,
    };
    put_u8(out, tag);
}

fn put_passive(out: &mut Vec<u8>, passive: NormalOfferPassiveKey) {
    let tag = match passive {
        NormalOfferPassiveKey::Vitality => 0,
        NormalOfferPassiveKey::FasterCastRate => 1,
        NormalOfferPassiveKey::FasterRunWalk => 2,
        NormalOfferPassiveKey::ReplenishLife => 3,
        NormalOfferPassiveKey::Telekinesis => 4,
        NormalOfferPassiveKey::Warmth => 5,
    };
    put_u8(out, tag);
}

fn put_unsupported(out: &mut Vec<u8>, reason: NormalOfferCardUnsupported) {
    match reason {
        NormalOfferCardUnsupported::Catalog(effect) => {
            put_u8(out, 0);
            match effect {
                NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented => put_u8(out, 0),
                NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented { passive } => {
                    put_u8(out, 1);
                    put_passive(out, passive);
                }
                NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits => put_u8(out, 2),
                NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled => put_u8(out, 3),
            }
        }
        NormalOfferCardUnsupported::HeldSkillNotAtLevelOne { skill, rank } => {
            put_u8(out, 1);
            put_u8(out, opener_tag(skill));
            put_u16(out, rank);
        }
    }
}

fn put_application(out: &mut Vec<u8>, application: NormalOfferApplication) {
    match application {
        NormalOfferApplication::SupportedHeldSkillLevelTwo { skill } => {
            put_u8(out, 0);
            put_u8(out, opener_tag(skill));
        }
        NormalOfferApplication::Unsupported(reason) => {
            put_u8(out, 1);
            put_unsupported(out, reason);
        }
    }
}

fn put_support(out: &mut Vec<u8>, support: NormalOfferCardSupport) {
    match support {
        NormalOfferCardSupport::Selectable => put_u8(out, 0),
        NormalOfferCardSupport::Unsupported(reason) => {
            put_u8(out, 1);
            put_unsupported(out, reason);
        }
    }
}

fn put_string(out: &mut Vec<u8>, value: &str) {
    let length = u32::try_from(value.len()).expect("bounded Normal offer text length");
    put_u32(out, length);
    out.extend_from_slice(value.as_bytes());
}

fn put_text(out: &mut Vec<u8>, text: &NormalOfferLocalizedText) {
    put_card_key(out, text.card_key);
    put_u8(
        out,
        match text.role {
            NormalOfferTextRole::Title => 0,
            NormalOfferTextRole::Subtitle => 1,
            NormalOfferTextRole::Brief => 2,
            NormalOfferTextRole::Description => 3,
            NormalOfferTextRole::Detail => 4,
        },
    );
    put_u16(out, text.target_rank);
    put_string(out, &text.locale);
    put_string(out, &text.source_key);
    put_string(out, &text.text);
}

fn put_content(out: &mut Vec<u8>, content: &NormalOfferCardContent) {
    match content {
        NormalOfferCardContent::SourceBacked(text) => {
            put_u8(out, 0);
            put_text(out, &text.title);
            put_text(out, &text.subtitle);
            put_text(out, &text.brief);
            put_text(out, &text.description);
            match &text.detail {
                NormalOfferCardDetail::Provided(detail) => {
                    put_u8(out, 0);
                    put_text(out, detail);
                }
                NormalOfferCardDetail::NotProvided => put_u8(out, 1),
                NormalOfferCardDetail::Unsupported(reason) => {
                    put_u8(out, 2);
                    put_u8(
                        out,
                        match reason {
                            NormalOfferDetailUnsupported::SourceDetailUnavailable => 0,
                            NormalOfferDetailUnsupported::FutureEffectNotRepresentable => 1,
                        },
                    );
                }
            }
        }
        NormalOfferCardContent::Unsupported(reason) => {
            put_u8(out, 1);
            put_u8(
                out,
                match reason {
                    NormalOfferContentUnsupported::SourceTextNotMapped => 0,
                    NormalOfferContentUnsupported::BulkGeneratedTextNotAccepted => 1,
                    NormalOfferContentUnsupported::FutureEffectNotRepresentable => 2,
                },
            );
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(
        &mut self,
        count: usize,
        context: &'static str,
    ) -> Result<&'a [u8], NormalOfferCodecError> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or(NormalOfferCodecError::Truncated { context })?;
        let value = self
            .bytes
            .get(self.offset..end)
            .ok_or(NormalOfferCodecError::Truncated { context })?;
        self.offset = end;
        Ok(value)
    }

    fn u8(&mut self, context: &'static str) -> Result<u8, NormalOfferCodecError> {
        Ok(self.take(1, context)?[0])
    }

    fn u16(&mut self, context: &'static str) -> Result<u16, NormalOfferCodecError> {
        Ok(u16::from_le_bytes(
            self.take(2, context)?.try_into().expect("two bytes"),
        ))
    }

    fn u32(&mut self, context: &'static str) -> Result<u32, NormalOfferCodecError> {
        Ok(u32::from_le_bytes(
            self.take(4, context)?.try_into().expect("four bytes"),
        ))
    }

    fn u64(&mut self, context: &'static str) -> Result<u64, NormalOfferCodecError> {
        Ok(u64::from_le_bytes(
            self.take(8, context)?.try_into().expect("eight bytes"),
        ))
    }

    fn tag(&mut self, field: &'static str, maximum: u8) -> Result<u8, NormalOfferCodecError> {
        let tag = self.u8(field)?;
        if tag > maximum {
            Err(NormalOfferCodecError::UnknownTag { field, found: tag })
        } else {
            Ok(tag)
        }
    }

    fn string(&mut self, field: &'static str, max: usize) -> Result<String, NormalOfferCodecError> {
        let length = self.u32(field)? as usize;
        if length > max {
            return Err(NormalOfferError::TextTooLong {
                field,
                found: length as u64,
                max,
            }
            .into());
        }
        let bytes = self.take(length, field)?;
        let text = core::str::from_utf8(bytes)
            .map_err(|_| NormalOfferCodecError::InvalidUtf8 { field })?;
        Ok(text.to_owned())
    }

    fn finish(&self) -> Result<(), NormalOfferCodecError> {
        let remaining = self.bytes.len() - self.offset;
        if remaining == 0 {
            Ok(())
        } else {
            Err(NormalOfferCodecError::TrailingBytes { remaining })
        }
    }
}

fn decode_schema(
    reader: &mut Reader<'_>,
) -> Result<NormalOfferSchemaVersion, NormalOfferCodecError> {
    let schema = NormalOfferSchemaVersion::try_new(reader.u16("schema")?)?;
    let reserved_offset = reader.offset;
    let reserved = reader.u8("reserved")?;
    if reserved != 0 {
        return Err(NormalOfferCodecError::NonzeroReserved {
            offset: reserved_offset,
            found: reserved,
        });
    }
    Ok(schema)
}

fn read_card_key(reader: &mut Reader<'_>) -> Result<NormalOfferCardKey, NormalOfferCodecError> {
    let key = match reader.tag("card.key", 9)? {
        0 => NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
        1 => NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        2 => NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
        3 => NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
        4 => NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
        5 => NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate),
        6 => NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
        7 => NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife),
        8 => NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis),
        _ => NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
    };
    Ok(key)
}

fn read_passive(reader: &mut Reader<'_>) -> Result<NormalOfferPassiveKey, NormalOfferCodecError> {
    let passive = match reader.tag("unsupported.passive", 5)? {
        0 => NormalOfferPassiveKey::Vitality,
        1 => NormalOfferPassiveKey::FasterCastRate,
        2 => NormalOfferPassiveKey::FasterRunWalk,
        3 => NormalOfferPassiveKey::ReplenishLife,
        4 => NormalOfferPassiveKey::Telekinesis,
        _ => NormalOfferPassiveKey::Warmth,
    };
    Ok(passive)
}

fn read_opener(reader: &mut Reader<'_>) -> Result<NormalOfferOpenerSkill, NormalOfferCodecError> {
    let opener = match reader.tag("opener", 2)? {
        0 => NormalOfferOpenerSkill::FireBolt,
        1 => NormalOfferOpenerSkill::IceBolt,
        _ => NormalOfferOpenerSkill::ChargedBolt,
    };
    Ok(opener)
}

fn read_creation(
    reader: &mut Reader<'_>,
) -> Result<NormalOfferCreationKind, NormalOfferCodecError> {
    match reader.tag("creation", 0)? {
        0 => Ok(NormalOfferCreationKind::NormalLevelUp),
        _ => unreachable!("tag is bounded"),
    }
}

fn read_reroll_unavailable(
    reader: &mut Reader<'_>,
) -> Result<RerollUnavailable, NormalOfferCodecError> {
    match reader.tag("controls.reroll", 0)? {
        0 => Ok(RerollUnavailable::CommandUnsupported),
        _ => unreachable!("tag is bounded"),
    }
}

fn read_banish_unavailable(
    reader: &mut Reader<'_>,
) -> Result<BanishUnavailable, NormalOfferCodecError> {
    match reader.tag("controls.banish", 0)? {
        0 => Ok(BanishUnavailable::CommandUnsupported),
        _ => unreachable!("tag is bounded"),
    }
}

fn read_unsupported(
    reader: &mut Reader<'_>,
) -> Result<NormalOfferCardUnsupported, NormalOfferCodecError> {
    let reason = match reader.tag("unsupported.kind", 1)? {
        0 => {
            let effect = match reader.tag("unsupported.effect", 3)? {
                0 => NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
                1 => NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented {
                    passive: read_passive(reader)?,
                },
                2 => NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
                _ => NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
            };
            NormalOfferCardUnsupported::Catalog(effect)
        }
        _ => NormalOfferCardUnsupported::HeldSkillNotAtLevelOne {
            skill: read_opener(reader)?,
            rank: reader.u16("unsupported.held_rank")?,
        },
    };
    Ok(reason)
}

fn read_application(
    reader: &mut Reader<'_>,
) -> Result<NormalOfferApplication, NormalOfferCodecError> {
    let application = match reader.tag("application", 1)? {
        0 => NormalOfferApplication::SupportedHeldSkillLevelTwo {
            skill: read_opener(reader)?,
        },
        _ => NormalOfferApplication::Unsupported(read_unsupported(reader)?),
    };
    Ok(application)
}

fn read_support(reader: &mut Reader<'_>) -> Result<NormalOfferCardSupport, NormalOfferCodecError> {
    let support = match reader.tag("support", 1)? {
        0 => NormalOfferCardSupport::Selectable,
        _ => NormalOfferCardSupport::Unsupported(read_unsupported(reader)?),
    };
    Ok(support)
}

fn read_visual(reader: &mut Reader<'_>) -> Result<NormalOfferVisualKey, NormalOfferCodecError> {
    let visual = match reader.tag("visual.key", 9)? {
        0 => NormalOfferVisualKey::FireBolt,
        1 => NormalOfferVisualKey::IceBolt,
        2 => NormalOfferVisualKey::ChargedBolt,
        3 => NormalOfferVisualKey::FrozenArmor,
        4 => NormalOfferVisualKey::Warmth,
        5 => NormalOfferVisualKey::Telekinesis,
        6 => NormalOfferVisualKey::SmallCharm,
        7 => NormalOfferVisualKey::Amulet,
        8 => NormalOfferVisualKey::Boots,
        _ => NormalOfferVisualKey::Ring,
    };
    Ok(visual)
}

fn read_text(reader: &mut Reader<'_>) -> Result<NormalOfferLocalizedText, NormalOfferCodecError> {
    let card_key = read_card_key(reader)?;
    let role = match reader.tag("text.role", 4)? {
        0 => NormalOfferTextRole::Title,
        1 => NormalOfferTextRole::Subtitle,
        2 => NormalOfferTextRole::Brief,
        3 => NormalOfferTextRole::Description,
        _ => NormalOfferTextRole::Detail,
    };
    let target_rank = reader.u16("text.target_rank")?;
    let locale = reader.string("locale", NORMAL_OFFER_LOCALE_MAX_BYTES)?;
    let source_key = reader.string("source_key", NORMAL_OFFER_SOURCE_KEY_MAX_BYTES)?;
    let text = reader.string("text", NORMAL_OFFER_TEXT_MAX_BYTES)?;
    Ok(NormalOfferLocalizedText::new(
        card_key,
        role,
        target_rank,
        locale,
        source_key,
        text,
    )?)
}

fn read_content(reader: &mut Reader<'_>) -> Result<NormalOfferCardContent, NormalOfferCodecError> {
    match reader.tag("content", 1)? {
        0 => {
            let title = read_text(reader)?;
            let subtitle = read_text(reader)?;
            let brief = read_text(reader)?;
            let description = read_text(reader)?;
            let detail = match reader.tag("detail", 2)? {
                0 => NormalOfferCardDetail::Provided(read_text(reader)?),
                1 => NormalOfferCardDetail::NotProvided,
                _ => {
                    let reason = match reader.tag("detail.unsupported", 1)? {
                        0 => NormalOfferDetailUnsupported::SourceDetailUnavailable,
                        _ => NormalOfferDetailUnsupported::FutureEffectNotRepresentable,
                    };
                    NormalOfferCardDetail::Unsupported(reason)
                }
            };
            let card_key = title.card_key;
            let target_rank = title.target_rank;
            let text = NormalOfferCardText::new(
                card_key,
                target_rank,
                title,
                subtitle,
                brief,
                description,
                detail,
            )?;
            Ok(NormalOfferCardContent::SourceBacked(Box::new(text)))
        }
        _ => {
            let reason = match reader.tag("content.unsupported", 2)? {
                0 => NormalOfferContentUnsupported::SourceTextNotMapped,
                1 => NormalOfferContentUnsupported::BulkGeneratedTextNotAccepted,
                _ => NormalOfferContentUnsupported::FutureEffectNotRepresentable,
            };
            Ok(NormalOfferCardContent::Unsupported(reason))
        }
    }
}

fn read_card(reader: &mut Reader<'_>) -> Result<NormalOfferCard, NormalOfferCodecError> {
    let position = NormalOfferPosition::try_new(reader.u8("card.position")?)?;
    let declared_kind = match reader.tag("card.kind", 1)? {
        0 => NormalOfferCardKind::Skill,
        _ => NormalOfferCardKind::Passive,
    };
    let key = read_card_key(reader)?;
    if declared_kind != key.kind() {
        return Err(NormalOfferError::CardKindMismatch {
            key,
            declared: declared_kind,
        }
        .into());
    }
    let ranks = NormalOfferRankTransition::new(
        reader.u16("rank.current")?,
        reader.u16("rank.target")?,
        reader.u16("rank.max")?,
    )?;
    let application = read_application(reader)?;
    let support = read_support(reader)?;
    let visual = NormalOfferCardVisual::new(
        read_visual(reader)?,
        match reader.tag("visual.frame", 1)? {
            0 => NormalOfferFrameStyle::Base,
            _ => NormalOfferFrameStyle::Dim,
        },
        match reader.tag("visual.rarity", 1)? {
            0 => NormalOfferRarity::Magic,
            _ => NormalOfferRarity::Rare,
        },
    );
    let content = read_content(reader)?;
    Ok(NormalOfferCard::new(
        position,
        key,
        ranks,
        application,
        support,
        visual,
        content,
    )?)
}
