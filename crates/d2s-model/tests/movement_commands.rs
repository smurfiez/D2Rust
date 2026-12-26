//! Versioned typed Normal-mode movement command payload contract tests.
//!
//! Exercises the public `d2s_model::ClientCommand` / `CommandEnvelope` /
//! `CommandLedger` APIs: strict JSON wire shape, bounded raw Q16.16 integer
//! validation through the existing geometry primitives, card wire compatibility
//! and canonical per-session/per-tick sequence/dedup admission behavior.

use d2s_model::geometry::{MAX_WORLD_COORD_RAW, WorldPoint, WorldVector};
use d2s_model::{
    ClientCommand, CommandEnvelope, CommandId, CommandLedger, CommandSequenceError, GenerationId,
    SessionId, Tick,
};

fn session(raw: u64) -> SessionId {
    SessionId::new(raw).unwrap()
}

fn generation(raw: u32) -> GenerationId {
    GenerationId::new(raw)
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).unwrap()
}

fn command_id(raw: u64) -> CommandId {
    CommandId::new(raw).unwrap()
}

fn envelope(id: u64, seq: u32, payload: ClientCommand) -> CommandEnvelope {
    CommandEnvelope::new(
        command_id(id),
        session(1),
        generation(0),
        tick(2),
        seq,
        None,
        payload,
    )
    .unwrap()
}

fn assert_integer_only(value: &serde_json::Value) {
    match value {
        serde_json::Value::Number(number) => {
            assert!(
                number.is_i64() || number.is_u64(),
                "payload numbers must be integers: {number}"
            );
            assert!(!number.is_f64(), "no float may appear in the wire format");
        }
        serde_json::Value::Object(map) => {
            for item in map.values() {
                assert_integer_only(item);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                assert_integer_only(item);
            }
        }
        serde_json::Value::String(_) | serde_json::Value::Bool(_) | serde_json::Value::Null => {}
    }
}

#[test]
fn movement_command_schema_version_is_public_and_versioned() {
    assert_eq!(ClientCommand::MOVEMENT_SCHEMA_VERSION, 1);
}

#[test]
fn movement_command_payloads_roundtrip_with_exact_strict_wire_shape() {
    let cases = [
        (
            ClientCommand::move_direction(65_536, 0).unwrap(),
            r#"{"kind":"move_direction","schema_version":1,"x":65536,"y":0}"#,
        ),
        (
            ClientCommand::move_direction(65_536, 65_536).unwrap(),
            r#"{"kind":"move_direction","schema_version":1,"x":65536,"y":65536}"#,
        ),
        (
            ClientCommand::move_analog(32_768, 0).unwrap(),
            r#"{"kind":"move_analog","schema_version":1,"x":32768,"y":0}"#,
        ),
        (
            ClientCommand::move_analog(-16_384, -16_384).unwrap(),
            r#"{"kind":"move_analog","schema_version":1,"x":-16384,"y":-16384}"#,
        ),
        (
            ClientCommand::walk_to(100 * 65_536, 0).unwrap(),
            r#"{"kind":"walk_to","schema_version":1,"x":6553600,"y":0}"#,
        ),
        (
            ClientCommand::stop_movement(),
            r#"{"kind":"stop_movement","schema_version":1}"#,
        ),
    ];
    for (payload, expected) in cases {
        let encoded = serde_json::to_string(&payload).unwrap();
        assert_eq!(encoded, expected);
        let decoded: ClientCommand = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, payload);
        let envelope = envelope(7, 0, payload.clone());
        let envelope_json = serde_json::to_string(&envelope).unwrap();
        let value: serde_json::Value = serde_json::from_str(&envelope_json).unwrap();
        assert_integer_only(&value);
        let decoded_env: CommandEnvelope = serde_json::from_str(&envelope_json).unwrap();
        assert_eq!(decoded_env, envelope);
        assert_eq!(decoded_env.payload(), &payload);
    }
}

