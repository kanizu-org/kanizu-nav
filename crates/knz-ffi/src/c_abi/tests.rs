//! Drives the C ABI exactly as a foreign caller would: raw pointers, JSON
//! in, JSON out. Fixtures are synthetic.

use std::ffi::CString;
use std::ptr;

use super::*;
use knz_core::testkit::{demo_station, rfc3339, DemoOptions, NOW_MS};
use serde_json::{json, Value};

pub(super) fn empty() -> KnzBuffer {
    KnzBuffer { ptr: ptr::null_mut(), len: 0, cap: 0 }
}

/// Takes ownership of a buffer the library wrote and parses it.
pub(super) fn take(buffer: KnzBuffer) -> Value {
    assert!(!buffer.ptr.is_null(), "the library always writes a result or an error");
    let text = unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) }.to_vec();
    unsafe { knz_buffer_free(buffer) };
    serde_json::from_slice(&text).expect("valid JSON")
}

struct Handles {
    package: *mut KnzPackage,
    session: *mut KnzSession,
    info: Value,
    bytes: Vec<u8>,
}

impl Handles {
    fn open() -> Self {
        Self::open_bytes(demo_station(&DemoOptions::v1_1()).build())
    }

    fn open_bytes(bytes: Vec<u8>) -> Self {
        let (mut package, mut out) = (ptr::null_mut(), empty());
        let status = unsafe { knz_package_open_bytes(bytes.as_ptr(), bytes.len(), KNZ_VERIFY_FULL, &mut package, &mut out) };
        assert_eq!(status, KNZ_OK);
        let info = take(out);
        let session = unsafe { knz_session_new(package) };
        assert!(!session.is_null());
        Self { package, session, info, bytes }
    }

    fn call(&self, method: &str, payload: Value) -> (KnzStatus, Value) {
        let method = CString::new(method).unwrap();
        let payload = if payload.is_null() { Vec::new() } else { serde_json::to_vec(&payload).unwrap() };
        let mut out = empty();
        let status = unsafe { knz_session_call(self.session, method.as_ptr(), payload.as_ptr(), payload.len(), &mut out) };
        (status, take(out))
    }

    fn ok(&self, method: &str, payload: Value) -> Value {
        let (status, value) = self.call(method, payload);
        assert_eq!(status, KNZ_OK, "{method}: {value}");
        value
    }

    fn err(&self, method: &str, payload: Value) -> String {
        let (status, value) = self.call(method, payload);
        assert_eq!(status, KNZ_ERROR, "{method}: {value}");
        assert!(value["message"].as_str().is_some_and(|m| !m.is_empty()));
        value["code"].as_str().expect("error code").to_owned()
    }

    fn overlay(&self, outages: &[&str]) -> Value {
        self.ok(
            "overlay.apply",
            json!({
                "station_id": "demo-central", "generated_at": rfc3339(NOW_MS - 30_000), "valid_until": rfc3339(NOW_MS + 600_000),
                "outages": outages.iter().map(|id| json!({ "asset_id": id })).collect::<Vec<_>>(),
            }),
        )
    }
}

impl Drop for Handles {
    fn drop(&mut self) {
        unsafe {
            knz_session_free(self.session);
            knz_package_free(self.package);
        }
    }
}

fn route_request(from: u32, to: u32, profile: &str) -> Value {
    json!({ "from": { "node_id": from }, "to": { "node_id": to }, "profile": profile, "now_unix_ms": NOW_MS })
}

