//! Circular Kalman heading-offset filter (`F-4`, `F-5`, `F-12`).
//!
//! Learns a single scalar offset `b` mapping the phone's yaw (magnetometer-free
//! `yaw_rel_deg` when present, or magnetic `heading_deg` otherwise) to
//! map-frame walking direction. Corridor alignment, sign anchors, connector
//! exit axes, and outdoor GNSS course correct `b`; a 3-step pocket-swing
//! filter prevents phone carry-pose transitions from corrupting it.
//!
//! Pure `f32`, zero heap allocations.

use std::f32::consts::{PI, TAU};

use crate::types::PdrStep;

const DEG: f32 = PI / 180.0;
/// Steps suppressed while the phone settles into a new carry pose.
const POSE_SETTLE_STEPS: u8 = 3;
/// Minimum posterior standard deviation so the filter stays responsive to drift.
const MIN_VAR_RAD2: f32 = (2.5 * DEG) * (2.5 * DEG);
/// Maximum posterior variance.
const MAX_VAR_RAD2: f32 = (70.0 * DEG) * (70.0 * DEG);
/// Gyro random-walk variance rate (~3.8°/sqrt(min)).
const GYRO_Q_RAD2_PER_S: f32 = (0.5 * DEG) * (0.5 * DEG);
/// Magnetic bias spatial random-walk when no gyro channel is available (3°/m).
const MAG_Q_RAD_PER_M: f32 = 3.0 * DEG;
/// Magnetometer innovation RMS above which we treat the area as steel-biased.
const STEEL_RMS_RAD: f32 = 25.0 * DEG;
/// Minimum interval between magnetometer updates once corridor-locked on gyro.
const LOCKED_MAG_INTERVAL_MS: i64 = 5_000;
/// Lower bound of Earth's clean indoor magnetic field band (µT).
const MAG_BAND_MIN_UT: f32 = 20.0;
/// Upper bound of Earth's clean indoor magnetic field band (µT).
const MAG_BAND_MAX_UT: f32 = 75.0;
/// Lower bound of clean outdoor geomagnetic field band (µT) for periodic mag fusion.
const OUTDOOR_MAG_MIN_UT: f32 = 28.0;
/// Upper bound of clean outdoor geomagnetic field band (µT) for periodic mag fusion.
const OUTDOOR_MAG_MAX_UT: f32 = 65.0;
/// Rapid `|Δ|B||` spike threshold (µT) indicating ferromagnetic distortion (steel/trains/gates).
const MAG_SPIKE_DELTA_UT: f32 = 12.0;
/// Consecutive stable in-band `|B|` samples required to clear a magnetometer veto.
const MAG_RECOVER_CLEAN_STEPS: u8 = 3;
/// Extra gyro variance added per vetoed step so heading uncertainty widens honestly.
const MAG_VETO_GYRO_VAR_RAD2: f32 = (1.5 * DEG) * (1.5 * DEG);

/// Wraps an angle in radians into `[-π, π)` in constant time.
#[inline]
pub(crate) fn wrap_rad(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let w = (a + PI).rem_euclid(TAU) - PI;
    if w >= PI {
        w - TAU
    } else {
        w
    }
}

/// Reduces degrees into `[0, 360)` before converting to radians so huge finite
/// angles never lose precision or overflow downstream arithmetic.
#[inline]
fn deg_to_rad(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    deg.rem_euclid(360.0) * DEG
}

/// Converts radians to `[0, 360)`, clamping the `-eps + 360 == 360` float edge to `0.0`.
#[inline]
fn rad_to_deg_360(rad: f32) -> f32 {
    let d = rad.to_degrees().rem_euclid(360.0);
    if d >= 360.0 {
        0.0
    } else {
        d
    }
}

/// Signed angular difference `a - b` in degrees, wrapped into `[-180, 180)`.
#[inline]
pub(crate) fn angle_diff_deg(a: f32, b: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() {
        return 0.0;
    }
    let mut d = (a.rem_euclid(360.0) - b.rem_euclid(360.0)).rem_euclid(360.0);
    if d >= 180.0 {
        d -= 360.0;
    }
    d
}

