//! `knz-position` — Sta.Navi tiered indoor positioning (ADR-05, Block 5).
//!
//! Pure compute: no clock, no threads, no I/O. Every input carries the
//! caller's `timestamp_ms`; every output carries the
//! `(package_generation, overlay_revision)` [`Fence`] it was computed under
//! and a per-engine sequence number, so a host can drop estimates that
//! arrive late or belong to a replaced package or overlay (ADR-02).
//!
//! | Tier | Input | Module |
//! |---|---|---|
//! | 0 | manual pin, platform / gate quick-pick, QR / NFC sign anchor, route scrubbing | [`anchors`], [`engine`] |
//! | 1 | barometer (train-piston-hardened median filter) + PDR steps, fused in a topology-locked HMM | [`baro`], [`hmm`] |
//! | 2 | BLE beacons, Wi-Fi RTT, Apple Indoor, GNSS, through one gated observation type | [`radio`] |
//!
//! The HMM's states live on `knz-core`'s walking graph: a hypothesis is an
//! edge and an offset along it. Walking moves hypotheses along edges the
//! live [`GraphOverlayMask`](knz_core::routing::overlay::GraphOverlayMask)
//! lets them enter, and a floor changes only by riding or climbing a real
//! vertical connector. There is no transition through a wall and no
//! transition between storeys anywhere else.

#![forbid(unsafe_code)]

pub mod anchors;
pub mod baro;
pub mod engine;
pub mod heading;
pub mod hmm;
pub mod radio;
pub mod topology;
pub mod types;
pub mod vertical;

#[cfg(feature = "sim")]
pub mod sim;

pub use anchors::{AnchorRegistry, AnchorSpec, ResolvedAnchor};
pub use baro::{BaroConfig, BaroOutput, BarometerFilter, QuarantinePeek};
pub use engine::{EngineConfig, PositionEngine, ScrubTarget};
pub use knz_core::nav::{VerticalDirection, VerticalMode};
pub use knz_core::routing::Fence;
pub use radio::{PositioningProvider, RadioObservation, RadioSource};
pub use types::{BaroSample, BaroTelemetry, PdrStep, PositionError, PositionEstimate, RadioTelemetry, Tier};
pub use vertical::VerticalView;
