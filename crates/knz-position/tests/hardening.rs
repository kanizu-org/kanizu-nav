//! Closed connectors under every canonical form, hostile timestamps and
//! sensor values, cross-sensor input ordering, stale barometer calibration,
//! and scrubbing along long edges.

use std::sync::Arc;

use knz_core::guidance::Labels;
use knz_core::routing::graph::{Graph, NodeIdx};
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::LoadedPackage;
use knz_position::baro::pressure_at_height;
use knz_position::hmm::{Ctx, Hmm, HmmConfig};
use knz_position::radio::{to_lon_lat, RttAccessPoint, RttRange, RttScan};
use knz_position::sim::{self, corridor_a, landing, EV_SUB, STAIRS_B1_1F};
use knz_position::topology::{EdgeGate, Motion, Topology};
use knz_position::{
    AnchorRegistry, AnchorSpec, BaroSample, EngineConfig, PdrStep, PositionEngine, PositionEstimate, RadioObservation, RadioSource, ScrubTarget, Tier,
};
use serde_json::Value;

const B1F: usize = 1;
const F1: usize = 2;
const F2: usize = 3;

fn setup() -> (Arc<LoadedPackage>, GraphOverlayMask, PositionEngine) {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    (pkg, mask, engine)
}

fn assert_finite(estimate: &PositionEstimate) {
    assert!(estimate.accuracy_m.is_finite(), "{estimate:?}");
    assert!(estimate.xyz.iter().all(|v| v.is_finite()) && estimate.lon_lat.iter().all(|v| v.is_finite()), "{estimate:?}");
    assert!(estimate.floor_confidence.is_finite() && estimate.heading_deg.is_none_or(f32::is_finite), "{estimate:?}");
    if let Some(baro) = estimate.baro {
        assert!(baro.raw_hpa.is_finite() && baro.filtered_hpa.is_finite() && baro.altitude_m.is_none_or(f32::is_finite), "{baro:?}");
    }
    let json = serde_json::to_value(estimate).unwrap();
    assert!(json["accuracy_m"].is_number(), "{json}");
}

// --- Closed connectors ----------------------------------------------------------

/// The synthetic station with the edges of `assets` listed first, so each
/// connector is the first edge incident to its landings.
fn connectors_first(assets: &[&str]) -> Arc<LoadedPackage> {
    let mut fixture = sim::synthetic_station();
    let edges = fixture.graph["edges"].as_array_mut().unwrap();
    let (mut first, rest): (Vec<Value>, Vec<Value>) = edges.drain(..).partition(|e| assets.iter().any(|a| e["asset_id"] == *a));
    first.extend(rest);
    *edges = first;
    sim::load(&fixture)
}

fn on_assets(pkg: &LoadedPackage, hmm: &Hmm, assets: &[&str]) -> usize {
    let graph = pkg.graph();
    let assets: Vec<_> = assets.iter().filter_map(|a| graph.resolve_asset(a)).collect();
    hmm.hypotheses().iter().filter(|h| assets.contains(&graph.edge(h.edge).asset)).count()
}

