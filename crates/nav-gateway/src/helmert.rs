//! Least-squares 2D Helmert (similarity) transform and the ADR-04 RMS gate.
//!
//! ```text
//! x' = tx + s·(cos θ·x − sin θ·y)
//! y' = ty + s·(sin θ·x + cos θ·y)
//! ```
//!
//! With `a = s·cos θ` and `b = s·sin θ` the model is linear in
//! `(a, b, tx, ty)`, so the least-squares solution is closed-form: no
//! iteration, no initial guess, nothing that can fail to converge.

use serde::{Deserialize, Serialize};

/// ADR-04: an alignment whose RMS residual reaches this is never published.
pub const RMS_GATE_M: f64 = 1.0;

/// Two points determine a similarity transform exactly and leave zero
/// residual whatever their quality. The gate needs redundancy to mean anything.
pub const MIN_CONTROL_POINTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HelmertParams {
    pub tx_m: f64,
    pub ty_m: f64,
    pub scale: f64,
    pub rotation_rad: f64,
}

impl HelmertParams {
    pub const IDENTITY: Self = Self { tx_m: 0.0, ty_m: 0.0, scale: 1.0, rotation_rad: 0.0 };

    pub fn apply(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.rotation_rad.sin_cos();
        [self.tx_m + self.scale * (cos * x - sin * y), self.ty_m + self.scale * (sin * x + cos * y)]
    }

    /// The transform that undoes this one.
    pub fn inverse(&self) -> Self {
        let inverse = Self { tx_m: 0.0, ty_m: 0.0, scale: 1.0 / self.scale, rotation_rad: -self.rotation_rad };
        let [tx_m, ty_m] = inverse.apply([-self.tx_m, -self.ty_m]);
        Self { tx_m, ty_m, ..inverse }
    }
}

/// One control point: the same place in the source and the target frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PointPair {
    pub source: [f64; 2],
    pub target: [f64; 2],
}

/// `transformed − target` for one control point, in target-frame metres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Residual {
    pub east_m: f64,
    pub north_m: f64,
    pub norm_m: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HelmertSolution {
    pub params: HelmertParams,
    /// One per input pair, in input order.
    pub residuals: Vec<Residual>,
    /// `sqrt(Σ |residual|² / n)`.
    pub rms_m: f64,
    pub max_residual_m: f64,
}

impl HelmertSolution {
    pub fn passes_gate(&self) -> bool {
        self.rms_m < RMS_GATE_M
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HelmertError {
    #[error("{have} usable control point(s); at least {need} are required")]
    TooFewPoints { have: usize, need: usize },
    #[error("control points coincide in the source frame; the transform is undetermined")]
    Degenerate,
    #[error("a control point coordinate is not a finite number")]
    NonFinite,
}

pub fn solve(pairs: &[PointPair]) -> Result<HelmertSolution, HelmertError> {
    if pairs.len() < MIN_CONTROL_POINTS {
        return Err(HelmertError::TooFewPoints { have: pairs.len(), need: MIN_CONTROL_POINTS });
    }
    if pairs.iter().any(|p| p.source.iter().chain(&p.target).any(|v| !v.is_finite())) {
        return Err(HelmertError::NonFinite);
    }
    let n = pairs.len() as f64;
    let mean = |pick: fn(&PointPair) -> f64| pairs.iter().map(pick).sum::<f64>() / n;
    let (sx, sy) = (mean(|p| p.source[0]), mean(|p| p.source[1]));
    let (tx, ty) = (mean(|p| p.target[0]), mean(|p| p.target[1]));

    // Centring first keeps the sums well-conditioned when coordinates are
    // hundreds of metres from the origin.
    let (mut dot, mut cross, mut spread) = (0.0, 0.0, 0.0);
    for p in pairs {
        let (x, y) = (p.source[0] - sx, p.source[1] - sy);
        let (u, v) = (p.target[0] - tx, p.target[1] - ty);
        dot += x * u + y * v;
        cross += x * v - y * u;
        spread += x * x + y * y;
    }
    // A square centimetre of total spread is no baseline to fit against.
    if spread < 1e-4 {
        return Err(HelmertError::Degenerate);
    }
    let (a, b) = (dot / spread, cross / spread);
    let scale = a.hypot(b);
    if scale < 1e-9 {
        return Err(HelmertError::Degenerate);
    }
    let params = HelmertParams { tx_m: tx - (a * sx - b * sy), ty_m: ty - (b * sx + a * sy), scale, rotation_rad: b.atan2(a) };

    let residuals: Vec<Residual> = pairs
        .iter()
        .map(|p| {
            let [x, y] = params.apply(p.source);
            let (east_m, north_m) = (x - p.target[0], y - p.target[1]);
            Residual { east_m, north_m, norm_m: east_m.hypot(north_m) }
        })
        .collect();
    let rms_m = (residuals.iter().map(|r| r.norm_m * r.norm_m).sum::<f64>() / n).sqrt();
    let max_residual_m = residuals.iter().map(|r| r.norm_m).fold(0.0, f64::max);
    Ok(HelmertSolution { params, residuals, rms_m, max_residual_m })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRUTH: HelmertParams = HelmertParams { tx_m: 4.2, ty_m: -2.75, scale: 1.0006, rotation_rad: 0.006_1 };

    fn grid() -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [80.0, 0.0], [80.0, 40.0], [0.0, 40.0], [40.0, -40.0], [120.0, 5.0], [20.0, 15.0]]
    }

