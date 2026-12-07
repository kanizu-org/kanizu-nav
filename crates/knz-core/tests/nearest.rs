//! "Nearest X": the gate-frontier flood, walking-time parity with route
//! previews, edge interpolation, un-penalised `prefer_indoor` times and the
//! ADR-05 rules of empty-result recovery.

mod common;

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use common::{demo, expect_route, node, open};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{NodeIdx, ZoneIdx, UNPAID_ZONE};
use knz_core::routing::spatial::LevelScope;
use knz_core::routing::walk::{PoiWalk, WalkTier};
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::search::category::PoiCategory;
use knz_core::search::{PaidFilter, SearchQuery};
use knz_core::session::NavSession;
use knz_core::testkit::{gated_node, gated_station, GraphAuthor, Rng, GATED_COLS, GATED_ROWS, LEVEL_1F, LEVEL_2F, NOW_MS};
use serde_json::json;

/// Fastest seconds from `origin` to every node, never leaving `zone` and
/// never crossing a gate: an independent model of the same-zone tier.
fn same_zone_seconds(pkg: &LoadedPackage, origin: NodeIdx, zone: ZoneIdx) -> Vec<f64> {
    let graph = pkg.graph();
    let mut best = vec![f64::INFINITY; graph.node_count()];
    let mut heap = BinaryHeap::new();
    best[origin as usize] = 0.0;
    heap.push(Reverse((0u64, origin)));
    while let Some(Reverse((key, at))) = heap.pop() {
        let here = best[at as usize];
        if key as f64 / 1e6 > here + 1e-6 {
            continue;
        }
        for edge in graph.edges().iter().filter(|e| !e.fare_gate && e.zone == zone && (e.from == at || e.to == at)) {
            let next = if edge.from == at { edge.to } else { edge.from };
            let candidate = here + f64::from(edge.time_s);
            if candidate < best[next as usize] {
                best[next as usize] = candidate;
                heap.push(Reverse(((candidate * 1e6) as u64, next)));
            }
        }
    }
    best
}

fn walks(session: &mut NavSession, origin: NodeIdx, req: RouteRequest) -> Vec<PoiWalk> {
    let at = session.node_origin(origin);
    session.poi_walks(at, &RouteRequest { from: origin, to: origin, ..req }).unwrap().to_vec()
}

