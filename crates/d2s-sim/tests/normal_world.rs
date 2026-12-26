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
use d2s_sim::pickups::{ExperienceGemStore, ExperienceProgress, Levelled, PickupError};
use d2s_sim::projectiles::{CHARGED_BOLT_JITTER, ProjectileError, ProjectileEvent, ProjectileId};
use d2s_sim::rng::{RngError, RngStreams, SimRandom};
use d2s_sim::skill_casts::{
    Element, SkillKind, SkillRules, apply_turn_delta, centered_u32_to_turn_offset,
};
use serde_json::{Value, json};

use normal_world::*;

const REAL_BASE_MANIFEST: &str = r#"{"content_hash":"30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893","records":[{"data":{"hand_size":3,"one_per_tree":true,"tree_count":3},"id":"run.first_hand","record_hash":"2ed17623d7736312f91f7105c5c94baeebcd5dff88035dc2e08d2ae3cfb46302","source_refs":["wiki.a-run","wiki.skill-systems"],"type":"run.first_hand"},{"data":{"learned_skill_count":0},"id":"run.initial_skills","record_hash":"f330804f631e5430713c60fa7977374a05e7aa2e96b10856ce562d86ca4a1ea0","source_refs":["wiki.a-run","wiki.skill-systems"],"type":"run.initial_skills"},{"data":{"class_id":"sorceress","dexterity":25,"energy":35,"strength":10,"vitality":10},"id":"sorceress.base_attributes","record_hash":"0edfb24ab2b08354377b5019cd27b71942c4870310c61030390c9a0db81f7b11","source_refs":["wiki.attributes"],"type":"class.base_attributes"},{"data":{"class_id":"sorceress","max_life":80},"id":"sorceress.starting_life","record_hash":"f408a7f2aea4813281b1589a08dbcbad0f3561fda13e9736b131973a6fa03841","source_refs":["wiki.attributes"],"type":"class.starting_life"}],"reference":{"build":"20261224.1","commit":"b9cdbd537","kit_id":"20261224.1-b9cdbd537-2cb7169d4143","kit_sha256":"2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98","product":"D2 Survivors"},"schema":"d2rust.content/1","sources":[{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":171457,"id":"wiki.a-run","kind":"wiki-html","sha256":"29c84faf7e165821693a2d44105e51e2e1140bb1737ade0c5837c7749cd657d6","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/a-run/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":84299,"id":"wiki.attributes","kind":"wiki-html","sha256":"363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":135161,"id":"wiki.skill-systems","kind":"wiki-html","sha256":"8df149d59cd756bded1d17cce9cddb66d28b968318934f32ce692350163d725f","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html"}]}"#;
const REAL_OPENING_MANIFEST: &str = r#"{"content_hash":"f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738","records":[{"data":{"class_id":"sorceress","globe_behavior":"stays_full","mana_at_level_1":35,"mana_per_energy_past_start":2,"mana_per_level":2,"regular_cast_mana_cost":0,"starting_energy":35},"id":"sorceress.initial_mana","record_hash":"e6c699c80a98704dad593161ec97653db4155d8056401d429a63f4f202c5a7c7","source_refs":["wiki.attributes","wiki.stats"],"type":"class.initial_mana"},{"data":{"cast_requires_target":true,"class_id":"sorceress","collision_rule":"less_or_equal_sum_radii","skills":[{"cast_rng":{"kind":"none"},"damage_per_projectile_at_level_1":21,"element":"fire","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Fire Bolt","pierce_count":0,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"0.85","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"fire_bolt","speed_units_per_second":420,"tree":"fire"},{"cast_rng":{"fan_draws_at_level_1":5,"fan_draws_per_spark":1,"fan_half_angle_radians":{"decimal":"0.6","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_approx_ticks_between_draws_at_30hz":3,"flight_draws_per_live_spark":1,"flight_initial_draws_same_tick_at_level_1":5,"flight_timer_reset_seconds":{"decimal":"0.08","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_veer_half_angle_radians":{"decimal":"0.5","evidence":"source_literal","source_double_matches_shortest_decimal":true},"kind":"charged_bolt_fan_and_jitter","stream":"sim.world"},"damage_per_projectile_at_level_1":11,"element":"lightning","lifetime_seconds":{"decimal":"2.744","evidence":"source_ratio_expression","source_double_matches_shortest_decimal":false},"max_level":8,"name":"Charged Bolt","pierce_count":0,"projectile_count_at_level_1":5,"radius_units":4,"recharge_seconds":{"decimal":"1.36","evidence":"wiki_level_row","source_double_matches_shortest_decimal":false},"required_level":1,"skill":"charged_bolt","speed_units_per_second":252,"tree":"lightning"},{"cast_rng":{"kind":"none"},"chill_seconds":{"decimal":"1.2","evidence":"source_literal","source_double_matches_shortest_decimal":true},"damage_per_projectile_at_level_1":18,"element":"cold","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Ice Bolt","pierce_count":1,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"1.2","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"ice_bolt","speed_units_per_second":320,"tree":"cold"}],"target_range_comparison":"strictly_less_than","target_range_units":450},"id":"sorceress.opening_skills","record_hash":"68b7d0b973b28b521318ea1e61f948ed27c649f56d45111dce2df789cb85d6f1","source_refs":["wiki.charged-bolt","wiki.fire-bolt","wiki.ice-bolt","wiki.sorceress-skills"],"type":"class.opening_skills"}],"reference":{"build":"20261224.1","commit":"b9cdbd537","kit_id":"20261224.1-b9cdbd537-2cb7169d4143","kit_sha256":"2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98","product":"D2 Survivors"},"schema":"d2rust.content/1","sources":[{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":84299,"id":"wiki.attributes","kind":"wiki-html","sha256":"363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74256,"id":"wiki.charged-bolt","kind":"wiki-html","sha256":"b5d066c7d6014c2a14d4a793a9d84f1fb284ed7ee92c1dc55b1c2ba2c7887c56","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/charged-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":73861,"id":"wiki.fire-bolt","kind":"wiki-html","sha256":"f56142a511c86c0f4938cc73513efbc31eb19adbdb09462528a11a6ba055b4b2","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/fire-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74704,"id":"wiki.ice-bolt","kind":"wiki-html","sha256":"4597d7d281abf1712ec1f96b69a57e6048604bb89621736ed328a135f0584c4e","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/ice-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":93743,"id":"wiki.sorceress-skills","kind":"wiki-html","sha256":"038cf72c722a912d8fcf8e281af5e1502d65fad8ab91bc8b4b1e6a65beec18a3","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":107229,"id":"wiki.stats","kind":"wiki-html","sha256":"d2c3ce31091471ff9f71d36423d8eb79ba7f945b06faae0192d24c1007d4c332","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/stats/index.html"}]}"#;
const GOLDEN_TRANSCRIPT: &str = r#"[{"advanced":true,"blocked":null,"casts":[{"cast_share":1,"cooldown_remaining_units":39800,"mana_spent":0,"phase":"Skills","projectile_ids":[1,2,3,4,5],"rng_draws":[{"raw_draw":4036713555,"turn_offset":5505},{"raw_draw":1004527575,"turn_offset":-3331},{"raw_draw":3885174651,"turn_offset":5064},{"raw_draw":3342903291,"turn_offset":3484},{"raw_draw":1200158424,"turn_offset":-2761}],"skill":"ChargedBolt","target":{"aim":0,"id":3,"position":{"x":1310720,"y":0},"radius":720896}}],"collected_gems":[],"collected_xp":0,"created":[{"chill_units":0,"damage":11,"direction":5505,"element":"Lightning","hits_remaining":1,"id":1,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":62205,"element":"Lightning","hits_remaining":1,"id":2,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":5064,"element":"Lightning","hits_remaining":1,"id":3,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":3484,"element":"Lightning","hits_remaining":1,"id":4,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252},{"chill_units":0,"damage":11,"direction":62775,"element":"Lightning","hits_remaining":1,"id":5,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"lifetime_units":82320,"position":{"x":0,"y":0},"radius":262144,"skill":"ChargedBolt","speed_units_per_second":252}],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[{"actor":3,"actor_health_after":{"current":0,"max":20},"applied_half":20,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":1,"projectile_position":{"x":513483,"y":198466},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}},"gem_spawned":1,"kill_notice":{"experience_points":1,"foe_id":3,"spot":{"x":1310720,"y":0}},"killed":true}],"monster_events":[{"attack_started":{"actor":3,"attack":"a2"}}],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":0},"projectile_events":[{"Jitter":{"direction":3847,"projectile_id":1,"raw_draw":1464636653,"timer_reset_units":2400,"turn_offset":-1658}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":256741,"y":99233},"projectile_id":1}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":513483,"y":198466},"projectile_id":1}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":1,"hits_remaining":0,"life_remaining_units":81320,"projectile_id":1,"projectile_position":{"x":513483,"y":198466},"projectile_removed":true,"skill":"ChargedBolt","target":3,"target_immune":false,"target_position":{"x":1310720,"y":0}}},{"Expired":{"position":{"x":513483,"y":198466},"projectile_id":1,"reason":"HitConsumed"}},{"Jitter":{"direction":59075,"projectile_id":2,"raw_draw":858599751,"timer_reset_units":2400,"turn_offset":-3130}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":224112,"y":-159806},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":448224,"y":-319612},"projectile_id":2}},{"Jitter":{"direction":3574,"projectile_id":3,"raw_draw":1533772857,"timer_reset_units":2400,"turn_offset":-1490}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":259249,"y":92479},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":518498,"y":184959},"projectile_id":3}},{"Jitter":{"direction":2126,"projectile_id":4,"raw_draw":1588364917,"timer_reset_units":2400,"turn_offset":-1358}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":269551,"y":55717},"projectile_id":4}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":539103,"y":111434},"projectile_id":4}},{"Jitter":{"direction":64371,"projectile_id":5,"raw_draw":2804846102,"timer_reset_units":2400,"turn_offset":1596}},{"Moved":{"half_step":0,"life_remaining_units":81320,"position":{"x":273533,"y":-30681},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":81320,"position":{"x":547066,"y":-61362},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"91e1db57a4059049b5b3fcbd2573218a7dbdad897836fb17646262901dd7b988","tick":1,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3735552,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7728879,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[{"id":1,"magnet":true,"position":{"x":480597,"y":0},"value_xp":1,"worth_xp":1}],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":59075,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":81320,"position":{"x":448224,"y":-319612},"radius":262144,"residual_x":0,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":3574,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":81320,"position":{"x":518498,"y":184959},"radius":262144,"residual_x":24,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":2126,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":4,"life_units":81320,"position":{"x":539103,"y":111434},"radius":262144,"residual_x":36,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":64371,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":81320,"position":{"x":547066,"y":-61362},"radius":262144,"residual_x":48,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":39800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":0,"xp_into_level":0}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[1],"collected_xp":1,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":80320,"position":{"x":672336,"y":-479418},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":80320,"position":{"x":896448,"y":-639224},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":80320,"position":{"x":777747,"y":277439},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":80320,"position":{"x":1036996,"y":369919},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":80320,"position":{"x":808655,"y":167151},"projectile_id":4}},{"Moved":{"half_step":1,"life_remaining_units":80320,"position":{"x":1078207,"y":222868},"projectile_id":4}},{"Moved":{"half_step":0,"life_remaining_units":80320,"position":{"x":820600,"y":-92043},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":80320,"position":{"x":1094133,"y":-122724},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"df368da26151f011297f84128babbf6b4885f1824ecc0c32778141867d9ac915","tick":2,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3538944,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7593438,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":59075,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":80320,"position":{"x":896448,"y":-639224},"radius":262144,"residual_x":0,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":3574,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":80320,"position":{"x":1036996,"y":369919},"radius":262144,"residual_x":48,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":2126,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":4,"life_units":80320,"position":{"x":1078207,"y":222868},"radius":262144,"residual_x":12,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":64371,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":80320,"position":{"x":1094133,"y":-122724},"radius":262144,"residual_x":36,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":38800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":79320,"position":{"x":1120560,"y":-799029},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":79320,"position":{"x":1344672,"y":-958835},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":79320,"position":{"x":1296246,"y":462399},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":79320,"position":{"x":1555495,"y":554878},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":79320,"position":{"x":1347759,"y":278586},"projectile_id":4}},{"Moved":{"half_step":1,"life_remaining_units":79320,"position":{"x":1617310,"y":334303},"projectile_id":4}},{"Moved":{"half_step":0,"life_remaining_units":79320,"position":{"x":1367667,"y":-153405},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":79320,"position":{"x":1641200,"y":-184086},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":12,"seed":305419896,"state":809373172},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"25f6251b543e7aae673c06adb48e4b7bb929b2271eafbe86e1e3160d92dea858","tick":3,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3342336,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7457997,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":59075,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":79320,"position":{"x":1344672,"y":-958835},"radius":262144,"residual_x":0,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":3574,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":79320,"position":{"x":1555495,"y":554878},"radius":262144,"residual_x":12,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":2126,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":4,"life_units":79320,"position":{"x":1617310,"y":334303},"radius":262144,"residual_x":48,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":64371,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":79320,"position":{"x":1641200,"y":-184086},"radius":262144,"residual_x":24,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":37800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[{"Jitter":{"direction":60246,"projectile_id":2,"raw_draw":2629854135,"timer_reset_units":2400,"turn_offset":1171}},{"Moved":{"half_step":0,"life_remaining_units":78320,"position":{"x":1585273,"y":-1092525},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":78320,"position":{"x":1825874,"y":-1226216},"projectile_id":2}},{"Jitter":{"direction":7198,"projectile_id":3,"raw_draw":3639905998,"timer_reset_units":2400,"turn_offset":3624}},{"Moved":{"half_step":0,"life_remaining_units":78320,"position":{"x":1767763,"y":730107},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":78320,"position":{"x":1980031,"y":905335},"projectile_id":3}},{"Jitter":{"direction":65189,"projectile_id":4,"raw_draw":1129121329,"timer_reset_units":2400,"turn_offset":-2473}},{"Moved":{"half_step":0,"life_remaining_units":78320,"position":{"x":1892406,"y":325147},"projectile_id":4}},{"Moved":{"half_step":1,"life_remaining_units":78320,"position":{"x":2167502,"y":315991},"projectile_id":4}},{"Jitter":{"direction":62356,"projectile_id":5,"raw_draw":1317854350,"timer_reset_units":2400,"turn_offset":-2015}},{"Moved":{"half_step":0,"life_remaining_units":78320,"position":{"x":1903755,"y":-266709},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":78320,"position":{"x":2166309,"y":-349331},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":16,"seed":305419896,"state":3840669128},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"b51dbe99c21606a7318c1a371923fcc032351118f8f240396755242046fcd12b","tick":4,"view":{"actors":[{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":20,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":3145728,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7322556,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60246,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":78320,"position":{"x":1825874,"y":-1226216},"radius":262144,"residual_x":24,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":7198,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":78320,"position":{"x":1980031,"y":905335},"radius":262144,"residual_x":12,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":65189,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":4,"life_units":78320,"position":{"x":2167502,"y":315991},"radius":262144,"residual_x":24,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":62356,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":78320,"position":{"x":2166309,"y":-349331},"radius":262144,"residual_x":36,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":36800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[{"actor":1,"actor_health_after":{"current":0,"max":20},"applied_half":20,"damage":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":0,"hits_remaining":0,"life_remaining_units":77320,"projectile_id":4,"projectile_position":{"x":2442598,"y":306835},"projectile_removed":true,"skill":"ChargedBolt","target":1,"target_immune":false,"target_position":{"x":2949120,"y":0}},"gem_spawned":2,"kill_notice":{"experience_points":1,"foe_id":1,"spot":{"x":2949120,"y":0}},"killed":true}],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":77320,"position":{"x":2066475,"y":-1359906},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":77320,"position":{"x":2307076,"y":-1493596},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":77320,"position":{"x":2192299,"y":1080563},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":77320,"position":{"x":2404567,"y":1255791},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":77320,"position":{"x":2442598,"y":306835},"projectile_id":4}},{"Hit":{"chill":null,"damage":{"Ordinary":{"amount":11}},"element":"Lightning","half_step":0,"hits_remaining":0,"life_remaining_units":77320,"projectile_id":4,"projectile_position":{"x":2442598,"y":306835},"projectile_removed":true,"skill":"ChargedBolt","target":1,"target_immune":false,"target_position":{"x":2949120,"y":0}}},{"Expired":{"position":{"x":2442598,"y":306835},"projectile_id":4,"reason":"HitConsumed"}},{"Moved":{"half_step":0,"life_remaining_units":77320,"position":{"x":2428864,"y":-431954},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":77320,"position":{"x":2691418,"y":-514576},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":16,"seed":305419896,"state":3840669128},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"e941b50e568bc47cfb28b0d1e6084e4ac9475b8274c65ebda494d64b0a273033","tick":5,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7187115,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[{"id":2,"magnet":true,"position":{"x":2118997,"y":0},"value_xp":1,"worth_xp":1}],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60246,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":77320,"position":{"x":2307076,"y":-1493596},"radius":262144,"residual_x":48,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":7198,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":77320,"position":{"x":2404567,"y":1255791},"radius":262144,"residual_x":12,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":62356,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":77320,"position":{"x":2691418,"y":-514576},"radius":262144,"residual_x":48,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":35800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":76320,"position":{"x":2547678,"y":-1627286},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":76320,"position":{"x":2788279,"y":-1760976},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":76320,"position":{"x":2616835,"y":1431019},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":76320,"position":{"x":2829103,"y":1606248},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":76320,"position":{"x":2953973,"y":-597198},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":76320,"position":{"x":3216528,"y":-679821},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":16,"seed":305419896,"state":3840669128},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"0536109d5d6e0832e42198cfcab016f044a3d7446b1e8a51274b25e5fd10f614","tick":6,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":7051674,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[{"id":2,"magnet":true,"position":{"x":1288874,"y":0},"value_xp":1,"worth_xp":1}],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60246,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":76320,"position":{"x":2788279,"y":-1760976},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":7198,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":76320,"position":{"x":2829103,"y":1606248},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":62356,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":76320,"position":{"x":3216528,"y":-679821},"radius":262144,"residual_x":0,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":34800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":1},"projectile_events":[{"Jitter":{"direction":59543,"projectile_id":2,"raw_draw":1857894404,"timer_reset_units":2400,"turn_offset":-703}},{"Moved":{"half_step":0,"life_remaining_units":75320,"position":{"x":3019329,"y":-1910568},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":75320,"position":{"x":3250380,"y":-2060159},"projectile_id":2}},{"Jitter":{"direction":3927,"projectile_id":3,"raw_draw":800650182,"timer_reset_units":2400,"turn_offset":-3271}},{"Moved":{"half_step":0,"life_remaining_units":75320,"position":{"x":3085072,"y":1707447},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":75320,"position":{"x":3341041,"y":1808646},"projectile_id":3}},{"Jitter":{"direction":60009,"projectile_id":5,"raw_draw":1181160799,"timer_reset_units":2400,"turn_offset":-2347}},{"Moved":{"half_step":0,"life_remaining_units":75320,"position":{"x":3454029,"y":-818946},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":75320,"position":{"x":3691531,"y":-958071},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":19,"seed":305419896,"state":745431975},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"fc0bf92889312022e9056936f17e6836ebe248e4dda486684a082909f961fda1","tick":7,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6916233,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[{"id":2,"magnet":true,"position":{"x":458751,"y":0},"value_xp":1,"worth_xp":1}],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":59543,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":75320,"position":{"x":3250380,"y":-2060159},"radius":262144,"residual_x":0,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":3927,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":75320,"position":{"x":3341041,"y":1808646},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":60009,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":75320,"position":{"x":3691531,"y":-958071},"radius":262144,"residual_x":12,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":33800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":1,"xp_into_level":1}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[2],"collected_xp":1,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":74320,"position":{"x":3481430,"y":-2209751},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":74320,"position":{"x":3712480,"y":-2359342},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":74320,"position":{"x":3597010,"y":1909845},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":74320,"position":{"x":3852979,"y":2011044},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":74320,"position":{"x":3929032,"y":-1097196},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":74320,"position":{"x":4166534,"y":-1236321},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":19,"seed":305419896,"state":745431975},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"750a7273d34cbfc81f8bf651eea919967a23fdf3d2d468a1db6c71a6fedafb5e","tick":8,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6780792,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":59543,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":74320,"position":{"x":3712480,"y":-2359342},"radius":262144,"residual_x":48,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":3927,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":74320,"position":{"x":3852979,"y":2011044},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":60009,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":74320,"position":{"x":4166534,"y":-1236321},"radius":262144,"residual_x":24,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":32800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":73320,"position":{"x":3943531,"y":-2508933},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":73320,"position":{"x":4174581,"y":-2658525},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":73320,"position":{"x":4108948,"y":2112243},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":73320,"position":{"x":4364917,"y":2213442},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":73320,"position":{"x":4404036,"y":-1375446},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":73320,"position":{"x":4641537,"y":-1514571},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":19,"seed":305419896,"state":745431975},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"00c09cbc25c356bbe4e51f707e96ae4562ed3ed8f7a6f50e8b5eb38861ad0a67","tick":9,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6645351,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":59543,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":73320,"position":{"x":4174581,"y":-2658525},"radius":262144,"residual_x":36,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":3927,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":73320,"position":{"x":4364917,"y":2213442},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":60009,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":73320,"position":{"x":4641537,"y":-1514571},"radius":262144,"residual_x":36,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":31800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Jitter":{"direction":58173,"projectile_id":2,"raw_draw":1583474889,"timer_reset_units":2400,"turn_offset":-1370}},{"Moved":{"half_step":0,"life_remaining_units":72320,"position":{"x":4384052,"y":-2837088},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":72320,"position":{"x":4593523,"y":-3015651},"projectile_id":2}},{"Jitter":{"direction":4700,"projectile_id":3,"raw_draw":2465686587,"timer_reset_units":2400,"turn_offset":773}},{"Moved":{"half_step":0,"life_remaining_units":72320,"position":{"x":4612692,"y":2333318},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":72320,"position":{"x":4860466,"y":2453194},"projectile_id":3}},{"Jitter":{"direction":61041,"projectile_id":5,"raw_draw":2572438845,"timer_reset_units":2400,"turn_offset":1032}},{"Moved":{"half_step":0,"life_remaining_units":72320,"position":{"x":4891622,"y":-1629554},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":72320,"position":{"x":5141707,"y":-1744538},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":22,"seed":305419896,"state":1945162118},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"4457c86fe06394bbc661c696731630bde12096bf67832994426f4255823205d5","tick":10,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6509910,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":58173,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":72320,"position":{"x":4593523,"y":-3015651},"radius":262144,"residual_x":12,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":4700,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":72320,"position":{"x":4860466,"y":2453194},"radius":262144,"residual_x":48,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":61041,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":72320,"position":{"x":5141707,"y":-1744538},"radius":262144,"residual_x":12,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":30800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":71320,"position":{"x":4802994,"y":-3194214},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":71320,"position":{"x":5012464,"y":-3372777},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":71320,"position":{"x":5108241,"y":2573071},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":71320,"position":{"x":5356016,"y":2692947},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":71320,"position":{"x":5391792,"y":-1859521},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":71320,"position":{"x":5641876,"y":-1974504},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":22,"seed":305419896,"state":1945162118},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"d50e850cf57d1f0bb51f8c8d020f9e48862e273f0774f7772b4bf8b6fb41e1a3","tick":11,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6374469,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":58173,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":71320,"position":{"x":5012464,"y":-3372777},"radius":262144,"residual_x":48,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":4700,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":71320,"position":{"x":5356016,"y":2692947},"radius":262144,"residual_x":24,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":61041,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":71320,"position":{"x":5641876,"y":-1974504},"radius":262144,"residual_x":48,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":29800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":70320,"position":{"x":5221935,"y":-3551340},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":70320,"position":{"x":5431406,"y":-3729903},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":70320,"position":{"x":5603791,"y":2812824},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":70320,"position":{"x":5851566,"y":2932700},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":70320,"position":{"x":5891961,"y":-2089488},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":70320,"position":{"x":6142046,"y":-2204471},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":22,"seed":305419896,"state":1945162118},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"3e9363be21f10e10ec7f0eca8f597ecf881b2253830e3c97d809b1d9dd508ad6","tick":12,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6239028,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":58173,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":70320,"position":{"x":5431406,"y":-3729903},"radius":262144,"residual_x":24,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":4700,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":70320,"position":{"x":5851566,"y":2932700},"radius":262144,"residual_x":0,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":61041,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":70320,"position":{"x":6142046,"y":-2204471},"radius":262144,"residual_x":24,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":28800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Jitter":{"direction":62075,"projectile_id":2,"raw_draw":3754282509,"timer_reset_units":2400,"turn_offset":3902}},{"Moved":{"half_step":0,"life_remaining_units":69320,"position":{"x":5691642,"y":-3819569},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":69320,"position":{"x":5951878,"y":-3909234},"projectile_id":2}},{"Jitter":{"direction":9010,"projectile_id":3,"raw_draw":3922419717,"timer_reset_units":2400,"turn_offset":4310}},{"Moved":{"half_step":0,"life_remaining_units":69320,"position":{"x":6030351,"y":3141982},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":69320,"position":{"x":6209137,"y":3351264},"projectile_id":3}},{"Jitter":{"direction":63914,"projectile_id":5,"raw_draw":3330689889,"timer_reset_units":2400,"turn_offset":2873}},{"Moved":{"half_step":0,"life_remaining_units":69320,"position":{"x":6413975,"y":-2247101},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":69320,"position":{"x":6685904,"y":-2289731},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":25,"seed":305419896,"state":3144892261},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"3695a2dd5fe68413438836d7f7c2e03568fb1d7061d4e655e0feab0b0217519a","tick":13,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":6103587,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":62075,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":69320,"position":{"x":5951878,"y":-3909234},"radius":262144,"residual_x":48,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":9010,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":69320,"position":{"x":6209137,"y":3351264},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":63914,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":69320,"position":{"x":6685904,"y":-2289731},"radius":262144,"residual_x":24,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":27800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":68320,"position":{"x":6212115,"y":-3998900},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":68320,"position":{"x":6472351,"y":-4088566},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":68320,"position":{"x":6387922,"y":3560545},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":68320,"position":{"x":6566708,"y":3769827},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":68320,"position":{"x":6957833,"y":-2332361},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":68320,"position":{"x":7229762,"y":-2374991},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":25,"seed":305419896,"state":3144892261},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"486328c12f76fe7de00179377768103e8b79ea18f4d851d1ddd8689cb215c487","tick":14,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5968146,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":62075,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":68320,"position":{"x":6472351,"y":-4088566},"radius":262144,"residual_x":12,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":9010,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":68320,"position":{"x":6566708,"y":3769827},"radius":262144,"residual_x":24,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":63914,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":68320,"position":{"x":7229762,"y":-2374991},"radius":262144,"residual_x":24,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":26800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":67320,"position":{"x":6732587,"y":-4178232},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":67320,"position":{"x":6992823,"y":-4267898},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":67320,"position":{"x":6745494,"y":3979109},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":67320,"position":{"x":6924279,"y":4188391},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":67320,"position":{"x":7501691,"y":-2417621},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":67320,"position":{"x":7773620,"y":-2460251},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":25,"seed":305419896,"state":3144892261},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"1250fffd16a9f21af6190f46c99d5e1ba1313abbb9f4cef78125acb5a5f51a4b","tick":15,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5832705,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":62075,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":67320,"position":{"x":6992823,"y":-4267898},"radius":262144,"residual_x":36,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":9010,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":67320,"position":{"x":6924279,"y":4188391},"radius":262144,"residual_x":36,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":63914,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":67320,"position":{"x":7773620,"y":-2460251},"radius":262144,"residual_x":24,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":25800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Jitter":{"direction":58485,"projectile_id":2,"raw_draw":669356150,"timer_reset_units":2400,"turn_offset":-3590}},{"Moved":{"half_step":0,"life_remaining_units":66320,"position":{"x":7207540,"y":-4440119},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":66320,"position":{"x":7422256,"y":-4612340},"projectile_id":2}},{"Jitter":{"direction":8944,"projectile_id":3,"raw_draw":2120450157,"timer_reset_units":2400,"turn_offset":-66}},{"Moved":{"half_step":0,"life_remaining_units":66320,"position":{"x":7104384,"y":4396539},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":66320,"position":{"x":7284488,"y":4604686},"projectile_id":3}},{"Jitter":{"direction":60482,"projectile_id":5,"raw_draw":734341041,"timer_reset_units":2400,"turn_offset":-3432}},{"Moved":{"half_step":0,"life_remaining_units":66320,"position":{"x":8017186,"y":-2588465},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":66320,"position":{"x":8260753,"y":-2716678},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":28,"seed":305419896,"state":49655108},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"0b3a00ce49807675e45c569e2d807ba54f5f85bb30de8528ed1591064a68dfa4","tick":16,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5697264,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":58485,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":66320,"position":{"x":7422256,"y":-4612340},"radius":262144,"residual_x":48,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":8944,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":66320,"position":{"x":7284488,"y":4604686},"radius":262144,"residual_x":24,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":60482,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":66320,"position":{"x":8260753,"y":-2716678},"radius":262144,"residual_x":12,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":24800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":65320,"position":{"x":7636973,"y":-4784561},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":65320,"position":{"x":7851690,"y":-4956782},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":65320,"position":{"x":7464592,"y":4812834},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":65320,"position":{"x":7644697,"y":5020982},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":65320,"position":{"x":8504319,"y":-2844891},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":65320,"position":{"x":8747886,"y":-2973105},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":28,"seed":305419896,"state":49655108},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"7903a724cc32ba49f8fbe3962a02c073c8aafc362d372ff3d6c5b5832a1994b8","tick":17,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5561823,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":58485,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":65320,"position":{"x":7851690,"y":-4956782},"radius":262144,"residual_x":0,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":8944,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":65320,"position":{"x":7644697,"y":5020982},"radius":262144,"residual_x":12,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":60482,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":65320,"position":{"x":8747886,"y":-2973105},"radius":262144,"residual_x":0,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":23800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":64320,"position":{"x":8066406,"y":-5129003},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":64320,"position":{"x":8281123,"y":-5301224},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":64320,"position":{"x":7824801,"y":5229130},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":64320,"position":{"x":8004906,"y":5437278},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":64320,"position":{"x":8991452,"y":-3101318},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":64320,"position":{"x":9235018,"y":-3229532},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":28,"seed":305419896,"state":49655108},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"33e7741c6331f5fe44cebc7c38e3fa2f2b1bcc46ca9ab24e5282f701eafc4f09","tick":18,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5426382,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":58485,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":64320,"position":{"x":8281123,"y":-5301224},"radius":262144,"residual_x":12,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":8944,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":64320,"position":{"x":8004906,"y":5437278},"radius":262144,"residual_x":0,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":60482,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":64320,"position":{"x":9235018,"y":-3229532},"radius":262144,"residual_x":48,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":22800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Jitter":{"direction":60929,"projectile_id":2,"raw_draw":3153928490,"timer_reset_units":2400,"turn_offset":2444}},{"Moved":{"half_step":0,"life_remaining_units":63320,"position":{"x":8529960,"y":-5418887},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":63320,"position":{"x":8778798,"y":-5536550},"projectile_id":2}},{"Jitter":{"direction":5267,"projectile_id":3,"raw_draw":633213104,"timer_reset_units":2400,"turn_offset":-3677}},{"Moved":{"half_step":0,"life_remaining_units":63320,"position":{"x":8245801,"y":5570439},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":63320,"position":{"x":8486696,"y":5703600},"projectile_id":3}},{"Jitter":{"direction":56828,"projectile_id":5,"raw_draw":642611803,"timer_reset_units":2400,"turn_offset":-3654}},{"Moved":{"half_step":0,"life_remaining_units":63320,"position":{"x":9419789,"y":-3433551},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":63320,"position":{"x":9604560,"y":-3637570},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":31,"seed":305419896,"state":1249385251},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"5bc12e5b7dc4ae34f211372579b32668ff6235581b681da0c14d107eb95af5a4","tick":19,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5290941,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60929,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":63320,"position":{"x":8778798,"y":-5536550},"radius":262144,"residual_x":0,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":5267,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":63320,"position":{"x":8486696,"y":5703600},"radius":262144,"residual_x":24,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":56828,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":63320,"position":{"x":9604560,"y":-3637570},"radius":262144,"residual_x":0,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":21800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":62320,"position":{"x":9027635,"y":-5654213},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":62320,"position":{"x":9276472,"y":-5771876},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":62320,"position":{"x":8727591,"y":5836761},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":62320,"position":{"x":8968486,"y":5969922},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":62320,"position":{"x":9789330,"y":-3841589},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":62320,"position":{"x":9974101,"y":-4045608},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":31,"seed":305419896,"state":1249385251},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"fad8a2bb42daf80af2a1fce6eb7b628a262751ce4ed4fe87100fa3e495fb14e8","tick":20,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5155500,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60929,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":62320,"position":{"x":9276472,"y":-5771876},"radius":262144,"residual_x":48,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":5267,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":62320,"position":{"x":8968486,"y":5969922},"radius":262144,"residual_x":48,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":56828,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":62320,"position":{"x":9974101,"y":-4045608},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":20800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":61320,"position":{"x":9525310,"y":-5889539},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":61320,"position":{"x":9774147,"y":-6007202},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":61320,"position":{"x":9209382,"y":6103083},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":61320,"position":{"x":9450277,"y":6236244},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":61320,"position":{"x":10158871,"y":-4249628},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":61320,"position":{"x":10343642,"y":-4453647},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":31,"seed":305419896,"state":1249385251},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"6550f5f3307e60ffdff7ed89d742ad91cdb054d298968dc8384980b71088f66a","tick":21,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":5020059,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60929,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":61320,"position":{"x":9774147,"y":-6007202},"radius":262144,"residual_x":36,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":5267,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":61320,"position":{"x":9450277,"y":6236244},"radius":262144,"residual_x":12,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":56828,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":61320,"position":{"x":10343642,"y":-4453647},"radius":262144,"residual_x":24,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":19800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Jitter":{"direction":60743,"projectile_id":2,"raw_draw":2070967565,"timer_reset_units":2400,"turn_offset":-186}},{"Moved":{"half_step":0,"life_remaining_units":60320,"position":{"x":10020843,"y":-6129283},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":60320,"position":{"x":10267538,"y":-6251364},"projectile_id":2}},{"Jitter":{"direction":4438,"projectile_id":3,"raw_draw":1806184245,"timer_reset_units":2400,"turn_offset":-829}},{"Moved":{"half_step":0,"life_remaining_units":60320,"position":{"x":9700983,"y":6349858},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":60320,"position":{"x":9951690,"y":6463472},"projectile_id":3}},{"Jitter":{"direction":58884,"projectile_id":5,"raw_draw":2994277565,"timer_reset_units":2400,"turn_offset":2056}},{"Moved":{"half_step":0,"life_remaining_units":60320,"position":{"x":10564789,"y":-4617531},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":60320,"position":{"x":10785936,"y":-4781415},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":34,"seed":305419896,"state":2449115394},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"e2b99395a8dcc39d8102ce67b25a69dbb82e26f329e1d3dca2e5f3dd08008daa","tick":22,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":4884618,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60743,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":60320,"position":{"x":10267538,"y":-6251364},"radius":262144,"residual_x":24,"residual_y":0,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":4438,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":60320,"position":{"x":9951690,"y":6463472},"radius":262144,"residual_x":0,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400},{"chill_units":0,"damage":11,"direction":58884,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":60320,"position":{"x":10785936,"y":-4781415},"radius":262144,"residual_x":0,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":2400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":18800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":59320,"position":{"x":10514233,"y":-6373446},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":59320,"position":{"x":10760929,"y":-6495527},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":59320,"position":{"x":10202396,"y":6577086},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":59320,"position":{"x":10453102,"y":6690700},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":59320,"position":{"x":11007082,"y":-4945299},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":59320,"position":{"x":11228229,"y":-5109183},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":34,"seed":305419896,"state":2449115394},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"f8a6994c90814fcb7f185b49833f96d01c40189cde175577f2e8ff45e20b08e9","tick":23,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":4749177,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60743,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":59320,"position":{"x":10760929,"y":-6495527},"radius":262144,"residual_x":12,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":4438,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":59320,"position":{"x":10453102,"y":6690700},"radius":262144,"residual_x":48,"residual_y":48,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400},{"chill_units":0,"damage":11,"direction":58884,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":59320,"position":{"x":11228229,"y":-5109183},"radius":262144,"residual_x":36,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":1400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":17800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"advanced":true,"blocked":null,"casts":[],"collected_gems":[],"collected_xp":0,"created":[],"hero_damage_half":0,"hero_died":false,"hero_health":{"current":160,"max":160},"hits":[],"monster_events":[],"pending_level_ups":0,"progress":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"projectile_events":[{"Moved":{"half_step":0,"life_remaining_units":58320,"position":{"x":11007624,"y":-6617609},"projectile_id":2}},{"Moved":{"half_step":1,"life_remaining_units":58320,"position":{"x":11254320,"y":-6739690},"projectile_id":2}},{"Moved":{"half_step":0,"life_remaining_units":58320,"position":{"x":10703809,"y":6804315},"projectile_id":3}},{"Moved":{"half_step":1,"life_remaining_units":58320,"position":{"x":10954515,"y":6917929},"projectile_id":3}},{"Moved":{"half_step":0,"life_remaining_units":58320,"position":{"x":11449376,"y":-5273067},"projectile_id":5}},{"Moved":{"half_step":1,"life_remaining_units":58320,"position":{"x":11670523,"y":-5436951},"projectile_id":5}}],"rng":{"gameplay":{"begun":{},"draws":34,"seed":305419896,"state":2449115394},"item_ids":{"begun":{},"draws":0,"seed":3838027315,"state":3838027315},"run_seed":305419896,"shattered_light":{"begun":{},"draws":1,"seed":3819830434,"state":1356428951},"shattered_light_plan_seed":3511862796},"snapshot_hash":"92aedf118c3fa5410cbf809cd9174dd3320ee01f21e305b627756626f2f52ecf","tick":24,"view":{"actors":[{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":1,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"alive":true,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":76,"id":2,"kind":"zombie1","max_health_half":76,"mode":"normal","position":{"x":4613736,"y":0}},{"action_clock_units":0,"alive":false,"animation":{"unavailable":{"reason":"normal_mode_does_not_distinguish_idle_walk_or_stand"}},"chilled_for_units":0,"cooldown_units":0,"facing":{"x":-65536,"y":0},"health_half":0,"id":3,"kind":"fallen1","max_health_half":20,"mode":"normal","position":{"x":1310720,"y":0}}],"gems":[],"hero_health_half":160,"hero_max_health_half":160,"level":1,"pending_level_ups":0,"projectiles":[{"chill_units":0,"damage":11,"direction":60743,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"life_units":58320,"position":{"x":11254320,"y":-6739690},"radius":262144,"residual_x":0,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":4438,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"life_units":58320,"position":{"x":10954515,"y":6917929},"radius":262144,"residual_x":36,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":58884,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"life_units":58320,"position":{"x":11670523,"y":-5436951},"radius":262144,"residual_x":12,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"skills":[{"cooldown_remaining_units":0,"kind":"FireBolt","known":false},{"cooldown_remaining_units":16800,"kind":"ChargedBolt","known":true},{"cooldown_remaining_units":0,"kind":"IceBolt","known":false}],"total_xp":2,"xp_into_level":2}},{"final_snapshot":{"actors":[{"action_clock_units":0,"chilled_for_units":0,"cooldown_units":0,"definition":{"attacks":[{"event_frame":7,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":10},{"event_frame":8,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":15}],"chase_speed_units_per_second":90,"cold_effect_percent":-50,"damage_a1_half":9,"damage_a2_half":9,"experience_points":1,"kind":"fallen1","life_half":20,"melee_chance_percent":50,"radius_raw":720896,"stationary":false,"walk_speed_units_per_second":90},"facing":{"x":-65536,"y":0},"health":{"current":0,"max":20},"identity":1,"mode":"normal","position":{"x":2949120,"y":0}},{"action_clock_units":0,"chilled_for_units":0,"cooldown_units":0,"definition":{"attacks":[{"event_frame":9,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":16},{"event_frame":9,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":16}],"chase_speed_units_per_second":62,"cold_effect_percent":-50,"damage_a1_half":12,"damage_a2_half":15,"experience_points":2,"kind":"zombie1","life_half":76,"melee_chance_percent":100,"radius_raw":720896,"stationary":false,"walk_speed_units_per_second":34},"facing":{"x":-65536,"y":0},"health":{"current":76,"max":76},"identity":2,"mode":"normal","position":{"x":4613736,"y":0}},{"action_clock_units":0,"chilled_for_units":0,"cooldown_units":0,"definition":{"attacks":[{"event_frame":7,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":10},{"event_frame":8,"fps_denominator":1,"fps_numerator":25,"frames_per_direction":15}],"chase_speed_units_per_second":90,"cold_effect_percent":-50,"damage_a1_half":9,"damage_a2_half":9,"experience_points":1,"kind":"fallen1","life_half":20,"melee_chance_percent":50,"radius_raw":720896,"stationary":false,"walk_speed_units_per_second":90},"facing":{"x":-65536,"y":0},"health":{"current":0,"max":20},"identity":3,"mode":"normal","position":{"x":1310720,"y":0}}],"encounter_content_hash":"40b21d10639ea18e6c14ea98429fb2662a1693afb535c22740cd2575d982f0f2","experience":{"level":1,"pending_level_ups":0,"schema_version":1,"total_xp":2},"gems":{"gems":[],"next_id":3,"schema_version":1},"hero_health":{"current":160,"max":160},"profile":{"act":"act_i","attributes":{"dexterity":25,"energy":35,"strength":10,"vitality":10},"base_content_version":"d2rust.content/1:30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893","class":"sorceress","max_life":80,"max_mana":35,"opening_content_version":"d2rust.content/1:f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738","regular_cast_mana_cost":0,"starting_energy":35},"projectiles":{"next_id":6,"projectiles":[{"chill_units":0,"damage":11,"direction":60743,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":2,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"life_units":58320,"position":{"x":11254320,"y":-6739690},"radius":262144,"residual_x":0,"residual_y":24,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":4438,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":3,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"life_units":58320,"position":{"x":10954515,"y":6917929},"radius":262144,"residual_x":36,"residual_y":12,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400},{"chill_units":0,"damage":11,"direction":58884,"element":"Lightning","hit_ids":[],"hits_remaining":1,"id":5,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215},"life_units":58320,"position":{"x":11670523,"y":-5436951},"radius":262144,"residual_x":12,"residual_y":36,"skill":"ChargedBolt","speed_units_per_second":252,"timer_units":400}],"schema_version":1},"scenario":"staged_fixture","schema_version":1,"skills":{"cooldowns":[0,16800,0],"known":[false,true,false],"schema_version":1}}}]"#;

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

