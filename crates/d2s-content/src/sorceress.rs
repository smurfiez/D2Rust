//! Typed, evidence-backed Sorceress initial mana and basic normal opening
//! skill rules for the pinned D2 Survivors build `20261224.1` (`b9cdbd537`).
//!
//! This module contains only typed numeric/statistical metadata and its
//! provenance. It implements no casting, damage, enemy AI, RNG engine or GUI
//! behavior. Every rule value below was read read-only from the pinned
//! semantic wiki pages and the pinned replay-kit module bundle
//! (`20261224.1-b9cdbd537-2cb7169d4143`, kit SHA-256
//! `2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98`);
//! the importer verifies the real wiki bytes (declared size, SHA-256 and
//! embedded build footer) and cross-checks the wiki rows/claims against
//! these typed rules. No legacy JavaScript is imported or executed, and no
//! raw code/media archive is stored in a fixture.
//!
//! ## Evidence map
//!
//! Initial Sorceress mana (record `sorceress.initial_mana`, type `class.initial_mana`):
//! - wiki `attributes` class table: Sorceress `10 / 25 / 10 / 35` and the
//!   life/mana table `Life at level 1 80`, `Mana at level 1 35`,
//!   `Mana a level 2`, `Mana a point of Energy 2`.
//! - `/src/game/mana.ts`: `CHARSTATS.sorceress = { manaPerLevel: 8,
//!   manaPerMagic: 8 }` (fourths of a point) and
//!   `maxMana = start + ((level - 1) * manaPerLevel +
//!   Math.max(0, energy - start) * manaPerMagic) / 4` with
//!   `start = CLASS_ATTRIBUTES[cls].energy`. At level 1 with starting Energy
//!   the number is therefore `35`; every level adds `8 / 4 = 2`; every point
//!   of Energy **past the class's starting 35** adds `8 / 4 = 2` (the
//!   starting 35 Energy is not added on top of the starting mana again).
//!   No gear, charms, +% maximum mana, Battle Orders or mods are in scope.
//! - `/src/game/mana.ts` note: "Here skills cast on their own and never draw
//!   on it, so the globe is always full"; `/src/game/Game.ts` `heroMana`:
//!   without the debug-only `?mana` pool the globe's `now` is the maximum;
//!   `/src/game/skills.ts` does not subtract mana on cast. Wiki `stats`:
//!   "Mana : no skill uses mana here, so the globe stays full." Wiki
//!   `attributes`: "no skill uses mana here". The debug `?mana` overdrive
//!   pool and the Sorceress Energy Shield exception are outside this scope.
//!   Diablo II `skills.txt` mana cost metadata (`manaCosts.ts` / `COSTS`) is
//!   never used as an ordinary cast cost.
//!
//! Basic normal opening skills (record `sorceress.opening_skills`, type
//! `class.opening_skills`): Fire Bolt, Charged Bolt and Ice Bolt at skill
//! level 1 with no skill modifiers, gear, synergies, evolutions, passives or
//! boss modes. Wiki `skills/sorceress` rows give each skill's tree, required
//! level 1 and max level 8. Wiki skill pages give the "At level 1" row,
//! the `Every level` level-1 row and its Recharge cell, and the "In this
//! game" caption claims. Source module `/src/game/classes/sorceress.ts`:
//! - Fire Bolt: `fireBoltDamage = linear(21, 4)` (21 at level 1);
//!   `fireBoltCount = 1 + floor((l - 1) / 2)` (1 at level 1);
//!   `FIRE_BOLT_SPEED = 420`; `FIRE_BOLT_LIFE = 1.4`; cast `shoot(..., 420,
//!   { damage, life: 1.4, radius: 5, missile: "firebolt" })` (pierce defaults
//!   to 0 and chill to 0; no `simRandom()` draw); `fireBoltCooldown =
//!   decay(.85, .92)` (0.85 at level 1).
//! - Charged Bolt: `chargedBoltDamage = asFireBolt(D2_CHARGED_BOLT)`
//!   (`D2_CHARGED_BOLT(3) = 4`, `D2_FIRE_BOLT(3) = 7.5`, so
//!   `round(21 * 4 / 7.5) = 11`); `chargedBoltCount =
//!   min(24, 3 + (d2Level(l, 8) - 1))` (`d2Level(1, 8) = round(20 / 8) = 3`,
//!   so 5 at level 1); `CHARGED_BOLT_SPEED = 420 * 12 / 20 = 252`;
//!   `CHARGED_BOLT_LIFE = 1.4 * 98 / 50` (nominal 2.744); cast `shoot(...,
//!   252, { damage, life: 2.744…, radius: 4, missile: "chargedbolt",
//!   onFly: jitter })` (pierce defaults to 0, chill to 0). Plain `cast`
//!   draws one `simRandom()` per spark for the fan half-angle
//!   `CHARGED_BOLT_FAN = 0.6` (5 draws at level 1). `jitter` runs on each
//!   projectile update tick: the projectile starts with `timer = 0`, the
//!   update subtracts `dt` and calls `onFly`, so the cast tick draws once
//!   per live spark (5 same-tick draws at level 1), resets `timer = .08`,
//!   and draws again for each live spark whenever the timer reaches zero
//!   (about every 3 ticks at 30 Hz; `CHARGED_BOLT_VEER = 0.5`).
//!   `chargedBoltCooldown = manaRecharge(D2_CHARGED_BOLT_MANA)`;
//!   `D2_CHARGED_BOLT_MANA(3) = (24 + 4 * 2) * 32 / 256 = 4`,
//!   `D2_FIRE_BOLT_MANA = 5 * 128 / 256 = 2.5`, so the level-1 value is
//!   `0.85 * 4 / 2.5` (nominal 1.36; wiki displays 1.36s).
//! - Ice Bolt: `iceBoltDamage = asFireBolt(D2_ICE_BOLT)`
//!   (`D2_ICE_BOLT(3) = 6.5`, so `round(21 * 6.5 / 7.5) = 18`);
//!   `iceBoltCount = 1 + floor((l - 1) / 3)` (1 at level 1);
//!   `iceBoltPierce = 1 + floor(l / 4)` (1 at level 1);
//!   cast `shoot(..., 320, { damage, life: 1.4, radius: 5, pierce:
//!   iceBoltPierce(l), chill: 1.2, missile: "icebolt" })` (no `simRandom()`
//!   draw); cooldown `decay(1.2, .93)` (1.2 at level 1).
//! - Shared targeting/collision: `/src/game/classes/kit.ts` `TARGET_RANGE =
//!   450` and `/src/game/combat.ts` `nearestEnemies` require squared
//!   distance `< range * range` (strictly under 450); cast returns false
//!   without a target; `/src/game/combat.ts` `enemiesWithin` and
//!   `/src/game/effects.ts` `hitEnemy` collide when squared distance
//!   `<= (projectile.radius + enemy.radius)^2` (distance `<=` sum of radii);
//!   `pierce = N` lets a projectile pass through N monsters and stop at the
//!   next (`pierce-- <= 0` removes it).
//!
//! ## Precision policy
//!
//! Sourced decimals are stored as canonical decimal **strings** with an
//! explicit evidence tag and a `source_double_matches_shortest_decimal` flag,
//! never as JSON floats, rationals or tick counts. Where the JavaScript
//! double expression's shortest representation differs from the nominal/wiki
//! display decimal this is marked `false` explicitly:
//! - Charged Bolt recharge: source expression `0.85 * 4 / 2.5` is the JS
//!   double `1.3599999999999999`, while the wiki displays `1.36`.
//! - Charged Bolt lifetime: source expression `1.4 * 98 / 50` is the JS
//!   double `2.7439999999999998`, while the nominal/wiki ratio (`1.96×`
//!   `1.4`) is `2.744`.
//!
//! This crate deliberately does not choose a canonical rational-seconds
//! policy, an `f64` policy, a rounding rule or tick conversion (`ceil`
//! cooldown ticks etc.) for gameplay; those remain separate Game-level
//! decisions to be made from these sourced decimals.
//!
//! ## Accepted HTML evidence grammar and unsupported forms
//!
//! The extractors parse hash-verified pinned wiki pages with the maintained
//! HTML5 tokenizer and tree builder: `html5ever = 0.40.1` (direct workspace
//! dependency, pinned) supplies the token stream and `scraper = 0.29.0`
//! (`default-features = false`, `features = ["deterministic"]`) supplies the
//! DOM tree. No hand-written lexer, regex first-match or separate raw-text
//! scanner is used. Browser HTML5 behavior is inherited from the real
//! tokenizer/tree-builder pair: nested tags and browser auto-closing (`li`,
//! `p`, table cells, headings), attribute quoting (double, single, unquoted,
//! whitespace around `=`), raw-text/RCDATA closing rules including end-tag
//! attributes (`</script foo="...">`) and `/>`, comment forms (`<!-- ... -->`,
//! `--!>`, abrupt `<!-->`/`<!--->`, bogus declarations `<!...>`), inert
//! `<template>` content (tree builder scripting enabled by default, as in the
//! pinned parser), and foreign content / SVG integration points all follow
//! the tokenizer/tree-builder state machine, never a literal first-close scan.
//! DOM text that is not visible evidence (comments, `script`/`style`/
//! `template`/`noscript` and raw-text/RCDATA `title`/`textarea`/`iframe`/
//! `xmp`/`noembed`/`noframes` bodies) never contributes to cells, claims or
//! the legacy normalized text used for build-stamp and mana-claim checks.
//! Visibility is a coherent self-and-ancestor predicate
//! (`wiki::element_is_visible_evidence`, bounded by the DOM depth cap): an
//! element nested inside any non-visible element — including HTML
//! integration points inside SVG `<title>` — is not evidence even when an
//! anchor selector or cell lookup starts directly at or below it. Structural
//! anchors (`elements_named`, section/hero/tree/facts/table/row/heading
//! lookups), every English cell and the legacy `cellText` tables all enforce
//! the same predicate, so hidden subtrees produce typed missing/ambiguous/
//! value errors instead of a certifying manifest.
//!
//! On top of the parser this module enforces a narrow evidence grammar:
//! - explicit resource bounds: document node count (`<= 50_000`) and element
//!   depth (`<= 256`) fail with `EXTRACTOR_LAYOUT_UNSUPPORTED`; input bytes
//!   stay capped by the existing text/source policy;
//! - duplicate attribute names are rejected from the real html5ever token
//!   stream (`Tag.had_duplicate_attributes`), including foreign content/SVG
//!   integration points, `<noscript>` content and self-closing flags
//!   (HTML5 would silently keep the first attribute); the typed failure
//!   reports the source label, element name, start/end kind and retained
//!   attribute labels. Single-quoted, unquoted and spaced attributes are
//!   otherwise accepted and matched exactly like double-quoted ones;
//! - `<template>` elements are unsupported in evidence documents (inert
//!   content is never evidence); `noscript` and other non-visible raw/RCDATA
//!   bodies are excluded from visible text;
//! - section/hero/tree scopes must be DOM-unique (`#what`, `#notes`,
//!   `#levels`, `div.wiki-hero`, `div.wiki-tree`, `div.wiki-trees`), facts
//!   lists must be exactly one applicable `dl.wiki-facts` per scope, tables/
//!   headers/rows are structurally unique, and skill trees require exactly
//!   one `h3` per `wiki-tree` block;
//! - cells are judged by their complete normalized English view (English
//!   `data-in="en"` spans kept with nested formatting, other-language spans
//!   excluded and recorded), never by the first English fragment: multiple
//!   applicable English values, contradictory damage/level/Recharge/energy
//!   values and missing required claims fail explicitly before any manifest
//!   can be verified.
//!
//! This is not a general HTML sanitizer, a browser-security boundary or a
//! claim that arbitrary hostile HTML is safe: unchecked legacy JavaScript is
//! never executed, the parser only reads bounded evidence text (node count,
//! depth and byte caps), and future/unrecognized page layouts need their own
//! evidenced extractor change rather than guessed fallback.
//! `class.initial_mana` and `class.opening_skills` typed values,
//! decimal/precision policy, canonical output and hash names are unchanged.

use scraper::{ElementRef, Html, Node};
use serde_json::{Map, Value};

use crate::canonical::{check_exact_keys, require_field};
use crate::error::ContentError;
use crate::importer::require_unique_sentence;
use crate::manifest::ContentManifest;
use crate::records::{RecordData, RecordSpec};
use crate::types::{
    ClassId, MAX_SAFE_INTEGER, expect_array, expect_bool, expect_object, expect_string,
    parse_safe_uint,
};
use crate::wiki::{
    MAX_DOM_DEPTH, element_has_class, element_is_visible_evidence, elements_named, normalize_text,
    parse_evidence_document, render_english, visible_text_of_element,
};

/// The only class in this narrow evidence scope.
pub const SORCERESS_CLASS_ID: &str = "sorceress";

/// `class.initial_mana` record-id suffix for class-scoped ids.
pub const CLASS_MANA_RECORD_SUFFIX: &str = "initial_mana";
/// `class.opening_skills` record-id suffix for class-scoped ids.
pub const CLASS_OPENING_SKILLS_RECORD_SUFFIX: &str = "opening_skills";

/// Evidence extraction rule constants (world distance units per second for
/// speeds; radius/target range in the same world units).
pub const TARGET_RANGE_UNITS: u64 = 450;
pub const FIRE_BOLT_SPEED_UNITS_PER_SECOND: u64 = 420;
pub const CHARGED_BOLT_SPEED_UNITS_PER_SECOND: u64 = 252;
pub const ICE_BOLT_SPEED_UNITS_PER_SECOND: u64 = 320;

fn unsupported(code: &'static str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code,
        detail: detail.into(),
    }
}

fn field_invalid(path: impl Into<String>, detail: impl Into<String>) -> ContentError {
    ContentError::FieldInvalid {
        path: path.into(),
        detail: detail.into(),
    }
}

fn check_safe_uint(value: u64, path: &str) -> Result<(), ContentError> {
    if value > MAX_SAFE_INTEGER {
        return Err(field_invalid(
            path,
            format!("value {value} exceeds the exact safe-integer range (<= {MAX_SAFE_INTEGER})"),
        ));
    }
    Ok(())
}

fn is_canonical_decimal(text: &str) -> bool {
    if text.is_empty() || text.len() > 64 {
        return false;
    }
    let (integer_part, fraction_part) = match text.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (text, None),
    };
    if integer_part.is_empty() || !integer_part.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    if integer_part.len() > 1 && integer_part.starts_with('0') {
        return false;
    }
    if let Some(fraction) = fraction_part {
        if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        if fraction.ends_with('0') {
            return false;
        }
    }
    true
}

fn parse_canonical_decimal(text: &str, path: &str) -> Result<String, ContentError> {
    if !is_canonical_decimal(text) {
        return Err(field_invalid(
            path,
            format!(
                "{text:?} is not a canonical finite decimal string (digits with an optional non-trailing fraction; no sign, exponent, NaN or Infinity)"
            ),
        ));
    }
    Ok(text.to_owned())
}

/// Where a sourced decimal came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DecimalEvidence {
    /// A literal decimal constant in the pinned source module.
    SourceLiteral,
    /// A decimal displayed in the pinned wiki level row (possibly rounded).
    WikiLevelRow,
    /// A nominal decimal derived from a ratio expression in the source module.
    SourceRatioExpression,
}

impl DecimalEvidence {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "source_literal" => Some(Self::SourceLiteral),
            "wiki_level_row" => Some(Self::WikiLevelRow),
            "source_ratio_expression" => Some(Self::SourceRatioExpression),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SourceLiteral => "source_literal",
            Self::WikiLevelRow => "wiki_level_row",
            Self::SourceRatioExpression => "source_ratio_expression",
        }
    }
}

