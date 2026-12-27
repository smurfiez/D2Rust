//! Frame schema v6 / UI schema v2 embedded Normal offer contract tests.
//!
//! These tests use protocol payload fixtures and the real `FramePublisher`
//! sequence allocation only. They are not authority/Game, RNG, clock or
//! renderer acceptance evidence.

use std::sync::Arc;

use d2s_client_api::normal_offer::*;
use d2s_client_api::{
    ApplyOutcome, CursorError, Delta, FRAME_SCHEMA_VERSION, Frame, FrameBody, FrameCursor,
    FrameHeader, FramePublisher, GenerationId, Keyframe, PresentationResumeCheckpoint,
    ProjectionAdapter, ProtocolError, PublishError, PublishedFrame, PublisherCheckpoint,
    ReadOnlyProjectionView, SessionId, SnapshotId, Tick, UI_SCHEMA_VERSION, UiScreen, UiSnapshot,
    normal_offer_hand_eq, ui_screen_semantic_eq, validate_ui_snapshot,
};

fn session(raw: u64) -> SessionId {
    SessionId::new(raw)
}

fn generation(raw: u32) -> GenerationId {
    GenerationId::new(raw)
}

fn snapshot(session_id: SessionId, generation_id: GenerationId, seq: u64) -> SnapshotId {
    SnapshotId::new(session_id, generation_id, seq)
}

fn identity(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    tick: u64,
    revision: u64,
) -> NormalOfferIdentity {
    NormalOfferIdentity::new(
        snapshot(session_id, generation_id, seq),
        Tick::new(tick),
        revision,
    )
    .expect("valid offer identity")
}

fn localized(
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    rank: u16,
    value: impl Into<String>,
) -> NormalOfferLocalizedText {
    NormalOfferLocalizedText::new(
        key,
        role,
        rank,
        "en-US",
        format!("normal/en-US/{}/{rank}/{role:?}", key.canonical()),
        value,
    )
    .expect("localized text")
}

fn localized_in(
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    rank: u16,
    locale: &str,
    value: impl Into<String>,
) -> NormalOfferLocalizedText {
    NormalOfferLocalizedText::new(
        key,
        role,
        rank,
        locale,
        format!("normal/{locale}/{}/{rank}/{role:?}", key.canonical()),
        value,
    )
    .expect("localized text")
}

fn text_for(key: NormalOfferCardKey, rank: u16) -> NormalOfferCardText {
    NormalOfferCardText::new(
        key,
        rank,
        localized(
            key,
            NormalOfferTextRole::Title,
            rank,
            format!("Title {}", key.canonical()),
        ),
        localized(
            key,
            NormalOfferTextRole::Subtitle,
            rank,
            format!("Subtitle {rank}"),
        ),
        localized(
            key,
            NormalOfferTextRole::Brief,
            rank,
            "Brief retained independently",
        ),
        localized(
            key,
            NormalOfferTextRole::Description,
            rank,
            format!("Description for {}", key.canonical()),
        ),
        NormalOfferCardDetail::NotProvided,
    )
    .expect("card text")
}

fn text_for_locale(key: NormalOfferCardKey, rank: u16, locale: &str) -> NormalOfferCardText {
    NormalOfferCardText::new(
        key,
        rank,
        localized_in(
            key,
            NormalOfferTextRole::Title,
            rank,
            locale,
            format!("{locale} Title {}", key.canonical()),
        ),
        localized_in(
            key,
            NormalOfferTextRole::Subtitle,
            rank,
            locale,
            format!("{locale} Subtitle {rank}"),
        ),
        localized_in(
            key,
            NormalOfferTextRole::Brief,
            rank,
            locale,
            format!("{locale} Brief"),
        ),
        localized_in(
            key,
            NormalOfferTextRole::Description,
            rank,
            locale,
            format!("{locale} Description for {}", key.canonical()),
        ),
        NormalOfferCardDetail::NotProvided,
    )
    .expect("localized card text")
}

fn expected_application(
    opener: NormalOfferOpenerSkill,
    key: NormalOfferCardKey,
) -> NormalOfferApplication {
    if key == opener.card_key() {
        match opener {
            NormalOfferOpenerSkill::FireBolt | NormalOfferOpenerSkill::IceBolt => {
                NormalOfferApplication::SupportedHeldSkillLevelTwo { skill: opener }
            }
            NormalOfferOpenerSkill::ChargedBolt => NormalOfferApplication::Unsupported(
                NormalOfferCardUnsupported::Catalog(
                    NormalOfferUnsupportedEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
                ),
            ),
        }
    } else {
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
        NormalOfferApplication::Unsupported(NormalOfferCardUnsupported::Catalog(effect))
    }
}

fn card_at(
    index: usize,
    opener: NormalOfferOpenerSkill,
    key: NormalOfferCardKey,
) -> NormalOfferCard {
    let held = key == opener.card_key();
    let (current, target) = if held { (1, 2) } else { (0, 1) };
    let ranks = NormalOfferRankTransition::new(current, target, key.expected_max_rank())
        .expect("valid ranks");
    let application = expected_application(opener, key);
    let support = match application {
        NormalOfferApplication::SupportedHeldSkillLevelTwo { .. } => {
            NormalOfferCardSupport::Selectable
        }
        NormalOfferApplication::Unsupported(reason) => NormalOfferCardSupport::Unsupported(reason),
    };
    NormalOfferCard::new(
        NormalOfferPosition::try_new(index as u8).expect("valid position"),
        key,
        ranks,
        application,
        support,
        NormalOfferCardVisual::new(
            key.visual_key(),
            NormalOfferFrameStyle::Base,
            match key.kind() {
                NormalOfferCardKind::Skill => NormalOfferRarity::Magic,
                NormalOfferCardKind::Passive => NormalOfferRarity::Rare,
            },
        ),
        NormalOfferCardContent::SourceBacked(Box::new(text_for(key, target))),
    )
    .expect("valid card")
}

fn controls_with_skip(skip: u8) -> NormalOfferControls {
    NormalOfferControls::new(
        skip,
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Skill, 1, 6).expect("skill slots"),
        NormalOfferSlotOccupancy::new(NormalOfferCardKind::Passive, 0, 6).expect("passive slots"),
    )
    .expect("controls")
}

fn keys_for(opener: NormalOfferOpenerSkill) -> [NormalOfferCardKey; 3] {
    match opener {
        NormalOfferOpenerSkill::FireBolt => [
            NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
            NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor),
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality),
        ],
        NormalOfferOpenerSkill::IceBolt => [
            NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
            NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
        ],
        NormalOfferOpenerSkill::ChargedBolt => [
            NormalOfferCardKey::Skill(NormalOfferSkillKey::ChargedBolt),
            NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
            NormalOfferCardKey::Passive(NormalOfferPassiveKey::FasterRunWalk),
        ],
    }
}

fn frame_with(
    offer_identity: NormalOfferIdentity,
    epoch: u32,
    opened_tick: u64,
    opener: NormalOfferOpenerSkill,
    keys: [NormalOfferCardKey; 3],
) -> Arc<NormalOfferFrame> {
    let cards = keys
        .into_iter()
        .enumerate()
        .map(|(index, key)| card_at(index, opener, key))
        .collect();
    Arc::new(
        NormalOfferFrame::new(
            offer_identity,
            NormalOfferEpoch::try_new(epoch).expect("nonzero epoch"),
            Tick::new(opened_tick),
            opener,
            cards,
            controls_with_skip(2),
        )
        .expect("valid normal offer frame"),
    )
}

fn bound_ui(
    publisher: &FramePublisher,
    tick: u64,
    revision: u64,
    epoch: u32,
    opened_tick: u64,
    opener: NormalOfferOpenerSkill,
    keys: [NormalOfferCardKey; 3],
) -> UiSnapshot {
    let seq = publisher.next_sequence().expect("publisher next sequence");
    let offer_identity = identity(
        publisher.session(),
        publisher.generation(),
        seq,
        tick,
        revision,
    );
    let frame = frame_with(offer_identity, epoch, opened_tick, opener, keys);
    UiSnapshot::new(revision, UiScreen::NormalOffer(frame))
}

fn frame_ui(revision: u64, frame: impl Into<Arc<NormalOfferFrame>>) -> UiSnapshot {
    UiSnapshot::new(revision, UiScreen::NormalOffer(frame.into()))
}

fn content_of(ui: &UiSnapshot) -> &Arc<NormalOfferFrame> {
    match &ui.screen {
        UiScreen::NormalOffer(frame) => frame,
        other => panic!("expected NormalOffer screen, got {other:?}"),
    }
}

fn publish_current_keyframe(
    publisher: &mut FramePublisher,
    tick: u64,
    ui: UiSnapshot,
) -> Arc<PublishedFrame> {
    publisher
        .publish_keyframe(Tick::new(tick), Keyframe::new(vec![], ui))
        .expect("current-bound keyframe publishes")
}

