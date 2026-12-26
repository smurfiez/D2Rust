mod common;

use std::sync::Arc;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, ApplyOutcome, CursorError, Delta, EntityUpdate, FrameCursor,
    FramePublisher, Keyframe, MAX_RETAINED_FRAMES, PublishError, Tick, UiScreen, UiSnapshot,
};

#[test]
fn sequence_increments_every_frame_and_keyframes_hit_capacity_and_cadence_ticks() {
    let s = session(1);
    let g = generation(2);
    let mut publisher = FramePublisher::new(s, g);
    assert!(publisher.requires_keyframe());
    assert_eq!(
        publisher
            .publish_delta(Tick(0), Delta::empty())
            .unwrap_err(),
        PublishError::KeyframeRequired
    );

    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe {
                entities: vec![entity(0, g, 0)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    assert_eq!(initial.snapshot(), snap(s, g, 1));
    assert_eq!(initial.header().base, None);
    assert_eq!(initial.header().tick, Tick(0));
    assert!(initial.is_keyframe());

    let mut cursor = FrameCursor::new();
    assert!(cursor.needs_keyframe());
    let receipt = cursor.apply(initial.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(receipt.snapshot(), snap(s, g, 1));
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.ui().unwrap().screen, UiScreen::None);

    for tick in 1..=300u64 {
        // Every frame, including empty deltas and keyframes, advances seq by one.
        let frame = publisher.publish_delta(Tick(tick), Delta::empty()).unwrap();
        assert_eq!(frame.snapshot(), snap(s, g, tick + 1));
        assert_eq!(frame.header().tick, Tick(tick));
        assert_eq!(frame.header().schema, d2s_client_api::FRAME_SCHEMA_VERSION);
        assert_eq!(
            frame.header().tick_duration,
            d2s_client_api::CANONICAL_TICK_DURATION
        );

        if tick == 256 || tick == 300 {
            assert!(frame.is_keyframe(), "tick {tick} must be a keyframe");
            assert_eq!(frame.header().base, None);
        } else {
            assert!(!frame.is_keyframe(), "tick {tick}");
            assert_eq!(
                frame.header().base,
                Some(snap(s, g, tick)),
                "delta base is the immediately preceding snapshot"
            );
        }

        let receipt = cursor.apply(frame.clone()).unwrap();
        assert!(!cursor.needs_keyframe());
        assert_eq!(receipt.snapshot(), snap(s, g, tick + 1));
        if frame.is_keyframe() {
            assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
        } else {
            assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
        }
    }

    assert_eq!(publisher.history_len(), MAX_RETAINED_FRAMES);
    let retained: Vec<u64> = publisher
        .retained_frames()
        .map(|frame| frame.snapshot().seq)
        .collect();
    assert_eq!(retained.len(), 256);
    assert_eq!(retained[0], 46);
    assert_eq!(*retained.last().unwrap(), 301);
    assert!(retained.windows(2).all(|pair| pair[1] == pair[0] + 1));
    assert_eq!(publisher.latest().unwrap().snapshot(), snap(s, g, 301));
    assert_eq!(
        publisher.latest_keyframe().unwrap().snapshot(),
        snap(s, g, 301)
    );
    assert_eq!(cursor.entity_count(), 1);
    assert_eq!(cursor.ui().unwrap().screen, UiScreen::None);
}

#[test]
fn capacity_eviction_keeps_reader_allocations_valid_and_recovers_immediately() {
    let s = session(7);
    let g = generation(1);
    let mut publisher = FramePublisher::with_capacity(s, g, 8).unwrap();

    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe {
                entities: vec![entity(0, g, 0)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    let held_initial = initial.clone();
    let held_digest = initial.digest();
    let held_pointer = Arc::as_ptr(&held_initial);

    // This cursor is intentionally lagging; it only accepts the initial frame.
    let mut lagging = FrameCursor::new();
    lagging.apply(initial.clone()).unwrap();

    for tick in 1..=7u64 {
        let frame = publisher.publish_delta(Tick(tick), Delta::empty()).unwrap();
        // History still has room for 8 frames: keyframe + 7 deltas.
        assert!(!frame.is_keyframe(), "tick {tick}");
    }
    assert_eq!(publisher.history_len(), 8);

    // The ninth publication would evict the only retained keyframe, so the
    // publisher immediately promotes this delta to a full keyframe.
    let forced = publisher.publish_delta(Tick(8), Delta::empty()).unwrap();
    assert_eq!(forced.snapshot(), snap(s, g, 9));
    assert!(forced.is_keyframe());
    assert_eq!(forced.header().base, None);
    assert_eq!(forced.header().tick, Tick(8));

    // Producer history evicted seq 1 without modifying the reader's allocation.
    assert_eq!(publisher.history_len(), 8);
    let retained: Vec<u64> = publisher
        .retained_frames()
        .map(|frame| frame.snapshot().seq)
        .collect();
    assert_eq!(retained, vec![2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(held_initial.snapshot().seq, 1);
    assert_eq!(held_initial.digest(), held_digest);
    assert_eq!(Arc::as_ptr(&held_initial), held_pointer);
    assert_eq!(held_initial.header().tick, Tick(0));
    assert_eq!(held_initial.header().base, None);
    assert!(!Arc::ptr_eq(&held_initial, &forced));

    // Lagging reader at seq 1 missed seq 2..8, but the promoted keyframe is
    // self-contained and recovers it immediately with no wait for tick 300.
    let receipt = lagging.apply(forced.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(lagging.snapshot(), Some(snap(s, g, 9)));
    assert!(!lagging.needs_keyframe());
    assert_eq!(lagging.entity_count(), 1);
    assert_eq!(
        lagging
            .entity(d2s_client_api::PresentationEntityId::new(0, g))
            .unwrap()
            .position
            .x
            .raw(),
        0
    );

    // Normal deltas continue from the recovered keyframe.
    let after = publisher.publish_delta(Tick(9), Delta::empty()).unwrap();
    assert!(!after.is_keyframe());
    assert_eq!(
        lagging.apply(after).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );

    // Dropping the publisher cannot invalidate a reader-owned allocation.
    drop(publisher);
    drop(initial);
    assert_eq!(held_initial.snapshot().seq, 1);
    assert_eq!(held_initial.digest(), held_digest);
    assert_eq!(Arc::as_ptr(&held_initial), held_pointer);
    // No producer history or cursor still pins the evicted allocation. The
    // only remaining strong reference is this test's own immutable handle.
    assert_eq!(Arc::strong_count(&held_initial), 1);
}

#[test]
fn long_run_history_is_bounded_always_has_a_keyframe_and_fresh_cursor_can_rejoin() {
    let s = session(2);
    let g = generation(0);
    let mut publisher = FramePublisher::new(s, g);
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe {
                entities: vec![entity(0, g, 0)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    let held_first = initial.clone();
    let first_digest = initial.digest();

    let mut keyframe_ticks = vec![0u64];
    for tick in 1..=1000u64 {
        let frame = publisher.publish_delta(Tick(tick), Delta::empty()).unwrap();
        assert_eq!(frame.snapshot().seq, tick + 1);
        assert!(publisher.history_len() <= MAX_RETAINED_FRAMES);
        if frame.is_keyframe() {
            keyframe_ticks.push(tick);
        }
        assert_ne!(Arc::as_ptr(&frame), Arc::as_ptr(&held_first));
    }

    // Routine cadence is anchored to the generation start even when capacity
    // keyframes occur in between.
    for tick in [300u64, 600, 900] {
        assert!(
            keyframe_ticks.contains(&tick),
            "routine keyframe missing at tick {tick}: {keyframe_ticks:?}"
        );
    }
    // No gap between keyframes exceeds the routine bound.
    assert!(
        keyframe_ticks
            .windows(2)
            .all(|pair| pair[1] - pair[0] <= 300),
        "keyframe gaps exceed 300 ticks: {keyframe_ticks:?}"
    );
    // Capacity forced a keyframe before the routine tick 300 checkpoint.
    assert!(keyframe_ticks.contains(&256));

    assert_eq!(publisher.history_len(), MAX_RETAINED_FRAMES);
    let retained: Vec<u64> = publisher
        .retained_frames()
        .map(|frame| frame.snapshot().seq)
        .collect();
    assert_eq!(retained.len(), MAX_RETAINED_FRAMES);
    assert_eq!(retained[0], 1001 - MAX_RETAINED_FRAMES as u64 + 1);
    assert_eq!(*retained.last().unwrap(), 1001);
    assert!(!retained.contains(&1));

    // The old allocation still has exactly the initial content.
    assert_eq!(held_first.snapshot().seq, 1);
    assert_eq!(held_first.digest(), first_digest);
    assert_eq!(held_first.header().tick, Tick(0));

    // A brand-new cursor can initialize from the newest retained keyframe and
    // then advance through retained deltas to the latest frame.
    let latest_keyframe = publisher.latest_keyframe().unwrap();
    let keyframe_seq = latest_keyframe.snapshot().seq;
    assert!(retained.contains(&keyframe_seq));
    let mut fresh = FrameCursor::new();
    fresh.apply(latest_keyframe).unwrap();
    for frame in publisher
        .retained_frames()
        .filter(|frame| frame.snapshot().seq > keyframe_seq)
    {
        fresh.apply((*frame).clone()).unwrap();
    }
    assert_eq!(fresh.snapshot(), publisher.latest().map(|f| f.snapshot()));
    assert!(!fresh.needs_keyframe());
    assert_eq!(fresh.entity_count(), 1);
}

#[test]
fn cursor_rejections_are_atomic_latch_and_only_keyframe_recovers() {
    let s = session(11);
    let g = generation(2);
    let mut publisher = FramePublisher::new(s, g);
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe {
                entities: vec![entity(0, g, 0)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    let mut cursor = FrameCursor::new();
    cursor.apply(initial).unwrap();

    let mut delta = Delta::empty();
    let mut update = EntityUpdate::new(d2s_client_api::PresentationEntityId::new(0, g));
    update.position = Some(d2s_client_api::Position::from_raw(5, 0));
    delta.updates.push(update);
    delta.spawns.push(entity(1, g, 3));
    delta.ui = Some(UiSnapshot::new(1, UiScreen::Pause));
    let accepted = publisher.publish_delta(Tick(1), delta).unwrap();
    let receipt = cursor.apply(accepted.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
    let before_snapshot = cursor.snapshot().unwrap();
    let before_digest = cursor.digest().unwrap();
    let before_frame_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_entity = cursor
        .entity(d2s_client_api::PresentationEntityId::new(0, g))
        .unwrap()
        .clone();
    let before_ui = cursor.ui().unwrap().clone();

    // Structurally valid frame that violates state invariants (unknown update).
    let mut bad = Delta::empty();
    bad.updates.push(EntityUpdate {
        position: Some(d2s_client_api::Position::from_raw(1, 1)),
        ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(99, g))
    });
    let bad_frame = delta_frame(
        s,
        g,
        accepted.snapshot().seq + 1,
        accepted.snapshot().seq,
        2,
        bad,
    );
    let err = cursor.apply(bad_frame).unwrap_err();
    assert_eq!(
        err,
        CursorError::Protocol(d2s_client_api::ProtocolError::UnknownEntity {
            id: d2s_client_api::PresentationEntityId::new(99, g)
        })
    );
    assert!(cursor.needs_keyframe());
    // Nothing from the rejected candidate was applied.
    assert_eq!(cursor.snapshot(), Some(before_snapshot));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert_eq!(
        Arc::as_ptr(cursor.accepted_frame().unwrap()),
        before_frame_ptr
    );
    assert_eq!(cursor.entity_count(), 2);
    assert_eq!(
        cursor
            .entity(d2s_client_api::PresentationEntityId::new(0, g))
            .unwrap(),
        &before_entity
    );
    assert_eq!(cursor.ui().unwrap(), &before_ui);

    // A valid delta cannot recover while latched.
    let valid_delta = publisher.publish_delta(Tick(2), Delta::empty()).unwrap();
    assert!(!valid_delta.is_keyframe());
    let err = cursor.apply(valid_delta).unwrap_err();
    assert_eq!(err, CursorError::NeedsKeyframe);
    assert_eq!(cursor.snapshot(), Some(before_snapshot));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert!(cursor.needs_keyframe());

    // A self-contained keyframe clears the latch and resumes normal deltas.
    let recovery = publisher
        .publish_keyframe(
            Tick(3),
            Keyframe {
                entities: vec![entity(0, g, 5), entity(1, g, 3)],
                ui: UiSnapshot::new(1, UiScreen::Pause),
            },
        )
        .unwrap();
    let receipt = cursor.apply(recovery.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(recovery.snapshot()));
    assert_eq!(cursor.entity_count(), 2);

    let next = publisher
        .publish_delta(
            Tick(4),
            Delta {
                spawns: vec![entity(2, g, 9)],
                ..Delta::empty()
            },
        )
        .unwrap();
    assert_eq!(
        cursor.apply(next).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.entity_count(), 3);
}

#[test]
fn stale_out_of_order_conflicting_and_gap_cases_latch_without_partial_application() {
    let s = session(9);
    let g = generation(4);
    let kf1 = keyframe_frame(s, g, 1, 0, vec![], UiSnapshot::none(0));
    let d2 = delta_frame(s, g, 2, 1, 1, Delta::empty());
    let mut cursor = FrameCursor::new();
    cursor.apply(kf1.clone()).unwrap();
    cursor.apply(d2.clone()).unwrap();
    assert_eq!(
        cursor.apply(d2.clone()).unwrap().outcome,
        ApplyOutcome::IdempotentReplay
    );
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));

    // An older frame latches and leaves state intact.
    let before = cursor.digest().unwrap();
    let err = cursor.apply(kf1.clone()).unwrap_err();
    assert_eq!(
        err,
        CursorError::StaleFrame {
            snapshot: snap(s, g, 1),
            accepted: snap(s, g, 2)
        }
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));
    assert_eq!(cursor.digest(), Some(before));

    // Replaying the accepted delta while latched does not clear recovery.
    assert_eq!(
        cursor.apply(d2.clone()).unwrap_err(),
        CursorError::NeedsKeyframe
    );
    assert!(cursor.needs_keyframe());

    // A later keyframe recovers.
    let kf3 = keyframe_frame(s, g, 3, 2, vec![], UiSnapshot::none(0));
    cursor.apply(kf3).unwrap();
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));

    let d4 = delta_frame(s, g, 4, 3, 3, Delta::empty());
    cursor.apply(d4.clone()).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 4)));
    let stable_digest = cursor.digest().unwrap();

    // Same schema/session/generation/seq but different payload digest.
    let conflicting = delta_frame(
        s,
        g,
        4,
        3,
        3,
        Delta {
            cosmetic_events: vec![d2s_client_api::PresentationEvent::Sound {
                sound: d2s_client_api::SoundId(1),
                variant: 0,
                position: None,
            }],
            ..Delta::empty()
        },
    );
    let err = cursor.apply(conflicting).unwrap_err();
    match err {
        CursorError::ConflictingReplay {
            snapshot,
            expected,
            actual,
        } => {
            assert_eq!(snapshot, snap(s, g, 4));
            assert_eq!(expected, stable_digest);
            assert_ne!(actual, stable_digest);
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 4)));
    assert_eq!(cursor.digest(), Some(stable_digest));

    let kf5 = keyframe_frame(s, g, 5, 4, vec![], UiSnapshot::none(0));
    let kf5_digest = kf5.digest();
    cursor.apply(kf5).unwrap();
    assert!(!cursor.needs_keyframe());

    // Non-adjacent/gapped delta: header shape is valid, but the base is not the
    // accepted snapshot.
    let gap = delta_frame(s, g, 7, 6, 5, Delta::empty());
    let err = cursor.apply(gap).unwrap_err();
    assert_eq!(
        err,
        CursorError::Protocol(d2s_client_api::ProtocolError::BaseNotAccepted {
            base: snap(s, g, 6),
            accepted: snap(s, g, 5)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 5)));
    assert_eq!(cursor.digest(), Some(kf5_digest));

    // It recovers with a later self-contained keyframe.
    let kf8 = keyframe_frame(s, g, 8, 6, vec![], UiSnapshot::none(0));
    cursor.apply(kf8).unwrap();
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 8)));
}

