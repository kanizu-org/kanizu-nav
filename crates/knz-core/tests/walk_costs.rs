//! `NavSession::walk_costs` against `NavSession::route`, pair by pair, on
//! every synthetic fixture, profile and fare policy. All inputs are synthetic.

mod common;

use std::sync::Arc;

use common::{demo, demo_v1_0, node, open, overlay_json};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{ConnectorKind, NodeIdx};
use knz_core::routing::{CostQuery, CostTable, FarePolicy, Profile, RouteError, RouteRequest, RouteSummary};
use knz_core::session::NavSession;
use knz_core::testkit::{fake_glb, gated_station, random_station, rfc3339, Fixture, GraphAuthor, Rng, ANCHOR, NOW_MS};
use serde_json::{json, Value};

const PROFILES: [Profile; 4] = [Profile::Shortest, Profile::Fastest, Profile::StepFree, Profile::Assisted];
const POLICIES: [FarePolicy; 2] = [FarePolicy::AvoidUnrelatedZones, FarePolicy::Ignore];

/// Each row of `table` equals `route()` for `(from, to)` of that row.
fn assert_rows_equal_route(session: &mut NavSession, table: &CostTable, pairs: &[(NodeIdx, NodeIdx)], base: &RouteRequest, label: &str) {
    assert_eq!(table.fence, session.fence(), "{label}");
    assert_eq!(table.rows.len(), pairs.len(), "{label}");
    for (row, &(from, to)) in table.rows.iter().zip(pairs) {
        let outcome = session.route(&RouteRequest { from, to, ..*base }, NOW_MS).unwrap();
        assert_eq!(table.stale_overlay, outcome.stale_overlay_warning(), "{label}");
        match (row.cost, outcome.route()) {
            (None, None) => {}
            (Some(cost), Some(route)) => assert!(
                cost.duration_s == route.duration_s && cost.distance_m == route.distance_m,
                "{label} {from}->{to}: walk_costs {cost:?}, route {}s {}m",
                route.duration_s,
                route.distance_m
            ),
            (cost, _) => panic!("{label} {from}->{to}: walk_costs {cost:?}, route {outcome:?}"),
        }
    }
}

/// `ToEach` from sampled origins to every node of each zone, and `FromEach`
/// from every node to sampled goals, under every profile and fare policy.
fn check_parity(pkg: &LoadedPackage, session: &mut NavSession, rng: &mut Rng, label: &str) {
    let graph = pkg.graph();
    let n = graph.node_count() as u64;
    let all: Vec<NodeIdx> = (0..graph.node_count() as NodeIdx).collect();
    for profile in PROFILES {
        for fare_policy in POLICIES {
            let base = RouteRequest { fare_policy, ..RouteRequest::new(0, 0, profile) };
            let label = format!("{label} {profile:?} {fare_policy:?}");
            for _ in 0..4 {
                let from = rng.below(n) as NodeIdx;
                for zone in 0..graph.zones().len() {
                    let targets: Vec<NodeIdx> = all.iter().copied().filter(|&t| graph.node_zone(t) as usize == zone).collect();
                    if targets.is_empty() {
                        continue;
                    }
                    let table = session.walk_costs(CostQuery::ToEach { from, targets: &targets }, &base, NOW_MS).unwrap();
                    let pairs: Vec<_> = targets.iter().map(|&t| (from, t)).collect();
                    assert_rows_equal_route(session, &table, &pairs, &base, &format!("{label} to_each"));
                }
            }
            for _ in 0..2 {
                let to = rng.below(n) as NodeIdx;
                let table = session.walk_costs(CostQuery::FromEach { origins: &all, to }, &base, NOW_MS).unwrap();
                let pairs: Vec<_> = all.iter().map(|&o| (o, to)).collect();
                assert_rows_equal_route(session, &table, &pairs, &base, &format!("{label} from_each"));
            }
        }
    }
}

/// Parity with nothing out of service, then with a random third of the
/// connectors and gates blocked.
fn check_fixture(pkg: Arc<LoadedPackage>, seed: u64, label: &str) {
    let mut rng = Rng::new(seed);
    let mut session = NavSession::new(pkg.clone());
    check_parity(&pkg, &mut session, &mut rng, label);
    let keys: Vec<String> = pkg.graph().assets().iter().filter(|a| !a.anonymous).map(|a| a.key.to_string()).collect();
    for key in &keys {
        if rng.chance(0.35) {
            session.block_asset(key).unwrap();
        }
    }
    check_parity(&pkg, &mut session, &mut rng, &format!("{label} blocked"));
}

