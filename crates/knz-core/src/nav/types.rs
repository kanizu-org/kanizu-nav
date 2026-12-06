//! Snapshot, command, cue and map-bridge types for active navigation.

use serde::{Deserialize, Serialize};

use crate::guidance::VerticalDirection;
use crate::package::levels::LevelIdx;
use crate::package::manifest::Locale;
use crate::routing::graph::{ConnectorKind, DoorHint, NO_ASSET};
use crate::routing::{Fence, Profile};

/// Active navigation driving mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavMode {
    #[default]
    Live,
    StepThrough,
    Demo,
}

/// Separate positioning confidence axis. Changes how phases are drawn and
/// which automatic actions are permitted without changing the trip phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    #[default]
    None,
    Poor,
    Fair,
    High,
}

impl Confidence {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Poor => 1,
            Self::Fair => 2,
            Self::High => 3,
        }
    }
}

/// Stage within [`TripPhase::Guiding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManeuverStage {
    Cruise,
    Prepare,
    Imminent,
}

/// Stage within [`TripPhase::Transition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RideStage {
    Approach,
    Board,
    Waiting,
    Riding,
    WrongStop,
    Alight,
    Orient,
}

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeMode {
    ManualOrAuto,
    ManualOnly,
}

/// Top-level active-navigation phase.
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
    Ended,
}

/// Icon glyph identifier mapped by shells to their icon sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Glyph {
    Start,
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

/// Visual tone of the navigation banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Route,
    Attention,
    Success,
}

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
        let lang = match locale {
            Locale::Ja => "ja",
            Locale::En => "en",
        };
        Self { text, lang }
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
    /// Pinned landmark POI IDs (populated by G2 landmark selection).
    pub anchors: [Option<String>; 2],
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMode {
    #[default]
    Mute,
    Alerts,
    Full,
}

/// Minimum voice mode required to speak a cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceLevel {
    Alerts,
    Full,
}

/// Discrete haptic pattern class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Haptic {
    Tick,
    Double,
    Warning,
    Success,
    StepFreeBlocked,
}

impl Haptic {
    pub fn is_warning(self) -> bool {
        matches!(self, Self::Warning | Self::StepFreeBlocked)
    }
}

/// Discrete navigation cue kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CueKind {
    Prepare,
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

/// One discrete, deduplicated cue emitted by [`crate::nav::Trip`].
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

/// Tunable thresholds for [`crate::nav::Trip`].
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

/// Commands accepted by [`crate::nav::Trip::command`].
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

/// Errors returned by [`crate::nav::Trip`] commands.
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
