//! Comprehensive tests for `knz_nav::Trip`, `GuidedRoute.transitions`,
//! step-summed ETA, hysteresis, elevator `Waiting`/`WrongStop`, destination-edge
//! arrival guard, `Orient` wrong-way detection & escalation, demo pacing, and
//! cue invariants. All inputs are synthetic.

use std::sync::Arc;
use std::time::Instant;

use knz_core::guidance::tracker::{Observation, RouteTracker, TrackerConfig};
use knz_core::guidance::{GuidedRoute, Labels, VerticalDirection};
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::Locale;
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::graph::{ConnectorKind, DoorSide};
use knz_core::routing::{Profile, Route, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::{demo_station, random_station, rfc3339, DemoOptions, Fixture, GraphAuthor, Rng, LEVEL_1F, LEVEL_2F, LEVEL_B1, NOW_MS};
use knz_nav::{
    camera_intent, BannerText, Confidence, Cue, CueKind, EstimateTier, Glyph, Haptic, MotionState, NavError, NavMode, PositionEstimateView, Prompt,
    RerouteDecision, RideStage, Tone, Trip, TripCommand, TripConfig, TripOptions, TripPhase, VoiceLevel, VoiceMode,
};
use serde_json::json;

fn open(fixture: &Fixture) -> Arc<LoadedPackage> {
    Arc::new(LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).expect("fixture opens"))
}

fn demo() -> Arc<LoadedPackage> {
    open(&demo_station(&DemoOptions::v1_1()))
}

fn fresh_session(pkg: &Arc<LoadedPackage>) -> NavSession {
    let mut session = NavSession::new(pkg.clone());
    let overlay = serde_json::to_vec(&json!({
        "station_id": "demo-central",
        "generated_at": rfc3339(NOW_MS - 60_000),
        "valid_until": rfc3339(NOW_MS + 900_000),
        "outages": [],
    }))
    .unwrap();
    session.apply_overlay_json(&overlay).unwrap();
    session
}

fn expect_route(outcome: RouteOutcome) -> Route {
    match outcome {
        RouteOutcome::Route(r) => r,
        other => panic!("expected Route, got {other:?}"),
    }
}

fn guide(pkg: &Arc<LoadedPackage>, from: u32, to: u32, profile: Profile) -> GuidedRoute {
    let mut session = fresh_session(pkg);
    let from_idx = pkg.graph().node_index(from).unwrap();
    let to_idx = pkg.graph().node_index(to).unwrap();
    let route = expect_route(session.route(&RouteRequest::new(from_idx, to_idx, profile), NOW_MS).unwrap());
    session.guide(&route, &Labels::default())
}

fn make_fix(seq: u64, timestamp_ms: i64, xyz: [f32; 3], level: LevelIdx, accuracy_m: f32, node_id: u32, edge_id: Option<u32>) -> PositionEstimateView {
    PositionEstimateView {
        seq,
        timestamp_ms,
        tier: EstimateTier::Sensor,
        xyz,
        level: Some(level),
        floor_locked: true,
        floor_confidence: 0.95,
        accuracy_m,
        heading_deg: None,
        heading_confidence: 0.0,
        speed_mps: Some(1.25),
        motion: MotionState::Walking,
        // The demo station has no node 0: these tests pass 0 for "no node".
        node_id: (node_id != 0).then_some(node_id),
        edge_id,
        baro_altitude_m: Some(xyz[2]),
        baro_quarantined: false,
        baro_transition_confirmed: false,
        radio_accepted: true,
        flags: 0,
        ..PositionEstimateView::default()
    }
}

#[test]
fn step_summed_eta_does_not_smear_elevator_wait_across_walking_metres() {
    let pkg = demo();
    let levels = pkg.levels();
    let f1 = levels.index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let total_s = guided.summary.duration_s;
    let total_m = guided.summary.distance_m;
    let mut tracker = RouteTracker::new(TrackerConfig::default());

    let p = tracker.update(&guided, levels, Observation { x: 20.0, y: 0.0, level: Some(f1), accuracy_m: Some(1.5) });
    assert_eq!(p.step_index, 1);
    let expected_s = total_s - 16.0;
    let linear_buggy_s = total_s * (total_m - 20.0) / total_m;
    assert!(
        (p.remaining_s - expected_s).abs() < 0.2,
        "step-summed ETA should be ~{expected_s:.2}s, got {:.2}s (buggy linear would be {linear_buggy_s:.2}s)",
        p.remaining_s
    );
    assert!((p.remaining_s - linear_buggy_s).abs() > 3.0, "elevator wait must not be smeared linearly across walking metres");
}

