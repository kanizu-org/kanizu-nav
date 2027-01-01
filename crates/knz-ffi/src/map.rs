//! One map view: a scene and its camera, the surface it is drawn to, and the
//! session it mirrors.
//!
//! A [`Map`] can outlive its station. It reads the mounted session through
//! a [`MapBridge`] without waiting on the session's lock. Everything it reports is in
//! logical points; physical pixels only size the swapchain.
//!
//! The frame loop is [`Map::render_frame`]: it applies what the session
//! published, advances the animations, projects the labels and the
//! traveller's position, draws when a surface is attached, and says how soon
//! the host should ask again. With no surface it does all of that except
//! draw, which is also how it is tested without a GPU.

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex, OnceLock};

use crate::reply_json as json;
use knz_core::guidance::GuidedRoute;
use knz_core::package::poi::PoiIdx;
use knz_core::routing::{Fence, Route};
use knz_core::search::category::stanavi_icon_of_poi;
use knz_core::world::{WorldBase, WorldIndex, WorldTarget};
use knz_core::LoadedPackage;
use knz_position::Tier;
use knz_render::InstalledPages;
#[cfg(not(target_arch = "wasm32"))]
use knz_render::PlanUpload;
use knz_render::{FrameStatus, Gpu, GpuOptions, MeshBatchUpload, PropsUpload, RenderError, Renderer, RendererOptions, SurfacePresenter};
#[cfg(not(target_arch = "wasm32"))]
use knz_scene::assets::FloorAsset;
use knz_scene::camera::Obstacles;
#[cfg(not(target_arch = "wasm32"))]
use knz_scene::circulation::CirculationSpec;
#[cfg(not(target_arch = "wasm32"))]
use knz_scene::glb::FeatureTable;
#[cfg(not(target_arch = "wasm32"))]
use knz_scene::labels::SlabMask;
use knz_scene::labels::{result_pin_under, LabelKind, LabelOptions, LabelScratch, Marker, MarkerClass, VisibleLabel, MAX_MARKERS};
use knz_scene::route::RoutePath;
use knz_scene::world::{Phase, World};
#[cfg(not(target_arch = "wasm32"))]
use knz_scene::{build_remaining_plans, Circulation3dDecoded, Context3dDecoded, Floor3dDecoded, FloorPlan, Palette, Props3dDecoded};
use knz_scene::{
    build_storey_plan, ColorScheme, ConnectorViewKind, CutawayMode, FrameSnapshot, PickOptions, PipConfig, PlanPick2d, PlanStore, PositionAnchor, Scene,
    SceneAssets, SceneOptions, Theme, ThermalTier, UserPosition, ViewMode, Viewport, PIP_DEFAULT_CORNER_RADIUS_PT, PIP_LOOKAHEAD_M,
};
use serde_json::Value;

use crate::api::{ApiError, Package};
use crate::json_parse as jp;

#[cfg(not(target_arch = "wasm32"))]
mod gate;
mod nav;
#[cfg(not(target_arch = "wasm32"))]
mod pipeline_cache;
#[cfg(any(not(target_arch = "wasm32"), feature = "transit"))]
mod rail;
pub mod records;
#[cfg(test)]
mod tests;
use crate::bridge::{BridgeEstimate, MapBridge, NavView};
use knz_scene::nav_camera::{DisplayGlide, NavCamera};

/// How soon the host should call [`Map::render_frame`] again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pacing {
    /// Nothing moves: pause the display link until the next input.
    Idle = 0,
    /// Only the route chevrons flow, or a frame is still owed: 30 fps is plenty.
    Slow = 1,
    /// The camera or a storey is animating: every refresh.
    Full = 2,
}

/// Monotonic clock timestamp used to measure position estimate age even across
/// idle pauses when hosts resume with `dt_s == 0.0`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
struct ClockInstant(std::time::Instant);

#[cfg(not(target_arch = "wasm32"))]
impl ClockInstant {
    fn now() -> Self {
        Self(std::time::Instant::now())
    }

    fn elapsed_s(self, now: Self) -> f32 {
        now.0.saturating_duration_since(self.0).as_secs_f32()
    }
}

#[cfg(all(target_arch = "wasm32", feature = "wasm-map"))]
#[derive(Clone, Copy)]
struct ClockInstant(f64);

#[cfg(all(target_arch = "wasm32", feature = "wasm-map"))]
impl ClockInstant {
    fn now() -> Self {
        Self(wasm_bindgen_futures::js_sys::Date::now())
    }

    fn elapsed_s(self, now: Self) -> f32 {
        ((now.0 - self.0).max(0.0) / 1000.0) as f32
    }
}

#[cfg(all(target_arch = "wasm32", not(feature = "wasm-map")))]
#[derive(Clone, Copy)]
struct ClockInstant;

#[cfg(all(target_arch = "wasm32", not(feature = "wasm-map")))]
impl ClockInstant {
    fn now() -> Self {
        Self
    }

    fn elapsed_s(self, _now: Self) -> f32 {
        0.0
    }
}

/// Whether a frame is still owed after this one. A presented frame pays the debt unless
/// the mesh worker is still streaming. A PiP Pass 1 that the 30 Hz cap held back always
/// owes one: it needs another tick even when nothing else moves or was marked dirty.
fn frame_still_owed(dirty: bool, status: FrameStatus, worker_running: bool, pip_deferred: bool) -> bool {
    pip_deferred || (dirty && (status != FrameStatus::Presented || worker_running))
}

/// How soon the host should call again: `moving` covers camera, storey, glide, and label
/// animation; `owed` is a frame still owed that the map can draw.
fn frame_pacing(suspended: bool, moving: bool, route_flows: bool, owed: bool) -> Pacing {
    if suspended {
        Pacing::Idle
    } else if moving {
        Pacing::Full
    } else if route_flows || owed {
        Pacing::Slow
    } else {
        Pacing::Idle
    }
}

/// The traveller's position for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramePosition {
    pub anchor: PositionAnchor,
    /// The estimate's sequence number: unchanged means the dot only moved with the camera.
    pub seq: u64,
    pub tier: Tier,
    pub floor_locked: bool,
    /// True when the estimate is stale or degraded (`KNZ_POSITION_STALE`).
    pub stale: bool,
    /// 1-sigma horizontal uncertainty, metres.
    pub accuracy_m: f32,
}

/// Progressive 2D-first load phase (`KNZ_LOAD_STAGE_*`, ABI 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStage {
    /// Stage 0: active storey 2D plan ready, zero GLBs read.
    Stage0Active2d = 0,
    /// Stage 1: remaining 2D floor plans scanning/uploading.
    Stage1Plans = 1,
    /// Stage 2: priority-queued 3D floor GLBs decoding/uploading.
    Stage2Meshes = 2,
    /// Stage 3: all 2D plans and 3D floors resident.
    Complete = 3,
}

/// What one call to [`Map::render_frame`] did and found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub status: FrameStatus,
    pub pacing: Pacing,
    /// Index of the active storey, bottom-up.
    pub active_floor: usize,
    pub view_mode: ViewMode,
    /// The session's fence, or this map's own package at overlay revision 0
    /// without a session. A `package_generation` other than the map's means
    /// the session moved on to another package: build a new map for it.
    pub fence: Fence,
    pub position: Option<FramePosition>,
    /// Progressive 2D-first load phase (ABI 4).
    pub load_stage: LoadStage,
    /// True when `active_floor`'s 3D mesh is resident on the GPU (ABI 4).
    pub active_floor_3d: bool,
    /// Count of storeys with 3D meshes resident on the GPU (ABI 4).
    pub ready_floors_count: usize,
    /// Total storeys in the station (ABI 4).
    pub total_floors_count: usize,
    /// Bit `i` set when storey `i` (`i < 32`) has 3D geometry resident (ABI 4).
    pub floors_3d_mask: u32,
    /// Bit `i` set when storey `i` (`i < 32`) has its 2D plan resident (ABI 4).
    pub floors_plan_mask: u32,
    /// `0.0..=1.0` progressive 3D load ease for `active_floor` (ABI 4).
    pub load_i: f32,
    /// True when the live 3D cutaway PiP is enabled with an active vertical transition (ABI 5).
    pub pip_active: bool,
    /// True when all required storeys and circulation 3D geometry for the PiP are GPU-resident (ABI 5).
    pub pip_ready: bool,
    /// True when the active PiP transition is an elevator (ABI 5).
    pub pip_elevator: bool,
    /// True when Pass 1 was skipped this frame and the cached PiP resolve texture was reused (ABI 5).
    pub pip_cached_hit: bool,
    /// Active PiP transition index into `GuidedRoute::transitions`, or `u32::MAX` when inactive (ABI 5).
    pub pip_transition_index: u32,
}

/// One label, or one of the host's markers, to draw this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameLabel {
    /// Index into the catalog `map.labels_catalog` returns; for a marker, the host's marker id.
    pub label_id: u32,
    pub x_pt: f32,
    pub y_pt: f32,
    pub depth: f32,
    /// The label's tier; for a marker, its class (`KNZ_MARKER_*`).
    pub tier: u8,
    /// The label of the POI last selected by `map.pick` or `map.focus_poi`.
    pub selected: bool,
    /// A storey's name tag rather than a POI.
    pub floor_tag: bool,
    /// One of the markers `map.set_markers` set, not a catalog label.
    pub marker: bool,
    /// 4-level degradation: 0=Full, 1=Name, 2=Icon, 3=Dot.
    pub degrade: u8,
    /// Sticky placement side: 0=Right, 1=Left, 2=Top, 3=Bottom.
    pub side: u8,
    /// Smooth fade-out when leaving the viewport or zoom band.
    pub leaving: bool,
    /// Floor-tag ring on a route floor in 3D.
    pub route_floor: bool,
}

impl From<RenderError> for ApiError {
    fn from(error: RenderError) -> Self {
        let code = match &error {
            RenderError::NoAdapter(_) => "gpu_unavailable",
            RenderError::Device(_) => "gpu_device_failed",
            RenderError::Validation(_) => "gpu_validation",
            RenderError::Surface(_) => "surface_unusable",
            RenderError::Readback(_) | RenderError::Io(_) => "render_failed",
        };
        Self::new(code, error.to_string())
    }
}

/// One instance for the life of the process. Creating and destroying
/// instances from several threads at once races inside some Vulkan loaders;
/// maps come and go with their views, the instance does not.
fn instance() -> &'static wgpu::Instance {
    static INSTANCE: OnceLock<wgpu::Instance> = OnceLock::new();
    INSTANCE.get_or_init(|| Gpu::instance(backends()))
}

/// Dedicated GLES-only instance used when a host requests sticky Vulkan→GLES
/// fallback (`map.set_backend` / `map.recover` with `"gles"`).
fn gles_instance() -> &'static wgpu::Instance {
    static GLES_INSTANCE: OnceLock<wgpu::Instance> = OnceLock::new();
    GLES_INSTANCE.get_or_init(|| Gpu::instance(wgpu::Backends::GL))
}

/// Vulkan or Metal first, GLES for the Android devices without a usable Vulkan driver.
fn backends() -> wgpu::Backends {
    wgpu::Backends::PRIMARY | wgpu::Backends::GL
}

#[cfg(not(target_arch = "wasm32"))]
static PREWARM_PRIMARY_STARTED: AtomicBool = AtomicBool::new(false);
#[cfg(not(target_arch = "wasm32"))]
static PREWARM_GLES_STARTED: AtomicBool = AtomicBool::new(false);

/// Spawns a one-shot background thread (`knz-gpu-prewarm`) at most once per
/// backend per process to initialize [`wgpu::Instance`] off the main thread.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn prewarm_gpu(prefer_gles: bool) -> bool {
    let guard = if prefer_gles { &PREWARM_GLES_STARTED } else { &PREWARM_PRIMARY_STARTED };
    if guard.swap(true, Ordering::AcqRel) {
        return false;
    }
    let spawned = std::thread::Builder::new().name("knz-gpu-prewarm".to_owned()).spawn(move || {
        if prefer_gles {
            let _ = gles_instance();
        } else {
            let _ = instance();
        }
    });
    if spawned.is_err() {
        guard.store(false, Ordering::Release);
        return false;
    }
    true
}

/// Additive JSON handler for `session.prewarm_gpu` and `map.prewarm_gpu`
/// (parsed via `serde_json::Value` to avoid `Deserialize` monomorphization bloat).
#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
pub(crate) fn prewarm_gpu_call(payload: &[u8]) -> Result<Value, ApiError> {
    let bad = || invalid("backend must be \"auto\" or \"gles\"");
    let prefer_gles = if payload.iter().all(u8::is_ascii_whitespace) {
        false
    } else {
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let obj = root.as_object().ok_or_else(bad)?;
        if obj.keys().any(|k| k != "backend") {
            return Err(bad());
        }
        match obj.get("backend") {
            None | Some(Value::Null) => false,
            Some(v) => match v.as_str() {
                Some("auto") | Some("vulkan") => false,
                Some("gles") | Some("gl") => true,
                _ => return Err(bad()),
            },
        }
    };
    let started = prewarm_gpu(prefer_gles);
    Ok(json!({
        "started": started,
        "backend": if prefer_gles { "gles" } else { "auto" },
    }))
}

#[derive(Debug)]
struct PickCall {
    x_pt: f32,
    y_pt: f32,
    /// Highlight what was hit (and clear the highlight on a miss).
    select: bool,
    hit_radius_pt: Option<f32>,
}

impl PickCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["x_pt", "y_pt", "select", "hit_radius_pt"])?;
        Ok(Self {
            x_pt: jp::req_f32(&obj, "x_pt")?,
            y_pt: jp::req_f32(&obj, "y_pt")?,
            select: jp::default_bool(&obj, "select", false)?,
            hit_radius_pt: jp::opt_f32(&obj, "hit_radius_pt")?,
        })
    }
}

#[derive(Debug)]
struct FloorCall {
    level_id: Option<String>,
    floor: Option<usize>,
}

impl FloorCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["level_id", "floor"])?;
        Ok(Self { level_id: jp::opt_str(&obj, "level_id")?.map(str::to_owned), floor: jp::opt_usize(&obj, "floor")? })
    }
}

#[derive(Debug)]
struct ModeCall {
    mode: String,
}

impl ModeCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["mode"])?;
        Ok(Self { mode: jp::req_str(&obj, "mode")?.to_owned() })
    }
}

#[derive(Debug)]
struct ExplodeCall {
    factor: f32,
}

impl ExplodeCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["factor"])?;
        Ok(Self { factor: jp::req_f32(&obj, "factor")? })
    }
}

#[derive(Debug)]
struct FocusCall {
    poi_id: String,
    select: bool,
}

impl FocusCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["poi_id", "select"])?;
        Ok(Self { poi_id: jp::req_str(&obj, "poi_id")?.to_owned(), select: jp::default_bool(&obj, "select", false)? })
    }
}

#[derive(Debug)]
struct MotionCall {
    reduced: bool,
}

impl MotionCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["reduced"])?;
        Ok(Self { reduced: jp::req_bool(&obj, "reduced")? })
    }
}

#[derive(Debug)]
struct ThemeCall {
    scheme: String,
}

impl ThemeCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["scheme"])?;
        Ok(Self { scheme: jp::req_str(&obj, "scheme")?.to_owned() })
    }
}

/// Any subset of the camera's goal, in station metres and radians.
#[derive(Debug)]
struct FlyToCall {
    east: Option<f32>,
    north: Option<f32>,
    span_m: Option<f32>,
    azimuth_rad: Option<f32>,
    tilt_rad: Option<f32>,
    /// The point and bearing belong to a moving subject (a traveller's
    /// position fixes): they glide after it at a steady pace instead of
    /// starting a fresh eased move per call. Added without an ABI bump: an
    /// older core rejects the unknown field with `invalid_request`, so a
    /// host sends it only to a core that knows it.
    follow: bool,
    /// Optional ease duration in milliseconds for non-follow `fly_to` moves (defaults to 650 ms).
    duration_ms: Option<f32>,
}

impl FlyToCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["east", "north", "span_m", "azimuth_rad", "tilt_rad", "follow", "duration_ms"])?;
        Ok(Self {
            east: jp::opt_f32(&obj, "east")?,
            north: jp::opt_f32(&obj, "north")?,
            span_m: jp::opt_f32(&obj, "span_m")?,
            azimuth_rad: jp::opt_f32(&obj, "azimuth_rad")?,
            tilt_rad: jp::opt_f32(&obj, "tilt_rad")?,
            follow: jp::default_bool(&obj, "follow", false)?,
            duration_ms: jp::opt_f32(&obj, "duration_ms")?,
        })
    }
}

/// A control floating over the map, in the viewport's points.
#[derive(Debug)]
struct RectCall {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Every control floating over the map; replaces the last set.
#[derive(Debug)]
struct ObstaclesCall {
    rects: Vec<RectCall>,
}

impl ObstaclesCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["rects"])?;
        let rects = jp::req_arr(&obj, "rects")?
            .iter()
            .map(|v| {
                let r = jp::check_obj(v, &["x", "y", "w", "h"], "rects")?;
                Ok(RectCall { x: jp::req_f32(r, "x")?, y: jp::req_f32(r, "y")?, w: jp::req_f32(r, "w")?, h: jp::req_f32(r, "h")? })
            })
            .collect::<Result<Vec<_>, ApiError>>()?;
        Ok(Self { rects })
    }
}

/// One marker of `map.set_markers`, on a storey given by level or index.
#[derive(Debug)]
struct MarkerCall {
    id: u32,
    class: String,
    level_id: Option<String>,
    floor: Option<usize>,
    east_m: f32,
    north_m: f32,
    priority: Option<f32>,
}

#[derive(Debug)]
struct MarkersCall {
    markers: Vec<MarkerCall>,
}

impl MarkersCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["markers"])?;
        let markers = jp::req_arr(&obj, "markers")?
            .iter()
            .map(|v| {
                let m = jp::check_obj(v, &["id", "class", "level_id", "floor", "east_m", "north_m", "priority"], "markers")?;
                Ok(MarkerCall {
                    id: jp::req_u32(m, "id")?,
                    class: jp::req_str(m, "class")?.to_owned(),
                    level_id: jp::opt_str(m, "level_id")?.map(str::to_owned),
                    floor: jp::opt_usize(m, "floor")?,
                    east_m: jp::req_f32(m, "east_m")?,
                    north_m: jp::req_f32(m, "north_m")?,
                    priority: jp::opt_f32(m, "priority")?,
                })
            })
            .collect::<Result<Vec<_>, ApiError>>()?;
        Ok(Self { markers })
    }
}

#[derive(Debug)]
struct ResultSetCall {
    poi_ids: Vec<String>,
}

impl ResultSetCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["poi_ids"])?;
        Ok(Self { poi_ids: jp::req_vec_str(&obj, "poi_ids")? })
    }
}

#[derive(Debug)]
struct RouteFloorCall {
    leg_index: Option<usize>,
    floor: Option<usize>,
}

impl RouteFloorCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["leg_index", "floor"])?;
        Ok(Self { leg_index: jp::opt_usize(&obj, "leg_index")?, floor: jp::opt_usize(&obj, "floor")? })
    }
}

/// What a new padding frames again: the view is that framing, and no
/// gesture or other camera command has moved it since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoFrame {
    Off,
    /// The first viewport's or `map.frame_station`'s framing of the station.
    Station,
    /// `map.focus_poi`'s, of this POI.
    Poi(PoiIdx),
}

/// A padding leaving less of the view's height than this free is a sheet
/// pulled up over the map: the station framed for the sheet's last resting
/// point stays put, rather than being squeezed into a sliver. A focused
/// place is a pan at a fixed span, not a fit, and is centred again. A quarter of
/// the view is what the shells keep free at the most; a phone's medium
/// detent leaves about a third.
const MIN_REFRAME_HEIGHT: f32 = 0.3;

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new("invalid_request", message)
}

