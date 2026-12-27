//! Read-only bounded Normal level-2 offer presentation mapping.
//!
//! This module sits between the authoritative `d2s_sim` Normal offer state and the
//! additive `d2s_client_api::normal_offer` presentation contract. It performs pure
//! read-only mapping from one immutable [`GameView`] borrow:
//!
//! - captures the immutable hand identity, epoch, opener, held bounded rank, slot
//!   counts, skip counter and same-view combat status;
//! - keeps the published ten-card catalog facts (exact ranks, weights, effects and
//!   provenance) as typed metadata instead of re-deriving numbers from display text;
//! - produces source-backed English text roles for all ten pool cards at their only
//!   offered ranks (held level-2 upgrade or new level-1 card), with a bounded
//!   integer/template formatter over catalog facts and an explicit typed unavailable
//!   outcome whenever a required literal/rank/locale is not mapped;
//! - constructs the checked `NormalOfferFrame`/`NormalOfferCard`/`NormalOfferIdentity`
//!   values only through the client-api constructors (including canonical generation
//!   zero, never remapped to generation one);
//! - exposes read-only selection-intent and skip guards that revalidate against the
//!   current `GameView` and only ever emit the existing host canonical
//!   [`NormalCommandAction::PickNormalLevelUpCard`] / [`NormalCommandAction::SkipNormalLevelUp`]
//!   actions (never a direct `ClientCommand`);
//! - defines a narrow sealed-publication candidate that requires a real
//!   `Arc<PublishedFrame>` from the publisher and verifies snapshot sequence, tick,
//!   tick-duration and UI revision against the immutable identity. Frame protocol
//!   v6 / UI schema v2 carries the checked offer directly as
//!   `UiScreen::NormalOffer(Arc<NormalOfferFrame>)`; binding succeeds only when the
//!   sealed frame's embedded offer is exactly equal to this mapping's checked frame
//!   (exact header snapshot, tick, canonical duration and UI revision). HUD,
//!   opening, empty-opening, pause, death, none and main-menu screens remain
//!   explicit typed failures and are never accepted as a normal offer frame.
//!
//! Nothing here mutates authority, advances ticks, consumes RNG, allocates an epoch,
//! writes a save, fabricates a hand/frame/card key or broadens gameplay to Frozen
//! Armor or passive application. Opening first-pick, legacy unsupported non-opening
//! and world-less no-offer states are returned as explicit not-normal reasons and
//! are never coerced into a normal offer.
//!
//! Reference metadata is the public pinned catalog (`d2s_sim::normal_upgrades::
//! REFERENCE_PIN`, build `20261224.1`, commit `b9cdbd537`); exact per-card provenance
//! stays in [`NormalOfferCardFacts::provenance`].

use std::fmt;
use std::sync::Arc;

use d2s_client_api::normal_offer::{
    NormalOfferApplication, NormalOfferCard, NormalOfferCardContent, NormalOfferCardDetail,
    NormalOfferCardKey, NormalOfferCardSupport, NormalOfferCardText, NormalOfferCardUnsupported,
    NormalOfferCardVisual, NormalOfferControls, NormalOfferCreationKind, NormalOfferEpoch,
    NormalOfferError as NormalOfferDtoError, NormalOfferFrame, NormalOfferFrameStyle,
    NormalOfferIdentity, NormalOfferLocalizedText, NormalOfferOpenerSkill, NormalOfferPassiveKey,
    NormalOfferPosition, NormalOfferRankTransition, NormalOfferRarity, NormalOfferSelectionError,
    NormalOfferSelectionIntent, NormalOfferSkillKey, NormalOfferSkipAvailability,
    NormalOfferSlotOccupancy, NormalOfferTextRole, NormalOfferUnsupportedEffect,
};
use d2s_client_api::{
    CANONICAL_TICK_DURATION, FrameBody, ProtocolError, PublishedFrame, SnapshotId, Tick,
    UiSchemaError, UiScreen, UiSnapshot, validate_ui_snapshot,
};
use d2s_sim::game::{GameModeKind, GameView, LevelUpOffer, PlayState};
use d2s_sim::normal_offers::{
    NormalOfferError, OfferCardApplication, OfferCardKey, OfferCardUnsupported, OfferCreationKind,
    OfferEpoch, card_application,
};
use d2s_sim::normal_upgrades::{
    CardChange, CardEffect, CardKey, ComputedRatio, ExactRatio, OPENING_VARIANTS, PassiveEffect,
    PassiveId, ProjectileSkillEffect, REFERENCE_PIN, RuleProvenance, UnsupportedCardEffect,
    UpgradeCard, UpgradeSkillId, held_upgrade_key, level_two_pool,
};
use d2s_sim::opening::OpeningSkill as SimOpeningSkill;
use d2s_sim::projection::UiRevision;
use d2s_sim::skill_casts::{SkillKind, SkillRank};
use d2s_sim::{CommandId, Tick as SimTick};

use crate::normal_input::{NormalCommandAction, NormalCommandInput};
use crate::normal_status::{NormalCombatStatus, NormalStatusError};

/// Locale of the pinned source literal strings mapped here. No other locale is
/// invented or machine-translated; any other locale resolves to typed unavailable.
pub const NORMAL_OFFER_SOURCE_LOCALE: &str = "en-US";

/// Source/default Normal slot capacity (`Ld/Rd = e => e.slots ?? 6`; difficulty
/// Normal adds zero), used only for bounded display occupancy facts.
pub const NORMAL_OFFER_SOURCE_SLOT_CAPACITY: u8 = 6;

/// Bounded authority has no passive-level state; the initial Normal level-2
/// display therefore reports zero held passives (never an invented passive store).
pub const NORMAL_OFFER_BOUNDED_PASSIVE_COUNT: u8 = 0;

/// Source catalog pin stored as metadata in facts (never used as gameplay logic).
pub const NORMAL_OFFER_REFERENCE_PIN: d2s_sim::normal_upgrades::ReferencePin = REFERENCE_PIN;

/// The thirteen `(card key, offered target rank)` pairs in the complete Normal
/// level-2 catalog: three opening bolts at level 1 (new) and level 2 (held upgrade),
/// Frozen Armor level 1, and the six level-1 passives. Every one has a literal source
/// text entry; all ten pool cards for every opener are covered.
pub const NORMAL_OFFER_SOURCE_TEXT_COVERAGE: [(NormalOfferCardKey, u16); 13] = [
    (NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt), 1),
    (NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt), 2),
    (NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt), 1),
    (NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt), 2),
    (
        NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
        1,
    ),
    (
        NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
        2,
    ),
    (
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
        1,
    ),
    (
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
        1,
    ),
    (
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate),
        1,
    ),
    (
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
        1,
    ),
    (
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife),
        1,
    ),
    (
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis),
        1,
    ),
    (
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
        1,
    ),
];

// ---------------------------------------------------------------------------
// Key/opener conversions (closed, exact; no string parsing or positional guesses)
// ---------------------------------------------------------------------------

/// Convert a canonical authority card key into the closed client-api key.
#[rustfmt::skip]
pub const fn normal_offer_card_key_from_authority(key: OfferCardKey) -> NormalOfferCardKey {
    match key.card_key() {
        CardKey::Skill(UpgradeSkillId::FireBolt) => NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
        CardKey::Skill(UpgradeSkillId::IceBolt) => NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        CardKey::Skill(UpgradeSkillId::ChargedBolt) => NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
        CardKey::Skill(UpgradeSkillId::FrozenArmor) => NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
        CardKey::Passive(PassiveId::Vitality) => NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
        CardKey::Passive(PassiveId::FasterCastRate) => NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate),
        CardKey::Passive(PassiveId::FasterRunWalk) => NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
        CardKey::Passive(PassiveId::ReplenishLife) => NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife),
        CardKey::Passive(PassiveId::Telekinesis) => NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis),
        CardKey::Passive(PassiveId::Warmth) => NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
    }
}

/// Convert a closed client-api card key back to the canonical authority key.
#[rustfmt::skip]
pub const fn authority_offer_card_key_from_presentation(key: NormalOfferCardKey) -> OfferCardKey {
    OfferCardKey::new(match key {
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt) => CardKey::Skill(UpgradeSkillId::FireBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt) => CardKey::Skill(UpgradeSkillId::IceBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt) => CardKey::Skill(UpgradeSkillId::ChargedBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor) => CardKey::Skill(UpgradeSkillId::FrozenArmor),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality) => CardKey::Passive(PassiveId::Vitality),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate) => CardKey::Passive(PassiveId::FasterCastRate),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk) => CardKey::Passive(PassiveId::FasterRunWalk),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife) => CardKey::Passive(PassiveId::ReplenishLife),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis) => CardKey::Passive(PassiveId::Telekinesis),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth) => CardKey::Passive(PassiveId::Warmth),
    })
}

/// Convert an opening skill into the closed presentation opener enum.
pub const fn normal_offer_opener_from_authority(opener: SimOpeningSkill) -> NormalOfferOpenerSkill {
    match opener {
        SimOpeningSkill::FireBolt => NormalOfferOpenerSkill::FireBolt,
        SimOpeningSkill::IceBolt => NormalOfferOpenerSkill::IceBolt,
        SimOpeningSkill::ChargedBolt => NormalOfferOpenerSkill::ChargedBolt,
    }
}

/// Convert a presentation opener enum back into the authoritative opening skill.
pub const fn opening_skill_from_presentation_opener(
    skill: NormalOfferOpenerSkill,
) -> SimOpeningSkill {
    match skill {
        NormalOfferOpenerSkill::FireBolt => SimOpeningSkill::FireBolt,
        NormalOfferOpenerSkill::IceBolt => SimOpeningSkill::IceBolt,
        NormalOfferOpenerSkill::ChargedBolt => SimOpeningSkill::ChargedBolt,
    }
}

const fn presentation_passive_key(passive: PassiveId) -> NormalOfferPassiveKey {
    match passive {
        PassiveId::Vitality => NormalOfferPassiveKey::Vitality,
        PassiveId::FasterCastRate => NormalOfferPassiveKey::FasterCastRate,
        PassiveId::FasterRunWalk => NormalOfferPassiveKey::FasterRunWalk,
        PassiveId::ReplenishLife => NormalOfferPassiveKey::ReplenishLife,
        PassiveId::Telekinesis => NormalOfferPassiveKey::Telekinesis,
        PassiveId::Warmth => NormalOfferPassiveKey::Warmth,
    }
}

const fn role_name(role: NormalOfferTextRole) -> &'static str {
    match role {
        NormalOfferTextRole::Title => "title",
        NormalOfferTextRole::Subtitle => "subtitle",
        NormalOfferTextRole::Brief => "brief",
        NormalOfferTextRole::Description => "description",
        NormalOfferTextRole::Detail => "detail",
    }
}

/// Localization metadata key for one source-backed role of a pinned catalog rule.
pub fn normal_offer_source_key(provenance: RuleProvenance, role: NormalOfferTextRole) -> String {
    format!("{}.{}", provenance.rule_id, role_name(role))
}

// ---------------------------------------------------------------------------
// Source text facts / bounded formatter (no gameplay reads or arithmetic)
// ---------------------------------------------------------------------------