#[test]
fn walk_costs_equal_route() {
    check_fixture(demo(), 1, "demo v1.1");
    check_fixture(demo_v1_0(), 2, "demo v1.0");
    for seed in 1..=3 {
        check_fixture(open(&gated_station(seed)), 10 + seed, &format!("gated {seed}"));
    }
    for seed in 1..=3 {
        check_fixture(open(&random_station(200 + seed, 3, 5, 4)), 20 + seed, &format!("random {seed}"));
    }
}

#[test]
fn walk_costs_equal_route_through_one_way_lifts_and_gates() {
    // Both ways through the gate, the lifts and the one-way escalator, with
    // each lift out in turn: the cases a reversed flood gets wrong.
    let pkg = demo();
    let ids = [100, 108, 151, 202, 204, 241, 301, 310, 109];
    let nodes: Vec<NodeIdx> = ids.iter().map(|&id| node(&pkg, id)).collect();
    for outages in [&[][..], &["ev-a"], &["ev-b"], &["ev-a", "ev-b"], &["gate-central"]] {
        let mut session = NavSession::new(pkg.clone());
        session.apply_overlay_json(&overlay_json(0, 600_000, outages)).unwrap();
        for profile in PROFILES {
            for fare_policy in POLICIES {
                let base = RouteRequest { fare_policy, ..RouteRequest::new(0, 0, profile) };
                let label = format!("{outages:?} {profile:?} {fare_policy:?}");
                for &end in &nodes {
                    let table = session.walk_costs(CostQuery::FromEach { origins: &nodes, to: end }, &base, NOW_MS).unwrap();
                    let pairs: Vec<_> = nodes.iter().map(|&o| (o, end)).collect();
                    assert_rows_equal_route(&mut session, &table, &pairs, &base, &label);
                    let zone = pkg.graph().node_zone(end);
                    let targets: Vec<NodeIdx> = nodes.iter().copied().filter(|&t| pkg.graph().node_zone(t) == zone).collect();
                    let table = session.walk_costs(CostQuery::ToEach { from: end, targets: &targets }, &base, NOW_MS).unwrap();
                    let pairs: Vec<_> = targets.iter().map(|&t| (end, t)).collect();
                    assert_rows_equal_route(&mut session, &table, &pairs, &base, &label);
                }
            }
        }
    }
}

#[test]
fn walk_costs_refuse_mixed_zones() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let (entrance, platform, paid_b, upstairs) = (node(&pkg, 100), node(&pkg, 241), node(&pkg, 170), node(&pkg, 202));
    let base = RouteRequest::new(0, 0, Profile::Fastest);
    for fare_policy in POLICIES {
        let base = RouteRequest { fare_policy, ..base };
        for targets in [[upstairs, platform], [platform, paid_b]] {
            let err = session.walk_costs(CostQuery::ToEach { from: entrance, targets: &targets }, &base, NOW_MS).unwrap_err();
            assert_eq!(err, RouteError::MixedFareZones { first: targets[0], other: targets[1] });
        }
    }
    // Unknown nodes are refused before anything is priced.
    let bogus = pkg.graph().node_count() as NodeIdx + 7;
    assert_eq!(session.walk_costs(CostQuery::ToEach { from: entrance, targets: &[platform, bogus] }, &base, NOW_MS), Err(RouteError::UnknownNode(bogus)));
    assert_eq!(session.walk_costs(CostQuery::FromEach { origins: &[entrance], to: bogus }, &base, NOW_MS), Err(RouteError::UnknownNode(bogus)));
    // Empty queries are empty tables.
    let empty = session.walk_costs(CostQuery::ToEach { from: entrance, targets: &[] }, &base, NOW_MS).unwrap();
    assert!(empty.rows.is_empty());
    assert_eq!(empty.fence, session.fence());
}

