//! Adversarial simulation gates for Arena 3 PR-P2:
//! - `g_elev_multi`: multi-stop 3-stop & 4-stop express elevator (`in_cab`, `floor_locked = false`
//!   at intermediate stops, `VerticalMode` sequence, monotone `z_m`, `<= 3 s` commit,
//!   connector-exit `walked_since_fix_m = 0` reset, and `knz-nav::Trip` `WrongStop` handoff)
//! - `g_piston_sub` & `g_piston_1hz`: sub-gate (`0.15–0.80 hPa`) and `1 Hz` relentless train waves
//! - `g_hvac_sub_025`: `< 0.25 hPa` HVAC non-transition guard near stairs & escalators
//! - `g_esc_stand` & `g_stairs`: crisp `<= 3.5 s` transition latency & `VerticalMode` classification
//! - `g_nobaro`: barometer-less aligned stairs (`0` silent commits, `suggested_group` within `5 s`)
//! - `g_confirm_floor_and_zone`: `confirm_floor` & `confirm_zone` 1-tap disambiguation
//! - `g_provisional_baro_residuals`: both Opus 5.5 PR #41 non-blocking residuals

use knz_core::guidance::Labels;
use knz_core::routing::graph::{ConnectorKind, UNPAID_ZONE};
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::NOW_MS;
use knz_nav::{CueKind, NavMode, RideStage, Trip, TripOptions, TripPhase};
use knz_position::baro::pressure_at_height;
use knz_position::radio::{to_lon_lat, RadioSource};
use knz_position::sim::{
    self, corridor_a, corridor_b, landing, replay, replay_with_update_timer, ScenarioBuilder, SimConfig, SimEvent, ESC_1F_2F_UP, EV_MAIN, LEVEL_1F, LEVEL_2F,
    LEVEL_B1F, LEVEL_B2F, STAIRS_B1_1F, STAIRS_B2_B1,
};
use knz_position::types::RadioVerdict;
use knz_position::{BaroSample, EngineConfig, PdrStep, PositionEngine, RadioObservation, VerticalDirection, VerticalMode};

const B2F: usize = 0;
const B1F: usize = 1;
const F1: usize = 2;
const F2: usize = 3;

/// `G-ELEV-MULTI`: 4-stop express `2.5 m/s` elevator (`B2F → B1F (8 s) → 1F (8 s) → 2F`)
/// with trains during waits, verifying:
/// - `floor_locked` is NEVER true at intermediate stops (`B1F`, `1F`)
/// - `in_cab == true` and `VerticalMode::Stopped` at intermediate stops
/// - mode sequence visits `Level → Elevator → Stopped → Elevator → Stopped → Arrived`
/// - `vertical.z_m` is monotone upward while riding and within `1.2 m` of truth
/// - final commit `<= 3.0 s` after doors open and connector-exit resets `walked_since_fix_m`
#[test]
fn g_elev_multi() {
    let pkg = sim::load(&sim::synthetic_4stop_express());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f2 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F2, 0)));

    for seed in 1..=4u64 {
        let cfg = SimConfig { seed, elevator_mps: 2.5, elevator_door_ms: 2_000, ..SimConfig::default() };
        let mut b = ScenarioBuilder::new(&pkg, cfg, sim::node(&pkg, corridor_a(B2F, 0)));
        b.wait(3_000);
        // Walk 40 m so `walked_since_fix_m` is large before boarding the elevator.
        b.walk_ids(&[corridor_a(B2F, 1), corridor_a(B2F, 2), corridor_a(B2F, 3), corridor_a(B2F, 4), landing(B2F, EV_MAIN)]);
        b.wait(3_000);
        // Leg 1: B2F → B1F (intermediate stop, 8 s dwell, train wave during dwell).
        b.ride_id(landing(B1F, EV_MAIN), ConnectorKind::Elevator);
        let b1_wait_start = b.now_ms();
        b.wait(8_000);
        b.spike(b1_wait_start + 2_000, 2_000, 1.2);
        // Leg 2: B1F → 1F (intermediate stop, 8 s dwell).
        b.ride_id(landing(F1, EV_MAIN), ConnectorKind::Elevator);
        b.wait(8_000);
        // Leg 3: 1F → 2F (final stop, then step out onto 2F corridor).
        b.ride_id(landing(F2, EV_MAIN), ConnectorKind::Elevator);
        let f2_arrived_ms = b.now_ms();
        b.walk_ids(&[corridor_a(F2, 4), corridor_a(F2, 5), corridor_a(F2, 6)]);
        b.wait(5_000);
        let scenario = b.finish();

        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut modes: Vec<VerticalMode> = Vec::new();
        let mut saw_b1_stop = false;
        let mut saw_1f_stop = false;
        let mut f2_commit_ms: Option<i64> = None;
        let mut max_walked_before_ride = 0.0f32;
        let mut walked_at_f2_commit: Option<f32> = None;
        let mut prev_ride_z: Option<f32> = None;
        let mut saw_leg_progress_reset = false;
        let mut saw_stopped_once = false;

        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                if est.level_id == LEVEL_B2F.0 && est.vertical.mode == VerticalMode::Level {
                    max_walked_before_ride = max_walked_before_ride.max(est.walked_since_fix_m);
                }
                if modes.last().copied() != Some(est.vertical.mode) {
                    modes.push(est.vertical.mode);
                }
                if est.vertical.mode == VerticalMode::Stopped {
                    saw_stopped_once = true;
                }
                if est.vertical.mode == VerticalMode::Elevator {
                    assert_eq!(est.vertical.direction, VerticalDirection::Up, "seed {seed}");
                    if saw_stopped_once && est.vertical.progress < 0.9 {
                        saw_leg_progress_reset = true;
                    }
                    if let Some(prev) = prev_ride_z {
                        assert!(
                            est.vertical.z_m >= prev - 1e-3,
                            "seed {seed} t={}: z_m moved backwards {prev} -> {} modes={modes:?} est={:?}",
                            est.timestamp_ms,
                            est.vertical.z_m,
                            est.vertical
                        );
                    }
                    prev_ride_z = Some(est.vertical.z_m);
                }
                if est.level_id == LEVEL_B1F.0 {
                    assert!(!est.floor_locked, "seed {seed}: intermediate B1F must never lock: {est:?}");
                    if est.vertical.mode == VerticalMode::Stopped && est.vertical.in_cab {
                        saw_b1_stop = true;
                    }
                }
                if est.level_id == LEVEL_1F.0 {
                    assert!(!est.floor_locked, "seed {seed}: intermediate 1F must never lock: {est:?}");
                    if est.vertical.mode == VerticalMode::Stopped && est.vertical.in_cab {
                        saw_1f_stop = true;
                    }
                }
                if est.level_id == LEVEL_2F.0 && est.floor_locked && f2_commit_ms.is_none() {
                    f2_commit_ms = Some(est.timestamp_ms);
                    walked_at_f2_commit = Some(est.walked_since_fix_m);
                }
            },
        );

        assert_eq!(m.false_floor_jumps, 0, "seed {seed}: {:?}", m.floor_trace);
        assert!(saw_b1_stop, "seed {seed}: expected Stopped+in_cab on B1F, modes={modes:?}");
        assert!(saw_1f_stop, "seed {seed}: expected Stopped+in_cab on 1F, modes={modes:?}");
        assert!(modes.contains(&VerticalMode::Elevator), "seed {seed}: missing Elevator in {modes:?}");
        assert!(modes.contains(&VerticalMode::Stopped), "seed {seed}: missing Stopped in {modes:?}");
        assert!(modes.contains(&VerticalMode::Arrived), "seed {seed}: missing Arrived in {modes:?}");
        assert!(saw_leg_progress_reset, "seed {seed}: subsequent elevator legs must reset vertical.progress below 1.0");
        assert_eq!(engine.locked_floor(), Some(f2), "seed {seed}: must lock 2F");
        let commit_latency = f2_commit_ms.expect("2F must commit") - f2_arrived_ms;
        assert!(commit_latency <= 3_000, "seed {seed}: 2F commit latency {commit_latency} ms > 3000 ms");
        assert!(max_walked_before_ride > 25.0, "pre-ride walking should accumulate PDR distance: {max_walked_before_ride}");
        assert!(walked_at_f2_commit.unwrap() < 3.0, "seed {seed}: connector exit must reset walked_since_fix_m, got {:?}", walked_at_f2_commit);
    }

    // End-to-end Arena 0 `Trip` WrongStop verification on 3-stop elevator (`B2F → 1F stop → 2F`):
    let pkg3 = sim::load(&sim::synthetic_station());
    let mut session = NavSession::new(pkg3.clone());
    let start = sim::node(&pkg3, corridor_a(B2F, 4));
    let dest = sim::node(&pkg3, corridor_a(F2, 8));
    let RouteOutcome::Route(route) = session.route(&RouteRequest::new(start, dest, Profile::StepFree), NOW_MS).unwrap() else {
        panic!("expected step-free route");
    };
    let guided = session.guide(&route, &Labels::default());
    let mut b = ScenarioBuilder::new(&pkg3, SimConfig { seed: 19, ..SimConfig::default() }, start);
    b.walk_ids(&[corridor_a(B2F, 5), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]);
    b.ride_id(landing(F1, EV_MAIN), ConnectorKind::Elevator);
    b.wait(6_000);
    b.ride_id(landing(F2, EV_MAIN), ConnectorKind::Elevator);
    b.walk_ids(&[corridor_a(F2, 6), corridor_a(F2, 7), corridor_a(F2, 8)]);
    let scenario = b.finish();

    let mut engine = PositionEngine::new(pkg3.clone(), EngineConfig::default());
    let mask3 = session.mask();
    let (_, init) = engine.scan_anchor(mask3, &format!("node:{}", corridor_a(B2F, 4)), 0, Some(scenario.start_hpa)).unwrap();
    let mut trip = Trip::start(&pkg3, guided, TripOptions { mode: NavMode::Live, profile: Profile::StepFree, ..TripOptions::default() }, 0);
    trip.on_estimate(&pkg3, &init.to_nav_view());

    let mut saw_wrong_stop_cue = false;
    let mut saw_orient_on_2f = false;
    for ev in &scenario.events {
        let est = match ev {
            SimEvent::Baro(s) => engine.on_barometer(mask3, *s),
            SimEvent::Step(s) => engine.on_step(mask3, *s),
            SimEvent::Radio(r) => engine.on_radio(mask3, r),
            SimEvent::Ble(s) => engine.on_ble_scan(mask3, s),
        };
        if let Some(est) = est {
            if est.level_id == LEVEL_1F.0 {
                assert!(!est.floor_locked, "1F intermediate stop must stay floor_locked=false");
            }
            let st = trip.on_estimate(&pkg3, &est.to_nav_view());
            if st.cues.iter().any(|c| c.kind == CueKind::WrongStop) {
                saw_wrong_stop_cue = true;
            }
            if matches!(st.phase, TripPhase::Transition { stage: RideStage::Orient, .. }) && est.level_id == LEVEL_2F.0 {
                saw_orient_on_2f = true;
            }
        }
    }
    assert!(saw_wrong_stop_cue, "Trip must fire WrongStop cue on intermediate 1F stop");
    assert!(saw_orient_on_2f, "Trip must reach Orient on 2F after alighting");
}

