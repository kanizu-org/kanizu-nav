//! The JSON artifacts the gateway publishes. Each module owns one document:
//! its schema, and the pure function that builds it.

pub mod catalog;
pub mod directory;
mod footprint;
pub mod overlay;
pub mod world_index;

/// Rounds to `decimals` places. Published coordinates are trimmed to what
/// they can honestly claim (millimetres, 1e-8°) and stay byte-stable.
pub(crate) fn round_to(value: f64, decimals: i32) -> f64 {
    let factor = 10f64.powi(decimals);
    (value * factor).round() / factor
}
