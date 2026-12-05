//! The wgpu backend: uploads [`SceneAssets`] once, then turns each
//! [`FrameSnapshot`] into a shadow pass and one main pass.

use std::num::NonZeroU64;

use knz_scene::math::Mat4;
use knz_scene::mesh::{index_bytes, MeshChunk, Vertex, VERTEX_OFFSETS, VERTEX_STRIDE};
use knz_scene::props::INSTANCE_STRIDE;
use knz_scene::route::{RibbonVertex, RIBBON_VERTEX_STRIDE};
use knz_scene::scene::{DrawItem, FrameSnapshot, NO_BASE_Y, NO_HIGHLIGHT, SHADOW_MAP_TEXELS};
use knz_scene::SceneAssets;

use crate::gpu::{Gpu, RenderError};

pub const MESH_WGSL: &str = include_str!("shaders/mesh.wgsl");
pub const SHADOW_WGSL: &str = include_str!("shaders/shadow.wgsl");
pub const OVERLAY_WGSL: &str = include_str!("shaders/overlay.wgsl");

/// Every shader module, as `(name, source)`.
pub const SHADERS: [(&str, &str); 3] = [("mesh.wgsl", MESH_WGSL), ("shadow.wgsl", SHADOW_WGSL), ("overlay.wgsl", OVERLAY_WGSL)];

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Uniform block sizes, in bytes (multiples of 16).
const GLOBALS_BYTES: u64 = 352;
const SHADOW_GLOBALS_BYTES: u64 = 80;
const DRAW_BYTES: u64 = 144;
/// One per-draw slot: `DRAW_BYTES` rounded up to the 256-byte offset alignment
/// every backend (including WebGL2) accepts.
const DRAW_SLOT: u64 = 256;
/// Mesh data is packed into buffers of about this size.
const PAGE_BYTES: u64 = 16 << 20;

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
    /// Sun shadow map; without it everything is lit as if in the open.
    pub shadows: bool,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self { sample_count: 4, shadows: true }
    }
}

/// What [`Renderer::upload`] put on the GPU.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UploadStats {
    pub meshes: usize,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub instance_bytes: u64,
    pub buffers: usize,
}

impl UploadStats {
    /// Vertex + index + instance memory, in MiB.
    pub fn mib(&self) -> f64 {
        (self.vertex_bytes + self.index_bytes + self.instance_bytes) as f64 / (1024.0 * 1024.0)
    }
}

/// What one frame cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Draw calls of the main pass (massing, props, ground, ribbon).
    pub draw_calls: u32,
    /// Draw calls of the shadow pass.
    pub shadow_draw_calls: u32,
    /// Triangles submitted to the main pass, instances included.
    pub triangles: u64,
    pub instances: u32,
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
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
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
    opaque: wgpu::RenderPipeline,
    props: wgpu::RenderPipeline,
    ghost_prepass: wgpu::RenderPipeline,
    ghost_color: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    route_xray: wgpu::RenderPipeline,
    route_visible: wgpu::RenderPipeline,
    shadow_mesh: wgpu::RenderPipeline,
    shadow_props: wgpu::RenderPipeline,
}

struct RouteBuffers {
    /// The mesh these buffers hold. Identity, not `generation`, tells ribbons
    /// apart: one renderer may draw several scenes, each counting from zero.
    mesh: Option<std::sync::Arc<knz_scene::route::RibbonMesh>>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

pub struct Renderer {
    options: RendererOptions,
    format: wgpu::TextureFormat,
    pipelines: Pipelines,
    draw_layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    shadow_globals: wgpu::Buffer,
    shadow_globals_bind: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    draws: wgpu::Buffer,
    draws_bind: wgpu::BindGroup,
    draw_capacity: u64,
    vertex_pages: Vec<wgpu::Buffer>,
    index_pages: Vec<wgpu::Buffer>,
    meshes: Vec<MeshSlot>,
    /// Indexed by `CatalogId as usize`: the mesh and its dequantisation matrix.
    prop_meshes: Vec<(MeshSlot, Mat4)>,
    /// Indexed like `SceneAssets::props.batches`.
    prop_instances: Vec<wgpu::Buffer>,
    route: Option<RouteBuffers>,
    upload: UploadStats,
    scratch: Vec<u8>,
}

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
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
const ROUTE_ATTRIBUTES: [wgpu::VertexAttribute; 3] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 12, shader_location: 1 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 16, shader_location: 2 },
];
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
    /// `(entry point, blend, colour write mask)`; `None` for depth-only pipelines.
    fragment: Option<(&'a str, Option<wgpu::BlendState>, wgpu::ColorWrites)>,
    buffers: &'a [wgpu::VertexBufferLayout<'a>],
    depth: Depth,
    samples: u32,
    format: wgpu::TextureFormat,
}