fn keyframe_frame(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    tick: u64,
    ui: UiSnapshot,
) -> Arc<PublishedFrame> {
    Frame {
        header: FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: snapshot(session_id, generation_id, seq),
            base: None,
            tick: Tick::new(tick),
            tick_duration: d2s_client_api::CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Keyframe(Keyframe::new(vec![], ui)),
    }
    .seal()
}

fn delta_frame(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    base_seq: u64,
    tick: u64,
    ui: Option<UiSnapshot>,
) -> Arc<PublishedFrame> {
    Frame {
        header: FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: snapshot(session_id, generation_id, seq),
            base: Some(snapshot(session_id, generation_id, base_seq)),
            tick: Tick::new(tick),
            tick_duration: d2s_client_api::CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Delta(Delta {
            ui,
            ..Delta::empty()
        }),
    }
    .seal()
}

/// Minimal projection view returning one complete UI snapshot and no entities.
struct OfferView {
    ui: UiSnapshot,
}

impl ReadOnlyProjectionView for OfferView {
    type Key = u64;

    fn visit_entities(&self, _visit: &mut dyn FnMut(Self::Key, d2s_client_api::ProjectedEntity)) {}

    fn ui_snapshot(&self) -> UiSnapshot {
        self.ui.clone()
    }
}

#[test]
fn current_bound_normal_offer_keyframe_applies_with_v6_ui_v2_and_generation_zero() {
    assert_eq!(FRAME_SCHEMA_VERSION, 6);
    assert_eq!(UI_SCHEMA_VERSION, 2);

    let s = session(7);
    let g = generation(0); // canonical initial generation
    let mut publisher = FramePublisher::new(s, g);
    let keys = keys_for(NormalOfferOpenerSkill::FireBolt);
    let ui = bound_ui(
        &publisher,
        10,
        1,
        1,
        5,
        NormalOfferOpenerSkill::FireBolt,
        keys,
    );
    assert_eq!(ui.schema, 2);
    let checked = ui
        .normal_offer()
        .expect("checked normal offer")
        .expect("present");
    assert_eq!(checked.identity().session(), s);
    assert_eq!(checked.identity().generation(), g);
    assert_eq!(checked.identity().snapshot().seq, 1);
    assert_eq!(checked.identity().tick(), Tick::new(10));
    assert_eq!(checked.identity().ui_revision(), 1);
    validate_ui_snapshot(&ui).expect("complete UI validates");

    let frame = publish_current_keyframe(&mut publisher, 10, ui.clone());
    assert!(frame.is_keyframe());
    assert_eq!(frame.header().schema, 6);
    assert_eq!(frame.header().snapshot, snapshot(s, g, 1));
    let FrameBody::Keyframe(keyframe) = frame.body() else {
        panic!("keyframe expected");
    };
    assert_eq!(keyframe.ui, ui);
    assert_eq!(
        keyframe.ui.screen,
        UiScreen::NormalOffer(content_of(&ui).clone())
    );

    let mut cursor = FrameCursor::new();
    let receipt = cursor
        .apply(frame.clone())
        .expect("current-bound keyframe applies");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snapshot(s, g, 1)));
    assert_eq!(cursor.ui(), Some(&ui));
    assert_eq!(cursor.ui().unwrap().revision, 1);
    let applied = cursor
        .ui()
        .unwrap()
        .normal_offer()
        .expect("cursor checked UI")
        .expect("normal offer present");
    assert_eq!(applied, content_of(&ui).as_ref());

    // V5 frame + new UI combination and UI schema 1 are explicitly rejected;
    // no migration or legacy interpretation.
    let mut v5_header = *frame.header();
    v5_header.schema = 5;
    let v5_frame = Frame {
        header: v5_header,
        body: frame.body().clone(),
    }
    .seal();
    assert_eq!(
        cursor.apply(v5_frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 5,
            expected: 6,
        })
    );
    assert!(cursor.needs_keyframe());

    let mut ui_v1 = ui.clone();
    ui_v1.schema = 1;
    assert_eq!(
        validate_ui_snapshot(&ui_v1),
        Err(ProtocolError::UnsupportedUiSchema {
            found: 1,
            expected: 2,
        })
    );
    let mut fresh = FrameCursor::new();
    let v1_frame = keyframe_frame(s, g, 1, 10, ui_v1);
    assert!(matches!(
        fresh.apply(v1_frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedUiSchema {
            found: 1,
            expected: 2
        })
    ));
    assert_eq!(fresh.snapshot(), None);
    assert!(fresh.needs_keyframe());

    // A mutable/forged revision mismatch is rejected at the UI check.
    let mut stale_rev = ui.clone();
    stale_rev.revision = 2;
    assert_eq!(
        stale_rev.normal_offer().unwrap_err(),
        ProtocolError::NormalOfferUiRevisionMismatch {
            offer_revision: 1,
            ui_revision: 2,
        }
    );

    // Opening first-pick LevelUp and empty screens are never NormalOffer.
    let opening = UiSnapshot::new(
        1,
        UiScreen::LevelUp(d2s_client_api::LevelUpUi {
            offers: vec![d2s_client_api::CardOfferUi {
                visual: d2s_client_api::VisualId::new(1),
                variant: 0,
                title: d2s_client_api::UiTextId::new(1),
                description: d2s_client_api::UiTextId::new(2),
            }],
        }),
    );
    assert!(opening.normal_offer().expect("opening validates").is_none());
    let empty_levelup = UiSnapshot::new(
        1,
        UiScreen::LevelUp(d2s_client_api::LevelUpUi { offers: vec![] }),
    );
    assert!(
        empty_levelup
            .normal_offer()
            .expect("empty opening validates")
            .is_none()
    );
    assert!(
        !empty_levelup
            .screen
            .semantic_eq(&UiScreen::NormalOffer(content_of(&ui).clone()))
    );
    assert!(!ui_screen_semantic_eq(&opening.screen, &ui.screen));
    assert!(ui_screen_semantic_eq(&opening.screen, &opening.screen));
    // Empty opening LevelUp validates and applies under v6/UI2.
    let empty_frame = keyframe_frame(s, g, 1, 10, empty_levelup.clone());
    let mut level_cursor = FrameCursor::new();
    level_cursor
        .apply(empty_frame)
        .expect("empty LevelUp stays valid");
    assert!(level_cursor.ui().unwrap().normal_offer().unwrap().is_none());
}

#[test]
fn delta_ui_none_preserves_exact_previous_ui_and_inherited_promotion_passes() {
    let s = session(8);
    let g = generation(1);
    let mut publisher = FramePublisher::with_capacity(s, g, 4).expect("capacity");
    let keys = keys_for(NormalOfferOpenerSkill::FireBolt);
    let ui = bound_ui(
        &publisher,
        10,
        1,
        1,
        5,
        NormalOfferOpenerSkill::FireBolt,
        keys,
    );
    let initial = publish_current_keyframe(&mut publisher, 10, ui.clone());
    let mut cursor = FrameCursor::new();
    cursor.apply(initial.clone()).expect("initial applies");

    // Delta.ui None at a new tick/frame preserves the complete accepted UI
    // snapshot byte-for-byte (including inherited identity/revision) with no
    // epoch/UI revision drift.
    let delta = publisher
        .publish_delta(Tick::new(11), Delta::empty())
        .expect("delta none publishes");
    assert!(!delta.is_keyframe());
    let FrameBody::Delta(delta_body) = delta.body() else {
        panic!("delta expected");
    };
    assert!(delta_body.ui.is_none());
    assert_eq!(delta.snapshot(), snapshot(s, g, 2));
    assert_eq!(publisher.current_ui(), Some(&ui));
    let receipt = cursor.apply(delta.clone()).expect("delta none applies");
    assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.snapshot(), Some(snapshot(s, g, 2)));
    assert_eq!(cursor.ui(), Some(&ui));
    assert_eq!(cursor.ui().unwrap().revision, 1);
    assert_eq!(
        cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .snapshot(),
        snapshot(s, g, 1)
    );
    assert_eq!(
        cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .tick(),
        Tick::new(10)
    );

    // Exact promoted keyframe (eviction promotion because capacity=4? tick 310
    // routine promotion is deterministic too). Exact previous UI is inherited.
    let promoted = publisher
        .publish_delta(Tick::new(310), Delta::empty())
        .expect("routine promotion publishes");
    assert!(promoted.is_keyframe());
    assert_eq!(promoted.snapshot(), snapshot(s, g, 3));
    let FrameBody::Keyframe(promoted_keyframe) = promoted.body() else {
        panic!("promoted keyframe expected");
    };
    assert_eq!(promoted_keyframe.ui, ui);
    let receipt = cursor
        .apply(promoted.clone())
        .expect("inherited promotion applies");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snapshot(s, g, 3)));
    assert_eq!(cursor.ui(), Some(&ui));
    assert_eq!(cursor.ui().unwrap().revision, 1);
    assert_eq!(
        cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .snapshot(),
        snapshot(s, g, 1)
    );

    // Capacity-eviction promotion of delta.ui None also inherits the exact
    // previously accepted complete UI.
    let s2 = session(18);
    let mut cap1 = FramePublisher::with_capacity(s2, g, 1).expect("capacity 1");
    let ui2 = bound_ui(&cap1, 10, 1, 1, 5, NormalOfferOpenerSkill::FireBolt, keys);
    let initial2 = publish_current_keyframe(&mut cap1, 10, ui2.clone());
    let evicted = cap1
        .publish_delta(Tick::new(11), Delta::empty())
        .expect("eviction promotion publishes");
    assert!(evicted.is_keyframe());
    assert_eq!(evicted.snapshot(), snapshot(s2, g, 2));
    let FrameBody::Keyframe(evicted_kf) = evicted.body() else {
        panic!("promoted keyframe expected");
    };
    assert_eq!(evicted_kf.ui, ui2);
    // A cursor that accepted the initial keyframe accepts the promoted
    // inherited keyframe; a fresh cursor without prior accepted history refuses
    // the inherited inner identity as non-current.
    let mut observing = FrameCursor::new();
    observing.apply(initial2).expect("initial keyframe applies");
    observing
        .apply(evicted.clone())
        .expect("promoted inherited keyframe applies to an observing cursor");
    assert_eq!(observing.ui(), Some(&ui2));
    let mut fresh = FrameCursor::new();
    assert!(matches!(
        fresh.apply(evicted).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferBindingNotCurrent { .. })
    ));
    assert!(fresh.needs_keyframe());
}

