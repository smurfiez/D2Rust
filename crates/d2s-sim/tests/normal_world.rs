#![cfg(not(target_arch = "wasm32"))]
#![allow(dead_code)]

//! End-to-end tests for the bounded, staged-fixture Normal combat world composition.
//!
//! Until the integration parent registers `pub mod normal_world;` in `d2s-sim/src/lib.rs`,
//! the production source is included by path and `crate::<sibling>` binds to the already
//! compiled public `d2s_sim` sibling modules (the real types, not duplicated copies).
//! Every test consumes verified manifests from memory; the opt-in real snapshot path
//! (`D2RUST_ENCOUNTER_SNAPSHOT_DIR` / `D2RUST_ENCOUNTER_KIT_JSON`) reads the pinned local
//! snapshot strictly read-only, while the always-on path uses committed fixture-shaped
//! snapshot JSON through the same `d2s-content` encounter importer (identical real rows).

pub mod monster {
    pub use d2s_sim::monster::*;
}
pub mod skill_casts {
    pub use d2s_sim::skill_casts::*;
}
pub mod projectiles {
    pub use d2s_sim::projectiles::*;
}
pub mod pickups {
    pub use d2s_sim::pickups::*;
}
pub mod rng {
    pub use d2s_sim::rng::*;
}
pub mod game {
    pub use d2s_sim::game::*;
}
pub mod ids {
    pub use d2s_sim::ids::*;
}
pub mod movement {
    pub use d2s_sim::movement::*;
}
pub mod opening {
    pub use d2s_sim::opening::*;
}
pub mod cooldown {
    pub use d2s_sim::cooldown::*;
}

#[path = "../src/normal_world.rs"]
mod normal_world;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use d2s_content::encounter::{
    ENCOUNTER_EXTRACTOR, ENCOUNTER_INPUT_SCHEMA, ENCOUNTER_RECORD_ID, ENCOUNTER_RECORD_TYPE,
    ENCOUNTER_SCOPE, EncounterSliceManifest, MemoryEncounterProvider, SOURCE_HEROES,
    SOURCE_KIT_DESCRIPTOR, SOURCE_MONSTER_CATALOG, SOURCE_TIMINGS, URI_HEROES, URI_KIT_DESCRIPTOR,
    URI_MONSTER_CATALOG, URI_TIMINGS, import_normal_opening_encounter_text,
};
use d2s_content::{ContentManifest, canonical_json, sha256_hex};
use d2s_model::ContentVersion;
use d2s_model::geometry::{Turn, UnitVector, WorldCoord, WorldPoint};
use d2s_sim::game::NormalProfileIdentity;
use d2s_sim::ids::{FoeId, MAX_SAFE_INTEGER, TIME_UNITS_PER_SECOND, Tick};
use d2s_sim::monster::{
    AttackMode, HealthHalf, MonsterId, MonsterKind, MonsterMode, MonsterTickEvent,
};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::pickups::{ExperienceGemStore, ExperienceProgress, GemId, PickupError};
use d2s_sim::projectiles::{CHARGED_BOLT_JITTER, ProjectileError, ProjectileId};
use d2s_sim::rng::{RngError, RngStreams, SimRandom};
use d2s_sim::skill_casts::{Element, SkillKind, SkillRules};
use serde_json::{Value, json};

use normal_world::*;

const REAL_BASE_MANIFEST: &str = r#"{"content_hash":"30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893","records":[{"data":{"hand_size":3,"one_per_tree":true,"tree_count":3},"id":"run.first_hand","record_hash":"2ed17623d7736312f91f7105c5c94baeebcd5dff88035dc2e08d2ae3cfb46302","source_refs":["wiki.a-run","wiki.skill-systems"],"type":"run.first_hand"},{"data":{"learned_skill_count":0},"id":"run.initial_skills","record_hash":"f330804f631e5430713c60fa7977374a05e7aa2e96b10856ce562d86ca4a1ea0","source_refs":["wiki.a-run","wiki.skill-systems"],"type":"run.initial_skills"},{"data":{"class_id":"sorceress","dexterity":25,"energy":35,"strength":10,"vitality":10},"id":"sorceress.base_attributes","record_hash":"0edfb24ab2b08354377b5019cd27b71942c4870310c61030390c9a0db81f7b11","source_refs":["wiki.attributes"],"type":"class.base_attributes"},{"data":{"class_id":"sorceress","max_life":80},"id":"sorceress.starting_life","record_hash":"f408a7f2aea4813281b1589a08dbcbad0f3561fda13e9736b131973a6fa03841","source_refs":["wiki.attributes"],"type":"class.starting_life"}],"reference":{"build":"20261224.1","commit":"b9cdbd537","kit_id":"20261224.1-b9cdbd537-2cb7169d4143","kit_sha256":"2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98","product":"D2 Survivors"},"schema":"d2rust.content/1","sources":[{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":171457,"id":"wiki.a-run","kind":"wiki-html","sha256":"29c84faf7e165821693a2d44105e51e2e1140bb1737ade0c5837c7749cd657d6","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/a-run/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":84299,"id":"wiki.attributes","kind":"wiki-html","sha256":"363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":135161,"id":"wiki.skill-systems","kind":"wiki-html","sha256":"8df149d59cd756bded1d17cce9cddb66d28b968318934f32ce692350163d725f","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html"}]}"#;
const REAL_OPENING_MANIFEST: &str = r#"{"content_hash":"f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738","records":[{"data":{"class_id":"sorceress","globe_behavior":"stays_full","mana_at_level_1":35,"mana_per_energy_past_start":2,"mana_per_level":2,"regular_cast_mana_cost":0,"starting_energy":35},"id":"sorceress.initial_mana","record_hash":"e6c699c80a98704dad593161ec97653db4155d8056401d429a63f4f202c5a7c7","source_refs":["wiki.attributes","wiki.stats"],"type":"class.initial_mana"},{"data":{"cast_requires_target":true,"class_id":"sorceress","collision_rule":"less_or_equal_sum_radii","skills":[{"cast_rng":{"kind":"none"},"damage_per_projectile_at_level_1":21,"element":"fire","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Fire Bolt","pierce_count":0,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"0.85","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"fire_bolt","speed_units_per_second":420,"tree":"fire"},{"cast_rng":{"fan_draws_at_level_1":5,"fan_draws_per_spark":1,"fan_half_angle_radians":{"decimal":"0.6","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_approx_ticks_between_draws_at_30hz":3,"flight_draws_per_live_spark":1,"flight_initial_draws_same_tick_at_level_1":5,"flight_timer_reset_seconds":{"decimal":"0.08","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_veer_half_angle_radians":{"decimal":"0.5","evidence":"source_literal","source_double_matches_shortest_decimal":true},"kind":"charged_bolt_fan_and_jitter","stream":"sim.world"},"damage_per_projectile_at_level_1":11,"element":"lightning","lifetime_seconds":{"decimal":"2.744","evidence":"source_ratio_expression","source_double_matches_shortest_decimal":false},"max_level":8,"name":"Charged Bolt","pierce_count":0,"projectile_count_at_level_1":5,"radius_units":4,"recharge_seconds":{"decimal":"1.36","evidence":"wiki_level_row","source_double_matches_shortest_decimal":false},"required_level":1,"skill":"charged_bolt","speed_units_per_second":252,"tree":"lightning"},{"cast_rng":{"kind":"none"},"chill_seconds":{"decimal":"1.2","evidence":"source_literal","source_double_matches_shortest_decimal":true},"damage_per_projectile_at_level_1":18,"element":"cold","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Ice Bolt","pierce_count":1,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"1.2","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"ice_bolt","speed_units_per_second":320,"tree":"cold"}],"target_range_comparison":"strictly_less_than","target_range_units":450},"id":"sorceress.opening_skills","record_hash":"68b7d0b973b28b521318ea1e61f948ed27c649f56d45111dce2df789cb85d6f1","source_refs":["wiki.charged-bolt","wiki.fire-bolt","wiki.ice-bolt","wiki.sorceress-skills"],"type":"class.opening_skills"}],"reference":{"build":"20261224.1","commit":"b9cdbd537","kit_id":"20261224.1-b9cdbd537-2cb7169d4143","kit_sha256":"2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98","product":"D2 Survivors"},"schema":"d2rust.content/1","sources":[{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":84299,"id":"wiki.attributes","kind":"wiki-html","sha256":"363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74256,"id":"wiki.charged-bolt","kind":"wiki-html","sha256":"b5d066c7d6014c2a14d4a793a9d84f1fb284ed7ee92c1dc55b1c2ba2c7887c56","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/charged-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":73861,"id":"wiki.fire-bolt","kind":"wiki-html","sha256":"f56142a511c86c0f4938cc73513efbc31eb19adbdb09462528a11a6ba055b4b2","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/fire-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74704,"id":"wiki.ice-bolt","kind":"wiki-html","sha256":"4597d7d281abf1712ec1f96b69a57e6048604bb89621736ed328a135f0584c4e","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/ice-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":93743,"id":"wiki.sorceress-skills","kind":"wiki-html","sha256":"038cf72c722a912d8fcf8e281af5e1502d65fad8ab91bc8b4b1e6a65beec18a3","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":107229,"id":"wiki.stats","kind":"wiki-html","sha256":"d2c3ce31091471ff9f71d36423d8eb79ba7f945b06faae0192d24c1007d4c332","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/stats/index.html"}]}"#;
const GOLDEN_TRANSCRIPT: &str = r#"[{"advanced":true,"blocked":null,"casts":[{"cast_share":1,"cooldown_remaining_units":39800,"mana_spent":0,"phase":"Skills","projectile_ids":[1,2,3,4,5],"rng_draws":[{"raw_draw":4036713555,"turn_offset":5505},{"raw_draw":1004527575,"turn_offset":-3331},{"raw_draw":3885174651,"turn_offset":5064},{"raw_draw":3342903291,"turn_offset":3484},{"raw_draw":1200158424,"turn_offset":-2761}],"skill":"ChargedBolt","target":{"aim":0,"id":3,"position":{"x":1310720,"y":0},"radius":720896}}],"collected_gems":[],"collected_xp":0,"created":[{"chill_units":0,"damage":11,"direction":5505,"element":"Lightning","hits_remaining":1,"id":1,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":62205,"element":"Lightning","hits_remaining":1,"id":2,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":5064,"element":"Lightning","hits_remaining":1,"id":3,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":3484,"element":"Lightning","hits_remaining":1,"id":4,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":62775,"element":"Lightning","hits_remaining":1,"id":5,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252}],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[{"actor":3,"actor_health_after":{"current":0,"max":20},"applied_half":20,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":1,"projectile_position":{"x":513483,"y":198466},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}},"gem_spawned":1,"kill_notice":{"experience_points":1,"foe_id":3,"spot":{"x":1310720,"y":0}},"killed":true},{"actor":3,"actor_health_after":{"current":0,"max":20},"applied_half":0,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":2,"projectile_position":{"x":448224,"y":-319612},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}},"gem_spawned":null,"kill_notice":null,"killed":false},{"actor":3,"actor_health_after":{"current":0,"max":20},"applied_half":0,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":3,"projectile_position":{"x":518498,"y":184959},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}},"gem_spawned":null,"kill_notice":null,"killed":false},{"actor":3,"actor_health_after":{"current":0,"max":20},"applied_half":0,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":4,"projectile_position":{"x":539103,"y":111434},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}},"gem_spawned":null,"kill_notice":null,"killed":false},{"actor":3,"actor_health_after":{"current":0,"max":20},"applied_half":0,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":5,"projectile_position":{"x":547066,"y":-61362},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}},"gem_spawned":null,"kill_notice":null,"killed":false}],"monster_events":[{"attack_started":{"actor":3,"attack":"a2"}}],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":0},"projectile_events":[{"Jitter":{"direction":3847,"projectile_id":1,"raw_draw":1464636653,"timer_reset_units":2400,"turn_offset":-1658}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":256741,"y":99233},"projectile_id":1}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":513483,"y":198466},"projectile_id":1}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":1,"projectile_position":{"x":513483,"y":198466},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}}},{"Expired":{"position":{"x":513483,"y":198466},"projectile_id":1,"reason":"HitConsumed"}},{"Jitter":{"direction":59075,"projectile_id":2,"raw_draw":858599751,"timer_reset_units":2400,"turn_offset":-3130}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":224112,"y":-159806},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":448224,"y":-319612},"projectile_id":2}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":2,"projectile_position":{"x":448224,"y":-319612},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}}},{"Expired":{"position":{"x":448224,"y":-319612},"projectile_id":2,"reason":"HitConsumed"}},{"Jitter":{"direction":3574,"projectile_id":3,"raw_draw":1533772857,"timer_reset_units":2400,"turn_offset":-1490}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":259249,"y":92479},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":518498,"y":184959},"projectile_id":3}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":3,"projectile_position":{"x":518498,"y":184959},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}}},{"Expired":{"position":{"x":518498,"y":184959},"projectile_id":3,"reason":"HitConsumed"}},{"Jitter":{"direction":2126,"projectile_id":4,"raw_draw":1588364917,"timer_reset_units":2400,"turn_offset":-1358}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":269551,"y":55717},"projectile_id":4}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":539103,"y":111434},"projectile_id":4}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":4,"projectile_position":{"x":539103,"y":111434},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}}},{"Expired":{"position":{"x":539103,"y":111434},"projectile_id":4,"reason":"HitConsumed"}},{"Jitter":{"direction":64371,"projectile_id":5,"raw_draw":2804846102,"timer_reset_units":2400,"turn_offset":1596}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":273533,"y":-30681},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":547066,"y":-61362},"projectile_id":5}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":5,"projectile_position":{"x":547066,"y":-61362},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}}},{"Expired":{"position":{"x":547066,"y":-61362},"projectile_id":5,"reason":"HitConsumed"}}],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"8524df20d9e701553023c55f399c726c813480091cd631cf12c7020d195be210","tick":1,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3735552,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7728879,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[{"id":1,"magnet":true,"position":{"x":480597,"y":0},"value_xp":1,"worth_xp":1}],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":39800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":0,"xp_into_level":0}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[1],"collected_xp":1,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"690a5dfdae4c060cf7f8982056844d81cf66e2cac193fa6dc7e36fc9f40a2350","tick":2,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3538944,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7593438,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":38800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"26e3e69563fd0598095c0f7d3f908a625e3da1bad759181f67779263cddafdf1","tick":3,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3342336,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7457997,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":37800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"c12ad132d5c924df0abe4587d0e7547935452ab0e8776d8872bbde7752e10a40","tick":4,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3145728,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7322556,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":36800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"3843afb7f09be3fc77d4ae6ccb95bd24ccd3156179741e66b29252c3e41ba18f","tick":5,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7187115,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":35800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"bedb2038a722cb464dad147296a27396613abb9cc02ad24974cbf2c8951f354a","tick":6,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2752512,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7051674,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":34800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"c6690ee7debaa1ca0a1a3331a0f8d89b5e972057308b07ca2d88219090abbb45","tick":7,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2555904,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6916233,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":33800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"ba068c605e9c224d91c278efd3b36e553dccc07eed20d70294cd4067af240de0","tick":8,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2359296,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6780792,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":32800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"b80004e63ff8b89f4fc1b218fa542e05bb4f570575fc214f6f6406d77e99f20e","tick":9,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2162688,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6645351,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":31800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"e580bfeee12129bb10e480043a2ea33fa14a492bd66470b02aaa55ea1e5ad391","tick":10,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1966080,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6509910,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":30800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"68b2e5e55e36b80eb5352f52d152076b7961eb374e324f6452f099ec2ee939b4","tick":11,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1769472,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6374469,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":29800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[{"swing_declined":{"actor":1,"melee_chance_percent":50}}],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"4cac209322cff71becd9215e0580027c6741a91bc0080010cc9719fa1fb67146","tick":12,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":18000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6239028,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":28800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"aa21af5c609d51d8d045b665407dbf5c41680453fa7fa16592de9b2eeaa01f64","tick":13,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":17000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6103587,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":27800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"738fd7b137a5f05382da45ae2cb44d6f2b1b58640ef8b48e490b279c7e7d671c","tick":14,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":16000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5968146,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":26800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"bbe0fa62463f3cb6ddd1ae86db80b4a897dab903963bd2e2546e65c31e8481d5","tick":15,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":15000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5832705,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":25800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"04e8ac167483152b4c551781e0320f4b5eefee43a50d07eeea45c8bc554418a7","tick":16,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":14000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5697264,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":24800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"a4a3c0b55aaaa9342a33d885862386804efcb920a2cf71e1cc73da476b4e3e09","tick":17,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":13000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5561823,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":23800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"82b456ac617776d5c01a5b67c7fc64a09abf44f8a6bbb323235730beff3be36e","tick":18,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":12000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5426382,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":22800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"ec1435e88e5c87fdc95a487a310800c47d87f37ea41ffe274f16e43bfc073f9a","tick":19,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":11000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5290941,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":21800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"18f0a2d42b84ae1daa4ec9fe88378d01714cad0a9fc3bc07465a37eae2e0651f","tick":20,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":10000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5155500,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":20800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"d619b36d91574f298a9ef9a912c956ee8dc77bf16f158822cfee7782ba7aa908","tick":21,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":9000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5020059,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":19800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"03c4365f87c851751a05bc6f1db35dd0d1a0ce282b4f28be9c3b254685260050","tick":22,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":8000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":4884618,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":18800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"6fd6e1e5ee733f0edfc336b6ad5d6bf478053fb0932f0ecda70bd515a833db31","tick":23,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":7000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":4749177,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":17800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[],"rng":{"gameplay":{"begun":{},"draws":13,"seed":305419896,"state":2640938985},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"e9bb510378a8791251e20aa5dc28d4425d8696defe04c3f286437fbdc8caedda","tick":24,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":6000,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":4613736,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":16800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"final_snapshot":{"actors":[{"action_clock_units":0,"chilled_for_units":0,"cooldown_units":6000,"definition":{"attacks":[{"event_frame":7,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":10},{"event_frame":8,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":15}],"chase_speed_units_per_second":90,"cold_effect_percent":-50,"damage_a1_half":9,"damage_a2_half":9,"experience_points":1,"kind":"fallen1","life_half":20,"melee_chance_percent":50,"radius_raw":720896,"stationary":false,"walk_speed_units_per_second":90},"facing":{"x":-65536,"y":0},"health":{"current":20,"max":20},"identity":1,"mode":"normal","position":{"x":1572864,"y":0}},{"action_clock_units":0,"chilled_for_units":0,"cooldown_units":0,"definition":{"attacks":[{"event_frame":9,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":16},{"event_frame":9,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":16}],"chase_speed_units_per_second":62,"cold_effect_percent":-50,"damage_a1_half":12,"damage_a2_half":15,"experience_points":2,"kind":"zombie1","life_half":76,"melee_chance_percent":100,"radius_raw":720896,"stationary":false,"walk_speed_units_per_second":34},"facing":{"x":-65536,"y":0},"health":{"current":76,"max":76},"identity":2,"mode":"normal","position":{"x":4613736,"y":0}},{"action_clock_units":0,"chilled_for_units":0,"cooldown_units":0,"definition":{"attacks":[{"event_frame":7,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":10},{"event_frame":8,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":15}],"chase_speed_units_per_second":90,"cold_effect_percent":-50,"damage_a1_half":9,"damage_a2_half":9,"experience_points":1,"kind":"fallen1","life_half":20,"melee_chance_percent":50,"radius_raw":720896,"stationary":false,"walk_speed_units_per_second":90},"facing":{"x":-65536,"y":0},"health":{"current":0,"max":20},"identity":3,"mode":"normal","position":{"x":1310720,"y":0}}],"encounter_content_hash":"40b21d10639ea18e6c14ea98429fb2662a1693afb535c22740cd2575d982f0f2","experience":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"gems":{"gems":[],"next_id":2,"schema_version":1},"hero_health":{"current":160,"max":160},"profile":{"act":"act_i","attributes":{"dexterity":25,"energy":35,"strength":10,"vitality":10},"base_content_version":"d2rust.content/1:30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893","class":"sorceress","max_life":80,"max_mana":35,"opening_content_version":"d2rust.content/1:f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738","regular_cast_mana_cost":0,"starting_energy":35},"projectiles":{"next_id":6,"projectiles":[],"schema_version":1},"scenario":"staged_fixture","schema_version":1,"skills":{"cooldowns":[0,16800,0],"known":[false,true,false],"schema_version":1}}}]"#;