fn pipeline(device: &wgpu::Device, spec: &PipelineSpec<'_>) -> wgpu::RenderPipeline {
    let (compare, write, constant, slope_scale) = spec.depth;
    let targets = spec.fragment.map(|(_, blend, write_mask)| [Some(wgpu::ColorTargetState { format: spec.format, blend, write_mask })]);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(spec.layout),
        vertex: wgpu::VertexState {
            module: spec.module,
            entry_point: Some(spec.vertex),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: spec.buffers,
        },
        // Massing is drawn two-sided: exporters disagree on winding for thin panels,
        // and a maquette has no interior worth culling at these triangle counts.
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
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
        fragment: spec.fragment.as_ref().zip(targets.as_ref()).map(|((entry, _, _), targets)| wgpu::FragmentState {
            module: spec.module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Renderer {
    /// Compiles the shaders and builds every pipeline for colour targets of
    /// `format`: `Rgba8UnormSrgb` offscreen, whatever the swapchain speaks on
    /// a surface (`Bgra8UnormSrgb` on a `CAMetalLayer`). The shaders output
    /// linear light; a target without an sRGB encoding gets it from the shader.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, options: RendererOptions) -> Self {
        let device = &gpu.device;
        let both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("knz globals"),
            entries: &[
                uniform_entry(0, both, false, GLOBALS_BYTES),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let shadow_globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("knz shadow globals"),
            entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX, false, SHADOW_GLOBALS_BYTES)],
        });
        let draw_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("knz draw"), entries: &[uniform_entry(0, both, true, DRAW_BYTES)] });

        let layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: groups, immediate_size: 0 })
        };
        let mesh_layout = layout("knz mesh", &[Some(&globals_layout), Some(&draw_layout)]);
        let overlay_layout = layout("knz overlay", &[Some(&globals_layout)]);
        let shadow_layout = layout("knz shadow", &[Some(&shadow_globals_layout), Some(&draw_layout)]);

        let module = |label, source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) })
        };
        let (mesh, shadow, overlay) = (module("mesh.wgsl", MESH_WGSL), module("shadow.wgsl", SHADOW_WGSL), module("overlay.wgsl", OVERLAY_WGSL));

        use wgpu::CompareFunction::{Equal, Greater, Less, LessEqual};
        let samples = options.sample_count.max(1);
        let alpha = Some(wgpu::BlendState::ALPHA_BLENDING);
        let all = wgpu::ColorWrites::ALL;
        let (mesh_buffers, prop_buffers) = ([MESH_LAYOUT], [MESH_LAYOUT, INSTANCE_LAYOUT]);
        let lit = |label, vertex, fragment: (&str, Option<wgpu::BlendState>, wgpu::ColorWrites), buffers: &[wgpu::VertexBufferLayout<'_>], depth: Depth| {
            pipeline(device, &PipelineSpec { label, layout: &mesh_layout, module: &mesh, vertex, fragment: Some(fragment), buffers, depth, samples, format })
        };
        let over = |label, vertex, fragment: (&str, Option<wgpu::BlendState>, wgpu::ColorWrites), buffers: &[wgpu::VertexBufferLayout<'_>], depth: Depth| {
            pipeline(
                device,
                &PipelineSpec { label, layout: &overlay_layout, module: &overlay, vertex, fragment: Some(fragment), buffers, depth, samples, format },
            )
        };
        let cast = |label, vertex, buffers: &[wgpu::VertexBufferLayout<'_>]| {
            // Slope-scaled bias pushes casters away from the light instead of culling front faces.
            pipeline(
                device,
                &PipelineSpec {
                    label,
                    layout: &shadow_layout,
                    module: &shadow,
                    vertex,
                    fragment: None,
                    buffers,
                    depth: (Less, true, 2, 2.5),
                    samples: 1,
                    format,
                },
            )
        };
        let pipelines = Pipelines {
            // 1. Opaque massing.
            opaque: lit("knz opaque", "vs_mesh", ("fs_lit", None, all), &mesh_buffers, (Less, true, 0, 0.0)),
            // 4. Instanced props: one draw per catalog id.
            props: lit("knz props", "vs_prop", ("fs_lit", None, all), &prop_buffers, (Less, true, 0, 0.0)),
            // 2. Ghost: depth prepass, then equal-depth blend, so a ghosted
            //    floor is one translucent layer however many walls overlap.
            ghost_prepass: lit("knz ghost prepass", "vs_mesh", ("fs_depth_only", None, wgpu::ColorWrites::empty()), &mesh_buffers, (Less, true, 0, 0.0)),
            ghost_color: lit("knz ghost colour", "vs_mesh", ("fs_lit", alpha, all), &mesh_buffers, (Equal, false, 0, 0.0)),
            glass: lit("knz glass", "vs_mesh", ("fs_lit", alpha, all), &mesh_buffers, (Less, false, 0, 0.0)),
            ground: over("knz ground", "vs_ground", ("fs_ground", None, all), &[], (Less, true, 0, 0.0)),
            // 3. Route ribbon: where it is hidden (depth Greater) as a tint,
            //    then where it is in view, biased towards the camera.
            route_xray: over("knz route x-ray", "vs_route", ("fs_route_xray", alpha, all), &[ROUTE_LAYOUT], (Greater, false, 0, 0.0)),
            route_visible: over("knz route", "vs_route", ("fs_route_visible", None, all), &[ROUTE_LAYOUT], (LessEqual, true, -2, -1.0)),
            shadow_mesh: cast("knz shadow mesh", "vs_mesh", &mesh_buffers),
            shadow_props: cast("knz shadow props", "vs_prop", &prop_buffers),
        };

        let uniform = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = uniform("knz globals", GLOBALS_BYTES);
        let shadow_globals = uniform("knz shadow globals", SHADOW_GLOBALS_BYTES);
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("knz shadow map"),
            size: wgpu::Extent3d { width: SHADOW_MAP_TEXELS, height: SHADOW_MAP_TEXELS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("knz shadow sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz globals"),
            layout: &globals_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: whole(&globals, GLOBALS_BYTES) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&shadow_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&shadow_sampler) },
            ],
        });
        let shadow_globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("knz shadow globals"),
            layout: &shadow_globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: whole(&shadow_globals, SHADOW_GLOBALS_BYTES) }],
        });
        let draw_capacity = 256;
        let (draws, draws_bind) = Self::draw_buffer(device, &draw_layout, draw_capacity);

        Self {
            options,
            format,
            pipelines,
            draw_layout,
            globals,
            globals_bind,
            shadow_globals,
            shadow_globals_bind,
            shadow_view,
            draws,
            draws_bind,
            draw_capacity,
            vertex_pages: Vec::new(),
            index_pages: Vec::new(),
            meshes: Vec::new(),
            prop_meshes: Vec::new(),
            prop_instances: Vec::new(),
            route: None,
            upload: UploadStats::default(),
            scratch: Vec::new(),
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
    /// replacing whatever was uploaded before.
    pub fn upload(&mut self, gpu: &Gpu, assets: &SceneAssets) -> UploadStats {
        let prop_chunks: &[MeshChunk] = assets.prop_catalog.as_ref().map_or(&[], |c| &c.meshes);
        let chunks: Vec<&MeshChunk> = assets.meshes.iter().chain(prop_chunks).collect();

        // Plan: pack chunks into pages, each chunk at its own byte offset so
        // it is bound as a slice and drawn with `BASE_VERTEX`.
        let mut slots = Vec::with_capacity(chunks.len());
        let (mut vertex_sizes, mut index_sizes) = (vec![0u64], vec![0u64]);
        for chunk in &chunks {
            let (vertex_bytes, index_bytes) = (chunk.vertex_bytes() as u64, chunk.index_bytes() as u64);
            let (vertex_page, vertex_offset) = place(&mut vertex_sizes, vertex_bytes);
            let (index_page, index_offset) = place(&mut index_sizes, index_bytes);
            slots.push(MeshSlot { vertex_page, vertex_offset, vertex_bytes, index_page, index_offset, index_bytes, index_count: chunk.indices.len() as u32 });
        }
        let pages = |label, sizes: &[u64], usage| -> Vec<wgpu::Buffer> {
            sizes
                .iter()
                .map(|&size| gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size.max(4), usage, mapped_at_creation: true }))
                .collect()
        };
        // Index buffers hold nothing but indices: WebGL2 forbids mixing.
        let vertex_pages = pages("knz vertices", &vertex_sizes, wgpu::BufferUsages::VERTEX);
        let index_pages = pages("knz indices", &index_sizes, wgpu::BufferUsages::INDEX);
        {
            let mut vertex_maps: Vec<_> = vertex_pages.iter().map(|b| b.slice(..).get_mapped_range_mut()).collect();
            let mut index_maps: Vec<_> = index_pages.iter().map(|b| b.slice(..).get_mapped_range_mut()).collect();
            for (chunk, slot) in chunks.iter().zip(&slots) {
                let at = slot.vertex_offset as usize;
                vertex_maps[slot.vertex_page].slice(at..at + slot.vertex_bytes as usize).copy_from_slice(Vertex::as_bytes(&chunk.vertices));
                let at = slot.index_offset as usize;
                index_maps[slot.index_page].slice(at..at + slot.index_bytes as usize).copy_from_slice(index_bytes(&chunk.indices));
            }
        }
        vertex_pages.iter().chain(&index_pages).for_each(wgpu::Buffer::unmap);

        let scene_meshes = assets.meshes.len();
        self.prop_meshes = slots[scene_meshes..].iter().copied().zip(prop_chunks.iter().map(|c| c.model)).collect();
        slots.truncate(scene_meshes);
        self.meshes = slots;

        let mut instance_bytes = 0u64;
        self.prop_instances = assets
            .props
            .batches
            .iter()
            .map(|batch| {
                self.scratch.clear();
                batch.raw().iter().for_each(|raw| floats(&mut self.scratch, raw));
                instance_bytes += self.scratch.len() as u64;
                let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("knz instances"),
                    size: (self.scratch.len() as u64).max(INSTANCE_STRIDE as u64),
                    usage: wgpu::BufferUsages::VERTEX,
                    mapped_at_creation: true,
                });
                buffer.slice(..).get_mapped_range_mut().slice(..self.scratch.len()).copy_from_slice(&self.scratch);
                buffer.unmap();
                buffer
            })
            .collect();

        self.upload = UploadStats {
            meshes: chunks.len(),
            vertex_bytes: vertex_sizes.iter().sum(),
            index_bytes: index_sizes.iter().sum(),
            instance_bytes,
            buffers: vertex_pages.len() + index_pages.len() + self.prop_instances.len(),
        };
        self.vertex_pages = vertex_pages;
        self.index_pages = index_pages;
        self.route = None;
        self.upload
    }

    fn write_globals(&mut self, gpu: &Gpu, frame: &FrameSnapshot) {
        let light = &frame.light;
        // World size of a shadow texel, and world metres to light depth: biases are set in metres.
        let texel = frame.shadow.extent_m / SHADOW_MAP_TEXELS as f32;
        let per_metre = 1.0 / frame.shadow.depth_range_m.max(1.0);
        let eye = frame.camera.eye;
        let v3 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let (route, done, casing, params, pins) = match &frame.route {
            Some(r) => (
                v3(r.color, r.xray_alpha),
                v3(r.done_color, r.progress_m),
                v3(r.casing_color, r.mesh.chevron_spacing_m),
                [r.mesh.chevron_speed_mps, frame.shadow.strength, frame.shadow.plan_ink, per_metre],
                [v3(r.origin_color, 0.0), v3(r.destination_color, 0.0)],
            ),
            None => ([0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, 1.0], [0.0, frame.shadow.strength, frame.shadow.plan_ink, per_metre], [[0.0; 4]; 2]),
        };
        let highlight = frame.highlight.map_or([0.0; 4], |h| v3(h.color, 0.42));
        let backdrop = frame.clear_color;
        let shader_encodes = if self.format.is_srgb() { 0.0 } else { 1.0 };
        let ground = [frame.ground.center[0], frame.ground.center[1], frame.ground.half_extent, frame.ground.y];
        // Without shadows the map is never rendered: push the sun's frustum away so nothing samples it.
        let shadow_view_proj = if self.options.shadows { frame.shadow.view_proj } else { Mat4::translation(knz_scene::math::vec3(0.0, 0.0, 1.0e6)) };

        self.scratch.clear();
        floats(&mut self.scratch, &frame.camera.view_proj.0);
        floats(&mut self.scratch, &shadow_view_proj.0);
        for block in [
            v3(light.sun_direction, texel),
            v3(light.sun_color, light.ground_shadow),
            v3(light.sky_color, light.elevation_ao),
            v3(light.ground_color, frame.time_s),
            [eye.x, eye.y, eye.z, frame.explode],
            highlight,
            [backdrop[0], backdrop[1], backdrop[2], shader_encodes],
            route,
            done,
            casing,
            params,
            ground,
            pins[0],
            pins[1],
        ] {
            floats(&mut self.scratch, &block);
        }
        debug_assert_eq!(self.scratch.len() as u64, GLOBALS_BYTES);
        gpu.queue.write_buffer(&self.globals, 0, &self.scratch);

        self.scratch.clear();
        floats(&mut self.scratch, &frame.shadow.view_proj.0);
        floats(&mut self.scratch, &[frame.explode, 0.0, 0.0, 0.0]);
        gpu.queue.write_buffer(&self.shadow_globals, 0, &self.scratch);
    }

    fn sync_route(&mut self, gpu: &Gpu, frame: &FrameSnapshot) {
        let Some(route) = &frame.route else {
            self.route = None;
            return;
        };
        if route.mesh.indices.is_empty() {
            self.route = None;
            return;
        }
        if self.route.as_ref().and_then(|r| r.mesh.as_ref()).is_some_and(|mesh| std::sync::Arc::ptr_eq(mesh, &route.mesh)) {
            return;
        }
        let (vertices, indices) = (RibbonVertex::as_bytes(&route.mesh.vertices), route.mesh.index_bytes());
        // Reuse the buffers while the new ribbon fits: it is rebuilt on every explode step.
        let fits = self.route.as_ref().is_some_and(|r| r.vertices.size() >= vertices.len() as u64 && r.indices.size() >= indices.len() as u64);
        if !fits {
            let buffer = |label, bytes: usize, usage| {
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: (bytes as u64 * 3 / 2).next_multiple_of(4).max(64),
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            self.route = Some(RouteBuffers {
                mesh: None,
                vertices: buffer("knz route vertices", vertices.len(), wgpu::BufferUsages::VERTEX),
                indices: buffer("knz route indices", indices.len(), wgpu::BufferUsages::INDEX),
                index_count: 0,
            });
        }
        let buffers = self.route.as_mut().expect("route buffers");
        gpu.queue.write_buffer(&buffers.vertices, 0, vertices);
        gpu.queue.write_buffer(&buffers.indices, 0, indices);
        buffers.mesh = Some(route.mesh.clone());
        buffers.index_count = route.mesh.indices.len() as u32;
    }

    /// Renders one frame into `target`. The work is submitted, not awaited:
    /// call [`Gpu::wait_idle`] or read the target back to block on it.
    pub fn render(&mut self, gpu: &Gpu, frame: &FrameSnapshot, target: &Attachments) -> FrameStats {
        debug_assert_eq!(target.format, self.format, "the target was not made for this renderer");
        self.render_into(gpu, frame, &FrameTarget { color: &target.color_view, samples: &target.samples })
    }

    pub(crate) fn render_into(&mut self, gpu: &Gpu, frame: &FrameSnapshot, target: &FrameTarget<'_>) -> FrameStats {
        self.write_globals(gpu, frame);
        self.sync_route(gpu, frame);

        // Per-draw uniforms: [shadow casters][opaque][ghost][glass][one per prop draw].
        let props_drawable = !self.prop_meshes.is_empty();
        let prop_draws = if props_drawable { frame.props.len() } else { 0 };
        let lists: [&[DrawItem]; 4] = [if self.options.shadows { &frame.shadow_casters } else { &[] }, &frame.opaque, &frame.ghost, &frame.glass];
        let slot_count = lists.iter().map(|l| l.len()).sum::<usize>() + prop_draws;
        self.scratch.clear();
        self.scratch.resize(slot_count.max(1) * DRAW_SLOT as usize, 0);
        let mut slot = 0usize;
        let mut write = |scratch: &mut Vec<u8>, model: &Mat4, normal: &Mat4, params: [f32; 4]| {
            let at = slot * DRAW_SLOT as usize;
            let mut block = Vec::with_capacity(DRAW_BYTES as usize);
            floats(&mut block, &model.0);
            floats(&mut block, &normal.0);
            floats(&mut block, &params);
            scratch[at..at + DRAW_BYTES as usize].copy_from_slice(&block);
            slot += 1;
        };
        for item in lists.iter().flat_map(|l| l.iter()) {
            let highlight = if item.highlight_feature == NO_HIGHLIGHT { -8.0 } else { item.highlight_feature as f32 };
            write(&mut self.scratch, &item.model, &item.normal_matrix, [item.opacity, item.base_y, highlight, 0.0]);
        }
        for draw in frame.props.iter().take(prop_draws) {
            let (_, model) = &self.prop_meshes[draw.catalog as usize];
            write(&mut self.scratch, model, &Mat4::IDENTITY, [1.0, NO_BASE_Y, -8.0, 0.0]);
        }
        if slot_count as u64 > self.draw_capacity {
            self.draw_capacity = (slot_count as u64).next_power_of_two();
            (self.draws, self.draws_bind) = Self::draw_buffer(&gpu.device, &self.draw_layout, self.draw_capacity);
        }
        gpu.queue.write_buffer(&self.draws, 0, &self.scratch);

        let mut stats = FrameStats::default();
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("knz frame") });
        let offset = |slot: usize| [(slot as u64 * DRAW_SLOT) as u32];
        let (casters, opaque, ghost, glass) = (lists[0].len(), lists[1].len(), lists[2].len(), lists[3].len());
        let (opaque_base, ghost_base, glass_base, prop_base) = (casters, casters + opaque, casters + opaque + ghost, casters + opaque + ghost + glass);

        let draw_items = |pass: &mut wgpu::RenderPass<'_>, items: &[DrawItem], base: usize| -> (u32, u64) {
            let mut bound = usize::MAX;
            let mut triangles = 0u64;
            for (i, item) in items.iter().enumerate() {
                let mesh = &self.meshes[item.mesh as usize];
                if bound != item.mesh as usize {
                    pass.set_vertex_buffer(0, self.vertex_pages[mesh.vertex_page].slice(mesh.vertex_offset..mesh.vertex_offset + mesh.vertex_bytes));
                    pass.set_index_buffer(
                        self.index_pages[mesh.index_page].slice(mesh.index_offset..mesh.index_offset + mesh.index_bytes),
                        wgpu::IndexFormat::Uint16,
                    );
                    bound = item.mesh as usize;
                }
                pass.set_bind_group(1, &self.draws_bind, &offset(base + i));
                draw_indexed(pass, item.first_index..item.first_index + item.index_count, 1);
                triangles += u64::from(item.index_count / 3);
            }
            (items.len() as u32, triangles)
        };
        let draw_props = |pass: &mut wgpu::RenderPass<'_>| -> (u32, u64, u32) {
            let (mut triangles, mut instances) = (0u64, 0u32);
            for (i, draw) in frame.props.iter().take(prop_draws).enumerate() {
                let (mesh, _) = &self.prop_meshes[draw.catalog as usize];
                let Some(buffer) = self.prop_instances.get(draw.batch) else { continue };
                let count = draw.instances.end - draw.instances.start;
                let stride = INSTANCE_STRIDE as u64;
                pass.set_vertex_buffer(0, self.vertex_pages[mesh.vertex_page].slice(mesh.vertex_offset..mesh.vertex_offset + mesh.vertex_bytes));
                // A slice per run instead of `first_instance`, which WebGL2 lacks.
                pass.set_vertex_buffer(1, buffer.slice(u64::from(draw.instances.start) * stride..u64::from(draw.instances.end) * stride));
                pass.set_index_buffer(
                    self.index_pages[mesh.index_page].slice(mesh.index_offset..mesh.index_offset + mesh.index_bytes),
                    wgpu::IndexFormat::Uint16,
                );
                pass.set_bind_group(1, &self.draws_bind, &offset(prop_base + i));
                draw_indexed(pass, 0..mesh.index_count, count);
                triangles += u64::from(mesh.index_count / 3) * u64::from(count);
                instances += count;
            }
            (prop_draws as u32, triangles, instances)
        };

        if self.options.shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("knz shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.shadow_globals_bind, &[]);
            pass.set_pipeline(&self.pipelines.shadow_mesh);
            stats.shadow_draw_calls += draw_items(&mut pass, lists[0], 0).0;
            if prop_draws > 0 {
                pass.set_pipeline(&self.pipelines.shadow_props);
                stats.shadow_draw_calls += draw_props(&mut pass).0;
            }
        }

        {
            let c = frame.clear_color;
            // A clear value is stored as given: encode it by hand where the target will not.
            let level = |linear: f32| f64::from(if self.format.is_srgb() { linear } else { srgb_encode(linear) });
            let clear = wgpu::Color { r: level(c[0]), g: level(c[1]), b: level(c[2]), a: f64::from(c[3]) };
            // Resolved samples are never read again: on a tile-based mobile GPU,
            // storing them would copy the whole multisample buffer out of tile memory.
            let (view, resolve_target, store) = match &target.samples.msaa_view {
                Some(msaa) => (msaa, Some(target.color), wgpu::StoreOp::Discard),
                None => (target.color, None, wgpu::StoreOp::Store),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("knz main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.samples.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.globals_bind, &[]);
            let mut count = |(draws, triangles): (u32, u64)| {
                stats.draw_calls += draws;
                stats.triangles += triangles;
            };

            pass.set_pipeline(&self.pipelines.opaque);
            count(draw_items(&mut pass, lists[1], opaque_base));
            if prop_draws > 0 {
                pass.set_pipeline(&self.pipelines.props);
                let (draws, triangles, instances) = draw_props(&mut pass);
                count((draws, triangles));
                stats.instances = instances;
            }
            pass.set_pipeline(&self.pipelines.ground);
            pass.draw(0..6, 0..1);
            count((1, 2));

            if let Some(route) = &self.route {
                let triangles = u64::from(route.index_count / 3);
                pass.set_vertex_buffer(0, route.vertices.slice(..));
                pass.set_index_buffer(route.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_pipeline(&self.pipelines.route_xray);
                draw_indexed(&mut pass, 0..route.index_count, 1);
                pass.set_pipeline(&self.pipelines.route_visible);
                draw_indexed(&mut pass, 0..route.index_count, 1);
                count((2, triangles * 2));
            }
            if ghost > 0 {
                pass.set_pipeline(&self.pipelines.ghost_prepass);
                count(draw_items(&mut pass, lists[2], ghost_base));
                pass.set_pipeline(&self.pipelines.ghost_color);
                count(draw_items(&mut pass, lists[2], ghost_base));
            }
            if glass > 0 {
                pass.set_pipeline(&self.pipelines.glass);
                count(draw_items(&mut pass, lists[3], glass_base));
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
}
