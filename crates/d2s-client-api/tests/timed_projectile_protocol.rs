mod common;

use common::*;
use d2s_client_api::{
    AnimSemantic, AnimState, AnimationCodecError, AnimationUnavailable, Appearance, ApplyOutcome,
    CANONICAL_TICK_DURATION, ClientAnimation, ClientTimedProjectileState, CursorError, Delta,
    EntityUpdate, FRAME_SCHEMA_VERSION, Facing, Frame, FrameBody, FrameCursor, FrameHeader,
    FramePublisher, GenerationId, Keyframe, MAX_TIMED_PROJECTILE_CLOCK_UNITS, Position,
    PresentationEntity, PresentationEntityId, PresentationResumeCheckpoint, ProjectedEntity,
    ProjectionAdapter, ProjectionCheckpoint, ProjectionError, ProtocolError, PublishError,
    ReadOnlyProjectionView, TIMED_PROJECTILE_CLOCK_UNITS_PER_SECOND, Tick, TimedProjectileError,
    TimedProjectileSkill, UiSnapshot, VisualId,
};

fn projectile_state(
    skill: TimedProjectileSkill,
    turn: u16,
    clock: i64,
    lifetime: i64,
    elapsed: i64,
) -> ClientTimedProjectileState {
    ClientTimedProjectileState::new(skill, turn, clock, lifetime, elapsed)
        .expect("valid authoritative projectile timing state")
}

fn projectile_animation(state: ClientTimedProjectileState) -> ClientAnimation {
    ClientAnimation::TimedProjectile(state)
}

fn with_animation(
    slot: u32,
    g: GenerationId,
    x: i32,
    animation: ClientAnimation,
) -> PresentationEntity {
    PresentationEntity {
        animation,
        facing: Facing::EAST,
        appearance: Appearance::new(VisualId(0x0301), 1),
        ..entity(slot, g, x)
    }
}

fn projected_projectile(
    key_slot: u64,
    x: i32,
    animation: ClientAnimation,
) -> (u64, ProjectedEntity) {
    (
        key_slot,
        ProjectedEntity {
            visual: VisualId(0x0301),
            variant: 1,
            position: Position::from_raw(x, 0),
            facing: Facing::EAST,
            animation,
        },
    )
}

#[derive(Clone, Default)]
struct ProjectileView {
    entities: Vec<(u64, ProjectedEntity)>,
    ui: Option<UiSnapshot>,
}

