//! Adversarial simulation gates for Arena 3 PR-P3:
//! - `g_gatewall_*`: radio noise across a wall or a fare-gate line never
//!   teleports the beam (topological seed doors); genuine cross-barrier
//!   relocalisation needs 8 fixes over 6 s or a second agreeing source;
//!   `zone_ambiguous` fires while the posterior straddles a gate line
//! - `g_atrium`: BLE bleeding through an atrium from the storey above is
//!   rescued by the locked storey's own beacons (`decode_for_floor`) with no
//!   floor flip
//! - `g_gnss`: the 30 m outdoor GNSS gate, the `<= 15 m` outdoor-plaza cold
//!   start, and GNSS outliers interleaved with a Wi-Fi RTT streak
//! - `g_calib`: calibrated drift growth, the 40 m straight-corridor
//!   `High → Fair` cap, and the `.knznav` 1.4 `magnetic_declination_deg` seed

use std::sync::Arc;

use knz_core::package::LoadedPackage;
use knz_core::routing::graph::UNPAID_ZONE;
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
use knz_position::baro::pressure_at_height;
use knz_position::radio::{to_lon_lat, BeaconSpec, BleReading, BleScan, GnssFix, GnssProvider, RadioSource};
use knz_position::sim::{self, corridor_a, corridor_b, LEVEL_1F};
use knz_position::types::RadioVerdict;
use knz_position::{BaroSample, EngineConfig, PdrStep, PositionEngine, PositionEstimate, RadioObservation};
use serde_json::json;

const F1: usize = 2;

fn obs(pkg: &LoadedPackage, t: i64, xy: [f32; 2], accuracy_m: f32, source: RadioSource) -> RadioObservation {
    let [lon, lat] = to_lon_lat(pkg, xy[0], xy[1]);
    let level_id = (source != RadioSource::GnssOutdoor).then(|| LEVEL_1F.0.to_owned());
    RadioObservation { timestamp_ms: t, lon, lat, level_id, heading_deg: None, accuracy_m, source }
}

fn engine_at(fixture: &knz_core::testkit::Fixture, node_id: u32) -> (Arc<LoadedPackage>, GraphOverlayMask, PositionEngine) {
    let pkg = sim::load(fixture);
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, node_id), 0);
    (pkg, mask, engine)
}

/// `G-GATEWALL` (wall): a traveller in corridor A (`y = 0`) keeps hearing a
/// beacon fix 6 m away through the wall in corridor B (`y = 6`), whose only
/// walkable links are 30 m away. The fix is accepted (it is within the
/// gate) but never seeds corridor B: no teleport through the wall.
#[test]
fn g_gatewall_radio_across_a_wall_never_teleports() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 3));
    for k in 1..=30i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, [30.0, 6.0], 2.0, RadioSource::BleBeacon)).unwrap();
        assert!(out.xyz[1].abs() < 1.5, "fix {k}: teleported through the wall to {:?}", out.xyz);
        assert!(!out.relocated, "fix {k}: a fix inside the gate never relocalises");
    }
    assert!(engine.stats().seeds_guarded > 0, "the wall must have guarded seeds: {:?}", engine.stats());
    assert_eq!(engine.stats().radio_relocalized, 0);
}

/// `G-GATEWALL` (wall, genuine): the traveller really is in corridor B. A
/// fix across the wall relocalises only after 8 consistent fixes spanning
/// 6 s, never after the 4 that suffice for a walkable jump.
#[test]
fn g_gatewall_cross_wall_relocalisation_needs_8_fixes_over_6_s() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    let target = [30.0, 6.0];
    for k in 1..=7i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, target, 2.0, RadioSource::BleBeacon)).unwrap();
        assert_eq!(out.radio.unwrap().verdict, RadioVerdict::Outlier, "fix {k} across the wall must wait");
        assert!(out.xyz[1].abs() < 1.5, "fix {k}: {:?}", out.xyz);
    }
    let out = engine.on_radio(&mask, &obs(&pkg, 8_000, target, 2.0, RadioSource::BleBeacon)).unwrap();
    assert_eq!(out.radio.unwrap().verdict, RadioVerdict::Relocalized, "8 fixes over 7 s relocalise");
    assert!(out.relocated, "a relocalisation fades instead of gliding");
    assert!((out.xyz[1] - 6.0).abs() < 1.5 && (out.xyz[0] - 30.0).abs() < 4.0, "{:?}", out.xyz);

    // A walkable jump along the same corridor still takes the usual 4 fixes.
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    let verdicts: Vec<RadioVerdict> =
        (1..=4i64).map(|k| engine.on_radio(&mask, &obs(&pkg, k * 1_000, [60.0, 0.0], 2.0, RadioSource::BleBeacon)).unwrap().radio.unwrap().verdict).collect();
    assert_eq!(verdicts, [RadioVerdict::Outlier, RadioVerdict::Outlier, RadioVerdict::Outlier, RadioVerdict::Relocalized]);
}

