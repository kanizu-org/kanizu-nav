//! Snapshot, command, cue and map-bridge types for active navigation.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use knz_core::guidance::VerticalDirection;
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::{EscalatorStandSide, Locale};
use knz_core::routing::graph::{ConnectorKind, DoorHint, NO_ASSET};
use knz_core::routing::{Fence, Profile};

use crate::landmarks::EscalatorBank;

/// Generates a compact `Serialize` impl for a unit enum backed by a single
/// static slice lookup (avoids `serde_derive`'s per-variant `serialize_unit_variant`
/// codegen across Wasm).
macro_rules! impl_unit_enum_ser {
    ($ty:ty, [$($name:literal),+ $(,)?]) => {
        impl Serialize for $ty {
            #[inline(never)]
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                const NAMES: &[&str] = &[$($name),+];
                serializer.serialize_str(NAMES[*self as usize])
            }
        }
    };
}

/// Shared string-enum deserializer (avoids duplicating serde's visitor state
/// machine for every small option enum in `knz-nav`).
#[inline(never)]
fn de_enum_idx<'de, D: Deserializer<'de>>(deserializer: D, names: &'static [&'static str]) -> Result<usize, D::Error> {
    struct StrVisitor(&'static [&'static str]);
    impl serde::de::Visitor<'_> for StrVisitor {
        type Value = usize;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a known enum variant string")
        }
        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
            self.0.iter().position(|&n| n == v).ok_or_else(|| E::unknown_variant(v, self.0))
        }
    }
    deserializer.deserialize_str(StrVisitor(names))
}

/// Active navigation driving mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum NavMode {
    #[default]
    Live = 0,
    StepThrough = 1,
    Demo = 2,
}

impl_unit_enum_ser!(NavMode, ["live", "step_through", "demo"]);

impl<'de> Deserialize<'de> for NavMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const NAMES: &[&str] = &["live", "step_through", "demo"];
        match de_enum_idx(deserializer, NAMES)? {
            0 => Ok(Self::Live),
            1 => Ok(Self::StepThrough),
            _ => Ok(Self::Demo),
        }
    }
}

/// Separate positioning confidence axis. Changes how phases are drawn and
/// which automatic actions are permitted without changing the trip phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[repr(u8)]
pub enum Confidence {
    #[default]
    None = 0,
    Poor = 1,
    Fair = 2,
    High = 3,
}

impl_unit_enum_ser!(Confidence, ["none", "poor", "fair", "high"]);

impl Confidence {
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Stage within [`TripPhase::Guiding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ManeuverStage {
    Cruise = 0,
    Prepare = 1,
    Imminent = 2,
}

impl_unit_enum_ser!(ManeuverStage, ["cruise", "prepare", "imminent"]);

/// Stage within [`TripPhase::Transition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RideStage {
    Approach = 0,
    Board = 1,
    Waiting = 2,
    Riding = 3,
    WrongStop = 4,
    Alight = 5,
    Orient = 6,
}

impl_unit_enum_ser!(RideStage, ["approach", "board", "waiting", "riding", "wrong_stop", "alight", "orient"]);

/// Compact level identifier + short label carried in `NavState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LevelRef {
    pub level_id: String,
    pub short_name: String,
}

/// Explicit reroute offer presented when an off-route detour exceeds silent
/// thresholds or changes fare-gate crossings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RerouteOffer {
    pub delta_s: f64,
    pub delta_m: f64,
    pub new_duration_s: f64,
    pub new_distance_m: f64,
    pub fare_gate_change: bool,
}

/// Why a trip entered [`TripPhase::Paused`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ResumeMode {
    ManualOrAuto = 0,
    ManualOnly = 1,
}

impl_unit_enum_ser!(ResumeMode, ["manual_or_auto", "manual_only"]);

/// Top-level active-navigation phase.
///
/// `Blocked`: the route in force crosses a connector now out of service and
/// no route to the destination is left under the trip's constraints (ADR-05: a
/// step-free trip never falls back to steps). The trip keeps its destination
/// and the traveller's position, offers no step to follow, and prompts for
/// staff assistance; a later route replaces it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TripPhase {
    Guiding { maneuver: u32, stage: ManeuverStage },
    Transition { transition: u32, stage: RideStage },
    OffRoute { offer: Option<RerouteOffer> },
    WrongFloor { observed: LevelRef, expected: LevelRef },
    Arriving,
    Arrived,
    Paused { resume: ResumeMode },
    Blocked { step_free: bool },
    Ended,
}

