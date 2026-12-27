//! Verified contract tests for the shared Normal-mode host bridge.
//!
//! These tests construct real verified base/opening content manifests through
//! the `d2s-content` importer from embedded pinned-layout wiki pages (no ambient
//! filesystem or reference install paths at runtime), drive the authoritative
//! `d2s_sim::Game` only through public commands/steps/save APIs, and consume
//! sealed `d2s-client-api` frames through real `FrameCursor`s.

use std::sync::{Arc, OnceLock};

use d2s_client_api as api;
use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
use d2s_content::{
    ContentManifest, ImportOptions, MemoryInputProvider, REFERENCE_BUILD, REFERENCE_COMMIT,
    REFERENCE_KIT_ID, REFERENCE_KIT_SHA256, REFERENCE_PRODUCT, import_content_text, sha256_hex,
};
use d2s_host::{
    HERO_VARIANT, HERO_VISUAL_ID, NORMAL_SLICE_SCOPE, NormalActorAttackBoundary,
    NormalActorBoundary, NormalAnimationFacts, NormalController, NormalHostError,
    NormalProjectionError, NormalProjectionView, NormalSaveBundle, frame_meta,
    hero_appearance as _hero_appearance, inspect_view, normal_actor_appearance,
    opening_skill_description_text_id, opening_skill_title_text_id, opening_skill_visual_id,
};
use d2s_sim as sim;
use d2s_sim::game::{
    GameInit, GameModeKind, NormalFixtureOpening, NormalGameInit, NormalStagedFixture,
    NormalUnsupportedMechanism,
};
use d2s_sim::monster::{AttackMode, MonsterId, MonsterKind, MonsterMode};
use d2s_sim::movement::HERO_SPEED_PER_TICK_RAW;
use d2s_sim::normal_world::{
    NormalWorldActorAnimation, NormalWorldAnimationUnavailable, NormalWorldScenarioKind,
    StagedSpawnRequest,
};

const BASE_ATTR_URI: &str = "test/wiki/attributes/index.html";
const BASE_SKILLS_URI: &str = "test/wiki/skill-systems/index.html";
const BASE_RUN_URI: &str = "test/wiki/a-run/index.html";
const OPENING_ATTR_URI: &str = "test/wiki/opening/attributes/index.html";
const OPENING_STATS_URI: &str = "test/wiki/opening/stats/index.html";
const OPENING_INDEX_URI: &str = "test/wiki/opening/skills/index.html";
const OPENING_FIRE_URI: &str = "test/wiki/opening/fire-bolt/index.html";
const OPENING_CHARGED_URI: &str = "test/wiki/opening/charged-bolt/index.html";
const OPENING_ICE_URI: &str = "test/wiki/opening/ice-bolt/index.html";

fn base_attributes_page() -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="classes">
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Strength</span></th>
<th><span data-in="en">Dexterity</span></th>
<th><span data-in="en">Vitality</span></th>
<th><span data-in="en">Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Sorceress</span></td><td>10</td><td>25</td><td>10</td><td>35</td></tr>
</tbody></table></div>
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Life at level 1</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Sorceress</span></td><td>80</td></tr>
</tbody></table></div>
</section>
{}
</article></body></html>"#,
        wiki_build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
    )
}

fn base_skill_systems_page() -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="first-card">
<h2><span data-in="en">The first card</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new run starts with no skill, as a Diablo II character starts with no skill point spent. Its first card comes at once: one card for each of your class’s three trees.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
        wiki_build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
    )
}

fn base_a_run_page() -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="level-ups">
<h2><span data-in="en">Level-ups and cards</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new hero’s first run starts at level 1 with no skill, only Diablo II’s Attack with your class’s starting weapon, which takes no slot. Your first card comes at once: one first skill of each tree.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
        wiki_build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
    )
}

fn opening_attributes_page() -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="attributes">
<ul class="wiki-rules">
<li><span data-in="en">Unlike Diablo II, Energy doesn’t power your skills with mana: no skill uses mana here.</span><span data-in="ko" lang="ko">이 게임의 기술은 마나를 쓰지 않습니다.</span></li>
</ul>
</section>
<section id="classes">
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Strength</span></th>
<th><span data-in="en">Dexterity</span></th>
<th><span data-in="en">Vitality</span></th>
<th><span data-in="en">Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Barbarian</span></td><td>30</td><td>20</td><td>25</td><td>10</td></tr>
<tr><td><span data-in="en">Sorceress</span></td><td>10</td><td>25</td><td>10</td><td>35</td></tr>
</tbody></table></div>
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Life at level 1</span></th>
<th><span data-in="en">Life a level</span></th>
<th><span data-in="en">Life a point of Vitality</span></th>
<th><span data-in="en">Mana at level 1</span></th>
<th><span data-in="en">Mana a level</span></th>
<th><span data-in="en">Mana a point of Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Barbarian</span></td><td>110</td><td>4</td><td>8</td><td>10</td><td>1</td><td>1</td></tr>
<tr><td><span data-in="en">Sorceress</span></td><td>80</td><td>4</td><td>6</td><td>35</td><td>2</td><td>2</td></tr>
</tbody></table></div>
</section>
{}
</article></body></html>"#,
        wiki_build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
    )
}

fn opening_stats_page() -> String {
    format!(
        r#"<!doctype html><html><body><article>
<section id="life-and-mana">
<ul class="wiki-rules">
<li><span data-in="en"><b>Mana</b>: no skill uses mana here, so the globe stays full. Its number is the mana a Diablo II hero of your class, level, Energy and items would have.</span><span data-in="ko" lang="ko">마나 구슬은 항상 가득 차 있습니다.</span></li>
</ul>
</section>
{}
</article></body></html>"#,
        wiki_build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
    )
}

fn opening_index_page() -> String {
    format!(
        r#"<!doctype html><html><body><article>
<div class="wiki-trees">
<div class="wiki-tree"><h3><span data-in="en">Fire Skills</span></h3><ul class="wiki-list">
<li><a class="wiki-row" href="../../../wiki/skills/sorceress/fire-bolt/"><span class="wiki-icon wiki-icon-m" data-icon="Fire Bolt" data-el="fire"><span>F</span></span><span class="wiki-row-name"><span data-in="en">Fire Bolt</span><span data-in="ko" lang="ko">화염탄</span></span><span class="wiki-row-meta">1 · 8</span></a></li>
</ul></div>
<div class="wiki-tree"><h3><span data-in="en">Lightning Skills</span></h3><ul class="wiki-list">
<li><a class="wiki-row" href="../../../wiki/skills/sorceress/charged-bolt/"><span class="wiki-icon wiki-icon-m" data-icon="Charged Bolt" data-el="lightning"><span>C</span></span><span class="wiki-row-name"><span data-in="en">Charged Bolt</span><span data-in="ko" lang="ko">번개 줄기</span></span><span class="wiki-row-meta">1 · 8</span></a></li>
</ul></div>
<div class="wiki-tree"><h3><span data-in="en">Cold Skills</span></h3><ul class="wiki-list">
<li><a class="wiki-row" href="../../../wiki/skills/sorceress/ice-bolt/"><span class="wiki-icon wiki-icon-m" data-icon="Ice Bolt" data-el="cold"><span>I</span></span><span class="wiki-row-name"><span data-in="en">Ice Bolt</span><span data-in="ko" lang="ko">얼음살</span></span><span class="wiki-row-meta">1 · 8</span></a></li>
</ul></div>
</div>
{}
</article></body></html>"#,
        wiki_build_footer(REFERENCE_BUILD, REFERENCE_COMMIT)
    )
}

fn wiki_build_footer(build: &str, commit: &str) -> String {
    format!(
        "<p class=\"wiki-build quiet\"><span data-in=\"en\">From the game’s code as of build</span> {build} ·{commit}.</p>"
    )
}

#[allow(clippy::too_many_arguments)]
fn opening_skill_page(
    name: &str,
    tree_label: &str,
    element_label: &str,
    level_one: &str,
    recharge: &str,
    notes: &[&str],
) -> String {
    let notes: String = notes
        .iter()
        .map(|claim| {
            format!(
                "<li><span data-in=\"en\">{claim}</span><span data-in=\"ko\" lang=\"ko\">ko</span></li>"
            )
        })
        .collect();
    format!(
        r#"<!doctype html><html><body><article>
<div class="wiki-hero"><span class="wiki-icon wiki-icon-l" data-icon="{name}" data-el="{tree}"><span>{initial}</span></span><div><dl class="wiki-facts">
<div><dt><span data-in="en">Skill</span></dt><dd><span data-in="en">Sorceress</span> · <span data-in="en">{tree_label}</span></dd></div>
<div><dt><span data-in="en">Element</span></dt><dd><span data-in="en">{element_label}</span></dd></div>
<div><dt><span data-in="en">Required level</span></dt><dd>1</dd></div>
<div><dt><span data-in="en">Max level</span></dt><dd>8</dd></div>
</dl></div></div>
<section id="what"><h2><span data-in="en">What it does</span></h2><dl class="wiki-facts">
<div><dt><span data-in="en">At level 1</span></dt><dd><span data-in="en">{level_one}</span><span data-in="ko" lang="ko">ko</span></dd></div>
<div><dt><span data-in="en">At max level</span></dt><dd><span data-in="en">Fires more bolts.</span></dd></div>
</dl></section>
<section id="notes"><h2><span data-in="en">In this game</span></h2><ul class="wiki-rules">{notes}</ul></section>
<section id="levels"><h2><span data-in="en">Every level</span></h2><div><table class="wiki-table"><thead><tr>
<th><span data-in="en">Level</span></th><th><span data-in="en">What it does</span></th><th><span data-in="en">Recharge</span></th>
</tr></thead><tbody>
<tr><td>1</td><td><span data-in="en">{level_one}</span><span data-in="ko" lang="ko">ko</span></td><td>{recharge}<span data-in="en">s</span><span data-in="ko" lang="ko">초</span></td></tr>
</tbody></table></div></section>
<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> {build} ·{commit}.</p>
</article></body></html>"#,
        name = name,
        tree = tree_label,
        initial = name.chars().next().unwrap_or('?'),
        tree_label = tree_label,
        element_label = element_label,
        level_one = level_one,
        notes = notes,
        recharge = recharge,
        build = REFERENCE_BUILD,
        commit = REFERENCE_COMMIT,
    )
}

fn reference_json() -> String {
    format!(
        r#"{{"product":"{}","build":"{}","commit":"{}","kit_id":"{}","kit_sha256":"{}"}}"#,
        REFERENCE_PRODUCT,
        REFERENCE_BUILD,
        REFERENCE_COMMIT,
        REFERENCE_KIT_ID,
        REFERENCE_KIT_SHA256
    )
}

fn source_spec_json(id: &str, uri: &str, bytes: &[u8]) -> String {
    format!(
        r#"{{"id":"{id}","kind":"wiki-html","uri":"{uri}","sha256":"{}","bytes":{}}}"#,
        sha256_hex(bytes),
        bytes.len()
    )
}

fn base_manifest() -> ContentManifest {
    let attributes = base_attributes_page();
    let skills = base_skill_systems_page();
    let run = base_a_run_page();
    let mut provider = MemoryInputProvider::new();
    provider.insert_wiki_html(BASE_ATTR_URI, attributes.as_bytes().to_vec());
    provider.insert_wiki_html(BASE_SKILLS_URI, skills.as_bytes().to_vec());
    provider.insert_wiki_html(BASE_RUN_URI, run.as_bytes().to_vec());
    let input = format!(
        r#"{{"schema":"d2rust.content-input/1","mode":"normalize","description":"Synthetic pinned-layout Normal controller base manifest.","reference":{},"require_build_match":true,"sources":[{},{},{}],"records":[{{"id":"run.first_hand","type":"run.first_hand","extractor":"wiki.run.first_hand","sources":["wiki.skill-systems","wiki.a-run"]}},{{"id":"run.initial_skills","type":"run.initial_skills","extractor":"wiki.run.initial_skills","sources":["wiki.skill-systems","wiki.a-run"]}},{{"id":"sorceress.base_attributes","type":"class.base_attributes","extractor":"wiki.class_table.attributes","sources":["wiki.attributes"],"args":{{"class_id":"sorceress"}}}},{{"id":"sorceress.starting_life","type":"class.starting_life","extractor":"wiki.class_table.starting_life","sources":["wiki.attributes"],"args":{{"class_id":"sorceress"}}}}]}}"#,
        reference_json(),
        source_spec_json("wiki.attributes", BASE_ATTR_URI, attributes.as_bytes()),
        source_spec_json("wiki.skill-systems", BASE_SKILLS_URI, skills.as_bytes()),
        source_spec_json("wiki.a-run", BASE_RUN_URI, run.as_bytes()),
    );
    import_content_text(
        &input,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .expect("base content import")
    .content_manifest()
    .expect("base content manifest")
    .clone()
}

fn opening_manifest() -> ContentManifest {
    let attributes = opening_attributes_page();
    let stats = opening_stats_page();
    let index = opening_index_page();
    let fire = opening_skill_page(
        "Fire Bolt",
        "Fire Skills",
        "Fire",
        "Fires 1 bolt at the nearest monsters for 21 damage.",
        "0.85",
        &["Each bolt bursts on the first monster it hits."],
    );
    let charged = opening_skill_page(
        "Charged Bolt",
        "Lightning Skills",
        "Lightning",
        "Fires 5 sparks of lightning for 11 damage each.",
        "1.36",
        &[
            "Its sparks fan out toward the nearest monster and wander as they fly. It casts only with a monster in reach.",
            "Each spark stops at the first monster it hits, so a monster in front of you can take several sparks of one cast.",
            "A spark flies at 60% of a Fire Bolt’s speed, for 1.96 times as long, as Diablo II’s does.",
        ],
    );
    let ice = opening_skill_page(
        "Ice Bolt",
        "Cold Skills",
        "Cold",
        "Fires 1 bolt of ice that pierces 1 and chills, for 18 damage.",
        "1.2",
        &[
            "Each bolt passes through the monsters it pierces, hitting and chilling each once, and stops at the next.",
        ],
    );
    let mut provider = MemoryInputProvider::new();
    provider.insert_wiki_html(OPENING_ATTR_URI, attributes.as_bytes().to_vec());
    provider.insert_wiki_html(OPENING_STATS_URI, stats.as_bytes().to_vec());
    provider.insert_wiki_html(OPENING_INDEX_URI, index.as_bytes().to_vec());
    provider.insert_wiki_html(OPENING_FIRE_URI, fire.as_bytes().to_vec());
    provider.insert_wiki_html(OPENING_CHARGED_URI, charged.as_bytes().to_vec());
    provider.insert_wiki_html(OPENING_ICE_URI, ice.as_bytes().to_vec());
    let input = format!(
        r#"{{"schema":"d2rust.content-input/1","mode":"normalize","description":"Synthetic pinned-layout Sorceress opening manifest for Normal controller tests.","reference":{},"require_build_match":true,"sources":[{},{},{},{},{},{}],"records":[{{"id":"sorceress.initial_mana","type":"class.initial_mana","extractor":"wiki.class_table.initial_mana","sources":["wiki.attributes","wiki.stats"],"args":{{"class_id":"sorceress"}}}},{{"id":"sorceress.opening_skills","type":"class.opening_skills","extractor":"wiki.skill_pages.opening_skills","sources":["wiki.sorceress-skills","wiki.fire-bolt","wiki.charged-bolt","wiki.ice-bolt"],"args":{{"class_id":"sorceress"}}}}]}}"#,
        reference_json(),
        source_spec_json("wiki.attributes", OPENING_ATTR_URI, attributes.as_bytes()),
        source_spec_json("wiki.stats", OPENING_STATS_URI, stats.as_bytes()),
        source_spec_json("wiki.sorceress-skills", OPENING_INDEX_URI, index.as_bytes()),
        source_spec_json("wiki.fire-bolt", OPENING_FIRE_URI, fire.as_bytes()),
        source_spec_json("wiki.charged-bolt", OPENING_CHARGED_URI, charged.as_bytes()),
        source_spec_json("wiki.ice-bolt", OPENING_ICE_URI, ice.as_bytes()),
    );
    import_content_text(
        &input,
        &provider,
        ImportOptions {
            require_build_match: true,
        },
    )
    .expect("opening content import")
    .content_manifest()
    .expect("opening content manifest")
    .clone()
}

fn manifests() -> &'static (ContentManifest, ContentManifest) {
    static MANIFESTS: OnceLock<(ContentManifest, ContentManifest)> = OnceLock::new();
    MANIFESTS.get_or_init(|| (base_manifest(), opening_manifest()))
}

fn session(raw: u64) -> sim::SessionId {
    sim::SessionId::new(raw).unwrap()
}

fn tick(raw: u64) -> sim::Tick {
    sim::Tick::new(raw).unwrap()
}

fn client_session(raw: u64) -> api::SessionId {
    api::SessionId::new(raw)
}

fn client_generation(raw: u32) -> api::GenerationId {
    api::GenerationId::new(raw)
}

fn client_tick(raw: u64) -> api::Tick {
    api::Tick::new(raw)
}

fn host_with_generation(seed: u32, generation: u32) -> NormalController {
    let (base, opening) = manifests();
    NormalController::new(
        NormalGameInit::new(
            session(42),
            sim::GenerationId::new(generation),
            sim::RunSeed::new(seed),
        ),
        base,
        opening,
    )
    .expect("verified Normal host")
}

fn host(seed: u32) -> NormalController {
    host_with_generation(seed, 0)
}

fn hero_facts(host: &NormalController) -> NormalAnimationFacts {
    let mut facts = NormalAnimationFacts::new();
    facts
        .insert(
            host.view().hero_key(),
            api::AnimState::new(api::AnimSemantic::Idle, 0, 1, 0, Some(30)),
        )
        .unwrap();
    facts
}

fn authoritative_position(host: &NormalController) -> (i32, i32) {
    let view = host.view();
    let point = view.normal().expect("normal state").movement.position();
    (point.x.raw(), point.y.raw())
}

fn authoritative_facing(host: &NormalController) -> (i32, i32) {
    let view = host.view();
    view.normal()
        .expect("normal state")
        .movement
        .facing()
        .raw_components()
}

fn admit_move(
    host: &mut NormalController,
    id: u64,
    seq: u32,
    expected_ui_revision: Option<u64>,
    payload: sim::ClientCommand,
) {
    let envelope = host
        .command_envelope(
            sim::CommandId::new(id).unwrap(),
            seq,
            expected_ui_revision,
            payload,
        )
        .unwrap();
    host.apply_commands(vec![envelope]).unwrap();
}

fn admit_move_next(
    host: &mut NormalController,
    id: u64,
    expected_ui_revision: Option<u64>,
    payload: sim::ClientCommand,
) {
    let seq = host.view().next_expected_seq().unwrap();
    admit_move(host, id, seq, expected_ui_revision, payload);
}

fn admit_pick(host: &mut NormalController, id: u64, index: u8) -> sim::BetweenTickOutcome {
    let seq = host.view().next_expected_seq().unwrap();
    let expected = Some(host.view().ui_revision().get());
    let envelope = host
        .command_envelope(
            sim::CommandId::new(id).unwrap(),
            seq,
            expected,
            sim::ClientCommand::PickCard { index },
        )
        .unwrap();
    host.apply_commands(vec![envelope]).unwrap();
    host.apply_between_tick_commands().unwrap()
}

