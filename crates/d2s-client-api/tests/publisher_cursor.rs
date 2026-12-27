mod common;

use std::sync::Arc;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, ApplyOutcome, ClientAnimation, CursorError, Delta, EntityUpdate,
    FrameBody, FrameCursor, FramePublisher, Keyframe, MAX_RETAINED_FRAMES, Position,
    PresentationEvent, PublishError, SoundId, Tick, UiScreen, UiSnapshot, VisualId,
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
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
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
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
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
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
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
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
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
            Keyframe::new(
                vec![entity(0, g, 5), entity(1, g, 3)],
                UiSnapshot::new(1, UiScreen::Pause),
            ),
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
    assert_eq!(cursor.active_session(), Some(s1));
    cursor
        .apply(delta_frame(s1, g1, 2, 1, 1, Delta::empty()))
        .unwrap();

    // A frame from another session is rejected even if it is a keyframe; only
    // host reset_session can switch sessions.
    let err = cursor
        .apply(delta_frame(session(4), g1, 3, 2, 2, Delta::empty()))
        .unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(session(4), g1, 3),
            active_session: s1
        }
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s1, g1, 2)));
    assert_eq!(cursor.active_session(), Some(s1));

    let kf_new_session = keyframe_frame(
        session(4),
        g1,
        1,
        0,
        vec![entity(0, g1, 9)],
        UiSnapshot::none(0),
    );
    let err = cursor.apply(kf_new_session.clone()).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(session(4), g1, 1),
            active_session: s1
        }
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s1, g1, 2)));
    assert_eq!(cursor.entity_count(), 1);

    // Host explicitly resets to the opaque new session (no > ordering needed).
    cursor.reset_session(session(4));
    assert_eq!(cursor.active_session(), Some(session(4)));
    assert_eq!(cursor.snapshot(), None);
    assert!(cursor.needs_keyframe());
    let receipt = cursor.apply(kf_new_session).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(session(4), g1, 1)));
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.entity_count(), 1);

    // New authoritative generation keyframe resets presentation state.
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
            accepted_generation: g2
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
            accepted_generation: g2
        }
    );
    assert!(cursor.needs_keyframe());

    // Current-generation keyframe recovers.
    let kf_recover = keyframe_frame(session(4), g2, 2, 1, vec![], UiSnapshot::none(0));
    cursor.apply(kf_recover).unwrap();
    assert!(!cursor.needs_keyframe());
}

