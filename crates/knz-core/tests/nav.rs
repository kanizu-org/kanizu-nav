//! Comprehensive tests for `knz_core::nav::Trip`, `GuidedRoute.transitions`,
//! step-summed ETA, hysteresis, elevator `Waiting`/`WrongStop`, destination-edge
//! arrival guard, `Orient` wrong-way detection, demo pacing, and cue invariants.
//! All inputs are synthetic.

mod common;

use std::sync::Arc;
use std::time::Instant;

use common::{demo, expect_route, fresh_session, open, request};
use knz_core::guidance::tracker::{Observation, RouteTracker, TrackerConfig};
use knz_core::guidance::{GuidedRoute, Labels, VerticalDirection};
use knz_core::nav::{
    camera_intent, Confidence, Cue, CueKind, EstimateTier, Glyph, MotionState, NavError, NavMode, PositionEstimateView, Prompt, RerouteDecision, RideStage,
    Tone, Trip, TripCommand, TripConfig, TripOptions, TripPhase, VoiceMode,
};
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::Locale;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{ConnectorKind, DoorSide};
use knz_core::routing::{Profile, RouteRequest};
use knz_core::testkit::{demo_station, random_station, DemoOptions, GraphAuthor, Rng, LEVEL_1F, LEVEL_2F, LEVEL_B1, NOW_MS};
use serde_json::json;

fn guide(pkg: &Arc<LoadedPackage>, from: u32, to: u32, profile: Profile) -> GuidedRoute {
    let mut session = fresh_session(pkg);
    let route = expect_route(session.route(&request(pkg, from, to, profile), NOW_MS).unwrap());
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
        node_id,
        edge_id,
        baro_altitude_m: Some(xyz[2]),
        baro_quarantined: false,
        baro_transition_confirmed: false,
        radio_accepted: true,
        flags: 0,
    }
}