/// A sourced decimal retained as canonical text so no float/rounding/tick
/// policy is baked into content. `source_double_matches_shortest_decimal`
/// is `false` when the shortest JavaScript double representation of the
/// source expression differs from `decimal` (see the module precision note).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedDecimal {
    decimal: String,
    evidence: DecimalEvidence,
    source_double_matches_shortest_decimal: bool,
}

const SOURCED_DECIMAL_KEYS: &[&str] = &[
    "decimal",
    "evidence",
    "source_double_matches_shortest_decimal",
];

impl SourcedDecimal {
    pub fn decimal(&self) -> &str {
        &self.decimal
    }

    pub fn evidence(&self) -> DecimalEvidence {
        self.evidence
    }

    pub fn source_double_matches_shortest_decimal(&self) -> bool {
        self.source_double_matches_shortest_decimal
    }

    pub(crate) fn pinned(
        decimal: &str,
        evidence: DecimalEvidence,
        source_double_matches_shortest_decimal: bool,
    ) -> Self {
        debug_assert!(is_canonical_decimal(decimal));
        Self {
            decimal: decimal.to_owned(),
            evidence,
            source_double_matches_shortest_decimal,
        }
    }

    fn parse_object(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_exact_keys(object, SOURCED_DECIMAL_KEYS, SOURCED_DECIMAL_KEYS, path)?;
        let decimal = parse_canonical_decimal(
            expect_string(
                require_field(object, "decimal", path)?,
                &format!("{path}.decimal"),
            )?,
            &format!("{path}.decimal"),
        )?;
        let evidence_raw = expect_string(
            require_field(object, "evidence", path)?,
            &format!("{path}.evidence"),
        )?;
        let evidence = DecimalEvidence::parse(evidence_raw).ok_or_else(|| {
            field_invalid(
                format!("{path}.evidence"),
                format!("unsupported decimal evidence {evidence_raw:?}"),
            )
        })?;
        let source_double_matches_shortest_decimal = expect_bool(
            require_field(object, "source_double_matches_shortest_decimal", path)?,
            &format!("{path}.source_double_matches_shortest_decimal"),
        )?;
        Ok(Self {
            decimal,
            evidence,
            source_double_matches_shortest_decimal,
        })
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("decimal".to_owned(), Value::String(self.decimal.clone()));
        object.insert(
            "evidence".to_owned(),
            Value::String(self.evidence.as_str().to_owned()),
        );
        object.insert(
            "source_double_matches_shortest_decimal".to_owned(),
            Value::Bool(self.source_double_matches_shortest_decimal),
        );
        Value::Object(object)
    }
}

/// The three basic normal Sorceress opening skills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OpeningSkillId {
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl OpeningSkillId {
    /// Canonical array order used by serialized `skills` arrays.
    pub const ALL: [Self; 3] = [Self::FireBolt, Self::ChargedBolt, Self::IceBolt];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fire_bolt" => Some(Self::FireBolt),
            "charged_bolt" => Some(Self::ChargedBolt),
            "ice_bolt" => Some(Self::IceBolt),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FireBolt => "fire_bolt",
            Self::ChargedBolt => "charged_bolt",
            Self::IceBolt => "ice_bolt",
        }
    }

    /// English display name used by the pinned wiki skill pages.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::FireBolt => "Fire Bolt",
            Self::ChargedBolt => "Charged Bolt",
            Self::IceBolt => "Ice Bolt",
        }
    }

    /// Wiki page slug under `skills/sorceress/`.
    pub fn wiki_slug(&self) -> &'static str {
        match self {
            Self::FireBolt => "fire-bolt",
            Self::ChargedBolt => "charged-bolt",
            Self::IceBolt => "ice-bolt",
        }
    }

    pub fn tree(&self) -> SkillTree {
        match self {
            Self::FireBolt => SkillTree::Fire,
            Self::ChargedBolt => SkillTree::Lightning,
            Self::IceBolt => SkillTree::Cold,
        }
    }

    pub fn element(&self) -> SkillTree {
        self.tree()
    }
}

/// Magic tree / damage element for the three opening bolts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkillTree {
    Fire,
    Lightning,
    Cold,
}

impl SkillTree {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fire" => Some(Self::Fire),
            "lightning" => Some(Self::Lightning),
            "cold" => Some(Self::Cold),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fire => "fire",
            Self::Lightning => "lightning",
            Self::Cold => "cold",
        }
    }

    /// Wiki skills-index tree heading (`Fire Skills`, ...).
    pub fn wiki_tree_label(&self) -> &'static str {
        match self {
            Self::Fire => "Fire Skills",
            Self::Lightning => "Lightning Skills",
            Self::Cold => "Cold Skills",
        }
    }

    /// Wiki skill-page hero `Element` value (`Fire`, ...).
    pub fn wiki_element_label(&self) -> &'static str {
        match self {
            Self::Fire => "Fire",
            Self::Lightning => "Lightning",
            Self::Cold => "Cold",
        }
    }
}

/// Bounded mana-globe behavior in the ordinary root scope: regular casts
/// spend no mana, so the globe displays maximum mana and stays full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ManaGlobeBehavior {
    StaysFull,
}

impl ManaGlobeBehavior {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "stays_full" => Some(Self::StaysFull),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StaysFull => "stays_full",
        }
    }
}

/// Target-range comparison used by `nearestEnemies`: squared distance must
/// be strictly less than `range * range` (distance `< 450`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TargetRangeComparison {
    StrictlyLessThan,
}

impl TargetRangeComparison {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "strictly_less_than" => Some(Self::StrictlyLessThan),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StrictlyLessThan => "strictly_less_than",
        }
    }
}

/// Enemy/projectile collision comparison: `distance <= projectile.radius +
/// enemy.radius`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CollisionRule {
    LessOrEqualSumRadii,
}

impl CollisionRule {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "less_or_equal_sum_radii" => Some(Self::LessOrEqualSumRadii),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LessOrEqualSumRadii => "less_or_equal_sum_radii",
        }
    }
}

/// Named simulation RNG stream. Charged Bolt's plain cast and flight jitter
/// draw from `simRandom()` (`/src/game/simRandom.ts`), the world's
/// simulation generator; the existing semantic fixture names this stream
/// `sim.world`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SimulationStream {
    SimWorld,
}

impl SimulationStream {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sim.world" => Some(Self::SimWorld),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SimWorld => "sim.world",
        }
    }
}

/// Charged Bolt's plain (non-modifier) cast/flight RNG draws at level 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChargedBoltRng {
    stream: SimulationStream,
    fan_draws_per_spark: u64,
    fan_draws_at_level_1: u64,
    fan_half_angle_radians: SourcedDecimal,
    flight_draws_per_live_spark: u64,
    flight_initial_draws_same_tick_at_level_1: u64,
    flight_timer_reset_seconds: SourcedDecimal,
    flight_veer_half_angle_radians: SourcedDecimal,
    flight_approx_ticks_between_draws_at_30hz: u64,
}

const CHARGED_BOLT_RNG_KEYS: &[&str] = &[
    "kind",
    "stream",
    "fan_draws_per_spark",
    "fan_draws_at_level_1",
    "fan_half_angle_radians",
    "flight_draws_per_live_spark",
    "flight_initial_draws_same_tick_at_level_1",
    "flight_timer_reset_seconds",
    "flight_veer_half_angle_radians",
    "flight_approx_ticks_between_draws_at_30hz",
];

impl ChargedBoltRng {
    pub fn stream(&self) -> SimulationStream {
        self.stream
    }

    pub fn fan_draws_per_spark(&self) -> u64 {
        self.fan_draws_per_spark
    }

    pub fn fan_draws_at_level_1(&self) -> u64 {
        self.fan_draws_at_level_1
    }

    pub fn fan_half_angle_radians(&self) -> &SourcedDecimal {
        &self.fan_half_angle_radians
    }

    pub fn flight_draws_per_live_spark(&self) -> u64 {
        self.flight_draws_per_live_spark
    }

    pub fn flight_initial_draws_same_tick_at_level_1(&self) -> u64 {
        self.flight_initial_draws_same_tick_at_level_1
    }

    pub fn flight_timer_reset_seconds(&self) -> &SourcedDecimal {
        &self.flight_timer_reset_seconds
    }

    pub fn flight_veer_half_angle_radians(&self) -> &SourcedDecimal {
        &self.flight_veer_half_angle_radians
    }

    /// Approximate tick spacing of the 0.08 s jitter timer at 30 Hz. This
    /// is explicitly approximate and never a tick-scheduling assertion.
    pub fn flight_approx_ticks_between_draws_at_30hz(&self) -> u64 {
        self.flight_approx_ticks_between_draws_at_30hz
    }

    fn parse_object(object: &Map<String, Value>, path: &str) -> Result<Self, ContentError> {
        check_exact_keys(object, CHARGED_BOLT_RNG_KEYS, CHARGED_BOLT_RNG_KEYS, path)?;
        let stream_raw = expect_string(
            require_field(object, "stream", path)?,
            &format!("{path}.stream"),
        )?;
        let stream = SimulationStream::parse(stream_raw).ok_or_else(|| {
            field_invalid(
                format!("{path}.stream"),
                format!("unsupported simulation stream {stream_raw:?}"),
            )
        })?;
        let fan_draws_per_spark = parse_safe_uint(
            require_field(object, "fan_draws_per_spark", path)?,
            &format!("{path}.fan_draws_per_spark"),
        )?;
        let fan_draws_at_level_1 = parse_safe_uint(
            require_field(object, "fan_draws_at_level_1", path)?,
            &format!("{path}.fan_draws_at_level_1"),
        )?;
        let fan_half_angle_radians = SourcedDecimal::parse_object(
            require_field(object, "fan_half_angle_radians", path)?,
            &format!("{path}.fan_half_angle_radians"),
        )?;
        let flight_draws_per_live_spark = parse_safe_uint(
            require_field(object, "flight_draws_per_live_spark", path)?,
            &format!("{path}.flight_draws_per_live_spark"),
        )?;
        let flight_initial_draws_same_tick_at_level_1 = parse_safe_uint(
            require_field(object, "flight_initial_draws_same_tick_at_level_1", path)?,
            &format!("{path}.flight_initial_draws_same_tick_at_level_1"),
        )?;
        let flight_timer_reset_seconds = SourcedDecimal::parse_object(
            require_field(object, "flight_timer_reset_seconds", path)?,
            &format!("{path}.flight_timer_reset_seconds"),
        )?;
        let flight_veer_half_angle_radians = SourcedDecimal::parse_object(
            require_field(object, "flight_veer_half_angle_radians", path)?,
            &format!("{path}.flight_veer_half_angle_radians"),
        )?;
        let flight_approx_ticks_between_draws_at_30hz = parse_safe_uint(
            require_field(object, "flight_approx_ticks_between_draws_at_30hz", path)?,
            &format!("{path}.flight_approx_ticks_between_draws_at_30hz"),
        )?;
        Ok(Self {
            stream,
            fan_draws_per_spark,
            fan_draws_at_level_1,
            fan_half_angle_radians,
            flight_draws_per_live_spark,
            flight_initial_draws_same_tick_at_level_1,
            flight_timer_reset_seconds,
            flight_veer_half_angle_radians,
            flight_approx_ticks_between_draws_at_30hz,
        })
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "kind".to_owned(),
            Value::String("charged_bolt_fan_and_jitter".to_owned()),
        );
        object.insert(
            "stream".to_owned(),
            Value::String(self.stream.as_str().to_owned()),
        );
        object.insert(
            "fan_draws_per_spark".to_owned(),
            Value::from(self.fan_draws_per_spark),
        );
        object.insert(
            "fan_draws_at_level_1".to_owned(),
            Value::from(self.fan_draws_at_level_1),
        );
        object.insert(
            "fan_half_angle_radians".to_owned(),
            self.fan_half_angle_radians.to_json_value(),
        );
        object.insert(
            "flight_draws_per_live_spark".to_owned(),
            Value::from(self.flight_draws_per_live_spark),
        );
        object.insert(
            "flight_initial_draws_same_tick_at_level_1".to_owned(),
            Value::from(self.flight_initial_draws_same_tick_at_level_1),
        );
        object.insert(
            "flight_timer_reset_seconds".to_owned(),
            self.flight_timer_reset_seconds.to_json_value(),
        );
        object.insert(
            "flight_veer_half_angle_radians".to_owned(),
            self.flight_veer_half_angle_radians.to_json_value(),
        );
        object.insert(
            "flight_approx_ticks_between_draws_at_30hz".to_owned(),
            Value::from(self.flight_approx_ticks_between_draws_at_30hz),
        );
        Value::Object(object)
    }
}

/// RNG draws made by a plain level-1 opening cast; `None` means no cast or
/// flight `simRandom()` draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastRng {
    None,
    ChargedBoltFanAndJitter(ChargedBoltRng),
}

impl CastRng {
    fn parse_object(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        let kind = expect_string(
            require_field(object, "kind", path)?,
            &format!("{path}.kind"),
        )?;
        match kind {
            "none" => {
                check_exact_keys(object, &["kind"], &["kind"], path)?;
                Ok(Self::None)
            }
            "charged_bolt_fan_and_jitter" => Ok(Self::ChargedBoltFanAndJitter(
                ChargedBoltRng::parse_object(object, path)?,
            )),
            other => Err(field_invalid(
                format!("{path}.kind"),
                format!("unsupported cast RNG kind {other:?}"),
            )),
        }
    }

    fn to_json_value(&self) -> Value {
        match self {
            Self::None => {
                let mut object = Map::new();
                object.insert("kind".to_owned(), Value::String("none".to_owned()));
                Value::Object(object)
            }
            Self::ChargedBoltFanAndJitter(rng) => rng.to_json_value(),
        }
    }
}

/// Class-scoped initial mana rule (`sorceress.initial_mana`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassManaData {
    class_id: ClassId,
    mana_at_level_1: u64,
    mana_per_level: u64,
    mana_per_energy_past_start: u64,
    starting_energy: u64,
    regular_cast_mana_cost: u64,
    globe_behavior: ManaGlobeBehavior,
}

const CLASS_MANA_KEYS: &[&str] = &[
    "class_id",
    "mana_at_level_1",
    "mana_per_level",
    "mana_per_energy_past_start",
    "starting_energy",
    "regular_cast_mana_cost",
    "globe_behavior",
];

impl ClassManaData {
    pub fn class_id(&self) -> &ClassId {
        &self.class_id
    }

    pub fn mana_at_level_1(&self) -> u64 {
        self.mana_at_level_1
    }

    pub fn mana_per_level(&self) -> u64 {
        self.mana_per_level
    }

    /// Mana gained per Energy point **past the class's starting Energy**;
    /// the starting Energy is already included in `mana_at_level_1`.
    pub fn mana_per_energy_past_start(&self) -> u64 {
        self.mana_per_energy_past_start
    }

    pub fn starting_energy(&self) -> u64 {
        self.starting_energy
    }

    pub fn regular_cast_mana_cost(&self) -> u64 {
        self.regular_cast_mana_cost
    }

    pub fn globe_behavior(&self) -> ManaGlobeBehavior {
        self.globe_behavior
    }