const COMMITTED_ENCOUNTER_FIXTURE: &str =
    include_str!("../../../fixtures/content/normal-act1-opening.input.json");
const REAL_KIT_JSON: &str =
    "{\n  \"build\": \"20261224.1\",\n  \"commit\": \"b9cdbd537\",\n  \"modules\": 473\n}\n";
const REAL_KIT_SHA256: &str = "310e4febd399bd93f40be89e16d868d3042114190356a5c2653178010852e3a6";

fn reference_json() -> Value {
    json!({
        "product": "D2 Survivors",
        "build": "20261224.1",
        "commit": "b9cdbd537",
        "kit_id": "20261224.1-b9cdbd537-2cb7169d4143",
        "kit_sha256": "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98",
    })
}

fn base_manifest() -> ContentManifest {
    ContentManifest::parse_json(REAL_BASE_MANIFEST).expect("embedded real base manifest parses")
}

fn opening_manifest() -> ContentManifest {
    ContentManifest::parse_json(REAL_OPENING_MANIFEST)
        .expect("embedded real opening manifest parses")
}

#[allow(clippy::too_many_arguments)]
fn monster_row(
    key: &str,
    ai: &str,
    hp: [u32; 2],
    damage_a1: [u32; 2],
    damage_a2: [u32; 2],
    exp: u32,
    speed: [u32; 2],
    group: [u32; 2],
    party: Option<[u32; 2]>,
    size: u32,
    aip: [u32; 8],
    cold_effect: i32,
    poison_resist: Option<u32>,
    minions: Vec<&str>,
) -> Value {
    let (token, flags, sprite) = if key == "fallen1" {
        ("FA", json!(["melee", "demon"]), "fallen1")
    } else {
        ("ZM", json!(["melee", "undead"]), "zombie1")
    };
    let mut value = json!({
        "name": if key == "fallen1" { "Fallen" } else { "Zombie" },
        "base": key,
        "type": if key == "fallen1" { "fallen" } else { "zombie" },
        "token": token,
        "weaponClass": "HTH",
        "level": [1, 36, 67],
        "ai": ai,
        "aip": aip.to_vec(),
        "drain": 100,
        "coldEffect": cold_effect,
        "flags": flags,
        "hp": hp.to_vec(),
        "damage": { "A1": damage_a1.to_vec(), "A2": damage_a2.to_vec() },
        "exp": exp,
        "speed": speed.to_vec(),
        "group": group.to_vec(),
        "size": size,
        "knock": if key == "fallen1" { "small" } else { "medium" },
        "skills": [],
        "missiles": {},
        "minions": minions,
        "sound": if key == "fallen1" { "fallen" } else { "zombie" },
        "uniqueSound": if key == "fallen1" { "fallen" } else { "zombieunique" },
        "bleed": 1,
        "height": if key == "fallen1" { 1 } else { 3 },
        "sprite": sprite,
    });
    if let Some(party) = party {
        value["party"] = json!(party.to_vec());
    }
    if let Some(poison) = poison_resist {
        value["resist"] = json!({ "poison": poison });
    }
    if key == "zombie1" {
        value["greenBlood"] = json!(true);
    }
    value
}

fn default_catalog() -> Value {
    json!({
        "acts": [],
        "superUniques": {},
        "sounds": {},
        "monsters": {
            "fallen1": monster_row(
                "fallen1", "Fallen", [1, 4], [1, 2], [1, 2], 18, [5, 5], [2, 3], Some([2, 3]),
                2, [30, 10, 50, 20, 0, 0, 0, 0], -50, None, vec!["fallen1"],
            ),
            "zombie1": monster_row(
                "zombie1", "Zombie", [7, 12], [1, 3], [2, 3], 33, [1, 3], [1, 2], None,
                2, [30, 10, 0, 20, 0, 0, 0, 0], -50, Some(50), vec![],
            ),
        },
    })
}

