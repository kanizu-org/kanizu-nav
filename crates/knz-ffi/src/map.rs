//! One map view: a scene and its camera, the surface it is drawn to, and the
//! session it mirrors.
//!
//! A [`Map`] shares its package's decoded [`SceneAssets`] and reads the
//! session through a [`MapBridge`], so creating one costs neither a second
//! decode nor a wait on the session's lock. Everything it reports is in
//! logical points; physical pixels only size the swapchain.
//!
//! The frame loop is [`Map::render_frame`]: it applies what the session
//! published, advances the animations, projects the labels and the
//! traveller's position, draws when a surface is attached, and says how soon
//! the host should ask again. With no surface it does all of that except
//! draw, which is also how it is tested without a GPU.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use knz_core::package::poi::PoiIdx;
use knz_core::routing::{Fence, Route};
use knz_core::search::category::stanavi_icon_of_poi;
use knz_core::LoadedPackage;
use knz_position::Tier;
use knz_render::{FrameStatus, Gpu, GpuOptions, MeshUpload, RenderError, Renderer, RendererOptions, SurfacePresenter};
use knz_scene::camera::Obstacles;
use knz_scene::labels::{result_pin_under, LabelKind, LabelOptions, LabelScratch, Marker, MarkerClass, VisibleLabel, MAX_MARKERS};
use knz_scene::route::RoutePath;
use knz_scene::{ColorScheme, CutawayMode, FrameSnapshot, PickOptions, PositionAnchor, Scene, SceneAssets, Theme, UserPosition, ViewMode, Viewport};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{parse, ApiError, Package};

#[cfg(not(target_arch = "wasm32"))]
mod gate;
pub mod records;
#[cfg(test)]
mod tests;
use crate::bridge::{BridgeEstimate, MapBridge};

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

/// The traveller's position for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramePosition {
    pub anchor: PositionAnchor,
    /// The estimate's sequence number: unchanged means the dot only moved with the camera.
    pub seq: u64,
    pub tier: Tier,
    pub floor_locked: bool,
    /// 1-sigma horizontal uncertainty, metres.
    pub accuracy_m: f32,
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

