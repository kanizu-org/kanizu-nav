//! Offline contract for the two-station demo, including the bytes that the host will open.
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

use knz_core::{
    routing::graph::NodeKind,
    routing::{graph::NodeIdx, CostQuery, CostTable, FarePolicy},
    testkit::{rfc3339, sha256_tag, NOW_MS},
    LoadedPackage, NavSession, OpenOptions, Profile, RouteOutcome, RouteRequest,
};
use knz_scene::{
    glb::{decode_glb, DecodeOptions},
    testkit::{synthetic_station, synthetic_world, StationOptions},
};
use serde_json::{json, Value};

fn world() -> &'static BTreeMap<String, Vec<u8>> {
    static FILES: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
    FILES.get_or_init(synthetic_world)
}

fn document(path: &str) -> Value {
    let value: Value = serde_json::from_slice(&world()[path]).unwrap();
    fn check(v: &Value) {
        match v {
            Value::Array(a) => a.iter().for_each(check),
            Value::Object(o) => o.values().for_each(check),
            _ => assert!(!v.is_f64(), "fractional number: {v}"),
        }
    }
    check(&value);
    value
}

#[test]
fn existing_station_bytes_match_de7bbcb() {
    for (options, hash) in [
        (StationOptions::v1_2(), "bc7a217a9c9b24c1fb82fbe93cdabae8c37a5ace76d75618cbb05b2393f94a8b"),
        (StationOptions::legacy(), "8ab6428b223bc1b847c8867b55270e9c30d24ee5e219931b6cded3470bb58528"),
    ] {
        assert!(options.transit.is_none());
        assert_eq!(sha256_tag(&synthetic_station(&options).build()), format!("sha256:{hash}"));
    }
}

#[test]
fn world_documents() {
    let mut index = document("world-index.v1.json");
    let schema: Value = serde_json::from_str(include_str!("../../../schemas/world-index.v1.schema.json")).unwrap();
    let validator = jsonschema::options().should_validate_formats(true).build(&schema).unwrap();
    validator.validate(&index).unwrap();
    assert_eq!(index["lines"].as_array().unwrap().len(), 2);
    let stations = index["stations"].as_array().unwrap();
    assert_eq!(stations.len(), 8);
    assert_eq!(stations.iter().filter(|s| s["indoor"] == true).count(), 2);
    assert!(world()["world-index.v1.json"].len() <= 400_000);
    for s in stations {
        let bytes = serde_json::to_vec(s).unwrap();
        assert!(s["footprint_e7"].as_array().unwrap().iter().map(|r| r.as_array().unwrap().len()).sum::<usize>() <= 64);
        if s["indoor"] == true {
            assert!(miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 6).len() <= 4000);
        } else {
            assert!(bytes.len() <= 300);
        }
    }
    index["stations"][0]["name"]["unknown"] = json!(true);
    assert!(!validator.is_valid(&index));
    index["stations"][0]["name"].as_object_mut().unwrap().remove("unknown");
    index["lines"][0]["path_e7"][0][0][0] = json!(0.25);
    assert!(!validator.is_valid(&index));
    let base = document("world-base.v1.json");
    assert_eq!(base["schema"], "world-base.v1");
    assert_eq!(base["attribution_id"], "synthetic");
}

fn package(id: &str) -> Arc<LoadedPackage> {
    Arc::new(LoadedPackage::from_slice(&world()[&format!("{id}.knznav")], &OpenOptions::default()).unwrap())
}

