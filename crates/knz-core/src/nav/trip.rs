//! Active navigation state machine (`knz_core::nav::Trip`).
//!
//! Pure, clock-free, I/O-free state machine that turns [`PositionEstimateView`]
//! fixes and time ticks into compact [`NavState`] snapshots, deduplicated
//! [`Cue`] events, and a `Copy` [`NavView`] for the map camera bridge.

use crate::guidance::tracker::{remaining_duration_s, RouteTracker, TrackerConfig};
use crate::guidance::{GuidedRoute, Maneuver, RouteTransition, Step, VerticalDirection};
use crate::package::levels::{LevelIdx, Levels};
use crate::package::manifest::Locale;
use crate::package::LoadedPackage;
use crate::routing::graph::{ConnectorKind, DoorSide, Graph, NO_ASSET};
use crate::routing::Profile;

use super::estimate::{EstimateTier, MotionState, PositionEstimateView};
use super::types::{
    camera_intent, nav_stage, nav_view_flag, Arrival, Banner, BannerText, Confidence, Cue, CueKind, Glyph, Haptic, Hud, LevelRef, Lookahead, ManeuverStage,
    NavError, NavMode, NavState, NavView, Prompt, RerouteDecision, RerouteOffer, RerouteReason, ResumeMode, RideStage, StripSegment, Tone, TransitionState,
    TripCommand, TripConfig, TripOptions, TripPhase, VoiceLevel,
};

const DEFAULT_SPEED_MPS: f32 = 1.25;

#[derive(Debug, Clone)]
struct DemoHop {
    start_m: f64,
    end_m: f64,
    boarding_s: f64,
    move_s: f64,
    start_s: f64,
    edge_id: u32,
    from_node_id: u32,
    to_node_id: u32,
    is_vertical: bool,
}

#[derive(Debug, Clone)]
struct DemoTimeline {
    hops: Vec<DemoHop>,
    total_s: f64,
}

impl DemoTimeline {
    fn build(graph: &Graph, route: &GuidedRoute) -> Self {
        let mut hops = Vec::with_capacity(route.hop_edges.len());
        let mut clock_s = 0.0f64;
        let mut pt_idx = 0usize;
        for (h, &edge_idx) in route.hop_edges.iter().enumerate() {
            let start_pt = pt_idx;
            while pt_idx + 1 < route.points.len() && route.points[pt_idx + 1].hop as usize == h {
                pt_idx += 1;
            }
            let end_pt = pt_idx;
            let start_m = route.cumulative_m.get(start_pt).copied().unwrap_or(0.0);
            let end_m = route.cumulative_m.get(end_pt).copied().unwrap_or(start_m);
            let edge = graph.edge(edge_idx);
            let boarding_s = f64::from(route.hop_boarding_s.get(h).copied().unwrap_or(0.0)).max(0.0);
            let dur_s = f64::from(route.hop_durations_s.get(h).copied().unwrap_or(edge.time_s)).max(0.1);
            let move_s = (dur_s - boarding_s).max(0.2);
            let is_vertical = matches!(edge.connector, Some(ConnectorKind::Elevator | ConnectorKind::Escalator | ConnectorKind::Stairs | ConnectorKind::Ramp));
            // Determine direction of traversal for node IDs.
            let from_xyz = route.points.get(start_pt).map_or([0.0; 3], |p| p.xyz);
            let edge_from_xyz = graph.node_xyz(edge.from);
            let same_start =
                (from_xyz[0] - edge_from_xyz[0]).abs() < 1e-2 && (from_xyz[1] - edge_from_xyz[1]).abs() < 1e-2 && (from_xyz[2] - edge_from_xyz[2]).abs() < 1e-2;
            let (from_node, to_node) = if same_start { (edge.from, edge.to) } else { (edge.to, edge.from) };
            hops.push(DemoHop {
                start_m,
                end_m,
                boarding_s,
                move_s,
                start_s: clock_s,
                edge_id: edge.id,
                from_node_id: graph.node_id(from_node),
                to_node_id: graph.node_id(to_node),
                is_vertical,
            });
            clock_s += boarding_s + move_s;
        }
        Self { hops, total_s: clock_s }
    }

    fn sample(&self, route: &GuidedRoute, elapsed_s: f64, now_ms: i64, seq: u64) -> PositionEstimateView {
        if self.hops.is_empty() {
            let p = route.points.first().copied();
            return PositionEstimateView {
                seq,
                timestamp_ms: now_ms,
                tier: EstimateTier::Manual,
                xyz: p.map_or([0.0; 3], |pt| pt.xyz),
                level: p.map(|pt| pt.level),
                floor_locked: true,
                floor_confidence: 1.0,
                accuracy_m: 1.5,
                heading_deg: None,
                heading_confidence: 0.0,
                speed_mps: Some(0.0),
                motion: MotionState::Stationary,
                node_id: route.steps.first().map_or(0, |s| s.from_node_id),
                edge_id: None,
                baro_altitude_m: p.map(|pt| pt.xyz[2]),
                baro_quarantined: false,
                baro_transition_confirmed: false,
                radio_accepted: true,
                flags: 0,
            };
        }
        let clamped_s = elapsed_s.clamp(0.0, self.total_s);
        let hop = self.hops.iter().find(|h| clamped_s < h.start_s + h.boarding_s + h.move_s).unwrap_or_else(|| self.hops.last().expect("non-empty"));
        let local_s = (clamped_s - hop.start_s).max(0.0);
        let finished = elapsed_s >= self.total_s - 1e-6;
        let (m, speed_mps, motion, node_id, edge_id) = if finished {
            (hop.end_m, 0.0f32, MotionState::Stationary, hop.to_node_id, Some(hop.edge_id))
        } else if local_s < hop.boarding_s {
            // Honest boarding dwell (e.g. waiting for an elevator car).
            (hop.start_m, 0.0f32, MotionState::Stationary, hop.from_node_id, Some(hop.edge_id))
        } else {
            let move_t = ((local_s - hop.boarding_s) / hop.move_s).clamp(0.0, 1.0);
            let m = hop.start_m + (hop.end_m - hop.start_m) * move_t;
            let spd = ((hop.end_m - hop.start_m) / hop.move_s) as f32;
            let motion = if hop.is_vertical { MotionState::Riding } else { MotionState::Walking };
            let node_id = if move_t < 0.5 { hop.from_node_id } else { hop.to_node_id };
            (m, spd, motion, node_id, Some(hop.edge_id))
        };
        let (xyz, level, _) = point_at_m(route, m);
        let bearing = tangent_bearing_deg(route, m, 2.0);
        PositionEstimateView {
            seq,
            timestamp_ms: now_ms,
            tier: EstimateTier::Sensor,
            xyz,
            level: Some(level),
            floor_locked: true,
            floor_confidence: 1.0,
            accuracy_m: 1.5,
            heading_deg: Some(bearing),
            heading_confidence: 0.9,
            speed_mps: Some(speed_mps),
            motion,
            node_id,
            edge_id,
            baro_altitude_m: Some(xyz[2]),
            baro_quarantined: false,
            baro_transition_confirmed: false,
            radio_accepted: true,
            flags: 0,
        }
    }
}

/// Active-navigation state machine.
#[derive(Debug, Clone)]
pub struct Trip {
    route: GuidedRoute,
    tracker: RouteTracker,
    config: TripConfig,
    options: TripOptions,
    state: NavState,
    nav_view: NavView,

    // Clocks & sequences
    started_ms: i64,
    last_now_ms: i64,
    last_fix_ms: Option<i64>,
    cue_seq: u64,
    last_non_warning_haptic_ms: Option<i64>,

    // Confidence & auto step-through hysteresis
    confidence: Confidence,
    pending_confidence: Option<(Confidence, i64)>,
    high_since_ms: Option<i64>,
    auto_step_through: bool,
    blackout_cue_emitted: bool,
    pdr_since_anchor_m: f64,

    // Motion & speed estimation
    speed_mps: f32,
    last_fix_xyz: Option<[f32; 3]>,
    last_estimate: Option<PositionEstimateView>,
    stationary_since_ms: Option<i64>,

    // Maneuver & transition tracking
    done_steps: Vec<bool>,
    prepared_steps: Vec<bool>,
    imminent_steps: Vec<bool>,
    completed_transitions: Vec<bool>,
    boarded_transitions: Vec<bool>,
    alighted_transitions: Vec<bool>,
    arrived_emitted: bool,

    // Active transition sub-state
    waiting_since_ms: Option<i64>,
    riding_since_ms: Option<i64>,
    wrong_stop_level: Option<LevelIdx>,
    wrong_stop_announced: Option<LevelIdx>,
    baro_plateau_alt: Option<(f32, i64)>,
    orient_started_ms: Option<i64>,
    orient_start_xyz: [f32; 3],
    orient_start_progress_m: f64,
    orient_wrong_way: bool,
    orient_wrong_way_emitted: bool,

    // Off-route hysteresis & reroute policy
    drift_start_ms: Option<i64>,
    drift_start_xyz: [f32; 3],
    reroute_needed: bool,
    reroute_timestamps: Vec<i64>,
    pending_offer: Option<RerouteOffer>,

    // Wrong-floor hysteresis
    wrong_floor_since_ms: Option<i64>,
    wrong_floor_observed: Option<LevelIdx>,
    wrong_floor_cue_emitted: bool,

    // Pause / End undo state
    pre_pause_phase: Option<TripPhase>,
    pause_on_route_start_m: Option<f64>,
    pre_end_phase: Option<TripPhase>,
    ended_at_ms: Option<i64>,

    // Destination-edge arrival guard metadata
    destination_edge_ids: Vec<u32>,
    destination_node_id: u32,
    destination_from_node_id: Option<u32>,

    // Demo pacer
    demo: DemoTimeline,
    demo_seq: u64,

    // Static HUD strip template
    strip_template: Vec<StripSegment>,
}

impl Trip {
    pub fn start(pkg: &LoadedPackage, guided: GuidedRoute, options: TripOptions, now_ms: i64) -> Self {
        Self::start_with_config(pkg, guided, options, TripConfig::default(), now_ms)
    }

    #[inline(never)]
    pub fn start_with_config(pkg: &LoadedPackage, guided: GuidedRoute, options: TripOptions, config: TripConfig, now_ms: i64) -> Self {
        let tracker = RouteTracker::new(TrackerConfig {
            off_route_m: config.off_route_m,
            accuracy_factor: config.off_route_accuracy_factor,
            arrival_m: config.arrival_min_m,
            ..TrackerConfig::default()
        });
        let step_count = guided.steps.len();
        let tr_count = guided.transitions.len();
        let (destination_edge_ids, destination_node_id, destination_from_node_id) = destination_guard_metadata(pkg.graph(), &guided);
        let demo = DemoTimeline::build(pkg.graph(), &guided);
        let strip_template = build_strip(pkg, &guided);

        let initial_phase = if step_count <= 2 && guided.summary.distance_m <= 1e-3 {
            TripPhase::Arriving
        } else {
            let first_maneuver = next_decision_step(&guided, &vec![false; step_count], 0.0, config.maneuver_done_m);
            TripPhase::Guiding { maneuver: first_maneuver as u32, stage: ManeuverStage::Cruise }
        };
        let initial_confidence = match options.mode {
            NavMode::Demo => Confidence::High,
            NavMode::Live | NavMode::StepThrough => Confidence::None,
        };

        let start_pt = guided.points.first().copied();
        let start_xyz = start_pt.map_or([0.0; 3], |p| p.xyz);
        let start_level = start_pt.map(|p| p.level);

        let mut trip = Self {
            route: guided,
            tracker,
            config,
            options,
            state: NavState {
                seq: 1,
                fence: crate::routing::Fence { package_generation: 0, overlay_revision: 0 },
                mode: options.mode,
                phase: initial_phase,
                confidence: initial_confidence,
                banner: Banner {
                    glyph: Glyph::Start,
                    chained: None,
                    countdown_m: None,
                    approximate: false,
                    primary: BannerText::new("", options.locale),
                    lookahead: None,
                    tone: Tone::Route,
                    anchors: [None, None],
                },
                hud: Hud { remaining_m: 0.0, remaining_s: 0.0, progress: 0.0, floor_changes_left: 0, strip: strip_template.clone(), strip_at: 0.0 },
                transition: None,
                prompt: None,
                arrival: None,
                cues: Vec::new(),
                undo_end_until_ms: None,
                step_index: 0,
                step_count: step_count as u32,
                progress_m: 0.0,
                locale: options.locale,
                voice: options.voice,
            },
            nav_view: NavView {
                active: true,
                matched_xyz: start_xyz,
                raw_xyz: start_xyz,
                accuracy_m: 0.0,
                level: start_level,
                tangent_deg: 0.0,
                speed_mps: 0.0,
                progress_m: 0.0,
                to_maneuver_m: 0.0,
                stage: nav_stage::CRUISE,
                ride_fraction: 0.0,
                exit_axis_deg: None,
                transition_index: u32::MAX,
                transition_asset: NO_ASSET,
                step_index: 0,
                confidence: initial_confidence.as_u8(),
                mode: mode_u8(options.mode),
                camera_intent: if options.mode == NavMode::StepThrough { camera_intent::STEP_FRAME } else { camera_intent::FOLLOW },
                flags: 0,
                anchors: [u32::MAX; 2],
            },
            started_ms: now_ms,
            last_now_ms: now_ms,
            last_fix_ms: None,
            cue_seq: 0,
            last_non_warning_haptic_ms: None,
            confidence: initial_confidence,
            pending_confidence: None,
            high_since_ms: None,
            auto_step_through: false,
            blackout_cue_emitted: false,
            pdr_since_anchor_m: 0.0,
            speed_mps: DEFAULT_SPEED_MPS,
            last_fix_xyz: None,
            last_estimate: None,
            stationary_since_ms: None,
            done_steps: vec![false; step_count],
            prepared_steps: vec![false; step_count],
            imminent_steps: vec![false; step_count],
            completed_transitions: vec![false; tr_count],
            boarded_transitions: vec![false; tr_count],
            alighted_transitions: vec![false; tr_count],
            arrived_emitted: false,
            waiting_since_ms: None,
            riding_since_ms: None,
            wrong_stop_level: None,
            wrong_stop_announced: None,
            baro_plateau_alt: None,
            orient_started_ms: None,
            orient_start_xyz: start_xyz,
            orient_start_progress_m: 0.0,
            orient_wrong_way: false,
            orient_wrong_way_emitted: false,
            drift_start_ms: None,
            drift_start_xyz: start_xyz,
            reroute_needed: false,
            reroute_timestamps: Vec::new(),
            pending_offer: None,
            wrong_floor_since_ms: None,
            wrong_floor_observed: None,
            wrong_floor_cue_emitted: false,
            pre_pause_phase: None,
            pause_on_route_start_m: None,
            pre_end_phase: None,
            ended_at_ms: None,
            destination_edge_ids,
            destination_node_id,
            destination_from_node_id,
            demo,
            demo_seq: 0,
            strip_template,
        };
        trip.state.fence = trip.route.fence;
        trip.rebuild_snapshot(pkg, now_ms, start_xyz, start_xyz, 0.0, start_level, false);
        trip
    }