#[test]
fn a_closed_connector_that_names_its_landing_is_never_taken() {
    let closed = ["stairs-east", "ev-sub"];
    let pkg = connectors_first(&closed);
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    for (asset, landing_id) in [("stairs-east", landing(B1F, STAIRS_B1_1F)), ("ev-sub", landing(B1F, EV_SUB))] {
        let first = topo.incident(sim::node(&pkg, landing_id))[0].0;
        assert_eq!(graph.edge(first).asset, graph.resolve_asset(asset).unwrap(), "{asset} is the landing's first edge");
    }
    let mut mask = GraphOverlayMask::new(graph);
    for asset in closed {
        assert!(mask.block_asset(graph, asset).is_some());
    }
    let b1f = sim::group_of(&pkg, sim::node(&pkg, corridor_a(B1F, 0)));
    let ambient = 1_000.0f32;
    let up = pressure_at_height(ambient, 5.5);

    for start in [landing(B1F, STAIRS_B1_1F), landing(B1F, EV_SUB)] {
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        for k in 0..20 {
            engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: ambient });
        }
        engine.pin_node(&mask, sim::node(&pkg, start), 2_000);
        assert_eq!(on_assets(&pkg, engine.hmm(), &closed), 0, "the fix itself sits on a closed connector");
        // The traveller insists on going up: north up the flight, the barometer climbing a storey.
        let mut t = 2_000;
        for k in 0..60i64 {
            t += 100;
            let p = ambient + (up - ambient) * (k as f32 / 40.0).min(1.0);
            engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
            if k % 5 == 0 {
                engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 20.0));
            }
            assert_eq!(on_assets(&pkg, engine.hmm(), &closed), 0, "start {start}, t {t}: a closed connector carries a hypothesis");
            let gate = gate_for(graph, &mask);
            let c = Ctx { graph, topo: &topo, gate: &gate };
            assert!(engine.hmm().hypotheses().iter().all(|h| c.group(h.edge, h.t) == b1f), "start {start}, t {t}: left B1F");
        }
        assert_eq!(engine.locked_floor(), Some(b1f));
    }
}

fn gate_for(graph: &Graph, mask: &GraphOverlayMask) -> EdgeGate {
    let mut gate = EdgeGate::default();
    gate.sync(graph, mask);
    gate
}

#[test]
fn a_flight_closed_under_a_climbing_traveller_is_not_finished() {
    let pkg = sim::load(&sim::synthetic_station());
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    let mut mask = GraphOverlayMask::new(graph);
    // The other way up from B1F is closed throughout.
    mask.block_asset(graph, "ev-sub").unwrap();
    let mut gate = gate_for(graph, &mask);
    let stairs = graph.resolve_asset("stairs-east").unwrap();
    let foot = sim::node(&pkg, landing(B1F, STAIRS_B1_1F));
    let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
    assert!(hmm.reset_to(ctx_of(graph, &topo, &gate), &[(foot, 0.0)]));

    // A little over two metres up: states branch onto the flight, part way up.
    hmm.altitude(ctx_of(graph, &topo, &gate), -3.2, 1.2, true);
    let on_flight =
        |hmm: &Hmm| hmm.hypotheses().iter().filter(|h| graph.edge(h.edge).asset == stairs && h.t > 1e-4 && h.t < 1.0 - 1e-4).map(|h| h.t).collect::<Vec<f32>>();
    let climbing = on_flight(&hmm);
    assert!(!climbing.is_empty(), "the barometer put the traveller on the flight");
    let highest = climbing.iter().copied().fold(0.0, f32::max);
    assert!(highest < 0.5, "{climbing:?}");
    let foot_edge = graph.edge(hmm.hypotheses().iter().find(|h| graph.edge(h.edge).asset == stairs).unwrap().edge);
    assert_eq!(foot_edge.from, foot, "the flight runs up from B1F");

    // The flight closes. Neither the barometer nor steps carry anyone up it.
    mask.block_asset(graph, "stairs-east").unwrap();
    gate.sync(graph, &mask);
    let f1 = sim::group_of(&pkg, sim::node(&pkg, landing(F1, STAIRS_B1_1F)));
    for k in 0..30 {
        if k % 2 == 0 {
            hmm.altitude(ctx_of(graph, &topo, &gate), 0.0, 1.2, true);
        } else {
            hmm.step(ctx_of(graph, &topo, &gate), 0.7, 0.0, 15.0);
        }
        assert!(!hmm.is_empty());
        assert!(on_flight(&hmm).iter().all(|&t| t <= highest + 1e-4), "update {k}: moved up a closed flight {:?}", on_flight(&hmm));
        assert!(hmm.hypotheses().iter().all(|h| ctx_of(graph, &topo, &gate).group(h.edge, h.t) != f1), "update {k}: crossed a closed flight to 1F");
    }
}