    /// Validate stored values against the verified Sorceress initial-mana
    /// rule (the only class in this evidence scope).
    pub fn validate(&self, record_id: &str) -> Result<(), ContentError> {
        let path = format!("record {record_id}.data");
        for (value, field) in [
            (self.mana_at_level_1, "mana_at_level_1"),
            (self.mana_per_level, "mana_per_level"),
            (
                self.mana_per_energy_past_start,
                "mana_per_energy_past_start",
            ),
            (self.starting_energy, "starting_energy"),
            (self.regular_cast_mana_cost, "regular_cast_mana_cost"),
        ] {
            check_safe_uint(value, &format!("{path}.{field}"))?;
        }
        if self.class_id.as_str() != SORCERESS_CLASS_ID {
            return Err(class_context_invalid_detail(
                record_id,
                format!(
                    "class.initial_mana supports only the evidenced Sorceress rule; got class_id {}",
                    self.class_id.as_str()
                ),
            ));
        }
        let expected = sorceress_mana_rule(&self.class_id);
        let mut fields: Vec<(&str, String, String)> = Vec::new();
        let cmp_u64 = |name: &'static str,
                       actual: u64,
                       want: u64,
                       fields: &mut Vec<(&'static str, String, String)>| {
            if actual != want {
                fields.push((name, actual.to_string(), want.to_string()));
            }
        };
        cmp_u64(
            "mana_at_level_1",
            self.mana_at_level_1,
            expected.mana_at_level_1,
            &mut fields,
        );
        cmp_u64(
            "mana_per_level",
            self.mana_per_level,
            expected.mana_per_level,
            &mut fields,
        );
        cmp_u64(
            "mana_per_energy_past_start",
            self.mana_per_energy_past_start,
            expected.mana_per_energy_past_start,
            &mut fields,
        );
        cmp_u64(
            "starting_energy",
            self.starting_energy,
            expected.starting_energy,
            &mut fields,
        );
        cmp_u64(
            "regular_cast_mana_cost",
            self.regular_cast_mana_cost,
            expected.regular_cast_mana_cost,
            &mut fields,
        );
        if self.globe_behavior != expected.globe_behavior {
            fields.push((
                "globe_behavior",
                self.globe_behavior.as_str().to_owned(),
                expected.globe_behavior.as_str().to_owned(),
            ));
        }
        mismatch_or_ok(record_id, "class.initial_mana", &fields)
    }

    pub(crate) fn from_object(
        object: &Map<String, Value>,
        record_id: &str,
        path: &str,
    ) -> Result<Self, ContentError> {
        check_exact_keys(object, CLASS_MANA_KEYS, CLASS_MANA_KEYS, path)?;
        let class_id = crate::records::parse_class_id_field(object, path, record_id)?;
        let uint = |field: &str| -> Result<u64, ContentError> {
            parse_safe_uint(
                require_field(object, field, path)?,
                &format!("{path}.{field}"),
            )
        };
        let mana_at_level_1 = uint("mana_at_level_1")?;
        let mana_per_level = uint("mana_per_level")?;
        let mana_per_energy_past_start = uint("mana_per_energy_past_start")?;
        let starting_energy = uint("starting_energy")?;
        let regular_cast_mana_cost = uint("regular_cast_mana_cost")?;
        let globe_raw = expect_string(
            require_field(object, "globe_behavior", path)?,
            &format!("{path}.globe_behavior"),
        )?;
        let globe_behavior = ManaGlobeBehavior::parse(globe_raw).ok_or_else(|| {
            field_invalid(
                format!("{path}.globe_behavior"),
                format!("unsupported mana globe behavior {globe_raw:?}"),
            )
        })?;
        let data = Self {
            class_id,
            mana_at_level_1,
            mana_per_level,
            mana_per_energy_past_start,
            starting_energy,
            regular_cast_mana_cost,
            globe_behavior,
        };
        data.validate(record_id)?;
        Ok(data)
    }

    pub(crate) fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "class_id".to_owned(),
            Value::String(self.class_id.as_str().to_owned()),
        );
        object.insert(
            "mana_at_level_1".to_owned(),
            Value::from(self.mana_at_level_1),
        );
        object.insert(
            "mana_per_level".to_owned(),
            Value::from(self.mana_per_level),
        );
        object.insert(
            "mana_per_energy_past_start".to_owned(),
            Value::from(self.mana_per_energy_past_start),
        );
        object.insert(
            "starting_energy".to_owned(),
            Value::from(self.starting_energy),
        );
        object.insert(
            "regular_cast_mana_cost".to_owned(),
            Value::from(self.regular_cast_mana_cost),
        );
        object.insert(
            "globe_behavior".to_owned(),
            Value::String(self.globe_behavior.as_str().to_owned()),
        );
        Value::Object(object)
    }
}

/// One level-1 basic normal opening skill rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningSkillData {
    skill: OpeningSkillId,
    name: String,
    tree: SkillTree,
    element: SkillTree,
    required_level: u64,
    max_level: u64,
    damage_per_projectile_at_level_1: u64,
    projectile_count_at_level_1: u64,
    speed_units_per_second: u64,
    radius_units: u64,
    lifetime_seconds: SourcedDecimal,
    pierce_count: u64,
    chill_seconds: Option<SourcedDecimal>,
    recharge_seconds: SourcedDecimal,
    cast_rng: CastRng,
}

const OPENING_SKILL_BASE_KEYS: &[&str] = &[
    "skill",
    "name",
    "tree",
    "element",
    "required_level",
    "max_level",
    "damage_per_projectile_at_level_1",
    "projectile_count_at_level_1",
    "speed_units_per_second",
    "radius_units",
    "lifetime_seconds",
    "pierce_count",
    "recharge_seconds",
    "cast_rng",
];
const OPENING_SKILL_CHILL_KEY: &str = "chill_seconds";

impl OpeningSkillData {
    pub fn skill(&self) -> OpeningSkillId {
        self.skill
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn tree(&self) -> SkillTree {
        self.tree
    }

    pub fn element(&self) -> SkillTree {
        self.element
    }

    pub fn required_level(&self) -> u64 {
        self.required_level
    }

    pub fn max_level(&self) -> u64 {
        self.max_level
    }

    /// Level-1 hit damage of one projectile/spark, before any gear, Energy,
    /// synergy, passive or modifier scaling.
    pub fn damage_per_projectile_at_level_1(&self) -> u64 {
        self.damage_per_projectile_at_level_1
    }

    pub fn projectile_count_at_level_1(&self) -> u64 {
        self.projectile_count_at_level_1
    }

    pub fn speed_units_per_second(&self) -> u64 {
        self.speed_units_per_second
    }

    pub fn radius_units(&self) -> u64 {
        self.radius_units
    }

    pub fn lifetime_seconds(&self) -> &SourcedDecimal {
        &self.lifetime_seconds
    }

    /// Monsters a projectile passes through before stopping at the next hit
    /// (`pierce_count = 0` stops at the first monster hit).
    pub fn pierce_count(&self) -> u64 {
        self.pierce_count
    }

    /// Chill duration in seconds for Ice Bolt; `None` for Fire Bolt and
    /// Charged Bolt, which apply no chill in the plain level-1 cast.
    pub fn chill_seconds(&self) -> Option<&SourcedDecimal> {
        self.chill_seconds.as_ref()
    }

    pub fn recharge_seconds(&self) -> &SourcedDecimal {
        &self.recharge_seconds
    }

    pub fn cast_rng(&self) -> &CastRng {
        &self.cast_rng
    }

    fn validate(&self, record_id: &str, index: usize) -> Result<(), ContentError> {
        let path = format!("record {record_id}.data.skills[{index}]");
        for (value, field) in [
            (self.required_level, "required_level"),
            (self.max_level, "max_level"),
            (
                self.damage_per_projectile_at_level_1,
                "damage_per_projectile_at_level_1",
            ),
            (
                self.projectile_count_at_level_1,
                "projectile_count_at_level_1",
            ),
            (self.speed_units_per_second, "speed_units_per_second"),
            (self.radius_units, "radius_units"),
            (self.pierce_count, "pierce_count"),
        ] {
            check_safe_uint(value, &format!("{path}.{field}"))?;
        }
        if let CastRng::ChargedBoltFanAndJitter(rng) = &self.cast_rng {
            for (value, field) in [
                (rng.fan_draws_per_spark, "fan_draws_per_spark"),
                (rng.fan_draws_at_level_1, "fan_draws_at_level_1"),
                (
                    rng.flight_draws_per_live_spark,
                    "flight_draws_per_live_spark",
                ),
                (
                    rng.flight_initial_draws_same_tick_at_level_1,
                    "flight_initial_draws_same_tick_at_level_1",
                ),
                (
                    rng.flight_approx_ticks_between_draws_at_30hz,
                    "flight_approx_ticks_between_draws_at_30hz",
                ),
            ] {
                check_safe_uint(value, &format!("{path}.cast_rng.{field}"))?;
            }
        }
        let expected = opening_skill_rule(self.skill);
        let mut fields: Vec<(&str, String, String)> = Vec::new();
        push_str_diff(&mut fields, "name", &self.name, &expected.name);
        push_str_diff(
            &mut fields,
            "tree",
            self.tree.as_str(),
            expected.tree.as_str(),
        );
        push_str_diff(
            &mut fields,
            "element",
            self.element.as_str(),
            expected.element.as_str(),
        );
        push_u64_diff(
            &mut fields,
            "required_level",
            self.required_level,
            expected.required_level,
        );
        push_u64_diff(&mut fields, "max_level", self.max_level, expected.max_level);
        push_u64_diff(
            &mut fields,
            "damage_per_projectile_at_level_1",
            self.damage_per_projectile_at_level_1,
            expected.damage_per_projectile_at_level_1,
        );
        push_u64_diff(
            &mut fields,
            "projectile_count_at_level_1",
            self.projectile_count_at_level_1,
            expected.projectile_count_at_level_1,
        );
        push_u64_diff(
            &mut fields,
            "speed_units_per_second",
            self.speed_units_per_second,
            expected.speed_units_per_second,
        );
        push_u64_diff(
            &mut fields,
            "radius_units",
            self.radius_units,
            expected.radius_units,
        );
        push_decimal_diff(
            &mut fields,
            "lifetime_seconds",
            &self.lifetime_seconds,
            &expected.lifetime_seconds,
        );
        push_u64_diff(
            &mut fields,
            "pierce_count",
            self.pierce_count,
            expected.pierce_count,
        );
        match (&self.chill_seconds, &expected.chill_seconds) {
            (Some(actual), Some(want)) => {
                push_decimal_diff(&mut fields, "chill_seconds", actual, want);
            }
            (None, None) => {}
            (Some(_), None) => fields.push((
                "chill_seconds",
                "present".to_owned(),
                "absent (no chill on this skill)".to_owned(),
            )),
            (None, Some(_)) => fields.push((
                "chill_seconds",
                "absent".to_owned(),
                "present (evidenced chill duration)".to_owned(),
            )),
        }
        push_decimal_diff(
            &mut fields,
            "recharge_seconds",
            &self.recharge_seconds,
            &expected.recharge_seconds,
        );
        if self.cast_rng != expected.cast_rng {
            fields.push((
                "cast_rng",
                format_cast_rng_diff(&self.cast_rng),
                format_cast_rng_diff(&expected.cast_rng),
            ));
        }
        if fields.is_empty() {
            Ok(())
        } else {
            let (field, actual, want) = &fields[0];
            Err(field_invalid(
                format!("{path}.{field}"),
                format!(
                    "value {actual} does not match the verified {} evidence rule {want}",
                    self.skill.display_name()
                ),
            ))
        }
    }

    fn from_object(
        object: &Map<String, Value>,
        record_id: &str,
        path: &str,
        index: usize,
    ) -> Result<Self, ContentError> {
        let skill_raw = expect_string(
            require_field(object, "skill", path)?,
            &format!("{path}.skill"),
        )?;
        let skill = OpeningSkillId::parse(skill_raw).ok_or_else(|| {
            field_invalid(
                format!("{path}.skill"),
                format!("unsupported opening skill {skill_raw:?}"),
            )
        })?;
        let has_chill = skill == OpeningSkillId::IceBolt;
        let mut allowed: Vec<&str> = OPENING_SKILL_BASE_KEYS.to_vec();
        if has_chill {
            allowed.push(OPENING_SKILL_CHILL_KEY);
        }
        let required = allowed.clone();
        check_exact_keys(object, &allowed, &required, path)?;
        let name = expect_string(
            require_field(object, "name", path)?,
            &format!("{path}.name"),
        )?
        .to_owned();
        let tree = parse_tree(
            require_field(object, "tree", path)?,
            &format!("{path}.tree"),
        )?;
        let element = parse_tree(
            require_field(object, "element", path)?,
            &format!("{path}.element"),
        )?;
        let uint = |field: &str| -> Result<u64, ContentError> {
            parse_safe_uint(
                require_field(object, field, path)?,
                &format!("{path}.{field}"),
            )
        };
        let required_level = uint("required_level")?;
        let max_level = uint("max_level")?;
        let damage_per_projectile_at_level_1 = uint("damage_per_projectile_at_level_1")?;
        let projectile_count_at_level_1 = uint("projectile_count_at_level_1")?;
        let speed_units_per_second = uint("speed_units_per_second")?;
        let radius_units = uint("radius_units")?;
        let lifetime_seconds = SourcedDecimal::parse_object(
            require_field(object, "lifetime_seconds", path)?,
            &format!("{path}.lifetime_seconds"),
        )?;
        let pierce_count = uint("pierce_count")?;
        let chill_seconds = if has_chill {
            Some(SourcedDecimal::parse_object(
                require_field(object, "chill_seconds", path)?,
                &format!("{path}.chill_seconds"),
            )?)
        } else {
            None
        };
        let recharge_seconds = SourcedDecimal::parse_object(
            require_field(object, "recharge_seconds", path)?,
            &format!("{path}.recharge_seconds"),
        )?;
        let cast_rng = CastRng::parse_object(
            require_field(object, "cast_rng", path)?,
            &format!("{path}.cast_rng"),
        )?;
        let data = Self {
            skill,
            name,
            tree,
            element,
            required_level,
            max_level,
            damage_per_projectile_at_level_1,
            projectile_count_at_level_1,
            speed_units_per_second,
            radius_units,
            lifetime_seconds,
            pierce_count,
            chill_seconds,
            recharge_seconds,
            cast_rng,
        };
        data.validate(record_id, index)?;
        Ok(data)
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "skill".to_owned(),
            Value::String(self.skill.as_str().to_owned()),
        );
        object.insert("name".to_owned(), Value::String(self.name.clone()));
        object.insert(
            "tree".to_owned(),
            Value::String(self.tree.as_str().to_owned()),
        );
        object.insert(
            "element".to_owned(),
            Value::String(self.element.as_str().to_owned()),
        );
        object.insert(
            "required_level".to_owned(),
            Value::from(self.required_level),
        );
        object.insert("max_level".to_owned(), Value::from(self.max_level));
        object.insert(
            "damage_per_projectile_at_level_1".to_owned(),
            Value::from(self.damage_per_projectile_at_level_1),
        );
        object.insert(
            "projectile_count_at_level_1".to_owned(),
            Value::from(self.projectile_count_at_level_1),
        );
        object.insert(
            "speed_units_per_second".to_owned(),
            Value::from(self.speed_units_per_second),
        );
        object.insert("radius_units".to_owned(), Value::from(self.radius_units));
        object.insert(
            "lifetime_seconds".to_owned(),
            self.lifetime_seconds.to_json_value(),
        );
        object.insert("pierce_count".to_owned(), Value::from(self.pierce_count));
        if let Some(chill) = &self.chill_seconds {
            object.insert("chill_seconds".to_owned(), chill.to_json_value());
        }
        object.insert(
            "recharge_seconds".to_owned(),
            self.recharge_seconds.to_json_value(),
        );
        object.insert("cast_rng".to_owned(), self.cast_rng.to_json_value());
        Value::Object(object)
    }
}

fn parse_tree(value: &Value, path: &str) -> Result<SkillTree, ContentError> {
    let raw = expect_string(value, path)?;
    SkillTree::parse(raw).ok_or_else(|| {
        field_invalid(
            path,
            format!("unsupported tree/element {raw:?}; expected fire, lightning or cold"),
        )
    })
}

