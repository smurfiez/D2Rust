mod common;

use std::sync::Arc;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, ApplyOutcome, ClientAnimation, CursorError, Facing, FrameCursor,
    FramePublisher, GenerationId, Keyframe, Position, PresentationEntityId,
    PresentationResumeCheckpoint, PresentationResumeError, ProjectedEntity, ProjectionAdapter,
    ProjectionCheckpoint, ProjectionError, PublishError, PublisherCheckpoint,
    ReadOnlyProjectionView, ResumeBoundary, SessionId, Tick, UiScreen, UiSnapshot, VisualId,
};

#[derive(Clone, Default)]
struct View {
    entities: Vec<(u64, ProjectedEntity)>,
    ui: Option<UiSnapshot>,
}

impl ReadOnlyProjectionView for View {
    type Key = u64;

    fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
        for (key, entity) in &self.entities {
            visit(*key, *entity);
        }
    }

    fn ui_snapshot(&self) -> UiSnapshot {
        self.ui.clone().unwrap_or_else(|| UiSnapshot::none(0))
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

fn keyframe_entities_sorted(
    mut entities: Vec<d2s_client_api::PresentationEntity>,
) -> Vec<d2s_client_api::PresentationEntity> {
    entities.sort_by_key(|entity| entity.id.slot);
    entities
}

fn simple_publisher_checkpoint(
    session_id: SessionId,
    generation_id: GenerationId,
) -> PublisherCheckpoint {
    let mut publisher = FramePublisher::new(session_id, generation_id);
    publisher
        .publish_keyframe(
            Tick(10),
            Keyframe::new(vec![entity(0, generation_id, 1)], UiSnapshot::none(0)),
        )
        .unwrap();
    publisher.checkpoint().unwrap()
}

fn simple_projection_checkpoint(
    generation_id: GenerationId,
    entity: d2s_client_api::PresentationEntity,
) -> ProjectionCheckpoint<u64> {
    let slot = entity.id.slot;
    let next_slot = u64::from(slot) + 1;
    ProjectionCheckpoint {
        generation: generation_id,
        initialized: true,
        next_slot,
        live: vec![(1, PresentationEntityId::new(slot, generation_id))],
        presentation: vec![entity],
        last_ui: Some(UiSnapshot::none(0)),
    }
}

#[test]
fn resume_cursor_rejects_tombstone_resurrection_and_non_monotonic_slots() {
    let s = session(100);
    let g = generation(2);
    // Real producer flow: initial keyframe slots 0,1; retire slot 1 (tombstone).
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let mut view = View {
        entities: vec![(1, projected(1)), (2, projected(2))],
        ui: Some(UiSnapshot::none(0)),
    };
    adapter
        .reconcile_and_publish(&mut publisher, Tick(10), &view)
        .unwrap();
    view.entities = vec![(1, projected(1))];
    let delta = adapter
        .reconcile_and_publish(&mut publisher, Tick(11), &view)
        .unwrap();
    assert_eq!(delta.snapshot().seq, 2);
    let cp = publisher.checkpoint().unwrap();
    assert_eq!(cp.used_slots, vec![0, 1]);
    assert_eq!(cp.max_used_slot, Some(1));
    assert_eq!(cp.entities.len(), 1);
    assert_eq!(cp.entities[0].id.slot, 0);

    let mut cursor = FrameCursor::new();
    cursor.resume_from_checkpoint(&cp).unwrap();
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 2)));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);

    // Resumed first keyframe at seq+1 resurrecting retired slot 1 is rejected
    // against the seeded tombstone ledger, not accepted as a fresh ledger.
    let resurrected = keyframe_frame(
        s,
        g,
        3,
        12,
        vec![entity(0, g, 1), entity(1, g, 9)],
        UiSnapshot::none(0),
    );
    assert_eq!(
        cursor.apply(resurrected).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::RetiredSlotResurrected { slot: 1 })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 2)));

    // A valid recovery keyframe keeping live slot 0 and allocating a fresh
    // slot above the high-water mark is accepted.
    let valid = keyframe_frame(
        s,
        g,
        3,
        12,
        vec![entity(0, g, 4), entity(2, g, 5)],
        UiSnapshot::none(0),
    );
    let receipt = cursor.apply(valid.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 3)));
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .position
            .x
            .raw(),
        4
    );
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(2, g))
            .unwrap()
            .position
            .x
            .raw(),
        5
    );
    // Published mapping table preserved retired slot 1 as tombstone.
    assert!(cursor.entity(PresentationEntityId::new(1, g)).is_none());

    // Explicit retired-slot-zero probe: used {0,5}, live slot5, slot0 is a
    // tombstone. Reusing slot0 on the resumed first keyframe is rejected.
    let zero_tombstone = ResumeBoundary::new(
        snap(s, g, 7),
        Tick(15),
        UiSnapshot::none(0),
        vec![entity(5, g, 1)],
        vec![0, 5],
        Some(5),
    )
    .unwrap();
    let mut zero_cursor = FrameCursor::new();
    zero_cursor.resume_session(zero_tombstone).unwrap();
    let reuse_zero = keyframe_frame(
        s,
        g,
        8,
        16,
        keyframe_entities_sorted(vec![entity(0, g, 2), entity(5, g, 1)]),
        UiSnapshot::none(0),
    );
    assert_eq!(
        zero_cursor.apply(reuse_zero).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::RetiredSlotResurrected { slot: 0 })
    );
    assert!(zero_cursor.needs_keyframe());
    assert_eq!(zero_cursor.snapshot(), None);

    // Source-produced slot gap: used slots {0,4}, max 4 (slots 1..3 never used).
    // Lower slot 2 is disallowed by non-monotonic allocation; it is not treated
    // as a fresh valid slot.
    let gap_boundary = ResumeBoundary::new(
        snap(s, g, 9),
        Tick(20),
        UiSnapshot::none(0),
        vec![entity(0, g, 1), entity(4, g, 2)],
        vec![0, 4],
        Some(4),
    )
    .unwrap();
    let mut gap_cursor = FrameCursor::new();
    gap_cursor.resume_session(gap_boundary).unwrap();
    let lower = keyframe_frame(
        s,
        g,
        10,
        21,
        keyframe_entities_sorted(vec![entity(0, g, 1), entity(2, g, 7), entity(4, g, 2)]),
        UiSnapshot::none(0),
    );
    assert_eq!(
        gap_cursor.apply(lower).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::NonMonotonicSlotAllocation {
            slot: 2,
            max_seen: 4
        })
    );
    assert!(gap_cursor.needs_keyframe());
    assert_eq!(gap_cursor.snapshot(), None);

    // Valid live IDs slot 0/4 plus fresh slot 5 (> max) recover.
    let valid_gap = keyframe_frame(
        s,
        g,
        10,
        21,
        keyframe_entities_sorted(vec![entity(0, g, 1), entity(4, g, 2), entity(5, g, 3)]),
        UiSnapshot::none(0),
    );
    assert_eq!(
        gap_cursor.apply(valid_gap).unwrap().outcome,
        ApplyOutcome::KeyframeApplied
    );
    assert_eq!(gap_cursor.snapshot(), Some(snap(s, g, 10)));
    assert_eq!(
        gap_cursor
            .entity(PresentationEntityId::new(4, g))
            .unwrap()
            .position
            .x
            .raw(),
        2
    );
    assert_eq!(
        gap_cursor
            .entity(PresentationEntityId::new(5, g))
            .unwrap()
            .position
            .x
            .raw(),
        3
    );
}