fn point_raw(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_raw(x, y).expect("bounded raw point")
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
        let level = world.level();
        let pending = world.pending_level_ups();
        // Source `gainLevelLife` adds 8 half to current AND max per level; spaced Fallen are
        // killed before reaching the hero, so the hero is always at full (but rising) life.
        let expected_health = 160 + 8 * (level - 1);
        assert_eq!(
            outcome.hero_health_after.current(),
            expected_health,
            "spaced Fallen must be killed before reaching the hero"
        );
        assert_eq!(outcome.hero_health_after.max(), expected_health);
        assert_eq!(world.hero_health().current(), expected_health);
        assert_eq!(world.hero_health().max(), expected_health);
        if level == 2 && !reached_level_two {
            reached_level_two = true;
            assert_eq!(world.total_xp(), 5);
            assert_eq!(pending, 1);
            assert_eq!(world.xp_into_level(), 0);
            assert_eq!(outcome.pending_level_ups, 1);
            assert!(!outcome.hero_died);
            let view = world.view();
            assert_eq!(view.hero_health_half, 168);
            assert_eq!(view.hero_max_health_half, 168);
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
            assert_eq!(outcome.hero_health_after.current(), 176);
            assert_eq!(outcome.hero_health_after.max(), 176);
            assert_eq!(world.view().hero_health_half, 176);
            assert_eq!(world.view().hero_max_health_half, 176);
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
    assert_eq!(
        (world.hero_health().current(), world.hero_health().max()),
        (176, 176)
    );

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
        (world.hero_health().current(), world.hero_health().max()),
        (176, 176),
        "failed level-3 curve gain must not add level life"
    );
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
    // Source synchronous kill (`hitEnemy` skips `e.dead`, `damageEnemy` -> `kill` marks dead):
    // only four collisions exist. The fourth (fatal) hit marks the Zombie dead before the
    // fifth spark's collision check, so spark #5 skips the dead body and stays in flight.
    assert_eq!(outcome.hits.len(), 4);
    let expected_applied = [22_u32, 22, 22, 10];
    let expected_health_after = [54_u32, 32, 10, 0];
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
        assert_eq!(hit.damage.half_step, 0);
        assert_eq!(hit.actor, MonsterId::new(1));
        assert_eq!(hit.applied_half, expected_applied[index]);
        assert_eq!(
            hit.actor_health_after.current(),
            expected_health_after[index]
        );
        assert_eq!(hit.actor_health_after.max(), 76);
        if index == 3 {
            assert!(hit.killed);
            let notice = hit.kill_notice.expect("fatal fourth hit kill notice");
            assert_eq!(notice.foe_id, MonsterId::new(1));
            assert_eq!(notice.spot, point_units(17, 0));
            assert_eq!(notice.experience_points, 2);
            assert_eq!(hit.gem_spawned.map(|gem| gem.get()), Some(1));
        } else {
            assert!(!hit.killed);
            assert!(hit.kill_notice.is_none());
            assert!(hit.gem_spawned.is_none());
        }
    }
    // Only the four hit projectiles are consumed; the fifth spark has no hit/expiry event.
    let expired_ids: Vec<u64> = outcome
        .projectile_events
        .iter()
        .filter_map(|event| match event {
            ProjectileEvent::Expired(expiry)
                if expiry.reason == d2s_sim::projectiles::ExpiryReason::HitConsumed =>
            {
                Some(expiry.projectile_id.get())
            }
            _ => None,
        })
        .collect();
    assert_eq!(expired_ids, vec![1, 2, 3, 4]);
    assert!(outcome.projectile_events.iter().all(|event| match event {
        ProjectileEvent::Hit(record) => record.projectile_id != ProjectileId::new(5),
        ProjectileEvent::Expired(expiry) => expiry.projectile_id != ProjectileId::new(5),
        _ => true,
    }));
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().health().current(),
        0
    );
    assert_eq!(world.projectiles().len(), 1);
    assert_eq!(
        world.projectiles().next_id(),
        6,
        "monotonic store next_id preserved"
    );
    let fifth = world
        .projectiles()
        .get_required(ProjectileId::new(5))
        .expect("fifth Charged spark remains in flight");
    assert_eq!(fifth.skill(), SkillKind::ChargedBolt);
    assert_eq!(fifth.hits_remaining(), 1);
    assert!(fifth.hit_ids().is_empty());
    assert_eq!(fifth.direction(), Turn::from_raw(63_261));
    assert_eq!(fifth.position(), point_raw(537_457, -119_121));
    assert_eq!(fifth.residual_x(), 12);
    assert_eq!(fifth.residual_y(), 36);
    assert_eq!(fifth.life_units(), 81_320);
    assert_eq!(fifth.timer_units(), 2_400);
    assert_eq!(world.total_xp(), 0, "kill at x=17 is not collected yet");
    assert_eq!(world.gems().gem_count(), 1);
    let gem = world.gems().gems()[0];
    assert_eq!(gem.id().get(), 1);
    assert_eq!(gem.value_xp(), 2);
    assert_eq!(gem.worth_xp(), 2);
    assert!(gem.is_magnet());
    assert_eq!(gem.position(), point_raw(283_989, 0));

    let mut expected_random = SimRandom::new(seed);
    let mut raws = Vec::new();
    for _ in 0..12 {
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
            ProjectileEvent::Jitter(jitter) => Some(jitter),
            _ => None,
        })
        .collect();
    assert_eq!(jitter_events.len(), 5);
    for (index, jitter) in jitter_events.iter().enumerate() {
        assert_eq!(jitter.projectile_id, ProjectileId::new(index as u64 + 1));
        assert_eq!(jitter.raw_draw, raws[6 + index]);
    }

    // Next tick: the gem is collected (XP 2, level 1, no pending level-up); the fifth spark
    // continues in flight, no cast (cooldown still positive) and no extra RNG draw.
    let second = step(&mut world, 2, 0, 0, &mut rng);
    assert!(second.advanced);
    assert!(second.hits.is_empty());
    assert!(second.skill_phase.casts.is_empty());
    assert!(
        second
            .projectile_events
            .iter()
            .all(|event| !matches!(event, ProjectileEvent::Jitter(_)))
    );
    assert_eq!(second.pickup.collected_gems.len(), 1);
    assert_eq!(second.pickup.collected_gems[0].get(), 1);
    assert_eq!(second.pickup.collected_xp, 2);
    assert_eq!(second.pickup.progress.level(), 1);
    assert_eq!(second.pickup.progress.total_xp(), 2);
    assert_eq!(second.pickup.progress.pending_level_ups(), 0);
    assert!(second.pickup.levelled.is_empty());
    assert_eq!(world.total_xp(), 2);
    assert_eq!(world.level(), 1);
    assert_eq!(world.pending_level_ups(), 0);
    assert_eq!(world.gems().gem_count(), 0);
    let fifth = world
        .projectiles()
        .get_required(ProjectileId::new(5))
        .unwrap();
    assert_eq!(fifth.position(), point_raw(1_074_914, -238_241));
    assert_eq!(fifth.life_units(), 80_320);
    assert_eq!(fifth.timer_units(), 1_400);
    assert_eq!(fifth.direction(), Turn::from_raw(63_261));
    assert_eq!(rng.gameplay().draw_count(), 11);

    // Tick 3: timer 400, no jitter draw, spark moves again.
    let third = step(&mut world, 3, 0, 0, &mut rng);
    assert!(third.hits.is_empty());
    assert!(third.pickup.collected_gems.is_empty());
    let fifth = world
        .projectiles()
        .get_required(ProjectileId::new(5))
        .unwrap();
    assert_eq!(fifth.position(), point_raw(1_612_371, -357_362));
    assert_eq!(fifth.life_units(), 79_320);
    assert_eq!(fifth.timer_units(), 400);
    assert_eq!(rng.gameplay().draw_count(), 11);

    // Tick 4: the remaining live spark's jitter consumes the canonical next gameplay draw.
    let fourth = step(&mut world, 4, 0, 0, &mut rng);
    assert!(fourth.hits.is_empty());
    let tick4_jitter: Vec<_> = fourth
        .projectile_events
        .iter()
        .filter_map(|event| match event {
            ProjectileEvent::Jitter(jitter) => Some(jitter),
            _ => None,
        })
        .collect();
    assert_eq!(tick4_jitter.len(), 1);
    assert_eq!(tick4_jitter[0].projectile_id, ProjectileId::new(5));
    assert_eq!(tick4_jitter[0].raw_draw, raws[11]);
    let expected_offset = centered_u32_to_turn_offset(raws[11], CHARGED_BOLT_JITTER.veer_half_turn)
        .expect("canonical jitter turn offset");
    assert_eq!(tick4_jitter[0].turn_offset, expected_offset);
    let expected_direction = apply_turn_delta(Turn::from_raw(63_261), expected_offset);
    assert_eq!(expected_direction, Turn::from_raw(1_710));
    let fifth = world
        .projectiles()
        .get_required(ProjectileId::new(5))
        .unwrap();
    assert_eq!(fifth.direction(), expected_direction);
    assert_eq!(fifth.position(), point_raw(2_155_490, -267_515));
    assert_eq!(fifth.life_units(), 78_320);
    assert_eq!(fifth.timer_units(), 2_400);
    assert_eq!(rng.gameplay().draw_count(), 12);

    // Continue until natural lifetime expiry: no phantom collisions, every draw is a jitter
    // draw of the one remaining live spark, and XP stays at the collected 2.
    let mut jitter_events_total = 6_u64; // five at tick 1 + one at tick 4
    let mut tick_number = 5_u64;
    while tick_number <= 120 && !world.projectiles().is_empty() {
        let outcome = step(&mut world, tick_number, 0, 0, &mut rng);
        assert!(outcome.hits.is_empty());
        assert!(outcome.pickup.collected_gems.is_empty());
        assert!(outcome.skill_phase.casts.is_empty());
        jitter_events_total += outcome
            .projectile_events
            .iter()
            .filter(|event| matches!(event, ProjectileEvent::Jitter(_)))
            .count() as u64;
        tick_number += 1;
    }
    assert!(world.projectiles().is_empty(), "spark expires by lifetime");
    assert_eq!(world.projectiles().next_id(), 6);
    assert_eq!(
        rng.gameplay().draw_count(),
        1 + 5 + jitter_events_total,
        "monster pick + fan draws + one canonical jitter draw per jitter event"
    );
    assert_eq!(world.total_xp(), 2);
    assert_eq!(world.pending_level_ups(), 0);
}

