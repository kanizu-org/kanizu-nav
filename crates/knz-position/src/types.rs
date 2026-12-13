//! Sensor inputs and the estimate the engine emits.

use serde::{Deserialize, Serialize, Serializer};

use knz_core::guidance::tracker::Observation;
use knz_core::nav::{estimate_flag, EstimateTier, MotionState, PositionEstimateView, VerticalMode};
use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::routing::Fence;

use crate::radio::RadioSource;
use crate::vertical::VerticalView;

/// One raw barometer reading.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BaroSample {
    pub timestamp_ms: i64,
    pub pressure_hpa: f32,
}

fn default_heading_accuracy() -> f32 {
    25.0
}

/// One detected pedestrian step from the platform's PDR.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PdrStep {
    pub timestamp_ms: i64,
    pub step_length_m: f32,
    /// Direction of travel, degrees clockwise from north (magnetic by default;
    /// true north when [`heading_true`](Self::heading_true) is set).
    pub heading_deg: f32,
    /// 1-sigma heading uncertainty. Magnetometers inside steel-framed
    /// stations are poor; 20–40° is typical, 180° means "no idea".
    #[serde(default = "default_heading_accuracy")]
    pub heading_accuracy_deg: f32,
    /// Magnetometer-free gyro yaw, degrees clockwise, arbitrary zero
    /// (iOS `xArbitraryZVertical`, Android `TYPE_GAME_ROTATION_VECTOR`).
    #[serde(default)]
    pub yaw_rel_deg: Option<f32>,
    /// True when gravity direction shifted > 40° since the previous step
    /// (e.g. moving the phone between hand and pocket).
    #[serde(default)]
    pub pose_changed: bool,
    /// True when [`heading_deg`](Self::heading_deg) is already referenced to
    /// true north rather than magnetic north.
    #[serde(default)]
    pub heading_true: bool,
    /// Optional total magnetic field magnitude `|B| = sqrt(Bx² + By² + Bz²)` in
    /// microteslas (µT) for `MAG-VETO` ferromagnetic anomaly rejection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mag_field_ut: Option<f32>,
}

impl PdrStep {
    /// Convenience constructor for magnetic-only steps without gyro or pose flags.
    pub fn simple(timestamp_ms: i64, step_length_m: f32, heading_deg: f32, heading_accuracy_deg: f32) -> Self {
        Self { timestamp_ms, step_length_m, heading_deg, heading_accuracy_deg, yaw_rel_deg: None, pose_changed: false, heading_true: false, mag_field_ut: None }
    }
}

/// Which tier produced the latest correction to the estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Tier 0: manual pin, quick-pick or route scrubbing.
    Manual,
    /// Tier 0: QR / NFC sign anchor.
    Anchor,
    /// Tier 1: barometer + PDR through the HMM.
    Sensor,
    /// Tier 2: a radio or venue provider.
    Radio,
}