fn default_timings() -> Value {
    json!({
        "version": 1,
        "looks": {
            "fallen1": {
                "NU": { "framesPerDirection": 20, "fps": 25 },
                "WL": { "framesPerDirection": 10, "fps": 25 },
                "A1": { "framesPerDirection": 10, "fps": 25, "events": { "7": 1 } },
                "A2": { "framesPerDirection": 15, "fps": 25, "events": { "8": 1 } },
                "S1": { "framesPerDirection": 24, "fps": 25 },
                "S2": { "framesPerDirection": 18, "fps": 25 },
                "GH": { "framesPerDirection": 7, "fps": 25 },
                "DT": { "framesPerDirection": 20, "fps": 25 },
                "DD": { "framesPerDirection": 1, "fps": 25 },
            },
            "zombie1": {
                "NU": { "framesPerDirection": 8, "fps": 7.8125 },
                "WL": { "framesPerDirection": 12, "fps": 10.15625 },
                "RN": { "framesPerDirection": 8, "fps": 12.5 },
                "A1": { "framesPerDirection": 16, "fps": 25, "events": { "9": 1 } },
                "A2": { "framesPerDirection": 16, "fps": 25, "events": { "9": 1 } },
                "S1": { "framesPerDirection": 16, "fps": 7.8125 },
                "GH": { "framesPerDirection": 5, "fps": 14.84375 },
                "DT": { "framesPerDirection": 19, "fps": 20.3125 },
                "DD": { "framesPerDirection": 1, "fps": 20.3125 },
            },
        },
    })
}

fn default_classes() -> Value {
    let mode = |frames: u32, width: u32, height: u32, ox: u32, oy: u32, fps: f64| {
        json!({
            "file": "dummy.png",
            "directions": 16,
            "framesPerDirection": frames,
            "frameWidth": width,
            "frameHeight": height,
            "originX": ox,
            "originY": oy,
            "fps": fps,
        })
    };
    json!({
        "sorceress": {
            "NU": mode(8, 88, 91, 44, 84, 12.5),
            "WL": mode(8, 81, 96, 40, 87, 25.0),
            "RN": mode(8, 83, 94, 42, 84, 25.0),
            "GH": mode(8, 88, 96, 44, 89, 25.0),
            "A1": mode(18, 177, 116, 89, 84, 25.0),
            "A2": mode(18, 187, 148, 93, 114, 25.0),
            "SC": mode(14, 106, 114, 53, 107, 25.0),
            "DT": mode(24, 92, 88, 46, 66, 25.0),
        },
    })
}

fn default_kit() -> Value {
    json!({ "build": "20261224.1", "commit": "b9cdbd537", "modules": 473 })
}

fn synthetic_encounter_manifest() -> EncounterSliceManifest {
    let kit = default_kit();
    let source_bytes: BTreeMap<&'static str, Vec<u8>> = BTreeMap::from([
        (
            SOURCE_MONSTER_CATALOG,
            default_catalog().to_string().into_bytes(),
        ),
        (SOURCE_TIMINGS, default_timings().to_string().into_bytes()),
        (SOURCE_HEROES, default_classes().to_string().into_bytes()),
        (SOURCE_KIT_DESCRIPTOR, kit.to_string().into_bytes()),
    ]);
    let source_entry = |id: &str, kind: &str, uri: &str, part: &str| {
        let data = &source_bytes[id];
        json!({
            "id": id,
            "kind": kind,
            "uri": uri,
            "sha256": sha256_hex(data),
            "bytes": data.len(),
            "provenance_part": part,
        })
    };
    let input = json!({
        "schema": ENCOUNTER_INPUT_SCHEMA,
        "mode": "normalize",
        "description": "Committed fixture-shaped memory-provider encounter slice",
        "reference": reference_json(),
        "require_build_match": true,
        "sources": [
            source_entry(SOURCE_MONSTER_CATALOG, "reference-json", URI_MONSTER_CATALOG, "Monsters"),
            source_entry(SOURCE_TIMINGS, "reference-json", URI_TIMINGS, "Units"),
            source_entry(SOURCE_HEROES, "reference-json", URI_HEROES, "Heroes"),
            source_entry(SOURCE_KIT_DESCRIPTOR, "kit-descriptor", URI_KIT_DESCRIPTOR, "build_pin"),
        ],
        "records": [{
            "id": ENCOUNTER_RECORD_ID,
            "type": ENCOUNTER_RECORD_TYPE,
            "extractor": ENCOUNTER_EXTRACTOR,
            "sources": [
                SOURCE_KIT_DESCRIPTOR,
                SOURCE_HEROES,
                SOURCE_MONSTER_CATALOG,
                SOURCE_TIMINGS,
            ],
            "args": {
                "class_id": "sorceress",
                "monster_keys": ["fallen1", "zombie1"],
                "scope": ENCOUNTER_SCOPE,
            },
        }],
    })
    .to_string();
    let mut provider = MemoryEncounterProvider::new();
    provider.insert_reference_json(
        URI_MONSTER_CATALOG,
        source_bytes[SOURCE_MONSTER_CATALOG].clone(),
    );
    provider.insert_reference_json(URI_TIMINGS, source_bytes[SOURCE_TIMINGS].clone());
    provider.insert_reference_json(URI_HEROES, source_bytes[SOURCE_HEROES].clone());
    provider.insert_kit_descriptor(
        URI_KIT_DESCRIPTOR,
        source_bytes[SOURCE_KIT_DESCRIPTOR].clone(),
    );
    import_normal_opening_encounter_text(&input, &provider).expect("synthetic encounter import")
}

fn real_snapshot_encounter_manifest() -> EncounterSliceManifest {
    let snapshot_dir =
        PathBuf::from(std::env::var("D2RUST_ENCOUNTER_SNAPSHOT_DIR").expect("snapshot dir env"));
    let kit_bytes = match std::env::var("D2RUST_ENCOUNTER_KIT_JSON") {
        Ok(path) => fs::read(&path).expect("read kit descriptor"),
        Err(_) => REAL_KIT_JSON.as_bytes().to_vec(),
    };
    assert_eq!(sha256_hex(&kit_bytes), REAL_KIT_SHA256);
    let catalog_bytes =
        fs::read(snapshot_dir.join("monster-catalog.json")).expect("read monster-catalog.json");
    let timings_bytes = fs::read(snapshot_dir.join("timings.json")).expect("read timings.json");
    let classes_bytes = fs::read(snapshot_dir.join("classes.json")).expect("read classes.json");
    let mut provider = MemoryEncounterProvider::new();
    provider.insert_reference_json(URI_MONSTER_CATALOG, catalog_bytes);
    provider.insert_reference_json(URI_TIMINGS, timings_bytes);
    provider.insert_reference_json(URI_HEROES, classes_bytes);
    provider.insert_kit_descriptor(URI_KIT_DESCRIPTOR, kit_bytes);
    import_normal_opening_encounter_text(COMMITTED_ENCOUNTER_FIXTURE, &provider)
        .expect("real pinned snapshot encounter import")
}

fn encounter_manifest() -> EncounterSliceManifest {
    if std::env::var("D2RUST_ENCOUNTER_SNAPSHOT_DIR").is_ok() {
        real_snapshot_encounter_manifest()
    } else {
        synthetic_encounter_manifest()
    }
}

struct Fixtures {
    base: ContentManifest,
    opening: ContentManifest,
    encounter: EncounterSliceManifest,
    profile: NormalProfileIdentity,
}

fn fixtures() -> Fixtures {
    let base = base_manifest();
    let opening = opening_manifest();
    let encounter = encounter_manifest();
    let profile = NormalProfileIdentity::from_content(&base, &opening).expect("verified profile");
    Fixtures {
        base,
        opening,
        encounter,
        profile,
    }
}

/// Fixed committed fixture-shaped encounter manifest for the cross-profile golden transcript, so
/// the golden text does not depend on whether an opt-in real snapshot manifest was used.
fn golden_fixtures() -> Fixtures {
    let base = base_manifest();
    let opening = opening_manifest();
    let encounter = synthetic_encounter_manifest();
    let profile = NormalProfileIdentity::from_content(&base, &opening).expect("verified profile");
    Fixtures {
        base,
        opening,
        encounter,
        profile,
    }
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).expect("bounded unit point")
}

fn coord_units(units: i32) -> WorldCoord {
    WorldCoord::from_units(units).expect("bounded unit coord")
}

fn rng_streams(seed: u32) -> RngStreams {
    RngStreams::new(seed).expect("fresh rng streams")
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).expect("bounded tick")
}

fn spawn(id: u32, kind: MonsterKind, x: i32, y: i32) -> StagedSpawnRequest {
    StagedSpawnRequest::new(
        MonsterId::new(id),
        kind,
        point_units(x, y),
        UnitVector::EAST,
    )
}

fn build(
    fx: &Fixtures,
    selection: OpeningSkillSelection,
    spawns: &[StagedSpawnRequest],
) -> NormalCombatWorld {
    NormalCombatWorld::new(
        &fx.profile,
        &fx.base,
        &fx.opening,
        &fx.encounter,
        selection,
        spawns,
    )
    .expect("world constructs from verified manifests")
}

fn step(
    world: &mut NormalCombatWorld,
    raw_tick: u64,
    hero_x: i32,
    hero_y: i32,
    rng: &mut RngStreams,
) -> NormalWorldStepOutcome {
    world
        .step(tick(raw_tick), point_units(hero_x, hero_y), rng)
        .expect("step succeeds")
}

fn snapshot_value(world: &NormalCombatWorld) -> Value {
    serde_json::to_value(world.snapshot()).expect("snapshot serializes")
}

fn restore_value(fx: &Fixtures, value: Value) -> Result<NormalCombatWorld, NormalWorldError> {
    let snapshot: NormalWorldSnapshot =
        serde_json::from_value(value).map_err(|error| NormalWorldError::InvalidSnapshot {
            detail: error.to_string(),
        })?;
    NormalCombatWorld::restore(snapshot, &fx.base, &fx.opening, &fx.encounter)
}

fn rng_value(rng: &RngStreams) -> Value {
    serde_json::to_value(rng).expect("rng serializes")
}

fn rng_with_draws(rng: &RngStreams, draws: u64) -> RngStreams {
    let mut value = rng_value(rng);
    value["gameplay"]["draws"] = json!(draws);
    serde_json::from_value(value).expect("bounded rng snapshot")
}