/// Icon glyph identifier mapped by shells to their icon sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Glyph {
    Start = 0,
    Continue,
    TurnLeft,
    TurnRight,
    SlightLeft,
    SlightRight,
    UTurn,
    ElevatorUp,
    ElevatorDown,
    EscalatorUp,
    EscalatorDown,
    StairsUp,
    StairsDown,
    RampUp,
    RampDown,
    MovingWalkway,
    Gate,
    Arrive,
    Warning,
}

impl_unit_enum_ser!(
    Glyph,
    [
        "start",
        "continue",
        "turn_left",
        "turn_right",
        "slight_left",
        "slight_right",
        "u_turn",
        "elevator_up",
        "elevator_down",
        "escalator_up",
        "escalator_down",
        "stairs_up",
        "stairs_down",
        "ramp_up",
        "ramp_down",
        "moving_walkway",
        "gate",
        "arrive",
        "warning",
    ]
);

/// Visual tone of the navigation banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Tone {
    Route = 0,
    Attention = 1,
    Success = 2,
}

impl_unit_enum_ser!(Tone, ["route", "attention", "success"]);

/// Resolved localized string with its BCP-47 language tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BannerText {
    pub text: String,
    pub lang: &'static str,
}

impl BannerText {
    #[inline(never)]
    pub fn new(text: impl Into<String>, locale: Locale) -> Self {
        Self::owned(text.into(), locale)
    }

    #[inline(never)]
    pub(crate) fn owned(text: String, locale: Locale) -> Self {
        Self { text, lang: locale.tag() }
    }
}

/// Secondary lookahead line on the banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lookahead {
    pub glyph: Glyph,
    pub text: BannerText,
}

/// Primary glanceable banner rendered from `NavState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Banner {
    pub glyph: Glyph,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chained: Option<Glyph>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub countdown_m: Option<u32>,
    pub approximate: bool,
    pub primary: BannerText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lookahead: Option<Lookahead>,
    pub tone: Tone,
    /// Landmark POI IDs for the map to pin: the one `primary` names (or the
    /// object the step uses), then the lookahead's.
    pub anchors: [Option<String>; 2],
    /// The first anchor's Japanese name, for a second line under a
    /// non-Japanese UI: what the station's own signs say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_ja: Option<String>,
}

/// One floor leg in the compact trip strip.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StripSegment {
    pub level_id: String,
    pub short_name: String,
    pub share: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connector: Option<ConnectorKind>,
}

/// Bottom sheet HUD summary.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hud {
    pub remaining_m: f64,
    pub remaining_s: f64,
    pub progress: f32,
    pub floor_changes_left: u8,
    pub strip: Vec<StripSegment>,
    pub strip_at: f32,
}

/// Live vertical transition state attached while `phase` is `Transition`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TransitionState {
    pub transition_index: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    /// Graph edge `key`s along the ride, so a shell can join `3d/connector_views.json`
    /// views whose `asset_id` differs from the edge's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edge_keys: Vec<String>,
    pub kind: ConnectorKind,
    pub direction: VerticalDirection,
    pub from: LevelRef,
    pub to: LevelRef,
    pub stage: RideStage,
    pub ride_fraction: f32,
    pub flight_count: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_stop: Option<LevelRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_turn_deg: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub door: Option<DoorHint>,
    pub stops: Vec<String>,
    /// Which escalator of a side-by-side bank to take.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<EscalatorBank>,
    /// The station's standing side, on escalators, when the package states one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stand_side: Option<EscalatorStandSide>,
}

/// Actionable chip / prompt surfaced to the shell.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Prompt {
    RerouteOffer(RerouteOffer),
    WrongFloor { observed: LevelRef, expected: LevelRef },
    FixPosition,
    ConfirmArrival,
    ElevatorWaitAlternative { waited_s: u32 },
    StepFreeBlocked,
    // No route to the destination remains under the trip's constraints.
    NoRoute,
}

/// Arrival confirmation payload once `Arriving` / `Arrived`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Arrival {
    pub arrived: bool,
    pub level: LevelRef,
    pub distance_m: f64,
    pub floor_changes: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
}

/// Voice verbosity preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum VoiceMode {
    #[default]
    Mute = 0,
    Alerts = 1,
    Full = 2,
}

