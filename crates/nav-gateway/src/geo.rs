//! Zero-PROJ `EPSG:3857 ↔ WGS84 ↔ ECEF ↔ local ENU`
//! (`docs/backend-provider-contract.md` §2.2).
//!
//! Closed-form throughout; never a metres-per-degree tangent approximation.
//! The forward ENU projection is `knz-core`'s own, so a point the gateway
//! aligns lands exactly where the client's package frame puts it.

use knz_core::geo::{wgs84_to_ecef, Anchor, EnuProjector, Frame};

const A: f64 = 6_378_137.0;
const E2: f64 = 0.006_694_379_990_141_316;

/// Exact spherical-Mercator inverse: `EPSG:3857 (x, y)` metres → `(lon, lat)` degrees.
pub fn epsg3857_to_wgs84(x: f64, y: f64) -> (f64, f64) {
    ((x / A).to_degrees(), (2.0 * (y / A).exp().atan() - std::f64::consts::FRAC_PI_2).to_degrees())
}

pub fn wgs84_to_epsg3857(lon: f64, lat: f64) -> (f64, f64) {
    (A * lon.to_radians(), A * (std::f64::consts::FRAC_PI_4 + lat.to_radians() / 2.0).tan().ln())
}

/// Bowring's closed-form ECEF → geodetic `(lon°, lat°, h m)`.
fn ecef_to_geodetic([x, y, z]: [f64; 3]) -> (f64, f64, f64) {
    let b = A * (1.0 - E2).sqrt();
    let ep2 = E2 / (1.0 - E2);
    let p = x.hypot(y);
    let (sin_t, cos_t) = (z * A).atan2(p * b).sin_cos();
    let phi = (z + ep2 * b * sin_t.powi(3)).atan2(p - E2 * A * cos_t.powi(3));
    let (sin_phi, cos_phi) = phi.sin_cos();
    let n = A / (1.0 - E2 * sin_phi * sin_phi).sqrt();
    let h = if cos_phi.abs() > 1e-3 { p / cos_phi - n } else { z / sin_phi - n * (1.0 - E2) };
    (y.atan2(x).to_degrees(), phi.to_degrees(), h)
}

/// The horizontal local frame of one station package: `(east, north)` metres
/// about `manifest.anchor`, at the anchor's elevation.
#[derive(Debug, Clone, Copy)]
pub struct EnuFrame {
    anchor: Anchor,
    projector: EnuProjector,
    origin: [f64; 3],
    sin_lam: f64,
    cos_lam: f64,
    sin_phi: f64,
    cos_phi: f64,
}

impl EnuFrame {
    pub fn new(anchor: Anchor) -> Self {
        let (sin_lam, cos_lam) = anchor.lon.to_radians().sin_cos();
        let (sin_phi, cos_phi) = anchor.lat.to_radians().sin_cos();
        Self {
            anchor,
            projector: EnuProjector::new(anchor, Frame::StationLocalTp),
            origin: wgs84_to_ecef(anchor.lon, anchor.lat, anchor.elev_m),
            sin_lam,
            cos_lam,
            sin_phi,
            cos_phi,
        }
    }

    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// 2D endpoints carry no height; the contract projects them at the anchor's elevation.
    pub fn to_enu(&self, lon: f64, lat: f64) -> [f64; 2] {
        let [east, north, _] = self.projector.to_enu(lon, lat, self.anchor.elev_m);
        [east, north]
    }

    pub fn mercator_to_enu(&self, x: f64, y: f64) -> [f64; 2] {
        let (lon, lat) = epsg3857_to_wgs84(x, y);
        self.to_enu(lon, lat)
    }

