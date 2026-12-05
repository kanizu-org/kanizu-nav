//! The `rflag`-locked snap fallback: a low-precision legacy record snaps to
//! the nearest canonical point on its own floor and its own side of the
//! fare gates — never across either, however close the other side is.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::{find, Harness, SAKURAMACHI_CENTRAL};
use knz_core::routing::graph::UNPAID_ZONE;
use knz_core::testkit::Rng;
use nav_gateway::demo;
use nav_gateway::package::StationPackage;
use nav_gateway::snap::{self, FareLock};
use serde_json::Value;

#[test]
fn the_nearest_target_is_always_on_the_requested_floor() {
    for station in demo::stations() {
        let package = StationPackage::load(Arc::from(station.package.clone())).expect("demo package loads");
        let floors: BTreeSet<u16> = package.targets.iter().map(|target| target.floor).collect();
        assert!(floors.len() >= 2, "{}: a floor lock needs floors to tell apart", station.id);

        let mut rng = Rng::new(9);
        let mut closer_elsewhere = 0;
        for _ in 0..3_000 {
            let point = [rng.unit() * 200.0 - 40.0, rng.unit() * 140.0 - 70.0];
            let nearest_anywhere = package.targets.iter().map(|t| (t.east_m - point[0]).hypot(t.north_m - point[1])).fold(f64::INFINITY, f64::min);
            for &floor in &floors {
                let hit = snap::nearest(&package.targets, point, floor, &FareLock::Either, f64::INFINITY).expect("every floor has targets");
                let target = &package.targets[hit.target];
                assert_eq!(target.floor, floor, "{}: snapped across floors to {}", station.id, target.id);
                let nearest_here = package
                    .targets
                    .iter()
                    .filter(|t| t.floor == floor)
                    .map(|t| (t.east_m - point[0]).hypot(t.north_m - point[1]))
                    .fold(f64::INFINITY, f64::min);
                assert!((hit.distance_m - nearest_here).abs() < 1e-9);
                if nearest_anywhere + 1e-6 < hit.distance_m {
                    closer_elsewhere += 1;
                }
            }
            // Out of reach means no snap, not a farther floor.
            for &floor in &floors {
                if let Some(hit) = snap::nearest(&package.targets, point, floor, &FareLock::Either, 5.0) {
                    assert!(hit.distance_m <= 5.0 && package.targets[hit.target].floor == floor);
                }
            }
        }
        assert!(closer_elsewhere > 500, "{}: only {closer_elsewhere} probes had a nearer target on another floor", station.id);
    }
}

#[test]
fn the_fare_lock_keeps_a_record_on_its_side_of_the_gates() {
    let station = demo::stations().remove(0);
    let package = StationPackage::load(Arc::from(station.package.clone())).unwrap();
    let floors: BTreeSet<u16> = package.targets.iter().map(|target| target.floor).collect();
    let mut rng = Rng::new(11);
    let (mut paid_hits, mut unpaid_hits) = (0, 0);
    for _ in 0..3_000 {
        let point = [rng.unit() * 160.0 - 20.0, rng.unit() * 100.0 - 50.0];
        for &floor in &floors {
            if let Some(hit) = snap::nearest(&package.targets, point, floor, &FareLock::Unpaid, f64::INFINITY) {
                let target = &package.targets[hit.target];
                assert!(target.fare_zone.is_none() || target.boundary, "an unpaid record snapped into {:?}", target.fare_zone);
                unpaid_hits += 1;
            }
            if let Some(hit) = snap::nearest(&package.targets, point, floor, &FareLock::Paid, f64::INFINITY) {
                let target = &package.targets[hit.target];
                assert!(target.fare_zone.is_some() || target.boundary, "a paid record snapped outside the gates to {}", target.id);
                paid_hits += 1;
            }
            if let Some(hit) = snap::nearest(&package.targets, point, floor, &FareLock::PaidZone("zone-b".to_owned()), f64::INFINITY) {
                let target = &package.targets[hit.target];
                assert!(target.fare_zone.as_deref() == Some("zone-b") || target.boundary, "{}", target.id);
            }
        }
    }
    assert!(paid_hits > 0 && unpaid_hits > paid_hits);
}

