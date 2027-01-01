//! `NavSession::walk_costs` against `NavSession::route`, pair by pair, on
//! every synthetic fixture, profile and fare policy. All inputs are synthetic.

mod common;

use std::sync::Arc;

use common::{demo, demo_v1_0, node, open, overlay_json};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::NodeIdx;
use knz_core::routing::{CostQuery, CostTable, FarePolicy, Profile, RouteError, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::{gated_station, random_station, Rng, NOW_MS};

const PROFILES: [Profile; 4] = [Profile::Shortest, Profile::Fastest, Profile::StepFree, Profile::Assisted];
const POLICIES: [FarePolicy; 2] = [FarePolicy::AvoidUnrelatedZones, FarePolicy::Ignore];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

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
                close(cost.duration_s, route.duration_s) && close(cost.distance_m, route.distance_m),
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
