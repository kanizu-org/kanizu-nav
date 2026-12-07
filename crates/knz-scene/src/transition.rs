//! 3D vertical transition planner for cutaway Picture-in-Picture previews (`PR-F19`).
//!
//! Consumes [`GuidedRoute::transitions`](knz_core::guidance::GuidedRoute::transitions),
//! [`ConnectorViews`] (authored `3d/connector_views.json` or zero-schema graph
//! fallback), package [`Levels`](knz_core::package::levels::Levels), and
//! [`SceneAssets`] floor metadata/readiness to build a deterministic
//! [`TransitionPlan`] with:
//!
//! - [`InsetCamera`]: narrow-FOV (`28°`) cutaway perspective camera aimed at the
//!   connector with exact aspect-aware bounding-sphere framing for any PiP
//!   viewport (e.g. `148×112` compact or `260×200` expanded);
//! - [`InsetAnchors`]: entry/exit landing anchors, outward exit `door_bearing_deg`,
//!   and lower/upper slab elevations for camera-side upper-slab cutback;
//! - [`PassThroughRing`]: intermediate storey elevations strictly between the
//!   lower and upper storeys (express vs stop metadata + door bearing);
//! - [`TransitionFloorReadiness`], [`TransitionKey`], and [`PipSpec`] ready for
//!   `PR-F19`'s `PipCacheKey` and Stage 2 card fallback.

use std::f32::consts::FRAC_PI_2;

use knz_core::guidance::{GuidedRoute, RouteTransition, VerticalDirection};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::DoorSide;

use crate::assets::SceneAssets;
use crate::camera::{CameraSnapshot, Obstacles, Rig};
use crate::circulation::CAB_HEIGHT_M;
use crate::connector_views::{
    horizontal_bearing_deg, insertion_sort_by, normalize_bearing_deg, ConnectorView, ConnectorViewKind, ConnectorViewSource, ConnectorViews, DEFAULT_PITCH_DEG,
};
use crate::math::{vec3, Aabb, Mat4, Vec3};
use crate::mesh::LEVEL_EPS;
use crate::nav_camera::exit_axis_azimuth;

/// Narrow vertical field of view (degrees) for cutaway PiP lenses (`25°..=30°`).
pub const INSET_FOV_Y_DEG: f32 = 28.0;
/// Lower clamp for cutaway pitch angle (degrees below horizontal).
pub const INSET_MIN_PITCH_DEG: f32 = 18.0;
/// Upper clamp for cutaway pitch angle (degrees below horizontal).
pub const INSET_MAX_PITCH_DEG: f32 = 58.0;
/// Multiplicative radius margin so framed anchors clear PiP rounded corners.
pub const INSET_FIT_PADDING: f32 = 1.12;
/// Minimum bounding radius (metres) for tiny single-flight transitions.
pub const INSET_MIN_FIT_RADIUS_M: f32 = 2.5;
/// Default three-quarter cutaway viewing bearing (compass degrees) when neither
/// door bearing nor travel bearing is available (matches Kanizu's `AZIMUTH_3D`).
pub const INSET_DEFAULT_BEARING_DEG: f32 = 24.0;
/// Compact PiP viewport preset (logical pixels).
pub const PIP_COMPACT_SIZE: [u32; 2] = [148, 112];
/// Expanded PiP viewport preset (logical pixels).
pub const PIP_EXPANDED_SIZE: [u32; 2] = [260, 200];

/// Vertical travel direction for a transition (hashable mirror of [`VerticalDirection`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransitionDirection {
    Up,
    Down,
}

impl From<VerticalDirection> for TransitionDirection {
    fn from(dir: VerticalDirection) -> Self {
        match dir {
            VerticalDirection::Up => Self::Up,
            VerticalDirection::Down => Self::Down,
        }
    }
}

/// Stable, hashable identity of a planned transition for `PR-F19`'s `PipCacheKey`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TransitionKey {
    /// Index into [`GuidedRoute::transitions`].
    pub transition_index: usize,
    /// Primary connector `asset_id` (authored or deterministic fallback key).
    pub asset_id: String,
    pub kind: ConnectorViewKind,
    pub direction: TransitionDirection,
    pub from_level_id: String,
    pub to_level_id: String,
}

/// Narrow-FOV cutaway camera specification for a vertical transition inset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InsetCamera {
    /// World glTF Y-up focus point (`vec3(east, up_m, -north)`).
    pub target: Vec3,
    /// Bounding sphere radius around `target` that must stay inside the frustum, metres.
    pub fit_radius_m: f32,
    /// Compass bearing the camera looks along (`0 = N, 90 = E`), in `[0, 360)`.
    pub view_bearing_deg: f32,
    /// Downward look pitch in degrees from horizontal, clamped to `[18°, 58°]`.
    pub pitch_deg: f32,
    /// Vertical field of view in degrees (default `28°`, narrow telephoto cutaway).
    pub fov_y_deg: f32,
}

