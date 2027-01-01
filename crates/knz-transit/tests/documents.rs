//! The three transit documents: strict readers, JSON Schemas, and the
//! load-time calibration checks (SPEC §4.1 to §4.3, invariant 11).
mod common;

use common::*;
use knz_core::routing::graph::NodeKind;
use knz_transit::calibration::{validate, CalibrationDoc, CalibrationError, FaceFault, OpenPackage};
use knz_transit::ids::{FormationId, RailwayId};
use knz_transit::live::LiveDoc;
use knz_transit::network::Network;
use knz_transit::provider::{demo, demo_live_doc, demo_network_doc};
use knz_transit::{DataMode, DocError};
use serde_json::{json, Value};

fn schema(name: &str) -> jsonschema::Validator {
    let text = match name {
        "calibration" => include_str!("../../../schemas/transit-calibration.v1.schema.json"),
        "network" => include_str!("../../../schemas/transit-network.v1.schema.json"),
        "live" => include_str!("../../../schemas/transit-live.v1.schema.json"),
        _ => unreachable!(),
    };
    jsonschema::options().should_validate_formats(true).build(&serde_json::from_str(text).unwrap()).unwrap()
}

/// The examples in SPEC §4.1 to §4.3, with real values where the text has placeholders.
fn spec_calibration() -> Value {
    json!({"schema": "transit-calibration.v1", "station_id": "synthetic-transit-a",
     "package_sha256": sha(A), "calibration_seq": 1,
     "faces": [{
       "face_id": "a-b1-1", "level_id": calibration_json(A)["faces"][0]["level_id"], "platform_number": "1",
       "railway": "odpt.Railway:Synthetic.Demo", "station": "odpt.Station:Synthetic.Demo.A",
       "rail_directions": ["odpt.RailDirection:Synthetic.Eastbound"],
       "axis_mm": [[-75000, -17000, -6000], [75000, -17000, -6000]],
       "track_mm": [[-110000, -26600, -6000], [110000, -26600, -6000]],
       "formations": [{
         "formation_id": "synthetic-6", "cars": 6, "car_pitch_mm": 20000,
         "nose_s_mm": 135000, "travel_sign": 1,
         "numbers_front_to_back": [6, 5, 4, 3, 2, 1], "wheelchair_k": [1, 4],
         "stop_evidence": "synthetic", "numbering_evidence": "synthetic"}],
       "access": [
         {"node_id": 411, "s_mm": 25000, "clear_mm": [15000, 35000]},
         {"node_id": 434, "s_mm": 45000, "clear_mm": [35000, 55000]}]}]})
}

fn spec_network() -> Value {
    json!({"schema": "transit-network.v1", "railway": "odpt.Railway:Synthetic.Demo",
     "service_date": "2030-01-01", "service_day_start_unix_ms": 1893423600000_i64,
     "valid_until_unix_ms": 1893524400000_i64,
     "source": {"host_tier": "synthetic", "issued": "2030-01-01", "attribution_id": "synthetic"},
     "geometry": {"kind": "station_to_station", "polyline_e7": null},
     "stations": [
       {"id": "odpt.Station:Synthetic.Demo.Prev", "name": {"ja": "架空前", "en": "Prev"}, "lon_e7": 1500000000, "lat_e7": 300000000},
       {"id": "odpt.Station:Synthetic.Demo.A", "name": {"ja": "架空A", "en": "Demo A"}, "lon_e7": 1500100000, "lat_e7": 300000000}],
     "services": [{
       "train_number": "L1", "direction": "odpt.RailDirection:Synthetic.Eastbound",
       "train_type": {"ja": "各停", "en": "Local"}, "destination": {"ja": "架空終点", "en": "Demo Terminus"},
       "cars": null, "reverses_after": [], "stops": [[0, null, 32280], [1, 32550, 32580]]}]})
}

fn spec_live() -> Value {
    json!({"schema": "transit-live.v1", "railway": "odpt.Railway:Synthetic.Demo", "live_seq": 42,
     "generated_at_unix_ms": 1893456000000_i64, "upstream": "ok", "notices": [],
     "trains": [{
       "train_number": "L1", "direction": "odpt.RailDirection:Synthetic.Eastbound",
       "from": 0, "to": 1, "delay_s": 60, "cars": null,
       "observed_at_unix_ms": 1893455990000_i64, "valid_until_unix_ms": 1893456290000_i64}]})
}