fn step_stepped(host: &mut NormalController) -> sim::StepReport {
    match host.step_tick().unwrap() {
        sim::TickOutcome::Stepped(report) => report,
        sim::TickOutcome::NoAdvance(no_advance) => {
            panic!("expected Stepped, got {no_advance:?}")
        }
    }
}

fn assert_same_save(
    a: &sim::SaveState<sim::SimSavePayload>,
    b: &sim::SaveState<sim::SimSavePayload>,
) {
    assert_eq!(a.header(), b.header());
    assert_eq!(a.state(), b.state());
}

#[test]
fn inspect_converts_authoritative_normal_hero_position_and_facing_exactly() {
    let host = host(0x1234_5678);
    let meta = host.frame_meta().unwrap();
    assert_eq!(meta.session, client_session(42));
    assert_eq!(meta.generation, client_generation(0));
    assert_eq!(meta.tick, client_tick(0));
    assert_eq!(meta.tick_duration, api::CANONICAL_TICK_DURATION);
    assert_eq!(meta.tick_duration.numerator, 1);
    assert_eq!(meta.tick_duration.denominator, 30);
    assert_eq!(frame_meta(&host.view()).unwrap(), meta);

    let inspection = host.inspect().unwrap();
    assert_eq!(inspection.meta, meta);
    assert_eq!(inspection.hero.key, host.view().hero_key());
    assert_eq!(inspection.hero.key.generation().get(), 0);
    assert_eq!(inspection.hero.position, api::Position::from_raw(0, 0));
    assert_eq!(inspection.hero.facing, api::Facing::EAST);
    assert_eq!(inspection.hero.facing.x().raw(), 65_536);
    assert_eq!(inspection.hero.facing.y().raw(), 0);
    assert_eq!(
        inspection.hero.appearance,
        api::Appearance::new(HERO_VISUAL_ID, HERO_VARIANT)
    );
    assert_eq!(
        inspection.hero.animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
    assert_eq!(inspection.actors, NormalActorBoundary::NoActiveWorld);
    assert_eq!(
        host.actor_boundary().unwrap(),
        NormalActorBoundary::NoActiveWorld
    );
    assert_eq!(inspection.scope, NORMAL_SLICE_SCOPE);
    assert_eq!(inspection.profile.max_life, 80);
    assert_eq!(inspection.profile.max_mana, 35);
    assert_eq!(inspection.profile.regular_cast_mana_cost, 0);
    assert_eq!(inspection.profile.starting_energy, 35);
    assert!(
        inspection
            .unsupported_mechanisms
            .contains(&NormalUnsupportedMechanism::ActorUpdate)
    );
    assert!(
        inspection
            .unsupported_mechanisms
            .contains(&NormalUnsupportedMechanism::AnimationProfile)
    );
    assert_eq!(inspection.ui.revision, host.view().ui_revision().get());
    assert_eq!(inspection.ui.schema, api::UI_SCHEMA_VERSION);
    let api::UiScreen::Hud(hud) = inspection.ui.screen else {
        panic!("initial Normal view must present HUD");
    };
    assert_eq!(hud.life, 80);
    assert_eq!(hud.max_life, 80);
    assert_eq!(hud.mana, 35);
    assert_eq!(hud.max_mana, 35);
    assert_eq!(hud.level, 1);
    assert_eq!(hud.experience, 0);
    assert_eq!(hud.experience_to_next, 5);
    assert_eq!(hud.gold, 0);
    assert_eq!(hud.kills, 0);
    assert_eq!(hud.elapsed_ticks, 0);

    // The raw view conversion matches `inspect_view` directly.
    assert_eq!(inspect_view(&host.view()).unwrap(), inspection);
    // No mutable controller or hidden defaults are exposed by the projection view.
    let facts = hero_facts(&host);
    let view = NormalProjectionView::try_new(host.view(), &facts).unwrap();
    assert_eq!(view.meta(), meta);
    assert_eq!(view.actor_boundary(), NormalActorBoundary::NoActiveWorld);
    assert_eq!(view.entities().len(), 1);
    assert_eq!(view.entities()[0].0, host.view().hero_key());
    assert_eq!(view.entities()[0].1.position, api::Position::from_raw(0, 0));
    assert_eq!(view.entities()[0].1.facing, api::Facing::EAST);
}

#[test]
fn opening_hand_pick_is_between_tick_and_frame_publication_preserves_ui_revision() {
    let mut host = host(0);
    let ui_initial = host.view().ui_revision().get();
    assert_eq!(ui_initial, 1);

    let report = step_stepped(&mut host);
    assert_eq!(report.tick, tick(1));
    assert!(matches!(report.post_state, sim::PlayState::LevelUp(_)));
    assert_eq!(host.view().gameplay_draws(), 3);
    assert_eq!(authoritative_position(&host), (0, 0));
    let level_revision = host.view().ui_revision().get();
    assert!(level_revision > ui_initial);

    let inspection = host.inspect().unwrap();
    let api::UiScreen::LevelUp(level) = &inspection.ui.screen else {
        panic!("tick 1 must open the canonical opening card hand");
    };
    assert_eq!(level.offers.len(), 3);
    let expected_skills = [
        sim::OpeningSkill::FireBolt,
        sim::OpeningSkill::ChargedBolt,
        sim::OpeningSkill::IceBolt,
    ];
    for (offer, skill) in level.offers.iter().zip(expected_skills) {
        assert_eq!(offer.visual, opening_skill_visual_id(skill));
        assert_eq!(offer.variant, 1);
        assert_eq!(offer.title, opening_skill_title_text_id(skill));
        assert_eq!(offer.description, opening_skill_description_text_id(skill));
    }
    assert_eq!(level.offers[0].visual, api::VisualId::new(0x0101));
    assert_eq!(level.offers[1].visual, api::VisualId::new(0x0102));
    assert_eq!(level.offers[2].visual, api::VisualId::new(0x0103));

    // Before the pick, direct ticks and host frames are accepted NoAdvance.
    assert!(matches!(
        host.step_tick().unwrap(),
        sim::TickOutcome::NoAdvance(no_advance)
            if no_advance.tick == tick(1)
                && matches!(no_advance.state, sim::PlayState::LevelUp(_))
    ));
    let mut accumulator = sim::HostFrameAccumulator::new();
    let frame_outcome = host.advance_host_frame(&mut accumulator, 1.0).unwrap();
    assert_eq!(frame_outcome.ticks_executed, 0);
    assert_eq!(frame_outcome.tick, tick(1));
    assert_eq!(host.view().ui_revision().get(), level_revision);
    assert_eq!(host.view().gameplay_draws(), 3);

    // Presentation-only operations never change the authoritative UI revision.
    let save_before_frames = host.export_save().unwrap();
    let facts = hero_facts(&host);
    let first_frame = host.publish_frame(&facts).unwrap();
    assert!(first_frame.is_keyframe());
    assert_eq!(first_frame.snapshot().seq, 1);
    assert_eq!(first_frame.header().tick, client_tick(1));
    assert_eq!(host.view().ui_revision().get(), level_revision);
    host.request_keyframe();
    assert_eq!(host.view().ui_revision().get(), level_revision);
    assert_same_save(&host.export_save().unwrap(), &save_before_frames);

    // Between-tick pick resolves without advancing tick/RNG/position, and UI
    // revision changes only because the projected screen changed.
    let between = admit_pick(&mut host, 2, 1);
    assert_eq!(between.tick, tick(1));
    assert_eq!(between.applied, vec![sim::CommandId::new(2).unwrap()]);
    assert!(matches!(between.state, sim::PlayState::Playing));
    assert_eq!(host.view().tick(), tick(1));
    assert_eq!(host.view().gameplay_draws(), 3);
    assert_eq!(authoritative_position(&host), (0, 0));
    assert_eq!(
        host.view().hero().action.as_ref().unwrap().skill,
        sim::OpeningSkill::ChargedBolt
    );
    let after_pick_revision = host.view().ui_revision().get();
    assert!(after_pick_revision > level_revision);
    let inspection = host.inspect().unwrap();
    let api::UiScreen::Hud(hud) = inspection.ui.screen else {
        panic!("pick must return to HUD");
    };
    assert_eq!(hud.level, 1);
    assert_eq!(hud.experience, 0);
    assert_eq!(hud.gold, 0);
    assert_eq!(hud.mana, 35);
    assert_eq!(hud.elapsed_ticks, 1);

    // The pending request_keyframe hint makes the next frame a complete keyframe
    // resync carrying the new UI revision; it does not change the controller.
    let resync = host.publish_frame(&facts).unwrap();
    assert!(resync.is_keyframe());
    assert_eq!(resync.header().base, None);
    assert_eq!(resync.snapshot().seq, 2);
    let api::FrameBody::Keyframe(keyframe) = resync.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(keyframe.ui.revision, after_pick_revision);
    assert!(matches!(keyframe.ui.screen, api::UiScreen::Hud(_)));
    assert_eq!(host.view().ui_revision().get(), after_pick_revision);
    let save_after = host.export_save().unwrap();
    assert_eq!(save_after.header().tick(), tick(1));
    assert_eq!(
        save_after
            .state()
            .normal
            .as_ref()
            .unwrap()
            .movement
            .position()
            .x
            .raw(),
        0
    );

    // Following tick is a regular delta from the accepted Hud state.
    let report = step_stepped(&mut host);
    assert_eq!(report.tick, tick(2));
    assert!(matches!(report.post_state, sim::PlayState::Playing));
    assert_eq!(host.view().gameplay_draws(), 3);
    let next = host.publish_frame(&facts).unwrap();
    assert!(!next.is_keyframe());
    assert_eq!(next.header().base.unwrap().seq, 2);
    assert_eq!(next.snapshot().seq, 3);
    assert_eq!(next.header().tick, client_tick(2));
    let api::FrameBody::Delta(delta) = next.body() else {
        panic!("expected delta");
    };
    assert_eq!(delta.spawns.len(), 0);
    assert_eq!(delta.updates.len(), 0);
    assert!(delta.retired.is_empty());
    let next_ui = delta.ui.as_ref().expect("tick 2 HUD elapsed change");
    assert!(next_ui.revision > after_pick_revision);
    let api::UiScreen::Hud(next_hud) = &next_ui.screen else {
        panic!("expected HUD after tick 2");
    };
    assert_eq!(next_hud.elapsed_ticks, 2);
}

#[test]
fn unavailable_animation_is_typed_and_publishes_without_fake_idle() {
    let mut host = host(0);
    let baseline = host.export_save().unwrap();
    let empty = NormalAnimationFacts::new();
    let hero_key = host.view().hero_key();
    let unavailable =
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled);

    // Inspection exposes the exact typed unavailable reason alongside genuine
    // raw position/facing; nothing is inferred from movement or state.
    let inspection = host.inspect().unwrap();
    assert_eq!(inspection.hero.key, hero_key);
    assert_eq!(inspection.hero.position, api::Position::from_raw(0, 0));
    assert_eq!(inspection.hero.facing, api::Facing::EAST);
    assert_eq!(inspection.hero.animation, unavailable);
    let empty_projection = NormalProjectionView::try_new(host.view(), &empty).unwrap();
    assert_eq!(empty_projection.entities().len(), 1);
    assert_eq!(empty_projection.entities()[0].0, hero_key);
    assert_eq!(empty_projection.entities()[0].1.animation, unavailable);

    // Invalid or unknown animation facts still fail closed before publishing and
    // leave the publisher stream untouched.
    let mut invalid = NormalAnimationFacts::new();
    assert_eq!(
        invalid.insert(
            hero_key,
            api::AnimState::new(api::AnimSemantic::Move, 0, 1, 0, Some(0))
        ),
        Err(NormalProjectionError::InvalidAnimation { key: hero_key })
    );

    let idle = api::AnimState::new(api::AnimSemantic::Idle, 0, 1, 0, Some(30));
    let mut valid = NormalAnimationFacts::new();
    valid.insert(hero_key, idle).unwrap();
    assert_eq!(valid.get(hero_key), Some(api::ClientAnimation::Known(idle)));
    let unknown_key =
        sim::DomainEntityKey::new(sim::GenerationId::new(9), sim::DomainEntityId::Hero);
    let mut with_unknown = valid.clone();
    with_unknown.insert(unknown_key, idle).unwrap();
    let error = host.publish_frame(&with_unknown).unwrap_err();
    assert_eq!(
        error,
        NormalHostError::Projection(NormalProjectionError::UnknownAnimationKey {
            key: unknown_key
        })
    );
    assert_eq!(host.publisher().history_len(), 0);
    assert_eq!(host.publisher().next_sequence().unwrap(), 1);
    assert!(host.latest_frame().is_none());

    // Without caller clip facts the host publishes an honest frame carrying
    // explicit typed `Unavailable` (never fabricated `Idle`) under frame schema
    // v3, without mutating Game state or RNG authority.
    assert_eq!(api::FRAME_SCHEMA_VERSION, 5);
    let frame = host.publish_frame(&empty).unwrap();
    assert!(frame.is_keyframe());
    assert_eq!(
        frame.snapshot(),
        api::SnapshotId::new(client_session(42), client_generation(0), 1)
    );
    assert_eq!(frame.header().schema, api::FRAME_SCHEMA_VERSION);
    assert_eq!(frame.header().base, None);
    assert_eq!(frame.header().tick, client_tick(0));
    assert_eq!(frame.header().tick_duration, api::CANONICAL_TICK_DURATION);
    assert_eq!(api::validate_header_shape(frame.header(), true), Ok(()));
    let api::FrameBody::Keyframe(keyframe) = frame.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(
        api::validate_keyframe_shape(frame.header(), keyframe),
        Ok(())
    );
    assert_eq!(api::validate_ui_snapshot(&keyframe.ui), Ok(()));
    assert_eq!(keyframe.entities.len(), 1);
    let entity = &keyframe.entities[0];
    assert_eq!(
        entity.id,
        api::PresentationEntityId::new(0, client_generation(0))
    );
    assert_eq!(entity.position, api::Position::from_raw(0, 0));
    assert_eq!(entity.facing, api::Facing::EAST);
    assert_eq!(entity.animation, unavailable);
    assert_ne!(entity.animation, api::ClientAnimation::Known(idle));
    assert_eq!(entity.appearance, _hero_appearance());
    assert_eq!(keyframe.ui.revision, 1);
    assert!(keyframe.cosmetic_events.is_empty());
    assert_eq!(host.view().ui_revision().get(), 1);
    assert_eq!(host.publisher().history_len(), 1);
    assert_eq!(host.publisher().next_sequence().unwrap(), 2);
    assert_eq!(host.latest_frame().unwrap().snapshot().seq, 1);
    assert_same_save(&host.export_save().unwrap(), &baseline);
    let hero_presentation_id = entity.id;

    // A real movement tick publishes a delta with position present and the
    // `animation: None` facet preserving the previous exact `Unavailable`.
    admit_move(
        &mut host,
        1,
        0,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let report = step_stepped(&mut host);
    assert_eq!(report.tick, tick(1));
    assert_eq!(authoritative_position(&host), (HERO_SPEED_PER_TICK_RAW, 0));
    let save_before_delta = host.export_save().unwrap();
    let frame = host.publish_frame(&empty).unwrap();
    assert_eq!(frame.snapshot().seq, 2);
    assert_eq!(
        frame.header().base,
        Some(frame.snapshot().with_seq_for_test(1))
    );
    assert_eq!(api::validate_header_shape(frame.header(), false), Ok(()));
    let api::FrameBody::Delta(delta) = frame.body() else {
        panic!("expected delta");
    };
    assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
    assert_eq!(delta.spawns.len(), 0);
    assert_eq!(delta.retired.len(), 0);
    assert_eq!(delta.updates.len(), 1);
    assert_eq!(delta.updates[0].id, hero_presentation_id);
    assert_eq!(
        delta.updates[0].position,
        Some(api::Position::from_raw(HERO_SPEED_PER_TICK_RAW, 0))
    );
    assert_eq!(delta.updates[0].facing, None);
    assert_eq!(delta.updates[0].animation, None);
    assert_eq!(delta.updates[0].appearance, None);
    assert!(
        delta
            .ui
            .as_ref()
            .is_some_and(|ui| matches!(ui.screen, api::UiScreen::LevelUp(_)))
    );
    assert_same_save(&host.export_save().unwrap(), &save_before_delta);
    assert_eq!(host.publisher().history_len(), 2);

    // Supplying genuine validated semantic clip facts transitions the same live
    // presentation slot to explicit `Known` without mutating authoritative state.
    let frame = host.publish_frame(&valid).unwrap();
    assert_eq!(frame.snapshot().seq, 3);
    assert_eq!(
        frame.header().base,
        Some(frame.snapshot().with_seq_for_test(2))
    );
    let api::FrameBody::Delta(delta) = frame.body() else {
        panic!("expected animation update delta");
    };
    assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
    assert_eq!(delta.spawns.len(), 0);
    assert_eq!(delta.retired.len(), 0);
    assert_eq!(delta.updates.len(), 1);
    assert_eq!(delta.updates[0].id, hero_presentation_id);
    assert_eq!(delta.updates[0].position, None);
    assert_eq!(delta.updates[0].facing, None);
    assert_eq!(
        delta.updates[0].animation,
        Some(api::ClientAnimation::Known(idle))
    );
    assert_eq!(delta.updates[0].appearance, None);
    assert_eq!(delta.ui, None);
    assert_same_save(&host.export_save().unwrap(), &save_before_delta);
    assert_eq!(host.publisher().history_len(), 3);

    // Removing facts again is a real typed `Known -> Unavailable` update, never
    // an omitted/`None` facet or an inferred Idle pose.
    let frame = host.publish_frame(&empty).unwrap();
    assert_eq!(frame.snapshot().seq, 4);
    assert_eq!(
        frame.header().base,
        Some(frame.snapshot().with_seq_for_test(3))
    );
    let api::FrameBody::Delta(delta) = frame.body() else {
        panic!("expected unavailable transition delta");
    };
    assert_eq!(api::validate_delta_shape(frame.header(), delta), Ok(()));
    assert_eq!(delta.updates.len(), 1);
    assert_eq!(delta.updates[0].id, hero_presentation_id);
    assert_eq!(delta.updates[0].position, None);
    assert_eq!(delta.updates[0].facing, None);
    assert_eq!(delta.updates[0].animation, Some(unavailable));
    assert_eq!(delta.updates[0].appearance, None);
    assert_eq!(delta.ui, None);
    assert_same_save(&host.export_save().unwrap(), &save_before_delta);
    assert_eq!(host.publisher().history_len(), 4);
    assert_eq!(host.latest_frame().unwrap().snapshot().seq, 4);
}

trait SnapshotTestExt {
    fn with_seq_for_test(self, seq: u64) -> api::SnapshotId;
}

impl SnapshotTestExt for api::SnapshotId {
    fn with_seq_for_test(self, seq: u64) -> api::SnapshotId {
        api::SnapshotId::new(self.session, self.generation, seq)
    }
}

#[test]
fn keyboard_movement_east_and_continuous_noncardinal_facing_are_exact() {
    assert_eq!(HERO_SPEED_PER_TICK_RAW, 327_680);
    let mut host = host(0);
    admit_move(
        &mut host,
        1,
        0,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let report = step_stepped(&mut host);
    assert_eq!(report.tick, tick(1));
    assert_eq!(authoritative_position(&host), (327_680, 0));
    let inspection = host.inspect().unwrap();
    assert_eq!(
        inspection.hero.position,
        api::Position::from_raw(327_680, 0)
    );
    assert_eq!(inspection.hero.facing, api::Facing::EAST);
    assert_eq!(inspection.hero.facing.x().raw(), 65_536);
    assert_eq!(inspection.hero.facing.y().raw(), 0);

    admit_pick(&mut host, 2, 0);
    assert!(matches!(host.view().state(), sim::PlayState::Playing));

    // Full-deflection keyboard vector normalized by the authoritative model to
    // a non-cardinal continuous unit vector; the host forwards raw components
    // without re-normalizing or snapping to an 8-way sprite cardinal.
    admit_move_next(
        &mut host,
        3,
        None,
        sim::ClientCommand::move_direction(65_536, 32_768).unwrap(),
    );
    let _ = step_stepped(&mut host);
    assert_eq!(host.view().tick(), tick(2));
    let (facing_x, facing_y) = authoritative_facing(&host);
    assert!(facing_x > 0 && facing_y > 0);
    assert!(facing_x > facing_y);
    assert_ne!(facing_x, facing_y);
    let inspection = host.inspect().unwrap();
    assert_eq!(inspection.hero.facing.x().raw(), facing_x);
    assert_eq!(inspection.hero.facing.y().raw(), facing_y);
    assert_eq!(
        inspection.hero.facing,
        api::Facing::from_fixed(
            api::FixedCoord::from_raw(facing_x),
            api::FixedCoord::from_raw(facing_y)
        )
        .unwrap()
    );
    for index in 0..8u8 {
        assert_ne!(
            inspection.hero.facing,
            api::Facing::from_cardinal(index).unwrap()
        );
    }

    // South/down direction keeps the authoritative positive raw y; no y-axis
    // inversion or renderer-space reinterpretation is applied.
    admit_move_next(
        &mut host,
        4,
        None,
        sim::ClientCommand::move_direction(0, 65_536).unwrap(),
    );
    let _ = step_stepped(&mut host);
    assert_eq!(authoritative_facing(&host), (0, 65_536));
    let inspection = host.inspect().unwrap();
    assert_eq!(inspection.hero.facing.x().raw(), 0);
    assert_eq!(inspection.hero.facing.y().raw(), 65_536);
    let (position_x, position_y) = authoritative_position(&host);
    assert_eq!(
        inspection.hero.position,
        api::Position::from_raw(position_x, position_y)
    );
    assert!(position_y > 0);
}

#[test]
fn advance_host_frame_uses_integer_ticks_and_never_feeds_interpolation_back() {
    let mut host = host(0);
    admit_move(
        &mut host,
        1,
        0,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let mut accumulator = sim::HostFrameAccumulator::new();
    let outcome = host
        .advance_host_frame(&mut accumulator, 1.0 / 30.0)
        .unwrap();
    assert_eq!(outcome.planned_ticks, 1);
    assert_eq!(outcome.ticks_executed, 1);
    assert_eq!(outcome.tick, tick(1));
    assert!(matches!(outcome.state, sim::PlayState::LevelUp(_)));

    let meta = host.frame_meta().unwrap();
    assert_eq!(meta.tick, client_tick(1));
    assert_eq!(meta.tick_duration, api::CANONICAL_TICK_DURATION);
    assert_eq!(meta.tick_duration.numerator, 1);
    assert_eq!(meta.tick_duration.denominator, 30);

    let facts = hero_facts(&host);
    let frame = host.publish_frame(&facts).unwrap();
    assert!(frame.is_keyframe());
    assert_eq!(frame.header().tick, client_tick(1));
    assert_eq!(frame.header().tick_duration, api::CANONICAL_TICK_DURATION);
    let api::FrameBody::Keyframe(keyframe) = frame.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(
        keyframe.entities[0].position,
        api::Position::from_raw(HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(authoritative_position(&host), (HERO_SPEED_PER_TICK_RAW, 0));

    // Repeated presentation of an unchanged stopped frame cannot mutate the
    // authoritative UI revision or position.
    let ui_revision = host.view().ui_revision().get();
    let _ = host.publish_frame(&facts).unwrap();
    assert_eq!(host.view().ui_revision().get(), ui_revision);
    assert_eq!(authoritative_position(&host), (HERO_SPEED_PER_TICK_RAW, 0));
}

#[test]
fn request_keyframe_resets_presentation_only_and_is_reproducible() {
    fn scripted_host() -> (
        NormalController,
        NormalAnimationFacts,
        Vec<Arc<api::PublishedFrame>>,
    ) {
        let mut host = host(0);
        let facts = hero_facts(&host);
        let mut frames = Vec::new();
        frames.push(host.publish_frame(&facts).unwrap());
        admit_move(
            &mut host,
            1,
            0,
            None,
            sim::ClientCommand::move_direction(65_536, 0).unwrap(),
        );
        let report = step_stepped(&mut host);
        assert_eq!(report.tick, tick(1));
        frames.push(host.publish_frame(&facts).unwrap());
        (host, facts, frames)
    }

    let (mut host_a, facts_a, frames_a) = scripted_host();
    let (mut host_b, facts_b, _frames_b) = scripted_host();
    assert_eq!(frames_a.len(), 2);
    let mut cursor = api::FrameCursor::new();
    for frame in &frames_a {
        cursor.apply(frame.clone()).unwrap();
    }
    assert_eq!(host_a.view().tick(), tick(1));
    assert_eq!(
        authoritative_position(&host_a),
        (HERO_SPEED_PER_TICK_RAW, 0)
    );
    let save_before_a = host_a.export_save().unwrap();
    let save_before_b = host_b.export_save().unwrap();
    assert_same_save(&save_before_a, &save_before_b);
    let rng_before = host_a.view().rng_snapshots();
    let pending_before = host_a.view().pending_command_count();
    let health_before = host_a.view().hero().health;
    let ui_before = host_a.view().ui_revision();
    let tick_before = host_a.view().tick();

    assert!(!host_a.keyframe_requested());
    assert_eq!(host_a.presentation_epoch(), 0);
    host_a.request_keyframe();
    host_b.request_keyframe();
    assert!(host_a.keyframe_requested());
    assert_eq!(host_a.presentation_epoch(), 1);
    assert_eq!(host_a.view().tick(), tick_before);
    assert_eq!(host_a.view().ui_revision(), ui_before);
    assert_eq!(host_a.view().rng_snapshots(), rng_before);
    assert_eq!(host_a.view().pending_command_count(), pending_before);
    assert_eq!(host_a.view().hero().health, health_before);
    assert_same_save(&host_a.export_save().unwrap(), &save_before_a);

    let frame_a = host_a.publish_frame(&facts_a).unwrap();
    let frame_b = host_b.publish_frame(&facts_b).unwrap();
    assert!(frame_a.is_keyframe());
    assert_eq!(frame_a.header().base, None);
    assert_eq!(frame_a.snapshot().seq, 3);
    assert_eq!(frame_a.header().tick, tick_before.into_client());
    assert_eq!(frame_a.snapshot(), frame_b.snapshot());
    assert_eq!(frame_a.header(), frame_b.header());
    assert_eq!(frame_a.digest(), frame_b.digest());
    assert_eq!(frame_a.body(), frame_b.body());
    assert!(!host_a.keyframe_requested());
    assert_eq!(host_a.presentation_epoch(), 1);
    // Same live presentation slot is preserved by resync (not retired/reused).
    let api::FrameBody::Keyframe(keyframe_a) = frame_a.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(keyframe_a.entities.len(), 1);
    assert_eq!(
        keyframe_a.entities[0].id,
        api::PresentationEntityId::new(0, client_generation(0))
    );
    assert_eq!(keyframe_a.ui.revision, ui_before.get());
    // Authoritative controller state is identical before/after the hint and frame.
    assert_same_save(&host_a.export_save().unwrap(), &save_before_a);
    assert_eq!(host_a.view().rng_snapshots(), rng_before);
    assert_eq!(host_a.view().pending_command_count(), pending_before);
    assert_eq!(host_a.view().hero().health, health_before);
    assert_eq!(host_a.view().tick(), tick_before);
    // Cursor accepts the resync keyframe and remains valid.
    let receipt = cursor.apply(frame_a).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot().unwrap().seq, 3);
}

trait TickTestExt {
    fn into_client(self) -> api::Tick;
}

impl TickTestExt for sim::Tick {
    fn into_client(self) -> api::Tick {
        api::Tick::new(self.get())
    }
}

fn direct_normal_save_script() -> sim::SaveState<sim::SimSavePayload> {
    let (base, opening) = manifests();
    let mut game =
        sim::Game::new_normal(NormalGameInit::fresh_start(0, session(42)), base, opening).unwrap();
    let make_envelope = |game: &sim::Game,
                         id: u64,
                         seq: u32,
                         expected: Option<u64>,
                         payload: sim::ClientCommand| {
        sim::CommandEnvelope::new(
            sim::CommandId::new(id).unwrap(),
            game.view().session_id(),
            game.view().generation_id(),
            game.view().next_tick().unwrap(),
            seq,
            expected,
            payload,
        )
        .unwrap()
    };
    let envelope = make_envelope(
        &game,
        1,
        0,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    game.apply_commands(vec![envelope]).unwrap();
    let _ = game.step_tick().unwrap();
    let revision = game.view().ui_revision().get();
    let seq = game.view().next_expected_seq().unwrap();
    let pick = make_envelope(
        &game,
        2,
        seq,
        Some(revision),
        sim::ClientCommand::PickCard { index: 1 },
    );
    game.apply_commands(vec![pick]).unwrap();
    game.apply_between_tick_commands().unwrap();
    let revision = game.view().ui_revision().get();
    let seq = game.view().next_expected_seq().unwrap();
    let movement = make_envelope(
        &game,
        3,
        seq,
        Some(revision),
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    game.apply_commands(vec![movement]).unwrap();
    game.export_save().unwrap()
}

#[test]
fn save_bundle_preserves_game_export_and_resumes_stream_from_checkpoint() {
    let mut source = host(0);
    let facts = hero_facts(&source);
    let mut frames = Vec::new();
    frames.push(source.publish_frame(&facts).unwrap());
    admit_move(
        &mut source,
        1,
        0,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let report = step_stepped(&mut source);
    assert_eq!(report.tick, tick(1));
    frames.push(source.publish_frame(&facts).unwrap());
    let between = admit_pick(&mut source, 2, 1);
    assert!(matches!(between.state, sim::PlayState::Playing));
    frames.push(source.publish_frame(&facts).unwrap());
    let expected_ui = Some(source.view().ui_revision().get());
    let seq = source.view().next_expected_seq().unwrap();
    admit_move(
        &mut source,
        3,
        seq,
        expected_ui,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    assert_eq!(source.view().pending_command_count(), 1);
    let save = source.export_save().unwrap();
    // Exact structural equality with the authoritative Game export (no tee
    // path, no extra host presentation fields, no rewritten headers).
    assert_same_save(&save, &direct_normal_save_script());
    assert_eq!(save.header().tick(), tick(1));
    assert_eq!(
        save.state()
            .normal
            .as_ref()
            .unwrap()
            .movement
            .position()
            .x
            .raw(),
        HERO_SPEED_PER_TICK_RAW
    );
    assert_eq!(frames.len(), 3);
    let mut old_cursor = api::FrameCursor::new();
    for frame in &frames {
        old_cursor.apply(frame.clone()).unwrap();
    }
    assert_eq!(old_cursor.snapshot().unwrap().seq, 3);

    // Export the resumable bundle: unchanged direct Game save paired with the
    // validated publication/projection checkpoint at sequence 3.
    let bundle = source.export_save_bundle().unwrap();
    assert_same_save(bundle.save(), &save);
    assert_eq!(bundle.presentation().publisher.snapshot.seq, 3);
    assert_eq!(
        bundle.presentation().publisher.snapshot.session,
        client_session(42)
    );
    assert_eq!(bundle.presentation().publisher.tick, client_tick(1));
    assert_eq!(
        bundle.presentation().publisher.ui.revision,
        save.ui_revision()
    );
    assert_eq!(bundle.presentation().publisher.used_slots, vec![0]);
    assert_eq!(bundle.presentation().publisher.max_used_slot, Some(0));
    assert_eq!(
        bundle.presentation().projection.next_slot,
        1,
        "one live slot was allocated in this generation"
    );
    assert_eq!(bundle.presentation().projection.live.len(), 1);
    assert_eq!(bundle.presentation().projection.presentation.len(), 1);
    assert_eq!(
        bundle.presentation().publisher.routine_next_keyframe_tick,
        Some(client_tick(300))
    );
    bundle.validate().unwrap();

    let (base, opening) = manifests();
    let mut resumed_cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_save_resuming_cursor(
        bundle.clone(),
        &mut resumed_cursor,
        base,
        opening,
    )
    .unwrap();
    assert_eq!(resumed_cursor.active_session(), Some(client_session(42)));
    assert_eq!(
        resumed_cursor.fence_snapshot().unwrap().seq,
        3,
        "resumed boundary is the saved publication, not sequence 1"
    );
    assert!(resumed_cursor.needs_keyframe());
    assert!(resumed_cursor.snapshot().is_none());
    // A pre-save frame is refused against the resumed boundary.
    let stale_pre_save = resumed_cursor.apply(frames[0].clone()).unwrap_err();
    assert!(matches!(
        stale_pre_save,
        api::CursorError::StaleFrame { .. }
    ));
    assert!(resumed_cursor.needs_keyframe());
    assert!(resumed_cursor.snapshot().is_none());

    // Restored publication stream: producer history empty but sequence/tick/UI
    // and slot ledger preserved; the next publication must be a fresh keyframe
    // at saved sequence + 1, never a generic sequence-1 publisher.
    assert_eq!(loaded.publisher().history_len(), 0);
    assert!(loaded.publisher().requires_keyframe());
    assert_eq!(loaded.publisher().next_sequence().unwrap(), 4);
    assert!(loaded.latest_frame().is_none());
    assert_eq!(loaded.frame_meta().unwrap().session, client_session(42));
    assert_eq!(
        loaded.frame_meta().unwrap().generation,
        client_generation(0)
    );
    assert_eq!(loaded.frame_meta().unwrap().tick, client_tick(1));
    let inspection = loaded.inspect().unwrap();
    assert_eq!(
        inspection.hero.position,
        api::Position::from_raw(HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(inspection.ui.revision, save.ui_revision());
    assert_eq!(
        inspection.hero.animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
    // The loaded controller's own export is exactly the saved value.
    assert_same_save(&loaded.export_save().unwrap(), &save);
    assert_eq!(loaded.view().pending_command_count(), 1);

    let loaded_facts = hero_facts(&loaded);
    let loaded_keyframe = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(loaded_keyframe.is_keyframe());
    assert_eq!(loaded_keyframe.header().base, None);
    assert_eq!(
        loaded_keyframe.snapshot(),
        api::SnapshotId::new(client_session(42), client_generation(0), 4)
    );
    assert_eq!(loaded_keyframe.header().tick, client_tick(1));
    let api::FrameBody::Keyframe(loaded_kf) = loaded_keyframe.body() else {
        panic!("expected fresh keyframe");
    };
    assert_eq!(loaded_kf.entities.len(), 1);
    assert_eq!(
        loaded_kf.entities[0].id,
        api::PresentationEntityId::new(0, client_generation(0)),
        "live slot identity is preserved across resume"
    );
    assert_eq!(
        loaded_kf.entities[0].position,
        api::Position::from_raw(HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(loaded_kf.ui.revision, save.ui_revision());
    let receipt = resumed_cursor.apply(loaded_keyframe).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert!(!resumed_cursor.needs_keyframe());
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 4);

    // The saved pending movement executes exactly once after load.
    let draws_before = loaded.view().gameplay_draws();
    let report = step_stepped(&mut loaded);
    assert_eq!(report.tick, tick(2));
    assert_eq!(
        authoritative_position(&loaded),
        (2 * HERO_SPEED_PER_TICK_RAW, 0)
    );
    assert_eq!(loaded.view().tick(), tick(2));
    assert_eq!(loaded.view().gameplay_draws(), draws_before);
    assert_eq!(loaded.view().pending_command_count(), 0);
    let delta = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(!delta.is_keyframe());
    assert_eq!(delta.header().base.unwrap().seq, 4);
    assert_eq!(delta.snapshot().seq, 5);
    let api::FrameBody::Delta(loaded_delta) = delta.body() else {
        panic!("expected delta after loaded movement");
    };
    assert_eq!(loaded_delta.spawns.len(), 0);
    assert_eq!(loaded_delta.updates.len(), 1);
    assert_eq!(loaded_delta.updates[0].id.slot, 0);
    assert_eq!(
        loaded_delta.updates[0].position,
        Some(api::Position::from_raw(2 * HERO_SPEED_PER_TICK_RAW, 0))
    );
    let receipt = resumed_cursor.apply(delta).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 5);
}

#[test]
fn generation_transition_uses_fresh_presentation_slots_without_id_reuse() {
    fn tick_one_playing_host(generation: u32) -> NormalController {
        let mut host = host_with_generation(0, generation);
        let report = step_stepped(&mut host);
        assert_eq!(report.tick, tick(1));
        assert!(matches!(report.post_state, sim::PlayState::LevelUp(_)));
        let between = admit_pick(&mut host, 1, 0);
        assert!(matches!(between.state, sim::PlayState::Playing));
        host
    }

    let mut old_host = host_with_generation(0, 7);
    let old_facts = hero_facts(&old_host);
    let first = old_host.publish_frame(&old_facts).unwrap();
    let report = step_stepped(&mut old_host);
    assert_eq!(report.tick, tick(1));
    let between = admit_pick(&mut old_host, 1, 0);
    assert!(matches!(between.state, sim::PlayState::Playing));
    let old_frame = old_host.publish_frame(&old_facts).unwrap();
    assert!(!old_frame.is_keyframe());
    let mut cursor = api::FrameCursor::new();
    cursor.apply(first).unwrap();
    cursor.apply(old_frame).unwrap();
    let old_entity_id = cursor.entities().next().unwrap().id;
    assert_eq!(old_entity_id.generation, client_generation(7));
    assert_eq!(old_entity_id.slot, 0);
    let old_ui = cursor.ui().unwrap().clone();
    assert_eq!(old_ui.revision, old_host.view().ui_revision().get());

    // Fresh controller in a strictly newer authoritative generation at the same
    // session/tick/UI screen: the first publication is sequence 1 of generation 8.
    let mut new_host = tick_one_playing_host(8);
    let new_facts = hero_facts(&new_host);
    let new_frame = new_host.publish_frame(&new_facts).unwrap();
    assert!(new_frame.is_keyframe());
    assert_eq!(
        new_frame.snapshot(),
        api::SnapshotId::new(client_session(42), client_generation(8), 1)
    );
    let api::FrameBody::Keyframe(keyframe) = new_frame.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(keyframe.entities.len(), 1);
    let new_entity_id = keyframe.entities[0].id;
    assert_eq!(new_entity_id.generation, client_generation(8));
    assert_eq!(new_entity_id.slot, 0);
    assert_ne!(new_entity_id, old_entity_id);
    assert_eq!(keyframe.ui.revision, old_ui.revision);
    assert_eq!(keyframe.ui.screen, old_ui.screen);
    let receipt = cursor.apply(new_frame).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(
        cursor.snapshot(),
        Some(api::SnapshotId::new(
            client_session(42),
            client_generation(8),
            1
        ))
    );
    let current_id = cursor.entities().next().unwrap().id;
    assert_eq!(current_id, new_entity_id);
    assert_ne!(current_id, old_entity_id);
}

#[test]
fn forged_delta_and_keyframe_are_rejected_without_authoritative_or_cursor_mutation() {
    let mut host = host(0);
    let facts = hero_facts(&host);
    let mut cursor = api::FrameCursor::new();
    let first = host.publish_frame(&facts).unwrap();
    cursor.apply(first.clone()).unwrap();
    admit_move(
        &mut host,
        1,
        0,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let _ = step_stepped(&mut host);
    let second = host.publish_frame(&facts).unwrap();
    assert!(!second.is_keyframe());
    assert_eq!(second.snapshot().seq, 2);
    let receipt = cursor.apply(second.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    let accepted_snapshot = cursor.snapshot().unwrap();
    let accepted_position = cursor.entities().next().unwrap().position;
    let accepted_ui = cursor.ui().unwrap().clone();
    let save_before = host.export_save().unwrap();
    let ui_before = host.view().ui_revision();

    // Forged delta with non-adjacent/accepted base: rejected before any cursor
    // or authoritative state mutation.
    let api::FrameBody::Delta(original_delta) = second.body().clone() else {
        panic!("expected delta");
    };
    let mut forged_header = *second.header();
    forged_header.snapshot.seq = 4;
    forged_header.base = Some(api::SnapshotId::new(
        client_session(42),
        client_generation(0),
        3,
    ));
    let forged_delta = api::Frame {
        header: forged_header,
        body: api::FrameBody::Delta(original_delta),
    }
    .seal();
    let error = cursor.apply(forged_delta).unwrap_err();
    assert!(matches!(
        error,
        api::CursorError::Protocol(api::ProtocolError::BaseNotAccepted { .. })
    ));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(accepted_snapshot));
    assert_eq!(
        cursor.entities().next().unwrap().position,
        accepted_position
    );
    assert_eq!(cursor.ui().unwrap(), &accepted_ui);
    assert_eq!(host.view().ui_revision(), ui_before);
    assert_same_save(&host.export_save().unwrap(), &save_before);

    // Forged keyframe carrying a base is rejected; partial resync cannot apply.
    let api::FrameBody::Keyframe(original_keyframe) = first.body().clone() else {
        panic!("expected keyframe");
    };
    let forged_keyframe = api::Frame {
        header: api::FrameHeader {
            schema: api::FRAME_SCHEMA_VERSION,
            snapshot: api::SnapshotId::new(client_session(42), client_generation(0), 5),
            base: Some(api::SnapshotId::new(
                client_session(42),
                client_generation(0),
                4,
            )),
            tick: client_tick(1),
            tick_duration: api::CANONICAL_TICK_DURATION,
        },
        body: api::FrameBody::Keyframe(original_keyframe),
    }
    .seal();
    let error = cursor.apply(forged_keyframe).unwrap_err();
    assert!(matches!(
        error,
        api::CursorError::Protocol(api::ProtocolError::KeyframeWithBase { .. })
    ));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(accepted_snapshot));
    assert_same_save(&host.export_save().unwrap(), &save_before);

    // A genuine resync keyframe from the host clears the latch and advances the
    // sequence in the same generation without touching authoritative state.
    host.request_keyframe();
    let resync = host.publish_frame(&facts).unwrap();
    assert!(resync.is_keyframe());
    assert_eq!(resync.header().base, None);
    assert_eq!(resync.snapshot().seq, 3);
    assert_eq!(resync.header().tick, client_tick(1));
    let receipt = cursor.apply(resync).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot().unwrap().seq, 3);
    assert_eq!(host.view().ui_revision(), ui_before);
    assert_same_save(&host.export_save().unwrap(), &save_before);
}

#[test]
fn wrong_mode_and_unavailable_inputs_are_denied_typed() {
    let (base, opening) = manifests();
    let mut synthetic = sim::Game::new(GameInit::synthetic(0x1234_5678, session(7))).unwrap();
    assert_eq!(synthetic.view().mode(), GameModeKind::Synthetic);

    let error = NormalController::from_game(synthetic.clone()).unwrap_err();
    assert_eq!(
        error,
        NormalHostError::WrongMode {
            found: GameModeKind::Synthetic
        }
    );
    let empty = NormalAnimationFacts::new();
    assert_eq!(
        NormalProjectionView::try_new(synthetic.view(), &empty).unwrap_err(),
        NormalProjectionError::WrongMode {
            found: GameModeKind::Synthetic
        }
    );
    assert_eq!(
        inspect_view(&synthetic.view()).unwrap_err(),
        NormalProjectionError::WrongMode {
            found: GameModeKind::Synthetic
        }
    );
    let synthetic_save = synthetic.export_save().unwrap();
    let synthetic_before = synthetic_save.clone();
    // Pair the synthetic save with a valid Normal presentation checkpoint for
    // the same session/generation/tick/UI header so the loader reaches the
    // authoritative Normal payload check instead of a header mismatch.
    let mut normal_same_session =
        NormalController::new(NormalGameInit::fresh_start(0, session(7)), base, opening).unwrap();
    let normal_facts = hero_facts(&normal_same_session);
    normal_same_session.publish_frame(&normal_facts).unwrap();
    let synthetic_bundle = NormalSaveBundle::new(
        synthetic_save,
        normal_same_session
            .export_presentation_checkpoint()
            .unwrap(),
    )
    .unwrap();
    let error = NormalController::load_normal_save(synthetic_bundle, base, opening).unwrap_err();
    assert_eq!(
        error,
        NormalHostError::Save(Box::new(sim::SaveError::InvalidPayload {
            reason: "normal save loader requires a normal save payload"
        }))
    );
    // Rejected load did not mutate the synthetic controller.
    assert_same_save(&synthetic.export_save().unwrap(), &synthetic_before);
    assert_eq!(synthetic.view().mode(), GameModeKind::Synthetic);

    // `from_game` is explicit fresh-stream adoption only; a progressed
    // controller (tick 1 / UI revision 2 after the opening offer) is refused
    // rather than silently resetting its publication stream to sequence 1.
    let mut progressed =
        sim::Game::new_normal(NormalGameInit::fresh_start(0, session(42)), base, opening).unwrap();
    let report = match progressed.step_tick().unwrap() {
        sim::TickOutcome::Stepped(report) => report,
        sim::TickOutcome::NoAdvance(_) => panic!("fresh Normal controller must advance"),
    };
    assert_eq!(report.tick, tick(1));
    assert_eq!(progressed.view().ui_revision().get(), 2);
    let error = NormalController::from_game(progressed).unwrap_err();
    assert_eq!(
        error,
        NormalHostError::NotFreshController {
            tick: 1,
            ui_revision: 2
        }
    );

    // Swapped/unverified manifest pair fails construction typed, not silently.
    let error =
        NormalController::new(NormalGameInit::fresh_start(1, session(42)), base, base).unwrap_err();
    assert!(matches!(
        error,
        NormalHostError::Init(ref inner) if matches!(inner.as_ref(), sim::GameInitError::Content(_))
    ));
    let error = NormalController::new(
        NormalGameInit::fresh_start(1, session(42)),
        opening,
        opening,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        NormalHostError::Init(ref inner) if matches!(inner.as_ref(), sim::GameInitError::Content(_))
    ));

    // Movement command wrongly addressed to a synthetic controller still
    // rejects through the same controller admission (never Normal-converted).
    let seq = synthetic.view().next_expected_seq().unwrap();
    let envelope = sim::CommandEnvelope::new(
        sim::CommandId::new(1).unwrap(),
        synthetic.view().session_id(),
        synthetic.view().generation_id(),
        synthetic.view().next_tick().unwrap(),
        seq,
        None,
        sim::ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let rejection = synthetic.apply_commands(vec![envelope]).unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        sim::command::CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "synthetic"
        }
    ));
}

#[test]
fn paused_and_dead_normal_controllers_accept_no_advance_and_still_publish() {
    // Paused host: direct step and host frame are accepted NoAdvance.
    let mut paused_host = host(0);
    let facts = hero_facts(&paused_host);
    let first = paused_host.publish_frame(&facts).unwrap();
    assert!(first.is_keyframe());
    let revision_playing = paused_host.view().ui_revision();
    let pause = paused_host.pause().unwrap();
    assert_eq!(pause.tick, tick(0));
    assert!(pause.ui_revision.get() > revision_playing.get());
    let save_paused = paused_host.export_save().unwrap();
    let no_advance = match paused_host.step_tick().unwrap() {
        sim::TickOutcome::NoAdvance(no_advance) => no_advance,
        sim::TickOutcome::Stepped(_) => panic!("paused host must not advance"),
    };
    assert_eq!(no_advance.tick, tick(0));
    assert!(matches!(no_advance.state, sim::PlayState::Paused));
    assert_eq!(no_advance.ui_revision, pause.ui_revision);
    let mut accumulator = sim::HostFrameAccumulator::new();
    let outcome = paused_host
        .advance_host_frame(&mut accumulator, 0.2)
        .unwrap();
    assert_eq!(outcome.planned_ticks, 0);
    assert_eq!(outcome.ticks_executed, 0);
    assert_eq!(outcome.tick, tick(0));
    assert!(matches!(outcome.state, sim::PlayState::Paused));
    assert_eq!(paused_host.view().ui_revision(), pause.ui_revision);
    assert_same_save(&paused_host.export_save().unwrap(), &save_paused);

    let paused_frame = paused_host.publish_frame(&facts).unwrap();
    assert!(!paused_frame.is_keyframe());
    let api::FrameBody::Delta(delta) = paused_frame.body() else {
        panic!("expected delta for pause screen change");
    };
    let paused_ui = delta.ui.as_ref().unwrap();
    assert_eq!(paused_ui.screen, api::UiScreen::Pause);
    assert_eq!(paused_ui.revision, pause.ui_revision.get());
    // A repeated no-advance publication is an empty delta at the same tick.
    let idle_frame = paused_host.publish_frame(&facts).unwrap();
    let api::FrameBody::Delta(idle_delta) = idle_frame.body() else {
        panic!("expected empty delta");
    };
    assert!(idle_delta.is_empty());
    assert_eq!(idle_frame.header().tick, client_tick(0));
    assert_same_save(&paused_host.export_save().unwrap(), &save_paused);

    // Dead Normal hero: constructed through the validated save path; ticks are
    // accepted NoAdvance and the HUD reflects the real zero life.
    let (base, opening) = manifests();
    let dead_game =
        sim::Game::new_normal(NormalGameInit::fresh_start(0, session(42)), base, opening).unwrap();
    let (header, mut payload) = dead_game.export_save().unwrap().into_parts();
    let mut dead_health = sim::Health::full(80).unwrap();
    dead_health.apply_damage(80);
    assert_eq!(dead_health.current(), 0);
    payload.hero.health = dead_health;
    let dead_save = sim::SaveState::new(header, payload);
    // The dead state is constructed through the validated save path; the host
    // adopts it explicitly as a fresh presentation stream (`from_game`), not
    // through the resumable-save loader.
    let dead_game = sim::Game::load_normal_save(dead_save, base, opening).unwrap();
    let mut dead_host = NormalController::from_game(dead_game).unwrap();
    let inspection = dead_host.inspect().unwrap();
    let api::UiScreen::Hud(hud) = inspection.ui.screen else {
        panic!("dead Normal hero still reports HUD");
    };
    assert_eq!(hud.life, 0);
    assert_eq!(hud.max_life, 80);
    let dead_save_before = dead_host.export_save().unwrap();
    let dead_no_advance = match dead_host.step_tick().unwrap() {
        sim::TickOutcome::NoAdvance(no_advance) => no_advance,
        sim::TickOutcome::Stepped(_) => panic!("dead Normal hero must not advance"),
    };
    assert_eq!(dead_no_advance.tick, tick(0));
    assert!(matches!(dead_no_advance.state, sim::PlayState::Playing));
    let mut dead_accumulator = sim::HostFrameAccumulator::new();
    let dead_outcome = dead_host
        .advance_host_frame(&mut dead_accumulator, 0.2)
        .unwrap();
    assert_eq!(dead_outcome.ticks_executed, 0);
    assert_eq!(dead_outcome.tick, tick(0));
    assert_same_save(&dead_host.export_save().unwrap(), &dead_save_before);

    let dead_facts = hero_facts(&dead_host);
    let dead_frame = dead_host.publish_frame(&dead_facts).unwrap();
    assert!(dead_frame.is_keyframe());
    let api::FrameBody::Keyframe(dead_kf) = dead_frame.body() else {
        panic!("expected keyframe");
    };
    let api::UiScreen::Hud(dead_hud) = &dead_kf.ui.screen else {
        panic!("expected HUD screen");
    };
    assert_eq!(dead_hud.life, 0);
}

fn level_up_bundle(seed: u32) -> (NormalController, NormalAnimationFacts, NormalSaveBundle) {
    let mut host = host(seed);
    let facts = hero_facts(&host);
    let report = step_stepped(&mut host);
    assert_eq!(report.tick, tick(1));
    assert!(matches!(report.post_state, sim::PlayState::LevelUp(_)));
    let frame = host.publish_frame(&facts).unwrap();
    assert!(frame.is_keyframe());
    assert_eq!(frame.snapshot().seq, 1);
    let bundle = host.export_save_bundle().unwrap();
    (host, facts, bundle)
}

#[test]
fn resumed_stream_rejects_stale_post_save_delta_and_keeps_loaded_ui() {
    // Reproduce the lifecycle race: save at LevelUp seq1, let the original
    // stream pick a card and publish seq2 (HUD UI rev3) based on seq1, then
    // resume from the saved bundle. The stale post-save delta must never be
    // applied to the loaded stream or show HUD rev3 before the loaded stream
    // legitimately advances there.
    let mut old_host = host(0);
    let facts = hero_facts(&old_host);
    let report = step_stepped(&mut old_host);
    assert_eq!(report.tick, tick(1));
    assert!(matches!(report.post_state, sim::PlayState::LevelUp(_)));
    let level_ui_revision = old_host.view().ui_revision().get();
    assert_eq!(level_ui_revision, 2);
    let level_frame = old_host.publish_frame(&facts).unwrap();
    assert!(level_frame.is_keyframe());
    assert_eq!(
        level_frame.snapshot(),
        api::SnapshotId::new(client_session(42), client_generation(0), 1)
    );
    assert_eq!(level_frame.header().tick, client_tick(1));
    let api::FrameBody::Keyframe(level_kf) = level_frame.body() else {
        panic!("expected LevelUp keyframe");
    };
    assert_eq!(level_kf.ui.revision, 2);
    assert!(matches!(level_kf.ui.screen, api::UiScreen::LevelUp(_)));

    let bundle = old_host.export_save_bundle().unwrap();
    let saved_save = old_host.export_save().unwrap();
    assert_same_save(bundle.save(), &saved_save);
    assert_eq!(bundle.presentation().publisher.snapshot.seq, 1);
    assert_eq!(
        bundle.presentation().publisher.snapshot.session,
        client_session(42)
    );
    assert_eq!(
        bundle.presentation().publisher.snapshot.generation,
        client_generation(0)
    );
    assert_eq!(bundle.presentation().publisher.tick, client_tick(1));
    assert_eq!(bundle.presentation().publisher.ui.revision, 2);
    assert_eq!(bundle.presentation().publisher.used_slots, vec![0]);
    assert_eq!(bundle.presentation().publisher.max_used_slot, Some(0));
    assert_eq!(bundle.presentation().projection.next_slot, 1);
    assert_eq!(bundle.presentation().projection.live.len(), 1);
    assert_eq!(bundle.presentation().projection.presentation.len(), 1);
    bundle.validate().unwrap();

    // Original stream continues after the save: pick a card -> HUD UI rev3 at
    // the same tick, publish seq2 as a delta based on seq1.
    let between = admit_pick(&mut old_host, 2, 1);
    assert!(matches!(between.state, sim::PlayState::Playing));
    assert_eq!(old_host.view().tick(), tick(1));
    assert_eq!(old_host.view().ui_revision().get(), 3);
    let old_delta = old_host.publish_frame(&facts).unwrap();
    assert!(!old_delta.is_keyframe());
    assert_eq!(old_delta.snapshot().seq, 2);
    assert_eq!(old_delta.header().base.unwrap().seq, 1);
    let api::FrameBody::Delta(old_delta_body) = old_delta.body() else {
        panic!("expected post-save delta");
    };
    let old_ui = old_delta_body.ui.as_ref().unwrap();
    assert_eq!(old_ui.revision, 3);
    assert!(matches!(old_ui.screen, api::UiScreen::Hud(_)));

    // The old consumer legitimately consumed seq1 then the old delta seq2.
    let mut old_cursor = api::FrameCursor::new();
    old_cursor.apply(level_frame.clone()).unwrap();
    let receipt = old_cursor.apply(old_delta.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(old_cursor.snapshot().unwrap().seq, 2);
    assert_eq!(old_cursor.ui().unwrap().revision, 3);

    let (base, opening) = manifests();
    // Recover a new consumer cursor atomically with the restored host; cursor
    // mutation only happens after the authoritative save is loaded/validated.
    let mut resumed_cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_save_resuming_cursor(
        bundle.clone(),
        &mut resumed_cursor,
        base,
        opening,
    )
    .unwrap();
    assert_eq!(resumed_cursor.active_session(), Some(client_session(42)));
    assert_eq!(
        resumed_cursor.fence_snapshot().unwrap(),
        bundle.presentation().publisher.snapshot
    );
    assert!(resumed_cursor.needs_keyframe());
    assert!(resumed_cursor.snapshot().is_none());
    assert!(resumed_cursor.ui().is_none());

    // Stale post-save delta (seq2 base seq1) is rejected by the resumed cursor
    // and never applied; the HUD stays absent/rev2, not old rev3.
    let stale = resumed_cursor.apply(old_delta.clone()).unwrap_err();
    assert!(matches!(stale, api::CursorError::NeedsKeyframe));
    assert!(resumed_cursor.needs_keyframe());
    assert!(resumed_cursor.snapshot().is_none());
    assert!(resumed_cursor.ui().is_none());
    // The pre-save keyframe cannot be replayed against the resumed fence.
    let stale_keyframe = resumed_cursor.apply(level_frame.clone()).unwrap_err();
    assert!(matches!(
        stale_keyframe,
        api::CursorError::StaleFrame { .. }
    ));
    assert!(resumed_cursor.snapshot().is_none());

    // The atomically loaded host restored the stream at saved sequence + 1
    // and requires a complete fresh keyframe.
    assert_eq!(loaded.view().tick(), tick(1));
    assert_eq!(loaded.view().ui_revision().get(), 2);
    assert!(matches!(loaded.view().state(), sim::PlayState::LevelUp(_)));
    assert_eq!(loaded.publisher().history_len(), 0);
    assert!(loaded.publisher().requires_keyframe());
    assert_eq!(loaded.publisher().next_sequence().unwrap(), 2);
    assert_eq!(loaded.publisher().session(), client_session(42));
    assert_eq!(loaded.publisher().generation(), client_generation(0));
    assert!(loaded.latest_frame().is_none());
    let loaded_inspection = loaded.inspect().unwrap();
    assert_eq!(loaded_inspection.ui.revision, 2);
    assert!(matches!(
        loaded_inspection.ui.screen,
        api::UiScreen::LevelUp(_)
    ));

    let loaded_facts = hero_facts(&loaded);
    let resumed_keyframe = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(resumed_keyframe.is_keyframe());
    assert_eq!(resumed_keyframe.header().base, None);
    assert_eq!(
        resumed_keyframe.snapshot(),
        api::SnapshotId::new(client_session(42), client_generation(0), 2)
    );
    assert_eq!(resumed_keyframe.header().tick, client_tick(1));
    let api::FrameBody::Keyframe(resumed_kf) = resumed_keyframe.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(resumed_kf.entities.len(), 1);
    assert_eq!(
        resumed_kf.entities[0].id,
        api::PresentationEntityId::new(0, client_generation(0))
    );
    assert_eq!(resumed_kf.ui.revision, 2);
    assert!(matches!(resumed_kf.ui.screen, api::UiScreen::LevelUp(_)));
    assert_ne!(resumed_keyframe.digest(), old_delta.digest());

    let receipt = resumed_cursor.apply(resumed_keyframe.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert!(!resumed_cursor.needs_keyframe());
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 2);
    // Loaded consumer state is the loaded controller's rev2 LevelUp; it never
    // receives the old stream's rev3 HUD from the stale delta.
    assert_eq!(resumed_cursor.ui().unwrap().revision, 2);
    assert!(matches!(
        resumed_cursor.ui().unwrap().screen,
        api::UiScreen::LevelUp(_)
    ));
    assert_eq!(loaded.view().ui_revision().get(), 2);

    // The old delta at the same sequence is now a conflicting replay, still
    // denied without mutating cursor or loaded authoritative state.
    let save_before_conflict = loaded.export_save().unwrap();
    let conflict = resumed_cursor.apply(old_delta.clone()).unwrap_err();
    assert!(matches!(
        conflict,
        api::CursorError::ConflictingReplay { .. }
    ));
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 2);
    assert_eq!(resumed_cursor.ui().unwrap().revision, 2);
    assert!(matches!(
        resumed_cursor.ui().unwrap().screen,
        api::UiScreen::LevelUp(_)
    ));
    assert!(resumed_cursor.needs_keyframe());
    assert_same_save(&loaded.export_save().unwrap(), &save_before_conflict);
    assert_eq!(loaded.view().ui_revision().get(), 2);

    // Host resync keyframe (seq3) clears the latch; only the loaded
    // controller's own between-tick pick advances the loaded UI to rev3 HUD.
    loaded.request_keyframe();
    let recovery = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(recovery.is_keyframe());
    assert_eq!(recovery.snapshot().seq, 3);
    assert_eq!(recovery.header().tick, client_tick(1));
    let receipt = resumed_cursor.apply(recovery).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert!(!resumed_cursor.needs_keyframe());
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 3);
    assert_eq!(resumed_cursor.ui().unwrap().revision, 2);

    let between = admit_pick(&mut loaded, 3, 1);
    assert!(matches!(between.state, sim::PlayState::Playing));
    assert_eq!(loaded.view().tick(), tick(1));
    assert_eq!(loaded.view().ui_revision().get(), 3);
    let next = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(!next.is_keyframe());
    assert_eq!(next.header().base.unwrap().seq, 3);
    assert_eq!(next.snapshot().seq, 4);
    let receipt = resumed_cursor.apply(next).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 4);
    assert_eq!(
        resumed_cursor.ui().unwrap().revision,
        loaded.view().ui_revision().get()
    );
    assert!(matches!(
        resumed_cursor.ui().unwrap().screen,
        api::UiScreen::Hud(_)
    ));
    // Stale pre-load delta stays rejected forever after the sequence advances.
    let late = resumed_cursor.apply(old_delta).unwrap_err();
    assert!(matches!(late, api::CursorError::StaleFrame { .. }));
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 4);
    assert_eq!(resumed_cursor.ui().unwrap().revision, 3);
}

#[test]
fn save_bundle_requires_publication_and_rejects_incompatible_checkpoints() {
    let (base, opening) = manifests();
    // Brand-new host has no publication checkpoint: typed error, no invented
    // sequence-1 checkpoint and no reset of the authoritative stream.
    let fresh = host(0);
    assert_eq!(
        fresh.export_presentation_checkpoint().unwrap_err(),
        NormalHostError::PresentationNotPublished
    );
    assert_eq!(
        fresh.export_save_bundle().unwrap_err(),
        NormalHostError::PresentationNotPublished
    );
    let fresh_save = fresh.export_save().unwrap();
    assert_eq!(fresh_save.header().tick(), tick(0));
    assert_eq!(fresh_save.ui_revision(), 1);

    let (mut level_host, facts, level_bundle) = level_up_bundle(0);
    let level_save = level_bundle.save().clone();
    let level_pair = level_bundle.presentation().clone();
    let level_frame_ui = match level_host.latest_frame().unwrap().body() {
        api::FrameBody::Keyframe(keyframe) => keyframe.ui.clone(),
        _ => panic!("expected LevelUp keyframe"),
    };
    assert_eq!(level_pair.validate(), Ok(()));

    // Session mismatch: valid pair whose publisher/snapshot session differs.
    let mut wrong_session = level_pair.clone();
    wrong_session.publisher.session = client_session(43);
    wrong_session.publisher.snapshot.session = client_session(43);
    assert_eq!(wrong_session.validate(), Ok(()));
    assert_eq!(
        NormalSaveBundle::new(level_save.clone(), wrong_session).unwrap_err(),
        NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint session does not match save session"
        }
    );

    // Generation mismatch: real generation-8 presentation pair vs gen-0 save.
    let mut gen8_host = host_with_generation(0, 8);
    let gen8_facts = hero_facts(&gen8_host);
    let _ = gen8_host.publish_frame(&gen8_facts).unwrap();
    let gen8_pair = gen8_host.export_presentation_checkpoint().unwrap();
    assert_eq!(
        NormalSaveBundle::new(level_save.clone(), gen8_pair).unwrap_err(),
        NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint generation does not match save generation"
        }
    );

    // Tick mismatch: checkpoint tick 1 vs a genuine tick-0 save.
    assert_eq!(
        NormalSaveBundle::new(fresh_save.clone(), level_pair.clone()).unwrap_err(),
        NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint tick is after the saved game tick"
        }
    );

    // UI revision mismatch: post-pick HUD rev3 checkpoint vs LevelUp rev2 save.
    let between = admit_pick(&mut level_host, 2, 1);
    assert!(matches!(between.state, sim::PlayState::Playing));
    assert_eq!(level_host.view().ui_revision().get(), 3);
    let _ = level_host.publish_frame(&facts).unwrap();
    let post_pick_pair = level_host.export_presentation_checkpoint().unwrap();
    assert_eq!(post_pick_pair.publisher.ui.revision, 3);
    assert_eq!(
        NormalSaveBundle::new(level_save.clone(), post_pick_pair).unwrap_err(),
        NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint UI revision is newer than the saved game UI revision"
        }
    );

    // Paired validation failure: projection entity disagrees with publisher.
    let mut broken_entity_pair = level_pair.clone();
    broken_entity_pair.projection.presentation[0].position = api::Position::from_raw(7, 0);
    assert_eq!(
        NormalSaveBundle::new(level_save.clone(), broken_entity_pair).unwrap_err(),
        NormalHostError::Resume(Box::new(api::PresentationResumeError::Mismatch {
            reason: "projection presentation entities do not match publisher entities"
        }))
    );
    // Paired validation failure: high-water mark disagrees with tombstones.
    let mut broken_highwater_pair = level_pair.clone();
    broken_highwater_pair.projection.next_slot = 2;
    assert_eq!(
        NormalSaveBundle::new(level_save.clone(), broken_highwater_pair).unwrap_err(),
        NormalHostError::Resume(Box::new(api::PresentationResumeError::Mismatch {
            reason: "projection slot high-water mark does not match publisher tombstone ledger"
        }))
    );

    // Equal revision but different UI screen: header metadata alone passes, so
    // the loader must reject it against the restored authoritative view before
    // adopting a host or touching a consumer cursor.
    let pause_ui = api::UiSnapshot::new(2, api::UiScreen::Pause);
    let mut pause_pair = level_pair.clone();
    pause_pair.publisher.ui = pause_ui.clone();
    pause_pair.projection.last_ui = Some(pause_ui);
    assert_eq!(pause_pair.validate(), Ok(()));
    let pause_bundle = NormalSaveBundle::new(level_save.clone(), pause_pair).unwrap();
    pause_bundle.validate().unwrap();
    let mut untouched_cursor = api::FrameCursor::new();
    untouched_cursor.bind_session(client_session(42)).unwrap();
    let error = NormalController::load_normal_save_resuming_cursor(
        pause_bundle,
        &mut untouched_cursor,
        base,
        opening,
    )
    .unwrap_err();
    assert_eq!(
        error,
        NormalHostError::IncompatibleCheckpoint {
            reason: "authoritative UI screen changed without a newer revision relative to the presentation checkpoint"
        }
    );
    assert_eq!(untouched_cursor.active_session(), Some(client_session(42)));
    assert_eq!(untouched_cursor.fence_snapshot(), None);
    assert!(untouched_cursor.snapshot().is_none());
    assert!(untouched_cursor.needs_keyframe());

    // Same screen but an earlier revision than the authoritative view is also
    // rejected explicitly (the next keyframe would violate the UI contract).
    let mut earlier_screen = level_frame_ui.clone();
    earlier_screen.revision = 1;
    let mut earlier_pair = level_pair.clone();
    earlier_pair.publisher.ui = earlier_screen.clone();
    earlier_pair.projection.last_ui = Some(earlier_screen);
    assert_eq!(earlier_pair.validate(), Ok(()));
    let earlier_bundle = NormalSaveBundle::new(level_save.clone(), earlier_pair).unwrap();
    let mut untouched_cursor = api::FrameCursor::new();
    let error = NormalController::load_normal_save_resuming_cursor(
        earlier_bundle,
        &mut untouched_cursor,
        base,
        opening,
    )
    .unwrap_err();
    assert_eq!(
        error,
        NormalHostError::IncompatibleCheckpoint {
            reason: "authoritative UI revision changed without a screen change relative to the presentation checkpoint"
        }
    );
    assert_eq!(untouched_cursor.active_session(), None);
    assert!(untouched_cursor.snapshot().is_none());
    assert!(untouched_cursor.needs_keyframe());

    // Valid bundle loads normally and leaves authoritative save metadata intact.
    let loaded = NormalController::load_normal_save(level_bundle, base, opening).unwrap();
    assert_same_save(&loaded.export_save().unwrap(), &level_save);
}

