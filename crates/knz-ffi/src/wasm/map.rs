//! The map on the web (feature `wasm-map`): `KnzMap` draws a package to a
//! canvas with WebGPU (feature `web-gpu`) or WebGL2 (`web-gl`), one backend
//! per module, and `KnzPackageBuilder` takes a large archive in chunks into
//! one JavaScript array, outside the wasm memory. `web/knz-web.js` picks the
//! module and falls back from one to the other.
//!
//! ```js
//! import init, { KnzPackageBuilder, KnzMap, knzMemory } from "./pkg-webgpu/knz_ffi.js";
//! await init();
//!
//! const builder = new KnzPackageBuilder(file.size);
//! for await (const chunk of file.stream()) builder.append(chunk);
//! const pkg = builder.finish("full");
//!
//! const map = new KnzMap(pkg);
//! map.setViewport(canvas.width, canvas.height, devicePixelRatio, 0, 0, 0, 0);
//! await map.attach(canvas, "webgpu"); // "webgl2" with the `web-gl` module, on a canvas that has no WebGPU context
//!
//! // Each frame: the records are in wasm memory, in their C layout.
//! const shown = map.renderFrame(dtSeconds);
//! const memory = knzMemory();
//! const frame = new DataView(memory.buffer, map.framePtr(), 96);
//! const labels = new DataView(memory.buffer, map.labelsPtr(), shown * 20);
//! // Re-create both views whenever `memory.buffer` is a new object: memory grew.
//! // Both are invalid after `map.free()`: the memory behind them is reused.
//! ```
//!
//! The frame loop and the JSON calls are those of the C ABI: `renderFrame`
//! writes a `KnzFrameOut` (96 bytes) and up to `labelCapacity()`
//! `KnzLabelAnchor` records (20 bytes each, most important first), and
//! `call` takes the `map.*` methods of [`Map::call`].
//!
//! `attach` resolves only once the device has accepted everything it made:
//! on WebGPU a validation error rejects it, so the page can fall back to
//! WebGL2. An attach superseded while it waited for its device resolves to
//! `{"cancelled":true}` and leaves the map alone.
//!
//! A browser cannot block, so the parts of the native lifecycle that wait
//! for the GPU are not here: `setSuspended(true)` and `detach` return at
//! once, and the browser orders the work against the canvas itself. A lost
//! device (WebGPU) calls the `onGpuLost` listener and shows as
//! `surface_status` 2 on the next frame; a lost WebGL context is the page's
//! `webglcontextlost` event, answered with `resetGpu()`. Either way, attach a
//! fresh canvas: the device is opened again and the station uploaded again.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;
use wasm_bindgen_futures::js_sys::{Date, Function, Promise};

use knz_core::world::WorldIndex;
use knz_render::{Gpu, GpuOptions, RenderError};
use knz_scene::Viewport;

use super::{checked_len, js_error, open_js, JsBytes, KnzPackage, KnzSession, MAX_PACKAGE_BYTES};
use crate::api::ApiError;
use crate::map::records::{KnzFrameOut, KnzLabelAnchor};
use crate::map::Map;

/// Label records a map has room for unless its constructor says otherwise.
const DEFAULT_LABEL_CAPACITY: usize = 256;
/// The most a label buffer may hold: as in the C ABI, 1 MiB of records.
const MAX_LABEL_CAPACITY: usize = (1 << 20) / std::mem::size_of::<KnzLabelAnchor>();
/// The `WebAssembly.Memory` the frame records live in, on every wasm-bindgen
/// target (the Node.js glue does not export it otherwise).
#[wasm_bindgen(js_name = knzMemory)]
pub fn knz_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// A `.knznav` archive arriving in chunks, written straight into the
/// JavaScript `Uint8Array` the package will read from: `finish` hands the
/// array over, and the archive never sits in wasm memory whole.
#[wasm_bindgen]
pub struct KnzPackageBuilder {
    /// `None` once `finish` has handed the array to a package.
    bytes: Option<JsBytes>,
    len: usize,
    filled: usize,
}

