//! Verified Normal-mode controller movement integration tests.
//!
//! Exercises only public production APIs (`Game::new_normal`, `apply_commands`,
//! `apply_between_tick_commands`, `step_tick`, `step_tick_with_movement_modifiers`,
//! `export_save`, `load_normal_save`, `GameView` projections, `d2s_sim::movement`)
//! against content manifests produced through the real `d2s-content` importer
//! from pinned-layout synthetic wiki pages (no ambient filesystem or reference
//! source is read during gameplay).

use d2s_content::{
    ContentManifest, ImportOptions, MemoryInputProvider, REFERENCE_BUILD, REFERENCE_COMMIT,
    REFERENCE_KIT_ID, REFERENCE_KIT_SHA256, REFERENCE_PRODUCT, import_content_text, sha256_hex,
};
use d2s_model::geometry::{MAX_WORLD_COORD_RAW, UnitVector, WorldPoint, WorldVector};
use d2s_model::{
    ClientCommand, CommandEnvelope, CommandId, CommandLedger, GenerationId, MAX_SAFE_INTEGER,
    SaveIdentity, SaveState, SaveStateHeader, SessionId, Tick,
};
use d2s_sim::SimError;
use d2s_sim::command::{CommandRejectKind, command_name};
use d2s_sim::game::{
    Game, GameInit, GameInitError, GameModeKind, NormalGameInit, NormalUnsupportedMechanism,
    PlayState, StepReport, TickOutcome,
};
use d2s_sim::host::HostFrameAccumulator;
use d2s_sim::ids::FoeId;
use d2s_sim::movement::{
    AnalogMagnitude, HERO_SPEED_PER_TICK_RAW, HeroMovement, MotionStage, MovementError,
    MovementModifier, UnsupportedMovement,
};
use d2s_sim::projection::{
    AnimationProjection, ProjectionField, ProjectionUnavailable, UiProjectionScreen, WorldFacing,
    WorldPosition,
};
use d2s_sim::save::{ResumeSupport, SaveError, SimSavePayload};
use d2s_sim::synthetic::{FoeState, Health, SyntheticRules};
use serde_json::{Value, json};

const BASE_ATTR_URI: &str = "test/wiki/attributes/index.html";
const BASE_SKILLS_URI: &str = "test/wiki/skill-systems/index.html";
const BASE_RUN_URI: &str = "test/wiki/a-run/index.html";
const OPENING_ATTR_URI: &str = "test/wiki/opening/attributes/index.html";
const OPENING_STATS_URI: &str = "test/wiki/opening/stats/index.html";
const OPENING_INDEX_URI: &str = "test/wiki/opening/skills/index.html";
const OPENING_FIRE_URI: &str = "test/wiki/opening/fire-bolt/index.html";
const OPENING_CHARGED_URI: &str = "test/wiki/opening/charged-bolt/index.html";
const OPENING_ICE_URI: &str = "test/wiki/opening/ice-bolt/index.html";

fn reference_value() -> Value {
    json!({
        "product": REFERENCE_PRODUCT,
        "build": REFERENCE_BUILD,
        "commit": REFERENCE_COMMIT,
        "kit_id": REFERENCE_KIT_ID,
        "kit_sha256": REFERENCE_KIT_SHA256,
    })
}

fn wiki_build_footer(build: &str, commit: &str) -> String {
    format!(
        "<p class=\"wiki-build quiet\"><span data-in=\"en\">From the game’s code as of build</span> {build} ·{commit}.</p>"
    )
}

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

fn source_spec(id: &str, uri: &str, bytes: &[u8]) -> Value {
    json!({
        "id": id,
        "kind": "wiki-html",
        "uri": uri,
        "sha256": sha256_hex(bytes),
        "bytes": bytes.len(),
    })
}

fn base_manifest() -> ContentManifest {
    let attributes = base_attributes_page();
    let skills = base_skill_systems_page();
    let run = base_a_run_page();
    let mut provider = MemoryInputProvider::new();
    provider.insert_wiki_html(BASE_ATTR_URI, attributes.as_bytes().to_vec());
    provider.insert_wiki_html(BASE_SKILLS_URI, skills.as_bytes().to_vec());
    provider.insert_wiki_html(BASE_RUN_URI, run.as_bytes().to_vec());
    let input = json!({
        "schema": "d2rust.content-input/1",
        "mode": "normalize",
        "description": "Synthetic pinned-layout Normal controller base manifest.",
        "reference": reference_value(),
        "require_build_match": true,
        "sources": [
            source_spec("wiki.attributes", BASE_ATTR_URI, attributes.as_bytes()),
            source_spec("wiki.skill-systems", BASE_SKILLS_URI, skills.as_bytes()),
            source_spec("wiki.a-run", BASE_RUN_URI, run.as_bytes()),
        ],
        "records": [
            {"id":"run.first_hand","type":"run.first_hand","extractor":"wiki.run.first_hand","sources":["wiki.skill-systems","wiki.a-run"]},
            {"id":"run.initial_skills","type":"run.initial_skills","extractor":"wiki.run.initial_skills","sources":["wiki.skill-systems","wiki.a-run"]},
            {"id":"sorceress.base_attributes","type":"class.base_attributes","extractor":"wiki.class_table.attributes","sources":["wiki.attributes"],"args":{"class_id":"sorceress"}},
            {"id":"sorceress.starting_life","type":"class.starting_life","extractor":"wiki.class_table.starting_life","sources":["wiki.attributes"],"args":{"class_id":"sorceress"}}
        ]
    })
    .to_string();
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
    let input = json!({
        "schema": "d2rust.content-input/1",
        "mode": "normalize",
        "description": "Synthetic pinned-layout Sorceress opening manifest for Normal controller tests.",
        "reference": reference_value(),
        "require_build_match": true,
        "sources": [
            source_spec("wiki.attributes", OPENING_ATTR_URI, attributes.as_bytes()),
            source_spec("wiki.stats", OPENING_STATS_URI, stats.as_bytes()),
            source_spec("wiki.sorceress-skills", OPENING_INDEX_URI, index.as_bytes()),
            source_spec("wiki.fire-bolt", OPENING_FIRE_URI, fire.as_bytes()),
            source_spec("wiki.charged-bolt", OPENING_CHARGED_URI, charged.as_bytes()),
            source_spec("wiki.ice-bolt", OPENING_ICE_URI, ice.as_bytes()),
        ],
        "records": [
            {"id":"sorceress.initial_mana","type":"class.initial_mana","extractor":"wiki.class_table.initial_mana","sources":["wiki.attributes","wiki.stats"],"args":{"class_id":"sorceress"}},
            {"id":"sorceress.opening_skills","type":"class.opening_skills","extractor":"wiki.skill_pages.opening_skills","sources":["wiki.sorceress-skills","wiki.fire-bolt","wiki.charged-bolt","wiki.ice-bolt"],"args":{"class_id":"sorceress"}}
        ]
    })
    .to_string();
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

fn session(raw: u64) -> SessionId {
    SessionId::new(raw).unwrap()
}

fn generation(raw: u32) -> GenerationId {
    GenerationId::new(raw)
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).unwrap()
}

fn normal_game(seed: u32) -> Game {
    let (base, opening) = (base_manifest(), opening_manifest());
    Game::new_normal(
        NormalGameInit::fresh_start(seed, session(42)),
        &base,
        &opening,
    )
    .expect("verified Normal game")
}

fn normal_game_with_generation(seed: u32, generation_id: GenerationId) -> Game {
    let (base, opening) = (base_manifest(), opening_manifest());
    Game::new_normal(
        NormalGameInit::new(session(42), generation_id, d2s_sim::ids::RunSeed::new(seed)),
        &base,
        &opening,
    )
    .expect("verified Normal game")
}

fn synthetic_game() -> Game {
    Game::new(GameInit::synthetic(0x1234_5678, session(7))).expect("synthetic game")
}

fn envelope(game: &Game, id: u64, seq: u32, payload: ClientCommand) -> CommandEnvelope {
    CommandEnvelope::new(
        CommandId::new(id).unwrap(),
        game.view().session_id(),
        game.view().generation_id(),
        game.view().next_tick().unwrap(),
        seq,
        None,
        payload,
    )
    .unwrap()
}

fn admit(game: &mut Game, id: u64, seq: u32, payload: ClientCommand) {
    game.apply_commands(vec![envelope(game, id, seq, payload)])
        .expect("admission");
}

fn step_ok(game: &mut Game) -> StepReport {
    match game.step_tick().unwrap() {
        TickOutcome::Stepped(report) => report,
        TickOutcome::NoAdvance(no_advance) => panic!("expected Stepped, got {no_advance:?}"),
    }
}

fn pick_first(game: &mut Game, index: u8) {
    let seq = game.view().next_expected_seq().unwrap();
    admit(
        game,
        u64::from(index) + 100,
        seq,
        ClientCommand::PickCard { index },
    );
    let outcome = game.apply_between_tick_commands().unwrap();
    assert_eq!(outcome.applied.len(), 1);
    assert!(matches!(outcome.state, PlayState::Playing));
    assert!(game.view().pending_command_count() == 0);
}

fn normal_position(game: &Game) -> WorldPoint {
    game.view()
        .normal()
        .expect("normal state")
        .movement
        .position()
}

