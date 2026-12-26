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
//! - Each end of the route that stands on a floor in view gets a **pin**: a
//!   low puck in the origin or destination colour. An end on a cut-away
//!   floor (or, in plan, on another storey) gets none, so a pin never marks
//!   a spot the view does not show.
//!
//! - In a **single-floor** 3D view only the stretches walked on the active
//!   storey, and on the wings shown level with it, are the ribbon proper; every
//!   other stretch follows it in the index buffer from
//!   [`RibbonMesh::on_floor_end`], for a backend to hint faintly.
//!
//! Each vertex carries the real walked distance and its position across the
//! ribbon; backends animate direction chevrons and the "walked so far" tint
//! from those two numbers and the constants in [`RibbonMesh`]. Pin vertices
//! ride in the same mesh and are told apart by `|across|` in
//! `2..=3`; upright flights (lift rides) carry `|across|` in `4..=6`, so a
//! backend can glow them through the shaft that hides them.

use std::ops::Range;

use knz_core::package::levels::LevelIdx;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::ConnectorKind;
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

/// Where a route changes level, seen from one of its legs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LegTransition {
    /// `(east, north, up)` of the landing on this leg's level: where the
    /// route leaves it for the next leg, or arrives on it from the previous one.
    pub enu: [f32; 3],
    /// The level of the leg on the other side of the change.
    pub other_level: LevelIdx,
    /// How the change is made: the connector leaving this leg, or the one
    /// arriving on it. `None` for a plain edge between levels.
    pub connector: Option<ConnectorKind>,
}

/// The stretch of a route walked on one level, between two level changes.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteLeg {
    pub level: LevelIdx,
    /// The leg's points in [`RoutePath::points`], landings included.
    pub points: Range<usize>,
    /// Where the leg arrives from the previous one; `None` on the first leg.
    pub entry: Option<LegTransition>,
    /// Where the leg leaves for the next one; `None` on the last leg.
    pub exit: Option<LegTransition>,
}

/// The polyline of a route, independent of any view state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoutePath {
    pub points: Vec<RoutePoint>,
    pub length_m: f32,
    /// The levels the route is walked on, in order (see [`RoutePath::from_route`]).
    pub legs: Vec<RouteLeg>,
}

impl RoutePath {
    /// Expands a route's hops (including each edge's intermediate waypoints).
    ///
    /// Its legs are the levels it is walked on, in order: a hop between two
    /// levels ends one leg and starts the next. A level the route only rides
    /// or climbs through (a lift passing a storey, a flight of stairs straight
    /// on to the next) is no leg of its own: the legs either side of it meet
    /// across it. The first and last legs are always kept, even when the
    /// route starts or ends on a landing.
    pub fn from_route(route: &Route, pkg: &LoadedPackage) -> Self {
        let graph = pkg.graph();
        let levels = pkg.levels();
        let datum = pkg.manifest().anchor.elev_m;
        let floor_y = |node| (levels.get(graph.node_level(node)).z_m - datum) as f32;
        let mut points: Vec<RoutePoint> = Vec::new();
        // Each leg, and whether a hop on its own level was walked on it.
        let mut legs: Vec<(RouteLeg, bool)> = Vec::new();
        let mut dist = 0.0f32;
        for hop in &route.hops {
            let hop_floor_y = [floor_y(hop.from), floor_y(hop.to)];
            let from = graph.node_xyz(hop.from);
            if points.is_empty() {
                points.push(RoutePoint { enu: from, dist_m: 0.0, hop_floor_y: [hop_floor_y[0]; 2] });
                legs.push((RouteLeg { level: graph.node_level(hop.from), points: 0..1, entry: None, exit: None }, false));
            }
            let start = points.len() - 1;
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
            let end = points.len() - 1;
            let (from_level, to_level) = (graph.node_level(hop.from), graph.node_level(hop.to));
            let Some((leg, walked)) = legs.last_mut() else { continue };
            if from_level == to_level && leg.level == from_level {
                leg.points.end = end + 1;
                *walked = true;
            } else {
                let connector = graph.edge(hop.edge).connector;
                leg.exit = Some(LegTransition { enu: points[start].enu, other_level: to_level, connector });
                let entry = LegTransition { enu: points[end].enu, other_level: leg.level, connector };
                legs.push((RouteLeg { level: to_level, points: end..end + 1, entry: Some(entry), exit: None }, from_level == to_level));
            }
        }
        Self { points, length_m: dist, legs: Self::walked_legs(legs) }
    }

    /// Drops the legs between the first and the last on which nothing was
    /// walked, and joins their neighbours across them.
    fn walked_legs(legs: Vec<(RouteLeg, bool)>) -> Vec<RouteLeg> {
        let last = legs.len().saturating_sub(1);
        let mut kept: Vec<RouteLeg> =
            legs.into_iter().enumerate().filter(|(i, (_, walked))| *walked || *i == 0 || *i == last).map(|(_, (leg, _))| leg).collect();
        for i in 1..kept.len() {
            let (before, after) = kept.split_at_mut(i);
            let (prev, next) = (&mut before[i - 1], &mut after[0]);
            if let Some(exit) = &mut prev.exit {
                exit.other_level = next.level;
            }
            if let Some(entry) = &mut next.entry {
                entry.other_level = prev.level;
            }
        }
        kept
    }

    /// The points of one leg, in world space (real metres): what framing it fits.
    pub fn leg_points(&self, leg: usize) -> Vec<Vec3> {
        self.legs.get(leg).and_then(|leg| self.points.get(leg.points.clone())).unwrap_or(&[]).iter().map(|p| Vec3::from_enu(p.enu)).collect()
    }

    /// World-space bounds (real metres), for framing the camera on the route.
    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        self.points.iter().for_each(|p| b.grow(Vec3::from_enu(p.enu)));
        b
    }
}

/// Head-height cutaway clip above `active_y * explode` for upward-leaving
/// connectors (`stairs`/`escalators`) and the route ribbon climbing them (Arena 6).
pub const UPWARD_CLIP_HEIGHT_M: f32 = 1.8;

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
    /// Radius of the origin / destination pucks.
    pub pin_radius_m: f32,
    /// Height of a puck's top face above the ribbon.
    pub pin_height_m: f32,
    /// A 3D view of the active storey alone: the stretches on other storeys
    /// are built after [`RibbonMesh::on_floor_end`].
    pub single_floor: bool,
    /// Height in exploded world metres above `active_y * explode` at which
    /// upward-leaving stair/escalator hops are cleanly clipped (`0.0` = disabled;
    /// [`UPWARD_CLIP_HEIGHT_M`] in 3D cutaway / single-floor views).
    pub upward_clip_m: f32,
    /// Include off-floor stretches after [`RibbonMesh::on_floor_end`] even outside
    /// single-floor 3D (used for the 2D / stack 25 m post-landing continuation ribbon).
    pub include_off_floor: bool,
}