#[test]
fn two_thousand_random_origins_never_cut_through_and_rank_same_zone_first() {
    let (mut origins, mut parity, mut via_gate_ranked, mut island_hops) = (0, 0, 0, 0);
    for seed in 1..=8u64 {
        let pkg = open(&gated_station(seed));
        let graph = pkg.graph();
        let legacy = graph.zone_index("paid").unwrap();
        let mut session = NavSession::new(pkg.clone());
        let mut rng = Rng::new(seed * 7919);
        for _ in 0..250 {
            origins += 1;
            let (col, row) = (rng.below(GATED_COLS as u64) as usize, rng.below(GATED_ROWS as u64 + 1) as usize);
            let origin = node(&pkg, gated_node(col, row) as u32);
            let zone = graph.node_zone(origin);
            let reference = same_zone_seconds(&pkg, origin, zone);
            let table = walks(&mut session, origin, RouteRequest::new(origin, origin, Profile::Fastest));

            for (poi, walk) in pkg.pois().all().iter().zip(&table) {
                let poi_zone = graph.node_zone(poi.node);
                let same = reference[poi.node as usize];
                match walk.tier {
                    WalkTier::SameZone => {
                        assert_eq!(poi_zone, zone, "seed {seed}: same-zone walk into another zone");
                        assert!((f64::from(walk.walk_s) - same).abs() < 1e-2, "seed {seed}: {} vs reference {same}", walk.walk_s);
                        assert!(walk.gate().is_none());
                    }
                    WalkTier::OneGate => {
                        assert_ne!(poi_zone, zone, "seed {seed}: one gate back into the origin zone");
                        assert!(walk.gate().is_some_and(|g| graph.edge(g).fare_gate));
                    }
                    WalkTier::IslandHop => {
                        assert_eq!((zone, poi_zone), (legacy, legacy), "seed {seed}: only legacy paid islands hop");
                        island_hops += 1;
                    }
                    WalkTier::Unreachable => assert!(!walk.walk_s.is_finite()),
                }
                // Reachable without a gate ⇒ reached without a gate.
                if same.is_finite() {
                    assert_eq!(walk.tier, WalkTier::SameZone, "seed {seed}: in-zone POI reached through a gate");
                }
                // unpaid → paid → unpaid never happens, gate or no gate.
                if zone == UNPAID_ZONE && poi_zone == UNPAID_ZONE {
                    assert!(matches!(walk.tier, WalkTier::SameZone | WalkTier::Unreachable), "seed {seed}: unpaid cut-through");
                }
            }

            // Same-zone restrooms always rank ahead of ones behind a gate.
            let query = SearchQuery { category: Some(PoiCategory::Restroom), walks: Some(&table), limit: 100, ..SearchQuery::new("") };
            let hits = session.search(&query);
            let tiers: Vec<WalkTier> = hits.iter().map(|h| h.walk.unwrap().tier).collect();
            let first_cross = tiers.iter().position(|t| *t != WalkTier::SameZone).unwrap_or(tiers.len());
            assert!(tiers[first_cross..].iter().all(|t| *t != WalkTier::SameZone), "seed {seed}: same-zone after a gate: {tiers:?}");
            via_gate_ranked += tiers.iter().filter(|t| matches!(t, WalkTier::OneGate | WalkTier::IslandHop)).count();

            // The row's minutes are the route preview's minutes (±1 s).
            if let Some(hit) = hits.first().filter(|h| h.walk.unwrap().tier == WalkTier::SameZone) {
                let poi = pkg.pois().get(hit.poi);
                let route = expect_route(session.route(&RouteRequest::new(origin, poi.node, Profile::Fastest), NOW_MS).unwrap());
                assert!(
                    (route.duration_s - f64::from(hit.walk.unwrap().walk_s)).abs() <= 1.0,
                    "seed {seed}: row {:?} vs preview {}",
                    hit.walk,
                    route.duration_s
                );
                // A same-zone route preview stays in the zone, through no gate.
                assert!(route.hops.iter().all(|h| !graph.edge(h.edge).fare_gate && graph.edge(h.edge).zone == zone), "seed {seed}: preview left the zone");
                parity += 1;
            }
        }
    }
    assert_eq!(origins, 2_000);
    assert!(parity > 500, "parity must be exercised ({parity})");
    assert!(via_gate_ranked > 500, "cross-gate candidates must be exercised ({via_gate_ranked})");
    assert!(island_hops > 0, "legacy islands must be exercised");
}

