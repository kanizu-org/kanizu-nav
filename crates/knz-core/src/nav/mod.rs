//! Crate-boundary positioning estimate view consumed by `knz-nav::Trip`.
//!
//! Kept in `knz-core` so `knz-position` converts its `PositionEstimate` into
//! [`PositionEstimateView`] without depending on `knz-nav`.

pub mod estimate;

pub use estimate::{estimate_flag, EstimateTier, MotionState, PositionEstimateView, VerticalDirection, VerticalMode};