#[test]
fn typed_movement_constructors_validate_raw_bounds_through_geometry() {
    assert_eq!(
        ClientCommand::move_direction(MAX_WORLD_COORD_RAW + 1, 0),
        Err(d2s_model::geometry::GeometryError::OutOfRange)
    );
    assert_eq!(
        ClientCommand::move_analog(0, MAX_WORLD_COORD_RAW + 1),
        Err(d2s_model::geometry::GeometryError::OutOfRange)
    );
    assert_eq!(
        ClientCommand::walk_to(0, -MAX_WORLD_COORD_RAW - 1),
        Err(d2s_model::geometry::GeometryError::OutOfRange)
    );
    // Raw-bound valid geometry construction succeeds; semantic full-deflection
    // checks (partial keyboard, analog above full) belong to controller admission.
    assert!(WorldVector::from_raw(MAX_WORLD_COORD_RAW, 0).is_ok());
    assert!(WorldPoint::from_raw(MAX_WORLD_COORD_RAW, -MAX_WORLD_COORD_RAW).is_ok());
    assert_eq!(
        ClientCommand::move_direction(MAX_WORLD_COORD_RAW, 0),
        Ok(ClientCommand::MoveDirection {
            x: MAX_WORLD_COORD_RAW,
            y: 0,
        })
    );
    assert_eq!(
        ClientCommand::walk_to(MAX_WORLD_COORD_RAW, -MAX_WORLD_COORD_RAW),
        Ok(ClientCommand::WalkTo {
            x: MAX_WORLD_COORD_RAW,
            y: -MAX_WORLD_COORD_RAW,
        })
    );
}

#[test]
fn movement_json_rejects_floats_duplicates_unknown_fields_missing_fields_and_unbounded_raw() {
    for bad in [
        // Floats and non-integers.
        r#"{"kind":"move_direction","schema_version":1,"x":65536.0,"y":0}"#,
        r#"{"kind":"move_direction","schema_version":1,"x":65536.5,"y":0}"#,
        r#"{"kind":"move_analog","schema_version":1,"x":"32768","y":0}"#,
        r#"{"kind":"walk_to","schema_version":1,"x":1e3,"y":0}"#,
        // Unknown / duplicate / missing fields.
        r#"{"kind":"move_direction","schema_version":1,"x":65536,"y":0,"extra":1}"#,
        r#"{"kind":"move_direction","schema_version":1,"x":65536,"x":65536,"y":0}"#,
        r#"{"kind":"move_direction","schema_version":1,"x":65536}"#,
        r#"{"kind":"move_direction","schema_version":1,"schema_version":1,"x":65536,"y":0}"#,
        r#"{"kind":"move_analog","schema_version":1,"x":32768,"y":0,"index":0}"#,
        r#"{"kind":"stop_movement","schema_version":1,"x":0}"#,
        r#"{"kind":"stop_movement","schema_version":1,"index":0}"#,
        // Schema version required and exact.
        r#"{"kind":"move_direction","x":65536,"y":0}"#,
        r#"{"kind":"move_direction","schema_version":2,"x":65536,"y":0}"#,
        r#"{"kind":"move_analog","schema_version":0,"x":32768,"y":0}"#,
        r#"{"kind":"walk_to","schema_version":-1,"x":1,"y":0}"#,
        r#"{"kind":"walk_to","schema_version":1.0,"x":1,"y":0}"#,
        r#"{"kind":"stop_movement"}"#,
        r#"{"kind":"stop_movement","schema_version":2}"#,
        // Raw bounds are enforced at the model boundary.
        r#"{"kind":"move_direction","schema_version":1,"x":2147483647,"y":0}"#,
        r#"{"kind":"move_direction","schema_version":1,"x":-2147483648,"y":0}"#,
        r#"{"kind":"move_analog","schema_version":1,"x":0,"y":2147483647}"#,
        r#"{"kind":"walk_to","schema_version":1,"x":2147483647,"y":0}"#,
        r#"{"kind":"walk_to","schema_version":1,"x":0,"y":-2147483648}"#,
        // Unknown kind / shape.
        r#"{"kind":"move_unknown","schema_version":1,"x":0,"y":0}"#,
        r#"{"kind":"move_direction","schema_version":1}"#,
        r#""move_direction""#,
        r#"[1,0]"#,
    ] {
        assert!(
            serde_json::from_str::<ClientCommand>(bad).is_err(),
            "movement command must reject {bad}"
        );
    }
}

