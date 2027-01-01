//! World navigation. The host supplies catalog/cache facts and does I/O; it
//! must echo the current request epoch, including at the final mount gate.
use std::sync::Arc;

use knz_core::geo::Anchor;
use knz_core::world::{needs_flight, Flight, PointE7, WorldBase, WorldFrame, WorldHit, WorldIndex, WorldSearch, WorldView};

use crate::camera::Camera;
use crate::labels::{project_labels, LabelAnchor, LabelKind, LabelOptions, LabelSource};
use crate::math::{vec3, Vec3};

mod geometry;
use geometry::{Geometry, Tiles};
pub use geometry::{WorldDraw, WorldMesh, WorldPass};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    World,
    Corridor,
    Station,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Fetching,
    Opening,
}

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub station: usize,
    pub epoch: u64,
    pub phase: Phase,
}

#[derive(Clone, Copy, Default)]
struct PackageInfo {
    size: Option<u64>,
    cached: bool,
}

struct Move {
    path: Flight,
    elapsed: f64,
    interaction: u64,
    reduced: bool,
}

pub struct World {
    pub index: Arc<WorldIndex>,
    search: WorldSearch,
    pub origin: WorldFrame,
    pub level: Level,
    pub unmetered: bool,
    packages: Vec<PackageInfo>,
    pub mounted: Option<usize>,
    pub active: Option<usize>,
    companion: Option<usize>,
    pub target: Option<usize>,
    view: Option<usize>,
    dwell: f32,
    pub request: Option<Request>,
    pub failed: Option<usize>,
    epoch: u64,
    flight: Option<Move>,
    opacity: f32,
    plan_alpha: f32,
    base: Option<WorldBase>,
    visible: Vec<bool>,
    geometry: Option<Geometry>,
    tiles: Tiles,
    trains: Vec<crate::rail::TrainDot>,
    pub following_train: bool,
}

fn anchor(p: PointE7) -> Anchor {
    let [lon, lat] = p.lon_lat();
    Anchor { lon, lat, elev_m: 0. }
}

