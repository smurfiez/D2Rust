mod common;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, ApplyOutcome, ClientAnimation, CursorError, Delta, EntityUpdate,
    Facing, FrameBody, FrameCursor, FramePublisher, Keyframe, Position, PresentationEntityId,
    PresentationEvent, ProjectedEntity, ProjectionAdapter, ProjectionCheckpoint, ProjectionError,
    ProjectionPublishError, ReadOnlyProjectionView, ResumeBoundary, SoundId, Tick, UiScreen,
    UiSnapshot, VisualId,
};

#[derive(Clone, Default)]
struct ReadOnlyTestView {
    entities: Vec<(u64, ProjectedEntity)>,
    ui: Option<UiSnapshot>,
    events: Vec<PresentationEvent>,
}

impl ReadOnlyProjectionView for ReadOnlyTestView {
    type Key = u64;

    fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
        for (key, entity) in &self.entities {
            visit(*key, *entity);
        }
    }

    fn ui_snapshot(&self) -> UiSnapshot {
        self.ui.clone().unwrap_or_else(|| UiSnapshot::none(0))
    }

    fn visit_cosmetic_events(&self, visit: &mut dyn FnMut(PresentationEvent)) {
        for event in &self.events {
            visit(event.clone());
        }
    }
}

fn projected(x: i32) -> ProjectedEntity {
    ProjectedEntity {
        visual: VisualId(4),
        variant: 1,
        position: Position::from_raw(x, 0),
        facing: Facing::EAST,
        animation: ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(30))),
    }
}

fn keyframe_of(frame: &std::sync::Arc<d2s_client_api::PublishedFrame>) -> &Keyframe {
    let FrameBody::Keyframe(keyframe) = frame.body() else {
        panic!("expected keyframe");
    };
    keyframe
}

fn delta_of(frame: &std::sync::Arc<d2s_client_api::PublishedFrame>) -> &Delta {
    let FrameBody::Delta(delta) = frame.body() else {
        panic!("expected delta");
    };
    delta
}

#[test]
fn read_only_projection_pipeline_reconciles_keyframe_deltas_and_empty_frames() {
    let s = session(31);
    let g = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();

    let mut view = ReadOnlyTestView {
        entities: vec![(10, projected(1)), (20, projected(2))],
        ui: Some(UiSnapshot::new(1, UiScreen::MainMenu)),
        events: Vec::new(),
    };
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &view)
        .unwrap();
    let initial_keyframe = keyframe_of(&frame);
    assert_eq!(initial_keyframe.entities.len(), 2);
    assert_eq!(initial_keyframe.ui, UiSnapshot::new(1, UiScreen::MainMenu));
    assert_eq!(frame.snapshot(), snap(s, g, 1));
    let receipt = cursor.apply(frame).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.entity_count(), 2);

    // Reconcile read-only view again with movement, spawn, retire, and UI change.
    view.entities = vec![(10, projected(7)), (30, projected(3))];
    view.ui = Some(UiSnapshot::none(2));
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    let delta = delta_of(&frame);
    assert_eq!(delta.spawns.len(), 1, "key 30 is a fresh spawn");
    assert_eq!(delta.updates.len(), 1, "key 10 moved");
    assert_eq!(delta.retired.len(), 1, "key 20 retired");
    assert_eq!(delta.updates[0].position, Some(Position::from_raw(7, 0)));
    assert_eq!(delta.ui, Some(UiSnapshot::none(2)));
    assert_eq!(frame.snapshot(), snap(s, g, 2));
    assert_eq!(
        cursor.apply(frame).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.entity_count(), 2);
    assert_eq!(cursor.ui().unwrap().screen, UiScreen::None);
    assert_eq!(cursor.ui().unwrap().revision, 2);

    // No changes at all still publishes an empty delta with a new sequence.
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(2), &view)
        .unwrap();
    assert!(delta_of(&frame).is_empty());
    assert_eq!(frame.snapshot(), snap(s, g, 3));
    assert!(!frame.is_keyframe());
    cursor.apply(frame).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));
}

