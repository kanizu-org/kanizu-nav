//! Tier 1: train-piston stress and true multi-floor transitions on the
//! synthetic underground station.

use knz_core::routing::graph::ConnectorKind;
use knz_core::routing::overlay::GraphOverlayMask;
use knz_position::sim::{self, corridor_a, corridor_b, landing, replay, ReplayMetrics, Scenario, ScenarioBuilder, SimConfig, SimEvent};
use knz_position::sim::{ESC_1F_2F_UP, EV_MAIN, STAIRS_B1_1F};
use knz_position::{BaroSample, EngineConfig, PdrStep, PositionEngine};

const B2F: usize = 0;
const B1F: usize = 1;
const F1: usize = 2;
const F2: usize = 3;

fn run(scenario: &Scenario) -> ReplayMetrics {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg, EngineConfig::default());
    let metrics = replay(&mut engine, &mask, scenario, 500, |work| work(), |_, _| {});
    eprintln!("{metrics:#?}");
    metrics
}

fn group(pkg: &knz_core::LoadedPackage, id: u32) -> u16 {
    sim::group_of(pkg, sim::node(pkg, id))
}

/// Waiting and walking on the platform while trains come and go: five-plus
/// waves of ±0.8–2.5 hPa lasting 1–4 s, singles and back-to-back doubles.
#[test]
fn platform_under_train_piston_waves_never_changes_floor() {
    let pkg = sim::load(&sim::synthetic_station());
    for seed in 1..=6u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed, ..SimConfig::default() }, sim::node(&pkg, corridor_a(B2F, 4)));
        b.wait(20_000);
        let walk: Vec<u32> = (4..=11).chain((5..=10).rev()).map(|i| corridor_a(B2F, i)).collect();
        b.walk_ids(&walk);
        // Loiter at the foot of the stairs and beside the elevator: the
        // worst place for a wave to look like a climb.
        b.walk_ids(&[corridor_a(B2F, 11), landing(B2F, sim::STAIRS_B2_B1)]).wait(25_000);
        b.walk_ids(&[corridor_a(B2F, 11), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]).wait(25_000);
        let end = b.now_ms();
        // Explicit worst cases first, then a train every 9 s.
        b.spike(5_000, 4_000, 2.5).spike(9_200, 4_000, -2.5);
        b.spike(13_500, 3_500, 1.8).spike(13_900, 3_000, 1.6);
        let injected = b.trains(18_000, end - 5_000, 9_000);
        assert!(injected >= 5);
        let scenario = b.finish();
        let m = run(&scenario);
        assert_eq!(m.false_floor_jumps, 0, "seed {seed}: {:?}", m.floor_trace);
        assert!(m.floor_trace.is_empty(), "seed {seed}: {:?}", m.floor_trace);
        assert!(m.spikes_rejected >= 5, "seed {seed}: only {} waves rejected", m.spikes_rejected);
        assert!((m.floor_accuracy - 1.0).abs() < 1e-6);
    }
}

#[test]
fn three_stop_elevator_b2f_1f_2f() {
    let pkg = sim::load(&sim::synthetic_station());
    let mut b = ScenarioBuilder::new(&pkg, SimConfig::default(), sim::node(&pkg, corridor_a(B2F, 3)));
    b.wait(5_000);
    b.walk_ids(&[corridor_a(B2F, 4), corridor_a(B2F, 5), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]);
    b.ride_id(landing(F1, EV_MAIN), ConnectorKind::Elevator);
    // Doors open on 1F; nobody gets out.
    b.wait(6_000);
    b.ride_id(landing(F2, EV_MAIN), ConnectorKind::Elevator);
    b.walk_ids(&[corridor_a(F2, 6), corridor_a(F2, 7), corridor_a(F2, 8), corridor_a(F2, 9)]);
    b.wait(10_000);
    b.trains(2_000, 20_000, 7_000);
    let scenario = b.finish();
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut saw_1f_unlocked = false;
    let mut saw_1f_stopped = false;
    let mut saw_2f_locked = false;
    let m = replay(
        &mut engine,
        &mask,
        &scenario,
        500,
        |work| work(),
        |_, est| {
            if est.level_id == sim::LEVEL_1F.0 {
                // Arena 3 Verdict §2 item 4: intermediate elevator stops report 1F
                // with `floor_locked = false` so Trip fires WrongStop without locking 1F.
                assert!(!est.floor_locked, "intermediate stop 1F must not lock floor: {est:?}");
                saw_1f_unlocked = true;
                if est.vertical.mode == knz_position::VerticalMode::Stopped && est.vertical.in_cab {
                    saw_1f_stopped = true;
                }
            }
            if est.level_id == sim::LEVEL_2F.0 && est.floor_locked {
                saw_2f_locked = true;
            }
        },
    );
    assert_eq!(m.false_floor_jumps, 0, "{:?}", m.floor_trace);
    let floors: Vec<u16> = m.floor_trace.iter().map(|&(_, g)| g).collect();
    assert_eq!(floors, vec![group(&pkg, corridor_a(F1, 0)), group(&pkg, corridor_a(F2, 0))], "B2F → 1F → 2F with no bounce");
    assert!(saw_1f_unlocked, "intermediate stop must report 1F with floor_locked=false");
    assert!(saw_1f_stopped, "intermediate stop must classify VerticalMode::Stopped with in_cab=true");
    assert!(saw_2f_locked, "final stop 2F must lock floor");
    assert_eq!(m.missed_transitions, 0);
    assert!(m.transition_latency_ms.iter().all(|&l| l <= 6_000), "{:?}", m.transition_latency_ms);
    assert!(m.floor_accuracy > 0.97, "{}", m.floor_accuracy);
}