/// Priority hints shared between the map thread and the native `knz-meshes` worker.
#[cfg(not(target_arch = "wasm32"))]
struct PriorityState {
    active_floor: AtomicUsize,
    route_floors_mask: AtomicU32,
    /// Monotonic counter bumped on every critical `map.trim_memory` call so workers
    /// skip remaining non-active floors and stale in-flight uploads are dropped.
    trim_epoch: AtomicU64,
    /// Evicted 3D floors requested for on-demand reload while a worker is active.
    reload_floors: Mutex<Vec<usize>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PriorityState {
    fn new(active_floor: usize, route_floors_mask: u32, trim_epoch: u64) -> Self {
        Self {
            active_floor: AtomicUsize::new(active_floor),
            route_floors_mask: AtomicU32::new(route_floors_mask),
            trim_epoch: AtomicU64::new(trim_epoch),
            reload_floors: Mutex::new(Vec::new()),
        }
    }

    fn enqueue_reload_floor(&self, floor: usize) {
        let mut queue = self.reload_floors.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !queue.contains(&floor) {
            queue.push(floor);
        }
    }

    fn drain_reload_floors(&self, dst: &mut Vec<usize>) {
        let mut queue = self.reload_floors.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for floor in queue.drain(..) {
            if !dst.contains(&floor) {
                dst.push(floor);
            }
        }
    }
}

/// Progressive stage packets delivered by the native `knz-meshes` worker.
#[cfg(not(target_arch = "wasm32"))]
enum WorkerMsg {
    ShellPlanReady { upload: PlanUpload },
    PlanReady { floor: usize, meta: FloorPlan, pick2d: Option<PlanPick2d>, slab: SlabMask, upload: Option<PlanUpload> },
    Stage1Done,
    Floor3dReady { decoded: Floor3dDecoded, upload: MeshBatchUpload, trim_epoch: u64 },
    CirculationReady { decoded: Circulation3dDecoded, upload: MeshBatchUpload },
    PropsReady { decoded: Props3dDecoded, upload: PropsUpload },
    ContextReady { decoded: Context3dDecoded, upload: MeshBatchUpload },
    Stage2Done,
    Failed(ApiError),
}

/// Progressive Stage 1 → Stage 2 build running on `knz-meshes` (native).
#[cfg(not(target_arch = "wasm32"))]
struct ProgressiveBuild {
    thread: std::thread::JoinHandle<()>,
    rx: std::sync::mpsc::Receiver<WorkerMsg>,
    gate: Arc<gate::Gate>,
    priority: Arc<PriorityState>,
}

/// Cooperative `<= 4 ms/frame` Stage 1 → Stage 2 loader for single-threaded WebAssembly.
#[cfg(any(target_arch = "wasm32", test))]
struct WasmLoadStepper {
    shell_pending: bool,
    stage1_plans: Vec<usize>,
    stage2_floors: Vec<usize>,
    circulation_pending: bool,
    props_pending: bool,
    context_pending: bool,
    /// Resident 3D floor pages in LRU order (oldest first) for low-RAM / iOS Safari eviction.
    resident_floors: Vec<(usize, InstalledPages)>,
}

/// Priority key for Stage 2 3D floor scheduling: lower pops first.
fn floor_priority(floor: usize, active: usize, route_mask: u32) -> (u8, usize) {
    let dist = floor.abs_diff(active);
    if floor == active {
        (0, 0)
    } else if floor < 32 && (route_mask & (1u32 << floor)) != 0 {
        (1, dist)
    } else if dist == 1 {
        (2, 1)
    } else {
        (5, dist)
    }
}

/// A mount identity local to this map. Unlike a package fence it changes
/// even when the same package is mounted again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountToken {
    pub generation: u64,
}

const EMPTY_FENCE: Fence = Fence { package_generation: 0, overlay_revision: 0 };

fn no_station() -> ApiError {
    ApiError::new("no_station", "no station is mounted")
}

/// A persistent view with at most one mounted station.
pub struct Map {
    // Declaration order is drop order: the swapchain goes before the pipelines, the device last.
    presenter: SurfacePresenter,
    renderer: Option<Renderer>,
    gpu: Option<Gpu>,
    scene: Scene,
    world: Option<World>,
    mount_generation: u64,
    /// Per-map CPU plan buffer store consumed on GPU upload (never retained in `Arc<SceneAssets>`).
    plan_store: PlanStore,
    /// Bit `i` (`i < 64`) set once storey `i` has been scanned for IMDF 2D plan units,
    /// so switching to an empty storey does not re-scan IMDF on every `set_floor`.
    scanned_plan_floors: u64,
    package: Option<Arc<LoadedPackage>>,
    bridge: Option<MapBridge>,
    /// The bridge revision already applied to the scene.
    seen_revision: Option<u64>,
    fence: Fence,
    route: Option<Arc<Route>>,
    guided: Option<Arc<GuidedRoute>>,
    /// Cached `(route ptr, transition_index)` for which `scene.pip_plan()` was built.
    pip_plan_key: Option<(usize, usize)>,
    /// Whether the most recent presented frame hit the PiP Pass 1 cache.
    last_pip_cached_hit: bool,
    estimate: Option<BridgeEstimate>,
    /// Elapsed render-clock seconds since the current `estimate.seq` arrived.
    estimate_age_s: f32,
    /// Real monotonic clock captured when the current `estimate.seq` arrived.
    estimate_received_at: Option<ClockInstant>,
    /// Last `KNZ_POSITION_STALE` state applied to the scene's GPU halo.
    last_stale: bool,
    /// Test-only synthetic monotonic clock offset (seconds) for deterministic idle-stale tests.
    #[cfg(test)]
    test_clock_offset_s: f32,
    /// Hysteresis latch for the GPU dashed off-route tether (`>= 2.0 m` on / `< 1.5 m` off).
    tether_shown: bool,
    /// The trip under way, as the session last published it (`PR-G4`).
    nav: Option<NavView>,
    /// Shapes the followed view during a trip: look-ahead lead, exit-axis-up, one axis at a time.
    director: NavCamera,
    /// The dot as drawn, gliding between position fixes.
    glide: DisplayGlide,
    /// What the pinned landmarks were last picked for.
    pins_key: nav::PinsKey,
    /// The first valid viewport frames the station; later ones leave the view where the traveller put it.
    framed: bool,
    /// What a new size or padding frames again.
    auto_frame: AutoFrame,
    /// No frame was rendered since the map was made: a framing then is snapped to, not eased into.
    unrendered: bool,
    suspended: bool,
    /// Something changed since the last frame that reached the screen.
    dirty: bool,
    /// True once at least one frame has been presented to the currently attached
    /// and sized surface; enables zero-GPU-work skip (`FrameStatus::Unchanged`)
    /// when nothing changes between ticks.
    presented_on_surface: bool,
    /// Remaining frames to treat as active user touch gesture so gestures stay
    /// at full refresh rate even during Cruise or Serious thermal tier.
    gesture_active_frames: u8,
    /// Monotonic GPU device epoch (incremented on every device creation / recovery).
    gpu_epoch: u64,
    /// When true, prefer OpenGL ES over Vulkan (sticky Android Vulkan→GLES fallback).
    prefer_gles: bool,
    /// Current progressive load phase (`Stage 0 -> Stage 1 -> Stage 2 -> Complete`).
    load_stage: LoadStage,
    /// Optional cap on simultaneously resident 3D floors (e.g., `Some(2)` on iOS Safari / low-RAM Web).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    max_resident_3d_floors: Option<usize>,
    selected_poi: Option<PoiIdx>,
    label_options: LabelOptions,
    scratch: LabelScratch,
    visible: Vec<VisibleLabel>,
    /// Reusable frame snapshot buffer so steady-state frames do not allocate.
    frame: FrameSnapshot,
    /// Set by the device's lost callback, which only [`attach_opened`](Self::attach_opened) installs.
    gpu_lost: Arc<AtomicBool>,
    /// The last error the device raised outside an error scope, likewise.
    gpu_error: Arc<Mutex<Option<String>>>,
    /// Native background `knz-meshes` progressive Stage 1 → Stage 2 worker.
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<ProgressiveBuild>,
    /// Per-map Vulkan `VkPipelineCache` directory override (falls back to process-wide dir).
    #[cfg(not(target_arch = "wasm32"))]
    pipeline_cache_dir: Option<PathBuf>,
    /// Native resident Stage 2 3D floor pages (`floor -> (pages, lru_clock)`) for `map.trim_memory`.
    #[cfg(not(target_arch = "wasm32"))]
    resident_3d_floors: Vec<Option<(InstalledPages, u64)>>,
    /// Monotonic touch counter for native 3D floor LRU eviction ordering.
    #[cfg(not(target_arch = "wasm32"))]
    resident_3d_lru_clock: u64,
    /// Native floors evicted by `map.trim_memory("critical")` awaiting on-demand reload from `mmap`.
    #[cfg(not(target_arch = "wasm32"))]
    evicted_3d_floors: Vec<usize>,
    /// Monotonic counter bumped on every critical `map.trim_memory` call (mirrored into `PriorityState`).
    #[cfg(not(target_arch = "wasm32"))]
    trim_epoch: u64,
    /// Destination storey already scheduled for native on-demand 3D reload by `PR-NAV-LandingGhost`.
    #[cfg(not(target_arch = "wasm32"))]
    landing_reload_pending: Option<usize>,
    /// Web cooperative `<= 4 ms/frame` Stage 1 → Stage 2 stepper.
    #[cfg(any(target_arch = "wasm32", test))]
    stepper: Option<WasmLoadStepper>,
    /// Why the last background build failed, until [`take_build_error`](Self::take_build_error) reports it.
    pub(crate) build_error: Option<ApiError>,
    /// How often [`Map::detach_surface`] ran: a test has no GPU to attach a
    /// surface with, and checks the detach an attach owes by counting it.
    #[cfg(test)]
    pub(crate) detach_calls: u32,
    /// How often [`Map::set_viewport`] resized the swapchain, counted for the same reason.
    #[cfg(test)]
    pub(crate) resize_calls: u32,
    /// How often a renderer was built, each time decoding the meshes again.
    #[cfg(test)]
    pub(crate) geometry_decodes: u32,
    /// How often `build_storey_plan` ran on demand (for empty-floor scan caching tests).
    #[cfg(test)]
    pub(crate) plan_scans: u32,
}

impl Map {
    /// A map of `package`, mirroring the session behind `bridge` when there
    /// is one. Opens in Stage 0 (active storey 2D plan + shell, zero GLB bytes
    /// read); remaining 2D plans (Stage 1) and priority-queued 3D floors
    /// (Stage 2) decode and upload after a surface is attached.
    pub fn new(package: &Package, bridge: Option<MapBridge>) -> Result<Self, ApiError> {
        let mut map = Self::empty(None);
        map.mount(package, bridge)?;
        Ok(map)
    }

    /// A persistent map, initially framing all indexed stations.
    pub fn world(index: Arc<WorldIndex>) -> Self {
        Self::empty(Some(index))
    }

    pub(crate) fn empty(index: Option<Arc<WorldIndex>>) -> Self {
        let mut scene = Scene::empty(390, 844);
        let world = index.map(|index| World::new(index, scene.camera_mut()));
        Self {
            presenter: SurfacePresenter::new(),
            renderer: None,
            gpu: None,
            // A placeholder size: nothing is framed or drawn before `set_viewport`.
            scene,
            world,
            mount_generation: 0,
            plan_store: PlanStore::default(),
            scanned_plan_floors: 0,
            fence: EMPTY_FENCE,
            package: None,
            bridge: None,
            seen_revision: None,
            route: None,
            guided: None,
            pip_plan_key: None,
            last_pip_cached_hit: false,
            estimate: None,
            estimate_age_s: 0.0,
            estimate_received_at: None,
            last_stale: false,
            #[cfg(test)]
            test_clock_offset_s: 0.0,
            tether_shown: false,
            nav: None,
            director: NavCamera::new(),
            glide: DisplayGlide::new(),
            pins_key: None,
            framed: false,
            auto_frame: AutoFrame::Off,
            unrendered: true,
            suspended: false,
            dirty: true,
            presented_on_surface: false,
            gesture_active_frames: 0,
            gpu_epoch: 0,
            prefer_gles: false,
            load_stage: LoadStage::Complete,
            max_resident_3d_floors: None,
            selected_poi: None,
            label_options: LabelOptions::default(),
            scratch: LabelScratch::default(),
            visible: Vec::new(),
            frame: FrameSnapshot::default(),
            gpu_lost: Arc::default(),
            gpu_error: Arc::default(),
            #[cfg(not(target_arch = "wasm32"))]
            worker: None,
            #[cfg(not(target_arch = "wasm32"))]
            pipeline_cache_dir: None,
            #[cfg(not(target_arch = "wasm32"))]
            resident_3d_floors: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            resident_3d_lru_clock: 0,
            #[cfg(not(target_arch = "wasm32"))]
            evicted_3d_floors: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            trim_epoch: 0,
            #[cfg(not(target_arch = "wasm32"))]
            landing_reload_pending: None,
            #[cfg(any(target_arch = "wasm32", test))]
            stepper: None,
            build_error: None,
            #[cfg(test)]
            detach_calls: 0,
            #[cfg(test)]
            resize_calls: 0,
            #[cfg(test)]
            geometry_decodes: 0,
            #[cfg(test)]
            plan_scans: 0,
        }
    }

    pub fn world_state(&self) -> Value {
        let mut state = json!({
            "station_id": self.package.as_ref().map(|p| &p.manifest().station_id),
            "mount_generation": self.mount_generation,
            "package_generation": self.package_generation(),
            "has_index": self.world.is_some(),
        });
        if let Some(w) = &self.world {
            let id = |i: usize| &w.index.stations[i].station_id;
            let (tiles, bytes) = w.tile_stats();
            let request = w.request.map(|r| {
                json!({"station_id":id(r.station),"epoch":r.epoch,
                "phase":match r.phase {Phase::Fetching=>"fetching",Phase::Opening=>"opening"},
                "can_mount":w.can_mount(r.station,r.epoch)})
            });
            let camera = self.scene.camera();
            let center = w.center(camera);
            state["level"] = json!(w.level as u8);
            state["span_m"] = json!(camera.rig().span);
            state["center"] = json!([center.lon, center.lat]);
            state["flying"] = json!(w.flying());
            state["following_train"] = json!(w.following_train);
            state["target"] = json!(w.target.map(id));
            state["wanted_station_id"] = json!(w.wanted().map(id));
            state["request"] = request.unwrap_or(Value::Null);
            state["sessions"] = json!(w.sessions().into_iter().map(id).collect::<Vec<_>>());
            state["confirm_station_id"] = json!(w.confirmation().map(id));
            state["download_bytes"] = json!(w.download_size());
            state["retry_station_id"] = json!(w.failed.map(id));
            state["tile_center"] = json!(w.tile_center(camera));
            state["tile_count"] = json!(tiles);
            state["tile_bytes"] = json!(bytes);
        }
        state
    }

    pub fn world_base(&mut self, bytes: &[u8]) -> Result<(), ApiError> {
        let w = self.world.as_mut().ok_or_else(|| invalid("no world index"))?;
        w.set_base(WorldBase::from_json_bytes(bytes).map_err(|e| invalid(e.to_string()))?);
        self.dirty = true;
        Ok(())
    }

    pub fn world_tile(&mut self, x: u32, y: u32, bytes: &[u8]) -> Result<(), ApiError> {
        let w = self.world.as_mut().ok_or_else(|| invalid("no world index"))?;
        w.tile([x, y], bytes)?;
        self.dirty = true;
        Ok(())
    }

    pub fn evict_world_tile(&mut self, x: u32, y: u32) -> bool {
        let removed = self.world.as_mut().is_some_and(|w| w.evict_tile([x, y]));
        self.dirty |= removed;
        removed
    }

    /// For a load started by world.state. Keep the package outside the map
    /// until descent; never let a superseded result unmount a newer station.
    pub fn mount_requested(&mut self, package: &Package, bridge: Option<MapBridge>, epoch: u64) -> Result<Option<MountToken>, ApiError> {
        let Some(i) = self.world.as_ref().and_then(|w| w.station(&package.core().manifest().station_id).filter(|&i| w.can_mount(i, epoch))) else {
            return Ok(None);
        };
        self.mount_inner(package, bridge, true).map(Some).inspect_err(|_| {
            if let Some(w) = &mut self.world {
                w.mount_failed(i);
            }
        })
    }

    /// Stage 0 reads only CPU plan data. No new GPU pages or 3D floors are
    /// created until the previous station and its loader are gone.
    pub fn mount(&mut self, package: &Package, bridge: Option<MapBridge>) -> Result<MountToken, ApiError> {
        self.mount_inner(package, bridge, false)
    }

    fn mount_inner(&mut self, package: &Package, bridge: Option<MapBridge>, requested: bool) -> Result<MountToken, ApiError> {
        let manifest = package.core().manifest();
        let station = self
            .world
            .as_ref()
            .map(|w| {
                let i = w.station(&manifest.station_id).filter(|&i| w.index.stations[i].indoor).ok_or_else(|| invalid("station not in world index"))?;
                if w.active.is_some_and(|a| a != i) {
                    return Err(ApiError::new("confirmation_required", "end the active journey first"));
                }
                Ok(i)
            })
            .transpose()?;
        let options = SceneOptions { keep_geometry: false, ..SceneOptions::default() };
        let (assets, plans, active) = SceneAssets::stage0_from_package(package.core(), None, &options)?;
        self.unmount();
        if let (Some(w), Some(i)) = (&mut self.world, station) {
            w.mount(self.scene.camera_mut(), i, manifest.anchor, requested);
            if !requested {
                self.scene.camera_mut().reset_north();
            }
        }
        let descent = requested.then(|| self.scene.camera().clone());
        self.scene.mount_station(Arc::new(assets));
        if let Some(mut camera) = descent {
            camera.set_scene_bounds(&self.scene.assets().bounds);
            *self.scene.camera_mut() = camera;
        }
        self.plan_store = plans;
        self.scanned_plan_floors = if active < 64 { 1u64 << active } else { 0 };
        self.package = Some(package.core().clone());
        self.fence = Fence { package_generation: package.generation(), overlay_revision: 0 };
        self.bridge = bridge;
        self.load_stage = LoadStage::Stage0Active2d;
        self.auto_frame = if self.framed && !requested { AutoFrame::Station } else { AutoFrame::Off };
        self.unrendered = true;
        self.dirty = true;
        let start = match (self.renderer.take(), self.presenter.format()) {
            (Some(renderer), _) => self.start_station(renderer),
            (None, Some(format)) => self.build_renderer(format),
            (None, None) => Ok(()),
        };
        if let Err(error) = start {
            self.unmount();
            return Err(error);
        }
        self.mount_generation += 1;
        Ok(MountToken { generation: self.mount_generation })
    }

    /// Stop the old producer before dropping its queued uploads and pages.
    /// No surface detach, device reset or pipeline rebuild is involved.
    pub fn unmount(&mut self) -> bool {
        if self.package.take().is_none() {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(worker) = self.worker.take() {
                worker.gate.cancel();
                let _ = worker.thread.join();
            }
            self.resident_3d_floors.clear();
            self.evicted_3d_floors.clear();
            self.landing_reload_pending = None;
        }
        #[cfg(any(target_arch = "wasm32", test))]
        {
            self.stepper = None;
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.unmount_station();
        }
        self.scene.unmount_station();
        if let Some(w) = &mut self.world {
            w.unmount(self.scene.camera_mut());
        }
        self.plan_store = PlanStore::default();
        self.scanned_plan_floors = 0;
        self.frame = FrameSnapshot::default();
        self.label_options = LabelOptions::default();
        self.scratch = LabelScratch::default();
        self.visible.clear();
        self.selected_poi = None;
        self.bridge = None;
        self.seen_revision = None;
        self.fence = EMPTY_FENCE;
        self.route = None;
        self.guided = None;
        self.pip_plan_key = None;
        self.last_pip_cached_hit = false;
        self.estimate = None;
        self.estimate_age_s = 0.0;
        self.estimate_received_at = None;
        #[cfg(test)]
        {
            self.test_clock_offset_s = 0.0;
        }
        self.last_stale = false;
        self.tether_shown = false;
        self.nav = None;
        self.director = NavCamera::new();
        self.glide = DisplayGlide::new();
        self.pins_key = None;
        self.auto_frame = AutoFrame::Off;
        self.build_error = None;
        self.load_stage = LoadStage::Complete;
        self.dirty = true;
        true
    }