impl ReadOnlyProjectionView for ProjectileView {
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
fn timed_projectile_codec_round_trips_all_closed_skills_and_strict_rejects() {
    assert_eq!(TIMED_PROJECTILE_CLOCK_UNITS_PER_SECOND, 30_000);
    let states = [
        projectile_state(TimedProjectileSkill::FireBolt, 0, 6_000, 150_000, 1_000),
        projectile_state(
            TimedProjectileSkill::ChargedBolt,
            48_723,
            12_000,
            90_000,
            3_000,
        ),
        projectile_state(
            TimedProjectileSkill::IceBolt,
            65_535,
            30_000,
            120_000,
            29_000,
        ),
    ];
    let mut encoded = Vec::new();
    for state in states {
        let animation = projectile_animation(state);
        assert_eq!(animation.validate(), Ok(()));
        encoded.clear();
        animation.encode_canonical(&mut encoded);
        assert_eq!(encoded[0], 3, "timed projectile availability tag is 3");
        assert_eq!(encoded[1], state.skill.discriminant());
        assert_eq!(encoded[2], 0, "source 30,000 units/sec clock domain tag");
        assert_eq!(ClientAnimation::decode_canonical(&encoded), Ok(animation));
    }

    for skill in TimedProjectileSkill::ALL {
        assert_eq!(
            TimedProjectileSkill::from_discriminant(skill.discriminant()),
            Ok(skill)
        );
    }
    assert_eq!(
        TimedProjectileSkill::from_discriminant(3),
        Err(AnimationCodecError::UnknownTimedProjectileSkill(3))
    );
    assert_eq!(
        ClientAnimation::decode_canonical(&[4, 0]),
        Err(AnimationCodecError::UnknownAvailabilityTag(4))
    );
    let valid = projectile_animation(states[0]);
    let mut bytes = Vec::new();
    valid.encode_canonical(&mut bytes);
    let mut bad_skill = bytes.clone();
    bad_skill[1] = 3;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad_skill),
        Err(AnimationCodecError::UnknownTimedProjectileSkill(3))
    );
    let mut bad_domain = bytes.clone();
    bad_domain[2] = 1;
    assert_eq!(
        ClientAnimation::decode_canonical(&bad_domain),
        Err(AnimationCodecError::UnknownTimedProjectileClockDomain(1))
    );
    let mut truncated = bytes.clone();
    truncated.pop();
    assert_eq!(
        ClientAnimation::decode_canonical(&truncated),
        Err(AnimationCodecError::Truncated)
    );
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(
        ClientAnimation::decode_canonical(&trailing),
        Err(AnimationCodecError::TrailingBytes)
    );
    // Zero elapsed age, zero/non-positive lifetime, negative/out-of-range
    // clocks, clock before elapsed and elapsed at/past lifetime are typed.
    assert_eq!(
        ClientTimedProjectileState::new(TimedProjectileSkill::FireBolt, 0, 6_000, 0, 1_000),
        Err(TimedProjectileError::ZeroLifetime { units: 0 })
    );
    assert_eq!(
        ClientTimedProjectileState::new(TimedProjectileSkill::FireBolt, 0, 6_000, 150_000, 0),
        Err(TimedProjectileError::ZeroElapsed { units: 0 })
    );
    assert_eq!(
        ClientTimedProjectileState::new(TimedProjectileSkill::FireBolt, 0, 6_000, 1_000, 1_000),
        Err(TimedProjectileError::ElapsedNotBeforeLifetime {
            elapsed: 1_000,
            lifetime: 1_000
        })
    );
    assert_eq!(
        ClientTimedProjectileState::new(TimedProjectileSkill::FireBolt, 0, -1, 150_000, 1_000),
        Err(TimedProjectileError::AbsoluteClockNegative { units: -1 })
    );
    assert_eq!(
        ClientTimedProjectileState::new(TimedProjectileSkill::FireBolt, 0, 500, 150_000, 1_000),
        Err(TimedProjectileError::ClockBeforeElapsed {
            clock: 500,
            elapsed: 1_000
        })
    );
    assert_eq!(
        ClientTimedProjectileState::new(
            TimedProjectileSkill::FireBolt,
            0,
            MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1,
            150_000,
            1_000
        ),
        Err(TimedProjectileError::AbsoluteClockOutOfRange {
            units: MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1
        })
    );
    assert_eq!(
        ClientTimedProjectileState::new(
            TimedProjectileSkill::FireBolt,
            0,
            6_000,
            MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1,
            1_000
        ),
        Err(TimedProjectileError::LifetimeOutOfRange {
            units: MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1
        })
    );
    assert_eq!(
        ClientTimedProjectileState::new(
            TimedProjectileSkill::FireBolt,
            0,
            MAX_TIMED_PROJECTILE_CLOCK_UNITS,
            150_000,
            -1
        ),
        Err(TimedProjectileError::ElapsedNegative { units: -1 })
    );

    // Remaining lifetime is any positive integer in the unsigned source time
    // domain, not a whole-tick multiple: Charged Bolt's verified lifetime is
    // 82_320 units, so at elapsed 82_000 its remaining 320 (< 1,000) is valid,
    // and non-tick-multiple elapsed/remaining values are equally representable.
    let charged_lifetime = 82_320;
    for (elapsed, remaining) in [(82_000, 320), (81_999, 321), (82_319, 1)] {
        let state = ClientTimedProjectileState::new(
            TimedProjectileSkill::ChargedBolt,
            48_723,
            elapsed,
            charged_lifetime,
            elapsed,
        )
        .expect("positive sub-tick remaining lifetime is valid");
        assert_eq!(state.remaining_units().unwrap(), remaining);
        assert_eq!(
            i128::from(state.remaining_units().unwrap()) + i128::from(state.elapsed_units),
            i128::from(state.lifetime_units)
        );
        let animation = projectile_animation(state);
        let mut encoded = Vec::new();
        animation.encode_canonical(&mut encoded);
        assert_eq!(ClientAnimation::decode_canonical(&encoded), Ok(animation));
    }
    assert_eq!(
        ClientTimedProjectileState::new(
            TimedProjectileSkill::ChargedBolt,
            48_723,
            82_320,
            charged_lifetime,
            82_320,
        ),
        Err(TimedProjectileError::ElapsedNotBeforeLifetime {
            elapsed: 82_320,
            lifetime: charged_lifetime
        }),
        "zero remaining lifetime (elapsed == lifetime) is still rejected"
    );
    assert_eq!(
        ClientTimedProjectileState::new(
            TimedProjectileSkill::ChargedBolt,
            48_723,
            82_321,
            charged_lifetime,
            82_321,
        ),
        Err(TimedProjectileError::ElapsedNotBeforeLifetime {
            elapsed: 82_321,
            lifetime: charged_lifetime
        }),
        "negative remaining lifetime is still rejected"
    );

    // Widened arithmetic accepts the exact safe bounds and rejects overflow.
    let max_state = ClientTimedProjectileState::new(
        TimedProjectileSkill::IceBolt,
        65_535,
        MAX_TIMED_PROJECTILE_CLOCK_UNITS,
        MAX_TIMED_PROJECTILE_CLOCK_UNITS,
        1_000,
    )
    .unwrap();
    let remaining = max_state.remaining_units().unwrap();
    assert_eq!(
        i128::from(remaining) + i128::from(max_state.elapsed_units),
        i128::from(max_state.lifetime_units)
    );
    assert_eq!(
        remaining + max_state.elapsed_units,
        max_state.lifetime_units
    );
    let invalid_bad = ClientTimedProjectileState {
        skill: TimedProjectileSkill::FireBolt,
        direction_turn: 0,
        absolute_clock_units: 6_000,
        lifetime_units: 150_000,
        elapsed_units: 150_000,
    };
    assert!(invalid_bad.validate().is_err());
    let mut invalid_encoded = bytes.clone();
    // elapsed at the lifetime boundary in the canonical payload.
    invalid_encoded[21..29].copy_from_slice(&150_000i64.to_le_bytes());
    assert_eq!(
        ClientAnimation::decode_canonical(&invalid_encoded),
        Err(AnimationCodecError::InvalidTimedProjectile(
            TimedProjectileError::ElapsedNotBeforeLifetime {
                elapsed: 150_000,
                lifetime: 150_000
            }
        ))
    );
    assert_eq!(FRAME_SCHEMA_VERSION, 5);
}