#[test]
fn host_session_fence_blocks_old_and_foreign_sessions_and_allows_explicit_reentry() {
    let s10 = session(10);
    let s20 = session(20);
    let s30 = session(30);
    let g = generation(1);
    let k10 = keyframe_frame(s10, g, 1, 0, vec![entity(0, g, 1)], UiSnapshot::none(0));
    let k20 = keyframe_frame(s20, g, 1, 0, vec![entity(0, g, 2)], UiSnapshot::none(0));

    // Explicit host bind chooses session 10; first frame from another session
    // is rejected and does not bind or mutate.
    let mut cursor = FrameCursor::new();
    cursor.bind_session(s10).unwrap();
    assert_eq!(cursor.active_session(), Some(s10));
    let err = cursor.apply(k20.clone()).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s20, g, 1),
            active_session: s10
        }
    );
    assert_eq!(cursor.snapshot(), None);
    assert!(cursor.needs_keyframe());

    let receipt = cursor.apply(k10.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s10, g, 1)));
    // Re-binding same session is idempotent; binding another is rejected.
    cursor.bind_session(s10).unwrap();
    assert_eq!(
        cursor.bind_session(s20),
        Err(CursorError::SessionAlreadyBound {
            active: s10,
            requested: s20
        })
    );
    assert_eq!(cursor.active_session(), Some(s10));

    // Host chooses new game session 20 (opaque id 20 > 10 is not relied upon;
    // reset is explicit). Old session 10 keyframes/deltas are rejected with no
    // rollback, including during the reset window before session 20's keyframe.
    cursor.reset_session(s20);
    let stale10_k = keyframe_frame(s10, g, 9, 9, vec![entity(0, g, 99)], UiSnapshot::none(0));
    let err = cursor.apply(stale10_k.clone()).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s10, g, 9),
            active_session: s20
        }
    );
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.active_session(), Some(s20));
    assert!(cursor.needs_keyframe());

    // Session 20 keyframe initializes, then old session 10 is still rejected
    // without mutating the accepted session 20 state.
    let receipt = cursor.apply(k20.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    let accepted20 = cursor.snapshot().unwrap();
    let ptr20 = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let digest20 = cursor.digest().unwrap();
    let err = cursor.apply(stale10_k).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s10, g, 9),
            active_session: s20
        }
    );
    assert_eq!(cursor.snapshot(), Some(accepted20));
    assert_eq!(cursor.digest(), Some(digest20));
    assert_eq!(Arc::as_ptr(cursor.accepted_frame().unwrap()), ptr20);
    assert_eq!(cursor.active_session(), Some(s20));
    assert!(cursor.needs_keyframe());

    // A keyframe from the current session recovers, then a later/foreign
    // session 30 delta (and keyframe) is rejected without mutation.
    let k20_3 = keyframe_frame(s20, g, 3, 2, vec![entity(0, g, 2)], UiSnapshot::none(0));
    cursor.apply(k20_3).unwrap();
    let d20 = delta_frame(
        s20,
        g,
        4,
        3,
        3,
        Delta {
            updates: vec![EntityUpdate {
                position: Some(d2s_client_api::Position::from_raw(22, 0)),
                ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(0, g))
            }],
            ..Delta::empty()
        },
    );
    cursor.apply(d20).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s20, g, 4)));
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 22);
    let before_snapshot = cursor.snapshot().unwrap();
    let before_digest = cursor.digest().unwrap();
    let before_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_pos = cursor.entities().next().unwrap().position;

    let delta30 = delta_frame(s30, g, 5, 4, 4, Delta::empty());
    let err = cursor.apply(delta30).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s30, g, 5),
            active_session: s20
        }
    );
    assert_eq!(cursor.snapshot(), Some(before_snapshot));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert_eq!(Arc::as_ptr(cursor.accepted_frame().unwrap()), before_ptr);
    assert_eq!(cursor.entities().next().unwrap().position, before_pos);
    assert!(cursor.needs_keyframe());

    let k30 = keyframe_frame(s30, g, 6, 5, vec![entity(0, g, 30)], UiSnapshot::none(0));
    let err = cursor.apply(k30).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s30, g, 6),
            active_session: s20
        }
    );
    assert_eq!(cursor.snapshot(), Some(before_snapshot));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert!(cursor.needs_keyframe());

    // Explicit re-entry of a saved compatible session works after host reset,
    // even when its session id is numerically lower and saved snapshot seq is
    // not a fresh generation seq 1.
    cursor.reset_session(s10);
    assert_eq!(cursor.active_session(), Some(s10));
    let saved10 = keyframe_frame(
        s10,
        g,
        7,
        6,
        vec![entity(0, g, 10), entity(4, g, 40)],
        UiSnapshot::new(5, UiScreen::Pause),
    );
    let receipt = cursor.apply(saved10.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s10, g, 7)));
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.entity_count(), 2);
    let continued = delta_frame(
        s10,
        g,
        8,
        7,
        7,
        Delta {
            updates: vec![EntityUpdate {
                position: Some(d2s_client_api::Position::from_raw(77, 0)),
                ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(0, g))
            }],
            ..Delta::empty()
        },
    );
    assert_eq!(
        cursor.apply(continued).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.snapshot(), Some(snap(s10, g, 8)));
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 77);
}