fn read(kind: &str, bytes: &[u8]) -> Result<Value, DocError> {
    match kind {
        "calibration" => CalibrationDoc::parse(bytes).map(|d| serde_json::to_value(d).unwrap()),
        "network" => Network::parse(bytes, DataMode::Demo).map(|n| serde_json::to_value(n.doc()).unwrap()),
        "live" => LiveDoc::parse(bytes).map(|d| serde_json::to_value(d).unwrap()),
        _ => unreachable!(),
    }
}

fn samples() -> Vec<(&'static str, Value)> {
    let mut docs = vec![
        ("calibration", spec_calibration()),
        ("calibration", calibration_json(A)),
        ("calibration", calibration_json(B)),
        ("network", spec_network()),
        ("network", serde_json::to_value(demo_network_doc()).unwrap()),
        ("live", spec_live()),
    ];
    for now in [demo::CLOCK_START_UNIX_MS, demo::T_UNIX_MS + 200_000, demo::T_UNIX_MS + 700_000] {
        docs.push(("live", serde_json::to_value(demo_live_doc(now)).unwrap()));
    }
    docs
}

#[test]
fn schemas_and_readers_accept_every_sample() {
    for (kind, doc) in samples() {
        schema(kind).validate(&doc).unwrap_or_else(|e| panic!("{kind} schema: {e}\n{doc}"));
        let bytes = serde_json::to_vec(&doc).unwrap();
        // The reader keeps every field: writing it back gives the same document.
        assert_eq!(read(kind, &bytes).unwrap(), doc, "{kind} round trip");
    }
}

/// The paths of some integer fields in each sample kind.
fn integer_paths(kind: &str) -> Vec<Vec<Value>> {
    let p = |parts: &[Value]| parts.to_vec();
    match kind {
        "calibration" => vec![
            p(&[json!("calibration_seq")]),
            p(&[json!("faces"), json!(0), json!("axis_mm"), json!(0), json!(1)]),
            p(&[json!("faces"), json!(0), json!("formations"), json!(0), json!("car_pitch_mm")]),
            p(&[json!("faces"), json!(0), json!("formations"), json!(0), json!("nose_s_mm")]),
            p(&[json!("faces"), json!(0), json!("formations"), json!(0), json!("numbers_front_to_back"), json!(2)]),
            p(&[json!("faces"), json!(0), json!("access"), json!(1), json!("clear_mm"), json!(0)]),
        ],
        "network" => vec![
            p(&[json!("service_day_start_unix_ms")]),
            p(&[json!("stations"), json!(1), json!("lon_e7")]),
            p(&[json!("services"), json!(0), json!("stops"), json!(1), json!(1)]),
        ],
        "live" => vec![
            p(&[json!("live_seq")]),
            p(&[json!("trains"), json!(0), json!("delay_s")]),
            p(&[json!("trains"), json!(0), json!("from")]),
            p(&[json!("trains"), json!(0), json!("observed_at_unix_ms")]),
        ],
        _ => unreachable!(),
    }
}

fn at<'v>(doc: &'v mut Value, path: &[Value]) -> &'v mut Value {
    path.iter().fold(doc, |v, key| match key {
        Value::String(k) => &mut v[k.as_str()],
        Value::Number(i) => &mut v[i.as_u64().unwrap() as usize],
        _ => unreachable!(),
    })
}

/// The document as text with the value at `path` written exactly as `raw`.
fn with_raw(doc: &Value, path: &[Value], raw: &str) -> Vec<u8> {
    let mut doc = doc.clone();
    *at(&mut doc, path) = json!("@@RAW@@");
    serde_json::to_string(&doc).unwrap().replacen("\"@@RAW@@\"", raw, 1).into_bytes()
}