#[test]
fn stairs_b1f_to_1f() {
    let pkg = sim::load(&sim::synthetic_station());
    let mut b = ScenarioBuilder::new(&pkg, SimConfig::default(), sim::node(&pkg, corridor_a(B1F, 5)));
    b.wait(5_000);
    b.walk_ids(&[corridor_a(B1F, 6), corridor_a(B1F, 7), corridor_a(B1F, 8), corridor_a(B1F, 9), landing(B1F, STAIRS_B1_1F), landing(F1, STAIRS_B1_1F)]);
    b.walk_ids(&[corridor_b(F1, 9), corridor_b(F1, 10), corridor_b(F1, 11), corridor_b(F1, 12)]);
    b.wait(10_000);
    let scenario = b.finish();
    let m = run(&scenario);
    assert_eq!(m.false_floor_jumps, 0, "{:?}", m.floor_trace);
    assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![group(&pkg, corridor_a(F1, 0))]);
    assert!(m.transition_latency_ms.iter().all(|&l| l <= 6_000), "{:?}", m.transition_latency_ms);
    assert!(m.rmse_m < 4.0, "{}", m.rmse_m);
}

#[test]
fn escalator_1f_to_2f() {
    let pkg = sim::load(&sim::synthetic_station());
    let mut b = ScenarioBuilder::new(&pkg, SimConfig::default(), sim::node(&pkg, corridor_a(F1, 0)));
    b.wait(5_000);
    b.walk_ids(&[corridor_a(F1, 1), corridor_a(F1, 2), corridor_a(F1, 3), landing(F1, ESC_1F_2F_UP)]);
    b.ride_id(landing(F2, ESC_1F_2F_UP), ConnectorKind::Escalator);
    b.walk_ids(&[corridor_b(F2, 3), corridor_b(F2, 4), corridor_b(F2, 5), corridor_b(F2, 6)]);
    b.wait(10_000);
    let scenario = b.finish();
    let m = run(&scenario);
    assert_eq!(m.false_floor_jumps, 0, "{:?}", m.floor_trace);
    assert_eq!(m.floor_trace.iter().map(|&(_, g)| g).collect::<Vec<_>>(), vec![group(&pkg, corridor_a(F2, 0))]);
    assert!(m.transition_latency_ms.iter().all(|&l| l <= 6_000), "{:?}", m.transition_latency_ms);
}

/// A train every 4–8 s for minutes on end (far busier than any real
/// platform), singles and doubles, while loitering at the stairs and the
/// elevator: still not one storey change.
#[test]
fn relentless_trains_never_change_floor() {
    let pkg = sim::load(&sim::synthetic_station());
    let (mut injected, mut rejected) = (0, 0);
    for seed in 1..=20u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed: 100 + seed, ..SimConfig::default() }, sim::node(&pkg, corridor_a(B2F, 4)));
        b.wait(20_000);
        let walk: Vec<u32> = (4..=11).chain((5..=10).rev()).map(|i| corridor_a(B2F, i)).collect();
        b.walk_ids(&walk);
        b.walk_ids(&[corridor_a(B2F, 11), landing(B2F, sim::STAIRS_B2_B1)]).wait(25_000);
        b.walk_ids(&[corridor_a(B2F, 11), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]).wait(25_000);
        let end = b.now_ms();
        b.trains(3_000, end, 4_000 + (seed as i64 % 5) * 1_000);
        let m = run_quiet(&b.finish());
        assert_eq!(m.false_floor_jumps, 0, "seed {seed}: {:?}", m.floor_trace);
        assert!(m.floor_trace.is_empty(), "seed {seed}: {:?}", m.floor_trace);
        injected += m.spikes_injected;
        rejected += m.spikes_rejected as usize;
    }
    eprintln!("{rejected} of {injected} waves rejected outright (the rest merged with a neighbour)");
    assert!(injected > 1_000);
}

fn run_quiet(scenario: &Scenario) -> ReplayMetrics {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg, EngineConfig::default());
    replay(&mut engine, &mask, scenario, 500, |work| work(), |_, _| {})
}

/// Phones do not sample evenly: 1 Hz while calm, a 10 Hz burst when the
/// sensor hub feels something. Here every burst lands on a 2.5 s ±2.0 hPa
/// piston wave, so by sample count the wave dominates the 6 s window; the
/// time-weighted median still holds the floor.
#[test]
fn irregular_sampling_bursting_on_piston_waves_never_changes_floor() {
    let pkg = sim::load(&sim::synthetic_station());
    for seed in 1..=6u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed: 300 + seed, ..SimConfig::default() }, sim::node(&pkg, corridor_a(B2F, 4)));
        b.wait(15_000);
        b.walk_ids(&[
            corridor_a(B2F, 5),
            corridor_a(B2F, 6),
            corridor_a(B2F, 7),
            corridor_a(B2F, 8),
            corridor_a(B2F, 9),
            corridor_a(B2F, 10),
            corridor_a(B2F, 11),
        ]);
        b.walk_ids(&[landing(B2F, sim::STAIRS_B2_B1)]).wait(20_000);
        b.walk_ids(&[corridor_a(B2F, 11), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]).wait(20_000);
        let end = b.now_ms();
        let mut waves = Vec::new();
        let mut t = 4_000;
        while t + 2_500 < end {
            // The train pushes the air in, then drags it out.
            b.spike(t, 1_250, 2.0).spike(t + 1_250, 1_250, -2.0);
            waves.push(t - 300..t + 2_800);
            t += 8_000 + (seed as i64 % 3) * 1_000;
        }
        let mut scenario = b.finish();
        scenario.events.retain(|event| match event {
            SimEvent::Baro(sample) => sample.timestamp_ms % 1_000 == 0 || waves.iter().any(|w| w.contains(&sample.timestamp_ms)),
            _ => true,
        });
        let m = run_quiet(&scenario);
        assert_eq!(m.false_floor_jumps, 0, "seed {seed}: {:?}", m.floor_trace);
        assert!(m.floor_trace.is_empty(), "seed {seed}: {:?}", m.floor_trace);
        assert!((m.floor_accuracy - 1.0).abs() < 1e-6, "seed {seed}: {}", m.floor_accuracy);
    }
}

