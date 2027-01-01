//! The contract of `KnzTransit`, through [`TransitSession::call`] alone: what
//! a host sends and gets back for each method, what is refused, and the demo
//! of SPEC §12 played over the JSON wire with two real sessions.

use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;

use knz_core::package::Verify;
use knz_core::testkit::{rfc3339, sha256_tag};
use knz_scene::testkit::synthetic_world;
use knz_transit::provider::{demo, demo_live_doc, demo_network_doc};
use serde_json::{json, Value};

use super::TransitSession;
use crate::api::journey_tests::{FASTEST, LIFTS_OUT, STEP_FREE};
use crate::api::{ApiError, Package, Session};

const A: &str = "synthetic-transit-a";
const B: &str = "synthetic-transit-b";
const ENTRANCE: u32 = 100;
/// Platform access nodes of cars 6 to 1.
const CARS: [u32; 6] = [412, 431, 432, 433, 434, 411];
const T: i64 = demo::T_UNIX_MS;
const METHODS: [&str; 9] = [
    "transit.load",
    "transit.push_live",
    "transit.offers",
    "transit.frame",
    "journey.start",
    "journey.event",
    "journey.reply",
    "journey.state",
    "journey.restore",
];

fn world(file: &str) -> &'static [u8] {
    static FILES: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
    &FILES.get_or_init(synthetic_world)[file]
}

fn package(station: &str) -> Package {
    Package::from_vec(world(&format!("{station}.knznav")).to_vec(), Verify::Full).unwrap()
}

fn sha(station: &str) -> String {
    sha256_tag(world(&format!("{station}.knznav"))).trim_start_matches("sha256:").to_owned()
}

fn calibration(station: &str) -> Value {
    serde_json::from_slice(world(&format!("{station}.transit-calibration.v1.json"))).unwrap()
}

/// `doc` with the ids of a line that is not the demo's: what a public source would send.
fn issued(doc: &Value) -> Value {
    serde_json::from_str(&doc.to_string().replace(":Synthetic.", ":Example.")).unwrap()
}

/// The fixture with evidence a surveyor could have given, as a real station's would read.
fn surveyed(station: &str) -> Value {
    let mut doc = issued(&calibration(station));
    for face in doc["faces"].as_array_mut().unwrap() {
        for formation in face["formations"].as_array_mut().unwrap() {
            formation["stop_evidence"] = json!("field_survey");
            formation["numbering_evidence"] = json!("field_survey");
        }
    }
    doc
}

/// The demo's timetable as if a public source had issued it.
fn public_network() -> Value {
    let mut doc = issued(&serde_json::to_value(demo_network_doc()).unwrap());
    doc["source"]["host_tier"] = json!("public");
    doc
}

/// Another export of `station`: the same content in an archive with other bytes.
fn new_export(station: &str) -> (Package, String) {
    let mut bytes = world(&format!("{station}.knznav")).to_vec();
    let comment_len = bytes.len() - 2;
    bytes[comment_len] = 1;
    bytes.push(b'2');
    let sha = sha256_tag(&bytes).trim_start_matches("sha256:").to_owned();
    (Package::from_vec(bytes, Verify::Full).unwrap(), sha)
}

fn live(now: i64) -> Value {
    serde_json::to_value(demo_live_doc(now)).unwrap()
}

fn try_call(t: &mut TransitSession, method: &str, payload: &Value) -> Result<Value, ApiError> {
    t.call(method, payload.to_string().as_bytes()).map(|out| serde_json::from_str(&out).unwrap())
}

fn call(t: &mut TransitSession, method: &str, payload: Value) -> Value {
    try_call(t, method, &payload).unwrap_or_else(|e| panic!("{method} {payload}: {e}"))
}

fn code(t: &mut TransitSession, method: &str, payload: Value) -> String {
    try_call(t, method, &payload).err().map_or_else(|| "ok".into(), |e| e.code)
}

/// A demo session with both calibrations. A package must be open only while its calibration loads.
fn demo_session() -> TransitSession {
    let mut t = TransitSession::new_demo();
    for station in [A, B] {
        let open = package(station);
        t.open_package(&open, &sha(station)).unwrap();
        call(&mut t, "transit.load", calibration(station));
    }
    call(&mut t, "transit.load", json!({ "demo": true }));
    t
}

/// A production session fed only by pushed documents.
fn production_session(now: i64) -> TransitSession {
    let mut t = TransitSession::new();
    for station in [A, B] {
        let open = package(station);
        t.open_package(&open, &sha(station)).unwrap();
        call(&mut t, "transit.load", surveyed(station));
    }
    call(&mut t, "transit.load", public_network());
    call(&mut t, "transit.push_live", issued(&live(now)));
    t
}

fn at(now: i64) -> Value {
    json!({ "now_unix_ms": now, "clock_offset_ms": 0, "clock_uncertainty_ms": 0 })
}

/// `time` and `more` in one object.
fn with(time: Value, more: Value) -> Value {
    let mut all = time;
    all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    all
}

fn frame(t: &mut TransitSession, now: i64, station: &str) -> Value {
    call(t, "transit.frame", with(at(now), json!({ "station_id": station })))
}

fn nodes(ids: &[u32]) -> Value {
    ids.iter().map(|id| json!({ "node_id": id })).collect()
}

/// Both stations priced by real sessions, as a host would ask for a train list.
fn offers_payload(now: i64, profile: &str) -> Value {
    let (mut a, mut b) = (Session::new(&package(A)), Session::new(&package(B)));
    let price = |session: &mut Session, key: &str, request: Value| -> Value {
        let payload = json!({ key: request, "profile": profile, "now_unix_ms": now });
        serde_json::from_str(&session.call("route.costs", payload.to_string().as_bytes()).unwrap()).unwrap()
    };
    let to = price(&mut a, "to_each", json!({ "from": { "node_id": ENTRANCE }, "targets": nodes(&CARS) }));
    let from = price(&mut b, "from_each", json!({ "origins": nodes(&CARS), "to": { "node_id": ENTRANCE } }));
    with(
        at(now),
        json!({
            "profile": profile,
            "railway": demo::RAILWAY,
            "direction": demo::EASTBOUND,
            "a": { "station": demo::STATION_A, "station_id": A, "fence": to["fence"], "costs": to },
            "b": { "station": demo::STATION_B, "station_id": B, "fence": from["fence"], "costs": from },
        }),
    )
}

fn start_payload(now: i64, profile: &str) -> Value {
    with(
        at(now),
        json!({
            "plan": {
                "profile": profile, "assistance_lead_ms": 0, "railway": demo::RAILWAY, "direction": demo::EASTBOUND,
                "a": demo::STATION_A, "b": demo::STATION_B, "goal": { "node_id": ENTRANCE },
            },
            "from": { "node_id": ENTRANCE },
            "a": { "station_id": A },
            "b": { "station_id": B },
        }),
    )
}

fn numbers(list: &Value) -> Vec<&str> {
    list.as_array().unwrap().iter().map(|o| o["key"]["train_number"].as_str().unwrap()).collect()
}

// ---- documents ----

#[test]
fn load_reports_faces_and_networks() {
    let mut t = TransitSession::new_demo();
    let open = package(A);
    t.open_package(&open, &sha(A)).unwrap();
    let faces: Vec<_> = calibration(A)["faces"].as_array().unwrap().iter().map(|f| f["face_id"].clone()).collect();
    assert_eq!(call(&mut t, "transit.load", calibration(A)), json!({ "station_id": A, "calibration_seq": 1, "faces": faces, "rejected": [] }));
    let network = serde_json::to_value(demo_network_doc()).unwrap();
    assert_eq!(call(&mut t, "transit.load", network.clone()), json!({ "railway": demo::RAILWAY, "service_date": network["service_date"] }));
    let loaded = call(&mut t, "transit.load", json!({ "demo": true }));
    assert_eq!(loaded, json!({ "network": network, "clock_start_unix_ms": demo::CLOCK_START_UNIX_MS }));
    // The demo brings its own documents.
    assert_eq!(code(&mut t, "transit.load", network), "demo_running");
    assert_eq!(code(&mut t, "transit.push_live", live(T)), "demo_running");
}