#[test]
fn projection_generation_and_session_resets_flow_through_publisher_and_cursor() {
    let s = session(41);
    let g1 = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g1);
    let mut publisher = FramePublisher::new(s, g1);
    let mut cursor = FrameCursor::new();
    let view = ReadOnlyTestView {
        entities: vec![(1, projected(0))],
        ui: None,
        events: Vec::new(),
    };

    let first = adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &view)
        .unwrap();
    cursor.apply(first.clone()).unwrap();
    let old_id = cursor.entities().next().unwrap().id;
    assert_eq!(old_id.generation, g1);

    // Advance past cadence so routine keyframe occurs at tick 300.
    let mut saw_tick_300_keyframe = false;
    for tick in 1..=300u64 {
        let frame = adapter
            .reconcile_and_publish(&mut publisher, Tick(tick), &view)
            .unwrap();
        if tick == 300 {
            assert!(frame.is_keyframe());
            saw_tick_300_keyframe = true;
        }
        cursor.apply(frame).unwrap();
    }
    assert!(saw_tick_300_keyframe);
    assert!(!cursor.needs_keyframe());

    // Authoritative generation transition: reset both adapter and publisher.
    let g2 = generation(2);
    assert_eq!(
        adapter.reset_generation(g1),
        Err(ProjectionError::GenerationNotIncreasing {
            current: g1,
            requested: g1
        })
    );
    adapter.reset_generation(g2).unwrap();
    publisher.reset_generation(g2).unwrap();
    assert!(publisher.requires_keyframe());
    // Tick and UI revision cannot rewind to 0 in a new generation of the same
    // session even though snapshot sequence restarts at 1.
    let regressed_tick = adapter
        .reconcile_and_publish(&mut publisher, Tick(10), &view)
        .unwrap_err();
    assert!(matches!(
        regressed_tick,
        ProjectionPublishError::Publish(d2s_client_api::PublishError::Protocol(
            d2s_client_api::ProtocolError::TickRegression { .. }
        ))
    ));
    // The failed generation keyframe did not commit adapter baseline; a valid
    // tick succeeds and still gets sequence 1 in the new generation.
    let reset_frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(301), &view)
        .unwrap();
    assert_eq!(reset_frame.snapshot(), snap(s, g2, 1));
    let new_kf = keyframe_of(&reset_frame);
    assert_eq!(new_kf.entities[0].id.generation, g2);
    assert_eq!(
        new_kf.entities[0].id.slot, 0,
        "new generation restarts slots"
    );
    let receipt = cursor.apply(reset_frame).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s, g2, 1)));
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.entity_count(), 1);
    let new_id = cursor.entities().next().unwrap().id;
    assert_eq!(new_id.generation, g2);
    assert_ne!(new_id, old_id, "generation distinguishes recycled slot 0");

    // New generation sequence starts at 1 and deltas advance from 2.
    let mut view2 = view.clone();
    view2.entities = vec![(1, projected(5))];
    let delta_frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(302), &view2)
        .unwrap();
    assert_eq!(delta_frame.snapshot(), snap(s, g2, 2));
    assert_eq!(
        cursor.apply(delta_frame).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 5);

    // A new session's keyframe requires an explicit host reset_session first;
    // before that it is rejected with no mutation.
    let s2 = session(42);
    let g0 = generation(0);
    let mut adapter2 = ProjectionAdapter::<u64>::new(g0);
    let mut publisher2 = FramePublisher::new(s2, g0);
    let second_session_frame = adapter2
        .reconcile_and_publish(&mut publisher2, Tick(0), &view2)
        .unwrap();
    assert_eq!(second_session_frame.snapshot(), snap(s2, g0, 1));
    let err = cursor.apply(second_session_frame.clone()).unwrap_err();
    assert_eq!(
        err,
        CursorError::WrongSession {
            snapshot: snap(s2, g0, 1),
            active_session: s
        }
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g2, 2)));
    cursor.reset_session(s2);
    let receipt = cursor.apply(second_session_frame).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s2, g0, 1)));
    assert_eq!(cursor.entities().next().unwrap().id.generation, g0);
    assert!(!cursor.needs_keyframe());
}