    pub fn package_generation(&self) -> u64 {
        self.package.as_ref().map_or(0, |p| p.generation())
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    #[cfg(test)]
    pub(crate) fn scene_mut(&mut self) -> &mut Scene {
        &mut self.scene
    }

    /// The landmarks the trip in progress pins for the label layout.
    pub fn nav_pinned(&self) -> knz_scene::labels::PinnedSet {
        self.label_options.nav_pinned
    }

    /// The camera director's phase of a storey change.
    pub fn nav_axis(&self) -> knz_scene::nav_camera::Axis {
        self.director.axis()
    }

    pub fn load_stage(&self) -> LoadStage {
        self.load_stage
    }

    /// Monotonic GPU device creation epoch (`0` before first attach).
    pub fn gpu_epoch(&self) -> u64 {
        self.gpu_epoch
    }

    /// Active OS thermal ladder tier.
    pub fn thermal_tier(&self) -> ThermalTier {
        self.scene.thermal_tier()
    }

    /// Whether sticky GLES backend preference is active.
    pub fn prefer_gles(&self) -> bool {
        self.prefer_gles
    }

    /// Current camera azimuth in radians (zero JSON, zero allocation).
    pub fn camera_azimuth_rad(&self) -> f32 {
        self.scene.camera().rig().azimuth
    }

    /// Current camera goal span in metres (zero JSON, zero allocation).
    pub fn camera_span_m(&self) -> f32 {
        self.scene.camera().goal().span
    }

    /// Sets an optional cap on simultaneously resident 3D floor meshes (e.g.
    /// `Some(2)` on iOS Safari / low-RAM browsers).
    pub fn set_max_resident_3d_floors(&mut self, max: Option<usize>) {
        self.max_resident_3d_floors = max.filter(|&n| n > 0);
    }

    /// Bitmask of floors touched by the active route (for Stage 1/2 priority).
    fn route_floors_mask(&self) -> u32 {
        let Some(route) = self.scene.route() else { return 0 };
        let assets = self.scene.assets();
        let mut mask = 0u32;
        for leg in &route.legs {
            if let Some(f) = assets.floor_of_level(leg.level) {
                if f < 32 {
                    mask |= 1u32 << f;
                }
            }
        }
        mask
    }

    /// Bitmask of floors (`i < 32`) with 2D plan metadata available.
    fn plan_meta_mask(&self) -> u32 {
        let mut mask = 0u32;
        for (i, plan) in self.scene.assets().plans.floors.iter().take(32).enumerate() {
            if !plan.is_empty() {
                mask |= 1u32 << i;
            }
        }
        mask
    }

    fn mark_floor_plan_scanned(&mut self, floor: usize) {
        if floor < 64 {
            self.scanned_plan_floors |= 1u64 << floor;
        }
    }

    fn is_floor_plan_scanned(&self, floor: usize) -> bool {
        floor < 64 && (self.scanned_plan_floors & (1u64 << floor)) != 0
    }

    /// Ensures storey `floor`'s 2D plan metadata and `PlanPick2d` exist on CPU
    /// (on-demand single-storey streaming scan if Stage 1 has not reached it yet),
    /// uploading it immediately if a renderer is attached and not suspended.
    /// While `self.suspended` is true, GPU uploads are skipped and deferred in
    /// `self.plan_store` until resumed so background state updates never submit
    /// Metal/Vulkan work. Also rebuilds and uploads a floor whose metadata
    /// survived a GPU reset while its `PlanStore` and GPU buffers were dropped.
    fn ensure_floor_plan_ready(&mut self, floor: usize) {
        if floor >= self.scene.assets().floors.len() {
            return;
        }
        let has_meta = self.scene.assets().plans.floor(floor).is_some();
        if has_meta {
            if self.suspended {
                return;
            }
            let needs_gpu_upload = match (&self.gpu, &mut self.renderer) {
                (Some(gpu), Some(renderer)) => {
                    if renderer.has_plan(floor) {
                        false
                    } else if let Some(plan) = self.plan_store.take_floor(floor) {
                        renderer.install_plan(gpu, floor, plan);
                        false
                    } else {
                        true
                    }
                }
                _ => false,
            };
            if !needs_gpu_upload {
                return;
            }
        } else if self.is_floor_plan_scanned(floor) {
            return;
        }
        let Some(package) = self.package.clone() else { return };
        if package.manifest().entries.imdf_manifest.is_none() {
            return;
        }
        #[cfg(test)]
        {
            self.plan_scans += 1;
        }
        let floor_asset = self.scene.assets().floors[floor].clone();
        if let Ok((plan, _)) = build_storey_plan(&package, &floor_asset, false) {
            self.mark_floor_plan_scanned(floor);
            if !plan.is_empty() {
                if !has_meta {
                    let meta = plan.meta_only();
                    let pick2d = PlanPick2d::build(&plan, floor_asset.y);
                    let slab = plan.slab_mask();
                    self.scene.assets_mut().apply_floor_plan_meta(floor, meta, pick2d, slab, &package);
                    self.scene.refresh_camera_bounds();
                }
                if !self.suspended {
                    if let (Some(gpu), Some(renderer)) = (&self.gpu, &mut self.renderer) {
                        renderer.install_plan(gpu, floor, plan);
                        return;
                    }
                }
                if self.plan_store.floors.len() <= floor {
                    self.plan_store.floors.resize_with(floor + 1, || None);
                }
                self.plan_store.floors[floor] = Some(plan);
            }
        }
    }

    /// Ensures the station 2D shell plan is uploaded when attaching while
    /// suspended skipped [`upload_stage0_plans`](Self::upload_stage0_plans).
    #[cfg(any(target_arch = "wasm32", test))]
    fn ensure_shell_plan_ready(&mut self) {
        let Some(package) = self.package.clone() else { return };
        if self.suspended || package.manifest().entries.imdf_manifest.is_none() {
            return;
        }
        if let (Some(gpu), Some(renderer)) = (&self.gpu, &mut self.renderer) {
            if renderer.has_plan_shell() {
                return;
            }
            if let Some(shell) = self.plan_store.take_shell() {
                if !shell.is_empty() {
                    renderer.install_plan_shell(gpu, shell);
                }
                return;
            }
        } else {
            return;
        }
        if self.scene.assets().floors.is_empty() {
            return;
        }
        let active = self.scene.active_floor().min(self.scene.assets().floors.len() - 1);
        let floor_asset = self.scene.assets().floors[active].clone();
        #[cfg(test)]
        {
            self.plan_scans += 1;
        }
        if let Ok((plan, shell)) = build_storey_plan(&package, &floor_asset, true) {
            self.mark_floor_plan_scanned(active);
            if !plan.is_empty() {
                if self.scene.assets().plans.floor(active).is_none() {
                    let meta = plan.meta_only();
                    let pick2d = PlanPick2d::build(&plan, floor_asset.y);
                    let slab = plan.slab_mask();
                    self.scene.assets_mut().apply_floor_plan_meta(active, meta, pick2d, slab, &package);
                    self.scene.refresh_camera_bounds();
                }
                if let (Some(gpu), Some(renderer)) = (&self.gpu, &mut self.renderer) {
                    if !renderer.has_plan(active) {
                        renderer.install_plan(gpu, active, plan);
                    }
                }
            }
            if let Some(shell) = shell.filter(|s| !s.is_empty()) {
                if let (Some(gpu), Some(renderer)) = (&self.gpu, &mut self.renderer) {
                    renderer.install_plan_shell(gpu, shell);
                }
            }
            if let Some(stepper) = &mut self.stepper {
                stepper.stage1_plans.retain(|&f| f != active);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn update_worker_priority(&self) {
        if let Some(worker) = &self.worker {
            worker.priority.active_floor.store(self.scene.active_floor(), Ordering::Release);
            worker.priority.route_floors_mask.store(self.route_floors_mask(), Ordering::Relaxed);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn update_worker_priority(&self) {}

    pub fn is_surface_attached(&self) -> bool {
        self.presenter.is_attached()
    }

    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    /// Why `viewport` cannot be adopted, if it cannot; see [`Viewport::is_valid`].
    pub fn check_viewport(viewport: &Viewport) -> Result<(), ApiError> {
        if viewport.is_valid() {
            return Ok(());
        }
        Err(ApiError::new(
            "invalid_argument",
            format!(
                "the viewport needs a scale_factor from {} to {}, at most {} points a side and finite padding from 0 to {} points",
                Viewport::MIN_SCALE_FACTOR,
                Viewport::MAX_SCALE_FACTOR,
                Viewport::MAX_SIZE_PT,
                Viewport::MAX_SIZE_PT
            ),
        ))
    }

    /// Takes a viewport [`check_viewport`](Self::check_viewport) passed.
    ///
    /// Until the user or a camera command moves the view, the framing of the
    /// station or of a focused place follows the room the chrome leaves: the
    /// chrome and the sheet often report it a few frames after the first
    /// viewport, and a sheet changes detent when a trip ends, a search is
    /// cancelled or a place is shown. A sheet that leaves less than
    /// [`MIN_REFRAME_HEIGHT`] of the view free keeps the framing as it is.
    fn adopt_viewport(&mut self, viewport: Viewport) {
        let changed = self.scene.viewport() != viewport;
        let sliver = self.auto_frame == AutoFrame::Station && !Self::roomy(&viewport);
        if sliver {
            // Before the padding: the station's picture stays where it is, not slid to the sliver's centre.
            self.scene.camera_mut().release_centre();
        }
        self.scene.set_viewport(viewport);
        let sized = viewport.width_px > 0 && viewport.height_px > 0;
        if sized && !self.framed {
            self.framed = true;
            if self.package.is_some() {
                self.scene.frame_station();
                self.scene.settle();
                self.auto_frame = AutoFrame::Station;
            } else if let Some(w) = self.world.as_ref().filter(|w| !w.flying() && self.unrendered && self.mount_generation == 0) {
                w.fit_initial_view(self.scene.camera_mut());
            }
        } else if sized && changed && !sliver {
            self.frame_again();
        }
        self.dirty = true;
    }

    /// Frames the station or the focused place again, if the view is still
    /// that framing: for a new padding or new obstacles.
    fn frame_again(&mut self) {
        match self.auto_frame {
            AutoFrame::Off => return,
            AutoFrame::Station => self.scene.frame_station(),
            AutoFrame::Poi(poi) => {
                self.scene.focus_poi(poi);
            }
        }
        if self.unrendered {
            self.scene.settle();
        }
    }

    /// Whether the padding leaves enough of the view free to frame into; see [`MIN_REFRAME_HEIGHT`].
    fn roomy(viewport: &Viewport) -> bool {
        let size = viewport.size_pt();
        let [_, y0, _, y1] = knz_scene::camera::free_area(size, viewport.padding_pt());
        y1 - y0 >= size[1] * MIN_REFRAME_HEIGHT
    }

    /// Whether [`set_viewport`](Self::set_viewport) must reconfigure the
    /// swapchain: for a new size in pixels, and for one that is attached but
    /// not configured (its setup failed, or a zero size parked it) whatever
    /// the size. A host may send padding every frame a sheet moves, and a
    /// reconfigure is slow on some drivers.
    pub(crate) fn resize_due(was: (u32, u32), now: (u32, u32), attached: bool, configured: bool) -> bool {
        was != now || (attached && !configured)
    }

    /// Adopts the view's size in physical pixels, its density, and the
    /// logical padding other UI covers (a bottom sheet, a search bar). An
    /// invalid viewport (see [`Viewport::is_valid`]) changes nothing and is
    /// an error.
    ///
    /// Only a new size, or a swapchain left unconfigured, reconfigures the
    /// swapchain (see [`resize_due`](Self::resize_due)).
    pub fn set_viewport(&mut self, viewport: Viewport) -> Result<(), ApiError> {
        Self::check_viewport(&viewport)?;
        let was = self.scene.viewport();
        self.adopt_viewport(viewport);
        let size = |v: Viewport| (v.width_px, v.height_px);
        if !Self::resize_due(size(was), size(viewport), self.presenter.is_attached(), self.presenter.is_configured()) {
            return Ok(());
        }
        #[cfg(test)]
        {
            self.resize_calls += 1;
        }
        match &self.gpu {
            Some(gpu) => {
                self.presented_on_surface = false;
                Ok(self.presenter.resize(gpu, viewport.width_px, viewport.height_px)?)
            }
            None => Ok(()),
        }
    }

    /// Takes over a surface and adopts `viewport`: `create` makes the
    /// surface on the instance it is handed, from whatever raw handle the
    /// host supplied. The device, the pipelines and the uploaded meshes are
    /// made on the first attach and kept across detaches.
    ///
    /// A surface attached before is detached first, whatever happens next.
    /// On any error the map has no surface — the host may release both the
    /// old window and the new one — and keeps the viewport it had.
    pub fn attach_surface(
        &mut self,
        viewport: Viewport,
        create: impl FnOnce(&wgpu::Instance) -> Result<wgpu::Surface<'static>, ApiError>,
    ) -> Result<(), ApiError> {
        self.detach_surface();
        Self::check_viewport(&viewport)?;
        if let Err(error) = self.try_attach(viewport, create) {
            // Whichever step failed, nothing of the surface it was handed stays behind.
            self.detach_surface();
            return Err(error);
        }
        self.adopt_viewport(viewport);
        Ok(())
    }

    fn install_gpu(&mut self, gpu: Gpu, on_lost: Option<Box<dyn Fn() + Send + 'static>>) {
        // Each device reports to its own flag and error sink: one dropped on purpose
        // must neither report its successor lost nor show its late errors under it.
        let (lost, error) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let sink = error.clone();
        let report = move |message: String| *sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
        let (flag, on_lost_report) = (lost.clone(), report.clone());
        gpu.set_device_lost_hook(move |reason, message| {
            flag.store(true, Ordering::Release);
            on_lost_report(format!("device lost ({reason:?}): {message}"));
            if let Some(cb) = &on_lost {
                cb();
            }
        });
        gpu.device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| report(e.to_string())));
        self.gpu_epoch = gpu.epoch;
        (self.gpu_lost, self.gpu_error) = (lost, error);
        self.gpu = Some(gpu);
        self.presented_on_surface = false;
    }

    fn try_attach(&mut self, viewport: Viewport, create: impl FnOnce(&wgpu::Instance) -> Result<wgpu::Surface<'static>, ApiError>) -> Result<(), ApiError> {
        let inst = if self.prefer_gles { gles_instance() } else { instance() };
        let surface = create(inst)?;
        if self.gpu.as_ref().is_some_and(Gpu::is_lost) {
            self.drop_gpu();
        }
        if self.gpu.is_none() {
            let options = if self.prefer_gles { GpuOptions::gles() } else { GpuOptions { backends: backends(), ..GpuOptions::default() } };
            let gpu = Gpu::for_surface(inst, &surface, &options)?;
            self.install_gpu(gpu, None);
        }
        self.finish_attach(surface, viewport)
    }

    /// Hands `surface` to the presenter and builds the pipelines for its
    /// format, uploading the meshes, unless the renderer already has both.
    fn finish_attach(&mut self, surface: wgpu::Surface<'static>, viewport: Viewport) -> Result<(), ApiError> {
        let Some(gpu) = &self.gpu else { return Err(ApiError::new("gpu_unavailable", "no device to draw with")) };
        // Before the swapchain exists: attaching in the background configures nothing until the app is active again.
        self.presenter.set_suspended(gpu, self.suspended);
        let format = self.presenter.attach_surface(gpu, surface, viewport.width_px, viewport.height_px)?;
        self.presented_on_surface = false;
        self.build_renderer(format)
    }

    /// Resets per-map 3D mesh tables in `SceneAssets` when replacing a renderer
    /// (format change or device loss) while preserving Stage 0/1 feature IDs,
    /// labels, 2D plan metadata, and `PlanPick2d`.
    fn reset_3d_gpu_state(&mut self) {
        let floor_count = self.scene.assets().floors.len();
        let assets = self.scene.assets_mut();
        assets.meshes.clear();
        assets.circulation = 0..0;
        assets.context_meshes = 0..0;
        assets.ground_meshes = 0..0;
        assets.building_meshes = 0..0;
        assets.host_building_meshes = 0..0;
        assets.host_building_meta.clear();
        assets.outdoor_bounds = knz_scene::math::Aabb::EMPTY;
        assets.prop_catalog = None;
        assets.props = Default::default();
        assets.outdoor_prop_catalog = None;
        assets.outdoor_props = Default::default();
        for f in &mut assets.floors {
            f.meshes = 0..0;
            f.context.clear();
        }
        for f in 0..floor_count {
            self.scene.mark_floor_3d_evicted(f);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.resident_3d_floors.clear();
            self.evicted_3d_floors.clear();
            self.landing_reload_pending = None;
        }
    }

    /// Uploads Stage 0 active storey 2D plan + shell synchronously into `renderer`,
    /// consuming CPU vectors from `self.plan_store` (or rebuilding from the
    /// package after device loss / format change when `plan_store` was already
    /// consumed).
    fn upload_stage0_plans(&mut self, package: &LoadedPackage, gpu: &Gpu, renderer: &mut Renderer) -> Result<(), ApiError> {
        let has_imdf = package.manifest().entries.imdf_manifest.is_some();
        let has_shell_source = has_imdf || package.context_plan_path().is_some();
        let active = self.scene.active_floor();
        let mut need_rebuild_active = false;
        let mut need_rebuild_shell = false;

        if let Some(shell) = self.plan_store.take_shell() {
            gpu.validated(|| {
                renderer.install_plan_shell(gpu, shell);
            })?;
        } else if has_shell_source && !renderer.has_plan_shell() {
            need_rebuild_shell = true;
        }

        if active < self.scene.assets().floors.len() {
            if let Some(plan) = self.plan_store.take_floor(active) {
                gpu.validated(|| {
                    renderer.install_plan(gpu, active, plan);
                })?;
            } else if has_imdf && !renderer.has_plan(active) {
                need_rebuild_active = true;
            }
        }

        if (need_rebuild_active || need_rebuild_shell) && active < self.scene.assets().floors.len() {
            let floor_asset = self.scene.assets().floors[active].clone();
            if let Ok((plan, shell)) = build_storey_plan(package, &floor_asset, need_rebuild_shell) {
                self.mark_floor_plan_scanned(active);
                if need_rebuild_active && !plan.is_empty() {
                    if self.scene.assets().plans.floor(active).is_none() {
                        let meta = plan.meta_only();
                        let pick2d = PlanPick2d::build(&plan, floor_asset.y);
                        let slab = plan.slab_mask();
                        self.scene.assets_mut().apply_floor_plan_meta(active, meta, pick2d, slab, package);
                    }
                    gpu.validated(|| {
                        renderer.install_plan(gpu, active, plan);
                    })?;
                }
                if need_rebuild_shell {
                    if let Some(shell) = shell.filter(|s| !s.is_empty()) {
                        gpu.validated(|| {
                            renderer.install_plan_shell(gpu, shell);
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Builds the pipelines for `format` and starts the progressive 2D-first
    /// loader (Stage 0 active 2D plan immediately → Stage 1 remaining 2D plans
    /// → Stage 2 priority-queued 3D floor GLBs).
    ///
    /// Natively Stage 1 → Stage 2 run strictly serialized on `"knz-meshes"`
    /// under [`gate::Gate`] so peak heap never overlaps plan scans and GLB
    /// decodes and zero GPU batches are submitted while suspended. On Wasm,
    /// [`step_load`](Self::step_load) drives cooperative `<= 4 ms/frame` slices.
    fn build_renderer(&mut self, format: wgpu::TextureFormat) -> Result<(), ApiError> {
        if self.renderer.as_ref().is_some_and(|renderer| renderer.format() == format) {
            return Ok(());
        }
        #[cfg(test)]
        {
            self.geometry_decodes += 1;
        }
        // A build still running was for the renderer this one replaces.
        self.cancel_build();
        self.reset_3d_gpu_state();
        let Some(gpu) = &self.gpu else { return Err(ApiError::new("gpu_unavailable", "no device to draw with")) };
        let gpu = gpu.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let renderer = {
            let cache_dir = self.pipeline_cache_dir.clone().or_else(pipeline_cache::global_dir);
            pipeline_cache::build_renderer(&gpu, format, RendererOptions::for_gpu(&gpu), cache_dir.as_deref())?
        };
        #[cfg(target_arch = "wasm32")]
        let renderer = gpu.validated(|| Renderer::new(&gpu, format, RendererOptions::for_gpu(&gpu)))?;
        self.start_station(renderer)
    }

    /// Shared by a new device (including recovery) and a new station on a live device.
    fn start_station(&mut self, mut renderer: Renderer) -> Result<(), ApiError> {
        let Some(package) = self.package.clone() else {
            self.renderer = Some(renderer);
            self.load_stage = LoadStage::Complete;
            return Ok(());
        };
        let gpu = self.gpu.clone().ok_or_else(|| ApiError::new("gpu_unavailable", "no device to draw with"))?;
        // Stage 0: when not suspended, upload the active storey 2D plan + shell
        // synchronously so frame 1 draws immediately with zero GLB bytes read.
        if !self.suspended {
            self.upload_stage0_plans(&package, &gpu, &mut renderer)?;
        }
        self.load_stage = LoadStage::Stage0Active2d;

        #[cfg(not(target_arch = "wasm32"))]
        {
            let active = self.scene.active_floor();
            let route_mask = self.route_floors_mask();
            let initial_trim_epoch = self.trim_epoch;
            let gate = Arc::new(gate::Gate::new(self.suspended));
            let priority = Arc::new(PriorityState::new(active, route_mask, initial_trim_epoch));
            let (tx, rx) = std::sync::mpsc::channel();
            let floors: Vec<FloorAsset> = self.scene.assets().floors.clone();
            let palette = self.scene.assets().palette;
            let cached_spec = self.scene.assets().circulation_spec.clone();
            let shell_uploaded = renderer.has_plan_shell();
            let uploaded_plans_mask = renderer.plans_gpu_mask();
            let staged_store = std::mem::take(&mut self.plan_store);
            let (worker_gpu, held, prio) = (gpu.clone(), gate.clone(), priority.clone());
            let spawned = std::thread::Builder::new().name("knz-meshes".to_owned()).spawn(move || {
                let _done = held.finish_on_drop();
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_native_progressive_worker(
                        &worker_gpu,
                        &package,
                        &held,
                        &prio,
                        &tx,
                        floors,
                        palette,
                        cached_spec,
                        staged_store,
                        shell_uploaded,
                        uploaded_plans_mask,
                        initial_trim_epoch,
                    )
                }));
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        let _ = tx.send(WorkerMsg::Failed(error));
                    }
                    Err(_) => {
                        let _ = tx.send(WorkerMsg::Failed(ApiError::new("internal_panic", "the mesh build panicked")));
                    }
                }
            });
            if let Ok(thread) = spawned {
                self.worker = Some(ProgressiveBuild { thread, rx, gate, priority });
                self.renderer = Some(renderer);
                self.dirty = true;
                return Ok(());
            }
            // No thread to be had: fall back to synchronous Stage 1 + 2 below.
        }

        #[cfg(target_arch = "wasm32")]
        {
            self.install_wasm_stepper(&package, renderer);
            Ok(())
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            self.renderer = Some(renderer);
            self.run_sync_fallback(&gpu)?;
            self.dirty = true;
            Ok(())
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_sync_fallback(&mut self, gpu: &Gpu) -> Result<(), ApiError> {
        let floors: Vec<FloorAsset> = self.scene.assets().floors.clone();
        let palette = self.scene.assets().palette;
        let cached_spec = self.scene.assets().circulation_spec.clone();
        let shell_uploaded = self.renderer.as_ref().is_some_and(Renderer::has_plan_shell);
        let uploaded_mask = self.renderer.as_ref().map_or(0, Renderer::plans_gpu_mask);
        let staged_store = std::mem::take(&mut self.plan_store);
        let gate = gate::Gate::new(false);
        let initial_trim_epoch = self.trim_epoch;
        let prio = PriorityState::new(self.scene.active_floor(), self.route_floors_mask(), initial_trim_epoch);
        let (tx, rx) = std::sync::mpsc::channel();
        run_native_progressive_worker(
            gpu,
            self.package.as_deref().ok_or_else(no_station)?,
            &gate,
            &prio,
            &tx,
            floors,
            palette,
            cached_spec,
            staged_store,
            shell_uploaded,
            uploaded_mask,
            initial_trim_epoch,
        )?;
        drop(tx);
        for msg in rx {
            self.apply_worker_msg(msg);
        }
        Ok(())
    }

    /// Applies one progressive packet delivered by `"knz-meshes"` on the calling thread.
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_worker_msg(&mut self, msg: WorkerMsg) {
        let Some(package) = self.package.as_deref() else { return };
        self.dirty = true;
        match msg {
            WorkerMsg::ShellPlanReady { upload } => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.install_plan_shell_upload(upload);
                }
            }
            WorkerMsg::PlanReady { floor, meta, pick2d, slab, upload } => {
                self.scene.assets_mut().apply_floor_plan_meta(floor, meta, pick2d, slab, package);
                self.scene.refresh_camera_bounds();
                let _ = self.plan_store.take_floor(floor);
                if let (Some(renderer), Some(upload)) = (&mut self.renderer, upload) {
                    renderer.install_plan_upload(floor, upload);
                }
                if self.load_stage == LoadStage::Stage0Active2d {
                    self.load_stage = LoadStage::Stage1Plans;
                }
            }
            WorkerMsg::Stage1Done => {
                self.plan_store = PlanStore::default();
                for f in 0..self.scene.assets().floors.len() {
                    self.mark_floor_plan_scanned(f);
                }
                if self.load_stage != LoadStage::Complete {
                    self.load_stage = LoadStage::Stage2Meshes;
                }
            }
            WorkerMsg::Floor3dReady { decoded, upload, trim_epoch } => {
                let floor = decoded.floor;
                if trim_epoch < self.trim_epoch && floor != self.scene.active_floor() {
                    drop(upload);
                    if let Some((old_pages, _)) = self.resident_3d_floors.get_mut(floor).and_then(Option::take) {
                        if let Some(renderer) = &mut self.renderer {
                            renderer.evict_pages(old_pages);
                        }
                    }
                    if let Some(floor_asset) = self.scene.assets_mut().floors.get_mut(floor) {
                        floor_asset.meshes = 0..0;
                    }
                    self.scene.mark_floor_3d_evicted(floor);
                    if !self.evicted_3d_floors.contains(&floor) {
                        self.evicted_3d_floors.push(floor);
                    }
                    return;
                }
                let range = self.scene.assets_mut().apply_floor_3d(decoded, package);
                self.scene.refresh_camera_bounds();
                if let Some(renderer) = &mut self.renderer {
                    if self.resident_3d_floors.len() <= floor {
                        self.resident_3d_floors.resize_with(floor + 1, || None);
                    }
                    if let Some((old_pages, _)) = self.resident_3d_floors[floor].take() {
                        renderer.evict_pages(old_pages);
                    }
                    let pages = renderer.install_mesh_batch(range.start, upload);
                    self.resident_3d_lru_clock += 1;
                    self.resident_3d_floors[floor] = Some((pages, self.resident_3d_lru_clock));
                }
                self.evicted_3d_floors.retain(|&f| f != floor);
                if self.landing_reload_pending == Some(floor) {
                    self.landing_reload_pending = None;
                }
                self.scene.mark_floor_3d_ready(floor);
                self.load_stage = LoadStage::Stage2Meshes;
            }
            WorkerMsg::CirculationReady { decoded, upload } => {
                let range = self.scene.assets_mut().apply_circulation_3d(decoded);
                self.scene.refresh_camera_bounds();
                if let Some(renderer) = &mut self.renderer {
                    renderer.install_mesh_batch(range.start, upload);
                }
            }
            WorkerMsg::PropsReady { decoded, upload } => {
                self.scene.assets_mut().apply_props_3d(decoded);
                if let Some(renderer) = &mut self.renderer {
                    renderer.install_props(upload);
                }
            }
            WorkerMsg::ContextReady { decoded, upload } => {
                let range = self.scene.assets_mut().apply_context_3d(decoded);
                self.scene.refresh_camera_bounds();
                if let Some(renderer) = &mut self.renderer {
                    renderer.install_mesh_batch(range.start, upload);
                }
            }
            WorkerMsg::Stage2Done => {
                self.worker = None;
                self.landing_reload_pending = None;
                let active = self.scene.active_floor();
                if self.needs_3d_floor_reload(active) {
                    self.schedule_native_floor_reload(active);
                } else if let Some(to_floor) = self.scene.landing_ghost_floor().filter(|&f| self.needs_3d_floor_reload(f)) {
                    self.landing_reload_pending = Some(to_floor);
                    self.schedule_native_floor_reload(to_floor);
                } else {
                    self.load_stage = LoadStage::Complete;
                }
            }
            WorkerMsg::Failed(error) => {
                self.worker = None;
                self.renderer = None;
                self.reset_3d_gpu_state();
                self.build_error = Some(ApiError::new("map_build_failed", format!("{}: {}", error.code, error.message)));
            }
        }
    }

    /// Non-blocking drain of completed Stage 1 / Stage 2 worker messages.
    /// Returns `true` while the background worker is still running.
    #[cfg(not(target_arch = "wasm32"))]
    fn drain_worker(&mut self) -> bool {
        loop {
            let next = match &self.worker {
                Some(worker) => worker.rx.try_recv(),
                None => return false,
            };
            match next {
                Ok(msg) => self.apply_worker_msg(msg),
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.worker.is_some(),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if self.worker.is_some() {
                        self.apply_worker_msg(WorkerMsg::Failed(ApiError::new("internal_panic", "the mesh build stopped")));
                    }
                    return false;
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn drain_worker(&mut self) -> bool {
        self.load_stage != LoadStage::Complete && self.stepper.is_some()
    }

    /// Builds `WasmLoadStepper` for `renderer` and installs both onto `self`.
    #[cfg(any(target_arch = "wasm32", test))]
    fn install_wasm_stepper(&mut self, package: &LoadedPackage, renderer: Renderer) {
        let floor_count = self.scene.assets().floors.len();
        let manifest = package.manifest();
        let has_imdf = manifest.entries.imdf_manifest.is_some();
        let has_shell_source = has_imdf || package.context_plan_path().is_some();
        let shell_pending = has_shell_source && !renderer.has_plan_shell();
        let stage1_plans: Vec<usize> = if has_imdf { (0..floor_count).filter(|&f| !renderer.has_plan(f)).collect() } else { Vec::new() };
        let stage2_floors: Vec<usize> = (0..floor_count).collect();
        let circulation_pending =
            manifest.entries.circulation_spec.is_some() || manifest.entries.circulation_glb.is_some() || manifest.entries.circulation_fallback_glb.is_some();
        let props_pending = manifest.entries.prop_instances.is_some() || package.context_props_path().is_some();
        let context_pending = manifest.entries.context_glb.is_some() || manifest.entries.context_ground_glb.is_some() || package.context_plan_path().is_some();
        let stepper =
            WasmLoadStepper { shell_pending, stage1_plans, stage2_floors, circulation_pending, props_pending, context_pending, resident_floors: Vec::new() };
        self.load_stage = if stepper.shell_pending || !stepper.stage1_plans.is_empty() {
            LoadStage::Stage1Plans
        } else if stepper.has_stage2_work(self.scene.active_floor(), self.max_resident_3d_floors) {
            LoadStage::Stage2Meshes
        } else {
            LoadStage::Complete
        };
        self.stepper = Some(stepper);
        self.renderer = Some(renderer);
        self.dirty = true;
    }

    /// Test-only helper that drives the exact WebAssembly cooperative stepper
    /// path (`upload_stage0_plans` + [`WasmLoadStepper`] + [`step_load`](Self::step_load))
    /// on a headless native GPU.
    #[cfg(all(not(target_arch = "wasm32"), test))]
    pub(crate) fn build_renderer_with_stepper(&mut self, format: wgpu::TextureFormat) -> Result<(), ApiError> {
        if self.renderer.as_ref().is_some_and(|renderer| renderer.format() == format) {
            return Ok(());
        }
        self.geometry_decodes += 1;
        self.cancel_build();
        self.reset_3d_gpu_state();
        let Some(gpu) = &self.gpu else { return Err(ApiError::new("gpu_unavailable", "no device to draw with")) };
        let gpu = gpu.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let mut renderer = {
            let cache_dir = self.pipeline_cache_dir.clone().or_else(pipeline_cache::global_dir);
            pipeline_cache::build_renderer(&gpu, format, RendererOptions::for_gpu(&gpu), cache_dir.as_deref())?
        };
        #[cfg(target_arch = "wasm32")]
        let mut renderer = gpu.validated(|| Renderer::new(&gpu, format, RendererOptions::for_gpu(&gpu)))?;
        let package = self.package.clone().ok_or_else(no_station)?;
        if !self.suspended {
            self.upload_stage0_plans(&package, &gpu, &mut renderer)?;
        }
        self.load_stage = LoadStage::Stage0Active2d;
        self.install_wasm_stepper(&package, renderer);
        Ok(())
    }

    /// Cooperative single-threaded Stage 1 → Stage 2 loader for WebAssembly.
    /// Runs at most `budget_ms` (clamped to `0.5..=16.0`, doing at least one
    /// unit of work per call when work remains) and returns the updated
    /// [`LoadStage`].
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn step_load(&mut self, budget_ms: f64, now_ms: impl Fn() -> f64) -> LoadStage {
        if self.suspended || self.gpu.is_none() || self.renderer.is_none() || self.stepper.is_none() {
            return self.load_stage;
        }
        let budget = if budget_ms.is_finite() { budget_ms.clamp(0.5, 16.0) } else { 4.0 };
        let start = now_ms();
        let mut did_work = false;

        loop {
            if did_work && (now_ms() - start) >= budget {
                break;
            }
            let active = self.scene.active_floor();
            let route_mask = self.route_floors_mask();
            let cap = self.max_resident_3d_floors;

            // Deferred Stage 0 shell (when attaching while suspended skipped upload_stage0_plans).
            if self.stepper.as_ref().is_some_and(|s| s.shell_pending) {
                did_work = true;
                self.load_stage = LoadStage::Stage1Plans;
                if let Some(s) = &mut self.stepper {
                    s.shell_pending = false;
                }
                self.ensure_shell_plan_ready();
                self.dirty = true;
                continue;
            }

            // Stage 1: stream one remaining 2D plan per slice.
            let next_plan = self.stepper.as_mut().and_then(|s| s.pop_next_plan(active, route_mask));
            if let Some(floor) = next_plan {
                did_work = true;
                self.load_stage = LoadStage::Stage1Plans;
                self.ensure_floor_plan_ready(floor);
                self.dirty = true;
                continue;
            }

            // Stage 2: decode and upload one priority-ordered 3D task per slice.
            let next_task = self.stepper.as_mut().and_then(|s| s.pop_next_stage2(active, route_mask, cap));
            let Some(task) = next_task else {
                self.load_stage = LoadStage::Complete;
                break;
            };
            did_work = true;
            self.load_stage = LoadStage::Stage2Meshes;
            if let Err(error) = self.execute_wasm_stage2_task(task, active, cap) {
                self.stepper = None;
                if let Some(mut renderer) = self.renderer.take() {
                    renderer.unmount_station();
                }
                self.reset_3d_gpu_state();
                self.build_error = Some(ApiError::new("map_build_failed", format!("{}: {}", error.code, error.message)));
                break;
            }
            self.dirty = true;

            if let Some(stepper) = &self.stepper {
                if !stepper.shell_pending && stepper.stage1_plans.is_empty() && !stepper.has_stage2_work(active, cap) {
                    self.load_stage = LoadStage::Complete;
                    break;
                }
            }
        }
        self.load_stage
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn execute_wasm_stage2_task(&mut self, task: Stage2Task, active: usize, cap: Option<usize>) -> Result<(), ApiError> {
        let Some(gpu) = self.gpu.clone() else { return Ok(()) };
        let package = self.package.as_deref().ok_or_else(no_station)?;
        let palette = self.scene.assets().palette;
        match task {
            Stage2Task::Floor(floor) => {
                // Enforce low-RAM / iOS Safari resident 3D floor cap by evicting LRU non-active floor first.
                if let Some(limit) = cap {
                    while let Some(evict) = self.stepper.as_mut().and_then(|s| s.evict_lru_if_full(limit, active)) {
                        let (evicted_floor, pages) = evict;
                        if let Some(renderer) = &mut self.renderer {
                            renderer.evict_pages(pages);
                        }
                        self.scene.mark_floor_3d_evicted(evicted_floor);
                    }
                }
                let (group, prefix) = {
                    let f = &self.scene.assets().floors[floor];
                    (f.group, f.features.clone())
                };
                if let Some(mut decoded) = SceneAssets::decode_floor_3d(package, floor, group, &prefix, &palette, true)? {
                    let upload = gpu.validated(|| MeshBatchUpload::from_chunks(&gpu, &decoded.chunks))?;
                    decoded.release_geometry();
                    let range = self.scene.assets_mut().apply_floor_3d(decoded, package);
                    self.scene.refresh_camera_bounds();
                    if let Some(renderer) = &mut self.renderer {
                        let pages = renderer.install_mesh_batch(range.start, upload);
                        if let Some(stepper) = &mut self.stepper {
                            stepper.record_resident(floor, pages);
                        }
                    }
                    self.scene.mark_floor_3d_ready(floor);
                }
            }
            Stage2Task::Circulation => {
                let floors = self.scene.assets().floors.clone();
                let spec = self.scene.assets().circulation_spec.clone();
                if let Some(mut decoded) = SceneAssets::decode_circulation_3d(package, &floors, spec.as_ref(), &palette)? {
                    let upload = gpu.validated(|| MeshBatchUpload::from_chunks(&gpu, &decoded.chunks))?;
                    decoded.release_geometry();
                    let range = self.scene.assets_mut().apply_circulation_3d(decoded);
                    self.scene.refresh_camera_bounds();
                    if let Some(renderer) = &mut self.renderer {
                        renderer.install_mesh_batch(range.start, upload);
                    }
                }
            }
            Stage2Task::Props => {
                let floors = self.scene.assets().floors.clone();
                if let Some(decoded) = SceneAssets::decode_props_3d(package, &floors, &palette)? {
                    let upload = gpu.validated(|| PropsUpload::from_decoded(&gpu, &decoded))?;
                    self.scene.assets_mut().apply_props_3d(decoded);
                    if let Some(renderer) = &mut self.renderer {
                        renderer.install_props(upload);
                    }
                }
            }
            Stage2Task::Context => {
                let floors = self.scene.assets().floors.clone();
                if let Some(mut decoded) = SceneAssets::decode_context_3d(package, &floors, &palette)? {
                    let slices = decoded.chunk_slices();
                    let upload = gpu.validated(|| MeshBatchUpload::from_chunk_slices(&gpu, &slices))?;
                    decoded.release_geometry();
                    let range = self.scene.assets_mut().apply_context_3d(decoded);
                    self.scene.refresh_camera_bounds();
                    if let Some(renderer) = &mut self.renderer {
                        renderer.install_mesh_batch(range.start, upload);
                    }
                }
            }
        }
        Ok(())
    }

    /// Stops a background build still running, returning once its thread submits
    /// nothing more and the GPU has finished what it did: the renderer it
    /// was for goes with it, and the next attach builds again. A build that
    /// is already done is drained instead.
    fn cancel_build(&mut self) {
        #[cfg(all(not(target_arch = "wasm32"), test))]
        let had_stepper = self.stepper.take().is_some();
        #[cfg(not(all(not(target_arch = "wasm32"), test)))]
        let had_stepper = false;
        if !self.drain_worker() {
            if had_stepper {
                self.renderer = None;
                self.reset_3d_gpu_state();
            }
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = &self.worker {
            worker.gate.cancel();
            if let Some(gpu) = &self.gpu {
                gpu.wait_idle();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.worker = None;
        }
        #[cfg(any(target_arch = "wasm32", test))]
        {
            self.stepper = None;
        }
        self.renderer = None;
        self.reset_3d_gpu_state();
    }

    /// Blocks until the progressive Stage 1 → Stage 2 build running on
    /// `"knz-meshes"` completes, and says how it ended.
    #[cfg(test)]
    pub(crate) fn finish_build(&mut self) -> Result<(), ApiError> {
        #[cfg(not(target_arch = "wasm32"))]
        while self.worker.is_some() {
            let msg = match &self.worker {
                Some(worker) => worker.rx.recv().unwrap_or_else(|_| WorkerMsg::Failed(ApiError::new("internal_panic", "the mesh build stopped"))),
                None => break,
            };
            self.apply_worker_msg(msg);
        }
        self.take_build_error().map_or(Ok(()), Err)
    }

    /// Why the meshes of the last renderer built could not be decoded or
    /// uploaded, once: the map then draws nothing until a surface is
    /// attached again. The C ABI's `knz_map_render_frame` returns it as its
    /// error (`map_build_failed`).
    pub fn take_build_error(&mut self) -> Option<ApiError> {
        self.build_error.take()
    }

    /// The instance a new surface for `backends` must be made on to be drawn
    /// with the device this map already has, if it can be: a WebGPU device
    /// draws to any canvas, a WebGL2 one only to the canvas its context
    /// belongs to. `None`: open a new device with [`Gpu::for_surface_async`].
    pub fn reusable_instance(&self, backends: wgpu::Backends) -> Option<wgpu::Instance> {
        let gpu = self.gpu.as_ref()?;
        (backends == wgpu::Backends::BROWSER_WEBGPU && gpu.info.backend == wgpu::Backend::BrowserWebGpu).then(|| gpu.instance.clone())
    }

    /// [`attach_surface`](Self::attach_surface) for a host that opens the
    /// device itself, asynchronously (a browser): `gpu` is a device opened
    /// for `surface`, or `None` to keep the map's own, which
    /// [`reusable_instance`](Self::reusable_instance) said can draw to it.
    /// A new device replaces the old one with its pipelines and meshes, and
    /// reports its loss and its uncaptured errors to
    /// [`take_gpu_lost`](Self::take_gpu_lost) and [`take_gpu_error`](Self::take_gpu_error)
    /// rather than panicking.
    pub fn attach_opened(&mut self, viewport: Viewport, gpu: Option<Gpu>, surface: wgpu::Surface<'static>) -> Result<(), ApiError> {
        self.attach_opened_with_lost_hook(viewport, gpu, surface, None)
    }

    /// As [`attach_opened`](Self::attach_opened), additionally invoking `on_lost`
    /// when `gpu`'s device-lost callback fires (used by wasm `onGpuLost` without
    /// overwriting the map's own loss tracking).
    pub fn attach_opened_with_lost_hook(
        &mut self,
        viewport: Viewport,
        gpu: Option<Gpu>,
        surface: wgpu::Surface<'static>,
        on_lost: Option<Box<dyn Fn() + Send + 'static>>,
    ) -> Result<(), ApiError> {
        self.detach_surface();
        Self::check_viewport(&viewport)?;
        if let Some(gpu) = gpu {
            self.drop_gpu();
            self.install_gpu(gpu, on_lost);
        }
        if self.gpu.is_none() {
            return Err(ApiError::new("gpu_unavailable", "no device to draw with"));
        }
        if let Err(error) = self.finish_attach(surface, viewport) {
            self.detach_surface();
            return Err(error);
        }
        self.adopt_viewport(viewport);
        Ok(())
    }

    /// Lets go of the surface, the pipelines, the uploaded meshes and the
    /// device: after a lost device or a lost WebGL context the next attach
    /// opens a new device and uploads the station again. The scene, the
    /// camera and the session's state are kept.
    pub fn drop_gpu(&mut self) {
        self.detach_surface();
        self.presenter = SurfacePresenter::new();
        self.renderer = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.worker = None;
        }
        #[cfg(any(target_arch = "wasm32", test))]
        {
            self.stepper = None;
        }
        self.reset_3d_gpu_state();
        self.load_stage = if self.package.is_some() { LoadStage::Stage0Active2d } else { LoadStage::Complete };
        // wgpu's web device does nothing when dropped: the browser keeps it until told otherwise.
        #[cfg(target_arch = "wasm32")]
        if let Some(gpu) = self.gpu.as_ref().filter(|gpu| gpu.info.backend == wgpu::Backend::BrowserWebGpu) {
            gpu.device.destroy();
        }
        self.gpu = None;
        self.presented_on_surface = false;
        // Whatever the old device still reports goes to sinks nobody reads.
        (self.gpu_lost, self.gpu_error) = (Arc::default(), Arc::default());
        self.dirty = true;
    }

    /// True once after the current device was lost.
    pub fn take_gpu_lost(&self) -> bool {
        self.gpu_lost.swap(false, Ordering::AcqRel) || self.gpu.as_ref().is_some_and(Gpu::is_lost)
    }

    /// The last error the current device raised outside an error scope since
    /// this was last asked. A lost device is reported by the frame's status,
    /// and nothing of a device that was dropped shows here.
    pub fn take_gpu_error(&self) -> Option<String> {
        self.gpu_error.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take()
    }

    /// The device drawing this map, once one is open.
    pub fn gpu(&self) -> Option<&Gpu> {
        self.gpu.as_ref()
    }

    /// The adapter drawing this map, for logs and reports.
    pub fn describe_gpu(&self) -> Option<String> {
        self.gpu.as_ref().map(Gpu::describe)
    }

    /// Stops drawing while the app is in the background, and resumes it.
    /// Suspending returns only once the GPU has finished what was submitted.
    pub fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
        self.dirty |= !suspended;
        if suspended {
            // The mesh worker first: once it is parked, the wait below covers everything it submitted.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(worker) = &self.worker {
                worker.gate.set_suspended(true);
            }
            if let Some(gpu) = &self.gpu {
                self.presenter.set_suspended(gpu, true);
            }
            return;
        }
        self.presented_on_surface = false;
        if let Some(gpu) = &self.gpu {
            self.presenter.set_suspended(gpu, false);
        }
        // Flush any active-floor 2D plan deferred while suspended BEFORE unparking the mesh worker
        // so there are zero concurrent queue submissions on resume.
        #[cfg(any(target_arch = "wasm32", test))]
        let stepper_active = self.stepper.is_some();
        #[cfg(not(any(target_arch = "wasm32", test)))]
        let stepper_active = false;
        #[cfg(not(target_arch = "wasm32"))]
        let worker_active = self.worker.is_some();
        #[cfg(target_arch = "wasm32")]
        let worker_active = false;
        if !stepper_active && self.gpu.is_some() && self.renderer.is_some() {
            let active = self.scene.active_floor();
            if !worker_active {
                self.ensure_floor_plan_ready(active);
                #[cfg(not(target_arch = "wasm32"))]
                if self.needs_3d_floor_reload(active) {
                    self.schedule_native_floor_reload(active);
                }
            } else if let (Some(gpu), Some(renderer)) = (&self.gpu, &mut self.renderer) {
                if !renderer.has_plan(active) {
                    if let Some(plan) = self.plan_store.take_floor(active) {
                        renderer.install_plan(gpu, active, plan);
                    }
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = &self.worker {
            worker.gate.set_suspended(false);
        }
    }

    /// Lets go of the surface, synchronously: when this returns the GPU is
    /// idle and the swapchain is gone, so the host may release its window.
    /// A mesh build still running stops, submitting nothing more: the next
    /// attach builds again. Does nothing else when no surface is attached.
    pub fn detach_surface(&mut self) {
        #[cfg(test)]
        {
            self.detach_calls += 1;
        }
        self.cancel_build();
        self.presented_on_surface = false;
        if let Some(gpu) = &self.gpu {
            self.presenter.detach_surface(gpu);
        }
    }

    /// One step of a touch gesture, in logical points and radians; see
    /// [`Camera::gesture`](knz_scene::camera::Camera::gesture). A step with
    /// any non-finite value, or a zoom factor that is not positive, is ignored.
    #[allow(clippy::too_many_arguments)]
    pub fn gesture(&mut self, cx_pt: f32, cy_pt: f32, pan_dx_pt: f32, pan_dy_pt: f32, zoom_factor: f32, d_azimuth_rad: f32, d_tilt_rad: f32) {
        if ![cx_pt, cy_pt, pan_dx_pt, pan_dy_pt, zoom_factor, d_azimuth_rad, d_tilt_rad].iter().all(|v| v.is_finite()) || !(1e-4..=1e4).contains(&zoom_factor) {
            return;
        }
        if let Some(w) = &mut self.world {
            w.cancel();
        }
        self.scene.gesture(cx_pt, cy_pt, pan_dx_pt, pan_dy_pt, zoom_factor, d_azimuth_rad, d_tilt_rad);
        self.auto_frame = AutoFrame::Off;
        self.gesture_active_frames = 2;
        self.dirty = true;
    }

    /// Applies what the session published since the last frame.
    fn sync_bridge(&mut self) {
        let (Some(bridge), Some(package)) = (&self.bridge, &self.package) else { return };
        // Copied out under the read lock; the route conversion below runs after it is released.
        let (fence, route, guided, progress_m, estimate, nav) = {
            let state = bridge.read();
            if self.seen_revision == Some(state.revision) {
                return;
            }
            self.seen_revision = Some(state.revision);
            (state.fence, state.route.clone(), state.guided.clone(), state.route_progress_m, state.estimate, state.nav)
        };
        self.fence = fence;
        // Node indices and coordinates of another package generation mean nothing in this one.
        let ours = fence.package_generation == package.generation();
        let (route, guided, estimate, nav) = if ours { (route, guided, estimate, nav.filter(|n| n.active)) } else { (None, None, None, None) };
        let same_route = match (&self.route, &route) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let same_guided = match (&self.guided, &guided) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same_route {
            // A reroute pins its own landmarks: the next nav view picks them afresh.
            self.pins_key = None;
            self.pip_plan_key = None;
            self.scene.set_route(route.as_deref().map(|route| RoutePath::from_route(route, package)));
            self.scene.set_guided_transitions(guided.as_deref());
            self.route = route;
            self.guided = guided;
            self.update_worker_priority();
        } else if !same_guided {
            self.scene.set_guided_transitions(guided.as_deref());
            self.guided = guided;
        }
        if self.route.is_some() {
            self.scene.set_route_progress(progress_m);
        }
        let estimate_changed = match (self.estimate, estimate) {
            (Some(prev), Some(next)) => prev.seq != next.seq,
            (None, None) => false,
            _ => true,
        };
        if estimate_changed {
            self.estimate_age_s = 0.0;
            self.estimate_received_at = estimate.map(|_| ClockInstant::now());
            #[cfg(test)]
            {
                self.test_clock_offset_s = 0.0;
            }
        }
        self.apply_nav(estimate, nav, progress_m);
        self.estimate = estimate;
        self.nav = nav;
        self.sync_pip_plan();
        self.dirty = true;
    }

    fn current_estimate_age_s(&self) -> f32 {
        let real_elapsed = self.estimate_received_at.map_or(0.0, |t0| t0.elapsed_s(ClockInstant::now()));
        #[cfg(test)]
        let real_elapsed = real_elapsed + self.test_clock_offset_s;
        self.estimate_age_s.max(real_elapsed).min(3600.0)
    }

    /// Advances the synthetic monotonic clock for deterministic idle-stale tests.
    #[cfg(test)]
    pub(crate) fn advance_estimate_clock_for_test(&mut self, delta_s: f32) {
        self.test_clock_offset_s += delta_s.max(0.0);
    }

    /// The trip's share of the picture: the gliding dot, the halo of the raw
    /// estimate, the maneuver arrowhead and the pinned landmarks.
    fn apply_nav(&mut self, estimate: Option<BridgeEstimate>, nav: Option<NavView>, progress_m: f32) {
        match &estimate {
            Some(e) => {
                let fresh = self.estimate.is_none_or(|last| last.seq != e.seq) || self.nav != nav;
                if fresh {
                    let exact = nav::is_exact(e, nav.as_ref()) || self.scene.reduced_motion();
                    self.glide.set_target(nav::dot_enu(e, nav.as_ref()), exact);
                }
            }
            None => self.glide.clear(),
        }
        self.scene.set_riding_elevator(self.package.as_ref().is_some_and(|p| nav::is_riding_elevator(nav.as_ref(), p.graph())));
        let age_s = self.current_estimate_age_s();
        let stale = estimate.as_ref().is_some_and(|e| nav::is_stale(e, nav.as_ref(), age_s));
        self.last_stale = stale;
        self.scene.set_position_halo(nav::halo(estimate.as_ref(), nav.as_ref(), stale));
        let tether = nav::tether(estimate.as_ref(), nav.as_ref(), self.tether_shown);
        self.tether_shown = tether.is_some();
        self.scene.set_off_route_tether(tether);
        self.scene.set_pip_traveller_enu(estimate.as_ref().map(|e| nav::dot_enu(e, nav.as_ref())));
        self.scene.set_trip_active(nav.is_some());
        let cue = if self.route.is_some() { nav::maneuver_along(nav.as_ref(), progress_m) } else { None };
        self.scene.set_route_cue(cue);
        let key = nav::pins_key(nav.as_ref());
        if key != self.pins_key {
            self.pins_key = key;
            self.label_options.nav_pinned = nav::pins(self.scene.assets(), self.scene.route(), nav.as_ref(), progress_m);
        }
    }

    fn position(&self) -> Option<FramePosition> {
        let e = self.estimate?;
        let enu = self.glide.shown().unwrap_or(e.xyz);
        let mut anchor = self.scene.project_position(&UserPosition { enu, level: e.level, accuracy_m: e.accuracy_m, heading_deg: e.heading_deg })?;
        let stale = nav::is_stale(&e, self.nav.as_ref(), self.current_estimate_age_s());
        if nav::halo(Some(&e), self.nav.as_ref(), stale).is_some() {
            // The GPU renderer draws the ground halo around the raw estimate (both active nav and
            // Explore mode): zero the screen radius so host overlays never draw a second disc.
            anchor.accuracy_radius_pt = 0.0;
        }
        Some(FramePosition {
            anchor,
            seq: e.seq,
            tier: e.tier,
            floor_locked: e.floor_locked,
            stale,
            accuracy_m: if e.accuracy_m.is_finite() { e.accuracy_m } else { 0.0 },
        })
    }

    /// Advances the map by `dt_s` seconds and draws it. See the module
    /// documentation; the labels of the frame are in
    /// [`frame_labels`](Self::frame_labels) until the next call.
    pub fn render_frame(&mut self, dt_s: f32) -> Frame {
        self.sync_bridge();
        if self.unrendered {
            self.scene.settle_halo();
        }
        self.unrendered = false;
        if self.estimate.is_some() && dt_s.is_finite() && dt_s > 0.0 {
            self.estimate_age_s = (self.estimate_age_s + dt_s.min(60.0)).min(3600.0);
        }
        let age_s = self.current_estimate_age_s();
        let stale_now = self.estimate.as_ref().is_some_and(|e| nav::is_stale(e, self.nav.as_ref(), age_s));
        if stale_now != self.last_stale {
            self.last_stale = stale_now;
            self.scene.set_position_halo(nav::halo(self.estimate.as_ref(), self.nav.as_ref(), stale_now));
            self.dirty = true;
        }
        let worker_running = self.drain_worker();
        let cue = nav::cue(self.nav.as_ref());
        let active_floor = self.scene.active_floor();
        let reduced = self.scene.reduced_motion();
        let pacing_floor = self.director.drive(&cue, active_floor, self.scene.camera_mut(), dt_s, reduced);
        let gliding = if self.scene.reduced_motion() {
            self.glide.snap();
            false
        } else {
            self.glide.tick(dt_s)
        };
        let thermal = self.scene.thermal_tier();
        let mut animating = self.scene.tick(dt_s) | gliding | pacing_floor;
        if let Some(world) = &mut self.world {
            animating |= world.tick(self.scene.camera_mut(), dt_s);
            if world.should_unmount() {
                self.unmount();
            }
        }
        if let Some(world) = &mut self.world {
            let assets = self.scene.assets().clone();
            world.prepare(self.scene.camera_mut(), &assets);
        }
        self.ensure_landing_ghost_floor_ready();
        self.scene.visible_labels(&self.label_options, &mut self.scratch, &mut self.visible);
        let labels_settling = !self.scene.reduced_motion() && !thermal.pause_non_essential_animations() && self.scratch.is_settling();
        let position = self.position();

        let chevron_moved = self.scene.route_flows() && dt_s.is_finite() && dt_s > 0.0;
        let needs_gpu_render = !self.presented_on_surface || self.dirty || animating || chevron_moved;

        let mut status = FrameStatus::Skipped;
        let mut pip_cached_hit = false;
        let mut pip_deferred = false;
        if self.take_gpu_lost() {
            // Nothing of the old device can be used again: attach a surface to open a new one.
            self.drop_gpu();
            status = FrameStatus::SurfaceLost;
        } else if self.gpu.is_some() && self.renderer.is_some() && self.presenter.is_attached() && !self.suspended {
            if !needs_gpu_render {
                // Zero redundant GPU command-buffer submission when nothing changed since last presentation.
                status = FrameStatus::Unchanged;
                pip_cached_hit = self.last_pip_cached_hit;
            } else {
                self.snapshot_world();
                let (gpu, renderer) = (self.gpu.as_ref().unwrap(), self.renderer.as_mut().unwrap());
                let (st, stats) = self.presenter.render_to_surface(gpu, renderer, &self.frame);
                status = st;
                pip_cached_hit = stats.pip_cached_hit;
                pip_deferred = stats.pip_deferred;
                if status == FrameStatus::Presented {
                    self.presented_on_surface = true;
                } else if status == FrameStatus::SurfaceLost && gpu.is_lost() {
                    self.drop_gpu();
                }
            }
        }
        self.last_pip_cached_hit = pip_cached_hit;
        self.dirty = frame_still_owed(self.dirty, status, worker_running, pip_deferred);
        let viewport = self.scene.viewport();
        let can_draw = self.renderer.is_some() && self.presenter.is_attached() && !self.suspended && viewport.width_px > 0 && viewport.height_px > 0;
        let owed = (self.dirty || worker_running) && can_draw && status != FrameStatus::SurfaceLost;
        let awaiting_stale = !stale_now && self.estimate.as_ref().is_some_and(|e| nav::can_age_stale(e, self.nav.as_ref()));
        let user_gesturing = self.gesture_active_frames > 0;
        self.gesture_active_frames = self.gesture_active_frames.saturating_sub(1);
        let in_cruise = self.nav.is_some_and(|n| n.active && n.stage == knz_nav::types::nav_stage::CRUISE);
        let cruise_cap_slow = in_cruise && !user_gesturing && !pacing_floor && !self.scene.has_non_camera_animation() && self.scene.camera().is_cruise_calm();
        let thermal_cap_slow = thermal.cap_non_gesture_pacing_slow() && !user_gesturing;
        let cap_slow = cruise_cap_slow || thermal_cap_slow;
        let any_motion = animating || labels_settling;
        let full_motion = (any_motion && !cap_slow) || user_gesturing;
        let slow_motion = any_motion && cap_slow;
        let pacing = frame_pacing(self.suspended, full_motion, slow_motion || self.scene.route_flows() || awaiting_stale, owed);
        let active_floor = self.scene.active_floor();
        let floors_plan_mask = self.renderer.as_ref().map_or_else(|| self.plan_meta_mask(), Renderer::plans_gpu_mask);
        let (pip_active, pip_ready, pip_elevator, pip_transition_index) = match (self.scene.pip_config().is_valid_active(), self.scene.pip_plan()) {
            (true, Some(plan)) => (true, self.scene.is_pip_plan_ready(plan), plan.key.kind == ConnectorViewKind::Elevator, plan.key.transition_index as u32),
            _ => (false, false, false, records::KNZ_PIP_NONE),
        };
        Frame {
            status,
            pacing,
            active_floor,
            view_mode: self.scene.mode(),
            fence: self.fence,
            position,
            load_stage: self.load_stage,
            active_floor_3d: self.scene.is_floor_3d_ready(active_floor),
            ready_floors_count: self.scene.ready_3d_floors_count(),
            total_floors_count: self.scene.assets().floors.len(),
            floors_3d_mask: self.scene.ready_3d_floors_mask(),
            floors_plan_mask,
            load_i: self.scene.active_load_i(),
            pip_active,
            pip_ready,
            pip_elevator,
            pip_cached_hit: pip_active && pip_ready && self.last_pip_cached_hit,
            pip_transition_index,
        }
    }

    fn snapshot_world(&mut self) {
        self.scene.snapshot_into(&mut self.frame);
        if let Some(world) = &mut self.world {
            world.decorate(&mut self.frame, self.scene.assets());
        }
    }

    /// The markers and labels on show in the last frame, most important
    /// first: the markers lead, highest priority first, then the labels. A
    /// caller with room for only some of them keeps the head of the list.
    pub fn frame_labels(&self) -> impl ExactSizeIterator<Item = FrameLabel> + '_ {
        let assets = self.scene.assets();
        let markers = self.visible_markers();
        let result_pins_start = self.scratch.result_pins_start();
        let result_set = self.scene.result_set();
        (0..markers.len() + self.visible.len()).map(move |i| match markers.get(i) {
            Some(m) => {
                let selected = i >= result_pins_start
                    && m.class == MarkerClass::ResultPin
                    && result_set.contains_label(m.id)
                    && assets.labels.get(m.id as usize).is_some_and(|s| matches!(s.kind, LabelKind::Poi(poi) if Some(poi) == self.selected_poi));
                FrameLabel {
                    label_id: m.id,
                    x_pt: m.x,
                    y_pt: m.y,
                    depth: m.depth,
                    tier: m.class as u8,
                    selected,
                    floor_tag: false,
                    marker: true,
                    degrade: 0,
                    side: 0,
                    leaving: false,
                    route_floor: false,
                }
            }
            None => {
                let label = &self.visible[i - markers.len()];
                let kind = assets.labels[label.source as usize].kind;
                let is_floor = matches!(kind, LabelKind::Floor(_));
                let route_floor = is_floor && self.scene.is_route_floor(label.source as usize);
                FrameLabel {
                    label_id: label.source,
                    x_pt: label.x,
                    y_pt: label.y,
                    depth: label.depth,
                    tier: label.tier,
                    selected: matches!(kind, LabelKind::Poi(poi) if Some(poi) == self.selected_poi),
                    floor_tag: is_floor,
                    marker: false,
                    degrade: label.degrade as u8,
                    side: label.side as u8,
                    leaving: label.leaving,
                    route_floor,
                }
            }
        })
    }

    /// The markers on show in the last frame.
    fn visible_markers(&self) -> &[knz_scene::labels::VisibleMarker] {
        self.scratch.visible_markers()
    }

    /// Only the result-set pins on show in the last frame; excludes host-set markers.
    fn visible_result_pins(&self) -> &[knz_scene::labels::VisibleMarker] {
        self.scratch.visible_result_pins()
    }

    /// The storey index of a level id, for a call that names one.
    fn floor_of_level_id(&self, id: &str) -> Result<usize, ApiError> {
        let levels = self.package.as_ref().ok_or_else(no_station)?.levels();
        let level = levels.index_of(id).ok_or_else(|| ApiError::new("unknown_level", format!("level {id:?} is not in this package")))?;
        self.scene.assets().floor_of_level(level).ok_or_else(|| ApiError::new("unknown_level", format!("level {id:?} has no floor mesh")))
    }

    fn set_markers(&mut self, call: MarkersCall) -> Result<(), ApiError> {
        if call.markers.len() > MAX_MARKERS {
            return Err(invalid(format!("{} markers; the limit is {MAX_MARKERS}", call.markers.len())));
        }
        let mut markers = Vec::with_capacity(call.markers.len());
        for m in &call.markers {
            let class = MarkerClass::from_name(&m.class).ok_or_else(|| invalid(format!("unknown marker class {:?}", m.class)))?;
            let floor = match (&m.level_id, m.floor) {
                (Some(id), None) => self.floor_of_level_id(id)?,
                (None, Some(floor)) => floor,
                _ => return Err(invalid(format!("marker {}: give exactly one of level_id and floor", m.id))),
            };
            let position = self
                .scene
                .marker_position(floor, m.east_m, m.north_m)
                .ok_or_else(|| ApiError::new("unknown_level", format!("floor {floor} is not in this package")))?;
            markers.push(Marker { id: m.id, class, floor, position, priority: m.priority.unwrap_or_else(|| class.default_priority()) });
        }
        self.scene.set_markers(markers).map_err(|e| invalid(e.to_string()))
    }

    fn set_result_set(&mut self, package: &LoadedPackage, call: &ResultSetCall) -> Value {
        let pois = package.pois();
        let resolved: Vec<PoiIdx> = call.poi_ids.iter().filter_map(|id| pois.index_of(id)).collect();
        let count = self.scene.set_result_set(&resolved);
        json!({ "count": count, "active": count > 0 })
    }

    /// The legs of the active route, as `map.route_floors` reports them.
    fn route_floors(&self, package: &LoadedPackage) -> Value {
        let Some(route) = self.scene.route() else { return json!({ "floors": Value::Array(Vec::new()) }) };
        let assets = self.scene.assets();
        let levels = package.levels();
        let anchor = |t: &knz_scene::route::LegTransition| {
            json!({
                "east_m": t.enu[0],
                "north_m": t.enu[1],
                "to_level_id": levels.get(t.other_level).level_id,
                "to_floor_index": assets.floor_of_level(t.other_level),
                "connector": t.connector,
            })
        };
        let floors: Vec<Value> = route
            .legs
            .iter()
            .enumerate()
            .map(|(leg_index, leg)| {
                let floor = assets.floor_of_level(leg.level);
                json!({
                    "leg_index": leg_index,
                    "level_id": levels.get(leg.level).level_id,
                    "floor_index": floor,
                    "short_name": floor.map(|f| assets.floors[f].short_name.as_str()),
                    "next_anchor": leg.exit.as_ref().map(anchor),
                    "prev_anchor": leg.entry.as_ref().map(anchor),
                })
            })
            .collect();
        json!({ "floors": floors })
    }

    fn show_route_floor(&mut self, call: &RouteFloorCall) -> Result<Value, ApiError> {
        let legs = self.scene.route().map_or(&[][..], |r| &r.legs[..]);
        let leg = match (call.leg_index, call.floor) {
            (Some(leg), None) => leg,
            // The first leg on that storey.
            (None, Some(floor)) => legs.iter().position(|l| self.scene.assets().floor_of_level(l.level) == Some(floor)).unwrap_or(usize::MAX),
            _ => return Err(invalid("give exactly one of leg_index and floor")),
        };
        let shown = self.scene.show_route_leg(leg);
        if shown {
            self.director.forget_follow();
            let active = self.scene.active_floor();
            self.ensure_floor_plan_ready(active);
            self.on_active_floor_changed(active);
            // As for a framed route: the host frames it again itself.
            self.auto_frame = AutoFrame::Off;
            self.scene.camera_mut().release_centre();
        }
        Ok(json!({ "shown": shown, "leg_index": shown.then_some(leg), "view": self.view_json() }))
    }

    /// Recomputes `scene.pip_plan()` only when the active guided route or target
    /// transition index changes (0 work on steady-state frames).
    #[inline(never)]
    fn sync_pip_plan(&mut self) {
        let cfg = self.scene.pip_config();
        if !cfg.enabled {
            if self.pip_plan_key.is_some() || self.scene.pip_plan().is_some() {
                self.pip_plan_key = None;
                self.scene.set_pip_plan(None);
            }
            return;
        }
        let Some(guided) = self.guided.as_ref() else {
            self.pip_plan_key = None;
            self.scene.set_pip_plan(None);
            return;
        };
        let guided_ptr = Arc::as_ptr(guided) as usize;
        let resolved_idx = if let Some(explicit) = cfg.transition_index {
            (explicit < guided.transitions.len()).then_some(explicit)
        } else if let Some(nav_idx) = self.nav.filter(|n| n.active && n.transition_index != u32::MAX).map(|n| n.transition_index as usize) {
            (nav_idx < guided.transitions.len()).then_some(nav_idx)
        } else {
            // Auto-select approaching/active transition within lookahead.
            self.scene.active_transition_index(guided, PIP_LOOKAHEAD_M)
        };
        let Some(idx) = resolved_idx else {
            self.pip_plan_key = None;
            self.scene.set_pip_plan(None);
            return;
        };
        if self.pip_plan_key == Some((guided_ptr, idx)) && self.scene.pip_plan().is_some() {
            return;
        }
        let plan = self.package.as_ref().and_then(|p| self.scene.plan_transition(p, guided, idx));
        self.pip_plan_key = plan.as_ref().map(|_| (guided_ptr, idx));
        self.scene.set_pip_plan(plan);
    }

    /// Parses and applies `map.set_pip` (parsed via `serde_json::Value` to avoid
    /// adding `Deserialize` monomorphization bloat to `knz-ffi`).
    #[inline(never)]
    fn set_pip(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let bad = || invalid("invalid map.set_pip params");
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let obj = root.as_object().ok_or_else(bad)?;
        let enabled = obj.get("enabled").and_then(Value::as_bool).ok_or_else(bad)?;
        let mut rect_pt = [0.0f32; 4];
        if let Some(v) = obj.get("rect_pt").filter(|v| !v.is_null()) {
            let arr = v.as_array().filter(|a| a.len() == 4).ok_or_else(bad)?;
            for (dst, elem) in rect_pt.iter_mut().zip(arr.iter()) {
                let n = elem.as_f64().ok_or_else(bad)? as f32;
                if !n.is_finite() {
                    return Err(bad());
                }
                *dst = n;
            }
        }
        let corner_radius_pt = match obj.get("corner_radius_pt").filter(|v| !v.is_null()) {
            None => PIP_DEFAULT_CORNER_RADIUS_PT,
            Some(v) => {
                let r = v.as_f64().ok_or_else(bad)? as f32;
                if !r.is_finite() || r < 0.0 {
                    return Err(bad());
                }
                r
            }
        };
        let expanded = match obj.get("expanded").filter(|v| !v.is_null()) {
            None => false,
            Some(v) => v.as_bool().ok_or_else(bad)?,
        };
        let transition_index = match obj.get("transition_index").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(usize::try_from(v.as_u64().ok_or_else(bad)?).map_err(|_| bad())?),
        };

        let config = PipConfig { enabled, rect_pt, corner_radius_pt, expanded, transition_index };
        self.scene.set_pip_config(config);
        self.sync_pip_plan();

        let (active, plan_opt) = if config.is_valid_active() { (self.scene.pip_plan().is_some(), self.scene.pip_plan()) } else { (false, None) };
        let plan = plan_opt.filter(|_| active);
        let ready = plan.is_some_and(|p| self.scene.is_pip_plan_ready(p));
        let kind = plan.map(|p| match p.key.kind {
            ConnectorViewKind::Elevator => "elevator",
            ConnectorViewKind::Escalator => "escalator",
            ConnectorViewKind::Stairs => "stairs",
            ConnectorViewKind::Ramp => "ramp",
        });
        let mut stops = Vec::new();
        if let Some(plan) = plan {
            let levels = self.package.as_ref().ok_or_else(no_station)?.levels();
            let (lo_id, lo_short, lo_door, hi_id, hi_short, hi_door) = if plan.anchors.from_y_m <= plan.anchors.to_y_m {
                (
                    plan.key.from_level_id.as_str(),
                    plan.from_short_name.as_str(),
                    plan.anchors.entry_door_bearing_deg,
                    plan.key.to_level_id.as_str(),
                    plan.to_short_name.as_str(),
                    plan.anchors.door_bearing_deg,
                )
            } else {
                (
                    plan.key.to_level_id.as_str(),
                    plan.to_short_name.as_str(),
                    plan.anchors.door_bearing_deg,
                    plan.key.from_level_id.as_str(),
                    plan.from_short_name.as_str(),
                    plan.anchors.entry_door_bearing_deg,
                )
            };
            let ord_of = |id: &str| levels.index_of(id).map_or(0, |l| levels.get(levels.canonical(l)).ordinal);
            stops.reserve(plan.pass_through_rings.len() + 2);
            let mut push_stop = |level_id: &str, short_name: &str, ordinal: i32, is_stop: bool, door_bearing_deg: Option<f32>| {
                let mut m = serde_json::Map::with_capacity(5);
                m.insert("level_id".into(), Value::String(level_id.into()));
                m.insert("short_name".into(), Value::String(short_name.into()));
                m.insert("ordinal".into(), Value::from(ordinal));
                m.insert("is_stop".into(), Value::Bool(is_stop));
                m.insert("door_bearing_deg".into(), door_bearing_deg.map_or(Value::Null, Value::from));
                stops.push(Value::Object(m));
            };
            push_stop(lo_id, lo_short, ord_of(lo_id), true, lo_door);
            for ring in &plan.pass_through_rings {
                push_stop(&ring.level_id, &ring.short_name, ring.ordinal, ring.is_stop, ring.door_bearing_deg);
            }
            if hi_id != lo_id {
                push_stop(hi_id, hi_short, ord_of(hi_id), true, hi_door);
            }
        }
        Ok(json!({
            "active": plan.is_some(),
            "ready": ready,
            "kind": kind,
            "transition_index": plan.map(|p| p.key.transition_index),
            "from_level": plan.map(|p| p.key.from_level_id.as_str()),
            "to_level": plan.map(|p| p.key.to_level_id.as_str()),
            "stops": stops,
            "board_door_deg": plan.and_then(|p| p.anchors.entry_door_bearing_deg),
            "exit_door_deg": plan.and_then(|p| p.anchors.door_bearing_deg),
        }))
    }

    #[inline(never)]
    fn set_thermal_tier_call(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let bad = || invalid("map.set_thermal_tier expects {\"tier\": 0 | 1 | 2 | 3}");
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let obj = root.as_object().ok_or_else(bad)?;
        let raw = obj.get("tier").and_then(Value::as_u64).and_then(|n| u8::try_from(n).ok()).ok_or_else(bad)?;
        let tier = ThermalTier::from_u8(raw).ok_or_else(bad)?;
        self.scene.set_thermal_tier(tier);
        Ok(json!({
            "tier": tier as u8,
            "name": tier.as_str(),
            "scale_cap": tier.scale_cap(),
            "pip_hz": tier.pip_hz(),
            "pause_chevrons": tier.pause_chevrons(),
            "view": self.view_json(),
        }))
    }

    #[inline(never)]
    fn parse_backend_pref(payload: &[u8], optional: bool) -> Result<Option<bool>, ApiError> {
        if optional && payload.iter().all(u8::is_ascii_whitespace) {
            return Ok(None);
        }
        let bad = || invalid("backend must be \"auto\" or \"gles\"");
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let obj = root.as_object().ok_or_else(bad)?;
        match obj.get("backend") {
            None if optional => Ok(None),
            Some(v) => match v.as_str() {
                Some("auto") | Some("vulkan") => Ok(Some(false)),
                Some("gles") | Some("gl") => Ok(Some(true)),
                _ => Err(bad()),
            },
            None => Err(bad()),
        }
    }

    #[inline(never)]
    fn set_backend_call(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        if let Some(gles) = Self::parse_backend_pref(payload, false)? {
            if gles != self.prefer_gles {
                self.prefer_gles = gles;
                self.drop_gpu();
            }
        }
        Ok(json!({
            "prefer_gles": self.prefer_gles,
            "gpu_epoch": self.gpu_epoch,
        }))
    }

    /// Drops the current/lost GPU and swapchain while preserving camera state,
    /// active floor, route, selection, theme, markers, PiP config, and thermal tier.
    /// The host then attaches a fresh surface without reloading the station.
    #[inline(never)]
    fn recover_call(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        if let Some(gles) = Self::parse_backend_pref(payload, true)? {
            self.prefer_gles = gles;
        }
        self.drop_gpu();
        Ok(json!({
            "recovered": true,
            "gpu_epoch": self.gpu_epoch,
            "prefer_gles": self.prefer_gles,
            "view": self.view_json(),
        }))
    }

    fn level_id(&self, floor: usize) -> Option<&str> {
        let package = self.package.as_ref()?;
        self.scene.assets().floors.get(floor).map(|f| package.levels().get(f.level).level_id.as_str())
    }

    /// `{package_generation, label_count, view, load}`: what a host needs to set up its overlay.
    pub fn describe(&self) -> Value {
        let assets = self.scene.assets();
        let floors_plan_mask = self.renderer.as_ref().map_or_else(|| self.plan_meta_mask(), Renderer::plans_gpu_mask);
        json!({
            "package_generation": self.package_generation(),
            "label_count": assets.labels.len(),
            "gpu_epoch": self.gpu_epoch,
            "thermal_tier": self.scene.thermal_tier() as u8,
            "view": self.view_json(),
            "load": json!({
                "stage": self.load_stage as u8,
                "active_floor_3d": self.scene.is_floor_3d_ready(self.scene.active_floor()),
                "ready_floors": self.scene.ready_3d_floors_count(),
                "total_floors": assets.floors.len(),
                "floors_3d_mask": self.scene.ready_3d_floors_mask(),
                "floors_plan_mask": floors_plan_mask,
                "load_i": self.scene.active_load_i(),
            })
        })
    }

    fn set_cutaway_mode(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = ModeCall::parse(payload)?;
        let mode = CutawayMode::from_name(&call.mode).ok_or_else(|| invalid(format!("unknown cutaway mode {:?}", call.mode)))?;
        self.scene.set_cutaway_mode(mode);
        Ok(self.view_json())
    }

    fn view_json(&self) -> Value {
        let floor = self.scene.active_floor();
        // Where the camera is headed, in `map.fly_to`'s units: what it shows once the animation settles.
        let rig = self.scene.camera().goal();
        json!({
            "active_floor": floor,
            "level_id": self.level_id(floor),
            "mode": match self.scene.mode() { ViewMode::Plan2d => "plan_2d", ViewMode::Oblique3d => "oblique_3d" },
            "cutaway": match self.scene.cutaway_mode() {
                CutawayMode::SingleFloor => "single_floor",
                CutawayMode::Stack => "cutaway",
                CutawayMode::StackGhost => "ghost",
                CutawayMode::RouteStack => "route_stack",
            },
            "cutaway_mode": self.scene.cutaway_mode().as_str(),
            "explode": self.scene.explode(),
            "explode_requested": self.scene.explode_requested(),
            "explode_max": self.scene.explode_limit(),
            "reduced_motion": self.scene.reduced_motion(),
            "theme": self.scene.theme().scheme().as_str(),
            "azimuth_rad": rig.azimuth,
            "tilt_rad": rig.tilt,
            "span_m": rig.span,
        })
    }

    fn pick(&mut self, package: &LoadedPackage, call: &PickCall) -> Value {
        let mut options = PickOptions { labels: self.label_options, ..PickOptions::default() };
        if let Some(radius) = call.hit_radius_pt.filter(|r| r.is_finite() && *r >= 0.0) {
            options.hit_radius_pt = radius;
        }
        // Against the visible result pins and labels the last frame drew: what the host shows is what a tap reaches.
        let hit = if call.x_pt.is_finite() && call.y_pt.is_finite() {
            let assets = self.scene.assets();
            if let Some((source, poi)) =
                result_pin_under(call.x_pt, call.y_pt, options.hit_radius_pt, self.visible_result_pins(), self.scene.result_set(), &assets.labels)
            {
                let floor = &assets.floors[source.floor];
                let own = assets.poi_units.get(poi as usize).copied().flatten();
                let (feature, unit_id) = match own {
                    Some((f, feat)) => (Some(feat), assets.floors[f].features.id(feat).map(str::to_owned)),
                    None => (None, None),
                };
                let p = source.position;
                Some(knz_scene::PickResult {
                    floor: source.floor,
                    level: floor.level,
                    feature,
                    unit_id,
                    poi_id: assets.poi_ids.get(poi as usize).cloned(),
                    world: p,
                    enu: [p.x, -p.z, p.y],
                })
            } else {
                self.scene.pick_among(call.x_pt, call.y_pt, &options, &self.visible)
            }
        } else {
            None
        };
        if call.select {
            self.selected_poi = hit.as_ref().and_then(|h| h.poi_id.as_deref()).and_then(|id| package.pois().index_of(id));
            // The highlighted polygon is the selected POI's own, and none for a point POI: the
            // concourse under a gate's label was not what was tapped. Without a POI, the one under the tap.
            let unit = match self.selected_poi {
                Some(poi) => package.pois().get(poi).unit_id.as_deref(),
                None => hit.as_ref().and_then(|h| h.unit_id.as_deref()),
            };
            self.scene.select_unit(unit);
        }
        json!({ "hit": hit.map(|h| json!({
            "floor": h.floor,
            "level_id": package.levels().get(h.level).level_id,
            "unit_id": h.unit_id,
            "poi_id": h.poi_id,
            "enu": h.enu,
        })) })
    }

    /// True when `floor` has a 3D GLB in the package whose meshes are not currently GPU-resident.
    #[cfg(not(target_arch = "wasm32"))]
    fn needs_3d_floor_reload(&self, floor: usize) -> bool {
        #[cfg(test)]
        if self.stepper.is_some() {
            return false;
        }
        if self.gpu.is_none() || self.renderer.is_none() || self.scene.is_floor_3d_ready(floor) {
            return false;
        }
        let Some(floor_asset) = self.scene.assets().floors.get(floor) else { return false };
        let Some(package) = &self.package else { return false };
        let Some(group) = package.levels().groups().get(floor_asset.group as usize) else { return false };
        !group.glb_path.is_empty() && package.glb_range(&group.glb_path).is_ok()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn schedule_native_floor_reload(&mut self, floor: usize) {
        if !self.needs_3d_floor_reload(floor) {
            return;
        }
        if let Some(worker) = &self.worker {
            worker.priority.enqueue_reload_floor(floor);
            if self.load_stage == LoadStage::Complete {
                self.load_stage = LoadStage::Stage2Meshes;
            }
            self.dirty = true;
            return;
        }
        let Some(gpu) = self.gpu.clone() else { return };
        let active = self.scene.active_floor();
        let route_mask = self.route_floors_mask();
        let initial_trim_epoch = self.trim_epoch;
        let gate = Arc::new(gate::Gate::new(self.suspended));
        let priority = Arc::new(PriorityState::new(active, route_mask, initial_trim_epoch));
        let (tx, rx) = std::sync::mpsc::channel();
        let floors: Vec<FloorAsset> = self.scene.assets().floors.clone();
        let palette = self.scene.assets().palette;
        let Some(package) = self.package.clone() else { return };
        let (worker_gpu, held, prio) = (gpu.clone(), gate.clone(), priority.clone());
        let spawned = std::thread::Builder::new().name("knz-meshes".to_owned()).spawn(move || {
            let _done = held.finish_on_drop();
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_native_floor_reload_worker(&worker_gpu, &package, &held, &prio, &tx, floors, palette, vec![floor], initial_trim_epoch)
            }));
            match res {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    let _ = tx.send(WorkerMsg::Failed(error));
                }
                Err(_) => {
                    let _ = tx.send(WorkerMsg::Failed(ApiError::new("internal_panic", "the mesh reload panicked")));
                }
            }
        });
        if let Ok(thread) = spawned {
            self.worker = Some(ProgressiveBuild { thread, rx, gate, priority });
            self.load_stage = LoadStage::Stage2Meshes;
            self.dirty = true;
        } else if !self.suspended {
            let sync_gate = gate::Gate::new(false);
            let sync_prio = PriorityState::new(active, route_mask, initial_trim_epoch);
            let (sync_tx, sync_rx) = std::sync::mpsc::channel();
            let floors: Vec<FloorAsset> = self.scene.assets().floors.clone();
            let Some(package) = &self.package else { return };
            if run_native_floor_reload_worker(&gpu, package, &sync_gate, &sync_prio, &sync_tx, floors, palette, vec![floor], initial_trim_epoch).is_ok() {
                drop(sync_tx);
                for msg in sync_rx {
                    self.apply_worker_msg(msg);
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline(never)]
    fn set_pipeline_cache_dir_call(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let bad = || invalid("map.set_pipeline_cache_dir expects {\"dir\": \"...\"}");
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let obj = root.as_object().ok_or_else(bad)?;
        if obj.len() != 1 {
            return Err(bad());
        }
        let dir_str = obj.get("dir").and_then(Value::as_str).ok_or_else(bad)?;
        let dir = pipeline_cache::validate_dir(dir_str)?;
        self.pipeline_cache_dir = Some(dir.clone());
        pipeline_cache::set_global_dir(dir);
        Ok(json!({ "configured": true, "dir": dir_str }))
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline(never)]
    fn trim_memory_call(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let bad = || invalid("map.trim_memory expects {\"level\": \"background\" | \"critical\"}");
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let obj = root.as_object().ok_or_else(bad)?;
        if obj.len() != 1 {
            return Err(bad());
        }
        let critical = match obj.get("level").and_then(Value::as_str) {
            Some("background") => false,
            Some("critical") => true,
            _ => return Err(bad()),
        };
        let mut released_offscreen = false;
        if let Some(renderer) = &mut self.renderer {
            released_offscreen |= renderer.release_offscreen();
        }
        released_offscreen |= self.presenter.release_transient();

        let mut evicted_floors = 0usize;
        let mut freed_bytes = 0u64;
        if critical && self.renderer.is_some() {
            self.trim_epoch += 1;
            self.landing_reload_pending = None;
            if let Some(worker) = &self.worker {
                worker.priority.active_floor.store(self.scene.active_floor(), Ordering::Release);
                worker.priority.trim_epoch.store(self.trim_epoch, Ordering::Release);
            }
            let _ = self.drain_worker();
            let active = self.scene.active_floor();
            let mut candidates: Vec<(u64, usize)> = self
                .resident_3d_floors
                .iter()
                .enumerate()
                .filter_map(|(floor, slot)| slot.as_ref().filter(|_| floor != active).map(|(_, touched)| (*touched, floor)))
                .collect();
            knz_core::sort::insertion_sort_by(&mut candidates, |a, b| a.cmp(b));
            for (_, floor) in candidates {
                if let Some((pages, _)) = self.resident_3d_floors.get_mut(floor).and_then(Option::take) {
                    freed_bytes += pages.gpu_bytes();
                    if let Some(renderer) = &mut self.renderer {
                        renderer.evict_pages(pages);
                    }
                    if let Some(floor_asset) = self.scene.assets_mut().floors.get_mut(floor) {
                        floor_asset.meshes = 0..0;
                    }
                    self.scene.mark_floor_3d_evicted(floor);
                    if !self.evicted_3d_floors.contains(&floor) {
                        self.evicted_3d_floors.push(floor);
                    }
                    evicted_floors += 1;
                }
            }
        }
        self.presented_on_surface = false;
        Ok(json!({
            "evicted_floors": evicted_floors,
            "freed_bytes": freed_bytes,
            "released_offscreen": released_offscreen,
        }))
    }

    /// Ensures an approaching destination-floor landing ghost (`PR-NAV-LandingGhost`) has its
    /// 3D mesh (and 2D plan) resident even if previously evicted by `map.trim_memory`.
    fn ensure_landing_ghost_floor_ready(&mut self) {
        let Some(to_floor) = self.scene.landing_ghost_floor() else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(Some((_, touched))) = self.resident_3d_floors.get_mut(to_floor) {
                self.resident_3d_lru_clock += 1;
                *touched = self.resident_3d_lru_clock;
            }
            if !self.suspended {
                if self.worker.is_none() && self.renderer.as_ref().is_some_and(|r| !r.has_plan(to_floor)) {
                    self.ensure_floor_plan_ready(to_floor);
                }
                if self.needs_3d_floor_reload(to_floor) && (self.landing_reload_pending != Some(to_floor) || self.worker.is_none()) {
                    self.landing_reload_pending = Some(to_floor);
                    self.schedule_native_floor_reload(to_floor);
                }
            }
        }
        #[cfg(any(target_arch = "wasm32", test))]
        if let Some(stepper) = &mut self.stepper {
            stepper.touch_resident(to_floor);
            if !self.scene.is_floor_3d_ready(to_floor) {
                stepper.ensure_stage2_floor(to_floor);
                if self.load_stage == LoadStage::Complete {
                    self.load_stage = LoadStage::Stage2Meshes;
                }
            }
        }
    }

    fn on_active_floor_changed(&mut self, floor: usize) {
        self.update_worker_priority();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(Some((_, touched))) = self.resident_3d_floors.get_mut(floor) {
                self.resident_3d_lru_clock += 1;
                *touched = self.resident_3d_lru_clock;
            }
            if self.needs_3d_floor_reload(floor) {
                self.schedule_native_floor_reload(floor);
            }
        }
        #[cfg(any(target_arch = "wasm32", test))]
        if let Some(stepper) = &mut self.stepper {
            stepper.touch_resident(floor);
            if !self.scene.is_floor_3d_ready(floor) {
                stepper.ensure_stage2_floor(floor);
                if self.load_stage == LoadStage::Complete {
                    self.load_stage = LoadStage::Stage2Meshes;
                }
            }
        }
    }

    fn set_floor(&mut self, call: &FloorCall) -> Result<(), ApiError> {
        let floor = match (&call.level_id, call.floor) {
            (Some(id), None) => self.floor_of_level_id(id)?,
            (None, Some(floor)) => floor,
            _ => return Err(invalid("give exactly one of level_id and floor")),
        };
        if !self.scene.set_active_floor(floor) {
            return Err(ApiError::new("unknown_level", format!("floor {floor} is not in this package")));
        }
        self.ensure_floor_plan_ready(floor);
        self.on_active_floor_changed(floor);
        Ok(())
    }

    /// The logo of a building label, checked against the manifest's checksum
    /// (parsed via `serde_json::Value` to avoid `Deserialize` monomorphization bloat).
    #[inline(never)]
    fn label_logo(&self, package: &LoadedPackage, payload: &[u8]) -> Result<Value, ApiError> {
        let bad = || invalid("invalid map.label_logo params");
        let root: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let label_id = root.get("label_id").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or_else(bad)?;
        let building = match self.scene.assets().labels.get(label_id as usize).map(|s| s.kind) {
            Some(LabelKind::Building(index)) => &package.building_labels()[index as usize],
            _ => return Err(invalid("label is not a building label")),
        };
        let Some(path) = building.logo.as_deref() else { return Ok(json!({ "logo": Value::Null })) };
        let bytes = package.label_logo(path).map_err(ApiError::from)?;
        let mime = if path.rsplit('.').next().is_some_and(|e| e.eq_ignore_ascii_case("svg")) { "image/svg+xml" } else { "image/png" };
        Ok(serde_json::json!({ "logo": { "path": path, "mime": mime, "base64": crate::api::base64(&bytes) } }))
    }

    #[inline(never)]
    fn labels_catalog(&self, package: &LoadedPackage) -> Value {
        let assets = self.scene.assets();
        let (levels, pois) = (package.levels(), package.pois());
        let labels: Vec<Value> = assets
            .labels
            .iter()
            .enumerate()
            .map(|(label_id, source)| {
                let floor = assets.floors.get(source.floor);
                let mut out = json!({ "label_id": label_id, "floor": source.floor, "tier": source.tier });
                match source.kind {
                    LabelKind::Poi(index) => {
                        let poi = pois.get(index);
                        out["kind"] = json!("poi");
                        out["poi_id"] = json!(poi.id);
                        out["level_id"] = json!(levels.get(poi.level).level_id);
                        out["name"] = json!(poi.name);
                        out["category"] = json!(poi.category);
                        out["icon_id"] = json!(poi.icon_id);
                        out["stanavi_icon"] = json!(stanavi_icon_of_poi(poi));
                        out["accessible"] = json!(poi.accessible);
                    }
                    LabelKind::Floor(_) => {
                        out["kind"] = json!("floor");
                        out["level_id"] = json!(floor.map(|f| levels.get(f.level).level_id.as_str()));
                        out["name"] = json!(floor.map(|f| json!({ "ja": f.short_name, "en": f.short_name })));
                    }
                    LabelKind::Building(index) => {
                        // Each language falls back to the other, so a shell picks `name[lang]` and is done.
                        let label = &package.building_labels()[index as usize];
                        out["kind"] = json!("building");
                        out["building_kind"] = json!(label.kind.name());
                        out["name"] = json!({ "ja": label.name(true), "en": label.name(false) });
                        out["logo"] = json!(label.logo);
                        out["height_m"] = json!(label.height_m);
                    }
                }
                out
            })
            .collect();
        json!({ "package_generation": package.generation(), "labels": labels })
    }

    /// Dispatches one low-frequency call. `payload` is the method's JSON request.
    ///
    /// | Method | Payload | Result |
    /// |---|---|---|
    /// | `map.pick` | `{x_pt, y_pt, select?, hit_radius_pt?}` | `{hit: null \| {floor, level_id, unit_id, poi_id, enu}}`; a hit on a POI's label carries that POI's own `unit_id`, null for a point POI; a tap on a drawn floor tag is a miss |
    /// | `map.set_floor` | `{level_id \| floor}` | view state |
    /// | `map.set_mode` | `{mode: "plan_2d" \| "oblique_3d"}` | view state |
    /// | `map.set_cutaway_mode` | `{mode: "single_floor" \| "stack" \| "stack_ghost" \| "route_stack" \| "cutaway"}` (`"cutaway"` is `"stack"`) | view state: 3D shows the active storey alone (the default), "All floors" stacked below it, or only the active route's storeys (`"route_stack"`, falling back to `"single_floor"` without a route) |
    /// | `map.set_cutaway` | `{mode: "cutaway" \| "ghost"}` (or any `map.set_cutaway_mode` name) | view state |
    /// | `map.gesture_end` | — | view state: finalises a tilt gesture, snapping pitch `< 8°` cleanly back to exact `0.0` 2D ortho (`"plan_2d"`) while keeping bearing |
    /// | `map.reset_north` | — | `{}`; smoothly resets camera azimuth to north-up (`0.0` in 2D / `AZIMUTH_3D` in 3D) |
    /// | `map.set_explode` | `{factor}` (clamped to 1–4; the view eases to it within `explode_max`) | view state |
    /// | `map.set_reduced_motion` | `{reduced}` | view state |
    /// | `map.set_theme` | `{scheme: "light" \| "dark"}` | view state |
    /// | `map.frame_station` | — | view state; until a gesture or another camera command moves the view, a new padding frames the station again |
    /// | `map.focus_poi` | `{poi_id, select?}` | `{focused}`: false for a POI with no label; until a gesture, the floor rail or another camera command moves the view, a new padding centres the POI again |
    /// | `map.frame_route` | — | `{framed}`: false without an active route |
    /// | `map.clear_selection` | — | view state; no unit highlighted, no label flagged selected |
    /// | `map.fly_to` | `{east?, north?, span_m?, azimuth_rad?, tilt_rad?, follow?}` | view state; eases the camera there (snaps with reduced motion); with `follow: true` the point and bearing glide after a moving subject instead, shown at the centre of the free area as the padding changes; during a trip the nav camera director leads it heading-up, turns the exit axis up while orienting and changes one axis at a time across storeys |
    /// | `map.set_obstacles` | `{rects: [{x, y, w, h}]}` (viewport points, at most 8; `[]` clears) | view state; the controls floating over the map replace the last set: no label is drawn under one (the selected one is), and framing keeps clear of those at an edge of the free area, framing the station or a focused place again |
    /// | `map.labels_catalog` | — | `{package_generation, labels: [{label_id, kind, floor, level_id, name, tier, …}]}`; a `kind: "building"` label carries `name: {ja, en}` (each falling back to the other), `building_kind`, `logo` (package path or null) and `height_m` |
    /// | `map.label_logo` | `{label_id}` (a building label) | `{logo: null \| {path, mime, base64}}`: the logo's bytes, checked against the manifest's checksum |
    /// | `map.set_markers` | `{markers: [{id, class, level_id \| floor, east_m, north_m, priority?}]}` (at most 64, unique ids; `[]` clears) | `{markers}`: how many are set; more than 64 is refused, changing nothing |
    /// | `map.set_result_set` | `{poi_ids: [...]}` (`[]` clears) | `{count, active}`: matching POIs project as `KNZ_MARKER_RESULT_PIN` (with catalog `label_id`) while non-matching regular labels go quiet |
    /// | `map.route_floors` | — | `{floors: [{leg_index, level_id, floor_index, short_name, next_anchor?, prev_anchor?}]}`; each anchor `{east_m, north_m, to_level_id, to_floor_index, connector}`; `[]` without a route |
    /// | `map.show_route_floor` | `{leg_index \| floor}` | `{shown, leg_index, view}`: the leg's storey becomes the active one; in plan its leg is framed, in 3D the whole route |
    ///
    /// View state is `{active_floor, level_id, mode, cutaway, cutaway_mode, explode, explode_requested, explode_max, reduced_motion,
    /// azimuth_rad, tilt_rad, span_m}`; `explode` is the spread drawn, `explode_requested` the one asked for and `explode_max`
    /// the widest the view allows (`1` for a single floor);
    /// the last three are where the camera is headed: what it shows once the current animation settles.
    /// [`Self::world_state`] reports the mount identity even when station commands return `no_station`.
    ///
    /// On a world map, `world.search {query}`, `world.labels {}` and `world.state {}`
    /// are read-only. `world.set_visible_lines {line_ids}` filters the network.
    /// `world.pick {x_pt,y_pt,select?}` selects by default; `world.fly_to {line_id}`
    /// fits and isolates a line without selecting a station; `world.fly_to`
    /// accepts `{station_id,span_m?,azimuth_rad?,tilt_rad?}`. Supply catalog facts
    /// with `world.set_package {station_id,size_bytes,cached,unmetered?}` and
    /// reserve sessions with `world.set_journey {station_id?,companion_id?}`.
    /// Echo `request.epoch` in `world.fetched` or `world.failed`, and use
    /// [`Self::mount_requested`] when `can_mount` becomes true. `world.retry {}`
    /// starts a new request for a failed package still in view.
    pub fn call(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        #[cfg(any(not(target_arch = "wasm32"), feature = "transit"))]
        if method == "map.set_rail_frame" {
            return Ok(self.set_rail_frame(payload)?.to_string());
        }
        #[cfg(any(not(target_arch = "wasm32"), feature = "transit"))]
        if method == "world.follow_train" {
            self.follow_train()?;
            return Ok(self.world_state().to_string());
        }
        if let Some(command) = method.strip_prefix("world.") {
            let result = self.world_call(command, payload)?;
            self.dirty |= !matches!(command, "state" | "search" | "labels");
            return Ok(result.to_string());
        }
        let out = match method {
            "map.gesture_end" => {
                self.scene.end_tilt_gesture();
                self.view_json()
            }
            "map.reset_north" => {
                if let Some(w) = &mut self.world {
                    w.cancel();
                }
                self.scene.camera_mut().reset_north();
                json!({})
            }
            "map.set_reduced_motion" => {
                let call = MotionCall::parse(payload)?;
                self.scene.set_reduced_motion(call.reduced);
                self.view_json()
            }
            "map.set_theme" => {
                let call = ThemeCall::parse(payload)?;
                let scheme = ColorScheme::from_name(&call.scheme).ok_or_else(|| invalid(format!("unknown theme scheme {:?}", call.scheme)))?;
                self.scene.set_theme(Theme::for_scheme(scheme));
                self.view_json()
            }
            "map.set_obstacles" => {
                let call = ObstaclesCall::parse(payload)?;
                let rects: Vec<[f32; 4]> = call.rects.iter().map(|r| [r.x, r.y, r.x + r.w, r.y + r.h]).collect();
                let obstacles = Obstacles::new(&rects).ok_or_else(|| {
                    invalid(format!("give at most {} rects of finite x, y and non-negative w, h within {} points", Obstacles::MAX, Viewport::MAX_SIZE_PT))
                })?;
                // Under a sheet leaving a sliver the station's framing stays put, as for a new padding; the next
                // roomy padding frames it with these obstacles.
                let sliver = self.auto_frame == AutoFrame::Station && !Self::roomy(&self.scene.viewport());
                if self.scene.camera_mut().set_obstacles(obstacles) && self.framed && !sliver {
                    self.frame_again();
                }
                self.view_json()
            }
            "map.set_thermal_tier" => self.set_thermal_tier_call(payload)?,
            "map.recover" => self.recover_call(payload)?,
            "map.set_backend" => self.set_backend_call(payload)?,
            #[cfg(not(target_arch = "wasm32"))]
            "map.set_pipeline_cache_dir" => self.set_pipeline_cache_dir_call(payload)?,
            #[cfg(not(target_arch = "wasm32"))]
            "map.trim_memory" => self.trim_memory_call(payload)?,
            #[cfg(not(target_arch = "wasm32"))]
            "map.prewarm_gpu" => prewarm_gpu_call(payload)?,
            _ => self.station_call(method, payload)?,
        };
        // The selected POI's label stays on show under the chrome.
        self.label_options.pinned = self.selected_poi.map(LabelKind::Poi);
        self.dirty = true;
        Ok(out.to_string())
    }

    // Engine and host handoff: world.state is a snapshot, not a queue. The
    // host deduplicates work by epoch and echoes it at each completion.
    fn world_call(&mut self, command: &str, payload: &[u8]) -> Result<Value, ApiError> {
        if command == "state" {
            return Ok(self.world_state());
        }
        let w = self.world.as_mut().ok_or_else(|| invalid("no world index"))?;
        let station = |id: &str| w.station(id).ok_or_else(|| invalid("unknown world station"));
        let camera = self.scene.camera();
        match command {
            "search" => {
                let obj = jp::parse_obj(payload, &["query"])?;
                let hits = w.search(camera, jp::req_str(&obj, "query")?);
                let stations = &w.index.stations;
                let name = |n: &knz_core::world::LocalizedName| json!({"ja":n.ja,"en":n.en});
                let mut results = Vec::with_capacity(hits.len());
                for hit in hits {
                    let mut result = match hit.target {
                        WorldTarget::Station(i) => {
                            json!({"kind":"station","station_id":stations[i].station_id,"name":name(&stations[i].name),"indoor":stations[i].indoor})
                        }
                        WorldTarget::Line(i) => {
                            let l = &w.index.lines[i];
                            json!({"kind":"line","line_id":l.line_id,"name":name(&l.name),"code":l.code,"color_rgb":l.color_rgb})
                        }
                        WorldTarget::Exit { station, exit } => {
                            let s = &stations[station];
                            let e = &s.exits[exit];
                            json!({"kind":"exit","station_id":s.station_id,"node_id":e.node_id,"name":name(&e.name)})
                        }
                        WorldTarget::Facility { station, facility } => {
                            let s = &stations[station];
                            let f = &s.facilities[facility];
                            json!({"kind":"facility","station_id":s.station_id,"poi_id":f.poi_id,"level_id":f.level_id,"category":f.category,"name":name(&f.name)})
                        }
                    };
                    result["distance_m"] = json!(hit.distance_m);
                    results.push(result);
                }
                return Ok(json!({"results":results}));
            }
            "labels" => {
                let labels = w
                    .labels(camera)
                    .into_iter()
                    .enumerate()
                    .filter(|(_, a)| a.visible)
                    .map(|(i, a)| {
                        let s = &w.index.stations[i];
                        let badges = w
                            .visible_lines()
                            .filter(|l| s.line_ids.contains(&l.line_id))
                            .map(|l| json!({"line_id":l.line_id,"code":l.code,"color_rgb":l.color_rgb}))
                            .collect::<Vec<_>>();
                        json!({"station_id":s.station_id,"x_pt":a.x,"y_pt":a.y,
                            "name":json!({"ja":s.name.ja,"en":s.name.en}),"badges":badges,"station_codes":s.station_codes})
                    })
                    .collect::<Vec<_>>();
                return Ok(json!({"labels":labels}));
            }
            "set_visible_lines" => {
                let obj = jp::parse_obj(payload, &["line_ids"])?;
                let ids = jp::req_vec_str(&obj, "line_ids")?;
                if ids.iter().any(|id| !w.index.lines.iter().any(|l| l.line_id == *id)) {
                    return Err(invalid("unknown world line"));
                }
                w.set_visible_lines(&ids);
            }
            "pick" => {
                let obj = jp::parse_obj(payload, &["x_pt", "y_pt", "select"])?;
                let hit = w.pick(camera, jp::req_f32(&obj, "x_pt")?, jp::req_f32(&obj, "y_pt")?);
                let select = jp::default_bool(&obj, "select", true)?;
                if let Some(i) = hit.filter(|_| select) {
                    let reduced = self.scene.reduced_motion();
                    w.fly_to(self.scene.camera_mut(), i, 120., reduced);
                    self.auto_frame = AutoFrame::Off;
                }
                return Ok(json!({"station_id":hit.map(|i|&w.index.stations[i].station_id)}));
            }
            "fly_to" => {
                let obj = jp::parse_obj(payload, &["station_id", "span_m", "azimuth_rad", "tilt_rad", "line_id"])?;
                if let Some(id) = jp::opt_str(&obj, "line_id")? {
                    if ["station_id", "span_m", "azimuth_rad", "tilt_rad"].iter().any(|key| obj.get(key).is_some()) {
                        return Err(invalid("line flight takes only line_id"));
                    }
                    let line = w.index.lines.iter().position(|l| l.line_id == id).ok_or_else(|| invalid("unknown world line"))?;
                    let reduced = self.scene.reduced_motion();
                    w.fit_line(self.scene.camera_mut(), line, reduced);
                    self.auto_frame = AutoFrame::Off;
                    return Ok(self.world_state());
                }
                let i = station(jp::req_str(&obj, "station_id")?)?;
                let bearing = jp::opt_f32(&obj, "azimuth_rad")?;
                let tilt = jp::opt_f32(&obj, "tilt_rad")?;
                if tilt.is_some_and(|t| !(0.0..=knz_scene::camera::MAX_TILT).contains(&t)) {
                    return Err(invalid("invalid tilt"));
                }
                let span = jp::opt_f32(&obj, "span_m")?.unwrap_or(120.);
                if !(14.0..=120_000.).contains(&span) {
                    return Err(invalid("invalid world span"));
                }
                let reduced = self.scene.reduced_motion();
                w.fly_to_pose(self.scene.camera_mut(), i, span, [bearing, tilt], reduced);
                self.auto_frame = AutoFrame::Off;
            }
            "set_package" => {
                let obj = jp::parse_obj(payload, &["station_id", "size_bytes", "cached", "unmetered"])?;
                let i = station(jp::req_str(&obj, "station_id")?)?;
                let size = jp::opt_u64(&obj, "size_bytes")?.ok_or_else(|| invalid("missing package size"))?;
                let cached = jp::req_bool(&obj, "cached")?;
                w.unmetered = jp::default_bool(&obj, "unmetered", w.unmetered)?;
                w.package(i, size, cached);
            }
            "set_journey" => {
                let obj = jp::parse_obj(payload, &["station_id", "companion_id"])?;
                let active = jp::opt_str(&obj, "station_id")?.map(station).transpose()?;
                let companion = jp::opt_str(&obj, "companion_id")?.map(station).transpose()?;
                w.journey(active, companion);
                if w.should_unmount() {
                    self.unmount();
                }
            }
            "retry" => return Ok(json!({"accepted":w.retry()})),
            "fetched" | "failed" => {
                let obj = jp::parse_obj(payload, &["epoch"])?;
                let epoch = jp::opt_u64(&obj, "epoch")?.ok_or_else(|| invalid("missing epoch"))?;
                let accepted = if command == "fetched" { w.fetched(epoch) } else { w.fail(epoch) };
                return Ok(json!({"accepted":accepted}));
            }
            _ => return Err(invalid("unknown world method")),
        }
        Ok(self.world_state())
    }

    /// Station-relative commands (including `map.fly_to` in local metres).
    /// Check the mount before parsing any station-specific arguments.
    fn station_call(&mut self, method: &str, payload: &[u8]) -> Result<Value, ApiError> {
        let package = self.package.clone().ok_or_else(no_station)?;
        let out = match method {
            "map.pick" => self.pick(&package, &PickCall::parse(payload)?),
            "map.set_floor" => {
                self.set_floor(&FloorCall::parse(payload)?)?;
                // Framing the focused place again would take the map back to its storey.
                if matches!(self.auto_frame, AutoFrame::Poi(_)) {
                    self.auto_frame = AutoFrame::Off;
                    self.scene.camera_mut().release_centre();
                }
                self.view_json()
            }
            "map.set_mode" => {
                let call = ModeCall::parse(payload)?;
                self.scene.set_mode(match call.mode.as_str() {
                    "plan_2d" => ViewMode::Plan2d,
                    "oblique_3d" => ViewMode::Oblique3d,
                    other => return Err(invalid(format!("unknown view mode {other:?}"))),
                });
                self.view_json()
            }
            "map.set_cutaway_mode" => self.set_cutaway_mode(payload)?,
            // The name the stack modes were set by before single-floor focus.
            "map.set_cutaway" => self.set_cutaway_mode(payload)?,
            "map.set_explode" => {
                let call = ExplodeCall::parse(payload)?;
                if !call.factor.is_finite() {
                    return Err(invalid("factor must be finite"));
                }
                self.scene.set_explode(call.factor);
                self.view_json()
            }
            "map.frame_station" => {
                self.director.forget_follow();
                self.scene.frame_station();
                self.auto_frame = AutoFrame::Station;
                self.view_json()
            }
            "map.frame_route" => {
                // A route planned since the last frame is framed too.
                self.sync_bridge();
                self.scene.frame_route();
                let framed = self.scene.route().is_some();
                if framed {
                    self.director.forget_follow();
                    // The host frames a preview again itself; until then a new padding leaves the picture alone.
                    self.auto_frame = AutoFrame::Off;
                    self.scene.camera_mut().release_centre();
                }
                json!({ "framed": framed })
            }
            "map.clear_selection" => {
                self.selected_poi = None;
                self.scene.select_unit(None);
                self.view_json()
            }
            "map.focus_poi" => {
                let call = FocusCall::parse(payload)?;
                let (poi, unit_id) = {
                    let pois = package.pois();
                    let poi =
                        pois.index_of(&call.poi_id).ok_or_else(|| ApiError::new("unknown_poi", format!("POI {:?} is not in this package", call.poi_id)))?;
                    (poi, pois.get(poi).unit_id.clone())
                };
                let focused = self.scene.focus_poi(poi);
                if focused {
                    self.director.forget_follow();
                    self.auto_frame = AutoFrame::Poi(poi);
                    let active = self.scene.active_floor();
                    self.ensure_floor_plan_ready(active);
                    self.on_active_floor_changed(active);
                }
                if call.select {
                    self.selected_poi = Some(poi);
                    self.scene.select_unit(unit_id.as_deref());
                }
                json!({ "focused": focused })
            }
            "map.fly_to" => {
                let call = FlyToCall::parse(payload)?;
                let values = [call.east, call.north, call.span_m, call.azimuth_rad, call.tilt_rad, call.duration_ms];
                if values.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(invalid("every value given must be finite"));
                }
                self.auto_frame = AutoFrame::Off;
                let reduced = self.scene.reduced_motion();
                let camera = self.scene.camera_mut();
                let positioned = call.east.is_some() || call.north.is_some();
                if positioned && call.azimuth_rad.is_none() {
                    camera.release_bearing();
                }
                let before = camera.goal();
                if call.follow {
                    self.director.note_follow(call.east, call.north, call.azimuth_rad);
                    camera.follow(call.east, call.north, call.azimuth_rad);
                    camera.fly_to(None, None, None, call.span_m, None, call.tilt_rad);
                } else {
                    camera.fly_to(call.east, call.north, None, call.span_m, call.azimuth_rad, call.tilt_rad);
                    if positioned {
                        // A jump to a place shows it at the free area's centre, not in a followed view's lower third
                        // or under a stale viewport's shift.
                        camera.set_follow_lead(0.0);
                        camera.centre_on_free_area();
                    }
                    camera.release_centre();
                    self.director.forget_follow();
                }
                // Huge finite coordinates would otherwise poison the camera. A bearing-only
                // call keeps a framing that deliberately aims past the margin.
                if positioned {
                    camera.clamp_target();
                }
                if let Some(ms) = call.duration_ms.filter(|_| !call.follow && camera.goal() != before) {
                    camera.set_next_fly_duration_s(ms * 0.001);
                }
                if let Some(world) = &mut self.world {
                    if !call.follow && positioned {
                        world.local_move(camera, reduced);
                    } else {
                        world.cancel();
                    }
                }
                self.view_json()
            }
            "map.labels_catalog" => self.labels_catalog(&package),
            "map.label_logo" => self.label_logo(&package, payload)?,
            "map.set_markers" => {
                self.set_markers(MarkersCall::parse(payload)?)?;
                json!({ "markers": self.scene.markers().len() })
            }
            "map.set_result_set" => self.set_result_set(&package, &ResultSetCall::parse(payload)?),
            "map.route_floors" => {
                // A route planned since the last frame has its legs too.
                self.sync_bridge();
                self.route_floors(&package)
            }
            "map.show_route_floor" => {
                self.sync_bridge();
                self.show_route_floor(&RouteFloorCall::parse(payload)?)?
            }
            "map.set_pip" => {
                self.sync_bridge();
                self.set_pip(payload)?
            }
            other => return Err(ApiError::new("unknown_method", format!("unknown method {other:?}"))),
        };
        Ok(out)
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // The swapchain must not outlive work still queued against it.
        self.detach_surface();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage2Task {
    Floor(usize),
    Circulation,
    Props,
    Context,
}

#[cfg(any(target_arch = "wasm32", test))]
impl WasmLoadStepper {
    fn is_resident(&self, floor: usize) -> bool {
        self.resident_floors.iter().any(|(f, _)| *f == floor)
    }

    fn touch_resident(&mut self, floor: usize) {
        if let Some(pos) = self.resident_floors.iter().position(|(f, _)| *f == floor) {
            let entry = self.resident_floors.remove(pos);
            self.resident_floors.push(entry);
        }
    }

    fn ensure_stage2_floor(&mut self, floor: usize) {
        if !self.is_resident(floor) && !self.stage2_floors.contains(&floor) {
            self.stage2_floors.push(floor);
        }
    }

    fn record_resident(&mut self, floor: usize, pages: InstalledPages) {
        self.resident_floors.retain(|(f, _)| *f != floor);
        self.resident_floors.push((floor, pages));
    }

    fn evict_lru_if_full(&mut self, cap: usize, active: usize) -> Option<(usize, InstalledPages)> {
        if self.resident_floors.len() < cap {
            return None;
        }
        let pos = self.resident_floors.iter().position(|(f, _)| *f != active).unwrap_or(0);
        let (floor, pages) = self.resident_floors.remove(pos);
        Some((floor, pages))
    }

    fn pop_next_plan(&mut self, active: usize, route_mask: u32) -> Option<usize> {
        let best = self.stage1_plans.iter().enumerate().min_by_key(|(_, &f)| floor_priority(f, active, route_mask))?.0;
        Some(self.stage1_plans.swap_remove(best))
    }

    fn can_decode_floor(&self, floor: usize, active: usize, cap: Option<usize>) -> bool {
        match cap {
            None => true,
            Some(limit) => floor == active || self.resident_floors.len() < limit,
        }
    }

    fn has_stage2_work(&self, active: usize, cap: Option<usize>) -> bool {
        self.circulation_pending || self.props_pending || self.context_pending || self.stage2_floors.iter().any(|&f| self.can_decode_floor(f, active, cap))
    }

    fn pop_next_stage2(&mut self, active: usize, route_mask: u32, cap: Option<usize>) -> Option<Stage2Task> {
        let mut best: Option<((u8, usize), Stage2Task)> = None;
        for &f in &self.stage2_floors {
            if !self.can_decode_floor(f, active, cap) {
                continue;
            }
            let key = floor_priority(f, active, route_mask);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Floor(f)));
            }
        }
        if self.circulation_pending {
            let key = (3u8, 0usize);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Circulation));
            }
        }
        if self.props_pending {
            let key = (4u8, 0usize);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Props));
            }
        }
        if self.context_pending {
            let key = (6u8, 0usize);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Context));
            }
        }
        let (_, task) = best?;
        match task {
            Stage2Task::Floor(f) => {
                if let Some(pos) = self.stage2_floors.iter().position(|&x| x == f) {
                    self.stage2_floors.swap_remove(pos);
                }
            }
            Stage2Task::Circulation => self.circulation_pending = false,
            Stage2Task::Props => self.props_pending = false,
            Stage2Task::Context => self.context_pending = false,
        }
        Some(task)
    }
}

