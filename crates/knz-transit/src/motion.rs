//! How a train moves on screen (SPEC §9.6).
//!
//! Presentation only: nothing here is an input to car choice or catch math.
//! Positions are in stop positions of one service: `i` is the train standing
//! at its `i`-th stop, `i + f` is a fraction `f` of the way to the next.

use crate::calibration::{Face, Formation};
use crate::geom::{self, PointMm};
use crate::ids::UnixMs;
use crate::live::Sighting;
use crate::network::{Network, Service};

/// A train is held here until the source shows its arrival.
pub const HOLD_FRACTION: f64 = 0.96;
/// Acceleration and braking last `min(12 s, 0.25 × run)`.
pub const MAX_EASE_MS: f64 = 12_000.0;
/// A new estimate is chased with this time constant.
pub const CHASE_TAU_MS: f64 = 2_500.0;
/// A jump longer than this fades out and in instead of gliding.
pub const FADE_JUMP_BLOCKS: f64 = 1.5;
/// Fade out, jump, fade in.
pub const FADE_MS: i64 = 300;

/// `u = (now − est_departure) / (est_arrival − est_departure)`, in `[0, 1]`.
pub fn time_fraction(now: UnixMs, departure: UnixMs, arrival: UnixMs) -> f64 {
    if arrival <= departure {
        return if now >= arrival { 1.0 } else { 0.0 };
    }
    ((now - departure) as f64 / (arrival - departure) as f64).clamp(0.0, 1.0)
}

/// The share of the block covered at `now`: constant acceleration and
/// braking of `min(12 s, 0.25 × run)` around a constant speed, held at 0.96
/// until `arrival_observed`.
pub fn block_progress(now: UnixMs, departure: UnixMs, arrival: UnixMs, arrival_observed: bool) -> f64 {
    let u = time_fraction(now, departure, arrival);
    let run = (arrival - departure).max(0) as f64;
    let eased = if run <= 0.0 {
        u
    } else {
        let a = MAX_EASE_MS.min(0.25 * run) / run; // ramp, as a share of the run
        let v = 1.0 / (1.0 - a); // top speed, share of the block per share of the run
        if u < a {
            0.5 * v * u * u / a
        } else if u <= 1.0 - a {
            0.5 * v * a + v * (u - a)
        } else {
            1.0 - 0.5 * v * (1.0 - u) * (1.0 - u) / a
        }
    };
    if arrival_observed {
        eased
    } else {
        eased.min(HOLD_FRACTION)
    }
}

/// Estimated position of `service` at `now`, with the delay applied once.
///
/// With a live sighting the train is kept between the stop it was last
/// seen leaving (or at) and 0.96 of the way to the next one, so it never
/// arrives on screen before the source says so. Without one, the timetable alone moves it.
pub fn estimate(network: &Network, service: &Service, delay_ms: i64, now: UnixMs, sighting: Option<Sighting>) -> f64 {
    let at = |s: Option<i32>| s.map(|s| network.unix_ms(s) + delay_ms);
    let stops = &service.stops;
    let mut position = 0.0;
    for (i, pair) in stops.windows(2).enumerate() {
        let (Some(leaves), Some(arrives)) = (at(pair[0].departure_s.or(pair[0].arrival_s)), at(pair[1].arrival_s.or(pair[1].departure_s))) else { continue };
        if now < leaves {
            break;
        }
        position = if now < arrives { i as f64 + block_progress(now, leaves, arrives, true) } else { (i + 1) as f64 };
    }
    match sighting {
        Some(s) => position.clamp(s.from as f64, s.from as f64 + HOLD_FRACTION),
        None => position,
    }
}

/// Length of block `i` (stop `i` to stop `i + 1`) in millimetres, on straight station-to-station lines.
pub fn block_mm(network: &Network, service: &Service, i: usize) -> Option<f64> {
    let (from, to) = (service.stops.get(i)?, service.stops.get(i + 1)?);
    network.straight_mm(from.station, to.station)
}

/// What to draw for one train this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionFrame {
    pub position: f64,
    /// 1 when fully shown; lower while fading across a long jump.
    pub opacity: f32,
    /// Keeps the frame loop awake. A standing train lets it sleep.
    pub animating: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct MotionInput {
    /// The newest [`estimate`].
    pub target: f64,
    pub dt_ms: i64,
    /// `LiveAging`: the train stops moving.
    pub freeze: bool,
    /// Jump between states without animation.
    pub reduced_motion: bool,
}