#[test]
fn route_plan_keeps_same_zone_trips_inside_and_joins_only_legacy_islands() {
    let pkg = open(&gated_station(3));
    let graph = pkg.graph();
    let mut session = NavSession::new(pkg.clone());
    let at = |col: usize, row: usize| node(&pkg, gated_node(col, row) as u32);

    // Unpaid to unpaid: the long corridor, never the zone-b shortcut.
    let route = expect_route(session.route(&RouteRequest::new(at(5, 0), at(10, 0), Profile::Shortest), NOW_MS).unwrap());
    assert!(route.hops.iter().all(|h| graph.edge(h.edge).zone == UNPAID_ZONE && !graph.edge(h.edge).fare_gate));

    // zone-a to zone-a: inside, through no gate.
    let route = expect_route(session.route(&RouteRequest::new(at(6, 0), at(9, 7), Profile::Fastest), NOW_MS).unwrap());
    let zone_a = graph.zone_index("zone-a").unwrap();
    assert!(route.hops.iter().all(|h| graph.edge(h.edge).zone == zone_a && !graph.edge(h.edge).fare_gate));

    // Two islands of the legacy paid zone: out through one gate, in through another.
    let route = expect_route(session.route(&RouteRequest::new(at(14, 1), at(14, 6), Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(route.hops.iter().filter(|h| graph.edge(h.edge).fare_gate).count(), 2);
}

/// Two nodes 20 m apart and a third 20 m on; the POI sits 75 % of the way along the first edge.
///
/// Only "Nearest X" walks interpolate along the edge: `route.plan` to the
/// POI still ends at its snapped `poi.node`.
fn interpolation_fixture() -> std::sync::Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    for (id, x) in [(1, 0.0), (2, 20.0), (3, 40.0)] {
        g.node(id, x, 0.0, LEVEL_1F, "walk");
    }
    let first = g.edge(1, 2, json!({ "width_m": 3.0 }));
    g.edge(2, 3, json!({ "width_m": 3.0 }));
    let mut poi = g.poi("poi-kiosk", json!({ "ja": "売店", "en": "Kiosk" }), "shop", LEVEL_1F, (15.0, 0.0), 1);
    poi["edge_id"] = json!(first);
    poi["offset_t"] = json!(0.75);
    let mut fixture = gated_station(1);
    fixture.graph = g.graph("1.1");
    fixture.pois = json!([poi]);
    open(&fixture)
}

#[test]
fn walks_end_where_the_poi_sits_along_its_edge() {
    let pkg = interpolation_fixture();
    let mut session = NavSession::new(pkg.clone());
    let shortest = |session: &mut NavSession, from: u32| walks(session, node(&pkg, from), RouteRequest::new(0, 0, Profile::Shortest))[0];
    // From its own node: 15 m along the edge, not 0.
    assert!((shortest(&mut session, 1).walk_m - 15.0).abs() < 0.05);
    // From the far side: 20 m + 5 m back along the edge, not 40 m to the snapped node.
    assert!((shortest(&mut session, 3).walk_m - 25.0).abs() < 0.05);
}

/// A POI halfway along edge `1 → 2` (shaped by `extra`), snapped to node
/// 2, which a plain 1 → 3 → 2 detour also reaches.
fn interior_fixture(to: (f64, f64, (&str, f64)), extra: serde_json::Value) -> std::sync::Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, to.0, to.1, to.2, "walk");
    g.node(3, 10.0, 10.0, LEVEL_1F, "walk");
    let poi_edge = g.edge(1, 2, extra);
    g.edge(1, 3, json!({ "width_m": 3.0 }));
    g.edge(3, 2, json!({ "width_m": 3.0 }));
    let mut poi = g.poi("poi-kiosk", json!({ "ja": "売店", "en": "Kiosk" }), "shop", to.2, (to.0 / 2.0, to.1 / 2.0), 2);
    poi["edge_id"] = json!(poi_edge);
    poi["offset_t"] = json!(0.5);
    let mut fixture = gated_station(1);
    fixture.graph = g.graph("1.1");
    fixture.pois = json!([poi]);
    open(&fixture)
}

#[test]
fn interior_edge_pois_obey_what_the_edge_allows() {
    let flat = (20.0, 0.0, LEVEL_1F);
    let detour_m = 2.0 * 200f32.sqrt();

    // Stairs under StepFree: the snapped node is reachable by the detour,
    // but the POI sits on the stairs and step-free never gets there.
    let pkg = interior_fixture(flat, json!({ "connector": "stairs", "step_free": false }));
    let mut session = NavSession::new(pkg.clone());
    let origin = node(&pkg, 1);
    assert!(!walks(&mut session, origin, RouteRequest::new(0, 0, Profile::StepFree))[0].reachable());
    assert!(walks(&mut session, origin, RouteRequest::new(0, 0, Profile::Shortest))[0].reachable());

    // One-way 1 → 2: from node 2 the walk goes round to node 1 and enters
    // the edge the allowed way, never backwards from node 2.
    let pkg = interior_fixture(flat, json!({ "one_way": true }));
    let mut session = NavSession::new(pkg.clone());
    let shortest = RouteRequest::new(0, 0, Profile::Shortest);
    assert!((walks(&mut session, node(&pkg, 1), shortest)[0].walk_m - 10.0).abs() < 0.05);
    let wrong_way = walks(&mut session, node(&pkg, 2), shortest)[0];
    assert!((wrong_way.walk_m - (detour_m + 10.0)).abs() < 0.05, "{}", wrong_way.walk_m);

    // Out of service: the edge is closed, so is the POI, whatever reaches its node.
    let pkg = interior_fixture(flat, json!({ "connector": "escalator", "asset_id": "esc-x" }));
    let mut session = NavSession::new(pkg.clone());
    let origin = node(&pkg, 1);
    let req = RouteRequest::new(origin, origin, Profile::Fastest);
    assert!(walks(&mut session, origin, req)[0].reachable());
    session.block_asset("esc-x").unwrap();
    assert!(!walks(&mut session, origin, req)[0].reachable(), "never falls back to the snapped node");
    assert!(session.poi_walks_ignoring_outages(&req).unwrap()[0].reachable());

    // Elevator: half the ride and the whole boarding wait.
    let pkg = interior_fixture((0.0, 0.0, LEVEL_2F), json!({ "connector": "elevator", "asset_id": "ev-x" }));
    let mut session = NavSession::new(pkg.clone());
    let edge = pkg.graph().edge(pkg.pois().get(0).edge.unwrap());
    let walk = walks(&mut session, node(&pkg, 1), RouteRequest::new(0, 0, Profile::Fastest))[0];
    let expected = (edge.time_s - edge.boarding_s) * 0.5 + edge.boarding_s;
    assert!(edge.boarding_s > 0.0);
    assert!((walk.walk_s - expected).abs() < 0.05, "{} vs {expected}", walk.walk_s);
}