fn ctx_of<'a>(graph: &'a Graph, topo: &'a Topology, gate: &'a EdgeGate) -> Ctx<'a> {
    Ctx { graph, topo, gate }
}

// --- Hostile timestamps and sensor values ------------------------------------------

#[test]
fn extreme_timestamps_neither_panic_nor_wedge() {
    let (pkg, mask, mut engine) = setup();
    let start = sim::node(&pkg, corridor_a(B1F, 3));
    let [lon, lat] = to_lon_lat(&pkg, 30.0, 0.0);
    let radio = |timestamp_ms| RadioObservation {
        timestamp_ms,
        lon,
        lat,
        level_id: Some(sim::LEVEL_B1F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 3.0,
        source: RadioSource::BleBeacon,
    };
    let step = |timestamp_ms| PdrStep::simple(timestamp_ms, 0.7, 90.0, 20.0);
    for times in [[i64::MIN, i64::MIN + 100], [i64::MAX - 10, i64::MAX], [i64::MIN, i64::MAX], [i64::MAX, i64::MIN]] {
        engine.reset();
        let mut last = engine.pin_node(&mask, start, times[0]);
        for &t in &times {
            for estimate in [
                engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: 1_000.0 }),
                engine.on_step(&mask, step(t)),
                engine.on_radio(&mask, &radio(t)),
            ]
            .into_iter()
            .flatten()
            {
                assert_finite(&estimate);
                assert!(estimate.seq >= last.seq);
                last = estimate;
            }
        }
        assert!(!engine.hmm().is_empty(), "{times:?}");
    }
}

#[test]
fn faulty_pressures_never_reach_the_estimate() {
    let (pkg, mask, mut engine) = setup();
    for k in 0..20 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: 1_000.0 });
    }
    let mut last_seq = engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 2_000).seq;
    for (k, bad) in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e9, f32::MAX].into_iter().enumerate() {
        let t = 2_100 + 100 * k as i64;
        let estimate = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: bad }).expect("the beam survives");
        assert_eq!(estimate.seq, last_seq, "{bad} hPa produced an estimate");
        assert_finite(&estimate);
        assert!(!engine.hmm().is_empty());
        // Nor does it calibrate a scanned sign.
        let (_, scanned) = engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B1F, 4)), t, Some(bad)).unwrap();
        assert_finite(&scanned);
        let altitude = scanned.baro.and_then(|b| b.altitude_m).expect("calibrated on the live filter");
        assert!((altitude + 5.5).abs() < 0.1, "{bad} hPa calibrated the sign: {altitude}");
        last_seq = scanned.seq;
    }
    // A faulty sample with a far-future timestamp does not wedge the input clock.
    engine.on_barometer(&mask, BaroSample { timestamp_ms: i64::MAX, pressure_hpa: f32::NAN });
    let live = engine.on_barometer(&mask, BaroSample { timestamp_ms: 4_000, pressure_hpa: 1_000.0 }).unwrap();
    assert_eq!(live.timestamp_ms, 4_000);
}

