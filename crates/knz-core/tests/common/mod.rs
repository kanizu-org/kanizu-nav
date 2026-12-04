//! Shared helpers for the integration suites. Every fixture is synthetic.
#![allow(dead_code)]

use std::sync::Arc;

use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::graph::{EdgeIdx, NodeIdx};
use knz_core::routing::{Profile, Route, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::{demo_station, rfc3339, DemoOptions, Fixture, NOW_MS};

pub fn open(fixture: &Fixture) -> Arc<LoadedPackage> {
    Arc::new(LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).expect("fixture opens"))
}

pub fn demo() -> Arc<LoadedPackage> {
    open(&demo_station(&DemoOptions::v1_1()))
}

pub fn demo_v1_0() -> Arc<LoadedPackage> {
    open(&demo_station(&DemoOptions::v1_0()))
}

pub fn node(pkg: &LoadedPackage, id: u32) -> NodeIdx {
    pkg.graph().node_index(id).unwrap_or_else(|| panic!("node {id} exists"))
}

/// The edge joining two authored node ids, in either direction.
pub fn edge_between(pkg: &LoadedPackage, a: u32, b: u32) -> EdgeIdx {
    let (a, b) = (node(pkg, a), node(pkg, b));
    pkg.graph().edges().iter().position(|e| (e.from, e.to) == (a, b) || (e.from, e.to) == (b, a)).expect("edge exists") as EdgeIdx
}

pub fn request(pkg: &LoadedPackage, from: u32, to: u32, profile: Profile) -> RouteRequest {
    RouteRequest::new(node(pkg, from), node(pkg, to), profile)
}

pub fn expect_route(outcome: RouteOutcome) -> Route {
    match outcome {
        RouteOutcome::Route(route) => route,
        other => panic!("expected a route, got {other:?}"),
    }
}

/// Authored node ids along a route, origin first.
pub fn node_ids(pkg: &LoadedPackage, route: &Route) -> Vec<u32> {
    let graph = pkg.graph();
    let mut ids = vec![graph.node_id(route.origin)];
    ids.extend(route.hops.iter().map(|hop| graph.node_id(hop.to)));
    ids
}

/// Canonical asset ids of the connectors and gates a route uses, in order.
pub fn assets_used(pkg: &LoadedPackage, route: &Route) -> Vec<String> {
    let graph = pkg.graph();
    let mut used: Vec<String> = Vec::new();
    for hop in &route.hops {
        let edge = graph.edge(hop.edge);
        if edge.connector.is_some() || edge.fare_gate {
            let key = graph.asset(edge.asset).key.to_string();
            if used.last() != Some(&key) {
                used.push(key);
            }
        }
    }
    used
}

/// An `overlay.json` generated `age_ms` before [`NOW_MS`], valid for `ttl_ms` after generation.
pub fn overlay_json(age_ms: i64, ttl_ms: i64, outages: &[&str]) -> Vec<u8> {
    let generated = NOW_MS - age_ms;
    let outages: Vec<serde_json::Value> = outages.iter().map(|id| serde_json::json!({ "asset_id": id, "status": "out_of_service" })).collect();
    serde_json::to_vec(&serde_json::json!({
        "station_id": "demo-central",
        "generated_at": rfc3339(generated),
        "valid_until": rfc3339(generated + ttl_ms),
        "outages": outages,
    }))
    .expect("overlay json")
}

/// A session whose overlay is fresh and reports no outages.
pub fn fresh_session(pkg: &Arc<LoadedPackage>) -> NavSession {
    let mut session = NavSession::new(pkg.clone());
    session.apply_overlay_json(&overlay_json(60_000, 900_000, &[])).expect("overlay applies");
    session
}