#[test]
fn resume_boundary_and_checkpoint_validation_rejects_before_cursor_mutation() {
    let s = session(110);
    let g = generation(3);

    // Constructor rejects zero snapshot sequence and malformed complete baseline.
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 0),
            Tick(1),
            UiSnapshot::none(0),
            vec![],
            vec![],
            None
        )
        .unwrap_err(),
        PublishError::InvalidCheckpoint { .. }
    ));
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(1),
            UiSnapshot::none(0),
            vec![entity(0, g, 1)],
            vec![1, 0],
            Some(1)
        )
        .unwrap_err(),
        PublishError::InvalidCheckpoint { .. }
    ));
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(1),
            UiSnapshot::none(0),
            vec![entity(0, g, 1)],
            vec![1],
            Some(0)
        )
        .unwrap_err(),
        PublishError::InvalidCheckpoint { .. }
    ));
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(1),
            UiSnapshot::none(0),
            vec![entity(1, g, 1), entity(0, g, 2)],
            vec![0, 1],
            Some(1)
        )
        .unwrap_err(),
        PublishError::Protocol(d2s_client_api::ProtocolError::UnorderedEntities { .. })
    ));
    let mut bad_anim = entity(0, g, 1);
    bad_anim.animation = invalid_known_animation();
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(1),
            UiSnapshot::none(0),
            vec![bad_anim],
            vec![0],
            Some(0)
        )
        .unwrap_err(),
        PublishError::Protocol(d2s_client_api::ProtocolError::InvalidAnimation { .. })
    ));
    let mut bad_ui = UiSnapshot::none(0);
    bad_ui.schema = 99;
    assert!(matches!(
        ResumeBoundary::new(snap(s, g, 1), Tick(1), bad_ui, vec![], vec![], None).unwrap_err(),
        PublishError::Protocol(d2s_client_api::ProtocolError::UnsupportedUiSchema { .. })
    ));
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(1),
            UiSnapshot::none(0),
            vec![entity(0, generation(4), 1)],
            vec![0],
            Some(0)
        )
        .unwrap_err(),
        PublishError::Protocol(d2s_client_api::ProtocolError::EntityGenerationMismatch { .. })
    ));
    assert!(matches!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(1),
            UiSnapshot::none(0),
            vec![entity(1, g, 1)],
            vec![0],
            Some(0)
        )
        .unwrap_err(),
        PublishError::InvalidCheckpoint { .. }
    ));
    // Legitimate empty initial baseline and source-produced non-contiguous slot
    // baseline are both accepted.
    assert!(
        ResumeBoundary::new(
            snap(s, g, 1),
            Tick(0),
            UiSnapshot::none(0),
            vec![],
            vec![],
            None
        )
        .is_ok()
    );
    assert!(
        ResumeBoundary::new(
            snap(s, g, 5),
            Tick(10),
            UiSnapshot::none(0),
            vec![entity(5, g, 1)],
            vec![5],
            Some(5)
        )
        .is_ok()
    );

    // Build an already-accepted cursor that must not be mutated by failed
    // resume validation.
    let old_s = session(111);
    let old_g = generation(1);
    let old_frame = keyframe_frame(
        old_s,
        old_g,
        1,
        0,
        vec![entity(0, old_g, 7)],
        UiSnapshot::none(0),
    );
    let mut cursor = FrameCursor::new();
    cursor.apply(old_frame).unwrap();
    let before_snapshot = cursor.snapshot();
    let before_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_entity = cursor
        .entity(PresentationEntityId::new(0, old_g))
        .unwrap()
        .clone();
    assert!(!cursor.needs_keyframe());

    let valid_cp = simple_publisher_checkpoint(s, g);
    assert_eq!(valid_cp.used_slots, vec![0]);
    let mut seq0_cp = valid_cp.clone();
    seq0_cp.snapshot.seq = 0;
    assert!(matches!(
        ResumeBoundary::from_checkpoint(&seq0_cp).unwrap_err(),
        PublishError::InvalidCheckpoint { .. }
    ));
    let mut bad_cases: Vec<PublisherCheckpoint> = Vec::new();
    let mut c = valid_cp.clone();
    c.snapshot.seq = 0;
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.snapshot.session = session(999);
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.snapshot.generation = generation(9);
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.routine_next_keyframe_tick = None;
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.routine_next_keyframe_tick = Some(Tick(311));
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.used_slots = vec![1, 0];
    c.max_used_slot = Some(1);
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.used_slots = vec![];
    c.max_used_slot = None;
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.ui.schema = 77;
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.entities[0].animation = invalid_known_animation();
    bad_cases.push(c);
    let mut c = valid_cp.clone();
    c.entities = vec![entity(1, g, 0), entity(0, g, 0)];
    c.used_slots = vec![0, 1];
    c.max_used_slot = Some(1);
    bad_cases.push(c);

    for bad in &bad_cases {
        assert!(bad.validate().is_err());
        let err = cursor.resume_from_checkpoint(bad).unwrap_err();
        assert!(matches!(
            err,
            CursorError::UnsupportedBoundary(_) | CursorError::Protocol(_)
        ));
        // No cursor mutation at all on failed validation/application.
        assert_eq!(cursor.active_session(), Some(old_s));
        assert_eq!(cursor.snapshot(), before_snapshot);
        assert_eq!(Arc::as_ptr(cursor.accepted_frame().unwrap()), before_ptr);
        assert_eq!(
            cursor.entity(PresentationEntityId::new(0, old_g)).unwrap(),
            &before_entity
        );
        assert!(!cursor.needs_keyframe());
        assert_eq!(cursor.fence_snapshot(), Some(snap(old_s, old_g, 1)));
    }

    // Tampering a constructed boundary after validation is also rejected before
    // mutation by resume_session.
    let mut tampered = ResumeBoundary::new(
        snap(s, g, 5),
        Tick(10),
        UiSnapshot::none(0),
        vec![],
        vec![],
        None,
    )
    .unwrap();
    tampered.snapshot.seq = 0;
    assert!(matches!(
        cursor.resume_session(tampered).unwrap_err(),
        CursorError::UnsupportedBoundary(PublishError::InvalidCheckpoint { .. })
    ));
    assert_eq!(cursor.active_session(), Some(old_s));
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert!(!cursor.needs_keyframe());

    // The same cursor can still be explicitly resumed with a valid complete
    // checkpoint; only then does host-driven state replacement happen.
    cursor.resume_from_checkpoint(&valid_cp).unwrap();
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 1)));
    assert_eq!(cursor.snapshot(), None);
    assert!(cursor.needs_keyframe());
    let valid_next = keyframe_frame(s, g, 2, 11, vec![entity(0, g, 3)], UiSnapshot::none(0));
    assert_eq!(
        cursor.apply(valid_next).unwrap().outcome,
        ApplyOutcome::KeyframeApplied
    );
}

