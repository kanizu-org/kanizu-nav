//! Deterministic adversarial simulation gates for PR-P1 positioning hardening.

use knz_core::nav::estimate_flag;
use knz_core::routing::graph::ConnectorKind;
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
use knz_position::baro::pressure_at_height;
use knz_position::hmm::{Ctx, Hmm, HmmConfig};
use knz_position::radio::to_lon_lat;
use knz_position::sim::{
    self, corridor_a, corridor_b, landing, replay, ScenarioBuilder, SimConfig, SimEvent, ESC_1F_2F_UP, ESC_B2_B1, EV_MAIN, LEVEL_1F, LEVEL_2F, LEVEL_B1F,
    STAIRS_B1_1F, STAIRS_B2_B1,
};
use knz_position::topology::{EdgeGate, Topology};
use knz_position::types::RadioVerdict;
use knz_position::{BaroSample, EngineConfig, PdrStep, PositionEngine, RadioObservation, RadioSource};
use serde_json::json;

const B2F: usize = 0;
const B1F: usize = 1;
const F1: usize = 2;
const F2: usize = 3;

fn angle_diff_deg(a: f32, b: f32) -> f32 {
    let mut d = (a - b).rem_euclid(360.0);
    if d >= 180.0 {
        d -= 360.0;
    }
    d
}

/// G-HVAC-FOOT: Stand 60 s at an up-escalator foot and a stair foot with
/// 0.25, 0.35, 0.45 hPa negative (upward-like) HVAC pressure offsets ramping
/// over 3–10 s. Must produce 0 floor commits with zero steps taken.
#[test]
fn g_hvac_foot() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    for &(label, foot_id, xy) in &[("up-escalator", landing(B2F, ESC_B2_B1), [10.0, 5.0]), ("stairs", landing(B2F, STAIRS_B2_B1), [110.0, 5.0])] {
        for &(offset_hpa, ramp_ms) in &[(0.25f32, 3_000i64), (0.35, 6_000), (0.45, 10_000)] {
            for seed in 1..=8u64 {
                let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, drift_hpa_per_min: 0.0, ..SimConfig::default() }, sim::node(&pkg, foot_id));
                b.wait(6_000);
                b.hvac(xy, 8.0, -offset_hpa, ramp_ms);
                b.wait(60_000);
                let scenario = b.finish();
                let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
                let m = replay(&mut engine, &mask, &scenario, 500, |w| w(), |_, _| {});
                assert_eq!(
                    engine.stats().floor_switches,
                    0,
                    "G-HVAC-FOOT failed ({label}, {offset_hpa} hPa, ramp {ramp_ms} ms, seed {seed}): switches={}, trace={:?}",
                    engine.stats().floor_switches,
                    m.floor_trace
                );
                assert!(m.floor_trace.is_empty(), "G-HVAC-FOOT ({label}, {offset_hpa} hPa, seed {seed}): {:?}", m.floor_trace);
            }
        }
    }
}

/// G-ESC-WALK: Walking up a running escalator (0.4 m steps). Must commit
/// arrival within 3.5 s with 0 divergence reseeds.
#[test]
fn g_esc_walk() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f2 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F2, 0)));
    for seed in 1..=8u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, ..SimConfig::default() }, sim::node(&pkg, corridor_a(F1, 0)));
        b.wait(5_000);
        b.walk_ids(&[corridor_a(F1, 1), corridor_a(F1, 2), corridor_a(F1, 3), landing(F1, ESC_1F_2F_UP)]);
        b.ride_escalator_walking_id(landing(F2, ESC_1F_2F_UP));
        b.walk_ids(&[corridor_b(F2, 3), corridor_b(F2, 4), corridor_b(F2, 5), corridor_b(F2, 6)]);
        b.wait(10_000);
        let scenario = b.finish();
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let m = replay(&mut engine, &mask, &scenario, 500, |w| w(), |_, _| {});
        assert_eq!(m.false_floor_jumps, 0, "seed {seed}: {:?}", m.floor_trace);
        assert_eq!(m.missed_transitions, 0, "seed {seed}: {:?}", m.floor_trace);
        assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![f2], "seed {seed}: {:?}", m.floor_trace);
        assert_eq!(engine.stats().divergence_reseeds, 0, "seed {seed}: expected 0 divergence reseeds, got {}", engine.stats().divergence_reseeds);
        assert!(m.transition_latency_ms.iter().all(|&l| l <= 3_500), "seed {seed}: latency {:?} > 3500 ms", m.transition_latency_ms);
    }
}