    /// Inverse of [`to_enu`](Self::to_enu).
    ///
    /// A point at the anchor's elevation sits below the tangent plane by the
    /// Earth-curvature drop, so `up` is solved for rather than assumed zero.
    /// Each step shrinks the height error by about nine orders of magnitude.
    pub fn from_enu(&self, [east, north]: [f64; 2]) -> (f64, f64) {
        let mut up = 0.0;
        let mut lon_lat = (self.anchor.lon, self.anchor.lat);
        for _ in 0..4 {
            let ecef = [
                self.origin[0] - self.sin_lam * east - self.sin_phi * self.cos_lam * north + self.cos_phi * self.cos_lam * up,
                self.origin[1] + self.cos_lam * east - self.sin_phi * self.sin_lam * north + self.cos_phi * self.sin_lam * up,
                self.origin[2] + self.cos_phi * north + self.sin_phi * up,
            ];
            let (lon, lat, h) = ecef_to_geodetic(ecef);
            lon_lat = (lon, lat);
            let height_error = h - self.anchor.elev_m;
            if height_error.abs() < 1e-9 {
                break;
            }
            up -= height_error;
        }
        lon_lat
    }

    pub fn enu_to_mercator(&self, enu: [f64; 2]) -> (f64, f64) {
        let (lon, lat) = self.from_enu(enu);
        wgs84_to_epsg3857(lon, lat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANCHOR: Anchor = Anchor { lon: 10.0, lat: 45.0, elev_m: 3.0 };

    #[test]
    fn mercator_round_trips() {
        for (lon, lat) in [(10.0, 45.0), (-73.5, 40.2), (139.25, 35.5), (0.0, 0.0), (179.9, -60.0)] {
            let (x, y) = wgs84_to_epsg3857(lon, lat);
            let (lon2, lat2) = epsg3857_to_wgs84(x, y);
            assert!((lon - lon2).abs() < 1e-12 && (lat - lat2).abs() < 1e-12, "{lon} {lat} -> {lon2} {lat2}");
        }
        // The contract's worked constants: x = a·λ.
        let (x, _) = wgs84_to_epsg3857(180.0, 0.0);
        assert!((x - std::f64::consts::PI * A).abs() < 1e-6);
    }

    /// Contract §2.2: horizontal coordinates match the package frame to
    /// sub-millimetre precision, out to the 2 km where a tangent
    /// approximation has already drifted by decimetres.
    #[test]
    fn enu_round_trips_to_a_micrometre_at_2_km() {
        let frame = EnuFrame::new(ANCHOR);
        for (east, north) in [(0.0, 0.0), (12.5, -7.25), (-850.0, 430.0), (2_000.0, 2_000.0), (-2_000.0, 1_500.0)] {
            let (lon, lat) = frame.from_enu([east, north]);
            let [e, n] = frame.to_enu(lon, lat);
            assert!((e - east).abs() < 1e-6 && (n - north).abs() < 1e-6, "({east}, {north}) -> ({e}, {n})");
            let (x, y) = frame.enu_to_mercator([east, north]);
            let [e, n] = frame.mercator_to_enu(x, y);
            assert!((e - east).abs() < 1e-6 && (n - north).abs() < 1e-6, "mercator ({east}, {north}) -> ({e}, {n})");
        }
    }

    #[test]
    fn forward_projection_is_the_core_projection() {
        let frame = EnuFrame::new(ANCHOR);
        let core = EnuProjector::new(ANCHOR, Frame::StationLocalTp);
        let (lon, lat) = (ANCHOR.lon + 0.004, ANCHOR.lat - 0.003);
        let [e, n, _] = core.to_enu(lon, lat, ANCHOR.elev_m);
        assert_eq!(frame.to_enu(lon, lat), [e, n]);
    }

    /// Web Mercator stretches distances by `1 / cos(lat)`. Reading its
    /// metres as ground metres is a 41 % error at this latitude; the exact
    /// pipeline is what removes it.
    #[test]
    fn mercator_metres_are_not_ground_metres() {
        let frame = EnuFrame::new(ANCHOR);
        let (x0, y0) = wgs84_to_epsg3857(ANCHOR.lon, ANCHOR.lat);
        let [east, north] = frame.mercator_to_enu(x0 + 100.0, y0);
        assert!((east - 100.0 * ANCHOR.lat.to_radians().cos()).abs() < 0.2, "east {east}");
        assert!(north.abs() < 0.01);
    }
}