#[wasm_bindgen]
impl KnzPackageBuilder {
    /// Reserves `len` bytes. `len` is a JavaScript number: anything but a
    /// whole number from 0 to 512 MiB fails with `invalid_argument` (a
    /// conversion to an integer would wrap `2 ** 32 + 10` to 10 and turn
    /// `NaN` into 0). Fails with `out_of_memory` when the JavaScript engine
    /// cannot allocate the array.
    #[wasm_bindgen(constructor)]
    pub fn new(len: f64) -> Result<KnzPackageBuilder, JsError> {
        if !(len.is_finite() && len >= 0.0 && len.fract() == 0.0 && len <= MAX_PACKAGE_BYTES as f64) {
            return Err(js_error(ApiError::new("invalid_argument", format!("len is {len}; it must be a whole number of bytes from 0 to {MAX_PACKAGE_BYTES}"))));
        }
        // Exact: a whole number no larger than 2^29.
        let len = len as usize;
        let bytes =
            JsBytes::zeroed(len as u32).map_err(|_| js_error(ApiError::new("out_of_memory", format!("cannot allocate {len} bytes for the package"))))?;
        Ok(Self { bytes: Some(bytes), len, filled: 0 })
    }

    fn buffer(&self) -> Result<&JsBytes, JsError> {
        self.bytes.as_ref().ok_or_else(|| js_error(ApiError::new("invalid_argument", "the builder was finished: its bytes belong to the package")))
    }

    /// Copies `chunk` in after what came before.
    pub fn append(&mut self, chunk: &JsBytes) -> Result<(), JsError> {
        let bytes = self.buffer()?;
        let (len, filled, reserved) = (checked_len(chunk, "the chunk", MAX_PACKAGE_BYTES).map_err(js_error)?, self.filled, self.len);
        let end = filled
            .checked_add(len)
            .filter(|end| *end <= reserved)
            .ok_or_else(|| js_error(ApiError::new("invalid_argument", format!("{} bytes more than the {reserved} reserved", filled + len - reserved))))?;
        // `end` is at most 512 MiB.
        bytes.set(chunk, filled as u32);
        self.filled = end;
        Ok(())
    }

    /// Bytes appended so far.
    pub fn filled(&self) -> usize {
        self.filled
    }

    /// Opens the package from the array, which it takes over. The builder
    /// is empty afterwards. `verify` as for `new KnzPackage`.
    pub fn finish(&mut self, verify: &str) -> Result<KnzPackage, JsError> {
        let (filled, reserved) = (self.filled, self.len);
        self.buffer()?;
        if filled != reserved {
            return Err(js_error(ApiError::new("invalid_argument", format!("{filled} of {reserved} bytes appended"))));
        }
        match self.bytes.take() {
            Some(bytes) => open_js(bytes, verify),
            None => Err(js_error(ApiError::new("invalid_argument", "the builder was finished"))),
        }
    }
}

/// One map view on a canvas. See the module documentation.
#[wasm_bindgen]
pub struct KnzMap {
    /// Shared with an `attach` still waiting for its device.
    map: Rc<RefCell<Map>>,
    /// Bumped by every `attach`, `detach`, `resetGpu` and `free`: an attach
    /// that finds it moved on after an `await` was superseded.
    attaches: Rc<Cell<u64>>,
    frame: Box<KnzFrameOut>,
    labels: Box<[KnzLabelAnchor]>,
}

/// What a superseded `attach` resolves to, in place of `describe()`.
const CANCELLED: &str = r#"{"cancelled":true}"#;

/// A map's `onGpuLost` listener, and the map it listens to.
type GpuLostListener = (std::rc::Weak<RefCell<Map>>, Function);