impl Serialize for Tier {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Manual => "manual",
            Self::Anchor => "anchor",
            Self::Sensor => "sensor",
            Self::Radio => "radio",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BaroTelemetry {
    pub raw_hpa: f32,
    /// Output of the 6 s rolling median with piston-wave quarantine.
    pub filtered_hpa: f32,
    /// Barometric height in the package frame, once calibrated.
    pub altitude_m: Option<f32>,
    /// A pressure excursion is being held back: either a piston wave not yet
    /// over or a genuine floor change not yet confirmed.
    pub quarantined: bool,
    /// The sample just processed ended an excursion that was rejected as a
    /// transient train-piston wave.
    pub piston_spike_rejected: bool,
    /// The sample just processed confirmed a genuine pressure-level change.
    pub transition_confirmed: bool,
    pub spikes_rejected_total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioVerdict {
    Accepted,
    /// Mahalanobis distance beyond the gate.
    Outlier,
    /// Claims a storey the barometer-confirmed floor lock contradicts.
    WrongFloor,
    /// A run of consistent outliers accepted as a relocalisation.
    Relocalized,
}

impl Serialize for RadioVerdict {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Accepted => "accepted",
            Self::Outlier => "outlier",
            Self::WrongFloor => "wrong_floor",
            Self::Relocalized => "relocalized",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RadioTelemetry {
    pub source: RadioSource,
    pub verdict: RadioVerdict,
    /// Squared Mahalanobis distance from the estimate before the update.
    pub mahalanobis_d2: f32,
}

/// One position estimate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PositionEstimate {
    pub fence: Fence,
    /// Strictly increasing per engine.
    pub seq: u64,
    pub timestamp_ms: i64,
    pub tier: Tier,
    /// `(east, north, up)` metres in the package frame.
    pub xyz: [f32; 3],
    pub lon_lat: [f64; 2],
    pub level_id: String,
    /// `level_id` as an index into the package's levels; `None` only for an
    /// empty package graph.
    #[serde(skip)]
    pub level: Option<LevelIdx>,
    pub floor_short_name: String,
    /// The engine is committed to this storey; it changes only through a
    /// vertical connector with the barometer in agreement (or a Tier 0 fix).
    pub floor_locked: bool,
    /// Posterior mass of the reported storey.
    pub floor_confidence: f32,
    /// Graph node nearest the estimate, and the edge it lies on.
    pub node_id: u32,
    pub edge_id: Option<u32>,
    /// 1-sigma horizontal uncertainty.
    pub accuracy_m: f32,
    pub heading_deg: Option<f32>,
    /// Hypotheses alive in the HMM beam.
    pub hypotheses: u32,
    /// True when the reported position jumped discontinuously (relocalisation
    /// or decisive mode switch) and callers should fade instead of gliding.
    pub relocated: bool,
    /// Active vertical-motion classification (elevator/escalator/stairs/ramp/level).
    pub vertical: VerticalView,
    /// Plausible alternate storey suggested for 1-tap confirmation (e.g. barometer-less climb).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_level_id: Option<String>,
    #[serde(skip)]
    pub suggested_level: Option<LevelIdx>,
    #[serde(skip)]
    pub suggested_group: Option<GroupIdx>,
    #[serde(skip)]
    pub walked_since_fix_m: f32,
    #[serde(skip)]
    pub mode_ambiguous: bool,
    /// The posterior straddles a fare-gate line (paid vs unpaid): callers
    /// should ask "Inside / Outside gates?" instead of trusting the side.
    pub zone_ambiguous: bool,
    pub baro: Option<BaroTelemetry>,
    pub radio: Option<RadioTelemetry>,
}

impl PositionEstimate {
    /// The fix a [`RouteTracker`](knz_core::guidance::tracker::RouteTracker)
    /// takes: `tracker.update(&route, pkg.levels(), estimate.to_tracker_observation())`.
    pub fn to_tracker_observation(&self) -> Observation {
        Observation { x: self.xyz[0], y: self.xyz[1], level: self.level, accuracy_m: Some(self.accuracy_m).filter(|a| a.is_finite()) }
    }

    /// Converts this estimate into the crate-boundary [`PositionEstimateView`]
    /// consumed by [`knz_core::nav::Trip`] so `knz-core` never depends on `knz-position`.
    #[inline(never)]
    pub fn to_nav_view(&self) -> PositionEstimateView {
        let tier = match self.tier {
            Tier::Manual => EstimateTier::Manual,
            Tier::Anchor => EstimateTier::Anchor,
            Tier::Sensor => EstimateTier::Sensor,
            Tier::Radio => EstimateTier::Radio,
        };
        let baro_altitude_m = self.baro.and_then(|b| b.altitude_m).filter(|a| a.is_finite());
        let baro_quarantined = self.baro.is_some_and(|b| b.quarantined);
        let baro_transition_confirmed = self.baro.is_some_and(|b| b.transition_confirmed);
        let radio_accepted = self.radio.is_some_and(|r| matches!(r.verdict, RadioVerdict::Accepted | RadioVerdict::Relocalized));
        let heading_confidence = match (self.heading_deg, self.tier) {
            (None, _) => 0.0,
            (Some(_), Tier::Manual | Tier::Anchor) => 0.9,
            (Some(_), Tier::Radio) => 0.7,
            (Some(_), Tier::Sensor) => 0.5,
        };
        let flags = (u32::from(tier.is_tier0()) * estimate_flag::TIER0)
            | (u32::from(self.floor_locked) * estimate_flag::FLOOR_LOCKED)
            | (u32::from(self.baro.is_some()) * estimate_flag::HAS_BARO)
            | (u32::from(baro_quarantined) * estimate_flag::BARO_QUARANTINED)
            | (u32::from(baro_transition_confirmed) * estimate_flag::BARO_TRANSITION_CONFIRMED)
            | (u32::from(self.radio.is_some()) * estimate_flag::HAS_RADIO)
            | (u32::from(radio_accepted) * estimate_flag::RADIO_ACCEPTED)
            | (u32::from(self.heading_deg.is_some()) * estimate_flag::HAS_HEADING)
            | (u32::from(self.relocated) * estimate_flag::RELOCATED)
            | (u32::from(self.vertical.in_cab) * estimate_flag::IN_CAB)
            | (u32::from(self.mode_ambiguous) * estimate_flag::MODE_AMBIGUOUS)
            | (u32::from(self.zone_ambiguous) * estimate_flag::ZONE_AMBIGUOUS)
            | (u32::from(self.baro.is_none()) * estimate_flag::NO_BARO);
        let motion = match self.vertical.mode {
            VerticalMode::Elevator | VerticalMode::Escalator => MotionState::Riding,
            VerticalMode::Waiting | VerticalMode::Stopped => MotionState::Stationary,
            VerticalMode::Stairs | VerticalMode::Ramp => MotionState::Walking,
            VerticalMode::Level | VerticalMode::Arrived => {
                if self.vertical.still_ms >= 2_500 {
                    MotionState::Stationary
                } else if self.vertical.still_ms < 1_500 && self.tier == Tier::Sensor {
                    MotionState::Walking
                } else {
                    MotionState::Unknown
                }
            }
        };
        let vertical_z_m = match self.vertical.mode {
            VerticalMode::Elevator | VerticalMode::Escalator | VerticalMode::Stairs | VerticalMode::Stopped => {
                Some(self.vertical.z_m).filter(|z| z.is_finite())
            }
            _ => None,
        };
        PositionEstimateView {
            seq: self.seq,
            timestamp_ms: self.timestamp_ms,
            tier,
            xyz: self.xyz,
            level: self.level,
            floor_locked: self.floor_locked,
            floor_confidence: self.floor_confidence,
            accuracy_m: self.accuracy_m,
            heading_deg: self.heading_deg,
            heading_confidence,
            speed_mps: None,
            motion,
            // An estimate without a level has no position, and its `node_id` is a placeholder.
            node_id: self.level.map(|_| self.node_id),
            edge_id: self.edge_id,
            baro_altitude_m,
            baro_quarantined,
            baro_transition_confirmed,
            radio_accepted,
            vertical_mode: self.vertical.mode,
            vertical_direction: self.vertical.direction,
            vertical_progress: self.vertical.progress,
            vertical_z_m,
            still_ms: self.vertical.still_ms,
            in_cab: self.vertical.in_cab,
            stop_level: self.vertical.stop_level,
            suggested_level: self.suggested_level,
            suggested_group: self.suggested_group,
            relocated: self.relocated,
            walked_since_fix_m: self.walked_since_fix_m,
            flags,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PositionError {
    UnknownNode(u32),
    UnknownLevel(String),
    UnknownPoi(String),
    UnknownAnchor(String),
    /// A sign code or asset code matches POIs on multiple distinct floors without a matching current-floor disambiguation.
    AmbiguousAnchor(String),
    /// Nothing walkable near the given point on that floor.
    NoNodeNearby,
    /// A floor-only anchor was scanned before any position was known.
    PositionUnknown,
    StepOutOfRange(usize),
    InvalidInput(String),
}

impl PositionError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownNode(_) => "unknown_node",
            Self::UnknownLevel(_) => "unknown_level",
            Self::UnknownPoi(_) => "unknown_poi",
            Self::UnknownAnchor(_) => "unknown_anchor",
            Self::AmbiguousAnchor(_) => "ambiguous_anchor",
            Self::NoNodeNearby => "no_node_nearby",
            Self::PositionUnknown => "position_unknown",
            Self::StepOutOfRange(_) => "step_out_of_range",
            Self::InvalidInput(_) => "invalid_request",
        }
    }
}

impl std::fmt::Display for PositionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownNode(id) => write!(f, "node {id} is not in this package"),
            Self::UnknownLevel(id) => write!(f, "level {id:?} is not in this package"),
            Self::UnknownPoi(id) => write!(f, "POI {id:?} is not in this package"),
            Self::UnknownAnchor(id) => write!(f, "anchor {id:?} resolves to nothing in this package"),
            Self::AmbiguousAnchor(id) => write!(f, "anchor {id:?} matches multiple floors; select your floor or use a more specific sign code"),
            Self::NoNodeNearby => write!(f, "no walkable node near that point on that floor"),
            Self::PositionUnknown => write!(f, "a floor-only anchor needs a prior position"),
            Self::StepOutOfRange(i) => write!(f, "step index {i} is out of range"),
            Self::InvalidInput(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for PositionError {}