#[test]
fn package_info_and_zero_copy_meshes() {
    let h = Handles::open();
    assert_eq!(knz_abi_version(), crate::ABI_VERSION);
    assert_eq!(h.info["station_id"], "demo-central");
    assert_eq!(h.info["schema_version"], "1.1");
    assert_eq!(h.info["frame"], "station-local-tp");
    assert_eq!(h.info["counts"], json!({ "nodes": 35, "edges": 43, "pois": 19 }));
    assert_eq!(h.info["verification"]["content_hash"], "verified");
    assert_eq!(h.info["generation"].as_u64(), Some(unsafe { knz_package_generation(h.package) }));
    assert_eq!(h.info["levels"].as_array().unwrap().len(), 4);
    // Four levels, three meshes: the annex shares the 1F mesh.
    let floors = h.info["floors"].as_array().unwrap();
    assert_eq!(floors.len(), 3);
    assert_eq!(floors[1]["level_ids"], json!(["level-1f", "level-1f-annex"]));
    assert!(h.info["assets"].as_array().unwrap().iter().any(|a| a["asset_id"] == "ev-a" && a["connector"] == "elevator"));
    // Every connector in this package has an id a server overlay can name.
    assert_eq!(h.info["anonymous_connectors"], json!({ "edges": 0, "elevator_edges": 0, "assets": 0 }));
    assert!(h.info["assets"].as_array().unwrap().iter().all(|a| a["anonymous"] == false));

    for floor in floors {
        let glb = &floor["glb"];
        let path = CString::new(glb["path"].as_str().unwrap()).unwrap();
        let mut slice = KnzSlice { ptr: ptr::null(), len: 0, file_offset: 0, aligned: 0 };
        assert_eq!(unsafe { knz_package_glb(h.package, path.as_ptr(), &mut slice, ptr::null_mut()) }, KNZ_OK);
        assert_eq!((slice.len as u64, slice.file_offset), (glb["len"].as_u64().unwrap(), glb["file_offset"].as_u64().unwrap()));
        assert_eq!(slice.aligned, 1);
        // The slice is the archive's own bytes at that offset, not a copy made per call.
        let view = unsafe { std::slice::from_raw_parts(slice.ptr, slice.len) };
        assert_eq!(view, &h.bytes[slice.file_offset as usize..slice.file_offset as usize + slice.len]);
        assert_eq!(&view[..4], b"glTF");
        let mut again = KnzSlice { ptr: ptr::null(), len: 0, file_offset: 0, aligned: 0 };
        unsafe { knz_package_glb(h.package, path.as_ptr(), &mut again, ptr::null_mut()) };
        assert_eq!(again.ptr, slice.ptr);
    }

    let (mut slice, mut out) = (KnzSlice { ptr: ptr::null(), len: 0, file_offset: 0, aligned: 0 }, empty());
    let missing = CString::new("3d/floors/9f.glb").unwrap();
    assert_eq!(unsafe { knz_package_glb(h.package, missing.as_ptr(), &mut slice, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "missing_entry");

    let mut out = empty();
    let what = CString::new("pois").unwrap();
    assert_eq!(unsafe { knz_package_describe(h.package, what.as_ptr(), &mut out) }, KNZ_OK);
    let pois = take(out);
    assert_eq!(pois.as_array().unwrap().len(), 19);
    assert!(pois.as_array().unwrap().iter().any(|p| p["poi_id"] == "poi-platform-1" && p["fare_zone_id"] == "zone-a"));
}

#[test]
fn step_free_safety_contract_over_the_wire() {
    let h = Handles::open();
    let request = route_request(100, 201, "step_free");

    // Offline: a route, flagged as computed without fresh outage data.
    let offline = h.ok("route.plan", request.clone());
    assert_eq!(offline["outcome"], "route");
    assert_eq!(offline["stale_overlay_warning"], true);
    assert_eq!(offline["overlay"]["freshness"], "missing");

    let report = h.overlay(&["ev-a"]);
    assert_eq!((report["applied"].clone(), report["outages_applied"].clone()), (json!(true), json!(1)));
    let detour = h.ok("route.plan", request.clone());
    assert_eq!(detour["outcome"], "route");
    assert_eq!(detour["stale_overlay_warning"], false);
    assert_eq!(detour["step_free"], true);
    assert_eq!(detour["fence"], report["fence"]);
    let steps = detour["guidance"]["steps"].as_array().unwrap();
    let ride = steps.iter().find(|s| s["maneuver"] == "take_elevator").expect("an elevator step");
    assert_eq!(ride["asset_id"], "ev-b");
    assert!(steps.iter().all(|s| s["maneuver"] != "take_stairs" && s["maneuver"] != "take_escalator"));

    // One tap on that elevator card: nothing step-free is left, and the answer says so.
    let index = steps.iter().position(|s| s["asset_id"] == "ev-b").unwrap();
    let blocked = h.ok("route.reroute_avoiding", json!({ "step_index": index, "request": request }));
    assert_eq!(blocked["outcome"], "step_free_blocked_by_outage");
    // Replanned from the foot of elevator B, so B is the one on the preferred route and is listed first.
    assert_eq!(blocked["blocking_asset_ids"], json!(["ev-b", "ev-a"]));
    assert_eq!(blocked["affected_connectors"][0]["source"], "user");
    assert_eq!(blocked["affected_connectors"][1]["source"], "server");
    assert_eq!(blocked["staff_assistance_pois"][0]["poi_id"], "poi-ticket-office");
    assert_eq!(blocked["non_step_free_alternative_available"], true);
    assert!(blocked.get("hops").is_none() && blocked.get("guidance").is_none());
    assert_eq!(blocked["origin_node_id"], 111);
    assert_eq!(blocked["destination_node_id"], 201);

    // The refusal ended guidance; there is nothing left to track or detour from.
    assert_eq!(h.err("track.update", json!({ "x": 0.0, "y": 0.0 })), "no_active_route");
    assert_eq!(h.err("route.reroute_avoiding", json!({ "step_index": 1, "request": request })), "no_active_route");

    let cleared = h.ok("asset.unblock", json!({ "asset_id": "ev-b" }));
    assert_eq!((cleared["asset_id"].clone(), cleared["blocked"].clone()), (json!("ev-b"), json!(false)));
    assert_eq!(h.ok("asset.unblock", json!({ "asset_id": "ev-a" }))["blocked"], true, "a server outage outlives a user unblock");
    assert_eq!(h.ok("route.plan", request)["outcome"], "route");

    let status = h.ok("overlay.status", json!({ "now_unix_ms": NOW_MS + 11 * 60_000 }));
    assert_eq!((status["stale"].clone(), status["freshness"].clone()), (json!(true), json!("expired")));
}

#[test]
fn locations_search_and_tracking() {
    let h = Handles::open();
    h.overlay(&[]);

    // Route between a coordinate fix and a POI, with custom labels.
    let plan = h.ok(
        "route.plan",
        json!({
            "from": { "x": 1.0, "y": 0.4, "level_id": "level-1f" },
            "to": { "poi_id": "poi-platform-1" },
            "profile": "step_free", "now_unix_ms": NOW_MS,
            "labels": { "origin": { "ja": "西口", "en": "West Entrance" }, "destination": { "ja": "1番線" } },
        }),
    );
    assert_eq!((plan["origin_node_id"].clone(), plan["destination_node_id"].clone()), (json!(100), json!(241)));
    let steps = plan["guidance"]["steps"].as_array().unwrap();
    assert_eq!(steps[0]["instruction"]["en"], "Start from West Entrance");
    assert_eq!(steps.last().unwrap()["instruction"], json!({ "ja": "1番線に到着", "en": "Arrive at 1番線" }));
    assert!(steps.iter().any(|s| s["maneuver"] == "pass_ticket_gate" && s["gate_direction"] == "enter"));

    // The same origin by longitude / latitude.
    let lon_lat = h.info["anchor"].clone();
    let by_wgs84 = h.ok(
        "route.plan",
        json!({ "from": { "lon": lon_lat["lon"], "lat": lon_lat["lat"], "level_id": "level-1f" }, "to": { "node_id": 241 }, "profile": "fastest", "now_unix_ms": NOW_MS, "guidance": false }),
    );
    assert_eq!(by_wgs84["origin_node_id"], 100);
    assert!(by_wgs84.get("guidance").is_none());

    // Tracking follows the guidance installed by the first plan… which the second, guidance-free plan left in place.
    let progress = h.ok("track.update", json!({ "x": 30.0, "y": 1.0, "level_id": "level-1f", "accuracy_m": 3.0 }));
    assert_eq!((progress["state"].clone(), progress["route_is_current"].clone()), (json!("on_route"), json!(true)));
    assert!((progress["progress_m"].as_f64().unwrap() - 30.0).abs() < 0.01);
    for _ in 0..2 {
        assert_eq!(h.ok("track.update", json!({ "x": 5.0, "y": 60.0, "level_id": "level-1f" }))["state"], "drifting");
    }
    let lost = h.ok("track.update", json!({ "x": 5.0, "y": 60.0, "level_id": "level-1f" }));
    assert_eq!((lost["state"].clone(), lost["reroute_recommended"].clone()), (json!("off_route"), json!(true)));
    h.ok("asset.block", json!({ "asset_id": "esc-1" }));
    assert_eq!(h.ok("track.update", json!({ "x": 30.0, "y": 0.0 }))["route_is_current"], false, "the overlay moved on under the route");
    assert_eq!(h.ok("track.reset", Value::Null), json!({}));

    // Search: script folding, filters, ranking by walking cost.
    let ids = |result: &Value| result["hits"].as_array().unwrap().iter().map(|hit| hit["poi_id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let restrooms = h.ok("search.query", json!({ "text": "ﾄｲﾚ" }));
    assert_eq!(ids(&restrooms).len(), 3);
    assert_eq!(restrooms["fence"], h.ok("session.fence", Value::Null));
    assert_eq!(ids(&h.ok("search.query", json!({ "text": "toire", "accessible_only": true }))), ["poi-restroom-acc"]);
    assert_eq!(ids(&h.ok("search.query", json!({ "category": "mothersroom" }))), ["poi-nursing"]);
    assert_eq!(ids(&h.ok("search.query", json!({ "fare_zone_id": "zone-a", "category": "platform" }))), ["poi-platform-1"]);
    let english = h.ok("search.query", json!({ "text": "lock", "locale": "en", "limit": 1 }));
    assert_eq!(english["hits"][0]["match_range_utf16"], json!([5, 9]));
    assert_eq!(english["hits"][0]["name"]["en"], "Coin Lockers");
    let near = h.ok("search.query", json!({ "text": "トイレ", "near": { "at": { "node_id": 204 }, "radius_m": 10.0 } }));
    assert_eq!(ids(&near), ["poi-restroom-acc"]);
    let walking = h.ok("search.query", json!({ "text": "トイレ", "rank_by_walking": { "from": { "poi_id": "poi-info" }, "profile": "step_free" } }));
    assert_eq!(ids(&walking)[0], "poi-restroom-acc");
    let costs: Vec<f64> = walking["hits"].as_array().unwrap().iter().map(|hit| hit["distance"].as_f64().unwrap()).collect();
    assert!(costs.windows(2).all(|w| w[0] <= w[1]));

    // Categories and paid filter.
    let cats = h.ok("search.categories", Value::Null);
    assert_eq!(cats["has_zones"], true);
    let chips = cats["chips"].as_array().unwrap();
    assert_eq!(chips.len(), 9);
    assert_eq!(chips[0]["id"], "restroom");
    assert_eq!(chips[0]["icon_id"], "toilet");
    assert_eq!(chips[0]["count"], 3);
    assert_eq!(ids(&h.ok("search.query", json!({ "category": "cafe" }))), ["poi-cafe"]);
    assert_eq!(ids(&h.ok("search.query", json!({ "category": "ticket_office" }))), ["poi-ticket-office"]);
    assert_eq!(ids(&h.ok("search.query", json!({ "paid": "paid" }))), ["poi-platform-1", "poi-gate"]);
    assert_eq!(ids(&h.ok("search.query", json!({ "paid": true }))), ["poi-platform-1", "poi-gate"]);
    assert!(!ids(&h.ok("search.query", json!({ "paid": "free" }))).contains(&"poi-platform-1".to_owned()));

    // Walking time: rows carry the route preview's seconds and the zone relation.
    let from = json!({ "node_id": 100 });
    let ranked = h.ok("search.query", json!({ "category": "restroom", "rank_by_walking": { "from": from, "profile": "fastest" } }));
    for hit in ranked["hits"].as_array().unwrap().iter().filter(|hit| hit["zone_relation"] == "same_zone") {
        let plan = h.ok("route.plan", json!({ "from": from, "to": { "poi_id": hit["poi_id"] }, "profile": "fastest", "now_unix_ms": 0, "guidance": false }));
        assert!((plan["duration_s"].as_f64().unwrap() - hit["walk_s"].as_f64().unwrap()).abs() <= 1.0, "{hit}");
        assert_eq!(hit["gate_crossings"], 0);
    }

    // Completion: categories above places.
    let complete = h.ok("search.complete", json!({ "text": "トイレ" }));
    assert_eq!(complete["completions"][0]["id"], "restroom");
    assert!(!complete["places"].as_array().unwrap().is_empty());

    // Nearest: one group per category, a same-zone hero, and recovery that keeps step-free.
    let nearest = h.ok("search.nearest", json!({ "categories": ["restroom", "locker"], "rank_by_walking": { "from": from } }));
    assert_eq!(nearest["position_known"], true);
    let groups = nearest["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0]["hero"]["zone_relation"], "same_zone");
    assert!(groups[0]["hits"].as_array().unwrap().len() as u64 <= groups[0]["count"].as_u64().unwrap());
    assert_eq!(h.ok("search.nearest", json!({ "categories": ["restroom"] }))["position_known"], false);
    assert_eq!(h.err("search.nearest", json!({ "categories": ["teleporter"] })), "unknown_category");
    let dead_end = h.ok("search.query", json!({ "category": "restroom", "accessible_only": true, "paid": "paid" }));
    if ids(&dead_end).is_empty() {
        let other = &dead_end["recovery"]["other_zone"];
        assert_eq!(other["paid"], "free");
        let outside = h.ok("search.query", json!({ "category": "restroom", "accessible_only": true, "paid": "free" }));
        assert_eq!(other["count"].as_u64(), Some(ids(&outside).len() as u64), "recovery keeps accessible_only");
    }
}

/// The demo station plus a restroom on B1 that only a short stair from
/// the first-aid room reaches.
fn demo_with_stairs_only_restroom() -> Vec<u8> {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let nodes = fixture.graph["nodes"].as_array_mut().unwrap();
    let mut landing = nodes.iter().find(|n| n["id"] == 302).unwrap().clone();
    landing["id"] = json!(999);
    nodes.push(landing);
    fixture.graph["edges"].as_array_mut().unwrap().push(json!({
        "id": 9_001, "from": 302, "to": 999, "cost_m": 5.0, "step_free": false, "one_way": false,
        "fare_gate": false, "paid_zone": false, "connector": "stairs", "asset_id": "stairs-b1-wc",
    }));
    let pois = fixture.pois["pois"].as_array_mut().unwrap();
    let mut restroom = pois.iter().find(|p| p["poi_id"] == "poi-firstaid").unwrap().clone();
    restroom["poi_id"] = json!("poi-restroom-stairs");
    restroom["name"] = json!({ "ja": "トイレ", "en": "Restroom" });
    restroom["category"] = json!("restroom");
    restroom["nearest_node_id"] = json!(999);
    pois.push(restroom);
    fixture.build()
}

fn poi_ids(result: &Value) -> Vec<String> {
    result["hits"].as_array().unwrap().iter().map(|hit| hit["poi_id"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn a_step_free_walking_rank_implies_step_free_results() {
    let h = Handles::open_bytes(demo_with_stairs_only_restroom());
    h.overlay(&[]);
    let rank = |profile: &str| json!({ "from": { "node_id": 100 }, "profile": profile });
    let stairs = "poi-restroom-stairs".to_owned();

    // Fastest finds the stairs-only restroom; a step-free rank never does, without `step_free_only`.
    assert!(poi_ids(&h.ok("search.query", json!({ "category": "restroom", "rank_by_walking": rank("fastest") }))).contains(&stairs));
    let step_free = h.ok("search.query", json!({ "category": "restroom", "rank_by_walking": rank("step_free") }));
    assert!(!poi_ids(&step_free).contains(&stairs));
    assert_eq!(poi_ids(&step_free).len(), 3);
    let completed = h.ok("search.complete", json!({ "text": "トイレ", "rank_by_walking": rank("step_free") }));
    assert_eq!(completed["completions"][0]["count"], 3);
    let nearest = h.ok("search.nearest", json!({ "categories": ["restroom"], "rank_by_walking": rank("step_free") }));
    assert_eq!(nearest["groups"][0]["count"], 3);

    // B1 has only the stairs restroom: a step-free rank finds nothing there, and the
    // other floors it offers count only step-free restrooms.
    let b1 = json!({ "category": "restroom", "level_id": "level-b1f", "exact_level": true });
    let with = |rank: Value| {
        let mut call = b1.clone();
        call["rank_by_walking"] = rank;
        call
    };
    assert_eq!(poi_ids(&h.ok("search.query", with(rank("fastest")))), std::slice::from_ref(&stairs));
    let dead_end = h.ok("search.query", with(rank("step_free")));
    assert!(poi_ids(&dead_end).is_empty());
    assert_eq!(dead_end["recovery"]["other_floors"]["count"], 3, "{dead_end}");
    let nearest =
        h.ok("search.nearest", json!({ "categories": ["restroom"], "level_id": "level-b1f", "exact_level": true, "rank_by_walking": rank("step_free") }));
    assert_eq!(nearest["groups"][0]["count"], 0);
    assert_eq!(nearest["groups"][0]["recovery"]["other_floors"]["count"], 3);

    // An elevator outage still reads as an outage, not as "never step-free".
    h.ok("asset.block", json!({ "asset_id": "ev-a" }));
    let aid = h.ok("search.nearest", json!({ "categories": ["firstaid"], "rank_by_walking": rank("step_free") }));
    assert_eq!(aid["groups"][0]["step_free_blocked_by_outage"], true, "{aid}");
    assert!(aid["groups"][0]["hero"].is_null());
}

#[test]
fn out_of_service_connectors_never_rank_first() {
    let h = Handles::open();
    h.overlay(&["ev-a"]);
    // From the lift's own landing it would be nearest of all.
    let from = json!({ "node_id": 110 });
    let all = h.ok("search.query", json!({ "text": "エ", "rank_by_walking": { "from": from, "profile": "fastest" } }));
    let hits = all["hits"].as_array().unwrap();
    let down = hits.iter().position(|hit| hit["out_of_service"] == true).expect("the lift is listed");
    assert!(hits[down..].iter().all(|hit| hit["out_of_service"] == true), "out of service sorts last");
    assert_eq!(hits[down]["poi_id"], "poi-elevator-a");
    assert_ne!(hits[0]["poi_id"], "poi-elevator-a");

    // Every lift down: no hero, and step-free reads it as an outage.
    let lifts = h.ok("search.nearest", json!({ "categories": ["elevator"], "rank_by_walking": { "from": { "node_id": 100 }, "profile": "step_free" } }));
    let group = &lifts["groups"][0];
    assert!(group["hero"].is_null());
    assert_eq!(group["hits"][0]["out_of_service"], true);
    assert_eq!(group["step_free_blocked_by_outage"], true, "{group}");
}

#[test]
fn search_query_demotes_out_of_service_lifts_before_the_limit() {
    let h = Handles::open();
    h.overlay(&["ev-a"]);
    let rank = json!({ "from": { "node_id": 110 }, "profile": "fastest" });
    let one = h.ok("search.query", json!({ "text": "エ", "rank_by_walking": rank, "limit": 1 }));
    let hits = one["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_ne!(hits[0]["poi_id"], "poi-elevator-a", "a broken lift never takes the only row: {one}");
    assert_eq!(hits[0]["out_of_service"], false);
}

#[test]
fn five_languages_resolve_in_rust_with_the_japanese_sign_second_line() {
    let h = Handles::open();
    let display = |id: &str, lang: &str| h.ok("poi.get", json!({ "poi_id": id, "lang": lang }))["display"].clone();

    let gate = display("poi-gate", "en");
    assert_eq!((gate["name"].as_str(), gate["secondary_ja"].as_str()), (Some("Central Gate"), Some("中央改札")));
    for lang in ["zh-Hant", "zh-Hans", "zh-TW"] {
        let gate = display("poi-gate", lang);
        assert_eq!(gate["name"], "中央改札", "{lang}: Kanji signage reads in Chinese");
        assert!(gate["secondary_ja"].is_null(), "{lang}: already the sign");
    }
    assert_eq!(display("poi-gate", "zh-HK")["lang"], "zh-Hant");
    let gate = display("poi-gate", "ko");
    assert_eq!((gate["name"].as_str(), gate["secondary_ja"].as_str()), (Some("Central Gate"), Some("中央改札")));
    assert!(display("poi-gate", "ja")["secondary_ja"].is_null());
    assert_eq!(gate["is_machine"], false);
    assert_eq!(gate["level"]["text"], "2F");

    // Kana is not signage a Chinese reader matches: English, with the sign under it.
    let lift = display("poi-elevator-a", "zh-Hans");
    assert_eq!((lift["name"].as_str(), lift["secondary_ja"].as_str()), (Some("Elevator"), Some("エレベーター")));
    let cafe = display("poi-cafe", "zh-Hant");
    assert_eq!((cafe["name"].as_str(), cafe["secondary_ja"].as_str()), (Some("Cafe Midori"), Some("カフェ ミドリ")));

    // Every name map carries the five languages already resolved, so existing ja/en callers read what they did.
    let pois = h.ok("search.query", json!({ "text": "改札", "lang": "ko" }));
    let hit = &pois["hits"][0];
    assert_eq!(hit["name"], json!({ "ja": "中央改札", "en": "Central Gate", "zh-Hant": "中央改札", "zh-Hans": "中央改札", "ko": "Central Gate" }));
    assert_eq!(hit["display"]["secondary_ja"], "中央改札");
    assert!(h.ok("search.query", json!({ "text": "改札" }))["hits"][0].get("display").is_none(), "no lang, no new fields");

    let info = h.ok("station.info", json!({ "lang": "en" }));
    assert_eq!(info["lang"], "en");
    assert_eq!(info["name"]["text"], "Demo Central");
    assert_eq!(info["name"]["secondary_ja"], "デモ中央");
    assert_eq!(h.ok("station.info", Value::Null)["name"]["text"], "デモ中央");
    assert_eq!(h.err("poi.get", json!({ "poi_id": "poi-nope" })), "unknown_poi");
}

#[test]
fn errors_are_typed_and_never_unwind() {
    let h = Handles::open();
    assert_eq!(h.err("no.such.method", Value::Null), "unknown_method");
    assert_eq!(h.err("route.plan", Value::Null), "invalid_request");
    assert_eq!(h.err("route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 201 }, "profile": "step_free" })), "invalid_request");
    assert_eq!(
        h.err("route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 201 }, "profile": "teleport", "now_unix_ms": 0 })),
        "invalid_request"
    );
    assert_eq!(h.err("route.plan", route_request(100, 7_777, "fastest")), "unknown_node");
    assert_eq!(
        h.err("route.plan", json!({ "from": { "poi_id": "poi-nope" }, "to": { "node_id": 201 }, "profile": "fastest", "now_unix_ms": 0 })),
        "unknown_poi"
    );
    assert_eq!(
        h.err(
            "route.plan",
            json!({ "from": { "x": 0.0, "y": 0.0, "level_id": "level-77f" }, "to": { "node_id": 201 }, "profile": "fastest", "now_unix_ms": 0 })
        ),
        "unknown_level"
    );
    assert_eq!(
        h.err(
            "route.plan",
            json!({ "from": { "x": 900.0, "y": 900.0, "level_id": "level-1f" }, "to": { "node_id": 201 }, "profile": "fastest", "now_unix_ms": 0 })
        ),
        "no_node_nearby"
    );
    assert_eq!(h.err("route.plan", json!({ "from": { "x": 1.0 }, "to": { "node_id": 201 }, "profile": "fastest", "now_unix_ms": 0 })), "invalid_request");
    assert_eq!(h.err("asset.block", json!({ "asset_id": "ev-zz" })), "unknown_asset");
    assert_eq!(h.err("search.query", json!({ "category": "spaceport" })), "unknown_category");
    assert_eq!(h.err("search.query", json!({ "text": "x", "surprise": 1 })), "invalid_request");
    assert_eq!(h.err("overlay.apply", json!({ "station_id": "demo-elsewhere" })), "overlay_station_mismatch");
    assert_eq!(h.err("overlay.apply", Value::Null), "overlay_malformed");
    assert_eq!(h.err("route.reroute_avoiding", json!({ "request": route_request(100, 201, "step_free") })), "invalid_request");
    assert_eq!(h.err("route.reroute_avoiding", json!({ "asset_id": "ev-zz", "request": route_request(100, 201, "step_free") })), "unknown_asset");

    // Null and malformed arguments are reported, not dereferenced.
    let method = CString::new("session.fence").unwrap();
    let mut out = empty();
    assert_eq!(unsafe { knz_session_call(ptr::null(), method.as_ptr(), ptr::null(), 0, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");
    let mut out = empty();
    assert_eq!(unsafe { knz_session_call(h.session, ptr::null(), ptr::null(), 0, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");
    // A caller that does not want the JSON may pass no buffer at all.
    assert_eq!(unsafe { knz_session_call(h.session, method.as_ptr(), ptr::null(), 0, ptr::null_mut()) }, KNZ_OK);
    let not_utf8 = [0xFFu8, 0xFE, 0x00];
    let mut out = empty();
    assert_eq!(unsafe { knz_session_call(h.session, not_utf8.as_ptr().cast(), ptr::null(), 0, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");

    unsafe {
        assert!(knz_session_new(ptr::null()).is_null());
        assert!(knz_package_clone(ptr::null()).is_null());
        assert_eq!(knz_package_generation(ptr::null()), 0);
        knz_package_free(ptr::null_mut());
        knz_session_free(ptr::null_mut());
        knz_buffer_free(empty());
    }

    // Bad archives come back as typed errors with no handle.
    let (mut package, mut out) = (ptr::null_mut(), empty());
    let junk = b"definitely not a package";
    assert_eq!(unsafe { knz_package_open_bytes(junk.as_ptr(), junk.len(), KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "not_a_zip");
    assert!(package.is_null());
    let mut out = empty();
    assert_eq!(unsafe { knz_package_open_bytes(h.bytes.as_ptr(), h.bytes.len(), 99, &mut package, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");
    let mut out = empty();
    assert_eq!(unsafe { knz_package_open_bytes(h.bytes.as_ptr(), h.bytes.len(), KNZ_VERIFY_FULL, ptr::null_mut(), &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");
}

/// A v1.0 export names its connectors by unit; the gate has none, and the
/// host is told a server overlay cannot reach it.
#[test]
fn info_reports_connectors_a_server_overlay_cannot_target() {
    let package = Package::from_vec(demo_station(&DemoOptions::v1_0()).build(), Verify::Full).unwrap();
    let info = package.info();
    assert_eq!(info["anonymous_connectors"], json!({ "edges": 1, "elevator_edges": 0, "assets": 1 }));
    let anonymous: Vec<&Value> = info["assets"].as_array().unwrap().iter().filter(|a| a["anonymous"] == true).collect();
    assert_eq!(anonymous.len(), 1);
    assert!(anonymous[0]["fare_gate"] == true && anonymous[0]["asset_id"].as_str().unwrap().starts_with("edge:"));
    assert!(info["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("server overlay cannot target")));
}

/// A level the graph reaches but `manifest.floors` leaves out has no storey:
/// it stays off `floors` (the floor rail), and its IMDF name labels it.
#[test]
fn info_keeps_graph_only_levels_off_the_floors() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph["nodes"][0]["level_id"] = json!("level-roof-0001");
    let roof = json!({ "type": "Feature", "id": "level-roof-0001", "feature_type": "level", "geometry": null, "properties": { "ordinal": 9, "short_name": { "en": "RF", "ja": "RF" } } });
    fixture.texts.push(("imdf/level.geojson".to_owned(), serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": [roof] })).unwrap()));
    let info = Package::from_vec(fixture.build(), Verify::Full).unwrap().info();
    let floors = info["floors"].as_array().unwrap();
    assert_eq!(floors.len(), 3, "one entry per floor mesh");
    assert!(floors.iter().all(|f| f["glb"]["path"].is_string() && f["canonical_level_id"] != "level-roof-0001"));
    let levels = info["levels"].as_array().unwrap();
    let roof = levels.iter().find(|l| l["level_id"] == "level-roof-0001").unwrap();
    assert_eq!((&roof["short_name"], &roof["floor"], &roof["in_manifest"]), (&json!("RF"), &Value::Null, &json!(false)));
    for level in levels.iter().filter(|l| l["in_manifest"] == true) {
        let floor = &floors[level["floor"].as_u64().unwrap() as usize];
        assert!(floor["level_ids"].as_array().unwrap().contains(&level["level_id"]), "a level's floor index points at its storey");
    }
}

/// v1.2 manifest entries reach the host through `info`.
#[test]
fn info_reports_v1_2_manifest_entries() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.manifest["schema_version"] = json!("1.2");
    fixture.manifest["entries"]["circulation_spec"] = json!("3d/circulation_spec.json");
    fixture.manifest["entries"]["prop_instances"] = json!("3d/instances.json");
    fixture.manifest["asset_catalog_version"] = json!("stanavi-props-v1");
    fixture.manifest["mesh_encoding"] = json!({ "quantized": true, "vertex_stride_bytes": 20 });
    let info = Package::from_vec(fixture.build(), Verify::Full).unwrap().info();
    assert_eq!(info["schema_version"], "1.2");
    assert_eq!((&info["circulation_spec"], &info["prop_instances"]), (&json!("3d/circulation_spec.json"), &json!("3d/instances.json")));
    assert_eq!(info["asset_catalog_version"], "stanavi-props-v1");
    assert_eq!(info["mesh_encoding"]["vertex_stride_bytes"], 20);
    assert!(info["circulation_fallback_glb"].is_null());

    let v1_1 = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap().info();
    assert!(v1_1["circulation_spec"].is_null() && v1_1["asset_catalog_version"].is_null() && v1_1["mesh_encoding"].is_null());
}

#[test]
fn summary_and_floor_meshes_by_level() {
    let bytes = demo_station(&DemoOptions::v1_1()).build();
    let package = Package::from_vec(bytes.clone(), Verify::Full).unwrap();
    let summary = package.summary();
    assert_eq!((summary.station_id.as_str(), summary.schema_version.as_str()), ("demo-central", "1.1"));
    assert_eq!((summary.name_ja.as_str(), summary.name_en.as_str()), ("デモ中央", "Demo Central"));
    assert_eq!((summary.raw_floor_count, summary.dedup_floor_count), (4, 3), "the annex shares the 1F mesh");
    assert_eq!((summary.node_count, summary.edge_count, summary.poi_count), (35, 43, 19));
    assert!(summary.all_store_aligned_64);
    assert!(!Package::from_vec(demo_station(&DemoOptions::v1_0()).build(), Verify::Full).unwrap().summary().all_store_aligned_64);

    // Both 1F levels resolve to one mesh, at the offset the host can view in place.
    let (main, annex) = (package.floor_glb("level-1f").unwrap(), package.floor_glb("level-1f-annex").unwrap());
    assert_eq!((main.file_offset, main.bytes.len()), (annex.file_offset, annex.bytes.len()));
    assert_eq!(main.bytes.as_ptr(), package.glb("3d/floors/1f.glb").unwrap().bytes.as_ptr());
    assert_eq!(main.bytes, &bytes[main.file_offset as usize..main.file_offset as usize + main.bytes.len()]);
    assert!(main.aligned && main.file_offset % 64 == 0);
    assert_ne!(package.floor_glb("level-2f").unwrap().file_offset, main.file_offset);
    assert_eq!(package.floor_glb("level-9f").unwrap_err().code, "unknown_level");
}

#[test]
fn a_staged_package_commits_between_trips() {
    let h = Handles::open();
    let stage = |package: *const KnzPackage| {
        let mut out = empty();
        let status = unsafe { knz_session_stage_package(h.session, package, &mut out) };
        (status, take(out))
    };
    let old_generation = unsafe { knz_package_generation(h.package) };
    h.overlay(&[]);
    let before = h.ok("route.plan", route_request(100, 201, "step_free"));
    assert_eq!(before["fence"]["package_generation"].as_u64(), Some(old_generation));

    // Nothing staged yet; the package already pinned is not an update.
    assert_eq!(h.ok("package.commit_staged", Value::Null)["committed"], false);
    let (status, refused) = stage(h.package);
    assert_eq!((status, &refused["staged"]), (KNZ_OK, &json!(false)));
    let (status, error) = stage(ptr::null());
    assert_eq!((status, &error["code"]), (KNZ_ERROR, &json!("invalid_argument")));

    // The update: elevator A no longer reaches 2F.
    let mut updated = demo_station(&DemoOptions::v1_1());
    updated.graph["edges"].as_array_mut().unwrap().retain(|e| !(e["asset_id"] == json!("ev-a") && e["to"] == json!(210)));
    let bytes = updated.build();
    let (mut update, mut out) = (ptr::null_mut(), empty());
    assert_eq!(unsafe { knz_package_open_bytes(bytes.as_ptr(), bytes.len(), KNZ_VERIFY_FULL, &mut update, &mut out) }, KNZ_OK);
    let new_generation = take(out)["generation"].as_u64().unwrap();

    let (status, staged) = stage(update);
    assert_eq!((status, &staged["staged"]), (KNZ_OK, &json!(true)));
    assert_eq!(staged["fence"], before["fence"], "staging leaves the trip in progress alone");
    // The session keeps the staged package alive without the handle.
    unsafe { knz_package_free(update) };
    let during = h.ok("route.plan", route_request(100, 201, "step_free"));
    assert_eq!(during["fence"], before["fence"]);
    assert_eq!(h.ok("track.update", json!({ "x": 0.0, "y": 0.0, "level_id": "level-1f" }))["route_is_current"], true);

    let commit = h.ok("package.commit_staged", Value::Null);
    assert_eq!(commit["committed"], true);
    assert_eq!(commit["fence"], json!({ "package_generation": new_generation, "overlay_revision": 0 }));
    assert!(new_generation > old_generation);
    assert_eq!(h.ok("session.fence", Value::Null), commit["fence"]);
    assert_eq!(h.ok("package.commit_staged", Value::Null)["committed"], false);
    // The guidance belonged to the replaced package.
    assert_eq!(h.err("track.update", json!({ "x": 0.0, "y": 0.0 })), "no_active_route");

    // Routes now come from the update, flagged stale until the overlay is applied again.
    let after = h.ok("route.plan", route_request(100, 201, "step_free"));
    assert_eq!((&after["outcome"], &after["stale_overlay_warning"]), (&json!("route"), &json!(true)));
    assert_eq!(after["fence"]["package_generation"].as_u64(), Some(new_generation));
    let assets: Vec<&str> = after["guidance"]["steps"].as_array().unwrap().iter().filter_map(|s| s["asset_id"].as_str()).collect();
    assert_eq!(assets, ["ev-b"]);
    h.overlay(&[]);
    assert_eq!(h.ok("route.plan", route_request(100, 201, "step_free"))["stale_overlay_warning"], false);
}

#[test]
fn route_warnings_follow_the_active_route_and_overlay_freshness() {
    let now = |ms: i64| json!({ "now_unix_ms": ms });
    let h = Handles::open();
    assert_eq!(h.err("route.warnings", now(NOW_MS)), "no_active_route");

    // Every step-free edge of the v1.1 station states its width.
    let measured = h.ok("route.plan", route_request(100, 201, "step_free"));
    assert_eq!(measured["width_unverified"], false);
    let offline = h.ok("route.warnings", now(NOW_MS));
    assert_eq!((&offline["stale_overlay_warning"], &offline["width_unverified"]), (&json!(true), &json!(false)));

    // Freshness is read at the asked time, not frozen at plan time.
    h.overlay(&[]);
    assert_eq!(h.ok("route.warnings", now(NOW_MS))["stale_overlay_warning"], false);
    assert_eq!(h.ok("route.warnings", now(NOW_MS + 600_001))["stale_overlay_warning"], true);
    h.ok("route.clear", Value::Null);
    assert_eq!(h.err("route.warnings", now(NOW_MS)), "no_active_route");

    // Schema 1.0 states no widths: a step-free route cannot confirm its clearance, a fastest one needs none.
    let legacy = Handles::open_bytes(demo_station(&DemoOptions::v1_0()).build());
    let unknown = legacy.ok("route.plan", route_request(100, 201, "step_free"));
    assert_eq!(unknown["width_unverified"], true);
    assert_eq!(legacy.ok("route.warnings", now(NOW_MS))["width_unverified"], true);
    // A preview leaves the active route's warnings alone; a guided plan replaces them.
    let mut preview = route_request(100, 201, "fastest");
    preview["guidance"] = json!(false);
    assert_eq!(legacy.ok("route.plan", preview)["width_unverified"], false);
    assert_eq!(legacy.ok("route.warnings", now(NOW_MS))["width_unverified"], true);
    legacy.ok("route.plan", route_request(100, 201, "fastest"));
    assert_eq!(legacy.ok("route.warnings", now(NOW_MS))["width_unverified"], false);
}

#[test]
fn file_backed_package_outlives_its_handle_through_a_session() {
    let bytes = demo_station(&DemoOptions::v1_1()).build();
    let path = std::env::temp_dir().join(format!("knz-ffi-test-{}.knznav", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let c_path = CString::new(path.to_str().unwrap()).unwrap();

    let (mut package, mut out) = (ptr::null_mut(), empty());
    let status = unsafe { knz_package_open(c_path.as_ptr(), KNZ_VERIFY_INDEX, &mut package, &mut out) };
    std::fs::remove_file(&path).unwrap();
    let info = take(out);
    assert_eq!(status, KNZ_OK, "{info}");
    assert_eq!((info["memory_mapped"].clone(), info["verification"]["mode"].clone()), (json!(true), json!("index")));

    let clone = unsafe { knz_package_clone(package) };
    assert_eq!(unsafe { knz_package_generation(clone) }, unsafe { knz_package_generation(package) });
    let session = unsafe { knz_session_new(package) };

    // Take a mesh view through the clone, then drop the original handle.
    let mesh = CString::new("3d/circulation.glb").unwrap();
    let mut slice = KnzSlice { ptr: ptr::null(), len: 0, file_offset: 0, aligned: 0 };
    assert_eq!(unsafe { knz_package_glb(clone, mesh.as_ptr(), &mut slice, ptr::null_mut()) }, KNZ_OK);
    unsafe { knz_package_free(package) };
    let view = unsafe { std::slice::from_raw_parts(slice.ptr, slice.len) };
    assert_eq!(view, &bytes[slice.file_offset as usize..slice.file_offset as usize + slice.len], "the mapping is still alive");

    // The session pins the package too: it keeps routing with every handle gone.
    unsafe { knz_package_free(clone) };
    let method = CString::new("route.plan").unwrap();
    let payload = serde_json::to_vec(&route_request(100, 201, "shortest")).unwrap();
    let mut out = empty();
    assert_eq!(unsafe { knz_session_call(session, method.as_ptr(), payload.as_ptr(), payload.len(), &mut out) }, KNZ_OK);
    assert_eq!(take(out)["outcome"], "route");
    unsafe { knz_session_free(session) };

    let mut out = empty();
    assert_eq!(unsafe { knz_package_open(c_path.as_ptr(), KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "io");
}

#[test]
fn sessions_are_callable_from_several_threads() {
    let h = Handles::open();
    struct Shared(*const KnzSession);
    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}
    let shared = std::sync::Arc::new(Shared(h.session));

    let workers: Vec<_> = (0..4)
        .map(|i| {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let method = CString::new(if i % 2 == 0 { "route.plan" } else { "search.query" }).unwrap();
                let payload = serde_json::to_vec(&if i % 2 == 0 { route_request(100, 241, "step_free") } else { json!({ "text": "トイレ" }) }).unwrap();
                for _ in 0..50 {
                    let mut out = empty();
                    assert_eq!(unsafe { knz_session_call(shared.0, method.as_ptr(), payload.as_ptr(), payload.len(), &mut out) }, KNZ_OK);
                    take(out);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
}

/// An out-parameter as a careless caller leaves it: pointing nowhere valid.
fn stale() -> KnzBuffer {
    KnzBuffer { ptr: ptr::NonNull::dangling().as_ptr(), len: 7, cap: 7 }
}

#[test]
fn out_parameters_are_zeroed_whatever_fails() {
    let nowhere = ptr::NonNull::<KnzPackage>::dangling().as_ptr();

    // Every way of failing to open leaves a null handle behind, never the caller's stale pointer.
    let (mut package, mut out) = (nowhere, stale());
    assert_eq!(unsafe { knz_package_open_bytes(ptr::null(), 16, KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_ERROR);
    assert!(package.is_null());
    assert_eq!(take(out)["code"], "invalid_argument");

    let junk = [0u8; 64];
    let (mut package, mut out) = (nowhere, stale());
    assert_eq!(unsafe { knz_package_open_bytes(junk.as_ptr(), junk.len(), KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_ERROR);
    assert!(package.is_null());
    assert!(take(out)["code"].is_string());

    let (mut package, mut out) = (nowhere, stale());
    assert_eq!(unsafe { knz_package_open_bytes(junk.as_ptr(), junk.len(), 99, &mut package, &mut out) }, KNZ_ERROR);
    assert!(package.is_null());
    assert_eq!(take(out)["code"], "invalid_argument");

    let path = CString::new("/nonexistent/station.knznav").unwrap();
    let (mut package, mut out) = (nowhere, stale());
    assert_eq!(unsafe { knz_package_open(path.as_ptr(), KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_ERROR);
    assert!(package.is_null());
    assert!(take(out)["code"].is_string());

    let h = Handles::open();
    let stale_slice = || KnzSlice { ptr: ptr::NonNull::dangling().as_ptr(), len: 99, file_offset: 99, aligned: 1 };
    let missing = CString::new("3d/floors/9f.glb").unwrap();
    let (mut slice, mut out) = (stale_slice(), stale());
    assert_eq!(unsafe { knz_package_glb(h.package, missing.as_ptr(), &mut slice, &mut out) }, KNZ_ERROR);
    assert_eq!((slice.ptr, slice.len, slice.file_offset, slice.aligned), (ptr::null(), 0, 0, 0));
    assert_eq!(take(out)["code"], "missing_entry");

    let (mut slice, mut out) = (stale_slice(), stale());
    assert_eq!(unsafe { knz_package_glb(ptr::null(), missing.as_ptr(), &mut slice, &mut out) }, KNZ_ERROR);
    assert!(slice.ptr.is_null() && slice.len == 0);
    assert_eq!(take(out)["code"], "invalid_argument");

    // On success `out` carries nothing, and is left safe to free unconditionally.
    let floor = CString::new(h.info["floors"][0]["glb"]["path"].as_str().unwrap()).unwrap();
    let (mut slice, mut out) = (stale_slice(), stale());
    assert_eq!(unsafe { knz_package_glb(h.package, floor.as_ptr(), &mut slice, &mut out) }, KNZ_OK);
    assert!(!slice.ptr.is_null() && slice.len > 0);
    assert!(out.ptr.is_null() && out.len == 0 && out.cap == 0);
    unsafe { knz_buffer_free(out) };
}

#[test]
fn a_null_payload_with_a_length_and_an_oversized_payload_are_refused_unread() {
    let h = Handles::open();
    let method = CString::new("session.fence").unwrap();

    let mut out = stale();
    assert_eq!(unsafe { knz_session_call(h.session, method.as_ptr(), ptr::null(), 12, &mut out) }, KNZ_ERROR);
    let error = take(out);
    assert_eq!(error["code"], "invalid_argument");
    assert!(error["message"].as_str().unwrap().contains("12"), "{error}");

    // Null with no length is the documented way to send no payload.
    let mut out = stale();
    assert_eq!(unsafe { knz_session_call(h.session, method.as_ptr(), ptr::null(), 0, &mut out) }, KNZ_OK);
    assert!(take(out)["package_generation"].is_u64());

    // The size is checked before the pointer is: these would fault if a single byte were read.
    let nowhere = ptr::NonNull::<u8>::dangling().as_ptr();
    let mut out = stale();
    assert_eq!(unsafe { knz_session_call(h.session, method.as_ptr(), nowhere, KNZ_MAX_CALL_BYTES + 1, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "payload_too_large");

    let (mut package, mut out) = (ptr::NonNull::<KnzPackage>::dangling().as_ptr(), stale());
    assert_eq!(unsafe { knz_package_open_bytes(nowhere, KNZ_MAX_PACKAGE_BYTES + 1, KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_ERROR);
    assert!(package.is_null());
    assert_eq!(take(out)["code"], "payload_too_large");

    // The session is untouched by any of it.
    assert_eq!(h.ok("route.plan", route_request(100, 201, "shortest"))["outcome"], "route");
}

/// Names followed by `(` in C text, comments skipped.
fn declared(header: &str) -> std::collections::BTreeSet<String> {
    let mut code = String::new();
    let mut rest = header;
    while let Some((before, after)) = rest.split_once("/*") {
        code.push_str(before);
        code.push(' ');
        rest = after.split_once("*/").map_or("", |(_, tail)| tail);
    }
    code.push_str(rest);
    let name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    let mut names = std::collections::BTreeSet::new();
    for (at, _) in code.match_indices("knz_") {
        let end = at + code[at..].find(|c: char| !name(c)).unwrap_or(code.len() - at);
        if code[end..].starts_with('(') {
            names.insert(code[at..end].to_owned());
        }
    }
    names
}

/// Names of the `extern "C"` functions a Rust source file exports.
fn exported(source: &str) -> std::collections::BTreeSet<String> {
    let marker = "extern \"C\" fn ";
    source.match_indices(marker).map(|(at, _)| &source[at + marker.len()..]).map(|rest| rest[..rest.find(['(', '<']).unwrap()].to_owned()).collect()
}

/// Method names a dispatcher matches on: `"family.name" =>` at the start of a line.
fn dispatched(source: &str) -> std::collections::BTreeSet<&str> {
    let arms = source.lines().map(str::trim_start).filter_map(|line| line.strip_prefix('"')?.split_once("\" =>").map(|(method, _)| method));
    arms.filter(|method| method.contains('.') && !method.contains('"')).collect()
}

#[test]
fn the_header_declares_what_the_library_exports_and_documents_every_method() {
    let header = include_str!("../../include/knz_ffi.h");
    assert!(header.contains(&format!("#define KNZ_ABI_VERSION {}u", crate::ABI_VERSION)));
    assert!(header.contains("#define KNZ_MAX_CALL_BYTES ((size_t)16 << 20)") && KNZ_MAX_CALL_BYTES == 16 << 20);
    assert!(header.contains("#define KNZ_MAX_PACKAGE_BYTES ((size_t)512 << 20)") && KNZ_MAX_PACKAGE_BYTES == 512 << 20);

    // The map lives behind KNZ_FFI_RENDER, as its symbols live behind the `render` feature.
    let (core, rest) = header.split_once("#ifdef KNZ_FFI_RENDER").expect("a render block");
    let (render, tail) = rest.split_once("#endif /* KNZ_FFI_RENDER */").expect("the render block ends");
    assert_eq!(declared(&format!("{core}{tail}")), exported(include_str!("../c_abi.rs")));
    assert_eq!(declared(render), exported(include_str!("map.rs")));
    assert!(declared(render).iter().all(|name| name.starts_with("knz_map_")));

    let session = dispatched(include_str!("../api.rs"));
    let position = dispatched(include_str!("../position.rs"));
    let map = dispatched(include_str!("../map.rs"));
    assert_eq!(position.len(), 16, "{position:?}");
    assert!(position.iter().all(|m| m.starts_with("position.")) && map.iter().all(|m| m.starts_with("map.")));
    assert!(session.contains("route.plan") && map.contains("map.pick"));
    for method in session.iter().chain(&position) {
        assert!(core.contains(&format!("\"{method}\"")), "{method} is not documented in knz_ffi.h");
    }
    for method in &map {
        assert!(render.contains(&format!("\"{method}\"")), "{method} is not documented in knz_ffi.h");
    }
}

#[test]
fn assisted_profile_round_trips_through_ffi_route_search_and_nav() {
    let h = Handles::open();
    let planned = h.ok("route.plan", route_request(100, 201, "assisted"));
    assert_eq!(planned["outcome"], "route");
    assert_eq!(planned["profile"], "assisted");

    let ranked = h.ok("search.query", json!({ "category": "restroom", "rank_by_walking": { "from": { "node_id": 100 }, "profile": "assisted" } }));
    assert!(!ranked["hits"].as_array().unwrap().is_empty());

    let started = h.ok("nav.start", json!({ "profile": "assisted", "now_ms": 0 }));
    assert_eq!(started["nav"]["phase"]["kind"], "guiding");
}

#[test]
fn duplicate_json_keys_fail_without_mutating_route_or_guidance() {
    let call_raw = |h: &Handles, method: &str, raw: &str| {
        let method = CString::new(method).unwrap();
        let mut out = empty();
        let status = unsafe { knz_session_call(h.session, method.as_ptr(), raw.as_ptr(), raw.len(), &mut out) };
        (status, take(out))
    };

    // Control: a single unambiguous step_free route uses the elevator and activates guidance.
    let control = Handles::open();
    let valid_step_free = format!(r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","now_unix_ms":{NOW_MS}}}"#);
    let (status, value) = call_raw(&control, "route.plan", &valid_step_free);
    assert_eq!(status, KNZ_OK);
    assert_eq!(value["profile"], "step_free");
    assert!(value["guidance"]["steps"].as_array().unwrap().iter().any(|s| s["maneuver"] == "take_elevator"));
    assert!(!control.ok("nav.guidance", json!({}))["guidance"].is_null());

    // Duplicate known keys (plain, JSON-escaped, nested, and open-schema structs) must fail with invalid_request
    // and never activate guidance or mutate session state.
    for (method, raw) in [
        ("route.plan", format!(r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","profile":"fastest","now_unix_ms":{NOW_MS}}}"#)),
        ("route.plan", format!(r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","profil\u0065":"fastest","now_unix_ms":{NOW_MS}}}"#)),
        (
            "route.plan",
            format!(r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","guidance":false,"guidance":true,"now_unix_ms":{NOW_MS}}}"#),
        ),
        ("route.plan", format!(r#"{{"from":{{"node_id":241,"node_id":100}},"to":{{"node_id":241}},"profile":"fastest","now_unix_ms":{NOW_MS}}}"#)),
        (
            "route.plan",
            format!(
                r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","now_unix_ms":{NOW_MS},"labels":{{"origin":{{"ja":"A","ja":"B"}}}}}}"#
            ),
        ),
        (
            "route.plan",
            format!(
                r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","now_unix_ms":{NOW_MS},"labels":{{"origin":{{"ja":"A"}},"origin":{{"ja":"B"}}}}}}"#
            ),
        ),
        ("position.pin", format!(r#"{{"at":{{"node_id":241,"node_id":100}},"timestamp_ms":{NOW_MS}}}"#)),
        ("asset.block", r#"{"asset_id":"ev-a","asset_id":"ev-b"}"#.to_owned()),
        ("overlay.status", format!(r#"{{"now_unix_ms":{NOW_MS},"now_unix_ms":{NOW_MS}}}"#)),
    ] {
        let fresh = Handles::open();
        let (status, err) = call_raw(&fresh, method, &raw);
        assert_eq!(status, KNZ_ERROR, "{method} {raw}: {err}");
        assert_eq!(err["code"], "invalid_request", "{method} {raw}: {err}");
        assert!(err["message"].as_str().is_some_and(|m| !m.is_empty()));
        assert!(fresh.ok("nav.guidance", json!({}))["guidance"].is_null(), "{method} must not activate guidance");
    }

    // Prior active step_free guidance must survive a rejected duplicate-key route.plan call untouched.
    let dup_profile = format!(r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","profile":"fastest","now_unix_ms":{NOW_MS}}}"#);
    let (status, err) = call_raw(&control, "route.plan", &dup_profile);
    assert_eq!(status, KNZ_ERROR);
    assert_eq!(err["code"], "invalid_request");
    let after = control.ok("nav.guidance", json!({}));
    assert!(!after["guidance"].is_null());
    let maneuvers: Vec<_> = after["guidance"]["steps"].as_array().unwrap().iter().map(|s| s["maneuver"].as_str().unwrap()).collect();
    assert!(maneuvers.contains(&"take_elevator") && !maneuvers.contains(&"take_stairs"), "{maneuvers:?}");

    // Open-schema structs (LabelIn, AssetCall, NowCall) continue to ignore unknown fields, including duplicates.
    let valid_open = format!(
        r#"{{"from":{{"node_id":100}},"to":{{"node_id":241}},"profile":"step_free","now_unix_ms":{NOW_MS},"labels":{{"origin":{{"ja":"西口","en":"West","zh-Hant":"西門","zh-Hant":"西門2"}}}}}}"#
    );
    let (status, ok) = call_raw(&control, "route.plan", &valid_open);
    assert_eq!(status, KNZ_OK, "{ok}");
    assert_eq!(ok["profile"], "step_free");
    let (status, ok) = call_raw(&control, "overlay.status", &format!(r#"{{"now_unix_ms":{NOW_MS},"extra":1,"extra":2}}"#));
    assert_eq!(status, KNZ_OK, "{ok}");
}