/// `G-GATEWALL` (wall, two sources): a Wi-Fi RTT streak at the same spot
/// corroborates a BLE streak across the wall, so 4 BLE fixes suffice.
#[test]
fn g_gatewall_second_source_corroborates_a_cross_wall_relocalisation() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    let mut relocated_at = None;
    for k in 1..=4i64 {
        let rtt = engine.on_radio(&mask, &obs(&pkg, k * 1_000, [30.5, 6.0], 1.5, RadioSource::WifiRtt)).unwrap();
        let ble = engine.on_radio(&mask, &obs(&pkg, k * 1_000 + 500, [30.0, 6.0], 2.0, RadioSource::BleBeacon)).unwrap();
        if relocated_at.is_none() && (rtt.relocated || ble.relocated) {
            relocated_at = Some(k);
        }
    }
    // The fourth fix of either streak, corroborated by the other, relocalises
    // in 3.5 s, well before a lone source's 8 fixes over 6 s.
    assert_eq!(relocated_at, Some(4), "{:?}", engine.stats());
    assert_eq!(engine.stats().radio_relocalized, 1);
    let est = engine.estimate().unwrap();
    assert!((est.xyz[1] - 6.0).abs() < 1.5, "{:?}", est.xyz);
}

/// `G-GATEWALL` (gate line): on the unpaid side, beacon fixes from the paid
/// concourse 4 m away never seed it: the only walk there is through the
/// gate, which no seed may cross. The estimate stays unpaid and certain.
#[test]
fn g_gatewall_radio_across_a_gate_line_never_teleports() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 1));
    for k in 1..=20i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, [10.0, 4.0], 2.0, RadioSource::BleBeacon)).unwrap();
        assert!(out.xyz[1].abs() < 1.0, "fix {k}: crossed the gate line to {:?}", out.xyz);
        assert!(!out.zone_ambiguous, "fix {k}: nothing straddles the gate line");
    }
    assert!(engine.stats().seeds_guarded > 0);
}

/// `G-GATEWALL` (`zone_ambiguous`): walking north through the gate chute the
/// posterior straddles the gate line for a few steps (`zone_ambiguous`), then
/// settles in the paid area; walking along the unpaid concourse never fires.
#[test]
fn g_gatewall_zone_ambiguous_fires_at_the_gate_line_only() {
    let (_pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 0));
    let mut t = 0;
    for _ in 0..25 {
        t += 600;
        let out = engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0)).unwrap();
        assert!(!out.zone_ambiguous, "walking the unpaid concourse at {:?}", out.xyz);
    }

    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 2));
    let mut fired = false;
    let mut t = 0;
    let mut last = None;
    for _ in 0..8 {
        t += 600;
        let out = engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 30.0)).unwrap();
        fired |= out.zone_ambiguous;
        last = Some(out);
    }
    assert!(fired, "crossing the gate line must raise zone_ambiguous");
    let last = last.unwrap();
    assert!(!last.zone_ambiguous && last.xyz[1] > 2.0, "past the gate the paid side wins: {last:?}");
    let json = serde_json::to_value(&last).unwrap();
    assert_eq!(json["zone_ambiguous"], false, "zone_ambiguous is part of the estimate JSON");

    // Fires again at a radio fix right on the gate line, and a 1-tap answer clears it.
    let (_, mask2, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 2));
    engine.on_step(&mask2, PdrStep::simple(600, 0.7, 0.0, 30.0));
    engine.on_step(&mask2, PdrStep::simple(1_200, 0.7, 0.0, 30.0));
    let straddle = engine.on_radio(&mask2, &obs(&pkg, 1_500, [20.0, 2.0], 1.5, RadioSource::WifiRtt)).unwrap();
    assert!(straddle.zone_ambiguous, "a fix on the gate line straddles it: {straddle:?}");
    let answered = engine.confirm_zone(&mask2, true, None, 2_000).unwrap();
    assert!(!answered.zone_ambiguous && answered.xyz[1] > 2.0, "confirm_zone answers the question: {answered:?}");
}