fn assert_json_integer_only(value: &Value) {
    match value {
        Value::Number(number) => {
            assert!(number.is_i64() || number.is_u64());
            assert!(!number.is_f64());
        }
        Value::Object(map) => map.values().for_each(assert_json_integer_only),
        Value::Array(items) => items.iter().for_each(assert_json_integer_only),
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Construction and explicit content bindings
// ---------------------------------------------------------------------------

#[test]
fn construction_derives_verified_content_and_rejects_incoherent_requests() {
    let fx = fixtures();
    assert_eq!(fx.profile.max_life, 80);
    assert_eq!(
        fx.base.content_hash().as_str(),
        "30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893"
    );
    assert_eq!(
        fx.opening.content_hash().as_str(),
        "f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738"
    );
    let rules = SkillRules::from_manifest(&fx.opening).expect("verified opening rules");
    assert_eq!(rules.fire_bolt().damage(), 21);
    assert_eq!(rules.charged_bolt().damage(), 11);
    assert_eq!(rules.charged_bolt().projectile_count(), 5);
    assert_eq!(rules.ice_bolt().damage(), 18);
    assert_eq!(rules.ice_bolt().pierce_count(), 1);
    assert_eq!(rules.ice_bolt().chill_units(), Some(36_000));
    assert_eq!(rules.target_range_units(), 450);
    assert_eq!(rules.mana_cost(), 0);

    let spawns = [
        spawn(2, MonsterKind::Fallen1, 60, 0),
        spawn(1, MonsterKind::Zombie1, -60, 0),
    ];
    let world = build(&fx, OpeningSkillSelection::Empty, &spawns);
    assert!(world.is_staged_fixture());
    assert_eq!(world.scenario(), NormalWorldScenarioKind::StagedFixture);
    assert_eq!(world.actors().len(), 2);
    assert_eq!(world.actors()[0].identity(), MonsterId::new(1));
    assert_eq!(world.actors()[0].definition().kind(), MonsterKind::Zombie1);
    assert_eq!(world.actors()[0].definition().life_half(), 76);
    assert_eq!(world.actors()[0].definition().radius_raw(), 11 * 65_536);
    assert_eq!(
        world.actors()[0].definition().walk_speed_units_per_second(),
        34
    );
    assert_eq!(
        world.actors()[0]
            .definition()
            .chase_speed_units_per_second(),
        62
    );
    assert_eq!(world.actors()[0].definition().experience_points(), 2);
    assert_eq!(world.actors()[1].identity(), MonsterId::new(2));
    assert_eq!(world.actors()[1].definition().kind(), MonsterKind::Fallen1);
    assert_eq!(world.actors()[1].definition().life_half(), 20);
    assert_eq!(world.actors()[1].definition().experience_points(), 1);
    assert_eq!(
        world.actors()[1].definition().walk_speed_units_per_second(),
        90
    );
    assert_eq!(world.actors()[1].definition().melee_chance_percent(), 50);
    assert_eq!(
        world.hero_health(),
        HealthHalf::full_life_units(80).unwrap()
    );
    assert_eq!(world.hero_health().current(), 160);
    assert_eq!(world.hero_health().max(), 160);
    assert!(!world.is_hero_dead());
    assert_eq!(world.pending_level_ups(), 0);
    assert_eq!(world.level(), 1);
    assert_eq!(world.total_xp(), 0);
    assert_eq!(world.xp_into_level(), 0);
    assert_eq!(world.gems().gem_count(), 0);
    assert_eq!(world.projectiles().len(), 0);
    assert_eq!(
        world.encounter_content_hash(),
        fx.encounter.content_hash().as_str()
    );

    for unsupported in [
        NormalWorldUnsupported::SpawnDirector,
        NormalWorldUnsupported::OtherRosterChampionsAndElites,
        NormalWorldUnsupported::PropsSceneryAndChests,
        NormalWorldUnsupported::DropsAndItems,
        NormalWorldUnsupported::HostileProjectiles,
        NormalWorldUnsupported::FullLevelUpUpgrades,
        NormalWorldUnsupported::MovementSpeedModifiers,
        NormalWorldUnsupported::AnimationProfile,
        NormalWorldUnsupported::OtherActions,
    ] {
        assert!(NormalCombatWorld::unsupported_mechanisms().contains(&unsupported));
    }

    for kind in SkillKind::ALL {
        assert!(!world.skills().is_known(kind));
    }

    for (opening, kind) in [
        (OpeningSkill::FireBolt, SkillKind::FireBolt),
        (OpeningSkill::ChargedBolt, SkillKind::ChargedBolt),
        (OpeningSkill::IceBolt, SkillKind::IceBolt),
    ] {
        assert_eq!(skill_kind_for_opening(opening), kind);
        let selection = OpeningSkillSelection::Opening(opening);
        assert_eq!(selection.canonical_kind(), Some(kind));
        let selected = build(&fx, selection, &[]);
        assert!(selected.skills().is_known(kind));
        for candidate in SkillKind::ALL {
            assert_eq!(selected.skills().is_known(candidate), candidate == kind);
            assert_eq!(selected.skills().cooldown(candidate).remaining_units(), 0);
        }
    }

    let duplicates = [
        spawn(1, MonsterKind::Fallen1, 10, 0),
        spawn(1, MonsterKind::Zombie1, 20, 0),
    ];
    assert_eq!(
        NormalCombatWorld::new(
            &fx.profile,
            &fx.base,
            &fx.opening,
            &fx.encounter,
            OpeningSkillSelection::Empty,
            &duplicates,
        ),
        Err(NormalWorldError::DuplicateActorId(MonsterId::new(1)))
    );

    let mut wrong_profile = fx.profile.clone();
    wrong_profile.base_content_version =
        ContentVersion::new("d2rust.content/1:deadbeef").expect("non-empty version");
    assert!(matches!(
        NormalCombatWorld::new(
            &wrong_profile,
            &fx.base,
            &fx.opening,
            &fx.encounter,
            OpeningSkillSelection::Empty,
            &[],
        ),
        Err(NormalWorldError::ProfileMismatch { .. })
    ));

    let snapshot = snapshot_value(&world);
    assert_json_integer_only(&snapshot);
    let restored = restore_value(&fx, snapshot).expect("valid snapshot restores");
    assert_eq!(restored, world);
}

// ---------------------------------------------------------------------------
// Opening Fire cast / kill / gem / collection timing
// ---------------------------------------------------------------------------

#[test]
fn fire_cast_kills_fallen_and_xp_arrives_only_on_collection() {
    let fx = fixtures();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[spawn(1, MonsterKind::Fallen1, 60, 0)],
    );
    let mut rng = rng_streams(7);
    let initial_streams = rng_value(&rng);
    let mut saw_cast = false;
    let mut saw_hit = false;
    let mut saw_collection = false;

    for raw_tick in 1..=20u64 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        assert!(outcome.advanced);
        assert_eq!(outcome.blocked, None);
        assert!(!outcome.hero_died);
        assert_eq!(outcome.hero_damage_half, 0);
        assert_eq!(outcome.hero_health_after.current(), 160);

        if raw_tick == 1 {
            saw_cast = true;
            assert_eq!(outcome.skill_phase.casts.len(), 1);
            let cast = &outcome.skill_phase.casts[0];
            assert_eq!(cast.skill, SkillKind::FireBolt);
            assert_eq!(cast.target.id, FoeId::new(1));
            assert_eq!(cast.target.radius, coord_units(11));
            assert_eq!(cast.mana_spent, 0);
            assert_eq!(cast.cast_share, 1);
            assert_eq!(cast.cooldown_remaining_units, 24_500);
            assert!(cast.rng_draws.is_empty());
            assert_eq!(outcome.skill_phase.created.len(), 1);
            let created = &outcome.skill_phase.created[0];
            assert_eq!(created.id, ProjectileId::new(1));
            assert_eq!(created.skill, SkillKind::FireBolt);
            assert_eq!(created.element, Element::Fire);
            assert_eq!(created.position, point_units(0, 0));
            assert_eq!(created.direction, Turn::ZERO);
            assert_eq!(created.damage, 21);
            assert_eq!(created.radius, coord_units(5));
            assert_eq!(created.lifetime_units, 42_000);
            assert_eq!(created.hits_remaining, 1);
            assert_eq!(created.chill_units, 0);
            assert_eq!(created.jitter, None);
        }

        for hit in &outcome.hits {
            saw_hit = true;
            assert_eq!(hit.damage.projectile_id, ProjectileId::new(1));
            assert_eq!(hit.damage.skill, SkillKind::FireBolt);
            assert_eq!(hit.damage.element, Element::Fire);
            assert_eq!(hit.damage.damage.amount(), 21);
            assert_eq!(hit.damage.chill, None);
            assert!(!hit.damage.target_immune);
            assert_eq!(hit.actor, MonsterId::new(1));
            assert_eq!(hit.damage.target, FoeId::new(1));
            assert_eq!(hit.applied_half, 20);
            assert!(hit.killed);
            let notice = hit.kill_notice.expect("kill notice");
            assert_eq!(notice.foe_id, MonsterId::new(1));
            assert_eq!(notice.spot, hit.damage.target_position);
            assert_eq!(notice.experience_points, 1);
            let gem = hit.gem_spawned.expect("gem spawned");
            assert_eq!(gem.get(), 1);
            assert_eq!(hit.actor_health_after.current(), 0);
            // Kill itself never grants XP; only the pickup collection phase can.
            assert_eq!(world.total_xp(), 0);
            assert_eq!(world.level(), 1);
            assert_eq!(world.pending_level_ups(), 0);
            assert_eq!(world.gems().gem_count(), 1);
            let stored = world.gems().gems()[0];
            assert_eq!(stored.value_xp(), 1);
            assert_eq!(stored.worth_xp(), 1);
            assert!(stored.is_magnet());
            let collect_sq = (16_i128 * 65_536).pow(2) as u128;
            // The spawn position is the kill spot; the same-tick pickup phase pulls the
            // persistent magnet gem toward the hero without collecting it yet.
            assert!(stored.position().squared_distance(point_units(0, 0)) >= collect_sq);
            assert!(
                stored.position().squared_distance(point_units(0, 0))
                    < notice.spot.squared_distance(point_units(0, 0))
            );
        }

        if !outcome.pickup.collected_gems.is_empty() {
            assert!(!saw_collection);
            saw_collection = true;
            assert_eq!(outcome.pickup.collected_gems.len(), 1);
            assert_eq!(outcome.pickup.collected_gems[0].get(), 1);
            assert_eq!(outcome.pickup.collected_xp, 1);
            assert_eq!(outcome.pickup.progress.level(), 1);
            assert_eq!(outcome.pickup.progress.total_xp(), 1);
            assert_eq!(outcome.pickup.progress.pending_level_ups(), 0);
            assert!(outcome.pickup.levelled.is_empty());
            assert_eq!(world.total_xp(), 1);
            assert_eq!(world.pending_level_ups(), 0);
            assert_eq!(world.gems().gem_count(), 0);
        }
    }

    assert!(saw_cast, "opening Fire cast must happen");
    assert!(saw_hit, "Fire projectile must hit the Fallen");
    assert!(saw_collection, "gem must be collected under 16 units");
    assert_eq!(world.actors()[0].health().current(), 0);
    // Fire casts consume no gameplay/item/cosmetic RNG at all.
    assert_eq!(rng_value(&rng), initial_streams);
    assert_eq!(rng.gameplay().draw_count(), 0);
    assert_eq!(rng.item_ids().draw_count(), 0);
    assert_eq!(rng.shattered_light().draw_count(), 1);
}

// ---------------------------------------------------------------------------
// Hero half-unit damage, fractional contact damage, attack timing/clock range
// ---------------------------------------------------------------------------

fn find_fallen_attack_hit_seed(fx: &Fixtures) -> (u32, NormalCombatWorld, RngStreams, u64) {
    for seed in 0..200u32 {
        let mut world = build(
            fx,
            OpeningSkillSelection::Empty,
            &[spawn(1, MonsterKind::Fallen1, 20, 0)],
        );
        let mut rng = rng_streams(seed);
        for raw_tick in 1..=60u64 {
            let outcome = world
                .step(tick(raw_tick), point_units(20, 0), &mut rng)
                .expect("step succeeds");
            if outcome.hero_damage_half > 0 {
                return (seed, world, rng, raw_tick);
            }
        }
    }
    panic!("no deterministic Fallen attack hit seed in bounded search");
}