/// Why a required literal text role cannot be produced. Never replaced by generated
/// copy, a fallback role, a guessed percentage or another locale.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferTextUnavailable {
    UnsupportedLocale,
    NoSourceLiteralForCardRankRole,
    NumericFactNotExactlyRepresentable,
}

impl fmt::Display for NormalOfferTextUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Result of resolving one required source text role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferSourceTextResolution {
    Literal(String),
    ExplicitUnavailable(NormalOfferTextUnavailable),
}

/// The four required source text roles of one card at one offered target rank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferSourceTextRoles {
    title: String,
    subtitle: String,
    brief: String,
    description: String,
}

impl NormalOfferSourceTextRoles {
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn subtitle(&self) -> &str {
        &self.subtitle
    }

    pub fn brief(&self) -> &str {
        &self.brief
    }

    pub fn description(&self) -> &str {
        &self.description
    }
}

/// One complete registry entry for a `(card key, offered rank)` pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferSourceTextEntry {
    key: NormalOfferCardKey,
    target_rank: u16,
    roles: NormalOfferSourceTextRoles,
    provenance: RuleProvenance,
    locale: &'static str,
}

impl NormalOfferSourceTextEntry {
    pub const fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub const fn target_rank(&self) -> u16 {
        self.target_rank
    }

    pub fn roles(&self) -> &NormalOfferSourceTextRoles {
        &self.roles
    }

    pub const fn provenance(&self) -> RuleProvenance {
        self.provenance
    }

    pub const fn locale(&self) -> &'static str {
        self.locale
    }
}

const fn card_title(key: NormalOfferCardKey) -> &'static str {
    match key {
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt) => "Fire Bolt",
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt) => "Ice Bolt",
        NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt) => "Charged Bolt",
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor) => "Frozen Armor",
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality) => "Vitality",
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate) => "Faster Cast Rate",
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk) => "Faster Run/Walk",
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife) => "Replenish Life",
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis) => "Telekinesis",
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth) => "Warmth",
    }
}

/// Find the canonical catalog card for a presentation key/rank pair across the
/// three opener pools. Every offered occurrence has identical effect/provenance data.
fn catalog_card_for_presentation_key(
    key: NormalOfferCardKey,
    target_rank: u16,
) -> Option<UpgradeCard> {
    let authority_key = authority_offer_card_key_from_presentation(key).card_key();
    let target = u8::try_from(target_rank).ok()?;
    for opener in OPENING_VARIANTS {
        if let Some(card) = level_two_pool(opener)
            .iter()
            .find(|card| card.key == authority_key && card.level == target)
        {
            return Some(*card);
        }
    }
    None
}

/// Bounded integer count + singular/plural noun, matching source `xl(e, t)`.
fn format_count_plural(count: u32, singular: &str) -> String {
    format!("{count} {singular}{}", if count == 1 { "" } else { "s" })
}

fn round_div_half_up(numerator: u128, denominator: u128) -> Option<u128> {
    if denominator == 0 {
        return None;
    }
    denominator
        .checked_add(numerator.checked_mul(2)?)
        .map(|sum| sum / (denominator * 2))
}

/// Format an exact rational as a bounded decimal string with at most `max_fraction`
/// digits, returning `None` if the value is not exactly representable at that bound.
fn format_exact_decimal(numerator: i64, denominator: i64, max_fraction: u8) -> Option<String> {
    if numerator < 0 || denominator <= 0 || max_fraction > 6 {
        return None;
    }
    let integer = numerator / denominator;
    let remainder = numerator % denominator;
    if remainder == 0 {
        return Some(integer.to_string());
    }
    let mut fraction = String::new();
    let base = denominator as i128;
    let mut rem = remainder as i128;
    for _ in 0..max_fraction {
        rem *= 10;
        let digit = rem / base;
        fraction.push(char::from_digit(u32::try_from(digit).ok()?, 10)?);
        rem %= base;
    }
    if rem != 0 {
        return None;
    }
    while fraction.ends_with('0') {
        fraction.pop();
    }
    if fraction.is_empty() {
        Some(integer.to_string())
    } else {
        Some(format!("{integer}.{fraction}"))
    }
}

/// Format a `30_000`-unit quantity as whole seconds only when exact (catalog
/// Frozen Armor duration at level 1 is `270_000 = 9 s`).
fn format_whole_seconds_from_units(units: i64) -> Option<String> {
    if units < 0 || units % 30_000 != 0 {
        return None;
    }
    Some((units / 30_000).to_string())
}

/// Source `toFixed(1)` display for the pinned Frozen Armor freeze quantity:
/// `43_200` units = `1.44 s`, displayed as `1.4`. The exact units remain in the
/// catalog fact; this helper is display formatting only, never authority math.
fn format_seconds_one_decimal_from_units(units: i64) -> Option<String> {
    if units < 0 {
        return None;
    }
    let tenths = round_div_half_up(u128::try_from(units).ok()?.checked_mul(10)?, 30_000)?;
    Some(format!("{}.{}", tenths / 10, tenths % 10))
}

/// Round `(denominator - numerator) / denominator * 100` with integer half-up
/// rounding for source display percentages (FCR `65/73`, Warmth `50/59`).
fn rounded_percent_increase(ratio: ExactRatio) -> Option<u32> {
    let denominator = u128::try_from(ratio.denominator()).ok()?;
    let numerator = u128::try_from(ratio.numerator()).ok()?;
    let increase = denominator.checked_sub(numerator)?;
    let percent = round_div_half_up(increase.checked_mul(100)?, denominator)?;
    u32::try_from(percent).ok()
}

/// Source `Math.round(ratio * 100)` for non-negative exact ratios (Frozen Armor miss).
fn rounded_percent_value(ratio: ExactRatio) -> Option<u32> {
    let denominator = u128::try_from(ratio.denominator()).ok()?;
    let numerator = u128::try_from(ratio.numerator()).ok()?;
    let percent = round_div_half_up(numerator.checked_mul(100)?, denominator)?;
    u32::try_from(percent).ok()
}

fn format_skill_description(
    key: NormalOfferCardKey,
    effect: &ProjectileSkillEffect,
) -> NormalOfferSourceTextResolution {
    let description = match key {
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt) => format!(
            "Fires {} at the nearest monsters for {} damage.",
            format_count_plural(effect.projectile_count, "bolt"),
            effect.damage_per_projectile
        ),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt) => format!(
            "Fires {} of ice that pierces {} and chills, for {} damage.",
            format_count_plural(effect.projectile_count, "bolt"),
            effect.pierce_count,
            effect.damage_per_projectile
        ),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt) => format!(
            "Fires {} of lightning for {} damage each.",
            format_count_plural(effect.projectile_count, "spark"),
            effect.damage_per_projectile
        ),
        _ => {
            return NormalOfferSourceTextResolution::ExplicitUnavailable(
                NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
            );
        }
    };
    NormalOfferSourceTextResolution::Literal(description)
}

fn format_frozen_armor_description(
    effect: &d2s_sim::normal_upgrades::FrozenArmorEffect,
) -> NormalOfferSourceTextResolution {
    let Some(duration) = format_whole_seconds_from_units(effect.duration_units) else {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NumericFactNotExactlyRepresentable,
        );
    };
    let Some(freeze) = format_seconds_one_decimal_from_units(effect.freeze_units) else {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NumericFactNotExactlyRepresentable,
        );
    };
    let Some(miss) = rounded_percent_value(effect.miss_chance) else {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NumericFactNotExactlyRepresentable,
        );
    };
    NormalOfferSourceTextResolution::Literal(format!(
        "For {duration}s, melee attackers freeze for {freeze}s, and {miss}% of blows and missiles miss you."
    ))
}

fn format_passive_description(
    key: NormalOfferCardKey,
    level: u16,
    effect: &PassiveEffect,
) -> NormalOfferSourceTextResolution {
    let unavailable = || {
        NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NumericFactNotExactlyRepresentable,
        )
    };
    match (key, effect) {
        (
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
            PassiveEffect::Vitality {
                life_per_level,
                life_percent_per_level,
            },
        ) => {
            let Some(life) = i64::from(level).checked_mul(*life_per_level) else {
                return unavailable();
            };
            let Some(percent) = i64::from(level).checked_mul(*life_percent_per_level) else {
                return unavailable();
            };
            NormalOfferSourceTextResolution::Literal(format!(
                "+{life} maximum life and +{percent}% maximum life"
            ))
        }
        (
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterCastRate),
            PassiveEffect::FasterCastRate {
                fcr_percent_per_level,
                cast_speed_ratio_level_one,
            },
        ) => {
            if level != 1 {
                return NormalOfferSourceTextResolution::ExplicitUnavailable(
                    NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
                );
            }
            let Some(fcr) = fcr_percent_per_level.checked_mul(i64::from(level)) else {
                return unavailable();
            };
            let Some(recharge) = rounded_percent_increase(*cast_speed_ratio_level_one) else {
                return unavailable();
            };
            let label = format!("+{fcr}% Faster Cast Rate");
            let suffix = if recharge > 0 {
                format!("skills recharge {recharge}% faster for you now")
            } else {
                "nothing for you now, at your cast rate cap".to_owned()
            };
            NormalOfferSourceTextResolution::Literal(format!("{label}: {suffix}"))
        }
        (
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
            PassiveEffect::FasterRunWalk {
                frw_percent_per_level,
                ..
            },
        ) => {
            let Some(frw) = frw_percent_per_level.checked_mul(i64::from(level)) else {
                return unavailable();
            };
            NormalOfferSourceTextResolution::Literal(format!("+{frw}% Faster Run/Walk"))
        }
        (
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::ReplenishLife),
            PassiveEffect::ReplenishLife {
                flat_life_per_second,
                max_life_share_per_second,
            },
        ) => {
            let Some(flat_num) = flat_life_per_second
                .numerator()
                .checked_mul(i64::from(level))
            else {
                return unavailable();
            };
            let Some(flat) = format_exact_decimal(flat_num, flat_life_per_second.denominator(), 3)
            else {
                return unavailable();
            };
            let Some(share_num) = max_life_share_per_second
                .numerator()
                .checked_mul(100)
                .and_then(|value| value.checked_mul(i64::from(level)))
            else {
                return unavailable();
            };
            let Some(share) =
                format_exact_decimal(share_num, max_life_share_per_second.denominator(), 3)
            else {
                return unavailable();
            };
            NormalOfferSourceTextResolution::Literal(format!(
                "Regenerate {flat} life and {share}% of maximum life per second"
            ))
        }
        (
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Telekinesis),
            PassiveEffect::Telekinesis {
                level_one_reach_ratio,
                ..
            },
        ) => {
            // Source `at(1)` displays `Pick things up from 22% farther away` from its
            // f64 `pow`; the catalog deliberately retains the ratio as an explicit
            // transcendental unsupported value rather than an exact percentage.
            if level != 1 {
                return NormalOfferSourceTextResolution::ExplicitUnavailable(
                    NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
                );
            }
            let ComputedRatio::UnsupportedExact(
                UnsupportedCardEffect::TelekinesisReachRequiresTranscendentalPower,
            ) = level_one_reach_ratio
            else {
                return NormalOfferSourceTextResolution::ExplicitUnavailable(
                    NormalOfferTextUnavailable::NumericFactNotExactlyRepresentable,
                );
            };
            NormalOfferSourceTextResolution::Literal(
                "Pick things up from 22% farther away".to_owned(),
            )
        }
        (
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
            PassiveEffect::Warmth {
                cast_speed_multiplier_level_one,
                ..
            },
        ) => {
            if level != 1 {
                return NormalOfferSourceTextResolution::ExplicitUnavailable(
                    NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
                );
            }
            let Some(recharge) = rounded_percent_increase(*cast_speed_multiplier_level_one) else {
                return unavailable();
            };
            NormalOfferSourceTextResolution::Literal(format!("Skills recharge {recharge}% faster"))
        }
        _ => NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
        ),
    }
}