#[test]
fn charged_late_fatal_half_step_one_hit_skips_fifth_spark() {
    let fx = fixtures();
    let seed = 1;
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 17, 0)],
    );
    let mut rng = rng_streams(seed);
    let outcome = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(outcome.hits.len(), 4);
    let half_steps: Vec<u8> = outcome
        .hits
        .iter()
        .map(|hit| hit.damage.half_step)
        .collect();
    assert_eq!(
        half_steps,
        vec![0, 0, 0, 1],
        "fatal hit happens at late half-step"
    );
    assert_eq!(
        outcome
            .hits
            .iter()
            .map(|hit| hit.applied_half)
            .collect::<Vec<_>>(),
        vec![22, 22, 22, 10]
    );
    assert!(!outcome.hits[2].killed);
    assert!(outcome.hits[3].killed);
    assert_eq!(
        outcome.hits[3]
            .kill_notice
            .expect("kill notice")
            .experience_points,
        2
    );
    assert_eq!(outcome.hits[3].gem_spawned.map(|gem| gem.get()), Some(1));
    assert_eq!(
        outcome.hits.iter().filter(|hit| hit.killed).count(),
        1,
        "one kill and one gem only"
    );
    assert!(outcome.projectile_events.iter().all(|event| match event {
        ProjectileEvent::Hit(record) => record.projectile_id != ProjectileId::new(5),
        ProjectileEvent::Expired(expiry) => expiry.projectile_id != ProjectileId::new(5),
        _ => true,
    }));
    assert_eq!(world.projectiles().len(), 1);
    let fifth = world
        .projectiles()
        .get_required(ProjectileId::new(5))
        .unwrap();
    assert_eq!(fifth.position(), point_raw(524_680, -166_606));
    assert_eq!(fifth.direction(), Turn::from_raw(62_329));
    assert_eq!(fifth.hits_remaining(), 1);
    assert!(fifth.hit_ids().is_empty());
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().health().current(),
        0
    );
    assert_eq!(world.total_xp(), 0);
    assert_eq!(world.gems().gem_count(), 1);
    assert_eq!(rng.gameplay().draw_count(), 11);
    let fifth_position = fifth.position();

    // Next tick: the gem is collected and the late-fatal survivor continues moving.
    let second = step(&mut world, 2, 0, 0, &mut rng);
    assert!(second.hits.is_empty());
    assert_eq!(second.pickup.collected_gems.len(), 1);
    assert_eq!(second.pickup.collected_xp, 2);
    assert_eq!(world.total_xp(), 2);
    let moved = world
        .projectiles()
        .get_required(ProjectileId::new(5))
        .unwrap();
    assert_ne!(moved.position(), fifth_position);
    assert_eq!(moved.hits_remaining(), 1);
    assert!(moved.hit_ids().is_empty());
    assert_eq!(rng.gameplay().draw_count(), 11);
}

#[test]
fn charged_multi_actor_kill_skips_dead_target_and_hits_live_actor() {
    let fx = fixtures();
    let seed = 0;
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 17, 0),
            spawn(2, MonsterKind::Zombie1, 17, 0),
        ],
    );
    let mut rng = rng_streams(seed);
    let outcome = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(outcome.hits.len(), 5);
    // Stable target order: spark 1 kills Fallen 1; sparks 2..5 skip the now-dead Fallen 1
    // body and collide with the live Zombie 2 at the same staged point until it dies.
    assert_eq!(
        outcome
            .hits
            .iter()
            .map(|hit| (hit.actor.get(), hit.damage.half_step))
            .collect::<Vec<_>>(),
        vec![(1, 0), (2, 0), (2, 0), (2, 0), (2, 0)]
    );
    assert_eq!(
        outcome
            .hits
            .iter()
            .map(|hit| hit.damage.projectile_id.get())
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    assert_eq!(
        outcome
            .hits
            .iter()
            .map(|hit| hit.applied_half)
            .collect::<Vec<_>>(),
        vec![20, 22, 22, 22, 10]
    );
    assert_eq!(
        outcome
            .hits
            .iter()
            .map(|hit| hit.killed)
            .collect::<Vec<_>>(),
        vec![true, false, false, false, true]
    );
    let fallen_notice = outcome.hits[0].kill_notice.expect("Fallen kill notice");
    assert_eq!(fallen_notice.foe_id, MonsterId::new(1));
    assert_eq!(fallen_notice.experience_points, 1);
    assert_eq!(outcome.hits[0].gem_spawned.map(|gem| gem.get()), Some(1));
    for hit in &outcome.hits[1..4] {
        assert!(hit.kill_notice.is_none());
        assert!(hit.gem_spawned.is_none());
    }
    let zombie_notice = outcome.hits[4].kill_notice.expect("Zombie kill notice");
    assert_eq!(zombie_notice.foe_id, MonsterId::new(2));
    assert_eq!(zombie_notice.experience_points, 2);
    assert_eq!(outcome.hits[4].gem_spawned.map(|gem| gem.get()), Some(2));
    assert!(
        world
            .actors()
            .iter()
            .all(|actor| actor.health().current() == 0)
    );
    assert!(world.projectiles().is_empty());
    assert_eq!(world.projectiles().next_id(), 6);
    assert_eq!(world.total_xp(), 0);
    assert_eq!(world.gems().gem_count(), 2);
    let gems = world.gems().gems();
    assert_eq!(
        (gems[0].id().get(), gems[0].value_xp(), gems[0].worth_xp()),
        (1, 1, 1)
    );
    assert_eq!(
        (gems[1].id().get(), gems[1].value_xp(), gems[1].worth_xp()),
        (2, 2, 2)
    );
    assert!(gems.iter().all(|gem| gem.is_magnet()));

    // Two AttackStarted draws in the monster phase, five fan draws, five jitter draws.
    let mut expected_random = SimRandom::new(seed);
    let mut raws = Vec::new();
    for _ in 0..13 {
        raws.push(expected_random.next_raw().expect("deterministic raw draw"));
    }
    assert_eq!(
        outcome
            .monster_events
            .iter()
            .filter(|event| matches!(event, MonsterTickEvent::AttackStarted { .. }))
            .count(),
        2
    );
    assert_eq!(rng.gameplay().draw_count(), 13);
    assert_eq!(rng.item_ids().draw_count(), 0);
    assert_eq!(rng.shattered_light().draw_count(), 1);
    let cast = &outcome.skill_phase.casts[0];
    for (index, draw) in cast.rng_draws.iter().enumerate() {
        assert_eq!(draw.raw_draw, raws[3 + index]);
    }
    let jitter_events: Vec<_> = outcome
        .projectile_events
        .iter()
        .filter_map(|event| match event {
            ProjectileEvent::Jitter(jitter) => Some(jitter),
            _ => None,
        })
        .collect();
    assert_eq!(jitter_events.len(), 5);
    for (index, jitter) in jitter_events.iter().enumerate() {
        assert_eq!(jitter.projectile_id, ProjectileId::new(index as u64 + 1));
        assert_eq!(jitter.raw_draw, raws[8 + index]);
    }

    // Next tick both same-frame gems are collected: 1 + 2 = 3 XP, level 1, no pending level-up.
    let second = step(&mut world, 2, 0, 0, &mut rng);
    assert!(second.hits.is_empty());
    assert!(second.skill_phase.casts.is_empty());
    assert_eq!(
        second
            .pickup
            .collected_gems
            .iter()
            .map(|gem| gem.get())
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(second.pickup.collected_xp, 3);
    assert_eq!(second.pickup.progress.level(), 1);
    assert_eq!(second.pickup.progress.total_xp(), 3);
    assert_eq!(second.pickup.progress.pending_level_ups(), 0);
    assert!(second.pickup.levelled.is_empty());
    assert_eq!(world.gems().gem_count(), 0);
    assert_eq!(world.total_xp(), 3);
    assert_eq!(world.xp_into_level(), 3);
    assert_eq!(world.level(), 1);
    assert_eq!(world.pending_level_ups(), 0);
    assert_eq!(rng.gameplay().draw_count(), 13);
}

#[test]
fn hit_gem_and_pickup_errors_after_prior_phases_roll_back_world_and_rng() {
    let fx = fixtures();

    // (1) Gem spawn failure after the monster draw, five fan draws, four jitter draws, three
    // staged non-fatal hits and the fourth fatal hit: whole world + RNG roll back.
    let world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 17, 0)],
    );
    let mut value = snapshot_value(&world);
    value["gems"]["next_id"] = json!(MAX_SAFE_INTEGER);
    let mut world = restore_value(&fx, value).expect("max gem counter snapshot restores");
    let mut rng = rng_streams(42);
    let before_world = snapshot_value(&world);
    let before_rng = rng_value(&rng);
    let error = world
        .step(tick(1), point_units(0, 0), &mut rng)
        .expect_err("gem spawn at max counter must fail after prior hits");
    assert_eq!(
        error,
        NormalWorldError::Pickup(PickupError::MaxSafeIdOverflow)
    );
    assert_eq!(snapshot_value(&world), before_world);
    assert_eq!(rng_value(&rng), before_rng);
    assert_eq!(rng.gameplay().draw_count(), 0);
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().health().current(),
        76
    );
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().mode(),
        MonsterMode::Normal
    );
    assert!(world.projectiles().is_empty());
    assert_eq!(world.gems().gem_count(), 0);
    assert_eq!(world.gems().next_id(), MAX_SAFE_INTEGER);
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::ChargedBolt)
            .remaining_units(),
        0
    );

    // (2) Pickup XP-curve failure after the monster phase, skill fan/jitter draws, a fatal hit
    // and in-frame gem spawn within strict collection radius: whole world + RNG roll back.
    let world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Fallen1, 12, 0)],
    );
    let mut value = snapshot_value(&world);
    value["experience"] = json!({
        "schema_version": 1,
        "level": 3,
        "total_xp": 14,
        "pending_level_ups": 2,
    });
    // Level 3 max half health is 160 + 2*8 = 176; current keeps its prior 160 (partial).
    value["hero_health"] = json!({"current": 160, "max": 176});
    let mut world = restore_value(&fx, value).expect("level-3 pending snapshot restores");
    assert_eq!(
        (world.hero_health().current(), world.hero_health().max()),
        (160, 176)
    );
    assert_eq!(world.level(), 3);
    assert_eq!(world.total_xp(), 14);
    assert_eq!(world.pending_level_ups(), 2);
    let mut rng = rng_streams(0);
    let before_world = snapshot_value(&world);
    let before_rng = rng_value(&rng);
    let error = world
        .step(tick(1), point_units(0, 0), &mut rng)
        .expect_err("collecting XP past level 3 must fail after hit/gem spawn");
    assert_eq!(
        error,
        NormalWorldError::Pickup(PickupError::UnsupportedSubsequentCurve)
    );
    assert_eq!(snapshot_value(&world), before_world);
    assert_eq!(rng_value(&rng), before_rng);
    assert_eq!(rng.gameplay().draw_count(), 0);
    assert_eq!(world.total_xp(), 14);
    assert_eq!(world.pending_level_ups(), 2);
    assert_eq!(
        (world.hero_health().current(), world.hero_health().max()),
        (160, 176),
        "failed pickup curve must not add level life or alter health"
    );
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().health().current(),
        20
    );
    assert_eq!(
        world.actor(MonsterId::new(1)).unwrap().mode(),
        MonsterMode::Normal
    );
    assert!(world.projectiles().is_empty());
    assert_eq!(world.gems().gem_count(), 0);
    assert_eq!(world.gems().next_id(), 1);
    assert_eq!(
        world
            .skills()
            .cooldown(SkillKind::ChargedBolt)
            .remaining_units(),
        0
    );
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
        assert_eq!(outcome.hits[0].gem_spawned.map(|gem| gem.get()), Some(1));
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

    // Case 3: cap reached after the first spark has already jittered and applied its staged
    // non-fatal hit, during the second spark's jitter draw in the same tick. The whole world
    // (actor health, projectile store, cooldown, gems/XP) and RNG still roll back byte-for-byte.
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 17, 0)],
    );
    let mut rng = rng_with_draws(&rng_streams(42), MAX_SAFE_INTEGER - 7);
    let before_world = snapshot_value(&world);
    let before_rng = rng_value(&rng);
    let error = world
        .step(tick(1), point_units(0, 0), &mut rng)
        .expect_err("RNG cap during second spark after first hit");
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
    assert_eq!(world.gems().gem_count(), 0);
    assert_eq!(world.gems().next_id(), 1);
    assert_eq!(world.total_xp(), 0);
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
// Restore validation: projectiles bound to verified SkillRules and actors
// ---------------------------------------------------------------------------