/// Replays `scenario` and returns the metrics, the reseed count, and every
/// estimate after `after_ms` as (time, level id, floor confidence).
fn replay_traced(
    pkg: &std::sync::Arc<knz_core::LoadedPackage>,
    scenario: &Scenario,
    config: EngineConfig,
    after_ms: i64,
) -> (ReplayMetrics, u32, Vec<(i64, String, f32)>) {
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), config);
    let mut trace = Vec::new();
    let m = replay(
        &mut engine,
        &mask,
        scenario,
        500,
        |work| work(),
        |_, e| {
            if e.timestamp_ms > after_ms {
                trace.push((e.timestamp_ms, e.level_id.clone(), e.floor_confidence));
            }
        },
    );
    (m, engine.stats().divergence_reseeds, trace)
}

/// Short-counted steps down the stairs and along the platform leave the beam
/// well over `branch_radius_m` of walking short of the elevator the
/// traveller then rides. The barometer confirms the climb, but no state can
/// branch to it, and the beam's mass even flees back up the stairs. The
/// engine must notice the divergence, reseed at the vertical connectors that
/// reach the barometer's height, and report the arrival floor.
#[test]
fn stair_drift_then_an_elevator_ride_recovers_through_a_divergence_reseed() {
    let pkg = sim::load(&sim::synthetic_station());
    for (to, level) in [(F1, sim::LEVEL_1F.0), (F2, sim::LEVEL_2F.0)] {
        let config = SimConfig { step_length_bias: -0.6, heading_noise_deg: 4.0, ..SimConfig::default() };
        let mut b = ScenarioBuilder::new(&pkg, config, sim::node(&pkg, corridor_b(B1F, 11)));
        b.wait(5_000);
        b.walk_ids(&[landing(B1F, sim::STAIRS_B2_B1), landing(B2F, sim::STAIRS_B2_B1), corridor_a(B2F, 11)]);
        b.walk_ids(&[corridor_a(B2F, 10), corridor_a(B2F, 9), corridor_a(B2F, 8), corridor_a(B2F, 7), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]);
        let ride = b.now_ms();
        b.ride_id(landing(to, EV_MAIN), ConnectorKind::Elevator);
        b.wait(20_000);
        let scenario = b.finish();

        let (stuck, reseeds, _) = replay_traced(&pkg, &scenario, EngineConfig { divergence_ms: i64::MAX, ..EngineConfig::default() }, ride);
        assert_eq!(reseeds, 0);
        assert_eq!(stuck.missed_transitions, 1, "{level}: the drift must reproduce the stuck lock: {:?}", stuck.floor_trace);

        let (m, reseeds, trace) = replay_traced(&pkg, &scenario, EngineConfig::default(), ride);
        assert_eq!(reseeds, 1, "{level}: one reseed per confirmed transition");
        assert_eq!(m.missed_transitions, 0, "{level}: {:?}", m.floor_trace);
        assert_eq!(m.false_floor_jumps, 0, "{level}: {:?}", m.floor_trace);
        assert_eq!(m.floor_trace.last().map(|&(_, g)| g), Some(group(&pkg, corridor_a(to, 0))), "{level}");
        let last = trace.last().expect("estimates after the ride");
        assert_eq!(last.1, level);
        assert!(last.2 > 0.9, "{level}: confident once the beam agrees with the barometer: {last:?}");
    }
}

/// Drift along a corridor with no connector in branch reach keeps a fully
/// confident lock on the boarding floor through the ride. With no connector
/// able to explain the climb either, the lock stays put but stops claiming
/// certainty once the divergence has lasted `divergence_ms`.
#[test]
fn a_climb_no_state_can_follow_caps_floor_confidence() {
    let pkg = sim::load(&sim::synthetic_station());
    let config = SimConfig { step_length_bias: -0.6, heading_noise_deg: 4.0, ..SimConfig::default() };
    let mut b = ScenarioBuilder::new(&pkg, config, sim::node(&pkg, corridor_b(B2F, 0)));
    b.wait(5_000);
    let walk: Vec<u32> = (1..=6).map(|i| corridor_b(B2F, i)).chain([corridor_a(B2F, 6), landing(B2F, EV_MAIN)]).collect();
    b.walk_ids(&walk);
    let ride = b.now_ms();
    b.ride_id(landing(F1, EV_MAIN), ConnectorKind::Elevator);
    let arrived = b.now_ms();
    b.wait(20_000);
    let scenario = b.finish();

    let defaults = EngineConfig::default();
    let (m, reseeds, trace) = replay_traced(&pkg, &scenario, EngineConfig { divergence_max_connectors: 0, ..EngineConfig::default() }, ride);
    assert_eq!(reseeds, 0);
    assert_eq!(m.false_floor_jumps, 0, "{:?}", m.floor_trace);
    assert!(trace.iter().all(|(_, level, _)| level == sim::LEVEL_B2F.0), "the lock never jumps without a state to carry it");
    assert!(trace.iter().any(|&(_, _, c)| c > 0.99), "confident before the divergence: {trace:?}");
    let doubting: Vec<f32> = trace.iter().filter(|&&(t, _, _)| t >= arrived + defaults.divergence_ms).map(|&(_, _, c)| c).collect();
    assert!(!doubting.is_empty() && doubting.iter().all(|&c| c <= defaults.diverged_floor_confidence + 1e-6), "{trace:?}");

    // The same walk with the reseed enabled reaches 1F.
    let (m, reseeds, _) = replay_traced(&pkg, &scenario, defaults, ride);
    assert_eq!((reseeds, m.missed_transitions, m.false_floor_jumps), (1, 0, 0), "{:?}", m.floor_trace);
}