    pub fn state(&self) -> &NavState {
        &self.state
    }

    pub fn nav_view(&self) -> NavView {
        self.nav_view
    }

    pub fn route(&self) -> &GuidedRoute {
        &self.route
    }

    pub fn options(&self) -> TripOptions {
        self.options
    }

    pub fn progress_m(&self) -> f64 {
        self.tracker.progress_m()
    }

    pub fn is_ended(&self) -> bool {
        matches!(self.state.phase, TripPhase::Ended)
    }

    /// True when the trip's off-route hysteresis has fired and the host should
    /// compute a candidate reroute from the traveller's current position to
    /// [`GuidedRoute::destination`] and pass it to [`evaluate_reroute`](Self::evaluate_reroute).
    pub fn reroute_needed(&self) -> bool {
        self.reroute_needed
    }

    /// Clears the pending reroute-needed flag (e.g. if planning failed).
    pub fn clear_reroute_needed(&mut self) {
        self.reroute_needed = false;
    }

    /// Matched node ID for replanning from the traveller's current spot.
    pub fn current_origin_node(&self, pkg: &LoadedPackage) -> Option<crate::routing::graph::NodeIdx> {
        if let Some(est) = self.last_estimate {
            if let Some(node) = pkg.graph().node_index(est.node_id) {
                return Some(node);
            }
            if let Some(level) = est.level {
                if let Some(snap) = pkg.snap_xy(est.xyz[0], est.xyz[1], level, crate::routing::spatial::LevelScope::Floor, 30.0) {
                    return Some(snap.node);
                }
            }
        }
        self.route.steps.get(self.state.step_index as usize).map(|s| s.from_node)
    }

    /// Feeds one fresh [`PositionEstimateView`] into the state machine.
    #[inline(never)]
    pub fn on_estimate(&mut self, pkg: &LoadedPackage, estimate: &PositionEstimateView) -> &NavState {
        self.state.cues.clear();
        let now_ms = estimate.timestamp_ms.max(self.last_now_ms);
        self.last_now_ms = now_ms;

        if matches!(self.state.phase, TripPhase::Ended) {
            return &self.state;
        }

        let prev_fix_ms = self.last_fix_ms;
        self.last_fix_ms = Some(now_ms);

        // Update speed estimate & PDR drift counter.
        let moved_since_prev = if let Some(prev_xyz) = self.last_fix_xyz {
            let d = (estimate.xyz[0] - prev_xyz[0]).hypot(estimate.xyz[1] - prev_xyz[1]);
            if let Some(prev_t) = prev_fix_ms {
                let dt_s = (now_ms - prev_t) as f32 / 1000.0;
                if dt_s > 0.05 && dt_s < 10.0 {
                    let inst = (d / dt_s).clamp(0.0, 4.0);
                    self.speed_mps = self.speed_mps * 0.6 + inst * 0.4;
                }
            }
            f64::from(d)
        } else {
            0.0
        };
        if let Some(spd) = estimate.speed_mps.filter(|s| s.is_finite() && *s >= 0.0) {
            self.speed_mps = spd.clamp(0.0, 4.0);
        }
        if estimate.tier.is_tier0() || estimate.radio_accepted {
            self.pdr_since_anchor_m = 0.0;
        } else {
            self.pdr_since_anchor_m += moved_since_prev;
        }
        if self.speed_mps < 0.3 {
            self.stationary_since_ms.get_or_insert(now_ms);
        } else {
            self.stationary_since_ms = None;
        }
        self.last_fix_xyz = Some(estimate.xyz);
        self.last_estimate = Some(*estimate);

        // Confidence update with hysteresis (Tier 0 upgrades immediately).
        let raw_conf = self.classify_confidence(now_ms, Some(*estimate));
        self.update_confidence(raw_conf, now_ms, estimate.tier.is_tier0());
        self.check_step_through_recovery(now_ms);

        // On Tier 0 manual/anchor fixes, restart the tracker so backward jumps succeed.
        if estimate.tier.is_tier0() {
            self.tracker.reset();
        }
        let progress = self.tracker.update(&self.route, pkg.levels(), estimate.to_tracker_observation());

        // Handle Paused: check auto-resume when back on route and moving along it.
        if let TripPhase::Paused { resume } = self.state.phase {
            if resume == ResumeMode::ManualOrAuto && progress.distance_from_route_m <= self.tolerance(estimate.accuracy_m) && !progress.wrong_floor {
                let start = *self.pause_on_route_start_m.get_or_insert(progress.progress_m);
                if progress.progress_m - start >= self.config.auto_resume_move_m {
                    self.pause_on_route_start_m = None;
                    self.state.phase = self.pre_pause_phase.take().unwrap_or(TripPhase::Guiding {
                        maneuver: next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m) as u32,
                        stage: ManeuverStage::Cruise,
                    });
                }
            } else {
                self.pause_on_route_start_m = None;
            }
            if matches!(self.state.phase, TripPhase::Paused { .. }) {
                self.state.seq += 1;
                self.rebuild_snapshot(pkg, now_ms, progress.matched_xyz, estimate.xyz, estimate.accuracy_m, estimate.level, estimate.floor_locked);
                return &self.state;
            }
        }

        // If already Arrived, stay Arrived (no duplicate cues).
        if matches!(self.state.phase, TripPhase::Arrived) {
            self.state.seq += 1;
            self.rebuild_snapshot(pkg, now_ms, progress.matched_xyz, estimate.xyz, estimate.accuracy_m, estimate.level, estimate.floor_locked);
            return &self.state;
        }

        // Step-through mode ignores automatic phase progression unless auto-returned to Live.
        if self.options.mode == NavMode::StepThrough {
            self.state.seq += 1;
            self.rebuild_snapshot(pkg, now_ms, progress.matched_xyz, estimate.xyz, estimate.accuracy_m, estimate.level, estimate.floor_locked);
            return &self.state;
        }

        let levels = pkg.levels();
        let tolerance = self.tolerance(estimate.accuracy_m);

        // 1. Check wrong-floor hysteresis (outside transitions).
        let in_transition = matches!(self.state.phase, TripPhase::Transition { .. });
        if !in_transition && progress.wrong_floor && estimate.floor_locked {
            self.wrong_floor_since_ms.get_or_insert(now_ms);
            self.wrong_floor_observed = estimate.level;
            if now_ms.saturating_sub(self.wrong_floor_since_ms.unwrap_or(now_ms)) >= self.config.wrong_floor_duration_ms {
                let expected_level = self.expected_level_at(progress.progress_m);
                let obs_level = estimate.level.unwrap_or(expected_level);
                let observed = level_ref(levels, obs_level);
                let expected = level_ref(levels, expected_level);
                self.state.phase = TripPhase::WrongFloor { observed: observed.clone(), expected: expected.clone() };
                if !self.wrong_floor_cue_emitted {
                    self.wrong_floor_cue_emitted = true;
                    let spoken = self.wrong_floor_text(&observed.short_name, &expected.short_name);
                    self.emit_cue(CueKind::WrongFloor, None, Some(Haptic::Warning), Some(spoken), VoiceLevel::Alerts, None, now_ms);
                }
                self.state.seq += 1;
                self.rebuild_snapshot(pkg, now_ms, progress.matched_xyz, estimate.xyz, estimate.accuracy_m, estimate.level, estimate.floor_locked);
                return &self.state;
            }
        } else if !progress.wrong_floor {
            self.wrong_floor_since_ms = None;
            self.wrong_floor_observed = None;
            self.wrong_floor_cue_emitted = false;
            if matches!(self.state.phase, TripPhase::WrongFloor { .. }) {
                let man = next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m);
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
        }

        // 2. Active or entering vertical transition.
        let handled_transition = self.step_transition(pkg, estimate, &progress, now_ms);

        // 3. Off-route hysteresis (when not in Transition and not Arrived).
        if !handled_transition {
            self.step_off_route(estimate, &progress, tolerance, now_ms);
        }

        // 4. Arrival & Guiding progression (when not in Transition / OffRoute / WrongFloor).
        if !matches!(self.state.phase, TripPhase::Transition { .. } | TripPhase::OffRoute { .. } | TripPhase::WrongFloor { .. }) {
            self.step_guiding_and_arrival(pkg, estimate, &progress, now_ms);
        }