fn bounded_counts_valid(held_skills: u8, held_passives: u8) -> bool {
    held_skills <= NORMAL_OFFER_SOURCE_SLOT_CAPACITY
        && held_passives <= NORMAL_OFFER_SOURCE_SLOT_CAPACITY
}

fn format_source_role(
    key: NormalOfferCardKey,
    card: &UpgradeCard,
    target_rank: u16,
    role: NormalOfferTextRole,
    locale: &str,
    held_skills: u8,
    held_passives: u8,
) -> NormalOfferSourceTextResolution {
    if locale != NORMAL_OFFER_SOURCE_LOCALE {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::UnsupportedLocale,
        );
    }
    if !bounded_counts_valid(held_skills, held_passives) {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
        );
    }
    if u16::from(card.level) != target_rank
        || normal_offer_card_key_from_authority(OfferCardKey::new(card.key)) != key
    {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
        );
    }
    match role {
        NormalOfferTextRole::Title => {
            NormalOfferSourceTextResolution::Literal(card_title(key).to_owned())
        }
        NormalOfferTextRole::Subtitle => match card.change {
            CardChange::Upgrade {
                from_level,
                to_level,
            } => {
                let max_note = if target_rank >= u16::from(card.max_level) {
                    " (max)"
                } else {
                    ""
                };
                NormalOfferSourceTextResolution::Literal(format!(
                    "Level {from_level} to {to_level}{max_note}"
                ))
            }
            CardChange::New => match key {
                NormalOfferCardKey::Skill(_) => {
                    let next = held_skills
                        .saturating_add(1)
                        .min(NORMAL_OFFER_SOURCE_SLOT_CAPACITY);
                    NormalOfferSourceTextResolution::Literal(format!(
                        "New skill {next}/{NORMAL_OFFER_SOURCE_SLOT_CAPACITY}"
                    ))
                }
                NormalOfferCardKey::Passive(_) => {
                    let next = held_passives
                        .saturating_add(1)
                        .min(NORMAL_OFFER_SOURCE_SLOT_CAPACITY);
                    NormalOfferSourceTextResolution::Literal(format!(
                        "New passive {next}/{NORMAL_OFFER_SOURCE_SLOT_CAPACITY}"
                    ))
                }
            },
        },
        NormalOfferTextRole::Brief => match (card.change, target_rank) {
            (CardChange::New, 1) => NormalOfferSourceTextResolution::Literal(match key {
                NormalOfferCardKey::Skill(_) => "New skill".to_owned(),
                NormalOfferCardKey::Passive(_) => "New passive".to_owned(),
            }),
            (CardChange::Upgrade { .. }, 2) => {
                NormalOfferSourceTextResolution::Literal("Level 2".to_owned())
            }
            _ => NormalOfferSourceTextResolution::ExplicitUnavailable(
                NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
            ),
        },
        NormalOfferTextRole::Description => match (&card.effect, key) {
            (CardEffect::ProjectileSkill(effect), _) => format_skill_description(key, effect),
            (
                CardEffect::FrozenArmor(effect),
                NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
            ) => format_frozen_armor_description(effect),
            (CardEffect::Passive(effect), NormalOfferCardKey::Passive(_)) => {
                format_passive_description(key, target_rank, effect)
            }
            _ => NormalOfferSourceTextResolution::ExplicitUnavailable(
                NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
            ),
        },
        NormalOfferTextRole::Detail => NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
        ),
    }
}

fn source_roles_for_card(
    key: NormalOfferCardKey,
    card: &UpgradeCard,
    target_rank: u16,
    locale: &str,
    held_skills: u8,
    held_passives: u8,
) -> Result<NormalOfferSourceTextRoles, (NormalOfferTextRole, NormalOfferTextUnavailable)> {
    let resolve = |role| match format_source_role(
        key,
        card,
        target_rank,
        role,
        locale,
        held_skills,
        held_passives,
    ) {
        NormalOfferSourceTextResolution::Literal(text) => Ok(text),
        NormalOfferSourceTextResolution::ExplicitUnavailable(reason) => Err((role, reason)),
    };
    Ok(NormalOfferSourceTextRoles {
        title: resolve(NormalOfferTextRole::Title)?,
        subtitle: resolve(NormalOfferTextRole::Subtitle)?,
        brief: resolve(NormalOfferTextRole::Brief)?,
        description: resolve(NormalOfferTextRole::Description)?,
    })
}

/// Resolve one required source text role for the pinned Normal level-2 context
/// (one held opening skill, zero held passives, six source slot capacity).
pub fn normal_offer_source_text(
    key: NormalOfferCardKey,
    target_rank: u16,
    role: NormalOfferTextRole,
    locale: &str,
) -> NormalOfferSourceTextResolution {
    if locale != NORMAL_OFFER_SOURCE_LOCALE {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::UnsupportedLocale,
        );
    }
    let Some(card) = catalog_card_for_presentation_key(key, target_rank) else {
        return NormalOfferSourceTextResolution::ExplicitUnavailable(
            NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole,
        );
    };
    format_source_role(
        key,
        &card,
        target_rank,
        role,
        locale,
        1,
        NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
    )
}

/// Resolve all four required roles for one card/rank with explicit held counts.
pub fn normal_offer_source_text_roles_with_counts(
    key: NormalOfferCardKey,
    target_rank: u16,
    locale: &str,
    held_skills: u8,
    held_passives: u8,
) -> Result<NormalOfferSourceTextRoles, NormalOfferTextUnavailable> {
    if locale != NORMAL_OFFER_SOURCE_LOCALE {
        return Err(NormalOfferTextUnavailable::UnsupportedLocale);
    }
    let Some(card) = catalog_card_for_presentation_key(key, target_rank) else {
        return Err(NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole);
    };
    source_roles_for_card(key, &card, target_rank, locale, held_skills, held_passives)
        .map_err(|(_, reason)| reason)
}

/// Resolve all four required roles using the bounded Normal level-2 initial context.
pub fn normal_offer_source_text_roles(
    key: NormalOfferCardKey,
    target_rank: u16,
    locale: &str,
) -> Result<NormalOfferSourceTextRoles, NormalOfferTextUnavailable> {
    normal_offer_source_text_roles_with_counts(
        key,
        target_rank,
        locale,
        1,
        NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
    )
}

/// Construct the complete registry of all thirteen `(card, offered rank)` source
/// text entries covering all ten pool cards for all three openers. Returns typed
/// unavailable if a mapped entry ever loses its literal text.
pub fn normal_offer_source_text_registry()
-> Result<Vec<NormalOfferSourceTextEntry>, NormalOfferTextUnavailable> {
    let mut entries = Vec::with_capacity(NORMAL_OFFER_SOURCE_TEXT_COVERAGE.len());
    for &(key, target_rank) in &NORMAL_OFFER_SOURCE_TEXT_COVERAGE {
        let card = catalog_card_for_presentation_key(key, target_rank)
            .ok_or(NormalOfferTextUnavailable::NoSourceLiteralForCardRankRole)?;
        let roles = source_roles_for_card(
            key,
            &card,
            target_rank,
            NORMAL_OFFER_SOURCE_LOCALE,
            1,
            NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
        )
        .map_err(|(_, reason)| reason)?;
        entries.push(NormalOfferSourceTextEntry {
            key,
            target_rank,
            roles,
            provenance: card.provenance,
            locale: NORMAL_OFFER_SOURCE_LOCALE,
        });
    }
    Ok(entries)
}

/// Bounded formatter for one exact source-backed card description from public
/// catalog data only (no `GameView`, authority state, clock, RNG or gameplay math).
pub fn normal_offer_source_description_from_catalog(
    card: &UpgradeCard,
    target_rank: u16,
    locale: &str,
) -> NormalOfferSourceTextResolution {
    let key = normal_offer_card_key_from_authority(OfferCardKey::new(card.key));
    format_source_role(
        key,
        card,
        target_rank,
        NormalOfferTextRole::Description,
        locale,
        1,
        NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
    )
}

// ---------------------------------------------------------------------------
// Authority facts
// ---------------------------------------------------------------------------

/// Explicit reason a normal offer is not present on the current authoritative view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalOfferNotPresentReason {
    Playing,
    Paused,
    OpeningFirstPickPreserved,
    LegacyUnsupportedNonOpeningLevelUp,
    HeroDead,
    WorldlessNoNormalOffer,
}

impl fmt::Display for NormalOfferNotPresentReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

/// One source-backed card in the immutable Normal level-2 offer plus its exact
/// public catalog record and authority application status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferCardFacts {
    authority_key: OfferCardKey,
    catalog: UpgradeCard,
    authority_application: OfferCardApplication,
    card: NormalOfferCard,
}

impl NormalOfferCardFacts {
    pub const fn authority_key(&self) -> OfferCardKey {
        self.authority_key
    }

    pub fn key(&self) -> NormalOfferCardKey {
        self.card.key()
    }

    pub const fn position(&self) -> NormalOfferPosition {
        self.card.position()
    }

    /// Exact public catalog card (level, change, required/max level, tree, element,
    /// weight, evolves, effect and per-card rule provenance).
    pub const fn catalog(&self) -> &UpgradeCard {
        &self.catalog
    }

    pub const fn authority_application(&self) -> OfferCardApplication {
        self.authority_application
    }

    pub const fn application(&self) -> NormalOfferApplication {
        self.card.application()
    }

    pub const fn support(&self) -> NormalOfferCardSupport {
        self.card.support()
    }

    pub const fn selectable(&self) -> bool {
        self.card.selectable()
    }

    pub const fn ranks(&self) -> NormalOfferRankTransition {
        self.card.ranks()
    }

    pub const fn current_rank(&self) -> u16 {
        self.card.ranks().current()
    }

    pub const fn target_rank(&self) -> u16 {
        self.card.ranks().target()
    }

    /// Target rank from the checked transition (never from display text).
    pub const fn max_rank(&self) -> u16 {
        self.card.ranks().max()
    }

    /// Maximum rank from the public `normal_upgrades` catalog record.
    pub const fn max_rank_from_catalog(&self) -> u16 {
        self.catalog.max_level as u16
    }

    pub const fn visual(&self) -> NormalOfferCardVisual {
        self.card.visual()
    }