#[test]
fn signed_docs_are_integer_only() {
    for (kind, doc) in [("calibration", spec_calibration()), ("network", spec_network()), ("live", spec_live())] {
        for path in integer_paths(kind) {
            let original = at(&mut doc.clone(), &path).to_string();
            assert!(read(kind, &with_raw(&doc, &path, &original)).is_ok(), "{kind} {path:?}: an integer is fine");
            for raw in ["1.0", "0.5", "1e2", "-0.0", "7.000"] {
                let bytes = with_raw(&doc, &path, raw);
                assert!(matches!(read(kind, &bytes), Err(DocError::Shape(_))), "{kind} {path:?} = {raw} was accepted");
            }
            // JSON Schema counts 1.0 as an integer; it refuses a real fraction.
            let fraction: Value = serde_json::from_slice(&with_raw(&doc, &path, "0.5")).unwrap();
            assert!(!schema(kind).is_valid(&fraction), "{kind} schema accepted 0.5 at {path:?}");
        }
    }
}

#[test]
fn unknown_field_is_rejected() {
    let objects: [(&str, Value, &[&[&str]]); 3] = [
        ("calibration", spec_calibration(), &[&[], &["faces", "0"], &["faces", "0", "formations", "0"], &["faces", "0", "access", "0"]]),
        ("network", spec_network(), &[&[], &["source"], &["geometry"], &["stations", "0"], &["stations", "0", "name"], &["services", "0"]]),
        ("live", spec_live(), &[&[], &["trains", "0"]]),
    ];
    for (kind, doc, paths) in objects {
        for path in paths {
            let path: Vec<Value> = path.iter().map(|p| p.parse::<u64>().map_or_else(|_| json!(p), |i| json!(i))).collect();
            let mut changed = doc.clone();
            at(&mut changed, &path)["surprise"] = json!(1);
            assert!(read(kind, &serde_json::to_vec(&changed).unwrap()).is_err(), "{kind} {path:?}");
            assert!(!schema(kind).is_valid(&changed), "{kind} schema {path:?}");
        }
    }
    let mut notice = spec_live();
    notice["notices"] = json!([{"kind": "info", "train_number": null, "text": {"ja": "お知らせ"}, "url": "x"}]);
    assert!(LiveDoc::parse(&serde_json::to_vec(&notice).unwrap()).is_err());
    notice["notices"][0].as_object_mut().unwrap().remove("url");
    assert!(LiveDoc::parse(&serde_json::to_vec(&notice).unwrap()).is_ok());
    assert!(schema("live").is_valid(&notice));
}

#[test]
fn wrong_schema_repeated_and_missing_fields_are_rejected() {
    for (kind, doc) in [("calibration", spec_calibration()), ("network", spec_network()), ("live", spec_live())] {
        let mut wrong = doc.clone();
        wrong["schema"] = json!("transit-other.v1");
        assert!(matches!(read(kind, &serde_json::to_vec(&wrong).unwrap()), Err(DocError::Shape(_))), "{kind}");
        assert!(!schema(kind).is_valid(&wrong));
        // Serde's other spellings of a unit variant, and other types, are not the string.
        let tag = doc["schema"].as_str().unwrap().to_owned();
        for shape in
            [json!({tag.as_str(): null}), json!({tag.as_str(): {}}), json!({tag.as_str(): []}), json!([tag]), json!(null), json!(0), json!(1), json!("V1")]
        {
            let mut wrong = doc.clone();
            wrong["schema"] = shape;
            assert!(matches!(read(kind, &serde_json::to_vec(&wrong).unwrap()), Err(DocError::Shape(_))), "{kind} accepted schema {}", wrong["schema"]);
            assert!(!schema(kind).is_valid(&wrong));
        }
        // The same key twice.
        let text = serde_json::to_string(&doc).unwrap().replacen("\"schema\":", "\"station_id\":\"x\",\"railway\":\"y\",\"schema\":", 1);
        assert!(read(kind, text.as_bytes()).is_err(), "{kind} accepted a repeated field");
    }
    // A nullable field must still be written.
    for (kind, mut doc, path, field) in [
        ("calibration", spec_calibration(), vec![json!("faces"), json!(0), json!("formations"), json!(0)], "nose_s_mm"),
        ("calibration", spec_calibration(), vec![json!("faces"), json!(0), json!("formations"), json!(0)], "wheelchair_k"),
        ("network", spec_network(), vec![json!("services"), json!(0)], "cars"),
        ("network", spec_network(), vec![json!("geometry")], "polyline_e7"),
        ("live", spec_live(), vec![json!("trains"), json!(0)], "to"),
        ("live", spec_live(), vec![json!("trains"), json!(0)], "delay_s"),
    ] {
        at(&mut doc, &path).as_object_mut().unwrap().remove(field);
        assert!(read(kind, &serde_json::to_vec(&doc).unwrap()).is_err(), "{kind} without {field}");
        assert!(!schema(kind).is_valid(&doc));
    }
}

