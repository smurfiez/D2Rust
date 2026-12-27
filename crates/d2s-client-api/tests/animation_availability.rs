mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, AnimationCodecError, AnimationUnavailable, ApplyOutcome,
    CANONICAL_TICK_DURATION, ClientAnimation, ClientTimedAttackState, CursorError, Delta,
    EntityUpdate, FRAME_SCHEMA_VERSION, Facing, Frame, FrameBody, FrameCursor, FrameHeader,
    FramePublisher, GenerationId, Keyframe, MAX_TIMED_ATTACK_CLOCK_UNITS, Position,
    PresentationEntity, PresentationEntityId, PresentationResumeCheckpoint, ProjectedEntity,
    ProjectionAdapter, ProjectionCheckpoint, ProjectionError, ProtocolError, PublishError,
    PublisherCheckpoint, ReadOnlyProjectionView, ResumeBoundary,
    TIMED_ATTACK_CLOCK_UNITS_PER_SECOND, Tick, TimedAttackError, TimedAttackFrameRate,
    TimedAttackMode, UiSnapshot, VisualId,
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

fn attack_rate(numerator: u32, denominator: u32) -> TimedAttackFrameRate {
    TimedAttackFrameRate::new(numerator, denominator).expect("valid reduced attack frame rate")
}

fn a1_state(action_clock_units: i64) -> ClientTimedAttackState {
    ClientTimedAttackState::new(
        TimedAttackMode::A1,
        attack_rate(25, 1),
        10,
        7,
        action_clock_units,
    )
    .expect("valid A1 source attack state")
}

fn a2_state(action_clock_units: i64) -> ClientTimedAttackState {
    ClientTimedAttackState::new(
        TimedAttackMode::A2,
        attack_rate(25, 1),
        15,
        8,
        action_clock_units,
    )
    .expect("valid A2 source attack state")
}

