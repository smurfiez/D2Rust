mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, AnimationCodecError, AnimationUnavailable, ApplyOutcome,
    CANONICAL_TICK_DURATION, ClientAnimation, CursorError, Delta, EntityUpdate,
    FRAME_SCHEMA_VERSION, Facing, Frame, FrameBody, FrameCursor, FrameHeader, FramePublisher,
    GenerationId, Keyframe, Position, PresentationEntity, PresentationEntityId,
    PresentationResumeCheckpoint, ProjectedEntity, ProjectionAdapter, ProjectionCheckpoint,
    ProjectionError, ProtocolError, PublishError, PublisherCheckpoint, ReadOnlyProjectionView,
    ResumeBoundary, Tick, UiSnapshot, VisualId,
};

fn known(
    semantic: AnimSemantic,
    variant: u16,
    sequence: u32,
    elapsed: u32,
    duration: Option<u32>,
) -> ClientAnimation {
    ClientAnimation::Known(AnimState::new(
        semantic, variant, sequence, elapsed, duration,
    ))
}

fn hero_unavailable() -> ClientAnimation {
    ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled)
}

fn actor_unavailable() -> ClientAnimation {
    ClientAnimation::Unavailable(AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand)
}

fn with_animation(
    slot: u32,
    g: GenerationId,
    x: i32,
    animation: ClientAnimation,
) -> PresentationEntity {
    PresentationEntity {
        animation,
        ..entity(slot, g, x)
    }
}

fn projected_with(x: i32, animation: ClientAnimation) -> ProjectedEntity {
    ProjectedEntity {
        visual: VisualId(9),
        variant: 2,
        position: Position::from_raw(x, 0),
        facing: Facing::EAST,
        animation,
    }
}

#[derive(Clone, Default)]
struct AnimationView {
    entities: Vec<(u64, ProjectedEntity)>,
    ui: Option<UiSnapshot>,
}

impl ReadOnlyProjectionView for AnimationView {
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

#[test]
fn animation_availability_codec_round_trips_strictly_and_rejects_unknown_values() {
    let values = [
        known(
            AnimSemantic::Cast,
            0x1234,
            0x0102_0304,
            0x0506_0708,
            Some(30),
        ),
        known(AnimSemantic::Hit, 7, 9, 2, None),
        hero_unavailable(),
        actor_unavailable(),
    ];
    let unique: HashSet<ClientAnimation> = values.iter().copied().collect();
    assert_eq!(unique.len(), values.len());
    for value in values {
        let mut bytes = Vec::new();
        value.encode_canonical(&mut bytes);
        assert_eq!(ClientAnimation::decode_canonical(&bytes), Ok(value));
    }

    assert_eq!(
        ClientAnimation::decode_canonical(&[0]),
        Err(AnimationCodecError::Truncated)
    );
    assert_eq!(
        ClientAnimation::decode_canonical(&[2, 0]),
        Err(AnimationCodecError::UnknownAvailabilityTag(2))
    );
    assert_eq!(
        ClientAnimation::decode_canonical(&[1, 2]),
        Err(AnimationCodecError::UnknownUnavailableReason(2))
    );
    assert_eq!(
        AnimSemantic::from_discriminant(9),
        Err(AnimationCodecError::UnknownSemantic(9))
    );
    assert_eq!(
        AnimationUnavailable::from_discriminant(2),
        Err(AnimationCodecError::UnknownUnavailableReason(2))
    );

    let mut known_bytes = Vec::new();
    known(AnimSemantic::Idle, 0, 1, 0, Some(30)).encode_canonical(&mut known_bytes);
    let mut bad_semantic = known_bytes.clone();
    bad_semantic[1] = 9;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad_semantic),
        Err(AnimationCodecError::UnknownSemantic(9))
    );
    let mut bad_duration_tag = known_bytes.clone();
    bad_duration_tag[12] = 2;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad_duration_tag),
        Err(AnimationCodecError::UnknownDurationTag(2))
    );
    let mut zero_duration = known_bytes.clone();
    zero_duration[13..17].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        ClientAnimation::decode_canonical(&zero_duration),
        Err(AnimationCodecError::ZeroDuration)
    );
    let mut trailing = known_bytes.clone();
    trailing.push(0);
    assert_eq!(
        ClientAnimation::decode_canonical(&trailing),
        Err(AnimationCodecError::TrailingBytes)
    );
}