#[test]
fn prefer_indoor_never_inflates_displayed_time_or_distance() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let origin = node(&pkg, 100);
    let bus = pkg.pois().index_of("poi-bus").unwrap() as usize;
    let to = pkg.pois().get(bus as u32).node;
    for prefer_indoor in [false, true] {
        let req = RouteRequest { prefer_indoor, ..RouteRequest::new(origin, origin, Profile::Fastest) };
        let walk = walks(&mut session, origin, req)[bus];
        let route = expect_route(session.route(&RouteRequest { to, ..req }, NOW_MS).unwrap());
        assert!((f64::from(walk.walk_s) - route.duration_s).abs() < 1e-2, "{prefer_indoor}: {} vs {}", walk.walk_s, route.duration_s);
        assert!((f64::from(walk.walk_m) - route.distance_m).abs() < 1e-2);
        assert_eq!(f64::from(walk.outdoor_m), route.outdoor_m.round());
    }
    // A POI only reachable outdoors costs the same real seconds with or without the preference.
    let outdoor_only = pkg.pois().index_of("poi-books").unwrap() as usize;
    let plain = walks(&mut session, node(&pkg, 108), RouteRequest::new(0, 0, Profile::Shortest))[outdoor_only];
    let indoor = walks(&mut session, node(&pkg, 108), RouteRequest { prefer_indoor: true, ..RouteRequest::new(0, 0, Profile::Shortest) })[outdoor_only];
    assert!(indoor.walk_m >= plain.walk_m - 1e-3, "true metres, never the ×5 objective");
    assert!(indoor.walk_m < plain.walk_m * 5.0);
}

/// A step-free ground floor and an upper floor reached only by stairs, a restroom on each.
fn stairs_fixture() -> std::sync::Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "width_m": 3.0 }));
    g.edge(2, 3, json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-a" }));
    let restroom = |id: &str, level, at, node| g.poi(id, json!({ "ja": "トイレ", "en": "Restroom" }), "restroom", level, at, node);
    let pois = json!([restroom("poi-wc-1f", LEVEL_1F, (0.0, 1.0), 1), restroom("poi-wc-2f", LEVEL_2F, (20.0, 1.0), 3)]);
    let mut fixture = gated_station(1);
    fixture.graph = g.graph("1.1");
    fixture.pois = pois;
    open(&fixture)
}

