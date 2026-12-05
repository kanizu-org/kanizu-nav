//! Tier 0: manual pin, quick-pick, QR / NFC anchors with barometer
//! calibration, and route scrubbing.

use std::sync::Arc;

use knz_core::guidance::Labels;
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::LoadedPackage;
use knz_position::anchors::AnchorMatch;
use knz_position::baro::pressure_at_height;
use knz_position::sim::{self, corridor_a, corridor_b, landing, STAIRS_B1_1F};
use knz_position::{AnchorRegistry, AnchorSpec, BaroSample, EngineConfig, PositionEngine, ScrubTarget, Tier};

fn setup() -> (Arc<LoadedPackage>, GraphOverlayMask, PositionEngine) {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    (pkg, mask, engine)
}

#[test]
fn nothing_is_estimated_before_a_fix() {
    let (_, mask, mut engine) = setup();
    assert!(engine.on_barometer(&mask, BaroSample { timestamp_ms: 0, pressure_hpa: 1_000.0 }).is_none());
    assert!(engine.estimate().is_none());
}

#[test]
fn manual_pin_snaps_to_the_graph_on_the_chosen_floor() {
    let (pkg, mask, mut engine) = setup();
    let b1f = pkg.levels().index_of(sim::LEVEL_B1F.0).unwrap();
    // Two metres off corridor B on B1F, near x = 50.
    let estimate = engine.pin_point(&mask, [51.0, 18.0], b1f, 1_000).unwrap();
    assert_eq!(estimate.tier, Tier::Manual);
    assert_eq!(estimate.node_id, corridor_b(1, 5));
    assert_eq!(estimate.level_id, sim::LEVEL_B1F.0);
    assert!(estimate.floor_locked && estimate.floor_confidence > 0.99);
    // A finger on a map is good to a few metres.
    assert!(estimate.accuracy_m <= 3.0, "{}", estimate.accuracy_m);
    assert_eq!(engine.pin_point(&mask, [500.0, 500.0], b1f, 1_100).unwrap_err().code(), "no_node_nearby");

    let estimate = engine.pin_node(&mask, sim::node(&pkg, corridor_a(3, 2)), 2_000);
    assert_eq!(estimate.floor_short_name, "2F");
    assert!(estimate.seq > 1);
}

#[test]
fn platform_and_gate_quick_pick() {
    let (pkg, mask, mut engine) = setup();
    let picks = engine.quick_picks();
    let platforms: Vec<_> = picks.iter().filter(|p| matches!(p.kind, knz_position::engine::QuickPickKind::Platform)).collect();
    let gates: Vec<_> = picks.iter().filter(|p| matches!(p.kind, knz_position::engine::QuickPickKind::Gate)).collect();
    assert_eq!((platforms.len(), gates.len()), (2, 1), "{picks:?}");
    let estimate = engine.quick_pick(&mask, Some("poi-gate-main"), None, 5).unwrap();
    assert_eq!(estimate.node_id, corridor_b(1, 6));
    let estimate = engine.quick_pick(&mask, None, Some(platforms[1].node_id), 6).unwrap();
    assert_eq!(estimate.level_id, sim::LEVEL_B2F.0);
    assert_eq!(engine.quick_pick(&mask, Some("poi-nowhere"), None, 7).unwrap_err().code(), "unknown_poi");
    let _ = pkg;
}

