//! The `veil` config block: timing of the session veil, the black that hides sleep and wake.

/// The session veil. Always on unless `off`; every value is in milliseconds.
#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)]
pub struct Veil {
    /// Never draw the veil.
    #[knuffel(child)]
    pub off: bool,
    /// Wait after the last output is ready, before fading in.
    #[knuffel(child, unwrap(argument), default = 300)]
    pub margin_ms: u16,
    /// Fade in whatever is ready this long after a wake.
    #[knuffel(child, unwrap(argument), default = 6000)]
    pub wait_timeout_ms: u16,
    /// The longest the veil stays black without a wake or `VeilIn`.
    #[knuffel(child, unwrap(argument), default = 8000)]
    pub black_cap_ms: u16,
    /// At startup, the longest wait for the shell once the outputs are ready.
    #[knuffel(child, unwrap(argument), default = 3000)]
    pub startup_cap_ms: u16,
}

impl Default for Veil {
    fn default() -> Self {
        Self {
            off: false,
            margin_ms: 300,
            wait_timeout_ms: 6000,
            black_cap_ms: 8000,
            startup_cap_ms: 3000,
        }
    }
}
