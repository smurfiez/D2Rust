#![allow(dead_code)]

use std::sync::Arc;

use d2s_client_api::{
    AnimSemantic, AnimState, Appearance, CANONICAL_TICK_DURATION, ClientAnimation, Delta,
    FRAME_SCHEMA_VERSION, Facing, Frame, FrameBody, FrameHeader, GenerationId, Keyframe, Position,
    PresentationEntity, PresentationEntityId, PublishedFrame, SessionId, SnapshotId, Tick,
    UiSnapshot, VisualId,
};

pub fn session(raw: u64) -> SessionId {
    SessionId::new(raw)
}

pub fn generation(raw: u32) -> GenerationId {
    GenerationId::new(raw)
}

pub fn snap(session_id: SessionId, generation_id: GenerationId, seq: u64) -> SnapshotId {
    SnapshotId::new(session_id, generation_id, seq)
}

pub fn entity(slot: u32, generation_id: GenerationId, x: i32) -> PresentationEntity {
    PresentationEntity {
        id: PresentationEntityId::new(slot, generation_id),
        position: Position::from_raw(x, 0),
        facing: Facing::EAST,
        animation: ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 0, 0, Some(10))),
        appearance: Appearance::new(VisualId(1), 0),
    }
}

pub fn invalid_known_animation() -> ClientAnimation {
    ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 0, 0, Some(0)))
}

pub fn keyframe_header(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    tick: u64,
) -> FrameHeader {
    FrameHeader {
        schema: FRAME_SCHEMA_VERSION,
        snapshot: snap(session_id, generation_id, seq),
        base: None,
        tick: Tick(tick),
        tick_duration: CANONICAL_TICK_DURATION,
    }
}

pub fn delta_header(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    base_seq: u64,
    tick: u64,
) -> FrameHeader {
    FrameHeader {
        schema: FRAME_SCHEMA_VERSION,
        snapshot: snap(session_id, generation_id, seq),
        base: Some(snap(session_id, generation_id, base_seq)),
        tick: Tick(tick),
        tick_duration: CANONICAL_TICK_DURATION,
    }
}

pub fn keyframe_frame(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    tick: u64,
    entities: Vec<PresentationEntity>,
    ui: UiSnapshot,
) -> Arc<PublishedFrame> {
    Frame {
        header: keyframe_header(session_id, generation_id, seq, tick),
        body: FrameBody::Keyframe(Keyframe::new(entities, ui)),
    }
    .seal()
}

pub fn keyframe_frame_with_events(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    tick: u64,
    entities: Vec<PresentationEntity>,
    ui: UiSnapshot,
    cosmetic_events: Vec<d2s_client_api::PresentationEvent>,
) -> Arc<PublishedFrame> {
    Frame {
        header: keyframe_header(session_id, generation_id, seq, tick),
        body: FrameBody::Keyframe(Keyframe::with_cosmetic_events(
            entities,
            ui,
            cosmetic_events,
        )),
    }
    .seal()
}

pub fn delta_frame(
    session_id: SessionId,
    generation_id: GenerationId,
    seq: u64,
    base_seq: u64,
    tick: u64,
    delta: Delta,
) -> Arc<PublishedFrame> {
    Frame {
        header: delta_header(session_id, generation_id, seq, base_seq, tick),
        body: FrameBody::Delta(delta),
    }
    .seal()
}