#[test]
fn delta_some_current_normal_offer_applies_and_non_current_forms_reject_atomically() {
    let s = session(9);
    let g = generation(0);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys1 = keys_for(fire);
    let ui1 = bound_ui(&publisher, 10, 1, 1, 5, fire, keys1);
    let _initial = publish_current_keyframe(&mut publisher, 10, ui1.clone());
    let mut cursor = FrameCursor::new();
    cursor.apply(_initial.clone()).expect("initial applies");

    // New hand/epoch at increased revision, current-bound to the delta header
    // sequence/tick, publishes and applies as a UI delta.
    let keys2 = [
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
    ];
    let ui2 = bound_ui(&publisher, 11, 2, 2, 5, fire, keys2);
    assert_eq!(content_of(&ui2).identity().snapshot(), snapshot(s, g, 2));
    assert_eq!(content_of(&ui2).identity().tick(), Tick::new(11));
    let delta = Delta {
        ui: Some(ui2.clone()),
        ..Delta::empty()
    };
    let frame = publisher
        .publish_delta(Tick::new(11), delta)
        .expect("current-bound normal delta publishes");
    assert!(!frame.is_keyframe());
    assert_eq!(frame.snapshot(), snapshot(s, g, 2));
    let receipt = cursor.apply(frame).expect("delta Some Normal applies");
    assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.ui(), Some(&ui2));
    assert_eq!(cursor.ui().unwrap().revision, 2);
    assert_eq!(
        cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .epoch()
            .get(),
        2
    );

    // Negative: delta Some NormalOffer carrying a stale inner identity is not
    // current-bound to the delta header.
    let s_bad = session(19);
    let mut publisher_bad = FramePublisher::with_capacity(s_bad, g, 8).expect("capacity");
    let ui_bad = bound_ui(&publisher_bad, 10, 1, 1, 5, fire, keys1);
    let initial_bad = publish_current_keyframe(&mut publisher_bad, 10, ui_bad.clone());
    let mut bad_cursor = FrameCursor::new();
    bad_cursor.apply(initial_bad).expect("initial applies");
    let before_snapshot = publisher_bad.current_snapshot();
    let before_ui = publisher_bad.current_ui().cloned();
    let stale_frame = delta_frame(s_bad, g, 2, 1, 11, Some(ui_bad.clone()));
    assert_eq!(
        publisher_bad
            .publish_delta(
                Tick::new(11),
                Delta {
                    ui: Some(ui_bad.clone()),
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::NormalOfferBindingNotCurrent {
            offer_seq: 1,
            header_seq: 2,
            offer_tick: 10,
            header_tick: 11,
        })
    );
    assert_eq!(publisher_bad.current_snapshot(), before_snapshot);
    assert_eq!(publisher_bad.current_ui(), before_ui.as_ref());
    assert_eq!(publisher_bad.next_sequence(), Ok(2));
    // The same rejected candidate through a reader is rejected without mutation.
    let _ = stale_frame;
    assert_eq!(
        bad_cursor
            .apply(delta_frame(s_bad, g, 2, 1, 11, Some(ui_bad.clone())))
            .unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferBindingNotCurrent {
            offer_seq: 1,
            header_seq: 2,
            offer_tick: 10,
            header_tick: 11,
        })
    );
    assert!(bad_cursor.needs_keyframe());
    assert_eq!(bad_cursor.snapshot(), Some(snapshot(s_bad, g, 1)));
    // A corrected current-bound delta still publishes at the same next seq.
    let corrected_ui = bound_ui(&publisher_bad, 11, 2, 2, 5, fire, keys2);
    let corrected = publisher_bad
        .publish_delta(
            Tick::new(11),
            Delta {
                ui: Some(corrected_ui.clone()),
                ..Delta::empty()
            },
        )
        .expect("corrected current-bound delta publishes");
    assert_eq!(corrected.snapshot(), snapshot(s_bad, g, 2));
    // A newly-created fresh cursor accepts the corrected delta after keyframe.
    let mut corrected_cursor = FrameCursor::new();
    corrected_cursor
        .apply(initial_bad_from_ui(s_bad, g, ui_bad))
        .expect("initial applies");
    corrected_cursor
        .apply(corrected)
        .expect("corrected delta applies");

    // Wrong session/generation in an embedded delta offer identity is typed.
    let wrong_session_frame_offer =
        frame_with(identity(session(99), g, 2, 11, 2), 2, 5, fire, keys2);
    let wrong_session_ui = frame_ui(2, wrong_session_frame_offer);
    assert!(matches!(
        publisher_bad.publish_delta(
            Tick::new(12),
            Delta {
                ui: Some(wrong_session_ui),
                ..Delta::empty()
            }
        ),
        Err(PublishError::Protocol(
            ProtocolError::NormalOfferSessionMismatch { .. }
        ))
    ));
    let wrong_gen_frame_offer =
        frame_with(identity(s_bad, generation(5), 3, 11, 3), 2, 5, fire, keys2);
    let wrong_gen_ui = frame_ui(3, wrong_gen_frame_offer);
    assert!(matches!(
        publisher_bad.publish_delta(
            Tick::new(12),
            Delta {
                ui: Some(wrong_gen_ui),
                ..Delta::empty()
            }
        ),
        Err(PublishError::Protocol(
            ProtocolError::NormalOfferGenerationMismatch { .. }
        ))
    ));
    // UI revision mismatch between identity and enclosing complete UiSnapshot.
    let wrong_rev_ui = frame_ui(
        3,
        frame_with(identity(s_bad, g, 3, 12, 2), 2, 5, fire, keys2),
    );
    assert_eq!(
        publisher_bad
            .publish_delta(
                Tick::new(12),
                Delta {
                    ui: Some(wrong_rev_ui),
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::NormalOfferUiRevisionMismatch {
            offer_revision: 2,
            ui_revision: 3,
        })
    );

    // Delta Some carrying a current-bound same hand at a higher revision is
    // rejected as an unchanged semantic screen (rebinding is not a UI change).
    let s_reb = session(29);
    let mut pub_reb = FramePublisher::with_capacity(s_reb, g, 8).expect("capacity");
    let ui_r1 = bound_ui(&pub_reb, 10, 1, 1, 5, fire, keys1);
    let _ = publish_current_keyframe(&mut pub_reb, 10, ui_r1.clone());
    let rebound_at_rev2 = content_of(&ui_r1)
        .rebind(identity(s_reb, g, 2, 11, 2))
        .expect("rebind");
    let ui_r2_same_hand = frame_ui(2, rebound_at_rev2);
    assert_eq!(
        pub_reb
            .publish_delta(
                Tick::new(11),
                Delta {
                    ui: Some(ui_r2_same_hand),
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::UiUnchangedInDelta { revision: 2 })
    );
}

fn initial_bad_from_ui(s: SessionId, g: GenerationId, ui: UiSnapshot) -> Arc<PublishedFrame> {
    keyframe_frame(s, g, 1, 10, ui)
}

#[test]
fn same_hand_rebind_same_revision_is_not_a_visible_change_and_digest_differs() {
    let s = session(11);
    let g = generation(0);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let ui1 = bound_ui(&publisher, 10, 1, 1, 5, fire, keys);
    let initial = publish_current_keyframe(&mut publisher, 10, ui1.clone());
    let mut cursor = FrameCursor::new();
    cursor.apply(initial.clone()).expect("initial applies");

    // Rebind the exact same immutable hand to the next publisher sequence/tick
    // with the same UI revision.
    let rebound = content_of(&ui1)
        .rebind(identity(s, g, 2, 11, 1))
        .expect("same hand rebind");
    assert!(normal_offer_hand_eq(content_of(&ui1), &rebound));
    assert_ne!(
        content_of(&ui1).as_ref(),
        &rebound,
        "strict identity equality retained"
    );
    assert!(ui_screen_semantic_eq(
        &UiScreen::NormalOffer(content_of(&ui1).clone()),
        &UiScreen::NormalOffer(Arc::new(rebound.clone())),
    ));
    let ui2 = frame_ui(1, rebound.clone());
    assert_ne!(ui1, ui2);
    assert!(ui1.semantic_screen_eq(&ui2));
    assert_eq!(
        publisher
            .publish_keyframe(Tick::new(11), Keyframe::new(vec![], ui2.clone()))
            .expect("same-hand same-revision current rebind accepted")
            .snapshot(),
        snapshot(s, g, 2)
    );
    let receipt = cursor
        .apply(ui2_frame_probe(&ui2))
        .expect("same-hand current rebind applies without revision bump");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.ui().unwrap().revision, 1);
    assert_eq!(cursor.ui(), Some(&ui2));
    assert_eq!(
        cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .snapshot(),
        snapshot(s, g, 2)
    );
    let rebound_frame = cursor.accepted_frame().expect("accepted frame").clone();
    assert_ne!(
        initial.digest(),
        rebound_frame.digest(),
        "identity rebind changes payload digest"
    );
    assert_eq!(cursor.digest(), Some(rebound_frame.digest()));

    // The old accepted UI is not an inherited alias once the current accepted
    // UI was rebound: exact prior accepted UI (ui2) inherits, ui1 does not.
    let inherited_stale = publisher
        .publish_keyframe(Tick::new(12), Keyframe::new(vec![], ui1.clone()))
        .unwrap_err();
    assert!(matches!(
        inherited_stale,
        PublishError::Protocol(ProtocolError::NormalOfferInheritedUiMismatch { .. })
    ));
    let inherited_exact = publisher
        .publish_keyframe(Tick::new(12), Keyframe::new(vec![], ui2.clone()))
        .expect("exact prior accepted UI inherits");
    assert_eq!(inherited_exact.snapshot(), snapshot(s, g, 3));
    let FrameBody::Keyframe(kf) = inherited_exact.body() else {
        panic!("keyframe");
    };
    assert_eq!(kf.ui, ui2);

    // A new hand at the same revision is rejected; at revision+1 it is
    // accepted and visible.
    let keys_new = [
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
    ];
    let seq_next = publisher.next_sequence().unwrap();
    let new_hand_same_rev = frame_with(identity(s, g, seq_next, 13, 1), 2, 5, fire, keys_new);
    assert_eq!(
        publisher
            .publish_keyframe(
                Tick::new(13),
                Keyframe::new(vec![], frame_ui(1, new_hand_same_rev))
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::UiRevisionNotIncreased {
            previous: 1,
            incoming: 1,
        })
    );
    let seq_next = publisher.next_sequence().unwrap();
    let new_hand_rev2 = frame_with(identity(s, g, seq_next, 13, 2), 2, 5, fire, keys_new);
    let new_frame = publisher
        .publish_keyframe(
            Tick::new(13),
            Keyframe::new(vec![], frame_ui(2, new_hand_rev2)),
        )
        .expect("new hand with revision bump accepted");
    // Apply the full published sequence to a fresh cursor: current-bound
    // same-hand rebind (same revision), exact inherited keyframe, then the new
    // hand with revision bump.
    let mut c = FrameCursor::new();
    c.apply(initial).expect("apply initial");
    c.apply(ui2_frame_probe(&ui2))
        .expect("apply current-bound rebind keyframe");
    assert_eq!(c.ui(), Some(&ui2));
    c.apply(inherited_exact)
        .expect("apply exact inherited keyframe");
    assert_eq!(c.ui(), Some(&ui2));
    c.apply(new_frame).expect("apply new hand rev2");
    assert_eq!(c.ui().unwrap().revision, 2);
    assert_eq!(
        c.ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .epoch()
            .get(),
        2
    );
}