/// S-4: a slow escalator climb never trips the barometer filter's
/// transition detector (the ramp stays inside its gate), so a divergence
/// watch armed only on a confirmed transition never starts. Short-counted
/// steps leave the beam far over `branch_radius_m` from the escalator, and
/// the only other way up is out of reach too. The settled mismatch alone
/// must arm the watch, reseed, and lock 2F.
#[test]
fn a_slow_escalator_climb_after_drift_recovers_through_a_divergence_reseed() {
    let pkg = sim::load(&sim::synthetic_station());
    let config = SimConfig { step_length_bias: -0.6, heading_noise_deg: 4.0, ..SimConfig::default() };
    let mut b = ScenarioBuilder::new(&pkg, config, sim::node(&pkg, corridor_b(F1, 12)));
    b.wait(5_000);
    let walk: Vec<u32> = (3..=11).rev().map(|i| corridor_b(F1, i)).chain([corridor_a(F1, 3), landing(F1, ESC_1F_2F_UP)]).collect();
    b.walk_ids(&walk);
    let ride = b.now_ms();
    b.ride_id(landing(F2, ESC_1F_2F_UP), ConnectorKind::Escalator);
    b.walk_ids(&[corridor_b(F2, 3), corridor_b(F2, 4)]);
    b.wait(20_000);
    let scenario = b.finish();

    let (stuck, reseeds, _) = replay_traced(&pkg, &scenario, EngineConfig { divergence_ms: i64::MAX, ..EngineConfig::default() }, ride);
    assert_eq!(reseeds, 0);
    assert_eq!(stuck.missed_transitions, 1, "the drift must reproduce the stuck lock: {:?}", stuck.floor_trace);

    let (m, reseeds, trace) = replay_traced(&pkg, &scenario, EngineConfig::default(), ride);
    assert_eq!(reseeds, 1);
    assert_eq!((m.missed_transitions, m.false_floor_jumps), (0, 0), "{:?}", m.floor_trace);
    assert_eq!(m.floor_trace.last().map(|&(_, g)| g), Some(group(&pkg, corridor_a(F2, 0))));
    let last = trace.last().expect("estimates after the ride");
    assert_eq!(last.1, sim::LEVEL_2F.0);
    assert!(last.2 > 0.9, "confident once the beam agrees with the barometer: {last:?}");
}

/// The engine pinned on B2F corridor B, far from every connector, then
/// carried to B1F's height: the barometer settles on the new storey, the
/// beam cannot follow, and after `divergence_ms` the watch caps the floor
/// confidence (and reseeds, if allowed to). Returns the engine and the
/// time of the last input.
fn diverged_on_b2f(config: EngineConfig) -> (std::sync::Arc<knz_core::LoadedPackage>, GraphOverlayMask, PositionEngine, i64) {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), config);
    let base = 1_000.0f32;
    let at = |z: f32| knz_position::baro::pressure_at_height(base, z);
    let z_b2f = pkg.graph().node_xyz(sim::node(&pkg, corridor_b(B2F, 0)))[2];
    let z_b1f = pkg.graph().node_xyz(sim::node(&pkg, corridor_b(B1F, 0)))[2];
    engine.scan_anchor(&mask, &format!("node:{}", corridor_b(B2F, 0)), 0, Some(at(z_b2f))).unwrap();
    let mut t = 0;
    while t < 3_000 {
        t += 100;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: at(z_b2f) });
    }
    // An elevator-fast change of 5.5 m, then a long plateau, cut off right
    // after the reseed (if any): the next barometer update would settle
    // the divergence on its own.
    while t < 30_000 && engine.stats().divergence_reseeds == 0 {
        t += 100;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: at(z_b1f) });
    }
    (pkg, mask, engine, t)
}