#[test]
fn frame_schema_v3_rejects_v2_keyframe_and_delta_atomically() {
    assert_eq!(FRAME_SCHEMA_VERSION, 3);
    let s = session(70);
    let g = generation(1);
    let initial_entity = with_animation(0, g, 1, known(AnimSemantic::Idle, 0, 5, 0, Some(10)));
    let mut publisher = FramePublisher::new(s, g);
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![initial_entity.clone()], UiSnapshot::none(0)),
        )
        .unwrap();
    let mut cursor = FrameCursor::new();
    let receipt = cursor.apply(initial.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(initial.header().schema, 3);

    let before_snapshot = cursor.snapshot();
    let before_digest = cursor.digest();
    let before_fence = cursor.fence_snapshot();
    let before_session = cursor.active_session();
    let before_frame_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_entity = cursor.entity(initial_entity.id).unwrap().clone();
    assert!(!cursor.needs_keyframe());

    let mut v2_header = keyframe_header(s, g, 2, 1);
    v2_header.schema = 2;
    let v2_keyframe = Frame {
        header: v2_header,
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(
                0,
                g,
                9,
                known(AnimSemantic::Move, 1, 6, 1, Some(8)),
            )],
            UiSnapshot::none(0),
        )),
    }
    .seal();
    assert_eq!(
        d2s_client_api::validate_header_shape(&v2_header, true),
        Err(ProtocolError::UnsupportedFrameSchema {
            found: 2,
            expected: 3
        })
    );
    assert_eq!(
        cursor.apply(v2_keyframe.clone()).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 2,
            expected: 3
        })
    );
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert_eq!(cursor.digest(), before_digest);
    assert_eq!(cursor.fence_snapshot(), before_fence);
    assert_eq!(cursor.active_session(), before_session);
    assert_eq!(
        Arc::as_ptr(cursor.accepted_frame().unwrap()),
        before_frame_ptr
    );
    assert_eq!(cursor.entity(initial_entity.id).unwrap(), &before_entity);
    assert_eq!(cursor.entity_count(), 1);

    let mut fresh = FrameCursor::new();
    assert_eq!(
        fresh.apply(v2_keyframe).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 2,
            expected: 3
        })
    );
    assert_eq!(fresh.active_session(), None);
    assert!(fresh.needs_keyframe());
    assert_eq!(fresh.snapshot(), None);
    assert_eq!(fresh.entity_count(), 0);

    let mut delta_cursor = FrameCursor::new();
    delta_cursor.apply(initial.clone()).unwrap();
    let delta_before_snapshot = delta_cursor.snapshot();
    let delta_before_digest = delta_cursor.digest();
    let delta_before_fence = delta_cursor.fence_snapshot();
    let delta_before_frame_ptr = Arc::as_ptr(delta_cursor.accepted_frame().unwrap());
    let delta_before_entity = delta_cursor.entity(initial_entity.id).unwrap().clone();
    let mut v2_delta_header = delta_header(s, g, 2, 1, 1);
    v2_delta_header.schema = 2;
    let mut update = EntityUpdate::new(initial_entity.id);
    update.animation = Some(hero_unavailable());
    let v2_delta = Frame {
        header: v2_delta_header,
        body: FrameBody::Delta(Delta {
            updates: vec![update],
            ..Delta::empty()
        }),
    }
    .seal();
    assert_eq!(
        d2s_client_api::validate_header_shape(&v2_delta_header, false),
        Err(ProtocolError::UnsupportedFrameSchema {
            found: 2,
            expected: 3
        })
    );
    assert_eq!(
        delta_cursor.apply(v2_delta).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 2,
            expected: 3
        })
    );
    assert!(delta_cursor.needs_keyframe());
    assert_eq!(delta_cursor.snapshot(), delta_before_snapshot);
    assert_eq!(delta_cursor.digest(), delta_before_digest);
    assert_eq!(delta_cursor.fence_snapshot(), delta_before_fence);
    assert_eq!(
        Arc::as_ptr(delta_cursor.accepted_frame().unwrap()),
        delta_before_frame_ptr
    );
    assert_eq!(
        delta_cursor.entity(initial_entity.id).unwrap(),
        &delta_before_entity
    );
}

