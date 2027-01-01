//! The wgpu backend: uploads [`SceneAssets`] once, then turns each
//! [`FrameSnapshot`] into one render pass.

use std::num::NonZeroU64;
use std::ops::Range;

use knz_scene::math::Mat4;
use knz_scene::mesh::{index_bytes, MeshChunk, Vertex, VERTEX_OFFSETS, VERTEX_STRIDE};
use knz_scene::outdoor_props::{OutdoorPropKind, LAMP_GLOW_POOL_SLOT};
use knz_scene::pip::{PipCacheKey, PIP_MIN_REDRAW_INTERVAL_S};
use knz_scene::plan::{FloorPlan, PlanSegment, PlanVertex, INK_SLOTS, PLAN_SEGMENT_STRIDE, PLAN_VERTEX_STRIDE};
use knz_scene::props::INSTANCE_STRIDE;
use knz_scene::route::{screen_clamped_width_m, RibbonVertex, RIBBON_CHEVRON_RATIO, RIBBON_VERTEX_STRIDE};
use knz_scene::scene::{DrawItem, FrameSnapshot, RouteFrame, NO_HIGHLIGHT, NO_SLAB, OUTDOOR_HAZE_INNER_RATIO, SLAB_THICKNESS_M};
use knz_scene::{Props3dDecoded, SceneAssets};

use crate::gpu::{Gpu, RenderError};
use knz_scene::world::WorldPass;
mod rail;
mod world;

pub const MESH_WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/mesh.wgsl"));
pub const OVERLAY_WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/overlay.wgsl"));
pub const PLAN_WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/plan.wgsl"));
pub const PIP_WGSL: &str = include_str!(concat!(env!("OUT_DIR"), "/pip.wgsl"));

/// Every shader module, as `(name, source)`.
pub const SHADERS: [(&str, &str); 4] = [("mesh.wgsl", MESH_WGSL), ("overlay.wgsl", OVERLAY_WGSL), ("plan.wgsl", PLAN_WGSL), ("pip.wgsl", PIP_WGSL)];

/// Bumped whenever pipeline layouts, vertex formats, or shader stages change
/// incompatibly so persisted Vulkan `VkPipelineCache` files roll over cleanly.
const PIPELINE_LAYOUT_VERSION: &str = "knz-pso-v1";

const fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

const fn compute_pipeline_cache_fingerprint_hex() -> [u8; 16] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv1a_update(h, PIPELINE_LAYOUT_VERSION.as_bytes());
    h = fnv1a_update(h, &[0xff]);
    h = fnv1a_update(h, &GLOBALS_BYTES.to_le_bytes());
    h = fnv1a_update(h, &DRAW_BYTES.to_le_bytes());
    h = fnv1a_update(h, &PIP_QUAD_BYTES.to_le_bytes());
    h = fnv1a_update(h, &INKS_BYTES.to_le_bytes());
    let mut s = 0;
    while s < SHADERS.len() {
        h = fnv1a_update(h, &[0xff]);
        h = fnv1a_update(h, SHADERS[s].0.as_bytes());
        h = fnv1a_update(h, &[0xfe]);
        h = fnv1a_update(h, SHADERS[s].1.as_bytes());
        s += 1;
    }
    let mut out = [0u8; 16];
    let mut i = 0;
    while i < 16 {
        let shift = (15 - i) * 4;
        out[i] = HEX[((h >> shift) & 0xf) as usize];
        i += 1;
    }
    out
}

const PIPELINE_CACHE_FINGERPRINT_HEX: [u8; 16] = compute_pipeline_cache_fingerprint_hex();

/// Compile-time 16-hex-char fingerprint of all embedded WGSL shaders and
/// pipeline layout constants for keying persisted Vulkan `VkPipelineCache` files.
pub fn pipeline_cache_fingerprint() -> &'static str {
    match std::str::from_utf8(&PIPELINE_CACHE_FINGERPRINT_HEX) {
        Ok(s) => s,
        Err(_) => "0000000000000000",
    }
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Uniform block sizes, in bytes (multiples of 16).
const GLOBALS_BYTES: u64 = 464;
const DRAW_BYTES: u64 = 144;
const PIP_QUAD_BYTES: u64 = 64;
/// Length of the maneuver arrowhead along the ribbon, in ribbon widths.
const ARROWHEAD_WIDTHS: f32 = 3.2;
/// One per-draw slot: `DRAW_BYTES` rounded up to the 256-byte offset alignment
/// every backend (including WebGL2) accepts.
const DRAW_SLOT: u64 = 256;
/// Mesh data is packed into buffers of about this size.
const PAGE_BYTES: u64 = 16 << 20;
/// The plan's ink table: one `vec4` per ink.
const INKS_BYTES: u64 = INK_SLOTS as u64 * 16;

/// Base vertex of every indexed draw. WebGL2 and GLES 3.0 have no
/// `glDrawElementsBaseVertex`, so a chunk is never addressed by adding to its
/// indices: its vertices are bound as their own buffer slice (a byte offset)
/// and its `IDX16` indices count from zero inside that slice.
const BASE_VERTEX: i32 = 0;
/// First instance of every draw, for the same reason (`baseInstance` is
/// missing too): an instance run is bound as a slice of its batch.
const FIRST_INSTANCE: u32 = 0;

/// The one place this crate issues an indexed draw.
fn draw_indexed(pass: &mut wgpu::RenderPass<'_>, indices: std::ops::Range<u32>, instances: u32) {
    pass.draw_indexed(indices, BASE_VERTEX, FIRST_INSTANCE..instances);
}

/// Writes `bytes` at `offset`, which is 4-byte aligned, with zeros after
/// them up to the next multiple of 4: a copy into a buffer must be whole
/// words. [`place`] leaves room for the zeros.
fn write_padded(gpu: &Gpu, buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]) {
    let whole = bytes.len() / 4 * 4;
    if whole > 0 {
        gpu.queue.write_buffer(buffer, offset, &bytes[..whole]);
    }
    if whole < bytes.len() {
        let mut tail = [0u8; 4];
        tail[..bytes.len() - whole].copy_from_slice(&bytes[whole..]);
        gpu.queue.write_buffer(buffer, offset + whole as u64, &tail);
    }
}

/// Reserves `bytes` in the last page of `sizes`, opening a new page when it
/// would overflow, and returns `(page, byte offset)`. Offsets are 4-byte
/// aligned so every chunk can be bound as a slice of its page.
fn place(sizes: &mut Vec<u64>, bytes: u64) -> (usize, u64) {
    let bytes = bytes.next_multiple_of(4);
    if sizes.last().is_none_or(|&used| used > 0 && used + bytes > PAGE_BYTES) {
        sizes.push(0);
    }
    let page = sizes.len() - 1;
    let offset = sizes[page];
    sizes[page] += bytes;
    (page, offset)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RendererOptions {
    /// 1 or 4. MSAA keeps wall-top hairlines and the ribbon edge clean.
    pub sample_count: u32,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self { sample_count: 4 }
    }
}

impl RendererOptions {
    /// Picks fixed MSAA sample count (`1` or `4`) for `gpu` once at creation time
    /// (never toggled at runtime).
    pub fn for_gpu(gpu: &Gpu) -> Self {
        Self { sample_count: gpu.recommended_sample_count() }
    }
}

/// What [`Renderer::upload`] put on the GPU.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UploadStats {
    pub meshes: usize,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub instance_bytes: u64,
    /// The 2D plans: fill vertices, fill indices and outline segments.
    pub plan_bytes: u64,
    pub buffers: usize,
}

impl UploadStats {
    /// Vertex + index + instance + plan memory, in MiB.
    pub fn mib(&self) -> f64 {
        (self.vertex_bytes + self.index_bytes + self.instance_bytes + self.plan_bytes) as f64 / (1024.0 * 1024.0)
    }
}

/// What one frame cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Draw calls of the frame (massing, props, ribbon, PiP).
    pub draw_calls: u32,
    /// Triangles submitted to the frame, instances included.
    pub triangles: u64,
    pub instances: u32,
    /// True when the offscreen PiP Pass 1 ran this frame.
    pub pip_rendered: bool,
    /// True when the PiP was active & ready and reused the cached resolve texture without re-rendering Pass 1.
    pub pip_cached_hit: bool,
    /// True when the PiP's cache key changed but the 30 Hz cap held Pass 1 back: the
    /// composite shows a stale texture and a later frame still owes the redraw.
    pub pip_deferred: bool,
}

#[derive(Debug, Clone, Copy)]
struct MeshSlot {
    vertex_page: usize,
    vertex_offset: u64,
    vertex_bytes: u64,
    index_page: usize,
    index_offset: u64,
    index_bytes: u64,
    index_count: u32,
}

/// Where one frame is drawn: the single-sample view it ends up in, and the
/// multisample colour and depth buffers it is rasterised through.
pub(crate) struct FrameTarget<'a> {
    pub color: &'a wgpu::TextureView,
    pub samples: &'a SampleBuffers,
}

/// Depth and (with MSAA) multisample colour of one size and format. Their
/// contents never outlive a frame.
pub(crate) struct SampleBuffers {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub sample_count: u32,
    msaa_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
}

fn texture(gpu: &Gpu, label: &str, size: (u32, u32), format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

impl SampleBuffers {
    pub fn new(gpu: &Gpu, width: u32, height: u32, format: wgpu::TextureFormat, sample_count: u32) -> Self {
        let (size, sample_count) = ((width.max(1), height.max(1)), sample_count.max(1));
        let view = |t: wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        // Both attachments are strictly cleared on load and discarded on store, so
        // `TRANSIENT` keeps them memoryless/lazily-allocated on mobile TBDR GPUs
        // while falling back cleanly without `TRANSIENT` on GLES/WebGL2 and CPU adapters.
        let use_transient = !matches!(gpu.info.backend, wgpu::Backend::Gl) && gpu.info.device_type != wgpu::DeviceType::Cpu;
        let attachment =
            if use_transient { wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT } else { wgpu::TextureUsages::RENDER_ATTACHMENT };
        let msaa_view = (sample_count > 1).then(|| view(texture(gpu, "knz msaa", size, format, sample_count, attachment)));
        let depth_view = view(texture(gpu, "knz depth", size, DEPTH_FORMAT, sample_count, attachment));
        Self { width: size.0, height: size.1, format, sample_count, msaa_view, depth_view }
    }

    pub fn fits(&self, width: u32, height: u32, format: wgpu::TextureFormat, sample_count: u32) -> bool {
        (self.width, self.height, self.format, self.sample_count) == (width.max(1), height.max(1), format, sample_count.max(1))
    }
}

/// An offscreen colour target with its sample buffers.
pub struct Attachments {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    /// The single-sample texture a frame ends up in.
    pub color: wgpu::Texture,
    color_view: wgpu::TextureView,
    samples: SampleBuffers,
}

impl Attachments {
    pub fn new(gpu: &Gpu, width: u32, height: u32, format: wgpu::TextureFormat, sample_count: u32) -> Self {
        let samples = SampleBuffers::new(gpu, width, height, format, sample_count);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        let color = texture(gpu, "knz target", (samples.width, samples.height), format, 1, usage);
        Self { width: samples.width, height: samples.height, format, color_view: color.create_view(&wgpu::TextureViewDescriptor::default()), color, samples }
    }
}

struct Pipelines {
    plan_fill: wgpu::RenderPipeline,
    plan_segment: wgpu::RenderPipeline,
    plan_fill_prepass: wgpu::RenderPipeline,
    plan_segment_prepass: wgpu::RenderPipeline,
    plan_fill_blend: wgpu::RenderPipeline,
    plan_segment_blend: wgpu::RenderPipeline,
    opaque: wgpu::RenderPipeline,
    opaque_clipped: wgpu::RenderPipeline,
    opaque_pip: wgpu::RenderPipeline,
    props: wgpu::RenderPipeline,
    props_blend: wgpu::RenderPipeline,
    ghost_prepass: wgpu::RenderPipeline,
    landing_ghost_prepass: wgpu::RenderPipeline,
    ghost_color: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    building_prepass: wgpu::RenderPipeline,
    building_color: wgpu::RenderPipeline,
    route_offfloor: wgpu::RenderPipeline,
    route_xray: wgpu::RenderPipeline,
    route_visible: wgpu::RenderPipeline,
    halo: wgpu::RenderPipeline,
    pip_quad: wgpu::RenderPipeline,
}

/// Offscreen render target + transient MSAA/depth attachments for Pass 1 cutaway PiP.
struct PipTarget {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    sample_count: u32,
    _color: wgpu::Texture,
    color_view: wgpu::TextureView,
    samples: SampleBuffers,
    quad_bind: wgpu::BindGroup,
}

impl Drop for PipTarget {
    fn drop(&mut self) {
        self._color.destroy();
        self.samples.depth_view.texture().destroy();
        if let Some(msaa) = &self.samples.msaa_view {
            msaa.texture().destroy();
        }
    }
}

impl PipTarget {
    #[inline(never)]
    fn new(
        gpu: &Gpu,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        sample_count: u32,
        quad_layout: &wgpu::BindGroupLayout,
        quad_buf: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let samples = SampleBuffers::new(gpu, size.0, size.1, format, sample_count);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let color = texture(gpu, "knz pip resolve", (samples.width, samples.height), format, 1, usage);
        let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
        let quad_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz pip quad"),
            layout: quad_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: whole(quad_buf, PIP_QUAD_BYTES) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&color_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        Self { width: samples.width, height: samples.height, format, sample_count: samples.sample_count, _color: color, color_view, samples, quad_bind }
    }

    fn fits(&self, width: u32, height: u32, format: wgpu::TextureFormat, sample_count: u32) -> bool {
        (self.width, self.height, self.format, self.sample_count) == (width.max(1), height.max(1), format, sample_count.max(1))
    }
}

/// `Draw.params.y` of a massing draw: its recession, `+ 2` for railway context,
/// plus optional portal mask offset (`+4` destination landing ghost, `+8` active floor X-Ray window).
fn recede_param(recede: f32, rail: bool) -> f32 {
    recede.clamp(0.0, 1.0) + if rail { 2.0 } else { 0.0 }
}

const PORTAL_OFFSET_DEST: f32 = 4.0;
const PORTAL_OFFSET_ACTIVE_WINDOW: f32 = 8.0;

struct RouteBuffers {
    /// The mesh these buffers hold. Identity, not `generation`, tells ribbons
    /// apart: one renderer may draw several scenes, each counting from zero.
    mesh: Option<std::sync::Arc<knz_scene::route::RibbonMesh>>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    /// Indices from here on are the stretches on other storeys.
    on_floor_end: u32,
}

/// Metres-per-point threshold above which fine `ORDER_DETAIL` / `ORDER_OPENING`
/// outline segments are skipped in 2D overview LOD (zero extra GPU buffers).
const PLAN_DETAIL_LOD_MPP: f32 = 0.35;
/// Only skip the fine-detail tail on dense real-world plans (thousands of
/// segments); sparse plans draw all segments at negligible cost.
const PLAN_DETAIL_LOD_MIN_SEGMENTS: u32 = 1024;

/// One plan on the GPU.
struct PlanBuffers {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    segments: wgpu::Buffer,
    segment_count: u32,
    detail_segment_start: u32,
    /// Leading fill indices and segments that are the background underlay.
    underlay_indices: u32,
    underlay_segments: u32,
    bytes: u64,
}

// Dropping a WebGPU handle alone leaves the allocation alive until JS collects it.
impl Drop for PlanBuffers {
    fn drop(&mut self) {
        self.vertices.destroy();
        self.indices.destroy();
        self.segments.destroy();
    }
}

impl Drop for RouteBuffers {
    fn drop(&mut self) {
        self.vertices.destroy();
        self.indices.destroy();
    }
}

impl PlanBuffers {
    /// `None` for a plan with nothing to draw or already-released CPU vectors.
    fn upload(gpu: &Gpu, plan: &FloorPlan) -> Option<Self> {
        if plan.is_empty() || !plan.has_geometry() {
            return None;
        }
        let buffer = |label, bytes: &[u8], usage| {
            let buffer =
                gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: (bytes.len() as u64).max(4), usage, mapped_at_creation: true });
            buffer.slice(..).get_mapped_range_mut().slice(..bytes.len()).copy_from_slice(bytes);
            buffer.unmap();
            buffer
        };
        let bytes = plan.gpu_bytes() as u64;
        // Index buffers hold nothing but indices: WebGL2 forbids mixing.
        Some(Self {
            vertices: buffer("knz plan vertices", PlanVertex::as_bytes(&plan.vertices), wgpu::BufferUsages::VERTEX),
            indices: buffer("knz plan indices", plan.index_bytes(), wgpu::BufferUsages::INDEX),
            index_count: plan.indices.len() as u32,
            segments: buffer("knz plan segments", PlanSegment::as_bytes(&plan.segments), wgpu::BufferUsages::VERTEX),
            segment_count: plan.segments.len() as u32,
            detail_segment_start: plan.detail_segment_start.min(plan.segments.len() as u32),
            underlay_indices: plan.underlay_indices.min(plan.indices.len() as u32),
            underlay_segments: plan.underlay_segments.min(plan.segments.len() as u32),
            bytes,
        })
    }

    /// Consumes `plan` by value so its CPU geometry vectors are dropped on return.
    fn upload_owned(gpu: &Gpu, plan: FloorPlan) -> Option<Self> {
        Self::upload(gpu, &plan)
    }
}