fn fire_midflight_world(fx: &Fixtures) -> (NormalCombatWorld, RngStreams) {
    let mut world = build(
        fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[spawn(1, MonsterKind::Zombie1, 200, 0)],
    );
    let mut rng = rng_streams(7);
    let outcome = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(outcome.skill_phase.created.len(), 1);
    assert!(outcome.hits.is_empty());
    assert_eq!(world.projectiles().len(), 1);
    let projectile = world
        .projectiles()
        .get_required(ProjectileId::new(1))
        .expect("fire projectile mid-flight");
    assert_eq!(projectile.skill(), SkillKind::FireBolt);
    assert_eq!(projectile.life_units(), 41_000);
    assert_eq!(projectile.timer_units(), -1_000);
    (world, rng)
}

#[test]
fn restore_binds_inflight_projectiles_to_verified_skill_rules() {
    let fx = fixtures();
    let (mut world, rng) = fire_midflight_world(&fx);
    let baseline = snapshot_value(&world);
    assert_json_integer_only(&baseline);

    // Valid mid-flight snapshot restores byte-identically.
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(baseline.clone()).expect("valid snapshot parses");
    let text_before = serde_json::to_string(&parsed).unwrap();
    let restored =
        NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter).expect("valid");
    assert_eq!(restored, world);
    assert_eq!(
        serde_json::to_string(&restored.snapshot()).unwrap(),
        text_before,
        "valid round-trip preserves snapshot bytes"
    );

    // Reviewer reproductions: generic positives/ranges that contradict the verified rule.
    for (field, value, expect_binding) in [
        ("damage", json!(100u32), true),
        ("speed_units_per_second", json!(1_000u32), true),
        ("radius", json!(i64::from(30_i32) * 65_536), true),
        ("life_units", json!(999_000_i64), false),
        ("timer_units", json!(-500_i64), false),
    ] {
        let mut tampered = baseline.clone();
        tampered["projectiles"]["projectiles"][0][field] = value;
        let snap: NormalWorldSnapshot = serde_json::from_value(tampered).unwrap_or_else(|error| {
            panic!("{field}: generic structure should still parse: {error}")
        });
        let error = NormalCombatWorld::restore(snap, &fx.base, &fx.opening, &fx.encounter)
            .expect_err("tampered projectile must fail restore");
        if expect_binding {
            assert!(
                matches!(error, NormalWorldError::ContentBindingMismatch { .. }),
                "{field}: unexpected error {error:?}"
            );
        } else {
            assert!(
                matches!(error, NormalWorldError::InvalidSnapshot { .. }),
                "{field}: unexpected error {error:?}"
            );
        }
    }

    // Cross-skill wiring: Fire with Charged jitter or an Ice/Fire chill value must fail at
    // deserialization or restore, never be silently accepted.
    for (field, value) in [
        (
            "jitter",
            json!({"draws_per_tick": 1, "timer_reset_units": 2400, "veer_half_turn": 5215}),
        ),
        ("chill_units", json!(1_i64)),
        ("hits_remaining", json!(2_u32)),
        ("hit_ids", json!([1_u32])),
    ] {
        let mut tampered = baseline.clone();
        tampered["projectiles"]["projectiles"][0][field] = value;
        let accepted = serde_json::from_value::<NormalWorldSnapshot>(tampered)
            .ok()
            .and_then(|snap| {
                NormalCombatWorld::restore(snap, &fx.base, &fx.opening, &fx.encounter).ok()
            });
        assert!(accepted.is_none(), "cross-skill {field} must be rejected");
    }

    // Charged mid-flight: generic-positive damage/speed/radius conflicts with its rule.
    let mut charged = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 200, 0)],
    );
    let mut charged_rng = rng_streams(9);
    let charged_outcome = step(&mut charged, 1, 0, 0, &mut charged_rng);
    assert_eq!(charged_outcome.skill_phase.created.len(), 5);
    assert!(!charged.projectiles().is_empty());
    let charged_baseline = snapshot_value(&charged);
    let charged_parsed: NormalWorldSnapshot =
        serde_json::from_value(charged_baseline.clone()).expect("charged snapshot parses");
    assert_eq!(
        NormalCombatWorld::restore(charged_parsed, &fx.base, &fx.opening, &fx.encounter)
            .expect("valid charged mid-flight restores"),
        charged
    );
    for (field, value) in [
        ("damage", json!(21_u32)),
        ("speed_units_per_second", json!(420_u32)),
        ("radius", json!(i64::from(5_i32) * 65_536)),
        ("life_units", json!(82_320_i64)),
        ("timer_units", json!(2_000_i64)),
    ] {
        let mut tampered = charged_baseline.clone();
        tampered["projectiles"]["projectiles"][0][field] = value;
        let accepted = serde_json::from_value::<NormalWorldSnapshot>(tampered)
            .ok()
            .and_then(|snap| {
                NormalCombatWorld::restore(snap, &fx.base, &fx.opening, &fx.encounter).ok()
            });
        assert!(
            accepted.is_none(),
            "charged mid-flight {field} must be rejected"
        );
    }

    // Failed restores did not mutate the original world, its projectile IDs or the RNG.
    assert_eq!(snapshot_value(&world), baseline);
    let mut baseline_world = world.clone();
    let mut baseline_rng = rng.clone();
    let mut continuation_rng = rng.clone();
    let original_outcome = world
        .step(tick(2), point_units(0, 0), &mut continuation_rng)
        .expect("original continues");
    let baseline_outcome = baseline_world
        .step(tick(2), point_units(0, 0), &mut baseline_rng)
        .expect("baseline continues");
    assert_eq!(original_outcome, baseline_outcome);
    assert_eq!(snapshot_value(&world), snapshot_value(&baseline_world));
    assert_eq!(rng_value(&continuation_rng), rng_value(&baseline_rng));
    assert_eq!(world.projectiles().next_id(), 2);
}

#[test]
fn restore_requires_existing_actors_for_ice_hit_history_and_midflight_resume() {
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
    let mut hit_tick = 1_u64;
    let mut ice_snapshot = None;
    while hit_tick <= 8 {
        let outcome = step(&mut world, hit_tick, 0, 0, &mut rng);
        if !outcome.hits.is_empty() {
            assert_eq!(outcome.hits.len(), 1);
            assert_eq!(outcome.hits[0].damage.target, FoeId::new(1));
            let projectile = world
                .projectiles()
                .get_required(ProjectileId::new(1))
                .expect("piercing Ice Bolt");
            assert_eq!(projectile.hit_ids(), &[FoeId::new(1)]);
            assert_eq!(projectile.hits_remaining(), 1);
            ice_snapshot = Some((hit_tick, snapshot_value(&world), rng_value(&rng)));
            break;
        }
        hit_tick += 1;
    }
    let (hit_tick, baseline, rng_before) = ice_snapshot.expect("first Ice hit tick");
    assert_eq!(world.actors().len(), 2);
    assert_eq!(world.actors()[0].identity(), MonsterId::new(1));

    // Existing already-hit actor (Fallen 1, now dead) is legitimate and must resume exactly.
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(baseline.clone()).expect("legit Ice pierce snapshot parses");
    let text = serde_json::to_string(&parsed).unwrap();
    let mut restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("existing how-to hit actor is valid");
    assert_eq!(
        serde_json::to_string(&restored.snapshot()).unwrap(),
        text,
        "legit Ice pierce snapshot round-trips byte-identically"
    );
    let mut original = world.clone();
    let mut original_rng = rng.clone();
    let mut restored_rng = rng.clone();
    let mut restored_hits = Vec::new();
    let mut original_hits = Vec::new();
    for continuation in hit_tick + 1..=hit_tick + 8 {
        let original_outcome = original
            .step(tick(continuation), point_units(0, 0), &mut original_rng)
            .expect("original continuation");
        let restored_outcome = restored
            .step(tick(continuation), point_units(0, 0), &mut restored_rng)
            .expect("restored continuation");
        assert_eq!(original_outcome, restored_outcome);
        assert_eq!(snapshot_value(&original), snapshot_value(&restored));
        assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
        original_hits.extend(original_outcome.hits.iter().cloned());
        restored_hits.extend(restored_outcome.hits.iter().cloned());
    }
    assert_eq!(original_hits, restored_hits);
    assert_eq!(restored_hits.len(), 1, "only the live Zombie 2 is hit next");
    assert_eq!(restored_hits[0].damage.target, FoeId::new(2));
    assert_eq!(restored_hits[0].actor, MonsterId::new(2));
    assert_eq!(restored_hits[0].damage.projectile_id, ProjectileId::new(1));
    assert_eq!(restored_hits[0].applied_half, 36);
    assert!(!restored_hits[0].killed);
    assert_eq!(restored.actors()[0].health().current(), 0);
    assert_eq!(restored.actors()[1].health().current(), 40);
    let chilled = restored.actors()[1].chilled_for_units();
    assert!(chilled > 0 && chilled <= 36_000 && chilled % 1_000 == 0);
    assert_eq!(
        restored_hits[0]
            .damage
            .chill
            .as_ref()
            .expect("hit carries Ice chill metadata")
            .duration_units,
        36_000
    );
    assert!(restored.projectiles().is_empty());
    // Only the original Fallen kill gem was ever minted (1 XP) and it was collected during the
    // continuation; the piercing hit on the Zombie never re-killed or re-emitted Fallen 1.
    assert_eq!(restored.gems().gem_count(), 0);
    assert_eq!(restored.total_xp(), 1);
    assert_eq!(restored.pending_level_ups(), 0);

    // Fabricated already-hit identity 999: absent from authoritative actors -> reject. The
    // snapshot still satisfies generic ordering/strike-count invariants at parse time.
    let mut fabricated = baseline.clone();
    fabricated["projectiles"]["projectiles"][0]["hit_ids"] = json!([999_u32]);
    fabricated["projectiles"]["projectiles"][0]["hits_remaining"] = json!(1_u32);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(fabricated).expect("generic hit-history shape parses");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("absent hit target must fail");
    assert!(
        matches!(error, NormalWorldError::InvalidSnapshot { .. }),
        "unexpected error {error:?}"
    );

    // Ice with Fire chill (0) and Ice with Charged jitter reject at parse or restore.
    for (field, value) in [
        ("chill_units", json!(0_i64)),
        (
            "jitter",
            json!({"draws_per_tick": 1, "timer_reset_units": 2400, "veer_half_turn": 5215}),
        ),
        ("hits_remaining", json!(2_u32)),
        ("damage", json!(17_u32)),
    ] {
        let mut tampered = baseline.clone();
        tampered["projectiles"]["projectiles"][0][field] = value;
        let accepted = serde_json::from_value::<NormalWorldSnapshot>(tampered)
            .ok()
            .and_then(|snap| {
                NormalCombatWorld::restore(snap, &fx.base, &fx.opening, &fx.encounter).ok()
            });
        assert!(accepted.is_none(), "Ice tamper {field} must be rejected");
    }
    assert_eq!(snapshot_value(&world), baseline);
    assert_eq!(rng_value(&rng), rng_before);
    assert_eq!(world.projectiles().next_id(), 2);
}

// ---------------------------------------------------------------------------
// Restore validation: skill selection and cooldown reachability
// ---------------------------------------------------------------------------

fn restore_skill_state(
    fx: &Fixtures,
    known: [bool; 3],
    cooldowns: [i64; 3],
) -> Result<NormalCombatWorld, NormalWorldError> {
    let empty = build(fx, OpeningSkillSelection::Empty, &[]);
    let mut value = snapshot_value(&empty);
    value["skills"]["known"] = json!(known);
    value["skills"]["cooldowns"] = json!(cooldowns);
    match serde_json::from_value::<NormalWorldSnapshot>(value) {
        Ok(snapshot) => NormalCombatWorld::restore(snapshot, &fx.base, &fx.opening, &fx.encounter),
        Err(error) => Err(NormalWorldError::InvalidSnapshot {
            detail: error.to_string(),
        }),
    }
}

#[test]
fn restore_validates_skill_selection_and_cooldown_reachability() {
    let fx = fixtures();
    let fresh_fire = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[],
    );
    let fresh_value = snapshot_value(&fresh_fire);

    // Reviewer reproduction: Fire selected fresh snapshot with 10_000_000 cooldown parses but
    // must not restore; it cannot suppress the first cast.
    let mut tampered = fresh_value.clone();
    tampered["skills"]["cooldowns"][0] = json!(10_000_000_i64);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(tampered).expect("generic cooldown range still parses");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("unreachable selected cooldown must fail");
    assert!(matches!(error, NormalWorldError::InvalidSnapshot { .. }));

    // Reviewer reproduction: no known skill with forged nonzero Fire cooldown.
    let mut tampered = fresh_value.clone();
    tampered["skills"]["known"] = json!([false, false, false]);
    tampered["skills"]["cooldowns"][0] = json!(10_000_000_i64);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(tampered).expect("generic cooldown range still parses");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("unselected nonzero cooldown must fail");
    assert!(matches!(error, NormalWorldError::InvalidSnapshot { .. }));

    // Valid empty selection (no card) restores only with all-zero cooldowns.
    assert!(restore_skill_state(&fx, [false, false, false], [0, 0, 0]).is_ok());

    // Unselected skill cooldowns must stay exactly zero even with a valid selected skill.
    assert!(restore_skill_state(&fx, [true, false, false], [0, 1_000, 0]).is_err());
    assert!(restore_skill_state(&fx, [true, false, false], [0, 0, -1_000]).is_err());
    assert!(restore_skill_state(&fx, [false, true, false], [1_000, 0, 0]).is_err());
    assert!(restore_skill_state(&fx, [false, false, true], [0, 1_000, 0]).is_err());

    // Exact reachable sets derived from verified recharge and 1000-unit tick decrement:
    // Fire gcd(25_500, 1_000) = 500; Charged gcd(40_800, 1_000) = 200;
    // Ice gcd(36_000, 1_000) = 1_000.
    let fire_ok = [
        0_i64,
        500,
        1_000,
        24_500,
        25_000,
        25_500,
        -500,
        -1_000,
        -9_007_199_254_740_500,
    ];
    let fire_bad = [
        1_i64,
        -1,
        250,
        1_001,
        25_501,
        26_000,
        10_000_000,
        MAX_SAFE_INTEGER as i64,
    ];
    let charged_ok = [
        0_i64,
        200,
        39_800,
        40_800,
        -200,
        -1_000,
        -9_007_199_254_740_800,
    ];
    let charged_bad = [1_i64, 100, 39_801, 39_900, 41_000, 10_000_000, -100];
    let ice_ok = [0_i64, 1_000, 35_000, 36_000, -1_000, -9_007_199_254_740_000];
    let ice_bad = [500_i64, -500, 1, 35_500, 35_001, 37_000, 10_000_000];
    for value in fire_ok {
        assert!(
            restore_skill_state(&fx, [true, false, false], [value, 0, 0]).is_ok(),
            "Fire cooldown {value} must be accepted"
        );
    }
    for value in fire_bad {
        assert!(
            restore_skill_state(&fx, [true, false, false], [value, 0, 0]).is_err(),
            "Fire cooldown {value} must be rejected"
        );
    }
    for value in charged_ok {
        assert!(
            restore_skill_state(&fx, [false, true, false], [0, value, 0]).is_ok(),
            "Charged cooldown {value} must be accepted"
        );
    }
    for value in charged_bad {
        assert!(
            restore_skill_state(&fx, [false, true, false], [0, value, 0]).is_err(),
            "Charged cooldown {value} must be rejected"
        );
    }
    for value in ice_ok {
        assert!(
            restore_skill_state(&fx, [false, false, true], [0, 0, value]).is_ok(),
            "Ice cooldown {value} must be accepted"
        );
    }
    for value in ice_bad {
        assert!(
            restore_skill_state(&fx, [false, false, true], [0, 0, value]).is_err(),
            "Ice cooldown {value} must be rejected"
        );
    }
    // i64::MIN and unsupported masks are rejected.
    assert!(restore_skill_state(&fx, [true, false, false], [i64::MIN, 0, 0]).is_err());
    let mut multiple = fresh_value.clone();
    multiple["skills"]["known"] = json!([true, true, false]);
    assert!(
        serde_json::from_value::<NormalWorldSnapshot>(multiple)
            .unwrap_err()
            .to_string()
            .contains("unsupported mechanism full_level_up_upgrades")
    );

    // Valid terminal reachable floor restores; the next decrement fails typed with full
    // atomic rollback (not clamping or wrapping).
    let mut terminal = fresh_value.clone();
    terminal["skills"]["cooldowns"][0] = json!(-9_007_199_254_740_500_i64);
    let restored_terminal = restore_value(&fx, terminal).expect("valid terminal floor restores");
    let mut terminal_world = restored_terminal;
    let mut rng = rng_streams(5);
    let before_snapshot = snapshot_value(&terminal_world);
    let before_rng = rng_value(&rng);
    let error = terminal_world
        .step(tick(1), point_units(0, 0), &mut rng)
        .expect_err("terminal floor cannot decrement below MIN_COOLDOWN_UNITS");
    assert!(matches!(
        error,
        NormalWorldError::SkillCast(d2s_sim::skill_casts::SkillCastError::Cooldown(
            d2s_sim::cooldown::CooldownError::Overflow
        ))
    ));
    assert_eq!(snapshot_value(&terminal_world), before_snapshot);
    assert_eq!(rng_value(&rng), before_rng);
}

