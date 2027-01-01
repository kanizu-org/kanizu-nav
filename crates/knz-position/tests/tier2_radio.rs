//! Tier 2: radio fusion, recovery from PDR drift, and outlier rejection.

use knz_core::routing::overlay::GraphOverlayMask;
use knz_position::radio::{to_lon_lat, AppleIndoorFix, AppleIndoorProvider, GnssFix, GnssProvider, PositioningProvider, RttAccessPoint, RttRange, RttScan};
use knz_position::sim::{self, corridor_a, corridor_b, replay, ReplayMetrics, ScenarioBuilder, SimConfig};
use knz_position::types::RadioVerdict;
use knz_position::{BaroSample, EngineConfig, PositionEngine, RadioObservation, RadioSource};

const F1: usize = 2;

/// 1F: corridor A end to end, across, and back along corridor B, with a
/// PDR that overestimates every step by 35 % and drifts its heading.
fn run_walk(with_ble: bool) -> (ReplayMetrics, PositionEngine, GraphOverlayMask) {
    let pkg = sim::load(&sim::synthetic_station());
    let config = SimConfig { seed: 3, step_length_bias: 0.35, heading_bias_deg: 6.0, heading_noise_deg: 12.0, ..SimConfig::default() };
    let mut b = ScenarioBuilder::new(&pkg, config, sim::node(&pkg, corridor_a(F1, 0)));
    b.wait(3_000);
    let mut ids: Vec<u32> = (1..=12).map(|i| corridor_a(F1, i)).collect();
    ids.extend((0..=12).rev().map(|i| corridor_b(F1, i)));
    b.walk_ids(&ids);
    b.wait(3_000);
    let beacons = sim::beacon_grid(&pkg);
    if with_ble {
        let end = b.now_ms();
        b.ble_scans(&beacons, 30_000, end, 2_000, 3.0);
    }
    let scenario = b.finish();
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    assert_eq!(engine.set_ble_beacons(&beacons), beacons.len());
    let m = replay(&mut engine, &mask, &scenario, 500, |w| w(), |_, _| {});
    eprintln!("ble={with_ble}: rmse {:.2} max {:.2} stride {:.2} stats {:?}", m.rmse_m, m.max_error_m, engine.stride_scale(), engine.stats());
    (m, engine, mask)
}

#[test]
fn ble_recovers_from_pdr_drift() {
    let (dead_reckoning, ..) = run_walk(false);
    let (fused, ..) = run_walk(true);
    assert!(dead_reckoning.max_error_m > 15.0, "the drift scenario must actually drift: {}", dead_reckoning.max_error_m);
    assert!(fused.rmse_m < dead_reckoning.rmse_m / 3.0, "{} vs {}", fused.rmse_m, dead_reckoning.rmse_m);
    assert!(fused.rmse_m < 4.0, "{}", fused.rmse_m);
    assert_eq!(fused.false_floor_jumps, 0);
}

fn standing(pkg_floor_node: u32, seconds: i64) -> (std::sync::Arc<knz_core::LoadedPackage>, GraphOverlayMask, PositionEngine, i64) {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let node = sim::node(&pkg, pkg_floor_node);
    let z = pkg.graph().node_xyz(node)[2];
    let p = knz_position::baro::pressure_at_height(1_008.0, z);
    engine.scan_anchor(&mask, &format!("node:{pkg_floor_node}"), 0, Some(p)).unwrap();
    for t in 1..=seconds * 10 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t * 100, pressure_hpa: p });
    }
    (pkg, mask, engine, seconds * 1_000)
}

#[test]
fn an_80_m_underground_gnss_bounce_is_rejected() {
    let (pkg, mask, mut engine, now) = standing(corridor_a(0, 5), 10);
    let before = engine.estimate().unwrap().xyz;
    for k in 0..6 {
        let [lon, lat] = to_lon_lat(&pkg, 50.0 + 80.0, 0.0);
        let fix = GnssFix { timestamp_ms: now + k * 1_000, lon, lat, horizontal_accuracy_m: 10.0, course_deg: None };
        let estimate = engine.on_provider(&mask, &GnssProvider, &fix).unwrap();
        let radio = estimate.radio.unwrap();
        assert_eq!(radio.verdict, RadioVerdict::Outlier, "fix {k}: {radio:?}");
        assert!(radio.mahalanobis_d2 > 13.8);
        assert!((estimate.xyz[0] - before[0]).hypot(estimate.xyz[1] - before[1]) < 0.5);
        assert_eq!(estimate.level_id, sim::LEVEL_B2F.0);
    }
    assert_eq!(engine.stats().radio_relocalized, 0, "GNSS never relocalises indoors");
}