/// One storey's (or the shell's) 2D plan uploaded to the GPU independently of
/// 3D [`MeshUpload`], consumable by [`Renderer::install_plan_upload`].
pub struct PlanUpload {
    buffers: PlanBuffers,
}

impl PlanUpload {
    /// Uploads `plan` to `gpu` and drops its CPU geometry vectors on return.
    pub fn from_plan(gpu: &Gpu, plan: FloorPlan) -> Option<Self> {
        PlanBuffers::upload_owned(gpu, plan).map(|buffers| Self { buffers })
    }

    pub fn gpu_bytes(&self) -> u64 {
        self.buffers.bytes
    }
}

/// One Stage 2 batch (a single floor, circulation, or context) uploaded into
/// its own GPU vertex/index pages so floors arrive incrementally and can be
/// evicted independently on low-RAM devices.
pub struct MeshBatchUpload {
    vertex_pages: Vec<wgpu::Buffer>,
    index_pages: Vec<wgpu::Buffer>,
    slots: Vec<MeshSlot>,
    vertex_bytes: u64,
    index_bytes: u64,
}

impl MeshBatchUpload {
    pub fn from_chunks(gpu: &Gpu, chunks: &[MeshChunk]) -> Self {
        Self::from_chunk_slices(gpu, &[chunks])
    }

    pub fn from_chunk_slices(gpu: &Gpu, slices: &[&[MeshChunk]]) -> Self {
        let total: usize = slices.iter().map(|s| s.len()).sum();
        if total == 0 {
            return Self { vertex_pages: Vec::new(), index_pages: Vec::new(), slots: Vec::new(), vertex_bytes: 0, index_bytes: 0 };
        }
        let mut slots = Vec::with_capacity(total);
        let (mut vertex_sizes, mut index_sizes) = (vec![0u64], vec![0u64]);
        for &chunks in slices {
            for chunk in chunks {
                let (vertex_bytes, index_bytes) = (chunk.vertex_bytes() as u64, chunk.index_bytes() as u64);
                let (vertex_page, vertex_offset) = place(&mut vertex_sizes, vertex_bytes);
                let (index_page, index_offset) = place(&mut index_sizes, index_bytes);
                slots.push(MeshSlot {
                    vertex_page,
                    vertex_offset,
                    vertex_bytes,
                    index_page,
                    index_offset,
                    index_bytes,
                    index_count: chunk.index_count() as u32,
                });
            }
        }
        let make_pages = |label, sizes: &[u64], usage: wgpu::BufferUsages| -> Vec<wgpu::Buffer> {
            sizes
                .iter()
                .map(|&size| {
                    gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(label),
                        size: size.max(4),
                        usage: usage | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .collect()
        };
        let vertex_pages = make_pages("knz floor vertices", &vertex_sizes, wgpu::BufferUsages::VERTEX);
        let index_pages = make_pages("knz floor indices", &index_sizes, wgpu::BufferUsages::INDEX);
        for (chunk, slot) in slices.iter().flat_map(|s| s.iter()).zip(&slots) {
            if chunk.has_geometry() && (chunk.vertex_bytes() as u64, chunk.index_bytes() as u64) == (slot.vertex_bytes, slot.index_bytes) {
                write_padded(gpu, &vertex_pages[slot.vertex_page], slot.vertex_offset, Vertex::as_bytes(&chunk.vertices));
                write_padded(gpu, &index_pages[slot.index_page], slot.index_offset, index_bytes(&chunk.indices));
            }
        }
        gpu.queue.submit(std::iter::empty());
        Self { vertex_pages, index_pages, slots, vertex_bytes: vertex_sizes.iter().sum(), index_bytes: index_sizes.iter().sum() }
    }

    pub fn gpu_bytes(&self) -> u64 {
        self.vertex_bytes + self.index_bytes
    }
}

/// Handle to GPU pages installed by [`Renderer::install_mesh_batch`], enabling
/// per-floor LRU eviction on low-RAM / iOS Safari devices.
#[derive(Debug, Clone)]
pub struct InstalledPages {
    vertex_pages: Range<usize>,
    index_pages: Range<usize>,
    mesh_range: Range<u32>,
    vertex_bytes: u64,
    index_bytes: u64,
}

impl InstalledPages {
    pub fn gpu_bytes(&self) -> u64 {
        self.vertex_bytes + self.index_bytes
    }
}

/// Stage 2 instanced prop catalogs & per-batch instance buffers (indoor and outdoor) uploaded off-frame.
pub struct PropsUpload {
    vertex_pages: Vec<wgpu::Buffer>,
    index_pages: Vec<wgpu::Buffer>,
    prop_meshes: Vec<(MeshSlot, Mat4)>,
    prop_instances: Vec<wgpu::Buffer>,
    outdoor_prop_meshes: Vec<(MeshSlot, Mat4)>,
    outdoor_prop_instances: Vec<wgpu::Buffer>,
    vertex_bytes: u64,
    index_bytes: u64,
    instance_bytes: u64,
}

#[inline(never)]
fn upload_instance_buffer(gpu: &Gpu, raw: &[[f32; 8]], scratch: &mut Vec<u8>) -> (wgpu::Buffer, u64) {
    scratch.clear();
    raw.iter().for_each(|r| floats(scratch, r));
    let bytes = scratch.len() as u64;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("knz instances"),
        size: bytes.max(INSTANCE_STRIDE as u64),
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: true,
    });
    buffer.slice(..).get_mapped_range_mut().slice(..scratch.len()).copy_from_slice(scratch);
    buffer.unmap();
    (buffer, bytes)
}

impl PropsUpload {
    pub fn from_decoded(gpu: &Gpu, decoded: &Props3dDecoded) -> Self {
        let indoor_chunks: &[MeshChunk] = decoded.catalog.as_ref().map_or(&[], |c| &c.meshes);
        let outdoor_chunks: &[MeshChunk] = decoded.outdoor_catalog.as_ref().map_or(&[], |c| &c.meshes);
        let batch = MeshBatchUpload::from_chunk_slices(gpu, &[indoor_chunks, outdoor_chunks]);
        let indoor_count = indoor_chunks.len();
        let mut all_slots = batch.slots.into_iter();
        let prop_meshes = all_slots.by_ref().take(indoor_count).zip(indoor_chunks.iter().map(|c| c.model)).collect();
        let outdoor_prop_meshes = all_slots.zip(outdoor_chunks.iter().map(|c| c.model)).collect();
        let mut scratch = Vec::new();
        let mut instance_bytes = 0u64;
        let prop_instances = decoded
            .instances
            .batches
            .iter()
            .map(|b| {
                let (buf, bytes) = upload_instance_buffer(gpu, &b.raw(), &mut scratch);
                instance_bytes += bytes;
                buf
            })
            .collect();
        let outdoor_prop_instances = decoded
            .outdoor_props
            .batches
            .iter()
            .map(|b| {
                let (buf, bytes) = upload_instance_buffer(gpu, &b.raw(), &mut scratch);
                instance_bytes += bytes;
                buf
            })
            .collect();
        Self {
            vertex_pages: batch.vertex_pages,
            index_pages: batch.index_pages,
            prop_meshes,
            prop_instances,
            outdoor_prop_meshes,
            outdoor_prop_instances,
            vertex_bytes: batch.vertex_bytes,
            index_bytes: batch.index_bytes,
            instance_bytes,
        }
    }
}

/// One resolved plan draw entry queued in `Renderer::plan_draws` (zero per-frame alloc).
#[derive(Clone, Copy)]
struct PlanDrawSlot {
    /// `None` = `Renderer::plan_shell`, `Some(i)` = `Renderer::plans[i]`.
    floor: Option<usize>,
    /// The shell's background underlay rather than the shell itself.
    underlay: bool,
    y: f32,
    highlight: f32,
    opacity: f32,
    /// `0` = opaque/normal pass, `1` = active floor X-Ray window pass (2D down), `2` = 2D destination ghost pass.
    role: u8,
}

/// How far under the active storey the background underlay is drawn, so a
/// mid-tilt depth prepass never lets a street win over a venue fill.
const UNDERLAY_DROP_M: f32 = 0.05;

pub struct Renderer {
    world: world::WorldBuffers,
    rail: rail::RailBuffers,
    options: RendererOptions,
    format: wgpu::TextureFormat,
    pipelines: Pipelines,
    draw_layout: wgpu::BindGroupLayout,
    /// Stride in bytes between slot 0 (main pass) and slot 1 (PiP pass) in `self.globals`.
    globals_stride: u64,
    globals: wgpu::Buffer,
    globals_bind_main: wgpu::BindGroup,
    globals_bind_pip: wgpu::BindGroup,
    inks: wgpu::Buffer,
    inks_bind: wgpu::BindGroup,
    last_inks: Option<[[f32; 4]; INK_SLOTS]>,
    draws: wgpu::Buffer,
    draws_bind: wgpu::BindGroup,
    draw_capacity: u64,
    pip_quad_layout: wgpu::BindGroupLayout,
    pip_quad_buf: wgpu::Buffer,
    pip_sampler: wgpu::Sampler,
    pip_target: Option<PipTarget>,
    last_pip_key: Option<PipCacheKey>,
    last_pip_render_time_s: f64,
    pip_has_rendered: bool,
    vertex_pages: Vec<Option<wgpu::Buffer>>,
    index_pages: Vec<Option<wgpu::Buffer>>,
    meshes: Vec<Option<MeshSlot>>,
    /// Indexed by `CatalogId as usize`: the mesh and its dequantisation matrix.
    prop_meshes: Vec<(MeshSlot, Mat4)>,
    /// Indexed like `SceneAssets::props.batches`.
    prop_instances: Vec<wgpu::Buffer>,
    /// Indexed by `OutdoorPropKind as usize`, plus `LAMP_GLOW_POOL_SLOT`.
    outdoor_prop_meshes: Vec<(MeshSlot, Mat4)>,
    /// Indexed like `SceneAssets::outdoor_props.batches`.
    outdoor_prop_instances: Vec<wgpu::Buffer>,
    /// Parallel to `SceneAssets::plans.floors`.
    plans: Vec<Option<PlanBuffers>>,
    plan_shell: Option<PlanBuffers>,
    /// Main-pass route ribbon GPU buffers (never overwritten by Pass 1 PiP).
    route_main: Option<RouteBuffers>,
    /// Dedicated PiP-pass 3D cutaway route ribbon GPU buffers.
    route_pip: Option<RouteBuffers>,
    /// The main frame being drawn has an accuracy halo.
    halo: bool,
    upload: UploadStats,
    scratch: Vec<u8>,
    plan_draws: Vec<PlanDrawSlot>,
}

/// A station's meshes, prop catalog and instance batches on the GPU, apart
/// from any renderer: what [`Renderer::install`] draws. It can be made on
/// another thread than the one that draws, and outlives the renderer it was
/// made for.
pub struct MeshUpload {
    vertex_pages: Vec<wgpu::Buffer>,
    index_pages: Vec<wgpu::Buffer>,
    meshes: Vec<MeshSlot>,
    prop_meshes: Vec<(MeshSlot, Mat4)>,
    prop_instances: Vec<wgpu::Buffer>,
    outdoor_prop_meshes: Vec<(MeshSlot, Mat4)>,
    outdoor_prop_instances: Vec<wgpu::Buffer>,
    plans: Vec<Option<PlanBuffers>>,
    plan_shell: Option<PlanBuffers>,
    stats: UploadStats,
}

