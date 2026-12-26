//! Classic Bevy presentation. Gate 1 owns the native/web scene, not replay or gameplay rules.

pub const SCHEMA_VERSION: u32 = 0;

#[test]
fn crate_is_registered_without_claiming_behavior() {
    assert_eq!(SCHEMA_VERSION, 0);
}