fn envelope_with_ui(
    game: &Game,
    id: u64,
    seq: u32,
    expected_ui_revision: Option<u64>,
    payload: ClientCommand,
) -> CommandEnvelope {
    CommandEnvelope::new(
        CommandId::new(id).unwrap(),
        game.view().session_id(),
        game.view().generation_id(),
        game.view().next_tick().unwrap(),
        seq,
        expected_ui_revision,
        payload,
    )
    .unwrap()
}

fn rebuild_header(
    save: &SaveState<SimSavePayload>,
    pending: Vec<CommandEnvelope>,
    ledger: CommandLedger,
    ui_revision: u64,
) -> SaveState<SimSavePayload> {
    let (header, payload) = save.clone().into_parts();
    let identity = SaveIdentity::new(
        header.session(),
        header.generation(),
        header.tick(),
        ui_revision,
    )
    .unwrap();
    let new_header = SaveStateHeader::new(
        header.schema_version(),
        header.content_version().clone(),
        identity,
        ResumeSupport::Resumable,
        pending,
        ledger,
        header.presentation_slots().clone(),
    )
    .unwrap();
    SaveState::new(new_header, payload)
}

fn dead_normal_game(base: &ContentManifest, opening: &ContentManifest, seed: u32) -> Game {
    let game = Game::new_normal(
        NormalGameInit::fresh_start(seed, session(42)),
        base,
        opening,
    )
    .unwrap();
    let (header, mut payload) = game.export_save().unwrap().into_parts();
    let mut dead = Health::full(80).unwrap();
    dead.apply_damage(80);
    assert_eq!(dead.current(), 0);
    payload.hero.health = dead;
    Game::load_normal_save(SaveState::new(header, payload), base, opening).unwrap()
}

fn assert_json_safe_integers(value: &Value) {
    match value {
        Value::Number(number) => {
            let raw = number
                .as_i64()
                .map(|v| v.unsigned_abs())
                .or_else(|| number.as_u64())
                .unwrap_or_else(|| panic!("unsafe or non-integer number {number}"));
            assert!(
                raw <= MAX_SAFE_INTEGER,
                "number {number} exceeds safe integer"
            );
        }
        Value::Object(map) => {
            for item in map.values() {
                assert_json_safe_integers(item);
            }
        }
        Value::Array(items) => {
            for item in items {
                assert_json_safe_integers(item);
            }
        }
        Value::String(_) | Value::Bool(_) | Value::Null => {}
    }
}

#[test]
fn new_normal_constructor_has_verified_starting_pose_health_profile_and_projection() {
    let base = base_manifest();
    let opening = opening_manifest();
    let mut game = Game::new_normal(
        NormalGameInit::fresh_start(0x1234_5678, session(42)),
        &base,
        &opening,
    )
    .expect("normal game");
    let view = game.view();
    assert_eq!(view.mode(), GameModeKind::Normal);
    assert!(view.is_normal());
    assert!(view.synthetic_rules().is_none());
    assert!(view.rules().is_none());
    assert!(view.content_verified());
    assert_eq!(
        view.content_version(),
        &d2s_model::ContentVersion::new(format!("d2rust.content/1:{}", base.content_hash()))
            .unwrap()
    );
    let normal = view.normal().expect("normal substate");
    assert_eq!(normal.movement, HeroMovement::INITIAL);
    assert_eq!(normal.movement.position(), WorldPoint::ZERO);
    assert_eq!(normal.movement.facing(), UnitVector::EAST);
    assert_eq!(normal.movement.stage(), MotionStage::Idle);
    assert_eq!(normal.profile.max_life, 80);
    assert_eq!(normal.profile.max_mana, 35);
    assert_eq!(normal.profile.regular_cast_mana_cost, 0);
    assert_eq!(normal.profile.starting_energy, 35);
    assert_eq!(normal.mana_current, 35);
    assert_eq!(normal.mana_max, 35);
    assert_eq!(normal.level, 1);
    assert_eq!(normal.run_gold, 0);
    assert_eq!(normal.kills, 0);
    assert!(normal.validate().is_ok());

    let hero = view.hero();
    assert_eq!(hero.health.current(), 80);
    assert_eq!(hero.health.max(), 80);
    assert_eq!(hero.attributes.unwrap().strength, 10);
    assert_eq!(hero.attributes.unwrap().dexterity, 25);
    assert_eq!(hero.attributes.unwrap().vitality, 10);
    assert_eq!(hero.attributes.unwrap().energy, 35);
    assert_eq!(hero.currency, 0);
    assert_eq!(hero.xp, 0);
    assert_eq!(hero.pending_level_ups, 0);
    assert!(hero.action.is_none());

    // Projection exposes genuine world position/facing, typed-unavailable
    // animation, and real Normal HUD facts.
    let projection = view.hero_projection();
    assert_eq!(
        projection.position,
        ProjectionField::<WorldPosition>::Available(WorldPoint::ZERO)
    );
    assert_eq!(
        projection.facing,
        ProjectionField::<WorldFacing>::Available(UnitVector::EAST)
    );
    assert_eq!(
        projection.animation,
        ProjectionField::<AnimationProjection>::Unavailable(
            ProjectionUnavailable::AnimationStateNotModelled
        )
    );
    assert_eq!(projection.pending_level_ups, 0);
    let ui = view.ui_projection();
    let UiProjectionScreen::Hud(hud) = ui.screen else {
        panic!("normal start must project HUD");
    };
    assert_eq!(hud.life, 80);
    assert_eq!(hud.max_life, 80);
    assert_eq!(hud.mana.value(), Some(35));
    assert_eq!(hud.max_mana.value(), Some(35));
    assert_eq!(hud.level.value(), Some(1));
    assert_eq!(hud.experience.value(), Some(0));
    assert_eq!(hud.experience_to_next.value(), Some(5));
    assert_eq!(hud.gold.value(), Some(0));
    assert_eq!(hud.kills.value(), Some(0));
    assert_eq!(hud.elapsed_ticks, 0);
    assert!(view.foes().next().is_none());
    assert!(view.pending_pickups() == 0);
    assert!(view.pending_timers() == 0);
    assert!(
        view.unsupported_normal_mechanisms()
            .contains(&NormalUnsupportedMechanism::ActorUpdate)
    );
    assert!(
        view.unsupported_normal_mechanisms()
            .contains(&NormalUnsupportedMechanism::AnimationProfile)
    );
    // Only the hero entity is projected (no fabricated foe or clip).
    let mut visited = Vec::new();
    view.visit_entity_projections(&mut |key, entity| visited.push((key, entity)));
    assert_eq!(visited.len(), 1);
    assert_eq!(visited[0].1.position().value(), Some(WorldPoint::ZERO));

    // Synthetic mode stays explicitly synthetic and its pose fields remain typed unavailable.
    let synthetic = synthetic_game();
    assert_eq!(synthetic.view().mode(), GameModeKind::Synthetic);
    assert!(synthetic.view().normal().is_none());
    assert!(synthetic.view().synthetic_rules().is_some());
    assert!(synthetic.view().rules().is_some());
    // Normal foe projection cannot read the synthetic rules placeholder even if a
    // caller passes a synthetic FoeState; eligibility is explicitly false.
    let fake_foe = FoeState {
        id: FoeId::new(1),
        health: Health::full(10).unwrap(),
        distance: 10,
    };
    assert!(!game.view().foe_projection(&fake_foe).target_eligible);
    assert_eq!(
        synthetic
            .view()
            .hero_projection()
            .position
            .unavailable_reason(),
        Some(ProjectionUnavailable::PositionNotModelled)
    );
    assert_eq!(
        synthetic
            .view()
            .hero_projection()
            .facing
            .unavailable_reason(),
        Some(ProjectionUnavailable::FacingNotModelled)
    );

    // Invalid/mismatched content construction fails typed and does not create a game.
    assert!(matches!(
        Game::new_normal(NormalGameInit::fresh_start(1, session(42)), &base, &base,),
        Err(GameInitError::Content(_))
    ));
    assert!(matches!(
        Game::new_normal(
            NormalGameInit::fresh_start(1, session(42)),
            &opening,
            &opening,
        ),
        Err(GameInitError::Content(_))
    ));
    // Mutating the game after failed construction is still the same valid fresh game.
    step_ok(&mut game);
    assert_eq!(game.view().tick(), tick(1));
    assert_eq!(game.view().gameplay_draws(), 3);
}