#[test]
fn a_wrong_floor_radio_glitch_is_rejected() {
    let (pkg, mask, mut engine, now) = standing(corridor_a(F1, 5), 10);
    let [lon, lat] = to_lon_lat(&pkg, 50.0, 0.0);
    // Apple Indoor reporting CLFloor.level 1 (= 2F) right above us.
    let fix = AppleIndoorFix { timestamp_ms: now, lon, lat, horizontal_accuracy_m: 3.0, floor_level: Some(1), course_deg: None };
    let observation = AppleIndoorProvider.decode(&pkg, &fix).unwrap();
    assert_eq!(observation.level_id.as_deref(), Some(sim::LEVEL_2F.0));
    let estimate = engine.on_radio(&mask, &observation).unwrap();
    assert_eq!(estimate.radio.unwrap().verdict, RadioVerdict::WrongFloor);
    assert_eq!(estimate.floor_short_name, "1F");

    // BLE claiming 2F, repeatedly.
    for k in 1..=6 {
        let glitch = RadioObservation {
            timestamp_ms: now + k * 500,
            lon,
            lat,
            level_id: Some(sim::LEVEL_2F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::BleBeacon,
        };
        let estimate = engine.on_radio(&mask, &glitch).unwrap();
        assert_eq!(estimate.radio.unwrap().verdict, RadioVerdict::WrongFloor);
        assert_eq!(estimate.floor_short_name, "1F");
    }
    // The same fix on the right floor is accepted.
    let good = RadioObservation {
        timestamp_ms: now + 5_000,
        lon,
        lat,
        level_id: Some(sim::LEVEL_1F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 2.0,
        source: RadioSource::BleBeacon,
    };
    assert_eq!(engine.on_radio(&mask, &good).unwrap().radio.unwrap().verdict, RadioVerdict::Accepted);
}

#[test]
fn consistent_radio_outliers_relocalise() {
    let (pkg, mask, mut engine, now) = standing(corridor_a(F1, 1), 3);
    let [lon, lat] = to_lon_lat(&pkg, 110.0, 20.0);
    let mut verdicts = Vec::new();
    for k in 0..5 {
        let fix = RadioObservation {
            timestamp_ms: now + k * 1_000,
            lon,
            lat,
            level_id: Some(sim::LEVEL_1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::WifiRtt,
        };
        verdicts.push(engine.on_radio(&mask, &fix).unwrap().radio.unwrap().verdict);
    }
    assert_eq!(verdicts[..3], [RadioVerdict::Outlier; 3]);
    assert_eq!(verdicts[3], RadioVerdict::Relocalized);
    let estimate = engine.estimate().unwrap();
    assert!((estimate.xyz[0] - 110.0).hypot(estimate.xyz[1] - 20.0) < 3.0, "{:?}", estimate.xyz);
}

#[test]
fn wifi_rtt_ranging_fix() {
    let (pkg, mask, mut engine, now) = standing(corridor_a(F1, 4), 2);
    let aps: Vec<RttAccessPoint> = [(0.0f32, -3.0f32), (60.0, -3.0), (30.0, 23.0), (90.0, 23.0)]
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let [lon, lat] = to_lon_lat(&pkg, x, y);
            RttAccessPoint { id: format!("ap-{i}"), lon, lat, level_id: sim::LEVEL_1F.0.into() }
        })
        .collect();
    engine.set_rtt_access_points(&aps);
    // The traveller is at (43, 0); their pin said (40, 0).
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 4)), now - 100);
    let truth = [43.0f32, 0.0];
    let ranges = [(0.0f32, -3.0f32), (60.0, -3.0), (30.0, 23.0), (90.0, 23.0)]
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| RttRange { id: format!("ap-{i}"), range_m: (truth[0] - x).hypot(truth[1] - y) + 0.2 * (i as f32 - 1.5), range_std_m: 0.5 })
        .collect();
    let estimate = engine.on_rtt_scan(&mask, &RttScan { timestamp_ms: now, ranges }).unwrap();
    assert_eq!(estimate.radio.unwrap().verdict, RadioVerdict::Accepted);
    assert!((estimate.xyz[0] - truth[0]).abs() < 1.0, "{:?}", estimate.xyz);
}