thread_local! {
    /// Each map's `onGpuLost` listener, by the address of its `Map`. A
    /// device-lost callback must be `Send` and a JS function is not, so the
    /// callback carries the key and finds the listener here.
    static GPU_LOST_LISTENERS: RefCell<HashMap<usize, GpuLostListener>> = RefCell::default();
}

fn listener_key(map: &Rc<RefCell<Map>>) -> usize {
    Rc::as_ptr(map) as usize
}

/// Calls the listener of the map under `key` if `device` is the one it draws
/// with: a device the map already let go of is nobody's concern.
fn notify_gpu_lost(key: usize, device: &wgpu::Device) {
    let Some((map, listener)) = GPU_LOST_LISTENERS.with_borrow(|listeners| listeners.get(&key).cloned()) else { return };
    let current = map.upgrade().is_some_and(|map| map.try_borrow().is_ok_and(|map| map.gpu().is_some_and(|gpu| gpu.device == *device)));
    if current {
        // Called with no borrow held: the listener may call back into the map.
        let _ = listener.call0(&JsValue::NULL);
    }
}

impl KnzMap {
    /// Cancels any attach still waiting; returns the ticket of a new one.
    fn supersede(&self) -> u64 {
        let ticket = self.attaches.get().wrapping_add(1);
        self.attaches.set(ticket);
        ticket
    }
}

impl Drop for KnzMap {
    fn drop(&mut self) {
        self.supersede();
        GPU_LOST_LISTENERS.with_borrow_mut(|listeners| listeners.remove(&listener_key(&self.map)));
        // `free()` lets go of the GPU at once rather than when the garbage collector runs.
        if let Ok(mut map) = self.map.try_borrow_mut() {
            map.drop_gpu();
        }
    }
}

/// Whether `gpu` can show a WebGPU canvas drawn the way the renderer draws
/// it: multisampled, resolved into an sRGB view of the canvas's format. The
/// spec says it can, and on a hardware adapter it does; on a fallback adapter
/// (SwiftShader) the resolve stores the linear values unencoded. So this
/// clears to 0.5 the same way on a 1 × 1 canvas and reads that canvas back
/// the way the page will see it, through a 2D canvas: 188 when the view is
/// honoured, 128 when it is not. Synchronous: a WebGPU canvas can be read
/// in the task that drew it. Only a value near 188 counts as honoured;
/// anything else, or a probe that cannot run (no `document`, as in a
/// worker), means the shaders encode. Run it inside an error scope of its
/// own: a browser that rejects the canvas's `viewFormats` raises a
/// validation error here, which must not fail the attach.
#[cfg(feature = "web-gpu")]
fn canvas_srgb_views(gpu: &Gpu) -> bool {
    let probe = || -> Option<bool> {
        let document = web_sys::window()?.document()?;
        let canvas = |side: u32| -> Option<web_sys::HtmlCanvasElement> {
            let canvas: web_sys::HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
            canvas.set_width(side);
            canvas.set_height(side);
            Some(canvas)
        };
        let drawn = canvas(1)?;
        let surface = gpu.instance.create_surface(wgpu::SurfaceTarget::Canvas(drawn.clone())).ok()?;
        let capabilities = surface.get_capabilities(&gpu.adapter);
        // The format the presenter will pick, so the probe tests the view the map will draw through.
        let format = knz_render::canvas_format(&capabilities.formats)?;
        let view_format = format.add_srgb_suffix();
        surface.configure(
            &gpu.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: 1,
                height: 1,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: capabilities.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
                view_formats: vec![view_format],
            },
        );
        let (wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame)) = surface.get_current_texture() else { return None };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(view_format), ..Default::default() });
        let sample_count = knz_render::RendererOptions::for_gpu(gpu).sample_count;
        let samples = (sample_count > 1).then(|| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("knz srgb probe"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format: view_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        });
        let samples_view = samples.as_ref().map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default()));
        let (target, resolve_target, store) = match &samples_view {
            Some(samples) => (samples, Some(&view), wgpu::StoreOp::Discard),
            None => (&view, None, wgpu::StoreOp::Store),
        };
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("knz srgb probe") });
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("knz srgb probe"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }), store },
            })],
            ..Default::default()
        });
        gpu.queue.submit([encoder.finish()]);
        frame.present();
        // Dropping a WebGPU texture frees nothing until the garbage collector runs.
        if let Some(samples) = samples {
            samples.destroy();
        }
        let read = canvas(1)?;
        let context: web_sys::CanvasRenderingContext2d = read.get_context("2d").ok()??.dyn_into().ok()?;
        context.draw_image_with_html_canvas_element(&drawn, 0.0, 0.0).ok()?;
        let pixel = context.get_image_data(0.0, 0.0, 1.0, 1.0).ok()?.data();
        Some((180..=196).contains(&pixel[0]))
    };
    probe().unwrap_or(false)
}