#[test]
fn transition_state_carries_hop_edge_keys_when_edges_also_name_an_asset() {
    // An authored 3d/connector_views.json view can join a route only through `edge_keys`
    // when its `asset_id` differs from the graph edge's. The shell needs those keys while riding.
    let mut g = GraphAuthor::new();
    for (id, x, y, lvl, kind) in [
        (1, 0.0, 0.0, LEVEL_B1, "walk"),
        (2, 15.0, 0.0, LEVEL_B1, "landing"),
        (3, 15.0, 0.0, LEVEL_1F, "landing"),
        (4, 15.0, 0.0, LEVEL_2F, "landing"),
        (5, 35.0, 0.0, LEVEL_2F, "walk"),
    ] {
        g.node(id, x, y, lvl, kind);
    }
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-graph-shaft", "key": "ek-shaft-1" }));
    g.edge(3, 4, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-graph-shaft", "key": "ek-shaft-2" }));
    g.edge(4, 5, json!({}));
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let b1 = pkg.levels().index_of(LEVEL_B1.0).unwrap();

    let guided = guide(&pkg, 1, 5, Profile::StepFree);
    assert_eq!(guided.transitions.len(), 1);
    assert_eq!(guided.transitions[0].asset_ids, ["ev-graph-shaft"]);
    assert_eq!(guided.transitions[0].edge_keys, ["ek-shaft-1", "ek-shaft-2"]);

    let mut trip = Trip::start(&pkg, guided, TripOptions { profile: Profile::StepFree, ..TripOptions::default() }, 0);
    let mut ride = make_fix(1, 1_000, [15.0, 0.0, -5.0], b1, 1.5, 2, None);
    ride.motion = MotionState::Riding;
    let state = trip.on_estimate(&pkg, &ride).clone();
    assert!(matches!(state.phase, TripPhase::Transition { .. }), "phase={:?}", state.phase);
    let tr = state.transition.as_ref().expect("transition state while riding");
    assert_eq!(tr.asset_id.as_deref(), Some("ev-graph-shaft"));
    assert_eq!(tr.edge_keys, ["ek-shaft-1", "ek-shaft-2"]);
    let wire = serde_json::to_value(&state).unwrap();
    assert_eq!(wire["transition"]["edge_keys"], json!(["ek-shaft-1", "ek-shaft-2"]));
}

#[test]
fn guided_route_transitions_union_chained_escalators_preserve_door_hint_and_keep_distinct_elevators_separate() {
    // 1. Chained escalators: B1F -> 1F (esc-a) immediately followed by 1F -> 2F (esc-b).
    let mut g = GraphAuthor::new();
    for (id, x, y, lvl, kind) in [
        (1, 0.0, 0.0, LEVEL_B1, "walk"),
        (2, 20.0, 0.0, LEVEL_B1, "landing"),
        (3, 30.0, 0.0, LEVEL_1F, "landing"),
        (4, 40.0, 0.0, LEVEL_2F, "landing"),
        (5, 60.0, 0.0, LEVEL_2F, "walk"),
    ] {
        g.node(id, x, y, lvl, kind);
    }
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-a" }));
    g.edge(3, 4, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-b" }));
    g.edge(4, 5, json!({}));
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);

    let guided = guide(&pkg, 1, 5, Profile::Fastest);
    assert_eq!(guided.transitions.len(), 1, "two consecutive escalators union into one transition");
    let tr = &guided.transitions[0];
    assert_eq!(tr.kind, ConnectorKind::Escalator);
    assert_eq!(tr.direction, VerticalDirection::Up);
    assert_eq!(tr.flight_count, 2);
    assert_eq!(tr.step_indices.len(), 2);
    assert_eq!(tr.edge_ids.len(), 2);
    assert_eq!(tr.asset_ids, ["esc-a", "esc-b"]);
    assert_eq!((tr.from_short_name(pkg.levels()), tr.to_short_name(pkg.levels())), ("B1F", "2F"));
    assert_eq!(tr.stop_names(pkg.levels()), ["B1F", "1F", "2F"]);
    assert!(tr.start_m > 19.0 && tr.end_m > tr.start_m + 15.0);
    assert!((tr.exit_bearing_deg.unwrap() - 90.0).abs() < 1.0, "exit_bearing={:?}", tr.exit_bearing_deg);

    // 2. Two distinct consecutive elevators (ev-a then ev-b) MUST NOT union so both keep boarding_s / Waiting!
    let mut g2 = GraphAuthor::new();
    for (id, x, y, lvl, kind) in [
        (1, 0.0, 0.0, LEVEL_B1, "walk"),
        (2, 15.0, 0.0, LEVEL_B1, "landing"),
        (3, 15.0, 0.0, LEVEL_1F, "landing"),
        (4, 15.0, 0.0, LEVEL_2F, "landing"),
        (5, 35.0, 0.0, LEVEL_2F, "walk"),
    ] {
        g2.node(id, x, y, lvl, kind);
    }
    g2.edge(1, 2, json!({}));
    g2.edge(2, 3, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-a" }));
    g2.edge(3, 4, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-b" }));
    g2.edge(4, 5, json!({}));
    let mut fixture2 = demo_station(&DemoOptions::v1_1());
    fixture2.graph = g2.graph("1.1");
    fixture2.pois = json!({ "pois": [] });
    fixture2.manifest.as_object_mut().unwrap().remove("portals");
    let pkg2 = open(&fixture2);

    let ev2_guided = guide(&pkg2, 1, 5, Profile::StepFree);
    assert_eq!(ev2_guided.transitions.len(), 2, "two distinct elevators must stay separate transitions");
    assert_eq!(ev2_guided.transitions[0].asset_ids, ["ev-a"]);
    assert_eq!(ev2_guided.transitions[1].asset_ids, ["ev-b"]);
    assert!(ev2_guided.transitions[0].boarding_s >= 29.0 && ev2_guided.transitions[1].boarding_s >= 29.0);

    // 3. Elevator with door_hint preserved and exit_bearing derived from approach + door_hint.exit.
    let demo_pkg = demo();
    let ev_guided = guide(&demo_pkg, 100, 241, Profile::StepFree);
    assert_eq!(ev_guided.transitions.len(), 1);
    let ev_tr = &ev_guided.transitions[0];
    assert_eq!(ev_tr.kind, ConnectorKind::Elevator);
    assert_eq!(ev_tr.asset_ids, ["ev-a"]);
    let hint = ev_tr.door_hint.expect("elevator door_hint preserved");
    assert_eq!(hint.entry, Some(DoorSide::Front));
    assert_eq!(hint.exit, Some(DoorSide::Rear));
    assert!(ev_tr.exit_bearing_deg.unwrap().abs() < 1.0 || (ev_tr.exit_bearing_deg.unwrap() - 360.0).abs() < 1.0);
    assert_eq!(ev_tr.stop_names(demo_pkg.levels()), ["1F", "2F"]);
    assert!((ev_tr.boarding_s - 30.0).abs() < 1e-3);
}

#[test]
fn clean_walk_emits_exact_maneuver_cues_compact_json_and_arrives_once() {
    let pkg = demo();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let opts =
        TripOptions { mode: NavMode::Demo, locale: Locale::En, voice: VoiceMode::Full, profile: Profile::StepFree, prefer_indoor: false, demo_speed: 1.0 };
    let mut trip = Trip::start(&pkg, guided.clone(), opts, 0);

    let initial_json = serde_json::to_string(trip.state()).unwrap();
    assert!(initial_json.len() <= 2048, "NavState JSON is {} bytes (> 2048)", initial_json.len());
    assert!(!initial_json.contains("\"points\""), "NavState must not contain full polyline");

    let mut all_cues: Vec<Cue> = Vec::new();
    let mut saw_waiting = false;
    let mut saw_riding = false;
    let mut saw_orient = false;
    let mut saw_arriving = false;
    let mut max_json_bytes = initial_json.len();

    for step_tick in 1..=320 {
        let now_ms = step_tick * 500;
        let state = trip.tick(&pkg, now_ms);
        let bytes = serde_json::to_string(state).unwrap().len();
        max_json_bytes = max_json_bytes.max(bytes);
        all_cues.extend(state.cues.iter().cloned());
        assert!(!matches!(state.phase, TripPhase::OffRoute { .. }), "clean walk must never go OffRoute");
        match state.phase {
            TripPhase::Transition { stage: RideStage::Waiting, .. } => saw_waiting = true,
            TripPhase::Transition { stage: RideStage::Riding, .. } => saw_riding = true,
            TripPhase::Transition { stage: RideStage::Orient, .. } => saw_orient = true,
            TripPhase::Arriving => saw_arriving = true,
            TripPhase::Arrived => break,
            _ => {}
        }
    }

    assert!(matches!(trip.state().phase, TripPhase::Arrived), "demo walk must arrive: {:?}", trip.state().phase);
    assert!(saw_waiting, "demo walk must honestly rehearse elevator Waiting using boarding_s");
    assert!(saw_riding, "demo walk must pass through Riding");
    assert!(saw_orient, "demo walk must pass through Orient");
    assert!(saw_arriving, "demo walk must pass through Arriving");
    assert!(max_json_bytes <= 2048, "peak NavState JSON {max_json_bytes} bytes exceeds 2 KB");

    for w in all_cues.windows(2) {
        assert!(w[1].cue_seq > w[0].cue_seq, "cue_seq must strictly increase");
    }
    let arrived_count = all_cues.iter().filter(|c| c.kind == CueKind::Arrived).count();
    assert_eq!(arrived_count, 1, "Arrived must fire exactly once");

    for step_idx in [2u32, 5u32] {
        let prep: Vec<_> = all_cues.iter().filter(|c| c.kind == CueKind::Prepare && c.step_index == Some(step_idx)).collect();
        let imm: Vec<_> = all_cues.iter().filter(|c| c.kind == CueKind::Imminent && c.step_index == Some(step_idx)).collect();
        assert_eq!(prep.len(), 1, "step {step_idx} should emit exactly 1 Prepare");
        assert_eq!(imm.len(), 1, "step {step_idx} should emit exactly 1 Imminent");
        assert!(prep[0].cue_seq < imm[0].cue_seq, "Prepare must precede Imminent for step {step_idx}");
        assert!(prep[0].expires_at_m.is_some() && imm[0].expires_at_m.is_some());
    }

    let extra = trip.tick(&pkg, 200_000);
    assert!(extra.cues.is_empty());
}

#[test]
fn elevator_waiting_wrong_stop_and_express_pass_through_behave_cleanly() {
    let pkg = demo();
    let levels = pkg.levels();
    let (b1, f1, f2) = (levels.index_of("level-b1f").unwrap(), levels.index_of("level-1f").unwrap(), levels.index_of("level-2f").unwrap());
    let guided = guide(&pkg, 241, 305, Profile::StepFree);
    assert_eq!(guided.transitions.len(), 1);
    assert_eq!(guided.transitions[0].stop_names(levels), ["2F", "1F", "B1F"]);

    let opts = TripOptions { mode: NavMode::Live, locale: Locale::En, voice: VoiceMode::Alerts, profile: Profile::StepFree, ..TripOptions::default() };
    let mut trip = Trip::start(&pkg, guided.clone(), opts, 0);

    let entry_xyz = pkg.graph().node_xyz(pkg.graph().node_index(210).unwrap());
    let mut fix = make_fix(1, 1_000, [40.0, 10.0, 5.0], f2, 1.5, 205, None);
    trip.on_estimate(&pkg, &fix);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Approach, .. }));

    // Stationary at elevator mouth -> enters Waiting.
    fix = make_fix(2, 2_000, entry_xyz, f2, 1.5, 210, None);
    fix.speed_mps = Some(0.0);
    fix.motion = MotionState::Stationary;
    trip.on_estimate(&pkg, &fix);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Waiting, .. }));

    // Wait 95 s under StepFree: must NOT suggest stairs/escalator (ADR-05)!
    for k in 1..=19 {
        let mut wait_fix = make_fix(2 + k, 2_000 + k as i64 * 5_000, entry_xyz, f2, 1.5, 210, None);
        wait_fix.speed_mps = Some(0.0);
        wait_fix.motion = MotionState::Stationary;
        trip.on_estimate(&pkg, &wait_fix);
    }
    trip.tick(&pkg, 97_500);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Waiting, .. }));
    assert!(!matches!(trip.state().prompt, Some(Prompt::ElevatorWaitAlternative { .. })), "ADR-05: never suggest escalator under StepFree");

    // Cab starts descending: barometer drops from 5.0 m to 3.0 m -> Riding.
    fix = make_fix(30, 98_000, [40.0, 25.0, 3.0], f2, 1.5, 210, None);
    fix.baro_altitude_m = Some(3.0);
    fix.motion = MotionState::Riding;
    trip.on_estimate(&pkg, &fix);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Riding, .. }));

    // Express pass through 1F while still Riding (barometer moving, NOT stationary/plateaued): must NOT trigger false WrongStop!
    fix = make_fix(31, 99_000, [40.0, 25.0, 0.2], f1, 1.5, 110, None);
    fix.baro_altitude_m = Some(0.2);
    fix.motion = MotionState::Riding;
    let st_pass = trip.on_estimate(&pkg, &fix);
    assert!(matches!(st_pass.phase, TripPhase::Transition { stage: RideStage::Riding, .. }), "express pass must stay in Riding, got {:?}", st_pass.phase);

    // Cab actually stops on intermediate floor 1F (stationary) -> WrongStop!
    fix = make_fix(32, 100_000, [40.0, 25.0, 0.0], f1, 1.5, 110, None);
    fix.baro_altitude_m = Some(0.0);
    fix.baro_transition_confirmed = true;
    fix.motion = MotionState::Stationary;
    let st = trip.on_estimate(&pkg, &fix);
    assert!(matches!(st.phase, TripPhase::Transition { stage: RideStage::WrongStop, .. }));
    assert_eq!(st.banner.tone, Tone::Attention);
    assert_eq!(st.banner.primary.text, "This is 1F · stay on for B1F");
    assert!(st.cues.iter().any(|c| c.kind == CueKind::WrongStop));
    assert!(!trip.reroute_needed(), "never reroute during WrongStop/Riding");

    // Cab continues descending to B1F (z = -5.0) -> Alight!
    fix = make_fix(33, 105_000, [40.0, 25.0, -5.0], b1, 1.5, 310, None);
    fix.baro_altitude_m = Some(-5.0);
    fix.baro_transition_confirmed = true;
    let st = trip.on_estimate(&pkg, &fix);
    assert!(matches!(st.phase, TripPhase::Transition { stage: RideStage::Alight, .. }));
    assert!(st.cues.iter().any(|c| c.kind == CueKind::Alight));
}

#[test]
fn approach_off_route_triggers_reroute_and_turn_before_connector_keeps_cues() {
    // Route: (0,0) -> (20,0) -> turn left north -> (20,10) -> escalator up to (20,20,5.0) -> (20,40,5.0).
    // At x = 5 m, the turn is 15 m away and the escalator is 25 m away.
    // At x = 14 m, the turn is 6 m away (Imminent!) and the escalator is 16 m away (< approach_m = 20 m)!
    // B2: Must emit Prepare & Imminent for the turn BEFORE entering Approach for the escalator!
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 10.0, LEVEL_1F, "landing");
    g.node(4, 20.0, 20.0, LEVEL_2F, "landing");
    g.node(5, 20.0, 40.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(3, 4, json!({ "connector": "escalator", "step_free": false, "asset_id": "esc-1" }));
    g.edge(4, 5, json!({}));
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let f1 = pkg.levels().index_of("level-1f").unwrap();

    let guided = guide(&pkg, 1, 5, Profile::Fastest);
    let turn_step = guided.steps.iter().position(|s| matches!(s.maneuver, knz_core::guidance::Maneuver::TurnLeft)).expect("turn before escalator") as u32;
    let mut trip = Trip::start(&pkg, guided.clone(), TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

    // 1. Walk to x = 10 m (10 m before turn, 20 m before escalator): must be Guiding/Prepare for turn, NOT Approach!
    let st1 = trip.on_estimate(&pkg, &make_fix(1, 1_000, [10.0, 0.0, 0.0], f1, 1.5, 1, None)).clone();
    assert!(matches!(st1.phase, TripPhase::Guiding { maneuver, .. } if maneuver == turn_step), "got {:?}", st1.phase);
    assert!(st1.cues.iter().any(|c| c.kind == CueKind::Prepare && c.step_index == Some(turn_step)));

    // 2. Walk to x = 15 m (5 m before turn, 15 m before escalator): must emit Imminent for turn, NOT skip to Approach!
    let st2 = trip.on_estimate(&pkg, &make_fix(2, 2_000, [15.0, 0.0, 0.0], f1, 1.5, 1, None)).clone();
    assert!(matches!(st2.phase, TripPhase::Guiding { maneuver, .. } if maneuver == turn_step), "got {:?}", st2.phase);
    assert!(st2.cues.iter().any(|c| c.kind == CueKind::Imminent && c.step_index == Some(turn_step)));

    // 3. Pass the turn to (20, 4): now next_decision_step is the escalator -> enters Approach!
    let st3 = trip.on_estimate(&pkg, &make_fix(3, 3_000, [20.0, 4.0, 0.0], f1, 1.5, 2, None)).clone();
    assert!(matches!(st3.phase, TripPhase::Transition { stage: RideStage::Approach, .. }), "expected Approach after turn, got {:?}", st3.phase);

    // 4. B2: Walk 30 m sideways during Approach over >= 4 s and >= 6 m moved -> MUST trigger reroute_needed instead of freezing!
    trip.on_estimate(&pkg, &make_fix(4, 4_000, [50.0, 4.0, 0.0], f1, 1.5, 2, None));
    trip.on_estimate(&pkg, &make_fix(5, 9_000, [60.0, 4.0, 0.0], f1, 1.5, 2, None));
    assert!(trip.reroute_needed(), "walking 30 m sideways during Approach must trigger off-route reroute");
}

#[test]
fn destination_edge_arrival_guard_blocks_parallel_corridor_and_allows_confirm_arrival() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 0.0, 4.0, LEVEL_1F, "walk");
    g.node(4, 30.0, 4.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(1, 3, json!({}));
    g.edge(3, 4, json!({}));
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);

    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 1, 2, Profile::Fastest);
    let dest_edge_id = pkg.graph().edge(guided.hop_edges[0]).id;
    let parallel_edge_id = pkg.graph().edges().iter().find(|e| e.id != dest_edge_id && (pkg.graph().node_xyz(e.from)[1] - 4.0).abs() < 0.1).unwrap().id;

    let mut trip = Trip::start(&pkg, guided, TripOptions::default(), 0);

    let parallel_fix = make_fix(1, 1_000, [29.5, 3.8, 0.0], f1, 4.0, 4, Some(parallel_edge_id));
    let st = trip.on_estimate(&pkg, &parallel_fix);
    assert!(!matches!(st.phase, TripPhase::Arrived), "parallel corridor 4 m away must NOT trigger premature arrival");

    let on_dest_fix = make_fix(2, 2_000, [28.0, 0.2, 0.0], f1, 2.0, 2, Some(dest_edge_id));
    let st = trip.on_estimate(&pkg, &on_dest_fix);
    assert!(matches!(st.phase, TripPhase::Arrived));
    assert!(st.cues.iter().any(|c| c.kind == CueKind::Arrived));

    let guided2 = guide(&pkg, 1, 2, Profile::Fastest);
    let mut trip2 = Trip::start(&pkg, guided2, TripOptions::default(), 0);
    trip2.on_estimate(&pkg, &parallel_fix);
    assert!(!matches!(trip2.state().phase, TripPhase::Arrived));
    let confirmed = trip2.command(&pkg, TripCommand::ConfirmArrival, 3_000).unwrap();
    assert!(matches!(confirmed.phase, TripPhase::Arrived));
}