#[test]
fn combined_resume_validates_complete_pair_before_resume_cursor_mutation() {
    let s = session(120);
    let g = generation(2);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let view = View {
        entities: vec![(1, projected(1))],
        ui: Some(UiSnapshot::new(1, UiScreen::Pause)),
    };
    adapter
        .reconcile_and_publish(&mut publisher, Tick(10), &view)
        .unwrap();
    let publisher_cp = publisher.checkpoint().unwrap();
    let projection_cp = adapter.checkpoint();
    let combined =
        PresentationResumeCheckpoint::new(publisher_cp.clone(), projection_cp.clone()).unwrap();
    combined.validate().unwrap();

    // Cursor with a different existing accepted state: failed resume_cursor
    // validation must not touch it.
    let old_s = session(121);
    let old_g = generation(1);
    let old_frame = keyframe_frame(
        old_s,
        old_g,
        1,
        0,
        vec![entity(0, old_g, 8)],
        UiSnapshot::none(0),
    );
    let mut cursor = FrameCursor::new();
    cursor.apply(old_frame).unwrap();
    let before_snapshot = cursor.snapshot();
    let before_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    assert!(!cursor.needs_keyframe());

    // Wrong snapshot/session and malformed fields in publisher checkpoint.
    let mut bad = combined.clone();
    bad.publisher.snapshot.session = session(999);
    let err = bad.resume_cursor(&mut cursor).unwrap_err();
    assert!(matches!(
        err,
        PresentationResumeError::Publisher(PublishError::InvalidCheckpoint { .. })
    ));
    for mutate in [
        |cp: &mut PublisherCheckpoint| cp.snapshot.seq = 0,
        |cp: &mut PublisherCheckpoint| cp.routine_next_keyframe_tick = None,
        |cp: &mut PublisherCheckpoint| cp.used_slots = vec![1, 0],
    ] {
        let mut bad = combined.clone();
        mutate(&mut bad.publisher);
        assert!(matches!(
            bad.resume_cursor(&mut cursor).unwrap_err(),
            PresentationResumeError::Publisher(_)
        ));
    }

    // Malformed projection checkpoint: missing mapping, duplicate live key,
    // wrong generation/UI must each be rejected by the shared validator.
    let mut missing_mapping = combined.clone();
    missing_mapping.projection.live.clear();
    assert_eq!(
        missing_mapping.resume_cursor(&mut cursor).unwrap_err(),
        PresentationResumeError::Projection(ProjectionError::InvalidCheckpoint {
            reason: "live mappings and presentation entities disagree"
        })
    );
    let mut duplicate_key = combined.clone();
    let duplicate_id = duplicate_key.projection.live[0].1;
    duplicate_key.projection.live.push((1, duplicate_id));
    assert_eq!(
        duplicate_key.resume_cursor(&mut cursor).unwrap_err(),
        PresentationResumeError::Projection(ProjectionError::InvalidCheckpoint {
            reason: "duplicate live authoritative key"
        })
    );
    let mut bad_ui = combined.clone();
    bad_ui.projection.last_ui = Some(UiSnapshot::new(5, UiScreen::Pause));
    // UI differs from publisher, but projection UI schema itself is valid; the
    // cross validator must reject the mismatch.
    assert_eq!(
        bad_ui.resume_cursor(&mut cursor).unwrap_err(),
        PresentationResumeError::Mismatch {
            reason: "projection UI does not match publisher UI"
        }
    );
    let mut bad_generation = combined.clone();
    bad_generation.projection.generation = generation(9);
    assert!(matches!(
        bad_generation.resume_cursor(&mut cursor).unwrap_err(),
        PresentationResumeError::Projection(ProjectionError::InvalidCheckpoint { .. })
    ));

    // Every failed attempt left the original accepted cursor untouched.
    assert_eq!(cursor.active_session(), Some(old_s));
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert_eq!(Arc::as_ptr(cursor.accepted_frame().unwrap()), before_ptr);
    assert_eq!(cursor.fence_snapshot(), Some(snap(old_s, old_g, 1)));
    assert!(!cursor.needs_keyframe());

    // Constructor validation shares the same validators and propagates errors.
    let mut bad_pub = publisher_cp.clone();
    bad_pub.snapshot.seq = 0;
    assert!(matches!(
        PresentationResumeCheckpoint::new(bad_pub, projection_cp.clone()).unwrap_err(),
        PresentationResumeError::Publisher(PublishError::InvalidCheckpoint { .. })
    ));
    let mut bad_projection = projection_cp.clone();
    bad_projection.live.clear();
    assert!(matches!(
        PresentationResumeCheckpoint::new(publisher_cp.clone(), bad_projection).unwrap_err(),
        PresentationResumeError::Projection(ProjectionError::InvalidCheckpoint { .. })
    ));
    // Uninitialized projection is explicitly refused for a published publisher.
    assert!(matches!(
        PresentationResumeCheckpoint::new(
            publisher_cp.clone(),
            ProjectionCheckpoint::<u64> {
                generation: g,
                initialized: false,
                next_slot: 0,
                live: vec![],
                presentation: vec![],
                last_ui: None,
            }
        )
        .unwrap_err(),
        PresentationResumeError::Mismatch { .. }
    ));
    // Consistent projection checkpoint with a different generation: both
    // checkpoints validate individually, then cross validation rejects.
    let other_g = generation(9);
    let other_projection = ProjectionCheckpoint {
        generation: other_g,
        initialized: true,
        next_slot: 1,
        live: vec![(1, PresentationEntityId::new(0, other_g))],
        presentation: vec![entity(0, other_g, 1)],
        last_ui: Some(UiSnapshot::new(1, UiScreen::Pause)),
    };
    other_projection.validate().unwrap();
    assert_eq!(
        PresentationResumeCheckpoint::new(publisher_cp.clone(), other_projection).unwrap_err(),
        PresentationResumeError::Mismatch {
            reason: "generation differs between publisher and projection checkpoints"
        }
    );

    // Valid combined resume succeeds explicitly and seeds the complete baseline.
    combined.resume_cursor(&mut cursor).unwrap();
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 1)));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    // Invalid slot reuse through resumed cursor is still rejected (slot0 is
    // live not tombstone; valid end state may retain it). Use a valid keyframe.
    let next = keyframe_frame(
        s,
        g,
        2,
        11,
        vec![entity(0, g, 9)],
        UiSnapshot::new(1, UiScreen::Pause),
    );
    let receipt = cursor.apply(next).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .position
            .x
            .raw(),
        9
    );
}

