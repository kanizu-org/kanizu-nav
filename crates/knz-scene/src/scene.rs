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

use knz_core::guidance::GuidedRoute;
use knz_core::package::levels::LevelIdx;
use knz_core::package::poi::PoiIdx;
use knz_core::package::LoadedPackage;

use crate::assets::SceneAssets;
use crate::blend::TiltBlend;
use crate::camera::{Camera, CameraSnapshot, FrameOptions, ViewMode, Viewport};
use crate::connector_views::{ConnectorViewKind, ConnectorViews};
use crate::labels::{
    project_labels_where, project_visible_labels_with_hulls, LabelAnchor, LabelKind, LabelOptions, LabelScratch, LabelSource, Marker, Occluder, ResultSet,
    VisibleLabel, MAX_MARKERS,
};
use crate::math::{vec3, Aabb, Frustum, Mat4, Vec3};
use crate::mesh::{IndexGroup, Layer, MeshChunk};
use crate::outdoor_props::OutdoorPropKind;
use crate::pip::{compute_cutback_plane, quantize_progress_m, PipCacheKey, PipConfig, PipFrame, PIP_BEACON_RADIUS_M, PIP_PROGRESS_STEP_M};
use crate::plan::{PlanFrame, PlanLandingGhost};
use crate::props::CatalogId;
use crate::route::{build_ribbon_where, RibbonMesh, RibbonParams, RoutePath, UPWARD_CLIP_HEIGHT_M};
use crate::theme::{LightRig, Theme};
use crate::thermal::ThermalTier;
use crate::transition::{self, TransitionPlan};

/// Which storeys the 3D view shows around the active one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CutawayMode {
    /// The default: the active storey alone, with its same-ordinal siblings
    /// in neighbouring buildings and the circulation touching it.
    #[default]
    SingleFloor,
    /// "All floors": the active storey on top of the storeys below it (at
    /// most [`STACK_WINDOW`] of them), receded by rank; the floors above are removed.
    Stack,
    /// [`Stack`](Self::Stack) with the floors above kept as one translucent layer.
    StackGhost,
    /// Route-focused stack: only the storeys touched by the active route (plus
    /// the active storey and touching connectors); falls back cleanly to
    /// [`SingleFloor`](Self::SingleFloor) when no route is active.
    RouteStack,
}

impl CutawayMode {
    /// The name `map.set_cutaway_mode` takes and `map.describe` reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SingleFloor => "single_floor",
            Self::Stack => "stack",
            Self::StackGhost => "stack_ghost",
            Self::RouteStack => "route_stack",
        }
    }

    /// Parses a mode name; `"cutaway"` and `"ghost"` are the names the stack modes had before.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "single_floor" => Some(Self::SingleFloor),
            "stack" | "cutaway" => Some(Self::Stack),
            "stack_ghost" | "ghost" => Some(Self::StackGhost),
            "route_stack" => Some(Self::RouteStack),
            _ => None,
        }
    }

    /// True for the modes that show more than the active storey.
    pub fn is_stack(self) -> bool {
        self != Self::SingleFloor
    }
}

/// Most storeys (distinct ordinals) a [`CutawayMode::Stack`] shows: the active one and four below.
pub const STACK_WINDOW: usize = 5;
/// Maximum elevation difference for wings with different floor numbers.
pub const SIBLING_ELEV_TOLERANCE_M: f32 = 1.5;
const SAME_ORDINAL_SPLIT_TOLERANCE_M: f32 = 3.5;

fn in_disjoint_buildings(a: &crate::assets::FloorAsset, b: &crate::assets::FloorAsset) -> bool {
    !a.buildings.is_empty() && !b.buildings.is_empty() && !a.buildings.iter().any(|building| b.buildings.contains(building))
}

/// Disjoint wings align within 1.5 m, or 3.5 m for split levels with the same ordinal.
/// Shared buildings keep mezzanines separate. Without building IDs, both the ordinal
/// and the tighter elevation tolerance must match.
pub fn floors_are_siblings(a: &crate::assets::FloorAsset, b: &crate::assets::FloorAsset) -> bool {
    let delta = (a.y - b.y).abs();
    if a.buildings.is_empty() || b.buildings.is_empty() {
        return a.ordinal == b.ordinal && delta <= SIBLING_ELEV_TOLERANCE_M;
    }
    let tolerance = if a.ordinal == b.ordinal { SAME_ORDINAL_SPLIT_TOLERANCE_M } else { SIBLING_ELEV_TOLERANCE_M };
    delta <= tolerance && in_disjoint_buildings(a, b)
}
/// The floor spread a new scene asks for: what "All floors" opens at.
pub const DEFAULT_EXPLODE: f32 = 1.4;
/// Spread bounds of [`explode_max`]: a tall stack is never spread wider than the first.
pub const EXPLODE_MAX_TALL: f32 = 1.15;
pub const EXPLODE_MAX_SHORT: f32 = 2.2;
/// Thickness of a storey's slab under its walking surface, in metres: the
/// band `mesh.wgsl` shades as plinth (sides) and soffit (underside).
pub const SLAB_THICKNESS_M: f32 = 0.4;
/// Recession of a storey `steps` ranks below the active one.
const RECEDE_BASE: f32 = 0.62;
pub const RECEDE_MAX: f32 = 0.82;
/// [`DrawItem::slab_y`] of geometry that belongs to no single storey.
pub const NO_SLAB: f32 = -1.0e6;

/// The widest spread that keeps `storeys` visible storeys on screen:
/// [`EXPLODE_MAX_SHORT`] for one, down to [`EXPLODE_MAX_TALL`] for a full
/// [`STACK_WINDOW`], linearly between.
pub fn explode_max(storeys: usize) -> f32 {
    let t = storeys.saturating_sub(1) as f32 / (STACK_WINDOW - 1) as f32;
    (EXPLODE_MAX_SHORT - (EXPLODE_MAX_SHORT - EXPLODE_MAX_TALL) * t).clamp(EXPLODE_MAX_TALL, EXPLODE_MAX_SHORT)
}

/// How far a storey `steps` ranks below the active one recedes:
/// `clamp(1 − 0.62^steps, 0, 0.82)`, so `0` for the active storey.
pub fn recession(steps: u32) -> f32 {
    (1.0 - RECEDE_BASE.powi(steps.min(16) as i32)).clamp(0.0, RECEDE_MAX)
}

/// Feature id meaning "nothing highlighted" in a [`DrawItem`].
pub const NO_HIGHLIGHT: u32 = u32::MAX;

/// Exponential rate of floor fades, 1/s.
const FADE_RATE: f32 = 9.0;
/// Exponential rate of progressive 3D floor load-in (`load_i`), 1/s.
const LOAD_EASE_RATE: f32 = 8.0;
/// Exponential rate of the explosion, 1/s.
const EXPLODE_RATE: f32 = 12.0;
const OPAQUE: f32 = 0.995;
const HIDDEN: f32 = 0.01;
/// The halo floats this far above the walking surface, under the ribbon.
const HALO_LIFT_M: f32 = 0.2;
/// Stack recession of the background streetscape in daylight: muted, its
/// greens and waters keeping a little colour.
pub const GROUND_RECEDE_LIGHT: f32 = 0.3;
/// The same on a dark canvas: veiled further towards the dark slate so the
/// daylight-baked streets sit under the backdrop without glare.
pub const GROUND_RECEDE_DARK: f32 = 0.45;
/// Fraction of the outdoor margin outside the station's `slab_bounds` where
/// soft radial distance haze begins dissolving into the backdrop (`0.65..1.0`).
pub const OUTDOOR_HAZE_INNER_RATIO: f32 = 0.65;
/// Minimum `building_rise` below which surrounding LOD1 buildings sit flush in
/// the 2D underlay and skip 3D rising draws.
const BUILDING_RISE_EPS: f32 = 0.001;
/// Alpha multiplier applied to stale/degraded GPU accuracy halos.
const STALE_HALO_ALPHA_SCALE: f32 = 0.65;
/// Distance (metres) before a vertical transition entry where the destination-floor landing ghost starts ramping in.
pub const LANDING_APPROACH_FAR_M: f32 = 25.0;
/// Distance (metres) before a vertical transition entry where the destination-floor landing ghost reaches full strength.
pub const LANDING_APPROACH_NEAR_M: f32 = 8.0;
/// Inner radial portal fade radius (metres) around the arrival landing anchor.
pub const LANDING_INNER_RADIUS_M: f32 = 18.0;
/// Outer radial portal fade radius (metres) around the arrival landing anchor (fades smoothly to 0).
pub const LANDING_OUTER_RADIUS_M: f32 = 26.0;
/// Post-landing dashed continuation route ribbon highlight length (metres).
pub const LANDING_CONTINUATION_M: f32 = 25.0;
/// Base 3D opacity of the localized destination-floor landing ghost at strength 1.0.
pub const LANDING_GHOST_OPACITY: f32 = 0.30;
/// Maximum active-floor X-Ray opacity dip when going DOWN (leaves ~0.40 alpha inside 12 m).
pub const LANDING_XRAY_DIP_MAX: f32 = 0.60;
/// Exponential ease rate (1/s) for smooth ~0.35–0.45 s landing ghost crossfades.
const LANDING_FADE_RATE: f32 = 10.5;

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
    /// Feature to tint as selected, or [`NO_HIGHLIGHT`].
    pub highlight_feature: u32,
    /// Stepped stack recession (`0` on the active storey, see [`recession`]).
    pub recede: f32,
    /// Railway context, tamed harder once receded past `0.5`.
    pub rail: bool,
    /// Exploded world `y` of the storey's walking surface, or [`NO_SLAB`].
    pub slab_y: f32,
}

/// One instanced draw: a contiguous run of one catalog entry's placements.
#[derive(Debug, Clone, PartialEq)]
pub struct PropDraw {
    pub catalog: CatalogId,
    /// Index into [`PropInstances::batches`](crate::props::PropInstances::batches).
    pub batch: usize,
    pub instances: Range<u32>,
    /// Recession of the storeys these instances stand on.
    pub recede: f32,
}

/// One instanced outdoor streetscape prop draw: all placements of one kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutdoorPropDraw {
    pub kind: OutdoorPropKind,
    /// Index into [`OutdoorProps::batches`](crate::outdoor_props::OutdoorProps::batches).
    pub batch: usize,
    pub instance_count: u32,
    /// `1.0` in settled 3D, `< 1.0` during 2D↔3D tilt crossfade.
    pub opacity: f32,
    /// Streetscape recession.
    pub recede: f32,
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
    /// Stepped stack recession, `0` on the active storey.
    pub recede: f32,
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
    /// Linear RGB of the outer rim between the core and casing.
    pub rim_color: [f32; 3],
    pub done_color: [f32; 3],
    pub casing_color: [f32; 3],
    /// Colour of the origin pin.
    pub origin_color: [f32; 3],
    /// Colour of the destination pin.
    pub destination_color: [f32; 3],
    /// Opacity of the occluded (x-ray) pass.
    pub xray_alpha: f32,
    /// Walked distance of the next maneuver, where the ribbon carries a
    /// directional arrowhead on the leg leaving it; negative for none.
    pub cue_along_m: f32,
    /// Walked distance at the `+1.8 m` upward-connector cutaway tip, where
    /// the ribbon carries a directional arrowhead; negative for none.
    pub upward_cut_along_m: f32,
}

/// The accuracy halo around the traveller, drawn on the floor by the backend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HaloFrame {
    /// Centre on the walking surface, in exploded world space: the raw
    /// estimate, which may sit off the snapped dot.
    pub center: Vec3,
    /// 1-sigma horizontal radius, metres.
    pub radius_m: f32,
    /// Opacity, `0..=1`.
    pub alpha: f32,
    /// Linear RGB: route blue when fresh, muted slate (`theme.ink3`) when stale.
    pub color: [f32; 3],
}

/// What [`Scene::set_position_halo`] draws: an estimate's uncertainty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionHalo {
    /// `(east, north, up)` in real metres: the raw estimate.
    pub enu: [f32; 3],
    pub level: Option<LevelIdx>,
    /// 1-sigma horizontal radius, metres.
    pub radius_m: f32,
    /// Opacity to ease to; see [`halo_alpha`](crate::nav_camera::halo_alpha).
    pub alpha: f32,
    /// True when the estimate is stale/degraded: tints muted slate (`theme.ink3`) with subdued alpha.
    pub stale: bool,
}

/// Dashed off-route tether connecting the raw position estimate to the matched route point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffRouteTether {
    /// Raw estimate `(east, north, up)` in real metres.
    pub raw_enu: [f32; 3],
    /// Matched route point `(east, north, up)` in real metres.
    pub matched_enu: [f32; 3],
    /// Storey level of the estimate.
    pub level: Option<LevelIdx>,
}

/// Minimum endpoint movement (metres) required to rebuild the off-route tether vertex slice.
const TETHER_REBUILD_EPS_M: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Highlight {
    pub floor: usize,
    pub feature: u32,
    /// Linear RGB tint.
    pub color: [f32; 3],
    /// How far the unit's albedo moves towards `color`.
    pub strength: f32,
}

/// One vertical transition along the active route, extracted once on route change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LandingTransition {
    pub from_floor: usize,
    pub to_floor: usize,
    /// World `(x, z)` = `(east, -north)` of the arrival landing on `to_floor`.
    pub landing_xz: [f32; 2],
    /// Cumulative route distance (metres) at transition entry (`start_m`).
    pub entry_m: f32,
    /// Cumulative route distance (metres) at transition exit (`end_m`).
    pub exit_m: f32,
    /// True when descending (`to_floor_y < from_floor_y`).
    pub going_down: bool,
}

/// Proximity-driven destination-floor portal ghost state (`PR-NAV-LandingGhost`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LandingGhostState {
    /// Destination storey index (`SceneAssets::floors`), locked while fading out.
    pub to_floor: Option<usize>,
    /// World `(x, z)` of the arrival landing on `to_floor`.
    pub landing_xz: [f32; 2],
    /// True when descending (`to_floor_y < active_floor_y`), enabling the soft X-Ray floor window.
    pub going_down: bool,
    /// Current eased visibility strength (`0.0..=1.0`).
    pub strength: f32,
    /// Target visibility strength (`0.0..=1.0`) from the proximity smoothstep ramp.
    pub target_strength: f32,
    /// Walked route metres where the post-landing dashed continuation begins (`exit_m`).
    pub continuation_start_m: f32,
    /// Walked route metres where the post-landing dashed continuation ends (`min(exit_m + 25.0, total_m)`).
    pub continuation_end_m: f32,
}

/// Per-frame destination-floor portal ghost parameters on [`FrameSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LandingGhostFrame {
    /// Destination storey index (`SceneAssets::floors`), or `None` when inactive.
    pub to_floor: Option<usize>,
    /// World `(x, z)` of the arrival landing anchor on `to_floor`.
    pub landing_xz: [f32; 2],
    /// Inner radial portal fade radius in metres (`18.0`).
    pub inner_radius_m: f32,
    /// Outer radial portal fade radius in metres (`26.0`; `<= 0.0` disables portal masking).
    pub outer_radius_m: f32,
    /// Eased portal ghost strength (`0.0..=1.0`; `0.0` when idle or `> 25 m` away).
    pub strength: f32,
    /// Active-floor soft X-Ray window dip (`0.0..=0.60` when going DOWN, `0.0` when going UP).
    pub xray_window_dip: f32,
    /// True when descending to a lower storey (`to_floor_y < active_floor_y`).
    pub going_down: bool,
    /// Walked route metres where the dashed continuation begins (`< 0.0` disables).
    pub continuation_start_m: f32,
    /// Walked route metres where the dashed continuation ends.
    pub continuation_end_m: f32,
}

impl Default for LandingGhostFrame {
    fn default() -> Self {
        Self {
            to_floor: None,
            landing_xz: [0.0, 0.0],
            inner_radius_m: 0.0,
            outer_radius_m: 0.0,
            strength: 0.0,
            xray_window_dip: 0.0,
            going_down: false,
            continuation_start_m: -1.0,
            continuation_end_m: -1.0,
        }
    }
}

/// Everything one frame draws. No GPU types; cheap to clone or send.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSnapshot {
    pub world: crate::world::WorldDraw,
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
    /// `0.0` for daylight baked albedos, `1.0` to apply `dark_remap` in `mesh.wgsl`.
    pub dark_remap: f32,
    /// `1` in plan, `0` in 3D: how far wall tops are inked in as plan poché.
    pub plan_ink: f32,
    /// Parallel to [`SceneAssets::floors`].
    pub floors: Vec<FloorFrame>,
    /// Depth-tested, depth-writing massing, nearest floors first.
    pub opaque: Vec<DrawItem>,
    /// Upward-leaving connectors clipped at head height (`clip_y`) via dedicated `fs_lit_clip`.
    pub opaque_clipped: Vec<DrawItem>,
    /// Exploded world `y` plane above which [`opaque_clipped`](Self::opaque_clipped) discards fragments.
    pub clip_y: f32,
    /// Single-layer translucent floors: depth prepass, then equal-depth blend.
    pub ghost: Vec<DrawItem>,
    /// Localized destination-floor landing ghost chunks (`PR-NAV-LandingGhost`):
    /// `fs_depth_portal` prepass + `Equal` `ghost_color` with radial `18 -> 26 m` fade.
    pub landing_ghost: Vec<DrawItem>,
    /// Active floor chunks routed through soft X-Ray `ActiveWindow` (`12 -> 18 m` dip)
    /// when approaching a Going DOWN vertical transition in 3D.
    pub landing_active: Vec<DrawItem>,
    /// Alpha-blended glass on opaque floors.
    pub glass: Vec<DrawItem>,
    /// Rising Apple Maps LOD1 surrounding neighbor & lateral host-wing buildings:
    /// Slot A depth prepass + `Equal`-depth sculpted blend (before `halo`/`route`/
    /// `ghost`/`glass`). Never in PiP or picking.
    pub buildings: Vec<DrawItem>,
    /// Elevated `host_building` upper tower crowns: Slot B frosted crystal
    /// vitrine (after `glass`, before `pip_quad`), explode-synchronized and
    /// strictly hidden in 2D / `SingleFloor` / `RouteStack` / Active Nav / Basement.
    pub host_buildings: Vec<DrawItem>,
    /// `0..=1` rising extrusion factor for [`buildings`](Self::buildings).
    pub building_rise: f32,
    /// `0..=1` delayed rising factor for [`host_buildings`](Self::host_buildings).
    pub host_crown_rise: f32,
    /// Foreground sightline protector 1: `[center_x, center_z, half_x, half_z]`
    /// of the visible station indoor AABB (locally clamped when zoomed in;
    /// `half <= 0` disables).
    pub bldg_protect_box: [f32; 4],
    /// Foreground sightline parameters: `[y_target, feather_m, clearance_m, nav_corridor_r_m]`.
    pub bldg_protect_params: [f32; 4],
    /// Foreground sightline protector 2: `[p0_x, p0_z, p1_x, p1_z]` (camera focus
    /// or Active Nav traveller -> +60 m ahead route corridor).
    pub bldg_corridor: [f32; 4],
    /// Outdoor radial distance haze box `[center_x, center_z, inner_hx, inner_hz]`.
    pub haze_box: [f32; 4],
    /// Outdoor radial distance haze outer half-extents `[outer_hx, outer_hz]`;
    /// `[0.0, 0.0]` disables outer haze.
    pub haze_outer_half: [f32; 2],
    pub props: Vec<PropDraw>,
    pub rail: crate::rail::RailDraw,
    /// Stylized outdoor streetscape props (`context/props.json`); only populated when `context_ground` is visible in 3D.
    pub outdoor_props: Vec<OutdoorPropDraw>,
    pub route: Option<RouteFrame>,
    pub highlight: Option<Highlight>,
    /// In plan view, the storeys drawn flat from IMDF in place of their meshes.
    pub plan: Option<PlanFrame>,
    /// The traveller's accuracy halo, while a trip draws one.
    pub halo: Option<HaloFrame>,
    /// Live 3D cutaway Picture-in-Picture pass & composite state (`PR-F19`).
    pub pip: PipFrame,
    /// Localized destination-floor portal ghost parameters (`PR-NAV-LandingGhost`).
    pub landing: LandingGhostFrame,
}

impl Default for FrameSnapshot {
    fn default() -> Self {
        Self {
            world: crate::world::WorldDraw::default(),
            camera: CameraSnapshot::default(),
            mode: ViewMode::Plan2d,
            cutaway: CutawayMode::SingleFloor,
            explode: 1.0,
            active_floor: 0,
            time_s: 0.0,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            light: Theme::STA_NAVI.light,
            dark_remap: 0.0,
            plan_ink: 0.0,
            floors: Vec::new(),
            opaque: Vec::new(),
            opaque_clipped: Vec::new(),
            clip_y: f32::INFINITY,
            ghost: Vec::new(),
            landing_ghost: Vec::new(),
            landing_active: Vec::new(),
            glass: Vec::new(),
            buildings: Vec::new(),
            host_buildings: Vec::new(),
            building_rise: 0.0,
            host_crown_rise: 0.0,
            bldg_protect_box: [0.0, 0.0, -1.0, -1.0],
            bldg_protect_params: [0.0; 4],
            bldg_corridor: [0.0; 4],
            haze_box: [0.0; 4],
            haze_outer_half: [0.0; 2],
            props: Vec::new(),
            rail: Default::default(),
            outdoor_props: Vec::new(),
            route: None,
            highlight: None,
            plan: None,
            halo: None,
            pip: PipFrame::default(),
            landing: LandingGhostFrame::default(),
        }
    }
}