impl_unit_enum_ser!(VoiceMode, ["mute", "alerts", "full"]);

impl<'de> Deserialize<'de> for VoiceMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const NAMES: &[&str] = &["mute", "alerts", "full"];
        match de_enum_idx(deserializer, NAMES)? {
            0 => Ok(Self::Mute),
            1 => Ok(Self::Alerts),
            _ => Ok(Self::Full),
        }
    }
}

/// Minimum voice mode required to speak a cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum VoiceLevel {
    Alerts = 0,
    Full = 1,
}

impl_unit_enum_ser!(VoiceLevel, ["alerts", "full"]);

/// Discrete haptic pattern class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Haptic {
    Tick = 0,
    Double = 1,
    Warning = 2,
    Success = 3,
    StepFreeBlocked = 4,
    TurnLeft = 5,
    TurnRight = 6,
    OffRoute = 7,
    WrongFloor = 8,
    Arrival = 9,
}

impl_unit_enum_ser!(Haptic, ["tick", "double", "warning", "success", "step_free_blocked", "turn_left", "turn_right", "off_route", "wrong_floor", "arrival"]);

impl Haptic {
    pub fn is_warning(self) -> bool {
        matches!(self, Self::Warning | Self::StepFreeBlocked | Self::OffRoute | Self::WrongFloor)
    }
}

/// Discrete navigation cue kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CueKind {
    Prepare = 0,
    Imminent,
    Act,
    Alight,
    WrongWay,
    WrongStop,
    OffRoute,
    WrongFloor,
    RouteUpdated,
    StepFreeBlocked,
    ModeChanged,
    Arrived,
}

impl_unit_enum_ser!(
    CueKind,
    [
        "prepare",
        "imminent",
        "act",
        "alight",
        "wrong_way",
        "wrong_stop",
        "off_route",
        "wrong_floor",
        "route_updated",
        "step_free_blocked",
        "mode_changed",
        "arrived",
    ]
);

/// One discrete, deduplicated cue emitted by [`crate::Trip`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cue {
    pub cue_seq: u64,
    pub kind: CueKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub haptic: Option<Haptic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spoken: Option<BannerText>,
    pub voice_level: VoiceLevel,
    /// Route progress (metres) after which this cue is expired and must not fire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_m: Option<f64>,
    pub timestamp_ms: i64,
}

/// Compact active-navigation snapshot serialized to shells (`<= 2 KB`, no step list).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NavState {
    pub seq: u64,
    pub fence: Fence,
    pub mode: NavMode,
    pub phase: TripPhase,
    pub confidence: Confidence,
    pub banner: Banner,
    pub hud: Hud,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<Prompt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrival: Option<Arrival>,
    pub cues: Vec<Cue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_end_until_ms: Option<i64>,
    pub step_index: u32,
    pub step_count: u32,
    pub progress_m: f64,
    pub locale: Locale,
    pub voice: VoiceMode,
}

/// Compact stage codes carried in [`NavView::stage`].
pub mod nav_stage {
    pub const INACTIVE: u8 = 0;
    pub const CRUISE: u8 = 1;
    pub const PREPARE: u8 = 2;
    pub const IMMINENT: u8 = 3;
    pub const APPROACH: u8 = 4;
    pub const BOARD: u8 = 5;
    pub const WAITING: u8 = 6;
    pub const RIDING: u8 = 7;
    pub const WRONG_STOP: u8 = 8;
    pub const ALIGHT: u8 = 9;
    pub const ORIENT: u8 = 10;
    pub const OFF_ROUTE: u8 = 11;
    pub const WRONG_FLOOR: u8 = 12;
    pub const ARRIVING: u8 = 13;
    pub const ARRIVED: u8 = 14;
    pub const PAUSED: u8 = 15;
    pub const ENDED: u8 = 16;
    pub const BLOCKED: u8 = 17;
}

/// Camera intent codes carried in [`NavView::camera_intent`].
pub mod camera_intent {
    pub const FOLLOW: u8 = 0;
    pub const EXIT_AXIS_UP: u8 = 1;
    pub const HOLD_TRANSITION: u8 = 2;
    pub const FINAL_APPROACH: u8 = 3;
    pub const STEP_FRAME: u8 = 4;
    pub const FREE: u8 = 5;
}

