//! Route ribbon geometry.
//!
//! Turns a [`knz_core::routing::Route`] into triangles a backend draws twice
//! (ADR-03's 2-pass mezzanine x-ray): once faintly wherever the ribbon is
//! hidden behind a slab, once at full contrast where it is in view.
//!
//! - Walked stretches become a flat mitered ribbon with rounded corners that
//!   follows stair and escalator slopes.
//! - Near-vertical stretches (elevator rides) become a "flight": two crossed
//!   upright ribbons, visible from any bearing.
//! - The route is **sliced at the cutaway plane**: a hop that climbs above
//!   the highest visible floor is dropped whole, so inspecting a lower floor
//!   never leaves a flight floating in mid-air.
//!
//! Each vertex carries the real walked distance and its position across the
//! ribbon; backends animate direction chevrons and the "walked so far" tint
//! from those two numbers and the constants in [`RibbonMesh`].

use knz_core::package::LoadedPackage;
use knz_core::routing::Route;

use crate::camera::ViewMode;
use crate::math::{vec3, Aabb, Vec3};
use crate::mesh::LEVEL_EPS;

/// A route vertex in the package frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoutePoint {
    /// `(east, north, up)` in real metres.
    pub enu: [f32; 3],
    /// Walked distance from the origin, metres.
    pub dist_m: f32,
    /// Floor elevations (world `y`) of the two ends of the hop that arrives here.
    pub hop_floor_y: [f32; 2],
}

/// The polyline of a route, independent of any view state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoutePath {
    pub points: Vec<RoutePoint>,
    pub length_m: f32,
}

impl RoutePath {
    /// Expands a route's hops (including each edge's intermediate waypoints).
    pub fn from_route(route: &Route, pkg: &LoadedPackage) -> Self {
        let graph = pkg.graph();
        let levels = pkg.levels();
        let datum = pkg.manifest().anchor.elev_m;
        let floor_y = |node| (levels.get(graph.node_level(node)).z_m - datum) as f32;
        let mut points: Vec<RoutePoint> = Vec::new();
        let mut dist = 0.0f32;
        for hop in &route.hops {
            let hop_floor_y = [floor_y(hop.from), floor_y(hop.to)];
            let from = graph.node_xyz(hop.from);
            if points.is_empty() {
                points.push(RoutePoint { enu: from, dist_m: 0.0, hop_floor_y: [hop_floor_y[0]; 2] });
            }
            let via = graph.edge_via_xyz(hop.edge);
            let mut push = |enu: [f32; 3], points: &mut Vec<RoutePoint>| {
                let prev = points[points.len() - 1].enu;
                dist += ((enu[0] - prev[0]).powi(2) + (enu[1] - prev[1]).powi(2) + (enu[2] - prev[2]).powi(2)).sqrt();
                points.push(RoutePoint { enu, dist_m: dist, hop_floor_y });
            };
            if hop.reversed {
                via.iter().rev().for_each(|p| push(*p, &mut points));
            } else {
                via.iter().for_each(|p| push(*p, &mut points));
            }
            push(graph.node_xyz(hop.to), &mut points);
        }
        Self { points, length_m: dist }
    }

    /// World-space bounds (real metres), for framing the camera on the route.
    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        self.points.iter().for_each(|p| b.grow(Vec3::from_enu(p.enu)));
        b
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RibbonParams {
    pub mode: ViewMode,
    /// Floor explosion factor applied to elevations.
    pub explode: f32,
    /// World `y` (real metres) of the active floor.
    pub active_y: f32,
    /// World `y` (real metres) of the highest floor still shown: the cutaway plane.
    pub max_visible_y: f32,
    pub width_m: f32,
    /// Height of the ribbon above the walking surface.
    pub lift_m: f32,
}

impl RibbonParams {
    pub fn new(mode: ViewMode, explode: f32, active_y: f32, max_visible_y: f32) -> Self {
        Self { mode, explode, active_y, max_visible_y, width_m: 1.1, lift_m: 0.35 }
    }
}

/// 20 bytes: position `f32 × 3`, walked distance `f32`, across `f32` (`-1..1`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RibbonVertex {
    pub position: [f32; 3],
    pub along_m: f32,
    pub across: f32,
}