/// G-STEEL30: ~300 m walk with turns, 30° compass bias + ±15° spatial magnetic
/// anomalies + 3°/min gyro drift + one +90° pocket switch (`pose_changed`).
/// Asserts: RMSE <= 4.0 m, along-track error <= 3% after first 25 m, and
/// heading offset converged (< 6°) within 25 m of start and pocket switch.
#[test]
fn g_steel30() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    for seed in 1..=8u64 {
        let mut b = ScenarioBuilder::new(
            &pkg,
            SimConfig {
                seed,
                heading_bias_deg: 30.0,
                heading_noise_deg: 6.0,
                heading_accuracy_deg: 25.0,
                emit_gyro: true,
                gyro_drift_deg_per_min: 3.0,
                pose_switch_at_ms: None,
                pose_switch_offset_deg: 90.0,
                ..SimConfig::default()
            },
            sim::node(&pkg, corridor_a(F1, 0)),
        );
        // Spatial ±15° steel anomalies along the concourse.
        b.mag_anomaly([40.0, 0.0], 15.0, 15.0);
        b.mag_anomaly([90.0, 20.0], 15.0, -15.0);
        b.mag_anomaly([30.0, 20.0], 15.0, 15.0);
        b.wait(3_000);
        // Leg 1: 120 m east along corridor A, turn north 20 m to corridor B.
        let leg1: Vec<u32> = (1..=12).map(|i| corridor_a(F1, i)).collect();
        b.walk_ids(&leg1);
        b.walk_ids(&[corridor_b(F1, 12)]);
        // Trigger pocket switch (+90° carry offset) at x = 110 on corridor B.
        b.walk_ids(&[corridor_b(F1, 11)]);
        let switch_ms = b.now_ms();
        b.config.pose_switch_at_ms = Some(switch_ms);
        // Leg 2: 110 m west along corridor B, turn south 20 m, then 50 m east (total ~320 m).
        let mut leg2: Vec<u32> = (0..=10).rev().map(|i| corridor_b(F1, i)).collect();
        leg2.push(corridor_a(F1, 0));
        leg2.extend((1..=5).map(|i| corridor_a(F1, i)));
        b.walk_ids(&leg2);
        b.wait(3_000);

        let gyro_zero = b.gyro_zero_deg();
        let scenario = b.finish();
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut start_converged = false;
        let mut switch_converged = false;
        let mut total_walked = 0.0f32;
        let mut prev_truth_xy = [0.0f32, 0.0];
        let mut walked_at_switch = None;
        let mut post25_err_sum = 0.0f64;
        let mut post25_dist_sum = 0.0f64;
        let mut final_err = 0.0f32;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |eng, est| {
                let tr = scenario.truth_at(est.timestamp_ms);
                let step_d = (tr.xyz[0] - prev_truth_xy[0]).hypot(tr.xyz[1] - prev_truth_xy[1]);
                total_walked += step_d;
                prev_truth_xy = [tr.xyz[0], tr.xyz[1]];
                if est.timestamp_ms >= switch_ms && walked_at_switch.is_none() {
                    walked_at_switch = Some(total_walked);
                }
                let err = (est.xyz[0] - tr.xyz[0]).hypot(est.xyz[1] - tr.xyz[1]);
                if total_walked >= 25.0 {
                    post25_err_sum += f64::from(err);
                    post25_dist_sum += f64::from(total_walked);
                    final_err = err;
                }
                // Expected offset `b` such that `yaw_rel + b == true_heading`:
                // `yaw_rel = true_heading - gyro_zero + drift + pose_off`, so
                // `b_true = gyro_zero - drift - pose_off`.
                let drift = 3.0 * est.timestamp_ms as f32 / 60_000.0;
                let pose_off = if est.timestamp_ms >= switch_ms { 90.0 } else { 0.0 };
                let expected_b = gyro_zero - drift - pose_off;
                let b_err = angle_diff_deg(eng.heading_filter().offset_deg(), expected_b).abs();
                if total_walked <= 25.0 && b_err < 6.0 {
                    start_converged = true;
                }
                if let Some(ws) = walked_at_switch {
                    if total_walked >= ws + 2.0 && total_walked <= ws + 25.0 && b_err < 6.0 {
                        switch_converged = true;
                    }
                }
            },
        );
        let along_frac = (post25_err_sum / post25_dist_sum.max(1.0)) as f32;
        let final_along_frac = final_err / total_walked.max(1.0);
        assert!(m.rmse_m <= 4.0, "G-STEEL30 seed {seed}: rmse {:.2} m > 4.0 m (max {:.2} m)", m.rmse_m, m.max_error_m);
        assert!(
            along_frac <= 0.03 && final_along_frac <= 0.03,
            "G-STEEL30 seed {seed}: along-track ratio mean={along_frac:.3}, final={final_along_frac:.3} > 0.03"
        );
        assert!(start_converged, "G-STEEL30 seed {seed}: offset did not converge < 6° within first 25 m");
        assert!(switch_converged, "G-STEEL30 seed {seed}: offset did not re-converge < 6° within 25 m of pocket switch");
        assert_eq!(m.false_floor_jumps, 0, "G-STEEL30 seed {seed}: false floor jumps");
    }
}

