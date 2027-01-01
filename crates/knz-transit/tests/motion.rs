//! On-screen train motion (SPEC §9.6).
mod common;

use common::*;
use knz_transit::live::Sighting;
use knz_transit::motion::{block_mm, block_progress, estimate, nose_offset_mm, place_cars, time_fraction, MotionInput, TrainMotion, FADE_MS, HOLD_FRACTION};
use knz_transit::network::Network;
use knz_transit::provider::{demo, demo_network_doc};
use knz_transit::DataMode;

const T: i64 = demo::T_UNIX_MS;
const S: i64 = 1000;

fn network() -> Network {
    Network::new(demo_network_doc(), DataMode::Demo).unwrap()
}

#[test]
fn time_fraction_uses_the_delay_once() {
    // L1 is scheduled 32,280 to 32,550 with a 60 s delay: 32,340 to 32,610. At 32,400 u is 2/9.
    let net = network();
    let (departure, arrival) = (net.unix_ms(32_280) + 60 * S, net.unix_ms(32_550) + 60 * S);
    let u = time_fraction(net.unix_ms(32_400), departure, arrival);
    assert!((u - 2.0 / 9.0).abs() < 1e-12, "{u}");
    assert_eq!(time_fraction(departure - 1, departure, arrival), 0.0);
    assert_eq!(time_fraction(arrival + 1, departure, arrival), 1.0);
}

#[test]
fn easing_accelerates_brakes_and_holds_at_096() {
    let (departure, arrival) = (T, T + 270 * S);
    let mut last = 0.0;
    for ms in (0..=270_000).step_by(500) {
        let p = block_progress(T + ms, departure, arrival, true);
        assert!(p >= last - 1e-12 && (0.0..=1.0).contains(&p), "{ms}: {p}");
        last = p;
    }
    assert_eq!(block_progress(arrival, departure, arrival, true), 1.0);
    // Ramps of 12 s: slow at both ends, a constant speed between.
    let speed = |ms: i64| block_progress(T + ms + 100, departure, arrival, true) - block_progress(T + ms, departure, arrival, true);
    assert!(speed(0) < speed(6_000) && speed(6_000) < speed(12_000));
    assert!((speed(50_000) - speed(200_000)).abs() < 1e-12);
    assert!(speed(269_800) < speed(264_000));
    // A short run ramps over a quarter of it.
    let short = |ms: i64| block_progress(T + ms, T, T + 40 * S, true);
    assert!((short(10_000) - 0.5 * (1.0 / 0.75) * 0.25).abs() < 1e-9);
    // Held at 0.96 until the arrival is observed.
    for ms in [250_000, 269_000, 270_000, 400_000] {
        assert!(block_progress(T + ms, departure, arrival, false) <= HOLD_FRACTION);
    }
    assert_eq!(block_progress(T + 400_000, departure, arrival, false), HOLD_FRACTION);
}

#[test]
fn estimate_follows_the_timetable_and_the_sighting() {
    let net = network();
    let l1 = net.services().iter().find(|s| s.train_number.as_str() == "L1").unwrap();
    let delay = 60 * S;
    // Before it leaves Prev, standing at A, between A and B.
    assert_eq!(estimate(&net, l1, delay, T - 200 * S, None), 0.0);
    assert_eq!(estimate(&net, l1, delay, T + 230 * S, None), 1.0);
    let between = estimate(&net, l1, delay, T + 300 * S, None);
    assert!(between > 1.0 && between < 2.0);
    // The estimate says "arrived at A"; the source still has it between Prev and A.
    let held = estimate(&net, l1, delay, T + 215 * S, Some(Sighting { from: 0, to: Some(1) }));
    assert_eq!(held, HOLD_FRACTION);
    // The source has it at A already: it is not drawn behind that.
    assert_eq!(estimate(&net, l1, delay, T - 30 * S, Some(Sighting { from: 1, to: None })), 1.0);
}

fn step(motion: &mut TrainMotion, target: f64, dt_ms: i64) -> knz_transit::motion::MotionFrame {
    motion.step(MotionInput { target, dt_ms, freeze: false, reduced_motion: false })
}