fn rssi_at(range_m: f32) -> f32 {
    -59.0 - 10.0 * 2.2 * range_m.log10()
}

/// A scan heard at `truth` on 1F: the 1F beacons at their true ranges, and
/// the three 2F beacons nearest `truth` bleeding through the atrium as if 2 m away.
fn atrium_scan(beacons: &[BeaconSpec], pkg: &LoadedPackage, t: i64, truth: [f32; 2]) -> BleScan {
    let mut readings = Vec::new();
    for b in beacons {
        let p = knz_position::radio::to_xy(pkg, b.lon, b.lat);
        let r = (p[0] - truth[0]).hypot(p[1] - truth[1]).max(1.0);
        if b.level_id == LEVEL_1F.0 && r < 35.0 {
            readings.push(BleReading { id: b.id.clone(), rssi_dbm: rssi_at(r) });
        } else if b.level_id == sim::LEVEL_2F.0 && r < 12.0 && p[1] < 10.0 {
            readings.push(BleReading { id: b.id.clone(), rssi_dbm: rssi_at(2.0) });
        }
    }
    BleScan { timestamp_ms: t, readings }
}

/// `G-ATRIUM`: standing then walking along 1F under a 2F atrium whose
/// beacons out-shout the 1F ones. The storey vote says 2F every scan; the
/// barometer-settled lock says 1F, so each scan is re-decoded on 1F's own
/// beacons. No floor flip, no `WrongFloor` waste, horizontal position tracked.
#[test]
fn g_atrium_ble_bleed_is_rescued_on_the_locked_floor() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let beacons = sim::beacon_grid(&pkg);
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    assert!(engine.set_ble_beacons(&beacons) > 0);
    let start = sim::node(&pkg, corridor_a(F1, 2));
    let p_1f = pressure_at_height(1_008.0, pkg.graph().node_xyz(start)[2]);
    let f1 = sim::group_of(&pkg, start);
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(F1, 2)), 0, Some(p_1f)).unwrap();

    let (mut t, mut x) = (0i64, 20.0f32);
    for _ in 0..50 {
        for _ in 0..6 {
            t += 100;
            engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
        }
        x += 0.7;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0));
        let out = engine.on_ble_scan(&mask, &atrium_scan(&beacons, &pkg, t, [x, 0.0])).unwrap();
        assert_eq!(out.level_id, LEVEL_1F.0, "t={t}: the atrium flipped the floor");
        assert!(out.floor_locked);
        assert_ne!(out.radio.unwrap().verdict, RadioVerdict::WrongFloor, "t={t}: rescued scans are not wasted");
    }
    let est = engine.estimate().unwrap();
    assert_eq!(engine.locked_floor(), Some(f1));
    assert!((est.xyz[0] - x).abs() < 4.0 && est.xyz[1].abs() < 2.0, "tracked {:?} vs truth x={x}", est.xyz);
    assert!(engine.stats().atrium_rescues >= 40, "{:?}", engine.stats());
    assert_eq!(engine.stats().floor_switches, 0);
}

fn gnss(pkg: &LoadedPackage, t: i64, xy: [f32; 2], accuracy_m: f32) -> GnssFix {
    let [lon, lat] = to_lon_lat(pkg, xy[0], xy[1]);
    GnssFix { timestamp_ms: t, lon, lat, horizontal_accuracy_m: accuracy_m, course_deg: None }
}

