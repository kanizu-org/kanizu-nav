//! Pure deterministic 2D ↔ 3D tilt-blend functions (Arena 1).
//!
//! Every curve is a pure function of normalised tilt `τ ∈ [0, 1]` derived
//! from camera pitch (`0` = top-down 2D ortho plan, `1` = 3D oblique at
//! [`TILT_3D`]).
//!
//! - [`lens_matrix_blend`] remaps perceptual perspective fraction `λ ∈ [0, 1]`
//!   through reciprocal focus distance `t = λ / (λ + d · (1 − λ))` so
//!   `ortho.lerp(persp, t)` produces linear foreshortening instead of jumping
//!   to ~96% perspective on frame 1.
//! - [`mesh_alpha`] ramps 3D massing in (`0 → 1`) while the 2D plan stays
//!   opaque, and [`plan_alpha`] then dissolves the 2D plan (`1 → 0`) over
//!   opaque 3D massing via `plan_prepass` + `Equal` `plan_color`, eliminating
//!   both backdrop bleed-through and multi-layer double-darkening.
//! - [`circulation_explode_matrix`] keeps multi-storey circulation at
//!   `explode_y(k, 0.0)` once `τ > CIRCULATION_EXPLODE_TAU` (`0.05`) so
//!   stairs and escalators never detach from lower slabs mid-tilt.
//! - Under `reduced_motion`, [`TiltBlend::evaluate`] snaps discretely between
//!   pure 2D (`τ = 0`) and pure 3D (`τ = 1`) with no protracted mid-tilt
//!   cross-fade.

use std::f32::consts::PI;

use crate::camera::TILT_3D;
use crate::math::Mat4;

/// Pitch threshold below which releasing a tilt gesture snaps back to exact
/// `0.0` 2D ortho (`plan_2d`): `8°`.
pub const SNAP_TO_2D_DEG: f32 = 8.0;
pub const SNAP_TO_2D_RAD: f32 = SNAP_TO_2D_DEG * PI / 180.0;

/// Normalised tilt above which multi-storey circulation uses
/// `Mat4::explode_y(k, 0.0)` so stairs and escalators stay anchored to both
/// slabs throughout the tilt transition (Arena 1 Mandatory Fix #4).
pub const CIRCULATION_EXPLODE_TAU: f32 = 0.05;

/// Normalised tilt band `[MESH_FADE_START, MESH_FADE_END]` over which 3D
/// massing fades in from `0` to `1`.
pub const MESH_FADE_START: f32 = 0.05;
pub const MESH_FADE_END: f32 = 0.25;

/// Normalised tilt band `[PLAN_FADE_START, PLAN_FADE_END]` over which the 2D
/// IMDF plan fades out from `1` to `0` using `plan_prepass` + `Equal` blend.
pub const PLAN_FADE_START: f32 = 0.25;
pub const PLAN_FADE_END: f32 = 0.65;

/// Normalised tilt band `[BUILDING_RISE_START, BUILDING_RISE_END]` over which
/// surrounding LOD1 buildings rise from flush (`0`) to full height (`1`).
/// Starts at `0.25` (once 3D station massing is 100% opaque) so buildings never
/// overlap a mid-fade translucent floor slab or opaque 2D underlay.
pub const BUILDING_RISE_START: f32 = 0.25;
pub const BUILDING_RISE_END: f32 = 0.95;

/// Normalised tilt band `[HOST_CROWN_RISE_START, HOST_CROWN_RISE_END]` over
/// which elevated `host_building` upper tower crowns fade/rise in after the
/// 2D plan has nearly dissolved.
pub const HOST_CROWN_RISE_START: f32 = 0.55;
pub const HOST_CROWN_RISE_END: f32 = 1.0;

/// Cubic Hermite smoothstep on `[edge0, edge1]`.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Normalised tilt `τ ∈ [0, 1]` from camera pitch in radians (`0` = overhead,
/// [`TILT_3D`] or steeper = `1`).
#[inline]
pub fn tau_from_tilt(tilt_rad: f32) -> f32 {
    if !tilt_rad.is_finite() {
        return 0.0;
    }
    (tilt_rad / TILT_3D).clamp(0.0, 1.0)
}

/// Discrete snap threshold in normalised `τ` under reduced motion.
const REDUCED_SNAP_TAU: f32 = 0.5;

/// Effective `τ` after applying reduced-motion snapping.
#[inline]
pub fn effective_tau(tau: f32, reduced_motion: bool) -> f32 {
    let t = if tau.is_finite() { tau.clamp(0.0, 1.0) } else { 0.0 };
    if reduced_motion {
        if t < REDUCED_SNAP_TAU {
            0.0
        } else {
            1.0
        }
    } else {
        t
    }
}