fn ui2_frame_probe(ui: &UiSnapshot) -> Arc<PublishedFrame> {
    let identity = content_of(ui).identity();
    keyframe_frame(
        identity.session(),
        identity.generation(),
        identity.snapshot().seq,
        identity.tick().get(),
        ui.clone(),
    )
}

#[test]
fn stale_identity_tick_revision_and_shape_bounds_reject_without_mutation() {
    let s = session(12);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let ui = bound_ui(&publisher, 10, 1, 1, 5, fire, keys);
    let initial = publish_current_keyframe(&mut publisher, 10, ui.clone());
    let mut cursor = FrameCursor::new();
    cursor.apply(initial.clone()).expect("initial applies");
    let before_snapshot = cursor.snapshot();
    let before_digest = cursor.digest();
    let before_ui = cursor.ui().cloned();
    let before_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());

    // Fresh cursor (no prior accepted UI): keyframe with an older inner
    // identity (seq/tick bounded but not current) is rejected, never treated
    // as inherited history.
    let old_identity_frame = keyframe_frame(s, g, 2, 11, ui.clone());
    let mut fresh = FrameCursor::new();
    assert!(matches!(
        fresh.apply(old_identity_frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferBindingNotCurrent { .. })
    ));
    assert_eq!(fresh.snapshot(), None);
    assert!(fresh.needs_keyframe());

    // Rebound identity with a stale tick (changed identity, not exact prior
    // accepted UI): rejected at accepted-state lineage.
    let changed_tick_identity = content_of(&ui)
        .rebind(identity(s, g, 1, 11, 1))
        .expect("rebind with later tick but old seq");
    let rejected = publisher
        .publish_keyframe(
            Tick::new(11),
            Keyframe::new(vec![], frame_ui(1, changed_tick_identity)),
        )
        .unwrap_err();
    assert!(matches!(
        rejected,
        PublishError::Protocol(
            ProtocolError::NormalOfferInheritedUiMismatch { .. }
                | ProtocolError::NormalOfferBindingNotCurrent { .. }
        )
    ));
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert_eq!(cursor.digest(), before_digest);
    assert_eq!(cursor.ui().cloned(), before_ui);
    assert_eq!(Arc::as_ptr(cursor.accepted_frame().unwrap()), before_ptr);

    // Identity sequence/tick bounds in keyframe shape.
    let seq_after = keyframe_frame(
        s,
        g,
        2,
        11,
        frame_ui(1, frame_with(identity(s, g, 3, 11, 1), 1, 5, fire, keys)),
    );
    assert_eq!(
        fresh.apply(seq_after).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferSequenceAfterHeader {
            offer_seq: 3,
            header_seq: 2,
        })
    );
    assert!(fresh.needs_keyframe());
    let tick_after = keyframe_frame(
        s,
        g,
        2,
        11,
        frame_ui(1, frame_with(identity(s, g, 2, 12, 1), 1, 5, fire, keys)),
    );
    assert_eq!(
        fresh.apply(tick_after).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferTickAfterHeader {
            offer_tick: 12,
            header_tick: 11,
        })
    );

    // Identity tick before opened tick is refused by checked rebind/frame
    // validation, not silently repaired.
    assert_eq!(
        content_of(&ui).rebind(identity(s, g, 1, 4, 1)).unwrap_err(),
        NormalOfferError::OpenedAfterSnapshot {
            opened: 5,
            snapshot: 4,
        }
    );
    let zero_seq = NormalOfferIdentity::new(snapshot(s, g, 0), Tick::new(10), 1).unwrap_err();
    assert_eq!(
        zero_seq,
        NormalOfferError::ZeroIdentity { field: "snapshot" }
    );
    let zero_tick = NormalOfferIdentity::new(snapshot(s, g, 1), Tick::new(0), 1).unwrap_err();
    assert_eq!(zero_tick, NormalOfferError::ZeroIdentity { field: "tick" });
    let zero_rev = NormalOfferIdentity::new(snapshot(s, g, 1), Tick::new(10), 0).unwrap_err();
    assert_eq!(
        zero_rev,
        NormalOfferError::ZeroIdentity {
            field: "ui_revision"
        }
    );

    // Wrong session/generation in embedded keyframe identity is typed shape
    // rejection before any state mutation.
    let wrong_session = keyframe_frame(
        s,
        g,
        1,
        10,
        frame_ui(
            1,
            frame_with(identity(session(99), g, 1, 10, 1), 1, 5, fire, keys),
        ),
    );
    assert!(matches!(
        fresh.apply(wrong_session).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferSessionMismatch { .. })
    ));
    let wrong_gen = keyframe_frame(
        s,
        g,
        1,
        10,
        frame_ui(
            1,
            frame_with(identity(s, generation(3), 1, 10, 1), 1, 5, fire, keys),
        ),
    );
    assert!(matches!(
        fresh.apply(wrong_gen).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferGenerationMismatch { .. })
    ));
    assert_eq!(fresh.snapshot(), None);
    assert!(fresh.needs_keyframe());

    // UI revision mismatch between identity and enclosing complete UI snapshot
    // is typed and does not enter the cursor.
    let mut tampered = ui.clone();
    tampered.revision = 0;
    assert_eq!(
        tampered.normal_offer().unwrap_err(),
        ProtocolError::NormalOfferUiRevisionMismatch {
            offer_revision: 1,
            ui_revision: 0,
        }
    );
    assert!(matches!(
        fresh
            .apply(keyframe_frame(s, g, 2, 11, tampered))
            .unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferUiRevisionMismatch { .. })
    ));
}

