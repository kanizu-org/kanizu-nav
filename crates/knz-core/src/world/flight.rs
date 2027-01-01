use std::f64::consts::{PI, TAU};

use super::OriginShift;

const RHO: f64 = 1.4;
const RHO2: f64 = RHO * RHO;
const FADE_S: f64 = 0.2;

pub fn needs_flight(distance_m: f64, w0: f64, w1: f64, station_changed: bool) -> bool {
    station_changed || distance_m > 2. * w0.max(w1)
}

/// East, north and height in the active frame. Bearing follows scene azimuth
/// (positive turns screen-up from north towards west). Spans must be positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldView {
    pub focus_enu: [f64; 3],
    pub span_m: f64,
    pub bearing_rad: f64,
    pub tilt_rad: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightSample {
    pub view: WorldView,
    pub opacity: f64,
}

#[derive(Default)]
struct Velocity {
    focus: [f64; 3],
    log_span: f64,
    bearing: f64,
    tilt: f64,
}

/// Van Wijk & Nuij pan/zoom. The clock is external: sample with elapsed
/// seconds since launch (or since the latest retarget).
pub struct Flight {
    start: WorldView,
    end: WorldView,
    distance: f64,
    r0: f64,
    length: f64,
    reduced_motion: bool,
    velocity: Velocity,
    shift: Option<OriginShift>,
    stopped_at: Option<f64>,
}

impl Flight {
    /// Input tilt is the desired close-up tilt; sampling flattens it at height.
    pub fn new(start: WorldView, end: WorldView, reduced_motion: bool) -> Self {
        let distance = (end.focus_enu[0] - start.focus_enu[0]).hypot(end.focus_enu[1] - start.focus_enu[1]);
        let (w0, w1) = (start.span_m, end.span_m);
        let (r0, length) = if reduced_motion {
            (0., 0.)
        } else if distance < 1. {
            (0., (w1 / w0).ln().abs() / RHO)
        } else {
            let v = RHO2 * distance;
            let dw = w1 * w1 - w0 * w0;
            let b0 = (dw + v * v) / (2. * w0 * v);
            let b1 = (dw - v * v) / (2. * w1 * v);
            let (r0, r1) = ((-b0).asinh(), (-b1).asinh());
            (r0, (r1 - r0) / RHO)
        };
        Self { start, end, distance, r0, length, reduced_motion, velocity: Velocity::default(), shift: None, stopped_at: None }
    }

    pub fn path_length(&self) -> f64 {
        self.length
    }

    pub fn duration_s(&self) -> f64 {
        if self.reduced_motion {
            FADE_S
        } else {
            (self.length / 2.2).clamp(0.65, 3.5)
        }
    }

    fn interpolate(&self, time: f64) -> WorldView {
        let t = time / self.duration_s();
        if t <= 0. {
            return self.start;
        }
        let a = self.start;
        let b = self.end;
        let turn = (b.bearing_rad - a.bearing_rad + PI).rem_euclid(TAU) - PI;
        if t >= 1. {
            return WorldView { bearing_rad: a.bearing_rad + turn, ..b };
        }
        let ease = t * t * (3. - 2. * t);
        let (span, progress) = if self.distance < 1. {
            (a.span_m * (b.span_m / a.span_m).powf(ease), ease)
        } else {
            let r = self.r0 + RHO * self.length * ease;
            let scale = a.span_m * self.r0.cosh();
            let dist = (scale * r.tanh() - a.span_m * self.r0.sinh()) / RHO2;
            (scale / r.cosh(), (dist / self.distance).clamp(0., 1.))
        };
        // Hermite tangent from the previous move. Unit derivative at zero,
        // zero value and derivative after a brief handoff. Use log span to
        // preserve relative zoom speed without permitting a negative span.
        let carry = time * (1. - time / 0.12).max(0.).powi(2);
        let v = &self.velocity;
        WorldView {
            focus_enu: std::array::from_fn(|i| a.focus_enu[i] + (b.focus_enu[i] - a.focus_enu[i]) * progress + v.focus[i] * carry),
            span_m: span * (v.log_span * carry).exp(),
            bearing_rad: a.bearing_rad + turn * ease + v.bearing * carry,
            tilt_rad: a.tilt_rad + (b.tilt_rad - a.tilt_rad) * ease + v.tilt * carry,
        }
    }

    fn raw(&self, time: f64) -> FlightSample {
        let t = self.stopped_at.unwrap_or(time).clamp(0., self.duration_s());
        let (mut view, opacity) = if self.reduced_motion {
            let phase = 2. * t / FADE_S - 1.;
            (if phase < 0. { self.start } else { self.end }, phase.abs())
        } else {
            (self.interpolate(t), 1.)
        };
        if let Some(shift) = self.shift {
            shift.rebase_view(&mut view);
        }
        FlightSample { view, opacity }
    }

    pub fn sample(&self, elapsed_s: f64) -> FlightSample {
        let mut sample = self.raw(elapsed_s);
        sample.view.tilt_rad *= ((8000. - sample.view.span_m) / 6500.).clamp(0., 1.);
        sample
    }

    /// Keep the original curve and clock. Project its samples directly into
    /// the latest frame rather than accumulating errors over grid crossings.
    pub fn rebase(&mut self, shift: OriginShift) {
        self.shift = Some(self.shift.map_or(shift, |old| old.from.shift_to(shift.to)));
    }

    /// Freeze at the gesture's timestamp and return the view to take over.
    pub fn cancel(&mut self, elapsed_s: f64) -> FlightSample {
        self.stopped_at.get_or_insert(elapsed_s);
        self.sample(elapsed_s)
    }

    pub fn retarget(&mut self, elapsed_s: f64, target: WorldView) {
        let start = self.raw(elapsed_s).view;
        let mut next = Self::new(start, target, self.reduced_motion);
        if !self.reduced_motion && self.stopped_at.is_none() && elapsed_s > 0. && elapsed_s < self.duration_s() {
            // Differentiate the displayed path, including any prior handoff
            // and change of frame. No frame-rate or wall-clock dependence.
            const DT: f64 = 1e-5;
            let a = self.raw(elapsed_s - DT).view;
            let b = self.raw(elapsed_s + DT).view;
            next.velocity = Velocity {
                focus: std::array::from_fn(|i| (b.focus_enu[i] - a.focus_enu[i]) / (2. * DT)),
                log_span: (b.span_m / a.span_m).ln() / (2. * DT),
                bearing: (b.bearing_rad - a.bearing_rad) / (2. * DT),
                tilt: (b.tilt_rad - a.tilt_rad) / (2. * DT),
            };
        }
        *self = next;
    }
}