#[test]
fn index_matches_package() {
    let index = document("world-index.v1.json");
    let a = package("synthetic-transit-a").manifest().anchor;
    let b = package("synthetic-transit-b").manifest().anchor;
    let frame = knz_core::geo::EnuProjector::new(a, knz_core::geo::Frame::StationLocalTp);
    let [east, north, _] = frame.to_enu(b.lon, b.lat, b.elev_m);
    assert!((east.hypot(north) - 1500.).abs() < 5.);
    for id in ["synthetic-transit-a", "synthetic-transit-b"] {
        let station = index["stations"].as_array().unwrap().iter().find(|s| s["station_id"] == id).unwrap();
        let pkg = package(id);
        let m = pkg.manifest();
        assert_eq!(m.station_id, id);
        assert_eq!(station["name"], json!({"ja":m.name.ja(), "en":m.name.en()}));
        assert_eq!(station["center_e7"], json!([m.anchor.lon, m.anchor.lat].map(|d| (d * 1e7).round() as i64)));
        let pois: Value = serde_json::from_slice(&pkg.read_text_entry("network/poi_index.json").unwrap()).unwrap();
        let pois = pois["pois"].as_array().unwrap();
        let g = pkg.graph();
        assert_eq!(g.edges().iter().filter(|e| e.fare_gate).count(), 2);
        for e in g.edges() {
            assert_eq!(e.fare_gate, g.node_zone(e.from) != g.node_zone(e.to));
        }
        assert_eq!(station["exits"].as_array().unwrap().len(), 1);
        assert!(!station["facilities"].as_array().unwrap().is_empty());
        for exit in station["exits"].as_array().unwrap() {
            let node = g.node_index(exit["node_id"].as_u64().unwrap() as u32).unwrap();
            assert_eq!(g.node_kind(node), NodeKind::Entrance);
            assert!(pois.iter().any(|p| p["nearest_node_id"] == exit["node_id"] && p["name"] == exit["name"]));
        }
        for facility in station["facilities"].as_array().unwrap() {
            assert!(pois.iter().any(|p| facility.as_object().unwrap().iter().all(|(key, val)| p[key] == *val)));
            assert!(pkg.levels().index_of(facility["level_id"].as_str().unwrap()).is_some());
        }
        let calibration = document(&format!("{id}.transit-calibration.v1.json"));
        assert_eq!(calibration["schema"], "transit-calibration.v1");
        assert_eq!(calibration["station_id"], id);
        assert_eq!(calibration["package_sha256"], sha256_tag(&world()[&format!("{id}.knznav")]).strip_prefix("sha256:").unwrap());
        let face = &calibration["faces"][0];
        let level = pkg.levels().index_of(face["level_id"].as_str().unwrap()).unwrap();
        let axis: [[i32; 3]; 2] = serde_json::from_value(face["axis_mm"].clone()).unwrap();
        assert_eq!(axis[1][0] - axis[0][0], 150_000);
        let access = face["access"].as_array().unwrap();
        assert_eq!(access.len(), 6);
        for (i, id) in [411, 434, 433, 432, 431, 412].into_iter().enumerate() {
            let node = g.node_index(id).unwrap();
            let s = 25_000 + 20_000 * i as i32;
            assert_eq!(access[i]["node_id"], id);
            assert_eq!(access[i]["s_mm"], s);
            assert_eq!(access[i]["clear_mm"], json!([s - 10_000, s + 10_000]));
            assert_eq!(g.node_level(node), level);
            assert_eq!(g.node_kind(node), NodeKind::Platform);
            assert_eq!(g.node_zone(node), g.zone_index("zone-synthetic").unwrap());
            let [x, y, z] = axis[0];
            let distance2: f32 = g.node_xyz(node).into_iter().zip([x + s, y, z]).map(|(a, b)| (a - b as f32 / 1000.).powi(2)).sum();
            assert!(distance2 <= 9.0);
        }
        let props: Value = serde_json::from_slice(&pkg.read_text_entry("3d/instances.json").unwrap()).unwrap();
        assert!(!props["instances"].as_array().unwrap().iter().any(|p| p["floor_ordinal"] == -1 && p["catalog_id"].as_str().unwrap().starts_with("train_")));
    }
}

// Measured StepFree milliseconds from the entrance to cars 6 to 1, the same both ways.
const ALL_LIFTS_MS: [i32; 6] = [200994, 184994, 168994, 153298, 137298, 153298];
const WEST_OUT_MS: [i32; 6] = [211797, 227797, 243797, 252961, 268961, 284961];
/// Platform access nodes of cars 6 to 1 (k = 0 to 5).
const CAR_NODES: [u32; 6] = [412, 431, 432, 433, 434, 411];

/// An overlay generated `age_ms` before `NOW_MS`, valid for ten minutes.
fn overlay(id: &str, outages: &[&str], age_ms: i64) -> Vec<u8> {
    let outages: Vec<_> = outages.iter().map(|asset| json!({"asset_id":asset,"status":"out_of_service"})).collect();
    let generated = NOW_MS - age_ms;
    serde_json::to_vec(&json!({"station_id":id,"generated_at":rfc3339(generated),"valid_until":rfc3339(generated+600_000),"outages":outages})).unwrap()
}