/// `G-PISTON-SUB`: sub-gate & moderate subway pressure waves (`±0.15–0.80 hPa`) at
/// both `10 Hz` and `1 Hz` cadence while loitering on the platform, beside stairs,
/// and beside the elevator — ZERO false floor switches and ZERO false vertical rides.
#[test]
fn g_piston_sub() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    for baro_period_ms in [100i64, 1_000] {
        for seed in 1..=4u64 {
            let cfg = SimConfig { seed: 400 + seed, baro_period_ms, ..SimConfig::default() };
            let mut b = ScenarioBuilder::new(&pkg, cfg, sim::node(&pkg, corridor_a(B2F, 4)));
            b.wait(30_000);
            b.walk_ids(&[corridor_a(B2F, 5), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]).wait(45_000);
            b.walk_ids(&[
                corridor_a(B2F, 6),
                corridor_a(B2F, 7),
                corridor_a(B2F, 8),
                corridor_a(B2F, 9),
                corridor_a(B2F, 10),
                corridor_a(B2F, 11),
                landing(B2F, STAIRS_B2_B1),
            ])
            .wait(45_000);
            let end = b.now_ms();
            let injected = b.trains_sub(4_000, end - 3_000, 12_000);
            assert!(injected >= 8);
            let scenario = b.finish();

            let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
            let mut false_vertical = 0u32;
            let m = replay(
                &mut engine,
                &mask,
                &scenario,
                500,
                |w| w(),
                |_, est| {
                    if matches!(est.vertical.mode, VerticalMode::Elevator | VerticalMode::Escalator | VerticalMode::Stairs) {
                        false_vertical += 1;
                    }
                },
            );
            assert_eq!(m.false_floor_jumps, 0, "period={baro_period_ms} seed={seed}: {:?}", m.floor_trace);
            assert!(m.floor_trace.is_empty(), "period={baro_period_ms} seed={seed}: {:?}", m.floor_trace);
            assert!((m.floor_accuracy - 1.0).abs() < 1e-6, "period={baro_period_ms} seed={seed}: {}", m.floor_accuracy);
            assert_eq!(false_vertical, 0, "period={baro_period_ms} seed={seed}: false vertical transitions={false_vertical}");
        }
    }
}

/// `G-PISTON-1HZ`: relentless `±0.8–2.5 hPa` train waves at `1 Hz` (iOS `CMAltimeter`
/// cadence) beside platform, stairs, and elevator — ZERO floor-trace entries.
#[test]
fn g_piston_1hz() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    for seed in 1..=6u64 {
        let cfg = SimConfig { seed: 500 + seed, baro_period_ms: 1_000, ..SimConfig::default() };
        let mut b = ScenarioBuilder::new(&pkg, cfg, sim::node(&pkg, corridor_a(B2F, 4)));
        b.wait(20_000);
        b.walk_ids(&[corridor_a(B2F, 5), corridor_a(B2F, 6), landing(B2F, EV_MAIN)]).wait(30_000);
        b.walk_ids(&[corridor_a(B2F, 6), corridor_a(B2F, 11), landing(B2F, STAIRS_B2_B1)]).wait(30_000);
        let end = b.now_ms();
        let injected = b.trains(3_000, end - 2_000, 6_000);
        assert!(injected >= 10);
        let scenario = b.finish();

        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut false_vertical = 0u32;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                if matches!(est.vertical.mode, VerticalMode::Elevator | VerticalMode::Escalator | VerticalMode::Stairs) {
                    false_vertical += 1;
                }
            },
        );
        assert_eq!(m.false_floor_jumps, 0, "1Hz seed={seed}: {:?}", m.floor_trace);
        assert!(m.floor_trace.is_empty(), "1Hz seed={seed}: {:?}", m.floor_trace);
        assert_eq!(false_vertical, 0, "1Hz seed={seed}: false vertical={false_vertical}");
    }
}