    pub const fn content(&self) -> &NormalOfferCardContent {
        self.card.content()
    }

    pub const fn provenance(&self) -> RuleProvenance {
        self.catalog.provenance
    }

    pub const fn effect(&self) -> CardEffect {
        self.catalog.effect
    }

    /// Typed numeric catalog fact backing the source text and gameplay authority.
    /// Source text never replaces this fact and this fact never implements an
    /// unsupported gameplay effect.
    pub const fn numeric_effect(&self) -> CardEffect {
        self.effect()
    }

    pub const fn dto_card(&self) -> &NormalOfferCard {
        &self.card
    }
}

/// Complete immutable authority/catalog/source facts captured from one `GameView`
/// borrow. Constructed only through [`capture_normal_offer_authority`] or the pure
/// per-card mapping helper; fields are private so callers cannot mix ranks, keys or
/// text across cards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferAuthorityFacts {
    session_id: d2s_sim::SessionId,
    generation_id: d2s_sim::GenerationId,
    authority_tick: SimTick,
    ui_revision: UiRevision,
    offer_epoch: OfferEpoch,
    creation: OfferCreationKind,
    opened_tick: SimTick,
    opener: SimOpeningSkill,
    held_rank: SkillRank,
    cards: Vec<NormalOfferCardFacts>,
    controls: NormalOfferControls,
    skip_remaining: u8,
    status: NormalCombatStatus,
    reference_pin: d2s_sim::normal_upgrades::ReferencePin,
}

impl NormalOfferAuthorityFacts {
    pub const fn session_id(&self) -> d2s_sim::SessionId {
        self.session_id
    }

    pub const fn generation_id(&self) -> d2s_sim::GenerationId {
        self.generation_id
    }

    /// Authoritative controller tick at capture time (same-view).
    pub const fn authority_tick(&self) -> SimTick {
        self.authority_tick
    }

    pub const fn ui_revision(&self) -> UiRevision {
        self.ui_revision
    }

    pub const fn offer_epoch(&self) -> OfferEpoch {
        self.offer_epoch
    }

    pub const fn creation(&self) -> OfferCreationKind {
        self.creation
    }

    pub const fn opened_tick(&self) -> SimTick {
        self.opened_tick
    }

    pub const fn opener(&self) -> SimOpeningSkill {
        self.opener
    }

    pub const fn opener_skill(&self) -> NormalOfferOpenerSkill {
        normal_offer_opener_from_authority(self.opener)
    }

    /// Held bounded rank verified from `SkillCastState::rank_of_skill`.
    pub const fn held_rank(&self) -> SkillRank {
        self.held_rank
    }

    pub fn cards(&self) -> &[NormalOfferCardFacts] {
        &self.cards
    }

    pub fn card(&self, index: u8) -> Option<&NormalOfferCardFacts> {
        self.cards.get(usize::from(index))
    }

    pub const fn controls(&self) -> NormalOfferControls {
        self.controls
    }

    pub const fn skip_remaining(&self) -> u8 {
        self.skip_remaining
    }

    pub const fn skill_slots(&self) -> NormalOfferSlotOccupancy {
        self.controls.skill_slots()
    }

    pub const fn passive_slots(&self) -> NormalOfferSlotOccupancy {
        self.controls.passive_slots()
    }

    /// Same-view validated bounded combat status captured in the same borrow.
    pub const fn status(&self) -> &NormalCombatStatus {
        &self.status
    }

    pub const fn reference_pin(&self) -> d2s_sim::normal_upgrades::ReferencePin {
        self.reference_pin
    }

    pub fn catalog_provenance(&self) -> Vec<RuleProvenance> {
        self.cards
            .iter()
            .map(NormalOfferCardFacts::provenance)
            .collect()
    }
}

/// Outcome of capturing presentation facts for the current authoritative view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferAuthorityCapture {
    NormalOffer(Box<NormalOfferAuthorityFacts>),
    NotNormalOffer(NormalOfferNotPresentReason),
}

/// Why mapping/guard operations failed. Existing authority and status errors are
/// preserved wrapped (never collapsed to strings or downgraded defaults).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferPresentationError {
    WrongMode {
        found: GameModeKind,
    },
    MissingNormalState,
    InvalidNormalState {
        reason: &'static str,
    },
    NoActiveBoundedWorld,
    Status(NormalStatusError),
    InvalidOfferHand(NormalOfferError),
    InvalidOfferRuntime(NormalOfferError),
    InvalidCardApplication(NormalOfferError),
    MissingOfferHand,
    MissingOfferRuntime,
    MissingOfferOpener,
    OpenerMismatch {
        hand_opener: SimOpeningSkill,
        world_opener: SimOpeningSkill,
    },
    OpenedAfterAuthorityTick {
        opened_tick: u64,
        authority_tick: u64,
    },
    KnownSkillCountNotBounded {
        count: usize,
    },
    HeldSkillRankNotBounded {
        skill: SimOpeningSkill,
        rank: Option<SkillRank>,
    },
    CatalogCardMissing {
        opener: SimOpeningSkill,
        card_key: OfferCardKey,
    },
    CatalogRankIncoherent {
        card_key: OfferCardKey,
        detail: &'static str,
    },
    HeldSkillNotAtLevelOneOfferUnsupported {
        skill: SimOpeningSkill,
        rank: u8,
        card_key: OfferCardKey,
    },
    UnsupportedCardEffectNotRepresentable {
        card_key: OfferCardKey,
        effect: UnsupportedCardEffect,
    },
    RequiredTextUnavailable {
        card_key: NormalOfferCardKey,
        target_rank: u16,
        role: NormalOfferTextRole,
        reason: NormalOfferTextUnavailable,
    },
    InvalidLocalizedText {
        card_key: NormalOfferCardKey,
        role: NormalOfferTextRole,
        error: NormalOfferDtoError,
    },
    InvalidCardText(NormalOfferDtoError),
    InvalidCard(NormalOfferDtoError),
    InvalidControls(NormalOfferDtoError),
    InvalidEpoch(NormalOfferDtoError),
    InvalidIdentity(NormalOfferDtoError),
    InvalidFrame(NormalOfferDtoError),
    IdentityViewMismatch {
        field: &'static str,
    },
    FrameFactsMismatch {
        field: &'static str,
    },
    PublishedFrameSnapshotMismatch {
        expected: SnapshotId,
        found: SnapshotId,
    },
    PublishedFrameTickMismatch {
        expected: Tick,
        found: Tick,
    },
    PublishedFrameTickDurationUnsupported {
        numerator: u32,
        denominator: u32,
    },
    PublishedFrameMissingUi,
    PublishedFrameUiSchema(UiSchemaError),
    /// Complete embedded Normal offer UI failed full frame/UI v6 validation
    /// (checked DTO invariants or identity UI-revision agreement). Boxed to keep
    /// the error payload compact.
    PublishedFrameInvalidUi(Box<ProtocolError>),
    PublishedFrameUiRevisionMismatch {
        expected: u64,
        found: u64,
    },
    SealedFrameUiEmptyOpeningOnly {
        revision: u64,
    },
    SealedFrameUiOpeningCards {
        revision: u64,
        offers: usize,
    },
    /// The sealed frame's UI is a valid non-offer screen (HUD, pause, death,
    /// none, main menu) that is not a NormalOffer carrier; it is never accepted
    /// as a normal offer frame.
    SealedFrameUiProtocolUnsupported {
        screen: &'static str,
        revision: u64,
    },
    /// The sealed frame does carry a `UiScreen::NormalOffer`, but its embedded
    /// offer frame is not exactly equal to the same-publication checked mapping
    /// (tampered, rebound or otherwise mismatched identity/hand/content).
    SealedFrameUiOfferNotExact {
        revision: u64,
    },
}

impl fmt::Display for NormalOfferPresentationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for NormalOfferPresentationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Status(error) => Some(error),
            Self::InvalidOfferHand(error)
            | Self::InvalidOfferRuntime(error)
            | Self::InvalidCardApplication(error) => Some(error),
            Self::InvalidLocalizedText { error, .. } => Some(error),
            Self::InvalidCardText(error)
            | Self::InvalidCard(error)
            | Self::InvalidControls(error)
            | Self::InvalidEpoch(error)
            | Self::InvalidIdentity(error)
            | Self::InvalidFrame(error) => Some(error),
            Self::PublishedFrameUiSchema(error) => Some(error),
            Self::PublishedFrameInvalidUi(error) => Some(error),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// DTO mapping
// ---------------------------------------------------------------------------

fn map_unsupported_effect(
    effect: UnsupportedCardEffect,
) -> Result<NormalOfferUnsupportedEffect, NormalOfferPresentationError> {
    match effect {
        UnsupportedCardEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented => Ok(
            NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
        ),
        UnsupportedCardEffect::PassiveEffectApplicationNotImplemented { passive } => Ok(
            NormalOfferUnsupportedEffect::PassiveEffectApplicationNotImplemented {
                passive: presentation_passive_key(passive),
            },
        ),
        UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits => {
            Ok(NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits)
        }
        UnsupportedCardEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled => {
            Ok(NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled)
        }
        UnsupportedCardEffect::TelekinesisReachRequiresTranscendentalPower => Err(
            NormalOfferPresentationError::UnsupportedCardEffectNotRepresentable {
                card_key: OfferCardKey::new(CardKey::Passive(PassiveId::Telekinesis)),
                effect,
            },
        ),
    }
}

fn map_application(
    opener: SimOpeningSkill,
    authority_application: OfferCardApplication,
    target_rank: u16,
) -> Result<(NormalOfferApplication, NormalOfferCardSupport), NormalOfferPresentationError> {
    match authority_application {
        OfferCardApplication::SupportedHeldSkillLevelTwo {
            opener: app_opener,
            skill,
            from_rank,
            to_rank,
        } => {
            if app_opener != opener || skill != d2s_sim::normal_offers::opening_skill_kind(opener) {
                return Err(NormalOfferPresentationError::CatalogRankIncoherent {
                    card_key: OfferCardKey::new(held_upgrade_key(opener)),
                    detail: "supported application opener/skill disagrees with held opener",
                });
            }
            if u16::from(from_rank.get()) != 1 || u16::from(to_rank.get()) != target_rank {
                return Err(NormalOfferPresentationError::CatalogRankIncoherent {
                    card_key: OfferCardKey::new(held_upgrade_key(opener)),
                    detail: "supported application ranks disagree with catalog target",
                });
            }
            Ok((
                NormalOfferApplication::SupportedHeldSkillLevelTwo {
                    skill: normal_offer_opener_from_authority(app_opener),
                },
                NormalOfferCardSupport::Selectable,
            ))
        }
        OfferCardApplication::Unsupported(reason) => {
            let unsupported = match reason {
                OfferCardUnsupported::Catalog(effect) => {
                    NormalOfferCardUnsupported::Catalog(map_unsupported_effect(effect)?)
                }
                OfferCardUnsupported::HeldSkillNotAtLevelOne { skill, rank } => {
                    return Err(
                        NormalOfferPresentationError::HeldSkillNotAtLevelOneOfferUnsupported {
                            skill,
                            rank,
                            card_key: OfferCardKey::new(held_upgrade_key(skill)),
                        },
                    );
                }
            };
            Ok((
                NormalOfferApplication::Unsupported(unsupported),
                NormalOfferCardSupport::Unsupported(unsupported),
            ))
        }
    }
}