/// `G-GNSS`: the outdoor-plaza cold start, the 30 m gate, the exterior-road
/// guard indoors, and GNSS interleaved with a Wi-Fi RTT relocalisation streak.
#[test]
fn g_gnss_outdoor_gate_plaza_cold_start_and_interleaved_streaks() {
    let pkg = sim::load(&sim::synthetic_outdoor_plaza());
    let mask = GraphOverlayMask::new(pkg.graph());

    // A 20 m fix cannot cold-start; a 10 m fix on the plaza can, at 1.0× sigma.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    assert!(engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, 0, [62.0, 1.0], 20.0)).is_none());
    let cold = engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, 1_000, [62.0, 1.0], 10.0)).expect("plaza cold start");
    assert!(cold.xyz[0] > 40.0 && (cold.xyz[0] - 62.0).abs() < 6.0, "{:?}", cold.xyz);
    assert_eq!(cold.level_id, LEVEL_1F.0);

    // Outdoors, a 35 m fix is gated out; a 12 m fix is accepted.
    let bad = engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, 2_000, [62.0, 1.0], 35.0)).unwrap();
    assert_eq!(bad.radio.unwrap().verdict, RadioVerdict::Outlier);
    let good = engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, 3_000, [64.0, 0.0], 12.0)).unwrap();
    assert_eq!(good.radio.unwrap().verdict, RadioVerdict::Accepted);

    // Deep indoors (30 m from the plaza), a confident road fix is refused and
    // never pulls the traveller outside.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 1)), 0);
    for k in 1..=10i64 {
        let out = engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, k * 1_000, [10.0, 50.0], 5.0)).unwrap();
        assert_eq!(out.radio.unwrap().verdict, RadioVerdict::Outlier, "fix {k}");
        assert!(out.xyz[1].abs() < 1.0 && out.xyz[0] < 40.0, "fix {k}: dragged outdoors to {:?}", out.xyz);
    }
    assert_eq!(engine.stats().radio_relocalized, 0);

    // Interleaved: GNSS road outliers every 500 ms never break a Wi-Fi RTT
    // streak toward a walkable spot 25 m along the concourse.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 0)), 0);
    let mut verdicts = Vec::new();
    for k in 1..=4i64 {
        engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, k * 1_000 - 500, [10.0, 50.0], 8.0)).unwrap();
        verdicts.push(engine.on_radio(&mask, &obs(&pkg, k * 1_000, [25.0, 0.0], 1.5, RadioSource::WifiRtt)).unwrap().radio.unwrap().verdict);
    }
    assert_eq!(verdicts.last(), Some(&RadioVerdict::Relocalized), "{verdicts:?}");
    let est = engine.estimate().unwrap();
    assert!((est.xyz[0] - 25.0).abs() < 3.0 && est.xyz[1].abs() < 1.0, "{:?}", est.xyz);
}

fn walk_east(engine: &mut PositionEngine, mask: &GraphOverlayMask, t: &mut i64, steps: usize) -> PositionEstimate {
    let mut last = None;
    for _ in 0..steps {
        *t += 550;
        last = engine.on_step(mask, PdrStep::simple(*t, 0.7, 90.0, 10.0));
    }
    last.unwrap()
}