fn format_decimal_diff(decimal: &SourcedDecimal) -> String {
    format!(
        "{}({}, double_matches={})",
        decimal.decimal(),
        decimal.evidence().as_str(),
        decimal.source_double_matches_shortest_decimal()
    )
}

fn format_cast_rng_diff(rng: &CastRng) -> String {
    match rng {
        CastRng::None => "none".to_owned(),
        CastRng::ChargedBoltFanAndJitter(_) => "charged_bolt_fan_and_jitter".to_owned(),
    }
}

fn class_context_invalid_detail(record_id: &str, detail: String) -> ContentError {
    ContentError::ClassContextInvalid {
        record_id: record_id.to_owned(),
        detail,
    }
}

fn push_str_diff(
    fields: &mut Vec<(&'static str, String, String)>,
    name: &'static str,
    actual: &str,
    wanted: &str,
) {
    if actual != wanted {
        fields.push((name, actual.to_owned(), wanted.to_owned()));
    }
}

fn push_u64_diff(
    fields: &mut Vec<(&'static str, String, String)>,
    name: &'static str,
    actual: u64,
    wanted: u64,
) {
    if actual != wanted {
        fields.push((name, actual.to_string(), wanted.to_string()));
    }
}

fn push_decimal_diff(
    fields: &mut Vec<(&'static str, String, String)>,
    name: &'static str,
    actual: &SourcedDecimal,
    wanted: &SourcedDecimal,
) {
    if actual != wanted {
        fields.push((
            name,
            format_decimal_diff(actual),
            format_decimal_diff(wanted),
        ));
    }
}

fn mismatch_or_ok(
    record_id: &str,
    kind: &str,
    fields: &[(&str, String, String)],
) -> Result<(), ContentError> {
    match fields.first() {
        None => Ok(()),
        Some((field, actual, want)) => Err(field_invalid(
            format!("record {record_id}.data.{field}"),
            format!(
                "value {actual} does not match the verified Sorceress {kind} evidence rule {want}"
            ),
        )),
    }
}

/// Class-scoped opening-skills rule (`sorceress.opening_skills`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningSkillsData {
    class_id: ClassId,
    skills: [OpeningSkillData; 3],
    target_range_units: u64,
    target_range_comparison: TargetRangeComparison,
    cast_requires_target: bool,
    collision_rule: CollisionRule,
}

const OPENING_SKILLS_KEYS: &[&str] = &[
    "class_id",
    "skills",
    "target_range_units",
    "target_range_comparison",
    "cast_requires_target",
    "collision_rule",
];

impl OpeningSkillsData {
    pub fn class_id(&self) -> &ClassId {
        &self.class_id
    }

    /// The three opening skills in canonical order: Fire Bolt, Charged Bolt,
    /// Ice Bolt.
    pub fn skills(&self) -> &[OpeningSkillData; 3] {
        &self.skills
    }

    pub fn skill(&self, skill: OpeningSkillId) -> &OpeningSkillData {
        let index = OpeningSkillId::ALL
            .iter()
            .position(|candidate| *candidate == skill)
            .expect("OpeningSkillId::ALL covers every variant");
        &self.skills[index]
    }

    pub fn target_range_units(&self) -> u64 {
        self.target_range_units
    }

    pub fn target_range_comparison(&self) -> TargetRangeComparison {
        self.target_range_comparison
    }

    pub fn cast_requires_target(&self) -> bool {
        self.cast_requires_target
    }

    pub fn collision_rule(&self) -> CollisionRule {
        self.collision_rule
    }

    pub fn validate(&self, record_id: &str) -> Result<(), ContentError> {
        let path = format!("record {record_id}.data");
        check_safe_uint(
            self.target_range_units,
            &format!("{path}.target_range_units"),
        )?;
        if self.class_id.as_str() != SORCERESS_CLASS_ID {
            return Err(class_context_invalid_detail(
                record_id,
                format!(
                    "class.opening_skills supports only the evidenced Sorceress rule; got class_id {}",
                    self.class_id.as_str()
                ),
            ));
        }
        for (index, (skill, expected_skill)) in
            self.skills.iter().zip(OpeningSkillId::ALL).enumerate()
        {
            if skill.skill() != expected_skill {
                return Err(field_invalid(
                    format!("{path}.skills[{index}].skill"),
                    format!(
                        "skills[{index}] must be {} in canonical order, got {}",
                        expected_skill.as_str(),
                        skill.skill().as_str()
                    ),
                ));
            }
            skill.validate(record_id, index)?;
        }
        if self.target_range_units != TARGET_RANGE_UNITS {
            return Err(field_invalid(
                format!("{path}.target_range_units"),
                format!(
                    "value {} does not match the verified target range {TARGET_RANGE_UNITS}",
                    self.target_range_units
                ),
            ));
        }
        if self.target_range_comparison != TargetRangeComparison::StrictlyLessThan {
            return Err(field_invalid(
                format!("{path}.target_range_comparison"),
                "target range comparison must be strictly_less_than",
            ));
        }
        if !self.cast_requires_target {
            return Err(field_invalid(
                format!("{path}.cast_requires_target"),
                "cast_requires_target must be true",
            ));
        }
        if self.collision_rule != CollisionRule::LessOrEqualSumRadii {
            return Err(field_invalid(
                format!("{path}.collision_rule"),
                "collision rule must be less_or_equal_sum_radii",
            ));
        }
        Ok(())
    }

    pub(crate) fn from_object(
        object: &Map<String, Value>,
        record_id: &str,
        path: &str,
    ) -> Result<Self, ContentError> {
        check_exact_keys(object, OPENING_SKILLS_KEYS, OPENING_SKILLS_KEYS, path)?;
        let class_id = crate::records::parse_class_id_field(object, path, record_id)?;
        let skills_array = expect_array(
            require_field(object, "skills", path)?,
            &format!("{path}.skills"),
        )?;
        if skills_array.len() != OpeningSkillId::ALL.len() {
            return Err(field_invalid(
                format!("{path}.skills"),
                format!(
                    "must contain exactly {} skills in canonical order, got {}",
                    OpeningSkillId::ALL.len(),
                    skills_array.len()
                ),
            ));
        }
        let mut skills: Vec<OpeningSkillData> = Vec::with_capacity(3);
        for (index, value) in skills_array.iter().enumerate() {
            let item_path = format!("{path}.skills[{index}]");
            let item_object = expect_object(value, &item_path)?;
            skills.push(OpeningSkillData::from_object(
                item_object,
                record_id,
                &item_path,
                index,
            )?);
        }
        let skills: [OpeningSkillData; 3] = skills
            .try_into()
            .map_err(|_| field_invalid(format!("{path}.skills"), "expected three skills"))?;
        let target_range_units = parse_safe_uint(
            require_field(object, "target_range_units", path)?,
            &format!("{path}.target_range_units"),
        )?;
        let comparison_raw = expect_string(
            require_field(object, "target_range_comparison", path)?,
            &format!("{path}.target_range_comparison"),
        )?;
        let target_range_comparison =
            TargetRangeComparison::parse(comparison_raw).ok_or_else(|| {
                field_invalid(
                    format!("{path}.target_range_comparison"),
                    format!("unsupported target range comparison {comparison_raw:?}"),
                )
            })?;
        let cast_requires_target = expect_bool(
            require_field(object, "cast_requires_target", path)?,
            &format!("{path}.cast_requires_target"),
        )?;
        let collision_raw = expect_string(
            require_field(object, "collision_rule", path)?,
            &format!("{path}.collision_rule"),
        )?;
        let collision_rule = CollisionRule::parse(collision_raw).ok_or_else(|| {
            field_invalid(
                format!("{path}.collision_rule"),
                format!("unsupported collision rule {collision_raw:?}"),
            )
        })?;
        let data = Self {
            class_id,
            skills,
            target_range_units,
            target_range_comparison,
            cast_requires_target,
            collision_rule,
        };
        data.validate(record_id)?;
        Ok(data)
    }

    pub(crate) fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "class_id".to_owned(),
            Value::String(self.class_id.as_str().to_owned()),
        );
        object.insert(
            "skills".to_owned(),
            Value::Array(
                self.skills
                    .iter()
                    .map(OpeningSkillData::to_json_value)
                    .collect(),
            ),
        );
        object.insert(
            "target_range_units".to_owned(),
            Value::from(self.target_range_units),
        );
        object.insert(
            "target_range_comparison".to_owned(),
            Value::String(self.target_range_comparison.as_str().to_owned()),
        );
        object.insert(
            "cast_requires_target".to_owned(),
            Value::Bool(self.cast_requires_target),
        );
        object.insert(
            "collision_rule".to_owned(),
            Value::String(self.collision_rule.as_str().to_owned()),
        );
        Value::Object(object)
    }
}

// ——— Verified Sorceress rule definitions ———
//
// These constructors are the typed, evidence-backed rules documented at the
// top of this module. `validate` above enforces them on every decoded record,
// and the extractors below verify the hash-checked wiki pages restate them.

fn sorceress_class_id() -> ClassId {
    ClassId::parse(SORCERESS_CLASS_ID).expect("sorceress is a valid lowercase class id")
}

pub(crate) fn sorceress_mana_rule(class_id: &ClassId) -> ClassManaData {
    ClassManaData {
        class_id: class_id.clone(),
        mana_at_level_1: 35,
        mana_per_level: 2,
        mana_per_energy_past_start: 2,
        starting_energy: 35,
        regular_cast_mana_cost: 0,
        globe_behavior: ManaGlobeBehavior::StaysFull,
    }
}

fn sourced_literal(decimal: &str) -> SourcedDecimal {
    SourcedDecimal::pinned(decimal, DecimalEvidence::SourceLiteral, true)
}

fn sourced_wiki_level_row(decimal: &str, double_matches: bool) -> SourcedDecimal {
    SourcedDecimal::pinned(decimal, DecimalEvidence::WikiLevelRow, double_matches)
}

fn sourced_ratio(decimal: &str) -> SourcedDecimal {
    SourcedDecimal::pinned(decimal, DecimalEvidence::SourceRatioExpression, false)
}

pub(crate) fn opening_skill_rule(skill: OpeningSkillId) -> OpeningSkillData {
    let (name, tree, damage, count, speed, radius, pierce, lifetime, chill, recharge, rng) =
        match skill {
            OpeningSkillId::FireBolt => (
                "Fire Bolt",
                SkillTree::Fire,
                21,
                1,
                FIRE_BOLT_SPEED_UNITS_PER_SECOND,
                5,
                0,
                sourced_literal("1.4"),
                None,
                sourced_wiki_level_row("0.85", true),
                CastRng::None,
            ),
            OpeningSkillId::ChargedBolt => (
                "Charged Bolt",
                SkillTree::Lightning,
                11,
                5,
                CHARGED_BOLT_SPEED_UNITS_PER_SECOND,
                4,
                0,
                sourced_ratio("2.744"),
                None,
                sourced_wiki_level_row("1.36", false),
                CastRng::ChargedBoltFanAndJitter(ChargedBoltRng {
                    stream: SimulationStream::SimWorld,
                    fan_draws_per_spark: 1,
                    fan_draws_at_level_1: 5,
                    fan_half_angle_radians: sourced_literal("0.6"),
                    flight_draws_per_live_spark: 1,
                    flight_initial_draws_same_tick_at_level_1: 5,
                    flight_timer_reset_seconds: sourced_literal("0.08"),
                    flight_veer_half_angle_radians: sourced_literal("0.5"),
                    flight_approx_ticks_between_draws_at_30hz: 3,
                }),
            ),
            OpeningSkillId::IceBolt => (
                "Ice Bolt",
                SkillTree::Cold,
                18,
                1,
                ICE_BOLT_SPEED_UNITS_PER_SECOND,
                5,
                1,
                sourced_literal("1.4"),
                Some(sourced_literal("1.2")),
                sourced_wiki_level_row("1.2", true),
                CastRng::None,
            ),
        };
    OpeningSkillData {
        skill,
        name: name.to_owned(),
        tree,
        element: tree,
        required_level: 1,
        max_level: 8,
        damage_per_projectile_at_level_1: damage,
        projectile_count_at_level_1: count,
        speed_units_per_second: speed,
        radius_units: radius,
        lifetime_seconds: lifetime,
        pierce_count: pierce,
        chill_seconds: chill,
        recharge_seconds: recharge,
        cast_rng: rng,
    }
}

pub(crate) fn opening_skills_rule(class_id: &ClassId) -> OpeningSkillsData {
    OpeningSkillsData {
        class_id: class_id.clone(),
        skills: [
            opening_skill_rule(OpeningSkillId::FireBolt),
            opening_skill_rule(OpeningSkillId::ChargedBolt),
            opening_skill_rule(OpeningSkillId::IceBolt),
        ],
        target_range_units: TARGET_RANGE_UNITS,
        target_range_comparison: TargetRangeComparison::StrictlyLessThan,
        cast_requires_target: true,
        collision_rule: CollisionRule::LessOrEqualSumRadii,
    }
}

// ——— Public manifest read accessors for a later verified Game constructor ———

/// Typed Sorceress initial content: bounded mana rule plus the three basic
/// normal opening skills, all validated against the evidenced rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SorceressOpeningContent<'a> {
    mana: &'a ClassManaData,
    skills: &'a OpeningSkillsData,
}

impl<'a> SorceressOpeningContent<'a> {
    pub fn mana(&self) -> &'a ClassManaData {
        self.mana
    }

    pub fn opening_skills(&self) -> &'a OpeningSkillsData {
        self.skills
    }

    pub fn fire_bolt(&self) -> &'a OpeningSkillData {
        self.skills.skill(OpeningSkillId::FireBolt)
    }

    pub fn charged_bolt(&self) -> &'a OpeningSkillData {
        self.skills.skill(OpeningSkillId::ChargedBolt)
    }

    pub fn ice_bolt(&self) -> &'a OpeningSkillData {
        self.skills.skill(OpeningSkillId::IceBolt)
    }
}

impl ContentManifest {
    fn required_typed_record(
        &self,
        record_id: &str,
        class_id: &ClassId,
    ) -> Result<&crate::records::ContentRecord, ContentError> {
        let record = self.record(record_id)?;
        if let Some(found) = record.data().class_id()
            && found != class_id
        {
            return Err(class_context_invalid_detail(
                record_id,
                format!(
                    "record data class_id {found} does not match requested class_id {class_id}"
                ),
            ));
        }
        Ok(record)
    }

    /// Validated class-scoped initial mana rule for `class_id`. Only the
    /// evidenced Sorceress record can exist; other classes fail explicitly.
    pub fn class_mana(&self, class_id: &str) -> Result<&ClassManaData, ContentError> {
        self.require_verified()?;
        let class_id = ClassId::parse(class_id)?;
        let record_id = format!("{}.{CLASS_MANA_RECORD_SUFFIX}", class_id.as_str());
        let record = self.required_typed_record(&record_id, &class_id)?;
        match record.data() {
            RecordData::ClassMana(data) => Ok(data),
            other => Err(ContentError::RecordTypeMismatch {
                record_id,
                expected: "class.initial_mana",
                found: other.record_type().as_str().to_owned(),
            }),
        }
    }

    /// Validated class-scoped opening-skills rule for `class_id`.
    pub fn opening_skills(&self, class_id: &str) -> Result<&OpeningSkillsData, ContentError> {
        self.require_verified()?;
        let class_id = ClassId::parse(class_id)?;
        let record_id = format!("{}.{CLASS_OPENING_SKILLS_RECORD_SUFFIX}", class_id.as_str());
        let record = self.required_typed_record(&record_id, &class_id)?;
        match record.data() {
            RecordData::OpeningSkills(data) => Ok(data.as_ref()),
            other => Err(ContentError::RecordTypeMismatch {
                record_id,
                expected: "class.opening_skills",
                found: other.record_type().as_str().to_owned(),
            }),
        }
    }