impl RibbonParams {
    pub fn new(mode: ViewMode, explode: f32, active_y: f32, max_visible_y: f32) -> Self {
        Self {
            mode,
            explode,
            active_y,
            max_visible_y,
            width_m: 1.1,
            lift_m: 0.35,
            pin_radius_m: 1.6,
            pin_height_m: 0.3,
            single_floor: false,
            upward_clip_m: 0.0,
            include_off_floor: false,
        }
    }

    /// The same view showing only the active storey (in 3D) when `single` is set.
    pub fn single_floor(self, single: bool) -> Self {
        Self { single_floor: single, ..self }
    }

    /// Slices upward-leaving non-steep hops at `active_y * explode + height_m`
    /// so stairs/escalators leaving the active floor carry a clipped ribbon tip.
    pub fn upward_clip(self, height_m: f32) -> Self {
        Self { upward_clip_m: if height_m.is_finite() { height_m.max(0.0) } else { 0.0 }, ..self }
    }

    /// Includes off-floor stretches after [`RibbonMesh::on_floor_end`].
    pub fn include_off_floor(self, include: bool) -> Self {
        Self { include_off_floor: include, ..self }
    }

    fn single_floor_3d(&self) -> bool {
        self.single_floor && self.mode == ViewMode::Oblique3d
    }

    /// The view shows the active storey alone, with the wings level with it: a plan, or a single floor in 3D.
    pub fn one_storey(&self) -> bool {
        self.single_floor || self.mode == ViewMode::Plan2d
    }

    /// The storey at real elevation `y` is on show, as far as the parameters alone can tell.
    fn shows(&self, y: f32) -> bool {
        if self.one_storey() {
            (y - self.active_y).abs() <= LEVEL_EPS
        } else {
            y <= self.max_visible_y + LEVEL_EPS
        }
    }
}

/// Which end of the route a pin marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinKind {
    Origin,
    Destination,
}

impl PinKind {
    /// Sign of `across` on the pin's vertices: how a shader tells the ends apart.
    pub fn across_sign(self) -> f32 {
        match self {
            Self::Origin => 1.0,
            Self::Destination => -1.0,
        }
    }
}

/// `|across|` at the centre of a pin's top face.
pub const PIN_ACROSS_CENTER: f32 = 2.0;
/// `|across|` on a pin's rim and down its side.
pub const PIN_ACROSS_RIM: f32 = 3.0;
/// `|across|` down the middle of an upright flight; its edges are one either side.
pub const FLIGHT_ACROSS_CENTER: f32 = 5.0;
/// `|across|` down the middle of a dashed off-route tether (`|across| ∈ 7..=8`).
pub const TETHER_ACROSS_CENTER: f32 = 7.5;
/// Half-span of the tether's `across` band (`7.0..=8.0`).
pub const TETHER_ACROSS_HALF: f32 = 0.5;
/// Half-width scale of the off-route tether relative to the route ribbon's half-width.
const TETHER_WIDTH_SCALE: f32 = 0.32;

/// A pin that is part of the current ribbon mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoutePin {
    pub kind: PinKind,
    /// Centre of the top face, in exploded world space.
    pub position: Vec3,
    pub radius_m: f32,
}

/// Minimum and maximum on-screen ribbon width in logical points.
pub const RIBBON_MIN_WIDTH_PT: f32 = 5.0;
pub const RIBBON_MAX_WIDTH_PT: f32 = 14.0;
/// Direction chevron spacing as a multiple of the active ribbon width.
pub const RIBBON_CHEVRON_RATIO: f32 = 2.9;

/// World-space ribbon width clamped so the ribbon stays between
/// [`RIBBON_MIN_WIDTH_PT`] and [`RIBBON_MAX_WIDTH_PT`] logical points across
/// overview and close-up zooms without rebuilding the ribbon mesh.
pub fn screen_clamped_width_m(base_width_m: f32, metres_per_point: f32) -> f32 {
    let mpp = if metres_per_point.is_finite() { metres_per_point.max(1e-6) } else { 1.0 };
    base_width_m.clamp(RIBBON_MIN_WIDTH_PT * mpp, RIBBON_MAX_WIDTH_PT * mpp)
}

/// 32 bytes: centreline position `f32 × 3`, half-width expansion offset
/// `f32 × 3`, walked distance `f32`, across `f32`.
///
/// The vertex shader expands ribbon vertices as `position + offset * half_width_m`,
/// where `half_width_m` comes from [`screen_clamped_width_m`]. Pin vertices keep
/// `offset = [0, 0, 0]` and store their final position directly.
///
/// `across` runs `-1..1` over the width of the ribbon. On a pin its magnitude
/// runs from [`PIN_ACROSS_CENTER`] to [`PIN_ACROSS_RIM`] and its sign is
/// [`PinKind::across_sign`].
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RibbonVertex {
    pub position: [f32; 3],
    pub offset: [f32; 3],
    pub along_m: f32,
    pub across: f32,
}

pub const RIBBON_VERTEX_STRIDE: usize = 32;
const _: () = assert!(std::mem::size_of::<RibbonVertex>() == RIBBON_VERTEX_STRIDE);

impl RibbonVertex {
    pub fn as_bytes(vertices: &[Self]) -> &[u8] {
        bytemuck::cast_slice(vertices)
    }

    /// World position of this vertex when expanded by `half_width_m`.
    pub fn expanded_position(&self, half_width_m: f32) -> Vec3 {
        Vec3::from(self.position) + Vec3::from(self.offset) * half_width_m
    }

    /// On an endpoint pin.
    pub fn is_pin(&self) -> bool {
        (PIN_ACROSS_CENTER..=PIN_ACROSS_RIM).contains(&self.across.abs())
    }

    /// On an upright flight (`|across| ∈ 4..=6`).
    pub fn is_flight(&self) -> bool {
        (FLIGHT_ACROSS_CENTER - 1.0..=FLIGHT_ACROSS_CENTER + 1.0).contains(&self.across.abs())
    }

    /// On a dashed off-route tether (`|across| ∈ 7..=8`).
    pub fn is_tether(&self) -> bool {
        (TETHER_ACROSS_CENTER - TETHER_ACROSS_HALF..=TETHER_ACROSS_CENTER + TETHER_ACROSS_HALF).contains(&self.across.abs())
    }

    /// `-1..1` across the ribbon, wherever the vertex is on it (`across` itself for a pin).
    pub fn across_ribbon(&self) -> f32 {
        if self.is_tether() {
            (self.across.abs() - TETHER_ACROSS_CENTER) / TETHER_ACROSS_HALF
        } else if self.is_flight() {
            self.across - FLIGHT_ACROSS_CENTER * self.across.signum()
        } else {
            self.across
        }
    }
}