/// Lets go of a device opened for an attach that will not use it.
fn discard(gpu: Option<Gpu>) {
    if let Some(gpu) = gpu.filter(|gpu| gpu.info.backend == wgpu::Backend::BrowserWebGpu) {
        gpu.device.destroy();
    }
}

fn backends(backend: &str) -> Result<wgpu::Backends, ApiError> {
    match backend {
        #[cfg(feature = "web-gpu")]
        "webgpu" => Ok(wgpu::Backends::BROWSER_WEBGPU),
        #[cfg(feature = "web-gl")]
        "webgl2" => Ok(wgpu::Backends::GL),
        other => Err(ApiError::new("unsupported_platform", format!("backend {other:?} is not in this build ({})", compiled_backends().join(", ")))),
    }
}

fn compiled_backends() -> Vec<&'static str> {
    [(cfg!(feature = "web-gpu"), "webgpu"), (cfg!(feature = "web-gl"), "webgl2")].into_iter().filter_map(|(on, name)| on.then_some(name)).collect()
}

/// Opens a device for `canvas` unless the map's own can draw to it, then
/// attaches. `ticket` is this attach's place in `attaches`: if another took
/// its place while the browser was answering, this one gives up its device
/// and resolves to [`CANCELLED`].
///
/// On WebGPU, everything the attach makes (swapchain, pipelines, the upload)
/// runs inside error scopes that are awaited before it resolves: a device
/// that rejects any of it fails the attach, so the page can fall back to
/// WebGL2, instead of resolving to a canvas that stays blank.
async fn attach(map: Rc<RefCell<Map>>, attaches: Rc<Cell<u64>>, ticket: u64, canvas: web_sys::HtmlCanvasElement, backend: String) -> Result<String, ApiError> {
    let current = || attaches.get() == ticket;
    let backends = backends(&backend)?;
    let (reusable, device) = {
        let mut map = map.borrow_mut();
        // As natively: whatever happens next, the canvas attached before is let go of first.
        map.detach_surface();
        (map.reusable_instance(backends), map.gpu().map(|gpu| gpu.device.clone()))
    };
    let instance = reusable.clone().unwrap_or_else(|| Gpu::instance(backends));
    let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas)).map_err(|e| ApiError::new("surface_unusable", e.to_string()))?;
    let opened = match reusable {
        Some(_) => None,
        // The map is not borrowed while the browser answers: frames and calls go on meanwhile.
        None => Some(Gpu::for_surface_async(&instance, &surface, &GpuOptions { backends, ..GpuOptions::default() }).await),
    };
    // Superseded first, failed second: a superseded attach resolves cancelled whatever the browser answered,
    // so the page never falls back to another backend on a map a newer call has taken over.
    if !current() {
        discard(opened.and_then(Result::ok));
        return Ok(CANCELLED.to_owned());
    }
    #[cfg_attr(not(feature = "web-gpu"), allow(unused_mut))]
    let mut gpu = opened.transpose()?;
    #[cfg(feature = "web-gpu")]
    if let Some(fresh) = gpu.as_mut().filter(|gpu| gpu.info.backend == wgpu::Backend::BrowserWebGpu && gpu.srgb_views) {
        // Once per device: a reused device keeps what its first attach found.
        let scope = fresh.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let honoured = canvas_srgb_views(fresh);
        let rejected = scope.pop().await;
        fresh.srgb_views = honoured && rejected.is_none();
        if !current() {
            discard(gpu);
            return Ok(CANCELLED.to_owned());
        }
    }
    let device = gpu.as_ref().map(|gpu| gpu.device.clone()).or(device).filter(|_| backends == wgpu::Backends::BROWSER_WEBGPU);
    let lost_hook: Option<Box<dyn Fn() + Send + 'static>> =
        gpu.as_ref().map(|gpu| gpu.device.clone()).filter(|_| backends == wgpu::Backends::BROWSER_WEBGPU).map(|lost| {
            let key = listener_key(&map);
            Box::new(move || notify_gpu_lost(key, &lost)) as Box<dyn Fn() + Send + 'static>
        });
    let scopes =
        device.as_ref().map(|device| (device.push_error_scope(wgpu::ErrorFilter::OutOfMemory), device.push_error_scope(wgpu::ErrorFilter::Validation)));
    let attached = {
        let mut map = map.borrow_mut();
        let viewport = map.scene().viewport();
        map.attach_opened_with_lost_hook(viewport, gpu, surface, lost_hook).map(|()| map.describe().to_string())
    };
    if let (Some(device), Some((out_of_memory, validation))) = (device, scopes) {
        // Popped in the reverse order of pushing, before anything else can run.
        let (validation, out_of_memory) = (validation.pop(), out_of_memory.pop());
        let error = match (validation.await, out_of_memory.await) {
            (Some(error), _) | (None, Some(error)) => Some(error),
            (None, None) => None,
        };
        let mut map = map.borrow_mut();
        let holds_device = map.gpu().is_some_and(|gpu| gpu.device == device);
        if let Some(error) = error {
            // Even when superseded: the pipelines this device rejected are still the map's,
            // and the next attach would reuse them and draw nothing.
            if holds_device {
                map.drop_gpu();
            }
            if current() {
                return Err(RenderError::Validation(error.to_string()).into());
            }
        }
        if !current() {
            return Ok(CANCELLED.to_owned());
        }
        if !holds_device {
            // An attach superseded meanwhile found the device it shared with this one broken and dropped it.
            return Err(RenderError::Validation("the device was dropped after an earlier attach's validation error".to_owned()).into());
        }
    }
    attached
}