#[test]
fn walk_costs_follow_overlay() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let upstairs: Vec<NodeIdx> = [201, 202, 204].map(|id| node(&pkg, id)).to_vec();
    let entrance = node(&pkg, 100);
    let step_free = RouteRequest::new(0, 0, Profile::StepFree);
    let query = CostQuery::ToEach { from: entrance, targets: &upstairs };

    session.apply_overlay_json(&overlay_json(0, 600_000, &[])).unwrap();
    let open = session.walk_costs(query, &step_free, NOW_MS).unwrap();
    assert!(!open.stale_overlay);
    assert!(open.rows.iter().all(|r| r.cost.is_some()));

    session.apply_overlay_json(&overlay_json(-1_000, 600_000, &["ev-a"])).unwrap();
    let one_out = session.walk_costs(query, &step_free, NOW_MS).unwrap();
    assert!(one_out.fence > open.fence);
    assert_eq!(one_out.fence, session.fence());
    // 201 and 202 now go round by ev-b; 204 already used it.
    let seconds = |t: &CostTable| t.rows.iter().map(|r| r.cost.unwrap().duration_s).collect::<Vec<_>>();
    assert_eq!(seconds(&open), [123.0, 107.0, 107.0]);
    assert_eq!(seconds(&one_out), [155.0, 139.0, 107.0]);

    session.block_asset("ev-b").unwrap();
    let both_out = session.walk_costs(query, &step_free, NOW_MS).unwrap();
    assert!(both_out.fence > one_out.fence);
    assert!(both_out.rows.iter().all(|r| r.cost.is_none()), "no step-free way up is left");

    // The same overlay read after it expired.
    let late = session.walk_costs(query, &step_free, NOW_MS + 3_600_000).unwrap();
    assert!(late.stale_overlay);
    assert_eq!(late.fence, both_out.fence);
    assert_eq!(late.rows, both_out.rows);
}

#[test]
fn walk_costs_leave_route_and_costs_from_unchanged() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let req = RouteRequest::new(node(&pkg, 100), node(&pkg, 241), Profile::StepFree);
    let before = session.route(&req, NOW_MS).unwrap();
    let costs = session.costs_from(&req).unwrap();
    let all: Vec<NodeIdx> = (0..pkg.graph().node_count() as NodeIdx).collect();
    session.walk_costs(CostQuery::FromEach { origins: &all, to: req.to }, &req, NOW_MS).unwrap();
    let zone = pkg.graph().node_zone(req.to);
    let targets: Vec<NodeIdx> = all.iter().copied().filter(|&t| pkg.graph().node_zone(t) == zone).collect();
    session.walk_costs(CostQuery::ToEach { from: req.from, targets: &targets }, &req, NOW_MS).unwrap();
    let after = session.route(&req, NOW_MS).unwrap();
    assert_eq!(serde_json::to_value(&before).unwrap(), serde_json::to_value(&after).unwrap());
    assert_eq!(costs, session.costs_from(&req).unwrap());
    assert_eq!(session.fence(), before.fence());
}

// ------------------------------------------------- tie and precision regressions

/// A one-building package over `graph`, with one floor per `(level_id, z_m)`.
fn package(graph: &GraphAuthor, floors: &[(&str, f64)]) -> Arc<LoadedPackage> {
    package_in(graph, floors, "station-local-tp")
}

/// [`package`] in the given coordinate `frame`.
fn package_in(graph: &GraphAuthor, floors: &[(&str, f64)], frame: &str) -> Arc<LoadedPackage> {
    let floor_list: Vec<Value> = floors
        .iter()
        .enumerate()
        .map(|(i, (id, z))| json!({ "level_id": id, "ordinal": i, "short_name": format!("{}F", i + 1), "z_m": z, "glb_path": format!("3d/floors/{i}.glb") }))
        .collect();
    open(&Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "tie-station",
            "name": { "ja": "同点駅", "en": "Tie Station" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": frame,
            "floors": floor_list,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": [],
        }),
        graph: graph.graph("1.1"),
        pois: json!([]),
        blobs: (0..floors.len()).map(|i| (format!("3d/floors/{i}.glb"), fake_glb(256, i as u8))).collect(),
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    })
}

/// `route()`, `ToEach` and `FromEach` for `from -> to`; all three must agree exactly.
fn priced_three_ways(pkg: &Arc<LoadedPackage>, from: u32, to: u32, profile: Profile) -> RouteSummary {
    let mut session = NavSession::new(pkg.clone());
    let (from, to) = (node(pkg, from), node(pkg, to));
    let req = RouteRequest::new(from, to, profile);
    let route = session.route(&req, NOW_MS).unwrap();
    let route = route.route().expect("a route");
    let routed = RouteSummary { distance_m: route.distance_m, duration_s: route.duration_s };
    let to_each = session.walk_costs(CostQuery::ToEach { from, targets: &[to] }, &req, NOW_MS).unwrap().rows[0].cost;
    let from_each = session.walk_costs(CostQuery::FromEach { origins: &[from], to }, &req, NOW_MS).unwrap().rows[0].cost;
    assert_eq!(to_each, Some(routed), "{profile:?} ToEach");
    assert_eq!(from_each, Some(routed), "{profile:?} FromEach");
    routed
}

