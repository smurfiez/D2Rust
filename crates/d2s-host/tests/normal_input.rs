//! Verification tests for the bounded Normal live-input bridge.
//!
//! All controllers are constructed from the compiled-in verified Normal
//! runtime content bundle and driven only through public APIs. No test
//! mutates canonical fixture content into a fake canonical hand or injects a
//! synthetic game into the Normal host.

use d2s_client_api::UiScreen;
use d2s_content::normal_runtime::normal_static_content;
use d2s_host::{
    MAX_PENDING_NORMAL_INPUT_EVENTS, NormalAnimationFacts, NormalCommandAction, NormalCommandInput,
    NormalController, NormalHostError, NormalInputDrainFn, NormalInputError, NormalInputOutcome,
    NormalInputRejectReason, NormalInputTransitionFn, NormalLiveInputReceiver, NormalMoveInput,
    drain_pending_commands, opening_skill_title_text_id, opening_skill_visual_id,
    pause_host_controller, publish_normal_presentation, resume_host_controller,
};
use d2s_sim::Tick;
use d2s_sim::game::{
    Game, GameModeKind, LevelUpOffer, NormalGameInit, NormalStagedFixture, PlayState, SimError,
    TickOutcome,
};
use d2s_sim::host::HostFrameAccumulator;
use d2s_sim::movement::{HERO_SPEED_PER_TICK_RAW, MovementError};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::WorldPosition;
use d2s_sim::{ClientCommand, CommandId, CommandRejectKind, Health, SaveState, SessionId};

const SESSION: u64 = 42;

fn session() -> SessionId {
    SessionId::new(SESSION).expect("safe session id")
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).expect("safe tick")
}

fn command_id(raw: u64) -> CommandId {
    CommandId::new(raw).expect("safe command id")
}