#[test]
fn save_bundle_preserves_tombstones_and_highwater_without_slot_alias() {
    let mut host = host(0);
    let facts = hero_facts(&host);
    let first = host.publish_frame(&facts).unwrap();
    assert!(first.is_keyframe());
    assert_eq!(
        first.snapshot(),
        api::SnapshotId::new(client_session(42), client_generation(0), 1)
    );
    let save = host.export_save().unwrap();
    let base_pair = host.export_presentation_checkpoint().unwrap();
    assert_eq!(base_pair.publisher.used_slots, vec![0]);
    assert_eq!(base_pair.publisher.max_used_slot, Some(0));
    assert_eq!(base_pair.projection.next_slot, 1);
    assert_eq!(base_pair.projection.live.len(), 1);

    // Model a valid saved checkpoint whose ledger also contains a retired slot
    // 1 (as future actor retirement will produce): live hero stays slot 0,
    // high-water is 2, and tombstone 1 must never be resurrected or reallocated.
    let mut publisher = base_pair.publisher.clone();
    publisher.used_slots = vec![0, 1];
    publisher.max_used_slot = Some(1);
    let mut projection = base_pair.projection.clone();
    projection.next_slot = 2;
    let tombstone_pair = api::PresentationResumeCheckpoint::new(publisher, projection).unwrap();
    assert_eq!(tombstone_pair.publisher.used_slots, vec![0, 1]);
    assert_eq!(tombstone_pair.publisher.max_used_slot, Some(1));
    assert_eq!(tombstone_pair.projection.next_slot, 2);

    let saved_tombstone_snapshot = tombstone_pair.publisher.snapshot;
    let bundle = NormalSaveBundle::new(save.clone(), tombstone_pair).unwrap();
    let mut cursor = api::FrameCursor::new();
    let (base, opening) = manifests();
    let mut loaded =
        NormalController::load_normal_save_resuming_cursor(bundle, &mut cursor, base, opening)
            .unwrap();
    assert_eq!(cursor.fence_snapshot().unwrap(), saved_tombstone_snapshot);
    assert!(cursor.needs_keyframe());
    assert_eq!(loaded.publisher().next_sequence().unwrap(), 2);
    assert!(loaded.publisher().requires_keyframe());
    // Checkpoint exported before the first resumed keyframe preserves the full
    // saved ledger/high-water and snapshot boundary.
    let restored_pair = loaded.export_presentation_checkpoint().unwrap();
    assert_eq!(restored_pair.publisher.used_slots, vec![0, 1]);
    assert_eq!(restored_pair.publisher.max_used_slot, Some(1));
    assert_eq!(restored_pair.projection.next_slot, 2);
    assert_eq!(
        restored_pair.publisher.snapshot,
        base_pair.publisher.snapshot
    );
    assert_eq!(
        restored_pair.publisher.routine_next_keyframe_tick,
        Some(client_tick(300))
    );

    let loaded_facts = hero_facts(&loaded);
    let resumed_keyframe = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(resumed_keyframe.is_keyframe());
    assert_eq!(resumed_keyframe.snapshot().seq, 2);
    let api::FrameBody::Keyframe(resumed_kf) = resumed_keyframe.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(resumed_kf.entities.len(), 1);
    assert_eq!(
        resumed_kf.entities[0].id,
        api::PresentationEntityId::new(0, client_generation(0)),
        "live hero keeps its saved slot; tombstone is not resurrected"
    );
    let live_entity = resumed_kf.entities[0].clone();
    let resumed_ui = resumed_kf.ui.clone();
    let receipt = cursor.apply(resumed_keyframe).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.entity_count(), 1);

    // After the fresh keyframe the ledger/high-water are still preserved, so a
    // future new actor allocation would start at slot 2, never alias 0 or 1.
    let after_pair = loaded.export_presentation_checkpoint().unwrap();
    assert_eq!(after_pair.publisher.used_slots, vec![0, 1]);
    assert_eq!(after_pair.publisher.max_used_slot, Some(1));
    assert_eq!(after_pair.projection.next_slot, 2);
    assert_eq!(after_pair.publisher.snapshot.seq, 2);

    // A forged keyframe resurrecting retired slot 1 is rejected by the resumed
    // cursor and changes nothing.
    let mut resurrected = vec![live_entity.clone()];
    let mut ghost = live_entity;
    ghost.id = api::PresentationEntityId::new(1, client_generation(0));
    resurrected.push(ghost);
    let forged = api::Frame {
        header: api::FrameHeader {
            schema: api::FRAME_SCHEMA_VERSION,
            snapshot: api::SnapshotId::new(client_session(42), client_generation(0), 3),
            base: None,
            tick: client_tick(0),
            tick_duration: api::CANONICAL_TICK_DURATION,
        },
        body: api::FrameBody::Keyframe(api::Keyframe::with_cosmetic_events(
            resurrected,
            resumed_ui,
            Vec::new(),
        )),
    }
    .seal();
    let error = cursor.apply(forged).unwrap_err();
    assert!(matches!(
        error,
        api::CursorError::Protocol(api::ProtocolError::RetiredSlotResurrected { slot: 1 })
    ));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot().unwrap().seq, 2);
    assert_eq!(cursor.entity_count(), 1);
    assert!(
        cursor
            .entity(api::PresentationEntityId::new(0, client_generation(0)))
            .is_some()
    );
    assert!(
        cursor
            .entity(api::PresentationEntityId::new(1, client_generation(0)))
            .is_none()
    );
}