#[test]
fn never_moves_backwards_and_chases_with_25s() {
    let mut motion = TrainMotion::default();
    assert_eq!(step(&mut motion, 0.5, 16).position, 0.5);
    // A lower estimate holds the train where it is.
    let frame = step(&mut motion, 0.2, 16);
    assert_eq!((frame.position, frame.animating), (0.5, false));
    // A higher one is chased with a 2.5 s time constant.
    let frame = step(&mut motion, 1.5, 2_500);
    assert!((frame.position - (0.5 + (1.0 - (-1.0_f64).exp()))).abs() < 1e-9, "{}", frame.position);
    assert!(frame.animating);
    // Random estimates never move it back.
    let mut rng = Rng(7);
    let mut last = frame.position;
    for _ in 0..2_000 {
        let target = last - 0.5 + rng.below(1000) as f64 / 1000.0;
        let f = step(&mut motion, target, 1 + rng.below(100) as i64);
        assert!(f.position >= last, "{} < {last}", f.position);
        last = f.position;
    }
}

#[test]
fn live_aging_freezes_and_reduced_motion_jumps() {
    let mut motion = TrainMotion::default();
    step(&mut motion, 1.0, 16);
    let frozen = motion.step(MotionInput { target: 1.4, dt_ms: 5_000, freeze: true, reduced_motion: false });
    assert_eq!((frozen.position, frozen.animating), (1.0, false));
    let jumped = motion.step(MotionInput { target: 1.4, dt_ms: 16, freeze: false, reduced_motion: true });
    assert_eq!((jumped.position, jumped.animating), (1.4, false));
}

#[test]
fn long_jump_fades_out_and_in() {
    let mut motion = TrainMotion::default();
    step(&mut motion, 1.0, 16);
    let start = step(&mut motion, 2.6, 16);
    assert_eq!((start.position, start.opacity, start.animating), (1.0, 1.0, true));
    let half = step(&mut motion, 2.6, FADE_MS / 2);
    assert_eq!((half.position, half.opacity), (2.6, 0.0));
    let done = step(&mut motion, 2.6, FADE_MS);
    assert_eq!((done.position, done.opacity, done.animating), (2.6, 1.0, false));
    // 1.5 blocks or less glides.
    let glide = step(&mut motion, 4.1, 16);
    assert_eq!(glide.opacity, 1.0);
    assert!(glide.position > 2.6 && glide.position < 4.1);
}

#[test]
fn cars_stand_at_their_stop_and_appear_at_the_tunnel_mouth() {
    let face = face(A, |_| {});
    let formation = &face.face().formations[0];
    let mut cars = Vec::with_capacity(8);
    place_cars(face.face(), formation, 0.0, &mut cars);
    assert_eq!(cars.len(), 6);
    for (car, s) in cars.iter().zip([125_000.0, 105_000.0, 85_000.0, 65_000.0, 45_000.0, 25_000.0]) {
        let expected = [-75_000.0 + s, -26_600.0, -6_000.0];
        assert!(car.center_mm.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "k {}: {:?}", car.k, car.center_mm);
        assert_eq!(car.heading, [1.0, 0.0]);
    }
    // Arriving from the west, 101 m out: the track starts 35 m before the axis.
    place_cars(face.face(), formation, -101_000.0, &mut cars);
    assert_eq!(cars.iter().map(|c| c.k).collect::<Vec<_>>(), [0, 1, 2]);
    place_cars(face.face(), formation, -250_000.0, &mut cars);
    assert!(cars.is_empty());
    // Leaving to the east.
    place_cars(face.face(), formation, 81_000.0, &mut cars);
    assert_eq!(cars.iter().map(|c| c.k).collect::<Vec<_>>(), [2, 3, 4, 5]);
    // No allocation once warm.
    let capacity = cars.capacity();
    for i in 0..1_000 {
        place_cars(face.face(), formation, f64::from(i) * 100.0 - 50_000.0, &mut cars);
    }
    assert_eq!(cars.capacity(), capacity);
}

#[test]
fn nose_offset_follows_the_block() {
    let net = network();
    let l2 = net.services().iter().find(|s| s.train_number.as_str() == "L2").unwrap();
    let a_pos = l2.stop_pos(1).unwrap();
    let prev_to_a = block_mm(&net, l2, a_pos - 1).unwrap();
    // Prev is 1.35 km west of A on the invented island.
    assert!((prev_to_a / 1e6 - 1.348).abs() < 0.001, "{prev_to_a}");
    let block = |i| block_mm(&net, l2, i);
    assert_eq!(nose_offset_mm(1.0, a_pos, block), Some(0.0));
    assert!((nose_offset_mm(0.99, a_pos, block).unwrap() + 0.01 * prev_to_a).abs() < 1e-6);
    assert!(nose_offset_mm(1.2, a_pos, block).unwrap() > 0.0);
    assert_eq!(nose_offset_mm(2.5, a_pos, block), None);
    assert_eq!(nose_offset_mm(-0.5, 0, block), None);
}