#[test]
fn a_calibration_needs_the_very_package_it_was_made_for() {
    let mut t = TransitSession::new_demo();
    assert_eq!(code(&mut t, "transit.load", calibration(A)), "package_not_open");
    let (a, b) = (package(A), package(B));
    t.open_package(&b, &sha(B)).unwrap();
    assert_eq!(code(&mut t, "transit.load", calibration(A)), "package_not_open", "another station is open");
    let (exported, exported_sha) = new_export(A);
    t.open_package(&exported, &exported_sha).unwrap();
    assert_eq!(code(&mut t, "transit.load", calibration(A)), "calibration_wrong_package");
    for bad in ["", "sha256:00", "zz", &"G".repeat(64)] {
        assert_eq!(t.open_package(&a, bad).unwrap_err().code, "invalid_argument", "{bad:?}");
    }
    t.open_package(&a, &sha(A)).unwrap();
    drop(a);
    assert_eq!(code(&mut t, "transit.load", calibration(A)), "package_not_open", "the package is not kept in memory");

    // A new export of the station takes the old calibration away.
    let a = package(A);
    t.open_package(&a, &sha(A)).unwrap();
    call(&mut t, "transit.load", calibration(A));
    assert!(frame(&mut t, T, A)["station"].is_object());
    t.open_package(&exported, &exported_sha).unwrap();
    assert_eq!(frame(&mut t, T, A)["station"], Value::Null);
}

#[test]
fn a_package_is_known_by_its_own_bytes_not_by_what_the_host_says() {
    let mut t = TransitSession::new_demo();
    let (a, (exported, exported_sha)) = (package(A), new_export(A));
    for (open, wrong) in [(&a, "0".repeat(64)), (&a, sha(B)), (&a, exported_sha.clone()), (&exported, sha(A))] {
        assert_eq!(t.open_package(open, &wrong).err().map(|e| e.code).as_deref(), Some("package_hash_mismatch"));
        assert_eq!(code(&mut t, "transit.load", calibration(A)), "package_not_open", "nothing was opened");
    }
    // A refused package leaves the one before it, and its calibration, as they were.
    t.open_package(&a, &sha(A)).unwrap();
    call(&mut t, "transit.load", calibration(A));
    assert!(t.open_package(&exported, &sha(A)).is_err());
    assert!(t.open_package(&a, &exported_sha).is_err());
    assert!(frame(&mut t, T, A)["station"].is_object());
    call(&mut t, "transit.load", calibration(A));
}

/// A journey holds faces and node ids of the packages it started with.
#[test]
fn a_journey_keeps_the_packages_it_started_with() {
    let mut t = demo_session();
    call(&mut t, "journey.start", start_payload(T - 60_000, "step_free"));
    let before = call(&mut t, "journey.state", json!({}));
    for station in [A, B] {
        let (exported, exported_sha) = new_export(station);
        assert_eq!(t.open_package(&exported, &exported_sha).err().map(|e| e.code).as_deref(), Some("package_in_use"), "{station}");
        assert!(frame(&mut t, T, station)["station"].is_object(), "its calibration is still there");
        // The same bytes again are the same package, whoever holds them.
        t.open_package(&package(station), &sha(station)).unwrap();
        assert!(frame(&mut t, T, station)["station"].is_object());
    }
    assert_eq!(call(&mut t, "journey.state", json!({})), before);

    // A journey that does not use the station does not hold its package.
    let mut elsewhere = start_payload(T - 60_000, "step_free");
    elsewhere["b"] = json!({ "no_indoor_map": true });
    call(&mut t, "journey.start", elsewhere);
    let (exported, exported_sha) = new_export(B);
    t.open_package(&exported, &exported_sha).unwrap();
    assert_eq!(frame(&mut t, T, B)["station"], Value::Null, "the new export has no calibration yet");

    // Nor does one that has ended.
    let mut host = Host::start("step_free");
    host.garble("route.plan", |reply| *reply = json!("garbage"));
    host.choose("L2");
    assert_eq!(host.phase["kind"], "needs_help");
    let (exported, exported_sha) = new_export(A);
    host.transit.open_package(&exported, &exported_sha).unwrap();
}

#[test]
fn production_refuses_everything_synthetic() {
    let mut t = TransitSession::new();
    assert_eq!(code(&mut t, "transit.load", json!({ "demo": true })), "synthetic_refused");
    assert_eq!(code(&mut t, "transit.load", serde_json::to_value(demo_network_doc()).unwrap()), "synthetic_refused");
    let open = package(A);
    t.open_package(&open, &sha(A)).unwrap();
    let loaded = call(&mut t, "transit.load", calibration(A));
    assert_eq!(loaded["faces"], json!([]), "no face with synthetic evidence is used");
    assert!(loaded["rejected"][0]["fault"].as_str().unwrap().contains("Synthetic"), "{loaded}");
    let drawn = frame(&mut t, T, A);
    assert_eq!((&drawn["world"]["trains"], &drawn["station"]["cars"]), (&json!([]), &json!([])));
}

/// A live document names no source, so its ids must tell. Every other document is held to the same rule.
#[test]
fn production_refuses_the_ids_of_the_demo_in_every_document() {
    let mut t = production_session(T);
    let before = frame(&mut t, T, A);
    let newer = with(live(T + 20_000), json!({ "live_seq": 1_u64 << 40 }));
    let public = issued(&newer);
    let mut direction = public.clone();
    direction["trains"][0]["direction"] = newer["trains"][0]["direction"].clone();
    for doc in [newer.clone(), with(public.clone(), json!({ "railway": newer["railway"] })), direction, with(newer.clone(), json!({ "trains": [] }))] {
        assert_eq!(code(&mut t, "transit.push_live", doc.clone()), "synthetic_refused", "{doc}");
    }
    // Demo ids under a public source.
    let demo = serde_json::to_value(demo_network_doc()).unwrap();
    let mut relabelled = vec![with(demo.clone(), json!({ "source": public_network()["source"] }))];
    for at in ["/railway", "/stations/1/id", "/services/0/direction"] {
        let mut doc = public_network();
        *doc.pointer_mut(at).unwrap() = demo.pointer(at).unwrap().clone();
        relabelled.push(doc);
    }
    for doc in relabelled {
        assert_eq!(code(&mut t, "transit.load", doc), "synthetic_refused");
    }
    assert_eq!(frame(&mut t, T, A), before, "nothing was kept");
    for at in ["/faces/0/railway", "/faces/0/station", "/faces/0/rail_directions/0"] {
        let mut t = TransitSession::new();
        let open = package(A);
        t.open_package(&open, &sha(A)).unwrap();
        let mut doc = surveyed(A);
        *doc.pointer_mut(at).unwrap() = calibration(A).pointer(at).unwrap().clone();
        assert_eq!(call(&mut t, "transit.load", doc)["faces"], json!([]), "{at}");
    }

    // The same document from a public source is taken, and a demo session takes both.
    assert_eq!(call(&mut t, "transit.push_live", public.clone())["accepted"], true);
    assert_eq!(dot(&frame(&mut t, T + 20_000, A), "L1").unwrap()["status"], "live_matched");
    let mut demo = TransitSession::new_demo();
    for doc in [newer, public] {
        assert_eq!(call(&mut demo, "transit.push_live", doc)["accepted"], true);
    }
}

#[test]
fn live_data_never_goes_back() {
    let mut t = production_session(T);
    let held = live(T)["live_seq"].clone();
    let pushed = |t: &mut TransitSession, now: i64| call(t, "transit.push_live", issued(&live(now)));
    assert_eq!(pushed(&mut t, T - 60_000), json!({ "accepted": false, "live_seq": held }));
    assert_eq!(pushed(&mut t, T), json!({ "accepted": true, "live_seq": held }), "the same again is no step back");
    let observed = |t: &mut TransitSession| frame(t, T, A)["world"]["trains"][0]["observed_at_unix_ms"].clone();
    assert_eq!(observed(&mut t), json!(T), "the older document changed nothing");
    assert_eq!(pushed(&mut t, T + 20_000)["live_seq"], json!(held.as_u64().unwrap() + 1));
}