fn map_card_facts(
    opener: SimOpeningSkill,
    position: NormalOfferPosition,
    card_key: OfferCardKey,
    catalog: UpgradeCard,
    authority_application: OfferCardApplication,
    held_skills: u8,
    held_passives: u8,
) -> Result<NormalOfferCardFacts, NormalOfferPresentationError> {
    let dto_key = normal_offer_card_key_from_authority(card_key);
    let held_key = card_key.card_key() == held_upgrade_key(opener);
    let max_rank = u16::from(catalog.max_level);
    let (current_rank, target_rank) = match authority_application {
        OfferCardApplication::SupportedHeldSkillLevelTwo {
            from_rank, to_rank, ..
        } => {
            if !held_key {
                return Err(NormalOfferPresentationError::CatalogRankIncoherent {
                    card_key,
                    detail: "supported held upgrade must be the held opener card",
                });
            }
            match catalog.change {
                CardChange::Upgrade {
                    from_level,
                    to_level,
                } if from_level == from_rank.get() && to_level == to_rank.get() => {
                    (u16::from(from_rank.get()), u16::from(to_rank.get()))
                }
                _ => {
                    return Err(NormalOfferPresentationError::CatalogRankIncoherent {
                        card_key,
                        detail: "supported application ranks disagree with catalog change",
                    });
                }
            }
        }
        OfferCardApplication::Unsupported(OfferCardUnsupported::Catalog(_)) => {
            if held_key {
                match catalog.change {
                    CardChange::Upgrade {
                        from_level: 1,
                        to_level: 2,
                    } if catalog.level == 2 => (1, 2),
                    _ => {
                        return Err(NormalOfferPresentationError::CatalogRankIncoherent {
                            card_key,
                            detail: "held catalog card must be a level-2 upgrade",
                        });
                    }
                }
            } else {
                match catalog.change {
                    CardChange::New if catalog.level == 1 => (0, 1),
                    _ => {
                        return Err(NormalOfferPresentationError::CatalogRankIncoherent {
                            card_key,
                            detail: "non-held level-2 pool card must be a new level-1 card",
                        });
                    }
                }
            }
        }
        OfferCardApplication::Unsupported(OfferCardUnsupported::HeldSkillNotAtLevelOne {
            skill,
            rank,
        }) => {
            return Err(
                NormalOfferPresentationError::HeldSkillNotAtLevelOneOfferUnsupported {
                    skill,
                    rank,
                    card_key,
                },
            );
        }
    };
    if u16::from(catalog.level) != target_rank {
        return Err(NormalOfferPresentationError::CatalogRankIncoherent {
            card_key,
            detail: "catalog level disagrees with presented target rank",
        });
    }
    let ranks = NormalOfferRankTransition::new(current_rank, target_rank, max_rank)
        .map_err(NormalOfferPresentationError::InvalidCard)?;
    let (application, support) = map_application(opener, authority_application, target_rank)?;
    let roles = source_roles_for_card(
        dto_key,
        &catalog,
        target_rank,
        NORMAL_OFFER_SOURCE_LOCALE,
        held_skills,
        held_passives,
    )
    .map_err(
        |(role, reason)| NormalOfferPresentationError::RequiredTextUnavailable {
            card_key: dto_key,
            target_rank,
            role,
            reason,
        },
    )?;
    let build_text = |role: NormalOfferTextRole, text: &str| {
        NormalOfferLocalizedText::new(
            dto_key,
            role,
            target_rank,
            NORMAL_OFFER_SOURCE_LOCALE,
            normal_offer_source_key(catalog.provenance, role),
            text,
        )
        .map_err(|error| NormalOfferPresentationError::InvalidLocalizedText {
            card_key: dto_key,
            role,
            error,
        })
    };
    let title = build_text(NormalOfferTextRole::Title, roles.title())?;
    let subtitle = build_text(NormalOfferTextRole::Subtitle, roles.subtitle())?;
    let brief = build_text(NormalOfferTextRole::Brief, roles.brief())?;
    let description = build_text(NormalOfferTextRole::Description, roles.description())?;
    let card_text = NormalOfferCardText::new(
        dto_key,
        target_rank,
        title,
        subtitle,
        brief,
        description,
        NormalOfferCardDetail::NotProvided,
    )
    .map_err(NormalOfferPresentationError::InvalidCardText)?;
    let rarity = match dto_key.kind() {
        d2s_client_api::normal_offer::NormalOfferCardKind::Skill => NormalOfferRarity::Magic,
        d2s_client_api::normal_offer::NormalOfferCardKind::Passive => NormalOfferRarity::Rare,
    };
    let visual =
        NormalOfferCardVisual::new(dto_key.visual_key(), NormalOfferFrameStyle::Base, rarity);
    let card = NormalOfferCard::new(
        position,
        dto_key,
        ranks,
        application,
        support,
        visual,
        NormalOfferCardContent::SourceBacked(Box::new(card_text)),
    )
    .map_err(NormalOfferPresentationError::InvalidCard)?;
    if card.ranks().max() != max_rank {
        return Err(NormalOfferPresentationError::CatalogRankIncoherent {
            card_key,
            detail: "checked card max rank disagrees with catalog",
        });
    }
    Ok(NormalOfferCardFacts {
        authority_key: card_key,
        catalog,
        authority_application,
        card,
    })
}

/// Pure per-card mapping from a public catalog entry and the authoritative held
/// rank/application facts. Used by tests and future host presentation to map every
/// pool card (including all unsupported cards) without inventing a hand or view.
pub fn normal_offer_card_facts_for_pool_card(
    opener: SimOpeningSkill,
    position: NormalOfferPosition,
    card_key: OfferCardKey,
    held_rank: Option<SkillRank>,
) -> Result<NormalOfferCardFacts, NormalOfferPresentationError> {
    let catalog = level_two_pool(opener)
        .iter()
        .find(|card| card.key == card_key.card_key())
        .copied()
        .ok_or(NormalOfferPresentationError::CatalogCardMissing { opener, card_key })?;
    if card_key.card_key() == d2s_sim::normal_upgrades::held_upgrade_key(opener)
        && held_rank != Some(SkillRank::LEVEL_ONE)
    {
        return Err(
            NormalOfferPresentationError::HeldSkillNotAtLevelOneOfferUnsupported {
                skill: opener,
                rank: held_rank.map_or(0, |rank| rank.get()),
                card_key,
            },
        );
    }
    let application = card_application(opener, card_key, held_rank)
        .map_err(NormalOfferPresentationError::InvalidCardApplication)?;
    map_card_facts(
        opener,
        position,
        card_key,
        catalog,
        application,
        1,
        NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
    )
}

/// Capture all immutable normalized offer facts from one read-only `GameView`.
/// Returns typed not-normal reasons for Playing/Paused/opening/legacy/world-less/
/// dead states; a `NormalLevelUp` state with incoherent/missing hand, runtime,
/// opener, application or text fails typed rather than defaulting.
pub fn capture_normal_offer_authority(
    view: &GameView<'_>,
) -> Result<NormalOfferAuthorityCapture, NormalOfferPresentationError> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalOfferPresentationError::WrongMode { found: view.mode() });
    }
    let normal = view
        .normal()
        .ok_or(NormalOfferPresentationError::MissingNormalState)?;
    normal
        .validate()
        .map_err(|reason| NormalOfferPresentationError::InvalidNormalState { reason })?;
    let world = view.normal_world();
    if world.is_some_and(|world| !world.hero_health().is_alive()) {
        return Ok(NormalOfferAuthorityCapture::NotNormalOffer(
            NormalOfferNotPresentReason::HeroDead,
        ));
    }
    let state = view.state();
    let PlayState::LevelUp(level) = state else {
        let reason = match (state, world.is_some()) {
            (PlayState::Playing, false) => NormalOfferNotPresentReason::WorldlessNoNormalOffer,
            (PlayState::Playing, true) => NormalOfferNotPresentReason::Playing,
            (PlayState::Paused, _) => NormalOfferNotPresentReason::Paused,
            _ => NormalOfferNotPresentReason::Playing,
        };
        return Ok(NormalOfferAuthorityCapture::NotNormalOffer(reason));
    };
    match level.offer {
        LevelUpOffer::OpeningFirstPick => {
            return Ok(NormalOfferAuthorityCapture::NotNormalOffer(
                NormalOfferNotPresentReason::OpeningFirstPickPreserved,
            ));
        }
        LevelUpOffer::UnsupportedNonOpeningLevelUp => {
            return Ok(NormalOfferAuthorityCapture::NotNormalOffer(
                NormalOfferNotPresentReason::LegacyUnsupportedNonOpeningLevelUp,
            ));
        }
        LevelUpOffer::NormalLevelUp => {}
    }
    level
        .validate_hand_contract()
        .map_err(NormalOfferPresentationError::InvalidOfferHand)?;
    let hand = level
        .hand
        .as_ref()
        .ok_or(NormalOfferPresentationError::MissingOfferHand)?;
    if hand.creation != OfferCreationKind::NormalLevelUp {
        return Err(NormalOfferPresentationError::InvalidOfferHand(
            NormalOfferError::CreationMismatch {
                expected: OfferCreationKind::NormalLevelUp,
                found: hand.creation,
            },
        ));
    }
    let opener = hand
        .opener
        .ok_or(NormalOfferPresentationError::MissingOfferOpener)?;
    let world = world.ok_or(NormalOfferPresentationError::NoActiveBoundedWorld)?;
    let world_opener = world
        .held_level_two_offer_opener()
        .map_err(NormalOfferPresentationError::InvalidOfferHand)?;
    if opener != world_opener {
        return Err(NormalOfferPresentationError::OpenerMismatch {
            hand_opener: opener,
            world_opener,
        });
    }
    let runtime = view
        .normal_offer_runtime()
        .ok_or(NormalOfferPresentationError::MissingOfferRuntime)?;
    runtime
        .validate()
        .map_err(NormalOfferPresentationError::InvalidOfferRuntime)?;
    runtime
        .validate_open_hand(hand)
        .map_err(NormalOfferPresentationError::InvalidOfferRuntime)?;
    if hand.opened_tick.get() > view.tick().get() {
        return Err(NormalOfferPresentationError::OpenedAfterAuthorityTick {
            opened_tick: hand.opened_tick.get(),
            authority_tick: view.tick().get(),
        });
    }
    let mut known = Vec::new();
    for kind in SkillKind::ALL {
        if world.skills().is_known(kind) {
            known.push(kind);
        }
    }
    if known.len() != 1 {
        return Err(NormalOfferPresentationError::KnownSkillCountNotBounded { count: known.len() });
    }
    let held_kind = known[0];
    let held_skill_kind = match opener {
        SimOpeningSkill::FireBolt => SkillKind::FireBolt,
        SimOpeningSkill::IceBolt => SkillKind::IceBolt,
        SimOpeningSkill::ChargedBolt => SkillKind::ChargedBolt,
    };
    let held_rank = world.skills().rank_of_skill(held_kind).ok_or(
        NormalOfferPresentationError::HeldSkillRankNotBounded {
            skill: opener,
            rank: None,
        },
    )?;
    if held_kind != held_skill_kind || held_rank != SkillRank::LEVEL_ONE {
        return Err(NormalOfferPresentationError::HeldSkillRankNotBounded {
            skill: opener,
            rank: Some(held_rank),
        });
    }
    let held_skills = u8::try_from(known.len()).map_err(|_| {
        NormalOfferPresentationError::KnownSkillCountNotBounded { count: known.len() }
    })?;
    let skill_slots = NormalOfferSlotOccupancy::new(
        d2s_client_api::normal_offer::NormalOfferCardKind::Skill,
        held_skills,
        NORMAL_OFFER_SOURCE_SLOT_CAPACITY,
    )
    .map_err(NormalOfferPresentationError::InvalidControls)?;
    let passive_slots = NormalOfferSlotOccupancy::new(
        d2s_client_api::normal_offer::NormalOfferCardKind::Passive,
        NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
        NORMAL_OFFER_SOURCE_SLOT_CAPACITY,
    )
    .map_err(NormalOfferPresentationError::InvalidControls)?;
    let controls = NormalOfferControls::new(runtime.skip_remaining, skill_slots, passive_slots)
        .map_err(NormalOfferPresentationError::InvalidControls)?;
    let pool = level_two_pool(opener);
    let mut cards = Vec::with_capacity(hand.len());
    for index in 0..hand.len() {
        let index_u8 = u8::try_from(index).map_err(|_| {
            NormalOfferPresentationError::InvalidOfferHand(
                NormalOfferError::HandCardCountMismatch {
                    expected: hand.len(),
                    found: hand.len(),
                },
            )
        })?;
        let position = NormalOfferPosition::try_new(index_u8)
            .map_err(NormalOfferPresentationError::InvalidCard)?;
        let card_key = hand.offered_card_keys[index];
        let catalog = pool
            .iter()
            .find(|card| card.key == card_key.card_key())
            .copied()
            .ok_or(NormalOfferPresentationError::CatalogCardMissing { opener, card_key })?;
        let authority_application = view
            .normal_offer_card_application(index_u8)
            .map_err(NormalOfferPresentationError::InvalidCardApplication)?;
        cards.push(map_card_facts(
            opener,
            position,
            card_key,
            catalog,
            authority_application,
            held_skills,
            NORMAL_OFFER_BOUNDED_PASSIVE_COUNT,
        )?);
    }
    let status =
        NormalCombatStatus::from_view(view).map_err(NormalOfferPresentationError::Status)?;
    Ok(NormalOfferAuthorityCapture::NormalOffer(Box::new(
        NormalOfferAuthorityFacts {
            session_id: view.session_id(),
            generation_id: view.generation_id(),
            authority_tick: view.tick(),
            ui_revision: view.ui_revision(),
            offer_epoch: hand.offer_epoch,
            creation: hand.creation,
            opened_tick: hand.opened_tick,
            opener,
            held_rank,
            cards,
            controls,
            skip_remaining: runtime.skip_remaining,
            status,
            reference_pin: REFERENCE_PIN,
        },
    )))
}

