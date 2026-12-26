mod common;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, ApplyOutcome, Facing, FrameCursor, FramePublisher, Position,
    ProjectedEntity, ProjectionAdapter, ProjectionError, ProjectionOutput, ReadOnlyProjectionView,
    Tick, UiScreen, UiSnapshot, VisualId,
};

#[derive(Clone, Default)]
struct ReadOnlyTestView {
    entities: Vec<(u64, ProjectedEntity)>,
    ui: Option<UiSnapshot>,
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
}

fn projected(x: i32) -> ProjectedEntity {
    ProjectedEntity {
        visual: VisualId(4),
        variant: 1,
        position: Position::from_raw(x, 0),
        facing: Facing::EAST,
        animation: AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(30)),
    }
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
    };
    let ProjectionOutput::Keyframe(initial_keyframe) = adapter.reconcile_view(&view).unwrap()
    else {
        panic!("first projection must be a self-contained keyframe");
    };
    assert_eq!(initial_keyframe.entities.len(), 2);
    assert_eq!(initial_keyframe.ui, UiSnapshot::new(1, UiScreen::MainMenu));
    let frame = publisher
        .publish_keyframe(Tick(0), initial_keyframe)
        .unwrap();
    let receipt = cursor.apply(frame).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(cursor.entity_count(), 2);

    // Reconcile read-only view again with movement, spawn, retire, and UI change.
    view.entities = vec![(10, projected(7)), (30, projected(3))];
    view.ui = Some(UiSnapshot::none(2));
    let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
        panic!("second reconcile is a delta");
    };
    assert_eq!(delta.spawns.len(), 1, "key 30 is a fresh spawn");
    assert_eq!(delta.updates.len(), 1, "key 10 moved");
    assert_eq!(delta.retired.len(), 1, "key 20 retired");
    assert_eq!(delta.updates[0].position, Some(Position::from_raw(7, 0)));
    assert_eq!(delta.ui, Some(UiSnapshot::none(2)));
    let frame = publisher.publish_delta(Tick(1), delta).unwrap();
    assert_eq!(frame.snapshot(), snap(s, g, 2));
    assert_eq!(
        cursor.apply(frame).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.entity_count(), 2);
    assert_eq!(cursor.ui().unwrap().screen, UiScreen::None);
    assert_eq!(cursor.ui().unwrap().revision, 2);

    // No changes at all still publishes an empty delta with a new sequence.
    let ProjectionOutput::Delta(empty) = adapter.reconcile_view(&view).unwrap() else {
        panic!();
    };
    assert!(empty.is_empty());
    let frame = publisher.publish_delta(Tick(2), empty).unwrap();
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
    };

    let ProjectionOutput::Keyframe(kf) = adapter.reconcile_view(&view).unwrap() else {
        panic!();
    };
    let first = publisher.publish_keyframe(Tick(0), kf).unwrap();
    cursor.apply(first.clone()).unwrap();
    let old_id = cursor.entities().next().unwrap().id;
    assert_eq!(old_id.generation, g1);

    // Advance past cadence so routine keyframe occurs at tick 300.
    let mut saw_tick_300_keyframe = false;
    for tick in 1..=300u64 {
        let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        let frame = publisher.publish_delta(Tick(tick), delta).unwrap();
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

    // Same read-only source now projects a fresh keyframe in the new generation.
    let ProjectionOutput::Keyframe(new_kf) = adapter.reconcile_view(&view).unwrap() else {
        panic!("generation reset must produce a keyframe");
    };
    assert_eq!(new_kf.entities[0].id.generation, g2);
    assert_eq!(
        new_kf.entities[0].id.slot, 0,
        "new generation restarts slots"
    );
    let reset_frame = publisher.publish_keyframe(Tick(301), new_kf).unwrap();
    assert_eq!(reset_frame.snapshot(), snap(s, g2, 1));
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
    let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view2).unwrap() else {
        panic!();
    };
    let delta_frame = publisher.publish_delta(Tick(302), delta).unwrap();
    assert_eq!(delta_frame.snapshot(), snap(s, g2, 2));
    assert_eq!(
        cursor.apply(delta_frame).unwrap().outcome,
        ApplyOutcome::DeltaApplied
    );
    assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 5);

    // A new session's keyframe resets the reader identity.
    let s2 = session(42);
    let g0 = generation(0);
    let mut adapter2 = ProjectionAdapter::<u64>::new(g0);
    let mut publisher2 = FramePublisher::new(s2, g0);
    let ProjectionOutput::Keyframe(kf2) = adapter2.reconcile_view(&view2).unwrap() else {
        panic!();
    };
    let second_session_frame = publisher2.publish_keyframe(Tick(0), kf2).unwrap();
    assert_eq!(second_session_frame.snapshot(), snap(s2, g0, 1));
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
    let mut view = ReadOnlyTestView {
        entities: vec![(1, projected(0))],
        ui: Some(UiSnapshot::new(10, UiScreen::Pause)),
    };
    assert!(matches!(
        adapter.reconcile_view(&view).unwrap(),
        ProjectionOutput::Keyframe(_)
    ));

    // Duplicate source key is rejected; adapter state remains at previous UI.
    let bad_duplicate = ReadOnlyTestView {
        entities: vec![(2, projected(0)), (2, projected(1))],
        ui: Some(UiSnapshot::new(11, UiScreen::Death)),
    };
    assert_eq!(
        adapter.reconcile_view(&bad_duplicate),
        Err(ProjectionError::DuplicateSourceKey)
    );

    // Regressing UI revision is rejected without changing adapter state.
    view.ui = Some(UiSnapshot::new(9, UiScreen::Death));
    assert_eq!(
        adapter.reconcile_view(&view),
        Err(ProjectionError::UiRevisionRegressed {
            previous: 10,
            incoming: 9
        })
    );

    // A valid change still produces a delta from the original previous state.
    view.ui = Some(UiSnapshot::new(11, UiScreen::Death));
    let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
        panic!();
    };
    assert_eq!(delta.ui, Some(UiSnapshot::new(11, UiScreen::Death)));
    assert!(delta.updates.is_empty());
    assert!(delta.spawns.is_empty());
}

#[test]
fn projection_ui_unchanged_delta_is_none_not_empty_screen() {
    let g = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let view = ReadOnlyTestView {
        entities: vec![],
        ui: Some(UiSnapshot::new(7, UiScreen::Pause)),
    };
    let ProjectionOutput::Keyframe(kf) = adapter.reconcile_view(&view).unwrap() else {
        panic!();
    };
    assert_eq!(kf.ui, UiSnapshot::new(7, UiScreen::Pause));
    // Empty keyframe entities still carries complete UI.
    assert_eq!(kf.ui.screen, UiScreen::Pause);
    let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
        panic!();
    };
    assert!(delta.is_empty());
    assert_eq!(delta.ui, None);
    // Delta with Some(UiSnapshot::none(8)) explicitly clears UI to the complete
    // empty screen, distinct from delta.ui == None (unchanged).
    let mut changed = view.clone();
    changed.ui = Some(UiSnapshot::none(8));
    let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&changed).unwrap() else {
        panic!();
    };
    assert_eq!(delta.ui, Some(UiSnapshot::none(8)));
}