/// Display flags carried in [`NavView::flags`].
pub mod nav_view_flag {
    pub const SNAPPED: u8 = 1 << 0;
    pub const STALE: u8 = 1 << 1;
    pub const FLOOR_LOCKED: u8 = 1 << 2;
    pub const WRONG_WAY: u8 = 1 << 3;
}

/// `Copy` map-bridge view published by the session so the renderer and camera
/// director can read live trip state without taking the session lock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavView {
    pub active: bool,
    /// Snapped display coordinates `(east, north, up)` in the package frame.
    pub matched_xyz: [f32; 3],
    /// Raw estimate coordinates `(east, north, up)` for off-center accuracy halo.
    pub raw_xyz: [f32; 3],
    pub accuracy_m: f32,
    pub level: Option<LevelIdx>,
    /// Route heading 4 m ahead, compass degrees clockwise from north.
    pub tangent_deg: f32,
    pub speed_mps: f32,
    pub progress_m: f32,
    pub to_maneuver_m: f32,
    /// See [`nav_stage`].
    pub stage: u8,
    /// Vertical transition ride progress `0.0..=1.0`.
    pub ride_fraction: f32,
    /// Outward exit axis during `Alight`/`Orient`, compass degrees CW from north.
    pub exit_axis_deg: Option<f32>,
    /// Active transition index (`u32::MAX` when none).
    pub transition_index: u32,
    /// Primary asset index (`NO_ASSET` when none).
    pub transition_asset: u32,
    pub step_index: u32,
    /// `0 = None, 1 = Poor, 2 = Fair, 3 = High`.
    pub confidence: u8,
    /// `0 = Live, 1 = StepThrough, 2 = Demo`.
    pub mode: u8,
    /// See [`camera_intent`].
    pub camera_intent: u8,
    /// See [`nav_view_flag`].
    pub flags: u8,
    /// Pinned landmark POI indices (`u32::MAX` when unused).
    pub anchors: [u32; 2],
}

impl Default for NavView {
    fn default() -> Self {
        Self {
            active: false,
            matched_xyz: [0.0; 3],
            raw_xyz: [0.0; 3],
            accuracy_m: 0.0,
            level: None,
            tangent_deg: 0.0,
            speed_mps: 0.0,
            progress_m: 0.0,
            to_maneuver_m: 0.0,
            stage: nav_stage::INACTIVE,
            ride_fraction: 0.0,
            exit_axis_deg: None,
            transition_index: u32::MAX,
            transition_asset: NO_ASSET,
            step_index: 0,
            confidence: 0,
            mode: 0,
            camera_intent: camera_intent::FOLLOW,
            flags: 0,
            anchors: [u32::MAX; 2],
        }
    }
}

/// Options supplied when starting or updating a trip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TripOptions {
    pub mode: NavMode,
    pub locale: Locale,
    pub voice: VoiceMode,
    pub profile: Profile,
    pub prefer_indoor: bool,
    /// Speed multiplier for [`NavMode::Demo`] pacing (`1.0` = real-time `Edge.time_s`/`boarding_s`).
    pub demo_speed: f32,
}

impl Default for TripOptions {
    fn default() -> Self {
        Self { mode: NavMode::Live, locale: Locale::Ja, voice: VoiceMode::Mute, profile: Profile::Fastest, prefer_indoor: false, demo_speed: 1.0 }
    }
}

/// Tunable thresholds for [`crate::Trip`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TripConfig {
    pub prepare_m: f64,
    pub prepare_s: f64,
    pub imminent_m: f64,
    pub imminent_s: f64,
    pub maneuver_done_m: f64,
    pub chained_leg_m: f64,
    pub approach_m: f64,
    pub approach_s: f64,
    pub elevator_wait_radius_m: f32,
    pub elevator_wait_offer_ms: i64,
    pub orient_distance_m: f64,
    pub orient_duration_ms: i64,
    pub orient_wrong_way_move_m: f32,
    pub orient_wrong_way_angle_deg: f32,
    pub orient_wrong_way_lateral_m: f32,
    pub arriving_m: f64,
    pub arrival_min_m: f32,
    pub arrival_max_m: f32,
    pub off_route_m: f32,
    pub off_route_accuracy_factor: f32,
    pub off_route_duration_ms: i64,
    pub off_route_move_m: f32,
    pub silent_reroute_max_ratio: f64,
    pub silent_reroute_max_extra_s: f64,
    pub reroute_min_spacing_ms: i64,
    pub reroute_window_ms: i64,
    pub reroute_max_per_window: usize,
    pub reroute_decline_cooldown_ms: i64,
    pub no_reroute_near_dest_m: f64,
    pub wrong_floor_duration_ms: i64,
    pub confidence_down_ms: i64,
    pub confidence_up_ms: i64,
    pub fix_high_max_age_ms: i64,
    pub fix_poor_age_ms: i64,
    pub fix_none_age_ms: i64,
    pub step_through_return_high_ms: i64,
    pub pdr_drift_poor_m: f64,
    pub haptic_cooldown_ms: i64,
    pub undo_end_window_ms: i64,
    pub auto_resume_move_m: f64,
}