#[derive(Debug, PartialEq, Eq)]
struct CursorState {
    active_session: Option<api::SessionId>,
    fence_snapshot: Option<api::SnapshotId>,
    snapshot: Option<api::SnapshotId>,
    digest: Option<api::PayloadDigest>,
    ui: Option<api::UiSnapshot>,
    needs_keyframe: bool,
    entities: Vec<api::PresentationEntity>,
}

fn snapshot_cursor(cursor: &api::FrameCursor) -> CursorState {
    CursorState {
        active_session: cursor.active_session(),
        fence_snapshot: cursor.fence_snapshot(),
        snapshot: cursor.snapshot(),
        digest: cursor.digest(),
        ui: cursor.ui().cloned(),
        needs_keyframe: cursor.needs_keyframe(),
        entities: cursor.entities().cloned().collect(),
    }
}

fn normal_hero_key(generation: u32) -> sim::DomainEntityKey {
    sim::DomainEntityKey::new(
        sim::GenerationId::new(generation),
        sim::DomainEntityId::Hero,
    )
}

fn normal_foe_key(generation: u32, foe: u32) -> sim::DomainEntityKey {
    sim::DomainEntityKey::new(
        sim::GenerationId::new(generation),
        sim::DomainEntityId::Foe(sim::FoeId::new(foe)),
    )
}