#[test]
fn orient_detects_wrong_way_suppresses_briefly_then_escalates_to_off_route_reroute() {
    let pkg = demo();
    let levels = pkg.levels();
    let (f1, f2) = (levels.index_of("level-1f").unwrap(), levels.index_of("level-2f").unwrap());
    // 103 -> 203 via esc-1 (130 -> 230, then south to 203).
    let guided = guide(&pkg, 103, 203, Profile::Fastest);
    assert_eq!(guided.transitions.len(), 1);
    let mut trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

    // Enter escalator -> Riding.
    let mut fix = make_fix(1, 1_000, [60.0, 6.0, 1.0], f1, 1.5, 130, None);
    fix.baro_altitude_m = Some(1.0);
    trip.on_estimate(&pkg, &fix);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Riding, .. }));

    // Wild off-route drift during Riding must NEVER request a reroute.
    for k in 0..8 {
        let mut drift = make_fix(2 + k, 2_000 + k as i64 * 1_000, [85.0 + k as f32 * 2.0, 10.0, 2.5], f1, 1.5, 130, None);
        drift.baro_altitude_m = Some(2.5);
        trip.on_estimate(&pkg, &drift);
        assert!(!trip.reroute_needed(), "never reroute during Riding");
    }

    // Alight at 230 (60, 15, 5.0) on 2F -> Alight, then next fix enters Orient.
    let mut alight_fix = make_fix(20, 10_000, [60.0, 15.0, 5.0], f2, 1.5, 230, None);
    alight_fix.baro_transition_confirmed = true;
    trip.on_estimate(&pkg, &alight_fix);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Alight, .. }));

    let orient_start = make_fix(21, 10_500, [60.0, 15.0, 5.0], f2, 1.5, 230, None);
    trip.on_estimate(&pkg, &orient_start);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Orient, .. }));
    assert_eq!(trip.nav_view().camera_intent, camera_intent::EXIT_AXIS_UP);
    assert!(trip.nav_view().exit_axis_deg.is_some());

    // Route goes SOUTH (y: 15 -> 0), traveller walks NORTH (y: 15 -> 20, 5 m wrong way within 2 s)!
    let mut wrong_fix = make_fix(22, 12_500, [60.0, 20.0, 5.0], f2, 1.5, 230, None);
    wrong_fix.heading_deg = Some(0.0);
    wrong_fix.heading_confidence = 0.8;
    let st = trip.on_estimate(&pkg, &wrong_fix);
    assert!(matches!(st.phase, TripPhase::Transition { stage: RideStage::Orient, .. }));
    assert_eq!(st.banner.tone, Tone::Attention);
    assert_eq!(st.banner.glyph, Glyph::UTurn);
    assert!(st.cues.iter().any(|c| c.kind == CueKind::WrongWay), "must emit WrongWay within 6 m / 5 s");
    assert!(!trip.reroute_needed(), "never reroute during initial Orient window");

    // B3: Keep walking wrong-way past orient_distance_m (8 m -> 10 m north at y = 25) -> escalates out of Orient!
    let mut keep_wrong = make_fix(23, 15_000, [60.0, 25.0, 5.0], f2, 1.5, 230, None);
    keep_wrong.heading_deg = Some(0.0);
    keep_wrong.heading_confidence = 0.8;
    let st_esc = trip.on_estimate(&pkg, &keep_wrong);
    assert!(!matches!(st_esc.phase, TripPhase::Transition { stage: RideStage::Orient, .. }), "persistent wrong-way must escalate out of Orient");

    // Continuing off-route past 4 s & 6 m now cleanly triggers normal off-route rerouting!
    trip.on_estimate(&pkg, &make_fix(24, 20_000, [60.0, 34.0, 5.0], f2, 1.5, 230, None));
    assert!(trip.reroute_needed(), "normal off-route rerouting must take over after Orient escalation");
}