#[test]
fn malformed_steps_and_radio_fixes_change_nothing() {
    let (pkg, mask, mut engine) = setup();
    let pinned = engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 1_000);
    let walked = engine.on_step(&mask, PdrStep::simple(1_100, 0.7, 90.0, 20.0)).unwrap();
    assert!(walked.seq > pinned.seq);
    let before = (engine.stats(), walked.heading_deg);
    for length in [0.0, -0.5, f32::NAN, f32::INFINITY] {
        let estimate = engine.on_step(&mask, PdrStep::simple(1_200, length, 270.0, 20.0)).unwrap();
        assert_eq!((estimate.seq, estimate.heading_deg), (walked.seq, walked.heading_deg), "a {length} m step moved the estimate");
    }
    let [lon, lat] = to_lon_lat(&pkg, 30.0, 0.0);
    for accuracy_m in [-1.0, f32::NAN, f32::INFINITY, 2e38, 1e6] {
        let observation = RadioObservation {
            timestamp_ms: 1_300,
            lon,
            lat,
            level_id: Some(sim::LEVEL_B1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m,
            source: RadioSource::WifiRtt,
        };
        let estimate = engine.on_radio(&mask, &observation).unwrap();
        assert_eq!(estimate.seq, walked.seq, "a fix claiming {accuracy_m} m was fused");
    }
    assert_eq!((engine.stats(), engine.estimate().unwrap().heading_deg), before);

    // Ranges no radio could measure decode to nothing.
    let aps: Vec<RttAccessPoint> = [(0.0f32, -3.0f32), (60.0, -3.0), (30.0, 23.0)]
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let [lon, lat] = to_lon_lat(&pkg, x, y);
            RttAccessPoint { id: format!("ap-{i}"), lon, lat, level_id: sim::LEVEL_B1F.0.into() }
        })
        .collect();
    engine.set_rtt_access_points(&aps);
    let ranges = [(f32::NAN, 1.0), (f32::INFINITY, 1.0), (1e30, 1.0), (-4.0, 1.0)]
        .iter()
        .enumerate()
        .map(|(i, &(range_m, range_std_m))| RttRange { id: format!("ap-{}", i % 3), range_m, range_std_m })
        .chain([
            RttRange { id: "ap-0".into(), range_m: 20.0, range_std_m: f32::NAN },
            RttRange { id: "ap-1".into(), range_m: 20.0, range_std_m: f32::INFINITY },
        ])
        .collect();
    assert!(engine.on_rtt_scan(&mask, &RttScan { timestamp_ms: 1_400, ranges }).is_none());
    assert_eq!(engine.estimate().unwrap().seq, walked.seq);
}

#[test]
fn non_finite_anchor_registrations_are_refused_or_cleaned() {
    let (pkg, mask, mut engine) = setup();
    engine.set_anchor_registry(AnchorRegistry::new(vec![
        AnchorSpec { anchor_id: "QR-nan".into(), lon: Some(f64::NAN), lat: Some(0.0), level_id: Some(sim::LEVEL_1F.0.into()), ..AnchorSpec::default() },
        AnchorSpec { anchor_id: "QR-inf".into(), lon: Some(0.0), lat: Some(f64::INFINITY), level_id: Some(sim::LEVEL_1F.0.into()), ..AnchorSpec::default() },
        AnchorSpec { anchor_id: "QR-west".into(), node_id: Some(corridor_a(F1, 2)), facing_deg: Some(-90.0), ..AnchorSpec::default() },
        AnchorSpec { anchor_id: "QR-lost".into(), node_id: Some(corridor_a(F1, 2)), facing_deg: Some(f32::NAN), ..AnchorSpec::default() },
    ]));
    for bad in ["QR-nan", "QR-inf"] {
        assert_eq!(engine.scan_anchor(&mask, bad, 10, None).unwrap_err().code(), "invalid_request", "{bad}");
    }
    let (resolved, estimate) = engine.scan_anchor(&mask, "QR-west", 20, None).unwrap();
    assert_eq!((resolved.facing_deg, estimate.heading_deg), (Some(270.0), Some(270.0)));
    let (resolved, estimate) = engine.scan_anchor(&mask, "QR-lost", 30, None).unwrap();
    assert_eq!(resolved.facing_deg, None);
    assert_finite(&estimate);
    assert!(engine.scan_anchor(&mask, "knznav://anchor?anchor=%+a", 40, None).is_err());
    let _ = pkg;
}

// --- Input ordering and calibration ----------------------------------------------