#[test]
fn keyframe_and_delta_round_trip_known_unavailable_and_missing_update() {
    let s = session(71);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let slot0 = with_animation(0, g, 1, known(AnimSemantic::Idle, 0, 5, 0, Some(10)));
    let slot1 = with_animation(1, g, 2, actor_unavailable());
    let first = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![slot0.clone(), slot1.clone()], UiSnapshot::none(0)),
        )
        .unwrap();
    cursor.apply(first).unwrap();
    assert_eq!(cursor.entity(slot0.id).unwrap().animation, slot0.animation);
    assert_eq!(
        cursor.entity(slot1.id).unwrap().animation,
        actor_unavailable()
    );

    // Known -> Unavailable on slot 0; slot 1 moves without an animation facet,
    // so its exact Unavailable state must be preserved.
    let mut update0 = EntityUpdate::new(slot0.id);
    update0.animation = Some(hero_unavailable());
    let mut update1 = EntityUpdate::new(slot1.id);
    update1.position = Some(Position::from_raw(9, 0));
    let transition = publisher
        .publish_delta(
            Tick(1),
            Delta {
                updates: vec![update0, update1],
                ..Delta::empty()
            },
        )
        .unwrap();
    let FrameBody::Delta(transition_body) = transition.body() else {
        panic!("expected delta");
    };
    assert_eq!(
        transition_body.updates[0].animation,
        Some(hero_unavailable())
    );
    assert_eq!(transition_body.updates[1].animation, None);
    cursor.apply(transition.clone()).unwrap();
    assert_eq!(
        cursor.entity(slot0.id).unwrap().animation,
        hero_unavailable()
    );
    assert_eq!(
        cursor.entity(slot1.id).unwrap().animation,
        actor_unavailable()
    );
    assert_eq!(
        cursor.entity(slot1.id).unwrap().position,
        Position::from_raw(9, 0)
    );

    let empty = publisher.publish_delta(Tick(2), Delta::empty()).unwrap();
    cursor.apply(empty).unwrap();
    assert_eq!(
        cursor.entity(slot0.id).unwrap().animation,
        hero_unavailable()
    );
    assert_eq!(
        cursor.entity(slot1.id).unwrap().animation,
        actor_unavailable()
    );

    // Reason change is stable delta data and changes the whole payload digest.
    let mut reason_update = EntityUpdate::new(slot0.id);
    reason_update.animation = Some(actor_unavailable());
    let reason_delta = publisher
        .publish_delta(
            Tick(3),
            Delta {
                updates: vec![reason_update],
                ..Delta::empty()
            },
        )
        .unwrap();
    assert_ne!(reason_delta.digest(), transition.digest());
    cursor.apply(reason_delta).unwrap();
    assert_eq!(
        cursor.entity(slot0.id).unwrap().animation,
        actor_unavailable()
    );

    // Back to Known preserves position and other untouched fields.
    let mut back_to_known = EntityUpdate::new(slot0.id);
    back_to_known.animation = Some(known(AnimSemantic::Move, 2, 7, 1, Some(8)));
    cursor
        .apply(
            publisher
                .publish_delta(
                    Tick(4),
                    Delta {
                        updates: vec![back_to_known],
                        ..Delta::empty()
                    },
                )
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        cursor.entity(slot0.id).unwrap().animation,
        known(AnimSemantic::Move, 2, 7, 1, Some(8))
    );
    assert_eq!(
        cursor.entity(slot0.id).unwrap().position,
        Position::from_raw(1, 0)
    );

    let mut known1 = EntityUpdate::new(slot1.id);
    known1.animation = Some(known(AnimSemantic::Idle, 0, 1, 0, Some(30)));
    cursor
        .apply(
            publisher
                .publish_delta(
                    Tick(5),
                    Delta {
                        updates: vec![known1],
                        ..Delta::empty()
                    },
                )
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        cursor.entity(slot1.id).unwrap().animation,
        known(AnimSemantic::Idle, 0, 1, 0, Some(30))
    );
    let mut unavailable1 = EntityUpdate::new(slot1.id);
    unavailable1.animation = Some(actor_unavailable());
    cursor
        .apply(
            publisher
                .publish_delta(
                    Tick(6),
                    Delta {
                        updates: vec![unavailable1],
                        ..Delta::empty()
                    },
                )
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        cursor.entity(slot1.id).unwrap().animation,
        actor_unavailable()
    );

    // Complete keyframe with mixed Known/Unavailable states replaces state.
    let keyframe = publisher
        .publish_keyframe(
            Tick(7),
            Keyframe::new(
                vec![
                    with_animation(0, g, 1, actor_unavailable()),
                    with_animation(1, g, 9, known(AnimSemantic::Attack, 3, 4, 5, Some(6))),
                    with_animation(2, g, 0, hero_unavailable()),
                ],
                UiSnapshot::none(0),
            ),
        )
        .unwrap();
    cursor.apply(keyframe).unwrap();
    assert_eq!(cursor.entity_count(), 3);
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .animation,
        actor_unavailable()
    );
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(1, g))
            .unwrap()
            .animation,
        known(AnimSemantic::Attack, 3, 4, 5, Some(6))
    );
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(2, g))
            .unwrap()
            .animation,
        hero_unavailable()
    );

    // Publisher and cursor reject invalid Known zero-duration updates atomically.
    let before_published = publisher.latest().unwrap().snapshot();
    let before_next_sequence = publisher.next_sequence().unwrap();
    let before_cursor_snapshot = cursor.snapshot();
    let before_cursor_digest = cursor.digest();
    let before_cursor_entity = cursor.entity(slot0.id).unwrap().clone();
    let mut invalid_update = EntityUpdate::new(slot0.id);
    invalid_update.animation = Some(invalid_known_animation());
    assert_eq!(
        publisher
            .publish_delta(
                Tick(8),
                Delta {
                    updates: vec![invalid_update.clone()],
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::InvalidAnimation {
            id: slot0.id,
            reason: "duration_ticks must be non-zero",
        })
    );
    assert_eq!(publisher.latest().unwrap().snapshot(), before_published);
    assert_eq!(publisher.next_sequence().unwrap(), before_next_sequence);

    let bad_delta = Frame {
        header: delta_header(s, g, 9, 8, 8),
        body: FrameBody::Delta(Delta {
            updates: vec![invalid_update],
            ..Delta::empty()
        }),
    }
    .seal();
    assert!(matches!(
        cursor.apply(bad_delta).unwrap_err(),
        CursorError::Protocol(ProtocolError::InvalidAnimation { .. })
    ));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), before_cursor_snapshot);
    assert_eq!(cursor.digest(), before_cursor_digest);
    assert_eq!(cursor.entity(slot0.id).unwrap(), &before_cursor_entity);
}

