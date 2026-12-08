//! Routing: profiles, the live overlay mask, the step-free safety contract
//! (ADR-05), one-tap offline reroute, fencing, and A* optimality against an
//! independent Dijkstra. All inputs are synthetic.

mod common;

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap};
use std::sync::Arc;

use common::{assets_used, demo, demo_v1_0, edge_between, expect_route, fresh_session, node, node_ids, open, overlay_json, request};
use knz_core::guidance::Labels;
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::graph::{ConnectorKind, NodeIdx};
use knz_core::routing::overlay::{Freshness, GraphOverlayMask, OverlayError, STALE_AFTER_MS};
use knz_core::routing::{
    plan, BlockSource, FarePolicy, Fence, NoRouteReason, Profile, Route, RouteError, RouteOutcome, RouteRequest, RouteScratch, StepFreeBlocked,
    ASSISTED_ELEVATOR_WAIT_FACTOR, ASSISTED_STAIRS_FACTOR, DEFAULT_ASSISTED_WIDTH_M, DEFAULT_STEP_FREE_WIDTH_M, INTERMEDIATE_ELEVATOR_DWELL_S,
    OUTDOOR_PENALTY,
};
use knz_core::search::category::PoiCategory;
use knz_core::session::{DetourError, FenceTracker, NavSession, PackageSlot};
use knz_core::testkit::{demo_station, random_station, rfc3339, DemoOptions, Rng, NOW_MS};
use serde_json::json;

fn expect_blocked(outcome: RouteOutcome) -> StepFreeBlocked {
    match outcome {
        RouteOutcome::StepFreeBlockedByOutage(blocked) => blocked,
        other => panic!("expected StepFreeBlockedByOutage, got {other:?}"),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1.0)
}

/// The contract itself: a step-free answer never contains a step, a blocked
/// asset, or a passage narrower than the wheelchair default.
fn assert_step_free_route_is_safe(pkg: &LoadedPackage, session: &NavSession, route: &Route) {
    let graph = pkg.graph();
    assert!(route.step_free);
    for hop in &route.hops {
        let edge = graph.edge(hop.edge);
        assert!(edge.step_free, "step-free route crosses a stepped edge {}", edge.id);
        assert_ne!(edge.connector, Some(ConnectorKind::Stairs));
        assert_ne!(edge.connector, Some(ConnectorKind::Escalator));
        assert!(!session.mask().is_blocked(edge.asset) || edge.asset == knz_core::routing::graph::NO_ASSET, "route crosses blocked asset");
        assert!(edge.width_m.is_none_or(|w| w >= DEFAULT_STEP_FREE_WIDTH_M));
    }
}

// --------------------------------------------------------------- profiles

#[test]
fn profiles_choose_different_ways_up() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);

    let shortest = expect_route(session.route(&request(&pkg, 100, 201, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &shortest), [100, 101, 120, 220, 201]);
    assert_eq!(assets_used(&pkg, &shortest), ["stairs-north"]);
    assert!(!shortest.step_free);
    assert!(close(shortest.distance_m, 20.0 + 5.0 + 2.0 * 31.25f64.sqrt() + 15.0));
    assert!(!shortest.stale_overlay_warning);

    let fastest = expect_route(session.route(&request(&pkg, 100, 201, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &fastest), ["stairs-north"]);
    let model = pkg.graph().time_model();
    let expected_s = 40.0 / f64::from(model.walk_mps) + 2.0 * 31.25f64.sqrt() / f64::from(model.stairs_mps);
    assert!(close(fastest.duration_s, expected_s), "{} vs {expected_s}", fastest.duration_s);

    let step_free = expect_route(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &step_free), [100, 101, 102, 105, 110, 210, 205, 202, 201]);
    assert_eq!(assets_used(&pkg, &step_free), ["ev-a"]);
    assert_step_free_route_is_safe(&pkg, &session, &step_free);
    assert!(close(step_free.distance_m, 115.0));
    assert!(!step_free.width_unverified);
    assert_eq!(step_free.profile, Profile::StepFree);
    assert_eq!((step_free.origin, step_free.destination), (node(&pkg, 100), node(&pkg, 201)));

    // Hops chain, and their durations add up to the total.
    for pair in step_free.hops.windows(2) {
        assert_eq!(pair[0].to, pair[1].from);
    }
    assert!(close(step_free.hops.iter().map(|h| f64::from(h.duration_s)).sum(), step_free.duration_s));
}

#[test]
fn trivial_and_invalid_requests() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let here = expect_route(session.route(&request(&pkg, 102, 102, Profile::StepFree), NOW_MS).unwrap());
    assert!(here.hops.is_empty());
    assert_eq!(here.distance_m, 0.0);

    let bogus = RouteRequest::new(node(&pkg, 100), 9_999, Profile::Shortest);
    assert_eq!(session.route(&bogus, NOW_MS).unwrap_err(), RouteError::UnknownNode(9_999));
    assert_eq!(session.costs_from(&RouteRequest::new(9_999, 0, Profile::Shortest)).unwrap_err(), RouteError::UnknownNode(9_999));
}

#[test]
fn prefer_indoor_trades_distance_for_shelter() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let direct = expect_route(session.route(&request(&pkg, 100, 108, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &direct), [100, 108]);
    assert!(close(direct.outdoor_m, direct.distance_m) && close(direct.distance_m, 3200f64.sqrt()));

    let sheltered = RouteRequest { prefer_indoor: true, ..request(&pkg, 100, 108, Profile::Shortest) };
    let sheltered = expect_route(session.route(&sheltered, NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &sheltered), [100, 101, 102, 108]);
    assert_eq!(sheltered.outdoor_m, 0.0);
    assert!(close(sheltered.distance_m, 80.0));

    // A preference, not a prohibition: with the concourse cut, go outside.
    session.block_asset("edge-plaza").expect_none("a walkway is not a blockable asset");
    let mut cut = demo_station(&DemoOptions::v1_1());
    let edges = cut.graph["edges"].as_array_mut().unwrap();
    edges.retain(|e| !(e["from"] == json!(102) && e["to"] == json!(108)));
    let cut = open(&cut);
    let mut session = fresh_session(&cut);
    let forced = RouteRequest { prefer_indoor: true, ..request(&cut, 100, 108, Profile::Fastest) };
    assert_eq!(node_ids(&cut, &expect_route(session.route(&forced, NOW_MS).unwrap())), [100, 108]);
}

trait ExpectNone {
    fn expect_none(self, why: &str);
}

impl<T: std::fmt::Debug> ExpectNone for Option<T> {
    fn expect_none(self, why: &str) {
        assert!(self.is_none(), "{why}: {self:?}");
    }
}