#[test]
fn opening_hand_at_tick1_uses_three_draws_and_between_tick_pick_does_not_advance() {
    let mut game = normal_game(0);
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(1));
    let PlayState::LevelUp(level) = &report.post_state else {
        panic!("opening hand must open at end of tick 1");
    };
    assert_eq!(level.offer_tick, tick(1));
    assert_eq!(
        level.cards,
        vec![
            d2s_sim::opening::Card::new(d2s_sim::opening::OpeningSkill::FireBolt),
            d2s_sim::opening::Card::new(d2s_sim::opening::OpeningSkill::ChargedBolt),
            d2s_sim::opening::Card::new(d2s_sim::opening::OpeningSkill::IceBolt),
        ]
    );
    assert!(report.events.iter().any(|event| matches!(
        event,
        d2s_sim::SimEvent::OfferOpened { offer_tick, cards, .. }
            if *offer_tick == tick(1) && cards.len() == 3
    )));
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(normal_position(&game), WorldPoint::ZERO);
    assert!(matches!(
        game.view().ui_projection().screen,
        UiProjectionScreen::LevelUp(_)
    ));

    // Between-tick opening pick returns to Playing without advancing time/RNG.
    admit(&mut game, 1, 0, ClientCommand::PickCard { index: 1 });
    let between = game.apply_between_tick_commands().unwrap();
    assert_eq!(between.tick, tick(1));
    assert_eq!(between.applied, vec![CommandId::new(1).unwrap()]);
    assert!(matches!(between.state, PlayState::Playing));
    assert_eq!(game.view().tick(), tick(1));
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(normal_position(&game), WorldPoint::ZERO);
    assert_eq!(
        game.view().hero().action.as_ref().unwrap().skill,
        d2s_sim::opening::OpeningSkill::ChargedBolt
    );
    assert_eq!(
        game.view()
            .hero()
            .action
            .as_ref()
            .unwrap()
            .cooldown
            .remaining_units(),
        0
    );

    // Following tick remains HUD Playing; no synthetic cast/cooldown/RNG happens.
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(2));
    assert!(matches!(report.post_state, PlayState::Playing));
    assert_eq!(game.view().gameplay_draws(), 3);
    assert_eq!(normal_position(&game), WorldPoint::ZERO);
    assert_eq!(
        game.view()
            .hero()
            .action
            .as_ref()
            .unwrap()
            .cooldown
            .remaining_units(),
        0
    );
    let UiProjectionScreen::Hud(hud) = game.view().ui_projection().screen else {
        panic!("post-pick tick should project HUD");
    };
    assert_eq!(hud.mana.value(), Some(35));
    assert_eq!(hud.max_mana.value(), Some(35));
    assert_eq!(hud.level.value(), Some(1));
    assert_eq!(hud.experience.value(), Some(0));
    assert_eq!(hud.gold.value(), Some(0));
    assert_eq!(hud.kills.value(), Some(0));
    assert_eq!(hud.elapsed_ticks, 2);
}

#[test]
fn cardinal_and_diagonal_movement_after_between_tick_pick_and_stop() {
    let mut game = normal_game(0);
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(1));
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    let view = game.view();
    let normal = view.normal().unwrap();
    assert_eq!(normal.movement.facing(), UnitVector::EAST);
    assert_eq!(
        normal.movement.stage(),
        MotionStage::Direction(UnitVector::EAST)
    );
    assert!(matches!(game.view().state(), PlayState::LevelUp(_)));
    let hero_projection = game.view().hero_projection();
    assert_eq!(
        hero_projection.position,
        ProjectionField::<WorldPosition>::Available(
            WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW, 0).unwrap()
        )
    );
    assert_eq!(
        hero_projection.facing,
        ProjectionField::<WorldFacing>::Available(UnitVector::EAST)
    );
    assert_eq!(
        hero_projection.animation.unavailable_reason(),
        Some(ProjectionUnavailable::AnimationStateNotModelled)
    );

    pick_first(&mut game, 0);
    // KeepCurrent with no new command preserves the active direction stage.
    for expected_tick in 2..=10u64 {
        let report = step_ok(&mut game);
        assert_eq!(report.tick, tick(expected_tick));
        assert!(matches!(report.post_state, PlayState::Playing));
        let x = i32::try_from(expected_tick).unwrap() * HERO_SPEED_PER_TICK_RAW;
        assert_eq!(
            normal_position(&game),
            WorldPoint::from_raw(x, 0).unwrap(),
            "tick {expected_tick}"
        );
    }
    // Stop preserves position and previous facing, clearing the active stage.
    admit(&mut game, 2, 0, ClientCommand::stop_movement());
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(11));
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(10 * HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    assert_eq!(
        game.view().normal().unwrap().movement.facing(),
        UnitVector::EAST
    );
    assert_eq!(
        game.view().normal().unwrap().movement.stage(),
        MotionStage::Idle
    );
    // Further idle ticks keep position/facing.
    let _ = step_ok(&mut game);
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(10 * HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );

    // Diagonal keyboard direction is normalized without excess speed and moves
    // (231_704, 231_704) raw per tick; active stage is retained across ticks.
    let mut diagonal_game = normal_game(0);
    admit(
        &mut diagonal_game,
        1,
        0,
        ClientCommand::move_direction(65_536, 65_536).unwrap(),
    );
    let report = step_ok(&mut diagonal_game);
    assert_eq!(report.tick, tick(1));
    assert_eq!(
        normal_position(&diagonal_game),
        WorldPoint::from_raw(231_704, 231_704).unwrap()
    );
    let expected_facing = UnitVector::normalize(WorldVector::from_units(1, 1).unwrap()).unwrap();
    assert_eq!(
        diagonal_game.view().normal().unwrap().movement.facing(),
        expected_facing
    );
    assert_eq!(
        diagonal_game.view().normal().unwrap().movement.stage(),
        MotionStage::Direction(expected_facing)
    );
    pick_first(&mut diagonal_game, 2);
    let _ = step_ok(&mut diagonal_game);
    assert_eq!(
        normal_position(&diagonal_game),
        WorldPoint::from_raw(2 * 231_704, 2 * 231_704).unwrap()
    );
    let step_used = WorldVector::from_raw(231_704, 231_704).unwrap();
    assert!(step_used.length_squared() <= (HERO_SPEED_PER_TICK_RAW as u128).pow(2));
}

#[test]
fn walk_to_100_stops_at_95_and_analog_half_preserves_magnitude() {
    let mut game = normal_game(0);
    admit(
        &mut game,
        1,
        0,
        ClientCommand::walk_to(100 * 65_536, 0).unwrap(),
    );
    step_ok(&mut game);
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(5 * 65_536, 0).unwrap()
    );
    assert_eq!(
        game.view().normal().unwrap().movement.stage(),
        MotionStage::WalkTo(WorldPoint::from_raw(100 * 65_536, 0).unwrap())
    );
    pick_first(&mut game, 0);
    for _ in 0..18 {
        step_ok(&mut game);
    }
    assert_eq!(game.view().tick(), tick(19));
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(95 * 65_536, 0).unwrap()
    );
    assert_eq!(
        game.view().normal().unwrap().movement.stage(),
        MotionStage::Idle
    );
    assert_eq!(
        game.view().normal().unwrap().movement.facing(),
        UnitVector::EAST
    );
    // No snap to the clicked point on later ticks.
    let _ = step_ok(&mut game);
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(95 * 65_536, 0).unwrap()
    );

    // Half-stick east: exactly 2.5 units (163_840 raw) per tick, not full speed.
    let mut analog = normal_game(0);
    admit(
        &mut analog,
        1,
        0,
        ClientCommand::move_analog(32_768, 0).unwrap(),
    );
    step_ok(&mut analog);
    assert_eq!(
        normal_position(&analog),
        WorldPoint::from_raw(163_840, 0).unwrap()
    );
    assert_ne!(
        normal_position(&analog),
        WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    let view = analog.view();
    let normal = view.normal().unwrap();
    assert_eq!(normal.movement.facing(), UnitVector::EAST);
    assert_eq!(
        normal.movement.stage(),
        MotionStage::Analog {
            direction: UnitVector::EAST,
            magnitude: d2s_sim::movement::AnalogMagnitude::from_raw(32_768).unwrap(),
        }
    );
    pick_first(&mut analog, 1);
    let _ = step_ok(&mut analog);
    assert_eq!(
        normal_position(&analog),
        WorldPoint::from_raw(327_680, 0).unwrap()
    );
    // Zero analog has Stop semantics: retains position/facing, clears stage.
    admit(&mut analog, 2, 0, ClientCommand::move_analog(0, 0).unwrap());
    let _ = step_ok(&mut analog);
    assert_eq!(
        normal_position(&analog),
        WorldPoint::from_raw(327_680, 0).unwrap()
    );
    assert_eq!(
        analog.view().normal().unwrap().movement.facing(),
        UnitVector::EAST
    );
    assert_eq!(
        analog.view().normal().unwrap().movement.stage(),
        MotionStage::Idle
    );
}