pub const RIBBON_VERTEX_STRIDE: usize = 20;
const _: () = assert!(std::mem::size_of::<RibbonVertex>() == RIBBON_VERTEX_STRIDE);

impl RibbonVertex {
    pub fn as_bytes(vertices: &[Self]) -> &[u8] {
        // SAFETY: `RibbonVertex` is `repr(C)` and made of five `f32`s: no
        // padding, every byte initialised; the length is exact.
        unsafe { std::slice::from_raw_parts(vertices.as_ptr().cast::<u8>(), std::mem::size_of_val(vertices)) }
    }
}

/// The ribbon for one frame's view state, in exploded world space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RibbonMesh {
    pub vertices: Vec<RibbonVertex>,
    pub indices: Vec<u32>,
    /// Number of disjoint visible stretches.
    pub runs: usize,
    /// Total route length (visible or not), for progress mapping.
    pub length_m: f32,
    pub width_m: f32,
    /// Distance between direction chevrons along the route.
    pub chevron_spacing_m: f32,
    /// Speed the chevrons travel towards the destination.
    pub chevron_speed_mps: f32,
}

impl RibbonMesh {
    pub fn index_bytes(&self) -> &[u8] {
        // SAFETY: `u32` has no padding; the length is exact.
        unsafe { std::slice::from_raw_parts(self.indices.as_ptr().cast::<u8>(), std::mem::size_of_val(self.indices.as_slice())) }
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        self.vertices.iter().for_each(|v| b.grow(v.position.into()));
        b
    }
}

/// A visible vertex: exploded world position and walked distance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunPoint {
    pub position: Vec3,
    pub along_m: f32,
}

/// The stretches of `path` that the current view shows.
pub fn visible_runs(path: &RoutePath, params: &RibbonParams) -> Vec<Vec<RunPoint>> {
    let lift = |p: &RoutePoint| RunPoint { position: vec3(p.enu[0], p.enu[2] * params.explode + params.lift_m, -p.enu[1]), along_m: p.dist_m };
    let cut = params.max_visible_y + LEVEL_EPS;
    let mut runs: Vec<Vec<RunPoint>> = Vec::new();
    let mut open = false;
    for pair in path.points.windows(2) {
        let (prev, p) = (&pair[0], &pair[1]);
        let [la, lb] = p.hop_floor_y;
        let on = match params.mode {
            ViewMode::Oblique3d => {
                if la > cut || lb > cut {
                    // The hop climbs past the cut: keep only its level run-up on the lower floor.
                    let lower = la.min(lb);
                    lower <= cut && (prev.enu[2] - lower).abs() <= 0.05 && (p.enu[2] - lower).abs() <= 0.05
                } else {
                    prev.enu[2] <= cut && p.enu[2] <= cut
                }
            }
            // A plan shows one floor: the stretches on it, and the foot of any connector leaving it.
            ViewMode::Plan2d => (la - params.active_y).abs() <= LEVEL_EPS || (lb - params.active_y).abs() <= LEVEL_EPS,
        };
        if on {
            if !open {
                runs.push(vec![lift(prev)]);
                open = true;
            }
            runs.last_mut().expect("open run").push(lift(p));
        } else {
            open = false;
        }
    }
    runs
}

const FILLET_M: f32 = 0.9;
const FILLET_STEPS: usize = 5;