#[test]
fn empty_initial_and_gapped_source_checkpoints_restore_without_contiguity_requirements() {
    let s = session(130);
    let g = generation(2);
    // Legitimate empty initial keyframe: no entities, no used slots, UI None.
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let empty_view = View {
        entities: vec![],
        ui: Some(UiSnapshot::none(0)),
    };
    adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &empty_view)
        .unwrap();
    let pub_cp = publisher.checkpoint().unwrap();
    assert_eq!(pub_cp.entities.len(), 0);
    assert_eq!(pub_cp.used_slots, vec![]);
    assert_eq!(pub_cp.max_used_slot, None);
    let proj_cp = adapter.checkpoint();
    assert!(proj_cp.initialized);
    assert!(proj_cp.live.is_empty());
    assert!(proj_cp.presentation.is_empty());
    assert_eq!(proj_cp.next_slot, 0);
    let empty_combined =
        PresentationResumeCheckpoint::new(pub_cp.clone(), proj_cp.clone()).unwrap();
    empty_combined.validate().unwrap();
    let (mut restored_pub, mut restored_adapter) = empty_combined.clone().restore(8).unwrap();
    assert!(restored_pub.requires_keyframe());
    assert_eq!(restored_pub.next_sequence().unwrap(), 2);
    let mut cursor = FrameCursor::new();
    empty_combined.resume_cursor(&mut cursor).unwrap();
    let next_view = View {
        entities: vec![(1, projected(5))],
        ui: Some(UiSnapshot::none(0)),
    };
    let resumed = restored_adapter
        .reconcile_and_publish(&mut restored_pub, Tick(1), &next_view)
        .unwrap();
    assert_eq!(resumed.snapshot(), snap(s, g, 2));
    assert!(resumed.is_keyframe());
    assert_eq!(
        cursor.apply(resumed).unwrap().outcome,
        ApplyOutcome::KeyframeApplied
    );

    // Source-produced non-contiguous first slots: slot 5 only, high-water 5.
    let s2 = session(131);
    let g2 = generation(4);
    let pub_gap = PublisherCheckpoint {
        session: s2,
        generation: g2,
        snapshot: snap(s2, g2, 5),
        tick: Tick(10),
        ui: UiSnapshot::none(0),
        entities: vec![entity(5, g2, 1)],
        used_slots: vec![5],
        max_used_slot: Some(5),
        routine_next_keyframe_tick: Some(Tick(310)),
    };
    let proj_gap = ProjectionCheckpoint {
        generation: g2,
        initialized: true,
        next_slot: 6,
        live: vec![(99, PresentationEntityId::new(5, g2))],
        presentation: vec![entity(5, g2, 1)],
        last_ui: Some(UiSnapshot::none(0)),
    };
    let combined = PresentationResumeCheckpoint::new(pub_gap.clone(), proj_gap.clone()).unwrap();
    combined.validate().unwrap();
    let (mut restored_pub, mut restored_adapter) = combined.clone().restore(8).unwrap();
    let mut cursor = FrameCursor::new();
    combined.resume_cursor(&mut cursor).unwrap();
    // A keyframe reusing an unused slot below high-water is non-monotonic; a
    // keyframe using live slot 5 and fresh slot 6 works.
    let lower = keyframe_frame(
        s2,
        g2,
        6,
        11,
        keyframe_entities_sorted(vec![entity(3, g2, 2), entity(5, g2, 1)]),
        UiSnapshot::none(0),
    );
    assert_eq!(
        cursor.apply(lower).unwrap_err(),
        CursorError::Protocol(d2s_client_api::ProtocolError::NonMonotonicSlotAllocation {
            slot: 3,
            max_seen: 5
        })
    );
    // Restored projection preserves live mapping slot5 and allocates slot6 for
    // a new authoritative key after automatic keyframe promotion.
    let view = View {
        entities: vec![(99, projected(3)), (100, projected(4))],
        ui: Some(UiSnapshot::none(0)),
    };
    let frame = restored_adapter
        .reconcile_and_publish(&mut restored_pub, Tick(11), &view)
        .unwrap();
    assert_eq!(frame.snapshot(), snap(s2, g2, 6));
    assert!(frame.is_keyframe());
    let kf = match frame.body() {
        d2s_client_api::FrameBody::Keyframe(kf) => kf,
        _ => panic!("expected keyframe"),
    };
    assert_eq!(kf.entities.len(), 2);
    assert_eq!(kf.entities[0].id.slot, 5);
    assert_eq!(kf.entities[0].position.x.raw(), 3);
    assert_eq!(kf.entities[1].id.slot, 6);
    assert_eq!(kf.entities[1].position.x.raw(), 4);
    assert_eq!(
        cursor.apply(frame).unwrap().outcome,
        ApplyOutcome::KeyframeApplied
    );
    assert_eq!(cursor.snapshot(), Some(snap(s2, g2, 6)));
}