#[test]
fn empty_recovery_never_relaxes_step_free_or_accessible() {
    let pkg = demo();
    let (index, pois, levels) = (pkg.search_index(), pkg.pois(), pkg.levels());
    let run = |q: &SearchQuery| index.search(pois, levels, q);

    // No accessible restroom behind the gates; outside, exactly one — not all three.
    let paid = SearchQuery { category: Some(PoiCategory::Restroom), accessible_only: true, paid: PaidFilter::Paid, ..SearchQuery::new("") };
    if pois.has_zones() {
        assert!(run(&paid).is_empty());
        let recovery = index.recover(pois, levels, &paid);
        let accessible_outside = pois.all().iter().filter(|p| p.category == PoiCategory::Restroom && p.accessible && p.zone == UNPAID_ZONE).count();
        assert_eq!(recovery.other_zone.map(|(filter, count, _)| (filter, count)), Some((PaidFilter::Free, accessible_outside)));
        assert!(accessible_outside < pois.all().iter().filter(|p| p.category == PoiCategory::Restroom).count());
    }

    // And the chips it suggests for a dead-end text are ones step-free travellers can use.
    let text = SearchQuery { step_free_only: true, accessible_only: true, ..SearchQuery::new("zzzzqqq") };
    for chip in index.recover(pois, levels, &text).suggested_chips {
        let probe = SearchQuery { chip: Some(chip), step_free_only: true, accessible_only: true, ..SearchQuery::new("") };
        assert!(!run(&probe).is_empty(), "{chip:?} has nothing step-free and accessible");
    }

    // A floor and category only stairs reach: step-free finds nothing there, and the
    // other floors offered are counted with step-free kept.
    let stairs_only = stairs_fixture();
    let (index, pois, levels) = (stairs_only.search_index(), stairs_only.pois(), stairs_only.levels());
    let run = |q: &SearchQuery| index.search(pois, levels, q);
    let visible = || pois.all().iter().filter(|p| !p.hidden);
    let stepped = visible()
        .find(|p| !p.step_free_reachable && !visible().any(|q| q.step_free_reachable && q.level == p.level && q.category == p.category))
        .expect("the fixture must have a place only stairs reach");
    let dead_end = SearchQuery {
        level: Some(stepped.level),
        level_scope: LevelScope::Exact,
        category: Some(stepped.category),
        step_free_only: true,
        ..SearchQuery::new("")
    };
    assert!(run(&dead_end).is_empty());
    assert!(!run(&SearchQuery { step_free_only: false, ..dead_end.clone() }).is_empty(), "without step-free the floor has it");
    let recovery = index.recover(pois, levels, &dead_end);
    let step_free_elsewhere = visible().filter(|p| p.step_free_reachable && p.category == stepped.category).count();
    assert_eq!(step_free_elsewhere, 1, "the ground-floor restroom");
    assert_eq!(recovery.other_floors.map(|(count, ..)| count), (step_free_elsewhere > 0).then_some(step_free_elsewhere));
    if let Some((_, level, _)) = recovery.other_floors {
        assert_ne!(level, stepped.level);
    }
}

#[test]
fn step_free_nearest_reports_outage_blocks_never_stepped_places() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    // B1 first aid is reached step-free only by elevator A.
    let origin = node(&pkg, 100);
    let aid = pkg.pois().index_of("poi-firstaid").unwrap() as usize;
    let req = RouteRequest::new(origin, origin, Profile::StepFree);
    assert!(walks(&mut session, origin, req)[aid].reachable());
    session.block_asset("ev-a").unwrap();
    assert!(!walks(&mut session, origin, req)[aid].reachable(), "an outage must not leave a stepped way");
    assert!(session.poi_walks_ignoring_outages(&req).unwrap()[aid].reachable(), "…and it is the outage that blocks it");
    match session.route(&RouteRequest::new(origin, pkg.pois().get(aid as u32).node, Profile::StepFree), NOW_MS).unwrap() {
        RouteOutcome::StepFreeBlockedByOutage(_) => {}
        other => panic!("expected StepFreeBlockedByOutage, got {other:?}"),
    }
}

/// Two lifts serving one landing: a POI bound to its own lift's edge is out
/// of service only when that lift is, never because its neighbour is.
#[test]
fn a_lift_poi_follows_its_own_edge_not_its_neighbour_on_the_landing() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_2F, "walk");
    g.node(3, 3.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "connector": "elevator", "asset_id": "ev-a", "width_m": 1.5 }));
    let own = g.edge(1, 3, json!({ "connector": "elevator", "asset_id": "ev-b", "width_m": 1.5 }));
    g.edge(2, 3, json!({ "width_m": 3.0 }));
    let mut poi = g.poi("poi-ev-b", json!({ "ja": "エレベーターB", "en": "Elevator B" }), "elevator", LEVEL_1F, (0.0, 0.0), 1);
    poi["edge_id"] = json!(own);
    poi["offset_t"] = json!(0.0);
    let mut fixture = gated_station(1);
    fixture.manifest["floors"] = json!([
        { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "z_m": LEVEL_1F.1, "glb_path": "3d/floors/1f.glb" },
        { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "z_m": LEVEL_2F.1, "glb_path": "3d/floors/1f.glb" },
    ]);
    fixture.graph = g.graph("1.1");
    fixture.pois = json!([poi]);
    let pkg = open(&fixture);
    let mut session = NavSession::new(pkg.clone());
    let lift = pkg.pois().get(0);
    assert!(!knz_core::routing::walk::out_of_service(&pkg, session.mask(), lift));
    session.block_asset("ev-a").unwrap();
    assert!(!knz_core::routing::walk::out_of_service(&pkg, session.mask(), lift), "the neighbouring lift is not this one");
    session.block_asset("ev-b").unwrap();
    assert!(knz_core::routing::walk::out_of_service(&pkg, session.mask(), lift));
}