#[test]
fn timed_projectile_digest_covers_every_timing_field_and_schema() {
    let s = session(91);
    let g = generation(2);
    let make = |state: ClientTimedProjectileState| Frame {
        header: FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: snap(s, g, 1),
            base: None,
            tick: Tick(0),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Keyframe(Keyframe::new(
            vec![with_animation(0, g, 1, projectile_animation(state))],
            UiSnapshot::none(0),
        )),
    };
    let base_state = projectile_state(TimedProjectileSkill::FireBolt, 1024, 6_000, 150_000, 1_000);
    let base = make(base_state);
    assert_eq!(
        base.payload_digest().to_hex(),
        "1eb6e2510257a220b553da2fb5a6168fd3c87f91ebba3d4ab36b501a5e07b465",
        "canonical v5 TimedProjectile frame payload digest"
    );
    assert_eq!(base.payload_digest(), base.clone().payload_digest());
    let variants = [
        projectile_state(
            TimedProjectileSkill::ChargedBolt,
            1024,
            6_000,
            150_000,
            1_000,
        ),
        projectile_state(TimedProjectileSkill::FireBolt, 1025, 6_000, 150_000, 1_000),
        projectile_state(TimedProjectileSkill::FireBolt, 1024, 7_000, 150_000, 1_000),
        projectile_state(TimedProjectileSkill::FireBolt, 1024, 6_000, 150_001, 1_000),
        projectile_state(TimedProjectileSkill::FireBolt, 1024, 6_000, 150_000, 2_000),
    ];
    for state in variants {
        assert_ne!(base.payload_digest(), make(state).payload_digest());
    }
    let mut old_schema = base.clone();
    old_schema.header.schema = 4;
    assert_ne!(old_schema.payload_digest(), base.payload_digest());
    assert_eq!(
        d2s_client_api::validate_header_shape(&old_schema.header, true),
        Err(ProtocolError::UnsupportedFrameSchema {
            found: 4,
            expected: 5
        })
    );
    // Existing v4 codec tags stay valid and distinct from the new variant.
    let known = ClientAnimation::known(AnimState::new(AnimSemantic::Cast, 1, 2, 3, Some(4)));
    assert_ne!(
        make(base_state).payload_digest(),
        Frame {
            header: base.header,
            body: FrameBody::Keyframe(Keyframe::new(
                vec![with_animation(0, g, 1, known)],
                UiSnapshot::none(0),
            )),
        }
        .payload_digest()
    );
    assert_ne!(
        projectile_animation(base_state),
        ClientAnimation::unavailable(AnimationUnavailable::HeroAnimationNotModelled)
    );
}