/// G-PARALLEL: Parallel corridors 6 m apart with no cross-link for 60 m and
/// noisy BLE (~4 m). Asserts: 0 teleports and dot on the true corridor >= 95%
/// of settled ticks.
#[test]
fn g_parallel() {
    let pkg = sim::load(&sim::synthetic_parallel_corridors());
    let mask = GraphOverlayMask::new(pkg.graph());
    let beacons = sim::parallel_beacon_grid(&pkg);
    for seed in 1..=8u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, heading_noise_deg: 10.0, ..SimConfig::default() }, sim::node(&pkg, corridor_a(F1, 0)));
        b.wait(3_000);
        let walk: Vec<u32> = (1..=12).map(|i| corridor_a(F1, i)).collect();
        b.walk_ids(&walk);
        b.wait(5_000);
        let end = b.now_ms();
        b.ble_scans(&beacons, 2_000, end, 2_000, 4.0);
        let scenario = b.finish();
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        assert_eq!(engine.set_ble_beacons(&beacons), beacons.len());
        let (mut settled, mut on_true) = (0usize, 0usize);
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                settled += 1;
                // True corridor A is at y = 0; parallel corridor B is at y = 6.
                if est.xyz[1].abs() < 3.0 {
                    on_true += 1;
                }
            },
        );
        let frac = on_true as f32 / settled.max(1) as f32;
        assert_eq!(m.teleports, 0, "G-PARALLEL seed {seed}: {} teleports", m.teleports);
        assert!(frac >= 0.95, "G-PARALLEL seed {seed}: on true corridor {:.1}% < 95%", frac * 100.0);
    }
}

/// G-DROPOUT: 30 s and 120 s barometer gaps across a stair climb.
/// Verifies no stale barometer veto (`F-6`) and correct floor within 4 s after
/// samples resume (or already cleanly committed via PDR).
#[test]
fn g_dropout() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f1 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0)));
    for &gap_ms in &[30_000i64, 120_000] {
        for seed in 1..=8u64 {
            let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, ..SimConfig::default() }, sim::node(&pkg, corridor_a(B1F, 8)));
            b.wait(5_000);
            b.walk_ids(&[corridor_a(B1F, 9), landing(B1F, STAIRS_B1_1F)]);
            // Drop barometer right as the stair climb begins; spans the entire climb!
            let gap_start = b.now_ms();
            let gap_end = gap_start + gap_ms;
            b.baro_gap(gap_start, gap_end);
            b.walk_ids(&[landing(F1, STAIRS_B1_1F), corridor_b(F1, 9), corridor_b(F1, 10), corridor_b(F1, 11)]);
            let arrived_ms = b.now_ms();
            // Ensure we wait past barometer resume.
            let remaining = (gap_end + 10_000 - arrived_ms).max(8_000);
            b.wait(remaining);
            let scenario = b.finish();
            let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
            let mut first_f1_ms = None;
            let mut f1_at_end = false;
            let m = replay(
                &mut engine,
                &mask,
                &scenario,
                500,
                |w| w(),
                |eng, est| {
                    if eng.locked_floor() == Some(f1) && first_f1_ms.is_none() {
                        first_f1_ms = Some(est.timestamp_ms);
                    }
                    f1_at_end = eng.locked_floor() == Some(f1);
                },
            );
            assert_eq!(m.false_floor_jumps, 0, "G-DROPOUT gap={gap_ms} seed {seed}: {:?}", m.floor_trace);
            assert!(f1_at_end, "G-DROPOUT gap={gap_ms} seed {seed}: did not end on 1F");
            let switched_at = first_f1_ms.expect("switched to 1F");
            // With no stale barometer veto (`F-6`), PDR switches during the gap OR
            // barometer commits within <= 4 s of resuming.
            assert!(switched_at <= gap_end + 4_000, "G-DROPOUT gap={gap_ms} seed {seed}: switched at {switched_at} ms, > 4 s after resume at {gap_end} ms");
        }
    }
}

/// G-SIT: Sit and stand ×10 (±0.5 m) on every storey. Must produce 0 floor
/// transitions.
#[test]
fn g_sit() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    for floor in 0..4usize {
        for seed in 1..=8u64 {
            let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, ..SimConfig::default() }, sim::node(&pkg, corridor_a(floor, 5)));
            b.wait(5_000);
            for k in 0..10 {
                let t = 6_000 + k * 4_000;
                b.phone_dz(t, -0.5);
                b.phone_dz(t + 2_000, 0.5);
            }
            b.wait(45_000);
            let scenario = b.finish();
            let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
            let m = replay(&mut engine, &mask, &scenario, 500, |w| w(), |_, _| {});
            assert_eq!(engine.stats().floor_switches, 0, "G-SIT floor {floor} seed {seed}: {:?}", m.floor_trace);
            assert!(m.floor_trace.is_empty(), "G-SIT floor {floor} seed {seed}: {:?}", m.floor_trace);
        }
    }
}

