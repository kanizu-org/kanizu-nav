//! Active navigation state machine (`knz_nav::Trip`).
//!
//! Pure, clock-free, I/O-free state machine that turns [`PositionEstimateView`]
//! fixes and time ticks into compact [`NavState`] snapshots, deduplicated
//! [`Cue`] events, and a `Copy` [`NavView`] for the map camera bridge.

use knz_core::guidance::tracker::{remaining_duration_s, Progress, RouteTracker, TrackerConfig};
use knz_core::guidance::{GateDirection, GuidedRoute, Maneuver, RouteTransition, Step, VerticalDirection};
use knz_core::nav::{estimate_flag, EstimateTier, MotionState, PositionEstimateView, VerticalMode};
use knz_core::package::l10n::CompactL10n;
use knz_core::package::levels::{LevelIdx, Levels};
use knz_core::package::manifest::{EscalatorStandSide, Locale};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{ConnectorKind, DoorSide, Graph, NodeIdx, ZoneIdx, NO_ASSET};
use knz_core::routing::spatial::LevelScope;
use knz_core::routing::{Fence, Profile};

use crate::landmarks::{self, EscalatorBank, Landmark, LandmarkIndex, Relation};
use crate::phrases::{self, act_word, fmt_u32, side_word, Act, Phrase, Side};
use crate::types::{
    camera_intent, nav_stage, nav_view_flag, Arrival, Banner, BannerText, Confidence, Cue, CueKind, Glyph, Haptic, Hud, LevelRef, Lookahead, ManeuverStage,
    NavError, NavMode, NavState, NavView, Prompt, RerouteDecision, RerouteOffer, RerouteReason, ResumeMode, RideStage, StripSegment, Tone, TransitionState,
    TripCommand, TripConfig, TripOptions, TripPhase, VoiceLevel,
};

const DEFAULT_SPEED_MPS: f32 = 1.25;

// ---- Demo timeline pacer ----------------------------------------------------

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
                node_id: route.steps.first().map(|s| s.from_node_id),
                edge_id: None,
                baro_altitude_m: p.map(|pt| pt.xyz[2]),
                baro_quarantined: false,
                baro_transition_confirmed: false,
                radio_accepted: true,
                flags: 0,
                ..PositionEstimateView::default()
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
            node_id: Some(node_id),
            edge_id,
            baro_altitude_m: Some(xyz[2]),
            baro_quarantined: false,
            baro_transition_confirmed: false,
            radio_accepted: true,
            flags: 0,
            ..PositionEstimateView::default()
        }
    }
}

/// A route [`Trip::block`] withdrew. The snapshot then shows none of it, so
/// where the traveller stood on it is kept here for the replan.
#[derive(Debug, Clone, Copy)]
struct Withdrawn {
    /// The replanning origin: where the traveller stood when the route was
    /// withdrawn (the fix, or the step paged to), then each later fix.
    origin: Option<NodeIdx>,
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
    /// The latest moment the trip was paused, arrived or ended, and expected no fix.
    idle_ms: Option<i64>,
    had_fix: bool,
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
    reroute_rate_limited_prompt: bool,
    declined_reroute_until_ms: Option<i64>,
    pending_offer: Option<RerouteOffer>,

    // Wrong-floor hysteresis
    wrong_floor_since_ms: Option<i64>,
    wrong_floor_observed: Option<LevelIdx>,
    wrong_floor_cue_emitted: bool,

    // The route withdrawn by [`Trip::block`] until one replaces it. Outlives
    // the `Blocked` phase through `Ended` / `UndoEnd`.
    withdrawn: Option<Withdrawn>,

    // Pause / End undo state
    pre_pause_phase: Option<TripPhase>,
    pause_on_route_start_m: Option<f64>,
    paused_at_ms: Option<i64>,
    pre_end_phase: Option<TripPhase>,
    ended_at_ms: Option<i64>,

    // Destination-edge arrival guard metadata
    destination_edge_ids: Vec<u32>,
    destination_node_id: u32,
    destination_from_node_id: Option<u32>,
    destination_zone: ZoneIdx,

    // Demo pacer
    demo: DemoTimeline,
    demo_seq: u64,

    // Static HUD strip template
    strip_template: Vec<StripSegment>,

    // Landmarks: the package index, then per step and per transition of the route.
    landmark_index: LandmarkIndex,
    landmarks: Vec<Option<Landmark>>,
    banks: Vec<Option<EscalatorBank>>,
    stand_side: Option<EscalatorStandSide>,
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
        let (destination_edge_ids, destination_node_id, destination_from_node_id, destination_zone) = destination_guard_metadata(pkg.graph(), &guided);
        let demo = DemoTimeline::build(pkg.graph(), &guided);
        let strip_template = build_strip(pkg, &guided);
        let landmark_index = LandmarkIndex::build(pkg);
        let landmarks = landmarks::select(pkg, &landmark_index, &guided);
        let banks = landmarks::escalator_banks(pkg, &guided);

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
                fence: Fence { package_generation: 0, overlay_revision: 0 },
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
                    anchor_ja: None,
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
            idle_ms: None,
            had_fix: false,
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
            reroute_rate_limited_prompt: false,
            declined_reroute_until_ms: None,
            pending_offer: None,
            wrong_floor_since_ms: None,
            wrong_floor_observed: None,
            wrong_floor_cue_emitted: false,
            withdrawn: None,
            pre_pause_phase: None,
            pause_on_route_start_m: None,
            paused_at_ms: None,
            pre_end_phase: None,
            ended_at_ms: None,
            destination_edge_ids,
            destination_node_id,
            destination_from_node_id,
            destination_zone,
            demo,
            demo_seq: 0,
            strip_template,
            landmark_index,
            landmarks,
            banks,
            stand_side: pkg.manifest().conventions.escalator_stand_side,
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

    pub fn last_now_ms(&self) -> i64 {
        self.last_now_ms
    }

    pub fn is_ended(&self) -> bool {
        matches!(self.state.phase, TripPhase::Ended)
    }

    /// In [`TripPhase::Blocked`]: no route to follow until one replaces it.
    pub fn is_blocked(&self) -> bool {
        matches!(self.state.phase, TripPhase::Blocked { .. })
    }