#[test]
fn network_rules() {
    let bytes = |doc: &Value| serde_json::to_vec(doc).unwrap();
    assert_eq!(Network::parse(&bytes(&spec_network()), DataMode::Production), Err(DocError::SyntheticRefused));
    // A public source does not make the demo's line real, nor do real ids make a synthetic source public.
    let mut public = spec_network();
    public["source"]["host_tier"] = json!("public");
    assert_eq!(Network::parse(&bytes(&public), DataMode::Production), Err(DocError::SyntheticRefused));
    let mut public: Value = serde_json::from_str(&spec_network().to_string().replace(":Synthetic.", ":Example.")).unwrap();
    assert_eq!(Network::parse(&bytes(&public), DataMode::Production), Err(DocError::SyntheticRefused));
    public["source"]["host_tier"] = json!("public");
    assert!(Network::parse(&bytes(&public), DataMode::Production).is_ok());
    let broken = [
        ("stops", json!([[0, null, 32280], [1, 32550, 32580], [2, 32600, null]])), // no station 2
        ("stops", json!([[0, null, 32280], [1, 32200, 32580]])),                   // back in time
        ("stops", json!([[0, null, null], [1, 32550, 32580]])),                    // first stop never leaves
        ("stops", json!([[0, null, 32280], [0, 32550, null]])),                    // the same station twice
        ("stops", json!([[0, null, 32280]])),                                      // one stop
        ("stops", json!([[0, null, 32280, 1], [1, 32550, 32580]])),                // four elements
        ("stops", json!([[0, 32280], [1, 32550, 32580]])),                         // two elements
        ("reverses_after", json!([0])),                                            // not an inner stop
        ("cars", json!(0)),
    ];
    for (field, value) in broken {
        let mut doc = public.clone();
        doc["services"][0][field] = value.clone();
        assert!(Network::parse(&bytes(&doc), DataMode::Production).is_err(), "{field} = {value}");
    }
    let mut dup = public.clone();
    dup["stations"][1]["id"] = dup["stations"][0]["id"].clone();
    assert!(Network::parse(&bytes(&dup), DataMode::Production).is_err());
    let mut surveyed = public.clone();
    surveyed["geometry"]["kind"] = json!("surveyed");
    assert!(Network::parse(&bytes(&surveyed), DataMode::Production).is_err());
    surveyed["geometry"]["polyline_e7"] = json!([[1500000000, 300000000], [1500100000, 300000000]]);
    assert!(Network::parse(&bytes(&surveyed), DataMode::Production).is_ok());
    let mut date = public;
    date["service_date"] = json!("2030-02-30");
    assert!(matches!(Network::parse(&bytes(&date), DataMode::Production), Err(DocError::Shape(_))));
}

#[test]
fn a_synthetic_id_names_a_synthetic_operator() {
    for (id, synthetic) in [
        ("odpt.Railway:Synthetic.Demo", true),
        ("odpt.Railway:synthetic.Demo", true),
        ("odpt.Railway:Synthetic", true),
        ("Synthetic.Demo", true),
        ("odpt.Railway:Example.Synthetic", false),
        ("odpt.Railway:SyntheticRubber.Line", false),
        ("odpt.Railway:Example.Line", false),
    ] {
        assert_eq!(RailwayId::new(id).unwrap().is_synthetic(), synthetic, "{id}");
    }
}

#[test]
fn live_rules() {
    let mut doc = spec_live();
    doc["trains"][0]["to"] = json!(0);
    assert!(matches!(LiveDoc::parse(&serde_json::to_vec(&doc).unwrap()), Err(DocError::Invalid(_))));
    doc["trains"][0]["to"] = Value::Null;
    doc["trains"][0]["valid_until_unix_ms"] = json!(1);
    assert!(LiveDoc::parse(&serde_json::to_vec(&doc).unwrap()).is_err());
    doc["trains"][0]["valid_until_unix_ms"] = json!(1893456290000_i64);
    doc["trains"][0]["train_number"] = json!("");
    assert!(LiveDoc::parse(&serde_json::to_vec(&doc).unwrap()).is_err());
}