/// S-4: the floor lock moving onto the storey the barometer reports ends
/// the doubt about the storey left. A switch committed by a step must
/// report the new storey's own confidence at once, not the capped one
/// until the next barometer update.
#[test]
fn a_floor_switch_committed_by_a_step_clears_the_divergence_cap() {
    let defaults = EngineConfig::default();
    // Barometer updates reach the HMM rarely: the switch is committed by steps.
    let (pkg, mask, mut engine, t) = diverged_on_b2f(EngineConfig { floor_switch_ticks: 3, ..defaults });
    assert_eq!(engine.stats().divergence_reseeds, 1, "the reseed put states on B1F");
    let b1f = group(&pkg, corridor_b(B1F, 0));
    let before = engine.estimate().unwrap().clone();
    assert_eq!(engine.locked_floor(), Some(group(&pkg, corridor_b(B2F, 0))), "{before:?}");
    assert!(before.floor_confidence <= defaults.diverged_floor_confidence + 1e-6, "capped while diverged: {before:?}");
    let mut switched = None;
    for k in 1..=10 {
        let step = PdrStep::simple(t + k * 100, 0.7, 0.0, 20.0);
        let out = engine.on_step(&mask, step).unwrap();
        if engine.locked_floor() == Some(b1f) {
            switched = Some(out);
            break;
        }
    }
    let switched = switched.unwrap_or_else(|| panic!("steps never moved the lock to B1F; before: {before:?}"));
    assert_eq!(switched.level_id, sim::LEVEL_B1F.0);
    assert!(switched.floor_confidence > defaults.diverged_floor_confidence, "still capped after the switch: {switched:?}");
}

/// S-4: a radio relocalisation re-places the beam, so the cap measured
/// against the old beam no longer applies, and the switch it leads to
/// reports the new storey's own confidence on the radio fix that commits it.
#[test]
fn a_radio_relocalisation_clears_the_divergence_cap() {
    let defaults = EngineConfig::default();
    // No connector may be reseeded: the beam stays stranded and capped.
    let (pkg, mask, mut engine, t) = diverged_on_b2f(EngineConfig { divergence_max_connectors: 0, ..defaults });
    assert_eq!(engine.stats().divergence_reseeds, 0);
    let capped = engine.estimate().unwrap().clone();
    assert_eq!(capped.level_id, sim::LEVEL_B2F.0);
    assert!(capped.floor_confidence <= defaults.diverged_floor_confidence + 1e-6, "{capped:?}");

    // Wi-Fi RTT keeps placing the traveller at B1F's escalator top.
    let [lon, lat] = knz_position::radio::to_lon_lat(&pkg, 10.0, 18.0);
    let fix = |timestamp_ms| knz_position::RadioObservation {
        timestamp_ms,
        lon,
        lat,
        level_id: Some(sim::LEVEL_B1F.0.into()),
        floor_level: None,
        heading_deg: None,
        accuracy_m: 1.0,
        source: knz_position::RadioSource::WifiRtt,
    };
    let b1f = group(&pkg, corridor_b(B1F, 0));
    let mut relocalized = false;
    for k in 1..=12 {
        let out = engine.on_radio(&mask, &fix(t + k * 200)).unwrap();
        let verdict = out.radio.map(|r| r.verdict);
        relocalized |= verdict == Some(knz_position::types::RadioVerdict::Relocalized);
        if engine.locked_floor() == Some(b1f) {
            assert!(relocalized, "fix {k}: the lock moved without a relocalisation");
            assert_eq!(out.level_id, sim::LEVEL_B1F.0);
            assert!(out.floor_confidence > defaults.diverged_floor_confidence, "fix {k}: still capped after the switch: {out:?}");
            return;
        }
    }
    panic!("radio never moved the lock to B1F: {:?}", engine.estimate());
}