#[test]
fn a_lagging_barometer_sample_is_dropped_like_any_late_input() {
    let (pkg, mask, mut engine) = setup();
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 1_000);
    for k in 0..10 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: 1_000 + k * 100, pressure_hpa: 1_000.0 });
    }
    let walked = engine.on_step(&mask, PdrStep::simple(10_000, 0.7, 90.0, 20.0)).unwrap();
    let dropped = engine.stats().dropped_out_of_order;
    // Five seconds behind the newest input, well past the reorder tolerance.
    let late = engine.on_barometer(&mask, BaroSample { timestamp_ms: 5_000, pressure_hpa: 999.0 }).unwrap();
    assert_eq!(late.seq, walked.seq);
    assert_eq!(engine.stats().dropped_out_of_order, dropped + 1);
    assert_eq!(late.baro.unwrap().raw_hpa, 1_000.0, "the late sample reached the filter");
}

#[test]
fn batched_pedometer_steps_up_to_3500ms_behind_baro_are_admitted_while_5s_stale_is_dropped() {
    let (pkg, mask, mut engine) = setup();
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 10_000);
    // Barometer advances newest_ms to 13_000 while pedometer batches historical steps.
    let baro_est = engine.on_barometer(&mask, BaroSample { timestamp_ms: 13_000, pressure_hpa: 1_000.0 }).unwrap();
    assert_eq!(engine.stats().dropped_out_of_order, 0);

    // 2.5 s backdated step (within 3 500 ms step reorder tolerance) is admitted!
    let backdated = engine.on_step(&mask, PdrStep::simple(10_500, 0.7, 90.0, 20.0)).unwrap();
    assert!(backdated.seq > baro_est.seq, "2.5 s backdated step after baro must be admitted");
    assert_eq!(engine.stats().dropped_out_of_order, 0);

    // 5.0 s stale step (beyond 3 500 ms tolerance) is dropped.
    let stale = engine.on_step(&mask, PdrStep::simple(8_000, 0.7, 90.0, 20.0)).unwrap();
    assert_eq!(stale.seq, backdated.seq, "5.0 s stale step must be dropped");
    assert_eq!(engine.stats().dropped_out_of_order, 1);
}

#[test]
fn a_fix_after_a_barometer_pause_calibrates_on_the_next_live_sample() {
    let (pkg, mask, mut engine) = setup();
    let ambient = 1_000.0f32;
    for k in 0..30 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: ambient });
    }
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 3_000);
    // The sensor pauses for five seconds (shorter than the filter's restart
    // gap) while the traveller rides up to 2F and scans a sign there.
    let z_2f = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F2, 6)))[2];
    let (_, scanned) = engine.scan_anchor(&mask, &format!("node:{}", corridor_a(F2, 6)), 8_000, None).unwrap();
    assert_eq!(scanned.floor_short_name, "2F");
    assert!(scanned.baro.is_none_or(|b| b.altitude_m.is_none()), "calibrated against B1F pressure from five seconds ago: {:?}", scanned.baro);

    let at_2f = pressure_at_height(ambient, z_2f - (-5.5));
    let first = engine.on_barometer(&mask, BaroSample { timestamp_ms: 8_100, pressure_hpa: at_2f }).unwrap();
    let baro = first.baro.unwrap();
    assert!(!baro.quarantined && (baro.filtered_hpa - at_2f).abs() < 1e-3, "{baro:?}");
    assert!((baro.altitude_m.unwrap() - z_2f).abs() < 0.05, "{baro:?}");
    let mut last = first;
    for k in 2..40 {
        last = engine.on_barometer(&mask, BaroSample { timestamp_ms: 8_000 + k * 100, pressure_hpa: at_2f }).unwrap();
    }
    assert_eq!(last.floor_short_name, "2F");
    assert!(last.floor_locked && (last.baro.unwrap().altitude_m.unwrap() - z_2f).abs() < 0.1);
}