#[test]
fn first_keyframe_binds_once_and_renderer_invalidation_keeps_session_and_generation_fence() {
    let s = session(10);
    let s2 = session(20);
    let g = generation(2);
    let mut cursor = FrameCursor::new();
    assert_eq!(cursor.active_session(), None);
    // First keyframe binds the unbound cursor once; it does not require an
    // explicit bind first.
    cursor
        .apply(keyframe_frame(
            s,
            g,
            1,
            0,
            vec![entity(0, g, 0)],
            UiSnapshot::none(0),
        ))
        .unwrap();
    assert_eq!(cursor.active_session(), Some(s));
    // Then the cursor is locked to that session.
    let err = cursor
        .apply(keyframe_frame(s2, g, 1, 0, vec![], UiSnapshot::none(0)))
        .unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s2, g, 1),
            active_session: s
        }
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    // Recovery within the active session.
    cursor
        .apply(keyframe_frame(
            s,
            g,
            2,
            1,
            vec![entity(0, g, 1)],
            UiSnapshot::none(0),
        ))
        .unwrap();
    cursor
        .apply(delta_frame(s, g, 3, 2, 2, Delta::empty()))
        .unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));

    // Renderer-local invalidation discards local caches but keeps the session
    // and the snapshot/generation fence.
    cursor.invalidate_local();
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 3)));
    assert_eq!(cursor.snapshot(), None);

    // Foreign session, older sequence, and older generation stay rejected.
    let err = cursor
        .apply(keyframe_frame(s2, g, 4, 3, vec![], UiSnapshot::none(0)))
        .unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s2, g, 4),
            active_session: s
        }
    );
    let older_seq = keyframe_frame(s, g, 2, 1, vec![], UiSnapshot::none(0));
    assert_eq!(
        cursor.apply(older_seq).unwrap_err(),
        CursorError::StaleFrame {
            snapshot: snap(s, g, 2),
            accepted: snap(s, g, 3)
        }
    );
    let older_gen = keyframe_frame(s, generation(1), 9, 9, vec![], UiSnapshot::none(0));
    assert_eq!(
        cursor.apply(older_gen).unwrap_err(),
        CursorError::StaleGeneration {
            snapshot: snap(s, generation(1), 9),
            accepted_generation: g
        }
    );
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 3)));
    assert_eq!(cursor.active_session(), Some(s));

    // The exact accepted same-generation keyframe replay reinitializes local
    // state without changing session/generation.
    let accepted_frame_delta = delta_frame(s, g, 3, 2, 2, Delta::empty());
    let equal_delta = cursor.apply(accepted_frame_delta).unwrap_err();
    assert_eq!(equal_delta, CursorError::NeedsKeyframe);
    let kf_rejoin = keyframe_frame(s, g, 4, 3, vec![entity(0, g, 4)], UiSnapshot::none(0));
    let receipt = cursor.apply(kf_rejoin).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 4)));
    assert_eq!(cursor.entities().next().unwrap().id.generation, g);
}

#[test]
fn animation_sequence_change_and_ui_revisions_are_visible_to_consumers() {
    let s = session(21);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let mut first = entity(0, g, 0);
    first.animation = ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 5, 0, Some(10)));
    cursor
        .apply(
            publisher
                .publish_keyframe(
                    Tick(0),
                    Keyframe::new(
                        vec![first.clone()],
                        UiSnapshot::new(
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
                    ),
                )
                .unwrap(),
        )
        .unwrap();

    let mut next = first;
    next.animation = ClientAnimation::known(AnimState::new(AnimSemantic::Move, 1, 6, 0, Some(8)));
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
    let ClientAnimation::Known(stored_animation) = stored.animation else {
        panic!("expected known animation");
    };
    assert_eq!(stored_animation.sequence, 6);
    assert_eq!(stored_animation.semantic, AnimSemantic::Move);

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
            Keyframe::new(vec![entity(0, g1, 0)], UiSnapshot::none(0)),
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
            Keyframe::new(vec![entity(0, g2, 0)], UiSnapshot::none(0)),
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

fn two_events() -> Vec<PresentationEvent> {
    vec![
        PresentationEvent::Sound {
            sound: SoundId(5),
            variant: 1,
            position: None,
        },
        PresentationEvent::Effect {
            visual: VisualId(9),
            variant: 2,
            position: Position::from_raw(3, 4),
        },
    ]
}

#[test]
fn capacity_one_promoted_keyframe_preserves_two_events_exactly_once() {
    let s = session(30);
    let g = generation(1);
    let mut publisher = FramePublisher::with_capacity(s, g, 1).unwrap();
    let mut cursor = FrameCursor::new();
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
        )
        .unwrap();
    cursor.apply(initial).unwrap();

    let events = two_events();
    let delta = Delta {
        updates: vec![EntityUpdate {
            position: Some(Position::from_raw(7, 0)),
            ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(0, g))
        }],
        cosmetic_events: events.clone(),
        ..Delta::empty()
    };
    // Capacity 1 means the next publication would evict the only retained
    // keyframe, so the publisher immediately promotes the delta.
    let frame = publisher.publish_delta(Tick(1), delta).unwrap();
    assert_eq!(frame.snapshot(), snap(s, g, 2));
    assert!(frame.is_keyframe());
    assert_eq!(frame.header().base, None);
    let FrameBody::Keyframe(keyframe) = frame.body() else {
        panic!("capacity promotion must be a keyframe");
    };
    assert_eq!(keyframe.cosmetic_events, events);
    assert_eq!(frame.cosmetic_events(), events.as_slice());
    assert_eq!(keyframe.entities[0].position.x.raw(), 7);

    // Digest covers the keyframe delivery field: same state with different
    // events must not share a payload digest.
    let same_state_other_events = keyframe_frame_with_events(
        s,
        g,
        2,
        1,
        keyframe.entities.clone(),
        keyframe.ui.clone(),
        vec![PresentationEvent::Sound {
            sound: SoundId(99),
            variant: 0,
            position: None,
        }],
    );
    assert_ne!(frame.digest(), same_state_other_events.digest());

    // Exactly-once delivery: first admission delivers both events.
    let receipt = cursor.apply(frame.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(receipt.cosmetic_events(), events.as_slice());
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 7);

    // True idempotent replay delivers no events again; the immutable payload
    // still contains them for inspection.
    let replay = cursor.apply(frame.clone()).unwrap();
    assert_eq!(replay.outcome, ApplyOutcome::IdempotentReplay);
    assert!(replay.cosmetic_events().is_empty());
    assert_eq!(replay.frame.cosmetic_events(), events.as_slice());

    assert_eq!(publisher.history_len(), 1);
    assert_eq!(
        publisher.latest_keyframe().unwrap().snapshot(),
        snap(s, g, 2)
    );
    assert_eq!(publisher.latest().unwrap().snapshot(), snap(s, g, 2));
}