fn timed_animation(state: ClientTimedAttackState) -> ClientAnimation {
    ClientAnimation::TimedAttack(state)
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
        ClientAnimation::timed_attack(a1_state(9000)),
        ClientAnimation::timed_attack(a2_state(10000)),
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
        ClientAnimation::decode_canonical(&[4, 0]),
        Err(AnimationCodecError::UnknownAvailabilityTag(4))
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
fn frame_schema_v5_rejects_v4_keyframe_and_delta_atomically() {
    assert_eq!(FRAME_SCHEMA_VERSION, 5);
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
    assert_eq!(initial.header().schema, 5);

    let before_snapshot = cursor.snapshot();
    let before_digest = cursor.digest();
    let before_fence = cursor.fence_snapshot();
    let before_session = cursor.active_session();
    let before_frame_ptr = Arc::as_ptr(cursor.accepted_frame().unwrap());
    let before_entity = cursor.entity(initial_entity.id).unwrap().clone();
    assert!(!cursor.needs_keyframe());

    let mut v4_header = keyframe_header(s, g, 2, 1);
    v4_header.schema = 4;
    let v4_keyframe = Frame {
        header: v4_header,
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
        d2s_client_api::validate_header_shape(&v4_header, true),
        Err(ProtocolError::UnsupportedFrameSchema {
            found: 4,
            expected: 5
        })
    );
    assert_eq!(
        cursor.apply(v4_keyframe.clone()).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 4,
            expected: 5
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
        fresh.apply(v4_keyframe).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 4,
            expected: 5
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
    let mut v4_delta_header = delta_header(s, g, 2, 1, 1);
    v4_delta_header.schema = 4;
    let mut update = EntityUpdate::new(initial_entity.id);
    update.animation = Some(hero_unavailable());
    let v4_delta = Frame {
        header: v4_delta_header,
        body: FrameBody::Delta(Delta {
            updates: vec![update],
            ..Delta::empty()
        }),
    }
    .seal();
    assert_eq!(
        d2s_client_api::validate_header_shape(&v4_delta_header, false),
        Err(ProtocolError::UnsupportedFrameSchema {
            found: 4,
            expected: 5
        })
    );
    assert_eq!(
        delta_cursor.apply(v4_delta).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema {
            found: 4,
            expected: 5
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
            schema: 4,
            snapshot: snap(s, g, 12),
            base: Some(snap(s, g, 11)),
            tick: Tick(8),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Delta(Delta::empty()),
    };
    assert_eq!(
        empty_delta.payload_digest().to_hex(),
        "2df812c4c9321aaa8b070c91da52e441eb188edf764b7f75fa0fe361eac3e8f1"
    );
    assert_ne!(
        empty_delta.payload_digest().to_hex(),
        "b0ac0bdf42bc8ee2b86a1064e8d1cd1533a2a126a2f7133e4c8cc29b910c1fee",
        "v4 must intentionally not reuse the v3 body digest"
    );
    assert_eq!(
        empty_delta.payload_digest(),
        empty_delta.clone().payload_digest()
    );

    let make_keyframe = |animation: ClientAnimation| Frame {
        header: FrameHeader {
            schema: 4,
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
        "3a5f4fbb7c1f780f467baf47e4fbb94f814560434b91a23ef6b164eccfc354d9"
    );
    assert_eq!(
        hero_frame.payload_digest().to_hex(),
        "cd6f1cb4cbfa0ab493df4f40fe5db0a7562540bce4fa54aa793755e5d4481f02"
    );
    assert_eq!(
        actor_frame.payload_digest().to_hex(),
        "ec191bbb7a93dec36f7b692c907c4c79e7384422697bbadf0bf9f318500fefb9"
    );
    assert_ne!(
        known_frame.payload_digest().to_hex(),
        "9375672c38adb7a0996e7f53465f3b4dd91590cc904a7cc8c3c9d170ef7d367a",
        "v4 must intentionally not reuse the v3 body digest"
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
    let mut schema_3_frame = known_frame.clone();
    schema_3_frame.header.schema = 3;
    assert_ne!(
        schema_3_frame.payload_digest(),
        known_frame.payload_digest()
    );

    let make_delta = |animation: ClientAnimation| {
        let mut update = EntityUpdate::new(PresentationEntityId::new(0, g));
        update.animation = Some(animation);
        Frame {
            header: FrameHeader {
                schema: 4,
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
        "1ee92b57ffb4373202f26b22452126331281e5b3748caa61793f36f33b9d0fca"
    );
    assert_eq!(
        unavailable_delta.payload_digest().to_hex(),
        "17adccfb938c0f113a6399feea6d037eac8aab63002d05efabb669492fcfa84f"
    );
    assert_ne!(
        known_delta.payload_digest().to_hex(),
        "08062260ebf9d16b886b176012082d60c99e21fad55f180a28a90aa4ba8900ad",
        "v4 must intentionally not reuse the v3 body digest"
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

#[allow(clippy::too_many_arguments)]
fn raw_timed_attack_bytes(
    mode: u8,
    clock_domain: u8,
    numerator: u32,
    denominator: u32,
    action_clock_units: i64,
    frame: u32,
    frames_per_direction: u32,
    event_frame: u32,
    event_flag: u8,
) -> Vec<u8> {
    let mut bytes = vec![2, mode, clock_domain];
    bytes.extend_from_slice(&numerator.to_le_bytes());
    bytes.extend_from_slice(&denominator.to_le_bytes());
    bytes.extend_from_slice(&action_clock_units.to_le_bytes());
    bytes.extend_from_slice(&frame.to_le_bytes());
    bytes.extend_from_slice(&frames_per_direction.to_le_bytes());
    bytes.extend_from_slice(&event_frame.to_le_bytes());
    bytes.push(event_flag);
    bytes
}

fn timed_keyframe(generation_id: GenerationId, state: ClientTimedAttackState) -> Frame {
    Frame {
        header: FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: snap(session(80), generation_id, 1),
            base: None,
            tick: Tick(0),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(0, generation_id, 1, timed_animation(state))],
            UiSnapshot::none(0),
        )),
    }
}

#[test]
fn timed_attack_types_validate_exact_source_derivation_and_bounds() {
    assert_eq!(TIMED_ATTACK_CLOCK_UNITS_PER_SECOND, 30_000);
    assert_eq!(MAX_TIMED_ATTACK_CLOCK_UNITS, 9_007_199_254_740_991);
    let rate = attack_rate(25, 1);
    assert_eq!(
        TimedAttackFrameRate::new(0, 1),
        Err(TimedAttackError::ZeroFpsNumerator)
    );
    assert_eq!(
        TimedAttackFrameRate::new(25, 0),
        Err(TimedAttackError::ZeroFpsDenominator)
    );
    assert_eq!(
        TimedAttackFrameRate::new(50, 2),
        Err(TimedAttackError::NonReducedFrameRate {
            numerator: 50,
            denominator: 2
        })
    );
    assert_eq!(
        TimedAttackFrameRate::new(25, 5),
        Err(TimedAttackError::NonReducedFrameRate {
            numerator: 25,
            denominator: 5
        })
    );
    assert_eq!(
        TimedAttackMode::from_discriminant(0),
        Ok(TimedAttackMode::A1)
    );
    assert_eq!(
        TimedAttackMode::from_discriminant(1),
        Ok(TimedAttackMode::A2)
    );
    assert_eq!(
        TimedAttackMode::from_discriminant(2),
        Err(AnimationCodecError::UnknownTimedAttackMode(2))
    );
    assert_eq!(TimedAttackMode::A1.discriminant(), 0);
    assert_eq!(TimedAttackMode::A2.discriminant(), 1);

    // Fallen1 A1: 10 frames at 25 fps, event frame 7. Uncooled clocks reach the
    // event threshold (7 * 30000 / 25 = 8400 units) at 9000/tick 9 and
    // completion (10 * 30000 / 25 = 12000 units) at tick 12.
    assert_eq!(rate.derived_frame(10, 0).unwrap(), 0);
    assert_eq!(rate.derived_frame(10, 1_000).unwrap(), 0);
    assert_eq!(rate.derived_frame(10, 8_399).unwrap(), 6);
    assert_eq!(rate.derived_frame(10, 8_400).unwrap(), 7);
    assert_eq!(rate.derived_frame(10, 9_000).unwrap(), 7);
    assert_eq!(rate.derived_frame(10, 11_999).unwrap(), 9);
    assert_eq!(rate.derived_frame(10, 12_000).unwrap(), 9);
    assert_eq!(
        rate.derived_frame(10, MAX_TIMED_ATTACK_CLOCK_UNITS)
            .unwrap(),
        9
    );
    // A2: 15 frames at 25 fps, event frame 8. Event threshold is 9600 units
    // (first reached on an uncooled tick at 10000/tick 10), completion 18000.
    assert_eq!(rate.derived_frame(15, 9_599).unwrap(), 7);
    assert_eq!(rate.derived_frame(15, 9_600).unwrap(), 8);
    assert_eq!(rate.derived_frame(15, 10_000).unwrap(), 8);
    assert_eq!(rate.derived_frame(15, 17_999).unwrap(), 14);
    assert_eq!(rate.derived_frame(15, 18_000).unwrap(), 14);
    assert_eq!(
        rate.derived_frame(15, MAX_TIMED_ATTACK_CLOCK_UNITS)
            .unwrap(),
        14
    );
    // Chilled source clock advances in exact sub-tick increments (for a -50%
    // slow, 500 units/tick): frames follow the exact clock, not a fixed tick
    // duration. 9500 units at 25 fps -> floor(7.9166) = 7.
    assert_eq!(rate.derived_frame(10, 9_500).unwrap(), 7);
    assert_eq!(rate.derived_frame(10, 10_000).unwrap(), 8);
    assert_eq!(rate.derived_frame(10, 10_500).unwrap(), 8);
    assert_eq!(
        rate.derived_frame(0, 9_000),
        Err(TimedAttackError::ZeroFramesPerDirection)
    );
    assert_eq!(
        rate.derived_frame(10, -1),
        Err(TimedAttackError::ActionClockNegative { units: -1 })
    );
    assert_eq!(
        rate.derived_frame(10, MAX_TIMED_ATTACK_CLOCK_UNITS + 1),
        Err(TimedAttackError::ActionClockOutOfRange {
            units: MAX_TIMED_ATTACK_CLOCK_UNITS + 1
        })
    );

    // Constructor-derived source states.
    let a1_zero = a1_state(0);
    assert_eq!(a1_zero.frame, 0);
    assert!(!a1_zero.event_fired);
    let a1_pre_event = a1_state(8_000);
    assert_eq!((a1_pre_event.frame, a1_pre_event.event_fired), (6, false));
    let a1_event = a1_state(9_000);
    assert_eq!((a1_event.frame, a1_event.event_fired), (7, true));
    let a1_last = a1_state(11_000);
    assert_eq!((a1_last.frame, a1_last.event_fired), (9, true));
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A1, rate, 10, 7, 12_000),
        Err(TimedAttackError::ActionClockPastCompletion { units: 12_000 })
    );
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A1, rate, 10, 7, -1),
        Err(TimedAttackError::ActionClockNegative { units: -1 })
    );
    assert_eq!(
        ClientTimedAttackState::new(
            TimedAttackMode::A1,
            rate,
            10,
            7,
            MAX_TIMED_ATTACK_CLOCK_UNITS + 1
        ),
        Err(TimedAttackError::ActionClockOutOfRange {
            units: MAX_TIMED_ATTACK_CLOCK_UNITS + 1
        })
    );
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A1, rate, 0, 0, 1_000),
        Err(TimedAttackError::ZeroFramesPerDirection)
    );
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A1, rate, 10, 10, 1_000),
        Err(TimedAttackError::EventFrameOutOfRange {
            event_frame: 10,
            frames_per_direction: 10
        })
    );
    let a2_pre_event = a2_state(9_000);
    assert_eq!((a2_pre_event.frame, a2_pre_event.event_fired), (7, false));
    let a2_event = a2_state(10_000);
    assert_eq!((a2_event.frame, a2_event.event_fired), (8, true));
    let a2_last = a2_state(17_000);
    assert_eq!((a2_last.frame, a2_last.event_fired), (14, true));
    assert_eq!(
        ClientTimedAttackState::new(TimedAttackMode::A2, rate, 15, 8, 18_000),
        Err(TimedAttackError::ActionClockPastCompletion { units: 18_000 })
    );

    // Public raw fields are revalidated exhaustively: every independent
    // invariant failure has a typed error instead of a silent clamp/default.
    let mut bad = a1_event;
    bad.frame_rate = TimedAttackFrameRate {
        numerator: 50,
        denominator: 2,
    };
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::NonReducedFrameRate {
            numerator: 50,
            denominator: 2
        })
    );
    let mut bad = a1_event;
    bad.frame_rate = TimedAttackFrameRate {
        numerator: 0,
        denominator: 1,
    };
    assert_eq!(bad.validate(), Err(TimedAttackError::ZeroFpsNumerator));
    let mut bad = a1_event;
    bad.frames_per_direction = 0;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::ZeroFramesPerDirection)
    );
    let mut bad = a1_event;
    bad.event_frame = 10;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::EventFrameOutOfRange {
            event_frame: 10,
            frames_per_direction: 10
        })
    );
    let mut bad = a1_event;
    bad.frame = 10;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::FrameOutOfRange {
            frame: 10,
            frames_per_direction: 10
        })
    );
    let mut bad = a1_event;
    bad.action_clock_units = -1;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::ActionClockNegative { units: -1 })
    );
    let mut bad = a1_event;
    bad.action_clock_units = MAX_TIMED_ATTACK_CLOCK_UNITS + 1;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::ActionClockOutOfRange {
            units: MAX_TIMED_ATTACK_CLOCK_UNITS + 1
        })
    );
    let mut bad = a1_event;
    bad.action_clock_units = 12_000;
    bad.frame = 9;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::ActionClockPastCompletion { units: 12_000 })
    );
    let mut bad = a1_event;
    bad.frame = 6;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::FrameMismatch {
            found: 6,
            expected: 7
        })
    );
    let mut bad = a1_event;
    bad.event_fired = false;
    assert_eq!(
        bad.validate(),
        Err(TimedAttackError::EventFlagMismatch {
            event_fired: false,
            expected: true
        })
    );
    assert_eq!(a1_state(9_000).validate(), Ok(()));
    assert_eq!(a2_state(10_000).validate(), Ok(()));
}