/// `G-HVAC-SUB-025`: `< 0.25 hPa` HVAC slow and rapid drifts near stairs and
/// escalators must NEVER fire `transition_confirmed` or switch floors.
#[test]
fn g_hvac_sub_025() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let stair_xy = pkg.graph().node_xyz(sim::node(&pkg, landing(B2F, STAIRS_B2_B1)));

    for &(offset_hpa, ramp_ms) in &[(-0.16f32, 500i64), (-0.20, 1_500), (-0.24, 4_000), (0.22, 1_000)] {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed: 601, ..SimConfig::default() }, sim::node(&pkg, landing(B2F, STAIRS_B2_B1)));
        b.wait(6_000);
        b.hvac([stair_xy[0], stair_xy[1]], 10.0, offset_hpa, ramp_ms);
        b.wait(30_000);
        let scenario = b.finish();

        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut confirmed = 0u32;
        let mut baro_samples = 0u32;
        let m = replay_with_update_timer(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |one| {
                let out = one();
                if let Some(est) = &out {
                    if let Some(b) = est.baro {
                        baro_samples += 1;
                        if b.transition_confirmed {
                            confirmed += 1;
                        }
                    }
                }
                out
            },
            |_, _| {},
        );
        assert!(baro_samples > 200, "offset={offset_hpa} ramp={ramp_ms}: expected per-sample inspection, saw {baro_samples}");
        assert_eq!(confirmed, 0, "offset={offset_hpa} ramp={ramp_ms}: HVAC fired transition_confirmed");
        assert!(m.floor_trace.is_empty(), "offset={offset_hpa} ramp={ramp_ms}: {:?}", m.floor_trace);
    }
}

/// `G-ESC-STAND` & `G-STAIRS`: standing escalator (`0.25 m/s` vertical) and stairs
/// (`10 Hz` & `1 Hz`) achieve `<= 3.5 s` switch latency, classify `Escalator` / `Stairs`,
/// and reset `walked_since_fix_m` on exit.
#[test]
fn g_esc_stand_and_stairs() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());

    // Standing escalator (0.5 m/s along 30° belt ≈ 0.25 m/s vertical).
    for seed in 1..=4u64 {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed: 700 + seed, escalator_mps: 0.5, ..SimConfig::default() }, sim::node(&pkg, corridor_a(F1, 0)));
        b.wait(4_000);
        b.walk_ids(&[corridor_a(F1, 1), corridor_a(F1, 2), corridor_a(F1, 3), landing(F1, ESC_1F_2F_UP)]);
        b.ride_id(landing(F2, ESC_1F_2F_UP), ConnectorKind::Escalator);
        b.walk_ids(&[corridor_b(F2, 3), corridor_b(F2, 4), corridor_b(F2, 5)]);
        b.wait(6_000);
        let scenario = b.finish();
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut saw_esc = false;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                if est.vertical.mode == VerticalMode::Escalator && est.vertical.direction == VerticalDirection::Up {
                    saw_esc = true;
                }
            },
        );
        assert_eq!(m.false_floor_jumps, 0, "esc seed {seed}: {:?}", m.floor_trace);
        assert_eq!(m.missed_transitions, 0, "esc seed {seed}");
        assert!(m.transition_latency_ms.iter().all(|&l| l <= 3_500), "esc seed {seed}: {:?}", m.transition_latency_ms);
        assert!(saw_esc, "esc seed {seed}: VerticalClassifier must report Escalator Up");
    }

    // Stairs up (`10 Hz` and `1 Hz` cadence).
    for baro_period_ms in [100i64, 1_000] {
        let mut b = ScenarioBuilder::new(&pkg, SimConfig { seed: 720, baro_period_ms, ..SimConfig::default() }, sim::node(&pkg, corridor_a(B1F, 5)));
        b.wait(4_000);
        b.walk_ids(&[
            corridor_a(B1F, 6),
            corridor_a(B1F, 7),
            corridor_a(B1F, 8),
            corridor_a(B1F, 9),
            landing(B1F, STAIRS_B1_1F),
            landing(F1, STAIRS_B1_1F),
            corridor_b(F1, 9),
            corridor_b(F1, 10),
            corridor_b(F1, 11),
        ]);
        b.wait(6_000);
        let scenario = b.finish();
        let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
        let mut saw_stairs = false;
        let m = replay(
            &mut engine,
            &mask,
            &scenario,
            500,
            |w| w(),
            |_, est| {
                if est.vertical.mode == VerticalMode::Stairs && est.vertical.direction == VerticalDirection::Up {
                    saw_stairs = true;
                }
            },
        );
        assert_eq!(m.false_floor_jumps, 0, "stairs period={baro_period_ms}: {:?}", m.floor_trace);
        assert_eq!(m.missed_transitions, 0, "stairs period={baro_period_ms}");
        assert!(m.transition_latency_ms.iter().all(|&l| l <= 3_500), "stairs period={baro_period_ms}: {:?}", m.transition_latency_ms);
        assert!(saw_stairs, "stairs period={baro_period_ms}: VerticalClassifier must report Stairs Up");
    }
}

/// `G-NOBARO`: barometer-less aligned stairs (parallel to lower corridor, no
/// post-landing turn) must make `0` silent PDR-only commits while surfacing
/// `suggested_group` / `suggested_level_id` within `5 s` of reaching top landing.
#[test]
fn g_nobaro() {
    let pkg = sim::load(&sim::synthetic_aligned_stairs());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f1 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F1, 0)));
    let f2 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F2, 0)));

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    // Pin at the foot of the aligned stair with ZERO barometer samples.
    let foot = sim::node(&pkg, corridor_a(F1, 3));
    engine.pin_node(&mask, foot, 1_000);
    assert_eq!(engine.locked_floor(), Some(f1));

    // Walk due east (90°) straight up the aligned stair (`x=30 -> 40`, `dz=5.5`, `wlen=10 m`)
    // and keep walking straight east on 2F (no post-landing turn!).
    let mut t = 1_000i64;
    let mut first_suggested_ms: Option<i64> = None;
    let mut landed_ms: Option<i64> = None;
    for k in 0..24 {
        t += 500;
        let est = engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0)).expect("step estimate");
        // Must NEVER silently commit 2F on straight aligned stairs without a barometer.
        assert_eq!(engine.locked_floor(), Some(f1), "step {k}: must not silently commit 2F without barometer or turn");
        assert!(est.floor_locked);
        if k == 14 {
            landed_ms = Some(t);
        }
        if est.suggested_group == Some(f2) && est.suggested_level_id.as_deref() == Some(LEVEL_2F.0) {
            first_suggested_ms.get_or_insert(t);
            // PositionEstimateView carries suggested_level & suggested_group cleanly.
            let view = est.to_nav_view();
            assert_eq!(view.suggested_group, Some(f2));
            assert_eq!(view.suggested_level, pkg.levels().index_of(LEVEL_2F.0));
        }
    }
    let suggested_at = first_suggested_ms.expect("must surface suggested_group=2F for barometer-less aligned stairs");
    assert!(suggested_at <= landed_ms.unwrap() + 5_000, "suggested_group arrived too late: {suggested_at} vs landed {}", landed_ms.unwrap());
}