#[test]
fn bad_documents_are_refused_and_change_nothing() {
    let mut t = production_session(T);
    let before = frame(&mut t, T, A);
    let edit = |doc: &Value, at: &str, value: Value| {
        let mut doc = doc.clone();
        match doc.pointer_mut(at) {
            Some(old) => *old = value,
            None => drop(doc.as_object_mut().unwrap().insert(at.trim_start_matches('/').into(), value)),
        }
        doc
    };
    let newer = issued(&live(T + 20_000));
    for (at, value, expected) in [
        ("/schema", json!("transit-live.v2"), "transit_malformed"),
        ("/live_seq", json!(1.0), "transit_malformed"),
        ("/live_seq", json!(-1), "transit_malformed"),
        ("/trains/0/observed_at_unix_ms", json!(1.5e12), "transit_malformed"),
        ("/trains/0/delay_s", json!("0"), "transit_malformed"),
        ("/extra", json!(1), "transit_malformed"),
        ("/trains/0/to", newer["trains"][0]["from"].clone(), "transit_invalid"),
        ("/trains/0/valid_until_unix_ms", json!(0), "transit_invalid"),
        ("/trains/0/observed_at_unix_ms", json!(i64::MIN), "invalid_request"),
        ("/trains/0/valid_until_unix_ms", json!(i64::MAX), "invalid_request"),
    ] {
        assert_eq!(code(&mut t, "transit.push_live", edit(&newer, at, value.clone())), expected, "{at} = {value}");
    }
    let network = public_network();
    for (at, value, expected) in [
        ("/schema", json!("transit-network.v2"), "transit_malformed"),
        ("/extra", json!(1), "transit_malformed"),
        ("/service_day_start_unix_ms", json!(0.5), "transit_malformed"),
        ("/service_day_start_unix_ms", json!(i64::MIN), "invalid_request"),
        ("/valid_until_unix_ms", json!(i64::MAX), "invalid_request"),
        ("/valid_until_unix_ms", json!(0), "transit_invalid"),
        ("/services/0/stops/0/0", json!(99), "transit_invalid"),
    ] {
        assert_eq!(code(&mut t, "transit.load", edit(&network, at, value.clone())), expected, "{at} = {value}");
    }
    let open = package(A);
    t.open_package(&open, &sha(A)).unwrap();
    assert_eq!(code(&mut t, "transit.load", edit(&surveyed(A), "/calibration_seq", json!(1.5))), "transit_malformed");
    assert_eq!(code(&mut t, "transit.load", edit(&surveyed(A), "/extra", json!(1))), "transit_malformed");
    assert_eq!(frame(&mut t, T, A), before);
}

// ---- the train list ----

#[test]
fn offers_join_two_real_cost_tables() {
    for (mut t, ids) in [(demo_session(), Value::clone as fn(&Value) -> Value), (production_session(T - 60_000), issued)] {
        let step_free = call(&mut t, "transit.offers", ids(&offers_payload(T - 60_000, "step_free")));
        assert_eq!((numbers(&step_free["offers"]), numbers(&step_free["too_tight"])), (vec!["L2", "L3"], vec!["L1"]), "X1 passes B");
        assert_eq!(step_free["lift_status_confirmed"], false, "no overlay yet");
        assert_eq!(step_free["check_station_clock"], false);
        let fastest = call(&mut t, "transit.offers", ids(&offers_payload(T - 60_000, "fastest")));
        assert_eq!(numbers(&fastest["offers"]), ["L1", "L2", "L3"]);
        assert_eq!(fastest["lift_status_confirmed"], true, "stairs do not fail");
    }
}