#[test]
fn timed_attack_codec_round_trips_and_rejects_unknown_or_invalid_bytes() {
    let a1 = ClientAnimation::timed_attack(a1_state(9_000));
    let a2 = ClientAnimation::timed_attack(a2_state(10_000));
    for animation in [a1, a2] {
        let mut bytes = Vec::new();
        animation.encode_canonical(&mut bytes);
        assert_eq!(bytes[0], 2);
        assert_eq!(bytes[2], 0, "explicit 30,000-units/second clock domain");
        assert_eq!(ClientAnimation::decode_canonical(&bytes), Ok(animation));
    }
    let valid = raw_timed_attack_bytes(0, 0, 25, 1, 9_000, 7, 10, 7, 1);
    assert_eq!(
        ClientAnimation::decode_canonical(&valid),
        Ok(ClientAnimation::timed_attack(a1_state(9_000)))
    );
    let mut bad = valid.clone();
    bad[1] = 2;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad),
        Err(AnimationCodecError::UnknownTimedAttackMode(2))
    );
    let mut bad = valid.clone();
    bad[2] = 1;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad),
        Err(AnimationCodecError::UnknownTimedAttackClockDomain(1))
    );
    let mut bad = valid.clone();
    *bad.last_mut().unwrap() = 2;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad),
        Err(AnimationCodecError::InvalidTimedAttackEventFlag(2))
    );
    for (index, value) in [
        raw_timed_attack_bytes(0, 0, 0, 1, 9_000, 7, 10, 7, 1),
        raw_timed_attack_bytes(0, 0, 50, 2, 9_000, 7, 10, 7, 1),
        raw_timed_attack_bytes(0, 0, 25, 1, 9_000, 7, 0, 0, 0),
        raw_timed_attack_bytes(0, 0, 25, 1, 9_000, 7, 10, 10, 1),
        raw_timed_attack_bytes(0, 0, 25, 1, 9_000, 6, 10, 7, 1),
        raw_timed_attack_bytes(0, 0, 25, 1, 9_000, 7, 10, 7, 0),
        raw_timed_attack_bytes(0, 0, 25, 1, -1, 0, 10, 7, 0),
        raw_timed_attack_bytes(0, 0, 25, 1, 12_000, 9, 10, 7, 1),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            matches!(
                ClientAnimation::decode_canonical(&value),
                Err(AnimationCodecError::InvalidTimedAttack(_))
            ),
            "invalid timed state case {index} must be rejected"
        );
    }
    let mut truncated = valid.clone();
    truncated.pop();
    assert_eq!(
        ClientAnimation::decode_canonical(&truncated),
        Err(AnimationCodecError::Truncated)
    );
    let mut trailing = valid;
    trailing.push(0);
    assert_eq!(
        ClientAnimation::decode_canonical(&trailing),
        Err(AnimationCodecError::TrailingBytes)
    );
}