impl InsetCamera {
    /// Exact eye-to-target distance so a sphere of radius `fit_radius_m * INSET_FIT_PADDING`
    /// fits inside both the vertical and horizontal frustum planes for `aspect = width / height`.
    pub fn framing_distance(&self, aspect: f32) -> f32 {
        let aspect = if aspect.is_finite() && aspect > 0.05 { aspect } else { 1.0 };
        let half_v = (self.fov_y_deg.clamp(10.0, 80.0).to_radians() * 0.5).clamp(0.05, 1.3);
        let half_h = (aspect * half_v.tan()).atan();
        let half_min = half_v.min(half_h).max(0.05);
        let radius = self.fit_radius_m.max(INSET_MIN_FIT_RADIUS_M) * INSET_FIT_PADDING;
        radius / half_min.sin()
    }

    /// World-space eye position for a viewport of aspect ratio `width / height`.
    pub fn eye_for_aspect(&self, aspect: f32) -> Vec3 {
        let d = self.framing_distance(aspect);
        let (sin_b, cos_b) = self.view_bearing_deg.to_radians().sin_cos();
        let (sin_p, cos_p) = self.pitch_deg.to_radians().sin_cos();
        // Forward horizontal look direction is (+sin_b, 0, -cos_b) in world space (+X=E, -Z=N),
        // so the eye sits behind `target` along (-sin_b * cos_p, +sin_p, +cos_b * cos_p).
        self.target + vec3(-sin_b * cos_p, sin_p, cos_b * cos_p) * d
    }

    /// Unit vector from eye toward target in world space.
    pub fn view_direction(&self) -> Vec3 {
        let (sin_b, cos_b) = self.view_bearing_deg.to_radians().sin_cos();
        let (sin_p, cos_p) = self.pitch_deg.to_radians().sin_cos();
        vec3(sin_b * cos_p, -sin_p, -cos_b * cos_p)
    }

    /// Horizontal unit vector `[x, z]` pointing from `target` toward the camera
    /// eye, defining the camera-side half-space for upper-slab cutback (`fs_lit_pip`).
    pub fn camera_side_xz(&self) -> [f32; 2] {
        let (sin_b, cos_b) = self.view_bearing_deg.to_radians().sin_cos();
        [-sin_b, cos_b]
    }

    /// Builds a ready-to-render [`CameraSnapshot`] for any PiP viewport size
    /// (`width_px × height_px`) with zero heap allocations.
    pub fn snapshot(&self, width_px: u32, height_px: u32) -> CameraSnapshot {
        let w = width_px.max(1) as f32;
        let h = height_px.max(1) as f32;
        let aspect = w / h;
        let fov_y_rad = self.fov_y_deg.clamp(10.0, 80.0).to_radians();
        let d = self.framing_distance(aspect);
        let eye = self.eye_for_aspect(aspect);
        let r = self.fit_radius_m.max(INSET_MIN_FIT_RADIUS_M) * INSET_FIT_PADDING;
        let near = (d - r * 2.5).max(d * 0.05).max(0.25);
        let far = (d + r * 4.0).max(near + 60.0);
        let view = Mat4::look_at_rh(eye, self.target, Vec3::UP);
        let proj = Mat4::perspective_rh(fov_y_rad, aspect, near, far);
        let view_proj = proj * view;
        let span = 2.0 * d * (fov_y_rad * 0.5).tan();
        let phi = self.pitch_deg.to_radians();
        CameraSnapshot {
            view,
            proj,
            view_proj,
            inv_view_proj: view_proj.inverse(),
            eye,
            target: self.target,
            viewport: [w, h],
            padding: [0.0; 4],
            obstacles: Obstacles::default(),
            near,
            far,
            rig: Rig {
                x: self.target.x,
                n: -self.target.z,
                y_m: self.target.y,
                span,
                azimuth: exit_axis_azimuth(self.view_bearing_deg),
                tilt: (FRAC_PI_2 - phi).max(0.01),
                lens: 1.0,
                shift_x: 0.0,
                shift_y: 0.0,
            },
        }
    }
}

