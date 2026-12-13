//! Optional `.knznav` 1.4 fields: connector edge bearings, POI frontage,
//! salience, sign codes, entrances and name flags, and manifest conventions.
//! Every field is additive: packages without them load exactly as before.
//! All inputs are synthetic.

mod common;

use common::{demo, edge_between, expect_route, fresh_session, node, open, request};
use knz_core::guidance::{GuidedRoute, Labels, Maneuver};
use knz_core::package::l10n::Lang;
use knz_core::package::manifest::{ElevationSource, EscalatorStandSide};
use knz_core::package::LoadedPackage;
use knz_core::routing::Profile;
use knz_core::testkit::{demo_station, DemoOptions, Fixture, GraphAuthor, LEVEL_1F, LEVEL_1F_ANNEX, LEVEL_2F, LEVEL_B1, NOW_MS};
use serde_json::{json, Value};

fn guide(pkg: &std::sync::Arc<LoadedPackage>, from: u32, to: u32, profile: Profile) -> GuidedRoute {
    let mut session = fresh_session(pkg);
    let route = expect_route(session.route(&request(pkg, from, to, profile), NOW_MS).unwrap());
    session.guide(&route, &Labels::default())
}

fn with(graph: &GraphAuthor, pois: Vec<Value>) -> Fixture {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = graph.graph("1.1");
    fixture.pois = json!({ "pois": pois });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    fixture
}

/// South-to-north approach to an elevator at the origin; the 2F corridor runs west.
fn elevator_station(elevator: Value) -> Fixture {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -20.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    g.node(4, -20.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({}));
    let mut extra = json!({ "connector": "elevator", "asset_id": "ev-x", "width_m": 0.9 });
    for (k, v) in elevator.as_object().unwrap() {
        extra[k] = v.clone();
    }
    g.edge(2, 3, extra);
    g.edge(3, 4, json!({}));
    with(&g, Vec::new())
}

fn after_elevator(guided: &GuidedRoute) -> Maneuver {
    let at = guided.steps.iter().position(|s| s.maneuver == Maneuver::TakeElevator).expect("elevator step");
    guided.steps[at + 1].maneuver
}

#[test]
fn packages_without_1_4_fields_load_unchanged() {
    let pkg = demo();
    assert!(pkg.graph().edges().iter().all(|e| e.start_bearing_deg.is_none() && e.end_bearing_deg.is_none()));
    assert_eq!(pkg.manifest().conventions.escalator_stand_side, None);
    let info = pkg.pois().get(pkg.pois().index_of("poi-info").unwrap());
    assert_eq!((info.frontage_xy, info.salience, info.signage_code.as_deref()), (None, None, None));
    assert!(info.entrances.is_empty() && !info.name_generic && !info.name_machine);
    assert_eq!(info.anchor_xy(), [info.xyz[0], info.xyz[1]], "no frontage: the position stands in");
}

#[test]
fn edge_bearings_parse_and_fold_into_compass_range() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 10.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(4, 30.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({ "start_bearing_deg": 270.0, "end_bearing_deg": 90.0 }));
    g.edge(2, 3, json!({ "start_bearing_deg": -90.0, "end_bearing_deg": 450.0 }));
    g.edge(3, 4, json!({ "start_bearing_deg": null, "end_bearing_deg": 360.0 }));
    let pkg = open(&with(&g, Vec::new()));
    let graph = pkg.graph();
    let bearings = |a, b| {
        let e = graph.edge(edge_between(&pkg, a, b));
        (e.start_bearing_deg, e.end_bearing_deg)
    };
    assert_eq!(bearings(1, 2), (Some(270.0), Some(90.0)));
    assert_eq!(bearings(2, 3), (Some(270.0), Some(90.0)));
    assert_eq!(bearings(3, 4), (None, Some(0.0)));
    let e = graph.edge(edge_between(&pkg, 1, 2));
    assert_eq!((e.exit_bearing_deg(false), e.exit_bearing_deg(true)), (Some(90.0), Some(270.0)));
}

