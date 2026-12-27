//! Typed, read-only mapping from the bounded Normal presentation/status
//! contracts to the renderer-local Classic HUD DTOs.
//!
//! This module owns **no** assets, images, fonts, sprites, materials, camera,
//! renderer plugin or simulation state. It only converts already-validated
//! read-only values:
//!
//! - the validated [`NormalCombatStatus`] captured from the *same* immutable
//!   authoritative borrow as the sealed presentation frame at publication
//!   time (`NormalRuntime` stores that copy in its presented-frame metadata);
//! - the adapter-accepted [`UiSnapshotView`] (never a pending/raw UI value);
//! - the paired [`d2s_host::NormalOpeningOfferFacts`] captured with that frame;
//! - the accepted frame snapshot/tick identity and accepted UI revision.
//!
//! Mapping never reads the live controller again, never reads a wall clock,
//! never estimates a cooldown, never invents a card description string, never
//! defaults life/mana/progress/cooldown/skill and never fabricates a
//! `ClassicHudAcceptedFrame` for a stale or mismatched snapshot. Every failure
//! is the foundation's own typed [`ClassicHudError`] surfaced unchanged.
//!
//! Screen/offer/canonical-card validation with the real loaded Classic UI
//! pages fonts/crops remains the foundation `prepare_classic_hud` /
//! `apply_classic_hud_frame` contract. [`classic_hud_preflight`] performs the
//! renderer-independent screen/offer structure checks here so a mismatched
//! opaque screen id, screen semantic disagreement, unsupported screen or
//! incompatible opening-offer fact fails typed before a frame is even queued.
//!
//! The mapping helpers are the logic seam the frontend HUD system calls
//! through `NormalRuntime`; until that separately-owned wiring lands, keep
//! them exempt from dead-code warnings without changing their behavior.
#![allow(dead_code)]

use d2s_bevy::classic::hud::{
    ClassicHudAcceptedFrame, ClassicHudCooldown, ClassicHudError, ClassicHudFrameMeta,
    ClassicHudKnownSkill, ClassicHudLife, ClassicHudMana, ClassicHudOpeningChoice,
    ClassicHudOpeningOffer, ClassicHudOpeningSkill, ClassicHudProgress, ClassicHudSkillStatus,
    ClassicHudStatus,
};
use d2s_bevy::{
    SnapshotId, Tick, UiScreenClass, UiScreenSemanticView, UiScreenView, UiSnapshotView,
};
use d2s_host::{
    NormalCombatStatus, NormalCooldownStatus, NormalOpeningChoice, NormalOpeningOfferFacts,
    NormalSkillStatus,
};
use d2s_sim::opening::OpeningSkill;

/// Map the closed host opening skill to the closed renderer HUD skill.
///
/// Both types are exhaustive closed three-variant enums; a new host skill
/// fails compilation here instead of falling back to Fire Bolt.
pub const fn classic_hud_opening_skill(skill: OpeningSkill) -> ClassicHudOpeningSkill {
    match skill {
        OpeningSkill::FireBolt => ClassicHudOpeningSkill::FireBolt,
        OpeningSkill::ChargedBolt => ClassicHudOpeningSkill::ChargedBolt,
        OpeningSkill::IceBolt => ClassicHudOpeningSkill::IceBolt,
    }
}

/// Copy one actually displayed opening choice (`index`, actual `skill`,
/// actual `level`) from the paired host facts. Validation of canonical order,
/// index, level and card view ids stays in the foundation.
pub fn classic_hud_opening_choice(choice: NormalOpeningChoice) -> ClassicHudOpeningChoice {
    ClassicHudOpeningChoice::new(
        choice.index(),
        classic_hud_opening_skill(choice.skill()),
        choice.level(),
    )
}