/// `G-CALIB`: along a straight unimodal corridor the estimate may be High
/// (`accuracy_m <= 5`) for the first 40 m of PDR, is capped to Fair after
/// it, and PDR alone never drives it to Poor (`> 12 m`). Two stride
/// calibrations from radio fixes slow the drift growth.
#[test]
fn g_calib_straight_corridor_40_m_cap_and_calibrated_drift() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 0));
    let mut t = 0;
    let early = walk_east(&mut engine, &mask, &mut t, 50); // 35 m
    assert!(early.walked_since_fix_m < 40.0 && early.accuracy_m <= 5.0, "High-capable before 40 m: {early:?}");
    let capped = walk_east(&mut engine, &mask, &mut t, 10); // 42 m
    assert!(capped.walked_since_fix_m >= 40.0 && capped.accuracy_m > 5.0, "Fair after 40 m: {}", capped.accuracy_m);
    let long = walk_east(&mut engine, &mask, &mut t, 100); // 112 m
    assert!(long.accuracy_m > 5.0 && long.accuracy_m <= 11.5, "straight corridor stays Fair: {}", long.accuracy_m);

    // Calibrated drift: two accepted fixes calibrate the stride.
    let (_, mask, mut calibrated) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 0));
    let mut t = 0;
    for (steps, x) in [(5usize, 3.5f32), (5, 7.0)] {
        walk_east(&mut calibrated, &mask, &mut t, steps);
        let out = calibrated.on_radio(&mask, &obs(&pkg, t + 10, [x, 0.0], 1.5, RadioSource::WifiRtt)).unwrap();
        assert_eq!(out.radio.unwrap().verdict, RadioVerdict::Accepted);
    }
    let (_, mask, mut raw) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    let mut t_raw = 0;
    let a_cal = walk_east(&mut calibrated, &mask, &mut t, 40);
    let mut a_raw = walk_east(&mut raw, &mask, &mut t_raw, 1);
    while a_raw.walked_since_fix_m < a_cal.walked_since_fix_m {
        a_raw = walk_east(&mut raw, &mask, &mut t_raw, 1);
    }
    assert!(a_cal.accuracy_m < a_raw.accuracy_m, "calibrated {} vs raw {}", a_cal.accuracy_m, a_raw.accuracy_m);
}

/// `G-CALIB` (declination): a `.knznav` 1.4 package's
/// `magnetic_declination_deg` converts magnetic headings to true north
/// offline from the first step; a v1.1 package without it leaves them be.
#[test]
fn g_calib_magnetic_declination_seeds_the_heading_offline() {
    let mut fixture = sim::synthetic_station();
    fixture.manifest["magnetic_declination_deg"] = serde_json::json!(-7.5);
    let pkg = sim::load(&fixture);
    assert_eq!(pkg.manifest().magnetic_declination_deg, Some(-7.5));
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    assert_eq!(engine.config().declination_deg, -7.5);
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 2)), 0);
    let out = engine.on_step(&mask, PdrStep::simple(500, 0.7, 97.5, 10.0)).unwrap();
    assert!((out.heading_deg.unwrap() - 90.0).abs() < 1.0, "true heading {:?}", out.heading_deg);

    let pkg = sim::load(&sim::synthetic_station());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 2)), 0);
    let out = engine.on_step(&mask, PdrStep::simple(500, 0.7, 97.5, 10.0)).unwrap();
    assert!((out.heading_deg.unwrap() - 97.5).abs() < 1.0, "no declination: {:?}", out.heading_deg);

    // An explicit config value wins over the package.
    let mut fixture = sim::synthetic_station();
    fixture.manifest["magnetic_declination_deg"] = serde_json::json!(-7.5);
    let engine = PositionEngine::new(sim::load(&fixture), EngineConfig { declination_deg: 3.0, ..EngineConfig::default() });
    assert_eq!(engine.config().declination_deg, 3.0);
}

// ── N4 adversarial lock-in tests ──────────────────────────────────────

/// B1 lock-in: 8 rapid cross-barrier fixes within `< 6 s` (500 ms cadence)
/// stay `Outlier` until `>= 6_000 ms`. Realistic BLE `accuracy_m = 3.5` across
/// a 6 m wall or 4 m gate does NOT relocalize on the 4th fix.
#[test]
fn n4_rapid_cross_barrier_stays_outlier_until_6s() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    let target = [30.0, 6.0];
    for k in 1..=7i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 500, target, 3.5, RadioSource::BleBeacon)).unwrap();
        assert_eq!(out.radio.unwrap().verdict, RadioVerdict::Outlier, "rapid fix {k} at {}ms must stay Outlier", k * 500);
    }
    assert_eq!(engine.stats().radio_relocalized, 0);

    // With a 4 m gate separation and 3.5 m BLE sigma, the 4th fix must NOT relocalize.
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 1));
    let paid_target = [20.0, 4.0];
    for k in 1..=4i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, paid_target, 3.5, RadioSource::BleBeacon)).unwrap();
        assert_ne!(out.radio.unwrap().verdict, RadioVerdict::Relocalized, "BLE σ=3.5 across 4 m gate must not relocalize on fix {k}");
    }
}