/// A single input stamped far in the future (a bad RTC read, a corrupt
/// sample) must not latch the input clock: every honest input after it
/// would be "out of order" for ever. A genuine resume after a long gap
/// shows up as consecutive inputs past the jump and is accepted.
#[test]
fn one_far_future_timestamp_cannot_wedge_the_input_clock() {
    let (pkg, mask, mut engine) = setup();
    let step = |timestamp_ms| PdrStep::simple(timestamp_ms, 0.7, 90.0, 20.0);
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 1_000);
    let mut last = engine.on_step(&mask, step(1_500)).unwrap();

    let far = 1_500 + 365 * 86_400_000;
    let held = engine.on_barometer(&mask, BaroSample { timestamp_ms: far, pressure_hpa: 1_000.0 }).unwrap();
    assert_eq!(held.seq, last.seq, "the far-future sample changes nothing");
    assert_eq!(engine.stats().dropped_clock_jumps, 1);

    // Honest inputs keep flowing; none is dropped as out of order.
    for k in 1..=20 {
        let out = engine.on_step(&mask, step(2_000 + k * 500)).unwrap();
        assert!(out.seq > last.seq && out.timestamp_ms == 2_000 + k * 500, "{out:?}");
        last = out;
    }
    assert_eq!(engine.stats().dropped_out_of_order, 0);

    // The phone really was asleep for an hour: the first input after the gap
    // is held, the second confirms it, and the clock moves on.
    let resume = 12_000 + 3_600_000;
    let first = engine.on_step(&mask, step(resume)).unwrap();
    assert_eq!(first.seq, last.seq);
    let second = engine.on_step(&mask, step(resume + 600)).unwrap();
    assert!(second.seq > last.seq && second.timestamp_ms == resume + 600, "{second:?}");
    let third = engine.on_barometer(&mask, BaroSample { timestamp_ms: resume + 700, pressure_hpa: 1_000.0 }).unwrap();
    assert_eq!(third.timestamp_ms, resume + 700);
    let stale = engine.on_step(&mask, step(12_500)).unwrap();
    assert_eq!(stale.seq, third.seq, "pre-gap inputs are now out of order");
    assert_eq!(engine.stats().dropped_out_of_order, 1);
}

/// H-4: a Tier 0 fix after a real pause (the phone slept, the traveller
/// pins on waking) moves the input clock on by itself. Sensor readings the
/// platform buffered before the pause are then out of order, and the first
/// step after the pin is accepted at once: nothing is held as a clock jump.
#[test]
fn a_pin_after_a_long_pause_moves_the_input_clock_at_once() {
    let (pkg, mask, mut engine) = setup();
    let step = |timestamp_ms| PdrStep::simple(timestamp_ms, 0.7, 90.0, 20.0);
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 1_000);
    for k in 0..10 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: 1_000 + k * 100, pressure_hpa: 1_000.0 });
    }
    let before = engine.on_step(&mask, step(2_000)).unwrap();

    let pin_at = 2_000 + 120_000;
    let pinned = engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 8)), pin_at);
    assert!(pinned.seq > before.seq && pinned.timestamp_ms == pin_at, "{pinned:?}");

    // Delivered late from before the pause: dropped, the pin stands.
    let stale_step = engine.on_step(&mask, step(2_500)).unwrap();
    let stale_baro = engine.on_barometer(&mask, BaroSample { timestamp_ms: 2_600, pressure_hpa: 990.0 }).unwrap();
    assert_eq!((stale_step.seq, stale_baro.seq), (pinned.seq, pinned.seq), "pre-pause inputs move nothing");
    assert_eq!(engine.stats().dropped_out_of_order, 2);

    // After the pin: accepted at once, in order.
    let fresh = engine.on_step(&mask, step(pin_at + 500)).unwrap();
    assert!(fresh.seq > pinned.seq && fresh.timestamp_ms == pin_at + 500, "{fresh:?}");
    let baro = engine.on_barometer(&mask, BaroSample { timestamp_ms: pin_at + 600, pressure_hpa: 1_000.0 }).unwrap();
    assert!(baro.seq > fresh.seq && baro.timestamp_ms == pin_at + 600, "{baro:?}");
    assert_eq!(baro.baro.unwrap().raw_hpa, 1_000.0, "the post-pin sample reached the filter");
    assert_eq!(engine.stats().dropped_clock_jumps, 0, "a fix is never held as a clock jump");
    assert!(before.timestamp_ms < pinned.timestamp_ms && pinned.timestamp_ms < fresh.timestamp_ms && fresh.timestamp_ms < baro.timestamp_ms);
}