#[derive(Debug, Clone, Copy)]
struct Fade {
    elapsed_ms: i64,
    to: f64,
}

/// The displayed position of one train. It never moves backwards.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrainMotion {
    shown: Option<f64>,
    fade: Option<Fade>,
}

impl TrainMotion {
    pub fn step(&mut self, input: MotionInput) -> MotionFrame {
        let Some(mut shown) = self.shown else {
            self.shown = Some(input.target);
            return MotionFrame { position: input.target, opacity: 1.0, animating: false };
        };
        if let Some(mut fade) = self.fade {
            fade.elapsed_ms += input.dt_ms.max(0);
            let half = FADE_MS / 2;
            if fade.elapsed_ms >= half {
                shown = shown.max(fade.to);
            }
            self.shown = Some(shown);
            if fade.elapsed_ms >= FADE_MS {
                self.fade = None;
                return MotionFrame { position: shown, opacity: 1.0, animating: false };
            }
            self.fade = Some(fade);
            let opacity = ((fade.elapsed_ms - half).abs() as f32 / half as f32).min(1.0);
            return MotionFrame { position: shown, opacity, animating: true };
        }
        let gap = input.target - shown;
        if input.freeze || gap <= 0.0 {
            return MotionFrame { position: shown, opacity: 1.0, animating: false };
        }
        if input.reduced_motion {
            self.shown = Some(input.target);
            return MotionFrame { position: input.target, opacity: 1.0, animating: false };
        }
        if gap > FADE_JUMP_BLOCKS {
            self.fade = Some(Fade { elapsed_ms: 0, to: input.target });
            return MotionFrame { position: shown, opacity: 1.0, animating: true };
        }
        let step = gap * (1.0 - (-(input.dt_ms.max(0) as f64) / CHASE_TAU_MS).exp());
        shown = if gap - step < 1e-4 { input.target } else { shown + step };
        self.shown = Some(shown);
        MotionFrame { position: shown, opacity: 1.0, animating: shown < input.target }
    }
}

/// How far the nose is past its stop position at the stop `station_pos`, in
/// millimetres along the direction of travel: negative while arriving, 0
/// while standing, positive while leaving. `None` when the train is more than
/// one block away. `block` gives the length of block `i` ([`block_mm`]).
pub fn nose_offset_mm(position: f64, station_pos: usize, block: impl Fn(usize) -> Option<f64>) -> Option<f64> {
    let gap = position - station_pos as f64;
    if gap == 0.0 {
        Some(0.0)
    } else if (-1.0..0.0).contains(&gap) {
        Some(gap * block(station_pos.checked_sub(1)?)?)
    } else if gap > 0.0 && gap <= 1.0 {
        Some(gap * block(station_pos)?)
    } else {
        None
    }
}

/// One car drawn at a face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceCar {
    pub k: u8,
    /// On `track_mm`, in package millimetres.
    pub center_mm: PointMm,
    /// Unit direction of travel in the ground plane `(east, north)`.
    pub heading: [f64; 2],
}

/// Places the cars of `formation` along `face.track_mm`, the nose
/// `nose_offset_mm` past its stop position. A car whose centre falls
/// outside the track is not drawn: cars appear at the tunnel mouth.
/// `out` is cleared and reused, so a warm buffer allocates nothing.
pub fn place_cars(face: &Face, formation: &Formation, nose_offset_mm: f64, out: &mut Vec<FaceCar>) {
    out.clear();
    let Some(nose) = formation.nose_s_mm else { return };
    let sign = f64::from(formation.travel_sign);
    let nose = f64::from(nose) + sign * nose_offset_mm;
    for k in 0..formation.cars {
        let s = nose - sign * (f64::from(k) + 0.5) * f64::from(formation.car_pitch_mm);
        let (Some(p), Some(ahead)) = (geom::point_at(&face.axis_mm, s), geom::point_at(&face.axis_mm, s + sign * 1000.0)) else { continue };
        let Some((center_mm, _, true)) = geom::project(&face.track_mm, p) else { continue };
        let (dx, dy) = (ahead[0] - p[0], ahead[1] - p[1]);
        let len = dx.hypot(dy);
        if len > 0.0 {
            out.push(FaceCar { k, center_mm, heading: [dx / len, dy / len] });
        }
    }
}