/// B1 lock-in: off-graph radio fixes do NOT wipe `self.hyps` to empty.
#[test]
fn n4_offgraph_radio_does_not_wipe_beam() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    assert!(engine.estimate().is_some(), "engine must have a position");
    for k in 1..=12i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, [999.0, 999.0], 2.0, RadioSource::BleBeacon));
        if let Some(est) = &out {
            assert!(!est.relocated, "off-graph fix {k} must not relocalize");
        }
    }
    assert!(engine.estimate().is_some(), "beam must not be empty after off-graph fixes");
}

/// B2 lock-in: standing at the gate node `corridor_a(F1, 2)` (x=20, y=0)
/// receiving paid-side BLE fixes (σ=2.5 m, y=4) never teleports across the
/// gate. Pinning a gate node never leaks `zone_ambiguous = true`.
#[test]
fn n4_gate_node_ble_never_teleports_and_pin_no_leak() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 2));
    for k in 1..=20i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, [20.0, 4.0], 2.5, RadioSource::BleBeacon)).unwrap();
        assert!(out.xyz[1] < 2.0, "fix {k}: teleported across gate to y={:.1}", out.xyz[1]);
    }

    // Pinning the gate node must not leak zone_ambiguous.
    let (_, _mask, engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 2));
    let est = engine.estimate().unwrap();
    assert!(!est.zone_ambiguous, "initial pin at gate node must not be zone_ambiguous");
}

/// B3 lock-in: `confirm_zone` clears `zone_ambiguous` and switches to the
/// confirmed zone even when the confirmed-zone survivor is > 10 nats below
/// the contradicting mode.
#[test]
fn n4_confirm_zone_dominates_even_with_large_gap() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 1));
    let mut t = 0;
    for _ in 0..3 {
        t += 600;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 15.0));
    }
    let _straddle = engine.on_radio(&mask, &obs(&pkg, t + 100, [20.0, 2.0], 1.5, RadioSource::WifiRtt)).unwrap();
    // Even if zone_ambiguous is not currently set (the beam may already be
    // past the gate), confirm_zone must work and clear it.
    let confirmed = engine.confirm_zone(&mask, true, None, t + 200).unwrap();
    assert!(!confirmed.zone_ambiguous, "confirm_zone must clear zone_ambiguous: {:?}", confirmed);
    assert!(confirmed.xyz[1] > 1.0, "confirmed zone should shift toward paid side: {:?}", confirmed.xyz);

    // Stronger test: force the engine into a heavily unpaid state, then confirm paid.
    let (_, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 0));
    let mut t = 0;
    for _ in 0..10 {
        t += 600;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0));
    }
    // The beam is deep in the unpaid concourse. confirm_zone(paid) should still
    // work (snap to nearest paid node) and clear zone_ambiguous.
    let confirmed = engine.confirm_zone(&mask, true, None, t + 100).unwrap();
    assert!(!confirmed.zone_ambiguous, "confirm_zone(paid) from deep unpaid must clear zone_ambiguous");
}

/// B1 lock-in (R2): off-graph radio seeds DO NOT wipe `self.hyps` and the
/// verdict downgrades from `Relocalized` to `Outlier`.
#[test]
fn n4_offgraph_radio_does_not_wipe_beam_r2() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_parallel_corridors(), corridor_a(F1, 1));
    assert!(engine.estimate().is_some(), "engine must have a position");
    for k in 1..=12i64 {
        let out = engine.on_radio(&mask, &obs(&pkg, k * 1_000, [999.0, 999.0], 2.0, RadioSource::BleBeacon));
        if let Some(est) = &out {
            assert!(!est.relocated, "off-graph fix {k} must not relocalize");
            assert_ne!(est.radio.unwrap().verdict, RadioVerdict::Relocalized, "off-graph fix {k} must be Outlier, not Relocalized");
            assert_eq!(est.radio.unwrap().verdict, RadioVerdict::Outlier, "off-graph fix {k} must be Outlier");
        }
    }
    assert!(engine.estimate().is_some(), "beam must not be empty after off-graph fixes");
    assert_eq!(engine.stats().radio_relocalized, 0);
}

