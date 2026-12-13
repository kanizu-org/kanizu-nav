//! Positioning-crate-independent estimate view fed into `knz-nav::Trip`.
//!
//! `knz-core` never depends on `knz-position`. Instead, `knz-position` converts
//! its `PositionEstimate` into this plain value type via `to_nav_view()`.

use serde::{Serialize, Serializer};

use crate::guidance::tracker::Observation;
use crate::package::levels::LevelIdx;

/// Which positioning tier produced the estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EstimateTier {
    /// Tier 0: manual pin, quick-pick or route scrubbing.
    #[default]
    Manual,
    /// Tier 0: QR / NFC sign anchor.
    Anchor,
    /// Tier 1: barometer + PDR through the topology HMM.
    Sensor,
    /// Tier 2: BLE / Wi-Fi RTT / venue / outdoor GNSS radio fix.
    Radio,
}

impl EstimateTier {
    pub fn is_tier0(self) -> bool {
        matches!(self, Self::Manual | Self::Anchor)
    }
}

/// Coarse motion classification carried on an estimate or inferred by `Trip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MotionState {
    #[default]
    Unknown,
    Stationary,
    Walking,
    Riding,
}

/// Active vertical-motion mode classified by the positioning engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalMode {
    #[default]
    Level,
    Waiting,
    Stairs,
    Escalator,
    Elevator,
    Ramp,
    Stopped,
    Arrived,
}

impl VerticalMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Level => "level",
            Self::Waiting => "waiting",
            Self::Stairs => "stairs",
            Self::Escalator => "escalator",
            Self::Elevator => "elevator",
            Self::Ramp => "ramp",
            Self::Stopped => "stopped",
            Self::Arrived => "arrived",
        }
    }
}

impl Serialize for VerticalMode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// Vertical travel direction for an active vertical transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalDirection {
    #[default]
    None,
    Up,
    Down,
}

impl VerticalDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

impl Serialize for VerticalDirection {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// Bitflags for [`PositionEstimateView::flags`].
pub mod estimate_flag {
    pub const TIER0: u32 = 1 << 0;
    pub const FLOOR_LOCKED: u32 = 1 << 1;
    pub const HAS_BARO: u32 = 1 << 2;
    pub const BARO_QUARANTINED: u32 = 1 << 3;
    pub const BARO_TRANSITION_CONFIRMED: u32 = 1 << 4;
    pub const HAS_RADIO: u32 = 1 << 5;
    pub const RADIO_ACCEPTED: u32 = 1 << 6;
    pub const HAS_HEADING: u32 = 1 << 7;
    pub const RELOCATED: u32 = 1 << 8;
    pub const IN_CAB: u32 = 1 << 9;
    pub const MODE_AMBIGUOUS: u32 = 1 << 10;
    pub const ZONE_AMBIGUOUS: u32 = 1 << 11;
    pub const NO_BARO: u32 = 1 << 12;
}

/// Narrow, `Copy` view of a positioning fix consumed by `knz-nav::Trip`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionEstimateView {
    /// Strictly increasing per positioning engine.
    pub seq: u64,
    /// Platform timestamp in milliseconds.
    pub timestamp_ms: i64,
    pub tier: EstimateTier,
    /// `(east, north, up)` metres in the package frame.
    pub xyz: [f32; 3],
    pub level: Option<LevelIdx>,
    pub floor_locked: bool,
    /// Posterior mass of the reported storey (`0.0..=1.0`).
    pub floor_confidence: f32,
    /// 1-sigma horizontal uncertainty in metres.
    pub accuracy_m: f32,
    /// Travel heading in compass degrees clockwise from north (`0 = N, 90 = E`).
    pub heading_deg: Option<f32>,
    /// Confidence in [`heading_deg`](Self::heading_deg) (`0.0..=1.0`).
    pub heading_confidence: f32,
    /// Instantaneous speed when reported by the positioning source (`m/s`).
    pub speed_mps: Option<f32>,
    pub motion: MotionState,
    /// External graph node ID nearest the estimate; `None` when the estimate
    /// has no node. Every `u32`, `0` included, is a valid node ID.
    pub node_id: Option<u32>,
    /// External graph edge ID the estimate lies on, when snapped to an edge.
    pub edge_id: Option<u32>,
    /// Filtered barometric height in the package frame, when calibrated.
    pub baro_altitude_m: Option<f32>,
    /// True while a barometric pressure excursion is held in quarantine.
    pub baro_quarantined: bool,
    /// True on the fix that confirmed a genuine pressure-level change.
    pub baro_transition_confirmed: bool,
    /// True when this fix incorporated an accepted Tier 2 radio observation.
    pub radio_accepted: bool,
    /// Active vertical-motion classification.
    pub vertical_mode: VerticalMode,
    /// Vertical travel direction (`up`, `down`, or `none`).
    pub vertical_direction: VerticalDirection,
    /// Monotone progress along an active vertical transition (`0.0..=1.0`).
    pub vertical_progress: f32,
    /// Monotone-clamped fast-channel package elevation while riding/climbing.
    pub vertical_z_m: Option<f32>,
    /// Elapsed time since the last detected step (`ms`).
    pub still_ms: u32,
    /// True while the beam's top hypothesis is inside an elevator cab.
    pub in_cab: bool,
    /// Observed stop level while [`vertical_mode`](Self::vertical_mode) is [`VerticalMode::Stopped`].
    pub stop_level: Option<LevelIdx>,
    /// Plausible alternate storey suggested for 1-tap confirmation (e.g. barometer-less climb).
    pub suggested_level: Option<LevelIdx>,
    /// Storey group index corresponding to [`suggested_level`](Self::suggested_level).
    pub suggested_group: Option<u16>,
    /// True when the estimate jumped discontinuously and UIs should fade instead of glide.
    pub relocated: bool,
    /// Distance walked via PDR since the last absolute fix or connector exit (`m`).
    pub walked_since_fix_m: f32,
    /// Source / telemetry flags (see [`estimate_flag`]).
    pub flags: u32,
}

impl Default for PositionEstimateView {
    fn default() -> Self {
        Self {
            seq: 0,
            timestamp_ms: 0,
            tier: EstimateTier::Manual,
            xyz: [0.0; 3],
            level: None,
            floor_locked: false,
            floor_confidence: 0.0,
            accuracy_m: 1.0,
            heading_deg: None,
            heading_confidence: 0.0,
            speed_mps: None,
            motion: MotionState::Unknown,
            node_id: None,
            edge_id: None,
            baro_altitude_m: None,
            baro_quarantined: false,
            baro_transition_confirmed: false,
            radio_accepted: false,
            vertical_mode: VerticalMode::Level,
            vertical_direction: VerticalDirection::None,
            vertical_progress: 0.0,
            vertical_z_m: None,
            still_ms: 0,
            in_cab: false,
            stop_level: None,
            suggested_level: None,
            suggested_group: None,
            relocated: false,
            walked_since_fix_m: 0.0,
            flags: 0,
        }
    }
}

impl PositionEstimateView {
    pub fn to_tracker_observation(&self) -> Observation {
        Observation { x: self.xyz[0], y: self.xyz[1], level: self.level, accuracy_m: Some(self.accuracy_m).filter(|a| a.is_finite() && *a >= 0.0) }
    }
}