#[test]
fn timed_attack_digest_covers_every_mode_clock_frame_and_event_field() {
    let g = generation(1);
    let base_state = a1_state(9_000);
    let base = timed_keyframe(g, base_state);
    assert_eq!(base.payload_digest(), base.clone().payload_digest());
    assert_eq!(base.header.schema, FRAME_SCHEMA_VERSION);

    let mut variants = Vec::new();
    let mut state = base_state;
    state.mode = TimedAttackMode::A2;
    variants.push(("mode", state));
    let mut state = base_state;
    state.frame_rate.numerator = 50;
    variants.push(("fps numerator", state));
    let mut state = base_state;
    state.frame_rate.denominator = 2;
    variants.push(("fps denominator", state));
    let mut state = base_state;
    state.action_clock_units = 10_000;
    variants.push(("action clock", state));
    let mut state = base_state;
    state.frame = 8;
    variants.push(("frame", state));
    let mut state = base_state;
    state.frames_per_direction = 11;
    variants.push(("frames per direction", state));
    let mut state = base_state;
    state.event_frame = 8;
    variants.push(("event frame", state));
    let mut state = base_state;
    state.event_fired = false;
    variants.push(("event fired", state));
    for (name, state) in variants {
        let digest = timed_keyframe(g, state).payload_digest();
        assert_ne!(
            digest,
            base.payload_digest(),
            "digest must cover timed attack {name}"
        );
    }
    let unavailable = Frame {
        header: base.header,
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(0, g, 1, actor_unavailable())],
            UiSnapshot::none(0),
        )),
    };
    let known = Frame {
        header: base.header,
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(
                0,
                g,
                1,
                known(AnimSemantic::Attack, 0, 1, 0, None),
            )],
            UiSnapshot::none(0),
        )),
    };
    assert_ne!(base.payload_digest(), unavailable.payload_digest());
    assert_ne!(base.payload_digest(), known.payload_digest());
    assert_ne!(unavailable.payload_digest(), known.payload_digest());
}