    /// Verified constructor accessor for the Sorceress initial mana rule and
    /// the three basic normal opening skills. Missing or non-Sorceress
    /// records fail explicitly; nothing is fabricated or defaulted.
    pub fn sorceress_opening(&self) -> Result<SorceressOpeningContent<'_>, ContentError> {
        let class_id = sorceress_class_id();
        let mana = self.class_mana(class_id.as_str())?;
        let skills = self.opening_skills(class_id.as_str())?;
        Ok(SorceressOpeningContent { mana, skills })
    }
}

// ——— Extraction from hash-verified wiki pages ———
//
// The extractors parse hash-verified pinned wiki pages with the maintained
// HTML5 DOM parser (`scraper`, see `wiki.rs`). They work on scoped DOM
// elements and complete normalized English views, never regex/first-match
// fragments; hidden comments, script/style raw text and inert template
// content are never evidence.

#[derive(Debug, Clone, Copy)]
struct WikiSource<'a> {
    id: &'a str,
    html: &'a str,
}

impl<'a> WikiSource<'a> {
    fn parse(&self) -> Result<Html, ContentError> {
        parse_evidence_document(self.html, self.id)
    }
}

/// One cell's complete normalized English view plus every English span that
/// contributed to it (document order) and any spans marked for other
/// languages. No extraction path trusts the first English span on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EnglishCell {
    text: String,
    english_spans: Vec<String>,
    other_spans: Vec<(String, String)>,
}

fn parse_english_cell(
    element: ElementRef<'_>,
    label: &str,
    context: &str,
) -> Result<EnglishCell, ContentError> {
    let rendered = render_english(element);
    if !rendered.visible {
        return Err(layout_error(
            label,
            context,
            "evidence cell/element is not visible document content (hidden raw-text/RCDATA or inert ancestor)",
        ));
    }
    if rendered.depth_exceeded {
        return Err(layout_error(
            label,
            context,
            format!("English view exceeds the explicit DOM depth bound of {MAX_DOM_DEPTH}"),
        ));
    }
    Ok(EnglishCell {
        text: rendered.text,
        english_spans: rendered.english_spans,
        other_spans: rendered.other_spans,
    })
}

fn layout_error(label: &str, context: &str, detail: impl Into<String>) -> ContentError {
    unsupported(
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        format!("{label} ({context}): {}", detail.into()),
    )
}

/// Require a single-English-value cell: exactly one English span, no bare
/// text outside it (the whole English view equals that one span).
fn require_single_english_cell(
    cell: &EnglishCell,
    label: &str,
    context: &str,
    description: &str,
) -> Result<(), ContentError> {
    if cell.english_spans.len() != 1 {
        return Err(layout_error(
            label,
            context,
            format!(
                "{description} must contain exactly one English value, found {} English values",
                cell.english_spans.len()
            ),
        ));
    }
    if cell.text != cell.english_spans[0] {
        return Err(layout_error(
            label,
            context,
            format!(
                "{description} has text outside its English value: English view {:?} differs from English span {:?}",
                cell.text, cell.english_spans[0]
            ),
        ));
    }
    Ok(())
}

/// Validate a cell against an exact full-English-view grammar with allowed
/// counts of English spans (e.g. the hero Skill cell is the two-fragment
/// `Sorceress · <tree>` grammar; single-value cells allow exactly one; bare
/// numeric cells allow zero or one).
fn require_english_cell_grammar(
    cell: &EnglishCell,
    label: &str,
    context: &str,
    description: &str,
    expected: &str,
    allowed_span_counts: &[usize],
) -> Result<(), ContentError> {
    if !allowed_span_counts.contains(&cell.english_spans.len()) {
        return Err(layout_error(
            label,
            context,
            format!(
                "{description} must contain one valid English value form (allowed English value counts {allowed_span_counts:?}), found {} English values; English view {:?}",
                cell.english_spans.len(),
                cell.text
            ),
        ));
    }
    if cell.text != expected {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{label} ({context}): {description} English text {:?} must be exactly {expected:?}",
                cell.text
            ),
        ));
    }
    Ok(())
}

/// Parse a canonical non-negative safe-integer cell: bare digits or exactly
/// one English span whose text is the whole view. Multiple English values,
/// mixed bare/English text, signs, fractions, leading zeros, NaN/Infinity or
/// unsafe integers are explicit extraction errors.
fn parse_canonical_uint_cell(
    cell: &EnglishCell,
    label: &str,
    context: &str,
    description: &str,
) -> Result<u64, ContentError> {
    match cell.english_spans.len() {
        0 => {}
        1 => {
            if cell.text != cell.english_spans[0] {
                return Err(layout_error(
                    label,
                    context,
                    format!(
                        "{description} has text outside its English value: English view {:?} differs from English span {:?}",
                        cell.text, cell.english_spans[0]
                    ),
                ));
            }
        }
        count => {
            return Err(layout_error(
                label,
                context,
                format!(
                    "{description} must contain exactly one numeric value, found {count} English values (English view {:?})",
                    cell.text
                ),
            ));
        }
    }
    let text = cell.text.as_str();
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return Err(layout_error(
            label,
            context,
            format!("{description} English text {text:?} is not a canonical non-negative integer"),
        ));
    }
    let value: u64 = text.parse().map_err(|_| {
        layout_error(
            label,
            context,
            format!("{description} number {text:?} is out of range"),
        )
    })?;
    if value > MAX_SAFE_INTEGER {
        return Err(layout_error(
            label,
            context,
            format!("{description} number {value} exceeds the safe-integer range"),
        ));
    }
    Ok(value)
}

/// Select exactly one candidate from a scoped wiki structure. Missing or
/// multiple matching structures are explicit extraction errors; callers must
/// never take the first of several applicable candidates.
fn exactly_one<T>(
    candidates: Vec<T>,
    label: &str,
    context: &str,
    description: &str,
    missing_code: &'static str,
    duplicate_code: &'static str,
) -> Result<T, ContentError> {
    let mut candidates = candidates;
    match candidates.len() {
        1 => Ok(candidates.remove(0)),
        0 => Err(unsupported(
            missing_code,
            format!("{label} ({context}): expected one {description} was not found"),
        )),
        count => Err(unsupported(
            duplicate_code,
            format!("{label} ({context}): expected exactly one {description}, found {count}"),
        )),
    }
}

fn article_node<'a>(root: ElementRef<'a>, label: &str) -> Result<ElementRef<'a>, ContentError> {
    let articles = elements_named(root, "article");
    exactly_one(
        articles,
        label,
        "page",
        "article element",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )
}

fn section_node<'a>(
    root: ElementRef<'a>,
    section_id: &str,
    label: &str,
) -> Result<ElementRef<'a>, ContentError> {
    let sections: Vec<ElementRef<'a>> = elements_named(root, "section")
        .into_iter()
        .filter(|node| node.attr("id") == Some(section_id))
        .collect();
    match sections.len() {
        1 => Ok(sections[0]),
        0 => Err(unsupported(
            "WIKI_SECTION_NOT_FOUND",
            format!("{label}: section #{section_id} was not found; page layout is unsupported"),
        )),
        _ => Err(unsupported(
            "WIKI_SECTION_AMBIGUOUS",
            format!("{label}: duplicate section #{section_id}"),
        )),
    }
}

struct WikiFact {
    label: EnglishCell,
    value: EnglishCell,
}

fn parse_facts_dl(
    dl_element: ElementRef<'_>,
    label: &str,
    context: &str,
) -> Result<Vec<WikiFact>, ContentError> {
    if !element_is_visible_evidence(dl_element) {
        return Err(layout_error(
            label,
            context,
            "facts list is not visible document content (hidden raw-text/RCDATA or inert ancestor)",
        ));
    }
    let mut facts = Vec::new();
    for child in dl_element
        .child_elements()
        .filter(|child| element_is_visible_evidence(*child))
    {
        if child.value().name() != "div" {
            return Err(layout_error(
                label,
                context,
                format!(
                    "dl.wiki-facts must contain only div fact rows, found <{}>",
                    child.value().name()
                ),
            ));
        }
        let cells: Vec<ElementRef<'_>> = child
            .child_elements()
            .filter(|cell| element_is_visible_evidence(*cell))
            .collect();
        let names: Vec<&str> = cells.iter().map(|cell| cell.value().name()).collect();
        if names != ["dt", "dd"] {
            return Err(layout_error(
                label,
                context,
                format!(
                    "fact row must contain exactly one dt and one dd in order, found {} direct child element(s) {:?}",
                    cells.len(),
                    names
                ),
            ));
        }
        facts.push(WikiFact {
            label: parse_english_cell(cells[0], label, context)?,
            value: parse_english_cell(cells[1], label, context)?,
        });
    }
    if facts.is_empty() {
        return Err(layout_error(
            label,
            context,
            "fact list contains no div fact rows",
        ));
    }
    Ok(facts)
}

fn unique_fact<'a>(
    facts: &'a [WikiFact],
    wanted: &str,
    label: &str,
    context: &str,
    missing_code: &'static str,
    duplicate_code: &'static str,
) -> Result<&'a WikiFact, ContentError> {
    let mut found: Vec<&WikiFact> = facts
        .iter()
        .filter(|fact| fact.label.text == wanted)
        .collect();
    match found.len() {
        1 => {
            let fact = found.remove(0);
            if fact.label.english_spans.len() != 1 {
                return Err(layout_error(
                    label,
                    context,
                    format!(
                        "fact label {wanted:?} must contain exactly one English value, found {} English values (English view {:?})",
                        fact.label.english_spans.len(),
                        fact.label.text
                    ),
                ));
            }
            Ok(fact)
        }
        0 => Err(unsupported(
            missing_code,
            format!("{label} ({context}): expected fact {wanted:?} was not found"),
        )),
        count => Err(unsupported(
            duplicate_code,
            format!("{label} ({context}): expected fact {wanted:?} found {count} times"),
        )),
    }
}

fn has_section_node(root: ElementRef<'_>, section_id: &str) -> bool {
    elements_named(root, "section")
        .into_iter()
        .any(|node| node.attr("id") == Some(section_id))
}

fn class_mana_source_role<'a>(
    sources: &'a [WikiSource<'a>],
    record_id: &str,
) -> Result<(WikiSource<'a>, WikiSource<'a>), ContentError> {
    if sources.len() != 2 {
        return Err(unsupported(
            "EXTRACTOR_SOURCE_ROLE_MISSING",
            format!(
                "{record_id}: class.initial_mana requires exactly 2 wiki-html sources, got {}",
                sources.len()
            ),
        ));
    }
    let mut attributes = Vec::new();
    let mut stats = Vec::new();
    for source in sources {
        let document = source.parse()?;
        let root = document.root_element();
        let is_attributes = has_section_node(root, "classes");
        let is_stats = has_section_node(root, "life-and-mana");
        match (is_attributes, is_stats) {
            (true, false) => attributes.push(*source),
            (false, true) => stats.push(*source),
            _ => {
                return Err(unsupported(
                    "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS",
                    format!(
                        "{record_id}: source {} is not a distinct attributes or stats page for class.initial_mana",
                        source.id
                    ),
                ));
            }
        }
    }
    match (attributes.len(), stats.len()) {
        (1, 1) => Ok((attributes[0], stats[0])),
        (attributes_count, stats_count) => Err(unsupported(
            if attributes_count == 0 || stats_count == 0 {
                "EXTRACTOR_SOURCE_ROLE_MISSING"
            } else {
                "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS"
            },
            format!(
                "{record_id}: class.initial_mana needs one attributes page and one stats page, got {attributes_count} attributes and {stats_count} stats",
            ),
        )),
    }
}

fn table_rows<'a>(
    table: ElementRef<'a>,
    label: &str,
    context: &str,
) -> Result<Vec<ElementRef<'a>>, ContentError> {
    if !element_is_visible_evidence(table) {
        return Err(layout_error(
            label,
            context,
            "table is not visible document content (hidden raw-text/RCDATA or inert ancestor)",
        ));
    }
    let mut rows = Vec::new();
    for child in table
        .child_elements()
        .filter(|child| element_is_visible_evidence(*child))
    {
        match child.value().name() {
            "thead" | "tbody" | "tfoot" => {
                for grand in child
                    .child_elements()
                    .filter(|grand| element_is_visible_evidence(*grand))
                {
                    if grand.value().name() != "tr" {
                        return Err(layout_error(
                            label,
                            context,
                            format!(
                                "table section must contain only tr rows, found <{}>",
                                grand.value().name()
                            ),
                        ));
                    }
                    rows.push(grand);
                }
            }
            "tr" => rows.push(child),
            other => {
                return Err(layout_error(
                    label,
                    context,
                    format!("unexpected element <{other}> directly inside table"),
                ));
            }
        }
    }
    Ok(rows)
}

fn row_cells<'a>(
    row: ElementRef<'a>,
    label: &str,
    context: &str,
) -> Result<Vec<ElementRef<'a>>, ContentError> {
    if !element_is_visible_evidence(row) {
        return Err(layout_error(
            label,
            context,
            "table row is not visible document content (hidden raw-text/RCDATA or inert ancestor)",
        ));
    }
    let mut cells = Vec::new();
    for child in row
        .child_elements()
        .filter(|child| element_is_visible_evidence(*child))
    {
        if !matches!(child.value().name(), "th" | "td") {
            return Err(layout_error(
                label,
                context,
                format!(
                    "table row must contain only th/td cells, found <{}>",
                    child.value().name()
                ),
            ));
        }
        cells.push(child);
    }
    Ok(cells)
}

fn find_class_row<'a>(
    tables: &[ElementRef<'a>],
    header_prefix: &[&str],
    class_id: &str,
    label: &str,
    context: &str,
) -> Result<Vec<ElementRef<'a>>, ContentError> {
    let mut matches: Option<Vec<Vec<ElementRef<'a>>>> = None;
    for table in tables {
        let rows = table_rows(*table, label, context)?;
        let Some(header_row) = rows.first() else {
            continue;
        };
        let header_cells = row_cells(*header_row, label, context)?;
        if header_cells.len() < header_prefix.len() {
            continue;
        }
        let mut head_ok = true;
        for (index, expected) in header_prefix.iter().enumerate() {
            let cell = parse_english_cell(header_cells[index], label, context)?;
            if cell.english_spans.len() > 1 {
                return Err(layout_error(
                    label,
                    context,
                    format!(
                        "class table header cell {index} must contain exactly one English label, found {} English values (English view {:?})",
                        cell.english_spans.len(),
                        cell.text
                    ),
                ));
            }
            if cell.english_spans.len() != 1
                || cell.text != cell.english_spans[0]
                || cell.text.to_lowercase() != expected.to_lowercase()
            {
                head_ok = false;
                break;
            }
        }
        if !head_ok {
            continue;
        }
        let mut found = Vec::new();
        for row in rows.iter().skip(1) {
            let cells = row_cells(*row, label, context)?;
            if cells.is_empty() {
                continue;
            }
            let class_cell = parse_english_cell(cells[0], label, context)?;
            if class_cell.english_spans.len() > 1 {
                return Err(layout_error(
                    label,
                    context,
                    format!(
                        "class name cell must contain exactly one English value, found {} English values (English view {:?})",
                        class_cell.english_spans.len(),
                        class_cell.text
                    ),
                ));
            }
            if class_cell.english_spans.len() == 1 && class_cell.text != class_cell.english_spans[0]
            {
                return Err(layout_error(
                    label,
                    context,
                    format!(
                        "class name cell has text outside its English value: English view {:?} differs from English span {:?}",
                        class_cell.text, class_cell.english_spans[0]
                    ),
                ));
            }
            if class_cell.text.to_lowercase() == class_id {
                found.push(cells);
            }
        }
        if !found.is_empty() {
            if matches.is_some() {
                return Err(unsupported(
                    "EXTRACTOR_ROW_AMBIGUOUS",
                    format!("{label} ({context}): multiple rows found for {class_id}"),
                ));
            }
            matches = Some(found);
        }
    }
    let Some(mut matches) = matches else {
        return Err(unsupported(
            "EXTRACTOR_ROW_NOT_FOUND",
            format!("{label} ({context}): no class row found for {class_id}"),
        ));
    };
    if matches.len() != 1 {
        return Err(unsupported(
            "EXTRACTOR_ROW_AMBIGUOUS",
            format!(
                "{label} ({context}): expected one row for {class_id}, found {}",
                matches.len()
            ),
        ));
    }
    Ok(matches.remove(0))
}