#[test]
fn fresh_selected_skill_first_cast_uses_exact_verified_recharge_and_no_extra_rng() {
    let fx = fixtures();
    // (opening, canonical, first reset, first-tick draws, exact next cast tick)
    let cases = [
        (
            OpeningSkill::FireBolt,
            SkillKind::FireBolt,
            24_500_i64,
            0_u64,
            26_u64,
        ),
        (
            OpeningSkill::ChargedBolt,
            SkillKind::ChargedBolt,
            39_800_i64,
            10_u64,
            41_u64,
        ),
        (
            OpeningSkill::IceBolt,
            SkillKind::IceBolt,
            35_000_i64,
            0_u64,
            36_u64,
        ),
    ];
    for (opening, kind, expected_reset, first_draws, second_cast_tick) in cases {
        let mut world = build(
            &fx,
            OpeningSkillSelection::Opening(opening),
            &[spawn(1, MonsterKind::Zombie1, 400, 0)],
        );
        let mut rng = rng_streams(17);
        let first = step(&mut world, 1, 0, 0, &mut rng);
        assert_eq!(first.skill_phase.casts.len(), 1, "{kind:?} first cast");
        let cast = &first.skill_phase.casts[0];
        assert_eq!(cast.skill, kind);
        assert_eq!(cast.target.id, FoeId::new(1));
        assert_eq!(cast.cooldown_remaining_units, expected_reset);
        assert_eq!(
            world.skills().cooldown(kind).remaining_units(),
            expected_reset
        );
        assert_eq!(
            rng.gameplay().draw_count(),
            first_draws,
            "{kind:?} first-tick gameplay draws"
        );
        assert_eq!(rng.item_ids().draw_count(), 0);

        // Restoring the just-cast mid-flight snapshot preserves bytes and adds no RNG draw.
        let snapshot = world.snapshot();
        let text = serde_json::to_string(&snapshot).unwrap();
        let parsed: NormalWorldSnapshot = serde_json::from_str(&text).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), text);
        let mut restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
            .expect("mid-flight snapshot after cast restores");
        assert_eq!(restored, world);
        assert_eq!(rng.gameplay().draw_count(), first_draws);

        let mut original = world.clone();
        let mut original_rng = rng.clone();
        let mut restored_rng = rng.clone();
        let mut original_casts = Vec::new();
        let mut restored_casts = Vec::new();
        for raw_tick in 2..=second_cast_tick {
            let original_outcome = original
                .step(tick(raw_tick), point_units(0, 0), &mut original_rng)
                .expect("original continuation");
            let restored_outcome = restored
                .step(tick(raw_tick), point_units(0, 0), &mut restored_rng)
                .expect("restored continuation");
            assert_eq!(original_outcome, restored_outcome);
            assert_eq!(snapshot_value(&original), snapshot_value(&restored));
            assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
            for cast in &original_outcome.skill_phase.casts {
                original_casts.push((raw_tick, cast.skill, cast.cooldown_remaining_units));
            }
            for cast in &restored_outcome.skill_phase.casts {
                restored_casts.push((raw_tick, cast.skill, cast.cooldown_remaining_units));
            }
        }
        assert_eq!(original_casts, restored_casts);
        assert_eq!(original_casts.len(), 1, "{kind:?} second cast once");
        assert_eq!(
            original_casts[0].0, second_cast_tick,
            "{kind:?} exact next cast tick"
        );
        assert_eq!(original_casts[0].1, kind);
        match kind {
            SkillKind::FireBolt => assert_eq!(original_casts[0].2, 25_000),
            SkillKind::ChargedBolt => assert_eq!(original_casts[0].2, 40_600),
            SkillKind::IceBolt => assert_eq!(original_casts[0].2, 36_000),
        }
        assert_eq!(
            original_rng.gameplay().draw_count(),
            restored_rng.gameplay().draw_count()
        );
        if kind != SkillKind::ChargedBolt {
            assert_eq!(original_rng.gameplay().draw_count(), 0);
        }
    }
}

// ---------------------------------------------------------------------------
// Restore validation: actor cooldown/chill/attack-clock reachability
// ---------------------------------------------------------------------------

fn find_pending_fallen_attack(fx: &Fixtures) -> (NormalCombatWorld, RngStreams, u32) {
    for seed in 0..500u32 {
        let mut world = build(
            fx,
            OpeningSkillSelection::Empty,
            &[spawn(1, MonsterKind::Fallen1, 20, 0)],
        );
        let mut rng = rng_streams(seed);
        let first = step(&mut world, 1, 20, 0, &mut rng);
        if first.monster_events.iter().any(|event| {
            matches!(
                event,
                MonsterTickEvent::AttackStarted { actor, .. } if *actor == MonsterId::new(1)
            )
        }) && matches!(
            world.actor(MonsterId::new(1)).unwrap().mode(),
            MonsterMode::Attack { .. }
        ) {
            return (world, rng, seed);
        }
    }
    panic!("no seed started a Fallen attack at tick 1");
}

#[test]
fn restore_tightens_actor_cooldown_chill_and_attack_clock_reachability() {
    let fx = fixtures();

    // Active attack, pending event (clock 1000, event_fired false), cooldown 0: valid and
    // continuable from a restored copy.
    let (attack_world, attack_rng, _seed) = find_pending_fallen_attack(&fx);
    let mut pending = attack_world.clone();
    let mut pending_rng = attack_rng.clone();
    let _ = step(&mut pending, 2, 20, 0, &mut pending_rng);
    let pending_actor = pending.actor(MonsterId::new(1)).unwrap();
    assert_eq!(pending_actor.action_clock_units(), 1_000);
    assert_eq!(pending_actor.cooldown_units(), 0);
    assert_eq!(pending_actor.chilled_for_units(), 0);
    assert_eq!(
        pending_actor.mode(),
        MonsterMode::Attack {
            attack: match pending_actor.mode() {
                MonsterMode::Attack { attack, .. } => attack,
                MonsterMode::Normal => unreachable!(),
            },
            event_fired: false,
        }
    );
    let pending_baseline = snapshot_value(&pending);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(pending_baseline.clone()).expect("valid pending attack parses");
    let pending_text = serde_json::to_string(&parsed).unwrap();
    let restored_pending = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("valid pending attack restores");
    assert_eq!(restored_pending, pending);
    assert_eq!(
        serde_json::to_string(&restored_pending.snapshot()).unwrap(),
        pending_text
    );
    let mut original = pending.clone();
    let mut original_rng = pending_rng.clone();
    let mut restored_pending_mut = restored_pending;
    let mut restored_rng = pending_rng.clone();
    for raw_tick in 3..=25u64 {
        let a = original
            .step(tick(raw_tick), point_units(20, 0), &mut original_rng)
            .expect("original pending-attack continuation");
        let b = restored_pending_mut
            .step(tick(raw_tick), point_units(20, 0), &mut restored_rng)
            .expect("restored pending-attack continuation");
        assert_eq!(a, b);
        assert_eq!(
            snapshot_value(&original),
            snapshot_value(&restored_pending_mut)
        );
        assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
    }
    // Attack clock 0 + event_fired false (attack start) is a valid reachable state.
    let mut clock_zero = pending_baseline.clone();
    clock_zero["actors"][0]["action_clock_units"] = json!(0_i64);
    let restored_zero = restore_value(&fx, clock_zero);
    assert!(
        restored_zero.is_ok(),
        "zero attack clock with pending event is reachable: {restored_zero:?}"
    );

    // Non-multiple-of-500 attack clock that still passes generic monster validation rejects.
    let mut bad_clock = pending_baseline.clone();
    bad_clock["actors"][0]["action_clock_units"] = json!(1_001_i64);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(bad_clock).expect("generic monster clock validates");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("non-reachable attack clock must fail");
    assert!(matches!(error, NormalWorldError::InvalidSnapshot { .. }));

    // Attacking actor with nonzero cooldown rejects although generic validation allows it.
    let mut attack_cooldown = pending_baseline.clone();
    attack_cooldown["actors"][0]["cooldown_units"] = json!(1_000_i64);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(attack_cooldown).expect("generic actor validates");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("attacking actor nonzero cooldown must fail");
    assert!(matches!(error, NormalWorldError::InvalidSnapshot { .. }));

    // Raw-clock gross tamper is rejected at parse or restore.
    let mut huge_clock = pending_baseline.clone();
    huge_clock["actors"][0]["action_clock_units"] = json!(1_000_000_000_i64);
    assert!(
        serde_json::from_value::<NormalWorldSnapshot>(huge_clock)
            .ok()
            .and_then(|snap| {
                NormalCombatWorld::restore(snap, &fx.base, &fx.opening, &fx.encounter).ok()
            })
            .is_none()
    );

    // Reachable Normal-mode 18_000 cooldown after attack completion.
    let mut completed = attack_world;
    let mut completed_rng = attack_rng;
    let mut completion_tick = None;
    for raw_tick in 2..=40u64 {
        let _ = step(&mut completed, raw_tick, 20, 0, &mut completed_rng);
        let actor = completed.actor(MonsterId::new(1)).unwrap();
        if actor.mode() == MonsterMode::Normal
            && actor.cooldown_units() == 18_000
            && actor.action_clock_units() == 0
        {
            completion_tick = Some(raw_tick);
            break;
        }
    }
    assert!(
        completion_tick.is_some(),
        "attack must complete within 40 ticks"
    );
    let completed_actor = completed.actor(MonsterId::new(1)).unwrap();
    assert_eq!(completed_actor.mode(), MonsterMode::Normal);
    assert_eq!(completed_actor.cooldown_units(), 18_000);
    assert_eq!(completed_actor.chilled_for_units(), 0);
    let normal_baseline = snapshot_value(&completed);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(normal_baseline.clone()).expect("18_000 cooldown snapshot parses");
    let restored_normal = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("18_000 attack-rest cooldown restores");
    assert_eq!(restored_normal, completed);

    for (value, expect_ok) in [
        (18_000_i64, true),
        (17_000, true),
        (1_000, true),
        (0, true),
        (18_001, false),
        (19_000, false),
        (500, false),
        (3_600, false),
        (1_000_000_000, false),
        (MAX_SAFE_INTEGER as i64, false),
    ] {
        let mut tampered = normal_baseline.clone();
        tampered["actors"][0]["cooldown_units"] = json!(value);
        let restored = restore_value(&fx, tampered.clone());
        assert_eq!(
            restored.is_ok(),
            expect_ok,
            "normal actor cooldown {value} acceptance mismatch ({restored:?})"
        );
        if expect_ok {
            // A valid cooldown above one tick drains exactly 1_000 without casting/attacking.
            let mut world = restored.unwrap();
            let mut rng = rng_streams(3);
            let _ = world
                .step(tick(100), point_units(20, 0), &mut rng)
                .expect("valid cooldown continues");
            let drained = world.actor(MonsterId::new(1)).unwrap().cooldown_units();
            if value > 1_000 {
                assert_eq!(drained, value - 1_000);
            } else {
                // At cooldown 0 after the decrement the actor is ready and may begin a swing
                // (or a declined swing sets the normal attack rest); both are reachable.
                assert!(drained == 0 || drained == 1_000 || drained == 18_000);
            }
        }
    }

    // Negative actor cooldown fails generic deserialization or restore.
    let mut negative_cooldown = normal_baseline.clone();
    negative_cooldown["actors"][0]["cooldown_units"] = json!(-1_i64);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(negative_cooldown).is_err());
    let mut negative_cooldown_min = normal_baseline.clone();
    negative_cooldown_min["actors"][0]["cooldown_units"] = json!(i64::MIN);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(negative_cooldown_min).is_err());

    // Valid chilled alive actor at the verified 36_000-unit one-shot Ice chill.
    let mut chilled_world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::IceBolt),
        &[spawn(1, MonsterKind::Zombie1, 30, 0)],
    );
    let mut chilled_rng = rng_streams(29);
    let mut chilled_tick = None;
    for raw_tick in 1..=8u64 {
        let _ = step(&mut chilled_world, raw_tick, 0, 0, &mut chilled_rng);
        let actor = chilled_world.actor(MonsterId::new(1)).unwrap();
        if actor.is_targetable() && actor.chilled_for_units() > 0 {
            chilled_tick = Some(raw_tick);
            break;
        }
    }
    let chilled_tick = chilled_tick.expect("Ice hit must chill living Zombie");
    let chilled_actor = chilled_world.actor(MonsterId::new(1)).unwrap();
    assert_eq!(chilled_actor.chilled_for_units(), 36_000);
    assert!(chilled_actor.health().current() > 0);
    let chilled_baseline = snapshot_value(&chilled_world);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(chilled_baseline.clone()).expect("chilled snapshot parses");
    let restored_chilled = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("valid chilled snapshot restores");
    assert_eq!(restored_chilled, chilled_world);
    let mut original = chilled_world.clone();
    let mut original_rng = chilled_rng.clone();
    let mut restored_chilled_mut = restored_chilled;
    let mut restored_rng = chilled_rng.clone();
    let original_step = original
        .step(tick(chilled_tick + 1), point_units(0, 0), &mut original_rng)
        .expect("original chilled continuation");
    let restored_step = restored_chilled_mut
        .step(tick(chilled_tick + 1), point_units(0, 0), &mut restored_rng)
        .expect("restored chilled continuation");
    assert_eq!(original_step, restored_step);
    assert_eq!(
        restored_chilled_mut
            .actor(MonsterId::new(1))
            .unwrap()
            .chilled_for_units(),
        35_000,
        "chill drains one tick"
    );
    for (value, expect_ok) in [
        (36_000_i64, true),
        (35_000, true),
        (34_000, true),
        (0, true),
        (36_001, false),
        (37_000, false),
        (500, false),
        (36_500, false),
        (1_000_000_000, false),
    ] {
        let mut tampered = chilled_baseline.clone();
        tampered["actors"][0]["chilled_for_units"] = json!(value);
        let restored = restore_value(&fx, tampered);
        assert_eq!(
            restored.is_ok(),
            expect_ok,
            "actor chill {value} acceptance mismatch ({restored:?})"
        );
    }
    let mut negative_chill = chilled_baseline.clone();
    negative_chill["actors"][0]["chilled_for_units"] = json!(-1_i64);
    assert!(serde_json::from_value::<NormalWorldSnapshot>(negative_chill).is_err());
}

// ---------------------------------------------------------------------------
// Restore continuation: gem floor and skill phase after load
// ---------------------------------------------------------------------------

#[test]
fn restored_gem_floor_and_skill_cooldown_resume_without_extra_rng() {
    let fx = fixtures();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[
            spawn(1, MonsterKind::Fallen1, 60, 0),
            spawn(2, MonsterKind::Fallen1, 200, 0),
        ],
    );
    let mut rng = rng_streams(13);
    let mut snapshot_tick = None;
    for raw_tick in 1..=12u64 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        assert_eq!(outcome.hero_damage_half, 0);
        if world.gems().gem_count() > 0 {
            snapshot_tick = Some(raw_tick);
            break;
        }
    }
    let snapshot_tick = snapshot_tick.expect("first Fallen killed leaving a gem");
    assert_eq!(world.gems().gem_count(), 1);
    assert_eq!(world.total_xp(), 0, "kill has not been collected yet");
    assert_eq!(world.actors()[0].health().current(), 0);
    assert_eq!(world.actors()[1].health().current(), 20);
    assert!(world.skills().is_known(SkillKind::FireBolt));
    assert!(
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units()
            > 0
    );
    assert_eq!(rng.gameplay().draw_count(), 0);

    let baseline = snapshot_value(&world);
    let text = serde_json::to_string(&world.snapshot()).unwrap();
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(baseline.clone()).expect("snapshot with gem parses");
    let mut restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("snapshot with gem + cooldown restores");
    assert_eq!(restored, world);
    assert_eq!(
        serde_json::to_string(&restored.snapshot()).unwrap(),
        text,
        "valid save bytes unchanged"
    );
    assert_eq!(restored.gems().gem_count(), 1);
    assert_eq!(restored.gems().gems()[0].id().get(), 1);
    assert_eq!(
        restored
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        world
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units()
    );

    let mut original = world.clone();
    let mut original_rng = rng.clone();
    let mut restored_rng = rng.clone();
    let mut second_cast_tick = None;
    let mut collected_gems = Vec::new();
    for raw_tick in snapshot_tick + 1..=60u64 {
        let original_outcome = original
            .step(tick(raw_tick), point_units(0, 0), &mut original_rng)
            .expect("original continuation with gem/skill");
        let restored_outcome = restored
            .step(tick(raw_tick), point_units(0, 0), &mut restored_rng)
            .expect("restored continuation with gem/skill");
        assert_eq!(original_outcome, restored_outcome);
        assert_eq!(snapshot_value(&original), snapshot_value(&restored));
        assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
        collected_gems.extend(
            restored_outcome
                .pickup
                .collected_gems
                .iter()
                .map(|gem| gem.get()),
        );
        for cast in &restored_outcome.skill_phase.casts {
            assert_eq!(cast.skill, SkillKind::FireBolt);
            second_cast_tick = Some((raw_tick, cast.cooldown_remaining_units));
        }
        if second_cast_tick.is_some() && !collected_gems.is_empty() {
            break;
        }
    }
    assert_eq!(
        collected_gems.first().copied(),
        Some(1),
        "gem spawned before load is collected after load exactly once"
    );
    let (cast_tick, reset) = second_cast_tick.expect("second cast on remaining Fallen");
    assert_eq!(
        cast_tick, 26,
        "first Fire cast tick1 -> next cast exactly tick 26"
    );
    assert_eq!(reset, 25_000, "second cast overshoot carry from -500");
    assert!(original.gems().iter().all(|gem| gem.id().get() != 1));
    assert_eq!(restored.total_xp(), original.total_xp());
    assert!(restored.total_xp() >= 1);
    assert_eq!(original_rng.gameplay().draw_count(), 0);
    assert_eq!(restored_rng.gameplay().draw_count(), 0);
    assert_eq!(rng_value(&original_rng), rng_value(&restored_rng));
}

#[test]
fn every_production_snapshot_restores_across_active_scenarios() {
    let fx = fixtures();
    let cases: [(
        &str,
        OpeningSkillSelection,
        Vec<StagedSpawnRequest>,
        u32,
        u64,
    ); 5] = [
        (
            "fire-moving-actors",
            OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
            vec![
                spawn(1, MonsterKind::Fallen1, 60, 0),
                spawn(2, MonsterKind::Zombie1, 140, 20),
            ],
            7,
            70,
        ),
        (
            "charged-jitter",
            OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
            vec![
                spawn(1, MonsterKind::Fallen1, 45, 0),
                spawn(2, MonsterKind::Zombie1, 90, 15),
            ],
            999,
            70,
        ),
        (
            "ice-pierce-chill",
            OpeningSkillSelection::Opening(OpeningSkill::IceBolt),
            vec![
                spawn(1, MonsterKind::Fallen1, 30, 0),
                spawn(2, MonsterKind::Zombie1, 60, 0),
            ],
            53,
            70,
        ),
        (
            "empty-attacks",
            OpeningSkillSelection::Empty,
            vec![
                spawn(1, MonsterKind::Fallen1, 20, 0),
                spawn(2, MonsterKind::Zombie1, 70, 0),
            ],
            3,
            60,
        ),
        (
            "multi-actor-charged",
            OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
            vec![
                spawn(1, MonsterKind::Fallen1, 17, 0),
                spawn(2, MonsterKind::Zombie1, 17, 0),
            ],
            0,
            40,
        ),
    ];
    for (name, selection, spawns, seed, ticks) in cases {
        let mut world = build(&fx, selection, &spawns);
        let mut rng = rng_streams(seed);
        let mut alive_ticks = 0_u64;
        for raw_tick in 1..=ticks {
            let hero_x = (raw_tick as i32 % 5) - 2;
            let outcome = world
                .step(tick(raw_tick), point_units(hero_x, 0), &mut rng)
                .unwrap_or_else(|error| panic!("{name} tick {raw_tick} step failed: {error}"));
            if outcome.advanced {
                alive_ticks += 1;
            }
            let value = snapshot_value(&world);
            assert_json_integer_only(&value);
            let text = serde_json::to_string(&value).unwrap();
            let parsed: NormalWorldSnapshot = serde_json::from_str(&text).unwrap_or_else(|error| {
                panic!("{name} tick {raw_tick} parse failed: {error}\n{text}")
            });
            let restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
                .unwrap_or_else(|error| {
                    panic!("{name} tick {raw_tick} restore failed: {error}\n{text}")
                });
            assert_eq!(restored, world, "{name} tick {raw_tick}");
            assert_eq!(
                serde_json::to_string(&restored.snapshot()).unwrap(),
                text,
                "{name} tick {raw_tick} bytes"
            );
        }
        assert!(alive_ticks > 0, "{name} must advance at least one tick");
    }
}