#[test]
fn anchor_scan_resolves_every_way_a_sign_can_name_a_place() {
    let (pkg, mask, mut engine) = setup();
    let [lon, lat] = knz_position::radio::to_lon_lat(&pkg, 70.0, 19.0);
    engine.set_anchor_registry(AnchorRegistry::new(vec![
        AnchorSpec { anchor_id: "QR-0001".into(), node_id: Some(corridor_a(0, 4)), facing_deg: Some(90.0), ..AnchorSpec::default() },
        AnchorSpec { anchor_id: "NFC-7".into(), lon: Some(lon), lat: Some(lat), level_id: Some(sim::LEVEL_1F.0.into()), ..AnchorSpec::default() },
        AnchorSpec { anchor_id: "QR-poi".into(), poi_id: Some("poi-info".into()), external_codes: vec!["signage:INFO-1".into()], ..AnchorSpec::default() },
    ]));

    let (resolved, estimate) = engine.scan_anchor(&mask, "QR-0001", 10, None).unwrap();
    assert_eq!((resolved.matched, resolved.node_id), (AnchorMatch::Registry, Some(corridor_a(0, 4))));
    assert_eq!(estimate.tier, Tier::Anchor);
    assert_eq!(estimate.heading_deg, Some(90.0));

    let (_, estimate) = engine.scan_anchor(&mask, "NFC-7", 20, None).unwrap();
    assert_eq!(estimate.node_id, corridor_b(2, 7));
    let (resolved, _) = engine.scan_anchor(&mask, "ext:signage:INFO-1", 30, None).unwrap();
    assert_eq!(resolved.node_id, Some(corridor_b(2, 2)));
    let (resolved, estimate) = engine.scan_anchor(&mask, &format!("node:{}", landing(1, STAIRS_B1_1F)), 40, None).unwrap();
    assert_eq!((resolved.matched, estimate.level_id.as_str()), (AnchorMatch::Node, sim::LEVEL_B1F.0));
    let (resolved, _) = engine.scan_anchor(&mask, "poi:poi-platform-2", 50, None).unwrap();
    assert_eq!(resolved.node_id, Some(corridor_a(0, 9)));

    // A storey-only code keeps the horizontal position and moves the floor.
    let (resolved, estimate) = engine.scan_anchor(&mask, "ext:signage:2F", 60, None).unwrap();
    assert_eq!(resolved.matched, AnchorMatch::FloorCode);
    assert_eq!(estimate.floor_short_name, "2F");
    assert!((estimate.xyz[0] - 90.0).abs() < 0.5, "{:?}", estimate.xyz);

    for bad in ["QR-9999", "node:424242", "ext:signage:9F", "unit:nope"] {
        assert!(engine.scan_anchor(&mask, bad, 70, None).is_err(), "{bad}");
    }

    // The same names printed as sign URIs.
    let (resolved, estimate) = engine.scan_anchor(&mask, "knznav://anchor?anchor=QR-0001&h=180", 80, None).unwrap();
    assert_eq!((resolved.matched, resolved.node_id), (AnchorMatch::Registry, Some(corridor_a(0, 4))));
    assert_eq!(estimate.heading_deg, Some(180.0), "the URI's facing overrides the registry's");
    let (resolved, _) = engine.scan_anchor(&mask, &format!("knznav://anchor?node={}", landing(1, STAIRS_B1_1F)), 90, None).unwrap();
    assert_eq!(resolved.matched, AnchorMatch::Node);
    let (resolved, _) = engine.scan_anchor(&mask, "knznav://anchor?poi=poi-platform-2", 100, None).unwrap();
    assert_eq!(resolved.node_id, Some(corridor_a(0, 9)));
    let (resolved, _) = engine.scan_anchor(&mask, "stanavi://anchor?code=INFO-1&ns=signage", 110, None).unwrap();
    assert_eq!(resolved.node_id, Some(corridor_b(2, 2)));
    let (resolved, estimate) = engine.scan_anchor(&mask, "knznav://anchor?code=signage%3A2F", 120, None).unwrap();
    assert_eq!((resolved.matched, estimate.floor_short_name.as_str()), (AnchorMatch::FloorCode, "2F"));
    assert_eq!(engine.scan_anchor(&mask, "knznav://anchor?node=1&poi=poi-info", 130, None).unwrap_err().code(), "invalid_request");
    assert_eq!(engine.scan_anchor(&mask, "knznav://anchor?unit=nope", 140, None).unwrap_err().code(), "unknown_anchor");
}

