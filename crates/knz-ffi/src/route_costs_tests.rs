//! `route.costs` through the JSON wire, on the two-station transit fixture:
//! each row equals `route.plan` for its pair, outages move the fence and the
//! rows, and the active guidance is left alone.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use knz_core::package::Verify;
use knz_core::testkit::{rfc3339, NOW_MS};
use knz_scene::testkit::synthetic_world;
use serde_json::{json, Value};

use crate::api::{Package, Session};

/// Platform access nodes of cars 6 to 1.
const CARS: [u32; 6] = [412, 431, 432, 433, 434, 411];
const ENTRANCE: u32 = 100;
/// StepFree milliseconds between the entrance and cars 6 to 1, as `car_walks` in `knz-scene` measured them.
const ALL_LIFTS_MS: [i64; 6] = [200994, 184994, 168994, 153298, 137298, 153298];
const WEST_OUT_MS: [i64; 6] = [211797, 227797, 243797, 252961, 268961, 284961];

fn session(station: &str) -> Session {
    static WORLD: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
    let bytes = WORLD.get_or_init(synthetic_world)[&format!("{station}.knznav")].clone();
    Session::new(&Package::from_vec(bytes, Verify::Full).unwrap())
}

fn call(session: &mut Session, method: &str, payload: Value) -> Value {
    serde_json::from_str(&session.call(method, payload.to_string().as_bytes()).unwrap_or_else(|e| panic!("{method}: {e}"))).unwrap()
}

fn error_code(session: &mut Session, payload: Value) -> String {
    session.call("route.costs", payload.to_string().as_bytes()).unwrap_err().code
}

fn nodes(ids: &[u32]) -> Value {
    ids.iter().map(|id| json!({ "node_id": id })).collect()
}

fn to_each(profile: &str) -> Value {
    json!({ "to_each": { "from": { "node_id": ENTRANCE }, "targets": nodes(&CARS) }, "profile": profile, "now_unix_ms": NOW_MS })
}

fn from_each(profile: &str) -> Value {
    json!({ "from_each": { "origins": nodes(&CARS), "to": { "node_id": ENTRANCE } }, "profile": profile, "now_unix_ms": NOW_MS })
}

/// Row durations in whole milliseconds, `None` for a row without a route.
fn ms(reply: &Value) -> Vec<Option<i64>> {
    reply["rows"].as_array().unwrap().iter().map(|row| row["cost"]["duration_s"].as_f64().map(|s| (s * 1000.0).round() as i64)).collect()
}

fn apply_overlay(session: &mut Session, station: &str, outages: &[&str], age_ms: i64) -> Value {
    let outages: Vec<Value> = outages.iter().map(|id| json!({ "asset_id": id, "status": "out_of_service" })).collect();
    let generated = NOW_MS - age_ms;
    let overlay = json!({ "station_id": station, "generated_at": rfc3339(generated), "valid_until": rfc3339(generated + 600_000), "outages": outages });
    call(session, "overlay.apply", overlay)
}

#[test]
fn rows_equal_route_plan_both_ways() {
    for station in ["synthetic-transit-a", "synthetic-transit-b"] {
        let mut s = session(station);
        for profile in ["shortest", "fastest", "step_free", "assisted"] {
            for fare_policy in ["avoid_unrelated_zones", "ignore"] {
                for (mut payload, boarding) in [(to_each(profile), true), (from_each(profile), false)] {
                    payload["fare_policy"] = json!(fare_policy);
                    let reply = call(&mut s, "route.costs", payload);
                    assert_eq!(reply["fence"], call(&mut s, "session.fence", json!({})));
                    let rows = reply["rows"].as_array().unwrap();
                    assert_eq!(rows.iter().map(|r| r["node_id"].as_u64().unwrap() as u32).collect::<Vec<_>>(), CARS);
                    for (row, car) in rows.iter().zip(CARS) {
                        let (from, to) = if boarding { (ENTRANCE, car) } else { (car, ENTRANCE) };
                        let plan = json!({ "from": { "node_id": from }, "to": { "node_id": to }, "profile": profile, "fare_policy": fare_policy, "now_unix_ms": NOW_MS, "guidance": false });
                        let route = call(&mut s, "route.plan", plan);
                        assert_eq!(route["outcome"], "route", "{station} {profile}");
                        assert_eq!(
                            row["cost"],
                            json!({ "duration_s": route["duration_s"], "distance_m": route["distance_m"] }),
                            "{station} {profile} {from}->{to}"
                        );
                        assert_eq!(reply["stale_overlay"], route["stale_overlay_warning"]);
                    }
                }
            }
        }
        assert_eq!(ms(&call(&mut s, "route.costs", to_each("step_free"))), ALL_LIFTS_MS.map(Some));
        assert_eq!(ms(&call(&mut s, "route.costs", from_each("step_free"))), ALL_LIFTS_MS.map(Some));
    }
}