#[test]
fn fallen_strike_uses_half_units_event_timing_and_post_movement_hero_position() {
    let fx = fixtures();
    let (seed, world, rng, hit_tick) = find_fallen_attack_hit_seed(&fx);
    assert!(seed < 200);
    let mut replay = build(
        &fx,
        OpeningSkillSelection::Empty,
        &[spawn(1, MonsterKind::Fallen1, 20, 0)],
    );
    let mut replay_rng = rng_streams(seed);
    for raw_tick in 1..=hit_tick {
        let outcome = replay
            .step(tick(raw_tick), point_units(20, 0), &mut replay_rng)
            .expect("replay step");
        if raw_tick < hit_tick {
            assert_eq!(outcome.hero_damage_half, 0);
            assert_eq!(outcome.hero_health_after.current(), 160);
            continue;
        }
        assert_eq!(outcome.hero_damage_half, 9);
        assert_eq!(outcome.hero_health_after.current(), 151);
        assert_eq!(outcome.hero_health_after.max(), 160);
        assert!(!outcome.hero_died);
        let mut attack_mode = None;
        for event in &outcome.monster_events {
            if let MonsterTickEvent::HeroHit {
                actor,
                attack,
                damage_half,
            } = event
            {
                assert_eq!(*actor, MonsterId::new(1));
                assert_eq!(*damage_half, 9);
                attack_mode = Some(*attack);
            }
        }
        let attack = attack_mode.expect("HeroHit event");
        let (frames, event_frame, event_clock) = match attack {
            AttackMode::A1 => (10_u32, 7_u32, 9_000_i64),
            AttackMode::A2 => (15_u32, 8_u32, 10_000_i64),
        };
        let actor = replay.actor(MonsterId::new(1)).expect("fallen actor");
        let timing = actor.definition().attack_timing(attack);
        assert_eq!(timing.frames_per_direction(), frames);
        assert_eq!(timing.event_frame(), event_frame);
        let threshold =
            i64::from(event_frame) * TIME_UNITS_PER_SECOND * timing.fps_denominator() as i64
                / timing.fps_numerator();
        assert!(actor.action_clock_units() >= threshold);
        assert!(actor.action_clock_units() - 1_000 < threshold);
        assert_eq!(actor.action_clock_units(), event_clock);
        assert_eq!(
            actor.mode(),
            MonsterMode::Attack {
                attack,
                event_fired: true,
            }
        );
        // Hero health is fractional (75.5 life = 151 half), not rounded to 75/80.
        assert_eq!(replay.hero_health().current(), 151);
        let view = replay.view();
        assert_eq!(view.hero_health_half, 151);
        assert_eq!(view.hero_max_health_half, 160);
        assert_eq!(view.actors[0].mode, actor.mode());
        assert_eq!(view.actors[0].action_clock_units, event_clock);
        assert_eq!(
            view.actors[0].animation,
            NormalWorldActorAnimation::Attack {
                attack,
                frame: event_frame,
                frames_per_direction: frames,
                event_fired: true,
            }
        );
        // Monster cold effect is never converted into an invented hero status modifier.
        let snapshot = snapshot_value(&replay);
        assert_eq!(snapshot["hero_health"], json!({"current": 151, "max": 160}));
        assert!(snapshot.get("hero_chill").is_none());
        assert!(snapshot.get("hero_modifiers").is_none());
    }
    assert_eq!(snapshot_value(&replay), snapshot_value(&world));
    assert_eq!(rng_value(&replay_rng), rng_value(&rng));
    let next = replay
        .step(tick(hit_tick + 1), point_units(20, 0), &mut replay_rng)
        .expect("next step");
    assert!(next.advanced);
}

#[test]
fn actor_phase_uses_caller_post_movement_hero_position() {
    let fx = fixtures();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Empty,
        &[spawn(1, MonsterKind::Fallen1, 100, 0)],
    );
    let mut rng = rng_streams(11);
    let first = step(&mut world, 1, 0, 0, &mut rng);
    assert!(first.advanced);
    let actor = world.actor(MonsterId::new(1)).expect("fallen actor");
    assert_eq!(actor.position(), point_units(97, 0));
    assert_eq!(actor.facing(), UnitVector::WEST);

    let second = step(&mut world, 2, 60, 0, &mut rng);
    assert!(second.advanced);
    let actor = world.actor(MonsterId::new(1)).expect("fallen actor");
    assert_eq!(actor.position(), point_units(94, 0));
    assert_eq!(actor.facing(), UnitVector::WEST);
}

// ---------------------------------------------------------------------------
// XP curve, parent pause phases, pending level-ups, unsupported further XP rollback
// ---------------------------------------------------------------------------

#[test]
fn xp_curve_reaches_level_three_pending_then_unsupported_gain_rolls_back_world_and_rng() {
    let fx = fixtures();
    // Spaced Fallen (one arrives near the hero per Fire cast, all killed before melee reach)
    // plus a 15th staged far outside Fire's strict 450 range.
    let mut spawns: Vec<StagedSpawnRequest> = (1..=14u64)
        .map(|id| {
            let x = 60 + 76 * (id as i32 - 1);
            spawn(id as u32, MonsterKind::Fallen1, x, 0)
        })
        .collect();
    spawns.push(spawn(15, MonsterKind::Fallen1, 2_500, 0));
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &spawns,
    );
    let mut rng = rng_streams(23);
    let mut reached_level_two = false;
    let mut reached_level_three = false;
    let mut raw_tick = 1_u64;

    while raw_tick <= 1_500 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        assert_eq!(
            outcome.hero_health_after.current(),
            160,
            "spaced Fallen must be killed before reaching the hero"
        );
        let level = world.level();
        let pending = world.pending_level_ups();
        if level == 2 && !reached_level_two {
            reached_level_two = true;
            assert_eq!(world.total_xp(), 5);
            assert_eq!(pending, 1);
            assert_eq!(world.xp_into_level(), 0);
            assert_eq!(outcome.pending_level_ups, 1);
            // Parent pause phase: no step call, state and RNG stay exactly identical.
            let paused_snapshot = snapshot_value(&world);
            let paused_rng = rng_value(&rng);
            for _ in 0..10 {
                assert_eq!(snapshot_value(&world), paused_snapshot);
            }
            assert_eq!(rng_value(&rng), paused_rng);
            assert_eq!(world.pending_level_ups(), 1);
        }
        if level == 3 && !reached_level_three {
            reached_level_three = true;
            assert_eq!(world.total_xp(), 14);
            assert_eq!(pending, 2);
            assert_eq!(world.xp_into_level(), 0);
            assert_eq!(outcome.pickup.progress.pending_level_ups(), 2);
            break;
        }
        assert_eq!(outcome.pending_level_ups, world.pending_level_ups());
        raw_tick += 1;
    }
    assert!(reached_level_two, "must reach level 2 after 5 XP");
    assert!(reached_level_three, "must reach level 3 after 14 XP");
    assert_eq!(
        world
            .actor(MonsterId::new(15))
            .expect("15th")
            .health()
            .current(),
        20
    );
    assert_eq!(world.total_xp(), 14);
    assert_eq!(world.pending_level_ups(), 2);

    // Let the Fire cooldown become ready while the 15th Fallen is out of range (no cast/RNG).
    let mut settle_tick = raw_tick + 1;
    while world
        .skills()
        .cooldown(SkillKind::FireBolt)
        .remaining_units()
        > 0
    {
        let outcome = step(&mut world, settle_tick, 0, 0, &mut rng);
        assert!(outcome.skill_phase.casts.is_empty());
        assert!(outcome.projectile_events.is_empty());
        assert_eq!(world.total_xp(), 14);
        settle_tick += 1;
    }

    let before_world = snapshot_value(&world);
    let before_rng = rng_value(&rng);
    let fallen_spot = world
        .actor(MonsterId::new(15))
        .expect("15th actor")
        .position();
    let error = world
        .step(tick(settle_tick), fallen_spot, &mut rng)
        .expect_err("15th collected XP must exceed the verified level-3 curve");
    assert_eq!(
        error,
        NormalWorldError::Pickup(PickupError::UnsupportedSubsequentCurve)
    );
    assert_eq!(snapshot_value(&world), before_world);
    assert_eq!(rng_value(&rng), before_rng);
    assert_eq!(world.total_xp(), 14);
    assert_eq!(world.pending_level_ups(), 2);
    assert_eq!(world.gems().gem_count(), 0);
    assert_eq!(
        world
            .actor(MonsterId::new(15))
            .expect("15th")
            .health()
            .current(),
        20
    );
    assert_eq!(
        world.actor(MonsterId::new(15)).expect("15th").mode(),
        MonsterMode::Normal
    );
}

// ---------------------------------------------------------------------------
// Cap folding: multiple kills in one tick share one pickup frame's retained queue
// ---------------------------------------------------------------------------

fn preloaded_gem_store_value() -> Value {
    let mut store = ExperienceGemStore::new();
    {
        let mut frame = store.begin_frame(point_units(0, 0));
        for _ in 0..250 {
            // All lying (distance 72 >= strict magnet 70), clustered so cap folding happens.
            frame
                .spawn_gem(point_units(72, 0), 1, 1)
                .expect("preload gem");
        }
    }
    assert_eq!(store.gem_count(), 250);
    serde_json::to_value(&store).expect("gem store serializes")
}

#[test]
fn cap_gem_fold_for_multiple_same_tick_kills_retains_one_frame_queue() {
    let fx = fixtures();
    let spawns = [
        spawn(1, MonsterKind::Fallen1, 100, 0),
        spawn(2, MonsterKind::Fallen1, 106, 0),
    ];
    let world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::IceBolt),
        &spawns,
    );
    let mut value = snapshot_value(&world);
    let preloaded = preloaded_gem_store_value();
    value["gems"] = preloaded.clone();
    let mut world = restore_value(&fx, value).expect("preloaded gem floor restores");
    assert_eq!(world.gems().gem_count(), 250);
    let mut rng = rng_streams(5);
    let mut kill_outcome = None;
    for raw_tick in 1..=8u64 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        if outcome.hits.len() == 2 {
            kill_outcome = Some((raw_tick, outcome));
            break;
        }
    }
    let (kill_tick, outcome) = kill_outcome.expect("two Ice Bolt kills in the same tick");
    assert!((5..=8).contains(&kill_tick));
    assert!(outcome.hits.iter().all(|hit| hit.killed));
    assert_eq!(outcome.hits[0].actor, MonsterId::new(1));
    assert_eq!(outcome.hits[1].actor, MonsterId::new(2));
    assert_eq!(outcome.hits[0].damage.projectile_id, ProjectileId::new(1));
    assert_eq!(outcome.hits[1].damage.projectile_id, ProjectileId::new(1));
    let gem_a = outcome.hits[0].gem_spawned.expect("first gem");
    let gem_b = outcome.hits[1].gem_spawned.expect("second gem");
    assert_eq!((gem_a.get(), gem_b.get()), (251, 252));
    assert_eq!(world.gems().gem_count(), 250, "soft cap fold keeps 250");

    // Reference: same 250-gem floor, both spawns and the pickup step in ONE frame.
    let mut expected_store: ExperienceGemStore =
        serde_json::from_value(preloaded.clone()).expect("preloaded store");
    let mut expected_progress = ExperienceProgress::new();
    {
        let mut frame = expected_store.begin_frame(point_units(0, 0));
        let a = frame
            .spawn_gem(outcome.hits[0].damage.target_position, 1, 1)
            .expect("reference spawn a");
        let b = frame
            .spawn_gem(outcome.hits[1].damage.target_position, 1, 1)
            .expect("reference spawn b");
        assert_eq!((a.get(), b.get()), (251, 252));
        frame
            .step(
                &mut expected_progress,
                d2s_sim::movement::MotionEligibility::Allowed,
            )
            .expect("reference pickup step");
    }
    assert_eq!(
        serde_json::to_value(world.gems()).unwrap(),
        serde_json::to_value(&expected_store).unwrap()
    );
    assert_eq!(
        serde_json::to_value(world.experience()).unwrap(),
        serde_json::to_value(expected_progress).unwrap()
    );

    // Sanity: recreating the frame per gem produces a different store for this fixture, so
    // the equality above genuinely checks the per-frame retained merge queue/cursor.
    let mut naive_store: ExperienceGemStore =
        serde_json::from_value(preloaded).expect("preloaded store for naive");
    let mut naive_progress = ExperienceProgress::new();
    {
        let mut frame = naive_store.begin_frame(point_units(0, 0));
        frame
            .spawn_gem(outcome.hits[0].damage.target_position, 1, 1)
            .expect("naive spawn a");
    }
    {
        let mut frame = naive_store.begin_frame(point_units(0, 0));
        frame
            .spawn_gem(outcome.hits[1].damage.target_position, 1, 1)
            .expect("naive spawn b");
        frame
            .step(
                &mut naive_progress,
                d2s_sim::movement::MotionEligibility::Allowed,
            )
            .expect("naive pickup step");
    }
    assert_ne!(
        serde_json::to_value(&naive_store).unwrap(),
        serde_json::to_value(&expected_store).unwrap()
    );
    let _ = kill_tick;
}

// ---------------------------------------------------------------------------
// Targeting: nearest stable ties, dead ignore, no-target recharge carry, RNG records
// ---------------------------------------------------------------------------