/// H-4: a sign scanned with an absurd timestamp (a bad RTC read) still
/// places the traveller, but at the newest admitted time: neither the
/// input clock nor the barometer filter takes the bogus time, so honest
/// readings that follow are fused, not dropped as out of order. A fix
/// stamped behind the clock is applied at the clock, too.
#[test]
fn a_fix_with_a_bogus_timestamp_cannot_wedge_the_barometer() {
    let (pkg, mask, mut engine) = setup();
    for k in 0..20 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: 1_000.0 });
    }
    let pinned = engine.pin_node(&mask, sim::node(&pkg, corridor_a(B1F, 3)), 2_000);

    let far = 2_000 + 365 * 86_400_000;
    let (_, scanned) = engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B1F, 4)), far, Some(1_000.0)).unwrap();
    assert!(scanned.seq > pinned.seq);
    assert_eq!(scanned.timestamp_ms, 2_000, "applied at the newest admitted time, not a year ahead");
    let altitude = scanned.baro.and_then(|b| b.altitude_m).expect("the scan's pressure calibrates the barometer");
    assert!((altitude + 5.5).abs() < 0.1, "{altitude}");

    let mut last = scanned;
    for k in 1..=30 {
        let t = 2_000 + k * 100;
        let hpa = 1_000.0 - 0.001 * k as f32;
        let out = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: hpa }).unwrap();
        assert!(out.seq > last.seq && out.timestamp_ms == t, "honest sample at {t} was dropped: {out:?}");
        assert_eq!(out.baro.unwrap().raw_hpa, hpa);
        last = out;
    }
    assert_eq!((engine.stats().dropped_out_of_order, engine.stats().dropped_clock_jumps), (0, 0));

    // Stamped behind the clock: applied at the clock, never earlier.
    let (_, behind) = engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B1F, 5)), 100, Some(1_000.0)).unwrap();
    assert_eq!(behind.timestamp_ms, last.timestamp_ms);
    let next = engine.on_barometer(&mask, BaroSample { timestamp_ms: last.timestamp_ms + 100, pressure_hpa: 1_000.0 }).unwrap();
    assert!(next.seq > behind.seq, "{next:?}");
}

/// S-4: the divergence reseed puts a rider on the car's landing, not
/// partway up the shaft where the lagging barometer says they are. A state
/// mid-ride cannot step off, so a reseed left there would strand the beam
/// in the car until the barometer caught up.
#[test]
fn a_reseeded_rider_steps_off_onto_the_arrival_floor() {
    let pkg = sim::load(&sim::synthetic_station());
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    let mask = GraphOverlayMask::new(graph);
    let gate = gate_for(graph, &mask);
    let c = ctx_of(graph, &topo, &gate);
    let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
    let (b1f, f1) = (sim::group_of(&pkg, sim::node(&pkg, corridor_a(B1F, 0))), sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0))));
    // The stranded beam, far down B1F.
    assert!(hmm.reset_to(c, &[(sim::node(&pkg, corridor_a(B1F, 0)), 0.0)]));

    // The car has reached 1F; the barometer still reads 1.5 m short.
    let arrival = sim::node(&pkg, landing(F1, EV_SUB));
    let z_obs = graph.node_xyz(arrival)[2] - 1.5;
    let car = graph.resolve_asset("ev-sub").unwrap();
    let added = hmm.reseed_vertical(c, b1f, [80.0, 10.0], z_obs, 60.0, 3.0, 1);
    assert!(added > 0);
    let in_car: Vec<f32> = hmm.hypotheses().iter().filter(|h| graph.edge(h.edge).asset == car).map(|h| h.t).collect();
    assert!(!in_car.is_empty() && in_car.iter().all(|&t| t == 0.0 || t == 1.0), "reseeded mid-shaft: {in_car:?}");
    assert!(hmm.hypotheses().iter().filter(|h| graph.edge(h.edge).asset == car).all(|h| c.near_node(h.edge, h.t) == arrival), "on the arrival landing");

    hmm.altitude(c, z_obs, 1.2, false);
    // One step south, out of the car towards corridor A.
    hmm.step(c, 0.7, 180.0, 20.0);
    let best = hmm.summary(c, None).unwrap();
    assert_eq!(best.group, f1, "{best:?}");
    assert_eq!(topo.motion(best.edge), Motion::Flat, "stepped off onto the floor: {best:?}");
    assert!(best.xyz[1] < 10.0 - 0.3, "moved off the landing: {best:?}");
}