/// Insertion orders and offsets that change which of two tied parents a
/// search meets first: `(tied parent inserted first, its sideways offset,
/// the other's offset, edges reversed)`.
const EXPLORATION_ORDERS: [(bool, f64, f64, bool); 8] = [
    (true, 1.0, 1.0, false),
    (false, 1.0, 1.0, false),
    (true, 1.0, 1.0, true),
    (false, 1.0, 1.0, true),
    (true, 3.0, 0.5, false),
    (false, 3.0, 0.5, false),
    (true, 0.5, 3.0, true),
    (false, 0.5, 3.0, true),
];

/// `ToEach` toward `to` alone and toward `to` with `decoy` (a wider target box), plus
/// `route()` and `FromEach`: all four must agree exactly.
fn priced_every_way(pkg: &Arc<LoadedPackage>, from: u32, to: u32, decoy: u32, profile: Profile) -> RouteSummary {
    let routed = priced_three_ways(pkg, from, to, profile);
    let mut session = NavSession::new(pkg.clone());
    let (from, to, decoy) = (node(pkg, from), node(pkg, to), node(pkg, decoy));
    if pkg.graph().node_zone(decoy) == pkg.graph().node_zone(to) {
        let req = RouteRequest::new(from, to, profile);
        let wide = session.walk_costs(CostQuery::ToEach { from, targets: &[decoy, to] }, &req, NOW_MS).unwrap();
        assert_eq!(wide.rows[1].cost, Some(routed), "{profile:?} ToEach with a decoy");
    }
    routed
}

#[test]
fn equal_time_paths_report_the_shorter_one_in_every_search() {
    // A to B: walk 2 × 3.125 m, or moving walkway 2 × 4.75 m. Both take
    // exactly 5 s at effort 1.0, so the objective and the seconds tie and
    // only the metres differ.
    for (walk_first, walk_y, walkway_y, reversed) in EXPLORATION_ORDERS {
        let mut g = GraphAuthor::new();
        let level = ("level-1f", 0.0);
        g.node(1, 0.0, 0.0, level, "walk");
        let middles = [(2, walk_y), (3, -walkway_y)];
        for (id, y) in if walk_first { middles } else { [middles[1], middles[0]] } {
            g.node(id, 3.125, y, level, "walk");
        }
        g.node(4, 6.25, 0.0, level, "walk");
        g.node(5, 6.25, -8.0, level, "walk");
        let mut edges = vec![
            (1, 2, json!({ "cost_m": 3.125 })),
            (2, 4, json!({ "cost_m": 3.125 })),
            (1, 3, json!({ "cost_m": 4.75, "connector": "moving_walkway" })),
            (3, 4, json!({ "cost_m": 4.75, "connector": "moving_walkway" })),
            (3, 5, json!({})),
        ];
        if reversed {
            edges.reverse();
        }
        for (a, b, extra) in edges {
            g.edge(a, b, extra);
        }
        let pkg = package(&g, &[level]);
        for profile in [Profile::StepFree, Profile::Fastest, Profile::Assisted] {
            for (from, to) in [(1, 4), (4, 1)] {
                let cost = priced_every_way(&pkg, from, to, 5, profile);
                assert_eq!(cost, RouteSummary { distance_m: 6.25, duration_s: 5.0 }, "{profile:?} {from}->{to} {walk_first} {walk_y} {walkway_y} {reversed}");
            }
        }
    }
}