/// Perceptual perspective blend `λ(τ) ∈ [0, 1]`.
#[inline]
pub fn lens(tau: f32) -> f32 {
    smoothstep(0.0, 1.0, tau)
}

/// Reciprocal-distance remap from perceptual perspective fraction `λ ∈ [0, 1]`
/// and focus distance `d` (metres) to the matrix interpolation weight
/// `t = λ / (λ + d · (1 − λ))` for `ortho.lerp(persp, t)`.
///
/// With `P(t) = (1 − t) · ortho + t · persp`, a point at camera depth `d + Δz`
/// scales by `1 / (1 + λ · Δz / d)`, making foreshortening strictly linear in
/// `λ` at every zoom span while preserving focus-plane scale and depth
/// monotonicity.
#[inline]
pub fn lens_matrix_blend(lambda: f32, distance_m: f32) -> f32 {
    if !lambda.is_finite() || lambda <= 0.0 {
        return 0.0;
    }
    if lambda >= 1.0 {
        return 1.0;
    }
    let d = if distance_m.is_finite() && distance_m > 0.0 { distance_m } else { 1.0 };
    let denom = lambda + d * (1.0 - lambda);
    if denom > 0.0 {
        (lambda / denom).clamp(0.0, 1.0)
    } else {
        lambda
    }
}

/// Opacity of the 2D IMDF plan at normalised tilt `τ ∈ [0, 1]`.
///
/// `1.0` from pure 2D through [`PLAN_FADE_START`], then smoothly dissolves to
/// `0.0` by [`PLAN_FADE_END`].
#[inline]
pub fn plan_alpha(tau: f32) -> f32 {
    1.0 - smoothstep(PLAN_FADE_START, PLAN_FADE_END, tau)
}

/// Opacity of 3D floor massing at normalised tilt `τ ∈ [0, 1]`.
///
/// `0.0` in pure 2D up to [`MESH_FADE_START`], ramping smoothly to `1.0` by
/// [`MESH_FADE_END`] before the 2D plan begins dissolving.
#[inline]
pub fn mesh_alpha(tau: f32) -> f32 {
    smoothstep(MESH_FADE_START, MESH_FADE_END, tau)
}

/// Rising height factor `building_rise(τ) ∈ [0, 1]` for surrounding LOD1
/// buildings.
///
/// Stays completely flush (`0.0`) through [`BUILDING_RISE_START`] (`0.25`) so
/// footprints remain flat in pure 2D and early tilt, then rises with cubic
/// ease-out `1 - (1 - smoothstep(0.25, 0.95, τ))^3` to full height (`1.0`).
#[inline]
pub fn building_rise(tau: f32) -> f32 {
    let t = smoothstep(BUILDING_RISE_START, BUILDING_RISE_END, tau);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// Delayed rise factor `host_crown_rise(τ) ∈ [0, 1]` for elevated
/// `host_building` upper tower crowns (`smoothstep(0.55, 1.0, τ)`).
#[inline]
pub fn host_crown_rise(tau: f32) -> f32 {
    smoothstep(HOST_CROWN_RISE_START, HOST_CROWN_RISE_END, tau)
}

/// Whether multi-storey circulation should use the exploded Y-scale matrix
/// `Mat4::explode_y(k, 0.0)` rather than a single-floor translation (Arena 1
/// Mandatory Fix #4).
#[inline]
pub fn use_exploded_circulation(tau: f32) -> bool {
    tau.is_finite() && tau > CIRCULATION_EXPLODE_TAU
}

/// Explosion matrix for multi-storey circulation (`lo_y < hi_y`) at normalised
/// tilt `τ`, explosion factor `k`, and active floor elevation `active_y`.
///
/// Once `τ > CIRCULATION_EXPLODE_TAU` (`0.05`), returns `Mat4::explode_y(k, 0.0)`
/// so stairs and escalators bridge `lo_y · k` to `hi_y · k` continuously and
/// never detach from lower slabs mid-tilt.
#[inline]
pub fn circulation_explode_matrix(tau: f32, k: f32, active_y: f32) -> Mat4 {
    if use_exploded_circulation(tau) {
        Mat4::explode_y(k, 0.0)
    } else {
        Mat4::explode_y(1.0, active_y * (k - 1.0))
    }
}

/// Whether releasing a tilt gesture at `tilt_rad` should snap back to exact
/// `0.0` 2D ortho (`plan_2d`).
#[inline]
pub fn should_snap_to_2d(tilt_rad: f32) -> bool {
    tilt_rad.is_finite() && tilt_rad < SNAP_TO_2D_RAD
}

/// Complete deterministic tilt-blend state for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TiltBlend {
    /// Effective normalised tilt `τ ∈ [0, 1]`.
    pub tau: f32,
    /// Perceptual perspective blend `λ ∈ [0, 1]`.
    pub lens: f32,
    /// Opacity of the 2D IMDF plan (`0..=1`).
    pub plan_alpha: f32,
    /// Opacity multiplier of 3D floor massing (`0..=1`).
    pub mesh_alpha: f32,
    /// Rising height factor (`0..=1`) of surrounding LOD1 buildings.
    pub building_rise: f32,
    /// Delayed rising factor (`0..=1`) of elevated `host_building` upper crowns.
    pub host_crown_rise: f32,
    /// True when multi-storey circulation uses `explode_y(k, 0.0)`.
    pub explode_circulation: bool,
}