#[test]
fn forged_live_hero_domain_key_is_rejected_before_load_and_cursor_unchanged() {
    // Exact public repro from review: swap the live projection key from the
    // authoritative hero to generation-9 foe while keeping slot 0 and the
    // presentation entity unchanged. The generic client pair validator accepts
    // this structurally; the bounded Normal host must reject it on validate
    // and on both load entry points before loading Game or mutating a cursor.
    let (level_host, _facts, level_bundle) = level_up_bundle(0);
    let (base, opening) = manifests();
    let save = level_bundle.save().clone();
    let valid_pair = level_bundle.presentation().clone();
    let hero_key = normal_hero_key(0);
    let gen9_foe = normal_foe_key(9, 1);
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    assert_eq!(
        valid_pair.projection.live,
        vec![(hero_key, hero_id)],
        "export binds the live map to the actual authoritative Normal hero key"
    );
    assert_eq!(
        valid_pair.projection.live[0].0,
        level_host.view().hero_key()
    );

    let mut forged_pair = valid_pair.clone();
    forged_pair.projection.live[0].0 = gen9_foe;
    assert_eq!(
        forged_pair.validate(),
        Ok(()),
        "generic pair validation alone cannot prove sibling simulator domain identity"
    );
    let expected_error = NormalHostError::LiveHeroKeyMismatch {
        expected: hero_key,
        found: gen9_foe,
    };
    let forged_bundle = NormalSaveBundle::new(save.clone(), forged_pair.clone()).unwrap();
    assert_eq!(forged_bundle.validate().unwrap_err(), expected_error);

    // Empty cursor stays byte/state-identical (empty) on both load routes.
    let mut empty_cursor = api::FrameCursor::new();
    let empty_state = snapshot_cursor(&empty_cursor);
    assert_eq!(empty_state.active_session, None);
    assert_eq!(empty_state.fence_snapshot, None);
    assert_eq!(empty_state.snapshot, None);
    assert_eq!(empty_state.digest, None);
    assert_eq!(empty_state.ui, None);
    assert!(empty_state.needs_keyframe);
    assert!(empty_state.entities.is_empty());
    assert_eq!(
        NormalController::load_normal_save(forged_bundle.clone(), base, opening).unwrap_err(),
        expected_error
    );
    assert_eq!(snapshot_cursor(&empty_cursor), empty_state);
    assert_eq!(
        NormalController::load_normal_save_resuming_cursor(
            forged_bundle.clone(),
            &mut empty_cursor,
            base,
            opening
        )
        .unwrap_err(),
        expected_error
    );
    assert_eq!(snapshot_cursor(&empty_cursor), empty_state);

    // An already-consumed cursor with accepted LevelUp state is also unchanged.
    let level_frame = level_host.latest_frame().unwrap();
    let mut consumed_cursor = api::FrameCursor::new();
    consumed_cursor.apply(level_frame).unwrap();
    let consumed_state = snapshot_cursor(&consumed_cursor);
    assert_eq!(consumed_state.snapshot.unwrap().seq, 1);
    assert!(!consumed_state.needs_keyframe);
    assert_eq!(consumed_state.entities.len(), 1);
    assert_eq!(
        NormalController::load_normal_save_resuming_cursor(
            forged_bundle,
            &mut consumed_cursor,
            base,
            opening
        )
        .unwrap_err(),
        expected_error
    );
    assert_eq!(snapshot_cursor(&consumed_cursor), consumed_state);

    // A valid bundle with unchanged live hero key still loads and resumes the
    // stream from saved seq + 1 with the accepted fresh keyframe.
    let mut resumed_cursor = api::FrameCursor::new();
    let mut loaded = NormalController::load_normal_save_resuming_cursor(
        level_bundle,
        &mut resumed_cursor,
        base,
        opening,
    )
    .unwrap();
    assert_eq!(
        resumed_cursor.fence_snapshot().unwrap(),
        valid_pair.publisher.snapshot
    );
    assert!(resumed_cursor.needs_keyframe());
    assert!(resumed_cursor.snapshot().is_none());
    let loaded_facts = hero_facts(&loaded);
    let resumed_keyframe = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(resumed_keyframe.is_keyframe());
    assert_eq!(resumed_keyframe.snapshot().seq, 2);
    let api::FrameBody::Keyframe(resumed_kf) = resumed_keyframe.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(resumed_kf.entities[0].id, hero_id);
    let receipt = resumed_cursor.apply(resumed_keyframe).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(resumed_cursor.snapshot().unwrap().seq, 2);
    assert_eq!(resumed_cursor.ui().unwrap().revision, 2);
}