#[derive(Debug, Clone)]
pub struct HeadingFilter {
    /// Circular offset `b` (rad).
    /// - With gyro: `θ_map = yaw_rel + b`.
    /// - Without gyro: `θ_map = heading_true - b`.
    bias_rad: f32,
    var_rad2: f32,
    declination_rad: f32,
    initialized: bool,
    has_gyro: bool,
    corridor_locked: bool,
    last_step_ms: Option<i64>,
    last_mag_update_ms: Option<i64>,
    last_yaw_rad: Option<f32>,
    last_mag_rad: Option<f32>,
    last_theta_rad: Option<f32>,
    /// Remaining steps in the 3-step pocket-swing / pose-switch settling window.
    pose_settle_steps: u8,
    /// Re-anchor provisional offset on the first step after the swing finishes.
    reanchor_after_pose: bool,
    /// Steps to suppress magnetometer updates after a pose change so carry-mode
    /// offset is learned from corridor/anchor/GNSS rather than rotated mag.
    mag_suppress_steps: u8,
    /// Pending anchor facing angle observed before the next step.
    pending_anchor: Option<(f32, i64)>,
    /// Ring of last 4 step yaws (rad) for straight-walk spread check.
    recent_yaws: [f32; 4],
    recent_yaw_len: u8,
    recent_yaw_idx: u8,
    /// Ring of last 10 magnetometer innovations (rad) for steel-zone detection.
    mag_innovs: [f32; 10],
    mag_innov_len: u8,
    mag_innov_idx: u8,
    /// Previous finite `|B|` magnitude (µT) for `MAG-VETO` spike detection.
    prev_mag_ut: Option<f32>,
    /// True while `MAG-VETO` is actively rejecting corrupted magnetometer readings.
    mag_vetoed: bool,
    /// Consecutive stable in-band `|B|` samples observed while recovering from veto.
    mag_clean_streak: u8,
}

impl Default for HeadingFilter {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl HeadingFilter {
    pub fn new(declination_deg: f32) -> Self {
        let decl = if declination_deg.is_finite() { wrap_rad(deg_to_rad(declination_deg)) } else { 0.0 };
        Self {
            bias_rad: 0.0,
            var_rad2: (30.0 * DEG).powi(2),
            declination_rad: decl,
            initialized: false,
            has_gyro: false,
            corridor_locked: false,
            last_step_ms: None,
            last_mag_update_ms: None,
            last_yaw_rad: None,
            last_mag_rad: None,
            last_theta_rad: None,
            pose_settle_steps: 0,
            reanchor_after_pose: false,
            mag_suppress_steps: 0,
            pending_anchor: None,
            recent_yaws: [0.0; 4],
            recent_yaw_len: 0,
            recent_yaw_idx: 0,
            mag_innovs: [0.0; 10],
            mag_innov_len: 0,
            mag_innov_idx: 0,
            prev_mag_ut: None,
            mag_vetoed: false,
            mag_clean_streak: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.declination_rad / DEG);
    }

    /// True while `MAG-VETO` is rejecting anomalous magnetometer observations.
    pub fn is_mag_vetoed(&self) -> bool {
        self.mag_vetoed
    }

    /// Current learned offset in degrees (wrapped into `[-180, 180)`).
    pub fn offset_deg(&self) -> f32 {
        wrap_rad(self.bias_rad) / DEG
    }