#[test]
fn checkpoint_validators_reject_malformed_fields_shared_by_restore_and_resume() {
    let s = session(140);
    let g = generation(2);
    let base_pub = simple_publisher_checkpoint(s, g);
    base_pub.validate().unwrap();

    let expect_pub_bad = |cp: &PublisherCheckpoint| {
        assert!(
            cp.validate().is_err(),
            "expected invalid publisher checkpoint: {cp:?}"
        );
        assert!(FramePublisher::restore(cp.clone(), 8).is_err());
    };
    let mut c = base_pub.clone();
    c.snapshot.seq = 0;
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.snapshot.session = session(141);
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.snapshot.generation = generation(9);
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.used_slots = vec![1, 0];
    c.max_used_slot = Some(1);
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.used_slots = vec![0, 0];
    c.max_used_slot = Some(0);
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.max_used_slot = Some(2);
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.max_used_slot = None;
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.entities = vec![entity(1, g, 0), entity(0, g, 0)];
    c.used_slots = vec![0, 1];
    c.max_used_slot = Some(1);
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.entities = vec![entity(0, g, 0), entity(0, g, 0)];
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.entities[0].animation = invalid_known_animation();
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.entities = vec![entity(0, generation(9), 0)];
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.ui.schema = 99;
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.entities = vec![entity(1, g, 0)];
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.routine_next_keyframe_tick = None;
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.routine_next_keyframe_tick = Some(Tick(10));
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.routine_next_keyframe_tick = Some(Tick(311));
    expect_pub_bad(&c);
    let mut c = base_pub.clone();
    c.routine_next_keyframe_tick = Some(Tick(310));
    c.validate().unwrap();
    // Huge future non-saturation due is invalid too.
    let mut c = base_pub.clone();
    c.routine_next_keyframe_tick = Some(Tick(u64::MAX));
    expect_pub_bad(&c);

    let g2 = generation(5);
    let base_proj = simple_projection_checkpoint(g2, entity(0, g2, 1));
    base_proj.validate().unwrap();
    let expect_proj_bad = |cp: &ProjectionCheckpoint<u64>| {
        assert!(
            cp.validate().is_err(),
            "expected invalid projection checkpoint: {cp:?}"
        );
        assert!(ProjectionAdapter::<u64>::restore(cp.clone()).is_err());
    };
    let mut c = base_proj.clone();
    c.next_slot = 0;
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.next_slot = u64::from(u32::MAX) + 2;
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.live = vec![
        (1, PresentationEntityId::new(0, g2)),
        (1, PresentationEntityId::new(0, g2)),
    ];
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.live = vec![
        (2, PresentationEntityId::new(0, g2)),
        (1, PresentationEntityId::new(0, g2)),
    ];
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.live[0].1 = PresentationEntityId::new(0, generation(6));
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.live.clear();
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.live.push((2, PresentationEntityId::new(0, g2)));
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.presentation[0].id = PresentationEntityId::new(0, generation(6));
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.presentation[0].animation = invalid_known_animation();
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.last_ui = Some(UiSnapshot {
        schema: 99,
        revision: 0,
        screen: UiScreen::None,
    });
    expect_proj_bad(&c);
    let mut c = base_proj.clone();
    c.last_ui = None;
    expect_proj_bad(&c);
    // Two-entity base for ordering and duplicate checks.
    let two = ProjectionCheckpoint {
        generation: g2,
        initialized: true,
        next_slot: 2,
        live: vec![
            (1, PresentationEntityId::new(0, g2)),
            (2, PresentationEntityId::new(1, g2)),
        ],
        presentation: vec![entity(0, g2, 1), entity(1, g2, 2)],
        last_ui: Some(UiSnapshot::none(0)),
    };
    two.validate().unwrap();
    let mut c = two.clone();
    c.live.swap(0, 1);
    expect_proj_bad(&c);
    let mut c = two.clone();
    c.presentation.swap(0, 1);
    expect_proj_bad(&c);
    let mut c = two.clone();
    c.presentation = vec![entity(0, g2, 1), entity(0, g2, 2)];
    expect_proj_bad(&c);
    let mut c = two.clone();
    c.presentation.clear();
    expect_proj_bad(&c);
    // Uninitialized empty projection is valid; uninitialized with state is not.
    let empty_uninitialized = ProjectionCheckpoint::<u64> {
        generation: g2,
        initialized: false,
        next_slot: 0,
        live: vec![],
        presentation: vec![],
        last_ui: None,
    };
    empty_uninitialized.validate().unwrap();
    let mut c = empty_uninitialized.clone();
    c.last_ui = Some(UiSnapshot::none(0));
    expect_proj_bad(&c);
    let mut c = empty_uninitialized.clone();
    c.live = vec![(1, PresentationEntityId::new(0, g2))];
    expect_proj_bad(&c);
    let mut c = empty_uninitialized.clone();
    c.presentation = vec![entity(0, g2, 1)];
    expect_proj_bad(&c);
    let mut c = empty_uninitialized;
    c.next_slot = 5;
    c.validate().unwrap(); // high-water preserved even before first allocation
    // Empty initialized checkpoint is legitimate and preserves zero high-water.
    let empty_initialized = ProjectionCheckpoint::<u64> {
        generation: g2,
        initialized: true,
        next_slot: 0,
        live: vec![],
        presentation: vec![],
        last_ui: Some(UiSnapshot::none(0)),
    };
    empty_initialized.validate().unwrap();
}