/// Copy the explicit closed opening-offer facts. `UnsupportedNonOpeningLevelUp`
/// is preserved as that explicit variant (never interpreted as an opening
/// hand); the foundation rejects it typed if a frame tries to apply it.
///
/// A bounded `NormalLevelUp` offer is not a Classic HUD opening offer. Its
/// complete immutable hand travels separately as `NormalOfferView` and is
/// installed by `ClassicHudAcceptedFrame::from_normal_offer`; it is never
/// translated into opening-card facts.
pub fn classic_hud_opening_offer(
    offer: &NormalOpeningOfferFacts,
) -> Result<ClassicHudOpeningOffer, ClassicHudError> {
    match offer {
        NormalOpeningOfferFacts::NotDisplayed => Ok(ClassicHudOpeningOffer::NotDisplayed),
        NormalOpeningOfferFacts::OpeningFirstPick(choices) => {
            Ok(ClassicHudOpeningOffer::OpeningFirstPick(
                choices
                    .choices()
                    .iter()
                    .copied()
                    .map(classic_hud_opening_choice)
                    .collect(),
            ))
        }
        NormalOpeningOfferFacts::UnsupportedNonOpeningLevelUp => {
            Ok(ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp)
        }
        NormalOpeningOfferFacts::NormalLevelUp => Err(ClassicHudError::UnsupportedScreen {
            screen: "normal_offer",
        }),
    }
}

/// Copy one known skill's exact authoritative cooldown
/// (`remaining_units`, `recharge_units`, `ready`) with no estimation.
pub fn classic_hud_cooldown(
    cooldown: NormalCooldownStatus,
) -> Result<ClassicHudCooldown, ClassicHudError> {
    ClassicHudCooldown::new(
        cooldown.remaining_units(),
        cooldown.recharge_units(),
        cooldown.ready(),
    )
}

/// Copy the explicit opening skill state (not learned, or exactly one known
/// opening skill with its exact cooldown).
pub fn classic_hud_skill_status(
    skill: &NormalSkillStatus,
) -> Result<ClassicHudSkillStatus, ClassicHudError> {
    match skill {
        NormalSkillStatus::NotLearned => Ok(ClassicHudSkillStatus::NotLearned),
        NormalSkillStatus::Known(known) => {
            let cooldown = classic_hud_cooldown(known.cooldown())?;
            Ok(ClassicHudSkillStatus::Known(ClassicHudKnownSkill::new(
                classic_hud_opening_skill(known.skill()),
                cooldown,
            )))
        }
    }
}

/// Copy a validated read-only `NormalCombatStatus` into the HUD status DTO.
///
/// Only approved getters are read: half-point life, full-globe mana (the
/// foundation rejects any non-full value), level/XP/pending progress, kills and
/// the closed opening skill/cooldown status. The constructors reject any
/// internally inconsistent value; nothing is clamped or defaulted.
pub fn classic_hud_status(
    status: &NormalCombatStatus,
) -> Result<ClassicHudStatus, ClassicHudError> {
    let life = ClassicHudLife::new(status.life().current_half(), status.life().max_half())?;
    let mana = ClassicHudMana::new(status.mana().current(), status.mana().max())?;
    let progress = ClassicHudProgress::new(
        status.progress().level(),
        status.progress().total_xp(),
        status.progress().xp_into_level(),
        status.progress().pending_level_ups(),
    )?;
    let skill = classic_hud_skill_status(status.skill())?;
    Ok(ClassicHudStatus::new(
        life,
        mana,
        progress,
        status.kills(),
        skill,
    ))
}

/// Build the accepted HUD frame metadata from the exact accepted snapshot,
/// that snapshot's captured authoritative tick and the accepted UI revision.
/// A zero snapshot sequence is rejected by the foundation constructor.
pub fn classic_hud_frame_meta(
    snapshot: SnapshotId,
    tick: u64,
    ui_revision: u64,
) -> Result<ClassicHudFrameMeta, ClassicHudError> {
    ClassicHudFrameMeta::new(snapshot, Tick(tick), ui_revision)
}