/// World-space landing anchors, exit bearing, and upper/lower slab bounds for a transition.
#[derive(Debug, Clone, PartialEq)]
pub struct InsetAnchors {
    /// Entry landing anchor on the departure storey (world glTF Y-up).
    pub entry: Vec3,
    /// Exit landing anchor on the arrival storey (world glTF Y-up).
    pub exit: Vec3,
    /// Departure storey elevation in world metres (relative to `anchor.elev_m`).
    pub from_y_m: f32,
    /// Arrival storey elevation in world metres (relative to `anchor.elev_m`).
    pub to_y_m: f32,
    /// Lower storey world Y elevation (`min(from_y_m, to_y_m)`).
    pub lower_y_m: f32,
    /// Upper storey world Y elevation (`max(from_y_m, to_y_m)`), used by `fs_lit_pip`
    /// for camera-side upper-slab cutback.
    pub upper_y_m: f32,
    /// World AABB enclosing the connector geometry and both landings.
    pub bounds: Aabb,
    /// Outward exit-axis bearing at the arrival landing (`0 = N, 90 = E`), when known.
    pub door_bearing_deg: Option<f32>,
    /// Outward entry door bearing at the departure landing, when authored in `stops[]`.
    pub entry_door_bearing_deg: Option<f32>,
}

/// One intermediate storey strictly between `lower_y_m` and `upper_y_m`.
#[derive(Debug, Clone, PartialEq)]
pub struct PassThroughRing {
    pub level_id: String,
    pub short_name: String,
    pub ordinal: i32,
    /// World Y elevation in metres (relative to `anchor.elev_m`, matching `FloorAsset::y`).
    pub y_m: f32,
    /// Index into [`SceneAssets::floors`], if the storey has a floor asset.
    pub floor_index: Option<usize>,
    /// True when the connector stops or lands on this intermediate storey (cab stop strip);
    /// false when it passes straight through without stopping (edge-only pass-through ring).
    pub is_stop: bool,
    /// Outward door bearing at this stop when authored in `stops[]`.
    pub door_bearing_deg: Option<f32>,
}

/// Storeys required to render a transition in 3D and their live GPU readiness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionFloorReadiness {
    pub from_floor: Option<usize>,
    pub to_floor: Option<usize>,
    pub lower_floor: Option<usize>,
    pub upper_floor: Option<usize>,
    /// Intermediate storey indices passed through (bottom-up, deduplicated).
    pub intermediate_floors: Vec<usize>,
    /// All distinct required storey indices (lower, intermediate..., upper), sorted bottom-up.
    pub required_floors: Vec<usize>,
    /// Subset of `required_floors` whose 3D GLB meshes are not yet GPU-resident.
    pub missing_3d_floors: Vec<usize>,
    /// True when station circulation meshes are decoded (or the package has none).
    pub circulation_3d_ready: bool,
    /// True when all required storeys and circulation are GPU-resident so `PR-F19`
    /// can draw the live 3D cutaway PiP instead of falling back to a card.
    pub ready_for_3d_pip: bool,
}

/// Ready-to-render cutaway PiP specification for `PR-F19`.
#[derive(Debug, Clone, PartialEq)]
pub struct PipSpec {
    pub key: TransitionKey,
    pub camera: InsetCamera,
    pub anchors: InsetAnchors,
    pub pass_through_rings: Vec<PassThroughRing>,
    /// World Y elevation of the upper slab for `fs_lit_pip` camera-side cutback.
    pub upper_slab_cut_y_m: f32,
    /// Horizontal unit vector `[x, z]` from `camera.target` toward the eye.
    pub cutback_side_xz: [f32; 2],
    /// Mirrors [`TransitionFloorReadiness::ready_for_3d_pip`].
    pub can_render_3d: bool,
}

/// Complete, deterministic cutaway transition plan for one [`RouteTransition`].
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionPlan {
    pub key: TransitionKey,
    pub view_source: ConnectorViewSource,
    pub from_short_name: String,
    pub to_short_name: String,
    pub start_m: f64,
    pub end_m: f64,
    pub flight_count: u8,
    pub camera: InsetCamera,
    pub anchors: InsetAnchors,
    /// Intermediate storey pass-through rings (bottom-up).
    pub pass_through_rings: Vec<PassThroughRing>,
    pub readiness: TransitionFloorReadiness,
}

impl TransitionPlan {
    /// Builds a [`PipSpec`] ready for `PR-F19`'s cutaway PiP renderer and cache.
    pub fn pip_spec(&self) -> PipSpec {
        PipSpec {
            key: self.key.clone(),
            camera: self.camera,
            anchors: self.anchors.clone(),
            pass_through_rings: self.pass_through_rings.clone(),
            upper_slab_cut_y_m: self.anchors.upper_y_m,
            cutback_side_xz: self.camera.camera_side_xz(),
            can_render_3d: self.readiness.ready_for_3d_pip,
        }
    }

