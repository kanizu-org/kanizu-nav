//! Integration tests connecting `knz-position` (`PositionEngine`, `sim.rs`,
//! `PositionEstimate::to_nav_view()`, `PositionEngine::set_floor()`) to
//! `knz-nav::Trip`. All stations and sensor streams are synthetic.

use knz_core::guidance::Labels;
use knz_core::routing::graph::ConnectorKind;
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::NOW_MS;
use knz_nav::{estimate_flag, EstimateTier, NavMode, RideStage, Trip, TripOptions, TripPhase};
use knz_position::sim::{beacon_grid, corridor_a, landing, load, node, synthetic_station, ScenarioBuilder, SimConfig, SimEvent, EV_MAIN};
use knz_position::{BaroSample, EngineConfig, PositionEngine};

#[test]
fn position_estimate_to_nav_view_preserves_telemetry_and_set_floor_locks_storey() {
    let pkg = load(&synthetic_station());
    let session = NavSession::new(pkg.clone());
    let mask = session.mask();
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());

    let start = node(&pkg, corridor_a(0, 2)); // B2F (20, 0)
    let est = engine.pin_node(mask, start, 1_000);
    let view = est.to_nav_view();
    assert_eq!(view.seq, est.seq);
    assert_eq!(view.timestamp_ms, 1_000);
    assert_eq!(view.tier, EstimateTier::Manual);
    assert_eq!(view.xyz, est.xyz);
    assert_eq!(view.level, est.level);
    assert!(view.floor_locked);
    assert_ne!(view.flags & estimate_flag::TIER0, 0);
    assert_ne!(view.flags & estimate_flag::FLOOR_LOCKED, 0);

    // Confirm a different floor via set_floor: horizontal xy stays near (20, 0), floor moves to 1F.
    let locked = engine.set_floor(mask, "level-1f", 2_000, Some(1_008.0)).expect("set_floor succeeds");
    assert_eq!(locked.level_id, "level-1f");
    assert!(locked.floor_locked);
    assert!((locked.xyz[0] - 20.0).abs() < 2.0);
    let after_baro = engine.on_barometer(mask, BaroSample { timestamp_ms: 2_100, pressure_hpa: 1_008.0 }).expect("baro estimate");
    let view2 = after_baro.to_nav_view();
    assert_eq!(view2.level, pkg.levels().index_of("level-1f"));
    assert!(view2.baro_altitude_m.is_some());
    assert_ne!(view2.flags & estimate_flag::HAS_BARO, 0);
}

#[test]
fn platform_walk_with_ten_piston_waves_causes_zero_floor_changes_in_nav_state() {
    let pkg = load(&synthetic_station());
    let mut session = NavSession::new(pkg.clone());
    let start = node(&pkg, corridor_a(0, 0));
    let dest = node(&pkg, corridor_a(0, 10));
    let RouteOutcome::Route(route) = session.route(&RouteRequest::new(start, dest, Profile::Fastest), NOW_MS).unwrap() else {
        panic!("expected platform route");
    };
    let guided = session.guide(&route, &Labels::default());

    let beacons = beacon_grid(&pkg);
    let mut sb = ScenarioBuilder::new(&pkg, SimConfig { seed: 11, ..SimConfig::default() }, start);
    let ids: Vec<u32> = (1..=10).map(|i| corridor_a(0, i)).collect();
    sb.walk_ids(&ids);
    let injected = sb.trains(2_000, sb.now_ms(), 6_000);
    assert!(injected >= 10, "expected >= 10 piston waves, got {injected}");
    sb.ble_scans(&beacons, 2_000, sb.now_ms(), 3_000, 2.0);
    let scenario = sb.finish();

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.set_ble_beacons(&beacons);
    let mask = session.mask();
    let (_, init) = engine.scan_anchor(mask, &format!("node:{}", corridor_a(0, 0)), 0, Some(scenario.start_hpa)).unwrap();
    let mut trip = Trip::start(&pkg, guided, TripOptions { mode: NavMode::Live, ..TripOptions::default() }, 0);
    trip.on_estimate(&pkg, &init.to_nav_view());
    let b2f = pkg.levels().index_of("level-b2f").unwrap();

    for ev in &scenario.events {
        let est = match ev {
            SimEvent::Baro(b) => engine.on_barometer(mask, *b),
            SimEvent::Step(s) => engine.on_step(mask, *s),
            SimEvent::Radio(r) => engine.on_radio(mask, r),
            SimEvent::Ble(b) => engine.on_ble_scan(mask, b),
        };
        if let Some(est) = est {
            let st = trip.on_estimate(&pkg, &est.to_nav_view());
            assert!(!matches!(st.phase, TripPhase::WrongFloor { .. }), "piston wave must not trigger WrongFloor");
            assert_eq!(trip.nav_view().level, Some(b2f), "piston wave must not change active floor");
            assert!(!trip.reroute_needed(), "straight platform walk must not reroute");
        }
    }
    assert!(matches!(trip.state().phase, TripPhase::Arrived), "walk must finish in Arrived, got {:?}", trip.state().phase);
}