#[test]
fn time_and_distance_off_route_hysteresis_rate_limits_and_decline_cooldown() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let mut trip = Trip::start(&pkg, guided, TripOptions { profile: Profile::StepFree, ..TripOptions::default() }, 0);

    // On-route seed at (10, 0).
    trip.on_estimate(&pkg, &make_fix(1, 1_000, [10.0, 0.0, 0.0], f1, 2.0, 100, None));

    // High-rate off-route fixes for 1 s: must NOT trigger!
    for k in 0..10 {
        trip.on_estimate(&pkg, &make_fix(2 + k, 2_000 + k as i64 * 100, [10.0, -15.0, 0.0], f1, 2.0, 100, None));
        assert!(!trip.reroute_needed(), "10 Hz burst < 4 s must not trigger off-route");
    }

    // Stationary off-route for 6 s (< 6 m moved): still must NOT trigger!
    trip.on_estimate(&pkg, &make_fix(20, 8_000, [11.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(!trip.reroute_needed(), "stationary off-route (< 6 m moved) must not trigger");

    // Move >= 6 m while off-route past 4 s -> triggers reroute_needed!
    trip.on_estimate(&pkg, &make_fix(21, 9_000, [18.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(trip.reroute_needed(), "time >= 4 s AND moved >= 6 m must trigger reroute_needed");

    // Case 1: Cheap detour (same gate, within +20% and +45 s) -> silent auto-reroute.
    let cheap = guide(&pkg, 101, 241, Profile::StepFree);
    assert_eq!(trip.evaluate_reroute(&pkg, cheap.clone(), 9_000), RerouteDecision::AppliedSilent);
    assert!(trip.state().cues.iter().any(|c| c.kind == CueKind::RouteUpdated));

    // Spacing failure (< 8 s after previous silent swap): MUST return Suppressed, NOT escalate to OffRoute warning!
    let spacing_dec = trip.evaluate_reroute(&pkg, cheap.clone(), 12_000);
    assert_eq!(spacing_dec, RerouteDecision::Suppressed);
    assert!(!matches!(trip.state().phase, TripPhase::OffRoute { .. }), "spacing suppression must not enter OffRoute");

    // Case 2: Fare-gate-changing detour after spacing (> 8 s) -> MUST offer explicitly.
    trip.on_estimate(&pkg, &make_fix(30, 20_000, [10.0, -15.0, 0.0], f1, 2.0, 100, None));
    trip.on_estimate(&pkg, &make_fix(31, 25_000, [20.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(trip.reroute_needed());
    let gate_changed = guide(&pkg, 101, 201, Profile::StepFree);
    match trip.evaluate_reroute(&pkg, gate_changed, 25_000) {
        RerouteDecision::Offered(offer) => {
            assert!(offer.fare_gate_change, "fare gate change must force explicit offer");
            assert!(matches!(trip.state().phase, TripPhase::OffRoute { offer: Some(_) }));
            assert!(trip.state().cues.iter().any(|c| c.kind == CueKind::OffRoute));
        }
        other => panic!("expected explicit Offered, got {other:?}"),
    }

    // Decline the offer: 20 s cooldown prevents re-offering 5 s later while still off-route!
    trip.command(&pkg, TripCommand::DeclineReroute, 26_000).unwrap();
    trip.on_estimate(&pkg, &make_fix(32, 27_000, [10.0, -15.0, 0.0], f1, 2.0, 100, None));
    trip.on_estimate(&pkg, &make_fix(33, 32_000, [20.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(!trip.reroute_needed(), "DeclineReroute cooldown must suppress re-offer for 20 s");

    // After the 20 s cooldown expires (> 46_000 ms), off-route triggers again cleanly.
    trip.on_estimate(&pkg, &make_fix(34, 47_000, [10.0, -15.0, 0.0], f1, 2.0, 100, None));
    trip.on_estimate(&pkg, &make_fix(35, 52_000, [20.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(trip.reroute_needed(), "off-route must trigger again after decline cooldown expires");
}

#[test]
fn confidence_fix_position_prompt_clears_on_recovery_and_rate_limit_prompt_persists() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let mut trip = Trip::start(&pkg, guided, TripOptions { profile: Profile::StepFree, ..TripOptions::default() }, 0);

    // Seed High confidence.
    trip.on_estimate(&pkg, &make_fix(1, 1_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::High);
    assert_eq!(trip.state().prompt, None);

    // Drop confidence to Poor (accuracy = 20 m sustained >= 2 s).
    trip.on_estimate(&pkg, &make_fix(2, 2_000, [6.0, 0.0, 0.0], f1, 20.0, 100, None));
    trip.on_estimate(&pkg, &make_fix(3, 4_500, [7.0, 0.0, 0.0], f1, 20.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::Poor);
    assert_eq!(trip.state().prompt, Some(Prompt::FixPosition), "Poor confidence should show FixPosition prompt");

    // B4: Recover to High confidence (sustained >= 4 s) -> FixPosition prompt MUST clear!
    trip.on_estimate(&pkg, &make_fix(4, 5_000, [8.0, 0.0, 0.0], f1, 2.0, 100, None));
    trip.on_estimate(&pkg, &make_fix(5, 9_500, [9.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::High);
    assert_eq!(trip.state().prompt, None, "confidence-based FixPosition prompt must clear on recovery to High");

    // Deliberate rate-limit ("two swaps in 60 s") FixPosition prompt stays even at High confidence until resolved by Tier 0 fix.
    let cheap = guide(&pkg, 101, 241, Profile::StepFree);
    assert_eq!(trip.evaluate_reroute(&pkg, cheap.clone(), 10_000), RerouteDecision::AppliedSilent);
    assert_eq!(trip.evaluate_reroute(&pkg, cheap.clone(), 20_000), RerouteDecision::AppliedSilent);
    assert_eq!(trip.evaluate_reroute(&pkg, cheap, 30_000), RerouteDecision::Suppressed);
    assert_eq!(trip.state().prompt, Some(Prompt::FixPosition), "rate-limit FixPosition prompt must appear");

    // Regular sensor fix keeps the deliberate rate-limit prompt.
    trip.on_estimate(&pkg, &make_fix(6, 31_000, [10.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().prompt, Some(Prompt::FixPosition));

    // Tier 0 anchor/manual pin clears the deliberate rate-limit prompt.
    let mut manual = make_fix(7, 32_000, [10.0, 0.0, 0.0], f1, 1.5, 100, None);
    manual.tier = EstimateTier::Manual;
    trip.on_estimate(&pkg, &manual);
    assert_eq!(trip.state().prompt, None);
}

#[test]
fn blackout_hysteresis_demo_pause_shift_prev_step_reset_and_undo_end() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let mut trip = Trip::start(&pkg, guided.clone(), TripOptions::default(), 0);

    // Very first fix seeds High immediately.
    trip.on_estimate(&pkg, &make_fix(1, 1_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::High);
    assert_eq!(trip.state().mode, NavMode::Live);

    // 20 s blackout -> Confidence::None, Mode::StepThrough, <= 1 cue.
    let mut blackout_cues = 0usize;
    for s in 2..=22 {
        let st = trip.tick(&pkg, s * 1_000);
        blackout_cues += st.cues.len();
    }
    assert_eq!(trip.state().confidence, Confidence::None);
    assert_eq!(trip.state().mode, NavMode::StepThrough);
    assert!(blackout_cues <= 1, "at most 1 cue in 20 s blackout, got {blackout_cues}");

    // Polish: subsequent Sensor fix after blackout (had_fix == true) MUST respect up-hysteresis (not jump straight to High on first fix).
    trip.on_estimate(&pkg, &make_fix(2, 23_000, [6.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::None, "upgrade from None after first fix must respect up-hysteresis");
    trip.on_estimate(&pkg, &make_fix(3, 27_500, [7.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::High);

    // End + UndoEnd within 5 s restores previous phase; after 5 s returns UndoExpired.
    let ended = trip.command(&pkg, TripCommand::End, 30_000).unwrap();
    assert!(matches!(ended.phase, TripPhase::Ended));
    assert_eq!(ended.undo_end_until_ms, Some(35_000));
    let undone = trip.command(&pkg, TripCommand::UndoEnd, 34_500).unwrap();
    assert!(!matches!(undone.phase, TripPhase::Ended));

    trip.command(&pkg, TripCommand::End, 36_000).unwrap();
    assert_eq!(trip.command(&pkg, TripCommand::UndoEnd, 41_500).unwrap_err(), NavError::UndoExpired);

    // Polish: Demo pause/resume shifts started_ms by pause duration (no jump ahead!).
    let mut demo_trip = Trip::start(&pkg, guided.clone(), TripOptions { mode: NavMode::Demo, profile: Profile::StepFree, ..TripOptions::default() }, 0);
    demo_trip.tick(&pkg, 5_000);
    let progress_before_pause = demo_trip.progress_m();
    demo_trip.command(&pkg, TripCommand::Pause, 5_000).unwrap();
    demo_trip.tick(&pkg, 35_000); // paused for 30 s
    demo_trip.command(&pkg, TripCommand::Resume, 35_000).unwrap();
    demo_trip.tick(&pkg, 35_500); // only 0.5 s of active demo after resume
    assert!(
        (demo_trip.progress_m() - progress_before_pause).abs() < 3.0,
        "resuming demo after 30 s pause must not jump ahead: before={progress_before_pause:.1}, after={:.1}",
        demo_trip.progress_m()
    );

    // Polish: PrevStep past a completed transition resets completed_transitions so the transition can be re-entered in Live mode.
    let mut step_trip = Trip::start(&pkg, guided.clone(), TripOptions { mode: NavMode::StepThrough, profile: Profile::StepFree, ..TripOptions::default() }, 0);
    let tr_step = guided.transitions[0].step_indices[0];
    // Step forward past the transition (step_index = tr_step + 1), marking completed_transitions[0] = true.
    for _ in 0..=(tr_step) {
        step_trip.command(&pkg, TripCommand::NextStep, 1_000).unwrap();
    }
    assert_eq!(step_trip.state().step_index as usize, tr_step + 1);
    // Step backward onto the transition step (and one step before it) so completed_transitions[0] resets to false.
    step_trip.command(&pkg, TripCommand::PrevStep, 2_000).unwrap();
    assert!(matches!(step_trip.state().phase, TripPhase::Transition { stage: RideStage::Approach, .. }));
    step_trip.command(&pkg, TripCommand::PrevStep, 2_500).unwrap();
    step_trip.command(&pkg, TripCommand::SetOptions { mode: Some(NavMode::Live), locale: None, voice: None, demo_speed: None }, 3_000).unwrap();
    let approach_fix = make_fix(1, 3_500, [40.0, 15.0, 0.0], f1, 1.5, 105, None);
    let st_reenter = step_trip.on_estimate(&pkg, &approach_fix);
    assert!(matches!(st_reenter.phase, TripPhase::Transition { stage: RideStage::Approach, .. }), "transition must re-enter after PrevStep reset");
}

/// Ticks once a second over `seconds`; the cues raised, each with its second.
fn tick_seconds(trip: &mut Trip, pkg: &LoadedPackage, seconds: std::ops::RangeInclusive<i64>) -> Vec<(i64, CueKind)> {
    seconds.flat_map(|s| trip.tick(pkg, s * 1_000).cues.iter().map(|c| (s, c.kind)).collect::<Vec<_>>()).collect()
}

#[test]
fn a_paused_trip_does_not_lose_its_signal() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);

    // With a position before the pause, and without one.
    for fix in [Some(make_fix(1, 4_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None)), None] {
        let mut trip = Trip::start(&pkg, guided.clone(), TripOptions::default(), 0);
        if let Some(fix) = &fix {
            trip.on_estimate(&pkg, fix);
        }
        let confidence = trip.state().confidence;
        trip.command(&pkg, TripCommand::Pause, 5_000).unwrap();
        assert_eq!(tick_seconds(&mut trip, &pkg, 6..=65), []);
        let paused = trip.state();
        assert_eq!((paused.mode, paused.confidence, &paused.prompt), (NavMode::Live, confidence, &None));

        // Silence counts from the moment of resuming, and is announced once.
        trip.command(&pkg, TripCommand::Resume, 65_000).unwrap();
        assert_eq!(tick_seconds(&mut trip, &pkg, 66..=84), []);
        assert_eq!(trip.state().mode, NavMode::Live);
        assert_eq!(tick_seconds(&mut trip, &pkg, 85..=120), [(85, CueKind::ModeChanged)]);
        assert_eq!(trip.state().mode, NavMode::StepThrough);
    }
}

#[test]
fn every_way_out_of_a_pause_or_an_end_restarts_the_silence() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let paused = || {
        let mut trip = Trip::start(&pkg, guided.clone(), TripOptions::default(), 0);
        trip.on_estimate(&pkg, &make_fix(1, 4_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None));
        trip.command(&pkg, TripCommand::Pause, 5_000).unwrap();
        trip
    };
    // The host may not tick at all while the trip is paused.
    let mut stepped = paused();
    stepped.command(&pkg, TripCommand::NextStep, 65_000).unwrap();
    let mut rerouted = paused();
    rerouted.replace_route(&pkg, guided.clone(), knz_nav::RerouteReason::Detour, 65_000);
    let mut resumed = paused();
    for (seq, t, x) in [(2, 64_000, 6.0), (3, 65_000, 26.0)] {
        resumed.on_estimate(&pkg, &make_fix(seq, t, [x, 0.0, 0.0], f1, 2.0, 100, None));
    }
    // An ended trip takes no fixes either.
    let mut undone = Trip::start(&pkg, guided.clone(), TripOptions::default(), 45_000);
    undone.on_estimate(&pkg, &make_fix(1, 46_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None));
    undone.command(&pkg, TripCommand::End, 61_000).unwrap();
    undone.command(&pkg, TripCommand::UndoEnd, 65_000).unwrap();

    for (way, trip) in [("step", &mut stepped), ("new route", &mut rerouted), ("walking on", &mut resumed), ("undo", &mut undone)] {
        assert!(!matches!(trip.state().phase, TripPhase::Paused { .. } | TripPhase::Ended), "{way}");
        tick_seconds(trip, &pkg, 66..=84);
        assert_eq!(trip.state().mode, NavMode::Live, "{way}");
        assert_eq!(tick_seconds(trip, &pkg, 85..=85), [(85, CueKind::ModeChanged)], "{way}");
    }
}

#[test]
fn an_arrived_trip_does_not_lose_its_signal() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let mut trip = Trip::start(&pkg, guide(&pkg, 100, 241, Profile::StepFree), TripOptions::default(), 0);
    trip.on_estimate(&pkg, &make_fix(1, 4_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None));
    trip.command(&pkg, TripCommand::ConfirmArrival, 5_000).unwrap();
    assert_eq!(tick_seconds(&mut trip, &pkg, 6..=65), []);
    let arrived = trip.state();
    assert_eq!((&arrived.phase, arrived.mode, arrived.confidence, &arrived.prompt), (&TripPhase::Arrived, NavMode::Live, Confidence::High, &None));
}

#[test]
fn heaviest_nav_state_json_stays_under_2kb() {
    // 6-storey station with a 6-stop elevator, multi-floor strip, Japanese locale,
    // Riding + WrongStop + 3 cues simultaneously!
    let mut g = GraphAuthor::new();
    let floors_json = json!([
        { "level_id": "level-b3f", "short_name": "B3F", "ordinal": -3, "z_m": -15.0, "glb_path": "3d/floor_b3f.glb" },
        { "level_id": "level-b2f", "short_name": "B2F", "ordinal": -2, "z_m": -10.0, "glb_path": "3d/floor_b2f.glb" },
        { "level_id": "level-b1f", "short_name": "B1F", "ordinal": -1, "z_m": -5.0, "glb_path": "3d/floor_b1f.glb" },
        { "level_id": "level-1f",  "short_name": "1F",  "ordinal": 1,  "z_m": 0.0, "glb_path": "3d/floor_1f.glb" },
        { "level_id": "level-2f",  "short_name": "2F",  "ordinal": 2,  "z_m": 5.0, "glb_path": "3d/floor_2f.glb" },
        { "level_id": "level-3f",  "short_name": "3F",  "ordinal": 3,  "z_m": 10.0, "glb_path": "3d/floor_3f.glb" },
    ]);
    g.node(1, 0.0, 0.0, ("level-b3f", -15.0), "walk");
    g.node(2, 15.0, 0.0, ("level-b3f", -15.0), "landing");
    g.node(3, 15.0, 0.0, ("level-b2f", -10.0), "landing");
    g.node(4, 15.0, 0.0, ("level-b1f", -5.0), "landing");
    g.node(5, 15.0, 0.0, ("level-1f", 0.0), "landing");
    g.node(6, 15.0, 0.0, ("level-2f", 5.0), "landing");
    g.node(7, 15.0, 0.0, ("level-3f", 10.0), "landing");
    g.node(8, 35.0, 0.0, ("level-3f", 10.0), "walk");
    g.edge(1, 2, json!({}));
    for (a, b) in [(2, 3), (3, 4), (4, 5), (5, 6), (6, 7)] {
        g.edge(a, b, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-tower-01", "door_hint": { "entry": "front", "exit": "rear" } }));
    }
    g.edge(7, 8, json!({}));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    for (i, path) in ["3d/floor_b3f.glb", "3d/floor_b2f.glb", "3d/floor_3f.glb"].into_iter().enumerate() {
        fixture.blobs.push((path.to_owned(), knz_core::testkit::fake_glb(128, 20 + i as u8)));
    }
    fixture.manifest["floors"] = floors_json;
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    let pkg = open(&fixture);
    let levels = pkg.levels();
    let b3 = levels.index_of("level-b3f").unwrap();
    let f1 = levels.index_of("level-1f").unwrap();

    let guided = guide(&pkg, 1, 8, Profile::StepFree);
    assert_eq!(guided.transitions.len(), 1);
    assert_eq!(guided.transitions[0].stop_names(levels), ["B3F", "B2F", "B1F", "1F", "2F", "3F"]);

    let mut trip =
        Trip::start(&pkg, guided, TripOptions { locale: Locale::Ja, voice: VoiceMode::Full, profile: Profile::StepFree, ..TripOptions::default() }, 0);

    // Enter Riding, then stop at 1F -> WrongStop!
    let mut ride = make_fix(1, 1_000, [15.0, 0.0, -12.0], b3, 1.5, 2, None);
    ride.baro_altitude_m = Some(-12.0);
    ride.motion = MotionState::Riding;
    trip.on_estimate(&pkg, &ride);

    let mut wrong_stop = make_fix(2, 5_000, [15.0, 0.0, 0.0], f1, 1.5, 5, None);
    wrong_stop.baro_altitude_m = Some(0.0);
    wrong_stop.baro_transition_confirmed = true;
    wrong_stop.motion = MotionState::Stationary;
    let mut heaviest = trip.on_estimate(&pkg, &wrong_stop).clone();
    assert!(matches!(heaviest.phase, TripPhase::Transition { stage: RideStage::WrongStop, .. }));
    assert_eq!(heaviest.transition.as_ref().unwrap().stops.len(), 6);
    assert_eq!(heaviest.hud.strip.len(), 6, "full 6-floor strip");

    // Pad cues up to 3 worst-case Japanese cues + FixPosition prompt to verify peak budget.
    while heaviest.cues.len() < 3 {
        let next_seq = heaviest.cues.last().map_or(1, |c| c.cue_seq + 1);
        heaviest.cues.push(Cue {
            cue_seq: next_seq,
            kind: CueKind::WrongStop,
            step_index: Some(2),
            haptic: Some(Haptic::Warning),
            spoken: Some(BannerText::new("ここは1Fです・3Fまで乗ったまま", Locale::Ja)),
            voice_level: VoiceLevel::Alerts,
            expires_at_m: Some(45.0),
            timestamp_ms: 5_000,
        });
    }
    heaviest.prompt = Some(Prompt::FixPosition);
    let json_bytes = serde_json::to_string(&heaviest).unwrap().len();
    assert!(json_bytes <= 2048, "heaviest NavState JSON (Riding+WrongStop+ja+6 stops+full strip+3 cues) is {json_bytes} bytes (> 2048)");
}

#[test]
fn cue_seq_monotonicity_cooldown_and_no_reroute_in_riding_or_orient_fuzzed() {
    let pkg = demo();
    let levels = pkg.levels();
    let (b1, f1, f2) = (levels.index_of("level-b1f").unwrap(), levels.index_of("level-1f").unwrap(), levels.index_of("level-2f").unwrap());
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let mut rng = Rng::new(0xC0DE_5EED);

    for seed in 0..25u64 {
        let mut trip = Trip::start(&pkg, guided.clone(), TripOptions { profile: Profile::StepFree, ..TripOptions::default() }, 0);
        let mut last_cue_seq = 0u64;
        let mut last_non_warning_haptic_ms: Option<i64> = None;
        let total_m = guided.cumulative_m.last().copied().unwrap_or(100.0);
        let mut t_ms = 0i64;
        let mut m = 0.0f64;

        for step in 0..120u64 {
            t_ms += 250 + (rng.below(900) as i64);
            m = (m + 0.4 + (rng.below(200) as f64) / 100.0).min(total_m);
            let idx = guided.cumulative_m.partition_point(|&c| c < m).clamp(1, guided.points.len() - 1);
            let pt = guided.points[idx];
            let jitter_x = ((rng.below(100) as f32) - 50.0) * 0.06;
            let jitter_y = ((rng.below(100) as f32) - 50.0) * 0.06;
            let lvl = if seed % 5 == 0 && step == 40 {
                b1
            } else if pt.xyz[2] > 2.5 {
                f2
            } else {
                f1
            };
            let fix = make_fix(step + 1, t_ms, [pt.xyz[0] + jitter_x, pt.xyz[1] + jitter_y, pt.xyz[2]], lvl, 2.5, 0, None);
            let progress_before = trip.progress_m();
            let state = trip.on_estimate(&pkg, &fix).clone();

            if matches!(state.phase, TripPhase::Transition { stage: RideStage::Riding | RideStage::WrongStop | RideStage::Orient, .. }) {
                assert!(!trip.reroute_needed(), "seed {seed} step {step}: reroute_needed in Riding/Orient");
            }
            for cue in &state.cues {
                assert!(cue.cue_seq > last_cue_seq, "cue_seq must strictly increase");
                last_cue_seq = cue.cue_seq;
                if let Some(exp) = cue.expires_at_m {
                    assert!(progress_before <= exp + 5.0, "seed {seed}: emitted stale cue past {exp} m (at {progress_before} m)");
                }
                if let Some(h) = cue.haptic {
                    if !h.is_warning() {
                        if let Some(prev_t) = last_non_warning_haptic_ms {
                            assert!(
                                cue.timestamp_ms - prev_t >= TripConfig::default().haptic_cooldown_ms,
                                "seed {seed}: non-warning haptics {} ms apart (< 3000 ms)",
                                cue.timestamp_ms - prev_t
                            );
                        }
                        last_non_warning_haptic_ms = Some(cue.timestamp_ms);
                    }
                }
            }
        }
    }
}

#[test]
fn trip_on_estimate_stays_under_150_us_p99_on_large_synthetic_station() {
    let pkg = open(&random_station(42, 6, 40, 30));
    let graph = pkg.graph();
    let levels = pkg.levels();
    let mut session = NavSession::new(pkg.clone());

    let mut best_route = None;
    let mut rng = Rng::new(77);
    for _ in 0..80 {
        let a = rng.below(graph.node_count() as u64) as u32;
        let b = rng.below(graph.node_count() as u64) as u32;
        if levels.same_floor(graph.node_level(a), graph.node_level(b)) {
            continue;
        }
        if let Ok(RouteOutcome::Route(r)) = session.route(&RouteRequest::new(a, b, Profile::Fastest), NOW_MS) {
            if best_route.as_ref().is_none_or(|prev: &Route| r.hops.len() > prev.hops.len()) {
                best_route = Some(r);
            }
        }
    }
    let route = best_route.expect("multi-floor route on 6-storey grid");
    let guided = session.guide(&route, &Labels::default());
    let mut trip = Trip::start(&pkg, guided.clone(), TripOptions::default(), 0);

    let total_m = guided.cumulative_m.last().copied().unwrap_or(100.0);
    let mut times_us = Vec::with_capacity(200);
    for k in 0..200u64 {
        let m = total_m * (k as f64 / 200.0);
        let idx = guided.cumulative_m.partition_point(|&c| c < m).clamp(1, guided.points.len() - 1);
        let pt = guided.points[idx];
        let fix = make_fix(k + 1, (k as i64 + 1) * 500, pt.xyz, pt.level, 2.0, 0, None);
        let started = Instant::now();
        let _ = trip.on_estimate(&pkg, &fix);
        let elapsed_us = started.elapsed().as_secs_f64() * 1e6;
        if k >= 5 {
            times_us.push(elapsed_us);
        }
    }
    times_us.sort_by(f64::total_cmp);
    let p99 = times_us[((times_us.len() - 1) as f64 * 0.99).round() as usize];
    let limit_us = if cfg!(debug_assertions) { 1_500.0 } else { 150.0 };
    assert!(p99 <= limit_us, "Trip::on_estimate p99 {p99:.1} us exceeds {limit_us:.0} us (hops={})", route.hops.len());
}

#[test]
fn arrival_guard_blocks_adjacent_corridor_behind_wall_2m_from_destination() {
    // U-shaped concourse around a wall: start at (0, 0) -> (25, 0) -> (25, 2) -> dest at (0, 2).
    // Node 1 is only 2 m horizontally from destination node 4 across the wall.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 25.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 25.0, 2.0, LEVEL_1F, "walk");
    g.node(4, 0.0, 2.0, LEVEL_1F, "walk");
    let e_start = g.edge(1, 2, json!({})) as u32;
    g.edge(2, 3, json!({}));
    let e_dest = g.edge(3, 4, json!({})) as u32;

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let f1 = pkg.levels().index_of(LEVEL_1F.0).unwrap();
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    let mut trip = Trip::start(&pkg, guided, TripOptions::default(), 0);

    // 2 m south of destination on the start corridor edge: must NOT declare Arrived.
    let behind_wall = make_fix(1, 1_000, [0.5, 0.0, 0.0], f1, 3.0, 1, Some(e_start));
    let st = trip.on_estimate(&pkg, &behind_wall);
    assert!(!matches!(st.phase, TripPhase::Arrived), "2 m behind wall on start edge must not arrive: {:?}", st.phase);

    // Even if noisy XY drifts closer to the destination edge while still snapped to the non-final edge,
    // the destination-edge guard blocks premature arrival.
    let noisy_behind_wall = make_fix(2, 2_000, [0.5, 1.3, 0.0], f1, 3.0, 1, Some(e_start));
    let st = trip.on_estimate(&pkg, &noisy_behind_wall);
    assert!(!matches!(st.phase, TripPhase::Arrived), "noisy XY on non-final edge must not arrive: {:?}", st.phase);

    // Reaching the actual destination on the destination edge arrives cleanly.
    let on_dest = make_fix(3, 15_000, [1.0, 2.0, 0.0], f1, 2.0, 4, Some(e_dest));
    let st = trip.on_estimate(&pkg, &on_dest);
    assert!(matches!(st.phase, TripPhase::Arrived), "must arrive on destination edge: {:?}", st.phase);
}

#[test]
fn arrival_guard_blocks_wrong_floor_and_wrong_fare_zone_across_ticket_gate() {
    use knz_core::nav::estimate_flag;

    // Unpaid concourse (1 -> 2), ticket gate (2 -> 3), paid corridor (3 -> 4), plus 2F node directly above dest.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 21.5, 0.0, LEVEL_1F, "walk");
    g.node(4, 23.0, 0.0, LEVEL_1F, "walk");
    g.node(5, 23.0, 0.0, LEVEL_2F, "walk");
    let e_unpaid = g.edge(1, 2, json!({ "fare_zone_id": "" })) as u32;
    let e_gate = g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-1" })) as u32;
    let e_paid = g.edge(3, 4, json!({ "fare_zone_id": "paid" })) as u32;
    g.edge(4, 5, json!({ "connector": "stairs", "asset_id": "st-1" }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let f1 = pkg.levels().index_of(LEVEL_1F.0).unwrap();
    let f2 = pkg.levels().index_of(LEVEL_2F.0).unwrap();
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    let mut trip = Trip::start(&pkg, guided, TripOptions::default(), 0);

    // 1. Wrong floor directly above destination (unlocked floor so hysteresis does not mask arrival check).
    let mut wrong_floor = make_fix(1, 1_000, [23.0, 0.0, 5.0], f2, 2.0, 5, None);
    wrong_floor.floor_locked = false;
    let st = trip.on_estimate(&pkg, &wrong_floor);
    assert!(!matches!(st.phase, TripPhase::Arrived), "wrong floor must never trigger arrival: {:?}", st.phase);

    // 2. Wrong fare zone: 3 m away on the unpaid side before the ticket gate.
    let unpaid_side = make_fix(2, 2_000, [20.0, 0.0, 0.0], f1, 4.0, 2, Some(e_unpaid));
    let st = trip.on_estimate(&pkg, &unpaid_side);
    assert!(!matches!(st.phase, TripPhase::Arrived), "unpaid side before ticket gate must not arrive: {:?}", st.phase);

    // 3. Standing inside the gate on the unpaid node must not arrive.
    let mid_gate = make_fix(3, 3_000, [21.0, 0.0, 0.0], f1, 3.0, 2, Some(e_gate));
    let st = trip.on_estimate(&pkg, &mid_gate);
    assert!(!matches!(st.phase, TripPhase::Arrived), "unpaid node on fare gate must not arrive: {:?}", st.phase);

    // 4. Ambiguous fare zone flag on destination edge must not auto-arrive.
    let mut ambiguous = make_fix(4, 4_000, [22.8, 0.0, 0.0], f1, 2.0, 4, Some(e_paid));
    ambiguous.flags |= estimate_flag::ZONE_AMBIGUOUS;
    let st = trip.on_estimate(&pkg, &ambiguous);
    assert!(!matches!(st.phase, TripPhase::Arrived), "ZONE_AMBIGUOUS must not auto-arrive: {:?}", st.phase);

    // 5. Cleared zone on destination paid edge arrives cleanly.
    let paid_dest = make_fix(5, 5_000, [22.8, 0.0, 0.0], f1, 2.0, 4, Some(e_paid));
    let st = trip.on_estimate(&pkg, &paid_dest);
    assert!(matches!(st.phase, TripPhase::Arrived), "paid destination edge must arrive: {:?}", st.phase);
}

#[test]
fn final_approach_enters_arriving_then_transitions_to_arrived_on_destination_edge() {
    use knz_nav::camera_intent;

    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 50.0, 0.0, LEVEL_1F, "walk");
    let e_dest = g.edge(1, 2, json!({})) as u32;

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let f1 = pkg.levels().index_of(LEVEL_1F.0).unwrap();
    let guided = guide(&pkg, 1, 2, Profile::Fastest);
    let mut trip = Trip::start(&pkg, guided, TripOptions::default(), 0);

    // Far from destination (45 m left): still Guiding.
    let st = trip.on_estimate(&pkg, &make_fix(1, 1_000, [5.0, 0.0, 0.0], f1, 2.0, 1, Some(e_dest)));
    assert!(matches!(st.phase, TripPhase::Guiding { .. }), "expected Guiding at 45 m: {:?}", st.phase);

    // Inside final stretch (15 m left on destination floor): cleanly enters Arriving (Final Approach).
    let st = trip.on_estimate(&pkg, &make_fix(2, 10_000, [35.0, 0.0, 0.0], f1, 2.0, 2, Some(e_dest)));
    assert!(matches!(st.phase, TripPhase::Arriving), "expected Arriving at 15 m: {:?}", st.phase);
    assert_eq!(st.arrival.as_ref().map(|a| a.arrived), Some(false));
    assert_eq!(trip.nav_view().camera_intent, camera_intent::FINAL_APPROACH);

    // Reach destination on destination edge: transitions to Arrived with a single Arrived cue.
    let st = trip.on_estimate(&pkg, &make_fix(3, 20_000, [48.5, 0.0, 0.0], f1, 2.0, 2, Some(e_dest)));
    assert!(matches!(st.phase, TripPhase::Arrived), "expected Arrived at destination: {:?}", st.phase);
    assert_eq!(st.arrival.as_ref().map(|a| a.arrived), Some(true));
    assert!(st.cues.iter().any(|c| c.kind == CueKind::Arrived && c.haptic == Some(Haptic::Arrival)));
}

#[test]
fn haptic_enum_serializes_exact_snake_case_wire_strings_and_warning_flags() {
    let cases = [
        (Haptic::Tick, "\"tick\"", false),
        (Haptic::Double, "\"double\"", false),
        (Haptic::Warning, "\"warning\"", true),
        (Haptic::Success, "\"success\"", false),
        (Haptic::StepFreeBlocked, "\"step_free_blocked\"", true),
        (Haptic::TurnLeft, "\"turn_left\"", false),
        (Haptic::TurnRight, "\"turn_right\"", false),
        (Haptic::OffRoute, "\"off_route\"", true),
        (Haptic::WrongFloor, "\"wrong_floor\"", true),
        (Haptic::Arrival, "\"arrival\"", false),
    ];
    for (variant, expected_json, expected_warning) in cases {
        assert_eq!(serde_json::to_string(&variant).unwrap(), expected_json, "wire string for {variant:?}");
        assert_eq!(variant.is_warning(), expected_warning, "is_warning for {variant:?}");
    }
}

#[test]
fn directional_haptics_emit_turn_left_turn_right_off_route_wrong_floor_and_arrival() {
    // Route with a left turn, a right turn, an escalator, and arrival on 2F:
    // (0,0) -> (20,0) --TurnLeft--> (20,20) --TurnRight--> (40,20) -> escalator -> (40,30,5) -> (40,55,5)
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 20.0, LEVEL_1F, "walk");
    g.node(4, 40.0, 20.0, LEVEL_1F, "landing");
    g.node(5, 40.0, 30.0, LEVEL_2F, "landing");
    g.node(6, 40.0, 55.0, LEVEL_2F, "walk");
    g.node(7, 40.0, 20.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(3, 4, json!({}));
    g.edge(4, 5, json!({ "connector": "escalator", "step_free": false, "asset_id": "esc-dir" }));
    let e_dest = g.edge(5, 6, json!({})) as u32;
    g.edge(5, 7, json!({}));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let f1 = pkg.levels().index_of(LEVEL_1F.0).unwrap();
    let f2 = pkg.levels().index_of(LEVEL_2F.0).unwrap();

    let guided = guide(&pkg, 1, 6, Profile::Fastest);
    let left_step = guided.steps.iter().position(|s| s.maneuver == knz_core::guidance::Maneuver::TurnLeft).expect("TurnLeft step") as u32;
    let right_step = guided.steps.iter().position(|s| s.maneuver == knz_core::guidance::Maneuver::TurnRight).expect("TurnRight step") as u32;
    let esc_step = guided.steps.iter().position(|s| s.maneuver == knz_core::guidance::Maneuver::TakeEscalator).expect("TakeEscalator step") as u32;

    let mut trip = Trip::start(&pkg, guided.clone(), TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

    // 1. Imminent before TurnLeft -> Haptic::TurnLeft ("turn_left")
    let st_left = trip.on_estimate(&pkg, &make_fix(1, 10_000, [15.0, 0.0, 0.0], f1, 1.5, 1, None)).clone();
    let left_cue = st_left.cues.iter().find(|c| c.kind == CueKind::Imminent && c.step_index == Some(left_step)).expect("left imminent cue");
    assert_eq!(left_cue.haptic, Some(Haptic::TurnLeft));
    assert_eq!(serde_json::to_value(left_cue).unwrap()["haptic"], json!("turn_left"));

    // 2. Imminent before TurnRight (spaced > 3 s after TurnLeft) -> Haptic::TurnRight ("turn_right")
    let st_right = trip.on_estimate(&pkg, &make_fix(2, 20_000, [20.0, 15.0, 0.0], f1, 1.5, 2, None)).clone();
    let right_cue = st_right.cues.iter().find(|c| c.kind == CueKind::Imminent && c.step_index == Some(right_step)).expect("right imminent cue");
    assert_eq!(right_cue.haptic, Some(Haptic::TurnRight));
    assert_eq!(serde_json::to_value(right_cue).unwrap()["haptic"], json!("turn_right"));

    // 3. Approaching and boarding the escalator keeps non-directional Tick (Imminent) and Double (Act)
    let st_esc_imm = trip.on_estimate(&pkg, &make_fix(3, 30_000, [34.0, 20.0, 0.0], f1, 1.5, 3, None)).clone();
    let esc_imm = st_esc_imm.cues.iter().find(|c| c.kind == CueKind::Imminent && c.step_index == Some(esc_step)).expect("escalator imminent cue");
    assert_eq!(esc_imm.haptic, Some(Haptic::Tick));

    let st_esc_act = trip.on_estimate(&pkg, &make_fix(4, 35_000, [39.0, 20.0, 0.0], f1, 1.5, 4, None)).clone();
    let esc_act = st_esc_act.cues.iter().find(|c| c.kind == CueKind::Act && c.step_index == Some(esc_step)).expect("escalator board Act cue");
    assert_eq!(esc_act.haptic, Some(Haptic::Double));

    // 4. Ride escalator to 2F (Alight -> Orient -> Guiding) and reach destination -> Haptic::Arrival ("arrival")
    let _ = trip.on_estimate(&pkg, &make_fix(5, 42_000, [40.0, 30.0, 5.0], f2, 1.5, 5, None));
    let _ = trip.on_estimate(&pkg, &make_fix(6, 46_000, [40.0, 42.0, 5.0], f2, 1.5, 5, Some(e_dest)));
    let _ = trip.on_estimate(&pkg, &make_fix(7, 50_000, [40.0, 48.0, 5.0], f2, 1.5, 6, Some(e_dest)));
    let st_arr = trip.on_estimate(&pkg, &make_fix(8, 55_000, [40.0, 53.5, 5.0], f2, 1.5, 6, Some(e_dest))).clone();
    let arr_cue = st_arr.cues.iter().find(|c| c.kind == CueKind::Arrived).expect("arrived cue");
    assert_eq!(arr_cue.haptic, Some(Haptic::Arrival));
    assert_eq!(serde_json::to_value(arr_cue).unwrap()["haptic"], json!("arrival"));

    // 4b. ConfirmArrival command also emits Haptic::Arrival ("arrival").
    let mut confirm_trip = Trip::start(&pkg, guided.clone(), TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);
    let confirmed = confirm_trip.command(&pkg, TripCommand::ConfirmArrival, 5_000).unwrap();
    let conf_cue = confirmed.cues.iter().find(|c| c.kind == CueKind::Arrived).expect("confirmed arrived cue");
    assert_eq!(conf_cue.haptic, Some(Haptic::Arrival));
    assert_eq!(serde_json::to_value(conf_cue).unwrap()["haptic"], json!("arrival"));

    // 5. WrongFloor emits Haptic::WrongFloor ("wrong_floor") even right after a non-warning cue.
    let b1 = pkg.levels().index_of("level-b1f").unwrap();
    let mut wf_trip = Trip::start(&pkg, guided.clone(), TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);
    let _ = wf_trip.on_estimate(&pkg, &make_fix(1, 1_000, [15.0, 0.0, 0.0], f1, 1.5, 1, None));
    let _ = wf_trip.on_estimate(&pkg, &make_fix(2, 2_000, [15.0, 0.0, -5.0], b1, 1.5, 0, None));
    let st_wf = wf_trip.on_estimate(&pkg, &make_fix(3, 7_500, [15.0, 0.0, -5.0], b1, 1.5, 0, None)).clone();
    let wf_cue = st_wf.cues.iter().find(|c| c.kind == CueKind::WrongFloor).expect("wrong floor cue");
    assert_eq!(wf_cue.haptic, Some(Haptic::WrongFloor));
    assert_eq!(serde_json::to_value(wf_cue).unwrap()["haptic"], json!("wrong_floor"));

    // 6. OffRoute reroute offer emits Haptic::OffRoute ("off_route").
    let mut or_trip = Trip::start(&pkg, guided.clone(), TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);
    let _ = or_trip.on_estimate(&pkg, &make_fix(1, 1_000, [5.0, 0.0, 0.0], f1, 1.5, 1, None));
    let mut long_candidate = guided;
    long_candidate.summary.duration_s += 120.0;
    long_candidate.summary.distance_m += 160.0;
    let dec = or_trip.evaluate_reroute(&pkg, long_candidate, 5_000);
    assert!(matches!(dec, RerouteDecision::Offered(_)));
    let or_cue = or_trip.state().cues.iter().find(|c| c.kind == CueKind::OffRoute).expect("off route cue");
    assert_eq!(or_cue.haptic, Some(Haptic::OffRoute));
    assert_eq!(serde_json::to_value(or_cue).unwrap()["haptic"], json!("off_route"));

    // 7. SlightLeft and SlightRight also map to Haptic::TurnLeft and Haptic::TurnRight.
    let mut sg = GraphAuthor::new();
    sg.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    sg.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    sg.node(3, 34.14, 14.14, LEVEL_1F, "walk"); // +45 deg left -> SlightLeft
    sg.node(4, 54.14, 14.14, LEVEL_1F, "walk"); // -45 deg right -> SlightRight
                                                // Side branches make nodes 2 and 3 genuine degree-3 junctions so SlightLeft/SlightRight are emitted.
    sg.node(5, 35.0, 0.0, LEVEL_1F, "walk");
    sg.node(6, 44.14, 24.14, LEVEL_1F, "walk");
    sg.edge(1, 2, json!({}));
    sg.edge(2, 3, json!({}));
    sg.edge(3, 4, json!({}));
    sg.edge(2, 5, json!({}));
    sg.edge(3, 6, json!({}));
    let mut slight_fixture = demo_station(&DemoOptions::v1_1());
    slight_fixture.graph = sg.graph("1.1");
    slight_fixture.pois = json!({ "pois": [] });
    slight_fixture.manifest.as_object_mut().unwrap().remove("portals");
    let slight_pkg = open(&slight_fixture);
    let sf1 = slight_pkg.levels().index_of(LEVEL_1F.0).unwrap();
    let slight_guided = guide(&slight_pkg, 1, 4, Profile::Fastest);
    let sl_step = slight_guided.steps.iter().position(|s| s.maneuver == knz_core::guidance::Maneuver::SlightLeft).expect("SlightLeft step") as u32;
    let sr_step = slight_guided.steps.iter().position(|s| s.maneuver == knz_core::guidance::Maneuver::SlightRight).expect("SlightRight step") as u32;
    let mut slight_trip = Trip::start(&slight_pkg, slight_guided, TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);
    let st_sl = slight_trip.on_estimate(&slight_pkg, &make_fix(1, 10_000, [15.0, 0.0, 0.0], sf1, 1.5, 1, None)).clone();
    let sl_cue = st_sl.cues.iter().find(|c| c.kind == CueKind::Imminent && c.step_index == Some(sl_step)).expect("slight left cue");
    assert_eq!(sl_cue.haptic, Some(Haptic::TurnLeft));
    let st_sr = slight_trip.on_estimate(&slight_pkg, &make_fix(2, 20_000, [30.6, 10.6, 0.0], sf1, 1.5, 2, None)).clone();
    let sr_cue = st_sr.cues.iter().find(|c| c.kind == CueKind::Imminent && c.step_index == Some(sr_step)).expect("slight right cue");
    assert_eq!(sr_cue.haptic, Some(Haptic::TurnRight));
}

#[test]
fn the_strip_puts_each_connector_on_the_floor_it_leaves() {
    use ConnectorKind::{Elevator, Escalator, Stairs};
    const ANNEX: (&str, f64) = ("level-1f-annex", 1.0);

    // One corridor, 10 m between nodes; a connector joins each node to the next where one is named.
    let check = |stops: &[((&str, f64), Option<&str>)], want: &[(&str, Option<ConnectorKind>)]| {
        let mut g = GraphAuthor::new();
        for (i, &(level, _)) in stops.iter().enumerate() {
            g.node(i as u64 + 1, i as f64 * 10.0, 0.0, level, "walk");
        }
        for (i, &(_, connector)) in stops[..stops.len() - 1].iter().enumerate() {
            let edge = connector.map_or(json!({}), |kind| json!({ "connector": kind, "asset_id": format!("c-{i}") }));
            g.edge(i as u64 + 1, i as u64 + 2, edge);
        }
        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.graph = g.graph("1.1");
        fixture.pois = json!({ "pois": [] });
        fixture.manifest.as_object_mut().unwrap().remove("portals");
        let pkg = open(&fixture);
        let trip = Trip::start(&pkg, guide(&pkg, 1, stops.len() as u32, Profile::Fastest), TripOptions::default(), 0);
        let strip = &trip.state().hud.strip;
        assert_eq!(strip.iter().map(|s| (&*s.short_name, s.connector)).collect::<Vec<_>>(), want);
        assert!((strip.iter().map(|s| s.share).sum::<f32>() - 1.0).abs() < 1e-5, "{strip:?}");
    };

    // The route ends where the lift lets out: that floor is there, with nothing to walk on it.
    check(&[(LEVEL_1F, None), (LEVEL_1F, Some("elevator")), (LEVEL_2F, None)], &[("1F", Some(Elevator)), ("2F", None)]);

    // Stairs between two levels of 1F don't leave it. The lift after them does.
    check(
        &[(LEVEL_1F, None), (LEVEL_1F, Some("stairs")), (ANNEX, None), (ANNEX, Some("elevator")), (LEVEL_2F, None), (LEVEL_2F, None)],
        &[("1F", Some(Elevator)), ("2F", None)],
    );

    // Two escalators in a row are one transition, and pass 1F.
    check(
        &[(LEVEL_B1, Some("escalator")), (LEVEL_1F, Some("escalator")), (LEVEL_2F, None), (LEVEL_2F, Some("elevator")), (LEVEL_1F, None), (LEVEL_1F, None)],
        &[("B1F", Some(Escalator)), ("1F", None), ("2F", Some(Elevator)), ("1F", None)],
    );

    // Back on its first floor, the route leaves it again another way.
    check(
        &[
            (LEVEL_1F, None),
            (LEVEL_1F, Some("stairs")),
            (LEVEL_B1, None),
            (LEVEL_B1, Some("elevator")),
            (LEVEL_1F, None),
            (LEVEL_1F, Some("escalator")),
            (LEVEL_2F, None),
        ],
        &[("1F", Some(Stairs)), ("B1F", Some(Elevator)), ("1F", Some(Escalator)), ("2F", None)],
    );
}

#[test]
fn a_blocked_trip_follows_no_route_until_one_replaces_it() {
    let pkg = demo();
    let guided = guide(&pkg, 100, 204, Profile::StepFree);
    let opts =
        TripOptions { mode: NavMode::Demo, locale: Locale::En, voice: VoiceMode::Full, profile: Profile::StepFree, prefer_indoor: false, demo_speed: 4.0 };
    let mut trip = Trip::start(&pkg, guided.clone(), opts, 0);
    trip.tick(&pkg, 2_000);
    let destination = trip.route().destination;

    let blocked = trip.block(&pkg, true, 3_000).clone();
    assert_eq!(blocked.phase, TripPhase::Blocked { step_free: true });
    assert_eq!(blocked.prompt, Some(Prompt::StepFreeBlocked));
    assert_eq!(blocked.cues.iter().map(|c| c.kind).collect::<Vec<_>>(), [CueKind::StepFreeBlocked]);
    assert_eq!(blocked.cues[0].haptic, Some(Haptic::StepFreeBlocked));
    assert_eq!(blocked.banner.glyph, Glyph::Warning);
    assert_eq!(blocked.banner.tone, Tone::Attention);
    assert!(blocked.banner.lookahead.is_none() && blocked.banner.anchors == [None, None]);
    assert!(blocked.transition.is_none() && blocked.arrival.is_none());
    assert!(blocked.hud.strip.is_empty() && blocked.hud.remaining_m == 0.0 && blocked.step_count == 0);
    let view = trip.nav_view();
    assert!(view.active && view.stage == knz_nav::types::nav_stage::BLOCKED && view.camera_intent == camera_intent::FREE);
    let json = serde_json::to_value(&blocked).unwrap();
    assert_eq!(json["phase"], json!({ "kind": "blocked", "step_free": true }));

    // The demo pacer no longer walks the withdrawn route, and nothing it announced fires again.
    for k in 1..=60 {
        let state = trip.tick(&pkg, 3_000 + k * 500);
        assert!(state.cues.is_empty(), "{:?}", state.cues);
        assert!(matches!(state.phase, TripPhase::Blocked { .. }));
    }
    // Fixes move the traveller but never along the old route.
    let level = pkg.levels().index_of(LEVEL_1F.0).unwrap();
    let fix = make_fix(1, 40_000, [60.0, 0.0, 0.0], level, 3.0, 103, None);
    let state = trip.on_estimate(&pkg, &fix).clone();
    assert!(state.cues.is_empty() && matches!(state.phase, TripPhase::Blocked { .. }));
    assert_eq!(trip.nav_view().matched_xyz, [60.0, 0.0, 0.0]);
    assert_eq!(trip.current_origin_node(&pkg), pkg.graph().node_index(103));
    assert!(matches!(trip.command(&pkg, TripCommand::NextStep, 41_000), Err(NavError::InvalidState(_))));
    assert_eq!(trip.route().destination, destination);

    // A route that opens replaces the block.
    let detour = guide(&pkg, 103, 204, Profile::StepFree);
    let resumed = trip.replace_route(&pkg, detour, knz_nav::RerouteReason::Detour, 42_000).clone();
    assert!(matches!(resumed.phase, TripPhase::Guiding { .. }));
    assert!(resumed.prompt.is_none());
    assert!(resumed.step_count > 0 && resumed.hud.remaining_m > 0.0);
    assert_eq!(resumed.cues.iter().map(|c| c.kind).collect::<Vec<_>>(), [CueKind::RouteUpdated]);

    // A route cut for any profile says so without naming step-free.
    let mut trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, profile: Profile::Fastest, ..TripOptions::default() }, 0);
    let no_route = trip.block(&pkg, false, 1_000).clone();
    assert_eq!(no_route.prompt, Some(Prompt::NoRoute));
    assert_eq!(no_route.cues[0].haptic, Some(Haptic::Warning));
    assert!(no_route.banner.primary.text.contains("closed"), "{:?}", no_route.banner.primary);
}

fn three_floor_elevator_station(anchor_elev_m: f64) -> Arc<LoadedPackage> {
    use knz_core::testkit::{fake_glb, ANCHOR};

    let l1 = ("level-1f", anchor_elev_m);
    let l2 = ("level-2f", anchor_elev_m + 4.0);
    let l3 = ("level-3f", anchor_elev_m + 8.0);
    let mut g = GraphAuthor::new();
    for (id, x, y, lvl, kind) in [
        (1, 0.0, 0.0, l1, "walk"),
        (2, 15.0, 0.0, l1, "elevator"),
        (3, 15.0, 0.0, l2, "elevator"),
        (4, 30.0, 0.0, l2, "walk"),
        (5, 15.0, 0.0, l3, "elevator"),
        (6, 30.0, 0.0, l3, "walk"),
    ] {
        g.node(id, x, y, lvl, kind);
    }
    g.edge(1, 2, json!({ "width_m": 3.0 }));
    g.edge(2, 3, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-scale" }));
    g.edge(3, 4, json!({ "width_m": 3.0 }));
    g.edge(3, 5, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-scale" }));
    g.edge(5, 6, json!({ "width_m": 3.0 }));

    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "demo-central",
            "name": { "ja": "模擬高さ駅", "en": "Synthetic Height Station" },
            "generated_at": rfc3339(NOW_MS - 86_400_000),
            "generator": { "tool": "kanizu", "version": "0.0.0-test" },
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": anchor_elev_m },
            "frame": "station-local-tp",
            "floors": [
                { "level_id": l1.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": l1.1, "glb_path": "3d/1f.glb" },
                { "level_id": l2.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": l2.1, "glb_path": "3d/2f.glb" },
                { "level_id": l3.0, "ordinal": 2, "short_name": "3F", "name": { "ja": "3F", "en": "3F" }, "z_m": l3.1, "glb_path": "3d/3f.glb" }
            ],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic non-zero anchor height fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/1f.glb".into(), fake_glb(64, 1)), ("3d/2f.glb".into(), fake_glb(64, 2)), ("3d/3f.glb".into(), fake_glb(64, 3))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    open(&fixture)
}

#[test]
fn elevator_ride_down_uses_package_height_scale() {
    for anchor_elev_m in [35.0, 4.0, -10.0] {
        let pkg = three_floor_elevator_station(anchor_elev_m);
        let levels = pkg.levels();
        let f2 = levels.index_of("level-2f").unwrap();
        let guided = guide(&pkg, 4, 1, Profile::StepFree);
        let mut trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

        // Waiting at the 2F lift doors with barometer at 2F package height (4.0 m) must stay Waiting, never Riding.
        let mut wait_fix = make_fix(1, 1_000, [15.5, 0.0, 4.0], f2, 1.5, 3, None);
        wait_fix.motion = MotionState::Stationary;
        wait_fix.speed_mps = Some(0.0);
        wait_fix.baro_altitude_m = Some(4.0);
        let st = trip.on_estimate(&pkg, &wait_fix).clone();
        assert_eq!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::Waiting },
            "anchor_elev_m={anchor_elev_m}: standing at 2F lift must wait, not ride"
        );

        // Halfway down toward 1F (package height 2.0 m) must enter Riding with ~0.5 ride fraction.
        let mut mid_fix = make_fix(2, 4_000, [15.0, 0.0, 2.0], f2, 1.5, 3, None);
        mid_fix.motion = MotionState::Stationary;
        mid_fix.speed_mps = Some(0.0);
        mid_fix.baro_altitude_m = Some(2.0);
        let st = trip.on_estimate(&pkg, &mid_fix).clone();
        assert_eq!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::Riding },
            "anchor_elev_m={anchor_elev_m}: descending baro must enter Riding"
        );
        let frac = trip.nav_view().ride_fraction;
        assert!((frac - 0.5).abs() < 0.05, "anchor_elev_m={anchor_elev_m}: expected ~0.5 ride_fraction, got {frac}");
    }
}

#[test]
fn elevator_ride_up_uses_package_height_scale() {
    for anchor_elev_m in [35.0, 4.0, -10.0] {
        let pkg = three_floor_elevator_station(anchor_elev_m);
        let levels = pkg.levels();
        let f1 = levels.index_of("level-1f").unwrap();
        let guided = guide(&pkg, 1, 4, Profile::StepFree);
        let mut trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

        // Waiting at the 1F lift doors with barometer at 1F package height (0.0 m) must stay Waiting, never Riding.
        let mut wait_fix = make_fix(1, 1_000, [14.5, 0.0, 0.0], f1, 1.5, 2, None);
        wait_fix.motion = MotionState::Stationary;
        wait_fix.speed_mps = Some(0.0);
        wait_fix.baro_altitude_m = Some(0.0);
        let st = trip.on_estimate(&pkg, &wait_fix).clone();
        assert_eq!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::Waiting },
            "anchor_elev_m={anchor_elev_m}: standing at 1F lift must wait, not ride"
        );

        // Halfway up toward 2F (package height 2.0 m) must enter Riding with ~0.5 ride fraction.
        let mut mid_fix = make_fix(2, 4_000, [15.0, 0.0, 2.0], f1, 1.5, 2, None);
        mid_fix.motion = MotionState::Stationary;
        mid_fix.speed_mps = Some(0.0);
        mid_fix.baro_altitude_m = Some(2.0);
        let st = trip.on_estimate(&pkg, &mid_fix).clone();
        assert_eq!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::Riding },
            "anchor_elev_m={anchor_elev_m}: ascending baro must enter Riding"
        );
        let frac = trip.nav_view().ride_fraction;
        assert!((frac - 0.5).abs() < 0.05, "anchor_elev_m={anchor_elev_m}: expected ~0.5 ride_fraction, got {frac}");
    }
}

#[test]
fn elevator_1f_to_3f_does_not_say_stay_on_at_3f() {
    for anchor_elev_m in [35.0, 4.0, -10.0] {
        let pkg = three_floor_elevator_station(anchor_elev_m);
        let levels = pkg.levels();
        let f1 = levels.index_of("level-1f").unwrap();
        let f2 = levels.index_of("level-2f").unwrap();
        let guided = guide(&pkg, 1, 6, Profile::StepFree);
        assert!(
            guided.transitions[0].stop_levels.iter().any(|&s| levels.same_floor(s, f2)),
            "1F->3F elevator transition should record 2F as an intermediate stop"
        );
        let mut trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

        // Approach and board the elevator on 1F (package height 0.0 m).
        let mut wait_fix = make_fix(1, 1_000, [14.5, 0.0, 0.0], f1, 1.5, 2, None);
        wait_fix.motion = MotionState::Stationary;
        wait_fix.speed_mps = Some(0.0);
        wait_fix.baro_altitude_m = Some(0.0);
        trip.on_estimate(&pkg, &wait_fix);

        // Cab begins rising (package height 1.5 m -> Riding).
        let mut rise_fix = make_fix(2, 3_000, [15.0, 0.0, 1.5], f1, 1.5, 2, None);
        rise_fix.motion = MotionState::Riding;
        rise_fix.speed_mps = Some(0.0);
        rise_fix.baro_altitude_m = Some(1.5);
        let st = trip.on_estimate(&pkg, &rise_fix).clone();
        assert_eq!(st.phase, TripPhase::Transition { transition: 0, stage: RideStage::Riding }, "anchor_elev_m={anchor_elev_m}: must enter Riding");

        // Pausing at the real intermediate stop 2F (package height 4.0 m) triggers WrongStop.
        let mut at_2f = make_fix(3, 5_000, [15.0, 0.0, 4.0], f1, 1.5, 2, None);
        at_2f.motion = MotionState::Stationary;
        at_2f.speed_mps = Some(0.0);
        at_2f.baro_altitude_m = Some(4.0);
        let st = trip.on_estimate(&pkg, &at_2f).clone();
        assert_eq!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::WrongStop },
            "anchor_elev_m={anchor_elev_m}: stopping at intermediate 2F must trigger WrongStop"
        );

        // Cab resumes rising past 2F (package height 6.0 m -> back to Riding).
        let mut resume_fix = make_fix(4, 7_000, [15.0, 0.0, 6.0], f1, 1.5, 2, None);
        resume_fix.motion = MotionState::Riding;
        resume_fix.speed_mps = Some(0.0);
        resume_fix.baro_altitude_m = Some(6.0);
        let st = trip.on_estimate(&pkg, &resume_fix).clone();
        assert_eq!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::Riding },
            "anchor_elev_m={anchor_elev_m}: resuming past 2F must return to Riding"
        );

        // Cab stops at the true destination 3F (package height 8.0 m) while floor lock is still on 1F.
        // At anchor_elev_m = 4.0, datum 2F z_m is also 8.0 m, so a datum/package mix wrongly says "stay on".
        let mut at_3f = make_fix(5, 9_000, [15.0, 0.0, 8.0], f1, 1.5, 2, None);
        at_3f.motion = MotionState::Stationary;
        at_3f.speed_mps = Some(0.0);
        at_3f.baro_altitude_m = Some(8.0);
        let st = trip.on_estimate(&pkg, &at_3f).clone();
        assert_ne!(
            st.phase,
            TripPhase::Transition { transition: 0, stage: RideStage::WrongStop },
            "anchor_elev_m={anchor_elev_m}: arriving at 3F must not trigger WrongStop"
        );
        assert!(!st.cues.iter().any(|c| c.kind == CueKind::WrongStop), "anchor_elev_m={anchor_elev_m}: arriving at 3F must not emit WrongStop cue");
    }
}