    /// Processes one PDR step and returns `(map_heading_deg, sigma_deg)` for the HMM.
    #[inline(never)]
    pub fn on_step(&mut self, step: &PdrStep, step_length_m: f32, in_elevator: bool, is_outdoor: bool) -> (f32, f32) {
        let mag_acc_deg = if step.heading_accuracy_deg.is_finite() { step.heading_accuracy_deg.clamp(5.0, 180.0) } else { 180.0 };
        let mag_rad = wrap_rad(deg_to_rad(step.heading_deg) + if step.heading_true { 0.0 } else { self.declination_rad });
        let yaw_rel = step.yaw_rel_deg.filter(|y| y.is_finite()).map(|y| wrap_rad(deg_to_rad(y)));
        let dt_s = self.last_step_ms.map_or(0.5, |prev| (step.timestamp_ms.saturating_sub(prev) as f32 / 1_000.0).clamp(0.0, 60.0));
        self.last_step_ms = Some(self.last_step_ms.map_or(step.timestamp_ms, |prev| prev.max(step.timestamp_ms)));
        let mag_vetoed = self.update_mag_veto(step.mag_field_ut);
        if !mag_vetoed {
            self.last_mag_rad = Some(mag_rad);
        }

        // Pose-switch / pocket-swing handling (3-step settling filter).
        if step.pose_changed {
            self.pose_settle_steps = POSE_SETTLE_STEPS;
            self.reanchor_after_pose = true;
            self.mag_suppress_steps = 40;
            self.corridor_locked = false;
            self.var_rad2 = MAX_VAR_RAD2;
            self.recent_yaw_len = 0;
            self.recent_yaw_idx = 0;
        }

        if let Some(yaw) = yaw_rel {
            if !self.has_gyro {
                // Switch into gyro-yaw mode; seed offset from previous map heading or magnetometer.
                let ref_theta = self.last_theta_rad.unwrap_or(mag_rad);
                self.bias_rad = wrap_rad(ref_theta - yaw);
                self.var_rad2 = if mag_vetoed {
                    MAX_VAR_RAD2
                } else if self.initialized {
                    self.var_rad2.max((25.0 * DEG).powi(2))
                } else {
                    (35.0 * DEG).powi(2)
                };
                self.has_gyro = true;
                self.initialized = true;
                self.last_mag_update_ms = Some(step.timestamp_ms);
                self.recent_yaw_len = 0;
                self.recent_yaw_idx = 0;
                self.pose_settle_steps = 0;
                self.reanchor_after_pose = false;
                self.push_yaw(yaw);
            } else if self.pose_settle_steps > 0 {
                // Phone is mid-swing: ignore raw yaw for 3 steps while holding last map heading.
                self.pose_settle_steps -= 1;
                self.last_yaw_rad = Some(yaw);
                let theta = self.last_theta_rad.unwrap_or_else(|| wrap_rad(yaw + self.bias_rad));
                return (rad_to_deg_360(theta), 60.0);
            } else {
                if self.reanchor_after_pose {
                    self.reanchor_after_pose = false;
                    if let Some(prev_theta) = self.last_theta_rad {
                        self.bias_rad = wrap_rad(prev_theta - yaw);
                        self.var_rad2 = (55.0 * DEG).powi(2);
                    }
                } else {
                    self.var_rad2 = (self.var_rad2 + GYRO_Q_RAD2_PER_S * dt_s).min(MAX_VAR_RAD2);
                }
                self.push_yaw(yaw);
            }
            self.last_yaw_rad = Some(yaw);

            // Apply any pending sign anchor facing angle.
            self.apply_pending_anchor(step.timestamp_ms);

            // Magnetometer innovation tracking + steel-zone detection + MAG-VETO gate.
            // In gyro mode, periodic magnetometer fusion is strictly disabled indoors so
            // in-band traction/steel deflections cannot corrupt the gyro heading offset.
            if mag_vetoed {
                self.var_rad2 = (self.var_rad2 + MAG_VETO_GYRO_VAR_RAD2).min(MAX_VAR_RAD2);
                self.mag_suppress_steps = self.mag_suppress_steps.saturating_sub(1);
            } else if !in_elevator && self.mag_suppress_steps == 0 {
                let z_mag = wrap_rad(mag_rad - yaw);
                let innov = wrap_rad(z_mag - self.bias_rad);
                self.push_mag_innov(innov);
                let clean_band = step.mag_field_ut.is_none_or(|b| (OUTDOOR_MAG_MIN_UT..=OUTDOOR_MAG_MAX_UT).contains(&b));
                let due = self.last_mag_update_ms.is_none_or(|t| step.timestamp_ms.saturating_sub(t) >= LOCKED_MAG_INTERVAL_MS);
                if is_outdoor && clean_band && !self.in_steel_zone() && due {
                    let mut sigma_mag = mag_acc_deg.max(25.0) * DEG;
                    if self.corridor_locked {
                        sigma_mag = sigma_mag.max(60.0 * DEG);
                    }
                    self.kalman_update(z_mag, sigma_mag, false);
                    self.last_mag_update_ms = Some(step.timestamp_ms);
                }
            } else {
                self.mag_suppress_steps = self.mag_suppress_steps.saturating_sub(1);
            }

            let theta = wrap_rad(yaw + self.bias_rad);
            self.last_theta_rad = Some(theta);
            let sigma_theta = (self.var_rad2 + (4.0 * DEG).powi(2)).sqrt() / DEG;
            (rad_to_deg_360(theta), sigma_theta.clamp(5.0, 90.0))
        } else {
            // Magnetometer-only mode (no gyro yaw_rel_deg).
            if self.has_gyro {
                // Fell back from gyro to mag-only.
                self.has_gyro = false;
                self.bias_rad = 0.0;
                self.var_rad2 = (30.0 * DEG).powi(2);
                self.recent_yaw_len = 0;
            }
            if !self.initialized {
                self.initialized = true;
                self.bias_rad = 0.0;
                self.var_rad2 = (30.0 * DEG).powi(2);
            }
            if self.pose_settle_steps > 0 {
                self.pose_settle_steps -= 1;
                let theta = self.last_theta_rad.unwrap_or(mag_rad);
                return (rad_to_deg_360(theta), 60.0);
            }
            if mag_vetoed {
                self.var_rad2 = (self.var_rad2 + (8.0 * DEG).powi(2)).min(MAX_VAR_RAD2);
                self.apply_pending_anchor(step.timestamp_ms);
                let theta = self.last_theta_rad.unwrap_or_else(|| wrap_rad(mag_rad - self.bias_rad));
                self.last_theta_rad = Some(theta);
                let sigma_deg = (self.var_rad2.sqrt() / DEG).clamp(60.0, 90.0);
                return (rad_to_deg_360(theta), sigma_deg);
            }
            self.var_rad2 = (self.var_rad2 + (MAG_Q_RAD_PER_M * step_length_m.clamp(0.1, 2.0)).powi(2)).min((45.0 * DEG).powi(2));
            self.push_yaw(mag_rad);
            self.apply_pending_anchor(step.timestamp_ms);
            let theta = wrap_rad(mag_rad - self.bias_rad);
            self.last_theta_rad = Some(theta);
            let sigma_deg = if self.corridor_locked { (self.var_rad2.sqrt() / DEG).max(8.0).min(mag_acc_deg) } else { mag_acc_deg };
            (rad_to_deg_360(theta), sigma_deg)
        }
    }