#[wasm_bindgen]
impl KnzMap {
    /// A map of `package` alone, with no session: no route, no position.
    #[wasm_bindgen(constructor)]
    pub fn new(package: &KnzPackage, label_capacity: Option<usize>) -> Result<KnzMap, JsError> {
        Self::build(Map::new(&package.inner, None).map_err(js_error)?, label_capacity).map_err(js_error)
    }

    /// A map of `package` that draws `session`'s route and position and
    /// reports its fence. The map never takes the session's state from it:
    /// it reads what the session published after each call.
    #[wasm_bindgen(js_name = withSession)]
    pub fn with_session(package: &KnzPackage, session: &KnzSession, label_capacity: Option<usize>) -> Result<KnzMap, JsError> {
        Self::build(Map::new(&package.inner, Some(session.inner.bridge())).map_err(js_error)?, label_capacity).map_err(js_error)
    }

    /// Start without a station. Direct package links need no world index.
    pub fn world(index_json: Option<String>, label_capacity: Option<usize>) -> Result<KnzMap, JsError> {
        let map = match index_json {
            Some(json) => {
                let index = WorldIndex::from_json_bytes(json.as_bytes()).map_err(|e| js_error(ApiError::new("invalid_argument", e.to_string())))?;
                Map::world(index.into())
            }
            None => Map::empty(None),
        };
        Self::build(map, label_capacity).map_err(js_error)
    }