#[test]
fn car_walks() {
    // Measured milliseconds (cars 6 to 1). The east escalator is one-way.
    let (all, west_out) = (ALL_LIFTS_MS, WEST_OUT_MS);
    let fast_in = [182585, 166585, 150585, 134888, 118888, 134888];
    let fast_out = [201963, 185963, 150585, 134888, 118888, 134888];
    for id in ["synthetic-transit-a", "synthetic-transit-b"] {
        let pkg = package(id);
        let face = &document(&format!("{id}.transit-calibration.v1.json"))["faces"][0];
        let formation = &face["formations"][0];
        assert_eq!(formation["numbers_front_to_back"], json!([6, 5, 4, 3, 2, 1]));
        // Front to back: k=0 (car 6) is at s=125m, not s=25m.
        let cars = CAR_NODES;
        for (k, node) in cars.iter().enumerate() {
            let s = formation["nose_s_mm"].as_i64().unwrap()
                - formation["travel_sign"].as_i64().unwrap() * (2 * k as i64 + 1) * formation["car_pitch_mm"].as_i64().unwrap() / 2;
            assert!(face["access"].as_array().unwrap().iter().any(|a| a["s_mm"] == s && a["node_id"] == *node));
        }
        let g = pkg.graph();
        let entrance = g.node_index(100).unwrap();
        for (profile, blocked, expected) in [
            (Profile::StepFree, 0, Some((4, all, all))),
            (Profile::StepFree, 1, Some((0, west_out, west_out))),
            (Profile::StepFree, 2, None),
            (Profile::Fastest, 0, Some((4, fast_in, fast_out))),
        ] {
            let mut session = NavSession::new(pkg.clone());
            assert!(session.apply_overlay_json(&overlay(id, &["ev-b", "ev-a"][..blocked], 0)).unwrap().applied);
            for boarding in [true, false] {
                let seconds = cars.map(|id| {
                    let node = g.node_index(id).unwrap();
                    let (from, to) = if boarding { (entrance, node) } else { (node, entrance) };
                    let outcome = session.route(&RouteRequest::new(from, to, profile), NOW_MS).unwrap();
                    if expected.is_none() {
                        assert!(matches!(outcome, RouteOutcome::StepFreeBlockedByOutage(_)));
                        return None;
                    }
                    let route = outcome.route().unwrap();
                    assert_eq!(route.hops.iter().filter(|h| g.edge(h.edge).fare_gate).count(), 1);
                    assert!(profile != Profile::StepFree || route.step_free);
                    Some(route.duration_s)
                });
                if let Some((winner, inbound, outbound)) = expected {
                    let seconds = seconds.map(Option::unwrap);
                    let ms = seconds.map(|s| (s * 1000.).round() as i32);
                    assert_eq!(ms, if boarding { inbound } else { outbound }, "{id} {profile:?}, {blocked} blocked");
                    assert!(seconds.iter().enumerate().all(|(i, s)| i == winner || *s > seconds[winner] + 10.0));
                }
            }
        }
    }
}

/// Each row equals `route()` for its pair, or is `None` exactly where `route()` finds none.
fn assert_rows_equal_route(session: &mut NavSession, table: &CostTable, pairs: &[(NodeIdx, NodeIdx)], base: &RouteRequest, label: &str) {
    assert_eq!(table.fence, session.fence(), "{label}");
    assert_eq!(table.rows.len(), pairs.len(), "{label}");
    for (row, &(from, to)) in table.rows.iter().zip(pairs) {
        let outcome = session.route(&RouteRequest { from, to, ..*base }, NOW_MS).unwrap();
        assert_eq!(table.stale_overlay, outcome.stale_overlay_warning(), "{label}");
        let expected = outcome.route().map(|r| (r.duration_s, r.distance_m));
        let got = row.cost.map(|c| (c.duration_s, c.distance_m));
        let same = match (got, expected) {
            (Some((s, m)), Some((rs, rm))) => (s - rs).abs() <= 1e-9 * rs.max(1.0) && (m - rm).abs() <= 1e-9 * rm.max(1.0),
            (a, b) => a == b,
        };
        assert!(same, "{label} {from}->{to}: walk_costs {got:?}, route {expected:?}");
    }
}

#[test]
fn walk_costs_equal_route() {
    for id in ["synthetic-transit-a", "synthetic-transit-b"] {
        let pkg = package(id);
        let g = pkg.graph();
        let all: Vec<NodeIdx> = (0..g.node_count() as NodeIdx).collect();
        for outages in [&[][..], &["ev-b"], &["ev-a"], &["ev-b", "ev-a"]] {
            let mut session = NavSession::new(pkg.clone());
            session.apply_overlay_json(&overlay(id, outages, 0)).unwrap();
            for profile in [Profile::Shortest, Profile::Fastest, Profile::StepFree, Profile::Assisted] {
                for fare_policy in [FarePolicy::AvoidUnrelatedZones, FarePolicy::Ignore] {
                    let base = RouteRequest { fare_policy, ..RouteRequest::new(0, 0, profile) };
                    let label = format!("{id} {outages:?} {profile:?} {fare_policy:?}");
                    // From every node to every node of each zone: both gates,
                    // both lifts and the one-way escalator, in both directions.
                    for &from in &all {
                        for zone in 0..g.zones().len() {
                            let targets: Vec<NodeIdx> = all.iter().copied().filter(|&t| g.node_zone(t) as usize == zone).collect();
                            let table = session.walk_costs(CostQuery::ToEach { from, targets: &targets }, &base, NOW_MS).unwrap();
                            let pairs: Vec<_> = targets.iter().map(|&t| (from, t)).collect();
                            assert_rows_equal_route(&mut session, &table, &pairs, &base, &label);
                        }
                    }
                    for &to in &all {
                        let table = session.walk_costs(CostQuery::FromEach { origins: &all, to }, &base, NOW_MS).unwrap();
                        let pairs: Vec<_> = all.iter().map(|&o| (o, to)).collect();
                        assert_rows_equal_route(&mut session, &table, &pairs, &base, &label);
                    }
                }
            }
        }
    }
}