#[test]
fn routine_cadence_roundtrip_and_tick_u64_max_saturation_restore() {
    let s = session(150);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    publisher
        .publish_keyframe(
            Tick(100),
            Keyframe::new(vec![entity(0, g, 1)], UiSnapshot::none(0)),
        )
        .unwrap();
    let cp = publisher.checkpoint().unwrap();
    assert_eq!(cp.routine_next_keyframe_tick, Some(Tick(400)));
    cp.validate().unwrap();
    let restored = FramePublisher::restore(cp.clone(), 8).unwrap();
    assert_eq!(restored.checkpoint().unwrap(), cp);
    assert_eq!(restored.next_sequence().unwrap(), 2);

    // None, non-saturation due <= tick, due > tick+300, and huge future due are
    // explicitly invalid rather than silently re-anchored.
    for bad_due in [
        None,
        Some(Tick(100)),
        Some(Tick(99)),
        Some(Tick(401)),
        Some(Tick(u64::MAX)),
    ] {
        let mut bad = cp.clone();
        bad.routine_next_keyframe_tick = bad_due;
        assert!(matches!(
            bad.validate().unwrap_err(),
            PublishError::InvalidCheckpoint { .. }
        ));
        assert!(matches!(
            FramePublisher::restore(bad, 8).unwrap_err(),
            PublishError::InvalidCheckpoint { .. }
        ));
    }
    // Lower boundary tick+1 remains within the interval and restores.
    let mut lowered = cp.clone();
    lowered.routine_next_keyframe_tick = Some(Tick(101));
    lowered.validate().unwrap();
    assert!(FramePublisher::restore(lowered, 8).is_ok());

    // Roundtrip at Tick(u64::MAX): publisher-produced saturation checkpoint
    // must be restorable and continue without silently losing cadence.
    let mut max_publisher = FramePublisher::new(session(151), g);
    let max_session = session(151);
    let max_keyframe = max_publisher
        .publish_keyframe(
            Tick(u64::MAX),
            Keyframe::new(vec![entity(0, g, 2)], UiSnapshot::none(0)),
        )
        .unwrap();
    assert_eq!(max_keyframe.snapshot().seq, 1);
    let max_cp = max_publisher.checkpoint().unwrap();
    assert_eq!(max_cp.routine_next_keyframe_tick, Some(Tick(u64::MAX)));
    max_cp.validate().unwrap();
    let restored_max = FramePublisher::restore(max_cp.clone(), 8).unwrap();
    assert_eq!(restored_max.next_sequence().unwrap(), 2);
    assert_eq!(restored_max.checkpoint().unwrap(), max_cp);
    // Restored publisher publishes its required fresh keyframe at Tick(MAX);
    // cadence saturates to MAX and remains valid/restorable.
    let mut restored_max_mut = restored_max;
    let next = restored_max_mut
        .publish_keyframe(
            Tick(u64::MAX),
            Keyframe::new(vec![entity(0, g, 2)], UiSnapshot::none(0)),
        )
        .unwrap();
    assert_eq!(next.snapshot(), snap(max_session, g, 2));
    let next_cp = restored_max_mut.checkpoint().unwrap();
    assert_eq!(next_cp.routine_next_keyframe_tick, Some(Tick(u64::MAX)));
    next_cp.validate().unwrap();
    assert!(FramePublisher::restore(next_cp, 8).is_ok());

    // A checkpoint at the final sequence restores explicitly and reports typed
    // SequenceExhausted for any next publication (no silent wrap/reanchor).
    let mut final_seq = max_cp;
    final_seq.snapshot.seq = u64::MAX;
    final_seq.validate().unwrap();
    let mut exhausted = FramePublisher::restore(final_seq, 8).unwrap();
    assert_eq!(
        exhausted.next_sequence().unwrap_err(),
        PublishError::SequenceExhausted
    );
    assert_eq!(
        exhausted
            .publish_keyframe(Tick(u64::MAX), Keyframe::new(vec![], UiSnapshot::none(0)))
            .unwrap_err(),
        PublishError::SequenceExhausted
    );
}