#[test]
fn offers_heed_the_clock_the_lead_and_what_was_ruled_out() {
    let mut t = demo_session();
    let base = offers_payload(T - 60_000, "fastest");
    let offered = |t: &mut TransitSession, more: Value| {
        let list = call(t, "transit.offers", with(base.clone(), more));
        numbers(&list["offers"]).into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(offered(&mut t, json!({ "assistance_lead_ms": 300_000 })), ["L2", "L3"]);
    assert_eq!(offered(&mut t, json!({ "clock_uncertainty_ms": 120_000 })), ["L2", "L3"]);
    assert_eq!(offered(&mut t, json!({ "clock_offset_ms": 330_000 })), ["L3"]);
    let l1 = json!({ "railway": demo::RAILWAY, "service_date": demo_network_doc().service_date, "train_number": "L1" });
    assert_eq!(offered(&mut t, json!({ "locked_out": [l1] })), ["L2", "L3"]);
    // On the way already: what is left of the walk to that door counts, not the cost table.
    let pick = |list: &Value| list.pointer("/offers/0/car/advice/by_formation/0").or(list.pointer("/offers/0/car/advice/one")).unwrap().clone();
    let priced = pick(&call(&mut t, "transit.offers", base.clone()));
    let walk = json!({ "wait_node": priced["wait_node"], "wait_offset_mm": priced["wait_offset_mm"], "remaining_ms": 60_000 });
    let walking = pick(&call(&mut t, "transit.offers", with(base.clone(), json!({ "active_walk": walk }))));
    assert_eq!((&walking["wait_node"], &walking["walk_a_ms"]), (&priced["wait_node"], &json!(60_000)));

    // Without a sample of the gateway's clock the traveller is told to look at the station's.
    let mut unsampled = base.clone();
    unsampled.as_object_mut().unwrap().remove("clock_uncertainty_ms");
    assert_eq!(call(&mut t, "transit.offers", unsampled)["check_station_clock"], true);
    let old = with(base.clone(), json!({ "clock_sampled_at_unix_ms": T - 60_000 - 3_600_001 }));
    assert_eq!(call(&mut t, "transit.offers", old)["check_station_clock"], true);
}

#[test]
fn offers_refuse_stale_or_partial_costs() {
    let mut t = demo_session();
    let good = offers_payload(T - 60_000, "step_free");
    let mut stale = good.clone();
    stale["a"]["fence"]["overlay_revision"] = json!(7);
    assert_eq!(code(&mut t, "transit.offers", stale), "stale_fence");
    let mut partial = good.clone();
    partial["b"]["costs"]["rows"].as_array_mut().unwrap().pop();
    assert_eq!(code(&mut t, "transit.offers", partial), "missing_cost_row");
    let mut silent = good.clone();
    silent["a"]["costs"]["rows"][0].as_object_mut().unwrap().remove("cost");
    assert_eq!(code(&mut t, "transit.offers", silent), "invalid_request", "a cost left out is not \"no route\"");
    for duration in [json!(-1.0), json!(1e300), json!("60")] {
        let mut wild = good.clone();
        wild["a"]["costs"]["rows"][0]["cost"]["duration_s"] = duration;
        assert_eq!(code(&mut t, "transit.offers", wild), "invalid_request");
    }
    // Without any calibration the trains are still listed, with no car named.
    let mut plain = good;
    for side in ["a", "b"] {
        plain[side].as_object_mut().unwrap().remove("station_id");
    }
    let list = call(&mut t, "transit.offers", plain);
    assert!(!list["offers"].as_array().unwrap().is_empty());
    assert!(!list.to_string().contains("\"number\":"), "no evidence, no car: {list}");
}

/// Costs stay valid while their fence does; what they say of the lifts ages all the same.
#[test]
fn cached_costs_do_not_vouch_for_lifts_for_ever() {
    let mut t = demo_session();
    let generated = T - 60_000;
    let fresh = json!({ "generated_at_unix_ms": generated, "valid_until_unix_ms": generated + 3_600_000 });
    let mut priced = offers_payload(generated, "step_free");
    for side in ["a", "b"] {
        priced[side]["costs"]["stale_overlay"] = json!(false);
    }
    // Nothing but the tables, fresh when they were priced: how old that is by now, nobody said.
    assert_eq!(call(&mut t, "transit.offers", with(priced.clone(), json!({ "now_unix_ms": generated + 610_000 })))["lift_status_confirmed"], false);
    for side in ["a", "b"] {
        priced[side] = with(priced[side].clone(), fresh.clone());
    }
    let confirmed = |t: &mut TransitSession, now: i64, edit: &dyn Fn(&mut Value)| {
        let mut payload = with(priced.clone(), json!({ "now_unix_ms": now }));
        edit(&mut payload);
        call(t, "transit.offers", payload)["lift_status_confirmed"].as_bool().unwrap()
    };
    for (age_s, expected) in [(0, true), (590, true), (600, true), (610, false), (3_000, false)] {
        assert_eq!(confirmed(&mut t, generated + age_s * 1_000, &|_| {}), expected, "{age_s} s");
    }
    assert!(!confirmed(&mut t, generated + 600_001, &|_| {}));
    let now = generated + 590_000;
    for side in ["a", "b"] {
        for (at, value) in [
            ("generated_at_unix_ms", json!(now - 600_001)),
            ("valid_until_unix_ms", json!(now - 1)),
            // An age nobody knows is not a young one.
            ("generated_at_unix_ms", Value::Null),
            ("valid_until_unix_ms", Value::Null),
        ] {
            assert!(!confirmed(&mut t, now, &|p| p[side][at] = value.clone()), "{side}: {at} = {value}");
        }
        assert!(!confirmed(&mut t, now, &|p| p[side]["costs"]["stale_overlay"] = json!(true)), "{side}");
        assert!(!confirmed(&mut t, now, &|p| drop(p[side].as_object_mut().unwrap().remove("generated_at_unix_ms"))), "{side}");
        // A walk not priced yet says nothing of the lifts either way.
        assert!(!confirmed(&mut t, generated + 610_000, &|p| drop(p[side].as_object_mut().unwrap().remove("costs"))), "{side}");
    }
    // The corrected clock decides, and the answer does not stick.
    assert!(!confirmed(&mut t, now, &|p| p["clock_offset_ms"] = json!(20_000)));
    assert!(confirmed(&mut t, now, &|_| {}));
    // Without an indoor map at B only A's lifts count.
    let no_map = json!({ "station": demo::STATION_B, "no_indoor_map": true });
    assert!(confirmed(&mut t, now, &|p| p["b"] = no_map.clone()));
    assert!(!confirmed(&mut t, generated + 610_000, &|p| p["b"] = no_map.clone()));
    // Stairs do not fail.
    assert!(confirmed(&mut t, generated + 610_000, &|p| p["profile"] = json!("fastest")));
    let wild = with(priced.clone(), json!({ "a": with(priced["a"].clone(), json!({ "generated_at_unix_ms": i64::MIN })) }));
    assert_eq!(code(&mut t, "transit.offers", wild), "invalid_request");
}

// ---- the picture ----

#[test]
fn a_frame_depends_on_its_inputs_alone() {
    let (mut one, mut two) = (demo_session(), demo_session());
    let times: Vec<i64> = (0..600).map(|i| T - 60_000 + i * 1_700).collect();
    let mut last = Value::Null;
    for &now in &times {
        let payload = with(at(now), json!({ "station_id": A })).to_string();
        let first = one.call("transit.frame", payload.as_bytes()).unwrap();
        assert_eq!(first, two.call("transit.frame", payload.as_bytes()).unwrap());
        assert_eq!(first, one.call("transit.frame", payload.as_bytes()).unwrap(), "the same moment again, with the same revision");
        let drawn: Value = serde_json::from_str(&first).unwrap();
        let (was, is) = (last["revision"].as_u64().unwrap_or(0), drawn["revision"].as_u64().unwrap());
        let changed = last["world"] != drawn["world"] || last["station"] != drawn["station"];
        assert_eq!(is, was + u64::from(changed), "the revision moves exactly when the picture does");
        last = drawn;
    }
    // The clock offset is part of the time, and nothing else.
    let mut shifted = demo_session();
    let offset = with(at(T - 5_000), json!({ "clock_offset_ms": 5_000 }));
    assert_eq!(call(&mut shifted, "transit.frame", offset), call(&mut demo_session(), "transit.frame", at(T)));
}

fn dot<'f>(drawn: &'f Value, number: &str) -> Option<&'f Value> {
    drawn["world"]["trains"].as_array().unwrap().iter().find(|t| t["train_number"] == number)
}

#[test]
fn a_standing_train_lets_the_loop_sleep() {
    let mut t = demo_session();
    // L2 stands at A from T+390, seen there at the poll of T+400, to T+420. L1 is then on its way to B, so the world moves.
    for now in (380..=417).map(|s| T + s * 1_000) {
        frame(&mut t, now, A);
    }
    let standing = frame(&mut t, T + 418_000, A);
    assert_eq!(standing["station"]["animating"], false, "{standing}");
    assert_eq!(standing["world"]["animating"], true);
    let cars = standing["station"]["cars"].as_array().unwrap();
    assert_eq!(cars.len(), 6);
    // The nose stands at s = 135 m of an axis that starts at x = -75 m: car k's middle is (k + ½) · 20 m behind it.
    let axis = &calibration(A)["faces"][0]["axis_mm"];
    let start = axis[0][0].as_f64().unwrap() / 1000.0;
    for (k, car) in cars.iter().enumerate() {
        let east = start + 135.0 - (k as f64 + 0.5) * 20.0;
        assert_eq!(car["pos"], json!([east, -7.0, 26.6]), "car {k}");
        assert_eq!((&car["yaw"], &car["length_scale"], &car["express"]), (&json!(0.0), &json!(0.97), &json!(false)));
        assert_eq!(car["level_id"], calibration(A)["faces"][0]["level_id"]);
    }
    let later = frame(&mut t, T + 419_000, A);
    assert_eq!(later["station"], standing["station"], "nothing at the station moved");

    // It is seen to have left at the next poll, and the loop wakes.
    frame(&mut t, T + 441_000, A);
    let leaving = frame(&mut t, T + 443_000, A);
    assert_eq!(leaving["station"]["animating"], true);
    assert!(leaving["station"]["cars"][0]["pos"][0].as_f64() > standing["station"]["cars"][0]["pos"][0].as_f64());

    // Before the first train leaves its first stop, all of them stand.
    let mut early = demo_session();
    let drawn = frame(&mut early, T - 180_000, A);
    assert!(!drawn["world"]["trains"].as_array().unwrap().is_empty());
    assert_eq!((&drawn["world"]["animating"], &drawn["station"]["animating"]), (&json!(false), &json!(false)));
}

#[test]
fn an_express_passes_b_without_stopping() {
    let mut t = demo_session();
    // X1 runs from A (T+120) to Next (T+330) and goes through B on the way.
    let (mut seen, mut last) = (0, f64::MIN);
    for now in (1_200..3_300).map(|tenth| T + tenth * 100) {
        let drawn = frame(&mut t, now, B);
        for car in drawn["station"]["cars"].as_array().unwrap() {
            assert_eq!((&car["express"], &drawn["station"]["animating"]), (&json!(true), &json!(true)));
        }
        if let Some(east) = drawn["station"]["cars"][0]["pos"][0].as_f64().filter(|_| drawn["station"]["cars"].as_array().unwrap().len() == 6) {
            assert!(east > last, "always onwards");
            last = east;
            seen += 1;
        }
    }
    assert!(seen > 10, "{seen}");
    assert_eq!(dot(&frame(&mut t, T + 200_000, B), "X1").unwrap()["express"], true);
}

#[test]
fn reduced_motion_never_asks_for_frames() {
    let mut t = demo_session();
    for now in (0..120).map(|i| T + i * 5_000) {
        let drawn = call(&mut t, "transit.frame", with(at(now), json!({ "station_id": A, "reduced_motion": true })));
        assert_eq!((&drawn["world"]["animating"], &drawn["station"]["animating"]), (&json!(false), &json!(false)));
    }
}