    /// Corridor-alignment measurement along a straight flat corridor
    /// (`>= 8 m` run, `< 10°` bend, best-cluster mass `>= 0.85`).
    pub fn observe_corridor(&mut self, edge_bearing_deg: f32, width_m: Option<f32>, cluster_mass: f32) -> bool {
        if self.pose_settle_steps > 0
            || cluster_mass < 0.85
            || !edge_bearing_deg.is_finite()
            || self.recent_yaw_len < 4
            || self.recent_yaw_spread_rad() >= 15.0 * DEG
        {
            return false;
        }
        let width = width_m.filter(|w| w.is_finite()).unwrap_or(3.0).clamp(1.0, 20.0);
        // atan(x) ≈ x / (1 + 0.28 x²) for x ∈ [0.05, 1.0]; avoids linking libm::atanf.
        let x = width * 0.05;
        let sigma_rad = (6.0 * DEG + x / (1.0 + 0.28 * x * x)).clamp(6.0 * DEG, 18.0 * DEG);
        if self.observe_bearing(deg_to_rad(edge_bearing_deg), sigma_rad, true) {
            self.corridor_locked = true;
            self.mag_suppress_steps = 0;
            true
        } else {
            false
        }
    }

    /// Sign anchor `facing_deg` observation (`σ = 10°`).
    pub fn observe_anchor(&mut self, facing_deg: f32, timestamp_ms: i64) {
        if !facing_deg.is_finite() {
            return;
        }
        let facing_rad = wrap_rad(deg_to_rad(facing_deg));
        self.last_theta_rad = Some(facing_rad);
        self.pose_settle_steps = 0;
        self.mag_suppress_steps = 0;
        let fresh = self.last_step_ms.is_some_and(|t| timestamp_ms.saturating_sub(t).abs() <= 5_000);
        if !(fresh && self.observe_bearing(facing_rad, 10.0 * DEG, false)) {
            self.pending_anchor = Some((facing_rad, timestamp_ms));
        }
    }

    /// Connector exit-axis observation on the first steps after finishing a ride (`σ = 20°`).
    pub fn observe_exit_axis(&mut self, exit_bearing_deg: f32) {
        if self.pose_settle_steps == 0 && exit_bearing_deg.is_finite() {
            self.observe_bearing(deg_to_rad(exit_bearing_deg), 20.0 * DEG, false);
        }
    }

    /// Outdoor GNSS course observation (`σ = 15°`).
    pub fn observe_gnss_course(&mut self, course_deg: f32) {
        if self.pose_settle_steps == 0 && course_deg.is_finite() && self.observe_bearing(deg_to_rad(course_deg), 15.0 * DEG, false) {
            self.mag_suppress_steps = 0;
        }
    }

    fn apply_pending_anchor(&mut self, timestamp_ms: i64) {
        if let Some((facing_rad, anchor_ms)) = self.pending_anchor.take() {
            if timestamp_ms.saturating_sub(anchor_ms).abs() <= 5_000 && self.observe_bearing(facing_rad, 10.0 * DEG, false) {
                self.mag_suppress_steps = 0;
            }
        }
    }

    fn observe_bearing(&mut self, bearing_rad: f32, sigma_rad: f32, cap_45_deg: bool) -> bool {
        let z = if self.has_gyro {
            let Some(yaw) = self.last_yaw_rad else { return false };
            wrap_rad(bearing_rad - yaw)
        } else {
            let Some(mag) = self.last_mag_rad else { return false };
            wrap_rad(mag - bearing_rad)
        };
        self.kalman_update(z, sigma_rad, cap_45_deg)
    }

