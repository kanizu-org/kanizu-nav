//! The scene state machine and its per-frame output.
//!
//! [`Scene`] owns everything that changes while a station is on screen — the
//! camera, the active floor, cutaway vs ghost mode, the explosion factor, the
//! selection and the route — and turns it into a [`FrameSnapshot`]: plain,
//! immutable data with no GPU types in it.
//!
//! This is the ADR-03 Plan B boundary. `knz-render` (`wgpu`) consumes the
//! snapshot today; a native Metal or Filament backend would consume the same
//! snapshot, the same [`SceneAssets`] chunks and the same pick / label calls,
//! with nothing above this line rewritten.

use std::ops::Range;
use std::sync::Arc;

use knz_core::package::levels::LevelIdx;
use knz_core::package::poi::PoiIdx;

use crate::assets::SceneAssets;
use crate::camera::{Camera, CameraSnapshot, FrameOptions, ViewMode, Viewport};
use crate::labels::{
    project_labels_where, project_visible_labels_where, LabelAnchor, LabelKind, LabelOptions, LabelScratch, LabelSource, Occluder, VisibleLabel,
};
use crate::math::{vec3, Aabb, Frustum, Mat4, Vec3};
use crate::mesh::{IndexGroup, Layer, MeshChunk};
use crate::palette::LightRig;
use crate::props::CatalogId;
use crate::route::{build_ribbon, RibbonMesh, RibbonParams, RoutePath};

/// What happens to the floors above the active one in 3D.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CutawayMode {
    /// Removed entirely (the default: a floor is either there or it is not).
    #[default]
    Cutaway,
    /// Kept as a single translucent layer.
    Ghost,
}

/// Side of the square shadow map the sun frustum is snapped to, in texels.
/// Backends allocate their shadow target at this size.
pub const SHADOW_MAP_TEXELS: u32 = 2048;

/// Feature id meaning "nothing highlighted" in a [`DrawItem`].
pub const NO_HIGHLIGHT: u32 = u32::MAX;
/// `base_y` of geometry that takes no elevation AO.
pub const NO_BASE_Y: f32 = -1.0e9;

/// Exponential rate of floor fades, 1/s.
const FADE_RATE: f32 = 9.0;
/// Exponential rate of the explosion, 1/s.
const EXPLODE_RATE: f32 = 12.0;
const OPAQUE: f32 = 0.995;
const HIDDEN: f32 = 0.01;

/// One indexed draw: a range of one mesh chunk with its final transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawItem {
    /// Index into [`SceneAssets::meshes`].
    pub mesh: u32,
    pub first_index: u32,
    pub index_count: u32,
    /// Quantised position → exploded world space.
    pub model: Mat4,
    /// Inverse-transpose of `model`'s 3×3, for normals.
    pub normal_matrix: Mat4,
    /// `1` for opaque items; the ghost / fade alpha otherwise.
    pub opacity: f32,
    /// Exploded world `y` of the slab the geometry stands on ([`NO_BASE_Y`] for none).
    pub base_y: f32,
    /// Feature to tint as selected, or [`NO_HIGHLIGHT`].
    pub highlight_feature: u32,
}