#[test]
fn apple_indoor_and_gnss_decoders() {
    let pkg = sim::load(&sim::synthetic_station());
    let fix = AppleIndoorFix { timestamp_ms: 1, lon: 10.0, lat: 45.0, horizontal_accuracy_m: 4.0, floor_level: Some(-2), course_deg: Some(-1.0) };
    let o = AppleIndoorProvider.decode(&pkg, &fix).unwrap();
    assert_eq!((o.level_id.as_deref(), o.heading_deg, o.source), (Some(sim::LEVEL_B2F.0), None, RadioSource::AppleIndoor));
    assert!(AppleIndoorProvider.decode(&pkg, &AppleIndoorFix { horizontal_accuracy_m: -1.0, ..fix.clone() }).is_none());
    let g = GnssProvider.decode(&pkg, &GnssFix { timestamp_ms: 2, lon: 10.0, lat: 45.0, horizontal_accuracy_m: 5.0, course_deg: Some(30.0) }).unwrap();
    assert_eq!((g.level_id, g.heading_deg), (None, Some(30.0)));
}

#[test]
fn apple_indoor_floor_level_skips_mezzanine_levels() {
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
    use serde_json::json;

    let floors_spec: [(&str, i32, &str, f64); 7] = [
        ("level-b2f", -3, "B2F", -12.0),
        ("level-mb1f", -2, "MB1F", -8.0),
        ("level-b1f", -1, "B1F", -5.0),
        ("level-1f", 0, "1F", 0.0),
        ("level-m2f", 1, "M2F", 3.0),
        ("level-2f", 2, "2F", 6.0),
        ("level-3f", 3, "3F", 11.0),
    ];

    let mut g = GraphAuthor::new();
    let mut manifest_floors = Vec::new();
    let mut blobs = Vec::new();
    for (i, &(id, ord, short, z)) in floors_spec.iter().enumerate() {
        let base = (i as u64 + 1) * 10;
        g.node(base, 0.0, 0.0, (id, z), "walk");
        g.node(base + 1, 20.0, 0.0, (id, z), "walk");
        g.edge(base, base + 1, json!({}));
        let glb = format!("3d/{i}.glb");
        manifest_floors.push(json!({
            "level_id": id,
            "ordinal": ord,
            "short_name": short,
            "name": { "ja": short, "en": short },
            "z_m": z,
            "glb_path": glb,
        }));
        blobs.push((glb, fake_glb(64, i as u8)));
    }
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-mezzanine-clfloor",
            "name": { "ja": "模擬中階駅", "en": "Simulated Mezzanine Station" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": manifest_floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic mezzanine CLFloor fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs,
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = sim::load(&fixture);
    let [lon, lat] = to_lon_lat(&pkg, 10.0, 0.0);

    // AppleIndoorProvider::decode must skip M2F and MB1F so CLFloor.level never shifts upper/lower floors.
    for (cl_floor, expected) in
        [(-3, None), (-2, Some("level-b2f")), (-1, Some("level-b1f")), (0, Some("level-1f")), (1, Some("level-2f")), (2, Some("level-3f")), (3, None)]
    {
        let fix = AppleIndoorFix { timestamp_ms: 1_000, lon, lat, horizontal_accuracy_m: 3.0, floor_level: Some(cl_floor), course_deg: None };
        let obs = AppleIndoorProvider.decode(&pkg, &fix).unwrap();
        assert_eq!(obs.level_id.as_deref(), expected, "CLFloor.level={cl_floor} mapped to {:?}", obs.level_id);
    }

    // PositionEngine::on_radio cold-start with raw `floor_level: Some(2)` (no level_id) must land on 3F, not 2F.
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let obs = RadioObservation {
        timestamp_ms: 2_000,
        lon,
        lat,
        level_id: None,
        floor_level: Some(2),
        heading_deg: None,
        accuracy_m: 3.0,
        source: RadioSource::AppleIndoor,
    };
    let est = engine.on_radio(&mask, &obs).expect("cold-start on 3F");
    assert_eq!(est.level_id, "level-3f");
    assert_eq!(est.floor_short_name, "3F");

    // Trailing-M mezzanine marker (`B1M`) is also skipped below ground.
    let mut f2 = fixture;
    f2.manifest["floors"][1]["short_name"] = json!("B1M");
    let pkg2 = sim::load(&f2);
    let fix_b2 = AppleIndoorFix { timestamp_ms: 1_000, lon, lat, horizontal_accuracy_m: 3.0, floor_level: Some(-2), course_deg: None };
    assert_eq!(AppleIndoorProvider.decode(&pkg2, &fix_b2).unwrap().level_id.as_deref(), Some("level-b2f"));
}

#[test]
fn apple_indoor_mezzanine_filter_avoids_false_positives_and_preserves_ordinal_gaps() {
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
    use serde_json::json;

    // Station with:
    // - Missing B2F (ordinal -2 absent) so B3F sits at ordinal -3 (genuine gap!)
    // - Non-mezzanine labels containing 'M': "Main", "Mall", "Metro", "GM"
    // - Genuine mezzanines: "中2F" (Japanese mezzanine) and "2.5F" (fractional)
    let floors_spec: [(&str, i32, &str, f64); 8] = [
        ("level-b3f", -3, "B3F", -15.0),
        ("level-b1f", -1, "GM", -5.0),
        ("level-1f", 0, "Main", 0.0),
        ("level-m2f", 1, "中2F", 3.0),
        ("level-2f", 2, "Mall", 6.0),
        ("level-25f", 3, "2.5F", 8.5),
        ("level-3f", 4, "Metro", 11.0),
        ("level-4f", 5, "4F", 16.0),
    ];

    let mut g = GraphAuthor::new();
    let mut manifest_floors = Vec::new();
    let mut blobs = Vec::new();
    for (i, &(id, ord, short, z)) in floors_spec.iter().enumerate() {
        let base = (i as u64 + 1) * 10;
        g.node(base, 0.0, 0.0, (id, z), "walk");
        g.node(base + 1, 20.0, 0.0, (id, z), "walk");
        g.edge(base, base + 1, json!({}));
        let glb = format!("3d/{i}.glb");
        manifest_floors.push(json!({
            "level_id": id,
            "ordinal": ord,
            "short_name": short,
            "name": { "ja": short, "en": short },
            "z_m": z,
            "glb_path": glb,
        }));
        blobs.push((glb, fake_glb(64, i as u8)));
    }
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-mezz-gap",
            "name": { "ja": "模擬欠番中階", "en": "Simulated Gap Mezzanine" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": manifest_floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic gap and label hygiene fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs,
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = sim::load(&fixture);
    let [lon, lat] = to_lon_lat(&pkg, 10.0, 0.0);

    for (cl_floor, expected) in [
        (-3, Some("level-b3f")),
        (-2, None),              // Missing B2F must NOT silently collapse onto B3F!
        (-1, Some("level-b1f")), // "GM" is NOT a mezzanine.
        (0, Some("level-1f")),   // "Main" is NOT a mezzanine.
        (1, Some("level-2f")),   // Skips "中2F"; "Mall" is NOT a mezzanine.
        (2, Some("level-3f")),   // Skips "中2F" and "2.5F"; "Metro" is NOT a mezzanine.
        (3, Some("level-4f")),
        (4, None),
    ] {
        let fix = AppleIndoorFix { timestamp_ms: 1_000, lon, lat, horizontal_accuracy_m: 3.0, floor_level: Some(cl_floor), course_deg: None };
        let obs = AppleIndoorProvider.decode(&pkg, &fix).unwrap();
        assert_eq!(obs.level_id.as_deref(), expected, "CLFloor.level={cl_floor} mapped to {:?}", obs.level_id);
    }
}

/// SPEC §8.4: the learned stride moves to the next station's engine, and nothing else does.
#[test]
fn a_learned_stride_seeds_another_engine() {
    let (_, mut a, mask) = run_walk(true);
    let (learned, samples) = (a.stride_scale(), a.stride_samples());
    assert!(learned < 0.95 && samples > 0, "a PDR 35 % too long is corrected: {learned} after {samples}");
    let here = a.estimate().unwrap().clone();
    a.seed_stride_scale(1.08);
    assert_eq!((a.stride_scale(), a.stride_samples()), (1.08, 0));
    assert_eq!(a.estimate().unwrap(), &here, "a seed does not move the traveller");
    a.reset();
    assert_eq!((a.stride_scale(), a.stride_samples()), (1.0, 0));
    assert!(a.estimate().is_none());

    let mut b = PositionEngine::new(sim::load(&sim::synthetic_station()), EngineConfig::default());
    for (seed, scale) in [(learned, learned), (9.9, 1.5), (0.1, 0.6), (f32::NAN, 0.6), (f32::INFINITY, 0.6)] {
        b.seed_stride_scale(seed);
        assert_eq!((b.stride_scale(), b.stride_samples()), (scale, 0), "{seed}");
        assert!(b.estimate().is_none());
    }
    // No barometer reference comes along: a first sample has no height.
    b.on_barometer(&mask, BaroSample { timestamp_ms: 1_000, pressure_hpa: 1_005.0 });
    assert!(b.estimate().and_then(|e| e.baro).and_then(|baro| baro.altitude_m).is_none());
}