#[test]
fn shortest_charges_one_boarding_for_a_continuous_lift_ride() {
    // 1F to 3F by 10 m of lift either way: one car stopping at 2F (one
    // boarding, 30 + 5 + 6 + 5 = 46 s), or two cars that share the 2F stop
    // (two boardings, 70 s). Shortest ties on metres and must report the ride
    // it would actually time, whatever order it explores in.
    let floors = [("level-1f", 0.0), ("level-2f", 5.0), ("level-3f", 10.0)];
    for (through_first, through_x, change_x, reversed) in EXPLORATION_ORDERS {
        let mut g = GraphAuthor::new();
        g.node(1, 0.0, 0.0, floors[0], "elevator");
        let middles = [(2, through_x - 1.0), (3, change_x - 1.0)];
        for (id, x) in if through_first { middles } else { [middles[1], middles[0]] } {
            g.node(id, x, 0.0, floors[1], "elevator");
        }
        g.node(4, 0.0, 0.0, floors[2], "elevator");
        g.node(5, 0.0, 8.0, floors[2], "walk");
        let lift = |asset: &str| json!({ "connector": "elevator", "asset_id": asset, "cost_m": 5.0, "width_m": 1.0 });
        let mut edges = vec![(1, 2, lift("ev-1")), (2, 4, lift("ev-1")), (1, 3, lift("ev-2")), (3, 4, lift("ev-3")), (4, 5, json!({}))];
        if reversed {
            edges.reverse();
        }
        for (a, b, extra) in edges {
            g.edge(a, b, extra);
        }
        let pkg = package(&g, &floors);
        for profile in PROFILES {
            for (from, to, decoy) in [(1, 4, 5), (4, 1, 1)] {
                let cost = priced_every_way(&pkg, from, to, decoy, profile);
                assert_eq!(
                    cost,
                    RouteSummary { distance_m: 10.0, duration_s: 46.0 },
                    "{profile:?} {from}->{to} {through_first} {through_x} {change_x} {reversed}"
                );
            }
        }
    }
}