/// One instanced draw: a contiguous run of one catalog entry's placements.
#[derive(Debug, Clone, PartialEq)]
pub struct PropDraw {
    pub catalog: CatalogId,
    /// Index into [`PropInstances::batches`](crate::props::PropInstances::batches).
    pub batch: usize,
    pub instances: Range<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloorState {
    Hidden,
    Opaque,
    /// Translucent: a ghosted upper floor, or a floor mid-fade.
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorFrame {
    pub state: FloorState,
    pub opacity: f32,
    /// World offset added to the floor's geometry by the explosion.
    pub y_offset: f32,
}

/// Sun shadow frustum for the frame, fitted around the camera focus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowFrame {
    pub view_proj: Mat4,
    /// World metres covered across the shadow map.
    pub extent_m: f32,
    /// World metres between the light's near and far planes (depth `0..1`).
    pub depth_range_m: f32,
    /// How much of the sun a shadow takes away: full in 3D, a soft hint in plan.
    pub strength: f32,
    /// `1` in plan, `0` in 3D: how far wall tops are inked in as plan poché.
    pub plan_ink: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundPlane {
    /// World `y` of the studio floor: just under the lowest floor on show.
    pub y: f32,
    /// Half-size of the quad to draw, centred on `center`.
    pub half_extent: f32,
    pub center: [f32; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct RouteFrame {
    pub mesh: Arc<RibbonMesh>,
    /// Bumped whenever `mesh` is rebuilt, so a backend re-uploads only then.
    pub generation: u64,
    /// Metres already walked; that part of the ribbon is drawn subdued.
    pub progress_m: f32,
    /// Linear RGB.
    pub color: [f32; 3],
    pub done_color: [f32; 3],
    pub casing_color: [f32; 3],
    /// Colour of the origin pin.
    pub origin_color: [f32; 3],
    /// Colour of the destination pin.
    pub destination_color: [f32; 3],
    /// Opacity of the occluded (x-ray) pass.
    pub xray_alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Highlight {
    pub floor: usize,
    pub feature: u32,
    /// Linear RGB tint.
    pub color: [f32; 3],
}

/// Everything one frame draws. No GPU types; cheap to clone or send.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSnapshot {
    pub camera: CameraSnapshot,
    pub mode: ViewMode,
    pub cutaway: CutawayMode,
    /// Current floor explosion factor (`1` = true scale).
    pub explode: f32,
    pub active_floor: usize,
    /// Seconds since the scene was created, for chevron flow.
    pub time_s: f32,
    /// Linear RGBA backdrop.
    pub clear_color: [f32; 4],
    pub light: LightRig,
    pub shadow: ShadowFrame,
    pub ground: GroundPlane,
    /// Parallel to [`SceneAssets::floors`].
    pub floors: Vec<FloorFrame>,
    /// Depth-tested, depth-writing massing, nearest floors first.
    pub opaque: Vec<DrawItem>,
    /// Single-layer translucent floors: depth prepass, then equal-depth blend.
    pub ghost: Vec<DrawItem>,
    /// Alpha-blended glass on opaque floors.
    pub glass: Vec<DrawItem>,
    /// Opaque massing inside the sun's frustum (a superset of what the camera sees).
    pub shadow_casters: Vec<DrawItem>,
    pub props: Vec<PropDraw>,
    pub route: Option<RouteFrame>,
    pub highlight: Option<Highlight>,
}

impl FrameSnapshot {
    /// Indexed draws the frame issues for massing (excluding the shadow pass).
    pub fn draw_item_count(&self) -> usize {
        self.opaque.len() + self.ghost.len() + self.glass.len()
    }

    pub fn triangle_count(&self) -> usize {
        let tris = |items: &[DrawItem]| items.iter().map(|d| d.index_count as usize / 3).sum::<usize>();
        tris(&self.opaque) + tris(&self.ghost) + tris(&self.glass) + self.route.as_ref().map_or(0, |r| r.mesh.triangle_count())
    }
}

/// A resolved tap: a unit polygon, a POI label, or both.
#[derive(Debug, Clone, PartialEq)]
pub struct PickResult {
    /// Index into [`SceneAssets::floors`].
    pub floor: usize,
    /// Canonical level of that storey.
    pub level: LevelIdx,
    /// The unit polygon the tap means. When a POI label was hit, the unit
    /// that POI names — `None` for a point POI — and never the polygon that
    /// merely lies under the finger; otherwise the polygon under the tap.
    pub feature: Option<u32>,
    /// The feature's stable id (`unit_id`).
    pub unit_id: Option<String>,
    /// The POI the tap means: the nearest visible POI label within reach,
    /// else the POI that names the unit under the tap.
    pub poi_id: Option<String>,
    /// Hit position in the exploded world the user is looking at.
    pub world: Vec3,
    /// Hit position in the package frame `(east, north, up)`, real metres.
    pub enu: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickOptions {
    /// A visible POI label this close to the tap is hit, in logical points
    /// (22 pt is half of a 44 pt touch target).
    pub hit_radius_pt: f32,
    /// How the labels on screen were decluttered: only a label that is drawn can be tapped.
    pub labels: LabelOptions,
}

impl Default for PickOptions {
    fn default() -> Self {
        Self { hit_radius_pt: 22.0, labels: LabelOptions::default() }
    }
}

/// Where the traveller is, in the package frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserPosition {
    /// `(east, north, up)` in real metres.
    pub enu: [f32; 3],
    pub level: Option<LevelIdx>,
    /// 1-sigma horizontal uncertainty.
    pub accuracy_m: f32,
    /// Compass heading: `0` is north, `90` east.
    pub heading_deg: Option<f32>,
}

/// The traveller's position projected for one frame: where the platform
/// draws its blue dot, accuracy disc and heading wedge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionAnchor {
    /// Points from the left edge.
    pub x: f32,
    /// Points from the top edge.
    pub y: f32,
    /// Normalised depth, for platform-side ordering.
    pub depth: f32,
    /// Radius of the accuracy disc at the anchor, in points.
    pub accuracy_radius_pt: f32,
    /// Heading on screen: radians clockwise from straight up.
    pub heading_screen_rad: Option<f32>,
    /// The storey the position is on, when it has a mesh.
    pub floor: Option<usize>,
    /// That storey is on show; false when it is cut away, ghosted or unknown.
    pub floor_shown: bool,
    /// Inside the viewport and the depth range.
    pub on_screen: bool,
}

#[derive(Debug, Clone, Copy)]
struct Fade {
    cur: f32,
    goal: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RibbonKey {
    mode: ViewMode,
    explode: u32,
    active_y: u32,
    max_visible_y: u32,
}

#[derive(Debug, Clone)]
pub struct Scene {
    assets: Arc<SceneAssets>,
    camera: Camera,
    viewport: Viewport,
    active: usize,
    cutaway: CutawayMode,
    explode: Fade,
    fades: Vec<Fade>,
    selected: Option<(usize, u32)>,
    route: Option<RoutePath>,
    route_progress_m: f32,
    ribbon: Option<(RibbonKey, Arc<RibbonMesh>)>,
    ribbon_generation: u64,
    time_s: f64,
    reduced_motion: bool,
}

impl Scene {
    /// Starts in plan view on the ground floor (ordinal 0, else the lowest),
    /// framed on the whole station. `width` × `height` are logical points at
    /// one pixel per point; [`set_viewport`](Self::set_viewport) says otherwise.
    pub fn new(assets: Arc<SceneAssets>, width: u32, height: u32) -> Self {
        let active = assets.floors.iter().position(|f| f.ordinal == 0).unwrap_or(0);
        let mut camera = Camera::new(width, height);
        camera.set_scene_bounds(&assets.bounds);
        let fades = vec![Fade { cur: 0.0, goal: 0.0 }; assets.floors.len()];
        let mut scene = Self {
            assets,
            camera,
            viewport: Viewport::new(width, height),
            active,
            cutaway: CutawayMode::Cutaway,
            explode: Fade { cur: 1.0, goal: 1.0 },
            fades,
            selected: None,
            route: None,
            route_progress_m: -1.0,
            ribbon: None,
            ribbon_generation: 0,
            time_s: 0.0,
            reduced_motion: false,
        };
        scene.apply_visibility_goals();
        scene.camera.set_focus_elevation(scene.active_y());
        scene.frame_station();
        scene.settle();
        scene
    }

    pub fn assets(&self) -> &Arc<SceneAssets> {
        &self.assets
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// Gesture access: orbit, pan, zoom.
    pub fn camera_mut(&mut self) -> &mut Camera {
        &mut self.camera
    }

    pub fn mode(&self) -> ViewMode {
        self.camera.mode()
    }

    pub fn active_floor(&self) -> usize {
        self.active
    }

    pub fn cutaway_mode(&self) -> CutawayMode {
        self.cutaway
    }

    pub fn explode(&self) -> f32 {
        self.explode.cur
    }

    fn active_y(&self) -> f32 {
        self.assets.floors.get(self.active).map_or(0.0, |f| f.y)
    }

    /// Snap animations instead of easing them (prefers-reduced-motion).
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
    }

    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Adopts a new size, density and padding. The view itself stays put:
    /// call [`frame_station`](Self::frame_station) or
    /// [`frame_route`](Self::frame_route) to fit it to the new free area. An
    /// invalid viewport (see [`Viewport::is_valid`]) changes nothing and
    /// returns false.
    pub fn set_viewport(&mut self, viewport: Viewport) -> bool {
        if !self.camera.set_viewport(viewport) {
            return false;
        }
        self.viewport = viewport;
        true
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.camera.set_mode(mode);
        self.apply_visibility_goals();
    }

    /// Makes a storey the active one. Returns false for an unknown index.
    pub fn set_active_floor(&mut self, floor: usize) -> bool {
        if floor >= self.assets.floors.len() {
            return false;
        }
        self.active = floor;
        self.camera.set_focus_elevation(self.active_y());
        self.apply_visibility_goals();
        true
    }

    /// Makes the storey a level renders on the active one.
    pub fn set_active_level(&mut self, level: LevelIdx) -> bool {
        match self.assets.floor_of_level(level) {
            Some(floor) => self.set_active_floor(floor),
            None => false,
        }
    }

    pub fn set_cutaway_mode(&mut self, mode: CutawayMode) {
        self.cutaway = mode;
        self.apply_visibility_goals();
    }

    /// Floor explosion: `1` is true scale, the UI offers up to `2.5`.
    pub fn set_explode(&mut self, factor: f32) {
        self.explode.goal = factor.clamp(1.0, 4.0);
    }

    /// Highlights a unit by its stable id. `None` clears; an unknown id clears and returns false.
    pub fn select_unit(&mut self, unit_id: Option<&str>) -> bool {
        self.selected = unit_id.and_then(|id| self.assets.find_unit(id));
        self.selected.is_some() == unit_id.is_some()
    }

    /// The highlighted unit, as `(floor, feature)`.
    pub fn selection(&self) -> Option<(usize, u32)> {
        self.selected
    }

    pub fn select_feature(&mut self, floor: usize, feature: u32) {
        self.selected = Some((floor, feature));
    }

    pub fn set_route(&mut self, route: Option<RoutePath>) {
        self.route = route;
        self.ribbon = None;
        self.route_progress_m = -1.0;
    }

    pub fn route(&self) -> Option<&RoutePath> {
        self.route.as_ref()
    }

    /// Metres walked so far (`< 0` shows the whole ribbon as pending).
    pub fn set_route_progress(&mut self, metres: f32) {
        self.route_progress_m = metres;
    }

    /// Frames the footprint of the station: the active floor in plan, every
    /// storey on show in 3D.
    pub fn frame_station(&mut self) {
        let b = self.assets.bounds;
        if b.is_empty() {
            return;
        }
        let top = self.active_y();
        let bottom = match self.camera.mode() {
            ViewMode::Plan2d => top,
            ViewMode::Oblique3d => self.assets.floors.iter().map(|f| f.y).fold(top, f32::min),
        };
        let mut corners = Vec::with_capacity(8);
        for y in [bottom, top] {
            corners.extend([vec3(b.min.x, y, b.min.z), vec3(b.max.x, y, b.min.z), vec3(b.min.x, y, b.max.z), vec3(b.max.x, y, b.max.z)]);
        }
        self.camera.frame_points(&corners, self.explode.goal, FrameOptions::default());
    }

    /// Frames the active route (all of its floors).
    pub fn frame_route(&mut self) {
        if let Some(route) = &self.route {
            let points: Vec<Vec3> = route.points.iter().map(|p| Vec3::from_enu(p.enu)).collect();
            self.camera.frame_points(&points, self.explode.goal, FrameOptions { min_span: Some(40.0), margin_pt: Some(72.0) });
        }
    }

    /// Switches to a POI's storey and centres it in the free area of the
    /// viewport, close enough to read its neighbours. False when the POI has
    /// no label source: hidden, unknown, or on a storey without a mesh.
    pub fn focus_poi(&mut self, poi: PoiIdx) -> bool {
        let Some(source) = self.assets.labels.iter().find(|s| s.kind == LabelKind::Poi(poi)).copied() else {
            return false;
        };
        self.set_active_floor(source.floor);
        self.camera.frame_points(&[source.position], self.explode.goal, FrameOptions { min_span: Some(60.0), margin_pt: None });
        true
    }

    /// Target opacity of every storey for the current mode and active floor.
    fn apply_visibility_goals(&mut self) {
        let active_y = self.active_y();
        let active_ordinal = self.assets.floors.get(self.active).map_or(0, |f| f.ordinal);
        let ghost = self.assets.palette.ghost_alpha;
        for (i, floor) in self.assets.floors.iter().enumerate() {
            let above = floor.y > active_y + crate::mesh::LEVEL_EPS;
            self.fades[i].goal = match self.camera.mode() {
                // A plan shows one storey: the active floor and its siblings in other buildings.
                ViewMode::Plan2d => f32::from(u8::from(i == self.active || floor.ordinal == active_ordinal)),
                // 3D cuts the building at the active floor, whatever the spread.
                ViewMode::Oblique3d if !above => 1.0,
                ViewMode::Oblique3d => match self.cutaway {
                    CutawayMode::Cutaway => 0.0,
                    CutawayMode::Ghost => ghost,
                },
            };
        }
    }

    /// True when the storey is (or is becoming) solid: pickable and labelled.
    pub fn is_floor_shown(&self, floor: usize) -> bool {
        self.fades.get(floor).is_some_and(|f| f.goal > 0.5)
    }

    /// Jumps every animation to its goal.
    pub fn settle(&mut self) {
        self.camera.snap();
        self.explode.cur = self.explode.goal;
        self.fades.iter_mut().for_each(|f| f.cur = f.goal);
    }

    /// True while the route chevrons flow: a route is set and motion is not reduced.
    pub fn route_flows(&self) -> bool {
        self.route.is_some() && !self.reduced_motion
    }

    /// Advances time. Returns true while anything is still animating. Under
    /// reduced motion nothing eases and the chevron clock stands still.
    pub fn tick(&mut self, dt: f32) -> bool {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        if self.reduced_motion {
            self.settle();
            return false;
        }
        self.time_s += f64::from(dt);
        let mut moving = self.camera.tick(dt);
        let approach = |fade: &mut Fade, rate: f32, eps: f32| -> bool {
            if fade.cur == fade.goal {
                return false;
            }
            fade.cur += (fade.goal - fade.cur) * (1.0 - (-dt * rate).exp());
            if (fade.goal - fade.cur).abs() < eps {
                fade.cur = fade.goal;
            }
            true
        };
        moving |= approach(&mut self.explode, EXPLODE_RATE, 0.0008);
        for fade in &mut self.fades {
            moving |= approach(fade, FADE_RATE, 0.004);
        }
        moving
    }

    fn floor_offset(&self, floor: usize) -> f32 {
        self.assets.floors[floor].y * (self.explode.cur - 1.0)
    }

    /// Highest storey that is on show: the plane the route is sliced at.
    fn max_visible_y(&self) -> f32 {
        self.assets.floors.iter().zip(&self.fades).filter(|(_, fade)| fade.goal > 0.5).map(|(f, _)| f.y).fold(f32::NEG_INFINITY, f32::max).max(self.active_y())
    }

    fn ribbon(&mut self) -> Option<Arc<RibbonMesh>> {
        let route = self.route.as_ref()?;
        let params = RibbonParams::new(self.camera.mode(), self.explode.cur, self.active_y(), self.max_visible_y());
        let key = RibbonKey {
            mode: params.mode,
            explode: params.explode.to_bits(),
            active_y: params.active_y.to_bits(),
            max_visible_y: params.max_visible_y.to_bits(),
        };
        match &self.ribbon {
            Some((cached, mesh)) if *cached == key => Some(mesh.clone()),
            _ => {
                let mesh = Arc::new(build_ribbon(route, &params));
                self.ribbon = Some((key, mesh.clone()));
                self.ribbon_generation += 1;
                Some(mesh)
            }
        }
    }

    /// Opacity of a circulation group: it fades with the storey it rises to.
    fn band_opacity(&self, group: &IndexGroup) -> f32 {
        let Some(band) = group.band else { return 1.0 };
        if band.hi_y == f32::NEG_INFINITY {
            return 1.0;
        }
        let fade = |y: f32| self.assets.floor_at(y).map(|i| self.fades[i].cur);
        let active_y = self.active_y();
        match self.camera.mode() {
            ViewMode::Oblique3d => fade(band.hi_y).unwrap_or(if band.visible_in_cutaway(active_y) { 1.0 } else { 0.0 }),
            // A plan keeps whatever touches the active floor, including the foot of a flight leaving it.
            ViewMode::Plan2d => match (fade(band.lo_y), fade(band.hi_y)) {
                (None, None) => f32::from(u8::from(band.touches(active_y))),
                (a, b) => a.unwrap_or(0.0).max(b.unwrap_or(0.0)),
            },
        }
    }

    /// Builds the frame. Rebuilds the route ribbon only when its inputs changed.
    pub fn snapshot(&mut self) -> FrameSnapshot {
        let ribbon = self.ribbon();
        let assets = &*self.assets;
        let palette = &assets.palette;
        let k = self.explode.cur;
        let camera = self.camera.snapshot(k);
        let frustum = Frustum::from_view_proj(&camera.view_proj);

        let floors: Vec<FloorFrame> = (0..assets.floors.len())
            .map(|i| {
                let opacity = self.fades[i].cur;
                let state = if opacity <= HIDDEN {
                    FloorState::Hidden
                } else if opacity >= OPAQUE {
                    FloorState::Opaque
                } else {
                    FloorState::Ghost
                };
                FloorFrame { state, opacity, y_offset: self.floor_offset(i) }
            })
            .collect();

        // Sun shadow frustum: follows the camera focus, snapped to whole texels so
        // shadows do not crawl while panning.
        let scene_extent = assets.bounds.extent();
        let scene_radius = if assets.bounds.is_empty() { 100.0 } else { (vec3(scene_extent.x, scene_extent.y * k, scene_extent.z).length() * 0.5).max(30.0) };
        let shadow_radius = (camera.rig.span * 1.15).clamp(60.0, scene_radius.max(60.0));
        let sun = Vec3::from(palette.light.sun_direction);
        // Everything within `reach` of the focus along the sun's axis can cast into view.
        let reach = scene_radius * 2.0 + shadow_radius;
        let light_view = Mat4::look_at_rh(sun * reach, Vec3::ZERO, vec3(0.0, 0.0, -1.0));
        let texel = shadow_radius * 2.0 / SHADOW_MAP_TEXELS as f32;
        let focus = light_view.transform_point(camera.target);
        let snapped = vec3((focus.x / texel).round() * texel, (focus.y / texel).round() * texel, focus.z);
        // Centre the orthographic volume on the focus: `reach` in front of it, `reach` behind.
        let recentre = Mat4::translation(vec3(-snapped.x, -snapped.y, -snapped.z - reach - 0.5));
        let light_proj = Mat4::orthographic_rh(shadow_radius, shadow_radius, 0.5, reach * 2.0 + 0.5) * recentre;
        let shadow = ShadowFrame {
            view_proj: light_proj * light_view,
            extent_m: shadow_radius * 2.0,
            depth_range_m: reach * 2.0,
            strength: 0.3 + 0.7 * camera.rig.lens.clamp(0.0, 1.0),
            plan_ink: 1.0 - camera.rig.lens.clamp(0.0, 1.0),
        };
        let light_frustum = Frustum::from_view_proj(&shadow.view_proj);

        let mut opaque = Vec::new();
        let mut ghost = Vec::new();
        let mut glass = Vec::new();
        let mut shadow_casters = Vec::new();
        let mut emit = |mesh: u32, chunk: &MeshChunk, explode: Mat4, bounds: Aabb, base_y: f32, highlight: u32, opacity_of: &dyn Fn(&IndexGroup) -> f32| {
            let in_view = frustum.intersects(&bounds);
            let in_light = light_frustum.intersects(&bounds);
            if !in_view && !in_light {
                return;
            }
            let model = explode * chunk.model;
            let normal_matrix = model.normal_matrix();
            // Merge neighbouring groups that end up in the same pass at the same opacity.
            let mut run: Option<(Layer, f32, u32, u32)> = None;
            let mut flush = |run: Option<(Layer, f32, u32, u32)>| {
                let Some((layer, opacity, first_index, index_count)) = run else { return };
                let item = DrawItem { mesh, first_index, index_count, model, normal_matrix, opacity, base_y, highlight_feature: highlight };
                match layer {
                    Layer::Opaque if opacity >= OPAQUE => {
                        if in_light {
                            shadow_casters.push(item);
                        }
                        if in_view {
                            opaque.push(DrawItem { opacity: 1.0, ..item });
                        }
                    }
                    Layer::Opaque if in_view => ghost.push(item),
                    // Glass on a ghosted floor would stack a second translucent layer: drop it.
                    Layer::Glass if in_view && opacity >= OPAQUE => glass.push(DrawItem { opacity: 1.0, ..item }),
                    _ => {}
                }
            };
            for group in &chunk.groups {
                let opacity = opacity_of(group);
                if opacity <= HIDDEN {
                    flush(run.take());
                    continue;
                }
                match &mut run {
                    Some((layer, o, start, count)) if *layer == group.layer && *o == opacity && *start + *count == group.start => *count += group.count,
                    _ => {
                        flush(run.take());
                        run = Some((group.layer, opacity, group.start, group.count));
                    }
                }
            }
            flush(run.take());
        };

        // Floors top-down: from above, the nearest slab draws first and culls what it covers.
        for i in (0..assets.floors.len()).rev() {
            let frame = floors[i];
            if frame.state == FloorState::Hidden {
                continue;
            }
            let floor = &assets.floors[i];
            let explode = Mat4::explode_y(1.0, frame.y_offset);
            let highlight = match self.selected {
                Some((f, feature)) if f == i => feature,
                _ => NO_HIGHLIGHT,
            };
            let opacity = frame.opacity;
            for mesh in floor.meshes.clone().chain(floor.context.iter().copied()) {
                let chunk = &assets.meshes[mesh as usize];
                let bounds = Aabb { min: chunk.bounds.min + vec3(0.0, frame.y_offset, 0.0), max: chunk.bounds.max + vec3(0.0, frame.y_offset, 0.0) };
                let is_floor_mesh = floor.meshes.contains(&mesh);
                emit(mesh, chunk, explode, bounds, floor.y * k, if is_floor_mesh { highlight } else { NO_HIGHLIGHT }, &|_| opacity);
            }
        }
        // Circulation stretches between its floors as they spread apart.
        let explode = Mat4::explode_y(k, 0.0);
        for mesh in assets.circulation.clone() {
            let chunk = &assets.meshes[mesh as usize];
            let bounds = Aabb {
                min: vec3(chunk.bounds.min.x, chunk.bounds.min.y * k, chunk.bounds.min.z),
                max: vec3(chunk.bounds.max.x, chunk.bounds.max.y * k, chunk.bounds.max.z),
            };
            let bounds = Aabb { min: bounds.min.min(bounds.max), max: bounds.max.max(bounds.min) };
            emit(mesh, chunk, explode, bounds, NO_BASE_Y, NO_HIGHLIGHT, &|group| self.band_opacity(group));
        }

        // Props: the storeys that are solid are contiguous in every batch.
        let shown = assets.floors.iter().zip(&floors).filter(|(_, frame)| frame.opacity > 0.5).map(|(f, _)| f.y);
        let (lo, hi) = shown.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), y| (lo.min(y), hi.max(y)));
        let props = assets
            .props
            .batches
            .iter()
            .enumerate()
            .filter_map(|(batch, b)| {
                let instances = b.range_between(lo, hi);
                (!instances.is_empty()).then_some(PropDraw { catalog: b.catalog, batch, instances })
            })
            .collect();

        let lowest = assets.floors.iter().zip(&floors).filter(|(_, frame)| frame.opacity > 0.5).map(|(f, _)| f.y * k).fold(f32::INFINITY, f32::min);
        let center = assets.bounds.center();
        let ground =
            GroundPlane { y: if lowest.is_finite() { lowest - 1.75 } else { -1.75 }, half_extent: scene_radius * 6.0 + 400.0, center: [center.x, center.z] };

        let backdrop = palette.backdrop.linear();
        FrameSnapshot {
            camera,
            mode: self.camera.mode(),
            cutaway: self.cutaway,
            explode: k,
            active_floor: self.active,
            time_s: self.time_s as f32,
            clear_color: [backdrop[0], backdrop[1], backdrop[2], 1.0],
            light: palette.light,
            shadow,
            ground,
            floors,
            opaque,
            ghost,
            glass,
            shadow_casters,
            props,
            route: ribbon.map(|mesh| RouteFrame {
                mesh,
                generation: self.ribbon_generation,
                progress_m: self.route_progress_m,
                color: palette.route.linear(),
                done_color: palette.route_done.linear(),
                casing_color: palette.route_casing.linear(),
                origin_color: palette.route_origin.linear(),
                destination_color: palette.route_destination.linear(),
                xray_alpha: palette.route_xray_alpha,
            }),
            highlight: self.selected.map(|(floor, feature)| Highlight { floor, feature, color: palette.selected.linear() }),
        }
    }

    /// Resolves a tap at `(px, py)`, in logical points, with the default
    /// [`PickOptions`]. See [`pick_with`](Self::pick_with).
    pub fn pick(&self, px: f32, py: f32) -> Option<PickResult> {
        self.pick_with(px, py, &PickOptions::default())
    }

    /// Resolves a tap at `(px, py)`, in logical points, against the storeys
    /// that are on show. Cut-away and ghosted floors are never hit.
    ///
    /// A visible POI label within reach of the tap wins: point POIs (exits,
    /// gates, lockers) have no polygon of their own. The result then names
    /// that POI's own unit, or none — a label reaches over its neighbours,
    /// and the concourse under a gate's label is not what was tapped.
    /// Otherwise the unit polygon under the tap answers, with the POI that
    /// names it.
    pub fn pick_with(&self, px: f32, py: f32, options: &PickOptions) -> Option<PickResult> {
        if !(px.is_finite() && py.is_finite()) {
            return None;
        }
        let camera = self.camera.snapshot(self.explode.cur);
        let ray = camera.screen_ray(px, py);
        let visible = (0..self.assets.floors.len()).filter(|&i| self.is_floor_shown(i)).map(|i| (i, self.floor_offset(i)));
        let unit = self.assets.pick.pick(&ray, visible).map(|hit| {
            let floor = &self.assets.floors[hit.floor];
            let world = ray.at(hit.t);
            PickResult {
                floor: hit.floor,
                level: floor.level,
                feature: Some(hit.feature),
                unit_id: floor.features.id(hit.feature).map(str::to_owned),
                poi_id: self.assets.unit_pois.get(&(hit.floor, hit.feature)).and_then(|&poi| self.assets.poi_ids.get(poi as usize)).cloned(),
                world,
                enu: [world.x, -world.z, world.y - self.floor_offset(hit.floor)],
            }
        });
        let Some((source, poi, poi_id)) = self.label_under(px, py, options) else { return unit };
        // The label's POI decides the unit, not the polygon the finger happens to be over.
        let own = self.assets.poi_units.get(poi as usize).copied().flatten();
        let (feature, unit_id) = match own {
            Some((floor, feature)) => (Some(feature), self.assets.floors[floor].features.id(feature).map(str::to_owned)),
            None => (None, None),
        };
        match unit {
            // The finger is on the label's storey: keep where it landed.
            Some(unit) if unit.floor == source.floor => Some(PickResult { feature, unit_id, poi_id: Some(poi_id), ..unit }),
            _ => {
                let floor = &self.assets.floors[source.floor];
                let p = source.position;
                Some(PickResult {
                    floor: source.floor,
                    level: floor.level,
                    feature,
                    unit_id,
                    poi_id: Some(poi_id),
                    world: p + vec3(0.0, self.floor_offset(source.floor), 0.0),
                    enu: [p.x, -p.z, p.y],
                })
            }
        }
    }

    /// The visible POI label nearest `(px, py)` within the hit radius: its source, its POI and the POI's id.
    fn label_under(&self, px: f32, py: f32, options: &PickOptions) -> Option<(LabelSource, PoiIdx, String)> {
        let (mut scratch, mut labels) = (LabelScratch::default(), Vec::new());
        self.visible_labels(&options.labels, &mut scratch, &mut labels);
        let reach = options.hit_radius_pt * options.hit_radius_pt;
        labels
            .iter()
            .filter_map(|label| {
                let source = self.assets.labels[label.source as usize];
                let LabelKind::Poi(poi) = source.kind else { return None };
                let d2 = (label.x - px).powi(2) + (label.y - py).powi(2);
                (d2 <= reach).then_some((d2, source, poi))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .and_then(|(_, source, poi)| Some((source, poi, self.assets.poi_ids.get(poi as usize)?.clone())))
    }

    /// Projects the traveller's position for the current view. `None` for a
    /// position that is not finite.
    pub fn project_position(&self, position: &UserPosition) -> Option<PositionAnchor> {
        let [east, north, up] = position.enu;
        if !(east.is_finite() && north.is_finite() && up.is_finite()) {
            return None;
        }
        let k = self.explode.cur;
        let camera = self.camera.snapshot(k);
        // Elevations spread with the storeys, as the circulation and the ribbon do.
        let world = |east: f32, north: f32| vec3(east, up * k, -north);
        let centre = camera.project(world(east, north));
        let [w, h] = camera.viewport;
        // One metre to the right on screen: the bearing's east and north components.
        let (sin_a, cos_a) = camera.rig.azimuth.sin_cos();
        let aside = camera.project(world(east + cos_a, north + sin_a));
        let pt_per_m = ((aside.x - centre.x).powi(2) + (aside.y - centre.y).powi(2)).sqrt();
        let accuracy_m = if position.accuracy_m.is_finite() { position.accuracy_m.max(0.0) } else { 0.0 };
        let heading_screen_rad = position.heading_deg.filter(|h| h.is_finite()).map(|heading| {
            let (sin_h, cos_h) = heading.to_radians().sin_cos();
            let ahead = camera.project(world(east + sin_h, north + cos_h));
            (ahead.x - centre.x).atan2(centre.y - ahead.y)
        });
        let floor = position.level.and_then(|level| self.assets.floor_of_level(level));
        Some(PositionAnchor {
            x: centre.x,
            y: centre.y,
            depth: centre.depth,
            accuracy_radius_pt: accuracy_m * pt_per_m,
            heading_screen_rad,
            floor,
            floor_shown: floor.is_some_and(|f| self.is_floor_shown(f)),
            on_screen: centre.in_depth_range && centre.x >= 0.0 && centre.x <= w && centre.y >= 0.0 && centre.y <= h,
        })
    }

    /// Label anchors for the current view; parallel to [`SceneAssets::labels`].
    /// Floor tags only appear in 3D, where storeys are stacked. A label under
    /// the slab of a solid storey above it comes back
    /// [`occluded`](LabelAnchor::occluded); cut-away and ghosted storeys hide nothing.
    pub fn labels(&self, options: &LabelOptions) -> Vec<LabelAnchor> {
        let camera = self.camera.snapshot(self.explode.cur);
        let k = self.explode.cur;
        let floors = &self.assets.floors;
        // Left out before the collision pass: a tag that is not drawn must not claim the corner it sits on.
        let floor_tags = self.camera.mode() == ViewMode::Oblique3d;
        project_labels_where(
            &self.assets.labels,
            &camera,
            |floor| self.is_floor_shown(floor).then(|| floors[floor].y * (k - 1.0)),
            &self.slabs(),
            options,
            |source| floor_tags || !matches!(source.kind, LabelKind::Floor(_)),
        )
    }

    /// The labels [`labels`](Self::labels) marks visible, and only those,
    /// into `out`: lowest tier first, then highest priority, so truncating
    /// `out` keeps the most important. `source` indexes
    /// [`SceneAssets::labels`]. This is the per-frame path: a station with
    /// thousands of POIs costs one projection each and returns the few dozen
    /// that are drawn.
    pub fn visible_labels(&self, options: &LabelOptions, scratch: &mut LabelScratch, out: &mut Vec<VisibleLabel>) {
        let camera = self.camera.snapshot(self.explode.cur);
        let k = self.explode.cur;
        let floors = &self.assets.floors;
        let floor_tags = self.camera.mode() == ViewMode::Oblique3d;
        project_visible_labels_where(
            &self.assets.labels,
            &camera,
            |floor| self.is_floor_shown(floor).then(|| floors[floor].y * (k - 1.0)),
            &self.slabs(),
            options,
            |source| floor_tags || !matches!(source.kind, LabelKind::Floor(_)),
            scratch,
            out,
        );
    }

    /// The slabs of the storeys on show, as label occluders.
    fn slabs(&self) -> Vec<Occluder<'_>> {
        let k = self.explode.cur;
        self.assets.floors.iter().enumerate().filter(|(i, _)| self.is_floor_shown(*i)).map(|(_, f)| Occluder { mask: &f.slab, y: f.y * k }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::FloorAsset;
    use crate::glb::FeatureTable;
    use crate::labels::{LabelSource, SlabMask};

    /// One 80 × 60 m storey with its floor tag at the south-west corner and a
    /// landmark POI at the very same spot.
    fn corner_scene() -> Scene {
        let bounds = Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 3.0, 30.0) };
        let corner = vec3(bounds.min.x, 0.0, bounds.max.z);
        let floor = FloorAsset {
            group: 0,
            level: 0,
            levels: vec![0],
            short_name: "1F".to_owned(),
            ordinal: 0,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds,
            slab: SlabMask::default(),
        };
        let labels = vec![
            LabelSource { kind: LabelKind::Poi(0), position: corner, floor: 0, tier: 0, priority: 1.0 },
            LabelSource { kind: LabelKind::Floor(0), position: corner, floor: 0, tier: 0, priority: 1.0e6 },
        ];
        Scene::new(Arc::new(SceneAssets { floors: vec![floor], labels, bounds, ..SceneAssets::default() }), 1280, 800)
    }

    #[test]
    fn plan_floor_tags_reserve_no_collision_box() {
        let mut scene = corner_scene();
        assert_eq!(scene.mode(), ViewMode::Plan2d);
        let anchors = scene.labels(&LabelOptions::default());
        let (poi, tag) = (anchors[0], anchors[1]);
        assert!((poi.x - tag.x).abs() < 0.01 && (poi.y - tag.y).abs() < 0.01, "both anchors sit on the corner");
        assert!(poi.x > 0.0 && poi.x < 1280.0 && poi.y > 0.0 && poi.y < 800.0, "{poi:?}");
        assert!(!tag.visible, "floor tags belong to the stacked 3D view");
        assert!(poi.visible, "a hidden floor tag must not suppress the POI label under it");
        // In 3D the tag is drawn, and out-prioritises the POI it shares a corner with.
        scene.set_mode(ViewMode::Oblique3d);
        scene.frame_station();
        scene.settle();
        let anchors = scene.labels(&LabelOptions::default());
        assert!(anchors[1].visible && !anchors[0].visible, "{anchors:?}");
    }
}