/// Authored connector exit bearings (`end_bearing_deg` for `from → to`,
/// `start_bearing_deg` for `to → from`) immediately re-lock gyro yaw on the
/// very first step leaving an elevator — before any 8 m corridor alignment run.
#[test]
fn connector_exit_bearing_relocks_gyro_yaw_on_first_step() {
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, LEVEL_1F, LEVEL_2F, NOW_MS};
    use knz_position::baro::pressure_at_height;
    use knz_position::types::{BaroSample, PdrStep};
    use serde_json::json;

    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -4.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    // Short 4 m corridor east on 2F (below the 8 m corridor-alignment threshold).
    g.node(4, 4.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "width_m": 3.0 }));
    g.edge(
        2,
        3,
        json!({
            "connector": "elevator",
            "step_free": true,
            "asset_id": "ev-bearing",
            "start_bearing_deg": 180.0,
            "end_bearing_deg": 90.0
        }),
    );
    g.edge(3, 4, json!({ "width_m": 3.0 }));

    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-exit-yaw",
            "name": { "ja": "模擬出口方位", "en": "Simulated Exit Bearing" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [
                { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/0.glb" },
                { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": LEVEL_2F.1, "glb_path": "3d/1.glb" }
            ],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic exit-bearing yaw lock fixture"],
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
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());

    // Calibrate barometer at 1F and seed gyro with a +35° offset error:
    // true map heading = yaw_rel + 0°, but initial mag seeds bias = +35°.
    let p_1f = 1_013.25_f32;
    let p_2f = pressure_at_height(p_1f, (LEVEL_2F.1 - LEVEL_1F.1) as f32);
    for k in 0..10 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 200, pressure_hpa: p_1f });
    }
    engine.pin_node(&mask, sim::node(&pkg, 2), 2_000);
    // One gyro step at 1F with magnetometer biased +35° (and vetoed thereafter by steel).
    engine.on_step(
        &mask,
        PdrStep {
            timestamp_ms: 2_200,
            step_length_m: 0.5,
            heading_deg: 35.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(0.0),
            pose_changed: false,
            mag_field_ut: Some(45.0),
        },
    );
    let offset_before = engine.heading_filter().offset_deg();
    assert!((offset_before - 35.0).abs() < 2.0, "expected ~+35° initial gyro offset, got {offset_before}");

    // Ride elevator up to 2F (smooth ramp + plateau).
    let mut t = 2_400;
    for k in 1..=20 {
        let u = k as f32 / 20.0;
        let p = p_1f + (p_2f - p_1f) * u;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
        t += 200;
    }
    for _ in 0..30 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
        t += 200;
    }
    assert_eq!(engine.estimate().unwrap().level_id, LEVEL_2F.0, "elevator must commit 2F");

    // Take ONE single step out of the elevator facing East (true yaw_rel = 90°),
    // with magnetometer vetoed (120 µT steel) so only the authored exit bearing can correct yaw!
    engine.on_step(
        &mask,
        PdrStep {
            timestamp_ms: t + 200,
            step_length_m: 0.7,
            heading_deg: 125.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(90.0),
            pose_changed: false,
            mag_field_ut: Some(120.0),
        },
    );
    let offset_after_up = engine.heading_filter().offset_deg();
    assert!(offset_after_up.abs() < 12.0, "1st exit step with end_bearing_deg=90° must pull +35° offset close to 0°, got {offset_after_up}");

    // Now test reversed traversal (2F → 1F, exiting at `from` with start_bearing_deg = 180°):
    // re-introduce a -30° offset error via pose reset + biased seed, ride back down, step South.
    let mut engine_down = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..10 {
        engine_down.on_barometer(&mask, BaroSample { timestamp_ms: k * 200, pressure_hpa: p_2f });
    }
    engine_down.pin_node(&mask, sim::node(&pkg, 3), 2_000);
    engine_down.on_step(
        &mask,
        PdrStep {
            timestamp_ms: 2_200,
            step_length_m: 0.5,
            heading_deg: 150.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(180.0),
            pose_changed: false,
            mag_field_ut: Some(45.0),
        },
    );
    let offset_before_down = engine_down.heading_filter().offset_deg();
    assert!((offset_before_down + 30.0).abs() < 2.0, "expected ~-30° initial offset, got {offset_before_down}");
    let mut td = 2_400;
    for k in 1..=20 {
        let u = k as f32 / 20.0;
        let p = p_2f + (p_1f - p_2f) * u;
        engine_down.on_barometer(&mask, BaroSample { timestamp_ms: td, pressure_hpa: p });
        td += 200;
    }
    for _ in 0..30 {
        engine_down.on_barometer(&mask, BaroSample { timestamp_ms: td, pressure_hpa: p_1f });
        td += 200;
    }
    assert_eq!(engine_down.estimate().unwrap().level_id, LEVEL_1F.0, "elevator down must commit 1F");
    engine_down.on_step(
        &mask,
        PdrStep {
            timestamp_ms: td + 200,
            step_length_m: 0.7,
            heading_deg: 150.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(180.0),
            pose_changed: false,
            mag_field_ut: Some(120.0),
        },
    );
    let offset_after_down = engine_down.heading_filter().offset_deg();
    assert!(
        offset_after_down.abs() < 12.0,
        "1st exit step on reversed ride with start_bearing_deg=180° must pull -30° offset close to 0°, got {offset_after_down}"
    );

    // S1 regression: when the exit step runs BEFORE barometer floor-lock commits,
    // the later barometer commit must not re-arm `pending_exit_bearing_deg` and
    // apply the exit bearing a second time on a subsequent step in a turned direction.
    let mut engine_early = PositionEngine::new(pkg.clone(), EngineConfig { floor_switch_ticks: 3, ..EngineConfig::default() });
    for k in 0..10 {
        engine_early.on_barometer(&mask, BaroSample { timestamp_ms: k * 200, pressure_hpa: p_1f });
    }
    engine_early.pin_node(&mask, sim::node(&pkg, 2), 2_000);
    engine_early.on_step(
        &mask,
        PdrStep {
            timestamp_ms: 2_200,
            step_length_m: 0.5,
            heading_deg: 35.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(0.0),
            pose_changed: false,
            mag_field_ut: Some(45.0),
        },
    );
    // Slowly ascend to 2F (avoiding fast-wave quarantine so `baro_confirmed` stays false
    // and `floor_switch_ticks = 3` holds `locked == 1F` until 3 settled baro updates).
    let mut te = 2_400;
    for k in 1..=90 {
        let p = p_1f + (p_2f - p_1f) * (k as f32 / 90.0);
        engine_early.on_barometer(&mask, BaroSample { timestamp_ms: te, pressure_hpa: p });
        te += 200;
    }
    assert_eq!(engine_early.estimate().unwrap().level_id, LEVEL_1F.0, "floor lock must still be 1F before 3 settled ticks");
    // Step out of the elevator facing East (90°): applies exit bearing once before floor lock commits.
    engine_early.on_step(
        &mask,
        PdrStep {
            timestamp_ms: te + 200,
            step_length_m: 0.7,
            heading_deg: 125.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(90.0),
            pose_changed: false,
            mag_field_ut: Some(120.0),
        },
    );
    let offset_once = engine_early.heading_filter().offset_deg();
    assert!(offset_once.abs() < 12.0, "early exit step must apply exit bearing: {offset_once}");
    // Now feed barometer plateau ticks so floor lock commits 2F later.
    te += 400;
    for _ in 0..25 {
        engine_early.on_barometer(&mask, BaroSample { timestamp_ms: te, pressure_hpa: p_2f });
        te += 200;
    }
    assert_eq!(engine_early.estimate().unwrap().level_id, LEVEL_2F.0);
    // User turns North (0°) and takes a step: if exit bearing (90°) had been re-armed
    // on commit, it would pull offset toward +90° (or shift it sharply away from `offset_once`).
    engine_early.on_step(
        &mask,
        PdrStep {
            timestamp_ms: te + 200,
            step_length_m: 0.7,
            heading_deg: 0.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(0.0),
            pose_changed: false,
            mag_field_ut: Some(120.0),
        },
    );
    let offset_after_turn = engine_early.heading_filter().offset_deg();
    assert!(
        (offset_after_turn - offset_once).abs() < 10.0,
        "barometer commit after early exit step must not re-apply exit bearing: before={offset_once}, after={offset_after_turn}"
    );
}