#[test]
fn width_constraint_applies_to_step_free_by_default() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let narrow = edge_between(&pkg, 205, 204);

    let walker = expect_route(session.route(&request(&pkg, 205, 204, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(walker.hops.iter().map(|h| h.edge).collect::<Vec<_>>(), [narrow]);

    let wheelchair = expect_route(session.route(&request(&pkg, 205, 204, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &wheelchair), [205, 202, 203, 204]);

    let slim = RouteRequest { min_width_m: Some(0.5), ..request(&pkg, 205, 204, Profile::StepFree) };
    assert_eq!(expect_route(session.route(&slim, NOW_MS).unwrap()).hops.len(), 1);

    // Connectors that state no width pass, flagged; a stated width that is too small does not.
    let wide_load = RouteRequest { min_width_m: Some(2.0), ..request(&pkg, 100, 204, Profile::Shortest) };
    assert!(expect_route(session.route(&wide_load, NOW_MS).unwrap()).width_unverified);
    let through_gate = RouteRequest { min_width_m: Some(2.0), ..request(&pkg, 100, 241, Profile::Shortest) };
    match session.route(&through_gate, NOW_MS).unwrap() {
        RouteOutcome::NoRoute(none) => assert_eq!(none.reason, NoRouteReason::ConstraintsUnsatisfiable),
        other => panic!("expected NoRoute, got {other:?}"),
    }

    // 1.0 packages state no widths: the route is returned, flagged as unverified.
    let legacy = demo_v1_0();
    let mut session = fresh_session(&legacy);
    let route = expect_route(session.route(&request(&legacy, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert!(route.width_unverified && route.step_free);
}

#[test]
fn fare_zones_are_not_shortcuts() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let graph = pkg.graph();
    let zone_b = graph.zone_index("zone-b").unwrap();

    let around = expect_route(session.route(&request(&pkg, 105, 109, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &around), [105, 102, 103, 104, 109]);
    assert!(around.hops.iter().all(|h| graph.edge(h.edge).zone != zone_b));

    let through = RouteRequest { fare_policy: FarePolicy::Ignore, ..request(&pkg, 105, 109, Profile::Shortest) };
    assert_eq!(node_ids(&pkg, &expect_route(session.route(&through, NOW_MS).unwrap())), [105, 170, 109]);

    // A trip that ends inside a zone may enter it, through the gate.
    let to_platform = expect_route(session.route(&request(&pkg, 100, 241, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &to_platform), ["ev-a", "gate-central"]);
    assert_eq!(graph.node_zone(node(&pkg, 241)), graph.zone_index("zone-a").unwrap());
    let from_platform = expect_route(session.route(&request(&pkg, 241, 100, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &from_platform), ["gate-central", "stairs-north"]);
    // …and one that starts inside zone B may leave through it.
    assert_eq!(node_ids(&pkg, &expect_route(session.route(&request(&pkg, 170, 109, Profile::Shortest), NOW_MS).unwrap())), [170, 109]);
}

#[test]
fn no_route_reasons_distinguish_cause() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    // B1F loses its only step-free link, and an island appears.
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        if edge["from"] == json!(305) && edge["to"] == json!(310) {
            edge["step_free"] = json!(false);
        }
    }
    let mut island = fixture.graph["nodes"][0].clone();
    island["id"] = json!(900);
    fixture.graph["nodes"].as_array_mut().unwrap().push(island);
    let pkg = open(&fixture);
    let mut session = fresh_session(&pkg);

    let reason = |session: &mut NavSession, from, to, profile| match session.route(&request(&pkg, from, to, profile), NOW_MS).unwrap() {
        RouteOutcome::NoRoute(none) => {
            assert!(none.blocking_asset_ids.is_empty());
            none.reason
        }
        other => panic!("expected NoRoute, got {other:?}"),
    };
    assert_eq!(reason(&mut session, 100, 302, Profile::StepFree), NoRouteReason::StepFreeUnavailable);
    assert_eq!(reason(&mut session, 100, 900, Profile::Shortest), NoRouteReason::Disconnected);
    assert_eq!(reason(&mut session, 100, 900, Profile::StepFree), NoRouteReason::Disconnected);
    assert!(session.route(&request(&pkg, 100, 302, Profile::Fastest), NOW_MS).unwrap().route().is_some());

    // Every way up out of service: even walkers are told why.
    for asset in ["stairs-north", "stairs-east", "esc-1", "ev-a", "ev-b"] {
        session.block_asset(asset).expect("asset exists");
    }
    match session.route(&request(&pkg, 100, 201, Profile::Shortest), NOW_MS).unwrap() {
        RouteOutcome::NoRoute(none) => {
            assert_eq!(none.reason, NoRouteReason::BlockedByOutage);
            assert_eq!(none.blocking_asset_ids.iter().collect::<BTreeSet<_>>().len(), 5);
        }
        other => panic!("expected NoRoute, got {other:?}"),
    }
}

// ------------------------------------------------- overlay: outages, staleness

#[test]
fn server_outage_reroutes_step_free_to_the_other_elevator() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let report = session.apply_overlay_json(&overlay_json(30_000, 600_000, &["ev-a", "ev-unknown"])).unwrap();
    assert!(report.applied);
    assert_eq!(report.outages_applied, 1);
    assert_eq!(report.unknown_ids, ["ev-unknown"]);

    let route = expect_route(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &route), ["ev-b"]);
    assert_eq!(node_ids(&pkg, &route), [100, 101, 102, 103, 104, 111, 211, 204, 203, 202, 201]);
    assert_step_free_route_is_safe(&pkg, &session, &route);
    assert!(!route.stale_overlay_warning);
    assert_eq!(route.overlay.freshness, Freshness::Fresh);
    assert_eq!(route.overlay.age_ms, Some(30_000));
}

/// ADR-05 golden case: both elevators out. The answer is a typed refusal
/// carrying everything the UI needs — never a route with stairs.
#[test]
fn golden_step_free_blocked_by_outage() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    session.apply_overlay_json(&overlay_json(30_000, 600_000, &["ev-b", "ev-a"])).unwrap();
    let outcome = session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap();
    assert!(outcome.route().is_none(), "a step-free request must not be answered with a route here");
    let blocked = expect_blocked(outcome.clone());

    assert_eq!(blocked.blocking_asset_ids, ["ev-a", "ev-b"]);
    assert_eq!(blocked.fence, session.fence());
    assert!(!blocked.stale_overlay_warning);
    assert_eq!((blocked.origin, blocked.destination), (node(&pkg, 100), node(&pkg, 201)));

    let [first, second] = &blocked.affected_connectors[..] else { panic!("two connectors: {:?}", blocked.affected_connectors) };
    assert_eq!((first.asset_id.as_str(), first.connector, first.source), ("ev-a", Some(ConnectorKind::Elevator), BlockSource::Server));
    assert_eq!((first.lower_level_id.as_str(), first.upper_level_id.as_str()), ("level-b1f", "level-2f"));
    assert!(first.on_preferred_route, "ev-a carries the route that would be taken with nothing out of service");
    assert_eq!((second.asset_id.as_str(), second.lower_level_id.as_str(), second.upper_level_id.as_str()), ("ev-b", "level-1f", "level-2f"));
    assert!(!second.on_preferred_route);

    // Staffed desks, nearest step-free-reachable first.
    let desks: Vec<(&str, bool)> = blocked.staff_assistance_pois.iter().map(|d| (d.poi_id.as_str(), d.reachable_step_free)).collect();
    assert_eq!(desks, [("poi-ticket-office", true), ("poi-info", false), ("poi-firstaid", false)]);
    let desk = &blocked.staff_assistance_pois[0];
    assert_eq!((desk.category, desk.level_id.as_str(), desk.node_id), (PoiCategory::Ticketing, "level-1f", 101));
    assert_eq!((desk.name.ja(), desk.name.en()), ("きっぷうりば", "Ticket Office"));
    assert!(close(desk.eta_s.unwrap(), 20.0 / f64::from(pkg.graph().time_model().walk_mps)));
    assert!(blocked.staff_assistance_pois[1].eta_s.is_none());

    // What the trip would have been, and the fact that stairs exist — reported, not offered.
    assert!(close(blocked.unblocked_reference.distance_m, 115.0));
    assert!(blocked.non_step_free_alternative_available);

    // Wire shape consumed by the platform layers.
    let wire = serde_json::to_value(&outcome).unwrap();
    assert_eq!(wire["outcome"], "step_free_blocked_by_outage");
    assert_eq!(wire["blocking_asset_ids"], json!(["ev-a", "ev-b"]));
    assert_eq!(wire["stale_overlay_warning"], json!(false));
    assert_eq!(wire["affected_connectors"][0]["connector"], "elevator");
    assert_eq!(wire["affected_connectors"][0]["source"], "server");
    assert_eq!(wire["staff_assistance_pois"][0]["poi_id"], "poi-ticket-office");
    assert_eq!(wire["non_step_free_alternative_available"], json!(true));
    assert!(wire.get("hops").is_none());

    // The same outage does not stop someone who can take stairs.
    let walker = expect_route(session.route(&request(&pkg, 100, 201, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &walker), ["stairs-north"]);
}

#[test]
fn golden_step_free_blocked_on_a_v1_0_package_with_derived_asset_ids() {
    let pkg = demo_v1_0();
    let mut session = NavSession::new(pkg.clone());
    // The operator feed names one cab of the shaft; the whole shaft goes out.
    session.apply_overlay_json(&overlay_json(30_000, 600_000, &["unit-ev-a-b1f"])).unwrap();
    let detour = expect_route(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &detour), ["unit-ev-b"]);
    assert!(matches!(session.route(&request(&pkg, 302, 102, Profile::StepFree), NOW_MS).unwrap(), RouteOutcome::StepFreeBlockedByOutage(_)));

    assert_eq!(session.block_asset("unit-ev-b").as_deref(), Some("unit-ev-b"));
    let blocked = expect_blocked(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(blocked.blocking_asset_ids, ["unit-ev-a-1f", "unit-ev-b"]);
    assert_eq!(blocked.affected_connectors.iter().map(|c| c.source).collect::<Vec<_>>(), [BlockSource::Server, BlockSource::User]);
    assert!(blocked.non_step_free_alternative_available);
}

/// ADR-05 defence in depth: a package that mislabels stairs or an escalator
/// as step-free must not turn them into a wheelchair route.
#[test]
fn stairs_and_escalators_flagged_step_free_are_never_admitted() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        if edge["connector"] == json!("stairs") || edge["connector"] == json!("escalator") {
            edge["step_free"] = json!(true);
        }
    }
    let pkg = open(&fixture);
    let graph = pkg.graph();
    assert!(pkg.warnings().iter().any(|w| w.contains("4 stairs/escalator edge(s) are flagged step_free")), "{:?}", pkg.warnings());
    for edge in graph.edges().iter().filter(|e| e.connector.is_some_and(ConnectorKind::has_steps)) {
        assert!(!edge.step_free, "edge {} keeps its steps", edge.id);
    }
    // B1F is joined to the rest by elevator A and the mislabelled south stairs only.
    let b1f = graph.node_level(node(&pkg, 302));
    let core = graph.step_free_core();
    assert!(core[node(&pkg, 100) as usize] && core[node(&pkg, 302) as usize]);

    let mut session = fresh_session(&pkg);
    let up = expect_route(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &up), ["ev-a"], "the mislabelled north stairs are shorter and still not taken");
    assert_step_free_route_is_safe(&pkg, &session, &up);

    // With every elevator out, the only ways up are the mislabelled ones.
    session.block_asset("ev-a").unwrap();
    session.block_asset("ev-b").unwrap();
    let blocked = expect_blocked(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(blocked.blocking_asset_ids, ["ev-a", "ev-b"]);
    assert!(blocked.non_step_free_alternative_available);
    assert!(matches!(session.route(&request(&pkg, 302, 102, Profile::StepFree), NOW_MS).unwrap(), RouteOutcome::StepFreeBlockedByOutage(_)));
    let reachable = session.costs_from(&RouteRequest::new(node(&pkg, 100), 0, Profile::StepFree)).unwrap();
    for n in 0..graph.node_count() as NodeIdx {
        assert!(reachable[n as usize].is_infinite() || graph.node_level(n) != b1f, "no step-free way down to B1F");
    }

    // Someone who can climb is still offered them, and told they are steps.
    let walker = expect_route(session.route(&request(&pkg, 100, 201, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &walker), ["stairs-north"]);
    assert!(!walker.step_free);
}

/// Demo station with elevator A reduced to floor-to-floor segments, the
/// way multi-stop shafts are usually exported.
fn segmented_shaft(options: &DemoOptions) -> knz_core::testkit::Fixture {
    let mut fixture = demo_station(options);
    fixture.graph["edges"].as_array_mut().unwrap().retain(|e| !(e["from"] == json!(310) && e["to"] == json!(210)));
    fixture
}

#[test]
fn a_three_stop_elevator_ride_waits_for_the_car_once() {
    for options in [DemoOptions::v1_1(), DemoOptions::v1_0()] {
        let pkg = open(&segmented_shaft(&options));
        let model = *pkg.graph().time_model();
        let (walk_s, wait_s, dwell_s) =
            (5.0 / f64::from(model.walk_mps), f64::from(model.elevator_overhead_s), f64::from(INTERMEDIATE_ELEVATOR_DWELL_S.min(model.elevator_overhead_s)));
        let mut session = fresh_session(&pkg);
        for profile in [Profile::Fastest, Profile::StepFree] {
            // B1F → 1F → 2F in one car, in both directions: single wait + 1 intermediate stop dwell.
            for (from, to, stops) in [(305, 205, [305, 310, 110, 210, 205]), (205, 305, [205, 210, 110, 310, 305])] {
                let ride = expect_route(session.route(&request(&pkg, from, to, profile), NOW_MS).unwrap());
                assert_eq!(node_ids(&pkg, &ride), stops);
                assert_eq!(assets_used(&pkg, &ride).len(), 1, "one shaft");
                let hops: Vec<f64> = ride.hops.iter().map(|h| f64::from(h.duration_s)).collect();
                assert!(
                    close(hops[1], 5.0 + wait_s) && close(hops[2], 5.0 + dwell_s),
                    "boarding is paid on the first segment, intermediate dwell on the second: {hops:?}"
                );
                assert!(close(ride.duration_s, 2.0 * walk_s + 10.0 + wait_s + dwell_s), "{}", ride.duration_s);
                assert!(close(hops.iter().sum(), ride.duration_s));

                let costs = session.costs_from(&request(&pkg, from, from, profile)).unwrap();
                assert!(close(f64::from(costs[node(&pkg, to) as usize]), ride.duration_s), "the flood agrees with the route");
            }
            // Getting off at the middle stop and walking away ends the ride.
            let short = expect_route(session.route(&request(&pkg, 305, 105, profile), NOW_MS).unwrap());
            assert!(close(short.duration_s, 2.0 * walk_s + 5.0 + wait_s));
        }
        // Metres never depended on the wait; the time reported for them still pays it once plus dwell.
        let shortest = expect_route(session.route(&request(&pkg, 305, 205, Profile::Shortest), NOW_MS).unwrap());
        assert!(close(shortest.distance_m, 20.0));
        assert!(close(shortest.duration_s, 2.0 * walk_s + 10.0 + wait_s + dwell_s), "{}", shortest.duration_s);

        // The guidance card for the ride carries the single wait plus intermediate stop dwell.
        let ride = expect_route(session.route(&request(&pkg, 305, 205, Profile::StepFree), NOW_MS).unwrap());
        let guided = session.guide(&ride, &Labels::default());
        let cards: Vec<_> = guided.steps.iter().filter(|s| s.asset_id.is_some()).collect();
        assert!(close(cards.iter().map(|s| s.duration_s).sum(), 10.0 + wait_s + dwell_s), "{cards:?}");
    }
}

#[test]
fn changing_elevators_at_a_shared_stop_waits_again() {
    // The 1F → 2F segment now belongs to a second elevator that shares the 1F stop.
    let mut fixture = segmented_shaft(&DemoOptions::v1_1());
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        if edge["from"] == json!(110) && edge["to"] == json!(210) {
            edge["asset_id"] = json!("ev-a-upper");
        }
    }
    let pkg = open(&fixture);
    let model = *pkg.graph().time_model();
    let mut session = fresh_session(&pkg);
    let transfer = expect_route(session.route(&request(&pkg, 305, 205, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &transfer), ["ev-a", "ev-a-upper"]);
    assert!(close(transfer.duration_s, 2.0 * 5.0 / f64::from(model.walk_mps) + 10.0 + 2.0 * f64::from(model.elevator_overhead_s)));
}

#[test]
fn stale_overlay_warning_follows_the_ten_minute_rule() {
    let pkg = demo();
    let req = request(&pkg, 100, 201, Profile::StepFree);
    let outcome_with = |overlay: Option<Vec<u8>>, now| {
        let mut session = NavSession::new(pkg.clone());
        if let Some(json) = overlay {
            session.apply_overlay_json(&json).unwrap();
        }
        session.route(&req, now).unwrap()
    };
    assert_eq!(STALE_AFTER_MS, 600_000);

    // No overlay at all (offline, first launch).
    let offline = expect_route(outcome_with(None, NOW_MS));
    assert!(offline.stale_overlay_warning);
    assert_eq!(offline.overlay.freshness, Freshness::Missing);

    // Exactly ten minutes old is still fresh; one millisecond more is not.
    let at_limit = expect_route(outcome_with(Some(overlay_json(STALE_AFTER_MS, 3_600_000, &[])), NOW_MS));
    assert!(!at_limit.stale_overlay_warning);
    assert_eq!(at_limit.overlay.age_ms, Some(STALE_AFTER_MS));
    let over = expect_route(outcome_with(Some(overlay_json(STALE_AFTER_MS, 3_600_000, &[])), NOW_MS + 1));
    assert!(over.stale_overlay_warning);
    assert_eq!(over.overlay.freshness, Freshness::TooOld);
    assert_eq!(over.overlay.age_ms, Some(STALE_AFTER_MS + 1));

    // Past valid_until, however recently generated.
    let expired = expect_route(outcome_with(Some(overlay_json(120_000, 60_000, &[])), NOW_MS));
    assert!(expired.stale_overlay_warning);
    assert_eq!(expired.overlay.freshness, Freshness::Expired);

    // The same overlay ages into staleness as the clock moves, with no new call into the mask.
    let json = overlay_json(60_000, 3_600_000, &[]);
    assert!(!outcome_with(Some(json.clone()), NOW_MS).stale_overlay_warning());
    assert!(outcome_with(Some(json), NOW_MS + STALE_AFTER_MS).stale_overlay_warning());

    // Missing timestamps: age is unknowable, so it is not trusted.
    for undated in [json!({ "outages": [] }), json!({ "generated_at": rfc3339(NOW_MS) }), json!({ "valid_until": rfc3339(NOW_MS + 60_000) })] {
        let route = expect_route(outcome_with(Some(serde_json::to_vec(&undated).unwrap()), NOW_MS));
        assert!(route.stale_overlay_warning);
        assert_eq!(route.overlay.freshness, Freshness::Undated);
    }
}

#[test]
fn stale_overlay_keeps_masking_and_the_warning_survives_every_outcome() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    // Twenty-five minutes old and expired — but it is the last thing we knew.
    session.apply_overlay_json(&overlay_json(25 * 60_000, 15 * 60_000, &["ev-a", "ev-b"])).unwrap();
    assert_eq!(session.overlay_status(NOW_MS).freshness, Freshness::Expired);

    let blocked = expect_blocked(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert!(blocked.stale_overlay_warning, "the refusal must still say its outage data is stale");
    assert_eq!(blocked.blocking_asset_ids, ["ev-a", "ev-b"]);
    assert_eq!(serde_json::to_value(RouteOutcome::StepFreeBlockedByOutage(blocked)).unwrap()["stale_overlay_warning"], json!(true));

    let walker = session.route(&request(&pkg, 100, 201, Profile::Shortest), NOW_MS).unwrap();
    assert!(walker.stale_overlay_warning() && walker.route().is_some());

    for asset in ["stairs-north", "stairs-east", "esc-1"] {
        session.block_asset(asset).unwrap();
    }
    let none = session.route(&request(&pkg, 100, 201, Profile::Shortest), NOW_MS).unwrap();
    assert!(matches!(none, RouteOutcome::NoRoute(_)) && none.stale_overlay_warning());
}

#[test]
fn overlay_replacement_ordering_and_validation() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let graph = pkg.graph();
    let (ev_a, ev_b) = (graph.resolve_asset("ev-a").unwrap(), graph.resolve_asset("ev-b").unwrap());

    session.apply_overlay_json(&overlay_json(60_000, 600_000, &["ev-a"])).unwrap();
    let fence = session.fence();
    assert!(session.mask().is_server_blocked(ev_a));

    // A CDN edge serves an older refresh afterwards: dropped, fence untouched.
    let late = session.apply_overlay_json(&overlay_json(120_000, 600_000, &["ev-b"])).unwrap();
    assert!(!late.applied);
    assert_eq!(session.fence(), fence);
    assert!(session.mask().is_server_blocked(ev_a) && !session.mask().is_server_blocked(ev_b));

    // A newer one replaces the server state wholesale: ev-a is back, ev-b is out.
    let newer = session.apply_overlay_json(&overlay_json(10_000, 600_000, &["ev-b"])).unwrap();
    assert!(newer.applied);
    assert!(session.fence() > fence);
    assert!(!session.mask().is_blocked(ev_a) && session.mask().is_server_blocked(ev_b));

    // Only an explicit all-clear unblocks; an unknown status is an outage.
    let statuses = json!({
        "station_id": "demo-central", "generated_at": rfc3339(NOW_MS), "valid_until": rfc3339(NOW_MS + 60_000),
        "outages": [{ "asset_id": "ev-a", "status": "operational" }, { "asset_id": "ev-b", "status": "under_inspection" }, { "asset_id": "esc-1" }],
    });
    let report = session.apply_overlay_json(&serde_json::to_vec(&statuses).unwrap()).unwrap();
    assert_eq!(report.outages_applied, 2);
    assert!(!session.mask().is_blocked(ev_a) && session.mask().is_blocked(ev_b) && session.mask().is_blocked(graph.resolve_asset("esc-1").unwrap()));

    let before = session.fence();
    let foreign = json!({ "station_id": "demo-elsewhere", "generated_at": rfc3339(NOW_MS + 1), "valid_until": rfc3339(NOW_MS + 60_000), "outages": [] });
    assert!(matches!(session.apply_overlay_json(&serde_json::to_vec(&foreign).unwrap()), Err(OverlayError::StationMismatch { .. })));
    assert!(matches!(session.apply_overlay_json(b"{ not json"), Err(OverlayError::Json(_))));
    assert!(matches!(session.apply_overlay_json(br#"{"generated_at":"yesterday"}"#), Err(OverlayError::Invalid(_))));
    assert!(matches!(session.apply_overlay_json(br#"{"directions":[{"asset_id":"esc-1","direction":"sideways"}]}"#), Err(OverlayError::Invalid(_))));
    assert!(matches!(session.apply_overlay_json(br#"{"congestion":[{"asset_id":"esc-1","multiplier":-2}]}"#), Err(OverlayError::Invalid(_))));
    assert_eq!(session.fence(), before, "a rejected overlay changes nothing");
}

// ------------------------------------------------------ one-tap offline reroute

#[test]
fn one_tap_block_and_reroute_works_offline() {
    let pkg = demo();
    // No overlay was ever fetched: the device is offline.
    let mut session = NavSession::new(pkg.clone());
    let req = request(&pkg, 100, 201, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    assert!(route.stale_overlay_warning);
    let guided = session.guide(&route, &Labels::default());
    let (index, step) = guided.steps.iter().enumerate().find(|(_, s)| s.asset_id.is_some()).expect("an elevator step");
    assert_eq!(step.asset_id.as_deref(), Some("ev-a"));
    assert_eq!(step.from_node_id, 110);

    // "Elevator blocked? Reroute" — replans from the foot of the elevator.
    let before = session.fence();
    let detour = expect_route(session.reroute_avoiding_step(&guided, index, &req, NOW_MS).unwrap());
    assert_eq!(detour.origin, node(&pkg, 110));
    assert_eq!(assets_used(&pkg, &detour), ["ev-b"]);
    assert_step_free_route_is_safe(&pkg, &session, &detour);
    assert!(detour.stale_overlay_warning);
    assert!(session.fence() > before && detour.fence == session.fence());
    assert!(!session.is_current(guided.fence));
    assert!(session.mask().is_user_blocked(pkg.graph().resolve_asset("ev-a").unwrap()));

    // The old guidance is fenced off: a second tap on it cannot act on stale state.
    assert!(matches!(session.reroute_avoiding_step(&guided, index, &req, NOW_MS), Err(DetourError::StaleRoute { .. })));

    // The detour's elevator is blocked too: refusal, with both reports attributed to the user.
    let guided = session.guide(&detour, &Labels::default());
    let index = guided.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-b")).unwrap();
    let blocked = expect_blocked(session.reroute_avoiding_step(&guided, index, &req, NOW_MS).unwrap());
    assert_eq!(blocked.blocking_asset_ids.iter().collect::<BTreeSet<_>>(), ["ev-a".to_owned(), "ev-b".to_owned()].iter().collect());
    assert!(blocked.affected_connectors.iter().all(|c| c.source == BlockSource::User));
    assert!(blocked.stale_overlay_warning);

    // Withdrawing a report restores the route.
    assert_eq!(session.unblock_asset("ev-a").as_deref(), Some("ev-a"));
    assert_eq!(assets_used(&pkg, &expect_route(session.route(&req, NOW_MS).unwrap())), ["ev-a"]);
    session.clear_user_blocks();
    assert_eq!(session.mask().blocked_assets().count(), 0);
}

#[test]
fn detour_errors_and_block_idempotence() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let req = request(&pkg, 100, 201, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    let guided = session.guide(&route, &Labels::default());

    assert_eq!(session.reroute_avoiding_step(&guided, 0, &req, NOW_MS).unwrap_err(), DetourError::NoAssetOnStep);
    assert_eq!(session.reroute_avoiding_step(&guided, 99, &req, NOW_MS).unwrap_err(), DetourError::StepOutOfRange(99));
    assert_eq!(session.block_and_reroute("ev-zz", req.from, &req, NOW_MS).unwrap_err(), DetourError::UnknownAsset("ev-zz".into()));

    // Blocking twice moves the fence once; unknown ids move nothing.
    let start = session.fence();
    assert_eq!(session.block_asset("ev-a").as_deref(), Some("ev-a"));
    let once = session.fence();
    assert_eq!(session.block_asset("unit-ev-a-1f").as_deref(), Some("ev-a"), "aliases resolve to the canonical id");
    assert_eq!(session.fence(), once);
    assert!(once > start);
    assert!(session.block_asset("nope").is_none() && session.unblock_asset("nope").is_none());
    assert_eq!(session.fence(), once);
}

#[test]
fn a_traveller_cannot_overrule_a_server_outage() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    session.apply_overlay_json(&overlay_json(1_000, 600_000, &["ev-a"])).unwrap();
    session.block_asset("ev-a").unwrap();
    session.block_asset("ev-b").unwrap();
    let blocked = expect_blocked(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(blocked.affected_connectors.iter().map(|c| c.source).collect::<Vec<_>>(), [BlockSource::Both, BlockSource::User]);

    session.unblock_asset("ev-a").unwrap();
    session.unblock_asset("ev-b").unwrap();
    let ev_a = pkg.graph().resolve_asset("ev-a").unwrap();
    assert!(session.mask().is_blocked(ev_a) && !session.mask().is_user_blocked(ev_a));
    assert_eq!(assets_used(&pkg, &expect_route(session.route(&request(&pkg, 100, 201, Profile::StepFree), NOW_MS).unwrap())), ["ev-b"]);

    // A fresh server overlay does not erase what the traveller reported.
    session.block_asset("ev-b").unwrap();
    session.apply_overlay_json(&overlay_json(0, 600_000, &[])).unwrap();
    assert!(!session.mask().is_blocked(ev_a));
    assert!(session.mask().is_user_blocked(pkg.graph().resolve_asset("ev-b").unwrap()));
}

// --------------------------------------------- overlay: directions, congestion

fn overlay_with(extra: serde_json::Value) -> Vec<u8> {
    let mut overlay = json!({ "station_id": "demo-central", "generated_at": rfc3339(NOW_MS - 1_000), "valid_until": rfc3339(NOW_MS + 600_000) });
    for (key, value) in extra.as_object().unwrap() {
        overlay[key] = value.clone();
    }
    serde_json::to_vec(&overlay).unwrap()
}

#[test]
fn reversible_escalator_direction_override() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let escalator = edge_between(&pkg, 130, 230);
    let uses_escalator = |route: &Route| route.hops.iter().any(|h| h.edge == escalator);

    let up = expect_route(session.route(&request(&pkg, 130, 230, Profile::Shortest), NOW_MS).unwrap());
    assert!(uses_escalator(&up) && !up.hops[0].reversed);
    let down = expect_route(session.route(&request(&pkg, 230, 130, Profile::Shortest), NOW_MS).unwrap());
    assert!(!uses_escalator(&down), "a one-way escalator is never ridden against its direction");
    assert_eq!(assets_used(&pkg, &down), ["ev-b"]);

    // Evening rush: the operator runs it downwards.
    let report = session
        .apply_overlay_json(&overlay_with(json!({ "directions": [
            { "asset_id": "esc-1", "direction": "reverse" },
            { "asset_id": "stairs-north", "direction": "reverse" },
            { "asset_id": "esc-9", "direction": "reverse" },
        ] })))
        .unwrap();
    assert_eq!(
        (report.directions_applied, &report.not_reversible[..], &report.unknown_ids[..]),
        (1, &["stairs-north".to_owned()][..], &["esc-9".to_owned()][..])
    );
    assert!(session.mask().is_flipped(pkg.graph().resolve_asset("esc-1").unwrap()));
    let down = expect_route(session.route(&request(&pkg, 230, 130, Profile::Shortest), NOW_MS).unwrap());
    assert!(uses_escalator(&down) && down.hops[0].reversed && down.hops.len() == 1);
    assert!(!uses_escalator(&expect_route(session.route(&request(&pkg, 130, 230, Profile::Shortest), NOW_MS).unwrap())));

    // The next overlay says nothing about it: back to the authored direction.
    session
        .apply_overlay_json(&overlay_with(json!({ "generated_at": rfc3339(NOW_MS), "directions": [{ "asset_id": "esc-1", "direction": "forward" }] })))
        .unwrap();
    assert!(uses_escalator(&expect_route(session.route(&request(&pkg, 130, 230, Profile::Shortest), NOW_MS).unwrap())));
}

#[test]
fn congestion_slows_time_weighted_profiles_only() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    let req = request(&pkg, 100, 201, Profile::Fastest);
    let calm = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &calm), ["stairs-north"]);

    let report = session
        .apply_overlay_json(&overlay_with(json!({ "congestion": [
            { "asset_id": "stairs-north", "multiplier": 12.0 },
            { "level_id": "level-9f", "multiplier": 2.0 },
        ] })))
        .unwrap();
    assert_eq!((report.congestion_applied, report.unknown_ids.len()), (1, 1));
    let crowded = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_ne!(assets_used(&pkg, &crowded), ["stairs-north"]);
    assert!(crowded.duration_s > calm.duration_s);
    // Distance is not time: the shortest path still takes the crowded stairs, and says how long that takes.
    let shortest = expect_route(session.route(&request(&pkg, 100, 201, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &shortest), ["stairs-north"]);
    assert!(shortest.duration_s > crowded.duration_s);

    // Level congestion slows walking on that level, not the connectors leaving it.
    session
        .apply_overlay_json(&overlay_with(json!({ "generated_at": rfc3339(NOW_MS), "congestion": [{ "level_id": "level-1f", "multiplier": 2.0 }] })))
        .unwrap();
    let slowed = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &slowed), node_ids(&pkg, &calm));
    let walk_1f_s = 25.0 / f64::from(pkg.graph().time_model().walk_mps);
    assert!(close(slowed.duration_s, calm.duration_s + walk_1f_s), "{} vs {}", slowed.duration_s, calm.duration_s + walk_1f_s);

    // Edge-key congestion, clamped to the supported range.
    session
        .apply_overlay_json(&overlay_with(json!({ "generated_at": rfc3339(NOW_MS + 1), "congestion": [{ "edge_key": "edge-plaza", "multiplier": 1e9 }] })))
        .unwrap();
    let plaza = expect_route(session.route(&request(&pkg, 100, 108, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &plaza), [100, 101, 102, 108]);
}

// -------------------------------------------------------------- fencing

#[test]
fn results_carry_a_monotonic_fence() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let req = request(&pkg, 100, 201, Profile::StepFree);
    let first = session.route(&req, NOW_MS).unwrap();
    assert_eq!(first.fence(), Fence { package_generation: pkg.generation(), overlay_revision: 0 });
    assert!(session.is_current(first.fence()));

    let mut fences = vec![first.fence()];
    session.apply_overlay_json(&overlay_json(0, 600_000, &["esc-1"])).unwrap();
    fences.push(session.route(&req, NOW_MS).unwrap().fence());
    session.block_asset("ev-a").unwrap();
    fences.push(session.route(&req, NOW_MS).unwrap().fence());
    session.unblock_asset("ev-a").unwrap();
    fences.push(session.route(&req, NOW_MS).unwrap().fence());
    assert!(fences.windows(2).all(|w| w[0] < w[1]), "{fences:?}");
    assert!(!session.is_current(fences[0]) && session.is_current(fences[3]));
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    let guided = session.guide(&route, &Labels::default());
    assert_eq!(guided.fence, fences[3]);

    // A tracker in front of the UI drops results that arrive out of order.
    let tracker = FenceTracker::new();
    assert!(tracker.accept(fences[1]));
    assert!(tracker.accept(fences[3]));
    assert!(!tracker.accept(fences[2]), "a result computed before the latest overlay change is dropped");
    assert!(tracker.accept(fences[3]), "the same state may be delivered again");
    assert_eq!(tracker.latest(), Some(fences[3]));
}

fn stamped_overlay(generated_ms: i64, seq: Option<u64>, outages: &[&str]) -> Vec<u8> {
    let outages: Vec<serde_json::Value> = outages.iter().map(|id| json!({ "asset_id": id, "status": "out_of_service" })).collect();
    let mut overlay =
        json!({ "station_id": "demo-central", "generated_at": rfc3339(generated_ms), "valid_until": rfc3339(generated_ms + 600_000), "outages": outages });
    if let Some(seq) = seq {
        overlay["overlay_seq"] = json!(seq);
    }
    serde_json::to_vec(&overlay).unwrap()
}

/// S-1: two overlays published within one second. Whatever order the CDN
/// serves them in, the older one never replaces the newer one.
#[test]
fn an_older_overlay_from_the_same_second_never_wins() {
    let pkg = demo();
    let ev_a = pkg.graph().resolve_asset("ev-a").unwrap();
    // The newer overlay (ev-a out) is 300 ms after the older one (all clear).
    let older = |seq| stamped_overlay(NOW_MS + 200, seq, &[]);
    let newer = |seq| stamped_overlay(NOW_MS + 500, seq, &["ev-a"]);

    for (label, older, newer) in [("overlay_seq", older(Some(7)), newer(Some(8))), ("generated_at milliseconds", older(None), newer(None))] {
        let mut session = NavSession::new(pkg.clone());
        assert!(session.apply_overlay_json(&newer).unwrap().applied, "{label}");
        let fence = session.fence();
        let late = session.apply_overlay_json(&older).unwrap();
        assert!(!late.applied && !late.changed, "{label}: the older overlay arrived last and was dropped");
        assert!(session.mask().is_server_blocked(ev_a), "{label}");
        assert_eq!(session.fence(), fence, "{label}");
        assert_eq!(session.overlay_status(NOW_MS).generated_at_unix_ms, Some(NOW_MS + 500), "{label}");

        // In publish order, the newer one replaces the older one.
        let mut session = NavSession::new(pkg.clone());
        session.apply_overlay_json(&older).unwrap();
        assert!(session.apply_overlay_json(&newer).unwrap().applied, "{label}");
        assert!(session.mask().is_server_blocked(ev_a), "{label}");
    }

    // The sequence number outranks a clock that stepped back.
    let mut session = NavSession::new(pkg.clone());
    session.apply_overlay_json(&stamped_overlay(NOW_MS + 900, Some(3), &[])).unwrap();
    assert!(session.apply_overlay_json(&stamped_overlay(NOW_MS + 100, Some(4), &["ev-a"])).unwrap().applied);
    assert!(session.mask().is_server_blocked(ev_a));
    assert!(!session.apply_overlay_json(&stamped_overlay(NOW_MS + 5_000, Some(2), &[])).unwrap().applied);

    // Without a sequence number, a tie at the same instant cannot be ordered:
    // the overlay applied first stands.
    let mut session = NavSession::new(pkg.clone());
    session.apply_overlay_json(&stamped_overlay(NOW_MS, None, &["ev-a"])).unwrap();
    assert!(!session.apply_overlay_json(&stamped_overlay(NOW_MS, None, &[])).unwrap().applied);
    assert!(session.mask().is_server_blocked(ev_a));
}

/// S-2: the routine refresh renews freshness without fencing off the route
/// the traveller is following.
#[test]
fn a_refresh_with_the_same_content_keeps_the_route_current() {
    let pkg = demo();
    let mut session = NavSession::new(pkg.clone());
    let first = session.apply_overlay_json(&stamped_overlay(NOW_MS - 120_000, Some(1), &["esc-1"])).unwrap();
    assert!(first.applied && first.changed);
    let req = request(&pkg, 100, 201, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    assert!(!route.stale_overlay_warning);
    let guided = session.guide(&route, &Labels::default());
    let index = guided.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-a")).expect("an elevator step");
    let fence = session.fence();

    // Sixty seconds later the gateway republishes the same state.
    let refresh = session.apply_overlay_json(&stamped_overlay(NOW_MS - 60_000, Some(2), &["esc-1"])).unwrap();
    assert!(refresh.applied && !refresh.changed);
    assert_eq!(session.fence(), fence, "no change, no new revision");
    assert!(session.is_current(guided.fence));
    let status = session.overlay_status(NOW_MS);
    assert_eq!((status.generated_at_unix_ms, status.freshness), (Some(NOW_MS - 60_000), Freshness::Fresh), "freshness still moves");
    // The high-water mark moved too: the first overlay is now older.
    assert!(!session.apply_overlay_json(&stamped_overlay(NOW_MS - 120_000, Some(1), &[])).unwrap().applied);

    // "Elevator blocked? Reroute" on the guidance issued before the refresh still works.
    let detour = expect_route(session.reroute_avoiding_step(&guided, index, &req, NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &detour), ["ev-b"]);

    // A refresh that does change the mask still fences off older results.
    let guided = session.guide(&detour, &Labels::default());
    let changed = session.apply_overlay_json(&stamped_overlay(NOW_MS, Some(3), &["esc-1", "stairs-north"])).unwrap();
    assert!(changed.applied && changed.changed);
    assert!(!session.is_current(guided.fence));
    assert!(matches!(session.reroute_avoiding_step(&guided, 0, &req, NOW_MS), Err(DetourError::StaleRoute { .. })));
}

#[test]
fn package_hot_swap_keeps_running_sessions_pinned() {
    let old = demo();
    let slot = PackageSlot::new(old.clone());
    let mut session = NavSession::new(slot.current());
    let req = request(&old, 100, 201, Profile::StepFree);
    let before = session.route(&req, NOW_MS).unwrap();

    // An update arrives: a new package where elevator A no longer reaches 2F.
    let mut updated = demo_station(&DemoOptions::v1_1());
    updated.graph["edges"].as_array_mut().unwrap().retain(|e| !(e["asset_id"] == json!("ev-a") && e["to"] == json!(210)));
    let new = open(&updated);
    assert!(new.generation() > old.generation());
    let replaced = slot.swap(new.clone()).expect("newer generation installs");
    assert!(Arc::ptr_eq(&replaced, &old));
    assert!(Arc::ptr_eq(&slot.current(), &new));

    // The running session still answers from the package it pinned…
    drop((replaced, old));
    let pinned = session.package().clone();
    let again = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(assets_used(&pinned, &again), ["ev-a"]);
    assert_eq!(again.fence.package_generation, before.fence().package_generation);
    assert!(pinned.glb("3d/floors/1f.glb").is_ok(), "its archive memory is still alive");

    // …and the next session sees the new one, with a strictly newer fence.
    let mut next = NavSession::new(slot.current());
    let rerouted = expect_route(next.route(&request(&new, 100, 201, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&new, &rerouted), ["ev-b"]);
    assert!(rerouted.fence > again.fence);
    let tracker = FenceTracker::new();
    assert!(tracker.accept(rerouted.fence) && !tracker.accept(again.fence));

    // A slow loader cannot reinstall the old generation over the new one.
    let stale = slot.swap(pinned.clone()).expect_err("older generation is refused");
    assert!(Arc::ptr_eq(&stale, &pinned) && Arc::ptr_eq(&slot.current(), &new));
}

/// ADR-02: an update downloaded mid-trip is staged, and swapped in between
/// trips in one step that also retires every older fence.
#[test]
fn a_staged_package_swaps_in_at_a_session_boundary() {
    let old = demo();
    let mut session = fresh_session(&old);
    let req = request(&old, 100, 201, Profile::StepFree);
    session.block_asset("ev-b").unwrap();
    let before = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(assets_used(&old, &before), ["ev-a"]);
    assert_eq!(session.commit_staged_package(), None, "nothing staged, nothing swapped");

    // The update: elevator A no longer reaches 2F.
    let mut updated = demo_station(&DemoOptions::v1_1());
    updated.graph["edges"].as_array_mut().unwrap().retain(|e| !(e["asset_id"] == json!("ev-a") && e["to"] == json!(210)));
    let new = open(&updated);

    // Staging does not disturb the trip in progress.
    assert!(session.stage_package_update(new.clone()));
    assert!(session.has_staged_package());
    assert!(Arc::ptr_eq(session.package(), &old));
    assert!(session.is_current(before.fence));
    let during = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!((during.fence, &during.hops), (before.fence, &before.hops));
    // Neither the pinned package nor an older load can displace what is staged.
    assert!(!session.stage_package_update(old.clone()));
    assert!(!session.stage_package_update(new.clone()));

    let swapped = session.commit_staged_package().expect("the staged package commits");
    assert_eq!(swapped, session.fence());
    assert_eq!(swapped.package_generation, new.generation());
    assert!(swapped > before.fence && new.generation() > old.generation());
    assert!(Arc::ptr_eq(session.package(), &new) && !session.has_staged_package());
    assert_eq!(session.commit_staged_package(), None, "a commit happens once");
    assert!(!session.is_current(before.fence));
    assert!(old.glb("3d/floors/1f.glb").is_ok(), "holders of the old package keep its archive");

    // The traveller's own report survives the swap; the server overlay must be fetched again.
    let after = session.route(&req, NOW_MS).unwrap();
    assert_eq!(session.overlay_status(NOW_MS).freshness, Freshness::Missing);
    assert!(after.stale_overlay_warning());
    let blocked = expect_blocked(after);
    assert_eq!(blocked.blocking_asset_ids, ["ev-b"]);
    assert_eq!(blocked.affected_connectors[0].source, BlockSource::User);
    session.unblock_asset("ev-b").unwrap();
    let rerouted = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(assets_used(&new, &rerouted), ["ev-b"]);

    // Callbacks that left before the swap arrive after it and are dropped.
    let tracker = FenceTracker::new();
    assert!(tracker.accept(before.fence));
    assert!(tracker.accept(swapped));
    assert!(!tracker.accept(before.fence), "a result from the replaced package is stale");
    assert!(!tracker.accept(during.fence));
    assert!(tracker.accept(rerouted.fence));
    assert_eq!(tracker.latest(), Some(rerouted.fence));
}

/// An elevator nobody gave an `asset_id` or a `unit_id` is still one named
/// asset when its segments carry an edge `key` — and a name, unlike
/// `edge:<id>`, is something a traveller's report can follow into the next
/// package.
#[test]
fn a_key_only_elevator_shaft_is_named_and_its_block_survives_a_package_swap() {
    let key_only = |edge_id_shift: u64| {
        let mut fixture = demo_station(&DemoOptions::v1_1());
        let mut keys = [Some("shaft-a-2"), None, Some("shaft-a-1")].into_iter();
        for edge in fixture.graph["edges"].as_array_mut().unwrap() {
            edge["id"] = json!(edge["id"].as_u64().unwrap() + edge_id_shift);
            if edge["asset_id"] == json!("ev-a") {
                let fields = edge.as_object_mut().unwrap();
                fields.remove("asset_id");
                fields.remove("unit_id");
                if let Some(key) = keys.next().unwrap() {
                    fields.insert("key".into(), json!(key));
                }
            }
        }
        open(&fixture)
    };
    let old = key_only(0);
    let graph = old.graph();
    let shaft = graph.resolve_asset("shaft-a-1").expect("the key names the shaft");
    assert_eq!(graph.resolve_asset("shaft-a-2"), Some(shaft));
    assert_eq!((&*graph.asset(shaft).key, graph.asset(shaft).authored, graph.asset(shaft).anonymous), ("shaft-a-1", false, false));
    assert_eq!(graph.asset_edges(shaft).len(), 3, "the keyless segment rides with the shaft");
    assert_eq!(graph.anonymous_connectors().elevator_edges, 0);
    assert!(!old.warnings().iter().any(|w| w.contains("server overlay cannot target")));

    let mut session = fresh_session(&old);
    let req = request(&old, 100, 201, Profile::StepFree);
    assert_eq!(assets_used(&old, &expect_route(session.route(&req, NOW_MS).unwrap())), ["shaft-a-1"]);
    assert_eq!(session.block_asset("shaft-a-2").as_deref(), Some("shaft-a-1"));

    // Every edge id changes in the update, so `edge:<id>` could not carry the report over.
    let new = key_only(5_000);
    assert!(session.stage_package_update(new.clone()));
    session.commit_staged_package().expect("the staged package commits");
    let shaft = new.graph().resolve_asset("shaft-a-1").unwrap();
    assert!(session.mask().is_user_blocked(shaft));
    assert_eq!(assets_used(&new, &expect_route(session.route(&req, NOW_MS).unwrap())), ["ev-b"]);
}

/// Extent, not node count, used to size the snapping grid: two nodes a
/// continent apart asked for billions of cells.
#[test]
fn snapping_grid_stays_bounded_for_nodes_thousands_of_km_apart() {
    let mut g = knz_core::testkit::GraphAuthor::new();
    g.node(1, 0.0, 0.0, knz_core::testkit::LEVEL_1F, "walk");
    g.node(2, 4_000_000.0, 3_000_000.0, knz_core::testkit::LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);

    let f1 = pkg.levels().index_of("level-1f").unwrap();
    let scope = knz_core::routing::spatial::LevelScope::Floor;
    let [a, b] = [1, 2].map(|id| pkg.graph().node_xyz(node(&pkg, id)));
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 3_000_000.0, "{a:?} {b:?}");
    for (id, p) in [(1, a), (2, b)] {
        let snap = pkg.snap_xy(p[0], p[1], f1, scope, 1.0).expect("snaps onto the node itself");
        assert_eq!((pkg.graph().node_id(snap.node), snap.distance_m), (id, 0.0));
        let snap = pkg.snap_xy(p[0] + 300.0, p[1] - 400.0, f1, scope, 600.0).expect("snaps from 500 m away");
        assert_eq!(pkg.graph().node_id(snap.node), id);
        assert!((snap.distance_m - 500.0).abs() < 2.0, "{}", snap.distance_m);
        assert!(pkg.snap_xy(p[0] + 300.0, p[1] - 400.0, f1, scope, 400.0).is_none());
    }
    // An unbounded query from far outside the grid still terminates on the nearer node.
    let snap = pkg.snap_xy(b[0] * 1.5, b[1] * 1.5, f1, scope, f32::INFINITY).unwrap();
    assert_eq!(pkg.graph().node_id(snap.node), 2);
    let snap = pkg.snap_xy(b[0] * 0.25, b[1] * 0.25, f1, scope, f32::INFINITY).unwrap();
    assert_eq!(pkg.graph().node_id(snap.node), 1);
}

#[test]
fn packages_and_sessions_cross_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<LoadedPackage>();
    assert_send_sync::<PackageSlot>();
    assert_send_sync::<FenceTracker>();
    fn assert_send<T: Send>() {}
    assert_send::<NavSession>();

    let pkg = demo();
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let pkg = pkg.clone();
            std::thread::spawn(move || {
                let mut session = NavSession::new(pkg.clone());
                node_ids(&pkg, &expect_route(session.route(&request(&pkg, 100, 241, Profile::StepFree), NOW_MS).unwrap()))
            })
        })
        .collect();
    let routes: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(routes.windows(2).all(|w| w[0] == w[1]));
}

// ------------------------------------------ optimality against a reference

/// What the reference search may use and what it minimises. Written against
/// the public graph model only; shares no code with the engine.
///
/// Elevator waits are modelled the long way round: the reference remembers
/// *which* elevator the traveller arrived by, one state per node and asset,
/// where the engine keeps a single bit per node.
struct Reference<'a> {
    pkg: &'a LoadedPackage,
    mask: &'a GraphOverlayMask,
    multiplier: &'a HashMap<u32, f64>,
}

/// One permitted traversal of an edge.
#[derive(Clone, Copy)]
struct RefArc {
    head: NodeIdx,
    edge: u32,
    weight: f64,
    effort: f64,
    /// For an elevator under a time profile: `(asset, boarding_cost, dwell_cost)`.
    ride: Option<(u32, f64, f64)>,
}

/// Independent MLIT 2026 perceived-effort multiplier for reference Dijkstra checks.
fn ref_effort_factor(connector: Option<ConnectorKind>, dz: f32) -> f64 {
    match connector {
        Some(ConnectorKind::Stairs) if dz > 0.1 => 1.32,
        Some(ConnectorKind::Stairs) => 1.22,
        Some(ConnectorKind::Escalator) => 0.71,
        Some(ConnectorKind::Ramp) if dz > 0.1 => 1.10,
        _ => 1.0,
    }
}

impl RefArc {
    /// Cost of this traversal for a traveller who reached `tail` by elevator `via`.
    fn cost(&self, via: Option<u32>, sole_car_at_tail: Option<u32>) -> f64 {
        match self.ride {
            // Still in the same car, at a stop no other elevator serves: waive boarding, pay intermediate dwell.
            Some((asset, boarding, dwell)) if via == Some(asset) && sole_car_at_tail == Some(asset) => self.weight - boarding + dwell,
            _ => self.weight,
        }
    }

    fn arrives_by(&self) -> Option<u32> {
        self.ride.map(|(asset, _, _)| asset)
    }
}

impl Reference<'_> {
    /// Every traversal of an edge `req` permits, by tail node.
    fn arcs(&self, req: &RouteRequest, allowed_zones: &[bool]) -> Vec<Vec<RefArc>> {
        let graph = self.pkg.graph();
        let mut out = vec![Vec::new(); graph.node_count()];
        let min_width = req.min_width_m.unwrap_or(match req.profile {
            Profile::StepFree => DEFAULT_STEP_FREE_WIDTH_M,
            Profile::Assisted => DEFAULT_ASSISTED_WIDTH_M,
            Profile::Shortest | Profile::Fastest => 0.0,
        });
        for (index, edge) in graph.edges().iter().enumerate() {
            let asset_known = edge.asset != knz_core::routing::graph::NO_ASSET;
            if asset_known && self.mask.is_blocked(edge.asset) {
                continue;
            }
            if req.profile == Profile::StepFree && !edge.step_free {
                continue;
            }
            if edge.width_m.is_some_and(|w| w < min_width) || !allowed_zones[edge.zone as usize] {
                continue;
            }
            let mult = self.multiplier.get(&(index as u32)).copied().unwrap_or(1.0);
            let wait_factor = if req.profile == Profile::Assisted { f64::from(ASSISTED_ELEVATOR_WAIT_FACTOR) } else { 1.0 };
            let mut boarding = if edge.connector == Some(ConnectorKind::Elevator) {
                f64::from(graph.time_model().elevator_overhead_s) * wait_factor * mult
            } else {
                0.0
            };
            let mut dwell = if edge.connector == Some(ConnectorKind::Elevator) && edge.boarding_s > 0.0 {
                f64::from(INTERMEDIATE_ELEVATOR_DWELL_S.min(edge.boarding_s)) * mult
            } else {
                0.0
            };
            let mut base_weight = match req.profile {
                Profile::Shortest => f64::from(edge.cost_m),
                _ => (f64::from(edge.time_s - edge.boarding_s) + f64::from(edge.boarding_s) * wait_factor) * mult,
            };
            if edge.outdoor && req.prefer_indoor {
                base_weight *= f64::from(OUTDOOR_PENALTY);
                boarding *= f64::from(OUTDOOR_PENALTY);
                dwell *= f64::from(OUTDOOR_PENALTY);
            }
            let ride = (req.profile != Profile::Shortest && edge.connector == Some(ConnectorKind::Elevator)).then_some((edge.asset, boarding, dwell));
            let flipped = asset_known && edge.reversible && self.mask.is_flipped(edge.asset);
            let stairs_factor = if req.profile == Profile::Assisted && edge.connector == Some(ConnectorKind::Stairs) {
                f64::from(ASSISTED_STAIRS_FACTOR)
            } else {
                1.0
            };
            let push = |out: &mut [Vec<RefArc>], tail: NodeIdx, head: NodeIdx| {
                let dz = graph.node_xyz(head)[2] - graph.node_xyz(tail)[2];
                let effort = if req.profile == Profile::Shortest { 1.0 } else { ref_effort_factor(edge.connector, dz) * stairs_factor };
                out[tail as usize].push(RefArc { head, edge: index as u32, weight: base_weight * effort, effort, ride });
            };
            if !edge.one_way || !flipped {
                push(&mut out, edge.from, edge.to);
            }
            if !edge.one_way || flipped {
                push(&mut out, edge.to, edge.from);
            }
        }
        out
    }

    /// Per node: the elevator that stops there, when exactly one does.
    fn sole_cars(&self) -> Vec<Option<u32>> {
        let graph = self.pkg.graph();
        let mut cars: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); graph.node_count()];
        for edge in graph.edges().iter().filter(|e| e.connector == Some(ConnectorKind::Elevator)) {
            cars[edge.from as usize].insert(edge.asset);
            cars[edge.to as usize].insert(edge.asset);
        }
        cars.iter().map(|set| if set.len() == 1 { set.first().copied() } else { None }).collect()
    }

    fn allowed_zones(&self, req: &RouteRequest) -> Vec<bool> {
        let graph = self.pkg.graph();
        let mut allowed = vec![req.fare_policy == FarePolicy::Ignore; graph.zones().len()];
        for zone in [0, graph.node_zone(req.from), graph.node_zone(req.to)] {
            allowed[zone as usize] = true;
        }
        allowed
    }

    /// Plain Dijkstra with an ordered-integer key (nanounits), no heuristic,
    /// over `(node, elevator arrived by)` states.
    fn best_cost(&self, req: &RouteRequest) -> Option<f64> {
        let arcs = self.arcs(req, &self.allowed_zones(req));
        let sole_cars = self.sole_cars();
        let slots = self.pkg.graph().assets().len() + 1;
        let state = |node: NodeIdx, via: Option<u32>| node as usize * slots + via.map_or(0, |asset| asset as usize + 1);
        let mut best = vec![f64::INFINITY; arcs.len() * slots];
        let mut heap = BinaryHeap::new();
        best[state(req.from, None)] = 0.0;
        heap.push(Reverse((0u64, req.from, None)));
        while let Some(Reverse((key, at, via))) = heap.pop() {
            let here = best[state(at, via)];
            if key as f64 / 1e6 > here + 1e-6 {
                continue;
            }
            if at == req.to {
                return Some(here);
            }
            for arc in &arcs[at as usize] {
                let candidate = here + arc.cost(via, sole_cars[at as usize]);
                let next = state(arc.head, arc.arrives_by());
                if candidate < best[next] {
                    best[next] = candidate;
                    heap.push(Reverse(((candidate * 1e6) as u64, arc.head, arc.arrives_by())));
                }
            }
        }
        None
    }

    /// Objective value of a route the engine returned, checking on the way
    /// that every hop is a traversal the reference model permits.
    fn cost_of(&self, req: &RouteRequest, route: &Route) -> f64 {
        let arcs = self.arcs(req, &self.allowed_zones(req));
        let sole_cars = self.sole_cars();
        let (mut at, mut via) = (req.from, None);
        let mut total = 0.0;
        for hop in &route.hops {
            assert_eq!(hop.from, at, "hops must chain");
            let arc = arcs[at as usize]
                .iter()
                .find(|arc| arc.head == hop.to && arc.edge == hop.edge)
                .unwrap_or_else(|| panic!("engine used a traversal the reference forbids: edge index {} from {at}", hop.edge));
            let cost = arc.cost(via, sole_cars[at as usize]);
            if req.profile != Profile::Shortest {
                let outdoor = if graph_outdoor_penalised(self.pkg, req, hop.edge) { f64::from(OUTDOOR_PENALTY) } else { 1.0 };
                let e = self.pkg.graph().edge(hop.edge);
                let mult = self.multiplier.get(&hop.edge).copied().unwrap_or(1.0);
                let continuing = arc.ride.is_some_and(|(asset, _, _)| via == Some(asset) && sole_cars[at as usize] == Some(asset));
                let dwell_s = if e.boarding_s > 0.0 { f64::from(INTERMEDIATE_ELEVATOR_DWELL_S.min(e.boarding_s)) } else { 0.0 };
                let physical_s = if continuing { f64::from(e.time_s - e.boarding_s) + dwell_s } else { f64::from(e.time_s) } * mult;
                assert!(close(f64::from(hop.duration_s), physical_s), "hop duration {} vs {physical_s}", hop.duration_s);
                if req.profile != Profile::Assisted {
                    assert!(close(f64::from(hop.duration_s), cost / (outdoor * arc.effort)), "hop duration");
                }
            }
            total += cost;
            (at, via) = (arc.head, arc.arrives_by());
        }
        assert_eq!(at, req.to, "route must end at the destination");
        total
    }
}

/// `prefer_indoor` weights an outdoor edge in the objective, not in its reported duration.
fn graph_outdoor_penalised(pkg: &LoadedPackage, req: &RouteRequest, edge: u32) -> bool {
    req.prefer_indoor && pkg.graph().edge(edge).outdoor
}

#[test]
fn astar_matches_an_independent_dijkstra_under_random_masks() {
    let mut checked_routes = 0;
    let mut checked_refusals = 0;
    let mut multi_stop_rides = 0;
    for seed in 1..=6u64 {
        let pkg = open(&random_station(seed, 3 + (seed % 2) as usize, 7, 6));
        let graph = pkg.graph();
        let mut rng = Rng::new(seed ^ 0xA5A5);
        let mut session = NavSession::new(pkg.clone());

        // A random overlay: outages, flipped escalators, congestion on both sides of 1.0.
        let connectors: Vec<&str> = graph.assets().iter().filter(|a| a.connector.is_some()).map(|a| &*a.key).collect();
        let outages: Vec<&str> = connectors.iter().copied().filter(|_| rng.chance(0.2)).collect();
        let directions: Vec<serde_json::Value> = connectors
            .iter()
            .filter(|id| graph.asset_edges(graph.resolve_asset(id).unwrap()).iter().any(|&e| graph.edge(e).reversible) && rng.chance(0.5))
            .map(|id| json!({ "asset_id": id, "direction": "reverse" }))
            .collect();
        let mut multiplier = HashMap::new();
        let mut congestion = Vec::new();
        for (index, edge) in graph.edges().iter().enumerate() {
            if let (Some(key), true) = (edge.key.as_deref(), rng.chance(0.25)) {
                let factor = [0.25f32, 0.5, 1.5, 3.0, 8.0][rng.below(5) as usize];
                multiplier.insert(index as u32, f64::from(factor));
                congestion.push(json!({ "edge_key": key, "multiplier": factor }));
            }
        }
        let overlay = json!({
            "station_id": pkg.manifest().station_id, "generated_at": rfc3339(NOW_MS), "valid_until": rfc3339(NOW_MS + 60_000),
            "outages": outages.iter().map(|id| json!({ "asset_id": id })).collect::<Vec<_>>(),
            "directions": directions, "congestion": congestion,
        });
        let report = session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap();
        assert!(report.unknown_ids.is_empty() && report.not_reversible.is_empty(), "{report:?}");
        for id in connectors.iter().filter(|_| rng.chance(0.05)) {
            session.block_asset(id).unwrap();
        }

        let mut fresh_scratch_checks = 0;
        for _ in 0..400 {
            let req = RouteRequest {
                prefer_indoor: rng.chance(0.3),
                min_width_m: [None, None, Some(1.2), Some(0.0)][rng.below(4) as usize],
                ..RouteRequest::new(
                    rng.below(graph.node_count() as u64) as NodeIdx,
                    rng.below(graph.node_count() as u64) as NodeIdx,
                    [Profile::Shortest, Profile::Fastest, Profile::StepFree, Profile::Assisted][rng.below(4) as usize],
                )
            };
            let outcome = session.route(&req, NOW_MS).unwrap();
            let reference = Reference { pkg: &pkg, mask: session.mask(), multiplier: &multiplier };
            let expected = reference.best_cost(&req);
            match (&outcome, expected) {
                (RouteOutcome::Route(route), Some(best)) => {
                    let got = reference.cost_of(&req, route);
                    assert!(close(got, best), "seed {seed} {req:?}: engine {got} vs reference {best}");
                    // (An explicit narrower width is the caller's override of the wheelchair default.)
                    if req.profile == Profile::StepFree && req.min_width_m != Some(0.0) {
                        assert_step_free_route_is_safe(&pkg, &session, route);
                    }
                    checked_routes += 1;
                    let rides_on = |pair: &[knz_core::routing::RouteHop]| {
                        let (a, b) = (graph.edge(pair[0].edge), graph.edge(pair[1].edge));
                        a.connector == Some(ConnectorKind::Elevator) && b.connector == Some(ConnectorKind::Elevator) && a.asset == b.asset
                    };
                    multi_stop_rides += usize::from(req.profile != Profile::Shortest && route.hops.windows(2).any(rides_on));

                    // Determinism: a brand-new scratch buffer finds the identical hop list.
                    if fresh_scratch_checks < 40 {
                        fresh_scratch_checks += 1;
                        let again = plan(&pkg, session.mask(), &mut RouteScratch::new(), &req, NOW_MS).unwrap();
                        assert_eq!(again.route().unwrap().hops, route.hops);
                    }
                }
                (RouteOutcome::StepFreeBlockedByOutage(_) | RouteOutcome::NoRoute(_), None) => checked_refusals += 1,
                (outcome, expected) => panic!("seed {seed} {req:?}: engine {outcome:?} but reference says {expected:?}"),
            }
        }
    }
    assert!(checked_routes > 1_000 && checked_refusals > 50, "{checked_routes} routes, {checked_refusals} refusals");
    assert!(multi_stop_rides > 50, "the fixtures must exercise rides of several segments ({multi_stop_rides})");
}

/// For every origin/destination pair and many outage sets: a step-free
/// request is answered with a safe route exactly when one exists, and
/// otherwise with a refusal that names assets whose repair restores it.
#[test]
fn step_free_contract_holds_for_every_pair_under_random_outages() {
    let mut refusals = 0;
    for seed in 0..8u64 {
        let pkg = if seed == 0 { demo() } else { open(&random_station(100 + seed, 3, 5, 4)) };
        let graph = pkg.graph();
        let mut rng = Rng::new(seed + 7);
        let connectors: Vec<String> = graph.assets().iter().filter(|a| a.connector == Some(ConnectorKind::Elevator)).map(|a| a.key.to_string()).collect();
        let no_congestion = HashMap::new();

        for round in 0..6 {
            let mut session = fresh_session_for(&pkg);
            let down: Vec<&String> = connectors.iter().filter(|_| round > 0 && rng.chance(0.2 * f64::from(round))).collect();
            for id in &down {
                session.block_asset(id).unwrap();
            }
            let unblocked = GraphOverlayMask::new(graph);
            for from in 0..graph.node_count() as NodeIdx {
                for to in 0..graph.node_count() as NodeIdx {
                    let req = RouteRequest::new(from, to, Profile::StepFree);
                    let outcome = session.route(&req, NOW_MS).unwrap();
                    let now = Reference { pkg: &pkg, mask: session.mask(), multiplier: &no_congestion };
                    let ideal = Reference { pkg: &pkg, mask: &unblocked, multiplier: &no_congestion };
                    match (outcome, now.best_cost(&req), ideal.best_cost(&req)) {
                        (RouteOutcome::Route(route), Some(best), _) => {
                            assert_step_free_route_is_safe(&pkg, &session, &route);
                            assert!(close(now.cost_of(&req, &route), best));
                        }
                        (RouteOutcome::StepFreeBlockedByOutage(blocked), None, Some(ideal_cost)) => {
                            refusals += 1;
                            assert!(!blocked.blocking_asset_ids.is_empty());
                            assert!(blocked.blocking_asset_ids.iter().all(|id| down.contains(&id)), "only assets that are down are blamed");
                            assert!(close(blocked.unblocked_reference.duration_s, ideal_cost));
                            assert!(blocked.affected_connectors.iter().any(|c| c.on_preferred_route));
                            // Repairing exactly the named assets restores a step-free route.
                            if refusals % 37 == 0 {
                                let mut repaired = fresh_session_for(&pkg);
                                for id in down.iter().filter(|id| !blocked.blocking_asset_ids.contains(id)) {
                                    repaired.block_asset(id).unwrap();
                                }
                                assert!(repaired.route(&req, NOW_MS).unwrap().route().is_some());
                            }
                        }
                        (RouteOutcome::NoRoute(none), None, None) => {
                            assert!(matches!(
                                none.reason,
                                NoRouteReason::StepFreeUnavailable | NoRouteReason::Disconnected | NoRouteReason::ConstraintsUnsatisfiable
                            ));
                        }
                        (outcome, now, ideal) => panic!("seed {seed} {req:?}: {outcome:?} vs reference now={now:?} ideal={ideal:?}"),
                    }
                }
            }
        }
    }
    assert!(refusals > 200, "the outage rounds must actually exercise the refusal path ({refusals})");
}

fn fresh_session_for(pkg: &Arc<LoadedPackage>) -> NavSession {
    let mut session = NavSession::new(pkg.clone());
    let overlay = json!({ "station_id": pkg.manifest().station_id, "generated_at": rfc3339(NOW_MS), "valid_until": rfc3339(NOW_MS + 60_000) });
    session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap();
    session
}

#[test]
fn one_to_all_costs_agree_with_point_to_point_routes() {
    let pkg = demo();
    let mut session = fresh_session(&pkg);
    session.block_asset("ev-b").unwrap();
    for profile in [Profile::Shortest, Profile::Fastest, Profile::StepFree] {
        let origin = node(&pkg, 100);
        let costs = session.costs_from(&RouteRequest::new(origin, origin, profile)).unwrap();
        assert_eq!(costs.len(), pkg.graph().node_count());
        assert_eq!(costs[origin as usize], 0.0);
        for to in 0..pkg.graph().node_count() as NodeIdx {
            let req = RouteRequest::new(origin, to, profile);
            let in_unrelated_zone = pkg.graph().node_zone(to) != 0;
            let cost = f64::from(costs[to as usize]);
            match session.route(&req, NOW_MS).unwrap() {
                RouteOutcome::Route(route) => {
                    let expected = if profile == Profile::Shortest { route.distance_m } else { route.duration_s };
                    if in_unrelated_zone {
                        // The flood may not walk inside a zone the origin is outside of.
                        assert!(cost.is_infinite() || cost >= expected * (1.0 - 1e-3));
                    } else {
                        assert!(close(cost, expected), "{profile:?} → {to}: {cost} vs {expected}");
                    }
                }
                _ => assert!(cost.is_infinite()),
            }
        }
    }
}

#[test]
fn custom_time_model_changes_fastest_but_not_shortest() {
    let fixture = demo_station(&DemoOptions::v1_1());
    let mut options = OpenOptions::default();
    options.time_model.elevator_overhead_s = 0.0;
    options.time_model.stairs_mps = 0.05;
    let pkg = Arc::new(LoadedPackage::from_bytes(fixture.build().into(), &options).unwrap());
    let mut session = fresh_session(&pkg);
    let fastest = expect_route(session.route(&request(&pkg, 100, 201, Profile::Fastest), NOW_MS).unwrap());
    assert_ne!(assets_used(&pkg, &fastest), ["stairs-north"]);
    let shortest = expect_route(session.route(&request(&pkg, 100, 201, Profile::Shortest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &shortest), ["stairs-north"]);
}

/// Regression: a cross-zone `StepFree` route whose intermediate elevator starts
/// at an unpaid node and whose suffix crosses a paid gate or paid segment to
/// reach an unpaid destination must detour or report `StepFreeBlockedByOutage`
/// on `reroute_avoiding_step`, never `NoRoute(ConstraintsUnsatisfiable)`.
/// Meanwhile a strictly same-zone trip still refuses to leave its zone around
/// an outage.
#[test]
fn reroute_avoiding_step_preserves_cross_zone_suffix_without_breaking_same_zone_strictness() {
    use knz_core::testkit::{GraphAuthor, LEVEL_1F, LEVEL_2F};

    // --- Topology A: cross-zone route (paid -> gate -> unpaid elev -> paid gate -> unpaid dest)
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 5.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 8.0, 0.0, LEVEL_1F, "elevator");
    g.node(4, 8.0, 0.0, LEVEL_2F, "elevator");
    g.node(5, 11.0, 0.0, LEVEL_2F, "gate");
    g.node(6, 16.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "paid_zone": true, "width_m": 3.0 }));
    g.edge(2, 3, json!({ "paid_zone": true, "fare_gate": true, "asset_id": "gate-1", "width_m": 1.0 }));
    g.edge(3, 4, json!({ "connector": "elevator", "asset_id": "ev-main", "step_free": true, "width_m": 1.5 }));
    g.edge(3, 4, json!({ "connector": "stairs", "asset_id": "stairs-main", "step_free": false, "width_m": 2.0 }));
    g.edge(4, 5, json!({ "paid_zone": true, "fare_gate": true, "asset_id": "gate-2", "width_m": 1.0 }));
    g.edge(5, 6, json!({ "width_m": 3.0 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);
    let req = request(&pkg, 1, 6, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    let guided = session.guide(&route, &Labels::default());
    let ev_step = guided.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-main")).expect("ev-main step");
    assert_eq!(pkg.graph().node_zone(guided.steps[ev_step].from_node), pkg.graph().node_zone(node(&pkg, 6)));

    // FFI passes `request.from = step.from_node`; verify detour context comes from `guided`.
    let ffi_style_req = RouteRequest::new(guided.steps[ev_step].from_node, node(&pkg, 6), Profile::StepFree);
    let blocked = expect_blocked(session.reroute_avoiding_step(&guided, ev_step, &ffi_style_req, NOW_MS).unwrap());
    assert_eq!(blocked.blocking_asset_ids, ["ev-main"]);
    assert!(blocked.non_step_free_alternative_available);

    // --- Topology B: unlabeled elevator landing inside paid zone + second elevator detour
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 4.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 5.0, 0.0, LEVEL_1F, "elevator");
    g.node(4, 5.0, 0.0, LEVEL_2F, "elevator");
    g.node(5, 20.0, 0.0, LEVEL_2F, "walk");
    g.node(6, 25.0, 0.0, LEVEL_2F, "walk");
    g.node(7, 26.0, 0.0, LEVEL_2F, "walk");
    g.node(8, 30.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "paid_zone": true, "width_m": 3.0 }));
    g.edge(2, 3, json!({ "width_m": 2.0 })); // unpaid stub to elevator landing
    g.edge(3, 4, json!({ "connector": "elevator", "asset_id": "ev-1", "step_free": true, "width_m": 1.5 }));
    g.edge(1, 5, json!({ "paid_zone": true, "connector": "elevator", "asset_id": "ev-2", "step_free": true, "width_m": 1.5, "cost_m": 40.0 }));
    g.edge(4, 5, json!({ "width_m": 2.0 }));
    g.edge(5, 6, json!({ "paid_zone": true, "width_m": 3.0 }));
    g.edge(6, 7, json!({ "width_m": 2.0 }));
    g.edge(7, 8, json!({ "width_m": 3.0 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);
    let req = request(&pkg, 1, 8, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &route), ["ev-1"]);
    let guided = session.guide(&route, &Labels::default());
    let ev1_step = guided.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-1")).expect("ev-1 step");
    assert_eq!(pkg.graph().node_zone(guided.steps[ev1_step].from_node), 0);

    // Tap 1: detours back through the paid area onto `ev-2` instead of failing with `NoRoute`.
    let detour = expect_route(session.reroute_avoiding_step(&guided, ev1_step, &req, NOW_MS).unwrap());
    assert_step_free_route_is_safe(&pkg, &session, &detour);
    assert_eq!(assets_used(&pkg, &detour), ["ev-2"]);

    // Tap 2: blocking `ev-2` too yields `StepFreeBlockedByOutage` (never `NoRoute`).
    let guided2 = session.guide(&detour, &Labels::default());
    let ev2_step = guided2.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-2")).expect("ev-2 step");
    let blocked = expect_blocked(session.reroute_avoiding_step(&guided2, ev2_step, &req, NOW_MS).unwrap());
    assert!(!blocked.blocking_asset_ids.is_empty());
    assert!(blocked.blocking_asset_ids.iter().all(|id| id == "ev-1" || id == "ev-2"), "{:?}", blocked.blocking_asset_ids);

    // --- Strict same-zone invariant: a connected paid island never routes out through gates around an outage
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 5.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 5.0, 0.0, LEVEL_2F, "elevator");
    g.node(4, 10.0, 0.0, LEVEL_2F, "walk");
    g.node(11, 0.0, 10.0, LEVEL_1F, "walk");
    g.node(12, 10.0, 10.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "paid_zone": true, "width_m": 3.0 }));
    g.edge(2, 3, json!({ "paid_zone": true, "connector": "elevator", "asset_id": "ev-paid", "step_free": true, "width_m": 1.5 }));
    g.edge(3, 4, json!({ "paid_zone": true, "width_m": 3.0 }));
    g.edge(1, 11, json!({ "fare_gate": true, "asset_id": "gate-a", "width_m": 1.0 }));
    g.edge(11, 12, json!({ "connector": "elevator", "asset_id": "ev-unpaid", "step_free": true, "width_m": 1.5 }));
    g.edge(12, 4, json!({ "fare_gate": true, "asset_id": "gate-b", "width_m": 1.0 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);
    let req = request(&pkg, 1, 4, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &route), ["ev-paid"]);
    let guided = session.guide(&route, &Labels::default());
    let ev_step = guided.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-paid")).expect("ev-paid step");
    let blocked = expect_blocked(session.reroute_avoiding_step(&guided, ev_step, &req, NOW_MS).unwrap());
    assert_eq!(blocked.blocking_asset_ids, ["ev-paid"]);
}