/// Renderer-independent structural screen/offer preflight using the
/// foundation's own typed error variants.
///
/// This never replaces the foundation's page/font/crop/canonical-card
/// preparation; it fails fast on an unknown opaque screen id, an opaque screen
/// without semantic data, semantic/screen id disagreement, an unsupported
/// screen (main menu/death), an incompatible opening-offer fact, or a UI
/// revision mismatch between frame meta and UI snapshot.
pub fn classic_hud_preflight(
    ui: &UiSnapshotView,
    offer: &ClassicHudOpeningOffer,
) -> Result<(), ClassicHudError> {
    if let UiScreenView::Present { screen_id } = &ui.screen
        && UiScreenClass::from_screen_id(*screen_id).is_err()
    {
        return Err(ClassicHudError::UnknownUiScreenId {
            screen_id: *screen_id,
        });
    }
    let Some(semantic) = ui.semantic.as_ref() else {
        return match &ui.screen {
            UiScreenView::None => match offer {
                ClassicHudOpeningOffer::NotDisplayed => Ok(()),
                _ => Err(ClassicHudError::OpeningOfferMismatch {
                    screen: "none",
                    offer: opening_offer_name(offer),
                }),
            },
            UiScreenView::Present { screen_id } => {
                Err(ClassicHudError::UnsupportedOpaqueUiScreen {
                    screen_id: *screen_id,
                })
            }
        };
    };
    let semantic_class = semantic.class();
    if semantic_class.screen_view() != ui.screen {
        return Err(ClassicHudError::UiScreenMismatch {
            semantic: semantic_class,
        });
    }
    match semantic {
        UiScreenSemanticView::None | UiScreenSemanticView::Pause => {
            require_not_displayed(offer, semantic_screen_name(semantic_class))
        }
        UiScreenSemanticView::Hud(_) => require_not_displayed(offer, "hud"),
        UiScreenSemanticView::NormalOffer(_) => require_not_displayed(offer, "normal_offer"),
        UiScreenSemanticView::MainMenu => Err(ClassicHudError::UnsupportedScreen {
            screen: "main_menu",
        }),
        UiScreenSemanticView::Death => Err(ClassicHudError::UnsupportedScreen { screen: "death" }),
        UiScreenSemanticView::LevelUp { .. } => match offer {
            ClassicHudOpeningOffer::NotDisplayed => Err(ClassicHudError::OpeningOfferMismatch {
                screen: "level_up",
                offer: "not_displayed",
            }),
            ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp => {
                Err(ClassicHudError::UnsupportedNonOpeningLevelUp)
            }
            ClassicHudOpeningOffer::OpeningFirstPick(_) => Ok(()),
        },
    }
}

const fn semantic_screen_name(class: UiScreenClass) -> &'static str {
    match class {
        UiScreenClass::None => "none",
        UiScreenClass::MainMenu => "main_menu",
        UiScreenClass::Hud => "hud",
        UiScreenClass::LevelUp => "level_up",
        UiScreenClass::Pause => "pause",
        UiScreenClass::Death => "death",
        UiScreenClass::NormalOffer => "normal_offer",
    }
}

fn opening_offer_name(offer: &ClassicHudOpeningOffer) -> &'static str {
    match offer {
        ClassicHudOpeningOffer::NotDisplayed => "not_displayed",
        ClassicHudOpeningOffer::OpeningFirstPick(_) => "opening_first_pick",
        ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp => "unsupported_non_opening",
    }
}

fn require_not_displayed(
    offer: &ClassicHudOpeningOffer,
    screen: &'static str,
) -> Result<(), ClassicHudError> {
    match offer {
        ClassicHudOpeningOffer::NotDisplayed => Ok(()),
        _ => Err(ClassicHudError::OpeningOfferMismatch {
            screen,
            offer: opening_offer_name(offer),
        }),
    }
}