    /// Convenience shortcut to project the inset camera for a PiP viewport.
    pub fn inset_snapshot(&self, width_px: u32, height_px: u32) -> CameraSnapshot {
        self.camera.snapshot(width_px, height_px)
    }

    /// True when the transition skips at least one intermediate storey without stopping.
    pub fn is_express(&self) -> bool {
        self.pass_through_rings.iter().any(|r| !r.is_stop)
    }
}

fn door_side_exit_bearing(approach_bearing_deg: f32, exit_side: DoorSide) -> f32 {
    let facing_entry = normalize_bearing_deg(approach_bearing_deg + 180.0);
    match exit_side {
        DoorSide::Front => facing_entry,
        DoorSide::Rear => normalize_bearing_deg(approach_bearing_deg),
        DoorSide::Left => normalize_bearing_deg(facing_entry - 90.0),
        DoorSide::Right => normalize_bearing_deg(facing_entry + 90.0),
    }
}

/// Approach compass bearing walking into vertex `entry_idx` of `route.points`.
fn route_approach_bearing(route: &GuidedRoute, entry_idx: usize) -> Option<f32> {
    if entry_idx == 0 || entry_idx >= route.points.len() {
        return None;
    }
    let here = Vec3::from_enu(route.points[entry_idx].enu_xyz());
    for i in (0..entry_idx).rev() {
        let prev = Vec3::from_enu(route.points[i].enu_xyz());
        if let Some(bearing) = horizontal_bearing_deg(prev, here) {
            return Some(bearing);
        }
    }
    None
}

trait RoutePointExt {
    fn enu_xyz(&self) -> [f32; 3];
}

impl RoutePointExt for knz_core::guidance::RoutePoint {
    fn enu_xyz(&self) -> [f32; 3] {
        self.xyz
    }
}

/// Plans one vertical transition on `route`, using `views` (authored or fallback),
/// `assets` floor metadata, and `is_floor_3d_ready` readiness predicate.
pub fn plan_transition(
    pkg: &LoadedPackage,
    route: &GuidedRoute,
    transition_index: usize,
    views: &ConnectorViews,
    assets: &SceneAssets,
    is_floor_3d_ready: impl Fn(usize) -> bool,
) -> Option<TransitionPlan> {
    plan_transition_inner(pkg, route, transition_index, views, assets, &is_floor_3d_ready)
}