/// Regression for terminal elevator plateau: while the rider waits in-cab at
/// the committed destination landing for >= 3 s (multiple `on_barometer` ticks),
/// `pending_exit_bearing_deg` must NOT be wiped before the first step out.
/// The 2F landing opens into a perpendicular N/S T-concourse so generic flat
/// corridor alignment cannot match `end_bearing_deg = 90°` or mask a wipe.
#[test]
fn terminal_elevator_plateau_preserves_authored_exit_bearing() {
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, LEVEL_1F, LEVEL_2F, NOW_MS};
    use knz_position::baro::pressure_at_height;
    use knz_position::types::{BaroSample, PdrStep};
    use serde_json::json;

    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -4.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    // Perpendicular N/S T-concourse on 2F (bearings 0° and 180°, neither is East 90°).
    g.node(4, 0.0, 4.0, LEVEL_2F, "walk");
    g.node(5, 0.0, -4.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "width_m": 3.0 }));
    g.edge(
        2,
        3,
        json!({
            "connector": "elevator",
            "step_free": true,
            "asset_id": "ev-plateau",
            "start_bearing_deg": 180.0,
            "end_bearing_deg": 90.0
        }),
    );
    g.edge(3, 4, json!({ "width_m": 3.0 }));
    g.edge(3, 5, json!({ "width_m": 3.0 }));

    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-elev-plateau-exit",
            "name": { "ja": "模擬待機出口方位", "en": "Simulated Plateau Exit Bearing" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [
                { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/0.glb" },
                { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": LEVEL_2F.1, "glb_path": "3d/1.glb" }
            ],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic terminal elevator plateau fixture"],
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
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());

    let p_1f = 1_013.25_f32;
    let p_2f = pressure_at_height(p_1f, (LEVEL_2F.1 - LEVEL_1F.1) as f32);
    for k in 0..10 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 200, pressure_hpa: p_1f });
    }
    engine.pin_node(&mask, sim::node(&pkg, 2), 2_000);
    // Seed gyro with +35° bias error (true map heading = yaw_rel + 0°).
    engine.on_step(
        &mask,
        PdrStep {
            timestamp_ms: 2_200,
            step_length_m: 0.5,
            heading_deg: 35.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(0.0),
            pose_changed: false,
            mag_field_ut: Some(45.0),
        },
    );
    assert!((engine.heading_filter().offset_deg() - 35.0).abs() < 2.0);

    // Ride elevator up to 2F and wait until 2F commits.
    let mut t = 2_400;
    for k in 1..=20 {
        let p = p_1f + (p_2f - p_1f) * (k as f32 / 20.0);
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
        t += 200;
    }
    let mut committed = false;
    for _ in 0..30 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
        t += 200;
        if engine.estimate().unwrap().level_id == LEVEL_2F.0 {
            committed = true;
            break;
        }
    }
    assert!(committed, "elevator must commit 2F");

    // Hold a 4-second barometer plateau AFTER commit while still parked in-cab (`in_cab == true`)
    // so `on_barometer` runs `track_connector_edge()` multiple times before doors open.
    for _ in 0..20 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
        t += 200;
    }

    // First step out facing East (`yaw_rel = 90°`) with mag vetoed (120 µT).
    // Because the 2F concourse edges are N (0°) and S (180°), ONLY a preserved
    // `pending_exit_bearing_deg = Some(90.0)` can pull the +35° bias close to 0°.
    engine.on_step(
        &mask,
        PdrStep {
            timestamp_ms: t + 200,
            step_length_m: 0.7,
            heading_deg: 125.0,
            heading_accuracy_deg: 25.0,
            heading_true: true,
            yaw_rel_deg: Some(90.0),
            pose_changed: false,
            mag_field_ut: Some(120.0),
        },
    );
    let offset_after = engine.heading_filter().offset_deg();
    assert!(offset_after.abs() < 12.0, "4 s terminal plateau must preserve authored end_bearing_deg=90° for 1st exit step, got offset {offset_after}");
}