/// The same property on what the gateway actually publishes.
#[tokio::test]
async fn published_records_keep_their_floor_and_fare_side() {
    let h = Harness::start().await;
    let station = h.station(SAKURAMACHI_CENTRAL);
    let package = StationPackage::load(Arc::from(station.package.clone())).unwrap();
    let (graph, levels) = (package.pkg.graph(), package.pkg.levels());
    let directory = h.get("/cdn/stations/sakuramachi-central/directory.json").await.json();

    let mut routed = 0;
    let feed = station.upstream.facilities.iter().chain(&station.upstream.stores);
    for upstream in feed.filter(|entity| !entity.deleted && entity.external.is_none()) {
        let published = directory["facilities"]
            .as_array()
            .unwrap()
            .iter()
            .chain(directory["stores"].as_array().unwrap())
            .find(|e| e["id"] == upstream.id.as_str())
            .expect("published");
        let Some(node_id) = published["route_node_id"].as_u64() else { continue };
        let node = graph.node_index(node_id as u32).expect("the routing node exists in the package");
        let level = levels.get(graph.node_level(node));

        // The upstream said `F1`, `F2` or `B1`; the routing node is on that storey.
        let storey = match upstream.floor.as_str() {
            "F1" => "1F",
            "F2" => "2F",
            "B1" => "B1F",
            other => panic!("unexpected floor code {other}"),
        };
        assert_eq!(level.short_name, storey, "{} was routed to another floor", upstream.id);
        assert_eq!(published["floor"], storey);
        assert_eq!(published["level_id"], level.level_id.as_str());

        // …and on the fare side its flag names.
        let zone = graph.node_zone(node);
        match upstream.rflag {
            Some(0) => assert_eq!(zone, UNPAID_ZONE, "{} is unpaid but routes into a paid zone", upstream.id),
            Some(1) => assert_ne!(zone, UNPAID_ZONE, "{} is paid but routes outside the gates", upstream.id),
            Some(2) => assert_eq!(graph.zones()[zone as usize].to_string(), "zone-b", "{}", upstream.id),
            _ => {}
        }
        routed += 1;
    }
    assert!(routed >= 20, "only {routed} records were checked");

    // The snap audit names each low-precision record, what it snapped to and how far it moved.
    let audit = h.admin("GET", "/stations/sakuramachi-central/alignment", None).await.json()["snap_audit"].clone();
    let lockers = find(&audit, "entity_id", "FAC-9001");
    // The elevator shaft stands at the same x/y on three floors; the B1F record took the B1F stop.
    assert_eq!(
        (&lockers["outcome"], &lockers["target_id"], &lockers["level_id"], &lockers["precision_m"]),
        (&Value::from("snapped"), &Value::from("node:310"), &Value::from("level-b1f"), &Value::from(1.0))
    );
    assert!(lockers["distance_m"].as_f64().unwrap() < 3.0);
    let deli = find(&audit, "entity_id", "SHP-9001");
    assert_eq!((&deli["outcome"], &deli["target_id"], &deli["rflag"]), (&Value::from("snapped"), &Value::from("node:170"), &Value::from(2)));
    let stationery = find(&audit, "entity_id", "SHP-9002");
    assert_eq!((&stationery["target_id"], &stationery["level_id"]), (&Value::from("unit:unit-annex-kiosk"), &Value::from("level-1f-annex")));
    // Nothing within reach on its own floor: reported, and not moved to another one.
    let counter = find(&audit, "entity_id", "FAC-9002");
    assert_eq!(
        (&counter["outcome"], &counter["target_id"], &counter["level_id"]),
        (&Value::from("no_target_in_reach"), &Value::Null, &Value::from("level-b1f"))
    );
    assert_eq!(find(&audit, "entity_id", "FAC-9003")["outcome"], "floor_unresolved");
    // Centimetre-precision records are placed by the transform alone and never appear here.
    assert!(audit.as_array().unwrap().iter().all(|row| row["precision_m"].as_f64().unwrap() >= 0.5 || row["outcome"] != "snapped"));
    assert_eq!(find(&directory["facilities"], "id", "FAC-9001")["placement"], "snapped");
    assert_eq!(find(&directory["facilities"], "id", "FAC-9001")["route_node_id"], 310);
}