impl FrameSnapshot {
    /// Indexed draws the frame issues for massing.
    pub fn draw_item_count(&self) -> usize {
        self.opaque.len()
            + self.opaque_clipped.len()
            + self.ghost.len()
            + self.landing_ghost.len()
            + self.landing_active.len()
            + self.glass.len()
            + self.buildings.len()
            + self.host_buildings.len()
    }

    pub fn triangle_count(&self) -> usize {
        let tris = |items: &[DrawItem]| items.iter().map(|d| d.index_count as usize / 3).sum::<usize>();
        tris(&self.opaque)
            + tris(&self.opaque_clipped)
            + tris(&self.ghost)
            + tris(&self.landing_ghost)
            + tris(&self.landing_active)
            + tris(&self.glass)
            + tris(&self.buildings)
            + tris(&self.host_buildings)
            + self.route.as_ref().map_or(0, |r| r.mesh.triangle_count())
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

/// The drawn label a tap lands on.
#[derive(Debug, Clone, PartialEq)]
enum LabelUnder {
    /// A POI's label: its source, its POI and the POI's id.
    Poi(LabelSource, PoiIdx, String),
    FloorTag,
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
    cutaway_mode: CutawayMode,
    single_floor: bool,
    include_off_floor: bool,
    explode: u32,
    active: usize,
    max_visible_y: u32,
    visible_hash: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PipRibbonKey {
    lower_y: u32,
    upper_y: u32,
}

#[derive(Debug, Clone)]
pub struct Scene {
    assets: Arc<SceneAssets>,
    theme: Theme,
    camera: Camera,
    viewport: Viewport,
    active: usize,
    cutaway: CutawayMode,
    /// The spread the user asked for; the scene eases to it clamped by [`explode_max`].
    explode_requested: f32,
    explode: Fade,
    fades: Vec<Fade>,
    /// Stepped stack recession per storey, eased like the fades.
    recedes: Vec<Fade>,
    /// True once a storey's Stage 2 3D geometry is resident on the GPU.
    floor_3d_ready: Vec<bool>,
    /// Progressive 3D load ease (`0.0..=1.0`) per storey: eases to `1.0` when 3D arrives.
    floor_load_i: Vec<f32>,
    selected: Option<(usize, u32)>,
    route: Option<RoutePath>,
    route_progress_m: f32,
    /// True during active turn-by-turn Trip mode (enables 60 m ahead route-ribbon keep-clear).
    trip_active: bool,
    /// Cached base route ribbon (without tether), rebuilt only when view/floor/explode changes.
    ribbon_base: Option<(RibbonKey, Arc<RibbonMesh>)>,
    /// Cached route ribbon handed to the renderer (equals `ribbon_base` when no tether is drawn).
    ribbon: Option<(RibbonKey, u64, Arc<RibbonMesh>)>,
    ribbon_generation: u64,
    /// Optional dashed off-route tether connecting raw estimate to matched route point.
    tether: Option<OffRouteTether>,
    /// Bumped only when `tether` toggles or either endpoint moves by `>= 0.25 m`.
    tether_version: u64,
    time_s: f64,
    /// Monotonic clock in seconds that advances on every `tick`, even under reduced motion:
    /// paces label fades and the PiP's 30 Hz redraw cap.
    label_clock_s: f64,
    reduced_motion: bool,
    thermal_tier: ThermalTier,
    markers: Vec<Marker>,
    rail: Option<crate::rail::RailFrame>,
    tracks: Vec<crate::rail::Track>,
    result_set: ResultSet,
    /// The last halo set, kept while it fades out.
    halo: Option<PositionHalo>,
    halo_alpha: Fade,
    /// See [`RouteFrame::cue_along_m`].
    route_cue_m: f32,
    /// True while active navigation reports the traveller inside an elevator transition.
    riding_elevator: bool,
    /// Host configuration for the live 3D cutaway PiP (`map.set_pip`).
    pip_config: PipConfig,
    /// Planned vertical transition currently shown in the PiP (recomputed on route/transition change).
    pip_plan: Option<TransitionPlan>,
    /// Cached 3D cutaway ribbon dedicated to the PiP pass (separate from main `self.ribbon`).
    pip_ribbon: Option<(PipRibbonKey, Arc<RibbonMesh>)>,
    pip_ribbon_generation: u64,
    /// Optional explicit traveller ENU position for the PiP 3D beacon.
    pip_traveller_enu: Option<[f32; 3]>,
    /// Vertical transitions extracted once per guided route for `PR-NAV-LandingGhost`.
    landing_transitions: Vec<LandingTransition>,
    /// Total length (metres) of the guided route backing [`landing_transitions`](Self::landing_transitions).
    landing_route_total_m: f32,
    /// Proximity-driven destination-floor portal ghost state machine.
    landing_ghost: LandingGhostState,
}

/// Why [`Scene::set_markers`] turned a set of markers down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerError {
    /// More than [`MAX_MARKERS`].
    TooMany(usize),
    /// Two markers share this id.
    DuplicateId(u32),
    /// The marker with this id names a storey the scene does not have.
    UnknownFloor(u32),
    /// The marker with this id has a position or priority that is not finite.
    NotFinite(u32),
}

impl std::fmt::Display for MarkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooMany(n) => write!(f, "{n} markers; the limit is {MAX_MARKERS}"),
            Self::DuplicateId(id) => write!(f, "marker id {id} is given twice"),
            Self::UnknownFloor(id) => write!(f, "marker {id} is on a storey this station does not have"),
            Self::NotFinite(id) => write!(f, "marker {id} has a position or priority that is not finite"),
        }
    }
}

impl std::error::Error for MarkerError {}

impl Scene {
    /// Starts in plan view on the ground floor (ordinal 0, else the lowest),
    /// framed on the whole station. `width` × `height` are logical points at
    /// one pixel per point; [`set_viewport`](Self::set_viewport) says otherwise.
    pub fn new(assets: Arc<SceneAssets>, width: u32, height: u32) -> Self {
        Self::with_camera(assets, Camera::new(width, height), Viewport::new(width, height))
    }

    /// A camera and a background, without a station or placeholder storey.
    pub fn empty(width: u32, height: u32) -> Self {
        Self::new(Arc::default(), width, height)
    }

    /// Frame fresh station assets with the map's existing camera and display settings.
    pub fn mount_station(&mut self, assets: Arc<SceneAssets>) {
        let mut scene = Self::with_camera(assets, self.camera.clone(), self.viewport);
        scene.theme = self.theme;
        scene.reduced_motion = self.reduced_motion;
        scene.thermal_tier = self.thermal_tier;
        *self = scene;
    }

    /// Discard all station-local state, including cached route and PiP geometry.
    pub fn unmount_station(&mut self) {
        self.mount_station(Arc::default());
    }

    fn with_camera(assets: Arc<SceneAssets>, mut camera: Camera, viewport: Viewport) -> Self {
        let active = assets.floors.iter().position(|f| f.ordinal == 0).unwrap_or(0);
        camera.set_scene_bounds(&assets.bounds);
        let fades = vec![Fade { cur: 0.0, goal: 0.0 }; assets.floors.len()];
        let floor_3d_ready: Vec<bool> = assets.floors.iter().map(|f| !f.meshes.is_empty()).collect();
        let floor_load_i: Vec<f32> = floor_3d_ready.iter().map(|&r| if r { 1.0 } else { 0.0 }).collect();
        let mut scene = Self {
            assets,
            theme: Theme::default(),
            camera,
            viewport,
            active,
            cutaway: CutawayMode::SingleFloor,
            explode_requested: DEFAULT_EXPLODE,
            explode: Fade { cur: 1.0, goal: 1.0 },
            recedes: fades.clone(),
            fades,
            floor_3d_ready,
            floor_load_i,
            selected: None,
            route: None,
            route_progress_m: -1.0,
            trip_active: false,
            ribbon_base: None,
            ribbon: None,
            ribbon_generation: 0,
            tether: None,
            tether_version: 0,
            time_s: 0.0,
            label_clock_s: 0.0,
            reduced_motion: false,
            thermal_tier: ThermalTier::Nominal,
            markers: Vec::new(),
            rail: None,
            tracks: Vec::new(),
            result_set: ResultSet::default(),
            halo: None,
            halo_alpha: Fade { cur: 0.0, goal: 0.0 },
            route_cue_m: -1.0,
            riding_elevator: false,
            pip_config: PipConfig::default(),
            pip_plan: None,
            pip_ribbon: None,
            pip_ribbon_generation: 0,
            pip_traveller_enu: None,
            landing_transitions: Vec::new(),
            landing_route_total_m: 0.0,
            landing_ghost: LandingGhostState::default(),
        };
        if !scene.assets.floors.is_empty() {
            scene.apply_visibility_goals();
            scene.camera.set_focus_elevation(scene.active_y());
            scene.frame_station();
            scene.settle();
        }
        scene
    }

    pub fn assets(&self) -> &Arc<SceneAssets> {
        &self.assets
    }

    /// Mutable access to this scene's assets for progressive Stage 1 / Stage 2
    /// updates (zero-copy when this scene owns the sole `Arc`).
    pub fn assets_mut(&mut self) -> &mut SceneAssets {
        Arc::make_mut(&mut self.assets)
    }

    /// Updates the camera's scene bounds after Stage 1 or Stage 2 expands them.
    pub fn refresh_camera_bounds(&mut self) {
        self.camera.set_scene_bounds(&self.assets.bounds);
    }

    /// Marks `floor`'s Stage 2 3D geometry as resident on the GPU and begins
    /// its `load_i` ease (`0.0 -> 1.0`, or immediate `1.0` under reduced motion).
    pub fn mark_floor_3d_ready(&mut self, floor: usize) {
        if let Some(ready) = self.floor_3d_ready.get_mut(floor) {
            *ready = true;
        }
        if let Some(load_i) = self.floor_load_i.get_mut(floor) {
            if self.reduced_motion {
                *load_i = 1.0;
            }
        }
    }

    /// Marks `floor`'s 3D geometry as evicted (low-RAM / iOS Safari LRU cap):
    /// falls back cleanly to its 2D plan until re-uploaded.
    pub fn mark_floor_3d_evicted(&mut self, floor: usize) {
        if let Some(ready) = self.floor_3d_ready.get_mut(floor) {
            *ready = false;
        }
        if let Some(load_i) = self.floor_load_i.get_mut(floor) {
            *load_i = 0.0;
        }
    }

    /// True once `floor`'s 3D geometry is resident on the GPU.
    pub fn is_floor_3d_ready(&self, floor: usize) -> bool {
        self.floor_3d_ready.get(floor).copied().unwrap_or(false)
    }

    /// Progressive 3D load ease (`0.0..=1.0`) for `floor`.
    pub fn floor_load_i(&self, floor: usize) -> f32 {
        self.floor_load_i.get(floor).copied().unwrap_or(0.0)
    }

    /// Progressive 3D load ease (`0.0..=1.0`) for the active storey.
    pub fn active_load_i(&self) -> f32 {
        self.floor_load_i(self.active)
    }

    /// Number of storeys whose 3D meshes are currently resident on the GPU.
    pub fn ready_3d_floors_count(&self) -> usize {
        self.floor_3d_ready.iter().filter(|&&r| r).count()
    }

    /// Bitmask of storeys (`i < 32`) whose 3D meshes are resident on the GPU.
    pub fn ready_3d_floors_mask(&self) -> u32 {
        let mut mask = 0u32;
        for (i, &ready) in self.floor_3d_ready.iter().take(32).enumerate() {
            if ready {
                mask |= 1u32 << i;
            }
        }
        mask
    }

    /// True once station circulation 3D meshes are resident (or the package has none).
    pub fn is_circulation_3d_ready(&self) -> bool {
        self.assets.circulation_3d_ready
    }

    /// Indexed cutaway connector views loaded with this scene's assets.
    pub fn connector_views(&self) -> &ConnectorViews {
        &self.assets.connector_views
    }

    /// Builds a deterministic 3D cutaway [`TransitionPlan`] for `route.transitions[transition_index]`,
    /// incorporating this scene's loaded [`ConnectorViews`] and live floor 3D readiness.
    pub fn plan_transition(&self, pkg: &LoadedPackage, route: &GuidedRoute, transition_index: usize) -> Option<TransitionPlan> {
        transition::plan_transition(pkg, route, transition_index, &self.assets.connector_views, &self.assets, |floor| self.is_floor_3d_ready(floor))
    }

    /// Builds a [`TransitionPlan`] for every vertical transition on `route`, in route order.
    pub fn plan_all_transitions(&self, pkg: &LoadedPackage, route: &GuidedRoute) -> Vec<TransitionPlan> {
        transition::plan_all_transitions(pkg, route, &self.assets.connector_views, &self.assets, |floor| self.is_floor_3d_ready(floor))
    }

    /// Returns the index of the active or approaching vertical transition on `route`
    /// for the scene's current `route_progress_m` within `lookahead_m`.
    pub fn active_transition_index(&self, route: &GuidedRoute, lookahead_m: f64) -> Option<usize> {
        let progress = f64::from(self.route_progress_m.max(0.0));
        transition::active_transition_index(route, progress, lookahead_m)
    }

    /// Plans the active or approaching vertical transition on `route` for the
    /// scene's current `route_progress_m` (clamped to `>= 0`) within `lookahead_m`.
    pub fn active_transition_plan(&self, pkg: &LoadedPackage, route: &GuidedRoute, lookahead_m: f64) -> Option<TransitionPlan> {
        let progress = f64::from(self.route_progress_m.max(0.0));
        self.active_transition_plan_at(pkg, route, progress, lookahead_m)
    }

    /// Plans the active or approaching vertical transition on `route` at explicit
    /// walked distance `progress_m` within `lookahead_m`.
    pub fn active_transition_plan_at(&self, pkg: &LoadedPackage, route: &GuidedRoute, progress_m: f64, lookahead_m: f64) -> Option<TransitionPlan> {
        transition::active_transition_plan(pkg, route, progress_m, lookahead_m, &self.assets.connector_views, &self.assets, |floor| {
            self.is_floor_3d_ready(floor)
        })
    }

    /// Configures the live 3D cutaway PiP (`map.set_pip`).
    pub fn set_pip_config(&mut self, config: PipConfig) {
        self.pip_config = config;
    }

    /// Current live 3D cutaway PiP configuration.
    pub fn pip_config(&self) -> PipConfig {
        self.pip_config
    }

    /// Sets the planned vertical transition rendered in the live 3D cutaway PiP.
    pub fn set_pip_plan(&mut self, plan: Option<TransitionPlan>) {
        self.pip_plan = plan;
    }

    /// Currently active cutaway PiP transition plan, if any.
    pub fn pip_plan(&self) -> Option<&TransitionPlan> {
        self.pip_plan.as_ref()
    }

    /// Updates the traveller's ENU position for the PiP 3D beacon.
    pub fn set_pip_traveller_enu(&mut self, enu: Option<[f32; 3]>) {
        self.pip_traveller_enu = enu.filter(|p| p.iter().all(|v| v.is_finite()));
    }

    /// Extracts vertical transitions from `guided` for `PR-NAV-LandingGhost` (reuses `Vec` capacity).
    pub fn set_guided_transitions(&mut self, guided: Option<&GuidedRoute>) {
        self.landing_transitions.clear();
        self.landing_route_total_m = 0.0;
        if let Some(guided) = guided {
            let total_m = guided.summary.distance_m as f32;
            self.landing_route_total_m = if total_m.is_finite() && total_m > 0.0 { total_m } else { self.route.as_ref().map_or(0.0, |r| r.length_m) };
            let assets = &*self.assets;
            for tr in &guided.transitions {
                if ConnectorViewKind::from_core(tr.kind).is_none() {
                    continue;
                }
                let p_start = (tr.point_range.0 as usize).min(guided.points.len().saturating_sub(1));
                let p_end = (tr.point_range.1 as usize).min(guided.points.len().saturating_sub(1));
                let from_floor = assets.floor_of_level(tr.from_level).or_else(|| guided.points.get(p_start).and_then(|p| assets.floor_at(p.xyz[2])));
                let to_floor = assets.floor_of_level(tr.to_level).or_else(|| guided.points.get(p_end).and_then(|p| assets.floor_at(p.xyz[2])));
                let (Some(from_floor), Some(to_floor)) = (from_floor, to_floor) else { continue };
                if from_floor == to_floor {
                    continue;
                }
                let from_y = assets.floors[from_floor].y;
                let to_y = assets.floors[to_floor].y;
                if (from_y - to_y).abs() <= crate::mesh::LEVEL_EPS {
                    continue;
                }
                let landing_enu = guided.points.get(p_end).map_or([0.0; 3], |p| p.xyz);
                self.landing_transitions.push(LandingTransition {
                    from_floor,
                    to_floor,
                    landing_xz: [landing_enu[0], -landing_enu[1]],
                    entry_m: tr.start_m as f32,
                    exit_m: tr.end_m as f32,
                    going_down: to_y < from_y,
                });
            }
        }
        self.update_landing_ghost_goal();
    }

    /// Sets vertical transition candidates directly (for synthetic / headless render tests).
    pub fn set_landing_transitions(&mut self, transitions: &[LandingTransition], route_total_m: f32) {
        self.landing_transitions.clear();
        self.landing_transitions.extend_from_slice(transitions);
        self.landing_route_total_m = if route_total_m.is_finite() { route_total_m.max(0.0) } else { 0.0 };
        self.update_landing_ghost_goal();
    }

    /// Current destination-floor landing ghost state.
    pub fn landing_ghost_state(&self) -> LandingGhostState {
        self.landing_ghost
    }

    /// Destination storey index currently targeted or rendered by the landing ghost (for LRU reload synergy).
    pub fn landing_ghost_floor(&self) -> Option<usize> {
        let lg = self.landing_ghost;
        (lg.strength > HIDDEN || lg.target_strength > HIDDEN).then_some(lg.to_floor).flatten()
    }