#[test]
fn invalid_movement_values_and_state_inconsistent_commands_reject_without_autocommit() {
    let mut game = normal_game(0);
    let baseline = game.export_save().unwrap();
    let cases = [
        (
            "move_direction",
            ClientCommand::MoveDirection { x: 32_768, y: 0 },
            MovementError::PartialDirection,
        ),
        (
            "move_direction",
            ClientCommand::MoveDirection { x: 0, y: 0 },
            MovementError::ZeroDirection,
        ),
        (
            "move_analog",
            ClientCommand::MoveAnalog { x: 65_537, y: 0 },
            MovementError::AnalogMagnitudeOutOfRange { raw: 65_537 },
        ),
        (
            "move_analog",
            ClientCommand::MoveAnalog { x: 65_536, y: 512 },
            MovementError::AnalogMagnitudeOutOfRange { raw: 65_537 },
        ),
    ];
    for (index, (name, payload, expected_error)) in cases.into_iter().enumerate() {
        assert_eq!(command_name(&payload), name);
        let id = u64::try_from(index).unwrap() + 1;
        let rejection = game
            .apply_commands(vec![envelope(&game, id, 0, payload)])
            .unwrap_err();
        assert_eq!(rejection.reasons.len(), 1);
        assert_eq!(
            rejection.reasons[0].kind,
            CommandRejectKind::InvalidMovement {
                command: name,
                error: expected_error,
            }
        );
        assert_eq!(game.export_save().unwrap(), baseline);
        assert_eq!(game.view().pending_command_count(), 0);
        assert!(
            !game
                .view()
                .command_ledger()
                .contains_command_id(CommandId::new(id).unwrap())
        );
        assert_eq!(normal_position(&game), WorldPoint::ZERO);
        assert_eq!(
            game.view().normal().unwrap().movement.facing(),
            UnitVector::EAST
        );
    }

    // Canonical command names cover all versioned movement variants.
    assert_eq!(
        command_name(&ClientCommand::MoveDirection { x: 65_536, y: 0 }),
        "move_direction"
    );
    assert_eq!(
        command_name(&ClientCommand::MoveAnalog { x: 32_768, y: 0 }),
        "move_analog"
    );
    assert_eq!(
        command_name(&ClientCommand::WalkTo { x: 1, y: 2 }),
        "walk_to"
    );
    assert_eq!(command_name(&ClientCommand::StopMovement), "stop_movement");

    // Movement commands are not valid in the explicit synthetic mode.
    let mut synthetic = synthetic_game();
    let synthetic_before = synthetic.export_save().unwrap();
    let rejection = synthetic
        .apply_commands(vec![envelope(
            &synthetic,
            1,
            0,
            ClientCommand::move_direction(65_536, 0).unwrap(),
        )])
        .unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "synthetic",
        }
    );
    assert_eq!(synthetic.export_save().unwrap(), synthetic_before);

    // Movement is rejected while paused or during the opening level-up modal.
    game.pause().unwrap();
    let paused_baseline = game.export_save().unwrap();
    let rejection = game
        .apply_commands(vec![envelope(
            &game,
            10,
            0,
            ClientCommand::move_direction(65_536, 0).unwrap(),
        )])
        .unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "paused",
        }
    ));
    assert_eq!(game.export_save().unwrap(), paused_baseline);
    game.resume().unwrap();
    step_ok(&mut game); // tick 1 opens LevelUp
    let levelup_baseline = game.export_save().unwrap();
    let rejection = game
        .apply_commands(vec![envelope(&game, 11, 0, ClientCommand::stop_movement())])
        .unwrap_err();
    assert!(matches!(
        rejection.reasons[0].kind,
        CommandRejectKind::StateInconsistent {
            command: "stop_movement",
            state: "level_up_opening",
        }
    ));
    assert_eq!(game.export_save().unwrap(), levelup_baseline);

    // Per-tick sequence order and all-or-nothing duplicate id admission.
    let mut ordered = normal_game(0);
    admit(
        &mut ordered,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let valid_second = envelope(&ordered, 2, 1, ClientCommand::stop_movement());
    let duplicate = envelope(
        &ordered,
        1,
        2,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let rejection = ordered
        .apply_commands(vec![valid_second.clone(), duplicate])
        .unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        CommandRejectKind::DuplicateCommandId
    );
    assert_eq!(ordered.view().pending_command_count(), 1);
    assert!(
        !ordered
            .view()
            .command_ledger()
            .contains_command_id(CommandId::new(2).unwrap())
    );
    assert_eq!(ordered.view().next_expected_seq(), Some(1));
    // Retry the valid second command with the correct order: last intent wins (Stop).
    ordered.apply_commands(vec![valid_second]).unwrap();
    step_ok(&mut ordered);
    assert_eq!(normal_position(&ordered), WorldPoint::ZERO);
    assert_eq!(
        ordered.view().normal().unwrap().movement.stage(),
        MotionStage::Idle
    );

    // Keyboard clears a pending click target; click target clears keyboard.
    let mut click_then_keyboard = normal_game(0);
    admit(
        &mut click_then_keyboard,
        1,
        0,
        ClientCommand::walk_to(100 * 65_536, 0).unwrap(),
    );
    admit(
        &mut click_then_keyboard,
        2,
        1,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut click_then_keyboard);
    assert_eq!(
        click_then_keyboard
            .view()
            .normal()
            .unwrap()
            .movement
            .stage(),
        MotionStage::Direction(UnitVector::EAST)
    );
    assert_eq!(
        click_then_keyboard
            .view()
            .normal()
            .unwrap()
            .movement
            .click_target(),
        None
    );

    let mut keyboard_then_click = normal_game(0);
    admit(
        &mut keyboard_then_click,
        1,
        0,
        ClientCommand::move_direction(0, 65_536).unwrap(),
    );
    admit(
        &mut keyboard_then_click,
        2,
        1,
        ClientCommand::walk_to(100 * 65_536, 0).unwrap(),
    );
    step_ok(&mut keyboard_then_click);
    assert_eq!(
        keyboard_then_click
            .view()
            .normal()
            .unwrap()
            .movement
            .stage(),
        MotionStage::WalkTo(WorldPoint::from_raw(100 * 65_536, 0).unwrap())
    );
    assert_eq!(
        keyboard_then_click
            .view()
            .normal()
            .unwrap()
            .movement
            .keyboard_direction(),
        None
    );
}

#[test]
fn pause_levelup_and_dead_are_no_advance_and_preserve_pose_rng_and_queue() {
    let mut game = normal_game(0);
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut game);
    assert!(matches!(game.view().state(), PlayState::LevelUp(_)));
    let level_baseline = game.export_save().unwrap();
    for with_modifiers in [false, true] {
        let outcome = if with_modifiers {
            game.step_tick_with_movement_modifiers(&[]).unwrap()
        } else {
            game.step_tick().unwrap()
        };
        assert!(matches!(outcome, TickOutcome::NoAdvance(_)));
        assert_eq!(game.export_save().unwrap(), level_baseline);
    }
    pick_first(&mut game, 0);

    // Admit a tick-2 movement command, then pause before stepping: paused ticks
    // are NoAdvance and leave the queued command/RNG/pose intact.
    let next_seq = game.view().next_expected_seq().unwrap();
    admit(
        &mut game,
        2,
        next_seq,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    game.pause().unwrap();
    let paused_baseline = game.export_save().unwrap();
    let outcome = game.step_tick().unwrap();
    assert!(matches!(outcome, TickOutcome::NoAdvance(_)));
    assert_eq!(game.export_save().unwrap(), paused_baseline);
    assert_eq!(game.view().pending_command_count(), 1);
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    assert_eq!(
        game.view().normal().unwrap().movement.facing(),
        UnitVector::EAST
    );
    assert_eq!(game.view().gameplay_draws(), 3);
    game.resume().unwrap();
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(2));
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(2 * HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    assert_eq!(game.view().pending_command_count(), 0);
    assert_eq!(game.view().gameplay_draws(), 3);

    // Dead state: loaded from an otherwise valid normal save with 0 life is a
    // NoAdvance stopped world (pose/facing/RNG/queue preserved).
    let (base, opening) = (base_manifest(), opening_manifest());
    let mut dead_game =
        Game::new_normal(NormalGameInit::fresh_start(0, session(42)), &base, &opening).unwrap();
    let (header, mut payload) = dead_game.export_save().unwrap().into_parts();
    let mut dead_health = Health::full(80).unwrap();
    dead_health.apply_damage(80);
    assert_eq!(dead_health.current(), 0);
    payload.hero.health = dead_health;
    dead_game = Game::load_normal_save(SaveState::new(header, payload), &base, &opening).unwrap();
    assert_eq!(dead_game.view().hero().health.current(), 0);
    let dead_baseline = dead_game.export_save().unwrap();
    let outcome = dead_game.step_tick().unwrap();
    assert!(matches!(outcome, TickOutcome::NoAdvance(_)));
    assert_eq!(dead_game.export_save().unwrap(), dead_baseline);
    let rejection = dead_game
        .apply_commands(vec![envelope(
            &dead_game,
            1,
            0,
            ClientCommand::move_direction(65_536, 0).unwrap(),
        )])
        .unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        CommandRejectKind::StateInconsistent {
            command: "move_direction",
            state: "dead",
        }
    );
    assert_eq!(dead_game.export_save().unwrap(), dead_baseline);
}

#[test]
fn active_speed_modifiers_reject_before_geometry_or_state_change_with_full_rollback() {
    let mut game = normal_game(0);
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let baseline = game.export_save().unwrap();
    let pose_before = game.view().normal().unwrap().movement;
    for modifier in MovementModifier::ALL {
        let error = game
            .step_tick_with_movement_modifiers(&[modifier])
            .unwrap_err();
        assert_eq!(
            error,
            SimError::Movement(MovementError::Unsupported(
                UnsupportedMovement::MovementModifier(modifier)
            ))
        );
        assert_eq!(game.export_save().unwrap(), baseline);
        assert_eq!(game.view().normal().unwrap().movement, pose_before);
        assert_eq!(normal_position(&game), WorldPoint::ZERO);
        assert_eq!(
            game.view().normal().unwrap().movement.facing(),
            UnitVector::EAST
        );
        assert_eq!(
            game.view().normal().unwrap().movement.stage(),
            MotionStage::Idle
        );
        assert_eq!(game.view().pending_command_count(), 1);
        assert_eq!(game.view().gameplay_draws(), 0);
        assert_eq!(game.view().tick(), Tick::INITIAL);
        assert!(
            game.view()
                .command_ledger()
                .contains_command_id(CommandId::new(1).unwrap())
        );
    }
    // Base profile with an empty modifier list still advances normally.
    let outcome = game.step_tick_with_movement_modifiers(&[]).unwrap();
    assert!(matches!(outcome, TickOutcome::Stepped(_)));
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    assert_eq!(game.view().gameplay_draws(), 3);
}