    /// True while the trip currently presents an active `OffRoute` reroute offer.
    pub fn has_pending_offer(&self) -> bool {
        matches!(self.state.phase, TripPhase::OffRoute { offer: Some(_) })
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
    ///
    /// The estimate's node counts only while it stands on the estimate's
    /// storey: a floor confirmation that moved the estimate clears the node,
    /// and the origin is then snapped on the confirmed storey.
    ///
    /// Once the route is withdrawn ([`block`](Self::block)) the origin is the
    /// one kept for it, never a step of the withdrawn route.
    pub fn current_origin_node(&self, pkg: &LoadedPackage) -> Option<NodeIdx> {
        if let Some(withdrawn) = self.withdrawn {
            return withdrawn.origin;
        }
        if let Some(node) = self.estimate_origin(pkg) {
            return Some(node);
        }
        if let Some(level) = self.nav_view.level {
            let step_node = self.route.steps.get(self.state.step_index as usize).map(|s| s.from_node);
            if step_node.is_none_or(|n| !pkg.levels().same_floor(pkg.graph().node_level(n), level)) {
                if let Some(snap) = pkg.snap_xy(self.nav_view.matched_xyz[0], self.nav_view.matched_xyz[1], level, LevelScope::Floor, 60.0) {
                    return Some(snap.node);
                }
            }
        }
        self.route.steps.get(self.state.step_index as usize).map(|s| s.from_node)
    }

    /// The node the last fix places the traveller on, on its storey.
    fn estimate_origin(&self, pkg: &LoadedPackage) -> Option<NodeIdx> {
        let est = self.last_estimate?;
        let graph = pkg.graph();
        let level = est.level;
        let on_floor = |node: NodeIdx| level.is_some_and(|level| pkg.levels().same_floor(graph.node_level(node), level));
        if let Some(node) = est.node_id.and_then(|id| graph.node_index(id)).filter(|&node| on_floor(node)) {
            return Some(node);
        }
        level.and_then(|level| pkg.snap_xy(est.xyz[0], est.xyz[1], level, LevelScope::Floor, 60.0)).map(|snap| snap.node)
    }

    /// Feeds one fresh [`PositionEstimateView`] into the state machine.
    #[inline(never)]
    pub fn on_estimate(&mut self, pkg: &LoadedPackage, estimate: &PositionEstimateView) -> &NavState {
        self.state.cues.clear();
        let now_ms = self.advance_clock(estimate.timestamp_ms);

        if matches!(self.state.phase, TripPhase::Ended) {
            return &self.state;
        }

        let prev_fix_ms = self.last_fix_ms;
        let is_first_fix = !self.had_fix;
        self.had_fix = true;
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
        if estimate.tier.is_tier0() {
            // Manual pin / QR anchor resolves any prior rate-limit FixPosition prompt.
            self.reroute_rate_limited_prompt = false;
        }
        if self.speed_mps < 0.3 {
            self.stationary_since_ms.get_or_insert(now_ms);
        } else {
            self.stationary_since_ms = None;
        }
        self.last_fix_xyz = Some(estimate.xyz);
        self.last_estimate = Some(*estimate);

        // Confidence update with hysteresis (Tier 0 and very first fix upgrade immediately).
        let raw_conf = self.classify_confidence(now_ms, Some(*estimate));
        let seed_immediate = estimate.tier.is_tier0() || (is_first_fix && self.confidence == Confidence::None && !self.auto_step_through);
        self.update_confidence(raw_conf, now_ms, seed_immediate);
        self.check_step_through_recovery(now_ms);

        // Blocked: the fix moves the traveller, never along the withdrawn route.
        if self.is_blocked() {
            if let Some(node) = self.estimate_origin(pkg) {
                self.withdrawn = Some(Withdrawn { origin: Some(node) });
            }
            self.state.seq += 1;
            self.rebuild_snapshot(pkg, now_ms, estimate.xyz, estimate.xyz, estimate.accuracy_m, estimate.level, estimate.floor_locked);
            return &self.state;
        }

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
                    self.shift_started_for_pause(now_ms);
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
                    let spoken = self.phrase2(Phrase::WrongFloor, &observed.short_name, &expected.short_name);
                    self.emit_cue(CueKind::WrongFloor, None, Some(Haptic::WrongFloor), Some(spoken), VoiceLevel::Alerts, None, now_ms);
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

        // 3. Off-route hysteresis (outside Transition, OR while in Approach).
        if !handled_transition || matches!(self.state.phase, TripPhase::Transition { stage: RideStage::Approach, .. }) {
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
        let now_ms = self.advance_clock(now_ms);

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
        if self.options.mode == NavMode::Demo && !matches!(self.state.phase, TripPhase::Paused { .. } | TripPhase::Arrived | TripPhase::Blocked { .. }) {
            let elapsed_s = ((now_ms - self.started_ms).max(0) as f64 / 1000.0) * f64::from(self.options.demo_speed.max(0.05));
            self.demo_seq += 1;
            let sample = self.demo.sample(&self.route, elapsed_s, now_ms, self.demo_seq);
            return self.on_estimate(pkg, &sample);
        }

        // Age confidence in Live mode, while a fix is expected.
        if self.options.mode == NavMode::Live && self.expects_fixes() {
            let raw_conf = self.classify_confidence(now_ms, self.last_estimate);
            self.update_confidence(raw_conf, now_ms, false);

            if self.silence_ms(now_ms) >= self.config.fix_none_age_ms {
                self.confidence = Confidence::None;
                self.pending_confidence = None;
                self.high_since_ms = None;
                // A withdrawn route has no step to fall back to: the switch waits for the next route.
                if self.options.mode == NavMode::Live && self.withdrawn.is_none() {
                    self.options.mode = NavMode::StepThrough;
                    self.auto_step_through = true;
                    if !self.blackout_cue_emitted {
                        self.blackout_cue_emitted = true;
                        let spoken = self.phrase0(Phrase::BlackoutStepThrough);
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
                        if self.orient_started_ms.is_some_and(|t| now_ms.saturating_sub(t) >= self.config.orient_duration_ms) {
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

        self.refresh_snapshot(pkg, now_ms);
        &self.state
    }

    /// Applies an explicit user/host command.
    #[inline(never)]
    pub fn command(&mut self, pkg: &LoadedPackage, cmd: TripCommand, now_ms: i64) -> Result<&NavState, NavError> {
        self.state.cues.clear();
        let now_ms = self.advance_clock(now_ms);

        match cmd {
            TripCommand::Pause => {
                if matches!(self.state.phase, TripPhase::Ended | TripPhase::Arrived) {
                    return Err(NavError::InvalidState("cannot pause an ended or arrived trip".into()));
                }
                // A blocked trip has no guidance to pause: it stays blocked, so that
                // neither resuming nor a fix brings the withdrawn route back.
                if !matches!(self.state.phase, TripPhase::Paused { .. } | TripPhase::Blocked { .. }) {
                    self.pre_pause_phase = Some(self.state.phase.clone());
                    self.pause_on_route_start_m = None;
                    self.paused_at_ms = Some(now_ms);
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
                self.shift_started_for_pause(now_ms);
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
                self.started_ms = self.started_ms.saturating_add(now_ms.saturating_sub(ended_at));
                self.state.phase = self.pre_end_phase.take().unwrap_or(TripPhase::Guiding { maneuver: 1, stage: ManeuverStage::Cruise });
                self.ended_at_ms = None;
                self.state.undo_end_until_ms = None;
            }
            TripCommand::NextStep => {
                if matches!(self.state.phase, TripPhase::Ended) {
                    return Err(NavError::InvalidState("trip has ended".into()));
                }
                if self.is_blocked() {
                    return Err(NavError::InvalidState("a blocked trip has no step to page to".into()));
                }
                let next = (self.state.step_index as usize + 1).min(self.route.steps.len().saturating_sub(1));
                self.jump_to_step(pkg, next, now_ms);
            }
            TripCommand::PrevStep => {
                if matches!(self.state.phase, TripPhase::Ended) {
                    return Err(NavError::InvalidState("trip has ended".into()));
                }
                if self.is_blocked() {
                    return Err(NavError::InvalidState("a blocked trip has no step to page to".into()));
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
                self.declined_reroute_until_ms = Some(now_ms.saturating_add(self.config.reroute_decline_cooldown_ms));
                let man = next_decision_step(&self.route, &self.done_steps, self.tracker.progress_m(), self.config.maneuver_done_m);
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
            TripCommand::ConfirmFloor { level_id } => {
                let confirmed = pkg.levels().index_of(&level_id).ok_or_else(|| NavError::UnknownLevel(level_id.clone()))?;
                self.wrong_floor_since_ms = None;
                self.wrong_floor_observed = None;
                self.wrong_floor_cue_emitted = false;
                if let Some(ref mut est) = self.last_estimate {
                    if !est.level.is_some_and(|l| pkg.levels().same_floor(l, confirmed)) {
                        est.level = Some(confirmed);
                        est.node_id = None;
                        est.edge_id = None;
                    }
                }
                let expected = self.expected_level_at(self.tracker.progress_m());
                if self.is_blocked() {
                    // No route to compare the floor with: the host plans again from that
                    // floor, from the origin kept while it is on it.
                    let graph = pkg.graph();
                    let kept = self.withdrawn.and_then(|w| w.origin).filter(|&node| pkg.levels().same_floor(graph.node_level(node), confirmed));
                    let xyz = self.nav_view.raw_xyz;
                    let origin = kept
                        .or_else(|| self.estimate_origin(pkg))
                        .or_else(|| pkg.snap_xy(xyz[0], xyz[1], confirmed, LevelScope::Floor, 60.0).map(|snap| snap.node));
                    self.withdrawn = Some(Withdrawn { origin });
                } else if pkg.levels().same_floor(confirmed, expected) {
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
                self.state.prompt = None;
                if !self.arrived_emitted {
                    self.arrived_emitted = true;
                    let spoken = self.arrived_spoken();
                    self.emit_cue(
                        CueKind::Arrived,
                        // A withdrawn route has no last step to name.
                        self.withdrawn.is_none().then(|| self.route.steps.len().saturating_sub(1) as u32),
                        Some(Haptic::Arrival),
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
                            self.paused_at_ms = None;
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

        self.refresh_snapshot(pkg, now_ms);
        Ok(&self.state)
    }

    /// Evaluates a candidate reroute computed by the host when [`reroute_needed`](Self::reroute_needed)
    /// is true. Applies it silently when within cost/rate budgets and fare gates are unchanged;
    /// otherwise enters [`TripPhase::OffRoute`] with an explicit [`RerouteOffer`].
    #[inline(never)]
    pub fn evaluate_reroute(&mut self, pkg: &LoadedPackage, candidate: GuidedRoute, now_ms: i64) -> RerouteDecision {
        self.reroute_needed = false;
        let now_ms = self.advance_clock(now_ms);

        if !self.reroute_allowed() || self.declined_reroute_until_ms.is_some_and(|until| now_ms < until) {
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
            self.reroute_rate_limited_prompt = true;
            self.refresh_snapshot(pkg, now_ms);
            RerouteDecision::Suppressed
        } else if !spacing_ok {
            // Within minimum spacing since the last swap: suppress rather than escalating to a warning offer.
            self.drift_start_ms = None;
            RerouteDecision::Suppressed
        } else {
            let offer = RerouteOffer { delta_s, delta_m, new_duration_s: new_s, new_distance_m: new_m, fare_gate_change };
            self.pending_offer = Some(offer.clone());
            self.state.phase = TripPhase::OffRoute { offer: Some(offer.clone()) };
            let spoken = self.phrase0(Phrase::OffRouteSpoken);
            self.emit_cue(CueKind::OffRoute, None, Some(Haptic::OffRoute), Some(spoken), VoiceLevel::Alerts, None, now_ms);
            self.refresh_snapshot(pkg, now_ms);
            RerouteDecision::Offered(offer)
        }
    }

    /// Emits a `StepFreeBlocked` warning cue (ADR-05) without dropping the current route.
    /// A reroute offer still on the table is withdrawn: no step-free route to the
    /// destination remains for it to describe.
    #[inline(never)]
    pub fn record_step_free_blocked(&mut self, pkg: &LoadedPackage, now_ms: i64) -> &NavState {
        let now_ms = self.advance_clock(now_ms);
        self.reroute_needed = false;
        if self.pending_offer.take().is_some() && matches!(self.state.phase, TripPhase::OffRoute { offer: Some(_) }) {
            self.state.phase = TripPhase::OffRoute { offer: None };
        }
        self.state.prompt = Some(Prompt::StepFreeBlocked);
        let spoken = self.phrase0(Phrase::StepFreeBlocked);
        self.emit_cue(CueKind::StepFreeBlocked, None, Some(Haptic::StepFreeBlocked), Some(spoken), VoiceLevel::Alerts, None, now_ms);
        self.refresh_snapshot(pkg, now_ms);
        &self.state
    }

    /// Withdraws the route: it crosses a connector now out of service and the
    /// host found no other under the trip's constraints. Enters
    /// [`TripPhase::Blocked`], drops any offer or pending reroute, and raises
    /// one warning cue with the staff-assistance prompt. The destination and
    /// the traveller's position stay for the route that later replaces it
    /// ([`replace_route`](Self::replace_route)).
    #[inline(never)]
    pub fn block(&mut self, pkg: &LoadedPackage, step_free: bool, now_ms: i64) -> &NavState {
        self.state.cues.clear();
        let now_ms = self.advance_clock(now_ms);
        // Taken before the snapshot goes blank: the step paged to counts with no fix.
        self.withdrawn = Some(Withdrawn { origin: self.current_origin_node(pkg) });
        self.reroute_needed = false;
        self.reroute_rate_limited_prompt = false;
        self.pending_offer = None;
        self.drift_start_ms = None;
        self.wrong_floor_since_ms = None;
        self.wrong_floor_observed = None;
        self.waiting_since_ms = None;
        self.riding_since_ms = None;
        self.pre_pause_phase = None;
        self.pause_on_route_start_m = None;
        self.state.phase = TripPhase::Blocked { step_free };
        let (kind, haptic, phrase) = if step_free {
            (CueKind::StepFreeBlocked, Haptic::StepFreeBlocked, Phrase::StepFreeBlocked)
        } else {
            (CueKind::OffRoute, Haptic::Warning, Phrase::NoRoute)
        };
        let spoken = self.phrase0(phrase);
        self.emit_cue(kind, None, Some(haptic), Some(spoken), VoiceLevel::Alerts, None, now_ms);
        let raw = self.last_estimate.map_or(self.nav_view.raw_xyz, |e| e.xyz);
        let acc = self.nav_view.accuracy_m;
        let level = self.last_estimate.and_then(|e| e.level).or(self.nav_view.level);
        let locked = (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0;
        self.state.seq += 1;
        self.rebuild_snapshot(pkg, now_ms, raw, raw, acc, level, locked);
        &self.state
    }

    /// Replaces the active route mid-trip while keeping `cue_seq` and session history intact.
    #[inline(never)]
    pub fn replace_route(&mut self, pkg: &LoadedPackage, guided: GuidedRoute, reason: RerouteReason, now_ms: i64) -> &NavState {
        let now_ms = self.advance_clock(now_ms);
        let step_count = guided.steps.len();
        let tr_count = guided.transitions.len();
        let (destination_edge_ids, destination_node_id, destination_from_node_id, destination_zone) = destination_guard_metadata(pkg.graph(), &guided);
        self.demo = DemoTimeline::build(pkg.graph(), &guided);
        if self.options.mode == NavMode::Demo {
            self.started_ms = now_ms;
        }
        self.strip_template = build_strip(pkg, &guided);
        self.landmarks = landmarks::select(pkg, &self.landmark_index, &guided);
        self.banks = landmarks::escalator_banks(pkg, &guided);
        self.route = guided;
        self.withdrawn = None;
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
        self.reroute_rate_limited_prompt = false;
        self.declined_reroute_until_ms = None;
        self.pending_offer = None;
        self.wrong_floor_since_ms = None;
        self.wrong_floor_observed = None;
        self.wrong_floor_cue_emitted = false;
        self.pre_pause_phase = None;
        self.pause_on_route_start_m = None;
        self.paused_at_ms = None;
        self.pre_end_phase = None;
        self.ended_at_ms = None;
        self.state.undo_end_until_ms = None;
        self.destination_edge_ids = destination_edge_ids;
        self.destination_node_id = destination_node_id;
        self.destination_from_node_id = destination_from_node_id;
        self.destination_zone = destination_zone;
        self.state.fence = self.route.fence;
        self.state.step_count = step_count as u32;
        self.state.prompt = None;

        let man = next_decision_step(&self.route, &self.done_steps, 0.0, self.config.maneuver_done_m);
        self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };

        if matches!(
            reason,
            RerouteReason::SilentAuto | RerouteReason::AcceptedOffer | RerouteReason::OptionChange | RerouteReason::WrongFloor | RerouteReason::Detour
        ) {
            let spoken = self.phrase0(Phrase::RouteUpdated);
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

    /// Measures `estimate` again, along the route that replaced the one it was
    /// first measured on, keeping the cues already raised for it (the
    /// `RouteUpdated` announcement among them). Call it after a fix whose
    /// reroute was applied silently, so the trip's progress is that fix's
    /// position on the new route, not the route's start.
    pub fn remeasure(&mut self, pkg: &LoadedPackage, estimate: &PositionEstimateView) -> &NavState {
        let raised = std::mem::take(&mut self.state.cues);
        self.on_estimate(pkg, estimate);
        let mut later = std::mem::replace(&mut self.state.cues, raised);
        self.state.cues.append(&mut later);
        &self.state
    }

    pub fn update_route_profile(&mut self, profile: Profile, prefer_indoor: bool) {
        self.options.profile = profile;
        self.options.prefer_indoor = prefer_indoor;
    }

    // ---- Internal helpers -------------------------------------------------------

    /// Moves the clock to `now_ms`, never back, and returns it. Every way out
    /// of a pause goes through here first, so none of them counts the pause as silence.
    fn advance_clock(&mut self, now_ms: i64) -> i64 {
        self.last_now_ms = now_ms.max(self.last_now_ms);
        if !self.expects_fixes() {
            self.idle_ms = Some(self.last_now_ms);
        }
        self.last_now_ms
    }

    /// Whether going without a fix means the signal is lost.
    fn expects_fixes(&self) -> bool {
        !matches!(self.state.phase, TripPhase::Paused { .. } | TripPhase::Arrived | TripPhase::Ended)
    }

    /// How long a fix has been missing while the trip expected one.
    fn silence_ms(&self, now_ms: i64) -> i64 {
        now_ms.saturating_sub(self.last_fix_ms.max(self.idle_ms).unwrap_or(self.started_ms))
    }

    fn shift_started_for_pause(&mut self, now_ms: i64) {
        if let Some(paused_at) = self.paused_at_ms.take() {
            self.started_ms = self.started_ms.saturating_add(now_ms.saturating_sub(paused_at));
        }
    }

    fn refresh_snapshot(&mut self, pkg: &LoadedPackage, now_ms: i64) {
        let matched = self.nav_view.matched_xyz;
        let raw = self.nav_view.raw_xyz;
        let acc = self.nav_view.accuracy_m;
        let lvl = self.nav_view.level;
        let locked = (self.nav_view.flags & nav_view_flag::FLOOR_LOCKED) != 0;
        self.state.seq += 1;
        self.rebuild_snapshot(pkg, now_ms, matched, raw, acc, lvl, locked);
    }

    fn phrase0(&self, phrase: Phrase) -> BannerText {
        phrases::render(phrase, self.options.locale, "", "")
    }

    fn phrase1(&self, phrase: Phrase, a0: &str) -> BannerText {
        phrases::render(phrase, self.options.locale, a0, "")
    }

    fn phrase2(&self, phrase: Phrase, a0: &str, a1: &str) -> BannerText {
        phrases::render(phrase, self.options.locale, a0, a1)
    }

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
        remaining_m > self.config.no_reroute_near_dest_m
    }

    fn classify_confidence(&self, now_ms: i64, estimate: Option<PositionEstimateView>) -> Confidence {
        let Some(est) = estimate else {
            return Confidence::None;
        };
        let age_ms = self.silence_ms(now_ms);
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
        if self.withdrawn.is_none() && self.auto_step_through && self.options.mode == NavMode::StepThrough && self.confidence == Confidence::High {
            if let Some(since) = self.high_since_ms {
                if now_ms.saturating_sub(since) >= self.config.step_through_return_high_ms {
                    self.options.mode = NavMode::Live;
                    self.auto_step_through = false;
                    self.blackout_cue_emitted = false;
                    let spoken = self.phrase0(Phrase::LiveResumed);
                    self.emit_cue(CueKind::ModeChanged, None, None, Some(spoken), VoiceLevel::Alerts, None, now_ms);
                }
            }
        }
    }

    #[inline(never)]
    fn step_transition(&mut self, pkg: &LoadedPackage, est: &PositionEstimateView, progress: &Progress, now_ms: i64) -> bool {
        // Never clobber an active OffRoute offer by re-entering Approach.
        if matches!(self.state.phase, TripPhase::OffRoute { .. }) {
            return false;
        }

        let levels = pkg.levels();
        let speed = f64::from(self.speed_mps.max(0.5));
        let approach_thresh = self.config.approach_m.max(self.config.approach_s * speed);
        let imminent_thresh = self.config.imminent_m.max(self.config.imminent_s * speed);

        // Determine if we are currently in a transition or should enter one.
        let active_ti = match self.state.phase {
            TripPhase::Transition { transition, .. } => Some(transition as usize),
            _ => {
                let next_man = next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m);
                self.route.transitions.iter().enumerate().find_map(|(ti, tr)| {
                    if self.completed_transitions.get(ti).copied().unwrap_or(false) {
                        return None;
                    }
                    // Only enter Approach once this transition is the next decision step
                    // (so a turn 10 m before an escalator keeps its Prepare/Imminent cues),
                    // or if the traveller is already past the transition's entry mouth.
                    let is_next = tr.step_indices.first().copied() == Some(next_man);
                    let already_inside = progress.progress_m >= tr.start_m + 0.5;
                    if !is_next && !already_inside {
                        return None;
                    }
                    let to_start = tr.start_m - progress.progress_m;
                    if to_start <= approach_thresh && progress.progress_m < tr.end_m - 0.1 {
                        Some(ti)
                    } else {
                        None
                    }
                })
            }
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
        let from_z = pkg.level_package_z_m(tr_from_level);
        let to_z = pkg.level_package_z_m(tr_to_level);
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
                    let intermediate = self.detect_wrong_stop(pkg, &self.route.transitions[ti], est, now_ms);
                    if let Some(obs_lvl) = intermediate {
                        self.wrong_stop_level = Some(obs_lvl);
                        self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::WrongStop };
                        if self.wrong_stop_announced != Some(obs_lvl) {
                            self.wrong_stop_announced = Some(obs_lvl);
                            let obs_short = &levels.get(levels.canonical(obs_lvl)).short_name;
                            let target_short = self.route.transitions[ti].to_short_name(levels);
                            let spoken = self.phrase2(Phrase::WrongStop, obs_short, target_short);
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
                // Suppress reroute inside the Orient window until it finishes or escalates.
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
                        let spoken = self.phrase0(Phrase::WrongWaySpoken);
                        self.emit_cue(CueKind::WrongWay, None, Some(Haptic::Warning), Some(spoken), VoiceLevel::Alerts, None, now_ms);
                    }
                } else if progress.distance_from_route_m <= 3.0 && progress.progress_m >= self.orient_start_progress_m + 1.5 {
                    self.orient_wrong_way = false;
                    self.orient_wrong_way_emitted = false;
                }

                let dist_done = progress.progress_m >= tr_end_m + self.config.orient_distance_m;
                let time_done = self.orient_started_ms.is_some_and(|t| now_ms.saturating_sub(t) >= self.config.orient_duration_ms);
                let wrong_way_escalate = self.orient_wrong_way && (time_done || f64::from(moved_m) >= self.config.orient_distance_m);
                if (!self.orient_wrong_way && (dist_done || time_done)) || wrong_way_escalate {
                    self.finish_orient(ti, progress.progress_m, levels);
                    return false;
                }
            }
        }
        true
    }

    fn detect_wrong_stop(&self, pkg: &LoadedPackage, tr: &RouteTransition, est: &PositionEstimateView, now_ms: i64) -> Option<LevelIdx> {
        let levels = pkg.levels();
        // Direct signal from the vertical classifier while stopped inside an elevator cab.
        if est.vertical_mode == VerticalMode::Stopped {
            if let Some(obs) = est.stop_level.or(est.level) {
                let is_intermediate_stop = tr.stop_levels.iter().any(|&stop| levels.same_floor(stop, obs));
                if is_intermediate_stop && !levels.same_floor(obs, tr.from_level) && !levels.same_floor(obs, tr.to_level) {
                    return Some(levels.canonical(obs));
                }
            }
        }
        let plateaued = est
            .baro_altitude_m
            .is_some_and(|alt| self.baro_plateau_alt.is_some_and(|(ref_alt, since)| (alt - ref_alt).abs() <= 0.4 && now_ms.saturating_sub(since) >= 1_500));
        let stopped = est.motion == MotionState::Stationary || est.tier.is_tier0() || plateaued;
        if !stopped {
            return None;
        }
        // Case A: estimate reports an intermediate stop level while stationary/plateaued.
        if let Some(obs) = est.level {
            let is_intermediate_stop = tr.stop_levels.iter().any(|&stop| levels.same_floor(stop, obs));
            if is_intermediate_stop
                && !levels.same_floor(obs, tr.from_level)
                && !levels.same_floor(obs, tr.to_level)
                && (est.floor_locked || est.baro_transition_confirmed || est.floor_confidence >= 0.6 || est.tier.is_tier0())
            {
                return Some(levels.canonical(obs));
            }
        }
        // Case B: barometer altitude plateaus within 1.2 m of an intermediate stop for >= 1.5 s (or stationary).
        if let Some(alt) = est.baro_altitude_m {
            for &stop in &tr.stop_levels {
                if !levels.same_floor(stop, tr.from_level) && !levels.same_floor(stop, tr.to_level) {
                    let stop_z = pkg.level_package_z_m(stop);
                    if (alt - stop_z).abs() <= 1.2 {
                        return Some(levels.canonical(stop));
                    }
                }
            }
        }
        None
    }

    fn compute_ride_fraction(&self, tr: &RouteTransition, est: &PositionEstimateView, progress_m: f64, from_z: f32, to_z: f32, now_ms: i64) -> f32 {
        let dz = to_z - from_z;
        if let Some(alt) = est.vertical_z_m.or(est.baro_altitude_m) {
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
        self.pdr_since_anchor_m = 0.0;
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

    fn step_off_route(&mut self, est: &PositionEstimateView, progress: &Progress, tolerance: f32, now_ms: i64) {
        if !self.reroute_allowed() {
            self.drift_start_ms = None;
            return;
        }
        if progress.distance_from_route_m > tolerance && !progress.wrong_floor {
            if self.declined_reroute_until_ms.is_some_and(|until| now_ms < until) {
                self.drift_start_ms = None;
                return;
            }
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
            // Returned within tolerance: clear drift, cooldown & any pending OffRoute offer.
            self.drift_start_ms = None;
            self.reroute_needed = false;
            self.declined_reroute_until_ms = None;
            if matches!(self.state.phase, TripPhase::OffRoute { .. }) {
                self.pending_offer = None;
                let man = next_decision_step(&self.route, &self.done_steps, progress.progress_m, self.config.maneuver_done_m);
                self.state.phase = TripPhase::Guiding { maneuver: man as u32, stage: ManeuverStage::Cruise };
            }
        }
    }

    #[inline(never)]
    fn step_guiding_and_arrival(&mut self, pkg: &LoadedPackage, est: &PositionEstimateView, progress: &Progress, now_ms: i64) {
        let levels = pkg.levels();
        let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
        let remaining_m = (total_m - progress.progress_m).max(0.0);
        let dest_pt = self.route.points.last().copied();
        let on_dest_floor = dest_pt.is_none_or(|dest| est.level.is_some_and(|obs| levels.same_floor(obs, dest.level)));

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
            if near_dest && self.on_destination_edge(pkg.graph(), est, progress, remaining_m) {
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
                    let spoken = self.arrived_spoken();
                    self.emit_cue(
                        CueKind::Arrived,
                        Some(self.route.steps.len().saturating_sub(1) as u32),
                        Some(Haptic::Arrival),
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

    /// Destination-edge arrival guard: ensures a parallel corridor behind a
    /// concourse wall or across a ticket gate cannot trigger premature arrival.
    #[inline(never)]
    fn on_destination_edge(&self, graph: &Graph, est: &PositionEstimateView, progress: &Progress, remaining_m: f64) -> bool {
        if (est.flags & estimate_flag::ZONE_AMBIGUOUS) != 0 {
            return false;
        }
        for s in &self.route.steps {
            if s.maneuver == Maneuver::PassTicketGate && s.cumulative_m > progress.progress_m + 0.5 {
                return false;
            }
        }
        if let Some(node_id) = est.node_id {
            if let Some(node) = graph.node_index(node_id) {
                if graph.node_zone(node) != self.destination_zone {
                    return false;
                }
            }
        }
        // Zero-length route (origin == destination).
        if self.destination_edge_ids.is_empty() {
            return true;
        }
        // Explicit edge id from positioning engine: MUST be on a destination edge in the same fare zone.
        if let Some(eid) = est.edge_id {
            if let Some(i) = graph.edge_index(eid) {
                let edge = graph.edge(i);
                if edge.fare_gate {
                    return est.node_id == Some(self.destination_node_id) && remaining_m <= 1.5 && progress.distance_from_route_m <= 1.5;
                }
                if edge.zone != self.destination_zone {
                    return false;
                }
                if self.destination_edge_ids.contains(&eid) {
                    return true;
                }
                let touches_dest = edge.from == self.route.destination || edge.to == self.route.destination;
                return touches_dest && est.node_id == Some(self.destination_node_id) && progress.distance_from_route_m <= 1.5;
            }
            return self.destination_edge_ids.contains(&eid);
        }
        // Explicit node id without edge_id.
        if let Some(node_id) = est.node_id {
            if node_id == self.destination_node_id || self.destination_from_node_id == Some(node_id) {
                return progress.distance_from_route_m <= 2.5;
            }
            return false;
        }
        // Fallback for raw synthetic fixes with no graph edge/node attached:
        // must match the final hop within the final 5 m polyline stretch tightly.
        if let (Some(seg), Some(last)) = (self.tracker.matched_segment(), self.route.points.last()) {
            if let Some(pt) = self.route.points.get(seg) {
                return pt.hop == last.hop && remaining_m <= 5.0 && progress.distance_from_route_m <= 2.5;
            }
        }
        false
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
        // Keep transition completion aligned with step index (so PrevStep past a
        // completed transition resets it cleanly).
        for (ti, tr) in self.route.transitions.iter().enumerate() {
            let before = tr.step_indices.last().is_some_and(|&last| last < step_idx);
            if let Some(slot) = self.completed_transitions.get_mut(ti) {
                *slot = before;
            }
            if !before {
                if let Some(slot) = self.boarded_transitions.get_mut(ti) {
                    *slot = false;
                }
                if let Some(slot) = self.alighted_transitions.get_mut(ti) {
                    *slot = false;
                }
            }
        }

        if step.maneuver == Maneuver::Arrive {
            self.state.phase = TripPhase::Arrived;
            if !self.arrived_emitted {
                self.arrived_emitted = true;
                let spoken = self.arrived_spoken();
                self.emit_cue(CueKind::Arrived, Some(step_idx as u32), Some(Haptic::Arrival), Some(spoken), VoiceLevel::Alerts, None, now_ms);
            }
        } else {
            self.arrived_emitted = false;
            if let Some(ti) = self.route.transitions.iter().position(|t| t.step_indices.contains(&step_idx)) {
                self.state.phase = TripPhase::Transition { transition: ti as u32, stage: RideStage::Approach };
            } else {
                self.state.phase = TripPhase::Guiding { maneuver: step_idx as u32, stage: ManeuverStage::Prepare };
            }
        }
        let _ = pkg;
    }

    // ---- Cue emission with deduplication, expires_at_m & 3 s haptic cooldown ----

    fn is_ic_only_gate_step(&self, step_idx: usize) -> bool {
        self.route.steps.get(step_idx).is_some_and(|s| s.maneuver == Maneuver::PassTicketGate && s.ic_only)
    }

    fn append_ic_only_warning(&self, spoken: &mut BannerText) {
        let warn = self.phrase0(Phrase::IcOnlyGate);
        let sep = match self.options.locale {
            Locale::Ja | Locale::ZhHant | Locale::ZhHans => "。",
            Locale::En | Locale::Ko => ". ",
        };
        spoken.text.push_str(sep);
        spoken.text.push_str(&warn.text);
    }

    fn emit_maneuver_prepare(&mut self, step_idx: usize, at_m: f64, now_ms: i64) {
        if step_idx >= self.prepared_steps.len() || self.prepared_steps[step_idx] {
            return;
        }
        if self.tracker.progress_m() > at_m + 1.0 {
            return;
        }
        self.prepared_steps[step_idx] = true;
        let is_ic_only_gate = self.is_ic_only_gate_step(step_idx);
        let mut spoken = self.step_spoken(step_idx);
        if is_ic_only_gate {
            self.append_ic_only_warning(&mut spoken);
        }
        let voice_level = if is_ic_only_gate { VoiceLevel::Alerts } else { VoiceLevel::Full };
        self.emit_cue(CueKind::Prepare, Some(step_idx as u32), None, Some(spoken), voice_level, Some(at_m + 2.0), now_ms);
    }

    fn emit_maneuver_imminent(&mut self, step_idx: usize, at_m: f64, now_ms: i64) {
        if step_idx >= self.imminent_steps.len() || self.imminent_steps[step_idx] {
            return;
        }
        if self.tracker.progress_m() > at_m + 1.0 {
            return;
        }
        self.imminent_steps[step_idx] = true;
        let warn_ic_only = self.is_ic_only_gate_step(step_idx) && !self.prepared_steps.get(step_idx).copied().unwrap_or(false);
        let mut spoken = self.step_spoken(step_idx);
        if warn_ic_only {
            if let Some(slot) = self.prepared_steps.get_mut(step_idx) {
                *slot = true;
            }
            self.append_ic_only_warning(&mut spoken);
        }
        let voice_level = if warn_ic_only { VoiceLevel::Alerts } else { VoiceLevel::Full };
        let haptic = self.route.steps.get(step_idx).map_or(Haptic::Tick, |s| directional_haptic(s.maneuver, Haptic::Tick));
        self.emit_cue(CueKind::Imminent, Some(step_idx as u32), Some(haptic), Some(spoken), voice_level, Some(at_m + 2.0), now_ms);
    }

    fn emit_transition_board(&mut self, ti: usize, step_idx: usize, at_m: f64, now_ms: i64) {
        if ti >= self.boarded_transitions.len() || self.boarded_transitions[ti] {
            return;
        }
        self.boarded_transitions[ti] = true;
        let spoken = self.step_spoken(step_idx);
        let haptic = self.route.steps.get(step_idx).map_or(Haptic::Double, |s| directional_haptic(s.maneuver, Haptic::Double));
        self.emit_cue(CueKind::Act, Some(step_idx as u32), Some(haptic), Some(spoken), VoiceLevel::Full, Some(at_m + 3.0), now_ms);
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
        if self.withdrawn.is_some() {
            self.rebuild_withdrawn_snapshot(pkg.levels(), now_ms, raw_xyz, accuracy_m, level, floor_locked);
            return;
        }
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
                    signed_angle_diff_deg(next_b, exit_b)
                });
                if matches!(stage, RideStage::Alight | RideStage::Orient) {
                    exit_axis_deg = tr.exit_bearing_deg;
                }
                TransitionState {
                    transition_index: transition,
                    asset_id: tr.asset_ids.first().cloned(),
                    edge_keys: tr.edge_keys.clone(),
                    kind: tr.kind,
                    direction: tr.direction,
                    from: level_ref(levels, tr.from_level),
                    to: level_ref(levels, tr.to_level),
                    stage,
                    ride_fraction,
                    flight_count: tr.flight_count,
                    observed_stop: self.wrong_stop_level.map(|l| level_ref(levels, l)),
                    exit_turn_deg,
                    door: tr.door_hint,
                    stops: tr.stop_names(levels),
                    bank: self.banks.get(ti).copied().flatten(),
                    stand_side: if tr.kind == ConnectorKind::Escalator { self.stand_side } else { None },
                }
            })
        } else {
            None
        };

        // Build Banner & compute to_maneuver_m.
        let (banner, to_maneuver_m, anchor_pois) = self.build_banner(levels, progress_m, step_index, transition_state.as_ref());

        // Build Prompt: deliberate rate-limit prompt is tracked separately so confidence-based
        // FixPosition clears automatically once confidence recovers.
        let prompt = match &self.state.phase {
            TripPhase::OffRoute { offer: Some(o) } => Some(Prompt::RerouteOffer(o.clone())),
            TripPhase::WrongFloor { observed, expected } => Some(Prompt::WrongFloor { observed: observed.clone(), expected: expected.clone() }),
            TripPhase::Transition { stage: RideStage::Waiting, .. } => self.state.prompt.clone(),
            _ if matches!(self.state.prompt, Some(Prompt::StepFreeBlocked | Prompt::ConfirmArrival)) => self.state.prompt.clone(),
            _ if self.reroute_rate_limited_prompt => Some(Prompt::FixPosition),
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
            anchors: anchor_pois,
        };
    }

    /// The snapshot of a trip whose route was withdrawn, blocked or ended
    /// since: nothing of that route (no step, strip, remaining distance,
    /// transition or landmark), the traveller where the last fix put them, and
    /// while blocked the staff-assistance prompt.
    fn rebuild_withdrawn_snapshot(&mut self, levels: &Levels, now_ms: i64, raw_xyz: [f32; 3], accuracy_m: f32, level: Option<LevelIdx>, floor_locked: bool) {
        self.state.mode = self.options.mode;
        self.state.confidence = self.confidence;
        self.state.banner = self.build_banner(levels, 0.0, 0, None).0;
        self.state.hud = Hud { remaining_m: 0.0, remaining_s: 0.0, progress: 0.0, floor_changes_left: 0, strip: Vec::new(), strip_at: 0.0 };
        self.state.transition = None;
        self.state.prompt = match self.state.phase {
            TripPhase::Blocked { step_free: true } => Some(Prompt::StepFreeBlocked),
            TripPhase::Blocked { step_free: false } => Some(Prompt::NoRoute),
            _ => None,
        };
        self.state.arrival = None;
        self.state.step_index = 0;
        self.state.step_count = 0;
        self.state.progress_m = 0.0;
        self.state.locale = self.options.locale;
        self.state.voice = self.options.voice;
        let stale = self.last_fix_ms.is_some_and(|t| now_ms.saturating_sub(t) > self.config.fix_poor_age_ms);
        let mut flags = 0u8;
        if stale {
            flags |= nav_view_flag::STALE;
        }
        if floor_locked {
            flags |= nav_view_flag::FLOOR_LOCKED;
        }
        self.nav_view = NavView {
            active: !matches!(self.state.phase, TripPhase::Ended),
            matched_xyz: raw_xyz,
            raw_xyz,
            accuracy_m,
            level,
            tangent_deg: 0.0,
            speed_mps: self.speed_mps,
            progress_m: 0.0,
            to_maneuver_m: 0.0,
            stage: phase_to_stage_u8(&self.state.phase),
            ride_fraction: 0.0,
            exit_axis_deg: None,
            transition_index: u32::MAX,
            transition_asset: NO_ASSET,
            step_index: 0,
            confidence: self.confidence.as_u8(),
            mode: mode_u8(self.options.mode),
            camera_intent: camera_intent::FREE,
            flags,
            anchors: [u32::MAX; 2],
        };
    }

    /// The banner for the current phase, capped to the glanceable width, with
    /// its landmarks; plus metres to the maneuver and the landmarks' POI indices.
    fn build_banner(&self, levels: &Levels, progress_m: f64, step_index: usize, tr_state: Option<&TransitionState>) -> (Banner, f64, [u32; 2]) {
        let (mut banner, to_m) = self.banner_body(levels, progress_m, step_index, tr_state);
        phrases::cap(&mut banner.primary);
        if let Some(lookahead) = banner.lookahead.as_mut() {
            phrases::cap(&mut lookahead.text);
        }
        let (a, b) = self.anchor_steps(step_index);
        let pick = |step: Option<usize>| step.and_then(|i| self.landmark(i));
        let (a, b) = (pick(a), pick(b));
        banner.anchors = [a.map(|l| l.id.clone()), b.map(|l| l.id.clone())];
        // Non-Japanese UIs also show what the primary line names as the
        // station's own signs write it.
        if self.options.locale == Locale::Ja {
            banner.anchor_ja = None;
        }
        (banner, to_m, [a.map_or(u32::MAX, |l| l.poi), b.map_or(u32::MAX, |l| l.poi)])
    }

    /// The steps whose landmarks the banner shows: its own and its lookahead's.
    fn anchor_steps(&self, step_index: usize) -> (Option<usize>, Option<usize>) {
        let last = self.route.steps.len().saturating_sub(1);
        match &self.state.phase {
            TripPhase::Guiding { maneuver, stage } => {
                let idx = self.guiding_step(*maneuver, step_index);
                let ic_warn = self.route.steps.get(idx).is_some_and(|s| s.maneuver == Maneuver::PassTicketGate && s.ic_only)
                    && matches!(stage, ManeuverStage::Prepare | ManeuverStage::Imminent);
                let next = (!ic_warn)
                    .then(|| self.route.steps.get(idx + 1..).and_then(|rest| rest.iter().position(is_decision_step)).map(|off| idx + 1 + off))
                    .flatten();
                (Some(idx), next)
            }
            // A warning names no landmark, so the map pins none.
            TripPhase::Transition { stage: RideStage::WrongStop, .. } => (None, None),
            TripPhase::Transition { stage: RideStage::Orient, .. } if self.orient_wrong_way => (None, None),
            TripPhase::Transition { transition, stage } => {
                let Some(tr) = self.route.transitions.get(*transition as usize) else { return (None, None) };
                let after = tr.step_indices.last().map(|&i| i + 1);
                match stage {
                    RideStage::Alight | RideStage::Orient => (after, after.and_then(|i| self.chained_after(i))),
                    _ => (tr.step_indices.first().copied(), after),
                }
            }
            TripPhase::Arriving | TripPhase::Arrived => (Some(last), None),
            _ => (None, None),
        }
    }

    fn landmark(&self, step: usize) -> Option<&Landmark> {
        self.landmarks.get(step).and_then(Option::as_ref)
    }

    /// The step a guiding banner speaks of: the one the user paged to in
    /// step-through, the upcoming maneuver otherwise.
    fn guiding_step(&self, maneuver: u32, step_index: usize) -> usize {
        let idx = if self.options.mode == NavMode::StepThrough { step_index } else { maneuver as usize };
        idx.min(self.route.steps.len().saturating_sub(1))
    }

    /// The next decision after step `idx`, when it comes close enough behind
    /// it (or changes floor) to show as the lookahead.
    fn chained_after(&self, idx: usize) -> Option<usize> {
        let at_m = step_start_m(self.route.steps.get(idx)?);
        let next = idx + 1 + self.route.steps.get(idx + 1..)?.iter().position(is_decision_step)?;
        let step = &self.route.steps[next];
        let close = step_start_m(step) - at_m <= 15.0 || step.floor_change.is_some();
        (close && step.maneuver != Maneuver::Arrive).then_some(next)
    }

    /// The Japanese physical-signage name of what `step_phrase(idx)` names,
    /// only on non-Japanese locales and only when distinct from the displayed name.
    fn named_ja(&self, idx: usize) -> Option<String> {
        let locale = self.options.locale;
        if locale == Locale::Ja {
            return None;
        }
        let lang = locale.as_lang();
        let step = self.route.steps.get(idx)?;
        match step.maneuver {
            Maneuver::PassTicketGate => {
                if let Some(name) = step.name.as_ref() {
                    return name.secondary_ja(lang).map(str::to_owned);
                }
                self.landmark(idx).and_then(|l| l.anchor_ja(locale)).map(str::to_owned)
            }
            Maneuver::Arrive => {
                if let Some(name) = step.name.as_ref().filter(|n| !is_default_destination(n)) {
                    return name.secondary_ja(lang).map(str::to_owned);
                }
                self.landmark(idx).and_then(|l| l.anchor_ja(locale)).map(str::to_owned)
            }
            Maneuver::Continue => self.landmark(idx).and_then(|l| l.anchor_ja(locale)).map(str::to_owned),
            m if act_for(m).is_some() => self.landmark(idx).and_then(|l| l.anchor_ja(locale)).map(str::to_owned),
            _ => None,
        }
    }

    #[inline(never)]
    fn banner_body(&self, levels: &Levels, progress_m: f64, step_index: usize, tr_state: Option<&TransitionState>) -> (Banner, f64) {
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

        let simple = |glyph, primary, tone| Banner {
            glyph,
            chained: None,
            countdown_m: None,
            approximate: false,
            primary,
            lookahead: None,
            tone,
            anchors: [None, None],
            anchor_ja: None,
        };

        match &self.state.phase {
            TripPhase::Transition { stage: RideStage::WrongStop, .. } => {
                let text = if let Some(ts) = tr_state {
                    let obs = ts.observed_stop.as_ref().map_or("?", |l| l.short_name.as_str());
                    self.phrase2(Phrase::WrongStop, obs, &ts.to.short_name)
                } else {
                    self.phrase0(Phrase::StayOnElevator)
                };
                (simple(Glyph::Warning, text, Tone::Attention), 0.0)
            }
            TripPhase::Transition { stage: RideStage::Orient, .. } if self.orient_wrong_way => {
                (simple(Glyph::UTurn, self.phrase0(Phrase::WrongWayBanner), Tone::Attention), 0.0)
            }
            TripPhase::Transition { transition, stage } => {
                let Some(tr) = self.route.transitions.get(*transition as usize) else {
                    return (simple(Glyph::Continue, self.step_phrase(step_index), Tone::Route), 0.0);
                };
                let to_m = (tr.start_m - progress_m).max(0.0);
                let exit_step = self.exit_step(tr).filter(|_| matches!(stage, RideStage::Alight | RideStage::Orient));
                // Off the connector the arrow matches the ribbon's first bend.
                let glyph = exit_step.map_or_else(|| connector_glyph(tr.kind, tr.direction), step_glyph);
                let (countdown_m, approximate) = if matches!(stage, RideStage::Approach) { format_countdown(to_m) } else { (None, false) };
                let to_name = tr.to_short_name(levels);
                let ti = *transition as usize;
                let primary = match stage {
                    RideStage::Approach => self.transition_approach_text(ti, tr),
                    RideStage::Board if tr.kind == ConnectorKind::Elevator => self.phrase1(Phrase::BoardElevator, to_name),
                    RideStage::Board | RideStage::Riding => self.transition_riding_text(tr, to_name),
                    RideStage::Waiting => self.phrase1(Phrase::WaitingElevator, to_name),
                    RideStage::Alight => self.alight_text(tr),
                    RideStage::Orient => self.orient_text(tr),
                    RideStage::WrongStop => unreachable!(),
                };
                let lookahead = self.transition_lookahead(tr, *stage);
                // Only the orient line names a landmark (or nothing at all).
                let anchor_ja = match (stage, exit_step) {
                    (RideStage::Orient, Some(step)) if act_for(step.maneuver).is_some() => tr.step_indices.last().and_then(|&i| self.named_ja(i + 1)),
                    _ => None,
                };
                (Banner { glyph, chained: None, countdown_m, approximate, primary, lookahead, tone: Tone::Route, anchors: [None, None], anchor_ja }, to_m)
            }
            TripPhase::OffRoute { offer } => {
                let primary = match offer {
                    Some(o) if o.delta_s >= 60.0 => {
                        let mut buf = [0u8; 10];
                        let mins = fmt_u32((o.delta_s / 60.0).round().max(1.0) as u32, &mut buf);
                        self.phrase1(Phrase::OffRouteMinBanner, mins)
                    }
                    _ => self.phrase0(Phrase::OffRouteBanner),
                };
                (simple(Glyph::Warning, primary, Tone::Attention), 0.0)
            }
            TripPhase::WrongFloor { observed, expected } => {
                (simple(Glyph::Warning, self.phrase2(Phrase::WrongFloor, &observed.short_name, &expected.short_name), Tone::Attention), 0.0)
            }
            TripPhase::Arrived => {
                let last = self.route.steps.len().saturating_sub(1);
                (Banner { anchor_ja: self.named_ja(last), ..simple(Glyph::Arrive, self.arrived_text(), Tone::Success) }, 0.0)
            }
            TripPhase::Arriving => {
                let total_m = self.route.cumulative_m.last().copied().unwrap_or(0.0);
                let rem = (total_m - progress_m).max(0.0);
                let (countdown_m, approximate) = format_countdown(rem);
                let last = self.route.steps.len().saturating_sub(1);
                let primary = self.step_phrase(last);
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
                        anchor_ja: self.named_ja(last),
                    },
                    rem,
                )
            }
            TripPhase::Paused { .. } => (simple(Glyph::Continue, self.phrase0(Phrase::Paused), Tone::Route), 0.0),
            TripPhase::Blocked { step_free: true } => (simple(Glyph::Warning, self.phrase0(Phrase::StepFreeBlocked), Tone::Attention), 0.0),
            TripPhase::Blocked { step_free: false } => (simple(Glyph::Warning, self.phrase0(Phrase::NoRoute), Tone::Attention), 0.0),
            TripPhase::Ended => (simple(Glyph::Arrive, self.phrase0(Phrase::Ended), Tone::Route), 0.0),
            TripPhase::Guiding { maneuver, stage } => {
                let idx = self.guiding_step(*maneuver, step_index);
                let step = &self.route.steps[idx];
                let at_m = step_start_m(step);
                let to_m = (at_m - progress_m).max(0.0);
                let (countdown_m, approximate) = format_countdown(to_m);
                let glyph = step_glyph(step);
                let next_idx = self.route.steps[idx + 1..].iter().position(is_decision_step).map(|off| idx + 1 + off);
                let chained = next_idx.and_then(|ni| {
                    let next_step = &self.route.steps[ni];
                    let leg = step_start_m(next_step) - at_m;
                    (leg > 0.0 && leg < self.config.chained_leg_m && next_step.maneuver != Maneuver::Arrive).then(|| step_glyph(next_step))
                });
                let lookahead =
                    if step.maneuver == Maneuver::PassTicketGate && step.ic_only && matches!(stage, ManeuverStage::Prepare | ManeuverStage::Imminent) {
                        Some(Lookahead { glyph: Glyph::Warning, text: self.phrase0(Phrase::IcOnlyGate) })
                    } else {
                        next_idx.and_then(|ni| {
                            let next_step = &self.route.steps[ni];
                            let leg = step_start_m(next_step) - at_m;
                            let show = leg <= 15.0 || next_step.floor_change.is_some();
                            // A maneuver close behind this one reads as a quick "then".
                            let text = match act_for(next_step.maneuver) {
                                Some(act) if chained.is_some() => self.phrase2(Phrase::ThenAct, "", act_word(act, self.options.locale)),
                                _ => self.step_phrase(ni),
                            };
                            show.then_some(Lookahead { glyph: step_glyph(next_step), text })
                        })
                    };
                let primary = self.step_phrase(idx);
                let anchor_ja = self.named_ja(idx);
                (Banner { glyph, chained, countdown_m, approximate, primary, lookahead, tone: Tone::Route, anchors: [None, None], anchor_ja }, to_m)
            }
        }
    }

    // ---- Landmark-first phrases (wording lives in `phrases`) -------------------

    /// The banner line for step `idx`: landmark first, metres never.
    fn step_phrase(&self, idx: usize) -> BannerText {
        self.render_step(idx, false)
    }

    /// Spoken TTS line for step `idx`: uses `ja-Hira` readings on Japanese when
    /// available and omits banner ellipsis truncation.
    fn step_spoken(&self, idx: usize) -> BannerText {
        self.render_step(idx, true)
    }

    fn render_step(&self, idx: usize, spoken: bool) -> BannerText {
        let locale = self.options.locale;
        let Some(step) = self.route.steps.get(idx) else {
            return BannerText::new("", locale);
        };
        if let Some(act) = act_for(step.maneuver) {
            return match self.landmark(idx) {
                Some(lm) => self.landmark_phrase(lm, act, spoken),
                None => self.phrase0(turn_phrase(act)),
            };
        }
        fn compact_text(c: &CompactL10n, locale: Locale, spoken: bool) -> &str {
            if spoken && locale == Locale::Ja {
                c.reading().unwrap_or_else(|| c.ja())
            } else {
                c.get(locale.as_lang())
            }
        }
        let format_named = |phrase: Phrase, text: &str| -> BannerText {
            if spoken {
                phrases::render(phrase, locale, text, "")
            } else {
                phrases::render_fit(phrase, locale, text, None, "")
            }
        };
        match step.maneuver {
            Maneuver::Start => self.phrase0(Phrase::Start),
            Maneuver::Continue => {
                if let Some(lm) = self.landmark(idx) {
                    if spoken {
                        phrases::render(Phrase::ContinuePast, locale, lm.spoken_name(locale), "")
                    } else {
                        phrases::render_fit(Phrase::ContinuePast, locale, lm.display_name(locale), lm.code.as_deref(), "")
                    }
                } else {
                    self.phrase0(Phrase::Straight)
                }
            }
            Maneuver::PassTicketGate => {
                let (named_phrase, default_phrase) = match step.gate_direction {
                    Some(GateDirection::Enter) => (Phrase::GateEnter, Phrase::GateEnterDefault),
                    Some(GateDirection::Exit) => (Phrase::GateExit, Phrase::GateExitDefault),
                    Some(GateDirection::Transfer) => (Phrase::GateTransfer, Phrase::GateTransferDefault),
                    None => (Phrase::Gate, Phrase::GateDefault),
                };
                if let Some(name) = step.name.as_ref() {
                    format_named(named_phrase, compact_text(name, locale, spoken))
                } else if let Some(lm) = self.landmark(idx) {
                    let text = if spoken { lm.spoken_name(locale) } else { lm.display_name(locale) };
                    format_named(named_phrase, text)
                } else {
                    self.phrase0(default_phrase)
                }
            }
            Maneuver::Arrive => {
                if let Some(name) = step.name.as_ref().filter(|n| !is_default_destination(n)) {
                    format_named(Phrase::Arrive, compact_text(name, locale, spoken))
                } else if let Some(lm) = self.landmark(idx) {
                    let text = if spoken { lm.spoken_name(locale) } else { lm.display_name(locale) };
                    format_named(Phrase::Arrive, text)
                } else {
                    self.phrase0(Phrase::ArrivedFallback)
                }
            }
            Maneuver::TakeMovingWalkway => self.phrase0(Phrase::MovingWalkway),
            Maneuver::TakeRamp => match self.route.transitions.iter().position(|t| t.step_indices.first() == Some(&idx)) {
                Some(ti) => self.transition_approach_text(ti, &self.route.transitions[ti]),
                None => self.phrase0(Phrase::Ramp),
            },
            _ => match self.route.transitions.iter().position(|t| t.step_indices.first() == Some(&idx)) {
                Some(ti) => self.transition_approach_text(ti, &self.route.transitions[ti]),
                None => BannerText::new(step.instruction.get(locale), locale),
            },
        }
    }

    fn landmark_phrase(&self, lm: &Landmark, act: Act, spoken: bool) -> BannerText {
        let locale = self.options.locale;
        let phrase = match lm.relation {
            Relation::At => Phrase::ActAt,
            Relation::After => Phrase::ActAfter,
            Relation::Before => Phrase::ActBefore,
        };
        if spoken {
            phrases::render(phrase, locale, lm.spoken_name(locale), act_word(act, locale))
        } else {
            phrases::render_fit(phrase, locale, lm.display_name(locale), lm.code.as_deref(), act_word(act, locale))
        }
    }

    /// The short name of the floor a transition ends on.
    fn transition_to_name<'a>(&'a self, tr: &RouteTransition) -> &'a str {
        let last = tr.step_indices.last().and_then(|&i| self.route.steps.get(i));
        last.and_then(|s| s.floor_change.as_ref()).map_or("", |c| c.to_short_name.as_str())
    }

    fn transition_approach_text(&self, ti: usize, tr: &RouteTransition) -> BannerText {
        let to_name = self.transition_to_name(tr);
        if let Some(side) = self.banks.get(ti).copied().flatten().and_then(bank_side) {
            let phrase = if tr.direction == VerticalDirection::Up { Phrase::BankEscalatorUp } else { Phrase::BankEscalatorDown };
            return self.phrase2(phrase, side_word(side, self.options.locale), to_name);
        }
        if tr.kind == ConnectorKind::Escalator && tr.direction == VerticalDirection::Up && tr.flight_count > 1 {
            let mut buf = [0u8; 10];
            let cnt = fmt_u32(u32::from(tr.flight_count), &mut buf);
            return self.phrase2(Phrase::ApproachEscalatorMultiUp, to_name, cnt);
        }
        let phrase = match (tr.kind, tr.direction) {
            (ConnectorKind::Elevator, _) => Phrase::ApproachElevator,
            (ConnectorKind::Escalator, VerticalDirection::Up) => Phrase::ApproachEscalatorUp,
            (ConnectorKind::Escalator, VerticalDirection::Down) => Phrase::ApproachEscalatorDown,
            (ConnectorKind::Stairs, VerticalDirection::Up) => Phrase::ApproachStairsUp,
            (ConnectorKind::Stairs, VerticalDirection::Down) => Phrase::ApproachStairsDown,
            (_, VerticalDirection::Up) => Phrase::ApproachGenericUp,
            (_, VerticalDirection::Down) => Phrase::ApproachGenericDown,
        };
        self.phrase1(phrase, to_name)
    }

    fn transition_riding_text(&self, tr: &RouteTransition, to_name: &str) -> BannerText {
        let phrase = if tr.kind == ConnectorKind::Elevator { Phrase::RidingElevator } else { Phrase::RidingGeneric };
        self.phrase1(phrase, to_name)
    }

    fn transition_lookahead(&self, tr: &RouteTransition, stage: RideStage) -> Option<Lookahead> {
        let after = tr.step_indices.last().map(|&i| i + 1)?;
        if matches!(stage, RideStage::Alight | RideStage::Orient) {
            // The primary line already says the first move off; show the one after it.
            let next = self.chained_after(after)?;
            return Some(Lookahead { glyph: step_glyph(&self.route.steps[next]), text: self.step_phrase(next) });
        }
        if tr.kind == ConnectorKind::Elevator && tr.door_hint.and_then(|h| h.exit) == Some(DoorSide::Rear) {
            return Some(Lookahead { glyph: Glyph::Continue, text: self.phrase0(Phrase::DoorsBehind) });
        }
        if tr.kind == ConnectorKind::Escalator && matches!(stage, RideStage::Board | RideStage::Riding) {
            if let Some(side) = self.stand_side {
                let phrase = if side == EscalatorStandSide::Left { Phrase::StandLeft } else { Phrase::StandRight };
                return Some(Lookahead { glyph: Glyph::Continue, text: self.phrase0(phrase) });
            }
        }
        let next_step = self.route.steps.get(after)?;
        if next_step.maneuver == Maneuver::Arrive {
            return None;
        }
        Some(Lookahead { glyph: step_glyph(next_step), text: self.step_phrase(after) })
    }

    /// The step after transition `tr`, when it says which way to walk off.
    fn exit_step(&self, tr: &RouteTransition) -> Option<&Step> {
        let after = tr.step_indices.last().map(|&i| i + 1)?;
        self.route.steps.get(after).filter(|s| s.turn_deg.is_some())
    }

    /// "2F · turn left": the floor and the first move, read off the exit axis.
    fn alight_text(&self, tr: &RouteTransition) -> BannerText {
        let phrase = match self.exit_step(tr).map(|s| act_for(s.maneuver)) {
            Some(Some(Act::Left | Act::BearLeft)) => Phrase::AlightLeft,
            Some(Some(Act::Right | Act::BearRight)) => Phrase::AlightRight,
            Some(Some(_)) => Phrase::AlightTurnAround,
            Some(None) => Phrase::AlightStraight,
            None => Phrase::AlightPlain,
        };
        self.phrase1(phrase, self.transition_to_name(tr))
    }

    /// The first move off the connector, with its landmark when there is one.
    fn orient_text(&self, tr: &RouteTransition) -> BannerText {
        let Some(step) = self.exit_step(tr) else { return self.alight_text(tr) };
        let after = tr.step_indices.last().map_or(0, |&i| i + 1);
        match (act_for(step.maneuver), self.landmark(after)) {
            (Some(act), Some(lm)) => self.landmark_phrase(lm, act, false),
            (act, _) => self.phrase2(Phrase::ExitAct, "", act_word(act.unwrap_or(Act::Straight), self.options.locale)),
        }
    }

    fn arrived_text(&self) -> BannerText {
        match self.route.steps.len() {
            0 => self.phrase0(Phrase::ArrivedFallback),
            n => self.step_phrase(n - 1),
        }
    }

    fn arrived_spoken(&self) -> BannerText {
        match self.route.steps.len() {
            0 => self.phrase0(Phrase::ArrivedFallback),
            n => self.step_spoken(n - 1),
        }
    }
}

fn is_default_destination(name: &CompactL10n) -> bool {
    name.ja() == "目的地" && name.en() == "your destination"
}

// ---- Pure geometry & metadata helpers ----------------------------------------

#[inline(never)]
fn destination_guard_metadata(graph: &Graph, route: &GuidedRoute) -> (Vec<u32>, u32, Option<u32>, ZoneIdx) {
    let dest_node_id = graph.node_id(route.destination);
    let dest_zone = route.hop_edges.iter().rev().map(|&e| graph.edge(e)).find(|e| !e.fare_gate).map_or_else(|| graph.node_zone(route.destination), |e| e.zone);
    let mut edge_ids = Vec::new();
    let mut from_node_id = None;
    if let Some(&last_edge_idx) = route.hop_edges.last() {
        let last_edge = graph.edge(last_edge_idx);
        edge_ids.push(last_edge.id);
        let other = if last_edge.to == route.destination { last_edge.from } else { last_edge.to };
        if !last_edge.fare_gate && graph.node_zone(other) == dest_zone {
            from_node_id = Some(graph.node_id(other));
        }
        if last_edge.geom_len_m < 1.0 && route.hop_edges.len() >= 2 {
            let prev_edge = graph.edge(route.hop_edges[route.hop_edges.len() - 2]);
            if !prev_edge.fare_gate
                && prev_edge.zone == dest_zone
                && (graph.node_level(prev_edge.from) == graph.node_level(route.destination)
                    || graph.node_level(prev_edge.to) == graph.node_level(route.destination))
            {
                edge_ids.push(prev_edge.id);
            }
        }
    }
    (edge_ids, dest_node_id, from_node_id, dest_zone)
}

fn remaining_gates(route: &GuidedRoute, progress_m: f64) -> Vec<Option<String>> {
    route.steps.iter().filter(|s| s.maneuver == Maneuver::PassTicketGate && s.cumulative_m > progress_m + 1e-6).map(|s| s.asset_id.clone()).collect()
}

fn act_for(maneuver: Maneuver) -> Option<Act> {
    match maneuver {
        Maneuver::TurnLeft => Some(Act::Left),
        Maneuver::TurnRight => Some(Act::Right),
        Maneuver::SlightLeft => Some(Act::BearLeft),
        Maneuver::SlightRight => Some(Act::BearRight),
        Maneuver::UTurn => Some(Act::UTurn),
        _ => None,
    }
}

fn turn_phrase(act: Act) -> Phrase {
    match act {
        Act::Left => Phrase::TurnLeft,
        Act::Right => Phrase::TurnRight,
        Act::BearLeft => Phrase::SlightLeft,
        Act::BearRight => Phrase::SlightRight,
        Act::UTurn => Phrase::UTurn,
        Act::Straight => Phrase::Straight,
    }
}

/// Which escalator to name, for a bank of two or three.
fn bank_side(bank: EscalatorBank) -> Option<Side> {
    match (bank.count, bank.index) {
        (2 | 3, 0) => Some(Side::Left),
        (3, 1) => Some(Side::Center),
        (2, 1) | (3, 2) => Some(Side::Right),
        _ => None,
    }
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
    for (idx, tr) in route.transitions.iter().enumerate() {
        if let Some(seg) = out.get_mut(idx) {
            seg.connector = Some(tr.kind);
        }
    }
    out
}

fn directional_haptic(maneuver: Maneuver, fallback: Haptic) -> Haptic {
    match maneuver {
        Maneuver::TurnLeft | Maneuver::SlightLeft => Haptic::TurnLeft,
        Maneuver::TurnRight | Maneuver::SlightRight => Haptic::TurnRight,
        _ => fallback,
    }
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
        _ => Glyph::Continue,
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
        TripPhase::Blocked { .. } => nav_stage::BLOCKED,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use knz_core::guidance::Labels;
    use knz_core::package::OpenOptions;
    use knz_core::routing::{RouteOutcome, RouteRequest};
    use knz_core::session::NavSession;
    use knz_core::testkit::{demo_station, rfc3339, DemoOptions, GraphAuthor, LEVEL_1F, LEVEL_2F, NOW_MS};
    use serde_json::json;

    use super::*;

    /// A lift with a named car on 1F and lockers at the 2F doors, where the
    /// corridor turns left.
    fn lift_trip() -> (Arc<LoadedPackage>, Trip) {
        let mut g = GraphAuthor::new();
        g.node(1, 0.0, -20.0, LEVEL_1F, "walk");
        g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
        g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
        g.node(4, -20.0, 0.0, LEVEL_2F, "walk");
        g.edge(1, 2, json!({}));
        g.edge(2, 3, json!({ "connector": "elevator", "asset_id": "ev-x", "width_m": 0.9, "end_bearing_deg": 0.0 }));
        g.edge(3, 4, json!({}));
        let pois = vec![
            g.poi("poi-car", json!({ "ja": "東エレベーター", "en": "East Elevator" }), "elevator", LEVEL_1F, (0.5, 0.5), 2),
            g.poi("poi-lockers", json!({ "ja": "ロッカー", "en": "Lockers" }), "locker", LEVEL_2F, (1.0, 2.0), 3),
        ];
        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.graph = g.graph("1.1");
        fixture.pois = json!({ "pois": pois });
        fixture.manifest.as_object_mut().unwrap().remove("portals");
        let pkg = Arc::new(LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).unwrap());
        let mut session = NavSession::new(pkg.clone());
        let overlay =
            json!({ "station_id": "demo-central", "generated_at": rfc3339(NOW_MS - 60_000), "valid_until": rfc3339(NOW_MS + 900_000), "outages": [] });
        session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap();
        let graph = pkg.graph();
        let request = RouteRequest::new(graph.node_index(1).unwrap(), graph.node_index(4).unwrap(), Profile::StepFree);
        let RouteOutcome::Route(route) = session.route(&request, NOW_MS).unwrap() else { panic!("no route") };
        let guided = session.guide(&route, &Labels::default());
        let trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, profile: Profile::StepFree, ..TripOptions::default() }, 0);
        (pkg, trip)
    }

    fn banner_in(trip: &mut Trip, pkg: &LoadedPackage, stage: RideStage, wrong_way: bool) -> (Banner, [u32; 2]) {
        trip.state.phase = TripPhase::Transition { transition: 0, stage };
        trip.orient_wrong_way = wrong_way;
        let (banner, _, pois) = trip.build_banner(pkg.levels(), 0.0, 0, None);
        (banner, pois)
    }

    #[test]
    fn anchor_ja_only_rides_along_with_a_named_landmark() {
        let (pkg, mut trip) = lift_trip();
        let lockers = pkg.pois().index_of("poi-lockers").unwrap();

        let (orient, pois) = banner_in(&mut trip, &pkg, RideStage::Orient, false);
        assert_eq!(orient.primary.text, "Turn left at Lockers");
        assert_eq!(orient.anchor_ja.as_deref(), Some("ロッカー"));
        assert_eq!(pois[0], lockers);

        // Warnings name nothing, so they pin nothing.
        for (stage, wrong_way) in [(RideStage::WrongStop, false), (RideStage::Orient, true)] {
            let (banner, pois) = banner_in(&mut trip, &pkg, stage, wrong_way);
            assert_eq!(banner.tone, Tone::Attention, "{stage:?}");
            assert_eq!((banner.anchor_ja, banner.anchors), (None, [None, None]), "{stage:?}");
            assert_eq!(pois, [u32::MAX; 2], "{stage:?}");
        }

        // Status lines keep the map pin but name no landmark.
        for stage in [RideStage::Approach, RideStage::Board, RideStage::Waiting, RideStage::Riding, RideStage::Alight] {
            let (banner, _) = banner_in(&mut trip, &pkg, stage, false);
            assert_eq!(banner.anchor_ja, None, "{stage:?}: {}", banner.primary.text);
        }
        let (approach, _) = banner_in(&mut trip, &pkg, RideStage::Approach, false);
        assert_eq!(approach.anchors[0].as_deref(), Some("poi-car"), "the map still pins the lift");
    }
}