/// The ribbon for one frame's view state, in exploded world space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RibbonMesh {
    pub vertices: Vec<RibbonVertex>,
    pub indices: Vec<u32>,
    /// Indices before this one are the ribbon proper and its pins; the rest
    /// (only in a single-floor 3D view) are the stretches on other storeys.
    pub on_floor_end: u32,
    /// Number of disjoint visible stretches.
    pub runs: usize,
    /// The route ends that are in view; their pucks follow the ribbon in the mesh.
    pub pins: Vec<RoutePin>,
    /// Total route length (visible or not), for progress mapping.
    pub length_m: f32,
    pub width_m: f32,
    /// Distance between direction chevrons along the route.
    pub chevron_spacing_m: f32,
    /// Speed the chevrons travel towards the destination.
    pub chevron_speed_mps: f32,
    /// Walked distance (`along_m`) where an upward-leaving stair/escalator hop
    /// is sliced at `+1.8 m` head height, so the shader places a directional
    /// arrowhead right at the cut tip.
    pub upward_cut_along_m: Option<f32>,
}

impl RibbonMesh {
    pub fn index_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.indices)
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// The indices of the stretches on other storeys.
    pub fn off_floor(&self) -> Range<u32> {
        self.on_floor_end..self.indices.len() as u32
    }

    pub fn bounds(&self) -> Aabb {
        let half = self.width_m * 0.5;
        let mut b = Aabb::EMPTY;
        self.vertices.iter().for_each(|v| b.grow(v.expanded_position(half)));
        b
    }

    /// Appends a subtle dashed off-route tether quad (`|across| ∈ 7..=8`) connecting
    /// exploded world endpoints `a` (raw estimate) and `b` (matched route point)
    /// into the on-floor index range without disturbing off-floor indices.
    pub fn append_tether(&mut self, a: Vec3, b: Vec3) {
        let d = b - a;
        let len = d.x.hypot(d.z);
        if !len.is_finite()
            || len < 1e-3
            || !a.x.is_finite()
            || !a.y.is_finite()
            || !a.z.is_finite()
            || !b.x.is_finite()
            || !b.y.is_finite()
            || !b.z.is_finite()
        {
            return;
        }
        let side = vec3(d.z / len, 0.0, -d.x / len) * TETHER_WIDTH_SCALE;
        let (left, right) = (TETHER_ACROSS_CENTER + TETHER_ACROSS_HALF, TETHER_ACROSS_CENTER - TETHER_ACROSS_HALF);
        let base_v = self.vertices.len() as u32;
        self.vertices.extend([
            RibbonVertex { position: a.to_array(), offset: side.to_array(), along_m: 0.0, across: left },
            RibbonVertex { position: a.to_array(), offset: (-side).to_array(), along_m: 0.0, across: right },
            RibbonVertex { position: b.to_array(), offset: (-side).to_array(), along_m: len, across: right },
            RibbonVertex { position: b.to_array(), offset: side.to_array(), along_m: len, across: left },
        ]);
        let tether_idx = [base_v, base_v + 1, base_v + 2, base_v, base_v + 2, base_v + 3];
        let split = (self.on_floor_end as usize).min(self.indices.len());
        self.indices.splice(split..split, tether_idx);
        self.on_floor_end = (split + tether_idx.len()) as u32;
    }

    /// Clones this base ribbon and appends a dashed off-route tether between `a` and `b`.
    pub fn with_tether(&self, a: Vec3, b: Vec3) -> Self {
        let mut out = self.clone();
        out.append_tether(a, b);
        out
    }
}

/// A visible vertex: exploded world position and walked distance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunPoint {
    pub position: Vec3,
    pub along_m: f32,
}

/// A route point at ribbon height in the exploded world.
fn lifted(p: &RoutePoint, params: &RibbonParams) -> RunPoint {
    RunPoint { position: vec3(p.enu[0], p.enu[2] * params.explode + params.lift_m, -p.enu[1]), along_m: p.dist_m }
}

/// The ends of `path` that stand on a floor the current view shows, origin first.
///
/// An end is judged by the floor it is on, not by the hop it belongs to: the
/// origin at the foot of a stair that climbs out of view is still in view.
pub fn visible_pins(path: &RoutePath, params: &RibbonParams) -> Vec<RoutePin> {
    visible_pins_where(path, params, |y| params.shows(y))
}

/// Like [`visible_pins`], using an explicit predicate for whether the storey at
/// real elevation `y` is currently shown (e.g. `CutawayMode::RouteStack`).
pub fn visible_pins_where(path: &RoutePath, params: &RibbonParams, floor_shown: impl Fn(f32) -> bool) -> Vec<RoutePin> {
    visible_pins_dyn(path, params, &floor_shown)
}

fn visible_pins_dyn(path: &RoutePath, params: &RibbonParams, floor_shown: &dyn Fn(f32) -> bool) -> Vec<RoutePin> {
    let (Some(first), Some(last)) = (path.points.first(), path.points.last()) else { return Vec::new() };
    if path.points.len() < 2 {
        return Vec::new();
    }
    let cut = params.max_visible_y + LEVEL_EPS;
    let in_view = |point: &RoutePoint, floor_y: f32| floor_shown(floor_y) && (params.one_storey() || (floor_y <= cut && point.enu[2] <= cut));
    [(PinKind::Origin, first, first.hop_floor_y[0]), (PinKind::Destination, last, last.hop_floor_y[1])]
        .into_iter()
        .filter(|(_, point, floor_y)| in_view(point, *floor_y))
        .map(|(kind, point, _)| RoutePin {
            kind,
            position: lifted(point, params).position + vec3(0.0, params.pin_height_m, 0.0),
            radius_m: params.pin_radius_m,
        })
        .collect()
}

/// The stretches of `path` that the current view shows.
pub fn visible_runs(path: &RoutePath, params: &RibbonParams) -> Vec<Vec<RunPoint>> {
    runs_where(path, params, true, &|y| params.shows(y)).0
}

/// In a single-floor 3D view, the stretches on other storeys; none otherwise.
pub fn off_floor_runs(path: &RoutePath, params: &RibbonParams) -> Vec<Vec<RunPoint>> {
    if params.single_floor_3d() {
        runs_where(path, params, false, &|y| params.shows(y)).0
    } else {
        Vec::new()
    }
}