/// Vulkan or Metal first, GLES for the Android devices without a usable Vulkan driver.
fn backends() -> wgpu::Backends {
    wgpu::Backends::PRIMARY | wgpu::Backends::GL
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PickCall {
    x_pt: f32,
    y_pt: f32,
    /// Highlight what was hit (and clear the highlight on a miss).
    #[serde(default)]
    select: bool,
    hit_radius_pt: Option<f32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FloorCall {
    level_id: Option<String>,
    floor: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeCall {
    mode: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExplodeCall {
    factor: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FocusCall {
    poi_id: String,
    #[serde(default)]
    select: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MotionCall {
    reduced: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeCall {
    scheme: String,
}

/// Any subset of the camera's goal, in station metres and radians.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(default)]
    follow: bool,
}

/// A control floating over the map, in the viewport's points.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RectCall {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Every control floating over the map; replaces the last set.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObstaclesCall {
    rects: Vec<RectCall>,
}

/// One marker of `map.set_markers`, on a storey given by level or index.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkerCall {
    id: u32,
    class: String,
    level_id: Option<String>,
    floor: Option<usize>,
    east_m: f32,
    north_m: f32,
    priority: Option<f32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkersCall {
    markers: Vec<MarkerCall>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultSetCall {
    poi_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteFloorCall {
    leg_index: Option<usize>,
    floor: Option<usize>,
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

/// A mesh build running on a thread of its own: what it ends with, and
/// how the map holds it back. A browser builds on its one thread.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct MeshBuild {
    built: std::sync::mpsc::Receiver<Result<MeshUpload, ApiError>>,
    #[cfg(not(target_arch = "wasm32"))]
    gate: Arc<gate::Gate>,
}

/// A map of one package. See the module documentation.
pub struct Map {
    // Declaration order is drop order: the swapchain goes before the pipelines, the device last.
    presenter: SurfacePresenter,
    renderer: Option<Renderer>,
    gpu: Option<Gpu>,
    scene: Scene,
    assets: Arc<SceneAssets>,
    package: Arc<LoadedPackage>,
    bridge: Option<MapBridge>,
    /// The bridge revision already applied to the scene.
    seen_revision: Option<u64>,
    fence: Fence,
    route: Option<Arc<Route>>,
    estimate: Option<BridgeEstimate>,
    /// The first valid viewport frames the station; later ones leave the view where the traveller put it.
    framed: bool,
    /// What a new size or padding frames again.
    auto_frame: AutoFrame,
    /// No frame was rendered since the map was made: a framing then is snapped to, not eased into.
    unrendered: bool,
    suspended: bool,
    /// Something changed since the last frame that reached the screen.
    dirty: bool,
    selected_poi: Option<PoiIdx>,
    label_options: LabelOptions,
    scratch: LabelScratch,
    visible: Vec<VisibleLabel>,
    /// Reusable frame snapshot buffer so steady-state frames do not allocate.
    frame: FrameSnapshot,
    /// The last frame showed no markers: the station was not drawn yet.
    markers_hidden: bool,
    /// Set by the device's lost callback, which only [`attach_opened`](Self::attach_opened) installs.
    gpu_lost: Arc<AtomicBool>,
    /// The last error the device raised outside an error scope, likewise.
    gpu_error: Arc<Mutex<Option<String>>>,
    /// The meshes of the current renderer while another thread decodes and
    /// uploads them (native only; see [`build_renderer`](Self::build_renderer)).
    meshes: Option<MeshBuild>,
    /// Why the last mesh build failed, until [`take_build_error`](Self::take_build_error) reports it.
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
}

impl Map {
    /// A map of `package`, mirroring the session behind `bridge` when there
    /// is one. Decodes the package's scene unless a map of it was made before.
    pub fn new(package: &Package, bridge: Option<MapBridge>) -> Result<Self, ApiError> {
        let assets = package.scene_assets()?;
        let core = package.core().clone();
        Ok(Self {
            presenter: SurfacePresenter::new(),
            renderer: None,
            gpu: None,
            // A placeholder size: nothing is framed or drawn before `set_viewport`.
            scene: Scene::new(assets.clone(), 390, 844),
            assets,
            fence: Fence { package_generation: core.generation(), overlay_revision: 0 },
            package: core,
            bridge,
            seen_revision: None,
            route: None,
            estimate: None,
            framed: false,
            auto_frame: AutoFrame::Off,
            unrendered: true,
            suspended: false,
            dirty: true,
            selected_poi: None,
            label_options: LabelOptions::default(),
            scratch: LabelScratch::default(),
            visible: Vec::new(),
            frame: FrameSnapshot::default(),
            markers_hidden: false,
            gpu_lost: Arc::default(),
            gpu_error: Arc::default(),
            meshes: None,
            build_error: None,
            #[cfg(test)]
            detach_calls: 0,
            #[cfg(test)]
            resize_calls: 0,
            #[cfg(test)]
            geometry_decodes: 0,
        })
    }

    pub fn package_generation(&self) -> u64 {
        self.package.generation()
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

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
            self.scene.frame_station();
            self.scene.settle();
            self.framed = true;
            self.auto_frame = AutoFrame::Station;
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
            Some(gpu) => Ok(self.presenter.resize(gpu, viewport.width_px, viewport.height_px)?),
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

    fn try_attach(&mut self, viewport: Viewport, create: impl FnOnce(&wgpu::Instance) -> Result<wgpu::Surface<'static>, ApiError>) -> Result<(), ApiError> {
        let surface = create(instance())?;
        if self.gpu.is_none() {
            self.gpu = Some(Gpu::for_surface(instance(), &surface, &GpuOptions { backends: backends(), ..GpuOptions::default() })?);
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
        self.build_renderer(format)
    }

    /// Builds the pipelines for `format` and uploads the meshes, unless the
    /// renderer already has both. The scene keeps no vertices or indices:
    /// every renderer built — the first, one for another format, one on a
    /// new device after a loss — decodes them again from the package and
    /// uploads them a floor at a time.
    ///
    /// Natively the decode and the upload run on a thread of their own, so
    /// an attach on the UI thread costs the pipelines only: until the meshes
    /// are in, frames show the backdrop and no labels, and a failure is
    /// reported once by [`take_build_error`](Self::take_build_error). A
    /// browser has one thread: there the meshes are in when this returns.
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
        let Some(gpu) = &self.gpu else { return Err(ApiError::new("gpu_unavailable", "no device to draw with")) };
        let mut renderer = gpu.validated(|| Renderer::new(gpu, format, RendererOptions::default()))?;
        // Every batch's upload goes through `submit`, which may stop the build.
        let build = |gpu: &Gpu, assets: &SceneAssets, package: &LoadedPackage, submit: &dyn Fn(&mut dyn FnMut()) -> bool| -> Result<MeshUpload, ApiError> {
            gpu.validated(|| {
                MeshUpload::stream(gpu, assets, |sink| {
                    let mut stopped = false;
                    assets.decode_geometry(package, true, |first, chunks| {
                        if submit(&mut || sink(first, &chunks)) {
                            return ControlFlow::Continue(());
                        }
                        stopped = true;
                        ControlFlow::Break(())
                    })?;
                    if stopped {
                        return Err(ApiError::new("cancelled", "the mesh build was stopped"));
                    }
                    Ok(())
                })
            })?
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (done, built) = std::sync::mpsc::channel();
            // Attached in the background: the worker submits nothing until the app is active again.
            let gate = Arc::new(gate::Gate::new(self.suspended));
            let (worker, assets, package, held) = (gpu.clone(), self.assets.clone(), self.package.clone(), gate.clone());
            let spawned = std::thread::Builder::new().name("knz-meshes".to_owned()).spawn(move || {
                let _done = held.finish_on_drop();
                let submit = |upload: &mut dyn FnMut()| held.submit(upload);
                let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(&worker, &assets, &package, &submit)))
                    .unwrap_or_else(|_| Err(ApiError::new("internal_panic", "the mesh build panicked")));
                // Nobody waits any more when the build was cancelled.
                let _ = done.send(built);
            });
            if spawned.is_ok() {
                self.meshes = Some(MeshBuild { built, gate });
                self.renderer = Some(renderer);
                return Ok(());
            }
            // No thread to be had: build here instead.
        }
        renderer.install(build(gpu, &self.assets, &self.package, &|upload| {
            upload();
            true
        })?);
        self.renderer = Some(renderer);
        Ok(())
    }

    /// Takes in the meshes a thread finished building, if it has; `true`
    /// while it has not.
    fn meshes_pending(&mut self) -> bool {
        let Some(build) = &self.meshes else { return false };
        match build.built.try_recv() {
            Ok(built) => self.take_meshes(built),
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.take_meshes(Err(ApiError::new("internal_panic", "the mesh build stopped"))),
        }
        false
    }

    fn take_meshes(&mut self, built: Result<MeshUpload, ApiError>) {
        self.meshes = None;
        self.dirty = true;
        match (built, &mut self.renderer) {
            (Ok(meshes), Some(renderer)) => {
                renderer.install(meshes);
            }
            (Ok(_), None) => {}
            (Err(error), _) => {
                // Nothing to draw with: the next attach builds again.
                self.renderer = None;
                self.build_error = Some(ApiError::new("map_build_failed", format!("{}: {}", error.code, error.message)));
            }
        }
    }

    /// Stops a mesh build still running, returning once its thread submits
    /// nothing more and the GPU has finished what it did: the renderer it
    /// was for goes with it, and the next attach builds again. A build that
    /// is done is taken in instead.
    fn cancel_build(&mut self) {
        if !self.meshes_pending() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(build) = &self.meshes {
            build.gate.cancel();
            if let Some(gpu) = &self.gpu {
                gpu.wait_idle();
            }
        }
        self.meshes = None;
        self.renderer = None;
    }

    /// Blocks until a mesh build running on another thread is done, and
    /// says how it ended.
    #[cfg(test)]
    pub(crate) fn finish_build(&mut self) -> Result<(), ApiError> {
        if let Some(build) = &self.meshes {
            let built = build.built.recv().unwrap_or_else(|_| Err(ApiError::new("internal_panic", "the mesh build stopped")));
            self.take_meshes(built);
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
        self.detach_surface();
        Self::check_viewport(&viewport)?;
        if let Some(gpu) = gpu {
            self.drop_gpu();
            // Each device reports to its own flag and error sink: one dropped on purpose
            // must neither report its successor lost nor show its late errors under it.
            let (lost, error) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
            let sink = error.clone();
            let report = move |message: String| *sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
            let (flag, on_lost) = (lost.clone(), report.clone());
            gpu.device.set_device_lost_callback(move |reason, message| {
                flag.store(true, Ordering::Relaxed);
                on_lost(format!("device lost ({reason:?}): {message}"));
            });
            gpu.device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| report(e.to_string())));
            (self.gpu_lost, self.gpu_error) = (lost, error);
            self.gpu = Some(gpu);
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
        self.meshes = None;
        // wgpu's web device does nothing when dropped: the browser keeps it until told otherwise.
        #[cfg(target_arch = "wasm32")]
        if let Some(gpu) = self.gpu.as_ref().filter(|gpu| gpu.info.backend == wgpu::Backend::BrowserWebGpu) {
            gpu.device.destroy();
        }
        self.gpu = None;
        // Whatever the old device still reports goes to sinks nobody reads.
        (self.gpu_lost, self.gpu_error) = (Arc::default(), Arc::default());
        self.dirty = true;
    }

    /// True once after the device opened by [`attach_opened`](Self::attach_opened) was lost.
    pub fn take_gpu_lost(&self) -> bool {
        self.gpu_lost.swap(false, Ordering::Relaxed)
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
        // The mesh worker first: once it is parked, the wait below covers everything it submitted.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(build) = &self.meshes {
            build.gate.set_suspended(suspended);
        }
        if let Some(gpu) = &self.gpu {
            self.presenter.set_suspended(gpu, suspended);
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
        if let Some(gpu) = &self.gpu {
            self.presenter.detach_surface(gpu);
        }
    }

    /// One step of a touch gesture, in logical points and radians; see
    /// [`Camera::gesture`](knz_scene::camera::Camera::gesture). A step with
    /// any non-finite value, or a zoom factor that is not positive, is ignored.
    #[allow(clippy::too_many_arguments)]
    pub fn gesture(&mut self, cx_pt: f32, cy_pt: f32, pan_dx_pt: f32, pan_dy_pt: f32, zoom_factor: f32, d_azimuth_rad: f32, d_tilt_rad: f32) {
        self.scene.camera_mut().gesture(cx_pt, cy_pt, pan_dx_pt, pan_dy_pt, zoom_factor, d_azimuth_rad, d_tilt_rad);
        self.auto_frame = AutoFrame::Off;
        self.dirty = true;
    }

    /// Applies what the session published since the last frame.
    fn sync_bridge(&mut self) {
        let Some(bridge) = &self.bridge else { return };
        // Copied out under the read lock; the route conversion below runs after it is released.
        let (fence, route, progress_m, estimate) = {
            let state = bridge.read();
            if self.seen_revision == Some(state.revision) {
                return;
            }
            self.seen_revision = Some(state.revision);
            (state.fence, state.route.clone(), state.route_progress_m, state.estimate)
        };
        self.fence = fence;
        // Node indices and coordinates of another package generation mean nothing in this one.
        let ours = fence.package_generation == self.package.generation();
        let (route, estimate) = if ours { (route, estimate) } else { (None, None) };
        let same_route = match (&self.route, &route) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same_route {
            self.scene.set_route(route.as_deref().map(|route| RoutePath::from_route(route, &self.package)));
            self.route = route;
        }
        if self.route.is_some() {
            self.scene.set_route_progress(progress_m);
        }
        self.estimate = estimate;
        self.dirty = true;
    }

    fn position(&self) -> Option<FramePosition> {
        let e = self.estimate?;
        let anchor = self.scene.project_position(&UserPosition { enu: e.xyz, level: e.level, accuracy_m: e.accuracy_m, heading_deg: e.heading_deg })?;
        Some(FramePosition {
            anchor,
            seq: e.seq,
            tier: e.tier,
            floor_locked: e.floor_locked,
            accuracy_m: if e.accuracy_m.is_finite() { e.accuracy_m } else { 0.0 },
        })
    }

    /// Advances the map by `dt_s` seconds and draws it. See the module
    /// documentation; the labels of the frame are in
    /// [`frame_labels`](Self::frame_labels) until the next call.
    pub fn render_frame(&mut self, dt_s: f32) -> Frame {
        self.sync_bridge();
        self.unrendered = false;
        let animating = self.scene.tick(dt_s);
        self.scene.visible_labels(&self.label_options, &mut self.scratch, &mut self.visible);
        let position = self.position();

        let mut status = FrameStatus::Skipped;
        if self.take_gpu_lost() {
            // Nothing of the old device can be used again: attach a surface to open a new one.
            self.drop_gpu();
            status = FrameStatus::SurfaceLost;
        }
        let pending = self.meshes_pending();
        if pending {
            // Labels over a station not drawn yet would float over nothing.
            self.visible.clear();
        }
        self.markers_hidden = pending;
        if let (Some(gpu), Some(renderer), true) = (&self.gpu, &mut self.renderer, self.presenter.is_attached() && !self.suspended) {
            self.scene.snapshot_into(&mut self.frame);
            if pending {
                // The backdrop only: the renderer has no meshes yet.
                self.frame.opaque.clear();
                self.frame.ghost.clear();
                self.frame.glass.clear();
                self.frame.props.clear();
                self.frame.route = None;
                self.frame.plan = None;
            }
            status = self.presenter.render_to_surface(gpu, renderer, &self.frame).0;
        }
        if status == FrameStatus::Presented && !pending {
            self.dirty = false;
        }
        let viewport = self.scene.viewport();
        let can_draw = self.renderer.is_some() && self.presenter.is_attached() && !self.suspended && viewport.width_px > 0 && viewport.height_px > 0;
        let pacing = if self.suspended {
            Pacing::Idle
        } else if animating {
            Pacing::Full
        } else if self.scene.route_flows() || (self.dirty && can_draw && status != FrameStatus::SurfaceLost) {
            Pacing::Slow
        } else {
            Pacing::Idle
        };
        Frame { status, pacing, active_floor: self.scene.active_floor(), view_mode: self.scene.mode(), fence: self.fence, position }
    }

    /// The markers and labels on show in the last frame, most important
    /// first: the markers lead, highest priority first, then the labels. A
    /// caller with room for only some of them keeps the head of the list.
    pub fn frame_labels(&self) -> impl ExactSizeIterator<Item = FrameLabel> + '_ {
        let markers = self.visible_markers();
        let result_pins_start = self.scratch.result_pins_start();
        let result_set = self.scene.result_set();
        (0..markers.len() + self.visible.len()).map(move |i| match markers.get(i) {
            Some(m) => {
                let selected = i >= result_pins_start
                    && m.class == MarkerClass::ResultPin
                    && result_set.contains_label(m.id)
                    && self.assets.labels.get(m.id as usize).is_some_and(|s| matches!(s.kind, LabelKind::Poi(poi) if Some(poi) == self.selected_poi));
                FrameLabel { label_id: m.id, x_pt: m.x, y_pt: m.y, depth: m.depth, tier: m.class as u8, selected, floor_tag: false, marker: true }
            }
            None => {
                let label = &self.visible[i - markers.len()];
                let kind = self.assets.labels[label.source as usize].kind;
                FrameLabel {
                    label_id: label.source,
                    x_pt: label.x,
                    y_pt: label.y,
                    depth: label.depth,
                    tier: label.tier,
                    selected: matches!(kind, LabelKind::Poi(poi) if Some(poi) == self.selected_poi),
                    floor_tag: matches!(kind, LabelKind::Floor(_)),
                    marker: false,
                }
            }
        })
    }

    /// The markers on show in the last frame; none while the station is not drawn yet.
    fn visible_markers(&self) -> &[knz_scene::labels::VisibleMarker] {
        if self.markers_hidden {
            return &[];
        }
        self.scratch.visible_markers()
    }

    /// Only the result-set pins on show in the last frame; excludes host-set markers.
    fn visible_result_pins(&self) -> &[knz_scene::labels::VisibleMarker] {
        if self.markers_hidden {
            return &[];
        }
        self.scratch.visible_result_pins()
    }

    /// The storey index of a level id, for a call that names one.
    fn floor_of_level_id(&self, id: &str) -> Result<usize, ApiError> {
        let level = self.package.levels().index_of(id).ok_or_else(|| ApiError::new("unknown_level", format!("level {id:?} is not in this package")))?;
        self.assets.floor_of_level(level).ok_or_else(|| ApiError::new("unknown_level", format!("level {id:?} has no floor mesh")))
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

    fn set_result_set(&mut self, call: &ResultSetCall) -> Value {
        let pois = self.package.pois();
        let resolved: Vec<PoiIdx> = call.poi_ids.iter().filter_map(|id| pois.index_of(id)).collect();
        let count = self.scene.set_result_set(&resolved);
        json!({ "count": count, "active": count > 0 })
    }

    /// The legs of the active route, as `map.route_floors` reports them.
    fn route_floors(&self) -> Value {
        let Some(route) = self.scene.route() else { return json!({ "floors": [] }) };
        let levels = self.package.levels();
        let anchor = |t: &knz_scene::route::LegTransition| {
            json!({
                "east_m": t.enu[0],
                "north_m": t.enu[1],
                "to_level_id": levels.get(t.other_level).level_id,
                "to_floor_index": self.assets.floor_of_level(t.other_level),
                "connector": t.connector,
            })
        };
        let floors: Vec<Value> = route
            .legs
            .iter()
            .enumerate()
            .map(|(leg_index, leg)| {
                let floor = self.assets.floor_of_level(leg.level);
                json!({
                    "leg_index": leg_index,
                    "level_id": levels.get(leg.level).level_id,
                    "floor_index": floor,
                    "short_name": floor.map(|f| self.assets.floors[f].short_name.as_str()),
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
            (None, Some(floor)) => legs.iter().position(|l| self.assets.floor_of_level(l.level) == Some(floor)).unwrap_or(usize::MAX),
            _ => return Err(invalid("give exactly one of leg_index and floor")),
        };
        let shown = self.scene.show_route_leg(leg);
        if shown {
            // As for a framed route: the host frames it again itself.
            self.auto_frame = AutoFrame::Off;
            self.scene.camera_mut().release_centre();
        }
        Ok(json!({ "shown": shown, "leg_index": shown.then_some(leg), "view": self.view_json() }))
    }

    fn level_id(&self, floor: usize) -> Option<&str> {
        self.assets.floors.get(floor).map(|f| self.package.levels().get(f.level).level_id.as_str())
    }

    /// `{package_generation, label_count, view}`: what a host needs to set up its overlay.
    pub fn describe(&self) -> Value {
        json!({ "package_generation": self.package.generation(), "label_count": self.assets.labels.len(), "view": self.view_json() })
    }

    fn view_json(&self) -> Value {
        let floor = self.scene.active_floor();
        // Where the camera is headed, in `map.fly_to`'s units: what it shows once the animation settles.
        let rig = self.scene.camera().goal();
        json!({
            "active_floor": floor,
            "level_id": self.level_id(floor),
            "mode": match self.scene.mode() { ViewMode::Plan2d => "plan_2d", ViewMode::Oblique3d => "oblique_3d" },
            "cutaway": match self.scene.cutaway_mode() { CutawayMode::Cutaway => "cutaway", CutawayMode::Ghost => "ghost" },
            "explode": self.scene.explode(),
            "reduced_motion": self.scene.reduced_motion(),
            "theme": self.scene.theme().scheme().as_str(),
            "azimuth_rad": rig.azimuth,
            "tilt_rad": rig.tilt,
            "span_m": rig.span,
        })
    }

    fn pick(&mut self, call: &PickCall) -> Value {
        let mut options = PickOptions { labels: self.label_options, ..PickOptions::default() };
        if let Some(radius) = call.hit_radius_pt.filter(|r| r.is_finite() && *r >= 0.0) {
            options.hit_radius_pt = radius;
        }
        // Against the visible result pins and labels the last frame drew: what the host shows is what a tap reaches.
        let hit = if call.x_pt.is_finite() && call.y_pt.is_finite() {
            if let Some((source, poi)) =
                result_pin_under(call.x_pt, call.y_pt, options.hit_radius_pt, self.visible_result_pins(), self.scene.result_set(), &self.assets.labels)
            {
                let floor = &self.assets.floors[source.floor];
                let own = self.assets.poi_units.get(poi as usize).copied().flatten();
                let (feature, unit_id) = match own {
                    Some((f, feat)) => (Some(feat), self.assets.floors[f].features.id(feat).map(str::to_owned)),
                    None => (None, None),
                };
                let p = source.position;
                Some(knz_scene::PickResult {
                    floor: source.floor,
                    level: floor.level,
                    feature,
                    unit_id,
                    poi_id: self.assets.poi_ids.get(poi as usize).cloned(),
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
            self.selected_poi = hit.as_ref().and_then(|h| h.poi_id.as_deref()).and_then(|id| self.package.pois().index_of(id));
            // The highlighted polygon is the selected POI's own, and none for a point POI: the
            // concourse under a gate's label was not what was tapped. Without a POI, the one under the tap.
            let unit = match self.selected_poi {
                Some(poi) => self.package.pois().get(poi).unit_id.as_deref(),
                None => hit.as_ref().and_then(|h| h.unit_id.as_deref()),
            };
            self.scene.select_unit(unit);
        }
        json!({ "hit": hit.map(|h| json!({
            "floor": h.floor,
            "level_id": self.package.levels().get(h.level).level_id,
            "unit_id": h.unit_id,
            "poi_id": h.poi_id,
            "enu": h.enu,
        })) })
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
        Ok(())
    }

    fn labels_catalog(&self) -> Value {
        let (levels, pois) = (self.package.levels(), self.package.pois());
        let labels: Vec<Value> = self
            .assets
            .labels
            .iter()
            .enumerate()
            .map(|(label_id, source)| {
                let floor = self.assets.floors.get(source.floor);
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
                }
                out
            })
            .collect();
        json!({ "package_generation": self.package.generation(), "labels": labels })
    }

    /// Dispatches one low-frequency call. `payload` is the method's JSON request.
    ///
    /// | Method | Payload | Result |
    /// |---|---|---|
    /// | `map.pick` | `{x_pt, y_pt, select?, hit_radius_pt?}` | `{hit: null \| {floor, level_id, unit_id, poi_id, enu}}`; a hit on a POI's label carries that POI's own `unit_id`, null for a point POI; a tap on a drawn floor tag is a miss |
    /// | `map.set_floor` | `{level_id \| floor}` | view state |
    /// | `map.set_mode` | `{mode: "plan_2d" \| "oblique_3d"}` | view state |
    /// | `map.set_cutaway` | `{mode: "cutaway" \| "ghost"}` | view state |
    /// | `map.set_explode` | `{factor}` (clamped to 1–4) | view state |
    /// | `map.set_reduced_motion` | `{reduced}` | view state |
    /// | `map.set_theme` | `{scheme: "light" \| "dark"}` | view state |
    /// | `map.frame_station` | — | view state; until a gesture or another camera command moves the view, a new padding frames the station again |
    /// | `map.focus_poi` | `{poi_id, select?}` | `{focused}`: false for a POI with no label; until a gesture, the floor rail or another camera command moves the view, a new padding centres the POI again |
    /// | `map.frame_route` | — | `{framed}`: false without an active route |
    /// | `map.clear_selection` | — | view state; no unit highlighted, no label flagged selected |
    /// | `map.fly_to` | `{east?, north?, span_m?, azimuth_rad?, tilt_rad?, follow?}` | view state; eases the camera there (snaps with reduced motion); with `follow: true` the point and bearing glide after a moving subject instead, shown at the centre of the free area as the padding changes |
    /// | `map.set_obstacles` | `{rects: [{x, y, w, h}]}` (viewport points, at most 8; `[]` clears) | view state; the controls floating over the map replace the last set: no label is drawn under one (the selected one is), and framing keeps clear of those at an edge of the free area, framing the station or a focused place again |
    /// | `map.labels_catalog` | — | `{package_generation, labels: [{label_id, kind, floor, level_id, name, tier, …}]}` |
    /// | `map.set_markers` | `{markers: [{id, class, level_id \| floor, east_m, north_m, priority?}]}` (at most 64, unique ids; `[]` clears) | `{markers}`: how many are set; more than 64 is refused, changing nothing |
    /// | `map.set_result_set` | `{poi_ids: [...]}` (`[]` clears) | `{count, active}`: matching POIs project as `KNZ_MARKER_RESULT_PIN` (with catalog `label_id`) while non-matching regular labels go quiet |
    /// | `map.route_floors` | — | `{floors: [{leg_index, level_id, floor_index, short_name, next_anchor?, prev_anchor?}]}`; each anchor `{east_m, north_m, to_level_id, to_floor_index, connector}`; `[]` without a route |
    /// | `map.show_route_floor` | `{leg_index \| floor}` | `{shown, leg_index, view}`: the leg's storey becomes the active one; in plan its leg is framed, in 3D the whole route |
    ///
    /// View state is `{active_floor, level_id, mode, cutaway, explode, reduced_motion, azimuth_rad, tilt_rad, span_m}`;
    /// the last three are where the camera is headed: what it shows once the current animation settles.
    pub fn call(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        let out = match method {
            "map.pick" => {
                let call: PickCall = parse(payload)?;
                self.pick(&call)
            }
            "map.set_floor" => {
                self.set_floor(&parse(payload)?)?;
                // Framing the focused place again would take the map back to its storey.
                if matches!(self.auto_frame, AutoFrame::Poi(_)) {
                    self.auto_frame = AutoFrame::Off;
                    self.scene.camera_mut().release_centre();
                }
                self.view_json()
            }
            "map.set_mode" => {
                let call: ModeCall = parse(payload)?;
                self.scene.set_mode(match call.mode.as_str() {
                    "plan_2d" => ViewMode::Plan2d,
                    "oblique_3d" => ViewMode::Oblique3d,
                    other => return Err(invalid(format!("unknown view mode {other:?}"))),
                });
                self.view_json()
            }
            "map.set_cutaway" => {
                let call: ModeCall = parse(payload)?;
                self.scene.set_cutaway_mode(match call.mode.as_str() {
                    "cutaway" => CutawayMode::Cutaway,
                    "ghost" => CutawayMode::Ghost,
                    other => return Err(invalid(format!("unknown cutaway mode {other:?}"))),
                });
                self.view_json()
            }
            "map.set_explode" => {
                let call: ExplodeCall = parse(payload)?;
                if !call.factor.is_finite() {
                    return Err(invalid("factor must be finite"));
                }
                self.scene.set_explode(call.factor);
                self.view_json()
            }
            "map.set_reduced_motion" => {
                let call: MotionCall = parse(payload)?;
                self.scene.set_reduced_motion(call.reduced);
                self.view_json()
            }
            "map.set_theme" => {
                let call: ThemeCall = parse(payload)?;
                let scheme = ColorScheme::from_name(&call.scheme).ok_or_else(|| invalid(format!("unknown theme scheme {:?}", call.scheme)))?;
                self.scene.set_theme(Theme::for_scheme(scheme));
                self.view_json()
            }
            "map.frame_station" => {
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
                let call: FocusCall = parse(payload)?;
                let pois = self.package.pois();
                let poi = pois.index_of(&call.poi_id).ok_or_else(|| ApiError::new("unknown_poi", format!("POI {:?} is not in this package", call.poi_id)))?;
                let focused = self.scene.focus_poi(poi);
                if focused {
                    self.auto_frame = AutoFrame::Poi(poi);
                }
                if call.select {
                    self.selected_poi = Some(poi);
                    self.scene.select_unit(pois.get(poi).unit_id.as_deref());
                }
                json!({ "focused": focused })
            }
            "map.fly_to" => {
                let call: FlyToCall = parse(payload)?;
                let values = [call.east, call.north, call.span_m, call.azimuth_rad, call.tilt_rad];
                if values.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(invalid("every value given must be finite"));
                }
                self.auto_frame = AutoFrame::Off;
                let camera = self.scene.camera_mut();
                if call.follow {
                    camera.follow(call.east, call.north, call.azimuth_rad);
                    camera.fly_to(None, None, None, call.span_m, None, call.tilt_rad);
                } else {
                    camera.fly_to(call.east, call.north, None, call.span_m, call.azimuth_rad, call.tilt_rad);
                    camera.release_centre();
                }
                // Huge finite coordinates would otherwise poison the camera. A bearing-only
                // call keeps a framing that deliberately aims past the margin.
                if call.east.is_some() || call.north.is_some() {
                    camera.clamp_target();
                }
                self.view_json()
            }
            "map.set_obstacles" => {
                let call: ObstaclesCall = parse(payload)?;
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
            "map.labels_catalog" => self.labels_catalog(),
            "map.set_markers" => {
                self.set_markers(parse(payload)?)?;
                json!({ "markers": self.scene.markers().len() })
            }
            "map.set_result_set" => self.set_result_set(&parse(payload)?),
            "map.route_floors" => {
                // A route planned since the last frame has its legs too.
                self.sync_bridge();
                self.route_floors()
            }
            "map.show_route_floor" => {
                self.sync_bridge();
                self.show_route_floor(&parse(payload)?)?
            }
            other => return Err(ApiError::new("unknown_method", format!("unknown method {other:?}"))),
        };
        // The selected POI's label stays on show under the chrome.
        self.label_options.pinned = self.selected_poi.map(LabelKind::Poi);
        self.dirty = true;
        Ok(out.to_string())
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // The swapchain must not outlive work still queued against it.
        self.detach_surface();
    }
}