// ---------------------------------------------------------------------------
// Restore validation: projectiles bound to selected skill mask
// ---------------------------------------------------------------------------

#[test]
fn restore_rejects_inflight_projectile_when_skill_not_selected() {
    let fx = fixtures();
    let (mut world, rng) = fire_midflight_world(&fx);
    let baseline = snapshot_value(&world);
    assert_eq!(baseline["skills"]["known"], json!([true, false, false]));
    assert_eq!(
        baseline["projectiles"]["projectiles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let control_rng_before = rng_value(&rng);

    // Baseline legit Fire selected + live Fire projectile restores.
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(baseline.clone()).expect("valid Fire snapshot parses");
    assert!(NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter).is_ok());

    // Kimi public reproduction: clear the selected skill and all cooldowns while the live Fire
    // projectile remains. The state is structurally parseable but unreachable (no unlearn in
    // this bounded world), so restore must reject typed.
    let mut forged_empty = baseline.clone();
    forged_empty["skills"]["known"] = json!([false, false, false]);
    forged_empty["skills"]["cooldowns"] = json!([0, 0, 0]);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(forged_empty).expect("forged empty-selection shape parses");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("live Fire projectile with no selected skill must reject");
    assert!(
        matches!(error, NormalWorldError::InvalidSnapshot { .. }),
        "unexpected error {error:?}"
    );

    // Cross-selected valid opening masks (Charged or Ice selected) must also reject the live
    // Fire projectile rather than treating all globally supported skills as available.
    for (known, cooldowns) in [
        ([false, true, false], [0, 39_800_i64, 0]),
        ([false, false, true], [0, 0, 35_000_i64]),
    ] {
        let mut forged = baseline.clone();
        forged["skills"]["known"] = json!(known);
        forged["skills"]["cooldowns"] = json!(cooldowns);
        let parsed: NormalWorldSnapshot =
            serde_json::from_value(forged).expect("cross-selected shape parses");
        let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
            .expect_err("cross-selected skill mask must reject live Fire projectile");
        assert!(
            matches!(error, NormalWorldError::InvalidSnapshot { .. }),
            "unexpected error {error:?}"
        );
    }

    // Multiple selected skills still reject as unsupported.
    let mut multiple = baseline.clone();
    multiple["skills"]["known"] = json!([true, true, false]);
    assert!(
        serde_json::from_value::<NormalWorldSnapshot>(multiple)
            .unwrap_err()
            .to_string()
            .contains("unsupported mechanism full_level_up_upgrades")
    );

    // Valid controls: empty hand with no projectiles (with or without actors) restores.
    let empty_world = build(
        &fx,
        OpeningSkillSelection::Empty,
        &[spawn(1, MonsterKind::Zombie1, 200, 0)],
    );
    let empty_baseline = snapshot_value(&empty_world);
    assert_eq!(
        empty_baseline["skills"]["known"],
        json!([false, false, false])
    );
    assert_eq!(
        empty_baseline["projectiles"]["projectiles"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        restore_value(&fx, empty_baseline.clone()).expect("empty hand no projectiles restores"),
        empty_world
    );
    let no_actors = build(&fx, OpeningSkillSelection::Empty, &[]);
    assert!(restore_value(&fx, snapshot_value(&no_actors)).is_ok());

    // Failed restores leave the snapshot bytes, the still-living original world and caller RNG
    // completely unchanged; the original continues identically to a fresh control clone.
    assert_eq!(snapshot_value(&world), baseline);
    assert_eq!(rng_value(&rng), control_rng_before);
    let mut control_world = world.clone();
    let mut control_rng = rng.clone();
    let control_outcome = control_world
        .step(tick(2), point_units(0, 0), &mut control_rng)
        .expect("control continuation");
    let mut actual_rng = rng.clone();
    let actual_outcome = world
        .step(tick(2), point_units(0, 0), &mut actual_rng)
        .expect("original continuation after rejected restores");
    assert_eq!(control_outcome, actual_outcome);
    assert_eq!(snapshot_value(&control_world), snapshot_value(&world));
    assert_eq!(rng_value(&control_rng), rng_value(&actual_rng));
    assert_eq!(rng_value(&actual_rng), control_rng_before);
}

// ---------------------------------------------------------------------------
// Restore validation: Charged elapsed age and jitter timer cross-validation
// ---------------------------------------------------------------------------

/// Valid timer after `elapsed_ticks` updates for the verified Charged Bolt jitter rule
/// (reset 2_400, tick decrement 1_000): reset happens on update 1, then every 3 ticks.
fn expected_charged_timer(elapsed_ticks: i64) -> i64 {
    match (elapsed_ticks - 1) % 3 {
        0 => 2_400,
        1 => 1_400,
        _ => 400,
    }
}

#[test]
fn restore_cross_validates_charged_elapsed_age_and_jitter_timer() {
    let fx = fixtures();
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::ChargedBolt),
        &[spawn(1, MonsterKind::Zombie1, 440, 0)],
    );
    let mut rng = rng_streams(1_234);
    let cadence = [2_400_i64, 1_400, 400];
    let mut snapshots: Vec<(u64, Value, Value, NormalCombatWorld)> = Vec::new();

    // Capture legit states pointwise across tick ages 1..=12 (spans reset boundaries at
    // elapsed 1000/2000/3000/4000 and later cycles); no sparks hit the far target here.
    for raw_tick in 1..=12u64 {
        let outcome = step(&mut world, raw_tick, 0, 0, &mut rng);
        assert!(
            outcome.hits.is_empty(),
            "age probe target must stay out of the spark path at tick {raw_tick}"
        );
        assert_eq!(world.projectiles().len(), 5);
        let baseline = snapshot_value(&world);
        let expected_timer = expected_charged_timer(raw_tick as i64);
        let expected_life = 82_320 - (raw_tick as i64) * 1_000;
        for projectile in baseline["projectiles"]["projectiles"].as_array().unwrap() {
            assert_eq!(projectile["skill"], "ChargedBolt");
            assert_eq!(projectile["life_units"], json!(expected_life));
            assert_eq!(projectile["timer_units"], json!(expected_timer));
        }
        // Valid snapshots parse, restore equal and serialize to identical bytes.
        let parsed: NormalWorldSnapshot = serde_json::from_value(baseline.clone())
            .unwrap_or_else(|error| panic!("tick {raw_tick} valid snapshot parses: {error}"));
        let text = serde_json::to_string(&parsed).unwrap();
        let restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
            .unwrap_or_else(|error| panic!("tick {raw_tick} valid snapshot restores: {error}"));
        assert_eq!(restored, world);
        assert_eq!(serde_json::to_string(&restored.snapshot()).unwrap(), text);
        snapshots.push((raw_tick, baseline, rng_value(&rng), world.clone()));
    }

    // Forged cross-fields:
    // - wrong timer only (a cadence value valid at another age),
    // - wrong lifetime/remaining life with old timer,
    // - wrong lifetime/remaining life with a third cadence value.
    // All parse generically and must reject typed before any world is constructed or RNG/ID
    // consumed.
    for (age, baseline, _rng_before, _world_before) in &snapshots {
        let expected_timer = expected_charged_timer(*age as i64);
        for alt in cadence.into_iter().filter(|timer| *timer != expected_timer) {
            let mut forged = baseline.clone();
            forged["projectiles"]["projectiles"][0]["timer_units"] = json!(alt);
            let parsed: NormalWorldSnapshot =
                serde_json::from_value(forged).expect("generic jitter timer shape parses");
            let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
                .expect_err("wrong timer for this age must reject");
            assert!(
                matches!(error, NormalWorldError::InvalidSnapshot { .. }),
                "age {age} alt timer {alt}: unexpected error {error:?}"
            );
        }
        let next_life = 82_320 - (*age as i64 + 1) * 1_000;
        // Age advanced by one tick but timer kept at the old age phase.
        let mut forged = baseline.clone();
        forged["projectiles"]["projectiles"][0]["life_units"] = json!(next_life);
        forged["projectiles"]["projectiles"][0]["timer_units"] = json!(expected_timer);
        let parsed: NormalWorldSnapshot =
            serde_json::from_value(forged).expect("generic life/timer shape parses");
        assert!(
            NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter).is_err(),
            "age {age}: wrong lifetime+old timer must reject"
        );
        // Age advanced by one tick with any timer that is not the next age's phase rejects.
        let next_expected_timer = expected_charged_timer(*age as i64 + 1);
        for alt in cadence
            .into_iter()
            .filter(|timer| *timer != next_expected_timer)
        {
            let mut forged = baseline.clone();
            forged["projectiles"]["projectiles"][0]["life_units"] = json!(next_life);
            forged["projectiles"]["projectiles"][0]["timer_units"] = json!(alt);
            let parsed: NormalWorldSnapshot =
                serde_json::from_value(forged).expect("generic life/alt timer shape parses");
            let accepted =
                NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter).is_ok();
            assert!(
                !accepted,
                "age {age}: next lifetime with wrong timer {alt} must reject"
            );
        }
    }

    // Explicit Kimi reproduction: one-tick-old Charged has timer 2_400; setting only timer 400
    // must reject. Legitimate one-tick-old state restores and its next two ticks consume no
    // jitter draw; the reset tick at tick 4 consumes exactly one draw per live spark.
    let (age1, baseline1, rng1, _world1) = &snapshots[0];
    assert_eq!(*age1, 1);
    let mut forged = baseline1.clone();
    forged["projectiles"]["projectiles"][0]["timer_units"] = json!(400_i64);
    let parsed: NormalWorldSnapshot = serde_json::from_value(forged).unwrap();
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("Kimi timer forgery must reject");
    assert!(matches!(error, NormalWorldError::InvalidSnapshot { .. }));

    let parsed: NormalWorldSnapshot = serde_json::from_value(baseline1.clone()).unwrap();
    let mut restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("legit one-tick-old Charged restores");
    let rng_at_tick1: RngStreams = serde_json::from_value(rng1.clone()).unwrap();
    // At x=440 the zombie neither chases nor attacks at tick 1, so the tick-1 draws are the
    // complete five fan draws plus five initial same-tick jitter draws.
    assert_eq!(rng_at_tick1.gameplay().draw_count(), 10);
    let mut restored_rng = rng_at_tick1.clone();
    for (raw_tick, expected_timer_after, expected_jitter_draws) in
        [(2_u64, 1_400_i64, 0_u64), (3, 400, 0), (4, 2_400, 5)]
    {
        let draws_before = restored_rng.gameplay().draw_count();
        let outcome = restored
            .step(tick(raw_tick), point_units(0, 0), &mut restored_rng)
            .expect("legit Charged continuation");
        assert!(outcome.hits.is_empty());
        let jitter_events = outcome
            .projectile_events
            .iter()
            .filter(|event| matches!(event, ProjectileEvent::Jitter(_)))
            .count() as u64;
        assert_eq!(
            jitter_events, expected_jitter_draws,
            "tick {raw_tick} jitter draws"
        );
        assert_eq!(
            restored_rng.gameplay().draw_count(),
            draws_before + expected_jitter_draws
        );
        assert_eq!(
            restored_rng.gameplay().draw_count(),
            10 + expected_jitter_draws
        );
        for projectile in restored.projectiles().projectiles() {
            assert_eq!(projectile.skill(), SkillKind::ChargedBolt);
            assert_eq!(projectile.timer_units(), expected_timer_after);
            assert_eq!(projectile.life_units(), 82_320 - raw_tick as i64 * 1_000);
        }
    }

    // Valid restored snapshots continue byte-identically to the uninterrupted original at every
    // captured age (including ticks just before and after a jitter reset).
    for (age, baseline, rng_before, world_before) in &snapshots {
        let parsed: NormalWorldSnapshot = serde_json::from_value(baseline.clone()).unwrap();
        let mut restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
            .expect("captured valid snapshot restores");
        let mut original = world_before.clone();
        let mut original_rng: RngStreams = serde_json::from_value(rng_before.clone()).unwrap();
        let mut restored_rng: RngStreams = serde_json::from_value(rng_before.clone()).unwrap();
        let next_tick = age + 1;
        let original_outcome = original
            .step(tick(next_tick), point_units(0, 0), &mut original_rng)
            .expect("original continuation");
        let restored_outcome = restored
            .step(tick(next_tick), point_units(0, 0), &mut restored_rng)
            .expect("restored continuation");
        assert_eq!(original_outcome, restored_outcome, "age {age}");
        assert_eq!(
            snapshot_value(&original),
            snapshot_value(&restored),
            "age {age}"
        );
        assert_eq!(
            rng_value(&original_rng),
            rng_value(&restored_rng),
            "age {age}"
        );
    }
}

// ---------------------------------------------------------------------------
// Restore validation: chill / cold-slowed clocks require selected Ice Bolt
// ---------------------------------------------------------------------------

#[test]
fn restore_requires_selected_ice_for_actor_chill_and_cold_attack_clock() {
    let fx = fixtures();
    // Zombie at x=20: tick 1 starts its attack at clock 0 and the Ice Bolt hits/chills it;
    // tick 2 advances the chilled attack clock by the 500-unit cold-slow increment.
    let mut world = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::IceBolt),
        &[spawn(1, MonsterKind::Zombie1, 20, 0)],
    );
    let mut rng = rng_streams(29);
    let first = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(first.hits.len(), 1);
    assert_eq!(first.hits[0].actor, MonsterId::new(1));
    assert_eq!(first.hits[0].applied_half, 36);
    assert!(!first.hits[0].killed);
    let _second = step(&mut world, 2, 0, 0, &mut rng);
    let actor = world.actor(MonsterId::new(1)).expect("zombie");
    assert!(actor.health().is_alive());
    assert_eq!(actor.health().current(), 40);
    assert_eq!(actor.chilled_for_units(), 35_000);
    assert_eq!(actor.cooldown_units(), 0);
    assert_eq!(actor.action_clock_units(), 500);
    assert!(matches!(
        actor.mode(),
        MonsterMode::Attack {
            event_fired: false,
            ..
        }
    ));

    let baseline = snapshot_value(&world);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(baseline.clone()).expect("valid chilled snapshot parses");
    let text = serde_json::to_string(&parsed).unwrap();
    let restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("Ice-selected chilled attack snapshot restores");
    assert_eq!(restored, world);
    assert_eq!(serde_json::to_string(&restored.snapshot()).unwrap(), text);

    // Forge an empty/Fire/Charged selection (and clear projectiles so only actor chill/clock
    // remains invalid): a world without Ice Bolt selected can never chill an actor or have a
    // cold-slowed 500-unit attack clock increment.
    for (known, cooldowns) in [
        ([false, false, false], [0_i64, 0, 0]),
        ([true, false, false], [0, 0, 0]),
        ([false, true, false], [0, 0, 0]),
    ] {
        let mut forged = baseline.clone();
        forged["skills"]["known"] = json!(known);
        forged["skills"]["cooldowns"] = json!(cooldowns);
        forged["projectiles"] = json!({
            "schema_version": 1,
            "next_id": 1,
            "projectiles": [],
        });
        let parsed: NormalWorldSnapshot =
            serde_json::from_value(forged.clone()).expect("non-Ice shape parses");
        let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
            .expect_err("chilled actor without selected Ice must reject");
        assert!(
            matches!(error, NormalWorldError::InvalidSnapshot { .. }),
            "unexpected error {error:?}"
        );
        // Clock-only forgery: clear chill to zero but keep the 500 clock; still unreachable
        // without selected Ice.
        let mut clock_only = forged;
        clock_only["actors"][0]["chilled_for_units"] = json!(0_i64);
        let parsed: NormalWorldSnapshot =
            serde_json::from_value(clock_only).expect("clock-only shape parses");
        let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
            .expect_err("cold-slowed clock without selected Ice must reject");
        assert!(
            matches!(error, NormalWorldError::InvalidSnapshot { .. }),
            "unexpected error {error:?}"
        );
    }

    // A non-Ice world can still have the normal unchilled 1000-multiple attack clock (existing
    // Empty-attack snapshot from the pending-attack helper), and Ice selection accepts the
    // genuine chilled clock-500 snapshot above.
    let (attack_world, attack_rng, _seed) = find_pending_fallen_attack(&fx);
    let mut pending = attack_world.clone();
    let mut pending_rng = attack_rng.clone();
    let _ = step(&mut pending, 2, 20, 0, &mut pending_rng);
    let unchilled_clock = pending
        .actor(MonsterId::new(1))
        .expect("fallen")
        .action_clock_units();
    assert_eq!(unchilled_clock, 1_000);
    let unchilled_baseline = snapshot_value(&pending);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(unchilled_baseline.clone()).expect("unchilled snapshot parses");
    let restored = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("Empty-selection unchilled attack clock 1000 restores");
    assert_eq!(restored, pending);
    // Forge clock 500 on the non-Ice pending attack: generic actor validation accepts it.
    let mut forged_clock = unchilled_baseline.clone();
    forged_clock["actors"][0]["action_clock_units"] = json!(500_i64);
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(forged_clock).expect("clock 500 generic shape parses");
    let error = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect_err("cold-slowed clock 500 without Ice selection must reject");
    assert!(matches!(error, NormalWorldError::InvalidSnapshot { .. }));
    // Original and RNG unaffected by rejected restores.
    assert_eq!(snapshot_value(&pending), unchilled_baseline);
    assert_eq!(rng_value(&pending_rng), rng_value(&attack_rng.clone()));
    let _ = attack_rng;
}

// ---------------------------------------------------------------------------
// Source level-up life gain (gainLevelLife) and derived health invariants
// ---------------------------------------------------------------------------

/// Build a serialized gem store (valid snapshot payload) with the given `(x, y, xp)` gems
/// spawned through the real pickup frame API. Gems at `< 70` become magnetised by the next
/// pickup step; gems at `< 16` from the hero are collected that step and never grant XP before.
fn staged_gem_store(gems: &[(i32, i32, u64)]) -> Value {
    let mut store = ExperienceGemStore::new();
    {
        let mut frame = store.begin_frame(point_units(0, 0));
        for (x, y, xp) in gems {
            frame
                .spawn_gem(point_units(*x, *y), *xp, *xp)
                .expect("staged gem spawns");
        }
    }
    serde_json::to_value(&store).expect("gem store serializes")
}

fn world_with_staged_gems(
    fx: &Fixtures,
    selection: OpeningSkillSelection,
    spawns: &[StagedSpawnRequest],
    gems: &[(i32, i32, u64)],
) -> NormalCombatWorld {
    let base = build(fx, selection, spawns);
    let mut value = snapshot_value(&base);
    value["gems"] = staged_gem_store(gems);
    restore_value(fx, value).expect("staged snapshot restores")
}