/// Rounds every corner with a quadratic Bézier so miters never spike.
fn fillet(points: &[RunPoint]) -> Vec<RunPoint> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    for i in 1..points.len() - 1 {
        let (a, p, b) = (points[i - 1], points[i], points[i + 1]);
        let (la, lb) = ((p.position - a.position).length(), (b.position - p.position).length());
        if la < 1e-3 || lb < 1e-3 {
            continue;
        }
        let r = FILLET_M.min(la * 0.45).min(lb * 0.45);
        let (ta, tb) = (r / la, r / lb);
        let p0 = RunPoint { position: p.position.lerp(a.position, ta), along_m: p.along_m + (a.along_m - p.along_m) * ta };
        let p2 = RunPoint { position: p.position.lerp(b.position, tb), along_m: p.along_m + (b.along_m - p.along_m) * tb };
        for s in 0..=FILLET_STEPS {
            let t = s as f32 / FILLET_STEPS as f32;
            let u = 1.0 - t;
            out.push(RunPoint {
                position: p0.position * (u * u) + p.position * (2.0 * u * t) + p2.position * (t * t),
                along_m: p0.along_m + (p2.along_m - p0.along_m) * t,
            });
        }
    }
    out.push(points[points.len() - 1]);
    out.dedup_by(|b, a| (b.position - a.position).length() < 1e-3);
    out
}

/// Steeper than this (rise over run) is drawn as an upright flight.
const STEEP_SLOPE: f32 = 1.6;

fn is_steep(a: Vec3, b: Vec3) -> bool {
    let d = b - a;
    d.y.abs() > STEEP_SLOPE * (d.x * d.x + d.z * d.z).sqrt()
}

struct Builder {
    vertices: Vec<RibbonVertex>,
    indices: Vec<u32>,
    half: f32,
}

impl Builder {
    fn vertex(&mut self, p: Vec3, along: f32, across: f32) -> u32 {
        self.vertices.push(RibbonVertex { position: p.to_array(), along_m: along, across });
        (self.vertices.len() - 1) as u32
    }

    /// A flat ribbon along `points`, mitered at every joint.
    fn flat(&mut self, points: &[RunPoint]) {
        if points.len() < 2 {
            return;
        }
        // Horizontal left-hand normal of each segment.
        let normals: Vec<Vec3> = points
            .windows(2)
            .map(|w| {
                let d = w[1].position - w[0].position;
                vec3(d.z, 0.0, -d.x).normalize_or(vec3(1.0, 0.0, 0.0))
            })
            .collect();
        let mut prev: Option<(u32, u32)> = None;
        for (i, p) in points.iter().enumerate() {
            let before = normals[i.saturating_sub(1)];
            let after = normals[i.min(normals.len() - 1)];
            let miter = (before + after).normalize_or(after);
            // Limit the miter so a hairpin does not shoot a spike across the floor.
            let scale = 1.0 / miter.dot(after).max(0.4);
            let offset = miter * (self.half * scale);
            let left = self.vertex(p.position + offset, p.along_m, 1.0);
            let right = self.vertex(p.position - offset, p.along_m, -1.0);
            if let Some((pl, pr)) = prev {
                self.indices.extend([pl, pr, right, pl, right, left]);
            }
            prev = Some((left, right));
        }
    }

    /// Two crossed upright ribbons along one steep segment.
    fn flight(&mut self, a: RunPoint, b: RunPoint, heading: Vec3) {
        let axis = (b.position - a.position).normalize_or(Vec3::UP);
        let side = axis.cross(heading).normalize_or(vec3(1.0, 0.0, 0.0));
        let other = axis.cross(side).normalize_or(vec3(0.0, 0.0, 1.0));
        for s in [side, other] {
            let o = s * self.half;
            let i = [
                self.vertex(a.position + o, a.along_m, 1.0),
                self.vertex(a.position - o, a.along_m, -1.0),
                self.vertex(b.position - o, b.along_m, -1.0),
                self.vertex(b.position + o, b.along_m, 1.0),
            ];
            self.indices.extend([i[0], i[1], i[2], i[0], i[2], i[3]]);
        }
    }