#[test]
fn short_edges_near_a_far_target_box_keep_every_search_exact() {
    // A chain of 1.3 m links along y = 0 toward a target at x = 100 m. Near
    // its start, twin nodes U (ramp onward) and W (walk onward) stand at the
    // same point: both give V the same metres, W fewer seconds. U is stored
    // first, so it pops first and opens V. V must not pop before W, or V
    // keeps U's slower tie. The heuristic is tight along the chain, so any
    // rounding in it beyond the edge's slack lets V jump the queue; here
    // subtracting 100 m from a small coordinate in f32 rounds by microns.
    let level = ("level-1f", 0.0);
    let mut wrong = Vec::new();
    for trial in 0..400u32 {
        let start = f64::from(trial) * 0.0917 % 45.0;
        let mut g = GraphAuthor::new();
        g.node(1, start, 0.0, level, "walk");
        g.node(2, start + 1.3, 0.0, level, "walk"); // U
        g.node(3, start + 1.3, 0.0, level, "walk"); // W
        let mut x = start + 2.6;
        let mut chain = vec![4u64];
        g.node(4, x, 0.0, level, "walk"); // V
        while x + 1.3 < 100.0 {
            x += 1.3;
            chain.push(chain.len() as u64 + 4);
            g.node(*chain.last().unwrap(), x, 0.0, level, "walk");
        }
        let (target, decoy) = (1_000u64, 1_001u64);
        g.node(target, 100.0, 0.0, level, "walk");
        g.node(decoy, 101.3, 0.0, level, "walk");
        g.edge(1, 2, json!({}));
        g.edge(1, 3, json!({}));
        g.edge(2, 4, json!({ "connector": "ramp" }));
        g.edge(3, 4, json!({}));
        for pair in chain.windows(2) {
            g.edge(pair[0], pair[1], json!({}));
        }
        g.edge(*chain.last().unwrap(), target, json!({}));
        g.edge(target, decoy, json!({}));
        let pkg = package(&g, &[level]);
        let mut session = NavSession::new(pkg.clone());
        let (from, to, wide) = (node(&pkg, 1), node(&pkg, target as u32), node(&pkg, decoy as u32));
        let ramp = pkg.graph().edges().iter().position(|e| e.connector == Some(ConnectorKind::Ramp)).unwrap() as u32;
        for profile in PROFILES {
            let req = RouteRequest::new(from, to, profile);
            let outcome = session.route(&req, NOW_MS).unwrap();
            let route = outcome.route().map(|r| RouteSummary { distance_m: r.distance_m, duration_s: r.duration_s });
            if outcome.route().is_some_and(|r| r.hops.iter().any(|h| h.edge == ramp)) {
                wrong.push(format!("start {start:.4} {profile:?}: route() keeps the slower tie through the ramp"));
            }
            for targets in [&[to][..], &[to, wide]] {
                let row = session.walk_costs(CostQuery::ToEach { from, targets }, &req, NOW_MS).unwrap().rows[0].cost;
                if row != route {
                    wrong.push(format!("start {start:.4} {profile:?} {} targets: {row:?} vs route {route:?}", targets.len()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong answers, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(3)]);
}

#[test]
fn earth_curvature_on_one_floor_keeps_every_search_exact() {
    // In `ecef-enu` a floor follows the Earth: two nodes 0.5 m apart a few
    // metres from the anchor differ in height by less than 1e-6 m. Twin
    // nodes U (moving walkway onward, 0.76 m) and W (walk onward, 0.5 m)
    // stand at the same point and reach V in exactly 0.4 s each; W is the
    // shorter tie, U pops first. If the heuristic's vertical term can drop
    // more across such an arc than the rates allow for, V closes before W
    // relaxes it and keeps U's longer path. A staircase elsewhere gives the
    // package a real vertical rate.
    let floors = [("level-1f", 0.0), ("level-2f", 5.0)];
    let mut wrong = Vec::new();
    for trial in 0..60u32 {
        let start = 1.5 + f64::from(trial) * 0.117;
        let mut g = GraphAuthor::new();
        g.node(1, start, 0.0, floors[0], "walk");
        g.node(2, start + 0.5, 0.0, floors[0], "walk"); // U
        g.node(3, start + 0.5, 0.0, floors[0], "walk"); // W
        g.node(4, start + 1.0, 0.0, floors[0], "walk"); // V
        let mut chain = vec![4u64];
        let mut x = start + 1.0;
        while x + 0.5 < 12.0 {
            x += 0.5;
            chain.push(chain.len() as u64 + 4);
            g.node(*chain.last().unwrap(), x, 0.0, floors[0], "walk");
        }
        let (target, decoy) = (1_000u64, 1_001u64);
        g.node(target, 12.0, 0.0, floors[0], "walk");
        g.node(decoy, 12.5, 0.0, floors[0], "walk");
        g.node(900, -3.0, 0.0, floors[0], "landing");
        g.node(901, -3.0, 0.0, floors[1], "landing");
        g.edge(1, 2, json!({}));
        g.edge(1, 3, json!({}));
        let walkway = g.edge(2, 4, json!({ "connector": "moving_walkway", "cost_m": 0.76 }));
        g.edge(3, 4, json!({}));
        for pair in chain.windows(2) {
            g.edge(pair[0], pair[1], json!({}));
        }
        g.edge(*chain.last().unwrap(), target, json!({}));
        g.edge(target, decoy, json!({}));
        g.edge(900, 901, json!({ "connector": "stairs", "step_free": false, "cost_m": 10.0 }));
        let pkg = package_in(&g, &floors, "ecef-enu");
        let graph = pkg.graph();
        let walkway = graph.edge_index(walkway as u32).unwrap();
        let (from, to, wide) = (node(&pkg, 1), node(&pkg, target as u32), node(&pkg, decoy as u32));
        assert_ne!(graph.node_xyz(from)[2], graph.node_xyz(to)[2], "the floor is curved");
        // Curvature arcs count toward the rates, but the staircase still sets
        // the vertical one (10 m over 5 m of rise): it must not collapse.
        let (_, len_z) = graph.heuristic_rates_len();
        assert!(len_z > 1.99, "vertical length rate {len_z} collapsed");
        let mut session = NavSession::new(pkg.clone());
        for profile in [Profile::StepFree, Profile::Fastest, Profile::Assisted] {
            let req = RouteRequest::new(from, to, profile);
            let outcome = session.route(&req, NOW_MS).unwrap();
            if outcome.route().is_some_and(|r| r.hops.iter().any(|h| h.edge == walkway)) {
                wrong.push(format!("start {start:.3} {profile:?}: route() keeps the longer tie on the walkway"));
            }
            let route = outcome.route().map(|r| RouteSummary { distance_m: r.distance_m, duration_s: r.duration_s });
            for targets in [&[to][..], &[to, wide]] {
                let row = session.walk_costs(CostQuery::ToEach { from, targets }, &req, NOW_MS).unwrap().rows[0].cost;
                if row != route {
                    wrong.push(format!("start {start:.3} {profile:?} {} targets: {row:?} vs route {route:?}", targets.len()));
                }
            }
            let row = session.walk_costs(CostQuery::FromEach { origins: &[from], to }, &req, NOW_MS).unwrap().rows[0].cost;
            if row != route {
                wrong.push(format!("start {start:.3} {profile:?} from_each: {row:?} vs route {route:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong answers, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(3)]);
}