impl Default for TripConfig {
    fn default() -> Self {
        Self {
            prepare_m: 25.0,
            prepare_s: 18.0,
            imminent_m: 8.0,
            imminent_s: 5.0,
            maneuver_done_m: 2.0,
            chained_leg_m: 12.0,
            approach_m: 20.0,
            approach_s: 15.0,
            elevator_wait_radius_m: 5.0,
            elevator_wait_offer_ms: 90_000,
            orient_distance_m: 8.0,
            orient_duration_ms: 6_000,
            orient_wrong_way_move_m: 4.0,
            orient_wrong_way_angle_deg: 100.0,
            orient_wrong_way_lateral_m: 5.0,
            arriving_m: 30.0,
            arrival_min_m: 4.0,
            arrival_max_m: 10.0,
            off_route_m: 8.0,
            off_route_accuracy_factor: 1.5,
            off_route_duration_ms: 4_000,
            off_route_move_m: 6.0,
            silent_reroute_max_ratio: 1.20,
            silent_reroute_max_extra_s: 45.0,
            reroute_min_spacing_ms: 8_000,
            reroute_window_ms: 60_000,
            reroute_max_per_window: 2,
            reroute_decline_cooldown_ms: 20_000,
            no_reroute_near_dest_m: 10.0,
            wrong_floor_duration_ms: 5_000,
            confidence_down_ms: 2_000,
            confidence_up_ms: 4_000,
            fix_high_max_age_ms: 3_000,
            fix_poor_age_ms: 8_000,
            fix_none_age_ms: 20_000,
            step_through_return_high_ms: 5_000,
            pdr_drift_poor_m: 30.0,
            haptic_cooldown_ms: 3_000,
            undo_end_window_ms: 5_000,
            auto_resume_move_m: 3.0,
        }
    }
}

/// Commands accepted by [`crate::Trip::command`].
#[derive(Debug, Clone, PartialEq)]
pub enum TripCommand {
    Pause,
    Resume,
    End,
    UndoEnd,
    NextStep,
    PrevStep,
    AcceptReroute,
    DeclineReroute,
    ConfirmFloor { level_id: String },
    ConfirmArrival,
    SetOptions { mode: Option<NavMode>, locale: Option<Locale>, voice: Option<VoiceMode>, demo_speed: Option<f32> },
}

/// Reason a route was replaced mid-trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RerouteReason {
    SilentAuto,
    AcceptedOffer,
    OptionChange,
    WrongFloor,
    Detour,
}

/// Result of evaluating a candidate reroute against the trip's cost policy.
#[derive(Debug, Clone, PartialEq)]
pub enum RerouteDecision {
    /// Applied silently; the host should adopt the candidate route as active.
    AppliedSilent,
    /// Exceeded silent thresholds or changed fare gates; host should hold the
    /// candidate until `AcceptReroute` or `DeclineReroute`.
    Offered(RerouteOffer),
    /// Rate limit reached or rerouting is suppressed in the current state.
    Suppressed,
}

/// Errors returned by [`crate::Trip`] commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavError {
    InvalidState(String),
    UndoExpired,
    UnknownLevel(String),
    NoRerouteOffer,
}

impl NavError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidState(_) => "invalid_state",
            Self::UndoExpired => "undo_expired",
            Self::UnknownLevel(_) => "unknown_level",
            Self::NoRerouteOffer => "no_reroute_offer",
        }
    }
}

impl std::fmt::Display for NavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidState(msg) => f.write_str(msg),
            Self::UndoExpired => f.write_str("undo_end window has expired"),
            Self::UnknownLevel(id) => write!(f, "level {id:?} is not in this package"),
            Self::NoRerouteOffer => f.write_str("there is no pending reroute offer"),
        }
    }
}

impl std::error::Error for NavError {}