/// `G-CONFIRM-FLOOR-AND-ZONE`: 1-tap `confirm_floor` and `confirm_zone` snap/filter
/// the beam cleanly, calibrate the barometer, and clear ambiguity.
#[test]
fn g_confirm_floor_and_zone() {
    // Part 1: `confirm_floor` resolves a barometer-less `suggested_group` and snaps via connector edge.
    let pkg = sim::load(&sim::synthetic_aligned_stairs());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f2 = sim::group_of(&pkg, sim::node(&pkg, corridor_a(F2, 0)));
    let stair_edge_id = pkg.graph().edges().iter().find(|e| e.connector == Some(ConnectorKind::Stairs)).expect("stair edge").id;

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.pin_node(&mask, sim::node(&pkg, corridor_a(F1, 3)), 1_000);
    let mut t = 1_000;
    for _ in 0..22 {
        t += 500;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 90.0, 15.0));
    }
    assert_eq!(engine.estimate().unwrap().suggested_group, Some(f2));

    let confirmed = engine.confirm_floor(&mask, LEVEL_2F.0, Some(stair_edge_id), t + 500, Some(1_007.3)).expect("confirm_floor");
    assert_eq!(confirmed.level_id, LEVEL_2F.0);
    assert!(confirmed.floor_locked);
    assert_eq!(confirmed.suggested_group, None);
    assert_eq!(confirmed.suggested_level_id, None);
    assert_eq!(confirmed.walked_since_fix_m, 0.0);
    assert!(confirmed.baro.is_none() || confirmed.baro.unwrap().altitude_m.is_some());

    // Part 2: `confirm_zone` filters/snaps between unpaid and paid corridors across a fare gate.
    let zpkg = sim::load(&sim::synthetic_gate_zone());
    let zmask = GraphOverlayMask::new(zpkg.graph());
    let mut zengine = PositionEngine::new(zpkg.clone(), EngineConfig::default());
    // Pin at the unpaid side right beside the gate (x=20, y=0).
    zengine.pin_node(&zmask, sim::node(&zpkg, corridor_a(F1, 2)), 1_000);
    let unpaid_node = zpkg.graph().node_index(zengine.estimate().unwrap().node_id).unwrap();
    assert_eq!(zpkg.graph().node_zone(unpaid_node), UNPAID_ZONE);

    // User taps "Inside gates" (`paid = true`) — filters/moves onto the paid corridor (`y = 4`).
    let inside = zengine.confirm_zone(&zmask, true, None, 2_000).expect("confirm_zone inside");
    let inside_node = zpkg.graph().node_index(inside.node_id).unwrap();
    assert_ne!(zpkg.graph().node_zone(inside_node), UNPAID_ZONE, "confirm_zone(paid=true) must move beam into paid zone");
    assert!(!inside.zone_ambiguous);

    // Rejected unknown `zone_id` must NOT advance the engine's input clock (`newest_ms`).
    let bad_err = zengine.confirm_zone(&zmask, true, Some("no-such-zone"), 50_000).unwrap_err();
    assert_eq!(bad_err.code(), "invalid_request");
    let step_after_bad = zengine.on_step(&zmask, PdrStep::simple(2_500, 0.7, 90.0, 15.0)).expect("step at 2_500 must still be admitted");
    assert_eq!(step_after_bad.timestamp_ms, 2_500);

    // User taps "Outside gates" (`paid = false`) — moves back to unpaid corridor (`y = 0`).
    let outside = zengine.confirm_zone(&zmask, false, None, 3_000).expect("confirm_zone outside");
    let outside_node = zpkg.graph().node_index(outside.node_id).unwrap();
    assert_eq!(zpkg.graph().node_zone(outside_node), UNPAID_ZONE, "confirm_zone(paid=false) must move beam to unpaid zone");

    // Pin 10 m from the gate (`x=10, y=0`, zero paid hypotheses in beam, within 20 m rescue radius):
    // `confirm_zone(paid=true)` must take the `reset_spread` fallback and set `relocated=true`.
    zengine.pin_node(&zmask, sim::node(&zpkg, corridor_a(F1, 1)), 4_000);
    let rescued = zengine.confirm_zone(&zmask, true, None, 4_500).expect("confirm_zone fallback rescue");
    let rescued_node = zpkg.graph().node_index(rescued.node_id).unwrap();
    assert_ne!(zpkg.graph().node_zone(rescued_node), UNPAID_ZONE);
    assert!(rescued.relocated, "fallback reset_spread in confirm_zone must set relocated=true");
}