#[inline(never)]
fn plan_transition_inner(
    pkg: &LoadedPackage,
    route: &GuidedRoute,
    transition_index: usize,
    views: &ConnectorViews,
    assets: &SceneAssets,
    is_floor_3d_ready: &dyn Fn(usize) -> bool,
) -> Option<TransitionPlan> {
    let tr = route.transitions.get(transition_index)?;
    let kind = ConnectorViewKind::from_core(tr.kind)?;
    let levels = pkg.levels();
    let graph = pkg.graph();
    let datum = pkg.manifest().anchor.elev_m;
    let level_y = |lvl| (levels.get(levels.canonical(lvl)).z_m - datum) as f32;

    let from_canon = levels.canonical(tr.from_level);
    let to_canon = levels.canonical(tr.to_level);
    let from_y_m = level_y(tr.from_level);
    let to_y_m = level_y(tr.to_level);
    let (lower_y_m, upper_y_m) = (from_y_m.min(to_y_m), from_y_m.max(to_y_m));
    let from_info = levels.get(from_canon);
    let to_info = levels.get(to_canon);

    // Collect edge keys along this transition's hops in O(hops) for O(1) lookup fallback.
    // Skip `route.points[p_start]` when `p_start < p_end`: the shared entry vertex belongs to
    // the preceding hop, which can be an immediately prior connector.
    let (p_start, p_end) = (tr.point_range.0 as usize, (tr.point_range.1 as usize).min(route.points.len().saturating_sub(1)));
    let mut edge_keys: Vec<&str> = Vec::new();
    if p_start <= p_end && !route.points.is_empty() {
        for pt in &route.points[(p_start + usize::from(p_start < p_end))..=p_end] {
            if let Some(&edge_idx) = route.hop_edges.get(pt.hop as usize) {
                if let Some(key) = graph.edge(edge_idx).key.as_deref() {
                    if !edge_keys.contains(&key) {
                        edge_keys.push(key);
                    }
                }
            }
        }
    }

    // Collect all matched ConnectorViews for this transition (multi-asset union supported).
    let mut matched_views: Vec<&ConnectorView> = Vec::new();
    for id in &tr.asset_ids {
        if let Some(v) = views.by_asset_id(id) {
            if !matched_views.iter().any(|existing| existing.asset_id == v.asset_id) {
                matched_views.push(v);
            }
        }
    }
    if matched_views.is_empty() {
        if let Some(v) = views.resolve(&tr.asset_ids, &edge_keys, &tr.from_level_id, &tr.to_level_id, Some(kind)) {
            matched_views.push(v);
        }
    }

    let primary_view = matched_views.first().copied();
    let view_source = primary_view.map_or(ConnectorViewSource::Synthesized, |v| v.source);

    // Route polyline endpoints snapped vertically to exact anchor-relative floor elevations.
    let route_entry = route.points.get(p_start).map(|p| {
        let w = Vec3::from_enu(p.xyz);
        vec3(w.x, from_y_m, w.z)
    });
    let route_exit = route.points.get(p_end).map(|p| {
        let w = Vec3::from_enu(p.xyz);
        vec3(w.x, to_y_m, w.z)
    });

    // Resolve entry / exit world anchors.
    let (entry, exit) = if matched_views.len() == 1 {
        let v = matched_views[0];
        let full_span = (v.lower.y_m - lower_y_m).abs() <= LEVEL_EPS && (v.upper.y_m - upper_y_m).abs() <= LEVEL_EPS;
        if full_span {
            match tr.direction {
                VerticalDirection::Up => (vec3(v.lower.world.x, from_y_m, v.lower.world.z), vec3(v.upper.world.x, to_y_m, v.upper.world.z)),
                VerticalDirection::Down => (vec3(v.upper.world.x, from_y_m, v.upper.world.z), vec3(v.lower.world.x, to_y_m, v.lower.world.z)),
            }
        } else if kind == ConnectorViewKind::Elevator {
            // Sub-span of a taller elevator shaft: pin anchors to the shaft's (x, z) at the traversed storeys.
            (vec3(v.target.x, from_y_m, v.target.z), vec3(v.target.x, to_y_m, v.target.z))
        } else {
            (route_entry.unwrap_or(vec3(v.lower.world.x, from_y_m, v.lower.world.z)), route_exit.unwrap_or(vec3(v.upper.world.x, to_y_m, v.upper.world.z)))
        }
    } else {
        let fallback_entry = primary_view.map_or(vec3(0.0, from_y_m, 0.0), |v| match tr.direction {
            VerticalDirection::Up => vec3(v.lower.world.x, from_y_m, v.lower.world.z),
            VerticalDirection::Down => vec3(v.upper.world.x, from_y_m, v.upper.world.z),
        });
        let fallback_exit = matched_views.last().copied().map_or(vec3(0.0, to_y_m, 0.0), |v| match tr.direction {
            VerticalDirection::Up => vec3(v.upper.world.x, to_y_m, v.upper.world.z),
            VerticalDirection::Down => vec3(v.lower.world.x, to_y_m, v.lower.world.z),
        });
        (route_entry.unwrap_or(fallback_entry), route_exit.unwrap_or(fallback_exit))
    };

    // Resolve entry and exit door bearings.
    let arrival_stop = primary_view.and_then(|v| v.stop_for(&tr.to_level_id, to_y_m).or_else(|| v.stop_for(&to_info.level_id, to_y_m)));
    let departure_stop = primary_view.and_then(|v| v.stop_for(&tr.from_level_id, from_y_m).or_else(|| v.stop_for(&from_info.level_id, from_y_m)));
    let entry_door_bearing_deg = departure_stop.and_then(|s| s.door_bearing_deg);

    let door_bearing_deg = arrival_stop
        .and_then(|s| s.door_bearing_deg)
        .or_else(|| tr.exit_bearing_deg.map(normalize_bearing_deg))
        .or_else(|| {
            let exit_side = tr.door_hint.and_then(|h| h.exit)?;
            let approach = route_approach_bearing(route, p_start).or_else(|| entry_door_bearing_deg.map(|b| normalize_bearing_deg(b + 180.0)))?;
            Some(door_side_exit_bearing(approach, exit_side))
        })
        .or_else(|| {
            if kind == ConnectorViewKind::Elevator {
                return None;
            }
            matched_views
                .last()
                .copied()
                .and_then(|v| v.travel_bearing_deg)
                .map(|tb| match tr.direction {
                    VerticalDirection::Up => normalize_bearing_deg(tb),
                    VerticalDirection::Down => normalize_bearing_deg(tb + 180.0),
                })
                .or_else(|| horizontal_bearing_deg(entry, exit))
        });

    // Compute world bounds, target, and framing radius.
    let (bounds, target, fit_radius_m, pitch_deg) = if matched_views.len() == 1 {
        let v = matched_views[0];
        let full_span = (v.lower.y_m - lower_y_m).abs() <= LEVEL_EPS && (v.upper.y_m - upper_y_m).abs() <= LEVEL_EPS;
        if full_span {
            let mut b = v.bounds;
            b.grow(entry);
            b.grow(exit);
            let req_r = (entry - v.target).length().max((exit - v.target).length()) + 0.5;
            (b, v.target, v.fit_radius_m.max(req_r).max(INSET_MIN_FIT_RADIUS_M), v.pitch_deg)
        } else {
            // Sub-span of a multi-storey connector (e.g. riding B2F -> 2F inside a B2F -> 7F shaft).
            let head = if kind == ConnectorViewKind::Elevator { CAB_HEIGHT_M } else { 1.0 };
            let mut b = Aabb {
                min: vec3(v.bounds.min.x, lower_y_m.max(v.bounds.min.y), v.bounds.min.z),
                max: vec3(v.bounds.max.x, (upper_y_m + head).min(v.bounds.max.y.max(upper_y_m + head)), v.bounds.max.z),
            };
            b.grow(entry);
            b.grow(exit);
            let center = b.center();
            let half_diag = b.extent().length() * 0.5;
            let req_r = (entry - center).length().max((exit - center).length()) + 0.5;
            (b, center, half_diag.max(req_r).max(INSET_MIN_FIT_RADIUS_M), v.pitch_deg)
        }
    } else {
        // Multi-asset union or pure route-geometry zero-schema fallback.
        let mut b = Aabb::EMPTY;
        for v in &matched_views {
            b.union(&v.bounds);
        }
        b.grow(entry);
        b.grow(exit);
        if p_start <= p_end && !route.points.is_empty() {
            for pt in &route.points[p_start..=p_end] {
                b.grow(Vec3::from_enu(pt.xyz));
            }
        }
        let (pad_xz, head_y) = match kind {
            ConnectorViewKind::Elevator => (1.1, CAB_HEIGHT_M),
            ConnectorViewKind::Escalator | ConnectorViewKind::Stairs | ConnectorViewKind::Ramp => (0.9, 1.0),
        };
        if matched_views.is_empty() {
            b.min = vec3(b.min.x - pad_xz, b.min.y.min(lower_y_m), b.min.z - pad_xz);
            b.max = vec3(b.max.x + pad_xz, b.max.y.max(upper_y_m) + head_y, b.max.z + pad_xz);
        }
        let center = b.center();
        let half_diag = b.extent().length() * 0.5;
        let req_r = (entry - center).length().max((exit - center).length()) + 0.5;
        let pitch = primary_view.map_or(DEFAULT_PITCH_DEG, |v| v.pitch_deg);
        (b, center, half_diag.max(req_r).max(INSET_MIN_FIT_RADIUS_M), pitch)
    };

    // Resolve cutaway viewing bearing (compass degrees the camera looks along).
    let view_bearing_deg = primary_view
        .and_then(|v| v.view_bearing_deg)
        .or_else(|| {
            if kind == ConnectorViewKind::Elevator {
                door_bearing_deg.or(entry_door_bearing_deg).map(|b| normalize_bearing_deg(b + 180.0))
            } else {
                primary_view.and_then(|v| v.travel_bearing_deg).or_else(|| horizontal_bearing_deg(entry, exit)).map(|tb| normalize_bearing_deg(tb - 90.0))
            }
        })
        .unwrap_or(INSET_DEFAULT_BEARING_DEG);

    let camera = InsetCamera {
        target,
        fit_radius_m,
        view_bearing_deg: normalize_bearing_deg(view_bearing_deg),
        pitch_deg: pitch_deg.clamp(INSET_MIN_PITCH_DEG, INSET_MAX_PITCH_DEG),
        fov_y_deg: INSET_FOV_Y_DEG,
    };

    let anchors = InsetAnchors { entry, exit, from_y_m, to_y_m, lower_y_m, upper_y_m, bounds, door_bearing_deg, entry_door_bearing_deg };

    // Compute intermediate pass-through floor rings strictly between `lower_y_m` and `upper_y_m`.
    let pass_through_rings = build_pass_through_rings(pkg, route, tr, kind, primary_view, assets, lower_y_m, upper_y_m);

    // Compute floor readiness for live 3D PiP vs card fallback.
    let from_floor = assets.floor_of_level(tr.from_level).or_else(|| assets.floor_at(from_y_m));
    let to_floor = assets.floor_of_level(tr.to_level).or_else(|| assets.floor_at(to_y_m));
    let (lower_floor, upper_floor) = if from_y_m <= to_y_m { (from_floor, to_floor) } else { (to_floor, from_floor) };
    let intermediate_floors: Vec<usize> = pass_through_rings.iter().filter_map(|r| r.floor_index).collect();
    let mut required_floors: Vec<usize> = Vec::new();
    for f in lower_floor.into_iter().chain(intermediate_floors.iter().copied()).chain(upper_floor) {
        if !required_floors.contains(&f) {
            required_floors.push(f);
        }
    }
    insertion_sort_by(&mut required_floors, |&a, &b| {
        let ya = assets.floors.get(a).map_or(0.0, |f| f.y);
        let yb = assets.floors.get(b).map_or(0.0, |f| f.y);
        ya.total_cmp(&yb).then_with(|| a.cmp(&b))
    });
    let missing_3d_floors: Vec<usize> = required_floors.iter().copied().filter(|&f| !is_floor_3d_ready(f)).collect();
    let circulation_3d_ready = assets.circulation_3d_ready;
    let ready_for_3d_pip = from_floor.is_some() && to_floor.is_some() && missing_3d_floors.is_empty() && circulation_3d_ready;

    let asset_id = primary_view
        .map(|v| v.asset_id.clone())
        .or_else(|| tr.asset_ids.first().cloned())
        .unwrap_or_else(|| format!("transition:{transition_index}:{}:{}", tr.from_level_id, tr.to_level_id));

    let key = TransitionKey {
        transition_index,
        asset_id,
        kind,
        direction: TransitionDirection::from(tr.direction),
        from_level_id: tr.from_level_id.clone(),
        to_level_id: tr.to_level_id.clone(),
    };

    Some(TransitionPlan {
        key,
        view_source,
        from_short_name: from_info.short_name.clone(),
        to_short_name: to_info.short_name.clone(),
        start_m: tr.start_m,
        end_m: tr.end_m,
        flight_count: tr.flight_count,
        camera,
        anchors,
        pass_through_rings,
        readiness: TransitionFloorReadiness {
            from_floor,
            to_floor,
            lower_floor,
            upper_floor,
            intermediate_floors,
            required_floors,
            missing_3d_floors,
            circulation_3d_ready,
            ready_for_3d_pip,
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn build_pass_through_rings(
    pkg: &LoadedPackage,
    route: &GuidedRoute,
    tr: &RouteTransition,
    kind: ConnectorViewKind,
    view: Option<&ConnectorView>,
    assets: &SceneAssets,
    lower_y_m: f32,
    upper_y_m: f32,
) -> Vec<PassThroughRing> {
    let levels = pkg.levels();
    let datum = pkg.manifest().anchor.elev_m;
    let level_y = |lvl| (levels.get(levels.canonical(lvl)).z_m - datum) as f32;
    let preferred_building = levels.get(tr.from_level).building_id.as_deref().or(levels.get(tr.to_level).building_id.as_deref());

    let (p_start, p_end) = (tr.point_range.0 as usize, (tr.point_range.1 as usize).min(route.points.len().saturating_sub(1)));
    let route_touches_floor = |floor_idx: usize| -> bool {
        if p_start > p_end || route.points.is_empty() {
            return false;
        }
        let f = &assets.floors[floor_idx];
        route.points[p_start..=p_end].iter().any(|pt| f.levels.contains(&pt.level))
    };

    let mut rings: Vec<PassThroughRing> = Vec::new();
    let mut visited_y: Vec<f32> = Vec::new();

    // Group `assets.floors` strictly between `lower_y_m` and `upper_y_m` by elevation (dedup multi-building siblings).
    for (idx, floor) in assets.floors.iter().enumerate() {
        if floor.y <= lower_y_m + LEVEL_EPS || floor.y >= upper_y_m - LEVEL_EPS {
            continue;
        }
        if visited_y.iter().any(|&y| (y - floor.y).abs() <= LEVEL_EPS) {
            continue;
        }
        visited_y.push(floor.y);

        // Among sibling floors at this elevation, prefer one referenced by `view.stops`,
        // then `tr.stop_levels`, then the departure/arrival building.
        let mut best_idx = idx;
        let mut best_score = 0u8;
        for (cand_idx, cand) in assets.floors.iter().enumerate() {
            if (cand.y - floor.y).abs() > LEVEL_EPS {
                continue;
            }
            let cand_info = levels.get(cand.level);
            let mut score = 1u8;
            if let Some(b) = preferred_building {
                if cand_info.building_id.as_deref() == Some(b) {
                    score = score.max(2);
                }
            }
            if tr.stop_levels.iter().any(|&sl| cand.levels.contains(&sl)) {
                score = score.max(3);
            }
            if view.is_some_and(|v| v.stops.iter().any(|s| cand.levels.iter().any(|&l| levels.get(l).level_id == s.level_id))) {
                score = score.max(4);
            }
            if score > best_score {
                best_score = score;
                best_idx = cand_idx;
            }
        }

        let chosen = &assets.floors[best_idx];
        let chosen_info = levels.get(chosen.level);
        let matched_stop = view.and_then(|v| {
            v.stops
                .iter()
                .find(|s| chosen.levels.iter().any(|&l| levels.get(l).level_id == s.level_id))
                .or_else(|| v.stops.iter().find(|s| (s.y_m - chosen.y).abs() <= LEVEL_EPS))
        });

        let stop_in_route = tr.stop_levels.iter().any(|&sl| {
            let sy = level_y(sl);
            (sy - chosen.y).abs() <= LEVEL_EPS && !levels.same_floor(sl, tr.from_level) && !levels.same_floor(sl, tr.to_level)
        });

        let is_stop = match kind {
            ConnectorViewKind::Elevator => {
                if let Some(v) = view {
                    if !v.stops.is_empty() {
                        matched_stop.is_some()
                    } else {
                        stop_in_route
                    }
                } else {
                    stop_in_route
                }
            }
            ConnectorViewKind::Escalator | ConnectorViewKind::Stairs | ConnectorViewKind::Ramp => stop_in_route || route_touches_floor(best_idx),
        };

        rings.push(PassThroughRing {
            level_id: matched_stop.map_or_else(|| chosen_info.level_id.clone(), |s| s.level_id.clone()),
            short_name: chosen.short_name.clone(),
            ordinal: chosen.ordinal,
            y_m: chosen.y,
            floor_index: Some(best_idx),
            is_stop,
            door_bearing_deg: matched_stop.and_then(|s| s.door_bearing_deg),
        });
    }

    // Include any intermediate stops from `view.stops` on levels without a FloorAsset.
    if let Some(v) = view {
        for stop in &v.stops {
            if stop.y_m <= lower_y_m + LEVEL_EPS || stop.y_m >= upper_y_m - LEVEL_EPS {
                continue;
            }
            if rings.iter().any(|r| (r.y_m - stop.y_m).abs() <= LEVEL_EPS) {
                continue;
            }
            let short_name =
                levels.index_of(&stop.level_id).map_or_else(|| format!("{}", stop.ordinal), |l| levels.get(levels.canonical(l)).short_name.clone());
            rings.push(PassThroughRing {
                level_id: stop.level_id.clone(),
                short_name,
                ordinal: stop.ordinal,
                y_m: stop.y_m,
                floor_index: None,
                is_stop: true,
                door_bearing_deg: stop.door_bearing_deg,
            });
        }
    }

    insertion_sort_by(&mut rings, |a, b| a.y_m.total_cmp(&b.y_m).then_with(|| a.ordinal.cmp(&b.ordinal)));
    rings
}

/// Plans every vertical transition on `route` in route order.
pub fn plan_all_transitions(
    pkg: &LoadedPackage,
    route: &GuidedRoute,
    views: &ConnectorViews,
    assets: &SceneAssets,
    is_floor_3d_ready: impl Fn(usize) -> bool,
) -> Vec<TransitionPlan> {
    (0..route.transitions.len()).filter_map(|i| plan_transition(pkg, route, i, views, assets, &is_floor_3d_ready)).collect()
}

/// Returns the index of the active or approaching vertical transition at route
/// distance `progress_m` within `lookahead_m`.
pub fn active_transition_index(route: &GuidedRoute, progress_m: f64, lookahead_m: f64) -> Option<usize> {
    let progress = if progress_m.is_finite() { progress_m.max(0.0) } else { 0.0 };
    let lookahead = if lookahead_m.is_finite() { lookahead_m.max(0.0) } else { f64::INFINITY };
    route.transitions.iter().position(|tr| tr.end_m >= progress - 1.0 && tr.start_m <= progress + lookahead)
}

/// Selects and plans the active or approaching vertical transition at route
/// distance `progress_m` within `lookahead_m`.
pub fn active_transition_plan(
    pkg: &LoadedPackage,
    route: &GuidedRoute,
    progress_m: f64,
    lookahead_m: f64,
    views: &ConnectorViews,
    assets: &SceneAssets,
    is_floor_3d_ready: impl Fn(usize) -> bool,
) -> Option<TransitionPlan> {
    let idx = active_transition_index(route, progress_m, lookahead_m)?;
    plan_transition_inner(pkg, route, idx, views, assets, &is_floor_3d_ready)
}