#[test]
fn level_up_life_gain_adds_eight_half_to_current_and_max_per_level_preserving_damage() {
    let fx = fixtures();
    assert_eq!(
        SORCERESS_LEVEL_LIFE_HALF, 8,
        "public source-derived constant"
    );
    assert_eq!(
        SORCERESS_LEVEL_LIFE_HALF * 2,
        16,
        "eight half = four whole life"
    );

    // One level, damaged hero (140/160 half = 70/80 life): pickup 5 XP -> level 2, 148/168.
    let mut value = snapshot_value(&build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[],
    ));
    value["gems"] = staged_gem_store(&[(1, 0, 5), (400, 0, 9)]);
    value["hero_health"] = json!({"current": 140, "max": 160});
    let mut world = restore_value(&fx, value).expect("damaged level-1 snapshot restores");
    assert_eq!(
        (world.hero_health().current(), world.hero_health().max()),
        (140, 160)
    );
    let mut rng = rng_streams(5);
    let first = step(&mut world, 1, 0, 0, &mut rng);
    assert_eq!(
        first
            .pickup
            .collected_gems
            .iter()
            .map(|gem| gem.get())
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(first.pickup.collected_xp, 5);
    assert_eq!(
        first.pickup.levelled,
        vec![Levelled {
            level: 2,
            pending: 1
        }]
    );
    assert_eq!(first.pickup.progress.level(), 2);
    assert_eq!(first.pickup.progress.total_xp(), 5);
    assert_eq!(first.pickup.progress.pending_level_ups(), 1);
    assert_eq!(first.hero_damage_half, 0, "level life is not hero damage");
    assert!(!first.hero_died);
    assert_eq!(
        (
            first.hero_health_after.current(),
            first.hero_health_after.max()
        ),
        (148, 168)
    );
    assert_eq!(
        (world.hero_health().current(), world.hero_health().max()),
        (148, 168)
    );
    assert_eq!(
        (
            world.view().hero_health_half,
            world.view().hero_max_health_half
        ),
        (148, 168)
    );
    assert_eq!(world.level(), 2);
    assert_eq!(world.total_xp(), 5);
    assert_eq!(world.xp_into_level(), 0);
    assert_eq!(world.pending_level_ups(), 1);
    assert!(
        world.hero_health().current() < world.hero_health().max(),
        "damage is preserved, not healed to max"
    );
    assert_eq!(rng.gameplay().draw_count(), 0, "life gain consumes no RNG");

    // The far 9 XP gem (id 2) was not magnetised or collected on tick 1.
    assert_eq!(world.gems().gem_count(), 1);
    let far = world.gems().gems()[0];
    assert_eq!(far.id().get(), 2);
    assert_eq!(far.position(), point_units(400, 0));
    assert!(!far.is_magnet());

    // Level-2 partial snapshot round-trips byte-identically and restores equal.
    let l2_snapshot = world.snapshot();
    let l2_text = serde_json::to_string(&l2_snapshot).unwrap();
    let parsed: NormalWorldSnapshot = serde_json::from_str(&l2_text).expect("L2 snapshot parses");
    assert_eq!(serde_json::to_string(&parsed).unwrap(), l2_text);
    let restored_l2 = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("L2 partial restores");
    assert_eq!(restored_l2, world);

    // Second level on tick 2: hero moves to the far gem (caller movement), collects 9 XP -> L3.
    let second = step(&mut world, 2, 400, 0, &mut rng);
    assert_eq!(
        second
            .pickup
            .collected_gems
            .iter()
            .map(|gem| gem.get())
            .collect::<Vec<_>>(),
        vec![2]
    );
    assert_eq!(second.pickup.collected_xp, 9);
    assert_eq!(
        second.pickup.levelled,
        vec![Levelled {
            level: 3,
            pending: 2
        }]
    );
    assert_eq!(second.hero_damage_half, 0);
    assert_eq!(
        (
            second.hero_health_after.current(),
            second.hero_health_after.max()
        ),
        (156, 176)
    );
    assert_eq!(
        (world.hero_health().current(), world.hero_health().max()),
        (156, 176)
    );
    assert_eq!(
        (
            world.view().hero_health_half,
            world.view().hero_max_health_half
        ),
        (156, 176)
    );
    assert_eq!(world.level(), 3);
    assert_eq!(world.total_xp(), 14);
    assert_eq!(world.xp_into_level(), 0);
    assert_eq!(world.pending_level_ups(), 2);
    assert_eq!(rng.gameplay().draw_count(), 0);

    // Level-3 partial snapshot exact round-trip.
    let l3_text = serde_json::to_string(&world.snapshot()).unwrap();
    let parsed: NormalWorldSnapshot = serde_json::from_str(&l3_text).expect("L3 snapshot parses");
    assert_eq!(serde_json::to_string(&parsed).unwrap(), l3_text);
    let restored_l3 = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("L3 partial restores");
    assert_eq!(restored_l3, world);

    // Multi-level in one tick (1 -> 2 -> 3): two gems collected same tick, ordered callback
    // levels 2 then 3, +8 half to current and max for EACH level (140/160 -> 156/176).
    let mut value_multi = snapshot_value(&build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[],
    ));
    value_multi["hero_health"] = json!({"current": 140, "max": 160});
    value_multi["gems"] = staged_gem_store(&[(1, 0, 5), (1, 0, 9)]);
    let mut multi = restore_value(&fx, value_multi).expect("multi-level setup restores");
    let mut multi_rng = rng_streams(5);
    let out = step(&mut multi, 1, 0, 0, &mut multi_rng);
    assert_eq!(
        out.pickup
            .collected_gems
            .iter()
            .map(|gem| gem.get())
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(out.pickup.collected_xp, 14);
    assert_eq!(
        out.pickup.levelled,
        vec![
            Levelled {
                level: 2,
                pending: 1
            },
            Levelled {
                level: 3,
                pending: 2
            }
        ],
        "ordered per-level events 1 -> 2 -> 3"
    );
    assert_eq!(out.pickup.progress.level(), 3);
    assert_eq!(out.pickup.progress.total_xp(), 14);
    assert_eq!(out.pickup.progress.pending_level_ups(), 2);
    assert_eq!(out.hero_damage_half, 0);
    assert!(!out.hero_died);
    assert_eq!(
        (out.hero_health_after.current(), out.hero_health_after.max()),
        (156, 176)
    );
    assert_eq!(
        (multi.hero_health().current(), multi.hero_health().max()),
        (156, 176)
    );
    assert_eq!(multi.level(), 3);
    assert_eq!(multi.pending_level_ups(), 2);
    assert_eq!(multi_rng.gameplay().draw_count(), 0);
    assert!(
        multi.hero_health().max()
            == fx.profile.max_life * 2 + SORCERESS_LEVEL_LIFE_HALF * (multi.level() - 1)
    );
}

/// Pending event-frame attack snapshot with the given staged actor kind/attack/clock and hero
/// current/max half health (no gems). Used to exercise source damage followed by pickup/level
/// life in the same tick.
fn pending_event_attack_snapshot(
    fx: &Fixtures,
    kind: MonsterKind,
    attack: AttackMode,
    pre_event_clock: i64,
    hero_current: u32,
) -> Value {
    let base = build(fx, OpeningSkillSelection::Empty, &[spawn(1, kind, 20, 0)]);
    let mut value = snapshot_value(&base);
    value["actors"][0]["mode"] = json!({
        "attack": {
            "attack": match attack {
                AttackMode::A1 => "a1",
                AttackMode::A2 => "a2",
            },
            "event_fired": false,
        }
    });
    value["actors"][0]["action_clock_units"] = json!(pre_event_clock);
    value["actors"][0]["cooldown_units"] = json!(0_i64);
    value["actors"][0]["chilled_for_units"] = json!(0_i64);
    value["hero_health"] = json!({"current": hero_current, "max": 160});
    // Sanity: the staged snapshot is structurally/rule valid and round-trips.
    let restored =
        restore_value(fx, value.clone()).expect("staged pending attack snapshot restores");
    assert_eq!(
        restored.actor(MonsterId::new(1)).unwrap().position(),
        point_units(20, 0)
    );
    value
}

fn find_event_frame_hit_seed(fx: &Fixtures, base_value: &Value, hero_x: i32) -> u32 {
    for candidate in 0..128u32 {
        let mut probe =
            restore_value(fx, base_value.clone()).expect("pending attack snapshot restores");
        let mut probe_rng = rng_streams(candidate);
        let outcome = probe
            .step(tick(2), point_units(hero_x, 0), &mut probe_rng)
            .expect("probe step");
        if outcome.hero_damage_half > 0 {
            return candidate;
        }
    }
    panic!("no deterministic seed landed the pending event-frame hit");
}

#[test]
fn lethal_strike_rescued_by_same_tick_level_gain_survives_next_tick() {
    // Source evidence (pinned 20261224.1 / b9cdbd537, read-only):
    // - `combat.ts:1171` `player.life -= taken;` — damage is NOT clamped before pickups/XP.
    // - `life.ts:136-141` `gainLevelLife` adds `lifePerLevel(sorceress) = 4` whole life (8 half)
    //   to both `player.life` and `player.maxLife` for each level gained.
    // - `Game.ts:6971` pickup phase runs `gainXp(updatePickups(...))`; `gainXp` (line 8250-8256)
    //   invokes `gainLevelLife(player)` in its per-level callback; only afterwards at line 7073
    //   does the tick check `if (player.life <= 0) this.onLifeGone();`.
    // Therefore the post-pickup life is the signed tail
    //   `pre_strike_current - monster_damage_total + 8 * levels_gained` in half units,
    // and death is `raw <= 0`; only the committed stored current clamps to `max(raw, 0)`.
    //
    // Deep reviewer reproduction (Fallen A1 event frame, 9 half damage):
    //   4 - 9 + 8 = 3  -> 3/168 alive  (source 2 - 4.5 + 4 = 1.5 whole)
    //   1 - 9 + 8 = 0  -> 0/168 dead   (source 0.5 - 4.5 + 4 = 0)
    //   1 - 9 + 16 = 8 -> 8/176 alive  (naive clamp 0 + 16 = 16 is wrong)
    let fx = fixtures();
    // Fallen A1 event frame 7 at 25 FPS fires at action clock >= 8_400; A2 frame 8 at >= 9_600.
    // A1/A2 both deal 9 half; start just before the frame so tick 2 delivers it.
    type OverkillCase = (u32, Vec<(i32, i32, u64)>, u32, u32, bool, usize);
    let cases: [OverkillCase; 8] = [
        // (hero current, gems, expected current, expected max, hero_died, levelled count)
        (4, vec![(20, 0, 5)], 3, 168, false, 1),
        (1, vec![(20, 0, 5)], 0, 168, true, 1),
        (1, vec![(20, 0, 14)], 8, 176, false, 2),
        (4, vec![(20, 0, 14)], 11, 176, false, 2),
        (160, vec![(20, 0, 5)], 159, 168, false, 1),
        (4, Vec::new(), 0, 160, true, 0),
        (4, vec![(20, 0, 1)], 0, 160, true, 0),
        (1, vec![(20, 0, 1)], 0, 160, true, 0),
    ];
    for (hero_current, gems, expected_current, expected_max, expected_died, levels) in cases {
        let attack = AttackMode::A1;
        let pre_event_clock = 8_000_i64;
        let base_value = pending_event_attack_snapshot(
            &fx,
            MonsterKind::Fallen1,
            attack,
            pre_event_clock,
            hero_current,
        );
        let hit_seed = find_event_frame_hit_seed(&fx, &base_value, 20);
        let mut value = base_value.clone();
        value["gems"] = staged_gem_store(&gems);
        let mut world = restore_value(&fx, value).expect("lethal/overkill snapshot restores");
        let mut rng = rng_streams(hit_seed);
        let outcome = step(&mut world, 2, 20, 0, &mut rng);
        assert!(outcome.advanced);
        assert_eq!(outcome.blocked, None);
        assert!(outcome.monster_events.iter().any(|event| matches!(
            event,
            MonsterTickEvent::HeroHit { actor, damage_half: 9, .. } if *actor == MonsterId::new(1)
        )), "Fallen event-frame 9-half hit must land");
        // `hero_damage_half` remains the analytic clamped removal `min(health_before, 9)`; it
        // is not reconstructive HP and does not include level life.
        assert_eq!(outcome.hero_damage_half, hero_current.min(9));
        let expected_xp: u64 = gems.iter().map(|(_, _, xp)| *xp).sum();
        assert_eq!(outcome.pickup.collected_xp, expected_xp);
        match levels {
            0 => {
                assert!(outcome.pickup.levelled.is_empty());
                assert_eq!(outcome.pending_level_ups, 0);
                assert_eq!(world.level(), 1);
            }
            1 => {
                assert_eq!(
                    outcome.pickup.levelled,
                    vec![Levelled {
                        level: 2,
                        pending: 1
                    }]
                );
                assert_eq!(outcome.pending_level_ups, 1);
                assert_eq!(world.level(), 2);
            }
            2 => {
                assert_eq!(
                    outcome.pickup.levelled,
                    vec![
                        Levelled {
                            level: 2,
                            pending: 1
                        },
                        Levelled {
                            level: 3,
                            pending: 2
                        }
                    ]
                );
                assert_eq!(outcome.pending_level_ups, 2);
                assert_eq!(world.level(), 3);
            }
            _ => unreachable!(),
        }
        assert_eq!(
            (
                outcome.hero_health_after.current(),
                outcome.hero_health_after.max()
            ),
            (expected_current, expected_max),
            "hero {hero_current} half, {} gems -> signed post-pickup health",
            gems.len()
        );
        assert_eq!(
            (world.hero_health().current(), world.hero_health().max()),
            (expected_current, expected_max)
        );
        assert_eq!(world.view().hero_health_half, expected_current);
        assert_eq!(world.view().hero_max_health_half, expected_max);
        assert_eq!(outcome.hero_died, expected_died);
        assert_eq!(outcome.hero_is_dead(), expected_died);
        assert_eq!(world.is_hero_dead(), expected_died);
        // Committed snapshot is always nonnegative and restores byte-identically with its
        // level-derived maximum (current preserves the damage history).
        let post_snapshot = snapshot_value(&world);
        assert_eq!(
            post_snapshot["hero_health"]["current"],
            json!(expected_current)
        );
        assert_eq!(post_snapshot["hero_health"]["max"], json!(expected_max));
        let serde_parsed: NormalWorldSnapshot =
            serde_json::from_value(post_snapshot.clone()).expect("post-tick snapshot parses");
        let text = serde_json::to_string(&serde_parsed).unwrap();
        assert_eq!(serde_json::to_string(&serde_parsed).unwrap(), text);
        let restored_post =
            NormalCombatWorld::restore(serde_parsed, &fx.base, &fx.opening, &fx.encounter)
                .expect("post-tick snapshot restores");
        assert_eq!(restored_post, world);

        let frozen_snapshot = snapshot_value(&world);
        let frozen_rng = rng_value(&rng);
        if expected_died {
            // Dead: next tick and later calls are blocked NoAdvance with no damage, mutation
            // or RNG draw. Initial dead state likewise remains blocked.
            let blocked = step(&mut world, 3, 20, 0, &mut rng);
            assert!(!blocked.advanced);
            assert_eq!(blocked.blocked, Some(NormalWorldBlock::HeroDead));
            assert!(blocked.monster_events.is_empty());
            assert!(blocked.skill_phase.casts.is_empty());
            assert!(blocked.projectile_events.is_empty());
            assert!(blocked.hits.is_empty());
            assert_eq!(blocked.hero_damage_half, 0);
            assert_eq!(
                (
                    blocked.hero_health_after.current(),
                    blocked.hero_health_after.max()
                ),
                (0, expected_max)
            );
            assert!(!blocked.hero_died);
            assert_eq!(snapshot_value(&world), frozen_snapshot);
            assert_eq!(rng_value(&rng), frozen_rng);
        } else {
            // Alive (raw > 0): next eligible tick advances, event already fired so no second
            // hit, health unchanged, and a restored copy of the post-tick snapshot continues
            // byte-identically with the same RNG stream state.
            assert_eq!(
                rng.gameplay().draw_count(),
                1,
                "one event-frame hit roll; level life consumes no RNG"
            );
            let mut restored = restored_post;
            let mut restored_rng = rng.clone();
            let next = step(&mut world, 3, 20, 0, &mut rng);
            let restored_next = step(&mut restored, 3, 20, 0, &mut restored_rng);
            assert_eq!(next, restored_next);
            assert_eq!(snapshot_value(&world), snapshot_value(&restored));
            assert_eq!(rng_value(&rng), rng_value(&restored_rng));
            assert!(
                next.advanced,
                "next eligible tick allowed after signed rescue"
            );
            assert_eq!(next.blocked, None);
            assert_eq!(
                next.hero_damage_half, 0,
                "event already fired; no second hit"
            );
            assert_eq!(
                (
                    next.hero_health_after.current(),
                    next.hero_health_after.max()
                ),
                (expected_current, expected_max)
            );
            assert!(!next.hero_died);
            assert_eq!(next.pickup.collected_gems.len(), 0);
            assert!(next.pickup.levelled.is_empty());
            assert_eq!(rng_value(&rng), frozen_rng, "no RNG draw on the next tick");
            assert_ne!(
                snapshot_value(&world),
                frozen_snapshot,
                "world time/actor advanced"
            );
        }
    }

    // Zombie A1 (12 half) negative-remainder cases: 1 - 12 + 8 = -3 stays dead (no implicit
    // revival), 5 - 12 + 8 = 1 alive at 1/168, 5 - 12 + 16 = 9 alive at 9/176, 5 - 12 dead.
    let zombie_cases: [OverkillCase; 4] = [
        (1, vec![(20, 0, 5)], 0, 168, true, 1),
        (5, vec![(20, 0, 5)], 1, 168, false, 1),
        (5, vec![(20, 0, 14)], 9, 176, false, 2),
        (5, Vec::new(), 0, 160, true, 0),
    ];
    for (hero_current, gems, expected_current, expected_max, expected_died, levels) in zombie_cases
    {
        // Zombie A1 event frame 9 at 25 FPS fires at clock >= 10_800; completion is 19_200.
        let base_value = pending_event_attack_snapshot(
            &fx,
            MonsterKind::Zombie1,
            AttackMode::A1,
            10_000,
            hero_current,
        );
        let hit_seed = find_event_frame_hit_seed(&fx, &base_value, 20);
        let mut value = base_value.clone();
        value["gems"] = staged_gem_store(&gems);
        let mut world = restore_value(&fx, value).expect("zombie staged snapshot restores");
        let mut rng = rng_streams(hit_seed);
        let outcome = step(&mut world, 2, 20, 0, &mut rng);
        assert!(outcome.monster_events.iter().any(|event| matches!(
            event,
            MonsterTickEvent::HeroHit { actor, damage_half: 12, .. } if *actor == MonsterId::new(1)
        )), "Zombie event-frame 12-half hit must land");
        assert_eq!(outcome.hero_damage_half, hero_current.min(12));
        assert_eq!(
            (
                outcome.hero_health_after.current(),
                outcome.hero_health_after.max()
            ),
            (expected_current, expected_max)
        );
        assert_eq!(outcome.hero_died, expected_died);
        assert_eq!(world.is_hero_dead(), expected_died);
        assert_eq!(outcome.pickup.levelled.len(), levels);
        assert_eq!(world.level(), 1 + levels as u32);
        let restored =
            restore_value(&fx, snapshot_value(&world)).expect("zombie post snapshot restores");
        assert_eq!(restored, world);
        if expected_died {
            let frozen = snapshot_value(&world);
            let frozen_rng = rng_value(&rng);
            let blocked = step(&mut world, 3, 20, 0, &mut rng);
            assert!(!blocked.advanced);
            assert_eq!(blocked.blocked, Some(NormalWorldBlock::HeroDead));
            assert_eq!(
                (
                    blocked.hero_health_after.current(),
                    blocked.hero_health_after.max()
                ),
                (0, expected_max)
            );
            assert_eq!(snapshot_value(&world), frozen);
            assert_eq!(rng_value(&rng), frozen_rng);
        } else {
            let next = step(&mut world, 3, 20, 0, &mut rng);
            assert!(next.advanced);
            assert_eq!(next.hero_damage_half, 0);
            assert_eq!(
                (
                    next.hero_health_after.current(),
                    next.hero_health_after.max()
                ),
                (expected_current, expected_max)
            );
        }
    }
}

#[test]
fn opening_selection_without_xp_keeps_full_life_and_no_free_level() {
    let fx = fixtures();
    // Empty selection (before a card pick): freshly 160/160, level 1, no XP; steps grant no life.
    let mut empty = build(&fx, OpeningSkillSelection::Empty, &[]);
    assert_eq!(
        (empty.hero_health().current(), empty.hero_health().max()),
        (160, 160)
    );
    assert_eq!(empty.level(), 1);
    assert_eq!(empty.total_xp(), 0);
    assert_eq!(empty.pending_level_ups(), 0);
    let mut rng = rng_streams(3);
    for raw_tick in 1..=3u64 {
        let outcome = step(&mut empty, raw_tick, 0, 0, &mut rng);
        assert!(outcome.pickup.collected_gems.is_empty());
        assert!(outcome.pickup.levelled.is_empty());
        assert_eq!(
            (
                outcome.hero_health_after.current(),
                outcome.hero_health_after.max()
            ),
            (160, 160)
        );
        assert!(!outcome.hero_died);
    }
    assert_eq!(empty.level(), 1);
    assert_eq!(empty.pending_level_ups(), 0);
    assert_eq!(
        (empty.hero_health().current(), empty.hero_health().max()),
        (160, 160)
    );
    assert_eq!(rng.gameplay().draw_count(), 0);
    // Opening pick selected but no XP collected: still no fake free level/life.
    let mut picked = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &[],
    );
    assert_eq!(
        (picked.hero_health().current(), picked.hero_health().max()),
        (160, 160)
    );
    let mut picked_rng = rng_streams(4);
    for raw_tick in 1..=3u64 {
        let outcome = step(&mut picked, raw_tick, 0, 0, &mut picked_rng);
        assert!(outcome.skill_phase.casts.is_empty());
        assert_eq!(
            (
                outcome.hero_health_after.current(),
                outcome.hero_health_after.max()
            ),
            (160, 160)
        );
        assert_eq!(outcome.pending_level_ups, 0);
    }
    assert_eq!(picked.level(), 1);
    assert_eq!(picked.total_xp(), 0);
    assert_eq!(picked.pending_level_ups(), 0);
    assert_eq!(
        (picked.hero_health().current(), picked.hero_health().max()),
        (160, 160)
    );
    assert_eq!(picked_rng.gameplay().draw_count(), 0);
    // A 1 XP gem collected without reaching the 5 XP threshold grants no level or life.
    let mut value = snapshot_value(&build(&fx, OpeningSkillSelection::Empty, &[]));
    value["gems"] = staged_gem_store(&[(1, 0, 1)]);
    let mut one_xp = restore_value(&fx, value).expect("1 XP gem snapshot restores");
    let mut one_rng = rng_streams(4);
    let outcome = step(&mut one_xp, 1, 0, 0, &mut one_rng);
    assert_eq!(outcome.pickup.collected_xp, 1);
    assert!(outcome.pickup.levelled.is_empty());
    assert_eq!(one_xp.total_xp(), 1);
    assert_eq!(one_xp.level(), 1);
    assert_eq!(one_xp.pending_level_ups(), 0);
    assert_eq!(
        (
            outcome.hero_health_after.current(),
            outcome.hero_health_after.max()
        ),
        (160, 160)
    );
}