#[test]
fn existing_card_payloads_keep_exact_prior_wire_shapes_and_strict_fields() {
    let cases = [
        (
            ClientCommand::PickCard { index: 1 },
            r#"{"kind":"pick_card","index":1}"#,
        ),
        (ClientCommand::RerollCards, r#"{"kind":"reroll_cards"}"#),
        (ClientCommand::SkipCards, r#"{"kind":"skip_cards"}"#),
        (
            ClientCommand::BanishCard { index: 0 },
            r#"{"kind":"banish_card","index":0}"#,
        ),
    ];
    for (payload, expected) in cases {
        assert_eq!(serde_json::to_string(&payload).unwrap(), expected);
        assert_eq!(
            serde_json::from_str::<ClientCommand>(expected).unwrap(),
            payload
        );
    }
    // Card payloads never accept movement fields or schema_version.
    for bad in [
        r#"{"kind":"pick_card","index":1,"schema_version":1}"#,
        r#"{"kind":"pick_card","index":1,"x":0}"#,
        r#"{"kind":"reroll_cards","y":0}"#,
        r#"{"kind":"skip_cards","schema_version":1}"#,
        r#"{"kind":"banish_card","index":0,"x":1}"#,
    ] {
        assert!(
            serde_json::from_str::<ClientCommand>(bad).is_err(),
            "card command must reject {bad}"
        );
    }
}

#[test]
fn per_tick_sequence_order_and_duplicate_ids_are_all_or_nothing() {
    let s = session(1);
    let g = generation(0);
    let t = tick(2);
    let first = CommandEnvelope::new(
        command_id(10),
        s,
        g,
        t,
        0,
        None,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    let second = CommandEnvelope::new(
        command_id(11),
        s,
        g,
        t,
        1,
        None,
        ClientCommand::stop_movement(),
    )
    .unwrap();
    let mut ledger = CommandLedger::new(s);
    ledger
        .record_batch(&[first.clone(), second.clone()])
        .unwrap();
    assert_eq!(ledger.next_expected_seq(t), Ok(2));
    assert!(ledger.contains_command_id(command_id(10)));
    assert!(ledger.contains_command_id(command_id(11)));

    let before = ledger.clone();
    // Duplicate id even with a valid next seq and new payload is rejected.
    let duplicate = CommandEnvelope::new(
        command_id(10),
        s,
        g,
        t,
        2,
        None,
        ClientCommand::move_analog(32_768, 0).unwrap(),
    )
    .unwrap();
    assert_eq!(
        ledger.check_batch(std::slice::from_ref(&duplicate)),
        Err(CommandSequenceError::DuplicateCommandId { id: command_id(10) })
    );
    assert_eq!(
        ledger.record_batch(std::slice::from_ref(&duplicate)),
        Err(CommandSequenceError::DuplicateCommandId { id: command_id(10) })
    );
    assert_eq!(ledger, before);

    // Out-of-order seq in a movement batch admits nothing.
    let bad_seq = CommandEnvelope::new(
        command_id(12),
        s,
        g,
        t,
        4,
        None,
        ClientCommand::stop_movement(),
    )
    .unwrap();
    let valid_next = CommandEnvelope::new(
        command_id(13),
        s,
        g,
        t,
        2,
        None,
        ClientCommand::walk_to(65_536, 0).unwrap(),
    )
    .unwrap();
    assert_eq!(
        ledger.record_batch(&[valid_next.clone(), bad_seq]),
        Err(CommandSequenceError::UnexpectedSeq {
            target_tick: t,
            expected: 3,
            actual: 4
        })
    );
    assert_eq!(ledger, before);
    ledger.record_batch(&[valid_next]).unwrap();
    assert_eq!(ledger.next_expected_seq(t), Ok(3));

    // A separate target tick has its own zero-based sequence cursor.
    let other_tick = CommandEnvelope::new(
        command_id(20),
        s,
        g,
        tick(3),
        0,
        None,
        ClientCommand::move_direction(65_536, 0).unwrap(),
    )
    .unwrap();
    ledger.record_batch(&[other_tick]).unwrap();
    assert_eq!(ledger.next_expected_seq(tick(3)), Ok(1));
}