#[test]
fn projection_reconciles_known_and_unavailable_without_idle_fallback() {
    let s = session(72);
    let g = generation(1);
    let mut adapter = ProjectionAdapter::<u64>::new(g);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let mut view = AnimationView {
        entities: vec![
            (
                1,
                projected_with(1, known(AnimSemantic::Idle, 0, 5, 0, Some(30))),
            ),
            (2, projected_with(2, actor_unavailable())),
        ],
        ui: None,
    };
    let first = adapter
        .reconcile_and_publish(&mut publisher, Tick(0), &view)
        .unwrap();
    let FrameBody::Keyframe(first_keyframe) = first.body() else {
        panic!("expected initial keyframe");
    };
    assert_eq!(
        first_keyframe.entities[0].animation,
        known(AnimSemantic::Idle, 0, 5, 0, Some(30))
    );
    assert_eq!(first_keyframe.entities[1].animation, actor_unavailable());
    assert_ne!(
        first_keyframe.entities[1].animation,
        known(AnimSemantic::Idle, 0, 5, 0, Some(30)),
        "unavailable source state must never project as known idle"
    );
    cursor.apply(first).unwrap();

    // Known -> Unavailable changes exactly the animation facet.
    view.entities[0].1.animation = hero_unavailable();
    let to_unavailable = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    let FrameBody::Delta(to_unavailable_delta) = to_unavailable.body() else {
        panic!("expected delta");
    };
    assert_eq!(to_unavailable_delta.updates.len(), 1);
    assert_eq!(
        to_unavailable_delta.updates[0].animation,
        Some(hero_unavailable())
    );
    assert_eq!(to_unavailable_delta.updates[0].position, None);
    assert_eq!(to_unavailable_delta.updates[0].facing, None);
    assert_eq!(to_unavailable_delta.updates[0].appearance, None);
    cursor.apply(to_unavailable).unwrap();
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .animation,
        hero_unavailable()
    );
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(1, g))
            .unwrap()
            .animation,
        actor_unavailable()
    );

    // Unchanged view publishes an empty delta; nothing falls back.
    let unchanged = adapter
        .reconcile_and_publish(&mut publisher, Tick(2), &view)
        .unwrap();
    let FrameBody::Delta(unchanged_delta) = unchanged.body() else {
        panic!("expected delta");
    };
    assert!(unchanged_delta.is_empty());
    cursor.apply(unchanged).unwrap();
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .animation,
        hero_unavailable()
    );

    // Reason change and Unavailable -> Known for the other entity both project.
    view.entities[0].1.animation = actor_unavailable();
    view.entities[1].1.animation = known(AnimSemantic::Move, 1, 3, 0, Some(12));
    let changed = adapter
        .reconcile_and_publish(&mut publisher, Tick(3), &view)
        .unwrap();
    let FrameBody::Delta(changed_delta) = changed.body() else {
        panic!("expected delta");
    };
    assert_eq!(changed_delta.updates.len(), 2);
    assert_eq!(
        changed_delta.updates[0].animation,
        Some(actor_unavailable())
    );
    assert_eq!(
        changed_delta.updates[1].animation,
        Some(known(AnimSemantic::Move, 1, 3, 0, Some(12)))
    );
    cursor.apply(changed).unwrap();

    // Invalid Known duration is rejected without mutating adapter or publisher.
    let published_before = publisher.latest().unwrap().snapshot();
    view.entities[0].1.animation = invalid_known_animation();
    assert_eq!(
        adapter
            .reconcile_and_publish(&mut publisher, Tick(4), &view)
            .unwrap_err(),
        d2s_client_api::ProjectionPublishError::Projection(ProjectionError::InvalidAnimation)
    );
    assert_eq!(publisher.latest().unwrap().snapshot(), published_before);

    // Resync keyframe carries exact known/unavailable states.
    view.entities[0].1.animation = actor_unavailable();
    let resync = adapter
        .resync_and_publish(&mut publisher, Tick(4), &view)
        .unwrap();
    let FrameBody::Keyframe(resync_keyframe) = resync.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(resync_keyframe.entities[0].animation, actor_unavailable());
    assert_eq!(
        resync_keyframe.entities[1].animation,
        known(AnimSemantic::Move, 1, 3, 0, Some(12))
    );
}