    fn run(&mut self, points: &[RunPoint]) {
        let points = fillet(points);
        let mut start = 0usize;
        // The last horizontal heading, so a flight's ribbons line up with the walk into it.
        let mut heading = vec3(1.0, 0.0, 0.0);
        for i in 0..points.len().saturating_sub(1) {
            let (a, b) = (points[i], points[i + 1]);
            if is_steep(a.position, b.position) {
                self.flat(&points[start..=i]);
                self.flight(a, b, heading);
                start = i + 1;
            } else {
                let d = b.position - a.position;
                heading = vec3(d.x, 0.0, d.z).normalize_or(heading);
            }
        }
        self.flat(&points[start..]);
    }
}

/// Builds the ribbon for the current view state.
pub fn build_ribbon(path: &RoutePath, params: &RibbonParams) -> RibbonMesh {
    let runs = visible_runs(path, params);
    let mut builder = Builder { vertices: Vec::new(), indices: Vec::new(), half: params.width_m * 0.5 };
    for run in &runs {
        builder.run(run);
    }
    RibbonMesh {
        vertices: builder.vertices,
        indices: builder.indices,
        runs: runs.len(),
        length_m: path.length_m,
        width_m: params.width_m,
        chevron_spacing_m: 3.2,
        chevron_speed_mps: 2.6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1F concourse → stairs up to 2F → 2F concourse → elevator up to 3F.
    fn path() -> RoutePath {
        let pts: [([f32; 3], [f32; 2]); 8] = [
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([20.0, 0.0, 0.0], [0.0, 0.0]),
            ([20.0, 5.0, 0.0], [0.0, 0.0]),
            // stairs 1F → 2F with a mid landing
            ([20.0, 10.0, 2.5], [0.0, 5.0]),
            ([20.0, 15.0, 5.0], [0.0, 5.0]),
            ([40.0, 15.0, 5.0], [5.0, 5.0]),
            // elevator 2F → 3F
            ([40.0, 15.0, 10.0], [5.0, 10.0]),
            ([60.0, 15.0, 10.0], [10.0, 10.0]),
        ];
        let mut dist = 0.0;
        let mut points = Vec::new();
        for (i, (enu, hop)) in pts.iter().enumerate() {
            if i > 0 {
                let p = pts[i - 1].0;
                dist += ((enu[0] - p[0]).powi(2) + (enu[1] - p[1]).powi(2) + (enu[2] - p[2]).powi(2)).sqrt();
            }
            points.push(RoutePoint { enu: *enu, dist_m: dist, hop_floor_y: *hop });
        }
        RoutePath { points, length_m: dist }
    }

    fn params(mode: ViewMode, active: f32, max: f32) -> RibbonParams {
        RibbonParams::new(mode, 1.0, active, max)
    }

    #[test]
    fn full_route_is_one_run_when_the_top_floor_is_shown() {
        let path = path();
        let runs = visible_runs(&path, &params(ViewMode::Oblique3d, 10.0, 10.0));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len(), path.points.len());
        let mesh = build_ribbon(&path, &params(ViewMode::Oblique3d, 10.0, 10.0));
        assert!(mesh.triangle_count() > 20);
        assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.vertices.len()));
        assert!((mesh.length_m - path.length_m).abs() < 1e-4);
    }

    #[test]
    fn cutaway_slices_the_ribbon_at_the_highest_visible_floor() {
        let path = path();
        // Looking at 1F: nothing may rise above the 1F plane (plus the ribbon lift).
        let p1 = params(ViewMode::Oblique3d, 0.0, 0.0);
        let mesh = build_ribbon(&path, &p1);
        assert!(mesh.bounds().max.y <= p1.lift_m + 1e-3, "ribbon floats at y = {}", mesh.bounds().max.y);
        assert_eq!(mesh.runs, 1);
        // The level run-up to the foot of the stairs is kept.
        let last = visible_runs(&path, &p1)[0].last().copied().unwrap();
        assert!((last.position.z + 5.0).abs() < 1e-4 && (last.along_m - 25.0).abs() < 1e-4);

        // Looking at 2F: stairs are back, the elevator ride and 3F are not.
        let p2 = params(ViewMode::Oblique3d, 5.0, 5.0);
        let mesh = build_ribbon(&path, &p2);
        assert!(mesh.bounds().max.y <= 5.0 + p2.lift_m + 1e-3);
        assert_eq!(mesh.runs, 1);
        assert!(mesh.vertices.iter().all(|v| v.position[0] <= 40.0 + 1.0));
    }

    #[test]
    fn plan_shows_only_stretches_touching_the_active_floor() {
        let path = path();
        // 2F plan: the stairs arriving (they touch 2F), the 2F concourse, the foot of the elevator.
        let runs = visible_runs(&path, &params(ViewMode::Plan2d, 5.0, 5.0));
        assert_eq!(runs.len(), 1);
        let first = runs[0].first().unwrap();
        let last = runs[0].last().unwrap();
        assert!((first.along_m - 25.0).abs() < 1e-3, "{first:?}");
        assert!((last.position.x - 40.0).abs() < 1e-3);
        // 3F plan starts at the elevator.
        let runs = visible_runs(&path, &params(ViewMode::Plan2d, 10.0, 10.0));
        assert_eq!(runs.len(), 1);
        assert!((runs[0].last().unwrap().position.x - 60.0).abs() < 1e-3);
    }

    #[test]
    fn explosion_scales_elevation_but_not_walked_distance() {
        let path = path();
        let mut p = params(ViewMode::Oblique3d, 10.0, 10.0);
        p.explode = 2.0;
        let mesh = build_ribbon(&path, &p);
        assert!((mesh.bounds().max.y - (20.0 + p.lift_m)).abs() < 1e-3);
        let max_along = mesh.vertices.iter().map(|v| v.along_m).fold(0.0f32, f32::max);
        assert!((max_along - path.length_m).abs() < 1e-3);
    }

    #[test]
    fn flat_ribbon_faces_up_and_keeps_its_width() {
        let path = RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0; 2] },
                RoutePoint { enu: [10.0, 0.0, 0.0], dist_m: 10.0, hop_floor_y: [0.0; 2] },
            ],
            length_m: 10.0,
        };
        let p = params(ViewMode::Oblique3d, 0.0, 0.0);
        let mesh = build_ribbon(&path, &p);
        assert_eq!((mesh.vertices.len(), mesh.triangle_count()), (4, 2));
        for t in mesh.indices.chunks_exact(3) {
            let v = |i: u32| Vec3::from(mesh.vertices[i as usize].position);
            assert!((v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).y > 0.0);
        }
        let b = mesh.bounds();
        assert!((b.max.z - b.min.z - p.width_m).abs() < 1e-4);
        assert!(mesh.vertices.iter().any(|v| v.across == 1.0) && mesh.vertices.iter().any(|v| v.across == -1.0));
    }

    #[test]
    fn elevator_ride_becomes_an_upright_flight() {
        let path = RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0; 2] },
                RoutePoint { enu: [6.0, 0.0, 0.0], dist_m: 6.0, hop_floor_y: [0.0; 2] },
                RoutePoint { enu: [6.0, 0.0, 5.0], dist_m: 11.0, hop_floor_y: [0.0, 5.0] },
            ],
            length_m: 11.0,
        };
        let mesh = build_ribbon(&path, &params(ViewMode::Oblique3d, 5.0, 5.0));
        // Upright ribbons have horizontal extent in both x and z around the shaft.
        let shaft: Vec<Vec3> = mesh.vertices.iter().map(|v| Vec3::from(v.position)).filter(|p| p.y > 1.5).collect();
        let mut b = Aabb::EMPTY;
        shaft.iter().for_each(|p| b.grow(*p));
        assert!(b.extent().x > 0.9 && b.extent().z > 0.9 && b.max.y > 5.0, "{b:?}");
    }
}