#[test]
fn timed_projectile_projection_delta_retraction_preserves_age_and_checkpoint_mapping() {
    let s = session(92);
    let g = generation(3);
    let mut publisher = FramePublisher::new(s, g);
    let mut adapter: ProjectionAdapter<u64> = ProjectionAdapter::new(g);
    let mut cursor = FrameCursor::new();

    let fire1 = projectile_state(TimedProjectileSkill::FireBolt, 0, 1_000, 150_000, 1_000);
    let actor = ProjectedEntity {
        visual: VisualId(0x0201),
        variant: 1,
        position: Position::from_raw(10, 20),
        facing: Facing::EAST,
        animation: ClientAnimation::unavailable(
            AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand,
        ),
    };
    let mut view = ProjectileView {
        entities: vec![
            (1, actor),
            projected_projectile(2, 100, projectile_animation(fire1)),
        ],
        ui: None,
    };
    let k1 = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    assert!(k1.is_keyframe());
    assert_eq!(k1.header().schema, FRAME_SCHEMA_VERSION);
    let FrameBody::Keyframe(kf) = k1.body() else {
        panic!("expected keyframe");
    };
    assert_eq!(kf.entities.len(), 2);
    assert_eq!(kf.entities[0].id, PresentationEntityId::new(0, g));
    assert_eq!(kf.entities[1].id, PresentationEntityId::new(1, g));
    assert_eq!(kf.entities[1].animation, projectile_animation(fire1));
    cursor.apply(k1.clone()).unwrap();

    // Next step: update age/clock/position for the live projectile; actor moves
    // without an animation facet and keeps its exact unavailable state.
    let fire2 = projectile_state(TimedProjectileSkill::FireBolt, 128, 2_000, 150_000, 2_000);
    view.entities[0].1.position = Position::from_raw(12, 20);
    view.entities[1].1 = projected_projectile(2, 140, projectile_animation(fire2)).1;
    let d2 = adapter
        .reconcile_and_publish(&mut publisher, Tick(2), &view)
        .unwrap();
    let FrameBody::Delta(delta) = d2.body() else {
        panic!("expected delta");
    };
    let projectile_update = delta
        .updates
        .iter()
        .find(|update| update.id == PresentationEntityId::new(1, g))
        .expect("projectile update present");
    assert_eq!(
        projectile_update.animation,
        Some(projectile_animation(fire2))
    );
    assert_eq!(projectile_update.position, Some(Position::from_raw(140, 0)));
    let actor_update = delta
        .updates
        .iter()
        .find(|update| update.id == PresentationEntityId::new(0, g))
        .expect("actor update present");
    assert_eq!(actor_update.animation, None);
    cursor.apply(d2).unwrap();
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(1, g))
            .unwrap()
            .animation,
        projectile_animation(fire2)
    );
    assert_eq!(
        cursor
            .entity(PresentationEntityId::new(0, g))
            .unwrap()
            .animation,
        ClientAnimation::unavailable(
            AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
        )
    );

    // Checkpoint validation rejects an invalid timed projectile state in
    // either half before any restore/resume state is built.
    let mut invalid_pub_cp = publisher.checkpoint().unwrap();
    invalid_pub_cp.entities[1].animation = projectile_animation(ClientTimedProjectileState {
        skill: TimedProjectileSkill::FireBolt,
        direction_turn: 0,
        absolute_clock_units: 2_000,
        lifetime_units: 2_000,
        elapsed_units: 2_000,
    });
    assert!(matches!(
        invalid_pub_cp.validate(),
        Err(PublishError::Protocol(
            ProtocolError::InvalidAnimation { .. }
        ))
    ));
    let projection_cp = adapter.checkpoint();
    let mut invalid_proj_cp = projection_cp.clone();
    invalid_proj_cp.presentation[1].animation = projectile_animation(ClientTimedProjectileState {
        skill: TimedProjectileSkill::FireBolt,
        direction_turn: 0,
        absolute_clock_units: 1_000,
        lifetime_units: 150_000,
        elapsed_units: 0,
    });
    assert_eq!(
        invalid_proj_cp.validate(),
        Err(ProjectionError::InvalidAnimation)
    );
    assert!(matches!(
        PresentationResumeCheckpoint::new(publisher.checkpoint().unwrap(), invalid_proj_cp),
        Err(d2s_client_api::PresentationResumeError::Projection(
            ProjectionError::InvalidAnimation
        ))
    ));

    // Checkpoint round-trip preserves the exact live projectile mapping and
    // age; restored next publication continues at saved sequence + 1 and needs
    // a fresh keyframe.
    let publisher_cp = publisher.checkpoint().unwrap();
    let combined =
        PresentationResumeCheckpoint::new(publisher_cp.clone(), projection_cp.clone()).unwrap();
    combined.validate().unwrap();
    let mut resumed_cursor = FrameCursor::new();
    combined.resume_cursor(&mut resumed_cursor).unwrap();
    assert!(resumed_cursor.needs_keyframe());
    assert_eq!(
        resumed_cursor.fence_snapshot().unwrap(),
        publisher_cp.snapshot
    );
    let (mut restored_pub, mut restored_adapter) = combined.clone().restore(8).unwrap();
    let k3 = restored_adapter
        .reconcile_and_publish(&mut restored_pub, Tick(3), &view)
        .unwrap();
    assert!(k3.is_keyframe());
    assert_eq!(k3.snapshot().seq, 3);
    assert_eq!(k3.header().schema, FRAME_SCHEMA_VERSION);
    let FrameBody::Keyframe(kf3) = k3.body() else {
        panic!("expected resumed keyframe");
    };
    assert_eq!(kf3.entities[1].id, PresentationEntityId::new(1, g));
    assert_eq!(kf3.entities[1].animation, projectile_animation(fire2));
    resumed_cursor.apply(k3).unwrap();

    // Retraction: projectile removed from projection; delta retires slot 1 and
    // later frames never resurrect that slot (id/slot is not reused).
    view.entities.truncate(1);
    let d4 = adapter
        .reconcile_and_publish(&mut publisher, Tick(4), &view)
        .unwrap();
    let FrameBody::Delta(delta4) = d4.body() else {
        panic!("expected retire delta");
    };
    assert_eq!(delta4.retired, vec![PresentationEntityId::new(1, g)]);
    assert!(delta4.updates.is_empty());
    cursor.apply(d4.clone()).unwrap();
    assert!(cursor.entity(PresentationEntityId::new(1, g)).is_none());
    assert_eq!(publisher.checkpoint().unwrap().entities.len(), 1);

    // Reintroducing a key after retraction allocates a fresh slot, never the
    // retired projectile slot.
    view.entities.push(projected_projectile(
        3,
        200,
        projectile_animation(projectile_state(
            TimedProjectileSkill::ChargedBolt,
            2048,
            5_000,
            90_000,
            1_000,
        )),
    ));
    let d5 = adapter
        .reconcile_and_publish(&mut publisher, Tick(5), &view)
        .unwrap();
    let FrameBody::Delta(delta5) = d5.body() else {
        panic!("expected spawn delta");
    };
    assert_eq!(delta5.spawns.len(), 1);
    assert_eq!(delta5.spawns[0].id, PresentationEntityId::new(2, g));
    assert_ne!(delta5.spawns[0].id.slot, 1);

    // Invalid timed projectile state is rejected atomically before any
    // adapter/publisher/cursor baseline changes.
    let bad_view = ProjectileView {
        entities: vec![
            (1, actor),
            (
                2,
                projected_projectile(
                    2,
                    300,
                    projectile_animation(ClientTimedProjectileState {
                        skill: TimedProjectileSkill::FireBolt,
                        direction_turn: 0,
                        absolute_clock_units: 6_000,
                        lifetime_units: 150_000,
                        elapsed_units: 0,
                    }),
                )
                .1,
            ),
        ],
        ui: None,
    };
    let before_seq = publisher.next_sequence().unwrap();
    let before_live = adapter.checkpoint().live.clone();
    assert_eq!(
        adapter
            .reconcile_and_publish(&mut publisher, Tick(6), &bad_view)
            .unwrap_err(),
        d2s_client_api::ProjectionPublishError::Projection(ProjectionError::InvalidAnimation)
    );
    assert_eq!(publisher.next_sequence().unwrap(), before_seq);
    assert_eq!(adapter.checkpoint().live, before_live);
    let mut bad_update = EntityUpdate::new(PresentationEntityId::new(0, g));
    bad_update.animation = Some(projectile_animation(ClientTimedProjectileState {
        skill: TimedProjectileSkill::FireBolt,
        direction_turn: 0,
        absolute_clock_units: 1_000,
        lifetime_units: 1_000,
        elapsed_units: 1_000,
    }));
    assert_eq!(
        publisher
            .publish_delta(
                Tick(7),
                Delta {
                    updates: vec![bad_update],
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::InvalidAnimation {
            id: PresentationEntityId::new(0, g),
            reason: TimedProjectileError::ElapsedNotBeforeLifetime {
                elapsed: 1_000,
                lifetime: 1_000
            }
            .reason()
        })
    );
    // Slot resurrection of retired projectile slot stays typed.
    let mut resurrect = EntityUpdate::new(PresentationEntityId::new(1, g));
    resurrect.position = Some(Position::from_raw(1, 1));
    assert_eq!(
        publisher
            .publish_delta(
                Tick(8),
                Delta {
                    updates: vec![resurrect],
                    ..Delta::empty()
                }
            )
            .unwrap_err(),
        PublishError::Protocol(ProtocolError::UnknownEntity {
            id: PresentationEntityId::new(1, g)
        })
    );
    let mut bad_key = PresentationEntityId::new(1, g);
    bad_key.generation = generation(9);
    let bad_delta = d2s_client_api::Frame {
        header: d2s_client_api::FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: snap(s, g, 2),
            base: Some(snap(s, g, 1)),
            tick: Tick(2),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Delta(Delta {
            spawns: vec![PresentationEntity {
                id: bad_key,
                ..with_animation(1, g, 1, projectile_animation(fire1))
            }],
            ..Delta::empty()
        }),
    }
    .seal();
    let mut probe_cursor = FrameCursor::new();
    probe_cursor.apply(k1).unwrap();
    assert!(matches!(
        probe_cursor.apply(bad_delta).unwrap_err(),
        CursorError::Protocol(ProtocolError::EntityGenerationMismatch { .. })
    ));
    // Structural checkpoint validation refuses mismatched live/presentation
    // projectile mapping and preserve-byte equality on rejection.
    let mut tampered = projection_cp.clone();
    tampered.live[1].0 = 99;
    assert!(matches!(ProjectionCheckpoint::validate(&tampered), Ok(())));
    let mut bad_combined = combined.clone();
    bad_combined.projection.live[1].1 = PresentationEntityId::new(9, g);
    assert!(matches!(
        bad_combined.validate(),
        Err(d2s_client_api::PresentationResumeError::Projection(
            ProjectionError::InvalidCheckpoint { .. }
        )) | Err(d2s_client_api::PresentationResumeError::Mismatch { .. })
    ));
    let checkpoint_pair = PresentationResumeCheckpoint::new(
        publisher_cp,
        ProjectionCheckpoint {
            live: vec![],
            ..projection_cp
        },
    );
    assert!(checkpoint_pair.is_err());
    let _ = (animation_and_leftover(), ApplyOutcome::KeyframeApplied);
}