/// Interleaved 1 Hz `GnssOutdoor` outliers must NEVER clobber Wi-Fi RTT or BLE
/// relocalization streaks, and relocalization must emit `relocated = true` on
/// both `PositionEstimate` and `PositionEstimateView` (`estimate_flag::RELOCATED`).
#[test]
fn per_source_radio_streaks_survive_interleaved_gnss_outliers() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    for source in [RadioSource::WifiRtt, RadioSource::BleBeacon] {
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let z = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F1, 1)))[2];
        let p = pressure_at_height(1_008.0, z);
        engine.scan_anchor(&mask, &format!("node:{}", corridor_a(F1, 1)), 0, Some(p)).unwrap();
        for k in 1..=20 {
            engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p });
        }
        let [reloc_lon, reloc_lat] = to_lon_lat(&pkg, 110.0, 20.0);
        let [gnss_lon, gnss_lat] = to_lon_lat(&pkg, 200.0, -50.0);
        let mut saw_relocated = false;
        for k in 0..4i64 {
            let t = 3_000 + k * 1_000;
            // Interleaved 1 Hz GNSS outlier arrives between every RTT/BLE outlier.
            let gnss = RadioObservation {
                timestamp_ms: t,
                lon: gnss_lon,
                lat: gnss_lat,
                level_id: None,
                floor_level: None,
                heading_deg: None,
                accuracy_m: 12.0,
                source: RadioSource::GnssOutdoor,
            };
            let g_est = engine.on_radio(&mask, &gnss).unwrap();
            assert_eq!(g_est.radio.unwrap().verdict, RadioVerdict::Outlier);
            assert!(!g_est.relocated);

            let fix = RadioObservation {
                timestamp_ms: t + 500,
                lon: reloc_lon,
                lat: reloc_lat,
                level_id: Some(LEVEL_1F.0.into()),
                floor_level: None,
                heading_deg: None,
                accuracy_m: 2.0,
                source,
            };
            let est = engine.on_radio(&mask, &fix).unwrap();
            if k < 3 {
                assert_eq!(est.radio.unwrap().verdict, RadioVerdict::Outlier, "{source:?} fix {k}");
                assert!(!est.relocated);
            } else {
                assert_eq!(est.radio.unwrap().verdict, RadioVerdict::Relocalized, "{source:?} fix {k} was clobbered by GNSS");
                assert!(est.relocated, "{source:?}: PositionEstimate.relocated must be true");
                let view = est.to_nav_view();
                assert_ne!(view.flags & estimate_flag::RELOCATED, 0, "{source:?}: PositionEstimateView must carry estimate_flag::RELOCATED");
                assert!((est.xyz[0] - 110.0).hypot(est.xyz[1] - 20.0) < 3.0);
                saw_relocated = true;
            }
        }
        assert!(saw_relocated);
        assert_eq!(engine.stats().radio_relocalized, 1);
    }
}

/// Tier 2 radio cold-start (without any Tier 0 pin/anchor) must calibrate
/// `baro_ref` from recent barometer readings OR on the first barometer sample
/// that arrives afterward.
#[test]
fn tier2_radio_cold_start_calibrates_baro_ref() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let [lon, lat] = to_lon_lat(&pkg, 40.0, 0.0);
    let z_b1f = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(B1F, 4)))[2];
    let p_b1f = pressure_at_height(1_008.0, z_b1f);

    // Case A: barometer samples arrive BEFORE the radio cold start.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..15 {
        assert!(engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_b1f }).is_none());
    }
    let radio = RadioObservation {
        timestamp_ms: 1_500,
        lon,
        lat,
        level_id: Some(LEVEL_B1F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 2.5,
        source: RadioSource::BleBeacon,
    };
    let est = engine.on_radio(&mask, &radio).expect("cold start produces estimate");
    assert_eq!(est.level_id, LEVEL_B1F.0);
    let alt = est.baro.and_then(|b| b.altitude_m).expect("baro_ref calibrated on radio cold start");
    assert!((alt - z_b1f).abs() < 0.1, "expected {z_b1f}, got {alt}");

    // Case B: radio cold start arrives BEFORE any barometer sample; first baro calibrates it.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let est = engine.on_radio(&mask, &radio).expect("cold start produces estimate");
    assert!(est.baro.is_none());
    let after_baro = engine.on_barometer(&mask, BaroSample { timestamp_ms: 1_600, pressure_hpa: p_b1f }).unwrap();
    let alt = after_baro.baro.and_then(|b| b.altitude_m).expect("baro_ref calibrated on first sample after cold start");
    assert!((alt - z_b1f).abs() < 0.1, "expected {z_b1f}, got {alt}");
}

/// F-7: Wrong-floor BLE claims arriving while a train-piston pressure wave
/// holds the barometer in quarantine must still be vetoed (`RadioVerdict::WrongFloor`).
#[test]
fn radio_floor_claim_vetoed_during_baro_quarantine() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let z_b2f = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(B2F, 4)))[2];
    let p_b2f = pressure_at_height(1_008.0, z_b2f);
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B2F, 4)), 0, Some(p_b2f)).unwrap();
    for k in 1..=20 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_b2f });
    }
    // Inject a train-piston spike that opens barometer quarantine.
    let spiked = engine.on_barometer(&mask, BaroSample { timestamp_ms: 2_100, pressure_hpa: p_b2f - 1.5 }).unwrap();
    assert!(spiked.baro.unwrap().quarantined, "baro must be in quarantine");

    // Atrium BLE beacon from B1F bleeds down during quarantine: must be vetoed.
    let [lon, lat] = to_lon_lat(&pkg, 40.0, 0.0);
    let bleed = RadioObservation {
        timestamp_ms: 2_200,
        lon,
        lat,
        level_id: Some(LEVEL_B1F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 2.0,
        source: RadioSource::BleBeacon,
    };
    let out = engine.on_radio(&mask, &bleed).unwrap();
    assert_eq!(out.radio.unwrap().verdict, RadioVerdict::WrongFloor);
    assert_eq!(out.level_id, sim::LEVEL_B2F.0);
}