#[test]
fn charged_miss_keeps_negative_cooldown_carry_without_phantom_rng() {
    let fx = fixtures();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 1_000, 0)],
    );
    let mut rng = rng_streams(31);
    for raw_tick in 1..=10u64 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        assert!(outcome.skill_phase.casts.is_empty());
        assert!(outcome.skill_phase.created.is_empty());
        assert!(outcome.projectile_events.is_empty());
        assert_eq!(rng.gameplay().draw_count(), 0);
        assert_eq!(
            world
                .skills()
                .cooldown(SkillKind::ChargedBolt)
                .remaining_units(),
            -1_000 * raw_tick as i64
        );
    }
    let outcome = step(&mut world, 11, 600, 0, &mut rng);
    assert_eq!(outcome.skill_phase.casts.len(), 1);
    let cast = &outcome.skill_phase.casts[0];
    assert_eq!(cast.skill, SkillKind::ChargedBolt);
    assert_eq!(cast.target.id, FoeId::new(1));
    assert_eq!(cast.rng_draws.len(), 5);
    assert_eq!(outcome.skill_phase.created.len(), 5);
    // Base recharge 1.36 s = 40800 units; negative carry is capped at one tick (1000).
    assert_eq!(cast.cooldown_remaining_units, 39_800);
    // 5 fan draws + 5 same-tick jitter draws; no phantom draws while missing.
    assert_eq!(rng.gameplay().draw_count(), 10);
    let jitter_events = outcome
        .projectile_events
        .iter()
        .filter(|event| matches!(event, d2s_sim::projectiles::ProjectileEvent::Jitter(_)))
        .count();
    assert_eq!(jitter_events, 5);
}

#[test]
fn nearest_stable_ties_dead_ignore_and_no_dead_target_cast() {
    let fx = fixtures();
    // Equal distance: the earlier stable actor ID wins regardless of spawn request order.
    let spawns = [
        spawn(7, MonsterKind::Fallen1, -60, 0),
        spawn(2, MonsterKind::Fallen1, 60, 0),
    ];
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &spawns,
    );
    let mut rng = rng_streams(41);
    let first = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(first.skill_phase.casts.len(), 1);
    let cast = &first.skill_phase.casts[0];
    assert_eq!(cast.target.id, FoeId::new(2));
    assert_eq!(cast.target.position, point_units(57, 0));
    assert_eq!(cast.target.aim, Turn::ZERO);
    assert_eq!(first.skill_phase.created[0].direction, Turn::ZERO);

    // Dead targets are ignored even when they are closer than a live target.
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 30, 0),
            spawn(2, MonsterKind::Fallen1, 60, 0),
        ],
    );
    let mut rng = rng_streams(43);
    let mut cast_targets = Vec::new();
    let mut dead_first_seen_at = None;
    for raw_tick in 1..=120u64 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        for cast in &outcome.skill_phase.casts {
            cast_targets.push(cast.target.id);
        }
        if world.actor(MonsterId::new(1)).unwrap().health().current() == 0
            && dead_first_seen_at.is_none()
        {
            dead_first_seen_at = Some(raw_tick);
        }
        if cast_targets.len() == 2 {
            break;
        }
    }
    assert_eq!(cast_targets, vec![FoeId::new(1), FoeId::new(2)]);
    assert!(dead_first_seen_at.is_some());

    // Once every target is dead, no cast fires, no RNG is drawn, cooldown keeps decrementing.
    let draws_before = rng.gameplay().draw_count();
    for offset in 0..60u64 {
        let outcome = step(&mut world, 500 + offset, 0, 0, &mut rng);
        assert!(outcome.skill_phase.casts.is_empty());
        assert!(outcome.skill_phase.created.is_empty());
        assert_eq!(rng.gameplay().draw_count(), draws_before);
    }
    assert!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units()
            < 0
    );
}

#[test]
fn charged_projectile_hit_identities_and_rng_records_are_exact() {
    let fx = fixtures();
    let seed = 42;
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 17, 0)],
    );
    let mut rng = rng_streams(seed);
    let outcome = step(&mut world, 1, 0, 0, &mut rng);
    assert!(outcome.advanced);
    assert_eq!(outcome.skill_phase.casts.len(), 1);
    let cast = &outcome.skill_phase.casts[0];
    assert_eq!(cast.skill, SkillKind::ChargedBolt);
    assert_eq!(cast.target.id, FoeId::new(1));
    assert_eq!(cast.rng_draws.len(), 5);
    assert_eq!(outcome.skill_phase.created.len(), 5);
    for (index, created) in outcome.skill_phase.created.iter().enumerate() {
        assert_eq!(created.id, ProjectileId::new(index as u64 + 1));
        assert_eq!(created.skill, SkillKind::ChargedBolt);
        assert_eq!(created.element, Element::Lightning);
        assert_eq!(created.damage, 11);
        assert_eq!(created.radius, coord_units(4));
        assert_eq!(created.lifetime_units, 82_320);
        assert_eq!(created.hits_remaining, 1);
        assert_eq!(created.chill_units, 0);
        assert_eq!(created.jitter, Some(CHARGED_BOLT_JITTER));
    }
    // Monster phase: zombie pick draw (1) then skill fan draws (5) then jitter draws (5).
    assert_eq!(outcome.hits.len(), 5);
    let mut killed_count = 0;
    for (index, hit) in outcome.hits.iter().enumerate() {
        assert_eq!(
            hit.damage.projectile_id,
            ProjectileId::new(index as u64 + 1)
        );
        assert_eq!(hit.damage.skill, SkillKind::ChargedBolt);
        assert_eq!(hit.damage.element, Element::Lightning);
        assert_eq!(hit.damage.damage.amount(), 11);
        assert_eq!(hit.damage.target, FoeId::new(1));
        assert_eq!(hit.damage.chill, None);
        assert_eq!(hit.actor, MonsterId::new(1));
        if hit.killed {
            killed_count += 1;
            assert_eq!(hit.kill_notice.expect("kill notice").experience_points, 2);
            assert!(hit.gem_spawned.is_some());
        } else {
            assert!(hit.kill_notice.is_none());
            assert!(hit.gem_spawned.is_none());
        }
    }
    assert_eq!(
        killed_count, 1,
        "dead target must never emit a second kill/XP"
    );
    assert_eq!(outcome.hits[0].applied_half, 22);
    assert_eq!(outcome.hits[1].applied_half, 22);
    assert_eq!(outcome.hits[2].applied_half, 22);
    assert_eq!(outcome.hits[3].applied_half, 10);
    assert_eq!(outcome.hits[4].applied_half, 0);
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().health().current(),
        0
    );
    assert_eq!(world.total_xp(), 0, "kill at x=17 is not collected yet");
    assert_eq!(world.gems().gem_count(), 1);
    assert!(world.gems().gems()[0].is_magnet());

    let mut expected_random = SimRandom::new(seed);
    let mut raws = Vec::new();
    for _ in 0..11 {
        raws.push(expected_random.next_raw().expect("deterministic raw draw"));
    }
    assert_eq!(rng.gameplay().draw_count(), 11);
    assert_eq!(rng.item_ids().draw_count(), 0);
    assert_eq!(rng.shattered_light().draw_count(), 1);
    assert!(outcome.monster_events.iter().any(|event| matches!(
        event,
        MonsterTickEvent::AttackStarted { actor, .. } if *actor == MonsterId::new(1)
    )));
    for (index, draw) in cast.rng_draws.iter().enumerate() {
        assert_eq!(draw.raw_draw, raws[1 + index]);
    }
    let jitter_events: Vec<_> = outcome
        .projectile_events
        .iter()
        .filter_map(|event| match event {
            d2s_sim::projectiles::ProjectileEvent::Jitter(jitter) => Some(jitter),
            _ => None,
        })
        .collect();
    assert_eq!(jitter_events.len(), 5);
    for (index, jitter) in jitter_events.iter().enumerate() {
        assert_eq!(jitter.projectile_id, ProjectileId::new(index as u64 + 1));
        assert_eq!(jitter.raw_draw, raws[6 + index]);
    }
    let _ = step; // keep helper referenced for documentation parity
}

// ---------------------------------------------------------------------------
// Ice Bolt pierce path, mid-flight state, single chill application
// ---------------------------------------------------------------------------

#[test]
fn ice_bolt_pierces_two_targets_chills_once_and_preserves_mid_flight_state() {
    let fx = fixtures();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::IceBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 30, 0),
            spawn(2, MonsterKind::Zombie1, 60, 0),
        ],
    );
    let mut rng = rng_streams(53);
    let mut hit_order = Vec::new();
    let mut mid_state_checked = false;
    let mut hit_tick = 1_u64;
    while hit_tick <= 8 {
        let outcome = step(&mut world, hit_tick, 0, 0, &mut rng);
        assert_eq!(outcome.hero_damage_half, 0);
        for hit in &outcome.hits {
            hit_order.push((hit.damage.target, hit.damage.projectile_id));
            let chill = hit.damage.chill.as_ref().expect("Ice Bolt chill metadata");
            assert_eq!(chill.duration_units, 36_000);
            assert!(!chill.target_cold_immune);
            assert_eq!(hit.damage.damage.amount(), 18);
            assert_eq!(hit.damage.skill, SkillKind::IceBolt);
        }
        if !outcome.hits.is_empty() && !mid_state_checked {
            mid_state_checked = true;
            assert_eq!(outcome.hits.len(), 1);
            assert_eq!(outcome.hits[0].damage.target, FoeId::new(1));
            assert_eq!(outcome.hits[0].actor, MonsterId::new(1));
            assert!(outcome.hits[0].killed);
            assert_eq!(outcome.hits[0].damage.hits_remaining, 1);
            assert!(!outcome.hits[0].damage.projectile_removed);
            // Mid-flight pierce state is retained with the already-hit identity.
            let projectile = world
                .projectiles()
                .get(ProjectileId::new(1))
                .expect("piercing projectile still alive");
            assert_eq!(projectile.hits_remaining(), 1);
            assert_eq!(projectile.hit_ids(), &[FoeId::new(1)]);
            assert_eq!(projectile.skill(), SkillKind::IceBolt);
            assert_eq!(projectile.damage(), 18);
            assert_eq!(projectile.chill_units(), 36_000);
            // Serialize/restore mid-flight preserves everything and continues identically.
            let snapshot = snapshot_value(&world);
            let mut restored = restore_value(&fx, snapshot).expect("mid-flight restore");
            let mut original = world.clone();
            let mut original_rng = rng.clone();
            let mut restored_rng = rng.clone();
            for continuation in hit_tick + 1..=hit_tick + 6 {
                let original_outcome = original
                    .step(tick(continuation), point_units(0, 0), &mut original_rng)
                    .expect("uninterrupted mid-flight continuation");
                let restored_outcome = restored
                    .step(tick(continuation), point_units(0, 0), &mut restored_rng)
                    .expect("restored mid-flight continuation");
                assert_eq!(original_outcome, restored_outcome);
                assert_eq!(snapshot_value(&original), snapshot_value(&restored));
                assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
            }
        }
        if hit_order.len() == 2 {
            break;
        }
        hit_tick += 1;
    }
    assert_eq!(
        hit_order,
        vec![
            (FoeId::new(1), ProjectileId::new(1)),
            (FoeId::new(2), ProjectileId::new(1))
        ]
    );
    assert_eq!(world.actors()[0].health().current(), 0);
    assert_eq!(world.actors()[1].health().current(), 40);
    assert_eq!(world.actors()[1].chilled_for_units(), 36_000);
    assert!(world.projectiles().is_empty());

    // Second cast: chilled zombie survives at 4 half; chill is max-set once, not stacked.
    let mut second_hit = None;
    let mut second_tick = hit_tick + 1;
    while second_tick <= 150 {
        let outcome = step(&mut world, second_tick, 0, 0, &mut rng);
        for hit in &outcome.hits {
            if hit.damage.target == FoeId::new(2) && hit.damage.skill == SkillKind::IceBolt {
                second_hit = Some(hit.clone());
            }
        }
        if second_hit.is_some() {
            break;
        }
        second_tick += 1;
    }
    let second = second_hit.expect("second Ice Bolt hit");
    assert_eq!(second.actor, MonsterId::new(2));
    assert_eq!(second.applied_half, 36);
    assert!(!second.killed);
    assert_eq!(world.actors()[1].health().current(), 4);
    assert_eq!(world.actors()[1].chilled_for_units(), 36_000);
    assert_eq!(second.damage.projectile_id, ProjectileId::new(2));
}