/// Construct the checked client-api frame from same-view facts and an identity
/// that matches the facts' session/generation/tick/UI revision exactly. No
/// generation remapping and no defaulted identity fields.
pub fn normal_offer_frame(
    identity: NormalOfferIdentity,
    facts: &NormalOfferAuthorityFacts,
) -> Result<NormalOfferFrame, NormalOfferPresentationError> {
    if identity.session().get() != facts.session_id.get() {
        return Err(NormalOfferPresentationError::IdentityViewMismatch { field: "session" });
    }
    if identity.generation().get() != facts.generation_id.get() {
        return Err(NormalOfferPresentationError::IdentityViewMismatch {
            field: "generation",
        });
    }
    if identity.tick().get() != facts.authority_tick.get() {
        return Err(NormalOfferPresentationError::IdentityViewMismatch { field: "tick" });
    }
    if identity.ui_revision() != facts.ui_revision.get() {
        return Err(NormalOfferPresentationError::IdentityViewMismatch {
            field: "ui_revision",
        });
    }
    if identity.tick().get() < facts.opened_tick.get() {
        return Err(NormalOfferPresentationError::OpenedAfterAuthorityTick {
            opened_tick: facts.opened_tick.get(),
            authority_tick: identity.tick().get(),
        });
    }
    if facts.cards.len() != 3 {
        return Err(NormalOfferPresentationError::InvalidFrame(
            NormalOfferDtoError::InvalidHandCount {
                found: facts.cards.len(),
            },
        ));
    }
    let epoch = NormalOfferEpoch::try_new(facts.offer_epoch.get())
        .map_err(NormalOfferPresentationError::InvalidEpoch)?;
    let opened_tick = Tick::new(facts.opened_tick.get());
    let opener = facts.opener_skill();
    let cards = facts.cards.iter().map(|card| card.card.clone()).collect();
    NormalOfferFrame::new(identity, epoch, opened_tick, opener, cards, facts.controls)
        .map_err(NormalOfferPresentationError::InvalidFrame)
}

/// Checked authority-to-presentation result wrapping both the checked offer frame
/// and the immutable same-view facts (including catalog provenance and status).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferPresentation {
    frame: NormalOfferFrame,
    facts: NormalOfferAuthorityFacts,
}

impl NormalOfferPresentation {
    pub const fn frame(&self) -> &NormalOfferFrame {
        &self.frame
    }

    pub const fn facts(&self) -> &NormalOfferAuthorityFacts {
        &self.facts
    }

    pub fn into_parts(self) -> (NormalOfferFrame, NormalOfferAuthorityFacts) {
        (self.frame, self.facts)
    }

    pub fn validate_pick_intent(
        &self,
        intent: &NormalOfferSelectionIntent,
        view: &GameView<'_>,
    ) -> Result<NormalOfferPickRequest, NormalOfferSelectionRejection> {
        validate_normal_offer_selection_intent(self, intent, view)
    }

    pub fn validate_skip_intent(
        &self,
        intent: &NormalOfferSkipIntent,
        view: &GameView<'_>,
    ) -> Result<NormalOfferSkipRequest, NormalOfferSelectionRejection> {
        validate_normal_offer_skip_intent(self, intent, view)
    }
}

/// Outcome of mapping presentation for a supplied checked identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferPresentationOutcome {
    Presentation(Box<NormalOfferPresentation>),
    NotNormalOffer(NormalOfferNotPresentReason),
}

/// Capture facts from `view` and construct the checked frame for `identity`.
pub fn map_normal_offer_presentation(
    identity: NormalOfferIdentity,
    view: &GameView<'_>,
) -> Result<NormalOfferPresentationOutcome, NormalOfferPresentationError> {
    match capture_normal_offer_authority(view)? {
        NormalOfferAuthorityCapture::NotNormalOffer(reason) => {
            Ok(NormalOfferPresentationOutcome::NotNormalOffer(reason))
        }
        NormalOfferAuthorityCapture::NormalOffer(facts) => {
            let frame = normal_offer_frame(identity, &facts)?;
            Ok(NormalOfferPresentationOutcome::Presentation(Box::new(
                NormalOfferPresentation {
                    frame,
                    facts: *facts,
                },
            )))
        }
    }
}

fn verify_frame_matches_facts(
    frame: &NormalOfferFrame,
    facts: &NormalOfferAuthorityFacts,
) -> Result<(), NormalOfferPresentationError> {
    let identity = frame.identity();
    if identity.session().get() != facts.session_id.get() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "session" });
    }
    if identity.generation().get() != facts.generation_id.get() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch {
            field: "generation",
        });
    }
    if identity.tick().get() != facts.authority_tick.get() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "tick" });
    }
    if identity.ui_revision() != facts.ui_revision.get() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch {
            field: "ui_revision",
        });
    }
    if frame.epoch().get() != facts.offer_epoch.get() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "epoch" });
    }
    if frame.creation() != NormalOfferCreationKind::NormalLevelUp
        || facts.creation != OfferCreationKind::NormalLevelUp
    {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "creation" });
    }
    if frame.opened_tick().get() != facts.opened_tick.get() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch {
            field: "opened_tick",
        });
    }
    if frame.opener() != facts.opener_skill() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "opener" });
    }
    if frame.controls() != facts.controls {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "controls" });
    }
    if frame.offers().len() != facts.cards.len() {
        return Err(NormalOfferPresentationError::FrameFactsMismatch { field: "cards" });
    }
    for (index, (frame_card, facts_card)) in
        frame.offers().iter().zip(facts.cards.iter()).enumerate()
    {
        if frame_card.position() != facts_card.position()
            || frame_card.key() != facts_card.key()
            || frame_card.ranks() != facts_card.ranks()
            || frame_card.application() != facts_card.application()
            || frame_card.support() != facts_card.support()
            || frame_card.visual() != facts_card.visual()
            || frame_card.content() != facts_card.content()
        {
            return Err(NormalOfferPresentationError::FrameFactsMismatch {
                field: match index {
                    0 => "card_0",
                    1 => "card_1",
                    _ => "card_2",
                },
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Read-only selection and skip guards
// ---------------------------------------------------------------------------

/// Checked host pick request derived from a validated presentation intent and the
/// current authority view. It only exposes the existing canonical host action
/// [`NormalCommandAction::PickNormalLevelUpCard`]; it never constructs a
/// `ClientCommand` directly or mutates authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOfferPickRequest {
    expected_offer_epoch: OfferEpoch,
    index: u8,
    expected_card_key: OfferCardKey,
    expected_ui_revision: UiRevision,
}

impl NormalOfferPickRequest {
    pub const fn expected_offer_epoch(&self) -> OfferEpoch {
        self.expected_offer_epoch
    }

    pub const fn index(&self) -> u8 {
        self.index
    }

    pub const fn expected_card_key(&self) -> OfferCardKey {
        self.expected_card_key
    }

    pub const fn expected_ui_revision(&self) -> UiRevision {
        self.expected_ui_revision
    }

    /// Existing host canonical action; callers enqueue it in a
    /// [`NormalCommandInput::with_ui_revision`] and the existing
    /// `NormalLiveInputReceiver` revalidates and admits the canonical `PickCard`.
    pub const fn command_action(&self) -> NormalCommandAction {
        NormalCommandAction::PickNormalLevelUpCard {
            expected_offer_epoch: self.expected_offer_epoch,
            index: self.index,
            expected_card_key: self.expected_card_key,
        }
    }

    pub const fn to_command_input(&self, command_id: CommandId) -> NormalCommandInput {
        NormalCommandInput::with_ui_revision(
            command_id,
            self.expected_ui_revision,
            self.command_action(),
        )
    }
}

/// Checked host skip request. It carries the displayed epoch and UI revision and
/// only exposes the existing canonical host action
/// [`NormalCommandAction::SkipNormalLevelUp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOfferSkipRequest {
    expected_offer_epoch: OfferEpoch,
    expected_ui_revision: UiRevision,
    skip_remaining: u8,
}

impl NormalOfferSkipRequest {
    pub const fn expected_offer_epoch(&self) -> OfferEpoch {
        self.expected_offer_epoch
    }

    pub const fn expected_ui_revision(&self) -> UiRevision {
        self.expected_ui_revision
    }

    pub const fn skip_remaining(&self) -> u8 {
        self.skip_remaining
    }

    pub const fn command_action(&self) -> NormalCommandAction {
        NormalCommandAction::SkipNormalLevelUp {
            expected_offer_epoch: self.expected_offer_epoch,
        }
    }

    pub const fn to_command_input(&self, command_id: CommandId) -> NormalCommandInput {
        NormalCommandInput::with_ui_revision(
            command_id,
            self.expected_ui_revision,
            self.command_action(),
        )
    }
}

/// Host skip intent for the current bounded skip counter. The client-api DTO
/// declares skip availability but has no skip intent; this checked host type
/// carries the displayed immutable epoch and UI revision and is validated against
/// both the DTO controls and the authoritative [`NormalOfferRuntime`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOfferSkipIntent {
    expected_offer_epoch: NormalOfferEpoch,
    expected_ui_revision: u64,
}

impl NormalOfferSkipIntent {
    pub fn new(
        expected_offer_epoch: NormalOfferEpoch,
        expected_ui_revision: u64,
    ) -> Result<Self, NormalOfferSelectionError> {
        if expected_ui_revision == 0 {
            return Err(NormalOfferSelectionError::ZeroUiRevision);
        }
        Ok(Self {
            expected_offer_epoch,
            expected_ui_revision,
        })
    }

    pub const fn expected_offer_epoch(&self) -> NormalOfferEpoch {
        self.expected_offer_epoch
    }

    pub const fn expected_ui_revision(&self) -> u64 {
        self.expected_ui_revision
    }
}

/// Typed read-only rejection of a pick/skip intent or stale presentation. No
/// authority state, RNG, hand, skip counter or command queue is mutated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferSelectionRejection {
    Selection(NormalOfferSelectionError),
    Authority(NormalOfferError),
    NotNormalOffer(NormalOfferNotPresentReason),
    WrongMode { found: GameModeKind },
    MissingNormalState,
    FrameMismatch(Box<NormalOfferPresentationError>),
    StaleUiRevision { expected: u64, found: u64 },
    StaleTick { expected: u64, found: u64 },
    SessionMismatch { expected: u64, found: u64 },
    GenerationMismatch { expected: u32, found: u32 },
    HandMismatch { position: u8 },
    SkipCounterMismatch { frame: u8, authority: u8 },
    InvalidUiRevisionRange { value: u64 },
}