#[test]
fn cadence_tick_300_promoted_keyframe_preserves_two_events_exactly_once() {
    let s = session(31);
    let g = generation(2);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
        )
        .unwrap();
    cursor.apply(initial).unwrap();

    for tick in 1..=299u64 {
        let frame = publisher.publish_delta(Tick(tick), Delta::empty()).unwrap();
        // Capacity 256 promotes a keyframe at tick 256; all others before the
        // routine cadence are deltas.
        assert_eq!(frame.is_keyframe(), tick == 256, "tick {tick}");
        cursor.apply(frame).unwrap();
    }

    let events = two_events();
    let delta = Delta {
        updates: vec![EntityUpdate {
            position: Some(Position::from_raw(9, 0)),
            ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(0, g))
        }],
        cosmetic_events: events.clone(),
        ..Delta::empty()
    };
    let frame = publisher.publish_delta(Tick(300), delta).unwrap();
    assert_eq!(frame.snapshot(), snap(s, g, 301));
    assert!(frame.is_keyframe());
    let FrameBody::Keyframe(keyframe) = frame.body() else {
        panic!("routine cadence must promote to a keyframe at tick 300");
    };
    assert_eq!(keyframe.cosmetic_events, events);
    assert_eq!(frame.cosmetic_events(), events.as_slice());
    assert_eq!(keyframe.entities[0].position.x.raw(), 9);

    let receipt = cursor.apply(frame.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(receipt.cosmetic_events(), events.as_slice());
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 9);

    let replay = cursor.apply(frame).unwrap();
    assert_eq!(replay.outcome, ApplyOutcome::IdempotentReplay);
    assert!(replay.cosmetic_events().is_empty());
}