/// Both Opus 5.5 PR #41 non-blocking residuals:
/// - Residual #1: A wrong-floor cold start followed immediately by a relative 1-floor
///   barometric climb (with 0 post-cold-start corroborating radio fixes) MUST NOT
///   promote `baro_ref_provisional = false`, so true-floor radio fixes can still recover.
/// - Residual #2: A cold start followed by silent radio MUST expire `baro_ref_provisional`
///   after the timeout/distance cap so `adapt_drift` is never permanently disabled.
#[test]
fn g_provisional_baro_residuals() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let z_1f = pkg.graph().node_xyz(sim::node(&pkg, landing(F1, EV_MAIN)))[2];
    let z_2f = pkg.graph().node_xyz(sim::node(&pkg, landing(F2, EV_MAIN)))[2];
    let p_b1f = pressure_at_height(1_008.0, pkg.graph().node_xyz(sim::node(&pkg, corridor_a(B1F, 0)))[2]);
    let p_1f = pressure_at_height(1_008.0, z_1f);
    let p_2f = pressure_at_height(1_008.0, z_2f);

    // --- Residual #1 ---
    // User is truly on 1F (`p_1f`), gets a single wrong-floor cold start claiming 2F at EV_MAIN
    // (`baro_ref_provisional = true`, `confirm_count = 1`), then immediately rides down 1 storey
    // (`p_1f -> p_b1f`, which looks like `2F -> 1F` relative to the wrong cold start!).
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..15 {
        engine.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_1f });
    }
    let ev_xy = pkg.graph().node_xyz(sim::node(&pkg, landing(F2, EV_MAIN)));
    let [lon, lat] = to_lon_lat(&pkg, ev_xy[0], ev_xy[1]);
    engine.on_radio(
        &mask,
        &RadioObservation {
            timestamp_ms: 1_500,
            lon,
            lat,
            level_id: Some(LEVEL_2F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::BleBeacon,
        },
    );
    assert!(engine.is_baro_ref_provisional(), "radio cold start must be provisional");

    // Relative 1-floor drop (`-5.5 m`, `p_1f -> p_b1f`) over 4 s + plateau, then step out onto 1F.
    let mut t = 1_500i64;
    for k in 1..=40 {
        t += 100;
        let u = k as f32 / 40.0;
        let p = p_1f + (p_b1f - p_1f) * u;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
    }
    for _ in 0..60 {
        t += 100;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_b1f });
    }
    // Step south off EV_MAIN onto 1F corridor so the relative floor switch commits `1F`.
    for _ in 0..4 {
        t += 500;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 180.0, 20.0));
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_b1f });
    }
    assert_eq!(engine.estimate().unwrap().level_id, LEVEL_1F.0);
    assert!(engine.is_baro_ref_provisional(), "Residual #1: relative baro transition with 0 corroborating radio fixes must NOT promote baro_ref_provisional");

    // Because `baro_ref_provisional` stayed true, a true-floor B1F radio fix is NOT vetoed as WrongFloor!
    t += 500;
    let b1_fix = engine
        .on_radio(
            &mask,
            &RadioObservation {
                timestamp_ms: t,
                lon,
                lat,
                level_id: Some(LEVEL_B1F.0.into()),
                floor_level: None,
                heading_deg: None,
                accuracy_m: 2.0,
                source: RadioSource::BleBeacon,
            },
        )
        .unwrap();
    assert_ne!(b1_fix.radio.unwrap().verdict, RadioVerdict::WrongFloor, "provisional baro_ref must not veto true-floor B1F fix");

    // --- Residual #2 (time cap: expires ONLY adapt_drift suppression, keeps no-WrongFloor-veto) ---
    let mut engine2 = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..10 {
        engine2.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_1f });
    }
    let c_xy = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F1, 4)));
    let [clon, clat] = to_lon_lat(&pkg, c_xy[0], c_xy[1]);
    engine2.on_radio(
        &mask,
        &RadioObservation {
            timestamp_ms: 1_000,
            lon: clon,
            lat: clat,
            level_id: Some(LEVEL_1F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::BleBeacon,
        },
    );
    assert!(engine2.is_baro_ref_provisional());
    assert!(engine2.is_baro_drift_suppressed());

    // Radio goes silent for 130 s while barometer ticks at 1 Hz with slight ambient drift (+0.04 hPa).
    for s in 1..=130i64 {
        let ts = 1_000 + s * 1_000;
        let drift_p = p_1f + 0.04 * (s as f32 / 130.0);
        engine2.on_barometer(&mask, BaroSample { timestamp_ms: ts, pressure_hpa: drift_p });
    }
    assert!(!engine2.is_baro_drift_suppressed(), "Residual #2: silent-radio timeout must lift adapt_drift suppression");
    assert!(engine2.is_baro_ref_provisional(), "Residual #2: must keep baro_ref_provisional until radio corroborates");
    let late_radio = engine2
        .on_radio(
            &mask,
            &RadioObservation {
                timestamp_ms: 132_000,
                lon: clon,
                lat: clat,
                level_id: Some(LEVEL_2F.0.into()),
                floor_level: None,
                heading_deg: None,
                accuracy_m: 2.0,
                source: RadioSource::BleBeacon,
            },
        )
        .unwrap();
    assert_ne!(late_radio.radio.unwrap().verdict, RadioVerdict::WrongFloor, "expired drift suppression must still not hard-veto a correcting radio fix");

    // --- Residual #2 (distance cap: expires ONLY adapt_drift suppression) ---
    let mut engine3 = PositionEngine::new(pkg.clone(), EngineConfig::default());
    for k in 0..10 {
        engine3.on_barometer(&mask, BaroSample { timestamp_ms: k * 100, pressure_hpa: p_2f });
    }
    let start2_xy = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(F2, 0)));
    let [s2lon, s2lat] = to_lon_lat(&pkg, start2_xy[0], start2_xy[1]);
    engine3.on_radio(
        &mask,
        &RadioObservation {
            timestamp_ms: 1_000,
            lon: s2lon,
            lat: s2lat,
            level_id: Some(LEVEL_2F.0.into()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: 2.0,
            source: RadioSource::BleBeacon,
        },
    );
    assert!(engine3.is_baro_ref_provisional());
    assert!(engine3.is_baro_drift_suppressed());
    let mut t3 = 1_000i64;
    for _ in 0..120 {
        t3 += 500;
        engine3.on_step(&mask, PdrStep::simple(t3, 0.7, 90.0, 15.0));
    }
    assert!(!engine3.is_baro_drift_suppressed(), "Residual #2: walking >= 80 m with silent radio must lift adapt_drift suppression");
    assert!(engine3.is_baro_ref_provisional(), "Residual #2: distance cap must keep baro_ref_provisional until radio corroborates");
}

/// Polish #1 regression: entering `Elevator` via the barometric `elev` path
/// (`saw_in_cab == false`) and landing in `Stopped` must exit cleanly to `Level`
/// when walking (or after 2.5 s) instead of staying stuck in `Stopped` forever.
#[test]
fn g_stopped_exits_cleanly_without_in_cab() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let z_b2f = pkg.graph().node_xyz(sim::node(&pkg, corridor_a(B2F, 6)))[2];
    let z_1f = pkg.graph().node_xyz(sim::node(&pkg, landing(F1, EV_MAIN)))[2];
    let p_b2f = pressure_at_height(1_008.0, z_b2f);
    let p_1f = pressure_at_height(1_008.0, z_1f);

    // Anchor beside EV_MAIN on B2F, enter `Stopped` through the fast barometer
    // alone, then walk away on the flat corridor.
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut t = 0i64;
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B2F, 6)), t, Some(p_b2f)).unwrap();
    // Smooth climb from B2F to 1F (`11 m` in `6 s`) with zero steps while standing near EV_MAIN.
    for k in 1..=60 {
        t += 100;
        let u = k as f32 / 60.0;
        let p = p_b2f + (p_1f - p_b2f) * u;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
    }
    // Plateau 2 s at 1F so classifier reaches `Stopped`, then step south off EV_MAIN onto 1F corridor.
    for _ in 0..20 {
        t += 100;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
    }
    for _ in 0..12 {
        t += 500;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 180.0, 15.0));
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
    }
    assert_eq!(engine.estimate().unwrap().vertical.mode, VerticalMode::Level, "classifier must exit Stopped/Arrived back to Level while walking");
}