    /// Mirrors the session by reference; neither object is consumed.
    pub fn mount(&self, package: &KnzPackage, session: &KnzSession) -> Result<f64, JsError> {
        let token = self.map.borrow_mut().mount(&package.inner, Some(session.inner.bridge())).map_err(js_error)?;
        Ok(token.generation as f64)
    }

    pub fn unmount(&self) -> bool {
        self.map.borrow_mut().unmount()
    }

    /// Complete a world.state opening request. Undefined means stale or not
    /// yet descending: only retry if the same epoch is still requested.
    #[wasm_bindgen(js_name = mountRequested)]
    pub fn mount_requested(&self, package: &KnzPackage, session: &KnzSession, epoch: f64) -> Result<Option<f64>, JsError> {
        if epoch.fract() != 0. || !(1.0..=9_007_199_254_740_991.0).contains(&epoch) {
            return Err(JsError::new("invalid request epoch"));
        }
        let token = self.map.borrow_mut().mount_requested(&package.inner, Some(session.inner.bridge()), epoch as u64).map_err(js_error)?;
        Ok(token.map(|t| t.generation as f64))
    }

    #[wasm_bindgen(js_name = worldBase)]
    pub fn world_base(&self, bytes: &[u8]) -> Result<(), JsError> {
        self.map.borrow_mut().world_base(bytes).map_err(js_error)
    }

    #[wasm_bindgen(js_name = worldTile)]
    pub fn world_tile(&self, x: u32, y: u32, bytes: &[u8]) -> Result<(), JsError> {
        self.map.borrow_mut().world_tile(x, y, bytes).map_err(js_error)
    }

    #[wasm_bindgen(js_name = evictWorldTile)]
    pub fn evict_world_tile(&self, x: u32, y: u32) -> bool {
        self.map.borrow_mut().evict_world_tile(x, y)
    }

    /// Apply the plain-data reply of transit.frame without polling the map state.
    #[cfg(feature = "transit")]
    #[wasm_bindgen(js_name = setRailFrame)]
    pub fn set_rail_frame(&self, frame: &str) -> Result<bool, JsError> {
        self.map.borrow_mut().set_rail_frame(frame.as_bytes()).map_err(js_error)
    }

    /// Other world methods use `call("world.…", payload_json)` just like map methods.
    #[wasm_bindgen(js_name = worldState)]
    pub fn world_state(&self) -> String {
        self.map.borrow().world_state().to_string()
    }

    fn build(map: Map, label_capacity: Option<usize>) -> Result<KnzMap, ApiError> {
        let capacity = label_capacity.unwrap_or(DEFAULT_LABEL_CAPACITY);
        if capacity > MAX_LABEL_CAPACITY {
            return Err(ApiError::new("invalid_argument", format!("label_capacity is {capacity}; the limit is {MAX_LABEL_CAPACITY}")));
        }
        let empty = KnzLabelAnchor { struct_size: 0, tier: 0, flags: 0, label_id: 0, x_pt: 0.0, y_pt: 0.0, depth: 0.0 };
        Ok(Self {
            map: Rc::new(RefCell::new(map)),
            attaches: Rc::default(),
            frame: Box::new(KnzFrameOut::ZERO),
            labels: vec![empty; capacity].into_boxed_slice(),
        })
    }

    /// `{package_generation, label_count, view}`.
    pub fn describe(&self) -> String {
        self.map.borrow().describe().to_string()
    }