impl TiltBlend {
    /// Evaluates every tilt-blend curve from raw camera pitch `tilt_rad`.
    /// When `reduced_motion` is true, snaps discretely to `τ = 0` or `τ = 1`.
    pub fn from_tilt(tilt_rad: f32, reduced_motion: bool) -> Self {
        Self::from_tau(tau_from_tilt(tilt_rad), reduced_motion)
    }

    /// Evaluates every tilt-blend curve from normalised tilt `τ ∈ [0, 1]`.
    pub fn from_tau(tau: f32, reduced_motion: bool) -> Self {
        let tau = effective_tau(tau, reduced_motion);
        Self {
            tau,
            lens: lens(tau),
            plan_alpha: plan_alpha(tau),
            mesh_alpha: mesh_alpha(tau),
            building_rise: building_rise(tau),
            host_crown_rise: host_crown_rise(tau),
            explode_circulation: use_exploded_circulation(tau),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_and_monotonicity_of_blend_curves() {
        let b0 = TiltBlend::from_tau(0.0, false);
        assert_eq!(b0.tau, 0.0);
        assert_eq!(b0.lens, 0.0);
        assert_eq!(b0.plan_alpha, 1.0);
        assert_eq!(b0.mesh_alpha, 0.0);
        assert!(!b0.explode_circulation);

        let b1 = TiltBlend::from_tau(1.0, false);
        assert_eq!(b1.tau, 1.0);
        assert_eq!(b1.lens, 1.0);
        assert_eq!(b1.plan_alpha, 0.0);
        assert_eq!(b1.mesh_alpha, 1.0);
        assert!(b1.explode_circulation);

        let mut prev_plan = 1.0f32;
        let mut prev_mesh = 0.0f32;
        let mut prev_lens = 0.0f32;
        for step in 0..=100 {
            let tau = step as f32 / 100.0;
            let b = TiltBlend::from_tau(tau, false);
            assert!(b.plan_alpha <= prev_plan + 1e-6, "plan_alpha must be monotonically non-increasing at τ={tau}");
            assert!(b.mesh_alpha >= prev_mesh - 1e-6, "mesh_alpha must be monotonically non-decreasing at τ={tau}");
            assert!(b.lens >= prev_lens - 1e-6, "lens must be monotonically non-decreasing at τ={tau}");
            // No backdrop bleed-through: at every τ at least one of plan or mesh is 100% opaque.
            assert!(b.plan_alpha >= 0.999 || b.mesh_alpha >= 0.999, "backdrop bleed-through at τ={tau}: plan={}, mesh={}", b.plan_alpha, b.mesh_alpha);
            prev_plan = b.plan_alpha;
            prev_mesh = b.mesh_alpha;
            prev_lens = b.lens;
        }
        // Mid-tilt (τ = 0.5): plan is actively cross-fading while 3D mesh is opaque.
        let mid = TiltBlend::from_tau(0.5, false);
        assert!(mid.plan_alpha > 0.1 && mid.plan_alpha < 0.9, "mid-tilt plan_alpha={}", mid.plan_alpha);
        assert_eq!(mid.mesh_alpha, 1.0);
        assert!((mid.lens - 0.5).abs() < 1e-5);
    }

    #[test]
    fn reduced_motion_snaps_discretely_without_crossfade() {
        for step in 0..=100 {
            let tau = step as f32 / 100.0;
            let b = TiltBlend::from_tau(tau, true);
            assert!(b.tau == 0.0 || b.tau == 1.0, "reduced_motion tau must snap: {b:?}");
            assert!(b.plan_alpha == 0.0 || b.plan_alpha == 1.0, "no mid-tilt plan crossfade: {b:?}");
            assert!(b.mesh_alpha == 0.0 || b.mesh_alpha == 1.0, "no mid-tilt mesh crossfade: {b:?}");
            assert_eq!(b.plan_alpha + b.mesh_alpha, 1.0);
        }
    }

    #[test]
    fn reciprocal_distance_lens_makes_foreshortening_linear() {
        let d = 235.23f32; // span = 100 m at 24 deg FOV
        assert_eq!(lens_matrix_blend(0.0, d), 0.0);
        assert_eq!(lens_matrix_blend(1.0, d), 1.0);
        // For every perceptual λ, the effective perspective weight (t*d)/((1-t)+t*d) equals λ.
        for step in 1..100 {
            let lambda = step as f32 / 100.0;
            let t = lens_matrix_blend(lambda, d);
            let effective = (t * d) / ((1.0 - t) + t * d);
            assert!((effective - lambda).abs() < 1e-5, "λ={lambda}, t={t}, effective={effective}");
        }
        // Frame 1 at λ = 0.1 must be 10% foreshortening, NOT the old 96.3% jump.
        let t_01 = lens_matrix_blend(0.1, d);
        assert!(t_01 < 0.001, "t(0.1, 235m) should be tiny (~0.00047), got {t_01}");
    }

    #[test]
    fn circulation_explode_matrix_holds_continuity_above_005() {
        assert!(!use_exploded_circulation(0.0));
        assert!(!use_exploded_circulation(0.05));
        assert!(use_exploded_circulation(0.051));
        assert!(use_exploded_circulation(0.5));
        assert!(use_exploded_circulation(1.0));

        let k = 1.8;
        let m = circulation_explode_matrix(0.06, k, 5.0);
        assert_eq!(m, Mat4::explode_y(k, 0.0));
        // Maps lower slab y = 0 to 0 and upper slab y = 5 to 5 * k.
        assert!((m.transform_point(crate::math::vec3(0.0, 0.0, 0.0)).y - 0.0).abs() < 1e-6);
        assert!((m.transform_point(crate::math::vec3(0.0, 5.0, 0.0)).y - 5.0 * k).abs() < 1e-6);
    }

    #[test]
    fn snap_to_2d_threshold_is_eight_degrees() {
        assert!(should_snap_to_2d(0.0));
        assert!(should_snap_to_2d(7.9_f32.to_radians()));
        assert!(!should_snap_to_2d(8.0_f32.to_radians()));
        assert!(!should_snap_to_2d(TILT_3D));
    }

    #[test]
    fn building_rise_is_flush_in_2d_monotonic_and_snaps_under_reduced_motion() {
        assert_eq!(TiltBlend::from_tau(0.0, false).building_rise, 0.0);
        assert_eq!(TiltBlend::from_tau(BUILDING_RISE_START, false).building_rise, 0.0);
        assert_eq!(TiltBlend::from_tau(BUILDING_RISE_END, false).building_rise, 1.0);
        assert_eq!(TiltBlend::from_tau(1.0, false).building_rise, 1.0);
        let mid = TiltBlend::from_tau(0.60, false).building_rise;
        // At t = 0.5 (midpoint of [0.25, 0.95]), cubic ease-out 1 - (1 - 0.5)^3 = 0.875.
        assert!((mid - 0.875).abs() < 1e-5, "mid building_rise = {mid}");

        let mut prev = 0.0f32;
        let mut prev_crown = 0.0f32;
        for step in 0..=100 {
            let tau = step as f32 / 100.0;
            let b = TiltBlend::from_tau(tau, false);
            assert!(b.building_rise >= prev - 1e-6 && (0.0..=1.0).contains(&b.building_rise), "tau={tau}, r={}, prev={prev}", b.building_rise);
            assert!(
                b.host_crown_rise >= prev_crown - 1e-6 && (0.0..=1.0).contains(&b.host_crown_rise),
                "tau={tau}, crown={}, prev={prev_crown}",
                b.host_crown_rise
            );
            prev = b.building_rise;
            prev_crown = b.host_crown_rise;

            let reduced = TiltBlend::from_tau(tau, true);
            assert!(reduced.building_rise == 0.0 || reduced.building_rise == 1.0, "reduced_motion must snap building_rise: {}", reduced.building_rise);
            assert!(reduced.host_crown_rise == 0.0 || reduced.host_crown_rise == 1.0, "reduced_motion must snap host_crown_rise: {}", reduced.host_crown_rise);
        }
        assert_eq!(TiltBlend::from_tau(HOST_CROWN_RISE_START, false).host_crown_rise, 0.0);
        assert_eq!(TiltBlend::from_tau(1.0, false).host_crown_rise, 1.0);
    }
}