    fn pairs(noise: impl Fn(usize) -> [f64; 2]) -> Vec<PointPair> {
        grid()
            .into_iter()
            .enumerate()
            .map(|(i, source)| {
                let [x, y] = TRUTH.apply(source);
                let [nx, ny] = noise(i);
                PointPair { source, target: [x + nx, y + ny] }
            })
            .collect()
    }

    #[test]
    fn recovers_an_exact_transform() {
        let solution = solve(&pairs(|_| [0.0, 0.0])).unwrap();
        assert!((solution.params.tx_m - TRUTH.tx_m).abs() < 1e-9);
        assert!((solution.params.ty_m - TRUTH.ty_m).abs() < 1e-9);
        assert!((solution.params.scale - TRUTH.scale).abs() < 1e-12);
        assert!((solution.params.rotation_rad - TRUTH.rotation_rad).abs() < 1e-12);
        assert!(solution.rms_m < 1e-9 && solution.passes_gate());
    }

    #[test]
    fn survey_noise_passes_the_gate_and_is_reported_per_point() {
        let solution = solve(&pairs(|i| [0.2 * ((i * 7 % 5) as f64 - 2.0) / 2.0, 0.2 * ((i * 3 % 5) as f64 - 2.0) / 2.0])).unwrap();
        assert!(solution.passes_gate(), "rms {}", solution.rms_m);
        assert!(solution.rms_m > 0.05 && solution.rms_m < 0.4, "rms {}", solution.rms_m);
        assert_eq!(solution.residuals.len(), 7);
        let recomputed = (solution.residuals.iter().map(|r| r.east_m.powi(2) + r.north_m.powi(2)).sum::<f64>() / 7.0).sqrt();
        assert!((recomputed - solution.rms_m).abs() < 1e-12);
        assert!(solution.max_residual_m >= solution.rms_m);
    }

    #[test]
    fn one_missurveyed_point_fails_the_gate() {
        let solution = solve(&pairs(|i| if i == 2 { [6.0, -5.0] } else { [0.0, 0.0] })).unwrap();
        assert!(!solution.passes_gate(), "rms {}", solution.rms_m);
        let worst = solution.residuals.iter().map(|r| r.norm_m).fold(0.0, f64::max);
        assert_eq!(worst, solution.residuals[2].norm_m, "the bad point carries the largest residual");
    }

    /// The gate is strict: exactly 1.0 m fails.
    #[test]
    fn gate_is_strictly_below_one_metre() {
        let at = |rms_m| HelmertSolution { params: HelmertParams::IDENTITY, residuals: Vec::new(), rms_m, max_residual_m: rms_m };
        assert!(at(0.999_999).passes_gate());
        assert!(!at(1.0).passes_gate());
        assert!(!at(f64::NAN).passes_gate());
    }

    #[test]
    fn refuses_underdetermined_and_degenerate_input() {
        let two = &pairs(|_| [0.0, 0.0])[..2];
        assert_eq!(solve(two), Err(HelmertError::TooFewPoints { have: 2, need: 3 }));
        let stacked: Vec<PointPair> = (0..4).map(|i| PointPair { source: [5.0, 5.0], target: [i as f64, 0.0] }).collect();
        assert_eq!(solve(&stacked), Err(HelmertError::Degenerate));
        let mut bad = pairs(|_| [0.0, 0.0]);
        bad[0].target[1] = f64::NAN;
        assert_eq!(solve(&bad), Err(HelmertError::NonFinite));
    }

    #[test]
    fn inverse_undoes_apply() {
        let inverse = TRUTH.inverse();
        for point in grid() {
            let [x, y] = inverse.apply(TRUTH.apply(point));
            assert!((x - point[0]).abs() < 1e-9 && (y - point[1]).abs() < 1e-9);
        }
    }
}