#[test]
fn projection_reconcile_retains_previous_ui_on_same_hand_rebind_and_preserves_checkpoints() {
    let s = session(13);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let ui1 = bound_ui(&publisher, 10, 1, 1, 5, fire, keys);
    let view1 = OfferView { ui: ui1.clone() };
    let frame1 = adapter
        .reconcile_and_publish(&mut publisher, Tick::new(10), &view1)
        .expect("initial normal keyframe publishes");
    assert_eq!(frame1.snapshot(), snapshot(s, g, 1));
    assert!(frame1.is_keyframe());
    assert_eq!(adapter.checkpoint().last_ui, Some(ui1.clone()));
    let mut cursor = FrameCursor::new();
    cursor.apply(frame1.clone()).expect("initial applies");

    // Incoming view carries a newly rebound identity for the same hand with the
    // same revision (bound to publisher.nextIntSequence). Reconcile must emit a
    // UI delta None and retain the exact previously accepted UI snapshot.
    let rebound_ui = frame_ui(
        1,
        content_of(&ui1)
            .rebind(identity(s, g, 2, 11, 1))
            .expect("rebind"),
    );
    let view2 = OfferView { ui: rebound_ui };
    let frame2 = adapter
        .reconcile_and_publish(&mut publisher, Tick::new(11), &view2)
        .expect("same-hand rebound reconcile publishes");
    assert!(!frame2.is_keyframe());
    assert_eq!(frame2.snapshot(), snapshot(s, g, 2));
    let FrameBody::Delta(delta) = frame2.body() else {
        panic!("delta expected");
    };
    assert!(delta.ui.is_none());
    assert_eq!(adapter.checkpoint().last_ui, Some(ui1.clone()));
    assert_eq!(publisher.current_ui(), Some(&ui1));
    let receipt = cursor.apply(frame2.clone()).expect("delta none applies");
    assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
    assert_eq!(cursor.ui(), Some(&ui1));
    assert_eq!(cursor.ui().unwrap().revision, 1);
    assert_eq!(
        cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .snapshot(),
        snapshot(s, g, 1)
    );

    // Combined checkpoint captures historical inherited inner identity (inner
    // seq 1 < outer checkpoint seq 2) and validates; restore/resume preserves it.
    let pub_cp = publisher.checkpoint().expect("publisher checkpoint");
    assert_eq!(pub_cp.snapshot, snapshot(s, g, 2));
    assert_eq!(pub_cp.ui, ui1);
    pub_cp.validate().expect("inherited checkpoint validates");
    let proj_cp = adapter.checkpoint();
    let combined = PresentationResumeCheckpoint::new(pub_cp, proj_cp).expect("combined checkpoint");
    combined.validate().expect("combined validates");
    // Restoring the combined checkpoint keeps the historical inherited UI and
    // continues at saved sequence + 1 (no fabricated rebind, no UI drift).
    let (restored_publisher, restored_adapter) = combined
        .clone()
        .restore(8)
        .expect("combined restore succeeds");
    assert_eq!(restored_publisher.next_sequence(), Ok(3));
    assert_eq!(restored_publisher.checkpoint().unwrap().ui, ui1);
    assert_eq!(restored_adapter.checkpoint().last_ui, Some(ui1.clone()));
    assert_eq!(restored_adapter.checkpoint().generation, g);

    // Resume a cursor from the checkpoint: forged historical UI at next seq is
    // rejected; exact inherited fresh recovery keyframe is accepted.
    let mut resumed = FrameCursor::new();
    combined.resume_cursor(&mut resumed).expect("resume cursor");
    assert!(resumed.needs_keyframe());
    let forged_history = keyframe_frame(
        s,
        g,
        3,
        12,
        frame_ui(
            1,
            content_of(&ui1)
                .rebind(identity(s, g, 1, 11, 1))
                .expect("rebind"),
        ),
    );
    assert!(matches!(
        resumed.apply(forged_history).unwrap_err(),
        CursorError::Protocol(
            ProtocolError::NormalOfferInheritedUiMismatch { .. }
                | ProtocolError::NormalOfferBindingNotCurrent { .. }
        )
    ));
    assert!(resumed.needs_keyframe());
    assert_eq!(resumed.snapshot(), None);
    let recovery = publisher
        .fresh_recovery_keyframe(Tick::new(12))
        .expect("fresh recovery preserves inherited UI");
    assert_eq!(recovery.snapshot(), snapshot(s, g, 3));
    let FrameBody::Keyframe(recovery_kf) = recovery.body() else {
        panic!("recovery keyframe");
    };
    assert_eq!(recovery_kf.ui, ui1);
    let receipt = resumed.apply(recovery).expect("inherited recovery applies");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(resumed.ui(), Some(&ui1));
    assert_eq!(resumed.ui().unwrap().revision, 1);

    // A second resumed cursor accepts a current-bound same-hand rebind at the
    // same revision (no revision bump, current binding legal).
    let mut current_cursor = FrameCursor::new();
    combined.resume_cursor(&mut current_cursor).expect("resume");
    let next_seq = publisher.next_sequence().unwrap();
    let rebound_next = content_of(&ui1)
        .rebind(identity(s, g, next_seq, 13, 1))
        .expect("rebind next");
    let current_kf = publisher
        .publish_keyframe(
            Tick::new(13),
            Keyframe::new(vec![], frame_ui(1, rebound_next)),
        )
        .expect("current-bound resume keyframe publishes");
    assert_eq!(current_kf.snapshot(), snapshot(s, g, next_seq));
    let receipt = current_cursor
        .apply(current_kf)
        .expect("current-bound same hand rebind accepts at same revision");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(current_cursor.ui().unwrap().revision, 1);
    assert_eq!(
        current_cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .snapshot(),
        snapshot(s, g, next_seq)
    );

    // A forced resync with a current-bound same-hand rebind preserves epoch and
    // does not bump the UI revision; adapter last_ui records the accepted UI.
    let seq_resync = publisher.next_sequence().unwrap();
    let resync_ui = frame_ui(
        1,
        content_of(&ui1)
            .rebind(identity(s, g, seq_resync, 14, 1))
            .expect("rebind resync"),
    );
    let resync_view = OfferView {
        ui: resync_ui.clone(),
    };
    let resync_frame = adapter
        .resync_and_publish(&mut publisher, Tick::new(14), &resync_view)
        .expect("forced current keyframe publishes");
    assert!(resync_frame.is_keyframe());
    assert_eq!(resync_frame.snapshot(), snapshot(s, g, seq_resync));
    let FrameBody::Keyframe(resync_kf) = resync_frame.body() else {
        panic!("resync keyframe");
    };
    assert_eq!(resync_kf.ui, resync_ui);
    assert_eq!(adapter.checkpoint().last_ui, Some(resync_ui.clone()));
    assert_eq!(publisher.current_ui(), Some(&resync_ui));
}