// ---------------------------------------------------------------------------
// Restore continuation: mid-projectile, interrupted attack, moving hero
// ---------------------------------------------------------------------------

#[test]
fn restore_mid_projectile_interrupted_attack_moving_hero_continues_identically() {
    let fx = fixtures();
    let mut found = None;
    for seed in 0..100u32 {
        let mut world = build(
            &fx,
            OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
            &[spawn(1, MonsterKind::Zombie1, 100, 0)],
        );
        let mut rng = rng_streams(seed);
        for raw_tick in 1..=120u64 {
            let hero_x = -(raw_tick as i32 - 1);
            let outcome = world
                .step(tick(raw_tick), point_units(hero_x, 0), &mut rng)
                .expect("step");
            assert!(outcome.advanced);
            let act = world.actor(MonsterId::new(1)).expect("zombie");
            // Prefer an interrupted attack whose event has NOT fired yet, so restore must keep
            // the pending event frame flag false and later fire it exactly once.
            let attacking = matches!(
                act.mode(),
                MonsterMode::Attack {
                    event_fired: false,
                    ..
                }
            ) && act.action_clock_units() > 0;
            if !world.projectiles().is_empty() && attacking {
                found = Some((seed, world, rng, raw_tick));
                break;
            }
            assert!(!world.is_hero_dead());
        }
        if found.is_some() {
            break;
        }
    }
    let (seed, world, rng, snapshot_tick) = found.expect("mid-projectile + active attack tick");
    assert!(seed < 100);
    let view_before = world.view();
    assert!(!view_before.projectiles.is_empty());
    assert!(
        view_before
            .actors
            .iter()
            .any(|actor| matches!(actor.animation, NormalWorldActorAnimation::Attack { .. }))
    );

    let snapshot_json = snapshot_value(&world);
    assert_json_integer_only(&snapshot_json);
    assert_eq!(
        snapshot_json["actors"][0]["mode"]["attack"]["event_fired"],
        json!(false)
    );
    let mut restored = restore_value(&fx, snapshot_json).expect("restored mid-state");
    assert_eq!(restored, world);
    let mut original = world.clone();
    let mut original_rng = rng.clone();
    let mut restored_rng = rng.clone();

    for continuation in snapshot_tick + 1..=snapshot_tick + 30 {
        let hero_x = -(continuation as i32 - 1);
        let original_outcome = original
            .step(
                tick(continuation),
                point_units(hero_x, 0),
                &mut original_rng,
            )
            .expect("uninterrupted continuation");
        let restored_outcome = restored
            .step(
                tick(continuation),
                point_units(hero_x, 0),
                &mut restored_rng,
            )
            .expect("restored continuation");
        assert_eq!(original_outcome, restored_outcome);
        assert_eq!(snapshot_value(&original), snapshot_value(&restored));
        assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
    }
    assert_eq!(snapshot_value(&original), snapshot_value(&restored));
    assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
}

// ---------------------------------------------------------------------------
// Restore continuation: magnetized mid-pull gem and pending level-up
// ---------------------------------------------------------------------------

#[test]
fn restore_magnet_gem_mid_pull_and_pending_level_up_continues_identically() {
    let fx = fixtures();
    let spawns: Vec<StagedSpawnRequest> = (1..=10u64)
        .map(|id| {
            let x = 60 + 76 * (id as i32 - 1);
            spawn(id as u32, MonsterKind::Fallen1, x, 0)
        })
        .collect();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &spawns,
    );
    let mut rng = rng_streams(71);
    let mut snapshot_tick = None;
    for raw_tick in 1..=600u64 {
        let _ = step(&mut world, raw_tick, 0, 0, &mut rng);
        if world.pending_level_ups() >= 1 && world.gems().iter().any(|gem| gem.is_magnet()) {
            snapshot_tick = Some(raw_tick);
            break;
        }
    }
    let snapshot_tick = snapshot_tick.expect("pending level-up with magnet gem mid-pull");
    assert_eq!(world.pending_level_ups(), 1);
    assert_eq!(world.level(), 2);
    let view_before = world.view();
    assert_eq!(view_before.pending_level_ups, 1);
    assert!(view_before.gems.iter().any(|gem| gem.magnet));
    assert!(!view_before.gems.is_empty());

    let snapshot_json = snapshot_value(&world);
    assert_json_integer_only(&snapshot_json);
    let mut restored = restore_value(&fx, snapshot_json).expect("restored pending/magnet state");
    assert_eq!(restored, world);
    assert_eq!(restored.pending_level_ups(), 1);
    let mut original = world.clone();
    let mut original_rng = rng.clone();
    let mut restored_rng = rng.clone();
    for continuation in snapshot_tick + 1..=snapshot_tick + 80 {
        let original_outcome = original
            .step(tick(continuation), point_units(0, 0), &mut original_rng)
            .expect("uninterrupted continuation");
        let restored_outcome = restored
            .step(tick(continuation), point_units(0, 0), &mut restored_rng)
            .expect("restored continuation");
        assert_eq!(original_outcome, restored_outcome);
        assert_eq!(snapshot_value(&original), snapshot_value(&restored));
        assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
        // Pending upgrade stays surfaced and is never silently consumed by this world.
        assert!(original.pending_level_ups() >= 1);
    }
    assert_eq!(snapshot_value(&original), snapshot_value(&restored));
    assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
}

// ---------------------------------------------------------------------------
// Hero death: current-tick ordered phases, typed flag, blocked future calls
// ---------------------------------------------------------------------------

#[test]
fn hero_death_reports_typed_flag_orders_phases_and_blocks_future_calls() {
    let fx = fixtures();
    let (seed, _search_world, _search_rng, hit_tick) = find_fallen_attack_hit_seed(&fx);
    assert!(hit_tick > 1);
    // Starting snapshot: Fire selected with cooldown that becomes ready exactly on hit_tick,
    // so the death tick also exercises the later skill/projectile/pickup phases.
    let setup = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[spawn(1, MonsterKind::Fallen1, 20, 0)],
    );
    let mut value = snapshot_value(&setup);
    value["hero_health"]["current"] = json!(5);
    value["skills"]["cooldowns"][0] = json!(1_000 * hit_tick as i64);
    let mut world = restore_value(&fx, value).expect("low-health setup snapshot restores");
    let mut rng = rng_streams(seed);
    for raw_tick in 1..=hit_tick {
        let outcome = step(&mut world, raw_tick, 20, 0, &mut rng);
        if raw_tick < hit_tick {
            assert_eq!(outcome.hero_damage_half, 0);
            continue;
        }
        assert!(outcome.hero_died);
        assert!(outcome.hero_is_dead());
        assert_eq!(outcome.blocked, None);
        assert_eq!(
            outcome.hero_damage_half, 5,
            "clamped to remaining half health"
        );
        assert_eq!(outcome.hero_health_after.current(), 0);
        assert!(outcome.monster_events.iter().any(|event| matches!(
            event,
            MonsterTickEvent::HeroHit { damage_half, .. } if *damage_half == 9
        )));
        // The death tick still ran the ordered skill -> projectile -> kill -> pickup phases.
        assert_eq!(outcome.skill_phase.casts.len(), 1);
        assert_eq!(outcome.skill_phase.casts[0].skill, SkillKind::FireBolt);
        assert_eq!(outcome.hits.len(), 1);
        assert!(outcome.hits[0].killed);
        assert_eq!(outcome.hits[0].gem_spawned.map(GemId::get), Some(1));
        assert_eq!(outcome.pickup.collected_xp, 1);
        assert_eq!(world.total_xp(), 1);
    }
    assert!(world.is_hero_dead());
    assert_eq!(world.view().hero_health_half, 0);

    let frozen_snapshot = snapshot_value(&world);
    let frozen_rng = rng_value(&rng);
    for offset in 0..5u64 {
        let blocked = step(&mut world, hit_tick + 1 + offset, 20, 0, &mut rng);
        assert!(!blocked.advanced);
        assert_eq!(blocked.blocked, Some(NormalWorldBlock::HeroDead));
        assert!(blocked.monster_events.is_empty());
        assert!(blocked.skill_phase.casts.is_empty());
        assert!(blocked.skill_phase.created.is_empty());
        assert!(blocked.projectile_events.is_empty());
        assert!(blocked.hits.is_empty());
        assert_eq!(blocked.hero_damage_half, 0);
        assert_eq!(blocked.hero_health_after.current(), 0);
        assert!(!blocked.hero_died);
        assert!(!blocked.pickup.advanced);
        assert_eq!(snapshot_value(&world), frozen_snapshot);
        assert_eq!(rng_value(&rng), frozen_rng);
    }
}

// ---------------------------------------------------------------------------
// Whole-world rollback on RNG cap after earlier monster/skill phases
// ---------------------------------------------------------------------------

#[test]
fn rng_cap_rolls_back_whole_world_and_rng_after_earlier_phases() {
    let fx = fixtures();
    let build_world = || {
        build(
            &fx,
            OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
            &[spawn(1, MonsterKind::Zombie1, 15, 0)],
        )
    };
    // Case 1: cap after the monster pick draw already succeeded, during the first fan draw.
    let mut world = build_world();
    let mut rng = rng_with_draws(&rng_streams(42), MAX_SAFE_INTEGER - 1);
    let before_world = snapshot_value(&world);
    let before_rng = rng_value(&rng);
    let error = world
        .step(tick(1), point_units(0, 0), &mut rng)
        .expect_err("RNG cap during skill fan");
    assert!(matches!(
        error,
        NormalWorldError::SkillCast(d2s_sim::skill_casts::SkillCastError::Rng(
            RngError::CounterOutOfBounds { stream: "gameplay" }
        ))
    ));
    assert_eq!(snapshot_value(&world), before_world);
    assert_eq!(rng_value(&rng), before_rng);

    // Case 2: cap after the complete monster phase and the complete 5-draw Charged Bolt cast,
    // during the first projectile jitter draw of the same tick.
    let mut world = build_world();
    let mut rng = rng_with_draws(&rng_streams(42), MAX_SAFE_INTEGER - 6);
    let before_world = snapshot_value(&world);
    let before_rng = rng_value(&rng);
    let error = world
        .step(tick(1), point_units(0, 0), &mut rng)
        .expect_err("RNG cap during projectile jitter");
    assert!(matches!(
        error,
        NormalWorldError::Projectile(ProjectileError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    ));
    assert_eq!(snapshot_value(&world), before_world);
    assert_eq!(rng_value(&rng), before_rng);
    assert_eq!(world.actors()[0].health().current(), 76);
    assert_eq!(world.actors()[0].mode(), MonsterMode::Normal);
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::ChargedBolt)
            .remaining_units(),
        0
    );
    assert!(world.projectiles().is_empty());
}

// ---------------------------------------------------------------------------
// Strict snapshot validation and content binding
// ---------------------------------------------------------------------------

fn stateful_snapshot_value(fx: &Fixtures) -> Value {
    let mut world = build(
        fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 40, 0),
            spawn(2, MonsterKind::Zombie1, 120, 0),
        ],
    );
    let mut rng = rng_streams(3);
    for raw_tick in 1..=2u64 {
        let _ = step(&mut world, raw_tick, 0, 0, &mut rng);
    }
    let value = snapshot_value(&world);
    assert_eq!(value["gems"]["gems"].as_array().unwrap().len(), 1);
    assert_eq!(value["actors"].as_array().unwrap().len(), 2);
    value
}