#[test]
fn elevator_exit_bearing_prefers_authored_edge_bearing_then_door_hint() {
    // Authored: stepping out at 2F faces north; walked back down, it faces south.
    let authored = open(&elevator_station(json!({ "start_bearing_deg": 180.0, "end_bearing_deg": 0.0, "door_hint": { "entry": "front", "exit": "front" } })));
    let up = guide(&authored, 1, 4, Profile::StepFree);
    assert_eq!(up.transitions[0].exit_bearing_deg, Some(0.0), "the authored bearing beats the door hint");
    assert_eq!(after_elevator(&up), Maneuver::TurnLeft, "facing north, the west corridor is a left turn");
    let down = guide(&authored, 4, 1, Profile::StepFree);
    assert_eq!(down.transitions[0].exit_bearing_deg, Some(180.0), "reversed hops read start_bearing_deg");
    assert_eq!(after_elevator(&down), Maneuver::Continue, "facing south, the corridor runs straight on");

    // No bearing: the door hint turned by the approach. Walked in northbound,
    // a single-door cab lets the traveller out facing south.
    let door = open(&elevator_station(json!({ "door_hint": { "entry": "front", "exit": "front" } })));
    let up = guide(&door, 1, 4, Profile::StepFree);
    assert!((up.transitions[0].exit_bearing_deg.unwrap() - 180.0).abs() < 1.0);
    assert_eq!(after_elevator(&up), Maneuver::TurnRight, "facing south, west is to the right");

    // Nothing to go on: no exit bearing, and no invented turn.
    let bare = open(&elevator_station(json!({})));
    let up = guide(&bare, 1, 4, Profile::StepFree);
    assert_eq!(up.transitions[0].exit_bearing_deg, None);
    assert_eq!(after_elevator(&up), Maneuver::Continue);
    assert_eq!(up.steps[after_elevator_index(&up)].turn_deg, None);
}

fn after_elevator_index(guided: &GuidedRoute) -> usize {
    guided.steps.iter().position(|s| s.maneuver == Maneuver::TakeElevator).unwrap() + 1
}

#[test]
fn escalator_exit_bearing_falls_back_to_its_last_run() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -20.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "landing");
    g.node(3, 0.0, 12.0, LEVEL_2F, "landing");
    g.node(4, 20.0, 12.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "es-x" }));
    g.edge(3, 4, json!({}));
    let pkg = open(&with(&g, Vec::new()));
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    assert!(guided.transitions[0].exit_bearing_deg.unwrap().abs() < 1.0, "riding north");
    assert_eq!(guided.steps.last().unwrap().maneuver, Maneuver::Arrive);
    assert!(guided.steps.iter().any(|s| s.maneuver == Maneuver::TurnRight), "east off a northbound escalator is right");
}

#[test]
fn fare_gate_edge_name_reaches_its_step() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 10.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 12.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 30.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-a", "name": { "ja": "中央改札", "en": "Central Gate" } }));
    g.edge(3, 4, json!({ "fare_zone_id": "paid-a" }));
    let pkg = open(&with(&g, Vec::new()));
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    let gate = guided.steps.iter().find(|s| s.maneuver == Maneuver::PassTicketGate).expect("gate step");
    let name = gate.name.as_ref().expect("gate name");
    assert_eq!((name.ja(), name.en()), ("中央改札", "Central Gate"));
    assert!(guided.steps.iter().filter(|s| !matches!(s.maneuver, Maneuver::PassTicketGate | Maneuver::Arrive)).all(|s| s.name.is_none()));
    let arrive = guided.steps.last().filter(|s| s.maneuver == Maneuver::Arrive).expect("arrive step");
    assert_eq!(arrive.name.as_ref().map(knz_core::package::l10n::CompactL10n::en), Some("your destination"), "an arrival names its destination");
}

#[test]
fn poi_frontage_salience_sign_code_entrances_and_name_flags() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    let geo = g.geo;
    let (flon, flat) = geo.lon_lat(5.0, -3.0);
    let mut shop = g.poi("poi-shop", json!({ "ja": "店舗", "en": "Shop", "_generic": true }), "shop", LEVEL_1F, (5.0, -12.0), 1);
    shop["frontage"] = json!([flon, flat]);
    shop["salience"] = json!(1.7);
    shop["signage_code"] = json!("S4");
    shop["entrances"] = json!([1, 2, 999_999, 5_000_000_000_u64]);
    let mut kiosk = g.poi(
        "poi-kiosk",
        json!({ "ja": "売店", "zh-Hant": "小賣店", "en": "Kiosk", "ko": { "future": true }, "_machine": ["en"] }),
        "shop",
        LEVEL_1F,
        (15.0, 2.0),
        2,
    );
    kiosk["salience"] = json!(-0.5);
    kiosk["signage_code"] = json!("");
    kiosk["frontage"] = json!([200.0, 95.0]);
    let unnamed = json!({ "poi_id": "poi-unnamed", "category": "room", "level_id": LEVEL_1F.0, "nearest_node_id": 1 });
    let pkg = open(&with(&g, vec![shop, kiosk, unnamed]));
    let pois = pkg.pois();

    let shop = pois.get(pois.index_of("poi-shop").unwrap());
    let [fx, fy] = shop.frontage_xy.expect("frontage projected");
    assert!((fx - 5.0).abs() < 0.05 && (fy + 3.0).abs() < 0.05, "WGS84 frontage lands at (5, -3) m: {fx} {fy}");
    assert_eq!(shop.anchor_xy(), [fx, fy], "the frontage is what a traveller sees");
    assert!((shop.xyz[1] + 12.0).abs() < 0.05, "the position stays the room's own");
    assert_eq!(shop.salience, Some(1.0), "salience clamps to 0..=1");
    assert_eq!(shop.signage_code.as_deref(), Some("S4"));
    assert_eq!(shop.entrances, [node(&pkg, 1), node(&pkg, 2)], "unknown and out-of-range entrance ids drop out");
    assert!(shop.name_generic && !shop.name_machine);
    assert_eq!(shop.name.is_generic(), shop.name_generic);

    let kiosk = pois.get(pois.index_of("poi-kiosk").unwrap());
    assert_eq!(kiosk.salience, Some(0.0));
    assert_eq!(kiosk.signage_code, None, "an empty code is no code");
    assert_eq!(kiosk.frontage_xy, None, "an out-of-range frontage is dropped");
    assert!(!kiosk.name_generic && kiosk.name_machine);
    assert_eq!((kiosk.name.ja(), kiosk.name.en()), ("売店", "Kiosk"));
    assert_eq!(kiosk.name.get(Lang::ZhHant), "小賣店", "schema 1.4 languages are read");
    assert_eq!(kiosk.name.get(Lang::Ko), "Kiosk", "a shape this reader predates is skipped, not misread");
    assert!(kiosk.name.is_machine(Lang::En) && !kiosk.name.is_machine(Lang::ZhHant));

    let unnamed = pois.get(pois.index_of("poi-unnamed").unwrap());
    assert!(unnamed.name_generic, "a fallback id is not a name anyone can read");
    assert!(unnamed.name.is_generic() && !unnamed.name.ja_is_signage(), "the name says so too");
}