// --- Scrubbing ----------------------------------------------------------------------

/// The synthetic station with 2F corridor A's first six segments replaced
/// by one 60 m edge.
fn long_corridor() -> Arc<LoadedPackage> {
    let mut fixture = sim::synthetic_station();
    let gone: Vec<u64> = (1..=5).map(|i| u64::from(corridor_a(F2, i))).collect();
    let graph = &mut fixture.graph;
    graph["nodes"].as_array_mut().unwrap().retain(|n| !gone.contains(&n["id"].as_u64().unwrap()));
    let edges = graph["edges"].as_array_mut().unwrap();
    let mut long = edges.iter().find(|e| e["from"] == u64::from(corridor_a(F2, 0))).unwrap().clone();
    edges.retain(|e| !gone.contains(&e["from"].as_u64().unwrap()) && !gone.contains(&e["to"].as_u64().unwrap()));
    long["id"] = 999_999.into();
    long["to"] = u64::from(corridor_a(F2, 6)).into();
    long["cost_m"] = 60.0.into();
    edges.push(long);
    sim::load(&fixture)
}

#[test]
fn scrubbing_lands_mid_edge_on_a_long_corridor() {
    let pkg = long_corridor();
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut session = NavSession::new(pkg.clone());
    let (from, to): (NodeIdx, NodeIdx) = (sim::node(&pkg, corridor_a(F2, 0)), sim::node(&pkg, corridor_a(F2, 9)));
    let RouteOutcome::Route(route) = session.route(&RouteRequest::new(from, to, Profile::Shortest), 0).unwrap() else { panic!("no route") };
    let guided = session.guide(&route, &Labels::default());
    // The route starts down the 60 m edge.
    assert!(guided.cumulative_m.windows(2).any(|w| w[1] - w[0] > 59.0), "{:?}", guided.cumulative_m);

    // Near an end the fix's spread is cut off by the node, pulling the
    // reported mean a little inward.
    for (m, tolerance) in [(7.0, 0.3), (30.0, 0.3), (41.5, 0.3), (53.0, 0.3), (59.0, 2.0)] {
        let estimate = engine.scrub_route(&mask, &guided, ScrubTarget::ProgressM(m), 1_000).unwrap();
        assert_eq!(estimate.tier, Tier::Manual);
        assert!((estimate.xyz[0] - m as f32).abs() < tolerance && estimate.xyz[1].abs() < 0.3, "{m} m → {:?}", estimate.xyz);
        assert_eq!(estimate.edge_id, Some(999_999), "{m} m is mid-edge");
        assert_eq!(estimate.floor_short_name, "2F");
    }
    // Past the long edge the scrub follows the rest of the route.
    let total = *guided.cumulative_m.last().unwrap();
    let end = engine.scrub_route(&mask, &guided, ScrubTarget::ProgressM(total + 50.0), 2_000).unwrap();
    assert_eq!(end.node_id, corridor_a(F2, 9));
    let start = engine.scrub_route(&mask, &guided, ScrubTarget::ProgressM(-3.0), 2_100).unwrap();
    assert_eq!(start.node_id, corridor_a(F2, 0));

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(engine.scrub_route(&mask, &guided, ScrubTarget::ProgressM(bad), 3_000).unwrap_err().code(), "invalid_request", "{bad}");
    }
}