// Load-time checks of §4.1.

#[test]
fn fixture_calibrations_pass_in_demo_mode_only() {
    for id in [A, B] {
        let pkg = package(id);
        let open = OpenPackage { package: &pkg, sha256: &sha(id) };
        let calibration = validate(CalibrationDoc::parse(calibration_bytes(id)).unwrap(), open, DataMode::Demo).unwrap();
        assert_eq!((calibration.faces.len(), calibration.rejected.len()), (1, 0), "{id}");
        let face = &calibration.faces[0];
        assert_eq!(face.access_nodes().iter().map(|&n| pkg.graph().node_id(n)).collect::<Vec<_>>(), [411, 434, 433, 432, 431, 412]);
        assert_eq!(face.zone(), pkg.graph().zone_index("zone-synthetic"));
        let (railway, station, direction) = (&face.face().railway, &face.face().station, &face.face().rail_directions[0]);
        assert!(calibration.face_for(railway, station, direction).is_some());

        let production = validate(CalibrationDoc::parse(calibration_bytes(id)).unwrap(), open, DataMode::Production).unwrap();
        assert!(production.faces.is_empty());
        assert_eq!(production.rejected[0].fault, FaceFault::SyntheticEvidence);
    }
}

#[test]
fn calibration_for_another_package_is_refused() {
    let (pkg_a, pkg_b) = (package(A), package(B));
    let doc = || CalibrationDoc::parse(calibration_bytes(A)).unwrap();
    // A new export is a new package: the old calibration no longer applies.
    assert_eq!(validate(doc(), OpenPackage { package: &pkg_b, sha256: &sha(B) }, DataMode::Demo), Err(CalibrationError::WrongPackage));
    assert_eq!(validate(doc(), OpenPackage { package: &pkg_a, sha256: &sha(B) }, DataMode::Demo), Err(CalibrationError::WrongPackage));
    let mut other_station = calibration_json(A);
    other_station["station_id"] = json!("synthetic-transit-b");
    let other = CalibrationDoc::parse(&serde_json::to_vec(&other_station).unwrap()).unwrap();
    assert_eq!(validate(other, OpenPackage { package: &pkg_a, sha256: &sha(A) }, DataMode::Demo), Err(CalibrationError::WrongStation));
}

/// A good face plus a broken copy: only the copy is rejected.
fn broken(edit: impl FnOnce(&mut Value)) -> FaceFault {
    let mut doc = calibration_json(A);
    let mut copy = doc["faces"][0].clone();
    copy["face_id"] = json!("broken");
    edit(&mut copy);
    doc["faces"].as_array_mut().unwrap().push(copy);
    let calibration = validate_json(A, &doc, DataMode::Demo);
    assert_eq!(calibration.faces.len(), 1);
    assert_eq!(calibration.faces[0].face().face_id.as_str(), "a-b1-1");
    assert_eq!(calibration.rejected.len(), 1);
    assert_eq!(calibration.rejected[0].face_id.as_str(), "broken");
    calibration.rejected[0].fault.clone()
}