/// Shallow wheelchair ramp steepness guard (`|zb - za| / hlen < 0.25`) prevents
/// barometer noise (±1 m) from jumping `t` along a shallow ramp.
#[test]
fn shallow_wheelchair_ramp_steepness_guard_prevents_baro_jumps() {
    let mut g = GraphAuthor::new();
    // 1:12 wheelchair ramp: 36 m horizontal run for 3.0 m rise (slope = 0.083 < 0.25).
    g.node(1, 0.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(2, 36.0, 0.0, ("level-2f", 3.0), "walk");
    g.edge(1, 2, json!({ "connector": "ramp", "step_free": true, "width_m": 2.0, "indoor": true }));
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-ramp",
            "name": { "ja": "模擬スロープ", "en": "Simulated Ramp" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [
                { "level_id": "level-1f", "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": 0.0, "glb_path": "3d/0.glb" },
                { "level_id": "level-2f", "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": 3.0, "glb_path": "3d/1.glb" }
            ],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic ramp fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/0.glb".into(), fake_glb(64, 0)), ("3d/1.glb".into(), fake_glb(64, 1))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = sim::load(&fixture);
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    let mask = GraphOverlayMask::new(graph);
    let mut gate = EdgeGate::default();
    gate.sync(graph, &mask);
    let c = Ctx { graph, topo: &topo, gate: &gate };
    let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
    hmm.reset_on_edge(c, 0, 0.5, 0.5);
    let before_t = hmm.hypotheses()[0].t;
    // Barometer noise of +1.0 m (equivalent to +12 m horizontally on a 1:12 ramp).
    hmm.altitude_with_climb_budget(c, 2.5, 1.2, false, 5.0);
    let after_t = hmm.hypotheses()[0].t;
    assert!((after_t - before_t).abs() < 0.05, "shallow ramp jumped from t={before_t} to t={after_t}");
}

/// Curved edges with `via_m` waypoints must be evaluated along their exact
/// polyline geometry (`edge_via_xyz`), not a straight chord between endpoints.
#[test]
fn curved_edge_via_xyz_geometry_is_evaluated_exactly() {
    let mut g = GraphAuthor::new();
    // L-shaped corridor: (0, 0) -> via (10, 0) -> (10, 10).
    // Chord midpoint would be (5, 5); true polyline midpoint at t=0.5 is (10, 0).
    g.node(1, 0.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(2, 10.0, 10.0, ("level-1f", 0.0), "walk");
    g.edge(1, 2, json!({ "width_m": 3.0, "indoor": true, "via_m": [[10.0, 0.0, 0.0]] }));
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-curve",
            "name": { "ja": "模擬曲線", "en": "Simulated Curve" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [{ "level_id": "level-1f", "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": 0.0, "glb_path": "3d/0.glb" }],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic curve fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/0.glb".into(), fake_glb(64, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = sim::load(&fixture);
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    let mask = GraphOverlayMask::new(graph);
    let mut gate = EdgeGate::default();
    gate.sync(graph, &mask);
    let c = Ctx { graph, topo: &topo, gate: &gate };

    let mid = c.pos(0, 0.5);
    assert!((mid[0] - 10.0).abs() < 0.05 && mid[1].abs() < 0.05, "expected corner (10, 0), got {mid:?}");
    let q1 = c.pos(0, 0.25);
    assert!((q1[0] - 5.0).abs() < 0.05 && q1[1].abs() < 0.05, "expected (5, 0), got {q1:?}");
    let q3 = c.pos(0, 0.75);
    assert!((q3[0] - 10.0).abs() < 0.05 && (q3[1] - 5.0).abs() < 0.05, "expected (10, 5), got {q3:?}");
}

/// F-10/F-16: `adapt_drift` suspends during a slow vertical start (when raw
/// pressure diverges > 0.06 hPa from the 6 s median) so the climb is not
/// absorbed as ambient drift.
#[test]
fn adapt_drift_suspends_during_slow_vertical_start() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let z_1f = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F1, 3)))[2];
    let p_1f = pressure_at_height(1_008.0, z_1f);
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(F1, 3)), 0, Some(p_1f)).unwrap();
    for k in 1..=50 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_1f });
    }
    // Simulate a slow vertical start: 0.25 m/s climb for 6 s (+1.5 m, -0.18 hPa),
    // staying below `branch_gate_m = 2.0 m` and below `spike_gate_hpa = 0.22 hPa`.
    let mut last_alt = 0.0;
    for k in 1..=60 {
        let t = 5_000 + k * 100;
        let climb_m = 0.25 * (k as f32 * 0.1);
        let p = pressure_at_height(p_1f, climb_m);
        let est = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p }).unwrap();
        last_alt = est.baro.unwrap().altitude_m.unwrap();
    }
    // After 6 s at 0.25 m/s, the 6 s median should read ~0.75 m (3 s lag), NOT
    // drifted down toward 0 by `adapt_drift`.
    assert!(last_alt > 0.65, "adapt_drift absorbed slow vertical start: altitude_m={last_alt}");
}