impl fmt::Display for NormalOfferSelectionRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for NormalOfferSelectionRejection {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Selection(error) => Some(error),
            Self::Authority(error) => Some(error),
            Self::FrameMismatch(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

fn guard_common_normal_state(view: &GameView<'_>) -> Result<(), NormalOfferSelectionRejection> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalOfferSelectionRejection::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalOfferSelectionRejection::MissingNormalState);
    }
    let world = view.normal_world();
    if world.is_some_and(|world| !world.hero_health().is_alive()) {
        return Err(NormalOfferSelectionRejection::NotNormalOffer(
            NormalOfferNotPresentReason::HeroDead,
        ));
    }
    match view.state() {
        PlayState::LevelUp(level) => match level.offer {
            LevelUpOffer::OpeningFirstPick => Err(NormalOfferSelectionRejection::NotNormalOffer(
                NormalOfferNotPresentReason::OpeningFirstPickPreserved,
            )),
            LevelUpOffer::UnsupportedNonOpeningLevelUp => {
                Err(NormalOfferSelectionRejection::NotNormalOffer(
                    NormalOfferNotPresentReason::LegacyUnsupportedNonOpeningLevelUp,
                ))
            }
            LevelUpOffer::NormalLevelUp => Ok(()),
        },
        PlayState::Playing => Err(NormalOfferSelectionRejection::NotNormalOffer(
            if world.is_some() {
                NormalOfferNotPresentReason::Playing
            } else {
                NormalOfferNotPresentReason::WorldlessNoNormalOffer
            },
        )),
        PlayState::Paused => Err(NormalOfferSelectionRejection::NotNormalOffer(
            NormalOfferNotPresentReason::Paused,
        )),
    }
}

fn verify_current_view_matches_presentation(
    presentation: &NormalOfferPresentation,
    view: &GameView<'_>,
) -> Result<(), NormalOfferSelectionRejection> {
    guard_common_normal_state(view)?;
    let frame = presentation.frame();
    let facts = presentation.facts();
    verify_frame_matches_facts(frame, facts)
        .map_err(|error| NormalOfferSelectionRejection::FrameMismatch(Box::new(error)))?;
    let identity = frame.identity();
    if view.session_id().get() != identity.session().get() {
        return Err(NormalOfferSelectionRejection::SessionMismatch {
            expected: identity.session().get(),
            found: view.session_id().get(),
        });
    }
    if view.generation_id().get() != identity.generation().get() {
        return Err(NormalOfferSelectionRejection::GenerationMismatch {
            expected: identity.generation().get(),
            found: view.generation_id().get(),
        });
    }
    if view.tick().get() != identity.tick().get() {
        return Err(NormalOfferSelectionRejection::StaleTick {
            expected: identity.tick().get(),
            found: view.tick().get(),
        });
    }
    if view.ui_revision().get() != identity.ui_revision() {
        return Err(NormalOfferSelectionRejection::StaleUiRevision {
            expected: identity.ui_revision(),
            found: view.ui_revision().get(),
        });
    }
    let hand = view
        .offer_hand()
        .ok_or(NormalOfferSelectionRejection::Authority(
            NormalOfferError::NoOpenNormalOffer,
        ))?;
    if hand.creation != OfferCreationKind::NormalLevelUp {
        return Err(NormalOfferSelectionRejection::Authority(
            NormalOfferError::OfferIsNotNormalLevelTwo,
        ));
    }
    if hand.offer_epoch.get() != frame.epoch().get() {
        return Err(NormalOfferSelectionRejection::Authority(
            NormalOfferError::StaleOffer {
                expected: facts.offer_epoch,
                found: hand.offer_epoch,
            },
        ));
    }
    if hand.opened_tick.get() != frame.opened_tick().get() {
        return Err(NormalOfferSelectionRejection::Authority(
            NormalOfferError::OpenedTickMismatch {
                expected: facts.opened_tick,
                found: hand.opened_tick,
            },
        ));
    }
    if hand.opener != Some(facts.opener) {
        return Err(NormalOfferSelectionRejection::FrameMismatch(Box::new(
            NormalOfferPresentationError::OpenerMismatch {
                hand_opener: hand.opener.unwrap_or(facts.opener),
                world_opener: facts.opener,
            },
        )));
    }
    for index in 0..hand.len() {
        let dto_key = normal_offer_card_key_from_authority(hand.offered_card_keys[index]);
        let position =
            u8::try_from(index).map_err(|_| NormalOfferSelectionRejection::HandMismatch {
                position: hand.len() as u8,
            })?;
        if frame.offers()[index].key() != dto_key {
            return Err(NormalOfferSelectionRejection::HandMismatch { position });
        }
    }
    let runtime = view
        .normal_offer_runtime()
        .ok_or(NormalOfferSelectionRejection::Authority(
            NormalOfferError::MissingHandIdentity,
        ))?;
    runtime
        .validate()
        .map_err(NormalOfferSelectionRejection::Authority)?;
    runtime
        .validate_open_hand(hand)
        .map_err(NormalOfferSelectionRejection::Authority)?;
    if runtime.skip_remaining != frame.controls().skip_remaining()
        || runtime.skip_remaining != facts.skip_remaining
    {
        return Err(NormalOfferSelectionRejection::SkipCounterMismatch {
            frame: frame.controls().skip_remaining(),
            authority: runtime.skip_remaining,
        });
    }
    Ok(())
}

/// Revalidate a displayed typed selection intent against the installed checked
/// presentation and the current authoritative `GameView`. Returns the existing
/// host canonical `PickNormalLevelUpCard` action request; never mutates state or
/// produces a direct `ClientCommand`.
pub fn validate_normal_offer_selection_intent(
    presentation: &NormalOfferPresentation,
    intent: &NormalOfferSelectionIntent,
    view: &GameView<'_>,
) -> Result<NormalOfferPickRequest, NormalOfferSelectionRejection> {
    let frame = presentation.frame();
    frame
        .validate_selection_intent(intent)
        .map_err(NormalOfferSelectionRejection::Selection)?;
    verify_current_view_matches_presentation(presentation, view)?;
    if view.ui_revision().get() != intent.expected_ui_revision() {
        return Err(NormalOfferSelectionRejection::StaleUiRevision {
            expected: intent.expected_ui_revision(),
            found: view.ui_revision().get(),
        });
    }
    let Ok(expected_ui_revision) = UiRevision::new(intent.expected_ui_revision()) else {
        return Err(NormalOfferSelectionRejection::InvalidUiRevisionRange {
            value: intent.expected_ui_revision(),
        });
    };
    let epoch = OfferEpoch::try_new(intent.epoch().get()).map_err(|_| {
        NormalOfferSelectionRejection::Selection(NormalOfferSelectionError::StaleEpoch {
            expected: intent.epoch(),
            displayed: frame.epoch(),
        })
    })?;
    let expected_card_key = authority_offer_card_key_from_presentation(intent.key());
    let index = intent.position().get();
    let validated_key = view
        .validate_normal_offer_pick(epoch, index, expected_card_key)
        .map_err(NormalOfferSelectionRejection::Authority)?;
    if validated_key != expected_card_key {
        return Err(NormalOfferSelectionRejection::Selection(
            NormalOfferSelectionError::CardKeyMismatch {
                position: intent.position(),
                expected: intent.key(),
                displayed: intent.key(),
            },
        ));
    }
    Ok(NormalOfferPickRequest {
        expected_offer_epoch: epoch,
        index,
        expected_card_key,
        expected_ui_revision,
    })
}

/// Revalidate a typed skip intent against the installed checked presentation,
/// DTO skip availability/controls and the authoritative `NormalOfferRuntime` on
/// the current `GameView`. Returns the existing host canonical `SkipNormalLevelUp`
/// action request; never mutates state or produces a direct `ClientCommand`.
pub fn validate_normal_offer_skip_intent(
    presentation: &NormalOfferPresentation,
    intent: &NormalOfferSkipIntent,
    view: &GameView<'_>,
) -> Result<NormalOfferSkipRequest, NormalOfferSelectionRejection> {
    let frame = presentation.frame();
    if intent.expected_offer_epoch() != frame.epoch() {
        return Err(NormalOfferSelectionRejection::Selection(
            NormalOfferSelectionError::StaleEpoch {
                expected: intent.expected_offer_epoch(),
                displayed: frame.epoch(),
            },
        ));
    }
    if intent.expected_ui_revision() != frame.identity().ui_revision() {
        return Err(NormalOfferSelectionRejection::Selection(
            NormalOfferSelectionError::UiRevisionMismatch {
                expected: intent.expected_ui_revision(),
                displayed: frame.identity().ui_revision(),
            },
        ));
    }
    verify_current_view_matches_presentation(presentation, view)?;
    if view.ui_revision().get() != intent.expected_ui_revision() {
        return Err(NormalOfferSelectionRejection::StaleUiRevision {
            expected: intent.expected_ui_revision(),
            found: view.ui_revision().get(),
        });
    }
    let Ok(expected_ui_revision) = UiRevision::new(intent.expected_ui_revision()) else {
        return Err(NormalOfferSelectionRejection::InvalidUiRevisionRange {
            value: intent.expected_ui_revision(),
        });
    };
    if matches!(
        frame.controls().skip_availability(),
        NormalOfferSkipAvailability::Exhausted
    ) {
        return Err(NormalOfferSelectionRejection::Authority(
            NormalOfferError::SkipLimitExhausted,
        ));
    }
    let hand = view
        .offer_hand()
        .ok_or(NormalOfferSelectionRejection::Authority(
            NormalOfferError::NoOpenNormalOffer,
        ))?;
    let runtime = view
        .normal_offer_runtime()
        .ok_or(NormalOfferSelectionRejection::Authority(
            NormalOfferError::MissingHandIdentity,
        ))?;
    if runtime.skip_remaining == 0 {
        return Err(NormalOfferSelectionRejection::Authority(
            NormalOfferError::SkipLimitExhausted,
        ));
    }
    if let Some(world) = view.normal_world() {
        if !world.hero_health().is_alive() {
            return Err(NormalOfferSelectionRejection::Authority(
                NormalOfferError::HeroDead,
            ));
        }
    } else {
        return Err(NormalOfferSelectionRejection::Authority(
            NormalOfferError::NoOpenNormalOffer,
        ));
    }
    Ok(NormalOfferSkipRequest {
        expected_offer_epoch: hand.offer_epoch,
        expected_ui_revision,
        skip_remaining: runtime.skip_remaining,
    })
}

// ---------------------------------------------------------------------------
// Sealed publication candidate (requires a real published frame)
// ---------------------------------------------------------------------------

/// Verified identity of a real sealed frame: snapshot, tick and UI revision are
/// exactly those carried by the frame and its UI body. Only obtained from
/// [`verify_published_frame_identity`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedPublishedFrameIdentity {
    snapshot: SnapshotId,
    tick: Tick,
    ui_revision: u64,
}