#[test]
fn old_live_data_freezes_the_train_then_leaves_it_to_the_timetable() {
    let mut t = production_session(T);
    let status = |drawn: &Value| dot(drawn, "L1").unwrap()["status"].as_str().unwrap().to_owned();
    assert_eq!(status(&frame(&mut t, T + 60_000, A)), "live_matched");
    let aging = frame(&mut t, T + 61_000, A);
    assert_eq!(status(&aging), "live_aging");
    assert_eq!(dot(&aging, "L1").unwrap()["observed_at_unix_ms"], json!(T));
    let place = |drawn: &Value| (dot(drawn, "L1").unwrap()["lon_e7"].clone(), dot(drawn, "L1").unwrap()["lat_e7"].clone());
    assert_eq!(place(&frame(&mut t, T + 90_000, A)), place(&aging), "frozen");
    let scheduled = frame(&mut t, T + 151_000, A);
    assert_eq!(status(&scheduled), "timetable_fallback");
    assert_eq!(dot(&scheduled, "L1").unwrap()["observed_at_unix_ms"], Value::Null);

    // A train no timetable knows is drawn where it was seen. It never moves.
    let mut stranger = issued(&live(T + 20_000));
    stranger["trains"][0]["train_number"] = json!("Z9");
    call(&mut t, "transit.push_live", stranger);
    let drawn = frame(&mut t, T + 20_000, A);
    assert_eq!(dot(&drawn, "Z9").unwrap()["status"], "live_unscheduled");
}

/// A busy line: `count` trains like L2, `every_s` apart, all on their way at T and reported.
fn busy_line(count: i64, every_s: i64) -> (Value, Value) {
    let (mut network, mut reported) = (public_network(), issued(&live(T)));
    let (l2, train) = (network["services"][2].clone(), reported["trains"][0].clone());
    assert_eq!(l2["train_number"], "L2");
    let (mut services, mut trains) = (Vec::new(), Vec::new());
    for i in 0..count {
        let number = json!(format!("N{i}"));
        let mut service = l2.clone();
        service["train_number"] = number.clone();
        for stop in service["stops"].as_array_mut().unwrap() {
            for time in [1, 2] {
                // L2 leaves at T+120.
                stop[time] = stop[time].as_i64().map_or(Value::Null, |s| json!(s - 125 - i * every_s));
            }
        }
        services.push(service);
        trains.push(with(train.clone(), json!({ "train_number": number, "from": 0, "to": 1, "delay_s": 0 })));
    }
    network["services"] = json!(services);
    reported["trains"] = json!(trains);
    (network, reported)
}

/// SPEC §13: at most 0.2 ms. Run with `cargo test --release … -- --ignored --nocapture frame_latency`.
#[test]
#[ignore = "a measurement: needs --release"]
fn frame_latency() {
    let mut busy = production_session(T);
    let (network, reported) = busy_line(60, 4);
    call(&mut busy, "transit.load", network);
    call(&mut busy, "transit.push_live", reported);
    let drawn = frame(&mut busy, T, A);
    assert!(drawn["world"]["trains"].as_array().unwrap().iter().all(|t| t["status"] == "live_matched"));
    assert_eq!(drawn["world"]["trains"].as_array().unwrap().len(), 60);
    for (name, mut t, calls) in [("the demo", demo_session(), 20_000), ("60 live trains", busy, 3_700)] {
        let payloads: Vec<String> = (0..calls).map(|i| with(at(T + i * 16), json!({ "station_id": A })).to_string()).collect();
        let mut took: Vec<u128> = payloads
            .iter()
            .map(|payload| {
                let start = std::time::Instant::now();
                std::hint::black_box(t.call("transit.frame", payload.as_bytes()).unwrap());
                start.elapsed().as_nanos()
            })
            .collect();
        took.sort_unstable();
        let us = |share: f64| took[((took.len() - 1) as f64 * share) as usize] as f64 / 1e3;
        println!("transit.frame, {name}, {calls} calls: p50 {:.1} us, p99 {:.1} us, max {:.1} us", us(0.5), us(0.99), us(1.0));
        assert!(us(0.99) <= 200.0, "{name}");
    }
}

// ---- refusals ----

#[test]
fn malformed_calls_are_typed_errors() {
    let mut t = demo_session();
    call(&mut t, "journey.start", start_payload(T - 60_000, "step_free"));
    assert_eq!(code(&mut t, "transit.nothing", json!({})), "unknown_method");
    for method in METHODS {
        for bytes in [&b"{"[..], b"[]", b"7", b"\"x\"", b"{\"no_such_field\":1}", b"\xff\xfe", b"{\"now_unix_ms\":1.5}", b"{\"now_unix_ms\":1} x"] {
            let refused = t.call(method, bytes).expect_err(method);
            assert!(["invalid_request", "transit_malformed"].contains(&refused.code.as_str()), "{method}: {refused}");
        }
        if method != "journey.state" {
            assert!(t.call(method, b"").is_err(), "{method} needs a payload");
        }
    }
    // A field of another method is as unknown as any.
    for (method, payload) in [
        ("transit.frame", with(at(T), json!({ "profile": "fastest" }))),
        ("transit.offers", with(offers_payload(T, "fastest"), json!({ "station_id": A }))),
        ("journey.start", with(start_payload(T, "fastest"), json!({ "kind": "tick" }))),
        ("journey.event", with(at(T), json!({ "kind": "tick", "side": "a" }))),
        ("journey.reply", json!({ "id": 1, "revision": 1, "reply": {}, "side": "a" })),
        ("journey.state", json!({ "id": 1 })),
        ("transit.load", json!({ "demo": true, "id": 1 })),
        ("transit.load", json!({ "demo": false })),
    ] {
        assert_eq!(code(&mut t, method, payload), "invalid_request", "{method}");
    }
    for event in [
        json!({}),
        json!({ "kind": "jump" }),
        json!({ "kind": "choose" }),
        json!({ "kind": "choose", "service": { "train_number": "L1" } }),
        json!({ "kind": "im_on" }),
        json!({ "kind": "im_on", "car": { "number": 300 } }),
        json!({ "kind": "overlay", "side": "c" }),
        json!({ "kind": "overlay", "side": "a", "lift_out": true }),
        json!({ "kind": "walk", "side": "a" }),
        json!({ "kind": "located", "side": "a", "place": {} }),
    ] {
        assert_eq!(code(&mut t, "journey.event", with(at(T), event.clone())), "invalid_request", "{event}");
    }
    assert_eq!(code(&mut t, "journey.reply", json!({ "id": 1, "revision": 1, "reply": {}, "error": { "code": "x", "message": "" } })), "invalid_request");
}