#[test]
fn step_summed_eta_does_not_smear_elevator_wait_across_walking_metres() {
    let pkg = demo();
    let levels = pkg.levels();
    let f1 = levels.index_of("level-1f").unwrap();
    // 100 -> 241 (StepFree): 40 m walk (32 s) + 25 m walk (20 s) + 5 m elevator (35 s incl. 30 s wait)
    // + 25 m walk (20 s) + 8 m gate (~11.4 s) + 12 m walk (~9.6 s).
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let total_s = guided.summary.duration_s;
    let total_m = guided.summary.distance_m;
    let mut tracker = RouteTracker::new(TrackerConfig::default());

    // Walk 20 m along step 1 (40 m walking leg = 32 s, so walking 20 m consumes exactly 16 s).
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
fn guided_route_transitions_union_chained_escalators_and_preserve_elevator_door_hint() {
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
    assert_eq!((tr.from_short_name.as_str(), tr.to_short_name.as_str()), ("B1F", "2F"));
    assert_eq!(tr.stops, ["B1F", "1F", "2F"]);
    assert!(tr.start_m > 19.0 && tr.end_m > tr.start_m + 15.0);
    // Escalators run straight east (+x) -> compass bearing 90 deg.
    assert!((tr.exit_bearing_deg.unwrap() - 90.0).abs() < 1.0, "exit_bearing={:?}", tr.exit_bearing_deg);

    // 2. Elevator with door_hint preserved and exit_bearing derived from approach + door_hint.exit.
    let demo_pkg = demo();
    let ev_guided = guide(&demo_pkg, 100, 241, Profile::StepFree);
    assert_eq!(ev_guided.transitions.len(), 1);
    let ev_tr = &ev_guided.transitions[0];
    assert_eq!(ev_tr.kind, ConnectorKind::Elevator);
    assert_eq!(ev_tr.asset_ids, ["ev-a"]);
    let hint = ev_tr.door_hint.expect("elevator door_hint preserved");
    assert_eq!(hint.entry, Some(DoorSide::Front));
    assert_eq!(hint.exit, Some(DoorSide::Rear));
    // Approach into ev-a is north (0 deg); Rear exit continues north (0 deg).
    assert!(ev_tr.exit_bearing_deg.unwrap().abs() < 1.0 || (ev_tr.exit_bearing_deg.unwrap() - 360.0).abs() < 1.0);
    assert_eq!(ev_tr.stops, ["1F", "2F"]);
    assert!((ev_tr.boarding_s - 30.0).abs() < 1e-3);
}

#[test]
fn clean_walk_emits_exact_maneuver_cues_compact_json_and_arrives_once() {
    let pkg = demo();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let opts =
        TripOptions { mode: NavMode::Demo, locale: Locale::En, voice: VoiceMode::Full, profile: Profile::StepFree, prefer_indoor: false, demo_speed: 1.0 };
    let mut trip = Trip::start(&pkg, guided.clone(), opts, 0);

    // Compact NavState JSON <= 2 KB.
    let initial_json = serde_json::to_string(trip.state()).unwrap();
    assert!(initial_json.len() <= 2048, "NavState JSON is {} bytes (> 2048)", initial_json.len());
    assert!(!initial_json.contains("\"points\""), "NavState must not contain full polyline");

    let mut all_cues: Vec<Cue> = Vec::new();
    let mut saw_waiting = false;
    let mut saw_riding = false;
    let mut saw_orient = false;
    let mut saw_arriving = false;
    let mut max_json_bytes = initial_json.len();

    // Advance Demo pacer in 500 ms ticks until arrival (total ~128 s).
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

    // Verify cue_seq monotonicity and exact maneuver cue deduplication.
    for w in all_cues.windows(2) {
        assert!(w[1].cue_seq > w[0].cue_seq, "cue_seq must strictly increase");
    }
    let arrived_count = all_cues.iter().filter(|c| c.kind == CueKind::Arrived).count();
    assert_eq!(arrived_count, 1, "Arrived must fire exactly once");

    // Step 2 (TurnLeft) and Step 5 (PassTicketGate): each gets exactly one Prepare and one Imminent in order.
    for step_idx in [2u32, 5u32] {
        let prep: Vec<_> = all_cues.iter().filter(|c| c.kind == CueKind::Prepare && c.step_index == Some(step_idx)).collect();
        let imm: Vec<_> = all_cues.iter().filter(|c| c.kind == CueKind::Imminent && c.step_index == Some(step_idx)).collect();
        assert_eq!(prep.len(), 1, "step {step_idx} should emit exactly 1 Prepare");
        assert_eq!(imm.len(), 1, "step {step_idx} should emit exactly 1 Imminent");
        assert!(prep[0].cue_seq < imm[0].cue_seq, "Prepare must precede Imminent for step {step_idx}");
        assert!(prep[0].expires_at_m.is_some() && imm[0].expires_at_m.is_some());
    }

    // Extra ticks after Arrived emit zero extra Arrived cues.
    let extra = trip.tick(&pkg, 200_000);
    assert!(extra.cues.is_empty());
}

#[test]
fn elevator_waiting_and_wrong_stop_alert_fire_cleanly() {
    let pkg = demo();
    let levels = pkg.levels();
    let (b1, f1, f2) = (levels.index_of("level-b1f").unwrap(), levels.index_of("level-1f").unwrap(), levels.index_of("level-2f").unwrap());
    // Route from 2F platform (241) down to B1F (305) via ev-a (stops: 2F -> 1F -> B1F).
    let guided = guide(&pkg, 241, 305, Profile::StepFree);
    assert_eq!(guided.transitions.len(), 1);
    assert_eq!(guided.transitions[0].stops, ["2F", "1F", "B1F"]);

    let opts = TripOptions { mode: NavMode::Live, locale: Locale::En, voice: VoiceMode::Alerts, profile: Profile::StepFree, ..TripOptions::default() };
    let mut trip = Trip::start(&pkg, guided.clone(), opts, 0);

    // Approach elevator mouth at (40, 25, 5.0) on 2F, then wait stationary there.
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

    // Wait 95 s with periodic stationary fixes under StepFree: must NOT suggest stairs/escalator (ADR-05)!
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

    // Cab stops on intermediate floor 1F (z = 0.0) -> WrongStop!
    fix = make_fix(31, 100_000, [40.0, 25.0, 0.0], f1, 1.5, 110, None);
    fix.baro_altitude_m = Some(0.0);
    fix.baro_transition_confirmed = true;
    fix.motion = MotionState::Stationary;
    let st = trip.on_estimate(&pkg, &fix);
    assert!(matches!(st.phase, TripPhase::Transition { stage: RideStage::WrongStop, .. }));
    assert_eq!(st.banner.tone, Tone::Attention);
    assert!(st.banner.primary.text.contains("1F") && st.banner.primary.text.contains("B1F"), "banner: {}", st.banner.primary.text);
    assert!(st.cues.iter().any(|c| c.kind == CueKind::WrongStop));
    assert!(!trip.reroute_needed(), "never reroute during WrongStop/Riding");

    // Cab continues descending to B1F (z = -5.0) -> Alight!
    fix = make_fix(32, 105_000, [40.0, 25.0, -5.0], b1, 1.5, 310, None);
    fix.baro_altitude_m = Some(-5.0);
    fix.baro_transition_confirmed = true;
    let st = trip.on_estimate(&pkg, &fix);
    assert!(matches!(st.phase, TripPhase::Transition { stage: RideStage::Alight, .. }));
    assert!(st.cues.iter().any(|c| c.kind == CueKind::Alight));
}

#[test]
fn destination_edge_arrival_guard_blocks_parallel_corridor_and_allows_confirm_arrival() {
    // Two parallel corridors 4 m apart:
    // Corridor A (route): node 1 (0, 0) -> node 2 (30, 0) [edge 10]
    // Corridor B (parallel): node 3 (0, 4) -> node 4 (30, 4) [edge 11], linked at x = 0.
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

    // Traveller is on the parallel corridor 3.8 m laterally away from destination (within 4 m radius!),
    // but on `parallel_edge_id`, NOT `dest_edge_id`: MUST NOT trigger Arrived!
    let parallel_fix = make_fix(1, 1_000, [29.5, 3.8, 0.0], f1, 4.0, 4, Some(parallel_edge_id));
    let st = trip.on_estimate(&pkg, &parallel_fix);
    assert!(!matches!(st.phase, TripPhase::Arrived), "parallel corridor 4 m away must NOT trigger premature arrival");

    // Once on the destination's own edge within arrival radius -> Arrived!
    let on_dest_fix = make_fix(2, 2_000, [28.0, 0.2, 0.0], f1, 2.0, 2, Some(dest_edge_id));
    let st = trip.on_estimate(&pkg, &on_dest_fix);
    assert!(matches!(st.phase, TripPhase::Arrived));
    assert!(st.cues.iter().any(|c| c.kind == CueKind::Arrived));

    // ConfirmArrival works explicitly even if still on the parallel corridor.
    let guided2 = guide(&pkg, 1, 2, Profile::Fastest);
    let mut trip2 = Trip::start(&pkg, guided2, TripOptions::default(), 0);
    trip2.on_estimate(&pkg, &parallel_fix);
    assert!(!matches!(trip2.state().phase, TripPhase::Arrived));
    let confirmed = trip2.command(&pkg, TripCommand::ConfirmArrival, 3_000).unwrap();
    assert!(matches!(confirmed.phase, TripPhase::Arrived));
}

#[test]
fn orient_detects_wrong_way_and_suppresses_reroute_during_riding_and_orient() {
    let pkg = demo();
    let levels = pkg.levels();
    let (f1, f2) = (levels.index_of("level-1f").unwrap(), levels.index_of("level-2f").unwrap());
    // 103 -> 203 via esc-1 (130 -> 230, then south to 203).
    // Wait: 103 (60,0) -> 130 (60,5) -> esc-1 -> 230 (60,15) -> 203 (60,0) (south!).
    let guided = guide(&pkg, 103, 203, Profile::Fastest);
    assert_eq!(guided.transitions.len(), 1);
    let mut trip = Trip::start(&pkg, guided, TripOptions { locale: Locale::En, ..TripOptions::default() }, 0);

    // Enter escalator -> Riding.
    let mut fix = make_fix(1, 1_000, [60.0, 6.0, 1.0], f1, 1.5, 130, None);
    fix.baro_altitude_m = Some(1.0);
    trip.on_estimate(&pkg, &fix);
    assert!(matches!(trip.state().phase, TripPhase::Transition { stage: RideStage::Riding, .. }));

    // Even wild off-route drift during Riding must NEVER request a reroute.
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
    assert!(!trip.reroute_needed(), "never reroute during Orient");
}

#[test]
fn time_and_distance_off_route_hysteresis_and_cost_aware_reroute_policy() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let mut trip = Trip::start(&pkg, guided, TripOptions { profile: Profile::StepFree, ..TripOptions::default() }, 0);

    // On-route seed at (10, 0).
    trip.on_estimate(&pkg, &make_fix(1, 1_000, [10.0, 0.0, 0.0], f1, 2.0, 100, None));

    // High-rate off-route fixes for 1 s (10 fixes at 10 Hz, 15 m off-route, stationary): must NOT trigger!
    for k in 0..10 {
        trip.on_estimate(&pkg, &make_fix(2 + k, 2_000 + k as i64 * 100, [10.0, -15.0, 0.0], f1, 2.0, 100, None));
        assert!(!trip.reroute_needed(), "10 Hz burst < 4 s must not trigger off-route");
    }

    // Stationary off-route for 6 s (< 6 m moved since first drift): still must NOT trigger!
    trip.on_estimate(&pkg, &make_fix(20, 8_000, [11.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(!trip.reroute_needed(), "stationary off-route (< 6 m moved) must not trigger");

    // Now move >= 6 m while staying off-route past 4 s -> triggers reroute_needed!
    trip.on_estimate(&pkg, &make_fix(21, 9_000, [18.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(trip.reroute_needed(), "time >= 4 s AND moved >= 6 m must trigger reroute_needed");

    // Case 1: Cheap detour (same gate, within +20% and +45 s) -> silent auto-reroute.
    let cheap = guide(&pkg, 101, 241, Profile::StepFree);
    let dec = trip.evaluate_reroute(&pkg, cheap, 9_000);
    assert_eq!(dec, RerouteDecision::AppliedSilent);
    assert!(trip.state().cues.iter().any(|c| c.kind == CueKind::RouteUpdated));

    // Case 2: Fare-gate-changing detour -> MUST offer explicitly (never silent!).
    // Re-trigger off-route after spacing (> 8 s).
    trip.on_estimate(&pkg, &make_fix(30, 20_000, [10.0, -15.0, 0.0], f1, 2.0, 100, None));
    trip.on_estimate(&pkg, &make_fix(31, 25_000, [20.0, -15.0, 0.0], f1, 2.0, 100, None));
    assert!(trip.reroute_needed());
    // Candidate route ending at 201 (0 fare gates) vs current route (1 fare gate) -> fare_gate_change = true!
    let gate_changed = guide(&pkg, 101, 201, Profile::StepFree);
    let dec = trip.evaluate_reroute(&pkg, gate_changed, 25_000);
    match dec {
        RerouteDecision::Offered(offer) => {
            assert!(offer.fare_gate_change, "fare gate change must force explicit offer");
            assert!(matches!(trip.state().phase, TripPhase::OffRoute { offer: Some(_) }));
            assert!(trip.state().cues.iter().any(|c| c.kind == CueKind::OffRoute));
        }
        other => panic!("expected explicit Offered, got {other:?}"),
    }
}

#[test]
fn fix_blackout_switches_to_step_through_and_undo_end_works_within_five_seconds() {
    let pkg = demo();
    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let guided = guide(&pkg, 100, 241, Profile::StepFree);
    let mut trip = Trip::start(&pkg, guided, TripOptions::default(), 0);

    // Start with a good fix at t = 1 s.
    trip.on_estimate(&pkg, &make_fix(1, 1_000, [5.0, 0.0, 0.0], f1, 2.0, 100, None));
    assert_eq!(trip.state().confidence, Confidence::High);
    assert_eq!(trip.state().mode, NavMode::Live);

    // 20 s blackout with 1 s ticks: reaches Confidence::None, Mode::StepThrough, <= 1 cue in window.
    let mut blackout_cues = 0usize;
    for s in 2..=22 {
        let st = trip.tick(&pkg, s * 1_000);
        blackout_cues += st.cues.len();
    }
    assert_eq!(trip.state().confidence, Confidence::None);
    assert_eq!(trip.state().mode, NavMode::StepThrough);
    assert!(blackout_cues <= 1, "at most 1 cue in 20 s blackout, got {blackout_cues}");

    // End + UndoEnd within 5 s restores previous phase; after 5 s returns UndoExpired.
    let ended = trip.command(&pkg, TripCommand::End, 25_000).unwrap();
    assert!(matches!(ended.phase, TripPhase::Ended));
    assert_eq!(ended.undo_end_until_ms, Some(30_000));
    let undone = trip.command(&pkg, TripCommand::UndoEnd, 29_500).unwrap();
    assert!(!matches!(undone.phase, TripPhase::Ended));

    trip.command(&pkg, TripCommand::End, 31_000).unwrap();
    let expired = trip.command(&pkg, TripCommand::UndoEnd, 36_500).unwrap_err();
    assert_eq!(expired, NavError::UndoExpired);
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
    // 6-storey 40x30 grid station (~7,200 nodes) matching pkg-D scale.
    let pkg = open(&random_station(42, 6, 40, 30));
    let graph = pkg.graph();
    let levels = pkg.levels();
    let mut session = knz_core::NavSession::new(pkg.clone());

    // Find a long multi-floor route.
    let mut best_route = None;
    let mut rng = Rng::new(77);
    for _ in 0..80 {
        let a = rng.below(graph.node_count() as u64) as u32;
        let b = rng.below(graph.node_count() as u64) as u32;
        if levels.same_floor(graph.node_level(a), graph.node_level(b)) {
            continue;
        }
        if let Ok(knz_core::RouteOutcome::Route(r)) = session.route(&RouteRequest::new(a, b, Profile::Fastest), NOW_MS) {
            if best_route.as_ref().is_none_or(|prev: &knz_core::routing::Route| r.hops.len() > prev.hops.len()) {
                best_route = Some(r);
            }
        }
    }
    let route = best_route.expect("multi-floor route on 6-storey grid");
    let guided = session.guide(&route, &Labels::default());
    let mut trip = Trip::start(&pkg, guided.clone(), TripOptions::default(), 0);

    // Warm up and time 200 fixes along the route.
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
    // Debug builds are unoptimized (~5-10x slower than release); assert 150 us in release, generous 1500 us in debug.
    let limit_us = if cfg!(debug_assertions) { 1_500.0 } else { 150.0 };
    assert!(p99 <= limit_us, "Trip::on_estimate p99 {p99:.1} us exceeds {limit_us:.0} us (hops={})", route.hops.len());
}