#[test]
fn floor_change_rejected_more_than_half_storey_away_with_nonzero_anchor() {
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
    use knz_position::baro::pressure_at_height;
    use knz_position::types::{BaroSample, PdrStep};
    use serde_json::json;

    let anchor_elev_m = 35.0;
    let l1 = ("level-1f", anchor_elev_m);
    let l2 = ("level-2f", anchor_elev_m + 3.6);
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, l1, "walk");
    g.node(2, 3.0, 0.0, l1, "landing");
    g.node(3, 9.0, 0.0, l2, "landing");
    g.node(4, 35.0, 0.0, l2, "walk");
    g.edge(1, 2, json!({ "width_m": 3.0 }));
    g.edge(2, 3, json!({ "connector": "stairs", "width_m": 2.0 }));
    g.edge(3, 4, json!({ "width_m": 3.0 }));

    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-nonzero-anchor-half-storey",
            "name": { "ja": "模擬高さ確認", "en": "Synthetic Nonzero Anchor" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": anchor_elev_m },
            "frame": "station-local-tp",
            "floors": [
                { "level_id": l1.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": l1.1, "glb_path": "3d/0.glb" },
                { "level_id": l2.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": l2.1, "glb_path": "3d/1.glb" }
            ],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic non-zero anchor floor-lock fixture"],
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
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());

    let p_1f = 1_013.25_f32;
    // Half a storey is 1.8 m; 1.7 m is 1.9 m away from 2F (3.6 m), which must be rejected.
    let target_too_low_z = 1.7_f32;
    let p_too_low = pressure_at_height(p_1f, target_too_low_z);
    let p_2f = pressure_at_height(p_1f, 3.6);

    for k in 0..10 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 200, pressure_hpa: p_1f });
    }
    engine.pin_node(&mask, sim::node(&pkg, 2), 2_000);

    // Walk up the stairs and well along the 2F corridor so the beam is settled on 2F far from the stairs.
    let mut t = 2_600;
    for _ in 0..35 {
        engine.on_step(
            &mask,
            PdrStep {
                timestamp_ms: t,
                step_length_m: 0.7,
                heading_deg: 90.0,
                heading_accuracy_deg: 10.0,
                heading_true: true,
                yaw_rel_deg: None,
                pose_changed: false,
                mag_field_ut: Some(45.0),
            },
        );
        t += 500;
    }
    // Smoothly move barometer to 1.7 m (1.9 m below 2F — more than half of the 3.6 m storey gap) and settle.
    for k in 1..=10 {
        let z_step = target_too_low_z * (k as f32 / 10.0);
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: pressure_at_height(p_1f, z_step) });
        t += 200;
    }
    for _ in 0..65 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_too_low });
        t += 200;
    }
    assert_eq!(engine.estimate().unwrap().level_id, l1.0, "barometer 1.9 m below 2F (> half of 3.6 m storey) must not commit 2F");

    // Once barometer smoothly reaches 2F (3.6 m), the floor change commits.
    for k in 1..=10 {
        let z_step = target_too_low_z + (3.6 - target_too_low_z) * (k as f32 / 10.0);
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: pressure_at_height(p_1f, z_step) });
        t += 200;
    }
    for _ in 0..65 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
        t += 200;
    }
    assert_eq!(engine.estimate().unwrap().level_id, l2.0, "barometer at 2F must commit 2F");
}

#[test]
fn short_escalator_one_step_stays_downstairs_and_walk_suggests_floor() {
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, LEVEL_1F, LEVEL_2F, NOW_MS};
    use knz_position::types::PdrStep;
    use serde_json::json;

    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 5.0, 0.0, LEVEL_1F, "escalator");
    // Escalator drawn only 0.3 m long horizontally while rising 5.0 m to 2F.
    g.node(3, 5.3, 0.0, LEVEL_2F, "escalator");
    g.node(4, 15.3, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({ "width_m": 3.0 }));
    let esc_edge_id = g.edge(2, 3, json!({ "connector": "escalator", "one_way": true, "width_m": 1.2 })) as u32;
    g.edge(3, 4, json!({ "width_m": 3.0 }));

    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-short-escalator",
            "name": { "ja": "模擬エスカレーター", "en": "Synthetic Short Escalator" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": [
                { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/0.glb" },
                { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": LEVEL_2F.1, "glb_path": "3d/1.glb" }
            ],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic short escalator fixture"],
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
    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let group_2f = sim::group_of(&pkg, sim::node(&pkg, 3));
    let esc_edge = pkg.graph().edge_index(esc_edge_id).unwrap();

    // Start at the foot of the escalator with no barometer.
    engine.pin_node(&mask, sim::node(&pkg, 2), 1_000);

    // One step past its foot must put no position guess upstairs.
    engine.on_step(
        &mask,
        PdrStep {
            timestamp_ms: 1_500,
            step_length_m: 0.7,
            heading_deg: 90.0,
            heading_accuracy_deg: 10.0,
            heading_true: true,
            yaw_rel_deg: None,
            pose_changed: false,
            mag_field_ut: Some(45.0),
        },
    );
    let graph = pkg.graph();
    let any_upstairs = engine.hmm().hypotheses().iter().any(|h| {
        let e = graph.edge(h.edge);
        let on_2f_edge = sim::group_of(&pkg, e.from) == group_2f && sim::group_of(&pkg, e.to) == group_2f;
        let at_top_of_esc = h.edge == esc_edge && h.t >= 0.99;
        on_2f_edge || at_top_of_esc
    });
    assert!(!any_upstairs, "one step past the foot of a 0.3 m escalator must put no guess upstairs: {:?}", engine.hmm().hypotheses());

    // Continuing to walk up the escalator without a barometer still ends in a 2F suggestion.
    let mut t = 2_000;
    for _ in 0..20 {
        engine.on_step(
            &mask,
            PdrStep {
                timestamp_ms: t,
                step_length_m: 0.7,
                heading_deg: 90.0,
                heading_accuracy_deg: 10.0,
                heading_true: true,
                yaw_rel_deg: None,
                pose_changed: false,
                mag_field_ut: Some(45.0),
            },
        );
        t += 500;
    }
    assert_eq!(
        engine.estimate().unwrap().suggested_level_id.as_deref(),
        Some(LEVEL_2F.0),
        "walking up a short escalator without a barometer must still suggest 2F"
    );
}