#[test]
fn anchor_scan_calibrates_the_barometer_at_the_sign() {
    let (pkg, mask, mut engine) = setup();
    // The phone has been reading ~1000 hPa for a while (weather unknown).
    let ambient = 1_000.0f32;
    for t in 0..30 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t * 100, pressure_hpa: ambient + 0.01 * ((t % 3) as f32 - 1.0) });
    }
    let node = sim::node(&pkg, corridor_a(1, 3));
    let (_, estimate) = engine.scan_anchor(&mask, &format!("node:{}", corridor_a(1, 3)), 3_000, None).unwrap();
    let baro = estimate.baro.expect("barometer telemetry");
    let z = pkg.graph().node_xyz(node)[2];
    assert!((baro.altitude_m.unwrap() - z).abs() < 0.1, "{baro:?} vs {z}");

    // 5.5 m higher a few seconds later reads as 1F, not B1F.
    let up = pressure_at_height(ambient, 5.5);
    let mut last = None;
    for t in 31..120 {
        last = engine.on_barometer(&mask, BaroSample { timestamp_ms: t * 100, pressure_hpa: up });
    }
    let altitude = last.unwrap().baro.unwrap().altitude_m.unwrap();
    assert!((altitude - (z + 5.5)).abs() < 0.3, "{altitude}");

    // An explicit pressure in the scan wins over the filter.
    let (_, estimate) = engine.scan_anchor(&mask, &format!("node:{}", corridor_a(2, 3)), 13_000, Some(990.0)).unwrap();
    assert_eq!(estimate.baro.unwrap().filtered_hpa, 990.0);
}

#[test]
fn a_fix_before_any_barometer_sample_calibrates_on_the_first_one() {
    let (pkg, mask, mut engine) = setup();
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(3, 1)), 0);
    let estimate = engine.on_barometer(&mask, BaroSample { timestamp_ms: 100, pressure_hpa: 1_001.0 }).unwrap();
    assert!((estimate.baro.unwrap().altitude_m.unwrap() - 5.5).abs() < 0.05);
}

#[test]
fn route_progress_scrubbing() {
    let (pkg, mask, mut engine) = setup();
    let mut session = NavSession::new(pkg.clone());
    let from = sim::node(&pkg, corridor_a(0, 2));
    let to = sim::node(&pkg, corridor_b(3, 10));
    let RouteOutcome::Route(route) = session.route(&RouteRequest::new(from, to, Profile::Fastest), 0).unwrap() else { panic!("no route") };
    let guided = session.guide(&route, &Labels::default());
    assert!(guided.steps.len() >= 3);

    for (i, step) in guided.steps.iter().enumerate() {
        let estimate = engine.scrub_route(&mask, &guided, ScrubTarget::Step(i), 100 + i as i64).unwrap();
        assert_eq!(estimate.node_id, step.from_node_id, "step {i}");
        assert_eq!(estimate.tier, Tier::Manual);
    }
    let total = *guided.cumulative_m.last().unwrap();
    let mut previous_level = None;
    for k in 0..=10i32 {
        let m = total * f64::from(k) / 10.0;
        let estimate = engine.scrub_route(&mask, &guided, ScrubTarget::ProgressM(m), 1_000 + i64::from(k)).unwrap();
        // Every scrub position lies on (within snapping of) the route polyline.
        let near = guided.points.iter().any(|p| (p.xyz[0] - estimate.xyz[0]).hypot(p.xyz[1] - estimate.xyz[1]) < 12.0);
        assert!(near, "{m} m → {:?}", estimate.xyz);
        previous_level = Some(estimate.level_id);
    }
    assert_eq!(previous_level.as_deref(), Some(sim::LEVEL_2F.0));
    assert_eq!(engine.scrub_route(&mask, &guided, ScrubTarget::Step(999), 5_000).unwrap_err().code(), "step_out_of_range");
}