#[test]
fn idempotent_keyframe_replay_and_keyframe_latch_clearing() {
    let s = session(5);
    let g = generation(1);
    let kf1 = keyframe_frame(s, g, 1, 0, vec![entity(0, g, 0)], UiSnapshot::none(0));
    let mut cursor = FrameCursor::new();
    cursor.apply(kf1.clone()).unwrap();
    let receipt = cursor.apply(kf1.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::IdempotentReplay);
    assert_eq!(receipt.snapshot(), snap(s, g, 1));
    assert!(!cursor.needs_keyframe());

    // Latch via an invalid candidate; accepted frame stays the keyframe.
    let bad = delta_frame(
        s,
        g,
        2,
        1,
        1,
        Delta {
            updates: vec![EntityUpdate::new(
                d2s_client_api::PresentationEntityId::new(44, g),
            )],
            ..Delta::empty()
        },
    );
    assert!(cursor.apply(bad).is_err());
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    // Replaying the exact accepted keyframe is idempotent and clears the latch.
    let receipt = cursor.apply(kf1.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::IdempotentReplay);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    // Normal delta progression resumes.
    let d2 = delta_frame(s, g, 2, 1, 1, Delta::empty());
    assert_eq!(
        cursor.apply(d2).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));
}

#[test]
fn session_and_generation_resets_require_keyframe_and_reset_identity() {
    let s1 = session(3);
    let g1 = generation(1);
    let mut cursor = FrameCursor::new();
    cursor
        .apply(keyframe_frame(
            s1,
            g1,
            1,
            0,
            vec![entity(0, g1, 1)],
            UiSnapshot::new(4, UiScreen::Pause),
        ))
        .unwrap();
    cursor
        .apply(delta_frame(s1, g1, 2, 1, 1, Delta::empty()))
        .unwrap();

    // Delta with a new session is rejected; only keyframe resets sessions.
    let err = cursor
        .apply(delta_frame(session(4), g1, 3, 2, 2, Delta::empty()))
        .unwrap_err();
    // A delta cannot switch sessions; only a keyframe can.
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(session(4), g1, 3),
            accepted: snap(s1, g1, 2)
        }
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s1, g1, 2)));

    // New session keyframe resets state and identity, even with seq 1.
    let kf_new_session = keyframe_frame(
        session(4),
        g1,
        1,
        0,
        vec![entity(0, g1, 9)],
        UiSnapshot::none(0),
    );
    let receipt = cursor.apply(kf_new_session).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(session(4), g1, 1)));
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.entity_count(), 1);

    // New generation keyframe resets; tables/used slots reset with it.
    let g2 = generation(2);
    let kf_new_gen = keyframe_frame(
        session(4),
        g2,
        1,
        0,
        vec![entity(0, g2, 11)],
        UiSnapshot::none(0),
    );
    cursor.apply(kf_new_gen).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(session(4), g2, 1)));
    assert_eq!(
        cursor
            .entity(d2s_client_api::PresentationEntityId::new(0, g2))
            .unwrap()
            .position
            .x
            .raw(),
        11
    );

    // A delta from the old generation cannot apply.
    let old_gen_delta = delta_frame(session(4), g1, 2, 1, 1, Delta::empty());
    let err = cursor.apply(old_gen_delta).unwrap_err();
    assert_eq!(
        err,
        CursorError::StaleGeneration {
            snapshot: snap(session(4), g1, 2),
            accepted: snap(session(4), g2, 1)
        }
    );
    assert!(cursor.needs_keyframe());

    // Stale-generation keyframe is also rejected.
    let stale_gen_keyframe = keyframe_frame(session(4), g1, 5, 0, vec![], UiSnapshot::none(0));
    let err = cursor.apply(stale_gen_keyframe).unwrap_err();
    assert_eq!(
        err,
        CursorError::StaleGeneration {
            snapshot: snap(session(4), g1, 5),
            accepted: snap(session(4), g2, 1)
        }
    );
    assert!(cursor.needs_keyframe());

    // Current-generation keyframe recovers.
    let kf_recover = keyframe_frame(session(4), g2, 2, 1, vec![], UiSnapshot::none(0));
    cursor.apply(kf_recover).unwrap();
    assert!(!cursor.needs_keyframe());
}