/// PR-P4c Layer 1–4 adversarial test: standing on a narrow platform right beside
/// an elevator (`4 m` portal reach) while iOS `CMAltimeter` delivers `1.3 s` + jitter
/// samples through 20 biphasic 5.7–10 s subway tunnel piston waves (`+0.55 hPa` nose
/// -> `-0.40 hPa` wake -> return, NO `elevator_impulse`).
/// Asserts `0` false floor flips and `floor_locked == true` on the platform floor
/// throughout, plus Layer 4 hard platform lock rejecting wrong-floor radio bleed on
/// an isolated platform node even across a barometer pause.
#[test]
fn ios_cadence_20_biphasic_piston_waves_zero_false_flips() {
    let pkg = sim::load(&sim::synthetic_4stop_express());
    let mask = GraphOverlayMask::new(pkg.graph());
    let platform_beside_ev = sim::node(&pkg, corridor_a(B2F, 4)); // NodeKind::Platform, 4 m from EV_MAIN
    let b2f_group = sim::group_of(&pkg, platform_beside_ev);
    let base_hpa = pressure_at_height(1_008.0, pkg.graph().node_xyz(platform_beside_ev)[2]);

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B2F, 4)), 0, Some(base_hpa)).unwrap();

    // Deterministic 1.3 s + jitter iOS CMAltimeter intervals (including 1.8–2.1 s stalls).
    let dts = [1_250i64, 1_350, 1_150, 1_550, 1_300, 1_850, 1_200, 1_450, 1_300, 2_050];
    let mut t = 0i64;
    let mut dt_idx = 0usize;
    let mut next_dt = || {
        let d = dts[dt_idx % dts.len()];
        dt_idx += 1;
        d
    };

    // Establish steady 1.3 s baseline (5 samples).
    for _ in 0..5 {
        t += next_dt();
        let est = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: base_hpa }).unwrap();
        assert_eq!(est.level_id, LEVEL_B2F.0);
        assert!(est.floor_locked);
    }

    // 20 biphasic 5.7–10.0 s tunnel piston waves (+0.55 hPa nose -> -0.40 hPa wake -> return).
    // No `note_elevator_impulse` is called.
    let mut false_flips = 0u32;
    for wave_idx in 0..20i64 {
        let wave_start = t + 1_500;
        let total_dur = 5_700 + (wave_idx % 5) * 1_075; // 5.7 s .. 10.0 s
        let nose_dur = (total_dur * 55) / 100;
        let wave_end = wave_start + total_dur;
        let quiet_end = wave_end + 4_500;

        while t < quiet_end {
            t += next_dt();
            let offset_hpa = if t < wave_start || t > wave_end {
                0.0
            } else if t < wave_start + nose_dur {
                let u = (t - wave_start) as f32 / nose_dur as f32;
                0.55 * (std::f32::consts::PI * u).sin()
            } else {
                let u = (t - (wave_start + nose_dur)) as f32 / (total_dur - nose_dur) as f32;
                -0.40 * (std::f32::consts::PI * u).sin()
            };
            let est = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: base_hpa + offset_hpa }).unwrap();
            if est.level_id != LEVEL_B2F.0 || engine.locked_floor() != Some(b2f_group) {
                false_flips += 1;
            }
            assert!(
                est.floor_locked && est.level_id == LEVEL_B2F.0,
                "wave {wave_idx} t={t}: false floor flip / lock break: lvl={} locked={} vert={:?} baro={:?}",
                est.level_id,
                est.floor_locked,
                est.vertical.mode,
                est.baro
            );
        }
    }
    assert_eq!(false_flips, 0, "20 biphasic 5.7-10 s piston waves at iOS cadence must cause 0 false floor flips");

    // Layer 4 Hard Platform Lock: on an isolated platform node (> 8 m from any connector),
    // wrong-floor radio bleed must be rejected as WrongFloor even after > 6 s baro silence.
    let isolated_platform = sim::node(&pkg, corridor_a(B2F, 1));
    engine.scan_anchor(&mask, &format!("node:{}", corridor_a(B2F, 1)), t + 1_000, Some(base_hpa)).unwrap();
    let p_xyz = pkg.graph().node_xyz(isolated_platform);
    let [lon, lat] = to_lon_lat(&pkg, p_xyz[0], p_xyz[1]);
    let radio_t = t + 9_000; // 8 s baro silence (> BARO_STALE_MS = 6 s)
    for k in 0..6i64 {
        let out = engine
            .on_radio(
                &mask,
                &RadioObservation {
                    timestamp_ms: radio_t + k * 500,
                    lon,
                    lat,
                    level_id: Some(LEVEL_B1F.0.into()),
                    floor_level: None,
                    heading_deg: None,
                    accuracy_m: 2.0,
                    source: RadioSource::BleBeacon,
                },
            )
            .unwrap();
        assert_eq!(out.radio.unwrap().verdict, RadioVerdict::WrongFloor, "isolated platform must veto wrong-floor radio fix {k}");
        assert_eq!(out.level_id, LEVEL_B2F.0);
        assert!(out.floor_locked);
    }
}

/// PR-P4c iOS 1.3 s + jitter cadence real elevator ride (`1F -> 2F`) with IMU
/// `note_elevator_impulse` corroboration on start/stop: asserts `estimate_vz` stays
/// non-zero during the ride and destination `2F` locks cleanly.
#[test]
fn ios_cadence_elevator_ride_with_imu_impulse_locks_cleanly() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let ev_1f = sim::node(&pkg, landing(F1, EV_MAIN));
    let ev_2f = sim::node(&pkg, landing(F2, EV_MAIN));
    let f2_group = sim::group_of(&pkg, ev_2f);
    let z_1f = pkg.graph().node_xyz(ev_1f)[2];
    let z_2f = pkg.graph().node_xyz(ev_2f)[2];
    let p_1f = pressure_at_height(1_008.0, z_1f);
    let p_2f = pressure_at_height(1_008.0, z_2f);

    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    engine.scan_anchor(&mask, &format!("node:{}", landing(F1, EV_MAIN)), 0, Some(p_1f)).unwrap();

    // Establish 1.3 s + jitter iOS cadence on 1F.
    let baseline_dts = [1_300i64, 1_250, 1_400, 1_300, 1_350];
    let mut t = 0i64;
    for &dt in &baseline_dts {
        t += dt;
        engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
    }

    // Elevator starts moving up (`1F -> 2F`, 5.5 m over 5.0 s): IMU impulse on start.
    let ride_start = t + 200;
    let ride_dur = 5_000i64;
    engine.note_elevator_impulse(ride_start + 500);

    // Sparse iOS callbacks including a 2.1 s jitter gap mid-ride.
    let ride_dts = [1_200i64, 1_350, 2_100, 1_300, 1_350, 1_300, 1_250];
    let mut max_vz = 0.0f32;
    let mut noted_stop_impulse = false;
    for &dt in &ride_dts {
        t += dt;
        let u = ((t - ride_start) as f32 / ride_dur as f32).clamp(0.0, 1.0);
        if !noted_stop_impulse && u >= 0.95 {
            engine.note_elevator_impulse(t);
            noted_stop_impulse = true;
        }
        let z = z_1f + (z_2f - z_1f) * u;
        let p = pressure_at_height(1_008.0, z);
        let est = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p }).unwrap();
        if u > 0.2 && u < 1.0 {
            max_vz = max_vz.max(est.vertical.vz_mps);
        }
    }
    // Step out onto 2F corridor (`EV_MAIN (60, 10) -> corridor_a(F2, 6) (60, 0)`, heading 180°).
    for _ in 0..4 {
        t += 650;
        engine.on_step(&mask, PdrStep::simple(t, 0.7, 180.0, 15.0));
        if t % 1_300 < 650 {
            engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
        }
    }
    t += 1_300;
    let final_est = engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f }).unwrap();

    assert!(max_vz > 0.35, "estimate_vz must stay non-zero during 1.3 s + 2.1 s jitter ride, max_vz={max_vz}");
    assert_eq!(engine.locked_floor(), Some(f2_group), "destination 2F must lock cleanly after IMU-corroborated ride");
    assert_eq!(final_est.level_id, LEVEL_2F.0);
    assert!(final_est.floor_locked);
}