// ------------------------------------------------------ Profile::Assisted

#[test]
fn assisted_avoids_stairs_via_escalator_or_elevator_and_falls_back_with_honest_eta() {
    use knz_core::testkit::{GraphAuthor, LEVEL_1F, LEVEL_2F};

    // Case 1: Short stairs vs slightly farther escalator; Fastest takes stairs,
    // Assisted avoids stairs (6.0x effort) and chooses the escalator with honest ETA.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 10.0, 0.0, LEVEL_2F, "walk");
    g.node(3, 35.0, 0.0, LEVEL_1F, "walk");
    g.node(4, 45.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "connector": "stairs", "step_free": false, "cost_m": 12.0, "asset_id": "st-short", "width_m": 2.0 }));
    g.edge(1, 3, json!({ "cost_m": 35.0, "width_m": 2.0 }));
    g.edge(3, 4, json!({ "connector": "escalator", "step_free": false, "one_way": true, "cost_m": 12.0, "asset_id": "esc-detour", "width_m": 1.0 }));
    g.edge(4, 2, json!({ "cost_m": 35.0, "width_m": 2.0 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);
    let model = pkg.graph().time_model();

    let fastest = expect_route(session.route(&request(&pkg, 1, 2, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &fastest), ["st-short"]);

    let assisted = expect_route(session.route(&request(&pkg, 1, 2, Profile::Assisted), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &assisted), ["esc-detour"]);
    assert_eq!(assisted.profile, Profile::Assisted);
    let expected_esc_s = 70.0 / f64::from(model.walk_mps) + 12.0 / f64::from(model.escalator_mps) + f64::from(model.escalator_boarding_s);
    assert!(close(assisted.duration_s, expected_esc_s), "got {} vs {expected_esc_s}", assisted.duration_s);

    // Case 2: Escalator out of service -> only stairs remain.
    // StepFree refuses (ADR-05), while Assisted falls back to stairs with honest physical ETA.
    session.block_asset("esc-detour").unwrap();
    match session.route(&request(&pkg, 1, 2, Profile::StepFree), NOW_MS).unwrap() {
        RouteOutcome::NoRoute(n) => assert_eq!(n.reason, NoRouteReason::StepFreeUnavailable),
        other => panic!("StepFree must refuse stairs-only graph, got {other:?}"),
    }
    let fallback = expect_route(session.route(&request(&pkg, 1, 2, Profile::Assisted), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &fallback), ["st-short"]);
    assert!(!fallback.step_free);
    let expected_stairs_s = 12.0 / f64::from(model.stairs_mps);
    assert!(close(fallback.duration_s, expected_stairs_s), "honest wall-clock ETA expected {expected_stairs_s}, got {}", fallback.duration_s);
}

#[test]
fn assisted_enforces_075m_default_width_admitting_078m_and_rejecting_060m() {
    use knz_core::testkit::{GraphAuthor, LEVEL_1F};

    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 10.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({ "width_m": 0.78 }));
    g.edge(2, 3, json!({ "width_m": 0.60 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);

    // 0.78 m passage: Assisted (0.75 m default) admits it; StepFree (0.80 m default) rejects it.
    let ok = expect_route(session.route(&request(&pkg, 1, 2, Profile::Assisted), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &ok), [1, 2]);
    match session.route(&request(&pkg, 1, 2, Profile::StepFree), NOW_MS).unwrap() {
        RouteOutcome::NoRoute(n) => assert_eq!(n.reason, NoRouteReason::StepFreeUnavailable),
        other => panic!("StepFree must reject 0.78 m passage, got {other:?}"),
    }

    // 0.60 m pinch: Assisted rejects it with ConstraintsUnsatisfiable; Fastest admits it.
    match session.route(&request(&pkg, 1, 3, Profile::Assisted), NOW_MS).unwrap() {
        RouteOutcome::NoRoute(n) => assert_eq!(n.reason, NoRouteReason::ConstraintsUnsatisfiable),
        other => panic!("Assisted must reject 0.60 m pinch, got {other:?}"),
    }
    let fastest = expect_route(session.route(&request(&pkg, 1, 3, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(node_ids(&pkg, &fastest), [1, 2, 3]);
}

#[test]
fn assisted_prefers_elevator_sooner_than_fastest_with_honest_wall_clock_eta() {
    use knz_core::testkit::{GraphAuthor, LEVEL_1F, LEVEL_2F};

    // Elevator: 5 m ride + 30 s wait = 35 s wall-clock.
    //   Fastest objective:  5 + 30       = 35.0
    //   Assisted objective: 5 + 30 * 0.7 = 26.0
    // Uphill ramp: 28 m at 1.0 m/s = 28 s wall-clock, 1.10x uphill effort -> 30.8 objective.
    // Fastest picks ramp (30.8 < 35.0); Assisted picks elevator (26.0 < 30.8) and still reports 35.0 s ETA.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(2, 0.0, 0.0, LEVEL_2F, "elevator");
    g.edge(1, 2, json!({ "connector": "elevator", "step_free": true, "cost_m": 5.0, "asset_id": "ev-fast", "width_m": 1.1 }));
    g.edge(1, 2, json!({ "connector": "ramp", "step_free": true, "cost_m": 28.0, "asset_id": "ramp-up", "width_m": 1.5 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);

    let fastest = expect_route(session.route(&request(&pkg, 1, 2, Profile::Fastest), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &fastest), ["ramp-up"]);
    assert!(close(fastest.duration_s, 28.0));

    let assisted = expect_route(session.route(&request(&pkg, 1, 2, Profile::Assisted), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &assisted), ["ev-fast"]);
    assert!(close(assisted.duration_s, 35.0), "expected honest 35.0 s wall-clock ETA, got {}", assisted.duration_s);
    assert!(close(f64::from(assisted.hops[0].duration_s), 35.0));
}

// ------------------------------------ PR-NAV1: split xy+z heuristic & elevator dwell

#[test]
fn multi_floor_elevator_dwell_prefers_express_shaft_over_all_stop_shaft() {
    use knz_core::testkit::{GraphAuthor, LEVEL_1F, LEVEL_2F, LEVEL_B1};
    const LEVEL_3F: (&str, f64) = ("level-3f", 10.0);

    // 4-floor station (B1F -> 1F -> 2F -> 3F, total rise = 15 m):
    // - `ev-local` stops at every intermediate floor (B1F -> 1F -> 2F -> 3F: 2 intermediate stops = +12 s dwell).
    // - `ev-express` runs non-stop B1F -> 3F (0 intermediate stops, same 15 m vertical travel, slightly longer 2 m approach).
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_B1, "walk");
    g.node(2, 0.0, 0.0, LEVEL_3F, "walk");

    // Local shaft: 10 (B1F) -> 11 (1F) -> 12 (2F) -> 13 (3F)
    g.node(10, 5.0, 0.0, LEVEL_B1, "elevator");
    g.node(11, 5.0, 0.0, LEVEL_1F, "elevator");
    g.node(12, 5.0, 0.0, LEVEL_2F, "elevator");
    g.node(13, 5.0, 0.0, LEVEL_3F, "elevator");
    g.edge(1, 10, json!({ "cost_m": 5.0 }));
    g.edge(10, 11, json!({ "connector": "elevator", "step_free": true, "cost_m": 5.0, "asset_id": "ev-local" }));
    g.edge(11, 12, json!({ "connector": "elevator", "step_free": true, "cost_m": 5.0, "asset_id": "ev-local" }));
    g.edge(12, 13, json!({ "connector": "elevator", "step_free": true, "cost_m": 5.0, "asset_id": "ev-local" }));
    g.edge(13, 2, json!({ "cost_m": 5.0 }));

    // Express shaft: 20 (B1F) -> 23 (3F)
    g.node(20, -7.0, 0.0, LEVEL_B1, "elevator");
    g.node(23, -7.0, 0.0, LEVEL_3F, "elevator");
    g.edge(1, 20, json!({ "cost_m": 7.0 }));
    g.edge(20, 23, json!({ "connector": "elevator", "step_free": true, "cost_m": 15.0, "asset_id": "ev-express" }));
    g.edge(23, 2, json!({ "cost_m": 7.0 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.manifest["floors"].as_array_mut().unwrap().push(json!({
        "level_id": LEVEL_3F.0, "ordinal": 2, "short_name": "3F",
        "name": { "ja": "3F", "en": "3F" }, "z_m": LEVEL_3F.1, "glb_path": "3d/floors/2f.glb"
    }));
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let mut session = fresh_session_for(&pkg);
    let model = *pkg.graph().time_model();

    // Express shaft (14 m walk + 15 s ride + 30 s wait = 56.2 s) beats local shaft
    // (10 m walk + 15 s ride + 30 s wait + 2 * 6 s dwell = 65.0 s)!
    for profile in [Profile::Fastest, Profile::StepFree, Profile::Assisted] {
        let route = expect_route(session.route(&request(&pkg, 1, 2, profile), NOW_MS).unwrap());
        assert_eq!(assets_used(&pkg, &route), ["ev-express"], "{profile:?} should choose express over all-stop");
        let expected_express = 14.0 / f64::from(model.walk_mps) + 15.0 / f64::from(model.elevator_mps) + f64::from(model.elevator_overhead_s);
        assert!(close(route.duration_s, expected_express), "{profile:?}: got {} vs {expected_express}", route.duration_s);
    }

    // With express out of service, local shaft pays 1 wait + 2 intermediate dwells (NOT 3 waits!).
    session.block_asset("ev-express").unwrap();
    let local = expect_route(session.route(&request(&pkg, 1, 2, Profile::StepFree), NOW_MS).unwrap());
    assert_eq!(assets_used(&pkg, &local), ["ev-local"]);
    let expected_local = 10.0 / f64::from(model.walk_mps)
        + 15.0 / f64::from(model.elevator_mps)
        + f64::from(model.elevator_overhead_s)
        + 2.0 * f64::from(INTERMEDIATE_ELEVATOR_DWELL_S);
    assert!(close(local.duration_s, expected_local), "local got {} vs {expected_local}", local.duration_s);
    let hop_s: Vec<f64> = local.hops.iter().map(|h| f64::from(h.duration_s)).collect();
    assert!(close(hop_s[1], 5.0 + 30.0) && close(hop_s[2], 5.0 + 6.0) && close(hop_s[3], 5.0 + 6.0), "hops: {hop_s:?}");

    // Custom TimeModel with `elevator_overhead_s = 3.0 < INTERMEDIATE_ELEVATOR_DWELL_S`:
    // dwell is capped at `board_s` (3.0 s), never exceeding a fresh boarding wait!
    let mut opts = OpenOptions::default();
    opts.time_model.elevator_overhead_s = 3.0;
    let custom_pkg = Arc::new(LoadedPackage::from_bytes(fixture.build().into(), &opts).unwrap());
    let mut custom_session = fresh_session_for(&custom_pkg);
    custom_session.block_asset("ev-express").unwrap();
    let custom_local = expect_route(custom_session.route(&request(&custom_pkg, 1, 2, Profile::StepFree), NOW_MS).unwrap());
    let expected_capped = 10.0 / f64::from(opts.time_model.walk_mps) + 15.0 + 3.0 + 2.0 * 3.0;
    assert!(close(custom_local.duration_s, expected_capped), "capped dwell got {} vs {expected_capped}", custom_local.duration_s);
}

#[test]
fn split_xy_z_heuristic_strictly_stronger_than_3d_euclidean_on_multi_level_station() {
    use knz_core::testkit::{GraphAuthor, LEVEL_1F, LEVEL_2F, LEVEL_B1};

    // Multi-level station with a fast flat moving walkway (1.9 m/s -> 0.526 s/m),
    // regular corridors (1.25 m/s -> 0.80 s/m), vertical elevator (1.0 s/m), and diagonal stairs.
    // A single 3D Euclidean scalar gets compressed by the moving walkway to ~0.526 s/m everywhere,
    // whereas the split `(h_xy, h_z)` bound preserves `h_z ≈ 1.0 s/m` on vertical displacement!
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_B1, "walk");
    g.node(2, 40.0, 0.0, LEVEL_B1, "elevator");
    g.node(3, 40.0, 0.0, LEVEL_1F, "elevator");
    g.node(4, 40.0, 0.0, LEVEL_2F, "elevator");
    g.node(5, 80.0, 0.0, LEVEL_2F, "walk");
    g.node(6, 15.0, 0.0, LEVEL_1F, "walk");

    g.edge(1, 2, json!({ "connector": "moving_walkway", "step_free": true, "cost_m": 40.0, "asset_id": "mw-1" }));
    g.edge(2, 3, json!({ "connector": "elevator", "step_free": true, "cost_m": 5.0, "asset_id": "ev-1" }));
    g.edge(3, 4, json!({ "connector": "elevator", "step_free": true, "cost_m": 5.0, "asset_id": "ev-1" }));
    g.edge(4, 5, json!({ "cost_m": 40.0 }));
    g.edge(1, 6, json!({ "connector": "stairs", "step_free": false, "cost_m": 16.0, "asset_id": "st-1" }));
    g.edge(6, 3, json!({ "cost_m": 25.0 }));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    let pkg = open(&fixture);
    let graph = pkg.graph();

    let (h_time_xy, h_time_z) = graph.heuristic_rates_time();
    let (h_len_xy, h_len_z) = graph.heuristic_rates_len();

    // Compute what the legacy 3D Euclidean scalar lower bound would have been on this graph.
    let mut legacy_time = f64::INFINITY;
    let mut legacy_len = f64::INFINITY;
    for e in graph.edges() {
        let (a, b) = (graph.node_xyz(e.from), graph.node_xyz(e.to));
        let dist3 = ((f64::from(b[0] - a[0])).powi(2) + (f64::from(b[1] - a[1])).powi(2) + (f64::from(b[2] - a[2])).powi(2)).sqrt();
        if dist3 > 1e-6 {
            legacy_len = legacy_len.min(f64::from(e.cost_m) / dist3);
            let min_effort = f64::from(e.time_s - e.boarding_s) * if e.connector == Some(ConnectorKind::Stairs) { 1.22 } else { 1.0 };
            legacy_time = legacy_time.min(min_effort / dist3);
        }
    }
    assert!(h_time_z > legacy_time * 1.5, "split h_time_z ({h_time_z}) must strictly beat legacy 3D scalar ({legacy_time})");
    assert!(h_len_xy > 0.99 && h_len_z > 0.0, "split len rates should both be positive: ({h_len_xy}, {h_len_z})");

    // On the B1F -> 2F multi-level query (1 -> 5: dxy = 80 m, dz = 10 m):
    let (p1, p5) = (graph.node_xyz(node(&pkg, 1)), graph.node_xyz(node(&pkg, 5)));
    let dxy = ((f64::from(p5[0] - p1[0])).powi(2) + (f64::from(p5[1] - p1[1])).powi(2)).sqrt();
    let dz = f64::from(p5[2] - p1[2]).abs();
    let d3 = (dxy * dxy + dz * dz).sqrt();
    let split_h_time = h_time_xy * dxy + h_time_z * dz;
    let legacy_h_time = legacy_time * d3;
    assert!(split_h_time > legacy_h_time + 9.0, "split time bound ({split_h_time:.2}) must strictly dominate 3D Euclidean ({legacy_h_time:.2})");
    let split_h_len = h_len_xy * dxy + h_len_z * dz;
    let legacy_h_len = legacy_len * d3;
    assert!(split_h_len > legacy_h_len, "split len bound ({split_h_len:.2}) must strictly dominate 3D Euclidean ({legacy_h_len:.2})");

    // Verify exact A* vs independent Reference Dijkstra match across all 4 profiles & all pairs.
    let session = fresh_session_for(&pkg);
    let no_mult = HashMap::new();
    let reference = Reference { pkg: &pkg, mask: session.mask(), multiplier: &no_mult };
    let mut scratch = RouteScratch::new();
    for profile in [Profile::Shortest, Profile::Fastest, Profile::StepFree, Profile::Assisted] {
        for from in 0..graph.node_count() as NodeIdx {
            for to in 0..graph.node_count() as NodeIdx {
                let req = RouteRequest::new(from, to, profile);
                let out = plan(&pkg, session.mask(), &mut scratch, &req, NOW_MS).unwrap();
                match (out.route(), reference.best_cost(&req)) {
                    (Some(route), Some(best)) => assert!(close(reference.cost_of(&req, route), best), "{profile:?} {from}->{to}"),
                    (None, None) => {}
                    (a, b) => panic!("mismatch for {profile:?} {from}->{to}: {a:?} vs {b:?}"),
                }
            }
        }
    }
}