    fn kalman_update(&mut self, z_rad: f32, sigma_rad: f32, cap_45_deg: bool) -> bool {
        let r = sigma_rad * sigma_rad;
        let s = self.var_rad2 + r;
        let innov = wrap_rad(z_rad - self.bias_rad);
        let mut gate = 3.0 * s.sqrt();
        if cap_45_deg {
            gate = gate.min(45.0 * DEG);
        }
        if innov.abs() > gate {
            return false;
        }
        let k = self.var_rad2 / s;
        self.bias_rad = wrap_rad(self.bias_rad + k * innov);
        self.var_rad2 = ((1.0 - k) * self.var_rad2).max(MIN_VAR_RAD2);
        true
    }

    fn push_yaw(&mut self, yaw_rad: f32) {
        self.recent_yaws[self.recent_yaw_idx as usize] = yaw_rad;
        self.recent_yaw_idx = (self.recent_yaw_idx + 1) % 4;
        self.recent_yaw_len = (self.recent_yaw_len + 1).min(4);
    }

    fn recent_yaw_spread_rad(&self) -> f32 {
        let n = self.recent_yaw_len as usize;
        if n < 2 {
            return 0.0;
        }
        let base = self.recent_yaws[0];
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for &y in &self.recent_yaws[1..n] {
            let d = wrap_rad(y - base);
            lo = lo.min(d);
            hi = hi.max(d);
        }
        hi - lo
    }

    fn push_mag_innov(&mut self, innov_rad: f32) {
        self.mag_innovs[self.mag_innov_idx as usize] = innov_rad;
        self.mag_innov_idx = (self.mag_innov_idx + 1) % 10;
        self.mag_innov_len = (self.mag_innov_len + 1).min(10);
    }

    fn in_steel_zone(&self) -> bool {
        let n = self.mag_innov_len as usize;
        if n < 4 {
            return false;
        }
        let mean_sq = self.mag_innovs[..n].iter().map(|v| v * v).sum::<f32>() / n as f32;
        mean_sq.sqrt() > STEEL_RMS_RAD
    }