#[test]
fn latest_keyframe_scope_and_fresh_recovery_keyframe_without_busy_loop() {
    let s = session(32);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    assert_eq!(
        publisher.fresh_recovery_keyframe(Tick(0)).unwrap_err(),
        PublishError::KeyframeRequired
    );
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![entity(0, g, 0)], UiSnapshot::none(0)),
        )
        .unwrap();
    let mut cursor = FrameCursor::new();
    cursor.apply(initial).unwrap();

    // Needs-recovery source: a cursor whose accepted frame is exactly the
    // retained keyframe can clear a latch by replaying that keyframe.
    let mut bad_payload = Delta::empty();
    bad_payload.updates.push(EntityUpdate {
        position: Some(Position::from_raw(1, 1)),
        ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(44, g))
    });
    let bad_delta = delta_frame(s, g, 2, 1, 1, bad_payload);
    let bad_latched = cursor.apply(bad_delta).unwrap_err();
    assert_eq!(
        bad_latched,
        CursorError::Protocol(d2s_client_api::ProtocolError::UnknownEntity {
            id: d2s_client_api::PresentationEntityId::new(44, g)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));
    let retained_k = publisher.latest_keyframe().unwrap();
    let receipt = cursor.apply(retained_k).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::IdempotentReplay);
    assert!(!cursor.needs_keyframe());

    // Advance to delta seq2, then latch via an out-of-order candidate.
    let delta2 = publisher
        .publish_delta(
            Tick(1),
            Delta {
                updates: vec![EntityUpdate {
                    position: Some(Position::from_raw(5, 0)),
                    ..EntityUpdate::new(d2s_client_api::PresentationEntityId::new(0, g))
                }],
                ..Delta::empty()
            },
        )
        .unwrap();
    assert_eq!(delta2.snapshot(), snap(s, g, 2));
    cursor.apply(delta2).unwrap();
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 5);

    let out_of_sequence = delta_frame(s, g, 4, 3, 2, Delta::empty());
    assert_eq!(
        cursor.apply(out_of_sequence).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::BaseNotAccepted {
            base: snap(s, g, 3),
            accepted: snap(s, g, 2)
        })
    );
    assert!(cursor.needs_keyframe());
    let before = snap(s, g, 2);
    let before_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_digest = cursor.digest().unwrap();

    // The retained latest keyframe is older than the accepted delta; applying
    // it is safe StaleFrame with no rollback, not a recovery.
    let old_keyframe = publisher.latest_keyframe().unwrap();
    assert_eq!(old_keyframe.snapshot(), snap(s, g, 1));
    let err = cursor.apply(old_keyframe).unwrap_err();
    assert_eq!(
        err,
        CursorError::StaleFrame {
            snapshot: snap(s, g, 1),
            accepted: before
        }
    );
    assert_eq!(cursor.snapshot(), Some(before));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert_eq!(Arc::as_ptr(cursor.accepted_frame().unwrap()), before_ptr);
    assert!(cursor.needs_keyframe());

    // Guaranteed forward recovery: publish a fresh complete keyframe at the
    // next sequence in the same session/generation, without generation bump
    // or renderer control of the session.
    let fresh = publisher.fresh_recovery_keyframe(Tick(2)).unwrap();
    assert_eq!(fresh.snapshot(), snap(s, g, 3));
    assert!(fresh.is_keyframe());
    assert_eq!(fresh.header().base, None);
    assert!(fresh.cosmetic_events().is_empty());
    let receipt = cursor.apply(fresh.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));
    // Fresh recovery carries the complete current state, not the stale state.
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 5);
    assert!(receipt.cosmetic_events().is_empty());
    assert_eq!(cursor.active_session(), Some(s));

    // Tick regression does not advance sequence or publish a recovery frame.
    let err = publisher.fresh_recovery_keyframe(Tick(1)).unwrap_err();
    assert!(matches!(
        err,
        PublishError::Protocol(d2s_client_api::ProtocolError::TickRegression {
            previous: 2,
            incoming: 1
        })
    ));
    assert_eq!(publisher.latest().unwrap().snapshot(), snap(s, g, 3));

    // Ordinary capacity/frame EOF does not form a busy error loop: replaying
    // the already accepted latest frame reports IdempotentReplay and leaves the
    // cursor unlatched, so the host can stop waiting for new frames.
    let eof = publisher.latest().unwrap();
    assert_eq!(cursor.snapshot(), Some(eof.snapshot()));
    for _ in 0..3 {
        let receipt = cursor.apply(eof.clone()).unwrap();
        assert_eq!(receipt.outcome, ApplyOutcome::IdempotentReplay);
        assert!(receipt.cosmetic_events().is_empty());
        assert!(!cursor.needs_keyframe());
    }

    // A fresh cursor rejoins from the retained latest keyframe and reaches EOF
    // without latching; subsequent latest replay is idempotent.
    let mut fresh_cursor = FrameCursor::new();
    fresh_cursor
        .apply(publisher.latest_keyframe().unwrap())
        .unwrap();
    assert_eq!(fresh_cursor.snapshot(), Some(snap(s, g, 3)));
    assert_eq!(
        fresh_cursor.apply(eof.clone()).unwrap().outcome,
        ApplyOutcome::IdempotentReplay
    );
    assert!(!fresh_cursor.needs_keyframe());

    // Next normal delta advances; applying the stale EOF frame once is safe
    // StaleFrame only if it is behind the accepted state.
    let delta4 = publisher.publish_delta(Tick(3), Delta::empty()).unwrap();
    cursor.apply(delta4).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 4)));
    assert!(cursor.apply(eof).is_err());
    assert!(cursor.needs_keyframe());
}