    /// Draws to `canvas` with `backend`, `"webgpu"` or `"webgl2"`, at the
    /// viewport last set: call `setViewport` first. Resolves to `describe()`.
    /// Rejects with `code: message`: `unsupported_platform` for a backend
    /// this build lacks, `gpu_unavailable` when the browser has no adapter,
    /// `surface_unusable` for a canvas that already has another context,
    /// `gpu_validation` when the device rejected the swapchain, a pipeline
    /// or the upload (the device is dropped: try WebGL2 on a fresh canvas).
    /// A canvas attached before is let go of first, whatever the outcome.
    ///
    /// A later `attach`, `detach`, `resetGpu` or `free()` supersedes an
    /// attach still waiting for its device: that one drops the device it
    /// opened and resolves to `{"cancelled":true}`, leaving the map alone.
    ///
    /// A WebGPU device is kept for later attaches; a WebGL2 device belongs
    /// to its canvas, and every WebGL2 attach opens a new one and uploads
    /// the station again.
    pub fn attach(&self, canvas: web_sys::HtmlCanvasElement, backend: String) -> Promise {
        let (map, attaches, ticket) = (self.map.clone(), self.attaches.clone(), self.supersede());
        future_to_promise(async move { attach(map, attaches, ticket, canvas, backend).await.map(JsValue::from).map_err(|e| js_error(e).into()) })
    }

    /// Lets go of the canvas. The device, pipelines and meshes are kept.
    pub fn detach(&self) {
        self.supersede();
        self.map.borrow_mut().detach_surface();
    }

    /// Drops the canvas, the device, the pipelines and the meshes: answer a
    /// `webglcontextlost` event with this, then attach a fresh canvas.
    #[wasm_bindgen(js_name = resetGpu)]
    pub fn reset_gpu(&self) {
        self.supersede();
        self.map.borrow_mut().drop_gpu();
    }

    /// Calls `listener` (no arguments) when the WebGPU device this map draws
    /// with is lost, so a page whose frame loop is idle notices at once
    /// rather than on its next frame. Replaces any listener set before;
    /// `null` removes it. A device the map dropped itself does not call it.
    #[wasm_bindgen(js_name = onGpuLost)]
    pub fn on_gpu_lost(&self, listener: Option<Function>) {
        let key = listener_key(&self.map);
        GPU_LOST_LISTENERS.with_borrow_mut(|listeners| match listener {
            Some(listener) => listeners.insert(key, (Rc::downgrade(&self.map), listener)),
            None => listeners.remove(&key),
        });
    }

    /// The last GPU error raised outside the renderer's own checks, once.
    #[wasm_bindgen(js_name = takeGpuError)]
    pub fn take_gpu_error(&self) -> Option<String> {
        self.map.borrow().take_gpu_error()
    }

    /// Why the meshes of the last renderer built could not be decoded or
    /// uploaded, once: `"code: message"`, or `undefined` when none occurred.
    #[wasm_bindgen(js_name = takeBuildError)]
    pub fn take_build_error(&self) -> Option<String> {
        let error = self.map.borrow_mut().take_build_error()?;
        Some(format!("{}: {}", error.code, error.message))
    }

    /// The adapter drawing this map, once attached.
    #[wasm_bindgen(js_name = gpuDescription)]
    pub fn gpu_description(&self) -> Option<String> {
        self.map.borrow().describe_gpu()
    }

    /// The backends this build can attach with.
    #[wasm_bindgen(js_name = compiledBackends)]
    pub fn compiled_backends() -> Vec<String> {
        compiled_backends().into_iter().map(str::to_owned).collect()
    }