/// Extract and verify the class-scoped initial mana rule from the
/// hash-verified attributes and stats wiki pages.
pub(crate) fn extract_class_mana(
    spec: &RecordSpec,
    sources: &[(&str, &str)],
) -> Result<RecordData, ContentError> {
    let record_id = spec.id().as_str();
    let Some(class_id) = spec.class_id() else {
        return Err(unsupported(
            "EXTRACTOR_CLASS_UNSUPPORTED",
            format!("{record_id}: class.initial_mana extractor requires validated class_id args"),
        ));
    };
    if class_id.as_str() != SORCERESS_CLASS_ID {
        return Err(unsupported(
            "EXTRACTOR_CLASS_UNSUPPORTED",
            format!(
                "{record_id}: class.initial_mana is evidenced only for class_id {SORCERESS_CLASS_ID}; got {}",
                class_id.as_str()
            ),
        ));
    }
    let wiki_sources: Vec<WikiSource<'_>> = sources
        .iter()
        .map(|(id, html)| WikiSource { id, html })
        .collect();
    let (attributes_src, stats_src) = class_mana_source_role(&wiki_sources, record_id)?;
    let attributes_label = attributes_src.id;
    let attributes_document = attributes_src.parse()?;
    let attributes_root = attributes_document.root_element();
    let classes_node = section_node(attributes_root, "classes", attributes_label)?;
    let tables: Vec<ElementRef<'_>> = elements_named(classes_node, "table");

    let attribute_row = find_class_row(
        &tables,
        &["Class", "Strength", "Dexterity", "Vitality", "Energy"],
        SORCERESS_CLASS_ID,
        attributes_label,
        "class attributes table",
    )?;
    if attribute_row.len() < 5 {
        return Err(layout_error(
            attributes_label,
            "class attributes table",
            format!("attribute row has {} cells", attribute_row.len()),
        ));
    }
    let starting_energy = parse_canonical_uint_cell(
        &parse_english_cell(attribute_row[4], attributes_label, "class attributes table")?,
        attributes_label,
        "class attributes table",
        "energy cell",
    )?;

    let mana_row = find_class_row(
        &tables,
        &[
            "Class",
            "Life at level 1",
            "Life a level",
            "Life a point of Vitality",
            "Mana at level 1",
            "Mana a level",
            "Mana a point of Energy",
        ],
        SORCERESS_CLASS_ID,
        attributes_label,
        "class life/mana table",
    )?;
    if mana_row.len() < 7 {
        return Err(layout_error(
            attributes_label,
            "class life/mana table",
            format!("life/mana row has {} cells", mana_row.len()),
        ));
    }
    let mana_at_level_1 = parse_canonical_uint_cell(
        &parse_english_cell(mana_row[4], attributes_label, "class life/mana table")?,
        attributes_label,
        "class life/mana table",
        "mana at level 1 cell",
    )?;
    let mana_per_level = parse_canonical_uint_cell(
        &parse_english_cell(mana_row[5], attributes_label, "class life/mana table")?,
        attributes_label,
        "class life/mana table",
        "mana a level cell",
    )?;
    let mana_per_energy_past_start = parse_canonical_uint_cell(
        &parse_english_cell(mana_row[6], attributes_label, "class life/mana table")?,
        attributes_label,
        "class life/mana table",
        "mana a point of Energy cell",
    )?;

    // Wiki claims backing "no skill uses mana; globe stays full". Only
    // active, comment-excluded DOM text counts; hidden comments, script/style
    // or template text cannot satisfy them.
    let attributes_text = normalize_text(attributes_src.html, attributes_label)?;
    require_unique_sentence(
        &attributes_text,
        "Unlike Diablo II, Energy doesn’t power your skills with mana: no skill uses mana here.",
        attributes_label,
        "no skill uses mana here (attributes page)",
    )?;
    let stats_label = stats_src.id;
    let stats_document = stats_src.parse()?;
    let stats_root = stats_document.root_element();
    let stats_section = section_node(stats_root, "life-and-mana", stats_label)?;
    let stats_text = visible_text_of_element(stats_section);
    require_unique_sentence(
        &stats_text,
        "no skill uses mana here, so the globe stays full.",
        stats_label,
        "mana globe stays full (stats page)",
    )?;

    let expected = sorceress_mana_rule(class_id);
    let mut mismatches: Vec<(&str, String, String)> = Vec::new();
    let mut check = |field: &'static str, found: u64, wanted: u64| {
        if found != wanted {
            mismatches.push((field, found.to_string(), wanted.to_string()));
        }
    };
    check("starting_energy", starting_energy, expected.starting_energy);
    check("mana_at_level_1", mana_at_level_1, expected.mana_at_level_1);
    check("mana_per_level", mana_per_level, expected.mana_per_level);
    check(
        "mana_per_energy_past_start",
        mana_per_energy_past_start,
        expected.mana_per_energy_past_start,
    );
    if let Some((field, found, wanted)) = mismatches.first() {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{attributes_label}: class.initial_mana {field} extracted {found}, verified Sorceress evidence requires {wanted}"
            ),
        ));
    }
    Ok(RecordData::ClassMana(expected))
}

/// Full expected level-1 sentence for one opening skill, built from the
/// verified typed rule and matching the pinned wiki wording exactly.
fn opening_skill_level_one_sentence(skill: OpeningSkillId) -> String {
    let rule = opening_skill_rule(skill);
    let count = rule.projectile_count_at_level_1();
    let damage = rule.damage_per_projectile_at_level_1();
    match skill {
        OpeningSkillId::FireBolt => {
            format!("Fires {count} bolt at the nearest monsters for {damage} damage.")
        }
        OpeningSkillId::ChargedBolt => {
            format!("Fires {count} sparks of lightning for {damage} damage each.")
        }
        OpeningSkillId::IceBolt => {
            format!(
                "Fires {count} bolt of ice that pierces {} and chills, for {damage} damage.",
                rule.pierce_count()
            )
        }
    }
}

/// Parse the level-1 Recharge cell: a canonical decimal prefix followed by
/// exactly one English `s` unit span (and optionally the pinned Korean unit
/// span). Any extra English value, misplaced text or unexpected language
/// span is an explicit layout error.
fn parse_seconds_cell(
    cell_node: ElementRef<'_>,
    label: &str,
    context: &str,
) -> Result<String, ContentError> {
    if !element_is_visible_evidence(cell_node) {
        return Err(layout_error(
            label,
            context,
            "recharge cell is not visible document content (hidden raw-text/RCDATA or inert ancestor)",
        ));
    }
    let mut prefix = String::new();
    let mut saw_element = false;
    for child in cell_node.children() {
        match child.value() {
            Node::Text(text) => {
                if saw_element {
                    if !text.trim().is_empty() {
                        return Err(layout_error(
                            label,
                            context,
                            format!("recharge cell has text {:?} after its unit span", &**text),
                        ));
                    }
                } else {
                    prefix.push_str(text);
                }
            }
            Node::Element(_) => {
                if ElementRef::wrap(child)
                    .is_some_and(|element| element_is_visible_evidence(element))
                {
                    saw_element = true;
                }
            }
            Node::Comment(_) | Node::Doctype(_) | Node::ProcessingInstruction(_) => {}
            Node::Document | Node::Fragment => {}
        }
    }
    let prefix = prefix.trim();
    if prefix.is_empty() || !is_canonical_decimal(prefix) {
        return Err(layout_error(
            label,
            context,
            format!("recharge cell prefix {prefix:?} is not a canonical decimal"),
        ));
    }
    let cell = parse_english_cell(cell_node, label, context)?;
    if cell.english_spans != vec!["s".to_owned()] {
        return Err(layout_error(
            label,
            context,
            format!(
                "recharge cell English unit span must be [\"s\"], got {:?}",
                cell.english_spans
            ),
        ));
    }
    let expected_english = format!("{prefix}s");
    if cell.text != expected_english {
        return Err(layout_error(
            label,
            context,
            format!(
                "recharge cell English view {:?} must be exactly {expected_english:?}",
                cell.text
            ),
        ));
    }
    let allowed_other =
        cell.other_spans.is_empty() || cell.other_spans == vec![("ko".to_owned(), "초".to_owned())];
    if !allowed_other {
        return Err(layout_error(
            label,
            context,
            format!(
                "recharge cell has unexpected non-English spans {:?}; only the pinned Korean unit is supported",
                cell.other_spans
            ),
        ));
    }
    Ok(prefix.to_owned())
}

fn required_notes_claims(skill: OpeningSkillId) -> &'static [&'static str] {
    match skill {
        OpeningSkillId::FireBolt => &["Each bolt bursts on the first monster it hits."],
        OpeningSkillId::ChargedBolt => &[
            "Its sparks fan out toward the nearest monster and wander as they fly. It casts only with a monster in reach.",
            "Each spark stops at the first monster it hits, so a monster in front of you can take several sparks of one cast.",
            "A spark flies at 60% of a Fire Bolt’s speed, for 1.96 times as long, as Diablo II’s does.",
        ],
        OpeningSkillId::IceBolt => &[
            "Each bolt passes through the monsters it pierces, hitting and chilling each once, and stops at the next.",
        ],
    }
}