impl MeshUpload {
    /// Uploads `assets` with chunks that arrive in batches: the buffers are
    /// laid out from the chunk sizes the assets record, then `geometry`
    /// hands every scene chunk over, as `sink(index of the first chunk in
    /// assets.meshes, chunks)`, in any order — typically from
    /// [`SceneAssets::decode_geometry`], dropping each batch once it is
    /// written, so no more than a batch is held on the CPU at a time. A
    /// chunk that does not arrive stays zero, which draws nothing; a chunk
    /// whose size differs from the one recorded is not written.
    pub fn stream<E>(gpu: &Gpu, assets: &SceneAssets, geometry: impl FnOnce(&mut dyn FnMut(u32, &[MeshChunk])) -> Result<(), E>) -> Result<Self, E> {
        let prop_chunks: &[MeshChunk] = assets.prop_catalog.as_ref().map_or(&[], |c| &c.meshes);
        let outdoor_prop_chunks: &[MeshChunk] = assets.outdoor_prop_catalog.as_ref().map_or(&[], |c| &c.meshes);
        let chunks: Vec<&MeshChunk> = assets.meshes.iter().chain(prop_chunks).chain(outdoor_prop_chunks).collect();

        // Plan: pack chunks into pages, each chunk at its own byte offset so
        // it is bound as a slice and drawn with `BASE_VERTEX`.
        let mut slots = Vec::with_capacity(chunks.len());
        let (mut vertex_sizes, mut index_sizes) = (vec![0u64], vec![0u64]);
        for chunk in &chunks {
            let (vertex_bytes, index_bytes) = (chunk.vertex_bytes() as u64, chunk.index_bytes() as u64);
            let (vertex_page, vertex_offset) = place(&mut vertex_sizes, vertex_bytes);
            let (index_page, index_offset) = place(&mut index_sizes, index_bytes);
            slots.push(MeshSlot { vertex_page, vertex_offset, vertex_bytes, index_page, index_offset, index_bytes, index_count: chunk.index_count() as u32 });
        }
        let pages = |label, sizes: &[u64], usage: wgpu::BufferUsages| -> Vec<wgpu::Buffer> {
            sizes
                .iter()
                .map(|&size| {
                    gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(label),
                        size: size.max(4),
                        usage: usage | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .collect()
        };
        // Index buffers hold nothing but indices: WebGL2 forbids mixing.
        let vertex_pages = pages("knz vertices", &vertex_sizes, wgpu::BufferUsages::VERTEX);
        let index_pages = pages("knz indices", &index_sizes, wgpu::BufferUsages::INDEX);
        let write = |chunk: &MeshChunk, slot: &MeshSlot| {
            if (chunk.vertex_bytes() as u64, chunk.index_bytes() as u64) != (slot.vertex_bytes, slot.index_bytes) || !chunk.has_geometry() {
                return;
            }
            write_padded(gpu, &vertex_pages[slot.vertex_page], slot.vertex_offset, Vertex::as_bytes(&chunk.vertices));
            write_padded(gpu, &index_pages[slot.index_page], slot.index_offset, index_bytes(&chunk.indices));
        };
        let scene_meshes = assets.meshes.len();
        let indoor_prop_end = scene_meshes + prop_chunks.len();
        for (chunk, slot) in prop_chunks.iter().zip(&slots[scene_meshes..indoor_prop_end]) {
            write(chunk, slot);
        }
        for (chunk, slot) in outdoor_prop_chunks.iter().zip(&slots[indoor_prop_end..]) {
            write(chunk, slot);
        }
        geometry(&mut |first, batch| {
            for (k, chunk) in batch.iter().enumerate() {
                if let Some(slot) = slots[..scene_meshes].get(first as usize + k) {
                    write(chunk, slot);
                }
            }
            // Hands the batch to the GPU now, so its staging copy can go before the next one is made.
            gpu.queue.submit(std::iter::empty());
        })?;

        let prop_meshes = slots[scene_meshes..indoor_prop_end].iter().copied().zip(prop_chunks.iter().map(|c| c.model)).collect();
        let outdoor_prop_meshes = slots[indoor_prop_end..].iter().copied().zip(outdoor_prop_chunks.iter().map(|c| c.model)).collect();
        slots.truncate(scene_meshes);

        let mut scratch = Vec::new();
        let mut instance_bytes = 0u64;
        let prop_instances: Vec<wgpu::Buffer> = assets
            .props
            .batches
            .iter()
            .map(|b| {
                let (buf, bytes) = upload_instance_buffer(gpu, &b.raw(), &mut scratch);
                instance_bytes += bytes;
                buf
            })
            .collect();
        let outdoor_prop_instances: Vec<wgpu::Buffer> = assets
            .outdoor_props
            .batches
            .iter()
            .map(|b| {
                let (buf, bytes) = upload_instance_buffer(gpu, &b.raw(), &mut scratch);
                instance_bytes += bytes;
                buf
            })
            .collect();

        let plans: Vec<Option<PlanBuffers>> = assets.plans.floors.iter().map(|plan| PlanBuffers::upload(gpu, plan)).collect();
        let plan_shell = PlanBuffers::upload(gpu, &assets.plans.shell);
        let plan_bytes = assets.plans.floors.iter().chain([&assets.plans.shell]).map(|p| p.gpu_bytes() as u64).sum();
        let plan_buffers = 3 * (plans.iter().flatten().count() + usize::from(plan_shell.is_some()));

        let stats = UploadStats {
            meshes: chunks.len(),
            vertex_bytes: vertex_sizes.iter().sum(),
            index_bytes: index_sizes.iter().sum(),
            instance_bytes,
            plan_bytes,
            buffers: vertex_pages.len() + index_pages.len() + prop_instances.len() + outdoor_prop_instances.len() + plan_buffers,
        };
        Ok(Self {
            vertex_pages,
            index_pages,
            meshes: slots,
            prop_meshes,
            prop_instances,
            outdoor_prop_meshes,
            outdoor_prop_instances,
            plans,
            plan_shell,
            stats,
        })
    }

    pub fn stats(&self) -> UploadStats {
        self.stats
    }
}

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn write_floats(dst: &mut [u8], values: &[f32]) {
    for (chunk, &v) in dst.chunks_exact_mut(4).zip(values) {
        chunk.copy_from_slice(&v.to_le_bytes());
    }
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages, dynamic: bool, size: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: NonZeroU64::new(size) },
        count: None,
    }
}

fn whole(buffer: &wgpu::Buffer, size: u64) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: NonZeroU64::new(size) })
}

const MESH_ATTRIBUTES: [wgpu::VertexAttribute; 4] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Snorm16x4, offset: VERTEX_OFFSETS[0] as u64, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Snorm8x4, offset: VERTEX_OFFSETS[1] as u64, shader_location: 1 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: VERTEX_OFFSETS[2] as u64, shader_location: 2 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint16x2, offset: VERTEX_OFFSETS[3] as u64, shader_location: 3 },
];
const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 2] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 4 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 5 },
];
const ROUTE_ATTRIBUTES: [wgpu::VertexAttribute; 4] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 24, shader_location: 2 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 28, shader_location: 3 },
];
const PLAN_FILL_ATTRIBUTES: [wgpu::VertexAttribute; 2] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint16x2, offset: 8, shader_location: 1 },
];
const PLAN_SEGMENT_ATTRIBUTES: [wgpu::VertexAttribute; 2] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint16x2, offset: 16, shader_location: 1 },
];
const PLAN_FILL_LAYOUT: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout { array_stride: PLAN_VERTEX_STRIDE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &PLAN_FILL_ATTRIBUTES };
/// One segment per instance: the six corners of its quad are vertex indices, with no vertex buffer.
const PLAN_SEGMENT_LAYOUT: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout { array_stride: PLAN_SEGMENT_STRIDE as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &PLAN_SEGMENT_ATTRIBUTES };
const MESH_LAYOUT: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout { array_stride: VERTEX_STRIDE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &MESH_ATTRIBUTES };
const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout { array_stride: INSTANCE_STRIDE as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &INSTANCE_ATTRIBUTES };
const ROUTE_LAYOUT: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout { array_stride: RIBBON_VERTEX_STRIDE as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &ROUTE_ATTRIBUTES };

/// How a pipeline treats depth: `(compare, write, constant bias, slope bias)`.
type Depth = (wgpu::CompareFunction, bool, i32, f32);

struct PipelineSpec<'a> {
    label: &'a str,
    layout: &'a wgpu::PipelineLayout,
    module: &'a wgpu::ShaderModule,
    vertex: &'a str,
    /// `(entry point, blend, colour write mask)`.
    fragment: (&'a str, Option<wgpu::BlendState>, wgpu::ColorWrites),
    buffers: &'a [wgpu::VertexBufferLayout<'a>],
    depth: Depth,
    cull: Option<wgpu::Face>,
    samples: u32,
    format: wgpu::TextureFormat,
    cache: Option<&'a wgpu::PipelineCache>,
}

fn pipeline(device: &wgpu::Device, spec: &PipelineSpec<'_>) -> wgpu::RenderPipeline {
    let (compare, write, constant, slope_scale) = spec.depth;
    let (entry, blend, write_mask) = spec.fragment;
    let targets = [Some(wgpu::ColorTargetState { format: spec.format, blend, write_mask })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(spec.layout),
        vertex: wgpu::VertexState {
            module: spec.module,
            entry_point: Some(spec.vertex),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: spec.buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: spec.cull,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(write),
            depth_compare: Some(compare),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState { constant, slope_scale, clamp: 0.0 },
        }),
        multisample: wgpu::MultisampleState { count: spec.samples, mask: !0, alpha_to_coverage_enabled: false },
        fragment: Some(wgpu::FragmentState {
            module: spec.module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: spec.cache,
    })
}