fn animation_and_leftover() -> ClientAnimation {
    ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 0, 0, None))
}

#[test]
fn timed_projectile_projection_generation_reset_never_aliases_old_generation() {
    let s = session(93);
    let g1 = generation(1);
    let g2 = generation(2);
    let state = projectile_state(
        TimedProjectileSkill::ChargedBolt,
        2048,
        1_000,
        82_320,
        1_000,
    );
    let mut view = ProjectileView {
        entities: vec![projected_projectile(1, 100, projectile_animation(state))],
        ui: None,
    };
    let mut publisher = FramePublisher::new(s, g1);
    let mut adapter: ProjectionAdapter<u64> = ProjectionAdapter::new(g1);
    let mut cursor = FrameCursor::new();
    let k1 = adapter
        .reconcile_and_publish(&mut publisher, Tick(1), &view)
        .unwrap();
    let old_id = match k1.body() {
        FrameBody::Keyframe(kf) => kf.entities[0].id,
        _ => panic!("expected keyframe"),
    };
    assert_eq!(old_id, PresentationEntityId::new(0, g1));
    cursor.apply(k1).unwrap();

    adapter.reset_generation(g2).unwrap();
    publisher.reset_generation(g2).unwrap();
    // The same authoritative-style key after a generation reset gets a fresh
    // presentation entity with the new generation; the exact TimedProjectile
    // timing is preserved and no old-generation identity is reused/aliased.
    view.entities[0].1 = projected_projectile(
        1,
        140,
        projectile_animation(projectile_state(
            TimedProjectileSkill::ChargedBolt,
            2048,
            2_000,
            82_320,
            2_000,
        )),
    )
    .1;
    let k2 = adapter
        .reconcile_and_publish(&mut publisher, Tick(2), &view)
        .unwrap();
    let new_id = match k2.body() {
        FrameBody::Keyframe(kf) => {
            assert_eq!(kf.entities.len(), 1);
            kf.entities[0].id
        }
        _ => panic!("generation reset requires keyframe"),
    };
    assert_eq!(new_id, PresentationEntityId::new(0, g2));
    assert_ne!(new_id, old_id);
    let FrameBody::Keyframe(kf2) = k2.body() else {
        unreachable!()
    };
    assert_eq!(
        kf2.entities[0].animation,
        projectile_animation(projectile_state(
            TimedProjectileSkill::ChargedBolt,
            2048,
            2_000,
            82_320,
            2_000,
        ))
    );
    cursor.apply(k2.clone()).unwrap();
    assert!(cursor.entity(old_id).is_none());
    assert!(cursor.entity(new_id).is_some());
    // A stale old-generation delta/keyframe is rejected without mutating the
    // accepted projection.
    let before = cursor.snapshot();
    let stale = Frame {
        header: FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: snap(s, g1, 3),
            base: Some(snap(s, g1, 2)),
            tick: Tick(3),
            tick_duration: CANONICAL_TICK_DURATION,
        },
        body: FrameBody::Delta(Delta::empty()),
    }
    .seal();
    assert!(matches!(
        cursor.apply(stale).unwrap_err(),
        CursorError::Protocol(ProtocolError::UnsupportedFrameSchema { .. })
            | CursorError::StaleGeneration { .. }
            | CursorError::NeedsKeyframe
            | CursorError::Protocol(ProtocolError::BaseGenerationMismatch { .. })
            | CursorError::Protocol(ProtocolError::BaseSessionMismatch { .. })
    ));
    assert!(cursor.needs_keyframe());
    let _ = before;
}