fn hosts() -> (NormalController, NormalController) {
    let content = normal_static_content().expect("verified normal runtime bundle");
    // Build fresh controllers per call from the same verified manifests so both
    // sides of manual/receiver comparisons start from identical state.
    let a = NormalController::new(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("verified Normal host");
    let b = NormalController::new(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .expect("verified Normal host");
    (a, b)
}

fn movement_host() -> NormalController {
    hosts().0
}

fn pinned_world_host() -> NormalController {
    let content = normal_static_content().expect("verified normal runtime bundle");
    let game = Game::new_normal_staged(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, Vec::new()),
    )
    .expect("verified staged Normal game");
    NormalController::from_game(game).expect("fresh staged world without actors is hostable")
}

fn position_raw(host: &NormalController) -> (i32, i32) {
    let position = host
        .view()
        .normal()
        .expect("normal state")
        .movement
        .position();
    (position.x.raw(), position.y.raw())
}

fn move_input(
    id: u64,
    revision: Option<d2s_sim::UiRevision>,
    movement: NormalMoveInput,
) -> NormalCommandInput {
    NormalCommandInput::new(
        command_id(id),
        revision,
        NormalCommandAction::Move(movement),
    )
}

fn pick_input(id: u64, revision: d2s_sim::UiRevision, skill: OpeningSkill) -> NormalCommandInput {
    NormalCommandInput::with_ui_revision(
        command_id(id),
        revision,
        NormalCommandAction::PickOpeningCard { skill },
    )
}

fn cast_input(id: u64, revision: d2s_sim::UiRevision, skill: OpeningSkill) -> NormalCommandInput {
    NormalCommandInput::with_ui_revision(
        command_id(id),
        revision,
        NormalCommandAction::CastSelectedSkill {
            skill,
            target: WorldPosition::from_units(10, 0).expect("bounded target"),
        },
    )
}

// ---------------------------------------------------------------------------
// 1. Canonical move admission/step, read-only inspection, publication,
//    modal/dead rejection without fabricated movement.
// ---------------------------------------------------------------------------

#[test]
fn canonical_direction_move_records_envelope_and_steps_authoritative_distance() {
    let mut host = movement_host();
    let mut receiver = NormalLiveInputReceiver::new();
    let initial_save = host.export_save().unwrap();
    let initial_rng = host.view().rng_snapshots();
    let initial_revision = host.view().ui_revision();
    assert_eq!(host.view().tick(), tick(0));
    assert_eq!(position_raw(&host), (0, 0));
    assert_eq!(initial_revision.get(), 1);

    receiver
        .try_enqueue(move_input(
            100,
            Some(initial_revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    assert_eq!(receiver.len(), 1);

    // Read-only plan derives exact canonical fields and mutates nothing.
    let planned = receiver.build_command_batch(&host).unwrap();
    let manual = vec![
        host.command_envelope(
            command_id(100),
            0,
            Some(initial_revision.get()),
            ClientCommand::move_direction(65_536, 0).unwrap(),
        )
        .unwrap(),
    ];
    assert_eq!(planned, manual);
    assert_eq!(planned[0].session(), host.view().session_id());
    assert_eq!(planned[0].generation(), host.view().generation_id());
    assert_eq!(planned[0].target_tick(), tick(1));
    assert_eq!(planned[0].seq(), 0);
    assert_eq!(
        planned[0].expected_ui_revision(),
        Some(initial_revision.get())
    );
    assert_eq!(host.export_save().unwrap(), initial_save);
    assert_eq!(host.view().rng_snapshots(), initial_rng);

    let NormalInputOutcome::Commands(receipt) = receiver.commit(&mut host).unwrap() else {
        panic!("expected admitted command receipt");
    };
    assert_eq!(receipt.admitted, vec![command_id(100)]);
    assert_eq!(receipt.target_tick, tick(1));
    assert_eq!(receipt.next_seq, Some(1));
    assert!(receiver.is_empty());
    assert_eq!(host.view().pending_command_count(), 1);
    assert!(
        host.view()
            .command_ledger()
            .contains_command_id(command_id(100))
    );
    assert_eq!(host.view().tick(), tick(0));
    assert_eq!(position_raw(&host), (0, 0));
    // Admission itself executes nothing and consumes no RNG.
    assert_eq!(host.view().rng_snapshots(), initial_rng);

    // Reading/inspecting/publishing does not advance time, consume commands or
    // mutate authoritative state/RNG.
    let after_admission_save = host.export_save().unwrap();
    let facts = NormalAnimationFacts::new();
    let _ = host.inspect().unwrap();
    let _ = host.view().hero_projection();
    let _ = host.view().ui_projection();
    let _first_frame = host.publish_frame(&facts).unwrap();
    let _second_frame = host.publish_frame(&facts).unwrap();
    assert_eq!(host.export_save().unwrap(), after_admission_save);
    assert_eq!(host.view().tick(), tick(0));
    assert_eq!(host.view().rng_snapshots(), initial_rng);
    assert_eq!(position_raw(&host), (0, 0));
    assert_eq!(host.view().pending_command_count(), 1);

    let TickOutcome::Stepped(report) = host.step_tick().unwrap() else {
        panic!("expected canonical tick step");
    };
    assert_eq!(report.tick, tick(1));
    assert!(matches!(
        report.post_state,
        PlayState::LevelUp(ref level) if level.offer == LevelUpOffer::OpeningFirstPick
    ));
    assert_eq!(position_raw(&host), (HERO_SPEED_PER_TICK_RAW, 0));
    assert_eq!(position_raw(&host), (327_680, 0));
    assert_eq!(host.view().pending_command_count(), 0);
    // Canonical opening tick rolled the three-card hand: exactly three gameplay draws.
    assert_eq!(host.view().gameplay_draws(), 3);

    // Movement in the modal opening state is rejected atomically: no movement,
    // no pending command, no ledger id, queue retained for explicit handling.
    let modal_revision = host.view().ui_revision();
    let modal_save = host.export_save().unwrap();
    receiver
        .try_enqueue(move_input(
            101,
            Some(modal_revision),
            NormalMoveInput::direction(0, 65_536).unwrap(),
        ))
        .unwrap();
    let error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        error,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StateInconsistent {
                    command: "move_direction",
                    state: "level_up_opening"
                }
            )
    ));
    assert_eq!(host.export_save().unwrap(), modal_save);
    assert_eq!(position_raw(&host), (327_680, 0));
    assert_eq!(host.view().pending_command_count(), 0);
    assert_eq!(
        receiver.len(),
        1,
        "rejected input is retained, not silently dropped"
    );
    let cleared = receiver.clear_pending();
    assert_eq!(cleared.len(), 1);
    assert!(receiver.is_empty());

    // Dead legacy Normal controller (constructed through the validated public
    // save path) also rejects movement with exact typed state "dead" and no
    // movement/time/RNG change.
    let content = normal_static_content().expect("verified normal runtime bundle");
    let dead_game = Game::new_normal(
        NormalGameInit::fresh_start(0, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    let (header, mut payload) = dead_game.export_save().unwrap().into_parts();
    let mut dead_health = Health::full(80).unwrap();
    dead_health.apply_damage(80);
    assert_eq!(dead_health.current(), 0);
    payload.hero.health = dead_health;
    let dead_save = SaveState::new(header, payload);
    let dead_game = Game::load_normal_save(
        dead_save,
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    let mut dead_host = NormalController::from_game(dead_game).unwrap();
    let dead_save_before = dead_host.export_save().unwrap();
    let dead_revision = dead_host.view().ui_revision();
    let dead_receiver_error = {
        let mut dead_receiver = NormalLiveInputReceiver::new();
        dead_receiver
            .try_enqueue(move_input(
                200,
                Some(dead_revision),
                NormalMoveInput::direction(65_536, 0).unwrap(),
            ))
            .unwrap();
        dead_receiver.commit(&mut dead_host).unwrap_err()
    };
    assert!(matches!(
        dead_receiver_error,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StateInconsistent {
                    command: "move_direction",
                    state: "dead"
                }
            )
    ));
    assert_eq!(dead_host.export_save().unwrap(), dead_save_before);
    assert_eq!(position_raw(&dead_host), (0, 0));
    let TickOutcome::NoAdvance(no_advance) = dead_host.step_tick().unwrap() else {
        panic!("dead Normal hero must not advance");
    };
    assert_eq!(no_advance.tick, tick(0));
    assert_eq!(dead_host.export_save().unwrap(), dead_save_before);
}

// ---------------------------------------------------------------------------
// 2. Opening card selection through the actual displayed offer + cast boundary.
// ---------------------------------------------------------------------------

#[test]
fn opening_card_offer_maps_actual_displayed_skill_without_extra_rng_or_free_grant() {
    let content = normal_static_content().expect("verified normal runtime bundle");
    for (skill, expected_index) in [
        (OpeningSkill::FireBolt, 0usize),
        (OpeningSkill::ChargedBolt, 1),
        (OpeningSkill::IceBolt, 2),
    ] {
        let mut host = NormalController::new(
            NormalGameInit::fresh_start(7, session()),
            content.base_manifest(),
            content.opening_manifest(),
        )
        .unwrap();
        let mut receiver = NormalLiveInputReceiver::new();

        // Before the canonical hand is offered, selection is a typed local
        // rejection and grants nothing (no RNG, state or action change).
        let before_offer_save = host.export_save().unwrap();
        let before_offer_rng = host.view().rng_snapshots();
        receiver
            .try_enqueue(pick_input(1, host.view().ui_revision(), skill))
            .unwrap();
        assert_eq!(
            receiver.commit(&mut host).unwrap_err(),
            NormalInputError::Rejected {
                index: 0,
                reason: NormalInputRejectReason::NoOpeningCardOffer { state: "playing" }
            }
        );
        assert_eq!(host.export_save().unwrap(), before_offer_save);
        assert_eq!(host.view().rng_snapshots(), before_offer_rng);
        assert!(host.view().hero().action.is_none());
        assert_eq!(receiver.clear_pending().len(), 1);

        // Step to the canonical opening offer at tick 1.
        let TickOutcome::Stepped(step) = host.step_tick().unwrap() else {
            panic!("expected opening tick step");
        };
        assert_eq!(step.tick, tick(1));
        let PlayState::LevelUp(level) = &step.post_state else {
            panic!("opening offer expected");
        };
        assert_eq!(level.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(
            level
                .cards
                .iter()
                .map(|card| card.skill)
                .collect::<Vec<_>>(),
            vec![
                OpeningSkill::FireBolt,
                OpeningSkill::ChargedBolt,
                OpeningSkill::IceBolt
            ]
        );
        let draws_after_offer = host.view().gameplay_draws();
        assert_eq!(draws_after_offer, 3);
        let rng_after_offer = host.view().rng_snapshots();
        let ui_offers = match &host.inspect().unwrap().ui.screen {
            UiScreen::LevelUp(ui) => ui.offers.clone(),
            other => panic!("expected level-up UI, got {other:?}"),
        };
        assert_eq!(ui_offers.len(), 3);
        assert!(ui_offers.iter().any(|offer| {
            offer.visual == opening_skill_visual_id(skill)
                && offer.title == opening_skill_title_text_id(skill)
        }));

        // Select the actually displayed skill through the typed bridge.
        let offer_revision = host.view().ui_revision();
        receiver
            .try_enqueue(pick_input(2, offer_revision, skill))
            .unwrap();
        let planned = receiver.build_command_batch(&host).unwrap();
        assert_eq!(planned.len(), 1);
        assert_eq!(
            planned[0].payload(),
            &ClientCommand::PickCard {
                index: expected_index as u8
            }
        );
        assert_eq!(planned[0].target_tick(), tick(2));
        assert_eq!(planned[0].seq(), 0);
        assert_eq!(
            planned[0].expected_ui_revision(),
            Some(offer_revision.get())
        );
        let NormalInputOutcome::Commands(receipt) = receiver.commit(&mut host).unwrap() else {
            panic!("pick admission expected");
        };
        assert_eq!(receipt.admitted, vec![command_id(2)]);
        assert_eq!(receipt.target_tick, tick(2));
        assert_eq!(receipt.next_seq, Some(1));
        assert_eq!(host.view().tick(), tick(1));
        assert_eq!(host.view().rng_snapshots(), rng_after_offer);
        assert!(matches!(host.view().state(), PlayState::LevelUp(_)));

        // Host resolves the modal pick between ticks: no time or RNG advance.
        let between = host.apply_between_tick_commands().unwrap();
        assert_eq!(between.applied, vec![command_id(2)]);
        assert_eq!(between.tick, tick(1));
        assert!(matches!(between.state, PlayState::Playing));
        assert_eq!(host.view().tick(), tick(1));
        assert_eq!(host.view().rng_snapshots(), rng_after_offer);
        assert_eq!(
            host.view()
                .hero()
                .action
                .as_ref()
                .expect("chosen action")
                .skill,
            skill
        );

        // Any later card "upgrade" request while Playing is explicitly refused
        // with no grant and no state/RNG mutation.
        let after_pick_save = host.export_save().unwrap();
        receiver
            .try_enqueue(pick_input(
                3,
                host.view().ui_revision(),
                OpeningSkill::FireBolt,
            ))
            .unwrap();
        assert_eq!(
            receiver.commit(&mut host).unwrap_err(),
            NormalInputError::Rejected {
                index: 0,
                reason: NormalInputRejectReason::NoOpeningCardOffer { state: "playing" }
            }
        );
        assert_eq!(host.export_save().unwrap(), after_pick_save);
        assert_eq!(
            host.view()
                .hero()
                .action
                .as_ref()
                .expect("chosen action")
                .skill,
            skill
        );
        assert_eq!(receiver.clear_pending().len(), 1);

        // Cast request for a different skill is a typed mismatch; cast request
        // for the known skill is the exact typed canonical-surface refusal, never
        // a silent no-op and never a mutation.
        let other = if skill == OpeningSkill::FireBolt {
            OpeningSkill::ChargedBolt
        } else {
            OpeningSkill::FireBolt
        };
        receiver
            .try_enqueue(cast_input(4, host.view().ui_revision(), other))
            .unwrap();
        let mismatch = receiver.commit(&mut host).unwrap_err();
        assert!(
            matches!(
                mismatch,
                NormalInputError::Rejected {
                    index: 0,
                    reason: NormalInputRejectReason::SelectedSkillMismatch {
                        requested,
                        selected
                    }
                } if requested == other && selected == skill
            ),
            "unexpected mismatch error {mismatch:?}"
        );
        assert_eq!(host.export_save().unwrap(), after_pick_save);
        assert_eq!(receiver.clear_pending().len(), 1);

        receiver
            .try_enqueue(cast_input(5, host.view().ui_revision(), skill))
            .unwrap();
        assert_eq!(
            receiver.commit(&mut host).unwrap_err(),
            NormalInputError::Rejected {
                index: 0,
                reason: NormalInputRejectReason::TargetedCastUnsupported { skill }
            }
        );
        assert_eq!(host.export_save().unwrap(), after_pick_save);
        assert_eq!(receiver.clear_pending().len(), 1);
    }

    // With no chosen skill known, a cast request is resolved as
    // NoKnownOpeningSkill (never auto-selecting a skill).
    let mut host = NormalController::new(
        NormalGameInit::fresh_start(7, session()),
        content.base_manifest(),
        content.opening_manifest(),
    )
    .unwrap();
    let mut receiver = NormalLiveInputReceiver::new();
    let before = host.export_save().unwrap();
    receiver
        .try_enqueue(cast_input(
            10,
            host.view().ui_revision(),
            OpeningSkill::FireBolt,
        ))
        .unwrap();
    assert_eq!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NoKnownOpeningSkill
        }
    );
    assert_eq!(host.export_save().unwrap(), before);
    assert!(host.view().hero().action.is_none());
}

// ---------------------------------------------------------------------------
// 3. Pause/resume, modal rejection, stale UI revision, duplicate id and
//    all-or-nothing cohort preservation.
// ---------------------------------------------------------------------------

#[test]
fn pause_resume_modal_and_atomic_rejections_never_fabricate_time_or_movement() {
    let mut host = movement_host();
    let mut receiver = NormalLiveInputReceiver::new();
    let initial_save = host.export_save().unwrap();
    let initial_revision = host.view().ui_revision();
    assert_eq!(host.view().tick(), tick(0));

    // Pending commands block a host transition: order is explicit, controller
    // unchanged, and the queued event can still be committed or cleared.
    receiver
        .try_enqueue(move_input(
            1,
            Some(initial_revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    assert_eq!(
        receiver.pause(&mut host).unwrap_err(),
        NormalInputError::PendingInputsNotCommitted { pending: 1 }
    );
    assert_eq!(host.export_save().unwrap(), initial_save);
    assert_eq!(host.view().ui_revision(), initial_revision);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Pause is accepted, does not advance time and stops ticks/host frames.
    let pause = receiver.pause(&mut host).unwrap();
    assert_eq!(pause.tick, tick(0));
    assert!(matches!(pause.state, PlayState::Paused));
    assert!(pause.ui_revision.get() > initial_revision.get());
    let paused_save = host.export_save().unwrap();
    let TickOutcome::NoAdvance(no_advance) = host.step_tick().unwrap() else {
        panic!("paused controller must not advance");
    };
    assert_eq!(no_advance.tick, tick(0));
    assert_eq!(no_advance.ui_revision, pause.ui_revision);
    let mut accumulator = HostFrameAccumulator::new();
    let frame = host.advance_host_frame(&mut accumulator, 0.2).unwrap();
    assert_eq!(frame.planned_ticks, 0);
    assert_eq!(frame.ticks_executed, 0);
    assert_eq!(host.view().tick(), tick(0));
    assert_eq!(host.export_save().unwrap(), paused_save);

    // Movement while paused is rejected atomically with exact typed reason; no
    // movement, no pending command, no ledger id, queue retained.
    receiver
        .try_enqueue(move_input(
            2,
            Some(pause.ui_revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    let paused_error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        paused_error,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StateInconsistent {
                    command: "move_direction",
                    state: "paused"
                }
            )
    ));
    assert_eq!(host.export_save().unwrap(), paused_save);
    assert_eq!(position_raw(&host), (0, 0));
    assert_eq!(host.view().pending_command_count(), 0);
    assert!(
        !host
            .view()
            .command_ledger()
            .contains_command_id(command_id(2))
    );
    assert_eq!(receiver.len(), 1);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Invalid duplicate transition is rejected atomically.
    assert_eq!(
        receiver.pause(&mut host).unwrap_err(),
        NormalInputError::TransitionRejected(Box::new(SimError::InvalidStateTransition {
            from: "paused",
            action: "pause"
        }))
    );
    assert_eq!(host.export_save().unwrap(), paused_save);

    // Resume does not add time until an actual step; movement is accepted again.
    let resume = receiver.resume(&mut host).unwrap();
    assert_eq!(resume.tick, tick(0));
    assert!(matches!(resume.state, PlayState::Playing));
    assert!(resume.ui_revision.get() > pause.ui_revision.get());
    assert_eq!(host.view().tick(), tick(0));
    receiver
        .try_enqueue(move_input(
            3,
            Some(resume.ui_revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    let NormalInputOutcome::Commands(receipt) = receiver.commit(&mut host).unwrap() else {
        panic!("movement admission expected");
    };
    assert_eq!(receipt.target_tick, tick(1));
    assert_eq!(receipt.next_seq, Some(1));
    let TickOutcome::Stepped(step) = host.step_tick().unwrap() else {
        panic!("playing controller must advance");
    };
    assert_eq!(step.tick, tick(1));
    assert!(matches!(host.view().state(), PlayState::LevelUp(_)));
    assert_eq!(position_raw(&host), (327_680, 0));

    // Modal state rejects movement, stale UI revision pick, and a mixed cohort
    // (valid pick + invalid movement) all atomically with no rollback.
    let modal_revision = host.view().ui_revision();
    let modal_save = host.export_save().unwrap();
    receiver
        .try_enqueue(move_input(
            4,
            Some(modal_revision),
            NormalMoveInput::direction(0, 65_536).unwrap(),
        ))
        .unwrap();
    let modal_error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        modal_error,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StateInconsistent {
                    command: "move_direction",
                    state: "level_up_opening"
                }
            )
    ));
    assert_eq!(host.export_save().unwrap(), modal_save);
    assert_eq!(position_raw(&host), (327_680, 0));
    receiver.clear_pending();

    let stale_revision = d2s_sim::UiRevision::new(modal_revision.get() - 1).unwrap();
    receiver
        .try_enqueue(pick_input(5, stale_revision, OpeningSkill::FireBolt))
        .unwrap();
    let stale_error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        stale_error,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StaleUiRevision { expected, found }
                    if expected == modal_revision.get() && found == stale_revision.get()
            )
    ));
    assert_eq!(host.export_save().unwrap(), modal_save);
    assert_eq!(host.view().pending_command_count(), 0);
    receiver.clear_pending();

    receiver
        .try_enqueue(pick_input(6, modal_revision, OpeningSkill::FireBolt))
        .unwrap();
    receiver
        .try_enqueue(move_input(
            7,
            Some(modal_revision),
            NormalMoveInput::direction(0, 65_536).unwrap(),
        ))
        .unwrap();
    let cohort_error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        cohort_error,
        NormalInputError::AdmissionRejected(ref rejection)
            if rejection.command_ids == vec![command_id(6), command_id(7)]
                && matches!(
                    rejection.reasons[0].kind,
                    CommandRejectKind::StateInconsistent {
                        command: "move_direction",
                        state: "level_up_opening"
                    }
                )
    ));
    assert_eq!(host.export_save().unwrap(), modal_save);
    assert_eq!(host.view().pending_command_count(), 0);
    assert!(
        !host
            .view()
            .command_ledger()
            .contains_command_id(command_id(6))
    );
    receiver.clear_pending();

    // Corrected pick admits and resolves between ticks without time/RNG change.
    receiver
        .try_enqueue(pick_input(8, modal_revision, OpeningSkill::FireBolt))
        .unwrap();
    assert!(matches!(
        receiver.commit(&mut host).unwrap(),
        NormalInputOutcome::Commands(_)
    ));
    let rng_before_resolve = host.view().rng_snapshots();
    let between = host.apply_between_tick_commands().unwrap();
    assert_eq!(between.applied, vec![command_id(8)]);
    assert_eq!(between.tick, tick(1));
    assert_eq!(host.view().rng_snapshots(), rng_before_resolve);
    assert!(matches!(host.view().state(), PlayState::Playing));
    assert_eq!(
        host.view()
            .hero()
            .action
            .as_ref()
            .expect("chosen action")
            .skill,
        OpeningSkill::FireBolt
    );

    // Duplicate command id inside one cohort is rejected by the canonical
    // ledger atomically; receiver neither dedupes nor partially drops it.
    let playing_save = host.export_save().unwrap();
    let playing_revision = host.view().ui_revision();
    receiver
        .try_enqueue(move_input(
            9,
            Some(playing_revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    receiver
        .try_enqueue(move_input(
            9,
            Some(playing_revision),
            NormalMoveInput::direction(0, 65_536).unwrap(),
        ))
        .unwrap();
    let duplicate_batch = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        duplicate_batch,
        NormalInputError::AdmissionRejected(ref rejection)
            if rejection.command_ids == vec![command_id(9), command_id(9)]
                && matches!(
                    rejection.reasons[0].kind,
                    CommandRejectKind::DuplicateCommandId
                )
    ));
    assert_eq!(host.export_save().unwrap(), playing_save);
    assert_eq!(host.view().pending_command_count(), 0);
    assert_eq!(receiver.len(), 2);
    receiver.clear_pending();

    // Repeated id across commits: first accepted, second rejected; the game
    // cannot be rolled back or the first pending command lost.
    receiver
        .try_enqueue(move_input(
            10,
            Some(playing_revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    receiver.commit(&mut host).unwrap();
    let accepted_save = host.export_save().unwrap();
    receiver
        .try_enqueue(move_input(
            10,
            Some(playing_revision),
            NormalMoveInput::direction(0, 65_536).unwrap(),
        ))
        .unwrap();
    let repeated = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        repeated,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::DuplicateCommandId
            )
    ));
    assert_eq!(host.export_save().unwrap(), accepted_save);
    assert_eq!(host.view().pending_command_count(), 1);
    receiver.clear_pending();
}

// ---------------------------------------------------------------------------
// 4. Exact canonical envelope parity with manual host calls and order tests.
// ---------------------------------------------------------------------------

#[test]
fn receiver_batches_match_manual_host_envelopes_and_reject_reordered_sequences() {
    let (mut receiver_host, mut manual_host) = hosts();
    let mut shuffled_host = movement_host();
    let revision = receiver_host.view().ui_revision();

    let mut receiver = NormalLiveInputReceiver::new();
    receiver
        .try_enqueue(move_input(
            100,
            Some(revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    receiver
        .try_enqueue(move_input(
            101,
            Some(revision),
            NormalMoveInput::analog(32_768, 0).unwrap(),
        ))
        .unwrap();
    receiver
        .try_enqueue(move_input(
            102,
            Some(revision),
            NormalMoveInput::walk_to(20 * 65_536, 0).unwrap(),
        ))
        .unwrap();

    let planned = receiver.build_command_batch(&receiver_host).unwrap();
    let manual = vec![
        manual_host
            .command_envelope(
                command_id(100),
                0,
                Some(revision.get()),
                ClientCommand::move_direction(65_536, 0).unwrap(),
            )
            .unwrap(),
        manual_host
            .command_envelope(
                command_id(101),
                1,
                Some(revision.get()),
                ClientCommand::move_analog(32_768, 0).unwrap(),
            )
            .unwrap(),
        manual_host
            .command_envelope(
                command_id(102),
                2,
                Some(revision.get()),
                ClientCommand::walk_to(20 * 65_536, 0).unwrap(),
            )
            .unwrap(),
    ];
    assert_eq!(planned, manual);
    assert_eq!(
        planned
            .iter()
            .map(|envelope| (
                envelope.id(),
                envelope.seq(),
                envelope.target_tick(),
                envelope.expected_ui_revision()
            ))
            .collect::<Vec<_>>(),
        vec![
            (command_id(100), 0, tick(1), Some(revision.get())),
            (command_id(101), 1, tick(1), Some(revision.get())),
            (command_id(102), 2, tick(1), Some(revision.get())),
        ]
    );

    let receiver_outcome = receiver.commit(&mut receiver_host).unwrap();
    let manual_receipt = manual_host.apply_commands(manual.clone()).unwrap();
    let NormalInputOutcome::Commands(receiver_receipt) = receiver_outcome else {
        panic!("expected command receipt");
    };
    assert_eq!(receiver_receipt, manual_receipt);
    assert_eq!(
        receiver_receipt.admitted,
        vec![command_id(100), command_id(101), command_id(102)]
    );
    assert_eq!(
        receiver_host.export_save().unwrap(),
        manual_host.export_save().unwrap()
    );

    // Execute both: the last ordered movement intent is the click target from
    // this position, so both move exactly one 5-unit step toward it.
    let TickOutcome::Stepped(receiver_step) = receiver_host.step_tick().unwrap() else {
        panic!("expected step");
    };
    let TickOutcome::Stepped(manual_step) = manual_host.step_tick().unwrap() else {
        panic!("expected step");
    };
    assert_eq!(receiver_step.tick, tick(1));
    assert_eq!(manual_step.tick, tick(1));
    assert_eq!(position_raw(&receiver_host), (327_680, 0));
    assert_eq!(position_raw(&receiver_host), position_raw(&manual_host));
    assert_eq!(
        receiver_host.view().rng_snapshots(),
        manual_host.view().rng_snapshots()
    );
    assert_eq!(
        receiver_host.export_save().unwrap(),
        manual_host.export_save().unwrap()
    );

    // Shuffled envelope order with the same sequence numbers is rejected by the
    // canonical controller before any state/ledger change.
    let mut shuffled = manual.clone();
    shuffled.swap(0, 1);
    let shuffled_before = shuffled_host.export_save().unwrap();
    let shuffled_error = shuffled_host.apply_commands(shuffled).unwrap_err();
    assert_eq!(
        shuffled_error.command_ids,
        vec![command_id(101), command_id(100), command_id(102)]
    );
    assert!(matches!(
        shuffled_error.reasons[0].kind,
        CommandRejectKind::SequenceOrder {
            expected: 0,
            found: 1
        }
    ));
    assert_eq!(shuffled_host.export_save().unwrap(), shuffled_before);
    assert_eq!(shuffled_host.view().pending_command_count(), 0);
    assert!(
        !shuffled_host
            .view()
            .command_ledger()
            .contains_command_id(command_id(101))
    );

    // Receiver input order changes semantics exactly as the canonical "later
    // intent replaces earlier" rule, proving the bridge never reorders.
    let mut direction_first = movement_host();
    let mut analog_first = movement_host();
    let rev_first = direction_first.view().ui_revision();
    let rev_second = analog_first.view().ui_revision();
    let mut first_receiver = NormalLiveInputReceiver::new();
    first_receiver
        .try_enqueue(move_input(
            200,
            Some(rev_first),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    first_receiver
        .try_enqueue(move_input(
            201,
            Some(rev_first),
            NormalMoveInput::analog(32_768, 0).unwrap(),
        ))
        .unwrap();
    first_receiver.commit(&mut direction_first).unwrap();
    let _ = direction_first.step_tick().unwrap();
    assert_eq!(position_raw(&direction_first), (163_840, 0));

    let mut second_receiver = NormalLiveInputReceiver::new();
    second_receiver
        .try_enqueue(move_input(
            200,
            Some(rev_second),
            NormalMoveInput::analog(32_768, 0).unwrap(),
        ))
        .unwrap();
    second_receiver
        .try_enqueue(move_input(
            201,
            Some(rev_second),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    second_receiver.commit(&mut analog_first).unwrap();
    let _ = analog_first.step_tick().unwrap();
    assert_eq!(position_raw(&analog_first), (327_680, 0));
}

// ---------------------------------------------------------------------------
// 5. Queue quota, all movement constructors, delta/catch-up drain-once and
//    held-input stage retention without synthetic repeat commands.
// ---------------------------------------------------------------------------

#[test]
fn movement_constructors_map_all_normal_intents_and_reject_invalid_values() {
    assert_eq!(
        NormalMoveInput::direction(0, 0),
        Err(MovementError::ZeroDirection)
    );
    assert_eq!(
        NormalMoveInput::direction(32_768, 0),
        Err(MovementError::PartialDirection)
    );
    assert_eq!(
        NormalMoveInput::direction(i32::MAX, 0),
        Err(MovementError::OutOfRange)
    );
    assert!(NormalMoveInput::direction(65_536, 65_536).is_ok());
    assert_eq!(
        NormalMoveInput::analog(65_537, 0),
        Err(MovementError::AnalogMagnitudeOutOfRange { raw: 65_537 })
    );
    assert!(matches!(
        NormalMoveInput::walk_to(i32::MAX, 0),
        Err(MovementError::Geometry(_))
    ));
    assert_eq!(NormalMoveInput::stop(), NormalMoveInput::Stop);

    // Analog half-deflection moves exactly 2.5 world units (163_840 raw).
    let mut analog_host = movement_host();
    let mut analog_receiver = NormalLiveInputReceiver::new();
    analog_receiver
        .try_enqueue(move_input(
            1,
            Some(analog_host.view().ui_revision()),
            NormalMoveInput::analog(32_768, 0).unwrap(),
        ))
        .unwrap();
    let planned = analog_receiver.build_command_batch(&analog_host).unwrap();
    assert_eq!(
        planned[0].payload(),
        &ClientCommand::move_analog(32_768, 0).unwrap()
    );
    analog_receiver.commit(&mut analog_host).unwrap();
    let _ = analog_host.step_tick().unwrap();
    assert_eq!(position_raw(&analog_host), (163_840, 0));

    // Canonical full-deflection diagonal command normalizes exactly like the
    // controller and moves (231_704, 231_704) raw per tick.
    let mut diagonal_host = movement_host();
    let mut diagonal_receiver = NormalLiveInputReceiver::new();
    diagonal_receiver
        .try_enqueue(move_input(
            11,
            Some(diagonal_host.view().ui_revision()),
            NormalMoveInput::direction(65_536, 65_536).unwrap(),
        ))
        .unwrap();
    let planned = diagonal_receiver
        .build_command_batch(&diagonal_host)
        .unwrap();
    assert_eq!(
        planned[0].payload(),
        &ClientCommand::move_direction(65_536, 65_536).unwrap()
    );
    diagonal_receiver.commit(&mut diagonal_host).unwrap();
    let _ = diagonal_host.step_tick().unwrap();
    assert_eq!(position_raw(&diagonal_host), (231_704, 231_704));

    // Click-to-walk uses canonical WalkTo semantics (one step toward target).
    let mut walk_host = movement_host();
    let mut walk_receiver = NormalLiveInputReceiver::new();
    walk_receiver
        .try_enqueue(move_input(
            2,
            Some(walk_host.view().ui_revision()),
            NormalMoveInput::walk_to(20 * 65_536, 0).unwrap(),
        ))
        .unwrap();
    let planned = walk_receiver.build_command_batch(&walk_host).unwrap();
    assert_eq!(
        planned[0].payload(),
        &ClientCommand::walk_to(20 * 65_536, 0).unwrap()
    );
    walk_receiver.commit(&mut walk_host).unwrap();
    let _ = walk_host.step_tick().unwrap();
    assert_eq!(position_raw(&walk_host), (327_680, 0));

    // Direction, then pick between ticks, then explicit Stop leaves position
    // unchanged while preserving facing.
    let mut stop_host = movement_host();
    let mut stop_receiver = NormalLiveInputReceiver::new();
    stop_receiver
        .try_enqueue(move_input(
            3,
            Some(stop_host.view().ui_revision()),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    stop_receiver.commit(&mut stop_host).unwrap();
    let _ = stop_host.step_tick().unwrap();
    let offer_revision = stop_host.view().ui_revision();
    stop_receiver
        .try_enqueue(pick_input(4, offer_revision, OpeningSkill::FireBolt))
        .unwrap();
    stop_receiver.commit(&mut stop_host).unwrap();
    stop_host.apply_between_tick_commands().unwrap();
    let before_stop = position_raw(&stop_host);
    stop_receiver
        .try_enqueue(move_input(
            5,
            Some(stop_host.view().ui_revision()),
            NormalMoveInput::Stop,
        ))
        .unwrap();
    let planned = stop_receiver.build_command_batch(&stop_host).unwrap();
    assert_eq!(planned[0].payload(), &ClientCommand::StopMovement);
    stop_receiver.commit(&mut stop_host).unwrap();
    let _ = stop_host.step_tick().unwrap();
    assert_eq!(position_raw(&stop_host), before_stop);
}

#[test]
fn queue_quota_and_host_frame_drain_once_preserve_order_and_held_stage() {
    // Hard bounded queue refuses new events at capacity without touching the
    // accepted game; clear_pending is the only discard path.
    let host = movement_host();
    let mut receiver = NormalLiveInputReceiver::new();
    let initial_save = host.export_save().unwrap();
    assert_eq!(receiver.capacity(), MAX_PENDING_NORMAL_INPUT_EVENTS);
    for index in 0..MAX_PENDING_NORMAL_INPUT_EVENTS {
        receiver
            .try_enqueue(move_input(
                index as u64 + 1,
                None,
                NormalMoveInput::direction(65_536, 0).unwrap(),
            ))
            .unwrap();
    }
    assert_eq!(receiver.len(), MAX_PENDING_NORMAL_INPUT_EVENTS);
    assert_eq!(
        receiver.try_enqueue(move_input(
            9999,
            None,
            NormalMoveInput::direction(65_536, 0).unwrap(),
        )),
        Err(NormalInputError::QueueFull {
            capacity: MAX_PENDING_NORMAL_INPUT_EVENTS
        })
    );
    assert_eq!(receiver.len(), MAX_PENDING_NORMAL_INPUT_EVENTS);
    assert_eq!(host.export_save().unwrap(), initial_save);
    assert_eq!(host.view().pending_command_count(), 0);
    let discarded = receiver.clear_pending();
    assert_eq!(discarded.len(), MAX_PENDING_NORMAL_INPUT_EVENTS);
    assert!(receiver.is_empty());

    // Staged pinned-without-actors Normal world is hostable (no actor
    // projections yet) and stays Playing for host-frame catch-up tests.
    let mut world_host = pinned_world_host();
    assert_eq!(world_host.view().mode(), GameModeKind::Normal);
    let initial_save = world_host.export_save().unwrap();
    let mut accumulator = HostFrameAccumulator::new();
    let drain: NormalInputDrainFn = drain_pending_commands;
    let pause_fn: NormalInputTransitionFn = pause_host_controller;
    let resume_fn: NormalInputTransitionFn = resume_host_controller;
    assert_eq!(
        drain(&mut receiver, &mut world_host).unwrap(),
        NormalInputOutcome::Idle
    );
    assert_eq!(world_host.export_save().unwrap(), initial_save);

    // Adversarial zero frame emits no ticks and does not consume input.
    let zero = world_host
        .advance_host_frame(&mut accumulator, 0.0)
        .unwrap();
    assert_eq!(zero.planned_ticks, 0);
    assert_eq!(zero.ticks_executed, 0);
    assert_eq!(world_host.view().tick(), tick(0));
    assert_eq!(world_host.export_save().unwrap(), initial_save);

    // Ordered cohort for one target tick: later analog intent replaces the
    // earlier direction intent when the tick executes.
    let revision = world_host.view().ui_revision();
    receiver
        .try_enqueue(move_input(
            50,
            Some(revision),
            NormalMoveInput::direction(65_536, 0).unwrap(),
        ))
        .unwrap();
    receiver
        .try_enqueue(move_input(
            51,
            Some(revision),
            NormalMoveInput::analog(32_768, 0).unwrap(),
        ))
        .unwrap();
    let NormalInputOutcome::Commands(receipt) = drain(&mut receiver, &mut world_host).unwrap()
    else {
        panic!("expected command receipt");
    };
    assert_eq!(receipt.admitted, vec![command_id(50), command_id(51)]);
    assert_eq!(receipt.target_tick, tick(1));
    assert_eq!(receipt.next_seq, Some(2));
    assert!(receiver.is_empty());
    assert_eq!(world_host.view().pending_command_count(), 2);
    let admitted_save = world_host.export_save().unwrap();

    // Draining again is Idle and never repeats the consumed commands.
    assert_eq!(
        drain(&mut receiver, &mut world_host).unwrap(),
        NormalInputOutcome::Idle
    );
    assert_eq!(world_host.export_save().unwrap(), admitted_save);

    // A zero frame after admission also does not execute the queued cohort.
    let zero = world_host
        .advance_host_frame(&mut accumulator, 0.0)
        .unwrap();
    assert_eq!(zero.ticks_executed, 0);
    assert_eq!(world_host.export_save().unwrap(), admitted_save);

    // One 0.2 s catch-up frame plans/executes exactly 6 ticks. Tick 1 consumes
    // both admitted commands (last analog wins, 2.5 units); ticks 2-6 retain
    // the canonical Analog stage via KeepCurrent without any synthetic repeats.
    let catch_up = world_host
        .advance_host_frame(&mut accumulator, 0.2)
        .unwrap();
    assert_eq!(catch_up.planned_ticks, 6);
    assert_eq!(catch_up.ticks_executed, 6);
    assert!(!catch_up.interrupted);
    assert_eq!(world_host.view().tick(), tick(6));
    assert_eq!(world_host.view().pending_command_count(), 0);
    assert_eq!(position_raw(&world_host), (983_040, 0)); // 6 * 2.5 units
    assert!(
        world_host
            .view()
            .command_ledger()
            .contains_command_id(command_id(50))
    );
    assert!(
        world_host
            .view()
            .command_ledger()
            .contains_command_id(command_id(51))
    );
    let ledger_after_first = world_host.view().command_ledger().snapshot().unwrap();

    // Another catch-up frame continues held movement through the authoritative
    // stage only: no new command was synthesized by the bridge, receiver or
    // queue, and the ledger/ids stay identical.
    assert_eq!(
        drain(&mut receiver, &mut world_host).unwrap(),
        NormalInputOutcome::Idle
    );
    let catch_up_2 = world_host
        .advance_host_frame(&mut accumulator, 0.2)
        .unwrap();
    assert_eq!(catch_up_2.ticks_executed, 6);
    assert_eq!(world_host.view().tick(), tick(12));
    assert_eq!(world_host.view().pending_command_count(), 0);
    assert_eq!(position_raw(&world_host), (1_966_080, 0)); // 12 * 2.5 units
    assert_eq!(
        world_host.view().command_ledger().snapshot().unwrap(),
        ledger_after_first
    );

    // Host transition hooks are usable as function pointers and preserve order.
    let mut transition_receiver = NormalLiveInputReceiver::new();
    let paused = pause_fn(&mut transition_receiver, &mut world_host).unwrap();
    assert!(matches!(paused.state, PlayState::Paused));
    let resumed = resume_fn(&mut transition_receiver, &mut world_host).unwrap();
    assert!(matches!(resumed.state, PlayState::Playing));
    assert_eq!(world_host.view().tick(), tick(12));
}

// ---------------------------------------------------------------------------
// 6. Synthetic controller is rejected by the existing host gate, never bridged.
// ---------------------------------------------------------------------------

#[test]
fn synthetic_controller_is_rejected_by_existing_host_gate_before_input_bridge() {
    let synthetic = Game::new(d2s_sim::GameInit::synthetic(0, session())).unwrap();
    let error = NormalController::from_game(synthetic).unwrap_err();
    assert_eq!(
        error,
        NormalHostError::WrongMode {
            found: GameModeKind::Synthetic
        }
    );
    // Fresh controlled seed/generation remains explicit in the test setup.
}

// ---------------------------------------------------------------------------
// 7. Bounded Normal level-2 offer input: immutable epoch/index/card-key
//    validation, required UI revision, keep-goal negatives and resume fencing.
// ---------------------------------------------------------------------------

fn natural_normal_offer_spawns() -> Vec<d2s_sim::normal_world::StagedSpawnRequest> {
    use d2s_sim::monster::{MonsterId, MonsterKind};
    use d2s_sim::projection::WorldFacing;
    vec![
        (1u32, 45, -6),
        (2, 45, 6),
        (3, 52, -3),
        (4, 52, 3),
        (5, 60, 0),
    ]
    .into_iter()
    .map(|(id, x, y)| {
        d2s_sim::normal_world::StagedSpawnRequest::new(
            MonsterId::new(id),
            MonsterKind::Fallen1,
            WorldPosition::from_units(x, y).expect("bounded spawn"),
            WorldFacing::WEST,
        )
    })
    .collect()
}

fn drive_host_to_normal_offer(host: &mut NormalController) -> d2s_sim::normal_offers::OfferHand {
    for _ in 0..220 {
        match host.step_tick().expect("tick execution") {
            TickOutcome::Stepped(report) => {
                if let PlayState::LevelUp(level) = &report.post_state {
                    assert_eq!(level.offer, LevelUpOffer::NormalLevelUp);
                    return host
                        .view()
                        .offer_hand()
                        .expect("immutable normal offer hand")
                        .clone();
                }
                assert!(matches!(report.post_state, PlayState::Playing));
            }
            TickOutcome::NoAdvance(other) => panic!("unexpected no-advance {other:?}"),
        }
    }
    panic!("normal level-2 offer was not reached");
}

fn normal_offer_host() -> (NormalController, d2s_sim::normal_offers::OfferHand) {
    let content = normal_static_content().expect("verified normal runtime bundle");
    let game = Game::new_normal_staged(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_normal_offer_spawns()),
    )
    .expect("staged Normal game");
    let mut host = NormalController::from_game(game).expect("fresh staged Normal host");
    let hand = drive_host_to_normal_offer(&mut host);
    (host, hand)
}

#[test]
fn normal_level_two_offer_input_requires_ui_revision_epoch_and_canonical_card_key() {
    use d2s_sim::normal_offers::{NormalOfferError, OfferEpoch};
    let (mut host, hand) = normal_offer_host();
    let supported_index = (0..3u8)
        .find(|index| {
            matches!(
                host.view().normal_offer_card_application(*index),
                Ok(d2s_sim::normal_offers::OfferCardApplication::SupportedHeldSkillLevelTwo { .. })
            )
        })
        .expect("one supported held-skill card in the immutable hand");
    let unsupported_index = (0..3u8)
        .find(|index| {
            matches!(
                host.view().normal_offer_card_application(*index),
                Ok(d2s_sim::normal_offers::OfferCardApplication::Unsupported(_))
            )
        })
        .expect("unsupported cards remain in the hand");
    let supported_key = hand.offered_card_keys[usize::from(supported_index)];
    let other_key = hand
        .offered_card_keys
        .iter()
        .copied()
        .find(|key| *key != supported_key)
        .expect("distinct offered card key");
    let epoch = hand.offer_epoch;
    let revision = host.view().ui_revision();
    let previous_revision =
        d2s_sim::UiRevision::new(revision.get() - 1).expect("previous bounded revision");
    let baseline = host.export_save().unwrap();
    let baseline_rng = host.view().rng_snapshots();
    let baseline_draws = host.view().gameplay_draws();
    let cooldown_before = host
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
        .remaining_units();
    let mut receiver = NormalLiveInputReceiver::new();

    // Missing UI revision is refused locally for both normal pick and skip (no None shortcut).
    for (id, action) in [
        (
            100u64,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ),
        (
            101,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: epoch,
            },
        ),
    ] {
        receiver
            .try_enqueue(NormalCommandInput::new(command_id(id), None, action))
            .expect("queue capacity");
        assert_eq!(
            receiver.commit(&mut host).unwrap_err(),
            NormalInputError::Rejected {
                index: 0,
                reason: NormalInputRejectReason::NormalOfferRequiresUiRevision,
            }
        );
        assert_eq!(receiver.len(), 1);
        assert_eq!(receiver.clear_pending().len(), 1);
        assert_eq!(host.export_save().unwrap(), baseline);
    }

    // Opening-skill selection cannot select a Normal level-2 offer.
    receiver
        .try_enqueue(pick_input(102, revision, OpeningSkill::FireBolt))
        .unwrap();
    assert_eq!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalLevelUpRequiresEpochAndCardKey,
        }
    );
    assert_eq!(host.export_save().unwrap(), baseline);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Wrong epoch, wrong key at the supported index, reordered key/index and an unsupported
    // offered card all fail read-only authority validation with no mutation/admission.
    let wrong_epoch = OfferEpoch::try_new(epoch.get() + 1).unwrap();
    let unsupported_key = hand.offered_card_keys[usize::from(unsupported_index)];
    // Explicit cases (clearer than a tuple table across key coincidences).
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(110),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: wrong_epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ))
        .unwrap();
    assert_eq!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::StaleOffer {
                    expected: wrong_epoch,
                    found: epoch,
                },
            },
        }
    );
    assert_eq!(host.export_save().unwrap(), baseline);
    assert_eq!(receiver.clear_pending().len(), 1);

    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(111),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: supported_index,
                expected_card_key: other_key,
            },
        ))
        .unwrap();
    assert_eq!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::CardKeyMismatch {
                    index: supported_index,
                    expected: other_key,
                    found: supported_key,
                },
            },
        }
    );
    assert_eq!(host.export_save().unwrap(), baseline);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Duplicate/other index mismatch: the canonical card key belongs to another index.
    let other_index = (0..3u8)
        .find(|index| hand.offered_card_keys[usize::from(*index)] == other_key)
        .expect("other key index exists");
    assert_ne!(other_index, supported_index);
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(112),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: supported_index,
                expected_card_key: other_key,
            },
        ))
        .unwrap();
    assert!(matches!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::CardKeyMismatch { .. }
            }
        }
    ));
    assert_eq!(host.export_save().unwrap(), baseline);
    receiver.clear_pending();

    // Reordered index/key pair: the supported key paired with another card's index fails typed
    // against the immutable hand (never relabelled/found by position).
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(118),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: other_index,
                expected_card_key: supported_key,
            },
        ))
        .unwrap();
    assert!(matches!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::CardKeyMismatch { index, expected, found }
            }
        } if index == other_index && expected == supported_key && found == other_key
    ));
    assert_eq!(host.export_save().unwrap(), baseline);
    receiver.clear_pending();

    // Out-of-range index fails typed against the immutable hand with no mutation.
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(119),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: 9,
                expected_card_key: supported_key,
            },
        ))
        .unwrap();
    assert_eq!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::HandIndexOutOfRange {
                    index: 9,
                    offered: 3,
                },
            },
        }
    );
    assert_eq!(host.export_save().unwrap(), baseline);
    receiver.clear_pending();

    // Unsupported offered card stays in the hand and fails typed (never filtered/no-op).
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(113),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: unsupported_index,
                expected_card_key: unsupported_key,
            },
        ))
        .unwrap();
    let unsupported_error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        unsupported_error,
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::CardUnsupported { card_key, .. }
            }
        } if card_key == unsupported_key
    ));
    assert_eq!(host.export_save().unwrap(), baseline);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Stale displayed UI revision is rejected atomically at canonical admission; no
    // local epoch/key shortcut bypasses the guard.
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(114),
            previous_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ))
        .unwrap();
    let stale_error = receiver.commit(&mut host).unwrap_err();
    assert!(matches!(
        stale_error,
        NormalInputError::AdmissionRejected(ref rejection)
            if matches!(
                rejection.reasons[0].kind,
                CommandRejectKind::StaleUiRevision { expected, found }
                    if expected == revision.get() && found == previous_revision.get()
            )
    ));
    assert_eq!(host.export_save().unwrap(), baseline);
    assert_eq!(host.view().rng_snapshots(), baseline_rng);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Valid normal pick: expected epoch/index/card key validated against the same authority
    // view, canonical PickCard { index } produced with the exact UI revision, no extra RNG or
    // time; between-tick resolution applies the held rank 1 -> 2 and preserves cooldown.
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(115),
            revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ))
        .unwrap();
    let planned = receiver.build_command_batch(&host).unwrap();
    assert_eq!(planned.len(), 1);
    assert_eq!(
        planned[0].payload(),
        &ClientCommand::PickCard {
            index: supported_index
        }
    );
    assert_eq!(planned[0].expected_ui_revision(), Some(revision.get()));
    let NormalInputOutcome::Commands(receipt) = receiver.commit(&mut host).unwrap() else {
        panic!("pick admission expected");
    };
    assert_eq!(receipt.admitted, vec![command_id(115)]);
    assert_eq!(host.view().pending_command_count(), 1);
    assert!(matches!(
        host.view().state(),
        PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
    ));
    assert_eq!(
        host.view()
            .normal_world()
            .unwrap()
            .skills()
            .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
        Some(d2s_sim::skill_casts::SkillRank::LEVEL_ONE)
    );
    assert_eq!(host.view().rng_snapshots(), baseline_rng);
    // Admission alone does not mutate the modal/world; between-tick resolution does.
    let between = host.apply_between_tick_commands().unwrap();
    assert_eq!(between.applied, vec![command_id(115)]);
    assert!(matches!(between.state, PlayState::Playing));
    assert_eq!(host.view().rng_snapshots(), baseline_rng);
    assert_eq!(host.view().gameplay_draws(), baseline_draws);
    {
        let view = host.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert!(view.offer_hand().is_none());
    }
    let after_pick = host.export_save().unwrap();

    // Duplicate/replayed normal selection after resolution is refused typed with no mutation.
    let current_revision = host.view().ui_revision();
    receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(116),
            current_revision,
            NormalCommandAction::PickNormalLevelUpCard {
                expected_offer_epoch: epoch,
                index: supported_index,
                expected_card_key: supported_key,
            },
        ))
        .unwrap();
    assert_eq!(
        receiver.commit(&mut host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::NoOpenNormalOffer,
            },
        }
    );
    assert_eq!(host.export_save().unwrap(), after_pick);
    assert_eq!(receiver.clear_pending().len(), 1);

    // Host save/resume of the resolved Playing state preserves rank 2, cooldown and epoch
    // runtime; a fresh session's stale hand/UI expectations cannot mutate the resumed state.
    host.publish_frame(&NormalAnimationFacts::new())
        .expect("post-pick HUD publishes");
    let bundle = host.export_save_bundle().expect("post-pick bundle");
    let content = normal_static_content().unwrap();
    let mut cursor = d2s_client_api::FrameCursor::new();
    let mut resumed = NormalController::load_normal_staged_save_resuming_cursor(
        bundle,
        &mut cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("post-pick bundle resumes");
    assert_eq!(resumed.view().state(), &PlayState::Playing);
    {
        let view = resumed.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_TWO)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
                .remaining_units(),
            cooldown_before
        );
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 2);
        assert_eq!(view.normal_world().unwrap().pending_level_ups(), 0);
    }
    let resumed_save = resumed.export_save().unwrap();
    let mut resumed_receiver = NormalLiveInputReceiver::new();
    for (id, payload) in [
        (
            120u64,
            ClientCommand::PickCard {
                index: supported_index,
            },
        ),
        (121, ClientCommand::SkipCards),
    ] {
        // A stale historical hand expectation against the resumed Playing state is refused
        // before admission by read-only authority validation.
        resumed_receiver
            .try_enqueue(NormalCommandInput::with_ui_revision(
                command_id(id),
                previous_revision,
                if id == 120 {
                    NormalCommandAction::PickNormalLevelUpCard {
                        expected_offer_epoch: epoch,
                        index: supported_index,
                        expected_card_key: supported_key,
                    }
                } else {
                    NormalCommandAction::SkipNormalLevelUp {
                        expected_offer_epoch: epoch,
                    }
                },
            ))
            .unwrap();
        assert!(matches!(
            resumed_receiver.commit(&mut resumed).unwrap_err(),
            NormalInputError::Rejected {
                index: 0,
                reason: NormalInputRejectReason::NormalOfferRejected { .. }
            }
        ));
        assert_eq!(resumed.export_save().unwrap(), resumed_save);
        assert_eq!(resumed_receiver.clear_pending().len(), 1);
        // A raw canonical admission of the historical command is rejected typed as well.
        let seq = resumed.view().next_expected_seq().unwrap();
        let envelope = resumed
            .command_envelope(
                command_id(id + 10),
                seq,
                Some(previous_revision.get()),
                payload,
            )
            .unwrap();
        let rejection = resumed.apply_commands(vec![envelope]).unwrap_err();
        assert!(matches!(
            rejection.reasons[0].kind,
            CommandRejectKind::StateInconsistent {
                state: "playing",
                ..
            } | CommandRejectKind::StaleUiRevision { .. }
        ));
        assert_eq!(resumed.export_save().unwrap(), resumed_save);
    }

    // Skip with a stale/missing revision and wrong epoch is refused without mutation; fresh
    // host valid skip uses the authoritative counter and emits canonical SkipCards.
    let (mut skip_host, skip_hand) = normal_offer_host();
    let skip_revision = skip_host.view().ui_revision();
    let skip_baseline = skip_host.export_save().unwrap();
    let skip_rng = skip_host.view().rng_snapshots();
    let skip_cooldown = skip_host
        .view()
        .normal_world()
        .unwrap()
        .skills()
        .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
        .remaining_units();
    let mut skip_receiver = NormalLiveInputReceiver::new();
    skip_receiver
        .try_enqueue(NormalCommandInput::new(
            command_id(130),
            None,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: skip_hand.offer_epoch,
            },
        ))
        .unwrap();
    assert_eq!(
        skip_receiver.commit(&mut skip_host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRequiresUiRevision,
        }
    );
    assert_eq!(skip_host.export_save().unwrap(), skip_baseline);
    skip_receiver.clear_pending();
    skip_receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(131),
            skip_revision,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: OfferEpoch::try_new(skip_hand.offer_epoch.get() + 1).unwrap(),
            },
        ))
        .unwrap();
    assert_eq!(
        skip_receiver.commit(&mut skip_host).unwrap_err(),
        NormalInputError::Rejected {
            index: 0,
            reason: NormalInputRejectReason::NormalOfferRejected {
                reason: NormalOfferError::StaleOffer {
                    expected: OfferEpoch::try_new(skip_hand.offer_epoch.get() + 1).unwrap(),
                    found: skip_hand.offer_epoch,
                },
            },
        }
    );
    assert_eq!(skip_host.export_save().unwrap(), skip_baseline);
    skip_receiver.clear_pending();
    skip_receiver
        .try_enqueue(NormalCommandInput::with_ui_revision(
            command_id(132),
            skip_revision,
            NormalCommandAction::SkipNormalLevelUp {
                expected_offer_epoch: skip_hand.offer_epoch,
            },
        ))
        .unwrap();
    let planned = skip_receiver.build_command_batch(&skip_host).unwrap();
    assert_eq!(planned[0].payload(), &ClientCommand::SkipCards);
    let NormalInputOutcome::Commands(receipt) = skip_receiver.commit(&mut skip_host).unwrap()
    else {
        panic!("skip admission expected");
    };
    assert_eq!(receipt.admitted, vec![command_id(132)]);
    let between = skip_host.apply_between_tick_commands().unwrap();
    assert!(matches!(between.state, PlayState::Playing));
    assert_eq!(skip_host.view().rng_snapshots(), skip_rng);
    {
        let view = skip_host.view();
        let world = view.normal_world().unwrap();
        assert_eq!(
            world
                .skills()
                .rank_of_skill(d2s_sim::skill_casts::SkillKind::FireBolt),
            Some(d2s_sim::skill_casts::SkillRank::LEVEL_ONE)
        );
        assert_eq!(
            world
                .skills()
                .cooldown(d2s_sim::skill_casts::SkillKind::FireBolt)
                .remaining_units(),
            skip_cooldown
        );
        assert_eq!(world.pending_level_ups(), 0);
        assert_eq!(view.normal_offer_runtime().unwrap().skip_remaining, 1);
        assert_eq!(
            view.normal_offer_runtime().unwrap().next_offer_epoch.get(),
            2
        );
    }

    // Frame v6 / UI v2 can now inspect and export a save bundle at the still-open
    // Normal level-2 offer state. The saved checkpoint remains the real prior
    // published boundary (tick 0 HUD); loading resumes at the offer tick and the
    // first required keyframe publishes the current-bound NormalOffer without
    // resurrecting an opening hand, stale epoch or pre-offer UI.
    let content = normal_static_content().unwrap();
    let open_game = Game::new_normal_staged(
        NormalGameInit::fresh_start(0x1234_5678, session()),
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
        NormalStagedFixture::pinned_opening(OpeningSkill::FireBolt, natural_normal_offer_spawns()),
    )
    .unwrap();
    let mut open_host = NormalController::from_game(open_game).unwrap();
    open_host
        .publish_frame(&NormalAnimationFacts::new())
        .expect("tick-0 frame publishes");
    let pre_offer_checkpoint = open_host
        .export_presentation_checkpoint()
        .expect("pre-offer checkpoint");
    let open_hand = drive_host_to_normal_offer(&mut open_host);
    let open_save = open_host.export_save().unwrap();
    let bundle = open_host
        .export_save_bundle()
        .expect("v6 export_save_bundle supports the open NormalOffer boundary");
    assert_eq!(bundle.save(), &open_save);
    assert_eq!(open_host.export_save().unwrap(), open_save);
    // Loading the pre-offer presentation checkpoint with this v6 save is also a
    // valid exact prior accepted boundary: the cursor is resumed at the saved
    // header but remains empty/latched until the first required keyframe, which
    // publishes the current-bound NormalOffer at the offer tick (no opening-hand
    // resurrection or stale epoch/UI).
    let stale_bundle = d2s_host::NormalSaveBundle::new(open_save.clone(), pre_offer_checkpoint)
        .expect("early structural pairing accepts metadata");
    stale_bundle
        .validate()
        .expect("v6 open-offer save pairs with the prior boundary");
    let mut untouched_cursor = d2s_client_api::FrameCursor::new();
    let mut pre_offer_resumed = NormalController::load_normal_staged_save_resuming_cursor(
        stale_bundle,
        &mut untouched_cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("pre-offer checkpoint resumes the v6 open offer at the authoritative tick");
    assert_eq!(untouched_cursor.snapshot(), None);
    assert!(untouched_cursor.needs_keyframe());
    assert_eq!(pre_offer_resumed.view().offer_hand(), Some(&open_hand));
    assert_eq!(pre_offer_resumed.view().tick(), open_host.view().tick());
    let pre_offer_recovery = publish_normal_presentation(&mut pre_offer_resumed)
        .expect("resumed pre-offer boundary publishes current-bound NormalOffer keyframe");
    assert!(pre_offer_recovery.frame().is_keyframe());
    let pre_offer_sealed = pre_offer_recovery
        .sealed_normal_offer()
        .expect("recovery keyframe embeds current-bound NormalOffer");
    assert_eq!(
        pre_offer_sealed.offer().epoch().get(),
        open_hand.offer_epoch.get()
    );
    assert_eq!(
        pre_offer_sealed.offer().opened_tick().get(),
        open_hand.opened_tick.get()
    );
    untouched_cursor
        .apply(pre_offer_recovery.frame().clone())
        .expect("resumed cursor accepts first current-bound NormalOffer keyframe");
    assert!(matches!(
        untouched_cursor.ui().unwrap().screen,
        UiScreen::NormalOffer(_)
    ));
    assert_eq!(
        untouched_cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .epoch()
            .get(),
        open_hand.offer_epoch.get()
    );
    // The actual exported bundle loads with the current presentation boundary and
    // resumes the immutable hand without a cursor history reset.
    let mut resumed_cursor = d2s_client_api::FrameCursor::new();
    let mut resumed = NormalController::load_normal_staged_save_resuming_cursor(
        bundle,
        &mut resumed_cursor,
        content.base_manifest(),
        content.opening_manifest(),
        content.encounter_manifest(),
    )
    .expect("v6 bundle loads at the open NormalOffer boundary");
    assert_eq!(resumed.view().offer_hand(), Some(&open_hand));
    assert_eq!(resumed.view().tick(), open_host.view().tick());
    assert_eq!(resumed.view().ui_revision(), open_host.view().ui_revision());
    assert!(resumed.publisher().requires_keyframe());
    let recovered = publish_normal_presentation(&mut resumed)
        .expect("first resumed keyframe publishes current-bound NormalOffer");
    assert!(recovered.frame().is_keyframe());
    assert_eq!(
        recovered.opening_offer(),
        &d2s_host::NormalOpeningOfferFacts::NormalLevelUp
    );
    let sealed = recovered
        .sealed_normal_offer()
        .expect("resumed recovery keyframe embeds current-bound sealed NormalOffer");
    assert_eq!(sealed.offer().epoch().get(), open_hand.offer_epoch.get());
    assert_eq!(
        sealed.offer().opened_tick().get(),
        open_hand.opened_tick.get()
    );
    resumed_cursor
        .apply(recovered.frame().clone())
        .expect("resumed cold-compatible cursor accepts recovery keyframe");
    assert!(matches!(
        resumed_cursor.ui().unwrap().screen,
        UiScreen::NormalOffer(_)
    ));
    let _ = (planned, other_index);
}