impl Renderer {
    /// Compiles the shaders and builds every pipeline for colour targets of
    /// `format`: `Rgba8UnormSrgb` offscreen, whatever the swapchain speaks on
    /// a surface (`Bgra8UnormSrgb` on a `CAMetalLayer`). The shaders output
    /// linear light; a target without an sRGB encoding gets it from the shader.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, options: RendererOptions) -> Self {
        Self::new_with_cache(gpu, format, options, None)
    }

    /// As [`Self::new`], optionally seeding and populating `cache` across every
    /// compiled render pipeline (safe API; callers on Vulkan create the cache
    /// outside `knz-render` so this crate keeps `#![forbid(unsafe_code)]`).
    pub fn new_with_cache(gpu: &Gpu, format: wgpu::TextureFormat, options: RendererOptions, cache: Option<&wgpu::PipelineCache>) -> Self {
        let device = &gpu.device;
        let both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let align = u64::from(gpu.limits.min_uniform_buffer_offset_alignment).max(256);
        let globals_stride = GLOBALS_BYTES.next_multiple_of(align);
        // 2-slot aligned Globals uniform buffer: slot 0 = main pass, slot 1 = PiP pass
        // (separate static bind groups avoid wgpu-core's per-call dynamic-offset Vec alloc).
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("knz globals"),
            entries: &[uniform_entry(0, both, false, GLOBALS_BYTES)],
        });
        let draw_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("knz draw"), entries: &[uniform_entry(0, both, true, DRAW_BYTES)] });
        let inks_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("knz plan inks"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX, false, INKS_BYTES)],
        });
        let pip_quad_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("knz pip quad"),
            entries: &[
                uniform_entry(0, both, false, PIP_QUAD_BYTES),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: groups, immediate_size: 0 })
        };
        let mesh_layout = layout("knz mesh", &[Some(&globals_layout), Some(&draw_layout)]);
        let overlay_layout = layout("knz overlay", &[Some(&globals_layout)]);
        let plan_layout = layout("knz plan", &[Some(&globals_layout), Some(&draw_layout), Some(&inks_layout)]);
        let pip_quad_pipe_layout = layout("knz pip quad", &[Some(&pip_quad_layout)]);

        let module = |label, source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) })
        };
        let (mesh, overlay, plan, pip_mod) =
            (module("mesh.wgsl", MESH_WGSL), module("overlay.wgsl", OVERLAY_WGSL), module("plan.wgsl", PLAN_WGSL), module("pip.wgsl", PIP_WGSL));

        use wgpu::CompareFunction::{Always, Equal, Greater, Less, LessEqual};
        let samples = options.sample_count.max(1);
        let alpha = Some(wgpu::BlendState::ALPHA_BLENDING);
        let all = wgpu::ColorWrites::ALL;
        let (mesh_buffers, prop_buffers) = ([MESH_LAYOUT], [MESH_LAYOUT, INSTANCE_LAYOUT]);
        let lit =
            |label, vertex, fragment: (&str, Option<wgpu::BlendState>, wgpu::ColorWrites), buffers: &[wgpu::VertexBufferLayout<'_>], depth: Depth, cull| {
                pipeline(device, &PipelineSpec { label, layout: &mesh_layout, module: &mesh, vertex, fragment, buffers, depth, cull, samples, format, cache })
            };
        let over = |label, vertex, fragment: (&str, Option<wgpu::BlendState>, wgpu::ColorWrites), buffers: &[wgpu::VertexBufferLayout<'_>], depth: Depth| {
            pipeline(
                device,
                &PipelineSpec { label, layout: &overlay_layout, module: &overlay, vertex, fragment, buffers, depth, cull: None, samples, format, cache },
            )
        };
        let flat = |label, vertex, fragment: (&str, Option<wgpu::BlendState>, wgpu::ColorWrites), buffers: &[wgpu::VertexBufferLayout<'_>], depth: Depth| {
            pipeline(device, &PipelineSpec { label, layout: &plan_layout, module: &plan, vertex, fragment, buffers, depth, cull: None, samples, format, cache })
        };
        let pipelines = Pipelines {
            // 0. The 2D plan, in place of the massing of its storeys: fills, then outlines.
            plan_fill: flat("knz plan fill", "vs_plan_fill", ("fs_plan", None, all), &[PLAN_FILL_LAYOUT], (Always, true, 0, 0.0)),
            plan_segment: flat("knz plan segment", "vs_plan_segment", ("fs_plan", None, all), &[PLAN_SEGMENT_LAYOUT], (Always, true, 0, 0.0)),
            // 0b. Mid-tilt cross-fade: depth prepass (`Less`, `order * 2 mm` lift) then single-blend
            //     `Equal` colour pass so overlapping IMDF layers blend at most once per pixel.
            plan_fill_prepass: flat(
                "knz plan fill prepass",
                "vs_plan_fill",
                ("fs_plan_depth_only", None, wgpu::ColorWrites::empty()),
                &[PLAN_FILL_LAYOUT],
                (Less, true, 0, 0.0),
            ),
            plan_segment_prepass: flat(
                "knz plan segment prepass",
                "vs_plan_segment",
                ("fs_plan_depth_only", None, wgpu::ColorWrites::empty()),
                &[PLAN_SEGMENT_LAYOUT],
                (Less, true, 0, 0.0),
            ),
            plan_fill_blend: flat("knz plan fill blend", "vs_plan_fill", ("fs_plan", alpha, all), &[PLAN_FILL_LAYOUT], (Equal, false, 0, 0.0)),
            plan_segment_blend: flat("knz plan segment blend", "vs_plan_segment", ("fs_plan", alpha, all), &[PLAN_SEGMENT_LAYOUT], (Equal, false, 0, 0.0)),
            // 1. Opaque massing (`fs_lit` stays 100% free of `discard` for TBDR Early-Z HSR).
            opaque: lit("knz opaque", "vs_mesh", ("fs_lit", None, all), &mesh_buffers, (Less, true, 0, 0.0), None),
            // 1b. Upward-leaving cutaway connectors clipped at head height (`+1.8 m`) via `fs_lit_clip`.
            opaque_clipped: lit("knz opaque clipped", "vs_mesh", ("fs_lit_clip", None, all), &mesh_buffers, (Less, true, 0, 0.0), None),
            // 1c. Pre-warmed PiP cutaway massing (`fs_lit_pip` camera-side upper-slab cutback).
            opaque_pip: lit("knz opaque pip", "vs_mesh", ("fs_lit_pip", None, all), &mesh_buffers, (Less, true, 0, 0.0), None),
            // 4. Instanced props: opaque (indoor + settled outdoor) and alpha-blended (dark lamp glow pools + mid-tilt outdoor fade).
            props: lit("knz props", "vs_prop", ("fs_lit", None, all), &prop_buffers, (Less, true, 0, 0.0), None),
            props_blend: lit("knz props blend", "vs_prop", ("fs_lit", alpha, all), &prop_buffers, (LessEqual, false, -1, -0.5), None),
            // 2. Ghost: depth prepass, then equal-depth blend, so a ghosted
            //    floor is one translucent layer however many walls overlap.
            ghost_prepass: lit("knz ghost prepass", "vs_mesh", ("fs_depth_only", None, wgpu::ColorWrites::empty()), &mesh_buffers, (Less, true, 0, 0.0), None),
            landing_ghost_prepass: lit(
                "knz landing ghost prepass",
                "vs_mesh",
                ("fs_depth_portal", None, wgpu::ColorWrites::empty()),
                &mesh_buffers,
                (Less, true, 0, 0.0),
                None,
            ),
            ghost_color: lit("knz ghost colour", "vs_mesh", ("fs_lit", alpha, all), &mesh_buffers, (Equal, false, 0, 0.0), None),
            glass: lit("knz glass", "vs_mesh", ("fs_lit", alpha, all), &mesh_buffers, (Less, false, 0, 0.0), None),
            // 2b. Rising LOD1 surrounding & host-crown buildings: back-face culled (`Face::Back`),
            //     matching unbiased `(0, 0.0)` depth on `Less` prepass and `Equal` colour blend so
            //     overlapping towers never double-blend.
            building_prepass: lit(
                "knz building prepass",
                "vs_building",
                ("fs_depth_only", None, wgpu::ColorWrites::empty()),
                &mesh_buffers,
                (Less, true, 0, 0.0),
                Some(wgpu::Face::Back),
            ),
            building_color: lit(
                "knz building colour",
                "vs_building",
                ("fs_building", alpha, all),
                &mesh_buffers,
                (Equal, false, 0, 0.0),
                Some(wgpu::Face::Back),
            ),
            // 3. Route ribbon: where it is hidden (depth Greater) as a tint,
            //    then where it is in view, biased towards the camera.
            // 3a. Single floor: the stretches on other storeys as a faint tint, under everything after it.
            route_offfloor: over("knz route off-floor", "vs_route", ("fs_route_offfloor", alpha, all), &[ROUTE_LAYOUT], (Always, false, 0, 0.0)),
            route_xray: over("knz route x-ray", "vs_route", ("fs_route_xray", alpha, all), &[ROUTE_LAYOUT], (Greater, false, 0, 0.0)),
            route_visible: over("knz route", "vs_route", ("fs_route_visible", None, all), &[ROUTE_LAYOUT], (LessEqual, true, -2, -1.0)),
            // 3b. The traveller's accuracy halo: a soft disc on the floor, under the ribbon, from no vertex buffer.
            halo: over("knz halo", "vs_halo", ("fs_halo", alpha, all), &[], (LessEqual, false, -2, -1.0)),
            // 5. Pre-warmed Pass 2 SDF rounded-rect PiP composite quad.
            pip_quad: pipeline(
                device,
                &PipelineSpec {
                    label: "knz pip quad",
                    layout: &pip_quad_pipe_layout,
                    module: &pip_mod,
                    vertex: "vs_pip_quad",
                    fragment: ("fs_pip_quad", alpha, all),
                    buffers: &[],
                    depth: (Always, false, 0, 0.0),
                    cull: None,
                    samples,
                    format,
                    cache,
                },
            ),
        };

        let uniform = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = uniform("knz globals", globals_stride * 2);
        let globals_bind_main = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz globals main"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: whole(&globals, GLOBALS_BYTES) }],
        });
        let globals_bind_pip = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz globals pip"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &globals, offset: globals_stride, size: NonZeroU64::new(GLOBALS_BYTES) }),
            }],
        });
        let inks = uniform("knz plan inks", INKS_BYTES);
        let inks_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz plan inks"),
            layout: &inks_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: whole(&inks, INKS_BYTES) }],
        });
        let pip_quad_buf = uniform("knz pip quad", PIP_QUAD_BYTES);
        let pip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("knz pip sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let draw_capacity = 256;
        let (draws, draws_bind) = Self::draw_buffer(device, &draw_layout, draw_capacity);

        Self {
            options,
            format,
            pipelines,
            draw_layout,
            globals_stride,
            globals,
            globals_bind_main,
            globals_bind_pip,
            inks,
            inks_bind,
            last_inks: None,
            draws,
            draws_bind,
            draw_capacity,
            pip_quad_layout,
            pip_quad_buf,
            pip_sampler,
            pip_target: None,
            last_pip_key: None,
            last_pip_render_time_s: -1.0,
            pip_has_rendered: false,
            vertex_pages: Vec::new(),
            index_pages: Vec::new(),
            meshes: Vec::new(),
            prop_meshes: Vec::new(),
            prop_instances: Vec::new(),
            outdoor_prop_meshes: Vec::new(),
            outdoor_prop_instances: Vec::new(),
            plans: Vec::new(),
            plan_shell: None,
            world: world::WorldBuffers::default(),
            rail: Default::default(),
            route_main: None,
            route_pip: None,
            halo: false,
            upload: UploadStats::default(),
            scratch: Vec::with_capacity(64 * DRAW_SLOT as usize),
            plan_draws: Vec::with_capacity(8),
        }
    }

    pub fn options(&self) -> RendererOptions {
        self.options
    }

    /// The colour format every target of this renderer has.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn upload_stats(&self) -> UploadStats {
        self.upload
    }

    fn draw_buffer(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, slots: u64) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("knz draws"),
            size: slots * DRAW_SLOT,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz draws"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buffer, offset: 0, size: NonZeroU64::new(DRAW_BYTES) }),
            }],
        });
        (buffer, bind)
    }

    /// Uploads a station's meshes, prop catalog and instance batches,
    /// replacing whatever was uploaded before. For assets that kept their
    /// geometry; see [`upload_streamed`](Self::upload_streamed) for those that did not.
    ///
    /// # Panics
    /// If the assets were built without their geometry: their meshes would
    /// upload as zeros and draw nothing.
    pub fn upload(&mut self, gpu: &Gpu, assets: &SceneAssets) -> UploadStats {
        assert!(assets.meshes.iter().all(|m| m.has_geometry() || m.vertex_count() == 0), "assets without their geometry upload with `upload_streamed`");
        let uploaded: Result<MeshUpload, std::convert::Infallible> = MeshUpload::stream(gpu, assets, |sink| {
            sink(0, &assets.meshes);
            Ok(())
        });
        match uploaded {
            Ok(meshes) => self.install(meshes),
            Err(never) => match never {},
        }
    }

    /// [`upload`](Self::upload) for assets whose chunks arrive in batches;
    /// see [`MeshUpload::stream`].
    pub fn upload_streamed<E>(
        &mut self,
        gpu: &Gpu,
        assets: &SceneAssets,
        geometry: impl FnOnce(&mut dyn FnMut(u32, &[MeshChunk])) -> Result<(), E>,
    ) -> Result<UploadStats, E> {
        Ok(self.install(MeshUpload::stream(gpu, assets, geometry)?))
    }

    /// Draws `meshes` from now on, in place of whatever was uploaded before.
    /// They must be on this renderer's device.
    pub fn install(&mut self, meshes: MeshUpload) -> UploadStats {
        let MeshUpload {
            vertex_pages,
            index_pages,
            meshes,
            prop_meshes,
            prop_instances,
            outdoor_prop_meshes,
            outdoor_prop_instances,
            plans,
            plan_shell,
            stats,
        } = meshes;
        self.vertex_pages = vertex_pages.into_iter().map(Some).collect();
        self.index_pages = index_pages.into_iter().map(Some).collect();
        self.meshes = meshes.into_iter().map(Some).collect();
        (self.prop_meshes, self.prop_instances) = (prop_meshes, prop_instances);
        (self.outdoor_prop_meshes, self.outdoor_prop_instances) = (outdoor_prop_meshes, outdoor_prop_instances);
        let has_uploaded_plans = plans.iter().any(Option::is_some) || plan_shell.is_some();
        if has_uploaded_plans || (self.plans.is_empty() && self.plan_shell.is_none()) {
            (self.plans, self.plan_shell) = (plans, plan_shell);
        }
        self.upload = stats;
        self.route_main = None;
        self.route_pip = None;
        self.last_pip_key = None;
        self.pip_has_rendered = false;
        stats
    }

    /// Installs an already-uploaded storey 2D plan independently of 3D meshes.
    pub fn install_plan_upload(&mut self, floor: usize, upload: PlanUpload) {
        if self.plans.len() <= floor {
            self.plans.resize_with(floor + 1, || None);
        }
        let had = self.plans[floor].take();
        if let Some(old) = had {
            self.upload.plan_bytes = self.upload.plan_bytes.saturating_sub(old.bytes);
            self.upload.buffers = self.upload.buffers.saturating_sub(3);
        }
        self.upload.plan_bytes += upload.buffers.bytes;
        self.upload.buffers += 3;
        self.plans[floor] = Some(upload.buffers);
    }

    /// Installs an already-uploaded station shell 2D plan independently of 3D meshes.
    pub fn install_plan_shell_upload(&mut self, upload: PlanUpload) {
        if let Some(old) = self.plan_shell.take() {
            self.upload.plan_bytes = self.upload.plan_bytes.saturating_sub(old.bytes);
            self.upload.buffers = self.upload.buffers.saturating_sub(3);
        }
        self.upload.plan_bytes += upload.buffers.bytes;
        self.upload.buffers += 3;
        self.plan_shell = Some(upload.buffers);
    }

    /// Uploads and installs storey `floor`'s 2D plan by value, dropping its CPU
    /// vectors immediately on return.
    pub fn install_plan(&mut self, gpu: &Gpu, floor: usize, plan: FloorPlan) -> bool {
        match PlanUpload::from_plan(gpu, plan) {
            Some(upload) => {
                self.install_plan_upload(floor, upload);
                true
            }
            None => false,
        }
    }

    /// Uploads and installs the station shell 2D plan by value, dropping its CPU
    /// vectors immediately on return.
    pub fn install_plan_shell(&mut self, gpu: &Gpu, shell: FloorPlan) -> bool {
        match PlanUpload::from_plan(gpu, shell) {
            Some(upload) => {
                self.install_plan_shell_upload(upload);
                true
            }
            None => false,
        }
    }

    pub fn has_plan(&self, floor: usize) -> bool {
        self.plans.get(floor).and_then(Option::as_ref).is_some()
    }

    pub fn has_plan_shell(&self) -> bool {
        self.plan_shell.is_some()
    }

    pub fn has_any_plan(&self) -> bool {
        self.plan_shell.is_some() || self.plans.iter().any(Option::is_some)
    }

    /// Bitmask of storeys (`i < 32`) whose 2D plan buffers are resident on the GPU.
    pub fn plans_gpu_mask(&self) -> u32 {
        let mut mask = 0u32;
        for (i, slot) in self.plans.iter().take(32).enumerate() {
            if slot.is_some() {
                mask |= 1u32 << i;
            }
        }
        mask
    }

    /// Installs one Stage 2 mesh batch (a floor, circulation, or context) at
    /// mesh index `first_mesh` without disturbing already-uploaded plans or
    /// other floors.
    pub fn install_mesh_batch(&mut self, first_mesh: u32, batch: MeshBatchUpload) -> InstalledPages {
        let v_start = self.vertex_pages.len();
        let i_start = self.index_pages.len();
        let count = batch.slots.len();
        let buf_added = batch.vertex_pages.len() + batch.index_pages.len();
        self.vertex_pages.extend(batch.vertex_pages.into_iter().map(Some));
        self.index_pages.extend(batch.index_pages.into_iter().map(Some));
        let end = first_mesh as usize + count;
        if self.meshes.len() < end {
            self.meshes.resize(end, None);
        }
        for (k, mut slot) in batch.slots.into_iter().enumerate() {
            slot.vertex_page += v_start;
            slot.index_page += i_start;
            self.meshes[first_mesh as usize + k] = Some(slot);
        }
        self.upload.meshes += count;
        self.upload.vertex_bytes += batch.vertex_bytes;
        self.upload.index_bytes += batch.index_bytes;
        self.upload.buffers += buf_added;
        self.last_pip_key = None;
        InstalledPages {
            vertex_pages: v_start..self.vertex_pages.len(),
            index_pages: i_start..self.index_pages.len(),
            mesh_range: first_mesh..end as u32,
            vertex_bytes: batch.vertex_bytes,
            index_bytes: batch.index_bytes,
        }
    }

    /// Release station pages before another upload. Device-wide pipelines, uniform
    /// buffers and the surface's attachments stay live, ready to draw an empty frame.
    pub fn unmount_station(&mut self) {
        self.release_offscreen();
        self.route_main = None;
        self.halo = false;
        self.plans.clear();
        self.plan_shell = None;
        for page in self.vertex_pages.drain(..).chain(self.index_pages.drain(..)).flatten() {
            page.destroy();
        }
        for instances in self.prop_instances.drain(..).chain(self.outdoor_prop_instances.drain(..)) {
            instances.destroy();
        }
        self.meshes.clear();
        self.prop_meshes.clear();
        self.outdoor_prop_meshes.clear();
        self.upload = UploadStats::default();
    }

    /// Releases offscreen PiP render targets and shrinks oversized transient
    /// scratch allocations while keeping uploaded station meshes and 2D plans
    /// resident for instant foreground resume. Returns `true` if any offscreen
    /// GPU target or PiP route buffer was freed.
    pub fn release_offscreen(&mut self) -> bool {
        let freed = self.pip_target.is_some() || self.route_pip.is_some();
        self.pip_target = None;
        self.route_pip = None;
        self.pip_has_rendered = false;
        self.last_pip_key = None;
        self.last_pip_render_time_s = -1.0;
        self.scratch.clear();
        const BASE_SCRATCH: usize = 64 * DRAW_SLOT as usize;
        if self.scratch.capacity() > BASE_SCRATCH {
            self.scratch.shrink_to(BASE_SCRATCH);
        }
        self.plan_draws.clear();
        if self.plan_draws.capacity() > 32 {
            self.plan_draws.shrink_to(32);
        }
        freed
    }

    /// Evicts a single floor's GPU vertex/index buffers (low-RAM / iOS Safari LRU cap).
    pub fn evict_pages(&mut self, installed: InstalledPages) {
        let mut freed_bufs = 0usize;
        for p in installed.vertex_pages {
            if let Some(buf) = self.vertex_pages.get_mut(p).and_then(Option::take) {
                buf.destroy();
                freed_bufs += 1;
            }
        }
        for p in installed.index_pages {
            if let Some(buf) = self.index_pages.get_mut(p).and_then(Option::take) {
                buf.destroy();
                freed_bufs += 1;
            }
        }
        let mut freed_meshes = 0usize;
        for idx in installed.mesh_range {
            if self.meshes.get_mut(idx as usize).and_then(Option::take).is_some() {
                freed_meshes += 1;
            }
        }
        self.upload.meshes = self.upload.meshes.saturating_sub(freed_meshes);
        self.upload.vertex_bytes = self.upload.vertex_bytes.saturating_sub(installed.vertex_bytes);
        self.upload.index_bytes = self.upload.index_bytes.saturating_sub(installed.index_bytes);
        self.upload.buffers = self.upload.buffers.saturating_sub(freed_bufs);
        self.last_pip_key = None;
    }

    /// Installs Stage 2 instanced props (indoor and outdoor) independently of floor mesh uploads.
    pub fn install_props(&mut self, props: PropsUpload) {
        let v_start = self.vertex_pages.len();
        let i_start = self.index_pages.len();
        let buf_added = props.vertex_pages.len() + props.index_pages.len() + props.prop_instances.len() + props.outdoor_prop_instances.len();
        self.vertex_pages.extend(props.vertex_pages.into_iter().map(Some));
        self.index_pages.extend(props.index_pages.into_iter().map(Some));
        let rebase = |items: Vec<(MeshSlot, Mat4)>| -> Vec<(MeshSlot, Mat4)> {
            items
                .into_iter()
                .map(|(mut slot, model)| {
                    slot.vertex_page += v_start;
                    slot.index_page += i_start;
                    (slot, model)
                })
                .collect()
        };
        self.prop_meshes = rebase(props.prop_meshes);
        self.prop_instances = props.prop_instances;
        self.outdoor_prop_meshes = rebase(props.outdoor_prop_meshes);
        self.outdoor_prop_instances = props.outdoor_prop_instances;
        self.upload.meshes += self.prop_meshes.len() + self.outdoor_prop_meshes.len();
        self.upload.vertex_bytes += props.vertex_bytes;
        self.upload.index_bytes += props.index_bytes;
        self.upload.instance_bytes += props.instance_bytes;
        self.upload.buffers += buf_added;
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn encode_globals(
        out: &mut Vec<u8>,
        format: wgpu::TextureFormat,
        camera: &knz_scene::CameraSnapshot,
        light: &knz_scene::theme::LightRig,
        clear_color: [f32; 4],
        dark_remap: f32,
        explode: f32,
        time_s: f32,
        plan_ink: f32,
        clip_y: f32,
        highlight: Option<knz_scene::scene::Highlight>,
        route_frame: Option<&RouteFrame>,
        halo_frame: Option<knz_scene::HaloFrame>,
        cut_plane: [f32; 4],
        cut_origin: [f32; 4],
        haze_box: [f32; 4],
        haze_params: [f32; 4],
        bldg_protect_box: [f32; 4],
        bldg_protect_params: [f32; 4],
        bldg_corridor: [f32; 4],
        landing_portal: [f32; 4],
        landing_params: [f32; 4],
    ) -> bool {
        let sun = light.sun_direction();
        let eye = camera.eye;
        let v3 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let scheme = dark_remap.clamp(0.0, 1.0);
        let (route, done, casing, chevron_speed, pins, rim) = match route_frame {
            Some(r) => {
                let width_m = screen_clamped_width_m(r.mesh.width_m, camera.metres_per_point());
                let half_width_m = width_m * 0.5;
                let chevron_spacing_m = (width_m * RIBBON_CHEVRON_RATIO).max(0.5);
                (
                    v3(r.color, r.xray_alpha),
                    v3(r.done_color, r.progress_m),
                    v3(r.casing_color, chevron_spacing_m),
                    r.mesh.chevron_speed_mps,
                    [v3(r.origin_color, half_width_m), v3(r.destination_color, scheme)],
                    v3(r.rim_color, SLAB_THICKNESS_M),
                )
            }
            // The slab thickness is the massing's, route or not.
            None => ([0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, 1.0], 0.0, [[0.0; 4], [0.0, 0.0, 0.0, scheme]], [0.0, 0.0, 0.0, SLAB_THICKNESS_M]),
        };
        let cue = route_frame.filter(|r| r.cue_along_m >= 0.0).map_or([-1.0, 0.0], |r| {
            let width_m = screen_clamped_width_m(r.mesh.width_m, camera.metres_per_point());
            [r.cue_along_m, width_m * ARROWHEAD_WIDTHS]
        });
        let cut_cue = route_frame.filter(|r| r.upward_cut_along_m >= 0.0).map_or([-1.0, 0.0], |r| {
            let width_m = screen_clamped_width_m(r.mesh.width_m, camera.metres_per_point());
            let len = (width_m * ARROWHEAD_WIDTHS).min(r.upward_cut_along_m);
            [(r.upward_cut_along_m - len).max(0.0), len]
        });
        let clip_y = if clip_y.is_finite() { clip_y } else { 1.0e6 };
        let halo = halo_frame.filter(|h| h.alpha > 0.0 && h.radius_m > 0.0);
        let has_halo = halo.is_some();
        let (halo_at, halo_tint) = halo.map_or(([0.0; 4], [0.0; 4]), |h| ([h.center.x, h.center.y, h.center.z, h.radius_m], v3(h.color, h.alpha.min(1.0))));
        let highlight = highlight.map_or([0.0; 4], |h| v3(h.color, h.strength));
        let backdrop = clear_color;
        let shader_encodes = if format.is_srgb() { 0.0 } else { 1.0 };

        let start = out.len();
        floats(out, &camera.view_proj.0);
        for block in [
            [sun.x, sun.y, sun.z, light.ambient],
            v3(light.sky_color, light.sun),
            v3(light.ground_color, light.back),
            [eye.x, eye.y, eye.z, explode],
            highlight,
            [backdrop[0], backdrop[1], backdrop[2], shader_encodes],
            route,
            done,
            casing,
            [chevron_speed, time_s, plan_ink, clip_y],
            pins[0],
            pins[1],
            rim,
            [cue[0], cue[1], cut_cue[0], cut_cue[1]],
            halo_at,
            halo_tint,
            cut_plane,
            cut_origin,
            haze_box,
            haze_params,
            bldg_protect_box,
            bldg_protect_params,
            bldg_corridor,
            landing_portal,
            landing_params,
        ] {
            floats(out, &block);
        }
        debug_assert_eq!((out.len() - start) as u64, GLOBALS_BYTES);
        has_halo
    }

    fn write_globals(&mut self, gpu: &Gpu, frame: &FrameSnapshot, include_pip: bool) -> bool {
        self.scratch.clear();
        self.halo = Self::encode_globals(
            &mut self.scratch,
            self.format,
            &frame.camera,
            &frame.light,
            frame.clear_color,
            frame.dark_remap,
            frame.explode,
            frame.time_s,
            frame.plan_ink,
            frame.clip_y,
            frame.highlight,
            frame.route.as_ref(),
            frame.halo,
            [0.0, 0.0, 0.0, 1.0e6],
            [0.0; 4],
            frame.haze_box,
            [frame.haze_outer_half[0], frame.haze_outer_half[1], OUTDOOR_HAZE_INNER_RATIO, frame.building_rise.clamp(0.0, 1.0)],
            frame.bldg_protect_box,
            frame.bldg_protect_params,
            frame.bldg_corridor,
            [frame.landing.landing_xz[0], frame.landing.landing_xz[1], frame.landing.inner_radius_m, frame.landing.outer_radius_m],
            [frame.landing.strength, frame.landing.xray_window_dip, frame.landing.continuation_start_m, frame.landing.continuation_end_m],
        );
        let mut pip_halo = false;
        if include_pip {
            self.scratch.resize(self.globals_stride as usize, 0);
            pip_halo = Self::encode_globals(
                &mut self.scratch,
                self.format,
                &frame.pip.camera,
                &frame.light,
                frame.clear_color,
                frame.dark_remap,
                1.0,
                0.0, // Frozen chevrons inside the cutaway PiP.
                0.0,
                1.0e6,
                None,
                frame.pip.route.as_ref(),
                frame.pip.halo,
                frame.pip.cut_plane,
                frame.pip.cut_origin,
                [0.0; 4],
                [0.0; 4],
                [0.0, 0.0, -1.0, -1.0],
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
                [0.0, 0.0, -1.0, -1.0],
            );
        }
        gpu.queue.write_buffer(&self.globals, 0, &self.scratch);
        pip_halo
    }

    #[inline(never)]
    fn write_pip_quad(&self, gpu: &Gpu, frame: &FrameSnapshot) {
        let [x0, y0, x1, y1] = frame.pip.rect_pt;
        let w = (x1 - x0).max(1.0);
        let h = (y1 - y0).max(1.0);
        let [vp_w, vp_h] = frame.pip.viewport_pt;
        let scheme = frame.dark_remap.clamp(0.0, 1.0);
        let shader_encodes = if self.format.is_srgb() { 0.0 } else { 1.0 };
        let border = if scheme > 0.5 { [0.85, 0.89, 0.94, 0.24] } else { [0.08, 0.10, 0.14, 0.22] };
        let mut bytes = [0u8; PIP_QUAD_BYTES as usize];
        write_floats(&mut bytes[0..16], &[x0, y0, w, h]);
        write_floats(&mut bytes[16..32], &[vp_w.max(1.0), vp_h.max(1.0), frame.pip.corner_radius_pt.max(0.0), scheme]);
        write_floats(&mut bytes[32..48], &[10.0, 1.0, shader_encodes, 3.0]);
        write_floats(&mut bytes[48..64], &border);
        gpu.queue.write_buffer(&self.pip_quad_buf, 0, &bytes);
    }

    #[inline(never)]
    fn sync_route_slot(gpu: &Gpu, slot: &mut Option<RouteBuffers>, route: Option<&RouteFrame>, vlabel: &str, ilabel: &str) {
        let Some(route) = route else {
            *slot = None;
            return;
        };
        if route.mesh.indices.is_empty() {
            *slot = None;
            return;
        }
        if slot.as_ref().and_then(|r| r.mesh.as_ref()).is_some_and(|mesh| std::sync::Arc::ptr_eq(mesh, &route.mesh)) {
            return;
        }
        let (vertices, indices) = (RibbonVertex::as_bytes(&route.mesh.vertices), route.mesh.index_bytes());
        // Reuse the buffers while the new ribbon fits: it is rebuilt on every explode step.
        let fits = slot.as_ref().is_some_and(|r| r.vertices.size() >= vertices.len() as u64 && r.indices.size() >= indices.len() as u64);
        if !fits {
            let buffer = |label, bytes: usize, usage| {
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: (bytes as u64 * 3 / 2).next_multiple_of(4).max(64),
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            *slot = Some(RouteBuffers {
                mesh: None,
                vertices: buffer(vlabel, vertices.len(), wgpu::BufferUsages::VERTEX),
                indices: buffer(ilabel, indices.len(), wgpu::BufferUsages::INDEX),
                index_count: 0,
                on_floor_end: 0,
            });
        }
        let buffers = slot.as_mut().expect("route buffers");
        gpu.queue.write_buffer(&buffers.vertices, 0, vertices);
        gpu.queue.write_buffer(&buffers.indices, 0, indices);
        buffers.mesh = Some(route.mesh.clone());
        buffers.index_count = route.mesh.indices.len() as u32;
        buffers.on_floor_end = route.mesh.on_floor_end.min(buffers.index_count);
    }

    /// Renders one frame into `target`. The work is submitted, not awaited:
    /// call [`Gpu::wait_idle`] or read the target back to block on it.
    pub fn render(&mut self, gpu: &Gpu, frame: &FrameSnapshot, target: &Attachments) -> FrameStats {
        debug_assert_eq!(target.format, self.format, "the target was not made for this renderer");
        self.render_into(gpu, frame, &FrameTarget { color: &target.color_view, samples: &target.samples })
    }

    #[inline(never)]
    fn draw_items(&self, pass: &mut wgpu::RenderPass<'_>, items: &[DrawItem], base: usize) -> (u32, u64) {
        let mut bound = usize::MAX;
        let mut draws = 0u32;
        let mut triangles = 0u64;
        for (i, item) in items.iter().enumerate() {
            let Some(mesh) = self.meshes.get(item.mesh as usize).and_then(Option::as_ref) else { continue };
            let (Some(vbuf), Some(ibuf)) =
                (self.vertex_pages.get(mesh.vertex_page).and_then(Option::as_ref), self.index_pages.get(mesh.index_page).and_then(Option::as_ref))
            else {
                continue;
            };
            if bound != item.mesh as usize {
                pass.set_vertex_buffer(0, vbuf.slice(mesh.vertex_offset..mesh.vertex_offset + mesh.vertex_bytes));
                pass.set_index_buffer(ibuf.slice(mesh.index_offset..mesh.index_offset + mesh.index_bytes), wgpu::IndexFormat::Uint16);
                bound = item.mesh as usize;
            }
            let off = [((base + i) as u64 * DRAW_SLOT) as u32];
            pass.set_bind_group(1, &self.draws_bind, &off);
            draw_indexed(pass, item.first_index..item.first_index + item.index_count, 1);
            draws += 1;
            triangles += u64::from(item.index_count / 3);
        }
        (draws, triangles)
    }

    #[inline(never)]
    fn begin_color_depth_pass<'a>(
        encoder: &'a mut wgpu::CommandEncoder,
        label: &'static str,
        color: &'a wgpu::TextureView,
        samples: &'a SampleBuffers,
        clear: wgpu::Color,
    ) -> wgpu::RenderPass<'a> {
        // Resolved samples are never read again: on a tile-based mobile GPU,
        // storing them would copy the whole multisample buffer out of tile memory.
        let (view, resolve_target, store) = match &samples.msaa_view {
            Some(msaa) => (msaa, Some(color), wgpu::StoreOp::Discard),
            None => (color, None, wgpu::StoreOp::Store),
        };
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &samples.depth_view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    #[inline(never)]
    fn draw_route_offfloor(&self, pass: &mut wgpu::RenderPass<'_>, route: &RouteBuffers) -> (u32, u64) {
        let on_floor = route.on_floor_end;
        if on_floor >= route.index_count {
            return (0, 0);
        }
        pass.set_vertex_buffer(0, route.vertices.slice(..));
        pass.set_index_buffer(route.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_pipeline(&self.pipelines.route_offfloor);
        draw_indexed(pass, on_floor..route.index_count, 1);
        (1, u64::from((route.index_count - on_floor) / 3))
    }

    #[inline(never)]
    fn draw_route_on_floor(&self, pass: &mut wgpu::RenderPass<'_>, route: &RouteBuffers) -> (u32, u64) {
        let on_floor = route.on_floor_end;
        if on_floor == 0 {
            return (0, 0);
        }
        let triangles = u64::from(on_floor / 3);
        pass.set_pipeline(&self.pipelines.route_xray);
        draw_indexed(pass, 0..on_floor, 1);
        pass.set_pipeline(&self.pipelines.route_visible);
        draw_indexed(pass, 0..on_floor, 1);
        (2, triangles * 2)
    }

    pub(crate) fn render_into(&mut self, gpu: &Gpu, frame: &FrameSnapshot, target: &FrameTarget<'_>) -> FrameStats {
        // Decide whether the offscreen PiP pass (Pass 1) should run and whether Pass 2 composites it.
        let pip_active = frame.pip.active && frame.pip.ready && frame.pip.target_px[0] > 0 && frame.pip.target_px[1] > 0;
        let mut pip_key_changed = false;
        let mut pip_frozen_skip = false;
        let should_render_pip = if pip_active {
            let [pw, ph] = frame.pip.target_px;
            let sample_count = self.options.sample_count.max(1);
            if !self.pip_target.as_ref().is_some_and(|t| t.fits(pw, ph, self.format, sample_count)) {
                self.pip_target = Some(PipTarget::new(gpu, (pw, ph), self.format, sample_count, &self.pip_quad_layout, &self.pip_quad_buf, &self.pip_sampler));
                self.pip_has_rendered = false;
                self.last_pip_key = None;
            }
            pip_key_changed = self.last_pip_key != Some(frame.pip.cache_key);
            if frame.pip.frozen && self.pip_has_rendered && self.last_pip_key.is_some_and(|prev| prev.transition_index == frame.pip.cache_key.transition_index)
            {
                // Critical thermal tier: keep the static preview snapshot for this transition.
                pip_frozen_skip = true;
                false
            } else {
                let min_interval_s = f64::from(frame.pip.min_redraw_interval_s.max(PIP_MIN_REDRAW_INTERVAL_S));
                let now_s = f64::from(frame.pip.clock_s);
                let elapsed_s =
                    if self.last_pip_render_time_s < 0.0 || now_s < self.last_pip_render_time_s { f64::INFINITY } else { now_s - self.last_pip_render_time_s };
                !self.pip_has_rendered || (pip_key_changed && elapsed_s >= min_interval_s)
            }
        } else {
            false
        };

        let pip_halo = self.write_globals(gpu, frame, should_render_pip);
        Self::sync_route_slot(gpu, &mut self.route_main, frame.route.as_ref(), "knz route vertices", "knz route indices");
        if should_render_pip {
            Self::sync_route_slot(gpu, &mut self.route_pip, frame.pip.route.as_ref(), "knz pip route vertices", "knz pip route indices");
        }
        if pip_active {
            self.write_pip_quad(gpu, frame);
        }

        // Per-draw uniforms: [opaque][opaque_clipped][ghost][glass][buildings_bg][buildings_fg][host_buildings][landing_ghost][landing_active][props][outdoor_props][outdoor_pools][plan][pip...].
        let props_drawable = !self.prop_meshes.is_empty();
        let prop_draws = if props_drawable { frame.props.len() } else { 0 };
        let outdoor_drawable = self.outdoor_prop_meshes.len() > LAMP_GLOW_POOL_SLOT;
        let outdoor_prop_draws = if outdoor_drawable { frame.outdoor_props.len() } else { 0 };
        let dark_lamp_pools =
            if outdoor_drawable && frame.dark_remap > 0.01 { frame.outdoor_props.iter().filter(|d| d.kind == OutdoorPropKind::StreetLamp).count() } else { 0 };
        let lists: [&[DrawItem]; 8] = [
            &frame.opaque,
            &frame.opaque_clipped,
            &frame.ghost,
            &frame.glass,
            &frame.buildings,
            &frame.host_buildings,
            &frame.landing_ghost,
            &frame.landing_active,
        ];
        let has_fg_buildings =
            !frame.buildings.is_empty() && ((frame.bldg_protect_box[2] > 0.0 && frame.bldg_protect_box[3] > 0.0) || frame.bldg_protect_params[3] > 0.0);
        let fg_buildings_slots = if has_fg_buildings { frame.buildings.len() } else { 0 };
        let pip_lists: [&[DrawItem]; 3] = if should_render_pip { [&frame.pip.opaque, &frame.pip.opaque_cutback, &frame.pip.glass] } else { [&[], &[], &[]] };
        // The plans this frame draws that are on the GPU, shell first.
        let plan_alpha = frame.plan.as_ref().map_or(1.0, |p| p.alpha.clamp(0.0, 1.0));
        let plan_lg = frame
            .plan
            .as_ref()
            .and_then(|p| p.landing_ghost)
            .filter(|lg| plan_alpha >= 0.995 && lg.opacity > 0.005 && self.plans.get(lg.floor).and_then(Option::as_ref).is_some());
        let plan_2d_down = plan_lg.is_some_and(|lg| lg.going_down);
        let plan_2d_up = plan_lg.is_some_and(|lg| !lg.going_down);
        self.world.sync(gpu, &frame.world);
        self.plan_draws.clear();
        if let Some(plan) = &frame.plan {
            if plan.draw_shell {
                if let Some(shell) = self.world.plan().or(self.plan_shell.as_ref()) {
                    let (underlay_y, shell_y, shell_hl) =
                        if plan_2d_down { (plan.shell_y - 0.20, plan.shell_y - 0.15, -64.0) } else { (plan.shell_y - UNDERLAY_DROP_M, plan.shell_y, -8.0) };
                    if shell.underlay_indices > 0 || shell.underlay_segments > 0 {
                        self.plan_draws.push(PlanDrawSlot { floor: None, underlay: true, y: underlay_y, highlight: shell_hl, opacity: plan_alpha, role: 0 });
                    }
                    self.plan_draws.push(PlanDrawSlot { floor: None, underlay: false, y: shell_y, highlight: shell_hl, opacity: plan_alpha, role: 0 });
                }
            }
            if let Some(lg) = plan_lg.filter(|lg| lg.going_down) {
                self.plan_draws.push(PlanDrawSlot {
                    floor: Some(lg.floor),
                    underlay: false,
                    y: plan.shell_y - 0.08,
                    highlight: -128.0,
                    opacity: lg.opacity.clamp(0.0, 1.0),
                    role: 2,
                });
            }
            for draw in &plan.floors {
                if self.plans.get(draw.floor).and_then(Option::as_ref).is_some() {
                    let highlight = if draw.highlight_unit == knz_scene::plan::NO_UNIT { -8.0 } else { f32::from(draw.highlight_unit) };
                    let role = if plan_2d_down { 1 } else { 0 };
                    self.plan_draws.push(PlanDrawSlot { floor: Some(draw.floor), underlay: false, y: draw.y, highlight, opacity: plan_alpha, role });
                }
            }
            if let Some(lg) = plan_lg.filter(|lg| !lg.going_down) {
                self.plan_draws.push(PlanDrawSlot {
                    floor: Some(lg.floor),
                    underlay: false,
                    y: plan.shell_y + 0.10,
                    highlight: -128.0,
                    opacity: lg.opacity.clamp(0.0, 1.0),
                    role: 2,
                });
            }
        }
        let main_slots =
            lists.iter().map(|l| l.len()).sum::<usize>() + fg_buildings_slots + prop_draws + outdoor_prop_draws + dark_lamp_pools + self.plan_draws.len();
        let pip_slots = pip_lists.iter().map(|l| l.len()).sum::<usize>();
        let world_base = main_slots + pip_slots;
        if knz_scene::rail::ENABLED {
            self.rail.sync(gpu, &frame.rail);
        }
        let rail_base = world_base + frame.world.meshes.len();
        let slot_count = rail_base + frame.rail.runs.len();
        self.scratch.clear();
        self.scratch.resize(slot_count.max(1) * DRAW_SLOT as usize, 0);
        let mut slot = 0usize;
        let mut write = |scratch: &mut [u8], model: &Mat4, normal: &Mat4, params: [f32; 4]| {
            let at = slot * DRAW_SLOT as usize;
            write_floats(&mut scratch[at..at + 64], &model.0);
            write_floats(&mut scratch[at + 64..at + 128], &normal.0);
            write_floats(&mut scratch[at + 128..at + DRAW_BYTES as usize], &params);
            slot += 1;
        };
        for item in lists[..4].iter().flat_map(|l| l.iter()) {
            let highlight = if item.highlight_feature == NO_HIGHLIGHT { -8.0 } else { item.highlight_feature as f32 };
            write(&mut self.scratch, &item.model, &item.normal_matrix, [item.opacity, recede_param(item.recede, item.rail), highlight, item.slab_y]);
        }
        // Slot A buildings (`draw.params.z = -1.0`): non-foreground solid buildings.
        for item in lists[4] {
            write(&mut self.scratch, &item.model, &item.normal_matrix, [item.opacity, recede_param(item.recede, item.rail), -1.0, item.slab_y]);
        }
        // Slot B buildings (`draw.params.z = 1.0`): foreground sightline-fading buildings.
        if has_fg_buildings {
            for item in lists[4] {
                write(&mut self.scratch, &item.model, &item.normal_matrix, [item.opacity, recede_param(item.recede, item.rail), 1.0, item.slab_y]);
            }
        }
        // Slot B host crowns (`draw.params.y = 1.0`, `draw.params.z = 0.0`).
        for item in lists[5] {
            write(&mut self.scratch, &item.model, &item.normal_matrix, [item.opacity, recede_param(item.recede, item.rail), 0.0, item.slab_y]);
        }
        // Destination-floor landing ghost (`draw.params.y` offset `+4.0`).
        for item in lists[6] {
            write(
                &mut self.scratch,
                &item.model,
                &item.normal_matrix,
                [item.opacity, recede_param(item.recede, item.rail) + PORTAL_OFFSET_DEST, -8.0, item.slab_y],
            );
        }
        // Going-DOWN active-floor soft X-Ray window (`draw.params.y` offset `+8.0`).
        for item in lists[7] {
            let highlight = if item.highlight_feature == NO_HIGHLIGHT { -8.0 } else { item.highlight_feature as f32 };
            write(
                &mut self.scratch,
                &item.model,
                &item.normal_matrix,
                [item.opacity, recede_param(item.recede, item.rail) + PORTAL_OFFSET_ACTIVE_WINDOW, highlight, item.slab_y],
            );
        }
        for draw in frame.props.iter().take(prop_draws) {
            let (_, model) = &self.prop_meshes[draw.catalog as usize];
            write(&mut self.scratch, model, &Mat4::IDENTITY, [1.0, recede_param(draw.recede, false), -8.0, NO_SLAB]);
        }
        for draw in frame.outdoor_props.iter().take(outdoor_prop_draws) {
            let (_, model) = &self.outdoor_prop_meshes[draw.kind as usize];
            write(&mut self.scratch, model, &Mat4::IDENTITY, [draw.opacity, recede_param(draw.recede, true), -16.0, NO_SLAB]);
        }
        if dark_lamp_pools > 0 {
            let (_, pool_model) = &self.outdoor_prop_meshes[LAMP_GLOW_POOL_SLOT];
            for draw in frame.outdoor_props.iter().take(outdoor_prop_draws).filter(|d| d.kind == OutdoorPropKind::StreetLamp) {
                write(&mut self.scratch, pool_model, &Mat4::IDENTITY, [draw.opacity, recede_param(draw.recede, true), -16.0, NO_SLAB]);
            }
        }
        // An outline's width in clip space: two units span the viewport.
        let [w, h] = frame.camera.viewport.map(|v| v.max(1.0));
        let outline = frame.plan.as_ref().map_or(0.0, |p| p.outline_pt);
        let plan_blended = !self.plan_draws.is_empty() && plan_alpha < 0.995;
        for &entry in &self.plan_draws {
            write(&mut self.scratch, &Mat4::explode_y(1.0, entry.y), &Mat4::IDENTITY, [entry.opacity, 2.0 * outline / w, entry.highlight, 2.0 * outline / h]);
        }
        for item in pip_lists.iter().flat_map(|l| l.iter()) {
            let highlight = if item.highlight_feature == NO_HIGHLIGHT { -8.0 } else { item.highlight_feature as f32 };
            write(&mut self.scratch, &item.model, &item.normal_matrix, [item.opacity, recede_param(item.recede, item.rail), highlight, item.slab_y]);
        }
        world::WorldBuffers::uniforms(&frame.world, |model, normal, params| write(&mut self.scratch, model, normal, params));
        if knz_scene::rail::ENABLED {
            self.rail.uniforms(&frame.rail, |model, normal, params| write(&mut self.scratch, model, normal, params));
        }
        debug_assert_eq!(slot, slot_count);
        if slot_count as u64 > self.draw_capacity {
            self.draw_capacity = (slot_count as u64).next_power_of_two();
            (self.draws, self.draws_bind) = Self::draw_buffer(&gpu.device, &self.draw_layout, self.draw_capacity);
        }
        gpu.queue.write_buffer(&self.draws, 0, &self.scratch);

        let pip_cached_hit = pip_active && !should_render_pip && self.pip_has_rendered;
        let mut stats = FrameStats {
            pip_rendered: should_render_pip,
            pip_cached_hit,
            pip_deferred: pip_cached_hit && pip_key_changed && !pip_frozen_skip,
            ..FrameStats::default()
        };
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("knz frame") });
        let offset = |slot: usize| [(slot as u64 * DRAW_SLOT) as u32];
        let (opaque, opaque_clipped, ghost, glass, buildings, host_buildings, landing_ghost, landing_active) =
            (lists[0].len(), lists[1].len(), lists[2].len(), lists[3].len(), lists[4].len(), lists[5].len(), lists[6].len(), lists[7].len());
        let opaque_base = 0;
        let opaque_clipped_base = opaque;
        let ghost_base = opaque_clipped_base + opaque_clipped;
        let glass_base = ghost_base + ghost;
        let buildings_bg_base = glass_base + glass;
        let buildings_fg_base = buildings_bg_base + buildings;
        let host_buildings_base = buildings_fg_base + fg_buildings_slots;
        let landing_ghost_base = host_buildings_base + host_buildings;
        let landing_active_base = landing_ghost_base + landing_ghost;
        let prop_base = landing_active_base + landing_active;
        let outdoor_prop_base = prop_base + prop_draws;
        let outdoor_pool_base = outdoor_prop_base + outdoor_prop_draws;
        let plan_base = outdoor_pool_base + dark_lamp_pools;
        let pip_opaque_base = plan_base + self.plan_draws.len();
        let pip_cutback_base = pip_opaque_base + pip_lists[0].len();
        let pip_glass_base = pip_cutback_base + pip_lists[1].len();
        if let Some(plan) = &frame.plan {
            if self.last_inks.as_ref() != Some(&plan.inks) {
                self.scratch.clear();
                plan.inks.iter().for_each(|ink| floats(&mut self.scratch, ink));
                gpu.queue.write_buffer(&self.inks, 0, &self.scratch);
                self.last_inks = Some(plan.inks);
            }
        }

        let station_cars = knz_scene::rail::ENABLED && !frame.rail.corridor && !frame.rail.runs.is_empty();
        let draw_props = |pass: &mut wgpu::RenderPass<'_>| -> (u32, u64, u32) {
            let (mut draws, mut triangles, mut instances) =
                if station_cars { self.rail.draw(pass, &self.draws_bind, &frame.rail, rail_base) } else { (0, 0, 0) };
            for (i, draw) in frame.props.iter().take(prop_draws).enumerate() {
                let (mesh, _) = &self.prop_meshes[draw.catalog as usize];
                let Some(buffer) = self.prop_instances.get(draw.batch) else { continue };
                let (Some(vbuf), Some(ibuf)) =
                    (self.vertex_pages.get(mesh.vertex_page).and_then(Option::as_ref), self.index_pages.get(mesh.index_page).and_then(Option::as_ref))
                else {
                    continue;
                };
                let count = draw.instances.end - draw.instances.start;
                let stride = INSTANCE_STRIDE as u64;
                pass.set_vertex_buffer(0, vbuf.slice(mesh.vertex_offset..mesh.vertex_offset + mesh.vertex_bytes));
                // A slice per run instead of `first_instance`, which WebGL2 lacks.
                pass.set_vertex_buffer(1, buffer.slice(u64::from(draw.instances.start) * stride..u64::from(draw.instances.end) * stride));
                pass.set_index_buffer(ibuf.slice(mesh.index_offset..mesh.index_offset + mesh.index_bytes), wgpu::IndexFormat::Uint16);
                pass.set_bind_group(1, &self.draws_bind, &offset(prop_base + i));
                draw_indexed(pass, 0..mesh.index_count, count);
                draws += 1;
                triangles += u64::from(mesh.index_count / 3) * u64::from(count);
                instances += count;
            }
            (draws, triangles, instances)
        };

        let draw_outdoor_props = |pass: &mut wgpu::RenderPass<'_>, opaque_only: bool| -> (u32, u64, u32) {
            let (mut draws, mut triangles, mut instances) = (0u32, 0u64, 0u32);
            for (i, draw) in frame.outdoor_props.iter().take(outdoor_prop_draws).enumerate() {
                let is_opaque = draw.opacity >= 0.995;
                if is_opaque != opaque_only {
                    continue;
                }
                let (mesh, _) = &self.outdoor_prop_meshes[draw.kind as usize];
                let Some(buffer) = self.outdoor_prop_instances.get(draw.batch) else { continue };
                let (Some(vbuf), Some(ibuf)) =
                    (self.vertex_pages.get(mesh.vertex_page).and_then(Option::as_ref), self.index_pages.get(mesh.index_page).and_then(Option::as_ref))
                else {
                    continue;
                };
                let count = draw.instance_count;
                pass.set_vertex_buffer(0, vbuf.slice(mesh.vertex_offset..mesh.vertex_offset + mesh.vertex_bytes));
                pass.set_vertex_buffer(1, buffer.slice(..u64::from(count) * INSTANCE_STRIDE as u64));
                pass.set_index_buffer(ibuf.slice(mesh.index_offset..mesh.index_offset + mesh.index_bytes), wgpu::IndexFormat::Uint16);
                pass.set_bind_group(1, &self.draws_bind, &offset(outdoor_prop_base + i));
                draw_indexed(pass, 0..mesh.index_count, count);
                draws += 1;
                triangles += u64::from(mesh.index_count / 3) * u64::from(count);
                instances += count;
            }
            (draws, triangles, instances)
        };

        let draw_lamp_pools = |pass: &mut wgpu::RenderPass<'_>| -> (u32, u64, u32) {
            let (mut draws, mut triangles, mut instances) = (0u32, 0u64, 0u32);
            let (mesh, _) = &self.outdoor_prop_meshes[LAMP_GLOW_POOL_SLOT];
            let (Some(vbuf), Some(ibuf)) =
                (self.vertex_pages.get(mesh.vertex_page).and_then(Option::as_ref), self.index_pages.get(mesh.index_page).and_then(Option::as_ref))
            else {
                return (0, 0, 0);
            };
            let mut slot_i = 0usize;
            for draw in frame.outdoor_props.iter().take(outdoor_prop_draws).filter(|d| d.kind == OutdoorPropKind::StreetLamp) {
                let Some(buffer) = self.outdoor_prop_instances.get(draw.batch) else {
                    slot_i += 1;
                    continue;
                };
                let count = draw.instance_count;
                pass.set_vertex_buffer(0, vbuf.slice(mesh.vertex_offset..mesh.vertex_offset + mesh.vertex_bytes));
                pass.set_vertex_buffer(1, buffer.slice(..u64::from(count) * INSTANCE_STRIDE as u64));
                pass.set_index_buffer(ibuf.slice(mesh.index_offset..mesh.index_offset + mesh.index_bytes), wgpu::IndexFormat::Uint16);
                pass.set_bind_group(1, &self.draws_bind, &offset(outdoor_pool_base + slot_i));
                draw_indexed(pass, 0..mesh.index_count, count);
                draws += 1;
                triangles += u64::from(mesh.index_count / 3) * u64::from(count);
                instances += count;
                slot_i += 1;
            }
            (draws, triangles, instances)
        };

        let c = frame.clear_color;
        let level = |linear: f32| f64::from(if self.format.is_srgb() { linear } else { srgb_encode(linear) });
        let clear = wgpu::Color { r: level(c[0]), g: level(c[1]), b: level(c[2]), a: f64::from(c[3]) };

        // ── Render Pass 1 (optional, dirty & <= 30 Hz): offscreen 3D cutaway PiP ──
        if should_render_pip {
            if let Some(pip_target) = &self.pip_target {
                let mut pass = Self::begin_color_depth_pass(&mut encoder, "knz pip", &pip_target.color_view, &pip_target.samples, clear);
                pass.set_bind_group(0, &self.globals_bind_pip, &[]);
                let mut count = |(draws, triangles): (u32, u64)| {
                    stats.draw_calls += draws;
                    stats.triangles += triangles;
                };
                if !pip_lists[0].is_empty() {
                    pass.set_pipeline(&self.pipelines.opaque);
                    count(self.draw_items(&mut pass, pip_lists[0], pip_opaque_base));
                }
                if !pip_lists[1].is_empty() {
                    pass.set_pipeline(&self.pipelines.opaque_pip);
                    count(self.draw_items(&mut pass, pip_lists[1], pip_cutback_base));
                }
                if pip_halo {
                    pass.set_pipeline(&self.pipelines.halo);
                    pass.draw(0..6, 0..1);
                    count((1, 2));
                }
                if let Some(route) = &self.route_pip {
                    pass.set_vertex_buffer(0, route.vertices.slice(..));
                    pass.set_index_buffer(route.indices.slice(..), wgpu::IndexFormat::Uint32);
                    count(self.draw_route_on_floor(&mut pass, route));
                }
                if !pip_lists[2].is_empty() {
                    pass.set_pipeline(&self.pipelines.glass);
                    count(self.draw_items(&mut pass, pip_lists[2], pip_glass_base));
                }
            }
            self.last_pip_key = Some(frame.pip.cache_key);
            self.last_pip_render_time_s = f64::from(frame.pip.clock_s);
            self.pip_has_rendered = true;
        }

        // ── Render Pass 2: main scene + SDF rounded-rect PiP composite (same encoder, single submit) ──
        {
            let mut pass = Self::begin_color_depth_pass(&mut encoder, "knz main", target.color, target.samples, clear);
            pass.set_bind_group(0, &self.globals_bind_main, &[]);
            let mut count = |(draws, triangles): (u32, u64)| {
                stats.draw_calls += draws;
                stats.triangles += triangles;
            };

            if knz_scene::rail::ENABLED && frame.rail.corridor {
                pass.set_pipeline(&self.pipelines.props);
                let (draws, triangles, instances) = self.rail.draw(&mut pass, &self.draws_bind, &frame.rail, rail_base);
                count((draws, triangles));
                stats.instances += instances;
            }
            if !frame.world.meshes.is_empty() {
                pass.set_pipeline(&self.pipelines.opaque);
                count(self.draw_world(&mut pass, &frame.world, world_base, WorldPass::Underground));
                pass.set_pipeline(&self.pipelines.glass);
                count(self.draw_world(&mut pass, &frame.world, world_base, WorldPass::Ground));
            }
            // Both landing directions share Slot A's single depth / equal-colour pair.
            let slot_a = |pass: &mut wgpu::RenderPass<'_>| {
                let mut total = (0, 0);
                if buildings > 0 || !frame.world.meshes.is_empty() {
                    for pipeline in [&self.pipelines.building_prepass, &self.pipelines.building_color] {
                        pass.set_pipeline(pipeline);
                        let station = self.draw_items(pass, lists[4], buildings_bg_base);
                        let tiles = self.draw_world(pass, &frame.world, world_base, WorldPass::Building);
                        total.0 += station.0 + tiles.0;
                        total.1 += station.1 + tiles.1;
                    }
                }
                total
            };
            let plan_of = |slot: PlanDrawSlot| match slot.floor {
                None => self.world.plan().or(self.plan_shell.as_ref()),
                Some(floor) => self.plans.get(floor).and_then(Option::as_ref),
            };
            let overview_lod = frame.camera.metres_per_point() > PLAN_DETAIL_LOD_MPP;
            // Fill indices and outline segments of one slot: the underlay's
            // lead the shell's buffers, and every other slot skips them.
            let ranges = |entry: PlanDrawSlot, plan: &PlanBuffers| -> (Range<u32>, Range<u32>) {
                let seg_count = if overview_lod && plan.segment_count > PLAN_DETAIL_LOD_MIN_SEGMENTS { plan.detail_segment_start } else { plan.segment_count };
                if entry.underlay {
                    (0..plan.underlay_indices, 0..plan.underlay_segments.min(seg_count))
                } else {
                    (plan.underlay_indices..plan.index_count, plan.underlay_segments.min(seg_count)..seg_count)
                }
            };
            // Three layers, each painted whole (fills then outlines) before the
            // next: the underlay, the shell, then the storeys. No street line is
            // drawn over the station, and no shell outline over a storey's fills.
            let draw_plan_role =
                |pass: &mut wgpu::RenderPass<'_>, fill_pipe: &wgpu::RenderPipeline, seg_pipe: &wgpu::RenderPipeline, role_filter: Option<u8>| -> (u32, u64) {
                    let (mut draws, mut triangles) = (0u32, 0u64);
                    pass.set_bind_group(2, &self.inks_bind, &[]);
                    let layer_of = |e: &PlanDrawSlot| match (e.underlay, e.floor) {
                        (true, _) => 0u8,
                        (false, None) => 1,
                        (false, Some(_)) => 2,
                    };
                    for layer in 0..3u8 {
                        pass.set_pipeline(fill_pipe);
                        for (k, &entry) in self.plan_draws.iter().enumerate().filter(|(_, e)| layer_of(e) == layer && role_filter.is_none_or(|r| e.role == r)) {
                            let Some(plan) = plan_of(entry) else { continue };
                            let (fills, _) = ranges(entry, plan);
                            if fills.is_empty() {
                                continue;
                            }
                            pass.set_bind_group(1, &self.draws_bind, &offset(plan_base + k));
                            pass.set_vertex_buffer(0, plan.vertices.slice(..));
                            pass.set_index_buffer(plan.indices.slice(..), wgpu::IndexFormat::Uint32);
                            triangles += u64::from((fills.end - fills.start) / 3);
                            draw_indexed(pass, fills, 1);
                            draws += 1;
                        }
                        pass.set_pipeline(seg_pipe);
                        for (k, &entry) in self.plan_draws.iter().enumerate().filter(|(_, e)| layer_of(e) == layer && role_filter.is_none_or(|r| e.role == r)) {
                            let Some(plan) = plan_of(entry) else { continue };
                            let (_, segments) = ranges(entry, plan);
                            if segments.is_empty() {
                                continue;
                            }
                            pass.set_bind_group(1, &self.draws_bind, &offset(plan_base + k));
                            // A slice instead of `first_instance`, which WebGL2 lacks.
                            let count = segments.end - segments.start;
                            let stride = PLAN_SEGMENT_STRIDE as u64;
                            pass.set_vertex_buffer(0, plan.segments.slice(u64::from(segments.start) * stride..u64::from(segments.end) * stride));
                            pass.draw(0..6, 0..count);
                            draws += 1;
                            triangles += 2 * u64::from(count);
                        }
                    }
                    (draws, triangles)
                };

            if !self.plan_draws.is_empty() && !plan_blended {
                if plan_2d_down {
                    // 2D Going DOWN: opaque shell/underlay -> blended destination onion-skin ghost -> blended active floor with 12..18 m window dip.
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill, &self.pipelines.plan_segment, Some(0)));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_prepass, &self.pipelines.plan_segment_prepass, Some(2)));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_blend, &self.pipelines.plan_segment_blend, Some(2)));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_prepass, &self.pipelines.plan_segment_prepass, Some(1)));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_blend, &self.pipelines.plan_segment_blend, Some(1)));
                } else if plan_2d_up {
                    // 2D Going UP: opaque active plan -> blended destination onion-skin ghost softly over it before route.
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill, &self.pipelines.plan_segment, Some(0)));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_prepass, &self.pipelines.plan_segment_prepass, Some(2)));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_blend, &self.pipelines.plan_segment_blend, Some(2)));
                } else {
                    // Opaque 2D plan (pure 2D or progressive Stage 2 fallback): painter's order.
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill, &self.pipelines.plan_segment, None));
                }
            }

            let going_down_3d = frame.landing.going_down && (landing_ghost > 0 || landing_active > 0);
            let going_up_3d = !frame.landing.going_down && landing_ghost > 0;

            if opaque > 0 {
                pass.set_pipeline(&self.pipelines.opaque);
                count(self.draw_items(&mut pass, lists[0], opaque_base));
            }
            if opaque_clipped > 0 {
                pass.set_pipeline(&self.pipelines.opaque_clipped);
                count(self.draw_items(&mut pass, lists[1], opaque_clipped_base));
            }
            let has_opaque_outdoor = outdoor_prop_draws > 0 && frame.outdoor_props.iter().take(outdoor_prop_draws).any(|d| d.opacity >= 0.995);
            let has_fading_outdoor = outdoor_prop_draws > 0 && frame.outdoor_props.iter().take(outdoor_prop_draws).any(|d| d.opacity < 0.995);
            if going_down_3d {
                // Outdoor context props & Slot A background buildings before lower destination landing.
                if has_opaque_outdoor {
                    pass.set_pipeline(&self.pipelines.props);
                    let (draws, triangles, instances) = draw_outdoor_props(&mut pass, true);
                    count((draws, triangles));
                    stats.instances += instances;
                }
                if dark_lamp_pools > 0 || has_fading_outdoor {
                    pass.set_pipeline(&self.pipelines.props_blend);
                    if dark_lamp_pools > 0 {
                        let (draws, triangles, instances) = draw_lamp_pools(&mut pass);
                        count((draws, triangles));
                        stats.instances += instances;
                    }
                    if has_fading_outdoor {
                        let (draws, triangles, instances) = draw_outdoor_props(&mut pass, false);
                        count((draws, triangles));
                        stats.instances += instances;
                    }
                }
                count(slot_a(&mut pass));
                // 3D Going DOWN: lower destination landing ghost + dashed continuation ribbon FIRST,
                // then active floor with soft X-Ray ActiveWindow blended cleanly over them, then props + active route on top.
                if landing_ghost > 0 {
                    pass.set_pipeline(&self.pipelines.landing_ghost_prepass);
                    count(self.draw_items(&mut pass, lists[6], landing_ghost_base));
                    pass.set_pipeline(&self.pipelines.ghost_color);
                    count(self.draw_items(&mut pass, lists[6], landing_ghost_base));
                }
                if let Some(route) = &self.route_main {
                    count(self.draw_route_offfloor(&mut pass, route));
                }
                if landing_active > 0 {
                    pass.set_pipeline(&self.pipelines.ghost_prepass);
                    count(self.draw_items(&mut pass, lists[7], landing_active_base));
                    pass.set_pipeline(&self.pipelines.ghost_color);
                    count(self.draw_items(&mut pass, lists[7], landing_active_base));
                }
                if prop_draws > 0 || station_cars {
                    pass.set_pipeline(&self.pipelines.props);
                    let (draws, triangles, instances) = draw_props(&mut pass);
                    count((draws, triangles));
                    stats.instances += instances;
                }
                if plan_blended {
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_prepass, &self.pipelines.plan_segment_prepass, None));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_blend, &self.pipelines.plan_segment_blend, None));
                }
                if self.halo {
                    pass.set_pipeline(&self.pipelines.halo);
                    pass.draw(0..6, 0..1);
                    count((1, 2));
                }
                if let Some(route) = &self.route_main {
                    pass.set_vertex_buffer(0, route.vertices.slice(..));
                    pass.set_index_buffer(route.indices.slice(..), wgpu::IndexFormat::Uint32);
                    count(self.draw_route_on_floor(&mut pass, route));
                }
                if ghost > 0 {
                    pass.set_pipeline(&self.pipelines.ghost_prepass);
                    count(self.draw_items(&mut pass, lists[2], ghost_base));
                    pass.set_pipeline(&self.pipelines.ghost_color);
                    count(self.draw_items(&mut pass, lists[2], ghost_base));
                }
            } else {
                if prop_draws > 0 || station_cars || has_opaque_outdoor {
                    pass.set_pipeline(&self.pipelines.props);
                    if prop_draws > 0 || station_cars {
                        let (draws, triangles, instances) = draw_props(&mut pass);
                        count((draws, triangles));
                        stats.instances += instances;
                    }
                    if has_opaque_outdoor {
                        let (draws, triangles, instances) = draw_outdoor_props(&mut pass, true);
                        count((draws, triangles));
                        stats.instances += instances;
                    }
                }
                if dark_lamp_pools > 0 || has_fading_outdoor {
                    pass.set_pipeline(&self.pipelines.props_blend);
                    if dark_lamp_pools > 0 {
                        let (draws, triangles, instances) = draw_lamp_pools(&mut pass);
                        count((draws, triangles));
                        stats.instances += instances;
                    }
                    if has_fading_outdoor {
                        let (draws, triangles, instances) = draw_outdoor_props(&mut pass, false);
                        count((draws, triangles));
                        stats.instances += instances;
                    }
                }
                if plan_blended {
                    // Mid-tilt plan cross-fade: depth prepass (`Less`, `order * 2 mm` lift) then
                    // `Equal` alpha blend over the opaque 3D slabs, reusing the transient depth buffer.
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_prepass, &self.pipelines.plan_segment_prepass, None));
                    count(draw_plan_role(&mut pass, &self.pipelines.plan_fill_blend, &self.pipelines.plan_segment_blend, None));
                }
                // Slot A: solid Apple Maps background & flank buildings BEFORE `halo`, `route`,
                // `ghost`, and `glass` so background skyline shines behind ghosted floors and glass.
                count(slot_a(&mut pass));

                if self.halo {
                    pass.set_pipeline(&self.pipelines.halo);
                    pass.draw(0..6, 0..1);
                    count((1, 2));
                }
                if going_up_3d {
                    // 3D Going UP: active-floor approach ribbon -> floating upper destination landing -> dashed continuation on top.
                    if let Some(route) = &self.route_main {
                        pass.set_vertex_buffer(0, route.vertices.slice(..));
                        pass.set_index_buffer(route.indices.slice(..), wgpu::IndexFormat::Uint32);
                        count(self.draw_route_on_floor(&mut pass, route));
                    }
                    if ghost > 0 {
                        pass.set_pipeline(&self.pipelines.ghost_prepass);
                        count(self.draw_items(&mut pass, lists[2], ghost_base));
                        pass.set_pipeline(&self.pipelines.ghost_color);
                        count(self.draw_items(&mut pass, lists[2], ghost_base));
                    }
                    pass.set_pipeline(&self.pipelines.landing_ghost_prepass);
                    count(self.draw_items(&mut pass, lists[6], landing_ghost_base));
                    pass.set_pipeline(&self.pipelines.ghost_color);
                    count(self.draw_items(&mut pass, lists[6], landing_ghost_base));
                    if let Some(route) = &self.route_main {
                        count(self.draw_route_offfloor(&mut pass, route));
                    }
                } else {
                    if let Some(route) = &self.route_main {
                        count(self.draw_route_offfloor(&mut pass, route));
                        pass.set_vertex_buffer(0, route.vertices.slice(..));
                        pass.set_index_buffer(route.indices.slice(..), wgpu::IndexFormat::Uint32);
                        count(self.draw_route_on_floor(&mut pass, route));
                    }
                    if ghost > 0 {
                        pass.set_pipeline(&self.pipelines.ghost_prepass);
                        count(self.draw_items(&mut pass, lists[2], ghost_base));
                        pass.set_pipeline(&self.pipelines.ghost_color);
                        count(self.draw_items(&mut pass, lists[2], ghost_base));
                    }
                }
            }
            if glass > 0 {
                pass.set_pipeline(&self.pipelines.glass);
                count(self.draw_items(&mut pass, lists[3], glass_base));
            }
            // Slot B: foreground sightline-fading neighbor buildings + translucent frosted-crystal
            // `host_building` upper tower crowns AFTER `glass` and BEFORE `pip_quad`, sharing one
            // `Less` prepass + `Equal` colour pass so overlapping towers and crowns never double-blend.
            if has_fg_buildings || host_buildings > 0 {
                pass.set_pipeline(&self.pipelines.building_prepass);
                if has_fg_buildings {
                    count(self.draw_items(&mut pass, lists[4], buildings_fg_base));
                }
                if host_buildings > 0 {
                    count(self.draw_items(&mut pass, lists[5], host_buildings_base));
                }
                pass.set_pipeline(&self.pipelines.building_color);
                if has_fg_buildings {
                    count(self.draw_items(&mut pass, lists[4], buildings_fg_base));
                }
                if host_buildings > 0 {
                    count(self.draw_items(&mut pass, lists[5], host_buildings_base));
                }
            }
            if frame.world.meshes.iter().any(|m| m.pass == WorldPass::Fade) {
                pass.set_pipeline(&self.pipelines.glass);
                count(self.draw_world(&mut pass, &frame.world, world_base, WorldPass::Fade));
            }
            if pip_active && self.pip_has_rendered {
                if let Some(pip_target) = &self.pip_target {
                    pass.set_pipeline(&self.pipelines.pip_quad);
                    pass.set_bind_group(0, &pip_target.quad_bind, &[]);
                    pass.draw(0..6, 0..1);
                    count((1, 2));
                }
            }
        }
        gpu.queue.submit([encoder.finish()]);
        stats
    }
}