#[test]
fn timed_attack_frame_lifecycle_preserves_none_retires_and_rejects_invalid_state() {
    let s = session(78);
    let g = generation(1);
    let mut publisher = FramePublisher::new(s, g);
    let mut cursor = FrameCursor::new();
    let id0 = PresentationEntityId::new(0, g);
    let id1 = PresentationEntityId::new(1, g);
    let a1 = timed_animation(a1_state(9_000));
    let a2 = timed_animation(a2_state(10_000));
    let first = publisher
        .publish_keyframe(
            Tick(0),
            Keyframe::new(
                vec![with_animation(0, g, 1, a1), with_animation(1, g, 2, a2)],
                UiSnapshot::none(0),
            ),
        )
        .unwrap();
    assert_eq!(first.header().schema, FRAME_SCHEMA_VERSION);
    let FrameBody::Keyframe(keyframe) = first.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(
        d2s_client_api::validate_keyframe_shape(first.header(), keyframe),
        Ok(())
    );
    cursor.apply(first).unwrap();
    assert_eq!(cursor.entity(id0).unwrap().animation, a1);
    assert_eq!(cursor.entity(id1).unwrap().animation, a2);

    // A delta without the animation facet preserves the exact timed state.
    let mut position_only = EntityUpdate::new(id0);
    position_only.position = Some(Position::from_raw(5, 6));
    let delta1 = publisher
        .publish_delta(
            Tick(1),
            Delta {
                updates: vec![position_only],
                ..Delta::empty()
            },
        )
        .unwrap();
    assert!(matches!(delta1.body(), FrameBody::Delta(_)));
    cursor.apply(delta1).unwrap();
    assert_eq!(cursor.entity(id0).unwrap().animation, a1);
    assert_eq!(
        cursor.entity(id0).unwrap().position,
        Position::from_raw(5, 6)
    );
    assert_eq!(cursor.entity(id1).unwrap().animation, a2);

    // A changed timed attack state travels as an ordinary typed delta facet.
    let a1_next = timed_animation(a1_state(10_000));
    let a2_next = timed_animation(a2_state(11_000));
    let mut update0 = EntityUpdate::new(id0);
    update0.animation = Some(a1_next);
    let mut update1 = EntityUpdate::new(id1);
    update1.animation = Some(a2_next);
    let delta2 = publisher
        .publish_delta(
            Tick(2),
            Delta {
                updates: vec![update0, update1],
                ..Delta::empty()
            },
        )
        .unwrap();
    cursor.apply(delta2).unwrap();
    assert_eq!(cursor.entity(id0).unwrap().animation, a1_next);
    assert_eq!(cursor.entity(id1).unwrap().animation, a2_next);

    // Retracting the timed actor removes it and its timed properties from
    // cursor and publication checkpoint state (no dangling live timed state).
    let delta3 = publisher
        .publish_delta(
            Tick(3),
            Delta {
                retired: vec![id0],
                ..Delta::empty()
            },
        )
        .unwrap();
    cursor.apply(delta3).unwrap();
    assert!(cursor.entity(id0).is_none());
    assert_eq!(cursor.entity(id1).unwrap().animation, a2_next);
    let checkpoint = publisher.checkpoint().unwrap();
    checkpoint.validate().unwrap();
    assert_eq!(checkpoint.entities.len(), 1);
    assert_eq!(checkpoint.entities[0].id, id1);
    assert_eq!(checkpoint.entities[0].animation, a2_next);

    // Reusing a retired slot, updating a retired entity and resurrecting it
    // via keyframe remain typed errors (no state resurrection).
    let mut stale_update = EntityUpdate::new(id0);
    stale_update.position = Some(Position::from_raw(1, 1));
    assert_eq!(
        publisher
            .publish_delta(
                Tick(4),
                Delta {
                    updates: vec![stale_update],
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::UnknownEntity { id: id0 })
    );
    assert_eq!(
        publisher
            .publish_delta(
                Tick(4),
                Delta {
                    spawns: vec![with_animation(0, g, 1, a1)],
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::SlotReused { slot: 0 })
    );
    let resurrect_seq = cursor.snapshot().expect("accepted snapshot").seq + 1;
    let mut resurrect_header = keyframe_header(s, g, resurrect_seq, 4);
    resurrect_header.schema = FRAME_SCHEMA_VERSION;
    let resurrect = Frame {
        header: resurrect_header,
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(0, g, 1, a1)],
            UiSnapshot::none(0),
        )),
    }
    .seal();
    assert_eq!(
        cursor.apply(resurrect).unwrap_err(),
        CursorError::Protocol(ProtocolError::RetiredSlotResurrected { slot: 0 })
    );

    // Invalid timed state in a keyframe/delta is rejected typed and atomically.
    let mut invalid_state = a1_state(9_000);
    invalid_state.frame = 6;
    let expected_reason = TimedAttackError::FrameMismatch {
        found: 6,
        expected: 7,
    }
    .reason();
    let s2 = session(79);
    let g2 = generation(1);
    let mut publisher2 = FramePublisher::new(s2, g2);
    let id = PresentationEntityId::new(0, g2);
    let initial = publisher2
        .publish_keyframe(
            Tick(0),
            Keyframe::new(vec![with_animation(0, g2, 1, a1)], UiSnapshot::none(0)),
        )
        .unwrap();
    let mut cursor2 = FrameCursor::new();
    cursor2.apply(initial).unwrap();
    let before_snapshot = cursor2.snapshot();
    let before_digest = cursor2.digest();
    let before_entity = cursor2.entity(id).unwrap().clone();
    let before_next_seq = publisher2.next_sequence().unwrap();
    let mut bad_update = EntityUpdate::new(id);
    bad_update.animation = Some(timed_animation(invalid_state));
    assert_eq!(
        publisher2
            .publish_delta(
                Tick(1),
                Delta {
                    updates: vec![bad_update.clone()],
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::InvalidAnimation {
            id,
            reason: expected_reason
        })
    );
    assert_eq!(publisher2.next_sequence().unwrap(), before_next_seq);
    assert_eq!(
        publisher2.latest().unwrap().snapshot(),
        before_snapshot.unwrap()
    );
    let sealed_bad_delta = Frame {
        header: delta_header(s2, g2, 2, 1, 1),
        body: FrameBody::Delta(Delta {
            updates: vec![bad_update],
            ..Delta::empty()
        }),
    }
    .seal();
    assert_eq!(
        cursor2.apply(sealed_bad_delta).unwrap_err(),
        CursorError::Protocol(ProtocolError::InvalidAnimation {
            id,
            reason: expected_reason
        })
    );
    assert!(cursor2.needs_keyframe());
    assert_eq!(cursor2.snapshot(), before_snapshot);
    assert_eq!(cursor2.digest(), before_digest);
    assert_eq!(cursor2.entity(id).unwrap(), &before_entity);

    let mut fresh = FrameCursor::new();
    assert_eq!(
        fresh
            .apply(timed_keyframe(g2, invalid_state).seal())
            .unwrap_err(),
        CursorError::Protocol(ProtocolError::InvalidAnimation {
            id: PresentationEntityId::new(0, g2),
            reason: expected_reason
        })
    );
    assert!(fresh.active_session().is_none());
    assert!(fresh.needs_keyframe());
    assert_eq!(fresh.entity_count(), 0);
}