#[test]
fn projection_adapter_rejects_duplicate_keys_and_bad_ui_without_mutating() {
    let g = generation(3);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(session(50), g);
    let mut view = ReadOnlyTestView {
        entities: vec![(1, projected(0))],
        ui: Some(UiSnapshot::new(10, UiScreen::Pause)),
        events: Vec::new(),
    };
    adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &view)
        .unwrap();

    // Duplicate source key is rejected; adapter state remains at previous UI.
    let bad_duplicate = ReadOnlyTestView {
        entities: vec![(2, projected(0)), (2, projected(1))],
        ui: Some(UiSnapshot::new(11, UiScreen::Death)),
        events: Vec::new(),
    };
    assert_eq!(
        adapter
            .reconcile_and_publish(&mut publisher, Tick(1), &bad_duplicate)
            .unwrap_err(),
        ProjectionPublishError::Projection(ProjectionError::DuplicateSourceKey)
    );
    assert_eq!(publisher.latest().unwrap().snapshot().seq, 1);

    // Regressing UI revision is rejected without changing adapter state.
    view.ui = Some(UiSnapshot::new(9, UiScreen::Death));
    assert_eq!(
        adapter
            .reconcile_and_publish(&mut publisher, Tick(1), &view)
            .unwrap_err(),
        ProjectionPublishError::Projection(ProjectionError::UiRevisionRegressed {
            previous: 10,
            incoming: 9
        })
    );
    assert_eq!(publisher.latest().unwrap().snapshot().seq, 1);

    // A valid change still produces a delta from the original previous state.
    view.ui = Some(UiSnapshot::new(11, UiScreen::Death));
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    let delta = delta_of(&frame);
    assert_eq!(delta.ui, Some(UiSnapshot::new(11, UiScreen::Death)));
    assert!(delta.updates.is_empty());
    assert!(delta.spawns.is_empty());
}

#[test]
fn projection_ui_unchanged_delta_is_none_not_empty_screen() {
    let g = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(session(51), g);
    let view = ReadOnlyTestView {
        entities: vec![],
        ui: Some(UiSnapshot::new(7, UiScreen::Pause)),
        events: Vec::new(),
    };
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &view)
        .unwrap();
    let kf = keyframe_of(&frame);
    assert_eq!(kf.ui, UiSnapshot::new(7, UiScreen::Pause));
    // Empty keyframe entities still carries complete UI.
    assert_eq!(kf.ui.screen, UiScreen::Pause);
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    let delta = delta_of(&frame);
    assert!(delta.is_empty());
    assert_eq!(delta.ui, None);
    // Delta with Some(UiSnapshot::none(8)) explicitly clears UI to the complete
    // empty screen, distinct from delta.ui == None (unchanged).
    let mut changed = view.clone();
    changed.ui = Some(UiSnapshot::none(8));
    let frame = adapter
        .reconcile_and_publish(&mut publisher, Tick(2), &changed)
        .unwrap();
    assert_eq!(delta_of(&frame).ui, Some(UiSnapshot::none(8)));
}

#[test]
fn failed_publication_keeps_movement_ui_and_events_staged_for_retry() {
    let s = session(60);
    let g = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let events = vec![
        PresentationEvent::Sound {
            sound: SoundId(7),
            variant: 0,
            position: None,
        },
        PresentationEvent::Effect {
            visual: VisualId(8),
            variant: 1,
            position: Position::from_raw(9, 9),
        },
    ];
    let mut view = ReadOnlyTestView {
        entities: vec![(1, projected(0))],
        ui: Some(UiSnapshot::new(1, UiScreen::Pause)),
        events: Vec::new(),
    };
    let initial = adapter
        .reconcile_and_publish(&mut publisher, Tick(10), &view)
        .unwrap();
    cursor.apply(initial).unwrap();
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 0);

    // Tick 9 is a publisher rejection; movement 0->9, UI 1->2 and events must
    // not commit to adapter or get dropped.
    view.entities = vec![(1, projected(9))];
    view.ui = Some(UiSnapshot::new(2, UiScreen::Death));
    view.events = events.clone();
    let err = adapter
        .reconcile_and_publish(&mut publisher, Tick(9), &view)
        .unwrap_err();
    assert!(matches!(
        err,
        ProjectionPublishError::Publish(d2s_client_api::PublishError::Protocol(
            d2s_client_api::ProtocolError::TickRegression { .. }
        ))
    ));
    assert_eq!(publisher.latest().unwrap().snapshot().seq, 1);
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 0);

    // Retry the same view (host did not drain events) at valid tick 11: same
    // movement/UI/events publish, consumer sees 9 and both events once.
    let retry = adapter
        .reconcile_and_publish(&mut publisher, Tick(11), &view)
        .unwrap();
    assert_eq!(retry.snapshot().seq, 2);
    let delta = delta_of(&retry);
    assert_eq!(delta.updates.len(), 1);
    assert_eq!(delta.updates[0].position, Some(Position::from_raw(9, 0)));
    assert_eq!(delta.ui, Some(UiSnapshot::new(2, UiScreen::Death)));
    assert_eq!(delta.cosmetic_events, events);
    let receipt = cursor.apply(retry.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
    assert_eq!(receipt.cosmetic_events(), events.as_slice());
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 9);
    assert_eq!(cursor.ui().unwrap().revision, 2);
    assert!(matches!(cursor.ui().unwrap().screen, UiScreen::Death));

    // A failed publication during automatic keyframe promotion also preserves
    // events and does not advance baseline.
    let mut failed_view = view.clone();
    failed_view.entities = vec![(1, projected(12))];
    failed_view.events = vec![PresentationEvent::ScreenShake {
        strength: 3,
        duration_ticks: 4,
    }];
    let err = adapter
        .reconcile_and_publish(&mut publisher, Tick(10), &failed_view)
        .unwrap_err();
    assert!(matches!(err, ProjectionPublishError::Publish(_)));
    assert_eq!(publisher.latest().unwrap().snapshot().seq, 2);
    let retry = adapter
        .reconcile_and_publish(&mut publisher, Tick(12), &failed_view)
        .unwrap();
    assert_eq!(
        delta_of(&retry).updates[0].position,
        Some(Position::from_raw(12, 0))
    );
    assert_eq!(delta_of(&retry).cosmetic_events, failed_view.events);
}