#[test]
fn local_reset_survives_generation_and_session_attacks_and_tombstones() {
    let s1 = session(80);
    let s2 = session(81);
    let g1 = generation(1);
    let g0 = generation(0);
    let mut cursor = FrameCursor::new();
    let kf_g1 = keyframe_frame(s1, g1, 1, 5, vec![entity(0, g1, 1)], UiSnapshot::none(0));
    cursor.apply(kf_g1).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s1, g1, 1)));
    let digest_before = cursor.digest().unwrap();

    // Local visual reset keeps the generation fence: old G0 keyframe cannot
    // restore through the no-identity path.
    cursor.invalidate_local();
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.active_session(), Some(s1));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s1, g1, 1)));
    assert_eq!(cursor.snapshot(), None);
    let old_g0 = keyframe_frame(s1, g0, 9, 9, vec![entity(0, g0, 99)], UiSnapshot::none(0));
    assert_eq!(
        cursor.apply(old_g0).unwrap_err(),
        CursorError::StaleGeneration {
            snapshot: snap(s1, g0, 9),
            accepted_generation: g1
        }
    );
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.fence_snapshot(), Some(snap(s1, g1, 1)));
    assert!(cursor.needs_keyframe());

    // A stale same-generation sequence also cannot restore after local reset.
    let stale_seq = keyframe_frame(s1, g1, 1, 5, vec![entity(0, g1, 8)], UiSnapshot::none(0));
    assert!(matches!(
        cursor.apply(stale_seq).unwrap_err(),
        CursorError::ConflictingReplay { .. } | CursorError::StaleFrame { .. }
    ));
    assert_eq!(cursor.snapshot(), None);

    // Recover in G1, retire slot 0 and spawn fresh slot 1, then invalidate
    // local again; a rejoin keyframe may not resurrect the retired slot.
    let recovery = keyframe_frame(s1, g1, 2, 5, vec![entity(0, g1, 0)], UiSnapshot::none(0));
    cursor.apply(recovery).unwrap();
    let mut delta = Delta::empty();
    delta.retired = vec![d2s_client_api::PresentationEntityId::new(0, g1)];
    delta.spawns = vec![entity(1, g1, 4)];
    let frame = publisher_delta_frame(s1, g1, 3, 2, 6, delta);
    cursor.apply(frame).unwrap();
    assert_eq!(cursor.entity_count(), 1);
    assert!(
        cursor
            .entity(d2s_client_api::PresentationEntityId::new(0, g1))
            .is_none()
    );
    cursor.invalidate_local();
    let resurrect = keyframe_frame(
        s1,
        g1,
        4,
        7,
        vec![entity(0, g1, 0), entity(1, g1, 4)],
        UiSnapshot::none(0),
    );
    assert_eq!(
        cursor.apply(resurrect).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::RetiredSlotResurrected { slot: 0 })
    );
    assert_eq!(cursor.snapshot(), None);
    let valid_rejoin = keyframe_frame(
        s1,
        g1,
        4,
        7,
        vec![entity(1, g1, 4), entity(2, g1, 5)],
        UiSnapshot::none(0),
    );
    let receipt = cursor.apply(valid_rejoin).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.entity_count(), 2);
    assert_eq!(cursor.digest(), Some(receipt.digest()));
    assert_ne!(receipt.digest(), digest_before);

    // Session S1 -> host explicitly switches to S2, then local reset: an old
    // S1 keyframe cannot restore through the no-identity path.
    cursor.reset_session(s2);
    assert_eq!(cursor.active_session(), Some(s2));
    let kf_s2 = keyframe_frame(s2, g1, 1, 5, vec![entity(0, g1, 2)], UiSnapshot::none(0));
    cursor.apply(kf_s2).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s2, g1, 1)));
    cursor.invalidate_local();
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.active_session(), Some(s2));
    let old_s1 = keyframe_frame(s1, g1, 5, 10, vec![entity(0, g1, 77)], UiSnapshot::none(0));
    assert_eq!(
        cursor.apply(old_s1).unwrap_err(),
        CursorError::WrongSession {
            snapshot: snap(s1, g1, 5),
            active_session: s2
        }
    );
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.active_session(), Some(s2));
    // S2 rejoin works and keeps the session fence.
    let rejoin_s2 = keyframe_frame(s2, g1, 2, 6, vec![entity(0, g1, 3)], UiSnapshot::none(0));
    cursor.apply(rejoin_s2).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s2, g1, 2)));
    assert_eq!(cursor.active_session(), Some(s2));
}