/// Gate-zone variant where corridor_b flat edges carry asset_ids, so they can
/// be blocked via the overlay.
fn gate_zone_with_blockable_paid() -> Fixture {
    let mut g = GraphAuthor::new();
    let unpaid = json!({ "width_m": 3.0, "indoor": true });
    let gate = json!({ "width_m": 1.2, "indoor": true, "fare_gate": true });
    for i in 0..=4u32 {
        g.node(u64::from(corridor_a(2, i)), f64::from(i) * 10.0, 0.0, LEVEL_1F, "walk");
        g.node(u64::from(corridor_b(2, i)), f64::from(i) * 10.0, 4.0, LEVEL_1F, "walk");
    }
    for i in 0..4u32 {
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_a(2, i + 1)), unpaid.clone());
        g.edge(
            u64::from(corridor_b(2, i)),
            u64::from(corridor_b(2, i + 1)),
            json!({ "width_m": 3.0, "indoor": true, "fare_zone_id": "paid", "asset_id": format!("paid-seg-{i}") }),
        );
    }
    g.edge(u64::from(corridor_a(2, 2)), u64::from(corridor_b(2, 2)), gate);
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-gate-blockable",
            "name": { "ja": "模擬改札封鎖", "en": "Gate Zone Blockable" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [json!({
                "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F",
                "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/floors/0.glb"
            })],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic gate-zone-blockable fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/floors/0.glb".to_owned(), fake_glb(256, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// B1 lock-in (R2): seeds on edges that are all blocked / fare-gate / non-flat
/// must not wipe hyps when `add_projected` returns false.
#[test]
fn n4_all_blocked_edges_does_not_wipe_beam() {
    let pkg = sim::load(&gate_zone_with_blockable_paid());
    let mut mask = GraphOverlayMask::new(pkg.graph());
    for i in 0..4u32 {
        let key = format!("paid-seg-{i}");
        assert!(mask.block_asset(pkg.graph(), &key).is_some(), "asset {key} must exist");
        assert!(mask.is_blocked(pkg.graph().resolve_asset(&key).unwrap()), "asset {key} must be blocked");
    }
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 0)), 0);

    for k in 1..=4i64 {
        engine.on_step(&mask, PdrStep::simple(k * 500, 0.7, 90.0, 15.0));
    }
    assert!(engine.estimate().unwrap().walked_since_fix_m > 0.0, "must have walked");
    let hyps_before = engine.hmm().hypotheses().len();
    assert!(hyps_before > 0);

    // Send 8+ BLE fixes over 6+ seconds at [20.0, 4.0] (corridor_b, sigma=1.5
    // tight enough that all seeds land on corridor_b nodes only) to trigger
    // the barrier relocalization path. With all corridor_b flat edges blocked,
    // add_projected must return false and the verdict must fall back to Outlier,
    // preserving the beam.
    for k in 1..=10i64 {
        let t = 3_000 + k * 800;
        engine.on_radio(&mask, &obs(&pkg, t, [20.0, 4.0], 1.5, RadioSource::BleBeacon));
    }
    let est = engine.estimate().expect("beam must survive blocked-seed relocalisation");
    assert!(!est.relocated, "blocked seeds must not relocalize");
    assert_eq!(engine.stats().radio_relocalized, 0, "no relocalisation when all paid edges are blocked");
    assert!(est.walked_since_fix_m > 0.0, "walked_since_fix_m must be preserved when relocalisation fails");
    assert!(!engine.hmm().hypotheses().is_empty(), "beam must not be empty");
}