#[test]
fn outages_move_the_fence_and_the_rows() {
    let station = "synthetic-transit-b";
    let mut s = session(station);
    let mut last = None;
    // StepFree: car 2 is best, car 6 once ev-b is out, and no car once both lifts are out.
    for (age_ms, outages, expected, best_car) in
        [(2_000, &[][..], Some(ALL_LIFTS_MS), Some(2)), (1_000, &["ev-b"], Some(WEST_OUT_MS), Some(6)), (0, &["ev-b", "ev-a"], None, None)]
    {
        let applied = apply_overlay(&mut s, station, outages, age_ms);
        for reply in [call(&mut s, "route.costs", to_each("step_free")), call(&mut s, "route.costs", from_each("step_free"))] {
            assert_eq!(reply["fence"], applied["fence"]);
            assert_eq!(reply["stale_overlay"], false);
            let revision = reply["fence"]["overlay_revision"].as_u64().unwrap();
            assert!(last.is_none_or(|last| revision > last), "{outages:?}");
            let ms = ms(&reply);
            match expected {
                Some(expected) => assert_eq!(ms, expected.map(Some)),
                None => assert!(ms.iter().all(Option::is_none) && reply["rows"].as_array().unwrap().iter().all(|r| r["cost"].is_null())),
            }
            let best = (0..6).filter(|&k| ms[k].is_some()).min_by_key(|&k| ms[k]).map(|k| 6 - k);
            assert_eq!(best, best_car, "{outages:?}");
        }
        last = applied["fence"]["overlay_revision"].as_u64();
    }
    let mut late = to_each("step_free");
    late["now_unix_ms"] = json!(NOW_MS + 3_600_000);
    assert_eq!(call(&mut s, "route.costs", late)["stale_overlay"], true);
}

#[test]
fn leaves_the_active_guidance_alone() {
    let mut s = session("synthetic-transit-a");
    let plan = json!({ "from": { "node_id": ENTRANCE }, "to": { "node_id": CARS[4] }, "profile": "step_free", "now_unix_ms": NOW_MS });
    let planned = call(&mut s, "route.plan", plan);
    assert_eq!(planned["outcome"], "route");
    let revision = planned["route_revision"].clone();
    assert!(revision.is_u64());
    let before = call(&mut s, "nav.guidance", json!({}));
    assert!(before["guidance"].is_object());
    let reply = call(&mut s, "route.costs", from_each("fastest"));
    assert!(reply.get("route_revision").is_none() && reply.get("guidance").is_none());
    let after = call(&mut s, "nav.guidance", json!({}));
    assert_eq!(after["route_revision"], revision);
    assert_eq!(after, before);
}

#[test]
fn malformed_and_mixed_zone_requests_are_refused() {
    let mut s = session("synthetic-transit-a");
    let mixed =
        json!({ "to_each": { "from": { "node_id": ENTRANCE }, "targets": nodes(&[CARS[0], ENTRANCE]) }, "profile": "step_free", "now_unix_ms": NOW_MS });
    assert_eq!(error_code(&mut s, mixed), "mixed_fare_zones");

    let unknown =
        json!({ "from_each": { "origins": nodes(&[ENTRANCE, 9_999_999]), "to": { "node_id": CARS[0] } }, "profile": "fastest", "now_unix_ms": NOW_MS });
    assert_eq!(error_code(&mut s, unknown), "unknown_node");

    let mut both = to_each("fastest");
    both["from_each"] = from_each("fastest")["from_each"].clone();
    let mut neither = to_each("fastest");
    neither.as_object_mut().unwrap().remove("to_each");
    let mut extra = to_each("fastest");
    extra["guidance"] = json!(false);
    let mut extra_inner = to_each("fastest");
    extra_inner["to_each"]["to"] = json!({ "node_id": ENTRANCE });
    let mut not_array = to_each("fastest");
    not_array["to_each"]["targets"] = json!({ "node_id": CARS[0] });
    let mut bad_target = to_each("fastest");
    bad_target["to_each"]["targets"] = json!([CARS[0]]);
    let mut no_profile = to_each("fastest");
    no_profile.as_object_mut().unwrap().remove("profile");
    let mut no_clock = to_each("fastest");
    no_clock.as_object_mut().unwrap().remove("now_unix_ms");
    let mut bad_policy = to_each("fastest");
    bad_policy["fare_policy"] = json!("cheapest");
    for payload in [both, neither, extra, extra_inner, not_array, bad_target, no_profile, no_clock, bad_policy] {
        assert_eq!(error_code(&mut s, payload.clone()), "invalid_request", "{payload}");
    }
    assert_eq!(s.call("route.costs", b"{").unwrap_err().code, "invalid_request");

    // An empty target list is an empty table, not an error.
    let mut empty = to_each("fastest");
    empty["to_each"]["targets"] = json!([]);
    assert_eq!(call(&mut s, "route.costs", empty)["rows"], json!([]));
}
