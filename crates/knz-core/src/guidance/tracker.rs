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
/// Forward window (metres) scanned around the last matched segment before falling back to a full scan.
const LOCAL_WINDOW_AHEAD_M: f64 = 60.0;
/// Minimum segment count searched on each side of the last matched segment.
const LOCAL_WINDOW_MIN_SEGS: usize = 16;

/// Accurate step-summed remaining duration: sums `Step.duration_s` across all
/// remaining steps and interpolates only the step currently in progress, so
/// fixed waits (e.g. a 30 s elevator call) are never smeared across walking legs.
pub fn remaining_duration_s(route: &GuidedRoute, step_index: usize, progress_m: f64) -> f64 {
    let Some(cur) = route.steps.get(step_index) else {
        return 0.0;
    };
    let cur_rem = if cur.distance_m > 1e-6 {
        let frac = ((cur.cumulative_m - progress_m) / cur.distance_m).clamp(0.0, 1.0);
        cur.duration_s * frac
    } else if progress_m + 1e-6 < cur.cumulative_m {
        cur.duration_s
    } else {
        0.0
    };
    let tail: f64 = route.steps[step_index + 1..].iter().map(|s| s.duration_s).sum();
    (cur_rem + tail).max(0.0)
}

#[derive(Clone, Copy)]
struct SegmentHit {
    distance: f32,
    level_match: bool,
    along: f64,
    matched: [f32; 3],
    seg: usize,
}

#[derive(Debug, Clone)]
pub struct RouteTracker {
    config: TrackerConfig,
    progress_m: f64,
    off_route_streak: u32,
    /// Last matched polyline segment index (`1..route.points.len()`), for O(1) local windowing.
    last_seg: Option<usize>,
}

impl RouteTracker {
    pub fn new(config: TrackerConfig) -> Self {
        Self { config, progress_m: 0.0, off_route_streak: 0, last_seg: None }
    }

    /// Forgets all progress; call when a new route replaces the active one.
    pub fn reset(&mut self) {
        self.progress_m = 0.0;
        self.off_route_streak = 0;
        self.last_seg = None;
    }

    /// Metres walked along the route as of the last [`update`](Self::update);
    /// zero after a [`reset`](Self::reset).
    pub fn progress_m(&self) -> f64 {
        self.progress_m
    }

    /// Polyline segment index (`1..route.points.len()`) matched by the last on-route fix.
    pub fn matched_segment(&self) -> Option<usize> {
        self.last_seg
    }

    pub fn set_progress(&mut self, progress_m: f64, last_seg: Option<usize>) {
        self.progress_m = progress_m.max(0.0);
        self.off_route_streak = 0;
        self.last_seg = last_seg;
    }

    fn scan_range(route: &GuidedRoute, levels: &Levels, fix: Observation, min_along: f64, range: std::ops::RangeInclusive<usize>) -> (Option<SegmentHit>, f32) {
        let floor_matches = |level: LevelIdx| fix.level.is_none_or(|observed| levels.same_floor(observed, level));
        let on_floor = |level: LevelIdx| fix.level.is_some_and(|observed| levels.same_floor(observed, level));
        let mut best: Option<SegmentHit> = None;
        let mut best_any_floor = f32::INFINITY;
        for i in range {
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
            if !(floor_matches(p.level) || floor_matches(q.level)) || along < min_along {
                continue;
            }
            // Passes stacked over each other tie on distance; the one whose
            // matched end is on the observed storey is where the traveller is.
            let level_match = on_floor(if t < 0.5 { p.level } else { q.level });
            let better = |prev: SegmentHit| {
                if (distance - prev.distance).abs() <= TIE_M && level_match != prev.level_match {
                    level_match
                } else {
                    distance < prev.distance
                }
            };
            if best.is_none_or(better) {
                best = Some(SegmentHit { distance, level_match, along, matched, seg: i });
            }
        }
        (best, best_any_floor)
    }

    pub fn update(&mut self, route: &GuidedRoute, levels: &Levels, fix: Observation) -> Progress {
        let total_m = route.cumulative_m.last().copied().unwrap_or(0.0);
        let tolerance = self.config.off_route_m.max(fix.accuracy_m.unwrap_or(0.0) * self.config.accuracy_factor);
        let min_along = self.progress_m - self.config.backtrack_m;
        let last_idx = route.points.len().saturating_sub(1);

        let (best, best_any_floor) = if last_idx == 0 {
            // The route starts where it ends: with no segment to scan, the
            // distance to its one point is the distance from the route.
            route.points.first().map_or((None, f32::INFINITY), |p| {
                let distance = (fix.x - p.xyz[0]).hypot(fix.y - p.xyz[1]);
                let on_floor = fix.level.is_none_or(|observed| levels.same_floor(observed, p.level));
                (on_floor.then_some(SegmentHit { distance, level_match: true, along: 0.0, matched: p.xyz, seg: 0 }), distance)
            })
        } else if let Some(seg) = self.last_seg.filter(|&s| s >= 1 && s <= last_idx) {
            let anchor_m = route.cumulative_m[seg];
            let back_m = self.config.backtrack_m.max(20.0);
            let mut lo = seg;
            while lo > 1 && (seg - lo < LOCAL_WINDOW_MIN_SEGS || anchor_m - route.cumulative_m[lo - 1] <= back_m) {
                lo -= 1;
            }
            let mut hi = seg;
            while hi < last_idx && (hi - seg < LOCAL_WINDOW_MIN_SEGS || route.cumulative_m[hi] - anchor_m <= LOCAL_WINDOW_AHEAD_M) {
                hi += 1;
            }
            let (local_best, local_any) = Self::scan_range(route, levels, fix, min_along, lo..=hi);
            if local_best.is_some_and(|hit| hit.distance <= tolerance) || (lo == 1 && hi == last_idx) {
                (local_best, local_any)
            } else {
                Self::scan_range(route, levels, fix, min_along, 1..=last_idx)
            }
        } else {
            Self::scan_range(route, levels, fix, min_along, 1..=last_idx)
        };

        let wrong_floor = best.is_none() && best_any_floor.is_finite();
        let (distance, along, matched, matched_seg) = best.map_or_else(
            || {
                let start = route.points.first().map_or([0.0; 3], |p| p.xyz);
                (f32::INFINITY, self.progress_m, start, 0)
            },
            |hit| (hit.distance, hit.along, hit.matched, hit.seg),
        );
        let on_route = distance <= tolerance;
        if on_route {
            self.progress_m = along;
            self.off_route_streak = 0;
            if matched_seg > 0 {
                self.last_seg = Some(matched_seg);
            }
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
        let remaining_s = remaining_duration_s(route, step_index, progress_m);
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
