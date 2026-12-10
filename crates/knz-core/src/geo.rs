//! Zero-PROJ WGS84 → ECEF → local ENU, anchored at `manifest.anchor`.
//!
//! Closed-form (never a metres-per-degree tangent approximation), matching
//! the web prototype's `lib/geo.ts` bit for bit in `f64`.

use crate::error::PackageError;

const WGS84_A: f64 = 6_378_137.0;
const WGS84_F: f64 = 1.0 / 298.257_223_563;
const WGS84_E2: f64 = WGS84_F * (2.0 - WGS84_F);

/// Vertical convention of the package's local metric frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Frame {
    /// Horizontal axes from the ellipsoidal ENU transform; `up = z_m -
    /// anchor.elev_m`, so floor slabs stay flat against the vertical datum.
    StationLocalTp,
    /// All three axes from the rigid ellipsoidal ENU transform.
    EcefEnu,
}

impl Frame {
    /// `manifest.frame` is absent in most v1.0 packages; the spec default is
    /// `station-local-tp`. `station` and `wgs84-enu` are accepted as aliases
    /// of that default (WGS84 horizontal ENU, datum-relative vertical).
    pub fn parse(declared: Option<&str>) -> Result<Self, PackageError> {
        match declared {
            None | Some("station-local-tp" | "station" | "station-local" | "wgs84-enu") => Ok(Self::StationLocalTp),
            Some("ecef-enu") => Ok(Self::EcefEnu),
            Some(other) => Err(PackageError::UnsupportedFrame(other.to_owned())),
        }
    }
}

/// `manifest.anchor`: origin of the local ENU frame.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Anchor {
    pub lon: f64,
    pub lat: f64,
    pub elev_m: f64,
}

pub fn wgs84_to_ecef(lon_deg: f64, lat_deg: f64, h: f64) -> [f64; 3] {
    let (sin_lam, cos_lam) = lon_deg.to_radians().sin_cos();
    let (sin_phi, cos_phi) = lat_deg.to_radians().sin_cos();
    let n = WGS84_A / (1.0 - WGS84_E2 * sin_phi * sin_phi).sqrt();
    [(n + h) * cos_phi * cos_lam, (n + h) * cos_phi * sin_lam, (n * (1.0 - WGS84_E2) + h) * sin_phi]
}

/// Projects `(lon, lat, z_m)` into the package's `(east, north, up)` metres.
#[derive(Debug, Clone, Copy)]
pub struct EnuProjector {
    frame: Frame,
    anchor: Anchor,
    origin: [f64; 3],
    sin_lam: f64,
    cos_lam: f64,
    sin_phi: f64,
    cos_phi: f64,
}

impl EnuProjector {
    pub fn new(anchor: Anchor, frame: Frame) -> Self {
        let (sin_lam, cos_lam) = anchor.lon.to_radians().sin_cos();
        let (sin_phi, cos_phi) = anchor.lat.to_radians().sin_cos();
        Self { frame, anchor, origin: wgs84_to_ecef(anchor.lon, anchor.lat, anchor.elev_m), sin_lam, cos_lam, sin_phi, cos_phi }
    }

    pub fn frame(&self) -> Frame {
        self.frame
    }

    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    pub fn to_enu(&self, lon: f64, lat: f64, z_m: f64) -> [f64; 3] {
        let [x, y, z] = wgs84_to_ecef(lon, lat, z_m);
        let (dx, dy, dz) = (x - self.origin[0], y - self.origin[1], z - self.origin[2]);
        let east = -self.sin_lam * dx + self.cos_lam * dy;
        let north = -self.sin_phi * self.cos_lam * dx - self.sin_phi * self.sin_lam * dy + self.cos_phi * dz;
        let up = match self.frame {
            Frame::EcefEnu => self.cos_phi * self.cos_lam * dx + self.cos_phi * self.sin_lam * dy + self.sin_phi * dz,
            Frame::StationLocalTp => z_m - self.anchor.elev_m,
        };
        [east, north, up]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANCHOR: Anchor = Anchor { lon: 10.0, lat: 45.0, elev_m: 3.0 };

    #[test]
    fn anchor_maps_to_origin() {
        for frame in [Frame::StationLocalTp, Frame::EcefEnu] {
            let [e, n, u] = EnuProjector::new(ANCHOR, frame).to_enu(ANCHOR.lon, ANCHOR.lat, ANCHOR.elev_m);
            assert!(e.abs() < 1e-6 && n.abs() < 1e-6 && u.abs() < 1e-6, "{frame:?}: {e} {n} {u}");
        }
    }

    #[test]
    fn axes_point_east_north_up() {
        let p = EnuProjector::new(ANCHOR, Frame::EcefEnu);
        let [e, n, _] = p.to_enu(ANCHOR.lon + 0.001, ANCHOR.lat, ANCHOR.elev_m);
        assert!(e > 70.0 && e < 90.0 && n.abs() < 0.1, "east {e} north {n}");
        let [e, n, _] = p.to_enu(ANCHOR.lon, ANCHOR.lat + 0.001, ANCHOR.elev_m);
        assert!(n > 105.0 && n < 115.0 && e.abs() < 0.1, "east {e} north {n}");
        let [_, _, u] = p.to_enu(ANCHOR.lon, ANCHOR.lat, ANCHOR.elev_m + 12.5);
        assert!((u - 12.5).abs() < 1e-6);
    }

    /// The two frames agree horizontally and diverge vertically by the
    /// Earth-curvature drop the spec calls out (~0.3 m at 2 km).
    #[test]
    fn frames_differ_only_by_curvature_drop() {
        let tp = EnuProjector::new(ANCHOR, Frame::StationLocalTp);
        let ecef = EnuProjector::new(ANCHOR, Frame::EcefEnu);
        let lat = ANCHOR.lat + 2_000.0 / 111_132.0;
        let a = tp.to_enu(ANCHOR.lon, lat, ANCHOR.elev_m);
        let b = ecef.to_enu(ANCHOR.lon, lat, ANCHOR.elev_m);
        assert_eq!((a[0], a[1]), (b[0], b[1]));
        assert_eq!(a[2], 0.0);
        let drop = a[2] - b[2];
        assert!((0.25..0.40).contains(&drop), "curvature drop {drop}");
    }

    #[test]
    fn frame_aliases() {
        assert_eq!(Frame::parse(None).unwrap(), Frame::StationLocalTp);
        assert_eq!(Frame::parse(Some("station")).unwrap(), Frame::StationLocalTp);
        assert_eq!(Frame::parse(Some("wgs84-enu")).unwrap(), Frame::StationLocalTp);
        assert_eq!(Frame::parse(Some("ecef-enu")).unwrap(), Frame::EcefEnu);
        assert!(matches!(Frame::parse(Some("utm-54n")), Err(PackageError::UnsupportedFrame(_))));
    }
}