/// B2: A wrong-floor radio cold start while the barometer is active must NOT
/// poison `baro_ref` and lock itself in by vetoing subsequent true-floor fixes.
#[test]
fn g_wrong_floor_radio_cold_start() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f1 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 4)));
    let z_1f = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F1, 4)))[2];
    let p_1f = pressure_at_height(1_008.0, z_1f);

    // Case A: wrong-floor cold start (2F) at same XY as true floor (1F), followed
    // by true-floor radio fixes interleaved with 10 Hz barometer readings.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..15 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_1f });
    }
    let [lon, lat] = to_lon_lat(&pkg, 40.0, 0.0);
    let bad_cold = RadioObservation {
        timestamp_ms: 1_500,
        lon,
        lat,
        level_id: Some(LEVEL_2F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 2.5,
        source: RadioSource::BleBeacon,
    };
    let est = engine.on_radio(&mask, &bad_cold).expect("cold start produces estimate");
    assert_eq!(est.level_id, LEVEL_2F.0);

    let mut t = 1_500i64;
    for _ in 0..8 {
        for _ in 0..10 {
            t += 100;
            engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
        }
        let good = RadioObservation {
            timestamp_ms: t,
            lon,
            lat,
            level_id: Some(LEVEL_1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.5,
            source: RadioSource::BleBeacon,
        };
        let out = engine.on_radio(&mask, &good).unwrap();
        assert_ne!(out.radio.unwrap().verdict, RadioVerdict::WrongFloor, "provisional baro_ref must not veto true-floor radio fix at t={t}");
    }
    let recovered = engine.estimate().unwrap();
    assert_eq!(engine.locked_floor(), Some(f1), "must recover locked floor to 1F");
    assert_eq!(recovered.level_id, LEVEL_1F.0);
    let alt = recovered.baro.and_then(|b| b.altitude_m).expect("re-calibrated baro altitude");
    assert!((alt - z_1f).abs() < 0.2, "baro_ref must re-calibrate to 1F ({z_1f}), got {alt}");

    // Once corroborated by >= 3 agreeing fixes on 1F, a wrong-floor bleed IS vetoed.
    for _ in 0..3 {
        t += 1_000;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
        let good = RadioObservation {
            timestamp_ms: t,
            lon,
            lat,
            level_id: Some(LEVEL_1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.5,
            source: RadioSource::BleBeacon,
        };
        engine.on_radio(&mask, &good).unwrap();
    }
    t += 500;
    engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
    let bleed = RadioObservation {
        timestamp_ms: t,
        lon,
        lat,
        level_id: Some(LEVEL_2F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 2.5,
        source: RadioSource::BleBeacon,
    };
    let vetoed = engine.on_radio(&mask, &bleed).unwrap();
    assert_eq!(vetoed.radio.unwrap().verdict, RadioVerdict::WrongFloor, "confirmed baro_ref must veto wrong-floor bleed");
    assert_eq!(vetoed.level_id, LEVEL_1F.0);

    // Case B: wrong-floor cold start (2F) far away horizontally, followed by
    // true-floor (1F) fixes that must relocalize via streak instead of WrongFloor.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..15 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_1f });
    }
    let [bad_lon, bad_lat] = to_lon_lat(&pkg, 110.0, 20.0);
    let bad_cold = RadioObservation {
        timestamp_ms: 1_500,
        lon: bad_lon,
        lat: bad_lat,
        level_id: Some(LEVEL_2F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 2.0,
        source: RadioSource::BleBeacon,
    };
    assert_eq!(engine.on_radio(&mask, &bad_cold).unwrap().level_id, LEVEL_2F.0);

    let mut t = 1_500i64;
    for k in 0..4 {
        for _ in 0..10 {
            t += 100;
            engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
        }
        let good = RadioObservation {
            timestamp_ms: t,
            lon,
            lat,
            level_id: Some(LEVEL_1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::BleBeacon,
        };
        let out = engine.on_radio(&mask, &good).unwrap();
        let expected = if k < 3 { RadioVerdict::Outlier } else { RadioVerdict::Relocalized };
        assert_eq!(out.radio.unwrap().verdict, expected, "Case B fix {k}");
    }
    let recovered = engine.estimate().unwrap();
    assert_eq!(engine.locked_floor(), Some(f1), "Case B: must recover locked floor to 1F");
    assert_eq!(recovered.level_id, LEVEL_1F.0);
    let alt = recovered.baro.and_then(|b| b.altitude_m).expect("Case B: re-calibrated baro altitude");
    assert!((alt - z_1f).abs() < 0.2, "Case B: baro_ref must re-calibrate to 1F ({z_1f}), got {alt}");
}

/// Stair climb with NO barometer at all must still commit cleanly via PDR steps
/// (`floor_switch_ticks_no_baro`), while holding the old lock mid-flight (`F-1`).
#[test]
fn stair_commit_without_barometer() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let b1f = sim::group_of(&pkg, sim::node(&pkg, corridor_a(B1F, 0)));
    let f1 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0)));

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    // Pin at the stair foot with NO barometer samples ever fed to the engine.
    let foot = sim::node(&pkg, landing(B1F, STAIRS_B1_1F));
    engine.pin_node(&mask, foot, 1_000);
    assert_eq!(engine.locked_floor(), Some(b1f));
    assert!(engine.estimate().unwrap().baro.is_none());

    // Walk due north (0°) up STAIRS_B1_1F (y=5 -> 15, z=-5.5 -> 0.0, wlen ~10 m)
    // then north to corridor_b(1F, 9) (y=15 -> 20) and east (90°) along 1F.
    let mut t = 1_000i64;
    for _ in 0..8 {
        t += 500;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 15.0));
    }
    // Halfway up the flight (~5.6 m): settled-mass floor lock must still hold B1F.
    assert_eq!(engine.locked_floor(), Some(b1f), "must not commit early while mid-stairs");

    // Finish climbing onto 1F landing and walk onto 1F corridor B.
    for _ in 0..16 {
        t += 500;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 15.0));
    }
    for _ in 0..12 {
        t += 500;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0));
    }
    assert_eq!(engine.locked_floor(), Some(f1), "must commit 1F without a barometer");
    assert_eq!(engine.estimate().unwrap().level_id, LEVEL_1F.0);
    assert_eq!(engine.stats().floor_switches, 1);
}