/// The sRGB transfer function, for the one colour the shaders do not write.
fn srgb_encode(linear: f32) -> f32 {
    let c = linear.max(0.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// An offscreen target with CPU readback, for headless rendering.
pub struct Offscreen {
    pub attachments: Attachments,
    readback: wgpu::Buffer,
    padded_row: u32,
}

impl Offscreen {
    /// `format` is an 8-bit RGBA or BGRA format, the one the renderer was built for.
    pub fn new(gpu: &Gpu, width: u32, height: u32, format: wgpu::TextureFormat, sample_count: u32) -> Self {
        let attachments = Attachments::new(gpu, width, height, format, sample_count);
        let padded_row = (attachments.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("knz readback"),
            size: u64::from(padded_row) * u64::from(attachments.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { attachments, readback, padded_row }
    }

    /// Copies the last rendered frame out as tightly packed, top-down RGBA
    /// bytes, whatever the channel order of the target.
    pub fn read_rgba(&self, gpu: &Gpu) -> Result<Vec<u8>, RenderError> {
        let (width, height) = (self.attachments.width, self.attachments.height);
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("knz readback") });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.attachments.color, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.padded_row), rows_per_image: Some(height) },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        gpu.queue.submit([encoder.finish()]);
        let slice = self.readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| RenderError::Readback(e.to_string()))?;
        receiver.recv().map_err(|e| RenderError::Readback(e.to_string()))?.map_err(|e| RenderError::Readback(e.to_string()))?;
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        {
            let mapped = slice.get_mapped_range();
            for row in mapped.chunks_exact(self.padded_row as usize) {
                rgba.extend_from_slice(&row[..width as usize * 4]);
            }
        }
        self.readback.unmap();
        if matches!(self.attachments.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb) {
            rgba.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
        }
        Ok(rgba)
    }
}

