//! Tier 0: manual pin, quick-pick, QR / NFC anchors with barometer
//! calibration, and route scrubbing.

use std::sync::Arc;

use knz_core::guidance::Labels;
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
use knz_core::LoadedPackage;
use knz_position::anchors::AnchorMatch;
use knz_position::baro::pressure_at_height;
use knz_position::sim::{self, corridor_a, corridor_b, landing, STAIRS_B1_1F};
use knz_position::{AnchorRegistry, AnchorSpec, BaroSample, EngineConfig, PositionEngine, ScrubTarget, Tier};
use serde_json::json;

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

#[test]
fn scrub_progress_moves_monotonically_without_stalling_or_jumping_across_short_edges() {
    // Multi-hop corridor with short edges (3 m, 6 m, 8 m, plus a 4 m north turn).
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(2, 3.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(3, 9.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(4, 17.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(5, 17.0, 4.0, ("level-1f", 0.0), "walk");
    g.edge(1, 2, json!({ "width_m": 3.0, "indoor": true }));
    g.edge(2, 3, json!({ "width_m": 3.0, "indoor": true }));
    g.edge(3, 4, json!({ "width_m": 3.0, "indoor": true }));
    g.edge(4, 5, json!({ "width_m": 3.0, "indoor": true }));
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-short-scrub",
            "name": { "ja": "模擬短辺", "en": "Simulated Short Edges" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [{ "level_id": "level-1f", "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": 0.0, "glb_path": "3d/0.glb" }],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic short-edge scrub fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/0.glb".into(), fake_glb(64, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = sim::load(&fixture);
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut session = NavSession::new(pkg.clone());
    let from = sim::node(&pkg, 1);
    let to = sim::node(&pkg, 5);
    let RouteOutcome::Route(route) = session.route(&RouteRequest::new(from, to, Profile::Shortest), 0).unwrap() else {
        panic!("expected route");
    };
    let guided = session.guide(&route, &Labels::default());
    let total = *guided.cumulative_m.last().unwrap();
    assert!((total - 21.0).abs() < 1e-3, "expected 3+6+8+4 = 21 m, got {total}");

    let exact_xyz_at = |m: f64| -> [f32; 3] {
        let clamped = m.clamp(0.0, total);
        for i in 1..guided.points.len() {
            if clamped <= guided.cumulative_m[i] || i + 1 == guided.points.len() {
                let span = guided.cumulative_m[i] - guided.cumulative_m[i - 1];
                let u = if span > 0.0 { ((clamped - guided.cumulative_m[i - 1]) / span).clamp(0.0, 1.0) as f32 } else { 1.0 };
                let a = guided.points[i - 1].xyz;
                let b = guided.points[i].xyz;
                return [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
            }
        }
        guided.points.last().unwrap().xyz
    };

    let steps = (total / 0.25).round() as usize;
    let mut prev_xyz: Option<[f32; 3]> = None;
    for k in 0..=steps {
        let m = (k as f64 * 0.25).min(total);
        let est = engine.scrub_route(&mask, &guided, ScrubTarget::ProgressM(m), 1_000 + k as i64 * 100).unwrap();
        let exact = exact_xyz_at(m);
        let err = ((est.xyz[0] - exact[0]).powi(2) + (est.xyz[1] - exact[1]).powi(2) + (est.xyz[2] - exact[2]).powi(2)).sqrt();
        assert!(err < 0.05, "m={m:.2}: est={:?} exact={exact:?} err={err:.4} m", est.xyz);
        assert_eq!(est.hypotheses, 1, "m={m:.2}: scrub must use exact point-mass hypothesis");
        assert!(est.accuracy_m <= 0.6, "m={m:.2}: accuracy_m={}", est.accuracy_m);
        if let Some(prev) = prev_xyz {
            let delta = (est.xyz[0] - prev[0]).hypot(est.xyz[1] - prev[1]);
            assert!((0.15..=0.35).contains(&delta), "m={m:.2}: step delta={delta:.4} m (expected ~0.25 m, no stall or jump)");
        }
        prev_xyz = Some(est.xyz);
    }
}

#[test]
fn quick_picks_falls_back_per_kind_and_deduplicates_by_storey() {
    use knz_position::engine::QuickPickKind;

    let mut g = GraphAuthor::new();
    let lvl_b2 = ("level-b2f", -11.0);
    let lvl_b1 = ("level-b1f", -5.5);
    let lvl_1f = ("level-1f", 0.0);
    // Multiple platform nodes on B2F and B1F, and gate nodes on 1F.
    for i in 0..5u64 {
        g.node(10 + i, i as f64 * 10.0, 0.0, lvl_b2, "platform");
        if i > 0 {
            g.edge(9 + i, 10 + i, json!({}));
        }
    }
    for i in 0..3u64 {
        g.node(20 + i, i as f64 * 10.0, 0.0, lvl_b1, "platform");
        if i > 0 {
            g.edge(19 + i, 20 + i, json!({}));
        }
    }
    g.node(30, 0.0, 0.0, lvl_1f, "gate");
    g.node(31, 10.0, 0.0, lvl_1f, "gate");
    g.edge(30, 31, json!({}));

    let build = |pois: serde_json::Value| {
        let fixture = Fixture {
            manifest: json!({
                "schema_version": "1.1",
                "station_id": "sim-quick-pick-fallback",
                "name": { "ja": "模擬クイック選択", "en": "Simulated Quick Pick" },
                "generated_at": rfc3339(NOW_MS),
                "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
                "frame": "station-local-tp",
                "floors": [
                    { "level_id": lvl_b2.0, "ordinal": -2, "short_name": "B2F", "name": { "ja": "地下2階", "en": "B2F" }, "z_m": lvl_b2.1, "glb_path": "3d/0.glb" },
                    { "level_id": lvl_b1.0, "ordinal": -1, "short_name": "B1F", "name": { "ja": "地下1階", "en": "B1F" }, "z_m": lvl_b1.1, "glb_path": "3d/1.glb" },
                    { "level_id": lvl_1f.0, "ordinal":  0, "short_name": "1F",  "name": { "ja": "1階", "en": "1F" },  "z_m": lvl_1f.1, "glb_path": "3d/2.glb" }
                ],
                "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
                "credits": ["Synthetic quick-pick fallback fixture"],
            }),
            graph: g.graph("1.1"),
            pois: json!({ "schema_version": "1.1", "pois": pois }),
            blobs: vec![("3d/0.glb".into(), fake_glb(64, 0)), ("3d/1.glb".into(), fake_glb(64, 1)), ("3d/2.glb".into(), fake_glb(64, 2))],
            texts: Vec::new(),
            align_store: true,
            write_checksums: true,
            write_content_hash: true,
        };
        let pkg = sim::load(&fixture);
        let mask = GraphOverlayMask::new(pkg.graph());
        let engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        (pkg, mask, engine)
    };

    // Case 1: Only Gate POI exported (zero Platform POIs) → still returns deduplicated Platform picks per storey.
    let gate_poi = g.poi("poi-gate-north", json!({ "ja": "北改札", "en": "North Gate" }), "gate", lvl_1f, (0.0, 0.0), 30);
    let (_, mask, mut engine) = build(json!([gate_poi]));
    let picks = engine.quick_picks();
    let gates: Vec<_> = picks.iter().filter(|p| p.kind == QuickPickKind::Gate).collect();
    let platforms: Vec<_> = picks.iter().filter(|p| p.kind == QuickPickKind::Platform).collect();
    assert_eq!(gates.len(), 1, "expected only the Gate POI, got {gates:?}");
    assert_eq!(gates[0].poi_id.as_deref(), Some("poi-gate-north"));
    assert_eq!(platforms.len(), 2, "expected 1 deduplicated platform pick per storey (B2F & B1F), not 8 raw nodes: {platforms:?}");
    assert!(platforms.iter().all(|p| p.poi_id.is_none()));
    assert!(platforms.iter().any(|p| p.level_id == lvl_b2.0));
    assert!(platforms.iter().any(|p| p.level_id == lvl_b1.0));
    // Picking a fallback platform node cold-starts cleanly on that storey.
    let est = engine.quick_pick(&mask, None, Some(platforms[0].node_id), 1_000).unwrap();
    assert_eq!(est.level_id, platforms[0].level_id);

    // Case 2: Only Platform POI exported (zero Gate POIs) → falls back to deduplicated Gate node.
    let plat_poi = g.poi("poi-plat-1", json!({ "ja": "1番線", "en": "Platform 1" }), "platform", lvl_b2, (0.0, 0.0), 10);
    let (_, _, engine2) = build(json!([plat_poi]));
    let picks2 = engine2.quick_picks();
    let gates2: Vec<_> = picks2.iter().filter(|p| p.kind == QuickPickKind::Gate).collect();
    let platforms2: Vec<_> = picks2.iter().filter(|p| p.kind == QuickPickKind::Platform).collect();
    assert_eq!(platforms2.len(), 1);
    assert_eq!(platforms2[0].poi_id.as_deref(), Some("poi-plat-1"));
    assert_eq!(gates2.len(), 1, "expected 1 deduplicated fallback gate on 1F, got {gates2:?}");
    assert_eq!(gates2[0].poi_id, None);
    assert_eq!(gates2[0].level_id, lvl_1f.0);
}

#[test]
fn scan_anchor_facing_updates_cached_estimate() {
    let (_, mask, mut engine) = setup();
    engine.set_anchor_registry(AnchorRegistry::new(vec![AnchorSpec {
        anchor_id: "QR-FACING".into(),
        node_id: Some(corridor_a(0, 4)),
        facing_deg: Some(90.0),
        ..AnchorSpec::default()
    }]));

    let (_, returned) = engine.scan_anchor_with_level(&mask, "QR-FACING", 10, None, None).unwrap();
    assert_eq!(returned.heading_deg, Some(90.0));
    assert_eq!(engine.estimate().and_then(|e| e.heading_deg), Some(90.0));

    let (_, returned_uri) = engine.scan_anchor_with_level(&mask, "knznav://anchor?anchor=QR-FACING&h=215", 20, None, None).unwrap();
    assert_eq!(returned_uri.heading_deg, Some(215.0));
    assert_eq!(engine.estimate().and_then(|e| e.heading_deg), Some(215.0));
}