fn publisher_delta_frame(
    s: d2s_client_api::SessionId,
    g: d2s_client_api::GenerationId,
    seq: u64,
    base_seq: u64,
    tick: u64,
    delta: Delta,
) -> Arc<d2s_client_api::PublishedFrame> {
    delta_frame(s, g, seq, base_seq, tick, delta)
}

#[test]
fn cross_generation_tick_and_ui_revision_may_not_regress() {
    let s = session(82);
    let g1 = generation(1);
    let g2 = generation(2);
    let mut publisher = FramePublisher::new(s, g1);
    let mut cursor = FrameCursor::new();
    let first = publisher
        .publish_keyframe(
            Tick(50),
            Keyframe::new(vec![entity(0, g1, 0)], UiSnapshot::new(10, UiScreen::Pause)),
        )
        .unwrap();
    cursor.apply(first).unwrap();
    publisher.reset_generation(g2).unwrap();

    // Generation reset restarts sequence at 1, but tick and UI revision are
    // stream metadata that may not rewind to 0.
    let regressed_tick = publisher
        .publish_keyframe(
            Tick(49),
            Keyframe::new(vec![], UiSnapshot::new(10, UiScreen::Pause)),
        )
        .unwrap_err();
    assert!(matches!(
        regressed_tick,
        PublishError::Protocol(d2s_client_api::ProtocolError::TickRegression {
            previous: 50,
            incoming: 49
        })
    ));
    let regressed_ui = publisher
        .publish_keyframe(
            Tick(50),
            Keyframe::new(vec![], UiSnapshot::new(9, UiScreen::Death)),
        )
        .unwrap_err();
    assert_eq!(
        regressed_ui,
        PublishError::Protocol(d2s_client_api::ProtocolError::UiRevisionRegressed {
            previous: 10,
            incoming: 9
        })
    );
    let same_rev_new_screen = publisher
        .publish_keyframe(
            Tick(50),
            Keyframe::new(vec![], UiSnapshot::new(10, UiScreen::Death)),
        )
        .unwrap_err();
    assert_eq!(
        same_rev_new_screen,
        PublishError::Protocol(d2s_client_api::ProtocolError::UiRevisionNotIncreased {
            previous: 10,
            incoming: 10
        })
    );
    let rev_without_screen_change = publisher
        .publish_keyframe(
            Tick(50),
            Keyframe::new(vec![], UiSnapshot::new(11, UiScreen::Pause)),
        )
        .unwrap_err();
    assert_eq!(
        rev_without_screen_change,
        PublishError::Protocol(
            d2s_client_api::ProtocolError::UiRevisionWithoutScreenChange {
                previous: 10,
                incoming: 11
            }
        )
    );
    assert!(publisher.history_len() == 0);
    assert!(publisher.requires_keyframe());

    // Valid G2 keyframe: tick >=50, changed screen and revision >10, seq 1.
    let gen2_frame = publisher
        .publish_keyframe(
            Tick(50),
            Keyframe::new(vec![entity(0, g2, 4)], UiSnapshot::new(11, UiScreen::Death)),
        )
        .unwrap();
    assert_eq!(gen2_frame.snapshot(), snap(s, g2, 1));
    assert!(gen2_frame.is_keyframe());

    // Cursor also enforces cross-generation tick/UI monotonicity when it has
    // prior state, and does not roll back on rejection.
    let mut cursor2 = FrameCursor::new();
    let c1 = keyframe_frame(
        s,
        g1,
        1,
        50,
        vec![entity(0, g1, 0)],
        UiSnapshot::new(10, UiScreen::Pause),
    );
    cursor2.apply(c1).unwrap();
    let bad_tick = keyframe_frame(
        s,
        g2,
        1,
        49,
        vec![entity(0, g2, 4)],
        UiSnapshot::new(11, UiScreen::Death),
    );
    assert_eq!(
        cursor2.apply(bad_tick).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::TickRegression {
            previous: 50,
            incoming: 49
        })
    );
    assert_eq!(cursor2.snapshot(), Some(snap(s, g1, 1)));
    assert_eq!(cursor2.fence_snapshot(), Some(snap(s, g1, 1)));

    let good_g2 = keyframe_frame(
        s,
        g2,
        1,
        50,
        vec![entity(0, g2, 4)],
        UiSnapshot::new(11, UiScreen::Death),
    );
    let receipt = cursor2.apply(good_g2).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor2.snapshot(), Some(snap(s, g2, 1)));
    assert_eq!(cursor2.ui().unwrap().revision, 11);
}

