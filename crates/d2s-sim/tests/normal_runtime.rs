//! The embedded bundle feeds the existing authoritative Normal constructors.
//! It does not invent parallel runtime rules or depend on source-install files.

use d2s_content::normal_runtime::{
    normal_runtime_bytes, normal_runtime_bytes_sha256, normal_static_content,
};
use d2s_sim::game::{Game, NormalGameInit, NormalProfileIdentity, PlayState};
use d2s_sim::ids::{CommandId, SessionId};
use d2s_sim::skill_casts::{SkillKind, SkillRules};
use d2s_sim::{ClientCommand, CommandEnvelope};

#[test]
fn compiled_bundle_constructs_normal_profile_game_and_skills() {
    let bundle = normal_static_content().expect("embedded verified bundle");
    assert_eq!(normal_runtime_bytes().len(), 18_592);
    assert_eq!(
        normal_runtime_bytes_sha256(),
        "092b99d499adf1455651a7081ed33a1de2a5d6d39af83fa30eca2aa3f895b4de"
    );
    let profile =
        NormalProfileIdentity::from_content(bundle.base_manifest(), bundle.opening_manifest())
            .expect("the same base and opening content feeds the verified Normal profile");

    assert_eq!(profile.max_life, 80);
    assert_eq!(profile.max_mana, 35);
    assert_eq!(profile.regular_cast_mana_cost, 0);
    assert_eq!(profile.starting_energy, 35);

    let rules = SkillRules::from_manifest(bundle.opening_manifest())
        .expect("the embedded opening feeds existing spell conversion");
    assert_eq!(rules.fire_bolt().damage(), 21);
    assert_eq!(rules.charged_bolt().damage(), 11);
    assert_eq!(rules.charged_bolt().projectile_count(), 5);
    assert_eq!(rules.ice_bolt().damage(), 18);
    assert_eq!(rules.ice_bolt().chill_units(), Some(36_000));
    for kind in SkillKind::ALL {
        assert!(rules.skill(kind).speed_units_per_second() > 0);
        assert!(rules.skill(kind).lifetime_units() > 0);
    }

    let game = Game::new_normal(
        NormalGameInit::fresh_start(0x1234_5678, SessionId::new(42).unwrap()),
        bundle.base_manifest(),
        bundle.opening_manifest(),
    )
    .expect("the verified embedded content constructs a real Normal Game");
    assert!(game.view().is_normal());
    assert_eq!(game.view().normal().unwrap().profile, profile);
    assert_eq!(game.view().gameplay_draws(), 0);
}

#[test]
fn compiled_bundle_restores_a_normal_checkpoint_and_its_pending_command() {
    let bundle = normal_static_content().expect("embedded verified bundle");
    let mut original = Game::new_normal(
        NormalGameInit::fresh_start(0x1234_5678, SessionId::new(42).unwrap()),
        bundle.base_manifest(),
        bundle.opening_manifest(),
    )
    .expect("verified embedded content constructs the Normal controller");
    original.step_tick().expect("opening offer succeeds");
    let view = original.view();
    assert!(matches!(view.state(), PlayState::LevelUp(_)));
    assert_eq!(view.gameplay_draws(), 3);
    let command = CommandEnvelope::new(
        CommandId::new(1).unwrap(),
        view.session_id(),
        view.generation_id(),
        view.next_tick().unwrap(),
        0,
        Some(view.ui_revision().get()),
        ClientCommand::PickCard { index: 0 },
    )
    .expect("structurally valid command envelope");
    original
        .apply_commands(vec![command])
        .expect("the offered first skill can be selected");

    let checkpoint = serde_json::to_string(&original.export_save().unwrap()).unwrap();
    let decoded = serde_json::from_str(&checkpoint).unwrap();
    let mut restored =
        Game::load_normal_save(decoded, bundle.base_manifest(), bundle.opening_manifest())
            .expect("the same embedded content restores the Normal checkpoint");
    assert_eq!(
        restored.export_save().unwrap(),
        original.export_save().unwrap()
    );
    restored
        .apply_between_tick_commands()
        .expect("the saved command executes once after load");
    original
        .apply_between_tick_commands()
        .expect("the live command executes once");
    assert_eq!(
        restored.export_save().unwrap(),
        original.export_save().unwrap()
    );
    assert_eq!(restored.view().pending_command_count(), 0);
    assert!(matches!(restored.view().state(), PlayState::Playing));
}