#[test]
fn level_life_gain_leaves_cast_rng_actor_death_positions_and_ids_unchanged() {
    let fx = fixtures();

    // (A) Empty selection + attacking Zombie + 5 XP collected: only hero level/health/XP change
    // relative to a same-seed control with no covering gem. Monster state, skill mask/cooldowns,
    // projectile/gem ID counters and RNG draws are identical.
    let spawns = [spawn(1, MonsterKind::Zombie1, 20, 0)];
    let mut leveled = world_with_staged_gems(
        &fx,
        OpeningSkillSelection::Empty,
        &spawns,
        &[(1, 0, 5), (400, 0, 9)],
    );
    let mut control_value = snapshot_value(&build(&fx, OpeningSkillSelection::Empty, &spawns));
    control_value["gems"] = staged_gem_store(&[(400, 0, 9)]);
    let mut control = restore_value(&fx, control_value).expect("control restores");
    let mut leveled_rng = rng_streams(77);
    let mut control_rng = rng_streams(77);
    let leveled_out = step(&mut leveled, 1, 0, 0, &mut leveled_rng);
    let control_out = step(&mut control, 1, 0, 0, &mut control_rng);
    assert_eq!(leveled_out.monster_events, control_out.monster_events);
    assert_eq!(leveled_out.hero_damage_half, control_out.hero_damage_half);
    assert_eq!(rng_value(&leveled_rng), rng_value(&control_rng));
    assert_eq!(
        leveled_rng.gameplay().draw_count(),
        1,
        "one Zombie pick draw; no cast RNG"
    );
    assert_eq!(
        leveled.actors(),
        control.actors(),
        "monster positions/modes/clocks unchanged"
    );
    let zombie = leveled.actor(MonsterId::new(1)).expect("zombie");
    assert_eq!(zombie.position(), point_units(20, 0));
    assert_eq!(zombie.action_clock_units(), 0);
    assert_eq!(zombie.cooldown_units(), 0);
    assert_eq!(zombie.chilled_for_units(), 0);
    assert!(matches!(
        zombie.mode(),
        MonsterMode::Attack {
            event_fired: false,
            ..
        }
    ));
    assert_eq!(leveled.skills(), control.skills());
    for kind in SkillKind::ALL {
        assert!(!leveled.skills().is_known(kind));
        assert_eq!(leveled.skills().cooldown(kind).remaining_units(), 0);
    }
    assert_eq!(leveled.projectiles(), control.projectiles());
    assert_eq!(leveled.projectiles().next_id(), 1);
    assert!(leveled.projectiles().is_empty());
    // Gem IDs: two preloaded gems (ids 1 and 2), near id 1 collected; id counter is 3, the
    // remaining far gem id 2 keeps its position/value, and the life helper allocated nothing.
    assert_eq!(leveled.gems().next_id(), 3);
    assert_eq!(leveled.gems().gem_count(), 1);
    let remaining = leveled.gems().gems()[0];
    assert_eq!(remaining.id().get(), 2);
    assert_eq!(remaining.position(), point_units(400, 0));
    assert_eq!(remaining.value_xp(), 9);
    assert_eq!(
        (leveled.hero_health().current(), leveled.hero_health().max()),
        (168, 168)
    );
    assert_eq!(leveled.level(), 2);
    assert_eq!(leveled.pending_level_ups(), 1);
    assert_eq!(
        (control.hero_health().current(), control.hero_health().max()),
        (160, 160)
    );
    assert_eq!(control.level(), 1);

    // (B) Selected Fire Bolt kills a Fallen at its authoritative position; the kill spot, gem
    // spawn ID/value/position, cooldown, RNG and dead actor state match a same-seed control,
    // while the 4 pre-existing XP + 1 collected kill XP crosses level 2 and raises hero life.
    let spawns = [spawn(1, MonsterKind::Fallen1, 15, 0)];
    let mut leveled_value = snapshot_value(&build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &spawns,
    ));
    leveled_value["experience"] = json!({
        "schema_version": 1,
        "level": 1,
        "total_xp": 4,
        "pending_level_ups": 0,
    });
    let mut leveled = restore_value(&fx, leveled_value).expect("4 XP snapshot restores");
    let mut control = build(
        &fx,
        OpeningSkillSelection::Opening(OpeningSkill::FireBolt),
        &spawns,
    );
    let mut leveled_rng = rng_streams(88);
    let mut control_rng = rng_streams(88);
    let leveled_out = step(&mut leveled, 1, 0, 0, &mut leveled_rng);
    let control_out = step(&mut control, 1, 0, 0, &mut control_rng);
    assert_eq!(rng_value(&leveled_rng), rng_value(&control_rng));
    assert_eq!(leveled_out.hits.len(), 1);
    assert_eq!(control_out.hits.len(), 1);
    assert_eq!(
        leveled_out.hits[0].kill_notice,
        control_out.hits[0].kill_notice
    );
    let notice = leveled_out.hits[0].kill_notice.expect("kill notice");
    assert_eq!(notice.foe_id, MonsterId::new(1));
    assert_eq!(
        notice.spot,
        point_units(15, 0),
        "dying position unchanged by life gain"
    );
    assert_eq!(notice.experience_points, 1);
    assert_eq!(
        leveled_out.hits[0].gem_spawned,
        control_out.hits[0].gem_spawned
    );
    assert_eq!(
        leveled_out.hits[0].gem_spawned.map(|gem| gem.get()),
        Some(1)
    );
    assert_eq!(
        leveled_out.hits[0].actor_health_after,
        control_out.hits[0].actor_health_after
    );
    assert_eq!(leveled.actors(), control.actors());
    let fallen = leveled.actor(MonsterId::new(1)).expect("fallen actor");
    assert!(!fallen.is_targetable());
    assert_eq!(fallen.position(), point_units(15, 0));
    assert_eq!(fallen.health().current(), 0);
    assert_eq!(leveled.skills(), control.skills());
    assert_eq!(
        leveled
            .skills()
            .cooldown(SkillKind::FireBolt)
            .remaining_units(),
        24_500
    );
    assert_eq!(leveled.projectiles().next_id(), 2);
    assert_eq!(control.projectiles().next_id(), 2);
    assert_eq!(leveled.gems().next_id(), 2);
    assert_eq!(control.gems().next_id(), 2);
    assert_eq!(leveled.gems().gem_count(), 0);
    assert_eq!(leveled_out.pickup.collected_xp, 1);
    assert_eq!(
        leveled_out.pickup.levelled,
        vec![Levelled {
            level: 2,
            pending: 1
        }]
    );
    assert_eq!(leveled.level(), 2);
    assert_eq!(leveled.total_xp(), 5);
    assert_eq!(
        (leveled.hero_health().current(), leveled.hero_health().max()),
        (168, 168)
    );
    assert_eq!(control_out.pickup.collected_xp, 1);
    assert!(control_out.pickup.levelled.is_empty());
    assert_eq!(control.level(), 1);
    assert_eq!(control.total_xp(), 1);
    assert_eq!(
        (control.hero_health().current(), control.hero_health().max()),
        (160, 160)
    );
}

fn restore_snapshot_json(fx: &Fixtures, value: Value) -> Result<NormalCombatWorld, String> {
    let parsed: NormalWorldSnapshot =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .map_err(|error| error.to_string())
}

#[test]
fn saved_level_health_roundtrips_partial_odd_values_and_rejects_forged_bounds() {
    let fx = fixtures();
    let base = build(&fx, OpeningSkillSelection::Empty, &[]);

    // Reach level 2 (5 XP) and level 3 (14 XP) through the real pickup step.
    let make_level = |xp: u64, expected_level: u32| -> NormalCombatWorld {
        let mut value = snapshot_value(&base);
        value["gems"] = staged_gem_store(&[(1, 0, xp)]);
        let mut world = restore_value(&fx, value).expect("level setup restores");
        let mut rng = rng_streams(9);
        let outcome = step(&mut world, 1, 0, 0, &mut rng);
        assert_eq!(world.level(), expected_level);
        assert!(outcome.pickup.levelled.len() as u32 == expected_level - 1);
        world
    };
    let l2 = make_level(5, 2);
    let l3 = make_level(14, 3);
    assert_eq!(
        (l2.hero_health().current(), l2.hero_health().max()),
        (168, 168)
    );
    assert_eq!(
        (l3.hero_health().current(), l3.hero_health().max()),
        (176, 176)
    );
    assert_eq!(l2.pending_level_ups(), 1);
    assert_eq!(l3.pending_level_ups(), 2);
    assert_eq!(l2.total_xp(), 5);
    assert_eq!(l3.total_xp(), 14);

    // L2 with an ordinary odd partial half value round-trips exactly and is not recomputed or
    // healed on step; continued stepping is byte-identical to the restored copy.
    let mut l2_partial = snapshot_value(&l2);
    l2_partial["hero_health"] = json!({"current": 151, "max": 168});
    let l2_text = serde_json::to_string(
        &serde_json::from_value::<NormalWorldSnapshot>(l2_partial.clone())
            .expect("generic L2 partial parses"),
    )
    .unwrap();
    let parsed: NormalWorldSnapshot =
        serde_json::from_str(&l2_text).expect("L2 partial strict parse");
    assert_eq!(serde_json::to_string(&parsed).unwrap(), l2_text);
    let mut restarted_l2 = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("L2 odd partial restores");
    assert_eq!(
        (
            restarted_l2.hero_health().current(),
            restarted_l2.hero_health().max()
        ),
        (151, 168)
    );
    assert_eq!(restarted_l2.view().hero_health_half, 151);
    assert_eq!(restarted_l2.view().hero_max_health_half, 168);
    let mut restarted_rng = rng_streams(12);
    let restarted_out = step(&mut restarted_l2, 2, 0, 0, &mut restarted_rng);
    assert_eq!(
        (
            restarted_out.hero_health_after.current(),
            restarted_out.hero_health_after.max()
        ),
        (151, 168)
    );
    assert!(!restarted_out.hero_died);
    assert_eq!(restarted_l2.level(), 2);
    assert_eq!(restarted_l2.pending_level_ups(), 1);

    // L3 odd partial half value round-trips exactly too.
    let mut l3_partial = snapshot_value(&l3);
    l3_partial["hero_health"] = json!({"current": 143, "max": 176});
    let l3_text = serde_json::to_string(
        &serde_json::from_value::<NormalWorldSnapshot>(l3_partial.clone())
            .expect("generic L3 partial parses"),
    )
    .unwrap();
    let parsed: NormalWorldSnapshot = serde_json::from_str(&l3_text).expect("L3 partial parse");
    assert_eq!(serde_json::to_string(&parsed).unwrap(), l3_text);
    let mut restarted_l3 = NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
        .expect("L3 odd partial restores");
    assert_eq!(
        (
            restarted_l3.hero_health().current(),
            restarted_l3.hero_health().max()
        ),
        (143, 176)
    );
    assert_eq!(restarted_l3.level(), 3);
    assert_eq!(restarted_l3.total_xp(), 14);
    assert_eq!(restarted_l3.pending_level_ups(), 2);
    let mut restarted_l3_rng = rng_streams(13);
    let restarted_l3_out = step(&mut restarted_l3, 2, 0, 0, &mut restarted_l3_rng);
    assert_eq!(
        (
            restarted_l3_out.hero_health_after.current(),
            restarted_l3_out.hero_health_after.max()
        ),
        (143, 176)
    );

    // Valid level-2 partial 150/168 + 9 XP gain: +8 current and +8 max only for the one new
    // level (158/176), never overwritten to maximum.
    let mut l2_gain_value = snapshot_value(&l2);
    l2_gain_value["hero_health"] = json!({"current": 150, "max": 168});
    l2_gain_value["gems"] = staged_gem_store(&[(1, 0, 9)]);
    let mut l2_gain = restore_value(&fx, l2_gain_value).expect("L2 150/168 + 9 XP restores");
    let mut l2_gain_rng = rng_streams(14);
    let gain_out = step(&mut l2_gain, 1, 0, 0, &mut l2_gain_rng);
    assert_eq!(gain_out.pickup.collected_xp, 9);
    assert_eq!(
        gain_out.pickup.levelled,
        vec![Levelled {
            level: 3,
            pending: 2
        }]
    );
    assert_eq!(
        (
            gain_out.hero_health_after.current(),
            gain_out.hero_health_after.max()
        ),
        (158, 176)
    );
    assert_eq!(l2_gain.total_xp(), 14);
    assert_eq!(l2_gain.level(), 3);
    assert_eq!(l2_gain.pending_level_ups(), 2);
    assert!(l2_gain.hero_health().current() < l2_gain.hero_health().max());

    // Forged health/level cross-fields must fail typed with no world/RNG mutation and no
    // rewrite of the parsed snapshot.
    let originals = [
        ("l2", snapshot_value(&l2), 168_u32),
        ("l3", snapshot_value(&l3), 176_u32),
    ];
    for (label, original, expected_max) in &originals {
        let level = if *label == "l2" { 2 } else { 3 };
        let cases: Vec<(&str, Value)> = vec![
            // Old level-1 max 160 at level 2/3.
            ("old_160_max", json!({"current": 150, "max": 160})),
            // Wrong level max swapped between levels.
            (
                "swapped_max",
                json!({"current": 150, "max": if level == 2 { 176 } else { 168 }}),
            ),
            // Full-health but wrong max.
            (
                "full_wrong_max",
                json!({"current": *expected_max + 8, "max": *expected_max + 8}),
            ),
        ];
        for (case, health) in cases {
            let mut forged = original.clone();
            forged["hero_health"] = health.clone();
            match serde_json::from_value::<NormalWorldSnapshot>(forged.clone()) {
                Err(error) => {
                    // Strict snapshot parsing already derives the expected level max, so the
                    // forged cross-field rejects before any snapshot/world exists.
                    assert!(
                        error.to_string().contains("snapshot hero max half health"),
                        "{label}/{case}: unexpected parse error {error}"
                    );
                }
                Ok(parsed) => {
                    // If a path ever yields a structural snapshot, restore must still reject it
                    // typed without rewriting the snapshot bytes.
                    let parsed_text = serde_json::to_string(&parsed).unwrap();
                    let parsed_clone = parsed.clone();
                    let error =
                        NormalCombatWorld::restore(parsed, &fx.base, &fx.opening, &fx.encounter)
                            .expect_err("forged max must reject");
                    assert!(
                        matches!(error, NormalWorldError::InvalidSnapshot { .. }),
                        "{label}/{case}: unexpected error {error:?}"
                    );
                    assert_eq!(
                        serde_json::to_string(&parsed_clone).unwrap(),
                        parsed_text,
                        "{label}/{case}: rejected snapshot must not be rewritten"
                    );
                }
            }
        }
        // Current > max is rejected structurally by HealthHalf.
        let mut over = original.clone();
        over["hero_health"] = json!({"current": *expected_max + 1, "max": *expected_max});
        assert!(
            serde_json::from_value::<NormalWorldSnapshot>(over).is_err(),
            "{label}: current > max must reject"
        );
        // Full max allowed only with current <= max and exact level max.
        let mut exact = original.clone();
        exact["hero_health"] = json!({"current": 0, "max": *expected_max});
        let restored_zero =
            restore_value(&fx, exact).expect("dead 0/derived-max snapshot restores");
        assert_eq!(
            (
                restored_zero.hero_health().current(),
                restored_zero.hero_health().max()
            ),
            (0, *expected_max)
        );
        // Level 1 with level-2/3 max is forged.
        let mut l1_forged = snapshot_value(&base);
        l1_forged["hero_health"] = json!({"current": 160, "max": *expected_max});
        if *expected_max != 160 {
            assert!(
                restore_snapshot_json(&fx, l1_forged).is_err(),
                "{label}: level-1 snapshot with non-160 max must reject"
            );
        }
    }

    // Invalid experience levels/curves reject typed (level 4 unsupported curve, level 0,
    // incoherent pending/total).
    let mut l4 = snapshot_value(&l3);
    l4["experience"] = json!({
        "schema_version": 1,
        "level": 4,
        "total_xp": 23,
        "pending_level_ups": 3,
    });
    l4["hero_health"] = json!({"current": 184, "max": 184});
    let error = restore_snapshot_json(&fx, l4).expect_err("level 4 unsupported curve rejects");
    assert!(
        error.contains("experience gain beyond the verified level-3 threshold"),
        "{error}"
    );
    let mut l0 = snapshot_value(&base);
    l0["experience"] = json!({
        "schema_version": 1,
        "level": 0,
        "total_xp": 0,
        "pending_level_ups": 0,
    });
    assert!(restore_snapshot_json(&fx, l0).is_err(), "level 0 rejects");
    // Pending level-ups may legitimately be consumed by the parent's card offer (level 2 with
    // pending 0 is valid, life/max still derive from the level), but pending beyond the gained
    // levels is invalid.
    let mut consumed_pending = snapshot_value(&l2);
    consumed_pending["experience"] = json!({
        "schema_version": 1,
        "level": 2,
        "total_xp": 5,
        "pending_level_ups": 0,
    });
    let after_card = restore_snapshot_json(&fx, consumed_pending)
        .expect("consumed pending level-up at level 2 with its 168 max restores");
    assert_eq!(after_card.pending_level_ups(), 0);
    assert_eq!(
        (
            after_card.hero_health().current(),
            after_card.hero_health().max()
        ),
        (168, 168)
    );
    let mut bad_pending = snapshot_value(&l2);
    bad_pending["experience"] = json!({
        "schema_version": 1,
        "level": 2,
        "total_xp": 5,
        "pending_level_ups": 2,
    });
    assert!(
        restore_snapshot_json(&fx, bad_pending).is_err(),
        "pending mismatch rejects"
    );
    let mut bad_total = snapshot_value(&l2);
    bad_total["experience"] = json!({
        "schema_version": 1,
        "level": 2,
        "total_xp": 4,
        "pending_level_ups": 1,
    });
    assert!(
        restore_snapshot_json(&fx, bad_total).is_err(),
        "total/level mismatch rejects"
    );

    // Next unsupported XP gain at level 3 fails typed while the world, health and RNG remain
    // unchanged. (L3 176/176 + 1 XP gem in collection radius.)
    let mut l3_gain_value = snapshot_value(&l3);
    l3_gain_value["gems"] = staged_gem_store(&[(1, 0, 1)]);
    let mut l3_gain = restore_value(&fx, l3_gain_value).expect("L3 + 1 XP setup restores");
    let before_world = snapshot_value(&l3_gain);
    let mut gain_rng = rng_streams(22);
    let before_rng = rng_value(&gain_rng);
    let error = l3_gain
        .step(tick(1), point_units(0, 0), &mut gain_rng)
        .expect_err("XP past level 3 rejects");
    assert_eq!(
        error,
        NormalWorldError::Pickup(PickupError::UnsupportedSubsequentCurve)
    );
    assert_eq!(snapshot_value(&l3_gain), before_world);
    assert_eq!(rng_value(&gain_rng), before_rng);
    assert_eq!(gain_rng.gameplay().draw_count(), 0);
    assert_eq!(
        (l3_gain.hero_health().current(), l3_gain.hero_health().max()),
        (176, 176)
    );
    assert_eq!(l3_gain.level(), 3);
    assert_eq!(l3_gain.total_xp(), 14);
    assert_eq!(l3_gain.pending_level_ups(), 2);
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
