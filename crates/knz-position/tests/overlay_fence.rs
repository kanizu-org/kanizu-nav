//! Live overlay (blocked and reversed connectors), fencing, determinism,
//! input ordering, and a mega-hub sized graph.

use knz_core::routing::graph::ConnectorKind;
use knz_core::routing::overlay::{GraphOverlayMask, Overlay};
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::LoadedPackage;
use knz_position::sim::{self, corridor_a, corridor_b, landing, replay, Scenario, ScenarioBuilder, SimConfig};
use knz_position::sim::{ESC_1F_2F_UP, EV_SUB, STAIRS_B1_1F};
use knz_position::topology::Topology;
use knz_position::{BaroSample, EngineConfig, PdrStep, PositionEngine};

const B1F: usize = 1;
const F1: usize = 2;
const F2: usize = 3;

/// Walks to the small elevator, waits, then gives up and takes the stairs.
fn elevator_then_stairs(pkg: &LoadedPackage) -> Scenario {
    let mut b = ScenarioBuilder::new(pkg, SimConfig { seed: 11, ..SimConfig::default() }, sim::node(pkg, corridor_a(B1F, 6)));
    b.wait(4_000);
    b.walk_ids(&[corridor_a(B1F, 7), corridor_a(B1F, 8), landing(B1F, EV_SUB)]).wait(15_000);
    b.walk_ids(&[corridor_a(B1F, 8), corridor_a(B1F, 9), landing(B1F, STAIRS_B1_1F), landing(F1, STAIRS_B1_1F)]);
    b.walk_ids(&[corridor_b(F1, 9), corridor_b(F1, 10), corridor_b(F1, 11)]);
    b.wait(8_000);
    let end = b.now_ms();
    b.trains(3_000, end, 8_000);
    b.finish()
}

fn states_on_asset(engine: &PositionEngine, asset: &str) -> usize {
    let graph = engine.package().graph();
    let Some(asset) = graph.resolve_asset(asset) else { return 0 };
    engine.hmm().hypotheses().iter().filter(|h| graph.edge(h.edge).asset == asset).count()
}

/// Takes the small elevator up instead.
fn elevator_ride(pkg: &LoadedPackage) -> Scenario {
    let mut b = ScenarioBuilder::new(pkg, SimConfig { seed: 12, ..SimConfig::default() }, sim::node(pkg, corridor_a(B1F, 6)));
    b.wait(4_000);
    b.walk_ids(&[corridor_a(B1F, 7), corridor_a(B1F, 8), landing(B1F, EV_SUB)]).wait(6_000);
    b.ride_id(landing(F1, EV_SUB), ConnectorKind::Elevator);
    b.walk_ids(&[corridor_a(F1, 8), corridor_a(F1, 7)]);
    b.wait(8_000);
    let end = b.now_ms();
    b.trains(3_000, end, 8_000);
    b.finish()
}

#[test]
fn a_blocked_elevator_is_never_ridden() {
    let pkg = sim::load(&sim::synthetic_station());
    let f1 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0)));
    for (blocked, scenario) in [(true, elevator_then_stairs(&pkg)), (false, elevator_ride(&pkg))] {
        let mut mask = GraphOverlayMask::new(pkg.graph());
        if blocked {
            assert!(mask.block_asset(pkg.graph(), "ev-sub").is_some());
        }
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut on_elevator = 0usize;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |e, est| {
                on_elevator += states_on_asset(e, "ev-sub");
                assert_eq!(est.fence.overlay_revision, mask.revision());
            },
        );
        eprintln!("blocked={blocked}: states on ev-sub {on_elevator}, {m:?}");
        assert_eq!(m.false_floor_jumps, 0);
        assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![f1]);
        assert!(m.transition_latency_ms.iter().all(|&l| l <= 6_000), "{:?}", m.transition_latency_ms);
        if blocked {
            assert_eq!(on_elevator, 0, "a blocked elevator carries no hypothesis, even while the traveller waits at its door");
        } else {
            assert!(on_elevator > 0, "the open elevator carried the ride");
        }
    }
}

#[test]
fn a_reversed_escalator_is_ridden_the_way_it_now_runs() {
    let pkg = sim::load(&sim::synthetic_station());
    let mut mask = GraphOverlayMask::new(pkg.graph());
    let overlay = Overlay::parse(br#"{ "directions": [{ "asset_id": "esc-up", "direction": "reverse" }] }"#).unwrap();
    mask.apply_server(pkg.graph(), pkg.levels(), &overlay);
    let esc = pkg.graph().resolve_asset("esc-up").unwrap();
    assert!(mask.is_flipped(esc));

    // Down the normally-up escalator.
    let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed: 5, ..SimConfig::default() }, sim::node(&pkg, corridor_b(F2, 5)));
    b.wait(5_000);
    b.walk_ids(&[corridor_b(F2, 4), corridor_b(F2, 3), landing(F2, ESC_1F_2F_UP)]);
    b.ride_id(landing(F1, ESC_1F_2F_UP), ConnectorKind::Escalator);
    b.walk_ids(&[corridor_a(F1, 3), corridor_a(F1, 2), corridor_a(F1, 1)]);
    b.wait(8_000);
    let scenario = b.finish();
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut rode_it = false;
    let m = replay(&mut engine, &mask, &scenario, 500, |w| w(), |e, _| rode_it |= states_on_asset(e, "esc-up") > 0);
    assert_eq!(m.false_floor_jumps, 0, "{:?}", m.floor_trace);
    assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0)))]);
    assert!(m.transition_latency_ms.iter().all(|&l| l <= 6_000), "{:?}", m.transition_latency_ms);
    assert!(rode_it, "the reversed escalator carried the descent");
}

