//! Per-station alignment of the upstream feed onto the canonical package frame.
//!
//! Both sides of a control point are georeferenced, so each is first taken
//! to the package's local ENU metres by the exact zero-PROJ pipeline
//! ([`crate::geo`]); the Helmert transform then absorbs what is left — the
//! offset, rotation and scale error of the upstream's floor-plan drawing.
//! Fitting in metres about the station anchor keeps the solve
//! well-conditioned and makes the residuals directly readable.

use serde::Serialize;

use crate::geo::EnuFrame;
use crate::helmert::{self, HelmertError, HelmertParams, PointPair, Residual, RMS_GATE_M};
use crate::model::ControlPoint;
use crate::upstream::SourcePoint;

/// A control point farther than this from the station anchor is a typo.
const MAX_ANCHOR_DISTANCE_M: f64 = 10_000.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PointReport {
    pub id: String,
    pub label: Option<String>,
    pub enabled: bool,
    /// The upstream position, in package ENU metres, before alignment.
    pub source_enu: [f64; 2],
    /// Where the package says the point is.
    pub target_enu: [f64; 2],
    /// Where the solved transform puts the upstream position.
    pub aligned_enu: [f64; 2],
    /// `aligned − target`. Reported for disabled points too, so an operator
    /// can see how far off an excluded point is.
    pub residual: Residual,
}