/// Times and spans at the ends of their types are refused or harmless: nothing overflows.
#[test]
fn extreme_numbers_do_not_panic() {
    let mut t = demo_session();
    let offers = offers_payload(T, "step_free");
    let start = start_payload(T, "step_free");
    call(&mut t, "journey.start", start.clone());
    let snapshot = call(&mut t, "journey.state", json!({}))["snapshot"].clone();
    let restore = with(at(T), json!({ "snapshot": snapshot, "a": { "station_id": A }, "b": { "station_id": B } }));
    for wild in [i64::MIN, i64::MIN + 1, -1, 0, 1, super::MAX_UNIX_MS, super::MAX_UNIX_MS + 1, i64::MAX] {
        for field in ["now_unix_ms", "clock_offset_ms", "clock_uncertainty_ms", "clock_sampled_at_unix_ms", "assistance_lead_ms"] {
            let more = json!({ field: wild });
            let _ = try_call(&mut t, "transit.offers", &with(offers.clone(), more.clone()));
            let _ = try_call(&mut t, "transit.frame", &with(with(at(T), json!({ "station_id": A })), more.clone()));
            let _ = try_call(&mut t, "journey.start", &with(start.clone(), more.clone()));
            let _ = try_call(&mut t, "journey.event", &with(with(at(T), json!({ "kind": "tick" })), more.clone()));
            let _ = try_call(&mut t, "journey.state", &with(at(T), more));
        }
        let mut lead = start.clone();
        lead["plan"]["assistance_lead_ms"] = json!(wild);
        let _ = try_call(&mut t, "journey.start", &lead);
        for field in ["saved_at_unix_ms", "revision", "stride_milli"] {
            let mut saved = restore.clone();
            saved["snapshot"][field] = json!(wild);
            let _ = try_call(&mut t, "journey.restore", &saved);
            let _ = try_call(&mut t, "journey.event", &with(at(T), json!({ "kind": "tick" })));
        }
        let overlay = json!({ "kind": "overlay", "side": "a", "fence": { "package_generation": 1, "overlay_revision": 1 }, "lift_out": false, "generated_at_unix_ms": wild, "valid_until_unix_ms": wild });
        let _ = try_call(&mut t, "journey.event", &with(at(T), overlay));
        for id in [0, u64::MAX] {
            let rows: Value = CARS.iter().map(|n| json!({ "node_id": n, "cost": { "duration_s": wild as f64 * 1e10, "distance_m": 1.0 } })).collect();
            let reply = json!({ "id": id, "revision": id, "reply": { "fence": { "package_generation": 1, "overlay_revision": 1 }, "rows": rows } });
            let _ = try_call(&mut t, "journey.reply", &reply);
        }
    }
}

// ---- the journey ----

#[test]
fn a_journey_must_exist_before_it_hears_anything() {
    let mut t = demo_session();
    assert_eq!(t.call("journey.state", b"").unwrap(), "null");
    assert_eq!(call(&mut t, "journey.state", json!({})), Value::Null);
    assert_eq!(code(&mut t, "journey.event", with(at(T), json!({ "kind": "tick" }))), "no_journey");
    assert_eq!(code(&mut t, "journey.reply", json!({ "id": 1, "revision": 1, "reply": {} })), "no_journey");
}

#[test]
fn commands_have_the_shape_the_host_loop_runs() {
    let mut t = demo_session();
    let commands = call(&mut t, "journey.start", start_payload(T - 60_000, "step_free"));
    let commands = commands.as_array().unwrap();
    assert!(!commands.is_empty());
    for command in commands {
        let keys: Vec<_> = command.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys.iter().copied().collect::<std::collections::BTreeSet<_>>(), ["id", "method", "payload", "revision", "target"].into());
        assert!(["session_a", "session_b", "map", "host"].contains(&command["target"].as_str().unwrap()), "{command}");
    }
}

/// Both journeys count from 1. A reply that arrives late must not pass for one to the new journey.
#[test]
fn a_late_reply_to_an_earlier_journey_is_dropped() {
    let mut t = demo_session();
    let old = call(&mut t, "journey.start", start_payload(T - 60_000, "step_free"));
    let new = call(&mut t, "journey.start", start_payload(T - 60_000, "step_free"));
    let ids = |list: &Value| list.as_array().unwrap().iter().map(|c| c["id"].as_u64().unwrap()).collect::<Vec<_>>();
    assert!(ids(&old).iter().all(|id| !ids(&new).contains(id)));
    let before = call(&mut t, "journey.state", json!({}));
    for command in old.as_array().unwrap() {
        let late = json!({ "id": command["id"], "revision": command["revision"], "error": { "code": "unknown_node", "message": "" } });
        assert_eq!(call(&mut t, "journey.reply", late), json!([]));
    }
    assert_eq!(call(&mut t, "journey.state", json!({})), before);
}