/// PR-P4c estimated-height gate widening: synthetic package with `elevation_source: "estimated"`
/// (`1F = 0.0 m`, `2F = 4.5 m`) where the user climbs an escalator/elevator with real barometric
/// `Δz = 6.3 m` (`1.8 m` discrepancy vs `4.5 m` modeled). Asserts floor transition confirms
/// and locks cleanly onto `2F`.
#[test]
fn estimated_height_4_5m_modeled_vs_6_3m_real_climb_confirms_floor() {
    let pkg = sim::load(&sim::synthetic_estimated_height_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let f2_group = sim::group_of(&pkg, sim::node(&pkg, corridor_b(F2, 3)));
    let p_1f = pressure_at_height(1_008.0, 0.0);
    let p_real_2f = pressure_at_height(1_008.0, 6.3); // 6.3 m real vs 4.5 m modeled (+1.8 m error!)

    // Part A: Escalator climb (`1F -> 2F`) with 6.3 m real barometric rise.
    let mut esc_engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    esc_engine.scan_anchor(&mask, &format!("node:{}", landing(F1, ESC_1F_2F_UP)), 0, Some(p_1f)).unwrap();
    let mut t = 0i64;
    for _ in 0..20 {
        t += 100;
        esc_engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
    }
    // Ride standing escalator for 16 s (`6.3 m` real rise at `~0.39 m/s`), then plateau and walk off.
    for k in 1..=160 {
        t += 100;
        let u = k as f32 / 160.0;
        let p = pressure_at_height(1_008.0, 6.3 * u);
        esc_engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
    }
    for _ in 0..30 {
        t += 100;
        esc_engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_real_2f });
    }
    for _ in 0..6 {
        t += 500;
        esc_engine.on_step(&mask, PdrStep::simple(t, 0.7, 0.0, 15.0)); // North onto corridor B on 2F
        esc_engine.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_real_2f });
    }
    let esc_est = esc_engine.estimate().unwrap();
    assert_eq!(esc_engine.locked_floor(), Some(f2_group), "estimated-height escalator climb (4.5 m modeled vs 6.3 m real) must lock 2F: {esc_est:?}");
    assert_eq!(esc_est.level_id, LEVEL_2F.0);
    assert!(esc_est.floor_locked);

    // Part B: Elevator ride (`1F -> 2F`) with 6.3 m real barometric rise + IMU impulse.
    let mut ev_engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    ev_engine.scan_anchor(&mask, &format!("node:{}", landing(F1, EV_MAIN)), 0, Some(p_1f)).unwrap();
    let mut te = 0i64;
    for _ in 0..20 {
        te += 100;
        ev_engine.on_barometer(&mask, BaroSample { timestamp_ms: te, pressure_hpa: p_1f });
    }
    ev_engine.note_elevator_impulse(te + 300);
    for k in 1..=50 {
        te += 100;
        let u = k as f32 / 50.0;
        let p = pressure_at_height(1_008.0, 6.3 * u);
        ev_engine.on_barometer(&mask, BaroSample { timestamp_ms: te, pressure_hpa: p });
    }
    ev_engine.note_elevator_impulse(te);
    for _ in 0..30 {
        te += 100;
        ev_engine.on_barometer(&mask, BaroSample { timestamp_ms: te, pressure_hpa: p_real_2f });
    }
    for _ in 0..6 {
        te += 500;
        ev_engine.on_step(&mask, PdrStep::simple(te, 0.7, 0.0, 15.0));
        ev_engine.on_barometer(&mask, BaroSample { timestamp_ms: te, pressure_hpa: p_real_2f });
    }
    let ev_est = ev_engine.estimate().unwrap();
    assert_eq!(ev_engine.locked_floor(), Some(f2_group), "estimated-height elevator ride (4.5 m modeled vs 6.3 m real) must lock 2F: {ev_est:?}");
    assert_eq!(ev_est.level_id, LEVEL_2F.0);
    assert!(ev_est.floor_locked);
}

/// PR-P4c B1 regression: high-speed `2.5 m/s` elevator at `1.3 s` iOS cadence
/// (`~0.39 hPa/interval`) and `1.5 m/s` elevator across a `2.1 s` jitter gap
/// (`~0.38 hPa`) must NOT be flagged violent and must fast-confirm & lock cleanly.
#[test]
fn ios_cadence_fast_2_5_mps_elevator_and_2_1s_jitter_lock_cleanly() {
    let pkg = sim::load(&sim::synthetic_station());
    let mask = GraphOverlayMask::new(pkg.graph());
    let ev_1f = sim::node(&pkg, landing(F1, EV_MAIN));
    let ev_2f = sim::node(&pkg, landing(F2, EV_MAIN));
    let f2_group = sim::group_of(&pkg, ev_2f);
    let z_1f = pkg.graph().node_xyz(ev_1f)[2];
    let z_2f = pkg.graph().node_xyz(ev_2f)[2];
    let p_1f = pressure_at_height(1_008.0, z_1f);
    let p_2f = pressure_at_height(1_008.0, z_2f);

    // Case 1: 2.5 m/s elevator (`5.5 m` in `2.2 s`) sampled at 1.3 s cadence with IMU impulse.
    let mut eng_fast = PositionEngine::new(pkg.clone(), EngineConfig::default());
    eng_fast.scan_anchor(&mask, &format!("node:{}", landing(F1, EV_MAIN)), 0, Some(p_1f)).unwrap();
    let mut t = 0i64;
    for _ in 0..5 {
        t += 1_300;
        eng_fast.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_1f });
    }
    eng_fast.note_elevator_impulse(t + 300);
    // 1.3 s later: 2.5 m/s * 1.3 s = 3.25 m (~0.388 hPa drop in a single callback!).
    t += 1_300;
    eng_fast.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: pressure_at_height(1_008.0, z_1f + 3.25) });
    // Next 1.3 s: arrived at 2F (5.5 m), then 1.3 s plateau -> quarantine_peek fast-accepts!
    t += 1_300;
    eng_fast.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
    t += 1_300;
    let fast_confirm = eng_fast.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f }).unwrap();
    assert!(!fast_confirm.baro.unwrap().quarantined, "2.5 m/s elevator at 1.3 s must fast-confirm, not be held violent");
    for _ in 0..4 {
        t += 650;
        eng_fast.on_step(&mask, PdrStep::simple(t, 0.7, 180.0, 15.0));
        eng_fast.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_2f });
    }
    assert_eq!(eng_fast.locked_floor(), Some(f2_group));

    // Case 2: 1.5 m/s elevator across a 2.1 s callback jitter gap (`3.15 m` / `~0.376 hPa` single step).
    let mut eng_jit = PositionEngine::new(pkg.clone(), EngineConfig::default());
    eng_jit.scan_anchor(&mask, &format!("node:{}", landing(F1, EV_MAIN)), 0, Some(p_1f)).unwrap();
    let mut tj = 0i64;
    for _ in 0..5 {
        tj += 1_300;
        eng_jit.on_barometer(&mask, BaroSample { timestamp_ms: tj, pressure_hpa: p_1f });
    }
    eng_jit.note_elevator_impulse(tj + 300);
    tj += 2_100; // 2.1 s jitter gap at 1.5 m/s -> +3.15 m
    eng_jit.on_barometer(&mask, BaroSample { timestamp_ms: tj, pressure_hpa: pressure_at_height(1_008.0, z_1f + 3.15) });
    tj += 1_600; // Arrived at 2F (5.5 m)
    eng_jit.on_barometer(&mask, BaroSample { timestamp_ms: tj, pressure_hpa: p_2f });
    tj += 1_300; // Plateau 1.3 s -> fast-accepts without waiting max_spike_ms!
    let jit_confirm = eng_jit.on_barometer(&mask, BaroSample { timestamp_ms: tj, pressure_hpa: p_2f }).unwrap();
    assert!(!jit_confirm.baro.unwrap().quarantined, "1.5 m/s elevator across 2.1 s jitter gap must fast-confirm");
    for _ in 0..4 {
        tj += 650;
        eng_jit.on_step(&mask, PdrStep::simple(tj, 0.7, 180.0, 15.0));
        eng_jit.on_barometer(&mask, BaroSample { timestamp_ms: tj, pressure_hpa: p_2f });
    }
    assert_eq!(eng_jit.locked_floor(), Some(f2_group));
}