#[test]
fn every_estimate_is_fenced_and_sequenced() {
    let pkg = sim::load(&sim::synthetic_station());
    let mut mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let first = engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 2)), 0);
    assert_eq!(first.fence.package_generation, pkg.generation());
    assert_eq!(first.fence.overlay_revision, mask.revision());

    let mut seq = first.seq;
    let mut revision = mask.revision();
    for k in 1..=40i64 {
        if k == 20 {
            mask.block_asset(pkg.graph(), "ev-sub").unwrap();
            assert!(mask.revision() > revision);
            revision = mask.revision();
        }
        let estimate = if k % 2 == 0 {
            engine.on_step(&mask, PdrStep { timestamp_ms: k * 500, step_length_m: 0.7, heading_deg: 90.0, heading_accuracy_deg: 15.0 })
        } else {
            engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 500, pressure_hpa: 1_008.0 })
        }
        .unwrap();
        assert!(estimate.seq > seq, "sequence numbers only grow");
        assert_eq!(estimate.fence.overlay_revision, revision);
        seq = estimate.seq;
    }
}

#[test]
fn replays_are_deterministic() {
    let pkg = sim::load(&sim::synthetic_station());
    let scenario = elevator_then_stairs(&pkg);
    let run = || {
        let mask = GraphOverlayMask::new(pkg.graph());
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut trace = Vec::new();
        replay(&mut engine, &mask, &scenario, 500, |w| w(), |_, e| trace.push(serde_json::to_string(e).unwrap()));
        trace
    };
    let (a, b) = (run(), run());
    assert!(!a.is_empty());
    assert_eq!(a, b);
}

#[test]
fn stale_inputs_are_dropped_not_rewound() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 2)), 10_000);
    let before = engine.on_step(&mask, PdrStep { timestamp_ms: 10_500, step_length_m: 0.7, heading_deg: 90.0, heading_accuracy_deg: 10.0 }).unwrap();
    // Two seconds late: beyond the reorder tolerance.
    let stale = engine.on_step(&mask, PdrStep { timestamp_ms: 8_500, step_length_m: 5.0, heading_deg: 270.0, heading_accuracy_deg: 10.0 }).unwrap();
    assert_eq!(stale.xyz, before.xyz);
    assert_eq!(engine.stats().dropped_out_of_order, 1);
    // Slightly late (within tolerance) is still used.
    let late = engine.on_step(&mask, PdrStep { timestamp_ms: 10_200, step_length_m: 0.7, heading_deg: 90.0, heading_accuracy_deg: 10.0 }).unwrap();
    assert!(late.seq > before.seq && late.xyz[0] > before.xyz[0]);
    // After a reset a new timeline may start anywhere, even earlier.
    engine.reset();
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 2)), 0);
    let restarted = engine.on_step(&mask, PdrStep { timestamp_ms: 500, step_length_m: 0.7, heading_deg: 90.0, heading_accuracy_deg: 10.0 }).unwrap();
    assert!(restarted.seq > late.seq && restarted.timestamp_ms == 500, "{restarted:?}");
    // Garbage is ignored.
    assert!(engine.on_step(&mask, PdrStep { timestamp_ms: 11_000, step_length_m: f32::NAN, heading_deg: 0.0, heading_accuracy_deg: 10.0 }).is_some());
    assert!(engine.on_barometer(&mask, BaroSample { timestamp_ms: 11_100, pressure_hpa: f32::INFINITY }).is_some());
}

/// ~10 000 nodes on five storeys: correctness and the per-tick budget.
#[test]
fn mega_hub_multi_storey_walk() {
    let fixture = knz_core::testkit::random_station(7, 5, 45, 45);
    let pkg = sim::load(&fixture);
    assert!(pkg.graph().node_count() >= 10_000, "{}", pkg.graph().node_count());
    let id = |storey: u32, col: u32, row: u32| (storey * 10_000 + row * 100 + col) * 2 + 1;
    let mut session = NavSession::new(pkg.clone());
    let topo = Topology::build(pkg.graph(), pkg.levels());
    let mut picked = None;
    'search: for (a, b) in [(5, 40), (10, 30), (20, 22), (3, 41)] {
        let (Some(from), Some(to)) = (pkg.graph().node_index(id(0, a, a)), pkg.graph().node_index(id(3, b, b))) else { continue };
        if let Ok(RouteOutcome::Route(route)) = session.route(&RouteRequest::new(from, to, Profile::Fastest), 0) {
            picked = Some(route);
            break 'search;
        }
    }
    let route = picked.expect("a cross-storey route");
    let scenario = sim::route_walk(&pkg, &topo, &route, SimConfig { seed: 7, ..SimConfig::default() }, 6_000, 9_000);

    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut ticks_us: Vec<u128> = Vec::new();
    let m = replay(
        &mut engine,
        &mask,
        &scenario,
        500,
        |work| {
            let start = std::time::Instant::now();
            let out = work();
            ticks_us.push(start.elapsed().as_micros());
            out
        },
        |_, _| {},
    );
    ticks_us.sort_unstable();
    let p95 = ticks_us[ticks_us.len() * 95 / 100];
    eprintln!("mega hub: {} nodes, {} ticks, p95 {p95} µs, max {} µs, {m:?}", pkg.graph().node_count(), ticks_us.len(), ticks_us.last().unwrap());
    assert_eq!(m.false_floor_jumps, 0, "{:?}", m.floor_trace);
    assert_eq!(m.missed_transitions, 0);
    assert!(m.floor_accuracy > 0.9, "{}", m.floor_accuracy);
    if !cfg!(debug_assertions) {
        assert!(p95 < 5_000, "p95 tick {p95} µs");
    }
}