#[test]
fn resync_and_publish_forces_recovery_keyframe_without_generation_bump() {
    let s = session(61);
    let g = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let mut view = ReadOnlyTestView {
        entities: vec![(1, projected(0)), (2, projected(5))],
        ui: None,
        events: Vec::new(),
    };
    let first = adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &view)
        .unwrap();
    cursor.apply(first).unwrap();
    let id1 = cursor.entities().next().unwrap().id;

    // Move and retire key2; accept delta seq2.
    view.entities = vec![(1, projected(6))];
    let second = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    cursor.apply(second).unwrap();
    assert_eq!(cursor.entity_count(), 1);
    view.entities = vec![(1, projected(6)), (2, projected(5))];
    let third = adapter
        .reconcile_and_publish(&mut publisher, Tick(2), &view)
        .unwrap();
    cursor.apply(third).unwrap();
    // Cursor accepted seq3; an out-of-order seq4 delta latches it.
    let out_of_sequence = delta_frame(s, g, 5, 4, 3, Delta::empty());
    assert!(cursor.apply(out_of_sequence).is_err());
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));

    // Full resync at next sequence 4 as a keyframe, same session/generation,
    // stable live mappings, no retired slot reuse.
    let resync = adapter
        .resync_and_publish(&mut publisher, Tick(3), &view)
        .unwrap();
    assert_eq!(resync.snapshot(), snap(s, g, 4));
    assert!(resync.is_keyframe());
    let kf = keyframe_of(&resync);
    assert_eq!(kf.entities.len(), 2);
    assert_eq!(kf.entities[0].id.generation, g);
    assert_eq!(kf.entities[1].id.generation, g);
    assert_eq!(kf.entities[0].id.slot, 0);
    assert_eq!(kf.entities[1].id.slot, 2, "retired slot 1 is not reused");
    let receipt = cursor.apply(resync).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 4)));
    assert_eq!(cursor.entity(id1).unwrap().position.x.raw(), 6);
    // Generation did not change.
    assert_eq!(publisher.generation(), g);
    assert_eq!(cursor.active_session(), Some(s));

    // Normal deltas continue after resync.
    view.entities = vec![(1, projected(8)), (2, projected(5))];
    let next = adapter
        .reconcile_and_publish(&mut publisher, Tick(4), &view)
        .unwrap();
    assert_eq!(next.snapshot(), snap(s, g, 5));
    assert!(!next.is_keyframe());
}