/// The runs of segments whose being in view is `shown`, plus the walked
/// distance `along_m` of the first upward-leaving connector cutaway slice.
fn runs_where(path: &RoutePath, params: &RibbonParams, shown: bool, floor_shown: &dyn Fn(f32) -> bool) -> (Vec<Vec<RunPoint>>, Option<f32>) {
    let lift = |p: &RoutePoint| lifted(p, params);
    let cut = params.max_visible_y + LEVEL_EPS;
    let clip_active = params.mode == ViewMode::Oblique3d && params.upward_clip_m > 0.0;
    let clip_y = params.active_y * params.explode + params.upward_clip_m;
    let mut runs: Vec<Vec<RunPoint>> = Vec::new();
    let mut cut_along: Option<f32> = None;
    let mut open = false;
    let push_seg = |runs: &mut Vec<Vec<RunPoint>>, open: &mut bool, start: RunPoint, end: RunPoint| {
        if !*open {
            runs.push(vec![start]);
            *open = true;
        }
        runs.last_mut().expect("open run").push(end);
    };
    for pair in path.points.windows(2) {
        let (prev, p) = (&pair[0], &pair[1]);
        let [la, lb] = p.hop_floor_y;
        let (a, b) = (lift(prev), lift(p));
        let steep = is_steep(a.position, b.position);
        let lo_y = la.min(lb);
        let hi_y = la.max(lb);
        let dest_hidden = hi_y > cut || !floor_shown(hi_y);
        let leaves_active_upward = clip_active && (lo_y - params.active_y).abs() <= LEVEL_EPS && hi_y > params.active_y + LEVEL_EPS && dest_hidden && !steep;
        if leaves_active_upward {
            let a_below = a.position.y <= clip_y;
            let b_below = b.position.y <= clip_y;
            if a_below && b_below {
                if shown {
                    push_seg(&mut runs, &mut open, a, b);
                } else {
                    open = false;
                }
            } else if !a_below && !b_below {
                if !shown {
                    push_seg(&mut runs, &mut open, a, b);
                } else {
                    open = false;
                }
            } else {
                let denom = b.position.y - a.position.y;
                let t = if denom.abs() > 1e-6 { ((clip_y - a.position.y) / denom).clamp(0.0, 1.0) } else { 0.0 };
                let mid = RunPoint { position: a.position.lerp(b.position, t), along_m: a.along_m + (b.along_m - a.along_m) * t };
                if a_below {
                    // Climbing up out of the active floor into the cutaway plane.
                    if shown {
                        push_seg(&mut runs, &mut open, a, mid);
                        cut_along.get_or_insert(mid.along_m);
                        open = false;
                    } else {
                        open = false;
                        push_seg(&mut runs, &mut open, mid, b);
                    }
                } else {
                    // Descending from a hidden upper floor onto the active floor.
                    if shown {
                        open = false;
                        push_seg(&mut runs, &mut open, mid, b);
                    } else {
                        push_seg(&mut runs, &mut open, a, mid);
                        open = false;
                    }
                }
            }
            continue;
        }
        let visible_y = |y: f32| y <= cut && floor_shown(y);
        // The level run-up to a connector, on a shown storey.
        let on_shown = |y: f32| visible_y(y) && (prev.enu[2] - y).abs() <= 0.05 && (p.enu[2] - y).abs() <= 0.05;
        let on = match params.mode {
            // Single floor: what is walked on the storeys shown, and the level run-up to a connector leaving them.
            ViewMode::Oblique3d if params.single_floor => (visible_y(la) && visible_y(lb)) || on_shown(la) || on_shown(lb),
            ViewMode::Oblique3d => {
                if steep {
                    // Steep elevator flights bridge hidden intermediate storeys inside a glass hoistway,
                    // up to the highest shown storey.
                    if la > cut || lb > cut {
                        let lower = la.min(lb);
                        lower <= cut && (prev.enu[2] - lower).abs() <= 0.05 && (p.enu[2] - lower).abs() <= 0.05
                    } else {
                        prev.enu[2] <= cut && p.enu[2] <= cut
                    }
                } else if !visible_y(la) || !visible_y(lb) {
                    // Non-steep hop touching a hidden storey: keep only its level run-up on a shown storey.
                    on_shown(la) || on_shown(lb)
                } else {
                    prev.enu[2] <= cut && p.enu[2] <= cut
                }
            }
            // A plan shows one floor and the wings level with it: the stretches on them, and the foot of any connector leaving them.
            ViewMode::Plan2d => floor_shown(la) || floor_shown(lb),
        };
        if on == shown {
            push_seg(&mut runs, &mut open, a, b);
        } else {
            open = false;
        }
    }
    (runs, cut_along)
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
/// Slender cross-section scale for upright elevator flights so the vertical
/// beam centres cleanly inside the glass hoistway cab.
const FLIGHT_WIDTH_SCALE: f32 = 0.45;
/// Maximum horizontal drift per steep segment to merge consecutive shaft hops.
const SHAFT_MERGE_HORIZ_M: f32 = 0.5;

pub(crate) fn is_steep(a: Vec3, b: Vec3) -> bool {
    let d = b - a;
    d.y.abs() > STEEP_SLOPE * (d.x * d.x + d.z * d.z).sqrt()
}

struct Builder {
    vertices: Vec<RibbonVertex>,
    indices: Vec<u32>,
}

impl Builder {
    fn vertex(&mut self, p: Vec3, offset: Vec3, along: f32, across: f32) -> u32 {
        self.vertices.push(RibbonVertex { position: p.to_array(), offset: offset.to_array(), along_m: along, across });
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
            let dir = miter * scale;
            let left = self.vertex(p.position, dir, p.along_m, 1.0);
            let right = self.vertex(p.position, -dir, p.along_m, -1.0);
            if let Some((pl, pr)) = prev {
                self.indices.extend([pl, pr, right, pl, right, left]);
            }
            prev = Some((left, right));
        }
    }

    /// Two crossed upright ribbons along one steep segment, `across` shifted
    /// by [`FLIGHT_ACROSS_CENTER`] so a backend can glow them through a shaft.
    fn flight(&mut self, a: RunPoint, b: RunPoint, heading: Vec3) {
        let axis = (b.position - a.position).normalize_or(Vec3::UP);
        let side = axis.cross(heading).normalize_or(vec3(1.0, 0.0, 0.0)) * FLIGHT_WIDTH_SCALE;
        let other = axis.cross(side).normalize_or(vec3(0.0, 0.0, 1.0)) * FLIGHT_WIDTH_SCALE;
        let (left, right) = (FLIGHT_ACROSS_CENTER + 1.0, FLIGHT_ACROSS_CENTER - 1.0);
        for s in [side, other] {
            let i = [
                self.vertex(a.position, s, a.along_m, left),
                self.vertex(a.position, -s, a.along_m, right),
                self.vertex(b.position, -s, b.along_m, right),
                self.vertex(b.position, s, b.along_m, left),
            ];
            self.indices.extend([i[0], i[1], i[2], i[0], i[2], i[3]]);
        }
    }

    fn run(&mut self, points: &[RunPoint]) {
        if points.len() < 2 {
            return;
        }
        // The last horizontal heading, so a flight's ribbons line up with the walk into it.
        let mut heading = vec3(1.0, 0.0, 0.0);
        let mut i = 0usize;
        while i + 1 < points.len() {
            if is_steep(points[i].position, points[i + 1].position) {
                let start_a = points[i];
                let first_d = points[i + 1].position - points[i].position;
                let first_horiz = first_d.x.hypot(first_d.z);
                let mut end = i + 1;
                // Collapse consecutive monotonic steep segments along the same shaft
                // into one continuous upright flight.
                if first_horiz < SHAFT_MERGE_HORIZ_M && first_d.y.abs() > 1e-3 {
                    let dir = first_d.y.signum();
                    while end + 1 < points.len() && is_steep(points[end].position, points[end + 1].position) {
                        let d = points[end + 1].position - points[end].position;
                        if d.x.hypot(d.z) < SHAFT_MERGE_HORIZ_M && d.y * dir > 1e-3 {
                            end += 1;
                        } else {
                            break;
                        }
                    }
                }
                self.flight(start_a, points[end], heading);
                i = end;
            } else {
                let start = i;
                while i + 1 < points.len() && !is_steep(points[i].position, points[i + 1].position) {
                    let d = points[i + 1].position - points[i].position;
                    heading = vec3(d.x, 0.0, d.z).normalize_or(heading);
                    i += 1;
                }
                // Fillet only non-steep walked runs so 90° horizontal-to-vertical
                // elevator corners keep exact shaft endpoints without crooked sub-flights.
                let smooth = fillet(&points[start..=i]);
                self.flat(&smooth);
            }
        }
    }

    /// A puck: an up-facing disc at `pin.position` and a skirt down to `foot_y`.
    fn pin(&mut self, pin: &RoutePin, along: f32, foot_y: f32) {
        let sign = pin.kind.across_sign();
        let centre = self.vertex(pin.position, Vec3::ZERO, along, sign * PIN_ACROSS_CENTER);
        let first = self.vertices.len() as u32;
        for s in 0..PIN_SEGMENTS {
            let angle = s as f32 / PIN_SEGMENTS as f32 * std::f32::consts::TAU;
            let rim = pin.position + vec3(angle.cos(), 0.0, angle.sin()) * pin.radius_m;
            self.vertex(rim, Vec3::ZERO, along, sign * PIN_ACROSS_RIM);
            self.vertex(vec3(rim.x, foot_y, rim.z), Vec3::ZERO, along, sign * PIN_ACROSS_RIM);
        }
        for s in 0..PIN_SEGMENTS {
            let (a, b) = (first + 2 * s, first + 2 * ((s + 1) % PIN_SEGMENTS));
            // The skirt facing out, then the wedge of the top face.
            self.indices.extend([a, b, b + 1, a, b + 1, a + 1, centre, b, a]);
        }
    }
}