#[test]
fn invalidate_local_rejects_forged_history_and_generation_change_forbids_inheritance() {
    let s = session(14);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let ui = bound_ui(&publisher, 10, 1, 1, 5, fire, keys);
    let initial = publish_current_keyframe(&mut publisher, 10, ui.clone());
    let mut cursor = FrameCursor::new();
    cursor.apply(initial).expect("initial");
    let delta = publisher
        .publish_delta(Tick::new(11), Delta::empty())
        .expect("delta none");
    cursor.apply(delta).expect("delta applies");
    cursor.invalidate_local();
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.fence_snapshot(), Some(snapshot(s, g, 2)));

    // Forged historical NormalOffer keyframe after local invalidation: bounded
    // shape but neither current-bound nor the exact retained accepted UI.
    let forged = keyframe_frame(
        s,
        g,
        3,
        12,
        frame_ui(
            1,
            content_of(&ui)
                .rebind(identity(s, g, 1, 11, 1))
                .expect("rebind"),
        ),
    );
    assert!(matches!(
        cursor.apply(forged).unwrap_err(),
        CursorError::Protocol(
            ProtocolError::NormalOfferInheritedUiMismatch { .. }
                | ProtocolError::NormalOfferBindingNotCurrent { .. }
        )
    ));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.fence_snapshot(), Some(snapshot(s, g, 2)));

    // The exact inherited UI (same complete snapshot) is accepted after local
    // invalidation, as is a current-bound keyframe.
    let exact_recovery = publisher
        .publish_keyframe(Tick::new(12), Keyframe::new(vec![], ui.clone()))
        .expect("exact inherited recovery publishes");
    let receipt = cursor
        .apply(exact_recovery)
        .expect("exact inherited recovery accepted after invalidate_local");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.ui(), Some(&ui));

    // Generation increase cannot inherit the old generation's Normal UI.
    let s_gen = session(24);
    let mut gen_pub = FramePublisher::new(s_gen, g);
    let gen_ui = bound_ui(&gen_pub, 10, 1, 1, 5, fire, keys);
    let gen_initial = publish_current_keyframe(&mut gen_pub, 10, gen_ui.clone());
    let mut gen_cursor = FrameCursor::new();
    gen_cursor.apply(gen_initial).expect("gen0 applies");
    let new_gen = generation(1);
    gen_pub.reset_generation(new_gen).expect("generation reset");
    // Header generation 1 with the old generation identity is rejected shape.
    let old_ui_at_new_gen = keyframe_frame(s_gen, new_gen, 1, 11, gen_ui.clone());
    assert!(matches!(
        gen_cursor.apply(old_ui_at_new_gen).unwrap_err(),
        CursorError::Protocol(ProtocolError::NormalOfferGenerationMismatch { .. })
    ));
    assert!(gen_cursor.needs_keyframe());
    // Current-bound rebind into the new generation is accepted (generation 0 is
    // canonical; generation reset strictly increases).
    let new_gen_frame = frame_with(identity(s_gen, new_gen, 1, 11, 1), 1, 5, fire, keys);
    let new_gen_frame = keyframe_frame(s_gen, new_gen, 1, 11, frame_ui(1, new_gen_frame));
    let receipt = gen_cursor
        .apply(new_gen_frame)
        .expect("new generation current-bound rebind accepts");
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(gen_cursor.ui().unwrap().revision, 1);
    assert_eq!(
        gen_cursor
            .ui()
            .unwrap()
            .normal_offer()
            .unwrap()
            .unwrap()
            .identity()
            .generation(),
        new_gen
    );
}