#[test]
fn forged_live_map_additional_missing_duplicate_and_bad_generation_are_typed_rejections() {
    let (_level_host, _facts, level_bundle) = level_up_bundle(0);
    let (base, opening) = manifests();
    let save = level_bundle.save().clone();
    let valid_pair = level_bundle.presentation().clone();
    let hero_key = normal_hero_key(0);
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));

    // Structurally valid pair with an additional foreign live entry in slot 1
    // (tombstone/high-water and both entity lists kept internally consistent).
    let mut publisher_add = valid_pair.publisher.clone();
    let mut projection_add = valid_pair.projection.clone();
    let mut extra_entity = publisher_add.entities[0].clone();
    extra_entity.id = api::PresentationEntityId::new(1, client_generation(0));
    publisher_add.entities.push(extra_entity.clone());
    publisher_add.used_slots.push(1);
    publisher_add.max_used_slot = Some(1);
    projection_add.next_slot = 2;
    projection_add.presentation.push(extra_entity);
    let foreign_key = normal_foe_key(0, 1);
    projection_add.live.push((
        foreign_key,
        api::PresentationEntityId::new(1, client_generation(0)),
    ));
    let add_pair = api::PresentationResumeCheckpoint::new(publisher_add, projection_add).unwrap();
    assert_eq!(add_pair.validate(), Ok(()));
    let add_bundle = NormalSaveBundle::new(save.clone(), add_pair).unwrap();
    let add_error = add_bundle.validate().unwrap_err();
    assert_eq!(
        add_error,
        NormalHostError::AdditionalLiveKey {
            expected: hero_key,
            found: foreign_key
        }
    );
    let mut empty_cursor = api::FrameCursor::new();
    let before = snapshot_cursor(&empty_cursor);
    assert_eq!(
        NormalController::load_normal_save_resuming_cursor(
            add_bundle.clone(),
            &mut empty_cursor,
            base,
            opening
        )
        .unwrap_err(),
        add_error
    );
    assert_eq!(snapshot_cursor(&empty_cursor), before);
    assert_eq!(
        NormalController::load_normal_save(add_bundle, base, opening).unwrap_err(),
        add_error
    );

    // Structurally valid tombstone-only pair with the hero live mapping removed.
    let mut publisher_missing = valid_pair.publisher.clone();
    publisher_missing.entities.clear();
    let mut projection_missing = valid_pair.projection.clone();
    projection_missing.live.clear();
    projection_missing.presentation.clear();
    let missing_pair =
        api::PresentationResumeCheckpoint::new(publisher_missing, projection_missing).unwrap();
    assert_eq!(missing_pair.validate(), Ok(()));
    let missing_bundle = NormalSaveBundle::new(save.clone(), missing_pair).unwrap();
    let missing_error = missing_bundle.validate().unwrap_err();
    assert_eq!(
        missing_error,
        NormalHostError::LiveHeroMissing { expected: hero_key }
    );
    assert_eq!(
        NormalController::load_normal_save(missing_bundle.clone(), base, opening).unwrap_err(),
        missing_error
    );
    assert_eq!(
        NormalController::load_normal_save_resuming_cursor(
            missing_bundle,
            &mut empty_cursor,
            base,
            opening
        )
        .unwrap_err(),
        missing_error
    );
    assert_eq!(snapshot_cursor(&empty_cursor), before);

    // Different hero generation (gen 9 hero instead of actual gen 0 hero).
    let gen9_hero = normal_hero_key(9);
    let mut wrong_hero_generation_pair = valid_pair.clone();
    wrong_hero_generation_pair.projection.live[0].0 = gen9_hero;
    assert_eq!(wrong_hero_generation_pair.validate(), Ok(()));
    let wrong_hero_generation_bundle =
        NormalSaveBundle::new(save.clone(), wrong_hero_generation_pair).unwrap();
    let wrong_generation_error = wrong_hero_generation_bundle.validate().unwrap_err();
    assert_eq!(
        wrong_generation_error,
        NormalHostError::LiveHeroKeyMismatch {
            expected: hero_key,
            found: gen9_hero
        }
    );
    assert_eq!(
        NormalController::load_normal_save(wrong_hero_generation_bundle, base, opening)
            .unwrap_err(),
        wrong_generation_error
    );

    // Wrong checkpoint generation pair (projection claims generation 9).
    let mut bad_generation_pair = valid_pair.clone();
    bad_generation_pair.projection.generation = client_generation(9);
    let bad_generation_error =
        NormalSaveBundle::new(save.clone(), bad_generation_pair).unwrap_err();
    assert!(matches!(
        bad_generation_error,
        NormalHostError::IncompatibleCheckpoint { .. } | NormalHostError::Resume(_)
    ));

    // Duplicate hero live key entry is rejected structurally and typed.
    let mut duplicate_pair = valid_pair.clone();
    duplicate_pair.projection.live.push((hero_key, hero_id));
    let duplicate_error = NormalSaveBundle::new(save.clone(), duplicate_pair).unwrap_err();
    assert!(matches!(
        duplicate_error,
        NormalHostError::Resume(_) | NormalHostError::LiveHeroDuplicate { .. }
    ));
    // A direct duplicate check via validate is unreachable through `new`
    // because generic pair validation rejects duplicate live keys first; the
    // typed host boundary is still rejected before any load or cursor change.
    assert_eq!(snapshot_cursor(&empty_cursor), before);

    // Valid bundle with unchanged hero key still loads with exact saved data.
    let loaded = NormalController::load_normal_save(level_bundle, base, opening).unwrap();
    assert_same_save(&loaded.export_save().unwrap(), &save);
    assert_eq!(loaded.publisher().next_sequence().unwrap(), 2);
}

#[test]
fn incompatible_same_revision_screen_and_tampered_live_map_leave_poisoned_cursor_identical_then_resume_continues()
 {
    let (level_host, _facts, level_bundle) = level_up_bundle(0);
    let (base, opening) = manifests();
    let save = level_bundle.save().clone();
    let valid_pair = level_bundle.presentation().clone();
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    let hero_key = normal_hero_key(0);
    let gen9_foe = normal_foe_key(9, 1);

    // Consumer cursor has legitimately accepted the saved LevelUp keyframe.
    let level_frame = level_host.latest_frame().unwrap();
    let mut cursor = api::FrameCursor::new();
    cursor.apply(level_frame.clone()).unwrap();
    let accepted_state = snapshot_cursor(&cursor);
    assert_eq!(accepted_state.snapshot.unwrap().seq, 1);
    assert!(!accepted_state.needs_keyframe);
    assert_eq!(accepted_state.entities.len(), 1);

    // Same revision (2) but different screen (Pause vs authoritative LevelUp)
    // passes bundle structural validation and header metadata, yet must be
    // rejected by the authoritative load before any cursor mutation.
    let pause_ui = api::UiSnapshot::new(2, api::UiScreen::Pause);
    let mut pause_pair = valid_pair.clone();
    pause_pair.publisher.ui = pause_ui.clone();
    pause_pair.projection.last_ui = Some(pause_ui);
    let pause_bundle = NormalSaveBundle::new(save.clone(), pause_pair).unwrap();
    assert_eq!(pause_bundle.validate(), Ok(()));
    let pause_error = NormalController::load_normal_save_resuming_cursor(
        pause_bundle.clone(),
        &mut cursor,
        base,
        opening,
    )
    .unwrap_err();
    assert_eq!(
        pause_error,
        NormalHostError::IncompatibleCheckpoint {
            reason: "authoritative UI screen changed without a newer revision relative to the presentation checkpoint"
        }
    );
    assert_eq!(snapshot_cursor(&cursor), accepted_state);
    assert_eq!(
        NormalController::load_normal_save(pause_bundle, base, opening).unwrap_err(),
        pause_error
    );

    // Latch the cursor (poisoned needs_keyframe) while retaining its accepted
    // snapshot/state so we prove incompatible bundles preserve poisoned-cursor
    // behavior instead of resetting or only working on fresh objects.
    let forged_delta = api::Frame {
        header: api::FrameHeader {
            schema: api::FRAME_SCHEMA_VERSION,
            snapshot: api::SnapshotId::new(client_session(42), client_generation(0), 3),
            base: Some(api::SnapshotId::new(
                client_session(42),
                client_generation(0),
                2,
            )),
            tick: client_tick(1),
            tick_duration: api::CANONICAL_TICK_DURATION,
        },
        body: api::FrameBody::Delta(api::Delta::empty()),
    }
    .seal();
    assert!(matches!(
        cursor.apply(forged_delta).unwrap_err(),
        api::CursorError::Protocol(api::ProtocolError::BaseNotAccepted { .. })
    ));
    let poisoned_state = snapshot_cursor(&cursor);
    assert!(poisoned_state.needs_keyframe);
    assert_eq!(poisoned_state.snapshot.unwrap().seq, 1);
    assert_eq!(poisoned_state.fence_snapshot.unwrap().seq, 1);
    assert_eq!(poisoned_state.entities.len(), 1);

    // Tampered live mapping bundle is rejected with the cursor still identical.
    let mut forged_live_pair = valid_pair.clone();
    forged_live_pair.projection.live[0].0 = gen9_foe;
    let forged_live_bundle = NormalSaveBundle::new(save.clone(), forged_live_pair).unwrap();
    let forged_live_error = NormalController::load_normal_save_resuming_cursor(
        forged_live_bundle,
        &mut cursor,
        base,
        opening,
    )
    .unwrap_err();
    assert_eq!(
        forged_live_error,
        NormalHostError::LiveHeroKeyMismatch {
            expected: hero_key,
            found: gen9_foe
        }
    );
    assert_eq!(snapshot_cursor(&cursor), poisoned_state);

    // Compatible bundle: authoritative load completes, then the same cursor is
    // explicitly resumed to the saved boundary; fresh resumed keyframe at
    // saved seq + 1 is accepted and keeps the hero presentation id.
    let mut loaded = NormalController::load_normal_save_resuming_cursor(
        level_bundle,
        &mut cursor,
        base,
        opening,
    )
    .unwrap();
    assert_eq!(cursor.active_session(), Some(client_session(42)));
    assert_eq!(
        cursor.fence_snapshot().unwrap(),
        valid_pair.publisher.snapshot
    );
    assert!(cursor.needs_keyframe());
    assert!(cursor.snapshot().is_none());
    let loaded_facts = hero_facts(&loaded);
    let resumed_keyframe = loaded.publish_frame(&loaded_facts).unwrap();
    assert!(resumed_keyframe.is_keyframe());
    assert_eq!(resumed_keyframe.header().base, None);
    assert_eq!(resumed_keyframe.snapshot().seq, 2);
    let api::FrameBody::Keyframe(resumed_kf) = resumed_keyframe.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(resumed_kf.entities[0].id, hero_id);
    assert_eq!(resumed_kf.entities.len(), 1);
    let receipt = cursor.apply(resumed_keyframe).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot().unwrap().seq, 2);
    assert_eq!(cursor.ui().unwrap().revision, 2);
    assert!(matches!(
        cursor.ui().unwrap().screen,
        api::UiScreen::LevelUp(_)
    ));
}

// Keep the documented semantic hero appearance helper exercised without
// depending on a Bevy/profile module.
#[test]
fn semantic_ids_are_stable_host_contract_values() {
    assert_eq!(HERO_VISUAL_ID, api::VisualId::new(1));
    assert_eq!(HERO_VARIANT, 0);
    assert_eq!(
        _hero_appearance(),
        api::Appearance::new(api::VisualId::new(1), 0)
    );
    assert_eq!(
        opening_skill_visual_id(sim::OpeningSkill::FireBolt),
        api::VisualId::new(0x0101)
    );
    assert_eq!(
        opening_skill_title_text_id(sim::OpeningSkill::ChargedBolt),
        api::UiTextId::new(0x0102)
    );
    assert_eq!(
        opening_skill_description_text_id(sim::OpeningSkill::IceBolt),
        api::UiTextId::new(0x0203)
    );
}

// ---------------------------------------------------------------------------
// Grounded Normal staged-fixture actor projection (real public staged world)
// ---------------------------------------------------------------------------

fn normal_runtime() -> &'static ValidatedNormalContentBundle {
    static RUNTIME: OnceLock<ValidatedNormalContentBundle> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        normal_static_content().expect("compiled-in verified normal-runtime bundle")
    })
}

fn staged_point(x: i32, y: i32) -> sim::projection::WorldPosition {
    sim::projection::WorldPosition::from_units(x, y).expect("bounded staged point")
}

fn staged_spawn(
    id: u32,
    kind: MonsterKind,
    x: i32,
    y: i32,
    facing: sim::projection::WorldFacing,
) -> StagedSpawnRequest {
    StagedSpawnRequest::new(MonsterId::new(id), kind, staged_point(x, y), facing)
}

fn staged_controller(
    content: &ValidatedNormalContentBundle,
    seed: u32,
    generation: u32,
    fixture: NormalStagedFixture,
) -> NormalController {
    let game = sim::Game::new_normal_staged(
        NormalGameInit::new(
            session(42),
            sim::GenerationId::new(generation),
            sim::RunSeed::new(seed),
        ),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        fixture,
    )
    .expect("staged Normal game constructs from verified manifests");
    NormalController::from_game(game).expect("fresh staged Normal host")
}

fn raw_position_units(x: i32, y: i32) -> api::Position {
    api::Position::from_raw(x * 65_536, y * 65_536)
}

fn raw_facing(x: i32, y: i32) -> api::Facing {
    api::Facing::from_fixed(api::FixedCoord::from_raw(x), api::FixedCoord::from_raw(y))
        .expect("bounded facing")
}

