//! Renderer-neutral presentation and user-interface contracts. Behavior arrives in Gate 1.

pub const SCHEMA_VERSION: u32 = 0;

#[test]
fn crate_is_registered_without_claiming_behavior() {
    assert_eq!(SCHEMA_VERSION, 0);
}