#[test]
fn rebind_hand_equality_digest_coverage_and_checked_constructor_rejections() {
    let s = session(15);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let base_identity = identity(s, g, 1, 10, 1);
    let base = frame_with(base_identity, 1, 5, fire, keys);
    let base_ref = base.as_ref();

    // Pure rebind preserves the complete immutable hand and never mutates the
    // original frame.
    let rebound = base_ref.rebind(identity(s, g, 2, 11, 2)).expect("rebind");
    assert!(normal_offer_hand_eq(base_ref, &rebound));
    assert_eq!(base_ref, base.as_ref());
    assert_eq!(rebound.identity(), identity(s, g, 2, 11, 2));
    assert_eq!(rebound.epoch(), base_ref.epoch());
    assert_eq!(rebound.opened_tick(), base_ref.opened_tick());
    assert_eq!(rebound.opener(), base_ref.opener());
    assert_eq!(rebound.controls(), base_ref.controls());
    assert_eq!(rebound.offers(), base_ref.offers());
    assert_eq!(
        base_ref.rebind(identity(s, g, 2, 4, 2)).unwrap_err(),
        NormalOfferError::OpenedAfterSnapshot {
            opened: 5,
            snapshot: 4,
        }
    );

    // Same identity/hand digest equality and identity/content sensitivity.
    let digest_of = |frame: &NormalOfferFrame| {
        Frame {
            header: FrameHeader {
                schema: FRAME_SCHEMA_VERSION,
                snapshot: identity(s, g, 1, 10, 1).snapshot(),
                base: None,
                tick: Tick::new(10),
                tick_duration: d2s_client_api::CANONICAL_TICK_DURATION,
            },
            body: FrameBody::Keyframe(Keyframe::new(
                vec![],
                UiSnapshot::new(1, UiScreen::NormalOffer(Arc::new(frame.clone()))),
            )),
        }
        .payload_digest()
    };
    let base_digest = digest_of(base_ref);
    assert_eq!(base_digest, digest_of(base_ref));
    assert_ne!(
        base_digest,
        digest_of(&rebound),
        "identity participates in payload digest"
    );

    // Semantic hand equality excludes ONLY publication identity. Every hand
    // field mutation changes it.
    let epoch_changed = NormalOfferFrame::new(
        base_identity,
        NormalOfferEpoch::try_new(2).unwrap(),
        base_ref.opened_tick(),
        base_ref.opener(),
        base_ref.offers().to_vec(),
        base_ref.controls(),
    )
    .expect("epoch changed valid");
    assert!(!normal_offer_hand_eq(base_ref, &epoch_changed));
    let opened_changed = NormalOfferFrame::new(
        base_identity,
        base_ref.epoch(),
        Tick::new(6),
        base_ref.opener(),
        base_ref.offers().to_vec(),
        base_ref.controls(),
    )
    .expect("opened changed valid");
    assert!(!normal_offer_hand_eq(base_ref, &opened_changed));

    // Reordered card order is a different immutable hand (still valid).
    let reordered_keys = [keys[2], keys[1], keys[0]];
    let reordered = frame_with(base_identity, 1, 5, fire, reordered_keys);
    assert!(!normal_offer_hand_eq(base_ref, reordered.as_ref()));
    // Different opener hand.
    let ice = frame_with(
        base_identity,
        1,
        5,
        NormalOfferOpenerSkill::IceBolt,
        keys_for(NormalOfferOpenerSkill::IceBolt),
    );
    assert!(!normal_offer_hand_eq(base_ref, ice.as_ref()));
    // Controls mutation.
    let controls_changed = NormalOfferFrame::new(
        base_identity,
        base_ref.epoch(),
        base_ref.opened_tick(),
        base_ref.opener(),
        base_ref.offers().to_vec(),
        controls_with_skip(1),
    )
    .expect("controls changed valid");
    assert!(!normal_offer_hand_eq(base_ref, &controls_changed));

    // Visual mutation (frame style/rarity) changes hand equality and digest.
    let cards_visual = base_ref
        .offers()
        .iter()
        .map(|card| {
            NormalOfferCard::new(
                card.position(),
                card.key(),
                card.ranks(),
                card.application(),
                card.support(),
                NormalOfferCardVisual::new(
                    card.visual().key(),
                    NormalOfferFrameStyle::Dim,
                    NormalOfferRarity::Rare,
                ),
                card.content().clone(),
            )
            .expect("visual changed card valid")
        })
        .collect();
    let visual_changed = NormalOfferFrame::new(
        base_identity,
        base_ref.epoch(),
        base_ref.opened_tick(),
        base_ref.opener(),
        cards_visual,
        base_ref.controls(),
    )
    .expect("visual changed frame valid");
    assert!(!normal_offer_hand_eq(base_ref, &visual_changed));
    assert_ne!(base_digest, digest_of(&visual_changed));

    // Locale/source text mutation changes hand equality and digest. Full long
    // text bytes participate: changing only the final character changes digest.
    let long_text = "Description for skill:fireBolt ".repeat(2048);
    let cards_text = |description: String| -> Vec<NormalOfferCard> {
        base_ref
            .offers()
            .iter()
            .enumerate()
            .map(|(index, card)| {
                if index == 0 {
                    let key = card.key();
                    let rank = card.ranks().target();
                    let text = NormalOfferCardText::new(
                        key,
                        rank,
                        localized(
                            key,
                            NormalOfferTextRole::Title,
                            rank,
                            "Title skill:fireBolt",
                        ),
                        localized(key, NormalOfferTextRole::Subtitle, rank, "Subtitle 2"),
                        localized(
                            key,
                            NormalOfferTextRole::Brief,
                            rank,
                            "Brief retained independently",
                        ),
                        localized(
                            key,
                            NormalOfferTextRole::Description,
                            rank,
                            description.clone(),
                        ),
                        NormalOfferCardDetail::NotProvided,
                    )
                    .unwrap();
                    NormalOfferCard::new(
                        card.position(),
                        card.key(),
                        card.ranks(),
                        card.application(),
                        card.support(),
                        card.visual(),
                        NormalOfferCardContent::SourceBacked(Box::new(text)),
                    )
                    .unwrap()
                } else {
                    card.clone()
                }
            })
            .collect()
    };
    let long_a = NormalOfferFrame::new(
        base_identity,
        base_ref.epoch(),
        base_ref.opened_tick(),
        base_ref.opener(),
        cards_text(long_text.clone()),
        base_ref.controls(),
    )
    .unwrap();
    let mut long_b_text = long_text.clone();
    long_b_text.pop();
    long_b_text.push('!');
    let long_b = NormalOfferFrame::new(
        base_identity,
        base_ref.epoch(),
        base_ref.opened_tick(),
        base_ref.opener(),
        cards_text(long_b_text),
        base_ref.controls(),
    )
    .unwrap();
    assert!(!normal_offer_hand_eq(&long_a, &long_b));
    assert_ne!(digest_of(&long_a), digest_of(&long_b));
    let locale_cards = base_ref
        .offers()
        .iter()
        .map(|card| {
            let text = text_for_locale(card.key(), card.ranks().target(), "ko-KR");
            NormalOfferCard::new(
                card.position(),
                card.key(),
                card.ranks(),
                card.application(),
                card.support(),
                card.visual(),
                NormalOfferCardContent::SourceBacked(Box::new(text)),
            )
            .unwrap()
        })
        .collect();
    let locale_changed = NormalOfferFrame::new(
        base_identity,
        base_ref.epoch(),
        base_ref.opened_tick(),
        base_ref.opener(),
        locale_cards,
        base_ref.controls(),
    )
    .unwrap();
    assert!(!normal_offer_hand_eq(base_ref, &locale_changed));
    assert_ne!(base_digest, digest_of(&locale_changed));

    // Checked constructors reject tampered/unsupported DTO shapes explicitly.
    let fire_key = NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt);
    let armor_key = NormalOfferCardKey::Skill(NormalOfferSkillKey::FrozenArmor);
    let vitality_key = NormalOfferCardKey::Passive(NormalOfferPassiveKey::Vitality);
    let duplicate_keys = NormalOfferFrame::new(
        base_identity,
        NormalOfferEpoch::try_new(1).unwrap(),
        Tick::new(5),
        fire,
        vec![
            card_at(0, fire, fire_key),
            card_at(1, fire, armor_key),
            card_at(2, fire, fire_key),
        ],
        controls_with_skip(2),
    )
    .unwrap_err();
    assert_eq!(
        duplicate_keys,
        NormalOfferError::DuplicateCardKey {
            first: 0,
            second: 2,
            key: fire_key,
        }
    );
    let wrong_positions = NormalOfferFrame::new(
        base_identity,
        NormalOfferEpoch::try_new(1).unwrap(),
        Tick::new(5),
        fire,
        vec![
            card_at(0, fire, fire_key),
            card_at(2, fire, armor_key),
            card_at(1, fire, vitality_key),
        ],
        controls_with_skip(2),
    )
    .unwrap_err();
    assert_eq!(
        wrong_positions,
        NormalOfferError::PositionMismatch {
            slot: 1,
            found: NormalOfferPosition::try_new(2).unwrap(),
        }
    );
    let wrong_application = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        fire_key,
        NormalOfferRankTransition::new(1, 2, 8).unwrap(),
        NormalOfferApplication::SupportedHeldSkillLevelTwo {
            skill: NormalOfferOpenerSkill::IceBolt,
        },
        NormalOfferCardSupport::Selectable,
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        NormalOfferCardContent::SourceBacked(Box::new(text_for(fire_key, 2))),
    )
    .unwrap_err();
    assert_eq!(
        wrong_application,
        NormalOfferError::ApplicationKeyMismatch {
            key: fire_key,
            claimed: NormalOfferOpenerSkill::IceBolt,
        }
    );
    let application_support_mismatch = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        fire_key,
        NormalOfferRankTransition::new(1, 2, 8).unwrap(),
        NormalOfferApplication::SupportedHeldSkillLevelTwo {
            skill: NormalOfferOpenerSkill::FireBolt,
        },
        NormalOfferCardSupport::Unsupported(NormalOfferCardUnsupported::Catalog(
            NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
        )),
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        NormalOfferCardContent::SourceBacked(Box::new(text_for(fire_key, 2))),
    )
    .unwrap_err();
    assert_eq!(
        application_support_mismatch,
        NormalOfferError::SupportApplicationMismatch { key: fire_key }
    );
    let bad_visual = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        armor_key,
        NormalOfferRankTransition::new(0, 1, 8).unwrap(),
        expected_application(fire, armor_key),
        NormalOfferCardSupport::Unsupported(NormalOfferCardUnsupported::Catalog(
            NormalOfferUnsupportedEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
        )),
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        NormalOfferCardContent::SourceBacked(Box::new(text_for(armor_key, 1))),
    )
    .unwrap_err();
    assert_eq!(
        bad_visual,
        NormalOfferError::VisualKeyMismatch {
            key: armor_key,
            found: NormalOfferVisualKey::FireBolt,
            expected: NormalOfferVisualKey::FrozenArmor,
        }
    );
    let bad_locale = NormalOfferCardText::new(
        fire_key,
        2,
        localized(fire_key, NormalOfferTextRole::Title, 2, "Title"),
        localized_in(
            fire_key,
            NormalOfferTextRole::Subtitle,
            2,
            "ko-KR",
            "Subtitle",
        ),
        localized(fire_key, NormalOfferTextRole::Brief, 2, "Brief"),
        localized(fire_key, NormalOfferTextRole::Description, 2, "Description"),
        NormalOfferCardDetail::NotProvided,
    )
    .unwrap_err();
    assert_eq!(
        bad_locale,
        NormalOfferError::LocaleMismatch {
            key: fire_key,
            expected: "en-US".to_owned(),
            found: "ko-KR".to_owned(),
        }
    );
    // target 3 <= max 8 is constructible at the rank-transition layer, but
    // NormalOfferCard rejects it as an invalid offered rank.
    let rank_three = NormalOfferRankTransition::new(0, 3, 8).expect("generic transition");
    let bad_rank_card = NormalOfferCard::new(
        NormalOfferPosition::FIRST,
        fire_key,
        rank_three,
        NormalOfferApplication::Unsupported(NormalOfferCardUnsupported::Catalog(
            NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
        )),
        NormalOfferCardSupport::Unsupported(NormalOfferCardUnsupported::Catalog(
            NormalOfferUnsupportedEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
        )),
        NormalOfferCardVisual::new(
            NormalOfferVisualKey::FireBolt,
            NormalOfferFrameStyle::Base,
            NormalOfferRarity::Magic,
        ),
        NormalOfferCardContent::SourceBacked(Box::new(text_for(fire_key, 3))),
    )
    .unwrap_err();
    assert_eq!(
        bad_rank_card,
        NormalOfferError::InvalidOfferedRank {
            key: fire_key,
            target: 3,
            reason: "Normal level-2 cards target rank 1 or 2",
        }
    );
    assert!(matches!(
        NormalOfferRankTransition::new(2, 1, 8).unwrap_err(),
        NormalOfferError::InvalidRank {
            current: 2,
            target: 1,
            max: 8,
            ..
        }
    ));
}

#[test]
fn exhausted_sequence_publication_failure_leaves_inherited_normal_ui_checkpoint_unchanged() {
    let s = session(16);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    // Historical inherited inner identity (seq 1, tick 10) inside a restored
    // checkpoint at sequence u64::MAX/tick 11. Valid shape: inner <= outer.
    let offer_identity = identity(s, g, 1, 10, 1);
    let frame = frame_with(offer_identity, 1, 5, fire, keys);
    let ui = frame_ui(1, frame);
    let checkpoint = PublisherCheckpoint {
        session: s,
        generation: g,
        snapshot: snapshot(s, g, u64::MAX),
        tick: Tick::new(11),
        ui: ui.clone(),
        entities: vec![],
        used_slots: vec![],
        max_used_slot: None,
        routine_next_keyframe_tick: Some(Tick::new(311)),
    };
    checkpoint
        .validate()
        .expect("inherited exhausted checkpoint validates");
    let mut publisher = FramePublisher::restore(checkpoint, 8).expect("restore exhausted sequence");
    assert_eq!(
        publisher.next_sequence(),
        Err(PublishError::SequenceExhausted)
    );
    let before_ui = publisher.checkpoint().unwrap().ui;
    let before_snapshot = publisher.checkpoint().unwrap().snapshot;
    // New current-bound frame that would otherwise be valid is refused solely
    // by sequence exhaustion before any state/UI mutation.
    let next_reb = content_of(&ui)
        .rebind(identity(s, g, 1, 12, 1))
        .expect("rebind");
    assert_eq!(
        publisher
            .publish_keyframe(Tick::new(12), Keyframe::new(vec![], frame_ui(1, next_reb)))
            .unwrap_err(),
        PublishError::SequenceExhausted
    );
    assert_eq!(publisher.checkpoint().unwrap().ui, before_ui);
    assert_eq!(publisher.checkpoint().unwrap().snapshot, before_snapshot);
    assert!(publisher.requires_keyframe());
    // Delta publication is also starved without partial UI mutation.
    assert_eq!(
        publisher
            .publish_delta(Tick::new(12), Delta::empty())
            .unwrap_err(),
        PublishError::KeyframeRequired
    );
    assert_eq!(publisher.checkpoint().unwrap().ui, before_ui);
}

