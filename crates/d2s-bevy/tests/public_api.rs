//! Public API contract for the shared Classic 2D presentation helper.

use d2s_bevy::{
    APP_NAME, APP_VERSION, AnimStateView, App, AppExit, AppearanceView, CANVAS_SELECTOR,
    ClassicPresentationPlugin, DeltaView, GATE_LABEL, GenerationId, KeyframeView, PositionView,
    PresentationBridge, PresentationEntityId, PresentationEntityView, PresentationFrameView,
    PresentationPlugin, SessionId, SnapshotId, Tick, TickDurationView, UiSnapshotView,
    VerifiedPayloadDigest, WINDOW_TITLE, build_app,
};

#[test]
fn public_entrypoint_types_and_constants_are_available() {
    let _builder: fn() -> App = build_app;
    let _exit_signature: fn(App) -> AppExit = |mut app| app.run();
    assert_eq!(APP_NAME, "D2Rust");
    assert_eq!(CANVAS_SELECTOR, "#bevy");
    assert_eq!(WINDOW_TITLE, "D2Rust - Gate 1 Classic 2D presentation");
    assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION"));
    assert!(!GATE_LABEL.is_empty());
    // Plugin types are public unit structs usable from host apps/tests.
    let _ = PresentationPlugin;
    let _ = ClassicPresentationPlugin;
}

#[test]
fn public_bridge_accepts_a_keyframe_without_simulation_types() {
    let mut bridge = PresentationBridge::new();
    let session = SessionId(1);
    let generation = GenerationId(0);
    let snapshot = SnapshotId::new(session, generation, 1);
    let id = PresentationEntityId {
        slot: 1,
        generation,
    };
    let entity = PresentationEntityView::new(
        id,
        PositionView::new(2.0, 3.0),
        AnimStateView::idle(1),
        AppearanceView::placeholder(7, [0.2, 0.4, 0.6], [12.0, 12.0]),
    );
    let frame = PresentationFrameView::keyframe(
        snapshot,
        Tick(0),
        TickDurationView::CANONICAL_1_30,
        VerifiedPayloadDigest::from_client_api_sha256([1; 32]),
        KeyframeView::new(vec![entity], UiSnapshotView::none()),
    );
    bridge.apply_frame(frame).expect("valid keyframe");
    assert_eq!(bridge.accepted_snapshot(), Some(snapshot));
    assert_eq!(bridge.entity_count(), 1);
    assert_eq!(bridge.entity(id).expect("entity").position().x, 2.0);

    let delta = PresentationFrameView::delta(
        SnapshotId::new(session, generation, 2),
        snapshot,
        Tick(1),
        TickDurationView::CANONICAL_1_30,
        VerifiedPayloadDigest::from_client_api_sha256([2; 32]),
        DeltaView::empty(),
    );
    assert!(bridge.apply_frame(delta).is_ok());
    assert_eq!(bridge.entity_count(), 1);
}