impl VerifiedPublishedFrameIdentity {
    pub const fn snapshot(&self) -> SnapshotId {
        self.snapshot
    }

    pub const fn tick(&self) -> Tick {
        self.tick
    }

    pub const fn ui_revision(&self) -> u64 {
        self.ui_revision
    }
}

fn published_frame_ui(frame: &PublishedFrame) -> Option<&UiSnapshot> {
    match frame.body() {
        FrameBody::Keyframe(keyframe) => Some(&keyframe.ui),
        FrameBody::Delta(delta) => delta.ui.as_ref(),
    }
}

fn ui_screen_label(screen: &UiScreen) -> &'static str {
    match screen {
        UiScreen::None => "none",
        UiScreen::MainMenu => "main_menu",
        UiScreen::Hud(_) => "hud",
        UiScreen::LevelUp(_) => "level_up",
        UiScreen::Pause => "pause",
        UiScreen::Death => "death",
        UiScreen::NormalOffer(_) => "normal_offer",
    }
}

fn verify_published_frame_identity_impl(
    frame: &PublishedFrame,
    identity: NormalOfferIdentity,
) -> Result<(VerifiedPublishedFrameIdentity, &UiSnapshot), NormalOfferPresentationError> {
    let header = frame.header();
    if header.snapshot != identity.snapshot() {
        return Err(
            NormalOfferPresentationError::PublishedFrameSnapshotMismatch {
                expected: identity.snapshot(),
                found: header.snapshot,
            },
        );
    }
    if header.tick != identity.tick() {
        return Err(NormalOfferPresentationError::PublishedFrameTickMismatch {
            expected: identity.tick(),
            found: header.tick,
        });
    }
    if header.tick_duration != CANONICAL_TICK_DURATION {
        return Err(
            NormalOfferPresentationError::PublishedFrameTickDurationUnsupported {
                numerator: header.tick_duration.numerator,
                denominator: header.tick_duration.denominator,
            },
        );
    }
    let ui =
        published_frame_ui(frame).ok_or(NormalOfferPresentationError::PublishedFrameMissingUi)?;
    ui.validate()
        .map_err(NormalOfferPresentationError::PublishedFrameUiSchema)?;
    validate_ui_snapshot(ui).map_err(|error| match error {
        ProtocolError::UnsupportedUiSchema { found, expected } => {
            NormalOfferPresentationError::PublishedFrameUiSchema(UiSchemaError { found, expected })
        }
        other => NormalOfferPresentationError::PublishedFrameInvalidUi(Box::new(other)),
    })?;
    if ui.revision != identity.ui_revision() {
        return Err(
            NormalOfferPresentationError::PublishedFrameUiRevisionMismatch {
                expected: identity.ui_revision(),
                found: ui.revision,
            },
        );
    }
    Ok((
        VerifiedPublishedFrameIdentity {
            snapshot: header.snapshot,
            tick: header.tick,
            ui_revision: ui.revision,
        },
        ui,
    ))
}

/// Verify that a real sealed `PublishedFrame` carries the exact snapshot sequence,
/// tick, canonical tick duration and UI revision of an immutable offer identity.
/// This is read-only and never fabricates a frame; it does not by itself claim the
/// current frame UI displays a normal offer.
pub fn verify_published_frame_identity(
    frame: &PublishedFrame,
    identity: NormalOfferIdentity,
) -> Result<VerifiedPublishedFrameIdentity, NormalOfferPresentationError> {
    verify_published_frame_identity_impl(frame, identity).map(|(verified, _)| verified)
}

/// Narrow sealed-publication candidate. Private fields and no public constructor:
/// it can only be built from a real `Arc<PublishedFrame>` published by the host
/// publisher plus the same-publication mapping, after the frame snapshot identity,
/// tick, canonical tick duration and UI revision match the immutable offer
/// identity and the frame UI is a versioned normal-offer carrier.
///
/// Frame protocol v6 / UI schema v2 carries the checked offer directly as
/// `UiScreen::NormalOffer`; binding succeeds only on exact embedded-offer
/// equality with the mapping's checked frame and exact header identity
/// (snapshot, tick, canonical tick duration, UI revision). Opening, empty
/// opening, HUD and other screens remain typed negative paths.
#[derive(Clone, Debug)]
pub struct SealedNormalOfferPresentation {
    frame: Arc<PublishedFrame>,
    snapshot: SnapshotId,
    tick: Tick,
    ui_revision: u64,
    presentation: NormalOfferPresentation,
}

impl SealedNormalOfferPresentation {
    pub fn frame(&self) -> &Arc<PublishedFrame> {
        &self.frame
    }

    pub const fn snapshot(&self) -> SnapshotId {
        self.snapshot
    }

    pub const fn tick(&self) -> Tick {
        self.tick
    }

    pub const fn ui_revision(&self) -> u64 {
        self.ui_revision
    }

    pub const fn presentation(&self) -> &NormalOfferPresentation {
        &self.presentation
    }

    pub const fn offer(&self) -> &NormalOfferFrame {
        self.presentation.frame()
    }

    pub const fn facts(&self) -> &NormalOfferAuthorityFacts {
        self.presentation.facts()
    }

    pub const fn status(&self) -> &NormalCombatStatus {
        self.presentation.facts().status()
    }

    pub fn validate_pick_intent(
        &self,
        intent: &NormalOfferSelectionIntent,
        view: &GameView<'_>,
    ) -> Result<NormalOfferPickRequest, NormalOfferSelectionRejection> {
        self.presentation.validate_pick_intent(intent, view)
    }

    pub fn validate_skip_intent(
        &self,
        intent: &NormalOfferSkipIntent,
        view: &GameView<'_>,
    ) -> Result<NormalOfferSkipRequest, NormalOfferSelectionRejection> {
        self.presentation.validate_skip_intent(intent, view)
    }
}

/// Bind a real publisher-sealed frame to a same-publication mapping.
///
/// Success requires all of:
/// - the mapping's checked frame still matches its same-view immutable facts;
/// - the sealed frame header snapshot, tick and canonical tick duration exactly
///   match the mapping identity;
/// - the complete UI snapshot passes full frame/UI v6 validation (checked
///   `NormalOfferFrame` invariants and `identity.ui_revision == revision`);
/// - the frame carries `UiScreen::NormalOffer` and its embedded offer is
///   exactly equal to the mapping's checked `NormalOfferFrame` (strict DTO
///   equality including identity, epoch, opened tick, ordered cards, ranks,
///   applications, support, visuals, controls, text/locale/source keys/detail).
///
/// Any other screen (HUD, pause, death, none, main menu, opening first-pick,
/// empty opening level-up) or any identity/hand/content mismatch returns the
/// existing typed negative errors; no frame is rewritten or fabricated.
pub fn bind_sealed_normal_offer(
    frame: Arc<PublishedFrame>,
    presentation: NormalOfferPresentation,
) -> Result<SealedNormalOfferPresentation, NormalOfferPresentationError> {
    let identity = presentation.frame().identity();
    verify_frame_matches_facts(presentation.frame(), presentation.facts())?;
    let (verified, revision) = {
        let (verified, ui) = verify_published_frame_identity_impl(&frame, identity)?;
        let revision = ui.revision;
        match &ui.screen {
            UiScreen::NormalOffer(embedded) => {
                if embedded.as_ref() != presentation.frame() {
                    return Err(NormalOfferPresentationError::SealedFrameUiOfferNotExact {
                        revision,
                    });
                }
            }
            UiScreen::LevelUp(level_up) if level_up.offers.is_empty() => {
                return Err(
                    NormalOfferPresentationError::SealedFrameUiEmptyOpeningOnly { revision },
                );
            }
            UiScreen::LevelUp(level_up) => {
                return Err(NormalOfferPresentationError::SealedFrameUiOpeningCards {
                    revision,
                    offers: level_up.offers.len(),
                });
            }
            other => {
                return Err(
                    NormalOfferPresentationError::SealedFrameUiProtocolUnsupported {
                        screen: ui_screen_label(other),
                        revision,
                    },
                );
            }
        }
        (verified, revision)
    };
    Ok(SealedNormalOfferPresentation {
        frame,
        snapshot: verified.snapshot,
        tick: verified.tick,
        ui_revision: revision,
        presentation,
    })
}

impl NormalOfferPresentation {
    /// Verify that a real sealed frame's snapshot/tick/duration/UI revision match
    /// this presentation's immutable identity. Candidate helper for future host
    /// publication wiring; no frame is accepted as renderable normal UI.
    pub fn verify_published_frame_identity(
        &self,
        frame: &PublishedFrame,
    ) -> Result<VerifiedPublishedFrameIdentity, NormalOfferPresentationError> {
        verify_frame_matches_facts(&self.frame, &self.facts)?;
        verify_published_frame_identity(frame, self.frame.identity())
    }
}