#[test]
fn animation_sequence_change_and_ui_revisions_are_visible_to_consumers() {
    let s = session(21);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let mut first = entity(0, g, 0);
    first.animation = AnimState::new(AnimSemantic::Idle, 0, 5, 0, Some(10));
    cursor
        .apply(
            publisher
                .publish_keyframe(
                    Tick(0),
                    Keyframe {
                        entities: vec![first.clone()],
                        ui: UiSnapshot::new(
                            10,
                            UiScreen::Hud(d2s_client_api::HudUi {
                                life: 100,
                                max_life: 100,
                                mana: 50,
                                max_mana: 50,
                                level: 1,
                                experience: 0,
                                experience_to_next: 10,
                                gold: 0,
                                kills: 0,
                                elapsed_ticks: 0,
                            }),
                        ),
                    },
                )
                .unwrap(),
        )
        .unwrap();

    let mut next = first;
    next.animation = AnimState::new(AnimSemantic::Move, 1, 6, 0, Some(8));
    let mut update = EntityUpdate::new(next.id);
    update.animation = Some(next.animation);
    let frame = publisher
        .publish_delta(
            Tick(1),
            Delta {
                updates: vec![update],
                ..Delta::empty()
            },
        )
        .unwrap();
    cursor.apply(frame).unwrap();
    let stored = cursor
        .entity(d2s_client_api::PresentationEntityId::new(0, g))
        .unwrap();
    assert_eq!(stored.animation.sequence, 6);
    assert_eq!(stored.animation.semantic, AnimSemantic::Move);

    // UI delta with UiScreen::None explicitly clears UI, distinct from
    // delta.ui == None which preserved it above.
    let clear = publisher
        .publish_delta(
            Tick(2),
            Delta {
                ui: Some(UiSnapshot::none(11)),
                ..Delta::empty()
            },
        )
        .unwrap();
    cursor.apply(clear).unwrap();
    assert_eq!(cursor.ui().unwrap().screen, UiScreen::None);
    assert_eq!(cursor.ui().unwrap().revision, 11);
    let unchanged = publisher.publish_delta(Tick(3), Delta::empty()).unwrap();
    cursor.apply(unchanged).unwrap();
    assert_eq!(cursor.ui().unwrap().screen, UiScreen::None);
    assert_eq!(cursor.ui().unwrap().revision, 11);
}