/// A method, and what becomes of its replies.
type Garble = (&'static str, fn(&mut Value));

/// The host of §8.2 in the demo of §12, over JSON: it knows nothing of trains.
struct Host {
    transit: TransitSession,
    /// A, until the map drops it, and B.
    sessions: [Option<Session>; 2],
    /// `(distance_m, duration_ms, walked_ms)` of the route each session guides.
    walkers: [Option<(f64, f64, f64)>; 2],
    now: i64,
    paused: bool,
    out_of_service: [Vec<&'static str>; 2],
    phase: Value,
    script: Vec<String>,
    /// Method and payload of every command run.
    sent: Vec<(String, Value)>,
    /// Spoils every reply to one method, as a broken host would.
    garbled: Option<Garble>,
}

impl Host {
    fn start(profile: &str) -> Self {
        let mut host = Self {
            transit: demo_session(),
            sessions: [A, B].map(|station| Some(Session::new(&package(station)))),
            walkers: [None, None],
            now: demo::CLOCK_START_UNIX_MS,
            paused: false,
            out_of_service: [Vec::new(), Vec::new()],
            phase: Value::Null,
            script: Vec::new(),
            sent: Vec::new(),
            garbled: None,
        };
        host.session(0, "position.calibration", &json!({ "stride_milli": 1080 })).unwrap();
        let mut start = start_payload(host.now, profile);
        for (side, name) in ["a", "b"].into_iter().enumerate() {
            start[name] = with(start[name].clone(), host.overlay(side));
        }
        let commands = call(&mut host.transit, "journey.start", start);
        host.run(commands);
        host
    }

    fn session(&mut self, side: usize, method: &str, payload: &Value) -> Result<Value, ApiError> {
        let session = self.sessions[side].as_mut().expect("no command after the session is dropped");
        session.call(method, payload.to_string().as_bytes()).map(|out| serde_json::from_str(&out).unwrap())
    }

    fn garble(&mut self, method: &'static str, how: fn(&mut Value)) {
        self.garbled = Some((method, how));
        self.sent.clear();
    }

    fn sent(&self, method: &str) -> usize {
        self.sent.iter().filter(|(sent, _)| sent == method).count()
    }

    fn guided(&self) -> usize {
        self.sent.iter().filter(|(method, payload)| method == "nav.start" || payload["guidance"] == true).count()
    }

    fn say(&mut self, what: String) {
        self.script.push(format!("T{:+} {what}", (self.now - T) / 1000));
    }

    fn state(&mut self) -> Value {
        call(&mut self.transit, "journey.state", at(self.now))
    }

    fn event(&mut self, event: Value) {
        let commands = call(&mut self.transit, "journey.event", with(at(self.now), event));
        self.run(commands);
    }

    fn run(&mut self, commands: Value) {
        let mut queue: VecDeque<Value> = commands.as_array().unwrap().clone().into();
        self.note_phase();
        while let Some(command) = queue.pop_front() {
            let mut reply = json!({ "id": command["id"], "revision": command["revision"] });
            self.sent.push((command["method"].as_str().unwrap().to_owned(), command["payload"].clone()));
            match self.command(&command) {
                Ok(mut result) => {
                    if let Some((_, how)) = self.garbled.filter(|(method, _)| command["method"] == *method) {
                        how(&mut result);
                    }
                    reply["reply"] = result;
                }
                Err(e) => reply["error"] = json!({ "code": e.code, "message": e.message }),
            }
            queue.extend(call(&mut self.transit, "journey.reply", reply).as_array().unwrap().clone());
            self.note_phase();
        }
    }

    fn note_phase(&mut self) {
        let phase = self.state()["phase"].clone();
        if self.phase != phase {
            let service = service(&phase)["train_number"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
            let reason = phase["reason"].as_str().map(|r| format!(" {r}")).unwrap_or_default();
            self.say(format!("{}{service}{reason}", phase["kind"].as_str().unwrap()));
            self.phase = phase;
        }
    }

    fn command(&mut self, command: &Value) -> Result<Value, ApiError> {
        let (method, payload) = (command["method"].as_str().unwrap(), &command["payload"]);
        let side = match command["target"].as_str().unwrap() {
            "session_a" => 0,
            "session_b" => 1,
            "map" => {
                if payload["drop_session"] == "a" {
                    self.sessions[0] = None;
                }
                let car = payload.get("k").map(|k| format!(" k={k}")).unwrap_or_default();
                let station = payload["station"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
                let node = payload["node_id"].as_u64().map(|n| format!(" {n}")).unwrap_or_default();
                self.say(format!("map {method}{station}{node}{car}"));
                // `KnzMap.mount` returns its token.
                return Ok(if method == "mount" { json!(self.sent.len()) } else { json!({}) });
            }
            _ => {
                let of = |key: &str| payload[key]["train_number"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
                let car = |key: &str| payload[key]["number"].as_u64().map(|n| format!(" car {n}")).unwrap_or_default();
                let entry = |o: &Value| {
                    let number = o["service"]["train_number"].as_str().unwrap();
                    o["car"]["number"].as_u64().map_or(number.to_owned(), |car| format!("{number} car {car}"))
                };
                let list = |key: &str| {
                    let all = |list: &Vec<Value>| format!(" {key} [{}]", list.iter().map(entry).collect::<Vec<_>>().join(", "));
                    payload[key].as_array().map(all).unwrap_or_default()
                };
                let why = payload["reason"].as_str().map(|r| format!(" ({r})")).unwrap_or_default();
                let what = format!("{}{}{}{}{}", payload["kind"].as_str().unwrap(), of("service"), car("car"), list("services"), list("too_tight"));
                self.say(format!("{method} {what}{why}: {}", payload["text"]["en"].as_str().unwrap()));
                return Ok(json!({}));
            }
        };
        let reply = self.session(side, method, payload)?;
        let name = ["a", "b"][side];
        match method {
            "position.calibration" => self.say(format!("stride {name} {} ({} samples)", reply["stride_milli"], reply["samples"])),
            "position.pin" => self.say(format!("pin {name} {}", payload["at"]["node_id"])),
            "route.plan" if payload["guidance"] == true => {
                let (distance_m, duration_ms) = (reply["distance_m"].as_f64().unwrap(), reply["duration_s"].as_f64().unwrap() * 1000.0);
                self.walkers[side] = Some((distance_m, duration_ms, 0.0));
                let transitions = reply["guidance"]["transitions"].as_array().unwrap();
                let via: Vec<_> = transitions.iter().flat_map(|t| t["asset_ids"].as_array().unwrap()).map(|id| id.as_str().unwrap()).collect();
                let via = via.join(" ");
                self.say(format!("guide {} -> {} via {via} in {} ms", payload["from"]["node_id"], payload["to"]["node_id"], duration_ms.round()));
            }
            _ => {}
        }
        Ok(reply)
    }

    fn outages(&mut self, side: usize, assets: &[&'static str]) {
        self.out_of_service[side] = assets.to_vec();
        self.poll(side);
    }

    fn poll(&mut self, side: usize) {
        let overlay = self.overlay(side);
        self.event(with(json!({ "kind": "overlay", "side": (["a", "b"][side]) }), overlay));
    }

    /// Fetches the overlay of one station, and returns what its session makes of it.
    fn overlay(&mut self, side: usize) -> Value {
        let outages: Vec<Value> = self.out_of_service[side].iter().map(|a| json!({ "asset_id": a, "status": "out_of_service" })).collect();
        let (generated, until) = (rfc3339(self.now), rfc3339(self.now + 3_600_000));
        let overlay = json!({ "station_id": ([A, B][side]), "generated_at": generated, "valid_until": until, "outages": outages });
        let fence = self.session(side, "overlay.apply", &overlay).unwrap()["fence"].clone();
        let status = self.session(side, "overlay.status", &json!({ "now_unix_ms": self.now })).unwrap();
        json!({
            "fence": fence, "lift_out": !outages.is_empty(),
            "generated_at_unix_ms": status["generated_at_unix_ms"], "valid_until_unix_ms": status["valid_until_unix_ms"],
        })
    }

    /// Lets time pass, a second at a time, up to `until` seconds after T.
    fn run_to(&mut self, until: i64) {
        while self.now < T + until * 1000 {
            self.now += 1000;
            for side in [0, 1] {
                if self.sessions[side].is_some() && (self.now - T) % 60_000 == 0 {
                    self.poll(side);
                }
            }
            for side in [0, 1] {
                let walks = if side == 0 { service(&self.phase).is_object() } else { self.phase["kind"] == "walk_to_goal" };
                let (Some((distance_m, duration_ms, walked_ms)), true, true) = (&mut self.walkers[side], self.sessions[side].is_some(), walks) else {
                    continue;
                };
                if !self.paused {
                    *walked_ms = (*walked_ms + 1000.0).min(*duration_ms);
                }
                let scrub = json!({ "progress_m": *distance_m * *walked_ms / *duration_ms, "timestamp_ms": self.now });
                // After `nav.end` there is no guidance to walk along.
                let Ok(reply) = self.session(side, "position.scrub", &scrub) else { continue };
                self.event(json!({ "kind": "walk", "side": (["a", "b"][side]), "reply": reply }));
            }
            self.event(json!({ "kind": "tick" }));
        }
    }

    fn choose(&mut self, number: &str) {
        let offers = self.state()["offers"]["offers"].clone();
        let service = offers.as_array().unwrap().iter().map(|o| &o["key"]).find(|k| k["train_number"] == number).unwrap().clone();
        self.event(json!({ "kind": "choose", "service": service }));
    }

    /// The cars tinted at `station`, from the front.
    fn tinted(&mut self, station: &str) -> Vec<usize> {
        let drawn = frame(&mut self.transit, self.now, station);
        let cars = drawn["station"]["cars"].as_array().unwrap();
        cars.iter().enumerate().filter(|(_, car)| car["highlight"] == true).map(|(k, _)| k).collect()
    }

    #[track_caller]
    fn assert_script(&self, golden: &[&str]) {
        assert_eq!(self.script, golden, "\n{:#?}", self.script);
    }
}

/// The service followed, or ridden.
fn service(phase: &Value) -> &Value {
    phase.get("offer").unwrap_or(&phase["service"])
}

#[test]
fn demo_over_json_step_free() {
    let mut host = Host::start("step_free");
    host.choose("L2");
    host.run_to(-20);
    host.outages(1, &["ev-b"]);
    host.run_to(395);
    assert_eq!(host.tinted(A), [0], "car 6 is the first of the train that stands at A");
    assert!(dot(&frame(&mut host.transit, host.now, A), "L2").unwrap()["highlight"].as_bool().unwrap());
    host.event(json!({ "kind": "im_on", "car": "as_advised" }));
    host.run_to(665);
    assert_eq!(host.tinted(B), [0], "and at B");
    host.event(json!({ "kind": "im_off" }));
    host.run_to(900);
    assert_eq!(host.phase["kind"], "done");
    host.assert_script(STEP_FREE);
}

#[test]
fn demo_over_json_both_lifts_out_while_riding() {
    let mut host = Host::start("step_free");
    host.choose("L2");
    host.run_to(395);
    host.event(json!({ "kind": "im_on", "car": "as_advised" }));
    host.run_to(450);
    host.outages(1, &["ev-b", "ev-a"]);
    host.run_to(700);
    assert_eq!(host.phase, json!({ "kind": "needs_help", "reason": "no_step_free_exit" }));
    host.assert_script(LIFTS_OUT);
}

#[test]
fn demo_over_json_fastest_pause_suggests_l2() {
    let mut host = Host::start("fastest");
    host.choose("L1");
    host.run_to(-40);
    host.paused = true;
    host.run_to(60);
    host.choose("L2");
    host.paused = false;
    host.run_to(395);
    host.assert_script(FASTEST);
}

/// The app is closed on the train and opened again in a new process.
#[test]
fn a_ride_survives_a_restart() {
    let mut host = Host::start("step_free");
    host.choose("L2");
    host.run_to(395);
    host.event(json!({ "kind": "im_on", "car": "as_advised" }));
    let saved = host.state();
    assert_eq!(saved["phase"]["kind"], "riding");

    let restore = |now: i64| with(at(now), json!({ "snapshot": saved["snapshot"], "a": { "station_id": A }, "b": { "station_id": B } }));
    let mut reopened = demo_session();
    call(&mut reopened, "journey.restore", restore(host.now + 30_000));
    let state = call(&mut reopened, "journey.state", json!({}));
    assert_eq!((&state["phase"], &state["snapshot"]["car"]), (&saved["phase"], &saved["snapshot"]["car"]));
    assert!(state["revision"].as_u64() > saved["revision"].as_u64(), "replies to the earlier life are dropped");

    let mut late = demo_session();
    assert_eq!(code(&mut late, "journey.restore", restore(host.now + 3 * 3_600_000 + 1)), "journey_expired");
    assert_eq!(call(&mut late, "journey.state", json!({})), Value::Null);
}

// ---- replies that answer nothing ----

/// What is no answer to `route.plan`, whatever else the host sends.
const NOT_A_ROUTE: [fn(&mut Value); 12] = [
    |reply| *reply = json!("garbage"),
    |reply| *reply = Value::Null,
    |reply| *reply = json!({}),
    |reply| *reply = json!([]),
    |reply| *reply = json!(true),
    |reply| drop(reply.as_object_mut().unwrap().remove("outcome")),
    |reply| reply["outcome"] = json!("sure"),
    |reply| drop(reply.as_object_mut().unwrap().remove("stale_overlay_warning")),
    |reply| reply["stale_overlay_warning"] = json!("false"),
    |reply| drop(reply.as_object_mut().unwrap().remove("duration_s")),
    |reply| reply["distance_m"] = json!(-1.0),
    |reply| drop(reply.as_object_mut().unwrap().remove("fence")),
];

/// Guidance starts only after the route was confirmed (SPEC §8.2).
#[test]
fn only_a_confirmed_route_is_guided() {
    for (i, how) in NOT_A_ROUTE.into_iter().enumerate() {
        let mut host = Host::start("step_free");
        host.garble("route.plan", how);
        host.choose("L2");
        assert!(host.sent("route.plan") > 0, "{i}");
        assert_eq!(host.guided(), 0, "{i}: {:?}", host.sent);
        assert_eq!(host.phase, json!({ "kind": "needs_help", "reason": "fault" }), "{i}: planned once more, then help");

        // Once only: the plan is made again, from a good reply.
        let mut host = Host::start("step_free");
        host.garble("route.plan", how);
        let service = host.state()["offers"]["offers"][0]["key"].clone();
        let commands = call(&mut host.transit, "journey.event", with(at(host.now), json!({ "kind": "choose", "service": service })));
        let plan = commands.as_array().unwrap().iter().find(|c| c["method"] == "route.plan").unwrap().clone();
        let mut reply = host.command(&plan).unwrap();
        how(&mut reply);
        host.garbled = None;
        let next = call(&mut host.transit, "journey.reply", json!({ "id": plan["id"], "revision": plan["revision"], "reply": reply }));
        assert!(next.as_array().unwrap().iter().all(|c| c["method"] == "route.costs"), "{i}: {next}");
        host.run(next);
        assert_eq!((host.phase["kind"].as_str(), host.guided()), (Some("walk_to_train"), 2), "{i}");
    }
}

#[test]
fn guidance_that_did_not_start_is_planned_again() {
    let no_guidance: fn(&mut Value) = |reply| {
        if let Some(guidance) = reply.get_mut("guidance") {
            *guidance = Value::Null;
        }
    };
    let cases: [Garble; 5] = [
        ("route.plan", no_guidance),
        ("nav.start", |reply| *reply = json!("garbage")),
        ("nav.start", |reply| *reply = json!({})),
        ("nav.start", |reply| reply["nav"] = Value::Null),
        ("nav.start", |reply| reply["outcome"] = json!(7)),
    ];
    for (i, (method, how)) in cases.into_iter().enumerate() {
        let mut host = Host::start("step_free");
        host.garble(method, how);
        host.choose("L2");
        assert_eq!(host.phase, json!({ "kind": "needs_help", "reason": "fault" }), "{i}");
    }
}

/// Every reply must say itself whether the lift data behind it was stale.
#[test]
fn costs_are_taken_whole_or_not_at_all() {
    let cases: [fn(&mut Value); 12] = [
        |reply| *reply = json!("garbage"),
        |reply| *reply = Value::Null,
        |reply| drop(reply.as_object_mut().unwrap().remove("stale_overlay")),
        |reply| reply["stale_overlay"] = Value::Null,
        |reply| reply["stale_overlay"] = json!(0),
        |reply| drop(reply.as_object_mut().unwrap().remove("fence")),
        |reply| reply["fence"] = json!({ "package_generation": 1 }),
        |reply| drop(reply.as_object_mut().unwrap().remove("rows")),
        |reply| drop(reply["rows"].as_array_mut().unwrap().pop()),
        |reply| drop(reply["rows"][0].as_object_mut().unwrap().remove("cost")),
        |reply| reply["rows"][0]["cost"] = json!({ "duration_s": "60", "distance_m": 1.0 }),
        |reply| reply["rows"][0]["cost"] = json!({ "duration_s": -1.0, "distance_m": 1.0 }),
    ];
    for (i, how) in cases.into_iter().enumerate() {
        let mut t = demo_session();
        let mut host = Host::start("step_free");
        host.garble("route.costs", how);
        let commands = call(&mut t, "journey.start", start_payload(host.now, "step_free"));
        std::mem::swap(&mut host.transit, &mut t);
        host.run(commands);
        assert_eq!(host.phase, json!({ "kind": "needs_help", "reason": "fault" }), "{i}");
        assert_eq!(host.state()["offers"], Value::Null, "{i}: nothing was priced");
        assert_eq!(host.sent("route.costs"), 4, "{i}: each side asked twice");
    }
}

#[test]
fn a_mount_counts_only_with_its_token() {
    for (i, (how, mounts)) in [
        ((|reply| *reply = json!("garbage")) as fn(&mut Value), 2),
        (|reply| *reply = Value::Null, 2),
        (|reply| *reply = json!({}), 2),
        (|reply| *reply = json!(false), 2),
        (|reply| *reply = json!(-1), 2),
        (|_| {}, 1),
        (|reply| *reply = json!({ "generation": 3 }), 1),
    ]
    .into_iter()
    .enumerate()
    {
        let mut host = Host::start("step_free");
        host.choose("L2");
        host.run_to(395);
        host.event(json!({ "kind": "im_on", "car": "as_advised" }));
        host.garble("mount", how);
        host.run_to(600);
        assert_eq!(host.sent("mount"), mounts, "{i}");
        let told = host.sent.iter().filter(|(method, payload)| method == "notify" && payload["kind"] == "map_failed").count();
        assert_eq!(told, mounts - 1, "{i}: tried once more, then said");
        host.event(json!({ "kind": "tick" }));
        assert_eq!(host.phase["kind"], "riding", "{i}: the journey goes on without the map");
    }
}

/// The stride is a help, not a need: a bad one is dropped, and B starts from its own.
#[test]
fn a_bad_stride_is_not_carried_to_b() {
    for (i, how) in [
        (|reply| *reply = json!("garbage")) as fn(&mut Value),
        |reply| *reply = json!({}),
        |reply| reply["stride_milli"] = json!("1080"),
        |reply| reply["stride_milli"] = json!(0),
        |reply| reply["stride_milli"] = json!(i64::MAX),
        |reply| drop(reply.as_object_mut().unwrap().remove("samples")),
        |reply| reply["samples"] = json!(-1),
    ]
    .into_iter()
    .enumerate()
    {
        let mut host = Host::start("step_free");
        host.choose("L2");
        host.run_to(395);
        host.garble("position.calibration", how);
        host.event(json!({ "kind": "im_on", "car": "as_advised" }));
        assert_eq!(host.sent("position.calibration"), 1);
        assert_eq!(host.state()["snapshot"]["stride_milli"], Value::Null, "{i}");
        assert_eq!(host.phase["kind"], "riding", "{i}");
    }
}