/// Native `"knz-meshes"` progressive worker: strictly serializes deferred
/// Stage 0 → Stage 1 (remaining 2D plans) → Stage 2 (priority-sorted 3D floors,
/// circulation, props, context) under `gate`, dropping CPU geometry buffers
/// immediately after every GPU upload so peak heap stays well under 50 MiB.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn run_native_progressive_worker(
    gpu: &Gpu,
    package: &LoadedPackage,
    gate: &gate::Gate,
    priority: &PriorityState,
    tx: &std::sync::mpsc::Sender<WorkerMsg>,
    floors: Vec<FloorAsset>,
    palette: Palette,
    cached_spec: Option<CirculationSpec>,
    mut staged_store: PlanStore,
    mut shell_uploaded: bool,
    mut uploaded_plans_mask: u32,
    mut last_trim_epoch: u64,
) -> Result<(), ApiError> {
    let has_imdf = package.manifest().entries.imdf_manifest.is_some();
    let mut prefix_features: Vec<FeatureTable> = floors.iter().map(|f| f.features.clone()).collect();
    let is_plan_uploaded = |mask: u32, f: usize| f < 32 && (mask & (1u32 << f)) != 0;

    // Helper: runs one GPU upload under `gate.submit` with validation; returns
    // `Ok(None)` when cancelled so the worker stops cleanly without error.
    let upload_gated = |build: &mut dyn FnMut()| -> Result<bool, ApiError> {
        let mut val_err: Option<ApiError> = None;
        let ran = gate.submit(&mut || {
            if let Err(e) = gpu.validated(&mut *build) {
                val_err = Some(e.into());
            }
        });
        if let Some(err) = val_err {
            return Err(err);
        }
        Ok(ran)
    };

    // ── Deferred Stage 0 (only when attached while suspended) ──
    if let Some(shell) = staged_store.take_shell() {
        if !shell_uploaded && !shell.is_empty() {
            let mut slot = Some(shell);
            let mut out = None;
            if !upload_gated(&mut || {
                if let Some(s) = slot.take() {
                    out = PlanUpload::from_plan(gpu, s);
                }
            })? {
                return Ok(());
            }
            if let Some(upload) = out {
                shell_uploaded = true;
                if tx.send(WorkerMsg::ShellPlanReady { upload }).is_err() {
                    return Ok(());
                }
            }
        }
    }

    let initial_active = priority.active_floor.load(Ordering::Relaxed);
    if initial_active < floors.len() && !is_plan_uploaded(uploaded_plans_mask, initial_active) {
        if let Some(plan) = staged_store.take_floor(initial_active) {
            if !plan.is_empty() {
                let meta = plan.meta_only();
                if prefix_features[initial_active].is_empty() && !meta.units.is_empty() {
                    prefix_features[initial_active] = FeatureTable::from_units(&meta.units);
                }
                let pick2d = PlanPick2d::build(&plan, floors[initial_active].y);
                let slab = plan.slab_mask();
                let mut slot = Some(plan);
                let mut out = None;
                if !upload_gated(&mut || {
                    if let Some(p) = slot.take() {
                        out = PlanUpload::from_plan(gpu, p);
                    }
                })? {
                    return Ok(());
                }
                if initial_active < 32 {
                    uploaded_plans_mask |= 1u32 << initial_active;
                }
                if tx.send(WorkerMsg::PlanReady { floor: initial_active, meta, pick2d, slab, upload: out }).is_err() {
                    return Ok(());
                }
            }
        }
    }

    // ── Stage 1: Remaining 2D plans (strictly before any Stage 2 GLB decode) ──
    let has_shell_source = has_imdf || package.context_plan_path().is_some();
    if has_shell_source && !floors.is_empty() {
        // If shell was still not uploaded (e.g., suspended attach after device loss), build it now.
        if !shell_uploaded {
            let active = priority.active_floor.load(Ordering::Relaxed).min(floors.len() - 1);
            if let Ok((plan, shell)) = build_storey_plan(package, &floors[active], true) {
                if let Some(shell) = shell.filter(|s| !s.is_empty()) {
                    let mut slot = Some(shell);
                    let mut out = None;
                    if !upload_gated(&mut || {
                        if let Some(s) = slot.take() {
                            out = PlanUpload::from_plan(gpu, s);
                        }
                    })? {
                        return Ok(());
                    }
                    if let Some(upload) = out {
                        shell_uploaded = true;
                        let _ = tx.send(WorkerMsg::ShellPlanReady { upload });
                    }
                }
                if !is_plan_uploaded(uploaded_plans_mask, active) && !plan.is_empty() {
                    let meta = plan.meta_only();
                    if prefix_features[active].is_empty() && !meta.units.is_empty() {
                        prefix_features[active] = FeatureTable::from_units(&meta.units);
                    }
                    let pick2d = PlanPick2d::build(&plan, floors[active].y);
                    let slab = plan.slab_mask();
                    let mut slot = Some(plan);
                    let mut out = None;
                    if !upload_gated(&mut || {
                        if let Some(p) = slot.take() {
                            out = PlanUpload::from_plan(gpu, p);
                        }
                    })? {
                        return Ok(());
                    }
                    if active < 32 {
                        uploaded_plans_mask |= 1u32 << active;
                    }
                    if tx.send(WorkerMsg::PlanReady { floor: active, meta, pick2d, slab, upload: out }).is_err() {
                        return Ok(());
                    }
                }
            }
        }

        let uploaded_count = (0..floors.len()).filter(|&f| is_plan_uploaded(uploaded_plans_mask, f)).count();
        if has_imdf && uploaded_count < floors.len() {
            let skip_floor = (0..floors.len()).find(|&f| is_plan_uploaded(uploaded_plans_mask, f));
            if let Ok(remaining) = build_remaining_plans(package, &floors, skip_floor) {
                for (f, plan) in remaining {
                    if is_plan_uploaded(uploaded_plans_mask, f) || plan.is_empty() {
                        continue;
                    }
                    let meta = plan.meta_only();
                    if prefix_features[f].is_empty() && !meta.units.is_empty() {
                        prefix_features[f] = FeatureTable::from_units(&meta.units);
                    }
                    let pick2d = PlanPick2d::build(&plan, floors[f].y);
                    let slab = plan.slab_mask();
                    let mut slot = Some(plan);
                    let mut out = None;
                    if !upload_gated(&mut || {
                        if let Some(p) = slot.take() {
                            out = PlanUpload::from_plan(gpu, p);
                        }
                    })? {
                        return Ok(());
                    }
                    if f < 32 {
                        uploaded_plans_mask |= 1u32 << f;
                    }
                    if tx.send(WorkerMsg::PlanReady { floor: f, meta, pick2d, slab, upload: out }).is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }
    // Drop any leftover staged CPU plan vectors before Stage 2 begins.
    drop(staged_store);
    let _ = shell_uploaded;
    if tx.send(WorkerMsg::Stage1Done).is_err() {
        return Ok(());
    }

    // ── Stage 2: Priority-queued 3D floor GLBs + circulation + props + context ──
    let manifest = package.manifest();
    let mut pending_floors: Vec<usize> = (0..floors.len()).collect();
    let mut circulation_pending =
        manifest.entries.circulation_spec.is_some() || manifest.entries.circulation_glb.is_some() || manifest.entries.circulation_fallback_glb.is_some();
    let mut props_pending = manifest.entries.prop_instances.is_some() || package.context_props_path().is_some();
    let mut context_pending = manifest.entries.context_glb.is_some() || manifest.entries.context_ground_glb.is_some() || package.context_plan_path().is_some();

    loop {
        let obs_epoch = priority.trim_epoch.load(Ordering::Acquire);
        let active = priority.active_floor.load(Ordering::Acquire);
        if obs_epoch > last_trim_epoch {
            last_trim_epoch = obs_epoch;
            pending_floors.retain(|&f| f == active);
        }
        priority.drain_reload_floors(&mut pending_floors);
        let route_mask = priority.route_floors_mask.load(Ordering::Relaxed);
        let mut best: Option<((u8, usize), Stage2Task)> = None;
        for &f in &pending_floors {
            let key = floor_priority(f, active, route_mask);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Floor(f)));
            }
        }
        if circulation_pending {
            let key = (3u8, 0usize);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Circulation));
            }
        }
        if props_pending {
            let key = (4u8, 0usize);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Props));
            }
        }
        if context_pending {
            let key = (6u8, 0usize);
            if best.is_none_or(|(k, _)| key < k) {
                best = Some((key, Stage2Task::Context));
            }
        }
        let Some((_, task)) = best else { break };

        match task {
            Stage2Task::Floor(f) => {
                if let Some(pos) = pending_floors.iter().position(|&x| x == f) {
                    pending_floors.swap_remove(pos);
                }
                if !decode_and_upload_floor_3d(gpu, package, gate, priority, tx, f, floors[f].group, &prefix_features[f], &palette, obs_epoch)? {
                    return Ok(());
                }
            }
            Stage2Task::Circulation => {
                circulation_pending = false;
                if let Some(mut decoded) = SceneAssets::decode_circulation_3d(package, &floors, cached_spec.as_ref(), &palette)? {
                    let mut out = None;
                    if !upload_gated(&mut || {
                        out = Some(MeshBatchUpload::from_chunks(gpu, &decoded.chunks));
                    })? {
                        return Ok(());
                    }
                    decoded.release_geometry();
                    if let Some(upload) = out {
                        if tx.send(WorkerMsg::CirculationReady { decoded, upload }).is_err() {
                            return Ok(());
                        }
                    }
                }
            }
            Stage2Task::Props => {
                props_pending = false;
                if let Some(decoded) = SceneAssets::decode_props_3d(package, &floors, &palette)? {
                    let mut out = None;
                    if !upload_gated(&mut || {
                        out = Some(PropsUpload::from_decoded(gpu, &decoded));
                    })? {
                        return Ok(());
                    }
                    if let Some(upload) = out {
                        if tx.send(WorkerMsg::PropsReady { decoded, upload }).is_err() {
                            return Ok(());
                        }
                    }
                }
            }
            Stage2Task::Context => {
                context_pending = false;
                if let Some(mut decoded) = SceneAssets::decode_context_3d(package, &floors, &palette)? {
                    let slices = decoded.chunk_slices();
                    let mut out = None;
                    if !upload_gated(&mut || {
                        out = Some(MeshBatchUpload::from_chunk_slices(gpu, &slices));
                    })? {
                        return Ok(());
                    }
                    decoded.release_geometry();
                    if let Some(upload) = out {
                        if tx.send(WorkerMsg::ContextReady { decoded, upload }).is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    let _ = tx.send(WorkerMsg::Stage2Done);
    Ok(())
}

/// Decodes one Stage-2 floor from `package` (`mmap`) and uploads its GPU mesh
/// batch under `gate`, returning `Ok(false)` if cancelled or channel closed.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn decode_and_upload_floor_3d(
    gpu: &Gpu,
    package: &LoadedPackage,
    gate: &gate::Gate,
    priority: &PriorityState,
    tx: &std::sync::mpsc::Sender<WorkerMsg>,
    floor: usize,
    group: knz_core::package::levels::GroupIdx,
    prefix: &FeatureTable,
    palette: &Palette,
    obs_epoch: u64,
) -> Result<bool, ApiError> {
    if let Some(mut decoded) = SceneAssets::decode_floor_3d(package, floor, group, prefix, palette, true)? {
        if priority.trim_epoch.load(Ordering::Acquire) > obs_epoch && floor != priority.active_floor.load(Ordering::Acquire) {
            return Ok(true);
        }
        let mut out = None;
        let mut val_err: Option<ApiError> = None;
        let ran = gate.submit(&mut || match gpu.validated(|| MeshBatchUpload::from_chunks(gpu, &decoded.chunks)) {
            Ok(batch) => out = Some(batch),
            Err(e) => val_err = Some(e.into()),
        });
        if let Some(err) = val_err {
            return Err(err);
        }
        if !ran {
            return Ok(false);
        }
        decoded.release_geometry();
        if let Some(upload) = out {
            if tx.send(WorkerMsg::Floor3dReady { decoded, upload, trim_epoch: obs_epoch }).is_err() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Native on-demand Stage-2 reload worker for floors previously evicted by `map.trim_memory`.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn run_native_floor_reload_worker(
    gpu: &Gpu,
    package: &LoadedPackage,
    gate: &gate::Gate,
    priority: &PriorityState,
    tx: &std::sync::mpsc::Sender<WorkerMsg>,
    floors: Vec<FloorAsset>,
    palette: Palette,
    mut pending_floors: Vec<usize>,
    mut last_trim_epoch: u64,
) -> Result<(), ApiError> {
    loop {
        let obs_epoch = priority.trim_epoch.load(Ordering::Acquire);
        let active = priority.active_floor.load(Ordering::Acquire);
        if obs_epoch > last_trim_epoch {
            last_trim_epoch = obs_epoch;
            pending_floors.retain(|&f| f == active);
        }
        priority.drain_reload_floors(&mut pending_floors);
        let route_mask = priority.route_floors_mask.load(Ordering::Relaxed);
        let best = pending_floors.iter().enumerate().min_by_key(|(_, &f)| floor_priority(f, active, route_mask)).map(|(i, _)| i);
        let Some(idx) = best else { break };
        let f = pending_floors.swap_remove(idx);
        if f >= floors.len() {
            continue;
        }
        if !decode_and_upload_floor_3d(gpu, package, gate, priority, tx, f, floors[f].group, &floors[f].features, &palette, obs_epoch)? {
            return Ok(());
        }
    }
    let _ = tx.send(WorkerMsg::Stage2Done);
    Ok(())
}