    /// As `knz_map_set_viewport`: drawable size in physical pixels, pixels
    /// per CSS pixel, and the CSS pixels other UI covers at each edge.
    #[wasm_bindgen(js_name = setViewport)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_viewport(
        &self,
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        pad_top: f32,
        pad_right: f32,
        pad_bottom: f32,
        pad_left: f32,
    ) -> Result<(), JsError> {
        let viewport = Viewport::new(width_px, height_px).with_scale_factor(scale_factor).with_padding_pt(pad_top, pad_right, pad_bottom, pad_left);
        self.map.borrow_mut().set_viewport(viewport).map_err(js_error)
    }

    #[wasm_bindgen(js_name = setSuspended)]
    pub fn set_suspended(&self, suspended: bool) {
        self.map.borrow_mut().set_suspended(suspended);
    }

    /// As `knz_map_gesture`, in CSS pixels and radians.
    #[allow(clippy::too_many_arguments)]
    pub fn gesture(&self, cx: f32, cy: f32, pan_dx: f32, pan_dy: f32, zoom_factor: f32, d_azimuth_rad: f32, d_tilt_rad: f32) {
        self.map.borrow_mut().gesture(cx, cy, pan_dx, pan_dy, zoom_factor, d_azimuth_rad, d_tilt_rad);
    }

    /// Advances by `dt_s` seconds and draws. Writes the `KnzFrameOut` at
    /// `framePtr()` and the label records from `labelsPtr()`, and returns
    /// how many records it wrote.
    #[wasm_bindgen(js_name = renderFrame)]
    pub fn render_frame(&mut self, dt_s: f32) -> u32 {
        let mut map = self.map.borrow_mut();
        let frame = map.render_frame(if dt_s.is_finite() { dt_s } else { 0.0 });
        let shown = map.frame_labels();
        let total = shown.len();
        let mut written = 0;
        for (slot, label) in self.labels.iter_mut().zip(shown) {
            *slot = KnzLabelAnchor::new(&label);
            written += 1;
        }
        *self.frame = KnzFrameOut::new(&frame, written, u32::try_from(total).unwrap_or(u32::MAX));
        written
    }

    /// Address of the `KnzFrameOut` in wasm memory. Fixed for the life of the map.
    #[wasm_bindgen(js_name = framePtr)]
    pub fn frame_ptr(&self) -> usize {
        std::ptr::from_ref::<KnzFrameOut>(&self.frame) as usize
    }

    /// Address of the first label record in wasm memory. Fixed for the life of the map.
    #[wasm_bindgen(js_name = labelsPtr)]
    pub fn labels_ptr(&self) -> usize {
        self.labels.as_ptr() as usize
    }

    #[wasm_bindgen(js_name = labelCapacity)]
    pub fn label_capacity(&self) -> usize {
        self.labels.len()
    }

    /// Current camera azimuth in radians (zero JSON, zero allocation).
    #[wasm_bindgen(js_name = cameraAzimuthRad)]
    pub fn camera_azimuth_rad(&self) -> f32 {
        self.map.borrow().camera_azimuth_rad()
    }

    /// Current camera goal span in metres (zero JSON, zero allocation).
    #[wasm_bindgen(js_name = cameraSpanM)]
    pub fn camera_span_m(&self) -> f32 {
        self.map.borrow().camera_span_m()
    }

    /// Runs one cooperative slice of Stage 1 (remaining 2D plans) → Stage 2
    /// (priority-queued 3D floors) within `budget_ms` (e.g. `2.0..=4.0` ms),
    /// returning the updated `KNZ_LOAD_STAGE_*` byte (`0..=3`).
    #[wasm_bindgen(js_name = stepLoad)]
    pub fn step_load(&self, budget_ms: f64) -> u8 {
        #[cfg(target_arch = "wasm32")]
        {
            self.map.borrow_mut().step_load(budget_ms, Date::now) as u8
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (budget_ms, Date::now);
            self.map.borrow().load_stage() as u8
        }
    }

    /// Caps simultaneously resident 3D floor meshes on low-RAM / iOS Safari
    /// devices (`0` removes the cap; `2` keeps active + 1 adjacent/route floor).
    #[wasm_bindgen(js_name = setMaxResident3dFloors)]
    pub fn set_max_resident_3d_floors(&self, max: u32) {
        self.map.borrow_mut().set_max_resident_3d_floors((max > 0).then_some(max as usize));
    }

    /// A `map.*` method with a JSON payload (empty for none); returns JSON.
    pub fn call(&self, method: &str, payload_json: &str) -> Result<String, JsError> {
        self.map.borrow_mut().call(method, payload_json.as_bytes()).map_err(js_error)
    }
}