    /// `MAG-VETO`: rejects magnetometer observations when `|B|` falls outside Earth's
    /// clean indoor band (`20..=75 µT`) or jumps by `> 12 µT` in one step, recovering
    /// only after `MAG_RECOVER_CLEAN_STEPS` consecutive stable in-band samples (or
    /// consecutive absent `|B|` readings so missing telemetry cannot wedge the filter).
    fn update_mag_veto(&mut self, mag_field_ut: Option<f32>) -> bool {
        let Some(b) = mag_field_ut else {
            self.prev_mag_ut = None;
            if self.mag_vetoed {
                self.mag_clean_streak = self.mag_clean_streak.saturating_add(1);
                if self.mag_clean_streak >= MAG_RECOVER_CLEAN_STEPS {
                    self.mag_vetoed = false;
                    self.mag_clean_streak = 0;
                    return false;
                }
            }
            return self.mag_vetoed;
        };
        let in_band = b.is_finite() && (MAG_BAND_MIN_UT..=MAG_BAND_MAX_UT).contains(&b);
        if !in_band {
            self.mag_vetoed = true;
            self.mag_clean_streak = 0;
            if b.is_finite() {
                self.prev_mag_ut = Some(b);
            }
            return true;
        }
        let prev = self.prev_mag_ut;
        self.prev_mag_ut = Some(b);
        if !self.mag_vetoed {
            if prev.is_some_and(|p| (b - p).abs() > MAG_SPIKE_DELTA_UT) {
                self.mag_vetoed = true;
                self.mag_clean_streak = 0;
                return true;
            }
            false
        } else {
            let prev_in_band = prev.is_some_and(|p| (MAG_BAND_MIN_UT..=MAG_BAND_MAX_UT).contains(&p));
            if !prev_in_band {
                self.mag_clean_streak = 1;
            } else if prev.is_some_and(|p| (b - p).abs() > MAG_SPIKE_DELTA_UT) {
                self.mag_clean_streak = 0;
            } else {
                self.mag_clean_streak = self.mag_clean_streak.saturating_add(1);
            }
            if self.mag_clean_streak >= MAG_RECOVER_CLEAN_STEPS {
                self.mag_vetoed = false;
                self.mag_clean_streak = 0;
                false
            } else {
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gyro_filter_learns_steel_bias_and_pocket_switch() {
        let mut f = HeadingFilter::new(0.0);
        // True walking direction: 90° (east). Gyro zero: -140°. Magnetometer bias: +30°.
        let gyro_zero = -140.0f32;
        let true_dir = 90.0f32;
        let mut t = 0i64;
        for k in 0..20 {
            t += 500;
            let yaw_rel = (true_dir - gyro_zero).rem_euclid(360.0);
            let step = PdrStep {
                timestamp_ms: t,
                step_length_m: 0.7,
                heading_deg: (true_dir + 30.0).rem_euclid(360.0),
                heading_accuracy_deg: 25.0,
                yaw_rel_deg: Some(yaw_rel),
                pose_changed: false,
                heading_true: false,
                mag_field_ut: None,
            };
            let (h, _) = f.on_step(&step, 0.7, false, false);
            if k >= 4 {
                f.observe_corridor(true_dir, Some(3.0), 0.95);
            }
            if k == 19 {
                assert!(angle_diff_deg(h, true_dir).abs() < 3.0, "converged heading {h} vs {true_dir}");
            }
        }
        // Pocket switch: +90° added to phone yaw and heading.
        for k in 0..20 {
            t += 500;
            let yaw_rel = (true_dir - gyro_zero + 90.0).rem_euclid(360.0);
            let step = PdrStep {
                timestamp_ms: t,
                step_length_m: 0.7,
                heading_deg: (true_dir + 30.0 + 90.0).rem_euclid(360.0),
                heading_accuracy_deg: 25.0,
                yaw_rel_deg: Some(yaw_rel),
                pose_changed: k == 0,
                heading_true: false,
                mag_field_ut: None,
            };
            let (h, _) = f.on_step(&step, 0.7, false, false);
            if k >= 6 {
                f.observe_corridor(true_dir, Some(3.0), 0.95);
            }
            if k == 19 {
                assert!(angle_diff_deg(h, true_dir).abs() < 3.0, "post-pocket heading {h} vs {true_dir}");
            }
        }
    }

    #[test]
    fn wrap_rad_and_extreme_angles_finish_instantly_and_remain_finite() {
        for a in [1e10f32, -1e10, 1e30, -1e30, f32::MAX, f32::MIN, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, PI, -PI] {
            let w = wrap_rad(a);
            assert!(w.is_finite(), "wrap_rad({a}) = {w}");
            assert!((-PI..PI).contains(&w), "wrap_rad({a}) = {w} out of [-pi, pi)");
        }

        let mut f = HeadingFilter::new(1e10);
        for (k, (hdg, yaw)) in [(1e10f32, Some(1e9f32)), (-1e10, Some(-1e9)), (1e10, None), (-1e10, Some(1e9))].into_iter().enumerate() {
            let step = PdrStep {
                timestamp_ms: (k as i64 + 1) * 500,
                step_length_m: 0.7,
                heading_deg: hdg,
                heading_accuracy_deg: 25.0,
                yaw_rel_deg: yaw,
                pose_changed: false,
                heading_true: false,
                mag_field_ut: None,
            };
            let (h, s) = f.on_step(&step, 0.7, false, false);
            assert!(h.is_finite() && (0.0..360.0).contains(&h), "step {k}: heading {h}");
            assert!(s.is_finite() && s > 0.0, "step {k}: sigma {s}");
        }
        f.observe_anchor(1e10, 2_500);
        assert!(f.offset_deg().is_finite());
        let step = PdrStep {
            timestamp_ms: 3_000,
            step_length_m: 0.7,
            heading_deg: -1e10,
            heading_accuracy_deg: 25.0,
            yaw_rel_deg: Some(1e9),
            pose_changed: false,
            heading_true: true,
            mag_field_ut: None,
        };
        let (h, s) = f.on_step(&step, 0.7, false, false);
        assert!(h.is_finite() && s.is_finite());
    }

    #[test]
    fn corridor_alignment_always_gates_45_deg_even_at_high_variance() {
        let mut f = HeadingFilter::new(0.0);
        // Walk steadily at 50° (diagonal across a 0°/90° grid hall).
        for k in 0..6i64 {
            let step = PdrStep {
                timestamp_ms: (k + 1) * 500,
                step_length_m: 0.7,
                heading_deg: 50.0,
                heading_accuracy_deg: 25.0,
                yaw_rel_deg: Some(50.0),
                pose_changed: false,
                heading_true: true,
                mag_field_ut: None,
            };
            f.on_step(&step, 0.7, false, false);
        }
        // Variance is still high (> 20°), yet a 50° corridor mismatch must be gated out.
        assert!(!f.observe_corridor(0.0, Some(6.0), 0.95));
        assert!(!f.corridor_locked);
        // A corridor within 45° (e.g. 20° offset) is accepted.
        assert!(f.observe_corridor(70.0, Some(3.0), 0.95));
        assert!(f.corridor_locked);
    }

    #[test]
    fn mag_veto_rejects_out_of_band_and_spike_anomalies_and_recovers_after_clean_streak() {
        let mut f = HeadingFilter::new(0.0);
        let step_with = |t: i64, hdg: f32, yaw: Option<f32>, mag_ut: Option<f32>| PdrStep {
            timestamp_ms: t,
            step_length_m: 0.7,
            heading_deg: hdg,
            heading_accuracy_deg: 15.0,
            yaw_rel_deg: yaw,
            pose_changed: false,
            heading_true: true,
            mag_field_ut: mag_ut,
        };
        // Seed clean heading at 90° with clean 48 µT Earth field.
        let (h0, s0) = f.on_step(&step_with(1_000, 90.0, Some(0.0), Some(48.0)), 0.7, false, true);
        assert!(!f.is_mag_vetoed());
        assert!(angle_diff_deg(h0, 90.0).abs() < 1.0);
        let bias_before = f.offset_deg();

        // Walk past steel beam / train: |B| jumps to 95 µT (> 75 µT) with +110° corrupted azimuth.
        let mut last_sigma = s0;
        for k in 0..5i64 {
            let (h, s) = f.on_step(&step_with(7_000 + k * 1_000, 200.0, Some(0.0), Some(95.0)), 0.7, false, true);
            assert!(f.is_mag_vetoed(), "high |B| must trigger MAG-VETO");
            assert!(angle_diff_deg(h, 90.0).abs() < 1.0, "gyro heading must stay uncorrupted: {h}");
            assert!((f.offset_deg() - bias_before).abs() < 1e-3, "bias must not fuse corrupted mag");
            assert!(s >= last_sigma - 1e-4, "uncertainty must widen during veto: {s} vs {last_sigma}");
            last_sigma = s;
        }
        assert!(last_sigma > s0, "uncertainty should be wider after vetoed steps: {last_sigma} vs {s0}");

        // Recovery requires 3 consecutive clean in-band samples (48 µT).
        f.on_step(&step_with(13_000, 200.0, Some(0.0), Some(48.0)), 0.7, false, true);
        assert!(f.is_mag_vetoed(), "1 clean sample is not enough to clear veto");
        f.on_step(&step_with(14_000, 200.0, Some(0.0), Some(48.0)), 0.7, false, true);
        assert!(f.is_mag_vetoed(), "2 clean samples are not enough to clear veto");
        f.on_step(&step_with(15_000, 100.0, Some(0.0), Some(48.0)), 0.7, false, true);
        assert!(!f.is_mag_vetoed(), "3rd consecutive clean sample must clear veto");

        // Low |B| (< 20 µT) also vetoes.
        f.on_step(&step_with(21_000, 250.0, Some(0.0), Some(12.0)), 0.7, false, true);
        assert!(f.is_mag_vetoed(), "low |B| (< 20 µT) must trigger MAG-VETO");

        // Recover again with 3 clean samples.
        for k in 0..3i64 {
            f.on_step(&step_with(22_000 + k * 500, 90.0, Some(0.0), Some(47.0)), 0.7, false, true);
        }
        assert!(!f.is_mag_vetoed());

        // Rapid in-band spike |Δ|B|| > 12 µT (47 -> 63 µT) must also veto!
        let bias_pre_spike = f.offset_deg();
        f.on_step(&step_with(30_000, 220.0, Some(0.0), Some(63.0)), 0.7, false, true);
        assert!(f.is_mag_vetoed(), "rapid |Δ|B|| = 16 µT spike must trigger MAG-VETO");
        assert!((f.offset_deg() - bias_pre_spike).abs() < 1e-3, "spike azimuth must not fuse");
    }

    #[test]
    fn indoor_gyro_mode_ignores_in_band_traction_deflection() {
        let mut f = HeadingFilter::new(0.0);
        let mk = |t: i64, hdg: f32, yaw: f32, mag_ut: f32| PdrStep {
            timestamp_ms: t,
            step_length_m: 0.7,
            heading_deg: hdg,
            heading_accuracy_deg: 15.0,
            yaw_rel_deg: Some(yaw),
            pose_changed: false,
            heading_true: true,
            mag_field_ut: Some(mag_ut),
        };
        // Cold-start indoors at 90° with gyro yaw 0° -> offset = +90°.
        let (h0, _) = f.on_step(&mk(1_000, 90.0, 0.0, 48.0), 0.7, false, false);
        assert!(angle_diff_deg(h0, 90.0).abs() < 1e-3);
        let locked_offset = f.offset_deg();

        // Walk indoors for 60 s (120 steps) under a steady 45° traction deflection whose |B| = 48 µT
        // stays inside the [20, 75] µT band (so MAG-VETO alone would not catch it).
        for k in 1..=120i64 {
            let t = 1_000 + k * 500;
            let (h, _) = f.on_step(&mk(t, 135.0, 0.0, 48.0), 0.7, false, false);
            assert!(angle_diff_deg(h, 90.0).abs() < 1.0, "step {k}: indoor heading drifted to {h}");
        }
        assert!(
            angle_diff_deg(f.offset_deg(), locked_offset).abs() < 1.0,
            "indoor gyro offset corrupted: {} vs {}",
            f.offset_deg(),
            locked_offset
        );

        // Now step outdoors with clean geomagnetic field (|B| = 46 µT) and a gentle 18° true correction:
        // once the indoor steel-zone innovation window clears, outdoor periodic fusion gently pulls offset.
        let mut outdoor_f = HeadingFilter::new(0.0);
        outdoor_f.on_step(&mk(1_000, 90.0, 0.0, 46.0), 0.7, false, true);
        let start_offset = outdoor_f.offset_deg();
        for k in 1..=30i64 {
            let t = 1_000 + k * 1_000;
            outdoor_f.on_step(&mk(t, 108.0, 0.0, 46.0), 0.7, false, true);
        }
        let delta = angle_diff_deg(outdoor_f.offset_deg(), start_offset);
        assert!(delta > 5.0 && delta < 18.5, "outdoor clean mag should gently pull offset, got delta={delta}");
    }

    #[test]
    fn mag_veto_in_mag_only_mode_holds_last_heading_and_widens_sigma() {
        let mut f = HeadingFilter::new(0.0);
        let mk = |t: i64, hdg: f32, mag_ut: Option<f32>| PdrStep {
            timestamp_ms: t,
            step_length_m: 0.7,
            heading_deg: hdg,
            heading_accuracy_deg: 20.0,
            yaw_rel_deg: None,
            pose_changed: false,
            heading_true: true,
            mag_field_ut: mag_ut,
        };
        let (h0, s0) = f.on_step(&mk(1_000, 90.0, Some(48.0)), 0.7, false, false);
        assert!(!f.is_mag_vetoed());
        assert!(angle_diff_deg(h0, 90.0).abs() < 1.0 && s0 <= 25.0);

        // Corrupted steel reading (110 µT, heading spun to 250°) must be vetoed.
        let (h1, s1) = f.on_step(&mk(1_500, 250.0, Some(110.0)), 0.7, false, false);
        assert!(f.is_mag_vetoed());
        assert!(angle_diff_deg(h1, 90.0).abs() < 1.0, "mag-only veto must hold prior heading, got {h1}");
        assert!(s1 >= 60.0, "mag-only veto must report wide sigma, got {s1}");
    }

    #[test]
    fn mag_veto_clears_when_mag_field_ut_is_absent_for_consecutive_steps() {
        let mut f = HeadingFilter::new(0.0);
        let mk = |t: i64, hdg: f32, mag_ut: Option<f32>| PdrStep {
            timestamp_ms: t,
            step_length_m: 0.7,
            heading_deg: hdg,
            heading_accuracy_deg: 20.0,
            yaw_rel_deg: None,
            pose_changed: false,
            heading_true: true,
            mag_field_ut: mag_ut,
        };
        f.on_step(&mk(1_000, 90.0, Some(48.0)), 0.7, false, false);
        f.on_step(&mk(1_500, 250.0, Some(110.0)), 0.7, false, false);
        assert!(f.is_mag_vetoed());

        // 1st and 2nd None steps keep veto latched, 3rd clears it so sigma is never permanently wedged.
        f.on_step(&mk(2_000, 100.0, None), 0.7, false, false);
        assert!(f.is_mag_vetoed());
        f.on_step(&mk(2_500, 100.0, None), 0.7, false, false);
        assert!(f.is_mag_vetoed());
        let (h3, s3) = f.on_step(&mk(3_000, 100.0, None), 0.7, false, false);
        assert!(!f.is_mag_vetoed(), "consecutive None |B| steps must release MAG-VETO");
        assert!(angle_diff_deg(h3, 100.0).abs() < 1.0 && s3 <= 25.0, "heading should resume normally, got ({h3}, {s3})");
    }
}
