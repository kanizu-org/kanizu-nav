use crate::geo::{Anchor, EnuProjector, Frame};

use super::{PointE7, WorldView};

const MEAN_RADIUS_M: f64 = 6_371_008.8;

/// A station-local tangent plane, also used for unmounted grid cells.
#[derive(Clone, Copy, Debug)]
pub struct WorldFrame(EnuProjector);

#[derive(Clone, Copy, Debug)]
pub struct TilePlacement {
    pub offset: [f32; 3],
    /// Counterclockwise, from render east towards render north.
    pub yaw_rad: f32,
}

impl WorldFrame {
    /// For a mounted package pass its manifest anchor unchanged. Switch frames
    /// only after unmounting; the package itself always draws at identity.
    pub fn new(anchor: Anchor) -> Self {
        Self(EnuProjector::new(anchor, Frame::StationLocalTp))
    }

    /// Unmounted origin. Longitude spacing depends on the *row centre*, never
    /// on the moving camera latitude, so the grid is stable within a cell.
    pub fn grid(lon: f64, lat: f64) -> Self {
        let step = (1000. / MEAN_RADIUS_M).to_degrees();
        let lat = ((lat / step).round() * step).clamp(-90., 90.);
        let columns = (360. * lat.to_radians().cos() / step).round().max(1.);
        let lon = (lon * columns / 360.).round() * 360. / columns;
        Self::new(Anchor { lon, lat, elev_m: 0. })
    }

    pub fn anchor(self) -> Anchor {
        self.0.anchor()
    }

    pub fn project_f64(&self, point: Anchor) -> [f64; 3] {
        self.0.to_enu(point.lon, point.lat, point.elev_m)
    }

    /// GPU offsets; elevation is absolute in the package's vertical datum.
    pub fn project(&self, point: PointE7, elev_m: f64) -> [f32; 3] {
        let [lon, lat] = point.lon_lat();
        self.0.to_enu(lon, lat, elev_m).map(|v| v as f32)
    }

    // The tile's unit east vector dotted with the render east and north axes.
    fn yaw(&self, tile: Anchor) -> f64 {
        let (s, c) = (tile.lon - self.anchor().lon).to_radians().sin_cos();
        (self.anchor().lat.to_radians().sin() * s).atan2(c)
    }

    pub fn tile(&self, anchor: Anchor) -> TilePlacement {
        TilePlacement { offset: self.project_f64(anchor).map(|v| v as f32), yaw_rad: self.yaw(anchor) as f32 }
    }

    /// Invert the station-local projection near this frame (city scale).
    /// Datum-relative up is *not* ECEF up: the difference is ~125 m at
    /// 40 km. Solve against the actual WGS84 projector at the known height.
    pub fn unproject(&self, [e, n, up]: [f64; 3]) -> Anchor {
        let mut p = self.anchor();
        p.elev_m += up;
        for _ in 0..10 {
            let [x, y, _] = self.project_f64(p);
            if (e - x).abs().max((n - y).abs()) < 1e-8 {
                break;
            }
            p.lon += ((e - x) / (MEAN_RADIUS_M * p.lat.to_radians().cos())).to_degrees();
            p.lat += ((n - y) / MEAN_RADIUS_M).to_degrees();
        }
        p
    }

    pub fn shift_to(self, to: Self) -> OriginShift {
        OriginShift { from: self, to, yaw: to.yaw(self.anchor()) }
    }
}

/// A single unmounted frame transition. Keep f64 positions until GPU upload.
#[derive(Clone, Copy, Debug)]
pub struct OriginShift {
    pub(super) from: WorldFrame,
    pub(super) to: WorldFrame,
    yaw: f64,
}

impl OriginShift {
    pub fn rebase_point(&self, point: [f64; 3]) -> [f64; 3] {
        self.to.project_f64(self.from.unproject(point))
    }

    pub(super) fn rebase_view(&self, view: &mut WorldView) {
        view.focus_enu = self.rebase_point(view.focus_enu);
        view.bearing_rad += self.yaw;
    }

    /// Supply current, goal, all tween endpoints and spring in one update.
    /// Spring velocity is a vector: rotate without translating it.
    pub fn rebase_camera<'a>(&self, views: impl IntoIterator<Item = &'a mut WorldView>, velocity: &mut [f64; 2]) {
        for view in views {
            self.rebase_view(view);
        }
        let (s, c) = self.yaw.sin_cos();
        let [e, n] = *velocity;
        *velocity = [e * c - n * s, e * s + n * c];
    }
}