#[test]
fn bind_session_uses_opaque_identity_not_numeric_ordering() {
    let mut cursor = FrameCursor::new();
    // Higher numeric id binds first; a numerically lower id is NOT accepted
    // implicitly, and an explicit host reset to a lower id is allowed.
    cursor.bind_session(session(900)).unwrap();
    assert_eq!(cursor.active_session(), Some(session(900)));
    assert_eq!(
        cursor.bind_session(session(10)),
        Err(CursorError::SessionAlreadyBound {
            active: session(900),
            requested: session(10)
        })
    );
    assert_eq!(
        cursor
            .apply(keyframe_frame(
                session(10),
                generation(1),
                1,
                0,
                vec![],
                UiSnapshot::none(0)
            ))
            .unwrap_err(),
        CursorError::WrongSession {
            snapshot: snap(session(10), generation(1), 1),
            active_session: session(900)
        }
    );
    // Host explicitly resets to the numerically lower opaque session.
    cursor.reset_session(session(10));
    assert_eq!(cursor.active_session(), Some(session(10)));
    let receipt = cursor
        .apply(keyframe_frame(
            session(10),
            generation(1),
            1,
            0,
            vec![entity(0, generation(1), 1)],
            UiSnapshot::none(0),
        ))
        .unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    // A later/higher numeric session is still rejected without host reset.
    assert_eq!(
        cursor
            .apply(keyframe_frame(
                session(901),
                generation(1),
                1,
                0,
                vec![],
                UiSnapshot::none(0)
            ))
            .unwrap_err(),
        CursorError::WrongSession {
            snapshot: snap(session(901), generation(1), 1),
            active_session: session(10)
        }
    );
}