/// Renders `frame` offscreen and returns its pixels with the frame's cost.
pub fn render_to_rgba(gpu: &Gpu, renderer: &mut Renderer, frame: &FrameSnapshot, target: &Offscreen) -> Result<(Vec<u8>, FrameStats), RenderError> {
    let stats = renderer.render(gpu, frame, &target.attachments);
    Ok((target.read_rgba(gpu)?, stats))
}

/// Renders `frame` offscreen and writes it as a PNG.
pub fn render_to_png(
    gpu: &Gpu,
    renderer: &mut Renderer,
    frame: &FrameSnapshot,
    target: &Offscreen,
    path: impl AsRef<std::path::Path>,
) -> Result<FrameStats, RenderError> {
    let (rgba, stats) = render_to_rgba(gpu, renderer, frame, target)?;
    crate::png::write_rgba(path, target.attachments.width, target.attachments.height, &rgba)?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WebGL2 has neither a base vertex nor a first instance. Both stay zero
    /// by construction: there is one indexed draw call in the crate and it
    /// takes them from constants.
    #[test]
    fn every_indexed_draw_uses_base_vertex_zero_and_first_instance_zero() {
        assert_eq!((BASE_VERTEX, FIRST_INSTANCE), (0, 0));
        let call = concat!(".draw_", "indexed(");
        let source = include_str!("renderer.rs");
        assert_eq!(source.matches(call).count(), 1, "indexed draws go through `draw_indexed`");
        assert!(source.contains(concat!("pass.draw_", "indexed(indices, BASE_VERTEX, FIRST_INSTANCE..instances);")));
        for other in [include_str!("gpu.rs"), include_str!("lib.rs"), include_str!("png.rs"), include_str!("surface.rs")] {
            assert!(!other.contains(call) && !other.contains(concat!("multi_draw_", "indexed")));
        }
        // Indirect draws carry a base vertex in their argument buffer.
        assert!(!source.contains(concat!("_indexed_", "indirect")));
    }

    /// What replaces the base vertex: every chunk gets a byte offset of its
    /// own, aligned for any vertex attribute, in a page it does not share
    /// bytes with.
    #[test]
    fn chunks_are_placed_at_aligned_non_overlapping_byte_offsets() {
        let chunk = 65_535 * VERTEX_STRIDE as u64;
        let sizes_in = [20, 6, chunk, 2, chunk, PAGE_BYTES - 4, 8, PAGE_BYTES + 40, 12];
        let mut sizes = vec![0u64];
        let mut placed: Vec<(usize, u64, u64)> = Vec::new();
        for bytes in sizes_in {
            let (page, offset) = place(&mut sizes, bytes);
            assert_eq!(offset % 4, 0);
            assert!(placed.iter().all(|&(p, o, b)| p != page || o + b <= offset), "{bytes} bytes overlap an earlier chunk");
            placed.push((page, offset, bytes));
        }
        // A page only exceeds its budget for a single oversized chunk.
        for (page, &used) in sizes.iter().enumerate() {
            assert!(used <= PAGE_BYTES || placed.iter().filter(|p| p.0 == page).count() == 1, "page {page}: {used}");
        }
        assert_eq!(placed.iter().map(|p| p.0).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 1, 2, 3, 4]);
        assert_eq!(place(&mut Vec::new(), 10), (0, 0));
    }

    #[test]
    fn pipeline_cache_fingerprint_is_deterministic_16_char_hex() {
        let fp = pipeline_cache_fingerprint();
        assert_eq!(fp.len(), 16);
        assert!(fp.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "unexpected chars in fingerprint: {fp}");
        assert_eq!(fp, pipeline_cache_fingerprint());
        assert_ne!(fp, "0000000000000000");
    }
}