#[test]
fn valid_hand_semantic_mutations_at_same_revision_reject_without_mutation() {
    let s = session(17);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let ui = bound_ui(&publisher, 10, 1, 1, 5, fire, keys);
    let initial = publish_current_keyframe(&mut publisher, 10, ui.clone());
    let mut cursor = FrameCursor::new();
    cursor.apply(initial.clone()).expect("initial applies");
    let base_frame = content_of(&ui).as_ref();

    // Every valid-but-different immutable hand at the same revision must be
    // refused as a screen change without a revision bump, leaving both the
    // publisher and cursor untouched.
    let mut rejected_candidates: Vec<UiSnapshot> = Vec::new();
    // 1. Epoch change.
    rejected_candidates.push(frame_ui(
        1,
        NormalOfferFrame::new(
            identity(s, g, 2, 11, 1),
            NormalOfferEpoch::try_new(2).unwrap(),
            base_frame.opened_tick(),
            base_frame.opener(),
            base_frame.offers().to_vec(),
            base_frame.controls(),
        )
        .unwrap(),
    ));
    // 2. Reordered card order.
    rejected_candidates.push(frame_ui(
        1,
        frame_with(
            identity(s, g, 2, 11, 1),
            1,
            5,
            fire,
            [keys[2], keys[1], keys[0]],
        ),
    ));
    // 3. Content change.
    let mutated_cards: Vec<_> = base_frame
        .offers()
        .iter()
        .enumerate()
        .map(|(index, card)| {
            if index == 1 {
                let key = card.key();
                let rank = card.ranks().target();
                let text = text_for_locale(key, rank, "en-GB");
                NormalOfferCard::new(
                    card.position(),
                    card.key(),
                    card.ranks(),
                    card.application(),
                    card.support(),
                    card.visual(),
                    NormalOfferCardContent::SourceBacked(Box::new(text)),
                )
                .unwrap()
            } else {
                card.clone()
            }
        })
        .collect();
    rejected_candidates.push(frame_ui(
        1,
        NormalOfferFrame::new(
            identity(s, g, 2, 11, 1),
            NormalOfferEpoch::try_new(1).unwrap(),
            Tick::new(5),
            fire,
            mutated_cards,
            base_frame.controls(),
        )
        .unwrap(),
    ));
    // 4. Opener change (valid all-new hand).
    rejected_candidates.push(frame_ui(
        1,
        frame_with(
            identity(s, g, 2, 11, 1),
            1,
            5,
            NormalOfferOpenerSkill::IceBolt,
            keys_for(NormalOfferOpenerSkill::IceBolt),
        ),
    ));
    // 5. Controls change.
    rejected_candidates.push(frame_ui(
        1,
        NormalOfferFrame::new(
            identity(s, g, 2, 11, 1),
            NormalOfferEpoch::try_new(1).unwrap(),
            Tick::new(5),
            fire,
            base_frame.offers().to_vec(),
            controls_with_skip(1),
        )
        .unwrap(),
    ));
    // 6. Visual change.
    let visual_cards: Vec<_> = base_frame
        .offers()
        .iter()
        .map(|card| {
            NormalOfferCard::new(
                card.position(),
                card.key(),
                card.ranks(),
                card.application(),
                card.support(),
                NormalOfferCardVisual::new(
                    card.visual().key(),
                    NormalOfferFrameStyle::Dim,
                    card.visual().rarity(),
                ),
                card.content().clone(),
            )
            .unwrap()
        })
        .collect();
    rejected_candidates.push(frame_ui(
        1,
        NormalOfferFrame::new(
            identity(s, g, 2, 11, 1),
            NormalOfferEpoch::try_new(1).unwrap(),
            Tick::new(5),
            fire,
            visual_cards,
            base_frame.controls(),
        )
        .unwrap(),
    ));
    // 7. Locale change.
    let locale_cards: Vec<_> = base_frame
        .offers()
        .iter()
        .map(|card| {
            let text = text_for_locale(card.key(), card.ranks().target(), "de-DE");
            NormalOfferCard::new(
                card.position(),
                card.key(),
                card.ranks(),
                card.application(),
                card.support(),
                card.visual(),
                NormalOfferCardContent::SourceBacked(Box::new(text)),
            )
            .unwrap()
        })
        .collect();
    rejected_candidates.push(frame_ui(
        1,
        NormalOfferFrame::new(
            identity(s, g, 2, 11, 1),
            NormalOfferEpoch::try_new(1).unwrap(),
            Tick::new(5),
            fire,
            locale_cards,
            base_frame.controls(),
        )
        .unwrap(),
    ));

    for candidate in rejected_candidates {
        assert!(candidate.normal_offer().unwrap().is_some());
        assert_ne!(candidate, ui);
        assert_eq!(
            publisher
                .publish_keyframe(Tick::new(11), Keyframe::new(vec![], candidate.clone()))
                .unwrap_err(),
            PublishError::Protocol(ProtocolError::UiRevisionNotIncreased {
                previous: 1,
                incoming: 1,
            })
        );
        assert_eq!(publisher.current_ui(), Some(&ui));
        assert_eq!(publisher.next_sequence(), Ok(2));
        assert!(matches!(
            cursor
                .apply(keyframe_frame(s, g, 2, 11, candidate))
                .unwrap_err(),
            CursorError::Protocol(ProtocolError::UiRevisionNotIncreased {
                previous: 1,
                incoming: 1,
            })
        ));
        assert!(cursor.needs_keyframe());
        assert_eq!(cursor.snapshot(), Some(snapshot(s, g, 1)));
        assert_eq!(cursor.ui(), Some(&ui));
    }
    // After all rejected valid mutations, the unchanged prior accepted UI is
    // still publishable at the same next sequence and clears the cursor latch.
    let valid_seq2 = publisher
        .publish_keyframe(Tick::new(11), Keyframe::new(vec![], ui.clone()))
        .expect("exact inherited recovery publishes");
    assert_eq!(valid_seq2.snapshot(), snapshot(s, g, 2));
    cursor
        .apply(valid_seq2)
        .expect("valid inherited keyframe clears latch");
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.ui(), Some(&ui));
    assert_eq!(cursor.snapshot(), Some(snapshot(s, g, 2)));
}

#[test]
fn stale_ui_revision_regression_with_current_bound_normal_offer_rejects() {
    let s = session(31);
    let g = generation(0);
    let fire = NormalOfferOpenerSkill::FireBolt;
    let keys = keys_for(fire);
    let keys2 = [
        NormalOfferCardKey::Skill(NormalOfferSkillKey::FireBolt),
        NormalOfferCardKey::Skill(NormalOfferSkillKey::IceBolt),
        NormalOfferCardKey::Passive(NormalOfferPassiveKey::Warmth),
    ];
    let mut publisher = FramePublisher::with_capacity(s, g, 8).expect("capacity");
    let ui1 = bound_ui(&publisher, 10, 1, 1, 5, fire, keys);
    let _ = publish_current_keyframe(&mut publisher, 10, ui1.clone());
    let ui2 = bound_ui(&publisher, 11, 2, 2, 5, fire, keys2);
    let kf2 = publisher
        .publish_keyframe(Tick::new(11), Keyframe::new(vec![], ui2.clone()))
        .expect("revision 2 new hand publishes");
    let mut cursor = FrameCursor::new();
    cursor.apply(kf2).expect("revision 2 applies");
    assert_eq!(cursor.ui().unwrap().revision, 2);

    // A structurally valid, current-bound Normal offer whose UI revision
    // regresses relative to the accepted revision 2 is rejected typed.
    let seq3 = publisher.next_sequence().unwrap();
    let regressed_offer = frame_with(
        identity(s, g, seq3, 12, 1),
        3,
        5,
        fire,
        keys_for(NormalOfferOpenerSkill::IceBolt),
    );
    let regressed_ui = frame_ui(1, regressed_offer);
    assert!(regressed_ui.normal_offer().unwrap().is_some());
    assert_eq!(
        publisher
            .publish_keyframe(Tick::new(12), Keyframe::new(vec![], regressed_ui.clone()))
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::UiRevisionRegressed {
            previous: 2,
            incoming: 1,
        })
    );
    assert_eq!(publisher.current_ui(), Some(&ui2));
    assert_eq!(publisher.next_sequence(), Ok(seq3));
    assert_eq!(
        cursor
            .apply(keyframe_frame(s, g, seq3, 12, regressed_ui))
            .unwrap_err(),
        CursorError::Protocol(ProtocolError::UiRevisionRegressed {
            previous: 2,
            incoming: 1,
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.ui(), Some(&ui2));
    assert_eq!(cursor.snapshot(), Some(snapshot(s, g, 2)));
}