#[test]
fn staged_normal_world_actors_project_authoritatively() {
    let content = normal_runtime();
    // Spawn order is deliberately reversed (id 2 first) to prove the boundary
    // and presentation order use the authoritative ascending raw MonsterId order.
    let spawns = vec![
        staged_spawn(
            2,
            MonsterKind::Zombie1,
            0,
            35,
            sim::projection::WorldFacing::NORTH,
        ),
        staged_spawn(
            1,
            MonsterKind::Fallen1,
            0,
            30,
            sim::projection::WorldFacing::WEST,
        ),
    ];
    let mut host = staged_controller(
        content,
        0x1234_5678,
        3,
        NormalStagedFixture::pinned_opening(sim::OpeningSkill::FireBolt, spawns),
    );

    // Public authoritative facts: Normal mode, real staged world, no synthetic FoeState.
    assert_eq!(host.view().mode(), GameModeKind::Normal);
    assert!(host.view().normal_world().is_some());
    assert!(host.view().foes().next().is_none());
    let fixture = host
        .view()
        .normal_staged_fixture()
        .expect("staged fixture marker");
    assert_eq!(fixture.scenario, NormalWorldScenarioKind::StagedFixture);
    assert!(fixture.staged_fixture);
    assert_eq!(
        fixture.opening,
        NormalFixtureOpening::PinnedOpeningSkill(sim::OpeningSkill::FireBolt)
    );
    assert_eq!(fixture.world.actors.len(), 2);
    assert_eq!(host.view().gameplay_draws(), 0);

    let generation = sim::GenerationId::new(3);
    let key1 = host.view().monster_key(MonsterId::new(1));
    let key2 = host.view().monster_key(MonsterId::new(2));
    assert_eq!(
        key1,
        sim::DomainEntityKey::new(generation, sim::DomainEntityId::Foe(sim::FoeId::new(1)))
    );
    assert_eq!(
        key2,
        sim::DomainEntityKey::new(generation, sim::DomainEntityId::Foe(sim::FoeId::new(2)))
    );
    assert_eq!(host.view().hero_key().generation(), generation);

    let save_before = host.export_save().unwrap();
    let rng_before = host.view().rng_snapshots();
    let hero_position_before = authoritative_position(&host);
    let empty = NormalAnimationFacts::new();

    let inspection = host.inspect().unwrap();
    assert_eq!(inspection.meta.generation, client_generation(3));
    assert_eq!(inspection.hero.key, host.view().hero_key());
    assert_eq!(inspection.hero.position, api::Position::from_raw(0, 0));
    assert_eq!(inspection.hero.facing, api::Facing::EAST);
    assert_eq!(
        inspection.hero.animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
    let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged world must expose the grounded staged actor boundary");
    };
    assert_eq!(staged.scenario, NormalWorldScenarioKind::StagedFixture);
    assert!(staged.staged_fixture);
    assert_eq!(
        staged.opening,
        NormalFixtureOpening::PinnedOpeningSkill(sim::OpeningSkill::FireBolt)
    );
    assert_eq!(staged.world_projectile_count, 0);
    assert_eq!(staged.world_gem_count, 0);
    assert_eq!(staged.actors.len(), 2);
    assert_eq!(staged.actors[0].id, MonsterId::new(1));
    assert_eq!(staged.actors[1].id, MonsterId::new(2));

    let fallen = &staged.actors[0];
    assert_eq!(fallen.key, key1);
    assert_eq!(fallen.kind, MonsterKind::Fallen1);
    assert_eq!(fallen.position, raw_position_units(0, 30));
    assert_eq!(fallen.facing, raw_facing(-65_536, 0));
    assert_eq!(
        fallen.appearance,
        api::Appearance::new(api::VisualId::new(0x0201), 1)
    );
    assert_eq!(
        fallen.animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
    assert_ne!(
        fallen.animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
    assert_ne!(
        inspection.hero.animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
    assert_eq!(
        fallen.source_animation,
        NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand
        }
    );
    assert_eq!(fallen.health_half, 20);
    assert_eq!(fallen.max_health_half, 20);
    assert!(fallen.alive);
    assert_eq!(fallen.mode, MonsterMode::Normal);
    assert!(fallen.attack.is_none());
    assert_eq!(fallen.action_clock_units, 0);
    assert_eq!(fallen.cooldown_units, 0);
    assert_eq!(fallen.chilled_for_units, 0);

    let zombie = &staged.actors[1];
    assert_eq!(zombie.key, key2);
    assert_eq!(zombie.kind, MonsterKind::Zombie1);
    assert_eq!(zombie.position, raw_position_units(0, 35));
    assert_eq!(zombie.facing, raw_facing(0, -65_536));
    assert_eq!(
        zombie.appearance,
        api::Appearance::new(api::VisualId::new(0x0202), 1)
    );
    assert_eq!(
        zombie.animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
    assert_eq!(zombie.health_half, 76);
    assert_eq!(zombie.max_health_half, 76);
    assert!(zombie.alive);
    assert_eq!(zombie.mode, MonsterMode::Normal);
    assert!(zombie.attack.is_none());
    assert_eq!(zombie.action_clock_units, 0);

    // The boundary values mirror the authoritative world view exactly.
    let authoritative_view = host.view();
    let world = authoritative_view.normal_world().unwrap();
    assert_eq!(world.actors()[0].position(), staged_point(0, 30));
    assert_eq!(
        world.actors()[0].facing(),
        sim::projection::WorldFacing::WEST
    );
    assert_eq!(
        (
            world.actors()[0].health().current(),
            world.actors()[0].health().max()
        ),
        (20, 20)
    );
    assert_eq!(world.actors()[1].position(), staged_point(0, 35));
    assert_eq!(
        world.actors()[1].facing(),
        sim::projection::WorldFacing::NORTH
    );
    assert_eq!(
        (
            world.actors()[1].health().current(),
            world.actors()[1].health().max()
        ),
        (76, 76)
    );

    assert_eq!(inspect_view(&host.view()).unwrap(), inspection);
    assert_eq!(host.actor_boundary().unwrap(), inspection.actors);

    // Typed projection view: hero first then actors in ascending domain key order.
    let projection = NormalProjectionView::try_new(host.view(), &empty).unwrap();
    assert_eq!(projection.actor_boundary(), inspection.actors);
    assert_eq!(projection.entities().len(), 3);
    assert_eq!(projection.entities()[0].0, host.view().hero_key());
    assert_eq!(projection.entities()[1].0, key1);
    assert_eq!(projection.entities()[2].0, key2);
    assert_eq!(
        projection.entities()[0].1.position,
        api::Position::from_raw(0, 0)
    );
    assert_eq!(projection.entities()[0].1.facing, api::Facing::EAST);
    assert_eq!(projection.entities()[0].1.visual, HERO_VISUAL_ID);
    assert_eq!(projection.entities()[0].1.variant, HERO_VARIANT);
    assert_eq!(
        projection.entities()[0].1.animation,
        inspection.hero.animation
    );
    assert_eq!(
        projection.entities()[1].1.position,
        raw_position_units(0, 30)
    );
    assert_eq!(projection.entities()[1].1.facing, raw_facing(-65_536, 0));
    assert_eq!(
        projection.entities()[1].1.visual,
        api::VisualId::new(0x0201)
    );
    assert_eq!(projection.entities()[1].1.variant, 1);
    assert_eq!(projection.entities()[1].1.animation, fallen.animation);
    assert_eq!(
        projection.entities()[2].1.position,
        raw_position_units(0, 35)
    );
    assert_eq!(projection.entities()[2].1.facing, raw_facing(0, -65_536));
    assert_eq!(
        projection.entities()[2].1.visual,
        api::VisualId::new(0x0202)
    );
    assert_eq!(projection.entities()[2].1.variant, 1);
    assert_eq!(projection.entities()[2].1.animation, zombie.animation);

    // Concrete frame publication: keyframe with hero + both actors, exact slots.
    let first_frame = host.publish_frame(&empty).unwrap();
    assert!(first_frame.is_keyframe());
    assert_eq!(
        api::validate_header_shape(first_frame.header(), true),
        Ok(())
    );
    let api::FrameBody::Keyframe(keyframe) = first_frame.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(
        api::validate_keyframe_shape(first_frame.header(), keyframe),
        Ok(())
    );
    assert_eq!(keyframe.entities.len(), 3);
    let hero_id = api::PresentationEntityId::new(0, client_generation(3));
    let fallen_id = api::PresentationEntityId::new(1, client_generation(3));
    let zombie_id = api::PresentationEntityId::new(2, client_generation(3));
    assert_eq!(keyframe.entities[0].id, hero_id);
    assert_eq!(keyframe.entities[1].id, fallen_id);
    assert_eq!(keyframe.entities[2].id, zombie_id);
    assert_eq!(keyframe.entities[0].position, api::Position::from_raw(0, 0));
    assert_eq!(keyframe.entities[0].facing, api::Facing::EAST);
    assert_eq!(keyframe.entities[0].appearance, _hero_appearance());
    assert_eq!(
        keyframe.entities[0].animation,
        api::ClientAnimation::Unavailable(api::AnimationUnavailable::HeroAnimationNotModelled)
    );
    assert_eq!(keyframe.entities[1].position, raw_position_units(0, 30));
    assert_eq!(keyframe.entities[1].facing, raw_facing(-65_536, 0));
    assert_eq!(
        keyframe.entities[1].appearance,
        api::Appearance::new(api::VisualId::new(0x0201), 1)
    );
    assert_eq!(
        keyframe.entities[1].animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
    assert_eq!(keyframe.entities[2].position, raw_position_units(0, 35));
    assert_eq!(keyframe.entities[2].facing, raw_facing(0, -65_536));
    assert_eq!(
        keyframe.entities[2].appearance,
        api::Appearance::new(api::VisualId::new(0x0202), 1)
    );
    assert_eq!(
        keyframe.entities[2].animation,
        api::ClientAnimation::Unavailable(
            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );
    assert!(keyframe.cosmetic_events.is_empty());
    assert_eq!(keyframe.ui.revision, 1);
    let mut cursor = api::FrameCursor::new();
    let receipt = cursor.apply(first_frame.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 1);

    // Publication and inspection never mutate authority, RNG or selection state.
    assert_same_save(&host.export_save().unwrap(), &save_before);
    assert_eq!(host.view().rng_snapshots(), rng_before);
    assert_eq!(host.view().gameplay_draws(), 0);
    assert_eq!(authoritative_position(&host), hero_position_before);
    assert_eq!(host.view().ui_revision().get(), 1);

    // Hero semantic clip facts still override the hero only.
    let hero_only = hero_facts(&host);
    let idle = api::AnimState::new(api::AnimSemantic::Idle, 0, 1, 0, Some(30));
    let second = host.publish_frame(&hero_only).unwrap();
    assert_eq!(second.snapshot().seq, 2);
    let api::FrameBody::Delta(delta) = second.body() else {
        panic!("expected hero animation delta");
    };
    assert_eq!(api::validate_delta_shape(second.header(), delta), Ok(()));
    assert!(delta.spawns.is_empty());
    assert!(delta.retired.is_empty());
    assert_eq!(delta.updates.len(), 1);
    assert_eq!(delta.updates[0].id, hero_id);
    assert_eq!(
        delta.updates[0].animation,
        Some(api::ClientAnimation::Known(idle))
    );
    assert!(delta.updates.iter().all(|update| update.id == hero_id));
    let receipt = cursor.apply(second.clone()).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);

    // Facts naming an existing non-hero actor are rejected typed and never
    // overwrite the hero or invent a position/animation for the actor.
    let mut actor_facts = NormalAnimationFacts::new();
    actor_facts.insert(key1, idle).unwrap();
    assert_eq!(
        NormalProjectionView::try_new(host.view(), &actor_facts).unwrap_err(),
        NormalProjectionError::AnimationFactsForActor { key: key1 }
    );
    let error = host.publish_frame(&actor_facts).unwrap_err();
    assert_eq!(
        error,
        NormalHostError::Projection(NormalProjectionError::AnimationFactsForActor { key: key1 })
    );
    assert_eq!(host.publisher().history_len(), 2);
    assert_eq!(host.publisher().next_sequence().unwrap(), 3);

    // Facts naming a non-existent NPC key remain explicit unknown-key errors.
    let absent_npc =
        sim::DomainEntityKey::new(generation, sim::DomainEntityId::Foe(sim::FoeId::new(9)));
    let mut npc_facts = NormalAnimationFacts::new();
    npc_facts.insert(absent_npc, idle).unwrap();
    assert_eq!(
        host.publish_frame(&npc_facts).unwrap_err(),
        NormalHostError::Projection(NormalProjectionError::UnknownAnimationKey { key: absent_npc })
    );
    assert_eq!(host.publisher().history_len(), 2);
    let inspection_after_facts = host.inspect().unwrap();
    assert_eq!(
        inspection_after_facts.hero.position,
        api::Position::from_raw(0, 0)
    );
    assert_eq!(inspection_after_facts.actors, inspection.actors);
    assert_same_save(&host.export_save().unwrap(), &save_before);

    // Live bounded actors are included in the validated host checkpoint and
    // resumable staged save bundle. Their position/facing/animation and the
    // exact three-slot mapping must survive the intermediate hero-only fact
    // delta and failed NPC-fact submissions unchanged.
    let hero_key = host.view().hero_key();
    let fallen_id =
        api::PresentationEntityId::new(1, client_generation(hero_key.generation().get()));
    let zombie_id =
        api::PresentationEntityId::new(2, client_generation(hero_key.generation().get()));
    let checkpoint = host.export_presentation_checkpoint().unwrap();
    assert_eq!(checkpoint.publisher.snapshot, second.snapshot());
    assert_eq!(
        checkpoint.projection.live,
        vec![(hero_key, hero_id), (key1, fallen_id), (key2, zombie_id)]
    );
    assert_eq!(checkpoint.publisher.used_slots, vec![0, 1, 2]);
    assert_eq!(checkpoint.publisher.max_used_slot, Some(2));
    assert_eq!(checkpoint.projection.next_slot, 3);
    let published_ids: Vec<_> = checkpoint
        .publisher
        .entities
        .iter()
        .map(|entity| entity.id)
        .collect();
    assert_eq!(published_ids, vec![hero_id, fallen_id, zombie_id]);
    let projected_ids: Vec<_> = checkpoint
        .projection
        .presentation
        .iter()
        .map(|entity| entity.id)
        .collect();
    assert_eq!(projected_ids, published_ids);
    let bundle = host.export_save_bundle().unwrap();
    assert_same_save(bundle.save(), &save_before);
    assert_eq!(bundle.presentation(), &checkpoint);
    bundle.validate().unwrap();

    // Authoritative staged save/restore keeps generation-scoped actor identity
    // and presentation values (fresh tick-0 controller reproduces the keyframe).
    let restored_game = sim::Game::load_normal_staged_save(
        save_before.clone(),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("verified staged save restores");
    assert_eq!(restored_game.view().generation_id(), generation);
    assert_eq!(restored_game.view().monster_key(MonsterId::new(1)), key1);
    assert_eq!(restored_game.view().monster_key(MonsterId::new(2)), key2);
    assert_eq!(inspect_view(&restored_game.view()).unwrap(), inspection);
    let mut restored_host = NormalController::from_game(restored_game).unwrap();
    let restored_first = restored_host.publish_frame(&empty).unwrap();
    assert!(restored_first.is_keyframe());
    assert_eq!(restored_first.snapshot().seq, 1);
    assert_eq!(restored_first.digest(), first_frame.digest());
    assert_eq!(restored_first.body(), first_frame.body());

    // The legacy world-less Normal loader explicitly rejects staged saves.
    let load_error = sim::Game::load_normal_save(
        save_before.clone(),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap_err();
    assert_eq!(
        load_error,
        sim::SaveError::InvalidPayload {
            reason: "normal world save requires load_normal_staged_save with the verified encounter manifest"
        }
    );
}

#[test]
fn staged_normal_world_actor_frames_retract_dead_actor_and_preserve_tombstone() {
    let content = normal_runtime();
    let spawns = vec![staged_spawn(
        1,
        MonsterKind::Fallen1,
        100,
        0,
        sim::projection::WorldFacing::WEST,
    )];
    let mut host = staged_controller(
        content,
        0x1234_5678,
        0,
        NormalStagedFixture::pinned_opening(sim::OpeningSkill::FireBolt, spawns),
    );
    let empty = NormalAnimationFacts::new();
    let key1 = host.view().monster_key(MonsterId::new(1));
    let hero_key = host.view().hero_key();

    let first = host.publish_frame(&empty).unwrap();
    let api::FrameBody::Keyframe(keyframe) = first.body() else {
        panic!("expected initial keyframe");
    };
    assert_eq!(keyframe.entities.len(), 2);
    let hero_id = api::PresentationEntityId::new(0, client_generation(0));
    let fallen_id = api::PresentationEntityId::new(1, client_generation(0));
    assert_eq!(keyframe.entities[0].id, hero_id);
    assert_eq!(keyframe.entities[1].id, fallen_id);
    let mut cursor = api::FrameCursor::new();
    cursor.apply(first.clone()).unwrap();

    // Step the real authoritative game until the Fallen dies from Fire Bolt.
    let mut dead = false;
    for _ in 0..40 {
        let report = step_stepped(&mut host);
        let fixture = host.view().normal_staged_fixture().expect("active world");
        let actor = &fixture.world.actors[0];
        assert_eq!(
            actor.mode,
            MonsterMode::Normal,
            "Fallen must die before reaching melee range (tick {})",
            report.tick.get()
        );
        if !actor.alive {
            assert_eq!(actor.health_half, 0);
            dead = true;
            break;
        }
    }
    assert!(dead, "the pinned Fire Bolt must kill the Fallen");
    assert!(host.view().normal_world().unwrap().hero_health().is_alive());

    // Boundary keeps the dead authoritative actor (alive=false, zero half health)
    // and reports the spawned gem without projecting it; live entities include
    // only the hero plus living actors (none here).
    let inspection = host.inspect().unwrap();
    let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged boundary expected");
    };
    assert_eq!(staged.actors.len(), 1);
    assert_eq!(staged.actors[0].key, key1);
    assert!(!staged.actors[0].alive);
    assert_eq!(staged.actors[0].health_half, 0);
    assert_eq!(staged.actors[0].max_health_half, 20);
    assert_eq!(staged.actors[0].mode, MonsterMode::Normal);
    assert_eq!(staged.world_projectile_count, 0);
    assert!(
        staged.world_gem_count >= 1,
        "killed actor spawns an authoritative XP gem"
    );
    assert_eq!(inspect_view(&host.view()).unwrap(), inspection);
    let projected = NormalProjectionView::try_new(host.view(), &empty).unwrap();
    assert_eq!(projected.entities().len(), 1);
    assert_eq!(projected.entities()[0].0, hero_key);
    assert_eq!(projected.actor_boundary(), inspection.actors);

    let save_before = host.export_save().unwrap();
    let rng_before = host.view().rng_snapshots();
    let draws_before = host.view().gameplay_draws();

    // Next frame retires exactly the dead actor's presentation slot (tombstone).
    let retirement = host.publish_frame(&empty).unwrap();
    assert!(!retirement.is_keyframe());
    assert_eq!(retirement.snapshot().seq, 2);
    let api::FrameBody::Delta(delta) = retirement.body() else {
        panic!("expected retirement delta");
    };
    assert_eq!(
        api::validate_delta_shape(retirement.header(), delta),
        Ok(())
    );
    assert!(delta.spawns.is_empty());
    assert_eq!(delta.retired, vec![fallen_id]);
    assert!(delta.updates.iter().all(|update| update.id != fallen_id));
    assert!(delta.ui.is_some());
    let receipt = cursor.apply(retirement).unwrap();
    assert_eq!(receipt.outcome, api::ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot().unwrap().seq, 2);

    // With only the hero live, the unchanged host live-hero binding now accepts
    // the presentation checkpoint and keeps the retired slot as a tombstone.
    let checkpoint = host.export_presentation_checkpoint().unwrap();
    assert_eq!(checkpoint.projection.live, vec![(hero_key, hero_id)]);
    assert_eq!(checkpoint.publisher.used_slots, vec![0, 1]);
    assert_eq!(checkpoint.publisher.max_used_slot, Some(1));
    assert_eq!(checkpoint.publisher.entities.len(), 1);
    assert_eq!(checkpoint.publisher.entities[0].id, hero_id);

    let bundle = host.export_save_bundle().unwrap();
    assert_same_save(bundle.save(), &save_before);
    // The unchanged NormalController loader still rejects staged-combat saves
    // typed (it has no encounter-manifest loader parameter yet).
    let load_error = NormalController::load_normal_save(
        bundle,
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap_err();
    assert_eq!(
        load_error,
        NormalHostError::Save(Box::new(sim::SaveError::InvalidPayload {
            reason: "normal world save requires load_normal_staged_save with the verified encounter manifest"
        }))
    );

    // Forced keyframe never reuses the retired slot and still carries only hero.
    let resync = host.publish_keyframe(&empty).unwrap();
    assert!(resync.is_keyframe());
    assert_eq!(resync.snapshot().seq, 3);
    let api::FrameBody::Keyframe(keyframe) = resync.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(keyframe.entities.len(), 1);
    assert_eq!(keyframe.entities[0].id, hero_id);
    assert_eq!(keyframe.ui.revision, inspection.ui.revision);
    cursor.apply(resync).unwrap();
    let checkpoint_after = host.export_presentation_checkpoint().unwrap();
    assert_eq!(checkpoint_after.publisher.used_slots, vec![0, 1]);
    assert_eq!(checkpoint_after.publisher.max_used_slot, Some(1));

    // Presentation never mutates authority/RNG; authoritative staged restore of
    // the dead actor preserves identity/keys and the same projection boundary.
    assert_same_save(&host.export_save().unwrap(), &save_before);
    assert_eq!(host.view().rng_snapshots(), rng_before);
    assert_eq!(host.view().gameplay_draws(), draws_before);
    let restored = sim::Game::load_normal_staged_save(
        save_before.clone(),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("dead-actor staged save restores");
    assert_eq!(restored.view().monster_key(MonsterId::new(1)), key1);
    assert!(restored.view().normal_world().is_some());
    assert_eq!(
        inspect_view(&restored.view()).unwrap(),
        host.inspect().unwrap()
    );
    let restored_projection = NormalProjectionView::try_new(restored.view(), &empty).unwrap();
    assert_eq!(restored_projection.entities().len(), 1);
    assert_eq!(restored_projection.entities()[0].0, hero_key);
}

#[derive(Clone, Debug, PartialEq)]
struct HostAuthority {
    save: sim::SaveState<sim::SimSavePayload>,
    rng: [sim::StreamSnapshot; 3],
    draws: u64,
    tick: sim::Tick,
    ui_revision: u64,
    pending_commands: usize,
    next_expected_seq: Option<u32>,
}

fn host_authority(host: &NormalController) -> HostAuthority {
    HostAuthority {
        save: host.export_save().expect("save export"),
        rng: host.view().rng_snapshots(),
        draws: host.view().gameplay_draws(),
        tick: host.view().tick(),
        ui_revision: host.view().ui_revision().get(),
        pending_commands: host.view().pending_command_count(),
        next_expected_seq: host.view().next_expected_seq(),
    }
}

fn zombie_attack_host(seed: u32, skill: sim::OpeningSkill) -> NormalController {
    let content = normal_runtime();
    let spawns = vec![staged_spawn(
        1,
        MonsterKind::Zombie1,
        0,
        25,
        sim::projection::WorldFacing::NORTH,
    )];
    staged_controller(
        content,
        seed,
        0,
        NormalStagedFixture::pinned_opening(skill, spawns),
    )
}

fn expected_timed_attack(
    host: &NormalController,
    attack: AttackMode,
    action_clock_units: i64,
) -> api::ClientTimedAttackState {
    let view = host.view();
    let timing = view
        .normal_world()
        .expect("active staged world")
        .actor(MonsterId::new(1))
        .expect("authoritative actor")
        .definition()
        .attack_timing(attack);
    let mode = match attack {
        AttackMode::A1 => api::TimedAttackMode::A1,
        AttackMode::A2 => api::TimedAttackMode::A2,
    };
    let rate = api::TimedAttackFrameRate::new(
        u32::try_from(timing.fps_numerator()).expect("positive fps numerator"),
        u32::try_from(timing.fps_denominator()).expect("positive fps denominator"),
    )
    .expect("reduced source fps");
    api::ClientTimedAttackState::new(
        mode,
        rate,
        timing.frames_per_direction(),
        timing.event_frame(),
        action_clock_units,
    )
    .expect("valid authoritative attack state")
}

fn find_zombie_attack_seed(expected: AttackMode, skill: sim::OpeningSkill) -> u32 {
    let seeds = std::iter::once(0x1234_5678u32).chain(0..1024u32);
    for seed in seeds {
        let mut host = zombie_attack_host(seed, skill);
        for _ in 0..60 {
            let outcome = host.step_tick().expect("tick execution");
            if matches!(outcome, sim::TickOutcome::NoAdvance(_)) {
                break;
            }
            let fixture = host.view().normal_staged_fixture().expect("active world");
            let actor = &fixture.world.actors[0];
            if let NormalWorldActorAnimation::Attack { attack, .. } = actor.animation {
                if attack == expected {
                    return seed;
                }
                break;
            }
            if !host.view().normal_world().unwrap().hero_health().is_alive() {
                break;
            }
        }
    }
    panic!("no bounded seed reached {expected:?} Zombie attack");
}

fn find_chilled_attack_seed() -> u32 {
    let seeds = std::iter::once(0x1234_5678u32).chain(0..256u32);
    for seed in seeds {
        let mut host = zombie_attack_host(seed, sim::OpeningSkill::IceBolt);
        let mut previous: Option<(AttackMode, i64, bool)> = None;
        for _ in 0..120 {
            let outcome = host.step_tick().expect("tick execution");
            if matches!(outcome, sim::TickOutcome::NoAdvance(_)) {
                break;
            }
            let fixture = host.view().normal_staged_fixture().expect("active world");
            let actor = fixture.world.actors[0].clone();
            if let NormalWorldActorAnimation::Attack { attack, .. } = actor.animation {
                if let Some((prev_attack, prev_clock, prev_chilled)) = previous
                    && prev_attack == attack
                    && prev_chilled
                    && actor.chilled_for_units > 0
                    && actor.action_clock_units - prev_clock == 500
                {
                    return seed;
                }
                previous = Some((
                    attack,
                    actor.action_clock_units,
                    actor.chilled_for_units > 0,
                ));
            } else {
                previous = None;
            }
            if !host.view().normal_world().unwrap().hero_health().is_alive() {
                break;
            }
        }
    }
    panic!("no bounded seed reached a chilled attack with exact 500-unit steps");
}

#[test]
fn staged_normal_world_actor_attack_maps_losslessly_to_timed_attack_v4() {
    let empty = NormalAnimationFacts::new();
    let mut host = zombie_attack_host(0x1234_5678, sim::OpeningSkill::FireBolt);

    let mut attacking = None;
    for _ in 0..20 {
        step_stepped(&mut host);
        let fixture = host.view().normal_staged_fixture().expect("active world");
        let actor = fixture.world.actors[0].clone();
        if let NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired,
        } = &actor.animation
            && *frame >= 1
        {
            attacking = Some((*attack, *frame, *frames_per_direction, *event_fired, actor));
            break;
        }
    }
    let (attack, frame, frames_per_direction, event_fired, world_actor) =
        attacking.expect("Zombie enters verified Attack mode with a non-zero frame");
    assert!(host.view().normal_world().unwrap().hero_health().is_alive());
    assert_eq!(
        world_actor.mode,
        MonsterMode::Attack {
            attack,
            event_fired
        }
    );
    assert_eq!(
        world_actor.animation,
        NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired
        }
    );
    assert!(frames_per_direction > 0);
    assert!(world_actor.action_clock_units > 0);

    let key = host.view().monster_key(MonsterId::new(1));
    let authoritative_view = host.view();
    let definition = authoritative_view
        .normal_world()
        .unwrap()
        .actor(MonsterId::new(1))
        .unwrap()
        .definition();
    let expected_timing = definition.attack_timing(attack);
    assert_eq!(expected_timing.frames_per_direction(), frames_per_direction);
    assert_eq!(expected_timing.fps_numerator(), 25);
    assert_eq!(expected_timing.fps_denominator(), 1);
    // The bounded Zombie1 row carries 16 frames per direction at 25 fps with
    // its verified event at frame 9 for both A1 and A2.
    assert_eq!(
        (frames_per_direction, expected_timing.event_frame()),
        (16, 9)
    );
    let expected_state = expected_timed_attack(&host, attack, world_actor.action_clock_units);
    assert_eq!(expected_state.validate(), Ok(()));
    assert_eq!(expected_state.frame, frame);
    assert_eq!(expected_state.event_fired, event_fired);
    assert_eq!(
        expected_state.frame_rate,
        api::TimedAttackFrameRate::new(25, 1).unwrap()
    );
    assert_eq!(
        expected_state.mode,
        match attack {
            AttackMode::A1 => api::TimedAttackMode::A1,
            AttackMode::A2 => api::TimedAttackMode::A2,
        }
    );
    assert_eq!(
        expected_state.action_clock_units,
        world_actor.action_clock_units
    );
    let expected_boundary = NormalActorAttackBoundary {
        attack,
        frame,
        frames_per_direction,
        event_fired,
        fps_numerator: expected_timing.fps_numerator(),
        fps_denominator: expected_timing.fps_denominator(),
        event_frame: expected_timing.event_frame(),
        action_clock_units: world_actor.action_clock_units,
    };

    let before = host_authority(&host);
    let inspection = host.inspect().expect("inspection maps verified Attack");
    assert_eq!(host_authority(&host), before);
    let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
        panic!("staged world must expose the grounded actor boundary");
    };
    let actor = &staged.actors[0];
    assert_eq!(actor.key, key);
    assert_eq!(
        actor.animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    assert_eq!(actor.attack, Some(expected_boundary));
    assert_eq!(
        actor.source_animation,
        NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired
        }
    );

    let projection = NormalProjectionView::try_new(host.view(), &empty).unwrap();
    assert_eq!(host_authority(&host), before);
    let projected_actor = projection
        .entities()
        .iter()
        .find(|(entity_key, _)| *entity_key == key)
        .expect("actor entity projected");
    assert_eq!(
        projected_actor.1.animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );

    let frame_out = host.publish_frame(&empty).expect("attack frame publishes");
    assert_eq!(host_authority(&host), before);
    assert_eq!(frame_out.header().schema, 5);
    assert_eq!(frame_out.header().schema, api::FRAME_SCHEMA_VERSION);
    assert_eq!(
        api::validate_header_shape(frame_out.header(), frame_out.is_keyframe()),
        Ok(())
    );
    let api::FrameBody::Keyframe(keyframe) = frame_out.body() else {
        panic!("first publication is a keyframe");
    };
    assert_eq!(
        api::validate_keyframe_shape(frame_out.header(), keyframe),
        Ok(())
    );
    let actor_id = keyframe
        .entities
        .iter()
        .find(|entity| entity.appearance == normal_actor_appearance(MonsterKind::Zombie1).unwrap())
        .expect("attacking actor entity published")
        .id;
    assert_eq!(
        keyframe
            .entities
            .iter()
            .find(|entity| entity.id == actor_id)
            .unwrap()
            .animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );
    let mut cursor = api::FrameCursor::new();
    cursor.apply(frame_out).unwrap();
    assert_eq!(
        cursor.entity(actor_id).unwrap().animation,
        api::ClientAnimation::TimedAttack(expected_state)
    );

    let checkpoint = host
        .export_presentation_checkpoint()
        .expect("timed attack checkpoint exports");
    checkpoint.validate().unwrap();
    let bundle = host
        .export_save_bundle()
        .expect("timed attack save bundle exports");
    bundle.validate().unwrap();
    assert_same_save(bundle.save(), &before.save);
    assert_eq!(host_authority(&host), before);
    let restored = sim::Game::load_normal_staged_save(
        before.save.clone(),
        normal_runtime().base_manifest(),
        normal_runtime().opening_manifest(),
        normal_runtime().encounter_manifest(),
    )
    .expect("authoritative restore at attack frame succeeds");
    assert_eq!(
        inspect_view(&restored.view()).unwrap().actors,
        inspection.actors
    );
    assert_ne!(
        world_actor.animation,
        NormalWorldActorAnimation::Unavailable {
            reason: NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand
        }
    );
}

#[test]
fn staged_actor_attack_a1_a2_lifecycle_event_threshold_completion_and_clock() {
    let empty = NormalAnimationFacts::new();
    for (mode, expected_frames, expected_event, first_event_clock, completion_ticks) in [
        (AttackMode::A1, 16, 9, 11_000, 20u64),
        (AttackMode::A2, 16, 9, 11_000, 20u64),
    ] {
        let seed = find_zombie_attack_seed(mode, sim::OpeningSkill::FireBolt);
        let mut host = zombie_attack_host(seed, sim::OpeningSkill::FireBolt);
        let mut cursor = api::FrameCursor::new();
        let mut clocks = Vec::new();
        let mut saw_event_clock = None;
        let mut attack_start_tick = None;
        let mut attack_end_tick = None;
        let mut previous_clock = None;
        let mut published = 0u64;
        for _ in 0..60 {
            step_stepped(&mut host);
            let tick = host.view().tick();
            let fixture = host.view().normal_staged_fixture().expect("active world");
            let actor = fixture.world.actors[0].clone();
            let before = host_authority(&host);
            let inspection = host.inspect().expect("inspection succeeds each tick");
            assert_eq!(host_authority(&host), before);
            let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
                panic!("staged boundary");
            };
            let boundary_actor = &staged.actors[0];
            match actor.animation {
                NormalWorldActorAnimation::Attack {
                    attack,
                    frame,
                    frames_per_direction,
                    event_fired,
                } => {
                    assert_eq!(attack, mode);
                    assert_eq!(frames_per_direction, expected_frames);
                    if attack_start_tick.is_none() {
                        attack_start_tick = Some(tick.get());
                    }
                    let expected = expected_timed_attack(&host, attack, actor.action_clock_units);
                    assert_eq!(expected.frame, frame);
                    assert_eq!(expected.event_fired, event_fired);
                    assert_eq!(expected.frames_per_direction, expected_frames);
                    assert_eq!(expected.event_frame, expected_event);
                    assert_eq!(
                        boundary_actor.animation,
                        api::ClientAnimation::TimedAttack(expected)
                    );
                    assert_eq!(
                        boundary_actor.attack.map(|timing| timing.attack),
                        Some(mode)
                    );
                    if let Some(previous) = previous_clock {
                        assert_eq!(actor.action_clock_units - previous, 1_000);
                    }
                    previous_clock = Some(actor.action_clock_units);
                    clocks.push(actor.action_clock_units);
                    if event_fired && saw_event_clock.is_none() {
                        saw_event_clock = Some(actor.action_clock_units);
                    }
                }
                NormalWorldActorAnimation::Unavailable { reason } => {
                    assert_eq!(
                        reason,
                        NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand
                    );
                    assert_eq!(
                        boundary_actor.animation,
                        api::ClientAnimation::Unavailable(
                            api::AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
                        )
                    );
                    if attack_start_tick.is_some() {
                        attack_end_tick = Some(tick.get());
                        break;
                    }
                }
            }
            let frame = host
                .publish_frame(&empty)
                .expect("attacking and normal actor frames publish");
            assert_eq!(host_authority(&host), before);
            assert_eq!(frame.header().schema, api::FRAME_SCHEMA_VERSION);
            api::validate_header_shape(frame.header(), frame.is_keyframe()).unwrap();
            match frame.body() {
                api::FrameBody::Keyframe(keyframe) => {
                    api::validate_keyframe_shape(frame.header(), keyframe).unwrap();
                }
                api::FrameBody::Delta(delta) => {
                    api::validate_delta_shape(frame.header(), delta).unwrap();
                }
            }
            cursor.apply(frame).unwrap();
            published += 1;
        }
        let start = attack_start_tick.expect("attack observed");
        let end = attack_end_tick.expect("attack completed into Normal mode");
        assert_eq!(end - start, completion_ticks);
        assert_eq!(
            clocks,
            (0..completion_ticks as i64)
                .map(|index| index * 1_000)
                .collect::<Vec<_>>()
        );
        // Last active tick is one tick before completion; event threshold is
        // reached at the first 1000-unit clock on/after the exact source event
        // threshold (9 * 30000 / 25 = 10800 units -> first reached at 11000).
        assert_eq!(
            clocks.last().copied(),
            Some((completion_ticks as i64 - 1) * 1_000)
        );
        assert_eq!(saw_event_clock, Some(first_event_clock));
        assert!(published >= completion_ticks);
        assert!(host.view().normal_world().unwrap().hero_health().is_alive());
    }
}

#[test]
fn chilled_actor_attack_preserves_exact_source_clock_units_and_frames() {
    let seed = find_chilled_attack_seed();
    let mut host = zombie_attack_host(seed, sim::OpeningSkill::IceBolt);
    let empty = NormalAnimationFacts::new();
    let mut cursor = api::FrameCursor::new();
    let actor_appearance = normal_actor_appearance(MonsterKind::Zombie1).unwrap();
    let mut previous: Option<(AttackMode, i64, bool)> = None;
    let mut saw_chilled_sub_tick_delta = false;
    let mut saw_non_multiple_clock = false;
    let mut chilled_attack_states = 0usize;
    let mut observed = false;
    for _ in 0..120 {
        let outcome = host.step_tick().expect("tick execution");
        if matches!(outcome, sim::TickOutcome::NoAdvance(_)) {
            break;
        }
        let fixture = host.view().normal_staged_fixture().expect("active world");
        let actor = fixture.world.actors[0].clone();
        let NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired,
        } = actor.animation
        else {
            previous = None;
            continue;
        };
        let before = host_authority(&host);
        let inspection = host.inspect().expect("chilled attack maps losslessly");
        assert_eq!(host_authority(&host), before);
        let NormalActorBoundary::StagedFixture(staged) = &inspection.actors else {
            panic!("staged boundary");
        };
        let expected = expected_timed_attack(&host, attack, actor.action_clock_units);
        assert_eq!(expected.frame, frame);
        assert_eq!(expected.event_fired, event_fired);
        assert_eq!(expected.frames_per_direction, frames_per_direction);
        assert_eq!(
            staged.actors[0].animation,
            api::ClientAnimation::TimedAttack(expected)
        );
        if actor.chilled_for_units > 0 {
            chilled_attack_states += 1;
            if actor.action_clock_units % 1_000 != 0 {
                saw_non_multiple_clock = true;
            }
        }
        if let Some((previous_attack, previous_clock, previous_chilled)) = previous
            && previous_attack == attack
            && previous_chilled
            && actor.chilled_for_units > 0
        {
            assert_eq!(actor.action_clock_units - previous_clock, 500);
            saw_chilled_sub_tick_delta = true;
        }
        previous = Some((
            attack,
            actor.action_clock_units,
            actor.chilled_for_units > 0,
        ));
        let frame_out = host
            .publish_frame(&empty)
            .expect("chilled attack publishes");
        assert_eq!(host_authority(&host), before);
        match frame_out.body() {
            api::FrameBody::Keyframe(keyframe) => {
                api::validate_keyframe_shape(frame_out.header(), keyframe).unwrap();
            }
            api::FrameBody::Delta(delta) => {
                api::validate_delta_shape(frame_out.header(), delta).unwrap();
            }
        }
        cursor.apply(frame_out).unwrap();
        assert_eq!(
            cursor
                .entities()
                .find(|entity| entity.appearance == actor_appearance)
                .unwrap()
                .animation,
            api::ClientAnimation::TimedAttack(expected)
        );
        if saw_chilled_sub_tick_delta && chilled_attack_states >= 4 {
            observed = true;
            break;
        }
    }
    assert!(observed, "chilled attack states observed and projected");
    assert!(chilled_attack_states > 0, "chilled attack observed");
    assert!(
        saw_chilled_sub_tick_delta,
        "chilled source clock advanced by exact 500 units/tick, not a fixed tick duration"
    );
    assert!(saw_non_multiple_clock);
}