        self.state.seq += 1;
        self.rebuild_snapshot(pkg, now_ms, progress.matched_xyz, estimate.xyz, estimate.accuracy_m, estimate.level, estimate.floor_locked);
        &self.state
    }

    /// Time-driven state transitions: confidence ageing, 20 s blackout → StepThrough,
    /// elevator wait timer, Orient expiry, UndoEnd expiry, and Demo pacing.
    #[inline(never)]
    pub fn tick(&mut self, pkg: &LoadedPackage, now_ms: i64) -> &NavState {
        self.state.cues.clear();
        let now_ms = now_ms.max(self.last_now_ms);
        self.last_now_ms = now_ms;

        // Expire UndoEnd window.
        if matches!(self.state.phase, TripPhase::Ended) {
            if let Some(ended_at) = self.ended_at_ms {
                if now_ms.saturating_sub(ended_at) > self.config.undo_end_window_ms {
                    self.state.undo_end_until_ms = None;
                }
            }
            return &self.state;
        }

        // Demo mode: drive synthetic position honestly from Edge.time_s & boarding_s.
        if self.options.mode == NavMode::Demo && !matches!(self.state.phase, TripPhase::Paused { .. } | TripPhase::Arrived) {
            let elapsed_s = ((now_ms - self.started_ms).max(0) as f64 / 1000.0) * f64::from(self.options.demo_speed.max(0.05));
            self.demo_seq += 1;
            let sample = self.demo.sample(&self.route, elapsed_s, now_ms, self.demo_seq);
            return self.on_estimate(pkg, &sample);
        }

        // Age confidence in Live mode.
        if self.options.mode == NavMode::Live {
            let raw_conf = self.classify_confidence(now_ms, self.last_estimate);
            self.update_confidence(raw_conf, now_ms, false);

            let age_ms = match self.last_fix_ms {
                Some(t) => now_ms.saturating_sub(t),
                None => now_ms.saturating_sub(self.started_ms),
            };
            if age_ms >= self.config.fix_none_age_ms {
                self.confidence = Confidence::None;
                self.pending_confidence = None;
                self.high_since_ms = None;
                if self.options.mode == NavMode::Live {
                    self.options.mode = NavMode::StepThrough;
                    self.auto_step_through = true;
                    if !self.blackout_cue_emitted {
                        self.blackout_cue_emitted = true;
                        let spoken = match self.options.locale {
                            Locale::Ja => BannerText::new("位置情報が途切れました。手動案内に切り替えます", Locale::Ja),
                            Locale::En => BannerText::new("Position signal lost. Switching to step-through", Locale::En),
                        };
                        self.emit_cue(CueKind::ModeChanged, None, None, Some(spoken), VoiceLevel::Alerts, None, now_ms);
                    }
                }
            }
        } else {
            self.check_step_through_recovery(now_ms);
        }

        // Time-driven transition updates (Alight → Orient, Orient timeout, Waiting 90 s offer, ride_fraction fallback).
        if let TripPhase::Transition { transition, stage } = self.state.phase {
            let ti = transition as usize;
            if let Some(tr) = self.route.transitions.get(ti) {
                let tr_end_m = tr.end_m;
                let tr_ride_s = (tr.duration_s - tr.boarding_s).max(1.0);
                match stage {
                    RideStage::Alight => {
                        self.enter_orient(tr_end_m, self.tracker.progress_m(), self.nav_view.matched_xyz, now_ms);
                    }
                    RideStage::Orient => {
                        if !self.orient_wrong_way && self.orient_started_ms.is_some_and(|t| now_ms.saturating_sub(t) >= self.config.orient_duration_ms) {
                            self.finish_orient(ti, self.tracker.progress_m(), pkg.levels());
                        }
                    }
                    RideStage::Riding => {
                        // Advance time-based ride_fraction when barometer is absent.
                        if let Some(started) = self.riding_since_ms {
                            let frac = ((now_ms - started) as f64 / 1000.0 / tr_ride_s).clamp(0.0, 1.0) as f32;
                            if self.last_estimate.and_then(|e| e.baro_altitude_m).is_none() {
                                self.nav_view.ride_fraction = frac;
                            }
                        }
                    }
                    RideStage::Waiting => {
                        if let Some(since) = self.waiting_since_ms {
                            let waited_ms = now_ms.saturating_sub(since);
                            if waited_ms >= self.config.elevator_wait_offer_ms && self.options.profile != Profile::StepFree {
                                self.state.prompt = Some(Prompt::ElevatorWaitAlternative { waited_s: (waited_ms / 1000) as u32 });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        let matched = self.nav_view.matched_xyz;
        let raw = self.nav_view.raw_xyz;
        let acc = self.nav_view.accuracy_m;
        let lvl = self.nav_view.level;
        let locked = (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0;
        self.state.seq += 1;
        self.rebuild_snapshot(pkg, now_ms, matched, raw, acc, lvl, locked);
        &self.state
    }

    /// Applies an explicit user/host command.
    #[inline(never)]
    pub fn command(&mut self, pkg: &LoadedPackage, cmd: TripCommand, now_ms: i64) -> Result<&NavState, NavError> {
        self.state.cues.clear();
        let now_ms = now_ms.max(self.last_now_ms);
        self.last_now_ms = now_ms;

        match cmd {
            TripCommand::Pause => {
                if matches!(self.state.phase, TripPhase::Ended | TripPhase::Arrived) {
                    return Err(NavError::InvalidState("cannot pause an ended or arrived trip".into()));
                }
                if !matches!(self.state.phase, TripPhase::Paused { .. }) {
                    self.pre_pause_phase = Some(self.state.phase.clone());
                    self.pause_on_route_start_m = None;
                    self.drift_start_ms = None;
                    self.reroute_needed = false;
                    self.state.phase = TripPhase::Paused { resume: ResumeMode::ManualOrAuto };
                }
            }
            TripCommand::Resume => {
                if !matches!(self.state.phase, TripPhase::Paused { .. }) {
                    return Err(NavError::InvalidState("trip is not paused".into()));
                }
                self.pause_on_route_start_m = None;
                self.state.phase = self.pre_pause_phase.take().unwrap_or(TripPhase::Guiding {
                    maneuver: next_decision_step(&self.route, &self.done_steps, self.tracker.progress_m(), self.config.maneuver_done_m) as u32,
                    stage: ManeuverStage::Cruise,
                });
            }
            TripCommand::End => {
                if !matches!(self.state.phase, TripPhase::Ended) {
                    self.pre_end_phase = Some(self.state.phase.clone());
                    self.ended_at_ms = Some(now_ms);
                    self.state.undo_end_until_ms = Some(now_ms + self.config.undo_end_window_ms);
                    self.state.phase = TripPhase::Ended;
                }
            }
            TripCommand::UndoEnd => {
                if !matches!(self.state.phase, TripPhase::Ended) {
                    return Err(NavError::InvalidState("trip is not ended".into()));
                }
                let ended_at = self.ended_at_ms.ok_or(NavError::UndoExpired)?;
                if now_ms.saturating_sub(ended_at) > self.config.undo_end_window_ms {
                    self.state.undo_end_until_ms = None;
                    return Err(NavError::UndoExpired);
                }
                self.state.phase = self.pre_end_phase.take().unwrap_or(TripPhase::Guiding { maneuver: 1, stage: ManeuverStage::Cruise });
                self.ended_at_ms = None;
                self.state.undo_end_until_ms = None;
            }
            TripCommand::NextStep => {
                if matches!(self.state.phase, TripPhase::Ended) {
                    return Err(NavError::InvalidState("trip has ended".into()));
                }
                let next = (self.state.step_index as usize + 1).min(self.route.steps.len().saturating_sub(1));
                self.jump_to_step(pkg, next, now_ms);
            }
            TripCommand::PrevStep => {
                if matches!(self.state.phase, TripPhase::Ended) {
                    return Err(NavError::InvalidState("trip has ended".into()));
                }
                let prev = (self.state.step_index as usize).saturating_sub(1);
                self.jump_to_step(pkg, prev, now_ms);
            }
            TripCommand::AcceptReroute => {
                if !matches!(self.state.phase, TripPhase::OffRoute { .. }) && self.pending_offer.is_none() {
                    return Err(NavError::NoRerouteOffer);
                }
                self.pending_offer = None;
                self.drift_start_ms = None;
                self.reroute_needed = false;
                let man = next_decision_step(&self.route, &self.done_steps, self.tracker.progress_m(), self.config.maneuver_done_m);
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
            TripCommand::DeclineReroute => {
                if !matches!(self.state.phase, TripPhase::OffRoute { .. }) && self.pending_offer.is_none() {
                    return Err(NavError::NoRerouteOffer);
                }
                self.pending_offer = None;
                self.drift_start_ms = None;
                self.reroute_needed = false;
                let man = next_decision_step(&self.route, &self.done_steps, self.tracker.progress_m(), self.config.maneuver_done_m);
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
            TripCommand::ConfirmFloor { level_id } => {
                let confirmed = pkg.levels().index_of(&level_id).ok_or_else(|| NavError::UnknownLevel(level_id.clone()))?;
                self.wrong_floor_since_ms = None;
                self.wrong_floor_observed = None;
                self.wrong_floor_cue_emitted = false;
                let expected = self.expected_level_at(self.tracker.progress_m());
                if pkg.levels().same_floor(confirmed, expected) {
                    if matches!(self.state.phase, TripPhase::WrongFloor { .. }) {
                        let man = next_decision_step(&self.route, &self.done_steps, self.tracker.progress_m(), self.config.maneuver_done_m);
                        self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
                    }
                } else {
                    // Traveller confirmed they really are on a different storey: ask host to reroute.
                    self.reroute_needed = true;
                }
                self.nav_view.level = Some(confirmed);
                self.nav_view.flags |= nav_view_flag::FLOOR_LOCKED;
            }
            TripCommand::ConfirmArrival => {
                if matches!(self.state.phase, TripPhase::Ended) {
                    return Err(NavError::InvalidState("trip has ended".into()));
                }
                let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
                let last_seg = self.route.points.len().checked_sub(1).filter(|&i| i >= 1);
                self.tracker.set_progress(total_m, last_seg);
                self.state.phase = TripPhase::Arrived;
                if !self.arrived_emitted {
                    self.arrived_emitted = true;
                    let spoken = self.arrived_text();
                    self.emit_cue(
                        CueKind::Arrived,
                        Some(self.route.steps.len().saturating_sub(1) as u32),
                        Some(Haptic::Success),
                        Some(spoken),
                        VoiceLevel::Alerts,
                        None,
                        now_ms,
                    );
                }
            }
            TripCommand::SetOptions { mode, locale, voice, demo_speed } => {
                if let Some(m) = mode {
                    if m != self.options.mode {
                        self.options.mode = m;
                        self.auto_step_through = false;
                        if m == NavMode::Demo {
                            self.started_ms = now_ms;
                            self.confidence = Confidence::High;
                        }
                    }
                }
                if let Some(l) = locale {
                    self.options.locale = l;
                }
                if let Some(v) = voice {
                    self.options.voice = v;
                }
                if let Some(spd) = demo_speed.filter(|s| s.is_finite() && *s > 0.0) {
                    self.options.demo_speed = spd;
                }
            }
        }

        let matched = self.nav_view.matched_xyz;
        let raw = self.nav_view.raw_xyz;
        let acc = self.nav_view.accuracy_m;
        let lvl = self.nav_view.level;
        let locked = (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0;
        self.state.seq += 1;
        self.rebuild_snapshot(pkg, now_ms, matched, raw, acc, lvl, locked);
        Ok(&self.state)
    }

    /// Evaluates a candidate reroute computed by the host when [`reroute_needed`](Self::reroute_needed)
    /// is true. Applies it silently when within cost/rate budgets and fare gates are unchanged;
    /// otherwise enters [`TripPhase::OffRoute`] with an explicit [`RerouteOffer`].
    #[inline(never)]
    pub fn evaluate_reroute(&mut self, pkg: &LoadedPackage, candidate: GuidedRoute, now_ms: i64) -> RerouteDecision {
        self.reroute_needed = false;
        let now_ms = now_ms.max(self.last_now_ms);
        self.last_now_ms = now_ms;

        if !self.reroute_allowed() {
            return RerouteDecision::Suppressed;
        }

        let old_rem_m = (self.route.cumulative_m.last().copied().unwrap_or(0.0) - self.tracker.progress_m()).max(0.0);
        let step_idx = self.current_step_index(self.tracker.progress_m());
        let old_rem_s = remaining_duration_s(&self.route, step_idx, self.tracker.progress_m());

        let old_gates = remaining_gates(&self.route, self.tracker.progress_m());
        let new_gates = remaining_gates(&candidate, 0.0);
        let fare_gate_change = old_gates != new_gates;

        let new_s = candidate.summary.duration_s;
        let new_m = candidate.summary.distance_m;
        let delta_s = new_s - old_rem_s;
        let delta_m = new_m - old_rem_m;

        let within_budget = new_s <= old_rem_s * self.config.silent_reroute_max_ratio + 1e-6 && delta_s <= self.config.silent_reroute_max_extra_s + 1e-6;

        // Check rate limits for silent auto-reroutes (min 8 s spacing, max 2 per 60 s).
        self.reroute_timestamps.retain(|&t| now_ms.saturating_sub(t) <= self.config.reroute_window_ms);
        let spacing_ok = self.reroute_timestamps.last().is_none_or(|&t| now_ms.saturating_sub(t) >= self.config.reroute_min_spacing_ms);
        let count_ok = self.reroute_timestamps.len() < self.config.reroute_max_per_window;

        if !fare_gate_change && within_budget && spacing_ok && count_ok {
            self.reroute_timestamps.push(now_ms);
            self.replace_route(pkg, candidate, RerouteReason::SilentAuto, now_ms);
            RerouteDecision::AppliedSilent
        } else if !count_ok {
            // Two swaps inside 60 s: stop swapping, offer Fix instead of thrashing.
            self.drift_start_ms = None;
            self.state.prompt = Some(Prompt::FixPosition);
            RerouteDecision::Suppressed
        } else {
            let offer = RerouteOffer { delta_s, delta_m, new_duration_s: new_s, new_distance_m: new_m, fare_gate_change };
            self.pending_offer = Some(offer.clone());
            self.state.phase = TripPhase::OffRoute { offer: Some(offer.clone()) };
            let spoken = match self.options.locale {
                Locale::Ja => BannerText::new("ルートから外れました。新しいルートを確認してください", Locale::Ja),
                Locale::En => BannerText::new("Off route. Review the new route", Locale::En),
            };
            self.emit_cue(CueKind::OffRoute, None, Some(Haptic::Warning), Some(spoken), VoiceLevel::Alerts, None, now_ms);
            let matched = self.nav_view.matched_xyz;
            let raw = self.nav_view.raw_xyz;
            let acc = self.nav_view.accuracy_m;
            let lvl = self.nav_view.level;
            let locked = (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0;
            self.state.seq += 1;
            self.rebuild_snapshot(pkg, now_ms, matched, raw, acc, lvl, locked);
            RerouteDecision::Offered(offer)
        }
    }

    /// Emits a `StepFreeBlocked` warning cue (ADR-05) without dropping the current route.
    #[inline(never)]
    pub fn record_step_free_blocked(&mut self, pkg: &LoadedPackage, now_ms: i64) -> &NavState {
        let now_ms = now_ms.max(self.last_now_ms);
        self.last_now_ms = now_ms;
        self.reroute_needed = false;
        self.state.prompt = Some(Prompt::StepFreeBlocked);
        let spoken = match self.options.locale {
            Locale::Ja => BannerText::new("バリアフリールートが通行止めです。駅係員にお尋ねください", Locale::Ja),
            Locale::En => BannerText::new("Step-free route is blocked. Ask station staff for assistance", Locale::En),
        };
        self.emit_cue(CueKind::StepFreeBlocked, None, Some(Haptic::StepFreeBlocked), Some(spoken), VoiceLevel::Alerts, None, now_ms);
        let matched = self.nav_view.matched_xyz;
        let raw = self.nav_view.raw_xyz;
        let acc = self.nav_view.accuracy_m;
        let lvl = self.nav_view.level;
        let locked = (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0;
        self.state.seq += 1;
        self.rebuild_snapshot(pkg, now_ms, matched, raw, acc, lvl, locked);
        &self.state
    }

    /// Replaces the active route mid-trip while keeping `cue_seq` and session history intact.
    #[inline(never)]
    pub fn replace_route(&mut self, pkg: &LoadedPackage, guided: GuidedRoute, reason: RerouteReason, now_ms: i64) -> &NavState {
        let now_ms = now_ms.max(self.last_now_ms);
        self.last_now_ms = now_ms;
        let step_count = guided.steps.len();
        let tr_count = guided.transitions.len();
        let (destination_edge_ids, destination_node_id, destination_from_node_id) = destination_guard_metadata(pkg.graph(), &guided);
        self.demo = DemoTimeline::build(pkg.graph(), &guided);
        self.strip_template = build_strip(pkg, &guided);
        self.route = guided;
        self.tracker.reset();
        self.done_steps = vec![false; step_count];
        self.prepared_steps = vec![false; step_count];
        self.imminent_steps = vec![false; step_count];
        self.completed_transitions = vec![false; tr_count];
        self.boarded_transitions = vec![false; tr_count];
        self.alighted_transitions = vec![false; tr_count];
        self.arrived_emitted = false;
        self.waiting_since_ms = None;
        self.riding_since_ms = None;
        self.wrong_stop_level = None;
        self.wrong_stop_announced = None;
        self.baro_plateau_alt = None;
        self.orient_started_ms = None;
        self.orient_wrong_way = false;
        self.orient_wrong_way_emitted = false;
        self.drift_start_ms = None;
        self.reroute_needed = false;
        self.pending_offer = None;
        self.wrong_floor_since_ms = None;
        self.wrong_floor_observed = None;
        self.wrong_floor_cue_emitted = false;
        self.destination_edge_ids = destination_edge_ids;
        self.destination_node_id = destination_node_id;
        self.destination_from_node_id = destination_from_node_id;
        self.state.fence = self.route.fence;
        self.state.step_count = step_count as u32;
        self.state.prompt = None;

        let man = next_decision_step(&self.route, &self.done_steps, 0.0, self.config.maneuver_done_m);
        self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };

        if matches!(
            reason,
            RerouteReason::SilentAuto | RerouteReason::AcceptedOffer | RerouteReason::OptionChange | RerouteReason::WrongFloor | RerouteReason::Detour
        ) {
            let spoken = match self.options.locale {
                Locale::Ja => BannerText::new("ルートを更新しました", Locale::Ja),
                Locale::En => BannerText::new("Route updated", Locale::En),
            };
            self.emit_cue(CueKind::RouteUpdated, None, Some(Haptic::Tick), Some(spoken), VoiceLevel::Alerts, None, now_ms);
        }

        let start_pt = self.route.points.first().copied();
        let start_xyz = start_pt.map_or([0.0; 3], |p| p.xyz);
        let start_level = start_pt.map(|p| p.level);
        self.state.seq += 1;
        self.rebuild_snapshot(
            pkg,
            now_ms,
            start_xyz,
            start_xyz,
            self.nav_view.accuracy_m,
            start_level,
            (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0,
        );
        &self.state
    }

    pub fn update_route_profile(&mut self, profile: Profile, prefer_indoor: bool) {
        self.options.profile = profile;
        self.options.prefer_indoor = prefer_indoor;
    }

    // ---- Internal helpers -------------------------------------------------------

    fn tolerance(&self, accuracy_m: f32) -> f32 {
        let acc = if accuracy_m.is_finite() && accuracy_m >= 0.0 { accuracy_m } else { 0.0 };
        self.config.off_route_m.max(acc * self.config.off_route_accuracy_factor)
    }

    fn reroute_allowed(&self) -> bool {
        if matches!(self.state.phase, TripPhase::Paused { .. } | TripPhase::Ended | TripPhase::Arrived) {
            return false;
        }
        if matches!(
            self.state.phase,
            TripPhase::Transition {
                stage: RideStage::Board | RideStage::Waiting | RideStage::Riding | RideStage::WrongStop | RideStage::Alight | RideStage::Orient,
                ..
            }
        ) {
            return false;
        }
        if matches!(self.confidence, Confidence::Poor | Confidence::None) {
            return false;
        }
        let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
        let remaining_m = (total_m - self.tracker.progress_m()).max(0.0);
        if remaining_m <= self.config.no_reroute_near_dest_m {
            return false;
        }
        true
    }

    fn classify_confidence(&self, now_ms: i64, estimate: Option<PositionEstimateView>) -> Confidence {
        let Some(est) = estimate else {
            return Confidence::None;
        };
        let age_ms = now_ms.saturating_sub(self.last_fix_ms.unwrap_or(est.timestamp_ms));
        if age_ms >= self.config.fix_none_age_ms {
            return Confidence::None;
        }
        if !est.accuracy_m.is_finite()
            || est.accuracy_m > 12.0
            || age_ms > self.config.fix_poor_age_ms
            || self.pdr_since_anchor_m > self.config.pdr_drift_poor_m
        {
            return Confidence::Poor;
        }
        if est.accuracy_m <= 5.0 && est.floor_locked && est.floor_confidence >= 0.7 && age_ms <= self.config.fix_high_max_age_ms {
            Confidence::High
        } else {
            Confidence::Fair
        }
    }

    fn update_confidence(&mut self, raw: Confidence, now_ms: i64, immediate: bool) {
        if self.confidence == Confidence::None && raw != Confidence::None && self.last_fix_ms == Some(now_ms) && !self.auto_step_through {
            // Very first fix seeds confidence immediately.
            self.confidence = raw;
            self.pending_confidence = None;
            if raw == Confidence::High {
                self.high_since_ms = Some(now_ms);
            }
            return;
        }
        if raw == self.confidence {
            self.pending_confidence = None;
            if raw == Confidence::High {
                self.high_since_ms.get_or_insert(now_ms);
            } else {
                self.high_since_ms = None;
            }
            return;
        }
        if immediate && raw > self.confidence {
            self.confidence = raw;
            self.pending_confidence = None;
            if raw == Confidence::High {
                self.high_since_ms = Some(now_ms);
            }
            return;
        }
        let required_ms = if raw < self.confidence { self.config.confidence_down_ms } else { self.config.confidence_up_ms };
        match self.pending_confidence {
            Some((target, since)) if target == raw => {
                if now_ms.saturating_sub(since) >= required_ms {
                    self.confidence = raw;
                    self.pending_confidence = None;
                    if raw == Confidence::High {
                        self.high_since_ms = Some(now_ms);
                    } else {
                        self.high_since_ms = None;
                    }
                }
            }
            _ => {
                self.pending_confidence = Some((raw, now_ms));
            }
        }
    }

    fn check_step_through_recovery(&mut self, now_ms: i64) {
        if self.auto_step_through && self.options.mode == NavMode::StepThrough && self.confidence == Confidence::High {
            if let Some(since) = self.high_since_ms {
                if now_ms.saturating_sub(since) >= self.config.step_through_return_high_ms {
                    self.options.mode = NavMode::Live;
                    self.auto_step_through = false;
                    self.blackout_cue_emitted = false;
                    let spoken = match self.options.locale {
                        Locale::Ja => BannerText::new("位置情報が復帰しました", Locale::Ja),
                        Locale::En => BannerText::new("Live positioning resumed", Locale::En),
                    };
                    self.emit_cue(CueKind::ModeChanged, None, None, Some(spoken), VoiceLevel::Alerts, None, now_ms);
                }
            }
        }
    }

    #[inline(never)]
    fn step_transition(&mut self, pkg: &LoadedPackage, est: &PositionEstimateView, progress: &crate::guidance::tracker::Progress, now_ms: i64) -> bool {
        let levels = pkg.levels();
        let speed = f64::from(self.speed_mps.max(0.5));
        let approach_thresh = self.config.approach_m.max(self.config.approach_s * speed);
        let imminent_thresh = self.config.imminent_m.max(self.config.imminent_s * speed);

        // Determine if we are currently in a transition or should enter one.
        let active_ti = match self.state.phase {
            TripPhase::Transition { transition, .. } => Some(transition as usize),
            _ => self.route.transitions.iter().enumerate().find_map(|(ti, tr)| {
                if self.completed_transitions.get(ti).copied().unwrap_or(false) {
                    return None;
                }
                let to_start = tr.start_m - progress.progress_m;
                if to_start <= approach_thresh && progress.progress_m < tr.end_m - 0.1 {
                    Some(ti)
                } else {
                    None
                }
            }),
        };

        let Some(ti) = active_ti else {
            return false;
        };
        if ti >= self.route.transitions.len() {
            return false;
        }
        let (first_step, tr_kind, tr_from_level, tr_to_level, tr_start_m, tr_end_m, tr_point_start) = {
            let tr = &self.route.transitions[ti];
            (tr.step_indices.first().copied().unwrap_or(0), tr.kind, tr.from_level, tr.to_level, tr.start_m, tr.end_m, tr.point_range.0 as usize)
        };
        let entry_xyz = self.route.points.get(tr_point_start).map_or([0.0; 3], |p| p.xyz);
        let from_z = levels.get(tr_from_level).z_m as f32;
        let to_z = levels.get(tr_to_level).z_m as f32;
        let dir_sign = if to_z >= from_z { 1.0f32 } else { -1.0f32 };
        let horiz_to_entry = (est.xyz[0] - entry_xyz[0]).hypot(est.xyz[1] - entry_xyz[1]);
        let on_from_floor = est.level.is_some_and(|l| levels.same_floor(l, tr_from_level));
        let on_to_floor = est.level.is_some_and(|l| levels.same_floor(l, tr_to_level));
        let baro_moving = est.baro_altitude_m.is_some_and(|alt| (alt - from_z) * dir_sign >= 0.8);
        let to_start_m = tr_start_m - progress.progress_m;

        // Track barometer altitude stability for intermediate stop detection.
        if let Some(alt) = est.baro_altitude_m {
            match self.baro_plateau_alt {
                Some((ref_alt, _)) if (alt - ref_alt).abs() <= 0.4 => {}
                _ => self.baro_plateau_alt = Some((alt, now_ms)),
            }
        }

        let current_stage = match self.state.phase {
            TripPhase::Transition { transition, stage } if transition as usize == ti => stage,
            _ => {
                // Entering Approach for transition `ti`.
                self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Approach };
                self.waiting_since_ms = None;
                self.riding_since_ms = None;
                self.wrong_stop_level = None;
                self.wrong_stop_announced = None;
                self.orient_started_ms = None;
                self.orient_wrong_way = false;
                self.orient_wrong_way_emitted = false;
                self.emit_maneuver_prepare(first_step, tr_start_m, now_ms);
                RideStage::Approach
            }
        };

        // Always emit Imminent once when approaching within imminent threshold before boarding.
        if matches!(current_stage, RideStage::Approach) && to_start_m <= imminent_thresh && to_start_m >= -1.0 {
            self.emit_maneuver_imminent(first_step, tr_start_m, now_ms);
        }

        match current_stage {
            RideStage::Approach => {
                if on_to_floor && (est.floor_locked || est.tier.is_tier0() || est.baro_transition_confirmed || progress.progress_m >= tr_end_m - 0.5) {
                    self.enter_alight(ti, now_ms);
                } else if progress.progress_m >= tr_start_m + 0.5 && progress.progress_m < tr_end_m - 0.2 || (to_start_m <= 3.0 && baro_moving) {
                    self.enter_riding(ti, est, progress.progress_m, (from_z, to_z), now_ms);
                } else if tr_kind == ConnectorKind::Elevator
                    && on_from_floor
                    && horiz_to_entry <= self.config.elevator_wait_radius_m
                    && (to_start_m <= 3.5 || self.speed_mps <= 0.35 || est.motion == MotionState::Stationary)
                {
                    self.waiting_since_ms = Some(now_ms);
                    self.drift_start_ms = None;
                    self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Waiting };
                } else if to_start_m <= 1.5 {
                    self.emit_transition_board(ti, first_step, tr_start_m, now_ms);
                    self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Board };
                } else if to_start_m > approach_thresh + 5.0 {
                    // Traveller backed away from the transition.
                    let man = next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m);
                    self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
                    return false;
                }
            }
            RideStage::Board => {
                if on_to_floor && (est.floor_locked || est.tier.is_tier0() || est.baro_transition_confirmed || progress.progress_m >= tr_end_m - 0.5) {
                    self.enter_alight(ti, now_ms);
                } else if baro_moving || progress.progress_m >= tr_start_m + 0.5 || est.motion == MotionState::Riding {
                    self.enter_riding(ti, est, progress.progress_m, (from_z, to_z), now_ms);
                } else if tr_kind == ConnectorKind::Elevator && on_from_floor && horiz_to_entry <= self.config.elevator_wait_radius_m && self.speed_mps <= 0.35
                {
                    self.waiting_since_ms = Some(now_ms);
                    self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Waiting };
                }
            }
            RideStage::Waiting => {
                // Suppress off-route / stall prompts while waiting at the elevator.
                self.drift_start_ms = None;
                self.reroute_needed = false;
                if on_to_floor && (est.floor_locked || est.tier.is_tier0() || est.baro_transition_confirmed) {
                    self.enter_alight(ti, now_ms);
                } else if baro_moving || progress.progress_m >= tr_start_m + 0.5 || est.motion == MotionState::Riding {
                    self.waiting_since_ms = None;
                    self.state.prompt = None;
                    self.enter_riding(ti, est, progress.progress_m, (from_z, to_z), now_ms);
                } else if horiz_to_entry > self.config.elevator_wait_radius_m + 3.0 && on_from_floor {
                    self.waiting_since_ms = None;
                    self.state.prompt = None;
                    self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Approach };
                } else if let Some(since) = self.waiting_since_ms {
                    let waited_ms = now_ms.saturating_sub(since);
                    if waited_ms >= self.config.elevator_wait_offer_ms && self.options.profile != Profile::StepFree {
                        self.state.prompt = Some(Prompt::ElevatorWaitAlternative { waited_s: (waited_ms / 1000) as u32 });
                    }
                }
            }
            RideStage::Riding | RideStage::WrongStop => {
                // Never reroute while riding.
                self.drift_start_ms = None;
                self.reroute_needed = false;

                let frac = self.compute_ride_fraction(&self.route.transitions[ti], est, progress.progress_m, from_z, to_z, now_ms);
                self.nav_view.ride_fraction = frac;

                // Check arrival on target floor first.
                let arrived_floor = on_to_floor
                    && (est.floor_locked || est.baro_transition_confirmed || est.tier.is_tier0() || progress.progress_m >= tr_end_m - 0.5 || frac >= 0.92);
                if arrived_floor {
                    self.wrong_stop_level = None;
                    self.enter_alight(ti, now_ms);
                } else if tr_kind == ConnectorKind::Elevator {
                    // Check for intermediate floor WrongStop.
                    let intermediate = self.detect_wrong_stop(levels, &self.route.transitions[ti], est, now_ms);
                    if let Some(obs_lvl) = intermediate {
                        self.wrong_stop_level = Some(obs_lvl);
                        self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::WrongStop };
                        if self.wrong_stop_announced != Some(obs_lvl) {
                            self.wrong_stop_announced = Some(obs_lvl);
                            let obs_short = &levels.get(levels.canonical(obs_lvl)).short_name;
                            let spoken = self.wrong_stop_text(obs_short, &self.route.transitions[ti].to_short_name);
                            self.emit_cue(CueKind::WrongStop, Some(first_step as u32), Some(Haptic::Warning), Some(spoken), VoiceLevel::Alerts, None, now_ms);
                        }
                    } else if current_stage == RideStage::WrongStop {
                        // Cab resumed moving away from the intermediate floor.
                        self.wrong_stop_level = None;
                        self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Riding };
                    }
                }
            }
            RideStage::Alight => {
                // Transition into Orient on first post-alight movement / fix on arrival floor.
                self.enter_orient(tr_end_m, progress.progress_m, progress.matched_xyz, now_ms);
            }
            RideStage::Orient => {
                // Never reroute inside the Orient window!
                self.drift_start_ms = None;
                self.reroute_needed = false;

                let exit_leg_bearing = tangent_bearing_deg(&self.route, tr_end_m, 4.0);
                let moved_m = (est.xyz[0] - self.orient_start_xyz[0]).hypot(est.xyz[1] - self.orient_start_xyz[1]);
                let disp_wrong = moved_m >= self.config.orient_wrong_way_move_m && {
                    let disp_bearing = bearing_deg(self.orient_start_xyz, est.xyz);
                    angle_diff_abs_deg(disp_bearing, exit_leg_bearing) > self.config.orient_wrong_way_angle_deg
                };
                let heading_wrong = moved_m >= self.config.orient_wrong_way_move_m
                    && est.heading_confidence >= 0.4
                    && est.heading_deg.is_some_and(|h| angle_diff_abs_deg(h, exit_leg_bearing) > self.config.orient_wrong_way_angle_deg);
                let lateral_wrong = self.confidence == Confidence::High && progress.distance_from_route_m > self.config.orient_wrong_way_lateral_m;

                if disp_wrong || heading_wrong || lateral_wrong {
                    self.orient_wrong_way = true;
                    if !self.orient_wrong_way_emitted {
                        self.orient_wrong_way_emitted = true;
                        let spoken = match self.options.locale {
                            Locale::Ja => BannerText::new("反対方向です。戻ってください", Locale::Ja),
                            Locale::En => BannerText::new("Wrong way. Turn around", Locale::En),
                        };
                        self.emit_cue(CueKind::WrongWay, None, Some(Haptic::Warning), Some(spoken), VoiceLevel::Alerts, None, now_ms);
                    }
                } else if progress.distance_from_route_m <= 3.0 && progress.progress_m >= self.orient_start_progress_m + 1.5 {
                    self.orient_wrong_way = false;
                    self.orient_wrong_way_emitted = false;
                }

                let dist_done = progress.progress_m >= tr_end_m + self.config.orient_distance_m;
                let time_done = self.orient_started_ms.is_some_and(|t| now_ms.saturating_sub(t) >= self.config.orient_duration_ms);
                if !self.orient_wrong_way && (dist_done || time_done) {
                    self.finish_orient(ti, progress.progress_m, levels);
                    return false;
                }
            }
        }
        true
    }

    fn detect_wrong_stop(&self, levels: &Levels, tr: &RouteTransition, est: &PositionEstimateView, now_ms: i64) -> Option<LevelIdx> {
        // Case A: estimate reports a level that is neither departure nor arrival floor.
        if let Some(obs) = est.level {
            if !levels.same_floor(obs, tr.from_level)
                && !levels.same_floor(obs, tr.to_level)
                && (est.floor_locked || est.baro_transition_confirmed || est.floor_confidence >= 0.6 || est.tier.is_tier0())
            {
                return Some(levels.canonical(obs));
            }
        }
        // Case B: barometer altitude plateaus within 1.2 m of an intermediate stop for >= 1.5 s (or stationary).
        if let Some(alt) = est.baro_altitude_m {
            let plateaued = est.motion == MotionState::Stationary
                || self.baro_plateau_alt.is_some_and(|(ref_alt, since)| (alt - ref_alt).abs() <= 0.4 && now_ms.saturating_sub(since) >= 1_500);
            if plateaued {
                for &stop in &tr.stop_levels {
                    if !levels.same_floor(stop, tr.from_level) && !levels.same_floor(stop, tr.to_level) {
                        let stop_z = levels.get(stop).z_m as f32;
                        if (alt - stop_z).abs() <= 1.2 {
                            return Some(levels.canonical(stop));
                        }
                    }
                }
            }
        }
        None
    }

    fn compute_ride_fraction(&self, tr: &RouteTransition, est: &PositionEstimateView, progress_m: f64, from_z: f32, to_z: f32, now_ms: i64) -> f32 {
        let dz = to_z - from_z;
        if let Some(alt) = est.baro_altitude_m {
            if dz.abs() > 0.5 {
                return ((alt - from_z) / dz).clamp(0.0, 1.0);
            }
        }
        let span_m = tr.end_m - tr.start_m;
        if span_m > 0.5 && progress_m >= tr.start_m {
            return ((progress_m - tr.start_m) / span_m).clamp(0.0, 1.0) as f32;
        }
        if let Some(started) = self.riding_since_ms {
            let ride_s = (tr.duration_s - tr.boarding_s).max(1.0);
            return (((now_ms - started) as f64 / 1000.0) / ride_s).clamp(0.0, 1.0) as f32;
        }
        0.0
    }

    fn enter_riding(&mut self, ti: usize, est: &PositionEstimateView, progress_m: f64, z_span: (f32, f32), now_ms: i64) {
        let (first_step, start_m) = {
            let tr = &self.route.transitions[ti];
            (tr.step_indices.first().copied().unwrap_or(0), tr.start_m)
        };
        self.emit_transition_board(ti, first_step, start_m, now_ms);
        self.riding_since_ms.get_or_insert(now_ms);
        self.nav_view.ride_fraction = self.compute_ride_fraction(&self.route.transitions[ti], est, progress_m, z_span.0, z_span.1, now_ms);
        self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Riding };
    }

    fn enter_alight(&mut self, ti: usize, now_ms: i64) {
        self.nav_view.ride_fraction = 1.0;
        let last_step = self.route.transitions[ti].step_indices.last().copied().map(|s| s as u32);
        for &si in &self.route.transitions[ti].step_indices {
            if let Some(slot) = self.done_steps.get_mut(si) {
                *slot = true;
            }
        }
        if let Some(alighted) = self.alighted_transitions.get_mut(ti) {
            if !*alighted {
                *alighted = true;
                let spoken = self.alight_text(&self.route.transitions[ti]);
                self.emit_cue(CueKind::Alight, last_step, Some(Haptic::Double), Some(spoken), VoiceLevel::Alerts, None, now_ms);
            }
        }
        self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Alight };
    }

    fn enter_orient(&mut self, tr_end_m: f64, progress_m: f64, matched_xyz: [f32; 3], now_ms: i64) {
        let ti = match self.state.phase {
            TripPhase::Transition { transition, .. } => transition,
            _ => return,
        };
        self.orient_started_ms = Some(now_ms);
        self.orient_start_xyz = matched_xyz;
        self.orient_start_progress_m = progress_m.max(tr_end_m);
        self.orient_wrong_way = false;
        self.orient_wrong_way_emitted = false;
        self.state.phase = TripPhase::Transition { transition: ti, stage: RideStage::Orient };
    }

    fn finish_orient(&mut self, ti: usize, progress_m: f64, levels: &Levels) {
        if let Some(slot) = self.completed_transitions.get_mut(ti) {
            *slot = true;
        }
        self.orient_started_ms = None;
        self.orient_wrong_way = false;
        self.orient_wrong_way_emitted = false;
        let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
        let remaining_m = (total_m - progress_m).max(0.0);
        let dest_level = self.route.points.last().map(|p| p.level);
        let on_dest_floor = self.nav_view.level.zip(dest_level).is_none_or(|(a, b)| levels.same_floor(a, b));
        if on_dest_floor && remaining_m <= self.config.arriving_m {
            self.state.phase = TripPhase::Arriving;
        } else {
            let man = next_decision_step(&self.route, &self.done_steps, progress_m, self.config.maneuver_done_m);
            self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
        }
    }

    fn step_off_route(&mut self, est: &PositionEstimateView, progress: &crate::guidance::tracker::Progress, tolerance: f32, now_ms: i64) {
        if !self.reroute_allowed() {
            self.drift_start_ms = None;
            return;
        }
        if progress.distance_from_route_m > tolerance && !progress.wrong_floor {
            match self.drift_start_ms {
                None => {
                    self.drift_start_ms = Some(now_ms);
                    self.drift_start_xyz = est.xyz;
                }
                Some(since) => {
                    let drift_ms = now_ms.saturating_sub(since);
                    let moved_m = (est.xyz[0] - self.drift_start_xyz[0]).hypot(est.xyz[1] - self.drift_start_xyz[1]);
                    if drift_ms >= self.config.off_route_duration_ms
                        && moved_m >= self.config.off_route_move_m
                        && !matches!(self.state.phase, TripPhase::OffRoute { .. })
                    {
                        self.reroute_needed = true;
                    }
                }
            }
        } else {
            // Returned within tolerance: clear drift & any pending OffRoute offer.
            self.drift_start_ms = None;
            self.reroute_needed = false;
            if matches!(self.state.phase, TripPhase::OffRoute { .. }) {
                self.pending_offer = None;
                let man = next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m);
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
        }
    }

    #[inline(never)]
    fn step_guiding_and_arrival(&mut self, pkg: &LoadedPackage, est: &PositionEstimateView, progress: &crate::guidance::tracker::Progress, now_ms: i64) {
        let levels = pkg.levels();
        let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
        let remaining_m = (total_m - progress.progress_m).max(0.0);
        let dest_pt = self.route.points.last().copied();
        let on_dest_floor = est.level.zip(dest_pt).is_none_or(|(obs, dest)| levels.same_floor(obs, dest.level));

        // Mark any decision step we have clearly passed as done (without firing stale cues).
        for (i, step) in self.route.steps.iter().enumerate() {
            if is_decision_step(step) && step.maneuver != Maneuver::Arrive {
                let at_m = step_start_m(step);
                if progress.progress_m >= at_m + self.config.maneuver_done_m {
                    self.done_steps[i] = true;
                }
            }
        }

        // Check destination-edge arrival guard.
        if on_dest_floor {
            let arrival_radius = est.accuracy_m.clamp(self.config.arrival_min_m, self.config.arrival_max_m);
            let euclid_dest = dest_pt.map_or(0.0, |d| (est.xyz[0] - d.xyz[0]).hypot(est.xyz[1] - d.xyz[1]));
            let near_dest = remaining_m <= f64::from(arrival_radius) && euclid_dest <= arrival_radius;
            if near_dest && self.on_destination_edge(est, progress) {
                if self.confidence == Confidence::Poor || self.confidence == Confidence::None {
                    // Under Poor confidence, offer confirmation instead of declaring Arrived.
                    self.state.phase = TripPhase::Arriving;
                    self.state.prompt = Some(Prompt::ConfirmArrival);
                    return;
                }
                self.state.phase = TripPhase::Arrived;
                self.state.prompt = None;
                if !self.arrived_emitted {
                    self.arrived_emitted = true;
                    let spoken = self.arrived_text();
                    self.emit_cue(
                        CueKind::Arrived,
                        Some(self.route.steps.len().saturating_sub(1) as u32),
                        Some(Haptic::Success),
                        Some(spoken),
                        VoiceLevel::Alerts,
                        None,
                        now_ms,
                    );
                }
                return;
            }
        }

        // Next decision step.
        let man = next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m);
        let step = &self.route.steps[man];
        if step.maneuver == Maneuver::Arrive {
            if on_dest_floor && remaining_m <= self.config.arriving_m {
                self.state.phase = TripPhase::Arriving;
            } else {
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
            return;
        }

        // Time-based thresholds: max(metres, seconds * speed_mps).
        let speed = f64::from(self.speed_mps.max(0.5));
        let prepare_thresh = self.config.prepare_m.max(self.config.prepare_s * speed);
        let imminent_thresh = self.config.imminent_m.max(self.config.imminent_s * speed);
        let at_m = step_start_m(step);
        let to_m = (at_m - progress.progress_m).max(0.0);

        let stage = if to_m <= imminent_thresh {
            self.emit_maneuver_imminent(man, at_m, now_ms);
            ManeuverStage::Imminent
        } else if to_m <= prepare_thresh {
            self.emit_maneuver_prepare(man, at_m, now_ms);
            ManeuverStage::Prepare
        } else {
            ManeuverStage::Cruise
        };
        self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage };
    }

    /// Destination-edge arrival guard: ensures a parallel corridor 4 m away
    /// cannot trigger premature arrival.
    fn on_destination_edge(&self, est: &PositionEstimateView, progress: &crate::guidance::tracker::Progress) -> bool {
        // Zero-length route (origin == destination).
        if self.destination_edge_ids.is_empty() {
            return true;
        }
        // Explicit edge id from positioning engine: MUST be one of the destination's edges.
        if let Some(eid) = est.edge_id {
            if self.destination_edge_ids.contains(&eid) {
                return true;
            }
            // Unless the estimate is explicitly snapped to the destination node itself.
            return est.node_id == self.destination_node_id && progress.distance_from_route_m <= 1.5;
        }
        // Explicit node id without edge_id.
        if est.node_id != 0 {
            if est.node_id == self.destination_node_id || self.destination_from_node_id == Some(est.node_id) {
                return progress.distance_from_route_m <= 2.5;
            }
            return false;
        }
        // Fallback for raw synthetic fixes with no graph edge/node attached:
        // must match the final polyline segment tightly (not 4 m laterally off in a parallel corridor).
        let last_seg = self.route.points.len().saturating_sub(1);
        self.tracker.matched_segment() == Some(last_seg) && progress.distance_from_route_m <= 2.5
    }

    fn jump_to_step(&mut self, pkg: &LoadedPackage, step_idx: usize, now_ms: i64) {
        let Some(step) = self.route.steps.get(step_idx) else {
            return;
        };
        let target_m = step_start_m(step);
        let seg = (step.point_range.0 as usize).max(1).min(self.route.points.len().saturating_sub(1));
        let seg_opt = (self.route.points.len() >= 2).then_some(seg);
        self.tracker.set_progress(target_m, seg_opt);
        let (xyz, level, _) = point_at_m(&self.route, target_m);
        self.nav_view.matched_xyz = xyz;
        self.nav_view.raw_xyz = xyz;
        self.nav_view.level = Some(level);
        self.state.step_index = step_idx as u32;

        // Mark earlier steps done and later steps not done.
        for (i, done) in self.done_steps.iter_mut().enumerate() {
            *done = i < step_idx;
        }

        if step.maneuver == Maneuver::Arrive {
            self.state.phase = TripPhase::Arrived;
            if !self.arrived_emitted {
                self.arrived_emitted = true;
                let spoken = self.arrived_text();
                self.emit_cue(CueKind::Arrived, Some(step_idx as u32), Some(Haptic::Success), Some(spoken), VoiceLevel::Alerts, None, now_ms);
            }
        } else if let Some(ti) = self.route.transitions.iter().position(|t| t.step_indices.contains(&step_idx)) {
            self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Approach };
        } else {
            self.state.phase = TripPhase::Guiding { maneuver: step_idx as u32, stage: ManeuverStage::Prepare };
        }
        let _ = pkg;
    }

    // ---- Cue emission with deduplication, expires_at_m & 3 s haptic cooldown ----

    fn emit_maneuver_prepare(&mut self, step_idx: usize, at_m: f64, now_ms: i64) {
        if step_idx >= self.prepared_steps.len() || self.prepared_steps[step_idx] {
            return;
        }
        // Never emit a cue for a maneuver already passed.
        if self.tracker.progress_m() > at_m + 1.0 {
            return;
        }
        self.prepared_steps[step_idx] = true;
        let spoken = self.step_phrase(step_idx);
        self.emit_cue(CueKind::Prepare, Some(step_idx as u32), None, Some(spoken), VoiceLevel::Full, Some(at_m + 2.0), now_ms);
    }

    fn emit_maneuver_imminent(&mut self, step_idx: usize, at_m: f64, now_ms: i64) {
        if step_idx >= self.imminent_steps.len() || self.imminent_steps[step_idx] {
            return;
        }
        if self.tracker.progress_m() > at_m + 1.0 {
            return;
        }
        self.imminent_steps[step_idx] = true;
        let spoken = self.step_phrase(step_idx);
        self.emit_cue(CueKind::Imminent, Some(step_idx as u32), Some(Haptic::Tick), Some(spoken), VoiceLevel::Full, Some(at_m + 2.0), now_ms);
    }

    fn emit_transition_board(&mut self, ti: usize, step_idx: usize, at_m: f64, now_ms: i64) {
        if ti >= self.boarded_transitions.len() || self.boarded_transitions[ti] {
            return;
        }
        self.boarded_transitions[ti] = true;
        let spoken = self.step_phrase(step_idx);
        self.emit_cue(CueKind::Act, Some(step_idx as u32), Some(Haptic::Double), Some(spoken), VoiceLevel::Full, Some(at_m + 3.0), now_ms);
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn emit_cue(
        &mut self,
        kind: CueKind,
        step_index: Option<u32>,
        haptic: Option<Haptic>,
        spoken: Option<BannerText>,
        voice_level: VoiceLevel,
        expires_at_m: Option<f64>,
        now_ms: i64,
    ) {
        // Enforce at most 1 non-warning haptic per `haptic_cooldown_ms` (3 s).
        let final_haptic = match haptic {
            Some(h) if !h.is_warning() => {
                let allowed = self.last_non_warning_haptic_ms.is_none_or(|t| now_ms.saturating_sub(t) >= self.config.haptic_cooldown_ms);
                if allowed {
                    self.last_non_warning_haptic_ms = Some(now_ms);
                    Some(h)
                } else {
                    None
                }
            }
            other => other,
        };
        self.cue_seq += 1;
        self.state.cues.push(Cue { cue_seq: self.cue_seq, kind, step_index, haptic: final_haptic, spoken, voice_level, expires_at_m, timestamp_ms: now_ms });
    }

    // ---- Snapshot & NavView builder ---------------------------------------------

    fn current_step_index(&self, progress_m: f64) -> usize {
        self.route.steps.iter().position(|s| s.cumulative_m > progress_m + 1e-6).unwrap_or_else(|| self.route.steps.len().saturating_sub(1))
    }

    fn expected_level_at(&self, progress_m: f64) -> LevelIdx {
        let (_, level, _) = point_at_m(&self.route, progress_m);
        level
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn rebuild_snapshot(
        &mut self,
        pkg: &LoadedPackage,
        now_ms: i64,
        matched_xyz: [f32; 3],
        raw_xyz: [f32; 3],
        accuracy_m: f32,
        level: Option<LevelIdx>,
        floor_locked: bool,
    ) {
        let levels = pkg.levels();
        let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
        let progress_m = self.tracker.progress_m().clamp(0.0, total_m);
        let remaining_m = (total_m - progress_m).max(0.0);
        let step_index = if self.options.mode == NavMode::StepThrough {
            (self.state.step_index as usize).min(self.route.steps.len().saturating_sub(1))
        } else {
            self.current_step_index(progress_m)
        };
        let remaining_s = remaining_duration_s(&self.route, step_index, progress_m);
        let progress_frac = if total_m > 1e-3 { (progress_m / total_m).clamp(0.0, 1.0) as f32 } else { 1.0 };
        let floor_changes_left = self.route.transitions.iter().filter(|t| t.end_m > progress_m + 0.5).count().min(u8::MAX as usize) as u8;

        // Build TransitionState if in Transition phase.
        let mut active_transition_asset = NO_ASSET;
        let mut active_transition_index = u32::MAX;
        let mut exit_axis_deg = None;
        let mut ride_fraction = 0.0f32;
        let transition_state = if let TripPhase::Transition { transition, stage } = self.state.phase {
            let ti = transition as usize;
            self.route.transitions.get(ti).map(|tr| {
                active_transition_index = transition;
                active_transition_asset = tr.primary_asset;
                ride_fraction = match stage {
                    RideStage::Approach | RideStage::Board | RideStage::Waiting => 0.0,
                    RideStage::Riding | RideStage::WrongStop => self.nav_view.ride_fraction,
                    RideStage::Alight | RideStage::Orient => 1.0,
                };
                let exit_turn_deg = tr.exit_bearing_deg.map(|exit_b| {
                    let next_b = tangent_bearing_deg(&self.route, tr.end_m, 4.0);
                    // Positive = left turn (matching Step.turn_deg).
                    signed_angle_diff_deg(next_b, exit_b)
                });
                if matches!(stage, RideStage::Alight | RideStage::Orient) {
                    exit_axis_deg = tr.exit_bearing_deg;
                }
                TransitionState {
                    transition_index: transition,
                    asset_id: tr.asset_ids.first().cloned(),
                    kind: tr.kind,
                    direction: tr.direction,
                    from: LevelRef { level_id: tr.from_level_id.clone(), short_name: tr.from_short_name.clone() },
                    to: LevelRef { level_id: tr.to_level_id.clone(), short_name: tr.to_short_name.clone() },
                    stage,
                    ride_fraction,
                    flight_count: tr.flight_count,
                    observed_stop: self.wrong_stop_level.map(|l| level_ref(levels, l)),
                    exit_turn_deg,
                    door: tr.door_hint,
                    stops: tr.stops.clone(),
                }
            })
        } else {
            None
        };

        // Build Banner & compute to_maneuver_m.
        let (banner, to_maneuver_m) = self.build_banner(levels, progress_m, step_index, transition_state.as_ref());

        // Build Prompt.
        let prompt = match &self.state.phase {
            TripPhase::OffRoute { offer: Some(o) } => Some(Prompt::RerouteOffer(o.clone())),
            TripPhase::WrongFloor { observed, expected } => Some(Prompt::WrongFloor { observed: observed.clone(), expected: expected.clone() }),
            TripPhase::Transition { stage: RideStage::Waiting, .. } => self.state.prompt.clone(),
            _ if matches!(self.state.prompt, Some(Prompt::StepFreeBlocked | Prompt::ConfirmArrival | Prompt::FixPosition)) => self.state.prompt.clone(),
            _ if self.confidence == Confidence::Poor && self.options.mode == NavMode::Live => Some(Prompt::FixPosition),
            _ => None,
        };

        // Build Arrival payload when Arriving / Arrived.
        let arrival = if matches!(self.state.phase, TripPhase::Arriving | TripPhase::Arrived) {
            let dest_level = self.route.points.last().map_or(0, |p| p.level);
            Some(Arrival {
                arrived: matches!(self.state.phase, TripPhase::Arrived),
                level: level_ref(levels, dest_level),
                distance_m: self.route.summary.distance_m,
                floor_changes: self.route.transitions.len().min(u8::MAX as usize) as u8,
                side: None,
            })
        } else {
            None
        };

        self.state.mode = self.options.mode;
        self.state.confidence = self.confidence;
        self.state.banner = banner;
        self.state.hud =
            Hud { remaining_m, remaining_s, progress: progress_frac, floor_changes_left, strip: self.strip_template.clone(), strip_at: progress_frac };
        self.state.transition = transition_state;
        self.state.prompt = prompt;
        self.state.arrival = arrival;
        self.state.step_index = step_index as u32;
        self.state.progress_m = progress_m;
        self.state.locale = self.options.locale;
        self.state.voice = self.options.voice;

        // Populate Copy NavView for lock-free map bridge.
        let tangent_deg = tangent_bearing_deg(&self.route, progress_m, 4.0);
        let stage_u8 = phase_to_stage_u8(&self.state.phase);
        let cam_intent = match &self.state.phase {
            TripPhase::Transition { stage: RideStage::Alight | RideStage::Orient, .. } => camera_intent::EXIT_AXIS_UP,
            TripPhase::Transition { stage: RideStage::Board | RideStage::Waiting | RideStage::Riding | RideStage::WrongStop, .. } => {
                camera_intent::HOLD_TRANSITION
            }
            TripPhase::Arriving | TripPhase::Arrived => camera_intent::FINAL_APPROACH,
            TripPhase::Paused { .. } | TripPhase::Ended => camera_intent::FREE,
            _ if self.options.mode == NavMode::StepThrough => camera_intent::STEP_FRAME,
            _ => camera_intent::FOLLOW,
        };
        let snapped = !matches!(self.state.phase, TripPhase::OffRoute { .. } | TripPhase::WrongFloor { .. })
            && (matched_xyz[0] - raw_xyz[0]).hypot(matched_xyz[1] - raw_xyz[1]) <= accuracy_m.max(4.0);
        let stale = self.last_fix_ms.is_some_and(|t| now_ms.saturating_sub(t) > self.config.fix_poor_age_ms);
        let mut flags = 0u8;
        if snapped {
            flags |= nav_view_flag::SNAPPED;
        }
        if stale {
            flags |= nav_view_flag::STALE;
        }
        if floor_locked {
            flags |= nav_view_flag::FLOOR_LOCKED;
        }
        if self.orient_wrong_way {
            flags |= nav_view_flag::WRONG_WAY;
        }
        let active_level = level.or_else(|| Some(self.expected_level_at(progress_m)));

        self.nav_view = NavView {
            active: !matches!(self.state.phase, TripPhase::Ended),
            matched_xyz,
            raw_xyz,
            accuracy_m,
            level: active_level,
            tangent_deg,
            speed_mps: self.speed_mps,
            progress_m: progress_m as f32,
            to_maneuver_m: to_maneuver_m as f32,
            stage: stage_u8,
            ride_fraction,
            exit_axis_deg,
            transition_index: active_transition_index,
            transition_asset: active_transition_asset,
            step_index: step_index as u32,
            confidence: self.confidence.as_u8(),
            mode: mode_u8(self.options.mode),
            camera_intent: cam_intent,
            flags,
            anchors: [u32::MAX; 2],
        };
    }

    #[inline(never)]
    fn build_banner(&self, _levels: &Levels, progress_m: f64, step_index: usize, tr_state: Option<&TransitionState>) -> (Banner, f64) {
        let locale = self.options.locale;
        let format_countdown = |dist_m: f64| -> (Option<u32>, bool) {
            if self.options.mode == NavMode::StepThrough || matches!(self.confidence, Confidence::Poor | Confidence::None) {
                return (None, false);
            }
            if self.confidence == Confidence::Fair {
                let rounded = ((dist_m / 10.0).round() * 10.0).max(0.0) as u32;
                (Some(rounded), true)
            } else {
                (Some(dist_m.round().max(0.0) as u32), false)
            }
        };

        match &self.state.phase {
            TripPhase::Transition { stage: RideStage::WrongStop, .. } => {
                let text = if let Some(ts) = tr_state {
                    let obs = ts.observed_stop.as_ref().map_or("?", |l| l.short_name.as_str());
                    self.wrong_stop_text(obs, &ts.to.short_name)
                } else {
                    BannerText::new("Stay on elevator", locale)
                };
                (
                    Banner {
                        glyph: Glyph::Warning,
                        chained: None,
                        countdown_m: None,
                        approximate: false,
                        primary: text,
                        lookahead: None,
                        tone: Tone::Attention,
                        anchors: [None, None],
                    },
                    0.0,
                )
            }
            TripPhase::Transition { stage: RideStage::Orient, .. } if self.orient_wrong_way => {
                let primary = match locale {
                    Locale::Ja => BannerText::new("反対方向です・戻ってください", Locale::Ja),
                    Locale::En => BannerText::new("Wrong way · turn around", Locale::En),
                };
                (
                    Banner {
                        glyph: Glyph::UTurn,
                        chained: None,
                        countdown_m: None,
                        approximate: false,
                        primary,
                        lookahead: None,
                        tone: Tone::Attention,
                        anchors: [None, None],
                    },
                    0.0,
                )
            }
            TripPhase::Transition { transition, stage } => {
                let tr = &self.route.transitions[*transition as usize];
                let to_m = (tr.start_m - progress_m).max(0.0);
                let glyph = connector_glyph(tr.kind, tr.direction);
                let (countdown_m, approximate) = if matches!(stage, RideStage::Approach) { format_countdown(to_m) } else { (None, false) };
                let primary = match stage {
                    RideStage::Approach => self.transition_approach_text(tr),
                    RideStage::Board | RideStage::Riding => self.transition_riding_text(tr),
                    RideStage::Waiting => match locale {
                        Locale::Ja => BannerText::new(format!("エレベーターを待機中（{}へ）", tr.to_short_name), Locale::Ja),
                        Locale::En => BannerText::new(format!("Waiting for elevator to {}", tr.to_short_name), Locale::En),
                    },
                    RideStage::Alight | RideStage::Orient => self.alight_text(tr),
                    RideStage::WrongStop => unreachable!(),
                };
                let lookahead = self.transition_lookahead(tr);
                (Banner { glyph, chained: None, countdown_m, approximate, primary, lookahead, tone: Tone::Route, anchors: [None, None] }, to_m)
            }
            TripPhase::OffRoute { offer } => {
                let primary = match (locale, offer) {
                    (Locale::Ja, Some(o)) if o.delta_s >= 60.0 => {
                        BannerText::new(format!("ルート外・新ルート +{}分", (o.delta_s / 60.0).round() as i64), Locale::Ja)
                    }
                    (Locale::Ja, _) => BannerText::new("ルートから外れました", Locale::Ja),
                    (Locale::En, Some(o)) if o.delta_s >= 60.0 => {
                        BannerText::new(format!("Off route · +{} min", (o.delta_s / 60.0).round() as i64), Locale::En)
                    }
                    (Locale::En, _) => BannerText::new("Off route", Locale::En),
                };
                (
                    Banner {
                        glyph: Glyph::Warning,
                        chained: None,
                        countdown_m: None,
                        approximate: false,
                        primary,
                        lookahead: None,
                        tone: Tone::Attention,
                        anchors: [None, None],
                    },
                    0.0,
                )
            }
            TripPhase::WrongFloor { observed, expected } => (
                Banner {
                    glyph: Glyph::Warning,
                    chained: None,
                    countdown_m: None,
                    approximate: false,
                    primary: self.wrong_floor_text(&observed.short_name, &expected.short_name),
                    lookahead: None,
                    tone: Tone::Attention,
                    anchors: [None, None],
                },
                0.0,
            ),
            TripPhase::Arrived => (
                Banner {
                    glyph: Glyph::Arrive,
                    chained: None,
                    countdown_m: None,
                    approximate: false,
                    primary: self.arrived_text(),
                    lookahead: None,
                    tone: Tone::Success,
                    anchors: [None, None],
                },
                0.0,
            ),
            TripPhase::Arriving => {
                let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
                let rem = (total_m - progress_m).max(0.0);
                let (countdown_m, approximate) = format_countdown(rem);
                let primary = self.step_phrase(self.route.steps.len().saturating_sub(1));
                (
                    Banner {
                        glyph: Glyph::Arrive,
                        chained: None,
                        countdown_m,
                        approximate,
                        primary,
                        lookahead: None,
                        tone: Tone::Route,
                        anchors: [None, None],
                    },
                    rem,
                )
            }
            TripPhase::Paused { .. } => {
                let primary = match locale {
                    Locale::Ja => BannerText::new("案内を一時停止中", Locale::Ja),
                    Locale::En => BannerText::new("Navigation paused", Locale::En),
                };
                (
                    Banner {
                        glyph: Glyph::Continue,
                        chained: None,
                        countdown_m: None,
                        approximate: false,
                        primary,
                        lookahead: None,
                        tone: Tone::Route,
                        anchors: [None, None],
                    },
                    0.0,
                )
            }
            TripPhase::Ended => {
                let primary = match locale {
                    Locale::Ja => BannerText::new("案内を終了しました", Locale::Ja),
                    Locale::En => BannerText::new("Navigation ended", Locale::En),
                };
                (
                    Banner {
                        glyph: Glyph::Arrive,
                        chained: None,
                        countdown_m: None,
                        approximate: false,
                        primary,
                        lookahead: None,
                        tone: Tone::Route,
                        anchors: [None, None],
                    },
                    0.0,
                )
            }
            TripPhase::Guiding { maneuver, .. } => {
                let idx = (*maneuver as usize).min(self.route.steps.len().saturating_sub(1));
                let step = &self.route.steps[idx];
                let at_m = step_start_m(step);
                let to_m = (at_m - progress_m).max(0.0);
                let (countdown_m, approximate) = format_countdown(to_m);
                let glyph = step_glyph(step);
                // Check for chained maneuver (< 12 m leg to the next decision step).
                let next_idx = self.route.steps[idx + 1..].iter().position(is_decision_step).map(|off| idx + 1 + off);
                let chained = next_idx.and_then(|ni| {
                    let next_step = &self.route.steps[ni];
                    let leg = step_start_m(next_step) - at_m;
                    (leg > 0.0 && leg < self.config.chained_leg_m && next_step.maneuver != Maneuver::Arrive).then(|| step_glyph(next_step))
                });
                let lookahead = next_idx.and_then(|ni| {
                    let next_step = &self.route.steps[ni];
                    let leg = step_start_m(next_step) - at_m;
                    let show = leg <= 15.0 || next_step.floor_change.is_some();
                    show.then(|| Lookahead { glyph: step_glyph(next_step), text: self.step_phrase(ni) })
                });
                let primary = if self.options.mode == NavMode::StepThrough { self.step_phrase(step_index) } else { self.step_phrase(idx) };
                (Banner { glyph, chained, countdown_m, approximate, primary, lookahead, tone: Tone::Route, anchors: [None, None] }, to_m)
            }
        }
    }

    // ---- Concise localized G1 phrases (G2 enriches with POI landmark index) -----

    fn step_phrase(&self, idx: usize) -> BannerText {
        let locale = self.options.locale;
        let Some(step) = self.route.steps.get(idx) else {
            return BannerText::new("", locale);
        };
        let text = match (step.maneuver, locale) {
            (Maneuver::TurnLeft, Locale::Ja) => "左に曲がる".into(),
            (Maneuver::TurnLeft, Locale::En) => "Turn left".into(),
            (Maneuver::TurnRight, Locale::Ja) => "右に曲がる".into(),
            (Maneuver::TurnRight, Locale::En) => "Turn right".into(),
            (Maneuver::SlightLeft, Locale::Ja) => "斜め左へ".into(),
            (Maneuver::SlightLeft, Locale::En) => "Bear left".into(),
            (Maneuver::SlightRight, Locale::Ja) => "斜め右へ".into(),
            (Maneuver::SlightRight, Locale::En) => "Bear right".into(),
            (Maneuver::UTurn, Locale::Ja) => "Uターン".into(),
            (Maneuver::UTurn, Locale::En) => "Make a U-turn".into(),
            _ => step.instruction.get(locale).to_owned(),
        };
        BannerText::new(text, locale)
    }

    fn transition_approach_text(&self, tr: &RouteTransition) -> BannerText {
        let locale = self.options.locale;
        let text = match (tr.kind, tr.direction, locale) {
            (ConnectorKind::Elevator, _, Locale::Ja) => format!("エレベーターで{}へ", tr.to_short_name),
            (ConnectorKind::Elevator, _, Locale::En) => format!("Elevator to {}", tr.to_short_name),
            (ConnectorKind::Escalator, VerticalDirection::Up, Locale::Ja) if tr.flight_count > 1 => {
                format!("エスカレーター{}本で{}へ", tr.flight_count, tr.to_short_name)
            }
            (ConnectorKind::Escalator, VerticalDirection::Up, Locale::En) if tr.flight_count > 1 => {
                format!("{} escalators up to {}", tr.flight_count, tr.to_short_name)
            }
            (ConnectorKind::Escalator, VerticalDirection::Up, Locale::Ja) => format!("エスカレーターで{}へ上がる", tr.to_short_name),
            (ConnectorKind::Escalator, VerticalDirection::Up, Locale::En) => format!("Escalator up to {}", tr.to_short_name),
            (ConnectorKind::Escalator, VerticalDirection::Down, Locale::Ja) => format!("エスカレーターで{}へ下りる", tr.to_short_name),
            (ConnectorKind::Escalator, VerticalDirection::Down, Locale::En) => format!("Escalator down to {}", tr.to_short_name),
            (ConnectorKind::Stairs, VerticalDirection::Up, Locale::Ja) => format!("階段で{}へ上がる", tr.to_short_name),
            (ConnectorKind::Stairs, VerticalDirection::Up, Locale::En) => format!("Stairs up to {}", tr.to_short_name),
            (ConnectorKind::Stairs, VerticalDirection::Down, Locale::Ja) => format!("階段で{}へ下りる", tr.to_short_name),
            (ConnectorKind::Stairs, VerticalDirection::Down, Locale::En) => format!("Stairs down to {}", tr.to_short_name),
            (_, VerticalDirection::Up, Locale::Ja) => format!("{}へ上がる", tr.to_short_name),
            (_, VerticalDirection::Up, Locale::En) => format!("Go up to {}", tr.to_short_name),
            (_, VerticalDirection::Down, Locale::Ja) => format!("{}へ下りる", tr.to_short_name),
            (_, VerticalDirection::Down, Locale::En) => format!("Go down to {}", tr.to_short_name),
        };
        BannerText::new(text, locale)
    }

    fn transition_riding_text(&self, tr: &RouteTransition) -> BannerText {
        let locale = self.options.locale;
        let text = match (tr.kind, locale) {
            (ConnectorKind::Elevator, Locale::Ja) => format!("{}で降ります", tr.to_short_name),
            (ConnectorKind::Elevator, Locale::En) => format!("Get off at {}", tr.to_short_name),
            (_, Locale::Ja) => format!("{}へ移動中", tr.to_short_name),
            (_, Locale::En) => format!("Heading to {}", tr.to_short_name),
        };
        BannerText::new(text, locale)
    }

    fn transition_lookahead(&self, tr: &RouteTransition) -> Option<Lookahead> {
        let locale = self.options.locale;
        if tr.kind == ConnectorKind::Elevator && tr.door_hint.and_then(|h| h.exit) == Some(DoorSide::Rear) {
            let text = match locale {
                Locale::Ja => BannerText::new("後ろのドアが開きます", Locale::Ja),
                Locale::En => BannerText::new("Doors open behind you", Locale::En),
            };
            return Some(Lookahead { glyph: Glyph::Continue, text });
        }
        let after = tr.step_indices.last().map(|&i| i + 1)?;
        let next_step = self.route.steps.get(after)?;
        if next_step.maneuver == Maneuver::Arrive {
            return None;
        }
        Some(Lookahead { glyph: step_glyph(next_step), text: self.step_phrase(after) })
    }

    fn alight_text(&self, tr: &RouteTransition) -> BannerText {
        let locale = self.options.locale;
        let turn = tr.exit_bearing_deg.map(|exit_b| {
            let next_b = tangent_bearing_deg(&self.route, tr.end_m, 4.0);
            signed_angle_diff_deg(next_b, exit_b)
        });
        let text = match (turn, locale) {
            (Some(d), Locale::Ja) if (35.0..=150.0).contains(&d) => format!("{}です・降りて左へ", tr.to_short_name),
            (Some(d), Locale::En) if (35.0..=150.0).contains(&d) => format!("{} · turn left", tr.to_short_name),
            (Some(d), Locale::Ja) if (-150.0..=-35.0).contains(&d) => format!("{}です・降りて右へ", tr.to_short_name),
            (Some(d), Locale::En) if (-150.0..=-35.0).contains(&d) => format!("{} · turn right", tr.to_short_name),
            (Some(d), Locale::Ja) if d.abs() > 150.0 => format!("{}です・降りて反対へ", tr.to_short_name),
            (Some(d), Locale::En) if d.abs() > 150.0 => format!("{} · turn around", tr.to_short_name),
            (_, Locale::Ja) => format!("{}です・まっすぐ進む", tr.to_short_name),
            (_, Locale::En) => format!("{} · continue straight", tr.to_short_name),
        };
        BannerText::new(text, locale)
    }

    fn wrong_stop_text(&self, observed_short: &str, target_short: &str) -> BannerText {
        match self.options.locale {
            Locale::Ja => BannerText::new(format!("ここは{observed_short}です・{target_short}まで乗ったまま"), Locale::Ja),
            Locale::En => BannerText::new(format!("This is {observed_short} · stay on for {target_short}"), Locale::En),
        }
    }

    fn wrong_floor_text(&self, observed_short: &str, expected_short: &str) -> BannerText {
        match self.options.locale {
            Locale::Ja => BannerText::new(format!("{observed_short}にいます・ルートは{expected_short}"), Locale::Ja),
            Locale::En => BannerText::new(format!("You seem to be on {observed_short} · route is on {expected_short}"), Locale::En),
        }
    }

    fn arrived_text(&self) -> BannerText {
        let locale = self.options.locale;
        if let Some(last) = self.route.steps.last() {
            BannerText::new(last.instruction.get(locale), locale)
        } else {
            match locale {
                Locale::Ja => BannerText::new("目的地に到着", Locale::Ja),
                Locale::En => BannerText::new("Arrived", Locale::En),
            }
        }
    }
}

// ---- Pure geometry & metadata helpers ----------------------------------------

fn destination_guard_metadata(graph: &Graph, route: &GuidedRoute) -> (Vec<u32>, u32, Option<u32>) {
    let dest_node_id = graph.node_id(route.destination);
    let mut edge_ids = Vec::new();
    let mut from_node_id = None;
    if let Some(&last_edge_idx) = route.hop_edges.last() {
        let last_edge = graph.edge(last_edge_idx);
        edge_ids.push(last_edge.id);
        let other = if last_edge.to == route.destination { last_edge.from } else { last_edge.to };
        from_node_id = Some(graph.node_id(other));
        // If the very last hop is a tiny < 1 m stub on the same floor, also allow the hop right before it.
        if last_edge.geom_len_m < 1.0 && route.hop_edges.len() >= 2 {
            let prev_edge = graph.edge(route.hop_edges[route.hop_edges.len() - 2]);
            if graph.node_level(prev_edge.from) == graph.node_level(route.destination) || graph.node_level(prev_edge.to) == graph.node_level(route.destination)
            {
                edge_ids.push(prev_edge.id);
            }
        }
    }
    (edge_ids, dest_node_id, from_node_id)
}

fn remaining_gates(route: &GuidedRoute, progress_m: f64) -> Vec<Option<String>> {
    route.steps.iter().filter(|s| s.maneuver == Maneuver::PassTicketGate && s.cumulative_m > progress_m + 1e-6).map(|s| s.asset_id.clone()).collect()
}

fn step_start_m(step: &Step) -> f64 {
    (step.cumulative_m - step.distance_m).max(0.0)
}

fn is_decision_step(step: &Step) -> bool {
    matches!(
        step.maneuver,
        Maneuver::TurnLeft
            | Maneuver::TurnRight
            | Maneuver::SlightLeft
            | Maneuver::SlightRight
            | Maneuver::UTurn
            | Maneuver::TakeElevator
            | Maneuver::TakeEscalator
            | Maneuver::TakeStairs
            | Maneuver::TakeRamp
            | Maneuver::TakeMovingWalkway
            | Maneuver::PassTicketGate
            | Maneuver::Arrive
    )
}

fn next_decision_step(route: &GuidedRoute, done: &[bool], progress_m: f64, done_m: f64) -> usize {
    let last = route.steps.len().saturating_sub(1);
    for (i, step) in route.steps.iter().enumerate() {
        if !is_decision_step(step) {
            continue;
        }
        if step.maneuver == Maneuver::Arrive {
            return i;
        }
        if done.get(i).copied().unwrap_or(false) {
            continue;
        }
        if step_start_m(step) + done_m > progress_m {
            return i;
        }
    }
    last
}

/// Interpolates `(xyz, level, segment_index)` at route distance `m`.
fn point_at_m(route: &GuidedRoute, m: f64) -> ([f32; 3], LevelIdx, usize) {
    if route.points.is_empty() {
        return ([0.0; 3], 0, 0);
    }
    if route.points.len() == 1 || m <= 0.0 {
        let p = route.points[0];
        return (p.xyz, p.level, 0);
    }
    let total = *route.cumulative_m.last().unwrap_or(&0.0);
    if m >= total {
        let p = *route.points.last().unwrap();
        return (p.xyz, p.level, route.points.len() - 1);
    }
    let idx = route.cumulative_m.partition_point(|&c| c < m).clamp(1, route.points.len() - 1);
    let (a, b) = (route.points[idx - 1], route.points[idx]);
    let span = route.cumulative_m[idx] - route.cumulative_m[idx - 1];
    let t = if span > 1e-6 { ((m - route.cumulative_m[idx - 1]) / span).clamp(0.0, 1.0) as f32 } else { 1.0 };
    let xyz = [a.xyz[0] + (b.xyz[0] - a.xyz[0]) * t, a.xyz[1] + (b.xyz[1] - a.xyz[1]) * t, a.xyz[2] + (b.xyz[2] - a.xyz[2]) * t];
    let level = if t < 0.5 { a.level } else { b.level };
    (xyz, level, idx)
}

/// Compass bearing (degrees clockwise from north, `0 = N, 90 = E`) from `a` to `b`.
fn bearing_deg(a: [f32; 3], b: [f32; 3]) -> f32 {
    (b[0] - a[0]).atan2(b[1] - a[1]).to_degrees().rem_euclid(360.0)
}

/// Signed angle `a - b` wrapped into `(-180, 180]`.
fn signed_angle_diff_deg(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d <= -180.0 {
        d += 360.0;
    }
    d
}

fn angle_diff_abs_deg(a: f32, b: f32) -> f32 {
    signed_angle_diff_deg(a, b).abs()
}

/// Horizontal compass bearing along the route around `at_m + lookahead_m`.
fn tangent_bearing_deg(route: &GuidedRoute, at_m: f64, lookahead_m: f64) -> f32 {
    if route.points.len() < 2 {
        return 0.0;
    }
    let total = *route.cumulative_m.last().unwrap_or(&0.0);
    let target_m = (at_m + lookahead_m).min(total);
    let idx = route.cumulative_m.partition_point(|&c| c < target_m).clamp(1, route.points.len() - 1);
    // Search outwards from `idx` for the nearest segment with non-zero horizontal span.
    for delta in 0..route.points.len() {
        for cand in [idx.saturating_add(delta), idx.saturating_sub(delta)] {
            if cand >= 1 && cand < route.points.len() {
                let (a, b) = (route.points[cand - 1].xyz, route.points[cand].xyz);
                if (b[0] - a[0]).hypot(b[1] - a[1]) > 0.25 {
                    return bearing_deg(a, b);
                }
            }
        }
    }
    0.0
}

fn level_ref(levels: &Levels, level: LevelIdx) -> LevelRef {
    let canon = levels.canonical(level);
    let info = levels.get(canon);
    LevelRef { level_id: info.level_id.clone(), short_name: info.short_name.clone() }
}

fn build_strip(pkg: &LoadedPackage, route: &GuidedRoute) -> Vec<StripSegment> {
    let levels = pkg.levels();
    let total_m = route.cumulative_m.last().copied().unwrap_or(0.0).max(1.0);
    let mut out: Vec<StripSegment> = Vec::new();
    let mut current_group = None;
    let mut current_len = 0.0f64;
    let mut current_level: Option<LevelIdx> = None;

    for i in 1..route.points.len() {
        let p = route.points[i - 1];
        let seg_len = route.cumulative_m[i] - route.cumulative_m[i - 1];
        let canon = levels.canonical(p.level);
        let group = levels.get(canon).group;
        if current_group != Some(group) {
            if let Some(prev_lvl) = current_level {
                let info = levels.get(prev_lvl);
                out.push(StripSegment {
                    level_id: info.level_id.clone(),
                    short_name: info.short_name.clone(),
                    share: (current_len / total_m) as f32,
                    connector: None,
                });
            }
            current_group = Some(group);
            current_level = Some(canon);
            current_len = seg_len;
        } else {
            current_len += seg_len;
        }
    }
    if let Some(last_lvl) = current_level.or_else(|| route.points.first().map(|p| levels.canonical(p.level))) {
        let info = levels.get(last_lvl);
        out.push(StripSegment {
            level_id: info.level_id.clone(),
            short_name: info.short_name.clone(),
            share: (current_len / total_m).max(if out.is_empty() { 1.0 } else { 0.0 }) as f32,
            connector: None,
        });
    }
    // Annotate joints with connector kinds from transitions.
    for (idx, tr) in route.transitions.iter().enumerate() {
        if let Some(seg) = out.get_mut(idx) {
            seg.connector = Some(tr.kind);
        }
    }
    out
}

fn step_glyph(step: &Step) -> Glyph {
    let dir = step.floor_change.as_ref().map_or(VerticalDirection::Up, |fc| fc.direction);
    match step.maneuver {
        Maneuver::Start => Glyph::Start,
        Maneuver::Continue => Glyph::Continue,
        Maneuver::TurnLeft => Glyph::TurnLeft,
        Maneuver::TurnRight => Glyph::TurnRight,
        Maneuver::SlightLeft => Glyph::SlightLeft,
        Maneuver::SlightRight => Glyph::SlightRight,
        Maneuver::UTurn => Glyph::UTurn,
        Maneuver::TakeElevator => connector_glyph(ConnectorKind::Elevator, dir),
        Maneuver::TakeEscalator => connector_glyph(ConnectorKind::Escalator, dir),
        Maneuver::TakeStairs => connector_glyph(ConnectorKind::Stairs, dir),
        Maneuver::TakeRamp => connector_glyph(ConnectorKind::Ramp, dir),
        Maneuver::TakeMovingWalkway => Glyph::MovingWalkway,
        Maneuver::PassTicketGate => Glyph::Gate,
        Maneuver::Arrive => Glyph::Arrive,
    }
}

fn connector_glyph(kind: ConnectorKind, dir: VerticalDirection) -> Glyph {
    match (kind, dir) {
        (ConnectorKind::Elevator, VerticalDirection::Up) => Glyph::ElevatorUp,
        (ConnectorKind::Elevator, VerticalDirection::Down) => Glyph::ElevatorDown,
        (ConnectorKind::Escalator, VerticalDirection::Up) => Glyph::EscalatorUp,
        (ConnectorKind::Escalator, VerticalDirection::Down) => Glyph::EscalatorDown,
        (ConnectorKind::Stairs, VerticalDirection::Up) => Glyph::StairsUp,
        (ConnectorKind::Stairs, VerticalDirection::Down) => Glyph::StairsDown,
        (ConnectorKind::Ramp, VerticalDirection::Up) => Glyph::RampUp,
        (ConnectorKind::Ramp, VerticalDirection::Down) => Glyph::RampDown,
        (ConnectorKind::MovingWalkway, _) => Glyph::MovingWalkway,
        (ConnectorKind::Other, _) => Glyph::Continue,
    }
}

fn mode_u8(mode: NavMode) -> u8 {
    match mode {
        NavMode::Live => 0,
        NavMode::StepThrough => 1,
        NavMode::Demo => 2,
    }
}

fn phase_to_stage_u8(phase: &TripPhase) -> u8 {
    match phase {
        TripPhase::Guiding { stage: ManeuverStage::Cruise, .. } => nav_stage::CRUISE,
        TripPhase::Guiding { stage: ManeuverStage::Prepare, .. } => nav_stage::PREPARE,
        TripPhase::Guiding { stage: ManeuverStage::Imminent, .. } => nav_stage::IMMINENT,
        TripPhase::Transition { stage: RideStage::Approach, .. } => nav_stage::APPROACH,
        TripPhase::Transition { stage: RideStage::Board, .. } => nav_stage::BOARD,
        TripPhase::Transition { stage: RideStage::Waiting, .. } => nav_stage::WAITING,
        TripPhase::Transition { stage: RideStage::Riding, .. } => nav_stage::RIDING,
        TripPhase::Transition { stage: RideStage::WrongStop, .. } => nav_stage::WRONG_STOP,
        TripPhase::Transition { stage: RideStage::Alight, .. } => nav_stage::ALIGHT,
        TripPhase::Transition { stage: RideStage::Orient, .. } => nav_stage::ORIENT,
        TripPhase::OffRoute { .. } => nav_stage::OFF_ROUTE,
        TripPhase::WrongFloor { .. } => nav_stage::WRONG_FLOOR,
        TripPhase::Arriving => nav_stage::ARRIVING,
        TripPhase::Arrived => nav_stage::ARRIVED,
        TripPhase::Paused { .. } => nav_stage::PAUSED,
        TripPhase::Ended => nav_stage::ENDED,
    }
}