#[test]
fn failed_checks_reject_only_their_face() {
    let pkg = package(A);
    let g = pkg.graph();
    let b1 = pkg.levels().index_of(calibration_json(A)["faces"][0]["level_id"].as_str().unwrap()).unwrap();
    let id = || FormationId::new("synthetic-6").unwrap();
    // Check 2: the node exists, lies on the level and near the axis.
    assert_eq!(broken(|f| f["access"][0]["node_id"] = json!(999_999)), FaceFault::MissingNode { node_id: 999_999 });
    let off_level = (0..g.node_count() as u32).find(|&n| g.node_level(n) != b1).map(|n| g.node_id(n)).unwrap();
    assert_eq!(broken(|f| f["access"][0]["node_id"] = json!(off_level)), FaceFault::WrongLevel { node_id: off_level });
    assert_eq!(broken(|f| f["access"][0]["s_mm"] = json!(28_100)), FaceFault::OffAxis { node_id: 411 });
    assert_eq!(broken(|f| f["access"][0]["clear_mm"] = json!([26_000, 35_000])), FaceFault::BadClearInterval { node_id: 411 });
    // Check 3: no lift, gate or landing as a waiting place.
    let unsafe_node = (0..g.node_count() as u32)
        .find(|&n| g.node_level(n) == b1 && matches!(g.node_kind(n), NodeKind::Elevator | NodeKind::Gate | NodeKind::Landing))
        .map(|n| g.node_id(n))
        .expect("the fixture has a lift or landing on B1");
    assert_eq!(broken(|f| f["access"][0]["node_id"] = json!(unsafe_node)), FaceFault::UnsafeWaitingNode { node_id: unsafe_node });
    // Check 4: one fare zone. Two safe nodes on one level in different zones, with an axis through both.
    let safe = |n: u32| !matches!(g.node_kind(n), NodeKind::Elevator | NodeKind::Gate | NodeKind::Landing);
    let nodes: Vec<u32> = (0..g.node_count() as u32).filter(|&n| safe(n)).collect();
    let (x, y) = nodes
        .iter()
        .flat_map(|&x| nodes.iter().map(move |&y| (x, y)))
        .find(|&(x, y)| g.node_level(x) == g.node_level(y) && g.node_zone(x) != g.node_zone(y) && g.node_xyz(x) != g.node_xyz(y))
        .expect("the fixture has two fare zones on one level");
    let mm = |n: u32| g.node_xyz(n).map(|m| (m * 1000.0).round() as i32);
    let (px, py) = (mm(x), mm(y));
    let length = px.iter().zip(py).map(|(a, b)| f64::from(a - b).powi(2)).sum::<f64>().sqrt().floor() as i32;
    let level_id = pkg.levels().get(g.node_level(x)).level_id.clone();
    assert_eq!(
        broken(|f| {
            f["level_id"] = json!(level_id);
            f["axis_mm"] = json!([px, py]);
            f["access"] = json!([
                {"node_id": g.node_id(x), "s_mm": 0, "clear_mm": [0, 0]},
                {"node_id": g.node_id(y), "s_mm": length, "clear_mm": [length, length]}]);
            f["formations"] = json!([]);
        }),
        FaceFault::MixedFareZones
    );
    // Check 5: distinct numbers for every car; wheelchair cars below `cars`.
    let formation = |f: &mut Value, key: &str, value: Value| f["formations"][0][key] = value;
    assert_eq!(broken(|f| formation(f, "numbers_front_to_back", json!([6, 5, 4, 3, 2]))), FaceFault::BadNumbers { formation_id: id() });
    assert_eq!(broken(|f| formation(f, "numbers_front_to_back", json!([6, 5, 4, 3, 2, 2]))), FaceFault::BadNumbers { formation_id: id() });
    assert_eq!(broken(|f| formation(f, "wheelchair_k", json!([1, 6]))), FaceFault::BadWheelchairCars { formation_id: id() });
    assert_eq!(broken(|f| formation(f, "travel_sign", json!(0))), FaceFault::BadFormation { formation_id: id() });
    // Check 6: every car centre on the axis.
    assert_eq!(broken(|f| formation(f, "nose_s_mm", json!(165_000))), FaceFault::CarOffAxis { formation_id: id(), k: 0 });
    assert_eq!(broken(|f| formation(f, "nose_s_mm", json!(105_000))), FaceFault::CarOffAxis { formation_id: id(), k: 5 });
    // Unknown stop position: nothing to place, nothing to reject.
    let mut doc = calibration_json(A);
    doc["faces"][0]["formations"][0]["nose_s_mm"] = Value::Null;
    assert!(validate_json(A, &doc, DataMode::Demo).rejected.is_empty());
    // A level the package does not have, and a face id given twice.
    assert_eq!(broken(|f| f["level_id"] = json!("no-such-level")), FaceFault::UnknownLevel);
    let mut doc = calibration_json(A);
    let copy = doc["faces"][0].clone();
    doc["faces"].as_array_mut().unwrap().push(copy);
    let twice = validate_json(A, &doc, DataMode::Demo);
    assert_eq!((twice.faces.len(), twice.rejected[0].fault.clone()), (1, FaceFault::DuplicateFace));
}