#[test]
fn resumed_publisher_and_adapter_preserve_sequence_tombstones_ui_and_tick() {
    let s = session(70);
    let g = generation(3);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let mut view = ReadOnlyTestView {
        entities: vec![(1, projected(0)), (2, projected(5))],
        ui: Some(UiSnapshot::new(4, UiScreen::Pause)),
        events: Vec::new(),
    };
    let initial = adapter
        .reconcile_and_publish(&mut publisher, Tick(10), &view)
        .unwrap();
    assert_eq!(initial.snapshot(), snap(s, g, 1));
    // Retire slot1 (key2), spawn slot2 (key3): used ledger now {0,1,2}.
    view.entities = vec![(1, projected(0)), (3, projected(7))];
    let delta = adapter
        .reconcile_and_publish(&mut publisher, Tick(11), &view)
        .unwrap();
    assert_eq!(delta.snapshot(), snap(s, g, 2));
    assert_eq!(publisher.history_len(), 2);

    // Save presentation checkpoints with the authoritative save.
    let publisher_cp = publisher.checkpoint().unwrap();
    let adapter_cp = adapter.checkpoint();
    assert_eq!(publisher_cp.snapshot, snap(s, g, 2));
    assert_eq!(publisher_cp.next_sequence(), Some(3));
    let saved_boundary = publisher_cp.resume_boundary().unwrap();
    assert_eq!(saved_boundary.snapshot, snap(s, g, 2));
    assert_eq!(saved_boundary.entities.len(), 2);
    assert_eq!(saved_boundary.used_slots, vec![0, 1, 2]);
    assert_eq!(saved_boundary.max_used_slot, Some(2));
    assert_eq!(publisher_cp.used_slots, vec![0, 1, 2]);
    assert_eq!(publisher_cp.ui, UiSnapshot::new(4, UiScreen::Pause));
    let combined =
        d2s_client_api::PresentationResumeCheckpoint::new(publisher_cp.clone(), adapter_cp.clone())
            .unwrap();

    // Abandon presentation state; simulate a fresh host/client after load
    // preserving the saved SessionId + GenerationId.
    drop(adapter);
    drop(publisher);
    assert_eq!(
        FramePublisher::restore(publisher_cp.clone(), 8)
            .unwrap()
            .history_len(),
        0
    );

    let (mut restored_publisher, mut restored_adapter) = combined.clone().restore(8).unwrap();
    assert!(restored_publisher.requires_keyframe());
    assert_eq!(restored_publisher.next_sequence().unwrap(), 3);
    assert_eq!(restored_publisher.current_snapshot(), None);
    // Pre-load delta cannot be published before a resumed keyframe.
    assert_eq!(
        restored_publisher
            .publish_delta(Tick(12), Delta::empty())
            .unwrap_err(),
        d2s_client_api::PublishError::KeyframeRequired
    );

    // Resume a fresh cursor at the saved max boundary.
    let mut cursor = FrameCursor::new();
    cursor.resume_session(saved_boundary).unwrap();
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 2)));
    assert!(cursor.needs_keyframe());
    // Stale pre-save frames/deltas are rejected with no mutation.
    let pre_save_delta = delta_frame(s, g, 2, 1, 11, Delta::empty());
    assert_eq!(
        cursor.apply(pre_save_delta).unwrap_err(),
        CursorError::StaleFrame {
            snapshot: snap(s, g, 2),
            accepted: snap(s, g, 2)
        }
    );
    let even_older = keyframe_frame(s, g, 1, 10, vec![entity(0, g, 0)], UiSnapshot::none(0));
    assert!(cursor.apply(even_older).is_err());
    // A pre-load delta occupying the next post-save sequence (3, base 2) is
    // still rejected while a fresh keyframe is required; it cannot initialize
    // the resumed cursor or pre-empt the real resumed keyframe.
    let pre_next_delta = delta_frame(s, g, 3, 2, 12, Delta::empty());
    assert_eq!(
        cursor.apply(pre_next_delta).unwrap_err(),
        CursorError::NeedsKeyframe
    );
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 2)));
    // A restored publisher refuses tick/UI regression against saved metadata.
    let mut probe_publisher = FramePublisher::restore(publisher_cp.clone(), 8).unwrap();
    assert!(matches!(
        probe_publisher
            .publish_keyframe(
                Tick(10),
                Keyframe::new(vec![], UiSnapshot::new(4, UiScreen::Pause))
            )
            .unwrap_err(),
        d2s_client_api::PublishError::Protocol(
            d2s_client_api::ProtocolError::TickRegression { .. }
        )
    ));
    assert!(matches!(
        probe_publisher
            .publish_keyframe(
                Tick(11),
                Keyframe::new(vec![], UiSnapshot::new(3, UiScreen::Death))
            )
            .unwrap_err(),
        d2s_client_api::PublishError::Protocol(
            d2s_client_api::ProtocolError::UiRevisionRegressed { .. }
        )
    ));
    assert_eq!(probe_publisher.latest().map(|f| f.snapshot()), None);

    // Post-load view: key1 moved 0->9, key3 retained, new key4 spawn must use
    // slot 3 (next_slot 3), never tombstoned slots 1/2. UI unchanged matches
    // saved revision. Events are explicit.
    view.entities = vec![(1, projected(9)), (3, projected(7)), (4, projected(11))];
    view.events = vec![PresentationEvent::Sound {
        sound: SoundId(3),
        variant: 2,
        position: None,
    }];
    // First restored publication is automatically a complete keyframe at seq
    // saved+1 (3), not seq 1 collision; tick >= saved tick, UI >= saved UI.
    let resumed = restored_adapter
        .reconcile_and_publish(&mut restored_publisher, Tick(12), &view)
        .unwrap();
    assert_eq!(resumed.snapshot(), snap(s, g, 3));
    assert!(resumed.is_keyframe());
    assert_eq!(resumed.header().tick, Tick(12));
    let kf = keyframe_of(&resumed);
    assert_eq!(kf.ui.revision, 4);
    assert_eq!(kf.cosmetic_events, view.events);
    assert_eq!(kf.entities.len(), 3);
    // Stable live ids for key1 (slot0) and key3 (slot2, sorted first), then
    // fresh key4 slot3; tombstoned slot1 is never reused.
    assert_eq!(kf.entities[0].id.slot, 0);
    assert_eq!(kf.entities[0].position.x.raw(), 9);
    assert_eq!(kf.entities[1].id.slot, 2);
    assert_eq!(kf.entities[1].position.x.raw(), 7);
    assert_eq!(kf.entities[2].id.slot, 3);
    assert_eq!(kf.entities[2].position.x.raw(), 11);

    // Resume cursor accepts the fresh keyframe, proves next sequence linked,
    // and is no longer needs_keyframe.
    let receipt = cursor.apply(resumed.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(receipt.cosmetic_events(), view.events.as_slice());
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));
    assert_eq!(cursor.entity_count(), 3);
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 9);

    // Stale pre-load delta seq2 and a conflicting seq3 payload are rejected
    // without mutating the resumed accepted state.
    let mut stale_payload = Delta::empty();
    stale_payload.updates.push(EntityUpdate {
        position: Some(Position::from_raw(1, 1)),
        ..EntityUpdate::new(PresentationEntityId::new(0, g))
    });
    let stale_pre_load = delta_frame(s, g, 2, 1, 11, stale_payload);
    let before_digest = cursor.digest().unwrap();
    let before_ptr = std::sync::Arc::as_ptr(cursor.accepted_frame().unwrap());
    assert_eq!(
        cursor.apply(stale_pre_load).unwrap_err(),
        CursorError::StaleFrame {
            snapshot: snap(s, g, 2),
            accepted: snap(s, g, 3)
        }
    );
    // Stale pre-load delta occupying the next sequence (3, base 2) also
    // conflicts with the resumed keyframe identity and does not mutate state.
    let stale_next_seq = delta_frame(s, g, 3, 2, 11, Delta::empty());
    assert!(matches!(
        cursor.apply(stale_next_seq).unwrap_err(),
        CursorError::ConflictingReplay { .. }
    ));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert_eq!(
        std::sync::Arc::as_ptr(cursor.accepted_frame().unwrap()),
        before_ptr
    );
    let conflicting_seq3 = keyframe_frame_with_events(
        s,
        g,
        3,
        12,
        keyframe_of(&resumed).entities.clone(),
        keyframe_of(&resumed).ui.clone(),
        vec![PresentationEvent::Sound {
            sound: SoundId(99),
            variant: 0,
            position: None,
        }],
    );
    assert!(matches!(
        cursor.apply(conflicting_seq3).unwrap_err(),
        CursorError::ConflictingReplay { .. }
    ));
    assert_eq!(cursor.digest(), Some(before_digest));
    assert!(cursor.needs_keyframe());

    // Replay of the exact accepted keyframe recovers the latch and delivers no
    // cosmetic events again.
    let replay = cursor.apply(resumed.clone()).unwrap();
    assert_eq!(replay.outcome, ApplyOutcome::IdempotentReplay);
    assert!(replay.cosmetic_events().is_empty());
    assert!(!cursor.needs_keyframe());

    // Post-restore nextSeq is enumerable and deterministic: repeating restore
    // from the same checkpoint and view publishes the same seq 3/digest.
    let mut adapter_b = ProjectionAdapter::<u64>::restore(adapter_cp.clone()).unwrap();
    let mut publisher_b = FramePublisher::restore(publisher_cp.clone(), 8).unwrap();
    let resumed_b = adapter_b
        .reconcile_and_publish(&mut publisher_b, Tick(12), &view)
        .unwrap();
    assert_eq!(resumed_b.snapshot(), snap(s, g, 3));
    assert_eq!(resumed_b.digest(), resumed.digest());

    // Normal post-restore delta continues at seq 4.
    view.entities = vec![(1, projected(10)), (3, projected(7)), (4, projected(11))];
    view.events = Vec::new();
    let post = restored_adapter
        .reconcile_and_publish(&mut restored_publisher, Tick(13), &view)
        .unwrap();
    assert_eq!(post.snapshot(), snap(s, g, 4));
    assert!(!post.is_keyframe());
    assert_eq!(
        delta_of(&post).updates[0].position,
        Some(Position::from_raw(10, 0))
    );

    // Generation reset after restore still restarts snapshot sequence at 1
    // while preserving tick/UI monotonicity.
    let g4 = generation(4);
    restored_adapter.reset_generation(g4).unwrap();
    restored_publisher.reset_generation(g4).unwrap();
    let next_gen = restored_adapter
        .reconcile_and_publish(&mut restored_publisher, Tick(13), &view)
        .unwrap();
    assert_eq!(next_gen.snapshot(), snap(s, g4, 1));
    assert!(next_gen.is_keyframe());
    assert_eq!(keyframe_of(&next_gen).ui.revision, 4);
}