#[test]
fn walk_costs_refuse_mixed_zones() {
    let pkg = package("synthetic-transit-a");
    let g = pkg.graph();
    let mut session = NavSession::new(pkg.clone());
    let (entrance, platform) = (g.node_index(100).unwrap(), g.node_index(CAR_NODES[0]).unwrap());
    assert_ne!(g.node_zone(entrance), g.node_zone(platform));
    let err = session.walk_costs(CostQuery::ToEach { from: entrance, targets: &[platform, entrance] }, &RouteRequest::new(0, 0, Profile::StepFree), NOW_MS);
    assert_eq!(err, Err(knz_core::routing::RouteError::MixedFareZones { first: platform, other: entrance }));
}

#[test]
fn walk_costs_follow_overlay() {
    // StepFree car choice at B: car 2, car 6 once ev-b is out, nothing once both lifts are out.
    for id in ["synthetic-transit-a", "synthetic-transit-b"] {
        let pkg = package(id);
        let g = pkg.graph();
        let entrance = g.node_index(100).unwrap();
        let cars = CAR_NODES.map(|n| g.node_index(n).unwrap());
        let step_free = RouteRequest::new(0, 0, Profile::StepFree);
        let mut session = NavSession::new(pkg.clone());
        let mut fence = None;
        for (age_ms, outages, expected, best_car) in
            [(2_000, &[][..], Some(ALL_LIFTS_MS), Some(2)), (1_000, &["ev-b"], Some(WEST_OUT_MS), Some(6)), (0, &["ev-b", "ev-a"], None, None)]
        {
            assert!(session.apply_overlay_json(&overlay(id, outages, age_ms)).unwrap().applied);
            let boarding = session.walk_costs(CostQuery::ToEach { from: entrance, targets: &cars }, &step_free, NOW_MS).unwrap();
            let alighting = session.walk_costs(CostQuery::FromEach { origins: &cars, to: entrance }, &step_free, NOW_MS).unwrap();
            for table in [&boarding, &alighting] {
                assert!(fence.is_none_or(|f| table.fence > f), "{id} {outages:?}");
                assert_eq!(table.fence, session.fence());
                assert!(!table.stale_overlay);
                assert_eq!(table.rows.iter().map(|r| r.node).collect::<Vec<_>>(), cars);
                let ms: Option<Vec<i32>> = table.rows.iter().map(|r| r.cost.map(|c| (c.duration_s * 1000.).round() as i32)).collect();
                assert_eq!(ms, expected.map(Vec::from), "{id} {outages:?}");
                let best = ms.and_then(|ms| (0..6).min_by_key(|&k| ms[k])).map(|k| 6 - k);
                assert_eq!(best, best_car, "{id} {outages:?}");
            }
            fence = Some(session.fence());
        }
        let late = session.walk_costs(CostQuery::ToEach { from: entrance, targets: &cars }, &step_free, NOW_MS + 3_600_000).unwrap();
        assert!(late.stale_overlay);
        assert_eq!(Some(late.fence), fence);
    }
}

fn gltf(bytes: &[u8]) -> Value {
    let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&bytes[20..20 + len]).unwrap()
}

fn layout(doc: &Value) -> Value {
    let mut layout = json!({});
    for (name, i) in doc["meshes"][0]["primitives"][0]["attributes"].as_object().unwrap() {
        let a = &doc["accessors"][i.as_u64().unwrap() as usize];
        let view = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        layout[name] = json!([a["type"], a["componentType"], a["normalized"], a["byteOffset"], view["byteStride"]]);
    }
    layout
}

#[test]
fn zoom_15_tiles_use_context_layout() {
    let expected = layout(&gltf(&package("synthetic-transit-a").context_glb().unwrap().unwrap().bytes));
    assert_eq!(world().keys().filter(|name| name.ends_with(".glb")).count(), 12);
    for x in 30037..=30040 {
        for y in 13518..=13520 {
            let name = format!("tiles/15/{x}/{y}.glb");
            let bytes = &world()[&name];
            let decoded = decode_glb(&name, bytes, &DecodeOptions::default()).unwrap();
            assert!(!decoded.parts[0].chunks.is_empty());
            let doc = gltf(bytes);
            assert_eq!(doc["nodes"][1]["extras"]["kanizu"]["attribution_id"], "synthetic");
            assert_eq!(layout(&doc), expected);
        }
    }
}