#[test]
fn timed_attack_checkpoints_round_trip_and_reject_invalid_states() {
    let s = session(81);
    let g = generation(2);
    let mut publisher = FramePublisher::new(s, g);
    let timed = timed_animation(a1_state(9_000));
    let entity0 = with_animation(0, g, 1, timed);
    publisher
        .publish_keyframe(
            Tick(5),
            Keyframe::new(vec![entity0.clone()], UiSnapshot::none(0)),
        )
        .unwrap();
    let checkpoint = publisher.checkpoint().unwrap();
    checkpoint.validate().unwrap();
    assert_eq!(checkpoint.entities[0].animation, timed);
    let restored = FramePublisher::restore(checkpoint.clone(), 4).unwrap();
    assert_eq!(restored.checkpoint().unwrap(), checkpoint);
    let boundary = ResumeBoundary::from_checkpoint(&checkpoint).unwrap();
    assert_eq!(boundary.entities[0].animation, timed);

    let mut cursor = FrameCursor::new();
    cursor.resume_from_checkpoint(&checkpoint).unwrap();
    assert!(cursor.needs_keyframe());
    let resumed_keyframe = Frame {
        header: keyframe_header(s, g, 2, 6),
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(0, g, 1, timed_animation(a1_state(10_000)))],
            UiSnapshot::none(0),
        )),
    }
    .seal();
    cursor.apply(resumed_keyframe).unwrap();
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .animation,
        timed_animation(a1_state(10_000))
    );

    // Invalid timed state in a publisher checkpoint is rejected before any
    // restore or cursor mutation.
    let before_snapshot = cursor.snapshot();
    let before_digest = cursor.digest();
    let before_fence = cursor.fence_snapshot();
    let before_entity = cursor
        .entity(PresentationEntityId::new(0, g))
        .unwrap()
        .clone();
    assert!(!cursor.needs_keyframe());
    let mut invalid_state = a1_state(9_000);
    invalid_state.event_fired = false;
    let mut bad_checkpoint = checkpoint.clone();
    bad_checkpoint.entities[0].animation = timed_animation(invalid_state);
    let expected_reason = TimedAttackError::EventFlagMismatch {
        event_fired: false,
        expected: true,
    }
    .reason();
    assert_eq!(
        bad_checkpoint.validate().unwrap_err(),
        PublishError::Protocol(ProtocolError::InvalidAnimation {
            id: PresentationEntityId::new(0, g),
            reason: expected_reason,
        })
    );
    assert!(ResumeBoundary::from_checkpoint(&bad_checkpoint).is_err());
    assert!(FramePublisher::restore(bad_checkpoint.clone(), 4).is_err());
    assert!(cursor.resume_from_checkpoint(&bad_checkpoint).is_err());
    assert_eq!(cursor.snapshot(), before_snapshot);
    assert_eq!(cursor.digest(), before_digest);
    assert_eq!(cursor.fence_snapshot(), before_fence);
    assert_eq!(
        cursor.entity(PresentationEntityId::new(0, g)).unwrap(),
        &before_entity
    );
    assert!(!cursor.needs_keyframe());

    // Projection adapter/checkpoint carries exact timed attack state through
    // initial publication, update, restore and resync; invalid timed state is
    // rejected typed and atomically.
    let s2 = session(82);
    let g2 = generation(3);
    let mut publisher2 = FramePublisher::new(s2, g2);
    let mut adapter = ProjectionAdapter::<u64>::new(g2);
    let mut view = AnimationView {
        entities: vec![
            (1, projected_with(1, timed)),
            (2, projected_with(2, timed_animation(a2_state(10_000)))),
        ],
        ui: None,
    };
    let initial = adapter
        .reconcile_and_publish(&mut publisher2, Tick(0), &view)
        .unwrap();
    let FrameBody::Keyframe(initial_keyframe) = initial.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(initial_keyframe.entities[0].animation, timed);
    assert_eq!(
        initial_keyframe.entities[1].animation,
        timed_animation(a2_state(10_000))
    );
    let projection_checkpoint = adapter.checkpoint();
    projection_checkpoint.validate().unwrap();
    assert_eq!(projection_checkpoint.presentation[0].animation, timed);
    let restored_projection =
        ProjectionAdapter::<u64>::restore(projection_checkpoint.clone()).unwrap();
    assert_eq!(restored_projection.checkpoint(), projection_checkpoint);
    let pub_checkpoint = publisher2.checkpoint().unwrap();
    let combined =
        PresentationResumeCheckpoint::new(pub_checkpoint.clone(), projection_checkpoint.clone())
            .unwrap();
    let (mut resumed_pub, mut resumed_adapter) = combined.restore(4).unwrap();
    let resynced = resumed_adapter
        .resync_and_publish(&mut resumed_pub, Tick(1), &view)
        .unwrap();
    let FrameBody::Keyframe(resynced_keyframe) = resynced.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(resynced_keyframe.entities[0].animation, timed);
    assert_eq!(
        resynced_keyframe.entities[1].animation,
        timed_animation(a2_state(10_000))
    );

    view.entities[0].1.animation = timed_animation(a1_state(10_000));
    let updated = adapter
        .reconcile_and_publish(&mut publisher2, Tick(2), &view)
        .unwrap();
    let FrameBody::Delta(updated_delta) = updated.body() else {
        panic!("expected delta");
    };
    assert_eq!(updated_delta.updates.len(), 1);
    assert_eq!(
        updated_delta.updates[0].animation,
        Some(timed_animation(a1_state(10_000)))
    );

    let mut bad_projection_checkpoint = projection_checkpoint.clone();
    bad_projection_checkpoint.presentation[0].animation = timed_animation(invalid_state);
    assert_eq!(
        bad_projection_checkpoint.validate().unwrap_err(),
        ProjectionError::InvalidAnimation
    );
    assert!(ProjectionAdapter::<u64>::restore(bad_projection_checkpoint.clone()).is_err());
    assert!(PresentationResumeCheckpoint::new(pub_checkpoint, bad_projection_checkpoint).is_err());
    PublisherCheckpoint::validate(&checkpoint).unwrap();
    ProjectionCheckpoint::validate(&projection_checkpoint).unwrap();
}