#[test]
fn restore_rejects_inconsistent_checkpoints_explicitly() {
    let s = session(71);
    let g = generation(5);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let view = ReadOnlyTestView {
        entities: vec![(1, projected(0))],
        ui: None,
        events: Vec::new(),
    };
    let _ = adapter
        .reconcile_and_publish(&mut publisher, Tick(5), &view)
        .unwrap();
    let publisher_cp = publisher.checkpoint().unwrap();
    let adapter_cp = adapter.checkpoint();

    // Publisher checkpoints: missing tombstone slot, max mismatch, empty used
    // list with live entity, bad UI schema, bad cadence anchor.
    let mut missing_tombstone = publisher_cp.clone();
    missing_tombstone.used_slots = vec![];
    missing_tombstone.max_used_slot = None;
    assert!(matches!(
        FramePublisher::restore(missing_tombstone, 8).unwrap_err(),
        d2s_client_api::PublishError::InvalidCheckpoint { .. }
    ));
    let mut missing_live = publisher_cp.clone();
    missing_live.entities = vec![entity(4, g, 0)];
    assert!(matches!(
        FramePublisher::restore(missing_live, 8).unwrap_err(),
        d2s_client_api::PublishError::InvalidCheckpoint { .. }
    ));
    let mut max_mismatch = publisher_cp.clone();
    max_mismatch.max_used_slot = Some(9);
    assert!(matches!(
        FramePublisher::restore(max_mismatch, 8).unwrap_err(),
        d2s_client_api::PublishError::InvalidCheckpoint { .. }
    ));
    let mut bad_ui = publisher_cp.clone();
    bad_ui.ui.schema += 1;
    assert!(matches!(
        FramePublisher::restore(bad_ui, 8).unwrap_err(),
        d2s_client_api::PublishError::Protocol(
            d2s_client_api::ProtocolError::UnsupportedUiSchema { .. }
        )
    ));
    let mut bad_due = publisher_cp.clone();
    bad_due.routine_next_keyframe_tick = Some(Tick(5));
    assert!(matches!(
        FramePublisher::restore(bad_due, 8).unwrap_err(),
        d2s_client_api::PublishError::InvalidCheckpoint { .. }
    ));
    assert_eq!(publisher_cp.used_slots, vec![0]);
    assert_eq!(publisher_cp.max_used_slot, Some(0));

    // Adapter checkpoints: live/presentation disagreement, slot at high-water,
    // duplicate slot, bad UI schema.
    let mut disagreement = adapter_cp.clone();
    disagreement.live.clear();
    assert_eq!(
        ProjectionAdapter::<u64>::restore(disagreement).unwrap_err(),
        ProjectionError::InvalidCheckpoint {
            reason: "live mappings and presentation entities disagree"
        }
    );
    let mut slot_at_highwater = adapter_cp.clone();
    slot_at_highwater.next_slot = 0;
    assert!(matches!(
        ProjectionAdapter::<u64>::restore(slot_at_highwater).unwrap_err(),
        ProjectionError::InvalidCheckpoint { .. }
    ));
    let mut duplicate_slot = adapter_cp.clone();
    duplicate_slot
        .live
        .push((2, PresentationEntityId::new(0, g)));
    assert!(matches!(
        ProjectionAdapter::<u64>::restore(duplicate_slot).unwrap_err(),
        ProjectionError::InvalidCheckpoint { .. }
    ));
    let mut wrong_gen = adapter_cp.clone();
    wrong_gen.live[0].1 = PresentationEntityId::new(0, generation(6));
    assert!(matches!(
        ProjectionAdapter::<u64>::restore(wrong_gen).unwrap_err(),
        ProjectionError::InvalidCheckpoint { .. }
    ));
    let mut bad_ui = adapter_cp.clone();
    bad_ui.last_ui = Some(UiSnapshot {
        schema: 99,
        revision: 0,
        screen: UiScreen::None,
    });
    assert!(matches!(
        ProjectionAdapter::<u64>::restore(bad_ui).unwrap_err(),
        ProjectionError::UiSchema(_)
    ));
    // Restore boundary constructor rejects invalid UI schema, and a tampered
    // boundary passed to resume_session is rejected before mutation.
    let mut bad_ui = UiSnapshot::none(0);
    bad_ui.schema = 77;
    assert!(matches!(
        ResumeBoundary::new(snap(s, g, 1), Tick(1), bad_ui, vec![], vec![], None).unwrap_err(),
        d2s_client_api::PublishError::Protocol(
            d2s_client_api::ProtocolError::UnsupportedUiSchema { .. }
        )
    ));
    let mut cursor = FrameCursor::new();
    let mut bad_boundary = ResumeBoundary::new(
        snap(s, g, 1),
        Tick(1),
        UiSnapshot::none(0),
        vec![],
        vec![],
        None,
    )
    .unwrap();
    bad_boundary.ui.schema = 77;
    assert!(matches!(
        cursor.resume_session(bad_boundary).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::UnsupportedUiSchema { .. })
    ));
    assert_eq!(cursor.active_session(), None);
    // Combined checkpoint cross-validates publisher/projection agreement.
    let combined =
        d2s_client_api::PresentationResumeCheckpoint::new(publisher_cp.clone(), adapter_cp.clone())
            .unwrap();
    let mut mismatched_projection = adapter_cp.clone();
    mismatched_projection.next_slot += 1;
    assert_eq!(
        d2s_client_api::PresentationResumeCheckpoint::new(
            publisher_cp.clone(),
            mismatched_projection
        )
        .unwrap_err(),
        d2s_client_api::PresentationResumeError::Mismatch {
            reason: "projection slot high-water mark does not match publisher tombstone ledger"
        }
    );
    let mut mismatched_ui = adapter_cp.clone();
    mismatched_ui.last_ui = Some(UiSnapshot::new(99, UiScreen::Pause));
    assert!(matches!(
        d2s_client_api::PresentationResumeCheckpoint::new(publisher_cp.clone(), mismatched_ui)
            .unwrap_err(),
        d2s_client_api::PresentationResumeError::Mismatch { .. }
    ));
    let mut mismatched_entities = adapter_cp.clone();
    mismatched_entities.presentation[0].position = Position::from_raw(123, 0);
    assert!(matches!(
        d2s_client_api::PresentationResumeCheckpoint::new(
            publisher_cp.clone(),
            mismatched_entities
        )
        .unwrap_err(),
        d2s_client_api::PresentationResumeError::Mismatch { .. }
    ));
    let mut mismatched_generation = adapter_cp.clone();
    mismatched_generation.generation = generation(9);
    // Full projection validation rejects IDs whose generation no longer
    // matches the checkpoint generation before cross validation.
    assert!(matches!(
        d2s_client_api::PresentationResumeCheckpoint::new(
            publisher_cp.clone(),
            mismatched_generation
        )
        .unwrap_err(),
        d2s_client_api::PresentationResumeError::Projection(
            ProjectionError::InvalidCheckpoint { .. }
        )
    ));
    // Restored checkpoint itself is valid and usable.
    assert!(FramePublisher::restore(publisher_cp, 8).is_ok());
    assert!(ProjectionAdapter::<u64>::restore(adapter_cp).is_ok());
    assert!(combined.restore(8).is_ok());
    let _ = ProjectionCheckpoint::<u64> {
        generation: g,
        initialized: false,
        next_slot: 0,
        live: vec![],
        presentation: vec![],
        last_ui: None,
    };
}