#[test]
fn payload_digest_vectors_and_held_arc_stay_stable_across_reason_changes() {
    let s = session(9);
    let g = generation(4);
    let empty_delta = Frame {
        header: FrameHeader {
            schema: 3,
            snapshot: snap(s, g, 12),
            base: Some(snap(s, g, 11)),
            tick: Tick(8),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Delta(Delta::empty()),
    };
    assert_eq!(
        empty_delta.payload_digest().to_hex(),
        "b0ac0bdf42bc8ee2b86a1064e8d1cd1533a2a126a2f7133e4c8cc29b910c1fee"
    );
    assert_ne!(
        empty_delta.payload_digest().to_hex(),
        "8f8533adda07ac5dd53eb50bbdadf3f1b5820a0811a2d980f2068399565346c5",
        "v3 must intentionally not reuse the v2 body digest"
    );
    assert_eq!(
        empty_delta.payload_digest(),
        empty_delta.clone().payload_digest()
    );

    let make_keyframe = |animation: ClientAnimation| Frame {
        header: FrameHeader {
            schema: 3,
            snapshot: snap(s, g, 1),
            base: None,
            tick: Tick(0),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Keyframe(Keyframe::new(
            vec![PresentationEntity {
                id: PresentationEntityId::new(0, g),
                position: Position::from_raw(1, 2),
                facing: Facing::EAST,
                animation,
                appearance: d2s_client_api::Appearance::new(VisualId(4), 1),
            }],
            UiSnapshot::none(0),
        )),
    };
    let known_frame = make_keyframe(known(AnimSemantic::Idle, 0, 1, 0, Some(30)));
    let hero_frame = make_keyframe(hero_unavailable());
    let actor_frame = make_keyframe(actor_unavailable());
    assert_eq!(
        known_frame.payload_digest().to_hex(),
        "9375672c38adb7a0996e7f53465f3b4dd91590cc904a7cc8c3c9d170ef7d367a"
    );
    assert_eq!(
        hero_frame.payload_digest().to_hex(),
        "ecd12d88f26787e925ea732106678a27df1d0591ea73a40d3a71db8ec88355be"
    );
    assert_eq!(
        actor_frame.payload_digest().to_hex(),
        "9b6c55f8face306b13cbd700e285c14921796a6ea949a6b5dabf24eab62960a7"
    );
    assert_ne!(
        known_frame.payload_digest().to_hex(),
        "67503007883afc47a3ba8e8c238a9bbe7166d096354c10e8c0c981f9d83bed4e"
    );
    assert_ne!(known_frame.payload_digest(), hero_frame.payload_digest());
    assert_ne!(hero_frame.payload_digest(), actor_frame.payload_digest());
    assert_eq!(
        known_frame.payload_digest(),
        known_frame.clone().payload_digest()
    );
    assert_eq!(
        known_frame.clone().seal().digest(),
        known_frame.payload_digest()
    );
    let mut schema_2_frame = known_frame.clone();
    schema_2_frame.header.schema = 2;
    assert_ne!(
        schema_2_frame.payload_digest(),
        known_frame.payload_digest()
    );

    let make_delta = |animation: ClientAnimation| {
        let mut update = EntityUpdate::new(PresentationEntityId::new(0, g));
        update.animation = Some(animation);
        Frame {
            header: FrameHeader {
                schema: 3,
                snapshot: snap(s, g, 2),
                base: Some(snap(s, g, 1)),
                tick: Tick(1),
                tick_duration: CANONICAL_TICK_DURATION,
            },
            body: FrameBody::Delta(Delta {
                updates: vec![update],
                ..Delta::empty()
            }),
        }
    };
    let known_delta = make_delta(known(AnimSemantic::Move, 1, 2, 3, None));
    let unavailable_delta = make_delta(actor_unavailable());
    assert_eq!(
        known_delta.payload_digest().to_hex(),
        "08062260ebf9d16b886b176012082d60c99e21fad55f180a28a90aa4ba8900ad"
    );
    assert_eq!(
        unavailable_delta.payload_digest().to_hex(),
        "33a914384d46ff8867984740d67d9c8a25f9c1e216138593c0f93aab19b14946"
    );
    assert_ne!(
        known_delta.payload_digest().to_hex(),
        "0e5fb42ecf027ee4fc55718a9123e37b6594c876e261151f3f4b02970b69b218"
    );
    assert_ne!(
        known_delta.payload_digest(),
        unavailable_delta.payload_digest()
    );

    // Reader-held immutable Arc stays exact when producer history evicts it
    // and the live reason changes.
    let s = session(73);
    let g = generation(1);
    let mut publisher = FramePublisher::with_capacity(s, g, 4).unwrap();
    let mut cursor = FrameCursor::new();
    let initial_entity = with_animation(0, g, 1, hero_unavailable());
    let initial = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![initial_entity.clone()], UiSnapshot::none(0)),
        )
        .unwrap();
    let held = initial.clone();
    let held_digest = held.digest();
    let held_ptr = Arc::as_ptr(&held);
    let receipt = cursor.apply(initial.clone()).unwrap();
    assert_eq!(receipt.outcome, ApplyOutcome::KeyframeApplied);
    assert_eq!(Arc::as_ptr(&receipt.frame), held_ptr);

    let mut reason_update = EntityUpdate::new(initial_entity.id);
    reason_update.animation = Some(actor_unavailable());
    let changed = publisher
        .publish_delta(
            Tick(1),
            Delta {
                updates: vec![reason_update],
                ..Delta::empty()
            },
        )
        .unwrap();
    assert_ne!(changed.digest(), held_digest);
    cursor.apply(changed).unwrap();
    for tick in 2..6u64 {
        let frame = publisher.publish_delta(Tick(tick), Delta::empty()).unwrap();
        cursor.apply(frame).unwrap();
    }
    assert_eq!(Arc::as_ptr(&held), held_ptr);
    assert_eq!(held.digest(), held_digest);
    assert_eq!(Arc::as_ptr(&receipt.frame), held_ptr);
    assert_eq!(receipt.frame.digest(), held_digest);
    assert_eq!(receipt.snapshot(), snap(s, g, 1));
    let FrameBody::Keyframe(held_keyframe) = held.body() else {
        panic!("expected held keyframe");
    };
    assert_eq!(held_keyframe.entities[0].animation, hero_unavailable());
    assert_eq!(
        cursor.entity(initial_entity.id).unwrap().animation,
        actor_unavailable()
    );

    let before_snapshot = cursor.snapshot();
    let before_digest = cursor.digest();
    let before_entity = cursor.entity(initial_entity.id).unwrap().clone();
    assert_eq!(
        cursor.apply(held.clone()).unwrap_err(),
        CursorError::StaleFrame {
            snapshot: snap(s, g, 1),
            accepted: before_snapshot.unwrap(),
        }
    );
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert_eq!(cursor.digest(), before_digest);
    assert_eq!(cursor.entity(initial_entity.id).unwrap(), &before_entity);
}