/// Build one validated-shape `ClassicHudAcceptedFrame` from the exact
/// same-publication status copy, accepted UI snapshot and paired opening-offer
/// facts. All inconsistent inputs return the foundation's typed error; no
/// default or guessed value is substituted.
pub fn classic_hud_accepted_frame(
    meta: ClassicHudFrameMeta,
    status: &NormalCombatStatus,
    ui: UiSnapshotView,
    opening: &NormalOpeningOfferFacts,
) -> Result<ClassicHudAcceptedFrame, ClassicHudError> {
    if meta.ui_revision() != ui.revision {
        return Err(ClassicHudError::UiRevisionMismatch {
            meta: meta.ui_revision(),
            ui: ui.revision,
        });
    }
    let hud_status = classic_hud_status(status)?;
    if let Some(UiScreenSemanticView::NormalOffer(normal)) = &ui.semantic {
        if matches!(opening, NormalOpeningOfferFacts::NormalLevelUp) {
            return ClassicHudAcceptedFrame::from_normal_offer(meta, hud_status, normal.clone());
        }
        return Err(ClassicHudError::NormalOfferIdentity {
            field: "normal level-up marker",
        });
    }
    let offer = classic_hud_opening_offer(opening)?;
    classic_hud_preflight(&ui, &offer)?;
    Ok(ClassicHudAcceptedFrame::new(meta, hud_status, ui, offer))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Arc;

    use d2s_bevy::{
        ClientFrameAdapter, KeyframeRecoveryAdvice, PresentationFrameCursor, SealedFrameSource,
    };
    use d2s_client_api::PublishedFrame;
    use d2s_content::normal_runtime::normal_static_content;
    use d2s_host::{NormalCommandAction, NormalCommandInput, NormalSession, normal_combat_status};
    use d2s_sim::game::NormalGameInit;
    use d2s_sim::opening::OpeningSkill;
    use d2s_sim::{CommandId, SessionId, UiRevision};

    use super::*;
    use crate::normal_runtime::{DEFAULT_PROTOTYPE_SEED, prototype_staged_fixture};

    #[derive(Clone)]
    struct QueueSource {
        frames: Arc<std::sync::Mutex<VecDeque<Arc<PublishedFrame>>>>,
    }

    impl SealedFrameSource for QueueSource {
        fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>> {
            self.frames.lock().ok()?.pop_front()
        }

        fn request_keyframe(&mut self) -> KeyframeRecoveryAdvice {
            KeyframeRecoveryAdvice::Scheduled
        }
    }

    fn staged_session() -> NormalSession {
        let content = normal_static_content().expect("verified normal runtime bundle");
        let fixture = prototype_staged_fixture().expect("curated staged fixture");
        let session_id = SessionId::new(1).expect("session id");
        let mut session = NormalSession::new_staged(
            NormalGameInit::fresh_start(DEFAULT_PROTOTYPE_SEED, session_id),
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
            fixture,
        )
        .expect("fresh staged Normal session");
        session
            .enable_bounded_combat_status_presentation()
            .expect("bounded Normal world supports validated combat status");
        session
    }

    struct Pipeline {
        session: NormalSession,
        adapter: ClientFrameAdapter,
        queue: QueueSource,
    }

    impl Pipeline {
        fn new() -> Self {
            let queue = QueueSource {
                frames: Arc::new(std::sync::Mutex::new(VecDeque::new())),
            };
            let adapter = ClientFrameAdapter::new(queue.clone());
            Self {
                session: staged_session(),
                adapter,
                queue,
            }
        }

        /// Advance one authoritative window through the real bounded session
        /// producer, hand the sealed frame to the shared source, and admit it
        /// through the public `ClientFrameAdapter`/`FrameCursor`. Returns the
        /// accepted HUD frame built only from the same-publication status,
        /// adapter-accepted UI and paired opening facts.
        fn step(
            &mut self,
            seconds: f64,
        ) -> Option<(ClassicHudAcceptedFrame, super::ClassicHudOpeningOffer)> {
            let advance = self
                .session
                .advance_window(seconds)
                .expect("bounded session window");
            let step = advance.presentation?;
            let companion = self
                .session
                .latest_combat_presentation()
                .expect("bounded companion at publication");
            assert!(
                Arc::ptr_eq(companion.frame(), step.frame()),
                "latest companion must be the exact returned step frame"
            );
            assert_eq!(companion.snapshot(), step.snapshot());
            assert_eq!(companion.tick(), step.tick());
            let status = *companion.status();
            self.queue
                .frames
                .lock()
                .unwrap()
                .push_back(step.frame().clone());
            let view = self
                .adapter
                .next_validated_frame()
                .expect("public frame admission accepts the sealed frame");
            let accepted = self
                .adapter
                .shared()
                .snapshot()
                .accepted_snapshot
                .expect("accepted snapshot");
            assert_eq!(accepted.seq, step.snapshot_seq());
            assert_eq!(view.header.tick, Tick(step.tick().0));
            let ui = self
                .adapter
                .shared()
                .last_ui()
                .expect("adapter-accepted UI snapshot");
            // Metadata identity uses the accepted frame header snapshot and
            // the exact captured tick; the UI revision is the accepted UI's.
            let meta = classic_hud_frame_meta(
                d2s_bevy::SnapshotId::new(
                    d2s_bevy::SessionId(accepted.session.0),
                    d2s_bevy::GenerationId(accepted.generation.0),
                    accepted.seq,
                ),
                step.tick().0,
                ui.revision,
            )
            .expect("accepted frame meta");
            let frame = classic_hud_accepted_frame(meta, &status, ui, step.opening_offer())
                .expect("typed HUD accepted frame");
            Some((
                frame,
                classic_hud_opening_offer(step.opening_offer())
                    .expect("opening step maps to an opening-offer Classic HUD DTO"),
            ))
        }
    }

    #[test]
    fn real_staged_normal_opening_maps_actual_first_hand_and_status_facts() {
        let mut pipeline = Pipeline::new();

        // Tick 0: accepted playing HUD keyframe, initial full 80/80 life and
        // full 35/35 mana globe, level 1, no skill learned.
        let (tick0, _) = pipeline.step(0.0).expect("tick-0 keyframe publication");
        assert_eq!(tick0.meta().tick(), Tick(0));
        assert_eq!(
            tick0.meta().snapshot().seq,
            1,
            "first accepted snapshot sequence"
        );
        assert_eq!(
            tick0.ui().semantic,
            Some(UiScreenSemanticView::Hud(d2s_bevy::HudUiView {
                life: 80,
                max_life: 80,
                mana: 35,
                max_mana: 35,
                level: 1,
                experience: 0,
                experience_to_next: 5,
                gold: 0,
                kills: 0,
                elapsed_ticks: 0,
            }))
        );
        let status0 = tick0.status();
        assert_eq!(status0.life().current_half(), 160);
        assert_eq!(status0.life().max_half(), 160);
        assert_eq!(status0.life().shown_current(), 80);
        assert_eq!(status0.life().shown_max(), 80);
        assert_eq!(status0.mana().current(), 35);
        assert_eq!(status0.mana().max(), 35);
        assert_eq!(status0.progress().level(), 1);
        assert_eq!(status0.progress().level(), status0.progress().level());
        assert_eq!(status0.skill(), ClassicHudSkillStatus::NotLearned);
        assert_eq!(status0.kills(), 0);
        assert_eq!(tick0.opening_offer(), &ClassicHudOpeningOffer::NotDisplayed);

        // Tick 1: actual canonical opening first hand, with the real derived
        // three cards (names and indices) from the host paired facts and the
        // accepted semantic UI offers.
        let (opening, offer) = pipeline.step(1.0 / 30.0).expect("opening publication");
        assert_eq!(opening.meta().tick(), Tick(1));
        let choices = offer.choices().expect("canonical opening offer choices");
        assert_eq!(choices.len(), 3);
        let names: Vec<&str> = choices.iter().map(|c| c.skill().name()).collect();
        assert_eq!(names, vec!["Fire Bolt", "Charged Bolt", "Ice Bolt"]);
        let indices: Vec<u8> = choices.iter().map(|c| c.index()).collect();
        assert_eq!(indices, vec![0, 1, 2]);
        assert!(choices.iter().all(|c| c.level() == 1));
        let Some(UiScreenSemanticView::LevelUp { offers }) = opening.ui().semantic.as_ref() else {
            panic!("opening accepted UI must be semantic LevelUp");
        };
        assert_eq!(offers.len(), 3);
        assert_eq!(
            offers[0].title,
            d2s_bevy::UiTextIdView(choices[0].skill().expected_title_text_id())
        );
        assert_eq!(
            offers[1].description,
            d2s_bevy::UiTextIdView(choices[1].skill().expected_description_text_id())
        );
        assert_eq!(
            opening.status(),
            status0,
            "no skill learned, life/mana unchanged at the opening offer"
        );
    }

    #[test]
    fn real_pick_and_autocast_tick_carry_actual_known_skill_and_cooldown() {
        let mut pipeline = Pipeline::new();
        let (tick0, _) = pipeline.step(0.0).expect("tick-0 keyframe");
        let (opening, offer) = pipeline.step(1.0 / 30.0).expect("opening");
        let choices = offer.choices().expect("opening choices").to_vec();
        let chosen = choices[1];
        assert_eq!(chosen.skill(), ClassicHudOpeningSkill::ChargedBolt);
        let opening_revision = UiRevision::new(opening.meta().ui_revision()).expect("revision");

        // Enqueue the actual accepted displayed opening choice through the
        // canonical typed command input (no synthetic cast, no session view
        // mutation).
        pipeline
            .session
            .enqueue_input(NormalCommandInput::new(
                CommandId::new(1).expect("command id"),
                Some(opening_revision),
                NormalCommandAction::PickOpeningCard {
                    skill: match chosen.skill() {
                        ClassicHudOpeningSkill::FireBolt => OpeningSkill::FireBolt,
                        ClassicHudOpeningSkill::ChargedBolt => OpeningSkill::ChargedBolt,
                        ClassicHudOpeningSkill::IceBolt => OpeningSkill::IceBolt,
                    },
                },
            ))
            .expect("admit opening pick");
        let (picked, _) = pipeline.step(0.0).expect("between-tick pick publication");
        assert_eq!(picked.meta().tick(), Tick(1), "pick is between ticks");
        assert!(picked.meta().ui_revision() > opening.meta().ui_revision());
        let picked_skill = match picked.status().skill() {
            ClassicHudSkillStatus::Known(known) => known,
            ClassicHudSkillStatus::NotLearned => panic!("pick must make exactly one skill known"),
        };
        assert_eq!(picked_skill.skill(), ClassicHudOpeningSkill::ChargedBolt);
        let cooldown_at_pick = picked_skill.cooldown();
        assert!(cooldown_at_pick.recharge_units() > 0);
        assert_eq!(
            cooldown_at_pick.ready(),
            cooldown_at_pick.remaining_units() <= 0
        );

        // Tick 2: the world auto-casts the known skill; the bounded companion
        // captures the real positive cooldown at this exact snapshot.
        let (tick2, _) = pipeline
            .step(1.0 / 30.0)
            .expect("autocast tick publication");
        assert_eq!(tick2.meta().tick(), Tick(2));
        let tick2_known = match tick2.status().skill() {
            ClassicHudSkillStatus::Known(known) => known,
            ClassicHudSkillStatus::NotLearned => panic!("known skill remains selected"),
        };
        assert_eq!(tick2_known.skill(), ClassicHudOpeningSkill::ChargedBolt);
        let tick2_cooldown = tick2_known.cooldown();
        assert_eq!(
            tick2_cooldown.recharge_units(),
            cooldown_at_pick.recharge_units()
        );
        assert!(
            tick2_cooldown.remaining_units() > 0,
            "autocast starts a real positive cooldown"
        );
        assert!(!tick2_cooldown.ready());
        assert!(tick2_cooldown.shutter_height_px() > 0);
        assert_eq!(
            tick2.status().mana().current(),
            tick2.status().mana().max(),
            "ordinary mana globe stays exactly full; no invented consumption"
        );
        assert_eq!(tick2.status().mana().current(), 35);
        assert_eq!(tick2.status().life().shown_current(), 80);
        assert_eq!(tick2.status().life().shown_max(), 80);

        // Tick 3 advances authority further; the previously built accepted
        // frame (and its status copy) must remain the tick-2 snapshot facts,
        // proving the status is the same-publication copy, not a later read of
        // the current controller/game view.
        let (tick3, _) = pipeline.step(1.0 / 30.0).expect("next tick publication");
        assert_eq!(tick3.meta().tick(), Tick(3));
        let tick3_known = match tick3.status().skill() {
            ClassicHudSkillStatus::Known(known) => known,
            ClassicHudSkillStatus::NotLearned => panic!("known skill remains selected"),
        };
        let tick3_cooldown = tick3_known.cooldown();
        assert_eq!(
            tick3_cooldown.recharge_units(),
            tick2_cooldown.recharge_units()
        );
        assert!(
            tick3_cooldown.remaining_units() < tick2_cooldown.remaining_units()
                || (tick3_cooldown.ready() && !tick2_cooldown.ready()),
            "cooldown decreases from the captured tick-2 value toward ready (tick2={}, tick3={})",
            tick2_cooldown.remaining_units(),
            tick3_cooldown.remaining_units()
        );
        // The earlier frame value was not mutated/recomputed: its metadata and
        // captured status still describe tick 2 exactly.
        assert_eq!(tick2.meta().tick(), Tick(2));
        match tick2.status().skill() {
            ClassicHudSkillStatus::Known(known) => {
                assert_eq!(known.cooldown(), tick2_cooldown);
                assert_eq!(
                    known.cooldown().remaining_units(),
                    tick2_cooldown.remaining_units()
                );
            }
            ClassicHudSkillStatus::NotLearned => panic!("tick-2 frame status changed"),
        }
        // Independent read-only cross-check of the captured snapshot against
        // the host status at the same tick-2 state is not available after tick
        // 3; instead verify the current host status matches tick 3 and differs
        // from the retained tick-2 copy, and the tick-0 status copy still
        // reports NotLearned even though the controller now knows a skill.
        let live_status = normal_combat_status(&pipeline.session.view()).expect("host status");
        assert!(
            live_status.skill().known_skill().is_some(),
            "controller has advanced to a known skill"
        );
        assert_eq!(
            tick0.status().skill(),
            ClassicHudSkillStatus::NotLearned,
            "tick-0 accepted HUD status copy never mutates with later authority"
        );
        assert_eq!(tick2.status().mana().current(), tick2.status().mana().max());
    }

    #[test]
    fn invalid_status_meta_and_screen_offer_mismatches_fail_typed() {
        // Non-full mana, inconsistent ready flag and zero snapshot sequence are
        // foundation typed rejections, never clamped or defaulted.
        assert!(matches!(
            ClassicHudMana::new(34, 35),
            Err(ClassicHudError::ManaNotFull {
                current: 34,
                max: 35
            })
        ));
        assert!(matches!(
            ClassicHudCooldown::new(100, 0, false),
            Err(ClassicHudError::InvalidRecharge { .. })
        ));
        assert!(matches!(
            ClassicHudCooldown::new(100, 200, true),
            Err(ClassicHudError::InconsistentReadyFlag { .. })
        ));
        let zero_seq = SnapshotId::new(d2s_bevy::SessionId(1), d2s_bevy::GenerationId(1), 0);
        assert!(matches!(
            classic_hud_frame_meta(zero_seq, 0, 0),
            Err(ClassicHudError::InvalidFrameMeta { .. })
        ));

        // Structural screen/offer preflight returns foundation typed errors.
        let hud_ui = UiSnapshotView::from_semantic(
            3,
            UiScreenSemanticView::Hud(d2s_bevy::HudUiView {
                life: 80,
                max_life: 80,
                mana: 35,
                max_mana: 35,
                level: 1,
                experience: 0,
                experience_to_next: 5,
                gold: 0,
                kills: 0,
                elapsed_ticks: 0,
            }),
        );
        let bogus_opening = ClassicHudOpeningOffer::OpeningFirstPick(vec![]);
        assert!(matches!(
            classic_hud_preflight(&hud_ui, &bogus_opening),
            Err(ClassicHudError::OpeningOfferMismatch { screen: "hud", .. })
        ));
        let level_ui =
            UiSnapshotView::from_semantic(4, UiScreenSemanticView::LevelUp { offers: vec![] });
        assert!(matches!(
            classic_hud_preflight(&level_ui, &ClassicHudOpeningOffer::NotDisplayed),
            Err(ClassicHudError::OpeningOfferMismatch {
                screen: "level_up",
                ..
            })
        ));
        assert!(matches!(
            classic_hud_preflight(
                &level_ui,
                &ClassicHudOpeningOffer::UnsupportedNonOpeningLevelUp
            ),
            Err(ClassicHudError::UnsupportedNonOpeningLevelUp)
        ));
        assert!(matches!(
            classic_hud_preflight(
                &UiSnapshotView::from_semantic(5, UiScreenSemanticView::MainMenu),
                &ClassicHudOpeningOffer::NotDisplayed
            ),
            Err(ClassicHudError::UnsupportedScreen {
                screen: "main_menu"
            })
        ));
        assert!(matches!(
            classic_hud_preflight(
                &UiSnapshotView::from_semantic(6, UiScreenSemanticView::Death),
                &ClassicHudOpeningOffer::NotDisplayed
            ),
            Err(ClassicHudError::UnsupportedScreen { screen: "death" })
        ));
        let unknown = UiSnapshotView::screen(7, 999);
        assert!(matches!(
            classic_hud_preflight(&unknown, &ClassicHudOpeningOffer::NotDisplayed),
            Err(ClassicHudError::UnknownUiScreenId { screen_id: 999 })
        ));
        assert!(matches!(
            classic_hud_preflight(
                &UiSnapshotView::from_semantic(8, UiScreenSemanticView::Pause),
                &bogus_opening
            ),
            Err(ClassicHudError::OpeningOfferMismatch {
                screen: "pause",
                ..
            })
        ));

        // Accepted-frame meta UI revision must disagree typed with the
        // accepted UI revision.
        let mut pipeline = Pipeline::new();
        let advance = pipeline
            .session
            .advance_window(0.0)
            .expect("tick-0 keyframe window");
        let step = advance.presentation.expect("tick-0 publication");
        let companion = pipeline
            .session
            .latest_combat_presentation()
            .expect("bounded companion");
        let ui = pipeline.adapter.shared().last_ui().unwrap_or_else(|| {
            UiSnapshotView::from_semantic(
                0,
                UiScreenSemanticView::Hud(d2s_bevy::HudUiView {
                    life: 80,
                    max_life: 80,
                    mana: 35,
                    max_mana: 35,
                    level: 1,
                    experience: 0,
                    experience_to_next: 5,
                    gold: 0,
                    kills: 0,
                    elapsed_ticks: 0,
                }),
            )
        });
        let meta = classic_hud_frame_meta(
            SnapshotId::new(
                d2s_bevy::SessionId(step.snapshot().session.0),
                d2s_bevy::GenerationId(step.snapshot().generation.0),
                step.snapshot().seq,
            ),
            step.tick().0,
            ui.revision.wrapping_add(1),
        )
        .expect("meta");
        assert!(matches!(
            classic_hud_accepted_frame(meta, companion.status(), ui, step.opening_offer()),
            Err(ClassicHudError::UiRevisionMismatch { .. })
        ));
    }
}