/// A lift POI with no edge but its own `asset_id` follows that asset, not
/// whichever lift shares its landing.
#[test]
fn a_lift_poi_without_an_edge_follows_its_own_asset_id() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_2F, "walk");
    g.node(3, 3.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "connector": "elevator", "asset_id": "ev-a", "width_m": 1.5 }));
    g.edge(1, 3, json!({ "connector": "elevator", "asset_id": "ev-b", "width_m": 1.5 }));
    g.edge(2, 3, json!({ "width_m": 3.0 }));
    let mut poi = g.poi("poi-ev-b", json!({ "ja": "エレベーターB", "en": "Elevator B" }), "elevator", LEVEL_1F, (0.0, 0.0), 1);
    poi["asset_id"] = json!("ev-b");
    let mut fixture = gated_station(1);
    fixture.manifest["floors"] = json!([
        { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "z_m": LEVEL_1F.1, "glb_path": "3d/floors/1f.glb" },
        { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "z_m": LEVEL_2F.1, "glb_path": "3d/floors/1f.glb" },
    ]);
    fixture.graph = g.graph("1.1");
    fixture.pois = json!([poi]);
    let pkg = open(&fixture);
    let mut session = NavSession::new(pkg.clone());
    let lift = pkg.pois().get(0);
    assert!(lift.edge.is_none() && lift.asset_id.as_deref() == Some("ev-b"));
    session.block_asset("ev-a").unwrap();
    assert!(!knz_core::routing::walk::out_of_service(&pkg, session.mask(), lift), "the neighbouring lift is not this one");
    session.block_asset("ev-b").unwrap();
    assert!(knz_core::routing::walk::out_of_service(&pkg, session.mask(), lift));
}

/// One connected legacy `"paid"` zone, P1 – P2 – P3, with gates out of P1
/// and back into P3. An outage between P2 and P3 does not make P3 an island:
/// "Nearest X" never sends the traveller out through one gate and back in
/// through another to get around it, exactly as `route.plan` refuses to.
#[test]
fn legacy_island_hops_only_join_genuinely_disconnected_islands() {
    let mut g = GraphAuthor::new();
    for (id, x, y) in [(1, 0.0, 0.0), (2, 10.0, 0.0), (3, 20.0, 0.0), (11, 0.0, 10.0), (12, 20.0, 10.0)] {
        g.node(id, x, y, LEVEL_1F, "walk");
    }
    g.edge(1, 2, json!({ "paid_zone": true, "width_m": 3.0 }));
    g.edge(2, 3, json!({ "paid_zone": true, "width_m": 3.0, "connector": "escalator", "asset_id": "esc-x" }));
    g.edge(1, 11, json!({ "fare_gate": true, "width_m": 0.9, "asset_id": "gate-1" }));
    g.edge(3, 12, json!({ "fare_gate": true, "width_m": 0.9, "asset_id": "gate-2" }));
    g.edge(11, 12, json!({ "width_m": 3.0 }));
    let poi = g.poi("poi-wc", json!({ "ja": "トイレ", "en": "Restroom" }), "restroom", LEVEL_1F, (20.0, 0.0), 3);
    let mut fixture = gated_station(1);
    fixture.graph = g.graph("1.1");
    fixture.pois = json!([poi]);
    let pkg = open(&fixture);
    let mut session = NavSession::new(pkg.clone());
    let origin = node(&pkg, 1);
    let req = RouteRequest::new(origin, origin, Profile::Fastest);
    assert_eq!(walks(&mut session, origin, req)[0].tier, WalkTier::SameZone);

    session.block_asset("esc-x").unwrap();
    let walk = walks(&mut session, origin, req)[0];
    assert_eq!(walk.tier, WalkTier::Unreachable, "no paid → unpaid → paid detour inside one connected zone: {walk:?}");
    assert!(
        !matches!(session.route(&RouteRequest::new(origin, node(&pkg, 3), Profile::Fastest), NOW_MS).unwrap(), RouteOutcome::Route(_)),
        "route.plan agrees"
    );
}