/// N3 lock-in: stale/rejected BLE scans do NOT increment `atrium_rescues`.
#[test]
fn n4_stale_ble_does_not_increment_atrium_rescues() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let beacons = sim::beacon_grid(&pkg);
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    assert!(engine.set_ble_beacons(&beacons) > 0);
    let start = sim::node(&pkg, corridor_a(F1, 2));
    let p_1f = pressure_at_height(1_008.0, pkg.graph().node_xyz(start)[2]);
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(F1, 2)), 0, Some(p_1f)).unwrap();

    let mut t = 3_000i64;
    for _ in 0..5 {
        t += 600;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0));
    }
    let rescues_before = engine.stats().atrium_rescues;
    let drops_before = engine.stats().dropped_out_of_order;

    let stale_scan = atrium_scan(&beacons, &pkg, 0, [20.0, 0.0]);
    assert!(!stale_scan.readings.is_empty(), "atrium_scan must produce readings");
    let cached = engine.on_ble_scan(&mask, &stale_scan);
    assert!(cached.is_some(), "stale scan must still return a cached estimate");
    assert_eq!(engine.stats().atrium_rescues, rescues_before, "stale scan must not increment atrium_rescues");
    assert_eq!(engine.stats().dropped_out_of_order, drops_before + 1, "stale scan must be counted as dropped out of order");
}

/// N3 (R2): a confirm_zone test where an unpaid-side radio fix after
/// straddling puts the paid survivor > 10 nats below the unpaid mode.
#[test]
fn n4_confirm_zone_paid_survivor_far_below_unpaid() {
    let (pkg, mask, mut engine) = engine_at(&sim::synthetic_gate_zone(), corridor_a(F1, 2));
    let graph = pkg.graph();
    let mut t = 0;
    // Walk north through the gate chute to straddle: the beam now has
    // hypotheses on both unpaid corridor_a and paid corridor_b.
    for _ in 0..6 {
        t += 400;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 15.0));
    }
    // Radio fix on the gate line to anchor both sides.
    engine.on_radio(&mask, &obs(&pkg, t + 100, [20.0, 2.0], 1.5, RadioSource::WifiRtt));
    t += 200;

    // Push weight deeply toward unpaid with several tight fixes.
    for _ in 0..6 {
        t += 500;
        engine.on_radio(&mask, &obs(&pkg, t, [20.0, -1.0], 1.5, RadioSource::WifiRtt));
    }

    // Returns the effective zone of a hypothesis, accounting for fare-gate edges
    // where zone depends on which end the hyp is nearest to.
    let hyp_zone = |h: &knz_position::hmm::Hyp| -> u16 {
        let e = graph.edge(h.edge);
        if e.fare_gate {
            let near = if h.t < 0.5 { e.from } else { e.to };
            graph.node_zone(near)
        } else {
            e.zone
        }
    };

    // Before confirm_zone: verify a paid hypothesis still exists with logw < -10.0
    // (proving the penalize_zone path, not the snap fallback).
    let hyps = engine.hmm().hypotheses();
    let paid_min_logw = hyps.iter().filter(|h| hyp_zone(h) != UNPAID_ZONE).map(|h| h.logw).fold(f32::INFINITY, f32::min);
    assert!(
        paid_min_logw < -10.0,
        "before confirm_zone: must have a paid hypothesis with logw < -10 (got {paid_min_logw}; proves penalize_zone path, not snap fallback)"
    );

    let confirmed = engine.confirm_zone(&mask, true, None, t + 100).unwrap();
    assert!(!confirmed.zone_ambiguous, "confirm_zone(paid) must clear zone_ambiguous");
    assert!(!confirmed.relocated, "confirm_zone must not relocate when paid survivors exist");

    let best = engine.hmm().hypotheses().first().expect("beam must not be empty after confirm_zone");
    assert_ne!(hyp_zone(best), UNPAID_ZONE, "paid zone must be selected after confirm_zone(paid=true)");
}

/// B4 lock-in: a 25 m-accuracy GNSS fix at x=20 m (20 m > GNSS_OUTDOOR_REACH_M=15 m)
/// indoors is rejected as `Outlier` or ignored.
#[test]
fn n4_noisy_gnss_does_not_widen_indoor_gate() {
    let pkg = sim::load(&sim::synthetic_outdoor_plaza());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 1)), 0);
    let out = engine.on_provider(&mask, &GnssProvider, &gnss(&pkg, 1_000, [10.0, 1.0], 25.0)).unwrap();
    assert_eq!(out.radio.unwrap().verdict, RadioVerdict::Outlier, "25 m GNSS indoors must be rejected");
    assert!(out.xyz[0] < 30.0 && out.xyz[1].abs() < 2.0, "must not drag position: {:?}", out.xyz);
}
