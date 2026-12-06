//! Active navigation state machine (`Trip`), compact `NavState` snapshots,
//! `Copy` `NavView` bridge view, and crate-boundary `PositionEstimateView`.

pub mod estimate;
pub mod trip;
pub mod types;

pub use estimate::{estimate_flag, EstimateTier, MotionState, PositionEstimateView};
pub use trip::Trip;
pub use types::{
    camera_intent, nav_stage, nav_view_flag, Arrival, Banner, BannerText, Confidence, Cue, CueKind, Glyph, Haptic, Hud, LevelRef, Lookahead, ManeuverStage,
    NavError, NavMode, NavState, NavView, Prompt, RerouteDecision, RerouteOffer, RerouteReason, ResumeMode, RideStage, StripSegment, Tone, TransitionState,
    TripCommand, TripConfig, TripOptions, TripPhase, VoiceLevel, VoiceMode,
};
