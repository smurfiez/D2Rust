//! Web foundation. Rendering and browser binding are introduced after the compatibility probe.

/// Web schema version reserved for the future browser bootstrap contract.
pub const WEB_SCHEMA_VERSION: u32 = 0;

/// No playable web application has been started.
pub fn status() -> &'static str {
    "D2Rust web foundation: no playable systems implemented yet"
}

#[cfg(test)]
mod tests {
    #[test]
    fn foundation_is_explicitly_not_playable() {
        assert!(super::status().contains("no playable systems"));
        assert_eq!(super::WEB_SCHEMA_VERSION, 0);
    }
}