    /// Recomputes `landing_ghost.target_strength` and anchor from active nav, progress, and active floor.
    fn update_landing_ghost_goal(&mut self) {
        if !self.trip_active || self.route.is_none() || !self.route_progress_m.is_finite() || self.route_progress_m < 0.0 {
            self.landing_ghost.target_strength = 0.0;
            return;
        }
        let progress = self.route_progress_m;
        let active = self.active;
        let active_y = self.active_y();
        let chosen = self.landing_transitions.iter().copied().find(|tr| {
            if tr.to_floor >= self.assets.floors.len() || self.is_sibling_floor(tr.to_floor, active) {
                return false;
            }
            if tr.exit_m < progress - 1.0 {
                return false;
            }
            let from_active = self.is_sibling_floor(tr.from_floor, active);
            let traversing = progress >= tr.entry_m - 1.0 && progress <= tr.exit_m + 1.0;
            from_active || traversing
        });
        let Some(tr) = chosen else {
            self.landing_ghost.target_strength = 0.0;
            return;
        };
        let dist_to_entry = (tr.entry_m - progress).max(0.0);
        let target = if dist_to_entry >= LANDING_APPROACH_FAR_M {
            0.0
        } else if dist_to_entry <= LANDING_APPROACH_NEAR_M {
            1.0
        } else {
            let t = ((LANDING_APPROACH_FAR_M - dist_to_entry) / (LANDING_APPROACH_FAR_M - LANDING_APPROACH_NEAR_M)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        if target > 0.0 {
            let total_m = self.landing_route_total_m.max(self.route.as_ref().map_or(0.0, |r| r.length_m)).max(tr.exit_m);
            let to_y = self.assets.floors[tr.to_floor].y;
            if self.landing_ghost.to_floor != Some(tr.to_floor) {
                self.landing_ghost.strength = 0.0;
            }
            self.landing_ghost.to_floor = Some(tr.to_floor);
            self.landing_ghost.landing_xz = tr.landing_xz;
            self.landing_ghost.going_down = to_y < active_y;
            self.landing_ghost.continuation_start_m = tr.exit_m;
            self.landing_ghost.continuation_end_m = (tr.exit_m + LANDING_CONTINUATION_M).min(total_m);
            self.landing_ghost.target_strength = target;
        } else {
            self.landing_ghost.target_strength = 0.0;
        }
    }

    /// Live readiness check for `plan`: true once every required floor and station
    /// circulation 3D geometry are resident on the GPU.
    pub fn is_pip_plan_ready(&self, plan: &TransitionPlan) -> bool {
        plan.readiness.from_floor.is_some()
            && plan.readiness.to_floor.is_some()
            && self.assets.circulation_3d_ready
            && plan.readiness.required_floors.iter().all(|&f| self.is_floor_3d_ready(f))
    }

    /// The colours and light the frame is drawn with.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Draws every following frame with `theme`.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.apply_visibility_goals();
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

    /// The spread drawn this frame (`1` = true scale).
    pub fn explode(&self) -> f32 {
        self.explode.cur
    }

    /// The spread the user asked for, kept as given while the view clamps it.
    pub fn explode_requested(&self) -> f32 {
        self.explode_requested
    }

    /// The widest spread the current view allows: [`explode_max`] of the
    /// storeys a stack shows, `1` while a single floor is shown in 3D.
    pub fn explode_limit(&self) -> f32 {
        if self.single_floor_3d() {
            1.0
        } else {
            explode_max(self.visible_storeys())
        }
    }

    fn route_touches_floor(&self, floor: usize) -> bool {
        route_touches_floor_in(&self.assets, self.route.as_ref(), floor)
    }

    /// True when the label source at `source_idx` is a floor tag on a storey
    /// the active route passes through.
    pub fn is_route_floor(&self, source_idx: usize) -> bool {
        use crate::labels::LabelKind;
        self.route.is_some() && self.assets.labels.get(source_idx).is_some_and(|s| matches!(s.kind, LabelKind::Floor(f) if self.route_touches_floor(f)))
    }

    fn has_route_floors(&self) -> bool {
        (0..self.assets.floors.len()).any(|i| self.route_touches_floor(i))
    }

    fn single_floor_3d(&self) -> bool {
        self.cutaway == CutawayMode::SingleFloor || (self.cutaway == CutawayMode::RouteStack && !self.has_route_floors())
    }

    fn is_sibling_floor(&self, a: usize, b: usize) -> bool {
        if a == b {
            return true;
        }
        match (self.assets.floors.get(a), self.assets.floors.get(b)) {
            (Some(fa), Some(fb)) => floors_are_siblings(fa, fb),
            _ => false,
        }
    }

    /// Distinct storeys among the floors on show (at least one).
    fn visible_storeys(&self) -> usize {
        let floors = &self.assets.floors;
        let shown = |i: usize| self.fades[i].goal > 0.5;
        // Bottom-up, so sibling wings aligned in elevation are counted once.
        (0..floors.len()).filter(|&i| shown(i) && !(0..i).any(|j| shown(j) && floors_are_siblings(&floors[j], &floors[i]))).count().max(1)
    }

    fn apply_explode_goal(&mut self) {
        self.explode.goal = self.explode_requested.clamp(1.0, self.explode_limit());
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

    /// Sets the OS thermal ladder tier (never toggles MSAA; governs chevrons,
    /// PiP cadence, and non-essential animations).
    pub fn set_thermal_tier(&mut self, tier: ThermalTier) {
        self.thermal_tier = tier;
        if tier.pause_non_essential_animations() {
            self.halo_alpha.cur = self.halo_alpha.goal;
            self.landing_ghost.strength = self.landing_ghost.target_strength;
            if self.landing_ghost.strength <= HIDDEN {
                self.landing_ghost.strength = 0.0;
                self.landing_ghost.to_floor = None;
            }
            for (load_i, &ready) in self.floor_load_i.iter_mut().zip(&self.floor_3d_ready) {
                *load_i = if ready { 1.0 } else { 0.0 };
            }
        }
    }

    pub fn thermal_tier(&self) -> ThermalTier {
        self.thermal_tier
    }

    pub fn set_rail_frame(&mut self, f: Option<crate::rail::RailFrame>) -> bool {
        if self.rail.as_ref().zip(f.as_ref()).is_some_and(|(a, b)| a.cars == b.cars && a.animating == b.animating) || (self.rail.is_none() && f.is_none()) {
            return false;
        }
        if f.is_none() {
            self.tracks.clear();
        }
        self.rail = f;
        true
    }

    pub fn set_occupied_tracks(&mut self, tracks: Vec<crate::rail::Track>) {
        self.tracks = tracks;
    }

    /// True while floor fades, recession, explode spread, halo alpha, landing ghost,
    /// or progressive 3D load ease are still animating (independent of camera follow glide).
    pub fn has_non_camera_animation(&self) -> bool {
        self.rail.as_ref().is_some_and(|r| r.animating)
            || self.explode.cur != self.explode.goal
            || self.halo_alpha.cur != self.halo_alpha.goal
            || self.landing_ghost.strength != self.landing_ghost.target_strength
            || self.fades.iter().any(|f| f.cur != f.goal)
            || self.recedes.iter().any(|r| r.cur != r.goal)
            || self.floor_load_i.iter().zip(&self.floor_3d_ready).any(|(&load_i, &ready)| ready && load_i < 1.0)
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

    /// Direct-manipulation gesture forwarded to the camera, keeping floor
    /// visibility synced when a tilt crosses between 2D and 3D.
    #[allow(clippy::too_many_arguments)]
    pub fn gesture(&mut self, cx: f32, cy: f32, pan_dx: f32, pan_dy: f32, zoom: f32, d_azimuth: f32, d_tilt: f32) {
        let before = self.camera.mode();
        self.camera.gesture(cx, cy, pan_dx, pan_dy, zoom, d_azimuth, d_tilt);
        if self.camera.mode() != before {
            self.apply_visibility_goals();
        }
    }

    /// Finalises a tilt gesture, snapping pitch `< 8°` back to exact `0.0`
    /// 2D ortho (`ViewMode::Plan2d`) while keeping the current bearing.
    pub fn end_tilt_gesture(&mut self) -> bool {
        let snapped = self.camera.end_tilt_gesture();
        if snapped {
            self.apply_visibility_goals();
            if self.reduced_motion {
                self.settle();
            }
        }
        snapped
    }

    /// Makes a storey the active one. Returns false for an unknown index.
    pub fn set_active_floor(&mut self, floor: usize) -> bool {
        if floor >= self.assets.floors.len() {
            return false;
        }
        // Seamless floor-switch handoff: if `floor` was already rendered as the destination
        // landing ghost, start its solid fade-in from the ghost's current opacity so there is
        // zero dip or visual pop as the ghost crossfades out.
        if self.landing_ghost.strength > HIDDEN && self.landing_ghost.to_floor == Some(floor) {
            if let Some(fade) = self.fades.get_mut(floor) {
                fade.cur = fade.cur.max(LANDING_GHOST_OPACITY * self.landing_ghost.strength);
            }
        }
        self.active = floor;
        self.camera.set_focus_elevation(self.active_y());
        self.apply_visibility_goals();
        self.update_landing_ghost_goal();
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

    /// Floor explosion: `1` is true scale. The request is kept (clamped to
    /// `1..=4`); the scene eases to it within [`explode_limit`](Self::explode_limit).
    pub fn set_explode(&mut self, factor: f32) {
        self.explode_requested = factor.clamp(1.0, 4.0);
        self.apply_explode_goal();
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
        if route.is_none() {
            self.riding_elevator = false;
            self.trip_active = false;
        }
        self.route = route;
        self.ribbon_base = None;
        self.ribbon = None;
        self.pip_ribbon = None;
        if self.route.is_none() {
            self.tether = None;
            self.pip_plan = None;
            self.pip_traveller_enu = None;
            self.landing_transitions.clear();
            self.landing_route_total_m = 0.0;
        }
        self.route_progress_m = -1.0;
        self.update_landing_ghost_goal();
        if self.cutaway == CutawayMode::RouteStack {
            self.apply_visibility_goals();
        }
    }

    /// Marks whether an active turn-by-turn trip is under way (enables 60 m ahead route-ribbon
    /// label keep-clear while preserving `MAX_PINNED = 8` navigation landmarks).
    pub fn set_trip_active(&mut self, active: bool) {
        self.trip_active = active;
        self.update_landing_ghost_goal();
    }

    /// Marks whether active navigation is currently inside an elevator ride,
    /// so 3D cutaway views ground the dot and halo inside the cab instead of
    /// floating above the active slab.
    pub fn set_riding_elevator(&mut self, riding: bool) {
        self.riding_elevator = riding;
    }

    pub fn route(&self) -> Option<&RoutePath> {
        self.route.as_ref()
    }

    /// Metres walked so far (`< 0` shows the whole ribbon as pending).
    /// Puts the directional arrowhead on the leg leaving the maneuver
    /// `metres` along the route; `None` takes it off.
    pub fn set_route_cue(&mut self, metres: Option<f32>) {
        self.route_cue_m = metres.filter(|m| m.is_finite() && *m >= 0.0).unwrap_or(-1.0);
    }

    pub fn route_cue(&self) -> Option<f32> {
        (self.route_cue_m >= 0.0).then_some(self.route_cue_m)
    }

    /// Draws the accuracy halo of an estimate, easing its opacity; `None`
    /// fades the last one out.
    pub fn set_position_halo(&mut self, halo: Option<PositionHalo>) {
        match halo.filter(|h| h.enu.iter().all(|v| v.is_finite()) && h.radius_m.is_finite() && h.alpha.is_finite()) {
            Some(h) => {
                self.halo_alpha.goal = h.alpha.clamp(0.0, 1.0);
                self.halo = Some(h);
            }
            None => self.halo_alpha.goal = 0.0,
        }
    }

    /// The halo's opacity as drawn now.
    pub fn halo_opacity(&self) -> f32 {
        self.halo_alpha.cur
    }

    /// Snaps the accuracy halo opacity immediately to its goal (used on first unrendered frame).
    pub fn settle_halo(&mut self) {
        self.halo_alpha.cur = self.halo_alpha.goal;
    }

    /// Sets or clears the dashed off-route tether connecting raw estimate to matched route point.
    /// Rebuilds the tiny tether vertex slice only when visibility toggles or either endpoint
    /// moves by at least `0.25 m` (zero steady-state allocations).
    pub fn set_off_route_tether(&mut self, tether: Option<OffRouteTether>) {
        let next = tether.filter(|t| t.raw_enu.iter().all(|v| v.is_finite()) && t.matched_enu.iter().all(|v| v.is_finite()));
        match (self.tether, next) {
            (None, None) => return,
            (Some(prev), Some(n)) => {
                let raw_moved = (prev.raw_enu[0] - n.raw_enu[0]).hypot(prev.raw_enu[1] - n.raw_enu[1]) >= TETHER_REBUILD_EPS_M
                    || (prev.raw_enu[2] - n.raw_enu[2]).abs() >= 0.05;
                let matched_moved = (prev.matched_enu[0] - n.matched_enu[0]).hypot(prev.matched_enu[1] - n.matched_enu[1]) >= TETHER_REBUILD_EPS_M
                    || (prev.matched_enu[2] - n.matched_enu[2]).abs() >= 0.05;
                if prev.level == n.level && !raw_moved && !matched_moved {
                    return;
                }
            }
            _ => {}
        }
        self.tether = next;
        self.tether_version = self.tether_version.wrapping_add(1).max(1);
    }

    /// Active off-route tether endpoints, if any.
    pub fn off_route_tether(&self) -> Option<OffRouteTether> {
        self.tether
    }

    pub fn set_route_progress(&mut self, metres: f32) {
        self.route_progress_m = metres;
        self.update_landing_ghost_goal();
    }

    /// Frames the footprint of the station: the active floor in plan, every
    /// storey on show in 3D.
    pub fn frame_station(&mut self) {
        let b = self.assets.bounds;
        if b.is_empty() {
            return;
        }
        let top = self.active_y();
        if self.camera.mode() == ViewMode::Oblique3d && self.single_floor_3d() {
            // The slabs of the storey on show (and its elevation-aligned sibling wings), not the station's tracks.
            let mut slab = Aabb::EMPTY;
            for (_, f) in self.assets.floors.iter().enumerate().filter(|&(i, _)| self.is_sibling_floor(i, self.active)) {
                slab.union(&f.slab_bounds());
            }
            if !slab.is_empty() {
                let corners = [
                    vec3(slab.min.x, top, slab.min.z),
                    vec3(slab.max.x, top, slab.min.z),
                    vec3(slab.min.x, top, slab.max.z),
                    vec3(slab.max.x, top, slab.max.z),
                ];
                self.camera.frame_points(&corners, self.explode.goal, FrameOptions::default());
                return;
            }
        }
        let bottom = match self.camera.mode() {
            ViewMode::Plan2d => top,
            ViewMode::Oblique3d => self.assets.floors.iter().zip(&self.fades).filter(|(_, fade)| fade.goal > 0.5).map(|(f, _)| f.y).fold(top, f32::min),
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

    /// Switches to the storey of one leg of the active route (see
    /// [`RoutePath::legs`]). In plan the leg is framed in the free area of
    /// the viewport; in 3D the whole route stays framed, as
    /// [`frame_route`](Self::frame_route) frames it. False, changing nothing,
    /// without a route, for a leg it does not have, or for one on a level
    /// with no storey.
    pub fn show_route_leg(&mut self, leg: usize) -> bool {
        let Some(route) = &self.route else { return false };
        let Some(floor) = route.legs.get(leg).and_then(|l| self.assets.floor_of_level(l.level)) else { return false };
        let points = route.leg_points(leg);
        self.set_active_floor(floor);
        match self.camera.mode() {
            ViewMode::Plan2d => self.camera.frame_points(&points, self.explode.goal, FrameOptions { min_span: Some(40.0), margin_pt: Some(72.0) }),
            ViewMode::Oblique3d => self.frame_route(),
        }
        true
    }

    /// Where a marker on `floor` at `(east, north)` stands, in world space
    /// before explosion: on the storey's slab. `None` for an unknown storey.
    pub fn marker_position(&self, floor: usize, east_m: f32, north_m: f32) -> Option<Vec3> {
        self.assets.floors.get(floor).map(|f| vec3(east_m, f.y, -north_m))
    }

    /// Replaces the host's markers; an empty set clears them. A set that is
    /// too large, repeats an id, names an unknown storey or carries a value
    /// that is not finite changes nothing and is refused.
    pub fn set_markers(&mut self, markers: Vec<Marker>) -> Result<(), MarkerError> {
        if markers.len() > MAX_MARKERS {
            return Err(MarkerError::TooMany(markers.len()));
        }
        for (i, m) in markers.iter().enumerate() {
            if markers[..i].iter().any(|o| o.id == m.id) {
                return Err(MarkerError::DuplicateId(m.id));
            }
            if m.floor >= self.assets.floors.len() {
                return Err(MarkerError::UnknownFloor(m.id));
            }
            if !(m.position.x.is_finite() && m.position.y.is_finite() && m.position.z.is_finite() && m.priority.is_finite()) {
                return Err(MarkerError::NotFinite(m.id));
            }
        }
        self.markers = markers;
        Ok(())
    }

    /// The host's markers, as last set.
    pub fn markers(&self) -> &[Marker] {
        &self.markers
    }

    /// Replaces the active search/category result set; an empty slice clears it.
    /// Matching POIs project as [`MarkerClass::ResultPin`](crate::labels::MarkerClass::ResultPin)
    /// while non-matching regular POI labels go quiet.
    pub fn set_result_set(&mut self, pois: &[PoiIdx]) -> usize {
        self.result_set = ResultSet::from_pois(&self.assets.labels, pois);
        self.result_set.len()
    }

    /// The active search/category result set.
    pub fn result_set(&self) -> &ResultSet {
        &self.result_set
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

    /// Target opacity and recession of every storey for the current mode and
    /// active floor, and the spread the view allows with them.
    fn apply_visibility_goals(&mut self) {
        let active_y = self.active_y();
        let active_floor = self.assets.floors.get(self.active);
        let ghost = self.theme.ghost_alpha;
        let mode = self.camera.mode();
        let assets = &*self.assets;
        let route = self.route.as_ref();
        let floors = &assets.floors;
        let touches_route = |floor: usize| route_touches_floor_in(assets, route, floor);
        let route_stack_active = self.cutaway == CutawayMode::RouteStack && (0..floors.len()).any(&touches_route);
        let is_active_sibling = |i: usize| i == self.active || active_floor.is_some_and(|act| floors_are_siblings(&floors[i], act));
        // A nearby wing on another storey takes precedence over a distant ordinal match.
        let at_active_rank: Vec<bool> = floors
            .iter()
            .enumerate()
            .map(|(i, floor)| {
                if is_active_sibling(i) {
                    return true;
                }
                active_floor.is_some_and(|act| floor.ordinal == act.ordinal && in_disjoint_buildings(floor, act))
                    && !floors
                        .iter()
                        .enumerate()
                        .any(|(j, other)| (floor.y - other.y).abs() <= SIBLING_ELEV_TOLERANCE_M && in_disjoint_buildings(floor, other) && !is_active_sibling(j))
            })
            .collect();
        let steps_below = |target: usize| -> u32 {
            let target_y = floors[target].y;
            let between = |j: usize| !at_active_rank[j] && floors[j].y <= active_y + crate::mesh::LEVEL_EPS && floors[j].y >= target_y - crate::mesh::LEVEL_EPS;
            (0..floors.len()).filter(|&j| between(j) && !(0..j).any(|k| between(k) && floors_are_siblings(&floors[k], &floors[j]))).count() as u32
        };
        let route_steps_from_active = |target: usize| -> u32 {
            let target_y = floors[target].y;
            let (lo, hi) = if target_y < active_y { (target_y, active_y) } else { (active_y, target_y) };
            let between =
                |j: usize| !at_active_rank[j] && floors[j].y >= lo - crate::mesh::LEVEL_EPS && floors[j].y <= hi + crate::mesh::LEVEL_EPS && touches_route(j);
            (0..floors.len()).filter(|&j| between(j) && !(0..j).any(|k| between(k) && floors_are_siblings(&floors[k], &floors[j]))).count() as u32
        };
        for (i, floor) in floors.iter().enumerate() {
            let sibling = is_active_sibling(i);
            let above = !sibling && floor.y > active_y + crate::mesh::LEVEL_EPS;
            let (goal, recede) = match (mode, self.cutaway) {
                // A plan shows one storey: the active floor and its elevation-aligned siblings in other buildings.
                (ViewMode::Plan2d, _) => (f32::from(u8::from(sibling)), 0.0),
                // Single floor: the plan's storey, standing in 3D.
                (ViewMode::Oblique3d, CutawayMode::SingleFloor) => (f32::from(u8::from(sibling)), 0.0),
                // RouteStack without an active route falls back cleanly to SingleFloor.
                (ViewMode::Oblique3d, CutawayMode::RouteStack) if !route_stack_active => (f32::from(u8::from(sibling)), 0.0),
                // RouteStack with an active route shows only the active storey and storeys touched by the route.
                (ViewMode::Oblique3d, CutawayMode::RouteStack) => {
                    if sibling || touches_route(i) {
                        let steps = if at_active_rank[i] { 0 } else { route_steps_from_active(i).max(1) };
                        (1.0, recession(steps))
                    } else {
                        (0.0, 0.0)
                    }
                }
                // A stack cuts the building at the active floor, whatever the spread, and keeps a window below it.
                (ViewMode::Oblique3d, _) if !above => {
                    let steps = if at_active_rank[i] { 0 } else { steps_below(i).max(1) };
                    if (steps as usize) < STACK_WINDOW {
                        (1.0, recession(steps))
                    } else {
                        (0.0, 0.0)
                    }
                }
                (ViewMode::Oblique3d, CutawayMode::StackGhost) => (ghost, 0.0),
                (ViewMode::Oblique3d, _) => (0.0, 0.0),
            };
            self.fades[i].goal = goal;
            self.recedes[i].goal = recede;
        }
        self.apply_explode_goal();
    }

    /// True when the storey is (or is becoming) solid: pickable and labelled.
    pub fn is_floor_shown(&self, floor: usize) -> bool {
        self.fades.get(floor).is_some_and(|f| f.goal > 0.5)
    }

    /// In a view of one storey: a floor at elevation `y` is on show, the active one or a wing level with it.
    /// The route knows only heights, so where a hidden floor of the active floor's own building is just as
    /// high as a shown wing, that height does not count.
    fn shown_with_active(&self, y: f32) -> bool {
        let floors = &self.assets.floors;
        let near = |floor_y: f32| (floor_y - y).abs() <= crate::mesh::LEVEL_EPS;
        let at = || (0..floors.len()).filter(|&i| near(floors[i].y));
        near(self.active_y())
            || (at().any(|i| self.is_floor_shown(i)) && at().all(|i| self.is_floor_shown(i) || in_disjoint_buildings(&floors[i], &floors[self.active])))
    }

    /// Jumps every animation to its goal.
    pub fn settle(&mut self) {
        self.camera.snap();
        self.explode.cur = self.explode.goal;
        self.fades.iter_mut().chain(&mut self.recedes).for_each(|f| f.cur = f.goal);
        self.halo_alpha.cur = self.halo_alpha.goal;
        self.landing_ghost.strength = self.landing_ghost.target_strength;
        if self.landing_ghost.strength <= HIDDEN {
            self.landing_ghost.strength = 0.0;
            if self.landing_ghost.target_strength <= HIDDEN {
                self.landing_ghost.to_floor = None;
            }
        }
        for (load_i, &ready) in self.floor_load_i.iter_mut().zip(&self.floor_3d_ready) {
            *load_i = if ready { 1.0 } else { 0.0 };
        }
    }

    /// True while the route chevrons flow: a route is set, motion is not reduced,
    /// and the thermal ladder has not paused chevron flow (`Serious` / `Critical`).
    pub fn route_flows(&self) -> bool {
        self.route.is_some() && !self.reduced_motion && !self.thermal_tier.pause_chevrons()
    }

    /// Advances time. Returns true while anything is still animating. Under
    /// reduced motion nothing eases and the chevron clock stands still.
    pub fn tick(&mut self, dt: f32) -> bool {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        self.label_clock_s += f64::from(dt);
        if self.reduced_motion {
            self.settle();
            return false;
        }
        if !self.thermal_tier.pause_chevrons() {
            self.time_s += f64::from(dt);
        }
        let before_mode = self.camera.mode();
        let mut moving = self.camera.tick(dt);
        if self.camera.mode() != before_mode {
            self.apply_visibility_goals();
            moving = true;
        }
        if self.thermal_tier.pause_non_essential_animations() {
            // Critical thermal survival: snap non-essential fades/halo/load eases immediately.
            self.explode.cur = self.explode.goal;
            self.halo_alpha.cur = self.halo_alpha.goal;
            self.landing_ghost.strength = self.landing_ghost.target_strength;
            if self.landing_ghost.strength <= HIDDEN {
                self.landing_ghost.strength = 0.0;
                if self.landing_ghost.target_strength <= HIDDEN {
                    self.landing_ghost.to_floor = None;
                }
            }
            for fade in self.fades.iter_mut().chain(&mut self.recedes) {
                fade.cur = fade.goal;
            }
            for (load_i, &ready) in self.floor_load_i.iter_mut().zip(&self.floor_3d_ready) {
                *load_i = if ready { 1.0 } else { 0.0 };
            }
            return moving;
        }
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
        moving |= approach(&mut self.halo_alpha, FADE_RATE, 0.002);
        if self.landing_ghost.strength != self.landing_ghost.target_strength {
            let mut lg_fade = Fade { cur: self.landing_ghost.strength, goal: self.landing_ghost.target_strength };
            moving |= approach(&mut lg_fade, LANDING_FADE_RATE, 0.004);
            self.landing_ghost.strength = lg_fade.cur;
            if self.landing_ghost.strength == 0.0 && self.landing_ghost.target_strength == 0.0 {
                self.landing_ghost.to_floor = None;
            }
        }
        for fade in self.fades.iter_mut().chain(&mut self.recedes) {
            moving |= approach(fade, FADE_RATE, 0.004);
        }
        for (load_i, &ready) in self.floor_load_i.iter_mut().zip(&self.floor_3d_ready) {
            if ready && *load_i < 1.0 {
                *load_i += (1.0 - *load_i) * (1.0 - (-dt * LOAD_EASE_RATE).exp());
                if (1.0 - *load_i) < 0.005 {
                    *load_i = 1.0;
                }
                moving = true;
            }
        }
        moving || self.rail.as_ref().is_some_and(|r| r.animating)
    }

    /// Where and how the background streetscape draws: the street-level
    /// storey's explode offset, the fade of the storeys at and above it, and
    /// its recession. `None` while the active storey is below street level, in
    /// every cutaway: the ground would bury the basement the traveller chose.
    fn ground_look(&self) -> Option<(f32, f32, f32)> {
        let floors = &self.assets.floors;
        let base = if self.theme.dark_remap > 0.5 { GROUND_RECEDE_DARK } else { GROUND_RECEDE_LIGHT };
        // A basement-only station has no street storey: every storey is below ground.
        let street = self.assets.street_floor()?;
        let ordinal = floors[street].ordinal;
        // Below street level the streetscape would bury the active basement,
        // whatever else the cutaway shows.
        if floors.get(self.active).is_some_and(|f| f.ordinal < ordinal) {
            return None;
        }
        // It fades in with the storeys at and above the street.
        let fade = floors.iter().zip(&self.fades).filter(|(f, _)| f.ordinal >= ordinal).map(|(_, fade)| fade.cur).fold(0.0, f32::max);
        Some((self.floor_offset(street), fade, base.max(self.recedes.get(street).map_or(0.0, |r| r.cur))))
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
        let single_floor = self.single_floor_3d();
        let include_off_floor = self.landing_ghost.strength > HIDDEN
            && self.landing_ghost.to_floor.is_some_and(|to_f| !self.is_sibling_floor(to_f, self.active))
            && (self.camera.mode() == ViewMode::Plan2d || !single_floor);
        let upward_clip = if self.camera.mode() == ViewMode::Oblique3d && self.cutaway != CutawayMode::StackGhost { UPWARD_CLIP_HEIGHT_M } else { 0.0 };
        let max_visible_y = self.max_visible_y();
        let params = RibbonParams::new(self.camera.mode(), self.explode.cur, self.active_y(), max_visible_y)
            .single_floor(single_floor)
            .upward_clip(upward_clip)
            .include_off_floor(include_off_floor);
        let mut visible_hash = 0xcbf2_9ce4_8422_2325u64;
        for (i, fade) in self.fades.iter().enumerate() {
            if fade.goal > 0.5 {
                visible_hash ^= (i as u64).wrapping_add(1);
                visible_hash = visible_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        let key = RibbonKey {
            mode: params.mode,
            cutaway_mode: self.cutaway,
            single_floor,
            include_off_floor,
            explode: params.explode.to_bits(),
            active: self.active,
            max_visible_y: params.max_visible_y.to_bits(),
            visible_hash,
        };
        let base_mesh = match &self.ribbon_base {
            Some((cached, mesh)) if *cached == key => mesh.clone(),
            _ => {
                let assets = &*self.assets;
                let fades = &self.fades;
                let mesh = Arc::new(build_ribbon_where(route, &params, |y| match assets.floor_at(y) {
                    _ if params.one_storey() => self.shown_with_active(y),
                    Some(f) => fades.get(f).is_some_and(|fade| fade.goal > 0.5),
                    None => y <= max_visible_y + crate::mesh::LEVEL_EPS,
                }));
                self.ribbon_base = Some((key, mesh.clone()));
                mesh
            }
        };
        let visible_tether = self.tether.filter(|t| {
            let floor = t.level.and_then(|l| self.assets.floor_of_level(l)).or_else(|| self.assets.floor_at(t.raw_enu[2]));
            floor.is_some_and(|f| self.is_floor_shown(f))
        });
        let tether_ver = if visible_tether.is_some() { self.tether_version } else { 0 };
        if let Some((cached_key, cached_ver, mesh)) = &self.ribbon {
            if *cached_key == key && *cached_ver == tether_ver {
                return Some(mesh.clone());
            }
        }
        let mesh = match visible_tether {
            Some(t) => {
                let a = vec3(t.raw_enu[0], t.raw_enu[2] * params.explode + params.lift_m, -t.raw_enu[1]);
                let b = vec3(t.matched_enu[0], t.matched_enu[2] * params.explode + params.lift_m, -t.matched_enu[1]);
                Arc::new(base_mesh.with_tether(a, b))
            }
            None => base_mesh,
        };
        self.ribbon = Some((key, tether_ver, mesh.clone()));
        self.ribbon_generation += 1;
        Some(mesh)
    }

    /// Opacity and recession of a circulation group: it fades and recedes
    /// with the storey it rises to.
    fn band_opacity(&self, group: &IndexGroup) -> (f32, f32) {
        let Some(band) = group.band else { return (1.0, 0.0) };
        if band.hi_y == f32::NEG_INFINITY {
            return (1.0, 0.0);
        }
        let floor = self.assets.floor_at(band.hi_y);
        let fade = |y: f32| self.assets.floor_at(y).map(|i| self.fades[i].cur);
        let active_y = self.active_y();
        let recede = floor.map_or(0.0, |i| self.recedes[i].cur);
        // Whatever touches a shown storey, at that storey's fade, including the foot of a flight
        // leaving it: a floor switch fades the outgoing storey's connectors out smoothly and keeps
        // those of same-ordinal siblings.
        let touching = || match (fade(band.lo_y), fade(band.hi_y)) {
            (None, None) => f32::from(u8::from(band.touches(active_y))),
            (a, b) => a.unwrap_or(0.0).max(b.unwrap_or(0.0)),
        };
        let opacity = match self.camera.mode() {
            ViewMode::Oblique3d if self.single_floor_3d() => touching(),
            ViewMode::Oblique3d => fade(band.hi_y).unwrap_or(if band.visible_in_cutaway(active_y) { 1.0 } else { 0.0 }),
            ViewMode::Plan2d => touching(),
        };
        (opacity, recede)
    }

    /// Builds the frame. Rebuilds the route ribbon only when its inputs changed.
    pub fn snapshot(&mut self) -> FrameSnapshot {
        let mut frame = FrameSnapshot::default();
        self.snapshot_into(&mut frame);
        frame
    }

    /// Builds the frame into `out`, reusing every draw-list allocation so
    /// steady-state frames make zero heap allocations.
    pub fn snapshot_into(&mut self, out: &mut FrameSnapshot) {
        out.world = crate::world::WorldDraw::default();
        let ribbon = self.ribbon();
        let assets = &*self.assets;
        let k = self.explode.cur;
        let camera = self.camera.snapshot(k);
        let frustum = Frustum::from_view_proj(&camera.view_proj);

        out.floors.clear();
        for i in 0..assets.floors.len() {
            let opacity = self.fades[i].cur;
            let state = if opacity <= HIDDEN {
                FloorState::Hidden
            } else if opacity >= OPAQUE {
                FloorState::Opaque
            } else {
                FloorState::Ghost
            };
            out.floors.push(FloorFrame { state, opacity, y_offset: self.floor_offset(i), recede: self.recedes[i].cur });
        }

        let mode = self.camera.mode();
        let tilt_blend = TiltBlend::from_tilt(camera.rig.tilt, self.reduced_motion);
        let has_any_plan = (0..assets.floors.len()).any(|i| assets.plans.floor(i).is_some());
        let needs_progressive_fallback = (0..assets.floors.len()).any(|i| self.is_floor_shown(i) && !self.floor_3d_ready[i] && assets.plans.floor(i).is_some());
        let has_plan = if tilt_blend.plan_alpha > HIDDEN {
            let plan_alpha = if needs_progressive_fallback { 1.0 } else { tilt_blend.plan_alpha };
            let mut plan = out.plan.take().unwrap_or_default();
            let filled = plan.fill(
                assets,
                &self.theme,
                |i| self.is_floor_shown(i),
                |i| assets.floors[i].y + out.floors[i].y_offset,
                self.selected,
                self.active,
                true,
                plan_alpha,
            );
            if filled {
                out.plan = Some(plan);
                true
            } else {
                false
            }
        } else if needs_progressive_fallback {
            // Early-3D progressive fallback: any shown storey whose 3D GLB
            // has not finished decoding yet draws its already-uploaded 2D
            // plan in 3D perspective at its slab elevation (zero blank frames).
            let mut plan = out.plan.take().unwrap_or_default();
            let filled = plan.fill(
                assets,
                &self.theme,
                |i| self.is_floor_shown(i) && !self.floor_3d_ready[i],
                |i| assets.floors[i].y + out.floors[i].y_offset,
                self.selected,
                self.active,
                false,
                1.0,
            );
            if filled {
                out.plan = Some(plan);
                true
            } else {
                false
            }
        } else {
            out.plan = None;
            false
        };
        // In pure 2D with IMDF plans, the 2D plan replaces floor massing, circulation and props.
        let plan_only_view = has_plan && tilt_blend.mesh_alpha <= HIDDEN;
        let mesh_alpha = if has_any_plan { tilt_blend.mesh_alpha } else { 1.0 };

        let lg = self.landing_ghost;
        let landing_to_floor = lg.to_floor.filter(|&to_f| lg.strength > HIDDEN && to_f < assets.floors.len() && !self.is_sibling_floor(to_f, self.active));
        out.landing_ghost.clear();
        out.landing_active.clear();
        out.landing = match landing_to_floor {
            Some(to_floor) => LandingGhostFrame {
                to_floor: Some(to_floor),
                landing_xz: lg.landing_xz,
                inner_radius_m: LANDING_INNER_RADIUS_M,
                outer_radius_m: LANDING_OUTER_RADIUS_M,
                strength: lg.strength,
                xray_window_dip: if lg.going_down { LANDING_XRAY_DIP_MAX * lg.strength } else { 0.0 },
                going_down: lg.going_down,
                continuation_start_m: lg.continuation_start_m,
                continuation_end_m: lg.continuation_end_m,
            },
            None => LandingGhostFrame::default(),
        };
        if plan_only_view {
            if let (Some(to_floor), Some(plan)) = (landing_to_floor, out.plan.as_mut()) {
                if assets.plans.floor(to_floor).is_some() && !plan.floors.iter().any(|d| d.floor == to_floor) {
                    plan.landing_ghost =
                        Some(PlanLandingGhost { floor: to_floor, opacity: (if lg.going_down { 0.32 } else { 0.30 }) * lg.strength, going_down: lg.going_down });
                }
            }
        }
        let use_active_window_3d = !plan_only_view && mesh_alpha > HIDDEN && out.landing.xray_window_dip > 0.001;

        out.opaque.clear();
        out.opaque_clipped.clear();
        out.clip_y = f32::INFINITY;
        out.ghost.clear();
        out.glass.clear();
        out.buildings.clear();
        out.host_buildings.clear();
        out.outdoor_props.clear();
        out.building_rise = tilt_blend.building_rise;
        out.host_crown_rise = tilt_blend.host_crown_rise;
        out.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
        out.bldg_protect_params = [0.0; 4];
        out.bldg_corridor = [0.0; 4];
        let (opaque, opaque_clipped, ghost, landing_ghost, landing_active, glass) =
            (&mut out.opaque, &mut out.opaque_clipped, &mut out.ghost, &mut out.landing_ghost, &mut out.landing_active, &mut out.glass);
        // `look`: whether the chunk is railway context, and its slab's exploded `y` (or `NO_SLAB`).
        let mut emit = |mesh: u32,
                        chunk: &MeshChunk,
                        explode: Mat4,
                        bounds: Aabb,
                        highlight: u32,
                        look: (bool, f32),
                        active_window: bool,
                        opacity_of: &dyn Fn(&IndexGroup) -> (f32, f32)| {
            if !frustum.intersects(&bounds) {
                return;
            }
            let (rail, slab_y) = look;
            let model = explode * chunk.model;
            let normal_matrix = model.normal_matrix();
            // Merge neighbouring groups that end up in the same pass at the same opacity and recession.
            let mut run: Option<(Layer, (f32, f32), u32, u32)> = None;
            let mut flush = |run: Option<(Layer, (f32, f32), u32, u32)>| {
                let Some((layer, (opacity, recede), first_index, index_count)) = run else { return };
                let item = DrawItem { mesh, first_index, index_count, model, normal_matrix, opacity, highlight_feature: highlight, recede, rail, slab_y };
                match layer {
                    Layer::Opaque if active_window => landing_active.push(DrawItem { opacity: if opacity >= OPAQUE { 1.0 } else { opacity }, ..item }),
                    Layer::Opaque if opacity >= OPAQUE => opaque.push(DrawItem { opacity: 1.0, ..item }),
                    Layer::Opaque => ghost.push(item),
                    // Glass on a ghosted floor would stack a second translucent layer: drop it.
                    Layer::Glass if opacity >= OPAQUE => glass.push(DrawItem { opacity: 1.0, ..item }),
                    Layer::Glass => {}
                }
            };
            for group in &chunk.groups {
                let look = opacity_of(group);
                let opacity = look.0;
                if opacity <= HIDDEN {
                    flush(run.take());
                    continue;
                }
                match &mut run {
                    Some((layer, o, start, count)) if *layer == group.layer && *o == look && *start + *count == group.start => *count += group.count,
                    _ => {
                        flush(run.take());
                        run = Some((group.layer, look, group.start, group.count));
                    }
                }
            }
            flush(run.take());
        };

        // Floors top-down: from above, the nearest slab draws first and culls what it covers.
        for i in (0..assets.floors.len()).rev() {
            let frame = out.floors[i];
            let floor_has_plan = assets.plans.floor(i).is_some();
            let floor_mesh_alpha = if floor_has_plan { tilt_blend.mesh_alpha } else { 1.0 };
            let effective_opacity = frame.opacity * floor_mesh_alpha;
            if frame.state == FloorState::Hidden || effective_opacity <= HIDDEN || (floor_has_plan && !self.floor_3d_ready[i]) {
                continue;
            }
            let floor = &assets.floors[i];
            let explode = Mat4::explode_y(1.0, frame.y_offset);
            let highlight = match self.selected {
                Some((f, feature)) if f == i => feature,
                _ => NO_HIGHLIGHT,
            };
            let look = (effective_opacity, frame.recede);
            let slab_y = floor.y + frame.y_offset;
            let route_to_active_window = use_active_window_3d && self.is_sibling_floor(i, self.active);
            for mesh in floor.meshes.clone().chain(floor.context.iter().copied()) {
                let chunk = &assets.meshes[mesh as usize];
                // Legacy plans use the floor mesh from above. Keep 3D wayfinding props off that plan too.
                if chunk.decoration && tilt_blend.mesh_alpha <= HIDDEN {
                    continue;
                }
                let bounds = Aabb { min: chunk.bounds.min + vec3(0.0, frame.y_offset, 0.0), max: chunk.bounds.max + vec3(0.0, frame.y_offset, 0.0) };
                let is_floor_mesh = floor.meshes.contains(&mesh);
                let feat = if is_floor_mesh { highlight } else { NO_HIGHLIGHT };
                emit(mesh, chunk, explode, bounds, feat, (!is_floor_mesh, slab_y), route_to_active_window, &|_| look);
            }
        }
        // Localized 3D destination-floor landing ghost (`PR-NAV-LandingGhost`):
        // emitted only when `to_floor` is not already drawn by `out.floors` (avoids double-draw in Stack/StackGhost/RouteStack).
        if !plan_only_view && mesh_alpha > HIDDEN {
            if let Some(to_floor) = landing_to_floor {
                let to_ref = &assets.floors[to_floor];
                for j in (0..assets.floors.len()).rev() {
                    if j != to_floor && !floors_are_siblings(&assets.floors[j], to_ref) {
                        continue;
                    }
                    let frame = out.floors[j];
                    let floor_has_plan = assets.plans.floor(j).is_some();
                    let floor_mesh_alpha = if floor_has_plan { tilt_blend.mesh_alpha } else { 1.0 };
                    if frame.opacity > HIDDEN || (floor_has_plan && !self.floor_3d_ready[j]) {
                        continue;
                    }
                    let ghost_op = LANDING_GHOST_OPACITY * lg.strength * floor_mesh_alpha;
                    if ghost_op <= HIDDEN {
                        continue;
                    }
                    let floor = &assets.floors[j];
                    let explode = Mat4::explode_y(1.0, frame.y_offset);
                    let slab_y = floor.y + frame.y_offset;
                    for mesh in floor.meshes.clone().chain(floor.context.iter().copied()) {
                        let chunk = &assets.meshes[mesh as usize];
                        let bounds = Aabb { min: chunk.bounds.min + vec3(0.0, frame.y_offset, 0.0), max: chunk.bounds.max + vec3(0.0, frame.y_offset, 0.0) };
                        if !frustum.intersects(&bounds) || !aabb_intersects_portal_xz(&bounds, lg.landing_xz, LANDING_OUTER_RADIUS_M) {
                            continue;
                        }
                        let model = explode * chunk.model;
                        let normal_matrix = model.normal_matrix();
                        let is_floor_mesh = floor.meshes.contains(&mesh);
                        push_portal_chunks(chunk, mesh, model, normal_matrix, ghost_op, NO_HIGHLIGHT, 0.0, !is_floor_mesh, slab_y, landing_ghost);
                    }
                }
            }
        }
        // The streetscape, at street level and receded, culled chunk by chunk,
        // the rising Apple Maps LOD1 surrounding buildings (Slot A), and the
        // elevated `host_building` upper tower crowns (Slot B).
        let ground_look = self.ground_look();
        let (haze_box, haze_outer_half) = if ground_look.is_some() { assets.outdoor_haze_extents() } else { ([0.0; 4], [0.0; 2]) };
        out.haze_box = haze_box;
        out.haze_outer_half = haze_outer_half;

        if !plan_only_view && mesh_alpha > HIDDEN {
            if let Some((y_offset, fade, recede)) = ground_look {
                // Tilting out of 2D it fades in with the storeys, never popping in opaque.
                let opacity = mesh_alpha * fade;
                let explode = Mat4::explode_y(1.0, y_offset);
                let lift = vec3(0.0, y_offset, 0.0);
                for mesh in assets.ground_meshes.clone() {
                    let chunk = &assets.meshes[mesh as usize];
                    // Without IMDF plans the ground stays in 2D. Generated bay paint does not.
                    if chunk.decoration && tilt_blend.mesh_alpha <= HIDDEN {
                        continue;
                    }
                    let bounds = Aabb { min: chunk.bounds.min + lift, max: chunk.bounds.max + lift };
                    emit(mesh, chunk, explode, bounds, NO_HIGHLIGHT, (true, NO_SLAB), false, &|_| (opacity, recede));
                }
                if opacity > HIDDEN {
                    let prop_opacity = if opacity >= OPAQUE { 1.0 } else { opacity };
                    for (batch, b) in assets.outdoor_props.batches.iter().enumerate() {
                        if b.instances.is_empty() {
                            continue;
                        }
                        let bounds = Aabb { min: b.bounds.min + lift, max: b.bounds.max + lift };
                        if frustum.intersects(&bounds) {
                            out.outdoor_props.push(OutdoorPropDraw {
                                kind: b.kind,
                                batch,
                                instance_count: b.instances.len() as u32,
                                opacity: prop_opacity,
                                recede,
                            });
                        }
                    }
                }

                // Compute foreground-only sightline protectors (0 allocs, stack locals only):
                // Protector 1: visible station indoor AABB (locally clamped when zoomed in < 130 m).
                // Prefer street/above-ground visible floors so deep basement tunnels do not bloat
                // the above-ground box or drag `y_target` underground.
                let street_y = assets.street_floor().and_then(|i| assets.floors.get(i)).map(|f| f.y);
                let mut above_box = Aabb::EMPTY;
                let mut above_y = f32::INFINITY;
                let mut all_box = Aabb::EMPTY;
                let mut all_y = f32::INFINITY;
                for (i, floor) in assets.floors.iter().enumerate() {
                    let ff = out.floors[i];
                    if ff.state == FloorState::Hidden || ff.opacity <= HIDDEN {
                        continue;
                    }
                    let sb = floor.slab_bounds();
                    let fy = floor.y + ff.y_offset;
                    if !sb.is_empty() {
                        all_box.union(&sb);
                    }
                    all_y = all_y.min(fy);
                    if street_y.is_none_or(|sy| floor.y >= sy - 1.5) {
                        if !sb.is_empty() {
                            above_box.union(&sb);
                        }
                        above_y = above_y.min(fy);
                    }
                }
                let mut shown_box = if !above_box.is_empty() { above_box } else { all_box };
                let mut y_target = if above_y.is_finite() { above_y } else { all_y };
                if shown_box.is_empty() {
                    if let Some(active) = assets.floors.get(self.active) {
                        shown_box = active.slab_bounds();
                    }
                }
                if !y_target.is_finite() {
                    y_target = self.active_y() + out.floors.get(self.active).map_or(0.0, |f| f.y_offset);
                }
                if let Some(sy) = street_y {
                    y_target = y_target.max(sy + y_offset - 1.0);
                }
                y_target -= 0.5;

                let span = camera.rig.span;
                let target_xz = [camera.rig.x, -camera.rig.n];
                if !shown_box.is_empty() {
                    let win = (span * 1.45).max(95.0);
                    let c_min_x = shown_box.min.x.max(target_xz[0] - win);
                    let c_max_x = shown_box.max.x.min(target_xz[0] + win);
                    let c_min_z = shown_box.min.z.max(target_xz[1] - win);
                    let c_max_z = shown_box.max.z.min(target_xz[1] + win);
                    let wide_t = crate::blend::smoothstep(110.0, 150.0, span);
                    let lerp = |a: f32, b: f32| a + (b - a) * wide_t;
                    let (min_x, max_x) = (lerp(c_min_x, shown_box.min.x), lerp(c_max_x, shown_box.max.x));
                    let (min_z, max_z) = (lerp(c_min_z, shown_box.min.z), lerp(c_max_z, shown_box.max.z));
                    if max_x > min_x && max_z > min_z {
                        out.bldg_protect_box = [0.5 * (min_x + max_x), 0.5 * (min_z + max_z), 0.5 * (max_x - min_x), 0.5 * (max_z - min_z)];
                    }
                }

                // Protector 2: Active Nav 60 m ahead corridor / Route Preview / Explore focus.
                let feather_m = (span * 0.16).clamp(16.0, 42.0);
                let clearance_m = if self.trip_active { (span * 0.03).clamp(4.0, 7.5) } else { (span * 0.025).clamp(2.5, 7.0) };
                let (corr_r, corridor) = if self.trip_active {
                    let seg = match self.route.as_ref().filter(|r| !r.points.is_empty()) {
                        Some(route) => {
                            let d0 = self.route_progress_m.max(0.0);
                            let p0 = match self.halo {
                                Some(h) => [h.enu[0], -h.enu[1]],
                                None => route_xz_at_dist(route, d0),
                            };
                            let p1 = route_xz_at_dist(route, d0 + 60.0);
                            [p0[0], p0[1], p1[0], p1[1]]
                        }
                        None => [target_xz[0], target_xz[1], target_xz[0], target_xz[1]],
                    };
                    (22.0, seg)
                } else if let Some(route) = self.route.as_ref().filter(|r| !r.points.is_empty()) {
                    let d0 = self.route_progress_m.max(0.0);
                    let p0 = route_xz_at_dist(route, d0);
                    let p1 = route_xz_at_dist(route, d0 + 60.0);
                    (18.0, [p0[0], p0[1], p1[0], p1[1]])
                } else {
                    ((span * 0.14).clamp(12.0, 28.0), [target_xz[0], target_xz[1], target_xz[0], target_xz[1]])
                };
                out.bldg_protect_params = [y_target, feather_m, clearance_m, corr_r];
                out.bldg_corridor = corridor;

                // Slot A: grounded `neighbor_building` + lateral `host_wing` chunks.
                if out.building_rise > BUILDING_RISE_EPS && opacity > HIDDEN {
                    for mesh in assets.building_meshes.clone() {
                        let chunk = &assets.meshes[mesh as usize];
                        let bounds = Aabb { min: chunk.bounds.min + lift, max: chunk.bounds.max + lift };
                        if !frustum.intersects(&bounds) {
                            continue;
                        }
                        // Skip chunks wholly inside outer radial haze >= 0.98 so
                        // hazed-out edge towers never write invisible depth holes.
                        if chunk_min_outdoor_haze(&bounds, haze_box, haze_outer_half) >= 0.98 {
                            continue;
                        }
                        let model = explode * chunk.model;
                        let normal_matrix = model.normal_matrix();
                        for group in &chunk.groups {
                            out.buildings.push(DrawItem {
                                mesh,
                                first_index: group.start,
                                index_count: group.count,
                                model,
                                normal_matrix,
                                opacity,
                                highlight_feature: NO_HIGHLIGHT,
                                recede: 0.0,
                                rail: false,
                                slab_y: NO_SLAB,
                            });
                        }
                    }
                }

                // Slot B: elevated `host_building` upper tower crowns.
                // Strictly hidden in 2D, `SingleFloor`, `RouteStack`, Active Nav Follow,
                // close-up `Stack` (`span <= 90 m`), lower-floor `Stack`, and Basement.
                let allow_host_crowns = !self.trip_active
                    && out.host_crown_rise > BUILDING_RISE_EPS
                    && opacity > HIDDEN
                    && !assets.host_building_meshes.is_empty()
                    && matches!(self.cutaway, CutawayMode::StackGhost | CutawayMode::Stack);
                if allow_host_crowns {
                    let active_ordinal = assets.floors.get(self.active).map_or(0, |f| f.ordinal);
                    let max_station_ordinal = assets.floors.iter().map(|f| f.ordinal).max().unwrap_or(0);
                    let span_fade = match self.cutaway {
                        CutawayMode::StackGhost => 1.0,
                        CutawayMode::Stack => crate::blend::smoothstep(90.0, 165.0, span),
                        _ => 0.0,
                    };
                    if span_fade > HIDDEN {
                        for (idx_in_hosts, mesh) in assets.host_building_meshes.clone().enumerate() {
                            let meta = assets
                                .host_building_meta
                                .get(idx_in_hosts)
                                .copied()
                                .unwrap_or(crate::buildings::HostBuildingMeta { host_floor_max_ordinal: None, cut_base_z_m: 0.0 });
                            if self.cutaway == CutawayMode::Stack {
                                let req_ord = meta.host_floor_max_ordinal.unwrap_or(max_station_ordinal);
                                if active_ordinal < req_ord {
                                    continue;
                                }
                            }
                            let crown_opacity = opacity * span_fade;
                            if crown_opacity <= HIDDEN {
                                continue;
                            }
                            let chunk = &assets.meshes[mesh as usize];
                            let crown_y_offset = meta.cut_base_z_m * (k - 1.0);
                            let crown_lift = vec3(0.0, crown_y_offset, 0.0);
                            let bounds = Aabb { min: chunk.bounds.min + crown_lift, max: chunk.bounds.max + crown_lift };
                            if !frustum.intersects(&bounds) {
                                continue;
                            }
                            let model = Mat4::explode_y(1.0, crown_y_offset) * chunk.model;
                            let normal_matrix = model.normal_matrix();
                            for group in &chunk.groups {
                                out.host_buildings.push(DrawItem {
                                    mesh,
                                    first_index: group.start,
                                    index_count: group.count,
                                    model,
                                    normal_matrix,
                                    opacity: crown_opacity,
                                    highlight_feature: NO_HIGHLIGHT,
                                    recede: 1.0,
                                    rail: false,
                                    slab_y: out.host_crown_rise,
                                });
                            }
                        }
                    }
                }
            }
        }
        // Circulation: true-scale storey cabs/rings translate with their slab (no vertical stretch),
        // multi-storey flights & glass hoistways stretch with `k` (keeping `explode_y(k, 0)` once
        // `tau > 0.05`), and upward-leaving flights from `active_y` into a hidden upper storey
        // route to `opaque_clipped` (`fs_lit_clip` at `active_y * k + 1.8 m`).
        if !plan_only_view && mesh_alpha > HIDDEN {
            let active_y = self.active_y();
            let multi_explode = crate::blend::circulation_explode_matrix(tilt_blend.tau, k, active_y);
            let use_upward_clip = mode == ViewMode::Oblique3d && self.cutaway != CutawayMode::StackGhost;
            let route_stack_active = self.cutaway == CutawayMode::RouteStack && self.has_route_floors();
            let has_shown_at_or_below = |y: f32| assets.floors.iter().enumerate().any(|(i, f)| self.is_floor_shown(i) && f.y <= y + crate::mesh::LEVEL_EPS);
            let has_shown_at_or_above = |y: f32| assets.floors.iter().enumerate().any(|(i, f)| self.is_floor_shown(i) && f.y >= y - crate::mesh::LEVEL_EPS);
            let clip_plane = active_y * k + UPWARD_CLIP_HEIGHT_M;
            let mut any_clipped = false;

            for mesh in assets.circulation.clone() {
                let chunk = &assets.meshes[mesh as usize];
                let min_y = (chunk.bounds.min.y * k).min(chunk.bounds.min.y);
                let max_y = (chunk.bounds.max.y * k).max(chunk.bounds.max.y);
                let bounds = Aabb { min: vec3(chunk.bounds.min.x, min_y, chunk.bounds.min.z), max: vec3(chunk.bounds.max.x, max_y, chunk.bounds.max.z) };
                if !frustum.intersects(&bounds) {
                    continue;
                }
                type CircRun = (Layer, bool, (f32, f32), (f32, f32), u32, u32);
                let mut run: Option<CircRun> = None;
                let mut flush_circ = |run: Option<CircRun>| {
                    let Some((layer, clipped, (opacity, recede), (y_scale, y_offset), first_index, index_count)) = run else { return };
                    let model = Mat4::explode_y(y_scale, y_offset) * chunk.model;
                    let normal_matrix = model.normal_matrix();
                    let item = DrawItem {
                        mesh,
                        first_index,
                        index_count,
                        model,
                        normal_matrix,
                        opacity,
                        highlight_feature: NO_HIGHLIGHT,
                        recede,
                        rail: false,
                        slab_y: NO_SLAB,
                    };
                    if clipped {
                        if opacity >= OPAQUE {
                            opaque_clipped.push(DrawItem { opacity: 1.0, ..item });
                            any_clipped = true;
                        }
                    } else {
                        match layer {
                            Layer::Opaque if opacity >= OPAQUE => opaque.push(DrawItem { opacity: 1.0, ..item }),
                            Layer::Opaque => ghost.push(item),
                            Layer::Glass if opacity >= OPAQUE => glass.push(DrawItem { opacity: 1.0, ..item }),
                            Layer::Glass => {}
                        }
                    }
                };
                for group in &chunk.groups {
                    let (explode_params, (opacity, recede), clipped) = match group.band {
                        None => ((multi_explode.0[5], multi_explode.0[13]), (mesh_alpha, 0.0), false),
                        Some(band) if band.hi_y == f32::NEG_INFINITY => ((multi_explode.0[5], multi_explode.0[13]), (mesh_alpha, 0.0), false),
                        Some(band) if band.is_storey() => {
                            let y = band.lo_y;
                            let (fade, recede) = match assets.floor_at(y) {
                                Some(i) => (self.fades[i].cur, self.recedes[i].cur),
                                None => (f32::from(u8::from(band.touches(active_y))), 0.0),
                            };
                            ((1.0, y * (k - 1.0)), (fade * mesh_alpha, recede), false)
                        }
                        Some(band) if group.layer == Layer::Glass => {
                            let visible =
                                (has_shown_at_or_below(band.lo_y) && has_shown_at_or_above(band.hi_y)) || (mode == ViewMode::Plan2d && band.touches(active_y));
                            ((multi_explode.0[5], multi_explode.0[13]), (if visible { mesh_alpha } else { 0.0 }, 0.0), false)
                        }
                        Some(band) => {
                            let upper_shown = assets.floor_at(band.hi_y).is_some_and(|f| self.is_floor_shown(f));
                            let lower_shown = assets.floor_at(band.lo_y).is_some_and(|f| self.is_floor_shown(f));
                            let upward_from_active = use_upward_clip
                                && (band.lo_y - active_y).abs() <= crate::mesh::LEVEL_EPS
                                && band.hi_y > active_y + crate::mesh::LEVEL_EPS
                                && !upper_shown;
                            if upward_from_active {
                                let active_fade = self.fades.get(self.active).map_or(1.0, |f| f.cur);
                                ((multi_explode.0[5], multi_explode.0[13]), (active_fade * mesh_alpha, 0.0), true)
                            } else if mode == ViewMode::Oblique3d && route_stack_active {
                                let (op, rec) = if lower_shown && upper_shown {
                                    assets.floor_at(band.hi_y).map_or((1.0, 0.0), |i| (self.fades[i].cur, self.recedes[i].cur))
                                } else {
                                    (0.0, 0.0)
                                };
                                ((multi_explode.0[5], multi_explode.0[13]), (op * mesh_alpha, rec), false)
                            } else {
                                let (op, rec) = self.band_opacity(group);
                                ((multi_explode.0[5], multi_explode.0[13]), (op * mesh_alpha, rec), false)
                            }
                        }
                    };
                    if opacity <= HIDDEN {
                        flush_circ(run.take());
                        continue;
                    }
                    match &mut run {
                        Some((layer, c, o, ep, start, count))
                            if *layer == group.layer && *c == clipped && *o == (opacity, recede) && *ep == explode_params && *start + *count == group.start =>
                        {
                            *count += group.count;
                        }
                        _ => {
                            flush_circ(run.take());
                            run = Some((group.layer, clipped, (opacity, recede), explode_params, group.start, group.count));
                        }
                    }
                }
                flush_circ(run.take());
            }
            if any_clipped {
                out.clip_y = clip_plane;
            }
        }

        // Props: one draw per batch for each run of solid storeys at one recession, bottom-up.
        out.props.clear();
        out.rail.runs.clear();
        out.rail.instances.clear();
        out.rail.corridor = false;
        out.rail.tint = self.theme.route.linear();
        if !plan_only_view && mesh_alpha >= OPAQUE {
            let frames = &out.floors;
            let shown = |i: usize| frames[i].opacity > 0.5;
            let mut i = 0;
            while i < assets.floors.len() {
                if !shown(i) {
                    i += 1;
                    continue;
                }
                let recede = frames[i].recede;
                let lo = assets.floors[i].y;
                let mut end = i + 1;
                while end < assets.floors.len() && shown(end) && frames[end].recede == recede {
                    end += 1;
                }
                let hi = assets.floors[end - 1].y;
                for (batch, b) in assets.props.batches.iter().enumerate() {
                    let mut instances = b.range_between(lo, hi);
                    if crate::rail::ENABLED && !self.tracks.is_empty() && matches!(b.catalog, CatalogId::TrainCarCommuter | CatalogId::TrainCarExpress) {
                        // Split static draws, never rewrite the mapped-at-creation buffer.
                        for j in instances.clone() {
                            let prop = &b.instances[j as usize];
                            if self.tracks.iter().any(|t| assets.floor_of_level(t.level).is_some_and(|f| assets.floors[f].y == prop.floor_y) && t.near(prop)) {
                                if instances.start < j {
                                    out.props.push(PropDraw { catalog: b.catalog, batch, instances: instances.start..j, recede });
                                }
                                instances.start = j + 1;
                            }
                        }
                    }
                    if !instances.is_empty() {
                        out.props.push(PropDraw { catalog: b.catalog, batch, instances, recede });
                    }
                }
                i = end;
            }
            if let Some(rail) = self.rail.as_ref().filter(|_| crate::rail::ENABLED) {
                for &car in &rail.cars {
                    if let Some(f) = assets.floor_of_level(car.level).filter(|&f| shown(f)) {
                        out.rail.push(car, assets.floors[f].y, frames[f].recede);
                    }
                }
            }
        }

        let theme = &self.theme;
        let [r, g, b] = theme.backdrop;
        out.camera = camera;
        out.mode = self.camera.mode();
        out.cutaway = self.cutaway;
        out.explode = k;
        out.active_floor = self.active;
        out.time_s = self.time_s as f32;
        out.clear_color = [r, g, b, 1.0];
        out.light = theme.light;
        out.dark_remap = theme.dark_remap;
        out.plan_ink = 1.0 - camera.rig.lens.clamp(0.0, 1.0);
        out.route = ribbon.map(|mesh| {
            let upward_cut_along_m = mesh.upward_cut_along_m.unwrap_or(-1.0);
            RouteFrame {
                mesh,
                generation: self.ribbon_generation,
                progress_m: self.route_progress_m,
                color: theme.route.linear(),
                rim_color: theme.route_rim.linear(),
                done_color: theme.route_done.linear(),
                casing_color: theme.route_casing.linear(),
                origin_color: theme.route_origin.linear(),
                destination_color: theme.route_destination.linear(),
                xray_alpha: theme.route_xray_alpha,
                cue_along_m: self.route_cue_m,
                upward_cut_along_m,
            }
        });
        out.halo = self.halo.filter(|_| self.halo_alpha.cur > 0.002).and_then(|h| {
            // On a storey the view shows, or not at all: a halo must not hang over a cut-away floor.
            let floor = h.level.and_then(|level| self.assets.floor_of_level(level));
            if !floor.is_some_and(|f| self.is_floor_shown(f)) {
                return None;
            }
            let [east, north, _] = h.enu;
            let world_y = self.grounded_world_y(h.enu, floor);
            Some(HaloFrame {
                center: vec3(east, world_y + HALO_LIFT_M, -north),
                radius_m: h.radius_m.max(0.0),
                alpha: if h.stale { self.halo_alpha.cur * STALE_HALO_ALPHA_SCALE } else { self.halo_alpha.cur },
                color: if h.stale { theme.ink3.linear() } else { theme.route.linear() },
            })
        });
        out.highlight = self.selected.map(|(floor, feature)| Highlight { floor, feature, color: theme.selection.linear(), strength: theme.selection_strength });
        self.fill_pip_into(&mut out.pip);
    }

    fn pip_ribbon(&mut self, lower_y_m: f32, upper_y_m: f32) -> Option<Arc<RibbonMesh>> {
        let route = self.route.as_ref()?;
        let key = PipRibbonKey { lower_y: lower_y_m.to_bits(), upper_y: upper_y_m.to_bits() };
        match &self.pip_ribbon {
            Some((cached, mesh)) if *cached == key => Some(mesh.clone()),
            _ => {
                let params = RibbonParams::new(ViewMode::Oblique3d, 1.0, lower_y_m, upper_y_m).single_floor(false).upward_clip(0.0);
                let mut mesh = build_ribbon_where(route, &params, |y| y >= lower_y_m - crate::mesh::LEVEL_EPS && y <= upper_y_m + crate::mesh::LEVEL_EPS);
                // Frozen chevrons inside the cutaway PiP (no 60 Hz chevron animation).
                mesh.chevron_speed_mps = 0.0;
                let mesh = Arc::new(mesh);
                self.pip_ribbon = Some((key, mesh.clone()));
                self.pip_ribbon_generation += 1;
                Some(mesh)
            }
        }
    }

    fn pip_traveller_world(&self, plan: &TransitionPlan, progress_q_m: f32) -> Option<Vec3> {
        // Interpolate along the route at quantized progress when approaching/on/exiting the transition.
        if let Some(route) = &self.route {
            if progress_q_m >= 0.0 && progress_q_m >= (plan.start_m as f32) - 8.0 && progress_q_m <= (plan.end_m as f32) + 8.0 {
                for pair in route.points.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    if progress_q_m >= a.dist_m && progress_q_m <= b.dist_m {
                        let span = (b.dist_m - a.dist_m).max(1e-5);
                        let t = ((progress_q_m - a.dist_m) / span).clamp(0.0, 1.0);
                        let e = a.enu[0] + (b.enu[0] - a.enu[0]) * t;
                        let n = a.enu[1] + (b.enu[1] - a.enu[1]) * t;
                        let u = a.enu[2] + (b.enu[2] - a.enu[2]) * t;
                        return Some(vec3(e, u + HALO_LIFT_M + 0.18, -n));
                    }
                }
            }
        }
        if let Some([e, n, u]) = self.pip_traveller_enu {
            let p = vec3(e, u, -n);
            if p.y >= plan.anchors.lower_y_m - 1.0 && p.y <= plan.anchors.upper_y_m + 3.0 {
                return Some(vec3(p.x, p.y + HALO_LIFT_M + 0.18, p.z));
            }
        }
        None
    }

    #[inline(never)]
    fn push_pip_chunk(
        chunk: &crate::mesh::MeshChunk,
        mesh: u32,
        recede: f32,
        slab_y: f32,
        band_range: Option<(f32, f32)>,
        opaque_out: &mut Vec<DrawItem>,
        glass_out: &mut Vec<DrawItem>,
    ) {
        let model = chunk.model;
        let normal_matrix = model.normal_matrix();
        let eps = crate::mesh::LEVEL_EPS;
        let mut run: Option<(Layer, u32, u32)> = None;
        let mut flush = |r: Option<(Layer, u32, u32)>| {
            let Some((layer, first_index, index_count)) = r else { return };
            let item =
                DrawItem { mesh, first_index, index_count, model, normal_matrix, opacity: 1.0, highlight_feature: NO_HIGHLIGHT, recede, rail: false, slab_y };
            match layer {
                Layer::Opaque => opaque_out.push(item),
                Layer::Glass => glass_out.push(item),
            }
        };
        for group in &chunk.groups {
            if let Some((lo, hi)) = band_range {
                let visible = match group.band {
                    None => true,
                    Some(band) if band.hi_y == f32::NEG_INFINITY => true,
                    Some(band) if band.is_storey() => band.lo_y >= lo - eps && band.lo_y <= hi + eps,
                    Some(band) => band.lo_y <= hi + eps && band.hi_y >= lo - eps,
                };
                if !visible {
                    flush(run.take());
                    continue;
                }
            }
            match &mut run {
                Some((layer, start, count)) if *layer == group.layer && *start + *count == group.start => *count += group.count,
                _ => {
                    flush(run.take());
                    run = Some((group.layer, group.start, group.count));
                }
            }
        }
        flush(run.take());
    }

    /// Populates `out` for the live 3D cutaway PiP pass with zero steady-state heap allocations.
    #[inline(never)]
    fn fill_pip_into(&mut self, out: &mut PipFrame) {
        out.clock_s = self.label_clock_s as f32;
        out.min_redraw_interval_s = self.thermal_tier.pip_min_redraw_interval_s();
        out.frozen = self.thermal_tier.pip_frozen();
        if !self.pip_config.is_valid_active() {
            out.reset_inactive();
            return;
        }
        let Some(plan_ref) = self.pip_plan.as_ref() else {
            out.reset_inactive();
            return;
        };
        let target_px = self.pip_config.target_px(self.viewport.scale_factor);
        let ready = self.is_pip_plan_ready(plan_ref);
        let lower_y_m = plan_ref.anchors.lower_y_m;
        let upper_y_m = plan_ref.anchors.upper_y_m;
        let from_floor = plan_ref.readiness.from_floor;
        let to_floor = plan_ref.readiness.to_floor;
        let is_elevator = plan_ref.key.kind == ConnectorViewKind::Elevator;
        let transition_index = plan_ref.key.transition_index as u32;

        out.active = true;
        out.ready = ready;
        out.is_elevator = is_elevator;
        out.transition_index = transition_index;
        out.rect_pt = self.pip_config.rect_pt;
        out.target_px = target_px;
        out.corner_radius_pt = self.pip_config.corner_radius_pt;
        out.viewport_pt = self.viewport.size_pt();
        out.opaque.clear();
        out.opaque_cutback.clear();
        out.glass.clear();
        out.route = None;
        out.halo = None;

        if !ready {
            return;
        }

        let camera = plan_ref.inset_snapshot(target_px[0], target_px[1]);
        let (cut_plane, cut_origin) = compute_cutback_plane(plan_ref);
        let cache_key = PipCacheKey::build(
            target_px,
            plan_ref,
            self.active,
            self.route_progress_m,
            self.theme.dark_remap,
            self.ready_3d_floors_mask(),
            self.assets.circulation_3d_ready,
        );
        let progress_q = quantize_progress_m(self.route_progress_m);
        let progress_q_m = if progress_q >= 0 { progress_q as f32 * PIP_PROGRESS_STEP_M } else { -1.0 };
        let traveller_world = self.pip_traveller_world(plan_ref, progress_q_m);

        let pip_ribbon = self.pip_ribbon(lower_y_m, upper_y_m);

        let assets = &*self.assets;
        let frustum = Frustum::from_view_proj(&camera.view_proj);
        let theme = &self.theme;
        let eps = crate::mesh::LEVEL_EPS;

        // Emit storeys spanning `[lower_y_m, upper_y_m]` (top-down, true 1:1 scale) into
        // `out.opaque_cutback` so `fs_lit_pip` slices camera-side overhang while keeping
        // the lower slab and far-side upper landing intact.
        for i in (0..assets.floors.len()).rev() {
            let floor = &assets.floors[i];
            if floor.y < lower_y_m - eps || floor.y > upper_y_m + eps {
                continue;
            }
            if !self.is_floor_3d_ready(i) {
                continue;
            }
            let is_endpoint = Some(i) == from_floor || Some(i) == to_floor || (floor.y - lower_y_m).abs() <= eps || (floor.y - upper_y_m).abs() <= eps;
            let recede = if is_endpoint { 0.0 } else { 0.35 };
            let slab_y = floor.y;
            for mesh in floor.meshes.clone() {
                let chunk = &assets.meshes[mesh as usize];
                if frustum.intersects(&chunk.bounds) {
                    Self::push_pip_chunk(chunk, mesh, recede, slab_y, None, &mut out.opaque_cutback, &mut out.glass);
                }
            }
        }

        // Emit circulation touching `[lower_y_m, upper_y_m]` at true scale into `out.opaque` / `out.glass`
        // (never cut back by `fs_lit_pip` so treads, handrails, landings, and cabs stay 100% solid).
        for mesh in assets.circulation.clone() {
            let chunk = &assets.meshes[mesh as usize];
            if frustum.intersects(&chunk.bounds) {
                Self::push_pip_chunk(chunk, mesh, 0.0, NO_SLAB, Some((lower_y_m, upper_y_m)), &mut out.opaque, &mut out.glass);
            }
        }

        out.camera = camera;
        out.cut_plane = cut_plane;
        out.cut_origin = cut_origin;
        out.cache_key = cache_key;
        out.route = pip_ribbon.map(|mesh| RouteFrame {
            mesh,
            generation: self.pip_ribbon_generation,
            progress_m: progress_q_m,
            color: theme.route.linear(),
            rim_color: theme.route_rim.linear(),
            done_color: theme.route_done.linear(),
            casing_color: theme.route_casing.linear(),
            origin_color: theme.route_origin.linear(),
            destination_color: theme.route_destination.linear(),
            xray_alpha: theme.route_xray_alpha,
            cue_along_m: -1.0,
            upward_cut_along_m: -1.0,
        });
        out.halo = traveller_world.map(|center| HaloFrame { center, radius_m: PIP_BEACON_RADIUS_M, alpha: 0.92, color: theme.route.linear() });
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
        let (mut scratch, mut labels) = (LabelScratch::default(), Vec::new());
        self.visible_labels(&options.labels, &mut scratch, &mut labels);
        self.pick_among(px, py, options, &labels)
    }

    /// [`pick_with`](Self::pick_with) against the labels a frame drew, as
    /// [`visible_labels`](Self::visible_labels) gave them: a host taps what
    /// it sees. A pass of its own would not remember how the last frames
    /// stacked the floor tags, and could find a label the frame hid. The
    /// label nearest the tap answers, a floor tag included: a tap on a floor
    /// tag picks nothing, neither a POI label it hides nor the room under it.
    pub fn pick_among(&self, px: f32, py: f32, options: &PickOptions, drawn: &[VisibleLabel]) -> Option<PickResult> {
        if !(px.is_finite() && py.is_finite()) {
            return None;
        }
        let camera = self.camera.snapshot(self.explode.cur);
        let ray = camera.screen_ray(px, py);
        let visible = (0..self.assets.floors.len()).filter(|&i| self.is_floor_shown(i)).map(|i| (i, self.floor_offset(i)));
        let label = self.label_under(px, py, options, drawn);
        if label == Some(LabelUnder::FloorTag) {
            return None;
        }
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
        let Some(LabelUnder::Poi(source, poi, poi_id)) = label else { return unit };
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

    /// The drawn label nearest `(px, py)` within the hit radius.
    fn label_under(&self, px: f32, py: f32, options: &PickOptions, drawn: &[VisibleLabel]) -> Option<LabelUnder> {
        let reach = options.hit_radius_pt * options.hit_radius_pt;
        let (_, source) = drawn
            .iter()
            .filter(|label| !label.leaving)
            .filter_map(|label| {
                let source = *self.assets.labels.get(label.source as usize)?;
                if matches!(source.kind, LabelKind::Building(_)) {
                    return None;
                }
                let d2 = (label.x - px).powi(2) + (label.y - py).powi(2);
                (d2 <= reach).then_some((d2, source))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let LabelKind::Poi(poi) = source.kind else { return Some(LabelUnder::FloorTag) };
        Some(LabelUnder::Poi(source, poi, self.assets.poi_ids.get(poi as usize)?.clone()))
    }

    /// True when the traveller is currently on a vertical elevator ride (either
    /// explicitly flagged by active navigation or on a steep route segment).
    fn is_on_elevator(&self, enu: [f32; 3]) -> bool {
        if self.riding_elevator {
            return true;
        }
        let Some(route) = &self.route else { return false };
        if self.route_progress_m >= 0.0 {
            let mut matched = false;
            for pair in route.points.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                if self.route_progress_m >= a.dist_m - 1e-3 && self.route_progress_m <= b.dist_m + 1e-3 {
                    matched = true;
                    if crate::route::is_steep(Vec3::from_enu(a.enu), Vec3::from_enu(b.enu)) {
                        return true;
                    }
                }
            }
            if matched {
                return false;
            }
        }
        for pair in route.points.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if crate::route::is_steep(Vec3::from_enu(a.enu), Vec3::from_enu(b.enu)) {
                let z_lo = a.enu[2].min(b.enu[2]) - 0.1;
                let z_hi = a.enu[2].max(b.enu[2]) + 0.1;
                if enu[2] >= z_lo && enu[2] <= z_hi {
                    let dx = enu[0] - a.enu[0];
                    let dy = enu[1] - a.enu[1];
                    if dx * dx + dy * dy <= 2.5 * 2.5 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Exploded world `y` for the traveller dot and accuracy halo, grounded to
    /// the visible cutaway geometry in 3D oblique views so elevator rides and
    /// clipped climbs never float in empty cut-away air.
    fn grounded_world_y(&self, enu: [f32; 3], floor: Option<usize>) -> f32 {
        let k = self.explode.cur;
        let raw_y = enu[2] * k;
        if self.camera.mode() != ViewMode::Oblique3d {
            return raw_y;
        }
        let on_elevator = self.is_on_elevator(enu);
        if self.single_floor_3d() {
            if let Some(f) = floor.filter(|&f| self.is_floor_shown(f)) {
                let floor_y = self.assets.floors[f].y * k;
                if on_elevator {
                    return floor_y;
                }
                return raw_y.clamp(floor_y, floor_y + UPWARD_CLIP_HEIGHT_M);
            }
            return raw_y;
        }
        match self.cutaway {
            CutawayMode::Stack | CutawayMode::RouteStack => {
                let mut min_shown_y = f32::INFINITY;
                let mut max_shown_y = f32::NEG_INFINITY;
                for (i, f) in self.assets.floors.iter().enumerate() {
                    if self.is_floor_shown(i) {
                        let fy = f.y * k;
                        min_shown_y = min_shown_y.min(fy);
                        max_shown_y = max_shown_y.max(fy);
                    }
                }
                if !min_shown_y.is_finite() || !max_shown_y.is_finite() {
                    return raw_y;
                }
                let hi = if on_elevator { max_shown_y } else { max_shown_y + UPWARD_CLIP_HEIGHT_M };
                raw_y.clamp(min_shown_y, hi)
            }
            CutawayMode::StackGhost => {
                let mut min_vis_y = f32::INFINITY;
                let mut max_vis_y = f32::NEG_INFINITY;
                for (i, f) in self.assets.floors.iter().enumerate() {
                    if self.fades[i].goal > HIDDEN {
                        let fy = f.y * k;
                        min_vis_y = min_vis_y.min(fy);
                        max_vis_y = max_vis_y.max(fy);
                    }
                }
                if !min_vis_y.is_finite() || !max_vis_y.is_finite() {
                    return raw_y;
                }
                raw_y.clamp(min_vis_y, max_vis_y)
            }
            CutawayMode::SingleFloor => raw_y,
        }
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
        let floor = position.level.and_then(|level| self.assets.floor_of_level(level));
        let world_y = self.grounded_world_y(position.enu, floor);
        // Elevations spread with the storeys, as the circulation and the ribbon do.
        let world = |east: f32, north: f32| vec3(east, world_y, -north);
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
            &self.assets.label_em_widths,
            &camera,
            |floor| self.is_floor_shown(floor).then(|| floors[floor].y * (k - 1.0)),
            |floor| floors.get(floor).map(|f| f.slab_hull),
            self.active,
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
    /// that are drawn. The host's [`markers`](Self::markers) claim their room
    /// first, and those on show are left in
    /// [`scratch.visible_markers()`](LabelScratch::visible_markers).
    pub fn visible_labels(&self, options: &LabelOptions, scratch: &mut LabelScratch, out: &mut Vec<VisibleLabel>) {
        let camera = self.camera.snapshot(self.explode.cur);
        let k = self.explode.cur;
        let floors = &self.assets.floors;
        let floor_tags = self.camera.mode() == ViewMode::Oblique3d;
        let spreading = self.explode.cur != self.explode.goal;
        project_visible_labels_with_hulls(
            &self.assets.labels,
            &self.assets.label_em_widths,
            &self.markers,
            &self.result_set,
            &camera,
            |floor| self.is_floor_shown(floor).then(|| floors[floor].y * (k - 1.0)),
            |floor| floors.get(floor).map(|f| f.slab_hull),
            self.active,
            floors.len(),
            |floor| self.is_floor_shown(floor).then(|| floors[floor].y * k),
            |floor| floors.get(floor).map(|f| &f.slab),
            self.trip_active.then_some(self.route.as_ref()).flatten(),
            self.route_progress_m,
            k,
            |y| self.assets.floor_at(y).is_some_and(|f| self.is_floor_shown(f)),
            (!self.reduced_motion).then_some(self.label_clock_s),
            options,
            |source| floor_tags || !matches!(source.kind, LabelKind::Floor(_)),
            spreading,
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

/// True when `route` walks on `floor` or uses a non-steep connector
/// (stairs/escalator/ramp) landing on `floor`. Steep express-elevator
/// pass-through storeys with no walked leg stay hidden.
fn route_touches_floor_in(assets: &SceneAssets, route: Option<&RoutePath>, floor: usize) -> bool {
    let Some(route) = route else { return false };
    if route.legs.iter().any(|leg| assets.floor_of_level(leg.level) == Some(floor)) {
        return true;
    }
    let Some(y) = assets.floors.get(floor).map(|f| f.y) else { return false };
    let near_floor = |fy: f32| (fy - y).abs() <= crate::mesh::LEVEL_EPS;
    if route.legs.is_empty() {
        if let (Some(first), Some(last)) = (route.points.first(), route.points.last()) {
            if near_floor(first.hop_floor_y[0]) || near_floor(last.hop_floor_y[1]) {
                return true;
            }
        }
    }
    route.points.windows(2).any(|pair| {
        let (prev, p) = (&pair[0], &pair[1]);
        !crate::route::is_steep(Vec3::from_enu(prev.enu), Vec3::from_enu(p.enu)) && (near_floor(p.hop_floor_y[0]) || near_floor(p.hop_floor_y[1]))
    })
}

/// Interpolates world `(x, z)` along `route.points` at cumulative distance `dist_m` (zero allocations).
fn route_xz_at_dist(route: &RoutePath, dist_m: f32) -> [f32; 2] {
    let Some(first) = route.points.first() else { return [0.0, 0.0] };
    if dist_m <= first.dist_m || route.points.len() == 1 {
        return [first.enu[0], -first.enu[1]];
    }
    for pair in route.points.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if dist_m <= b.dist_m {
            let span = (b.dist_m - a.dist_m).max(1e-5);
            let t = ((dist_m - a.dist_m) / span).clamp(0.0, 1.0);
            let e = a.enu[0] + (b.enu[0] - a.enu[0]) * t;
            let n = a.enu[1] + (b.enu[1] - a.enu[1]) * t;
            return [e, -n];
        }
    }
    let last = route.points.last().unwrap_or(first);
    [last.enu[0], -last.enu[1]]
}

/// True when `bounds` intersects the horizontal disc around `center_xz` of radius `radius_m`.
fn aabb_intersects_portal_xz(b: &Aabb, center_xz: [f32; 2], radius_m: f32) -> bool {
    if b.is_empty() || radius_m <= 0.0 {
        return false;
    }
    let dx = (center_xz[0] - b.max.x).max(b.min.x - center_xz[0]).max(0.0);
    let dz = (center_xz[1] - b.max.z).max(b.min.z - center_xz[1]).max(0.0);
    dx * dx + dz * dz <= radius_m * radius_m
}

/// Emits contiguous `Layer::Opaque` index runs of `chunk` into `opaque_out`.
#[allow(clippy::too_many_arguments)]
fn push_portal_chunks(
    chunk: &MeshChunk,
    mesh: u32,
    model: Mat4,
    normal_matrix: Mat4,
    opacity: f32,
    highlight_feature: u32,
    recede: f32,
    rail: bool,
    slab_y: f32,
    opaque_out: &mut Vec<DrawItem>,
) {
    let mut run: Option<(u32, u32)> = None;
    let mut flush = |r: Option<(u32, u32)>| {
        let Some((first_index, index_count)) = r else { return };
        opaque_out.push(DrawItem { mesh, first_index, index_count, model, normal_matrix, opacity, highlight_feature, recede, rail, slab_y });
    };
    for group in &chunk.groups {
        if group.layer != Layer::Opaque {
            flush(run.take());
            continue;
        }
        match &mut run {
            Some((start, count)) if *start + *count == group.start => *count += group.count,
            _ => {
                flush(run.take());
                run = Some((group.start, group.count));
            }
        }
    }
    flush(run.take());
}

/// Exact minimum `outdoor_haze` across all `(x, z)` points in `bounds`, mirroring `mesh.wgsl::outdoor_haze`.
/// When `>= 0.98`, every fragment in the chunk is dissolved into the backdrop and can be skipped cleanly.
fn chunk_min_outdoor_haze(bounds: &Aabb, haze_box: [f32; 4], haze_outer_half: [f32; 2]) -> f32 {
    if haze_outer_half[0] <= 0.0 || haze_outer_half[1] <= 0.0 {
        return 0.0;
    }
    let cx = haze_box[0];
    let cz = haze_box[1];
    let inner_hx = haze_box[2];
    let inner_hz = haze_box[3];
    let closest_x = cx.clamp(bounds.min.x, bounds.max.x);
    let closest_z = cz.clamp(bounds.min.z, bounds.max.z);
    let rel_x = (closest_x - cx).abs();
    let rel_z = (closest_z - cz).abs();
    let margin_x = (haze_outer_half[0] - inner_hx).max(1.0);
    let margin_z = (haze_outer_half[1] - inner_hz).max(1.0);
    let norm_x = (rel_x - inner_hx).max(0.0) / margin_x;
    let norm_z = (rel_z - inner_hz).max(0.0) / margin_z;
    let r = norm_x.hypot(norm_z);
    crate::blend::smoothstep(OUTDOOR_HAZE_INNER_RATIO, 1.0, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::FloorAsset;
    use crate::glb::{FeatureTable, PickSoup};
    use crate::labels::{LabelSource, SlabHull, SlabMask};
    use crate::pick::PickIndex;

    /// One room (feature 0) as wide as `bounds`, on the floor plane, for the pick index.
    fn room(bounds: Aabb) -> PickSoup {
        let half = 64.0f32;
        let q = |v: f32| (v / half * 32_767.0).round() as i16;
        let p = |x: f32, z: f32| [q(x), 0, q(z)];
        let (a, b, c, d) = (p(bounds.min.x, bounds.min.z), p(bounds.max.x, bounds.min.z), p(bounds.max.x, bounds.max.z), p(bounds.min.x, bounds.max.z));
        PickSoup { model: Mat4::scale(Vec3::splat(half)), triangles: vec![[a, b, c], [a, c, d]], features: vec![0, 0] }
    }

    fn storey(ordinal: i32, bounds: Aabb) -> FloorAsset {
        FloorAsset {
            group: 0,
            level: 0,
            levels: vec![0],
            short_name: format!("{}F", ordinal + 1),
            buildings: Vec::new(),
            ordinal,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds,
            slab_bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        }
    }

    /// Two storeys of two buildings side by side, both on show in 3D, and three labels placed so that the
    /// settled 3D view projects them to these points: the lower storey's floor tag, the upper one's 15 pt
    /// below it (in its crossing band, a little nearer to ending one box below it), and a landmark POI
    /// where that tag ends, one box below the lower one. Labels `[lower tag, upper tag, POI]`. The lower
    /// storey is one room, named by that POI, under all of them.
    fn crossing_tags_scene() -> Scene {
        let bounds = Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 3.0, 30.0) };
        let floors = vec![storey(0, bounds), storey(1, bounds)];
        let build = |labels: Vec<LabelSource>| {
            let assets = SceneAssets {
                floors: floors.clone(),
                labels,
                bounds,
                poi_ids: vec!["poi-hidden".to_owned()],
                pick: PickIndex::build(vec![vec![room(bounds)], Vec::new()]),
                unit_pois: [((0, 0), 0)].into_iter().collect(),
                poi_units: vec![Some((0, 0))],
                ..SceneAssets::default()
            };
            let mut scene = Scene::new(Arc::new(assets), 1280, 800);
            scene.set_cutaway_mode(CutawayMode::Stack);
            scene.set_explode(1.0);
            scene.set_mode(ViewMode::Oblique3d);
            scene.frame_station();
            scene.settle();
            scene
        };
        // Where a point of the screen is on the storeys' plane, under the label's lift.
        let lift = LabelOptions::default().lift_m;
        let camera = build(Vec::new()).camera().snapshot(1.0);
        let at = |x: f32, y: f32| {
            let ray = camera.screen_ray(x, y);
            ray.at((lift - ray.origin.y) / ray.dir.y) - vec3(0.0, lift, 0.0)
        };
        build(vec![
            LabelSource { kind: LabelKind::Floor(0), position: at(640.0, 400.0), floor: 0, tier: 0, priority: 1.0e6 },
            LabelSource { kind: LabelKind::Floor(1), position: at(640.0, 415.0), floor: 1, tier: 0, priority: 1.0e6 },
            LabelSource { kind: LabelKind::Poi(0), position: at(640.0, 426.0), floor: 0, tier: 0, priority: 1.0 },
        ])
    }

    #[test]
    fn a_tap_on_a_floor_tag_never_reaches_the_poi_label_it_hides() {
        let scene = crossing_tags_scene();
        let options = PickOptions::default();
        // A pass on its own, as a tap used to make: it holds the upper tag back where it would end, and draws the POI.
        let anchors = scene.labels(&options.labels);
        assert!((anchors[0].y - 400.0).abs() < 0.05 && (anchors[2].y - 426.0).abs() < 0.05, "{anchors:?}");
        assert!(!anchors[1].visible && anchors[2].visible, "{anchors:?}");
        // The first frame holds the upper tag back while the view is new; the next, as still as the first,
        // draws it one box below the lower one, over the POI, whose label it hides.
        let (mut scratch, mut drawn) = (LabelScratch::default(), Vec::new());
        for _ in 0..2 {
            scene.visible_labels(&options.labels, &mut scratch, &mut drawn);
        }
        let tag = drawn.iter().find(|l| l.source == 1).expect("the upper tag is drawn");
        assert!((tag.y - 426.0).abs() < 0.05 && drawn.iter().all(|l| l.source != 2), "{drawn:?}");
        // The room is there to be picked beside the labels.
        let room = scene.pick_among(tag.x + 200.0, tag.y, &options, &drawn).expect("the room is under the tap");
        assert_eq!((room.feature, room.poi_id.as_deref()), (Some(0), Some("poi-hidden")));
        // A tap on that tag is a tap on the tag: nothing under it is picked, neither the room nor the hidden POI.
        assert_eq!(scene.pick_among(tag.x, tag.y, &options, &drawn), None);
        // The nearest label drawn answers: a POI label 20 pt beside the tag is reached past its edge, not through the tag.
        let beside = VisibleLabel { source: 2, x: tag.x + 20.0, ..*tag };
        let both = [*tag, beside];
        assert_eq!(scene.pick_among(tag.x + 2.0, tag.y, &options, &both), None);
        let hit = scene.pick_among(tag.x + 18.0, tag.y, &options, &both).expect("the POI's label is in reach");
        assert_eq!(hit.poi_id.as_deref(), Some("poi-hidden"));
    }

    #[test]
    fn following_a_traveller_never_holds_a_floor_tag_back() {
        // The camera glides after a traveller walking east, its bearing, tilt and zoom steady: the view
        // only slides, so the upper tag waiting in its crossing band is drawn all the way, as in a still view.
        let mut scene = crossing_tags_scene();
        let options = LabelOptions::default();
        let (mut scratch, mut drawn) = (LabelScratch::default(), Vec::new());
        let start = scene.camera().rig();
        let mut hidden = 0;
        for frame in 0..240 {
            let t = frame as f32 / 60.0;
            scene.camera_mut().follow(Some(start.x + 1.25 * t), Some(start.n), None);
            scene.tick(1.0 / 60.0);
            scene.visible_labels(&options, &mut scratch, &mut drawn);
            hidden += usize::from(drawn.iter().all(|l| l.source != 1));
        }
        assert!(scene.camera().rig().x > start.x + 3.0, "the view slid");
        assert!(hidden <= 1, "the upper tag was held back for {hidden} frames");
    }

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
            buildings: Vec::new(),
            ordinal: 0,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds,
            slab_bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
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

    #[test]
    fn route_stack_keeps_intermediate_stair_landing_storey_and_hides_express_elevator_passthrough() {
        use crate::mesh::{Band, IndexGroup, Layer, MeshChunk};
        use crate::route::{RouteLeg, RoutePoint};

        let bounds = Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 14.0, 30.0) };
        let make_floor = |idx: u16, y: f32| FloorAsset {
            group: 0,
            level: idx,
            levels: vec![idx],
            short_name: format!("{}F", idx + 1),
            buildings: Vec::new(),
            ordinal: i32::from(idx),
            y,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds: Aabb { min: vec3(-40.0, y, -30.0), max: vec3(40.0, y + 3.0, 30.0) },
            slab_bounds: Aabb { min: vec3(-40.0, y, -30.0), max: vec3(40.0, y + 3.0, 30.0) },
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        // Two stair circulation flights: 1F->2F and 2F->3F.
        let mut circ_chunk = MeshChunk::default();
        circ_chunk.model = Mat4::IDENTITY;
        circ_chunk.bounds = bounds;
        circ_chunk.groups = vec![
            IndexGroup { layer: Layer::Opaque, start: 0, count: 6, band: Some(Band { lo_y: 0.0, hi_y: 5.0 }) },
            IndexGroup { layer: Layer::Opaque, start: 6, count: 6, band: Some(Band { lo_y: 5.0, hi_y: 10.0 }) },
        ];
        let assets = Arc::new(SceneAssets {
            floors: vec![make_floor(0, 0.0), make_floor(1, 5.0), make_floor(2, 10.0)],
            meshes: vec![circ_chunk],
            circulation: 0..1,
            bounds,
            ..SceneAssets::default()
        });
        let mut scene = Scene::new(assets, 1280, 800);
        scene.set_mode(ViewMode::Oblique3d);
        scene.set_cutaway_mode(CutawayMode::RouteStack);
        scene.set_active_floor(0);

        // Multi-flight stair route: 1F -> stair1 -> 2F (walked == false, so 2F omitted from legs) -> stair2 -> 3F.
        let build_path = |pts: &[([f32; 3], [f32; 2])]| -> RoutePath {
            let mut dist = 0.0f32;
            let mut points = Vec::new();
            for (i, (enu, hop)) in pts.iter().enumerate() {
                if i > 0 {
                    let p = pts[i - 1].0;
                    dist += ((enu[0] - p[0]).powi(2) + (enu[1] - p[1]).powi(2) + (enu[2] - p[2]).powi(2)).sqrt();
                }
                points.push(RoutePoint { enu: *enu, dist_m: dist, hop_floor_y: *hop });
            }
            RoutePath {
                points,
                length_m: dist,
                // Walked legs only on 1F and 3F (2F landing has walked == false).
                legs: vec![RouteLeg { level: 0, points: 0..2, entry: None, exit: None }, RouteLeg { level: 2, points: 4..6, entry: None, exit: None }],
            }
        };

        let multi_stair = build_path(&[
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([10.0, 0.0, 0.0], [0.0, 0.0]),
            ([18.0, 0.0, 5.0], [0.0, 5.0]),
            ([26.0, 0.0, 10.0], [5.0, 10.0]),
            ([36.0, 0.0, 10.0], [10.0, 10.0]),
            ([40.0, 0.0, 10.0], [10.0, 10.0]),
        ]);
        scene.set_route(Some(multi_stair));
        scene.set_explode(1.6);
        scene.settle();
        assert!(scene.is_floor_shown(0), "1F origin must be shown");
        assert!(scene.is_floor_shown(1), "2F intermediate stair-landing storey must be shown in RouteStack");
        assert!(scene.is_floor_shown(2), "3F destination must be shown");
        let frame = scene.snapshot();
        // Both stair flights (1F->2F and 2F->3F) are emitted cleanly as opaque circulation (not clipped/floating).
        assert!(frame.opaque_clipped.is_empty(), "neither stair flight should clip when 2F is shown");
        let circ_indices: u32 = frame.opaque.iter().filter(|d| d.mesh == 0).map(|d| d.index_count).sum();
        assert_eq!(circ_indices, 12, "both stair flights (1F->2F and 2F->3F) must be drawn anchored");
        let route = frame.route.as_ref().expect("route frame");
        assert_eq!(route.mesh.runs, 1, "continuous multi-flight stair ribbon across 1F -> 2F -> 3F");
        assert!(route.upward_cut_along_m < 0.0, "no cutaway slice when all stair storeys are shown");

        // Express elevator with steep pass-through node at 2F (walked == false): 2F stays hidden!
        let express_elevator = build_path(&[
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([10.0, 0.0, 0.0], [0.0, 0.0]),
            ([10.0, 0.0, 5.0], [0.0, 5.0]),
            ([10.0, 0.0, 10.0], [5.0, 10.0]),
            ([20.0, 0.0, 10.0], [10.0, 10.0]),
            ([24.0, 0.0, 10.0], [10.0, 10.0]),
        ]);
        scene.set_route(Some(express_elevator));
        scene.settle();
        assert!(scene.is_floor_shown(0), "1F shown");
        assert!(!scene.is_floor_shown(1), "express-elevator pass-through 2F must remain hidden");
        assert!(scene.is_floor_shown(2), "3F shown");
    }

    #[test]
    fn traveller_dot_and_halo_are_grounded_vertically_in_3d_cutaway_and_single_floor_views() {
        let bounds = Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 14.0, 30.0) };
        let make_floor = |idx: u16, y: f32| FloorAsset {
            group: 0,
            level: idx,
            levels: vec![idx],
            short_name: format!("{}F", idx + 1),
            buildings: Vec::new(),
            ordinal: i32::from(idx),
            y,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds: Aabb { min: vec3(-40.0, y, -30.0), max: vec3(40.0, y + 3.0, 30.0) },
            slab_bounds: Aabb { min: vec3(-40.0, y, -30.0), max: vec3(40.0, y + 3.0, 30.0) },
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        let assets = Arc::new(SceneAssets { floors: vec![make_floor(0, 0.0), make_floor(1, 5.0), make_floor(2, 10.0)], bounds, ..SceneAssets::default() });
        let mut scene = Scene::new(assets, 1280, 800);
        scene.set_mode(ViewMode::Oblique3d);
        scene.set_cutaway_mode(CutawayMode::SingleFloor);
        scene.set_active_floor(0);
        scene.settle();

        // 1. SingleFloor + elevator ride: mid-shaft z=3.5 m pins both dot & halo to active slab (0.0 m).
        scene.set_riding_elevator(true);
        let at_slab = scene.project_position(&UserPosition { enu: [10.0, 0.0, 0.0], level: Some(0), accuracy_m: 3.0, heading_deg: None }).unwrap();
        let mid_lift = scene.project_position(&UserPosition { enu: [10.0, 0.0, 3.5], level: Some(0), accuracy_m: 3.0, heading_deg: None }).unwrap();
        assert!((mid_lift.x - at_slab.x).abs() < 1e-3 && (mid_lift.y - at_slab.y).abs() < 1e-3, "elevator dot must stay seated on active slab");
        scene.set_position_halo(Some(PositionHalo { enu: [10.0, 0.0, 3.5], level: Some(0), radius_m: 3.0, alpha: 0.4, stale: false }));
        scene.settle();
        let halo = scene.snapshot().halo.expect("halo on active floor");
        assert!((halo.center.y - HALO_LIFT_M).abs() < 1e-4, "elevator halo must stay seated at slab + lift, got {}", halo.center.y);

        // 2. SingleFloor + stairs: clamps cleanly to [active_y, active_y + UPWARD_CLIP_HEIGHT_M].
        scene.set_riding_elevator(false);
        let stair_low = scene.project_position(&UserPosition { enu: [10.0, 0.0, -1.5], level: Some(0), accuracy_m: 3.0, heading_deg: None }).unwrap();
        assert!((stair_low.y - at_slab.y).abs() < 1e-3, "stair dot never sinks below active slab");
        let stair_clip =
            scene.project_position(&UserPosition { enu: [10.0, 0.0, UPWARD_CLIP_HEIGHT_M], level: Some(0), accuracy_m: 3.0, heading_deg: None }).unwrap();
        let stair_high = scene.project_position(&UserPosition { enu: [10.0, 0.0, 4.0], level: Some(0), accuracy_m: 3.0, heading_deg: None }).unwrap();
        assert!((stair_high.y - stair_clip.y).abs() < 1e-3, "stair dot clamps at upward clip plane");
        scene.set_position_halo(Some(PositionHalo { enu: [10.0, 0.0, 4.0], level: Some(0), radius_m: 3.0, alpha: 0.4, stale: false }));
        scene.settle();
        let halo_clip = scene.snapshot().halo.expect("halo clipped");
        assert!((halo_clip.center.y - (UPWARD_CLIP_HEIGHT_M + HALO_LIFT_M)).abs() < 1e-4, "stair halo clamps at clip plane, got {}", halo_clip.center.y);

        // 3. Stack (cutaway) with active=2F (5.0 m): 1F (0.0 m) & 2F (5.0 m) shown, 3F (10.0 m) hidden.
        scene.set_cutaway_mode(CutawayMode::Stack);
        scene.set_active_floor(1);
        scene.set_explode(1.5);
        scene.settle();
        let k = scene.explode();
        scene.set_riding_elevator(true);
        // Riding between shown 1F and 2F keeps full 3D exploded travel inside the hoistway.
        scene.set_position_halo(Some(PositionHalo { enu: [10.0, 0.0, 2.5], level: Some(0), radius_m: 3.0, alpha: 0.4, stale: false }));
        scene.settle();
        let mid_stack_halo = scene.snapshot().halo.expect("mid-stack halo");
        assert!((mid_stack_halo.center.y - (2.5 * k + HALO_LIFT_M)).abs() < 1e-3);
        // Riding upward toward hidden 3F clamps at max_shown_y (5.0 * k), never poking into cut-away air.
        scene.set_position_halo(Some(PositionHalo { enu: [10.0, 0.0, 8.0], level: Some(1), radius_m: 3.0, alpha: 0.4, stale: false }));
        scene.settle();
        let clamped_stack_halo = scene.snapshot().halo.expect("clamped stack halo");
        assert!((clamped_stack_halo.center.y - (5.0 * k + HALO_LIFT_M)).abs() < 1e-3);

        // 4. StackGhost: allows full travel up to ghosted 3F (10.0 * k), clamped against overshoot above 3F.
        scene.set_cutaway_mode(CutawayMode::StackGhost);
        scene.settle();
        let k_ghost = scene.explode();
        scene.set_position_halo(Some(PositionHalo { enu: [10.0, 0.0, 8.0], level: Some(1), radius_m: 3.0, alpha: 0.4, stale: false }));
        scene.settle();
        let ghost_halo = scene.snapshot().halo.expect("ghost halo");
        assert!((ghost_halo.center.y - (8.0 * k_ghost + HALO_LIFT_M)).abs() < 1e-3);
        scene.set_position_halo(Some(PositionHalo { enu: [10.0, 0.0, 14.0], level: Some(1), radius_m: 3.0, alpha: 0.4, stale: false }));
        scene.settle();
        let ghost_top = scene.snapshot().halo.expect("ghost top clamped");
        assert!((ghost_top.center.y - (10.0 * k_ghost + HALO_LIFT_M)).abs() < 1e-3);
    }

    #[test]
    fn stale_gpu_halo_uses_muted_slate_ink3_and_subdued_alpha() {
        let bounds = Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 4.0, 30.0) };
        let floor = FloorAsset {
            group: 0,
            level: 0,
            levels: vec![0],
            short_name: "1F".into(),
            buildings: Vec::new(),
            ordinal: 0,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds,
            slab_bounds: bounds,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        let mut scene = Scene::new(Arc::new(SceneAssets { floors: vec![floor], bounds, ..SceneAssets::default() }), 390, 844);
        scene.settle();

        scene.set_position_halo(Some(PositionHalo { enu: [2.0, 3.0, 0.0], level: Some(0), radius_m: 5.0, alpha: 0.22, stale: false }));
        scene.settle_halo();
        let fresh = scene.snapshot().halo.expect("fresh halo");
        assert_eq!(fresh.color, scene.theme().route.linear());
        assert!((fresh.alpha - 0.22).abs() < 1e-5);

        scene.set_position_halo(Some(PositionHalo { enu: [2.0, 3.0, 0.0], level: Some(0), radius_m: 5.0, alpha: 0.22, stale: true }));
        let stale = scene.snapshot().halo.expect("stale halo");
        assert_eq!(stale.color, scene.theme().ink3.linear(), "stale GPU halo must use theme.ink3 muted slate");
        assert_ne!(stale.color, scene.theme().route.linear());
        assert!(stale.alpha < fresh.alpha && stale.alpha > 0.0, "stale halo alpha {} should be subdued below {}", stale.alpha, fresh.alpha);
    }

    #[test]
    fn off_route_tether_rebuilds_only_on_quarter_metre_move() {
        let bounds = Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 4.0, 30.0) };
        let floor = FloorAsset {
            group: 0,
            level: 0,
            levels: vec![0],
            short_name: "1F".into(),
            buildings: Vec::new(),
            ordinal: 0,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds,
            slab_bounds: bounds,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        let mut scene = Scene::new(Arc::new(SceneAssets { floors: vec![floor], bounds, ..SceneAssets::default() }), 390, 844);
        let route = RoutePath {
            points: vec![
                crate::route::RoutePoint { enu: [0.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                crate::route::RoutePoint { enu: [20.0, 0.0, 0.0], dist_m: 20.0, hop_floor_y: [0.0, 0.0] },
            ],
            length_m: 20.0,
            legs: Vec::new(),
        };
        scene.set_route(Some(route));
        let snap0 = scene.snapshot();
        let gen0 = snap0.route.as_ref().unwrap().generation;
        assert_eq!(snap0.route.as_ref().unwrap().mesh.vertices.iter().filter(|v| v.is_tether()).count(), 0);

        // Setting a tether rebuilds the ribbon once and appends 4 tether vertices.
        scene.set_off_route_tether(Some(OffRouteTether { raw_enu: [5.0, 3.0, 0.0], matched_enu: [5.0, 0.0, 0.0], level: Some(0) }));
        let snap1 = scene.snapshot();
        let gen1 = snap1.route.as_ref().unwrap().generation;
        assert!(gen1 > gen0);
        assert_eq!(snap1.route.as_ref().unwrap().mesh.vertices.iter().filter(|v| v.is_tether()).count(), 4);

        // Moving < 0.25 m must NOT rebuild or bump generation.
        scene.set_off_route_tether(Some(OffRouteTether { raw_enu: [5.15, 3.0, 0.0], matched_enu: [5.10, 0.0, 0.0], level: Some(0) }));
        let snap2 = scene.snapshot();
        assert_eq!(snap2.route.as_ref().unwrap().generation, gen1);
        assert!(Arc::ptr_eq(&snap1.route.as_ref().unwrap().mesh, &snap2.route.as_ref().unwrap().mesh));

        // Moving >= 0.25 m rebuilds cleanly.
        scene.set_off_route_tether(Some(OffRouteTether { raw_enu: [5.40, 3.0, 0.0], matched_enu: [5.0, 0.0, 0.0], level: Some(0) }));
        let snap3 = scene.snapshot();
        assert!(snap3.route.as_ref().unwrap().generation > gen1);
        assert_eq!(snap3.route.as_ref().unwrap().mesh.vertices.iter().filter(|v| v.is_tether()).count(), 4);

        // Clearing the tether restores the base ribbon with 0 tether vertices.
        scene.set_off_route_tether(None);
        let snap4 = scene.snapshot();
        assert_eq!(snap4.route.as_ref().unwrap().mesh.vertices.iter().filter(|v| v.is_tether()).count(), 0);
    }

    #[test]
    fn sibling_building_floors_align_by_elevation_proximity_not_raw_ordinal() {
        use crate::route::RoutePoint;

        let bounds = Aabb { min: vec3(-60.0, -5.0, -30.0), max: vec3(60.0, 12.0, 30.0) };
        let wing_floor = |idx: u16, building: &str, short: &str, ordinal: i32, y: f32, x0: f32, x1: f32| FloorAsset {
            group: idx,
            level: idx,
            levels: vec![idx],
            short_name: short.to_owned(),
            buildings: vec![building.to_owned()],
            ordinal,
            y,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds: Aabb { min: vec3(x0, y, -20.0), max: vec3(x1, y + 3.0, 20.0) },
            slab_bounds: Aabb { min: vec3(x0, y, -20.0), max: vec3(x1, y + 3.0, 20.0) },
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        // Wing A: 1F (ordinal 0, z = 0.0) and 2F (ordinal 1, z = 5.0)
        // Wing B: GF (ordinal 1, z = 0.8 -> within +-1.5 m of Wing A 1F despite mismatched ordinal!)
        // Wing C (hillside): 1F (ordinal 0, z = 6.0 -> same ordinal as Wing A 1F, but 6.0 m > 1.5 m away!)
        let floors = vec![
            wing_floor(0, "wing-a", "1F", 0, 0.0, -50.0, -10.0),
            wing_floor(1, "wing-b", "GF", 1, 0.8, -10.0, 30.0),
            wing_floor(2, "wing-a", "2F", 1, 5.0, -50.0, -10.0),
            wing_floor(3, "wing-c", "1F", 0, 6.0, 30.0, 60.0),
        ];
        let assets = Arc::new(SceneAssets { floors, bounds, ..SceneAssets::default() });
        let mut scene = Scene::new(assets, 1280, 800);
        scene.set_active_floor(0); // Wing A 1F (y = 0.0)
        scene.settle();

        // Plan2d: Wing A 1F and Wing B GF align by elevation; Wing A 2F and Wing C 1F (6 m up) stay hidden.
        assert!(scene.is_floor_shown(0), "active Wing A 1F shown");
        assert!(scene.is_floor_shown(1), "Wing B GF within +-1.5 m aligns with Wing A 1F");
        assert!(!scene.is_floor_shown(2), "Wing A 2F (same building, +5 m) stays hidden");
        assert!(!scene.is_floor_shown(3), "Wing C 1F (same ordinal 0, but +6 m > 1.5 m) must NOT align");

        // 3D SingleFloor preserves the same physical elevation alignment.
        scene.set_mode(ViewMode::Oblique3d);
        scene.set_cutaway_mode(CutawayMode::SingleFloor);
        scene.settle();
        assert!(scene.is_floor_shown(0));
        assert!(scene.is_floor_shown(1));
        assert!(!scene.is_floor_shown(2));
        assert!(!scene.is_floor_shown(3));

        scene.set_route(Some(RoutePath {
            points: vec![
                RoutePoint { enu: [-15.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [5.0, 0.0, 0.8], dist_m: 20.0, hop_floor_y: [0.8, 0.8] },
            ],
            length_m: 20.0,
            legs: Vec::new(),
        }));
        for cutaway in [CutawayMode::Stack, CutawayMode::RouteStack] {
            scene.set_cutaway_mode(cutaway);
            for active in [2, 3] {
                scene.set_active_floor(active);
                scene.settle();
                let floors = scene.snapshot().floors;
                assert!(floors.iter().all(|floor| floor.state == FloorState::Opaque));
                assert_eq!([floors[0].recede, floors[1].recede], [0.38, 0.38], "{cutaway:?} active {active}");
            }
        }
    }

    fn basement_wings(split: f32) -> Scene {
        let bounds = Aabb { min: vec3(-40.0, -8.0, -30.0), max: vec3(40.0, 3.0, 30.0) };
        let wing =
            |level, building: &str, ordinal, y| FloorAsset { level, levels: vec![level], buildings: vec![building.to_owned()], y, ..storey(ordinal, bounds) };
        let floors = vec![wing(0, "A", -2, -8.0), wing(1, "B", -1, -split), wing(2, "A", -1, 0.0)];
        Scene::new(Arc::new(SceneAssets { floors, bounds, ..SceneAssets::default() }), 1280, 800)
    }

    #[test]
    fn split_level_basement_wings_share_visibility_and_color() {
        let mut scene = basement_wings(2.2);
        for active in [1, 2] {
            scene.set_active_floor(active);
            for (mode, cutaway) in [
                (ViewMode::Plan2d, CutawayMode::SingleFloor),
                (ViewMode::Oblique3d, CutawayMode::SingleFloor),
                (ViewMode::Oblique3d, CutawayMode::Stack),
                (ViewMode::Oblique3d, CutawayMode::StackGhost),
            ] {
                scene.set_mode(mode);
                scene.set_cutaway_mode(cutaway);
                scene.settle();
                let floors = scene.snapshot().floors;
                for wing in &floors[1..] {
                    assert_eq!((wing.state, wing.recede), (FloorState::Opaque, 0.0), "{mode:?} {cutaway:?} active {active}");
                }
                if cutaway.is_stack() {
                    assert_eq!((floors[0].state, floors[0].recede), (FloorState::Opaque, recession(1)));
                }
            }
        }
    }

    /// Side by side at ordinal 0: wing A at 0 m with a second floor above and a basement below, and wing B at
    /// `split`; the route walks from A into B.
    fn route_into_wing_b(split: f32, upper: f32) -> Scene {
        use crate::route::RoutePoint;

        let bounds = Aabb { min: vec3(-40.0, -5.0, -30.0), max: vec3(40.0, 9.0, 30.0) };
        let wing =
            |level, building: &str, ordinal, y| FloorAsset { level, levels: vec![level], buildings: vec![building.to_owned()], y, ..storey(ordinal, bounds) };
        let floors = vec![wing(0, "A", 0, 0.0), wing(1, "B", 0, split), wing(2, "A", 1, upper), wing(3, "A", -1, -5.0)];
        let mut scene = Scene::new(Arc::new(SceneAssets { floors, bounds, ..SceneAssets::default() }), 1280, 800);
        scene.set_route(Some(RoutePath {
            points: vec![
                RoutePoint { enu: [-20.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [-5.0, 0.0, 0.0], dist_m: 15.0, hop_floor_y: [0.0, 0.0] },
                RoutePoint { enu: [5.0, 0.0, split], dist_m: 25.0, hop_floor_y: [0.0, split] },
                RoutePoint { enu: [20.0, 0.0, split], dist_m: 40.0, hop_floor_y: [split, split] },
            ],
            length_m: 40.0,
            legs: Vec::new(),
        }));
        scene
    }

    /// The heights and the walked distances the ribbon proper covers, and its pins.
    fn on_floor_ribbon(scene: &mut Scene) -> ([f32; 2], [f32; 2], Vec<crate::route::PinKind>) {
        scene.settle();
        let mesh = scene.snapshot().route.as_ref().expect("a route").mesh.clone();
        let (mut y, mut along) = ([f32::MAX, f32::MIN], [f32::MAX, f32::MIN]);
        for v in mesh.indices[..mesh.on_floor_end as usize].iter().map(|&i| &mesh.vertices[i as usize]).filter(|v| !v.is_pin()) {
            y = [y[0].min(v.position[1]), y[1].max(v.position[1])];
            along = [along[0].min(v.along_m), along[1].max(v.along_m)];
        }
        (y, along, mesh.pins.iter().map(|p| p.kind).collect())
    }

    const ONE_STOREY_VIEWS: [ViewMode; 2] = [ViewMode::Plan2d, ViewMode::Oblique3d];

    #[test]
    fn the_route_runs_on_into_a_wing_shown_level_with_the_active_floor() {
        use crate::route::PinKind::{Destination, Origin};

        for split in [0.8, -0.8, 3.0] {
            let mut scene = route_into_wing_b(split, 5.0);
            let lift = RibbonParams::new(ViewMode::Plan2d, 1.0, 0.0, 0.0).lift_m;
            for mode in ONE_STOREY_VIEWS {
                scene.set_mode(mode);
                scene.set_cutaway_mode(CutawayMode::SingleFloor);
                for active in [0, 1] {
                    scene.set_active_floor(active);
                    let (y, along, pins) = on_floor_ribbon(&mut scene);
                    let case = format!("split {split} {mode:?} active {active}");
                    assert_eq!(along, [0.0, 40.0], "{case}: the line runs from end to end");
                    assert_eq!(pins, [Origin, Destination], "{case}");
                    // Each wing's stretch lies at its own height, and so do the pins.
                    let k = scene.explode();
                    assert!((y[0] - (split.min(0.0) * k + lift)).abs() < 1e-3 && (y[1] - (split.max(0.0) * k + lift)).abs() < 1e-3, "{case}: {y:?}");
                    let pins = scene.snapshot().route.as_ref().unwrap().mesh.pins.clone();
                    assert!((pins[1].position.y - pins[0].position.y - split * k).abs() < 1e-3, "{case}: {pins:?}");
                }
                // The second floor above and the basement below in wing A carry none of it.
                for active in [2, 3] {
                    scene.set_active_floor(active);
                    assert!(!scene.is_floor_shown(1));
                    let (_, along, pins) = on_floor_ribbon(&mut scene);
                    assert!(along[0] > along[1] && pins.is_empty(), "split {split} {mode:?} active {active}: {along:?} {pins:?}");
                }
            }
        }
    }

    #[test]
    fn a_storey_of_the_same_building_shows_only_its_own_part_of_the_route() {
        use crate::route::{PinKind, RoutePoint};

        // Wing A's second floor stands clear of wing B, or exactly as high.
        for (split, upper) in [(0.8, 5.0), (3.0, 3.0)] {
            let mut scene = route_into_wing_b(split, upper);
            scene.set_cutaway_mode(CutawayMode::SingleFloor);
            // Up the stairs inside wing A: 1F, then 2F.
            scene.set_route(Some(RoutePath {
                points: vec![
                    RoutePoint { enu: [-20.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                    RoutePoint { enu: [-10.0, 0.0, 0.0], dist_m: 10.0, hop_floor_y: [0.0, 0.0] },
                    RoutePoint { enu: [-10.0, 10.0, upper], dist_m: 22.0, hop_floor_y: [0.0, upper] },
                    RoutePoint { enu: [-20.0, 10.0, upper], dist_m: 32.0, hop_floor_y: [upper, upper] },
                ],
                length_m: 32.0,
                legs: Vec::new(),
            }));
            assert!(scene.is_floor_shown(1) && !scene.is_floor_shown(2));
            // A plan draws the stairs from either end; the 2F walk behind them stays off the 1F plan.
            let (_, along, pins) = on_floor_ribbon(&mut scene);
            assert_eq!((along, pins), ([0.0, 22.0], vec![PinKind::Origin]), "2F at {upper} m");
            scene.set_mode(ViewMode::Oblique3d);
            let (y, _, pins) = on_floor_ribbon(&mut scene);
            assert!(y[1] <= UPWARD_CLIP_HEIGHT_M + 1e-3, "2F at {upper} m: the climb is cut at head height, {y:?}");
            assert_eq!(pins, [PinKind::Origin], "2F at {upper} m");
        }
    }

    #[test]
    fn the_route_line_changes_when_other_wings_are_shown_at_the_same_active_height() {
        use crate::route::PinKind;

        // Wing C is level with wing A but shares a building with wing B, so B is on show beside A and not beside C.
        let mut scene = route_into_wing_b(-0.8, 5.0);
        let mut assets = (*scene.assets).clone();
        assets.floors[2] = FloorAsset { buildings: vec!["C".into(), "B".into()], ordinal: 0, y: 0.0, ..assets.floors[2].clone() };
        let route = scene.route.clone();
        scene = Scene::new(Arc::new(assets), 1280, 800);
        scene.set_route(route);
        for mode in ONE_STOREY_VIEWS {
            scene.set_mode(mode);
            scene.set_cutaway_mode(CutawayMode::SingleFloor);
            scene.set_active_floor(0);
            assert_eq!(on_floor_ribbon(&mut scene).2, [PinKind::Origin, PinKind::Destination], "{mode:?}");
            let before = scene.snapshot().route.as_ref().unwrap().generation;
            scene.set_active_floor(2);
            assert!(!scene.is_floor_shown(1));
            assert_eq!(on_floor_ribbon(&mut scene).2, [PinKind::Origin], "{mode:?}: wing B left the view, and its part of the route with it");
            assert!(scene.snapshot().route.as_ref().unwrap().generation > before);
        }
    }

    #[test]
    fn distant_basement_wings_share_color_and_rank_only_when_visible() {
        use crate::route::RoutePoint;

        let mut scene = basement_wings(4.5);
        scene.set_mode(ViewMode::Oblique3d);
        scene.set_active_floor(2);
        scene.set_cutaway_mode(CutawayMode::SingleFloor);
        assert!(!scene.is_floor_shown(1));
        scene.set_route(Some(RoutePath {
            points: vec![
                RoutePoint { enu: [0.0, 0.0, -8.0], dist_m: 0.0, hop_floor_y: [-8.0, -8.0] },
                RoutePoint { enu: [0.0, 0.0, -4.5], dist_m: 3.5, hop_floor_y: [-4.5, -4.5] },
            ],
            length_m: 3.5,
            legs: Vec::new(),
        }));
        for cutaway in [CutawayMode::Stack, CutawayMode::RouteStack] {
            scene.set_cutaway_mode(cutaway);
            scene.settle();
            let floors = scene.snapshot().floors;
            assert!(floors.iter().all(|floor| floor.state == FloorState::Opaque));
            assert_eq!([floors[0].recede, floors[1].recede, floors[2].recede], [recession(1), 0.0, 0.0], "{cutaway:?}");
        }
    }

    fn landing_ghost_test_scene() -> Scene {
        let bounds = Aabb { min: vec3(-60.0, -6.0, -30.0), max: vec3(60.0, 10.0, 30.0) };
        let make_floor = |idx: u16, short: &str, ordinal: i32, y: f32| FloorAsset {
            group: idx,
            level: idx,
            levels: vec![idx],
            short_name: short.to_owned(),
            buildings: Vec::new(),
            ordinal,
            y,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds: Aabb { min: vec3(-40.0, y, -20.0), max: vec3(40.0, y + 3.0, 20.0) },
            slab_bounds: Aabb { min: vec3(-40.0, y, -20.0), max: vec3(40.0, y + 3.0, 20.0) },
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        let floors = vec![make_floor(0, "B1F", -1, -5.0), make_floor(1, "1F", 0, 0.0), make_floor(2, "2F", 1, 5.0)];
        let assets = Arc::new(SceneAssets { floors, bounds, ..SceneAssets::default() });
        let mut scene = Scene::new(assets, 1280, 800);
        scene.set_mode(ViewMode::Oblique3d);
        scene.set_cutaway_mode(CutawayMode::SingleFloor);
        scene
    }

    #[test]
    fn landing_ghost_proximity_ramp_up_down_crossfade_and_idle_disable() {
        let mut scene = landing_ghost_test_scene();
        scene.set_active_floor(1); // 1F
        scene.settle();

        // Synthetic route of 140 m: 1F -> 2F (40..52 m), then 2F -> 1F (90..102 m).
        let route = RoutePath {
            points: vec![
                crate::route::RoutePoint { enu: [-30.0, 0.0, 0.0], dist_m: 0.0, hop_floor_y: [0.0, 0.0] },
                crate::route::RoutePoint { enu: [10.0, 0.0, 0.0], dist_m: 40.0, hop_floor_y: [0.0, 5.0] },
                crate::route::RoutePoint { enu: [10.0, 5.0, 5.0], dist_m: 52.0, hop_floor_y: [5.0, 5.0] },
                crate::route::RoutePoint { enu: [-10.0, 5.0, 5.0], dist_m: 90.0, hop_floor_y: [5.0, 0.0] },
                crate::route::RoutePoint { enu: [-10.0, -5.0, 0.0], dist_m: 102.0, hop_floor_y: [0.0, 0.0] },
                crate::route::RoutePoint { enu: [-35.0, -5.0, 0.0], dist_m: 140.0, hop_floor_y: [0.0, 0.0] },
            ],
            length_m: 140.0,
            legs: Vec::new(),
        };
        scene.set_route(Some(route));
        let transitions = [
            LandingTransition { from_floor: 1, to_floor: 2, landing_xz: [10.0, -5.0], entry_m: 40.0, exit_m: 52.0, going_down: false },
            LandingTransition { from_floor: 2, to_floor: 1, landing_xz: [-10.0, 5.0], entry_m: 90.0, exit_m: 102.0, going_down: true },
        ];
        scene.set_landing_transitions(&transitions, 140.0);

        // Idle / preview (`trip_active == false`): completely disabled.
        scene.set_route_progress(35.0);
        scene.settle();
        assert_eq!(scene.landing_ghost_state().target_strength, 0.0);
        assert_eq!(scene.landing_ghost_state().strength, 0.0);
        assert!(scene.snapshot().landing.to_floor.is_none());

        // Active nav: > 25 m away (dist = 30 m) -> 0.0.
        scene.set_trip_active(true);
        scene.set_route_progress(10.0);
        assert_eq!(scene.landing_ghost_state().target_strength, 0.0);

        // Midpoint of 25 -> 8 m ramp (dist = 16.5 m -> t = 0.5 -> smoothstep = 0.5).
        scene.set_route_progress(23.5);
        assert!((scene.landing_ghost_state().target_strength - 0.5).abs() < 1e-4);
        assert_eq!(scene.landing_ghost_state().to_floor, Some(2));
        assert!(!scene.landing_ghost_state().going_down);

        // <= 8 m before entry -> full strength 1.0, continuation 52..77 m.
        scene.set_route_progress(32.0);
        scene.settle();
        let snap_up = scene.snapshot();
        assert!((snap_up.landing.strength - 1.0).abs() < 1e-4);
        assert_eq!(snap_up.landing.to_floor, Some(2));
        assert!(!snap_up.landing.going_down);
        assert_eq!(snap_up.landing.xray_window_dip, 0.0);
        assert!((snap_up.landing.continuation_start_m - 52.0).abs() < 1e-4);
        assert!((snap_up.landing.continuation_end_m - 77.0).abs() < 1e-4);

        // On the vertical leg (46 m) -> holds 1.0.
        scene.set_route_progress(46.0);
        assert!((scene.landing_ghost_state().target_strength - 1.0).abs() < 1e-4);

        // Floor switch to 2F -> target drops to 0, no double-draw in snapshot, smooth crossfade out.
        scene.set_active_floor(2);
        assert_eq!(scene.landing_ghost_state().target_strength, 0.0);
        assert!(scene.snapshot().landing.to_floor.is_none(), "active destination floor must not double-draw as landing ghost");
        assert!(scene.tick(0.05));
        let mid_fade = scene.landing_ghost_state().strength;
        assert!(mid_fade > 0.0 && mid_fade < 1.0, "expected smooth crossfade out, got {mid_fade}");
        for _ in 0..15 {
            scene.tick(0.04);
        }
        assert_eq!(scene.landing_ghost_state().strength, 0.0);
        assert!(scene.landing_ghost_state().to_floor.is_none());

        // Approaching Going DOWN (2F -> 1F at 90..102 m): dist = 8 m -> going_down + xray dip.
        scene.set_route_progress(82.0);
        scene.settle();
        let snap_down = scene.snapshot();
        assert_eq!(snap_down.landing.to_floor, Some(1));
        assert!(snap_down.landing.going_down);
        assert!((snap_down.landing.xray_window_dip - LANDING_XRAY_DIP_MAX).abs() < 1e-4);
        assert!((snap_down.landing.continuation_start_m - 102.0).abs() < 1e-4);
        assert!((snap_down.landing.continuation_end_m - 127.0).abs() < 1e-4);

        // Reduced motion snaps crossfade out immediately on trip end.
        scene.set_reduced_motion(true);
        scene.set_trip_active(false);
        scene.tick(0.016);
        assert_eq!(scene.landing_ghost_state().strength, 0.0);
        assert!(scene.landing_ghost_state().to_floor.is_none());
    }

    #[test]
    fn landing_ghost_back_to_back_legs_ramp_the_next_landing_in_from_zero() {
        let mut scene = landing_ghost_test_scene();
        scene.set_active_floor(0); // B1F
        let route = RoutePath {
            points: vec![
                crate::route::RoutePoint { enu: [-30.0, -5.0, 0.0], dist_m: 0.0, hop_floor_y: [-5.0, -5.0] },
                crate::route::RoutePoint { enu: [10.0, -5.0, 0.0], dist_m: 40.0, hop_floor_y: [-5.0, 0.0] },
                crate::route::RoutePoint { enu: [10.0, 0.0, 5.0], dist_m: 52.0, hop_floor_y: [0.0, 5.0] },
                crate::route::RoutePoint { enu: [10.0, 5.0, 10.0], dist_m: 64.0, hop_floor_y: [5.0, 5.0] },
                crate::route::RoutePoint { enu: [-20.0, 5.0, 10.0], dist_m: 100.0, hop_floor_y: [5.0, 5.0] },
            ],
            length_m: 100.0,
            legs: Vec::new(),
        };
        scene.set_route(Some(route));
        let transitions = [
            LandingTransition { from_floor: 0, to_floor: 1, landing_xz: [10.0, -5.0], entry_m: 40.0, exit_m: 52.0, going_down: false },
            LandingTransition { from_floor: 1, to_floor: 2, landing_xz: [10.0, -10.0], entry_m: 52.0, exit_m: 64.0, going_down: false },
        ];
        scene.set_landing_transitions(&transitions, 100.0);
        scene.set_trip_active(true);
        scene.set_route_progress(48.0);
        scene.settle();
        assert_eq!(scene.landing_ghost_state().to_floor, Some(1));
        assert!((scene.landing_ghost_state().strength - 1.0).abs() < 1e-4);

        // Arriving on 1F re-anchors the ghost on 2F: it must start from zero, not pop in at full strength.
        scene.set_active_floor(1);
        scene.set_route_progress(53.0);
        assert_eq!(scene.landing_ghost_state().to_floor, Some(2));
        assert_eq!(scene.landing_ghost_state().strength, 0.0);
        assert!(scene.tick(0.05));
        let rising = scene.landing_ghost_state().strength;
        assert!(rising > 0.0 && rising < 1.0, "expected a ramp in, got {rising}");
    }
}