#[test]
fn generation_reset_restarts_sequence_and_routine_cadence_anchor() {
    let s = session(15);
    let g1 = generation(1);
    let mut publisher = FramePublisher::new(s, g1);
    let mut cursor = FrameCursor::new();
    let kf1 = publisher
        .publish_keyframe(
            Tick(500),
            Keyframe {
                entities: vec![entity(0, g1, 0)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    assert_eq!(kf1.snapshot(), snap(s, g1, 1));
    cursor.apply(kf1).unwrap();

    // First routine checkpoint is 300 ticks after generation start (tick 500).
    for tick in 501..=800u64 {
        let frame = publisher.publish_delta(Tick(tick), Delta::empty()).unwrap();
        if tick == 800 {
            assert!(frame.is_keyframe());
        } else if tick == 799 {
            assert!(!frame.is_keyframe());
        }
        cursor.apply(frame).unwrap();
    }
    assert_eq!(publisher.latest().unwrap().snapshot().seq, 301);
    assert_eq!(publisher.latest().unwrap().header().tick, Tick(800));

    // Authoritative generation reset clears history and restarts seq at 1.
    let g2 = generation(2);
    publisher.reset_generation(g2).unwrap();
    assert!(publisher.requires_keyframe());
    assert_eq!(publisher.history_len(), 0);
    assert!(publisher.latest().is_none());
    assert!(publisher.latest_keyframe().is_none());
    assert_eq!(
        publisher
            .publish_delta(Tick(801), Delta::empty())
            .unwrap_err(),
        PublishError::KeyframeRequired
    );

    // Keyframe at tick 800 in new generation: seq 1, fresh generation ids.
    let kf2 = publisher
        .publish_keyframe(
            Tick(800),
            Keyframe {
                entities: vec![entity(0, g2, 0)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    assert_eq!(kf2.snapshot(), snap(s, g2, 1));
    let receipt = cursor.apply(kf2).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s, g2, 1)));
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.entities().next().unwrap().id.generation, g2);
}

#[test]
fn renderer_local_invalidation_requires_keyframe_without_changing_identity() {
    let s = session(16);
    let g = generation(2);
    let kf1 = keyframe_frame(s, g, 1, 0, vec![entity(0, g, 0)], UiSnapshot::none(0));
    let d2 = delta_frame(s, g, 2, 1, 1, Delta::empty());
    let mut cursor = FrameCursor::new();
    cursor.apply(kf1.clone()).unwrap();
    cursor.apply(d2.clone()).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));

    cursor.invalidate_local();
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.entity_count(), 0);
    assert_eq!(cursor.ui(), None);
    // A delta cannot reinitialize local caches.
    assert_eq!(cursor.apply(d2).unwrap_err(), CursorError::NeedsKeyframe);
    assert!(cursor.needs_keyframe());
    // Current-generation keyframe initializes again; no generation was minted
    // by the renderer-local reset.
    let kf3 = keyframe_frame(s, g, 3, 2, vec![entity(0, g, 7)], UiSnapshot::none(0));
    let receipt = cursor.apply(kf3).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));
    assert_eq!(cursor.entities().next().unwrap().id.generation, g);
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 7);
}