#[test]
fn checkpoints_round_trip_animation_availability_and_reject_invalid_atomically() {
    let s = session(74);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let slot0 = with_animation(0, g, 1, actor_unavailable());
    let slot1 = with_animation(1, g, 2, known(AnimSemantic::Idle, 0, 3, 0, Some(10)));
    publisher
        .publish_keyframe(
            Tick(10),
            Keyframe::new(vec![slot0.clone(), slot1.clone()], UiSnapshot::none(0)),
        )
        .unwrap();
    let checkpoint = publisher.checkpoint().unwrap();
    assert_eq!(checkpoint.session, s);
    assert_eq!(checkpoint.generation, g);
    assert_eq!(checkpoint.snapshot, snap(s, g, 1));
    assert_eq!(checkpoint.tick, Tick(10));
    assert_eq!(checkpoint.ui, UiSnapshot::none(0));
    assert_eq!(checkpoint.entities, vec![slot0.clone(), slot1.clone()]);
    assert_eq!(checkpoint.used_slots, vec![0, 1]);
    assert_eq!(checkpoint.max_used_slot, Some(1));
    assert_eq!(checkpoint.routine_next_keyframe_tick, Some(Tick(310)));
    checkpoint.validate().unwrap();
    assert_eq!(checkpoint.entities[0].animation, actor_unavailable());
    let restored_publisher = FramePublisher::restore(checkpoint.clone(), 4).unwrap();
    assert_eq!(
        restored_publisher.checkpoint().unwrap(),
        checkpoint,
        "checkpoint fields preserve exact Known/Unavailable states"
    );
    let boundary = ResumeBoundary::from_checkpoint(&checkpoint).unwrap();
    assert_eq!(boundary.entities, vec![slot0.clone(), slot1.clone()]);

    let mut cursor = FrameCursor::new();
    cursor.resume_from_checkpoint(&checkpoint).unwrap();
    assert_eq!(cursor.active_session(), Some(s));
    assert_eq!(cursor.fence_snapshot(), Some(snap(s, g, 1)));
    assert!(cursor.needs_keyframe());
    assert_eq!(cursor.snapshot(), None);
    let resumed_keyframe = Frame {
        header: keyframe_header(s, g, 2, 11),
        body: FrameBody::Keyframe(Keyframe::new(
            vec![
                with_animation(0, g, 1, actor_unavailable()),
                with_animation(1, g, 2, hero_unavailable()),
            ],
            UiSnapshot::none(0),
        )),
    }
    .seal();
    cursor.apply(resumed_keyframe).unwrap();
    assert_eq!(cursor.snapshot(), Some(snap(s, g, 2)));
    assert_eq!(
        cursor.entity(slot1.id).unwrap().animation,
        hero_unavailable()
    );

    // Combined publisher/projection checkpoint preserves availability through
    // restore, resync and cursor resume.
    let s2 = session(75);
    let g2 = generation(2);
    let mut adapter = ProjectionAdapter::<u64>::new(g2);
    let mut publisher2 = FramePublisher::new(s2, g2);
    let view = AnimationView {
        entities: vec![
            (1, projected_with(4, actor_unavailable())),
            (
                2,
                projected_with(5, known(AnimSemantic::Idle, 0, 2, 0, Some(8))),
            ),
        ],
        ui: None,
    };
    adapter
        .reconcile_and_publish(&mut publisher2, Tick(10), &view)
        .unwrap();
    let pub_checkpoint = publisher2.checkpoint().unwrap();
    let proj_checkpoint: ProjectionCheckpoint<u64> = adapter.checkpoint();
    assert_eq!(
        proj_checkpoint.presentation[0].animation,
        actor_unavailable()
    );
    proj_checkpoint.validate().unwrap();
    let restored_projection = ProjectionAdapter::<u64>::restore(proj_checkpoint.clone()).unwrap();
    assert_eq!(restored_projection.checkpoint(), proj_checkpoint);
    let combined =
        PresentationResumeCheckpoint::new(pub_checkpoint.clone(), proj_checkpoint.clone()).unwrap();
    let restored_combined = combined.clone();
    let (mut restored_pub, mut restored_adapter) = combined.restore(4).unwrap();
    let mut resumed_cursor = FrameCursor::new();
    restored_combined
        .resume_cursor(&mut resumed_cursor)
        .unwrap();
    let resynced = restored_adapter
        .resync_and_publish(&mut restored_pub, Tick(11), &view)
        .unwrap();
    let FrameBody::Keyframe(resynced_keyframe) = resynced.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(resynced_keyframe.entities[0].animation, actor_unavailable());
    assert_eq!(
        resynced_keyframe.entities[1].animation,
        known(AnimSemantic::Idle, 0, 2, 0, Some(8))
    );
    resumed_cursor.apply(resynced).unwrap();
    assert_eq!(
        resumed_cursor
            .entity(PresentationEntityId::new(0, g2))
            .unwrap()
            .animation,
        actor_unavailable()
    );

    // Invalid Known zero-duration checkpoint is rejected before cursor mutation.
    let before_snapshot = cursor.snapshot();
    let before_digest = cursor.digest();
    let before_fence = cursor.fence_snapshot();
    let before_session = cursor.active_session();
    let before_frame_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_entity = cursor.entity(slot0.id).unwrap().clone();
    assert!(!cursor.needs_keyframe());
    let mut bad_publisher_cp = checkpoint.clone();
    bad_publisher_cp.entities[0].animation = invalid_known_animation();
    assert_eq!(
        bad_publisher_cp.validate().unwrap_err(),
        PublishError::Protocol(ProtocolError::InvalidAnimation {
            id: slot0.id,
            reason: "duration_ticks must be non-zero",
        })
    );
    assert!(ResumeBoundary::from_checkpoint(&bad_publisher_cp).is_err());
    assert!(FramePublisher::restore(bad_publisher_cp.clone(), 4).is_err());
    assert!(cursor.resume_from_checkpoint(&bad_publisher_cp).is_err());
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert_eq!(cursor.digest(), before_digest);
    assert_eq!(cursor.fence_snapshot(), before_fence);
    assert_eq!(cursor.active_session(), before_session);
    assert_eq!(
        Arc::as_ptr(cursor.accepted_frame().unwrap()),
        before_frame_ptr
    );
    assert_eq!(cursor.entity(slot0.id).unwrap(), &before_entity);
    assert!(!cursor.needs_keyframe());

    let mut bad_projection_cp = proj_checkpoint.clone();
    bad_projection_cp.presentation[0].animation = invalid_known_animation();
    assert_eq!(
        bad_projection_cp.validate().unwrap_err(),
        ProjectionError::InvalidAnimation
    );
    assert!(ProjectionAdapter::<u64>::restore(bad_projection_cp.clone()).is_err());
    assert!(PresentationResumeCheckpoint::new(pub_checkpoint, bad_projection_cp).is_err());
    // Sanity: mixed availability is valid through every public boundary.
    PublisherCheckpoint::validate(&checkpoint).unwrap();
    ProjectionCheckpoint::validate(&proj_checkpoint).unwrap();
}
