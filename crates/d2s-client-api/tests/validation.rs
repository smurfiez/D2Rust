mod common;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, Appearance, CursorError, Delta, EntityUpdate, FRAME_SCHEMA_VERSION,
    Facing, Frame, FrameBody, FrameCursor, FramePublisher, Keyframe, Position, PresentationEntity,
    PresentationEntityId, PresentationEvent, ProtocolError, PublishError, SoundId, Tick,
    TickDuration, UI_SCHEMA_VERSION, UiScreen, UiSnapshot, VisualId,
};

fn update(id: PresentationEntityId, x: i32) -> EntityUpdate {
    EntityUpdate {
        position: Some(Position::from_raw(x, 0)),
        ..EntityUpdate::new(id)
    }
}

#[test]
fn publisher_rejects_invalid_inputs_without_advancing_sequence_or_mutating_state() {
    let s = session(1);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let kf = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe {
                entities: vec![entity(0, g, 0), entity(1, g, 1), entity(2, g, 2)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();

    let mut cases: Vec<(Delta, ProtocolError)> = Vec::new();

    // Duplicate spawn / update / retire.
    {
        let mut d = Delta::empty();
        d.spawns = vec![entity(3, g, 0), entity(3, g, 0)];
        cases.push((
            d,
            ProtocolError::DuplicateSpawn {
                id: PresentationEntityId::new(3, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.updates = vec![
            update(PresentationEntityId::new(0, g), 1),
            update(PresentationEntityId::new(0, g), 2),
        ];
        cases.push((
            d,
            ProtocolError::DuplicateUpdate {
                id: PresentationEntityId::new(0, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.retired = vec![
            PresentationEntityId::new(0, g),
            PresentationEntityId::new(0, g),
        ];
        cases.push((
            d,
            ProtocolError::DuplicateRetire {
                id: PresentationEntityId::new(0, g),
            },
        ));
    }
    // Spawn cannot coexist with an update or retire for the same identity.
    {
        let mut d = Delta::empty();
        d.spawns = vec![entity(3, g, 0)];
        d.updates = vec![update(PresentationEntityId::new(3, g), 1)];
        cases.push((
            d,
            ProtocolError::SpawnUpdateConflict {
                id: PresentationEntityId::new(3, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.spawns = vec![entity(3, g, 0)];
        d.retired = vec![PresentationEntityId::new(3, g)];
        cases.push((
            d,
            ProtocolError::SpawnRetireConflict {
                id: PresentationEntityId::new(3, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.updates = vec![update(PresentationEntityId::new(0, g), 1)];
        d.retired = vec![PresentationEntityId::new(0, g)];
        cases.push((
            d,
            ProtocolError::UpdateRetireConflict {
                id: PresentationEntityId::new(0, g),
            },
        ));
    }
    // Existing spawn, unknown update/retire, empty update, invalid animation.
    {
        let mut d = Delta::empty();
        d.spawns = vec![entity(0, g, 3)];
        cases.push((
            d,
            ProtocolError::EntityAlreadyExists {
                id: PresentationEntityId::new(0, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.updates = vec![update(PresentationEntityId::new(99, g), 1)];
        cases.push((
            d,
            ProtocolError::UnknownEntity {
                id: PresentationEntityId::new(99, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.retired = vec![PresentationEntityId::new(99, g)];
        cases.push((
            d,
            ProtocolError::UnknownEntity {
                id: PresentationEntityId::new(99, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.updates = vec![EntityUpdate::new(PresentationEntityId::new(0, g))];
        cases.push((
            d,
            ProtocolError::EmptyEntityUpdate {
                id: PresentationEntityId::new(0, g),
            },
        ));
    }
    {
        let mut d = Delta::empty();
        let mut bad = update(PresentationEntityId::new(0, g), 1);
        bad.animation = Some(AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(0)));
        d.updates = vec![bad];
        cases.push((
            d,
            ProtocolError::InvalidAnimation {
                id: PresentationEntityId::new(0, g),
                reason: "duration_ticks must be non-zero",
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.spawns = vec![entity(3, g, 0)];
        d.cosmetic_events = vec![PresentationEvent::ScreenShake {
            strength: 2,
            duration_ticks: 0,
        }];
        cases.push((
            d,
            ProtocolError::InvalidCosmeticEvent {
                index: 0,
                reason: "duration_ticks must be non-zero",
            },
        ));
    }
    // UI must increase revision and actually change the complete screen.
    {
        let mut d = Delta::empty();
        d.ui = Some(UiSnapshot::new(0, UiScreen::Pause));
        cases.push((
            d,
            ProtocolError::UiRevisionNotIncreased {
                previous: 0,
                incoming: 0,
            },
        ));
    }
    {
        let mut d = Delta::empty();
        d.ui = Some(UiSnapshot::none(1));
        cases.push((d, ProtocolError::UiUnchangedInDelta { revision: 1 }));
    }
    // Unordered lists and wrong entity generation.
    {
        let mut d = Delta::empty();
        d.updates = vec![
            update(PresentationEntityId::new(2, g), 1),
            update(PresentationEntityId::new(0, g), 1),
        ];
        cases.push((
            d,
            ProtocolError::UnorderedEntities {
                list: "delta.updates",
            },
        ));
    }
    {
        let other = generation(2);
        let mut d = Delta::empty();
        d.spawns = vec![entity(3, other, 0)];
        cases.push((
            d,
            ProtocolError::EntityGenerationMismatch {
                id: PresentationEntityId::new(3, other),
                frame_generation: g,
            },
        ));
    }

    for (delta, expected) in cases {
        let err = publisher.publish_delta(Tick(1), delta).unwrap_err();
        assert_eq!(err, PublishError::Protocol(expected));
        // Sequence/history/current state unchanged by failed publication.
        assert_eq!(publisher.current_snapshot(), Some(kf.snapshot()));
        assert_eq!(publisher.latest().unwrap().snapshot(), kf.snapshot());
        assert_eq!(publisher.history_len(), 1);
    }

    // The next valid publication still gets seq 2.
    let valid = publisher
        .publish_delta(
            Tick(1),
            Delta {
                spawns: vec![entity(3, g, 4)],
                ..Delta::empty()
            },
        )
        .unwrap();
    assert_eq!(valid.snapshot(), snap(s, g, 2));
    assert!(!valid.is_keyframe());
}

#[test]
fn publisher_rejects_slot_reuse_tombstones_and_non_monotonic_allocation() {
    let s = session(2);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    publisher
        .publish_keyframe(
            Tick(0),
            Keyframe {
                entities: vec![entity(0, g, 0), entity(2, g, 2)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();

    // Slot 1 is below the max seen slot 2; monotonic allocation forbids it.
    let err = publisher
        .publish_delta(
            Tick(1),
            Delta {
                spawns: vec![entity(1, g, 1)],
                ..Delta::empty()
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        PublishError::Protocol(ProtocolError::NonMonotonicSlotAllocation {
            slot: 1,
            max_seen: 2
        })
    );

    // Fresh slot 3 is accepted, then retire slot 0 and slot 2.
    publisher
        .publish_delta(
            Tick(1),
            Delta {
                spawns: vec![entity(3, g, 3)],
                retired: vec![
                    PresentationEntityId::new(0, g),
                    PresentationEntityId::new(2, g),
                ],
                ..Delta::empty()
            },
        )
        .unwrap();

    // A retired slot cannot be reused in the same generation.
    let err = publisher
        .publish_delta(
            Tick(2),
            Delta {
                spawns: vec![entity(0, g, 0)],
                ..Delta::empty()
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        PublishError::Protocol(ProtocolError::SlotReused { slot: 0 })
    );
    let err = publisher
        .publish_delta(
            Tick(2),
            Delta {
                spawns: vec![entity(2, g, 2)],
                ..Delta::empty()
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        PublishError::Protocol(ProtocolError::SlotReused { slot: 2 })
    );

    // Retired ids are unknown for updates and retires.
    let err = publisher
        .publish_delta(
            Tick(2),
            Delta {
                updates: vec![update(PresentationEntityId::new(0, g), 1)],
                ..Delta::empty()
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        PublishError::Protocol(ProtocolError::UnknownEntity {
            id: PresentationEntityId::new(0, g)
        })
    );

    // A later keyframe in the same generation cannot resurrect retired slots.
    let err = publisher
        .publish_keyframe(
            Tick(2),
            Keyframe {
                entities: vec![entity(0, g, 0), entity(3, g, 3)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        PublishError::Protocol(ProtocolError::RetiredSlotResurrected { slot: 0 })
    );

    // A keyframe containing only live slot 3 and a fresh slot 4 is accepted.
    publisher
        .publish_keyframe(
            Tick(2),
            Keyframe {
                entities: vec![entity(3, g, 3), entity(4, g, 4)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    // Drop slot 3 in a later keyframe; it becomes a tombstone too.
    publisher
        .publish_keyframe(
            Tick(3),
            Keyframe {
                entities: vec![entity(4, g, 4)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap();
    // Re-adding dropped slot 3 in the same generation is rejected.
    let err = publisher
        .publish_keyframe(
            Tick(4),
            Keyframe {
                entities: vec![entity(3, g, 3), entity(4, g, 4)],
                ui: UiSnapshot::none(0),
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        PublishError::Protocol(ProtocolError::RetiredSlotResurrected { slot: 3 })
    );
}

#[test]
fn header_and_keyframe_structural_validation_is_exact() {
    let s = session(3);
    let g = generation(1);
    let mut cursor = FrameCursor::new();

    // Unsupported frame schema.
    let mut header = keyframe_header(s, g, 1, 0);
    header.schema = FRAME_SCHEMA_VERSION + 1;
    let frame = Frame {
        header,
        body: FrameBody::Keyframe(Keyframe {
            entities: vec![],
            ui: UiSnapshot::none(0),
        }),
    }
    .seal();
    assert_eq!(
        cursor.apply(frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: FRAME_SCHEMA_VERSION + 1,
            expected: FRAME_SCHEMA_VERSION
        })
    );
    assert!(cursor.needs_keyframe());

    // Non-canonical tick duration.
    let mut header = keyframe_header(s, g, 1, 0);
    header.tick_duration = TickDuration::new(1, 60);
    let frame = Frame {
        header,
        body: FrameBody::Keyframe(Keyframe {
            entities: vec![],
            ui: UiSnapshot::none(0),
        }),
    }
    .seal();
    assert!(matches!(
        cursor.apply(frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::NonCanonicalTickDuration { .. })
    ));

    // Zero sequence.
    let zero = keyframe_frame(s, g, 0, 0, vec![], UiSnapshot::none(0));
    assert_eq!(
        cursor.apply(zero).unwrap_err(),
        CursorError::Protocol(ProtocolError::ZeroSequence {
            snapshot: snap(s, g, 0)
        })
    );

    // Keyframe carrying a base.
    let mut header = keyframe_header(s, g, 2, 1);
    header.base = Some(snap(s, g, 1));
    let frame = Frame {
        header,
        body: FrameBody::Keyframe(Keyframe {
            entities: vec![],
            ui: UiSnapshot::none(0),
        }),
    }
    .seal();
    assert_eq!(
        cursor.apply(frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::KeyframeWithBase {
            base: snap(s, g, 1)
        })
    );

    // Delta without base.
    let mut header = delta_header(s, g, 2, 1, 1);
    header.base = None;
    let frame = Frame {
        header,
        body: FrameBody::Delta(Delta::empty()),
    }
    .seal();
    assert_eq!(
        cursor.apply(frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::DeltaWithoutBase)
    );

    // Base session mismatch.
    let mut header = delta_header(s, g, 2, 1, 1);
    header.base = Some(snap(session(99), g, 1));
    let frame = Frame {
        header,
        body: FrameBody::Delta(Delta::empty()),
    }
    .seal();
    assert!(matches!(
        cursor.apply(frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::BaseSessionMismatch { .. })
    ));

    // Base generation mismatch.
    let mut header = delta_header(s, g, 2, 1, 1);
    header.base = Some(snap(s, generation(99), 1));
    let frame = Frame {
        header,
        body: FrameBody::Delta(Delta::empty()),
    }
    .seal();
    assert!(matches!(
        cursor.apply(frame).unwrap_err(),
        CursorError::Protocol(ProtocolError::BaseGenerationMismatch { .. })
    ));

    // Non-adjacent sequence.
    let gap = delta_frame(s, g, 4, 2, 1, Delta::empty());
    assert_eq!(
        cursor.apply(gap).unwrap_err(),
        CursorError::Protocol(ProtocolError::NonAdjacentSequence {
            base_seq: 2,
            snapshot_seq: 4
        })
    );

    // Unsupported UI schema and unordered / duplicate keyframe entities.
    let mut ui = UiSnapshot::none(0);
    ui.schema = UI_SCHEMA_VERSION + 1;
    let bad_ui = keyframe_frame(s, g, 1, 0, vec![], ui);
    assert!(matches!(
        cursor.apply(bad_ui).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedUiSchema { .. })
    ));

    let unordered = keyframe_frame(
        s,
        g,
        1,
        0,
        vec![entity(1, g, 0), entity(0, g, 0)],
        UiSnapshot::none(0),
    );
    assert_eq!(
        cursor.apply(unordered).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnorderedEntities {
            list: "keyframe.entities"
        })
    );

    let duplicate = keyframe_frame(
        s,
        g,
        1,
        0,
        vec![entity(2, g, 0), entity(2, g, 0)],
        UiSnapshot::none(0),
    );
    assert_eq!(
        cursor.apply(duplicate).unwrap_err(),
        CursorError::Protocol(ProtocolError::DuplicateEntity {
            id: PresentationEntityId::new(2, g)
        })
    );

    let wrong_gen = keyframe_frame(
        s,
        g,
        1,
        0,
        vec![entity(0, generation(9), 0)],
        UiSnapshot::none(0),
    );
    assert_eq!(
        cursor.apply(wrong_gen).unwrap_err(),
        CursorError::Protocol(ProtocolError::EntityGenerationMismatch {
            id: PresentationEntityId::new(0, generation(9)),
            frame_generation: g
        })
    );

    // No invalid candidate mutated or initialized the cursor state.
    assert_eq!(cursor.snapshot(), None);
    assert!(cursor.needs_keyframe());

    // A valid keyframe initializes, then tick regression / stale UI keyframe fail.
    let kf1 = keyframe_frame(s, g, 1, 5, vec![], UiSnapshot::new(5, UiScreen::Pause));
    cursor.apply(kf1).unwrap();
    assert!(!cursor.needs_keyframe());
    assert_eq!(cursor.ui().unwrap().revision, 5);

    let older_tick = keyframe_frame(s, g, 2, 4, vec![], UiSnapshot::new(5, UiScreen::Pause));
    assert_eq!(
        cursor.apply(older_tick).unwrap_err(),
        CursorError::Protocol(ProtocolError::TickRegression {
            previous: 5,
            incoming: 4
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    let regressed_ui = keyframe_frame(s, g, 2, 6, vec![], UiSnapshot::new(4, UiScreen::None));
    assert!(matches!(
        cursor.apply(regressed_ui).unwrap_err(),
        CursorError::Protocol(ProtocolError::UiRevisionRegressed { .. })
    ));

    let same_rev_new_screen =
        keyframe_frame(s, g, 2, 6, vec![], UiSnapshot::new(5, UiScreen::Death));
    assert_eq!(
        cursor.apply(same_rev_new_screen).unwrap_err(),
        CursorError::Protocol(ProtocolError::UiRevisionNotIncreased {
            previous: 5,
            incoming: 5
        })
    );
}

#[test]
fn apply_order_and_cosmetic_event_order_are_preserved() {
    let s = session(8);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    cursor
        .apply(
            publisher
                .publish_keyframe(
                    Tick(0),
                    Keyframe {
                        entities: vec![entity(0, g, 0), entity(1, g, 1)],
                        ui: UiSnapshot::none(0),
                    },
                )
                .unwrap(),
        )
        .unwrap();

    // Retire 0, spawn fresh 2, update 1, preserve event source order, update UI.
    let events = vec![
        PresentationEvent::Sound {
            sound: SoundId(2),
            variant: 0,
            position: None,
        },
        PresentationEvent::Effect {
            visual: VisualId(7),
            variant: 1,
            position: Position::from_raw(4, 4),
        },
        PresentationEvent::FloatingText {
            text: d2s_client_api::FloatingTextId(3),
            value: -12,
            position: Position::from_raw(1, 1),
        },
        PresentationEvent::ScreenShake {
            strength: 2,
            duration_ticks: 3,
        },
    ];
    let delta = Delta {
        spawns: vec![PresentationEntity {
            facing: Facing::from_f64(1.0, 1.0).unwrap(),
            appearance: Appearance::new(VisualId(9), 2),
            ..entity(2, g, 8)
        }],
        updates: vec![update(PresentationEntityId::new(1, g), 5)],
        retired: vec![PresentationEntityId::new(0, g)],
        cosmetic_events: events.clone(),
        ui: Some(UiSnapshot::new(
            1,
            UiScreen::Hud(d2s_client_api::HudUi {
                life: 1,
                max_life: 2,
                mana: 3,
                max_mana: 4,
                level: 5,
                experience: 6,
                experience_to_next: 7,
                gold: 8,
                kills: 9,
                elapsed_ticks: 10,
            }),
        )),
    };
    let frame = publisher.publish_delta(Tick(1), delta.clone()).unwrap();
    let receipt = cursor.apply(frame).unwrap();
    // Events remain exactly in the accepted frame, in source order.
    let FrameBody::Delta(accepted_delta) = receipt.frame.body() else {
        panic!("expected delta");
    };
    assert_eq!(accepted_delta.cosmetic_events, events);
    assert_eq!(accepted_delta.spawns, delta.spawns);
    assert_eq!(accepted_delta.updates, delta.updates);
    assert_eq!(accepted_delta.retired, delta.retired);

    // Apply order: old slot 0 retired, fresh slot 2 spawned, slot 1 updated.
    assert!(cursor.entity(PresentationEntityId::new(0, g)).is_none());
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(1, g))
            .unwrap()
            .position
            .x
            .raw(),
        5
    );
    let spawned = cursor.entity(PresentationEntityId::new(2, g)).unwrap();
    assert_eq!(spawned.position.x.raw(), 8);
    assert_eq!(spawned.appearance.visual, VisualId(9));
    assert_eq!(cursor.ui().unwrap().revision, 1);
    assert!(matches!(cursor.ui().unwrap().screen, UiScreen::Hud(_)));
}

#[test]
fn direct_reader_rejects_bad_payloads_that_bypass_publisher_construction() {
    let s = session(6);
    let g = generation(1);

    fn fresh_cursor(s: d2s_client_api::SessionId, g: d2s_client_api::GenerationId) -> FrameCursor {
        let mut cursor = FrameCursor::new();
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
        cursor
    }

    // Duplicate spawn and duplicate retire in one delta.
    let mut d = Delta::empty();
    d.spawns = vec![entity(1, g, 0), entity(1, g, 0)];
    let mut cursor = fresh_cursor(s, g);
    let err = cursor.apply(delta_frame(s, g, 2, 1, 1, d)).unwrap_err();
    assert_eq!(
        err,
        CursorError::Protocol(ProtocolError::DuplicateSpawn {
            id: PresentationEntityId::new(1, g)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    let mut d = Delta::empty();
    d.retired = vec![
        PresentationEntityId::new(0, g),
        PresentationEntityId::new(0, g),
    ];
    let mut cursor = fresh_cursor(s, g);
    let err = cursor.apply(delta_frame(s, g, 2, 1, 1, d)).unwrap_err();
    assert_eq!(
        err,
        CursorError::Protocol(ProtocolError::DuplicateRetire {
            id: PresentationEntityId::new(0, g)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    // Spawn of an existing entity in a delta; unknown retire; empty update.
    let mut d = Delta::empty();
    d.spawns = vec![entity(0, g, 0)];
    let mut cursor = fresh_cursor(s, g);
    assert_eq!(
        cursor.apply(delta_frame(s, g, 2, 1, 1, d)).unwrap_err(),
        CursorError::Protocol(ProtocolError::EntityAlreadyExists {
            id: PresentationEntityId::new(0, g)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.entity_count(), 1);

    let mut d = Delta::empty();
    d.retired = vec![PresentationEntityId::new(44, g)];
    let mut cursor = fresh_cursor(s, g);
    assert_eq!(
        cursor.apply(delta_frame(s, g, 2, 1, 1, d)).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnknownEntity {
            id: PresentationEntityId::new(44, g)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    let mut d = Delta::empty();
    d.updates = vec![EntityUpdate::new(PresentationEntityId::new(0, g))];
    let mut cursor = fresh_cursor(s, g);
    assert_eq!(
        cursor.apply(delta_frame(s, g, 2, 1, 1, d)).unwrap_err(),
        CursorError::Protocol(ProtocolError::EmptyEntityUpdate {
            id: PresentationEntityId::new(0, g)
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));

    // Invalid keyframe also leaves the accepted state intact while latched.
    let bad_kf = keyframe_frame(
        s,
        g,
        2,
        1,
        vec![PresentationEntity {
            animation: AnimState::new(AnimSemantic::Idle, 0, 0, 0, Some(0)),
            ..entity(0, g, 0)
        }],
        UiSnapshot::none(0),
    );
    let mut cursor = fresh_cursor(s, g);
    assert!(matches!(
        cursor.apply(bad_kf).unwrap_err(),
        CursorError::Protocol(ProtocolError::InvalidAnimation { .. })
    ));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 1)));
    assert_eq!(cursor.entity_count(), 1);
}