#[test]
fn snapshot_rejects_unknown_fields_bad_numbers_duplicates_hashes_and_skill_masks() {
    let fx = fixtures();
    let valid = stateful_snapshot_value(&fx);
    assert_json_integer_only(&valid);
    // Valid baseline restores.
    let _ = restore_value(&fx, valid.clone()).expect("baseline snapshot restores");

    // Unknown top-level field.
    let mut value = valid.clone();
    value["extra"] = json!(1);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Unknown nested actor field.
    let mut value = valid.clone();
    value["actors"][0]["extra"] = json!(true);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Unknown nested definition field.
    let mut value = valid.clone();
    value["actors"][0]["definition"]["extra"] = json!(0);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Negative / float numeric values rejected by strict integer serde.
    let mut value = valid.clone();
    value["hero_health"]["current"] = json!(-1);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    let mut value = valid.clone();
    value["hero_health"]["current"] = json!(151.5);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    let mut value = valid.clone();
    value["actors"][0]["position"]["x"] = json!(1.25);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    let mut value = valid.clone();
    value["actors"][0]["chilled_for_units"] = json!(-1);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Duplicate actor ID and unsorted actor identities.
    let mut value = valid.clone();
    let duplicate = value["actors"][0].clone();
    value["actors"].as_array_mut().unwrap().push(duplicate);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    let mut value = valid.clone();
    let actors = value["actors"].as_array_mut().unwrap();
    actors.swap(0, 1);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Invalid gem value / next_id / expired counter shapes.
    let mut value = valid.clone();
    value["gems"]["gems"][0]["value_xp"] = json!(0);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    let mut value = valid.clone();
    value["gems"]["next_id"] = json!(1);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Out-of-range skill cooldown and schema version.
    let mut value = valid.clone();
    value["skills"]["cooldowns"][0] = json!(MAX_SAFE_INTEGER as i64 + 1);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    let mut value = valid.clone();
    value["schema_version"] = json!(2);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Missing required field.
    let mut value = valid.clone();
    value.as_object_mut().unwrap().remove("hero_health");
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Multiple known opening skills are unsupported, not silently defaulted.
    let mut value = valid.clone();
    value["skills"]["known"] = json!([true, true, false]);
    let error = serde_json::from_value::<NormalWorldSnapshot>(value)
        .expect_err("multiple known skills must fail");
    assert!(
        error
            .to_string()
            .contains("unsupported mechanism full_level_up_upgrades")
    );

    let mut value = valid.clone();
    value["skills"]["known"] = json!([true, true, true]);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Content hash change: structurally valid envelope, but restore rejects binding mismatch.
    let mut value = valid.clone();
    value["encounter_content_hash"] = json!("0".repeat(64));
    assert!(restore_value(&fx, value).is_err());
    let mut value = valid.clone();
    value["encounter_content_hash"] = json!("not-a-hash");
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value).is_err());

    // Profile content version change.
    let mut value = valid.clone();
    value["profile"]["base_content_version"] = json!("d2rust.content/1:deadbeef");
    assert!(matches!(
        restore_value(&fx, value),
        Err(NormalWorldError::ProfileMismatch { .. })
    ));
    let mut value = valid.clone();
    value["profile"]["opening_content_version"] = json!("d2rust.content/1:deadbeef");
    assert!(matches!(
        restore_value(&fx, value),
        Err(NormalWorldError::ProfileMismatch { .. })
    ));

    // Internally-consistent definition substitution (Fallen melee chance 50 -> 49) passes
    // MonsterActor structural validation but fails manifest-derived definition revalidation.
    let mut value = valid.clone();
    assert_eq!(
        value["actors"][0]["definition"]["melee_chance_percent"],
        json!(50)
    );
    value["actors"][0]["definition"]["melee_chance_percent"] = json!(49);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(value.clone()).is_ok());
    assert!(matches!(
        restore_value(&fx, value),
        Err(NormalWorldError::ContentBindingMismatch { .. })
    ));

    // Duplicate JSON object key text is rejected by the strict parser path.
    let text = serde_json::to_string(&valid).unwrap();
    let duplicated = text.replacen("{", r#"{"schema_version":1,"#, 1);
    assert!(serde_json::from_str::<NormalWorldSnapshot>(&duplicated).is_err());
}

// ---------------------------------------------------------------------------
// Deterministic typed read-only projection
// ---------------------------------------------------------------------------

#[test]
fn read_only_view_reports_typed_actor_animation_and_mid_state() {
    let fx = fixtures();
    // Attack-mode viewer: an Empty world where the zombie starts an attack immediately.
    let mut attack_world = build(
        &fx,
        OpeningSkillSelection::Empty,
        &[spawn(4, MonsterKind::Zombie1, 17, 0)],
    );
    let mut rng = rng_streams(9);
    let outcome = step(&mut attack_world, 1, 0, 0, &mut rng);
    assert!(outcome.advanced);
    let view = attack_world.view();
    assert_eq!(view.hero_health_half, 160);
    assert_eq!(view.hero_max_health_half, 160);
    assert_eq!(view.actors.len(), 1);
    let actor = &view.actors[0];
    assert_eq!(actor.id, MonsterId::new(4));
    assert_eq!(actor.kind, MonsterKind::Zombie1);
    assert_eq!(actor.position, point_units(17, 0));
    assert_eq!(actor.health_half, 76);
    assert_eq!(actor.max_health_half, 76);
    assert!(actor.alive);
    match (actor.mode, actor.animation.clone()) {
        (
            MonsterMode::Attack {
                attack,
                event_fired,
            },
            NormalWorldActorAnimation::Attack {
                attack: anim_attack,
                frame,
                frames_per_direction,
                event_fired: anim_event,
            },
        ) => {
            assert_eq!(attack, anim_attack);
            assert_eq!(event_fired, anim_event);
            assert_eq!(frames_per_direction, 16);
            assert_eq!(frame, 0);
            assert_eq!(actor.action_clock_units, 0);
        }
        other => panic!("unexpected attack view {other:?}"),
    }
    let view_json = serde_json::to_value(&view).unwrap();
    assert_json_integer_only(&view_json);
    assert_eq!(
        serde_json::to_value(attack_world.view()).unwrap(),
        view_json
    );

    // Plain Normal mode is typed unavailable, never a fabricated cardinal/facing clip.
    let mut far_world = build(
        &fx,
        OpeningSkillSelection::Empty,
        &[spawn(5, MonsterKind::Fallen1, 300, 0)],
    );
    let _ = step(&mut far_world, 1, 0, 0, &mut rng);
    let far_view = far_world.view();
    assert_eq!(far_view.actors[0].mode, MonsterMode::Normal);
    assert_eq!(
        far_view.actors[0].animation,
        NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand,
        }
    );

    // Projectile, gem and hero-XP projection inputs.
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[spawn(1, MonsterKind::Fallen1, 60, 0)],
    );
    let mut rng = rng_streams(7);
    let _ = step(&mut world, 1, 0, 0, &mut rng);
    let projectile_view = world.view();
    assert_eq!(projectile_view.projectiles.len(), 1);
    let projectile = &projectile_view.projectiles[0];
    assert_eq!(projectile.id, ProjectileId::new(1));
    assert_eq!(projectile.skill, SkillKind::FireBolt);
    assert_eq!(projectile.element, Element::Fire);
    assert_eq!(projectile.direction, Turn::ZERO);
    assert_eq!(projectile.life_units, 41_000);
    assert_eq!(projectile.hits_remaining, 1);
    assert!(projectile.hit_ids.is_empty());
    assert_eq!(projectile_view.gems.len(), 0);
    let mut gem_view = None;
    for raw_tick in 2..=12u64 {
        let _ = step(&mut world, raw_tick, 0, 0, &mut rng);
        let view = world.view();
        if view.gems.len() == 1 {
            gem_view = Some(view);
            break;
        }
    }
    let gem_view = gem_view.expect("magnet gem mid-pull view");
    assert_eq!(gem_view.gems.len(), 1);
    let gem = &gem_view.gems[0];
    assert_eq!(gem.id.get(), 1);
    assert_eq!(gem.value_xp, 1);
    assert_eq!(gem.worth_xp, 1);
    assert!(gem.magnet);
    assert!(gem_view.total_xp < 5);
    assert!(world.skills().is_known(SkillKind::FireBolt));
    assert_eq!(gem_view.skills.len(), 3);
    let fire_skill = gem_view
        .skills
        .iter()
        .find(|skill| skill.kind == SkillKind::FireBolt)
        .unwrap();
    assert!(fire_skill.known);
    assert_json_integer_only(&serde_json::to_value(&gem_view).unwrap());
}

// ---------------------------------------------------------------------------
// Deterministic native transcript golden (same in debug and release)
// ---------------------------------------------------------------------------

fn transcript_for_sequence(fx: &Fixtures) -> String {
    let mut world = build(
        fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 60, 0),
            spawn(2, MonsterKind::Zombie1, 120, 0),
            spawn(3, MonsterKind::Fallen1, 20, 0),
        ],
    );
    let mut rng = rng_streams(0x1234_5678);
    let mut items = Vec::new();
    for raw_tick in 1..=24u64 {
        let hero_x = if raw_tick <= 12 {
            0
        } else {
            (raw_tick as i32 - 12) * 2
        };
        let outcome = world
            .step(tick(raw_tick), point_units(hero_x, 0), &mut rng)
            .expect("golden sequence tick");
        let snapshot_json = canonical_json(&snapshot_value(&world)).expect("canonical snapshot");
        items.push(json!({
            "tick": raw_tick,
            "advanced": outcome.advanced,
            "blocked": outcome.blocked,
            "monster_events": outcome.monster_events,
            "casts": outcome.skill_phase.casts,
            "created": outcome.skill_phase.created,
            "projectile_events": outcome.projectile_events,
            "hits": outcome.hits,
            "hero_damage_half": outcome.hero_damage_half,
            "hero_health": outcome.hero_health_after,
            "hero_died": outcome.hero_died,
            "collected_gems": outcome.pickup.collected_gems,
            "collected_xp": outcome.pickup.collected_xp,
            "progress": outcome.pickup.progress,
            "pending_level_ups": outcome.pending_level_ups,
            "view": world.view(),
            "snapshot_hash": sha256_hex(snapshot_json.as_bytes()),
            "rng": rng_value(&rng),
        }));
    }
    items.push(json!({ "final_snapshot": world.snapshot() }));
    canonical_json(&Value::Array(items)).expect("canonical transcript")
}

#[test]
fn deterministic_transcript_golden_is_identical_across_runs_and_profiles() {
    let fx = golden_fixtures();
    let first = transcript_for_sequence(&fx);
    let second = transcript_for_sequence(&fx);
    assert_eq!(first, second, "repeated run must be byte-identical");
    let parsed: Value = serde_json::from_str(&first).expect("golden transcript is JSON");
    assert_json_integer_only(&parsed);
    assert_eq!(first, GOLDEN_TRANSCRIPT, "golden transcript mismatch");
}

// ---------------------------------------------------------------------------
// Opt-in real snapshot rows
// ---------------------------------------------------------------------------

#[test]
fn opt_in_real_snapshot_manifest_derives_and_runs_staged_world() {
    let Ok(snapshot_dir) = std::env::var("D2RUST_ENCOUNTER_SNAPSHOT_DIR") else {
        return;
    };
    let snapshot_dir = PathBuf::from(snapshot_dir);
    assert!(snapshot_dir.join("monster-catalog.json").is_file());
    let encounter = real_snapshot_encounter_manifest();
    let base = base_manifest();
    let opening = opening_manifest();
    let profile = NormalProfileIdentity::from_content(&base, &opening).expect("profile");
    let fx = Fixtures {
        base,
        opening,
        encounter,
        profile,
    };
    let data = fx.encounter.records()[0].data();
    assert_eq!(data.monsters.len(), 2);
    let fallen = data
        .monsters
        .iter()
        .find(|row| row.logical_key == "fallen1")
        .unwrap();
    assert_eq!(fallen.life, 10);
    assert_eq!(fallen.xp, 1);
    let zombie = data
        .monsters
        .iter()
        .find(|row| row.logical_key == "zombie1")
        .unwrap();
    assert_eq!(zombie.life, 38);
    assert_eq!(zombie.xp, 2);

    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 60, 0),
            spawn(2, MonsterKind::Zombie1, 100, 0),
        ],
    );
    assert_eq!(
        world.encounter_content_hash(),
        fx.encounter.content_hash().as_str()
    );
    let mut rng = rng_streams(17);
    let outcome = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(outcome.skill_phase.casts.len(), 1);
    assert_eq!(outcome.skill_phase.casts[0].skill, SkillKind::FireBolt);
    assert_eq!(outcome.skill_phase.casts[0].target.id, FoeId::new(1));
}