/// Zero-step / wheelchair elevator rides must still branch and commit under
/// `F-1` climb-needs-steps gating (`Motion::Ride` does not require PDR steps):
/// - Intermediate stop (`B2F → 1F`, 0 steps): commits `1F` after sustained
///   barometer plateau (`12–15 s`, safely longer than multi-stop door dwells).
/// - Terminal stop (`B2F → 2F`, 0 steps): commits `2F` with exact trace `vec![f2]`
///   and settles `Arrived → Level` without 2.5 s flapping.
#[test]
fn zero_step_elevator_ride_commits_under_climb_needs_steps() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f1 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0)));
    let f2 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F2, 0)));

    // Part 1: Intermediate stop (`B2F → 1F`) with zero PDR steps (wheelchair / stroller alighting).
    for seed in 1..=4u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, ..SimConfig::default() }, sim::node(&pkg, landing(B2F, EV_MAIN)));
        b.wait(5_000);
        b.ride_id(landing(F1, EV_MAIN), ConnectorKind::Elevator);
        let arrived_ms = b.now_ms();
        b.wait(18_000);
        let scenario = b.finish();
        assert!(!scenario.events.iter().any(|ev| matches!(ev, SimEvent::Step(_))), "scenario must contain zero PDR steps");
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut f1_commit_ms: Option<i64> = None;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                if est.level_id == LEVEL_1F.0 && est.floor_locked && f1_commit_ms.is_none() {
                    f1_commit_ms = Some(est.timestamp_ms);
                }
            },
        );
        assert_eq!(m.false_floor_jumps, 0, "1F seed {seed}: {:?}", m.floor_trace);
        assert_eq!(m.missed_transitions, 0, "1F seed {seed}: {:?}", m.floor_trace);
        assert_eq!(engine.locked_floor(), Some(f1), "1F seed {seed}: zero-step intermediate elevator failed to commit 1F");
        assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![f1], "1F seed {seed}: {:?}", m.floor_trace);
        let commit_latency_ms = f1_commit_ms.expect("1F must lock after plateau") - arrived_ms;
        assert!(
            (11_000..=15_500).contains(&commit_latency_ms),
            "1F seed {seed}: zero-step intermediate commit latency {commit_latency_ms} ms outside expected 11-15.5 s plateau bound"
        );
    }

    // Part 2: Terminal stop (`B2F → 2F`) with zero PDR steps.
    for seed in 1..=4u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, ..SimConfig::default() }, sim::node(&pkg, landing(B2F, EV_MAIN)));
        b.wait(5_000);
        b.ride_id(landing(F2, EV_MAIN), ConnectorKind::Elevator);
        b.wait(12_000);
        let scenario = b.finish();
        assert!(!scenario.events.iter().any(|ev| matches!(ev, SimEvent::Step(_))), "scenario must contain zero PDR steps");
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut arrived_entries = 0u32;
        let mut prev_mode = knz_position::VerticalMode::Level;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                if est.vertical.mode == knz_position::VerticalMode::Arrived && prev_mode != knz_position::VerticalMode::Arrived {
                    arrived_entries += 1;
                }
                prev_mode = est.vertical.mode;
            },
        );
        assert_eq!(m.false_floor_jumps, 0, "2F seed {seed}: {:?}", m.floor_trace);
        assert_eq!(m.missed_transitions, 0, "2F seed {seed}: {:?}", m.floor_trace);
        assert_eq!(engine.locked_floor(), Some(f2), "2F seed {seed}: zero-step elevator failed to commit 2F");
        assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![f2], "2F seed {seed}: {:?}", m.floor_trace);
        assert_eq!(arrived_entries, 1, "2F seed {seed}: Arrived must not flap after timing out to Level");
    }
}