#[test]
fn sim_elevator_ride_drives_waiting_riding_alight_and_orient_end_to_end() {
    let pkg = load(&synthetic_station());
    let mut session = NavSession::new(pkg.clone());
    let start = node(&pkg, corridor_a(0, 4)); // B2F (40, 0)
    let dest = node(&pkg, corridor_a(3, 8)); // 2F (80, 0) via ev-main (B2F -> 1F -> 2F)
    let RouteOutcome::Route(route) = session.route(&RouteRequest::new(start, dest, Profile::StepFree), NOW_MS).unwrap() else {
        panic!("expected step-free route");
    };
    let guided = session.guide(&route, &Labels::default());
    assert_eq!(guided.transitions.len(), 1);
    assert_eq!(guided.transitions[0].stop_names(pkg.levels()), ["B2F", "1F", "2F"]);

    let mut sb = ScenarioBuilder::new(&pkg, SimConfig { seed: 23, heading_bias_deg: 15.0, step_length_bias: 0.08, ..SimConfig::default() }, start);
    sb.walk_ids(&[corridor_a(0, 5), corridor_a(0, 6), landing(0, EV_MAIN)]).ride_id(landing(3, EV_MAIN), ConnectorKind::Elevator).walk_ids(&[
        corridor_a(3, 6),
        corridor_a(3, 7),
        corridor_a(3, 8),
    ]);
    let scenario = sb.finish();

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mask = session.mask();
    let (_, init) = engine.scan_anchor(mask, &format!("node:{}", corridor_a(0, 4)), 0, Some(scenario.start_hpa)).unwrap();
    let mut trip = Trip::start(&pkg, guided, TripOptions { mode: NavMode::Live, profile: Profile::StepFree, ..TripOptions::default() }, 0);
    trip.on_estimate(&pkg, &init.to_nav_view());

    let mut saw_transition = false;
    let mut saw_alight_or_orient = false;
    for ev in &scenario.events {
        let est = match ev {
            SimEvent::Baro(b) => engine.on_barometer(mask, *b),
            SimEvent::Step(s) => engine.on_step(mask, *s),
            SimEvent::Radio(r) => engine.on_radio(mask, r),
            SimEvent::Ble(b) => engine.on_ble_scan(mask, b),
        };
        if let Some(est) = est {
            let st = trip.on_estimate(&pkg, &est.to_nav_view());
            if let TripPhase::Transition { stage, .. } = st.phase {
                saw_transition = true;
                if matches!(stage, RideStage::Alight | RideStage::Orient) {
                    saw_alight_or_orient = true;
                }
            }
            assert!(!trip.reroute_needed(), "noisy clean walk with 15 deg heading bias must not trigger reroute");
        }
    }
    assert!(saw_transition, "elevator ride must enter Transition phase");
    assert!(saw_alight_or_orient, "elevator ride must reach Alight/Orient on 2F");
}