#[test]
fn manifest_conventions_escalator_stand_side() {
    for (raw, expected) in [
        (json!({ "escalator_stand_side": "left" }), Some(EscalatorStandSide::Left)),
        (json!({ "escalator_stand_side": "right", "future_hint": [1, 2] }), Some(EscalatorStandSide::Right)),
        (json!({ "escalator_stand_side": "none" }), None),
        (json!({}), None),
        (json!(null), None),
        (json!({ "escalator_stand_side": null }), None),
    ] {
        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.manifest["conventions"] = raw;
        let pkg = open(&fixture);
        assert_eq!(pkg.manifest().conventions.escalator_stand_side, expected);
    }
}

#[test]
fn floor_elevation_provenance_and_building_membership() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.manifest["schema_version"] = json!("1.4");
    fixture.graph["schema_version"] = json!("1.4");
    fixture.manifest["buildings"] = json!([
        { "building_id": "bldg-main", "name": { "ja": "本館", "en": "Main" } },
        { "building_id": "bldg-annex", "name": { "ja": "別館", "en": "Annex" } },
    ]);
    for floor in fixture.manifest["floors"].as_array_mut().unwrap() {
        let (source, building) = match floor["level_id"].as_str().unwrap() {
            id if id == LEVEL_2F.0 => ("source_network", "bldg-main"),
            id if id == LEVEL_1F.0 => ("surveyed", "bldg-main"),
            id if id == LEVEL_1F_ANNEX.0 => ("estimated", "bldg-annex"),
            _ => continue,
        };
        floor["elevation_source"] = json!(source);
        floor["building_id"] = json!(building);
    }
    let pkg = open(&fixture);
    let levels = pkg.levels();
    let level = |id: &str| levels.get(levels.index_of(id).unwrap());

    // Each provenance stays distinct; only `estimated` widens the height gates.
    for (id, source, estimated) in [
        (LEVEL_2F.0, ElevationSource::SourceNetwork, false),
        (LEVEL_1F.0, ElevationSource::Surveyed, false),
        (LEVEL_1F_ANNEX.0, ElevationSource::Estimated, true),
        (LEVEL_B1.0, ElevationSource::Unknown, false),
    ] {
        assert_eq!((level(id).elevation_source, level(id).elevation_is_estimated()), (source, estimated), "{id}");
    }
    let manifest_floor = pkg.manifest().floors.iter().find(|f| f.level_id == LEVEL_2F.0).unwrap();
    assert_eq!(serde_json::to_value(manifest_floor).unwrap()["elevation_source"], "source_network");
    assert_eq!(serde_json::to_value(level(LEVEL_2F.0)).unwrap()["elevation_source"], "source_network");
    assert!(serde_json::to_value(level(LEVEL_B1.0)).unwrap().get("elevation_source").is_none(), "unknown stays omitted");

    // The shared 1F mesh stands for both buildings, whichever member is canonical.
    let shared = levels.group_of(levels.index_of(LEVEL_1F.0).unwrap());
    assert_eq!(shared.members.len(), 2);
    assert_eq!(levels.buildings_of(shared), ["bldg-annex", "bldg-main"]);
    assert_eq!(levels.buildings_of(levels.group_of(levels.index_of(LEVEL_B1.0).unwrap())), Vec::<String>::new());
}