/// When `heading_accuracy_deg = 180` ("no idea"), `Hmm::step` must impose zero
/// backwards-steering penalty (and fade smoothly between 90° and 180°).
#[test]
fn heading_accuracy_180_has_zero_backwards_steering_penalty() {
    let mut g = GraphAuthor::new();
    // 12 m segments = exact multiple of merge_m (0.75 m), so both directions
    // experience identical bucket boundaries.
    g.node(1, -12.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(2, 0.0, 0.0, ("level-1f", 0.0), "walk");
    g.node(3, 12.0, 0.0, ("level-1f", 0.0), "walk");
    g.edge(1, 2, json!({ "width_m": 3.0, "indoor": true }));
    g.edge(2, 3, json!({ "width_m": 3.0, "indoor": true }));
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-heading-fade",
            "name": { "ja": "模擬方位", "en": "Simulated Heading" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [{ "level_id": "level-1f", "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": 0.0, "glb_path": "3d/0.glb" }],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic heading fade fixture"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/0.glb".into(), fake_glb(64, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = sim::load(&fixture);
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    let mask = GraphOverlayMask::new(graph);
    let mut gate = EdgeGate::default();
    gate.sync(graph, &mask);
    let c = Ctx { graph, topo: &topo, gate: &gate };
    let center = graph.node_index(2).unwrap();

    let backward_log_ratio = |acc_deg: f32| -> f32 {
        let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
        assert!(hmm.reset_to(c, &[(center, 0.0)]));
        // Reported heading = 90° (east). Compare total posterior mass east (+x) vs west (-x).
        hmm.step(c, 0.7, 90.0, acc_deg);
        let mass_east: f32 = hmm.hypotheses().iter().filter(|h| c.pos(h.edge, h.t)[0] > 0.2).map(|h| h.logw.exp()).sum();
        let mass_west: f32 = hmm.hypotheses().iter().filter(|h| c.pos(h.edge, h.t)[0] < -0.2).map(|h| h.logw.exp()).sum();
        assert!(mass_east > 0.0 && mass_west > 0.0, "acc={acc_deg}: east={mass_east}, west={mass_west}");
        (mass_east / mass_west).ln()
    };

    let gap_180 = backward_log_ratio(180.0);
    assert!(gap_180.abs() < 1e-5, "heading_accuracy_deg=180 must have zero backwards penalty, got {gap_180}");
    let gap_nan = backward_log_ratio(f32::NAN);
    assert!(gap_nan.abs() < 1e-5, "heading_accuracy_deg=NaN must have zero backwards penalty, got {gap_nan}");
    let gap_135 = backward_log_ratio(135.0);
    let gap_90 = backward_log_ratio(90.0);
    assert!(gap_135 > 0.0 && gap_135 < gap_90, "expected 0 < gap_135 ({gap_135}) < gap_90 ({gap_90})");
}

/// Rejected/dropped sensor inputs returned after a relocalization must clear
/// `relocated` so callers never trigger a second fade-in.
#[test]
fn rejected_inputs_clear_stale_relocated_flag() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let z = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F1, 1)))[2];
    let p = pressure_at_height(1_008.0, z);
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(F1, 1)), 0, Some(p)).unwrap();
    let [lon, lat] = to_lon_lat(&pkg, 110.0, 20.0);
    let mut reloc = None;
    for k in 0..4i64 {
        let fix = RadioObservation {
            timestamp_ms: 1_000 + k * 1_000,
            lon,
            lat,
            level_id: Some(LEVEL_1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::WifiRtt,
        };
        reloc = engine.on_radio(&mask, &fix);
    }
    assert!(reloc.unwrap().relocated, "4th outlier must emit relocated=true");

    // Subsequent rejected inputs return the cached estimate with `relocated = false`.
    let bad_baro = engine.on_barometer(&mask, BaroSample { timestamp_ms: 5_000, pressure_hpa: -1.0 }).unwrap();
    assert!(!bad_baro.relocated, "rejected baro must not re-emit relocated=true");
    let ooo_baro = engine.on_barometer(&mask, BaroSample { timestamp_ms: 100, pressure_hpa: p }).unwrap();
    assert!(!ooo_baro.relocated, "out-of-order baro must not re-emit relocated=true");
    let bad_step = engine.on_step(&mask, PdrStep::simple(5_100, 0.0, 90.0, 20.0)).unwrap();
    assert!(!bad_step.relocated, "rejected step must not re-emit relocated=true");
    let bad_radio = engine
        .on_radio(
            &mask,
            &RadioObservation {
                timestamp_ms: 5_200,
                lon,
                lat,
                level_id: Some(LEVEL_1F.0.into()),
                floor_level: None,
                heading_deg: None,
                accuracy_m: -1.0,
                source: RadioSource::WifiRtt,
            },
        )
        .unwrap();
    assert!(!bad_radio.relocated, "rejected radio must not re-emit relocated=true");
}