fn article_icon_name(article: ElementRef<'_>, label: &str) -> Result<String, ContentError> {
    let icons: Vec<ElementRef<'_>> = elements_named(article, "span")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-icon-l"))
        .collect();
    let icon = exactly_one(
        icons,
        label,
        "hero",
        "hero icon span (wiki-icon-l)",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    icon.attr("data-icon").map(str::to_owned).ok_or_else(|| {
        unsupported(
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            format!("{label}: skill page hero icon has no data-icon attribute"),
        )
    })
}

fn verify_skill_page(source: &WikiSource<'_>, skill: OpeningSkillId) -> Result<(), ContentError> {
    let label = source.id;
    let expected = opening_skill_rule(skill);
    let document = source.parse()?;
    let root = document.root_element();
    let article = article_node(root, label)?;
    let icon_name = article_icon_name(article, label)?;
    if icon_name != skill.display_name() {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{label}: hero data-icon {icon_name:?} does not match expected skill {} ({:?})",
                skill.as_str(),
                skill.display_name()
            ),
        ));
    }

    // Hero header facts (skill class/tree, element, required/max level):
    // exactly one div.wiki-hero in the article and exactly one applicable
    // dl.wiki-facts inside its DOM scope.
    let hero_divs: Vec<ElementRef<'_>> = elements_named(article, "div")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-hero"))
        .collect();
    let hero_div = exactly_one(
        hero_divs,
        label,
        "hero",
        "div.wiki-hero block",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    let hero_dls: Vec<ElementRef<'_>> = elements_named(hero_div, "dl")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-facts"))
        .collect();
    let hero_dl = exactly_one(
        hero_dls,
        label,
        "hero",
        "dl.wiki-facts list inside div.wiki-hero",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    let hero_facts = parse_facts_dl(hero_dl, label, "hero")?;
    let hero_skill = unique_fact(
        &hero_facts,
        "Skill",
        label,
        "hero",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    let expected_hero_skill = format!("Sorceress · {}", expected.tree().wiki_tree_label());
    require_english_cell_grammar(
        &hero_skill.value,
        label,
        "hero",
        "Skill value",
        &expected_hero_skill,
        &[2],
    )?;
    let hero_element = unique_fact(
        &hero_facts,
        "Element",
        label,
        "hero",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    require_english_cell_grammar(
        &hero_element.value,
        label,
        "hero",
        "Element value",
        expected.element().wiki_element_label(),
        &[1],
    )?;
    let hero_required = unique_fact(
        &hero_facts,
        "Required level",
        label,
        "hero",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    require_english_cell_grammar(
        &hero_required.value,
        label,
        "hero",
        "Required level value",
        &expected.required_level.to_string(),
        &[0, 1],
    )?;
    let hero_required =
        parse_canonical_uint_cell(&hero_required.value, label, "hero", "Required level value")?;
    if hero_required != expected.required_level {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{label}: hero Required level {hero_required} does not match expected {}",
                expected.required_level
            ),
        ));
    }
    let hero_max = unique_fact(
        &hero_facts,
        "Max level",
        label,
        "hero",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    require_english_cell_grammar(
        &hero_max.value,
        label,
        "hero",
        "Max level value",
        &expected.max_level.to_string(),
        &[0, 1],
    )?;
    let hero_max = parse_canonical_uint_cell(&hero_max.value, label, "hero", "Max level value")?;
    if hero_max != expected.max_level {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{label}: hero Max level {hero_max} does not match expected {}",
                expected.max_level
            ),
        ));
    }

    // "What it does" -> "At level 1" claim: unique section#what, exactly one
    // applicable dl.wiki-facts inside its DOM scope, and a single-English
    // value cell matching the full expected sentence exactly.
    let what_section = section_node(root, "what", label)?;
    let what_dls: Vec<ElementRef<'_>> = elements_named(what_section, "dl")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-facts"))
        .collect();
    let what_dl = exactly_one(
        what_dls,
        label,
        "#what",
        "dl.wiki-facts list inside section#what",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    let what_facts = parse_facts_dl(what_dl, label, "#what")?;
    let level_one_fact = unique_fact(
        &what_facts,
        "At level 1",
        label,
        "#what",
        "EXTRACTOR_CLAIM_NOT_FOUND",
        "EXTRACTOR_CLAIM_AMBIGUOUS",
    )?;
    let level_one_claim = &level_one_fact.value;
    let expected_level_one = opening_skill_level_one_sentence(skill);
    require_single_english_cell(
        level_one_claim,
        label,
        "#what At level 1",
        "At level 1 damage claim",
    )?;
    require_english_cell_grammar(
        level_one_claim,
        label,
        "#what At level 1",
        "At level 1 damage claim",
        &expected_level_one,
        &[1],
    )?;

    // "Every level" table: unique section#levels, one matching table, a
    // level-1 row whose level / statement / Recharge labels each follow the
    // strict English-cell grammar.
    let levels_section = section_node(root, "levels", label)?;
    let level_tables = elements_named(levels_section, "table");
    let header_prefix = ["level", "what it does", "recharge"];
    let mut matching_tables: Vec<Vec<ElementRef<'_>>> = Vec::new();
    for table in level_tables {
        let rows = table_rows(table, label, "#levels table")?;
        let Some(header_row) = rows.first() else {
            continue;
        };
        let header_cells = row_cells(*header_row, label, "#levels table")?;
        if header_cells.len() != header_prefix.len() {
            continue;
        }
        let mut head_ok = true;
        for (index, expected_cell) in header_prefix.iter().enumerate() {
            let cell = parse_english_cell(header_cells[index], label, "#levels table")?;
            if cell.english_spans.len() > 1 {
                return Err(layout_error(
                    label,
                    "#levels table",
                    format!(
                        "level table header cell {index} ({expected_cell}) must contain exactly one English label, found {} English values (English view {:?})",
                        cell.english_spans.len(),
                        cell.text
                    ),
                ));
            }
            if cell.english_spans.len() != 1
                || cell.text != cell.english_spans[0]
                || cell.text.to_lowercase() != *expected_cell
            {
                head_ok = false;
                break;
            }
        }
        if head_ok {
            matching_tables.push(rows);
        }
    }
    let rows = match matching_tables.len() {
        1 => matching_tables.remove(0),
        0 => {
            return Err(unsupported(
                "EXTRACTOR_ROW_NOT_FOUND",
                format!(
                    "{label}: no level table with header [Level, What it does, Recharge] was found"
                ),
            ));
        }
        count => {
            return Err(unsupported(
                "EXTRACTOR_LAYOUT_UNSUPPORTED",
                format!("{label}: {count} level tables with the expected header were found"),
            ));
        }
    };
    let mut level_one_rows: Vec<Vec<ElementRef<'_>>> = Vec::new();
    for row in rows.iter().skip(1) {
        let cells = row_cells(*row, label, "#levels table")?;
        let Some(first) = cells.first() else {
            continue;
        };
        let level_cell = parse_english_cell(*first, label, "#levels row level cell")?;
        let level = parse_canonical_uint_cell(
            &level_cell,
            label,
            "#levels row level cell",
            "level number cell",
        )?;
        if level == 1 {
            level_one_rows.push(cells);
        }
    }
    let row = match level_one_rows.len() {
        1 => level_one_rows.remove(0),
        0 => {
            return Err(unsupported(
                "EXTRACTOR_ROW_NOT_FOUND",
                format!("{label}: level 1 row was not found in the levels table"),
            ));
        }
        count => {
            return Err(unsupported(
                "EXTRACTOR_ROW_AMBIGUOUS",
                format!("{label}: expected one level 1 row, found {count}"),
            ));
        }
    };
    if row.len() < 3 {
        return Err(layout_error(
            label,
            "#levels row 1",
            format!("level 1 row has {} cells", row.len()),
        ));
    }
    let statement_cell = parse_english_cell(row[1], label, "#levels row 1")?;
    require_single_english_cell(
        &statement_cell,
        label,
        "#levels row 1",
        "level 1 damage statement cell",
    )?;
    if statement_cell.text != level_one_claim.text {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{label}: level 1 table sentence {:?} differs from #what At level 1 claim {:?}",
                statement_cell.text, level_one_claim.text
            ),
        ));
    }
    require_english_cell_grammar(
        &statement_cell,
        label,
        "#levels row 1",
        "level 1 damage statement cell",
        &expected_level_one,
        &[1],
    )?;
    let recharge_decimal = parse_seconds_cell(row[2], label, "#levels row 1 recharge")?;
    if recharge_decimal != expected.recharge_seconds().decimal() {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{label}: level 1 Recharge decimal {recharge_decimal:?} does not match verified Sorceress evidence {}",
                expected.recharge_seconds().decimal()
            ),
        ));
    }

    // "In this game" caption claims: each `<li>` is judged by its complete
    // English view, never by its first English span; browser list
    // auto-closing yields the real DOM list items.
    let notes_section = section_node(root, "notes", label)?;
    let mut note_items: Vec<EnglishCell> = Vec::new();
    for item in elements_named(notes_section, "li") {
        note_items.push(parse_english_cell(item, label, "#notes li")?);
    }
    for claim in required_notes_claims(skill) {
        let matching: Vec<&EnglishCell> = note_items
            .iter()
            .filter(|item| item.text == *claim)
            .collect();
        match matching.len() {
            1 => {
                let item = matching[0];
                if item.english_spans.len() != 1 || item.text != item.english_spans[0] {
                    return Err(layout_error(
                        label,
                        "#notes",
                        format!(
                            "expected {} evidence sentence to be exactly one English value, found {} English values (English view {:?})",
                            skill.display_name(),
                            item.english_spans.len(),
                            item.text
                        ),
                    ));
                }
            }
            0 => {
                return Err(unsupported(
                    "EXTRACTOR_CLAIM_NOT_FOUND",
                    format!(
                        "{label}: expected {} evidence sentence not found: {claim:?}",
                        skill.display_name()
                    ),
                ));
            }
            count => {
                return Err(unsupported(
                    "EXTRACTOR_CLAIM_AMBIGUOUS",
                    format!(
                        "{label}: expected {} evidence sentence found {count} times: {claim:?}",
                        skill.display_name()
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn row_name_cell(row: ElementRef<'_>, label: &str) -> Result<EnglishCell, ContentError> {
    let names: Vec<ElementRef<'_>> = elements_named(row, "span")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-row-name"))
        .collect();
    let name_node = exactly_one(
        names,
        label,
        "wiki-row",
        "wiki-row-name span",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    parse_english_cell(name_node, label, "wiki-row")
}

fn row_meta_text(row: ElementRef<'_>, label: &str) -> Result<String, ContentError> {
    let metas: Vec<ElementRef<'_>> = elements_named(row, "span")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-row-meta"))
        .collect();
    let meta_node = exactly_one(
        metas,
        label,
        "wiki-row",
        "wiki-row-meta span",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
    )?;
    let cell = parse_english_cell(meta_node, label, "wiki-row")?;
    if !cell.english_spans.is_empty() {
        return Err(layout_error(
            label,
            "wiki-row",
            format!(
                "wiki-row-meta must be a bare `Required · Max` text value, found {} English span(s) (English view {:?})",
                cell.english_spans.len(),
                cell.text
            ),
        ));
    }
    if !cell.other_spans.is_empty() {
        return Err(layout_error(
            label,
            "wiki-row",
            format!(
                "wiki-row-meta must not contain language spans, found {:?}",
                cell.other_spans
            ),
        ));
    }
    Ok(cell.text)
}

fn verify_skills_index(
    source: &WikiSource<'_>,
    expected_skills: &[OpeningSkillId; 3],
) -> Result<(), ContentError> {
    let label = source.id;
    let document = source.parse()?;
    let root = document.root_element();
    let article = article_node(root, label)?;
    let containers = elements_named(article, "div")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-trees"))
        .count();
    if containers != 1 {
        return Err(layout_error(
            label,
            "skills index",
            format!("expected one wiki-trees container, found {containers}"),
        ));
    }
    let tree_nodes: Vec<ElementRef<'_>> = elements_named(article, "div")
        .into_iter()
        .filter(|element| element_has_class(*element, "wiki-tree"))
        .collect();
    if tree_nodes.len() != 3 {
        return Err(layout_error(
            label,
            "skills index",
            format!(
                "expected three wiki-tree blocks, found {}",
                tree_nodes.len()
            ),
        ));
    }
    let mut seen_trees: Vec<SkillTree> = Vec::new();
    let mut matched_rows: Vec<(OpeningSkillId, SkillTree)> = Vec::new();
    for tree_node in tree_nodes {
        let h3_nodes = elements_named(tree_node, "h3");
        let h3_node = exactly_one(
            h3_nodes,
            label,
            "wiki-tree heading",
            "h3 heading inside wiki-tree block",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
        )?;
        let heading_cell = parse_english_cell(h3_node, label, "wiki-tree heading")?;
        require_single_english_cell(
            &heading_cell,
            label,
            "wiki-tree heading",
            "wiki-tree h3 heading",
        )?;
        let heading = heading_cell.text;
        let Some(tree) = [SkillTree::Fire, SkillTree::Lightning, SkillTree::Cold]
            .into_iter()
            .find(|tree| tree.wiki_tree_label() == heading)
        else {
            return Err(layout_error(
                label,
                "wiki-tree heading",
                format!("unsupported skill tree heading {heading:?}"),
            ));
        };
        if seen_trees.contains(&tree) {
            return Err(layout_error(
                label,
                "wiki-tree heading",
                format!("duplicate skill tree heading {heading:?}"),
            ));
        }
        seen_trees.push(tree);
        for row in elements_named(tree_node, "a")
            .into_iter()
            .filter(|element| element_has_class(*element, "wiki-row"))
        {
            // Unrelated skill rows (evolutions and later skills) may carry
            // legitimate extra badge spans (`Fire Ball` + `Evolution`); they
            // are mapped by their complete English view and skipped unless
            // they are one of the three opening skills. Matched opening rows
            // must then be exactly one English value.
            let name_cell = row_name_cell(row, label)?;
            let name = name_cell.text.clone();
            let Some(skill) = OpeningSkillId::ALL
                .iter()
                .copied()
                .find(|skill| skill.display_name() == name)
            else {
                continue;
            };
            if !expected_skills.contains(&skill) {
                continue;
            }
            require_single_english_cell(&name_cell, label, "wiki-row", "wiki-row-name")?;
            // Meta "Required · Max".
            let meta = row_meta_text(row, label)?;
            let (required_raw, max_raw) = meta.split_once('·').ok_or_else(|| {
                layout_error(
                    label,
                    "wiki-row",
                    format!("skill row meta {meta:?} is missing the level separator"),
                )
            })?;
            let required_level =
                parse_required_u64_text(required_raw.trim(), label, "row required level")?;
            let max_level = parse_required_u64_text(max_raw.trim(), label, "row max level")?;
            let expected = opening_skill_rule(skill);
            if required_level != expected.required_level || max_level != expected.max_level {
                return Err(unsupported(
                    "EXTRACTOR_VALUE_MISMATCH",
                    format!(
                        "{label}: {} row levels {required_level} · {max_level} do not match verified {} · {}",
                        skill.display_name(),
                        expected.required_level,
                        expected.max_level
                    ),
                ));
            }
            let Some(href) = row.attr("href") else {
                return Err(layout_error(
                    label,
                    "wiki-row",
                    format!("{} row has no href", skill.display_name()),
                ));
            };
            let expected_href_suffix = format!("skills/sorceress/{}/", skill.wiki_slug());
            if !href.ends_with(&expected_href_suffix) {
                return Err(unsupported(
                    "EXTRACTOR_VALUE_MISMATCH",
                    format!(
                        "{label}: {} row href {href:?} does not end with {expected_href_suffix:?}",
                        skill.display_name()
                    ),
                ));
            }
            matched_rows.push((skill, tree));
        }
    }
    for skill in expected_skills {
        let expected = opening_skill_rule(*skill);
        let rows: Vec<&(OpeningSkillId, SkillTree)> = matched_rows
            .iter()
            .filter(|(found, _)| *found == *skill)
            .collect();
        match rows.len() {
            1 => {
                if rows[0].1 != expected.tree() {
                    return Err(unsupported(
                        "EXTRACTOR_VALUE_MISMATCH",
                        format!(
                            "{label}: {} is listed under tree {} but verified evidence places it under {}",
                            skill.display_name(),
                            rows[0].1.as_str(),
                            expected.tree().as_str()
                        ),
                    ));
                }
            }
            0 => {
                return Err(unsupported(
                    "EXTRACTOR_ROW_NOT_FOUND",
                    format!("{label}: no skill row found for {}", skill.display_name()),
                ));
            }
            count => {
                return Err(unsupported(
                    "EXTRACTOR_ROW_AMBIGUOUS",
                    format!(
                        "{label}: multiple rows found for {}, count {count}",
                        skill.display_name()
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn parse_required_u64_text(value: &str, label: &str, context: &str) -> Result<u64, ContentError> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return Err(layout_error(
            label,
            context,
            format!("{value:?} is not a canonical non-negative integer"),
        ));
    }
    let parsed: u64 = value
        .parse()
        .map_err(|_| layout_error(label, context, format!("{value:?} is out of range")))?;
    if parsed > MAX_SAFE_INTEGER {
        return Err(layout_error(
            label,
            context,
            format!("value {parsed} exceeds the safe-integer range"),
        ));
    }
    Ok(parsed)
}

/// Extract and verify the class-scoped Sorceress opening-skills rule from
/// the hash-verified skills index page and the three skill pages.
pub(crate) fn extract_opening_skills(
    spec: &RecordSpec,
    sources: &[(&str, &str)],
) -> Result<RecordData, ContentError> {
    let record_id = spec.id().as_str();
    let Some(class_id) = spec.class_id() else {
        return Err(unsupported(
            "EXTRACTOR_CLASS_UNSUPPORTED",
            format!("{record_id}: class.opening_skills extractor requires validated class_id args"),
        ));
    };
    if class_id.as_str() != SORCERESS_CLASS_ID {
        return Err(unsupported(
            "EXTRACTOR_CLASS_UNSUPPORTED",
            format!(
                "{record_id}: class.opening_skills is evidenced only for class_id {SORCERESS_CLASS_ID}; got {}",
                class_id.as_str()
            ),
        ));
    }
    if sources.len() != 4 {
        return Err(unsupported(
            "EXTRACTOR_SOURCE_ROLE_MISSING",
            format!(
                "{record_id}: class.opening_skills requires exactly 4 wiki-html sources (skills index plus three skill pages), got {}",
                sources.len()
            ),
        ));
    }
    let wiki_sources: Vec<WikiSource<'_>> = sources
        .iter()
        .map(|(id, html)| WikiSource { id, html })
        .collect();
    let mut index_pages: Vec<WikiSource<'_>> = Vec::new();
    let mut skill_pages: Vec<WikiSource<'_>> = Vec::new();
    for source in &wiki_sources {
        let document = source.parse()?;
        let root = document.root_element();
        let article = article_node(root, source.id)?;
        let has_trees = elements_named(article, "div")
            .into_iter()
            .any(|element| element_has_class(element, "wiki-trees"));
        let has_skill_sections = ["what", "levels", "notes"]
            .iter()
            .all(|section_id| has_section_node(root, section_id));
        match (has_trees, has_skill_sections) {
            (true, false) => index_pages.push(*source),
            (false, true) => skill_pages.push(*source),
            _ => {
                return Err(unsupported(
                    "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS",
                    format!(
                        "{record_id}: source {} is not a distinct Sorceress skills index page or skill page for class.opening_skills",
                        source.id
                    ),
                ));
            }
        }
    }
    if index_pages.len() != 1 || skill_pages.len() != 3 {
        return Err(unsupported(
            "EXTRACTOR_SOURCE_ROLE_MISSING",
            format!(
                "{record_id}: class.opening_skills requires one skills index page and three skill pages, got {} index and {} skill pages",
                index_pages.len(),
                skill_pages.len()
            ),
        ));
    }
    let index = index_pages[0];
    verify_skills_index(&index, &OpeningSkillId::ALL)?;

    // Map each skill page to its expected skill via the hero icon name; every
    // expected skill must appear exactly once and no unknown skill may appear.
    let mut pages: Vec<(OpeningSkillId, WikiSource<'_>)> = Vec::new();
    for page in &skill_pages {
        let document = page.parse()?;
        let root = document.root_element();
        let article = article_node(root, page.id)?;
        let icon_name = article_icon_name(article, page.id)?;
        let Some(skill) = OpeningSkillId::ALL
            .iter()
            .copied()
            .find(|skill| skill.display_name() == icon_name)
        else {
            return Err(unsupported(
                "EXTRACTOR_LAYOUT_UNSUPPORTED",
                format!(
                    "{record_id}: skill page {} has unsupported hero icon {icon_name:?}",
                    page.id
                ),
            ));
        };
        if pages.iter().any(|(found, _)| *found == skill) {
            return Err(unsupported(
                "EXTRACTOR_SOURCE_ROLE_AMBIGUOUS",
                format!(
                    "{record_id}: more than one skill page found for {}",
                    skill.display_name()
                ),
            ));
        }
        pages.push((skill, *page));
    }
    for skill in OpeningSkillId::ALL {
        let Some((_, page)) = pages.iter().find(|(found, _)| *found == skill) else {
            return Err(unsupported(
                "EXTRACTOR_SOURCE_ROLE_MISSING",
                format!(
                    "{record_id}: no skill page found for {}",
                    skill.display_name()
                ),
            ));
        };
        verify_skill_page(page, skill)?;
    }
    // Verify the documented cross-skill relations stated by the Charged Bolt
    // wiki caption and encoded in the source constants (60% speed, 1.96x
    // lifetime): Fire Bolt 420 * 60 / 100 == 252; 1.4 * 1.96 == 2.744.
    let fire = opening_skill_rule(OpeningSkillId::FireBolt);
    let charged = opening_skill_rule(OpeningSkillId::ChargedBolt);
    if charged.speed_units_per_second * 100 != fire.speed_units_per_second * 60 {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{record_id}: charged bolt speed {} is not 60% of fire bolt speed {}",
                charged.speed_units_per_second, fire.speed_units_per_second
            ),
        ));
    }
    let nominal_to_milli = |decimal: &str| -> Option<u64> {
        let (integer, fraction) = decimal.split_once('.').unwrap_or((decimal, ""));
        let int_value: u64 = integer.parse().ok()?;
        let mut fraction_digits = fraction.to_owned();
        while fraction_digits.len() < 3 {
            fraction_digits.push('0');
        }
        if fraction_digits.len() != 3 {
            return None;
        }
        let frac_value: u64 = fraction_digits.parse().ok()?;
        Some(int_value * 1000 + frac_value)
    };
    let fire_life_milli = nominal_to_milli(fire.lifetime_seconds().decimal())
        .ok_or_else(|| unsupported("EXTRACTOR_VALUE_MISMATCH", "non-milli fire lifetime"))?;
    let charged_life_milli = nominal_to_milli(charged.lifetime_seconds().decimal())
        .ok_or_else(|| unsupported("EXTRACTOR_VALUE_MISMATCH", "non-milli charged lifetime"))?;
    if charged_life_milli * 100 != fire_life_milli * 196 {
        return Err(unsupported(
            "EXTRACTOR_VALUE_MISMATCH",
            format!(
                "{record_id}: charged bolt lifetime {} is not 1.96 times fire bolt lifetime {}",
                charged.lifetime_seconds().decimal(),
                fire.lifetime_seconds().decimal()
            ),
        ));
    }
    Ok(RecordData::OpeningSkills(Box::new(opening_skills_rule(
        class_id,
    ))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse_data(
        record_type: crate::records::RecordType,
        value: &Value,
        id: &str,
    ) -> Result<RecordData, ContentError> {
        RecordData::from_json_value(record_type, value, id, "records[0].data")
    }

    #[test]
    fn canonical_decimal_policy_rejects_non_finite_and_non_canonical_forms() {
        for good in [
            "0", "1", "35", "0.85", "1.4", "1.36", "2.744", "0.08", "0.6", "0.5", "1.2",
        ] {
            assert!(is_canonical_decimal(good), "{good} should be canonical");
        }
        for bad in [
            "",
            "-1",
            "+1",
            "1.",
            ".5",
            "00",
            "01.5",
            "1.0",
            "1.20",
            "1e3",
            "1E3",
            "NaN",
            "nan",
            "Infinity",
            "-Infinity",
            " 1",
            "1 ",
            "1,2",
            "0x10",
            "1.2.3",
        ] {
            assert!(!is_canonical_decimal(bad), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn sourced_decimal_rejects_unknown_keys_and_wrong_types() {
        let good = json!({
            "decimal": "1.36",
            "evidence": "wiki_level_row",
            "source_double_matches_shortest_decimal": false
        });
        assert!(SourcedDecimal::parse_object(&good, "d").is_ok());
        let unknown = json!({
            "decimal": "1.36",
            "evidence": "wiki_level_row",
            "source_double_matches_shortest_decimal": false,
            "extra": 1
        });
        assert_eq!(
            SourcedDecimal::parse_object(&unknown, "d")
                .unwrap_err()
                .code(),
            "UNKNOWN_FIELD"
        );
        let number = json!({
            "decimal": 1.36,
            "evidence": "wiki_level_row",
            "source_double_matches_shortest_decimal": false
        });
        assert_eq!(
            SourcedDecimal::parse_object(&number, "d")
                .unwrap_err()
                .code(),
            "FIELD_INVALID"
        );
        let inf = json!({
            "decimal": "Infinity",
            "evidence": "wiki_level_row",
            "source_double_matches_shortest_decimal": false
        });
        assert_eq!(
            SourcedDecimal::parse_object(&inf, "d").unwrap_err().code(),
            "FIELD_INVALID"
        );
    }

    #[test]
    fn sorceress_rules_match_verified_evidence_values() {
        let class_id = sorceress_class_id();
        let mana = sorceress_mana_rule(&class_id);
        assert_eq!(mana.mana_at_level_1(), 35);
        assert_eq!(mana.mana_per_level(), 2);
        assert_eq!(mana.mana_per_energy_past_start(), 2);
        assert_eq!(mana.starting_energy(), 35);
        assert_eq!(mana.regular_cast_mana_cost(), 0);
        assert_eq!(mana.globe_behavior(), ManaGlobeBehavior::StaysFull);
        assert!(mana.validate("sorceress.initial_mana").is_ok());

        // +2 per level and +2 per Energy past the starting 35 (not +35
        // again): the starting 35 Energy is included in the level-1 mana.
        let max_mana = |level: u64, energy: u64| -> u64 {
            let above_start = energy.saturating_sub(mana.starting_energy());
            mana.mana_at_level_1()
                + (level - 1) * mana.mana_per_level()
                + above_start * mana.mana_per_energy_past_start()
        };
        assert_eq!(max_mana(1, 35), 35);
        assert_eq!(max_mana(2, 35), 37);
        assert_eq!(max_mana(1, 36), 37);
        assert_eq!(max_mana(1, 34), 35);

        let skills = opening_skills_rule(&class_id);
        assert_eq!(skills.target_range_units(), 450);
        assert_eq!(
            skills.target_range_comparison(),
            TargetRangeComparison::StrictlyLessThan
        );
        assert!(skills.cast_requires_target());
        assert_eq!(skills.collision_rule(), CollisionRule::LessOrEqualSumRadii);

        let fire = skills.skill(OpeningSkillId::FireBolt);
        assert_eq!(fire.name(), "Fire Bolt");
        assert_eq!(fire.tree(), SkillTree::Fire);
        assert_eq!(fire.element(), SkillTree::Fire);
        assert_eq!(fire.required_level(), 1);
        assert_eq!(fire.max_level(), 8);
        assert_eq!(fire.damage_per_projectile_at_level_1(), 21);
        assert_eq!(fire.projectile_count_at_level_1(), 1);
        assert_eq!(fire.speed_units_per_second(), 420);
        assert_eq!(fire.radius_units(), 5);
        assert_eq!(fire.lifetime_seconds().decimal(), "1.4");
        assert_eq!(
            fire.lifetime_seconds().evidence(),
            DecimalEvidence::SourceLiteral
        );
        assert!(
            fire.lifetime_seconds()
                .source_double_matches_shortest_decimal()
        );
        assert_eq!(fire.pierce_count(), 0);
        assert!(fire.chill_seconds().is_none());
        assert_eq!(fire.recharge_seconds().decimal(), "0.85");
        assert_eq!(
            fire.recharge_seconds().evidence(),
            DecimalEvidence::WikiLevelRow
        );
        assert!(
            fire.recharge_seconds()
                .source_double_matches_shortest_decimal()
        );
        assert_eq!(fire.cast_rng(), &CastRng::None);

        let charged = skills.skill(OpeningSkillId::ChargedBolt);
        assert_eq!(charged.name(), "Charged Bolt");
        assert_eq!(charged.tree(), SkillTree::Lightning);
        assert_eq!(charged.element(), SkillTree::Lightning);
        assert_eq!(charged.damage_per_projectile_at_level_1(), 11);
        assert_eq!(charged.projectile_count_at_level_1(), 5);
        assert_eq!(charged.speed_units_per_second(), 252);
        assert_eq!(charged.radius_units(), 4);
        assert_eq!(charged.lifetime_seconds().decimal(), "2.744");
        assert_eq!(
            charged.lifetime_seconds().evidence(),
            DecimalEvidence::SourceRatioExpression
        );
        assert!(
            !charged
                .lifetime_seconds()
                .source_double_matches_shortest_decimal()
        );
        assert_eq!(charged.pierce_count(), 0);
        assert!(charged.chill_seconds().is_none());
        assert_eq!(charged.recharge_seconds().decimal(), "1.36");
        assert_eq!(
            charged.recharge_seconds().evidence(),
            DecimalEvidence::WikiLevelRow
        );
        assert!(
            !charged
                .recharge_seconds()
                .source_double_matches_shortest_decimal()
        );
        match charged.cast_rng() {
            CastRng::ChargedBoltFanAndJitter(rng) => {
                assert_eq!(rng.stream(), SimulationStream::SimWorld);
                assert_eq!(rng.fan_draws_per_spark(), 1);
                assert_eq!(rng.fan_draws_at_level_1(), 5);
                assert_eq!(rng.fan_half_angle_radians().decimal(), "0.6");
                assert_eq!(rng.flight_draws_per_live_spark(), 1);
                assert_eq!(rng.flight_initial_draws_same_tick_at_level_1(), 5);
                assert_eq!(rng.flight_timer_reset_seconds().decimal(), "0.08");
                assert_eq!(rng.flight_veer_half_angle_radians().decimal(), "0.5");
                assert_eq!(rng.flight_approx_ticks_between_draws_at_30hz(), 3);
            }
            other => panic!("unexpected charged bolt rng {other:?}"),
        }

        let ice = skills.skill(OpeningSkillId::IceBolt);
        assert_eq!(ice.name(), "Ice Bolt");
        assert_eq!(ice.tree(), SkillTree::Cold);
        assert_eq!(ice.damage_per_projectile_at_level_1(), 18);
        assert_eq!(ice.projectile_count_at_level_1(), 1);
        assert_eq!(ice.speed_units_per_second(), 320);
        assert_eq!(ice.radius_units(), 5);
        assert_eq!(ice.lifetime_seconds().decimal(), "1.4");
        assert_eq!(ice.pierce_count(), 1);
        assert_eq!(
            ice.chill_seconds().map(SourcedDecimal::decimal),
            Some("1.2")
        );
        assert_eq!(ice.recharge_seconds().decimal(), "1.2");
        assert!(
            ice.recharge_seconds()
                .source_double_matches_shortest_decimal()
        );
        assert_eq!(ice.cast_rng(), &CastRng::None);
        assert!(skills.validate("sorceress.opening_skills").is_ok());
    }

    #[test]
    fn cross_skill_relations_match_charged_bolt_caption() {
        assert_eq!(420 * 60 / 100, 252);
        assert_eq!(
            FIRE_BOLT_SPEED_UNITS_PER_SECOND * 60,
            CHARGED_BOLT_SPEED_UNITS_PER_SECOND * 100
        );
        // 1.4 * 1.96 = 2.744 exactly in thousandths.
        assert_eq!(1400 * 196, 2744 * 100);
        // JS double expressions differ from nominal decimals in the two
        // marked cases (documented in the module precision note).
        assert_ne!(num_shortest(0.85_f64 * 4.0 / 2.5), "1.36");
        assert_ne!(num_shortest(1.4_f64 * 98.0 / 50.0), "2.744");
        assert_eq!(num_shortest(0.85_f64), "0.85");
        assert_eq!(num_shortest(1.2_f64), "1.2");
        assert_eq!(num_shortest(1.4_f64), "1.4");
        assert_eq!(num_shortest(0.08_f64), "0.08");
    }

    fn num_shortest(value: f64) -> String {
        crate::canonical::format_finite_json_number(value).expect("finite test double")
    }

    #[test]
    fn mana_codec_rejects_wrong_numbers_unknown_fields_and_unsafe_values() {
        let rule = sorceress_mana_rule(&sorceress_class_id());
        let good = rule.to_json_value();
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &good,
                "sorceress.initial_mana"
            )
            .unwrap(),
            RecordData::ClassMana(rule.clone())
        );

        let mut wrong = good.clone();
        wrong["mana_at_level_1"] = json!(36);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &wrong,
                "sorceress.initial_mana"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        // +35 again (energy double-count) is rejected.
        let mut double_count = good.clone();
        double_count["mana_per_energy_past_start"] = json!(70);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &double_count,
                "sorceress.initial_mana"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        let mut unknown = good.clone();
        unknown["extra"] = json!(1);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &unknown,
                "sorceress.initial_mana"
            )
            .unwrap_err()
            .code(),
            "UNKNOWN_FIELD"
        );

        let mut class = good.clone();
        class["class_id"] = json!("barbarian");
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &class,
                "barbarian.mana"
            )
            .unwrap_err()
            .code(),
            "CLASS_CONTEXT_INVALID"
        );

        let mut unsafe_number = good.clone();
        unsafe_number["mana_at_level_1"] = json!(9_007_199_254_740_992_u64);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &unsafe_number,
                "sorceress.initial_mana"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        let mut fractional = good;
        fractional["mana_at_level_1"] = json!(35.5);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassMana,
                &fractional,
                "sorceress.initial_mana"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );
    }

    #[test]
    fn opening_skills_codec_round_trips_and_rejects_wrong_skill_numbers() {
        let class_id = sorceress_class_id();
        let rule = opening_skills_rule(&class_id);
        let good = rule.to_json_value();
        let parsed = parse_data(
            crate::records::RecordType::ClassOpeningSkills,
            &good,
            "sorceress.opening_skills",
        )
        .unwrap();
        assert_eq!(parsed, RecordData::OpeningSkills(Box::new(rule.clone())));

        // Charged Bolt damage swapped with Fire Bolt damage.
        let mut wrong_damage = good.clone();
        wrong_damage["skills"][1]["damage_per_projectile_at_level_1"] = json!(21);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &wrong_damage,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        // Wrong charge speed (not 60% of Fire Bolt speed).
        let mut wrong_speed = good.clone();
        wrong_speed["skills"][1]["speed_units_per_second"] = json!(260);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &wrong_speed,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        // Fire Bolt must not carry chill_seconds.
        let mut fire_chill = good.clone();
        fire_chill["skills"][0]["chill_seconds"] = good["skills"][2]["chill_seconds"].clone();
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &fire_chill,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "UNKNOWN_FIELD"
        );

        // Charged Bolt must not claim no RNG.
        let mut charged_no_rng = good.clone();
        charged_no_rng["skills"][1]["cast_rng"] = json!({"kind": "none"});
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &charged_no_rng,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        // Reordered skills array is rejected.
        let mut reordered = good.clone();
        let first = reordered["skills"][0].clone();
        let second = reordered["skills"][1].clone();
        reordered["skills"][0] = second;
        reordered["skills"][1] = first;
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &reordered,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );

        // Target/collision rules are exact.
        let mut wrong_range = good.clone();
        wrong_range["target_range_units"] = json!(451);
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &wrong_range,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );
        let mut wrong_collision = good;
        wrong_collision["collision_rule"] = json!("strictly_less_than_sum_radii");
        assert_eq!(
            parse_data(
                crate::records::RecordType::ClassOpeningSkills,
                &wrong_collision,
                "sorceress.opening_skills"
            )
            .unwrap_err()
            .code(),
            "FIELD_INVALID"
        );
    }

    #[test]
    fn non_finite_and_float_json_decimals_are_rejected_by_text_and_value_paths() {
        let text = "{\"decimal\": \"NaN\", \"evidence\": \"source_literal\", \"source_double_matches_shortest_decimal\": true}";
        let value = crate::canonical::parse_strict_json(text).unwrap();
        assert_eq!(
            SourcedDecimal::parse_object(&value, "d")
                .unwrap_err()
                .code(),
            "FIELD_INVALID"
        );
        // serde_json cannot represent NaN/Infinity as JSON numbers at all.
        assert!(crate::canonical::parse_strict_json("{\"x\": NaN}").is_err());
        assert!(crate::canonical::parse_strict_json("{\"x\": Infinity}").is_err());
    }
}