/// Sides of a pin's rim.
const PIN_SEGMENTS: u32 = 24;
/// A pin's skirt stops this far above the walking surface.
const PIN_FOOT_M: f32 = 0.03;

/// Builds the ribbon for the current view state.
pub fn build_ribbon(path: &RoutePath, params: &RibbonParams) -> RibbonMesh {
    build_ribbon_where(path, params, |y| params.shows(y))
}

/// Builds the ribbon using an explicit predicate for whether the storey at real
/// elevation `y` is currently shown (so non-contiguous visibility modes such as
/// `CutawayMode::RouteStack` clip upward non-steep hops whenever their
/// destination storey is hidden, not only above `max_visible_y`).
/// In a plan and a single-floor view it names the storeys shown together: the
/// active one and the wings level with it.
pub fn build_ribbon_where(path: &RoutePath, params: &RibbonParams, floor_shown: impl Fn(f32) -> bool) -> RibbonMesh {
    build_ribbon_dyn(path, params, &floor_shown)
}

#[inline(never)]
fn build_ribbon_dyn(path: &RoutePath, params: &RibbonParams, floor_shown: &dyn Fn(f32) -> bool) -> RibbonMesh {
    let (runs, upward_cut_along_m) = runs_where(path, params, true, floor_shown);
    let mut builder = Builder { vertices: Vec::new(), indices: Vec::new() };
    for run in &runs {
        builder.run(run);
    }
    // Pins last: where depth is not written (the x-ray pass) they draw over the ribbon's end.
    let pins = visible_pins_dyn(path, params, floor_shown);
    for pin in &pins {
        let (along, top) = match pin.kind {
            PinKind::Origin => (0.0, pin.position.y),
            PinKind::Destination => (path.length_m, pin.position.y),
        };
        builder.pin(pin, along, top - params.pin_height_m - params.lift_m + PIN_FOOT_M);
    }
    let on_floor_end = builder.indices.len() as u32;
    if params.single_floor_3d() || params.include_off_floor {
        for run in &runs_where(path, params, false, floor_shown).0 {
            builder.run(run);
        }
    }
    RibbonMesh {
        vertices: builder.vertices,
        indices: builder.indices,
        on_floor_end,
        runs: runs.len(),
        pins,
        length_m: path.length_m,
        width_m: params.width_m,
        chevron_spacing_m: 3.2,
        chevron_speed_mps: 2.6,
        upward_cut_along_m,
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
        RoutePath { points, length_m: dist, legs: Vec::new() }
    }

    fn params(mode: ViewMode, active: f32, max: f32) -> RibbonParams {
        RibbonParams::new(mode, 1.0, active, max)
    }

    fn is_pin(v: &RibbonVertex) -> bool {
        v.is_pin()
    }

    /// Bounds of the ribbon proper, without the pins.
    fn ribbon_bounds(mesh: &RibbonMesh) -> Aabb {
        let half = mesh.width_m * 0.5;
        let mut b = Aabb::EMPTY;
        mesh.vertices.iter().filter(|v| !is_pin(v)).for_each(|v| b.grow(v.expanded_position(half)));
        b
    }

    fn kinds(mesh: &RibbonMesh) -> Vec<PinKind> {
        mesh.pins.iter().map(|p| p.kind).collect()
    }

    #[test]
    fn pins_stand_on_both_ends_of_a_route_in_full_view() {
        let path = path();
        let p = params(ViewMode::Oblique3d, 10.0, 10.0);
        let mesh = build_ribbon(&path, &p);
        assert_eq!(kinds(&mesh), [PinKind::Origin, PinKind::Destination]);
        let (origin, destination) = (mesh.pins[0], mesh.pins[1]);
        assert_eq!(origin.position, vec3(0.0, p.lift_m + p.pin_height_m, 0.0));
        assert_eq!(destination.position, vec3(60.0, 10.0 + p.lift_m + p.pin_height_m, -15.0));

        for (pin, sign, along) in [(origin, 1.0, 0.0), (destination, -1.0, path.length_m)] {
            let own: Vec<&RibbonVertex> = mesh.vertices.iter().filter(|v| is_pin(v) && v.across.signum() == sign).collect();
            assert_eq!(own.len(), 1 + 2 * PIN_SEGMENTS as usize);
            assert!(own.iter().all(|v| v.along_m == along));
            // One centre, the rest on a circle of the pin's radius: on the top face or at the foot of the skirt.
            assert_eq!(own.iter().filter(|v| v.across.abs() == PIN_ACROSS_CENTER).count(), 1);
            for v in own.iter().filter(|v| v.across.abs() == PIN_ACROSS_RIM) {
                let d = Vec3::from(v.position) - pin.position;
                assert!(((d.x * d.x + d.z * d.z).sqrt() - pin.radius_m).abs() < 1e-4);
                let foot = -(p.pin_height_m + p.lift_m) + PIN_FOOT_M;
                assert!(d.y.abs() < 1e-5 || (d.y - foot).abs() < 1e-5, "{d:?}");
            }
        }
        // The top faces look up, the skirts look outwards; nothing is degenerate.
        let v = |i: u32| &mesh.vertices[i as usize];
        let mut wedges = 0;
        for t in mesh.indices.chunks_exact(3).filter(|t| t.iter().all(|&i| is_pin(v(i)))) {
            let (a, b, c) = (Vec3::from(v(t[0]).position), Vec3::from(v(t[1]).position), Vec3::from(v(t[2]).position));
            let normal = (b - a).cross(c - a);
            assert!(normal.length() > 1e-4);
            let pin = if v(t[0]).across > 0.0 { origin } else { destination };
            if t.iter().any(|&i| v(i).across.abs() == PIN_ACROSS_CENTER) {
                wedges += 1;
                assert!(normal.y > 0.0 && normal.x.abs() < 1e-5 && normal.z.abs() < 1e-5);
            } else {
                let out = (a + b + c) * (1.0 / 3.0) - pin.position;
                assert!(normal.y.abs() < 1e-5 && normal.dot(vec3(out.x, 0.0, out.z)) > 0.0);
            }
        }
        assert_eq!(wedges, 2 * PIN_SEGMENTS);
        assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.vertices.len()));
    }

    #[test]
    fn a_pin_on_a_cut_away_floor_is_not_drawn() {
        let path = path();
        // Cut at 1F: the destination on 3F is gone, with every vertex of its puck.
        let mesh = build_ribbon(&path, &params(ViewMode::Oblique3d, 0.0, 0.0));
        assert_eq!(kinds(&mesh), [PinKind::Origin]);
        assert!(mesh.vertices.iter().all(|v| v.across > -PIN_ACROSS_CENTER));
        // Cut at 2F: still no destination; the origin a storey below stays.
        assert_eq!(kinds(&build_ribbon(&path, &params(ViewMode::Oblique3d, 5.0, 5.0))), [PinKind::Origin]);
        // A ghosted view looks at 1F but keeps every floor on show.
        assert_eq!(kinds(&build_ribbon(&path, &params(ViewMode::Oblique3d, 0.0, 10.0))), [PinKind::Origin, PinKind::Destination]);

        // A walk that starts on 3F and rides down: cutting at 1F leaves only its destination.
        let hops: [([f32; 3], f32, [f32; 2]); 4] = [
            ([0.0, 0.0, 10.0], 0.0, [10.0, 10.0]),
            ([5.0, 0.0, 10.0], 5.0, [10.0, 10.0]),
            ([5.0, 0.0, 0.0], 15.0, [10.0, 0.0]),
            ([15.0, 0.0, 0.0], 25.0, [0.0, 0.0]),
        ];
        let down = RoutePath {
            points: hops.iter().map(|&(enu, dist_m, hop_floor_y)| RoutePoint { enu, dist_m, hop_floor_y }).collect(),
            length_m: 25.0,
            legs: Vec::new(),
        };
        let mesh = build_ribbon(&down, &params(ViewMode::Oblique3d, 0.0, 0.0));
        assert_eq!(kinds(&mesh), [PinKind::Destination]);
        assert!(mesh.vertices.iter().all(|v| v.across < PIN_ACROSS_CENTER));
        assert!(mesh.bounds().max.y < 1.0, "nothing of the 3F origin is left: {:?}", mesh.bounds());
    }

    #[test]
    fn a_plan_pins_only_the_ends_on_its_own_floor() {
        let path = path();
        assert_eq!(kinds(&build_ribbon(&path, &params(ViewMode::Plan2d, 0.0, 0.0))), [PinKind::Origin]);
        assert_eq!(kinds(&build_ribbon(&path, &params(ViewMode::Plan2d, 5.0, 5.0))), []);
        assert_eq!(kinds(&build_ribbon(&path, &params(ViewMode::Plan2d, 10.0, 10.0))), [PinKind::Destination]);
    }

    #[test]
    fn an_end_at_the_foot_of_a_hidden_climb_keeps_its_pin_and_pins_follow_the_explosion() {
        // The walk starts on the stairs' first tread: no stretch of ribbon is left on 1F.
        let climb = RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0; 2] },
                RoutePoint { enu: [0.0, 6.0, 5.0], dist_m: 7.81, hop_floor_y: [0.0, 5.0] },
            ],
            length_m: 7.81,
            legs: Vec::new(),
        };
        let mesh = build_ribbon(&climb, &params(ViewMode::Oblique3d, 0.0, 0.0));
        assert_eq!((mesh.runs, kinds(&mesh)), (0, vec![PinKind::Origin]));
        assert_eq!(mesh.triangle_count(), 3 * PIN_SEGMENTS as usize);

        let mut p = params(ViewMode::Oblique3d, 10.0, 10.0);
        p.explode = 2.0;
        let mesh = build_ribbon(&path(), &p);
        assert_eq!(mesh.pins[1].position.y, 20.0 + p.lift_m + p.pin_height_m);
        // A route that goes nowhere has no ends to tell apart.
        let still = RoutePath { points: vec![RoutePoint { enu: [0.0; 3], dist_m: 0.0, hop_floor_y: [0.0; 2] }], length_m: 0.0, legs: Vec::new() };
        assert!(build_ribbon(&still, &p).pins.is_empty() && build_ribbon(&RoutePath::default(), &p).vertices.is_empty());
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
        assert!(ribbon_bounds(&mesh).max.y <= p1.lift_m + 1e-3, "ribbon floats at y = {}", ribbon_bounds(&mesh).max.y);
        assert!(mesh.bounds().max.y <= p1.lift_m + p1.pin_height_m + 1e-3, "the origin pin is the tallest thing left");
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
        assert!((ribbon_bounds(&mesh).max.y - (20.0 + p.lift_m)).abs() < 1e-3);
        let max_along = mesh.vertices.iter().map(|v| v.along_m).fold(0.0f32, f32::max);
        assert!((max_along - path.length_m).abs() < 1e-3);
    }

    #[test]
    fn a_storey_only_passed_through_is_no_leg_and_its_neighbours_meet_across_it() {
        let landing = |enu: [f32; 3], other_level: LevelIdx| Some(LegTransition { enu, other_level, connector: Some(ConnectorKind::Stairs) });
        let leg = |level: LevelIdx, points: Range<usize>, entry, exit| RouteLeg { level, points, entry, exit };
        // 1F, straight down the stairs past B1 to B2, back up to B1.
        let legs = vec![
            (leg(1, 0..3, None, landing([0.0, 0.0, 0.0], 0)), true),
            (leg(0, 5..6, landing([0.0, 5.0, -6.0], 1), landing([0.0, 5.0, -6.0], 2)), false),
            (leg(2, 8..10, landing([0.0, 10.0, -12.0], 0), landing([4.0, 10.0, -12.0], 0)), true),
            (leg(0, 12..13, landing([4.0, 15.0, -6.0], 2), None), false),
        ];
        let kept = RoutePath::walked_legs(legs);
        assert_eq!(kept.iter().map(|l| l.level).collect::<Vec<_>>(), [1, 2, 0], "the first and the last stay, walked or not");
        assert_eq!(kept[0].exit.map(|t| (t.enu, t.other_level)), Some(([0.0, 0.0, 0.0], 2)), "1F leaves for B2");
        assert_eq!(kept[1].entry.map(|t| (t.enu, t.other_level)), Some(([0.0, 10.0, -12.0], 1)), "B2 is reached from 1F");
        assert_eq!(kept[2].entry.map(|t| t.other_level), Some(2));
        assert!(RoutePath::walked_legs(Vec::new()).is_empty());
    }

    #[test]
    fn flat_ribbon_faces_up_and_keeps_its_width() {
        let path = RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0; 2] },
                RoutePoint { enu: [10.0, 0.0, 0.0], dist_m: 10.0, hop_floor_y: [0.0; 2] },
            ],
            length_m: 10.0,
            legs: Vec::new(),
        };
        let p = params(ViewMode::Oblique3d, 0.0, 0.0);
        let mesh = build_ribbon(&path, &p);
        let half = p.width_m * 0.5;
        // The ribbon comes first in the mesh; the two pins follow.
        assert_eq!(mesh.vertices.iter().position(is_pin), Some(4));
        for t in mesh.indices[..6].chunks_exact(3) {
            let v = |i: u32| mesh.vertices[i as usize].expanded_position(half);
            assert!(t.iter().all(|&i| i < 4) && (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).y > 0.0);
        }
        assert_eq!(mesh.triangle_count(), 2 + 2 * 3 * PIN_SEGMENTS as usize);
        let b = ribbon_bounds(&mesh);
        assert!((b.max.z - b.min.z - p.width_m).abs() < 1e-4);
        assert!(mesh.vertices.iter().any(|v| v.across == 1.0) && mesh.vertices.iter().any(|v| v.across == -1.0));
    }

    #[test]
    fn screen_space_ribbon_width_clamps_between_5_and_14_pt() {
        // Wide overview (1.0 m/pt): base 1.1 m would be 1.1 pt; clamped up to 5 pt (5.0 m).
        let wide = screen_clamped_width_m(1.1, 1.0);
        assert!((wide / 1.0 - RIBBON_MIN_WIDTH_PT).abs() < 1e-5, "{wide}");
        // Corridor zoom (0.15 m/pt): base 1.1 m is 7.33 pt, inside 5..14 pt, so kept verbatim.
        let mid = screen_clamped_width_m(1.1, 0.15);
        assert!((mid - 1.1).abs() < 1e-5, "{mid}");
        // Close-up walk zoom (0.03 m/pt): base 1.1 m would be 36.7 pt; clamped down to 14 pt (0.42 m).
        let close = screen_clamped_width_m(1.1, 0.03);
        assert!((close / 0.03 - RIBBON_MAX_WIDTH_PT).abs() < 1e-5, "{close}");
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
            legs: Vec::new(),
        };
        let p = params(ViewMode::Oblique3d, 5.0, 5.0);
        let mesh = build_ribbon(&path, &p);
        let half = p.width_m * 0.5;
        // Upright ribbons have slender horizontal extent in both x and z around the shaft.
        let expected_w = p.width_m * FLIGHT_WIDTH_SCALE;
        let shaft: Vec<Vec3> = mesh.vertices.iter().filter(|v| v.is_flight()).map(|v| v.expanded_position(half)).collect();
        assert_eq!(shaft.len(), 8, "one clean flight (no filleted sub-segments)");
        let mut b = Aabb::EMPTY;
        shaft.iter().for_each(|pt| b.grow(*pt));
        assert!((b.extent().x - expected_w).abs() < 1e-3 && (b.extent().z - expected_w).abs() < 1e-3 && b.max.y > 5.0, "{b:?}");
    }

    #[test]
    fn a_single_floor_view_draws_its_own_storey_and_hints_the_rest_after_it() {
        let path = path();
        // 2F of the 1F → stairs → 2F → lift → 3F walk, alone in 3D.
        let p = params(ViewMode::Oblique3d, 5.0, 5.0).single_floor(true);
        let mesh = build_ribbon(&path, &p);
        let end = mesh.on_floor_end as usize;
        assert!(end > 0 && end < mesh.indices.len(), "both parts: {end} of {}", mesh.indices.len());
        let at = |i: &u32| Vec3::from(mesh.vertices[*i as usize].position);
        // Before the split: the 2F concourse at ribbon height, nothing of the stairs or the ride.
        assert!(mesh.indices[..end].iter().all(|i| (at(i).y - (5.0 + p.lift_m)).abs() < 0.05), "the active storey only");
        // After it: the 1F walk, the stairs and the lift ride.
        let off: Vec<f32> = mesh.indices[end..].iter().map(|i| at(i).y).collect();
        assert!(off.iter().any(|y| *y < 1.0) && off.iter().any(|y| *y > 9.0), "{off:?}");
        assert!(mesh.indices[end..].iter().all(|i| !mesh.vertices[*i as usize].is_pin()), "off-floor stretches carry no pins");
        // Neither end of the route is on 2F: no pins at all.
        assert!(mesh.pins.is_empty());
        // Stacked, every index is the ribbon proper.
        let stacked = build_ribbon(&path, &params(ViewMode::Oblique3d, 5.0, 5.0));
        assert_eq!(stacked.on_floor_end as usize, stacked.indices.len());
        assert!(stacked.off_floor().is_empty());
        // A plan has no off-floor part either.
        let plan = build_ribbon(&path, &params(ViewMode::Plan2d, 5.0, 5.0).single_floor(true));
        assert!(plan.off_floor().is_empty());
        // On 1F alone the origin pin stands, and the climb is hinted.
        let first = build_ribbon(&path, &params(ViewMode::Oblique3d, 0.0, 0.0).single_floor(true));
        assert_eq!(kinds(&first), [PinKind::Origin]);
        assert!(!first.off_floor().is_empty());
    }

    #[test]
    fn lift_rides_are_flights_a_shader_tells_from_ribbon_and_pins() {
        let mesh = build_ribbon(&path(), &params(ViewMode::Oblique3d, 10.0, 10.0));
        let flights: Vec<&RibbonVertex> = mesh.vertices.iter().filter(|v| v.is_flight()).collect();
        // Single clean upright flight (no filleted 90° corner sub-segments): exactly 8 vertices.
        assert_eq!(flights.len(), 8, "{}", flights.len());
        assert!(flights.iter().all(|v| (FLIGHT_ACROSS_CENTER - 1.0..=FLIGHT_ACROSS_CENTER + 1.0).contains(&v.across) && !v.is_pin()));
        assert!(flights.iter().all(|v| v.across_ribbon().abs() == 1.0));
        // They stand where the ride is: between 2F and 3F.
        assert!(flights.iter().all(|v| v.position[1] > 5.0 && v.position[1] < 11.0));
        // Flat ribbon and pins keep their bands.
        assert!(mesh.vertices.iter().filter(|v| !v.is_flight() && !v.is_pin()).all(|v| v.across.abs() == 1.0));
        assert_eq!(mesh.vertices.iter().filter(|v| v.is_pin()).count(), 2 * (1 + 2 * PIN_SEGMENTS as usize));
    }

    #[test]
    fn ninety_degree_elevator_corner_emits_one_clean_flight_without_fillet_subsegments() {
        // 1F walk -> 90° corner -> 1F→2F elevator -> 90° corner -> 2F walk.
        let route = RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [8.0, 0.0, 0.0], dist_m: 8.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [8.0, 0.0, 4.5], dist_m: 12.5, hop_floor_y: [0.0, 4.5] },
                RoutePoint { enu: [16.0, 0.0, 4.5], dist_m: 20.5, hop_floor_y: [4.5, 4.5] },
            ],
            length_m: 20.5,
            legs: Vec::new(),
        };
        let p = params(ViewMode::Oblique3d, 4.5, 4.5);
        let mesh = build_ribbon(&route, &p);
        let flights: Vec<&RibbonVertex> = mesh.vertices.iter().filter(|v| v.is_flight()).collect();
        // Exactly ONE upright flight (2 crossed quads = 8 vertices), never 24–40 filleted sub-blades.
        assert_eq!(flights.len(), 8, "expected 1 flight (8 vertices), got {}", flights.len());
        let min_y = flights.iter().map(|v| v.position[1]).fold(f32::INFINITY, f32::min);
        let max_y = flights.iter().map(|v| v.position[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!((min_y - p.lift_m).abs() < 1e-4, "flight starts cleanly at 1F + lift: {min_y}");
        assert!((max_y - (4.5 + p.lift_m)).abs() < 1e-4, "flight ends cleanly at 2F + lift: {max_y}");
        // All flight vertices stay centered on the shaft centerline x = 8.0, z = 0.0.
        assert!(flights.iter().all(|v| (v.position[0] - 8.0).abs() < 1e-4 && v.position[2].abs() < 1e-4));
    }

    #[test]
    fn consecutive_monotonic_elevator_shaft_hops_collapse_into_one_flight() {
        // 1F (0m) -> 2F (4.5m) -> 3F (9.0m) continuous elevator ride on the same shaft.
        let route = RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [10.0, 0.0, 0.0], dist_m: 10.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [10.0, 0.0, 4.5], dist_m: 14.5, hop_floor_y: [0.0, 4.5] },
                RoutePoint { enu: [10.0, 0.0, 9.0], dist_m: 19.0, hop_floor_y: [4.5, 9.0] },
                RoutePoint { enu: [20.0, 0.0, 9.0], dist_m: 29.0, hop_floor_y: [9.0, 9.0] },
            ],
            length_m: 29.0,
            legs: Vec::new(),
        };
        let p = params(ViewMode::Oblique3d, 9.0, 9.0);
        let mesh = build_ribbon(&route, &p);
        let flights: Vec<&RibbonVertex> = mesh.vertices.iter().filter(|v| v.is_flight()).collect();
        assert_eq!(flights.len(), 8, "consecutive monotonic shaft hops must collapse into 1 flight (8 vertices), got {}", flights.len());
        let min_y = flights.iter().map(|v| v.position[1]).fold(f32::INFINITY, f32::min);
        let max_y = flights.iter().map(|v| v.position[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!((min_y - p.lift_m).abs() < 1e-4 && (max_y - (9.0 + p.lift_m)).abs() < 1e-4, "collapsed flight spans 1F..3F: {min_y}..{max_y}");
    }

    #[test]
    fn upward_stair_to_hidden_intermediate_storey_clips_at_head_height_even_below_max_visible_y() {
        // Multi-flight stair 1F (0m) -> stair1 -> 2F (5m, hidden) -> stair2 -> 3F (10m, shown).
        // Even though max_visible_y is 10m (3F), 2F is hidden: stair1 must clip at active_y + 1.8m
        // and never float an unclipped ribbon through empty air at 2F.
        let pts: [([f32; 3], [f32; 2]); 6] = [
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([10.0, 0.0, 0.0], [0.0, 0.0]),
            ([18.0, 0.0, 5.0], [0.0, 5.0]),
            ([26.0, 0.0, 10.0], [5.0, 10.0]),
            ([36.0, 0.0, 10.0], [10.0, 10.0]),
            ([40.0, 0.0, 10.0], [10.0, 10.0]),
        ];
        let mut dist = 0.0f32;
        let mut points = Vec::new();
        for (i, (enu, hop)) in pts.iter().enumerate() {
            if i > 0 {
                let p = pts[i - 1].0;
                dist += ((enu[0] - p[0]).powi(2) + (enu[1] - p[1]).powi(2) + (enu[2] - p[2]).powi(2)).sqrt();
            }
            points.push(RoutePoint { enu: *enu, dist_m: dist, hop_floor_y: *hop });
        }
        let route = RoutePath { points, length_m: dist, legs: Vec::new() };
        let p = RibbonParams::new(ViewMode::Oblique3d, 1.0, 0.0, 10.0).upward_clip(UPWARD_CLIP_HEIGHT_M);
        // 1F (0m) and 3F (10m) shown, 2F (5m) hidden.
        let mesh = build_ribbon_where(&route, &p, |y| (y - 5.0).abs() > LEVEL_EPS);
        assert!(mesh.upward_cut_along_m.is_some(), "upward stair into hidden 2F must clip with an arrowhead");
        // No ribbon vertex should float in the hidden 2F zone (between clip_y = 1.8m and 3F = 10m).
        for v in mesh.vertices.iter().filter(|v| !v.is_pin()) {
            let y = v.position[1];
            assert!(y <= UPWARD_CLIP_HEIGHT_M + 0.05 || y >= 10.0, "unclipped stair ribbon floated through hidden 2F at y={y}");
        }
    }

    #[test]
    fn off_route_tether_encodes_band_7_to_8_inside_on_floor_range() {
        let base = build_ribbon(&path(), &RibbonParams::new(ViewMode::Oblique3d, 1.0, 0.0, 10.0).single_floor(true));
        let base_on_floor = base.on_floor_end;
        let base_off_floor = base.indices[base.on_floor_end as usize..].to_vec();
        let tethered = base.with_tether(vec3(0.0, 0.35, 0.0), vec3(4.0, 0.35, 0.0));
        assert_eq!(tethered.vertices.len(), base.vertices.len() + 4);
        assert_eq!(tethered.on_floor_end, base_on_floor + 6);
        assert_eq!(tethered.indices[tethered.on_floor_end as usize..], base_off_floor);
        let tether_verts: Vec<&RibbonVertex> = tethered.vertices.iter().filter(|v| v.is_tether()).collect();
        assert_eq!(tether_verts.len(), 4);
        for v in tether_verts {
            assert!((7.0..=8.0).contains(&v.across.abs()), "tether across {} out of 7..=8", v.across);
            assert!(!v.is_pin() && !v.is_flight());
        }
    }
}