#[test]
fn entity_lookup_requires_matching_presentation_generation() {
    let s = session(83);
    let g2 = generation(2);
    let kf = keyframe_frame(s, g2, 1, 0, vec![entity(0, g2, 5)], UiSnapshot::none(0));
    let mut cursor = FrameCursor::new();
    cursor.apply(kf).unwrap();
    let good = d2s_client_api::PresentationEntityId::new(0, g2);
    assert_eq!(cursor.entity(good).unwrap().position.x.raw(), 5);
    // Same slot with a different generation is not the same presentation
    // entity and must not return the G2 entity.
    assert!(
        cursor
            .entity(d2s_client_api::PresentationEntityId::new(0, generation(99)))
            .is_none()
    );
    assert!(
        cursor
            .entity(d2s_client_api::PresentationEntityId::new(0, generation(1)))
            .is_none()
    );
    assert!(
        cursor
            .entity(d2s_client_api::PresentationEntityId::new(1, g2))
            .is_none()
    );
}

#[test]
fn local_reset_keyframe_replay_is_idempotent_and_redelivers_no_events() {
    let s = session(90);
    let g = generation(1);
    let events = two_events();
    let kf = keyframe_frame_with_events(
        s,
        g,
        1,
        0,
        vec![entity(0, g, 3)],
        UiSnapshot::new(2, UiScreen::Pause),
        events.clone(),
    );
    let mut cursor = FrameCursor::new();
    let first = cursor.apply(kf.clone()).unwrap();
    assert_eq!(first.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(first.cosmetic_events(), events.as_slice());
    let digest = cursor.digest().unwrap();
    let ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());

    // Renderer-local invalidate drops visible caches but retains validation
    // baseline; replaying the exact accepted keyframe restores state without
    // delivering its cosmetic events a second time.
    cursor.invalidate_local();
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    let replay = cursor.apply(kf).unwrap();
    assert_eq!(replay.outcome, ApplyOutcome::IdempotentReplay);
    assert!(replay.cosmetic_events().is_empty());
    assert_eq!(replay.frame.cosmetic_events(), events.as_slice());
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));
    assert_eq!(cursor.digest(), Some(digest));
    assert_eq!(cursor.entity_count(), 1);
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 3);
    assert_eq!(cursor.ui().unwrap().revision, 2);
    let _ = ptr;

    // Normal deltas continue after the idempotent restore.
    cursor.reset_session(s);
    let kf2 = keyframe_frame(s, g, 1, 0, vec![entity(0, g, 3)], UiSnapshot::none(0));
    cursor.apply(kf2).unwrap();
    let delta = delta_frame(s, g, 2, 1, 1, Delta::empty());
    assert_eq!(
        cursor.apply(delta).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));
}