fn replace_save_header_ui_revision(
    save: &SaveState<SimSavePayload>,
    ui_revision: u64,
) -> SaveState<SimSavePayload> {
    let (header, payload) = save.clone().into_parts();
    let identity = SaveIdentity::new(
        header.session(),
        header.generation(),
        header.tick(),
        ui_revision,
    )
    .unwrap();
    let new_header = SaveStateHeader::new(
        header.schema_version(),
        header.content_version().clone(),
        identity,
        ResumeSupport::Resumable,
        header.pending_commands().to_vec(),
        header.command_ledger().clone(),
        header.presentation_slots().clone(),
    )
    .unwrap();
    SaveState::new(new_header, payload)
}

#[test]
fn world_bounds_and_post_hero_phase_errors_roll_back_the_whole_controller() {
    let (base, opening) = (base_manifest(), opening_manifest());

    // World-bounds error during the hero movement phase rolls back movement,
    // queued command, ledger, RNG, tick and UI revision. Tick zero must stay
    // the fresh INITIAL movement state, so build a reachable tick-1 Playing
    // state first, then place the hero one raw unit before the bounded edge.
    let mut base_game =
        Game::new_normal(NormalGameInit::fresh_start(0, session(42)), &base, &opening).unwrap();
    admit(
        &mut base_game,
        9,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut base_game);
    pick_first(&mut base_game, 0);
    let (header, mut payload) = base_game.export_save().unwrap().into_parts();
    let near_edge = WorldPoint::from_raw(MAX_WORLD_COORD_RAW - 1, 0).unwrap();
    let normal = payload.normal.as_mut().unwrap();
    normal.movement =
        HeroMovement::from_parts(near_edge, UnitVector::EAST, MotionStage::Idle).unwrap();
    let edge_save = SaveState::new(header, payload);
    let mut edge = Game::load_normal_save(edge_save, &base, &opening).unwrap();
    let seq = edge.view().next_expected_seq().unwrap();
    edge.apply_commands(vec![envelope(
        &edge,
        1,
        seq,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )])
    .unwrap();
    let baseline = edge.export_save().unwrap();
    let error = edge.step_tick().unwrap_err();
    assert_eq!(error, SimError::Movement(MovementError::Overflow));
    assert_eq!(edge.export_save().unwrap(), baseline);
    assert_eq!(normal_position(&edge), near_edge);
    assert_eq!(
        edge.view().normal().unwrap().movement.facing(),
        UnitVector::EAST
    );
    assert_eq!(edge.view().tick(), tick(1));
    assert_eq!(edge.view().gameplay_draws(), 3);
    assert_eq!(edge.view().pending_command_count(), 1);
    assert!(
        edge.view()
            .command_ledger()
            .contains_command_id(CommandId::new(1).unwrap())
    );

    // Error after the hero phase (UI revision overflow in the offer phase after
    // movement + RNG draws) rolls back position, RNG, queue, ledger and tick.
    let fresh =
        Game::new_normal(NormalGameInit::fresh_start(0, session(42)), &base, &opening).unwrap();
    let normal_save = fresh.export_save().unwrap();
    let max_ui_save = replace_save_header_ui_revision(&normal_save, MAX_SAFE_INTEGER);
    let mut max_ui = Game::load_normal_save(max_ui_save, &base, &opening).unwrap();
    assert_eq!(max_ui.view().ui_revision().get(), MAX_SAFE_INTEGER);
    admit(
        &mut max_ui,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let baseline = max_ui.export_save().unwrap();
    let error = max_ui.step_tick().unwrap_err();
    assert_eq!(error, SimError::UiRevisionOverflow);
    assert_eq!(max_ui.export_save().unwrap(), baseline);
    assert_eq!(normal_position(&max_ui), WorldPoint::ZERO);
    assert_eq!(max_ui.view().gameplay_draws(), 0);
    assert_eq!(max_ui.view().tick(), Tick::INITIAL);
    assert_eq!(max_ui.view().pending_command_count(), 1);
    assert!(matches!(max_ui.view().state(), PlayState::Playing));
    assert!(max_ui.view().normal().unwrap().movement.stage() == MotionStage::Idle);
    assert_eq!(max_ui.view().ui_revision().get(), MAX_SAFE_INTEGER);
}

#[test]
fn normal_save_roundtrip_preserves_mode_pose_intent_commands_and_dedup() {
    let (base, opening) = (base_manifest(), opening_manifest());
    let mut game = Game::new_normal(
        NormalGameInit::new(
            session(77),
            generation(5),
            d2s_sim::ids::RunSeed::new(0xABCD),
        ),
        &base,
        &opening,
    )
    .unwrap();
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut game);
    pick_first(&mut game, 0);
    let next_seq = game.view().next_expected_seq().unwrap();
    admit(
        &mut game,
        2,
        next_seq,
        ClientCommand::move_analog(32_768, 0).unwrap(),
    );
    let report = step_ok(&mut game);
    assert_eq!(report.tick, tick(2));
    assert_eq!(
        normal_position(&game),
        WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW + 163_840, 0).unwrap()
    );
    let expected_pose = game.view().normal().unwrap().movement;
    assert!(matches!(expected_pose.stage(), MotionStage::Analog { .. }));

    // Admit a pending movement command for tick 3 and save at tick 2.
    admit(
        &mut game,
        3,
        0,
        ClientCommand::walk_to(200 * 65_536, 50 * 65_536).unwrap(),
    );
    assert_eq!(game.view().pending_command_count(), 1);
    let save = game.export_save().unwrap();
    let json = serde_json::to_string(&save).unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_json_safe_integers(&value);
    assert!(value["state"].get("normal").is_some());
    assert!(value["state"].get("rules").is_none());
    assert_eq!(value["state"]["normal"]["schema_version"], json!(1));
    assert_eq!(
        value["state"]["normal"]["movement"]["schema_version"],
        json!(1)
    );
    assert!(value["state"]["normal"].get("status").is_none());
    assert!(value["state"]["normal"].get("modifiers").is_none());
    assert_eq!(value["state"]["normal"]["mana_current"], json!(35));
    assert_eq!(value["state"]["normal"]["mana_max"], json!(35));
    assert_eq!(value["state"]["normal"]["level"], json!(1));
    assert_eq!(value["state"]["normal"]["run_gold"], json!(0));
    assert_eq!(value["state"]["normal"]["kills"], json!(0));
    assert_eq!(
        value["state"]["normal"]["profile"]["attributes"],
        json!({"strength":10,"dexterity":25,"vitality":10,"energy":35})
    );
    let decoded: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, save);
    let mut loaded = Game::load_normal_save(decoded, &base, &opening).unwrap();
    assert_eq!(loaded.view().mode(), GameModeKind::Normal);
    assert_eq!(loaded.view().session_id(), session(77));
    assert_eq!(loaded.view().generation_id(), generation(5));
    assert_eq!(loaded.view().tick(), tick(2));
    assert_eq!(loaded.view().ui_revision(), game.view().ui_revision());
    assert_eq!(loaded.view().normal().unwrap().movement, expected_pose);
    assert_eq!(loaded.view().gameplay_draws(), 3);
    assert_eq!(loaded.view().pending_command_count(), 1);
    assert!(
        loaded
            .view()
            .command_ledger()
            .contains_command_id(CommandId::new(3).unwrap())
    );
    assert_eq!(loaded.view().next_expected_seq(), Some(1));
    assert_eq!(loaded.export_save().unwrap(), save);

    // Restored ledger rejects a duplicate id and wrong seq without mutation.
    let before_reject = loaded.export_save().unwrap();
    let duplicate = envelope(&loaded, 3, 1, ClientCommand::stop_movement());
    let rejection = loaded.apply_commands(vec![duplicate]).unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        CommandRejectKind::DuplicateCommandId
    );
    assert_eq!(loaded.export_save().unwrap(), before_reject);
    let wrong_seq = envelope(&loaded, 4, 2, ClientCommand::stop_movement());
    let rejection = loaded.apply_commands(vec![wrong_seq]).unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        CommandRejectKind::SequenceOrder {
            expected: 1,
            found: 2
        }
    );
    assert_eq!(loaded.export_save().unwrap(), before_reject);

    // Pending movement command executes after load exactly like the original.
    let _ = step_ok(&mut loaded);
    let _ = step_ok(&mut game);
    assert_eq!(loaded.export_save().unwrap(), game.export_save().unwrap());
    assert_eq!(loaded.view().tick(), tick(3));
    assert_eq!(
        loaded.view().normal().unwrap().movement,
        game.view().normal().unwrap().movement
    );
    // Restored per-tick cursor continues correctly for a new admitted intent.
    let receipt = loaded
        .apply_commands(vec![envelope(
            &loaded,
            4,
            0,
            ClientCommand::stop_movement(),
        )])
        .unwrap();
    assert_eq!(receipt.next_seq, Some(1));
    assert_eq!(loaded.view().next_expected_seq(), Some(1));

    // Mismatched mode loaders/reasons are typed, never silently coerced.
    assert!(matches!(
        Game::load_synthetic_save(save.clone()),
        Err(d2s_sim::SaveError::InvalidPayload { .. })
    ));
    assert!(matches!(
        Game::load_normal_save(save.clone(), &base, &base),
        Err(d2s_sim::SaveError::Content(_))
    ));
    let synthetic = synthetic_game().export_save().unwrap();
    let synthetic_json = serde_json::to_string(&synthetic).unwrap();
    let synthetic_value: Value = serde_json::from_str(&synthetic_json).unwrap();
    assert!(synthetic_value["state"].get("rules").is_some());
    assert!(synthetic_value["state"].get("normal").is_none());
    assert!(matches!(
        Game::load_normal_save(synthetic.clone(), &base, &opening),
        Err(d2s_sim::SaveError::InvalidPayload { .. })
    ));
    let synthetic_roundtrip: SaveState<SimSavePayload> =
        serde_json::from_str(&synthetic_json).unwrap();
    let loaded_synthetic = Game::load_synthetic_save(synthetic_roundtrip).unwrap();
    assert_eq!(loaded_synthetic.export_save().unwrap(), synthetic);

    // Mixed synthetic fields on a normal save are rejected.
    let (header, mut payload) = save.clone().into_parts();
    payload.rules = Some(SyntheticRules::default());
    let mixed = SaveState::new(header, payload);
    assert!(matches!(
        Game::load_normal_save(mixed, &base, &opening),
        Err(d2s_sim::SaveError::InvalidPayload {
            reason: "normal save must not carry synthetic rules"
        })
    ));

    // Invalid normal data and corrupt out-of-bounds snapshots reject typed.
    let (header, mut payload) = save.clone().into_parts();
    payload.normal.as_mut().unwrap().mana_current = 34;
    let bad_mana = SaveState::new(header, payload);
    assert!(matches!(
        Game::load_normal_save(bad_mana, &base, &opening),
        Err(d2s_sim::SaveError::InvalidPayload { .. })
    ));
    let mut corrupt = value.clone();
    corrupt["state"]["normal"]["movement"]["position"]["x"] = json!(i32::MAX);
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(corrupt).is_err());
    let mut corrupt_schema = value.clone();
    corrupt_schema["state"]["normal"]["movement"]["schema_version"] = json!(2);
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(corrupt_schema).is_err());
    let mut corrupt_close_walk = value.clone();
    corrupt_close_walk["state"]["normal"]["movement"]["stage"] = json!({"WalkTo":{"x":1,"y":0}});
    corrupt_close_walk["state"]["normal"]["movement"]["position"] = json!({"x":0,"y":0});
    assert!(serde_json::from_value::<SaveState<SimSavePayload>>(corrupt_close_walk).is_err());
    let mut corrupt_version = value.clone();
    corrupt_version["header"]["content_version"] = json!("d2rust.content/1:wrong");
    let wrong_version: SaveState<SimSavePayload> = serde_json::from_value(corrupt_version).unwrap();
    assert!(matches!(
        Game::load_normal_save(wrong_version, &base, &opening),
        Err(d2s_sim::SaveError::ContentVersion { .. })
    ));
    let mut corrupt_profile = value.clone();
    corrupt_profile["state"]["normal"]["profile"]["max_life"] = json!(81);
    let wrong_profile: SaveState<SimSavePayload> = serde_json::from_value(corrupt_profile).unwrap();
    assert!(matches!(
        Game::load_normal_save(wrong_profile, &base, &opening),
        Err(d2s_sim::SaveError::InvalidPayload { .. })
    ));
}

