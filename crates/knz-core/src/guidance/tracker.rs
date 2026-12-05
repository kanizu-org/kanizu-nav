//! Progress tracking along an active route and off-route detection.
//!
//! The tracker is fed position observations (from any positioning tier) and
//! answers three questions: how far along is the traveller, which step are
//! they on, and have they left the route for long enough that it should be
//! recomputed.

use serde::Serialize;

use super::GuidedRoute;
use crate::package::levels::{LevelIdx, Levels};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackerConfig {
    /// Lateral distance tolerated before a fix counts as off-route.
    pub off_route_m: f32,
    /// The tolerance grows to this multiple of the fix's reported accuracy.
    pub accuracy_factor: f32,
    /// Consecutive off-route fixes required before a reroute is recommended.
    /// Rides out single bad fixes.
    pub off_route_fixes: u32,
    /// Within this distance of the destination the trip is complete.
    pub arrival_m: f32,
    /// How far behind the last matched position a fix may snap. Stops a
    /// noisy fix from dragging progress back to an earlier pass of a route
    /// that doubles back on itself.
    pub backtrack_m: f64,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self { off_route_m: 8.0, accuracy_factor: 1.5, off_route_fixes: 3, arrival_m: 4.0, backtrack_m: 15.0 }
    }
}

/// One position fix in the package frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    pub x: f32,
    pub y: f32,
    /// `None` when the positioning tier cannot tell the floor.
    pub level: Option<LevelIdx>,
    /// 1-sigma horizontal accuracy, when known.
    pub accuracy_m: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackState {
    OnRoute,
    /// Off the route, but not for long enough to act on.
    Drifting,
    /// Off the route for `off_route_fixes` consecutive fixes: recompute.
    OffRoute,
    Arrived,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Progress {
    pub state: TrackState,
    /// Closest point on the route, in the package frame.
    pub matched_xyz: [f32; 3],
    pub distance_from_route_m: f32,
    /// Distance walked along the route to the matched point.
    pub progress_m: f64,
    pub remaining_m: f64,
    pub remaining_s: f64,
    /// Index into [`GuidedRoute::steps`] of the step in progress.
    pub step_index: usize,
    /// The fix reports a storey the route does not pass through nearby.
    pub wrong_floor: bool,
    pub reroute_recommended: bool,
}

/// Two candidate matches this close in lateral distance count as tied.
const TIE_M: f32 = 1e-3;

#[derive(Debug, Clone)]
pub struct RouteTracker {
    config: TrackerConfig,
    progress_m: f64,
    off_route_streak: u32,
}

impl RouteTracker {
    pub fn new(config: TrackerConfig) -> Self {
        Self { config, progress_m: 0.0, off_route_streak: 0 }
    }

    /// Forgets all progress; call when a new route replaces the active one.
    pub fn reset(&mut self) {
        self.progress_m = 0.0;
        self.off_route_streak = 0;
    }

    /// Metres walked along the route as of the last [`update`](Self::update);
    /// zero after a [`reset`](Self::reset).
    pub fn progress_m(&self) -> f64 {
        self.progress_m
    }

    pub fn update(&mut self, route: &GuidedRoute, levels: &Levels, fix: Observation) -> Progress {
        let total_m = route.cumulative_m.last().copied().unwrap_or(0.0);
        let floor_matches = |level: LevelIdx| fix.level.is_none_or(|observed| levels.same_floor(observed, level));

        // Closest point over all segments on the observed floor, ahead of
        // (or just behind) the last matched position.
        let on_floor = |level: LevelIdx| fix.level.is_some_and(|observed| levels.same_floor(observed, level));
        let mut best: Option<(f32, bool, f64, [f32; 3])> = None;
        let mut best_any_floor = f32::INFINITY;
        for i in 1..route.points.len() {
            let (p, q) = (route.points[i - 1], route.points[i]);
            let (ax, ay) = (p.xyz[0], p.xyz[1]);
            let (dx, dy) = (q.xyz[0] - ax, q.xyz[1] - ay);
            let len_sq = dx * dx + dy * dy;
            let t = if len_sq > 1e-9 {
                (((fix.x - ax) * dx + (fix.y - ay) * dy) / len_sq).clamp(0.0, 1.0)
            } else if on_floor(q.level) && !on_floor(p.level) {
                // A vertical ride has no horizontal extent to project onto:
                // the observed storey says which end the traveller is at.
                1.0
            } else {
                0.0
            };
            let matched = [ax + dx * t, ay + dy * t, p.xyz[2] + (q.xyz[2] - p.xyz[2]) * t];
            let distance = (fix.x - matched[0]).hypot(fix.y - matched[1]);
            best_any_floor = best_any_floor.min(distance);

            let along = route.cumulative_m[i - 1] + (route.cumulative_m[i] - route.cumulative_m[i - 1]) * f64::from(t);
            if !(floor_matches(p.level) || floor_matches(q.level)) || along < self.progress_m - self.config.backtrack_m {
                continue;
            }
            // Passes stacked over each other tie on distance; the one whose
            // matched end is on the observed storey is where the traveller is.
            let level_match = on_floor(if t < 0.5 { p.level } else { q.level });
            let better = |(d, m, ..): (f32, bool, f64, [f32; 3])| if (distance - d).abs() <= TIE_M && level_match != m { level_match } else { distance < d };
            if best.is_none_or(better) {
                best = Some((distance, level_match, along, matched));
            }
        }

        let tolerance = self.config.off_route_m.max(fix.accuracy_m.unwrap_or(0.0) * self.config.accuracy_factor);
        let wrong_floor = best.is_none() && best_any_floor.is_finite();
        let (distance, _, along, matched) = best.unwrap_or_else(|| {
            let start = route.points.first().map_or([0.0; 3], |p| p.xyz);
            (f32::INFINITY, false, self.progress_m, start)
        });
        let on_route = distance <= tolerance;
        if on_route {
            self.progress_m = along;
            self.off_route_streak = 0;
        } else {
            self.off_route_streak += 1;
        }

        let progress_m = self.progress_m;
        let remaining_m = (total_m - progress_m).max(0.0);
        let state = if on_route && remaining_m <= f64::from(self.config.arrival_m) {
            TrackState::Arrived
        } else if on_route {
            TrackState::OnRoute
        } else if self.off_route_streak >= self.config.off_route_fixes {
            TrackState::OffRoute
        } else {
            TrackState::Drifting
        };

        // The step in progress is the first one not yet completed.
        let step_index = route.steps.iter().position(|s| s.cumulative_m > progress_m + 1e-6).unwrap_or(route.steps.len().saturating_sub(1));
        let remaining_s = if total_m > 0.0 { route.summary.duration_s * remaining_m / total_m } else { 0.0 };
        Progress {
            state,
            matched_xyz: matched,
            distance_from_route_m: distance,
            progress_m,
            remaining_m,
            remaining_s,
            step_index,
            wrong_floor,
            reroute_recommended: state == TrackState::OffRoute,
        }
    }
}