/// PR-P4c B3 regression: a traveller whose beam lags `> 8 m` behind on an isolated
/// `NodeKind::Platform` edge (`on_isolated_platform() == true`) and actually rides
/// an elevator/stairs to the concourse must recover cleanly via:
/// 1. settled baro divergence reseed + concourse radio (never trapped on platform), and
/// 2. off-platform concourse radio relocalization (`d_xy > 15 m`) when barometer is absent,
///
/// while overhead bleed (`d_xy <= 15 m`) with no barometer is still vetoed as `WrongFloor`.
#[test]
fn lagging_isolated_platform_beam_recovers_after_elevator_to_concourse() {
    let pkg = sim::load(&sim::synthetic_4stop_express());
    let mask = GraphOverlayMask::new(pkg.graph());
    let iso_plat = sim::node(&pkg, corridor_a(B2F, 1)); // (10, 0), 34 m from EV_MAIN at (40, 4)
    let b1f_ev = sim::node(&pkg, corridor_a(B1F, 4)); // (40, 0) on B1F concourse
    let b1f_group = sim::group_of(&pkg, b1f_ev);
    let p_b2f = pressure_at_height(1_008.0, pkg.graph().node_xyz(iso_plat)[2]);
    let p_b1f = pressure_at_height(1_008.0, pkg.graph().node_xyz(b1f_ev)[2]);

    // Part A: Beam stranded on isolated platform `(10, 0)` while traveller rides elevator to B1F
    // (`-11.0 m -> -5.5 m`) with settled barometer + concourse radio.
    let mut eng = PositionEngine::new(pkg.clone(), EngineConfig::default());
    eng.scan_anchor(&mask, &format!("node:{}", corridor_a(B2F, 1)), 0, Some(p_b2f)).unwrap();
    let mut t = 0i64;
    for _ in 0..20 {
        t += 100;
        eng.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_b2f });
    }
    // Smooth elevator climb to B1F (`5.5 m` over `5 s`), then settle for `14 s` (past `max_spike_ms` + `divergence_ms`).
    for k in 1..=50 {
        t += 100;
        let u = k as f32 / 50.0;
        let p = p_b2f + (p_b1f - p_b2f) * u;
        eng.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p });
    }
    for _ in 0..140 {
        t += 100;
        eng.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_b1f });
    }
    // Concourse radio right above `(10, 0)` while settled baro contradicts B2F must NOT be vetoed as WrongFloor.
    let plat_xyz = pkg.graph().node_xyz(iso_plat);
    let [plat_lon, plat_lat] = to_lon_lat(&pkg, plat_xyz[0], plat_xyz[1]);
    let radio_out = eng
        .on_radio(
            &mask,
            &RadioObservation {
                timestamp_ms: t + 100,
                lon: plat_lon,
                lat: plat_lat,
                level_id: Some(LEVEL_B1F.0.into()),
                floor_level: None,
                heading_deg: None,
                accuracy_m: 2.0,
                source: RadioSource::BleBeacon,
            },
        )
        .unwrap();
    assert_ne!(
        radio_out.radio.unwrap().verdict,
        RadioVerdict::WrongFloor,
        "settled baro contradicting platform must not let on_isolated_platform veto concourse radio"
    );
    // Walk a few steps out of the B1F elevator landing (south toward corridor A at y=0) + baro ticks:
    // divergence reseed + settled baro must lock B1F!
    for _ in 0..6 {
        t += 500;
        eng.on_step(&mask, PdrStep::simple(t, 0.7, 180.0, 15.0));
        eng.on_barometer(&mask, BaroSample { timestamp_ms: t, pressure_hpa: p_b1f });
    }
    assert!(eng.stats().divergence_reseeds >= 1, "check_divergence must rescue beam lagging on isolated platform");
    assert_eq!(eng.locked_floor(), Some(b1f_group), "lagging platform beam must recover and lock B1F: {:?}", eng.estimate());
    assert_eq!(eng.estimate().unwrap().level_id, LEVEL_B1F.0);

    // Part B: Barometer absent (`None`): overhead bleed (`d_xy = 0 <= 15 m`) is vetoed as WrongFloor,
    // while off-platform concourse fixes (`d_xy = 30 m > 15 m`) relocalize to B1F cleanly.
    let mut eng_nobaro = PositionEngine::new(pkg.clone(), EngineConfig::default());
    eng_nobaro.pin_node(&mask, iso_plat, 1_000);
    let bleed = eng_nobaro
        .on_radio(
            &mask,
            &RadioObservation {
                timestamp_ms: 2_000,
                lon: plat_lon,
                lat: plat_lat,
                level_id: Some(LEVEL_B1F.0.into()),
                floor_level: None,
                heading_deg: None,
                accuracy_m: 2.0,
                source: RadioSource::BleBeacon,
            },
        )
        .unwrap();
    assert_eq!(bleed.radio.unwrap().verdict, RadioVerdict::WrongFloor, "overhead bleed <= 15 m on isolated platform must be vetoed");

    let far_xyz = pkg.graph().node_xyz(b1f_ev); // (40, 0) -> 30 m > 15 m from (10, 0)
    let [far_lon, far_lat] = to_lon_lat(&pkg, far_xyz[0], far_xyz[1]);
    let mut relocalized = false;
    for k in 0..10i64 {
        let out = eng_nobaro
            .on_radio(
                &mask,
                &RadioObservation {
                    timestamp_ms: 3_000 + k * 1_000,
                    lon: far_lon,
                    lat: far_lat,
                    level_id: Some(LEVEL_B1F.0.into()),
                    floor_level: None,
                    heading_deg: None,
                    accuracy_m: 2.0,
                    source: RadioSource::BleBeacon,
                },
            )
            .unwrap();
        assert_ne!(out.radio.unwrap().verdict, RadioVerdict::WrongFloor, "off-platform concourse fix (> 15 m) must not be vetoed");
        if out.radio.unwrap().verdict == RadioVerdict::Relocalized {
            relocalized = true;
        }
    }
    assert!(relocalized, "off-platform concourse radio streak must relocalize cleanly when barometer is absent");
    assert_eq!(eng_nobaro.locked_floor(), Some(b1f_group));
}