#[test]
fn header_generation_is_preserved_and_normal_pending_movement_requires_playing() {
    let (base, opening) = (base_manifest(), opening_manifest());
    let mut game = normal_game_with_generation(3, generation(9));
    assert_eq!(game.view().generation_id(), generation(9));
    admit(
        &mut game,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    let save = game.export_save().unwrap();
    assert_eq!(save.generation(), generation(9));
    let loaded = Game::load_normal_save(save.clone(), &base, &opening).unwrap();
    assert_eq!(loaded.view().generation_id(), generation(9));
    assert_eq!(loaded.export_save().unwrap(), save);

    // A paused save preserves a queued movement command and executes it after
    // resume; a pending movement command alongside the opening LevelUp modal is
    // unreachable and rejected by the loader.
    let mut paused = normal_game(0);
    admit(
        &mut paused,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    paused.pause().unwrap();
    let paused_save = paused.export_save().unwrap();
    let paused_loaded = Game::load_normal_save(paused_save.clone(), &base, &opening).unwrap();
    assert_eq!(paused_loaded.export_save().unwrap(), paused_save);
    assert_eq!(paused_loaded.view().pending_command_count(), 1);

    let mut levelup_game = normal_game(0);
    step_ok(&mut levelup_game);
    assert!(matches!(levelup_game.view().state(), PlayState::LevelUp(_)));
    let (header, payload) = levelup_game.export_save().unwrap().into_parts();
    let env = CommandEnvelope::new(
        CommandId::new(1).unwrap(),
        header.session(),
        header.generation(),
        tick(2),
        0,
        None,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let mut ledger = CommandLedger::new(header.session());
    ledger.record_batch(std::slice::from_ref(&env)).unwrap();
    let identity = SaveIdentity::new(
        header.session(),
        header.generation(),
        header.tick(),
        header.ui_revision(),
    )
    .unwrap();
    let pending_header = SaveStateHeader::new(
        header.schema_version(),
        header.content_version().clone(),
        identity,
        ResumeSupport::Resumable,
        vec![env],
        ledger,
        header.presentation_slots().clone(),
    )
    .unwrap();
    let levelup_with_pending = SaveState::new(pending_header, payload);
    assert!(matches!(
        Game::load_normal_save(levelup_with_pending, &base, &opening),
        Err(d2s_sim::SaveError::InvalidPayload {
            reason: "pending movement command outside normal playing or paused state"
        })
    ));
}

#[test]
fn normal_save_roundtrip_preserves_pending_opening_pick_and_cursor() {
    let (base, opening) = (base_manifest(), opening_manifest());
    let mut game = Game::new_normal(
        NormalGameInit::fresh_start(0x77, session(42)),
        &base,
        &opening,
    )
    .unwrap();
    step_ok(&mut game); // tick 1 opens the canonical opening hand
    assert!(matches!(game.view().state(), PlayState::LevelUp(_)));
    assert_eq!(game.view().gameplay_draws(), 3);
    admit(&mut game, 1, 0, ClientCommand::PickCard { index: 1 });
    let save = game.export_save().unwrap();
    assert_eq!(save.pending_commands().len(), 1);
    assert_eq!(save.command_ledger().next_expected_seq(tick(2)), Ok(1));
    let json = serde_json::to_string(&save).unwrap();
    assert_json_safe_integers(&serde_json::from_str(&json).unwrap());
    let parsed: SaveState<SimSavePayload> = serde_json::from_str(&json).unwrap();
    let mut loaded = Game::load_normal_save(parsed, &base, &opening).unwrap();
    assert_eq!(loaded.export_save().unwrap(), save);
    assert_eq!(loaded.view().tick(), tick(1));
    assert!(matches!(loaded.view().state(), PlayState::LevelUp(_)));
    assert_eq!(loaded.view().pending_command_count(), 1);

    // Duplicate pending pick id is rejected and cursor stays unchanged.
    let duplicate = envelope(&loaded, 1, 1, ClientCommand::PickCard { index: 0 });
    let rejection = loaded.apply_commands(vec![duplicate]).unwrap_err();
    assert_eq!(
        rejection.reasons[0].kind,
        CommandRejectKind::DuplicateCommandId
    );
    assert_eq!(loaded.export_save().unwrap(), save);

    // Between-tick pick resolves without advancing time/RNG.
    let between = loaded.apply_between_tick_commands().unwrap();
    assert_eq!(between.tick, tick(1));
    assert_eq!(between.applied, vec![CommandId::new(1).unwrap()]);
    assert!(matches!(between.state, PlayState::Playing));
    assert_eq!(loaded.view().gameplay_draws(), 3);
    assert_eq!(normal_position(&loaded), WorldPoint::ZERO);
    assert_eq!(
        loaded.view().hero().action.as_ref().unwrap().skill,
        d2s_sim::opening::OpeningSkill::ChargedBolt
    );
    // Same target tick 2 cursor continues after the pending pick at 1.
    assert_eq!(loaded.view().next_expected_seq(), Some(1));
    let receipt = loaded
        .apply_commands(vec![envelope(
            &loaded,
            2,
            1,
            ClientCommand::move_direction(65_536, 0).unwrap(),
        )])
        .unwrap();
    assert_eq!(receipt.next_seq, Some(2));
    assert_eq!(loaded.view().next_expected_seq(), Some(2));
    step_ok(&mut loaded);
    assert_eq!(loaded.view().tick(), tick(2));
    assert_eq!(
        normal_position(&loaded),
        WorldPoint::from_raw(HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    assert_eq!(loaded.view().gameplay_draws(), 3);
}

#[test]
fn normal_pending_movement_ui_revision_survives_pause_resume_export_load() {
    let (base, opening) = (base_manifest(), opening_manifest());
    let mut game = Game::new_normal(
        NormalGameInit::new(
            session(42),
            generation(7),
            d2s_sim::ids::RunSeed::new(0x55AA),
        ),
        &base,
        &opening,
    )
    .unwrap();
    assert_eq!(game.view().ui_revision().get(), 1);
    assert_eq!(game.view().next_expected_seq(), Some(0));
    let env = envelope_with_ui(
        &game,
        1,
        0,
        Some(1),
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    game.apply_commands(vec![env.clone()]).unwrap();
    assert_eq!(game.view().pending_command_count(), 1);
    assert_eq!(game.view().pending_commands().next().unwrap(), &env);
    assert_eq!(game.view().generation_id(), generation(7));
    assert_eq!(game.view().next_expected_seq(), Some(1));
    assert!(
        game.view()
            .command_ledger()
            .contains_command_id(CommandId::new(1).unwrap())
    );

    let playing_save = game.export_save().unwrap();
    assert_eq!(playing_save.ui_revision(), 1);
    assert_eq!(playing_save.pending_commands(), std::slice::from_ref(&env));

    // Pause bumps the UI revision but leaves the admitted movement envelope
    // (including its admission-time expected_ui_revision) untouched.
    let pause = game.pause().unwrap();
    assert_eq!(pause.ui_revision.get(), 2);
    assert_eq!(game.view().pending_command_count(), 1);
    assert_eq!(game.view().pending_commands().next().unwrap(), &env);
    let paused_save = game.export_save().unwrap();
    assert_eq!(paused_save.ui_revision(), 2);
    assert_eq!(paused_save.generation(), generation(7));
    assert_eq!(paused_save.pending_commands(), std::slice::from_ref(&env));
    assert_eq!(
        paused_save.pending_commands()[0].expected_ui_revision(),
        Some(1)
    );

    let paused_json = serde_json::to_string(&paused_save).unwrap();
    let paused_decoded: SaveState<SimSavePayload> = serde_json::from_str(&paused_json).unwrap();
    assert_eq!(paused_decoded, paused_save);
    let mut paused_loaded = Game::load_normal_save(paused_decoded, &base, &opening).unwrap();
    assert_eq!(paused_loaded.export_save().unwrap(), paused_save);
    assert_eq!(paused_loaded.view().state(), &PlayState::Paused);
    assert_eq!(paused_loaded.view().generation_id(), generation(7));
    assert_eq!(paused_loaded.view().tick(), Tick::INITIAL);
    assert_eq!(paused_loaded.view().pending_command_count(), 1);
    assert_eq!(
        paused_loaded.view().pending_commands().next().unwrap(),
        &env
    );
    assert!(
        paused_loaded
            .view()
            .command_ledger()
            .contains_command_id(CommandId::new(1).unwrap())
    );
    assert_eq!(paused_loaded.view().next_expected_seq(), Some(1));
    let TickOutcome::NoAdvance(paused_no_advance) = paused_loaded.step_tick().unwrap() else {
        panic!("paused normal tick must not advance");
    };
    assert_eq!(paused_no_advance.state, PlayState::Paused);
    assert_eq!(paused_loaded.export_save().unwrap(), paused_save);

    // Resume bumps the UI revision again; the pending command export/load
    // remains valid with its older admission-time guard.
    let resumed_loaded = paused_loaded.resume().unwrap();
    assert_eq!(resumed_loaded.ui_revision.get(), 3);
    assert_eq!(paused_loaded.view().ui_revision().get(), 3);
    assert_eq!(paused_loaded.view().state(), &PlayState::Playing);
    let resumed_loaded_save = paused_loaded.export_save().unwrap();
    assert_eq!(resumed_loaded_save.ui_revision(), 3);
    assert_eq!(
        resumed_loaded_save.pending_commands(),
        std::slice::from_ref(&env)
    );

    game.resume().unwrap();
    assert_eq!(game.view().ui_revision().get(), 3);
    let resumed_save = game.export_save().unwrap();
    assert_eq!(resumed_save, resumed_loaded_save);
    let resumed_decoded: SaveState<SimSavePayload> =
        serde_json::from_str(&serde_json::to_string(&resumed_save).unwrap()).unwrap();
    let mut resumed = Game::load_normal_save(resumed_decoded, &base, &opening).unwrap();
    assert_eq!(resumed.export_save().unwrap(), resumed_save);
    assert_eq!(resumed.view().pending_command_count(), 1);
    assert_eq!(resumed.view().pending_commands().next().unwrap(), &env);
    assert_eq!(resumed.view().generation_id(), generation(7));
    assert_eq!(resumed.view().next_expected_seq(), Some(1));
    assert!(
        resumed
            .view()
            .command_ledger()
            .contains_command_id(CommandId::new(1).unwrap())
    );

    // The admission-time guard stays live for new commands: stale/future
    // admission guards and duplicate command ids reject without mutation.
    let before_reject = resumed.export_save().unwrap();
    for (id, expected_ui, expected_kind) in [
        (
            2,
            Some(1),
            CommandRejectKind::StaleUiRevision {
                expected: 3,
                found: 1,
            },
        ),
        (
            3,
            Some(99),
            CommandRejectKind::StaleUiRevision {
                expected: 3,
                found: 99,
            },
        ),
        (1, Some(3), CommandRejectKind::DuplicateCommandId),
    ] {
        let rejection = resumed
            .apply_commands(vec![envelope_with_ui(
                &resumed,
                id,
                1,
                expected_ui,
                ClientCommand::stop_movement(),
            )])
            .unwrap_err();
        assert_eq!(rejection.reasons[0].kind, expected_kind);
        assert_eq!(resumed.export_save().unwrap(), before_reject);
        assert_eq!(resumed.view().pending_command_count(), 1);
    }

    // Next step executes the preserved pending intent exactly once: one
    // 327_680-raw tick step, queue drained, no readmission/double application.
    let report = step_ok(&mut resumed);
    assert_eq!(report.tick, tick(1));
    assert_eq!(resumed.view().pending_command_count(), 0);
    assert_eq!(
        normal_position(&resumed),
        WorldPoint::from_raw(327_680, 0).unwrap()
    );
    assert_eq!(
        resumed.view().normal().unwrap().movement.stage(),
        MotionStage::Direction(UnitVector::EAST)
    );
    assert_eq!(resumed.view().gameplay_draws(), 3);
    assert!(
        resumed
            .view()
            .command_ledger()
            .contains_command_id(CommandId::new(1).unwrap())
    );
    assert_eq!(resumed.view().next_expected_seq_for_tick(tick(1)), Some(1));
    assert_eq!(resumed.view().next_expected_seq(), Some(0));
    step_ok(&mut game);
    assert_eq!(resumed.export_save().unwrap(), game.export_save().unwrap());

    // Forged future guard (including a UI reset below the guard) is rejected
    // on load, never silently accepted or rewritten.
    let future_env = CommandEnvelope::new(
        CommandId::new(1).unwrap(),
        paused_save.session(),
        paused_save.generation(),
        tick(1),
        0,
        Some(3),
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let future_save = rebuild_header(
        &paused_save,
        vec![future_env],
        paused_save.command_ledger().clone(),
        2,
    );
    assert!(matches!(
        Game::load_normal_save(future_save, &base, &opening),
        Err(SaveError::InvalidPayload {
            reason: "pending normal movement expected_ui_revision is newer than saved ui_revision"
        })
    ));
    let reset_save = rebuild_header(
        &paused_save,
        paused_save.pending_commands().to_vec(),
        paused_save.command_ledger().clone(),
        0,
    );
    assert!(matches!(
        Game::load_normal_save(reset_save, &base, &opening),
        Err(SaveError::InvalidPayload {
            reason: "pending normal movement expected_ui_revision is newer than saved ui_revision"
        })
    ));
    let predate_env = CommandEnvelope::new(
        CommandId::new(1).unwrap(),
        playing_save.session(),
        playing_save.generation(),
        tick(1),
        0,
        Some(0),
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let predate_save = rebuild_header(
        &playing_save,
        vec![predate_env],
        playing_save.command_ledger().clone(),
        1,
    );
    assert!(matches!(
        Game::load_normal_save(predate_save, &base, &opening),
        Err(SaveError::InvalidPayload {
            reason: "pending normal movement expected_ui_revision predates the initial ui revision"
        })
    ));
}

#[test]
fn normal_tick0_requires_fresh_initial_movement_and_allows_paused_initial() {
    let (base, opening) = (base_manifest(), opening_manifest());
    let fresh = normal_game(0);
    let fresh_save = fresh.export_save().unwrap();
    let fresh_loaded = Game::load_normal_save(fresh_save.clone(), &base, &opening).unwrap();
    assert_eq!(fresh_loaded.view().tick(), Tick::INITIAL);
    assert_eq!(fresh_loaded.view().state(), &PlayState::Playing);
    assert_eq!(
        fresh_loaded.view().normal().unwrap().movement,
        HeroMovement::INITIAL
    );

    // A legally paused tick-0 initial state is accepted and remains paused.
    let mut paused = normal_game(0);
    paused.pause().unwrap();
    assert_eq!(paused.view().ui_revision().get(), 2);
    let paused_save = paused.export_save().unwrap();
    let mut paused_loaded = Game::load_normal_save(paused_save.clone(), &base, &opening).unwrap();
    assert_eq!(paused_loaded.view().tick(), Tick::INITIAL);
    assert_eq!(paused_loaded.view().state(), &PlayState::Paused);
    assert_eq!(
        paused_loaded.view().normal().unwrap().movement,
        HeroMovement::INITIAL
    );
    let TickOutcome::NoAdvance(_) = paused_loaded.step_tick().unwrap() else {
        panic!("paused tick zero must not advance");
    };
    assert_eq!(paused_loaded.export_save().unwrap(), paused_save);

    // Tick-0 tampering with any non-INITIAL pose/facing/stage is rejected for
    // both Playing and Paused saves.
    let cases = [
        (
            "nonzero position",
            HeroMovement::from_parts(
                WorldPoint::from_raw(1, 0).unwrap(),
                UnitVector::EAST,
                MotionStage::Idle,
            )
            .unwrap(),
        ),
        (
            "non-east facing",
            HeroMovement::from_parts(WorldPoint::ZERO, UnitVector::NORTH, MotionStage::Idle)
                .unwrap(),
        ),
        (
            "active Direction stage",
            HeroMovement::from_parts(
                WorldPoint::ZERO,
                UnitVector::EAST,
                MotionStage::Direction(UnitVector::EAST),
            )
            .unwrap(),
        ),
        (
            "active Analog stage",
            HeroMovement::from_parts(
                WorldPoint::ZERO,
                UnitVector::EAST,
                MotionStage::Analog {
                    direction: UnitVector::EAST,
                    magnitude: AnalogMagnitude::from_raw(32_768).unwrap(),
                },
            )
            .unwrap(),
        ),
        (
            "far WalkTo target",
            HeroMovement::from_parts(
                WorldPoint::ZERO,
                UnitVector::EAST,
                MotionStage::WalkTo(WorldPoint::from_raw(100 * 65_536, 0).unwrap()),
            )
            .unwrap(),
        ),
    ];
    for (label, movement) in cases {
        for source_save in [&fresh_save, &paused_save] {
            let (header, mut payload) = source_save.clone().into_parts();
            payload.normal.as_mut().unwrap().movement = movement;
            let tampered = SaveState::new(header, payload);
            assert!(
                matches!(
                    Game::load_normal_save(tampered, &base, &opening),
                    Err(SaveError::InvalidPayload {
                        reason: "normal tick zero movement must be the fresh INITIAL pose, east facing and idle stage"
                    })
                ),
                "{label} must be rejected at tick zero"
            );
        }
    }
}

#[test]
fn normal_dead_hero_pending_movement_rejected_while_valid_tick0_and_healthy_pending_load() {
    let (base, opening) = (base_manifest(), opening_manifest());
    let mut dead = dead_normal_game(&base, &opening, 0);
    assert_eq!(dead.view().hero().health.current(), 0);
    assert_eq!(dead.view().state(), &PlayState::Playing);
    assert_eq!(
        dead.view().normal().unwrap().movement,
        HeroMovement::INITIAL
    );
    let dead_save = dead.export_save().unwrap();
    assert_eq!(
        Game::load_normal_save(dead_save.clone(), &base, &opening)
            .unwrap()
            .export_save()
            .unwrap(),
        dead_save
    );

    // A forbidden pending movement on a dead Playing hero must fail load with
    // a typed SaveError before any command replay.
    let pending_env = CommandEnvelope::new(
        CommandId::new(1).unwrap(),
        dead_save.session(),
        dead_save.generation(),
        tick(1),
        0,
        Some(dead_save.ui_revision()),
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let mut ledger = CommandLedger::new(dead_save.session());
    ledger
        .record_batch(std::slice::from_ref(&pending_env))
        .unwrap();
    let dead_pending = rebuild_header(
        &dead_save,
        vec![pending_env],
        ledger,
        dead_save.ui_revision(),
    );
    assert!(matches!(
        Game::load_normal_save(dead_pending, &base, &opening),
        Err(SaveError::InvalidPayload {
            reason: "pending movement command on dead normal hero"
        })
    ));
    // Dead state with no pending commands remains export/load valid, and a
    // direct step still reports NoAdvance.
    let dead_baseline = dead.export_save().unwrap();
    let TickOutcome::NoAdvance(no_advance) = dead.step_tick().unwrap() else {
        panic!("dead normal tick must not advance");
    };
    assert_eq!(no_advance.state, PlayState::Playing);
    assert_eq!(dead.export_save().unwrap(), dead_baseline);

    // Fresh tick-0 saves and healthy Playing pending movement saves still load.
    let fresh = normal_game(0);
    let fresh_save = fresh.export_save().unwrap();
    let fresh_loaded = Game::load_normal_save(fresh_save, &base, &opening).unwrap();
    assert_eq!(fresh_loaded.view().tick(), Tick::INITIAL);
    assert_eq!(fresh_loaded.view().pending_command_count(), 0);

    let mut healthy = normal_game(0);
    let healthy_env = envelope_with_ui(
        &healthy,
        1,
        0,
        Some(1),
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    healthy.apply_commands(vec![healthy_env.clone()]).unwrap();
    let healthy_save = healthy.export_save().unwrap();
    assert_eq!(
        healthy_save.pending_commands(),
        std::slice::from_ref(&healthy_env)
    );
    let healthy_loaded = Game::load_normal_save(healthy_save, &base, &opening).unwrap();
    assert_eq!(healthy_loaded.view().hero().health.current(), 80);
    assert_eq!(healthy_loaded.view().state(), &PlayState::Playing);
    assert_eq!(healthy_loaded.view().pending_command_count(), 1);
    assert_eq!(
        healthy_loaded.view().pending_commands().next().unwrap(),
        &healthy_env
    );
}

#[test]
fn normal_dead_host_frame_and_direct_step_agree_with_stopped_paused_and_running_states() {
    let (base, opening) = (base_manifest(), opening_manifest());

    // Dead Normal saves load as a stopped Playing world (no resurrection/health rewrite).
    let mut dead = dead_normal_game(&base, &opening, 0);
    assert_eq!(dead.view().hero().health.current(), 0);
    assert_eq!(dead.view().hero().health.max(), 80);
    assert_eq!(dead.view().state(), &PlayState::Playing);
    assert_eq!(dead.view().tick(), Tick::INITIAL);
    let dead_baseline = dead.export_save().unwrap();
    let TickOutcome::NoAdvance(no_advance) = dead.step_tick().unwrap() else {
        panic!("dead normal direct tick must be NoAdvance");
    };
    assert_eq!(no_advance.state, PlayState::Playing);
    assert_eq!(dead.export_save().unwrap(), dead_baseline);
    assert_eq!(dead.view().hero().health.current(), 0);

    let mut accumulator = HostFrameAccumulator::new();
    let frame = dead.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, Tick::INITIAL);
    assert_eq!(frame.state, PlayState::Playing);
    assert_eq!(frame.alpha, 1.0);
    assert!(!frame.interrupted);
    assert!(!frame.interpolation.active);
    assert_eq!(frame.interpolation.alpha, 1.0);
    assert_eq!(dead.export_save().unwrap(), dead_baseline);
    assert_eq!(dead.view().hero().health.current(), 0);

    let second = dead.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(second.planned_ticks, 0);
    assert_eq!(second.ticks_executed, 0);
    assert_eq!(dead.export_save().unwrap(), dead_baseline);

    // Entering dead from an active/carrying accumulator stops catch-up and
    // resets interpolation exactly like pause/level-up.
    let mut active = HostFrameAccumulator::new();
    let begin = active.begin_frame(true, 0.01).unwrap();
    assert_eq!(begin.ticks, 0);
    assert!(active.interpolation().active);
    assert!(active.carry_seconds() > 0.0);
    let epoch = active.interpolation().epoch;
    let reset = dead.advance_host_frame(&mut active, 0.2).unwrap();
    assert_eq!(reset.planned_ticks, 0);
    assert_eq!(reset.ticks_executed, 0);
    assert_eq!(reset.alpha, 1.0);
    assert!(!reset.interpolation.active);
    assert_eq!(reset.interpolation.alpha, 1.0);
    assert!(reset.interpolation.reset_this_frame);
    assert_eq!(reset.interpolation.epoch, epoch.wrapping_add(1));
    assert_eq!(active.carry_seconds(), 0.0);
    assert!(!active.interpolation().active);
    assert_eq!(dead.export_save().unwrap(), dead_baseline);

    // Paused Normal is stopped with no tick advance or state mutation.
    let mut paused = normal_game(0);
    paused.pause().unwrap();
    let paused_baseline = paused.export_save().unwrap();
    let mut accumulator = HostFrameAccumulator::new();
    let frame = paused.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, Tick::INITIAL);
    assert_eq!(frame.state, PlayState::Paused);
    assert_eq!(frame.alpha, 1.0);
    assert_eq!(paused.export_save().unwrap(), paused_baseline);

    // LevelUp Normal is stopped with no tick advance or state mutation.
    let mut levelup = normal_game(0);
    step_ok(&mut levelup);
    assert!(matches!(levelup.view().state(), PlayState::LevelUp(_)));
    let levelup_baseline = levelup.export_save().unwrap();
    let mut accumulator = HostFrameAccumulator::new();
    let frame = levelup.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(frame.tick, tick(1));
    assert!(matches!(frame.state, PlayState::LevelUp(_)));
    assert_eq!(frame.alpha, 1.0);
    assert_eq!(levelup.export_save().unwrap(), levelup_baseline);

    // Healthy running Normal remains unchanged: a host frame tick matches a
    // direct step exactly.
    let mut healthy = normal_game(0);
    admit(
        &mut healthy,
        1,
        0,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    );
    step_ok(&mut healthy);
    pick_first(&mut healthy, 0);
    assert_eq!(healthy.view().tick(), tick(1));
    assert_eq!(healthy.view().state(), &PlayState::Playing);
    let mut direct = healthy.clone();
    step_ok(&mut direct);
    let mut hosted = healthy.clone();
    let mut accumulator = HostFrameAccumulator::new();
    let frame = hosted.advance_host_frame(&mut accumulator, 0.04).unwrap();
    assert_eq!(frame.planned_ticks, 1);
    assert_eq!(frame.ticks_executed, 1);
    assert!(!frame.interrupted);
    assert_eq!(frame.tick, tick(2));
    assert_eq!(frame.state, PlayState::Playing);
    assert_eq!(hosted.export_save().unwrap(), direct.export_save().unwrap());
    assert_eq!(hosted.view().hero().health.current(), 80);
    assert_eq!(
        normal_position(&hosted),
        WorldPoint::from_raw(2 * HERO_SPEED_PER_TICK_RAW, 0).unwrap()
    );
    assert_eq!(hosted.view().gameplay_draws(), 3);
}