impl World {
    pub fn new(index: Arc<WorldIndex>, camera: &mut Camera) -> Self {
        let mut bounds = [180_f64, 90., -180., -90.];
        for station in &index.stations {
            let [x, y] = station.center_e7.lon_lat();
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x), bounds[3].max(y)];
        }
        let [x0, y0, x1, y1] = bounds;
        let (lon, lat) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let origin = WorldFrame::grid(lon, lat);
        camera.enable_world();
        let [x, n, _] = origin.project_f64(Anchor { lon, lat, elev_m: 0. });
        camera.fly_to(Some(x as f32), Some(n as f32), None, Some(8200.), None, None);
        camera.snap();
        let world = Self {
            search: WorldSearch::new(&index),
            visible: vec![true; index.lines.len()],
            packages: vec![PackageInfo::default(); index.stations.len()],
            index,
            origin,
            level: Level::World,
            unmetered: false,
            mounted: None,
            active: None,
            companion: None,
            target: None,
            view: None,
            dwell: 0.,
            request: None,
            failed: None,
            epoch: 0,
            flight: None,
            opacity: 1.,
            plan_alpha: 1.,
            base: None,
            geometry: None,
            tiles: Tiles::default(),
            trains: Vec::new(),
            following_train: false,
        };
        world.fit_initial_view(camera);
        world
    }

    /// The map may be constructed before the host knows the canvas size.
    pub fn fit_initial_view(&self, camera: &mut Camera) {
        camera.centre_on_free_area();
        let [x0, y0, x1, y1] = camera.snapshot(1.).free_area();
        let [_, height] = camera.viewport();
        let rig = camera.rig();
        let extent = self
            .index
            .stations
            .iter()
            .map(|s| {
                let [x, n, _] = self.origin.project(s.center_e7, 0.);
                height * ((x - rig.x).abs() / (x1 - x0)).max((n - rig.n).abs() / (y1 - y0))
            })
            .fold(0., f32::max);
        camera.fly_to(None, None, None, Some((extent * 2.5).max(8200.)), None, None);
        camera.snap();
    }

    pub fn center(&self, camera: &Camera) -> Anchor {
        self.origin.unproject(camera.rig().world_view().focus_enu)
    }

    pub fn search(&self, camera: &Camera, query: &str) -> Vec<WorldHit> {
        let p = self.center(camera);
        self.search.query(query, PointE7((p.lon * 1e7).round() as i32, (p.lat * 1e7).round() as i32))
    }

    pub fn set_visible_lines(&mut self, ids: &[String]) {
        self.visible = self.index.lines.iter().map(|l| ids.contains(&l.line_id)).collect();
        self.geometry = None;
    }

    pub fn visible_lines(&self) -> impl Iterator<Item = &knz_core::world::WorldLine> {
        self.index.lines.iter().zip(&self.visible).filter_map(|(line, &visible)| visible.then_some(line))
    }

    /// Compare to the last drawn positions, not to the preceding sample.
    pub fn set_train_dots(&mut self, trains: Vec<crate::rail::TrainDot>, metres_per_pixel: f32) -> bool {
        if self.level == Level::World {
            if self.trains.len() == trains.len()
                && self.trains.iter().zip(&trains).all(|(a, b)| {
                    let [x, y, _] = self.origin.project(a.point, 0.);
                    let [u, v, _] = self.origin.project(b.point, 0.);
                    a.line == b.line && a.highlight == b.highlight && (x - u).hypot(y - v) < 0.5 * metres_per_pixel
                })
            {
                return false;
            }
            self.geometry = None;
        } else if self.trains == trains {
            return false;
        }
        self.trains = trains;
        self.mounted.is_none()
    }

    pub fn follow_train(&mut self, camera: &Camera, reduced: bool) {
        self.target = None;
        self.following_train = true;
        let focus_enu = self.trains.iter().find(|t| t.highlight).map_or(camera.rig().world_view().focus_enu, |t| self.origin.project_f64(anchor(t.point)));
        let end = WorldView { focus_enu, span_m: 1200., tilt_rad: 0.55, ..camera.rig().world_view() };
        self.launch(camera, end, true, reduced);
    }

    pub fn set_base(&mut self, base: WorldBase) {
        self.base = Some(base);
        self.geometry = None;
    }

    pub fn station(&self, id: &str) -> Option<usize> {
        self.index.stations.iter().position(|s| s.station_id == id)
    }

    pub fn labels(&self, camera: &Camera) -> Vec<LabelAnchor> {
        if self.mounted.is_some() {
            return Vec::new();
        }
        let labels: Vec<_> = self
            .index
            .stations
            .iter()
            .enumerate()
            .map(|(i, s)| LabelSource {
                kind: LabelKind::Building(i as u32),
                position: Vec3::from_enu(self.origin.project(s.center_e7, 0.)),
                floor: 0,
                tier: 0,
                priority: s.line_ids.len() as f32 * 2. + f32::from(s.indoor),
            })
            .collect();
        project_labels(&labels, &camera.snapshot(1.), |_| Some(0.), &[], &LabelOptions { box_pt: [88., 24.], tier2_max_mpp: 0., ..Default::default() })
    }

    pub fn pick(&self, camera: &Camera, x: f32, y: f32) -> Option<usize> {
        let view = camera.snapshot(1.);
        let ray = view.screen_ray(x, y);
        if ray.dir.y >= 0. {
            return None;
        }
        let p = ray.at((-self.origin.anchor().elev_m as f32 - ray.origin.y) / ray.dir.y);
        self.nearest(p.x, -p.z, view.metres_per_point() * 18., false)
    }

    // Point-in-polygon plus minimum distance to all closed edges, not to
    // the station centre: long platforms may be hundreds of metres across.
    fn nearest(&self, x: f32, n: f32, radius: f32, indoor: bool) -> Option<usize> {
        let mut best = radius;
        let mut found = None;
        for (i, s) in self.index.stations.iter().enumerate() {
            if indoor && !s.indoor {
                continue;
            }
            let [e, y, _] = self.origin.project(s.center_e7, 0.);
            let mut d = if s.footprint_e7.is_empty() { (e - x).hypot(y - n) } else { f32::INFINITY };
            for ring in &s.footprint_e7 {
                let mut inside = false;
                let [mut a, mut b, _] = self.origin.project(ring[ring.len() - 1], 0.);
                for &p in ring {
                    let [c, h, _] = self.origin.project(p, 0.);
                    let (dx, dy) = (c - a, h - b);
                    if (b > n) != (h > n) && x < a + dx * (n - b) / dy {
                        inside = !inside;
                    }
                    let t = (((x - a) * dx + (n - b) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0., 1.);
                    d = d.min((x - a - t * dx).hypot(n - b - t * dy));
                    (a, b) = (c, h);
                }
                if inside {
                    d = 0.;
                }
            }
            if d <= best {
                best = d;
                found = Some(i);
            }
        }
        found
    }

    pub fn package(&mut self, i: usize, size: u64, cached: bool) {
        self.packages[i] = PackageInfo { size: Some(size), cached };
        self.reconcile();
    }

    /// The host owns Sessions. This is the complete set of leases it may
    /// retain; a journey can reserve one additional routing-only session.
    pub fn sessions(&self) -> Vec<usize> {
        if let Some(active) = self.active {
            return std::iter::once(active).chain(self.companion).collect();
        }
        self.mounted.or_else(|| self.request.filter(|r| r.phase == Phase::Opening).map(|r| r.station)).into_iter().collect()
    }

    pub fn journey(&mut self, active: Option<usize>, companion: Option<usize>) {
        self.active = active;
        self.companion = companion.filter(|&i| active.is_some_and(|a| a != i));
        self.reconcile();
    }

    pub fn confirmation(&self) -> Option<usize> {
        self.target.or(self.view).filter(|&i| self.active.is_some_and(|a| a != i) && self.index.stations[i].indoor)
    }

    pub fn wanted(&self) -> Option<usize> {
        self.active.or(self.target).or(self.view.filter(|_| self.dwell >= 0.3)).filter(|&i| self.index.stations[i].indoor)
    }

    pub fn download_size(&self) -> Option<u64> {
        self.wanted().filter(|&i| self.mounted != Some(i) && self.request.is_none() && self.failed != Some(i)).and_then(|i| self.packages[i].size)
    }

    fn issue(&mut self, station: usize, phase: Phase) {
        self.epoch += 1;
        self.request = Some(Request { station, phase, epoch: self.epoch });
    }

    fn reconcile(&mut self) {
        let wanted = self.wanted().filter(|&i| self.mounted != Some(i) && self.failed != Some(i));
        let next = wanted.and_then(|i| {
            let p = self.packages[i];
            if p.cached {
                Some((i, Phase::Opening))
            } else if self.active == Some(i) || self.target == Some(i) || (self.unmetered && p.size.is_some_and(|n| n < 10_000_000)) {
                Some((i, Phase::Fetching))
            } else {
                None
            }
        });
        if self.request.map(|r| (r.station, r.phase)) != next {
            self.request = None;
            if let Some((i, phase)) = next {
                self.issue(i, phase);
            }
        }
    }

    pub fn fetched(&mut self, epoch: u64) -> bool {
        let Some(r) = self.request.filter(|r| r.epoch == epoch && r.phase == Phase::Fetching) else { return false };
        self.packages[r.station].cached = true;
        self.issue(r.station, Phase::Opening);
        true
    }

    pub fn fail(&mut self, epoch: u64) -> bool {
        let Some(r) = self.request.filter(|r| r.epoch == epoch) else { return false };
        self.mount_failed(r.station);
        true
    }

    pub fn mount_failed(&mut self, station: usize) {
        self.failed = Some(station);
        self.packages[station].cached = false;
        self.request = None;
    }

    pub fn retry(&mut self) -> bool {
        let Some(i) = self.failed.filter(|&i| self.wanted() == Some(i)) else { return false };
        self.target = Some(i);
        self.failed = None;
        self.reconcile();
        true
    }

    pub fn can_mount(&self, station: usize, epoch: u64) -> bool {
        self.request.is_some_and(|r| r.epoch == epoch && r.station == station && r.phase == Phase::Opening)
            && self.mounted.is_none()
            && self.view == Some(station)
            && self.descending()
    }

    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }
    fn descending(&self) -> bool {
        self.flight.as_ref().is_none_or(|f| f.elapsed >= 0.5 * f.path.duration_s())
    }

    pub fn should_unmount(&self) -> bool {
        self.mounted.is_some_and(|i| {
            self.level != Level::Station
                || self.active.is_some_and(|j| j != i)
                || (self.descending() && (self.target.is_some_and(|j| j != i) || self.view != Some(i)))
        })
    }

    /// Fit the whole line north-up, keeping it clear of the sheet. A line is
    /// not a station target, even if it passes through the centre of the view.
    pub fn fit_line(&mut self, camera: &mut Camera, line: usize, reduced: bool) {
        let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for &point in self.index.lines[line].path_e7.iter().flatten() {
            let [x, n, _] = self.origin.project(point, 0.);
            bounds = [bounds[0].min(x), bounds[1].min(n), bounds[2].max(x), bounds[3].max(n)];
        }
        let [west, south, east, north] = bounds;
        let [x0, y0, x1, y1] = camera.snapshot(1.).free_area();
        let span = camera.viewport()[1] * 1.2 * ((east - west) / (x1 - x0)).max((north - south) / (y1 - y0));
        let end = WorldView {
            focus_enu: [f64::from(west + east) * 0.5, f64::from(south + north) * 0.5, 0.],
            span_m: span.clamp(1000., 120_000.).into(),
            bearing_rad: 0.,
            tilt_rad: 0.,
        };
        self.following_train = false;
        self.set_visible_lines(&[self.index.lines[line].line_id.clone()]);
        self.target = None;
        self.dwell = 0.;
        self.failed = None;
        self.launch(camera, end, true, reduced);
        self.reconcile();
    }

    pub fn fly_to(&mut self, camera: &mut Camera, i: usize, span: f32, reduced: bool) {
        self.fly_to_pose(camera, i, span, [None, None], reduced);
    }

    pub fn fly_to_pose(&mut self, camera: &mut Camera, i: usize, span: f32, [bearing, tilt]: [Option<f32>; 2], reduced: bool) {
        self.following_train = false;
        let start = camera.rig().world_view();
        let focus_enu = self.origin.project_f64(anchor(self.index.stations[i].center_e7));
        let end = WorldView {
            focus_enu,
            span_m: span.into(),
            bearing_rad: bearing.map_or(start.bearing_rad, f64::from),
            tilt_rad: tilt.map_or(start.tilt_rad, f64::from),
        };
        self.target = Some(i);
        self.failed = None;
        self.dwell = 0.;
        if !self.launch(camera, end, self.mounted != Some(i), reduced) {
            camera.fly_to(Some(focus_enu[0] as f32), Some(focus_enu[1] as f32), None, Some(span), bearing, tilt);
        }
        self.reconcile();
    }

    /// `map.fly_to` already has a validated, clamped local goal. Preserve
    /// the ordinary tween for a short move, including its custom duration.
    pub fn local_move(&mut self, camera: &Camera, reduced: bool) {
        self.target = None;
        self.launch(camera, camera.goal().world_view(), false, reduced);
        self.reconcile();
    }

    fn launch(&mut self, camera: &Camera, end: WorldView, changed: bool, reduced: bool) -> bool {
        let start = camera.rig().world_view();
        let distance = (end.focus_enu[0] - start.focus_enu[0]).hypot(end.focus_enu[1] - start.focus_enu[1]);
        if let Some(f) = self.flight.as_mut().filter(|f| f.reduced == reduced && f.interaction == camera.interaction) {
            f.path.retarget(f.elapsed, end);
            f.elapsed = 0.;
        } else if needs_flight(distance, start.span_m, end.span_m, changed) {
            self.flight = Some(Move { path: Flight::new(start, end, reduced), elapsed: 0., interaction: camera.interaction, reduced });
        } else {
            self.flight = None;
        }
        self.flying()
    }

    pub fn cancel(&mut self) {
        self.following_train = false;
        self.flight = None;
        self.target = None;
        self.opacity = 1.;
        self.reconcile();
    }

    fn rebase(&mut self, camera: &mut Camera, to: WorldFrame) {
        debug_assert!(self.mounted.is_none());
        if self.origin.anchor() == to.anchor() {
            return;
        }
        let shift = self.origin.shift_to(to);
        camera.rebase(shift);
        if let Some(f) = &mut self.flight {
            f.path.rebase(shift);
        }
        self.origin = to;
        self.geometry = None;
    }

    pub fn mount(&mut self, camera: &mut Camera, i: usize, anchor: Anchor, requested: bool) {
        if !requested {
            self.cancel();
        }
        self.rebase(camera, WorldFrame::new(anchor));
        self.mounted = Some(i);
        self.geometry = None;
        self.view = Some(i);
        self.level = Level::Station;
        self.packages[i].cached = true;
        self.request = None;
        self.failed = None;
        self.plan_alpha = if requested { 0. } else { 1. };
    }

    pub fn unmount(&mut self, camera: &mut Camera) {
        self.mounted = None;
        self.plan_alpha = 1.;
        let p = self.center(camera);
        self.rebase(camera, WorldFrame::grid(p.lon, p.lat));
        self.reconcile();
    }

    pub fn tick(&mut self, camera: &mut Camera, dt: f32) -> bool {
        let dt = if dt.is_finite() { dt.max(0.) } else { 0. };
        if self.flight.as_ref().is_some_and(|f| f.interaction != camera.interaction) {
            self.cancel();
        }
        let mut moving = self.flying() || self.plan_alpha < 1.;
        self.plan_alpha = (self.plan_alpha + dt.min(0.033) / 0.2).min(1.);
        if let Some(f) = &mut self.flight {
            f.elapsed += f64::from(dt).min(0.033);
            let sample = f.path.sample(f.elapsed);
            camera.show_world_view(sample.view);
            self.opacity = sample.opacity as f32;
            if f.elapsed >= f.path.duration_s() {
                self.flight = None;
            }
        }
        if self.mounted.is_none() {
            let p = self.center(camera);
            self.rebase(camera, WorldFrame::grid(p.lon, p.lat));
        }
        if self.following_train && !self.flying() {
            if let Some(t) = self.trains.iter().find(|t| t.highlight) {
                let [x, n, _] = self.origin.project(t.point, 0.);
                camera.follow(Some(x), Some(n), None);
            }
        }
        let rig = camera.rig();
        let near = if rig.span < 600. || (self.level == Level::Station && rig.span <= 900.) { self.nearest(rig.x, rig.n, 200., true) } else { None };
        let level = if near.is_some() {
            Level::Station
        } else if rig.span < 5000. || (self.level != Level::World && rig.span <= 7000.) {
            Level::Corridor
        } else {
            Level::World
        };
        if self.level != level {
            self.level = level;
            self.geometry = None;
            if level == Level::World {
                self.tiles.clear();
            }
            moving = true;
        }
        if self.view != near {
            self.dwell = 0.;
            self.view = near;
        }
        if near.is_some() && self.flight.is_none() {
            self.dwell += dt;
        }
        if !self.flying() && self.target == self.mounted {
            self.target = None;
        }
        self.reconcile();
        moving || (near.is_some() && self.mounted.is_none() && self.dwell < 0.3)
    }
}