/// Everything the Ops Console shows about one solve.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlignmentReport {
    pub params: HelmertParams,
    pub rotation_deg: f64,
    /// RMS residual over the enabled points.
    pub rms_m: f64,
    pub max_residual_m: f64,
    pub gate_m: f64,
    pub passes_gate: bool,
    pub used_points: usize,
    pub points: Vec<PointReport>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AlignmentError {
    #[error(transparent)]
    Helmert(#[from] HelmertError),
    #[error("control point id `{0}` is used more than once")]
    DuplicateId(String),
    #[error("control point `{0}` has an empty id")]
    EmptyId(usize),
    #[error("control point `{0}` is not within 10 km of the station anchor")]
    FarFromAnchor(String),
}

/// Solves the alignment for `control_points` in the frame of one package.
pub fn evaluate(frame: &EnuFrame, control_points: &[ControlPoint]) -> Result<AlignmentReport, AlignmentError> {
    let mut placed = Vec::with_capacity(control_points.len());
    for (index, point) in control_points.iter().enumerate() {
        if point.id.trim().is_empty() {
            return Err(AlignmentError::EmptyId(index));
        }
        if control_points[..index].iter().any(|earlier| earlier.id == point.id) {
            return Err(AlignmentError::DuplicateId(point.id.clone()));
        }
        let values = [point.source_x, point.source_y, point.target_lon, point.target_lat];
        if values.iter().any(|v| !v.is_finite()) || point.target_lat.abs() > 90.0 || point.target_lon.abs() > 180.0 {
            return Err(HelmertError::NonFinite.into());
        }
        let pair = PointPair { source: frame.mercator_to_enu(point.source_x, point.source_y), target: frame.to_enu(point.target_lon, point.target_lat) };
        if pair.source.iter().chain(&pair.target).any(|v| !v.is_finite() || v.abs() > MAX_ANCHOR_DISTANCE_M) {
            return Err(AlignmentError::FarFromAnchor(point.id.clone()));
        }
        placed.push(pair);
    }

    let enabled: Vec<PointPair> = control_points.iter().zip(&placed).filter(|(point, _)| point.enabled).map(|(_, pair)| pair.clone()).collect();
    let solution = helmert::solve(&enabled)?;

    let points = control_points
        .iter()
        .zip(&placed)
        .map(|(point, pair)| {
            let aligned_enu = solution.params.apply(pair.source);
            let (east_m, north_m) = (aligned_enu[0] - pair.target[0], aligned_enu[1] - pair.target[1]);
            PointReport {
                id: point.id.clone(),
                label: point.label.clone(),
                enabled: point.enabled,
                source_enu: pair.source,
                target_enu: pair.target,
                aligned_enu,
                residual: Residual { east_m, north_m, norm_m: east_m.hypot(north_m) },
            }
        })
        .collect();

    let mut warnings = Vec::new();
    if enabled.len() == helmert::MIN_CONTROL_POINTS {
        warnings.push("Solved from the minimum of three points: one bad point can hide in the fit. Add more.".to_owned());
    }
    if (solution.params.scale - 1.0).abs() > 0.02 {
        warnings.push(format!("Scale {:.4} is more than 2 % from 1: check the control points' units and CRS.", solution.params.scale));
    }
    if solution.params.rotation_rad.abs() > 10f64.to_radians() {
        warnings.push(format!("Rotation of {:.1}° is unusually large for a georeferenced feed.", solution.params.rotation_rad.to_degrees()));
    }

    Ok(AlignmentReport {
        params: solution.params,
        rotation_deg: solution.params.rotation_rad.to_degrees(),
        rms_m: solution.rms_m,
        max_residual_m: solution.max_residual_m,
        gate_m: RMS_GATE_M,
        passes_gate: solution.passes_gate(),
        used_points: enabled.len(),
        points,
        warnings,
    })
}

/// Places upstream coordinates in the canonical frame of one station.
#[derive(Debug, Clone, Copy)]
pub struct Aligner {
    pub frame: EnuFrame,
    pub params: HelmertParams,
}

impl Aligner {
    /// Canonical `(east, north)` metres of an upstream point.
    pub fn place(&self, point: SourcePoint) -> [f64; 2] {
        self.params.apply(self.frame.mercator_to_enu(point.x, point.y))
    }
}

#[cfg(test)]
mod tests {
    use knz_core::geo::Anchor;

    use super::*;

    const ANCHOR: Anchor = Anchor { lon: 10.0, lat: 45.0, elev_m: 0.0 };
    /// What the upstream's drawing does to the truth.
    const DRAWING_ERROR: HelmertParams = HelmertParams { tx_m: 4.2, ty_m: -2.75, scale: 1.0006, rotation_rad: 0.006_1 };

    /// Control points whose upstream side is the truth pushed through the
    /// inverse of the drawing error, plus `noise_m(i)` of survey error.
    fn control_points(noise_m: impl Fn(usize) -> [f64; 2]) -> Vec<ControlPoint> {
        let frame = EnuFrame::new(ANCHOR);
        let to_upstream = DRAWING_ERROR.inverse();
        [[0.0, 0.0], [80.0, 0.0], [80.0, 20.0], [40.0, -40.0], [120.0, 2.0], [20.0, 15.0]]
            .into_iter()
            .enumerate()
            .map(|(i, truth)| {
                let [nx, ny] = noise_m(i);
                let [sx, sy] = to_upstream.apply(truth);
                let (source_x, source_y) = frame.enu_to_mercator([sx + nx, sy + ny]);
                let (target_lon, target_lat) = frame.from_enu(truth);
                ControlPoint { id: format!("cp-{i}"), label: None, source_x, source_y, target_lon, target_lat, enabled: true }
            })
            .collect()
    }

    #[test]
    fn recovers_the_drawing_error_through_the_full_coordinate_pipeline() {
        let report = evaluate(&EnuFrame::new(ANCHOR), &control_points(|_| [0.0, 0.0])).unwrap();
        assert!(report.passes_gate && report.rms_m < 1e-5, "rms {}", report.rms_m);
        assert!((report.params.tx_m - DRAWING_ERROR.tx_m).abs() < 1e-5 && (report.params.ty_m - DRAWING_ERROR.ty_m).abs() < 1e-5);
        assert!((report.params.scale - DRAWING_ERROR.scale).abs() < 1e-7);
        assert!((report.rotation_deg - DRAWING_ERROR.rotation_rad.to_degrees()).abs() < 1e-6);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn a_bad_point_fails_the_gate_and_disabling_it_passes() {
        let frame = EnuFrame::new(ANCHOR);
        let mut points = control_points(|i| if i == 3 { [7.0, 4.0] } else { [0.1, -0.1] });
        let failing = evaluate(&frame, &points).unwrap();
        assert!(!failing.passes_gate && failing.rms_m >= 1.0, "rms {}", failing.rms_m);

        points[3].enabled = false;
        let passing = evaluate(&frame, &points).unwrap();
        assert!(passing.passes_gate, "rms {}", passing.rms_m);
        assert_eq!(passing.used_points, 5);
        // The excluded point is still reported, with the error that got it excluded.
        assert!(!passing.points[3].enabled && passing.points[3].residual.norm_m > 5.0);
        assert!(passing.max_residual_m < 1.0, "the excluded point does not count towards the fit's statistics");
    }

    #[test]
    fn refuses_malformed_control_points() {
        let frame = EnuFrame::new(ANCHOR);
        let good = control_points(|_| [0.0, 0.0]);
        let mut duplicate = good.clone();
        duplicate[1].id = "cp-0".into();
        assert_eq!(evaluate(&frame, &duplicate), Err(AlignmentError::DuplicateId("cp-0".into())));
        let mut far = good.clone();
        far[2].target_lon = 11.0;
        assert_eq!(evaluate(&frame, &far), Err(AlignmentError::FarFromAnchor("cp-2".into())));
        let mut too_few = good.clone();
        for point in &mut too_few[2..] {
            point.enabled = false;
        }
        assert_eq!(evaluate(&frame, &too_few), Err(AlignmentError::Helmert(HelmertError::TooFewPoints { have: 2, need: 3 })));
        let mut nan = good;
        nan[0].source_x = f64::NAN;
        assert_eq!(evaluate(&frame, &nan), Err(AlignmentError::Helmert(HelmertError::NonFinite)));
    }

    #[test]
    fn warns_about_implausible_fits() {
        let frame = EnuFrame::new(ANCHOR);
        // An upstream that wrote ground metres where Web Mercator metres belong,
        // forgetting the projection's 1/cos(lat) stretch: scale ≈ 1.414 at 45°.
        let (x0, y0) = crate::geo::wgs84_to_epsg3857(ANCHOR.lon, ANCHOR.lat);
        let points: Vec<ControlPoint> = [[0.0, 0.0], [80.0, 0.0], [80.0, 40.0], [0.0, 40.0]]
            .into_iter()
            .enumerate()
            .map(|(i, [east, north])| {
                let (target_lon, target_lat) = frame.from_enu([east, north]);
                ControlPoint { id: format!("cp-{i}"), label: None, source_x: x0 + east, source_y: y0 + north, target_lon, target_lat, enabled: true }
            })
            .collect();
        let report = evaluate(&frame, &points).unwrap();
        assert!(report.warnings.iter().any(|w| w.contains("Scale")), "{:?}", report.warnings);
        let minimal = evaluate(&frame, &control_points(|_| [0.0, 0.0])[..3]).unwrap();
        assert!(minimal.warnings.iter().any(|w| w.contains("minimum of three")));
    }
}
