//! `knz-nav` — active navigation state machine (`Trip`), compact `NavState`
//! snapshots, `Copy` `NavView` bridge view, and demo timeline pacing.
//!
//! Separated from `knz-core` so `Trip`'s 1–10 Hz state machine compiles at the
//! workspace size-optimised profile (`opt-level = "s"`) while `knz-core` keeps
//! `opt-level = 3` for routing and search hot paths.

#![forbid(unsafe_code)]

pub mod landmarks;
pub mod phrases;
pub mod trip;
pub mod types;

pub use knz_core::nav::{estimate_flag, EstimateTier, MotionState, PositionEstimateView, VerticalDirection, VerticalMode};
pub use landmarks::{chunk_steps, EscalatorBank, Landmark, LandmarkIndex, Relation, StepChunk, MAX_CHUNK_STEPS};
pub use trip::Trip;
pub use types::{
    camera_intent, nav_stage, nav_view_flag, Arrival, Banner, BannerText, Confidence, Cue, CueKind, Glyph, Haptic, Hud, LevelRef, Lookahead, ManeuverStage,
    NavError, NavMode, NavState, NavView, Prompt, RerouteDecision, RerouteOffer, RerouteReason, ResumeMode, RideStage, StripSegment, Tone, TransitionState,
    TripCommand, TripConfig, TripOptions, TripPhase, VoiceLevel, VoiceMode,
};
